//! Freehand strokes: ports of perfect-freehand 1.2.0 (MIT, (c) 2021 Stephen Ruiz)
//! for pressure-sensitive strokes, and of the centreline smoothing of Excalidraw's
//! `laser-pointer` package for constant-width ones.

use crate::geom::{Pt, add, dist, lerp, mul, rotate, sub};

const FIXED_PI: f64 = std::f64::consts::PI + 0.0001;
const PRESSURE_RATE: f64 = 0.275;

pub const SIZE_FACTOR: f64 = 4.25;
/// Radius of a constant-width stroke relative to `strokeWidth`.
pub const CONSTANT_RADIUS_FACTOR: f64 = 1.4;
const THINNING: f64 = 0.6;
const SMOOTHING: f64 = 0.5;

struct StrokePoint {
    point: Pt,
    pressure: f64,
    vector: Pt,
    distance: f64,
    running: f64,
}

fn uni(a: Pt) -> Pt {
    let l = a[0].hypot(a[1]);
    [a[0] / l, a[1] / l]
}
fn per(a: Pt) -> Pt {
    [a[1], -a[0]]
}
fn dot(a: Pt, b: Pt) -> f64 {
    a[0] * b[0] + a[1] * b[1]
}

fn stroke_points(input: &[(Pt, Option<f64>)], size: f64, streamline: f64) -> Vec<StrokePoint> {
    let Some(&first) = input.first() else { return vec![] };
    let t = 0.15 + (1.0 - streamline) * 0.85;
    let mut pts = input.to_vec();
    if pts.len() == 2 {
        let last = pts[1];
        pts.pop();
        for i in 1..5 {
            let k = i as f64 / 4.0;
            // interpolation drops the pressure when either end has none
            pts.push((lerp(first.0, last.0, k), None));
        }
    }
    if pts.len() == 1 {
        pts.push((add(first.0, [1.0, 1.0]), first.1));
    }
    let mut out = vec![StrokePoint {
        point: pts[0].0,
        pressure: pts[0].1.unwrap_or(0.25),
        vector: [1.0, 1.0],
        distance: 0.0,
        running: 0.0,
    }];
    let (mut reached, mut running) = (false, 0.0);
    let mut prev = pts[0].0;
    let max = pts.len() - 1;
    for (i, &(p, pressure)) in pts.iter().enumerate().skip(1) {
        let point = if i == max { p } else { lerp(prev, p, t) };
        if point == prev {
            continue;
        }
        let distance = dist(point, prev);
        running += distance;
        if i < max && !reached {
            if running < size {
                continue;
            }
            reached = true;
        }
        out.push(StrokePoint {
            point,
            pressure: pressure.unwrap_or(0.5),
            vector: uni(sub(prev, point)),
            distance,
            running,
        });
        prev = point;
    }
    out[0].vector = out.get(1).map_or([0.0, 0.0], |p| p.vector);
    out
}

/// The outline polygon of a variable-width stroke.
pub fn variable_outline(
    points: &[Pt],
    pressures: Option<&[f64]>,
    stroke_width: f64,
    streamline: f64,
) -> Vec<Pt> {
    let simulate = pressures.is_none();
    let input: Vec<_> = points
        .iter()
        .enumerate()
        .map(|(i, p)| (*p, pressures.and_then(|v| v.get(i).copied())))
        .collect();
    let size = stroke_width * SIZE_FACTOR;
    let pts = stroke_points(&input, size, streamline);
    if pts.is_empty() || size <= 0.0 {
        return vec![];
    }
    let radius_for = |p: f64| {
        let t = 0.5 - THINNING * (0.5 - p);
        size * (t * std::f64::consts::PI / 2.0).sin()
    };
    let simulated = |prev: f64, distance: f64| {
        let sp = (distance / size).min(1.0);
        let rp = (1.0 - sp).min(1.0);
        (prev + (rp - prev) * (sp * PRESSURE_RATE)).min(1.0)
    };
    let n = pts.len();
    let total = pts[n - 1].running;
    let min_dist = (size * SMOOTHING).powi(2);
    let (mut left, mut right): (Vec<Pt>, Vec<Pt>) = (vec![], vec![]);
    let mut prev_pressure = pts.iter().take(10).fold(pts[0].pressure, |acc, c| {
        let p = if simulate { simulated(acc, c.distance) } else { c.pressure };
        (acc + p) / 2.0
    });
    let mut radius = radius_for(pts[n - 1].pressure);
    let mut first_radius = None;
    let mut prev_vector = pts[0].vector;
    let (mut pl, mut pr) = (pts[0].point, pts[0].point);
    let mut prev_sharp = false;
    for i in 0..n {
        let StrokePoint { point, vector, distance, running, mut pressure } = pts[i];
        if i < n - 1 && total - running < 3.0 {
            continue;
        }
        if simulate {
            pressure = simulated(prev_pressure, distance);
        }
        radius = radius_for(pressure).max(0.01);
        first_radius.get_or_insert(radius);
        let next = if i < n - 1 { pts[i + 1].vector } else { vector };
        let next_dpr = if i < n - 1 { dot(vector, next) } else { 1.0 };
        let sharp = dot(vector, prev_vector) < 0.0 && !prev_sharp;
        let next_sharp = next_dpr < 0.0;
        if sharp || next_sharp {
            let offset = mul(per(prev_vector), radius);
            let (mut tl, mut tr) = (pl, pr);
            let mut t = 0.0;
            while t <= 1.0 {
                tl = rotate(sub(point, offset), point, FIXED_PI * t);
                left.push(tl);
                tr = rotate(add(point, offset), point, -FIXED_PI * t);
                right.push(tr);
                t += 1.0 / 13.0;
            }
            (pl, pr) = (tl, tr);
            if next_sharp {
                prev_sharp = true;
            }
            continue;
        }
        prev_sharp = false;
        if i == n - 1 {
            let offset = mul(per(vector), radius);
            left.push(sub(point, offset));
            right.push(add(point, offset));
            continue;
        }
        let offset = mul(per(lerp(next, vector, next_dpr)), radius);
        let (tl, tr) = (sub(point, offset), add(point, offset));
        if i <= 1 || dist(pl, tl).powi(2) > min_dist {
            left.push(tl);
            pl = tl;
        }
        if i <= 1 || dist(pr, tr).powi(2) > min_dist {
            right.push(tr);
            pr = tr;
        }
        prev_pressure = pressure;
        prev_vector = vector;
    }
    let first = pts[0].point;
    if n == 1 {
        let r = first_radius.unwrap_or(radius);
        let start = add(first, mul(uni(per([-1.0, -1.0])), -r));
        return steps(1.0 / 13.0, true).map(|t| rotate(start, first, FIXED_PI * 2.0 * t)).collect();
    }
    let last = pts[n - 1].point;
    let direction = per(mul(pts[n - 1].vector, -1.0));
    let tip = add(last, mul(direction, radius));
    let mut out = left;
    out.extend(steps(1.0 / 29.0, false).map(|t| rotate(tip, last, FIXED_PI * 3.0 * t)));
    let anchor = right.first().copied();
    out.extend(right.into_iter().rev());
    if let Some(a) = anchor {
        out.extend(steps(1.0 / 13.0, true).map(|t| rotate(a, first, FIXED_PI * t)));
    }
    out
}

/// `for (t = step; t < 1; t += step)`, accumulating like the original does.
fn steps(step: f64, inclusive: bool) -> impl Iterator<Item = f64> {
    std::iter::successors(Some(step), move |t| Some(t + step))
        .take_while(move |t| if inclusive { *t <= 1.0 } else { *t < 1.0 })
}

/// The smoothed centreline of a constant-width stroke.
pub fn constant_centerline(points: &[Pt], streamline: f64) -> Vec<Pt> {
    let mut out: Vec<Pt> = vec![];
    let mut prev = None;
    for &p in points {
        if prev == Some(p) {
            continue;
        }
        prev = Some(p);
        match out.last() {
            Some(&l) if streamline > 0.0 => out.push(lerp(l, p, 1.0 - streamline)),
            _ => out.push(p),
        }
    }
    out
}
