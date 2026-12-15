//! Shortcut motion is sampled from elapsed time, never from a frame count.
use crate::config::{Settings, MAX_PINS};
use std::time::{Duration, Instant};
use windows_sys::Win32::{
    Foundation::{CloseHandle, HANDLE},
    Graphics::Dwm::{DwmGetCompositionTimingInfo, DWM_TIMING_INFO},
    System::Threading::{
        CreateWaitableTimerExW, SetWaitableTimer, WaitForSingleObject,
        CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, SYNCHRONIZATION_SYNCHRONIZE, TIMER_MODIFY_STATE,
    },
    UI::WindowsAndMessaging::{MsgWaitForMultipleObjectsEx, MWMO_INPUTAVAILABLE, QS_ALLINPUT},
};

pub const SLOTS: usize = MAX_PINS + 1;
const LIGHT_SECONDS: f32 = 0.165;

#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub struct Pose {
    pub lift: f32,
    pub zoom: f32,
}

#[derive(Clone, Copy)]
struct Jump {
    start: Instant,
    from: Pose,
    peak: Pose,
    seconds: f32,
}

impl Jump {
    // Smooth takeoff, short landing and one smaller, faster rebound. Heights
    // are fractions of the original icon size, independent of desktop DPI.
    fn pose(self, now: Instant) -> Pose {
        let t = now.saturating_duration_since(self.start).as_secs_f32() / self.seconds;
        let ease = |p: f32| p * p * (3. - 2. * p);
        let (a, b) = if t < 0.32 {
            let p = ease(t / 0.32);
            (1. - p, p)
        } else if t < 0.66 {
            (0., 1. - ease((t - 0.32) / 0.34))
        } else if t < 1. {
            (
                0.,
                0.17 * (std::f32::consts::PI * (t - 0.66) / 0.34).sin().powi(2),
            )
        } else {
            (0., 0.)
        };
        Pose {
            lift: self.from.lift * a + self.peak.lift * b,
            zoom: self.from.zoom * a + self.peak.zoom * b,
        }
    }
}

#[derive(Default)]
pub struct DockMotion {
    jumps: [Option<Jump>; SLOTS],
    transition: Option<Instant>,
    light_from: f32,
}

impl DockMotion {
    pub fn jump(&mut self, slot: usize, click: bool, s: &Settings, now: Instant) {
        let bounce = if click {
            s.click_bounce
        } else {
            s.hover_bounce
        };
        let zoom = click && s.zoom;
        if !bounce && !zoom {
            return;
        }
        let from = self.pose(slot, now);
        let Some(jump) = self.jumps.get_mut(slot) else {
            return;
        };
        // Restart from the visible position, even on a double click. Cap the
        // impulse so rapid clicks cannot push an icon into the label.
        // Sweeping back over the icon must not interrupt a click in flight.
        if !click
            && jump.is_some_and(|j| {
                now.saturating_duration_since(j.start).as_secs_f32() < j.seconds * 0.66
            })
        {
            return;
        }
        let lift = if !bounce {
            0.
        } else if click {
            (0.44 + 0.28 * from.lift).min(0.54)
        } else {
            0.22
        };
        *jump = Some(Jump {
            start: now,
            from,
            peak: Pose {
                lift,
                zoom: if zoom { 1. } else { 0. },
            },
            seconds: if click { 0.48 } else { 0.36 },
        });
    }
    pub fn pose(&self, slot: usize, now: Instant) -> Pose {
        self.jumps
            .get(slot)
            .copied()
            .flatten()
            .map_or_else(Pose::default, |j| j.pose(now))
    }
    fn remaining(&self, now: Instant) -> f32 {
        self.transition.map_or(0., |start| {
            (1. - now.saturating_duration_since(start).as_secs_f32() / LIGHT_SECONDS)
                .max(0.)
                .powi(3)
        })
    }
    pub fn light(&self, hot: Option<usize>, now: Instant) -> f32 {
        let target = if hot.is_some() { 1. } else { 0. };
        target + (self.light_from - target) * self.remaining(now)
    }
    pub fn retarget(&mut self, old: Option<usize>, now: Instant) {
        self.light_from = self.light(old, now);
        self.transition = Some(now);
    }
    pub fn active(&self) -> bool {
        self.transition.is_some() || self.jumps.iter().any(Option::is_some)
    }
    pub fn advance(&mut self, now: Instant) {
        if self.remaining(now) == 0. {
            self.transition = None;
        }
        for jump in &mut self.jumps {
            if jump
                .is_some_and(|j| now.saturating_duration_since(j.start).as_secs_f32() >= j.seconds)
            {
                *jump = None;
            }
        }
    }
}

// One-shot, per-thread timer. The UI also wakes on input. A capture worker
// has no message pump and waits only for its own sampling deadline.
pub struct FrameClock {
    timer: HANDLE,
    pub step: Duration,
}
impl FrameClock {
    pub fn new() -> Self {
        let mut info = DWM_TIMING_INFO::default();
        info.cbSize = size_of::<DWM_TIMING_INFO>() as u32;
        let ok = unsafe { DwmGetCompositionTimingInfo(std::ptr::null_mut(), &mut info) } == 0;
        let rate = info.rateRefresh;
        let hz = if ok && rate.uiDenominator != 0 && rate.uiNumerator != 0 {
            (rate.uiNumerator as f64 / rate.uiDenominator as f64).clamp(30., 240.)
        } else {
            60.
        };
        let timer = unsafe {
            CreateWaitableTimerExW(
                std::ptr::null(),
                std::ptr::null(),
                CREATE_WAITABLE_TIMER_HIGH_RESOLUTION,
                SYNCHRONIZATION_SYNCHRONIZE | TIMER_MODIFY_STATE,
            )
        };
        Self {
            timer,
            step: Duration::from_secs_f64(1. / hz),
        }
    }
    pub fn wait(&self, until: Instant) {
        self.wait_until(until, true);
    }
    pub fn wait_worker(&self, until: Instant) {
        self.wait_until(until, false);
    }
    fn wait_until(&self, until: Instant, ui: bool) {
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return;
        }
        let due = -(left.as_nanos() as i64 / 100).max(1);
        unsafe {
            let armed = !self.timer.is_null()
                && SetWaitableTimer(self.timer, &due, 0, None, std::ptr::null(), 0) != 0;
            if !ui {
                if armed {
                    WaitForSingleObject(self.timer, left.as_millis() as u32 + 1);
                } else {
                    std::thread::sleep(left);
                }
                return;
            }
            MsgWaitForMultipleObjectsEx(
                u32::from(armed),
                &self.timer,
                left.as_millis() as u32 + 1,
                QS_ALLINPUT,
                MWMO_INPUTAVAILABLE,
            );
        }
    }
}
impl Drop for FrameClock {
    fn drop(&mut self) {
        if !self.timer.is_null() {
            unsafe {
                CloseHandle(self.timer);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn repeat_clicks_and_sweeps_are_continuous_and_settle() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let s = Settings::default();
        let mut m = DockMotion::default();
        m.retarget(None, start);
        m.jump(1, false, &s, start);
        let peak = m.pose(1, at(115));
        assert!((0.21..=0.22).contains(&peak.lift));
        assert_eq!(peak.zoom, 0.);
        let z = m.light(Some(1), at(42));
        m.retarget(Some(1), at(42));
        assert!((z - m.light(Some(2), at(42))).abs() < 1e-5);
        m.jump(2, false, &s, at(42));
        m.jump(1, true, &s, at(115));
        assert_eq!(m.pose(1, at(115)), peak);
        assert!(m.pose(2, at(115)).lift > 0.);
        m.jump(1, false, &s, at(160));
        assert!(m.pose(1, at(269)).zoom > 0.99);
        assert_eq!(m.pose(2, at(269)).zoom, 0.);
        for ms in (270..700).step_by(23) {
            let y = m.pose(1, at(ms));
            m.jump(1, true, &s, at(ms));
            assert_eq!(m.pose(1, at(ms)), y);
            assert!((0.0..=0.54).contains(&y.lift));
            assert!((0.0..=1.).contains(&y.zoom));
        }
        m.advance(at(1200));
        assert!(!m.active());
        assert_eq!(m.pose(1, at(1200)), Pose::default());
    }
    #[test]
    fn only_clicks_can_zoom_and_switches_are_independent() {
        let t = Instant::now();
        for mask in 0..8 {
            let s = Settings {
                zoom: mask & 1 != 0,
                click_bounce: mask & 2 != 0,
                hover_bounce: mask & 4 != 0,
                ..Settings::default()
            };
            for click in [false, true] {
                let mut m = DockMotion::default();
                m.jump(1, click, &s, t);
                let p = m.pose(1, t + Duration::from_millis(125));
                assert_eq!(p.zoom > 0., click && s.zoom);
                assert_eq!(
                    p.lift > 0.,
                    if click {
                        s.click_bounce
                    } else {
                        s.hover_bounce
                    }
                );
                assert_eq!(m.pose(1, t + Duration::from_millis(490)), Pose::default());
            }
        }
    }
    #[test]
    fn jump_is_independent_of_refresh_and_never_overshoots() {
        let start = Instant::now();
        for click in [false, true] {
            for hz in [60, 120, 144, 240] {
                let mut m = DockMotion::default();
                m.jump(0, click, &Settings::default(), start);
                let mut peak = 0f32;
                let mut last = 0f32;
                for i in 0..=hz {
                    let now = start + Duration::from_secs_f32(i as f32 / hz as f32);
                    m.advance(now);
                    let pose = m.pose(0, now);
                    if !click {
                        assert_eq!(pose.zoom, 0.);
                    }
                    let y = pose.lift;
                    assert!((0.0..=0.54).contains(&y));
                    assert!((y - last).abs() <= 4.4 / hz as f32);
                    peak = peak.max(y);
                    last = y;
                }
                assert!((peak - if click { 0.44 } else { 0.22 }).abs() < 0.005);
                assert!(!m.active());
            }
        }
    }
}
