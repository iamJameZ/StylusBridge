//! Picking a colour from the canvas, for the background or the stroke.

use crate::app::App;
use crate::color::{self, Rgba};
use crate::geom::*;
use crate::model::*;
use crate::raster::{self, PixelRect};
use crate::shape;
use egui::{Color32, Event, Modifiers, PointerButton, Pos2, Stroke, vec2};

/// While the next click takes a colour.
#[derive(Clone, Copy, PartialEq)]
pub struct Picking {
    pub stroke: bool,
    pressed: bool,
}

impl App {
    pub fn start_picking(&mut self, stroke: bool) {
        if !self.canvas.busy() && !self.view {
            self.switcher = None;
            self.picking = Some(Picking { stroke, pressed: false });
        }
    }

    /// Returns whether there was something to stop.
    pub fn stop_picking(&mut self) -> bool {
        let Some(p) = self.picking.take() else { return false };
        if p.pressed {
            self.take_back();
        }
        true
    }

    /// Undoes what the last colour changed. What was selected before isn't selected again by it.
    fn take_back(&mut self) {
        let selected = std::mem::take(&mut self.ed.selected);
        self.ed.revert();
        self.ed.selected = selected;
    }

    /// Takes what the mouse does instead of the canvas.
    pub fn pick_with(&mut self, event: &Event, over: bool) {
        let Some(mut p) = self.picking else { return };
        match event {
            Event::PointerMoved(pos) => {
                self.canvas.pointer = Some(*pos);
                if p.pressed {
                    self.take_color(p, *pos, self.canvas.held);
                }
            }
            Event::PointerButton { pos, button: PointerButton::Primary, pressed: true, modifiers } if over => {
                p.pressed = true;
                self.picking = Some(p);
                self.take_color(p, *pos, *modifiers);
            }
            Event::PointerButton { pressed: true, .. } => {
                self.stop_picking();
            }
            Event::PointerButton { pos, button: PointerButton::Primary, pressed: false, modifiers } if p.pressed => {
                self.take_color(p, *pos, *modifiers);
                p.pressed = false;
                // with Alt there can be more
                self.picking = modifiers.alt.then_some(p);
            }
            _ => {}
        }
    }

    fn take_color(&mut self, p: Picking, pos: Pos2, m: Modifiers) {
        // where the mouse is over what gets it, it'd take its own colour again and again
        self.take_back();
        let c = self.color_to_take(pos);
        self.set_color(p.stroke != m.alt, &c);
    }

    /// What has to be set to get what's seen at a point.
    fn color_to_take(&self, pos: Pos2) -> String {
        let p = self.canvas.to_scene(pos);
        let seen = self.color_at(p, self.prefs.dark);
        if !self.prefs.dark {
            return Rgba(seen.0, seen.1, seen.2, 255).css();
        }
        let near = |a: Rgba, b: Rgba| a.0.abs_diff(b.0).max(a.1.abs_diff(b.1)).max(a.2.abs_diff(b.2)) <= 2;
        let light = self.color_at(p, false);
        // images aren't darkened, so that what's set has to be another colour
        if near(color::dark_filter(light), seen) { light.css() } else { color::undo_dark_filter(seen).css() }
    }

    /// The colour of the drawing at a point.
    pub fn color_at(&self, p: Pt, dark: bool) -> Rgba {
        let scale = self.canvas.zoom.max(1.0);
        let canvas = self.ed.scene.background().to_string();
        let back = color::resolve(&canvas, dark);
        let mut out = [back.0, back.1, back.2].map(f64::from);
        let cx = crate::app::context(&self.ed, &self.canvas.images, dark);
        for e in self.ed.elements().iter().filter(|e| e.kind != Kind::Frame) {
            if !shape::scene_bounds(e).expand(e.stroke_width * 2.0 + 4.0).contains(p) {
                continue;
            }
            let frame = e.frame_id.as_ref().and_then(|f| self.ed.get(f));
            if frame.is_some_and(|f| !shape::unrotated_bounds(f).contains(p)) {
                continue;
            }
            let label = e.bound_text_id().filter(|_| e.kind == Kind::Arrow).and_then(|t| self.ed.get(t));
            let hole = label.map(|t| shape::unrotated_bounds(t).expand(5.0).translate([-e.x, -e.y]));
            let at = [((p[0] - e.x) * scale).floor() as i64, ((p[1] - e.y) * scale).floor() as i64];
            let region = PixelRect { x: at[0], y: at[1], w: 1, h: 1 };
            let drawing = shape::draw(e, dark, &canvas);
            let Some(px) = raster::render_element(e, &drawing, scale, region, hole, &cx) else { continue };
            let px = px.data();
            let alpha = (e.opacity / 100.0).clamp(0.0, 1.0);
            let cover = px[3] as f64 / 255.0 * alpha;
            for (c, new) in out.iter_mut().zip(px) {
                *c = *c * (1.0 - cover) + *new as f64 * alpha;
            }
        }
        let [r, g, b] = out.map(|v| v.round().clamp(0.0, 255.0) as u8);
        Rgba(r, g, b, 255)
    }

    /// The colour below the mouse, in a circle beside it.
    pub fn paint_sample(&self, painter: &egui::Painter) {
        let Some(pos) = self.canvas.pointer.filter(|_| self.picking.is_some()) else { return };
        let c = self.color_at(self.canvas.to_scene(pos), self.prefs.dark);
        let bright = 0.299 * c.0 as f32 + 0.587 * c.1 as f32 + 0.114 * c.2 as f32;
        let edge = if bright < 128.0 { Color32::WHITE } else { Color32::from_gray(0x22) };
        let free = painter.clip_rect();
        let side = |v: f32, end: f32| if v + 40.0 > end { -20.0 } else { 20.0 };
        let at = pos + vec2(side(pos.x, free.right()), side(pos.y, free.bottom()));
        painter.circle(at, 12.0, Color32::from_rgb(c.0, c.1, c.2), Stroke::new(1.0, edge));
    }
}
