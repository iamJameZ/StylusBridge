//! Presentations: every frame is a slide. They're shown one at a time on the whole screen,
//! and listed in a panel, where they're put in order.

use crate::app::{App, Tool};
use crate::color;
use crate::editor::{Editor, Ids, same_elements};
use crate::geom::*;
use crate::icons;
use crate::keys::Action;
use crate::lang::{fill, t, visual};
use crate::model::*;
use crate::raster;
use crate::shape;
use crate::side::Side;
use crate::ui::{Naming, accent, first_button, icon_button, island, paragraph, with_keys};
use egui::{Align2, Color32, Context, CornerRadius, Key, Pos2, Rect, RichText, Sense, Stroke, StrokeKind, Ui, Vec2, pos2, vec2};
use std::cmp::Ordering;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;

/// For how long the bar and the mouse pointer stay once the mouse rests.
const AWAKE: f64 = 2.5;
/// For how many seconds each slide can be shown by itself, and is at first.
const SECONDS: [u32; 8] = [2, 3, 5, 10, 15, 20, 30, 60];
const AT_FIRST: u32 = 5;

/// What the app has for its slides.
#[derive(Default)]
pub struct Slides {
    /// Whether the panel is there.
    pub open: bool,
    show: Option<Show>,
    /// Whether the window was told to fill the screen.
    full: bool,
    rename: Option<Naming>,
    /// Where they are in the panel, on their way to where they belong.
    cards: HashMap<String, Card>,
    /// The one that's being dragged, and where on it the mouse is.
    held: Option<(String, Vec2)>,
    pictures: HashMap<String, Picture>,
}

impl Slides {
    pub fn forget_pictures(&mut self) {
        self.pictures.clear();
    }

    /// Whether a name is being typed or a slide dragged. Esc takes the focus away before the app hears of it.
    pub fn busy(&self) -> bool {
        self.open && (self.rename.is_some() || self.held.is_some())
    }

    pub fn stop_naming(&mut self) {
        self.rename = None;
    }
}

/// A presentation that's going on, with what to go back to afterwards.
struct Show {
    slide: String,
    view: (Pt, f64),
    tool: Tool,
    selected: Ids,
    /// Until when the bar is shown.
    awake: Option<f64>,
    /// Whether the slides change by themselves, and since when this one is there.
    auto: bool,
    since: Option<f64>,
}

/// A slide in the panel: where it is from the top of the list, and how far it's lifted, from 0 to 1.
#[derive(Clone, Copy)]
struct Card {
    at: Vec2,
    lift: f32,
}

/// A slide as the panel shows it, and what it was made from.
struct Picture {
    elements: Vec<Arc<Element>>,
    bounds: Bounds,
    /// The colour behind it, whether it's dark, and how large a unit of the drawing is.
    look: (String, bool, f64),
    texture: egui::TextureHandle,
}

impl Picture {
    fn fits(&self, look: &(String, bool, f64)) -> bool {
        (&self.look.0, self.look.1) == (&look.0, look.1) && (self.look.2 / look.2 - 1.0).abs() < 0.01
    }
}

/// The place in the order a frame was given.
fn place(e: &Element) -> Option<f64> {
    e.custom("slide")?.as_f64()
}

fn set_place(e: &mut Element, n: usize) {
    e.set_custom("slide", n.into());
}

/// The frames of a drawing in the order they're shown: as they were put, then the others from
/// top to bottom, those beside each other from left to right.
pub fn slides(elements: &[Arc<Element>]) -> Vec<Arc<Element>> {
    let mut left: Vec<_> = elements.iter().filter(|e| e.kind == Kind::Frame).cloned().collect();
    left.sort_by(|a, b| a.y.total_cmp(&b.y));
    let mut all: Vec<Arc<Element>> = vec![];
    while !left.is_empty() {
        // beside the topmost one is what has its middle at its height
        let (top, bottom) = (left[0].y, left[0].y + left[0].height);
        let (mut row, rest): (Vec<_>, Vec<_>) =
            left.into_iter().partition(|e| e.y == top || (top..bottom).contains(&(e.y + e.height / 2.0)));
        row.sort_by(|a, b| a.x.total_cmp(&b.x));
        all.extend(row);
        left = rest;
    }
    all.sort_by(|a, b| match (place(a), place(b)) {
        (Some(a), Some(b)) => a.total_cmp(&b),
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => Ordering::Equal,
    });
    all
}

/// Gives slides their places, `order` being which one comes first and so on.
pub fn put_in_order(ed: &mut Editor, slides: &[Arc<Element>], order: &[usize]) {
    for (n, i) in order.iter().enumerate() {
        if place(&slides[*i]) != Some((n + 1) as f64) {
            ed.edit(&slides[*i].id, |e| set_place(e, n + 1));
        }
    }
}

/// What's on a slide: all that's in the frame, or lies in it without being in another one.
pub fn contents(elements: &[Arc<Element>], frame: &Element) -> Vec<Arc<Element>> {
    let area = shape::unrotated_bounds(frame);
    let shown = |e: &&Arc<Element>| match &e.frame_id {
        Some(f) => *f == frame.id,
        None => e.kind != Kind::Frame && shape::scene_bounds(e).intersects(&area),
    };
    elements.iter().filter(shown).cloned().collect()
}

/// Where a slide goes that's dragged to `top`: past those it covers more than half of.
fn new_place(tops: &[f32], sizes: &[Vec2], from: usize, top: f32) -> usize {
    let middle = |i: usize| tops[i] + sizes[i].y / 2.0;
    let above = (0..from).filter(|i| middle(*i) <= top).count();
    above + (from + 1..tops.len()).filter(|i| middle(*i) < top + sizes[from].y).count()
}

impl App {
    pub fn slides(&self) -> Vec<Arc<Element>> {
        slides(self.ed.elements())
    }

    /// The slide that's being presented.
    pub fn presented(&self) -> Option<&str> {
        self.slides.show.as_ref().map(|s| s.slide.as_str())
    }

    pub fn toggle_slides(&mut self) {
        self.open_side((!self.slides.open).then_some(Side::Slides));
    }

    /// Starts the presentation, at the slide that's selected or has what's selected in it.
    /// Without slides, the panel tells how to make them.
    pub fn present(&mut self) {
        if self.presented().is_some() {
            return;
        }
        self.settle();
        let slides = self.slides();
        let Some(first) = slides.first() else {
            // the panel says how to make them
            (self.prefs.zen, self.view) = (false, false);
            self.open_side(Some(Side::Slides));
            return;
        };
        let selected = self.ed.selection();
        let chosen = |f: &&Arc<Element>| selected.iter().any(|e| e.id == f.id || e.frame_id.as_ref() == Some(&f.id));
        let slide = slides.iter().find(chosen).unwrap_or(first).id.clone();
        self.slides.rename = None;
        self.slides.show = Some(Show {
            slide,
            view: self.canvas.view(),
            tool: self.tool,
            selected: std::mem::take(&mut self.ed.selected),
            awake: None,
            auto: false,
            since: None,
        });
        self.canvas.line = None;
        self.tool = Tool::Laser;
    }

    /// Goes back to drawing, with everything as it was.
    pub fn stop_presenting(&mut self) {
        if let Some(s) = self.slides.show.take() {
            self.canvas.clear_beams();
            self.canvas.set_view(s.view);
            self.tool = s.tool;
            self.ed.selected = s.selected;
        }
    }

    /// Whether the window has to be told to fill the screen, or to stop that.
    pub fn full_screen_change(&mut self) -> Option<bool> {
        let full = self.slides.show.is_some();
        (std::mem::replace(&mut self.slides.full, full) != full).then_some(full)
    }

    /// Shows the slide so many places further on, or the last one there is.
    fn turn(&mut self, by: isize) {
        let slides = self.slides();
        let Some(s) = &mut self.slides.show else { return };
        let now = slides.iter().position(|f| f.id == s.slide).unwrap_or(0);
        let next = now.saturating_add_signed(by).min(slides.len() - 1);
        s.since = None;
        if next != now {
            s.slide = slides[next].id.clone();
            self.canvas.clear_beams();
        }
    }

    fn presentation_keys(&mut self, ctx: &Context) {
        for e in ctx.input(|i| i.events.clone()) {
            let egui::Event::Key { key, physical_key, pressed: true, repeat: false, modifiers: m } = e else { continue };
            match key {
                // that closes the menu first
                Key::Escape if egui::Popup::is_any_open(ctx) => {}
                Key::Escape => return self.stop_presenting(),
                Key::Space if m.shift => self.turn(-1),
                // remote controls send Page Up and Page Down
                Key::ArrowRight | Key::ArrowDown | Key::PageDown | Key::Space | Key::Enter => self.turn(1),
                Key::ArrowLeft | Key::ArrowUp | Key::PageUp | Key::Backspace => self.turn(-1),
                Key::Home => self.turn(isize::MIN),
                Key::End => self.turn(isize::MAX),
                _ => match self.prefs.keys.find(key, physical_key, m) {
                    Some(Action::Tool(Tool::Laser)) => {
                        self.tool = if self.tool == Tool::Laser { Tool::Select } else { Tool::Laser };
                    }
                    Some(Action::Dark) => self.toggle_dark(),
                    _ => {}
                },
            }
        }
    }

    fn slide_seconds(&self) -> u32 {
        if self.prefs.slide_seconds == 0 { AT_FIRST } else { self.prefs.slide_seconds }
    }

    /// Has the slides change by themselves, or stops that. From the last one it starts over.
    fn set_auto(&mut self, on: bool) {
        if on && self.slides().last().is_some_and(|f| Some(f.id.as_str()) == self.presented()) {
            self.turn(isize::MIN);
        }
        if let Some(s) = &mut self.slides.show {
            (s.auto, s.since) = (on, None);
        }
    }

    /// Shows the next slide once this one had its time.
    fn turn_by_itself(&mut self, ctx: &Context) {
        if self.slides.show.as_ref().is_some_and(|s| s.auto) && self.slides().len() < 2 {
            self.set_auto(false);
        }
        let seconds = self.slide_seconds() as f64;
        let (now, down) = ctx.input(|i| (i.time, i.pointer.any_down()));
        let Some(s) = self.slides.show.as_mut().filter(|s| s.auto) else { return };
        if egui::Popup::is_any_open(ctx) {
            s.since = None;
            return;
        }
        let left = *s.since.get_or_insert(now) + seconds - now;
        if left > 0.0 {
            return ctx.request_repaint_after(std::time::Duration::from_secs_f64(left));
        }
        // not while something is being pointed at. Letting go comes back here
        if down {
            return;
        }
        let before = s.slide.clone();
        self.turn(1);
        if self.presented() == Some(&before) {
            if self.prefs.slides_repeat {
                self.turn(isize::MIN);
            } else {
                self.set_auto(false);
            }
        }
        ctx.request_repaint();
    }

    /// The slide on all of the window, with a bar as long as the mouse moves. Nothing can be changed.
    /// Returns whether there was one to show, and it isn't over.
    pub fn show_presentation(&mut self, ui: &mut Ui) -> bool {
        let ctx = ui.ctx().clone();
        // or a button that was pressed would hear the space bar too
        ctx.memory_mut(|m| {
            if let Some(f) = m.focused() {
                m.surrender_focus(f)
            }
        });
        self.presentation_keys(&ctx);
        self.turn_by_itself(&ctx);
        let slides = self.slides();
        let Some(show) = &mut self.slides.show else { return false };
        let Some(i) = slides.iter().position(|f| f.id == show.slide) else {
            self.stop_presenting();
            return false;
        };
        let (now, moved) = ctx.input(|i| (i.time, i.pointer.is_moving() || i.pointer.any_down()));
        let until = match show.awake {
            Some(t) if !moved && !egui::Popup::is_any_open(&ctx) => t,
            _ => now + AWAKE,
        };
        show.awake = Some(until);
        let mut awake = now < until;
        if self.show_slide(ui, &slides[i], awake) && self.tool != Tool::Laser {
            self.turn(1);
        }
        if awake {
            let area = egui::Area::new(egui::Id::unique("presentation")).anchor(Align2::CENTER_BOTTOM, vec2(0.0, -16.0));
            let bar = area.show(&ctx, |ui| self.presentation_bar(ui, i, slides.len())).response;
            if bar.contains_pointer() {
                awake = false;
                if let Some(s) = &mut self.slides.show {
                    s.awake = Some(now + AWAKE);
                }
            }
        }
        if awake {
            ctx.request_repaint_after(std::time::Duration::from_secs_f64((until - now).max(0.02)));
        }
        true
    }

    fn presentation_bar(&mut self, ui: &mut Ui, i: usize, count: usize) {
        island(ui).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                if icon_button(ui, icons::ARROW_BACK, t("app.slide_back", "Previous slide"), false, i > 0, 32.0, "").clicked() {
                    self.turn(-1);
                }
                let number = RichText::new(format!("{} / {count}", i + 1)).size(13.0);
                ui.add_sized(vec2(56.0, 32.0), egui::Label::new(number).selectable(false));
                if icon_button(ui, icons::ARROW, t("app.slide_next", "Next slide"), false, i + 1 < count, 32.0, "").clicked() {
                    self.turn(1);
                }
                ui.add_space(6.0);
                let auto = self.slides.show.as_ref().is_some_and(|s| s.auto);
                let icon = if auto { icons::PAUSE } else { icons::PLAY };
                let name = t("app.auto_slides", "Change slides by themselves");
                // one alone has nothing to change to
                if icon_button(ui, icon, name, auto, count > 1, 32.0, "").clicked() {
                    self.set_auto(!auto);
                }
                self.time_menu(ui, count > 1);
                ui.add_space(6.0);
                let end = with_keys(t("app.present_end", "End presentation"), "Esc");
                if icon_button(ui, icons::CLOSE, &end, false, true, 32.0, "").clicked() {
                    self.stop_presenting();
                }
            });
        });
    }

    /// For how long a slide is shown, and what follows the last one.
    fn time_menu(&mut self, ui: &mut Ui, enabled: bool) {
        let name = |n: u32| fill("app.seconds", "{number} s", &[("number", &n.to_string())]);
        let now = self.slide_seconds();
        let title = t("app.slide_time", "Time for each slide");
        let b = ui.add_enabled(enabled, egui::Button::new(RichText::new(name(now)).size(13.0)).min_size(vec2(44.0, 32.0)));
        let b = b.on_hover_text(title).on_disabled_hover_text(title);
        egui::Popup::menu(&b).align(egui::RectAlign::TOP).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside).show(|ui| {
            ui.set_width(196.0);
            ui.label(RichText::new(title).weak());
            egui::Grid::new("seconds").spacing(vec2(4.0, 4.0)).show(ui, |ui| {
                for row in SECONDS.chunks(4) {
                    for n in row {
                        if ui.add_sized(vec2(46.0, 28.0), egui::Button::selectable(*n == now, name(*n))).clicked() {
                            self.prefs.slide_seconds = *n;
                            self.save_preferences();
                        }
                    }
                    ui.end_row();
                }
            });
            let again = t("app.slides_repeat", "Start over after the last slide");
            if ui.checkbox(&mut self.prefs.slides_repeat, again).changed() {
                self.save_preferences();
            }
        });
    }

    // ----------------------------------------------------------------- panel

    /// All slides, to put them in order, name them and go to them.
    pub fn slides_panel(&mut self, ui: &mut Ui) {
        let slides = self.slides();
        self.slides.pictures.retain(|id, _| slides.iter().any(|f| f.id == *id));
        self.slides.cards.retain(|id, _| slides.iter().any(|f| f.id == *id));
        self.slides.rename.take_if(|n| !slides.iter().any(|f| f.id == n.id));
        if slides.is_empty() {
            paragraph(ui, "app.no_slides", "Draw a frame around each part you want to show. Each frame becomes a slide.");
            ui.add_space(6.0);
            let name = with_keys(t("toolBar.frame", "Frame tool"), &self.keys(Action::Tool(Tool::Frame)));
            if ui.add_sized(vec2(ui.available_width(), 32.0), egui::Button::new(name)).clicked() {
                self.set_tool(Tool::Frame);
            }
            return;
        }
        ui.with_layout(egui::Layout::bottom_up(egui::Align::Min), |ui| {
            let start = first_button(ui, Action::Present.name(), vec2(ui.available_width(), 34.0));
            if start.on_hover_text(self.keys(Action::Present)).clicked() {
                self.present();
            }
            ui.add_space(6.0);
            ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
                egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| self.slide_list(ui, &slides));
            });
        });
    }

    fn slide_list(&mut self, ui: &mut Ui, slides: &[Arc<Element>]) {
        const NAME: f32 = 24.0;
        const GAP: f32 = 8.0;
        let started = Instant::now();
        let ctx = ui.ctx().clone();
        // the scroll bar is over what's at the right
        let width = ui.available_width() - 6.0;
        let picture = |f: &Element| (width as f64 * f.height / f.width.max(1.0)).clamp(40.0, 150.0) as f32;
        let sizes: Vec<Vec2> = slides.iter().map(|f| vec2(width, picture(f) + NAME)).collect();
        // from the top of the list, for slides in this order
        let tops = |order: &[usize]| {
            let mut y = 0.0;
            let mut tops = vec![0.0; order.len()];
            for i in order {
                tops[*i] = y;
                y += sizes[*i].y + GAP;
            }
            tops
        };
        let mut order: Vec<usize> = (0..slides.len()).collect();
        let homes = tops(&order);
        let all = sizes.iter().map(|s| s.y + GAP).sum::<f32>() - GAP;
        let origin = ui.allocate_exact_size(vec2(width, all), Sense::hover()).0.min;

        let (pressed, at) = ctx.input(|i| (i.pointer.press_origin(), i.pointer.latest_pos()));
        let (mut from, mut dropped, mut go) = (None, false, None);
        let mut cards = vec![];
        for (i, f) in slides.iter().enumerate() {
            let card = self.slides.cards.entry(f.id.clone()).or_insert(Card { at: vec2(0.0, homes[i]), lift: 0.0 });
            let r = Rect::from_min_size(origin + card.at, sizes[i]);
            let resp = ui.interact(r, ui.scope_id().with(&f.id), Sense::click_and_drag());
            if resp.drag_started_by(egui::PointerButton::Primary) {
                self.slides.held = Some((f.id.clone(), pressed.unwrap_or(r.min) - r.min));
                self.slides.rename = None;
            }
            dropped |= resp.drag_stopped_by(egui::PointerButton::Primary);
            if (resp.dragged() || resp.drag_stopped()) && self.slides.held.as_ref().is_some_and(|h| h.0 == f.id) {
                from = Some(i);
            }
            if resp.double_clicked() {
                self.slides.rename = Some(Naming::new(f.id.clone(), f.title().into()));
            } else if resp.clicked() {
                go = Some(f.clone());
            }
            cards.push(resp);
        }
        if ctx.input(|i| i.key_pressed(Key::Escape)) && from.take().is_some() {
            ctx.stop_dragging();
        }

        // the one that's held is where the mouse is, and the others make room for it
        let held = from.zip(at).and_then(|(i, at)| Some((i, at - origin - self.slides.held.as_ref()?.1)));
        if let Some((from, at)) = held {
            let to = new_place(&homes, &sizes, from, at.y);
            order.remove(from);
            order.insert(to, from);
            if dropped {
                self.move_slide(slides, &order);
            }
        }
        if held.is_none() || dropped {
            self.slides.held = None;
        }
        let targets = tops(&order);
        let step = ctx.input(|i| i.stable_dt).min(0.05);
        let part = |speed: f32| 1.0 - (-speed * step).exp();
        let mut moving = false;
        for (i, f) in slides.iter().enumerate() {
            let Some(card) = self.slides.cards.get_mut(&f.id) else { continue };
            let up = held.filter(|h| h.0 == i && !dropped);
            let (at, lift) = up.map_or((vec2(0.0, targets[i]), 0.0), |h| (h.1, 1.0));
            card.at = if up.is_some() || (card.at - at).length() < 0.5 { at } else { card.at + (at - card.at) * part(16.0) };
            card.lift = if (card.lift - lift).abs() < 0.02 { lift } else { card.lift + (lift - card.lift) * part(20.0) };
            moving |= card.at != at || card.lift != lift;
        }
        if moving {
            ctx.request_repaint();
        }

        // what's lifted is over all others
        let mut last_first: Vec<usize> = (0..slides.len()).collect();
        let lift = |s: &Slides, i: usize| s.cards.get(&slides[i].id).map_or(0.0, |c| c.lift);
        last_first.sort_by(|a, b| lift(&self.slides, *a).total_cmp(&lift(&self.slides, *b)));
        let about = t("app.slides_about", "Drag a slide to move it. Double-click it to rename it.");
        for i in last_first {
            let f = &slides[i];
            let Some(Card { at, lift }) = self.slides.cards.get(&f.id).copied() else { continue };
            let r = Rect::from_min_size(origin + at, sizes[i]);
            let resp = &cards[i];
            let on = self.ed.selected.contains(&f.id);
            let number = order.iter().position(|o| *o == i).unwrap_or(i);
            let label = format!("{} {}", number + 1, f.title());
            resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, on, &label));
            let typing = self.slides.rename.as_ref().is_some_and(|n| n.id == f.id);
            let lit = on || lift > 0.0 || (resp.hovered() && held.is_none());
            if lift > 0.0 {
                let layer = egui::LayerId::new(egui::Order::Tooltip, ui.scope_id().with("lifted"));
                let mut over = ui.new_child(egui::UiBuilder::new().layer_id(layer).max_rect(r));
                over.set_clip_rect(ctx.content_rect());
                let r = r.scale_from_center(1.0 + 0.04 * lift);
                let plate = r.expand(6.0);
                let shadow = egui::Shadow { offset: [0, 6], blur: 20, spread: 0, color: Color32::from_black_alpha(90) };
                let shadow = egui::Shadow { color: shadow.color.gamma_multiply(lift), ..shadow };
                over.painter().add(shadow.as_shape(plate, CornerRadius::same(8)));
                over.painter().rect_filled(plate, CornerRadius::same(8), ui.visuals().panel_fill.gamma_multiply(lift));
                self.show_picture(&over, f, r.with_max_y(r.bottom() - NAME), width, lit, &started);
                self.show_slide_name(&mut over, f, number, r.with_min_y(r.bottom() - NAME));
            } else if ui.is_rect_visible(r) || typing {
                self.show_picture(ui, f, r.with_max_y(r.bottom() - NAME), width, lit, &started);
                self.show_slide_name(ui, f, number, r.with_min_y(r.bottom() - NAME));
            }
            if held.is_none() {
                resp.clone().on_hover_text(about);
            }
        }
        if let Some(f) = go {
            self.go_to_slide(&f);
        }
        let Some(at) = at.filter(|_| held.is_some() && !dropped) else { return };
        ctx.set_cursor_icon(egui::CursorIcon::Grabbing);
        // on to those further up or down
        let view = ui.clip_rect();
        let pull = (view.top() + 30.0 - at.y).max(0.0) - (at.y - view.bottom() + 30.0).max(0.0);
        if pull != 0.0 {
            ui.scroll_with_delta_animation(vec2(0.0, pull.clamp(-30.0, 30.0) * 0.4), egui::style::ScrollAnimation::none());
            ctx.request_repaint();
        }
    }

    /// Puts the slides in this order.
    fn move_slide(&mut self, slides: &[Arc<Element>], order: &[usize]) {
        if order.is_sorted() {
            return;
        }
        put_in_order(&mut self.ed, slides, order);
    }

    fn go_to_slide(&mut self, f: &Element) {
        self.settle();
        self.set_tool(Tool::Select);
        self.ed.selected = Ids::from([f.id.clone()]);
        self.canvas.fit(shape::unrotated_bounds(f));
    }

    fn show_picture(&mut self, ui: &Ui, f: &Arc<Element>, r: Rect, width: f32, lit: bool, started: &Instant) {
        let ctx = ui.ctx();
        let (dark, paper) = (self.prefs.dark, self.ed.scene.background().to_string());
        let bounds = shape::unrotated_bounds(f);
        let fits = (r.width() as f64 / bounds.width().max(1.0)).min(r.height() as f64 / bounds.height().max(1.0));
        // it isn't made again for being lifted
        let look = (paper.clone(), dark, fits * (width / r.width()) as f64 * ctx.pixels_per_point() as f64);
        let elements = contents(self.ed.elements(), f);
        let old = self.slides.pictures.get(&f.id);
        if !old.is_some_and(|p| p.bounds == bounds && p.fits(&look) && same_elements(&p.elements, &elements)) {
            // not while something is being drawn, and not all of them at once
            let busy = self.canvas.busy() || started.elapsed().as_millis() > 10;
            if busy {
                ctx.request_repaint();
            } else {
                let cx = crate::app::context(&self.ed, &self.canvas.images, dark);
                if let Some(pm) = raster::render_scene(&elements, bounds, look.2, None, &cx) {
                    let size = [pm.width() as usize, pm.height() as usize];
                    let image = egui::ColorImage::from_rgba_premultiplied(size, pm.data());
                    let texture = ctx.load_texture(format!("slide {}", f.id), image, egui::TextureOptions::LINEAR);
                    if self.slides.pictures.len() >= crate::sheets::LISTED {
                        self.slides.forget_pictures();
                    }
                    self.slides.pictures.insert(f.id.clone(), Picture { elements, bounds, look, texture });
                }
            }
        }
        let bg = color::resolve(&paper, dark);
        let painter = ui.painter();
        let round = CornerRadius::same(4);
        painter.rect_filled(r, round, Color32::from_rgb(bg.0, bg.1, bg.2));
        if let Some(p) = self.slides.pictures.get(&f.id) {
            let size = vec2((bounds.width() * fits) as f32, (bounds.height() * fits) as f32);
            let whole = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
            painter.image(p.texture.id(), Rect::from_center_size(r.center(), size), whole, Color32::WHITE);
        }
        let line = if lit { Stroke::new(2.0, accent(dark)) } else { ui.visuals().window_stroke };
        painter.rect_stroke(r, round, line, StrokeKind::Inside);
    }

    fn show_slide_name(&mut self, ui: &mut Ui, f: &Element, i: usize, r: Rect) {
        let font = egui::FontId::proportional(13.0);
        let color = ui.visuals().text_color();
        let number = ui.painter().text(r.left_center() + vec2(2.0, 0.0), Align2::LEFT_CENTER, i + 1, font.clone(), ui.visuals().weak_text_color());
        let r = r.with_min_x(number.right() + 8.0);
        let Some(n) = self.slides.rename.as_mut().filter(|n| n.id == f.id) else {
            let mut name = egui::text::LayoutJob::simple_singleline(visual(f.title()), font, color);
            name.wrap = egui::text::TextWrapping::truncate_at_width(r.width());
            let name = ui.painter().layout_job(name);
            let at: Pos2 = pos2(r.left(), r.center().y - name.size().y / 2.0);
            ui.painter().galley(at, name, color);
            return;
        };
        let Some(name) = n.show(ui, r.shrink2(vec2(0.0, 1.0)), 13.0) else { return };
        self.slides.rename = None;
        if let Some(name) = name.filter(|n| n != f.title()) {
            self.ed.edit(&f.id, |e| e.name = Some(name).filter(|n| !n.is_empty()));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(id: &str, x: f64, y: f64) -> Arc<Element> {
        Arc::new(Element { id: id.into(), x, y, width: 400.0, height: 300.0, ..Element::new(Kind::Frame) })
    }

    fn order(all: &[Arc<Element>]) -> String {
        slides(all).iter().map(|f| f.id.as_str()).collect()
    }

    #[test]
    fn slides_start_in_reading_order() {
        // not quite in line, as when drawn by hand
        let mut all = vec![frame("d", 500.0, 480.0), frame("b", 450.0, -20.0), frame("c", 0.0, 500.0), frame("a", 0.0, 0.0)];
        assert_eq!(order(&all), "abcd");
        for (i, n) in [(0, 1), (2, 2)] {
            set_place(Arc::make_mut(&mut all[i]), n);
        }
        assert_eq!(order(&all), "dcab", "those without a place come last");
        let again = Element::from_json(&all[0].to_json()).unwrap();
        assert_eq!(place(&again), Some(1.0), "it's kept in the file");
        assert!(slides(&[]).is_empty());
    }

    #[test]
    fn a_slide_has_what_lies_in_its_frame() {
        let shape = |id: &str, x: f64, frame: Option<&str>| {
            let e = Element::new(Kind::Rectangle);
            Arc::new(Element { id: id.into(), x, y: 10.0, width: 50.0, height: 50.0, frame_id: frame.map(Into::into), ..e })
        };
        let f = frame("f", 0.0, 0.0);
        let all = [shape("in", 10.0, Some("f")), shape("loose", 380.0, None), shape("other", 20.0, Some("g")), shape("far", 900.0, None), f.clone(), frame("g", 100.0, 0.0)];
        let ids: Vec<_> = contents(&all, &f).iter().map(|e| e.id.clone()).collect();
        assert_eq!(ids, ["in", "loose"]);
    }
}
