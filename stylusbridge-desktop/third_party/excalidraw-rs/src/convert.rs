//! Changing the type of what's drawn already, with Tab or a small bar below it: rectangles,
//! diamonds and ellipses become each other, and so do lines and arrows.

use crate::app::{App, Tool};
use crate::editor::*;
use crate::geom::*;
use crate::icons;
use crate::lang::t;
use crate::model::*;
use crate::shape;
use crate::text;
use crate::ui::{icon_button, island};
use egui::{Context, vec2};
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Form {
    Rectangle,
    Diamond,
    Ellipse,
    Line,
    Sharp,
    Round,
    Elbow,
}

const SHAPES: [Form; 3] = [Form::Rectangle, Form::Diamond, Form::Ellipse];
const LINES: [Form; 4] = [Form::Line, Form::Sharp, Form::Round, Form::Elbow];

impl Form {
    fn of(e: &Element) -> Option<Form> {
        Some(match e.kind {
            Kind::Rectangle => Form::Rectangle,
            Kind::Diamond => Form::Diamond,
            Kind::Ellipse => Form::Ellipse,
            Kind::Line => Form::Line,
            // others are held by their shapes and texts
            Kind::Arrow if e.start_binding.is_some() || e.end_binding.is_some() || e.bound_text_id().is_some() => return None,
            Kind::Arrow => match arrow_type(e) {
                ArrowType::Sharp => Form::Sharp,
                ArrowType::Round => Form::Round,
                ArrowType::Elbow => Form::Elbow,
            },
            _ => return None,
        })
    }

    fn family(self) -> &'static [Form] {
        if SHAPES.contains(&self) { &SHAPES } else { &LINES }
    }

    fn look(self) -> (&'static str, &'static str) {
        match self {
            Form::Rectangle => (icons::RECTANGLE, t("toolBar.rectangle", "Rectangle")),
            Form::Diamond => (icons::DIAMOND, t("toolBar.diamond", "Diamond")),
            Form::Ellipse => (icons::ELLIPSE, t("toolBar.ellipse", "Ellipse")),
            Form::Line => (icons::LINE, t("toolBar.line", "Line")),
            Form::Sharp => (icons::ARROW_SHARP, t("labels.arrowtype_sharp", "Sharp arrow")),
            Form::Round => (icons::ARROW_ROUND, t("labels.arrowtype_round", "Curved arrow")),
            Form::Elbow => (icons::ARROW_ELBOW, t("labels.arrowtype_elbowed", "Elbow arrow")),
        }
    }
}

/// The bar with the types, and what was there before, to have it back.
#[derive(Default)]
pub struct Switcher {
    /// How large the texts in the shapes were.
    sizes: HashMap<String, f64>,
    lines: HashMap<(String, Form), Element>,
}

/// The largest size up to `size` at which a text fits in a box.
fn fitting(e: &Element, size: f64, w: f64, h: f64) -> f64 {
    let fits = |s: f64| {
        let shown = text::wrap(e.font(), s, e.source_text(), w.max(s));
        let (tw, th) = text::measure(e.font(), s, e.line_height(), &shown);
        tw <= w && th <= h
    };
    let mut s = size;
    while s > 1.0 && !fits(s) {
        s = (s - 1.0).max(1.0);
    }
    s
}

impl App {
    /// Those of the selection that can change, all of one family: shapes rather than lines.
    fn changeable_elements(&self) -> Vec<(String, Form)> {
        let all: Vec<_> = self.ed.selection().iter().filter(|e| !e.locked).filter_map(|e| Some((e.id.clone(), Form::of(e)?))).collect();
        let shapes: Vec<_> = all.iter().filter(|(_, f)| SHAPES.contains(f)).cloned().collect();
        if shapes.is_empty() { all } else { shapes }
    }

    /// Tab: shows the bar, and then goes on to the next type. Returns whether that's possible.
    pub fn switch_shape(&mut self, back: bool) -> bool {
        let all = self.changeable_elements();
        let Some((_, first)) = all.first() else { return false };
        if self.switcher.is_none() {
            self.canvas.line = None;
            self.switcher = Some(Switcher::default());
            return true;
        }
        let family = first.family();
        let n = family.len();
        let at = all.iter().all(|(_, f)| f == first).then(|| family.iter().position(|f| f == first)).flatten();
        let next = match (at, back) {
            (Some(i), false) => (i + 1) % n,
            (Some(i), true) => (i + n - 1) % n,
            (None, false) => 0,
            (None, true) => n - 1,
        };
        self.convert(family[next]);
        true
    }

    /// Makes the selection something else.
    pub fn convert(&mut self, to: Form) {
        let all = self.changeable_elements();
        let mut kept = self.switcher.take().unwrap_or_default();
        for (id, from) in all.into_iter().filter(|(_, f)| *f != to) {
            if SHAPES.contains(&to) {
                self.convert_shape(&id, to, &mut kept);
            } else {
                self.convert_line(&id, from, to, &mut kept);
            }
        }
        self.switcher = Some(kept);
        self.tool = Tool::Select;
    }

    fn convert_shape(&mut self, id: &str, to: Form, kept: &mut Switcher) {
        let kind = match to {
            Form::Rectangle => Kind::Rectangle,
            Form::Diamond => Kind::Diamond,
            _ => Kind::Ellipse,
        };
        let Some(e) = self.ed.get(id).cloned() else { return };
        self.ed.edit(id, |e| {
            if let Some(r) = &mut e.roundness {
                r.kind = if kind == Kind::Rectangle { 3 } else { 2 };
            }
            e.arc = None;
            e.kind = kind.clone();
        });
        // its text gets smaller rather than the shape larger
        if let Some(t) = e.bound_text_id().and_then(|t| self.ed.get(t)).cloned() {
            let size = *kept.sizes.entry(id.into()).or_insert(t.size());
            let size = fitting(&t, size, label_room(&kind, e.width), label_room(&kind, e.height));
            self.ed.edit(&t.id, |t| t.font_size = Some(size));
        }
        self.ed.refresh(&[id.to_string()].into());
    }

    fn convert_line(&mut self, id: &str, from: Form, to: Form, kept: &mut Switcher) {
        let Some(e) = self.ed.get(id).map(|e| (**e).clone()) else { return };
        kept.lines.entry((id.into(), from)).or_insert(e.clone());
        if let Some(old) = kept.lines.get(&(id.to_string(), to)).cloned() {
            return self.ed.edit(id, |e| *e = Element { version: e.version, ..old });
        }
        // an elbow arrow has lost the points between its ends
        let points = (from == Form::Elbow)
            .then(|| [Form::Line, Form::Sharp, Form::Round].iter().find_map(|f| kept.lines.get(&(id.to_string(), *f))))
            .flatten()
            .map(global_points);
        let (start, end) = (self.ed.style.start_head.clone(), self.ed.style.end_head.clone());
        self.ed.edit(id, |e| {
            if let Some(p) = points {
                set_global_points(e, &p);
            }
            if to == Form::Line {
                e.kind = Kind::Line;
                (e.start_arrowhead, e.end_arrowhead, e.elbowed) = (None, None, None);
                e.extra.insert("polygon".into(), false.into());
                return;
            }
            if e.kind == Kind::Line {
                e.kind = Kind::Arrow;
                e.extra.remove("polygon");
                (e.start_arrowhead, e.end_arrowhead) = (start, end);
            }
            set_arrow_type(e, match to {
                Form::Sharp => ArrowType::Sharp,
                Form::Round => ArrowType::Round,
                _ => ArrowType::Elbow,
            });
        });
    }

    /// The bar below the selection.
    pub fn show_switcher(&mut self, ctx: &Context) {
        if self.switcher.is_none() {
            return;
        }
        let all = self.changeable_elements();
        let quiet = self.dialog.is_none() && !self.canvas.busy() && self.tool == Tool::Select && !self.view;
        let Some((id, first)) = all.first().cloned().filter(|_| quiet) else {
            self.switcher = None;
            return;
        };
        let at = match self.ed.get(&id) {
            Some(e) if all.len() == 1 => {
                let b = shape::unrotated_bounds(e);
                rotate([b.x1, b.y2], b.center(), e.angle)
            }
            _ => {
                let Some(b) = self.ed.bounds_of(&all.iter().map(|a| a.0.clone()).collect()) else { return };
                [b.x1, b.y2]
            }
        };
        let at = self.canvas.to_screen(at) + vec2(-8.0, (18.0 * self.canvas.zoom) as f32);
        let same = all.iter().all(|(_, f)| *f == first);
        let mut chosen = None;
        egui::Area::new(egui::Id::unique("shape switch")).fixed_pos(at).constrain_to(self.canvas.free_rect().shrink(8.0)).show(ctx, |ui| {
            island(ui).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    for form in first.family() {
                        let (icon, name) = form.look();
                        let button = ui.push_id(("switch", form), |ui| icon_button(ui, icon, name, same && *form == first, true, 30.0, ""));
                        if button.inner.clicked() {
                            chosen = Some(*form);
                        }
                    }
                });
            });
        });
        if let Some(f) = chosen {
            self.convert(f);
        }
    }
}
