//! The app runs once: starting it again brings its window to the front, and opens
//! the drawings the second start was given there.

use raw_window_handle::HasWindowHandle;
use std::ffi::OsString;
use std::fs::File;
use std::io::{Read, Write};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

/// How long a start waits for a window that's just opening or closing.
const PATIENCE: Duration = Duration::from_secs(15);
/// More than any list of drawings.
const LONGEST: u64 = 1 << 20;

/// Where the running app hears of later starts. Only this user can get there.
fn socket(data_dir: &Path) -> PathBuf {
    let runtime = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).filter(|d| d.is_absolute() && d.is_dir());
    match runtime {
        // tests have folders, and so apps, of their own
        Some(d) => d.join(format!("excalidraw-rs-{:08x}", crc32fast::hash(data_dir.as_os_str().as_bytes()))),
        None => data_dir.join("running"),
    }
}

/// Becomes the running app, or goes to the one there is. Returns whether to go on starting.
pub fn is_first(data_dir: Option<&Path>, drawings: &[PathBuf]) -> bool {
    let Some(dir) = data_dir else { return true };
    let _ = crate::app::private_dir(dir);
    let Ok(lock) = File::create(dir.join("running.lock")) else { return true };
    let since = Instant::now();
    while since.elapsed() < PATIENCE {
        match lock.try_lock() {
            Ok(()) => {
                // kept for as long as the program runs; the system lets go of it then, also after a crash
                std::mem::forget(lock);
                return true;
            }
            Err(std::fs::TryLockError::WouldBlock) => {}
            // not everywhere can files be locked
            Err(_) => return true,
        }
        if hand_over(&socket(dir), drawings).is_ok() {
            return false;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    // it hangs: rather a second window than none
    true
}

fn hand_over(socket: &Path, drawings: &[PathBuf]) -> std::io::Result<()> {
    let mut s = UnixStream::connect(socket)?;
    s.set_read_timeout(Some(Duration::from_secs(5)))?;
    s.set_write_timeout(Some(Duration::from_secs(5)))?;
    for p in drawings {
        // the other one may have been started in another folder
        let p = std::path::absolute(p).unwrap_or(p.clone());
        s.write_all(p.as_os_str().as_bytes())?;
        s.write_all(&[0])?;
    }
    s.shutdown(std::net::Shutdown::Write)?;
    s.read_exact(&mut [0])
}

fn hear(s: &UnixStream) -> std::io::Result<Vec<PathBuf>> {
    s.set_read_timeout(Some(Duration::from_secs(5)))?;
    let mut bytes = vec![];
    s.take(LONGEST).read_to_end(&mut bytes)?;
    let paths = bytes.split(|b| *b == 0).filter(|p| !p.is_empty());
    Ok(paths.map(|p| OsString::from_vec(p.to_vec()).into()).collect())
}

/// Has the window hear of later starts, and what they're to open.
pub fn listen(_: &impl HasWindowHandle, ctx: &egui::Context, data_dir: Option<&Path>) -> Option<Receiver<Vec<PathBuf>>> {
    open_ear(ctx, &socket(data_dir?))
}

fn open_ear(ctx: &egui::Context, socket: &Path) -> Option<Receiver<Vec<PathBuf>>> {
    // left behind by one that's gone, as this is the only one running
    let _ = std::fs::remove_file(socket);
    let listener = UnixListener::bind(socket).ok()?;
    let (send, receive) = channel();
    let ctx = ctx.clone();
    std::thread::spawn(move || {
        for mut s in listener.incoming().flatten() {
            let Ok(paths) = hear(&s) else { continue };
            // the app is closing: the later start gets no answer, and goes on once this one is gone
            if send.send(paths).is_err() {
                return;
            }
            let _ = s.write_all(&[1]);
            use egui::ViewportCommand::*;
            ctx.send_viewport_cmd(Minimized(false));
            ctx.send_viewport_cmd(Focus);
            // some desktops don't let programs come to the front by themselves
            ctx.send_viewport_cmd(RequestUserAttention(egui::UserAttentionType::Informational));
            ctx.request_repaint();
        }
    });
    Some(receive)
}

#[test]
fn a_later_start_hands_its_drawings_over() {
    let dir = std::env::temp_dir().join(format!("excalidraw-rs-single-{}", crate::model::new_id()));
    std::fs::create_dir_all(&dir).unwrap();
    let at = dir.join("socket");
    assert!(hand_over(&at, &[]).is_err());
    std::fs::write(&at, "left behind").unwrap();
    let heard = open_ear(&egui::Context::default(), &at).unwrap();
    let odd = PathBuf::from(OsString::from_vec(b"/tmp/a \xff b.excalidraw".to_vec()));
    hand_over(&at, &[odd.clone(), "c.excalidraw".into()]).unwrap();
    assert_eq!(heard.recv().unwrap(), [odd, std::env::current_dir().unwrap().join("c.excalidraw")]);
    hand_over(&at, &[]).unwrap();
    assert!(heard.recv().unwrap().is_empty());
    // it's closing
    drop(heard);
    assert!(hand_over(&at, &[]).is_err());
    std::fs::remove_dir_all(dir).unwrap();
}
