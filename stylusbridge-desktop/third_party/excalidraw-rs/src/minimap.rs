//! All of the drawing at a small size, with the part of it that's in the window. Works like the original's.

use crate::app::App;
use crate::geom::*;
use crate::model::{Element, Kind};
use crate::ui::{accent, island};
use crate::{lang::t, shape};
use egui::{Color32, Pos2, Rect, Sense, Shape, Stroke, Ui, Vec2, vec2};

pub const SIZE: Vec2 = vec2(200.0, 140.0);
/// There's no room for it in windows that aren't this high.
pub const MIN_HEIGHT: f32 = 500.0;
const PADDING: f32 = 8.0;
/// Lines are drawn with this many points at most.
const POINTS: usize = 24;

/// Where the drawing is on the map.
#[derive(Clone, Copy)]
struct Fitted {
    scale: f64,
    /// The middle of what's shown.
    center: Pt,
    middle: Pos2,
}

impl Fitted {
    fn new(b: Bounds, r: Rect) -> Self {
        let room = r.shrink(PADDING).size();
        let scale = (room.x as f64 / b.width().max(1.0)).min(room.y as f64 / b.height().max(1.0));
        Fitted { scale, center: b.center(), middle: r.center() }
    }

    fn to_map(self, p: Pt) -> Pos2 {
        let d = sub(p, self.center);
        self.middle + vec2((d[0] * self.scale) as f32, (d[1] * self.scale) as f32)
    }

    fn to_scene(self, p: Pos2) -> Pt {
        let d = p - self.middle;
        add(self.center, [d.x as f64 / self.scale, d.y as f64 / self.scale])
    }

    /// The window's part, never too small to be seen.
    fn view(self, b: Bounds) -> Rect {
        let size = vec2((b.width() * self.scale) as f32, (b.height() * self.scale) as f32);
        Rect::from_center_size(self.to_map(b.center()), size.max(Vec2::splat(6.0)))
    }
}

/// The window's part is being moved.
struct Drag {
    /// As it was at first. The map changes when the part is moved off the drawing, and going by
    /// that would make it move by itself.
    fitted: Fitted,
    /// From the part's corner to the mouse, in the drawing.
    offset: Pt,
    /// It isn't moved further than this.
    limits: Bounds,
    /// How far it went while the mouse was held outside of the map.
    pan: Pt,
}

#[derive(Default)]
pub struct Minimap {
    drag: Option<Drag>,
}

fn is_line(e: &Element) -> bool {
    matches!(e.kind, Kind::Line | Kind::Arrow | Kind::Freedraw)
}

/// A few of its points, where they are in the drawing.
fn line_points(e: &Element) -> Vec<Pt> {
    let n = e.points.len().min(POINTS);
    let step = if n > 1 { (e.points.len() - 1) as f64 / (n - 1) as f64 } else { 0.0 };
    let c = shape::center(e);
    (0..n).map(|i| rotate(add(e.points[(i as f64 * step).round() as usize], [e.x, e.y]), c, e.angle)).collect()
}

fn paint(painter: &egui::Painter, e: &Element, map: Fitted, color: Color32) {
    if is_line(e) {
        let mut pts: Vec<Pos2> = line_points(e).into_iter().map(|p| map.to_map(p)).collect();
        if pts.len() == 1 {
            pts.push(pts[0] + vec2(1.0, 0.0));
        }
        painter.add(Shape::line(pts, Stroke::new(1.25, color)));
        return;
    }
    let size = vec2((e.width.abs() * map.scale) as f32, (e.height.abs() * map.scale) as f32).max(Vec2::splat(1.5));
    let r = Rect::from_center_size(map.to_map(shape::center(e)), size);
    let frame = e.kind == Kind::Frame;
    if e.angle == 0.0 && !frame {
        painter.rect_filled(r, 0.0, color);
        return;
    }
    let turn = egui::emath::Rot2::from_angle(e.angle as f32);
    let corners = [r.left_top(), r.right_top(), r.right_bottom(), r.left_bottom()].map(|p| r.center() + turn * (p - r.center()));
    // what's in a frame is to be seen
    painter.add(if frame {
        Shape::closed_line(corners.to_vec(), Stroke::new(1.25, color))
    } else {
        Shape::convex_polygon(corners.to_vec(), color, Stroke::NONE)
    });
}

/// Keeps `v` within the limits, without what took it past them.
fn keep(v: f64, min: f64, max: f64, pan: &mut f64) -> f64 {
    let kept = v.min(max).max(min);
    let excess = v - kept;
    if excess * *pan > 0.0 {
        *pan -= pan.signum() * pan.abs().min(excess.abs());
    }
    kept
}

impl App {
    /// Whether it's on the screen now.
    pub fn shows_minimap(&self) -> bool {
        self.prefs.minimap && !self.prefs.zen && self.fits_minimap()
    }

    /// Whether the window is high enough for it.
    pub fn fits_minimap(&self) -> bool {
        self.canvas.rect.height() >= MIN_HEIGHT
    }

    /// Labels are where what they're on is.
    fn on_map(&self) -> impl Iterator<Item = &Element> {
        self.ed.elements().iter().map(|e| &**e).filter(|e| e.container_id.is_none())
    }

    pub fn show_minimap(&mut self, ui: &mut Ui) {
        island(ui).inner_margin(0).show(ui, |ui| {
            let (r, resp) = ui.allocate_exact_size(SIZE, Sense::click_and_drag());
            resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, t("labels.minimap", "Minimap")));
            let content = self.on_map().fold(Bounds::EMPTY, |b, e| b.union(shape::scene_bounds(e)));
            let fitted = Fitted::new(content.union(self.canvas.seen()), r);
            self.drag_minimap(ui, r, &resp, fitted, content);

            let painter = ui.painter().with_clip_rect(r);
            let dark = ui.visuals().dark_mode;
            let grey = Color32::from_gray(if dark { 0x5c } else { 0xb8 });
            for e in self.on_map() {
                paint(&painter, e, fitted, grey);
            }
            // what's in it shows through, unless it's so small that it would get lost
            let view = fitted.view(self.canvas.seen());
            let part = (view.width() / SIZE.x).max(view.height() / SIZE.y);
            let through = ((part - 0.05) / 0.07).clamp(0.0, 1.0);
            painter.rect_filled(view, 2.0, accent(dark).gamma_multiply(1.0 - 0.75 * through));
        });
    }

    fn drag_minimap(&mut self, ui: &Ui, r: Rect, resp: &egui::Response, fitted: Fitted, content: Bounds) {
        let (held, at, time) = ui.input(|i| (i.pointer.primary_down(), i.pointer.latest_pos(), i.stable_dt.min(0.1) as f64));
        let seen = self.canvas.seen();
        if !held {
            self.minimap.drag = None;
            // the wheel zooms, wherever the mouse is on the map
            let (scroll, zoom) = ui.input(|i| (i.smooth_scroll_delta().y, i.zoom_delta()));
            if resp.contains_pointer() && (scroll != 0.0 || zoom != 1.0) {
                self.canvas.zoom_seen(zoom as f64 * (scroll as f64 / 200.0).exp());
            }
            return;
        }
        let Some(at) = at else { return };
        if self.minimap.drag.is_none() {
            if !resp.is_pointer_button_down_on() {
                return;
            }
            let corner = [seen.x1, seen.y1];
            let (w, h) = (seen.width(), seen.height());
            // a press beside it brings it there
            let offset = if fitted.view(seen).contains(at) { sub(fitted.to_scene(at), corner) } else { [w / 2.0, h / 2.0] };
            // until the drawing is just out of sight, or as far off as it is already
            let limits = if content.is_empty() {
                seen
            } else {
                seen.union(Bounds { x1: content.x1 - w, y1: content.y1 - h, x2: content.x2 + w, y2: content.y2 + h })
            };
            self.minimap.drag = Some(Drag { fitted, offset, limits, pan: [0.0, 0.0] });
        }
        let Some(d) = &mut self.minimap.drag else { return };
        // it goes on while the mouse is held outside, faster further out
        let speed = |v: f32, min: f32, max: f32| {
            let out = if v < min { v - min } else { (v - max).max(0.0) };
            (out as f64 / 8.0).clamp(-3.0, 3.0)
        };
        let speed = [speed(at.x, r.left(), r.right()), speed(at.y, r.top(), r.bottom())];
        if speed != [0.0, 0.0] {
            d.pan = add(d.pan, [speed[0] * seen.width() * time, speed[1] * seen.height() * time]);
            ui.ctx().request_repaint();
        }
        let to = add(sub(d.fitted.to_scene(at), d.offset), d.pan);
        let x = keep(to[0], d.limits.x1, d.limits.x2 - seen.width(), &mut d.pan[0]);
        let y = keep(to[1], d.limits.y1, d.limits.y2 - seen.height(), &mut d.pan[1]);
        self.canvas.move_by([x - seen.x1, y - seen.y1]);
    }

    /// Where a point of the drawing is on the map that's at `r`.
    pub fn on_minimap(&self, r: Rect, p: Pt) -> Pos2 {
        let content = self.on_map().fold(self.canvas.seen(), |b, e| b.union(shape::scene_bounds(e)));
        Fitted::new(content, r).to_map(p)
    }
}
