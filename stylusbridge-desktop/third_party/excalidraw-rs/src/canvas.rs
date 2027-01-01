//! The canvas: view, mouse gestures, text editing in place, and painting.
//!
//! Each element is rasterised once at the current zoom and kept as a texture, so
//! panning and dragging only move textures around.

use crate::app::{App, Dialog, Tool};
use crate::color;
use crate::editor::*;
use crate::fill;
use crate::flowchart::Flow;
use crate::geom::*;
use crate::icons;
use crate::lang::t;
use crate::model::*;
use crate::pie::{self, Slicing};
use crate::raster::{self, Images, PixelRect};
use crate::recognize::recognize;
use crate::shape::{self, Drawing};
use crate::sheets::{Picture, Sheets};
use crate::snapping::{self, Around, Guide};
use crate::text;
use crate::trail::{self, Trail};
use crate::typing;
use egui::{Color32, CursorIcon, Pos2, Rect, Sense, Shape as Paint, Stroke, pos2, vec2};
use std::collections::HashMap;
use std::f64::consts::PI;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Instant;

pub const GRID: f64 = 20.0;
const MIN_ZOOM: f64 = 0.1;
const MAX_ZOOM: f64 = 30.0;
/// How far the box around a text is from it, in pixels.
const TEXT_BOX: f64 = 4.0;
/// How large the points of a line are while they're edited, in pixels. Else they're half as large.
const POINT: f64 = 10.0;
/// Elements with more pixels than this are only rasterised around the window.
const WHOLE_LIMIT: f64 = 4e6;

pub enum Gesture {
    None,
    Pan { last: Pos2 },
    /// `deep` is whether groups don't count.
    Marquee { start: Pt, end: Pt, base: Ids, deep: bool },
    Move { from: Snapshot, start: Pt, moved: bool, copied: bool, clicked: Option<String>, was_selected: bool },
    Resize { from: Snapshot, handle: Handle, offset: Pt },
    Rotate { from: Snapshot, center: Pt, start: f64, base: f64 },
    /// `offset` is from the mouse to the point.
    Point { from: Snapshot, id: String, index: usize, offset: Pt },
    /// On the handle between two points, which adds one there once it's dragged.
    Middle { id: String, index: usize, start: Pt },
    /// Dragging out a new element.
    Create { id: String, start: Pt, from: Snapshot },
    /// Clicking the points of a line; `points` are placed, the last one follows the mouse.
    Points { id: String, points: Vec<Pt>, from: Snapshot },
    /// Pressed with the text tool: a click, or dragging out how wide the text is.
    TextBox { start: Pt, end: Pt },
    /// Dragging a side of the text that's written in.
    TextSide { from: Snapshot, handle: Handle, offset: Pt, moved: bool },
    Draw { id: String },
    Erase { ids: Ids, last: Pt, trail: Trail, moved: bool },
    Lasso { line: Vec<Pt>, base: Ids },
    /// A stroke that's to become a shape. The scene has what it looks like so far.
    Sketch { line: Vec<Pt>, from: Snapshot, shape: Option<String> },
    Laser,
    Pour { at: Pt },
    /// Dragging a side of a pie slice.
    Slice(Slicing),
    /// Dragging a side of an image that's cropped.
    Crop { from: Snapshot, handle: Handle, offset: Pt },
    /// Dragging the picture below what's shown of it.
    SlideImage { from: Snapshot, start: Pt },
}

pub struct TextEditing {
    pub id: String,
    pub text: String,
    /// Where to put the cursor to begin with.
    caret: Option<Caret>,
    rect: Rect,
    /// What egui can't tell about a text that's read from right to left.
    hand: Hand,
}

#[derive(Default)]
struct Hand {
    /// The part that was clicked, which stays selected while the mouse moves on.
    held: Option<(usize, usize)>,
    /// When and where it was pressed last, and how many times in a row.
    press: Option<(f64, Pos2)>,
    clicks: usize,
    /// How far to the right the cursor stays when it goes up and down.
    column: Option<f64>,
    /// Where the cursor and the other end of the selection were, and since when.
    seen: (usize, usize),
    since: f64,
}

#[derive(Clone, Copy)]
enum Caret {
    All,
    End,
    At(Pos2),
    Word(Pos2),
}

/// What the text tool writes in at a point.
enum TextTarget {
    /// The loose end of an arrow; whether it's its start.
    End(String, bool),
    /// A text, or a shape for a label.
    Element(String),
}

/// A line whose points are edited, and which of them are selected.
pub struct LineEditing {
    pub id: String,
    pub points: Vec<usize>,
}

struct Cached {
    element: Arc<Element>,
    drawing: Rc<Drawing>,
    ink: Bounds,
    dark: bool,
    canvas: String,
    hole: Option<Bounds>,
    scale: f64,
    region: PixelRect,
    texture: Picture,
    frame: u64,
}

pub struct Canvas {
    /// The scene point at the top left of the canvas.
    scroll: Pt,
    pub zoom: f64,
    pub rect: Rect,
    /// How far the toolbar reaches into it.
    pub left: f32,
    /// And the menu and the tabs.
    pub top: f32,
    /// How high the toolbar is if it lies over the canvas, with the space above it.
    pub bar: f32,
    /// And the panel at the other side.
    pub right: f32,
    pub gesture: Gesture,
    /// What was selected when it began.
    before: crate::editor::Ids,
    pub editing: Option<TextEditing>,
    pub line: Option<LineEditing>,
    /// Shapes that are added by keyboard.
    /// The image that's cropped.
    pub cropping: Option<String>,
    pub flow: Option<Flow>,
    pub images: Images,
    cache: HashMap<String, Cached>,
    sheets: Sheets,
    /// From how many on small shapes share textures.
    pub alone: usize,
    pub pointer: Option<Pos2>,
    /// Whether the mouse is over the canvas and not over a panel.
    hovered: bool,
    /// When and where the mouse was pressed, to tell double clicks.
    clicked: Option<(f64, Pos2)>,
    twice: bool,
    /// Whether the first click was on the end of an arrow. The one that finishes an arrow isn't.
    on_end: bool,
    /// The element whose link the mouse was pressed on.
    on_link: Option<String>,
    /// The one it's on, and since when.
    pub link_since: Option<(String, f64)>,
    /// The keys like Alt that were held last.
    pub held: egui::Modifiers,
    /// How the arrow at hand attaches, given the keys held.
    attach: Option<Attach>,
    /// What the gesture lines things up with, once that's needed.
    around: Option<Around>,
    /// How far what's drawn starts from the mouse to be in line with something.
    pull: Pt,
    /// And how much further its other end is.
    tug: Pt,
    guides: Vec<Guide>,
    /// Whether Ctrl is held, which lets go of the grid.
    free: bool,
    /// What the laser pointer leaves for a moment.
    beams: Vec<Trail>,
    /// The time of this frame, in seconds.
    pub time: f64,
    force: Option<f64>,
    /// Bounds to show once the size of the canvas is known.
    pending_fit: bool,
    frame: u64,
    /// How many elements had to be rasterised, for tests.
    pub rasterized: u64,
}

impl Default for Canvas {
    fn default() -> Self {
        Canvas {
            scroll: [0.0, 0.0],
            zoom: 1.0,
            rect: Rect::from_min_size(Pos2::ZERO, vec2(1280.0, 800.0)),
            left: 0.0,
            top: 0.0,
            bar: 0.0,
            right: 0.0,
            gesture: Gesture::None,
            before: Default::default(),
            editing: None,
            line: None,
            cropping: None,
            flow: None,
            images: Images::default(),
            cache: HashMap::new(),
            sheets: Sheets::default(),
            alone: 256,
            pointer: None,
            hovered: false,
            clicked: None,
            twice: false,
            on_end: false,
            on_link: None,
            link_since: None,
            held: egui::Modifiers::NONE,
            attach: None,
            around: None,
            pull: [0.0, 0.0],
            tug: [0.0, 0.0],
            guides: vec![],
            free: false,
            beams: vec![],
            time: 0.0,
            force: None,
            pending_fit: false,
            frame: 0,
            rasterized: 0,
        }
    }
}

impl Canvas {
    pub fn reset(&mut self) {
        *self = Canvas { pending_fit: true, ..self.successor() };
    }

    /// One in the same place, with nothing on it.
    fn successor(&self) -> Self {
        Canvas { rect: self.rect, left: self.left, top: self.top, bar: self.bar, right: self.right, pointer: self.pointer, time: self.time, ..Default::default() }
    }

    /// Has everything be drawn again.
    pub fn forget_shapes(&mut self) {
        self.cache.clear();
    }

    /// Comes in the place of another drawing's canvas.
    pub fn take_over(&mut self, other: &mut Canvas) {
        (self.rect, self.left, self.top, self.right) = (other.rect, other.left, other.top, other.right);
        (self.bar, self.pointer, self.time) = (other.bar, other.pointer, other.time);
        // they'd take up memory for nothing
        other.cache.clear();
        other.images.drop_unused();
        other.beams.clear();
        other.line = None;
    }

    // ------------------------------------------------------------------ view

    pub fn to_scene(&self, p: Pos2) -> Pt {
        let d = p - self.rect.min;
        [self.scroll[0] + d.x as f64 / self.zoom, self.scroll[1] + d.y as f64 / self.zoom]
    }
    pub fn to_screen(&self, p: Pt) -> Pos2 {
        self.rect.min
            + vec2(
                ((p[0] - self.scroll[0]) * self.zoom) as f32,
                ((p[1] - self.scroll[1]) * self.zoom) as f32,
            )
    }
    fn rect_to_screen(&self, b: Bounds) -> Rect {
        Rect::from_min_max(self.to_screen([b.x1, b.y1]), self.to_screen([b.x2, b.y2]))
    }
    /// Where the mouse is, if it's over the canvas.
    pub fn pointer_over(&self) -> Option<Pos2> {
        self.pointer.filter(|_| self.hovered)
    }
    /// The part of the drawing that isn't below a panel.
    pub fn seen(&self) -> Bounds {
        let r = self.free_rect();
        Bounds::from_corners(self.to_scene(r.min), self.to_scene(r.max))
    }
    pub fn free_rect(&self) -> Rect {
        Rect::from_min_max(self.rect.min + vec2(self.left, self.top + self.bar), self.rect.max - vec2(self.right, 0.0))
    }
    pub fn move_by(&mut self, d: Pt) {
        self.scroll = add(self.scroll, d);
    }
    /// Zooms around the middle of that.
    pub fn zoom_seen(&mut self, by: f64) {
        self.zoom_at(self.zoom * by, self.free_rect().center());
    }
    pub fn view_bounds(&self) -> Bounds {
        Bounds::from_corners(self.to_scene(self.rect.min), self.to_scene(self.rect.max))
    }
    /// Whether all of it can be seen, with nothing of the toolbar, the tabs and so on over it.
    pub fn shows(&self, b: &Bounds) -> bool {
        let free = Rect::from_min_max(self.rect.min + vec2(self.left, crate::ui::TOP + self.bar), self.rect.max - vec2(self.right, 68.0));
        Bounds::from_corners(self.to_scene(free.min), self.to_scene(free.max)).contains_bounds(b)
    }
    /// Moves to something if not all of it can be seen.
    pub fn reveal(&mut self, b: Bounds) {
        if !self.shows(&b) {
            let c = self.free_rect().center() - self.rect.min;
            self.scroll = sub(b.center(), [c.x as f64 / self.zoom, c.y as f64 / self.zoom]);
        }
    }
    pub fn view_center(&self) -> Pt {
        self.view_bounds().center()
    }
    /// Where to paste: at the mouse if it's over the canvas.
    pub fn paste_position(&self) -> Pt {
        match self.pointer.filter(|p| self.rect.contains(*p)) {
            Some(p) => self.to_scene(p),
            None => self.view_center(),
        }
    }
    fn zoom_at(&mut self, zoom: f64, at: Pos2) {
        let p = self.to_scene(at);
        self.zoom = zoom.clamp(MIN_ZOOM, MAX_ZOOM);
        let d = at - self.rect.min;
        self.scroll = [p[0] - d.x as f64 / self.zoom, p[1] - d.y as f64 / self.zoom];
    }
    pub fn zoom_to(&mut self, zoom: f64) {
        self.zoom_at(zoom, self.rect.center());
    }
    pub fn zoom_step(&mut self, dir: i32) {
        // to the next multiple of 10%
        let z = (self.zoom * 10.0).round() / 10.0 + 0.1 * dir as f64;
        self.zoom_to(z);
    }
    pub fn fit(&mut self, b: Bounds) {
        // next to the toolbar, below the tabs and the hint, and above what's at the bottom
        let (left, top) = (self.left as f64 + 24.0, (crate::ui::TOP + self.bar) as f64 + 40.0);
        let (w, h) = (self.rect.width() as f64 - left - self.right as f64 - 24.0, self.rect.height() as f64 - top - 68.0);
        let zoom = (w / b.width().max(1.0)).min(h / b.height().max(1.0));
        self.zoom = zoom.clamp(MIN_ZOOM, 1.0);
        let c = b.center();
        self.scroll = [c[0] - (left + w / 2.0) / self.zoom, c[1] - (top + h / 2.0) / self.zoom];
    }

    /// What part of the drawing is shown, to go back to it.
    pub fn view(&self) -> (Pt, f64) {
        (self.scroll, self.zoom)
    }
    pub fn set_view(&mut self, (scroll, zoom): (Pt, f64)) {
        (self.scroll, self.zoom) = (scroll, zoom);
    }
    /// Shows this as large as it can be, in the middle of the window.
    fn fill_with(&mut self, b: Bounds) {
        let (w, h) = (self.rect.width() as f64, self.rect.height() as f64);
        self.zoom = (w / b.width().max(1.0)).min(h / b.height().max(1.0));
        let c = b.center();
        self.scroll = [c[0] - w / 2.0 / self.zoom, c[1] - h / 2.0 / self.zoom];
    }
    pub fn clear_beams(&mut self) {
        self.beams.clear();
        self.gesture = Gesture::None;
    }

    // -------------------------------------------------------------- gestures

    pub fn busy(&self) -> bool {
        self.editing.is_some() || self.flow.is_some() || !matches!(self.gesture, Gesture::None | Gesture::Pan { .. })
    }

    /// Abandons what's going on. Returns whether there was anything.
    pub fn cancel(&mut self, ed: &mut Editor) -> bool {
        if self.editing.is_some() {
            self.finish_text(ed);
            return true;
        }
        if let Some(f) = self.flow.take() {
            ed.scene.elements = f.from;
            return true;
        }
        match std::mem::replace(&mut self.gesture, Gesture::None) {
            Gesture::None => return false,
            Gesture::Pan { .. }
            | Gesture::Marquee { .. }
            | Gesture::Erase { .. }
            | Gesture::Middle { .. }
            | Gesture::TextBox { .. }
            | Gesture::TextSide { .. } => {}
            g @ Gesture::Points { .. } => {
                self.gesture = g;
                self.finish(ed);
            }
            _ => {
                ed.revert();
                // not what was selected last, if nothing was
                ed.selected = std::mem::take(&mut self.before);
                ed.selected.retain(|id| ed.scene.elements.iter().any(|e| e.id == *id));
            }
        }
        true
    }

    /// Completes text editing and lines in progress.
    pub fn finish(&mut self, ed: &mut Editor) {
        self.finish_text(ed);
        if let Some(f) = self.flow.take() {
            ed.selected = f.new.into_iter().take(1).collect();
        }
        if let Gesture::Points { id, points, from } = std::mem::replace(&mut self.gesture, Gesture::None) {
            ed.scene.elements = from;
            if points.len() < 2 {
                ed.delete(&Ids::from([id]));
            } else {
                self.place_points(ed, &id, &points, self.attach);
                ed.place_in_frame(&id, points[0]);
                ed.selected = Ids::from([id]);
            }
        }
    }

    fn finish_text(&mut self, ed: &mut Editor) {
        let Some(t) = self.editing.take() else { return };
        if let Some(f) = ed.get(&t.id).filter(|e| e.kind == Kind::Frame) {
            // it's called what it was before, or nothing in particular
            let name = Some(t.text.trim().to_string()).filter(|n| !n.is_empty());
            if f.name.is_some() && f.name != name {
                ed.edit(&t.id, |e| e.name = name);
            }
            return;
        }
        if t.text.trim().is_empty() {
            let container = ed.get(&t.id).and_then(|e| e.container_id.clone());
            ed.delete(&Ids::from([t.id]));
            ed.refresh(&container.iter().cloned().collect());
            ed.selected = container.into_iter().collect();
        } else {
            if ed.get(&t.id).is_some_and(|e| e.source_text() != t.text) {
                ed.type_text(&t.id, &t.text);
            }
            let shown = ed.get(&t.id).and_then(|e| e.container_id.clone()).unwrap_or(t.id);
            ed.selected = Ids::from([shown]);
        }
    }

    pub fn edit_text(&mut self, ed: &mut Editor, id: &str) {
        self.edit_text_at(ed, id, Caret::End);
    }

    /// Edits what a frame is called.
    fn edit_name(&mut self, ed: &mut Editor, id: &str) {
        if let Some(e) = ed.get(id) {
            self.editing =
                Some(TextEditing { id: id.into(), text: e.title().into(), caret: Some(Caret::All), rect: Rect::NOTHING, hand: Hand::default() });
            ed.selected = Ids::from([id.into()]);
        }
    }

    fn edit_text_at(&mut self, ed: &mut Editor, id: &str, caret: Caret) {
        // a new text gets the direction that was chosen last, whatever is typed
        if ed.style.rtl && ed.get(id).is_some_and(|e| e.source_text().is_empty() && e.direction().is_none()) {
            ed.edit(id, |e| e.set_direction(true));
        }
        if let Some(e) = ed.get(id) {
            self.editing =
                Some(TextEditing { id: id.into(), text: e.source_text().into(), caret: Some(caret), rect: Rect::NOTHING, hand: Hand::default() });
            ed.selected.clear();
        }
    }

    /// Edits a text or label, all of it selected and ready to be replaced.
    pub fn retype(&mut self, ed: &mut Editor, id: &str) {
        self.edit_text_of(ed, id);
        self.editing.iter_mut().for_each(|t| t.caret = Some(Caret::All));
    }

    /// Edits a text, or the label of a shape.
    pub fn edit_text_of(&mut self, ed: &mut Editor, id: &str) {
        match ed.get(id).map(|e| e.is_text()) {
            Some(true) => self.edit_text(ed, id),
            Some(false) => {
                if let Some(label) = ed.ensure_label(id) {
                    self.edit_text(ed, &label);
                }
            }
            None => {}
        }
    }

    /// Distances in pixels, in the scene.
    fn px(&self, v: f64) -> f64 {
        v / self.zoom
    }

    /// How near to a shape an arrow's end attaches to it, in the scene.
    fn bind_reach(&self) -> f64 {
        (10.0 / self.zoom.min(1.0)).clamp(15.0, 30.0)
    }

    fn place_points(&mut self, ed: &mut Editor, id: &str, pts: &[Pt], attach: Option<Attach>) {
        ed.edit(id, |e| set_global_points(e, pts));
        if ed.get(id).is_some_and(|e| e.kind == Kind::Arrow) {
            let n = pts.len();
            // an angle is about the other end
            ed.move_point(id, 0, pts[0], attach.map(|a| Attach { mouse: None, ..a }));
            let last = ed.get(id).map_or(n, |e| e.points.len()) - 1;
            ed.move_point(id, last, pts[n - 1], attach);
        }
    }
}

/// The cursor to move something along a direction.
fn along(angle: f64) -> CursorIcon {
    match (angle / (PI / 4.0)).round().rem_euclid(4.0) as i32 {
        0 => CursorIcon::ResizeHorizontal,
        1 => CursorIcon::ResizeNwSe,
        2 => CursorIcon::ResizeVertical,
        _ => CursorIcon::ResizeNeSw,
    }
}

fn across(angle: f64) -> CursorIcon {
    along(angle + PI / 2.0)
}

/// `p`, or the closest point to it at a multiple of 15 degrees around `o`.
fn snap_angle(o: Pt, p: Pt, on: bool) -> Pt {
    if !on || o == p {
        return p;
    }
    let step = PI / 12.0;
    let a = ((p[1] - o[1]).atan2(p[0] - o[0]) / step).round() * step;
    let l = (p[0] - o[0]) * a.cos() + (p[1] - o[1]) * a.sin();
    [o[0] + l * a.cos(), o[1] + l * a.sin()]
}

/// What's under the mouse with the selection tool.
enum Target {
    Point(String, usize),
    Middle(String, usize),
    Rotate,
    /// A side of a pie slice: whether it's the one it ends at.
    Slice(Arc<Element>, bool),
    Handle(Handle),
    Element(String),
    /// Inside of the selection's box, but not on an element.
    Selection,
    Nothing,
}

impl App {
    fn snap(&self, p: Pt) -> Pt {
        if self.prefs.grid && !self.canvas.free { p.map(|v| (v / GRID).round() * GRID) } else { p }
    }

    /// Whether things line up with others. Ctrl turns it around while it's held.
    fn snaps(&self, m: egui::Modifiers) -> bool {
        self.prefs.snap != m.command && !self.prefs.grid
    }

    /// Finds out what's around `ids` once for each gesture: they were like that in `from`.
    fn look_around(&mut self, from: &Snapshot, ids: &Ids) -> &Around {
        let view = self.canvas.view_bounds();
        self.canvas.around.get_or_insert_with(|| Around::new(from, ids, view))
    }

    /// Where a corner or side at `p` goes to be in line with something.
    fn snap_side(&mut self, from: &Snapshot, ids: &Ids, h: Handle, p: Pt) -> Pt {
        let (dx, dy) = h.dir();
        let Some((b, _)) = self.ed.transform_box(from, ids).filter(|b| b.1.abs() <= 0.01) else { return p };
        let points = match (dx, dy) {
            (0, _) => vec![[b.x1, p[1]], [b.x2, p[1]]],
            (_, 0) => vec![[p[0], b.y1], [p[0], b.y2]],
            _ => vec![p],
        };
        let reach = self.canvas.px(snapping::REACH);
        add(p, self.look_around(from, ids).offset(&points, reach))
    }

    /// Shows what the box around `ids` is in line with now.
    fn show_guides(&mut self, ids: &Ids) {
        let b = self.ed.transform_box(&self.ed.scene.elements, ids);
        let guides = self.canvas.around.as_ref().zip(b).map(|(a, (b, _))| a.in_line(b));
        self.canvas.guides = guides.unwrap_or_default();
    }

    /// What the mouse is in line with before something's drawn, and how far off it is.
    fn pointer_guides(&self, p: Pt, m: egui::Modifiers) -> (Pt, Vec<Guide>) {
        use Tool::*;
        if !self.snaps(m) || !matches!(self.tool, Rectangle | Diamond | Ellipse | Frame | Text) {
            return ([0.0, 0.0], vec![]);
        }
        snapping::at_pointer(&self.ed.scene.elements, self.canvas.view_bounds(), p, self.canvas.px(snapping::REACH))
    }

    /// Whether arrows attach to shapes. Ctrl turns it around while it's held.
    fn binds(&self, m: egui::Modifiers) -> bool {
        self.prefs.no_binding == m.command
    }

    /// Lets the drawing only be looked at, or be changed again.
    pub fn toggle_view(&mut self) {
        if !self.view {
            self.canvas.finish(&mut self.ed);
            self.canvas.cancel(&mut self.ed);
            self.ed.commit();
            self.canvas.line = None;
            self.tool = Tool::Select;
        }
        self.ed.selected.clear();
        self.view = !self.view;
    }

    /// How arrows attach with these keys held: not at all, or to the middles of sides
    /// as well when nothing else decides where the end goes.
    fn attach(&self, m: egui::Modifiers, mouse: Pt) -> Option<Attach> {
        let midpoints = !self.prefs.grid && !self.prefs.no_midpoints;
        let mouse = m.shift.then_some(mouse);
        let aim = if m.alt { Aim::Exact } else { Aim::Along };
        self.binds(m).then(|| Attach { reach: self.canvas.bind_reach(), midpoints, aim, mouse })
    }

    /// The selection's box in the scene with its handles' margin, and its rotation.
    fn selection_box(&self) -> Option<(Bounds, f64)> {
        let (b, a) = self.ed.transform_box(&self.ed.scene.elements, &self.ed.selected)?;
        // a line's box isn't to be in the way of its points
        let margin = match () {
            _ if self.cropping().is_some() => 0.0,
            _ if self.single_line().is_some() => 12.0,
            _ => 6.0,
        };
        Some((b.expand(self.canvas.px(margin)), a))
    }

    fn single_line(&self) -> Option<Arc<Element>> {
        let id = self.ed.selected.iter().next().filter(|_| self.ed.selected.len() == 1)?;
        self.ed.get(id).filter(|e| e.is_linear()).cloned()
    }

    fn box_handles(&self) -> Vec<(Handle, Pt)> {
        if self.view {
            return vec![];
        }
        let Some((b, a)) = self.selection_box() else { return vec![] };
        if self.single_line().is_some_and(|e| e.points.len() < 3 || e.is_elbow()) {
            return vec![];
        }
        let corners = Handle::ALL.into_iter().filter(|h| h.is_corner());
        corners.map(|h| (h, rotate(h.at(b), b.center(), a))).collect()
    }

    /// The side of the selection's box at a point just outside of it.
    fn side(&self, p: Pt) -> Option<Handle> {
        if self.box_handles().is_empty() {
            return None;
        }
        let (b, a) = self.ed.transform_box(&self.ed.scene.elements, &self.ed.selected)?;
        let q = rotate(p, b.center(), -a);
        // on the edge itself while it's cropped
        let b = b.expand(if self.cropping().is_some() { 0.0 } else { self.canvas.px(8.0) });
        let [nw, ne, se, sw] = b.corners();
        [(nw, ne), (ne, se), (se, sw), (sw, nw)]
            .into_iter()
            .find(|(s, e)| {
                let near = closest_on_segment(q, *s, *e);
                // beside it, not past its ends
                dist(near, q) < self.canvas.px(8.0) && (near[0] == q[0] || near[1] == q[1])
            })
            .and_then(|(s, e)| {
                let at = lerp(s, e, 0.5);
                Handle::ALL.into_iter().filter(|h| !h.is_corner()).find(|h| dist(h.at(b), at) < 1e-6)
            })
    }

    /// Whether the points of the selected line are edited.
    pub fn line_editing(&self) -> Option<&LineEditing> {
        let line = self.single_line()?;
        self.canvas.line.as_ref().filter(|l| l.id == line.id)
    }

    /// Whether the selection is a line or an arrow with points to edit.
    pub fn can_edit_line(&self) -> bool {
        self.single().is_some_and(|e| e.is_linear() && !e.is_elbow())
    }

    pub fn toggle_line_editing(&mut self) {
        if self.line_editing().is_some() {
            self.canvas.line = None;
        } else if let Some(e) = self.single().filter(|_| self.can_edit_line() && !self.canvas.busy()) {
            self.edit_line(&e.id);
        }
    }

    pub fn edit_line(&mut self, id: &str) {
        self.canvas.line = Some(LineEditing { id: id.into(), points: vec![] });
    }

    /// Deletes the selected points of the line that's edited. Returns whether one is.
    pub fn delete_points(&mut self) -> bool {
        let Some((id, mut gone)) = self.line_editing().map(|l| (l.id.clone(), l.points.clone())) else { return false };
        let mut pts = self.ed.get(&id).map(|e| global_points(e)).unwrap_or_default();
        let n = pts.len();
        let closed = self.ed.get(&id).is_some_and(|e| is_closed(e));
        if closed && (gone.contains(&0) || gone.contains(&(n - 1))) {
            gone.extend([0, n - 1]);
        }
        if gone.is_empty() {
            return true;
        }
        let mut i = 0;
        pts.retain(|_| {
            i += 1;
            !gone.contains(&(i - 1))
        });
        if closed && gone.contains(&0) {
            pts.extend(pts.first().copied());
        }
        if pts.len() < 2 {
            self.ed.delete(&Ids::from([id]));
        } else {
            self.ed.edit(&id, |e| set_global_points(e, &pts));
            self.ed.refresh(&[id.clone()].into());
            self.edit_line(&id);
        }
        true
    }

    fn rotation_handle(&self) -> Option<Pt> {
        let (b, a) = self.selection_box()?;
        if self.box_handles().is_empty() || self.ed.selection().iter().any(|e| e.kind == Kind::Frame) {
            return None;
        }
        Some(rotate([b.center()[0], b.y1 - self.canvas.px(16.0)], b.center(), a))
    }

    fn target(&self, p: Pt) -> Target {
        let near = |q: Pt, d: f64| dist(p, q) <= self.canvas.px(d);
        if let Some(e) = self.single_line() {
            let pts = global_points(&e);
            let ends_only = e.is_elbow();
            // the last ones are drawn on top
            for (i, q) in pts.iter().enumerate().rev() {
                if near(*q, POINT + 1.0) && (!ends_only || i == 0 || i == pts.len() - 1) {
                    return Target::Point(e.id.clone(), i);
                }
            }
            if let Some((i, _)) = self.middles(&e, &pts).into_iter().find(|(_, q)| near(*q, POINT + 1.0)) {
                return Target::Middle(e.id.clone(), i + 1);
            }
        }
        if self.line_editing().is_some() {
            return Target::Nothing;
        }
        if self.cropping().is_none() && self.rotation_handle().is_some_and(|q| near(q, 6.0)) {
            return Target::Rotate;
        }
        // corners first, they're smaller targets
        for (h, q) in self.box_handles() {
            if near(q, 7.0) {
                return Target::Handle(h);
            }
        }
        if let Some(h) = self.side(p) {
            return Target::Handle(h);
        }
        if self.cropping().is_some_and(|e| encloses(&e, p)) {
            return Target::Selection;
        }
        if let Some((e, end)) = self.slice_side(p) {
            return Target::Slice(e, end);
        }
        if let Some(id) = self.ed.hit(p, self.canvas.px(6.0)) {
            return Target::Element(id);
        }
        if let Some((b, a)) = self.selection_box()
            && b.contains(rotate(p, b.center(), -a))
            && self.single_line().is_none()
        {
            return Target::Selection;
        }
        Target::Nothing
    }

    /// Whether the mouse is on an end of the selected arrow.
    pub fn on_arrow_end(&self) -> bool {
        let Some(p) = self.canvas.pointer.filter(|_| self.canvas.hovered && !self.canvas.busy()) else { return false };
        let Some(e) = self.single_line().filter(|e| e.kind == Kind::Arrow && self.line_editing().is_none()) else { return false };
        matches!(self.target(self.canvas.to_scene(p)), Target::Point(_, i) if i == 0 || i == e.points.len() - 1)
    }

    /// The middles of a line's segments, to add a point at. Only while its points are
    /// edited, or for one that's straight.
    pub fn middles(&self, e: &Element, pts: &[Pt]) -> Vec<(usize, Pt)> {
        if e.is_elbow() || (self.line_editing().is_none() && pts.len() != 2) {
            return vec![];
        }
        let long = pts.windows(2).enumerate().filter(|(_, w)| dist(w[0], w[1]) >= self.canvas.px(POINT * 4.0));
        long.map(|(i, _)| (i, self.middle(e, i, pts))).collect()
    }

    /// Where the handle to add a point between two others is.
    fn middle(&self, e: &Element, i: usize, pts: &[Pt]) -> Pt {
        let straight = lerp(pts[i], pts[i + 1], 0.5);
        if e.roundness.is_none() || pts.len() < 3 {
            return straight;
        }
        // on the curve: sampled evenly in 12 steps per segment
        let line = shape::centerline(e);
        let c = shape::center(e);
        line.get(i * 12 + 6).map_or(straight, |p| rotate(add(*p, [e.x, e.y]), c, e.angle))
    }

    /// Where a text begins that's dragged out with the text tool, and how wide it is.
    /// Nothing while it could still be a click.
    fn dragged_box(&self, start: Pt, end: Pt) -> Option<(Pt, f64)> {
        let a = add(self.snap(start), self.canvas.pull);
        let b = add(add(self.snap(end), self.canvas.pull), self.canvas.tug);
        let width = (b[0] - a[0]).abs();
        (width > self.canvas.px(36.0)).then(|| ([a[0].min(b[0]), a[1]], width.max(self.ed.style.font_size)))
    }

    /// The same with the height of a line.
    fn dragged_text(&self, start: Pt, end: Pt) -> Option<Bounds> {
        let h = self.ed.style.font_size * text::default_line_height(self.ed.style.font);
        self.dragged_box(start, end).map(|(at, width)| Bounds::from_corners(at, add(at, [width, h])))
    }

    /// The handle beside a text of a set width, that makes it as wide as what's in it
    /// again: the text and the ends of the line that's drawn for it.
    fn width_handle(&self) -> Option<(String, Pt, Pt)> {
        let id = match &self.canvas.editing {
            Some(t) => &t.id,
            None => self.ed.selected.iter().next().filter(|_| self.ed.selected.len() == 1)?,
        };
        let e = self.ed.get(id).filter(|e| e.is_text() && e.auto_resize == Some(false) && e.container_id.is_none())?;
        // not beside texts that are hardly higher than it
        if 16.0 > (e.height * self.canvas.zoom + TEXT_BOX * 2.0) * 0.8 {
            return None;
        }
        let (c, a) = (shape::center(e), if self.canvas.editing.is_some() { 0.0 } else { e.angle });
        let x = e.x + e.width + self.canvas.px(TEXT_BOX + 12.0);
        let end = |d: f64| rotate([x, c[1] + self.canvas.px(d)], c, a);
        Some((id.clone(), end(-8.0), end(8.0)))
    }

    fn on_width_handle(&self, p: Pt) -> Option<String> {
        let (id, a, b) = self.width_handle()?;
        (dist(closest_on_segment(p, a, b), p) <= self.canvas.px(5.0)).then_some(id)
    }

    /// The side of the text that's written in, at a point just outside of it.
    fn text_side(&self, pos: Pos2) -> Option<Handle> {
        let t = self.canvas.editing.as_ref()?;
        self.ed.get(&t.id).filter(|e| e.is_text() && e.container_id.is_none() && e.angle == 0.0)?;
        let r = t.rect.shrink(TEXT_BOX as f32);
        if !t.rect.y_range().contains(pos.y) {
            return None;
        }
        let far = TEXT_BOX as f32 * 2.0;
        if (r.right()..=r.right() + far).contains(&pos.x) {
            Some(Handle::E)
        } else if (r.left() - far..=r.left()).contains(&pos.x) {
            Some(Handle::W)
        } else {
            None
        }
    }

    /// Whether the mouse is in the text that's written in, and not on its sides.
    fn in_text(&self, pos: Pos2) -> bool {
        self.canvas.editing.as_ref().is_some_and(|t| t.rect.contains(pos)) && self.text_side(pos).is_none()
    }

    /// Ends typing by a click beside the text.
    fn end_text(&mut self) {
        self.canvas.finish_text(&mut self.ed);
        self.ed.commit();
        self.ed.selected.clear();
        if self.tool == Tool::Text {
            self.tool_done();
        }
    }

    fn press(&mut self, pos: Pos2, m: egui::Modifiers) {
        if self.view && self.tool != Tool::Laser {
            self.ed.selected.clear();
            self.canvas.gesture = Gesture::Pan { last: pos };
            return;
        }
        self.end_flowchart();
        self.switcher = None;
        self.canvas.free = m.command;
        self.canvas.before = self.ed.selected.clone();
        let p = self.canvas.to_scene(pos);
        if matches!(self.canvas.gesture, Gesture::None)
            && let Some(id) = self.on_width_handle(p)
        {
            self.ed.auto_size(&id);
            self.ed.commit();
            // another click isn't a double click on what's below
            self.canvas.clicked = None;
            return;
        }
        if let Some(handle) = self.text_side(pos) {
            let e = self.canvas.editing.as_ref().and_then(|t| self.ed.get(&t.id));
            let x = e.map_or(p[0], |e| if handle == Handle::E { e.x + e.width } else { e.x });
            let from = self.ed.scene.elements.clone();
            (self.canvas.around, self.canvas.guides) = (None, vec![]);
            self.canvas.gesture = Gesture::TextSide { from, handle, offset: [x - p[0], 0.0], moved: false };
            return;
        }
        if self.canvas.editing.is_some() {
            let writing = self.tool == Tool::Text;
            self.end_text();
            if writing {
                return;
            }
        }
        if let Gesture::Points { id, mut points, from } =
            std::mem::replace(&mut self.canvas.gesture, Gesture::None)
        {
            let near = self.canvas.px(8.0);
            let is_line = self.ed.get(&id).is_some_and(|e| e.kind == Kind::Line);
            let closes = is_line && points.len() > 2 && dist(p, points[0]) < near;
            if closes {
                points.push(points[0]);
            }
            let done = closes || points.len() > 1 && dist(p, points[points.len() - 1]) < near;
            self.canvas.gesture = Gesture::Points { id, points, from };
            if done {
                self.finish_points();
            }
            // otherwise there's a new point where the mouse is let go
            return;
        }
        self.canvas.attach = self.attach(m, p);
        (self.canvas.pull, self.canvas.guides) = self.pointer_guides(p, m);
        self.canvas.tug = [0.0, 0.0];
        self.canvas.around = None;
        match self.tool {
            Tool::Hand => self.canvas.gesture = Gesture::Pan { last: pos },
            Tool::Select => self.press_select(p, m),
            Tool::Eraser => {
                self.canvas.gesture = Gesture::Erase {
                    ids: self.erased(None, p),
                    last: p,
                    trail: Trail::new(p, self.canvas.time),
                    moved: false,
                };
            }
            Tool::Lasso => match self.target(p) {
                Target::Element(id) if self.ed.selected.contains(&id) => self.press_select(p, m),
                Target::Element(_) | Target::Nothing => {
                    let base = if m.shift { self.ed.selected.clone() } else { Ids::new() };
                    self.ed.stay_in_group(None);
                    self.ed.selected = base.clone();
                    self.canvas.gesture = Gesture::Lasso { line: vec![p], base };
                }
                _ => self.press_select(p, m),
            },
            Tool::Laser => {
                self.canvas.beams.push(Trail::new(p, self.canvas.time));
                self.canvas.gesture = Gesture::Laser;
            }
            Tool::Sketch => {
                self.ed.selected.clear();
                let from = self.ed.scene.elements.clone();
                self.canvas.gesture = Gesture::Sketch { line: vec![p], from, shape: None };
            }
            Tool::Fill => self.canvas.gesture = Gesture::Pour { at: p },
            Tool::Text => self.canvas.gesture = Gesture::TextBox { start: p, end: p },
            Tool::Image => {}
            tool => {
                let kind = tool.kind().expect("the remaining tools draw");
                let at = if kind == Kind::Freedraw { p } else { add(self.snap(p), self.canvas.pull) };
                let mut e = self.ed.new_element(kind.clone(), at);
                if e.is_linear() {
                    e.points.push([0.0, 0.0]);
                }
                if kind == Kind::Freedraw && self.canvas.force.is_some() && self.ed.style.pressure {
                    e.simulate_pressure = Some(false);
                    e.pressures = self.canvas.force.into_iter().collect();
                }
                self.ed.selected.clear();
                let id = self.ed.add(e);
                self.canvas.gesture = if kind == Kind::Freedraw {
                    Gesture::Draw { id }
                } else {
                    Gesture::Create { id, start: at, from: self.ed.scene.elements.clone() }
                };
            }
        }
    }

    fn press_select(&mut self, p: Pt, m: egui::Modifiers) {
        let from = self.ed.scene.elements.clone();
        let target = self.target(p);
        if self.line_editing().is_some() {
            let line = self.canvas.line.as_mut().expect("checked above");
            match &target {
                Target::Point(_, i) if m.shift => {
                    if !line.points.contains(i) {
                        line.points.push(*i);
                    }
                }
                Target::Point(_, i) => line.points = vec![*i],
                Target::Middle(..) => line.points.clear(),
                _ if m.alt => {
                    // one more point at the end
                    let id = line.id.clone();
                    let n = self.ed.get(&id).map_or(0, |e| e.points.len());
                    self.ed.insert_point(&id, n, self.snap(p));
                    self.edit_line(&id);
                    return;
                }
                _ => {
                    self.canvas.line = None;
                    return;
                }
            }
        }
        if self.cropping().is_some() {
            match target {
                Target::Handle(handle) => {
                    let (b, a) = self.ed.transform_box(&from, &self.ed.selected).expect("has handles");
                    let at = rotate(handle.at(b), b.center(), a);
                    self.canvas.gesture = Gesture::Crop { from, handle, offset: sub(at, p) };
                    return;
                }
                Target::Selection => {
                    self.canvas.gesture = Gesture::SlideImage { from, start: p };
                    return;
                }
                _ => self.canvas.cropping = None,
            }
        }
        self.canvas.gesture = match target {
            Target::Point(id, index) => {
                let at = self.ed.get(&id).map_or(p, |e| global_points(e)[index]);
                Gesture::Point { from, id, index, offset: sub(at, p) }
            }
            Target::Middle(id, index) => Gesture::Middle { id, index, start: p },
            Target::Rotate => {
                let (b, base) = self.selection_box().expect("has a handle");
                let center = b.center();
                let start = (p[1] - center[1]).atan2(p[0] - center[0]);
                Gesture::Rotate { from, center, start, base }
            }
            Target::Handle(handle) => {
                // the handle is off the element's edge by a margin, keep that distance
                let (b, a) = self.ed.transform_box(&from, &self.ed.selected).expect("has handles");
                let at = rotate(handle.at(b), b.center(), a);
                Gesture::Resize { from, handle, offset: sub(at, p) }
            }
            Target::Slice(e, end) => self.start_slicing(&e, end, p).map_or(Gesture::None, Gesture::Slice),
            Target::Element(id) => {
                if m.command {
                    self.canvas.gesture = self.press_deep(p, id, m.shift);
                    return;
                }
                self.ed.stay_in_group(Some(&id));
                let group = self.ed.group_of(&id);
                let was_selected = group.is_subset(&self.ed.selected);
                // what's below the selected one is up when the mouse is let go
                let cycles = m.alt && !m.shift && self.below(p).is_some();
                if !was_selected && !cycles {
                    if !m.shift {
                        self.ed.selected.clear();
                    }
                    self.ed.selected.extend(group);
                }
                self.start_move(p, Some(id), was_selected)
            }
            Target::Selection if m.command => {
                let base = if m.shift { self.ed.selected.clone() } else { Ids::new() };
                self.ed.selected = base.clone();
                Gesture::Marquee { start: p, end: p, base, deep: true }
            }
            Target::Selection => self.start_move(p, None, true),
            Target::Nothing => {
                self.ed.stay_in_group(None);
                let base = if m.shift { self.ed.selected.clone() } else { Ids::new() };
                self.ed.selected = base.clone();
                Gesture::Marquee { start: p, end: p, base, deep: false }
            }
        };
    }

    /// Selects one element, whatever group it's in. Dragging draws a box from there, rather than
    /// moving it.
    fn press_deep(&mut self, p: Pt, id: String, add: bool) -> Gesture {
        let base = if add { self.ed.selected.clone() } else { Ids::new() };
        self.ed.selected = base.clone();
        if !base.contains(&id) {
            self.ed.selected.insert(id);
        } else {
            self.ed.selected.remove(&id);
        }
        self.ed.open_innermost();
        Gesture::Marquee { start: p, end: p, base, deep: true }
    }

    fn start_move(&mut self, p: Pt, clicked: Option<String>, was_selected: bool) -> Gesture {
        let from = self.ed.scene.elements.clone();
        Gesture::Move { from, start: p, moved: false, copied: false, clicked, was_selected }
    }

    /// What's under the one element or group that's selected, at a point on it. Below
    /// the lowest is the topmost.
    fn below(&self, p: Pt) -> Option<Ids> {
        let mut units: Vec<Ids> = vec![];
        for id in self.ed.hit_all(p, self.canvas.px(6.0)) {
            let e = self.ed.get(&id)?;
            let unit = self.ed.group_of(e.container_id.as_ref().unwrap_or(&id));
            if !units.contains(&unit) {
                units.push(unit);
            }
        }
        let i = units.iter().position(|u| *u == self.ed.selected)?;
        Some(units[(i + 1) % units.len()].clone())
    }

    /// What the eraser takes away at a point, or on its way from another one: then with the
    /// rest of its group.
    fn erased(&self, from: Option<Pt>, p: Pt) -> Ids {
        let mut out = Ids::new();
        let (groups, px) = (from.is_some(), self.canvas.px(1.0));
        for id in from.map_or_else(|| self.ed.hit_all(p, 6.0 * px), |from| self.ed.touched(from, p, px)) {
            let id = self.ed.get(&id).and_then(|e| e.container_id.clone()).unwrap_or(id);
            let whole = if groups { self.ed.whole_group(&id) } else { Ids::from([id]) };
            out.extend(whole);
        }
        self.ed.with_dependents(&out)
    }

    /// What a click with the text tool writes in: a loose end of an arrow, an existing
    /// text, or a shape when it's near its middle. Otherwise it starts a text of its own.
    fn text_target(&self, p: Pt, m: egui::Modifiers) -> Option<TextTarget> {
        if let Some((id, start)) = self.ed.loose_end(p, self.canvas.px(11.0)).filter(|_| self.binds(m)) {
            return Some(TextTarget::End(id, start));
        }
        let top = self.ed.hit_all(p, self.canvas.px(2.0)).into_iter().next();
        if let Some(id) = top.filter(|id| self.ed.get(id).is_some_and(|e| e.is_text())) {
            return Some(TextTarget::Element(id));
        }
        let c = self.container_at(p).filter(|_| !m.command)?;
        (self.centred(&c, p) && c.bound_text_id().is_none()).then(|| TextTarget::Element(c.id.clone()))
    }

    fn write(&mut self, target: Option<TextTarget>, p: Pt) {
        match target {
            Some(TextTarget::End(arrow, start)) => {
                if let Some(id) = self.ed.text_at_end(&arrow, start) {
                    self.canvas.edit_text(&mut self.ed, &id);
                }
            }
            Some(TextTarget::Element(id)) => self.canvas.edit_text_of(&mut self.ed, &id),
            None => self.new_text(p, None),
        }
    }

    /// Starts a text at a point, or in a box of a given width.
    fn new_text(&mut self, p: Pt, width: Option<f64>) {
        let p = self.snap(p);
        let mut e = self.ed.new_element(Kind::Text, p);
        match width {
            Some(w) => {
                e.width = w;
                e.auto_resize = Some(false);
            }
            None => e.y -= if self.prefs.grid { 0.0 } else { e.height / 2.0 },
        }
        let id = self.ed.add(e);
        self.ed.place_in_frame(&id, p);
        self.canvas.edit_text(&mut self.ed, &id);
    }

    /// Whether a point is near the middle of a shape, or of an arrow.
    fn centred(&self, e: &Element, p: Pt) -> bool {
        let c = if e.kind == Kind::Arrow { label_place(e) } else { shape::center(e) };
        dist(c, p) < 30.0
    }

    /// The shape or arrow for labels at a point: the smallest one whose middle is near,
    /// or else the topmost.
    fn container_at(&self, p: Pt) -> Option<Arc<Element>> {
        let mut found = vec![];
        for e in self.ed.elements().iter().rev().filter(|e| e.kind != Kind::Frame) {
            let arrow = e.kind == Kind::Arrow;
            let hit = if arrow { self.ed.hits(e, p, self.canvas.px(6.0)) } else { shape::scene_bounds(e).contains(p) };
            if !hit || !self.ed.visible_in_frame(e, p) {
                continue;
            }
            if e.can_hold_text() && !e.locked {
                found.push(e.clone());
            }
            if arrow || !color::is_transparent(&e.background_color) {
                break;
            }
        }
        let area = |e: &Element| if e.kind == Kind::Arrow { 0.0 } else { e.width * e.height };
        let centred = found.iter().filter(|e| self.centred(e, p)).min_by(|a, b| area(a).total_cmp(&area(b)));
        centred.or(found.first()).cloned()
    }

    fn double_click(&mut self, pos: Pos2, m: egui::Modifiers) {
        if self.view {
            let ids = self.ed.hit_all(self.canvas.to_scene(pos), self.canvas.px(2.0));
            if let Some(e) = ids.first().and_then(|id| self.ed.get(id)).filter(|e| e.is_embed()).cloned() {
                self.open_embed(&e);
            }
            return;
        }
        if let Some(t) = &mut self.canvas.editing {
            // the first click began it
            t.caret = Some(Caret::Word(pos));
            return;
        }
        let sketching = self.tool == Tool::Sketch;
        if self.cropping().is_some() && !self.canvas.busy() {
            if let Target::Handle(h) = self.target(self.canvas.to_scene(pos)) {
                self.uncrop(h, m.alt);
            }
            return;
        }
        if !(self.tool == Tool::Select || sketching) || self.canvas.busy() || m.alt && !sketching {
            return;
        }
        let p = self.canvas.to_scene(pos);
        if self.single_image().is_some_and(|e| self.ed.hits(&e, p, self.canvas.px(6.0))) && !m.command {
            return self.start_cropping();
        }
        // names are above everything else
        let named = self.ed.elements().iter().rev().find(|e| on_name(e, p, self.canvas.px(1.0)));
        if let Some(id) = named.filter(|_| !sketching).map(|e| e.id.clone()) {
            return self.canvas.edit_name(&mut self.ed, &id);
        }
        if let Some(e) = self.single_line() {
            if let Target::Point(id, i) = self.target(p)
                && self.canvas.on_end
                && e.kind == Kind::Arrow
                && self.line_editing().is_none()
                && !m.command
                && (i == 0 || i == e.points.len() - 1)
            {
                return self.ed.toggle_head(&id, i == 0);
            }
            if self.line_editing().is_some() {
                return;
            }
            if e.kind == Kind::Line || m.command && !e.is_elbow() {
                return self.edit_line(&e.id);
            }
        }
        let hit = self.ed.hit(p, self.canvas.px(6.0));
        if let Some(id) = &hit {
            if self.ed.selected.contains(id) && self.ed.enter_group(id) {
                return;
            }
            if let Some(e) = self.ed.get(id).filter(|e| e.is_embed()).cloned() {
                return self.open_embed(&e);
            }
        }
        // the only one selected is what it's about, wherever the click is
        let chosen = self.ed.selection();
        let container = match &chosen[..] {
            _ if m.command || m.alt => None,
            [e] => Some(e.clone()).filter(|e| e.can_hold_text()),
            _ => self.container_at(p),
        };
        let text = self.ed.hit_all(p, self.canvas.px(2.0)).into_iter().next();
        let text = text.filter(|id| self.ed.get(id).is_some_and(|e| e.is_text()));
        let fits = |c: &Element| {
            sketching
                || c.bound_text_id().is_some()
                || !color::is_transparent(&c.background_color)
                || self.ed.hits(c, p, self.canvas.px(6.0))
                || self.centred(c, p)
        };
        let target = container.filter(|c| fits(c)).map(|c| c.id.clone()).or(text);
        self.write(target.map(TextTarget::Element), p);
    }

    /// The shape a stroke looks like, as an element.
    fn sketched(&self, line: &[Pt], was_arrow: bool) -> Option<Element> {
        let (kind, a, b) = recognize(line, was_arrow, self.canvas.zoom)?;
        let mut e = self.ed.new_element(kind, a);
        if e.is_linear() {
            if e.kind == Kind::Arrow {
                set_arrow_type(&mut e, if self.ed.style.round { ArrowType::Round } else { ArrowType::Sharp });
            }
            set_global_points(&mut e, &[a, b]);
        } else {
            (e.width, e.height) = (b[0] - a[0], b[1] - a[1]);
        }
        Some(e)
    }

    /// Replaces a finished stroke by its shape.
    fn finish_sketch(&mut self, line: &[Pt], was_arrow: bool, m: egui::Modifiers) {
        let Some(mut e) = self.sketched(line, was_arrow) else { return };
        // where a line goes is up to who draws it, not to the middles of sides
        let attach = self.attach(m, line[0]).map(|a| Attach { midpoints: false, aim: Aim::There, mouse: None, ..a });
        if e.kind == Kind::Line
            && let Some(a) = attach
        {
            let pts = global_points(&e);
            let at = |p: Pt| self.ed.bind_target(p, a.reach, "");
            if at(pts[0]) != at(pts[1]) {
                // between shapes it's an arrow, with or without a head
                e = Element { seed: e.seed, ..self.ed.new_element(Kind::Arrow, pts[0]) };
                set_arrow_type(&mut e, ArrowType::Sharp);
                set_global_points(&mut e, &pts);
            }
        }
        let pts = if e.kind == Kind::Arrow { global_points(&e) } else { vec![] };
        let id = self.ed.add(e);
        if !pts.is_empty() {
            self.canvas.place_points(&mut self.ed, &id, &pts, attach);
        }
        self.ed.place_in_frame(&id, line[0]);
    }

    fn drag(&mut self, pos: Pos2, m: egui::Modifiers) {
        let p = self.canvas.to_scene(pos);
        let attach = self.attach(m, p);
        self.canvas.attach = attach;
        self.canvas.free = m.command;
        self.canvas.guides.clear();
        let mut g = std::mem::replace(&mut self.canvas.gesture, Gesture::None);
        match &mut g {
            Gesture::None => {}
            Gesture::Pan { last } => {
                let d = pos - *last;
                *last = pos;
                let k = self.canvas.zoom;
                self.canvas.scroll = sub(self.canvas.scroll, [d.x as f64 / k, d.y as f64 / k]);
            }
            Gesture::Marquee { start, end, base, deep } => {
                if *deep && *start == *end && dist(p, *start) < self.canvas.px(3.0) {
                    // still a click on something
                    self.canvas.gesture = g;
                    return;
                }
                *end = p;
                self.ed.stay_in_group(None);
                self.ed.selected = base.clone();
                let deep = *deep || m.command;
                self.ed.selected.extend(self.ed.boxed(Bounds::from_corners(*start, p), self.prefs.select_touched, deep));
                if deep {
                    self.ed.open_innermost();
                }
            }
            Gesture::Middle { id, index, start } => {
                if dist(p, *start) >= self.canvas.px(if self.line_editing().is_some() { 1.0 } else { 10.0 }) {
                    self.ed.insert_point(id, *index, p);
                    if self.line_editing().is_some() {
                        self.canvas.line.iter_mut().for_each(|l| l.points = vec![*index]);
                    }
                    g = Gesture::Point { from: self.ed.scene.elements.clone(), id: id.clone(), index: *index, offset: [0.0, 0.0] };
                }
            }
            Gesture::TextBox { start, end } => {
                *end = p;
                self.canvas.tug = [0.0, 0.0];
                if self.snaps(m) {
                    let from = self.ed.scene.elements.clone();
                    let (reach, q) = (self.canvas.px(snapping::REACH), add(p, self.canvas.pull));
                    self.canvas.tug = self.look_around(&from, &Ids::new()).offset(&[q], reach);
                    let text = self.dragged_text(*start, p);
                    let guides = self.canvas.around.as_ref().zip(text).map(|(a, b)| a.in_line(b));
                    self.canvas.guides = guides.unwrap_or_default();
                }
            }
            Gesture::TextSide { from, handle, offset, moved } => {
                if let Some(t) = &self.canvas.editing {
                    let (id, text) = (t.id.clone(), t.text.clone());
                    let mut q = self.snap(add(p, *offset));
                    let ids = Ids::from([id.clone()]);
                    let snaps = self.snaps(m);
                    if snaps {
                        q = self.snap_side(from, &ids, *handle, q);
                    }
                    self.ed.resize(from, &ids, *handle, q, false, m.alt);
                    // what was typed since
                    self.ed.type_text(&id, &text);
                    if snaps {
                        self.show_guides(&ids);
                    }
                    *moved = true;
                }
            }
            Gesture::Move { from, start, moved, copied, .. } => {
                if !*moved && dist(p, *start) < self.canvas.px(3.0) {
                    self.canvas.gesture = g;
                    return;
                }
                *moved = true;
                if m.alt && !*copied {
                    // from now on it's copies that move
                    *copied = true;
                    self.ed.scene.elements = from.clone();
                    self.ed.duplicate([0.0, 0.0]);
                    *from = self.ed.scene.elements.clone();
                    self.canvas.around = None;
                }
                let mut d = sub(p, *start);
                if m.shift {
                    d = if d[0].abs() > d[1].abs() { [d[0], 0.0] } else { [0.0, d[1]] };
                }
                let ids = self.ed.selected.clone();
                if self.snaps(m) {
                    let reach = self.canvas.px(snapping::REACH);
                    let els: Vec<&Element> = from.iter().filter(|e| ids.contains(&e.id)).map(|e| &**e).collect();
                    (d, self.canvas.guides) = self.look_around(from, &ids).moved(&els, d, reach);
                } else if self.prefs.grid && !m.command
                    && let Some((b, _)) = self.ed.transform_box(from, &ids)
                {
                    let to = self.snap([b.x1 + d[0], b.y1 + d[1]]);
                    d = sub(to, [b.x1, b.y1]);
                }
                self.ed.translate(from, &ids, d);
            }
            Gesture::Resize { from, handle, offset } => {
                let ids = self.ed.selected.clone();
                let els = self.ed.elements_of(&ids);
                let images = els.iter().all(|e| e.kind == Kind::Image)
                    || (handle.is_corner() && els.iter().all(|e| e.kind == Kind::StickyNote));
                let mut q = self.snap(add(p, *offset));
                let snaps = self.snaps(m);
                if snaps {
                    q = self.snap_side(from, &ids, *handle, q);
                }
                // images and notes keep their proportions unless shift is held, others the reverse
                self.ed.resize(from, &ids, *handle, q, m.shift != images, m.alt);
                if snaps && self.canvas.around.is_some() {
                    self.show_guides(&ids);
                }
            }
            Gesture::Rotate { from, center, start, base } => {
                let mut a = (p[1] - center[1]).atan2(p[0] - center[0]) - *start;
                if m.shift {
                    let step = PI / 12.0;
                    a = ((*base + a) / step).round() * step - *base;
                }
                let ids = self.ed.selected.clone();
                self.ed.rotate(from, &ids, *center, a);
            }
            Gesture::Point { from, id, index, offset } => {
                self.ed.scene.elements = from.clone();
                let pts = self.ed.get(id).map(|e| global_points(e)).unwrap_or_default();
                let other = if *index > 0 { pts.get(*index - 1) } else { pts.get(1) };
                let q = snap_angle(other.copied().unwrap_or(p), self.snap(add(p, *offset)), m.shift);
                self.ed.move_point(id, *index, q, attach);
            }
            Gesture::Create { id, start, from } => {
                let before = self.ed.get(id).map(|e| Bounds { x1: e.x, y1: e.y, x2: e.x + e.width, y2: e.y + e.height });
                self.ed.scene.elements = from.clone();
                let q = self.snap(p);
                if self.ed.get(id).is_some_and(|e| e.is_linear()) {
                    let q = snap_angle(*start, q, m.shift);
                    self.canvas.place_points(&mut self.ed, id, &[*start, q], attach);
                } else {
                    let ids = Ids::from([id.clone()]);
                    let snaps = self.snaps(m);
                    let mut q = add(q, self.canvas.pull);
                    if snaps {
                        let reach = self.canvas.px(snapping::REACH);
                        q = add(q, self.look_around(from, &ids).offset(&[q], reach));
                    }
                    let mut d = sub(q, *start);
                    let note = self.ed.get(id).is_some_and(|e| e.kind == Kind::StickyNote);
                    if m.shift != note {
                        let s = d[0].abs().max(d[1].abs());
                        d = [s.copysign(d[0]), s.copysign(d[1])];
                    }
                    let a = if m.alt { sub(*start, d) } else { *start };
                    let mut b = Bounds::from_corners(a, add(*start, d));
                    if b.width() == 0.0 || b.height() == 0.0 {
                        // it's never flat once it had a size
                        b = before.unwrap_or(b);
                    }
                    self.ed.edit(id, |e| (e.x, e.y, e.width, e.height) = (b.x1, b.y1, b.width(), b.height()));
                    if snaps {
                        self.show_guides(&ids);
                    }
                }
            }
            Gesture::Points { id, points, from } => {
                self.ed.scene.elements = from.clone();
                let last = *points.last().expect("starts with a point");
                let mut pts = points.clone();
                let mut q = snap_angle(last, self.snap(p), m.shift);
                if pts.len() > 2 && self.tool == Tool::Line && dist(p, pts[0]) < self.canvas.px(8.0) {
                    q = pts[0];
                }
                pts.push(q);
                self.canvas.place_points(&mut self.ed, id, &pts, attach);
            }
            Gesture::Draw { id } => {
                let force = self.canvas.force;
                let near = self.canvas.px(0.5);
                self.ed.edit(id, |e| {
                    let q = sub(p, [e.x, e.y]);
                    if e.points.last().is_some_and(|l| dist(*l, q) < near) {
                        return;
                    }
                    e.points.push(q);
                    if e.simulate_pressure == Some(false) {
                        e.pressures.push(force.unwrap_or(0.5));
                    }
                    let b = Bounds::from_points(e.points.iter().copied());
                    (e.width, e.height) = (b.width(), b.height());
                });
            }
            Gesture::Erase { ids, last, trail, moved } => {
                // also what lies between two mouse positions
                let last = std::mem::replace(last, p);
                if last != p {
                    if !*moved {
                        ids.clear();
                    }
                    *moved = true;
                    let under = self.erased(Some(last), p);
                    if m.alt {
                        ids.retain(|id| !under.contains(id));
                    } else {
                        ids.extend(under);
                    }
                    trail.follow(p, self.canvas.time, self.canvas.px(2.0), &trail::ERASER);
                }
            }
            Gesture::Lasso { line, base } => {
                if dist(line[line.len() - 1], p) >= self.canvas.px(1.0) {
                    line.push(p);
                    self.ed.selected = base.clone();
                    let found = self.ed.lassoed(line, self.canvas.px(5.0), self.prefs.select_touched);
                    self.ed.selected.extend(found);
                }
            }
            Gesture::Sketch { line, from, shape } => {
                if dist(line[line.len() - 1], p) >= self.canvas.px(1.0) {
                    line.push(p);
                    let old = shape.as_ref().and_then(|id| self.ed.get(id)).cloned();
                    let was_arrow = old.as_ref().is_some_and(|e| e.kind == Kind::Arrow);
                    let new = self.sketched(line, was_arrow).filter(|e| e.kind != Kind::Line);
                    self.ed.scene.elements = from.clone();
                    *shape = new.map(|e| {
                        // the same strokes all the time
                        let id = old.filter(|o| o.kind == e.kind).map_or(e.id.clone(), |o| o.id.clone());
                        self.ed.add(Element { id, seed: 1, opacity: 70.0, ..e })
                    });
                }
            }
            Gesture::Laser => {
                let least = self.canvas.px(2.0);
                if let Some(b) = self.canvas.beams.last_mut() {
                    b.follow(p, self.canvas.time, least, &trail::laser(self.prefs.laser_time()));
                }
            }
            Gesture::Pour { .. } => {}
            Gesture::Slice(s) => self.slice_to(s, p, m.shift),
            Gesture::Crop { from, handle, offset } => {
                let mut q = self.snap(add(p, *offset));
                let ids = self.ed.selected.clone();
                let snaps = self.snaps(m);
                if snaps {
                    q = self.snap_side(from, &ids, *handle, q);
                }
                self.crop_to(from, *handle, q, m.shift, m.alt);
                if snaps && self.canvas.around.is_some() {
                    self.show_guides(&ids);
                }
            }
            Gesture::SlideImage { from, start } => self.slide_image(from, sub(p, *start)),
        }
        self.canvas.gesture = g;
    }

    fn release(&mut self, m: egui::Modifiers) {
        self.canvas.free = m.command;
        match std::mem::replace(&mut self.canvas.gesture, Gesture::None) {
            Gesture::Move { moved, clicked, was_selected, start, .. } => {
                if moved {
                    let ids = self.ed.selected.clone();
                    let at = self.canvas.pointer.map_or(start, |p| self.canvas.to_scene(p));
                    self.ed.update_frames(&ids, at);
                    return;
                }
                let below = self.below(start).filter(|_| clicked.is_some() && m.alt && !m.shift && !m.command);
                match clicked {
                    _ if below.is_some() => self.ed.selected = below.unwrap_or_default(),
                    Some(id) if was_selected => {
                        let group = self.ed.group_of(&id);
                        if m.shift {
                            self.ed.selected.retain(|i| !group.contains(i));
                            return;
                        }
                        // on the text of what's selected already
                        let text = self.ed.hit_all(start, self.canvas.px(2.0)).into_iter().next();
                        let text = text.filter(|t| self.ed.get(t).is_some_and(|e| e.is_text()));
                        let alone = self.ed.selected.len() == 1 && self.ed.selected.contains(&id);
                        self.ed.selected = group;
                        if let Some(t) = text.filter(|_| alone && !m.command && !m.alt) {
                            let at = self.canvas.to_screen(start);
                            self.canvas.edit_text_at(&mut self.ed, &t, Caret::At(at));
                        }
                    }
                    None if !m.shift => self.ed.selected.clear(),
                    _ => {}
                }
            }
            // just clicked beside it
            Gesture::TextSide { moved, .. } if !moved => self.end_text(),
            Gesture::TextSide { .. } => {}
            Gesture::TextBox { start, end } => {
                if let Some((at, width)) = self.dragged_box(start, end) {
                    self.new_text(at, Some(width));
                } else {
                    let target = self.text_target(start, m);
                    let free = target.is_none();
                    self.write(target, start);
                    if let Some(t) = self.canvas.editing.as_ref().filter(|_| free && dist(start, end) > self.canvas.px(10.0)) {
                        // dragged down from where it starts
                        self.ed.edit(&t.id.clone(), |e| e.y = start[1]);
                    }
                }
            }
            Gesture::Create { id, start, from } => {
                let Some(e) = self.ed.get(&id).cloned() else { return };
                let size = e.width.max(e.height);
                if e.is_linear() {
                    let pts = global_points(&e);
                    if dist(pts[0], pts[pts.len() - 1]) < self.canvas.px(20.0) {
                        // a click: go on point by point
                        self.ed.selected = Ids::from([id.clone()]);
                        self.canvas.gesture = Gesture::Points { id, points: vec![start], from };
                        return;
                    }
                } else if e.kind == Kind::StickyNote {
                    let d = self.canvas.pointer.map_or([0.0, 0.0], |p| sub(self.canvas.to_scene(p), start));
                    let flat = d[0].abs() < 1e-3 || d[1].abs() < 1e-3;
                    self.ed.finish_note(&id, start, flat || size < self.canvas.px(10.0), m.shift);
                } else if e.width == 0.0 || e.height == 0.0 {
                    self.ed.delete(&Ids::from([id]));
                    return;
                }
                if e.kind == Kind::Frame {
                    self.ed.fill_frame(&id);
                }
                self.ed.selected = Ids::from([id.clone()]);
                self.ed.place_in_frame(&id, start);
                self.tool_done();
                if self.keep_tool {
                    // on to the next one
                } else if e.kind == Kind::StickyNote {
                    self.canvas.edit_text_of(&mut self.ed, &id);
                } else if e.is_embed() {
                    self.dialog = Some(Dialog::Address { id, text: String::new(), problem: false });
                }
            }
            Gesture::Draw { id } => {
                let near = self.canvas.px(8.0);
                let mut start = [0.0, 0.0];
                self.ed.edit(&id, |e| {
                    start = [e.x, e.y];
                    // ends that are close to each other meet
                    if e.points.len() > 2 && dist(e.points[0], e.points[e.points.len() - 1]) <= near {
                        e.points.push(e.points[0]);
                        e.pressures.extend(e.pressures.first().copied());
                    }
                });
                self.ed.place_in_frame(&id, start);
            }
            Gesture::Erase { ids, .. } => self.ed.delete(&ids),
            Gesture::Sketch { line, from, shape } => {
                let was_arrow = shape.and_then(|id| self.ed.get(&id)).is_some_and(|e| e.kind == Kind::Arrow);
                self.ed.scene.elements = from;
                self.finish_sketch(&line, was_arrow, m);
            }
            Gesture::Laser => {
                let end = self.canvas.pointer.map(|p| self.canvas.to_scene(p));
                if let Some(b) = self.canvas.beams.last_mut() {
                    match end {
                        Some(p) => b.end(p, self.canvas.time),
                        None => b.done = true,
                    }
                }
            }
            Gesture::Pour { at } => {
                let around = |e: &Element| {
                    let shape = matches!(e.kind, Kind::Rectangle | Kind::Diamond | Kind::Ellipse);
                    (shape || e.has_points() && shape::is_loop(&e.points)) && encloses(e, at)
                };
                let message = match self.ed.pour(at, &self.paint()) {
                    // on the open canvas it's obvious
                    Err(fill::Problem::NotEnclosed) if !self.ed.elements().iter().any(|e| around(e)) => return,
                    Err(fill::Problem::NotEnclosed) => t("bucketfill.noRegion", "Couldn't find an enclosed region to fill here."),
                    Err(fill::Problem::TooComplex) => t("bucketfill.tooComplex", "This region is too complex to fill."),
                    Ok(()) => return,
                };
                self.toast = Some((message.into(), self.canvas.time + 4.0));
            }
            Gesture::Points { id, mut points, from } => {
                let Some(p) = self.canvas.pointer.map(|p| self.canvas.to_scene(p)) else { return };
                let last = points[points.len() - 1];
                let q = snap_angle(last, self.snap(p), m.shift);
                // letting go of the first one isn't a second one
                let new = dist(p, last) >= self.canvas.px(8.0);
                if new {
                    points.push(q);
                }
                // an elbow arrow has two ends only, and others end at a shape
                let done = new
                    && self.ed.get(&id).is_some_and(|e| {
                        let q = if m.shift { p } else { q };
                        let at = self.attach(m, p).and_then(|a| self.ed.bind_target(q, a.reach, &id));
                        let shape = at.and_then(|t| self.ed.get(&t));
                        e.is_elbow() || e.kind == Kind::Arrow && !m.alt && shape.is_some_and(|s| !encloses(s, q))
                    });
                self.canvas.gesture = Gesture::Points { id, points, from };
                if done {
                    self.finish_points();
                }
            }
            _ => {}
        }
    }

    // ----------------------------------------------------------------- frame

    pub fn show_canvas(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let rect = ui.max_rect();
        self.canvas.rect = rect;
        self.canvas.frame += 1;
        self.canvas.time = ctx.input(|i| i.time);
        if std::mem::take(&mut self.canvas.pending_fit) {
            self.fit(false);
        }
        let response = ui.interact(rect, ui.scope_id().with("canvas"), Sense::click_and_drag());
        let modal = self.dialog.is_some();
        let over = response.contains_pointer() && !modal;
        self.canvas.hovered = over;
        let space = !modal && self.canvas.editing.is_none() && !ctx.egui_wants_keyboard_input()
            && ctx.input(|i| i.key_down(egui::Key::Space));

        if over {
            let (scroll, zoom, at) = ctx.input(|i| (i.smooth_scroll_delta(), i.zoom_delta(), i.pointer.latest_pos()));
            if let Some(at) = at.filter(|_| zoom != 1.0) {
                let z = self.canvas.zoom * zoom as f64;
                self.canvas.zoom_at(z, at);
            } else if scroll != egui::Vec2::ZERO {
                let k = self.canvas.zoom;
                self.canvas.scroll = sub(self.canvas.scroll, [scroll.x as f64 / k, scroll.y as f64 / k]);
            }
        }

        let mut touch = false;
        if self.cropping().is_none() {
            self.canvas.cropping = None;
        }
        for event in ctx.input(|i| i.events.clone()) {
            if self.picking.is_some() {
                self.pick_with(&event, over);
                continue;
            }
            match event {
                egui::Event::Touch { force, .. } => {
                    self.canvas.force = force.map(f64::from).filter(|f| *f > 0.0);
                    touch = true;
                }
                egui::Event::PointerMoved(pos) => {
                    self.canvas.pointer = Some(pos);
                    let m = ctx.input(|i| i.modifiers);
                    self.drag(pos, m);
                }
                egui::Event::PointerGone if !touch => self.canvas.pointer = None,
                egui::Event::PointerButton { pos, button, pressed: true, modifiers } if over => {
                    if self.in_text(pos) {
                        continue;
                    }
                    // clicking the canvas ends typing in a panel
                    ctx.memory_mut(|m| {
                        if let Some(f) = m.focused() {
                            m.surrender_focus(f)
                        }
                    });
                    if button == egui::PointerButton::Primary {
                        let now = self.canvas.time;
                        self.canvas.twice =
                            self.canvas.clicked.is_some_and(|(t, at)| now - t < 0.5 && at.distance(pos) < 4.0);
                        self.canvas.clicked = Some((now, pos));
                        if !self.canvas.twice {
                            self.canvas.on_end = self.tool == Tool::Select && self.on_arrow_end();
                        }
                    }
                    self.canvas.on_link = None;
                    let on_link = self.linked_at(pos).filter(|_| button == egui::PointerButton::Primary && !space && !self.canvas.busy());
                    if let Some(e) = on_link {
                        self.canvas.on_link = Some(e.id.clone());
                        // the canvas can still be moved from there
                        if !self.view {
                            continue;
                        }
                    }
                    match button {
                        egui::PointerButton::Primary if space => {
                            self.canvas.gesture = Gesture::Pan { last: pos };
                        }
                        egui::PointerButton::Primary => self.press(pos, modifiers),
                        egui::PointerButton::Middle if !self.canvas.busy() => {
                            self.canvas.gesture = Gesture::Pan { last: pos };
                        }
                        egui::PointerButton::Secondary if !self.canvas.busy() => self.press_secondary(pos),
                        _ => {}
                    }
                }
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary | egui::PointerButton::Middle,
                    pressed: false,
                    modifiers,
                } => {
                    self.canvas.pointer = Some(pos);
                    self.release(modifiers);
                    let dragged = self.canvas.clicked.is_none_or(|(_, at)| at.distance(pos) >= 4.0);
                    if let Some(id) = self.canvas.on_link.take()
                        && let Some(e) = self.linked_at(pos).filter(|e| e.id == id && !dragged)
                    {
                        self.open_link(e.link.as_deref().unwrap_or_default());
                        (self.canvas.twice, self.canvas.clicked) = (false, None);
                        continue;
                    }
                    if std::mem::take(&mut self.canvas.twice) && !dragged {
                        self.double_click(pos, modifiers);
                        self.canvas.clicked = None;
                    } else if dragged {
                        self.canvas.clicked = None;
                    }
                }
                _ => {}
            }
        }
        // keys count at once, not only when the mouse moves again
        let m = ctx.input(|i| i.modifiers);
        let shaping = matches!(
            self.canvas.gesture,
            Gesture::Create { .. } | Gesture::Resize { .. } | Gesture::Rotate { .. } | Gesture::Point { .. } | Gesture::Points { .. } | Gesture::Marquee { .. } | Gesture::Slice(_) | Gesture::Crop { .. }
        );
        if std::mem::replace(&mut self.canvas.held, m) != m
            && shaping
            && let Some(pos) = self.canvas.pointer
        {
            self.drag(pos, m);
        }
        if !self.canvas.busy() {
            response.context_menu(|ui| self.context_menu(ui));
        }

        let painter = ui.painter_at(rect);
        self.paint_scene(&ctx, &painter, None);
        self.paint_links(&painter);
        self.paint_overlays(&painter);
        self.paint_sample(&painter);
        self.paint_beams(&painter);
        self.show_text_editor(ui);
        let resizing = matches!(self.canvas.gesture, Gesture::TextSide { .. });
        if over && (resizing || !self.canvas.pointer.is_some_and(|p| self.in_text(p))) {
            let link = self.canvas.pointer.filter(|_| !space && !self.canvas.busy()).and_then(|p| self.linked_at(p));
            let icon = if link.is_some() { CursorIcon::PointingHand } else { self.cursor(space, ctx.input(|i| i.modifiers)) };
            ctx.set_cursor_icon(icon);
            self.show_link_tip(&ctx, link);
            if icon == CursorIcon::None
                && self.tool == Tool::Eraser
                && let Some(p) = self.canvas.pointer
            {
                let (fill, edge) = if self.prefs.dark { (Color32::BLACK, Color32::WHITE) } else { (Color32::WHITE, Color32::BLACK) };
                painter.circle(p, 5.0, fill, Stroke::new(1.0, edge));
            }
        }
    }

    /// A frame on all of the window, with nothing around it. All the mouse can do is point with
    /// the laser. Returns whether there was a click. `awake` is whether the mouse is in use.
    pub fn show_slide(&mut self, ui: &mut egui::Ui, frame: &Element, awake: bool) -> bool {
        let ctx = ui.ctx().clone();
        let rect = ui.max_rect();
        self.canvas.rect = rect;
        self.canvas.frame += 1;
        self.canvas.time = ctx.input(|i| i.time);
        self.canvas.fill_with(shape::unrotated_bounds(frame));
        let response = ui.interact(rect, ui.scope_id().with("slide"), Sense::click_and_drag());
        let over = response.contains_pointer();
        self.canvas.hovered = over && awake;
        for event in ctx.input(|i| i.events.clone()) {
            match event {
                egui::Event::PointerMoved(pos) => {
                    self.canvas.pointer = Some(pos);
                    self.drag(pos, egui::Modifiers::NONE);
                }
                egui::Event::PointerGone => self.canvas.pointer = None,
                egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, .. } => {
                    self.canvas.pointer = Some(pos);
                    if !pressed {
                        self.release(egui::Modifiers::NONE);
                    } else if over && self.tool == Tool::Laser {
                        self.press(pos, egui::Modifiers::NONE);
                    }
                }
                _ => {}
            }
        }
        let painter = ui.painter_at(rect);
        self.paint_scene(&ctx, &painter, Some(frame));
        self.paint_beams(&painter);
        if over {
            let shown = awake && self.tool != Tool::Laser;
            ctx.set_cursor_icon(if shown { CursorIcon::Default } else { CursorIcon::None });
        }
        response.clicked()
    }

    fn press_secondary(&mut self, pos: Pos2) {
        let p = self.canvas.to_scene(pos);
        match self.target(p) {
            Target::Element(id) if !self.ed.selected.contains(&id) => self.ed.selected = self.ed.group_of(&id),
            Target::Nothing => self.ed.selected.clear(),
            _ => {}
        }
    }

    pub fn locked_at_pointer(&self) -> Option<String> {
        let p = self.canvas.to_scene(self.canvas.pointer?);
        self.ed.hit_locked(p, self.canvas.px(6.0))
    }

    fn cursor(&self, space: bool, m: egui::Modifiers) -> CursorIcon {
        if self.picking.is_some() {
            return CursorIcon::Crosshair;
        }
        match (&self.canvas.gesture, self.tool) {
            (Gesture::Pan { .. }, _) => return CursorIcon::Grabbing,
            (Gesture::Rotate { .. }, _) => return CursorIcon::Grabbing,
            (Gesture::Slice(s), _) if !s.end => return CursorIcon::Grabbing,
            (Gesture::Move { moved: true, .. }, _) => return CursorIcon::Move,
            _ if space || self.view && self.tool != Tool::Laser => return CursorIcon::Grab,
            (_, Tool::Hand) => return CursorIcon::Grab,
            (Gesture::TextSide { .. }, _) => return CursorIcon::ResizeHorizontal,
            (Gesture::None, _) if self.canvas.pointer.is_some_and(|p| self.on_width_handle(self.canvas.to_scene(p)).is_some()) => {
                return CursorIcon::PointingHand;
            }
            (Gesture::None, _) if self.canvas.pointer.is_some_and(|p| self.text_side(p).is_some()) => {
                return CursorIcon::ResizeHorizontal;
            }
            (Gesture::None, Tool::Text) if self.canvas.editing.is_none() => {
                // what a click writes in
                let target = self.canvas.pointer.and_then(|p| self.text_target(self.canvas.to_scene(p), m));
                let kind = |id: &str| self.ed.get(id).map(|e| e.kind.clone());
                return match target {
                    Some(TextTarget::End(..)) => CursorIcon::PointingHand,
                    Some(TextTarget::Element(id)) => match kind(&id) {
                        Some(Kind::Arrow) => CursorIcon::PointingHand,
                        Some(Kind::Text) => CursorIcon::Text,
                        _ => CursorIcon::Crosshair,
                    },
                    None => CursorIcon::Crosshair,
                };
            }
            // they're drawn as a dot and a circle
            (_, Tool::Laser | Tool::Eraser) => return CursorIcon::None,
            (Gesture::Lasso { .. }, _) => return CursorIcon::Crosshair,
            (_, Tool::Select | Tool::Lasso) => {}
            _ => return CursorIcon::Crosshair,
        }
        let Some(p) = self.canvas.pointer else { return CursorIcon::Default };
        match self.target(self.canvas.to_scene(p)) {
            Target::Point(..) | Target::Middle(..) => CursorIcon::PointingHand,
            Target::Rotate => CursorIcon::Grab,
            Target::Slice(_, false) => CursorIcon::Grab,
            Target::Slice(e, true) => pie::end_direction(&e).map_or(CursorIcon::Default, across),
            Target::Handle(h) => {
                let (x, y) = h.dir();
                let turn = self.selection_box().map_or(0.0, |b| b.1);
                along((y as f64).atan2(x as f64) + turn)
            }
            Target::Element(id) if self.tool == Tool::Lasso && !self.ed.selected.contains(&id) => CursorIcon::Crosshair,
            Target::Element(_) | Target::Selection => CursorIcon::Move,
            Target::Nothing if self.tool == Tool::Lasso => CursorIcon::Crosshair,
            Target::Nothing => CursorIcon::Default,
        }
    }

    // -------------------------------------------------------------- painting

    /// Only a frame and what's in it, if there's one given.
    fn paint_scene(&mut self, ctx: &egui::Context, painter: &egui::Painter, slide: Option<&Element>) {
        let dark = self.prefs.dark;
        let bg = color::resolve(self.ed.scene.background(), dark);
        painter.rect_filled(self.canvas.rect, 0.0, Color32::from_rgb(bg.0, bg.1, bg.2));
        if self.prefs.grid && slide.is_none() {
            self.paint_grid(painter);
        }
        let part = slide.map(|f| self.canvas.rect_to_screen(shape::unrotated_bounds(f)));
        let painter = &painter.with_clip_rect(part.map_or(painter.clip_rect(), |r| r.intersect(painter.clip_rect())));
        let ppp = ctx.pixels_per_point();
        let scale = self.canvas.zoom * ppp as f64;
        let max_side = ctx.input(|i| i.max_texture_side).min(8192) as i64;
        let view = self.canvas.view_bounds();
        let started = Instant::now();
        let mut stale = false;
        let mut own = self.canvas.cache.values().filter(|c| matches!(c.texture, Picture::Own(_))).count();

        let all = self.ed.scene.elements.clone();
        let mut elements = slide.map_or_else(|| all.clone(), |f| crate::present::contents(&all, f));
        if let Some(e) = self.cropping().filter(|e| slide.is_none() && e.crop.is_some())
            && let Some(at) = elements.iter().position(|o| o.id == e.id)
        {
            // what's cut off is seen a little
            let ghost = Element { id: format!("{} whole", e.id), opacity: e.opacity * 0.15, frame_id: None, ..crate::crop::whole(&e) };
            elements.insert(at, Arc::new(ghost));
        }
        let by_id: HashMap<&str, &Arc<Element>> = elements.iter().map(|e| (e.id.as_str(), e)).collect();
        let canvas_color = self.ed.scene.background().to_string();
        let editing = self.canvas.editing.as_ref().map(|t| t.id.clone());
        let erasing = match &self.canvas.gesture {
            Gesture::Erase { ids, .. } => self.ed.with_labels(ids),
            _ => self.canvas.flow.iter().flat_map(|f| f.new.iter().cloned()).collect(),
        };
        for e in &elements {
            if e.kind == Kind::Frame {
                self.paint_frame(painter, e, if erasing.contains(&e.id) { 0.2 } else { 1.0 });
                continue;
            }
            let upright;
            let e = if editing.as_ref() != Some(&e.id) {
                e
            } else if typing::is_mixed(e) {
                upright = Arc::new(Element { angle: 0.0, ..(**e).clone() });
                &upright
            } else {
                continue;
            };
            let hole = e
                .bound_text_id()
                .filter(|_| e.kind == Kind::Arrow)
                .and_then(|t| by_id.get(t))
                .filter(|t| !t.shown_text().is_empty())
                .map(|t| shape::unrotated_bounds(t).expand(5.0).translate([-e.x, -e.y]));

            let old = self.canvas.cache.remove(&e.id);
            let fresh = old.as_ref().is_some_and(|c| {
                c.dark == dark
                    && (Arc::ptr_eq(&c.element, e) || looks_same(&c.element, e))
                    && (e.kind != Kind::Arrow || c.canvas == canvas_color)
            });
            let (drawing, ink) = match &old {
                Some(c) if fresh => (c.drawing.clone(), c.ink),
                _ => {
                    let d = Rc::new(shape::draw(e, dark, &canvas_color));
                    let ink = raster::ink_bounds(e, &d);
                    (d, ink)
                }
            };
            if ink.is_empty() || !ink.translate([e.x, e.y]).intersects(&view) {
                // out of sight; keep it for a while in case it comes back
                if let Some(c) = old.filter(|c| fresh && self.canvas.frame - c.frame < 600) {
                    self.canvas.cache.insert(e.id.clone(), c);
                }
                continue;
            }

            // in pixels relative to the element's origin
            let pixels = |b: Bounds| {
                let (x, y) = ((b.x1 * scale).floor() as i64 - 1, (b.y1 * scale).floor() as i64 - 1);
                (x, y, (b.x2 * scale).ceil() as i64 + 1, (b.y2 * scale).ceil() as i64 + 1)
            };
            let full = pixels(ink);
            let v = pixels(view.translate([-e.x, -e.y]));
            let seen = (full.0.max(v.0), full.1.max(v.1), full.2.min(v.2), full.3.min(v.3));
            let holds = |r: &PixelRect| {
                r.x <= seen.0 && r.y <= seen.1 && r.x + r.w as i64 >= seen.2 && r.y + r.h as i64 >= seen.3
            };
            let usable = fresh && old.as_ref().is_some_and(|c| same_hole(c.hole, hole));
            let exact = usable && old.as_ref().is_some_and(|c| c.scale == scale && holds(&c.region));
            // when only the zoom changed, the old picture will do until there's time
            let busy = started.elapsed().as_millis() > 10;
            let covers = usable && old.as_ref().is_some_and(|c| c.scale != scale && c.region.w > 1);
            let entry = match old {
                Some(mut c) if exact || (covers && busy) => {
                    stale |= !exact;
                    c.element = e.clone();
                    c.frame = self.canvas.frame;
                    c
                }
                old => {
                    let whole = (full.2 - full.0) as f64 * (full.3 - full.1) as f64 <= WHOLE_LIMIT
                        && full.2 - full.0 <= max_side
                        && full.3 - full.1 <= max_side;
                    let r = if whole {
                        full
                    } else {
                        let m = 300;
                        (full.0.max(seen.0 - m), full.1.max(seen.1 - m), full.2.min(seen.2 + m), full.3.min(seen.3 + m))
                    };
                    let region = PixelRect {
                        x: r.0,
                        y: r.1,
                        w: (r.2 - r.0).clamp(1, max_side) as u32,
                        h: (r.3 - r.1).clamp(1, max_side) as u32,
                    };
                    let cx = crate::app::context(&self.ed, &self.canvas.images, dark);
                    let Some(pm) = raster::render_element(e, &drawing, scale, region, hole, &cx) else { continue };
                    self.canvas.rasterized += 1;
                    let image = egui::ColorImage::from_rgba_premultiplied(
                        [region.w as usize, region.h as usize],
                        pm.data(),
                    );
                    // one that was shared makes room first
                    let old = old.and_then(|c| if let Picture::Own(t) = c.texture { Some(t) } else { None });
                    let texture = if let Some(mut t) = old {
                        t.set(image, egui::TextureOptions::LINEAR);
                        Picture::Own(t)
                    } else {
                        let shared = own >= self.canvas.alone;
                        let place = if shared { self.canvas.sheets.place(ctx, image, max_side as usize) } else { Err(image) };
                        place.map_or_else(
                            |image| {
                                own += 1;
                                Picture::Own(ctx.load_texture(&e.id, image, egui::TextureOptions::LINEAR))
                            },
                            Picture::Shared,
                        )
                    };
                    Cached {
                        element: e.clone(),
                        drawing,
                        ink,
                        dark,
                        canvas: canvas_color.clone(),
                        hole,
                        scale,
                        region,
                        texture,
                        frame: self.canvas.frame,
                    }
                }
            };

            let (r, k) = (entry.region, scale / entry.scale);
            // whole pixels, or everything would be slightly blurred
            let origin = self.canvas.to_screen([e.x, e.y]);
            let snap = |v: f32| (v * ppp).round();
            let min = pos2(
                (snap(origin.x) + (r.x as f64 * k) as f32) / ppp,
                (snap(origin.y) + (r.y as f64 * k) as f32) / ppp,
            );
            let size = vec2((r.w as f64 * k) as f32, (r.h as f64 * k) as f32) / ppp;
            let mut alpha = (e.opacity / 100.0).clamp(0.0, 1.0);
            if erasing.contains(&e.id) {
                alpha *= 0.2;
            }
            let clip = e
                .frame_id
                .as_ref()
                .and_then(|f| by_id.get(f.as_str()))
                .map(|f| self.canvas.rect_to_screen(shape::unrotated_bounds(f)));
            let painter = match clip {
                Some(c) => painter.with_clip_rect(c.intersect(painter.clip_rect())),
                None => painter.clone(),
            };
            painter.image(
                entry.texture.id(),
                Rect::from_min_size(min, size),
                entry.texture.uv(),
                Color32::from_white_alpha((alpha * 255.0).round() as u8),
            );
            self.canvas.cache.insert(e.id.clone(), entry);
        }
        self.canvas.sheets.send();
        let mut dropped = false;
        if !self.canvas.images.is_empty() {
            let used = all.iter().filter_map(|e| e.file_id.as_deref()).collect();
            let next;
            (dropped, next) = self.canvas.images.sweep(&used, ctx.input(|i| i.time));
            if let Some(s) = next {
                // nothing else may happen until then
                ctx.request_repaint_after(std::time::Duration::from_secs_f64(s.max(0.0)));
            }
        }
        if dropped || self.canvas.frame.is_multiple_of(120) {
            // on a slide too, or the others would have to be drawn again afterwards
            let known: std::collections::HashSet<&str> = all.iter().map(|e| e.id.as_str()).collect();
            self.canvas.cache.retain(|id, _| known.contains(id.as_str()));
        }
        if stale {
            ctx.request_repaint();
        }
    }

    /// The line and the name of a frame are the same size at every zoom, unlike in a picture of it.
    fn paint_frame(&self, painter: &egui::Painter, e: &Element, alpha: f64) {
        let r = self.canvas.rect_to_screen(shape::unrotated_bounds(e));
        if !r.expand(24.0).intersects(self.canvas.rect) {
            return;
        }
        let alpha = (alpha * e.opacity / 100.0).clamp(0.0, 1.0) as f32;
        let tint = |c: color::Rgba| Color32::from_rgb(c.0, c.1, c.2).gamma_multiply(alpha);
        let line = Stroke::new(2.0, tint(color::resolve(shape::FRAME_LINE, self.prefs.dark)));
        painter.rect_stroke(r, 8.0, line, egui::StrokeKind::Middle);
        if self.canvas.editing.as_ref().is_some_and(|t| t.id == e.id) {
            return;
        }
        let name = crate::lang::visual(e.title());
        let grey = tint(shape::frame_name_color(self.prefs.dark));
        let mut name = egui::text::LayoutJob::simple_singleline(name, egui::FontId::proportional(14.0), grey);
        name.wrap = egui::text::TextWrapping::truncate_at_width(r.width());
        let name = painter.layout_job(name);
        painter.galley(r.left_top() - vec2(0.0, 3.0 + name.size().y), name, grey);
    }

    fn paint_grid(&self, painter: &egui::Painter) {
        let v = self.canvas.view_bounds();
        // thin the lines out when zoomed out
        let mut step = GRID;
        while step * self.canvas.zoom < 10.0 {
            step *= 5.0;
        }
        let tint = |a: u8| if self.prefs.dark { Color32::from_white_alpha(a) } else { Color32::from_black_alpha(a) };
        let line = |i: i64| Stroke::new(1.0, tint(if i % 5 == 0 { 26 } else { 13 }));
        let r = self.canvas.rect;
        for i in (v.x1 / step).ceil() as i64..=(v.x2 / step).floor() as i64 {
            let x = self.canvas.to_screen([i as f64 * step, 0.0]).x;
            painter.vline(x, r.y_range(), line(i));
        }
        for i in (v.y1 / step).ceil() as i64..=(v.y2 / step).floor() as i64 {
            let y = self.canvas.to_screen([0.0, i as f64 * step]).y;
            painter.hline(r.x_range(), y, line(i));
        }
    }

    /// The elements to highlight: those the arrow at hand is attached to, or that a
    /// click where the mouse is would attach an arrow to or write in.
    pub fn highlighted(&self, ctx: &egui::Context) -> Ids {
        let bound = |e: &Element, start: bool, end: bool| -> Ids {
            let ends = [e.start_binding.as_ref().filter(|_| start), e.end_binding.as_ref().filter(|_| end)];
            ends.into_iter().flatten().map(|b| b.element_id.clone()).collect()
        };
        match &self.canvas.gesture {
            Gesture::Create { id, .. } | Gesture::Points { id, .. } => match self.ed.get(id) {
                Some(e) if e.kind == Kind::Arrow && e.width.max(e.height) > 0.0 => return bound(e, true, true),
                Some(e) if e.kind == Kind::Arrow => {}
                _ => return Ids::new(),
            },
            Gesture::Point { id, index, .. } => {
                return self
                    .ed
                    .get(id)
                    .map(|e| bound(e, *index == 0, *index + 1 == e.points.len()))
                    .unwrap_or_default();
            }
            Gesture::None if matches!(self.tool, Tool::Arrow | Tool::Text) => {}
            _ => return Ids::new(),
        }
        // not under a panel or a dialog
        let over = self.dialog.is_none() && self.canvas.hovered && self.canvas.editing.is_none();
        let Some(p) = self.canvas.pointer.filter(|_| over) else { return Ids::new() };
        let (p, m) = (self.canvas.to_scene(p), ctx.input(|i| i.modifiers));
        let target = if self.tool == Tool::Text {
            // of an arrow it's the label that's written in
            self.text_target(p, m).and_then(|t| match t {
                TextTarget::Element(id) => Some(id).filter(|id| self.ed.get(id).is_some_and(|e| e.kind != Kind::Arrow)),
                // that has a dot
                TextTarget::End(..) => None,
            })
        } else if !self.binds(m) {
            None
        } else {
            self.ed.bind_target(self.snap(p), self.canvas.bind_reach(), "")
        };
        target.into_iter().collect()
    }

    /// The middles of sides to show for the arrow's end at the mouse, and the one
    /// it's drawn to.
    pub fn midpoint_dots(&self, ctx: &egui::Context) -> (Vec<Pt>, Option<Pt>) {
        let none = (vec![], None);
        if matches!(self.canvas.gesture, Gesture::None) && self.tool == Tool::Text {
            let over = self.dialog.is_none() && self.canvas.hovered && self.canvas.editing.is_none();
            let p = self.canvas.pointer.filter(|_| over).map(|p| self.canvas.to_scene(p));
            let end = p.and_then(|p| self.text_target(p, ctx.input(|i| i.modifiers)));
            let Some(TextTarget::End(id, start)) = end else { return none };
            let pts = self.ed.get(&id).map(|e| global_points(e)).unwrap_or_default();
            return (vec![], if start { pts.first() } else { pts.last() }.copied());
        }
        let (id, start) = match &self.canvas.gesture {
            Gesture::None if self.tool == Tool::Arrow => (None, true),
            Gesture::Create { id, .. } | Gesture::Points { id, .. } => (Some(id), false),
            Gesture::Point { id, index, .. } => (Some(id), *index == 0),
            _ => return none,
        };
        let arrow = id.and_then(|id| self.ed.get(id));
        if id.is_some() && arrow.is_none_or(|e| e.kind != Kind::Arrow) {
            return none;
        }
        let m = ctx.input(|i| i.modifiers);
        let Some(p) = self.canvas.pointer.map(|p| self.canvas.to_scene(p)) else { return none };
        let Some(how) = self.attach(m, p).filter(|a| a.midpoints && a.mouse.is_none()) else { return none };
        // it's among the highlighted ones, which takes care of when there's nothing to show
        let lit = self.highlighted(ctx);
        let target = self.ed.bind_target(p, how.reach, id.map_or("", |i| i)).filter(|t| lit.contains(t));
        let Some(shape) = target.and_then(|t| self.ed.get(&t)) else { return none };
        let inside = arrow.is_some_and(|a| {
            let end = if start { &a.start_binding } else { &a.end_binding };
            end.as_ref().is_some_and(|b| b.mode == "inside")
        });
        if inside {
            return none;
        }
        let elbow = arrow.map_or(self.ed.style.arrow == ArrowType::Elbow, |a| a.is_elbow());
        let snapped = snap_midpoint(shape, p, how.reach, elbow);
        let mut dots = midpoints(shape);
        if !elbow {
            // only the closest, and only from outside
            let near = (how.reach + shape.stroke_width / 2.0) * 2.0;
            dots.sort_by(|a, b| dist(*a, p).total_cmp(&dist(*b, p)));
            dots.truncate(1);
            dots.retain(|d| dist(*d, p) <= near && !encloses(shape, p));
        }
        dots.retain(|d| snapped != Some(*d));
        (dots, snapped)
    }

    /// What's in line with what.
    pub fn guides(&self, ctx: &egui::Context) -> Vec<Guide> {
        if !matches!(self.canvas.gesture, Gesture::None) {
            return self.canvas.guides.clone();
        }
        let over = self.dialog.is_none() && self.canvas.hovered && self.canvas.editing.is_none();
        let p = self.canvas.pointer.filter(|_| over).map(|p| self.canvas.to_scene(p));
        p.map(|p| self.pointer_guides(p, ctx.input(|i| i.modifiers)).1).unwrap_or_default()
    }

    /// The points of the only line that's selected.
    fn paint_points(&self, painter: &egui::Painter, e: &Element) {
        let color = |c: &str, alpha: f32| {
            let c = color::resolve(c, self.prefs.dark);
            Color32::from_rgb(c.0, c.1, c.2).gamma_multiply(alpha)
        };
        let screen = |p: Pt| self.canvas.to_screen(p);
        let ring = Stroke::new(1.0, color("#5e5ad8", 1.0));
        let pts = global_points(e);
        let editing = self.line_editing();
        let radius = if editing.is_some() { POINT } else { POINT / 2.0 } as f32;
        let chosen = |i: usize| editing.is_some_and(|l| l.points.contains(&i));
        let last = pts.len() - 1;
        let polygon = e.extra.get("polygon").is_some_and(|p| p.as_bool() == Some(true));
        for (i, p) in pts.iter().enumerate() {
            if e.is_elbow() && i != 0 && i != last {
                continue;
            }
            // one on top of another is a ring around it
            let below = if i == last { pts[0] } else { pts[i.max(1) - 1] };
            let covers = i > 0 && !(i == last && polygon) && dist(*p, below) <= self.canvas.px(2.0);
            let on = chosen(i) || polygon && i == last && chosen(0);
            let fill = match (on, covers) {
                (true, _) => color("#8683e2", 0.9),
                (_, true) => Color32::TRANSPARENT,
                _ => color("#ffffff", 0.9),
            };
            let larger = if !covers { 1.0 } else if editing.is_some() { 1.5 } else { 2.0 };
            painter.circle(screen(*p), radius * larger, fill, ring);
        }
        for (_, p) in self.middles(e, &pts) {
            painter.circle_filled(screen(p), POINT as f32 / 2.0, color("#b197fc", 0.7));
        }
        // what a click would take
        let over = matches!(self.canvas.gesture, Gesture::None) && self.tool == Tool::Select && self.dialog.is_none();
        let lit = self.canvas.pointer.filter(|_| over && self.canvas.hovered).and_then(|p| match self.target(self.canvas.to_scene(p)) {
            Target::Point(_, i) => pts.get(i).copied().filter(|_| !chosen(i)),
            Target::Middle(_, i) => Some(self.middle(e, i - 1, &pts)),
            _ => None,
        });
        if let Some(p) = lit {
            painter.circle_filled(screen(p), POINT as f32, color("#6965db", 0.4));
        }
    }

    /// Thick corners, and a mark at each side.
    fn paint_crop(&self, painter: &egui::Painter, b: Bounds, a: f64) {
        let stroke = Stroke::new(3.0, crate::ui::accent(self.prefs.dark));
        let long = [self.canvas.px(20.0).min(b.width() / 4.0), self.canvas.px(20.0).min(b.height() / 4.0)];
        let screen = |p: Pt| self.canvas.to_screen(rotate(p, b.center(), a));
        for h in Handle::ALL {
            let (at, (x, y)) = (h.at(b), h.dir());
            let (dx, dy) = ([long[0], 0.0], [0.0, long[1]]);
            let line = match (x, y) {
                (0, _) => vec![sub(at, mul(dx, 0.5)), add(at, mul(dx, 0.5))],
                (_, 0) => vec![sub(at, mul(dy, 0.5)), add(at, mul(dy, 0.5))],
                _ => vec![sub(at, mul(dx, x as f64)), at, sub(at, mul(dy, y as f64))],
            };
            painter.add(Paint::line(line.into_iter().map(screen).collect(), stroke));
        }
    }

    fn paint_guides(&self, painter: &egui::Painter) {
        // only the marks without the lines in zen mode, and larger
        let zen = self.prefs.zen;
        let red = match (self.prefs.dark, zen) {
            (false, _) => Color32::from_rgb(0xff, 0x6b, 0x6b),
            (true, false) => Color32::from_rgb(0xff, 0x90, 0x90),
            (true, true) => Color32::from_rgb(0xda, 0x5b, 0x5b),
        };
        let k = if zen { 1.5 } else { 1.0 };
        let mark = |a: Pos2, b: Pos2| {
            painter.line_segment([a, b], Stroke::new(k, red));
        };
        let line = |a: Pos2, b: Pos2| {
            if !zen {
                mark(a, b);
            }
        };
        let cross = |p: Pos2| {
            mark(p - vec2(2.0, 2.0) * k, p + vec2(2.0, 2.0) * k);
            mark(p - vec2(2.0, -2.0) * k, p + vec2(2.0, -2.0) * k);
        };
        for g in self.guides(painter.ctx()) {
            match g {
                Guide::Points(pts) => {
                    let pts: Vec<_> = pts.into_iter().map(|p| self.canvas.to_screen(p)).collect();
                    line(pts[0], pts[pts.len() - 1]);
                    pts.into_iter().for_each(cross);
                }
                Guide::Pointer(p, q) => {
                    cross(self.canvas.to_screen(p));
                    line(self.canvas.to_screen(p), self.canvas.to_screen(q));
                }
                // |---||---|
                Guide::Gap(a, b, axis) => {
                    let (a, b) = (self.canvas.to_screen(a), self.canvas.to_screen(b));
                    let (along, across) = if axis == 0 { (vec2(1.0, 0.0), vec2(0.0, 1.0)) } else { (vec2(0.0, 1.0), vec2(1.0, 0.0)) };
                    let middle = a + (b - a) / 2.0;
                    for p in [middle - along * 2.0, middle + along * 2.0] {
                        mark(p - across * 4.0, p + across * 4.0);
                    }
                    for p in [a, b] {
                        line(p - across * 8.0, p + across * 8.0);
                    }
                    line(a, b);
                }
            }
        }
    }

    fn paint_overlays(&self, painter: &egui::Painter) {
        let accent = crate::ui::accent(self.prefs.dark);
        let fill = if self.prefs.dark { Color32::from_rgb(0x12, 0x12, 0x12) } else { Color32::WHITE };
        let screen = |p: Pt| self.canvas.to_screen(p);
        let outline = |b: Bounds, a: f64, stroke: Stroke| {
            let pts: Vec<_> = b.corners().map(|p| screen(rotate(p, b.center(), a))).to_vec();
            painter.add(Paint::closed_line(pts, stroke));
        };

        // around a text, with some room
        let text_box = |b: Bounds, a: f64| {
            let b = b.expand(self.canvas.px(TEXT_BOX));
            let mut pts: Vec<_> = b.corners().map(|p| screen(rotate(p, b.center(), a))).to_vec();
            pts.push(pts[0]);
            painter.extend(Paint::dashed_line(&pts, Stroke::new(1.0, accent.gamma_multiply(0.5)), 6.0, 4.0));
        };

        let blue = if self.prefs.dark { Color32::from_rgb(104, 182, 240) } else { Color32::from_rgb(106, 189, 252) };
        for e in self.highlighted(painter.ctx()).iter().filter_map(|id| self.ed.get(id)) {
            let c = shape::center(e);
            if e.kind == Kind::Text && self.tool == Tool::Text {
                text_box(shape::unrotated_bounds(e), e.angle);
                continue;
            }
            let pts = shape::visible_outline(e).into_iter().map(|p| screen(rotate(add(p, [e.x, e.y]), c, e.angle))).collect();
            let clip = e.frame_id.as_ref().and_then(|f| self.ed.get(f)).map_or(painter.clip_rect(), |f| {
                self.canvas.rect_to_screen(shape::unrotated_bounds(f)).intersect(painter.clip_rect())
            });
            let width = e.stroke_width.clamp(1.75, 4.0) as f32;
            painter.with_clip_rect(clip).add(Paint::closed_line(pts, Stroke::new(width, blue)));
        }

        let (dots, snapped) = self.midpoint_dots(painter.ctx());
        let grey = if self.prefs.dark {
            Color32::from_rgba_unmultiplied(237, 237, 237, 204)
        } else {
            Color32::from_rgba_unmultiplied(65, 65, 65, 128)
        };
        for p in dots {
            painter.circle_filled(screen(p), 4.0, grey);
        }
        if let Some(p) = snapped {
            painter.circle_filled(screen(p), 4.0, blue);
        }

        self.paint_found(painter);
        self.paint_guides(painter);

        let hide = matches!(
            self.canvas.gesture,
            Gesture::Create { .. } | Gesture::Points { .. } | Gesture::Draw { .. } | Gesture::Rotate { .. }
        );
        if !hide && !self.ed.selected.is_empty() && self.canvas.editing.is_none() {
            let selection = self.ed.selection();
            if selection.len() > 1 {
                for e in &selection {
                    outline(shape::unrotated_bounds(e).expand(self.canvas.px(3.0)), e.angle, Stroke::new(1.0, accent.gamma_multiply(0.6)));
                }
            }
            let line = self.single_line();
            let points_only = self.line_editing().is_some();
            let cropping = self.cropping().is_some();
            if let Some((b, a)) = self.selection_box().filter(|_| cropping && !matches!(self.canvas.gesture, Gesture::Crop { .. })) {
                self.paint_crop(painter, b, a);
            }
            let points_only = points_only || cropping;
            if let Some((b, a)) = self.selection_box()
                && (self.view || !self.box_handles().is_empty())
                && !points_only
            {
                outline(b, a, Stroke::new(1.0, accent));
            }
            for (_, p) in self.box_handles().into_iter().filter(|_| !points_only) {
                let r = Rect::from_center_size(screen(p), vec2(8.0, 8.0));
                painter.rect(r, 2.0, fill, Stroke::new(1.0, accent), egui::StrokeKind::Middle);
            }
            if let Some(p) = self.rotation_handle().filter(|_| !points_only) {
                painter.circle(screen(p), 4.5, fill, Stroke::new(1.0, accent));
            }
            if let Some(e) = line.filter(|_| !self.view) {
                self.paint_points(painter, &e);
            }
        }

        // texts of a set width show it while they're written in
        let edited = self.canvas.editing.as_ref().and_then(|t| self.ed.get(&t.id));
        if let Some(e) = edited.filter(|e| e.auto_resize == Some(false) && e.container_id.is_none()) {
            text_box(shape::unrotated_bounds(e), 0.0);
        }
        if let Some((_, a, b)) = self.width_handle().filter(|_| !hide) {
            painter.line_segment([screen(a), screen(b)], Stroke::new(1.5, accent.gamma_multiply(0.5)));
        }

        match &self.canvas.gesture {
            Gesture::Marquee { start, end, .. } if start != end => {
                let r = Rect::from_two_pos(screen(*start), screen(*end));
                painter.rect(r, 0.0, accent.gamma_multiply(0.08), Stroke::new(1.0, accent), egui::StrokeKind::Middle);
            }
            Gesture::Slice(s) => {
                if let Some((text, at)) = self.slice_note(s) {
                    let ink = if self.prefs.dark { Color32::from_gray(0x1e) } else { Color32::WHITE };
                    let text = painter.layout_no_wrap(text, egui::FontId::proportional(12.0), ink);
                    let r = Rect::from_center_size(screen(at), text.size() + vec2(10.0, 4.0));
                    painter.rect_filled(r, 4.0, accent);
                    painter.galley(r.min + vec2(5.0, 2.0), text, ink);
                }
            }
            Gesture::TextBox { start, end } => {
                if let Some(b) = self.dragged_text(*start, *end) {
                    text_box(b, 0.0);
                }
            }
            Gesture::Erase { trail, .. } => {
                let color = if self.prefs.dark { Color32::from_white_alpha(51) } else { Color32::from_black_alpha(51) };
                self.paint_trail(painter, trail, &trail::ERASER, color);
            }
            Gesture::Lasso { line, .. } if line.len() > 2 => {
                let mut pts: Vec<Pos2> = line.iter().map(|p| screen(*p)).collect();
                pts.push(pts[0]);
                self.paint_area(painter, &pts, accent.gamma_multiply(0.05));
                // dashes that go around, closing the line
                let march = (self.canvas.time / 0.3).fract() as f32 * 14.0;
                painter.extend(Paint::dashed_line_with_offset(&pts, Stroke::new(1.5, accent), &[7.0], &[7.0], 14.0 - march));
                painter.ctx().request_repaint();
            }
            Gesture::Sketch { line, .. } => {
                let ink = if self.prefs.dark { Color32::from_white_alpha(51) } else { Color32::from_black_alpha(51) };
                let width = stroke_width(&Kind::Line, self.ed.style.width) * 0.65 * self.canvas.zoom;
                let pts = line.iter().map(|p| screen(*p)).collect();
                painter.add(Paint::line(pts, Stroke::new(width.clamp(1.25, 4.0) as f32, ink)));
            }
            _ => {}
        }

        if self.ed.elements().is_empty() && !self.canvas.busy() && !self.prefs.zen && !self.view {
            let c = self.canvas.rect.center();
            let grey = Color32::from_gray(if self.prefs.dark { 110 } else { 160 });
            let big = egui::FontId::new(28.0, egui::FontFamily::Name("5".into()));
            let small = egui::FontId::new(18.0, egui::FontFamily::Name("5".into()));
            painter.text(c - vec2(0.0, 24.0), egui::Align2::CENTER_CENTER, t("welcomeScreen.defaults.toolbarHint", "Pick a tool & Start drawing!"), big, grey);
            painter.text(
                c + vec2(0.0, 16.0),
                egui::Align2::CENTER_CENTER,
                t("app.drop_hint", "Or drop an .excalidraw file or an image here"),
                small,
                grey,
            );
            icons::paint(painter, Rect::from_center_size(c - vec2(0.0, 78.0), vec2(40.0, 40.0)), icons::PENCIL, grey, 1.5);
        }
    }

    /// Fills any polygon, with horizontal strips.
    fn paint_area(&self, painter: &egui::Painter, pts: &[Pos2], color: Color32) {
        let clip = painter.clip_rect();
        let mut mesh = egui::Mesh::default();
        let mut y = pts.iter().map(|p| p.y).fold(f32::INFINITY, f32::min).max(clip.top()).floor();
        let end = pts.iter().map(|p| p.y).fold(f32::NEG_INFINITY, f32::max).min(clip.bottom());
        while y < end {
            let at = y + 0.5;
            let mut crossings: Vec<(f32, i32)> = pts
                .windows(2)
                .filter(|w| (w[0].y <= at) != (w[1].y <= at))
                .map(|w| {
                    let x = w[0].x + (at - w[0].y) / (w[1].y - w[0].y) * (w[1].x - w[0].x);
                    (x, if w[0].y < w[1].y { 1 } else { -1 })
                })
                .collect();
            crossings.sort_by(|a, b| a.0.total_cmp(&b.0));
            let mut around = 0;
            for w in crossings.windows(2) {
                around += w[0].1;
                if around != 0 {
                    mesh.add_colored_rect(Rect::from_min_max(pos2(w[0].0, y), pos2(w[1].0, y + 1.0)), color);
                }
            }
            y += 1.0;
        }
        painter.add(Paint::mesh(mesh));
    }

    /// A trail up to the mouse, and what's left of it the next moment.
    fn paint_trail(&self, painter: &egui::Painter, t: &Trail, look: &trail::Look, color: Color32) {
        let now = self.canvas.time;
        if !t.fades(now, look) {
            return;
        }
        let line = t.line(now, look, self.canvas.pointer, |p| self.canvas.to_screen(p));
        painter.add(Paint::mesh(trail::paint(&line, color, painter.clip_rect(), painter.pixels_per_point())));
        painter.ctx().request_repaint();
    }

    /// The laser pointer and its trails, which get thinner towards their ends and
    /// vanish after the time the user likes.
    fn paint_beams(&mut self, painter: &egui::Painter) {
        let now = self.canvas.time;
        let look = trail::laser(self.prefs.laser_time());
        // the same in dark mode, like the picker shows it
        let c = color::resolve(self.prefs.laser_color(), false);
        let color = Color32::from_rgb(c.0, c.1, c.2);
        self.canvas.beams.retain_mut(|b| b.fade(now, &look));
        for b in &self.canvas.beams {
            self.paint_trail(painter, b, &look, color);
        }
        if self.tool == Tool::Laser
            && let Some(p) = self.canvas.pointer.filter(|_| self.canvas.hovered)
        {
            painter.circle(p, 4.0, color, Stroke::new(1.5, Color32::WHITE));
        }
    }

    // ---------------------------------------------------------- text editing

    fn show_text_editor(&mut self, ui: &mut egui::Ui) {
        let Some(t) = &self.canvas.editing else { return };
        let Some(e) = self.ed.get(&t.id).cloned() else {
            self.canvas.editing = None;
            return;
        };
        if e.kind == Kind::Frame {
            return self.show_name_editor(ui, &e);
        }
        let zoom = self.canvas.zoom;
        let (font, size, lh) = (e.font(), e.size(), e.line_height());
        let container = e.container_id.as_ref().and_then(|c| self.ed.get(c)).cloned();
        let align = match e.text_align.as_deref() {
            Some("center") => egui::Align::Center,
            Some("right") => egui::Align::RIGHT,
            _ => egui::Align::LEFT,
        };
        // the width lines wrap at, in the scene
        let limit = match &container {
            Some(c) => Some(label_width(c, size)),
            None if e.auto_resize == Some(false) => Some(e.width),
            None => None,
        };
        // the same lines as when it's done
        let shown = |s: &str| match limit {
            _ if s == e.source_text() => e.shown_text().to_string(),
            Some(w) => text::wrap(font, size, s, w),
            None => s.into(),
        };
        let (tw, th) = text::measure(font, size, lh, &shown(&t.text));
        // a bit wider than the text, for the cursor and what's typed next
        let slack = size;
        let width = limit.unwrap_or(tw + slack);
        let (x, y) = match &container {
            Some(_) => {
                let at = shape::center(&e);
                // the lines are aligned within the shape, not within the text
                let middle = match &container {
                    Some(c) if c.kind != Kind::Arrow && c.angle == 0.0 => shape::center(c)[0],
                    _ => at[0],
                };
                (middle - width / 2.0, at[1] - th / 2.0)
            }
            None => match align {
                egui::Align::Center => (e.x + e.width / 2.0 - width / 2.0, e.y),
                egui::Align::RIGHT => (e.x + e.width - width, e.y),
                _ => (e.x, e.y),
            },
        };
        let at = self.canvas.to_screen([x, y]);
        let rect = Rect::from_min_size(at, vec2((width * zoom) as f32, (th * zoom) as f32));
        let rgba = color::resolve(&e.stroke_color, self.prefs.dark);
        let mixed = typing::is_mixed(&e).then(|| typing::Lines::new(&e));
        // it's drawn with the others then
        let color = if mixed.is_some() { Color32::TRANSPARENT } else { Color32::from_rgba_unmultiplied(rgba.0, rgba.1, rgba.2, rgba.3) };
        let format = egui::TextFormat {
            font_id: egui::FontId::new((size * zoom) as f32, crate::ui::text_font(ui.ctx(), font)),
            line_height: Some((size * lh * zoom) as f32),
            color,
            ..Default::default()
        };
        let mut layouter = |ui: &egui::Ui, buf: &dyn egui::TextBuffer, _: f32| {
            let job = |s: &str, whole: bool| {
                let mut job = egui::text::LayoutJob::single_section(s.to_owned(), format.clone());
                job.halign = align;
                // or a space wouldn't move the cursor until something follows it
                job.keep_trailing_whitespace = whole;
                job
            };
            let source = buf.as_str();
            let lines = typing::broken(source, &shown(source));
            let last = lines.len() - 1;
            // egui would break them elsewhere, as its letters aren't exactly as wide
            let rows: Vec<_> =
                lines.iter().enumerate().map(|(i, (l, typed))| ui.fonts_mut(|f| f.layout_job(job(l, *typed || i == last)))).collect();
            let mut all = egui::Galley::concat(Arc::new(job(source, true)), &rows, ui.pixels_per_point());
            for (row, (_, typed)) in all.rows.iter_mut().zip(&lines) {
                row.ends_with_newline = *typed;
            }
            Arc::new(all)
        };
        let id = ui.scope_id().with(("text", &t.id));
        let to_text = {
            let (view, scroll, x, y) = (self.canvas.rect.min, self.canvas.scroll, e.x, e.y);
            move |p: Pos2| [scroll[0] + (p.x - view.x) as f64 / zoom - x, scroll[1] + (p.y - view.y) as f64 / zoom - y]
        };
        let origin = self.canvas.to_screen([e.x, e.y]);
        let t = self.canvas.editing.as_mut().expect("checked above");
        let before = t.text.clone();
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect));
        child.set_clip_rect(self.canvas.rect);
        if let Some(lines) = &mixed {
            let v = child.visuals_mut();
            (v.selection.bg_fill, v.selection.stroke.color) = (Color32::TRANSPARENT, Color32::TRANSPARENT);
            (v.text_cursor.stroke.color, v.text_cursor.preview) = (Color32::TRANSPARENT, false);
            t.hand.paint(ui, id, lines, &ui.painter_at(self.canvas.rect), origin, zoom);
            t.hand.keys(ui, id, lines, |p| rect.contains(p).then(|| to_text(p)));
        }
        let out = egui::TextEdit::multiline(&mut t.text)
            .id(id)
            .frame(egui::Frame::NONE)
            .margin(egui::Margin::ZERO)
            .desired_width(rect.width())
            .desired_rows(1)
            .align(egui::Align2([align, egui::Align::TOP]))
            .clip_text(false)
            .layouter(&mut layouter)
            .show(&mut child);
        t.rect = out.response.rect.union(rect).expand(4.0);
        if let Some(caret) = t.caret.take() {
            place_caret(&out, &t.text, caret, mixed.as_ref().map(|l| |p| l.at(to_text(p))));
        } else if ui.memory(|m| m.focused().is_none()) {
            // letting go of the mouse or using a button in a panel doesn't end typing
            out.response.request_focus();
        }
        if let Some(lines) = &mixed {
            t.hand.mouse(&out, &t.text, |p| lines.at(to_text(p)));
        }
        let done = ui.input(|i| {
            i.key_pressed(egui::Key::Escape) || (i.key_pressed(egui::Key::Enter) && i.modifiers.command)
        });
        let changed = t.text != before;
        let (id, typed) = (t.id.clone(), t.text.clone());
        if done {
            self.canvas.finish_text(&mut self.ed);
            self.tool_done();
        } else if changed {
            // labels grow their container while typing
            self.ed.type_text(&id, &typed);
            // some of it is drawn before what's typed is known
            ui.request_repaint();
        }
    }
}

impl App {
    /// The name of a frame, written where it's shown.
    fn show_name_editor(&mut self, ui: &mut egui::Ui, e: &Element) {
        const PAD: f32 = 6.0;
        let dark = self.prefs.dark;
        let at = self.canvas.rect_to_screen(shape::unrotated_bounds(e)).left_top() - vec2(0.0, 3.0);
        let solid = |c: color::Rgba| Color32::from_rgb(c.0, c.1, c.2);
        let (grey, paper) = (solid(shape::frame_name_color(dark)), solid(color::resolve(self.ed.scene.background(), dark)));
        let font = egui::FontId::proportional(14.0);
        let view = self.canvas.rect;
        let id = ui.scope_id().with(("name", &e.id));
        let Some(t) = &mut self.canvas.editing else { return };
        let size = ui.fonts_mut(|f| f.layout_no_wrap(t.text.clone(), font.clone(), grey)).size();
        // a bit wider than the name, for what's typed next, but not out of the window
        let width = (size.x + 14.0).min(view.right() - PAD - at.x).max(40.0);
        let rect = Rect::from_min_max(at - vec2(0.0, size.y), at + vec2(width, 0.0));
        t.rect = rect.expand(PAD);
        let line = Stroke::new(1.0, crate::ui::accent(dark));
        ui.painter_at(view).rect(t.rect, 4.0, paper, line, egui::StrokeKind::Inside);
        let before = t.text.clone();
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect));
        child.set_clip_rect(view);
        let out = egui::TextEdit::singleline(&mut t.text)
            .id(id)
            .frame(egui::Frame::NONE)
            .margin(egui::Margin::ZERO)
            .font(font)
            .text_color(grey)
            .desired_width(width)
            .show(&mut child);
        let done = ui.input(|i| i.key_pressed(egui::Key::Escape) || i.key_pressed(egui::Key::Enter));
        if let Some(caret) = t.caret.take() {
            place_caret(&out, &t.text, caret, None::<fn(Pos2) -> usize>);
        } else if !done && ui.memory(|m| m.focused().is_none()) {
            out.response.request_focus();
        }
        if t.text != before {
            let name = t.text.clone();
            self.ed.edit(&e.id, |e| e.name = Some(name));
        }
        if done {
            self.canvas.finish_text(&mut self.ed);
        }
    }
}

/// The range of characters from one place in a text to another, where the cursor is.
fn selected(from: usize, to: usize) -> egui::text::CCursorRange {
    egui::text::CCursorRange::two(egui::text::CCursor::new(from), egui::text::CCursor::new(to))
}

fn ends(ctx: &egui::Context, id: egui::Id) -> Option<(usize, usize)> {
    let r = egui::text_edit::TextEditState::load(ctx, id)?.cursor.char_range()?;
    Some((r.secondary.index.into(), r.primary.index.into()))
}

fn select(ctx: &egui::Context, id: egui::Id, from: usize, to: usize) {
    let mut state = egui::text_edit::TextEditState::load(ctx, id).unwrap_or_default();
    state.cursor.set_char_range(Some(selected(from, to)));
    state.store(ctx, id);
}

impl Hand {
    /// The cursor and the selection of a text that's drawn with the others.
    fn paint(&mut self, ui: &egui::Ui, id: egui::Id, lines: &typing::Lines, painter: &egui::Painter, origin: Pos2, zoom: f64) {
        let Some((from, to)) = ends(ui.ctx(), id).filter(|_| ui.memory(|m| m.has_focus(id))) else { return };
        let at = |x: f64, y: f64| origin + vec2((x * zoom) as f32, (y * zoom) as f32);
        for b in lines.areas(from.min(to), from.max(to)) {
            painter.rect_filled(Rect::from_min_max(at(b.x1, b.y1), at(b.x2, b.y2)), 0.0, ui.visuals().selection.bg_fill);
        }
        let [x, y] = lines.cursor(to);
        let cursor = Rect::from_min_max(at(x, y), at(x, y + lines.height));
        let now = ui.input(|i| i.time);
        if self.seen != (from, to) {
            (self.seen, self.since) = ((from, to), now);
        }
        if ui.input(|i| i.focused) {
            egui::text_selection::visuals::paint_text_cursor(ui, painter, cursor, now - self.since);
        }
    }

    /// Keys that go by where things are. `inside` is where a point is in the text.
    fn keys(&mut self, ui: &egui::Ui, id: egui::Id, lines: &typing::Lines, inside: impl Fn(Pos2) -> Option<[f64; 2]>) {
        use egui::{Event, Key};
        let Some((mut from, mut to)) = ends(ui.ctx(), id).filter(|_| ui.memory(|m| m.has_focus(id))) else { return };
        let before = (from, to);
        ui.input_mut(|i| {
            i.events.retain_mut(|event| {
                match event {
                    Event::Key { key, pressed: true, modifiers: m, .. } => {
                        let plain = !m.command && !m.alt;
                        let next = match key {
                            Key::ArrowLeft | Key::ArrowRight => {
                                // the same way as it's read
                                if lines.is_rtl(to) {
                                    *key = if *key == Key::ArrowLeft { Key::ArrowRight } else { Key::ArrowLeft };
                                }
                                None
                            }
                            Key::ArrowUp | Key::ArrowDown if plain => {
                                let x = *self.column.get_or_insert(lines.cursor(to)[0]);
                                to = lines.next(to, x, *key == Key::ArrowDown);
                                if !m.shift {
                                    from = to;
                                }
                                return false;
                            }
                            Key::Home | Key::End if plain => Some(lines.end(to, *key == Key::End)),
                            _ => None,
                        };
                        self.column = None;
                        if let Some(n) = next {
                            to = n;
                            if !m.shift {
                                from = to;
                            }
                        }
                        next.is_none()
                    }
                    Event::MiddleClickPaste { pos, text } => {
                        if let Some(p) = inside(*pos) {
                            to = lines.at(p);
                            from = to;
                            *event = Event::Paste(std::mem::take(text));
                        }
                        true
                    }
                    Event::Text(_) | Event::Paste(_) | Event::PointerButton { .. } => {
                        self.column = None;
                        true
                    }
                    _ => true,
                }
            })
        });
        if (from, to) != before {
            select(ui.ctx(), id, from, to);
        }
    }

    /// What the mouse selects. egui chose something too, but by its own lines.
    fn mouse(&mut self, out: &egui::text_edit::TextEditOutput, text: &str, at: impl Fn(Pos2) -> usize) {
        let (ctx, id) = (&out.response.ctx, out.response.id);
        let (pressed, down, now, shift) =
            ctx.input(|i| (i.pointer.primary_pressed(), i.pointer.primary_down(), i.time, i.modifiers.shift));
        if let Some(pos) = out.response.interact_pointer_pos() {
            if pressed {
                let again = self.press.is_some_and(|(t, q)| now - t < 0.4 && q.distance(pos) < 6.0);
                self.clicks = if again { self.clicks + 1 } else { 1 };
                self.press = Some((now, pos));
            }
            let (p, clicks) = (at(pos), self.clicks);
            // letters, words or whole lines
            let part = |p: usize| match clicks {
                0 | 1 => (p, p),
                2 => word_at(text, p),
                _ => line_at(text, p),
            };
            if pressed && out.response.hovered() {
                self.held = Some(if shift { (self.seen.0, self.seen.0) } else { part(p) });
            }
            if let Some((a, b)) = self.held {
                let (c, d) = part(p);
                if c < a { select(ctx, id, b, c) } else { select(ctx, id, a, b.max(d)) }
            }
        }
        if !down {
            self.held = None;
        }
        if ends(ctx, id).is_some_and(|e| e != self.seen) {
            ctx.request_repaint();
        }
    }
}

/// Puts the cursor somewhere in a text that's written in. `at` finds the place, if egui can't.
fn place_caret(out: &egui::text_edit::TextEditOutput, text: &str, caret: Caret, at: Option<impl Fn(Pos2) -> usize>) {
    use egui::text::{CCursor, CCursorRange};
    out.response.request_focus();
    let at = |p: Pos2| at.as_ref().map_or_else(|| out.galley.cursor_from_pos(p - out.galley_pos), |f| CCursor::new(f(p)));
    let end = CCursor::new(text.chars().count());
    let range = match caret {
        Caret::All => CCursorRange::two(CCursor::new(0), end),
        Caret::End => CCursorRange::one(end),
        Caret::At(p) => CCursorRange::one(at(p)),
        Caret::Word(p) => {
            let (from, to) = word_at(text, at(p).index.into());
            selected(from, to)
        }
    };
    let mut state = out.state.clone();
    state.cursor.set_char_range(Some(range));
    state.store(&out.response.ctx, out.response.id);
}

/// The word around a position in a text.
fn word_at(text: &str, at: usize) -> (usize, usize) {
    // the marks on letters too
    around(text, at, |c| c.is_alphanumeric() || *c == '_' || unicode_bidi::bidi_class(*c) == unicode_bidi::BidiClass::NSM)
}

fn line_at(text: &str, at: usize) -> (usize, usize) {
    around(text, at, |c| *c != '\n')
}

fn around(text: &str, at: usize, part: impl Fn(&char) -> bool) -> (usize, usize) {
    let chars: Vec<char> = text.chars().collect();
    let i = at.min(chars.len());
    let part = |c: &&char| part(c);
    let start = i - chars[..i].iter().rev().take_while(part).count();
    let end = i + chars[i..].iter().take_while(part).count();
    (start, end)
}

fn same_hole(a: Option<Bounds>, b: Option<Bounds>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(a), Some(b)) => {
            [(a.x1, b.x1), (a.y1, b.y1), (a.x2, b.x2), (a.y2, b.y2)].iter().all(|(p, q)| (p - q).abs() < 0.01)
        }
        _ => false,
    }
}

/// Whether two versions of an element differ in nothing but their position and
/// properties that don't show.
fn looks_same(a: &Element, b: &Element) -> bool {
    a.kind == b.kind
        && (a.width, a.height, a.angle) == (b.width, b.height, b.angle)
        && a.stroke_color == b.stroke_color
        && a.background_color == b.background_color
        && a.fill_style == b.fill_style
        && a.stroke_width == b.stroke_width
        && a.stroke_style == b.stroke_style
        && a.roughness == b.roughness
        && a.roundness == b.roundness
        && a.seed == b.seed
        && a.points == b.points
        && a.text == b.text
        && a.font_size == b.font_size
        && a.font_family == b.font_family
        && a.text_align == b.text_align
        && a.direction() == b.direction()
        && a.line_height == b.line_height
        && a.start_arrowhead == b.start_arrowhead
        && a.end_arrowhead == b.end_arrowhead
        && a.elbowed == b.elbowed
        && a.pressures == b.pressures
        && a.simulate_pressure == b.simulate_pressure
        && a.stroke_options == b.stroke_options
        && a.file_id == b.file_id
        && a.scale == b.scale
        && a.crop == b.crop
        && a.arc == b.arc
        && a.name == b.name
        && a.link == b.link
        && a.created() == b.created()
}
