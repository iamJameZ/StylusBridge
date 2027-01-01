//! The public libraries on Excalidraw's site, in a window over the drawing. Nothing is asked of the
//! site before that's opened.

use crate::ai::{aside, unreachable};
use crate::app::{App, Dialog};
use crate::icons;
use crate::lang::{code, fill, plain, t, visual};
use crate::library::Origin;
use crate::ui::{accent, first_button, icon_button};
use crate::update::get;
use egui::{Color32, Context, CornerRadius, FontId, Margin, Rect, RichText, Sense, Stroke, StrokeKind, Ui, Vec2, pos2, vec2};
use serde_json::Value;
use std::collections::HashMap;
use std::sync::mpsc::Receiver;

const SITE: &str = "https://libraries.excalidraw.com";
/// More than any of them has.
const LARGEST: u64 = 64 << 20;
/// How many pictures are asked for at once.
const AT_ONCE: usize = 6;
const PICTURE: f32 = 112.0;
const TEXTS: f32 = 78.0;

/// A library that can be added.
#[derive(Clone, Debug, PartialEq)]
struct Entry {
    name: String,
    about: String,
    authors: String,
    /// The addresses of the library and of its picture.
    source: String,
    preview: String,
    created: String,
    /// How often it was downloaded, if the site counted.
    count: Option<u64>,
    /// All that can be searched for.
    words: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Sort {
    #[default]
    Popular,
    Newest,
    Name,
}

#[derive(Default)]
enum List {
    #[default]
    Unknown,
    Coming(Receiver<Result<Vec<Entry>, String>>),
    Here(Vec<Entry>),
    Failed(String),
}

enum Picture {
    Coming(Receiver<Option<egui::ColorImage>>),
    Here(Option<egui::TextureHandle>),
}

/// What the app has for the window.
#[derive(Default)]
pub struct Browse {
    /// Another site, for tests.
    pub site: Option<String>,
    list: List,
    search: String,
    sort: Sort,
    pictures: HashMap<String, Picture>,
    adding: HashMap<String, (Origin, Receiver<Result<String, String>>)>,
}

/// An address on the site. The names in it can have any letters.
fn address(site: &str, path: &str) -> String {
    let mut out = format!("{site}/libraries/");
    for b in path.bytes() {
        match b {
            b if b.is_ascii_alphanumeric() || matches!(b, b'/' | b'-' | b'_' | b'.' | b'~') => out.push(b as char),
            b => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

fn read_list(list: &Value, counts: &Value) -> Option<Vec<Entry>> {
    let entry = |v: &Value| {
        let text = |k: &str| v[k].as_str().unwrap_or_default().trim().to_string();
        let source = text("source");
        // nothing outside of the site's folder
        let safe = |p: &str| !p.is_empty() && !p.split(['/', '\\']).any(|p| p == "..");
        let names = |v: &Value| v.as_array().into_iter().flatten().filter_map(|n| n.as_str()).collect::<Vec<_>>().join(" ");
        let authors: Vec<&str> = v["authors"].as_array().into_iter().flatten().filter_map(|a| a["name"].as_str()).collect();
        let authors = authors.join(", ");
        let key = source.trim_end_matches(".excalidrawlib").replace('/', "-").to_lowercase();
        let (name, about) = (text("name"), text("description"));
        let words = format!("{name} {authors} {about} {}", names(&v["itemNames"])).to_lowercase();
        let count = counts[&key]["total"].as_u64();
        let e = Entry { preview: text("preview"), created: text("created"), name, about, authors, source, count, words };
        (safe(&e.source) && !e.name.is_empty()).then_some(e)
    };
    Some(list.as_array()?.iter().filter_map(entry).collect())
}

fn read_text(site: &str, address: &str) -> Result<String, String> {
    let mut answer = get(site, address, 60)?;
    answer.body_mut().with_config().limit(LARGEST).read_to_string().map_err(|e| unreachable(e.to_string()))
}

fn look(site: &str) -> Result<Vec<Entry>, String> {
    let json = |name: &str| -> Result<Value, String> {
        let text = read_text(site, &format!("{site}/{name}"))?;
        serde_json::from_str(&text).map_err(|e| unreachable(e.to_string()))
    };
    let list = std::thread::scope(|s| {
        // it does without
        let counts = s.spawn(|| json("stats.json").unwrap_or_default());
        let list = json("libraries.json")?;
        Ok::<_, String>(read_list(&list, &counts.join().unwrap_or_default()))
    })?;
    list.filter(|l| !l.is_empty()).ok_or_else(|| unreachable("libraries.json".into()))
}

/// Reads a picture and makes it as large as it's shown.
fn small_picture(bytes: &[u8], room: [u32; 2]) -> Option<egui::ColorImage> {
    let img = image::load_from_memory(bytes).ok()?;
    let img = if img.width() > room[0] || img.height() > room[1] { img.thumbnail(room[0], room[1]) } else { img };
    let img = img.into_rgba8();
    Some(egui::ColorImage::from_rgba_unmultiplied([img.width() as usize, img.height() as usize], img.as_raw()))
}

/// The ones that are looked for, in order.
fn chosen<'a>(list: &'a [Entry], search: &str, sort: Sort) -> Vec<&'a Entry> {
    let words: Vec<String> = search.split_whitespace().map(str::to_lowercase).collect();
    let mut found: Vec<&Entry> = list.iter().filter(|e| words.iter().all(|w| e.words.contains(w))).collect();
    match sort {
        Sort::Popular => found.sort_by_key(|e| std::cmp::Reverse(e.count)),
        Sort::Newest => found.sort_by(|a, b| b.created.cmp(&a.created)),
        Sort::Name => found.sort_by_key(|e| e.name.to_lowercase()),
    }
    found
}

/// A number with its thousands apart, as it's done where the language is spoken.
fn grouped(n: u64) -> String {
    let between = match &code()[..2] {
        "en" | "he" | "hi" | "ja" | "ko" | "zh" => ',',
        "de" | "es" | "eu" | "id" | "it" | "nl" | "pt" | "ro" | "sl" | "tr" => '.',
        _ => '\u{a0}',
    };
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(between);
        }
        out.push(c);
    }
    out
}

impl App {
    pub fn browse_libraries(&mut self, ctx: &Context) {
        self.settle();
        self.dialog = Some(Dialog::Libraries);
        self.library.browse.search.clear();
        if !matches!(self.library.browse.list, List::Here(_) | List::Coming(_)) {
            self.look_for_libraries(ctx);
        }
    }

    fn look_for_libraries(&mut self, ctx: &Context) {
        let site = self.site();
        self.library.browse.list = List::Coming(aside(ctx, move || look(&site)));
    }

    fn site(&self) -> String {
        self.library.browse.site.clone().unwrap_or_else(|| SITE.into())
    }

    /// Takes in what was downloaded.
    pub(crate) fn hear_libraries(&mut self, ctx: &Context) {
        let b = &mut self.library.browse;
        if let List::Coming(c) = &b.list
            && let Ok(found) = c.try_recv()
        {
            b.list = match found {
                Ok(l) => List::Here(l),
                Err(e) => List::Failed(e),
            };
        }
        for (source, p) in &mut b.pictures {
            if let Picture::Coming(c) = p
                && let Ok(image) = c.try_recv()
            {
                *p = Picture::Here(image.map(|i| ctx.load_texture(source, i, egui::TextureOptions::LINEAR)));
            }
        }
        let done: Vec<(Origin, Result<String, String>)> =
            b.adding.values().filter_map(|(o, c)| Some((o.clone(), c.try_recv().ok()?))).collect();
        for (origin, text) in done {
            self.library.browse.adding.remove(&origin.source);
            let name = origin.name.clone();
            if let Err(e) = text.and_then(|t| self.library.add_public(origin, &t)) {
                self.say(ctx, crate::app::cant_open(&name, &e));
            }
        }
    }

    /// The window. Gives whether it stays.
    pub(crate) fn show_libraries(&mut self, ui: &mut Ui) -> bool {
        let ctx = ui.ctx().clone();
        let screen = ctx.content_rect().size();
        let size = vec2((screen.x - 90.0).min(860.0), (screen.y - 90.0).min(680.0));
        ui.set_width(size.x);
        ui.set_height(size.y);
        let mut stays = true;
        ui.horizontal(|ui| {
            ui.heading(t("app.libraries", "Libraries"));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if icon_button(ui, icons::CLOSE, t("buttons.close", "Close"), false, true, 26.0, "").clicked() {
                    stays = false;
                }
            });
        });
        match &self.library.browse.list {
            List::Here(_) => {}
            List::Failed(reason) => {
                let reason = visual(reason);
                ui.add_space((ui.available_height() * 0.35).max(0.0));
                ui.vertical_centered(|ui| {
                    let failed = t("app.libraries_failed", "The libraries couldn't be loaded.");
                    ui.label(RichText::new(failed).size(15.0)).on_hover_text(reason);
                    ui.label(RichText::new(t("app.check_internet", "Check your internet connection and try again.")).weak());
                    ui.add_space(8.0);
                    if first_button(ui, t("app.try_again", "Try again"), vec2(120.0, 32.0)).clicked() {
                        self.look_for_libraries(&ctx);
                    }
                });
                return stays;
            }
            _ => {
                ui.add_space((ui.available_height() * 0.4).max(0.0));
                ui.vertical_centered(|ui| ui.spinner());
                return stays;
            }
        }
        // lent, so that what's below can change the app
        let List::Here(list) = std::mem::take(&mut self.library.browse.list) else { return stays };
        self.libraries_bar(ui, list.len());
        ui.add_space(2.0);
        let found = chosen(&list, &self.library.browse.search, self.library.browse.sort);
        if found.is_empty() {
            ui.label(RichText::new(t("library.search.noResults", "No matching items found...")).weak());
        }
        let scroll = egui::ScrollArea::vertical().auto_shrink([false, false]);
        // what's looked for starts at the top
        let id = (&self.library.browse.search, self.library.browse.sort as u8);
        scroll.id_salt(id).show(ui, |ui| self.library_cards(ui, &found));
        drop(found);
        self.library.browse.list = List::Here(list);
        stays
    }

    fn libraries_bar(&mut self, ui: &mut Ui, all: usize) {
        ui.horizontal(|ui| {
            let sorts = [
                (Sort::Popular, t("app.popular", "Popular")),
                (Sort::Newest, t("app.newest", "Newest")),
                (Sort::Name, t("labels.name", "Name")),
            ];
            let font = egui::TextStyle::Button.resolve(ui.style());
            let wide = |s: &str| ui.painter().layout_no_wrap(s.into(), font.clone(), Color32::BLACK).size().x;
            let each = sorts.iter().map(|s| wide(s.1)).fold(60.0, f32::max) + 20.0;
            let hint = fill("app.search_libraries", "Search {count} libraries", &[("count", &all.to_string())]);
            let b = &mut self.library.browse;
            let width = (ui.available_width() - 3.0 * each - 34.0).max(80.0);
            let edit = egui::TextEdit::singleline(&mut b.search).hint_text(hint).margin(Margin::symmetric(10, 7));
            let edit = ui.add(edit.desired_width(width));
            if ui.memory(|m| m.focused().is_none()) && !edit.lost_focus() {
                edit.request_focus();
            }
            let v = ui.visuals().clone();
            egui::Frame::new().fill(v.widgets.inactive.bg_fill).corner_radius(8).inner_margin(3).show(ui, |ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                for (sort, name) in sorts {
                    let on = b.sort == sort;
                    let (r, resp) = ui.allocate_exact_size(vec2(each, 27.0), Sense::click());
                    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, on, name));
                    if on {
                        ui.painter().rect_filled(r, 6.0, v.panel_fill);
                    }
                    if resp.has_focus() {
                        ui.painter().rect_stroke(r, 6.0, v.selection.stroke, StrokeKind::Inside);
                    }
                    let color = if on { accent(v.dark_mode) } else { v.text_color() };
                    ui.painter().text(r.center(), egui::Align2::CENTER_CENTER, name, font.clone(), color);
                    if resp.clicked() {
                        b.sort = sort;
                    }
                }
            });
        });
    }

    fn library_cards(&mut self, ui: &mut Ui, found: &[&Entry]) {
        const GAP: f32 = 12.0;
        let added: Vec<String> = self.library.origins().into_iter().map(|o| o.source).collect();
        let room = ui.available_width() - 10.0;
        let columns = (((room + GAP) / (220.0 + GAP)) as usize).max(1);
        let width = ((room + GAP) / columns as f32 - GAP).floor();
        ui.spacing_mut().item_spacing = Vec2::splat(GAP);
        for row in found.chunks(columns) {
            let (r, _) = ui.allocate_exact_size(vec2(room, PICTURE + TEXTS), Sense::hover());
            if !ui.is_rect_visible(r) {
                continue;
            }
            for (n, e) in row.iter().enumerate() {
                let at = pos2(r.left() + n as f32 * (width + GAP), r.top());
                self.library_card(ui, e, Rect::from_min_size(at, vec2(width, r.height())), added.contains(&e.source));
            }
        }
    }

    fn library_card(&mut self, ui: &mut Ui, e: &Entry, r: Rect, added: bool) {
        let ctx = ui.ctx().clone();
        let v = ui.visuals().clone();
        let weak = v.weak_text_color();
        ui.painter().rect_stroke(r, 10.0, v.window_stroke, StrokeKind::Inside);
        // the pictures are made for white
        let frame = Rect::from_min_size(r.min, vec2(r.width(), PICTURE)).shrink(7.0);
        let paper = if v.dark_mode { Color32::from_gray(0xe6) } else { Color32::WHITE };
        ui.painter().rect(frame, CornerRadius::same(6), paper, v.window_stroke, StrokeKind::Inside);
        self.library_picture(ui, e, frame.shrink(6.0));

        let line = |s: String, size: f32, color: Color32, width: f32| {
            let mut job = egui::text::LayoutJob::simple_singleline(s, FontId::proportional(size), color);
            job.wrap = egui::text::TextWrapping::truncate_at_width(width);
            ui.painter().layout_job(job)
        };
        let at = r.min + vec2(10.0, PICTURE);
        let width = r.width() - 20.0;
        ui.painter().galley(at, line(visual(&e.name), 14.0, v.text_color(), width), v.text_color());
        let by = fill("app.by", "by {author}", &[("author", &e.authors)]);
        ui.painter().galley(at + vec2(0.0, 20.0), line(by, 12.0, weak, width), weak);
        if let Some(n) = e.count {
            let count = fill("app.downloads", "{count} downloads", &[("count", &grouped(n))]);
            ui.painter().galley(at + vec2(0.0, 47.0), line(count, 12.0, weak, width - 90.0), weak);
        }
        let about = ui.interact(r, ui.scope_id().with(&e.source), Sense::hover());
        let button = Rect::from_min_size(pos2(r.right() - 94.0, at.y + 40.0), vec2(84.0, 28.0));
        self.library_button(ui, &ctx, e, button, added);
        // an open hint would keep the button's from showing
        let on_button = added && ctx.input(|i| i.pointer.hover_pos()).is_some_and(|p| button.contains(p));
        if !e.about.is_empty() && !on_button {
            about.on_hover_text(visual(&e.about));
        }
    }

    fn library_button(&mut self, ui: &mut Ui, ctx: &Context, e: &Entry, r: Rect, added: bool) {
        let v = ui.visuals().clone();
        let color = accent(v.dark_mode);
        let resp = ui.interact(r, ui.scope_id().with((&e.source, "add")), Sense::click());
        if self.library.browse.adding.contains_key(&e.source) {
            ui.put(r, egui::Spinner::new().size(16.0));
            return;
        }
        let name = if added { t("app.added", "Added") } else { t("app.add", "Add") };
        resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, added, format!("{name} {}", e.name)));
        let ink = if v.dark_mode { Color32::from_rgb(0x12, 0x12, 0x12) } else { Color32::WHITE };
        let (fill, ink) = if added { (v.widgets.active.bg_fill, color) } else { (color, ink) };
        let fill = if resp.hovered() { fill.gamma_multiply(0.88) } else { fill };
        ui.painter().rect_filled(r, 6.0, fill);
        if resp.has_focus() {
            ui.painter().rect_stroke(r.expand(2.0), 7.0, Stroke::new(1.5, color), StrokeKind::Outside);
        }
        let mut job = egui::text::LayoutJob::simple_singleline(name.into(), FontId::proportional(13.0), ink);
        job.wrap = egui::text::TextWrapping::truncate_at_width(r.width() - if added { 26.0 } else { 8.0 });
        let text = ui.painter().layout_job(job);
        let tick = if added { 18.0 } else { 0.0 };
        let start = r.center().x - (text.size().x + tick) / 2.0;
        if added {
            let at = Rect::from_center_size(pos2(start + 6.0, r.center().y), vec2(13.0, 13.0));
            icons::paint(ui.painter(), at, icons::TICK, ink, 1.6);
        }
        ui.painter().galley(pos2(start + tick, r.center().y - text.size().y / 2.0), text, ink);
        let hint = if added { t("app.remove_library", "Click to remove its items from your library") } else { "" };
        let resp = if hint.is_empty() { resp } else { resp.on_hover_text(hint) };
        if !resp.clicked() {
            return;
        }
        if added {
            if let Err(e) = self.library.remove_public(&e.source) {
                let failed = plain("alerts.errorRemovingFromLibrary", "Couldn't remove item from the library");
                self.say(ctx, visual(&format!("{failed}: {e}")));
            }
            return;
        }
        let site = self.site();
        let address = address(&site, &e.source);
        let origin = Origin { source: e.source.clone(), name: e.name.clone(), authors: e.authors.clone(), ..Default::default() };
        let text = aside(ctx, move || read_text(&site, &address));
        self.library.browse.adding.insert(e.source.clone(), (origin, text));
    }

    fn library_picture(&mut self, ui: &mut Ui, e: &Entry, r: Rect) {
        let site = self.site();
        let pictures = &mut self.library.browse.pictures;
        match pictures.get(&e.source) {
            Some(Picture::Here(Some(p))) => {
                let size = p.resolution_vec2() / ui.ctx().pixels_per_point();
                let size = size * (r.width() / size.x).min(r.height() / size.y).min(1.0);
                let whole = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
                ui.painter().image(p.id(), Rect::from_center_size(r.center(), size), whole, Color32::WHITE);
            }
            Some(_) => {}
            None if pictures.values().filter(|p| matches!(p, Picture::Coming(_))).count() >= AT_ONCE => {}
            None => {
                let address = address(&site, &e.preview);
                let k = ui.ctx().pixels_per_point();
                let room = [(r.width() * k) as u32, (r.height() * k) as u32];
                let coming = aside(ui.ctx(), move || {
                    let mut answer = get(&site, &address, 60).ok()?;
                    let bytes = answer.body_mut().with_config().limit(LARGEST).read_to_vec().ok()?;
                    small_picture(&bytes, room)
                });
                pictures.insert(e.source.clone(), Picture::Coming(coming));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn list() -> Vec<Entry> {
        let list = json!([
            { "name": "Clouds", "authors": [{ "name": "Ann" }], "source": "ann/Clouds.excalidrawlib", "preview": "ann/c.png",
              "created": "2021-01-02", "itemNames": ["Server", "Lambda"] },
            { "name": "arrows", "authors": [{ "name": "Bo" }, { "name": "Cy" }], "source": "bo/arrows.excalidrawlib",
              "description": "Pointers", "created": "2023-05-01" },
            { "name": "Old", "authors": [], "source": "old/old.excalidrawlib", "created": "2020-01-01" },
            { "name": "Bad", "source": "../../x.excalidrawlib" }, { "source": "no/name.excalidrawlib" }, 5,
        ]);
        read_list(&list, &json!({ "ann-clouds": { "total": 5 }, "old-old": { "total": 1200 } })).unwrap()
    }

    #[test]
    fn libraries_are_found_and_sorted() {
        let all = list();
        let names = |search: &str, sort| chosen(&all, search, sort).iter().map(|e| e.name.as_str()).collect::<Vec<_>>().join(" ");
        assert_eq!(names("", Sort::Popular), "Old Clouds arrows");
        assert_eq!(names("", Sort::Newest), "arrows Clouds Old");
        assert_eq!(names("", Sort::Name), "arrows Clouds Old");
        assert_eq!(names("lambda", Sort::Popular), "Clouds");
        assert_eq!(names("CY point", Sort::Popular), "arrows");
        assert_eq!(names("nothing", Sort::Popular), "");
        assert_eq!(read_list(&json!({}), &json!({})), None);
    }

    #[test]
    fn addresses_and_numbers_are_written() {
        assert_eq!(address("https://x", "a b/ü%.excalidrawlib"), "https://x/libraries/a%20b/%C3%BC%25.excalidrawlib");
        assert_eq!([5, 999, 1200, 201634].map(grouped), ["5", "999", "1,200", "201,634"]);
        crate::lang::set("fr-FR");
        assert_eq!(grouped(1234567), "1\u{a0}234\u{a0}567");
    }
}
