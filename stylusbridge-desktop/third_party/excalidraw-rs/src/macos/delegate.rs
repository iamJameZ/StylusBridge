//! What macOS tells an app that the window's library doesn't listen to: that it's to open files,
//! and that it's to quit. That library would quit at once, without asking about unsaved drawings.

use egui::{Context, ViewportCommand};
use objc2::runtime::{AnyObject, Imp, Sel};
use objc2::{MainThreadMarker, ffi, sel};
use objc2_app_kit::NSApplication;
use objc2_foundation::{NSArray, NSURL};
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};
use winit::event_loop::EventLoop;

static WINDOW: OnceLock<Context> = OnceLock::new();
static OPENED: Mutex<Vec<PathBuf>> = Mutex::new(vec![]);

/// The same as `eframe::run_native`, but listens before the app starts: that's when the file it's
/// started with comes.
pub fn run(name: &str, options: eframe::NativeOptions, start: eframe::AppCreator<'_>) -> eframe::Result {
    let events = EventLoop::<eframe::UserEvent>::with_user_event().build()?;
    listen();
    let mut app = eframe::create_native(name, options, start, &events);
    Ok(events.run_app(&mut app)?)
}

/// Has the window hear of it from now on.
pub fn connect(ctx: &Context) {
    let _ = WINDOW.set(ctx.clone());
}

/// The files to open since the last time.
pub fn opened() -> Vec<PathBuf> {
    std::mem::take(&mut *OPENED.lock().expect("not poisoned"))
}

/// Adds to the library's delegate what it leaves out.
fn listen() {
    let app = NSApplication::sharedApplication(MainThreadMarker::new().expect("this is the main thread"));
    let Some(delegate) = app.delegate() else { return };
    let object: &AnyObject = delegate.as_ref();
    let class = std::ptr::from_ref(object.class()).cast_mut();
    // SAFETY: the functions take and give what the types after them say, which is what AppKit
    // calls these methods with. If the library ever has its own, those stay
    unsafe {
        type Open = extern "C-unwind" fn(&AnyObject, Sel, &AnyObject, &NSArray<NSURL>);
        type Quit = extern "C-unwind" fn(&AnyObject, Sel, &AnyObject) -> usize;
        let open = std::mem::transmute::<Open, Imp>(open_urls);
        let quit = std::mem::transmute::<Quit, Imp>(should_terminate);
        ffi::class_addMethod(class, sel!(application:openURLs:), open, c"v@:@@".as_ptr());
        ffi::class_addMethod(class, sel!(applicationShouldTerminate:), quit, c"Q@:@".as_ptr());
    }
    // what a delegate can do is only looked at when it's set
    app.setDelegate(None);
    app.setDelegate(Some(&delegate));
}

extern "C-unwind" fn open_urls(_: &AnyObject, _: Sel, _: &AnyObject, urls: &NSArray<NSURL>) {
    OPENED.lock().expect("not poisoned").extend(urls.iter().filter_map(|u| u.to_file_path()));
    let Some(window) = WINDOW.get() else { return };
    window.send_viewport_cmd(ViewportCommand::Minimized(false));
    window.send_viewport_cmd(ViewportCommand::Focus);
    window.request_repaint();
}

/// Cmd+Q, and Quit in the Dock: the same as closing the window, which asks about unsaved drawings.
// Logging out is called off too, and works once the app has closed. For that to wait,
// answer NSTerminateLater, and then replyToApplicationShouldTerminate
extern "C-unwind" fn should_terminate(_: &AnyObject, _: Sel, _: &AnyObject) -> usize {
    const CANCEL: usize = 0;
    const NOW: usize = 1;
    let Some(window) = WINDOW.get() else { return NOW };
    window.send_viewport_cmd(ViewportCommand::Close);
    window.request_repaint();
    CANCEL
}
