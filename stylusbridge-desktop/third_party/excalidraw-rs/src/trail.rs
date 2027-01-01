//! The lines that the laser pointer and the eraser leave behind for a moment. They get thinner
//! towards their ends, and are as long however often the mouse reports where it is.

use crate::geom::*;
use egui::{Color32, Mesh, Pos2, Rect, pos2, vec2};

/// How a trail looks. The numbers are the original's.
pub struct Look {
    /// Half its width, in pixels.
    pub radius: f32,
    /// After how many seconds nothing is left of it.
    pub time: f64,
    /// How long it gets, in pictures of a screen that shows 60 in a second.
    pub length: f64,
    /// How much of the way to the mouse it goes each time. The less, the smoother it is.
    pub follow: f64,
}

pub const LASER: Look = laser(1.0);
pub const ERASER: Look = Look { radius: 5.0, time: 0.2, length: 10.0, follow: 0.8 };

/// The laser's, for a line that's gone after so many seconds. It gets longer the longer it stays.
pub const fn laser(time: f64) -> Look {
    Look { radius: 2.0, time, length: 50.0 * time, follow: 0.6 }
}

struct Spot {
    at: Pt,
    time: f64,
    /// How many pictures of the mouse moving came before it.
    count: f64,
}

/// Where the mouse was, and when.
pub struct Trail {
    spots: Vec<Spot>,
    /// Whether the mouse was let go.
    pub done: bool,
}

impl Trail {
    pub fn new(at: Pt, time: f64) -> Self {
        Trail { spots: vec![Spot { at, time, count: 0.0 }], done: false }
    }

    /// The mouse moved to `p`. Steps shorter than `least` wait for the next: they're mostly
    /// the mouse's rounding, which would make the line shake.
    pub fn follow(&mut self, p: Pt, time: f64, least: f64, look: &Look) {
        let Some(last) = self.spots.last() else { return };
        if dist(last.at, p) >= least {
            self.push(lerp(last.at, p, look.follow), time);
        }
    }

    /// The mouse was let go at `p`.
    pub fn end(&mut self, p: Pt, time: f64) {
        self.push(p, time);
        self.done = true;
    }

    fn push(&mut self, at: Pt, time: f64) {
        // several in one picture count as one, like in the original, which only hears of the last
        let count = self.spots.last().map_or(0.0, |l| l.count + ((time - l.time) * 60.0).clamp(0.0, 1.0));
        self.spots.push(Spot { at, time, count });
    }

    /// Forgets what's no longer seen. Returns whether anything is left.
    pub fn fade(&mut self, now: f64, look: &Look) -> bool {
        let gone = self.spots.iter().take_while(|s| now - s.time >= look.time).count();
        // the mouse goes on from the last one
        let keep = if self.done { 0 } else { 1 };
        self.spots.drain(..gone.min(self.spots.len() - keep));
        self.spots.len() > keep || !self.done
    }

    /// Whether it's still getting thinner.
    pub fn fades(&self, now: f64, look: &Look) -> bool {
        self.spots.last().is_some_and(|s| now - s.time < look.time)
    }

    /// The line up to the mouse, if that isn't let go: points on the screen and half the width there.
    pub fn line(&self, now: f64, look: &Look, mouse: Option<Pos2>, screen: impl Fn(Pt) -> Pos2) -> Vec<(Pos2, f32)> {
        let Some(last) = self.spots.last() else { return vec![] };
        let ease = |k: f64| 1.0 - (1.0 - k.clamp(0.0, 1.0)).powi(4);
        let radius = |count: f64, time: f64| {
            let (length, time) = (1.0 - (last.count - count) / look.length, 1.0 - (now - time) / look.time);
            look.radius * ease(length.min(time)) as f32
        };
        let mut pts: Vec<(Pos2, f32)> = vec![];
        let mut before = &self.spots[0];
        for same in self.spots.chunk_by(|a, b| a.time == b.time) {
            // those of one picture came one after another, or the width would go in steps
            for (i, s) in same.iter().enumerate() {
                let k = (i + 1) as f64 / same.len() as f64;
                let (count, time) = (before.count + (s.count - before.count) * k, before.time + (s.time - before.time) * k);
                pts.push((screen(s.at), radius(count, time)));
            }
            before = &same[same.len() - 1];
        }
        pts.extend(mouse.filter(|_| !self.done).map(|p| (p, radius(last.count, last.time))));
        even(&mut pts);
        curve(&pts)
    }
}

/// Takes the shaking out of points that are close together: a mouse only tells whole pixels.
fn even(pts: &mut [(Pos2, f32)]) {
    for _ in 0..6 {
        let Some(mut before) = pts.first().map(|p| p.0) else { return };
        for i in 1..pts.len().max(1) - 1 {
            let (p, next) = (pts[i].0, pts[i + 1].0);
            let near = (1.0 - before.distance(p).max(p.distance(next)) / 10.0).max(0.0);
            pts[i].0 += ((before - p) + (next - p)) * 0.25 * near;
            before = p;
        }
    }
}

/// Rounds the corners of a line: it goes through the middles between its points.
fn curve(pts: &[(Pos2, f32)]) -> Vec<(Pos2, f32)> {
    let mix = |a: (Pos2, f32), b: (Pos2, f32), t: f32| (a.0.lerp(b.0, t), a.1 + (b.1 - a.1) * t);
    let (Some(first), Some(last)) = (pts.first(), pts.last()) else { return vec![] };
    let mut out = vec![*first];
    for w in pts.windows(3) {
        let (a, b) = (mix(w[0], w[1], 0.5), mix(w[1], w[2], 0.5));
        let steps = ((a.0.distance(w[1].0) + w[1].0.distance(b.0)) / 3.0).ceil().clamp(1.0, 24.0);
        for i in 0..=steps as usize {
            let t = i as f32 / steps;
            let p = mix(mix(a, w[1], t), mix(w[1], b, t), t);
            // closer ones only take time
            if out.last().is_none_or(|l| l.0.distance(p.0) >= 1.5) {
                out.push(p);
            }
        }
    }
    out.push(*last);
    out
}

/// A line with soft edges, as wide as it says at each point. Where it crosses itself it's no darker.
pub fn paint(line: &[(Pos2, f32)], color: Color32, clip: Rect, scale: f32) -> Mesh {
    let mut mesh = Mesh::default();
    let line: Vec<(Pos2, f32)> = line.iter().map(|(p, r)| (pos2(p.x * scale, p.y * scale), r * scale)).collect();
    let mut area = Rect::NOTHING;
    for (p, r) in line.iter().filter(|(_, r)| *r > 0.0) {
        area = area.union(Rect::from_center_size(*p, vec2(2.0, 2.0) * (r + 1.0)));
    }
    let clip = Rect::from_min_max((clip.min.to_vec2() * scale).to_pos2(), (clip.max.to_vec2() * scale).to_pos2());
    let area = area.intersect(clip);
    if !area.is_positive() {
        return mesh;
    }
    // how much of each pixel is covered, and in which part of a row there are any
    let (left, top) = (area.left().floor(), area.top().floor());
    let (w, h) = ((area.right().ceil() - left) as usize, (area.bottom().ceil() - top) as usize);
    let mut covered = vec![0u8; w * h];
    let mut rows = vec![(w, 0); h];
    for s in line.windows(2) {
        let ((a, ra), (b, rb)) = (s[0], s[1]);
        let most = ra.max(rb);
        if most <= 0.0 {
            continue;
        }
        let around = Rect::from_two_pos(a, b).expand(most + 1.0).translate(-vec2(left, top));
        let (x0, x1) = (around.left().max(0.0) as usize, (around.right().ceil().max(0.0) as usize).min(w));
        let (y0, y1) = (around.top().max(0.0) as usize, (around.bottom().ceil().max(0.0) as usize).min(h));
        let (d, long) = (b - a, (b - a).length_sq().max(1e-6));
        for y in y0..y1 {
            for x in x0..x1 {
                let p = pos2(left + x as f32 + 0.5, top + y as f32 + 0.5) - a;
                let t = (p.dot(d) / long).clamp(0.0, 1.0);
                let r = ra + (rb - ra) * t;
                // thinner than a pixel, it's fainter instead
                let k = (r + 0.5 - (p - d * t).length()).clamp(0.0, 1.0) * (2.0 * r).min(1.0);
                let k = (k * 255.0).round() as u8;
                if k > 0 {
                    let c = &mut covered[y * w + x];
                    *c = k.max(*c);
                    rows[y] = (rows[y].0.min(x), rows[y].1.max(x + 1));
                }
            }
        }
    }
    for (y, (from, to)) in rows.into_iter().enumerate() {
        let mut x = from;
        while x < to {
            // over what's empty in larger steps
            while x + 64 <= to && covered[y * w + x..][..64] == [0; 64] {
                x += 64;
            }
            if x == to {
                break;
            }
            let k = covered[y * w + x];
            let start = x;
            while x < to && covered[y * w + x] == k {
                x += 1;
            }
            if k > 0 {
                let at = |x: usize, y: usize| pos2((left + x as f32) / scale, (top + y as f32) / scale);
                mesh.add_colored_rect(Rect::from_min_max(at(start, y), at(x, y + 1)), color.gamma_multiply(k as f32 / 255.0));
            }
        }
    }
    mesh
}

#[cfg(test)]
mod tests {
    use super::*;

    /// How long the trail of a mouse is that moves 1000 pixels in a second, on a screen that shows
    /// so many pictures in it while the mouse tells where it is so many times.
    fn length(look: &Look, pictures: usize, reports: usize) -> f32 {
        let mut t = Trail::new([0.0, 0.0], 0.0);
        let mut mouse = 0.0;
        for i in 1..=pictures {
            let now = i as f64 / pictures as f64;
            for r in (i - 1) * reports / pictures..i * reports / pictures {
                mouse = 1000.0 * (r + 1) as f64 / reports as f64;
                t.follow([mouse, 0.0], now, 2.0, look);
            }
        }
        let line = t.line(1.0, look, Some(pos2(mouse as f32, 0.0)), |p| pos2(p[0] as f32, p[1] as f32));
        mouse as f32 - line.iter().find(|p| p.1 > look.radius * 0.2).unwrap().0.x
    }

    #[test]
    fn a_trail_is_as_long_with_any_mouse() {
        for (look, right) in [(&LASER, 790.0), (&ERASER, 160.0)] {
            for (pictures, reports) in [(60, 60), (60, 125), (60, 1000), (60, 8000), (144, 144), (144, 1000)] {
                let l = length(look, pictures, reports);
                assert!((l - right).abs() < right * 0.12, "{l} with {pictures} pictures and {reports} reports");
            }
        }
    }

    #[test]
    fn the_laser_can_stay_longer() {
        let (short, usual) = (length(&laser(0.5), 60, 125), length(&LASER, 60, 125));
        assert!((usual / short - 2.0).abs() < 0.2, "{short} {usual}");
        let mut t = Trail::new([0.0, 0.0], 0.0);
        t.end([50.0, 0.0], 0.0);
        assert!(t.fade(9.5, &laser(10.0)) && !t.fade(10.5, &laser(10.0)));
    }

    #[test]
    fn a_trail_is_round_and_even() {
        // no sharp corners, though the mouse turns by a right angle each time
        let mut t = Trail::new([0.0, 0.0], 0.0);
        for (i, p) in [[40.0, 0.0], [40.0, 40.0], [80.0, 40.0], [80.0, 80.0]].into_iter().enumerate() {
            t.follow(p, i as f64 / 60.0, 2.0, &LASER);
        }
        let line = t.line(0.05, &LASER, None, |p| pos2(p[0] as f32, p[1] as f32));
        let turns = line.windows(3).filter(|w| w[0].0 != w[1].0 && w[1].0 != w[2].0);
        let turn = turns.map(|w| ((w[1].0 - w[0].0).normalized().dot((w[2].0 - w[1].0).normalized())).clamp(-1.0, 1.0).acos());
        assert!(turn.fold(0.0, f32::max) < 0.5);

        // over itself it isn't darker
        let clip = Rect::from_min_size(pos2(0.0, 0.0), vec2(200.0, 200.0));
        let back = [(pos2(20.0, 50.0), 5.0), (pos2(120.0, 50.0), 5.0), (pos2(20.0, 52.0), 5.0)];
        let color = Color32::from_black_alpha(51);
        let mesh = paint(&back, color, clip, 1.0);
        assert!(mesh.vertices.iter().all(|v| v.color.a() <= 51) && mesh.vertices.iter().any(|v| v.color == color));
        let mut seen = std::collections::HashSet::new();
        for q in mesh.vertices.chunks(4) {
            for x in q[0].pos.x as i32..q[1].pos.x.max(q[2].pos.x) as i32 {
                assert!(seen.insert((x, q[0].pos.y as i32)), "a pixel twice");
            }
        }
    }

    #[test]
    fn a_trail_does_not_shake() {
        // a mouse on a curve, telling whole pixels, 1000 times a second or 60 times
        let at = |k: f64| [k * 1000.0, 150.0 * (k * 7.0).sin()];
        for reports in [1000, 60] {
            let mut t = Trail::new([0.0, 0.0], 0.0);
            for i in 1..reports {
                let k = i as f64 / reports as f64;
                t.follow(at(k).map(f64::round), (k * 60.0).floor() / 60.0, 2.0, &LASER);
            }
            let line = t.line(1.0, &LASER, None, |p| pos2(p[0] as f32, p[1] as f32));
            // how far its direction is from the curve's, away from the ends
            let mut most = 0.0f64;
            for w in line.windows(2).filter(|w| w[0].0.x > 300.0 && w[1].0.x < 900.0 && w[0].0.distance(w[1].0) > 0.5) {
                let k = w[0].0.x as f64 / 1000.0;
                let right = (150.0 * 7.0 * (k * 7.0).cos()).atan2(1000.0);
                let d = w[1].0 - w[0].0;
                most = most.max(((d.y as f64).atan2(d.x as f64) - right).abs().to_degrees());
            }
            assert!(most < 6.0, "{most} degrees with {reports} reports");
        }
    }

    #[test]
    fn a_trail_gets_thinner_evenly() {
        // 16 reports in each picture
        let mut t = Trail::new([0.0, 0.0], 0.0);
        for i in 0..320 {
            t.follow([i as f64 * 3.0, 0.0], (i / 16) as f64 / 60.0, 2.0, &ERASER);
        }
        let line = t.line(19.0 / 60.0, &ERASER, None, |p| pos2(p[0] as f32, p[1] as f32));
        assert!(line.windows(2).all(|w| w[1].1 >= w[0].1 && w[1].1 - w[0].1 < 0.3));
    }

    #[test]
    fn a_trail_vanishes() {
        let mut t = Trail::new([0.0, 0.0], 0.0);
        t.follow([50.0, 0.0], 0.1, 2.0, &ERASER);
        assert!(t.fades(0.2, &ERASER) && !t.fades(0.4, &ERASER));
        // it goes on where the mouse is while that's held
        assert!(t.fade(5.0, &ERASER) && t.spots.len() == 1);
        t.end([60.0, 0.0], 5.0);
        assert!(t.fade(5.1, &ERASER) && !t.fade(5.3, &ERASER));
    }
}
