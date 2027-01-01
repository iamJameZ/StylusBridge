//! The app's own window for choosing files, for Linux desktops that have none to show.

use crate::app::{App, Ask, cant_open, file_name};
use crate::icons;
use crate::lang::{fill_plain, t, visual};
use crate::ui::{BAD, accent, icon_button, wrapped};
use egui::{Color32, Context, FontId, Frame, Rect, RichText, Sense, Ui, pos2, vec2};
use std::path::{Path, PathBuf};

const ROW: f32 = 28.0;

pub struct FileWindow {
    pub ask: Ask,
    pub folder: PathBuf,
    /// What's in the folder, with whether each is one itself.
    list: Result<Vec<(PathBuf, bool)>, String>,
    places: Vec<PathBuf>,
    /// The file to open.
    picked: Option<PathBuf>,
    /// The name to save under.
    name: String,
    /// A file that's there already, which the user was told about.
    exists: Option<PathBuf>,
    /// Whether the name has been selected, to type another one right away.
    begun: bool,
}

impl FileWindow {
    pub fn new(ask: Ask, name: String, folder: Option<PathBuf>) -> FileWindow {
        let places = places();
        let documents = places.iter().find(|p| is_documents(p)).or(places.first()).cloned();
        let folder = folder.filter(|f| f.is_dir()).or(documents).unwrap_or_default();
        let mut f = FileWindow { ask, folder: folder.clone(), list: Ok(vec![]), places, picked: None, name, exists: None, begun: false };
        f.enter(folder);
        f
    }

    fn enter(&mut self, folder: PathBuf) {
        self.list = list(&folder, self.ask.kind().1).map_err(|e| e.to_string());
        self.folder = folder;
        self.picked = None;
    }

    /// Where to save, with the ending the name may lack.
    fn target(&self) -> PathBuf {
        let (name, ending) = (self.name.trim(), self.ask.kind().1[0]);
        let has = Path::new(name).extension().is_some_and(|e| e.eq_ignore_ascii_case(ending));
        self.folder.join(if has { name.into() } else { format!("{name}.{ending}") })
    }

    /// Returns the file once there's a choice, and `None` in it for cancelling.
    fn show(&mut self, ui: &mut Ui) -> Option<Option<PathBuf>> {
        let screen = ui.ctx().content_rect().size();
        ui.set_width((screen.x - 80.0).min(600.0));
        ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
        let saves = self.ask.saves();
        ui.heading(if saves { t("buttons.saveAs", "Save as") } else { t("buttons.load", "Open") });
        let mut answer = None;
        let mut done = false;
        if saves {
            ui.horizontal(|ui| {
                ui.label(t("labels.fileTitle", "File name"));
                let mut edit = egui::TextEdit::singleline(&mut self.name).desired_width(f32::INFINITY).show(ui);
                if !std::mem::replace(&mut self.begun, true) {
                    use egui::text::{CCursor, CCursorRange};
                    let stem = Path::new(&self.name).file_stem().unwrap_or_default().to_string_lossy().chars().count();
                    edit.state.cursor.set_char_range(Some(CCursorRange::two(CCursor::new(0), CCursor::new(stem))));
                    edit.state.store(ui.ctx(), edit.response.id);
                    edit.response.request_focus();
                }
                done = edit.response.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            });
        }
        let mut enter = None;
        ui.horizontal(|ui| {
            let up = self.folder.parent().map(Path::to_path_buf);
            let label = up.as_deref().map(shown).unwrap_or_default();
            if icon_button(ui, icons::FORWARD, &label, false, up.is_some(), 26.0, "").clicked() {
                enter = up;
            }
            ui.label(RichText::new(end_of(ui, &self.folder, ui.available_width() - 8.0)).weak());
        });
        let height = (screen.y - 270.0).clamp(ROW * 3.0, ROW * 11.0);
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            let column = |ui: &mut Ui, id: &str, width: f32, add: &mut dyn FnMut(&mut Ui)| {
                ui.allocate_ui(vec2(width, height), |ui| {
                    ui.vertical(|ui| {
                        ui.set_width(width);
                        let area = egui::ScrollArea::vertical().id_salt(id).auto_shrink(false).max_height(height);
                        area.min_scrolled_height(height).show(ui, add);
                    });
                });
            };
            column(ui, "places", 150.0, &mut |ui| {
                for p in &self.places {
                    if row(ui, p, true, *p == self.folder).clicked() {
                        enter = Some(p.clone());
                    }
                }
            });
            // another folder starts at its top
            let id = format!("list {}", self.folder.display());
            column(ui, &id, ui.available_width(), &mut |ui| match &self.list {
                Err(e) => wrapped(ui, &cant_open(&shown(&self.folder), e), |t| t),
                Ok(list) => {
                    for (p, folder) in list {
                        let r = row(ui, p, *folder, self.picked.as_ref() == Some(p));
                        // the second click on a folder is on what's in it already
                        let twice = r.double_clicked();
                        if *folder {
                            if r.clicked() && !twice {
                                enter = Some(p.clone());
                            }
                        } else if twice {
                            done |= self.picked.as_ref() == Some(p);
                        } else if r.clicked() {
                            self.picked = Some(p.clone());
                            if saves {
                                self.name = file_name(p);
                            }
                        }
                    }
                }
            });
        });
        let target = if saves { (!self.name.trim().is_empty()).then(|| self.target()) } else { self.picked.clone() };
        let exists = saves && target.is_some() && self.exists == target;
        if exists {
            let text = fill_plain("app.exists", "“{name}” is already there. Replace it?", &[("name", self.name.trim())]);
            let color = if ui.visuals().dark_mode { crate::ui::BAD_IN_DARK } else { BAD };
            wrapped(ui, &text, |t| t.color(color));
        }
        ui.horizontal(|ui| {
            let label = match (saves, exists) {
                (_, true) => t("app.replace", "Replace"),
                (true, _) => t("buttons.saveAs", "Save"),
                _ => t("buttons.load", "Open"),
            };
            let clicked = ui.add_enabled(target.is_some(), egui::Button::new(label)).clicked();
            if ui.button(t("buttons.cancel", "Cancel")).clicked() {
                answer = Some(None);
            }
            if let Some(p) = target.filter(|_| clicked || done) {
                let folder = self.folder.join(self.name.trim());
                if saves && folder.is_dir() {
                    enter = Some(folder);
                } else if saves && !(exists && clicked) && p.exists() {
                    self.exists = Some(p);
                } else {
                    answer = Some(Some(p));
                }
            }
        });
        if let Some(f) = enter {
            self.enter(f);
            ui.ctx().request_repaint();
        }
        answer
    }
}

/// What a folder or file is called; the topmost one has no name.
fn shown(path: &Path) -> String {
    visual(&path.file_name().map_or_else(|| path.display().to_string(), |n| n.to_string_lossy().into_owned()))
}

/// As much of the end of a path as there's room for.
fn end_of(ui: &Ui, path: &Path, width: f32) -> String {
    let font = egui::TextStyle::Body.resolve(ui.style());
    let fits = |s: &str| ui.painter().layout_no_wrap(s.into(), font.clone(), Color32::BLACK).size().x <= width;
    let whole = path.display().to_string();
    if fits(&whole) {
        return whole;
    }
    let mut rest = path;
    while let Ok(r) = rest.strip_prefix(rest.components().next().map(|c| PathBuf::from(c.as_os_str())).unwrap_or_default()) {
        if r.as_os_str().is_empty() || r == rest {
            break;
        }
        rest = r;
        let s = format!("…{}{}", std::path::MAIN_SEPARATOR, r.display());
        if fits(&s) {
            return s;
        }
    }
    shown(path)
}

fn row(ui: &mut Ui, path: &Path, folder: bool, on: bool) -> egui::Response {
    let name = shown(path);
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, on, &name));
    if resp.gained_focus() {
        resp.scroll_to_me(None);
    }
    if !ui.is_rect_visible(r) {
        return resp;
    }
    let v = ui.visuals();
    if on || resp.hovered() || resp.has_focus() {
        let color = if on { v.selection.bg_fill } else { v.widgets.hovered.bg_fill };
        ui.painter().rect_filled(r, 6.0, color);
    }
    let at = Rect::from_center_size(pos2(r.left() + 16.0, r.center().y), vec2(16.0, 16.0));
    let (icon, color) = if folder { (icons::FOLDER, accent(v.dark_mode)) } else { (icons::PENCIL, v.weak_text_color()) };
    icons::paint(ui.painter(), at, icon, color, 1.3);
    let mut job = egui::text::LayoutJob::simple_singleline(name, FontId::proportional(14.0), v.text_color());
    job.wrap = egui::text::TextWrapping::truncate_at_width(r.width() - 44.0);
    let text = ui.painter().layout_job(job);
    ui.painter().galley(pos2(r.left() + 32.0, r.center().y - text.size().y / 2.0), text, v.text_color());
    resp
}

/// The folders in one, and its files with one of these endings, without the hidden ones.
fn list(folder: &Path, endings: &[&str]) -> std::io::Result<Vec<(PathBuf, bool)>> {
    let all = std::fs::read_dir(folder)?.flatten().map(|e| e.path());
    let mut list: Vec<_> = all.filter(|p| !file_name(p).starts_with('.')).map(|p| (p.is_dir(), p)).collect();
    let fits = |p: &Path| p.extension().is_some_and(|e| endings.iter().any(|x| e.eq_ignore_ascii_case(x)));
    list.retain(|(folder, p)| *folder || fits(p));
    list.sort_by_cached_key(|(folder, p)| (!folder, file_name(p).to_lowercase()));
    Ok(list.into_iter().map(|(folder, p)| (p, folder)).collect())
}

/// The user's folders with names in their language, as desktops write them down.
fn user_folders(home: &Path) -> Vec<PathBuf> {
    let written = crate::app::config_dir().and_then(|d| std::fs::read_to_string(d.join("user-dirs.dirs")).ok());
    let written = written.unwrap_or_default();
    ["DESKTOP", "DOCUMENTS", "DOWNLOAD", "PICTURES"].iter().zip(["Desktop", "Documents", "Downloads", "Pictures"]).map(|(key, name)| {
        let line = written.lines().find_map(|l| l.trim().strip_prefix(&format!("XDG_{key}_DIR=")));
        match line.map(|l| l.trim_matches('"')) {
            Some(l) => l.strip_prefix("$HOME/").map_or_else(|| PathBuf::from(l), |l| home.join(l)),
            None => home.join(name),
        }
    }).collect()
}

fn is_documents(path: &Path) -> bool {
    std::env::home_dir().is_some_and(|h| user_folders(&h)[1] == path)
}

/// Where people keep their files: their own folders, the drives they put in, and the whole disk.
fn places() -> Vec<PathBuf> {
    let home = std::env::home_dir().unwrap_or_default();
    let mut all = vec![home.clone()];
    all.extend(user_folders(&home));
    if let Some(user) = std::env::var_os("USER") {
        for media in ["/media", "/run/media"] {
            let drives = std::fs::read_dir(Path::new(media).join(&user));
            all.extend(drives.into_iter().flatten().flatten().map(|d| d.path()));
        }
    }
    all.extend(home.ancestors().last().map(Path::to_path_buf));
    let mut known = vec![];
    // one that's switched off is written down as the home folder
    all.retain(|p| p.is_dir() && !known.contains(p) && { known.push(p.clone()); true });
    all
}

impl App {
    pub fn show_files(&mut self, ctx: &Context) {
        let Some(mut files) = self.files.take() else { return };
        let frame = Frame::window(&ctx.global_style()).inner_margin(20);
        let modal = egui::Modal::new(egui::Id::unique("files")).frame(frame).show(ctx, |ui| files.show(ui));
        let closed = modal.should_close().then_some(None);
        match modal.inner.or(closed) {
            None => self.files = Some(files),
            Some(path) => {
                if path.is_some() {
                    self.last_folder = Some(files.folder);
                }
                self.asking = None;
                self.answered(ctx, files.ask, path.into_iter().collect());
            }
        }
    }
}

/// Hears when nothing could show a file window: the crate for them only logs that.
#[cfg(target_os = "linux")]
pub mod failure {
    use std::sync::atomic::{AtomicBool, Ordering};

    static HEARD: AtomicBool = AtomicBool::new(false);

    struct Ear;

    impl log::Log for Ear {
        fn enabled(&self, about: &log::Metadata) -> bool {
            about.level() == log::Level::Error && about.target().starts_with("rfd")
        }

        fn log(&self, record: &log::Record) {
            // it's what's tried last
            if self.enabled(record.metadata()) && record.args().to_string().contains("zenity") {
                HEARD.store(true, Ordering::Relaxed);
            }
        }

        fn flush(&self) {}
    }

    pub fn listen() {
        if log::set_logger(&Ear).is_ok() {
            log::set_max_level(log::LevelFilter::Error);
        }
    }

    /// Whether there was one since the last time.
    pub fn take() -> bool {
        HEARD.swap(false, Ordering::Relaxed)
    }
}
