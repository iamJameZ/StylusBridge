//! The AppImage: one file with the whole app in it, which is a folder to the app while it runs.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

static FILE: OnceLock<PathBuf> = OnceLock::new();

/// The AppImage this runs from, if it does.
pub fn file() -> Option<&'static Path> {
    FILE.get().map(PathBuf::as_path)
}

/// Whether a file is an AppImage, whatever its name is.
pub fn is_one(file: &Path) -> bool {
    let mut start = [0; 11];
    let read = std::fs::File::open(file).and_then(|mut f| std::io::Read::read_exact(&mut f, &mut start));
    read.is_ok() && start.starts_with(b"\x7fELF") && start.ends_with(b"AI\x02")
}

/// Goes first of all, while nothing else runs.
pub fn begin() {
    let var = |k: &str| std::env::var_os(k).map(PathBuf::from);
    if let (Some(file), Some(dir), Ok(program)) = (var("APPIMAGE"), var("APPDIR"), std::env::current_exe())
        // an app that comes as one too may have started this, and these are about that one then
        && dir.canonicalize().is_ok_and(|d| program.starts_with(d))
        && file.is_absolute()
    {
        let _ = FILE.set(file);
        // or it would be called AppRun in lists of what's running
        let _ = std::fs::write("/proc/self/comm", "excalidraw-rs");
        // the folder goes away when all have closed this, so what's started shouldn't get it
        let open = std::fs::read_dir("/proc/self/fd").into_iter().flatten().flatten();
        for n in open.filter_map(|f| f.file_name().to_str()?.parse().ok()).filter(|n| *n > 2) {
            // SAFETY: only changes a flag, and fails for what isn't open any more
            unsafe { libc::fcntl(n, libc::F_SETFD, libc::FD_CLOEXEC) };
        }
    }
    // the browser, or whatever this starts, isn't in it
    for k in ["APPIMAGE", "APPDIR", "ARGV0", "OWD"] {
        // SAFETY: there's only this thread yet
        unsafe { std::env::remove_var(k) };
    }
}

/// What not every system has for showing a window. Those of a line belong together, and the last needs the others.
const LIBRARIES: [&[&str]; 4] = [
    &["libxcb-xkb.so.1", "libxkbcommon.so.0", "libxkbcommon-x11.so.0"],
    &["libXrender.so.1", "libXfixes.so.3", "libXcursor.so.1"],
    &["libXext.so.6", "libXi.so.6"],
    &["libXrandr.so.2"],
];

/// Has the libraries that come with the app stand in for those that the system lacks. Its own are better: they
/// go with its other files.
pub fn fill_in_libraries() {
    let Some(ours) = std::env::current_exe().ok().and_then(|p| Some(p.parent()?.join("lib"))).filter(|d| d.is_dir()) else { return };
    let load = |file: &Path| {
        // SAFETY: these are well-known libraries, which do nothing by themselves when loaded
        let library = unsafe { libloading::Library::new(file) };
        // stays for good: whoever asks for it by name gets this one
        library.map(std::mem::forget).is_ok()
    };
    for group in LIBRARIES {
        if !group.last().is_some_and(|l| load(Path::new(l))) {
            for l in group {
                load(&ours.join(l));
            }
        }
    }
}
