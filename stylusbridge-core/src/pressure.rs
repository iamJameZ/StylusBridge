//! Editable pressure curve: Fritsch–Carlson monotone cubic interpolation plus a
//! precomputed 4097-entry lookup table for O(1) per-sample evaluation.
//!
//! Behavior and serialization match InkBridge's `PressureCurve` in
//! `pressuretranslator.cpp` so existing pressure settings remain valid.

use std::array;

pub const POINT_COUNT: usize = 4;
pub const ABS_MAX_VAL: i32 = 65535;
const MIN_GAP: f64 = 0.02;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Point {
    pub x: f64,
    pub y: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PressureCurve {
    pub points: [Point; POINT_COUNT],
    slopes: [f64; POINT_COUNT],
}

impl Default for PressureCurve {
    fn default() -> Self {
        Self::linear()
    }
}

impl PressureCurve {
    pub fn linear() -> Self {
        Self::new([
            Point { x: 0.0, y: 0.0 },
            Point { x: 1.0 / 3.0, y: 1.0 / 3.0 },
            Point { x: 2.0 / 3.0, y: 2.0 / 3.0 },
            Point { x: 1.0, y: 1.0 },
        ])
    }

    pub fn soft() -> Self {
        Self::new([
            Point { x: 0.0, y: 0.0 },
            Point { x: 0.25, y: 0.45 },
            Point { x: 0.6, y: 0.8 },
            Point { x: 1.0, y: 1.0 },
        ])
    }

    pub fn firm() -> Self {
        Self::new([
            Point { x: 0.0, y: 0.0 },
            Point { x: 0.4, y: 0.2 },
            Point { x: 0.75, y: 0.55 },
            Point { x: 1.0, y: 1.0 },
        ])
    }

    pub fn from_sliders(sensitivity: i32, min_pressure: i32) -> Self {
        let exponent = (sensitivity as f64 / 50.0).clamp(0.2, 2.0);
        let start = (min_pressure as f64 / 100.0).clamp(0.0, 0.6);
        if exponent == 1.0 && start == 0.0 {
            return Self::linear();
        }
        let point = |y: f64| Point {
            x: start + (1.0 - start) * y.powf(exponent),
            y,
        };
        Self::new([
            Point { x: start, y: 0.0 },
            point(0.16),
            point(0.44),
            Point { x: 1.0, y: 1.0 },
        ])
    }

    pub fn new(points: [Point; POINT_COUNT]) -> Self {
        let mut curve = Self {
            points,
            slopes: [0.0; POINT_COUNT],
        };
        curve.update_slopes();
        curve
    }

    fn update_slopes(&mut self) {
        let mut secant = [0.0; POINT_COUNT - 1];
        for i in 0..POINT_COUNT - 1 {
            secant[i] = (self.points[i + 1].y - self.points[i].y)
                / (self.points[i + 1].x - self.points[i].x);
        }
        self.slopes[0] = secant[0];
        self.slopes[POINT_COUNT - 1] = secant[POINT_COUNT - 2];
        for i in 1..POINT_COUNT - 1 {
            self.slopes[i] = (secant[i - 1] + secant[i]) / 2.0;
        }
        for i in 0..POINT_COUNT - 1 {
            if secant[i] <= 0.0 {
                self.slopes[i] = 0.0;
                self.slopes[i + 1] = 0.0;
                continue;
            }
            let len = ((self.slopes[i] / secant[i]).powi(2)
                + (self.slopes[i + 1] / secant[i]).powi(2))
            .sqrt();
            if len > 3.0 {
                self.slopes[i] *= 3.0 / len;
                self.slopes[i + 1] *= 3.0 / len;
            }
        }
    }

    /// Monotone cubic Hermite evaluation, clamped to [0, 1].
    pub fn evaluate(&self, input: f64) -> f64 {
        if input < self.points[0].x {
            return 0.0;
        }
        if input >= self.points[POINT_COUNT - 1].x {
            return self.points[POINT_COUNT - 1].y;
        }
        let mut i = 0;
        while input >= self.points[i + 1].x {
            i += 1;
        }
        let a = self.points[i];
        let b = self.points[i + 1];
        let h = b.x - a.x;
        let t = (input - a.x) / h;
        let t2 = t * t;
        let t3 = t2 * t;
        let y = (2.0 * t3 - 3.0 * t2 + 1.0) * a.y
            + (t3 - 2.0 * t2 + t) * h * self.slopes[i]
            + (3.0 * t2 - 2.0 * t3) * b.y
            + (t3 - t2) * h * self.slopes[i + 1];
        y.clamp(0.0, 1.0)
    }

    pub fn move_point(&mut self, index: usize, target: Point) {
        if index >= POINT_COUNT {
            return;
        }
        let first = index == 0;
        let last = index == POINT_COUNT - 1;
        let min_x = if first { 0.0 } else { self.points[index - 1].x + MIN_GAP };
        let max_x = if last { 1.0 } else { self.points[index + 1].x - MIN_GAP };
        let min_y = if first { 0.0 } else { self.points[index - 1].y };
        let max_y = if last { 1.0 } else { self.points[index + 1].y };
        self.points[index] = Point {
            x: min_x.max(target.x.min(max_x)),
            y: min_y.max(target.y.min(max_y)),
        };
        self.update_slopes();
    }

    pub fn to_string(&self) -> String {
        self.points
            .iter()
            .map(|p| format!("{} {}", p.x, p.y))
            .collect::<Vec<_>>()
            .join("; ")
    }

    pub fn from_string(text: &str) -> Self {
        let parts: Vec<&str> = text.split(';').collect();
        if parts.len() != POINT_COUNT {
            return Self::linear();
        }
        let mut points: Vec<Point> = Vec::with_capacity(POINT_COUNT);
        for part in parts {
            let xy: Vec<&str> = part.trim().split_whitespace().collect();
            let (Ok(x), Ok(y)) = (xy.first().unwrap_or(&"").parse::<f64>(), xy.get(1).unwrap_or(&"").parse::<f64>()) else {
                return Self::linear();
            };
            let previous = points.last().copied().unwrap_or(Point { x: -1.0, y: 0.0 });
            let valid = (0.0..=1.0).contains(&x)
                && y <= 1.0
                && x - previous.x > MIN_GAP / 2.0
                && y >= previous.y;
            if !valid {
                return Self::linear();
            }
            points.push(Point { x, y });
        }
        Self::new(array::from_fn(|i| points[i]))
    }
}

/// Immutable lookup table built once whenever the curve changes.
/// Index `i` holds the 0..65535 output for raw Android pressure `i / 4096.0`.
pub struct PressureLut {
    table: [u16; 4097],
}

impl PressureLut {
    pub fn from_curve(curve: &PressureCurve) -> Self {
        let mut table = [0u16; 4097];
        for (i, slot) in table.iter_mut().enumerate() {
            *slot = (curve.evaluate(i as f64 / 4096.0) * ABS_MAX_VAL as f64) as u16;
        }
        Self { table }
    }

    #[inline]
    pub fn evaluate(&self, raw_pressure: i32) -> i32 {
        let idx = raw_pressure.clamp(0, 4096) as usize;
        self.table[idx] as i32
    }

    #[inline]
    pub fn evaluate_float(&self, normalized_pressure: f32) -> i32 {
        let idx = ((normalized_pressure * 4096.0).round() as i32).clamp(0, 4096) as usize;
        self.table[idx] as i32
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presets_and_linear() {
        for i in 0..=100 {
            let x = i as f64 / 100.0;
            assert!((PressureCurve::linear().evaluate(x) - x).abs() < 1e-9);
        }
        assert!(PressureCurve::soft().evaluate(0.25) > 0.25);
        assert!(PressureCurve::firm().evaluate(0.4) < 0.4);
        assert_eq!(PressureCurve::from_sliders(50, 0), PressureCurve::linear());
    }

    #[test]
    fn monotone_and_bounded() {
        for preset in [PressureCurve::soft(), PressureCurve::linear(), PressureCurve::firm()] {
            let mut prev = 0.0;
            for i in 0..=4096 {
                let v = preset.evaluate(i as f64 / 4096.0);
                assert!((0.0..=1.0).contains(&v));
                assert!(v >= prev - 1e-9);
                prev = v;
            }
        }
    }

    #[test]
    fn serialization_round_trip() {
        let curve = PressureCurve::from_sliders(30, 12);
        assert_eq!(PressureCurve::from_string(&curve.to_string()), curve);
        assert_eq!(PressureCurve::from_string("garbage"), PressureCurve::linear());
    }

    #[test]
    fn lut_matches_curve() {
        let curve = PressureCurve::soft();
        let lut = PressureLut::from_curve(&curve);
        assert_eq!(lut.evaluate(0), 0);
        assert_eq!(lut.evaluate(4096), ABS_MAX_VAL);
        for i in 0..=4096 {
            let expected = (curve.evaluate(i as f64 / 4096.0) * ABS_MAX_VAL as f64) as i32;
            assert_eq!(lut.evaluate(i), expected);
        }
    }
}
