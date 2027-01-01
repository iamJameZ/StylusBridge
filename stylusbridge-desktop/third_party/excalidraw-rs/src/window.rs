//! The window's frame is Windows' own, but without its title bar: the menu bar takes its place.
//! Borders, shadow, snapping and animations stay as they are everywhere.

use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering::Relaxed};
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow, ScreenToClient,
};
use windows_sys::Win32::System::Power::{
    ES_CONTINUOUS, ES_DISPLAY_REQUIRED, ES_SYSTEM_REQUIRED, SetThreadExecutionState,
};
use windows_sys::Win32::UI::Controls::WM_MOUSELEAVE;
use windows_sys::Win32::UI::HiDpi::{GetDpiForWindow, GetSystemMetricsForDpi};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{TME_LEAVE, TME_NONCLIENT, TRACKMOUSEEVENT, TrackMouseEvent};
use windows_sys::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

/// Where the maximise button is: left, top, right and bottom in pixels of the window.
/// Windows shows its layouts to snap to over it.
static BUTTON: [AtomicI32; 4] = [const { AtomicI32::new(0) }; 4];
static HOVERED: AtomicBool = AtomicBool::new(false);

pub fn place_maximize_button(r: egui::Rect, scale: f32) {
    for (a, v) in BUTTON.iter().zip([r.min.x, r.min.y, r.max.x, r.max.y]) {
        a.store((v * scale).round() as i32, Relaxed);
    }
}

/// Keeps the screen on while nobody touches the computer, as during a presentation.
pub fn stay_awake(on: bool) {
    let what = if on { ES_CONTINUOUS | ES_DISPLAY_REQUIRED | ES_SYSTEM_REQUIRED } else { ES_CONTINUOUS };
    // SAFETY: only takes a number
    unsafe { SetThreadExecutionState(what) };
}

/// The app doesn't hear of the mouse over that button.
pub fn maximize_hovered() -> bool {
    HOVERED.load(Relaxed)
}

/// Takes the title bar away. Returns whether that worked.
pub fn remove_title_bar(window: &impl HasWindowHandle, ctx: &egui::Context) -> bool {
    let Ok(RawWindowHandle::Win32(h)) = window.window_handle().map(|h| h.as_raw()) else { return false };
    let hwnd = h.hwnd.get() as HWND;
    // there's one window, which lasts as long as the program
    let ctx: &'static egui::Context = Box::leak(Box::new(ctx.clone()));
    // SAFETY: the window is alive and belongs to this thread, and `ctx` is never freed
    unsafe {
        if SetWindowSubclass(hwnd, Some(messages), 1, std::ptr::from_ref(ctx) as usize) == 0 {
            return false;
        }
        let same = SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE;
        SetWindowPos(hwnd, std::ptr::null_mut(), 0, 0, 0, 0, same);
    }
    true
}

/// Without borders it fills the screen, as while presenting.
unsafe fn has_borders(hwnd: HWND) -> bool {
    // SAFETY: only asks for a number
    unsafe { GetWindowLongW(hwnd, GWL_STYLE) as u32 & WS_THICKFRAME != 0 }
}

/// How thick the border to resize the window by is.
unsafe fn border(hwnd: HWND) -> i32 {
    // SAFETY: only asks for numbers
    unsafe {
        let dpi = GetDpiForWindow(hwnd);
        GetSystemMetricsForDpi(SM_CYSIZEFRAME, dpi) + GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi)
    }
}

unsafe extern "system" fn messages(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM, _: usize, data: usize) -> LRESULT {
    // SAFETY: Windows passes what each message is documented to have, and `data` is the
    // context that was leaked for this
    unsafe {
        let ctx = &*(data as *const egui::Context);
        let hover = |on: bool| {
            if HOVERED.swap(on, Relaxed) != on {
                ctx.request_repaint();
            }
        };
        match msg {
            WM_NCCALCSIZE if w != 0 && has_borders(hwnd) => {
                let r = &raw mut (*(l as *mut NCCALCSIZE_PARAMS)).rgrc[0];
                let top = (*r).top;
                let answer = DefSubclassProc(hwnd, msg, w, l);
                (*r).top = top;
                if IsZoomed(hwnd) != 0 {
                    // a maximised window's borders are off the screen
                    (*r).top += border(hwnd);
                    let mut m = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..std::mem::zeroed() };
                    if GetMonitorInfoW(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST), &mut m) != 0
                        && (*r).top <= m.rcMonitor.top
                        && (*r).bottom >= m.rcMonitor.bottom
                    {
                        // or a taskbar that hides itself wouldn't come back
                        (*r).bottom = m.rcMonitor.bottom - 2;
                    }
                }
                answer
            }
            WM_NCHITTEST => {
                let answer = DefSubclassProc(hwnd, msg, w, l);
                if answer != HTCLIENT as LRESULT || !has_borders(hwnd) {
                    return answer;
                }
                let mut p = POINT { x: l as i16 as i32, y: (l >> 16) as i16 as i32 };
                ScreenToClient(hwnd, &mut p);
                let b = BUTTON.each_ref().map(|v| v.load(Relaxed));
                if IsZoomed(hwnd) == 0 && p.y < border(hwnd) {
                    HTTOP as LRESULT
                } else if (b[0]..b[2]).contains(&p.x) && (b[1]..b[3]).contains(&p.y) {
                    HTMAXBUTTON as LRESULT
                } else {
                    answer
                }
            }
            WM_NCMOUSEMOVE => {
                hover(w as u32 == HTMAXBUTTON);
                let mut t = TRACKMOUSEEVENT {
                    cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE | TME_NONCLIENT,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                };
                TrackMouseEvent(&mut t);
                DefSubclassProc(hwnd, msg, w, l)
            }
            WM_NCMOUSELEAVE | WM_MOUSELEAVE | WM_MOUSEMOVE => {
                hover(false);
                DefSubclassProc(hwnd, msg, w, l)
            }
            // Windows would draw a button of its own
            WM_NCLBUTTONDOWN | WM_NCLBUTTONDBLCLK if w as u32 == HTMAXBUTTON => 0,
            WM_NCLBUTTONUP if w as u32 == HTMAXBUTTON => {
                let what = if IsZoomed(hwnd) != 0 { SC_RESTORE } else { SC_MAXIMIZE };
                PostMessageW(hwnd, WM_SYSCOMMAND, what as WPARAM, 0);
                0
            }
            WM_DPICHANGED => {
                // the library adds a title bar to the size
                let r: RECT = *(l as *const RECT);
                let answer = DefSubclassProc(hwnd, msg, w, l);
                let (width, height) = (r.right - r.left, r.bottom - r.top);
                SetWindowPos(hwnd, std::ptr::null_mut(), r.left, r.top, width, height, SWP_NOZORDER | SWP_NOACTIVATE);
                answer
            }
            _ => DefSubclassProc(hwnd, msg, w, l),
        }
    }
}
