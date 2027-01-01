//! On a Mac the window keeps the system's title bar, with its buttons and what they do.

use raw_window_handle::HasWindowHandle;
use std::process::{Child, Command};
use std::sync::Mutex;

pub fn place_maximize_button(_: egui::Rect, _: f32) {}

pub fn maximize_hovered() -> bool {
    false
}

/// Whether the title bar was taken away.
pub fn remove_title_bar(_: &impl HasWindowHandle, _: &egui::Context) -> bool {
    false
}

/// Keeps the screen from going dark, for presentations.
pub fn stay_awake(on: bool) {
    static KEEPER: Mutex<Option<Child>> = Mutex::new(None);
    let mut keeper = KEEPER.lock().expect("not poisoned");
    if let Some(mut k) = keeper.take() {
        let _ = k.kill();
        let _ = k.wait();
    }
    if on {
        // it ends with this program too, also after a crash
        let us = std::process::id().to_string();
        *keeper = Command::new("/usr/bin/caffeinate").args(["-d", "-w", &us]).spawn().ok();
    }
}
