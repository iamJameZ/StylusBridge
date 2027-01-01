//! A box to find anything the app does by typing a part of its name.

use crate::app::{App, Dialog, Page, Toolbar, Tool};
use crate::editor::Editor;
use crate::keys::{Action, SHORTCUTS, Section};
use crate::lang::t;
use crate::ui::{Do, accent, search_box};
use egui::{Color32, FontId, Key, Modifiers, RichText, Sense, Ui, vec2};

/// How many of the last ones are kept.
const RECENT: usize = 5;

#[derive(Clone)]
enum Does {
    Act(Action),
    Choose(Do),
    Page(Page),
    Toolbar(Toolbar),
    Run(fn(&mut App, &egui::Context)),
    /// Something of the library.
    Item(String),
    Open(std::path::PathBuf),
}

#[derive(Clone)]
struct Command {
    name: String,
    keys: String,
    group: &'static str,
    does: Does,
    /// What can be on or off, and is on.
    on: bool,
}

pub struct Commands {
    text: String,
    at: usize,
    all: Vec<Command>,
    /// Whether what's in the library isn't among them yet, as it may have to be read first.
    waiting: bool,
    /// The list goes back to its start.
    to_top: bool,
}

fn plain_letters(s: &str) -> Vec<char> {
    let plain = |c: char| match c {
        'à'..='å' => 'a',
        'ç' => 'c',
        'è'..='ë' => 'e',
        'ì'..='ï' => 'i',
        'ñ' => 'n',
        'ò'..='ö' => 'o',
        'ù'..='ü' => 'u',
        c => c,
    };
    s.to_lowercase().chars().map(plain).collect()
}

/// How well a name fits what's typed: the less the better. Its letters are all there, in order.
fn fit(name: &str, wanted: &str) -> Option<usize> {
    let (name, wanted) = (plain_letters(name), plain_letters(wanted.trim()));
    if let Some(at) = name.windows(wanted.len().max(1)).position(|w| w == wanted) {
        let starts = at == 0 || !name[at - 1].is_alphanumeric();
        return Some(if at == 0 { 0 } else if starts { 1 } else { 2 });
    }
    let mut gaps = 0;
    let mut last = None;
    for c in wanted.iter().filter(|c| !c.is_whitespace()) {
        let from = last.map_or(0, |l| l + 1);
        let at = from + name[from..].iter().position(|n| n == c)?;
        gaps += usize::from(last.is_some_and(|l| at > l + 1));
        last = Some(at);
    }
    // letters from everywhere are no match
    (gaps <= 1 + wanted.len() / 2).then_some(3 + gaps)
}

fn needs_selection(a: Action) -> bool {
    use Action::*;
    matches!(
        a,
        FitSelection | CopyStyle | PasteStyle | Duplicate | Ungroup | Link | Order(_) | FlipX | FlipY | Lock | Wrap | AutoSize
            | SmallerText | BiggerText
    )
}

fn makes_sense(a: Action, ed: &Editor) -> bool {
    match a {
        Action::Palette => false,
        Action::Undo => ed.can_undo(),
        Action::Redo => ed.can_redo(),
        Action::Align(_) => ed.can_align(),
        Action::Distribute(_) => ed.can_distribute(),
        Action::Group => ed.can_group(),
        Action::EditLine => ed.selection().iter().any(|e| e.is_linear()),
        a => !needs_selection(a) || !ed.selected.is_empty(),
    }
}

impl App {
    pub fn open_commands(&mut self) {
        self.canvas.finish(&mut self.ed);
        let waiting = !self.at_home() && !self.view;
        let c = Commands { text: String::new(), at: 0, all: self.commands(), waiting, to_top: true };
        self.dialog = Some(Dialog::Commands(c));
    }

    fn commands(&mut self) -> Vec<Command> {
        let home = self.at_home();
        let mut out = vec![];
        for s in &SHORTCUTS {
            let a = s.action;
            let works = (!home || a.works_without_drawing()) && (!self.view || a.works_in_view_mode());
            if !works || !makes_sense(a, &self.ed) {
                continue;
            }
            let group = match s.section {
                Section::Tools => t("helpDialog.tools", "Tools"),
                Section::View => t("helpDialog.view", "View"),
                Section::Editor => t("helpDialog.editor", "Editor"),
            };
            out.push(Command { name: a.name().into(), keys: self.keys(a), group, does: Does::Act(a), on: self.is_on(a) });
        }
        let preferences = t("labels.preferences", "Preferences");
        let mut add = |name: &str, group, does, on| out.push(Command { name: name.into(), keys: String::new(), group, does, on });
        if !home {
            let entries = if self.ed.selected.is_empty() { vec![] } else { self.selection_entries() };
            let arrange = if self.ed.selected.is_empty() || self.view { vec![] } else { self.arrange_entries() };
            for e in entries.into_iter().chain(arrange).flatten() {
                if !matches!(e.what, Do::Act(_) | Do::Arrange) {
                    add(&e.label, t("element.selection", "Selection"), Does::Choose(e.what), false);
                }
            }
            let bar = t("app.toolbar", "Toolbar");
            for (side, name) in [
                (Toolbar::Left, t("labels.left", "Left")),
                (Toolbar::Right, t("labels.right", "Right")),
                (Toolbar::Top, t("app.toolbar_top", "Top (legacy)")),
            ] {
                add(&format!("{bar}: {name}"), preferences, Does::Toolbar(side), self.prefs.toolbar == side);
            }
        }
        add(t("labels.showHints", "Toolbar hints"), preferences, Does::Run(|a, _| a.prefs.hide_hints ^= true), !self.prefs.hide_hints);
        let name = t("app.keep_tool", "Keep selected tool active by default");
        add(name, preferences, Does::Run(|a, _| a.prefs.keep_tool ^= true), self.prefs.keep_tool);
        for page in Page::ALL {
            let shown = format!("{preferences}: {}", page.name());
            add(&shown, preferences, Does::Page(page), false);
        }
        let help = t("helpDialog.title", "Help");
        add(t("app.update_look", "Check for updates"), help, Does::Run(App::look_for_updates), false);
        add(t("helpDialog.github", "Report an issue"), help, Does::Run(|a, _| a.report_issue()), false);
        add(t("app.donate", "Donate"), help, Does::Run(|a, _| a.donate()), false);
        for p in &self.prefs.recent {
            let name = format!("{}: {}", t("app.open_recent", "Open recent"), crate::app::file_name(p));
            add(&name, t("helpDialog.editor", "Editor"), Does::Open(p.clone()), false);
        }
        out
    }

    /// Returns whether it stays open.
    pub fn commands_dialog(&mut self, ui: &mut Ui, c: &mut Commands) -> bool {
        const WIDTH: f32 = 520.0;
        if c.waiting && self.library.wake(ui.ctx()) {
            c.waiting = false;
            let group = t("toolBar.library", "Library");
            c.all.extend(self.library.named().into_iter().map(|(id, name)| Command {
                name,
                keys: String::new(),
                group,
                does: Does::Item(id),
                on: false,
            }));
        }
        ui.set_width(WIDTH);
        ui.set_height((ui.ctx().content_rect().height() - 120.0).min(440.0));
        let mut step = 0i32;
        ui.input_mut(|i| {
            step += i.consume_key(Modifiers::NONE, Key::ArrowDown) as i32;
            step -= i.consume_key(Modifiers::NONE, Key::ArrowUp) as i32;
        });
        let hint = t("commandPalette.search.placeholder", "Search menus, commands, and discover hidden gems");
        let edit = search_box(ui, &mut c.text, hint, WIDTH);
        let enter = edit.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
        if !edit.has_focus() {
            edit.request_focus();
        }
        if edit.changed() {
            (c.at, c.to_top) = (0, true);
        }

        // the last ones first, or the best ones
        let mut shown: Vec<(&'static str, &Command)> = vec![];
        if c.text.trim().is_empty() {
            let recent = t("commandPalette.recents", "Recently used");
            shown.extend(self.recent_commands.iter().filter_map(|n| c.all.iter().find(|a| a.name == *n)).map(|a| (recent, a)));
            let mut groups: Vec<&str> = vec![];
            c.all.iter().for_each(|a| if !groups.contains(&a.group) { groups.push(a.group) });
            shown.extend(groups.into_iter().flat_map(|g| c.all.iter().filter(move |a| a.group == g).map(move |a| (g, a))));
        } else {
            let mut found: Vec<(usize, &Command)> = c.all.iter().filter_map(|a| Some((fit(&a.name, &c.text)?, a))).collect();
            found.sort_by_key(|f| f.0);
            shown.extend(found.into_iter().map(|(_, a)| ("", a)));
        }
        let n = shown.len();
        if n > 0 {
            c.at = (c.at.min(n - 1) as i32 + step).rem_euclid(n as i32) as usize;
        }
        let mut chosen = shown.get(c.at).filter(|_| enter).map(|s| s.1.clone());
        ui.add_space(4.0);
        let mut list = egui::ScrollArea::vertical().auto_shrink(false);
        // it'd be where it was left the last time
        if std::mem::take(&mut c.to_top) {
            list = list.vertical_scroll_offset(0.0);
        }
        list.show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            if n == 0 {
                ui.vertical_centered(|ui| {
                    ui.add_space(24.0);
                    ui.label(t("commandPalette.search.noMatch", "No matching commands..."));
                });
            }
            let mut group = "";
            for (i, (g, a)) in shown.iter().enumerate() {
                if *g != group {
                    group = g;
                    let color = accent(ui.visuals().dark_mode);
                    ui.add_space(8.0);
                    ui.label(RichText::new(*g).size(12.0).color(color));
                    ui.add_space(4.0);
                }
                let row = command_row(ui, a, i == c.at);
                if row.clicked() {
                    chosen = Some((*a).clone());
                }
                if step != 0 && i == c.at {
                    row.scroll_to_me(None);
                }
            }
        });
        let Some(command) = chosen else { return true };
        self.recent_commands.retain(|r| *r != command.name);
        self.recent_commands.insert(0, command.name);
        self.recent_commands.truncate(RECENT);
        self.run_next = Some(Run(command.does));
        false
    }

    /// What was chosen is done once the box is gone.
    pub fn run_command(&mut self, ctx: &egui::Context) {
        let Some(Run(does)) = self.run_next.take() else { return };
        match does {
            Does::Act(a) => self.act(ctx, a),
            Does::Choose(d) => self.choose(ctx, d),
            Does::Page(p) => self.open_preferences(ctx, p),
            Does::Toolbar(side) => {
                self.prefs.toolbar = side;
                self.save_preferences();
            }
            Does::Run(f) => {
                f(self, ctx);
                self.save_preferences();
            }
            Does::Item(id) => {
                let at = self.canvas.view_center();
                self.insert_items(&[id], at);
                self.tool = Tool::Select;
            }
            Does::Open(p) => self.open_path(ctx, &p),
        }
    }
}

/// Something that was chosen.
pub struct Run(Does);

fn command_row(ui: &mut Ui, c: &Command, on: bool) -> egui::Response {
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width() - 8.0, 30.0), Sense::CLICK);
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::MenuItem, true, on, &c.name));
    let v = ui.visuals();
    if on || resp.hovered() {
        let fill = if on { v.selection.bg_fill } else { v.widgets.hovered.weak_bg_fill };
        ui.painter().rect_filled(r, 6.0, fill);
    }
    let ink = if on { v.selection.stroke.color } else { v.text_color() };
    let keys = ui.painter().layout_no_wrap(c.keys.clone(), FontId::proportional(11.0), v.weak_text_color());
    let wide = r.width() - keys.size().x - 60.0;
    let mut job = egui::text::LayoutJob::simple_singleline(crate::lang::visual(&c.name), FontId::proportional(13.0), ink);
    job.wrap = egui::text::TextWrapping::truncate_at_width(wide);
    let name = ui.painter().layout_job(job);
    ui.painter().galley(r.left_center() + vec2(10.0, -name.size().y / 2.0), name, ink);
    let end = r.right() - 10.0;
    ui.painter().galley(egui::pos2(end - keys.size().x, r.center().y - keys.size().y / 2.0), keys.clone(), Color32::GRAY);
    if c.on {
        let at = egui::Rect::from_center_size(egui::pos2(end - keys.size().x - 16.0, r.center().y), vec2(14.0, 14.0));
        crate::icons::paint(ui.painter(), at, crate::icons::TICK, ink, 1.5);
    }
    resp
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_found_by_a_part_of_them() {
        assert!(fit("Zoom in", "zoom") < fit("Reset zoom", "zoom") && fit("Reset zoom", "zoom") < fit("Bazoom", "zoom"));
        assert!(fit("Bring to front", "bfr").is_some() && fit("Bring to front", "tf").is_some());
        assert!(fit("Rectangle", "xyz").is_none() && fit("Rectangle", "elgnatcer").is_none());
        assert!(fit("Aperçu général", "apercu gen").is_some() && fit("Any", "").is_some());
    }
}
