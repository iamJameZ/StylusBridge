//! Updates: finds newer releases of the app on GitHub, downloads and installs them.

use crate::ai::{aside, unreachable};
use crate::lang::{fill_plain, plain};
use serde_json::Value;
use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

/// Where the newest release is described. A build for trying out updates can have another.
const SOURCE: &str = match option_env!("EXCALIDRAW_RS_UPDATES") {
    Some(s) => s,
    None => "https://api.github.com/repos/Venom-a/excalidraw-rs/releases/latest",
};
/// The same for people.
pub const PAGE: &str = "https://github.com/Venom-a/excalidraw-rs/releases/latest";
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
const EVERY: Duration = Duration::from_secs(24 * 60 * 60);
/// More than any release will have.
const LARGEST: u64 = 300 << 20;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edition {
    Installed,
    Portable,
    /// Linux' single file.
    AppImage,
    /// A Mac's app, which comes in a disk image.
    #[cfg(target_os = "macos")]
    Bundle,
}

/// The file that starts this app. It may not be the one that runs.
pub fn program() -> std::io::Result<PathBuf> {
    #[cfg(target_os = "linux")]
    if let Some(f) = crate::appimage::file() {
        return Ok(f.into());
    }
    std::env::current_exe()
}

impl Edition {
    /// The installer leaves its uninstaller next to the program.
    fn of(program: &Path) -> Edition {
        #[cfg(target_os = "linux")]
        if crate::appimage::is_one(program) {
            return Edition::AppImage;
        }
        #[cfg(target_os = "macos")]
        if crate::bundle::of(program).is_some() {
            return Edition::Bundle;
        }
        let files = program.parent().and_then(|d| d.read_dir().ok()).into_iter().flatten().flatten();
        let names = files.map(|f| f.file_name().to_string_lossy().to_lowercase());
        let installed = names.into_iter().any(|n| n.starts_with("unins") && n.ends_with(".exe"));
        if installed { Edition::Installed } else { Edition::Portable }
    }

    fn file(self) -> &'static str {
        match self {
            Edition::Installed => "-setup.exe",
            Edition::Portable => "-portable.zip",
            Edition::AppImage => "-x86_64.AppImage",
            #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
            Edition::Bundle => "-macos-arm64.dmg",
            #[cfg(all(target_os = "macos", not(target_arch = "aarch64")))]
            Edition::Bundle => "-macos-x86_64.dmg",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Release {
    pub version: String,
    /// Where it's told what's new.
    pub page: String,
    name: String,
    address: String,
    pub size: u64,
    sha256: String,
}

fn number(version: &str) -> Option<[u32; 3]> {
    let mut parts = version.strip_prefix('v').unwrap_or(version).split('.').map(|p| p.parse().ok());
    let n = [parts.next()??, parts.next()??, parts.next()??];
    parts.next().is_none().then_some(n)
}

/// Only tests have a server of their own.
fn is_here(address: &str) -> bool {
    address.starts_with("http://127.0.0.1:")
}

/// Asks for something on the web. `source` is what it's for.
pub(crate) fn get(source: &str, address: &str, seconds: u64) -> Result<ureq::http::Response<ureq::Body>, String> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .tls_config(crate::ai::tls())
        .https_only(!is_here(source))
        .http_status_as_error(false)
        // GitHub wants to know a name
        .user_agent("excalidraw-rs")
        .timeout_connect(Some(Duration::from_secs(20)))
        .timeout_global(Some(Duration::from_secs(seconds)))
        .build()
        .into();
    let answer = agent.get(address).call().map_err(|e| match e {
        ureq::Error::Timeout(_) => plain("app.timeout", "The service took too long to answer").to_string(),
        e => unreachable(e.to_string()),
    })?;
    match answer.status().as_u16() {
        200..=299 => Ok(answer),
        n => Err(fill_plain("app.error", "The service answered with error {number}", &[("number", &n.to_string())])),
    }
}

/// Looks for a release newer than `version`.
fn find(source: &str, edition: Edition, version: &str) -> Result<Option<Release>, String> {
    let text = get(source, source, 30)?.body_mut().read_to_string().map_err(|e| unreachable(e.to_string()))?;
    let v: Value = serde_json::from_str(&text).map_err(|e| unreachable(e.to_string()))?;
    Ok(read(&v, edition, version))
}

/// The release, if it's newer and has a file for this edition that can be checked.
fn read(v: &Value, edition: Edition, version: &str) -> Option<Release> {
    let tag = v["tag_name"].as_str()?;
    if number(tag)? <= number(version)? {
        return None;
    }
    let file = v["assets"].as_array()?.iter().find(|a| a["name"].as_str().is_some_and(|n| n.ends_with(edition.file())))?;
    let name = file["name"].as_str()?;
    let plain_name = name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'));
    let page = v["html_url"].as_str().filter(|p| p.starts_with("https://github.com/")).unwrap_or(PAGE);
    let sha256 = file["digest"].as_str()?.strip_prefix("sha256:")?.to_lowercase();
    (plain_name && sha256.len() == 64).then(|| Release {
        version: tag.trim_start_matches('v').into(),
        page: page.into(),
        name: name.into(),
        address: file["browser_download_url"].as_str().unwrap_or_default().into(),
        size: file["size"].as_u64().unwrap_or(0),
        sha256,
    })
}

#[cfg(not(windows))]
pub fn sha256(data: &[u8]) -> Option<String> {
    let hash = aws_lc_rs::digest::digest(&aws_lc_rs::digest::SHA256, data);
    Some(hash.as_ref().iter().map(|b| format!("{b:02x}")).collect())
}

#[cfg(windows)]
pub fn sha256(data: &[u8]) -> Option<String> {
    use windows_sys::Win32::Security::Cryptography::{BCRYPT_SHA256_ALG_HANDLE, BCryptHash};
    let mut out = [0u8; 32];
    // SAFETY: both buffers are as long as said, and there's no key
    let status = unsafe {
        let (n, all) = (data.len().try_into().ok()?, data.as_ptr());
        BCryptHash(BCRYPT_SHA256_ALG_HANDLE, std::ptr::null(), 0, all, n, out.as_mut_ptr(), 32)
    };
    (status == 0).then(|| out.iter().map(|b| format!("{b:02x}")).collect())
}

/// Gives the release's file, once it's certain that it's the one on GitHub.
fn download(source: &str, r: &Release, done: &AtomicU64) -> Result<Vec<u8>, String> {
    let mut answer = get(source, &r.address, 30 * 60)?;
    let mut reader = answer.body_mut().with_config().limit(LARGEST).reader();
    let mut data = Vec::with_capacity(r.size.min(LARGEST) as usize);
    let mut part = vec![0; 64 << 10];
    loop {
        match reader.read(&mut part).map_err(|e| unreachable(e.to_string()))? {
            0 => break,
            n => data.extend_from_slice(&part[..n]),
        }
        done.store(data.len() as u64, Ordering::Relaxed);
    }
    if sha256(&data).as_deref() != Some(&r.sha256) {
        return Err(plain("app.update_damaged", "The download was damaged. Try again.").into());
    }
    Ok(data)
}

/// Where the installer waits to be started.
fn folder() -> PathBuf {
    std::env::temp_dir().join("excalidraw-rs-update")
}

fn failed(e: std::io::Error) -> String {
    fill_plain("app.cant_update", "The update couldn't be installed: {reason}", &[("reason", &e.to_string())])
}

/// Says so before anything is downloaded if this can't be replaced where it is.
#[cfg(target_os = "macos")]
fn check_place(program: &Path) -> Result<(), String> {
    let Some(bundle) = crate::bundle::of(program) else { return Ok(()) };
    crate::bundle::has_room(bundle).map_err(|e| match e.kind() {
        std::io::ErrorKind::ReadOnlyFilesystem => {
            let en = "The app can't be updated where it is. Move it to the Applications folder, open it there, and try again.";
            plain("app.update_move", en).into()
        }
        _ => failed(e),
    })
}

/// Gives what to start once the app is closed.
fn prepare(edition: Edition, r: &Release, data: &[u8], program: &Path) -> Result<PathBuf, String> {
    match edition {
        Edition::Installed => {
            let file = folder().join(&r.name);
            std::fs::create_dir_all(folder()).and_then(|()| std::fs::write(&file, data)).map_err(failed)?;
            Ok(file)
        }
        Edition::Portable => unpack(data, program).map(|()| program.to_path_buf()).map_err(failed),
        Edition::AppImage => replace(data, program).map(|()| program.to_path_buf()).map_err(failed),
        #[cfg(target_os = "macos")]
        Edition::Bundle => crate::bundle::prepare(data, program).map(|()| program.to_path_buf()).map_err(failed),
    }
}

fn beside(program: &Path, end: &str) -> PathBuf {
    let mut name = program.file_name().unwrap_or_default().to_os_string();
    name.push(end);
    program.with_file_name(name)
}

/// Puts a new AppImage in the place of this one. What runs keeps the old one, though it has no name any more.
fn replace(data: &[u8], program: &Path) -> std::io::Result<()> {
    let fresh = beside(program, ".new");
    let write = || {
        std::fs::write(&fresh, data)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(program)?.permissions().mode();
            std::fs::set_permissions(&fresh, PermissionsExt::from_mode(mode | 0o100))?;
        }
        std::fs::rename(&fresh, program)
    };
    write().inspect_err(|_| {
        let _ = std::fs::remove_file(&fresh);
    })
}

/// Puts the portable zip's program in the place of this one, which may be running.
fn unpack(zip: &[u8], program: &Path) -> std::io::Result<()> {
    let mut zip = zip::ZipArchive::new(Cursor::new(zip)).map_err(std::io::Error::other)?;
    let mut new = vec![];
    zip.by_name("excalidraw-rs.exe").map_err(std::io::Error::other)?.take(LARGEST).read_to_end(&mut new)?;
    let fresh = beside(program, ".new");
    std::fs::write(&fresh, new)?;
    // a running program can't be replaced, but it can be renamed
    let old = (1..).map(|n| beside(program, &format!(".old{n}"))).find(|p| !p.exists()).expect("some are free");
    let swapped = std::fs::rename(program, &old).and_then(|()| {
        std::fs::rename(&fresh, program).inspect_err(|_| {
            let _ = std::fs::rename(&old, program);
        })
    });
    if swapped.is_err() {
        let _ = std::fs::remove_file(&fresh);
        return swapped;
    }
    // what came with it, if it's still there: other programs' files may be in the folder as well
    let dir = program.parent().unwrap_or(Path::new(""));
    if dir.join("licenses").join("LIBRARIES.txt").exists() {
        for i in 0..zip.len() {
            let Ok(mut f) = zip.by_index(i) else { continue };
            let Ok(name) = f.name().map(|n| n.replace('\\', "/")) else { continue };
            let place = match name.strip_prefix("licenses/") {
                Some(n) if !n.is_empty() && !n.contains(['/', ':']) && n != ".." => dir.join("licenses").join(n),
                None if name == "LICENSE.txt" => dir.join(name),
                _ => continue,
            };
            let mut text = vec![];
            if f.by_ref().take(LARGEST).read_to_end(&mut text).is_ok() {
                let _ = std::fs::write(place, text);
            }
        }
    }
    Ok(())
}

/// Removes what earlier updates left. A program that still runs, for an AI app, stays until the next time.
fn clean_up(program: &Path) {
    let _ = std::fs::remove_dir_all(folder());
    let old = beside(program, ".old").file_name().unwrap_or_default().to_string_lossy().to_lowercase();
    for f in program.parent().and_then(|d| d.read_dir().ok()).into_iter().flatten().flatten() {
        let name = f.file_name().to_string_lossy().to_lowercase();
        if name.strip_prefix(&old).is_some_and(|n| n.chars().all(|c| c.is_ascii_digit())) {
            let _ = std::fs::remove_file(f.path());
        }
    }
}

type Coming<T> = Receiver<Result<T, String>>;

pub enum State {
    Idle,
    Looking(Coming<Option<Release>>),
    /// There's nothing newer.
    Newest,
    Available(Release),
    Downloading { release: Release, done: Arc<AtomicU64>, file: Coming<PathBuf> },
    /// Installed by starting this when the app is closed.
    Ready { release: Release, start: PathBuf },
    /// With the release, if it's the download that failed.
    Failed(String, Option<Release>),
}

pub struct Updates {
    pub state: State,
    pub edition: Edition,
    program: PathBuf,
    source: String,
    /// When it was looked for last by itself.
    looked: Option<Instant>,
    /// The user asked, and wants to know what went wrong.
    asked: bool,
    /// The app closes for this.
    pub restart: bool,
}

impl Updates {
    /// For the program that's running.
    pub fn new() -> Option<Updates> {
        // a copy that someone built themselves is theirs to replace
        #[cfg(target_os = "linux")]
        crate::appimage::file()?;
        let program = program().ok()?;
        #[cfg(target_os = "macos")]
        crate::bundle::clean_up(crate::bundle::of(&program)?);
        clean_up(&program);
        Some(Updates::of(program, SOURCE))
    }

    pub fn of(program: PathBuf, source: &str) -> Updates {
        let edition = Edition::of(&program);
        Updates { state: State::Idle, edition, program, source: source.into(), looked: None, asked: false, restart: false }
    }

    /// The newer version there is.
    pub fn newer(&self) -> Option<&str> {
        match &self.state {
            State::Available(r) | State::Downloading { release: r, .. } | State::Ready { release: r, .. } | State::Failed(_, Some(r)) => {
                Some(&r.version)
            }
            _ => None,
        }
    }

    pub fn look(&mut self, ctx: &egui::Context, asked: bool) {
        let (source, edition) = (self.source.clone(), self.edition);
        self.asked = asked;
        self.looked = Some(Instant::now());
        self.state = State::Looking(aside(ctx, move || find(&source, edition, VERSION)));
    }

    pub fn download(&mut self, ctx: &egui::Context, release: Release) {
        let done = Arc::new(AtomicU64::new(0));
        let (source, edition, program) = (self.source.clone(), self.edition, self.program.clone());
        let (r, d) = (release.clone(), done.clone());
        let file = aside(ctx, move || {
            #[cfg(target_os = "macos")]
            check_place(&program)?;
            download(&source, &r, &d).and_then(|data| prepare(edition, &r, &data, &program))
        });
        self.state = State::Downloading { release, done, file };
    }

    /// Goes on with what's going on. Looks by itself now and then, if it may.
    pub fn update(&mut self, ctx: &egui::Context, by_itself: bool) {
        match &self.state {
            State::Looking(r) => {
                if let Ok(found) = r.try_recv() {
                    self.state = match found {
                        Ok(Some(r)) => State::Available(r),
                        Ok(None) => State::Newest,
                        Err(e) if self.asked => State::Failed(e, None),
                        Err(_) => State::Idle,
                    };
                }
            }
            State::Downloading { release, file, .. } => match file.try_recv() {
                Ok(Ok(start)) => self.state = State::Ready { release: release.clone(), start },
                Ok(Err(e)) => self.state = State::Failed(e, Some(release.clone())),
                Err(_) => ctx.request_repaint_after(Duration::from_millis(100)),
            },
            State::Idle | State::Newest | State::Available(_) => {
                if by_itself && self.looked.is_none_or(|l| l.elapsed() > EVERY) {
                    self.look(ctx, false);
                }
            }
            State::Ready { .. } | State::Failed(..) => {}
        }
    }

    /// Installs the update and starts the new version, now that the app closes.
    pub fn finish(&self) -> std::io::Result<()> {
        let State::Ready { start, .. } = &self.state else { return Ok(()) };
        #[cfg(target_os = "macos")]
        if self.edition == Edition::Bundle {
            return crate::bundle::finish(start, std::process::id(), "/usr/bin/open").map(drop);
        }
        let mut start = std::process::Command::new(start);
        if self.edition == Edition::Installed {
            // shows how far it is, and asks nothing
            start.args(["/SILENT", "/NORESTART", "/UPDATE=1"]);
            // in the same place, even if Windows has no record of it
            if let Some(dir) = self.program.parent() {
                let mut place = std::ffi::OsString::from("/DIR=");
                place.push(dir);
                start.arg(place);
            }
        }
        start.spawn().map(|_| ())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::io::{BufRead, BufReader, Write};

    /// Gives the same answers to whoever asks: a release, and its file. Gives the release's address.
    fn server(version: &'static str, name: &'static str, data: Vec<u8>, digest: String) -> String {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let at = format!("http://{}", l.local_addr().unwrap());
        let release = json!({ "tag_name": version, "html_url": "https://github.com/x/y", "assets": [
            { "name": "other.txt", "browser_download_url": "x", "digest": "sha256:00" },
            { "name": name, "size": data.len(), "digest": digest, "browser_download_url": format!("{at}/moved") },
        ] });
        std::thread::spawn(move || {
            for s in l.incoming() {
                let mut s = s.unwrap();
                let lines = BufReader::new(s.try_clone().unwrap()).lines().map_while(Result::ok);
                let head: Vec<String> = lines.take_while(|l| !l.is_empty()).collect();
                let (status, more, body) = match head[0].split(' ').nth(1).unwrap() {
                    "/latest" => ("200 OK", "", release.to_string().into_bytes()),
                    // as GitHub does
                    "/moved" => ("302 Found", "location: /file\r\n", vec![]),
                    "/file" => ("200 OK", "", data.clone()),
                    _ => ("404 Not Found", "", vec![]),
                };
                let head = format!("HTTP/1.1 {status}\r\n{more}content-length: {}\r\nconnection: close\r\n\r\n", body.len());
                let _ = s.write_all(head.as_bytes()).and_then(|()| s.write_all(&body));
            }
        });
        at + "/latest"
    }

    fn digest(data: &[u8]) -> String {
        format!("sha256:{}", sha256(data).unwrap())
    }

    fn zipped(files: &[(&str, &str)]) -> Vec<u8> {
        let mut z = zip::ZipWriter::new(Cursor::new(vec![]));
        for (name, text) in files {
            z.start_file(*name, zip::write::SimpleFileOptions::default()).unwrap();
            z.write_all(text.as_bytes()).unwrap();
        }
        z.finish().unwrap().into_inner()
    }

    /// A folder with a program in it, for one test.
    fn place(files: &[&str]) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("excalidraw-rs-update-{}", crate::model::new_id()));
        for f in files {
            let p = dir.join(f);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, "old").unwrap();
        }
        dir
    }

    /// Goes on until it's no longer busy.
    fn wait(u: &mut Updates) {
        let ctx = egui::Context::default();
        while matches!(u.state, State::Looking(_) | State::Downloading { .. }) {
            u.update(&ctx, false);
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn hashes_are_right() {
        assert_eq!(sha256(b"abc").unwrap(), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    }

    #[test]
    fn only_newer_releases_that_can_be_checked_count() {
        let release = |tag: &str, name: &str, digest: &str| {
            json!({ "tag_name": tag, "assets": [{ "name": name, "digest": digest, "browser_download_url": "x", "size": 1 }] })
        };
        let good = format!("sha256:{}", "a".repeat(64));
        let found = |tag: &str, name: &str, digest: &str| read(&release(tag, name, digest), Edition::Installed, "1.9.0").is_some();
        assert!(found("v1.10.0", "a-setup.exe", &good) && found("2.0.0", "a-setup.exe", &good));
        for tag in ["v1.9.0", "v1.8.9", "v0.10.10", "v1.10", "v1.10.0-beta", "latest", ""] {
            assert!(!found(tag, "a-setup.exe", &good), "{tag}");
        }
        assert!(!found("v2.0.0", "a-portable.zip", &good) && !found("v2.0.0", "..\\a-setup.exe", &good));
        assert!(!found("v2.0.0", "a-setup.exe", "sha256:abc") && !found("v2.0.0", "a-setup.exe", "md5:abc"));
    }

    #[test]
    fn a_portable_copy_is_replaced() {
        let dir = place(&["Mine.exe", "Mine.exe.old1", "licenses/LIBRARIES.txt", "LICENSE.txt", "a drawing.excalidraw"]);
        let program = dir.join("Mine.exe");
        let files = [("excalidraw-rs.exe", "new"), ("LICENSE.txt", "new"), ("licenses\\LIBRARIES.txt", "new"), ("licenses/../../excalidraw-rs-outside.txt", "new"), ("extra.txt", "new")];
        let data = zipped(&files);
        let mut u = Updates::of(program.clone(), &server("v99.0.0", "app-99.0.0-portable.zip", data.clone(), digest(&data)));
        assert_eq!(u.edition, Edition::Portable);
        // by itself, as it hasn't looked yet
        u.update(&egui::Context::default(), true);
        wait(&mut u);
        let State::Available(r) = &u.state else { panic!("not found") };
        u.download(&egui::Context::default(), r.clone());
        wait(&mut u);
        assert!(matches!(&u.state, State::Ready { start, .. } if *start == program) && u.newer() == Some("99.0.0"));
        let text = |n: &str| std::fs::read_to_string(dir.join(n)).unwrap_or("none".into());
        assert_eq!([text("Mine.exe"), text("LICENSE.txt"), text("licenses/LIBRARIES.txt")], ["new", "new", "new"]);
        assert_eq!([text("Mine.exe.old2"), text("Mine.exe.new"), text("extra.txt"), text("../excalidraw-rs-outside.txt")], ["old", "none", "none", "none"]);
        clean_up(&program);
        let mut left: Vec<_> = dir.read_dir().unwrap().map(|f| f.unwrap().file_name().into_string().unwrap()).collect();
        left.sort();
        assert_eq!(left, ["LICENSE.txt", "Mine.exe", "a drawing.excalidraw", "licenses"]);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn an_appimage_is_replaced() {
        use std::os::unix::fs::PermissionsExt;
        // whatever the user calls it
        let dir = place(&["My drawings"]);
        let program = dir.join("My drawings");
        std::fs::write(&program, b"\x7fELF....AI\x02 old").unwrap();
        std::fs::set_permissions(&program, PermissionsExt::from_mode(0o750)).unwrap();
        let mut running = std::fs::File::open(&program).unwrap();
        let data = b"\x7fELF....AI\x02 new".to_vec();
        let mut u = Updates::of(program.clone(), &server("v99.0.0", "excalidraw-rs-x86_64.AppImage", data.clone(), digest(&data)));
        assert_eq!(u.edition, Edition::AppImage);
        u.look(&egui::Context::default(), true);
        wait(&mut u);
        let State::Available(r) = &u.state else { panic!("not found") };
        u.download(&egui::Context::default(), r.clone());
        wait(&mut u);
        assert!(matches!(&u.state, State::Ready { start, .. } if *start == program));
        assert_eq!(std::fs::read(&program).unwrap(), data);
        assert_eq!(std::fs::metadata(&program).unwrap().permissions().mode() & 0o777, 0o750);
        assert_eq!(dir.read_dir().unwrap().count(), 1);
        let mut old = vec![];
        running.read_to_end(&mut old).unwrap();
        assert!(old.ends_with(b"old"));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_damaged_download_changes_nothing() {
        let dir = place(&["a.exe"]);
        let data = zipped(&[("excalidraw-rs.exe", "new")]);
        let mut u = Updates::of(dir.join("a.exe"), &server("v99.0.0", "a-portable.zip", data, digest(b"something else")));
        u.look(&egui::Context::default(), true);
        wait(&mut u);
        let State::Available(r) = &u.state else { panic!("not found") };
        u.download(&egui::Context::default(), r.clone());
        wait(&mut u);
        assert!(matches!(&u.state, State::Failed(e, Some(_)) if e.contains("damaged")));
        assert_eq!(std::fs::read_to_string(dir.join("a.exe")).unwrap(), "old");
        assert_eq!(dir.read_dir().unwrap().count(), 1);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn being_offline_only_matters_if_the_user_asked() {
        let dir = place(&["a.exe", "unins000.exe"]);
        let mut u = Updates::of(dir.join("a.exe"), "http://127.0.0.1:9/latest");
        assert_eq!(u.edition, Edition::Installed);
        u.look(&egui::Context::default(), false);
        wait(&mut u);
        assert!(matches!(u.state, State::Idle));
        u.look(&egui::Context::default(), true);
        wait(&mut u);
        assert!(matches!(&u.state, State::Failed(e, None) if e.contains("can't be reached")));
        // nothing but tests may do without a protected connection
        assert!(get("https://example.com", "http://127.0.0.1:9/file", 5).is_err_and(|e| !e.contains("refused")));
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Asks GitHub. Needs the internet, so only when asked to.
    #[test]
    #[ignore]
    fn the_real_release_is_found_and_whole() {
        for edition in [
            Edition::Installed,
            Edition::Portable,
            #[cfg(target_os = "macos")]
            Edition::Bundle,
        ] {
            let r = find(SOURCE, edition, "0.9.9").unwrap().unwrap();
            println!("{r:?}");
            assert_eq!(download(SOURCE, &r, &AtomicU64::new(0)).unwrap().len() as u64, r.size);
            assert!(find(SOURCE, edition, "999.0.0").unwrap().is_none());
        }
    }
}
