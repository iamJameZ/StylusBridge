//! The application: state, files, keyboard shortcuts and the window's life cycle.

use crate::ai;
use crate::canvas::{Canvas, Gesture};
use crate::chart::Pasted;
use crate::color;
use crate::chart_window::ChartWindow;
use crate::commands::{Commands, Run};
use crate::connect::{Connections, Places};
use crate::describe::Describe;
use crate::editor::{ArrowType, Editor, Snapshot, same_elements, set_arrow_type};
use crate::embed;
use crate::export::{self, Settings as ExportSettings};
use crate::files::FileWindow;
use crate::find::Find;
use crate::convert::Switcher;
use crate::flowchart::Way;
use crate::geom::*;
use crate::home::Home;
use crate::keys::{Action, Combo, Keys};
use crate::lang::{self, fill, fill_plain, plain, t};
use crate::hyperlink::LinkBox;
use crate::library::{Library, is_library};
use crate::link::Link;
use crate::minimap::Minimap;
use crate::model::*;
use crate::pdf;
use crate::pptx;
use crate::preferences::Recording;
use crate::numbers::Numbers;
use crate::pick::Picking;
use crate::present::Slides;
use crate::raster;
use crate::shape;
use crate::side::Side;
use crate::text;
use crate::update::Updates;
use egui::{Context, Key, Modifiers, ViewportCommand};
use serde::{Deserialize, Serialize};
use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Tool {
    Hand,
    Select,
    Rectangle,
    Diamond,
    Ellipse,
    Arrow,
    Line,
    Draw,
    Text,
    Image,
    Eraser,
    Frame,
    Note,
    Embed,
    /// Turns a freehand stroke into the shape it looks like.
    Sketch,
    Laser,
    /// The bucket.
    Fill,
    Lasso,
    /// Text to diagram. It asks for the text right away.
    Diagram,
}

impl Tool {
    /// The kind of element it draws by dragging a box or a line.
    pub fn kind(self) -> Option<Kind> {
        Some(match self {
            Tool::Rectangle => Kind::Rectangle,
            Tool::Diamond => Kind::Diamond,
            Tool::Ellipse => Kind::Ellipse,
            Tool::Arrow => Kind::Arrow,
            Tool::Line => Kind::Line,
            Tool::Draw => Kind::Freedraw,
            Tool::Text => Kind::Text,
            Tool::Frame => Kind::Frame,
            Tool::Note => Kind::StickyNote,
            Tool::Embed => Kind::Other("embeddable".into()),
            _ => return None,
        })
    }
}

/// What to do once unsaved changes are dealt with.
#[derive(Clone, Copy, Debug)]
pub enum Next {
    Quit,
    /// Close the tab in front.
    Close,
}

fn svg_of(scene: &Scene, s: &ExportSettings) -> Result<String, String> {
    let drawing = s.drawing.then(|| scene.to_file());
    export::svg(&scene.elements, &scene.files, scene.background(), s, drawing.as_deref())
}

pub enum Dialog {
    Unsaved(Next),
    Export { format: Format, settings: ExportSettings, selection: bool, page: usize, preview: Option<Preview> },
    Preferences(Page),
    /// Text to diagram.
    Describe,
    ClearCanvas,
    /// Asks for the web page of an embed.
    Address { id: String, text: String, problem: bool },
    /// The public libraries.
    Libraries,
    /// Asks before taking these out of the library.
    RemoveItems(Vec<String>),
    ResetLibrary,
    /// What to make of a table that was pasted.
    Chart(Pasted),
    /// Makes a chart from numbers that are typed.
    InsertChart,
    Commands(Commands),
    /// A file that couldn't be saved, and what was open before.
    CantSave { ask: Ask, path: PathBuf, reason: String, blocked: bool, under: Option<Box<Dialog>> },
}

/// What a drawing is exported as.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Png,
    Svg,
    Pdf,
    PowerPoint,
}

/// A page of the preferences.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    Appearance,
    General,
    Shortcuts,
    Ai,
    Language,
    Updates,
}

pub struct Preview {
    pub key: String,
    pub texture: Option<egui::TextureHandle>,
    /// How large what's on it is.
    pub size: [f64; 2],
    pub pages: usize,
    /// The page or slide it's on, if that isn't as large.
    pub shape: Option<(f64, f64)>,
    pub paper: Option<color::Rgba>,
}

/// Requests that need a native dialog, done at the end of the frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ask {
    Open,
    SaveAs,
    Image,
    ExportPng,
    ExportSvg,
    ExportPdf,
    ExportPptx,
    OpenLibrary,
    SaveLibrary,
}

impl Ask {
    pub fn saves(self) -> bool {
        !matches!(self, Ask::Open | Ask::OpenLibrary | Ask::Image)
    }

    /// What the files are called and how their names end. New ones get the first ending.
    pub fn kind(self) -> (&'static str, &'static [&'static str]) {
        match self {
            Ask::Open => (plain("app.drawing", "Excalidraw drawing"), &["excalidraw", "json", "excalidrawlib", "png", "svg"]),
            Ask::SaveAs => (plain("app.drawing", "Excalidraw drawing"), &["excalidraw"]),
            Ask::OpenLibrary => (plain("toolBar.library", "Library"), &["excalidrawlib", "json"]),
            Ask::SaveLibrary => (plain("toolBar.library", "Library"), &["excalidrawlib"]),
            Ask::Image => (plain("app.images", "Images"), &["png", "jpg", "jpeg", "gif", "webp", "bmp", "svg"]),
            Ask::ExportPng => ("PNG", &["png"]),
            Ask::ExportSvg => ("SVG", &["svg"]),
            Ask::ExportPdf => ("PDF", &["pdf"]),
            Ask::ExportPptx => ("PowerPoint", &["pptx"]),
        }
    }
}

/// A file dialog of the desktop's that hasn't answered yet.
pub(crate) struct Asking {
    ask: Ask,
    since: Instant,
    answer: Receiver<Vec<PathBuf>>,
    /// Whether another window was in front since, as the dialog is once it's there.
    left: bool,
}

/// How long the desktop has to show a file dialog.
const PATIENCE: Duration = Duration::from_secs(5);

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Preferences {
    pub dark: bool,
    pub grid: bool,
    /// Line up what's moved, sized and drawn with what's around it.
    pub snap: bool,
    /// Don't attach arrows to shapes.
    pub no_binding: bool,
    /// Don't draw them to the middles of sides.
    pub no_midpoints: bool,
    /// Leave out all but the tools.
    pub zen: bool,
    /// Not kept: each start is without it.
    #[serde(skip)]
    pub minimap: bool,
    pub recent: Vec<PathBuf>,
    /// Don't let AI apps see and change the drawing.
    pub refuse_agents: bool,
    /// Tools the toolbar leaves out.
    pub hidden_tools: Vec<Tool>,
    /// The code of the interface's language.
    pub language: String,
    pub ai: ai::Settings,
    /// Only look for updates when asked to.
    pub no_update_check: bool,
    /// Leave out the instructions above the canvas.
    pub hide_hints: bool,
    /// Where the toolbar is.
    pub toolbar: Toolbar,
    /// Start with drawing tools staying active.
    pub keep_tool: bool,
    /// Whether the selection box and the lasso also take what they only touch.
    pub select_touched: bool,
    /// After how many seconds the laser's line is gone, unless it's as at first.
    pub laser_time: Option<f64>,
    /// And its colour.
    pub laser_color: Option<String>,
    /// Whether the panel at the side stays when there's a click outside of it.
    pub side_pinned: bool,
    /// The shortcuts that were changed.
    pub keys: Keys,
    /// For how many seconds a slide is shown when they change by themselves. 0 is as at first.
    pub slide_seconds: u32,
    /// Whether the first slide follows the last one then.
    pub slides_repeat: bool,
    /// Whether PowerPoint gets pictures of the slides.
    pub slide_pictures: bool,
    /// The fonts that are first in the list, as drawings have them.
    pub favorite_fonts: Vec<serde_json::Value>,
    /// The drawings to open again after an update.
    pub reopen: Vec<PathBuf>,
}

/// Where the toolbar is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Toolbar {
    #[default]
    Left,
    Right,
    /// A bar over the canvas, as in the original.
    Top,
}

impl Preferences {
    pub fn laser_time(&self) -> f64 {
        self.laser_time.filter(|t| t.is_finite()).map_or(1.0, |t| t.clamp(0.5, 10.0))
    }

    pub fn laser_color(&self) -> &str {
        self.laser_color.as_deref().filter(|c| color::parse(c).is_some()).unwrap_or("#ff0000")
    }

    pub fn read(data_dir: &Path) -> Self {
        let s = std::fs::read_to_string(data_dir.join("settings.json")).ok();
        s.and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
    }
}

/// An open drawing. What the one in front has is in the app itself, and its place here is
/// empty until another one comes to the front.
#[derive(Default)]
struct Tab {
    /// Tells drawings without a file apart.
    number: usize,
    /// What the picture was called that it came from.
    name: Option<String>,
    /// While quitting: its changes needn't be saved.
    given_up: bool,
    ed: Editor,
    canvas: Canvas,
    path: Option<PathBuf>,
    agent_left: Option<Snapshot>,
    recovery: Option<Recovery>,
}

pub struct App {
    tabs: Vec<Tab>,
    front: usize,
    pub ed: Editor,
    pub tool: Tool,
    /// The one before the hand or the eraser.
    previous: Tool,
    /// Keep the tool after drawing instead of going back to selecting.
    pub keep_tool: bool,
    /// Off in tests, where nobody could answer them.
    pub file_dialogs: bool,
    pub canvas: Canvas,
    pub prefs: Preferences,
    /// The drawing can only be looked at.
    pub view: bool,
    pub minimap: Minimap,
    pub path: Option<PathBuf>,
    pub dialog: Option<Dialog>,
    pub ask: Option<Ask>,
    pub toast: Option<(String, f64)>,
    pub(crate) after_save: Option<Next>,
    style_source: Option<(Arc<Element>, Option<Arc<Element>>)>,
    title: String,
    quitting: bool,
    data_dir: Option<PathBuf>,
    recovery: Option<Recovery>,
    /// The connection for AI apps.
    pub link: Option<Link>,
    /// What starting the app again is to open.
    pub later_starts: Option<std::sync::mpsc::Receiver<Vec<PathBuf>>>,
    pub connections: Option<Connections>,
    /// How the drawing was after an AI app's last change.
    pub agent_left: Option<Snapshot>,
    focused: bool,
    pub describe: Describe,
    pub charts: ChartWindow,
    pub font_list: crate::font_window::FontList,
    /// The menu bar is the window's title bar as well.
    pub own_title_bar: bool,
    /// The desktop has just been asked to move the window.
    pub(crate) window_moves: bool,
    pub icon: Option<egui::TextureHandle>,
    /// Not in tests, which mustn't reach out.
    pub updates: Option<Updates>,
    /// A file dialog that's open beside the window.
    pub(crate) asking: Option<Asking>,
    /// The app's own file window, while it's open.
    pub files: Option<FileWindow>,
    /// Whether the desktop has shown that it has no file dialogs.
    own_files: bool,
    /// Where the buttons are that open and close the panel at the side.
    pub side_button: egui::Rect,
    /// The library or the slides.
    pub last_side: crate::side::Side,
    /// Where that panel is, or would be.
    pub side_rect: egui::Rect,
    pub(crate) last_folder: Option<PathBuf>,
    pub recording: Recording,
    /// What's looked for among the shortcuts.
    pub keys_search: String,
    pub slides: Slides,
    pub library: Library,
    /// What's shown of the selected element's link.
    pub link_box: Option<LinkBox>,
    /// The types the selection can become, below it.
    pub switcher: Option<Switcher>,
    /// While a colour is picked from the canvas.
    pub picking: Option<Picking>,
    pub find: Find,
    pub numbers: Numbers,
    /// Names of what the command palette did last.
    pub recent_commands: Vec<String>,
    /// What was chosen there now.
    pub run_next: Option<Run>,
    /// Whether the panel with colours and fonts is there.
    pub properties_shown: bool,
    /// The last web page that was opened, for tests.
    pub opened: Option<String>,
    /// What's there instead while no drawing is open.
    pub home: Home,
    /// IPC link to StylusBridge when launched as its native canvas companion.
    pub stylusbridge: Option<crate::stylusbridge::StylusBridgeLink>,
}

/// A copy of unsaved work, for after a crash. The lock tells a running instance's
/// file from one left behind.
struct Recovery {
    file: PathBuf,
    lock_path: PathBuf,
    _lock: File,
    written: Vec<Arc<Element>>,
    at: f64,
}

impl Recovery {
    fn new(file: PathBuf, lock_path: PathBuf, lock: File) -> Self {
        Recovery { file, lock_path, _lock: lock, written: vec![], at: 0.0 }
    }

    /// Its drawing is closed.
    fn end(self) {
        let Recovery { file, lock_path, _lock, .. } = self;
        drop(_lock);
        let _ = std::fs::remove_file(file);
        let _ = std::fs::remove_file(lock_path);
    }
}

/// Whether two paths are the same file, however they're written.
fn same_file(a: &Path, b: &Path) -> bool {
    a == b || matches!((a.canonicalize(), b.canonicalize()), (Ok(a), Ok(b)) if a == b)
}

pub fn default_data_dir() -> Option<PathBuf> {
    Some(config_dir()?.join("excalidraw-rs"))
}

/// Where programs keep their settings.
#[cfg(windows)]
pub fn config_dir() -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(PathBuf::from)
}

#[cfg(target_os = "linux")]
pub fn config_dir() -> Option<PathBuf> {
    let set = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).filter(|d| d.is_absolute());
    set.or_else(|| Some(std::env::home_dir()?.join(".config")))
}

#[cfg(target_os = "macos")]
pub fn config_dir() -> Option<PathBuf> {
    Some(std::env::home_dir()?.join("Library").join("Application Support"))
}

/// Makes a folder that other users can't look into. In Windows' AppData none can anyway.
pub fn private_dir(dir: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    #[cfg(unix)]
    std::fs::set_permissions(dir, std::os::unix::fs::PermissionsExt::from_mode(0o700))?;
    Ok(())
}

pub fn cant_open(name: &str, reason: &str) -> String {
    fill("app.cant_open", "Couldn't open {name}: {reason}", &[("name", name), ("reason", reason)])
}

/// Replaces a file in one go, so a crash can't leave half of it.
pub fn write_file(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    write_file_with(path, |f| std::io::Write::write_all(f, bytes))
}

/// The same for what's too large to have it all in memory.
pub fn write_file_with(path: &Path, fill: impl FnOnce(&mut std::fs::File) -> std::io::Result<()>) -> std::io::Result<()> {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(".tmp");
    let tmp = path.with_file_name(name);
    let mut file = std::fs::File::create(&tmp)?;
    let filled = fill(&mut file);
    drop(file);
    filled.and_then(|()| std::fs::rename(&tmp, path)).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })
}

/// Whether Windows protects the folder from apps it doesn't know. It says then that there isn't
/// such a file, which there needn't be to make one.
pub fn is_blocked(path: &Path, e: &std::io::Error) -> bool {
    cfg!(windows) && e.raw_os_error() == Some(2) && path.parent().is_some_and(|p| p.is_dir())
}

/// Why a file couldn't be saved.
pub fn reason(path: &Path, e: &std::io::Error) -> String {
    if is_blocked(path, e) { plain("app.blocked", "Windows stopped the app from saving").into() } else { e.to_string() }
}

impl App {
    /// `data_dir` is where preferences and recovery files go; `None` keeps nothing.
    pub fn new(ctx: &Context, data_dir: Option<PathBuf>, open: Option<PathBuf>) -> Self {
        crate::ui::setup(ctx);
        let prefs = data_dir.as_deref().map(Preferences::read).unwrap_or_default();
        lang::set(&prefs.language);
        let library = Library::new(data_dir.as_ref().map(|d| d.join("library")));
        let keep_tool = prefs.keep_tool;
        let mut app = App {
            tabs: vec![Tab { number: 1, ..Default::default() }],
            front: 0,
            ed: Editor::default(),
            tool: Tool::Select,
            previous: Tool::Select,
            keep_tool,
            file_dialogs: true,
            canvas: Canvas::default(),
            prefs,
            view: false,
            minimap: Minimap::default(),
            path: None,
            dialog: None,
            ask: None,
            toast: None,
            after_save: None,
            style_source: None,
            title: String::new(),
            quitting: false,
            data_dir,
            recovery: None,
            link: None,
            later_starts: None,
            connections: None,
            agent_left: None,
            focused: false,
            describe: Describe::default(),
            charts: ChartWindow::default(),
            font_list: Default::default(),
            own_title_bar: false,
            window_moves: false,
            icon: None,
            updates: None,
            asking: None,
            files: None,
            own_files: false,
            side_button: egui::Rect::NOTHING,
            last_side: crate::side::Side::Library,
            side_rect: egui::Rect::NOTHING,
            last_folder: None,
            recording: Recording::default(),
            keys_search: String::new(),
            slides: Slides::default(),
            library,
            link_box: None,
            switcher: None,
            picking: None,
            find: Find::default(),
            numbers: Numbers::default(),
            recent_commands: vec![],
            run_next: None,
            properties_shown: false,
            opened: None,
            home: Home::default(),
            stylusbridge: None,
        };
        app.allow_agents(ctx, !app.prefs.refuse_agents);
        if let Some(d) = &app.data_dir {
            let usual = crate::link::is_usual(d);
            if let Some(p) = if usual { Places::usual() } else { Some(Places::within(d)) } {
                let mut c = Connections::new(p, d);
                c.outside = usual;
                c.check(ctx);
                app.connections = Some(c);
            }
        }
        // opened with a file, leave earlier unsaved work for the next plain start
        let left = app.left_behind(open.is_none());
        app.recovery = app.new_recovery();
        let again = std::mem::take(&mut app.prefs.reopen);
        for p in again.iter().filter(|p| p.exists()) {
            app.open_path(ctx, p);
        }
        if let Some(p) = open {
            app.open_path(ctx, &p);
        } else if !left.is_empty() {
            for (scene, recovery) in left {
                app.make_room();
                app.load(Editor::new(scene), None);
                app.ed.mark_unsaved();
                // kept on disk under this instance's lock until it's saved
                if let Some(r) = app.recovery.replace(recovery) {
                    r.end();
                }
            }
            app.say(ctx, t("app.recovered", "Recovered unsaved work from last time"));
        }
        app.home.open = app.tabs.len() == 1 && app.path.is_none() && app.ed.elements().is_empty();
        app
    }

    /// Lets AI apps in, or not.
    pub fn allow_agents(&mut self, ctx: &Context, allow: bool) {
        self.prefs.refuse_agents = !allow;
        self.link = None;
        if let Some(d) = self.data_dir.clone().filter(|_| allow) {
            match Link::start(ctx, &d) {
                Ok(l) => self.link = Some(l),
                Err(e) => eprintln!("AI apps can't connect: {e}"),
            }
        }
    }

    pub fn say(&mut self, ctx: &Context, message: impl Into<String>) {
        self.toast = Some((message.into(), ctx.input(|i| i.time) + 4.0));
    }

    // ------------------------------------------------------------------ tabs

    pub fn tab_count(&self) -> usize {
        if self.home.open { 0 } else { self.tabs.len() }
    }

    pub fn front_tab(&self) -> usize {
        self.front
    }

    pub fn tab_path(&self, i: usize) -> Option<&Path> {
        if i == self.front { self.path.as_deref() } else { self.tabs[i].path.as_deref() }
    }

    pub fn tab_is_dirty(&self, i: usize) -> bool {
        if i == self.front { self.ed.is_dirty() } else { self.tabs[i].ed.is_dirty() }
    }

    pub fn tab_name(&self, i: usize) -> String {
        match (self.tab_path(i), self.tabs[i].number) {
            (Some(p), _) => p.file_stem().unwrap_or_default().to_string_lossy().into_owned(),
            _ if self.tabs[i].name.is_some() => self.tabs[i].name.clone().unwrap_or_default(),
            (None, 0 | 1) => plain("labels.untitled", "Untitled").into(),
            (None, n) => format!("{} {n}", plain("labels.untitled", "Untitled")),
        }
    }

    /// Completes what's being drawn or typed.
    pub fn settle(&mut self) {
        self.keep_link();
        self.canvas.finish(&mut self.ed);
        self.ed.commit();
    }

    /// Swaps what the app has with what the tab in front has.
    fn exchange(&mut self) {
        let t = &mut self.tabs[self.front];
        std::mem::swap(&mut self.ed, &mut t.ed);
        std::mem::swap(&mut self.canvas, &mut t.canvas);
        std::mem::swap(&mut self.path, &mut t.path);
        std::mem::swap(&mut self.agent_left, &mut t.agent_left);
        std::mem::swap(&mut self.recovery, &mut t.recovery);
    }

    /// Brings a drawing to the front.
    pub fn show_tab(&mut self, i: usize) {
        if i == self.front || i >= self.tabs.len() {
            return;
        }
        self.stop_presenting();
        self.settle();
        self.write_recovery(f64::INFINITY);
        let before = self.front;
        self.exchange();
        self.front = i;
        self.exchange();
        let left = &mut self.tabs[before];
        // the tools and colours at hand are for all drawings
        self.ed.style = left.ed.style.clone();
        self.canvas.take_over(&mut left.canvas);
    }

    /// Shows the next drawing, or the one before.
    fn next_tab(&mut self, back: bool) {
        let n = self.tabs.len();
        self.show_tab((self.front + if back { n - 1 } else { 1 }) % n);
    }

    /// The lowest number no other drawing without a file has.
    fn free_number(&self) -> usize {
        let taken = |n: usize| (0..self.tabs.len()).any(|i| self.tab_path(i).is_none() && self.tabs[i].number == n);
        (1..).find(|n| !taken(*n)).expect("some are free")
    }

    /// Starts an empty drawing in a tab of its own. The tool stays the same.
    pub fn new_tab(&mut self) {
        self.view = false;
        if std::mem::take(&mut self.home.open) {
            // the one that's there already
            self.canvas.reset();
            return;
        }
        let recovery = self.new_recovery();
        self.tabs.push(Tab { number: self.free_number(), recovery, ..Default::default() });
        self.show_tab(self.tabs.len() - 1);
        self.canvas.reset();
    }

    /// Has an empty drawing in front to load something in.
    fn make_room(&mut self) {
        self.stop_presenting();
        self.settle();
        if self.path.is_some() || self.ed.is_dirty() || !self.ed.elements().is_empty() {
            self.new_tab();
        }
    }

    /// Closes a tab, asking first if it has changes.
    pub fn close_tab(&mut self, ctx: &Context, i: usize) {
        self.settle();
        if self.tab_is_dirty(i) {
            self.show_tab(i);
            self.leave(ctx, Next::Close);
        } else {
            self.drop_tab(i);
        }
    }

    fn drop_tab(&mut self, i: usize) {
        if self.tabs.len() == 1 {
            // there's always one, though the page for starting is there instead
            let tool = self.tool;
            self.load(Editor::default(), None);
            self.tool = tool;
            self.home.open = true;
            self.agent_left = None;
            self.tabs[0].number = 1;
            return self.drop_recovery_file();
        }
        if i == self.front {
            self.show_tab(if i + 1 < self.tabs.len() { i + 1 } else { i - 1 });
        }
        if let Some(r) = self.tabs.remove(i).recovery {
            r.end();
        }
        if i < self.front {
            self.front -= 1;
        }
    }

    // ----------------------------------------------------------------- files

    fn load(&mut self, ed: Editor, path: Option<PathBuf>) {
        let style = self.ed.style.clone();
        self.ed = ed;
        self.ed.style = style;
        self.path = path;
        self.tabs[self.front].name = None;
        self.tool = Tool::Select;
        self.canvas.reset();
        self.home.open = false;
    }

    /// Opens a drawing in a tab, or shows the one it's open in.
    /// Opens what the app was started with since, once there's no dialog in the way.
    fn open_for_later_starts(&mut self, ctx: &Context) {
        if self.dialog.is_some() || self.is_asking() || self.quitting || ctx.input(|i| i.pointer.any_down()) {
            return;
        }
        #[allow(unused_mut)]
        let mut paths: Vec<_> = self.later_starts.iter().flat_map(|r| r.try_iter().flatten()).collect();
        #[cfg(target_os = "macos")]
        paths.extend(crate::delegate::opened());
        for p in paths {
            self.open_path(ctx, &p);
        }
    }

    pub fn open_path(&mut self, ctx: &Context, path: &Path) {
        if is_library(path) {
            return self.open_library(ctx, path);
        }
        // pictures can have a drawing in them, but it isn't saved there
        let picture = embed::can_have(path);
        let read = if picture {
            std::fs::read(path).map_err(|e| e.to_string()).and_then(|b| embed::drawing(&b).ok_or_else(|| not_a_drawing().into()))
        } else {
            std::fs::read_to_string(path).map_err(|e| e.to_string())
        };
        let open = (0..self.tabs.len()).find(|i| self.tab_path(*i).is_some_and(|p| same_file(p, path)));
        if let Some(i) = open {
            self.show_tab(i);
            self.settle();
            // unless another program changed the file
            if self.ed.is_dirty() || read.as_ref().is_ok_and(|t| *t == self.ed.scene.to_file()) {
                return self.remember(path);
            }
        }
        match read.and_then(|t| Scene::parse(&t)) {
            Ok(scene) => {
                if open.is_none() {
                    self.make_room();
                }
                self.load(Editor::new(scene), (!picture).then(|| path.into()));
                self.drop_recovery_file();
                if picture {
                    self.tabs[self.front].name = path.file_stem().map(|n| n.to_string_lossy().into_owned());
                } else {
                    self.remember(path);
                }
                self.tell_missing_fonts(ctx);
            }
            Err(e) => {
                self.prefs.recent.retain(|p| p != path);
                self.say(ctx, cant_open(&file_name(path), &e));
            }
        }
    }

    pub fn save_path(&mut self, ctx: &Context, path: &Path) -> bool {
        let saved = self.write_drawing(ctx, path);
        if let Err(e) = &saved {
            let values = [("name", &*file_name(path)), ("reason", &reason(path, e))];
            self.say(ctx, fill("app.cant_save", "Couldn't save {name}: {reason}", &values));
        }
        saved.is_ok()
    }

    /// Saves it for the user, and goes on with what that was for.
    fn save_to(&mut self, ctx: &Context, path: &Path) {
        match self.write_drawing(ctx, path) {
            Ok(()) => self.continue_after_save(ctx),
            Err(e) => self.cant_save(Ask::SaveAs, path, &e),
        }
    }

    /// Says why a file wasn't saved, and what can be done.
    pub fn cant_save(&mut self, ask: Ask, path: &Path, e: &std::io::Error) {
        let under = self.dialog.take().map(Box::new);
        let (reason, blocked) = (reason(path, e), is_blocked(path, e));
        self.dialog = Some(Dialog::CantSave { ask, path: path.into(), reason, blocked, under });
    }

    fn write_drawing(&mut self, ctx: &Context, path: &Path) -> std::io::Result<()> {
        write_file(path, self.ed.scene.to_file().as_bytes())?;
        self.ed.mark_saved();
        // another tab that had this file keeps its drawing, without the file
        for i in (0..self.tabs.len()).filter(|i| *i != self.front) {
            if self.tab_path(i).is_some_and(|p| same_file(p, path)) {
                let number = self.free_number();
                let t = &mut self.tabs[i];
                (t.path, t.number) = (None, number);
                t.ed.mark_unsaved();
            }
        }
        self.path = Some(path.into());
        self.home.open = false;
        self.remember(path);
        self.drop_recovery_file();
        self.say(ctx, fill("toast.fileSavedToFilename", "Saved {filename}", &[("filename", &file_name(path))]));
        Ok(())
    }

    pub fn save(&mut self, ctx: &Context) {
        self.settle();
        match self.path.clone() {
            Some(p) => self.save_to(ctx, &p),
            None => self.ask = Some(Ask::SaveAs),
        }
    }

    fn continue_after_save(&mut self, ctx: &Context) {
        if let Some(next) = self.after_save.take() {
            self.proceed(ctx, next);
        }
    }

    /// Closes the drawing or the app, asking first about changes.
    pub fn leave(&mut self, ctx: &Context, next: Next) {
        self.stop_presenting();
        self.settle();
        if let Some(u) = &mut self.updates {
            u.restart = false;
        }
        match next {
            Next::Quit => {
                self.tabs.iter_mut().for_each(|t| t.given_up = false);
                self.quit(ctx);
            }
            Next::Close if self.ed.is_dirty() => self.dialog = Some(Dialog::Unsaved(next)),
            Next::Close => self.proceed(ctx, next),
        }
    }

    /// Closes the app to install the update that's ready. Asks about unsaved changes as always.
    pub fn restart_updated(&mut self, ctx: &Context) {
        self.leave(ctx, Next::Quit);
        if let Some(u) = &mut self.updates {
            u.restart = true;
        }
    }

    /// Quits once every drawing is saved or given up.
    fn quit(&mut self, ctx: &Context) {
        // the one in front first
        let all = std::iter::once(self.front).chain(0..self.tabs.len());
        if let Some(i) = all.into_iter().find(|i| self.tab_is_dirty(*i) && !self.tabs[*i].given_up) {
            self.show_tab(i);
            self.dialog = Some(Dialog::Unsaved(Next::Quit));
        } else {
            self.quitting = true;
            ctx.send_viewport_cmd(ViewportCommand::Close);
        }
    }

    pub fn save_then(&mut self, ctx: &Context, next: Next) {
        self.after_save = Some(next);
        self.save(ctx);
    }

    /// Goes on, whether the drawing is saved or not.
    pub fn proceed(&mut self, ctx: &Context, next: Next) {
        match next {
            Next::Quit => {
                self.tabs[self.front].given_up = true;
                self.quit(ctx);
            }
            Next::Close => self.drop_tab(self.front),
        }
    }

    fn remember(&mut self, path: &Path) {
        self.prefs.recent.retain(|p| p != path);
        self.prefs.recent.insert(0, path.into());
        self.prefs.recent.truncate(8);
        self.save_preferences();
    }

    pub fn save_preferences(&self) {
        if let Some(d) = &self.data_dir {
            let _ = private_dir(d);
            let s = serde_json::to_string_pretty(&self.prefs).expect("plain data");
            let _ = write_file(&d.join("settings.json"), s.as_bytes());
        }
    }

    pub fn document_name(&self) -> String {
        self.tab_name(self.front)
    }

    /// Runs a native file dialog and what follows from it.
    fn answer(&mut self, ctx: &Context, frame: &eframe::Frame, ask: Ask) {
        if self.own_files {
            return self.ask_here(ask);
        }
        let (about, endings) = ask.kind();
        #[cfg(windows)]
        if ask.saves()
            && let Ok(path) = crate::savewindow::ask(frame, about, endings[0], &self.name_for(ask))
        {
            return self.answered(ctx, ask, path.into_iter().collect());
        }
        let mut d = rfd::FileDialog::new().set_parent(frame).add_filter(about, endings);
        if ask == Ask::Open {
            d = d.add_filter(plain("app.all_files", "All files"), &["*"]);
        }
        if ask.saves() {
            d = d.set_file_name(self.name_for(ask));
        }
        let run = move || match ask {
            Ask::Image => d.pick_files().unwrap_or_default(),
            _ if ask.saves() => d.save_file().map(|p| with_ending(p, endings[0])).into_iter().collect(),
            _ => d.pick_file().into_iter().collect(),
        };
        if cfg!(windows) {
            // the window goes on by itself behind it
            return self.answered(ctx, ask, run());
        }
        // Linux would take a window that waits for one that hangs, and could end it. A Mac's library
        // for windows does so, once anything happens to this one meanwhile
        let (send, receive) = channel();
        self.wait_for_dialog(ask, Instant::now(), receive);
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = send.send(run());
            ctx.request_repaint();
        });
    }

    /// What a file that's saved is called at first.
    fn name_for(&self, ask: Ask) -> String {
        let name = if ask == Ask::SaveLibrary { "library".into() } else { self.document_name() };
        format!("{name}.{}", ask.kind().1[0])
    }

    /// Has the app show its own file window.
    pub fn ask_here(&mut self, ask: Ask) {
        let beside = self.path.as_ref().and_then(|p| p.parent()).map(Into::into);
        self.files = Some(FileWindow::new(ask, self.name_for(ask), self.last_folder.clone().or(beside)));
    }

    pub fn wait_for_dialog(&mut self, ask: Ask, since: Instant, answer: Receiver<Vec<PathBuf>>) {
        #[cfg(target_os = "linux")]
        crate::files::failure::take();
        self.asking = Some(Asking { ask, since, answer, left: false });
    }

    /// Goes on with what a file dialog was for, once it's closed.
    fn hear_dialog(&mut self, ctx: &Context) {
        let Some(a) = &self.asking else { return };
        let (ask, waited) = (a.ask, a.since.elapsed());
        let paths = match a.answer.try_recv() {
            Err(TryRecvError::Empty) => {
                // something may hang, and nothing else can be done meanwhile
                let nothing = !a.left && self.files.is_none();
                match PATIENCE.checked_sub(waited) {
                    Some(rest) if nothing => ctx.request_repaint_after(rest),
                    None if nothing => self.ask_here(ask),
                    _ => {}
                }
                return;
            }
            Err(TryRecvError::Disconnected) => vec![],
            Ok(paths) => paths,
        };
        // a dialog that failed looks like one that was cancelled. But nobody closes one that fast,
        // or without having gone to it
        #[allow(unused_mut)]
        let mut failed = waited < Duration::from_millis(300) || !a.left;
        #[cfg(target_os = "linux")]
        {
            failed |= crate::files::failure::take();
        }
        self.asking = None;
        self.own_files = paths.is_empty() && failed;
        if !self.own_files {
            self.files = None;
            self.answered(ctx, ask, paths);
        } else if self.files.is_none() {
            self.ask_here(ask);
        }
    }

    pub(crate) fn answered(&mut self, ctx: &Context, ask: Ask, paths: Vec<PathBuf>) {
        if paths.is_empty() && ask == Ask::SaveAs {
            self.after_save = None;
        }
        for p in paths {
            match ask {
                Ask::Open => self.open_path(ctx, &p),
                Ask::OpenLibrary => self.open_library(ctx, &p),
                Ask::SaveLibrary => self.save_library(ctx, &p),
                Ask::SaveAs => self.save_to(ctx, &p),
                Ask::Image => {
                    let at = self.canvas.view_center();
                    self.insert_image_file(ctx, &p, at);
                }
                Ask::ExportPng => {
                    let result = self.export_png();
                    self.finish_export(ctx, ask, &p, result);
                }
                Ask::ExportSvg => {
                    let result = self.export_svg().map(String::into_bytes);
                    self.finish_export(ctx, ask, &p, result);
                }
                Ask::ExportPdf | Ask::ExportPptx => {
                    let result = self.export_pages(ask == Ask::ExportPptx);
                    self.finish_export(ctx, ask, &p, result);
                }
            }
        }
    }

    /// Whether a file dialog is open.
    pub fn is_asking(&self) -> bool {
        self.asking.is_some() || self.files.is_some()
    }

    // ---------------------------------------------------------------- export

    pub fn export_scope(&self) -> (Scene, ExportSettings) {
        match &self.dialog {
            Some(Dialog::Export { settings, selection, .. }) => (self.scope_of(*selection), *settings),
            _ => (self.ed.scene.clone(), ExportSettings::default()),
        }
    }

    /// Only what's selected, or everything.
    pub fn scope_of(&self, selection: bool) -> Scene {
        if selection && !self.ed.selected.is_empty() { self.ed.selection_scene() } else { self.ed.scene.clone() }
    }

    pub fn export_png(&self) -> Result<Vec<u8>, String> {
        let (scene, s) = self.export_scope();
        let png = export::png(&scene.elements, &scene.files, scene.background(), &s)?;
        Ok(if s.drawing { embed::into_png(png, &scene.to_file()) } else { png })
    }

    /// A page or slide for each frame, for PowerPoint or as a PDF.
    pub fn export_pages(&self, powerpoint: bool) -> Result<Vec<u8>, String> {
        let (scene, s) = self.export_scope();
        let cx = raster::Context { dark: s.dark, canvas: scene.background(), files: &scene.files, images: &self.canvas.images };
        let name = self.document_name();
        let pages = export::pages(&scene.elements, &name, &s, &cx)?;
        if powerpoint { pptx::pptx(&pages, s.background, s.pictures, &cx) } else { Ok(pdf::pdf(&pages, &name, s.page_size(), s.background, &cx)) }
    }

    pub fn export_svg(&self) -> Result<String, String> {
        let (scene, s) = self.export_scope();
        svg_of(&scene, &s)
    }

    /// What's selected, or else everything.
    fn copy_scope(&self) -> (Scene, ExportSettings) {
        if self.dialog.is_none() && !self.ed.selected.is_empty() {
            return (self.ed.selection_scene(), ExportSettings::default());
        }
        self.export_scope()
    }

    pub fn copy_svg(&mut self, ctx: &Context) {
        let (scene, s) = self.copy_scope();
        match svg_of(&scene, &s) {
            Ok(svg) => {
                ctx.copy_text(svg);
                self.dialog = None;
                self.say(ctx, t("toast.copyToClipboard", "Copied to the clipboard as SVG"));
            }
            Err(e) => self.say(ctx, lang::visual(&e)),
        }
    }

    pub fn copy_png(&mut self, ctx: &Context) {
        let (scene, s) = self.copy_scope();
        match export::pixmap(&scene.elements, &scene.files, scene.background(), &s) {
            Ok(p) => {
                let size = [p.width() as usize, p.height() as usize];
                ctx.copy_image(egui::ColorImage::from_rgba_premultiplied(size, p.data()));
                self.dialog = None;
                self.say(ctx, t("toast.copyToClipboard", "Copied to the clipboard as an image"));
            }
            Err(e) => self.say(ctx, lang::visual(&e)),
        }
    }

    fn finish_export(&mut self, ctx: &Context, ask: Ask, path: &Path, result: Result<Vec<u8>, String>) {
        match result.map(|b| write_file(path, &b)) {
            Ok(Ok(())) => {
                self.dialog = None;
                self.say(ctx, fill("toast.fileSavedToFilename", "Saved {filename}", &[("filename", &file_name(path))]));
            }
            Ok(Err(e)) => self.cant_save(ask, path, &e),
            Err(e) => self.say(ctx, fill("app.cant_export", "Couldn't export: {reason}", &[("reason", &e)])),
        }
    }

    // ------------------------------------------------------------- clipboard

    pub fn copy(&mut self, ctx: &Context) {
        if !self.ed.selected.is_empty() {
            ctx.copy_text(self.ed.selection_scene().to_clipboard());
        }
    }

    pub fn cut(&mut self, ctx: &Context) {
        self.copy(ctx);
        self.ed.delete_selected();
    }

    pub fn paste_text(&mut self, s: &str) {
        let at = self.canvas.paste_position();
        if let Ok(scene) = Scene::parse(s) {
            self.ed.paste(&scene, at);
        } else if !self.offer_chart(s) {
            self.paste_plain(s, at);
        }
        self.tool = Tool::Select;
    }

    /// Pastes a text as one, whatever is in it.
    pub fn paste_plain(&mut self, s: &str, at: Pt) {
        if !s.trim().is_empty() {
            let mut e = self.ed.new_element(Kind::Text, at);
            let (font, size, lh) = (e.font(), e.size(), e.line_height());
            let s = s.trim_end().replace('\r', "");
            let (w, h) = text::measure(font, size, lh, &s);
            if w > 800.0 {
                e.auto_resize = Some(false);
                e.width = 800.0;
            }
            [e.x, e.y] = [at[0] - w.min(800.0) / 2.0, at[1] - h / 2.0];
            let id = self.ed.add(e);
            self.ed.edit(&id, |e| e.text_align = Some("left".into()));
            self.ed.set_text(&id, &s);
            self.ed.selected = [id].into();
        }
        self.tool = Tool::Select;
    }

    fn paste_image(&mut self, ctx: &Context, img: &egui::ColorImage) {
        let [w, h] = img.resolution();
        let raw: Vec<u8> = img.pixels().iter().flat_map(|p| p.to_srgba_unmultiplied()).collect();
        let mut png = std::io::Cursor::new(vec![]);
        let ok = image::RgbaImage::from_raw(w as u32, h as u32, raw)
            .is_some_and(|i| i.write_to(&mut png, image::ImageFormat::Png).is_ok());
        if ok {
            let at = self.canvas.paste_position();
            self.insert_image(ctx, "image/png", png.get_ref(), at);
        }
    }

    /// Pastes from a menu, where there's no paste event to rely on.
    pub fn paste_from_clipboard(&mut self, ctx: &Context, plain: bool) {
        let Ok(mut c) = arboard::Clipboard::new() else { return };
        if let Ok(s) = c.get_text() {
            if plain { self.paste_plain(&s, self.canvas.paste_position()) } else { self.paste_text(&s) }
        } else if plain {
        } else if let Ok(i) = c.get_image() {
            let img = egui::ColorImage::from_rgba_unmultiplied([i.width, i.height], &i.bytes);
            self.paste_image(ctx, &img);
        }
    }

    pub fn insert_image_file(&mut self, ctx: &Context, path: &Path, at: Pt) {
        let mime = image_type(path).unwrap_or("image/png");
        match std::fs::read(path) {
            Ok(b) => self.insert_image(ctx, mime, &b, at),
            Err(e) => self.say(ctx, cant_open(&file_name(path), &e.to_string())),
        }
    }

    fn insert_image(&mut self, ctx: &Context, mime: &str, bytes: &[u8], at: Pt) {
        let file = FileData::from_bytes(mime, bytes);
        let files = Files::from([(file.id.clone(), Arc::new(file.clone()))]);
        match self.canvas.images.get(&file.id, &files) {
            Some(p) => {
                let size = (p.width() as f64, p.height() as f64);
                let max = self.canvas.view_bounds().width().min(self.canvas.view_bounds().height()) * 0.6;
                self.ed.add_image(file, size, at, max.max(50.0));
                self.tool = Tool::Select;
            }
            None => self.say(ctx, t("app.bad_image", "That image can't be read")),
        }
    }

    fn drop_files(&mut self, ctx: &Context, files: &[egui::DroppedFileHandle]) {
        for f in files {
            let p = f.path();
            let ext = p.extension().unwrap_or_default().to_string_lossy().to_lowercase();
            let has_drawing = || embed::can_have(p) && std::fs::read(p).is_ok_and(|b| embed::drawing(&b).is_some());
            if ext == "excalidraw" || ext == "json" || is_library(p) || has_drawing() {
                self.open_path(ctx, p);
                continue;
            }
            if !self.view {
                let at = self.canvas.paste_position();
                self.insert_image_file(ctx, p, at);
            }
        }
    }

    // -------------------------------------------------------------- recovery

    /// What instances that crashed left, oldest first, if it's to be restored.
    fn left_behind(&self, restore: bool) -> Vec<(Scene, Recovery)> {
        let mut found = vec![];
        let dir = self.data_dir.as_ref().map(|d| d.join("recovery"));
        for entry in dir.and_then(|d| std::fs::read_dir(d).ok()).into_iter().flatten().flatten() {
            let lock_path = entry.path();
            if lock_path.extension().is_none_or(|e| e != "lock") {
                continue;
            }
            // a lock that can be taken belongs to an instance that's gone
            let Ok(lock) = File::options().write(true).open(&lock_path) else { continue };
            if lock.try_lock().is_err() {
                continue;
            }
            let file = lock_path.with_extension("excalidraw");
            if restore && let Ok(t) = std::fs::read_to_string(&file) {
                if let Some(s) = Scene::parse(&t).ok().filter(|s| !s.elements.is_empty()) {
                    let when = file.metadata().and_then(|m| m.modified()).ok();
                    found.push((when, s, Recovery::new(file, lock_path, lock)));
                }
            } else if !file.exists() {
                drop(lock);
                let _ = std::fs::remove_file(&lock_path);
            }
        }
        found.sort_by_key(|f| f.0);
        found.into_iter().map(|(_, s, r)| (s, r)).collect()
    }

    /// Every drawing has a recovery file of its own.
    fn new_recovery(&self) -> Option<Recovery> {
        let dir = self.data_dir.as_ref()?.join("recovery");
        private_dir(self.data_dir.as_ref()?).and_then(|()| private_dir(&dir)).ok()?;
        let lock_path = dir.join(format!("{}.lock", new_id()));
        let lock = File::create(&lock_path).ok()?;
        lock.try_lock().ok()?;
        Some(Recovery::new(lock_path.with_extension("excalidraw"), lock_path, lock))
    }

    fn write_recovery(&mut self, now: f64) {
        let Some(r) = &mut self.recovery else { return };
        if now - r.at < 3.0 || same_elements(&r.written, &self.ed.scene.elements) || !self.ed.is_dirty() {
            return;
        }
        r.at = if now.is_finite() { now } else { r.at };
        r.written = self.ed.scene.elements.clone();
        if let Err(e) = write_file(&r.file, self.ed.scene.to_file().as_bytes()) {
            eprintln!("couldn't write the recovery file: {e}");
        }
    }

    fn drop_recovery_file(&mut self) {
        if let Some(r) = &mut self.recovery {
            let _ = std::fs::remove_file(&r.file);
            r.written.clear();
        }
    }

    // ------------------------------------------------------------- shortcuts

    pub fn set_tool(&mut self, tool: Tool) {
        self.canvas.finish(&mut self.ed);
        if tool == Tool::Image {
            self.ask = Some(Ask::Image);
            self.tool = Tool::Select;
            return;
        }
        if tool == Tool::Diagram {
            self.ed.commit();
            self.describe.open();
            self.dialog = Some(Dialog::Describe);
            self.tool = Tool::Select;
            return;
        }
        // picking the hand or the eraser again goes back
        let toggles = matches!(tool, Tool::Hand | Tool::Eraser);
        if toggles && self.tool == tool {
            return self.back();
        }
        if tool != Tool::Select {
            self.ed.selected.clear();
            self.ed.open_group = None;
        }
        if toggles {
            self.previous = self.tool;
        }
        self.tool = tool;
    }

    /// From the hand or the eraser to the tool before it.
    fn back(&mut self) {
        self.tool = std::mem::replace(&mut self.previous, Tool::Select);
    }

    /// The bucket's colour.
    pub fn paint(&self) -> String {
        let c = &self.ed.style.background;
        if color::is_transparent(c) { color::BACKGROUND_PICKS[2].into() } else { c.clone() }
    }

    /// Goes on to the next arrow type, for arrows still to be drawn.
    fn cycle_arrows(&mut self) {
        // the last one may still be selected
        self.set_tool(Tool::Arrow);
        self.ed.style.arrow = match self.ed.style.arrow {
            ArrowType::Sharp => ArrowType::Round,
            ArrowType::Round => ArrowType::Elbow,
            ArrowType::Elbow => ArrowType::Sharp,
        };
    }

    fn cycle_paint(&mut self) {
        let picks = &color::BACKGROUND_PICKS[1..];
        let now = self.paint();
        let next = picks.iter().position(|c| *c == now).map_or(0, |i| (i + 1) % picks.len());
        self.ed.style.background = picks[next].into();
    }

    /// Opens an embed's web page in the browser, or asks which one it is.
    pub fn open_embed(&mut self, e: &Element) {
        match e.link.clone().filter(|l| is_web(l)) {
            Some(l) => self.open_page(&l),
            None => self.ask_address(e),
        }
    }

    /// Opens a web page in the browser.
    pub fn open_page(&mut self, address: &str) {
        self.opened = Some(address.into());
        if self.file_dialogs
            && let Err(e) = open::that_detached(address)
        {
            self.toast = Some((cant_open(address, &e.to_string()), self.canvas.time + 4.0));
        }
    }

    pub fn look_for_models(&mut self, ctx: &Context) {
        self.describe.models = None;
        self.describe.looking = None;
        match self.prefs.ai.access() {
            Ok(a) => self.describe.looking = Some(ai::aside(ctx, move || ai::models(&a))),
            Err(e) => self.describe.models = Some(Err(e)),
        }
    }

    pub fn open_preferences(&mut self, ctx: &Context, page: Page) {
        self.canvas.finish(&mut self.ed);
        self.ed.commit();
        self.recording = Recording::default();
        self.keys_search.clear();
        self.dialog = Some(Dialog::Preferences(page));
        if let Some(c) = &mut self.connections {
            c.note = None;
            c.look(ctx);
        }
    }

    pub fn ask_address(&mut self, e: &Element) {
        let text = e.link.clone().unwrap_or_default();
        self.dialog = Some(Dialog::Address { id: e.id.clone(), text, problem: false });
    }

    pub fn toggle_dark(&mut self) {
        self.prefs.dark = !self.prefs.dark;
        self.save_preferences();
    }

    pub fn toggle_grid(&mut self) {
        self.prefs.grid = !self.prefs.grid;
        self.prefs.snap = false;
        self.save_preferences();
    }

    /// It's one or the other.
    pub fn toggle_snap(&mut self) {
        self.prefs.snap = !self.prefs.snap;
        self.prefs.grid = false;
        self.save_preferences();
    }

    /// Turns one of the preferences around.
    pub fn switch(&mut self, which: impl Fn(&mut Preferences) -> &mut bool) {
        let on = which(&mut self.prefs);
        *on = !*on;
        self.save_preferences();
    }

    /// Whether something that's only on or off is on.
    pub fn is_on(&self, a: Action) -> bool {
        match a {
            Action::Grid => self.prefs.grid,
            Action::Snap => self.prefs.snap,
            Action::Binding => !self.prefs.no_binding,
            Action::Midpoints => !self.prefs.no_midpoints,
            Action::Zen => self.prefs.zen,
            Action::View => self.view,
            Action::Minimap => self.prefs.minimap,
            Action::Numbers => self.numbers.open,
            _ => false,
        }
    }

    pub fn open_export(&mut self) {
        self.canvas.finish(&mut self.ed);
        self.ed.commit();
        let settings = ExportSettings { dark: self.prefs.dark, pictures: self.prefs.slide_pictures, ..Default::default() };
        let selection = !self.ed.selected.is_empty();
        self.dialog = Some(Dialog::Export { format: Format::Png, settings, selection, page: 0, preview: None });
    }

    pub fn copy_style(&mut self) {
        if let Some(e) = self.ed.selection().first() {
            let label = e.bound_text_id().and_then(|t| self.ed.get(t)).cloned();
            self.style_source = Some((e.clone(), label));
        }
    }

    pub fn paste_style(&mut self) {
        if let Some((e, label)) = self.style_source.clone() {
            self.ed.paste_style(&e, label.as_deref());
        }
    }

    pub fn fit(&mut self, selection: bool) {
        let bounds = if selection && !self.ed.selected.is_empty() {
            self.ed.bounds_of(&self.ed.selected)
        } else {
            let all = self.ed.elements().iter().fold(Bounds::EMPTY, |b, e| b.union(shape::scene_bounds(e)));
            (!all.is_empty()).then_some(all)
        };
        if let Some(b) = bounds {
            self.canvas.fit(b);
        }
    }

    fn shortcut(&mut self, ctx: &Context, key: Key, physical: Option<Key>, m: Modifiers) {
        let way = Way::of(key);
        if self.canvas.flow.is_some() && way.is_none() {
            if key == Key::Escape {
                self.canvas.cancel(&mut self.ed);
                return;
            }
            self.end_flowchart();
        }
        if key == Key::Escape && self.stop_picking() {
            return;
        }
        if let Some(a) = self.prefs.keys.find(key, physical, m) {
            return self.act(ctx, a);
        }
        if self.view {
            if key == Key::Escape {
                self.tool = Tool::Select;
            }
            return;
        }
        // these are always the same
        let shift = m.shift;
        if let Some(way) = way.filter(|_| !shift && self.canvas.flow.is_some() == self.canvas.busy()) {
            if m.command && !m.alt {
                return self.grow_flowchart(way);
            }
            if m.alt && !m.command && self.walk_flowchart(way) {
                return;
            }
        }
        if self.switcher.is_some() && matches!(key, Key::Escape | Key::Enter) && !m.command && !m.alt {
            self.switcher = None;
            return;
        }
        if matches!(key, Key::Escape | Key::Enter) && !m.command && !m.alt && !self.canvas.busy() {
            if self.cropping().is_some() {
                self.canvas.cropping = None;
                return;
            }
            if key == Key::Enter && self.single_image().is_some() {
                return self.start_cropping();
            }
        }
        if key == Key::Tab && !m.command && !m.alt && !self.canvas.busy() && self.tool == Tool::Select {
            // it's not for going from button to button then
            if self.switch_shape(shift) {
                ctx.memory_mut(|m| m.move_focus(egui::FocusDirection::None));
            }
            return;
        }
        if m.command || m.alt && shift {
            return;
        }
        let step = if self.prefs.grid { crate::canvas::GRID } else if shift { 5.0 } else { 1.0 };
        match key {
            Key::Delete | Key::Backspace => {
                if !self.delete_points() {
                    self.ed.delete_selected();
                    self.tool = Tool::Select;
                }
            }
            Key::ArrowLeft => self.ed.nudge([-step, 0.0]),
            Key::ArrowRight => self.ed.nudge([step, 0.0]),
            Key::ArrowUp => self.ed.nudge([0.0, -step]),
            Key::ArrowDown => self.ed.nudge([0.0, step]),
            Key::Escape => {
                if matches!(self.canvas.gesture, Gesture::Points { .. }) {
                    self.finish_points();
                } else if self.line_editing().is_some() && !self.canvas.busy() {
                    self.canvas.line = None;
                } else if (self.side_is_loose() || self.shown_side() == Some(Side::Find)) && !self.canvas.busy() && !egui::Popup::is_any_open(ctx) {
                    self.open_side(None);
                } else if matches!(self.tool, Tool::Hand | Tool::Eraser) {
                    self.canvas.cancel(&mut self.ed);
                    self.back();
                } else if !self.canvas.cancel(&mut self.ed) && !self.ed.leave_group() {
                    self.ed.selected.clear();
                    self.tool = Tool::Select;
                }
            }
            Key::Enter => {
                if matches!(self.canvas.gesture, Gesture::Points { .. }) {
                    self.finish_points();
                } else if self.ed.selected.len() == 1 {
                    let id = self.ed.selected.iter().next().expect("one").clone();
                    match self.ed.get(&id).cloned() {
                        Some(e) if e.is_embed() => self.ask_address(&e),
                        Some(e) if e.kind == Kind::Line => {
                            if self.line_editing().is_some() {
                                self.canvas.line = None;
                            } else {
                                self.edit_line(&id);
                            }
                        }
                        _ => self.canvas.retype(&mut self.ed, &id),
                    }
                }
            }
            _ => {}
        }
    }

    /// Does what a shortcut is for.
    pub fn act(&mut self, ctx: &Context, action: Action) {
        if self.view && !action.works_in_view_mode() {
            return;
        }
        self.keep_link();
        self.stop_picking();
        let placing = matches!(self.canvas.gesture, Gesture::Points { .. });
        match action {
            // the line comes first
            Action::Tool(_) | Action::KeepTool if placing => {}
            // the same tool again
            Action::Tool(Tool::Arrow) if self.tool == Tool::Arrow && !self.canvas.busy() => self.cycle_arrows(),
            Action::Tool(Tool::Fill) if self.tool == Tool::Fill => self.cycle_paint(),
            Action::Tool(t) => self.set_tool(t),
            Action::KeepTool => self.keep_tool = !self.keep_tool,
            Action::ZoomIn => self.canvas.zoom_step(1),
            Action::ZoomOut => self.canvas.zoom_step(-1),
            Action::ResetZoom => self.canvas.zoom_to(1.0),
            Action::Fit => self.fit(false),
            Action::FitSelection => self.fit(true),
            Action::Grid => self.toggle_grid(),
            Action::Snap => self.toggle_snap(),
            Action::Binding => self.switch(|p| &mut p.no_binding),
            Action::Midpoints => self.switch(|p| &mut p.no_midpoints),
            Action::Zen => self.switch(|p| &mut p.zen),
            Action::View => self.toggle_view(),
            Action::Minimap => self.switch(|p| &mut p.minimap),
            Action::CopyPng => self.copy_png(ctx),
            Action::CopySvg => self.copy_svg(ctx),
            Action::Dark => self.toggle_dark(),
            Action::Preferences => self.open_preferences(ctx, Page::Appearance),
            Action::Shortcuts => self.open_preferences(ctx, Page::Shortcuts),
            Action::New => self.new_tab(),
            Action::Open => self.ask = Some(Ask::Open),
            Action::Save => self.save(ctx),
            Action::SaveAs => self.ask = Some(Ask::SaveAs),
            Action::Close => self.close_tab(ctx, self.front),
            Action::NextTab => self.next_tab(false),
            Action::PreviousTab => self.next_tab(true),
            Action::Export => self.open_export(),
            Action::Present => self.present(),
            Action::Slides | Action::Library | Action::Find if self.prefs.zen => {}
            Action::Find => self.open_find(),
            Action::InsertChart => self.open_charts(),
            Action::Numbers => self.numbers.open = !self.numbers.open,
            Action::Palette => self.open_commands(),
            Action::Page(x, y) => {
                let size = self.canvas.rect.size() / self.canvas.zoom as f32;
                self.canvas.move_by([x as f64 * size.x as f64, y as f64 * size.y as f64]);
            }
            Action::Colors(stroke) => self.open_style(ctx, if stroke { "stroke" } else { "background" }),
            Action::Fonts => self.open_style(ctx, "font"),
            Action::PastePlain => self.paste_from_clipboard(ctx, true),
            Action::SmallerText => self.scale_text(1.0 / 1.1),
            Action::BiggerText => self.scale_text(1.1),
            Action::Wrap => self.ed.toggle_wrap(),
            Action::AutoSize => {
                let writing = self.canvas.editing.as_ref().map(|t| t.id.clone());
                self.ed.toggle_auto_size(writing.as_deref());
            }
            Action::Distribute(across) => self.ed.distribute(across),
            Action::Pick(stroke) => self.start_picking(stroke),
            Action::Slides => self.toggle_slides(),
            Action::Library => self.toggle_library(),
            Action::Undo => self.undo(),
            Action::Redo => self.redo(),
            Action::SelectAll => {
                self.set_tool(Tool::Select);
                self.ed.select_all();
            }
            Action::ClearCanvas => {
                self.canvas.finish(&mut self.ed);
                self.ed.commit();
                self.dialog = Some(Dialog::ClearCanvas);
            }
            Action::CopyStyle => self.copy_style(),
            Action::PasteStyle => self.paste_style(),
            Action::Duplicate => self.ed.duplicate([10.0, 10.0]),
            Action::Group => self.ed.group_selected(),
            Action::Ungroup => self.ed.ungroup(),
            Action::Link => self.write_link(),
            Action::EditLine => self.toggle_line_editing(),
            Action::Order(o) => self.ed.reorder(o),
            Action::Align(a) => self.ed.align(a),
            Action::FlipX => self.ed.flip(true),
            Action::FlipY => self.ed.flip(false),
            Action::Lock => {
                let ids = self.ed.selected.clone();
                self.ed.set_locked(&ids, true);
            }
        }
    }

    /// Opens colours or fonts, if they're there to choose from.
    fn open_style(&mut self, ctx: &Context, what: &'static str) {
        if self.properties_shown && !self.canvas.busy() {
            ctx.data_mut(|d| d.insert_temp(egui::Id::unique("open style"), what));
        }
    }

    pub fn undo(&mut self) {
        if !self.canvas.cancel(&mut self.ed) {
            self.ed.undo();
        }
    }

    pub fn redo(&mut self) {
        if !self.canvas.busy() {
            self.ed.redo();
        }
    }

    /// Goes back to selecting after something was drawn.
    /// Completes a line placed point by point. It's selected even if the tool is kept.
    pub fn finish_points(&mut self) {
        self.canvas.finish(&mut self.ed);
        let line = self.ed.selected.clone();
        self.tool_done();
        self.ed.selected = line;
    }

    pub fn tool_done(&mut self) {
        let stays = matches!(
            self.tool,
            Tool::Draw | Tool::Eraser | Tool::Hand | Tool::Sketch | Tool::Laser | Tool::Fill | Tool::Lasso
        );
        if self.tool != Tool::Select && (self.keep_tool || stays) {
            self.ed.selected.clear();
        } else {
            self.tool = Tool::Select;
        }
    }

    fn keyboard(&mut self, ctx: &Context) {
        let events = ctx.input(|i| i.events.clone());
        let typing = ctx.egui_wants_keyboard_input() || self.canvas.editing.is_some() || self.slides.busy() || self.library.busy() || self.writes_link();
        if typing && self.recording.action.is_none() {
            // it's for links, and in a text it'd delete the rest of the line
            let k = |e: &egui::Event| matches!(e, egui::Event::Key { key: Key::K, modifiers: m, .. } if m.command);
            ctx.input_mut(|i| i.events.retain(|e| !k(e)));
        }
        for e in events {
            if let egui::Event::Key { key, physical_key, pressed: true, modifiers: m, .. } = &e
                && typing
                && let Some(a) = self.prefs.keys.find(*key, *physical_key, *m)
                && a.works_while_typing()
                && self.prefs.keys.get(a).is_some_and(Combo::is_free_while_typing)
            {
                self.act(ctx, a);
                continue;
            }
            if let egui::Event::Key { key, physical_key, pressed: true, modifiers: m, .. } = &e
                && self.canvas.editing.is_some()
                && self.dialog.is_none()
                && let Some(a) = self.prefs.keys.find(*key, *physical_key, *m).filter(|a| a.changes_text())
                && (m.command || m.alt)
            {
                self.act(ctx, a);
                continue;
            }
            if typing {
                continue;
            }
            if self.home.open {
                if let egui::Event::Key { key, physical_key, pressed: true, modifiers: m, .. } = e
                    && let Some(a) = self.prefs.keys.find(key, physical_key, m).filter(|a| a.works_without_drawing())
                {
                    self.act(ctx, a);
                }
                continue;
            }
            match e {
                egui::Event::Copy => self.copy(ctx),
                egui::Event::Cut | egui::Event::Paste(_) | egui::Event::PasteImage(_) if self.view => {}
                egui::Event::Cut => self.cut(ctx),
                egui::Event::Paste(s) => {
                    let m = ctx.input(|i| i.modifiers);
                    if m.shift && self.prefs.keys.find(Key::V, None, m) == Some(Action::PastePlain) {
                        self.paste_plain(&s, self.canvas.paste_position());
                        self.tool = Tool::Select;
                    } else {
                        self.paste_text(&s);
                    }
                }
                egui::Event::PasteImage(i) => self.paste_image(ctx, &i),
                // it only closes the menu or the colours then
                egui::Event::Key { key: Key::Escape, .. } if egui::Popup::is_any_open(ctx) => {}
                egui::Event::Key { key, physical_key, pressed: true, modifiers, .. } => {
                    self.shortcut(ctx, key, physical_key, modifiers)
                }
                _ => {}
            }
        }
    }

    fn show_stylus_hover(&self, ctx: &Context) {
        if self.home.open
            || self.dialog.is_some()
            || self.files.is_some()
            || self.presented().is_some()
        {
            return;
        }
        let Some(link) = self.stylusbridge.as_ref() else {
            return;
        };
        let Some((pos, tool)) = link.hover_indicator() else {
            return;
        };
        let (style, _) = link.hover_config();
        let accent = if tool == 2 {
            egui::Color32::from_rgb(0xff, 0x6b, 0x4a)
        } else {
            crate::ui::accent(self.prefs.dark)
        };
        let halo = if self.prefs.dark {
            egui::Color32::from_black_alpha(190)
        } else {
            egui::Color32::from_white_alpha(210)
        };
        let layer = egui::LayerId::new(egui::Order::Foreground, egui::Id::unique("stylus hover indicator"));
        let painter = ctx.layer_painter(layer);
        match style {
            1 => {
                painter.circle_stroke(pos, 10.0, egui::Stroke::new(3.5, halo));
                painter.circle_stroke(pos, 10.0, egui::Stroke::new(1.5, accent));
            }
            2 => {
                painter.circle_filled(pos, 7.5, halo);
                painter.circle_filled(pos, 5.5, accent);
            }
            3 => {
                let cross = |stroke: egui::Stroke| {
                    painter.line_segment([egui::pos2(pos.x - 13.0, pos.y), egui::pos2(pos.x + 13.0, pos.y)], stroke);
                    painter.line_segment([egui::pos2(pos.x, pos.y - 13.0), egui::pos2(pos.x, pos.y + 13.0)], stroke);
                };
                cross(egui::Stroke::new(4.5, halo));
                cross(egui::Stroke::new(1.5, accent));
                painter.circle_filled(pos, 4.5, halo);
                painter.circle_filled(pos, 3.0, accent);
            }
            _ => {
                painter.circle_stroke(pos, 10.0, egui::Stroke::new(3.5, halo));
                painter.circle_stroke(pos, 10.0, egui::Stroke::new(1.5, accent));
                painter.circle_filled(pos, 2.0, accent);
            }
        }
    }

    pub fn set_arrows(&mut self, t: ArrowType) {
        self.ed.style.arrow = t;
        self.ed.restyle(|e| {
            if e.kind == Kind::Arrow {
                set_arrow_type(e, t);
            }
        });
        // the new form has to start and stop at the shapes again
        for id in self.ed.selected.clone() {
            self.ed.update_arrow(&id);
        }
    }
}

/// Files can come from anywhere: only ever open web pages.
pub fn is_web(link: &str) -> bool {
    link.starts_with("https://") || link.starts_with("http://")
}

/// The computer that a web address leads to, without the port. A name with other signs than
/// these isn't one.
pub fn web_host(link: &str) -> Option<&str> {
    let host = link.split_once("://")?.1.split(['/', '?', '#']).next()?.rsplit('@').next()?;
    let name = if host.starts_with('[') { host.split_inclusive(']').next()? } else { host.split(':').next()? };
    let fits = |c: char| c.is_alphanumeric() || "-._[:]%".contains(c) || !c.is_ascii() && !c.is_whitespace() && !c.is_control();
    Some(name).filter(|n| !n.is_empty() && n.chars().all(fits))
}

/// A web address as typed, completed. Anything else gives nothing.
pub fn web_address(s: &str) -> Option<String> {
    let s = s.trim();
    let full = match s.split_once("://") {
        Some((way, rest)) => format!("{}://{rest}", way.to_ascii_lowercase()),
        None => format!("https://{s}"),
    };
    let name = web_host(&full)?;
    let known = name == "localhost" || (name.contains('.') && !name.starts_with('.') && !name.ends_with('.'));
    (is_web(&full) && known && !full.contains(char::is_whitespace)).then_some(full)
}

pub fn file_name(p: &Path) -> String {
    p.file_name().unwrap_or_default().to_string_lossy().into_owned()
}

/// Adds a file's ending if the dialog didn't, as on Linux. Not if that's another file,
/// which the user wasn't asked about.
fn with_ending(path: PathBuf, ending: &str) -> PathBuf {
    if cfg!(windows) || path.extension().is_some() {
        return path;
    }
    let full = path.with_extension(ending);
    if full.exists() { path } else { full }
}

impl eframe::App for App {
    /// While a file dialog is open, it has the user's attention.
    fn raw_input_hook(&mut self, ctx: &Context, input: &mut egui::RawInput) {
        let moves = std::mem::take(&mut self.window_moves);
        let canvas_rect = if self.home.open
            || self.dialog.is_some()
            || self.files.is_some()
            || self.presented().is_some()
        {
            None
        } else {
            Some(self.canvas.rect)
        };
        if let Some(link) = &mut self.stylusbridge {
            link.handle_input(canvas_rect, ctx, &mut self.tool, input);
        }
        #[cfg(target_os = "linux")]
        crate::alt::hear_press(ctx, input);
        #[cfg(target_os = "linux")]
        if self.own_title_bar {
            crate::window::take_edges(ctx, input);
            if moves {
                crate::window::let_go(ctx, input);
            }
        }
        #[cfg(not(target_os = "linux"))]
        let _ = (ctx, moves);
        if let Some(a) = &mut self.asking {
            a.left |= input.events.contains(&egui::Event::WindowFocused(false));
        }
        if self.asking.is_some() && self.files.is_none() {
            input.events.retain(|e| matches!(e, egui::Event::WindowFocused(_) | egui::Event::PointerGone));
            input.dropped_files.clear();
        }
    }

    /// Runs even while the window is minimised.
    fn logic(&mut self, ctx: &Context, _: &mut eframe::Frame) {
        let focused = ctx.input(|i| i.viewport().focused == Some(true));
        if focused && !self.focused
            && let Some(l) = &self.link
        {
            l.prefer();
        }
        let news = self.connections.as_mut().and_then(|c| {
            // back from confirming it in another app
            if focused && !self.focused && matches!(self.dialog, Some(Dialog::Preferences(Page::Ai))) {
                c.look(ctx);
            }
            c.update(ctx)
        });
        if let Some(m) = news {
            self.say(ctx, m);
        }
        self.focused = focused;
        self.open_for_later_starts(ctx);
        self.hear_dialog(ctx);
        self.serve_agents(ctx);
        self.hear_ai();
        self.hear_libraries(ctx);
        self.hear_library_files(ctx);
        if let Some(u) = &mut self.updates {
            u.update(ctx, !self.prefs.no_update_check);
        }
        // here, as it's all that runs while the window is covered or minimised, which would close then
        if ctx.input(|i| i.viewport().close_requested()) && !self.quitting {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            if self.files.take().is_some() {
                self.asking = None;
                self.after_save = None;
            }
            if self.asking.is_none() {
                self.leave(ctx, Next::Quit);
                if self.dialog.is_some() {
                    // it asks something
                    ctx.send_viewport_cmd(ViewportCommand::Minimized(false));
                    ctx.send_viewport_cmd(ViewportCommand::Focus);
                }
            }
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        crate::ui::apply_theme(&ctx, self.prefs.dark);

        if self.presented().is_none() && self.dialog.is_none() && self.files.is_none() {
            self.keyboard(&ctx);
            if !ctx.input(|i| i.modifiers.command) {
                self.end_flowchart();
            }
            let dropped = ctx.input(|i| i.raw.dropped_files.clone());
            if !dropped.is_empty() {
                self.drop_files(&ctx, &dropped);
            }
        }
        self.follow_fonts(&ctx);
        let presenting = self.presented().is_some() && self.show_presentation(ui);
        if self.home.open {
            self.show_home(ui);
            self.show_panels(&ctx);
        } else if !presenting {
            self.home = Home::default();
            self.show_canvas(ui);
            self.show_panels(&ctx);
        }
        self.show_files(&ctx);
        self.show_stylus_hover(&ctx);
        if self.home.open && !self.ed.elements().is_empty() {
            // a picture that was dropped, or a diagram
            self.home.open = false;
            ctx.request_repaint();
        }
        if let Some(full) = self.full_screen_change() {
            ctx.send_viewport_cmd(ViewportCommand::Fullscreen(full));
            crate::window::stay_awake(full);
            ctx.request_repaint();
        }
        #[cfg(target_os = "linux")]
        if self.own_title_bar && !presenting {
            crate::window::show_edges(&ctx);
        }
        #[cfg(target_os = "linux")]
        crate::alt::claim(self.focused && ctx.pointer_hover_pos().is_some_and(|p| p.y > crate::ui::TOP));

        // whatever changed since the last quiet moment is one step to undo
        let pressed = ctx.input(|i| i.pointer.any_down());
        if !pressed && !self.canvas.busy() {
            self.ed.commit();
        }
        let now = ctx.input(|i| i.time);
        self.write_recovery(now);
        if self.ed.is_dirty() && self.recovery.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_secs(3));
        }
        let title = match self.home.open {
            true => "Excalidraw RS".into(),
            false => format!("{}{} - Excalidraw RS", if self.ed.is_dirty() { "*" } else { "" }, self.document_name()),
        };
        if title != self.title {
            ctx.send_viewport_cmd(ViewportCommand::Title(title.clone()));
            self.title = title;
        }
        if let Some(ask) = self.ask.take().filter(|_| self.file_dialogs) {
            self.answer(&ctx, frame, ask);
        }
    }

    fn on_exit(&mut self, #[cfg(target_os = "linux")] _: Option<&eframe::glow::Context>) {
        self.link = None;
        // whoever starts it from here on, as an update does, gets a window of their own
        self.later_starts = None;
        let update = self.updates.take().filter(|u| u.restart);
        if update.is_some() {
            // the one in front last, so that it's there again
            let others = (0..self.tabs.len()).filter(|i| *i != self.front).chain([self.front]);
            self.prefs.reopen = others.filter_map(|i| self.tab_path(i).map(Into::into)).collect();
        }
        self.save_preferences();
        for r in self.tabs.iter_mut().filter_map(|t| t.recovery.take()).chain(self.recovery.take()) {
            r.end();
        }
        if let Some(Err(e)) = update.map(|u| u.finish()) {
            let en = "The update couldn't be installed: {reason}";
            let text = fill_plain("app.cant_update", en, &[("reason", &e.to_string())]);
            rfd::MessageDialog::new().set_level(rfd::MessageLevel::Error).set_title("Excalidraw RS").set_description(text).show();
        }
    }
}

/// Keeps the raster module's context in one place.
pub fn context<'a>(ed: &'a Editor, images: &'a raster::Images, dark: bool) -> raster::Context<'a> {
    raster::Context { dark, canvas: ed.scene.background(), files: &ed.scene.files, images }
}
