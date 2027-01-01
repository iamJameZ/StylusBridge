//! On Linux the window has no frame of the desktop's: the menu bar takes the place of its title
//! bar, and its edges are ours to resize it by.

use egui::{Context, CursorIcon, Event, PointerButton, Pos2, ViewportCommand, viewport::ResizeDirection};
use raw_window_handle::HasWindowHandle;

/// How far from the edge it can be taken by, and how far from a corner that one.
const EDGE: f32 = 5.0;
const CORNER: f32 = 16.0;

pub fn place_maximize_button(_: egui::Rect, _: f32) {}

/// Full screen is enough for most desktops.
pub fn stay_awake(_: bool) {}

pub fn maximize_hovered() -> bool {
    false
}

/// Whether the title bar was taken away: the window is made without one.
pub fn remove_title_bar(_: &impl HasWindowHandle, _: &Context) -> bool {
    true
}

fn fills_the_screen(ctx: &Context) -> bool {
    ctx.input(|i| i.viewport().maximized == Some(true) || i.viewport().fullscreen == Some(true))
}

/// Which way the window is resized from there.
fn edge(ctx: &Context, p: Pos2) -> Option<ResizeDirection> {
    use ResizeDirection::*;
    let r = ctx.content_rect();
    if fills_the_screen(ctx) || !r.contains(p) || r.shrink(EDGE).contains(p) {
        return None;
    }
    let left = p.x < r.left() + CORNER;
    let right = p.x > r.right() - CORNER;
    let top = p.y < r.top() + CORNER;
    let bottom = p.y > r.bottom() - CORNER;
    Some(match (left, right, top, bottom) {
        (true, _, true, _) => NorthWest,
        (_, true, true, _) => NorthEast,
        (true, _, _, true) => SouthWest,
        (_, true, _, true) => SouthEast,
        (true, ..) => West,
        (_, true, ..) => East,
        (_, _, true, _) => North,
        _ => South,
    })
}

/// Pressing the button on an edge resizes the window, and does nothing else.
pub fn take_edges(ctx: &Context, input: &mut egui::RawInput) {
    input.events.retain(|e| {
        let Event::PointerButton { pos, button: PointerButton::Primary, pressed: true, .. } = e else { return true };
        let Some(way) = edge(ctx, *pos) else { return true };
        ctx.send_viewport_cmd(ViewportCommand::BeginResize(way));
        false
    });
}

/// Once the desktop moves the window, the app doesn't hear of the button going up.
pub fn let_go(ctx: &Context, input: &mut egui::RawInput) {
    if let Some(pos) = ctx.input(|i| i.pointer.latest_pos()) {
        let modifiers = egui::Modifiers::NONE;
        input.events.push(Event::PointerButton { pos, button: PointerButton::Primary, pressed: false, modifiers });
    }
}

/// The outline, and the mouse pointer over it.
pub fn show_edges(ctx: &Context) {
    use ResizeDirection::*;
    if fills_the_screen(ctx) {
        return;
    }
    let line = ctx.global_style().visuals.window_stroke;
    let layer = egui::LayerId::new(egui::Order::Tooltip, egui::Id::unique("window edges"));
    ctx.layer_painter(layer).rect_stroke(ctx.content_rect(), 0.0, line, egui::StrokeKind::Inside);
    let (at, down) = ctx.input(|i| (i.pointer.latest_pos(), i.pointer.any_down()));
    if let Some(way) = at.filter(|_| !down).and_then(|p| edge(ctx, p)) {
        ctx.set_cursor_icon(match way {
            North | South => CursorIcon::ResizeVertical,
            East | West => CursorIcon::ResizeHorizontal,
            NorthWest | SouthEast => CursorIcon::ResizeNwSe,
            NorthEast | SouthWest => CursorIcon::ResizeNeSw,
        });
    }
}

#[test]
fn the_edges_resize_the_window() {
    let ctx = Context::default();
    let press = |x: f32, y: f32| {
        let mut input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, egui::vec2(800.0, 600.0))),
            events: vec![Event::PointerButton {
                pos: Pos2::new(x, y),
                button: PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            }],
            ..Default::default()
        };
        take_edges(&ctx, &mut input);
        let left = input.events.len();
        let mut out = ctx.run_ui(input, |_| {});
        out.textures_delta.clear();
        let sent = out.viewport_output.values().flat_map(|v| v.commands.clone()).find_map(|c| match c {
            ViewportCommand::BeginResize(way) => Some(way),
            _ => None,
        });
        (left, sent)
    };
    press(400.0, 300.0); // it knows its size from now on
    assert_eq!(press(400.0, 300.0), (1, None));
    assert_eq!(press(400.0, 10.0), (1, None), "the menu bar isn't an edge");
    assert_eq!(press(400.0, 2.0), (0, Some(ResizeDirection::North)));
    assert_eq!(press(2.0, 300.0), (0, Some(ResizeDirection::West)));
    assert_eq!(press(798.0, 300.0), (0, Some(ResizeDirection::East)));
    assert_eq!(press(790.0, 598.0), (0, Some(ResizeDirection::SouthEast)));
    assert_eq!(press(2.0, 590.0), (0, Some(ResizeDirection::SouthWest)));
}
