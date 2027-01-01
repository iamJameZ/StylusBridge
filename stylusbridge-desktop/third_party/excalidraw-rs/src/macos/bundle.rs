//! The bundle: a folder that Macs show as one file, with the whole app in it. Updates replace all of it.

use std::ffi::OsStr;
use std::io::{Error, Result};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

/// The bundle that a program is in, if it is.
pub fn of(program: &Path) -> Option<&Path> {
    let bundle = program.ancestors().nth(3)?;
    let inside = program.parent()?.ends_with("Contents/MacOS");
    (inside && bundle.extension().is_some_and(|e| e == "app")).then_some(bundle)
}

/// A neighbour that Finder doesn't show.
fn beside(bundle: &Path, end: &str) -> PathBuf {
    let name = bundle.file_name().unwrap_or_default().to_string_lossy();
    bundle.with_file_name(format!(".{name}{end}"))
}

/// Whether there can be anything new where it is. In a disk image there can't, nor where macOS
/// puts an app that was opened right after downloading it, without moving it.
pub fn has_room(bundle: &Path) -> Result<()> {
    let fresh = beside(bundle, ".new");
    // of an update that didn't get to its end
    let _ = std::fs::remove_dir_all(&fresh);
    std::fs::create_dir(&fresh)?;
    std::fs::remove_dir(&fresh)
}

/// Runs a program of the system's until it ends.
fn run<A: AsRef<OsStr>>(name: impl AsRef<OsStr>, args: impl IntoIterator<Item = A>) -> Result<()> {
    let name = name.as_ref();
    let out = Command::new(name).args(args).stdin(Stdio::null()).output()?;
    if out.status.success() {
        return Ok(());
    }
    let why = String::from_utf8_lossy(&out.stderr);
    let why = why.lines().last().map_or(out.status.to_string(), str::to_string);
    let name = Path::new(name).file_name().unwrap_or_default().to_string_lossy();
    Err(Error::other(format!("{name}: {why}")))
}

/// Gets the app in a disk image ready to go in the place of the one that `program` is in.
pub fn prepare(image: &[u8], program: &Path) -> Result<()> {
    let bundle = of(program).ok_or_else(|| Error::other("not in an app"))?;
    let fresh = beside(bundle, ".new");
    let dir = std::env::temp_dir().join(format!("excalidraw-rs-image-{}", crate::model::new_id()));
    let made = std::fs::create_dir(&dir).and_then(|()| {
        copy(image, &dir, &fresh)?;
        // whole, and nothing that this Mac can't run, such as one for a later macOS
        run("/usr/bin/codesign", [OsStr::new("--verify"), "--deep".as_ref(), "--strict".as_ref(), fresh.as_ref()])?;
        let inside = program.strip_prefix(bundle).map_err(Error::other)?;
        // it ends at once, as it's asked nothing
        run(fresh.join(inside), ["--mcp"])
    });
    let _ = std::fs::remove_dir_all(&dir);
    made.and_then(|()| can_move(bundle)).inspect_err(|_| {
        let _ = std::fs::remove_dir_all(&fresh);
    })
}

/// Copies the app out of a disk image.
fn copy(image: &[u8], dir: &Path, to: &Path) -> Result<()> {
    let (file, open) = (dir.join("new.dmg"), dir.join("image"));
    std::fs::write(&file, image)?;
    let _ = std::fs::remove_dir_all(to);
    let hdiutil = |args: &[&OsStr]| run("/usr/bin/hdiutil", args);
    let options = ["attach", "-nobrowse", "-noautoopen", "-readonly", "-mountpoint"].map(OsStr::new);
    hdiutil(&[&options[..], &[open.as_ref(), file.as_ref()]].concat())?;
    let copied = open.read_dir().and_then(|files| {
        let app = files.flatten().map(|f| f.path()).find(|p| p.extension().is_some_and(|e| e == "app"));
        run("/usr/bin/ditto", [app.ok_or_else(|| Error::other("no app in the disk image"))?.as_path(), to])
    });
    // the system may still be looking at it
    for _ in 0..5 {
        if hdiutil(&["detach".as_ref(), "-force".as_ref(), open.as_ref()]).is_ok() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_secs(1));
    }
    copied
}

/// Whether macOS lets this app be moved, as it can keep apps from changing others. It tells the user then.
fn can_move(bundle: &Path) -> Result<()> {
    let old = aside(bundle);
    std::fs::rename(bundle, &old)?;
    std::fs::rename(&old, bundle)
}

/// Where the app goes that's replaced.
fn aside(bundle: &Path) -> PathBuf {
    (1..).map(|n| beside(bundle, &format!(".old{n}"))).find(|p| !p.exists()).expect("some are free")
}

/// Removes what earlier updates left: the old app, or a new one if the app was never restarted for it.
pub fn clean_up(bundle: &Path) {
    let _ = std::fs::remove_dir_all(beside(bundle, ".new"));
    let old = beside(bundle, ".old").file_name().unwrap_or_default().to_string_lossy().into_owned();
    for f in bundle.parent().and_then(|d| d.read_dir().ok()).into_iter().flatten().flatten() {
        let name = f.file_name().to_string_lossy().into_owned();
        if name.strip_prefix(&old).is_some_and(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit())) {
            let _ = std::fs::remove_dir_all(f.path());
        }
    }
}

/// Puts the new app in place once the program `running` has ended, and opens it with `open`. The Dock
/// would take them for two apps if the old one was moved while it runs. Both are only renamed, so
/// there's never half an app, and whatever goes wrong, there's one to open.
pub fn finish(program: &Path, running: u32, open: &str) -> Result<Child> {
    use std::os::unix::process::CommandExt;
    const SCRIPT: &str = r#"
        n=0; while kill -0 "$1" 2>/dev/null && [ $n -lt 300 ]; do sleep 0.1; n=$((n + 1)); done
        mv "$2" "$4" && { mv "$3" "$2" || mv "$4" "$2"; }
        exec "$5" "$2""#;
    let bundle = of(program).ok_or_else(|| Error::other("not in an app"))?;
    let mut c = Command::new("/bin/sh");
    c.args(["-c", SCRIPT, "update", &running.to_string()]).args([bundle, beside(bundle, ".new").as_path(), aside(bundle).as_path()]).arg(open);
    // it goes on when this ends
    c.process_group(0).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn()
}
