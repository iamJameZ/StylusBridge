//! Links on elements, as in the original: a small icon at the corner opens one, and a box above
//! the element shows and changes it.

use crate::app::{App, Tool, is_web, web_address, web_host};
use crate::color;
use crate::geom::*;
use crate::icons;
use crate::lang::{t, visual};
use crate::model::*;
use crate::shape;
use crate::ui::{accent, icon_button, island};
use egui::{Align2, Color32, Context, Pos2, Rect, Sense, vec2};
use std::sync::Arc;

const WIDTH: f32 = 380.0;
/// How far the box is above the element.
const ABOVE: f32 = 85.0;
/// For how long it stays when the mouse has left, in seconds.
const STAYS: f64 = 0.5;

/// The box above the one selected element.
#[derive(Default)]
pub struct LinkBox {
    id: String,
    text: String,
    writing: bool,
    /// It's to get the keyboard.
    fresh: bool,
    /// When the mouse left it and the element.
    left: Option<f64>,
}

/// A link as typed, completed if it's an address. Other notes are kept as they are.
pub fn completed(s: &str) -> String {
    let s = s.trim();
    if s.contains('@') && !s.contains(['/', ':', ' ']) {
        return format!("mailto:{s}");
    }
    if is_mail(s) { s.into() } else { web_address(s).unwrap_or_else(|| s.into()) }
}

fn is_mail(link: &str) -> bool {
    link.strip_prefix("mailto:").is_some_and(|to| !to.is_empty()) && !link.contains(|c: char| c.is_whitespace() || c.is_control() || c == '"')
}

/// Files can come from anywhere: programs and the like are never started.
pub fn can_open(link: &str) -> bool {
    is_web(link) && web_host(link).is_some() || is_mail(link)
}

pub fn link_of(e: &Element) -> Option<&str> {
    e.link.as_deref().filter(|l| !l.trim().is_empty() && !e.is_embed())
}

impl App {
    /// The one element that's selected.
    pub fn single(&self) -> Option<Arc<Element>> {
        if let [e] = &self.ed.selection()[..] { Some((*e).clone()) } else { None }
    }

    /// Opens the box to write a link in. Web embeds have a window for theirs.
    pub fn write_link(&mut self) {
        self.canvas.finish(&mut self.ed);
        self.ed.commit();
        let Some(e) = self.single() else { return };
        if e.is_embed() {
            return self.ask_address(&e);
        }
        let text = e.link.clone().unwrap_or_default();
        self.link_box = Some(LinkBox { id: e.id.clone(), text, writing: true, fresh: true, left: None });
    }

    pub fn writes_link(&self) -> bool {
        self.link_box.as_ref().is_some_and(|b| b.writing)
    }

    /// Ends writing in the box.
    pub fn keep_link(&mut self) {
        let Some(b) = self.link_box.as_mut().filter(|b| b.writing) else { return };
        b.writing = false;
        let link = Some(completed(&b.text)).filter(|l| !l.is_empty());
        if self.ed.get(&b.id).is_some_and(|e| e.link.clone().filter(|l| !l.is_empty()) != link) {
            self.ed.edit(&b.id, |e| e.link = link);
            self.ed.commit();
        }
    }

    pub fn open_link(&mut self, link: &str) {
        let link = completed(link);
        if can_open(&link) {
            return self.open_page(&link);
        }
        self.toast = Some((t("publishDialog.errors.website", "That isn't a web address.").into(), self.canvas.time + 4.0));
    }

    /// Where the icon of an element with a link is on the screen.
    fn link_icon(&self, e: &Element) -> Option<Rect> {
        link_of(e)?;
        if self.ed.selected.contains(&e.id) {
            return None;
        }
        let b = shape::unrotated_bounds(e);
        let c = b.center();
        // it's smaller far away, but not bigger from close
        let px = 1.0 / self.canvas.zoom.max(1.0);
        let at = rotate([b.x2 + 8.0 * px, b.y1 - 8.0 * px], c, e.angle);
        let size = 12.0 * (px * self.canvas.zoom) as f32;
        let seen = self.ed.visible_in_frame(e, c) && size >= 3.0;
        seen.then(|| Rect::from_center_size(self.canvas.to_screen(at), vec2(size, size)))
    }

    /// The element whose link a click opens: by its icon, or anywhere on it in view mode.
    pub fn linked_at(&self, pos: Pos2) -> Option<Arc<Element>> {
        let laser = self.tool == Tool::Laser;
        let usual = matches!(self.tool, Tool::Select | Tool::Lasso | Tool::Hand);
        if laser || !(self.view || usual) || self.canvas.editing.is_some() {
            return None;
        }
        let p = self.canvas.to_scene(pos);
        let on = |e: &&Arc<Element>| {
            let Some(icon) = self.link_icon(e).filter(|_| !e.locked) else { return false };
            icon.expand(4.0).contains(pos) || self.view && shape::scene_bounds(e).contains(p)
        };
        self.ed.elements().iter().rev().find(on).cloned()
    }

    pub fn paint_links(&self, painter: &egui::Painter) {
        let of = |css: &str| {
            let c = color::resolve(css, self.prefs.dark);
            Color32::from_rgb(c.0, c.1, c.2)
        };
        let (ink, behind) = (of("#1971c2"), of(self.ed.scene.background()));
        for r in self.ed.elements().iter().filter_map(|e| self.link_icon(e)) {
            if painter.clip_rect().intersects(r) {
                painter.rect_filled(r, 0.0, behind);
                icons::paint(painter, r, icons::OPEN_LINK, ink, 1.1 * r.width() / 12.0);
            }
        }
    }

    /// The link the mouse is on, after a moment.
    pub fn show_link_tip(&mut self, ctx: &Context, on: Option<Arc<Element>>) {
        let Some(e) = on else {
            self.canvas.link_since = None;
            return;
        };
        let now = self.canvas.time;
        let since = match &self.canvas.link_since {
            Some((id, since)) if *id == e.id => *since,
            _ => now,
        };
        self.canvas.link_since = Some((e.id.clone(), since));
        if now - since < 0.3 {
            return ctx.request_repaint_after(std::time::Duration::from_secs_f64(0.3 - (now - since)));
        }
        let Some((icon, link)) = self.link_icon(&e).zip(link_of(&e)) else { return };
        let tip = egui::Area::new(egui::Id::unique("link tip")).order(egui::Order::Tooltip).interactable(false).constrain(true);
        tip.pivot(Align2::CENTER_BOTTOM).fixed_pos(icon.center_top() - vec2(0.0, 6.0)).show(ctx, |ui| {
            egui::Frame::popup(ui.style()).show(ui, |ui| {
                ui.set_max_width(320.0);
                ui.add(egui::Label::new(visual(link)).truncate());
            });
        });
    }

    pub fn show_link_box(&mut self, ctx: &Context) {
        let one = self.single().filter(|e| !e.is_embed());
        let quiet = !self.view && self.switcher.is_none() && self.dialog.is_none() && !self.canvas.busy() && self.canvas.editing.is_none();
        if self.link_box.as_ref().is_some_and(|b| !quiet || one.as_ref().is_none_or(|e| e.id != b.id)) {
            self.keep_link();
            self.link_box = None;
        }
        let Some(e) = one.filter(|_| quiet) else { return };
        let (now, mouse) = ctx.input(|i| (i.time, i.pointer.latest_pos()));
        let bounds = shape::scene_bounds(&e);
        let on_it = |p: Pos2| bounds.contains(self.canvas.to_scene(p));
        if self.link_box.is_none() {
            if link_of(&e).is_none() || !self.canvas.pointer_over().is_some_and(on_it) {
                return;
            }
            self.link_box = Some(LinkBox { id: e.id.clone(), text: String::new(), writing: false, fresh: false, left: None });
        }

        let b = shape::unrotated_bounds(&e);
        let top = self.canvas.to_screen([(b.x1 + b.x2) / 2.0, b.y1]);
        let half = (b.width() * self.canvas.zoom / 2.0) as f32;
        let free = self.canvas.free_rect();
        let width = WIDTH.min(free.width() - 16.0).max(160.0);
        let at = egui::pos2(
            (top.x - width / 2.0).min(free.right() - 8.0 - width).max(free.left() + 8.0),
            (top.y - ABOVE).min(free.bottom() - 50.0).max(free.top() + 8.0),
        );
        let above = Rect::from_min_max(egui::pos2(top.x - half, top.y - ABOVE), egui::pos2(top.x + half, top.y));
        let stays = |r: Rect| mouse.is_some_and(|p| on_it(p) || above.contains(p) || r.expand(15.0).contains(p));

        let mut shown = self.link_box.take().expect("there is one now");
        let (mut remove, mut open, mut done) = (false, false, false);
        let area = egui::Area::new(egui::Id::unique("link")).fixed_pos(at).constrain(false).show(ctx, |ui| {
            island(ui).inner_margin(5).show(ui, |ui| {
                ui.set_width(width - 10.0);
                ui.spacing_mut().item_spacing.x = 2.0;
                let row = egui::Layout::right_to_left(egui::Align::Center);
                ui.allocate_ui_with_layout(vec2(width - 10.0, 32.0), row, |ui| {
                    if link_of(&e).is_some() {
                        let b = ui.push_id("remove", |ui| icon_button(ui, icons::DELETE, t("buttons.remove", "Remove"), false, true, 32.0, ""));
                        remove = b.inner.clicked();
                    }
                    if !shown.writing {
                        let b = ui.push_id("edit", |ui| icon_button(ui, icons::PENCIL, t("buttons.edit", "Edit"), false, true, 32.0, ""));
                        if b.inner.clicked() {
                            shown = LinkBox { text: e.link.clone().unwrap_or_default(), writing: true, fresh: true, left: None, ..std::mem::take(&mut shown) };
                        }
                    }
                    let size = vec2(ui.available_width(), 32.0);
                    ui.allocate_ui_with_layout(size, egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        ui.add_space(8.0);
                        if shown.writing {
                            done = shown.write(ui);
                        } else {
                            let link = visual(link_of(&e).unwrap_or_default());
                            let text = egui::RichText::new(&*link).color(accent(ui.visuals().dark_mode));
                            let label = ui.add(egui::Label::new(text).truncate().selectable(false).sense(Sense::click()));
                            open = label.on_hover_cursor(egui::CursorIcon::PointingHand).clicked();
                        }
                    });
                });
            });
        });
        shown.left = if shown.writing || stays(area.response.rect) { None } else { shown.left.or(Some(now)) };
        let gone = shown.left.is_some_and(|l| now - l >= STAYS);
        if shown.left.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_secs_f64(STAYS));
        }
        self.link_box = Some(shown);
        if remove {
            self.link_box = None;
            self.ed.edit(&e.id, |e| e.link = None);
            self.ed.commit();
        } else if done {
            self.keep_link();
            // nothing to show
            if self.ed.get(&e.id).is_none_or(|e| link_of(e).is_none()) {
                self.link_box = None;
            }
        } else if open {
            self.open_link(link_of(&e).unwrap_or_default());
        } else if gone {
            self.link_box = None;
        }
    }
}

impl LinkBox {
    /// Returns whether it's done, by Enter, Esc or a click elsewhere.
    fn write(&mut self, ui: &mut egui::Ui) -> bool {
        let edit = egui::TextEdit::singleline(&mut self.text)
            // the same with the buttons beside it and without
            .id(egui::Id::unique("link text"))
            .hint_text(t("labels.link.hint", "Type or paste your link here"))
            .frame(egui::Frame::NONE)
            .margin(egui::Margin::symmetric(0, 4))
            .desired_width(f32::INFINITY);
        let out = ui.add(edit);
        if !std::mem::take(&mut self.fresh) {
            return !out.has_focus();
        }
        out.request_focus();
        let end = egui::text::CCursor::new(self.text.chars().count());
        let mut state = egui::text_edit::TextEditState::load(ui.ctx(), out.id).unwrap_or_default();
        state.cursor.set_char_range(Some(egui::text::CCursorRange::two(egui::text::CCursor::new(0), end)));
        state.store(ui.ctx(), out.id);
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_are_completed_and_only_some_opened() {
        for (typed, link, opens) in [
            (" excalidraw.com/a?b=c ", "https://excalidraw.com/a?b=c", true),
            ("http://localhost:3000", "http://localhost:3000", true),
            ("someone@example.com", "mailto:someone@example.com", true),
            ("mailto:someone@example.com", "mailto:someone@example.com", true),
            ("[[My note]]", "[[My note]]", false),
            ("C:\\Windows\\System32\\calc.exe", "C:\\Windows\\System32\\calc.exe", false),
            ("file:///C:/Windows/System32/calc.exe", "file:///C:/Windows/System32/calc.exe", false),
            ("javascript:alert(1)", "javascript:alert(1)", false),
            ("HTTPS://Example.com/A", "https://Example.com/A", true),
            ("https://intranet/x", "https://intranet/x", true),
            ("http://127.0.0.1:8080", "http://127.0.0.1:8080", true),
            ("http://[::1]:8080/x", "http://[::1]:8080/x", true),
            ("https://münchen.de", "https://münchen.de", true),
            ("https://", "https://", false),
            ("mailto:", "mailto:", false),
            ("\\\\server\\share\\x.exe", "\\\\server\\share\\x.exe", false),
            ("mailto:a@b.com\"&calc", "mailto:a@b.com\"&calc", false),
            ("", "", false),
        ] {
            assert_eq!((&*completed(typed), can_open(&completed(typed))), (link, opens), "{typed}");
            assert_eq!(completed(link), link);
        }
    }

    #[test]
    fn pictures_keep_links_that_can_be_opened() {
        let with = |link: &str| {
            let mut e = Element::new(Kind::Rectangle);
            (e.width, e.height, e.link) = (100.0, 50.0, Some(link.into()));
            let set = crate::export::Settings ::default();
            crate::export::svg(&[Arc::new(e)], &Default::default(), "#ffffff", &set, None).unwrap()
        };
        let svg = with("example.com/?a=1&b=\"2\"");
        assert!(svg.contains("<a href=\"https://example.com/?a=1&amp;b=&quot;2&quot;\"><g") && svg.contains("</g></a>"), "{svg}");
        assert!(resvg::usvg::Tree::from_str(&svg, &Default::default(), &Default::default()).is_ok());
        assert!(!with("javascript:alert(1)").contains("<a "));
    }
}
