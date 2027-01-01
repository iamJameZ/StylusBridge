//! The dialog for Text to diagram, and for Mermaid that's typed or pasted.

use crate::ai::{self, Said};
use crate::app::{App, Page, Tool};
use crate::color;
use crate::diagram;
use crate::icons;
use crate::lang::{fill_plain, plain, t};
use crate::mermaid::{self, Fault};
use crate::model::Scene;
use crate::raster;
use crate::ui::{BAD, icon_button, paragraph, with_keys, wrapped};
use egui::{Align, Align2, Color32, Frame, Key, Layout, Margin, Modifiers, Rect, RichText, ScrollArea, Sense, Ui, vec2};
use std::sync::mpsc::Receiver;

/// The original's, to start from.
const EXAMPLE: &str = "flowchart TD
 A[Christmas] -->|Get money| B(Go shopping)
 B --> C{Let me think}
 C -->|One| D[Laptop]
 C -->|Two| E[iPhone]
 C -->|Three| F[Car]";
/// How Mermaid is written.
const GUIDE: &str = "https://mermaid.js.org/intro/syntax-reference.html";

/// Text to diagram, as far as it isn't in the preferences.
#[derive(Default)]
pub struct Describe {
    /// What's being typed.
    pub text: String,
    /// What was said so far. It stays until the app is closed.
    pub said: Vec<Said>,
    pub problem: Option<String>,
    /// A diagram that's being made.
    pub making: Option<Receiver<Result<String, String>>>,
    /// Whether the page for Mermaid is open, and what's in it.
    pub by_hand: bool,
    pub mermaid: String,
    drawn: Option<Drawn>,
    /// The models the service offers, once asked for.
    pub models: Option<Result<Vec<String>, String>>,
    pub looking: Option<Receiver<Result<Vec<String>, String>>>,
}

/// A diagram as it would be drawn.
struct Drawn {
    code: String,
    dark: bool,
    scene: Result<Scene, Fault>,
    picture: Option<egui::TextureHandle>,
}

impl Describe {
    /// The page for Mermaid is never empty at first, so that it's clear what goes there.
    pub fn open(&mut self) {
        self.problem = None;
        if self.mermaid.trim().is_empty() {
            self.mermaid = EXAMPLE.into();
        }
    }

    /// Stops waiting for an answer. What was asked can be changed and sent again.
    pub fn stop(&mut self) {
        if self.making.take().is_some() {
            self.take_back();
        }
    }

    fn take_back(&mut self) {
        if self.said.last().is_some_and(|s| s.by_user)
            && let Some(s) = self.said.pop()
            && self.text.is_empty()
        {
            self.text = s.text;
        }
    }

    /// The Mermaid that the preview shows.
    pub fn code(&self) -> &str {
        match self.by_hand {
            true => &self.mermaid,
            false => self.said.iter().rev().find(|s| !s.by_user).map_or("", |s| &s.text),
        }
    }
}

fn describe_fault(f: &Fault) -> String {
    match f {
        Fault::Empty => String::new(),
        Fault::UnknownKind(_) => plain(
            "chat.placeholder.hint",
            "At the moment we know Flowchart, Sequence, Class, State, and Entity Relationship diagrams.",
        )
        .into(),
        Fault::Line(n, l) => format!("{}: {n} | {l}", plain("chat.errors.mermaidParseError", "Mermaid syntax error")),
    }
}

impl App {
    /// Asks the AI service for the diagram that's described, or for a change to it.
    pub fn make_diagram(&mut self, ctx: &egui::Context) {
        let text = self.describe.text.trim().to_string();
        if text.is_empty() || self.describe.making.is_some() {
            return;
        }
        self.describe.said.push(Said { by_user: true, text });
        self.describe.text.clear();
        self.ask_for_diagram(ctx);
    }

    fn ask_for_diagram(&mut self, ctx: &egui::Context) {
        self.describe.problem = None;
        let said = self.describe.said.clone();
        match self.prefs.ai.access() {
            Ok(a) => self.describe.making = Some(ai::aside(ctx, move || ai::diagram(&a, &said))),
            Err(e) => {
                self.describe.problem = Some(e);
                self.describe.take_back();
            }
        }
    }

    /// Takes what an AI service answered.
    pub fn hear_ai(&mut self) {
        if let Some(m) = self.describe.looking.as_ref().and_then(|r| r.try_recv().ok()) {
            self.describe.looking = None;
            self.describe.models = Some(m);
        }
        if let Some(made) = self.describe.making.as_ref().and_then(|r| r.try_recv().ok()) {
            self.describe.making = None;
            match made {
                Ok(text) => self.describe.said.push(Said { by_user: false, text }),
                Err(e) => {
                    self.describe.problem = Some(e);
                    self.describe.take_back();
                }
            }
        }
    }

    /// Puts a diagram in the middle of what's in view. Gives whether there was one.
    pub fn insert_diagram(&mut self, code: &str) -> bool {
        let Ok(d) = mermaid::parse(code) else { return false };
        self.ed.commit();
        let at = self.canvas.view_center();
        self.ed.paste(&diagram::draw(&d), at);
        self.ed.commit();
        let made = self.ed.selected.clone();
        if let Some(b) = self.ed.bounds_of(&made).filter(|b| !self.canvas.shows(b)) {
            self.canvas.fit(b);
        }
        self.tool = Tool::Select;
        true
    }

    /// Gives whether to stay open.
    pub fn describe(&mut self, ui: &mut Ui) -> bool {
        let screen = ui.ctx().content_rect().size();
        let size = vec2((screen.x - 80.0).clamp(300.0, 980.0), (screen.y - 100.0).clamp(260.0, 620.0));
        ui.set_width(size.x);
        let mut stay = true;
        ui.horizontal(|ui| {
            let pages = [(false, t("labels.textToDiagram", "Text to diagram")), (true, t("mermaid.title", "Mermaid to Excalidraw"))];
            for (by_hand, name) in pages {
                let b = egui::Button::selectable(self.describe.by_hand == by_hand, RichText::new(name).size(15.0));
                if ui.add(b.min_size(vec2(0.0, 28.0))).clicked() {
                    self.describe.by_hand = by_hand;
                }
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if self.describe.by_hand {
                    return;
                }
                if ui.button(with_keys(t("labels.preferences", "Preferences"), t("app.ai", "AI"))).clicked() {
                    self.describe.stop();
                    self.open_preferences(&ui.ctx().clone(), Page::Ai);
                }
                if !self.describe.said.is_empty() && ui.button(t("chat.newChat", "New Chat")).clicked() {
                    self.describe.stop();
                    self.describe.said.clear();
                    self.describe.problem = None;
                }
            });
        });
        ui.separator();
        let body = vec2(size.x, size.y - 90.0);
        let mut insert = None;
        ui.allocate_ui_with_layout(body, Layout::left_to_right(Align::Min), |ui| {
            let half = (body.x - 14.0) / 2.0;
            for left in [true, false] {
                ui.allocate_ui_with_layout(vec2(half, body.y), Layout::top_down(Align::Min), |ui| {
                    ui.set_width(half);
                    ui.set_min_height(body.y);
                    match (left, self.describe.by_hand) {
                        (true, false) => self.chat(ui, body.y, &mut insert),
                        (true, true) => self.mermaid_text(ui, body.y),
                        (false, _) => self.preview(ui, body.y),
                    }
                });
                if left {
                    ui.add_space(6.0);
                }
            }
        });
        ui.separator();
        ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
            if ui.button(t("buttons.close", "Close")).clicked() {
                stay = false;
            }
            let some = self.describe.drawn.as_ref().is_some_and(|d| d.scene.is_ok() && d.code == self.describe.code());
            let text = RichText::new(t("chat.insert", "Insert")).strong();
            if ui.add_enabled(some, egui::Button::new(text).min_size(vec2(90.0, 0.0))).clicked() {
                insert = Some(self.describe.code().to_string());
            }
        });
        if insert.is_some_and(|code| self.insert_diagram(&code)) {
            stay = false;
        }
        stay
    }

    /// What was said, and where to say more.
    fn chat(&mut self, ui: &mut Ui, height: f32, insert: &mut Option<String>) {
        let ctx = ui.ctx().clone();
        let ready = self.prefs.ai.is_ready();
        let making = self.describe.making.is_some();
        let below = 92.0;
        let mut again = false;
        ScrollArea::vertical().id_salt("chat").max_height(height - below).auto_shrink(false).stick_to_bottom(true).show(ui, |ui| {
            ui.set_width(ui.available_width() - 8.0);
            if self.describe.said.is_empty() {
                ui.add_space(12.0);
                ui.heading(t("chat.placeholder.title", "Let's design your diagram"));
                paragraph(ui, "chat.placeholder.description", "Describe the diagram you want to create, and we'll generate it for you.");
                ui.add_space(4.0);
                paragraph(
                    ui,
                    "chat.placeholder.hint",
                    "At the moment we know Flowchart, Sequence, Class, State, and Entity Relationship diagrams.",
                );
                if !ready {
                    ui.add_space(10.0);
                    wrapped(ui, plain("app.no_service", "First choose an AI service and enter its key in the preferences."), |t| t.color(BAD));
                }
            }
            let mut by_hand = None;
            for (i, s) in self.describe.said.iter().enumerate() {
                let who = if s.by_user { t("chat.role.user", "You") } else { t("chat.role.assistant", "AI Assistant") };
                ui.label(RichText::new(who).size(12.0).weak());
                let v = ui.visuals();
                let fill = if s.by_user { v.selection.bg_fill.gamma_multiply(0.35) } else { v.faint_bg_color };
                Frame::new().fill(fill).stroke(v.window_stroke).corner_radius(8).inner_margin(Margin::same(8)).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    if s.by_user {
                        wrapped(ui, &s.text, |t| t);
                        return;
                    }
                    // enough to see what it is
                    ui.scope(|ui| {
                        ui.spacing_mut().item_spacing.y = 1.0;
                        let more = (s.text.lines().count() > 7).then_some("…");
                        for l in s.text.lines().take(7).chain(more) {
                            ui.add(egui::Label::new(RichText::new(l).monospace().size(11.0)).truncate());
                        }
                    });
                    ui.horizontal(|ui| {
                        ui.push_id(i, |ui| {
                            if ui.small_button(t("chat.viewAsMermaid", "View as Mermaid")).clicked() {
                                by_hand = Some(s.text.clone());
                            }
                            let last = i + 1 == self.describe.said.len();
                            if !last && ui.small_button(t("chat.insert", "Insert")).clicked() {
                                *insert = Some(s.text.clone());
                            }
                        });
                    });
                });
                ui.add_space(6.0);
            }
            if let Some(code) = by_hand {
                (self.describe.by_hand, self.describe.mermaid) = (true, code);
            }
            if making {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(t("chat.generating", "Generating..."));
                });
            }
            let cant = self.describe.drawn.as_ref().is_some_and(|d| d.scene.is_err() && !d.code.is_empty() && d.code == self.describe.code());
            if cant && !making && self.describe.said.last().is_some_and(|s| !s.by_user) {
                let en = "Generated an invalid diagram :(. You may edit manually, retry with auto-fix, or try a different prompt.";
                wrapped(ui, plain("chat.errors.invalidDiagram", en), |t| t.color(BAD));
                again = ui.button(t("chat.errors.aiRepair", "Regenerate (auto-fix)")).clicked();
            }
            if let Some(p) = &self.describe.problem {
                wrapped(ui, p, |t| t.color(BAD));
            }
        });
        if again {
            self.describe.said.pop();
            self.ask_for_diagram(&ctx);
        }

        ui.add_space(6.0);
        ui.horizontal_top(|ui| {
            let hint = if self.describe.said.is_empty() {
                let en = "Start typing your diagram idea here... ({shortcut} for new line)";
                fill_plain("chat.inputPlaceholder", en, &[("shortcut", "Shift + Enter")])
            } else {
                plain("chat.inputPlaceholderWithMessages", "Continue refining your diagram...").into()
            };
            let edit = egui::TextEdit::multiline(&mut self.describe.text)
                .id_salt("describe")
                .hint_text(hint)
                .desired_rows(4)
                .desired_width(ui.available_width() - 44.0)
                .return_key(egui::KeyboardShortcut::new(Modifiers::SHIFT, Key::Enter));
            let edit = ScrollArea::vertical().id_salt("describe").max_height(below - 16.0).show(ui, |ui| ui.add(edit)).inner;
            if ui.memory(|m| m.focused().is_none()) {
                edit.request_focus();
            }
            let enter = edit.has_focus() && ui.input(|i| !i.modifiers.shift && i.key_pressed(Key::Enter));
            if making {
                if icon_button(ui, icons::CLOSE, t("buttons.cancel", "Cancel"), false, true, 34.0, "").clicked() {
                    self.describe.stop();
                }
            } else {
                let can = ready && !self.describe.text.trim().is_empty();
                if icon_button(ui, icons::ARROW, t("buttons.submit", "Submit"), can, can, 34.0, "").clicked() || enter && can {
                    self.make_diagram(&ctx);
                }
            }
        });
    }

    fn mermaid_text(&mut self, ui: &mut Ui, height: f32) {
        let top = ui.cursor().top();
        ui.scope(|ui| {
            ui.style_mut().override_font_id = Some(egui::FontId::proportional(12.0));
            paragraph(
                ui,
                "chat.placeholder.hint",
                "At the moment we know Flowchart, Sequence, Class, State, and Entity Relationship diagrams.",
            );
        });
        if ui.link(t("mermaid.syntax", "Mermaid Syntax")).on_hover_text(GUIDE).clicked() {
            self.open_page(GUIDE);
        }
        let height = height - (ui.cursor().top() - top);
        ScrollArea::both().id_salt("mermaid").max_height(height).auto_shrink(false).show(ui, |ui| {
            let edit = egui::TextEdit::multiline(&mut self.describe.mermaid)
                .id_salt("mermaid")
                .hint_text(plain("mermaid.inputPlaceholder", "Write Mermaid diagram definition here..."))
                .code_editor()
                .desired_width(ui.available_width())
                .min_size(vec2(0.0, height - 8.0));
            let edit = ui.add(edit);
            if ui.memory(|m| m.focused().is_none()) {
                edit.request_focus();
            }
        });
    }

    fn preview(&mut self, ui: &mut Ui, height: f32) {
        ui.label(t("chat.preview", "Preview"));
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), height - 24.0), Sense::hover());
        let dark = self.prefs.dark;
        let background = self.ed.scene.background();
        let c = color::resolve(background, dark);
        ui.painter().rect(r, 6.0, Color32::from_rgb(c.0, c.1, c.2), ui.visuals().window_stroke, egui::StrokeKind::Inside);

        let code = self.describe.code();
        if self.describe.drawn.as_ref().is_none_or(|d| d.code != code || d.dark != dark) {
            let scene = mermaid::parse(code).map(|d| diagram::draw(&d));
            let picture = scene.as_ref().ok().and_then(|s| {
                let cx = raster::Context { dark, canvas: background, files: &s.files, images: &self.canvas.images };
                let b = raster::drawn_bounds(&s.elements, &cx).expand(10.0);
                // sharp on any screen, but no larger than a texture can be
                let k = (2.0 * r.width() as f64 / b.width()).min(2.0 * r.height() as f64 / b.height()).min(2.0);
                let p = raster::render_scene(&s.elements, b, k, None, &cx)?;
                let img = egui::ColorImage::from_rgba_premultiplied([p.width() as usize, p.height() as usize], p.data());
                Some(ui.ctx().load_texture("diagram", img, egui::TextureOptions::LINEAR))
            });
            self.describe.drawn = Some(Drawn { code: code.into(), dark, scene, picture });
        }
        let Some(d) = &self.describe.drawn else { return };
        match (&d.picture, &d.scene) {
            (Some(p), _) => {
                let size = p.resolution_vec2();
                let room = r.shrink(8.0).size();
                let k = (room.x / size.x).min(room.y / size.y).min(0.5);
                let all = Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
                ui.painter().image(p.id(), Rect::from_center_size(r.center(), size * k), all, Color32::WHITE);
            }
            (None, Err(f)) => {
                let mut inner = ui.new_child(egui::UiBuilder::new().max_rect(r.shrink(14.0)));
                wrapped(&mut inner, &describe_fault(f), |t| t.color(BAD));
            }
            _ => drop(ui.painter().text(r.center(), Align2::CENTER_CENTER, "…", egui::FontId::proportional(14.0), Color32::GRAY)),
        }
    }
}
