//! Editing operations on a scene, independent of the user interface.
//!
//! Elements are shared (`Arc`), so a snapshot of the scene is cheap. Gestures keep
//! the snapshot they started from and are recomputed from it on every mouse move;
//! `commit` turns whatever changed since the last commit into one undo step.

use crate::color;
use crate::elbow::{self, End};
use crate::fill;
use crate::geom::*;
use crate::model::*;
use crate::note;
use crate::rough;
use crate::shape;
use crate::text;
use serde_json::{Value, json};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::f64::consts::{PI, SQRT_2};
use std::sync::Arc;

pub type Ids = BTreeSet<String>;
pub type Snapshot = Vec<Arc<Element>>;

/// Space between a shape and its label.
const LABEL_PADDING: f64 = 5.0;

/// Properties given to new elements.
#[derive(Clone, Debug)]
pub struct Style {
    pub stroke: String,
    pub background: String,
    pub fill_style: String,
    /// 0 thin, 1 medium, 2 bold
    pub width: usize,
    pub stroke_style: String,
    pub roughness: f64,
    pub opacity: f64,
    pub round: bool,
    pub arrow: ArrowType,
    pub start_head: Option<String>,
    pub end_head: Option<String>,
    pub font: i64,
    pub font_size: f64,
    pub align: String,
    /// Whether texts are read from right to left.
    pub rtl: bool,
    pub pressure: bool,
    /// Sticky notes have colours of their own.
    pub note_ink: String,
    pub note_background: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ArrowType {
    Sharp,
    Round,
    Elbow,
}

impl Default for Style {
    fn default() -> Self {
        Style {
            stroke: color::STROKE_PICKS[0].into(),
            background: "transparent".into(),
            fill_style: "solid".into(),
            width: 1,
            stroke_style: "solid".into(),
            roughness: 1.0,
            opacity: 100.0,
            round: true,
            arrow: ArrowType::Round,
            start_head: None,
            end_head: Some("arrow".into()),
            font: 5,
            font_size: 20.0,
            align: "left".into(),
            rtl: false,
            pressure: false,
            note_ink: note::INK.into(),
            note_background: note::BACKGROUND.into(),
        }
    }
}

pub fn stroke_width(kind: &Kind, key: usize) -> f64 {
    let w = [1.0, 2.0, 4.0][key.min(2)];
    if *kind == Kind::Freedraw { w / 2.0 } else { w }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Handle {
    N,
    S,
    E,
    W,
    NE,
    NW,
    SE,
    SW,
}

impl Handle {
    pub const ALL: [Handle; 8] =
        [Handle::NW, Handle::NE, Handle::SE, Handle::SW, Handle::N, Handle::E, Handle::S, Handle::W];
    /// Which edges it moves: -1 left/top, 1 right/bottom, 0 neither.
    pub fn dir(self) -> (i32, i32) {
        match self {
            Handle::N => (0, -1),
            Handle::S => (0, 1),
            Handle::E => (1, 0),
            Handle::W => (-1, 0),
            Handle::NE => (1, -1),
            Handle::NW => (-1, -1),
            Handle::SE => (1, 1),
            Handle::SW => (-1, 1),
        }
    }
    pub fn is_corner(self) -> bool {
        let (x, y) = self.dir();
        x != 0 && y != 0
    }
    pub fn at(self, b: Bounds) -> Pt {
        let (x, y) = self.dir();
        let c = b.center();
        [c[0] + x as f64 * b.width() / 2.0, c[1] + y as f64 * b.height() / 2.0]
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Order {
    Back,
    Backward,
    Forward,
    Front,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Align {
    Left,
    CenterX,
    Right,
    Top,
    CenterY,
    Bottom,
}

#[derive(Clone)]
struct State {
    elements: Snapshot,
    selected: Ids,
    background: String,
}

/// How ends of arrows attach to shapes.
#[derive(Clone, Copy, Debug)]
pub struct Attach {
    /// The distance from which they do.
    pub reach: f64,
    /// Whether they're drawn to the middles of its sides.
    pub midpoints: bool,
    pub aim: Aim,
    /// Where the mouse is, while the end is kept at an angle from the other one. It's what
    /// counts then.
    pub mouse: Option<Pt>,
}

/// What an end of an arrow outside of the shape it attaches to is aimed at.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Aim {
    /// Further along the arrow, into the shape.
    Along,
    /// Where it is, stopping in front of the shape.
    There,
    /// Where it is, and it stays exactly there.
    Exact,
}

/// What the key that wraps and unwraps did last, so that it can be taken back.
struct Wrapped {
    /// What was selected after it.
    selection: Ids,
    /// Shapes that were made for texts.
    made: Ids,
    /// Shapes and texts as they were together, and whether the shape was made for the text.
    out: Vec<(Arc<Element>, Arc<Element>, bool)>,
}

pub struct Editor {
    pub scene: Scene,
    pub selected: Ids,
    /// The group whose elements are selected one by one.
    pub open_group: Option<String>,
    pub style: Style,
    /// The height of shapes that grew with their text: before, and since.
    grown: HashMap<String, (f64, f64)>,
    /// What was last put in shapes, or taken out of them, by the same key.
    wrapped: Option<Wrapped>,
    undo: Vec<State>,
    redo: Vec<State>,
    base: State,
    saved: (Snapshot, String),
}

impl Default for Editor {
    fn default() -> Self {
        Editor::new(Scene::default())
    }
}

/// The lines an element is drawn with, or those around it, where they are in the scene.
fn edges(e: &Element) -> impl Iterator<Item = [Pt; 2]> + use<> {
    let c = shape::center(e);
    let mut pts = if e.has_points() { shape::centerline(e) } else { shape::visible_outline(e) };
    // back to the start, and a single point is a line too
    if !e.has_points() || pts.len() == 1 {
        pts.extend(pts.first().copied());
    }
    let pts: Vec<Pt> = pts.into_iter().map(|p| rotate(add(p, [e.x, e.y]), c, e.angle)).collect();
    (1..pts.len()).map(move |i| [pts[i - 1], pts[i]])
}

/// The part of a line that's in a box.
fn clipped([a, b]: [Pt; 2], r: &Bounds) -> Option<[Pt; 2]> {
    let d = sub(b, a);
    let (mut from, mut to) = (0.0f64, 1.0f64);
    for (p, q) in [(-d[0], a[0] - r.x1), (d[0], r.x2 - a[0]), (-d[1], a[1] - r.y1), (d[1], r.y2 - a[1])] {
        if p == 0.0 {
            if q < 0.0 {
                return None;
            }
        } else if p < 0.0 {
            from = from.max(q / p);
        } else {
            to = to.min(q / p);
        }
    }
    (from <= to).then(|| [lerp(a, b, from), lerp(a, b, to)])
}

/// How much of a shape's width or height its text can have.
pub fn label_room(kind: &Kind, side: f64) -> f64 {
    let room = match kind {
        Kind::Ellipse => (side / 2.0 * SQRT_2).round(),
        Kind::Diamond => (side / 2.0).round(),
        _ => side,
    };
    room - LABEL_PADDING * 2.0
}

/// The width the lines of a shape's text are broken at.
pub fn label_width(c: &Element, size: f64) -> f64 {
    match c.kind {
        Kind::Arrow => (c.width * 0.7).max(size * 11.0),
        Kind::StickyNote => (c.width - note::PADDING * 2.0).max(size),
        // at least one character fits
        _ => label_room(&c.kind, c.width).max(size),
    }
}

pub fn same_elements(a: &[Arc<Element>], b: &[Arc<Element>]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(a, b)| Arc::ptr_eq(a, b) || a == b)
}

impl Editor {
    pub fn new(scene: Scene) -> Self {
        let mut ed = Editor {
            base: State { elements: vec![], selected: Ids::new(), background: String::new() },
            saved: (vec![], String::new()),
            scene,
            selected: Ids::new(),
            open_group: None,
            style: Style::default(),
            grown: HashMap::new(),
            wrapped: None,
            undo: vec![],
            redo: vec![],
        };
        ed.repair();
        ed.base = ed.state();
        ed.mark_saved();
        ed
    }

    /// Completes what older files leave out.
    fn repair(&mut self) {
        let mut seen = HashSet::new();
        self.scene.elements.retain(|e| seen.insert(e.id.clone()));
        let all: HashMap<String, Arc<Element>> =
            self.scene.elements.iter().map(|e| (e.id.clone(), e.clone())).collect();
        for e in &mut self.scene.elements {
            let mut n = (**e).clone();
            for (start, b) in [(true, &mut n.start_binding), (false, &mut n.end_binding)] {
                let Some(binding) = b else { continue };
                match all.get(&binding.element_id) {
                    None => *b = None,
                    Some(shape) if binding.fixed_point.is_none() => {
                        let i = if start { 0 } else { e.points.len() - 1 };
                        binding.fixed_point = Some(anchor(shape, global_points(e)[i]));
                    }
                    _ => {}
                }
            }
            if n.container_id.as_ref().is_some_and(|c| !all.contains_key(c)) {
                n.container_id = None;
            }
            if let Some(list) = &mut n.bound_elements {
                list.retain(|r| all.contains_key(&r.id));
            }
            if n != **e {
                *e = Arc::new(n);
            }
        }
    }

    // --------------------------------------------------------------- history

    fn state(&self) -> State {
        State {
            elements: self.scene.elements.clone(),
            selected: self.selected.clone(),
            background: self.scene.background().into(),
        }
    }

    /// Drops the image data that only these had, which are no longer in the history.
    fn forget_files(&mut self, gone: &[State]) {
        if self.scene.files.is_empty() {
            return;
        }
        fn ids(elements: &[Arc<Element>]) -> impl Iterator<Item = &str> {
            elements.iter().filter_map(|e| e.file_id.as_deref())
        }
        let mut lost: HashSet<&str> = gone.iter().flat_map(|s| ids(&s.elements)).collect();
        // nearly always they're in the drawing or in the oldest step that's left, so this ends soon
        for elements in std::iter::once(&self.scene.elements).chain(self.undo.iter().map(|s| &s.elements)) {
            if lost.is_empty() {
                return;
            }
            for id in ids(elements) {
                lost.remove(id);
            }
        }
        lost.into_iter().for_each(|id| drop(self.scene.files.remove(id)));
    }

    /// Records changes since the last commit as one undo step.
    pub fn commit(&mut self) {
        let now = self.state();
        if !same_elements(&now.elements, &self.base.elements) || now.background != self.base.background {
            self.undo.push(std::mem::replace(&mut self.base, now));
            let mut gone = std::mem::take(&mut self.redo);
            if self.undo.len() > 500 {
                gone.push(self.undo.remove(0));
            }
            self.forget_files(&gone);
        } else if !now.selected.is_empty() {
            // undoing also brings back what was selected
            self.base = now;
        }
    }

    /// Drops changes since the last commit.
    pub fn revert(&mut self) {
        self.restore(self.base.clone());
    }

    fn restore(&mut self, s: State) {
        self.scene.elements = s.elements.clone();
        self.selected = s.selected.clone();
        if self.scene.background() != s.background {
            self.scene.app_state.insert("viewBackgroundColor".into(), json!(s.background));
        }
        self.base = s;
        self.prune_selection();
    }

    pub fn undo(&mut self) {
        if let Some(s) = self.undo.pop() {
            self.redo.push(self.base.clone());
            self.restore(s);
        }
    }
    pub fn redo(&mut self) {
        if let Some(s) = self.redo.pop() {
            self.undo.push(self.base.clone());
            self.restore(s);
        }
    }
    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }
    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }
    pub fn is_dirty(&self) -> bool {
        self.saved.1 != self.scene.background() || !same_elements(&self.saved.0, &self.scene.elements)
    }
    pub fn mark_saved(&mut self) {
        self.saved = (self.scene.elements.clone(), self.scene.background().into());
    }
    /// Makes the scene count as changed, e.g. after recovering it from a crash.
    pub fn mark_unsaved(&mut self) {
        self.saved.1 = "\0".into();
    }

    pub fn set_background(&mut self, c: &str) {
        self.scene.app_state.insert("viewBackgroundColor".into(), json!(c));
    }

    // ---------------------------------------------------------------- access

    pub fn elements(&self) -> &[Arc<Element>] {
        &self.scene.elements
    }
    pub fn index(&self, id: &str) -> Option<usize> {
        self.scene.elements.iter().position(|e| e.id == id)
    }
    pub fn get(&self, id: &str) -> Option<&Arc<Element>> {
        self.scene.elements.iter().find(|e| e.id == id)
    }
    pub fn edit(&mut self, id: &str, f: impl FnOnce(&mut Element)) {
        if let Some(e) = self.scene.elements.iter_mut().find(|e| e.id == id) {
            let e = Arc::make_mut(e);
            f(e);
            e.touch();
        }
    }
    pub fn add(&mut self, e: Element) -> String {
        let id = e.id.clone();
        self.scene.elements.push(Arc::new(e));
        id
    }
    fn prune_selection(&mut self) {
        let ids: HashSet<&str> = self.scene.elements.iter().map(|e| e.id.as_str()).collect();
        self.selected.retain(|id| ids.contains(id.as_str()));
    }
    pub fn selection(&self) -> Vec<Arc<Element>> {
        self.elements_of(&self.selected)
    }
    pub fn elements_of(&self, ids: &Ids) -> Vec<Arc<Element>> {
        self.scene.elements.iter().filter(|e| ids.contains(&e.id)).cloned().collect()
    }
    /// Adds the labels of containers.
    pub fn with_labels(&self, ids: &Ids) -> Ids {
        let mut out = ids.clone();
        for e in &self.scene.elements {
            if e.container_id.as_ref().is_some_and(|c| ids.contains(c)) {
                out.insert(e.id.clone());
            }
        }
        out
    }
    /// Adds labels and what's inside of frames: everything that moves along.
    pub fn with_dependents(&self, ids: &Ids) -> Ids {
        let mut out = ids.clone();
        for e in &self.scene.elements {
            if e.frame_id.as_ref().is_some_and(|f| ids.contains(f)) {
                out.insert(e.id.clone());
            }
        }
        self.with_labels(&out)
    }
    pub fn bounds_of(&self, ids: &Ids) -> Option<Bounds> {
        let b = self
            .scene
            .elements
            .iter()
            .filter(|e| ids.contains(&e.id))
            .fold(Bounds::EMPTY, |b, e| b.union(shape::scene_bounds(e)));
        (!b.is_empty()).then_some(b)
    }

    // ------------------------------------------------------------- selection

    /// The groups an element is in that count, the outermost last: those within the
    /// open one.
    fn groups<'a>(&self, e: &'a Element) -> &'a [String] {
        let open = self.open_group.as_ref().and_then(|g| e.group_ids.iter().position(|o| o == g));
        &e.group_ids[..open.unwrap_or(e.group_ids.len())]
    }

    /// The element together with the rest of its outermost group, or within the open
    /// group the outermost one in there.
    pub fn group_of(&self, id: &str) -> Ids {
        let Some(e) = self.get(id) else { return Ids::new() };
        match self.groups(e).last() {
            None => Ids::from([id.to_string()]),
            Some(g) => self.group(g),
        }
    }

    /// The element together with the rest of its outermost group, open or not.
    pub fn whole_group(&self, id: &str) -> Ids {
        match self.get(id).and_then(|e| e.group_ids.last()) {
            Some(g) => self.group(g),
            None => Ids::from([id.to_string()]),
        }
    }

    pub fn hits(&self, e: &Element, p: Pt, tolerance: f64) -> bool {
        hits(e, p, tolerance)
    }

    fn group(&self, group: &str) -> Ids {
        let is_in = |e: &&Arc<Element>| e.container_id.is_none() && e.group_ids.iter().any(|g| g == group);
        self.scene.elements.iter().filter(is_in).map(|e| e.id.clone()).collect()
    }

    /// Opens the group an element is selected with, and selects only the element.
    pub fn enter_group(&mut self, id: &str) -> bool {
        let Some(g) = self.get(id).and_then(|e| self.groups(e).last().cloned()) else { return false };
        self.open_group = Some(g);
        self.selected = self.group_of(id);
        true
    }

    /// Closes the open group and selects it. Returns whether there was one.
    pub fn leave_group(&mut self) -> bool {
        let Some(g) = self.open_group.take() else { return false };
        let Some(e) = self.scene.elements.iter().find(|e| e.group_ids.contains(&g)).cloned() else { return false };
        let outer = e.group_ids.iter().position(|o| *o == g).and_then(|i| e.group_ids.get(i + 1));
        self.open_group = outer.cloned();
        self.selected = self.group(&g);
        true
    }

    /// Closes the open group if `id` isn't in it.
    pub fn stay_in_group(&mut self, id: Option<&str>) {
        let inside = |g: &String| id.and_then(|i| self.get(i)).is_some_and(|e| e.group_ids.contains(g));
        if self.open_group.as_ref().is_some_and(|g| !inside(g)) {
            self.open_group = None;
        }
    }

    pub fn select_all(&mut self) {
        self.selected = self
            .scene
            .elements
            .iter()
            .filter(|e| !e.locked && e.container_id.is_none())
            .map(|e| e.id.clone())
            .collect();
    }

    /// The elements a box is drawn around. With `touched`, also those it only touches, with
    /// their groups. Without, all of a group have to be inside. `deep` leaves groups aside.
    pub fn boxed(&self, b: Bounds, touched: bool, deep: bool) -> Ids {
        let holds = |e: &Element| {
            if b.contains_bounds(&shape::scene_bounds(e)) {
                return true;
            }
            // the edges are where the middle of the stroke is
            let b = b.expand(if e.kind == Kind::Image { 0.0 } else { e.stroke_width / 2.0 });
            let label = e.bound_text_id().filter(|_| e.kind == Kind::Arrow).and_then(|t| self.get(t));
            touched && self.edges(e).chain(label.into_iter().flat_map(|l| self.edges(l))).any(|s| clipped(s, &b).is_some())
        };
        if deep {
            let free = |e: &&Arc<Element>| !e.locked && e.container_id.is_none() && holds(e);
            return self.scene.elements.iter().filter(free).map(|e| e.id.clone()).collect();
        }
        self.whole_groups(|e| holds(e), touched)
    }

    /// Opens the innermost group that all of the selected are in, so that they're more than a
    /// part of it.
    pub fn open_innermost(&mut self) {
        let mut groups = self.selection().into_iter().map(|e| e.group_ids.first().cloned());
        let first = groups.next().flatten();
        self.open_group = first.filter(|f| groups.all(|g| g.as_ref() == Some(f)));
    }

    /// The elements a closed line is drawn around. With `touched`, also those it crosses or
    /// has only a part of, with their groups. Without, all of a group have to be inside.
    pub fn lassoed(&self, line: &[Pt], tolerance: f64, touched: bool) -> Ids {
        if line.len() < 3 {
            return Ids::new();
        }
        let poly = rough::simplify(line, tolerance);
        let around = Bounds::from_points(poly.iter().copied());
        let holds = |e: &Element| {
            let b = shape::scene_bounds(e);
            if !(if touched { around.intersects(&b) } else { around.contains_bounds(&b) }) {
                return false;
            }
            let within = |p: Pt| winding(p, &poly) != 0;
            let crossed = |s: &[Pt; 2]| {
                (0..poly.len()).any(|i| segment_intersection(s[0], s[1], poly[i], poly[(i + 1) % poly.len()]).is_some())
            };
            if touched {
                self.edges(e).any(|s| within(s[0]) || within(s[1]) || crossed(&s))
            } else {
                edges(e).all(|s| within(s[0]) && within(s[1]) && !crossed(&s))
            }
        };
        let label = |e: &Element| e.bound_text_id().and_then(|t| self.get(t)).cloned();
        let mut out = self.whole_groups(
            |e| if touched { holds(e) || label(e).is_some_and(|l| holds(&l)) } else { holds(e) && label(e).is_none_or(|l| holds(&l)) },
            touched,
        );
        // a frame stands for what's in it
        let all = out.clone();
        out.retain(|id| !self.get(id).and_then(|e| e.frame_id.clone()).is_some_and(|f| all.contains(&f)));
        out
    }

    /// Those that can be selected and are wanted: groups if any of theirs is, or if all are.
    fn whole_groups(&self, wanted: impl Fn(&Element) -> bool, any: bool) -> Ids {
        let free = |e: &Element| !e.locked && e.container_id.is_none();
        let found: Ids = self.scene.elements.iter().filter(|e| free(e) && wanted(e)).map(|e| e.id.clone()).collect();
        let mut out = Ids::new();
        for id in &found {
            let group = self.group_of(id);
            // what's locked doesn't count
            if any || group.iter().all(|g| found.contains(g) || self.get(g).is_some_and(|e| e.locked)) {
                out.extend(group);
            }
        }
        out
    }

    /// What's seen of the lines an element is drawn with: a frame cuts off what's outside of it.
    fn edges<'a>(&'a self, e: &Element) -> impl Iterator<Item = [Pt; 2]> + 'a {
        let frame = e.frame_id.as_ref().and_then(|f| self.get(f)).map(|f| shape::unrotated_bounds(f));
        edges(e).filter_map(move |s| frame.map_or(Some(s), |f| clipped(s, &f)))
    }

    /// Fills the area around `p` with paint, or changes the paint that's there.
    pub fn pour(&mut self, p: Pt, paint: &str) -> Result<(), fill::Problem> {
        let region = fill::region(&self.scene.elements, p);
        let old = self.scene.elements.iter().rev().find(|e| {
            fill::is_paint(e)
                && !e.locked
                && fill::contains(e, p)
                && region.as_ref().map_or(true, |r| fill::is_same(e, &r.points))
        });
        let (style, opacity) = (self.style.fill_style.clone(), self.style.opacity);
        if let Some(id) = old.map(|e| e.id.clone()) {
            self.edit(&id, |e| {
                (e.background_color, e.fill_style, e.opacity) = (paint.into(), style, opacity);
            });
            return Ok(());
        }
        let region = region?;
        let mut e = Element::new(Kind::Line);
        (e.background_color, e.fill_style, e.opacity) = (paint.into(), style, opacity);
        e.stroke_color = "transparent".into();
        e.stroke_width = 1.0;
        e.roughness = 0.0;
        set_global_points(&mut e, &region.points);
        match region.owner.as_ref().and_then(|o| self.get(o)) {
            Some(o) => {
                e.group_ids = o.group_ids.clone();
                e.frame_id = if o.kind == Kind::Frame { Some(o.id.clone()) } else { o.frame_id.clone() };
            }
            None => {
                // part of what all the lines around it are a part of
                let lines: Vec<_> = region.boundaries.iter().filter_map(|b| self.get(b)).collect();
                if let Some(first) = lines.first() {
                    let shared = |g: &String| lines.iter().all(|l| l.group_ids.contains(g));
                    e.group_ids = first.group_ids.iter().filter(|g| shared(g)).cloned().collect();
                    e.frame_id = first.frame_id.clone().filter(|f| lines.iter().all(|l| l.frame_id.as_ref() == Some(f)));
                }
            }
        }
        self.scene.elements.insert(region.at, Arc::new(e));
        Ok(())
    }

    /// The topmost element at a point. Labels stand for their container.
    pub fn hit(&self, p: Pt, tolerance: f64) -> Option<String> {
        let found = self.scene.elements.iter().rev().find(|e| {
            !e.locked && self.visible_in_frame(e, p) && hits(e, p, tolerance)
        })?;
        Some(found.container_id.clone().unwrap_or_else(|| found.id.clone()))
    }

    /// All elements at a point, the topmost first, labels included.
    pub fn hit_all(&self, p: Pt, tolerance: f64) -> Vec<String> {
        let at = |e: &&Arc<Element>| !e.locked && self.visible_in_frame(e, p) && hits(e, p, tolerance);
        self.scene.elements.iter().rev().filter(at).map(|e| e.id.clone()).collect()
    }

    /// All elements the eraser touches on its way from `a` to `b`, labels included. `px` is
    /// the size of a pixel on the screen: thin lines are easier to touch from far away.
    pub fn touched(&self, a: Pt, b: Pt, px: f64) -> Vec<String> {
        let way = Bounds::from_points([a, b]);
        let touches = |e: &Element| {
            let width = e.stroke_width;
            let reach = match e.kind {
                Kind::Line | Kind::Arrow => width.max(width * 2.0 * px),
                Kind::Freedraw => width * 1.5 + (5.0 * px).max(2.25),
                Kind::Frame => 0.0,
                _ => width / 2.0,
            };
            if !shape::scene_bounds(e).expand(reach).intersects(&way) {
                return false;
            }
            // a shape with a label is touched inside too, like one with a colour
            let labelled = !e.has_points() && e.bound_text_id().is_some();
            let on = |p: Pt| self.visible_in_frame(e, p) && (hits(e, p, 0.0) || labelled && encloses(e, p));
            on(a) || on(b) || self.edges(e).any(|s| segments_apart(s, [a, b]) <= reach)
        };
        self.scene.elements.iter().filter(|e| !e.locked && touches(e)).map(|e| e.id.clone()).collect()
    }

    pub fn visible_in_frame(&self, e: &Element, p: Pt) -> bool {
        e.frame_id
            .as_ref()
            .and_then(|f| self.get(f))
            .is_none_or(|f| shape::unrotated_bounds(f).contains(p))
    }

    pub fn hit_locked(&self, p: Pt, tolerance: f64) -> Option<String> {
        self.scene.elements.iter().rev().find(|e| e.locked && hits(e, p, tolerance)).map(|e| e.id.clone())
    }

    // -------------------------------------------------------------- creation

    pub fn new_element(&self, kind: Kind, at: Pt) -> Element {
        let s = &self.style;
        let mut e = Element::new(kind.clone());
        [e.x, e.y] = at;
        e.stroke_color = s.stroke.clone();
        e.background_color = s.background.clone();
        e.fill_style = s.fill_style.clone();
        e.stroke_width = stroke_width(&kind, s.width);
        e.stroke_style = s.stroke_style.clone();
        e.roughness = s.roughness;
        e.opacity = s.opacity;
        let round = |kind| Some(Roundness { kind, value: None });
        match kind {
            Kind::Rectangle if s.round => e.roundness = round(3),
            Kind::Diamond | Kind::Ellipse if s.round => e.roundness = round(2),
            Kind::StickyNote => {
                e.stroke_color = s.note_ink.clone();
                e.background_color = s.note_background.clone();
                e.fill_style = "solid".into();
                e.stroke_style = "solid".into();
                e.roundness = if s.round { round(2) } else { None };
                e.extra.insert("created".into(), json!(now_ms()));
            }
            Kind::Other(_) if s.round => e.roundness = round(3),
            Kind::Line => {
                e.points = vec![[0.0, 0.0]];
                e.roundness = s.round.then_some(Roundness { kind: 2, value: None });
                e.extra.insert("polygon".into(), json!(false));
            }
            Kind::Arrow => {
                e.points = vec![[0.0, 0.0]];
                e.background_color = "transparent".into();
                e.start_arrowhead = s.start_head.clone();
                e.end_arrowhead = s.end_head.clone();
                set_arrow_type(&mut e, s.arrow);
            }
            Kind::Freedraw => {
                e.points = vec![[0.0, 0.0]];
                e.simulate_pressure = Some(true);
                e.stroke_options = Some(StrokeOptions {
                    variability: if s.pressure { "variable" } else { "constant" }.into(),
                    streamline: 0.5,
                });
            }
            Kind::Text => {
                e.background_color = "transparent".into();
                e.font_family = Some(crate::fonts::value(s.font));
                e.font_size = Some(s.font_size);
                e.line_height = Some(text::default_line_height(s.font));
                e.text_align = Some(s.align.clone());
                e.vertical_align = Some("top".into());
                e.text = Some(String::new());
                e.original_text = Some(String::new());
                e.auto_resize = Some(true);
                e.height = s.font_size * text::default_line_height(s.font);
            }
            Kind::Frame => {
                e.stroke_color = "#bbb".into();
                e.background_color = "transparent".into();
                e.roughness = 0.0;
                e.stroke_width = 2.0;
                e.stroke_style = "solid".into();
                e.opacity = 100.0;
            }
            Kind::Image => {
                e.stroke_color = "transparent".into();
                e.background_color = "transparent".into();
                e.scale = Some([1.0, 1.0]);
                e.extra.insert("status".into(), json!("saved"));
            }
            _ => {}
        }
        e
    }

    /// Adds an image centred at `at`, at most `max` large.
    pub fn add_image(&mut self, file: FileData, size: (f64, f64), at: Pt, max: f64) -> String {
        let k = (max / size.0.max(size.1)).min(1.0);
        let (w, h) = (size.0 * k, size.1 * k);
        let mut e = self.new_element(Kind::Image, [at[0] - w / 2.0, at[1] - h / 2.0]);
        (e.width, e.height) = (w, h);
        e.file_id = Some(file.id.clone());
        self.scene.files.insert(file.id.clone(), Arc::new(file));
        let id = self.add(e);
        self.selected = Ids::from([id.clone()]);
        id
    }

    // ---------------------------------------------------------------- labels

    /// The label of a container, created if there's none yet.
    pub fn ensure_label(&mut self, container: &str) -> Option<String> {
        let c = self.get(container)?.clone();
        if !c.can_hold_text() {
            return None;
        }
        if let Some(t) = c.bound_text_id().filter(|t| self.get(t).is_some()) {
            return Some(t.into());
        }
        let mut t = self.new_element(Kind::Text, shape::center(&c));
        t.container_id = Some(c.id.clone());
        t.text_align = Some("center".into());
        t.vertical_align = Some("middle".into());
        t.group_ids = c.group_ids.clone();
        t.frame_id = c.frame_id.clone();
        if c.kind == Kind::StickyNote {
            t.stroke_color = c.stroke_color.clone();
            t.extra.insert("baseFontSize".into(), json!(t.size()));
        }
        let id = t.id.clone();
        let at = self.index(container)? + 1;
        self.scene.elements.insert(at, Arc::new(t));
        self.edit(container, |c| c.add_bound(&id, "text"));
        self.layout_label(container);
        Some(id)
    }

    pub fn set_text(&mut self, id: &str, raw: &str) {
        self.edit(id, |e| e.original_text = Some(raw.into()));
        self.remeasure(id);
    }

    /// The same for what's typed, which doesn't change the direction it's read in, also when it
    /// gets another first letter.
    pub fn type_text(&mut self, id: &str, raw: &str) {
        self.edit(id, |e| match e.direction().unwrap_or_else(|| text::starts_rtl(e.source_text())) {
            // most texts look the same without it
            false if !text::has_rtl(raw) => e.forget_direction(),
            rtl => e.set_direction(rtl),
        });
        self.set_text(id, raw);
    }

    /// Lays a text out again after its text or font changed.
    pub fn remeasure(&mut self, id: &str) {
        let Some(t) = self.get(id).cloned() else { return };
        if let Some(c) = &t.container_id {
            let height = |ed: &Self| ed.get(c).map_or(0.0, |c| c.height);
            let before = height(self);
            self.refresh(&HashSet::from([c.clone()]));
            let after = height(self);
            if after != before {
                let first = self.grown.get(c).filter(|(_, grown)| *grown == before).map_or(before, |g| g.0);
                self.grown.insert(c.clone(), (first, after));
            }
            return;
        }
        let (font, size, lh) = (t.font(), t.size(), t.line_height());
        let auto = t.auto_resize != Some(false);
        let shown = if auto { t.source_text().into() } else { text::wrap(font, size, t.source_text(), t.width) };
        let (w, h) = text::measure(font, size, lh, &shown);
        let w = if auto { w } else { t.width };
        // keep the side it's aligned to where it is, also when rotated
        let k = match t.text_align.as_deref() {
            Some("center") => 0.5,
            Some("right") => 1.0,
            _ => 0.0,
        };
        let v = match t.vertical_align.as_deref() {
            Some("middle") => 0.5,
            Some("bottom") => 1.0,
            _ => 0.0,
        };
        let pin = rotate([t.x + t.width * k, t.y + t.height * v], shape::center(&t), t.angle);
        self.edit(id, |e| {
            e.text = Some(shown);
            (e.width, e.height) = (w, h);
            let offset = rotate([w * k, h * v], [w / 2.0, h / 2.0], e.angle);
            [e.x, e.y] = sub(pin, offset);
        });
        self.refresh(&HashSet::from([id.to_string()]));
    }

    fn layout_label(&mut self, container: &str) {
        let Some(c) = self.get(container).cloned() else { return };
        if c.kind == Kind::StickyNote {
            return self.layout_note(&c);
        }
        let Some(t) = c.bound_text_id().and_then(|t| self.get(t)).cloned() else { return };
        let (font, size, lh) = (t.font(), t.size(), t.line_height());
        if c.kind == Kind::Arrow {
            let shown = text::wrap(font, size, t.source_text(), label_width(&c, size));
            let (w, h) = text::measure(font, size, lh, &shown);
            let at = t.extra.get("labelPosition").and_then(Value::as_f64).unwrap_or(0.5);
            let p = along(&global_line(&c), at);
            self.edit(&t.id, |e| {
                e.text = Some(shown);
                (e.width, e.height, e.angle) = (w, h, 0.0);
                [e.x, e.y] = [p[0] - w / 2.0, p[1] - h / 2.0];
            });
            return;
        }
        let pad = LABEL_PADDING * 2.0;
        let inner = |side: f64| label_room(&c.kind, side);
        let outer = |side: f64| match c.kind {
            Kind::Ellipse => ((side.ceil() + pad) / SQRT_2 * 2.0).round(),
            Kind::Diamond => 2.0 * (side.ceil() + pad),
            _ => side.ceil() + pad,
        };
        let shown = text::wrap(font, size, t.source_text(), label_width(&c, size));
        let (w, h) = text::measure(font, size, lh, &shown);
        let (mut cw, mut ch) = (c.width, c.height);
        if h > inner(ch) {
            ch = outer(h);
        }
        if w > inner(cw) {
            cw = outer(w);
        }
        self.grow(&c, cw, ch);
        let Some(c) = self.get(container).cloned() else { return };
        let (iw, ih) = (inner(c.width), inner(c.height));
        let x = c.x + (c.width - iw) / 2.0
            + match t.text_align.as_deref() {
                Some("left") => 0.0,
                Some("right") => iw - w,
                _ => (iw - w) / 2.0,
            };
        let y = c.y + (c.height - ih) / 2.0
            + match t.vertical_align.as_deref() {
                Some("top") => 0.0,
                Some("bottom") => ih - h,
                _ => (ih - h) / 2.0,
            };
        self.place_label(&c, &t, shown, Bounds { x1: x, y1: y, x2: x + w, y2: y + h });
    }

    /// Resizes a shape downwards and to the right, along its own axes.
    fn grow(&mut self, c: &Element, w: f64, h: f64) {
        if (w, h) == (c.width, c.height) {
            return;
        }
        let top_left = rotate([c.x, c.y], shape::center(c), c.angle);
        self.edit(&c.id, |e| {
            (e.width, e.height) = (w, h);
            let offset = rotate([0.0, 0.0], [w / 2.0, h / 2.0], e.angle);
            [e.x, e.y] = sub(top_left, offset);
        });
    }

    /// Puts a label at a box that's turned along with its container.
    fn place_label(&mut self, c: &Element, t: &Element, shown: String, b: Bounds) {
        let mid = rotate(b.center(), shape::center(c), c.angle);
        let (w, h) = (b.width(), b.height());
        let at = (mid[0] - w / 2.0, mid[1] - h / 2.0);
        if (t.shown_text(), t.width, t.height, t.x, t.y, t.angle) != (shown.as_str(), w, h, at.0, at.1, c.angle) {
            self.edit(&t.id, |e| {
                e.text = Some(shown);
                (e.width, e.height, e.x, e.y, e.angle) = (w, h, at.0, at.1, c.angle);
            });
        }
    }

    /// Fits a sticky note's text to it, and its height to the text if that's not enough.
    fn layout_note(&mut self, c: &Element) {
        let label = c.bound_text_id().and_then(|t| self.get(t)).cloned();
        let (width, base) = (c.width.max(note::MIN_SIZE), c.base_height().max(note::MIN_SIZE));
        let fit = label.as_ref().map(|t| note::fit(t, width, base));
        let height = fit.as_ref().map_or(base, |f| base.max(f.height + note::INSET));
        self.grow(c, width, height);
        if c.extra.get("baseHeight") != Some(&json!(base)) {
            self.edit(&c.id, |e| {
                e.extra.insert("baseHeight".into(), json!(base));
            });
        }
        let (Some(c), Some(t), Some(f)) = (self.get(&c.id).cloned(), label, fit) else { return };
        let x = match t.text_align.as_deref() {
            Some("left") => note::PADDING,
            Some("right") => width - note::PADDING - f.width,
            _ => (width - f.width) / 2.0,
        };
        // down to the date
        let lowest = height - (note::INSET - note::PADDING) - f.height;
        let y = match t.vertical_align.as_deref() {
            Some("top") => note::PADDING,
            Some("bottom") => lowest,
            _ => ((height - f.height) / 2.0).min(lowest).max(note::PADDING),
        };
        if t.size() != f.size {
            let size = t.base_size();
            self.edit(&t.id, |e| {
                e.font_size = Some(f.size);
                e.extra.insert("baseFontSize".into(), json!(size));
            });
        }
        let at = [c.x + x, c.y + y];
        self.place_label(&c, &t, f.text, Bounds::from_corners(at, add(at, [f.width, f.height])));
    }

    /// Completes a new sticky note that was dragged out from `start`, or clicked:
    /// large enough for some text, and square unless `free`.
    pub fn finish_note(&mut self, id: &str, start: Pt, clicked: bool, free: bool) {
        let (min_w, min_h) = note::min_size(self.style.font, self.style.font_size);
        self.edit(id, |e| {
            let (mut w, mut h) = (e.width.max(min_w), e.height.max(min_h));
            if clicked {
                (w, h) = (note::SIZE.max(min_w), note::SIZE.max(min_h));
                [e.x, e.y] = [start[0] - w / 2.0, start[1] - h / 2.0];
            } else {
                if !free {
                    (w, h) = (w.max(h), w.max(h));
                }
                // away from where it was started
                if e.x < start[0] {
                    e.x += e.width - w;
                }
                if e.y < start[1] {
                    e.y += e.height - h;
                }
            }
            (e.width, e.height) = (w, h);
            e.extra.insert("baseHeight".into(), json!(h));
        });
    }

    /// Brings labels and attached arrows in line with changed elements.
    pub fn refresh(&mut self, changed: &HashSet<String>) {
        let labelled: Vec<String> = self
            .scene
            .elements
            .iter()
            .filter(|e| changed.contains(&e.id) && e.kind != Kind::Arrow)
            .filter(|e| e.kind == Kind::StickyNote || e.bound_text_id().is_some())
            .map(|e| e.id.clone())
            .collect();
        for id in &labelled {
            self.layout_label(id);
        }
        let touches = |b: &Option<Binding>| b.as_ref().is_some_and(|b| changed.contains(&b.element_id));
        let arrows: Vec<(String, bool)> = self
            .scene
            .elements
            .iter()
            .filter(|e| e.kind == Kind::Arrow)
            .filter_map(|e| {
                let pulled = touches(&e.start_binding) || touches(&e.end_binding);
                (pulled || changed.contains(&e.id)).then(|| (e.id.clone(), pulled))
            })
            .collect();
        for (id, pulled) in arrows {
            if pulled {
                self.update_arrow(&id);
            }
            self.layout_label(&id);
        }
    }

    // ---------------------------------------------------------------- arrows

    /// The shape an arrow's end at `p` would attach to: the one with the closest
    /// outline, but rather a smaller one that `p` is in as well.
    pub fn bind_target(&self, p: Pt, reach: f64, arrow: &str) -> Option<String> {
        // distances are positive inside of a shape
        let mut found: Vec<(&Element, f64)> = vec![];
        // a frame's background hides what's behind it, but not what's in it
        let mut hidden_by: Option<&str> = None;
        for e in self.scene.elements.iter().rev() {
            if hidden_by.is_some_and(|f| e.frame_id.as_deref() != Some(f)) || e.id == arrow || !e.is_bindable() {
                continue;
            }
            let near = if e.angle == 0.0 {
                Bounds::from_corners([e.x, e.y], [e.x + e.width, e.y + e.height])
            } else {
                shape::scene_bounds(e)
            };
            if !near.expand(reach).contains(p) || !self.visible_in_frame(e, p) {
                continue;
            }
            let poly = global_outline(e);
            let inside = in_polygon(p, &poly);
            let filled = e.kind == Kind::Image || !color::is_transparent(&e.background_color);
            if e.kind == Kind::Frame && inside {
                // attached to from the outside only
                hidden_by = filled.then_some(&e.id);
                continue;
            }
            let d = dist_to_polyline(p, &poly, true);
            if !inside && d > reach {
                continue;
            }
            if !e.locked {
                found.push((e, if inside { d } else { -d }));
            }
            if inside && filled {
                break;
            }
        }
        found.sort_by(|a, b| a.1.abs().total_cmp(&b.1.abs()));
        let (closest, d) = *found.first()?;
        let area = |b: Bounds| (b.width() * b.height()).max(1e-5);
        let c = shape::scene_bounds(closest);
        let smaller = found[1..].iter().find(|(e, d)| {
            let b = shape::scene_bounds(e);
            let w = (b.x2.min(c.x2) - b.x1.max(c.x1)).max(0.0);
            let h = (b.y2.min(c.y2) - b.y1.max(c.y1)).max(0.0);
            *d >= 0.0 && w * h / area(b) > 0.25 && area(b) / area(c) < 0.75
        });
        Some(smaller.filter(|_| d >= 0.0).map_or(closest, |s| s.0).id.clone())
    }

    /// Attaches an end of an arrow to a shape, or detaches it.
    pub fn bind(&mut self, arrow: &str, start: bool, target: Option<(&str, Pt, Attach)>) {
        let Some(a) = self.get(arrow).cloned() else { return };
        let (own, other) = if start {
            (&a.start_binding, &a.end_binding)
        } else {
            (&a.end_binding, &a.start_binding)
        };
        if let Some(old) = own {
            let still = other.as_ref().is_some_and(|o| o.element_id == old.element_id);
            if !still && target.is_none_or(|(id, ..)| id != old.element_id) {
                self.edit(&old.element_id, |e| e.remove_bound(arrow));
            }
        }
        let binding = target.and_then(|(id, p, how)| {
            let shape = self.get(id)?.clone();
            // an arrow within one shape goes to its exact ends, and so does one that's
            // put into a shape
            let within = encloses(&shape, how.mouse.filter(|_| !a.is_elbow()).unwrap_or(p));
            let inside = other.as_ref().is_some_and(|o| o.element_id == id)
                || if a.is_elbow() { how.aim == Aim::Exact && within } else { how.aim == Aim::Exact || within };
            let aim = if inside {
                p
            } else if let Some(m) = Some(how)
                .filter(|h| h.midpoints && h.mouse.is_none())
                .and_then(|h| snap_midpoint(&shape, p, h.reach, a.is_elbow()))
            {
                m
            } else if how.aim == Aim::Along && !a.is_elbow() {
                let pts = global_points(&a);
                let from = if pts.len() > 2 {
                    pts[if start { 1 } else { pts.len() - 2 }]
                } else {
                    self.aim_of(other).unwrap_or(pts[if start { pts.len() - 1 } else { 0 }])
                };
                project(&shape, from, p).unwrap_or(p)
            } else {
                p
            };
            Some(Binding {
                element_id: id.into(),
                fixed_point: Some(fraction(&shape, aim)),
                mode: if inside { "inside" } else { "orbit" }.into(),
            })
        });
        if let Some(b) = &binding {
            let already = self
                .get(&b.element_id)
                .is_some_and(|e| e.bound_elements.iter().flatten().any(|r| r.id == arrow));
            if !already {
                self.edit(&b.element_id, |e| e.add_bound(arrow, "arrow"));
            }
        }
        let both = binding.as_ref().zip(other.as_ref()).is_some_and(|(b, o)| b.element_id == o.element_id);
        if both && !a.is_elbow() {
            self.edit(arrow, |e| {
                let other = if start { &mut e.end_binding } else { &mut e.start_binding };
                other.iter_mut().for_each(|o| o.mode = "inside".into());
            });
        }
        if *own != binding {
            self.edit(arrow, |e| {
                if start {
                    e.start_binding = binding;
                } else {
                    e.end_binding = binding;
                }
            });
        }
    }

    /// Attaches an arrow to shapes, aimed at their middles.
    pub fn connect(&mut self, arrow: &str, from: Option<&str>, to: Option<&str>) {
        let own = from.is_some() && from == to;
        for (id, start) in [(from, true), (to, false)] {
            let Some(id) = id else { continue };
            // an arrow back to the same shape goes from a side to another one
            let (point, mode) = match (own, start) {
                (false, _) => ([0.5001, 0.5001], "orbit"),
                (true, true) => ([1.0, 0.5001], "inside"),
                (true, false) => ([0.5001, 1.0], "inside"),
            };
            self.tie(arrow, start, id, point, mode);
        }
        self.update_arrow(arrow);
    }

    /// Attaches an arrow to two shapes at points given as parts of their sizes.
    pub fn connect_at(&mut self, arrow: &str, from: (&str, Pt), to: (&str, Pt)) {
        self.tie(arrow, true, from.0, from.1, "orbit");
        self.tie(arrow, false, to.0, to.1, "orbit");
        self.update_arrow(arrow);
    }

    fn tie(&mut self, arrow: &str, start: bool, id: &str, point: Pt, mode: &str) {
        let b = Some(Binding { element_id: id.into(), fixed_point: Some(point), mode: mode.into() });
        self.edit(arrow, |e| *if start { &mut e.start_binding } else { &mut e.end_binding } = b);
        let known = |e: &Element| e.bound_elements.iter().flatten().any(|r| r.id == arrow);
        if self.get(id).is_some_and(|e| !known(e)) {
            self.edit(id, |e| e.add_bound(arrow, "arrow"));
        }
    }

    /// The point an attached end is aimed at.
    fn aim_of(&self, b: &Option<Binding>) -> Option<Pt> {
        let b = b.as_ref()?;
        let shape = self.get(&b.element_id)?;
        let fp = b.fixed_point.unwrap_or([0.5, 0.5]);
        let p = [shape.x + fp[0] * shape.width, shape.y + fp[1] * shape.height];
        Some(rotate(p, shape::center(shape), shape.angle))
    }

    /// Moves the attached ends of an arrow to where their shapes are now.
    pub fn update_arrow(&mut self, id: &str) {
        let Some(a) = self.get(id).cloned() else { return };
        let find = |b: &Option<Binding>| {
            let aim = self.aim_of(b)?;
            let b = b.as_ref()?;
            Some((self.get(&b.element_id)?.clone(), aim, b.mode == "inside"))
        };
        let (start, end) = (find(&a.start_binding), find(&a.end_binding));
        if start.is_none() && end.is_none() {
            return;
        }
        let mut pts = global_points(&a);
        let n = pts.len();
        if n < 2 {
            return;
        }
        let aim_of = |end: &Option<(Arc<Element>, Pt, bool)>, p: Pt| end.as_ref().map_or(p, |e| e.1);
        let (s_aim, e_aim) = (aim_of(&start, pts[0]), aim_of(&end, pts[n - 1]));
        if a.is_elbow() {
            let side = |t: &Option<(Arc<Element>, Pt, bool)>, p: Pt, other: Pt| match t {
                Some((shape, aim, false)) => elbow_exit(shape, *aim, other),
                _ => End { p, dir: elbow::heading(sub(other, p)), shape: None },
            };
            pts = elbow::route(&side(&start, s_aim, e_aim), &side(&end, e_aim, s_aim));
        } else {
            let (from_s, from_e) = if n == 2 { (e_aim, s_aim) } else { (pts[1], pts[n - 2]) };
            if let Some((shape, aim, inside)) = &start {
                pts[0] = if *inside { *aim } else { orbit(shape, from_s, *aim) };
            }
            if let Some((shape, aim, inside)) = &end {
                pts[n - 1] = if *inside { *aim } else { orbit(shape, from_e, *aim) };
            }
        }
        let stored = |t: &Option<(Arc<Element>, Pt, bool)>, p: Pt| {
            t.as_ref().filter(|t| a.is_elbow() && !t.2).map(|(shape, ..)| fraction(shape, p))
        };
        let (s, e) = (stored(&start, pts[0]), stored(&end, pts[pts.len() - 1]));
        if pts != global_points(&a) {
            self.edit(id, |e| set_global_points(e, &pts));
        }
        for (start, f) in [(true, s), (false, e)] {
            let Some(f) = f else { continue };
            let own = if start { &a.start_binding } else { &a.end_binding };
            if own.as_ref().is_some_and(|b| b.fixed_point != Some(f)) {
                self.edit(id, |e| {
                    let b = if start { &mut e.start_binding } else { &mut e.end_binding };
                    b.iter_mut().for_each(|b| b.fixed_point = Some(f));
                });
            }
        }
    }

    /// Moves one point of a line or arrow. `attach` lets arrow ends attach to shapes;
    /// `None` leaves them loose.
    pub fn move_point(&mut self, id: &str, i: usize, p: Pt, attach: Option<Attach>) {
        let Some(e) = self.get(id).cloned() else { return };
        let mut pts = global_points(&e);
        let n = pts.len();
        if i >= n {
            return;
        }
        // dragging either end of a closed line keeps it closed
        let closed = is_closed(&e);
        pts[i] = p;
        if closed && (i == 0 || i == n - 1) {
            (pts[0], pts[n - 1]) = (p, p);
        }
        if e.is_elbow() {
            pts = loose_elbow(pts[0], pts[n - 1]);
        }
        self.edit(id, |e| set_global_points(e, &pts));
        if e.kind == Kind::Arrow && (i == 0 || i == n - 1) {
            let target = attach.and_then(|a| Some((self.bind_target(a.mouse.unwrap_or(p), a.reach, id)?, a)));
            self.bind(id, i == 0, target.as_ref().map(|(t, a)| (t.as_str(), p, *a)));
            self.update_arrow(id);
        }
        self.layout_label(id);
    }

    /// Whether all that's selected are lines with an area to close.
    pub fn can_close_lines(&self) -> bool {
        let all = self.selection();
        !all.is_empty() && all.iter().all(|e| e.kind == Kind::Line && e.points.len() > 2 && !e.locked)
    }

    pub fn lines_closed(&self) -> bool {
        self.selection().iter().all(|e| is_closed(e))
    }

    /// Closes the selected lines, or takes them apart if they all are.
    pub fn toggle_closed(&mut self) {
        if !self.can_close_lines() {
            return;
        }
        let close = !self.lines_closed();
        for id in self.selected.clone() {
            self.edit(&id, |e| {
                if !close {
                    e.background_color = "transparent".into();
                } else if !is_closed(e) {
                    let mut pts = global_points(e);
                    let (n, first) = (pts.len(), pts[0]);
                    if n < 4 || dist(first, pts[n - 1]) > 20.0 {
                        pts.push(first);
                    } else {
                        pts[n - 1] = first;
                    }
                    set_global_points(e, &pts);
                }
                e.extra.insert("polygon".into(), json!(close));
            });
        }
        self.refresh(&self.selected.iter().cloned().collect());
    }

    /// Gives an arrow's end a head, or takes it away.
    pub fn toggle_head(&mut self, id: &str, start: bool) {
        let usual = if start { &self.style.start_head } else { &self.style.end_head };
        let usual = usual.clone().unwrap_or_else(|| "arrow".into());
        self.edit(id, |e| {
            let head = if start { &mut e.start_arrowhead } else { &mut e.end_arrowhead };
            *head = if head.is_some() { None } else { Some(usual) };
        });
    }

    pub fn insert_point(&mut self, id: &str, at: usize, p: Pt) {
        let Some(e) = self.get(id).cloned() else { return };
        let mut pts = global_points(&e);
        pts.insert(at.min(pts.len()), p);
        self.edit(id, |e| set_global_points(e, &pts));
    }

    // ------------------------------------------------------------ transforms

    /// Moves elements, from how they were in `from`.
    pub fn translate(&mut self, from: &Snapshot, ids: &Ids, d: Pt) {
        self.scene.elements = from.clone();
        let all = self.with_dependents(ids);
        let mut changed = HashSet::new();
        let only_arrows = self.elements_of(ids).iter().all(|e| e.kind == Kind::Arrow);
        let mut detach = vec![];
        for e in from.iter().filter(|e| all.contains(&e.id)) {
            let bound: Vec<_> =
                [&e.start_binding, &e.end_binding].into_iter().flatten().map(|b| &b.element_id).collect();
            if !bound.is_empty() && !bound.iter().all(|b| all.contains(*b)) {
                if !only_arrows {
                    // follows from the shapes that move
                    changed.insert(e.id.clone());
                    continue;
                }
                detach.push(e.id.clone());
            }
            self.edit(&e.id, |e| [e.x, e.y] = add([e.x, e.y], d));
            changed.insert(e.id.clone());
        }
        for id in detach {
            self.bind(&id, true, None);
            self.bind(&id, false, None);
        }
        self.refresh(&changed);
    }

    pub fn nudge(&mut self, d: Pt) {
        let from = self.scene.elements.clone();
        let ids = self.selected.clone();
        self.translate(&from, &ids, d);
    }

    /// Rotates elements around `c`, from how they were in `from`.
    pub fn rotate(&mut self, from: &Snapshot, ids: &Ids, c: Pt, angle: f64) {
        self.scene.elements = from.clone();
        let mut changed = HashSet::new();
        for e in from.iter().filter(|e| ids.contains(&e.id) && e.kind != Kind::Frame) {
            let mid = shape::center(e);
            let d = sub(rotate(mid, c, angle), mid);
            self.edit(&e.id, |e| {
                [e.x, e.y] = add([e.x, e.y], d);
                e.angle = (e.angle + angle).rem_euclid(PI * 2.0);
            });
            changed.insert(e.id.clone());
        }
        self.refresh(&changed);
    }

    /// The box handles are shown around: (box, rotation about its centre).
    pub fn transform_box(&self, from: &Snapshot, ids: &Ids) -> Option<(Bounds, f64)> {
        let els: Vec<_> = from.iter().filter(|e| ids.contains(&e.id)).collect();
        match els[..] {
            [] => None,
            [e] => Some((shape::unrotated_bounds(e), e.angle)),
            _ => Some((els.iter().fold(Bounds::EMPTY, |b, e| b.union(shape::scene_bounds(e))), 0.0)),
        }
    }

    /// Resizes elements by dragging a handle to `p`, from how they were in `from`.
    pub fn resize(&mut self, from: &Snapshot, ids: &Ids, h: Handle, p: Pt, ratio: bool, centered: bool) {
        let Some((b, angle)) = self.transform_box(from, ids) else { return };
        self.scene.elements = from.clone();
        let els: Vec<_> = from.iter().filter(|e| ids.contains(&e.id)).cloned().collect();
        let single = els.len() == 1;
        let c = b.center();
        let q = rotate(p, c, -angle);
        let (dx, dy) = h.dir();
        let text_side = single && els[0].is_text() && !h.is_corner();
        let ratio = ratio
            || (single && els[0].is_text() && h.is_corner())
            || (!single && els.iter().any(|e| e.is_text() || e.angle != 0.0));

        // the point that stays where it is
        let ax = if centered || dx == 0 { c[0] } else if dx > 0 { b.x1 } else { b.x2 };
        let ay = if centered || dy == 0 { c[1] } else if dy > 0 { b.y1 } else { b.y2 };
        let factor = |dir: i32, q: f64, anchor: f64, edge: f64| {
            let old = edge - anchor;
            if dir == 0 || old.abs() < 1e-6 {
                return 1.0;
            }
            // never quite nothing, so it can be scaled up again
            let s = (q - anchor) / old;
            let min = 1.0 / old.abs().max(1.0);
            if s.abs() < min { min.copysign(s) } else { s }
        };
        let mut sx = factor(dx, q[0], ax, if dx > 0 { b.x2 } else { b.x1 });
        let mut sy = factor(dy, q[1], ay, if dy > 0 { b.y2 } else { b.y1 });
        if ratio {
            if dx == 0 {
                sx = sy.abs();
            } else if dy == 0 {
                sy = sx.abs();
            } else {
                let s = sx.abs().max(sy.abs());
                (sx, sy) = (s.copysign(sx), s.copysign(sy));
            }
        }
        if text_side && dx != 0 {
            sx = sx.abs();
        }
        if single && els[0].kind == Kind::StickyNote {
            let least = |s: f64, size: f64| s.abs().max(note::MIN_SIZE / size.max(1.0));
            (sx, sy) = (least(sx, b.width()), least(sy, b.height()));
            if ratio {
                (sx, sy) = (sx.max(sy), sx.max(sy));
            }
        }
        let map = |m: Pt| rotate([ax + (m[0] - ax) * sx, ay + (m[1] - ay) * sy], c, angle);

        let mut changed = HashSet::new();
        for e in &els {
            let mid = if single { c } else { shape::center(e) };
            let to = map(mid);
            if text_side {
                if dx == 0 {
                    continue;
                }
                let w = (e.width * sx).max(e.size());
                self.edit(&e.id, |e| {
                    e.auto_resize = Some(false);
                    [e.x, e.y] = [to[0] - w / 2.0, to[1] - e.height / 2.0];
                    e.width = w;
                });
                self.remeasure(&e.id);
                continue;
            }
            self.edit(&e.id, |e| {
                scale_about_center(e, to, sx, sy);
                if !single && (sx < 0.0) != (sy < 0.0) {
                    e.angle = (-e.angle).rem_euclid(PI * 2.0);
                }
            });
            if e.is_text() {
                self.fit_scaled_text(&e.id);
            }
            if e.kind == Kind::StickyNote {
                if dy != 0 || ratio {
                    self.edit(&e.id, |e| {
                        e.extra.insert("baseHeight".into(), json!(e.height));
                    });
                }
                // the largest size its text may have grows along
                if let Some(t) = e.bound_text_id().filter(|_| ratio) {
                    self.edit(t, |t| t.set_font_size(t.base_size() * sx.abs()));
                }
            }
            changed.insert(e.id.clone());
        }
        self.refresh(&changed);
    }

    /// Glyph widths don't scale perfectly evenly with rounding: measure again, in place.
    fn fit_scaled_text(&mut self, id: &str) {
        let Some(t) = self.get(id) else { return };
        let (w, h) = text::measure(t.font(), t.size(), t.line_height(), t.shown_text());
        let c = shape::center(t);
        let auto = t.auto_resize != Some(false);
        self.edit(id, |e| {
            if auto {
                e.width = w;
            }
            e.height = h;
            [e.x, e.y] = [c[0] - e.width / 2.0, c[1] - h / 2.0];
        });
    }

    pub fn flip(&mut self, horizontal: bool) {
        let ids = self.selected.clone();
        let Some(b) = self.bounds_of(&ids) else { return };
        let c = b.center();
        let (sx, sy) = if horizontal { (-1.0, 1.0) } else { (1.0, -1.0) };
        let changed: HashSet<String> = ids.iter().cloned().collect();
        for e in self.elements_of(&ids) {
            let mid = shape::center(&e);
            let to = [c[0] + (mid[0] - c[0]) * sx, c[1] + (mid[1] - c[1]) * sy];
            self.edit(&e.id, |e| {
                scale_about_center(e, to, sx, sy);
                e.angle = (-e.angle).rem_euclid(PI * 2.0);
                for b in [&mut e.start_binding, &mut e.end_binding].into_iter().flatten() {
                    if let Some(f) = b.fixed_point.as_mut().filter(|_| ids.contains(&b.element_id)) {
                        let k = usize::from(!horizontal);
                        f[k] = 1.0 - f[k];
                    }
                }
            });
        }
        self.refresh(&changed);
    }

    // --------------------------------------------------------------- actions

    pub fn delete(&mut self, ids: &Ids) {
        let gone = self.with_labels(ids);
        self.scene.elements.retain(|e| !gone.contains(&e.id));
        for e in &mut self.scene.elements {
            let refers = |b: &Option<Binding>| b.as_ref().is_some_and(|b| gone.contains(&b.element_id));
            if refers(&e.start_binding)
                || refers(&e.end_binding)
                || e.frame_id.as_ref().is_some_and(|f| gone.contains(f))
                || e.bound_elements.iter().flatten().any(|b| gone.contains(&b.id))
            {
                let e = Arc::make_mut(e);
                if refers(&e.start_binding) {
                    e.start_binding = None;
                }
                if refers(&e.end_binding) {
                    e.end_binding = None;
                }
                if e.frame_id.as_ref().is_some_and(|f| gone.contains(f)) {
                    e.frame_id = None;
                }
                if let Some(l) = &mut e.bound_elements {
                    l.retain(|b| !gone.contains(&b.id));
                }
                e.touch();
            }
        }
        self.prune_selection();
    }

    pub fn delete_selected(&mut self) {
        let ids = self.selected.clone();
        let within = |e: &&Arc<Element>| e.container_id.is_none() && e.frame_id.as_ref().is_some_and(|f| ids.contains(f));
        let left: Ids = self.scene.elements.iter().filter(within).map(|e| e.id.clone()).collect();
        self.delete(&ids);
        // what was in a deleted frame
        self.selected = left;
        self.prune_selection();
    }

    /// Adds copies of elements, moved by `d`, and selects them.
    pub fn insert_copies(&mut self, source: &[Arc<Element>], d: Pt) {
        let ids: HashMap<&str, String> = source.iter().map(|e| (e.id.as_str(), new_id())).collect();
        let mut groups: HashMap<String, String> = HashMap::new();
        let old = self.scene.elements.len();
        for e in source {
            let mut n = (**e).clone();
            n.id = ids[e.id.as_str()].clone();
            // the seed stays, so that the copy looks the same
            [n.x, n.y] = add([n.x, n.y], d);
            for g in &mut n.group_ids {
                *g = groups.entry(g.clone()).or_insert_with(new_id).clone();
            }
            let map = |id: &String| ids.get(id.as_str()).cloned();
            n.frame_id = n.frame_id.and_then(|f| {
                map(&f).or_else(|| self.scene.elements[..old].iter().any(|e| e.id == f).then_some(f))
            });
            n.container_id = n.container_id.as_ref().and_then(map);
            for b in [&mut n.start_binding, &mut n.end_binding] {
                *b = b.take().and_then(|b| Some(Binding { element_id: map(&b.element_id)?, ..b }));
            }
            if let Some(l) = &mut n.bound_elements {
                *l = l.iter().filter_map(|r| Some(BoundRef { id: map(&r.id)?, kind: r.kind.clone() })).collect();
            }
            n.touch();
            self.scene.elements.push(Arc::new(n));
        }
        self.selected = self.scene.elements[old..]
            .iter()
            .filter(|e| e.container_id.is_none())
            .map(|e| e.id.clone())
            .collect();
    }

    pub fn duplicate(&mut self, d: Pt) {
        let source = self.elements_of(&self.with_dependents(&self.selected));
        self.insert_copies(&source, d);
    }

    /// The selection as a scene of its own, for the clipboard and exports.
    pub fn selection_scene(&self) -> Scene {
        Scene {
            elements: self.elements_of(&self.with_dependents(&self.selected)),
            files: self.scene.files.clone(),
            app_state: self.scene.app_state.clone(),
        }
    }

    /// Adds another scene's elements, centred at `at`.
    pub fn paste(&mut self, other: &Scene, at: Pt) {
        let b = other.elements.iter().fold(Bounds::EMPTY, |b, e| b.union(shape::scene_bounds(e)));
        if b.is_empty() {
            return;
        }
        self.scene.files.extend(other.files.iter().map(|(k, v)| (k.clone(), v.clone())));
        self.insert_copies(&other.elements, sub(at, b.center()));
        self.repair();
    }

    pub fn group_selected(&mut self) {
        if self.selected.len() < 2 {
            return;
        }
        let first = self.selected.iter().next().expect("not empty").clone();
        if self.group_of(&first) == self.selected {
            return;
        }
        let g = new_id();
        for id in self.with_labels(&self.selected) {
            self.edit(&id, |e| e.group_ids.push(g.clone()));
        }
        // a group is contiguous, at the place of its topmost element
        let ids = self.with_labels(&self.selected);
        let top = self.scene.elements.iter().rposition(|e| ids.contains(&e.id)).unwrap_or(0);
        let above = self.scene.elements.split_off(top + 1);
        let (mut below, group): (Vec<_>, Vec<_>) =
            self.scene.elements.drain(..).partition(|e| !ids.contains(&e.id));
        below.extend(group);
        below.extend(above);
        self.scene.elements = below;
    }

    pub fn ungroup(&mut self) {
        for id in self.with_labels(&self.selected) {
            if self.get(&id).is_some_and(|e| !e.group_ids.is_empty()) {
                self.edit(&id, |e| {
                    e.group_ids.pop();
                });
            }
        }
    }

    pub fn reorder(&mut self, order: Order) {
        let ids = self.with_dependents(&self.selected);
        let els = &mut self.scene.elements;
        let is = |e: &Arc<Element>| ids.contains(&e.id);
        match order {
            Order::Front | Order::Back => {
                let (sel, rest): (Vec<_>, Vec<_>) = els.drain(..).partition(is);
                *els = if order == Order::Front { [rest, sel] } else { [sel, rest] }.concat();
            }
            Order::Forward => {
                let mut i = els.len().saturating_sub(1);
                while i > 0 {
                    i -= 1;
                    if is(&els[i]) && !is(&els[i + 1]) {
                        els.swap(i, i + 1);
                    }
                }
            }
            Order::Backward => {
                for i in 1..els.len() {
                    if is(&els[i]) && !is(&els[i - 1]) {
                        els.swap(i, i - 1);
                    }
                }
            }
        }
        // labels go right above their containers
        let labels: Vec<_> = els.iter().filter(|e| e.container_id.is_some()).cloned().collect();
        els.retain(|e| e.container_id.is_none());
        for l in labels {
            let at = els.iter().position(|e| Some(&e.id) == l.container_id.as_ref());
            els.insert(at.map_or(els.len(), |i| i + 1), l);
        }
    }

    /// The selection as units that align and distribute as a whole.
    pub fn units(&self) -> Vec<(Ids, Bounds)> {
        let mut seen = Ids::new();
        let mut out = vec![];
        for id in &self.selected {
            if seen.contains(id) {
                continue;
            }
            let g = self.group_of(id);
            seen.extend(g.iter().cloned());
            if let Some(b) = self.bounds_of(&g) {
                out.push((g, b));
            }
        }
        out
    }

    pub fn align(&mut self, a: Align) {
        let Some(all) = self.bounds_of(&self.selected) else { return };
        for (ids, b) in self.units() {
            let d = match a {
                Align::Left => [all.x1 - b.x1, 0.0],
                Align::Right => [all.x2 - b.x2, 0.0],
                Align::CenterX => [all.center()[0] - b.center()[0], 0.0],
                Align::Top => [0.0, all.y1 - b.y1],
                Align::Bottom => [0.0, all.y2 - b.y2],
                Align::CenterY => [0.0, all.center()[1] - b.center()[1]],
            };
            let from = self.scene.elements.clone();
            self.translate(&from, &ids, d);
        }
    }

    /// Spaces the selection out evenly.
    pub fn distribute(&mut self, horizontal: bool) {
        let mut units = self.units();
        if units.len() < 3 {
            return;
        }
        let k = usize::from(!horizontal);
        let lo = |b: &Bounds| if horizontal { b.x1 } else { b.y1 };
        let hi = |b: &Bounds| if horizontal { b.x2 } else { b.y2 };
        units.sort_by(|a, b| (lo(&a.1) + hi(&a.1)).total_cmp(&(lo(&b.1) + hi(&b.1))));
        let start = units.iter().map(|u| lo(&u.1)).fold(f64::INFINITY, f64::min);
        let end = units.iter().map(|u| hi(&u.1)).fold(f64::NEG_INFINITY, f64::max);
        let used: f64 = units.iter().map(|u| hi(&u.1) - lo(&u.1)).sum();
        let gap = (end - start - used) / (units.len() - 1) as f64;
        let mut at = start;
        for (ids, b) in units {
            let mut d = [0.0, 0.0];
            d[k] = at - lo(&b);
            let from = self.scene.elements.clone();
            self.translate(&from, &ids, d);
            at += hi(&b) - lo(&b) + gap;
        }
    }

    pub fn set_locked(&mut self, ids: &Ids, locked: bool) {
        for id in self.with_labels(ids) {
            self.edit(&id, |e| e.locked = locked);
        }
        if locked {
            self.selected.clear();
        }
    }

    /// Changes a property of the selected elements and their labels.
    pub fn restyle(&mut self, f: impl Fn(&mut Element)) {
        self.restyle_these(self.with_labels(&self.selected), f);
    }

    pub fn restyle_these(&mut self, ids: Ids, f: impl Fn(&mut Element)) {
        for id in &ids {
            self.edit(id, &f);
        }
        for e in self.elements_of(&ids).iter().filter(|e| e.kind == Kind::StickyNote) {
            // notes are never transparent, and their text has the note's colour
            let solid = |c: &str, default: &str| if color::is_transparent(c) { default.into() } else { c.to_string() };
            let (ink, paper) = (solid(&e.stroke_color, note::INK), solid(&e.background_color, note::BACKGROUND));
            self.edit(&e.id, |e| (e.stroke_color, e.background_color) = (ink.clone(), paper));
            if let Some(t) = e.bound_text_id() {
                self.edit(t, |t| t.stroke_color = ink);
            }
        }
        let texts: Vec<_> = self.elements_of(&ids).iter().filter(|e| e.is_text()).map(|e| e.id.clone()).collect();
        for id in texts {
            self.remeasure(&id);
        }
        self.refresh(&ids.into_iter().collect());
    }

    /// Gives the selection the looks of another element.
    pub fn paste_style(&mut self, from: &Element, label: Option<&Element>) {
        let label = label.or(from.is_text().then_some(from));
        self.restyle(|e| {
            if !e.is_text() {
                if from.is_text() {
                    e.stroke_color = from.stroke_color.clone();
                    return;
                }
                e.stroke_color = from.stroke_color.clone();
                e.background_color = from.background_color.clone();
                e.fill_style = from.fill_style.clone();
                e.stroke_width = from.stroke_width;
                e.stroke_style = from.stroke_style.clone();
                e.roughness = from.roughness;
                e.opacity = from.opacity;
                if from.kind == Kind::Arrow && e.kind == Kind::Arrow {
                    e.start_arrowhead = from.start_arrowhead.clone();
                    e.end_arrowhead = from.end_arrowhead.clone();
                }
                if e.kind == from.kind && !e.is_elbow() {
                    e.roundness = from.roundness;
                }
            } else {
                let source = label.unwrap_or(from);
                e.stroke_color = source.stroke_color.clone();
                e.opacity = source.opacity;
                if source.is_text() {
                    e.font_family = source.font_family.clone();
                    e.set_font_size(source.base_size());
                    e.line_height = source.line_height;
                }
            }
        });
    }

    /// Puts moved or new elements in the frame at `at`, or takes them out of the one
    /// they no longer touch.
    pub fn update_frames(&mut self, ids: &Ids, at: Pt) {
        let frames: Vec<_> =
            self.scene.elements.iter().filter(|e| e.kind == Kind::Frame).cloned().collect();
        if frames.is_empty() {
            return;
        }
        for e in self.elements_of(&self.with_labels(ids)) {
            if e.kind == Kind::Frame {
                continue;
            }
            // along with its frame, it stays in it
            if e.frame_id.as_ref().is_some_and(|f| ids.contains(f)) {
                continue;
            }
            // a label goes where its shape goes
            let holder = e.container_id.as_ref().and_then(|c| self.get(c)).unwrap_or(&e);
            let b = shape::scene_bounds(holder);
            let touches = |f: &&Arc<Element>| shape::unrotated_bounds(f).intersects(&b);
            let there = frames.iter().rev().find(|f| shape::unrotated_bounds(f).contains(at)).filter(touches);
            let own = || frames.iter().find(|f| Some(&f.id) == e.frame_id.as_ref()).filter(touches);
            let now = there.or_else(own).map(|f| f.id.clone());
            if now != e.frame_id {
                let joins = now.is_some() && e.container_id.is_none();
                self.edit(&e.id, |e| e.frame_id = now);
                if joins {
                    self.tuck(&e.id);
                }
            }
        }
    }

    /// Puts a new element in the frame it was drawn in.
    pub fn place_in_frame(&mut self, id: &str, at: Pt) {
        self.update_frames(&Ids::from([id.to_string()]), at);
    }

    /// Puts a new element right below the frame it's in, on top of what else is in there.
    pub(crate) fn tuck(&mut self, id: &str) {
        let Some(e) = self.get(id).cloned() else { return };
        let Some(f) = e.frame_id.as_ref().and_then(|f| self.index(f)) else { return };
        let label = e.bound_text_id().and_then(|t| self.get(t)).cloned();
        if self.index(id).is_some_and(|i| i > f) {
            let moved = |o: &Arc<Element>| o.id == e.id || label.as_ref().is_some_and(|l| l.id == o.id);
            self.scene.elements.retain(|o| !moved(o));
            self.scene.elements.splice(f..f, std::iter::once(e).chain(label));
        }
    }

    /// The loose end of an arrow at a point that text can be put at: the arrow and
    /// whether it's its start.
    pub fn loose_end(&self, p: Pt, reach: f64) -> Option<(String, bool)> {
        let top = self.scene.elements.iter().rposition(|e| hits(e, p, reach / 2.0));
        self.scene.elements.iter().enumerate().rev().find_map(|(i, e)| {
            if e.kind != Kind::Arrow || e.locked || e.points.len() < 2 || top.is_some_and(|t| t > i) {
                return None;
            }
            let pts = global_points(e);
            let n = pts.len();
            [(false, &e.end_binding, pts[n - 1], pts[n - 2]), (true, &e.start_binding, pts[0], pts[1])]
                .into_iter()
                .find(|(_, bound, end, next)| bound.is_none() && end != next && dist(*end, p) < reach)
                .map(|(start, ..)| (e.id.clone(), start))
        })
    }

    /// Adds an empty text at the loose end of an arrow, and attaches the arrow to it.
    pub fn text_at_end(&mut self, arrow: &str, start: bool) -> Option<String> {
        let a = self.get(arrow)?.clone();
        let pts = global_points(&a);
        let n = pts.len();
        let (end, next) = if start { (pts[0], pts[1]) } else { (pts[n - 1], pts[n - 2]) };
        let mut t = self.new_element(Kind::Text, end);
        let d = sub(end, next);
        let dir = if d[0].abs() >= d[1].abs() { [1f64.copysign(d[0]), 0.0] } else { [0.0, 1f64.copysign(d[1])] };
        // so far along the arrow that it ends where it does now
        let along = (d[0] * dir[0] + d[1] * dir[1]) / dist(end, next);
        let g = if a.is_elbow() { 0.0 } else { gap(&t) };
        let anchor = lerp(next, end, 1.0 + g / along / dist(end, next));
        let (fixed, align, vertical) = match (dir[0] as i32, dir[1] as i32) {
            (1, _) => ([0.0, 0.5001], "left", "middle"),
            (-1, _) => ([1.0, 0.5001], "right", "middle"),
            (_, 1) => ([0.5001, 0.0], "center", "top"),
            _ => ([0.5001, 1.0], "center", "bottom"),
        };
        t.x = anchor[0] - if align == "center" { 0.5 } else { fixed[0] } * t.width;
        t.y = anchor[1] - if vertical == "middle" { 0.5 } else { fixed[1] } * t.height;
        t.text_align = Some(align.into());
        t.vertical_align = Some(vertical.into());
        t.add_bound(arrow, "arrow");
        let id = self.add(t);
        let b = Some(Binding { element_id: id.clone(), fixed_point: Some(fixed), mode: "orbit".into() });
        self.edit(arrow, |e| *if start { &mut e.start_binding } else { &mut e.end_binding } = b);
        Some(id)
    }

    /// Lets a new frame take in what it was drawn around.
    pub fn fill_frame(&mut self, frame: &str) {
        let Some(b) = self.get(frame).map(|f| shape::unrotated_bounds(f)) else { return };
        let inside: Ids = self
            .scene
            .elements
            .iter()
            .filter(|e| e.kind != Kind::Frame && e.frame_id.is_none() && e.container_id.is_none())
            .filter(|e| b.contains_bounds(&shape::scene_bounds(e)))
            .map(|e| e.id.clone())
            .collect();
        // a label goes where its shape goes
        for id in self.with_labels(&inside) {
            self.edit(&id, |e| e.frame_id = Some(frame.into()));
        }
    }

    // ------------------------------------------------- frames around the selection

    /// The frame that has the selection and nothing else in it.
    pub fn frame_to_remove(&self) -> Option<String> {
        let frame = self.selection().first()?.frame_id.clone()?;
        self.get(&frame)?;
        let inside = self.children(&frame);
        (inside == self.selected).then_some(frame)
    }

    /// What's in a frame, without the labels.
    fn children(&self, frame: &str) -> Ids {
        let within = |e: &&Arc<Element>| e.container_id.is_none() && e.frame_id.as_deref() == Some(frame);
        self.scene.elements.iter().filter(within).map(|e| e.id.clone()).collect()
    }

    /// Puts a new frame around the selection and whatever lies within it.
    pub fn wrap_in_frame(&mut self) {
        const PADDING: f64 = 16.0;
        let Some(b) = self.bounds_of(&self.selected) else { return };
        let mut inside = self.selected.clone();
        inside.extend(self.framed_along(b, b.expand(PADDING)));
        // a picture with something drawn on it fills its frame
        let picture = self
            .selection()
            .iter()
            .any(|e| e.kind == Kind::Image && shape::scene_bounds(e).contains_bounds(&b));
        let b = if picture { b } else { self.bounds_of(&inside).unwrap_or(b).expand(PADDING) };
        // a part of a group leaves it
        if let Some(open) = self.open_group.take() {
            for id in self.with_labels(&self.selected) {
                self.edit(&id, |e| {
                    if let Some(i) = e.group_ids.iter().position(|g| *g == open) {
                        e.group_ids.truncate(i);
                    }
                });
            }
        }
        let mut frame = self.new_element(Kind::Frame, [b.x1, b.y1]);
        (frame.width, frame.height) = (b.width(), b.height());
        let id = frame.id.clone();
        // it goes where its lowest element was, with all of them right below it
        let inside = self.with_labels(&inside);
        let at = self.scene.elements.iter().position(|e| inside.contains(&e.id)).unwrap_or(0);
        let (mut children, mut rest): (Vec<_>, Vec<_>) =
            self.scene.elements.drain(..).partition(|e| inside.contains(&e.id));
        children.push(Arc::new(frame));
        rest.splice(at..at, children);
        self.scene.elements = rest;
        for e in &inside {
            self.edit(e, |e| e.frame_id = Some(id.clone()));
        }
        self.selected = Ids::from([id]);
    }

    /// What isn't selected but within the new frame too. Groups come whole or not at all.
    fn framed_along(&self, selection: Bounds, frame: Bounds) -> Ids {
        let fits = |e: &Element| {
            e.kind != Kind::Frame && e.frame_id.is_none() && frame.contains_bounds(&shape::scene_bounds(e))
        };
        let mut out = Ids::new();
        for e in &self.scene.elements {
            if e.locked || e.container_id.is_some() || self.selected.contains(&e.id) || !fits(e) {
                continue;
            }
            let group = self.elements_of(&self.whole_group(&e.id));
            let touches = |e: &Arc<Element>| shape::scene_bounds(e).intersects(&selection);
            if group.iter().all(|e| fits(e)) && group.iter().any(touches) {
                out.extend(group.iter().filter(|e| e.container_id.is_none()).map(|e| e.id.clone()));
            }
        }
        out
    }

    /// Takes the frame around the selection away.
    pub fn remove_frame(&mut self) {
        if let Some(f) = self.frame_to_remove() {
            self.delete(&Ids::from([f]));
        }
    }

    /// Selects what's in a frame instead of the frame.
    pub fn select_inside(&mut self, frame: &str) {
        self.selected = self.children(frame);
    }

    /// Takes everything out of a frame, and leaves it where it is.
    pub fn empty_frame(&mut self, frame: &str) {
        for id in self.with_labels(&self.children(frame)) {
            self.edit(&id, |e| e.frame_id = None);
        }
    }

    // ----------------------------------------------------- texts and their shapes

    /// The selected text and the selected shape that it can be put in.
    pub fn text_and_shape(&self) -> Option<(String, String)> {
        let two = self.selection();
        let [a, b] = &two[..] else { return None };
        let (text, shape) = if a.is_text() { (a, b) } else { (b, a) };
        let free = shape.can_hold_text() && shape.bound_text_id().is_none_or(|t| self.get(t).is_none());
        (text.is_text() && text.container_id.is_none() && free).then(|| (text.id.clone(), shape.id.clone()))
    }

    /// The selected texts that can get a shape of their own.
    pub fn free_texts(&self) -> Vec<String> {
        if self.text_and_shape().is_some() {
            return vec![];
        }
        self.selection().iter().filter(|e| e.is_text() && e.container_id.is_none()).map(|e| e.id.clone()).collect()
    }

    /// Puts the selection in what fits it, or takes it out again: a text in a shape, texts in new
    /// shapes, anything else in a frame. Twice in a row gives what was there before.
    pub fn toggle_wrap(&mut self) {
        let last = self.wrapped.take().filter(|w| w.selection == self.selected);
        let made = match last {
            Some(w) if !w.out.is_empty() => {
                if self.wrap_again(&w) {
                    return;
                }
                Ids::new()
            }
            Some(w) => w.made,
            None => Ids::new(),
        };
        if self.text_and_shape().is_some() {
            return self.bind_text();
        }
        let all = self.selection();
        let texts = self.free_texts().len();
        let labelled = self.labelled();
        if texts > 0 && texts + labelled.len() == all.len() {
            self.wrap_texts();
            let made = self.selected.clone();
            self.selected.extend(labelled.into_iter().map(|l| l.0));
            self.wrapped = Some(Wrapped { selection: self.selected.clone(), made, out: vec![] });
        } else if !all.is_empty() && labelled.len() == all.len() {
            let out = |(c, t): &(String, String)| {
                let get = |id: &String| self.get(id).expect("both are there").clone();
                (get(c), get(t), made.contains(c))
            };
            let out: Vec<_> = labelled.iter().map(out).collect();
            self.unbind_texts();
            for (shape, text) in labelled.iter().filter(|l| made.contains(&l.0)) {
                // it's only there for the text
                self.move_arrows(shape, text);
                self.scene.elements.retain(|e| e.id != *shape);
                self.selected.remove(shape);
                self.refresh(&HashSet::from([text.clone()]));
            }
            self.wrapped = Some(Wrapped { selection: self.selected.clone(), made: Ids::new(), out });
        } else if let Some(f) = self.frame_to_unwrap() {
            let inside = self.children(&f);
            self.delete(&Ids::from([f]));
            self.selected = inside;
        } else if all.iter().all(|e| e.kind != Kind::Frame) {
            self.wrap_in_frame();
        }
    }

    /// Puts texts back that were just taken out of their shapes.
    fn wrap_again(&mut self, w: &Wrapped) -> bool {
        let fits = |(c, t, made): &(Arc<Element>, Arc<Element>, bool)| {
            self.get(&c.id).is_none() == *made
                && self.get(&c.id).is_none_or(|c| c.bound_text_id().is_none())
                && self.get(&t.id).is_some_and(|t| t.container_id.is_none())
        };
        if !w.out.iter().all(fits) {
            return false;
        }
        let mut made = Ids::new();
        for (c, t, new) in &w.out {
            if *new {
                let mut c = (**c).clone();
                c.bound_elements = None;
                let at = self.index(&t.id).unwrap_or(0);
                made.insert(c.id.clone());
                self.scene.elements.insert(at, Arc::new(c));
                self.move_arrows(&t.id, &t.container_id.clone().unwrap_or_default());
            }
            self.put_in(&t.id, &c.id);
            // as it was in there
            self.edit(&t.id, |e| {
                (e.text_align, e.vertical_align) = (t.text_align.clone(), t.vertical_align.clone());
                for key in ["labelPosition", "baseFontSize"] {
                    if let Some(v) = t.extra.get(key) {
                        e.extra.insert(key.into(), v.clone());
                    }
                }
            });
            self.remeasure(&t.id);
            self.refresh(&HashSet::from([c.id.clone()]));
            self.selected.remove(&t.id);
            self.selected.insert(c.id.clone());
        }
        self.wrapped = Some(Wrapped { selection: self.selected.clone(), made, out: vec![] });
        true
    }

    /// The one frame that's selected, with or without what's in it; or the one all of whose
    /// contents are.
    fn frame_to_unwrap(&self) -> Option<String> {
        let all = self.selection();
        let frames: Vec<_> = all.iter().filter(|e| e.kind == Kind::Frame).collect();
        match frames[..] {
            [] => self.frame_to_remove(),
            [f] => all.iter().all(|e| e.id == f.id || e.frame_id.as_ref() == Some(&f.id)).then(|| f.id.clone()),
            _ => None,
        }
    }

    /// Selected texts, or the one that's given: as wide as what's in them, or else of a width
    /// that stays.
    pub fn toggle_auto_size(&mut self, one: Option<&str>) {
        let free = |id: &String| self.get(id).is_some_and(|e| e.is_text() && e.container_id.is_none());
        let ids: Vec<String> = match one {
            Some(id) => vec![id.to_string()],
            None => self.selected.iter().cloned().collect(),
        };
        let ids: Vec<String> = ids.into_iter().filter(free).collect();
        let on = ids.iter().filter_map(|id| self.get(id)).any(|e| e.auto_resize == Some(false));
        for id in &ids {
            let Some(old) = self.get(id).cloned() else { continue };
            self.edit(id, |e| {
                e.auto_resize = Some(on);
                if !on {
                    e.width += 1.0;
                }
            });
            self.remeasure(id);
            if on {
                // the side it's aligned to stays
                let part = match old.text_align.as_deref() {
                    Some("center") => 0.5,
                    Some("right") => 1.0,
                    _ => 0.0,
                };
                let at = |e: &Element| rotate([e.x + e.width * part, e.y], shape::center(e), e.angle);
                let d = self.get(id).map_or([0.0, 0.0], |e| sub(at(&old), at(e)));
                self.edit(id, |e| [e.x, e.y] = add([e.x, e.y], d));
            }
        }
        self.refresh(&ids.into_iter().collect());
    }

    /// Arrows at one element go to another.
    fn move_arrows(&mut self, from: &str, to: &str) {
        let arrows: Vec<BoundRef> = self.get(from).and_then(|e| e.bound_elements.clone()).unwrap_or_default();
        for a in arrows {
            self.edit(&a.id, |e| {
                for b in [&mut e.start_binding, &mut e.end_binding].into_iter().flatten().filter(|b| b.element_id == from) {
                    b.element_id = to.into();
                }
            });
            self.edit(to, |e| e.add_bound(&a.id, &a.kind));
        }
        self.edit(from, |e| e.bound_elements = None);
    }

    /// Makes a text the label of a shape.
    fn put_in(&mut self, text: &str, shape: &str) {
        let Some(c) = self.get(shape).cloned() else { return };
        self.edit(text, |t| {
            t.container_id = Some(c.id.clone());
            t.text_align = Some("center".into());
            t.vertical_align = Some("middle".into());
            t.auto_resize = Some(true);
            t.angle = if c.kind == Kind::Arrow { 0.0 } else { c.angle };
            t.group_ids = c.group_ids.clone();
            t.frame_id = c.frame_id.clone();
            t.extra.remove("labelPosition");
        });
        self.edit(shape, |c| c.add_bound(text, "text"));
        // right above its shape
        if let Some(i) = self.index(text) {
            let t = self.scene.elements.remove(i);
            let at = self.index(shape).map_or(i, |i| i + 1);
            self.scene.elements.insert(at, t);
        }
        self.remeasure(text);
        self.refresh(&HashSet::from([shape.to_string()]));
    }

    /// Puts the selected text in the selected shape.
    pub fn bind_text(&mut self) {
        let Some((text, shape)) = self.text_and_shape() else { return };
        let (Some(t), Some(c)) = (self.get(&text).cloned(), self.get(&shape).cloned()) else { return };
        if c.is_bindable() {
            self.move_arrows(&text, &shape);
        }
        if c.kind == Kind::StickyNote {
            // a note and its text have the same colour
            let ink = if color::is_transparent(&t.stroke_color) { c.stroke_color.clone() } else { t.stroke_color.clone() };
            self.edit(&shape, |c| c.stroke_color = ink.clone());
            self.edit(&text, |t| {
                t.stroke_color = ink;
                t.extra.insert("baseFontSize".into(), json!(t.size()));
            });
        }
        self.put_in(&text, &shape);
        self.selected = Ids::from([shape]);
    }

    /// Draws a box around each selected text, with the text as its label.
    pub fn wrap_texts(&mut self) {
        let mut boxes = Ids::new();
        for text in self.free_texts() {
            let Some(t) = self.get(&text).cloned() else { continue };
            let mut c = Element::new(Kind::Rectangle);
            c.stroke_color = t.stroke_color.clone();
            c.roundness = Some(Roundness { kind: 3, value: None });
            [c.x, c.y] = [t.x - LABEL_PADDING, t.y - LABEL_PADDING];
            (c.width, c.height) = (t.width.ceil() + LABEL_PADDING * 2.0, t.height.ceil() + LABEL_PADDING * 2.0);
            c.angle = t.angle;
            c.group_ids = t.group_ids.clone();
            c.frame_id = t.frame_id.clone();
            let id = c.id.clone();
            let at = self.index(&text).unwrap_or(0);
            self.scene.elements.insert(at, Arc::new(c));
            self.move_arrows(&text, &id);
            self.put_in(&text, &id);
            boxes.insert(id);
        }
        self.selected = boxes;
    }

    /// The selected shapes that have a text in them.
    pub fn labelled(&self) -> Vec<(String, String)> {
        let label = |c: &Arc<Element>| {
            let t = c.bound_text_id().filter(|t| self.get(t).is_some())?;
            Some((c.id.clone(), t.to_string()))
        };
        self.selection().iter().filter_map(label).collect()
    }

    /// Takes the texts out of the selected shapes. They stay where they are, as they are.
    pub fn unbind_texts(&mut self) {
        for (shape, text) in self.labelled() {
            self.edit(&text, |t| {
                t.container_id = None;
                t.auto_resize = Some(false);
                t.extra.remove("labelPosition");
                t.extra.remove("baseFontSize");
            });
            self.edit(&shape, |c| c.remove_bound(&text));
            // a shape that grew with its text is as before again
            if let (Some((before, grown)), Some(c)) = (self.grown.remove(&shape), self.get(&shape).cloned())
                && c.height == grown
            {
                self.grow(&c, c.width, before);
            }
            self.refresh(&HashSet::from([shape]));
            self.selected.insert(text);
        }
    }

    /// Lets a text of a fixed width be as wide as what's in it again.
    pub fn auto_size(&mut self, text: &str) {
        self.edit(text, |e| e.auto_resize = Some(true));
        self.remeasure(text);
    }

    // ------------------------------------------------- what the selection allows

    /// Whether there's more than one thing to line up.
    pub fn can_align(&self) -> bool {
        self.units().len() > 1 && !self.selection().iter().any(|e| e.kind == Kind::Frame)
    }
    pub fn can_distribute(&self) -> bool {
        self.units().len() > 2 && !self.selection().iter().any(|e| e.kind == Kind::Frame)
    }
    pub fn can_group(&self) -> bool {
        let own = |e: &Arc<Element>| e.frame_id.as_ref().is_some_and(|f| self.selected.contains(f));
        self.selected.len() > 1 && self.units().len() > 1 && !self.selection().iter().any(own)
    }
}

// ------------------------------------------------------------------ geometry

/// Whether a point is on a frame's name. `px` is the size of a pixel on the screen.
pub fn on_name(e: &Element, p: Pt, px: f64) -> bool {
    let width = text::measure(2, 14.0, 1.25, e.title()).0 * px;
    let name = Bounds { x1: 0.0, y1: -22.0 * px, x2: e.width.min(width), y2: 0.0 };
    e.kind == Kind::Frame && name.contains(sub(p, [e.x, e.y]))
}

fn hits(e: &Element, p: Pt, tolerance: f64) -> bool {
    let reach = tolerance + e.stroke_width / 2.0;
    let q = sub(rotate(p, shape::center(e), -e.angle), [e.x, e.y]);
    let b = shape::local_bounds(e);
    if e.kind == Kind::Frame {
        // both are the same size at every zoom, and a click reaches 6 pixels
        let px = tolerance / 6.0;
        return dist_to_polyline(q, &shape::outline(e), true) <= tolerance + px || on_name(e, p, px);
    }
    if !b.expand(reach).contains(q) {
        return false;
    }
    let filled = !color::is_transparent(&e.background_color);
    match e.kind {
        Kind::Rectangle | Kind::Diamond | Kind::Ellipse => {
            let poly = shape::outline(e);
            (filled && in_polygon(q, &poly)) || dist_to_polyline(q, &poly, true) <= reach
        }
        Kind::Line | Kind::Arrow | Kind::Freedraw => {
            let line = shape::centerline(e);
            let reach = if e.kind == Kind::Freedraw { reach + e.stroke_width } else { reach };
            dist_to_polyline(q, &line, false) <= reach
                || (filled && shape::is_loop(&e.points) && in_polygon(q, &line))
        }
        _ => true,
    }
}

fn global_outline(e: &Element) -> Vec<Pt> {
    let c = shape::center(e);
    shape::visible_outline(e).into_iter().map(|p| rotate(add(p, [e.x, e.y]), c, e.angle)).collect()
}

fn global_line(e: &Element) -> Vec<Pt> {
    let c = shape::center(e);
    shape::centerline(e).iter().map(|p| rotate(add(*p, [e.x, e.y]), c, e.angle)).collect()
}

/// Where the label of an arrow without one goes.
pub fn label_place(arrow: &Element) -> Pt {
    along(&global_line(arrow), 0.5)
}

/// Whether a point is within a shape, filled or not.
pub fn encloses(e: &Element, p: Pt) -> bool {
    in_polygon(p, &global_outline(e))
}

pub fn global_points(e: &Element) -> Vec<Pt> {
    let c = shape::center(e);
    e.points.iter().map(|p| rotate(add(*p, [e.x, e.y]), c, e.angle)).collect()
}

/// Whether a line's first and last point are one. They can be in the same place without that.
pub fn is_closed(e: &Element) -> bool {
    let n = e.points.len();
    e.kind == Kind::Line && n > 3 && e.points[0] == e.points[n - 1] && e.extra.get("polygon") != Some(&json!(false))
}

pub fn set_global_points(e: &mut Element, pts: &[Pt]) {
    // taken apart, but the ends weren't moved yet
    let apart = e.points.len() > 3 && e.points[0] == e.points[e.points.len() - 1] && !is_closed(e);
    let o = pts[0];
    [e.x, e.y] = o;
    e.points = pts.iter().map(|p| sub(*p, o)).collect();
    e.angle = 0.0;
    let b = Bounds::from_points(e.points.iter().copied());
    (e.width, e.height) = (b.width(), b.height());
    if e.kind == Kind::Line {
        let closed = e.points.len() > 3 && e.points[0] == e.points[e.points.len() - 1];
        e.extra.insert("polygon".into(), json!(closed && !apart));
    }
    // positions of an elbow arrow's segments fixed by hand no longer apply
    e.extra.remove("fixedSegments");
}

pub fn set_arrow_type(e: &mut Element, t: ArrowType) {
    e.elbowed = Some(t == ArrowType::Elbow);
    e.roundness = (t == ArrowType::Round).then_some(Roundness { kind: 2, value: None });
    if t == ArrowType::Elbow && e.points.len() > 1 {
        let pts = global_points(e);
        set_global_points(e, &loose_elbow(pts[0], pts[pts.len() - 1]));
    }
}

pub fn arrow_type(e: &Element) -> ArrowType {
    match (e.is_elbow(), e.roundness.is_some()) {
        (true, _) => ArrowType::Elbow,
        (_, true) => ArrowType::Round,
        _ => ArrowType::Sharp,
    }
}

/// The middles of a shape's sides, or a diamond's corners: right, bottom, left and top.
pub fn midpoints(e: &Element) -> Vec<Pt> {
    if e.arc.is_some_and(|a| a.sweep.abs() < PI * 2.0) {
        return vec![];
    }
    let (w, h) = (e.width, e.height);
    // the tips of a diamond's round corners
    let (mut x, mut y) = (0.0, 0.0);
    if e.kind == Kind::Diamond {
        (x, y) = (shape::corner_radius(w / 2.0, e) / 4.0, shape::corner_radius(h / 2.0, e) / 4.0);
    }
    let c = shape::center(e);
    [[w - x, h / 2.0], [w / 2.0, h - y], [x, h / 2.0], [w / 2.0, y]]
        .map(|p| rotate(add(p, [e.x, e.y]), c, e.angle))
        .to_vec()
}

/// The middle of a side that an arrow's end at `p` is drawn to.
pub fn snap_midpoint(shape: &Element, p: Pt, reach: f64, elbow: bool) -> Option<Pt> {
    let mids = midpoints(shape);
    if mids.is_empty() {
        return None;
    }
    let near = reach + shape.stroke_width / 2.0;
    if !elbow {
        // from the outside only
        return mids.into_iter().find(|m| dist(*m, p) <= near).filter(|_| !in_polygon(p, &global_outline(shape)));
    }
    // anywhere in line with the middle
    let c = shape::center(shape);
    let d = sub(rotate(p, c, -shape.angle), c);
    if dist(d, [0.0, 0.0]) < gap(shape) {
        return None;
    }
    let share = |side: f64| (side * 0.05).min(near).max(5.0);
    let (across, down) = (d[1].abs() < share(shape.height), d[0].abs() < share(shape.width));
    let side = match (across, down) {
        (true, _) if d[0] <= 0.0 => 2,
        (_, true) if d[1] <= 0.0 => 3,
        (true, _) => 0,
        (_, true) => 1,
        _ => {
            // or the middle of one of a diamond's edges
            if shape.kind != Kind::Diamond {
                return None;
            }
            let edge = [(shape.width / 4.0).copysign(d[0]), (shape.height / 4.0).copysign(d[1])];
            let zone = add(edge, [gap(shape).copysign(d[0]), gap(shape).copysign(d[1])]);
            let near = share(shape.height).max(share(shape.width));
            return (dist(zone, d) < near).then(|| rotate(add(c, edge), c, shape.angle));
        }
    };
    Some(mids[side])
}

/// A point as a fraction of a shape's size.
fn fraction(shape: &Element, p: Pt) -> Pt {
    let q = rotate(p, shape::center(shape), -shape.angle);
    let f = |v: f64, o: f64, size: f64| {
        let f = if size.abs() < 1.0 { 0.5 } else { (v - o) / size };
        // exactly the middle isn't well-defined for the web app
        if (f - 0.5).abs() < 1e-4 { 0.5001 } else { f }
    };
    [f(q[0], shape.x, shape.width), f(q[1], shape.y, shape.height)]
}

/// The fraction of a shape's size to aim at, for an end at `p`.
fn anchor(shape: &Element, p: Pt) -> Pt {
    let c = shape::center(shape);
    let poly = global_outline(shape);
    let mut q = p;
    if !in_polygon(p, &poly) {
        let mut best = f64::INFINITY;
        for i in 0..poly.len() {
            let s = closest_on_segment(p, poly[i], poly[(i + 1) % poly.len()]);
            if dist(s, p) < best {
                (best, q) = (dist(s, p), s);
            }
        }
        q = lerp(q, c, 0.02);
    }
    let mut fp = fraction(shape, q);
    // aiming at about the centre means the centre
    if (fp[0] - 0.5).abs() < 0.1 && (fp[1] - 0.5).abs() < 0.1 {
        fp = [0.5001, 0.5001];
    }
    fp
}

/// Where an arrow from `from` through `p` first meets one of a shape's diagonals, or
/// for round shapes and diamonds the lines through its middle, if that's inside of it.
fn project(shape: &Element, from: Pt, p: Pt) -> Option<Pt> {
    if dist(from, p) < 3.0 {
        return None;
    }
    let (x, y, w, h) = (shape.x, shape.y, shape.width, shape.height);
    let lines = if matches!(shape.kind, Kind::Diamond | Kind::Ellipse) {
        [[[x + w / 2.0, y], [x + w / 2.0, y + h]], [[x + w, y + h / 2.0], [x, y + h / 2.0]]]
    } else {
        [[[x, y], [x + w, y + h]], [[x + w, y], [x, y + h]]]
    };
    let c = shape::center(shape);
    let k = 2.0 + (w.hypot(h)) / dist(from, p);
    let far = lerp(from, p, k);
    let inset = if shape.kind == Kind::Rectangle { 15.0 } else { 0.0 };
    lines
        .into_iter()
        .filter_map(|[a, b]| {
            let l = dist(a, b);
            if l <= inset * 2.0 {
                return None;
            }
            let at = |t: f64| rotate(lerp(a, b, t), c, shape.angle);
            segment_intersection(from, far, at(inset / l), at(1.0 - inset / l))
        })
        .min_by(|a, b| dist(*a, from).total_cmp(&dist(*b, from)))
        .filter(|q| encloses(shape, *q))
}

fn gap(shape: &Element) -> f64 {
    5.0 + shape.stroke_width / 2.0
}

/// Where an arrow coming from `from`, aimed at `aim`, stops in front of a shape.
fn orbit(shape: &Element, from: Pt, aim: Pt) -> Pt {
    let poly = global_outline(shape);
    if in_polygon(from, &poly) {
        return aim;
    }
    let hit = (0..poly.len())
        .filter_map(|i| segment_intersection(from, aim, poly[i], poly[(i + 1) % poly.len()]))
        .min_by(|a, b| dist(*a, from).total_cmp(&dist(*b, from)));
    // what's aimed at may be on the outline itself
    let hit = hit.unwrap_or(aim);
    let d = dist(hit, from);
    if d < 1e-6 {
        return hit;
    }
    // step back until the gap to the outline is right, however oblique the angle
    let (mut lo, mut hi) = (0.0, (d / 2.0).min(gap(shape) * 6.0));
    for _ in 0..20 {
        let mid = (lo + hi) / 2.0;
        if dist_to_polyline(lerp(hit, from, mid / d), &poly, true) < gap(shape) {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    lerp(hit, from, hi / d)
}

/// Where and in which direction an elbow arrow leaves a shape: on the side it aims
/// at, or if that's the middle, on the one towards `other`.
fn elbow_exit(shape: &Element, aim: Pt, other: Pt) -> End {
    let b = shape::scene_bounds(shape);
    let c = b.center();
    let g = gap(shape);
    let size = [b.width().max(1.0) / 2.0, b.height().max(1.0) / 2.0];
    let own = [shape.width.max(1.0) / 2.0, shape.height.max(1.0) / 2.0];
    let at = sub(rotate(aim, c, -shape.angle), c);
    let at = [at[0] / own[0], at[1] / own[1]];
    // the corners of a diamond are where its sides meet
    let edge = if shape.kind == Kind::Diamond { at[0].abs() + at[1].abs() } else { at[0].abs().max(at[1].abs()) };
    let dir = if edge > 0.8 {
        elbow::heading(rotate(elbow::heading(at), [0.0, 0.0], shape.angle))
    } else {
        elbow::heading(sub(other, c))
    };
    // from the box in to the outline, which matters for ellipses and diamonds
    let poly = global_outline(shape);
    let k = usize::from(dir[0] == 0.0);
    let (mut far, mut near) = (aim, aim);
    far[k] = c[k] + dir[k] * (size[k] + 1.0);
    near[k] = c[k];
    let mut p = (0..poly.len())
        .filter_map(|i| segment_intersection(far, near, poly[i], poly[(i + 1) % poly.len()]))
        .min_by(|a, b| dist(*a, far).total_cmp(&dist(*b, far)))
        .unwrap_or(sub(far, dir));
    p[k] += dir[k] * g;
    p[1 - k] = aim[1 - k];
    End { p, dir, shape: Some(b) }
}

/// A right-angled path between two points that aren't attached to anything.
fn loose_elbow(s: Pt, e: Pt) -> Vec<Pt> {
    let end = |p: Pt, other: Pt| End { p, dir: elbow::heading(sub(other, p)), shape: None };
    elbow::route(&end(s, e), &end(e, s))
}

/// The point a fraction of the way along a line.
fn along(line: &[Pt], t: f64) -> Pt {
    let total: f64 = line.windows(2).map(|w| dist(w[0], w[1])).sum();
    let mut left = total * t;
    for w in line.windows(2) {
        let d = dist(w[0], w[1]);
        if d > 0.0 && left <= d {
            return lerp(w[0], w[1], left / d);
        }
        left -= d;
    }
    line.last().copied().unwrap_or([0.0, 0.0])
}

/// Scales an element, negative factors mirroring it, and centres it at `to`.
fn scale_about_center(e: &mut Element, to: Pt, sx: f64, sy: f64) {
    if e.has_points() {
        let o = e.points[0];
        for p in &mut e.points {
            *p = [(p[0] - o[0]) * sx, (p[1] - o[1]) * sy];
        }
        let b = Bounds::from_points(e.points.iter().copied());
        (e.width, e.height) = (b.width(), b.height());
        e.extra.remove("fixedSegments");
    } else {
        e.width *= sx.abs();
        e.height *= sy.abs();
        if e.is_text() {
            e.font_size = Some((e.size() * sx.abs()).max(1.0));
        }
        if let Some(s) = &mut e.scale {
            *s = [s[0] * sx.signum(), s[1] * sy.signum()];
        }
    }
    let c = shape::local_bounds(e).center();
    [e.x, e.y] = sub(to, c);
}
