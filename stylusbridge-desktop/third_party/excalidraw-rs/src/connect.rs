//! Tells AI apps about this program, so that they start it with `--mcp`.

use crate::lang::{self, fill, fill_plain, plain};
use base64::Engine;
use egui::Context;
use serde_json::{Value, json};
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::SystemTime;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Client {
    Code,
    Chats,
    Cursor,
    VsCode,
}

impl Client {
    pub const ALL: [Client; 4] = [Client::Code, Client::Chats, Client::Cursor, Client::VsCode];

    pub fn name(self) -> &'static str {
        match self {
            Client::Code => "Claude Code",
            Client::Chats => plain("app.chats", "Claude chats"),
            Client::Cursor => "Cursor",
            Client::VsCode => "VS Code",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Status {
    /// It isn't on this computer.
    Missing,
    #[default]
    Ready,
    Connected,
    /// It starts this program from a place where it was before.
    Moved,
}

/// The folders where apps keep things.
#[derive(Clone, Debug)]
pub struct Places {
    pub home: PathBuf,
    pub roaming: PathBuf,
    pub local: PathBuf,
    /// Claude Code's settings.
    pub claude: PathBuf,
    /// Whether to look at what's installed, and not only in these folders.
    pub real: bool,
}

/// What Claude Code's program can be called.
#[cfg(windows)]
const CLAUDE: [&str; 2] = ["claude.exe", "claude.cmd"];
#[cfg(not(windows))]
const CLAUDE: [&str; 1] = ["claude"];

impl Places {
    pub fn usual() -> Option<Self> {
        let var = |k: &str| std::env::var_os(k).filter(|v| !v.is_empty()).map(PathBuf::from);
        let home = std::env::home_dir()?;
        let claude = var("CLAUDE_CONFIG_DIR").unwrap_or_else(|| home.clone()).join(".claude.json");
        let local = if cfg!(windows) { var("LOCALAPPDATA")? } else { home.join(".local").join("share") };
        Some(Places { roaming: crate::app::config_dir()?, local, home, claude, real: true })
    }

    /// All in one folder, for tests.
    pub fn within(dir: &Path) -> Self {
        Places {
            home: dir.into(),
            roaming: dir.join("Roaming"),
            local: dir.join("Local"),
            claude: dir.join(".claude.json"),
            real: false,
        }
    }

    /// Claude Code's program: the installed one, or the one that comes with the desktop app.
    fn claude_code(&self) -> Option<PathBuf> {
        let mut own = vec![];
        if self.real
            && let Some(path) = std::env::var_os("PATH")
        {
            own.extend(std::env::split_paths(&path).flat_map(|d| CLAUDE.map(|c| d.join(c))));
        }
        if self.real && cfg!(target_os = "macos") {
            // what's started from the Dock doesn't get the terminal's
            own.extend(["/opt/homebrew/bin", "/usr/local/bin"].map(|d| Path::new(d).join(CLAUDE[0])));
        }
        own.push(self.home.join(".local").join("bin").join(CLAUDE[0]));
        if let Some(p) = own.into_iter().find(|p| p.is_absolute() && p.is_file()) {
            return Some(p);
        }
        let mut dirs = vec![self.roaming.join("Claude")];
        dirs.extend(children(&self.local.join("Claude-Data")));
        let packages = children(&self.local.join("Packages")).into_iter();
        let claudes = packages.filter(|p| p.file_name().is_some_and(|n| n.to_string_lossy().starts_with("Claude_")));
        dirs.extend(claudes.map(|p| p.join("LocalCache").join("Roaming").join("Claude")));
        // a folder for each version, with the program in it or one further down
        let versions: Vec<PathBuf> = dirs.iter().flat_map(|d| children(&d.join("claude-code"))).collect();
        let deeper = versions.iter().flat_map(|v| children(v)).collect::<Vec<_>>();
        // on a Mac it's in an app
        let inside = |d: &PathBuf| [d.join(CLAUDE[0]), d.join("Contents").join("MacOS").join(CLAUDE[0])];
        let programs = versions.iter().chain(&deeper).flat_map(inside);
        let dated = programs.filter_map(|p| Some((p.metadata().ok().filter(|m| m.is_file())?.modified().ok()?, p)));
        dated.max_by_key(|(t, _): &(SystemTime, PathBuf)| *t).map(|p| p.1)
    }

    fn has(&self, scheme: &str) -> bool {
        self.real && opens(scheme)
    }

    fn status(&self, c: Client, program: &Path) -> Status {
        let read = |p: &Path| std::fs::read_to_string(p).unwrap_or_default();
        let (there, state) = match c {
            Client::Code => (self.claude_code().is_some(), entry(&read(&self.claude), "mcpServers", program).0),
            // it doesn't tell which extensions it has
            Client::Chats => (self.has("claude"), Status::Ready),
            Client::Cursor => {
                (self.has("cursor"), entry(&read(&self.home.join(".cursor").join("mcp.json")), "mcpServers", program).0)
            }
            Client::VsCode => (
                self.has("vscode"),
                entry(&read(&self.roaming.join("Code").join("User").join("mcp.json")), "servers", program).0,
            ),
        };
        if there { state } else { Status::Missing }
    }

    pub fn statuses(&self, program: &Path) -> [Status; 4] {
        Client::ALL.map(|c| self.status(c, program))
    }
}

fn children(dir: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect()
}

/// Whether there's an app for links of this kind.
#[cfg(target_os = "macos")]
fn opens(scheme: &str) -> bool {
    use objc2_foundation::{NSString, NSURL};
    let link = NSURL::URLWithString(&NSString::from_str(&format!("{scheme}://")));
    link.is_some_and(|l| objc2_app_kit::NSWorkspace::sharedWorkspace().URLForApplicationToOpenURL(&l).is_some())
}

/// Whether there's an app for links of this kind.
#[cfg(target_os = "linux")]
fn opens(scheme: &str) -> bool {
    let mut ask = Command::new("xdg-mime");
    ask.args(["query", "default", &format!("x-scheme-handler/{scheme}")]).stdin(Stdio::null()).stderr(Stdio::null());
    ask.output().is_ok_and(|o| !o.stdout.trim_ascii().is_empty())
}

/// Whether there's an app for links of this kind.
#[cfg(windows)]
fn opens(scheme: &str) -> bool {
    use std::ffi::c_void;
    #[link(name = "advapi32")]
    unsafe extern "system" {
        fn RegGetValueW(
            key: isize,
            sub_key: *const u16,
            value: *const u16,
            flags: u32,
            kind: *mut u32,
            data: *mut c_void,
            size: *mut u32,
        ) -> i32;
    }
    const HKEY_CLASSES_ROOT: isize = 0x8000_0000_u32 as i32 as isize;
    const RRF_RT_ANY: u32 = 0xffff;
    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let (key, value) = (wide(scheme), wide("URL Protocol"));
    let null: *mut c_void = std::ptr::null_mut();
    // SAFETY: the names end with a zero, and without a buffer nothing is written
    unsafe { RegGetValueW(HKEY_CLASSES_ROOT, key.as_ptr(), value.as_ptr(), RRF_RT_ANY, null.cast(), null, null.cast()) == 0 }
}

fn same(a: &str, b: &Path) -> bool {
    if !cfg!(windows) {
        return Path::new(a) == b;
    }
    let plain = |s: &str| s.replace('/', "\\").to_lowercase();
    plain(a) == plain(&b.to_string_lossy())
}

/// Whether an app's settings have this program, and under which name. Other servers can
/// be called "excalidraw" too, and are none of our business.
fn entry(settings: &str, list: &str, program: &Path) -> (Status, Option<String>) {
    let Ok(v) = serde_json::from_str::<Value>(settings) else {
        // these may have comments; a path in it is enough to go by
        let path = Value::from(program.to_string_lossy()).to_string();
        let there = settings.to_lowercase().contains(&path.to_lowercase());
        return (if there { Status::Connected } else { Status::Ready }, None);
    };
    let mut found = (Status::Ready, None);
    for (name, s) in v[list].as_object().into_iter().flatten() {
        let Some(command) = s["command"].as_str().filter(|_| s["args"] == json!(["--mcp"])) else { continue };
        if same(command, program) {
            return (Status::Connected, Some(name.clone()));
        }
        let file = Path::new(command).file_name().unwrap_or_default().to_string_lossy().to_lowercase();
        if file.starts_with("excalidraw-rs") {
            found = (Status::Moved, Some(name.clone()));
        }
    }
    found
}

fn free_name(settings: &str, list: &str) -> &'static str {
    let v: Value = serde_json::from_str(settings).unwrap_or_default();
    if v[list]["excalidraw"].is_null() { "excalidraw" } else { "excalidraw-rs" }
}

// --------------------------------------------------------------- Claude Code

fn run(program: &Path, args: &[&OsStr], dir: &Path) -> Result<(), String> {
    let mut c = Command::new(program);
    c.args(args).current_dir(dir).stdin(Stdio::null());
    #[cfg(windows)]
    {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        std::os::windows::process::CommandExt::creation_flags(&mut c, CREATE_NO_WINDOW);
    }
    let out = c.output().map_err(|e| cant_start(Client::Code, &e.to_string()))?;
    if out.status.success() {
        return Ok(());
    }
    let said = [out.stderr, out.stdout].map(|o| String::from_utf8_lossy(&o).trim().to_string());
    let said = said.iter().find(|s| !s.is_empty()).cloned().unwrap_or_else(|| out.status.to_string());
    let said: String = said.chars().take(200).collect();
    Err(fill_plain("app.refused", "{app} refused: {reason}", &[("app", Client::Code.name()), ("reason", &said)]))
}

fn cant_start(app: Client, reason: &str) -> String {
    fill_plain("app.cant_start", "{app} couldn't be started: {reason}", &[("app", app.name()), ("reason", reason)])
}

fn not_kept() -> String {
    fill_plain("app.not_kept", "{app} didn't save the change", &[("app", Client::Code.name())])
}

/// Has Claude Code itself change its settings, for all of the user's projects.
pub fn set_code(places: &Places, program: &Path, connect: bool) -> Result<(), String> {
    let claude = places.claude_code().ok_or_else(|| plain("app.missing", "Not on this computer"))?;
    let settings = || std::fs::read_to_string(&places.claude).unwrap_or_default();
    let mut left = 10;
    while let (_, Some(name)) = entry(&settings(), "mcpServers", program) {
        run(&claude, &["mcp", "remove", "--scope", "user", &name].map(OsStr::new), &places.home)?;
        left -= 1;
        if left == 0 {
            return Err(not_kept());
        }
    }
    if connect {
        let name = free_name(&settings(), "mcpServers");
        let mut args = ["mcp", "add", "--scope", "user", name, "--"].map(OsStr::new).to_vec();
        args.extend([program.as_os_str(), OsStr::new("--mcp")]);
        run(&claude, &args, &places.home)?;
        if entry(&settings(), "mcpServers", program).0 != Status::Connected {
            return Err(not_kept());
        }
    }
    Ok(())
}

// --------------------------------------------------------------------- links

fn encode(s: &str) -> String {
    let plain = |b: u8| b.is_ascii_alphanumeric() || b"-_.~".contains(&b);
    s.bytes().map(|b| if plain(b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

/// The link with which an editor offers to add this program.
pub fn link(c: Client, places: &Places, program: &Path) -> Option<String> {
    let program = program.to_string_lossy();
    match c {
        Client::VsCode => {
            let settings = std::fs::read_to_string(places.roaming.join("Code").join("User").join("mcp.json"));
            let name = free_name(&settings.unwrap_or_default(), "servers");
            let v = json!({ "name": name, "command": program, "args": ["--mcp"] });
            Some(format!("vscode:mcp/install?{}", encode(&v.to_string())))
        }
        Client::Cursor => {
            let settings = std::fs::read_to_string(places.home.join(".cursor").join("mcp.json"));
            let name = free_name(&settings.unwrap_or_default(), "mcpServers");
            let v = json!({ "command": program, "args": ["--mcp"] }).to_string();
            let config = encode(&base64::engine::general_purpose::STANDARD.encode(v));
            Some(format!("cursor://anysphere.cursor-deeplink/mcp/install?name={name}&config={config}"))
        }
        _ => None,
    }
}

// ------------------------------------------------------------- the extension

const START: &str = if cfg!(windows) { "server/start.cmd" } else { "server/start.sh" };

/// An extension for the Claude desktop app, which starts this program.
pub fn extension(program: &Path) -> Vec<u8> {
    let program = program.to_string_lossy();
    let tools = crate::agent::tools();
    let tools = tools.as_array().into_iter().flatten();
    let tools: Vec<Value> = tools.map(|t| json!({ "name": t["name"], "description": t["description"] })).collect();
    let manifest = json!({
        "manifest_version": "0.3",
        "name": "excalidraw-rs",
        "display_name": "Excalidraw RS",
        "version": env!("CARGO_PKG_VERSION"),
        "description": "Draws diagrams in the Excalidraw RS window on your screen, and reads and changes what's there.",
        "author": { "name": "Excalidraw RS" },
        "icon": "icon.png",
        "server": {
            "type": "binary",
            "entry_point": START,
            "mcp_config": { "command": program, "args": ["--mcp"] },
        },
        "tools": tools,
        "compatibility": { "platforms": [match std::env::consts::OS {
            "windows" => "win32",
            "macos" => "darwin",
            _ => "linux",
        }] },
    });
    let manifest = serde_json::to_string_pretty(&manifest).expect("plain data");
    // there has to be a program in it, though it's the installed one that's started
    let start = if cfg!(windows) {
        format!("@\"{}\" --mcp\r\n", program.replace('%', "%%"))
    } else {
        format!("#!/bin/sh\nexec '{}' --mcp\n", program.replace('\'', r"'\''"))
    };
    let icon = crate::icons::app_icon(256).encode_png().unwrap_or_default();
    zip(&[("manifest.json", manifest.as_bytes()), ("icon.png", &icon), (START, start.as_bytes())])
}

/// A zip file without compression.
fn zip(files: &[(&str, &[u8])]) -> Vec<u8> {
    let (mut out, mut index) = (vec![], vec![]);
    let words = |to: &mut Vec<u8>, w: &[u16]| w.iter().for_each(|w| to.extend(w.to_le_bytes()));
    for (name, bytes) in files {
        let at = out.len() as u32;
        // the version needed, no flags, stored, and 1 January 2026
        let mut about = vec![];
        words(&mut about, &[20, 0, 0, 0, (46 << 9) | (1 << 5) | 1]);
        for n in [crc32fast::hash(bytes), bytes.len() as u32, bytes.len() as u32] {
            about.extend(n.to_le_bytes());
        }
        words(&mut about, &[name.len() as u16, 0]);
        out.extend(b"PK\x03\x04");
        out.extend(&about);
        out.extend(name.as_bytes());
        out.extend(*bytes);
        index.extend(b"PK\x01\x02\x14\x00");
        index.extend(&about);
        words(&mut index, &[0, 0, 0, 0, 0]);
        index.extend(at.to_le_bytes());
        index.extend(name.as_bytes());
    }
    let (start, n) = (out.len() as u32, files.len() as u16);
    let size = index.len() as u32;
    out.extend(index);
    out.extend(b"PK\x05\x06");
    words(&mut out, &[0, 0, n, n]);
    out.extend(size.to_le_bytes());
    out.extend(start.to_le_bytes());
    words(&mut out, &[0]);
    out
}

/// Opens the folder that a file is in.
#[cfg(windows)]
fn show_file(path: &Path) -> std::io::Result<()> {
    use std::os::windows::process::CommandExt;
    let mut c = Command::new("explorer.exe");
    c.raw_arg(format!("/select,\"{}\"", path.display()));
    c.spawn().map(drop)
}

#[cfg(not(windows))]
fn show_file(path: &Path) -> std::io::Result<()> {
    open::that_detached(path.parent().unwrap_or(path))
}

// ---------------------------------------------------------------- the dialog

enum News {
    Statuses([Status; 4]),
    Done(Client, Result<String, String>),
    Lost,
}

/// What the dialog shows, kept up to date from other threads.
pub struct Connections {
    pub places: Places,
    pub program: PathBuf,
    /// Where the extension is put.
    folder: PathBuf,
    pub statuses: Option<[Status; 4]>,
    pub busy: Option<Client>,
    /// What came of the last click.
    pub note: Option<(Client, Result<String, String>)>,
    /// Off in tests: opens links and folders.
    pub outside: bool,
    news: (Sender<News>, Receiver<News>),
}

impl Connections {
    pub fn new(places: Places, folder: &Path) -> Self {
        Connections {
            places,
            program: crate::update::program().unwrap_or_default(),
            folder: folder.into(),
            statuses: None,
            busy: None,
            note: None,
            outside: true,
            news: channel(),
        }
    }

    fn work(&self, ctx: &Context, f: impl FnOnce(&Places, &Path) -> News + Send + 'static) {
        let (send, ctx) = (self.news.0.clone(), ctx.clone());
        let (places, program) = (self.places.clone(), self.program.clone());
        let language = lang::code();
        std::thread::spawn(move || {
            lang::set(language);
            let _ = send.send(f(&places, &program));
            ctx.request_repaint();
        });
    }

    pub fn look(&self, ctx: &Context) {
        self.work(ctx, |places, program| News::Statuses(places.statuses(program)));
    }

    /// Checks whether Claude Code would look for this program where it no longer is.
    pub fn check(&self, ctx: &Context) {
        self.work(ctx, |places, program| {
            let settings = std::fs::read_to_string(&places.claude).unwrap_or_default();
            let (status, name) = entry(&settings, "mcpServers", program);
            let v: Value = serde_json::from_str(&settings).unwrap_or_default();
            let old = name.and_then(|n| v["mcpServers"][n]["command"].as_str().map(PathBuf::from));
            match old.filter(|p| status == Status::Moved && !p.exists()) {
                Some(_) => News::Lost,
                None => News::Statuses(places.statuses(program)),
            }
        });
    }

    /// Takes in what the threads found out. Gives something to tell the user.
    pub fn update(&mut self, ctx: &Context) -> Option<String> {
        let mut tell = None;
        while let Ok(n) = self.news.1.try_recv() {
            match n {
                News::Statuses(s) => self.statuses = Some(s),
                News::Done(c, result) => {
                    self.busy = None;
                    self.note = Some((c, result));
                    self.look(ctx);
                }
                News::Lost => {
                    let en = "{app} can't find this program any more. Fix it in the preferences, under “{page}”.";
                    tell = Some(fill("app.lost", en, &[("app", Client::Code.name()), ("page", plain("app.ai", "AI"))]));
                },
            }
        }
        tell
    }

    pub fn connect(&mut self, ctx: &Context, c: Client, connect: bool) {
        self.note = None;
        let result = match c {
            Client::Code => {
                self.busy = Some(c);
                self.work(ctx, move |places, program| {
                    let done = if connect {
                        plain("app.code_connected", "Connected. Start a new Claude Code session, and ask it to draw something.")
                    } else {
                        plain("app.disconnected", "Disconnected")
                    };
                    News::Done(c, set_code(places, program, connect).map(|_| done.into()))
                });
                return;
            }
            Client::Chats => self.give_extension(),
            Client::Cursor | Client::VsCode => {
                let link = link(c, &self.places, &self.program).expect("these have one");
                let opened = if self.outside { open::that_detached(link) } else { Ok(()) };
                opened
                    .map(|_| fill_plain("app.confirm_in", "Now confirm it in {app}: choose Install there.", &[("app", c.name())]))
                    .map_err(|e| cant_start(c, &e.to_string()))
            }
        };
        self.note = Some((c, result));
    }

    pub fn extension_path(&self) -> PathBuf {
        self.folder.join("Excalidraw for Claude.mcpb")
    }

    fn give_extension(&self) -> Result<String, String> {
        let path = self.extension_path();
        std::fs::create_dir_all(&self.folder)
            .and_then(|_| crate::app::write_file(&path, &extension(&self.program)))
            .map_err(|e| {
                let values = [("name", "Excalidraw for Claude"), ("reason", &e.to_string())];
                fill_plain("app.cant_save", "Couldn't save {name}: {reason}", &values)
            })?;
        if self.outside {
            show_file(&path).map_err(|e| {
                let values = [("name", "Explorer"), ("reason", &e.to_string())];
                fill_plain("app.cant_open", "Couldn't open {name}: {reason}", &values)
            })?;
        }
        let en = "A folder opened with the file “{file}”. Drag it into the Claude window, and choose Install there.";
        Ok(fill_plain("app.extension_done", en, &[("file", "Excalidraw for Claude")]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_are_understood() {
        let me = Path::new(r"C:\Apps\excalidraw-rs.exe");
        let with = |command: &str, args: Value| json!({ "mcpServers": { "x": { "command": command, "args": args } } }).to_string();
        let of = |s: &str| entry(s, "mcpServers", me).0;
        // only Windows takes these for the same
        let other = if cfg!(windows) { r"c:\apps\Excalidraw-rs.exe" } else { r"C:\Apps\excalidraw-rs.exe" };
        assert_eq!(of(&with(other, json!(["--mcp"]))), Status::Connected);
        assert_eq!(of(&with(if cfg!(windows) { r"D:\old\excalidraw-rs.exe" } else { "/old/excalidraw-rs" }, json!(["--mcp"]))), Status::Moved);
        // someone else's
        assert_eq!(of(&with("npx", json!(["-y", "mcp-excalidraw"]))), Status::Ready);
        assert_eq!(of(""), Status::Ready);
        assert_eq!(of("// a comment\n{ \"mcpServers\": { \"e\": { \"command\": \"C:\\\\Apps\\\\excalidraw-rs.exe\" } } }"), Status::Connected);
        assert_eq!(free_name(r#"{"mcpServers":{"excalidraw":{"command":"npx"}}}"#, "mcpServers"), "excalidraw-rs");
    }

    #[test]
    fn the_newest_claude_is_found() {
        let dir = std::env::temp_dir().join(format!("excalidraw-rs-find-{}", crate::model::new_id()));
        let places = Places::within(&dir);
        assert_eq!(places.claude_code(), None);
        let put = |p: PathBuf| {
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(&p, "").unwrap();
            std::thread::sleep(std::time::Duration::from_millis(30));
            p
        };
        put(places.roaming.join("Claude/claude-code/1.0").join(CLAUDE[0]));
        let new = put(places.local.join("Claude-Data/claude_x/claude-code/2.0/abc").join(CLAUDE[0]));
        assert_eq!(places.claude_code(), Some(new));
        let app = put(places.roaming.join("Claude/claude-code/3.0/claude.app/Contents/MacOS").join(CLAUDE[0]));
        assert_eq!(places.claude_code(), Some(app));
        let installed = put(places.home.join(".local/bin").join(CLAUDE[0]));
        assert_eq!(places.claude_code(), Some(installed));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn links_hold_the_whole_command() {
        let places = Places::within(Path::new("nowhere"));
        let me = Path::new(r"C:\Users\Zoë & co\100%\excalidraw-rs.exe");
        let l = link(Client::VsCode, &places, me).unwrap();
        assert!(l.starts_with("vscode:mcp/install?%7B") && l.is_ascii());
        assert!(l.contains("Zo%C3%AB%20%26%20co%5C%5C100%25%5C%5C"), "{l}");
        let l = link(Client::Cursor, &places, me).unwrap();
        let config = l.split("&config=").nth(1).unwrap().replace("%3D", "=").replace("%2B", "+").replace("%2F", "/");
        let v: Value = serde_json::from_slice(&base64::engine::general_purpose::STANDARD.decode(config).unwrap()).unwrap();
        assert_eq!(v, json!({ "command": me.to_str().unwrap(), "args": ["--mcp"] }));
    }

    /// Uses the Claude Code of this computer, with settings of its own. Run it with
    /// CLAUDE_CONFIG_DIR set to an empty folder.
    #[test]
    #[ignore]
    fn claude_code_takes_it() {
        let places = Places::usual().unwrap();
        assert!(!places.claude.starts_with(places.home.join(".claude.json")), "not with the user's own settings");
        assert!(places.claude_code().is_some());
        let me = Path::new(r"C:\Program Files\a & b\excalidraw-rs.exe");
        let status = |p: &Path| places.status(Client::Code, p);
        assert_eq!(status(me), Status::Ready);
        set_code(&places, me, true).unwrap();
        assert_eq!(status(me), Status::Connected);
        let moved = Path::new(r"D:\excalidraw-rs.exe");
        assert_eq!(status(moved), Status::Moved);
        set_code(&places, moved, true).unwrap();
        assert_eq!(status(moved), Status::Connected);
        set_code(&places, moved, false).unwrap();
        assert_eq!(status(moved), Status::Ready);
        println!("{:?} {:?}", places.claude_code(), places.statuses(moved));
    }

    /// Leaves the extension for other programs to check.
    #[test]
    fn the_extension_is_written() {
        let b = extension(Path::new(r"C:\Apps\excalidraw-rs.exe"));
        assert!(b.starts_with(b"PK\x03\x04") && b.len() > 1000);
        if let Ok(p) = std::env::var("EXTENSION") {
            std::fs::write(p, b).unwrap();
        }
    }
}
