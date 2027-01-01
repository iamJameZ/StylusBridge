//! Finding texts and the names of frames on the canvas.

use crate::app::App;
use crate::canvas::Canvas;
use crate::editor::Snapshot;
use crate::geom::*;
use crate::icons;
use crate::lang::t;
use crate::model::*;
use crate::shape;
use crate::side::Side;
use crate::text;
use crate::ui::{accent, icon_button, search_box};
use egui::{Color32, FontId, Key, Modifiers, Sense, Stroke, StrokeKind, TextFormat, Ui, vec2};
use std::sync::Arc;

/// Smaller texts than this aren't legible, in pixels.
const LEGIBLE: f64 = 14.0;

#[derive(Default)]
pub struct Find {
    pub open: bool,
    text: String,
    found: Vec<Match>,
    /// The one that's shown.
    at: Option<usize>,
    /// What was looked for, and where.
    seen: Option<(String, Snapshot)>,
    /// It's to get the keyboard.
    fresh: bool,
    /// The list has to scroll to the one that's shown.
    scroll: bool,
}

struct Match {
    id: String,
    /// For a frame it's its name, which is as large at every zoom.
    frame: bool,
    /// Where it is, relative to the element's corner: one for each line it's on.
    lines: Vec<Bounds>,
    /// What's before it, itself, and what's after.
    parts: [String; 3],
}

fn lower(c: char) -> char {
    c.to_lowercase().next().unwrap_or(c)
}

/// Where a text is found in another, whatever the case.
fn places(all: &[char], wanted: &[char]) -> Vec<usize> {
    let mut out = vec![];
    let mut i = 0;
    while !wanted.is_empty() && i + wanted.len() <= all.len() {
        if all[i..i + wanted.len()].iter().zip(wanted).all(|(a, b)| lower(*a) == lower(*b)) {
            out.push(i);
            i += wanted.len();
        } else {
            i += 1;
        }
    }
    out
}

/// The line and the place in it of each character of a text, once it's broken into lines. Spaces
/// where a line ends are in none.
fn on_lines(source: &[char], lines: &[Vec<char>]) -> Vec<Option<(usize, usize)>> {
    let (mut line, mut at) = (0, 0);
    let mut out = vec![];
    for c in source {
        while at >= lines[line].len() && line + 1 < lines.len() && lines[line + 1].first() == Some(c) {
            (line, at) = (line + 1, 0);
        }
        let here = lines[line].get(at) == Some(c);
        out.push(here.then_some((line, at)));
        at += usize::from(here);
    }
    out
}

/// A few words around what was found.
fn excerpt(all: &[char], start: usize, len: usize) -> [String; 3] {
    let words = |c: &[char]| c.iter().collect::<String>().split_whitespace().collect::<Vec<_>>().join(" ");
    let from = start.saturating_sub(20);
    let from = if from == 0 { 0 } else { (from..start).find(|i| all[*i].is_whitespace()).unwrap_or(from) };
    let to = (start + len + 40).min(all.len());
    let space = |c: Option<&char>| if c.is_some_and(|c| c.is_whitespace()) { " " } else { "" };
    let (before, after) = (&all[from..start], &all[start + len..to]);
    [
        format!("{}{}{}", if from > 0 { "…" } else { "" }, words(before), if before.is_empty() { "" } else { space(before.last()) }),
        all[start..start + len].iter().collect(),
        format!("{}{}{}", space(after.first()), words(after), if to < all.len() { "…" } else { "" }),
    ]
}

fn matches_in(e: &Element, wanted: &[char]) -> Vec<Match> {
    let frame = e.kind == Kind::Frame;
    let source = if frame { e.title() } else { e.source_text() };
    let all: Vec<char> = source.chars().collect();
    let found = places(&all, wanted);
    if found.is_empty() {
        return vec![];
    }
    let shown = if frame { source } else { e.shown_text() };
    let lines: Vec<Vec<char>> = shown.split('\n').map(|l| l.chars().collect()).collect();
    let at = on_lines(&all, &lines);
    let (font, size, height) = if frame { (2, 14.0, 17.5) } else { (e.font(), e.size(), e.size() * e.line_height()) };
    let width = |c: &[char]| text::line_width(font, size, &c.iter().collect::<String>());
    let one = |start: usize| {
        let mut areas: Vec<(usize, usize, usize)> = vec![];
        for (line, i) in at[start..start + wanted.len()].iter().flatten() {
            match areas.last_mut() {
                Some(a) if a.0 == *line => a.2 = i + 1,
                _ => areas.push((*line, *i, i + 1)),
            }
        }
        let area = |(line, from, to): (usize, usize, usize)| {
            let l = &lines[line];
            let free = e.width - width(l);
            let x = match e.text_align.as_deref() {
                Some("center") if !frame => free / 2.0,
                Some("right") if !frame => free,
                _ => 0.0,
            };
            let top = if frame { -3.0 - height } else { line as f64 * height };
            let places = text::places(font, size, &l.iter().collect::<String>(), e.direction()).0;
            let (x1, x2) = places[from..to].iter().fold((f64::MAX, f64::MIN), |(a, b), p| (a.min(p.left), b.max(p.right)));
            Bounds { x1: x + x1, y1: top, x2: x + x2, y2: top + height }
        };
        let lines: Vec<Bounds> = areas.into_iter().map(area).collect();
        Match { id: e.id.clone(), frame, lines, parts: excerpt(&all, start, wanted.len()) }
    };
    found.into_iter().map(one).filter(|m| !m.lines.is_empty()).collect()
}

/// The corners of an area of a match, on the screen.
fn corners(canvas: &Canvas, e: &Element, m: &Match, b: Bounds) -> Vec<egui::Pos2> {
    if m.frame {
        let o = canvas.to_screen([e.x, e.y]);
        return b.corners().map(|p| o + vec2(p[0] as f32, p[1] as f32)).to_vec();
    }
    let c = shape::center(e);
    b.corners().map(|p| canvas.to_screen(rotate(add(p, [e.x, e.y]), c, e.angle))).to_vec()
}

impl App {
    /// Shows the panel, ready to write in.
    pub fn open_find(&mut self) {
        self.open_side(Some(Side::Find));
        self.find.fresh = true;
    }

    fn look(&mut self) {
        let same = |(text, all): &(String, Snapshot)| {
            let now = &self.ed.scene.elements;
            *text == self.find.text && all.len() == now.len() && all.iter().zip(now).all(|(a, b)| Arc::ptr_eq(a, b))
        };
        if self.find.seen.as_ref().is_some_and(same) {
            return;
        }
        let typed = self.find.seen.as_ref().is_none_or(|(t, _)| *t != self.find.text);
        let wanted: Vec<char> = self.find.text.trim().chars().collect();
        let mut all: Vec<&Arc<Element>> = self.ed.elements().iter().filter(|e| e.is_text() || e.kind == Kind::Frame).collect();
        all.sort_by(|a, b| (a.kind != Kind::Frame).cmp(&(b.kind != Kind::Frame)).then(a.y.total_cmp(&b.y)));
        let found: Vec<Match> = all.into_iter().flat_map(|e| matches_in(e, &wanted)).collect();
        if typed {
            let seen = self.canvas.seen();
            self.find.at = found.iter().position(|m| self.ed.get(&m.id).is_some_and(|e| shape::scene_bounds(e).intersects(&seen)));
        } else {
            self.find.at = self.find.at.filter(|i| *i < found.len());
        }
        self.find.found = found;
        self.find.seen = Some((self.find.text.clone(), self.ed.scene.elements.clone()));
        if typed {
            self.show_found();
        }
    }

    fn go_on(&mut self, back: bool) {
        let n = self.find.found.len();
        if n > 0 {
            self.find.at = Some(match self.find.at {
                None => 0,
                Some(i) if back => (i + n - 1) % n,
                Some(i) => (i + 1) % n,
            });
            self.show_found();
        }
    }

    /// Moves the canvas to what was found, if it's outside or too small to read.
    fn show_found(&mut self) {
        self.find.scroll = true;
        let Some(m) = self.find.at.and_then(|i| self.find.found.get(i)) else { return };
        let Some(e) = self.ed.get(&m.id).cloned() else { return };
        let size = if m.frame { LEGIBLE } else { e.size() * self.canvas.zoom };
        if size < LEGIBLE - 1e-6 {
            self.canvas.zoom = (LEGIBLE / e.size() * 1.2).clamp(self.canvas.zoom, 30.0);
        }
        let mut b = Bounds::EMPTY;
        for p in m.lines.iter().take(1).flat_map(|l| corners(&self.canvas, &e, m, *l)) {
            b.include(self.canvas.to_scene(p));
        }
        self.canvas.reveal(b);
    }

    pub fn paint_found(&self, painter: &egui::Painter) {
        if self.shown_side() != Some(Side::Find) {
            return;
        }
        for (i, m) in self.find.found.iter().enumerate() {
            let Some(e) = self.ed.get(&m.id) else { continue };
            let color = match (self.find.at == Some(i), self.prefs.dark) {
                (true, _) => Color32::from_rgba_unmultiplied(255, 124, 0, 102),
                (_, false) => Color32::from_rgba_unmultiplied(255, 226, 0, 102),
                (_, true) => Color32::from_rgba_unmultiplied(200, 150, 0, 90),
            };
            for l in &m.lines {
                // a long name isn't shown to its end
                if !m.frame || l.x2 <= e.width * self.canvas.zoom {
                    painter.add(egui::Shape::convex_polygon(corners(&self.canvas, e, m, *l), color, Stroke::NONE));
                }
            }
        }
    }

    pub fn find_panel(&mut self, ui: &mut Ui) {
        let width = ui.available_width();
        let mut go = None;
        let hint = t("search.placeholder", "Find text on canvas...");
        let id = ui.scope_id().with("box");
        if ui.memory(|m| m.data.get_temp::<bool>(id) == Some(true)) {
            ui.input_mut(|i| {
                if i.consume_key(Modifiers::NONE, Key::ArrowDown) {
                    go = Some(false);
                } else if i.consume_key(Modifiers::NONE, Key::ArrowUp) || i.consume_key(Modifiers::SHIFT, Key::Enter) {
                    go = Some(true);
                }
            });
        }
        let edit = search_box(ui, &mut self.find.text, hint, width);
        if std::mem::take(&mut self.find.fresh) {
            edit.request_focus();
            let end = egui::text::CCursor::new(self.find.text.chars().count());
            let mut state = egui::text_edit::TextEditState::load(ui.ctx(), edit.id).unwrap_or_default();
            state.cursor.set_char_range(Some(egui::text::CCursorRange::two(egui::text::CCursor::new(0), end)));
            state.store(ui.ctx(), edit.id);
        }
        if edit.lost_focus() {
            if ui.input(|i| i.key_pressed(Key::Enter)) {
                go = Some(false);
                edit.request_focus();
            } else if ui.input(|i| i.key_pressed(Key::Escape)) {
                self.open_side(None);
                return;
            }
        }
        let focused = edit.has_focus();
        ui.memory_mut(|m| m.data.insert_temp(id, focused));
        self.look();
        if let Some(back) = go {
            self.go_on(back);
        }
        if self.find.text.trim().is_empty() {
            return;
        }
        let n = self.find.found.len();
        ui.add_space(4.0);
        if n == 0 {
            ui.vertical_centered(|ui| {
                ui.add_space(12.0);
                ui.label(t("search.noMatch", "No matches found..."));
            });
            return;
        }
        ui.horizontal(|ui| {
            let results = if n == 1 { t("search.singleResult", "result") } else { t("search.multipleResults", "results") };
            let place = self.find.at.map_or(String::new(), |i| format!("{} / ", i + 1));
            ui.label(format!("{place}{n} {results}"));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                for (icon, name, back) in [
                    (icons::DOWN, t("app.next_result", "Next result"), false),
                    (icons::UP, t("app.previous_result", "Previous result"), true),
                ] {
                    if icon_button(ui, icon, name, false, true, 26.0, "").clicked() {
                        self.go_on(back);
                    }
                }
            });
        });
        ui.separator();
        let mut chosen = None;
        let scroll = std::mem::take(&mut self.find.scroll);
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 4.0;
            let color = accent(ui.visuals().dark_mode);
            for frame in [true, false] {
                let mut first = true;
                for (i, m) in self.find.found.iter().enumerate().filter(|(_, m)| m.frame == frame) {
                    if std::mem::take(&mut first) {
                        let title = if frame { t("search.frames", "Frames") } else { t("search.texts", "Texts") };
                        ui.label(egui::RichText::new(title).size(12.0).color(color));
                    }
                    let row = found_row(ui, m, self.find.at == Some(i));
                    if row.clicked() {
                        chosen = Some(i);
                    }
                    if scroll && self.find.at == Some(i) {
                        row.scroll_to_me(None);
                    }
                }
            }
        });
        if chosen.is_some() {
            self.find.at = chosen;
            self.show_found();
        }
    }
}

fn found_row(ui: &mut Ui, m: &Match, on: bool) -> egui::Response {
    let v = ui.visuals().clone();
    let mut job = egui::text::LayoutJob::default();
    let ink = v.text_color();
    let format = |color: Color32| TextFormat { font_id: FontId::proportional(13.0), color, ..Default::default() };
    for (i, s) in m.parts.iter().enumerate() {
        job.append(&crate::lang::visual(s), 0.0, format(if i == 1 { accent(v.dark_mode) } else { ink }));
    }
    job.wrap.max_width = ui.available_width() - 16.0;
    let text = ui.fonts_mut(|f| f.layout_job(job));
    let (r, row) = ui.allocate_exact_size(vec2(ui.available_width(), text.size().y + 12.0), Sense::CLICK);
    let name = m.parts.concat();
    row.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, on, &name));
    let edge = if on { accent(v.dark_mode) } else { v.window_stroke.color };
    let fill = if row.hovered() || on { v.extreme_bg_color } else { v.panel_fill };
    ui.painter().rect(r, 6.0, fill, Stroke::new(1.0, edge), StrokeKind::Inside);
    ui.painter().galley(r.min + vec2(8.0, 6.0), text, ink);
    row
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_match_can_go_over_two_lines() {
        let chars = |s: &str| s.chars().collect::<Vec<_>>();
        let mut e = Element::new(Kind::Text);
        e.font_size = Some(20.0);
        e.text = Some("One big\napple Big".into());
        e.original_text = Some("One big apple Big".into());
        e.width = 200.0;
        let found = matches_in(&e, &chars("BIG a"));
        assert_eq!((found.len(), found[0].lines.len()), (1, 2));
        assert_eq!((found[0].lines[1].x1, found[0].lines[1].y1), (0.0, 20.0 * e.line_height()));
        assert_eq!(found[0].parts, ["One ", "big a", "pple Big"].map(String::from));
        assert_eq!(matches_in(&e, &chars("big")).len(), 2);
        assert!(matches_in(&e, &chars("pear")).is_empty() && matches_in(&e, &[]).is_empty());
        e.text_align = Some("right".into());
        let right = matches_in(&e, &chars("apple Big"));
        assert!((right[0].lines[0].x2 - 200.0).abs() < 1e-9);
        // the first word of a text that's read from right to left is at its right end
        e.text = Some("مرحبا بالعالم".into());
        e.original_text = e.text.clone();
        let (first, last) = (matches_in(&e, &chars("مرحبا")), matches_in(&e, &chars("بالعالم")));
        assert!((first[0].lines[0].x2 - 200.0).abs() < 1e-9 && last[0].lines[0].x2 < first[0].lines[0].x1);
    }
}
