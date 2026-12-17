use std::{
    cell::RefCell,
    collections::HashMap,
    ptr::{null, null_mut},
};
use windows_sys::{
    core::{IUnknown_Vtbl, GUID},
    Win32::{
        Foundation::{HWND, POINT, SIZE},
        Graphics::{Gdi::*, GdiPlus::*},
        UI::{
            Shell::SHCreateMemStream,
            WindowsAndMessaging::{
                DestroyIcon, DrawIconEx, UpdateLayeredWindow, DI_NORMAL, HICON, ULW_ALPHA,
            },
        },
    },
};
pub type Color = u32;
pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}
pub const UI: &str = "Microsoft YaHei UI";
pub const NUM: &str = "Segoe UI";
pub const LIGHT: &str = "Segoe UI Light";
pub const GLYPH: &str = "Segoe MDL2 Assets";
pub fn alpha(rgb: Color, a: i32) -> Color {
    (rgb & 0xffffff) | ((a.clamp(0, 255) as u32) << 24)
}

pub struct Graphics(usize);
impl Graphics {
    pub fn init() -> Self {
        unsafe {
            let mut token = 0;
            assert_eq!(
                GdiplusStartup(
                    &mut token,
                    &GdiplusStartupInput {
                        GdiplusVersion: 1,
                        DebugEventCallback: 0,
                        SuppressBackgroundThread: 0,
                        SuppressExternalCodecs: 1
                    },
                    null_mut()
                ),
                0
            );
            Self(token)
        }
    }
}
impl Drop for Graphics {
    fn drop(&mut self) {
        unsafe { GdiplusShutdown(self.0) }
    }
}

/// GDI+ owns the borrowed family until the private collection is deleted.
/// File-backed collections keep the font identity stable when switching skins.
pub struct PrivateFont {
    collection: *mut GpFontCollection,
    family: *mut GpFontFamily,
    style: i32,
    name: String,
}

impl PrivateFont {
    pub fn system(name: &str) -> Option<Self> {
        let mut family = null_mut();
        if unsafe { GdipCreateFontFamilyFromName(wide(name).as_ptr(), null_mut(), &mut family) }
            != 0
            || family.is_null()
        {
            return None;
        }
        Some(Self {
            collection: null_mut(),
            family,
            style: FontStyleRegular,
            name: name.into(),
        })
    }

    pub fn load(path: &std::path::Path) -> Option<Self> {
        Self::load_for(path, "0123456789:")
    }

    pub fn load_weekday(path: &std::path::Path) -> Option<Self> {
        // Distinct letters used by the seven title-case English day names.
        Self::load_for(path, "FMSTWadehinorstuy")
    }

    fn load_for(path: &std::path::Path, required: &str) -> Option<Self> {
        use std::io::Read;
        const LIMIT: usize = 16 * 1024 * 1024;
        let ext = path.extension()?.to_str()?;
        if !ext.eq_ignore_ascii_case("ttf") && !ext.eq_ignore_ascii_case("otf") {
            return None;
        }
        let mut file = std::fs::File::open(path).ok()?;
        let mut header = [0u8; 4];
        file.read_exact(&mut header).ok()?;
        if !(12..=LIMIT as u64).contains(&file.metadata().ok()?.len())
            || !matches!(&header, b"\0\x01\0\0" | b"OTTO" | b"true")
        {
            return None;
        }
        let filename = wide(path.to_str()?);
        Self::from_collection(required, |c| unsafe {
            GdipPrivateAddFontFile(c, filename.as_ptr())
        })
    }

    // GDI+ may keep a reference to the bytes until the collection is dropped.
    pub fn embedded(bytes: &'static [u8], weekday: bool) -> Option<Self> {
        let required = if weekday {
            "FMSTWadehinorstuy"
        } else {
            "0123456789:"
        };
        Self::from_collection(required, |c| unsafe {
            GdipPrivateAddMemoryFont(c, bytes.as_ptr().cast(), bytes.len() as i32)
        })
    }

    fn from_collection(
        required: &str,
        add: impl FnOnce(*mut GpFontCollection) -> Status,
    ) -> Option<Self> {
        let mut font = Self {
            collection: null_mut(),
            family: null_mut(),
            style: FontStyleRegular,
            name: String::new(),
        };
        unsafe {
            let mut count = 0;
            let mut name = [0u16; LF_FACESIZE as usize];
            if GdipNewPrivateFontCollection(&mut font.collection) != 0
                || font.collection.is_null()
                || add(font.collection) != 0
                || GdipGetFontCollectionFamilyList(font.collection, 1, &mut font.family, &mut count)
                    != 0
                || count != 1
                || font.family.is_null()
                || GdipGetFamilyName(font.family, name.as_mut_ptr(), 0) != 0
            {
                return None;
            }
            let len = name.iter().position(|&v| v == 0).unwrap_or(name.len());
            font.name = String::from_utf16_lossy(&name[..len]);
            font.style = [
                FontStyleRegular,
                FontStyleBold,
                FontStyleItalic,
                FontStyleBoldItalic,
            ]
            .into_iter()
            .find(|&style| {
                let mut available = 0;
                GdipIsStyleAvailable(font.family, style, &mut available) == 0 && available != 0
            })?;
        }
        // A lettering font may have no numbers, or draw only a few characters.
        // Validate each glyph in its intended role before accepting the file.
        for glyph in required.chars() {
            font.outline(&glyph.to_string(), 64)?;
        }
        Some(font)
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    fn outline(&self, text: &str, size: i32) -> Option<Glyphs> {
        if text.is_empty() || size < 1 {
            return None;
        }
        let text = wide(text);
        unsafe {
            let mut path = null_mut();
            if GdipCreatePath(FillModeWinding, &mut path) != 0 || path.is_null() {
                return None;
            }
            let mut glyphs = Glyphs(path, RectF::default());
            if GdipAddPathString(
                path,
                text.as_ptr(),
                (text.len() - 1) as i32,
                self.family,
                self.style,
                size as f32,
                &RectF::default(),
                null(),
            ) != 0
                || GdipGetPathWorldBounds(path, &mut glyphs.1, null(), null()) != 0
                || glyphs.1.Width <= 0.
                || glyphs.1.Height <= 0.
            {
                return None;
            }
            Some(glyphs)
        }
    }
}

impl Drop for PrivateFont {
    fn drop(&mut self) {
        if !self.collection.is_null() {
            unsafe {
                GdipDeletePrivateFontCollection(&mut self.collection);
            }
        } else if !self.family.is_null() {
            unsafe {
                GdipDeleteFontFamily(self.family);
            }
        }
    }
}

struct Glyphs(*mut GpPath, RectF);
impl Drop for Glyphs {
    fn drop(&mut self) {
        unsafe {
            GdipDeletePath(self.0);
        }
    }
}

pub struct Image {
    pub w: i32,
    pub h: i32,
    bmp: *mut GpBitmap,
    bits: *mut u32,
    dc: HDC,
    dib: HBITMAP,
    prev: HGDIOBJ,
}
impl Image {
    pub fn new(w: i32, h: i32) -> Self {
        unsafe {
            assert!(w > 0 && h > 0 && w <= 8192 && h <= 8192);
            let mut info: BITMAPINFO = std::mem::zeroed();
            info.bmiHeader = BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                ..Default::default()
            };
            let dc = CreateCompatibleDC(null_mut());
            let mut data = null_mut();
            let dib = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut data, null_mut(), 0);
            assert!(!data.is_null() && !dib.is_null() && !dc.is_null());
            let prev = SelectObject(dc, dib);
            let mut bmp = null_mut();
            // DIB memory is top-down premultiplied BGRA, shared with the compositor.
            assert_eq!(
                GdipCreateBitmapFromScan0(w, h, w * 4, 0x000e200b, data.cast(), &mut bmp),
                0
            );
            Self {
                w,
                h,
                bmp,
                bits: data.cast(),
                dc,
                dib,
                prev,
            }
        }
    }
    pub fn pixels(&mut self) -> &mut [u32] {
        unsafe { std::slice::from_raw_parts_mut(self.bits, (self.w * self.h) as usize) }
    }
    fn valid_dimension(d: u32) -> bool {
        (1..=4096).contains(&d)
    }
    /// Render a local PNG or JPEG into a standalone, transparent square.
    /// The caller checks the path and file size before passing it to GDI+.
    pub fn from_picture(path: &str, size: i32) -> Option<Self> {
        Self::load_picture(path, size, true)
    }
    pub fn artwork(path: &str) -> Option<Self> {
        Self::load_picture(path, 512, false)
    }
    fn load_picture(path: &str, size: i32, square: bool) -> Option<Self> {
        use std::io::Read;
        if !(1..=512).contains(&size) || path.contains('\0') {
            return None;
        }
        let mut header = [0; 24];
        std::fs::File::open(path)
            .ok()?
            .read_exact(&mut header)
            .ok()?;
        if header.starts_with(b"\x89PNG\r\n\x1a\n") {
            // Check the IHDR dimensions before the decoder allocates its bitmap.
            if !Self::valid_dimension(u32::from_be_bytes(header[16..20].try_into().ok()?))
                || !Self::valid_dimension(u32::from_be_bytes(header[20..24].try_into().ok()?))
            {
                return None;
            }
        } else if !header.starts_with(b"\xff\xd8\xff") {
            return None;
        }

        unsafe {
            let mut raw = null_mut();
            if GdipCreateBitmapFromFile(wide(path).as_ptr(), &mut raw) != 0 || raw.is_null() {
                return None;
            }
            Self::fit_picture(raw, size, square)
        }
    }
    pub fn embedded_jpeg(bytes: &[u8], size: i32) -> Option<Self> {
        if !(1..=512).contains(&size) || !bytes.starts_with(b"\xff\xd8\xff") {
            return None;
        }
        struct Stream(*mut std::ffi::c_void);
        impl Drop for Stream {
            fn drop(&mut self) {
                unsafe {
                    let table = *self.0.cast::<*const IUnknown_Vtbl>();
                    ((*table).Release)(self.0);
                }
            }
        }
        unsafe {
            let stream = SHCreateMemStream(bytes.as_ptr(), bytes.len().try_into().ok()?);
            if stream.is_null() {
                return None;
            }
            let stream = Stream(stream);
            let mut raw = null_mut();
            if GdipCreateBitmapFromStream(stream.0, &mut raw) != 0 || raw.is_null() {
                return None;
            }
            // fit_picture disposes the decoder bitmap before this stream is released.
            Self::fit_picture(raw, size, true)
        }
    }
    /// Takes ownership of a valid non-null GDI+ bitmap with its backing storage still live.
    unsafe fn fit_picture(raw: *mut GpBitmap, size: i32, square: bool) -> Option<Self> {
        struct Source(*mut GpImage);
        impl Drop for Source {
            fn drop(&mut self) {
                unsafe { GdipDisposeImage(self.0) };
            }
        }
        unsafe {
            let source = Source(raw.cast());
            let (mut width, mut height) = (0, 0);
            if GdipGetImageWidth(source.0, &mut width) != 0
                || GdipGetImageHeight(source.0, &mut height) != 0
                || !Self::valid_dimension(width)
                || !Self::valid_dimension(height)
            {
                return None;
            }
            let longest = width.max(height) as i32;
            let fit = |d: u32| ((d as i32 * size + longest / 2) / longest).max(1);
            let (w, h) = (fit(width), fit(height));
            let mut out = if square {
                Self::new(size, size)
            } else {
                Self::new(w, h)
            };
            out.pixels().fill(0);
            let mut g = null_mut();
            if GdipGetImageGraphicsContext(out.bmp.cast(), &mut g) != 0 || g.is_null() {
                return None;
            }
            GdipSetPageUnit(g, UnitPixel);
            GdipSetInterpolationMode(g, InterpolationModeHighQualityBicubic);
            GdipSetPixelOffsetMode(g, PixelOffsetModeHalf);
            let ok = GdipDrawImageRectI(g, source.0, (out.w - w) / 2, (out.h - h) / 2, w, h) == 0
                && GdipFlush(g, FlushIntentionSync) == 0;
            GdipDeleteGraphics(g);
            (ok && out.pixels().iter().any(|p| p >> 24 != 0)).then_some(out)
        }
    }
    pub fn icon(handle: HICON, n: i32) -> Option<Self> {
        if handle.is_null() {
            return None;
        }
        unsafe {
            let mut a = Self::new(n, n);
            a.pixels().fill(0);
            let ok = DrawIconEx(a.dc, 0, 0, handle, n, n, 0, null_mut(), DI_NORMAL);
            GdiFlush();
            if ok != 0 && !a.pixels().iter().any(|v| v >> 24 != 0) {
                let mut white = Self::new(n, n);
                white.pixels().fill(0xffffffff);
                DrawIconEx(white.dc, 0, 0, handle, n, n, 0, null_mut(), DI_NORMAL);
                GdiFlush();
                for (p, q) in a.pixels().iter_mut().zip(white.pixels()) {
                    if *q & 0xffffff == *p & 0xffffff {
                        *p |= 0xff000000
                    } else {
                        *p = 0
                    }
                }
            }
            DestroyIcon(handle);
            (ok != 0).then_some(a)
        }
    }
    pub fn save(&self, path: &str) -> bool {
        unsafe {
            GdipSaveImageToFile(
                self.bmp.cast(),
                wide(path).as_ptr(),
                &GUID::from_u128(0x557cf406_1a04_11d3_9a73_0000f81ef32e),
                null(),
            ) == 0
        }
    }
    pub fn show(&self, hwnd: HWND, x: i32, y: i32) -> bool {
        self.show_with_alpha(hwnd, x, y, 255)
    }
    pub fn show_with_alpha(&self, hwnd: HWND, x: i32, y: i32, opacity: u8) -> bool {
        unsafe {
            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                BlendFlags: 0,
                SourceConstantAlpha: opacity,
                AlphaFormat: AC_SRC_ALPHA as u8,
            };
            UpdateLayeredWindow(
                hwnd,
                null_mut(),
                &POINT { x, y },
                &SIZE {
                    cx: self.w,
                    cy: self.h,
                },
                self.dc,
                &POINT { x: 0, y: 0 },
                0,
                &blend,
                ULW_ALPHA,
            ) != 0
        }
    }
}
impl Drop for Image {
    fn drop(&mut self) {
        unsafe {
            GdipDisposeImage(self.bmp.cast());
            SelectObject(self.dc, self.prev);
            DeleteObject(self.dib);
            DeleteDC(self.dc);
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct R(pub i32, pub i32, pub i32, pub i32);
impl R {
    pub fn scaled(self, scale: f32) -> Self {
        let px = |n: i32| (n as f32 * scale).round() as i32;
        let (x, y) = (px(self.0), px(self.1));
        R(x, y, px(self.0 + self.2) - x, px(self.1 + self.3) - y)
    }
    pub fn inside(self, x: i32, y: i32) -> bool {
        x >= self.0 && x < self.0 + self.2 && y >= self.1 && y < self.1 + self.3
    }
    pub fn inset(self, d: i32) -> Self {
        Self(self.0 + d, self.1 + d, self.2 - 2 * d, self.3 - 2 * d)
    }
}
pub struct Canvas {
    pub img: Image,
    pub scale: f32,
    g: *mut GpGraphics,
    fonts: RefCell<HashMap<(&'static str, i32, bool), *mut GpFont>>,
    formats: [*mut GpStringFormat; 3],
}
impl Canvas {
    pub fn new(w: i32, h: i32, scale: f32) -> Self {
        unsafe {
            let img = Image::new(
                (w as f32 * scale).round() as i32,
                (h as f32 * scale).round() as i32,
            );
            let mut g = null_mut();
            assert_eq!(GdipGetImageGraphicsContext(img.bmp.cast(), &mut g), 0);
            GdipSetPageUnit(g, UnitPixel);
            GdipSetSmoothingMode(g, SmoothingModeAntiAlias8x8);
            GdipSetInterpolationMode(g, InterpolationModeHighQualityBicubic);
            GdipSetTextRenderingHint(g, TextRenderingHintAntiAliasGridFit);
            GdipScaleWorldTransform(g, scale, scale, MatrixOrderPrepend);
            GdipGraphicsClear(g, 0);
            let mut formats = [null_mut(); 3];
            for (i, f) in formats.iter_mut().enumerate() {
                GdipCreateStringFormat(StringFormatFlagsNoWrap, 0, f);
                GdipSetStringFormatLineAlign(*f, StringAlignmentCenter);
                GdipSetStringFormatAlign(*f, i as i32);
                GdipSetStringFormatTrimming(*f, StringTrimmingEllipsisCharacter);
            }
            Self {
                img,
                scale,
                g,
                fonts: RefCell::new(HashMap::new()),
                formats,
            }
        }
    }
    pub fn finish(&self) {
        unsafe {
            GdipFlush(self.g, 1);
        }
    }
    // Read only our own offscreen preview, after GDI+ has finished drawing it.
    pub fn preview_pixels(&self, R(x, y, w, h): R) -> Option<Vec<Color>> {
        if x < 0 || y < 0 || w <= 0 || h <= 0 || x + w > self.img.w || y + h > self.img.h {
            return None;
        }
        self.finish();
        let mut pixels = Vec::with_capacity((w * h) as usize);
        for row in y..y + h {
            let start = (row * self.img.w + x) as usize;
            unsafe {
                pixels.extend_from_slice(std::slice::from_raw_parts(
                    self.img.bits.add(start),
                    w as usize,
                ));
            }
        }
        Some(pixels)
    }
    pub fn image(&self, img: &Image, r: R) {
        unsafe {
            GdipDrawImageRectI(self.g, img.bmp.cast(), r.0, r.1, r.2, r.3);
        }
    }
    // Tiles are already filtered to the largest display size. Fractional
    // coordinates keep small movements visible on high refresh rate screens.
    pub fn dock_tile(&self, tile: &Image, cx: f32, cy: f32, size: f32) {
        self.dock_image(tile, cx, cy - size * 0.5, size, size);
    }
    pub fn dock_image(&self, tile: &Image, cx: f32, top: f32, width: f32, height: f32) {
        unsafe {
            GdipSetInterpolationMode(self.g, InterpolationModeBilinear);
            GdipSetPixelOffsetMode(self.g, PixelOffsetModeHalf);
            GdipDrawImageRect(
                self.g,
                tile.bmp.cast(),
                cx - width * 0.5,
                top,
                width,
                height,
            );
            GdipSetPixelOffsetMode(self.g, PixelOffsetModeDefault);
            GdipSetInterpolationMode(self.g, InterpolationModeHighQualityBicubic);
        }
    }
    pub fn clip(&self, r: R, rad: i32) {
        unsafe {
            let p = path(r, rad);
            GdipSetClipPath(self.g, p, CombineModeReplace);
            GdipDeletePath(p);
        }
    }
    pub fn reset(&self) {
        unsafe {
            GdipResetClip(self.g);
        }
    }
    pub fn fill(&self, r: R, rad: i32, col: Color) {
        if r.2 <= 0 || r.3 <= 0 || col >> 24 == 0 {
            return;
        }
        unsafe {
            let mut b = null_mut();
            GdipCreateSolidFill(col, &mut b);
            if rad == 0 {
                GdipFillRectangleI(self.g, b.cast(), r.0, r.1, r.2, r.3);
            } else {
                let p = path(r, rad);
                GdipFillPath(self.g, b.cast(), p);
                GdipDeletePath(p);
            }
            GdipDeleteBrush(b.cast());
        }
    }
    pub fn fade(&self, r: R, rad: i32, first: Color, last: Color) {
        unsafe {
            let rc = Rect {
                X: r.0,
                Y: r.1,
                Width: r.2,
                Height: r.3,
            };
            let mut brush = null_mut();
            if GdipCreateLineBrushFromRectI(
                &rc,
                first,
                last,
                LinearGradientModeVertical,
                WrapModeTileFlipXY,
                &mut brush,
            ) == 0
            {
                let p = path(r, rad);
                GdipFillPath(self.g, brush.cast(), p);
                GdipDeletePath(p);
                GdipDeleteBrush(brush.cast());
            }
        }
    }
    pub fn stroke(&self, r: R, rad: i32, col: Color) {
        unsafe {
            let mut pen = null_mut();
            GdipCreatePen1(col, 1.0, UnitPixel, &mut pen);
            let p = path(r, rad);
            GdipDrawPath(self.g, pen, p);
            GdipDeletePath(p);
            GdipDeletePen(pen);
        }
    }
    pub fn circle(&self, x: i32, y: i32, r: i32, col: Color) {
        unsafe {
            let mut b = null_mut();
            GdipCreateSolidFill(col, &mut b);
            GdipFillEllipseI(self.g, b.cast(), x - r, y - r, 2 * r, 2 * r);
            GdipDeleteBrush(b.cast());
        }
    }
    pub fn lines(&self, pts: &[(i32, i32)], w: f32, col: Color) {
        unsafe {
            let pts = pts
                .iter()
                .map(|&(x, y)| Point { X: x, Y: y })
                .collect::<Vec<_>>();
            let mut p = null_mut();
            GdipCreatePen1(col, w, UnitPixel, &mut p);
            GdipSetPenLineJoin(p, LineJoinRound);
            GdipSetPenStartCap(p, LineCapRound);
            GdipSetPenEndCap(p, LineCapRound);
            GdipDrawLinesI(self.g, p, pts.as_ptr(), pts.len() as i32);
            GdipDeletePen(p);
        }
    }
    pub fn text(
        &self,
        r: R,
        t: &str,
        size: i32,
        color: Color,
        (font, bold): (&'static str, bool),
        align: usize,
    ) {
        if t.is_empty() || r.2 <= 0 || r.3 <= 0 {
            return;
        }
        unsafe {
            let mut fonts = self.fonts.borrow_mut();
            let f = *fonts.entry((font, size, bold)).or_insert_with(|| {
                let mut family = null_mut();
                let mut f = null_mut();
                if GdipCreateFontFamilyFromName(wide(font).as_ptr(), null_mut(), &mut family) != 0 {
                    GdipGetGenericFontFamilySansSerif(&mut family);
                }
                if GdipCreateFont(
                    family,
                    size as f32,
                    if bold { 1 } else { 0 },
                    UnitPixel,
                    &mut f,
                ) != 0
                {
                    GdipCreateFont(family, size as f32, 0, UnitPixel, &mut f);
                }
                GdipDeleteFontFamily(family);
                f
            });
            let mut brush = null_mut();
            GdipCreateSolidFill(color, &mut brush);
            let text = wide(t);
            let bounds = RectF {
                X: r.0 as f32,
                Y: r.1 as f32,
                Width: r.2 as f32,
                Height: r.3 as f32,
            };
            GdipDrawString(
                self.g,
                text.as_ptr(),
                (text.len() - 1) as i32,
                f,
                &bounds,
                self.formats[align],
                brush.cast(),
            );
            GdipDeleteBrush(brush.cast());
        }
    }
    /// Center the actual outlines so overhanging swashes also fit the clock.
    pub fn private_text(
        &self,
        font: &PrivateFont,
        R(x, y, w, h): R,
        text: &str,
        size: i32,
        color: Color,
    ) -> bool {
        if w <= 2 || h <= 2 {
            return false;
        }
        let Some(glyphs) = font.outline(text, size) else {
            return false;
        };
        let b = glyphs.1;
        let scale = ((w - 2) as f32 / b.Width)
            .min((h - 2) as f32 / b.Height)
            .min(1.);
        let dx = x as f32 + 0.5 * w as f32 - scale * (b.X + b.Width * 0.5);
        let dy = y as f32 + 0.5 * h as f32 - scale * (b.Y + b.Height * 0.5);
        unsafe {
            let mut matrix = null_mut();
            if GdipCreateMatrix2(scale, 0., 0., scale, dx, dy, &mut matrix) != 0 {
                return false;
            }
            let transformed = GdipTransformPath(glyphs.0, matrix);
            GdipDeleteMatrix(matrix);
            let mut brush = null_mut();
            if transformed != 0 || GdipCreateSolidFill(color, &mut brush) != 0 {
                return false;
            }
            let ok = GdipFillPath(self.g, brush.cast(), glyphs.0) == 0;
            GdipDeleteBrush(brush.cast());
            ok
        }
    }
    // The footer is a single line of small text. Snap its bounds and em size
    // to device pixels independently of the fractional panel transform.
    pub fn footer_text(&self, r: R, text: &str, color: Color) {
        // Keep small panels readable while reserving enough width for long hints.
        const SIZE: i32 = 14;
        let size = (SIZE as f32 * self.scale).max(13.).min(17. * self.scale).round() as i32;
        unsafe {
            let mut state = 0;
            if GdipSaveGraphics(self.g, &mut state) == 0 {
                let reset = GdipResetWorldTransform(self.g) == 0;
                if reset {
                    self.label(r.scaled(self.scale), text, size, color);
                }
                GdipRestoreGraphics(self.g, state);
                if reset {
                    return;
                }
            }
        }
        self.label(r, text, SIZE, color);
    }
    pub fn label(&self, r: R, t: &str, size: i32, col: Color) {
        self.text(r, t, size, col, (UI, false), 0)
    }
    pub fn center(&self, r: R, t: &str, size: i32, col: Color) {
        self.text(r, t, size, col, (UI, false), 1)
    }
    pub fn glyph(&self, r: R, ico: char, size: i32, col: Color) {
        let x = r.0 + r.2 / 2;
        let y = r.1 + r.3 / 2;
        let n = size / 2;
        match ico {
            '\u{e917}' => {
                self.circle(x, y, n, col);
                unsafe {
                    let mut pen = null_mut();
                    GdipCreatePen1(col, 1.5, UnitPixel, &mut pen);
                    GdipDrawArcI(self.g, pen, x - n, y - n, n * 2, n * 2, 0., 360.);
                    GdipDeletePen(pen);
                }
                self.lines(&[(x, y - n + 4), (x, y), (x + 4, y + 2)], 1.5, 0xff242536);
            }
            '\u{e71e}' => {
                self.stroke(R(x - n, y - 6, 2 * n, 12), 4, col);
                for dx in [-5, 0, 5] {
                    self.fill(R(x + dx - 1, y - 2, 3, 5), 1, col)
                }
            }
            '\u{e782}' => {
                for dx in [-5, 1] {
                    for dy in [-5, 1] {
                        self.fill(R(x + dx, y + dy, 5, 5), 0, col)
                    }
                }
            }
            _ => self.text(r, &ico.to_string(), size, col, (GLYPH, false), 1),
        }
    }
}
unsafe fn path(R(x, y, w, h): R, rad: i32) -> *mut GpPath {
    let mut p = null_mut();
    GdipCreatePath(FillModeAlternate, &mut p);
    let d = (rad * 2).min(w).min(h);
    if d <= 0 {
        GdipAddPathRectangleI(p, x, y, w, h);
    } else {
        for (dx, dy, a) in [
            (0, 0, 180.),
            (w - d, 0, 270.),
            (w - d, h - d, 0.),
            (0, h - d, 90.),
        ] {
            GdipAddPathArcI(p, x + dx, y + dy, d, d, a, 90.);
        }
    }
    GdipClosePathFigure(p);
    p
}
impl Drop for Canvas {
    fn drop(&mut self) {
        unsafe {
            GdipDeleteGraphics(self.g);
            for (_, f) in self.fonts.get_mut().drain() {
                GdipDeleteFont(f);
            }
            for f in self.formats {
                GdipDeleteStringFormat(f);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, os::windows::fs::OpenOptionsExt};

    #[test]
    fn dock_tiles_move_by_fractions_of_a_pixel() {
        let _graphics = Graphics::init();
        let tile = Canvas::new(72, 72, 1.);
        tile.fill(R(8, 8, 56, 56), 10, 0xffffffff);
        tile.finish();
        let center = |offset: f32| {
            let mut c = Canvas::new(80, 80, 1.);
            c.dock_tile(&tile.img, 40., 40. + offset, 54.);
            c.finish();
            let mut sum = 0u64;
            let mut mass = 0u64;
            for (i,p) in c.img.pixels().iter().enumerate() {
                let a = (p >> 24) as u64;
                sum += a * (i / 80) as u64;
                mass += a;
            }
            sum as f32 / mass as f32
        };
        let initial = center(0.);
        for offset in [0.25, 0.5, 0.75, 1.] {
            let actual = center(offset) - initial;
            assert!((actual-offset).abs()<0.18,"{offset} moved {actual}");
        }
    }

    #[test]
    fn footer_text_fits_and_restores_panel_scale() {
        let _graphics = Graphics::init();
        let text = "拖入字体、表盘图片、数字组文件夹或 JSON 模板。点「DIY」可重新载入上次的素材。";
        for scale in [0.75, 1., 1.25, 1.5, 2.] {
            let draw = |width| {
                let c = Canvas::new(1000, 48, scale);
                c.footer_text(R(5, 4, width, 36), text, 0xffdedede);
                c.fill(R(960, 8, 24, 24), 0, 0xffffffff);
                let mark = R(968, 16, 4, 4).scaled(scale);
                assert!(c.preview_pixels(mark).unwrap().iter().all(|p| *p == 0xffffffff));
                c.preview_pixels(R(0, 0, c.img.w, c.img.h)).unwrap()
            };
            let pixels = draw(752);
            assert!(pixels.iter().filter(|pixel| **pixel == 0xffdedede).count() > 5);
            assert!(pixels == draw(990), "footer truncated at {scale}");
        }
    }

    #[test]
    fn private_fonts_fit_clock_without_clipping() {
        let _graphics = Graphics::init();
        let draw = |font: &PrivateFont, text: &str| {
            let mut canvas = Canvas::new(280, 100, 1.);
            let r = R(20, 20, 240, 60);
            if !canvas.private_text(font, r, text, 120, 0xffffffff) {
                return false;
            }
            canvas.finish();
            let mut drawn = false;
            for (i, &color) in canvas.img.pixels().iter().enumerate() {
                if color >> 24 != 0 {
                    assert!(r.inside(i as i32 % 280, i as i32 / 280));
                    drawn = true;
                }
            }
            drawn
        };
        let windows = std::path::PathBuf::from(std::env::var_os("SystemRoot").unwrap());
        let file = windows.join(r"Fonts\segoeui.ttf");
        let font = PrivateFont::load(&file).unwrap();
        assert!(!font.name().is_empty() && draw(&font, "12:34:56 PM"));
        let weekday = PrivateFont::load_weekday(&file).unwrap();
        assert!(draw(&weekday, "Saturday"));
        assert!(PrivateFont::load(std::path::Path::new("Cargo.toml")).is_none());
        {
            let dir = windows.join("Fonts");
            let fingerprint = |font: &PrivateFont| {
                let mut c = Canvas::new(340, 92, 1.);
                assert!(c.private_text(font, R(0, 0, 340, 92), "20:43", 76, 0xffffffff));
                c.finish();
                c.img.pixels().to_vec()
            };
            let expected = fingerprint(&font);
            let other = PrivateFont::load(&dir.join("consola.ttf")).unwrap();
            assert_ne!(expected, fingerprint(&other));
            let script = PrivateFont::load_weekday(&dir.join("segoeui.ttf")).unwrap();
            assert!(draw(&script, "Wednesday"));
            assert!(
                expected == fingerprint(&font),
                "font selection changed while both loaded"
            );
            let again = PrivateFont::load(&file).unwrap();
            assert!(
                expected == fingerprint(&again),
                "same font under a different skin"
            );
            drop(other);
            assert!(
                expected == fingerprint(&font),
                "font selection changed after unload"
            );
        }
        if let Some(dir) = std::env::var_os("ISLE_TEST_FONTS") {
            for entry in fs::read_dir(dir).unwrap().flatten() {
                let path = entry.path();
                if !matches!(
                    path.extension()
                        .and_then(|s| s.to_str())
                        .map(str::to_ascii_lowercase)
                        .as_deref(),
                    Some("ttf" | "otf")
                ) {
                    continue;
                }
                let digits = PrivateFont::load(&path).is_some_and(|font| draw(&font, "12:34:56"));
                let weekday =
                    PrivateFont::load_weekday(&path).is_some_and(|font| draw(&font, "Saturday"));
                println!("Clock font: digits={digits} weekday={weekday}");
            }
        }
    }

    #[test]
    fn embedded_jpeg_renders_after_releasing_the_stream() {
        let _graphics = Graphics::init();
        let bytes = include_bytes!("../assets/桌面猫咪.jpg");
        let mut icon = Image::embedded_jpeg(bytes, 128).unwrap();
        assert_eq!((icon.w, icon.h), (128, 128));
        assert_eq!(icon.pixels()[64 * 128 + 64] >> 24, 255);
        assert!(Image::embedded_jpeg(b"\xff\xd8\xff", 128).is_none());
        assert!(Image::embedded_jpeg(bytes, 0).is_none());
    }

    #[test]
    fn picture_fits_preserves_alpha_and_releases_source() {
        let _graphics = Graphics::init();
        fs::create_dir_all("target/debug").unwrap();
        let path = "target/debug/快捷栏测试图标.png";
        let mut source = Image::new(48, 24);
        source.pixels().fill(0x80800000);
        assert!(source.save(path));
        let mut icon = Image::from_picture(path, 96).unwrap();
        fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(path)
            .unwrap();
        let pixels = icon.pixels();
        assert_eq!(pixels[8 * 96 + 48], 0);
        assert_eq!(pixels[88 * 96 + 48], 0);
        for x in [8, 48, 88] {
            assert!((126..=130).contains(&(pixels[48 * 96 + x] >> 24)));
        }
    }

    #[test]
    fn picture_rejects_empty_oversize_and_invalid_input() {
        let _graphics = Graphics::init();
        fs::create_dir_all("target/debug").unwrap();
        let path = "target/debug/isle-invalid-icon.png";
        let mut empty = Image::new(24, 24);
        empty.pixels().fill(0);
        assert!(empty.save(path));
        assert!(Image::from_picture(path, 96).is_none());
        let mut large = Image::new(4097, 1);
        large.pixels().fill(0xffffffff);
        assert!(large.save(path));
        assert!(Image::from_picture(path, 96).is_none());
        fs::write(path, [0xffu8; 32]).unwrap();
        assert!(Image::from_picture(path, 96).is_none());
    }
}
