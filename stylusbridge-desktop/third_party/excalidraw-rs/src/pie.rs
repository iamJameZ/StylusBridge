//! Ellipses of which only a slice is left. Its two sides can be dragged: the one it ends at
//! makes it larger or smaller, and the one it starts at turns it.

use crate::app::{App, Tool};
use crate::editor::*;
use crate::geom::*;
use crate::model::*;
use crate::shape;
use std::f64::consts::PI;
use std::sync::Arc;

pub const TURN: f64 = PI * 2.0;
/// What's left of an ellipse at first.
const SLICE: f64 = 0.35 * TURN;
/// Twelve o'clock.
pub const TOP: f64 = TURN * 0.75;
/// All of an ellipse.
pub const WHOLE: Arc2 = Arc2 { start: TOP, sweep: TURN };
/// The least that dragging leaves.
const LEAST: f64 = PI / 180.0;

/// A side that's dragged.
pub struct Slicing {
    pub id: String,
    /// The one it ends at, or else the one it starts at.
    pub end: bool,
    arc: Arc2,
    size: (f64, f64),
    turned: f64,
    last: f64,
}

pub fn is_slice(e: &Element) -> bool {
    e.kind == Kind::Ellipse && e.arc.is_some_and(|a| a.sweep < TURN)
}

/// From the middle to both ends of the arc.
fn sides(e: &Element) -> Option<[Pt; 3]> {
    let a = e.arc.filter(|_| is_slice(e))?;
    let c = shape::center(e);
    let at = |v: f64| rotate([c[0] + e.width / 2.0 * v.cos(), c[1] + e.height / 2.0 * v.sin()], c, e.angle);
    Some([c, at(a.start), at(a.start + a.sweep)])
}

/// The direction of the side it ends at.
pub fn end_direction(e: &Element) -> Option<f64> {
    let [c, _, end] = sides(e)?;
    Some((end[1] - c[1]).atan2(end[0] - c[0]))
}

/// The angle on the ellipse that a point is at.
fn angle_at(e: &Element, p: Pt) -> f64 {
    let c = shape::center(e);
    let q = sub(rotate(p, c, -e.angle), c);
    (q[1] / (e.height / 2.0).max(1e-9)).atan2(q[0] / (e.width / 2.0).max(1e-9))
}

/// Which side a point is on, if any: whether it's the end. `px` is the size of a pixel.
fn side_at(e: &Element, p: Pt, px: f64) -> Option<bool> {
    let [c, start, end] = sides(e)?;
    let near = 6.0 * px;
    let far = |to: Pt| {
        let l = dist(c, to);
        // near the middle a small move is a large turn
        let from = (4.0 * px + near) / l.max(1e-9);
        if from >= 1.0 { f64::INFINITY } else { dist(p, closest_on_segment(p, lerp(c, to, from), to)) }
    };
    let (u, v) = (sub(start, c), sub(end, c));
    let between = (u[0] * v[1] - u[1] * v[0]).atan2(u[0] * v[0] + u[1] * v[1]).abs();
    // too close to tell them apart: it's the end then
    let close = between < PI / 6.0 && dist(start, end) < 24.0 * px;
    let (s, t) = (if close { f64::INFINITY } else { far(start) }, far(end));
    if t <= near && t <= s {
        return Some(true);
    }
    if s <= near {
        return Some(false);
    }
    let thin = close && e.arc.is_some_and(|a| a.sweep < PI) && encloses(e, p);
    thin.then_some(true)
}

/// As it's kept: a whole ellipse has none.
pub fn tidy(start: f64, sweep: f64) -> Option<Arc2> {
    let start = start.rem_euclid(TURN);
    if sweep < TURN - 1e-6 {
        return Some(Arc2 { start, sweep });
    }
    ((start - TOP).abs() > 1e-6).then_some(Arc2 { start, sweep: TURN })
}

impl App {
    /// The one ellipse that's selected, if it's whole.
    pub fn whole_ellipse(&self) -> Option<Arc<Element>> {
        self.single().filter(|e| e.kind == Kind::Ellipse && !is_slice(e) && !e.locked)
    }

    pub fn slice_ellipse(&mut self) {
        let Some(e) = self.whole_ellipse() else { return };
        let start = e.arc.map_or(TOP, |a| a.start);
        self.set_arc(&e.id, Some(Arc2 { start, sweep: SLICE }), (e.width, e.height));
    }

    pub fn set_arc(&mut self, id: &str, arc: Option<Arc2>, size: (f64, f64)) {
        self.ed.edit(id, |e| {
            e.arc = arc;
            // a whole one may have grown with its text
            (e.width, e.height) = size;
        });
        self.ed.refresh(&[id.to_string()].into());
    }

    /// The side of the selected slice at a point.
    pub fn slice_side(&self, p: Pt) -> Option<(Arc<Element>, bool)> {
        let e = self.single().filter(|e| is_slice(e) && !e.locked && !self.view && self.tool == Tool::Select)?;
        let end = side_at(&e, p, 1.0 / self.canvas.zoom)?;
        Some((e, end))
    }

    pub fn start_slicing(&self, e: &Element, end: bool, p: Pt) -> Option<Slicing> {
        let arc = e.arc?;
        Some(Slicing { id: e.id.clone(), end, arc, size: (e.width, e.height), turned: 0.0, last: angle_at(e, p) })
    }

    pub fn slice_to(&mut self, s: &mut Slicing, p: Pt, steps: bool) {
        let Some(e) = self.ed.get(&s.id).cloned() else { return };
        let whole = Element { width: s.size.0, height: s.size.1, ..(*e).clone() };
        let angle = angle_at(&whole, p);
        // the shorter way from where it was
        s.turned += (angle - s.last + PI).rem_euclid(TURN) - PI;
        s.last = angle;
        if s.end {
            // more than half a turn too far is the other way around
            let sweep = s.arc.sweep + s.turned;
            if sweep < -PI {
                s.turned += TURN;
            } else if sweep > TURN + PI {
                s.turned -= TURN;
            }
        }
        let (turn, step, _) = self.slice_unit();
        let step = step / turn * TURN;
        let round = |v: f64| if steps { (v / step).round() * step } else { v };
        let arc = if s.end {
            tidy(s.arc.start, round(s.arc.sweep + s.turned).clamp(LEAST, TURN))
        } else {
            tidy(TOP + round(s.arc.start + s.turned - TOP), s.arc.sweep)
        };
        self.set_arc(&s.id, arc, s.size);
    }

    /// How much is left of the ellipse, while its end is dragged, and where to write that.
    pub fn slice_note(&self, s: &Slicing) -> Option<(String, Pt)> {
        let e = self.ed.get(&s.id).filter(|_| s.end)?;
        let a = e.arc.unwrap_or(Arc2 { start: TOP, sweep: TURN });
        let (turn, _, sign) = self.slice_unit();
        let at = a.start + a.sweep;
        let c = shape::center(e);
        let away = 22.0 / self.canvas.zoom;
        let p = [c[0] + (e.width / 2.0 + away) * at.cos(), c[1] + (e.height / 2.0 + away) * at.sin()];
        Some((format!("{}{sign}", (a.sweep / TURN * turn).round()), rotate(p, c, e.angle)))
    }
}
