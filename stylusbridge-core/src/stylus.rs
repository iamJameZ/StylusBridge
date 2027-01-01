//! Stylus state machine and batched `uinput` frame builder.
//!
//! Faithful port of `VirtualStylus::handleAccessoryEventData` in
//! `virtualstylus.cpp`, including the three-phase proximity protocol required
//! by evdev/libinput to avoid `SYN_DROPPED`, the watchdog timeouts, pen-button
//! mapping, tilt rotation, and pressure curve. Unlike the C++ version, no heap
//! allocation occurs per event and the entire frame is emitted as one slice of
//! `input_event`s (one `write()` syscall).

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::geometry::{Geometry, Rect};
use crate::pressure::{PressureCurve, PressureLut};
use crate::uinput::Frame;
use crate::wire::{BUTTON_FLAG, PenEvent};

const ET_SYNC: u16 = 0x00;
const ET_KEY: u16 = 0x01;
const ET_ABSOLUTE: u16 = 0x03;
const ET_MSC: u16 = 0x04;

const EC_SYNC_REPORT: u16 = 0;
const EC_KEY_TOOL_PEN: u16 = 0x140;
const EC_KEY_TOOL_RUBBER: u16 = 0x141;
const EC_KEY_TOUCH: u16 = 0x14a;
const EC_KEY_STYLUS_MIDDLE: u16 = 0x14b;
const EC_KEY_STYLUS_RIGHT: u16 = 0x14c;
const EC_ABSOLUTE_X: u16 = 0x00;
const EC_ABSOLUTE_Y: u16 = 0x01;
const EC_ABSOLUTE_PRESSURE: u16 = 0x18;
const ABS_TILT_X: u16 = 0x1a;
const ABS_TILT_Y: u16 = 0x1b;
const EC_MSC_TIMESTAMP: u16 = 0x05;

const ERASER_TOOL_TYPE: u8 = 4;
const ACTION_DOWN: u8 = 0;
const ACTION_MOVE: u8 = 2;
#[cfg(test)]
const ACTION_UP: u8 = 4;
#[cfg(test)]
const ACTION_HOVER_MOVE: u8 = 7;

pub const HOVER_TIMEOUT_MS: i64 = 150;
pub const STREAM_TIMEOUT_MS: i64 = 1500;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PenButton {
    #[default]
    Eraser = 0,
    RightClick = 1,
    MiddleClick = 2,
    Nothing = 3,
}

impl PenButton {
    pub fn from_i32(v: i32) -> Self {
        match v {
            1 => Self::RightClick,
            2 => Self::MiddleClick,
            3 => Self::Nothing,
            _ => Self::Eraser,
        }
    }
}

// Use a monotonic process-relative clock (steady_clock equivalent) so wall-clock
// adjustments cannot trip the watchdog.
const CLOCK_BASE_NS: u64 = 24 * 60 * 60 * 1_000_000_000;

fn monotonic_ns() -> u64 {
    use std::sync::OnceLock;
    static START: OnceLock<std::time::Instant> = OnceLock::new();
    START.get_or_init(std::time::Instant::now).elapsed().as_nanos() as u64 + CLOCK_BASE_NS
}

fn epoch_ms() -> i32 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i32)
        .unwrap_or(0)
}

/// Mapped pen state mirroring the values placed in the uinput frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PenSample {
    pub x: i32,
    pub y: i32,
    pub pressure: f32,
    pub tilt_x: i32,
    pub tilt_y: i32,
    pub tool: u8,
    pub touching: bool,
    pub button_pressed: bool,
    pub hovering: bool,
    pub timestamp_ns: u64,
}

pub struct StylusEngine {
    ready: bool,
    geometry: Geometry,
    pressure: PressureLut,
    curve: PressureCurve,
    pen_button: PenButton,
    is_pen_active: bool,
    is_touching: bool,
    button_pressed: bool,
    click_key: u16,
    active_tool: i32, // -1 none, 1 pen, 2 eraser
    current_pressure: f32,
    last_sample: Option<PenSample>,
    last_event_ns: AtomicU64,
    last_alive_ns: AtomicU64,
    watchdog_running: AtomicBool,
}

impl Default for StylusEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl StylusEngine {
    pub fn new() -> Self {
        let now = monotonic_ns();
        Self {
            ready: false,
            geometry: Geometry::default(),
            pressure: PressureLut::from_curve(&PressureCurve::linear()),
            curve: PressureCurve::linear(),
            pen_button: PenButton::Eraser,
            is_pen_active: false,
            is_touching: false,
            button_pressed: false,
            click_key: 0,
            active_tool: -1,
            current_pressure: 0.0,
            last_sample: None,
            last_event_ns: AtomicU64::new(now),
            last_alive_ns: AtomicU64::new(now),
            watchdog_running: AtomicBool::new(false),
        }
    }

    pub fn set_ready(&mut self, ready: bool) {
        self.ready = ready;
    }

    pub fn start_watchdog(&self) {
        self.watchdog_running.store(true, Ordering::Relaxed);
    }

    pub fn stop_watchdog(&self) {
        self.watchdog_running.store(false, Ordering::Relaxed);
    }

    pub fn watchdog_running(&self) -> bool {
        self.watchdog_running.load(Ordering::Relaxed)
    }

    pub fn geometry_mut(&mut self) -> &mut Geometry {
        &mut self.geometry
    }

    pub fn set_target_screen(&mut self, rect: Rect) {
        self.geometry.set_target_screen(rect);
    }

    pub fn set_total_desktop(&mut self, rect: Rect) {
        self.geometry.set_total_desktop(rect);
    }

    pub fn set_input_resolution(&mut self, w: i32, h: i32) {
        self.geometry.set_input_resolution(w, h);
    }

    pub fn set_tablet_size(&mut self, w: i32, h: i32) -> bool {
        self.geometry.set_tablet_size(w, h)
    }

    pub fn tablet_size(&self) -> Option<(i32, i32)> {
        self.geometry.tablet_size
    }

    pub fn set_swap_axis(&mut self, swap: bool) {
        self.geometry.set_swap_axis(swap);
    }

    pub fn set_keep_proportions(&mut self, keep: bool) {
        self.geometry.set_keep_proportions(keep);
    }

    pub fn set_pen_button(&mut self, function: PenButton) {
        self.pen_button = function;
    }

    pub fn set_pressure_curve(&mut self, curve: PressureCurve) {
        self.pressure = PressureLut::from_curve(&curve);
        self.curve = curve;
    }

    pub fn pressure_curve(&self) -> &PressureCurve {
        &self.curve
    }

    pub fn current_pressure(&self) -> f32 {
        self.current_pressure
    }

    /// Mapped values from the most recent frame, without recomputing geometry
    /// or pressure. `None` until the first position event.
    pub fn last_sample(&self) -> Option<PenSample> {
        self.last_sample
    }

    #[inline]
    pub fn note_stream_alive(&self) {
        self.last_alive_ns.store(monotonic_ns(), Ordering::Relaxed);
    }

    /// Returns a frame ready for a single `UinputWriter::write_frame` call, or
    /// `None` if the virtual tablet is not ready.
    pub fn on_event(&mut self, event: &PenEvent) -> Option<Frame> {
        let now = monotonic_ns();
        self.last_event_ns.store(now, Ordering::Relaxed);
        self.last_alive_ns.store(now, Ordering::Relaxed);

        if !self.ready {
            return None;
        }

        let mut frame = Frame::new();
        let mut err: Option<String> = None;
        let epoch = epoch_ms();

        let is_button_pressed = (event.action & BUTTON_FLAG) != 0;
        let base_action = event.action & !BUTTON_FLAG;
        let button_erases = is_button_pressed && self.pen_button == PenButton::Eraser;
        let target_tool = if button_erases || event.tool_type == ERASER_TOOL_TYPE {
            2
        } else {
            1
        };

        if Geometry::is_position_action(base_action) {
            let is_touching = base_action == ACTION_DOWN || base_action == ACTION_MOVE;

            if target_tool != self.active_tool {
                if self.active_tool != -1 {
                    self.send_proximity_out(&mut frame, &mut err);
                }
                self.send_proximity_in(target_tool, &mut frame, &mut err);
                self.active_tool = target_tool;

                if is_touching {
                    frame.push(ET_KEY, EC_KEY_TOUCH, 1);
                    frame.push(ET_ABSOLUTE, EC_ABSOLUTE_PRESSURE, 1);
                    frame.push(ET_SYNC, EC_SYNC_REPORT, 0);
                }
            }

            self.is_pen_active = true;
            self.is_touching = is_touching;
            self.button_pressed = is_button_pressed;
            self.current_pressure = if is_touching { event.pressure } else { 0.0 };

            let (final_x, final_y) = self.geometry.map(event.x, event.y);
            frame.push(ET_ABSOLUTE, EC_ABSOLUTE_X, final_x);
            frame.push(ET_ABSOLUTE, EC_ABSOLUTE_Y, final_y);

            let pressure_value = if is_touching {
                let p = self.pressure.evaluate_float(event.pressure);
                frame.push(ET_KEY, EC_KEY_TOUCH, 1);
                frame.push(ET_ABSOLUTE, EC_ABSOLUTE_PRESSURE, p);
                p
            } else {
                frame.push(ET_KEY, EC_KEY_TOUCH, 0);
                frame.push(ET_ABSOLUTE, EC_ABSOLUTE_PRESSURE, 0);
                0
            };

            let click_key = if is_button_pressed {
                match self.pen_button {
                    PenButton::RightClick => EC_KEY_STYLUS_RIGHT,
                    PenButton::MiddleClick => EC_KEY_STYLUS_MIDDLE,
                    _ => 0,
                }
            } else {
                0
            };
            if click_key != self.click_key {
                if self.click_key != 0 {
                    frame.push(ET_KEY, self.click_key, 0);
                }
                if click_key != 0 {
                    frame.push(ET_KEY, click_key, 1);
                }
                self.click_key = click_key;
            }

            let (mut tilt_x, mut tilt_y) = (event.tilt_x, event.tilt_y);
            if self.geometry.swap_axis {
                let rotated_x = tilt_y;
                tilt_y = -tilt_x;
                tilt_x = rotated_x;
            }
            frame.push(ET_ABSOLUTE, ABS_TILT_X, tilt_x);
            frame.push(ET_ABSOLUTE, ABS_TILT_Y, tilt_y);

            self.last_sample = Some(PenSample {
                x: final_x,
                y: final_y,
                pressure: pressure_value as f32 / 65535.0,
                tilt_x,
                tilt_y,
                tool: target_tool as u8,
                touching: is_touching,
                button_pressed: is_button_pressed,
                hovering: !is_touching && self.is_pen_active,
                timestamp_ns: now,
            });
        } else {
            self.lift_pen_locked(&mut frame, &mut err);
        }

        frame.push(ET_MSC, EC_MSC_TIMESTAMP, epoch);
        frame.push(ET_SYNC, EC_SYNC_REPORT, 0);

        let _ = err; // No per-event heap error propagation on the hot path.
        Some(frame)
    }

    /// Called by the watchdog every 50 ms; returns a frame only when a timeout
    /// forces the pen to lift.
    pub fn watchdog_tick(&mut self) -> Option<Frame> {
        if !self.watchdog_running() || !self.is_pen_active || !self.watchdog_expired() {
            return None;
        }
        let mut frame = Frame::new();
        let mut err = None;
        self.lift_pen_locked(&mut frame, &mut err);
        Some(frame)
    }

    /// Force-lift immediately (transport ended).
    pub fn release_pen(&mut self) -> Option<Frame> {
        let ready = self.ready;
        let mut frame = Frame::new();
        let mut err = None;
        self.lift_pen_locked(&mut frame, &mut err);
        if !ready || frame.len() == 0 {
            None
        } else {
            Some(frame)
        }
    }

    fn watchdog_expired(&self) -> bool {
        let now = monotonic_ns();
        if self.is_touching || self.button_pressed {
            now.saturating_sub(self.last_alive_ns.load(Ordering::Relaxed)) > (STREAM_TIMEOUT_MS as u64) * 1_000_000
        } else {
            now.saturating_sub(self.last_event_ns.load(Ordering::Relaxed)) > (HOVER_TIMEOUT_MS as u64) * 1_000_000
        }
    }

    fn send_proximity_out(&mut self, frame: &mut Frame, _err: &mut Option<String>) {
        if self.click_key != 0 {
            frame.push(ET_KEY, self.click_key, 0);
            self.click_key = 0;
        }
        frame.push(ET_KEY, EC_KEY_TOUCH, 0);
        frame.push(ET_ABSOLUTE, EC_ABSOLUTE_PRESSURE, 0);
        frame.push(ET_KEY, EC_KEY_TOOL_PEN, 0);
        frame.push(ET_KEY, EC_KEY_TOOL_RUBBER, 0);
        frame.push(ET_SYNC, EC_SYNC_REPORT, 0);
    }

    fn send_proximity_in(&self, tool: i32, frame: &mut Frame, _err: &mut Option<String>) {
        frame.push(
            ET_KEY,
            if tool == 2 { EC_KEY_TOOL_RUBBER } else { EC_KEY_TOOL_PEN },
            1,
        );
        frame.push(ET_SYNC, EC_SYNC_REPORT, 0);
    }

    fn lift_pen_locked(&mut self, frame: &mut Frame, err: &mut Option<String>) {
        if self.active_tool != -1 {
            self.send_proximity_out(frame, err);
        }
        self.is_pen_active = false;
        self.is_touching = false;
        self.button_pressed = false;
        self.current_pressure = 0.0;
        self.active_tool = -1;
        if let Some(sample) = &mut self.last_sample {
            sample.touching = false;
            sample.button_pressed = false;
            sample.hovering = false;
            sample.pressure = 0.0;
            sample.timestamp_ns = monotonic_ns();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ev(action: u8, tool: u8, x: i32, y: i32, pressure: f32) -> PenEvent {
        PenEvent {
            tool_type: tool,
            action,
            x,
            y,
            pressure,
            tilt_x: 10,
            tilt_y: -20,
        }
    }

    fn configured_engine() -> StylusEngine {
        let mut s = StylusEngine::new();
        s.set_ready(true);
        s.set_target_screen(Rect { x: 0, y: 0, width: 1920, height: 1080 });
        s.set_total_desktop(Rect { x: 0, y: 0, width: 1920, height: 1080 });
        s.set_input_resolution(32767, 32767);
        s
    }

    fn syn_count(frame: &Frame) -> usize {
        frame
            .as_slice()
            .iter()
            .filter(|e| e.ev_type == ET_SYNC && e.code == EC_SYNC_REPORT)
            .count()
    }

    fn last_value(frame: &Frame, ev_type: u16, code: u16) -> Option<i32> {
        frame
            .as_slice()
            .iter()
            .rev()
            .find(|e| e.ev_type == ev_type && e.code == code)
            .map(|e| e.value)
    }

    #[test]
    fn first_down_uses_three_phase_proximity() {
        let mut s = configured_engine();
        let frame = s.on_event(&ev(ACTION_DOWN, 2, 16383, 16383, 0.5)).unwrap();
        // First entry has no previous tool, so no proximity-out sync:
        // proximity-in sync + touch-down sync + final Phase 3 sync = 3 syncs.
        assert_eq!(syn_count(&frame), 3);
        assert!(frame.len() <= Frame::MAX_EVENTS);
        assert_eq!(s.active_tool, 1);
        assert!(s.is_touching);
    }

    #[test]
    fn ordinary_move_is_one_frame_and_one_sync() {
        let mut s = configured_engine();
        s.on_event(&ev(ACTION_DOWN, 2, 100, 100, 0.2));
        let frame = s.on_event(&ev(ACTION_MOVE, 2, 200, 200, 0.8)).unwrap();
        assert_eq!(syn_count(&frame), 1);
        assert!(frame.as_slice().iter().any(|e| e.ev_type == ET_MSC));
    }

    #[test]
    fn eraser_swap_isolates_tool_bits() {
        let mut s = configured_engine();
        s.on_event(&ev(ACTION_DOWN, 2, 100, 100, 0.5));
        let frame = s.on_event(&ev(ACTION_MOVE, ERASER_TOOL_TYPE, 200, 200, 0.5)).unwrap();
        assert_eq!(syn_count(&frame), 4);
        assert_eq!(s.active_tool, 2);
    }

    #[test]
    fn up_releases_touch_but_stays_in_proximity() {
        let mut s = configured_engine();
        s.on_event(&ev(ACTION_DOWN, 2, 100, 100, 0.5));
        let frame = s.on_event(&ev(ACTION_UP, 2, 100, 100, 0.0)).unwrap();
        assert_eq!(s.active_tool, 1);
        assert!(s.is_pen_active);
        assert!(!s.is_touching);
        assert_eq!(s.current_pressure, 0.0);
        assert_eq!(syn_count(&frame), 1);
    }

    #[test]
    fn hover_does_not_touch() {
        let mut s = configured_engine();
        let frame = s.on_event(&ev(ACTION_HOVER_MOVE, 2, 100, 100, 0.0)).unwrap();
        assert_eq!(syn_count(&frame), 2);
        assert!(!s.is_touching);
        assert_eq!(s.active_tool, 1);
    }

    #[test]
    fn release_pen_lifts_immediately_and_matches_cpp_frame() {
        let mut s = configured_engine();
        assert!(s.release_pen().is_none());
        s.on_event(&ev(ACTION_DOWN, 2, 100, 100, 0.5));
        let frame = s.release_pen().unwrap();
        assert_eq!(s.active_tool, -1);
        assert!(!s.is_pen_active);
        assert!(!s.is_touching);
        assert_eq!(syn_count(&frame), 1);
        assert!(!frame.as_slice().iter().any(|e| e.ev_type == ET_MSC));
        assert_eq!(last_value(&frame, ET_KEY, EC_KEY_TOOL_PEN), Some(0));
        assert!(s.release_pen().is_none());
    }

    #[test]
    fn pen_button_modes_match_cpp() {
        for (button, expected_key) in [
            (PenButton::RightClick, EC_KEY_STYLUS_RIGHT),
            (PenButton::MiddleClick, EC_KEY_STYLUS_MIDDLE),
            (PenButton::Nothing, 0),
        ] {
            let mut s = configured_engine();
            s.set_pen_button(button);
            let frame = s.on_event(&ev(ACTION_HOVER_MOVE | BUTTON_FLAG, 2, 100, 100, 0.0)).unwrap();
            assert_eq!(s.active_tool, 1, "{button:?}");
            assert_eq!(s.click_key, expected_key, "{button:?}");
            if expected_key != 0 {
                assert_eq!(last_value(&frame, ET_KEY, expected_key), Some(1), "{button:?}");
            }
            let frame = s.on_event(&ev(ACTION_HOVER_MOVE, 2, 100, 100, 0.0)).unwrap();
            assert_eq!(s.click_key, 0, "{button:?}");
            if expected_key != 0 {
                assert_eq!(last_value(&frame, ET_KEY, expected_key), Some(0), "{button:?}");
            }
        }
    }

    #[test]
    fn changing_pen_button_releases_the_old_button() {
        let mut s = configured_engine();
        s.on_event(&ev(ACTION_DOWN, 2, 100, 100, 0.5));
        s.set_pen_button(PenButton::RightClick);
        s.on_event(&ev(ACTION_MOVE | BUTTON_FLAG, 2, 100, 100, 0.5));
        assert_eq!(s.click_key, EC_KEY_STYLUS_RIGHT);
        s.set_pen_button(PenButton::MiddleClick);
        let frame = s.on_event(&ev(ACTION_MOVE | BUTTON_FLAG, 2, 100, 100, 0.5)).unwrap();
        assert_eq!(last_value(&frame, ET_KEY, EC_KEY_STYLUS_RIGHT), Some(0));
        assert_eq!(last_value(&frame, ET_KEY, EC_KEY_STYLUS_MIDDLE), Some(1));
        assert_eq!(s.click_key, EC_KEY_STYLUS_MIDDLE);
    }

    #[test]
    fn eraser_pen_button_switches_tool_to_rubber() {
        let mut s = configured_engine();
        let frame = s.on_event(&ev(ACTION_HOVER_MOVE | BUTTON_FLAG, 2, 100, 100, 0.0)).unwrap();
        assert_eq!(s.active_tool, 2);
        assert_eq!(last_value(&frame, ET_KEY, EC_KEY_TOOL_RUBBER), Some(1));
    }

    #[test]
    fn swap_axis_rotates_tilt_with_position() {
        let mut s = configured_engine();
        let down = s.on_event(&ev(ACTION_DOWN, 2, 0, 0, 0.5)).unwrap();
        assert_eq!(last_value(&down, ET_ABSOLUTE, EC_ABSOLUTE_X), Some(0));
        assert_eq!(last_value(&down, ET_ABSOLUTE, ABS_TILT_X), Some(10));
        assert_eq!(last_value(&down, ET_ABSOLUTE, ABS_TILT_Y), Some(-20));

        s.set_swap_axis(true);
        let frame = s.on_event(&ev(ACTION_MOVE, 2, 0, 0, 0.5)).unwrap();
        assert_eq!(last_value(&frame, ET_ABSOLUTE, EC_ABSOLUTE_X), Some(0));
        assert!(last_value(&frame, ET_ABSOLUTE, EC_ABSOLUTE_Y).unwrap() > 65000);
        assert_eq!(last_value(&frame, ET_ABSOLUTE, ABS_TILT_X), Some(-20));
        assert_eq!(last_value(&frame, ET_ABSOLUTE, ABS_TILT_Y), Some(-10));
    }

    #[test]
    fn touching_uses_stream_timeout_not_hover_timeout() {
        let mut s = configured_engine();
        s.start_watchdog();
        s.on_event(&ev(ACTION_DOWN, 2, 100, 100, 0.5));
        s.last_event_ns.store(
            monotonic_ns().saturating_sub((HOVER_TIMEOUT_MS as u64 + 50) * 1_000_000),
            Ordering::Relaxed,
        );
        assert!(s.watchdog_tick().is_none());
        s.last_alive_ns.store(
            monotonic_ns().saturating_sub((STREAM_TIMEOUT_MS as u64 + 50) * 1_000_000),
            Ordering::Relaxed,
        );
        let frame = s.watchdog_tick().unwrap();
        assert_eq!(s.active_tool, -1);
        assert_eq!(syn_count(&frame), 1);
    }

    #[test]
    fn last_sample_matches_emitted_frame() {
        let mut s = configured_engine();
        let frame = s.on_event(&ev(ACTION_DOWN, 2, 1234, 5678, 0.25)).unwrap();
        let sample = s.last_sample().unwrap();
        assert_eq!(Some(sample.x), last_value(&frame, ET_ABSOLUTE, EC_ABSOLUTE_X));
        assert_eq!(Some(sample.y), last_value(&frame, ET_ABSOLUTE, EC_ABSOLUTE_Y));
        let pressure = last_value(&frame, ET_ABSOLUTE, EC_ABSOLUTE_PRESSURE).unwrap();
        assert_eq!(sample.pressure, pressure as f32 / 65535.0);
        assert_eq!(sample.tilt_x, last_value(&frame, ET_ABSOLUTE, ABS_TILT_X).unwrap());
        assert_eq!(sample.tilt_y, last_value(&frame, ET_ABSOLUTE, ABS_TILT_Y).unwrap());
        assert_eq!(sample.tool, 1);
        assert!(sample.touching);
        assert!(!sample.button_pressed);
        assert!(!sample.hovering);
        assert!(sample.timestamp_ns > 0);

        let eraser = s.on_event(&ev(ACTION_MOVE, 4, 1234, 5678, 0.25)).unwrap();
        let sample = s.last_sample().unwrap();
        assert_eq!(sample.tool, 2);
        assert!(sample.touching);
        assert_eq!(
            Some(sample.tilt_x),
            last_value(&eraser, ET_ABSOLUTE, ABS_TILT_X)
        );

        s.on_event(&ev(ACTION_UP, 4, 1234, 5678, 0.0));
        let sample = s.last_sample().unwrap();
        assert!(!sample.touching);
        assert!(sample.hovering);
        assert_eq!(sample.pressure, 0.0);

        let hover = s.on_event(&ev(ACTION_HOVER_MOVE, 2, 1000, 2000, 0.0)).unwrap();
        let sample = s.last_sample().unwrap();
        assert!(!sample.touching && sample.hovering);
        assert_eq!(Some(sample.x), last_value(&hover, ET_ABSOLUTE, EC_ABSOLUTE_X));
    }

    #[test]
    fn release_clears_sample_touch_state() {
        let mut s = configured_engine();
        s.on_event(&ev(ACTION_DOWN, 2, 100, 200, 0.5));
        assert!(s.last_sample().unwrap().touching);
        s.release_pen();
        let sample = s.last_sample().unwrap();
        assert!(!sample.touching);
        assert!(!sample.button_pressed);
        assert!(!sample.hovering);
        assert_eq!(sample.pressure, 0.0);
    }

    #[test]
    fn watchdog_lifts_hover_after_timeout() {
        let mut s = configured_engine();
        s.start_watchdog();
        s.on_event(&ev(ACTION_HOVER_MOVE, 2, 100, 100, 0.0));
        // Backdate last event beyond HOVER_TIMEOUT_MS.
        s.last_event_ns.store(
            monotonic_ns().saturating_sub((HOVER_TIMEOUT_MS as u64 + 50) * 1_000_000),
            Ordering::Relaxed,
        );
        let frame = s.watchdog_tick().unwrap();
        assert_eq!(syn_count(&frame), 1);
        assert_eq!(s.active_tool, -1);
    }
}
