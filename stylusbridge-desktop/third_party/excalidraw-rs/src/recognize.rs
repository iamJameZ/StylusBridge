//! Tells which shape a freehand stroke is meant to be. A port of Excalidraw's
//! `packages/element/src/convertToShape.ts`.

use crate::geom::*;
use crate::model::Kind;
use std::f64::consts::PI;

const SAMPLES: usize = 64;
/// Strokes smaller than this on screen aren't looked at.
const MIN_SIZE: f64 = 25.0;
const TURN_WINDOW: usize = 3;
const MIN_ARROW: f64 = 60.0;

/// Evenly spaced points along a line.
fn resample(pts: &[Pt], n: usize) -> Vec<Pt> {
    let total: f64 = pts.windows(2).map(|w| dist(w[0], w[1])).sum();
    let step = total / (n - 1) as f64;
    let mut out = vec![pts[0]];
    let mut walked = 0.0;
    for w in pts.windows(2) {
        let l = dist(w[0], w[1]);
        while out.len() < n && l > 0.0 && out.len() as f64 * step <= walked + l + 1e-10 {
            out.push(lerp(w[0], w[1], (out.len() as f64 * step - walked) / l));
        }
        walked += l;
    }
    out.resize(n, pts[pts.len() - 1]);
    out
}

fn moment(v: &[f64], n: i32) -> f64 {
    let mean = v.iter().sum::<f64>() / v.len() as f64;
    v.iter().map(|x| (x - mean).powi(n)).sum::<f64>() / v.len() as f64
}

/// The variances along the directions a stroke extends most and least in, and its
/// points' positions along the former.
fn principal(pts: &[Pt]) -> (f64, f64, Vec<f64>) {
    let n = pts.len() as f64;
    let c = mul(pts.iter().fold([0.0, 0.0], |a, p| add(a, *p)), 1.0 / n);
    let (mut xx, mut xy, mut yy) = (0.0, 0.0, 0.0);
    for p in pts {
        let [x, y] = sub(*p, c);
        (xx, xy, yy) = (xx + x * x / n, xy + x * y / n, yy + y * y / n);
    }
    let (mid, half) = ((xx + yy) / 2.0, ((xx - yy) / 2.0).hypot(xy));
    let a = (2.0 * xy).atan2(xx - yy) / 2.0;
    let along = pts.iter().map(|p| (p[0] - c[0]) * a.cos() + (p[1] - c[1]) * a.sin()).collect();
    (mid + half, (mid - half).max(0.0), along)
}

fn hull_area(pts: &[Pt]) -> f64 {
    let mut p = pts.to_vec();
    p.sort_by(|a, b| a[0].total_cmp(&b[0]).then(a[1].total_cmp(&b[1])));
    let half = |it: &mut dyn Iterator<Item = &Pt>| {
        let mut out: Vec<Pt> = vec![];
        for q in it {
            while let [.., a, b] = out[..]
                && (b[0] - a[0]) * (q[1] - a[1]) - (b[1] - a[1]) * (q[0] - a[0]) <= 0.0
            {
                out.pop();
            }
            out.push(*q);
        }
        out.pop();
        out
    };
    let mut hull = half(&mut p.iter());
    hull.extend(half(&mut p.iter().rev()));
    signed_area(&hull).abs()
}

/// How much of all turning happens at the four sharpest corners.
fn corner_share(pts: &[Pt]) -> f64 {
    let w = TURN_WINDOW;
    let mut turns: Vec<f64> = (w..pts.len() - w)
        .map(|i| {
            let (a, b) = (sub(pts[i], pts[i - w]), sub(pts[i + w], pts[i]));
            (a[0] * b[1] - a[1] * b[0]).atan2(a[0] * b[0] + a[1] * b[1]).abs()
        })
        .collect();
    let total: f64 = turns.iter().sum();
    if total == 0.0 {
        return 0.0;
    }
    let mut top = 0.0;
    for _ in 0..4 {
        let peak = (0..turns.len()).fold(0, |best, i| if turns[i] > turns[best] { i } else { best });
        let last = (peak + w).min(turns.len() - 1);
        for t in &mut turns[peak.saturating_sub(w)..=last] {
            top += std::mem::take(t);
        }
    }
    top / total
}

/// How far a stroke strays from the straight way to its farthest point, apart from
/// an arrowhead there.
fn shaft_deviation(pts: &[Pt]) -> f64 {
    let start = pts[0];
    let tip = pts.iter().copied().fold(start, |t, p| if dist(p, start) > dist(t, start) { p } else { t });
    let length = dist(start, tip);
    if length == 0.0 {
        return 0.0;
    }
    let off = pts
        .iter()
        .filter(|p| dist(**p, tip) > length * 0.5)
        .map(|p| dist(*p, closest_on_segment(*p, start, tip)))
        .fold(0.0, f64::max);
    off / length
}

fn classify(points: &[Pt]) -> Option<Kind> {
    let pts = resample(points, SAMPLES);
    let length: f64 = pts.windows(2).map(|w| dist(w[0], w[1])).sum();
    if length == 0.0 {
        return None;
    }
    if dist(pts[0], pts[SAMPLES - 1]) / length > 0.15 {
        let (major, minor, along) = principal(&pts);
        if minor / major > 0.25 || shaft_deviation(&pts) > 0.15 {
            return None;
        }
        // the strokes of an arrowhead pull the points towards one end
        let skew = moment(&along, 3) / moment(&along, 2).powf(1.5);
        return Some(if skew.abs() >= 0.3 { Kind::Arrow } else { Kind::Line });
    }
    let b = Bounds::from_points(pts.iter().copied());
    let kurtosis = |k: usize| {
        let v: Vec<f64> = pts.iter().map(|p| p[k]).collect();
        moment(&v, 4) / moment(&v, 2).powi(2)
    };
    let seen = [hull_area(&pts) / (b.width() * b.height()), corner_share(&pts), kurtosis(0) * kurtosis(1)];
    let shapes = [
        (Kind::Rectangle, [1.0, 0.95, 1.83]),
        (Kind::Diamond, [0.5, 0.95, 3.24]),
        (Kind::Ellipse, [PI / 4.0, 0.55, 2.25]),
    ];
    let mut best = (1.5, None);
    for (kind, typical) in shapes {
        let d = (0..3).map(|i| ((seen[i] - typical[i]) / [0.2, 0.2, 0.7][i]).powi(2)).sum::<f64>().sqrt();
        if d < best.0 {
            best = (d, Some(kind));
        }
    }
    best.1
}

/// The shape a stroke looks like: its kind, and the corners of its box, or the ends
/// of a line. `was_arrow` tells that it was taken for an arrow so far; it's nothing
/// else then, as going on with an arrow's head can look like anything.
pub fn recognize(points: &[Pt], was_arrow: bool, zoom: f64) -> Option<(Kind, Pt, Pt)> {
    let b = Bounds::from_points(points.iter().copied());
    if points.len() < 3 || b.width().max(b.height()) * zoom < MIN_SIZE {
        return None;
    }
    let kind = classify(points)?;
    if was_arrow && kind != Kind::Arrow {
        return None;
    }
    let start = points[0];
    match kind {
        Kind::Line => Some((kind, start, points[points.len() - 1])),
        Kind::Arrow => {
            // the point nearest to the farthest of the box's corners and sides
            let (m, [cx, cy]) = (b.corners(), b.center());
            let far = m
                .into_iter()
                .chain([[cx, b.y1], [b.x2, cy], [cx, b.y2], [b.x1, cy]])
                .max_by(|p, q| dist(*p, start).total_cmp(&dist(*q, start)))?;
            let end = points.iter().copied().min_by(|p, q| dist(*p, far).total_cmp(&dist(*q, far)))?;
            Some((if dist(start, end) < MIN_ARROW { Kind::Line } else { kind }, start, end))
        }
        _ => Some((kind, [b.x1, b.y1], [b.x2, b.y2])),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A hand-drawn line through some points: dense and slightly off.
    fn stroke(corners: &[Pt]) -> Vec<Pt> {
        let mut out = vec![];
        for w in corners.windows(2) {
            let n = (dist(w[0], w[1]) / 5.0).ceil() as usize;
            for i in 0..n {
                let k = out.len() as f64;
                out.push(add(lerp(w[0], w[1], i as f64 / n as f64), [(k * 0.9).sin(), (k * 0.7).cos()]));
            }
        }
        out.push(corners[corners.len() - 1]);
        out
    }

    fn kind(pts: &[Pt]) -> Option<Kind> {
        recognize(pts, false, 1.0).map(|r| r.0)
    }

    #[test]
    fn drawn_shapes_are_recognized() {
        let rect = stroke(&[[0.0, 0.0], [200.0, 4.0], [203.0, 120.0], [2.0, 118.0], [1.0, 6.0]]);
        assert_eq!(kind(&rect), Some(Kind::Rectangle));
        let diamond = stroke(&[[100.0, 0.0], [200.0, 70.0], [98.0, 140.0], [0.0, 71.0], [97.0, 4.0]]);
        assert_eq!(kind(&diamond), Some(Kind::Diamond));
        let round: Vec<Pt> = (0..=60).map(|i| (i as f64 / 60.0 * PI * 1.98).sin_cos()).map(|(y, x)| [x * 90.0, y * 60.0]).collect();
        assert_eq!(kind(&stroke(&round)), Some(Kind::Ellipse));
        assert_eq!(kind(&stroke(&[[0.0, 0.0], [150.0, 80.0]])), Some(Kind::Line));
        let arrow = stroke(&[[0.0, 0.0], [200.0, 0.0], [165.0, -25.0], [200.0, 0.0], [165.0, 25.0]]);
        let (kind_, start, end) = recognize(&arrow, false, 1.0).unwrap();
        assert_eq!(kind_, Kind::Arrow);
        assert!(dist(start, [0.0, 1.0]) < 2.0 && dist(end, [200.0, 0.0]) < 20.0, "{start:?} {end:?}");
    }

    #[test]
    fn scribbles_are_not() {
        assert_eq!(kind(&stroke(&[[0.0, 0.0], [90.0, 100.0], [180.0, 0.0], [270.0, 100.0]])), None);
        assert_eq!(kind(&stroke(&[[0.0, 0.0], [10.0, 5.0], [20.0, 0.0]])), None, "too small");
        assert_eq!(kind(&[[0.0, 0.0]; 5]), None);
    }
}
