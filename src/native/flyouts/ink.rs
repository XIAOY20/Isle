//! A click-through layer behind the flyout: matching foreground colors on
//! both sides of the alpha blend preserve their brightness at any strength.
//! Capture only the verified host with PrintWindow, never the desktop.
use super::*;
use std::sync::{mpsc, Arc, Mutex};
use windows_sys::Win32::{
    Graphics::Gdi::{
        CreateCompatibleDC, CreateDIBSection, DeleteDC, GdiFlush, SelectObject, BITMAPINFO,
        BITMAPINFOHEADER, DIB_RGB_COLORS, HBITMAP, HDC, HGDIOBJ,
    },
    Storage::Xps::PrintWindow,
};

pub(super) const FAILED_INK: &str = "无法增强当前面板，已保留原生外观。";
const MAX_PIXELS: i64 = 10_000_000;
const PW_RENDERFULLCONTENT: u32 = 2;

struct Surface {
    dc: HDC,
    dib: HBITMAP,
    old: HGDIOBJ,
    bits: *mut u32,
    stride: usize,
    rows: usize,
}

impl Surface {
    fn new(w: i32, h: i32) -> Option<Self> {
        if w < 1 || h < 1 || w > 8192 || h > 8192 || w as i64 * h as i64 > MAX_PIXELS {
            return None;
        }
        unsafe {
            let info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w,
                    biHeight: -h,
                    biPlanes: 1,
                    biBitCount: 32,
                    ..Default::default()
                },
                ..Default::default()
            };
            let dc = CreateCompatibleDC(null_mut());
            if dc.is_null() {
                return None;
            }
            let mut bits = null_mut();
            let dib = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
            let old = if dib.is_null() {
                null_mut()
            } else {
                SelectObject(dc, dib)
            };
            let surface = Self {
                dc,
                dib,
                old,
                bits: bits.cast(),
                stride: w as usize,
                rows: h as usize,
            };
            (!old.is_null() && !bits.is_null()).then_some(surface)
        }
    }

    fn capture(&mut self, target: Target, rect: R) -> Option<&[u32]> {
        // Win10 Start has a desktop-sized host and ignores viewport offsets.
        // Size the clipped DIB to the lower right of the panel and crop in memory.
        if !matches_panel(target, rect) || !responsive(target.h) {
            return None;
        }
        unsafe {
            let ok = PrintWindow(target.h, self.dc, PW_RENDERFULLCONTENT);
            GdiFlush();
            if ok == 0 || !matches_panel(target, rect) {
                return None;
            }
            Some(std::slice::from_raw_parts(
                self.bits,
                self.stride * self.rows,
            ))
        }
    }
}

impl Drop for Surface {
    fn drop(&mut self) {
        unsafe {
            if !self.old.is_null() {
                SelectObject(self.dc, self.old);
            }
            if !self.dib.is_null() {
                DeleteObject(self.dib);
            }
            DeleteDC(self.dc);
        }
    }
}

fn matches_panel(target: Target, rect: R) -> bool {
    if !target.valid() || !core_window(target.h) || !visible(target.h) {
        return false;
    }
    unsafe {
        let mut cloak = 0u32;
        if DwmGetWindowAttribute(target.h, DWMWA_CLOAKED as u32, (&raw mut cloak).cast(), 4) < 0
            || cloak != 0
        {
            return false;
        }
        panel_bounds(target) == Some(rect)
    }
}

// Win10 Search places a light input strip below the results WebView. Confirm
// the dimensions before treating the strip separately from the result list.
fn search_strip(target: Target, R(_, _, w, h): R) -> usize {
    if target.index != 1 || taskbar::modern_windows() {
        return 0;
    }
    unsafe {
        let view = FindWindowExW(
            target.h,
            null_mut(),
            w!("XAMLWebViewHostWindowClass"),
            null(),
        );
        let dpi = GetDpiForWindow(target.h).max(96) as i32;
        if !view.is_null() {
            let web = pos(view);
            let strip = h - (web.bottom - web.top);
            if (web.right - web.left - w).abs() <= 2
                && (32 * dpi / 96..=56 * dpi / 96).contains(&strip)
            {
                return strip as usize;
            }
        }
        // Search can draw the white field before its WebView has a size.
        // Use the DPI-scaled candidate only if light_field confirms both rows.
        ((40 * dpi + 48) / 96) as usize
    }
}

fn bright_row(line: &[u32], threshold: u8) -> bool {
    (1..=16)
        .filter(|i| {
            let [b, g, r, _] = line[*i * line.len() / 17].to_le_bytes();
            let low = r.min(g).min(b);
            low >= threshold && r.max(g).max(b) - low <= 40
        })
        .count()
        >= 12
}

fn light_field(pixels: &[u32], stride: usize, width: usize, height: usize) -> bool {
    if height < 16 || height >= pixels.len() / stride || width < 100 {
        return false;
    }
    // Sample above and below the text baseline. A long query, a caret or
    // selected text must not flip the background treatment on every frame.
    let field = &pixels[pixels.len() - height * stride..];
    let inset = height / 7;
    [inset, height - 1 - inset].into_iter().all(|row| {
        let end = (row + 1) * stride;
        bright_row(&field[end - width..end], 240)
    })
}

// Keep the black glyphs and caret. Let the white fill and gray frame
// inherit the host opacity. Preserve colored text selection and accents.
fn field_pixel(p: u32) -> u32 {
    let [b, g, r, _] = p.to_le_bytes();
    let high = r.max(g).max(b);
    if high - r.min(g).min(b) > 40 || high <= 40 {
        p | 0xff000000
    } else if high >= 160 {
        0
    } else {
        let a = (160 - high) as u16 * 255 / 120;
        let scale = |v: u8| ((v as u16 * a + 127) / 255) as u8;
        u32::from_le_bytes([scale(b), scale(g), scale(r), a as u8])
    }
}

// Estimate the dominant fill from a sparse sample. Work in RGB distance so
// light themes, dark themes and saturated icons all use the same path.
fn extract(pixels: &[u32], stride: usize, out: &mut [u32], width: usize, strip: usize) -> bool {
    let rows = out.len() / width;
    let mut histogram = [0u32; 4096];
    let cropped = &pixels[pixels.len() - stride * rows..];
    let field_rows = if light_field(cropped, stride, width, strip) {
        strip
    } else {
        0
    };
    let results = &cropped[..(rows - field_rows) * stride];
    for line in results.chunks_exact(stride).step_by(9) {
        for &p in line[stride - width..].iter().step_by(11) {
            let bucket = ((p >> 12) & 0xf00) | ((p >> 8) & 0xf0) | ((p >> 4) & 15);
            histogram[bucket as usize] += 1;
        }
    }
    let bg = histogram
        .iter()
        .enumerate()
        .max_by_key(|(_, n)| **n)
        .unwrap()
        .0 as i32;
    let (br, bg, bb) = (
        (bg >> 8) * 16 + 8,
        ((bg >> 4) & 15) * 16 + 8,
        (bg & 15) * 16 + 8,
    );
    let mut foreground = 0usize;
    for (y, (line, dst)) in results
        .chunks_exact(stride)
        .zip(out.chunks_exact_mut(width))
        .enumerate()
    {
        // During the Win10 reveal only part of the input bar is in view.
        // Don't reinforce its broad white rows as if they were glyphs.
        if field_rows == 0 && y + strip >= rows && bright_row(&line[stride - width..], 150) {
            for (&p, d) in line[stride - width..].iter().zip(dst) {
                *d = field_pixel(p);
            }
            continue;
        }
        for (&p, d) in line[stride - width..].iter().zip(dst) {
            let [b, g, r, _] = p.to_le_bytes();
            let diff = (r as i32 - br)
                .abs()
                .max((g as i32 - bg).abs())
                .max((b as i32 - bb).abs());
            *d = if diff <= 22 {
                0
            } else if diff >= 54 {
                foreground += 1;
                p | 0xff000000
            } else {
                let a = (diff - 22) as u16 * 8;
                let scale = |v: u8| ((v as u16 * a + 127) / 255) as u8;
                u32::from_le_bytes([scale(b), scale(g), scale(r), a as u8])
            };
        }
    }
    for (line, dst) in cropped[results.len()..]
        .chunks_exact(stride)
        .zip(out[(rows - field_rows) * width..].chunks_exact_mut(width))
    {
        for (&p, d) in line[stride - width..].iter().zip(dst) {
            *d = field_pixel(p);
        }
    }
    foreground >= 32 && foreground < out.len() * 4 / 5
}

// A captured icon can't stay aligned with a list that is already scrolling
// on the compositor. Leave motion to Windows, retaining ink in static columns.
const COLUMNS: usize = 16;
const STILL: [u8; COLUMNS] = [255; COLUMNS];

#[derive(Default)]
struct Scroll {
    moved: [Option<Instant>; COLUMNS],
}

impl Scroll {
    fn observe(&mut self, before: &[u32], after: &[u32], width: usize, now: Instant) {
        let rows = after.len() / width;
        // Require motion across several different rows. A caret, a hovered
        // item or a single live tile shouldn't make the whole menu dim.
        let mut bands = [0u16; COLUMNS];
        for y in (0..rows).step_by(4) {
            let bit = 1u16 << (y * 12 / rows);
            let row = y * width;
            for x in (0..width).step_by(3) {
                let i = row + x;
                if (before[i] >> 24).abs_diff(after[i] >> 24) >= 112 {
                    bands[x * COLUMNS / width] |= bit;
                }
            }
        }
        let mut group = 0u16;
        for (i, &band) in bands.iter().enumerate() {
            if band.count_ones() >= 4 {
                group |= 1 << i;
            }
        }
        if group.count_ones() < 2 {
            return;
        }
        for (i, &band) in bands.iter().enumerate() {
            if band != 0 && (group | group << 1 | group >> 1) & (1 << i) != 0 {
                self.moved[i] = Some(now);
            }
        }
    }

    fn mask(&mut self, now: Instant) -> [u8; COLUMNS] {
        let mut mask = STILL;
        for (strength, slot) in mask.iter_mut().zip(&mut self.moved) {
            if let Some(at) = *slot {
                let ms = now.saturating_duration_since(at).as_millis();
                *strength = match ms {
                    0..=48 => 0,
                    49..=111 => ((ms - 48) * 255 / 64) as u8,
                    _ => {
                        *slot = None;
                        255
                    }
                };
            }
        }
        mask
    }
}

fn copy_ink(src: &[u32], dst: &mut [u32], width: usize, mask: [u8; COLUMNS]) {
    if mask == STILL {
        dst.copy_from_slice(src);
        return;
    }
    for (input, output) in src.chunks_exact(width).zip(dst.chunks_exact_mut(width)) {
        for (i, strength) in mask.iter().copied().enumerate() {
            let range = i * width / COLUMNS..(i + 1) * width / COLUMNS;
            let source = &input[range.clone()];
            let line = &mut output[range];
            match strength {
                0 => line.fill(0),
                255 => line.copy_from_slice(source),
                _ => {
                    for (d, &p) in line.iter_mut().zip(source) {
                        *d = u32::from_le_bytes(
                            p.to_le_bytes()
                                .map(|c| ((c as u16 * strength as u16 + 127) / 255) as u8),
                        );
                    }
                }
            }
        }
    }
}

fn sample_interval(step: Duration, quiet: Duration) -> Duration {
    if quiet >= Duration::from_millis(220) {
        Duration::from_millis(32)
    } else {
        step.min(Duration::from_millis(16))
    }
}

struct Frame {
    at: Instant,
    pixels: Option<Arc<Vec<u32>>>,
    mask: [u8; COLUMNS],
}

#[derive(Default)]
struct State {
    frame: Option<Frame>,
    last_seen: Option<Instant>,
}
type Latest = Arc<Mutex<State>>;

fn render(main: usize, target: Target, rect: R, latest: Latest, stop: mpsc::Receiver<()>) {
    if identify(target.pid) != Some(target.index) || !matches_panel(target, rect) {
        return;
    }
    let host = pos(target.h);
    let R(x, y, w, h) = rect;
    let width = x - host.left + w;
    let height = y - host.top + h;
    if width < w || height < h {
        return;
    }
    let Some(mut surface) = Surface::new(width, height) else {
        return;
    };
    let len = (w * h) as usize;
    let mut last = Arc::new(vec![0u32; len]);
    let mut next = Arc::new(vec![0u32; len]);
    let clock = crate::dock_motion::FrameClock::new();
    let mut active = Instant::now();
    let mut scroll = Scroll::default();
    let mut previous = STILL;
    let mut valid = false;
    loop {
        if !matches!(stop.try_recv(), Err(mpsc::TryRecvError::Empty)) {
            break;
        }
        let start = Instant::now();
        let stride = surface.stride;
        let Some(pixels) = surface.capture(target, rect) else {
            break;
        };
        // Swap two buffers in steady state. A slow UI may still hold a
        // previous frame; never overwrite it or build a backlog.
        if Arc::get_mut(&mut next).is_none() {
            next = Arc::new(vec![0u32; len]);
        }
        let ok = extract(
            pixels,
            stride,
            Arc::get_mut(&mut next).unwrap(),
            w as usize,
            search_strip(target, rect),
        );
        let changed = ok != valid || (ok && next != last);
        if changed {
            active = start;
            if ok && valid {
                scroll.observe(&last, &next, w as usize, start);
            }
        }
        let mask = scroll.mask(start);
        let Ok(mut slot) = latest.lock() else {
            break;
        };
        slot.last_seen = Some(start);
        if changed || !valid || mask != previous {
            std::mem::swap(&mut last, &mut next);
            valid = ok;
            previous = mask;
            let pending = slot.frame.is_some();
            slot.frame = Some(Frame {
                at: start,
                pixels: ok.then(|| Arc::clone(&last)),
                mask,
            });
            if !pending {
                unsafe {
                    PostMessageW(main as HWND, READY, 0, 0);
                }
            }
        }
        drop(slot);
        let interval = if valid {
            sample_interval(clock.step, start.duration_since(active))
        } else {
            Duration::from_millis(12)
        };
        clock.wait_worker((start + interval).max(Instant::now() + Duration::from_micros(500)));
    }
}

pub(super) struct Ink {
    pub target: Target,
    pub rect: R,
    pub window: HWND,
    image: Option<Image>,
    latest: Latest,
    stop: mpsc::Sender<()>,
    worker: std::thread::JoinHandle<()>,
    started: Instant,
    reveal: Option<Instant>,
    strength: u8,
    last_draw: Instant,
}

impl Ink {
    pub fn new(main: HWND, target: Target, rect: R, animate: bool) -> Result<Self, &'static str> {
        let latest = Latest::default();
        let (stop, rx) = mpsc::channel();
        let (main, h, pid, thread, index) = (
            main as usize,
            target.h as usize,
            target.pid,
            target.thread,
            target.index,
        );
        let output = latest.clone();
        let worker = std::thread::Builder::new()
            .name("Isle panel".into())
            .spawn(move || {
                render(
                    main,
                    Target {
                        h: h as HWND,
                        pid,
                        thread,
                        index,
                    },
                    rect,
                    output,
                    rx,
                );
            })
            .map_err(|_| FAILED_INK)?;
        Ok(Self {
            target,
            rect,
            window: null_mut(),
            image: None,
            latest,
            stop,
            worker,
            started: Instant::now(),
            reveal: None,
            strength: if animate { 0 } else { 255 },
            last_draw: Instant::now(),
        })
    }

    pub fn moving(&self) -> bool {
        self.reveal.is_some()
    }

    pub fn advance(&mut self, now: Instant) -> Status {
        let Some(at) = self.reveal else { return Ok(()) };
        let elapsed = now.saturating_duration_since(at);
        let strength = 255 - fade_alpha(0, elapsed);
        if strength != 255
            && now.saturating_duration_since(self.last_draw) < Duration::from_millis(12)
        {
            return Ok(());
        }
        if !matches_panel(self.target, self.rect) {
            self.reveal = None;
            hide(self.window);
            return Ok(());
        }
        self.strength = strength;
        if strength == 255 {
            self.reveal = None;
        }
        let R(x, y, _, _) = self.rect;
        if !self
            .image
            .as_ref()
            .is_some_and(|image| image.show_with_alpha(self.window, x, y, strength))
        {
            return Err(FAILED_INK);
        }
        self.last_draw = now;
        Ok(())
    }

    pub fn poll(&mut self) -> Result<bool, &'static str> {
        let mut state = self.latest.lock().map_err(|_| FAILED_INK)?;
        if state
            .last_seen
            .is_some_and(|t| t.elapsed() > Duration::from_millis(350))
        {
            return Err(FAILED_INK);
        }
        let frame = state.frame.take();
        drop(state);
        if self.worker.is_finished() {
            return Err(FAILED_INK);
        }
        let Some(frame) = frame else {
            if self.image.is_none() && self.started.elapsed() > Duration::from_millis(650) {
                return Err(FAILED_INK);
            }
            return Ok(self.image.is_some());
        };
        let Some(pixels) = frame.pixels else {
            // The first composition frames may contain just a solid fill.
            // Never reuse a previous panel's pixels or restart for every blank.
            if self.image.is_none() && self.started.elapsed() < Duration::from_millis(250) {
                return Ok(false);
            }
            return Err(FAILED_INK);
        };
        if frame.at.elapsed() > Duration::from_millis(240) || !matches_panel(self.target, self.rect)
        {
            return Err(FAILED_INK);
        }
        let R(x, y, w, h) = self.rect;
        if self.window.is_null() {
            self.window = new_window(
                LAYER_CLASS,
                w!("岚屿图标增强"),
                WS_EX_TRANSPARENT | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
            );
            if self.window.is_null() {
                return Err(FAILED_INK);
            }
        }
        let image = self.image.get_or_insert_with(|| Image::new(w, h));
        copy_ink(&pixels, image.pixels(), w as usize, frame.mask);
        if self.strength == 0 && self.reveal.is_none() {
            self.reveal = Some(Instant::now());
        }
        if !image.show_with_alpha(self.window, x, y, self.strength) {
            return Err(FAILED_INK);
        }
        if !visible(self.window)
            && unsafe {
                SetWindowPos(
                    self.window,
                    self.target.h,
                    x,
                    y,
                    0,
                    0,
                    SWP_NOACTIVATE | SWP_NOSIZE | SWP_SHOWWINDOW | SWP_NOOWNERZORDER,
                )
            } == 0
        {
            return Err(FAILED_INK);
        }
        Ok(true)
    }
}

impl Drop for Ink {
    fn drop(&mut self) {
        let _ = self.stop.send(());
        if !self.window.is_null() {
            unsafe {
                DestroyWindow(self.window);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn motion_only_suppresses_scrolling_columns_then_recovers() {
        let (w, h) = (800, 720);
        let mut a = vec![0u32; w * h];
        let mut b = a.clone();
        let mut output = a.clone();
        for y in 0..h {
            let row = y * w;
            if y % 60 < 19 {
                a[row + 86..row + 279].fill(0xffffffff);
                b[row + 86..row + 279].fill(0xffffffff);
                a[row + 600..row + 710].fill(0xff1345ff);
                b[row + 600..row + 710].fill(0xff1345ff);
            }
        }
        let at = Instant::now();
        let mut scroll = Scroll::default();
        // A hover highlight alone should not suspend any enhancement.
        b[4 * w..40 * w].fill(0xffeeeeee);
        scroll.observe(&a, &b, w, at);
        assert_eq!(scroll.mask(at), STILL);
        b.copy_from_slice(&a);
        for y in 0..h {
            let row = y * w;
            let from = (y + 13) % h * w;
            b[row..row + 400].copy_from_slice(&a[from..from + 400]);
        }
        scroll.observe(&a, &b, w, at);
        copy_ink(&b, &mut output, w, scroll.mask(at));
        assert_eq!(output[150], 0);
        assert_eq!(output[650], 0xff1345ff);
        let mask = scroll.mask(at + Duration::from_millis(80));
        copy_ink(&b, &mut output, w, mask);
        assert_eq!(output[150], 0x7f7f7f7f);
        assert_eq!(output[650], 0xff1345ff);
        copy_ink(
            &b,
            &mut output,
            w,
            scroll.mask(at + Duration::from_millis(120)),
        );
        assert_eq!(output, b);
    }

    #[test]
    fn capture_tracks_refresh_and_backs_off_when_idle() {
        for hz in [60., 120., 144., 240.] {
            let step = Duration::from_secs_f64(1.0 / hz);
            assert!(sample_interval(step, Duration::ZERO) <= step);
            assert!(sample_interval(step, Duration::from_secs(1)) > step);
        }
    }

    #[test]
    fn sliding_search_input_never_duplicates_the_white_background() {
        let (w, h) = (480, 360);
        let mut pixels = vec![0xff202020; w * h];
        pixels[50..160].fill(0xffffffff);
        let mut out = vec![0; w * h];
        for reveal in 1..=50 {
            let i = (h - reveal) * w;
            pixels[i..i + w].fill(0xffffffff);
            pixels[i + 36] = 0xff101010;
            pixels[i + 37] = 0xff0080ff;
            assert!(extract(&pixels, w, &mut out, w, 50));
            assert_eq!(out[100], 0xffffffff);
            assert_eq!(out[i + 300], 0);
            assert_eq!(out[i + 36], 0xff101010);
            assert_eq!(out[i + 37], 0xff0080ff);
        }
    }

    #[test]
    fn only_confirmed_search_input_loses_its_white_fill() {
        let w = 480;
        let h = 360;
        for strip in [40, 50, 60, 80] {
            let mut input = vec![0xff202020; w * h];
            let mut out = vec![0; w * h];
            input[20..130].fill(0xffffffff);
            let start = (h - strip) * w;
            input[start..].fill(0xffa1a1a1);
            for y in 3..strip - 3 {
                let i = start + y * w;
                input[i + 3..i + w - 3].fill(0xffffffff);
                input[i + 38] = 0xff060606;
            }
            let middle = start + strip / 2 * w;
            input[middle + 45..middle + 400].fill(0xff0078d7);
            input[middle + 46] = 0xffffffff;
            assert!(extract(&input, w, &mut out, w, strip));
            assert_eq!(out[32], 0xffffffff);
            assert_eq!(out[middle + 15], 0);
            assert_eq!(out[middle + 38], 0xff060606);
            assert_eq!(out[middle + 45], 0xff0078d7);
            assert_eq!(out[start], 0);
            assert!(extract(&input, w, &mut out, w, 0));
            assert_eq!(out[middle + 15], 0xffffffff);
            input[start..].fill(0xff222222);
            input[middle + 15] = 0xffffffff;
            assert!(extract(&input, w, &mut out, w, strip));
            assert_eq!(out[middle + 15], 0xffffffff);
        }
    }

    #[test]
    fn text_edges_remain_premultiplied() {
        for value in 0..=255 {
            let [b, g, r, a] = field_pixel(value * 0x010101).to_le_bytes();
            assert!(b.max(g).max(r) <= a);
        }
    }

    #[test]
    fn both_themes_preserve_text_and_color_without_copying_host_margins() {
        for (bg, fg) in [(0xff222222, 0xffffffff), (0xffeeeeee, 0xff121212)] {
            let mut input = vec![0xffaacc00; 240 * 200];
            for line in input.chunks_exact_mut(240).skip(80) {
                line[90..].fill(bg);
                line[100] = fg;
                line[130] = 0xff0099ff;
            }
            let mut out = vec![0; 150 * 120];
            assert!(extract(&input, 240, &mut out, 150, 0));
            for line in out.chunks_exact(150) {
                assert_eq!((line[0], line[10], line[40]), (0, fg, 0xff0099ff));
                assert_eq!(line.iter().filter(|p| **p != 0).count(), 2);
            }
            input.fill(bg);
            assert!(!extract(&input, 240, &mut out, 150, 0));
            assert!(out.iter().all(|p| *p == 0));
        }
    }
}
