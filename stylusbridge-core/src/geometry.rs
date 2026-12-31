//! Cached screen/tablet coordinate mapping.
//!
//! Reproduces `VirtualStylus::handleAccessoryEventData` section 3 in
//! `virtualstylus.cpp` (multi-monitor target rectangle, keep-proportions active
//! area, swap-axis rotation, clamping) plus the legacy stretched/fixed fallback
//! from `displayscreentranslator.cpp`. All derived values are recomputed only
//! when settings change, never per pen sample.

use crate::pressure::ABS_MAX_VAL;

const ACTION_HOVER_ENTER: u8 = 9;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

impl Rect {
    pub fn is_empty(&self) -> bool {
        self.width <= 0 || self.height <= 0
    }

    fn right(&self) -> i32 {
        self.x + self.width - 1
    }

    fn bottom(&self) -> i32 {
        self.y + self.height - 1
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DisplayStyle {
    Stretched,
    Fixed,
    TargetScreen,
}

#[derive(Debug, Clone)]
pub struct Geometry {
    pub style: DisplayStyle,
    pub target_screen: Rect,
    pub total_desktop: Rect,
    pub input_width: i32,
    pub input_height: i32,
    pub tablet_size: Option<(i32, i32)>,
    pub swap_axis: bool,
    pub keep_proportions: bool,
    /// Legacy `DisplayScreenTranslator` screen size for Stretched/Fixed fallback.
    pub legacy_screen: (i32, i32),
    active_area: (f64, f64),
}

impl Default for Geometry {
    fn default() -> Self {
        Self {
            style: DisplayStyle::TargetScreen,
            target_screen: Rect::default(),
            total_desktop: Rect::default(),
            input_width: 32767,
            input_height: 32767,
            tablet_size: None,
            swap_axis: false,
            keep_proportions: false,
            legacy_screen: (0, 0),
            active_area: (1.0, 1.0),
        }
    }
}

impl Geometry {
    pub fn set_target_screen(&mut self, rect: Rect) {
        self.target_screen = rect;
        self.recompute();
    }

    pub fn set_total_desktop(&mut self, rect: Rect) {
        self.total_desktop = rect;
        self.recompute();
    }

    pub fn set_input_resolution(&mut self, w: i32, h: i32) {
        self.input_width = w;
        self.input_height = h;
        self.recompute();
    }

    pub fn set_tablet_size(&mut self, w: i32, h: i32) -> bool {
        if w <= 0 || h <= 0 || self.tablet_size == Some((w, h)) {
            return false;
        }
        self.tablet_size = Some((w, h));
        self.recompute();
        true
    }

    pub fn set_swap_axis(&mut self, swap: bool) {
        self.swap_axis = swap;
        self.recompute();
    }

    pub fn set_keep_proportions(&mut self, keep: bool) {
        self.keep_proportions = keep;
        self.recompute();
    }

    pub fn active_area(&self) -> (f64, f64) {
        self.active_area
    }

    fn recompute(&mut self) {
        let (tw, th) = match self.tablet_size {
            Some((w, h)) if w > 0 && h > 0 && !self.target_screen.is_empty() => (w, h),
            _ => {
                self.active_area = (1.0, 1.0);
                return;
            }
        };

        if !self.keep_proportions {
            self.active_area = (1.0, 1.0);
            return;
        }

        // QSizeF screen.scaled(tablet, Qt::KeepAspectRatio): scale the screen
        // to fit inside the tablet, keeping its aspect ratio.
        let (sw, sh) = if self.swap_axis {
            (self.target_screen.height as f64, self.target_screen.width as f64)
        } else {
            (self.target_screen.width as f64, self.target_screen.height as f64)
        };
        let scale = (tw as f64 / sw).min(th as f64 / sh);
        let used_w = sw * scale;
        let used_h = sh * scale;
        self.active_area = (used_w / tw as f64, used_h / th as f64);
    }

    /// Maps raw tablet coordinates into kernel `ABS_X`/`ABS_Y` (0..65535).
    #[inline]
    pub fn map(&self, x: i32, y: i32) -> (i32, i32) {
        if self.style != DisplayStyle::TargetScreen
            || self.target_screen.is_empty()
            || self.input_width <= 0
            || self.input_height <= 0
        {
            return self.map_legacy(x, y);
        }

        let (calc_x, calc_y, max_x, max_y) = if self.swap_axis {
            (y as f64, (self.input_width - x) as f64, self.input_height as f64, self.input_width as f64)
        } else {
            (x as f64, y as f64, self.input_width as f64, self.input_height as f64)
        };

        let mut x_percent = calc_x / max_x;
        let mut y_percent = calc_y / max_y;

        let (area_w, area_h) = if self.swap_axis {
            (self.active_area.1, self.active_area.0)
        } else {
            self.active_area
        };
        x_percent = (x_percent - 0.5) / area_w + 0.5;
        y_percent = (y_percent - 0.5) / area_h + 0.5;

        let target = self.target_screen;
        let monitor_x = (target.x as f64 + x_percent * target.width as f64)
            .clamp(target.x as f64, target.right() as f64);
        let monitor_y = (target.y as f64 + y_percent * target.height as f64)
            .clamp(target.y as f64, target.bottom() as f64);

        let total = if self.total_desktop.is_empty() {
            target
        } else {
            self.total_desktop
        };
        let global_x = monitor_x - total.x as f64;
        let global_y = monitor_y - total.y as f64;
        let final_x = (global_x / total.width.max(1) as f64 * ABS_MAX_VAL as f64) as i32;
        let final_y = (global_y / total.height.max(1) as f64 * ABS_MAX_VAL as f64) as i32;
        (final_x.clamp(0, ABS_MAX_VAL), final_y.clamp(0, ABS_MAX_VAL))
    }

    fn map_legacy(&self, x: i32, y: i32) -> (i32, i32) {
        let (sw, sh) = self.legacy_screen;
        let (iw, ih) = (self.input_width.max(1) as f64, self.input_height.max(1) as f64);
        let stretched = |pos: i32, size: f64| ((pos as f64 / size) * ABS_MAX_VAL as f64) as i32;

        match self.style {
            DisplayStyle::Fixed => {
                let fixed = |pos: i32, size: f64, main: i32| {
                    let diff = main as f64 - size;
                    if diff >= 0.0 {
                        (((diff / 2.0 + pos as f64) / main.max(1) as f64) * ABS_MAX_VAL as f64) as i32
                    } else {
                        stretched(pos, size)
                    }
                };
                (fixed(x, iw, sw), fixed(y, ih, sh))
            }
            _ => (stretched(x, iw), stretched(y, ih)),
        }
    }

    /// True if the action is a position event carrying x/y data.
    /// Mirrors `isPositionEvent` in `virtualstylus.cpp`: DOWN(0), MOVE(2),
    /// UP(4), HOVER_MOVE(7), HOVER_ENTER(9). HOVER_EXIT(10) lifts the pen.
    #[inline]
    pub fn is_position_action(action: u8) -> bool {
        matches!(action, 0 | 2 | 4 | 7 | ACTION_HOVER_ENTER)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn full_screen_stretch() {
        let mut g = Geometry::default();
        g.set_total_desktop(Rect { x: 0, y: 0, width: 1920, height: 1080 });
        g.set_target_screen(Rect { x: 0, y: 0, width: 1920, height: 1080 });
        g.set_input_resolution(32767, 32767);
        assert_eq!(g.map(0, 0), (0, 0));
        // Matches virtualstylus.cpp clamping to QRect::right()/bottom().
        assert_eq!(g.map(32767, 32767), (65500, 65474));
    }

    #[test]
    fn multi_monitor_offset() {
        let mut g = Geometry::default();
        g.set_total_desktop(Rect { x: 0, y: 0, width: 3840, height: 1080 });
        g.set_target_screen(Rect { x: 1920, y: 0, width: 1920, height: 1080 });
        g.set_input_resolution(32767, 32767);
        let (x, y) = g.map(16383, 0);
        assert!(x > ABS_MAX_VAL / 2 && y == 0);
    }

    #[test]
    fn keep_proportions_centers_active_area() {
        let mut g = Geometry::default();
        g.set_total_desktop(Rect { x: 0, y: 0, width: 1920, height: 1080 });
        g.set_target_screen(Rect { x: 0, y: 0, width: 1920, height: 1080 });
        g.set_input_resolution(32767, 32767);
        g.set_tablet_size(1000, 1000);
        g.set_keep_proportions(true);
        let (area_w, area_h) = g.active_area();
        assert!((area_w - 1.0).abs() < 1e-9);
        assert!((area_h - 1080.0 / 1920.0).abs() < 1e-9);
        // Center of tablet maps to center of screen.
        let (x, y) = g.map(16383, 16383);
        assert!((x - ABS_MAX_VAL / 2).abs() <= 2 && (y - ABS_MAX_VAL / 2).abs() <= 2);
    }

    #[test]
    fn legacy_stretched() {
        let mut g = Geometry::default();
        g.style = DisplayStyle::Stretched;
        g.set_input_resolution(1000, 1000);
        g.legacy_screen = (2000, 2000);
        assert!((g.map(500, 250).0 - ABS_MAX_VAL / 2).abs() <= 1);
        assert!((g.map(500, 250).1 - ABS_MAX_VAL / 4).abs() <= 1);
    }
}
