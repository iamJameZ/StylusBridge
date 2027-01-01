//! The page that's there while no drawing is open: to start one, or to go on with a recent one.

use crate::app::{App, Ask};
use crate::color;
use crate::geom::Bounds;
use crate::icons;
use crate::keys::Action;
use crate::lang::{fill, t, visual};
use crate::model::Scene;
use crate::raster;
use crate::shape;
use crate::ui::{BAR, ISSUES, accent, font_family};
use crate::update::VERSION;
use chrono::{DateTime, Datelike, Local};
use egui::{Align2, Color32, Context, CornerRadius, FontId, Rect, RichText, Sense, Stroke, StrokeKind, Ui, Vec2, pos2, vec2};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};
use std::time::SystemTime;

/// The largest a drawing is shown.
const PICTURE: Vec2 = vec2(240.0, 160.0);
/// How large the file of a drawing can be to get a picture.
const TOO_LARGE: u64 = 100_000_000;

/// What the app has for the page.
#[derive(Default)]
pub struct Home {
    /// Whether it's there. The only tab is empty then, and isn't shown.
    pub open: bool,
    logo: Option<egui::TextureHandle>,
    seen: HashMap<PathBuf, Seen>,
    /// What there are pictures of or will be, whether they're dark, and the pixels per point.
    asked: Option<(Vec<PathBuf>, bool, f32)>,
    answers: Option<Receiver<(PathBuf, Found)>>,
}

impl Home {
    /// How many of the recent drawings there's a picture of.
    pub fn pictures(&self) -> usize {
        self.seen.values().filter(|s| s.picture.is_some()).count()
    }
}

/// What there's to show of a file.
struct Seen {
    picture: Option<egui::TextureHandle>,
    paper: Color32,
    /// Nothing if the file isn't there.
    changed: Option<SystemTime>,
}

#[derive(Default)]
struct Found {
    picture: Option<egui::ColorImage>,
    paper: Option<Color32>,
    changed: Option<SystemTime>,
}

/// Reads a drawing and makes its picture.
fn look_at(path: &Path, dark: bool, pixels: f32) -> Found {
    let Some(file) = std::fs::metadata(path).ok().filter(|m| m.is_file()) else { return Found::default() };
    let changed = file.modified().ok().or(Some(SystemTime::UNIX_EPOCH));
    let text = (file.len() < TOO_LARGE).then_some(path).and_then(|p| std::fs::read_to_string(p).ok());
    let Some(scene) = text.and_then(|t| Scene::parse(&t).ok()) else { return Found { changed, ..Default::default() } };
    let paper = color::resolve(scene.background(), dark);
    let images = raster::Images::default();
    let cx = raster::Context { dark, canvas: scene.background(), files: &scene.files, images: &images };
    let b = scene.elements.iter().fold(Bounds::EMPTY, |b, e| b.union(shape::scene_bounds(e)));
    let picture = (!scene.elements.is_empty()).then(|| {
        let b = b.expand((b.width().max(b.height()) * 0.06).max(10.0));
        // small ones aren't blown up
        let fits = (PICTURE.x as f64 / b.width()).min(PICTURE.y as f64 / b.height()).min(1.0);
        raster::render_scene(&scene.elements, b, fits * pixels as f64, None, &cx)
    });
    let picture = picture.flatten().map(|p| {
        egui::ColorImage::from_rgba_premultiplied([p.width() as usize, p.height() as usize], p.data())
    });
    Found { picture, paper: Some(Color32::from_rgb(paper.0, paper.1, paper.2)), changed }
}

/// The day a file was changed, as short as it's clear.
fn day(changed: SystemTime) -> String {
    let (then, now) = (DateTime::<Local>::from(changed), Local::now());
    match (now.date_naive() - then.date_naive()).num_days() {
        0 => t("app.today", "today").into(),
        1 => t("app.yesterday", "yesterday").into(),
        // the names of the months are only there in English
        _ if crate::lang::code() != "en" => then.format("%Y-%m-%d").to_string(),
        _ if then.year() == now.year() => then.format("%-d %b").to_string(),
        _ => then.format("%-d %b %Y").to_string(),
    }
}

/// A text on one line, cut off where the room ends.
fn one_line(ui: &Ui, text: String, size: f32, color: Color32, width: f32) -> std::sync::Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::simple_singleline(text, FontId::proportional(size), color);
    job.wrap = egui::text::TextWrapping::truncate_at_width(width);
    ui.painter().layout_job(job)
}

/// One of the large buttons, with its shortcut at the end.
fn large_button(ui: &mut Ui, icon: &str, label: &str, keys: &str, first: bool) -> bool {
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 46.0), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, label));
    let v = ui.visuals().clone();
    let round = CornerRadius::same(8);
    let lit = resp.hovered() || resp.has_focus();
    let (fill, ink) = match first {
        true if v.dark_mode => (accent(true), Color32::from_rgb(0x12, 0x12, 0x12)),
        true => (accent(false), Color32::WHITE),
        false if lit => (v.widgets.hovered.bg_fill, v.text_color()),
        false => (v.widgets.inactive.bg_fill, v.text_color()),
    };
    ui.painter().rect_filled(r, round, if first && lit { fill.gamma_multiply(0.88) } else { fill });
    if resp.has_focus() {
        ui.painter().rect_stroke(r.expand(2.0), round, v.selection.stroke, StrokeKind::Outside);
    }
    let at = Rect::from_center_size(r.left_center() + vec2(24.0, 0.0), vec2(18.0, 18.0));
    icons::paint(ui.painter(), at, icon, ink, 1.4);
    let end = r.right_center() - vec2(14.0, 0.0);
    let keys = ui.painter().text(end, Align2::RIGHT_CENTER, keys, FontId::proportional(12.0), ink.gamma_multiply(0.7));
    let text = one_line(ui, label.into(), 15.0, ink, keys.left() - r.left() - 54.0);
    ui.painter().galley(pos2(r.left() + 44.0, r.center().y - text.size().y / 2.0), text, ink);
    resp.clicked()
}

impl App {
    /// Whether the page is there instead of a drawing.
    pub fn at_home(&self) -> bool {
        self.home.open
    }

    /// Has pictures made of the recent drawings, aside, as they can be on a drive that's slow or gone.
    fn look_at_recent(&mut self, ctx: &Context) {
        let wanted = (self.prefs.recent.clone(), self.prefs.dark, ctx.pixels_per_point());
        if self.home.asked.as_ref() != Some(&wanted) {
            let (send, receive) = channel();
            let (paths, dark, pixels) = wanted.clone();
            let ctx = ctx.clone();
            std::thread::spawn(move || {
                for p in paths {
                    // a file that can't be drawn mustn't take the others with it
                    let found = std::panic::catch_unwind(|| look_at(&p, dark, pixels)).unwrap_or_default();
                    if send.send((p, found)).is_err() {
                        return;
                    }
                    ctx.request_repaint();
                }
            });
            self.home.answers = Some(receive);
            self.home.asked = Some(wanted);
        }
        let empty = color::resolve("#ffffff", self.prefs.dark);
        let empty = Color32::from_rgb(empty.0, empty.1, empty.2);
        for (path, f) in self.home.answers.iter().flat_map(|a| a.try_iter()) {
            let picture = f.picture.map(|i| ctx.load_texture(path.to_string_lossy(), i, egui::TextureOptions::LINEAR));
            self.home.seen.insert(path, Seen { picture, paper: f.paper.unwrap_or(empty), changed: f.changed });
        }
    }

    pub fn show_home(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        let whole = ui.max_rect();
        // what's put in a drawing from here has to know its size
        self.canvas.rect = whole;
        self.look_at_recent(&ctx);
        ui.painter().rect_filled(whole, 0.0, ui.visuals().panel_fill);
        let room = whole.with_min_y(whole.top() + BAR);
        let side = if room.width() < 900.0 { 24.0 } else { 56.0 };
        let width = (room.width() - 2.0 * side).min(1080.0);
        let top = (room.height() * 0.09).clamp(14.0, 72.0);
        let page = Rect::from_x_y_ranges(
            room.center().x - width / 2.0..=room.center().x + width / 2.0,
            room.top() + top..=room.bottom() - 14.0,
        );
        let (body, foot) = page.split_top_bottom_at_y(page.bottom() - 28.0);
        let body = body.with_max_y(body.bottom() - 12.0);
        let begin = body.with_max_x(body.left() + (width * 0.36).min(300.0));
        let gap = if side > 30.0 { 40.0 } else { 20.0 };
        let recent = body.with_min_x(begin.right() + 2.0 * gap);
        ui.painter().vline(begin.right() + gap, body.y_range(), ui.visuals().window_stroke);
        let part = |ui: &mut Ui, r: Rect| ui.new_child(egui::UiBuilder::new().max_rect(r));
        self.show_beginning(&mut part(ui, begin));
        self.show_recent(&mut part(ui, recent));
        self.show_foot(&mut part(ui, foot));
    }

    fn show_beginning(&mut self, ui: &mut Ui) {
        let (width, height) = (ui.available_width(), ui.available_height());
        let color = accent(ui.visuals().dark_mode);
        ui.spacing_mut().item_spacing = vec2(8.0, 10.0);
        let hello = t("app.hello", "Hello!");
        let (r, resp) = ui.allocate_exact_size(vec2(width, 56.0), Sense::hover());
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, hello));
        let logo = self.home.logo.get_or_insert_with(|| {
            let size = (48.0 * ui.ctx().pixels_per_point()).round() as u32;
            let image = egui::ColorImage::from_rgba_premultiplied([size as usize; 2], icons::app_icon(size).data());
            ui.ctx().load_texture("logo", image, egui::TextureOptions::LINEAR)
        });
        let at = Rect::from_center_size(r.left_center() + vec2(24.0, 0.0), vec2(48.0, 48.0));
        ui.painter().image(logo.id(), at, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
        // smaller where the word is a long one
        let word = |size: f32| ui.painter().layout_no_wrap(hello.into(), FontId::new(size, font_family(5)), color);
        let whole = word(44.0);
        let fits = (width - 62.0) / whole.size().x;
        let whole = if fits < 1.0 { word((44.0 * fits).floor()) } else { whole };
        ui.painter().galley(pos2(r.left() + 62.0, r.center().y - whole.size().y / 2.0), whole, color);
        let weak = ui.visuals().weak_text_color();
        crate::ui::wrapped(ui, crate::lang::plain("app.draw_what", "What do you want to draw today?"), |t| t.size(15.0).color(weak));
        ui.add_space(8.0);
        if large_button(ui, icons::PLUS, t("app.new_drawing", "New drawing"), &self.keys(Action::New), true) {
            self.new_tab();
        }
        if large_button(ui, icons::FOLDER, t("app.open_file", "Open a file..."), &self.keys(Action::Open), false) {
            self.ask = Some(Ask::Open);
        }
        ui.add_space(6.0);
        // files can be dropped anywhere, so it's no loss where there's no room
        if ui.available_height() < 64.0 || height < 300.0 {
            return;
        }
        let r = ui.allocate_exact_size(vec2(width, 64.0), Sense::hover()).0.shrink(1.0);
        let over = ui.ctx().input(|i| !i.raw.hovered_files.is_empty());
        let line = Stroke::new(if over { 2.0 } else { 1.0 }, if over { color } else { weak.gamma_multiply(0.7) });
        let corners = [r.left_top(), r.right_top(), r.right_bottom(), r.left_bottom(), r.left_top()];
        ui.painter().extend(egui::Shape::dashed_line(&corners, line, 6.0, 5.0));
        let text = one_line(ui, t("app.drop_here", "or drop a file here").into(), 13.0, weak, r.width() - 16.0);
        ui.painter().galley(r.center() - text.size() / 2.0, text, weak);
    }

    fn show_recent(&mut self, ui: &mut Ui) {
        let dark = ui.visuals().dark_mode;
        let weak = ui.visuals().weak_text_color();
        let files = self.prefs.recent.clone();
        ui.horizontal(|ui| {
            ui.set_height(30.0);
            ui.label(RichText::new(t("app.recent", "Recent")).size(20.0));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                // where the pictures end
                ui.add_space(8.0);
                let clear = RichText::new(t("app.clear_recent", "Clear list")).color(accent(dark));
                if !files.is_empty() && ui.add(egui::Button::new(clear).frame(false)).clicked() {
                    self.prefs.recent.clear();
                    self.save_preferences();
                }
            });
        });
        ui.add_space(8.0);
        if files.is_empty() {
            ui.add_space((ui.available_height() * 0.3).max(0.0));
            ui.vertical_centered(|ui| {
                ui.label(RichText::new(t("app.no_recent", "No recent drawings")).size(16.0));
                let about = t("app.no_recent_about", "Files opened from disk will show here");
                ui.label(RichText::new(about).size(13.0).color(weak));
            });
            return;
        }
        let mut open = None;
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            const GAP: f32 = 20.0;
            const TEXTS: f32 = 48.0;
            // the scroll bar is over what's at the right
            let room = ui.available_width() - 8.0;
            let columns = (((room + GAP) / (160.0 + GAP)) as usize).max(1);
            let width = ((room + GAP) / columns as f32 - GAP).min(PICTURE.x);
            let size = vec2(width, (width * PICTURE.y / PICTURE.x).round() + TEXTS);
            ui.spacing_mut().item_spacing = vec2(GAP, 14.0);
            for row in files.chunks(columns) {
                ui.horizontal(|ui| {
                    for p in row {
                        let (r, resp) = ui.allocate_exact_size(size, Sense::click());
                        self.show_file(ui, p, r.with_max_y(r.bottom() - TEXTS), &resp);
                        if resp.gained_focus() {
                            resp.scroll_to_me(None);
                        }
                        if resp.on_hover_text(p.display().to_string()).clicked() {
                            open = Some(p.clone());
                        }
                    }
                });
            }
        });
        if let Some(p) = open {
            self.open_path(ui.ctx(), &p);
        }
    }

    /// A recent drawing: its picture, and below it its name, folder and day.
    fn show_file(&self, ui: &Ui, path: &Path, r: Rect, resp: &egui::Response) {
        let v = ui.visuals();
        let name = visual(&path.file_stem().unwrap_or_default().to_string_lossy());
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &name));
        let seen = self.home.seen.get(path);
        let gone = seen.is_some_and(|s| s.changed.is_none());
        let round = CornerRadius::same(8);
        ui.painter().rect_filled(r, round, seen.map_or(v.widgets.inactive.bg_fill, |s| s.paper));
        if let Some(p) = seen.and_then(|s| s.picture.as_ref()) {
            let size = p.resolution_vec2() / ui.ctx().pixels_per_point() * (r.width() / PICTURE.x);
            let all = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
            ui.painter().image(p.id(), Rect::from_center_size(r.center(), size), all, Color32::WHITE);
        }
        let lit = resp.hovered() || resp.has_focus();
        let edge = if v.dark_mode { Color32::from_white_alpha(36) } else { Color32::from_black_alpha(36) };
        let line = if lit { Stroke::new(2.0, accent(v.dark_mode)) } else { Stroke::new(1.0, edge) };
        ui.painter().rect_stroke(r, round, line, StrokeKind::Inside);
        let folder = path.parent().and_then(|p| p.file_name()).unwrap_or_default().to_string_lossy().into_owned();
        let about = match seen.map(|s| s.changed) {
            Some(None) => t("app.missing", "Not on this computer").into(),
            Some(Some(at)) if folder.is_empty() => day(at),
            Some(Some(at)) => format!("{} · {}", visual(&folder), day(at)),
            None => visual(&folder),
        };
        let color = if gone { v.weak_text_color() } else { v.text_color() };
        let name = one_line(ui, name, 14.0, color, r.width() - 4.0);
        ui.painter().galley(r.left_bottom() + vec2(2.0, 6.0), name, color);
        let about = one_line(ui, about, 12.0, v.weak_text_color(), r.width() - 4.0);
        ui.painter().galley(r.left_bottom() + vec2(2.0, 26.0), about, color);
    }

    fn show_foot(&mut self, ui: &mut Ui) {
        let weak = ui.visuals().weak_text_color();
        ui.horizontal_centered(|ui| {
            ui.spacing_mut().button_padding.x = 0.0;
            let issue = RichText::new(t("helpDialog.github", "Report an issue")).size(13.0).color(weak);
            let issue = ui.add(egui::Button::new(issue).frame(false));
            if issue.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                self.open_page(ISSUES);
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let version = fill("app.version", "Version {number}", &[("number", VERSION)]);
                ui.label(RichText::new(version).size(13.0).color(weak));
            });
        });
    }
}
