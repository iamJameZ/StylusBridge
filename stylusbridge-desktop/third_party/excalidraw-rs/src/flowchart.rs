//! Flowcharts by keyboard: Ctrl and an arrow key adds a shape that's connected to the selected
//! one, and Alt and an arrow key goes to the next one.

use crate::app::App;
use crate::editor::*;
use crate::geom::*;
use crate::model::*;
use crate::shape::scene_bounds;
use egui::Key;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

/// The space between two shapes, both ways.
const GAP: f64 = 100.0;
/// What rounding may add up to.
const NOISE: f64 = 1e-4;
/// How much further it seems to a shape that's off to the side.
const SIDEWAYS: f64 = 1.5;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Way {
    Left,
    Right,
    Up,
    Down,
}

impl Way {
    pub fn of(key: Key) -> Option<Way> {
        Some(match key {
            Key::ArrowLeft => Way::Left,
            Key::ArrowRight => Way::Right,
            Key::ArrowUp => Way::Up,
            Key::ArrowDown => Way::Down,
            _ => return None,
        })
    }

    fn across(self) -> bool {
        matches!(self, Way::Left | Way::Right)
    }

    fn forward(self) -> bool {
        matches!(self, Way::Right | Way::Down)
    }

    /// The middle of a side, as a part of the shape's size.
    fn side(self) -> Pt {
        match self {
            Way::Left => [0.0, 0.5001],
            Way::Right => [1.0, 0.5001],
            Way::Up => [0.5001, 0.0],
            Way::Down => [0.5001, 1.0],
        }
    }

    fn back(self) -> Way {
        match self {
            Way::Left => Way::Right,
            Way::Right => Way::Left,
            Way::Up => Way::Down,
            Way::Down => Way::Up,
        }
    }

    /// Where a box is along this way, and where it is across it.
    fn spans(self, b: Bounds) -> ([f64; 2], [f64; 2]) {
        let (x, y) = ([b.x1, b.x2], [b.y1, b.y2]);
        if self.across() { (x, y) } else { (y, x) }
    }
}

/// New shapes that are there for as long as Ctrl is held.
pub struct Flow {
    way: Way,
    count: usize,
    /// Where the first of them is, across the way.
    start: f64,
    /// The drawing without them.
    pub from: Snapshot,
    /// The shapes and their arrows.
    pub new: Vec<String>,
}

pub fn is_node(e: &Element) -> bool {
    matches!(e.kind, Kind::Rectangle | Kind::Diamond | Kind::Ellipse | Kind::StickyNote)
}

/// Every shape that arrows lead to from this one, over others as well.
fn connected(ed: &Editor, id: &str) -> Vec<Arc<Element>> {
    let mut next: HashMap<&str, Vec<&str>> = HashMap::new();
    for e in ed.elements().iter().filter(|e| e.kind == Kind::Arrow) {
        if let (Some(a), Some(b)) = (&e.start_binding, &e.end_binding) {
            next.entry(&a.element_id).or_default().push(&b.element_id);
            next.entry(&b.element_id).or_default().push(&a.element_id);
        }
    }
    let mut seen = HashSet::from([id]);
    let (mut queue, mut out) = (vec![id], vec![]);
    while let Some(at) = queue.pop() {
        for n in next.get(at).into_iter().flatten() {
            if let Some(e) = ed.get(n).filter(|e| e.is_bindable())
                && seen.insert(n)
            {
                out.push(e.clone());
                queue.push(n);
            }
        }
    }
    out
}

/// Where `count` shapes like `parent` go beside it: the first one's place across the way, and
/// all of them. They keep away from what's there already. `sticky` is where the first one was
/// with one less, so that those don't jump.
fn place(parent: Bounds, way: Way, count: usize, others: &[Bounds], sticky: Option<f64>) -> (f64, Vec<Pt>) {
    let (main, cross) = way.spans(parent);
    let (size, wide) = (main[1] - main[0], cross[1] - cross[0]);
    let at = if way.forward() { main[1] + GAP } else { main[0] - GAP - size };
    let zone = if way.forward() { [main[1], at + size + GAP] } else { [at - GAP, main[0]] };
    let mut taken: Vec<[f64; 2]> = others
        .iter()
        .map(|b| way.spans(*b))
        .filter(|(m, _)| m[0] < zone[1] - NOISE && m[1] > zone[0] + NOISE)
        .map(|(_, c)| [c[0] - GAP, c[1] + GAP])
        .collect();
    taken.sort_by(|a, b| a[0].total_cmp(&b[0]));
    let mut merged: Vec<[f64; 2]> = vec![];
    for t in taken {
        match merged.last_mut() {
            Some(l) if t[0] <= l[1] => l[1] = l[1].max(t[1]),
            _ => merged.push(t),
        }
    }
    let step = wide + GAP;
    let all = count as f64 * step - GAP;
    let centred = (cross[0] + cross[1] - all) / 2.0;
    let free = |s: f64| merged.iter().all(|t| s + all <= t[0] || s >= t[1]);
    let off = |s: &f64| (s - centred).abs();
    let kept = sticky.and_then(|s| [centred, s, s - step].into_iter().filter(|s| free(*s)).min_by(|a, b| off(a).total_cmp(&off(b))));
    let start = kept.unwrap_or_else(|| {
        if free(centred) {
            return centred;
        }
        let from = std::iter::once(f64::NEG_INFINITY).chain(merged.iter().map(|t| t[1]));
        let to = merged.iter().map(|t| t[0]).chain([f64::INFINITY]);
        let slots = from.zip(to).filter(|(a, b)| b - a >= all).map(|(a, b)| centred.min(b - all).max(a));
        // of two that are as near, the lower or the right one
        slots.fold((centred, f64::INFINITY), |best, s| if off(&s) <= best.1 { (s, off(&s)) } else { best }).0
    });
    let spot = |i: usize| {
        let c = start + i as f64 * step;
        if way.across() { [at, c] } else { [c, at] }
    };
    (start, (0..count).map(spot).collect())
}

/// Adds shapes like this one beside it, each with an arrow to it.
fn grow(ed: &mut Editor, parent: &Element, way: Way, count: usize, sticky: Option<f64>) -> (f64, Vec<String>) {
    let others: Vec<Bounds> = connected(ed, &parent.id).iter().map(|e| scene_bounds(e)).collect();
    let own = Bounds::from_corners([parent.x, parent.y], [parent.x + parent.width, parent.y + parent.height]);
    let (start, spots) = place(own, way, count, &others, sticky);
    let mut new = vec![];
    for at in spots {
        let mut n = Element {
            x: at[0],
            y: at[1],
            width: parent.width,
            height: parent.height,
            roundness: parent.roundness,
            ..styled(Element::new(parent.kind.clone()), parent)
        };
        n.background_color = parent.background_color.clone();
        n.fill_style = parent.fill_style.clone();
        if n.kind == Kind::StickyNote {
            n.extra.insert("baseHeight".into(), parent.base_height().into());
            n.extra.insert("created".into(), now_ms().into());
        }
        let mut a = styled(ed.new_element(Kind::Arrow, at), parent);
        a.points = vec![[0.0, 0.0], [1.0, 1.0]];
        a.start_arrowhead = None;
        set_arrow_type(&mut a, ArrowType::Elbow);
        let (n, a) = (ed.add(n), ed.add(a));
        ed.connect_at(&a, (&parent.id, way.side()), (&n, way.back().side()));
        new.extend([n, a]);
    }
    // in the frame if they all are, at least in part
    if let Some(f) = parent.frame_id.as_ref().and_then(|f| ed.get(f)).map(|f| scene_bounds(f))
        && new.iter().all(|id| ed.get(id).is_some_and(|e| scene_bounds(e).intersects(&f)))
    {
        for id in &new {
            ed.edit(id, |e| e.frame_id = parent.frame_id.clone());
            ed.tuck(id);
        }
    }
    (start, new)
}

/// With the lines of another one.
fn styled(e: Element, like: &Element) -> Element {
    Element {
        stroke_color: like.stroke_color.clone(),
        stroke_style: like.stroke_style.clone(),
        stroke_width: like.stroke_width,
        roughness: like.roughness,
        opacity: like.opacity,
        ..e
    }
}

/// The shape of the same flowchart that seems to be the next one that way.
pub fn next(ed: &Editor, from: &Element, way: Way) -> Option<String> {
    let sign = if way.forward() { 1.0 } else { -1.0 };
    let parts = |b: Bounds| {
        let (m, c) = way.spans(b);
        ((m[0] + m[1]) / 2.0, m[1] - m[0], (c[0] + c[1]) / 2.0, c[1] - c[0])
    };
    let (main, size, cross, wide) = parts(scene_bounds(from));
    // those it leads to come first, then those that lead to it
    let rank = |id: &str| {
        let leads = |a: &str, b: &str| {
            let is = |x: &Option<Binding>, id: &str| x.as_ref().is_some_and(|x| x.element_id == id);
            ed.elements().iter().any(|e| e.kind == Kind::Arrow && is(&e.start_binding, a) && is(&e.end_binding, b))
        };
        if leads(&from.id, id) { 0 } else if leads(id, &from.id) { 1 } else { 2 }
    };
    let mut found: Vec<(f64, f64, String)> = vec![];
    for e in connected(ed, &from.id) {
        let (m, s, c, w) = parts(scene_bounds(&e));
        // the larger one is as near as the end of it that's nearest
        let ahead = (m - main) * sign - (s - size).abs() / 2.0;
        let aside = ((c - cross).abs() - (w - wide).abs() / 2.0).max(0.0);
        if ahead > s.min(size) / 2.0 {
            found.push((ahead + (SIDEWAYS * aside).powi(2) / ahead, c, e.id.clone()));
        }
    }
    let nearest = found.iter().map(|f| f.0).fold(f64::INFINITY, f64::min);
    let near = nearest + (nearest * 0.1).max(1.0);
    let off = |c: f64| (c - cross).abs();
    let mut close: Vec<_> = found.into_iter().filter(|f| f.0 <= near).map(|f| (rank(&f.2), f)).collect();
    close.sort_by(|(ra, a), (rb, b)| {
        let level = if (off(a.1) - off(b.1)).abs() > 1.0 { off(a.1).total_cmp(&off(b.1)) } else { std::cmp::Ordering::Equal };
        ra.cmp(rb).then(level).then(a.1.total_cmp(&b.1)).then(a.0.total_cmp(&b.0))
    });
    close.into_iter().next().map(|(_, f)| f.2)
}

impl App {
    /// Adds one more shape beside the selected one, for as long as Ctrl is held.
    pub fn grow_flowchart(&mut self, way: Way) {
        let Some(parent) = self.single().filter(|e| is_node(e) && !e.locked) else { return };
        let old = self.canvas.flow.take();
        let from = old.as_ref().map_or_else(|| self.ed.scene.elements.clone(), |f| f.from.clone());
        let (count, sticky) = old.filter(|f| f.way == way).map_or((1, None), |f| (f.count + 1, Some(f.start)));
        self.ed.scene.elements = from.clone();
        let Some(parent) = self.ed.get(&parent.id).cloned() else { return };
        let (start, new) = grow(&mut self.ed, &parent, way, count, sticky);
        let seen = self.ed.bounds_of(&new.iter().cloned().collect());
        self.canvas.flow = Some(Flow { way, count, start, from, new });
        if let Some(b) = seen {
            self.canvas.reveal(b);
        }
    }

    /// Goes on to the next shape. Returns whether the selection is one that can be left like that.
    pub fn walk_flowchart(&mut self, way: Way) -> bool {
        let Some(e) = self.single() else { return false };
        if let Some(id) = next(&self.ed, &e, way).filter(|_| e.is_bindable()) {
            self.ed.selected = Ids::from([id]);
            self.show_selected();
        }
        true
    }

    /// Moves the canvas if the selection can't be seen.
    pub fn show_selected(&mut self) {
        if let Some(b) = self.ed.bounds_of(&self.ed.selected) {
            self.canvas.reveal(b);
        }
    }

    /// Lets go of Ctrl: the new shapes stay.
    pub fn end_flowchart(&mut self) {
        if self.canvas.flow.is_some() {
            self.canvas.finish(&mut self.ed);
            self.show_selected();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BOX: Bounds = Bounds { x1: 0.0, y1: 0.0, x2: 200.0, y2: 100.0 };

    #[test]
    fn new_shapes_find_a_place() {
        let ys = |s: &[Pt]| s.iter().map(|p| p[1]).collect::<Vec<_>>();
        let (a, one) = place(BOX, Way::Right, 1, &[], None);
        assert_eq!(one, [[300.0, 0.0]]);
        let (_, two) = place(BOX, Way::Right, 2, &[], Some(a));
        assert_eq!(ys(&two), [-100.0, 100.0]);
        assert_eq!(place(BOX, Way::Left, 1, &[], None).1, [[-300.0, 0.0]]);
        assert_eq!(place(BOX, Way::Up, 1, &[], None).1, [[0.0, -200.0]]);
        assert_eq!(place(BOX, Way::Down, 2, &[], None).1, [[-150.0, 200.0], [150.0, 200.0]]);
        // something's there already: below it, as that's as near as above
        let there = BOX.translate([300.0, 0.0]);
        let (a, one) = place(BOX, Way::Right, 1, &[there], None);
        assert_eq!(ys(&one), [200.0]);
        // the first one stays where it is
        assert_eq!(ys(&place(BOX, Way::Right, 2, &[there], Some(a)).1), [200.0, 400.0]);
        // and what's further away is no trouble
        assert_eq!(ys(&place(BOX, Way::Right, 1, &[BOX.translate([600.0, 0.0])], None).1), [0.0]);
    }
}
