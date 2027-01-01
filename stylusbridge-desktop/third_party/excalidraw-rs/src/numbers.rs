//! The exact size and place of what's selected, in a window and below the other properties.

use crate::app::App;
use crate::editor::{Handle, Ids, Snapshot};
use crate::geom::*;
use crate::icons;
use crate::lang::{self, t};
use crate::model::*;
use crate::pie;
use crate::shape;
use crate::ui::{accent, icon_button, island};
use egui::{CursorIcon, FontId, Key, Rect, RichText, Sense, StrokeKind, Ui, pos2, vec2};

#[derive(Clone, Copy, Debug, PartialEq)]
enum Number {
    X,
    Y,
    Width,
    Height,
    Angle,
    FontSize,
    /// Of a slice, both in percent of the whole ellipse or in degrees. It starts at twelve o'clock.
    Sweep,
    Start,
}

#[derive(Default)]
pub struct Numbers {
    pub open: bool,
    /// Pie slices are in degrees instead of percent, until the app is closed.
    pub degrees: bool,
    /// While a letter is dragged: from where, and how far.
    drag: Option<(Number, Snapshot, f64)>,
    /// What's typed, and for which elements.
    typed: Option<(Number, Ids, String)>,
}

/// What's asked for.
enum Wish {
    Is(f64),
    /// More by this, perhaps in steps.
    More(f64, bool),
}

impl Wish {
    fn from(&self, old: f64, step: f64) -> f64 {
        match self {
            Wish::Is(v) => *v,
            Wish::More(d, false) => (old + d).round(),
            Wish::More(d, true) => ((old + d) / step + 0.5).floor() * step,
        }
    }
}

fn written(v: f64) -> String {
    let v = (v * 100.0).round() / 100.0;
    // there's no -0
    format!("{}", v + 0.0)
}

fn degrees(a: f64) -> f64 {
    let d = a.to_degrees().rem_euclid(360.0);
    if d > 359.995 { 0.0 } else { d }
}

impl App {
    /// What a whole turn is for pie slices, the steps with Shift, and the sign.
    pub fn slice_unit(&self) -> (f64, f64, &'static str) {
        if self.numbers.degrees { (360.0, 15.0, "°") } else { (100.0, 5.0, "%") }
    }

    /// The values of a number, one for each thing that's selected and has it.
    fn values(&self, n: Number) -> Vec<f64> {
        if let Some(e) = self.cropping() {
            let whole = crate::crop::whole(&e);
            let cut = crate::crop::cut_off(&e);
            return match n {
                Number::X => vec![cut[0]],
                Number::Y => vec![cut[1]],
                Number::Width if whole.width > 0.0 => vec![e.width],
                Number::Height => vec![e.height],
                _ => vec![],
            };
        }
        let units = self.ed.units();
        let one = |ids: &Ids| ids.iter().next().filter(|_| ids.len() == 1).and_then(|id| self.ed.get(id)).cloned();
        match n {
            Number::Sweep | Number::Start => {
                let Some(e) = self.single().filter(|e| e.kind == Kind::Ellipse) else { return vec![] };
                let (turn, ..) = self.slice_unit();
                match (&e.arc, n) {
                    (Some(a), Number::Sweep) => vec![a.sweep / pie::TURN * turn],
                    (None, Number::Sweep) => vec![turn],
                    (Some(a), _) if pie::is_slice(&e) => {
                        // a hair short of a whole turn is none
                        let from = (a.start - pie::TOP).rem_euclid(pie::TURN) / pie::TURN * turn;
                        vec![if from > turn - 0.005 { 0.0 } else { from }]
                    },
                    _ => vec![],
                }
            }
            Number::FontSize => self.texts().iter().filter_map(|id| self.ed.get(id)).map(|e| e.base_size()).collect(),
            Number::Angle => {
                let turns = |e: &std::sync::Arc<Element>| e.kind != Kind::Frame && !e.is_elbow();
                units.iter().filter_map(|(ids, _)| one(ids)).filter(turns).map(|e| degrees(e.angle)).collect()
            }
            _ => {
                let of = |(ids, b): &(Ids, Bounds)| match (one(ids), n) {
                    (Some(e), Number::X) => rotate([e.x, e.y], shape::center(&e), e.angle)[0],
                    (Some(e), Number::Y) => rotate([e.x, e.y], shape::center(&e), e.angle)[1],
                    (Some(e), Number::Width) => shape::unrotated_bounds(&e).width(),
                    (Some(e), _) => shape::unrotated_bounds(&e).height(),
                    (None, Number::X) => b.x1,
                    (None, Number::Y) => b.y1,
                    (None, Number::Width) => b.width(),
                    (None, _) => b.height(),
                };
                units.iter().map(of).collect()
            }
        }
    }

    /// The selected texts, and those in selected shapes.
    fn texts(&self) -> Vec<String> {
        let all = self.ed.elements_of(&self.ed.with_labels(&self.ed.selected));
        all.iter().filter(|e| e.is_text()).map(|e| e.id.clone()).collect()
    }

    fn set_number(&mut self, from: &Snapshot, n: Number, wish: &Wish) {
        self.ed.scene.elements = from.clone();
        if let Some(e) = self.cropping() {
            let (c, cut) = (shape::center(&e), crate::crop::cut_off(&e));
            let at = |x: f64, y: f64| rotate([e.x + x, e.y + y], c, e.angle);
            let along = |x: f64, y: f64| rotate([x, y], [0.0, 0.0], e.angle);
            match n {
                Number::X => self.slide_image(from, along(cut[0] - wish.from(cut[0], 10.0), 0.0)),
                Number::Y => self.slide_image(from, along(0.0, cut[1] - wish.from(cut[1], 10.0))),
                Number::Width => self.crop_to(from, Handle::E, at(wish.from(e.width, 10.0), e.height / 2.0), false, false),
                Number::Height => self.crop_to(from, Handle::S, at(e.width / 2.0, wish.from(e.height, 10.0)), false, false),
                _ => {}
            }
            return;
        }
        match n {
            Number::FontSize => {
                let ids: Ids = self.texts().into_iter().collect();
                let sizes: Vec<f64> = self.values(n);
                let same = sizes.first().copied().unwrap_or(20.0);
                self.ed.restyle_these(ids, |e| {
                    let old = if matches!(wish, Wish::Is(_)) { same } else { e.base_size() };
                    e.set_font_size(wish.from(old, 4.0).round().max(4.0));
                });
            }
            Number::Sweep | Number::Start => {
                let (Some(e), Some(old)) = (self.single(), self.values(n).first().copied()) else { return };
                let (turn, step, _) = self.slice_unit();
                let v = wish.from(old, step) / turn * pie::TURN;
                let mut arc = e.arc.unwrap_or(pie::WHOLE);
                if n == Number::Sweep {
                    arc.sweep = v.clamp(pie::TURN / 10000.0, pie::TURN);
                } else {
                    arc.start = pie::TOP + v;
                }
                self.set_arc(&e.id, pie::tidy(arc.start, arc.sweep), (e.width, e.height));
            }
            _ => {
                for (ids, b) in self.ed.units() {
                    self.set_box(n, &ids, b, wish);
                }
                if let Some(f) = self.single().filter(|e| e.kind == Kind::Frame && matches!(n, Number::Width | Number::Height)) {
                    self.ed.fill_frame(&f.id);
                }
            }
        }
    }

    /// Of one element, or of a group.
    fn set_box(&mut self, n: Number, ids: &Ids, b: Bounds, wish: &Wish) {
        let now = self.ed.scene.elements.clone();
        let single = ids.iter().next().filter(|_| ids.len() == 1).and_then(|id| self.ed.get(id)).cloned();
        let (corner, b, angle) = match &single {
            Some(e) => (rotate([e.x, e.y], shape::center(e), e.angle), shape::unrotated_bounds(e), e.angle),
            None => ([b.x1, b.y1], b, 0.0),
        };
        let at = |x: f64, y: f64| rotate([x, y], b.center(), angle);
        match n {
            Number::X => self.ed.translate(&now, ids, [wish.from(corner[0], 10.0) - corner[0], 0.0]),
            Number::Y => self.ed.translate(&now, ids, [0.0, wish.from(corner[1], 10.0) - corner[1]]),
            Number::Angle => {
                if let Some(e) = single.filter(|e| e.kind != Kind::Frame && !e.is_elbow()) {
                    let d = wish.from(degrees(e.angle), 15.0).to_radians() - e.angle;
                    self.ed.rotate(&now, ids, b.center(), d);
                }
            }
            _ => {
                let wide = n == Number::Width;
                let old = if wide { b.width() } else { b.height() };
                let new = wish.from(old, 10.0).max(1.0);
                if (new - old).abs() < 1e-9 || old < 1e-6 {
                    return;
                }
                let whole = single.as_ref().is_none_or(|e| e.kind == Kind::Image || e.is_text() && !wide);
                if whole {
                    let k = new / old;
                    self.ed.resize(&now, ids, Handle::SE, at(b.x1 + b.width() * k, b.y1 + b.height() * k), true, false);
                } else if wide {
                    self.ed.resize(&now, ids, Handle::E, at(b.x1 + new, b.center()[1]), false, false);
                } else {
                    self.ed.resize(&now, ids, Handle::S, at(b.center()[0], b.y1 + new), false, false);
                }
            }
        }
    }

    pub fn numbers_window(&mut self, ui: &mut Ui) {
        ui.set_width(196.0);
        ui.spacing_mut().item_spacing = vec2(8.0, 6.0);
        ui.horizontal(|ui| {
            ui.strong(t("stats.title", "Properties"));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if icon_button(ui, icons::CLOSE, t("buttons.close", "Close"), false, true, 22.0, "").clicked() {
                    self.numbers.open = false;
                }
            });
        });
        let line = |ui: &mut Ui, name: &str, value: String| {
            ui.horizontal(|ui| {
                ui.label(name);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| ui.label(value));
            });
        };
        let part = |ui: &mut Ui, name: &str| {
            let color = accent(ui.visuals().dark_mode);
            ui.label(RichText::new(name).size(12.0).color(color));
        };
        let all = self.ed.elements();
        let shapes = t("stats.shapes", "Shapes");
        part(ui, t("stats.scene", "Scene"));
        line(ui, shapes, all.len().to_string());
        let b = all.iter().fold(Bounds::EMPTY, |b, e| b.union(shape::scene_bounds(e)));
        let size = if b.is_empty() { [0.0, 0.0] } else { [b.width(), b.height()] };
        line(ui, t("stats.width", "Width"), size[0].round().to_string());
        line(ui, t("stats.height", "Height"), size[1].round().to_string());
        let selection = self.ed.selection();
        if selection.is_empty() {
            self.numbers.typed = None;
            return;
        }
        ui.separator();
        part(ui, t("stats.elementProperties", "Shape properties"));
        if self.cropping().is_some() {
            ui.label(t("labels.imageCropping", "Image cropping"));
        } else if let [e] = &selection[..] {
            ui.label(kind_name(&e.kind));
        } else {
            line(ui, shapes, selection.len().to_string());
        }
        self.shape_numbers(ui, 94.0);
    }

    /// Two beside each other, each this wide.
    pub fn shape_numbers(&mut self, ui: &mut Ui, wide: f32) {
        let numbers = [
            (Number::X, "X", "X"),
            (Number::Y, "Y", "Y"),
            (Number::Width, "W", t("stats.width", "Width")),
            (Number::Height, "H", t("stats.height", "Height")),
            (Number::Angle, icons::ANGLE, t("stats.angle", "Angle")),
            (Number::FontSize, icons::FONT_SIZE, t("labels.fontSize", "Font size")),
            (Number::Sweep, icons::SWEEP, t("stats.arcSweep", "Sweep")),
            (Number::Start, icons::SWEEP_START, t("stats.arcStart", "Start")),
        ];
        for two in numbers.chunks(2) {
            let shown: Vec<_> = two.iter().map(|n| (n, self.values(n.0))).filter(|(_, v)| !v.is_empty()).collect();
            if shown.is_empty() {
                continue;
            }
            ui.horizontal(|ui| {
                for ((n, sign, name), values) in shown {
                    self.number(ui, wide, (*n, sign, name), &values);
                }
            });
        }
    }

    /// A letter or an icon that can be dragged, with the number after it.
    fn number(&mut self, ui: &mut Ui, wide: f32, (n, sign, name): (Number, &str, &str), values: &[f64]) {
        let same = values.iter().all(|v| (v - values[0]).abs() < 0.005);
        let now = if same { written(values[0]) } else { t("app.mixed", "Mixed").to_string() };
        let (r, _) = ui.allocate_exact_size(vec2(wide, 28.0), Sense::hover());
        let v = ui.visuals().clone();
        ui.painter().rect(r, 6.0, v.extreme_bg_color, v.window_stroke, StrokeKind::Inside);
        let id = ui.scope_id().with(("number", n as u8));
        let free = !self.view;
        let slice = matches!(n, Number::Sweep | Number::Start);
        // that of a slice can be clicked as well, also when nothing can be changed
        let sense = match (free, slice) {
            (true, true) => Sense::click_and_drag(),
            (true, false) => Sense::drag(),
            (false, true) => Sense::click(),
            (false, false) => Sense::hover(),
        };
        let grip = ui.interact(r.with_max_x(r.left() + 26.0), id.with("grip"), sense);
        if sign.len() == 1 {
            ui.painter().text(grip.rect.center(), egui::Align2::CENTER_CENTER, sign, FontId::proportional(13.0), v.weak_text_color());
        } else {
            icons::paint(ui.painter(), Rect::from_center_size(grip.rect.center(), vec2(16.0, 16.0)), sign, v.weak_text_color(), 1.3);
        }
        let about = match (slice, self.numbers.degrees) {
            (false, _) => name.to_string(),
            (true, false) => lang::fill("stats.arcShowInDegrees", "{{property}} (click for degrees)", &[("property", name)]),
            (true, true) => lang::fill("stats.arcShowInPercent", "{{property}} (click for percent)", &[("property", name)]),
        };
        let grip = if free { grip.on_hover_cursor(CursorIcon::ResizeHorizontal) } else { grip }.on_hover_text(&about);
        if slice {
            grip.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &about));
        }
        if grip.clicked() {
            self.numbers.typed = None;
            self.numbers.degrees = !self.numbers.degrees;
        }
        if grip.drag_started() {
            self.numbers.typed = None;
            self.numbers.drag = Some((n, self.ed.scene.elements.clone(), 0.0));
        }
        if grip.dragged()
            && let Some((_, from, far)) = self.numbers.drag.take_if(|d| d.0 == n)
        {
            let far = far + grip.drag_delta().x as f64;
            self.set_number(&from, n, &Wish::More(far, ui.input(|i| i.modifiers.shift)));
            self.numbers.drag = Some((n, from, far));
        }
        if grip.drag_stopped() {
            self.numbers.drag = None;
        }

        let mine = self.numbers.typed.as_ref().filter(|t| t.0 == n).cloned();
        let mut s = mine.as_ref().map_or(now.clone(), |t| t.2.clone());
        let edit = egui::TextEdit::singleline(&mut s).id(id).frame(egui::Frame::NONE).font(FontId::proportional(13.0)).interactive(free);
        let edit = ui.put(r.with_min_x(r.left() + 26.0).shrink2(vec2(2.0, 4.0)), edit);
        edit.widget_info(|| {
            let mut info = egui::WidgetInfo::text_edit(free, &now, &s, "");
            info.label = Some(name.into());
            info
        });
        // the unit isn't part of what's typed
        if slice && !s.is_empty() {
            let font = FontId::proportional(13.0);
            let wide = ui.painter().layout_no_wrap(s.clone(), font.clone(), v.text_color()).rect.width();
            let at = pos2(edit.rect.left() + wide + 1.0, edit.rect.center().y);
            ui.painter().with_clip_rect(edit.rect).text(at, egui::Align2::LEFT_CENTER, self.slice_unit().2, font, v.weak_text_color());
        }
        if edit.gained_focus() {
            let mut state = egui::text_edit::TextEditState::load(ui.ctx(), id).unwrap_or_default();
            let end = egui::text::CCursor::new(s.chars().count());
            state.cursor.set_char_range(Some(egui::text::CCursorRange::two(egui::text::CCursor::new(0), end)));
            state.store(ui.ctx(), id);
        }
        if edit.lost_focus() {
            self.numbers.typed = None;
            let same = mine.is_some_and(|t| t.1 == self.ed.selected);
            // nothing is all of a slice, from the top
            let typed = match s.trim().trim_end_matches(['%', '°']).trim_end() {
                "" if n == Number::Sweep => written(self.slice_unit().0),
                "" if n == Number::Start => "0".into(),
                s => s.to_string(),
            };
            let value = typed.replace(',', ".").parse::<f64>().ok().filter(|v| v.is_finite() && v.abs() < 1e7);
            if let Some(v) = value.filter(|_| same && s != now && !ui.input(|i| i.key_pressed(Key::Escape))) {
                let from = self.ed.scene.elements.clone();
                self.set_number(&from, n, &Wish::Is(v));
            }
        } else if edit.has_focus() {
            self.numbers.typed = Some((n, self.ed.selected.clone(), s));
        }
    }

    pub fn show_numbers(&mut self, ctx: &egui::Context) {
        if !self.numbers.open || self.dialog.is_some() {
            return;
        }
        // across from the colours, as in the original
        let room = self.canvas.free_rect().shrink(12.0);
        let (at, corner) = match self.prefs.toolbar {
            crate::app::Toolbar::Left => (room.left_top(), egui::Align2::LEFT_TOP),
            _ => (room.right_top(), egui::Align2::RIGHT_TOP),
        };
        egui::Area::new(egui::Id::unique("numbers")).fixed_pos(at).pivot(corner).constrain_to(room).show(ctx, |ui| {
            island(ui).inner_margin(12).show(ui, |ui| self.numbers_window(ui));
        });
    }
}

fn kind_name(k: &Kind) -> &'static str {
    match k {
        Kind::Rectangle => t("element.rectangle", "Rectangle"),
        Kind::Diamond => t("element.diamond", "Diamond"),
        Kind::Ellipse => t("element.ellipse", "Ellipse"),
        Kind::Arrow => t("element.arrow", "Arrow"),
        Kind::Line => t("element.line", "Line"),
        Kind::Freedraw => t("element.freedraw", "Freedraw"),
        Kind::Text => t("element.text", "Text"),
        Kind::Image => t("element.image", "Image"),
        Kind::Frame => t("element.frame", "Frame"),
        Kind::StickyNote => t("element.stickynote", "Sticky note"),
        Kind::Other(_) => t("element.embeddable", "Web Embed"),
    }
}
