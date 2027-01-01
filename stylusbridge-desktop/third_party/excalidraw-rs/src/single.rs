//! The app runs once: starting it again brings its window to the front, and opens
//! the drawings the second start was given there.

use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::ffi::OsString;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::ptr::null;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WAIT_ABANDONED, WAIT_OBJECT_0, WPARAM};
use windows_sys::Win32::System::DataExchange::COPYDATASTRUCT;
use windows_sys::Win32::System::Threading::{CreateMutexW, WaitForSingleObject};
use windows_sys::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
use windows_sys::Win32::UI::WindowsAndMessaging::*;
use windows_sys::core::BOOL;

/// Tells the message with the drawings from other programs' messages.
const DRAWINGS: usize = 0x4578_6344;
/// How long a start waits for a window that's just opening or closing.
const PATIENCE: Duration = Duration::from_secs(15);

/// What the running app is known by. Tests have folders, and so apps, of their own.
fn name(data_dir: Option<&Path>) -> Vec<u16> {
    let folder = data_dir.map(|d| d.to_string_lossy().to_lowercase()).unwrap_or_default();
    let name = format!("Local\\ExcalidrawRS-{:08x}", crc32fast::hash(folder.as_bytes()));
    name.encode_utf16().chain([0]).collect()
}

/// Becomes the running app, or goes to the one there is. Returns whether to go on starting.
pub fn is_first(data_dir: Option<&Path>, drawings: &[PathBuf]) -> bool {
    let name = name(data_dir);
    // SAFETY: the name ends with a zero. The handle is kept for as long as the program
    // runs; Windows lets go of it then, also after a crash
    let running = unsafe { CreateMutexW(null(), 0, name.as_ptr()) };
    if running.is_null() {
        return true;
    }
    let since = Instant::now();
    while since.elapsed() < PATIENCE {
        // SAFETY: the handle is valid
        if matches!(unsafe { WaitForSingleObject(running, 100) }, WAIT_OBJECT_0 | WAIT_ABANDONED) {
            return true;
        }
        if let Some(window) = find(&name)
            && hand_over(window, drawings)
        {
            return false;
        }
    }
    // it hangs: rather a second window than none
    true
}

struct Search<'a> {
    name: &'a [u16],
    found: HWND,
}

fn find(name: &[u16]) -> Option<HWND> {
    unsafe extern "system" fn each(window: HWND, search: LPARAM) -> BOOL {
        // SAFETY: it's the search below, which waits for this
        unsafe {
            let search = &mut *(search as *mut Search);
            if GetPropW(window, search.name.as_ptr()).is_null() {
                return 1;
            }
            search.found = window;
            0
        }
    }
    let mut search = Search { name, found: std::ptr::null_mut() };
    // SAFETY: `each` is only called until this returns
    unsafe { EnumWindows(Some(each), &raw mut search as LPARAM) };
    (!search.found.is_null()).then_some(search.found)
}

fn hand_over(window: HWND, drawings: &[PathBuf]) -> bool {
    // the other one may have been started in another folder
    let paths = drawings.iter().map(|p| std::path::absolute(p).unwrap_or(p.clone()));
    let text: Vec<u16> = paths.flat_map(|p| p.as_os_str().encode_wide().chain([0]).collect::<Vec<_>>()).collect();
    let data = COPYDATASTRUCT {
        dwData: DRAWINGS,
        cbData: size_of_val(&text[..]) as u32,
        lpData: text.as_ptr().cast_mut().cast(),
    };
    // SAFETY: Windows copies the text before this returns
    unsafe {
        let mut heard = 0;
        let flags = SMTO_ABORTIFHUNG | SMTO_BLOCK;
        let sent = SendMessageTimeoutW(window, WM_COPYDATA, 0, &raw const data as LPARAM, flags, 5000, &mut heard);
        if sent == 0 || heard == 0 {
            return false;
        }
        // only the program that the user just started may do this
        if IsIconic(window) != 0 {
            ShowWindow(window, SW_RESTORE);
        }
        // a dialog of Windows it may have open
        SetForegroundWindow(GetLastActivePopup(window));
    }
    true
}

struct Ear {
    ctx: egui::Context,
    send: Sender<Vec<PathBuf>>,
}

/// Has the window hear of later starts, and what they're to open.
pub fn listen(
    window: &impl HasWindowHandle,
    ctx: &egui::Context,
    data_dir: Option<&Path>,
) -> Option<Receiver<Vec<PathBuf>>> {
    let Ok(RawWindowHandle::Win32(h)) = window.window_handle().map(|h| h.as_raw()) else { return None };
    let hwnd = h.hwnd.get() as HWND;
    let (send, receive) = channel();
    // there's one window, which lasts as long as the program
    let ear: &'static Ear = Box::leak(Box::new(Ear { ctx: ctx.clone(), send }));
    // SAFETY: the window is alive and belongs to this thread, and `ear` is never freed
    unsafe {
        if SetWindowSubclass(hwnd, Some(messages), 2, std::ptr::from_ref(ear) as usize) == 0 {
            return None;
        }
        // now it can be found. The value only has to be something
        SetPropW(hwnd, name(data_dir).as_ptr(), hwnd);
    }
    Some(receive)
}

unsafe extern "system" fn messages(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM, _: usize, data: usize) -> LRESULT {
    // SAFETY: Windows passes what the message is documented to have, and `data` is the
    // ear that was leaked for this
    unsafe {
        if msg == WM_COPYDATA {
            let d = &*(l as *const COPYDATASTRUCT);
            if d.dwData == DRAWINGS {
                let bytes = match d.cbData {
                    0 => &[],
                    n => std::slice::from_raw_parts(d.lpData as *const u8, n as usize),
                };
                let text: Vec<u16> = bytes.as_chunks().0.iter().map(|b| u16::from_ne_bytes(*b)).collect();
                let paths = text.split(|c| *c == 0).filter(|p| !p.is_empty());
                let ear = &*(data as *const Ear);
                // when the app is closing, the later start goes on once this one is gone
                if ear.send.send(paths.map(|p| OsString::from_wide(p).into()).collect()).is_err() {
                    return 0;
                }
                ear.ctx.request_repaint();
                return 1;
            }
        }
        DefSubclassProc(hwnd, msg, w, l)
    }
}
