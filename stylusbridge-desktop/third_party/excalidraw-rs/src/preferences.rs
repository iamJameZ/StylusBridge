//! The preferences: a list of pages, and the page next to it.

use crate::ai::Service;
use crate::app::{App, Page, Tool, Toolbar};
use crate::color;
use crate::connect::{Client, Connections, Status};
use crate::keys::{Action, Combo, SHORTCUTS, Section};
use crate::lang::{self, LANGUAGES, fill, fill_plain, plain, t};
use crate::update::{PAGE, Release, State, VERSION};
use crate::ui::{BAD, accent, color_row, palette, paragraph, picture_choice, search_box, wrapped};
use egui::{Color32, Event, Frame, Key, Modifiers, Painter, Rect, RichText, Shape, Stroke, StrokeKind, Ui, pos2, vec2};
use std::sync::atomic::Ordering;

impl Page {
    pub const ALL: [Page; 6] = [Page::Appearance, Page::General, Page::Shortcuts, Page::Ai, Page::Language, Page::Updates];

    pub fn name(self) -> &'static str {
        match self {
            Page::Appearance => t("labels.theme", "Appearance"),
            Page::General => t("app.general", "General"),
            Page::Shortcuts => t("helpDialog.shortcuts", "Keyboard shortcuts"),
            Page::Ai => t("app.ai", "AI"),
            Page::Language => t("labels.language", "Language"),
            Page::Updates => t("app.updates", "Updates"),
        }
    }
}

impl App {
    /// Gives whether to stay open.
    pub fn preferences(&mut self, ui: &mut Ui, page: &mut Page) -> bool {
        let screen = ui.ctx().content_rect().size();
        let size = vec2((screen.x - 60.0).min(740.0), (screen.y - 80.0).min(640.0));
        ui.set_width(size.x);
        ui.heading(t("labels.preferences", "Preferences"));
        ui.add_space(4.0);
        let body = vec2(size.x, size.y - 90.0);
        ui.allocate_ui_with_layout(body, egui::Layout::left_to_right(egui::Align::Min), |ui| {
            ui.set_min_height(body.y);
            ui.vertical(|ui| {
                ui.set_width(170.0);
                ui.spacing_mut().item_spacing.y = 2.0;
                for p in Page::ALL {
                    let b = egui::Button::selectable(*page == p, p.name()).min_size(vec2(170.0, 30.0)).wrap();
                    if ui.add(b).clicked() {
                        *page = p;
                        self.recording = Recording::default();
                        self.keys_search.clear();
                    }
                }
            });
            ui.separator();
            ui.vertical(|ui| {
                let top = ui.cursor().top();
                if *page == Page::Shortcuts {
                    self.shortcuts_top(ui, size.x - 215.0);
                }
                let height = body.y - (ui.cursor().top() - top);
                // what's found starts at the top
                let id = (*page as usize, self.keys_search.is_empty());
                egui::ScrollArea::vertical().id_salt(id).max_height(height).auto_shrink(false).show(ui, |ui| {
                    ui.set_width(size.x - 215.0);
                    match *page {
                        Page::Appearance => self.appearance(ui),
                        Page::General => self.general(ui),
                        Page::Shortcuts => self.shortcuts(ui),
                        Page::Ai => self.ai_page(ui),
                        Page::Language => self.language_page(ui),
                        Page::Updates => self.updates_page(ui),
                    }
                });
            });
        });
        ui.separator();
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| !ui.button(t("buttons.close", "Close")).clicked()).inner
    }

    fn appearance(&mut self, ui: &mut Ui) {
        ui.strong(t("labels.theme", "Theme"));
        let mut dark = self.prefs.dark;
        ui.horizontal(|ui| {
            ui.radio_value(&mut dark, false, t("buttons.lightMode", "Light mode"));
            ui.add_space(12.0);
            ui.radio_value(&mut dark, true, t("buttons.darkMode", "Dark mode"));
        });
        if dark != self.prefs.dark {
            self.toggle_dark();
        }
        ui.add_space(14.0);
        ui.strong(t("labels.canvasBackground", "Canvas background"));
        let now = self.ed.scene.background().to_string();
        if let Some(c) = color_row(ui, "canvas", &color::CANVAS_PICKS, &now, self.prefs.dark) {
            self.ed.set_background(&c);
        }
        wrapped(ui, plain("app.background_note", "The background is saved with each drawing."), |t| t.size(12.0).weak());
        ui.add_space(14.0);
        ui.strong(t("app.toolbar", "Toolbar"));
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(16.0, 10.0);
            for (place, name) in [
                (Toolbar::Left, t("labels.left", "Left")),
                (Toolbar::Right, t("labels.right", "Right")),
                (Toolbar::Top, t("app.toolbar_top", "Top (legacy)")),
            ] {
                let on = self.prefs.toolbar == place;
                if picture_choice(ui, on, name, "", |p, r| toolbar_picture(p, r, place)) && !on {
                    self.prefs.toolbar = place;
                    self.save_preferences();
                }
            }
        });
        ui.add_space(14.0);
        let mut hints = !self.prefs.hide_hints;
        if ui.checkbox(&mut hints, t("labels.showHints", "Toolbar hints")).changed() {
            self.prefs.hide_hints = !hints;
            self.save_preferences();
        }
    }

    fn general(&mut self, ui: &mut Ui) {
        ui.strong(t("labels.boxSelectionMode", "Select on"));
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(16.0, 10.0);
            for (touched, name, about) in [
                (false, t("labels.boxSelectionContain", "Wrap"), plain("app.select_wrap", "Only what is inside")),
                (true, t("labels.boxSelectionOverlap", "Overlap"), plain("app.select_overlap", "Also what it touches")),
            ] {
                let on = self.prefs.select_touched == touched;
                if picture_choice(ui, on, name, about, |p, r| selection_picture(p, r, touched)) && !on {
                    self.prefs.select_touched = touched;
                    self.save_preferences();
                }
            }
        });
        ui.add_space(14.0);
        ui.horizontal_top(|ui| {
            ui.vertical(|ui| {
                ui.set_width(300.0);
                ui.strong(t("app.laser_time", "Laser line disappears after"));
                let mut time = self.prefs.laser_time();
                ui.spacing_mut().slider_width = 180.0;
                let slider = egui::Slider::new(&mut time, 0.5..=10.0)
                    .step_by(0.1)
                    .custom_formatter(|n, _| fill("app.seconds", "{number} s", &[("number", &format!("{n:.1}"))]))
                    .custom_parser(|s| {
                        let digits: String = s.replace(',', ".").chars().filter(|c| c.is_ascii_digit() || *c == '.').collect();
                        digits.parse().ok()
                    });
                let slider = ui.add(slider);
                if slider.changed() {
                    self.prefs.laser_time = Some((time * 10.0).round() / 10.0);
                }
                if slider.drag_stopped() || slider.changed() && !slider.dragged() {
                    self.save_preferences();
                }
                wrapped(ui, plain("app.laser_range", "From 0.5 to 10 seconds"), |t| t.size(12.0).weak());
            });
            ui.vertical(|ui| {
                ui.strong(t("app.laser_color", "Laser color"));
                let now = self.prefs.laser_color().to_string();
                if let Some(c) = palette(ui, "laser", &now, false, false) {
                    self.prefs.laser_color = Some(c);
                    self.save_preferences();
                }
            });
        });
        ui.add_space(14.0);
        if ui.checkbox(&mut self.prefs.keep_tool, t("app.keep_tool", "Keep selected tool active by default")).changed() {
            self.keep_tool = self.prefs.keep_tool;
            self.save_preferences();
        }
    }

    fn language_page(&mut self, ui: &mut Ui) {
        let now = LANGUAGES.iter().find(|l| l.code == self.prefs.language).map_or("en", |l| l.code);
        ui.columns(2, |cols| {
            let half = LANGUAGES.len().div_ceil(2);
            for (ui, list) in cols.iter_mut().zip(LANGUAGES.chunks(half)) {
                for l in list {
                    let name = lang::visual(l.name);
                    let b = egui::Button::selectable(l.code == now, name).min_size(vec2(ui.available_width(), 25.0));
                    if ui.add(b).clicked() {
                        self.prefs.language = l.code.into();
                        lang::set(l.code);
                        self.save_preferences();
                    }
                }
            }
        });
    }

    fn updates_page(&mut self, ui: &mut Ui) {
        ui.strong(format!("Excalidraw RS {VERSION}"));
        let ctx = ui.ctx().clone();
        let mut page = None;
        let mut restart = false;
        if let Some(u) = &mut self.updates {
            let mut look = false;
            let mut get = None;
            let available = |ui: &mut Ui, r: &Release| {
                let en = "Version {version} is available";
                let color = good(ui);
                wrapped(ui, &fill_plain("app.update_available", en, &[("version", &r.version)]), |t| t.color(color));
            };
            match &u.state {
                State::Idle => look = ui.button(t("app.update_look", "Check for updates")).clicked(),
                State::Looking(_) => drop(ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(t("app.update_looking", "Checking…"));
                })),
                State::Newest => {
                    let color = good(ui);
                    wrapped(ui, plain("app.update_newest", "This is the newest version"), |t| t.color(color));
                    look = ui.button(t("app.update_look", "Check for updates")).clicked();
                }
                State::Available(r) => {
                    available(ui, r);
                    ui.horizontal(|ui| {
                        if ui.button(t("app.update_get", "Update")).clicked() {
                            get = Some(r.clone());
                        }
                        if ui.button(t("app.update_news", "What's new")).on_hover_text(&r.page).clicked() {
                            page = Some(r.page.clone());
                        }
                    });
                }
                State::Downloading { release, done, .. } => {
                    available(ui, release);
                    let part = done.load(Ordering::Relaxed) as f32 / release.size.max(1) as f32;
                    ui.add(egui::ProgressBar::new(part.min(1.0)).desired_width(300.0).show_percentage());
                }
                State::Ready { release, .. } => {
                    let en = "Version {version} is ready. The app restarts to finish, and asks about unsaved changes first.";
                    wrapped(ui, &fill_plain("app.update_ready", en, &[("version", &release.version)]), |t| t);
                    restart = ui.button(t("app.update_restart", "Restart now")).clicked();
                }
                State::Failed(why, release) => {
                    wrapped(ui, why, |t| t.color(BAD));
                    ui.horizontal(|ui| {
                        if ui.button(t("chat.retry", "Retry")).clicked() {
                            get = release.clone();
                            look = release.is_none();
                        }
                        if ui.button(t("app.update_page", "Download page")).on_hover_text(PAGE).clicked() {
                            page = Some(PAGE.into());
                        }
                    });
                }
            }
            if look {
                u.look(&ctx, true);
            } else if let Some(r) = get {
                u.download(&ctx, r);
            }
        }
        if self.updates.is_none() && !cfg!(windows) {
            // a copy that someone built themselves
            if ui.button(t("app.update_page", "Download page")).on_hover_text(PAGE).clicked() {
                self.open_page(PAGE);
            }
            return;
        }
        ui.add_space(12.0);
        let mut by_itself = !self.prefs.no_update_check;
        if ui.checkbox(&mut by_itself, t("app.update_auto", "Check for updates automatically")).changed() {
            self.prefs.no_update_check = !by_itself;
            self.save_preferences();
        }
        let en = "This asks GitHub for the newest version when the app starts, and once a day. Nothing from your drawings is sent, and nothing is installed until you say so.";
        wrapped(ui, plain("app.update_about", en), |t| t.size(12.0).weak());
        if let Some(p) = page {
            self.open_page(&p);
        }
        if restart {
            self.restart_updated(&ctx);
        }
    }

    fn ai_page(&mut self, ui: &mut Ui) {
        self.service(ui);
        ui.add_space(12.0);
        ui.separator();
        ui.add_space(4.0);
        let mut allow = !self.prefs.refuse_agents;
        if agents(ui, &mut allow, self.connections.as_mut()) {
            self.allow_agents(&ui.ctx().clone(), allow);
            self.save_preferences();
        }
    }
}

impl App {
    /// The service for text to diagram.
    fn service(&mut self, ui: &mut Ui) {
        ui.strong(t("labels.textToDiagram", "Text to diagram"));
        let en = "Describe a diagram, and the service you choose here draws it. What you write is sent to that service, which may charge you for it.";
        wrapped(ui, plain("app.text_about", en), |t| t);
        ui.add_space(2.0);
        let ctx = ui.ctx().clone();
        let before = self.prefs.ai.service;
        let mut changed = false;
        egui::Grid::new("service").num_columns(2).spacing([14.0, 8.0]).show(ui, |ui| {
            ui.label(t("app.service", "Service"));
            egui::ComboBox::from_id_salt("service").selected_text(before.name()).width(300.0).show_ui(ui, |ui| {
                for s in Service::ALL {
                    ui.selectable_value(&mut self.prefs.ai.service, s, s.name());
                }
            });
            ui.end_row();

            if self.prefs.ai.service == Service::Compatible {
                ui.label(t("app.address", "Address"));
                let mut address = self.prefs.ai.address().to_string();
                if ui.add(egui::TextEdit::singleline(&mut address).id_salt("address").desired_width(300.0)).changed() {
                    self.prefs.ai.set_address(&address);
                    self.describe.models = None;
                    changed = true;
                }
                ui.end_row();
            }

            ui.label(t("app.key", "API key"));
            ui.horizontal(|ui| self.key(ui));
            ui.end_row();

            ui.label(t("app.model", "Model"));
            ui.horizontal(|ui| {
                let mut model = self.prefs.ai.model().to_string();
                let edit = egui::TextEdit::singleline(&mut model).id_salt("model").desired_width(190.0);
                let mut other = ui.add(edit).changed();
                let choose = ui.menu_button(t("app.choose", "Choose"), |ui| {
                    ui.set_min_width(260.0);
                    match &self.describe.models {
                        None => drop(ui.spinner()),
                        Some(Err(e)) => wrapped(ui, e, |t| t.color(BAD)),
                        Some(Ok(list)) => drop(egui::ScrollArea::vertical().max_height(260.0).show(ui, |ui| {
                            for m in list {
                                if ui.selectable_label(*m == model, m).clicked() {
                                    model = m.clone();
                                    other = true;
                                    ui.close();
                                }
                            }
                        })),
                    }
                });
                if choose.response.clicked() && !matches!(self.describe.models, Some(Ok(_))) {
                    self.look_for_models(&ctx);
                }
                if other {
                    self.prefs.ai.set_model(&model);
                    changed = true;
                }
            });
            ui.end_row();
        });
        if self.prefs.ai.service != before {
            // the list and the half-typed key belong to the other one
            (self.describe.models, self.describe.looking) = (None, None);
            ui.data_mut(|d| d.remove::<String>(egui::Id::unique("key")));
            changed = true;
        }
        if changed {
            self.save_preferences();
        }
    }

    fn key(&mut self, ui: &mut Ui) {
        if self.prefs.ai.has_key() {
            ui.label(RichText::new(lang::system(t("app.key_saved", "Saved, encrypted by Windows"))).color(good(ui)));
            if ui.button(t("buttons.remove", "Remove")).clicked() {
                self.prefs.ai.set_key("");
                self.describe.models = None;
                self.save_preferences();
            }
            return;
        }
        // not kept anywhere until it's saved
        let id = egui::Id::unique("key");
        let mut key = ui.data(|d| d.get_temp::<String>(id)).unwrap_or_default();
        let hint = if self.prefs.ai.service == Service::Compatible { t("app.key_optional", "Only if it needs one") } else { "" };
        let edit = ui.add(egui::TextEdit::singleline(&mut key).id_salt("key").password(true).hint_text(hint).desired_width(190.0));
        let enter = edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        let some = !key.trim().is_empty();
        if ui.add_enabled(some, egui::Button::new(t("app.save_key", "Save key"))).clicked() || enter && some {
            if self.prefs.ai.set_key(&key) {
                self.save_preferences();
            } else {
                self.say(&ui.ctx().clone(), lang::system(t("app.cant_encrypt", "Windows couldn't encrypt the key, so it isn't saved")));
            }
            self.describe.models = None;
            key.clear();
        }
        ui.data_mut(|d| d.insert_temp(id, key));
        if let Some(page) = self.prefs.ai.service.keys_page()
            && ui.button(t("app.get_key", "Get a key")).on_hover_text(page).clicked()
        {
            self.open_page(page);
        }
    }
}

/// The window with the toolbar and the properties where they'd be.
fn toolbar_picture(p: &Painter, r: Rect, place: Toolbar) {
    let ink = accent(p.ctx().global_style().visuals.dark_mode);
    let gray = p.ctx().global_style().visuals.weak_text_color();
    let (panel, edge) = (gray.gamma_multiply(0.3), Stroke::new(1.0, gray));
    let r = r.shrink(8.0);
    let (tools, properties) = match place {
        Toolbar::Left => (Rect::from_min_size(r.min, vec2(12.0, r.height())), pos2(r.right() - 38.0, r.top() + 4.0)),
        Toolbar::Right => (Rect::from_min_max(pos2(r.right() - 12.0, r.top()), r.max), pos2(r.left() + 4.0, r.top() + 4.0)),
        Toolbar::Top => {
            (Rect::from_center_size(pos2(r.center().x, r.top() + 7.0), vec2(78.0, 12.0)), pos2(r.left() + 4.0, r.top() + 18.0))
        }
    };
    p.rect_filled(tools, 3.0, ink);
    p.rect(Rect::from_min_size(properties, vec2(34.0, 44.0)), 3.0, panel, edge, StrokeKind::Inside);
}

/// A box drawn around a rectangle, and over a part of an ellipse.
fn selection_picture(p: &Painter, r: Rect, touched: bool) {
    let ink = accent(p.ctx().global_style().visuals.dark_mode);
    let line = Stroke::new(1.0, Color32::from_rgb(0x1e, 0x1e, 0x1e));
    let at = |x: f32, y: f32| r.min + vec2(x, y);
    let boxed = Rect::from_min_max(at(12.0, 10.0), at(84.0, 74.0));
    p.rect_filled(boxed, 0.0, ink.gamma_multiply(0.2));
    let corners = [boxed.left_top(), boxed.right_top(), boxed.right_bottom(), boxed.left_bottom(), boxed.left_top()];
    p.extend(Shape::dashed_line(&corners, Stroke::new(1.0, ink), 4.0, 3.0));
    let rectangle = Rect::from_min_size(at(25.0, 19.0), vec2(36.0, 22.0));
    p.rect(rectangle, 3.0, Color32::from_rgb(0xa5, 0xd8, 0xff), line, StrokeKind::Middle);
    let (center, radius) = (at(86.0, 58.0), vec2(20.0, 10.0));
    p.add(egui::epaint::EllipseShape { center, radius, fill: Color32::from_rgb(0xff, 0xc9, 0xc9), stroke: line, angle: 0.0 });
    let tip = |x: f32, y: f32| at(126.0 + x * 13.0, 26.0 + y * 13.0);
    let diamond = vec![tip(0.0, -1.0), tip(1.0, 0.0), tip(0.0, 1.0), tip(-1.0, 0.0)];
    p.add(Shape::convex_polygon(diamond, Color32::from_rgb(0xff, 0xec, 0x99), line));
    let around = |r: Rect| p.rect_stroke(r.expand(4.0), 0.0, Stroke::new(1.0, ink), StrokeKind::Middle);
    around(rectangle);
    if touched {
        around(Rect::from_center_size(center, radius * 2.0));
    }
}

/// Connects AI apps. Gives whether access was changed.
fn agents(ui: &mut Ui, allow: &mut bool, connections: Option<&mut Connections>) -> bool {
    ui.strong(t("app.apps", "Draw with AI apps"));
    let en = "Apps like Claude can look at the drawing that's open here, and add to it, change it, open and save drawings when you ask them to.";
    paragraph(ui, "app.apps_about", en);
    let changed = ui.checkbox(allow, t("app.apps_allow", "Let AI apps see and change drawings")).changed();
    ui.add_space(4.0);
    if let Some(c) = connections {
        ui.add_enabled_ui(*allow, |ui| {
            for app in Client::ALL {
                connection(ui, c, app);
            }
            ui.add_space(4.0);
            egui::CollapsingHeader::new(t("app.by_hand", "Set up by hand")).show(ui, |ui| by_hand(ui, &c.program.display().to_string()));
        });
    }
    changed
}

/// One app in the list of those to connect.
fn connection(ui: &mut Ui, c: &mut Connections, app: Client) {
    let status = c.statuses.map(|s| s[app as usize]);
    let busy = c.busy == Some(app);
    let about = match (app, status) {
        (_, None) => plain("app.looking", "Looking for it…"),
        (_, Some(Status::Missing)) => plain("app.missing", "Not on this computer"),
        (_, Some(Status::Connected)) => plain("app.connected", "Connected"),
        (_, Some(Status::Moved)) => plain("app.moved", "Connected to a copy of this program in another place"),
        (Client::Code, _) => plain("app.code_about", "In a terminal, and the Code tab of the Claude desktop app"),
        (Client::Chats, _) => plain("app.chats_about", "The chats of the Claude desktop app"),
        (Client::Cursor | Client::VsCode, _) => plain("app.confirm_about", "It asks you to confirm"),
    };
    ui.separator();
    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            ui.set_width(360.0);
            ui.spacing_mut().item_spacing.y = 2.0;
            ui.strong(lang::visual(app.name()));
            let color = (status == Some(Status::Connected)).then(|| good(ui));
            wrapped(ui, about, |t| color.into_iter().fold(t.size(12.0), |t, c| t.color(c)));
        });
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if busy {
                ui.spinner();
                return;
            }
            let (label, connect) = match status {
                Some(Status::Connected) if app == Client::Code => (t("app.disconnect", "Disconnect"), false),
                // the editors remove it themselves
                Some(Status::Connected) => return,
                Some(Status::Moved) => (t("app.fix", "Fix"), true),
                _ => (t("app.connect", "Connect"), true),
            };
            let possible = c.busy.is_none() && !matches!(status, None | Some(Status::Missing));
            let button = ui.add_enabled(possible, egui::Button::new(label));
            button.widget_info(|| {
                egui::WidgetInfo::labeled(egui::Role::Button, possible, format!("{label} {}", app.name()))
            });
            if button.clicked() {
                let ctx = ui.ctx().clone();
                c.connect(&ctx, app, connect);
            }
        });
    });
    match &c.note {
        Some((a, Ok(m))) if *a == app => {
            let color = good(ui);
            wrapped(ui, m, |t| t.color(color));
        },
        Some((a, Err(m))) if *a == app => wrapped(ui, m, |t| t.color(BAD)),
        _ => {}
    }
}

fn good(ui: &Ui) -> Color32 {
    if ui.visuals().dark_mode { Color32::from_rgb(0x69, 0xdb, 0x7c) } else { Color32::from_rgb(0x2b, 0x8a, 0x3e) }
}

fn by_hand(ui: &mut Ui, program: &str) {
    let en = "Any app that supports MCP can start this program with --mcp. Most have a settings file for that, where this goes:";
    paragraph(ui, "app.hand_about", en);
    let config = serde_json::json!({ "mcpServers": { "excalidraw": { "command": program, "args": ["--mcp"] } } });
    let config = serde_json::to_string_pretty(&config).expect("plain data");
    Frame::new().fill(ui.visuals().extreme_bg_color).corner_radius(6).inner_margin(8).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.monospace(&config);
    });
    if ui.button(t("labels.copy", "Copy")).clicked() {
        ui.copy_text(config);
    }
    let en = "If the file lists other servers already, add only the “excalidraw” part to them. Then restart the app.";
    paragraph(ui, "app.hand_more", en);
}

/// The choice of new keys for something.
#[derive(Default)]
pub struct Recording {
    /// What the next keys pressed are for.
    pub action: Option<Action>,
    refused: Option<Refused>,
}

/// Keys that weren't taken.
#[derive(Clone, Copy)]
struct Refused {
    action: Action,
    combo: Combo,
    /// What has them. If nothing has, they can't be chosen at all.
    user: Option<Action>,
}

/// What was pressed this frame. Nothing else gets to see it.
fn take_pressed(ui: &Ui) -> Option<Combo> {
    let mut pressed = None;
    ui.input_mut(|i| {
        i.events.retain(|e| {
            let (key, physical, m) = match e {
                Event::Key { key, physical_key, pressed: true, repeat: false, modifiers, .. } => (*key, *physical_key, *modifiers),
                Event::Key { .. } | Event::Text(_) => return false,
                // what Windows' own shortcuts come as
                Event::Cut => (Key::X, None, Modifiers::COMMAND),
                Event::Copy => (Key::C, None, Modifiers::COMMAND),
                Event::Paste(_) | Event::PasteImage(_) => (Key::V, None, Modifiers::COMMAND),
                _ => return true,
            };
            use Key::*;
            let alone = matches!(key, ShiftLeft | ShiftRight | ControlLeft | ControlRight | AltLeft | AltRight | SuperLeft | SuperRight);
            if !alone {
                pressed.get_or_insert(Combo::pressed(key, physical, m)[0]);
            }
            false
        });
    });
    pressed
}

impl App {
    fn set_keys(&mut self, action: Action, combo: Option<Combo>) {
        self.prefs.keys.set(action, combo);
        self.recording = Recording::default();
        self.save_preferences();
    }

    /// Gives something new keys, unless something else has them.
    fn choose_keys(&mut self, action: Action, combo: Combo) {
        let user = self.prefs.keys.user(combo).filter(|u| *u != action);
        if combo.is_free() && user.is_none() {
            self.set_keys(action, Some(combo));
        } else {
            self.recording.refused = Some(Refused { action, combo, user });
        }
    }

    /// What stays above the shortcuts.
    fn shortcuts_top(&mut self, ui: &mut Ui, width: f32) {
        ui.set_width(width);
        let en = "Click a shortcut to change it, then press the new keys. Esc cancels, and Backspace leaves it without a shortcut.";
        paragraph(ui, "app.keys_about", en);
        let all = egui::Button::new(t("app.keys_reset_all", "Reset all shortcuts"));
        if ui.add_enabled(self.prefs.keys.any_changed(), all).clicked() {
            self.prefs.keys.reset();
            self.recording = Recording::default();
            self.save_preferences();
        }
        // the first Esc only clears it
        let esc = !self.keys_search.is_empty() && self.recording.action.is_none();
        if esc && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
            self.keys_search.clear();
        }
        let edit = search_box(ui, &mut self.keys_search, t("app.search_keys", "Search shortcuts"), width);
        // what's typed is for the box then
        if edit.has_focus() {
            self.recording = Recording::default();
        }
    }

    /// All shortcuts, to look up and to change.
    fn shortcuts(&mut self, ui: &mut Ui) {
        if let Some(action) = self.recording.action
            && let Some(combo) = take_pressed(ui)
        {
            if combo.is(Key::Escape) {
                self.recording = Recording::default();
            } else if combo.is(Key::Backspace) || combo.is(Key::Delete) {
                self.set_keys(action, None);
            } else {
                self.choose_keys(action, combo);
            }
        }
        let wanted = Wanted::new(&self.keys_search);
        let (space, wheel) = (plain("keys.spacebar", "Space"), plain("keys.mmb", "Scroll wheel"));
        let (click, drag) = (plain("helpDialog.click", "click"), plain("helpDialog.drag", "drag"));
        let (arrow, fill) = (self.keys(Action::Tool(Tool::Arrow)), self.keys(Action::Tool(Tool::Fill)));
        // nothing if the tool has no key
        let curved = |keys: String| if keys.is_empty() { keys } else { format!("{keys} {click} {click} {click}") };
        let (curved_arrow, curved_line) = (curved(arrow.clone()), curved(self.keys(Action::Tool(Tool::Line))));
        let crop = format!("{}, Enter", plain("helpDialog.doubleClick", "double-click"));
        let add = format!("Shift+{click}");
        let move_canvas = format!("{space}+{drag}, {wheel}+{drag}");
        let below = format!("Alt+{click}");
        let tools = [
            ("helpDialog.editText", "Edit text / add label", "Enter"),
            ("helpDialog.textFinish", "Finish editing (text editor)", "Esc, Ctrl+Enter"),
            ("helpDialog.textNewLine", "Add new line (text editor)", "Enter, Shift+Enter"),
            ("helpDialog.curvedArrow", "Curved arrow", &curved_arrow),
            ("helpDialog.curvedLine", "Curved line", &curved_line),
            ("helpDialog.preventBinding", "Prevent arrow binding", "Ctrl"),
            ("app.next_arrow", "Next arrow type, with the arrow tool", &arrow),
            ("app.next_color", "Next colour, with the bucket", &fill),
        ];
        let view = [("labels.moveCanvas", "Move canvas", &move_canvas[..])];
        let arrows = format!("{}/{}/{}/{}", plain("labels.left", "Left"), plain("labels.right", "Right"), plain("app.up", "Up"), plain("app.down", "Down"));
        let (grow, walk) = (format!("Ctrl+{arrows}"), format!("Alt+{arrows}"));
        let (deep, deep_box) = (format!("Ctrl+{click}"), format!("Ctrl+{drag}"));
        let editor = [
            ("labels.multiSelect", "Add element to selection", &add[..]),
            ("app.select_below", "Select what's below", &below),
            ("helpDialog.deepSelect", "Deep select", &deep),
            ("helpDialog.deepBoxSelect", "Deep select within box, and prevent dragging", &deep_box),
            ("helpDialog.createFlowchart", "Create a flowchart from a generic element", &grow),
            ("helpDialog.navigateFlowchart", "Navigate a flowchart", &walk),
            ("labels.shapeSwitch", "Switch shape", "Tab, Shift+Tab"),
            ("helpDialog.cropStart", "Crop image", &crop),
            ("helpDialog.cropFinish", "Finish image cropping", "Enter, Esc"),
            ("labels.cut", "Cut", "Ctrl+X"),
            ("labels.copy", "Copy", "Ctrl+C"),
            ("labels.paste", "Paste", "Ctrl+V"),
            ("labels.delete", "Delete", "Del"),
            ("app.keep_proportions", "Keep proportions or angle, while dragging", "Shift"),
            ("app.from_center", "From the centre, while dragging", "Alt"),
        ];
        let mut found = false;
        for (name, section, rows) in [
            (t("helpDialog.tools", "Tools"), Section::Tools, &tools[..]),
            (t("helpDialog.view", "View"), Section::View, &view),
            (t("helpDialog.editor", "Editor"), Section::Editor, &editor),
        ] {
            let actions: Vec<Action> = SHORTCUTS.iter().filter(|s| s.section == section).map(|s| s.action).collect();
            let actions: Vec<Action> = actions.into_iter().filter(|a| wanted.has(a.plain_name(), &self.all_keys(*a))).collect();
            let rows: Vec<Fixed> = rows.iter().filter(|r| !r.2.is_empty() && wanted.has(plain(r.0, r.1), &lang::keys(r.2))).copied().collect();
            if actions.is_empty() && rows.is_empty() {
                continue;
            }
            found = true;
            boxed(ui, name, |ui| {
                if section == Section::View {
                    fixed(ui, &rows);
                    self.changeable(ui, &actions);
                } else {
                    self.changeable(ui, &actions);
                    fixed(ui, &rows);
                }
            });
        }
        if !found {
            ui.add_space(8.0);
            paragraph(ui, "search.noMatch", "No matches found...");
        }
    }

    /// The keys of something, and what the mouse does it with.
    fn all_keys(&self, action: Action) -> String {
        format!("{} {}", self.keys(action), self.other_ways(action))
    }

    /// Its second shortcut, and what the mouse does it with.
    fn other_ways(&self, action: Action) -> String {
        let second = self.prefs.keys.second(action).map(Combo::label);
        second.into_iter().chain(with_mouse(action)).collect::<Vec<_>>().join(", ")
    }

    /// Shortcuts, each with a button to change it.
    fn changeable(&mut self, ui: &mut Ui, actions: &[Action]) {
        for &action in actions {
            let recording = self.recording.action == Some(action);
            let keys = self.keys(action);
            let mut reset = false;
            let mut change = false;
            row(ui, |ui| {
                ui.label(action.name());
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let text = match &keys[..] {
                        _ if recording => t("app.keys_press", "Press the new keys…").to_string(),
                        "" => "—".into(),
                        k => lang::visual(k),
                    };
                    let b = egui::Button::new(RichText::new(text).size(12.0)).selected(recording).min_size(vec2(64.0, 0.0));
                    let b = ui.add(b);
                    b.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, format!("{}: {keys}", action.name())));
                    change = b.clicked();
                    if self.prefs.keys.is_changed(action) {
                        let name = t("buttons.reset", "Reset");
                        let b = ui.add(egui::Button::new(RichText::new(name).size(12.0).weak()).frame(false));
                        b.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, format!("{name}: {}", action.name())));
                        reset = b.clicked();
                    }
                    let also = self.other_ways(action);
                    if !also.is_empty() {
                        ui.label(RichText::new(lang::visual(&also)).size(12.0).weak());
                    }
                });
            });
            if change {
                self.recording = Recording { action: (!recording).then_some(action), refused: None };
            }
            if reset {
                self.recording = Recording::default();
                match action.default_keys() {
                    Some(c) => self.choose_keys(action, c),
                    None => self.set_keys(action, None),
                }
            }
            if let Some(r) = self.recording.refused.filter(|r| r.action == action) {
                Frame::new().inner_margin(ROW).show(ui, |ui| self.refusal(ui, r));
            }
        }
    }

    /// Says why keys weren't taken, and what can be done about it.
    fn refusal(&mut self, ui: &mut Ui, r: Refused) {
        let keys = r.combo.label();
        let Some(user) = r.user else {
            let en = "{keys} can't be used as a shortcut here.";
            return wrapped(ui, &fill_plain("app.keys_fixed", en, &[("keys", &keys)]), |t| t.color(BAD));
        };
        let en = "{keys} is already used for “{action}”.";
        let name = user.plain_name();
        wrapped(ui, &fill_plain("app.keys_used", en, &[("keys", &keys), ("action", name)]), |t| t.color(BAD));
        if ui.button(t("app.keys_take", "Use it here instead")).clicked() {
            self.set_keys(r.action, Some(r.combo));
        }
    }
}

/// What the mouse does as well.
fn with_mouse(action: Action) -> Option<String> {
    match action {
        Action::ZoomIn | Action::ZoomOut => Some(lang::keys(&format!("Ctrl+{}", plain("keys.mmb", "Scroll wheel")))),
        Action::Duplicate => Some(lang::keys(&format!("Alt+{}", plain("helpDialog.drag", "drag")))),
        _ => None,
    }
}

/// The words that are looked for: each has to be in the name or in the keys.
struct Wanted(Vec<String>);

impl Wanted {
    fn new(search: &str) -> Self {
        Wanted(search.split_whitespace().map(str::to_lowercase).collect())
    }

    fn has(&self, name: &str, keys: &str) -> bool {
        let all = format!("{name} {keys}").to_lowercase();
        self.0.iter().all(|w| all.contains(w))
    }
}

/// The space around a shortcut in the list.
const ROW: egui::Margin = egui::Margin::symmetric(10, 4);

/// A section of the list, in a box of its own with its name above.
fn boxed(ui: &mut Ui, name: &str, add: impl FnOnce(&mut Ui)) {
    ui.add_space(16.0);
    ui.label(RichText::new(name).size(17.0).strong());
    ui.add_space(2.0);
    let line = ui.visuals().widgets.noninteractive.bg_stroke;
    Frame::new().stroke(line).corner_radius(8).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = 0.0;
        add(ui);
    });
}

/// A line of such a box, set apart from the one before.
fn row(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    let r = ui.min_rect();
    if r.height() > 0.0 {
        ui.painter().hline(r.x_range(), ui.cursor().top(), ui.visuals().widgets.noninteractive.bg_stroke);
    }
    Frame::new().inner_margin(ROW).show(ui, |ui| ui.horizontal(add));
}

/// A key of a text, that in English, and keys that can't be changed.
type Fixed<'a> = (&'a str, &'static str, &'a str);

fn fixed(ui: &mut Ui, rows: &[Fixed]) {
    for (key, english, keys) in rows {
        row(ui, |ui| {
            ui.label(t(key, english));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(RichText::new(lang::visual(&lang::keys(keys))).size(12.0).weak());
            });
        });
    }
}
