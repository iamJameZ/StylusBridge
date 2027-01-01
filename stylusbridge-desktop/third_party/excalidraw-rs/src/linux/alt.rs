//! Xfce and others move a window by dragging it anywhere with Alt held, so the app would never
//! hear of it, though Alt draws from the middle. While the mouse is over the drawing, that
//! button is asked for first. With Wayland there's nothing to ask, and nothing is done.

use egui::{Context, Event, Modifiers, PointerButton, Pos2};
use raw_window_handle::{HasDisplayHandle, RawDisplayHandle};
use std::cell::RefCell;
use x11rb::connection::Connection;
use x11rb::protocol::xproto::{ButtonIndex, ConnectionExt, EventMask, GrabMode, KeyButMask, ModMask};
use x11rb::xcb_ffi::XCBConnection;

struct Desktop {
    x: XCBConnection,
    root: u32,
    ours: bool,
}

thread_local!(static DESKTOP: RefCell<Option<Desktop>> = const { RefCell::new(None) });

/// Uses the window's own connection, as only that one hears of the mouse then.
pub fn connect(display: &impl HasDisplayHandle) {
    let Ok(RawDisplayHandle::Xlib(d)) = display.display_handle().map(|d| d.as_raw()) else { return };
    let Some(display) = d.display else { return };
    let Ok(lib) = x11_dl::xlib_xcb::Xlib_xcb::open() else { return };
    // stays loaded as long as the program runs
    let lib = Box::leak(Box::new(lib));
    // SAFETY: the display is open until the program ends, and isn't closed from here
    let x = unsafe { XCBConnection::from_raw_xcb_connection((lib.XGetXCBConnection)(display.as_ptr().cast()), false) };
    let Ok(x) = x else { return };
    let Some(root) = x.setup().roots.get(d.screen as usize).map(|s| s.root) else { return };
    DESKTOP.set(Some(Desktop { x, root, ours: false }));
}

/// Whether dragging with Alt is for the app now.
pub fn claim(ours: bool) {
    DESKTOP.with_borrow_mut(|d| {
        let Some(d) = d.as_mut().filter(|d| d.ours != ours) else { return };
        d.ours = ours;
        // each combination counts on its own: with Shift, Ctrl, Caps Lock and Num Lock
        for more in 0..16 {
            let held = [ModMask::SHIFT, ModMask::CONTROL, ModMask::LOCK, ModMask::M2];
            let held = held.into_iter().enumerate().filter(|(i, _)| more >> i & 1 == 1);
            let keys = held.fold(ModMask::M1, |all, (_, k)| all | k);
            // on the whole screen, as the window's own is taken by the desktop; if another
            // program has that too, it stays that one's
            if ours {
                let events = EventMask::BUTTON_PRESS | EventMask::BUTTON_RELEASE | EventMask::POINTER_MOTION;
                let (go_on, left) = (GrabMode::ASYNC, ButtonIndex::M1);
                if let Ok(c) = d.x.grab_button(true, d.root, events, go_on, go_on, 0u32, 0u32, left, keys) {
                    c.ignore_error();
                }
            } else if let Ok(c) = d.x.ungrab_button(ButtonIndex::M1, d.root, keys) {
                c.ignore_error();
            }
        }
        let _ = d.x.flush();
    });
}

/// The button going down is told in a way the window's library doesn't listen to, unlike all
/// that comes after it. What it hears then is that the mouse is gone.
pub fn hear_press(ctx: &Context, input: &mut egui::RawInput) {
    let (down, last, keys) = ctx.input(|i| (i.pointer.primary_down(), i.pointer.latest_pos(), i.modifiers));
    if down {
        return;
    }
    add_press(input, last, keys, || {
        DESKTOP.with_borrow(|d| {
            let Some(d) = d.as_ref().filter(|d| d.ours) else { return false };
            let now = d.x.query_pointer(d.root).ok().and_then(|c| c.reply().ok());
            now.is_some_and(|p| p.mask.contains(KeyButMask::BUTTON1))
        })
    });
}

fn add_press(input: &mut egui::RawInput, last: Option<Pos2>, mut modifiers: Modifiers, held: impl FnOnce() -> bool) {
    for e in &input.events {
        match e {
            Event::ModifiersChanged(m) if m.alt => modifiers = *m,
            _ => {}
        }
    }
    if !modifiers.alt {
        return;
    }
    let left = |e: &Event| matches!(e, Event::PointerButton { button: PointerButton::Primary, .. });
    let (at, pos) = match input.events.iter().position(left) {
        // it went up, but never down
        Some(i) => match input.events[i] {
            Event::PointerButton { pos, pressed: false, .. } => (i, pos),
            _ => return,
        },
        None => {
            let mut at = last;
            let first = input.events.iter().position(|e| match e {
                Event::PointerGone => true,
                Event::PointerMoved(p) => {
                    at = at.or(Some(*p));
                    true
                }
                _ => false,
            });
            let (Some(i), Some(at)) = (first, at) else { return };
            if !held() {
                return;
            }
            input.events.retain(|e| *e != Event::PointerGone);
            (i, at)
        }
    };
    input.events.insert(at, Event::PointerButton { pos, button: PointerButton::Primary, pressed: true, modifiers });
}

#[test]
fn the_button_goes_down_before_it_moves_or_goes_up() {
    let button = |x: f32, pressed: bool| Event::PointerButton {
        pos: Pos2::new(x, 0.0),
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::ALT,
    };
    let moved = |x: f32| Event::PointerMoved(Pos2::new(x, 0.0));
    let with = |keys: Modifiers, events: &[Event], held: bool| {
        let mut input = egui::RawInput { events: events.to_vec(), ..Default::default() };
        add_press(&mut input, Some(Pos2::new(1.0, 0.0)), keys, || held);
        input.events
    };
    let after = |events: &[Event], held: bool| with(Modifiers::ALT, events, held);
    assert_eq!(after(&[moved(5.0)], true), [button(1.0, true), moved(5.0)]);
    assert_eq!(after(&[moved(5.0)], false), [moved(5.0)]);
    assert_eq!(after(&[Event::PointerGone], true), [button(1.0, true)]);
    assert_eq!(after(&[Event::PointerGone], false), [Event::PointerGone]);
    assert_eq!(after(&[button(1.0, false)], false), [button(1.0, true), button(1.0, false)]);
    // it was heard of
    assert_eq!(after(&[button(1.0, true), moved(5.0)], true), [button(1.0, true), moved(5.0)]);
    assert_eq!(after(&[], true), []);
    // only with Alt, which may only now go down
    assert_eq!(with(Modifiers::NONE, &[moved(5.0)], true), [moved(5.0)]);
    let alt = Event::ModifiersChanged(Modifiers::ALT);
    assert_eq!(
        with(Modifiers::NONE, &[alt.clone(), moved(5.0)], true),
        [alt, button(1.0, true), moved(5.0)]
    );
}
