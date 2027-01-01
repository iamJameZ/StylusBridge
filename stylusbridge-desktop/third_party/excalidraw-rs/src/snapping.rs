//! "Snap to objects": what's moved, sized or drawn lines up with what's around it, by the
//! same rules as in the original. There's an axis for each direction: 0 is x and 1 is y.

use crate::editor::Ids;
use crate::geom::*;
use crate::model::{Element, Kind};
use crate::shape;
use std::collections::HashMap;
use std::sync::Arc;

/// How close is close enough, in pixels.
pub const REACH: f64 = 8.0;

/// What's drawn to show what something lines up with.
#[derive(Clone, Debug, PartialEq)]
pub enum Guide {
    /// Points on one line, from one end of it to the other.
    Points(Vec<Pt>),
    /// A point the mouse is in line with, and where on that line the mouse is.
    Pointer(Pt, Pt),
    /// A distance there's a second time, along an axis.
    Gap(Pt, Pt, usize),
}

/// The space between two things beside each other.
struct Gap {
    start: Bounds,
    end: Bounds,
    /// Where they are beside each other, on the other axis.
    overlap: (f64, f64),
    length: f64,
}

/// What there is to line up with.
pub struct Around {
    points: Vec<Pt>,
    gaps: [Vec<Gap>; 2],
}

/// Where something is, given a gap between two others.
#[derive(Clone, Copy)]
enum Place {
    Middle,
    Before,
    After,
}

enum Snap<'a> {
    Point(Pt, Pt),
    Gap(&'a Gap, Place),
}

/// Sums of numbers that should be the same rarely are, to the last digit.
fn round(v: f64) -> f64 {
    (v * 1e6).round() / 1e6
}

fn round_bounds(b: Bounds) -> Bounds {
    Bounds { x1: round(b.x1), y1: round(b.y1), x2: round(b.x2), y2: round(b.y2) }
}

/// A box from side to side, along an axis.
fn span(b: &Bounds, axis: usize) -> (f64, f64) {
    if axis == 0 { (b.x1, b.x2) } else { (b.y1, b.y2) }
}

fn shared(a: (f64, f64), b: (f64, f64)) -> Option<(f64, f64)> {
    let s = (a.0.max(b.0), a.1.min(b.1));
    (s.0 <= s.1).then_some(s)
}

/// The box around elements as they're shown.
fn around_all(els: &[&Element]) -> Bounds {
    els.iter().fold(Bounds::EMPTY, |b, e| b.union(shape::scene_bounds(e)))
}

/// The points of something that line up with others, once it has moved by `d`: its
/// corners, or the tips of a diamond or an ellipse, and its centre.
fn own_points(els: &[&Element], d: Pt) -> Vec<Pt> {
    let mut pts = match els {
        [] => return vec![],
        [e] => {
            let b = shape::unrotated_bounds(e).translate(d);
            let c = b.center();
            let pts = if matches!(e.kind, Kind::Diamond | Kind::Ellipse) {
                [[b.x1, c[1]], [c[0], b.y1], [b.x2, c[1]], [c[0], b.y2]]
            } else {
                b.corners()
            };
            let mut pts = pts.map(|p| rotate(p, c, e.angle)).to_vec();
            pts.push(c);
            pts
        }
        _ => {
            let b = around_all(els).translate(d);
            let mut pts = b.corners().to_vec();
            pts.push(b.center());
            pts
        }
    };
    pts.iter_mut().for_each(|p| *p = p.map(round));
    pts
}

/// The closest there is on each axis, all of them if some are equally close.
struct Nearest<'a> {
    least: Pt,
    snaps: [Vec<(f64, Snap<'a>)>; 2],
}

impl<'a> Nearest<'a> {
    fn new(reach: f64) -> Self {
        Nearest { least: [reach, reach], snaps: [vec![], vec![]] }
    }

    /// Whether it's close enough.
    fn add(&mut self, axis: usize, offset: f64, snap: Snap<'a>) -> bool {
        if offset.abs() > self.least[axis] {
            return false;
        }
        if offset.abs() < self.least[axis] {
            self.snaps[axis].clear();
        }
        self.least[axis] = offset.abs();
        self.snaps[axis].push((offset, snap));
        true
    }

    fn points(&mut self, own: &[Pt], around: &'a Around) {
        for p in own {
            for q in &around.points {
                for axis in 0..2 {
                    self.add(axis, q[axis] - p[axis], Snap::Point(*p, *q));
                }
            }
        }
    }

    /// `b` is to be in the middle of a gap, or as far from one of its ends as it's wide.
    fn gaps(&mut self, b: &Bounds, around: &'a Around) {
        for (axis, gaps) in around.gaps.iter().enumerate() {
            let (from, to) = span(b, axis);
            for g in gaps {
                if shared(span(b, 1 - axis), g.overlap).is_none() {
                    continue;
                }
                let middle = round(span(&g.start, axis).1 + g.length / 2.0 - (from + to) / 2.0);
                if g.length > to - from && self.add(axis, middle, Snap::Gap(g, Place::Middle)) {
                    continue;
                }
                let after = round(g.length - (from - span(&g.end, axis).1));
                if self.add(axis, after, Snap::Gap(g, Place::After)) {
                    continue;
                }
                let before = round(span(&g.start, axis).0 - to - g.length);
                self.add(axis, before, Snap::Gap(g, Place::Before));
            }
        }
    }

    fn offset(&self) -> Pt {
        [0, 1].map(|axis| self.snaps[axis].first().map_or(0.0, |s| s.0))
    }

    /// The lines for what was found, `b` being the box that lines up.
    fn guides(&self, b: &Bounds) -> Vec<Guide> {
        let mut out: Vec<Guide> = vec![];
        for axis in 0..2 {
            // a line for each place on the axis, through all that's there
            let mut lines: Vec<(f64, Vec<f64>)> = vec![];
            for (_, s) in &self.snaps[axis] {
                let Snap::Point(p, q) = s else { continue };
                let ends = [round(p[1 - axis]), round(q[1 - axis])];
                match lines.iter_mut().find(|l| l.0 == p[axis]) {
                    Some(l) => l.1.extend(ends),
                    None => lines.push((p[axis], ends.to_vec())),
                }
            }
            for (at, mut along) in lines {
                along.sort_by(f64::total_cmp);
                along.dedup();
                out.push(Guide::Points(along.into_iter().map(|v| if axis == 0 { [at, v] } else { [v, at] }).collect()));
            }
        }
        for (axis, snaps) in self.snaps.iter().enumerate() {
            for (_, s) in snaps {
                let Snap::Gap(g, place) = s else { continue };
                let Some(side) = shared(span(b, 1 - axis), g.overlap) else { continue };
                let (own, start, end) = (span(b, axis), span(&g.start, axis), span(&g.end, axis));
                let both = match place {
                    Place::Middle => [(start.1, own.0), (own.1, end.0)],
                    Place::After => [(start.1, end.0), (end.1, own.0)],
                    Place::Before => [(own.1, start.0), (start.1, end.0)],
                };
                let across = round((side.0 + side.1) / 2.0);
                for (from, to) in both {
                    let at = |v: f64| if axis == 0 { [round(v), across] } else { [across, round(v)] };
                    let guide = Guide::Gap(at(from), at(to), axis);
                    if !out.contains(&guide) {
                        out.push(guide);
                    }
                }
            }
        }
        out
    }
}

impl Around {
    /// Everything in view but `ids`. Groups count as one.
    pub fn new(elements: &[Arc<Element>], ids: &Ids, view: Bounds) -> Self {
        let by_id: HashMap<&str, &Element> = elements.iter().map(|e| (e.id.as_str(), &**e)).collect();
        let mut place: HashMap<&str, usize> = HashMap::new();
        let mut groups: Vec<Vec<&Element>> = vec![];
        for e in elements.iter().filter(|e| !ids.contains(&e.id) && shape::scene_bounds(e).intersects(&view)) {
            let i = *place.entry(e.group_ids.last().unwrap_or(&e.id)).or_insert_with(|| {
                groups.push(vec![]);
                groups.len() - 1
            });
            groups[i].extend(e.bound_text_id().and_then(|t| by_id.get(t)));
            groups[i].push(e);
        }
        // labels belong to what they're on
        groups.retain(|g| !(g.len() == 1 && g[0].container_id.is_some()));
        let points = groups.iter().flat_map(|g| own_points(g, [0.0, 0.0])).collect();

        let mut boxes: Vec<Bounds> = groups.iter().map(|g| round_bounds(around_all(g))).collect();
        let gaps = [0, 1].map(|axis| {
            boxes.sort_by(|a, b| span(a, axis).0.total_cmp(&span(b, axis).0));
            let mut gaps = vec![];
            for (i, start) in boxes.iter().enumerate() {
                for end in &boxes[i + 1..] {
                    let length = span(end, axis).0 - span(start, axis).1;
                    if length > 0.0
                        && let Some(overlap) = shared(span(start, 1 - axis), span(end, 1 - axis))
                    {
                        gaps.push(Gap { start: *start, end: *end, overlap, length });
                    }
                }
            }
            gaps
        });
        Around { points, gaps }
    }

    /// How far to move elements that are dragged by `d`, and what they line up with then.
    pub fn moved(&self, els: &[&Element], d: Pt, reach: f64) -> (Pt, Vec<Guide>) {
        let d = d.map(round);
        let bounds = around_all(els);
        let look = |d: Pt, reach: f64| {
            let mut near = Nearest::new(reach);
            near.points(&own_points(els, d), self);
            near.gaps(&round_bounds(bounds.translate(d)), self);
            near
        };
        let off = look(d, reach).offset();
        // once more from there, for all that fits exactly
        let to = add(d, off).map(round);
        (to, look(to, 0.0).guides(&bounds.translate(to)))
    }

    /// How far these points are from being in line with others, if that's close.
    pub fn offset(&self, points: &[Pt], reach: f64) -> Pt {
        let mut near = Nearest::new(reach);
        near.points(points, self);
        near.offset()
    }

    /// What the corners of a box line up with as it is.
    pub fn in_line(&self, b: Bounds) -> Vec<Guide> {
        let mut near = Nearest::new(0.0);
        near.points(&round_bounds(b).corners(), self);
        near.guides(&b)
    }
}

/// What the mouse is in line with before anything's drawn: how far off it is, and the lines.
pub fn at_pointer(elements: &[Arc<Element>], view: Bounds, p: Pt, reach: f64) -> (Pt, Vec<Guide>) {
    let mut least = [reach, reach];
    let mut found: [Vec<Pt>; 2] = [vec![], vec![]];
    for e in elements.iter().filter(|e| shape::scene_bounds(e).intersects(&view)) {
        for q in own_points(&[e], [0.0, 0.0]) {
            for axis in 0..2 {
                let far = (q[axis] - p[axis]).abs();
                if far < least[axis] {
                    found[axis].clear();
                }
                if far <= least[axis] {
                    least[axis] = far;
                    found[axis].push(q);
                }
            }
        }
    }
    let off = [0, 1].map(|axis| found[axis].first().map_or(0.0, |q| q[axis] - p[axis]));
    let mut guides: Vec<_> = found[0].iter().map(|q| Guide::Pointer(*q, [q[0], p[1]])).collect();
    guides.extend(found[1].iter().map(|q| Guide::Pointer(*q, [p[0], q[1]])));
    (off, guides)
}
