//! Drives the real application with mouse and keyboard events, without a window.

use egui::{Event, Key, Modifiers, PointerButton, Pos2, pos2, vec2};
use egui_kittest::{Harness, kittest::{NodeT, Queryable}};
use excalidraw_rs::app::{App, Ask, Dialog, Next, Tool};
use excalidraw_rs::color;
use excalidraw_rs::connect::{Client, Connections, Status};
use excalidraw_rs::editor::{ArrowType, global_points};
use excalidraw_rs::geom::*;
use excalidraw_rs::lang::keys as shortcut;
use excalidraw_rs::model::*;
use excalidraw_rs::shape;
use std::path::PathBuf;

type H = Harness<'static, App>;

fn start_with(dir: Option<PathBuf>, open: Option<PathBuf>) -> H {
    let mut h = start_at_home(dir, open);
    if h.state().at_home() {
        h.state_mut().new_tab();
        h.run_steps(3);
    }
    h
}

fn start_at_home(dir: Option<PathBuf>, open: Option<PathBuf>) -> H {
    let mut h = Harness::builder()
        .with_size(vec2(1440.0, 800.0))
        .with_max_steps(30)
        .with_step_dt(1.0 / 60.0)
        .wgpu()
        .build_eframe(|cc| {
            let mut app = App::new(&cc.egui_ctx, dir, open);
            app.file_dialogs = false;
            app.own_title_bar = true;
            app
        });
    h.run_steps(3);
    h
}

fn leave(h: &mut H) {
    #[cfg(not(target_os = "linux"))]
    eframe::App::on_exit(h.state_mut());
    #[cfg(target_os = "linux")]
    eframe::App::on_exit(h.state_mut(), None);
}

fn start() -> H {
    start_with(None, None)
}

fn button(h: &mut H, pos: Pos2, button: PointerButton, pressed: bool, modifiers: Modifiers) {
    h.event(Event::ModifiersChanged(modifiers));
    h.event(Event::PointerButton { pos, button, pressed, modifiers });
    h.step();
    h.event(Event::ModifiersChanged(Modifiers::NONE));
}

fn click(h: &mut H, p: Pos2) {
    h.event(Event::PointerMoved(p));
    h.step();
    button(h, p, PointerButton::Primary, true, Modifiers::NONE);
    button(h, p, PointerButton::Primary, false, Modifiers::NONE);
}

fn drag_with(h: &mut H, path: &[Pos2], m: Modifiers) {
    h.event(Event::PointerMoved(path[0]));
    h.step();
    button(h, path[0], PointerButton::Primary, true, m);
    for w in path.windows(2) {
        for i in 1..=4 {
            h.event(Event::ModifiersChanged(m));
            h.event(Event::PointerMoved(w[0] + (w[1] - w[0]) * (i as f32 / 4.0)));
            h.step();
        }
    }
    button(h, path[path.len() - 1], PointerButton::Primary, false, m);
    h.step();
}

fn drag(h: &mut H, a: Pos2, b: Pos2) {
    drag_with(h, &[a, b], Modifiers::NONE);
}

fn key(h: &mut H, key: Key, m: Modifiers) {
    h.key_press_modifiers(m, key);
    h.run_steps(2);
}

fn press(h: &mut H, k: Key) {
    key(h, k, Modifiers::NONE);
}

fn write(h: &mut H, s: &str) {
    h.event(Event::Text(s.into()));
    h.run_steps(2);
}

/// Lets double-click detection forget about earlier clicks.
fn pause(h: &mut H) {
    h.run_steps(30);
}

fn els(h: &H) -> Vec<std::sync::Arc<Element>> {
    h.state().ed.elements().to_vec()
}

fn shot(h: &mut H, name: &str) -> image::RgbaImage {
    h.run_steps(3);
    // Windows' software renderer, which draws these, crashes when used from several threads
    static ONE_AT_A_TIME: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let img = {
        let _lock = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
        h.render().expect("renders")
    };
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR"));
    img.save(dir.join(format!("ui-{name}.png"))).unwrap();
    img
}

const CTRL: Modifiers = Modifiers::COMMAND;

#[test]
fn draw_select_move_undo() {
    let mut h = start();
    shot(&mut h, "empty");
    press(&mut h, Key::R);
    assert_eq!(h.state().tool, Tool::Rectangle);
    drag(&mut h, pos2(400.0, 200.0), pos2(600.0, 320.0));
    assert_eq!(h.state().tool, Tool::Select);
    let e = els(&h)[0].clone();
    assert_eq!((e.kind.clone(), e.x, e.y, e.width, e.height), (Kind::Rectangle, 400.0, 200.0, 200.0, 120.0));
    assert!(h.state().ed.selected.contains(&e.id));
    shot(&mut h, "rectangle");

    // by its edge, as it's hollow and not selected any more
    click(&mut h, pos2(900.0, 600.0));
    assert!(h.state().ed.selected.is_empty());
    pause(&mut h);
    drag(&mut h, pos2(480.0, 200.0), pos2(530.0, 260.0));
    assert_eq!((els(&h)[0].x, els(&h)[0].y), (450.0, 260.0));
    // by a handle: 6 pixels off the corner
    drag(&mut h, pos2(656.0, 386.0), pos2(706.0, 406.0));
    assert_eq!((els(&h)[0].width, els(&h)[0].height), (250.0, 140.0));

    key(&mut h, Key::Z, CTRL);
    assert_eq!(els(&h)[0].width, 200.0);
    key(&mut h, Key::Z, CTRL);
    assert_eq!(els(&h)[0].x, 400.0);
    key(&mut h, Key::Z, CTRL);
    assert!(els(&h).is_empty(), "each gesture is one step");
    key(&mut h, Key::Z, CTRL | Modifiers::SHIFT);
    assert_eq!(els(&h).len(), 1);
}

#[test]
fn escape_cancels_a_drag() {
    let mut h = start();
    press(&mut h, Key::R);
    drag(&mut h, pos2(400.0, 200.0), pos2(600.0, 320.0));
    pause(&mut h);
    button(&mut h, pos2(480.0, 200.0), PointerButton::Primary, true, Modifiers::NONE);
    h.event(Event::PointerMoved(pos2(500.0, 300.0)));
    h.run_steps(2);
    assert_eq!(els(&h)[0].x, 420.0);
    press(&mut h, Key::Escape);
    assert_eq!(els(&h)[0].x, 400.0);
    button(&mut h, pos2(500.0, 300.0), PointerButton::Primary, false, Modifiers::NONE);
    assert_eq!(els(&h)[0].x, 400.0);
}

#[test]
fn arrows_attach_and_labels_are_typed() {
    let mut h = start();
    press(&mut h, Key::R);
    drag(&mut h, pos2(350.0, 300.0), pos2(500.0, 400.0));
    press(&mut h, Key::O);
    drag(&mut h, pos2(800.0, 280.0), pos2(1000.0, 420.0));
    press(&mut h, Key::A);
    drag(&mut h, pos2(505.0, 350.0), pos2(796.0, 350.0));
    let arrow = els(&h)[2].clone();
    assert!(arrow.start_binding.is_some() && arrow.end_binding.is_some());

    pause(&mut h);
    let mid = pos2(425.0, 350.0);
    click(&mut h, mid);
    click(&mut h, mid);
    assert!(h.state().canvas.editing.is_some(), "double click edits the label");
    write(&mut h, "Hello");
    press(&mut h, Key::Enter);
    write(&mut h, "world");
    shot(&mut h, "typing");
    press(&mut h, Key::Escape);
    let label = els(&h).into_iter().find(|e| e.is_text()).unwrap();
    assert_eq!(label.source_text(), "Hello\nworld");
    assert_eq!(label.container_id.as_deref(), Some(els(&h)[0].id.as_str()));
    let c = shape::center(&label);
    assert!(dist(c, [425.0, 350.0]) < 1.0, "{c:?}");

    // Enter on a selected arrow labels it too
    pause(&mut h);
    click(&mut h, pos2(600.0, 350.0));
    press(&mut h, Key::Enter);
    write(&mut h, "calls");
    key(&mut h, Key::Enter, CTRL);
    assert_eq!(els(&h).iter().filter(|e| e.is_text()).count(), 2);

    // moving the ellipse takes the arrow's end along
    pause(&mut h);
    drag(&mut h, pos2(1000.0, 350.0), pos2(1000.0, 550.0));
    let arrow = els(&h).into_iter().find(|e| e.kind == Kind::Arrow).unwrap();
    let end = global_points(&arrow)[1];
    assert!(end[1] > 450.0, "{end:?}");
    shot(&mut h, "diagram");
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR"));
    std::fs::write(dir.join("diagram.excalidraw"), h.state().ed.scene.to_file()).unwrap();
    key(&mut h, Key::Z, CTRL);
    let arrow = els(&h).into_iter().find(|e| e.kind == Kind::Arrow).unwrap();
    assert!((global_points(&arrow)[1][1] - 350.0).abs() < 1.0);
}

#[test]
fn shapes_an_arrow_attaches_to_are_highlighted() {
    let mut h = start();
    press(&mut h, Key::O);
    drag(&mut h, pos2(350.0, 250.0), pos2(550.0, 400.0));
    press(&mut h, Key::D);
    drag(&mut h, pos2(850.0, 250.0), pos2(1050.0, 400.0));
    let (a, b) = (els(&h)[0].id.clone(), els(&h)[1].id.clone());
    let lit = |h: &H| h.state().highlighted(&h.ctx).into_iter().collect::<Vec<_>>();
    let one = |a: &String| vec![a.clone()];
    let both = |a: &String, b: &String| {
        let mut v = vec![a.clone(), b.clone()];
        v.sort();
        v
    };
    let hover = |h: &mut H, x: f32, y: f32| {
        h.event(Event::PointerMoved(pos2(x, y)));
        h.run_steps(2);
    };
    hover(&mut h, 560.0, 325.0);
    assert!(lit(&h).is_empty(), "only with the arrow tool");

    // before starting, near the shape and inside it, but not with Ctrl or a panel in between
    press(&mut h, Key::A);
    assert_eq!(lit(&h), one(&a));
    let img = shot(&mut h, "attach-hover");
    let blue = |img: &image::RgbaImage| img.pixels().filter(|p| p.0 == [106, 189, 252, 255]).count();
    assert!(blue(&img) > 300, "{}", blue(&img));
    hover(&mut h, 450.0, 325.0);
    assert_eq!(lit(&h), one(&a));
    h.event(Event::ModifiersChanged(CTRL));
    h.step();
    assert!(lit(&h).is_empty());
    h.event(Event::ModifiersChanged(Modifiers::NONE));
    hover(&mut h, 700.0, 600.0);
    assert!(lit(&h).is_empty());
    hover(&mut h, 600.0, 30.0);
    assert!(lit(&h).is_empty());

    // while drawing: the shape it starts from, then the one it gets to as well
    hover(&mut h, 555.0, 325.0);
    button(&mut h, pos2(555.0, 325.0), PointerButton::Primary, true, Modifiers::NONE);
    assert_eq!(lit(&h), one(&a));
    hover(&mut h, 700.0, 350.0);
    assert_eq!(lit(&h), one(&a));
    hover(&mut h, 845.0, 325.0);
    assert_eq!(lit(&h), both(&a, &b));
    shot(&mut h, "attach-both");
    button(&mut h, pos2(845.0, 325.0), PointerButton::Primary, false, Modifiers::NONE);
    h.step();
    assert!(lit(&h).is_empty(), "gone once it's drawn");
    let arrow = els(&h)[2].clone();
    assert_eq!(arrow.start_binding.as_ref().unwrap().element_id, a);
    assert_eq!(arrow.end_binding.as_ref().unwrap().element_id, b);

    // moving an end of a finished arrow
    pause(&mut h);
    let end = global_points(&arrow)[1];
    let end = pos2(end[0] as f32, end[1] as f32);
    hover(&mut h, end.x, end.y);
    button(&mut h, end, PointerButton::Primary, true, Modifiers::NONE);
    hover(&mut h, 700.0, 600.0);
    assert!(lit(&h).is_empty());
    hover(&mut h, 850.0, 320.0);
    assert_eq!(lit(&h), one(&b));
    button(&mut h, pos2(850.0, 320.0), PointerButton::Primary, false, Modifiers::NONE);

    // point by point
    press(&mut h, Key::A);
    pause(&mut h);
    click(&mut h, pos2(560.0, 325.0));
    assert_eq!(lit(&h), one(&a));
    hover(&mut h, 700.0, 500.0);
    assert_eq!(lit(&h), one(&a));
    click(&mut h, pos2(700.0, 500.0));
    hover(&mut h, 950.0, 405.0);
    assert_eq!(lit(&h), both(&a, &b));
}

#[test]
fn the_shape_a_text_goes_in_is_highlighted() {
    let mut h = start();
    press(&mut h, Key::R);
    drag(&mut h, pos2(400.0, 250.0), pos2(700.0, 430.0));
    let shape = els(&h)[0].id.clone();
    let lit = |h: &H| h.state().highlighted(&h.ctx).into_iter().collect::<Vec<_>>();
    let hover = |h: &mut H, x: f32, y: f32| {
        h.event(Event::PointerMoved(pos2(x, y)));
        h.run_steps(2);
    };
    hover(&mut h, 550.0, 340.0);
    assert!(lit(&h).is_empty(), "only with the text tool");
    press(&mut h, Key::T);
    assert_eq!(lit(&h), vec![shape.clone()]);
    shot(&mut h, "text-hover");

    // wherever the mouse is, a click does what the highlight says
    for (x, y) in [(550.0, 340.0), (530.0, 325.0), (510.0, 320.0), (420.0, 270.0), (405.0, 340.0), (800.0, 340.0)] {
        for m in [Modifiers::NONE, CTRL] {
            if h.state().tool != Tool::Text {
                press(&mut h, Key::T);
            }
            pause(&mut h);
            hover(&mut h, x, y);
            h.event(Event::ModifiersChanged(m));
            h.step();
            let inside = lit(&h) == [shape.as_str()];
            assert_eq!(inside, m == Modifiers::NONE && x > 520.0 && x < 600.0, "{x} {y} {m:?}");
            button(&mut h, pos2(x, y), PointerButton::Primary, true, m);
            button(&mut h, pos2(x, y), PointerButton::Primary, false, m);
            let id = h.state().canvas.editing.as_ref().unwrap().id.clone();
            let container = h.state().ed.get(&id).unwrap().container_id.clone();
            assert_eq!(container.is_some(), inside, "{x} {y} {m:?}");
            assert!(lit(&h).is_empty(), "not while typing");
            press(&mut h, Key::Escape);
            assert_eq!(els(&h).len(), 1, "nothing was typed");
        }
    }

    // a text there is already gets a box
    press(&mut h, Key::T);
    pause(&mut h);
    click(&mut h, pos2(800.0, 340.0));
    write(&mut h, "some text");
    press(&mut h, Key::Escape);
    let text = els(&h)[1].clone();
    press(&mut h, Key::T);
    let c = shape::center(&text);
    hover(&mut h, c[0] as f32, c[1] as f32);
    assert_eq!(lit(&h), vec![text.id.clone()]);
    shot(&mut h, "text-edit");
}

/// The text cursor's place on screen.
fn cursor(h: &mut H) -> Pos2 {
    h.step();
    h.output().platform_output.ime.expect("text is being edited").cursor_rect.center()
}

#[test]
fn spaces_show_as_soon_as_they_are_typed() {
    for align in ["left", "center", "right"] {
        for label in [false, true] {
            let mut h = start();
            h.state_mut().ed.style.align = align.into();
            if label {
                press(&mut h, Key::R);
                drag(&mut h, pos2(400.0, 300.0), pos2(700.0, 400.0));
                press(&mut h, Key::Enter);
                let id = h.state().canvas.editing.as_ref().unwrap().id.clone();
                h.state_mut().ed.edit(&id, |e| e.text_align = Some(align.into()));
            } else {
                press(&mut h, Key::T);
                click(&mut h, pos2(500.0, 300.0));
            }
            write(&mut h, "ab");
            let text = |h: &H| h.state().canvas.editing.as_ref().unwrap().text.clone();
            // where the text starts: it moves as well unless it's aligned left
            let start = |h: &mut H| {
                press(h, Key::Home);
                let x = cursor(h).x;
                press(h, Key::End);
                x
            };
            let mut width = cursor(&mut h).x - start(&mut h);
            for (typed, i) in ["ab ", "ab  "].iter().zip(1..) {
                write(&mut h, " ");
                assert_eq!(text(&h), *typed);
                let now = cursor(&mut h).x - start(&mut h);
                assert!(now > width + 3.0, "{align}, label {label}, space {i}: {width} to {now}");
                width = now;
            }
            write(&mut h, "c");
            assert_eq!(text(&h), "ab  c");
            press(&mut h, Key::Escape);
            assert_eq!(els(&h).last().unwrap().source_text(), "ab  c");
        }
    }
}

#[test]
fn lines_by_clicking() {
    let mut h = start();
    press(&mut h, Key::L);
    for p in [pos2(400.0, 300.0), pos2(500.0, 200.0), pos2(600.0, 300.0)] {
        click(&mut h, p);
    }
    assert_eq!(els(&h).len(), 1);
    click(&mut h, pos2(401.0, 301.0));
    h.run_steps(2);
    let e = els(&h)[0].clone();
    assert_eq!(e.points, vec![[0.0, 0.0], [100.0, -100.0], [200.0, 0.0], [0.0, 0.0]], "closed");
    assert_eq!(h.state().tool, Tool::Select);
    // and ended by Escape while open
    press(&mut h, Key::A);
    pause(&mut h);
    click(&mut h, pos2(400.0, 500.0));
    click(&mut h, pos2(500.0, 600.0));
    click(&mut h, pos2(600.0, 500.0));
    h.event(Event::PointerMoved(pos2(700.0, 700.0)));
    h.step();
    press(&mut h, Key::Escape);
    assert_eq!(els(&h)[1].points.len(), 3);
    assert_eq!(h.state().tool, Tool::Select);
    shot(&mut h, "lines");
}

#[test]
fn freehand_eraser_and_marquee() {
    let mut h = start();
    press(&mut h, Key::P);
    drag_with(&mut h, &[pos2(400.0, 300.0), pos2(450.0, 250.0), pos2(500.0, 320.0)], Modifiers::NONE);
    drag_with(&mut h, &[pos2(400.0, 500.0), pos2(450.0, 450.0), pos2(500.0, 520.0)], Modifiers::NONE);
    assert_eq!(els(&h).len(), 2);
    assert_eq!(h.state().tool, Tool::Draw, "stays active");
    press(&mut h, Key::V);
    drag(&mut h, pos2(380.0, 200.0), pos2(550.0, 350.0));
    assert_eq!(h.state().ed.selected.len(), 1);
    press(&mut h, Key::E);
    // a circle is where the mouse is, dark in dark mode; right of it is the arrow of the tests
    for (dark, name) in [(false, "eraser"), (true, "eraser-dark")] {
        h.state_mut().prefs.dark = dark;
        h.event(egui::Event::PointerMoved(pos2(600.0, 400.0)));
        let img = shot(&mut h, name);
        assert_eq!(h.output().platform_output.cursor_icon, egui::CursorIcon::None);
        let (inside, edge) = (img.get_pixel(597, 399)[0], img.get_pixel(594, 399)[0]);
        assert!(if dark { inside < 20 && edge > 120 } else { inside > 235 && edge < 135 }, "{inside} {edge}");
    }
    h.state_mut().prefs.dark = false;
    drag(&mut h, pos2(450.0, 200.0), pos2(450.0, 700.0));
    assert!(els(&h).is_empty());
    key(&mut h, Key::Z, CTRL);
    assert_eq!(els(&h).len(), 2);
    assert_eq!(h.state().tool, Tool::Eraser, "undoing keeps it");
}

/// What the page of general preferences sets, and that it's there after a restart.
#[test]
fn general_preferences() {
    let dir = test_dir("general");
    let mut h = start_with(Some(dir.clone()), None);
    let general = |h: &mut H| {
        key(h, Key::Comma, CTRL);
        h.get_by_label("General").click();
        h.run_steps(3);
    };
    for x in [300.0, 500.0] {
        press(&mut h, Key::R);
        drag(&mut h, pos2(x, 300.0), pos2(x + 100.0, 400.0));
    }
    let boxed = |h: &mut H| {
        press(h, Key::V);
        pause(h);
        drag(h, pos2(280.0, 280.0), pos2(550.0, 450.0));
        h.state().ed.selected.len()
    };
    assert_eq!(boxed(&mut h), 1, "only what's inside");
    general(&mut h);
    shot(&mut h, "prefs-general");
    h.get_by_label("Overlap").click();
    h.run_steps(2);
    h.get_by_label("Keep selected tool active by default").click();
    h.run_steps(2);
    assert!(h.state().keep_tool);
    // the colour of the laser, from all of them
    h.get_by_label("laser palette").click();
    h.run_steps(3);
    assert!(h.query_by_label("transparent").is_none());
    shot(&mut h, "prefs-laser-color");
    h.get_by_label("#2f9e44").click();
    h.run_steps(3);
    press(&mut h, Key::Escape);
    h.state_mut().prefs.laser_time = Some(3.0);
    if h.state().dialog.is_some() {
        h.get_by_label("Close").click();
        h.run_steps(3);
    }
    assert_eq!(boxed(&mut h), 2, "also what's touched");
    press(&mut h, Key::K);
    drag(&mut h, pos2(400.0, 500.0), pos2(700.0, 620.0));
    let green = |img: &image::RgbaImage| img.pixels().filter(|p| p.0 == [0x2f, 0x9e, 0x44, 255]).count();
    h.run_steps(90);
    let img = shot(&mut h, "laser-green");
    assert!(green(&img) > 200, "still there after a second: {}", green(&img));
    h.run_steps(120);
    let img = shot(&mut h, "laser-green-gone");
    assert!(green(&img) < 80, "{}", green(&img));
    drop(h);

    let h = start_with(Some(dir.clone()), None);
    let app = h.state();
    assert!(app.keep_tool && app.prefs.select_touched && app.prefs.laser_color() == "#2f9e44");
    drop(h);
    std::fs::remove_dir_all(&dir).unwrap();
}

/// The panels are where the toolbar leaves room, and everything still works there.
#[test]
fn the_toolbar_can_be_elsewhere() {
    use excalidraw_rs::app::Toolbar;
    let dir = test_dir("toolbar");
    let mut h = start_with(Some(dir.clone()), None);
    h.state_mut().prefs.side_pinned = true;
    for (label, place) in [("Right", Toolbar::Right), ("Top (legacy)", Toolbar::Top), ("Left", Toolbar::Left)] {
        key(&mut h, Key::Comma, CTRL);
        h.get_by_label(label).click();
        h.run_steps(3);
        assert_eq!(h.state().prefs.toolbar, place);
        shot(&mut h, &format!("prefs-toolbar-{place:?}"));
        h.get_by_label("Close").click();
        h.run_steps(3);
        press(&mut h, Key::R);
        drag(&mut h, pos2(500.0, 300.0), pos2(700.0, 420.0));
        assert!(!h.state().ed.selected.is_empty());
        let stroke = h.get_by_label("Stroke").rect();
        let lock = h.get_by_label_contains("Keep selected tool active after drawing").rect();
        let zoom = h.get_by_label(&shortcut("Zoom out (Ctrl+-)")).rect();
        assert_eq!(stroke.left() > 700.0, place == Toolbar::Left, "{place:?}: {stroke:?}");
        match place {
            Toolbar::Left => assert!(lock.right() < 40.0 && zoom.left() > 40.0),
            Toolbar::Right => assert!(lock.left() > 1400.0 && zoom.left() > 1000.0 && zoom.right() < 1400.0),
            Toolbar::Top => assert!(lock.left() > 300.0 && lock.top() > 64.0 && lock.bottom() < 120.0, "{lock:?}"),
        }
        h.state_mut().prefs.minimap = true;
        shot(&mut h, &format!("toolbar-{place:?}"));
        // the panel is at the other side, and what's there goes beside it
        h.state_mut().open_side(Some(excalidraw_rs::side::Side::Library));
        h.run_steps(3);
        shot(&mut h, &format!("toolbar-{place:?}-library"));
        let close = h.get_by_label("Close").rect();
        assert_eq!(close.right() < 264.0, place == Toolbar::Right, "{close:?}");
        let stroke = h.get_by_label("Stroke").rect();
        match place {
            Toolbar::Left => assert!(stroke.right() < 1440.0 - 264.0, "{stroke:?}"),
            Toolbar::Right => assert!(stroke.left() > 264.0, "{stroke:?}"),
            Toolbar::Top => assert!(stroke.left() < 60.0, "{stroke:?}"),
        }
        // not pinned, a click in it leaves it open, and one outside of it closes it
        h.state_mut().prefs.side_pinned = false;
        h.run_steps(3);
        shot(&mut h, &format!("toolbar-{place:?}-library-loose"));
        let near = if place == Toolbar::Right { 130.0 } else { close.right() - 130.0 };
        click(&mut h, pos2(near, 500.0));
        assert!(h.state().library.open, "{place:?}");
        pause(&mut h);
        press(&mut h, Key::V);
        click(&mut h, pos2(720.0, 600.0));
        assert!(!h.state().library.open, "{place:?}");
        h.state_mut().prefs.side_pinned = true;
        // so are the tabs, the first in the corner, each with its cross at the other side
        key(&mut h, Key::N, CTRL);
        h.run_steps(3);
        shot(&mut h, &format!("toolbar-{place:?}-tabs"));
        let tabs: Vec<_> = h.get_all_by_role(egui::accesskit::Role::Tab).map(|t| t.rect()).collect();
        let new = h.get_by_label(&shortcut("New (Ctrl+N)")).rect();
        let crosses: Vec<_> = h.get_all_by_label_contains("Close Untitled").map(|t| t.rect()).collect();
        assert_eq!((tabs.len(), crosses.len()), (2, 2));
        let right = place == Toolbar::Right;
        if right {
            assert!((tabs[1].right() - 1400.0).abs() < 2.0 && new.right() < tabs[0].left() && new.left() > 1000.0, "{tabs:?} {new:?}");
        } else {
            assert!(tabs[0].left() < 45.0 && new.left() > tabs[1].right(), "{tabs:?} {new:?}");
        }
        assert!(tabs.iter().all(|t| crosses.iter().any(|c| t.contains_rect(*c) && (c.center().x < t.center().x) == right)));
        // the other one is shown by a click, and the new one closed with its cross
        let (old, last) = if right { (tabs[1], tabs[0]) } else { (tabs[0], tabs[1]) };
        assert_eq!(h.state().front_tab(), 1);
        click(&mut h, old.center());
        assert_eq!(h.state().front_tab(), 0);
        pause(&mut h);
        click(&mut h, crosses.iter().find(|c| last.contains_rect(**c)).unwrap().center());
        assert_eq!(h.state().tab_count(), 1);
        pause(&mut h);
        // many are scrolled, to the one that's shown
        for _ in 0..25 {
            h.state_mut().new_tab();
        }
        h.run_steps(20);
        shot(&mut h, &format!("toolbar-{place:?}-many-tabs"));
        let shown = |h: &H| {
            let tabs: Vec<_> = h.get_all_by_role(egui::accesskit::Role::Tab).map(|t| t.rect()).collect();
            let front = h.state().front_tab();
            let front = tabs[if right { tabs.len() - 1 - front } else { front }];
            front.left() > -1.0 && front.right() < 1441.0
        };
        assert!(shown(&h) && h.get_by_label(&shortcut("New (Ctrl+N)")).rect().right() < 1440.0 && h.get_by_label(&shortcut("New (Ctrl+N)")).rect().left() > 0.0);
        while h.state().tab_count() > 1 {
            let last = h.state().tab_count() - 1;
            let ctx = h.ctx.clone();
            h.state_mut().close_tab(&ctx, last);
        }
        h.run_steps(20);
        assert!(shown(&h));
        // zen mode's button isn't on anything
        h.state_mut().prefs.zen = true;
        shot(&mut h, &format!("toolbar-{place:?}-zen"));
        let (exit, zoom) = (h.get_by_label("Exit zen mode").rect(), h.get_by_label(&shortcut("Zoom out (Ctrl+-)")).rect());
        assert!((exit.center().x - zoom.center().x).abs() > 700.0);
        h.state_mut().prefs.zen = false;
        h.run_steps(2);
        // its tools work
        h.get_by_label("Ellipse (O or 4)").click();
        h.run_steps(2);
        assert_eq!(h.state().tool, Tool::Ellipse);
        h.state_mut().prefs.minimap = false;
        // everything fits into the smallest window
        h.set_size(vec2(680.0, 420.0));
        h.run_steps(4);
        shot(&mut h, &format!("toolbar-{place:?}-small"));
        let r = h.get_by_label_contains("Text to diagram (").rect();
        assert!(r.left() > 0.0 && r.right() < 680.0 && r.bottom() < 420.0, "{place:?}: {r:?}");
        h.set_size(vec2(1440.0, 800.0));
        h.run_steps(4);
        press(&mut h, Key::V);
        key(&mut h, Key::A, CTRL);
        press(&mut h, Key::Delete);
    }
    drop(h);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn copy_paste_duplicate() {
    let mut h = start();
    press(&mut h, Key::D);
    drag(&mut h, pos2(400.0, 200.0), pos2(500.0, 300.0));
    h.event(Event::Copy);
    h.step();
    let copied = h.output().platform_output.commands.iter().find_map(|c| match c {
        egui::OutputCommand::CopyText(s) => Some(s.clone()),
        _ => None,
    });
    let copied = copied.expect("something was copied");
    assert!(copied.contains("excalidraw/clipboard"));
    h.event(Event::PointerMoved(pos2(800.0, 500.0)));
    h.event(Event::Paste(copied));
    h.run_steps(2);
    let c = shape::center(&els(&h)[1]);
    assert!(dist(c, [800.0, 500.0]) < 0.01, "pasted at the mouse: {c:?}");
    h.event(Event::Paste("plain text".into()));
    h.run_steps(2);
    assert_eq!(els(&h)[2].source_text(), "plain text");
    // Alt+drag leaves a copy behind
    pause(&mut h);
    click(&mut h, pos2(425.0, 225.0));
    pause(&mut h);
    drag_with(&mut h, &[pos2(425.0, 225.0), pos2(425.0, 625.0)], Modifiers::ALT);
    assert_eq!(els(&h).len(), 4);
    let mut img = image::RgbaImage::new(40, 20);
    img.pixels_mut().for_each(|p| *p = image::Rgba([200, 30, 30, 255]));
    let img = egui::ColorImage::from_rgba_unmultiplied([40, 20], &img);
    h.event(Event::PasteImage(img.into()));
    h.run_steps(2);
    let e = els(&h)[4].clone();
    assert_eq!((e.kind.clone(), e.width, e.height), (Kind::Image, 40.0, 20.0));
}

#[test]
fn panels_change_properties() {
    let mut h = start();
    h.get_by_label("Rectangle (R or 2)").click();
    h.run_steps(2);
    assert_eq!(h.state().tool, Tool::Rectangle);
    drag(&mut h, pos2(500.0, 200.0), pos2(700.0, 400.0));
    h.run_steps(3);
    h.get_by_label("background #ffc9c9").click();
    h.run_steps(3);
    assert_eq!(els(&h)[0].background_color, "#ffc9c9");
    h.get_by_label("Hachure").click();
    h.run_steps(2);
    h.get_by_label("Dashed").click();
    h.run_steps(2);
    h.get_by_label("Bold").click();
    h.run_steps(2);
    let e = els(&h)[0].clone();
    assert_eq!((e.fill_style.as_str(), e.stroke_style.as_str(), e.stroke_width), ("hachure", "dashed", 4.0));
    let img = shot(&mut h, "properties");
    let red = img.enumerate_pixels().filter(|(x, y, p)| {
        (505..695).contains(x) && (205..395).contains(y) && p.0[0] > 240 && p.0[1] < 215
    });
    assert!(red.count() > 3000, "the fill shows");
    // the next one looks the same
    press(&mut h, Key::O);
    drag(&mut h, pos2(800.0, 200.0), pos2(900.0, 300.0));
    assert_eq!(els(&h)[1].fill_style, "hachure");
    key(&mut h, Key::D, Modifiers::ALT | Modifiers::SHIFT);
    key(&mut h, Key::A, CTRL);
    shot(&mut h, "dark");
    assert!(h.state().prefs.dark);
}

#[test]
fn zooming_keeps_the_point_under_the_mouse() {
    let mut h = start();
    press(&mut h, Key::R);
    drag(&mut h, pos2(400.0, 200.0), pos2(600.0, 320.0));
    let at = pos2(600.0, 320.0);
    h.event(Event::PointerMoved(at));
    let before = h.state().canvas.to_scene(at);
    h.event(Event::Zoom(2.0));
    h.run_steps(3);
    assert!((h.state().canvas.zoom - 2.0).abs() < 1e-6);
    assert!(dist(before, h.state().canvas.to_scene(at)) < 1e-3);
    shot(&mut h, "zoomed");
    // panning and moving use the pictures there are
    let count = h.state().canvas.rasterized;
    button(&mut h, at, PointerButton::Middle, true, Modifiers::NONE);
    h.event(Event::PointerMoved(pos2(650.0, 350.0)));
    h.step();
    button(&mut h, pos2(650.0, 350.0), PointerButton::Middle, false, Modifiers::NONE);
    h.run_steps(3);
    assert!(dist(before, h.state().canvas.to_scene(pos2(650.0, 350.0))) < 1e-3);
    assert_eq!(h.state().canvas.rasterized, count);
    key(&mut h, Key::Num0, CTRL);
    assert_eq!(h.state().canvas.zoom, 1.0);
}

#[test]
fn files_are_saved_opened_and_recovered() {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("files-{}", new_id()));
    std::fs::create_dir_all(&dir).unwrap();
    let data = dir.join("data");
    let file = dir.join("a drawing.excalidraw");

    let mut h = start_with(Some(data.clone()), None);
    press(&mut h, Key::O);
    drag(&mut h, pos2(400.0, 200.0), pos2(600.0, 320.0));
    assert!(h.state().ed.is_dirty());
    let ctx = h.ctx.clone();
    assert!(h.state_mut().save_path(&ctx, &file));
    assert!(!h.state().ed.is_dirty());
    // closing with changes asks first
    press(&mut h, Key::Delete);
    key(&mut h, Key::W, CTRL);
    assert!(matches!(h.state().dialog, Some(Dialog::Unsaved(_))));
    shot(&mut h, "unsaved");
    h.get_by_label("Cancel").click();
    h.run_steps(3);
    assert!(h.state().dialog.is_none());
    key(&mut h, Key::W, CTRL);
    h.get_by_label("Save").click();
    h.run_steps(3);
    assert!(h.state().dialog.is_none() && h.state().path.is_none() && els(&h).is_empty());
    assert!(Scene::parse(&std::fs::read_to_string(&file).unwrap()).unwrap().elements.is_empty());

    // unsaved work survives a crash: no on_exit is run
    assert!(h.state().at_home());
    key(&mut h, Key::N, CTRL);
    press(&mut h, Key::R);
    drag(&mut h, pos2(400.0, 200.0), pos2(600.0, 320.0));
    h.run_steps(300);
    // a second instance leaves the first one's work alone
    let second = start_with(Some(data.clone()), None);
    assert!(els(&second).is_empty());
    drop(second);
    drop(h);
    // opening a file first doesn't lose it either
    let mut other = start_with(Some(data.clone()), Some(file.clone()));
    assert!(els(&other).is_empty());
    leave(&mut other);
    drop(other);
    let mut third = start_with(Some(data.clone()), None);
    assert_eq!(els(&third).len(), 1);
    assert!(third.state().ed.is_dirty());
    leave(&mut third);
    assert!(std::fs::read_dir(data.join("recovery")).unwrap().flatten().all(|f| {
        f.path().extension().is_some_and(|e| e == "lock")
    }));
    let fourth = start_with(Some(data), Some(dir.join("missing.excalidraw")));
    assert!(fourth.state().toast.as_ref().unwrap().0.contains("Couldn't open"));
    drop(fourth);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_file_that_cant_be_saved_can_be_tried_again() {
    let dir = test_dir("cant-save");
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("plan.excalidraw");
    // it's written beside it first, and that's in the way
    let obstacle = dir.join("plan.excalidraw.tmp");
    let mut h = start_with(Some(dir.join("data")), None);
    let ctx = h.ctx.clone();
    draw_box(&mut h, pos2(400.0, 200.0), "");
    assert!(h.state_mut().save_path(&ctx, &file));
    press(&mut h, Key::Delete);
    std::fs::create_dir_all(&obstacle).unwrap();

    // it says so, and the drawing is still there
    key(&mut h, Key::S, CTRL);
    h.run_steps(3);
    assert!(matches!(h.state().dialog, Some(Dialog::CantSave { blocked: false, .. })));
    shot(&mut h, "cant-save");
    offers(&h, &["The file wasn't saved", "Try again", "Save somewhere else..."], &["Open the Windows setting"]);
    h.get_by_label("Cancel").click();
    h.run_steps(3);
    assert!(h.state().dialog.is_none() && h.state().ed.is_dirty());

    // giving up doesn't close the drawing that was to be saved for it
    key(&mut h, Key::W, CTRL);
    h.get_by_label("Save").click();
    h.run_steps(3);
    press(&mut h, Key::Escape);
    h.run_steps(3);
    assert!(h.state().dialog.is_none() && h.state().ed.is_dirty() && !h.state().at_home());
    key(&mut h, Key::S, CTRL);
    h.run_steps(3);
    h.get_by_label("Try again").click();
    h.run_steps(3);
    assert!(matches!(h.state().dialog, Some(Dialog::CantSave { .. })), "nothing has changed");
    h.get_by_label("Cancel").click();
    h.run_steps(3);

    // once it works, it goes on with that
    key(&mut h, Key::W, CTRL);
    h.get_by_label("Save").click();
    h.run_steps(3);
    std::fs::remove_dir(&obstacle).unwrap();
    h.get_by_label("Try again").click();
    h.run_steps(3);
    assert!(h.state().dialog.is_none() && h.state().at_home());
    assert!(Scene::parse(&std::fs::read_to_string(&file).unwrap()).unwrap().elements.is_empty());

    // what was open before it is there again
    key(&mut h, Key::N, CTRL);
    draw_box(&mut h, pos2(400.0, 200.0), "");
    let error = || std::io::Error::from_raw_os_error(2);
    for name in ["Cancel", "Save somewhere else..."] {
        h.state_mut().open_export();
        h.run_steps(3);
        h.state_mut().cant_save(Ask::ExportPng, &dir.join("plan.png"), &error());
        h.run_steps(3);
        h.get_by_label(name).click();
        h.run_steps(2);
        assert!(matches!(h.state().dialog, Some(Dialog::Export { .. })), "{name}");
    }
    drop(h);
    std::fs::remove_dir_all(&dir).unwrap();
}

/// Windows says there's no such file if it keeps an app out of a folder.
#[test]
fn a_save_that_windows_stops_is_explained() {
    use excalidraw_rs::app::is_blocked;
    let dir = test_dir("blocked");
    std::fs::create_dir_all(&dir).unwrap();
    let error = |code| std::io::Error::from_raw_os_error(code);
    assert_eq!(is_blocked(&dir.join("a.png"), &error(2)), cfg!(windows));
    assert!(!is_blocked(&dir.join("a.png"), &error(5)) && !is_blocked(&dir.join("missing/a.png"), &error(2)));
    std::fs::remove_dir_all(&dir).unwrap();

    let mut h = start();
    system_fonts(&h);
    draw_box(&mut h, pos2(400.0, 200.0), "");
    let path = PathBuf::from("Documents").join("plan.excalidraw");
    let blocked = Dialog::CantSave { ask: Ask::SaveAs, path, reason: String::new(), blocked: true, under: None };
    h.state_mut().dialog = Some(blocked);
    h.run_steps(3);
    assert!(h.query_by_label_contains("save in “Documents”").is_some());
    offers(&h, &["Open the Windows setting", "Try again", "Save somewhere else...", "Cancel"], &[]);
    shot(&mut h, "blocked");
    h.state_mut().prefs.dark = true;
    shot(&mut h, "blocked-dark");
    for code in ["de-DE", "ru-RU", "he-IL", "ja-JP", "hu-HU"] {
        excalidraw_rs::lang::set(code);
        shot(&mut h, &format!("blocked-{code}"));
    }
}

#[test]
fn the_menus_at_the_top_look_alike() {
    let dir = test_dir("menus");
    std::fs::create_dir_all(&dir).unwrap();
    let mut h = start_with(Some(dir.join("data")), None);
    let ctx = h.ctx.clone();
    for name in ["plan", "a drawing with quite a long name to see where it ends"] {
        assert!(h.state_mut().save_path(&ctx, &dir.join(format!("{name}.excalidraw"))));
    }
    h.state_mut().prefs.grid = true;
    let ticked = |h: &mut H, name: &str, file: &str| {
        let r = h.get_by_label(name).rect();
        let img = shot(h, file);
        // the purple of the tick is only in the column in front
        let purple = |x: f32| (r.top() as u32 + 3..r.bottom() as u32 - 3).any(|y| {
            let [red, green, blue, _] = img.get_pixel(x as u32, y).0;
            blue as i32 - green as i32 > 60 && blue as i32 - red as i32 > 60
        });
        let at: Vec<f32> = (r.left() as u32..r.right() as u32).map(|x| x as f32).filter(|x| purple(*x)).map(|x| x - r.left()).collect();
        assert!(at.iter().all(|x| (1.0..18.0).contains(x)), "{name}: {at:?}");
        !at.is_empty()
    };
    menu(&mut h, "Edit");
    assert!(ticked(&mut h, "Show grid", "top-edit") && !ticked(&mut h, "Zen mode", "top-edit"));
    // it goes off with the same name
    menu(&mut h, "Show grid");
    assert!(!h.state().prefs.grid);
    menu(&mut h, "Edit");
    assert!(!ticked(&mut h, "Show grid", "top-edit-off"));
    press(&mut h, Key::Escape);
    menu(&mut h, "Tools");
    assert!(ticked(&mut h, "Diamond", "top-tools"));
    press(&mut h, Key::Escape);
    menu(&mut h, "Help");
    shot(&mut h, "top-help");
    press(&mut h, Key::Escape);

    menu(&mut h, "File");
    menu(&mut h, "Open recent");
    shot(&mut h, "top-file");
    menu(&mut h, "plan.excalidraw");
    assert_eq!(h.state().path.as_deref(), Some(&*dir.join("plan.excalidraw")));
    assert!(h.query_by_label("Open recent").is_none(), "the menus are closed");

    system_fonts(&h);
    h.state_mut().prefs.dark = true;
    for (code, file, edit) in [("de-DE", "Datei", "Bearbeiten"), ("hu-HU", "", ""), ("ru-RU", "", ""), ("he-IL", "", "")] {
        excalidraw_rs::lang::set(code);
        h.run_steps(3);
        let own = |key: &str, en: &'static str| excalidraw_rs::lang::t(key, en).to_string();
        let names = [own("app.file", "File"), own("buttons.edit", "Edit")];
        assert!(file.is_empty() || names == [file, edit]);
        for (i, name) in names.iter().enumerate() {
            menu(&mut h, name);
            shot(&mut h, &format!("top-{code}-{i}"));
            press(&mut h, Key::Escape);
        }
    }
    drop(h);
    std::fs::remove_dir_all(&dir).unwrap();
}

fn test_dir(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("{name}-{}", new_id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Writes a drawing with some shapes to a file.
fn write_drawing(path: &std::path::Path, colors: &[&str]) {
    let mut s = Scene::default();
    for (i, c) in colors.iter().enumerate() {
        let kind = [Kind::Rectangle, Kind::Ellipse, Kind::Diamond][i % 3].clone();
        let (x, background_color) = (i as f64 * 220.0, c.to_string());
        s.elements.push(std::sync::Arc::new(Element { x, width: 180.0, height: 120.0, background_color, ..Element::new(kind) }));
    }
    std::fs::write(path, s.to_file()).unwrap();
}

/// Waits for what's made aside.
fn wait_for(h: &mut H, label: &str) {
    for _ in 0..200 {
        h.step();
        if h.query_by_label(label).is_some() {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    panic!("{label} doesn't come");
}

#[test]
fn closing_the_last_tab_goes_home() {
    let mut h = start_at_home(None, None);
    let home = |h: &H| h.state().at_home() && h.query_by_label("New drawing").is_some() && h.query_by_label("Close Untitled").is_none();
    assert!(home(&h) && h.state().tab_count() == 0);
    // nothing to draw on yet: neither tools nor shortcuts for them
    assert!(h.query_by_label_contains("Keep selected tool active").is_none());
    press(&mut h, Key::R);
    drag(&mut h, pos2(700.0, 600.0), pos2(900.0, 700.0));
    key(&mut h, Key::S, CTRL);
    key(&mut h, Key::W, CTRL);
    key(&mut h, Key::Tab, CTRL);
    press(&mut h, Key::M);
    press(&mut h, Key::F5);
    h.event(Event::Paste("text".into()));
    h.run_steps(2);
    let s = h.state();
    assert!(home(&h) && els(&h).is_empty() && s.tool == Tool::Select && s.dialog.is_none() && s.ask.is_none());

    h.get_by_label("New drawing").click();
    h.run_steps(3);
    assert!(!h.state().at_home() && h.state().tab_count() == 1 && h.state().tab_name(0) == "Untitled");
    press(&mut h, Key::R);
    drag(&mut h, pos2(400.0, 200.0), pos2(600.0, 320.0));
    key(&mut h, Key::Z, CTRL);
    assert!(els(&h).is_empty() && !h.state().at_home(), "undoing doesn't close it");
    key(&mut h, Key::N, CTRL);
    h.run_steps(2);
    assert_eq!(h.state().tab_count(), 2);
    h.get_by_label("Close Untitled 2").click();
    h.run_steps(3);
    assert!(!h.state().at_home() && h.state().tab_count() == 1);
    // with changes it asks first
    press(&mut h, Key::R);
    drag(&mut h, pos2(400.0, 200.0), pos2(600.0, 320.0));
    h.get_by_label("Close Untitled").click();
    h.run_steps(3);
    menu(&mut h, "Cancel");
    assert!(!h.state().at_home() && els(&h).len() == 1);
    h.get_by_label("Close Untitled").click();
    h.run_steps(3);
    menu(&mut h, "Don't save");
    h.run_steps(3);
    assert!(home(&h) && els(&h).is_empty());
    // the next one starts afresh
    key(&mut h, Key::N, CTRL);
    h.run_steps(2);
    assert!(h.state().tab_count() == 1 && !h.state().ed.can_undo() && h.state().tab_name(0) == "Untitled");
    key(&mut h, Key::W, CTRL);
    h.run_steps(2);
    assert!(home(&h));
    // there are no tabs, and preferences are over the page
    assert!(h.query_by_label(&shortcut("New (Ctrl+N)")).is_none());
    h.get_by_label("New drawing").click();
    h.run_steps(3);
    assert!(!h.state().at_home() && h.state().tab_count() == 1);
    key(&mut h, Key::W, CTRL);
    key(&mut h, Key::Comma, CTRL);
    h.run_steps(2);
    assert!(h.state().at_home() && matches!(h.state().dialog, Some(Dialog::Preferences(_))));
    press(&mut h, Key::Escape);
    h.run_steps(2);
    // quitting has nothing to ask about
    let ctx = h.ctx.clone();
    h.state_mut().leave(&ctx, Next::Quit);
    assert!(h.state().dialog.is_none());
}

#[test]
fn home_shows_recent_drawings() {
    let dir = test_dir("home");
    let data = dir.join("data");
    let mut h = start_at_home(Some(data.clone()), None);
    assert!(h.query_by_label("No recent drawings").is_some());
    assert!(h.query_by_label("Files opened from disk will show here").is_some());
    assert!(h.query_by_label("Clear list").is_none() && h.query_by_label_contains("Text to diagram").is_none());
    assert!(["Preferences", "Keyboard shortcuts"].iter().all(|l| h.query_by_label(l).is_none()));
    shot(&mut h, "home-empty");

    let work = dir.join("Work");
    std::fs::create_dir_all(&work).unwrap();
    let names = ["Launch plan", "Site plan", "Timeline", "A drawing with quite a long name that doesn't fit", "Empty", "Broken", "Gone"];
    let paths: Vec<_> = names.iter().map(|n| work.join(format!("{n}.excalidraw"))).collect();
    write_drawing(&paths[0], &["#a5d8ff", "#ffec99", "#b2f2bb"]);
    write_drawing(&paths[1], &["#ffc9c9"]);
    write_drawing(&paths[2], &["#d0bfff", "#a5d8ff", "#ffec99", "#b2f2bb", "#ffc9c9", "#d0bfff"]);
    write_drawing(&paths[3], &["#b2f2bb", "#ffc9c9"]);
    write_drawing(&paths[4], &[]);
    std::fs::write(&paths[5], "something else").unwrap();
    let long_ago = std::time::SystemTime::now() - std::time::Duration::from_secs(400 * 86400);
    std::fs::File::options().write(true).open(&paths[1]).unwrap().set_modified(long_ago).unwrap();
    h.state_mut().prefs.recent = paths.clone();
    h.run_steps(2);
    // each is there at once, and gets its picture when it's made
    for n in names {
        assert!(h.query_by_label(n).is_some(), "{n}");
    }
    let blue = |img: &image::RgbaImage| img.pixels().filter(|p| p.0[..3] == [0xa5, 0xd8, 0xff]).count();
    for _ in 0..200 {
        if h.state().home.pictures() == 4 {
            break;
        }
        h.step();
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert_eq!(h.state().home.pictures(), 4);
    assert!(blue(&shot(&mut h, "home")) > 500);
    h.state_mut().prefs.dark = true;
    h.run_steps(5);
    std::thread::sleep(std::time::Duration::from_millis(500));
    shot(&mut h, "home-dark");
    h.state_mut().prefs.dark = false;
    for (i, size) in [vec2(680.0, 420.0), vec2(1920.0, 1080.0)].into_iter().enumerate() {
        h.set_size(size);
        shot(&mut h, &format!("home-size-{i}"));
    }
    h.set_size(vec2(1440.0, 800.0));
    h.run_steps(3);

    // one that can't be opened leaves the list, and the page stays
    h.get_by_label("Gone").click();
    h.run_steps(3);
    assert!(h.state().at_home() && h.state().prefs.recent.len() == 6 && h.state().toast.is_some());
    h.get_by_label("Site plan").click();
    h.run_steps(3);
    assert!(!h.state().at_home() && h.state().path.as_ref() == Some(&paths[1]) && els(&h).len() == 1);
    assert_eq!((h.state().tab_count(), &h.state().prefs.recent[0]), (1, &paths[1]));
    key(&mut h, Key::W, CTRL);
    h.run_steps(3);
    assert!(h.state().at_home());
    // a drawing that's started with, or opened by a later start, comes instead of it
    let (send, receive) = std::sync::mpsc::channel();
    h.state_mut().later_starts = Some(receive);
    send.send(vec![]).unwrap();
    h.run_steps(2);
    assert!(h.state().at_home());
    send.send(vec![paths[0].clone()]).unwrap();
    h.run_steps(2);
    assert!(!h.state().at_home() && h.state().tab_count() == 1);
    key(&mut h, Key::W, CTRL);
    h.run_steps(3);
    h.get_by_label("Clear list").click();
    h.run_steps(3);
    assert!(h.query_by_label("No recent drawings").is_some() && paths[0].exists());
    leave(&mut h);
    drop(h);
    let h = start_at_home(Some(data.clone()), Some(paths[0].clone()));
    assert!(!h.state().at_home() && els(&h).len() == 3);
    drop(h);
    let mut h = start_at_home(Some(data.clone()), None);
    assert!(h.state().at_home());
    wait_for(&mut h, "Launch plan");

    // unsaved work comes back instead of the page
    h.get_by_label("New drawing").click();
    h.run_steps(3);
    press(&mut h, Key::R);
    drag(&mut h, pos2(400.0, 200.0), pos2(600.0, 320.0));
    key(&mut h, Key::N, CTRL);
    drop(h);
    let h = start_at_home(Some(data), None);
    assert!(!h.state().at_home() && els(&h).len() == 1);
    drop(h);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn the_home_page_fits_in_every_language() {
    let mut h = start_at_home(None, None);
    system_fonts(&h);
    let file = std::path::Path::new("nowhere").join("Work").join("Plan.excalidraw");
    h.set_size(vec2(680.0, 420.0));
    for l in excalidraw_rs::lang::LANGUAGES {
        use excalidraw_rs::lang::t;
        excalidraw_rs::lang::set(l.code);
        h.state_mut().prefs.language = l.code.into();
        h.state_mut().prefs.recent = vec![];
        h.run_steps(3);
        let right = |h: &H, s: &str| h.get_by_label(s).rect().right();
        let issue = h.get_by_label(t("helpDialog.github", "Report an issue")).rect();
        let version = h.get_by_label_contains(excalidraw_rs::update::VERSION).rect();
        assert!(issue.right() + 8.0 < version.left() && version.right() < 680.0, "{}: {issue:?} {version:?}", l.code);
        let open = h.get_by_label(t("app.open_file", "Open a file...")).rect();
        assert!(open.bottom() < issue.top(), "{}: {open:?} {issue:?}", l.code);
        assert!(right(&h, t("app.no_recent_about", "Files opened from disk will show here")) < 680.0, "{}", l.code);
        let looked_at = ["ar-SA", "de-DE", "ja-JP", "ru-RU"].contains(&l.code);
        if looked_at {
            shot(&mut h, &format!("home-none-{}", l.code));
        }
        h.state_mut().prefs.recent = vec![file.clone()];
        h.run_steps(3);
        let recent = h.get_by_label(t("app.recent", "Recent")).rect();
        let clear = h.get_by_label(t("app.clear_recent", "Clear list")).rect();
        assert!(recent.right() + 8.0 < clear.left(), "{}: {recent:?} {clear:?}", l.code);
        if looked_at {
            shot(&mut h, &format!("home-{}", l.code));
        }
    }
}

/// A picture that's dropped on the page starts a drawing. One that can't be read doesn't.
#[test]
fn pictures_can_be_dropped_on_the_home_page() {
    let dir = test_dir("home-drop");
    let mut h = start_at_home(None, None);
    let ctx = h.ctx.clone();
    let bad = dir.join("bad.png");
    std::fs::write(&bad, "no picture").unwrap();
    h.state_mut().insert_image_file(&ctx, &bad, [0.0, 0.0]);
    h.run_steps(3);
    assert!(h.state().at_home() && h.state().toast.is_some());
    let good = dir.join("good.png");
    image::RgbaImage::from_pixel(40, 30, image::Rgba([200, 0, 0, 255])).save(&good).unwrap();
    h.state_mut().insert_image_file(&ctx, &good, [700.0, 400.0]);
    h.run_steps(3);
    assert!(!h.state().at_home() && els(&h).len() == 1);
    assert_eq!((els(&h)[0].width, els(&h)[0].height), (40.0, 30.0));
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn drawings_are_open_in_tabs() {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("tabs-{}", new_id()));
    std::fs::create_dir_all(&dir).unwrap();
    let data = dir.join("data");
    let file = dir.join("first.excalidraw");
    let mut h = start_with(Some(data.clone()), None);
    let ctx = h.ctx.clone();
    let names = |h: &H| (0..h.state().tab_count()).map(|i| h.state().tab_name(i)).collect::<Vec<_>>();
    // right under the menu bar and at the window's edge
    let lock = h.get_by_label_contains("Keep selected tool active").rect();
    assert!(lock.min.x < 6.0 && lock.min.y < 40.0, "{lock:?}");

    press(&mut h, Key::R);
    drag(&mut h, pos2(400.0, 200.0), pos2(600.0, 320.0));
    assert!(h.state_mut().save_path(&ctx, &file));
    h.state_mut().canvas.zoom_to(2.0);
    // each has its own elements, view and steps to undo, and they share the colours
    h.state_mut().ed.style.stroke = "#e03131".into();
    h.run_steps(3);
    h.get_by_label(&shortcut("New (Ctrl+N)")).click();
    h.run_steps(3);
    assert_eq!(names(&h), ["first", "Untitled"]);
    assert!(els(&h).is_empty() && !h.state().ed.can_undo() && h.state().canvas.zoom == 1.0);
    assert_eq!(h.state().ed.style.stroke, "#e03131");
    press(&mut h, Key::O);
    drag(&mut h, pos2(400.0, 200.0), pos2(600.0, 320.0));
    key(&mut h, Key::N, CTRL);
    assert_eq!(names(&h), ["first", "Untitled", "Untitled 2"]);
    press(&mut h, Key::D);
    drag(&mut h, pos2(400.0, 200.0), pos2(600.0, 320.0));
    shot(&mut h, "tabs");
    h.state_mut().prefs.dark = true;
    shot(&mut h, "tabs-dark");
    h.state_mut().prefs.dark = false;
    h.run_steps(3);
    h.get_by_label("first").click();
    h.run_steps(3);
    assert_eq!((els(&h)[0].kind.clone(), h.state().canvas.zoom), (Kind::Rectangle, 2.0));
    key(&mut h, Key::Tab, CTRL);
    assert_eq!(els(&h)[0].kind, Kind::Ellipse);
    key(&mut h, Key::Tab, CTRL | Modifiers::SHIFT);
    key(&mut h, Key::Tab, CTRL | Modifiers::SHIFT);
    assert_eq!(els(&h)[0].kind, Kind::Diamond);

    // a file that's open already is shown, not opened again
    h.state_mut().open_path(&ctx, &file);
    h.run_steps(3);
    assert_eq!((h.state().front_tab(), h.state().tab_count()), (0, 3));
    // unless something else changed it
    std::fs::write(&file, Scene::default().to_file()).unwrap();
    h.state_mut().open_path(&ctx, &file);
    h.run_steps(3);
    assert!(els(&h).is_empty() && h.state().tab_count() == 3);

    // all of them survive a crash
    drop(h);
    let mut h = start_with(Some(data.clone()), None);
    assert_eq!(names(&h), ["Untitled", "Untitled 2"]);
    let mut kinds = vec![els(&h)[0].kind.clone()];
    key(&mut h, Key::Tab, CTRL);
    kinds.push(els(&h)[0].kind.clone());
    assert!(kinds.contains(&Kind::Ellipse) && kinds.contains(&Kind::Diamond));

    // quitting asks about each, and closes nothing if one is cancelled
    h.state_mut().leave(&ctx, Next::Quit);
    h.run_steps(3);
    let asked = h.state().front_tab();
    menu(&mut h, "Don't save");
    assert!(matches!(h.state().dialog, Some(Dialog::Unsaved(Next::Quit))));
    assert_ne!(h.state().front_tab(), asked);
    menu(&mut h, "Cancel");
    assert!(h.state().dialog.is_none() && h.state().tab_count() == 2);

    // replacing a file that's open in another tab doesn't lose that one's drawing
    assert!(h.state_mut().save_path(&ctx, &file));
    let other = 1 - h.state().front_tab();
    h.state_mut().show_tab(other);
    assert!(h.state_mut().save_path(&ctx, &file));
    assert!(h.state().tab_is_dirty(1 - other) && h.state().tab_path(1 - other).is_none());

    // closing: right away if it's saved, and after the last one there's the home page
    h.run_steps(3);
    h.get_by_label("Close first").click();
    h.run_steps(3);
    assert!(h.state().dialog.is_none() && names(&h).len() == 1);
    key(&mut h, Key::W, CTRL);
    menu(&mut h, "Don't save");
    assert!(names(&h).is_empty() && h.state().at_home());
    key(&mut h, Key::N, CTRL);
    assert_eq!(names(&h), ["Untitled"]);
    assert!(els(&h).is_empty() && !h.state().ed.is_dirty());

    // many of them scroll
    for _ in 0..20 {
        key(&mut h, Key::N, CTRL);
    }
    let last = h.get_by_label("Untitled 21").rect();
    assert!(last.max.x < 1440.0, "{last:?}");
    shot(&mut h, "many-tabs");
    leave(&mut h);
    assert_eq!(std::fs::read_dir(data.join("recovery")).unwrap().count(), 0);
    drop(h);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn the_menu_bar_is_the_title_bar() {
    use egui::ViewportCommand as V;
    let mut h = start();
    let sent = |h: &H| h.output().viewport_output.values().flat_map(|v| v.commands.clone()).collect::<Vec<_>>();
    let after = |h: &mut H, name: &str| {
        h.get_by_label(name).click();
        let mut all = vec![];
        for _ in 0..4 {
            h.step();
            all.extend(sent(h));
        }
        all
    };
    assert!(after(&mut h, "Minimize").contains(&V::Minimized(true)));
    assert!(after(&mut h, "Maximize").contains(&V::Maximized(true)));
    // also while a dialog is open
    h.state_mut().dialog = Some(Dialog::ClearCanvas);
    h.run_steps(3);
    assert!(after(&mut h, "Close (Alt+F4)").contains(&V::Close));
    let mut moved = vec![];
    h.event(Event::PointerMoved(pos2(800.0, 16.0)));
    h.step();
    button(&mut h, pos2(800.0, 16.0), PointerButton::Primary, true, Modifiers::NONE);
    for x in [805.0, 820.0, 840.0] {
        h.event(Event::PointerMoved(pos2(x, 20.0)));
        h.step();
        moved.extend(sent(&h));
    }
    assert!(moved.contains(&V::StartDrag), "{moved:?}");
    button(&mut h, pos2(840.0, 20.0), PointerButton::Primary, false, Modifiers::NONE);
    // the bars reach from the menus and the toolbar to the edge
    let rect = |h: &H, id: &str| h.ctx.memory(|m| m.area_rect(egui::Id::unique(id))).unwrap();
    for (id, left, y) in [("title bar", 250.0, 0.0..=32.0), ("tabs", 41.0, 32.0..=64.0)] {
        let r = rect(&h, id);
        assert!(r.left() < left && (r.right() - 1440.0).abs() < 1.0 && (r.top()..=r.bottom()) == y, "{id}: {r:?}");
    }
    h.state_mut().dialog = None;
    h.run_steps(3);
    // nothing is drawn behind the tabs
    press(&mut h, Key::R);
    drag(&mut h, pos2(900.0, 48.0), pos2(1000.0, 300.0));
    assert!(els(&h).is_empty());
}

/// A changes the type of the next arrow, never of those that are there.
#[test]
fn the_arrow_key_leaves_drawn_arrows_alone() {
    // drawn by dragging or by clicking, with the tool kept or not
    for (clicks, keep) in [(false, false), (false, true), (true, false), (true, true)] {
        let mut h = start();
        h.state_mut().keep_tool = keep;
        press(&mut h, Key::A);
        if clicks {
            for p in [pos2(400.0, 300.0), pos2(500.0, 200.0), pos2(600.0, 300.0)] {
                click(&mut h, p);
                pause(&mut h);
            }
            press(&mut h, Key::Enter);
        } else {
            drag(&mut h, pos2(400.0, 300.0), pos2(600.0, 400.0));
        }
        let drawn = els(&h);
        assert_eq!(drawn.len(), 1);
        let mut seen = vec![h.state().ed.style.arrow];
        for _ in 0..4 {
            press(&mut h, Key::A);
            assert_eq!(els(&h), drawn, "clicks {clicks}, keep {keep}");
            assert_eq!(h.state().tool, Tool::Arrow);
            seen.push(h.state().ed.style.arrow);
        }
        assert!(seen.contains(&ArrowType::Sharp) && seen.contains(&ArrowType::Elbow), "{seen:?}");
        assert!(h.state().ed.selected.is_empty());
        // the next one has the new type
        let next = h.state().ed.style.arrow;
        drag(&mut h, pos2(400.0, 500.0), pos2(600.0, 600.0));
        assert_eq!(excalidraw_rs::editor::arrow_type(&els(&h)[1]), next);
    }
}

/// Something is drawn in the selection's colour around a place.
fn has_lines(img: &image::RgbaImage, x: std::ops::Range<u32>, y: std::ops::Range<u32>) -> bool {
    let bg = *img.get_pixel(x.start - 6, y.start - 6);
    x.flat_map(|x| y.clone().map(move |y| (x, y))).any(|(x, y)| {
        let p = img.get_pixel(x, y);
        (0..3).any(|i| p[i].abs_diff(bg[i]) > 30)
    })
}

/// A text that's dragged out has a box, while dragging as well as while writing in it.
#[test]
fn a_text_of_a_set_width_shows_its_box() {
    let mut h = start();
    let text = |h: &H| els(h)[0].clone();
    press(&mut h, Key::T);
    button(&mut h, pos2(400.0, 300.0), PointerButton::Primary, true, Modifiers::NONE);
    h.event(Event::PointerMoved(pos2(500.0, 310.0)));
    h.event(Event::PointerMoved(pos2(560.0, 310.0)));
    h.run_steps(2);
    let img = shot(&mut h, "text-box-drag");
    assert!(has_lines(&img, 395..398, 305..320), "left side");
    assert!(has_lines(&img, 563..566, 305..320), "right side");
    button(&mut h, pos2(560.0, 310.0), PointerButton::Primary, false, Modifiers::NONE);
    let e = text(&h);
    assert_eq!((e.x, e.y, e.width, e.auto_resize), (400.0, 300.0, 160.0, Some(false)));
    let empty = shot(&mut h, "text-box-empty");
    assert!(has_lines(&empty, 395..398, 305..320) && has_lines(&empty, 563..566, 305..320));

    write(&mut h, "some words that need more than a line");
    let e = text(&h);
    assert!(e.width == 160.0 && e.height > 40.0, "{e:?}");
    let full = shot(&mut h, "text-box-writing");
    let bottom = (e.y + e.height) as u32;
    assert!(has_lines(&full, 563..566, bottom - 15..bottom), "it grows with the text");

    // its sides can be dragged without ending typing
    let mid = (e.y + e.height / 2.0) as f32;
    drag(&mut h, pos2(564.0, mid), pos2(664.0, mid));
    assert!(h.state().canvas.editing.is_some());
    assert_eq!((text(&h).x, text(&h).width.round()), (400.0, 260.0));
    write(&mut h, " more");
    assert!(text(&h).source_text().ends_with("a line more"), "{:?}", text(&h).source_text());
    let e = text(&h);
    let mid = (e.y + e.height / 2.0) as f32;
    pause(&mut h);
    drag(&mut h, pos2(396.0, mid), pos2(376.0, mid));
    assert_eq!((text(&h).x.round(), text(&h).width.round()), (380.0, 280.0));

    // the handle beside it makes it as wide as the text
    shot(&mut h, "text-box-handle");
    let e = text(&h);
    pause(&mut h);
    click(&mut h, pos2((e.x + e.width + 16.0) as f32, (e.y + e.height / 2.0) as f32));
    assert!(h.state().canvas.editing.is_some());
    assert_eq!(text(&h).auto_resize, Some(true));
    assert!(text(&h).width > 300.0 && text(&h).height < 30.0);
    // clicking beside it ends typing
    let e = text(&h);
    pause(&mut h);
    click(&mut h, pos2(400.0, (e.y + e.height + 60.0) as f32));
    assert!(h.state().canvas.editing.is_none());
    assert_eq!(els(&h).len(), 1);
    // all of it can be undone
    press(&mut h, Key::V);
    h.state_mut().ed.undo();
    assert!(els(&h).is_empty() || text(&h).auto_resize == Some(false));
}

/// Numbers pick tools as the letters do, and zoom with Ctrl or Shift.
#[test]
fn numbers_pick_tools() {
    let mut h = start();
    for (k, tool) in [
        (Key::Num2, Tool::Rectangle),
        (Key::Num3, Tool::Diamond),
        (Key::Num4, Tool::Ellipse),
        (Key::Num5, Tool::Arrow),
        (Key::Num6, Tool::Line),
        (Key::Num7, Tool::Draw),
        (Key::Num8, Tool::Text),
        (Key::Num0, Tool::Eraser),
        (Key::Num1, Tool::Select),
    ] {
        press(&mut h, k);
        assert_eq!(h.state().tool, tool, "{k:?}");
    }
    // they are written where there's writing
    press(&mut h, Key::T);
    click(&mut h, pos2(400.0, 300.0));
    write(&mut h, "one");
    press(&mut h, Key::Num2);
    assert!(h.state().tool != Tool::Rectangle && h.state().canvas.editing.is_some());
    press(&mut h, Key::Escape);
    h.state_mut().canvas.zoom_to(3.0);
    key(&mut h, Key::Num1, Modifiers::SHIFT);
    assert_ne!(h.state().canvas.zoom, 3.0);
    h.state_mut().canvas.zoom_to(3.0);
    key(&mut h, Key::Num0, CTRL);
    assert_eq!(h.state().canvas.zoom, 1.0);
    assert!(h.query_by_label("Insert image (9)").is_some());
}

/// The original's keys that aren't the first ones here.
#[test]
fn the_other_keys_of_the_original_work() {
    let mut h = start();
    draw_box(&mut h, pos2(400.0, 300.0), "");
    h.state_mut().ed.undo();
    assert!(els(&h).is_empty());
    key(&mut h, Key::Y, CTRL);
    assert_eq!(els(&h).len(), 1);
    key(&mut h, Key::A, CTRL);
    key(&mut h, Key::G, Modifiers::SHIFT);
    assert!(h.state().picking.is_some_and(|p| !p.stroke));
    press(&mut h, Key::Escape);
    assert!(h.state().picking.is_none());
    key(&mut h, Key::P, CTRL | Modifiers::SHIFT);
    assert!(matches!(h.state().dialog, Some(Dialog::Commands(_))));
    press(&mut h, Key::Escape);
    h.run_steps(2);
    key(&mut h, Key::K, CTRL);
    h.run_steps(2);
    assert!(h.state().writes_link());
    press(&mut h, Key::Escape);
    h.run_steps(2);
    // it deletes nothing from a text
    press(&mut h, Key::T);
    click(&mut h, pos2(700.0, 500.0));
    write(&mut h, "all of it stays");
    press(&mut h, Key::Home);
    key(&mut h, Key::K, CTRL);
    press(&mut h, Key::Escape);
    assert_eq!(els(&h).last().unwrap().source_text(), "all of it stays");
    // and the page shows them
    key(&mut h, Key::Questionmark, Modifiers::NONE);
    h.run_steps(3);
    shot(&mut h, "keys-both");
    for wanted in ["edit line", "crop", "curved", "add element", "redo", "new line"] {
        h.state_mut().keys_search = wanted.into();
        h.run_steps(3);
        shot(&mut h, &format!("keys-{}", wanted.replace(' ', "-")));
    }
}

/// The dots are on the outline of a text an arrow is drawn to.
#[test]
fn the_dots_of_a_text_are_on_its_outline() {
    let mut h = start();
    press(&mut h, Key::T);
    click(&mut h, pos2(400.0, 300.0));
    write(&mut h, "zerzerzerzerzer");
    press(&mut h, Key::Escape);
    let e = els(&h)[0].clone();
    press(&mut h, Key::A);
    h.event(Event::PointerMoved(pos2((e.x + e.width / 2.0 + 20.0) as f32, (e.y + e.height + 8.0) as f32)));
    h.run_steps(2);
    let img = shot(&mut h, "text-dots");
    let (dots, snapped) = h.state().midpoint_dots(&h.ctx);
    let dot = dots.into_iter().chain(snapped).next().expect("a dot");
    assert!((dot[1] - (e.y + e.height)).abs() < 1e-6);
    // the line goes through it
    let y = dot[1] as u32;
    assert!(has_lines(&img, e.x as u32 + 10..e.x as u32 + 30, y - 1..y + 1));
}

/// Starting the app again with drawings opens them in the window that's there.
#[test]
fn later_starts_open_in_tabs() {
    let mut h = start();
    press(&mut h, Key::R);
    drag(&mut h, pos2(400.0, 200.0), pos2(600.0, 320.0));
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR"));
    let paths: Vec<_> = ["later-1", "later-2"].map(|n| dir.join(format!("{n}.excalidraw"))).into();
    for p in &paths {
        std::fs::write(p, r##"{"type":"excalidraw","version":2,"elements":[]}"##).unwrap();
    }
    let (send, receive) = std::sync::mpsc::channel();
    h.state_mut().later_starts = Some(receive);
    send.send(vec![]).unwrap();
    h.run_steps(2);
    assert_eq!(h.state().tab_count(), 1, "only comes to the front");
    send.send(paths.clone()).unwrap();
    h.run_steps(2);
    assert_eq!(h.state().tab_count(), 3, "what was there stays");
    // again: it's open already
    send.send(vec![paths[0].clone()]).unwrap();
    h.run_steps(2);
    assert_eq!((h.state().tab_count(), h.state().front_tab()), (3, 1));
    // not while something is asked
    h.state_mut().close_tab(&egui::Context::default(), 0);
    assert!(h.state().dialog.is_some());
    send.send(vec![paths[1].clone()]).unwrap();
    h.run_steps(2);
    assert_eq!(h.state().front_tab(), 0);
    press(&mut h, Key::Escape);
    h.run_steps(2);
    assert_eq!(h.state().front_tab(), 2);
}

/// Mostly to look at: the keys in the hints are in boxes.
#[test]
fn hints_show_keys_in_boxes() {
    let mut h = start();
    system_fonts(&h);
    press(&mut h, Key::R);
    drag(&mut h, pos2(400.0, 200.0), pos2(600.0, 320.0));
    h.get_by_label_contains("Enter to add text");
    press(&mut h, Key::Escape);
    let hint = h.get_by_label("To move canvas, hold Scroll wheel or Space while dragging, or use the hand tool").rect();
    assert!((hint.center().x - 720.0).abs() < 1.0 && hint.height() < 25.0, "{hint:?}");
    for code in ["en", "de-DE", "fr-FR", "ru-RU", "ar-SA", "fa-IR", "he-IL", "ja-JP", "zh-CN", "hi-IN"] {
        excalidraw_rs::lang::set(code);
        h.state_mut().prefs.language = code.into();
        shot(&mut h, &format!("hint-{code}"));
    }
    excalidraw_rs::lang::set("en");
    h.state_mut().prefs.language = "en".into();
    h.state_mut().prefs.dark = true;
    shot(&mut h, "hint-dark");
    // where there's no room it takes several lines
    h.set_size(vec2(720.0, 500.0));
    press(&mut h, Key::A);
    shot(&mut h, "hint-narrow");
    let hint = h.get_by_label_contains("Press A again").rect();
    assert!(hint.height() > 30.0 && hint.left() > 41.0 && hint.right() < 720.0 - 200.0, "{hint:?}");
}

#[test]
fn export_and_other_dialogs() {
    let mut h = start();
    press(&mut h, Key::R);
    drag(&mut h, pos2(400.0, 200.0), pos2(600.0, 320.0));
    key(&mut h, Key::E, CTRL | Modifiers::SHIFT);
    shot(&mut h, "export");
    let png = h.state().export_png().unwrap();
    let img = image::load_from_memory(&png).unwrap();
    assert!(img.width() > 420 && img.width() < 480, "{}", img.width());
    assert!(h.state().export_svg().unwrap().contains("<svg"));
    press(&mut h, Key::Escape);
    assert!(h.state().dialog.is_none());
    key(&mut h, Key::Slash, Modifiers::SHIFT);
    shot(&mut h, "help");
    press(&mut h, Key::Escape);
    menu(&mut h, "File");
    shot(&mut h, "menu-file");
    press(&mut h, Key::Escape);
    menu(&mut h, "Edit");
    shot(&mut h, "menu-edit");
    h.get_by_label(&shortcut("Undo Ctrl+Z")).click();
    h.run_steps(3);
    assert!(els(&h).is_empty());
    menu(&mut h, "Edit");
    h.get_by_label(&shortcut("Redo Ctrl+Shift+Z")).click();
    h.run_steps(3);
    assert_eq!(els(&h).len(), 1);
    let p = pos2(500.0, 200.0);
    h.event(Event::PointerMoved(p));
    h.step();
    button(&mut h, p, PointerButton::Secondary, true, Modifiers::NONE);
    button(&mut h, p, PointerButton::Secondary, false, Modifiers::NONE);
    shot(&mut h, "context");
    h.get_by_label("Duplicate").click();
    h.run_steps(3);
    assert_eq!(els(&h).len(), 2);
}

#[test]
fn an_svg_has_the_size_thats_chosen() {
    let mut h = start();
    press(&mut h, Key::R);
    drag(&mut h, pos2(400.0, 200.0), pos2(600.0, 320.0));
    key(&mut h, Key::E, CTRL | Modifiers::SHIFT);
    h.get_by_label("SVG").click();
    h.run_steps(2);
    let width = |h: &H| {
        let svg = h.state().export_svg().unwrap();
        let after = svg.split(" width=\"").nth(1).unwrap();
        after.split('"').next().unwrap().parse::<f64>().unwrap()
    };
    let twice = width(&h);
    shot(&mut h, "export-svg-scale");
    h.get_by_label("1×").click();
    h.run_steps(2);
    assert!((width(&h) * 2.0 - twice).abs() < 0.1, "{} and {twice}", width(&h));
    h.get_by_label("3×").click();
    h.run_steps(2);
    assert!((width(&h) * 2.0 - twice * 3.0).abs() < 0.1);
    // paper has a size of its own
    h.get_by_label("PDF").click();
    h.run_steps(2);
    assert!(h.query_by_label("3×").is_none());
}

#[test]
fn a_big_drawing_stays_quick() {
    let mut scene = Scene::default();
    let ed = excalidraw_rs::editor::Editor::default();
    for i in 0..3000 {
        let mut e = ed.new_element(
            [Kind::Rectangle, Kind::Ellipse, Kind::Diamond][i % 3].clone(),
            [(i % 60) as f64 * 130.0, (i / 60) as f64 * 110.0],
        );
        (e.width, e.height) = (100.0, 80.0);
        e.background_color = "#a5d8ff".into();
        e.fill_style = "hachure".into();
        scene.elements.push(e.into());
    }
    let file = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("big-{}.excalidraw", new_id()));
    std::fs::write(&file, scene.to_file()).unwrap();
    let mut h = start_with(None, Some(file.clone()));
    std::fs::remove_file(&file).unwrap();
    shot(&mut h, "big");
    // each on its own made a Mac with an Intel processor stand still
    let textures = h.ctx.tex_manager().read().num_allocated();
    assert!(textures < 600, "{textures}");
    let t = std::time::Instant::now();
    for i in 0..20 {
        button(&mut h, pos2(600.0, 400.0), PointerButton::Middle, true, Modifiers::NONE);
        h.event(Event::PointerMoved(pos2(600.0 + i as f32, 400.0)));
        h.step();
        button(&mut h, pos2(600.0, 400.0), PointerButton::Middle, false, Modifiers::NONE);
    }
    println!("{:?} per frame with 3000 elements in view", t.elapsed() / 60);
}

#[test]
fn many_shapes_share_textures() {
    let mut scene = Scene::default();
    let ed = excalidraw_rs::editor::Editor::default();
    for i in 0..400 {
        let kind = [Kind::Rectangle, Kind::Ellipse, Kind::Diamond, Kind::Line][i % 4].clone();
        let mut e = ed.new_element(kind, [(i % 30) as f64 * 75.0, (i / 30) as f64 * 62.0]);
        (e.width, e.height) = (30.0 + (i * 7 % 50) as f64, 25.0 + (i * 11 % 40) as f64);
        if e.kind == Kind::Line {
            e.points = vec![[0.0, 0.0], [e.width, e.height]];
        }
        e.angle = (i % 5) as f64 * 0.3;
        e.opacity = if i % 7 == 0 { 40.0 } else { 100.0 };
        e.background_color = ["#a5d8ff", "#ffc9c9", "transparent"][i % 3].into();
        e.fill_style = ["hachure", "solid"][i % 2].into();
        scene.elements.push(e.into());
    }
    // on a busy computer it takes a few frames until all have been drawn at another zoom
    let settle = |h: &mut H| {
        let mut before = u64::MAX;
        while std::mem::replace(&mut before, h.state().canvas.rasterized) != before {
            h.run_steps(5);
        }
    };
    let look = |name: &str, alone: usize| {
        let file = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("many-{}.excalidraw", new_id()));
        std::fs::write(&file, scene.to_file()).unwrap();
        let mut h = start_at_home(None, Some(file.clone()));
        std::fs::remove_file(&file).unwrap();
        h.state_mut().canvas.alone = alone;
        h.state_mut().canvas.forget_shapes();
        settle(&mut h);
        let all = h.ctx.tex_manager().read().num_allocated();
        let mut seen = vec![shot(&mut h, &format!("many-{name}"))];
        // nearer, further away, moved, and with some of them gone
        for (n, key) in [Key::Plus, Key::Plus, Key::Minus, Key::Minus, Key::Minus].into_iter().enumerate() {
            h.key_press_modifiers(CTRL, key);
            settle(&mut h);
            seen.push(shot(&mut h, &format!("many-{name}-{n}")));
        }
        h.key_press_modifiers(CTRL, Key::A);
        h.run_steps(2);
        h.key_press_modifiers(CTRL, Key::D);
        settle(&mut h);
        seen.push(shot(&mut h, &format!("many-{name}-twice")));
        press(&mut h, Key::Delete);
        settle(&mut h);
        seen.push(shot(&mut h, &format!("many-{name}-gone")));
        (all, seen)
    };
    let ((own, a), (shared, b)) = (look("alone", usize::MAX), look("shared", 0));
    assert!(own > shared + 350, "{own} {shared}");
    let mut before = image::RgbaImage::default();
    for (i, (a, b)) in a.iter().zip(&b).enumerate() {
        // below the name of the file
        let part = |i: &image::RgbaImage| image::imageops::crop_imm(i, 0, 70, 1440, 730).to_image();
        let (a, b) = (part(a), part(b));
        let differ = a.pixels().zip(b.pixels()).filter(|(a, b)| (0..3).any(|c| a[c].abs_diff(b[c]) > 2)).count();
        assert_eq!(differ, 0, "they look the same: {i}");
        assert!(i == 0 || a != before, "something changed: {i}");
        before = a;
    }
}

#[test]
fn dots_show_where_arrows_snap() {
    let mut h = start();
    press(&mut h, Key::R);
    drag(&mut h, pos2(400.0, 250.0), pos2(600.0, 400.0));
    press(&mut h, Key::D);
    drag(&mut h, pos2(800.0, 250.0), pos2(1000.0, 400.0));
    press(&mut h, Key::A);
    let hover = |h: &mut H, x: f32, y: f32, m: Modifiers| {
        h.event(Event::ModifiersChanged(m));
        h.event(Event::PointerMoved(pos2(x, y)));
        h.run_steps(2);
        let dots = h.state().midpoint_dots(&h.ctx);
        h.event(Event::ModifiersChanged(Modifiers::NONE));
        dots
    };
    let none = (vec![], None);
    let at = |h: &mut H, x, y| hover(h, x, y, Modifiers::NONE);
    assert_eq!(at(&mut h, 606.0, 345.0).0, [[600.0, 325.0]], "near one, grey");
    shot(&mut h, "dot-near");
    let img = {
        assert_eq!(at(&mut h, 606.0, 328.0), (vec![], Some([600.0, 325.0])), "on it, blue");
        shot(&mut h, "dot-snapped")
    };
    assert_eq!(img.get_pixel(600, 325).0, [106, 189, 252, 255]);
    assert_eq!(at(&mut h, 606.0, 270.0), none);
    assert_eq!(at(&mut h, 590.0, 325.0), none, "not from inside");
    assert_eq!(hover(&mut h, 606.0, 328.0, Modifiers::SHIFT), none);
    assert_eq!(hover(&mut h, 606.0, 328.0, CTRL), none);

    // a snapped arrow goes from middle to corner
    drag(&mut h, pos2(606.0, 329.0), pos2(794.0, 322.0));
    let arrow = els(&h)[2].clone();
    let pts = global_points(&arrow);
    assert!((pts[0][1] - 325.0).abs() < 1.0 && (pts[1][1] - 325.0).abs() < 1.0, "{pts:?}");
    shot(&mut h, "snapped-arrow");

    // elbow arrows show all of them, from inside too
    h.state_mut().ed.style.arrow = ArrowType::Elbow;
    press(&mut h, Key::A);
    let (dots, snapped) = at(&mut h, 520.0, 380.0);
    assert_eq!((dots.len(), snapped), (4, None));
    shot(&mut h, "dots-elbow");
    let (dots, snapped) = at(&mut h, 499.0, 380.0);
    assert_eq!((dots.len(), snapped), (3, Some([500.0, 400.0])));
}

/// As eframe does for a real window.
fn system_fonts(h: &H) {
    h.ctx.add_font_provider(std::sync::Arc::new(egui_system_font_provider::SystemFontProvider::new()));
}

#[test]
fn things_snap_to_each_other() {
    let dir = test_dir("snap");
    let mut h = start_with(Some(dir.clone()), None);
    for (a, b) in [((300.0, 200.0), (420.0, 280.0)), ((700.0, 210.0), (800.0, 290.0)), ((500.0, 450.0), (580.0, 510.0))] {
        press(&mut h, Key::R);
        drag(&mut h, a.into(), b.into());
    }
    let left = |h: &H| h.state().canvas.to_screen([els(h)[2].x, els(h)[2].y]);
    // not before it's switched on
    drag(&mut h, pos2(500.0, 480.0), pos2(303.0, 480.0));
    assert_eq!(left(&h), pos2(303.0, 450.0));
    menu(&mut h, "Edit");
    menu(&mut h, "Show grid");
    menu(&mut h, "Edit");
    menu(&mut h, "Snap to objects");
    assert!(h.state().prefs.snap && !h.state().prefs.grid, "one or the other");
    menu(&mut h, "Edit");
    shot(&mut h, "menu-edit-snap");
    press(&mut h, Key::Escape);
    // the lines are there for as long as the mouse is held
    let hold = |h: &mut H, path: &[Pos2]| {
        h.event(Event::PointerMoved(path[0]));
        h.step();
        button(h, path[0], PointerButton::Primary, true, Modifiers::NONE);
        for p in path {
            h.event(Event::PointerMoved(*p));
            h.step();
        }
    };
    let guides = |h: &H| h.state().guides(&h.ctx).len();
    hold(&mut h, &[pos2(303.0, 480.0), pos2(400.0, 480.0), pos2(306.0, 480.0)]);
    assert_eq!((left(&h), guides(&h)), (pos2(300.0, 450.0), 1));
    let red = |img: &image::RgbaImage| img.pixels().filter(|p| p[0] > 240 && p[1] < 130 && p[2] < 130).count();
    assert!(red(&shot(&mut h, "snap-side")) > 100);
    button(&mut h, pos2(306.0, 480.0), PointerButton::Primary, false, Modifiers::NONE);
    h.run_steps(2);
    assert_eq!(guides(&h), 0);
    // as far from one as from the other
    hold(&mut h, &[pos2(300.0, 480.0), pos2(400.0, 300.0), pos2(523.0, 260.0)]);
    assert_eq!(left(&h).x, 520.0);
    shot(&mut h, "snap-gap");
    button(&mut h, pos2(523.0, 260.0), PointerButton::Primary, false, Modifiers::NONE);
    key(&mut h, Key::Z, CTRL);
    assert_eq!(left(&h), pos2(300.0, 450.0));
    // larger, fewer of the drawing's pixels are close enough
    h.state_mut().canvas.zoom_to(1.5);
    h.run_steps(2);
    let from = left(&h) + vec2(0.0, 40.0);
    drag(&mut h, from, from + vec2(12.0, 30.0));
    let b = els(&h)[2].clone();
    assert!((b.x - els(&h)[0].x - 8.0).abs() < 0.01, "{}", b.x - els(&h)[0].x);
    drag(&mut h, from + vec2(12.0, 30.0), from + vec2(6.0, 60.0));
    assert!((els(&h)[2].x - els(&h)[0].x).abs() < 0.01);
    // it's a preference
    leave(&mut h);
    let mut h = start_with(Some(dir), None);
    assert!(h.state().prefs.snap);
    key(&mut h, Key::S, Modifiers::ALT);
    assert!(!h.state().prefs.snap);
}

fn right_click(h: &mut H, p: Pos2) {
    h.event(Event::PointerMoved(p));
    h.step();
    button(h, p, PointerButton::Secondary, true, Modifiers::NONE);
    button(h, p, PointerButton::Secondary, false, Modifiers::NONE);
    h.run_steps(3);
}

/// What was put on the clipboard by clicking an entry.
fn copied(h: &mut H, name: &str) -> Vec<egui::OutputCommand> {
    h.get_by_label(name).click();
    let mut out = vec![];
    for _ in 0..3 {
        h.step();
        out.extend(h.output().platform_output.commands.iter().cloned());
    }
    out
}

#[test]
fn the_canvas_has_a_menu() {
    let dir = test_dir("canvas-menu");
    let mut h = start_with(Some(dir.clone()), None);
    let empty = pos2(900.0, 300.0);
    // there's nothing to copy yet
    right_click(&mut h, empty);
    assert!(h.get_by_label("Copy to clipboard as PNG").accesskit_node().is_disabled());
    press(&mut h, Key::Escape);
    press(&mut h, Key::R);
    drag(&mut h, pos2(400.0, 200.0), pos2(600.0, 320.0));
    pause(&mut h);
    let switches = ["Toggle grid", "Snap to objects", "Arrow binding", "Snap to midpoints", "Zen mode", "View mode", "Minimap"];
    right_click(&mut h, empty);
    for name in ["Paste", "Copy to clipboard as PNG", "Copy to clipboard as SVG", "Select all"].iter().chain(&switches) {
        assert!(h.query_all_by_label(name).next().is_some(), "{name}");
    }
    shot(&mut h, "canvas-menu");
    press(&mut h, Key::Escape);
    // with any tool
    press(&mut h, Key::D);
    right_click(&mut h, empty);
    menu(&mut h, "Select all");
    assert_eq!(h.state().ed.selected.len(), 1);
    // each does something, and is remembered
    let on = |h: &H| {
        let p = &h.state().prefs;
        [p.grid, p.snap, !p.no_binding, !p.no_midpoints, p.minimap]
    };
    assert_eq!(on(&h), [false, false, true, true, false]);
    for name in ["Toggle grid", "Snap to objects", "Arrow binding", "Snap to midpoints", "Minimap"] {
        right_click(&mut h, empty);
        in_menu(&h, name).click();
        h.run_steps(3);
    }
    assert_eq!(on(&h), [false, true, false, false, true]);
    // they're below the grid in the menu too, and it's the same ones
    menu(&mut h, "Edit");
    shot(&mut h, "menu-edit-switches");
    let place = |h: &H, name: &str| h.get_by_label(name).rect().top();
    let places: Vec<f32> = switches[1..6].iter().map(|n| place(&h, n)).collect();
    assert!(place(&h, "Show grid") < places[0] && places.is_sorted(), "{places:?}");
    menu(&mut h, "Arrow binding");
    leave(&mut h);
    let mut h = start_with(Some(dir), None);
    assert_eq!(on(&h), [false, true, true, false, false], "all but the minimap");

    // the selected shapes can be copied as a picture, or else everything
    for x in [400.0, 700.0] {
        press(&mut h, Key::R);
        drag(&mut h, pos2(x, 200.0), pos2(x + 100.0, 300.0));
    }
    let shapes = |out: &[egui::OutputCommand]| match out {
        [egui::OutputCommand::CopyText(svg)] => svg.matches("#1e1e1e").count(),
        out => panic!("{} commands", out.len()),
    };
    right_click(&mut h, pos2(700.0, 250.0));
    let one = shapes(&copied(&mut h, "Copy to clipboard as SVG"));
    right_click(&mut h, pos2(900.0, 500.0));
    assert!(h.state().ed.selected.is_empty());
    assert_eq!(shapes(&copied(&mut h, "Copy to clipboard as SVG")), 2 * one);
    right_click(&mut h, pos2(900.0, 500.0));
    let out = copied(&mut h, "Copy to clipboard as PNG");
    assert!(matches!(&out[..], [egui::OutputCommand::CopyImage(i)] if i.resolution()[0] > 400));
    assert_eq!(els(&h).len(), 2);
}

#[test]
fn zen_mode_leaves_only_the_tools() {
    let mut h = start();
    press(&mut h, Key::R);
    drag(&mut h, pos2(400.0, 200.0), pos2(600.0, 320.0));
    h.state_mut().prefs.minimap = true;
    h.run_steps(3);
    let others = ["Undo (Ctrl+Z)", "New (Ctrl+N)", "Opacity", "Minimap", "Side panel"].map(shortcut);
    for name in &others {
        assert!(h.query_all_by_label(name).next().is_some(), "{name}");
    }
    key(&mut h, Key::Z, Modifiers::ALT);
    h.run_steps(3);
    shot(&mut h, "zen");
    for name in &others {
        assert!(h.query_by_label(name).is_none(), "{name}");
    }
    assert!(h.query_by_label(&shortcut("Zoom in (Ctrl++)")).is_some() && h.query_by_label("Edit").is_some());
    // drawing goes on, up to below the menu
    press(&mut h, Key::O);
    drag(&mut h, pos2(700.0, 45.0), pos2(800.0, 120.0));
    assert_eq!(els(&h).len(), 2);
    assert_eq!((els(&h)[1].x, els(&h)[1].y), (700.0, 45.0));
    menu(&mut h, "Exit zen mode");
    assert!(!h.state().prefs.zen);
    assert!(h.query_by_label(&shortcut("Undo (Ctrl+Z)")).is_some() && h.query_by_label("Exit zen mode").is_none());
}

#[test]
fn view_mode_changes_nothing() {
    let mut h = start();
    press(&mut h, Key::R);
    drag(&mut h, pos2(400.0, 200.0), pos2(600.0, 320.0));
    pause(&mut h);
    let before = els(&h);
    key(&mut h, Key::R, Modifiers::ALT);
    h.run_steps(3);
    assert!(h.state().view);
    shot(&mut h, "view");
    assert!(h.query_by_label(&shortcut("Undo (Ctrl+Z)")).is_none() && h.query_by_label("Opacity").is_none());
    // the mouse moves the canvas, whatever it's on
    drag(&mut h, pos2(400.0, 250.0), pos2(500.0, 280.0));
    assert_eq!(h.state().canvas.to_screen([400.0, 200.0]), pos2(500.0, 230.0));
    for k in [Key::Delete, Key::ArrowLeft, Key::R, Key::E, Key::Enter] {
        press(&mut h, k);
    }
    for (k, m) in [(Key::Z, CTRL), (Key::A, CTRL), (Key::D, CTRL)] {
        key(&mut h, k, m);
    }
    h.event(Event::Paste("a text".into()));
    h.run_steps(3);
    let same = |h: &H| els(h).iter().zip(&before).all(|(a, b)| a == b) && els(h).len() == before.len();
    assert!(same(&h) && h.state().tool == Tool::Select);
    // what's left in the menus: the pictures, and what's about the view
    pause(&mut h);
    right_click(&mut h, pos2(900.0, 500.0));
    shot(&mut h, "canvas-menu-view");
    for (name, there) in [("Paste", false), ("Select all", false), ("Arrow binding", false), ("Zen mode", true), ("Minimap", true)] {
        assert_eq!(h.query_all_by_label(name).next().is_some(), there, "{name}");
    }
    press(&mut h, Key::Escape);
    right_click(&mut h, pos2(500.0, 260.0));
    offers(&h, &["Copy", "Copy to clipboard as PNG"], &["Cut", "Arrange", "Delete"]);
    press(&mut h, Key::Escape);
    menu(&mut h, "Edit");
    assert!(in_menu(&h, &shortcut("Clear canvas Ctrl+Delete")).accesskit_node().is_disabled());
    assert!(!in_menu(&h, "Minimap").accesskit_node().is_disabled());
    menu(&mut h, "View mode");
    assert!(!h.state().view && same(&h) && h.state().ed.selected.is_empty());
    // a new drawing is there to be drawn on
    key(&mut h, Key::R, Modifiers::ALT);
    key(&mut h, Key::N, CTRL);
    assert!(!h.state().view);
}

#[test]
fn the_minimap_shows_and_moves_the_view() {
    let mut h = start();
    for (a, b) in [((300.0, 200.0), (420.0, 280.0)), ((1000.0, 500.0), (1100.0, 600.0))] {
        press(&mut h, Key::R);
        drag(&mut h, a.into(), b.into());
    }
    press(&mut h, Key::A);
    drag(&mut h, pos2(450.0, 300.0), pos2(900.0, 500.0));
    press(&mut h, Key::F);
    drag(&mut h, pos2(550.0, 520.0), pos2(850.0, 700.0));
    // from the menu, or with the button after the zoom
    menu(&mut h, "Edit");
    in_menu(&h, "Minimap").click();
    h.run_steps(3);
    assert!(h.state().prefs.minimap);
    h.get_by_role_and_label(TILE, "Minimap").click();
    h.run_steps(3);
    let image = egui::accesskit::Role::Image;
    assert!(!h.state().prefs.minimap && h.query_by_role_and_label(image, "Minimap").is_none());
    let b = h.get_by_role_and_label(TILE, "Minimap").rect();
    let plus = h.get_by_label(&shortcut("Zoom in (Ctrl++)")).rect();
    assert!(b.left() >= plus.right() && b.left() < plus.right() + 4.0 && b.top() == plus.top(), "{b:?} {plus:?}");
    h.get_by_role_and_label(TILE, "Minimap").click();
    h.run_steps(3);
    shot(&mut h, "minimap");
    let map = |h: &H| h.get_by_role_and_label(image, "Minimap").rect();
    let r = map(&h);
    assert_eq!(r.size(), vec2(200.0, 140.0));
    let zoom = h.get_by_label(&shortcut("Zoom in (Ctrl++)")).rect();
    assert!(r.left() < zoom.left() && r.bottom() < zoom.top(), "{r:?} {zoom:?}");
    // in the middle of what's in the window, larger, it's what the mouse holds
    h.state_mut().canvas.zoom_to(3.0);
    h.run_steps(2);
    shot(&mut h, "minimap-close");
    let middle = |h: &H| h.state().canvas.seen().center();
    let near = |a: Pt, b: Pt, d: f64| (a[0] - b[0]).abs() < d && (a[1] - b[1]).abs() < d;
    // a click beside it brings it there
    let to = [1050.0, 550.0];
    let at = h.state().on_minimap(r, to);
    let count = els(&h).len();
    click(&mut h, at);
    assert!(near(middle(&h), to, 1.0), "{:?}", middle(&h));
    // and it can be dragged from any place in it
    let from = middle(&h);
    let (a, b) = (h.state().on_minimap(r, from) + vec2(4.0, 3.0), h.state().on_minimap(r, [500.0, 300.0]) + vec2(4.0, 3.0));
    drag(&mut h, a, b);
    assert!(near(middle(&h), [500.0, 300.0], 12.0), "{:?}", middle(&h));
    // held outside, it goes on until the drawing is just out of sight
    let a = h.state().on_minimap(r, middle(&h));
    button(&mut h, a, PointerButton::Primary, true, Modifiers::NONE);
    h.event(Event::PointerMoved(pos2(r.right() + 6.0, a.y)));
    h.run_steps(3);
    let first = middle(&h)[0];
    for _ in 0..10 {
        h.run_steps(30);
    }
    let seen = h.state().canvas.seen();
    assert!(first < middle(&h)[0] && (seen.x1 - 1100.0).abs() < 5.0, "{first} {seen:?}");
    button(&mut h, pos2(r.right() + 6.0, a.y), PointerButton::Primary, false, Modifiers::NONE);
    // the wheel zooms around the middle
    let (before, z) = (middle(&h), h.state().canvas.zoom);
    h.event(Event::PointerMoved(r.center()));
    h.event(Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: vec2(0.0, -80.0),
        source: egui::MouseWheelSource::Unknown,
        phase: egui::TouchPhase::Move,
        modifiers: Modifiers::NONE,
    });
    h.run_steps(20);
    assert!(h.state().canvas.zoom < z && near(middle(&h), before, 0.5), "{}", h.state().canvas.zoom);
    // none of it went to the canvas
    assert_eq!(els(&h).len(), count);
    h.set_size(vec2(900.0, 450.0));
    h.run_steps(3);
    assert!(h.query_by_label("Minimap").is_none(), "there's no room for it, so no button either");
}

#[test]
fn the_minimap_is_hidden_at_each_start() {
    let dir = test_dir("minimap");
    // 1.4.0 kept it
    std::fs::write(dir.join("settings.json"), r#"{"minimap": true, "grid": true}"#).unwrap();
    let mut h = start_with(Some(dir.clone()), None);
    assert!(h.state().prefs.grid && !h.state().prefs.minimap);
    h.get_by_role_and_label(TILE, "Minimap").click();
    h.run_steps(3);
    assert!(h.state().shows_minimap());
    drop(h);
    let h = start_with(Some(dir.clone()), None);
    assert!(h.state().prefs.grid && !h.state().shows_minimap());
}

/// An entry of the open menu whose name is on a button elsewhere too: it's the widest.
fn in_menu<'a>(h: &'a H, name: &'a str) -> egui_kittest::Node<'a> {
    h.get_all_by_label(name).max_by(|a, b| a.rect().width().total_cmp(&b.rect().width())).expect(name)
}

/// Clicks a menu, or any other button.
fn menu(h: &mut H, name: &str) {
    h.get_by_label(name).click();
    h.run_steps(3);
}

#[test]
fn sticky_notes_are_placed_and_written_on() {
    let mut h = start();
    press(&mut h, Key::N);
    assert_eq!(h.state().tool, Tool::Note);
    shot(&mut h, "note-tool");
    click(&mut h, pos2(500.0, 350.0));
    assert!(h.state().canvas.editing.is_some(), "ready to type");
    let note = els(&h)[0].clone();
    assert_eq!((note.kind.clone(), note.x, note.y, note.width, note.height), (Kind::StickyNote, 375.0, 225.0, 250.0, 250.0));
    write(&mut h, "Buy milk and call the plumber");
    shot(&mut h, "note-typing");
    // far too much text: it gets smaller, then the note gets longer
    for _ in 0..8 {
        write(&mut h, " and a lot more words");
    }
    let small = els(&h)[1].clone();
    assert!(small.size() < 20.0 && small.base_size() == 20.0, "{}", small.size());
    assert_eq!(els(&h)[0].height, 250.0);
    for _ in 0..30 {
        write(&mut h, " and a lot more words");
    }
    assert!(els(&h)[0].height > 300.0 && els(&h)[1].size() == 16.0);
    shot(&mut h, "note-long");
    key(&mut h, Key::A, CTRL);
    write(&mut h, "Short");
    assert_eq!((els(&h)[0].height, els(&h)[1].size()), (250.0, 20.0));
    press(&mut h, Key::Escape);
    assert_eq!(h.state().tool, Tool::Select);

    // dragged out: square, and its own colour
    pause(&mut h);
    press(&mut h, Key::N);
    h.get_by_label("background #a5d8ff").click();
    h.run_steps(2);
    drag(&mut h, pos2(900.0, 300.0), pos2(760.0, 380.0));
    let blue = els(&h)[2].clone();
    assert_eq!((blue.x, blue.y, blue.width, blue.height), (760.0, 300.0, 140.0, 140.0));
    assert_eq!(blue.background_color, "#a5d8ff");
    press(&mut h, Key::Escape);
    assert_eq!(els(&h).len(), 3, "a note may be blank");
    assert_eq!(h.state().ed.style.background, "transparent");

    // its text keeps the note's colour
    h.get_by_label("stroke #e03131").click();
    h.run_steps(2);
    press(&mut h, Key::Enter);
    write(&mut h, "Red");
    press(&mut h, Key::Escape);
    let label = els(&h).into_iter().find(|e| e.source_text() == "Red").unwrap();
    assert_eq!(label.stroke_color, "#e03131");
    // a corner scales the text as well
    drag(&mut h, pos2(906.0, 446.0), pos2(1046.0, 586.0));
    let label = els(&h).into_iter().find(|e| e.source_text() == "Red").unwrap();
    assert_eq!((els(&h)[2].width, els(&h)[2].height, label.size()), (280.0, 280.0, 40.0));
    shot(&mut h, "notes");
    // and it's all in the file
    let again = Scene::parse(&h.state().ed.scene.to_file()).unwrap();
    assert_eq!(again.elements[2].base_height(), 280.0);
    for _ in 0..3 {
        key(&mut h, Key::Z, CTRL);
    }
    assert_eq!(els(&h).len(), 3);
}

#[test]
fn a_lasso_selects_what_it_surrounds() {
    let mut h = start();
    for x in [300.0, 500.0, 700.0] {
        press(&mut h, Key::R);
        drag(&mut h, pos2(x, 300.0), pos2(x + 100.0, 400.0));
    }
    menu(&mut h, "Lasso selection");
    assert_eq!(h.state().tool, Tool::Lasso);
    let path = [pos2(280.0, 280.0), pos2(620.0, 270.0), pos2(640.0, 420.0), pos2(290.0, 430.0)];
    h.event(Event::PointerMoved(path[0]));
    h.step();
    button(&mut h, path[0], PointerButton::Primary, true, Modifiers::NONE);
    for p in &path[1..] {
        h.event(Event::PointerMoved(*p));
        h.step();
    }
    assert_eq!(h.state().ed.selected.len(), 2);
    shot(&mut h, "lasso");
    button(&mut h, path[3], PointerButton::Primary, false, Modifiers::NONE);
    assert_eq!(h.state().ed.selected.len(), 2);
    // crossing one doesn't count
    pause(&mut h);
    click(&mut h, pos2(1000.0, 600.0));
    assert!(h.state().ed.selected.is_empty());
    drag_with(&mut h, &[pos2(680.0, 280.0), pos2(820.0, 280.0), pos2(750.0, 430.0)], Modifiers::NONE);
    assert!(h.state().ed.selected.is_empty());
    // the selection moves as usual, and the selection button switches to the lasso
    press(&mut h, Key::V);
    h.get_by_label("Selection (V or 1)").click();
    h.run_steps(2);
    assert_eq!(h.state().tool, Tool::Lasso);
}

#[test]
fn strokes_become_shapes() {
    let mut h = start();
    key(&mut h, Key::X, Modifiers::SHIFT);
    assert_eq!(h.state().tool, Tool::Sketch);
    let stroke = |h: &mut H, pts: &[Pos2]| {
        h.event(Event::PointerMoved(pts[0]));
        h.step();
        button(h, pts[0], PointerButton::Primary, true, Modifiers::NONE);
        for w in pts.windows(2) {
            let n = ((w[1] - w[0]).length() / 6.0).ceil() as usize;
            for i in 1..=n {
                h.event(Event::PointerMoved(w[0] + (w[1] - w[0]) * (i as f32 / n as f32)));
            }
            h.step();
        }
    };
    let up = |h: &mut H, p: Pos2| button(h, p, PointerButton::Primary, false, Modifiers::NONE);
    let rect = [pos2(300.0, 300.0), pos2(500.0, 303.0), pos2(498.0, 420.0), pos2(302.0, 418.0), pos2(301.0, 305.0)];
    stroke(&mut h, &rect);
    assert_eq!(els(&h).len(), 1, "a preview");
    shot(&mut h, "sketch");
    up(&mut h, rect[4]);
    assert_eq!((els(&h)[0].kind.clone(), els(&h)[0].opacity), (Kind::Rectangle, 100.0));
    let round: Vec<Pos2> = (0..=50)
        .map(|i| (i as f32 / 50.0 * std::f32::consts::TAU).sin_cos())
        .map(|(y, x)| pos2(850.0 + x * 80.0, 360.0 + y * 60.0))
        .collect();
    stroke(&mut h, &round);
    up(&mut h, round[50]);
    assert_eq!(els(&h)[1].kind, Kind::Ellipse);
    // a line between them connects them
    let line = [pos2(505.0, 360.0), pos2(765.0, 360.0)];
    stroke(&mut h, &line);
    up(&mut h, line[1]);
    let arrow = els(&h)[2].clone();
    assert_eq!(arrow.kind, Kind::Arrow);
    assert!(arrow.start_binding.is_some() && arrow.end_binding.is_some());
    // a scribble is nothing
    let zigzag = [pos2(400.0, 600.0), pos2(440.0, 690.0), pos2(480.0, 600.0), pos2(520.0, 690.0), pos2(560.0, 600.0)];
    stroke(&mut h, &zigzag);
    up(&mut h, zigzag[4]);
    assert_eq!((els(&h).len(), h.state().tool), (3, Tool::Sketch));
    shot(&mut h, "sketched");
    key(&mut h, Key::Z, CTRL);
    assert_eq!(els(&h).len(), 2);
}

#[test]
fn the_bucket_fills_what_lines_enclose() {
    let mut h = start();
    press(&mut h, Key::R);
    drag(&mut h, pos2(300.0, 250.0), pos2(600.0, 450.0));
    press(&mut h, Key::O);
    drag(&mut h, pos2(500.0, 300.0), pos2(800.0, 550.0));
    press(&mut h, Key::B);
    click(&mut h, pos2(550.0, 400.0));
    assert_eq!(els(&h).len(), 3);
    let paint = els(&h)[0].clone();
    assert_eq!((paint.kind.clone(), paint.background_color.as_str()), (Kind::Line, "#b2f2bb"));
    press(&mut h, Key::B);
    pause(&mut h);
    click(&mut h, pos2(350.0, 300.0));
    assert_eq!(els(&h).len(), 4);
    let img = shot(&mut h, "bucket");
    assert_eq!(img.get_pixel(550, 400).0, [0xb2, 0xf2, 0xbb, 255]);
    assert_eq!(img.get_pixel(320, 400).0, [0xa5, 0xd8, 0xff, 255]);
    assert_eq!(img.get_pixel(700, 500).0, [255, 255, 255, 255]);
    // again: another colour, not another element
    pause(&mut h);
    click(&mut h, pos2(550.0, 400.0));
    assert_eq!(els(&h).len(), 4);
    let colors: Vec<_> = els(&h).iter().map(|e| e.background_color.clone()).collect();
    assert_eq!(colors.iter().filter(|c| *c == "#a5d8ff").count(), 2, "{colors:?}");
    // nothing to fill
    pause(&mut h);
    click(&mut h, pos2(1000.0, 200.0));
    assert_eq!(els(&h).len(), 4);
    assert_eq!(h.state().tool, Tool::Fill);
    shot(&mut h, "bucket-open");
}

#[test]
fn the_laser_leaves_nothing_behind() {
    let mut h = start();
    press(&mut h, Key::K);
    drag(&mut h, pos2(400.0, 300.0), pos2(700.0, 420.0));
    let red = |img: &image::RgbaImage| img.pixels().filter(|p| p.0 == [255, 0, 0, 255]).count();
    let img = shot(&mut h, "laser");
    assert!(red(&img) > 300, "{}", red(&img));
    h.run_steps(80);
    let img = shot(&mut h, "laser-gone");
    assert!(red(&img) < 80, "only the dot: {}", red(&img));
    assert!(els(&h).is_empty() && !h.state().ed.can_undo());
    assert_eq!(h.state().tool, Tool::Laser);
}

#[test]
fn web_pages_are_embedded_by_address() {
    let mut h = start();
    menu(&mut h, "Web embed");
    drag(&mut h, pos2(400.0, 250.0), pos2(750.0, 450.0));
    assert!(matches!(h.state().dialog, Some(Dialog::Address { .. })));
    h.run_steps(3);
    write(&mut h, "javascript:alert(1)");
    h.get_by_label("OK").click();
    h.run_steps(3);
    assert!(h.state().dialog.is_some() && els(&h)[0].link.is_none());
    shot(&mut h, "embed-dialog");
    if let Some(Dialog::Address { text, .. }) = &mut h.state_mut().dialog {
        *text = "example.com/page".into();
    }
    h.run_steps(2);
    h.get_by_label("OK").click();
    h.run_steps(3);
    assert!(h.state().dialog.is_none());
    assert_eq!(els(&h)[0].link.as_deref(), Some("https://example.com/page"));
    let file = h.state().ed.scene.to_file();
    assert!(file.contains("\"embeddable\""));
    shot(&mut h, "embed");
}

#[test]
fn the_toolbar_has_the_ticked_tools() {
    let mut h = start();
    h.get_by_label("Bucket fill (B)").click();
    h.run_steps(3);
    assert_eq!(h.state().tool, Tool::Fill);
    h.get_by_label("Laser pointer (K)").click();
    h.run_steps(3);
    assert_eq!(h.state().tool, Tool::Laser);
    // the hand and the eraser go back to what was before
    press(&mut h, Key::E);
    press(&mut h, Key::E);
    assert_eq!(h.state().tool, Tool::Laser);
    // A again changes the arrow
    press(&mut h, Key::A);
    let first = h.state().ed.style.arrow;
    press(&mut h, Key::A);
    assert_ne!(h.state().ed.style.arrow, first);
    shot(&mut h, "arrow-hint");

    // the menu stays open while tools are ticked off
    menu(&mut h, "Tools");
    for tool in ["Bucket fill", "Laser pointer", "Frame tool"] {
        h.get_by_label(tool).click();
        h.run_steps(3);
    }
    shot(&mut h, "menu-tools");
    assert!(h.query_by_label("Bucket fill (B)").is_none());
    h.get_by_label("Frame tool").click();
    h.run_steps(3);
    assert_eq!(h.state().prefs.hidden_tools, [Tool::Fill, Tool::Laser]);
    press(&mut h, Key::Escape);
    h.get_by_label("Frame tool (F)");
    press(&mut h, Key::B);
    assert_eq!(h.state().tool, Tool::Fill, "its key still works");

    // a low window gets several columns, not a toolbar that's cut off
    h.set_size(vec2(900.0, 420.0));
    h.state_mut().prefs.hidden_tools.clear();
    h.run_steps(3);
    let r = h.get_by_label("Laser pointer (K)").rect();
    assert!(r.max.y < 420.0 && r.min.x > 34.0, "{r:?}");
    shot(&mut h, "low-window");
}

#[test]
fn preferences_are_kept() {
    let dir = std::env::temp_dir().join(format!("excalidraw-rs-prefs-{}", new_id()));
    let mut h = start_with(Some(dir.clone()), None);
    menu(&mut h, "Edit");
    h.get_by_label(&shortcut("Preferences Ctrl+,")).click();
    h.run_steps(3);
    shot(&mut h, "prefs-appearance");
    h.get_by_label("Dark mode").click();
    h.run_steps(3);
    h.get_by_label("canvas #f5faff").click();
    h.run_steps(3);
    assert!(h.state().prefs.dark);
    assert_eq!(h.state().ed.scene.background(), "#f5faff");
    h.get_by_label("Keyboard shortcuts").click();
    h.run_steps(3);
    shot(&mut h, "prefs-shortcuts");
    system_fonts(&h);
    h.get_by_label("Language").click();
    h.run_steps(3);
    h.get_by_label("Français").click();
    h.run_steps(3);
    h.get_by_label("Fermer").click();
    h.run_steps(3);
    assert!(h.state().dialog.is_none());
    menu(&mut h, "Outils");
    h.get_by_label("Losange").click();
    h.run_steps(3);
    drop(h);
    let h = start_with(Some(dir.clone()), None);
    h.get_by_label_contains("Flèche (A ou 5)");
    assert!(h.query_by_label_contains("Losange").is_none());
    drop(h);
    std::fs::remove_dir_all(&dir).unwrap();
}

/// Any shortcut can be changed, but two things never get the same one.
#[test]
fn shortcuts_can_be_changed() {
    use excalidraw_rs::app::Page;
    use excalidraw_rs::keys::Action;
    let dir = std::env::temp_dir().join(format!("excalidraw-rs-keys-{}", new_id()));
    let mut h = start_with(Some(dir.clone()), None);
    let keys = |h: &H, a: Action| h.state().keys(a);
    let (rectangle, line) = (Action::Tool(Tool::Rectangle), Action::Tool(Tool::Line));
    key(&mut h, Key::Questionmark, Modifiers::SHIFT);
    assert!(matches!(h.state().dialog, Some(Dialog::Preferences(Page::Shortcuts))));
    let change = |h: &mut H, label: &str| {
        h.get_by_label(label).click();
        h.run_steps(3);
        assert!(h.state().recording.action.is_some(), "{label}");
    };
    // Ctrl alone is only the start of it
    change(&mut h, "Rectangle: R");
    key(&mut h, Key::ControlLeft, CTRL);
    assert!(h.state().recording.action.is_some());
    key(&mut h, Key::J, CTRL);
    assert_eq!(keys(&h, rectangle), shortcut("Ctrl+J"));
    assert!(h.state().recording.action.is_none());

    // what's taken stays with what has it
    change(&mut h, "Line: L");
    press(&mut h, Key::D);
    assert_eq!((keys(&h, line), keys(&h, Action::Tool(Tool::Diamond))), ("L".into(), "D".into()));
    h.get_by_label("D is already used for “Diamond”.");
    shot(&mut h, "keys-taken");
    // Esc leaves it as it is, and the page open
    press(&mut h, Key::Escape);
    assert!(h.state().recording.action.is_none() && h.state().dialog.is_some());
    assert!(h.query_by_label("Use it here instead").is_none());
    // unless it's wanted
    change(&mut h, "Line: L");
    press(&mut h, Key::D);
    h.get_by_label("Use it here instead").click();
    h.run_steps(3);
    assert_eq!((keys(&h, line), keys(&h, Action::Tool(Tool::Diamond))), ("D".into(), String::new()));
    // its own is taken now, so it can't just go back to that
    h.get_by_label("Reset: Diamond").click();
    h.run_steps(3);
    assert_eq!((keys(&h, line), keys(&h, Action::Tool(Tool::Diamond))), ("D".into(), String::new()));
    h.get_by_label("D is already used for “Line”.");

    // some can't be used at all, and don't do what they do otherwise
    change(&mut h, "Ellipse: O");
    for (event, name) in [(Event::Copy, "Ctrl+C"), (Event::Paste("x".into()), "Ctrl+V")] {
        h.event(event);
        h.run_steps(2);
        h.get_by_label(&format!("{} can't be used as a shortcut here.", shortcut(name)));
    }
    for k in [Key::Enter, Key::Space, Key::Tab, Key::ArrowLeft] {
        press(&mut h, k);
        assert_eq!(keys(&h, Action::Tool(Tool::Ellipse)), "O", "{k:?}");
        assert!(h.state().recording.action.is_some(), "{k:?}");
    }
    press(&mut h, Key::Backspace);
    assert_eq!(keys(&h, Action::Tool(Tool::Ellipse)), "");
    shot(&mut h, "keys-changed");
    h.get_by_label(&shortcut("Zoom in: Ctrl++")).scroll_to_me();
    h.run_steps(5);
    shot(&mut h, "keys-view");
    h.get_by_label(&shortcut("New: Ctrl+N")).scroll_to_me();
    h.run_steps(5);
    shot(&mut h, "keys-editor");
    press(&mut h, Key::Escape);
    assert!(h.state().dialog.is_none() && els(&h).is_empty());

    // they do what they say, and the old ones nothing
    for (k, m, tool) in [
        (Key::R, Modifiers::NONE, Tool::Select),
        (Key::O, Modifiers::NONE, Tool::Select),
        (Key::J, CTRL, Tool::Rectangle),
        (Key::D, Modifiers::NONE, Tool::Line),
        (Key::L, Modifiers::NONE, Tool::Line),
    ] {
        key(&mut h, k, m);
        assert_eq!(h.state().tool, tool, "{k:?}");
    }
    h.get_by_label(&shortcut("Rectangle (Ctrl+J)"));
    press(&mut h, Key::M);
    assert!(matches!(h.state().dialog, Some(Dialog::Describe)));
    press(&mut h, Key::Escape);
    assert!(h.state().dialog.is_none());
    h.get_by_label("Line (D)");
    h.get_by_label("Diamond");
    drop(h);

    // they're kept
    let mut h = start_with(Some(dir.clone()), None);
    assert_eq!((keys(&h, rectangle), keys(&h, line)), (shortcut("Ctrl+J"), "D".into()));
    h.state_mut().dialog = Some(Dialog::Preferences(Page::Shortcuts));
    h.run_steps(3);
    h.get_by_label("Reset all shortcuts").click();
    h.run_steps(3);
    assert_eq!((keys(&h, rectangle), keys(&h, line), keys(&h, Action::Tool(Tool::Diamond))), ("R".into(), "L".into(), "D".into()));
    drop(h);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn ctrl_comma_opens_the_preferences() {
    use excalidraw_rs::app::Page;
    let mut h = start();
    let open = |h: &H| matches!(h.state().dialog, Some(Dialog::Preferences(Page::Appearance)));
    key(&mut h, Key::Comma, CTRL);
    assert!(open(&h) && h.state().tool == Tool::Select);
    press(&mut h, Key::Escape);
    assert!(h.state().dialog.is_none());
    // from a text as well, which is kept
    press(&mut h, Key::T);
    click(&mut h, pos2(400.0, 300.0));
    write(&mut h, "words");
    key(&mut h, Key::Comma, CTRL);
    assert!(open(&h));
    assert_eq!(els(&h)[0].text.as_deref(), Some("words"));
}

/// The instructions name the user's shortcut, and can be left out.
#[test]
fn hints_can_be_hidden() {
    use excalidraw_rs::keys::Action;
    let dir = std::env::temp_dir().join(format!("excalidraw-rs-hints-{}", new_id()));
    let mut h = start_with(Some(dir.clone()), None);
    let there = |h: &H, s: &str| h.query_by_label_contains(s).is_some();
    press(&mut h, Key::A);
    assert!(there(&h, "Press A again to change arrow type"));
    h.state_mut().prefs.keys.set(Action::Tool(Tool::Arrow), None);
    h.run_steps(2);
    assert!(there(&h, "Click to start multiple points") && !there(&h, "again to change arrow type"));
    menu(&mut h, "Edit");
    h.get_by_label(&shortcut("Preferences Ctrl+,")).click();
    h.run_steps(3);
    h.get_by_label("Toolbar hints").click();
    h.run_steps(3);
    h.get_by_label("Close").click();
    h.run_steps(3);
    assert_eq!(h.state().tool, Tool::Arrow);
    assert!(!there(&h, "Click to start multiple points"));
    shot(&mut h, "no-hints");
    drop(h);
    let mut h = start_with(Some(dir.clone()), None);
    press(&mut h, Key::L);
    assert!(!there(&h, "Click to start multiple points"));
    drop(h);
    std::fs::remove_dir_all(&dir).unwrap();
}

/// Mostly to look at: scripts that are written from right to left, or need other fonts.
#[test]
fn other_scripts_are_drawn() {
    use excalidraw_rs::app::Page;
    let mut h = start();
    system_fonts(&h);
    press(&mut h, Key::R);
    drag(&mut h, pos2(400.0, 250.0), pos2(600.0, 400.0));
    for code in ["ar-SA", "he-IL", "hi-IN", "ja-JP", "de-DE"] {
        excalidraw_rs::lang::set(code);
        h.state_mut().prefs.language = code.into();
        shot(&mut h, &format!("lang-{code}"));
    }
    h.state_mut().dialog = Some(Dialog::Preferences(Page::Language));
    shot(&mut h, "prefs-language");
    excalidraw_rs::lang::set("ar-SA");
    h.state_mut().dialog = Some(Dialog::ClearCanvas);
    shot(&mut h, "lang-ar-clear");
}

/// Nothing shows in English that has a translation, and every language can be drawn.
/// However far away the drawing is, however fast the mouse is, and wherever it passes.
#[test]
fn the_eraser_misses_nothing_it_passes() {
    let mut h = start();
    let kinds = [Kind::Rectangle, Kind::Diamond, Kind::Ellipse, Kind::Line, Kind::Arrow, Kind::Freedraw];
    for (zoom, jump) in [(0.1, 7.0), (0.37, 45.0), (1.0, 900.0), (3.0, 45.0)] {
        h.state_mut().canvas.zoom_to(zoom);
        for (i, kind) in kinds.iter().enumerate() {
            let left = 400.0 + 120.0 * i as f32;
            let (a, b) = (h.state().canvas.to_scene(pos2(left, 300.0)), h.state().canvas.to_scene(pos2(left + 90.0, 450.0)));
            let mut e = Element::new(kind.clone());
            (e.x, e.y, e.width, e.height, e.stroke_width) = (a[0], a[1], b[0] - a[0], b[1] - a[1], 1.0);
            if e.has_points() {
                e.points = vec![[0.0, 0.0], [e.width, e.height]];
            }
            h.state_mut().ed.add(e);
        }
        h.state_mut().tool = Tool::Eraser;
        let mut way = vec![pos2(350.0, 380.0)];
        while way[way.len() - 1].x < 1150.0 {
            way.push(way[way.len() - 1] + vec2(jump, 0.1));
        }
        drag_with(&mut h, &way, Modifiers::NONE);
        assert!(els(&h).is_empty(), "at {zoom}: {:?}", els(&h).iter().map(|e| e.kind.clone()).collect::<Vec<_>>());
    }
    // beside it nothing is taken away, nor what a frame hides
    h.state_mut().canvas.zoom_to(1.0);
    press(&mut h, Key::R);
    drag(&mut h, pos2(500.0, 300.0), pos2(700.0, 450.0));
    press(&mut h, Key::E);
    drag(&mut h, pos2(480.0, 200.0), pos2(480.0, 600.0));
    drag(&mut h, pos2(550.0, 340.0), pos2(650.0, 420.0));
    assert_eq!(els(&h).len(), 1);
    let mut frame = Element::new(Kind::Frame);
    let at = h.state().canvas.to_scene(pos2(600.0, 250.0));
    (frame.x, frame.y, frame.width, frame.height) = (at[0], at[1], 200.0, 250.0);
    let frame = h.state_mut().ed.add(frame);
    let id = els(&h).iter().find(|e| e.kind == Kind::Rectangle).unwrap().id.clone();
    h.state_mut().ed.edit(&id, |e| e.frame_id = Some(frame));
    drag(&mut h, pos2(550.0, 200.0), pos2(550.0, 600.0));
    assert_eq!(els(&h).len(), 2);
    drag(&mut h, pos2(650.0, 270.0), pos2(650.0, 480.0));
    assert_eq!(els(&h).iter().map(|e| e.kind.clone()).collect::<Vec<_>>(), [Kind::Frame]);
}

/// By the button, the menu or a shortcut, and opened from the drawing.
#[test]
fn shapes_can_have_links() {
    use excalidraw_rs::keys::{Action, Combo};
    let has = |h: &H, s: &str| h.query_all_by_label_contains(s).next().is_some();
    let mut h = start();
    let link = |h: &H| els(h)[0].link.clone();
    press(&mut h, Key::R);
    drag(&mut h, pos2(500.0, 300.0), pos2(700.0, 450.0));
    assert_eq!(h.state().keys(Action::Link), shortcut("Ctrl+K"));
    h.get_by_label(&shortcut("Link (Ctrl+K)")).click();
    h.run_steps(3);
    // what's typed isn't a shortcut, and it's completed
    write(&mut h, "excalidraw.com/dr");
    shot(&mut h, "link-writing");
    key(&mut h, Key::Enter, Modifiers::NONE);
    assert_eq!(link(&h).as_deref(), Some("https://excalidraw.com/dr"));
    assert!(h.state().canvas.editing.is_none() && els(&h).len() == 1 && h.state().tool == Tool::Select);
    // it's shown while the mouse is on the shape
    h.event(Event::PointerMoved(pos2(600.0, 301.0)));
    h.run_steps(3);
    shot(&mut h, "link-shown");
    h.get_by_label("https://excalidraw.com/dr").click();
    h.run_steps(3);
    assert_eq!(h.state_mut().opened.take().as_deref(), Some("https://excalidraw.com/dr"));
    h.event(Event::PointerMoved(pos2(1000.0, 700.0)));
    for _ in 0..60 {
        h.step();
    }
    assert!(!has(&h, "https://excalidraw.com/dr"));
    // Esc keeps what was written too, as in the original, and the shape stays selected
    h.event(Event::PointerMoved(pos2(600.0, 301.0)));
    h.run_steps(3);
    h.get_all_by_label("Edit").find(|b| b.rect().top() > 100.0).unwrap().click();
    h.run_steps(3);
    write(&mut h, "example.com");
    key(&mut h, Key::Escape, Modifiers::NONE);
    assert_eq!((link(&h).as_deref(), h.state().ed.selected.len()), (Some("https://example.com"), 1));
    key(&mut h, Key::Z, CTRL);
    assert_eq!(link(&h).as_deref(), Some("https://excalidraw.com/dr"));

    // the icon at the corner opens it once it isn't selected
    let corner = pos2(708.0, 292.0);
    pause(&mut h);
    click(&mut h, corner);
    assert_eq!(h.state().opened, None);
    pause(&mut h);
    click(&mut h, pos2(1000.0, 650.0));
    assert!(h.state().ed.selected.is_empty());
    h.event(Event::PointerMoved(corner));
    for _ in 0..40 {
        h.step();
    }
    assert!(has(&h, "https://excalidraw.com/dr"), "the link by the mouse");
    shot(&mut h, "link-icon");
    h.state_mut().prefs.dark = true;
    shot(&mut h, "link-icon-dark");
    h.state_mut().prefs.dark = false;
    pause(&mut h);
    click(&mut h, corner);
    assert_eq!(h.state_mut().opened.take().as_deref(), Some("https://excalidraw.com/dr"));
    assert!(h.state().ed.selected.is_empty());
    // a drag from there doesn't, nor a click with a tool that draws
    pause(&mut h);
    drag(&mut h, corner, pos2(800.0, 200.0));
    press(&mut h, Key::T);
    click(&mut h, corner);
    key(&mut h, Key::Escape, Modifiers::NONE);
    press(&mut h, Key::V);
    assert_eq!((h.state().opened.as_deref(), els(&h).len()), (None, 1));
    // in view mode all of the shape does
    key(&mut h, Key::R, Modifiers::ALT);
    pause(&mut h);
    click(&mut h, pos2(600.0, 380.0));
    assert_eq!(h.state_mut().opened.take().as_deref(), Some("https://excalidraw.com/dr"));
    key(&mut h, Key::R, Modifiers::ALT);

    // a program is never started
    let id = els(&h)[0].id.clone();
    h.state_mut().ed.edit(&id, |e| e.link = Some("file:///C:/Windows/System32/calc.exe".into()));
    pause(&mut h);
    click(&mut h, corner);
    assert_eq!(h.state().opened, None);
    assert!(h.state().toast.is_some());
    // with a shortcut of the user's own, and clicking elsewhere keeps it
    h.state_mut().prefs.keys.set(Action::Link, Some(Combo::new(Key::L, CTRL)));
    click(&mut h, pos2(600.0, 301.0));
    key(&mut h, Key::L, CTRL);
    write(&mut h, "excalidraw.com");
    pause(&mut h);
    click(&mut h, pos2(1000.0, 650.0));
    assert_eq!(link(&h).as_deref(), Some("https://excalidraw.com"));
    // and removed
    pause(&mut h);
    click(&mut h, pos2(600.0, 301.0));
    h.run_steps(3);
    h.get_by_label("Remove").click();
    h.run_steps(3);
    assert_eq!(link(&h), None);
    // with several there's no button
    h.state_mut().ed.duplicate([200.0, 200.0]);
    h.state_mut().ed.select_all();
    h.run_steps(3);
    assert!(h.query_by_label("Link").is_none());
}

/// The button among the actions, for lines and arrows that have points.
#[test]
fn arrows_are_edited_with_a_button() {
    use excalidraw_rs::keys::{Action, Combo};
    let has = |h: &H, s: &str| h.query_all_by_label_contains(s).next().is_some();
    let mut h = start();
    press(&mut h, Key::A);
    drag(&mut h, pos2(500.0, 300.0), pos2(700.0, 450.0));
    h.get_by_label(&shortcut("Edit arrow (Ctrl+Enter)")).click();
    h.run_steps(3);
    assert!(h.state().line_editing().is_some());
    shot(&mut h, "edit-arrow");
    h.get_by_label(&shortcut("Edit arrow (Ctrl+Enter)")).click();
    h.run_steps(3);
    assert!(h.state().line_editing().is_none());
    // with the keys too, and a line as well
    key(&mut h, Key::Enter, CTRL);
    assert!(h.state().line_editing().is_some());
    key(&mut h, Key::Enter, CTRL);
    assert!(h.state().line_editing().is_none());
    press(&mut h, Key::L);
    drag(&mut h, pos2(500.0, 600.0), pos2(700.0, 650.0));
    key(&mut h, Key::Enter, CTRL);
    assert!(h.state().line_editing().is_some());
    key(&mut h, Key::Enter, CTRL);
    h.state_mut().ed.undo();
    click(&mut h, pos2(600.0, 375.0));
    h.state_mut().prefs.keys.set(Action::EditLine, Some(Combo::new(Key::E, CTRL)));
    key(&mut h, Key::E, CTRL);
    assert!(h.state().line_editing().is_some());
    key(&mut h, Key::E, CTRL);
    assert!(h.state().line_editing().is_none());
    press(&mut h, Key::L);
    drag(&mut h, pos2(800.0, 300.0), pos2(900.0, 450.0));
    assert!(has(&h, "Edit line"));
    press(&mut h, Key::R);
    drag(&mut h, pos2(1000.0, 300.0), pos2(1100.0, 450.0));
    assert!(!has(&h, "Edit line") && !has(&h, "Edit arrow"));
    // not one with corners
    press(&mut h, Key::A);
    h.state_mut().ed.style.arrow = ArrowType::Elbow;
    drag(&mut h, pos2(500.0, 500.0), pos2(700.0, 600.0));
    assert!(!has(&h, "Edit arrow"));
}

/// Whichever way it's made, also after the last one was closed.
#[test]
fn a_new_tab_keeps_the_tool() {
    let mut h = start();
    press(&mut h, Key::P);
    key(&mut h, Key::N, CTRL);
    assert_eq!((h.state().tab_count(), h.state().tool), (2, Tool::Draw));
    drag_with(&mut h, &[pos2(400.0, 300.0), pos2(450.0, 250.0), pos2(500.0, 320.0)], Modifiers::NONE);
    assert_eq!(els(&h)[0].kind, Kind::Freedraw);
    press(&mut h, Key::E);
    h.get_by_label(&shortcut("New (Ctrl+N)")).click();
    h.run_steps(3);
    assert_eq!((h.state().tab_count(), h.state().tool), (3, Tool::Eraser));
    press(&mut h, Key::R);
    key(&mut h, Key::Tab, CTRL);
    assert_eq!(h.state().tool, Tool::Rectangle);
    let ctx = h.ctx.clone();
    while h.state().tab_count() > 0 {
        h.state_mut().ed = Default::default();
        h.state_mut().close_tab(&ctx, 0);
        h.state_mut().dialog = None;
        h.run_steps(2);
        if h.state().tab_count() == 1 {
            h.state_mut().show_tab(0);
        }
    }
    key(&mut h, Key::N, CTRL);
    assert_eq!((h.state().tab_count(), h.state().tool), (1, Tool::Rectangle));
    drag(&mut h, pos2(400.0, 200.0), pos2(600.0, 320.0));
    assert_eq!(els(&h)[0].kind, Kind::Rectangle);
}

/// The shortcuts are found by their names and by their keys.
#[test]
fn shortcuts_are_searched() {
    use excalidraw_rs::keys::Action;
    let mut h = start();
    key(&mut h, Key::Questionmark, Modifiers::SHIFT);
    let search = |h: &mut H, text: &str| {
        h.state_mut().keys_search.clear();
        h.run_steps(2);
        h.get_by_role(egui::accesskit::Role::TextInput).click();
        h.run_steps(2);
        write(h, text);
        h.run_steps(3);
    };
    let has = |h: &H, label: &str| h.query_by_label(label).is_some();
    assert!(has(&h, "Reset all shortcuts") && has(&h, "Rectangle: R") && !has(&h, "Clear search"));
    // by a part of the name, in any case, with only the sections that have some
    search(&mut h, "RECT");
    assert_eq!(h.state().tool, Tool::Select, "typing isn't a shortcut");
    assert!(has(&h, "Rectangle: R") && !has(&h, "Line: L") && !has(&h, "Editor"));
    // it's under the button, and both stay
    let (button, field) = (h.get_by_label("Reset all shortcuts").rect(), h.get_by_role(egui::accesskit::Role::TextInput).rect());
    assert!(field.top() > button.bottom() && h.get_by_label("Rectangle: R").rect().top() > field.bottom());
    shot(&mut h, "keys-search");
    // by the keys, those that can't be changed too
    search(&mut h, &shortcut("Ctrl+Z").to_lowercase());
    assert!(has(&h, &shortcut("Undo: Ctrl+Z")) && !has(&h, "Rectangle: R"));
    search(&mut h, &shortcut("Ctrl zoom").to_lowercase());
    assert!(has(&h, &shortcut("Zoom in: Ctrl++")) && !has(&h, &shortcut("Undo: Ctrl+Z")));
    search(&mut h, "paste");
    assert!(has(&h, "Paste") && has(&h, &shortcut("Ctrl+V")));
    shot(&mut h, "keys-search-fixed");
    search(&mut h, "qqq");
    assert!(has(&h, "No matches found..."));
    h.get_by_label("Clear search").click();
    h.run_steps(3);
    assert!(h.state().keys_search.is_empty() && has(&h, "Line: L"));
    // what's found can be changed, and Esc first ends that, then clears the search, then closes
    search(&mut h, "rectangle");
    h.get_by_label("Rectangle: R").click();
    h.run_steps(3);
    assert!(h.state().recording.action.is_some());
    press(&mut h, Key::Escape);
    assert!(h.state().recording.action.is_none() && h.state().keys_search == "rectangle");
    h.get_by_label("Rectangle: R").click();
    h.run_steps(3);
    key(&mut h, Key::J, CTRL);
    assert_eq!(h.state().keys(Action::Tool(Tool::Rectangle)), shortcut("Ctrl+J"));
    assert_eq!(h.state().keys_search, "rectangle");
    press(&mut h, Key::Escape);
    assert!(h.state().keys_search.is_empty() && h.state().dialog.is_some());
    press(&mut h, Key::Escape);
    assert!(h.state().dialog.is_none());
}

/// It asks first, and its shortcut can be changed.
#[test]
fn the_canvas_is_cleared_with_a_shortcut() {
    let mut h = start();
    // nothing happens to it while it can only be looked at
    draw_box(&mut h, pos2(400.0, 200.0), "one");
    key(&mut h, Key::R, Modifiers::ALT);
    key(&mut h, Key::Delete, CTRL);
    assert!(h.state().dialog.is_none());
    key(&mut h, Key::R, Modifiers::ALT);
    // in a text it's for the text
    click(&mut h, pos2(900.0, 500.0));
    press(&mut h, Key::T);
    click(&mut h, pos2(900.0, 500.0));
    write(&mut h, "two");
    key(&mut h, Key::Delete, CTRL);
    assert!(h.state().dialog.is_none());
    press(&mut h, Key::Escape);
    let count = els(&h).len();
    key(&mut h, Key::Delete, CTRL);
    assert!(matches!(h.state().dialog, Some(Dialog::ClearCanvas)));
    h.get_by_label("Cancel").click();
    h.run_steps(3);
    assert!(h.state().dialog.is_none() && els(&h).len() == count);
    menu(&mut h, "Edit");
    shot(&mut h, "menu-edit-clear");
    h.get_by_label(&shortcut("Clear canvas Ctrl+Delete"));
    press(&mut h, Key::Escape);
    // with other keys
    key(&mut h, Key::Questionmark, Modifiers::SHIFT);
    h.state_mut().keys_search = "clear".into();
    h.run_steps(3);
    h.get_by_label(&shortcut("Clear canvas: Ctrl+Delete")).click();
    h.run_steps(3);
    key(&mut h, Key::Backspace, CTRL);
    h.get_by_label(&shortcut("Clear canvas: Ctrl+Backspace"));
    shot(&mut h, "keys-clear");
    h.state_mut().dialog = None;
    key(&mut h, Key::Delete, CTRL);
    assert!(h.state().dialog.is_none());
    key(&mut h, Key::Backspace, CTRL);
    h.get_by_label("Clear").click();
    h.run_steps(3);
    assert!(els(&h).is_empty());
    key(&mut h, Key::Z, CTRL);
    assert_eq!(els(&h).len(), count);
}

#[test]
fn every_language_has_all_pages() {
    use excalidraw_rs::app::Page;
    let dir = std::env::temp_dir().join(format!("excalidraw-rs-languages-{}", new_id()));
    let mut h = start_with(Some(dir.clone()), None);
    system_fonts(&h);
    for l in &excalidraw_rs::lang::LANGUAGES[1..] {
        excalidraw_rs::lang::set(l.code);
        h.state_mut().prefs.language = l.code.into();
        h.state_mut().dialog = Some(Dialog::Preferences(Page::Ai));
        shot(&mut h, &format!("ai-{}", l.code));
        // long words don't make the page wider
        let get = h.get_by_label(excalidraw_rs::lang::t("app.get_key", "")).rect().right();
        let close = h.get_by_label(excalidraw_rs::lang::t("buttons.close", "")).rect().right();
        assert!(get < close && close < 1095.0, "{}: {get} {close}", l.code);
        if matches!(l.code, "ar-SA" | "he-IL" | "de-DE" | "hu-HU" | "ja-JP" | "ru-RU") {
            h.state_mut().dialog = Some(Dialog::Preferences(Page::Shortcuts));
            shot(&mut h, &format!("keys-{}", l.code));
            h.state_mut().dialog = Some(Dialog::Unsaved(Next::Close));
            shot(&mut h, &format!("unsaved-{}", l.code));
        }
    }
    drop(h);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn pictures_are_the_same_wherever_they_are() {
    let mut h = start();
    h.set_pixels_per_point(1.25);
    h.run_steps(3);
    press(&mut h, Key::N);
    click(&mut h, pos2(850.0, 300.0));
    press(&mut h, Key::Escape);
    press(&mut h, Key::Escape);
    h.event(Event::PointerMoved(pos2(300.0, 700.0)));
    let id = els(&h)[0].id.clone();
    let mut views = vec![];
    // the date goes across the middle of the window, pixel by pixel
    for i in 0..24 {
        let y = 175.0 + i as f64 * 0.8;
        h.state_mut().ed.edit(&id, |e| e.y = y);
        h.run_steps(2);
        let img = shot(&mut h, "moved");
        let (x, y) = (906, 380 + i);
        views.push(image::imageops::crop_imm(&img, x, y, 314, 140).to_image());
    }
    for (i, v) in views.iter().enumerate() {
        assert!(*v == views[0], "differs when moved by {i} pixels");
    }
}

#[test]
fn ai_apps_can_be_set_up_and_kept_out() {
    let dir = std::env::temp_dir().join(format!("excalidraw-rs-ai-{}", new_id()));
    let mut h = start_with(Some(dir.clone()), None);
    assert!(h.state().link.is_some());
    menu(&mut h, "Edit");
    h.get_by_label(&shortcut("Preferences Ctrl+,")).click();
    h.run_steps(3);
    h.get_by_label("AI").click();
    h.run_steps(3);
    // the look at what's installed comes from another thread
    let until = |h: &mut H, done: &dyn Fn(&App) -> bool| {
        for _ in 0..200 {
            std::thread::sleep(std::time::Duration::from_millis(5));
            h.step();
            if done(h.state()) {
                return;
            }
        }
        panic!("it never came");
    };
    until(&mut h, &|a| a.connections.as_ref().unwrap().statuses.is_some());
    std::thread::sleep(std::time::Duration::from_millis(100));
    h.run_steps(3);
    let links = |h: &mut H, f: &dyn Fn(&mut Connections)| f(h.state_mut().connections.as_mut().unwrap());
    let missing = Some([Status::Missing; 4]);
    links(&mut h, &|c| assert_eq!(c.statuses, missing, "nothing is installed in the test's folder"));
    links(&mut h, &|c| c.statuses = Some([Status::Connected, Status::Ready, Status::Missing, Status::Moved]));
    h.run_steps(3);
    h.get_by_label("Connect Claude chats").scroll_to_me();
    h.run_steps(20);
    h.get_by_label("Connect Claude chats").click();
    h.run_steps(3);
    let made = std::fs::read(h.state().connections.as_ref().unwrap().extension_path()).unwrap();
    assert!(made.starts_with(b"PK"));
    shot(&mut h, "ai-apps");
    h.get_by_label("Fix VS Code").scroll_to_me();
    h.run_steps(20);
    h.get_by_label("Fix VS Code").click();
    h.run_steps(3);
    h.get_by_label_contains("Now confirm it in VS Code");
    // without Claude Code there's nothing to disconnect from
    h.get_by_label("Disconnect Claude Code").scroll_to_me();
    h.run_steps(20);
    h.get_by_label("Disconnect Claude Code").click();
    until(&mut h, &|a| a.connections.as_ref().unwrap().busy.is_none());
    links(&mut h, &|c| assert!(matches!(&c.note, Some((Client::Code, Err(_))))));
    until(&mut h, &|a| a.connections.as_ref().unwrap().statuses == Some([Status::Missing; 4]));
    h.run_steps(5);
    h.get_by_label("Set up by hand").scroll_to_me();
    h.run_steps(20);
    h.get_by_label("Set up by hand").click();
    h.run_steps(20);
    h.get_by_label_contains("Any app that supports MCP");
    shot(&mut h, "ai-apps-by-hand");
    h.get_by_label("Let AI apps see and change drawings").scroll_to_me();
    h.run_steps(20);
    h.get_by_label("Let AI apps see and change drawings").click();
    h.run_steps(3);
    assert!(h.state().link.is_none());
    h.get_by_label("Close").click();
    h.run_steps(3);
    assert!(h.state().dialog.is_none());
    drop(h);
    // and that's remembered
    let mut h = start_with(Some(dir.clone()), None);
    assert!(h.state().link.is_none());

    // a drawing in progress isn't interrupted, and comes in view if it's elsewhere
    h.state_mut().prefs.refuse_agents = false;
    let ctx = h.ctx.clone();
    h.state_mut().allow_agents(&ctx, true);
    press(&mut h, Key::R);
    h.event(Event::PointerMoved(pos2(500.0, 300.0)));
    h.step();
    button(&mut h, pos2(500.0, 300.0), PointerButton::Primary, true, Modifiers::NONE);
    h.event(Event::PointerMoved(pos2(600.0, 400.0)));
    h.step();
    let to = dir.clone();
    let asked = std::thread::spawn(move || {
        let args = serde_json::json!({ "elements": [{ "type": "ellipse", "id": "far", "x": 9000, "y": 9000 }] });
        excalidraw_rs::link::ask(&to, "add_elements", &args, "Claude")
    });
    for _ in 0..30 {
        std::thread::sleep(std::time::Duration::from_millis(10));
        h.step();
    }
    assert_eq!(els(&h).len(), 1);
    assert!(!asked.is_finished());
    button(&mut h, pos2(600.0, 400.0), PointerButton::Primary, false, Modifiers::NONE);
    for _ in 0..200 {
        std::thread::sleep(std::time::Duration::from_millis(10));
        h.step();
        if asked.is_finished() {
            break;
        }
    }
    assert!(asked.join().unwrap().unwrap().is_ok());
    let far = shape::scene_bounds(h.state().ed.get("far").unwrap());
    assert!(h.state().canvas.view_bounds().contains_bounds(&far));
    shot(&mut h, "ai-changed");
    drop(h);
    std::fs::remove_dir_all(&dir).unwrap();
}

/// A service on this computer that lists two models, and answers with a diagram.
fn ai_service() -> String {
    use std::io::{BufRead, BufReader, Read, Write};
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}/v1", l.local_addr().unwrap());
    std::thread::spawn(move || {
        for s in l.incoming() {
            let mut s = s.unwrap();
            let mut r = BufReader::new(s.try_clone().unwrap());
            let (mut first, mut size) = (String::new(), 0);
            r.read_line(&mut first).unwrap();
            loop {
                let mut line = String::new();
                r.read_line(&mut line).unwrap();
                if line.trim().is_empty() {
                    break;
                }
                if let Some(n) = line.to_lowercase().strip_prefix("content-length:") {
                    size = n.trim().parse().unwrap();
                }
            }
            let mut body = vec![0; size];
            r.read_exact(&mut body).unwrap();
            let asked = String::from_utf8(body).unwrap();
            let diagram = if asked.contains("with milk") {
                "flowchart TD\nA([Boil water]) --> B{Hot?}\nB -->|yes| C[Pour]\nB -->|no| A\nC --> D[Add milk]"
            } else {
                "```mermaid\n---\ntitle: Tea\n---\nflowchart TD\nA([Boil water]) --> B{Hot?}\nB -->|yes| C[Pour]\nB -->|no| A\nclassDef a fill:#a5d8ff\nclass A a\n```"
            };
            let answer = if first.starts_with("GET") {
                serde_json::json!({ "data": [{ "id": "llama" }, { "id": "mistral" }] })
            } else {
                serde_json::json!({ "choices": [{ "finish_reason": "stop", "message": { "content": diagram } }] })
            };
            let answer = answer.to_string();
            write!(s, "HTTP/1.1 200 OK\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{answer}", answer.len()).unwrap();
        }
    });
    address
}

#[test]
fn a_description_becomes_a_diagram() {
    #[cfg(target_os = "macos")]
    excalidraw_rs::secret::without_keychain();
    let wait = |h: &mut H, done: &dyn Fn(&App) -> bool| {
        for _ in 0..500 {
            std::thread::sleep(std::time::Duration::from_millis(10));
            h.step();
            if done(h.state()) {
                return h.run_steps(3);
            }
        }
        panic!("it never came: {:?}", h.state().describe.problem);
    };
    let dir = std::env::temp_dir().join(format!("excalidraw-rs-text-{}", new_id()));
    let mut h = start_with(Some(dir.clone()), None);
    menu(&mut h, "Text to diagram (M)");
    h.get_by_label_contains("First choose an AI service");
    shot(&mut h, "describe-first");
    menu(&mut h, "Preferences (AI)");
    shot(&mut h, "prefs-ai");

    // the key is typed, and saved so that nobody can read it
    let field = h.get_by_role(egui::accesskit::Role::PasswordInput).rect().center();
    click(&mut h, field);
    write(&mut h, "sk-very-secret");
    menu(&mut h, "Save key");
    h.get_by_label_contains(&excalidraw_rs::lang::system("encrypted by Windows"));
    let saved = std::fs::read_to_string(dir.join("settings.json")).unwrap();
    assert!(saved.contains("\"Claude\"") && !saved.contains("very-secret"));
    h.get_by_label("Remove").click();
    h.run_steps(3);
    assert!(!h.state().prefs.ai.has_key());

    let ai = &mut h.state_mut().prefs.ai;
    ai.service = excalidraw_rs::ai::Service::Compatible;
    ai.set_address(&ai_service());
    h.run_steps(3);
    h.get_by_label("Choose").click();
    wait(&mut h, &|a| a.describe.models.is_some());
    shot(&mut h, "prefs-models");
    menu(&mut h, "mistral");
    assert_eq!(h.state().prefs.ai.model(), "mistral");
    menu(&mut h, "Close");

    press(&mut h, Key::R);
    drag(&mut h, pos2(400.0, 200.0), pos2(600.0, 320.0));
    menu(&mut h, "Text to diagram (M)");
    write(&mut h, "How to make tea");
    shot(&mut h, "describe");
    press(&mut h, Key::Enter);
    wait(&mut h, &|a| a.describe.making.is_none());
    assert_eq!((h.state().describe.said.len(), &h.state().describe.problem), (2, &None));
    shot(&mut h, "describe-answer");

    // it can be changed, before it's put in the drawing
    write(&mut h, "with milk");
    press(&mut h, Key::Enter);
    wait(&mut h, &|a| a.describe.making.is_none());
    assert!(h.state().describe.code().contains("Add milk"));
    shot(&mut h, "describe-changed");
    assert_eq!(els(&h).len(), 1);
    let first = h.get_all_by_label("Insert").next().unwrap().rect().center();
    click(&mut h, first);
    assert!(h.state().dialog.is_none());
    // the first one: a title, three shapes with labels, and three arrows of which two have one
    assert_eq!(els(&h).len(), 1 + 1 + 6 + 5);
    shot(&mut h, "described");
    key(&mut h, Key::Z, CTRL);
    assert_eq!(els(&h).len(), 1);

    // what was said is still there, and can go on by hand, where there's an example first
    menu(&mut h, "Text to diagram (M)");
    menu(&mut h, "Mermaid to Excalidraw");
    assert!(h.state().describe.code().contains("Go shopping"));
    shot(&mut h, "mermaid-example");
    h.state_mut().describe.mermaid.clear();
    h.run_steps(3);
    shot(&mut h, "mermaid-empty");
    h.get_all_by_label("Text to diagram").last().unwrap().click();
    h.run_steps(3);
    h.get_by_label("with milk");
    h.get_all_by_label("View as Mermaid").last().unwrap().click();
    h.run_steps(3);
    assert!(h.state().describe.by_hand && h.state().describe.mermaid.contains("Add milk"));
    h.state_mut().describe.mermaid = "sequenceDiagram\nA->>B: Hi\nB-->>A: Hello\nwhat".into();
    h.run_steps(3);
    h.get_by_label_contains("Mermaid syntax error: 4 | what");
    shot(&mut h, "mermaid-wrong");
    h.state_mut().describe.mermaid = "sequenceDiagram\nactor A as Ann\nA->>B: Hi\nB-->>A: Hello".into();
    h.run_steps(3);
    shot(&mut h, "mermaid");
    menu(&mut h, "Insert");
    assert!(h.state().dialog.is_none() && els(&h).iter().any(|e| e.kind == Kind::Arrow));
    drop(h);
    std::fs::remove_dir_all(&dir).unwrap();
}

/// Finds out about a new version, whose download fails, from a server of its own.
#[test]
fn updates_are_offered() {
    use excalidraw_rs::update::{State, Updates};
    use std::io::{BufRead, BufReader, Write};
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let at = format!("http://{}", l.local_addr().unwrap());
    let release = serde_json::json!({ "tag_name": "v99.1.0", "assets": [{ "name": "a-portable.zip", "size": 10,
        "digest": format!("sha256:{}", "0".repeat(64)), "browser_download_url": format!("{at}/file") }] });
    std::thread::spawn(move || {
        for s in l.incoming() {
            let mut s = s.unwrap();
            let lines = BufReader::new(s.try_clone().unwrap()).lines().map_while(Result::ok);
            let head: Vec<String> = lines.take_while(|l| !l.is_empty()).collect();
            let body = if head[0].contains("/latest") { release.to_string() } else { "no".into() };
            let _ = write!(s, "HTTP/1.1 200 OK\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}", body.len());
        }
    });
    let dir = std::env::temp_dir().join(format!("excalidraw-rs-offered-{}", new_id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut h = start_with(Some(dir.clone()), None);
    let wait = |h: &mut H, until: &dyn Fn(&State) -> bool| {
        for _ in 0..500 {
            h.run_steps(2);
            if until(&h.state().updates.as_ref().unwrap().state) {
                h.run_steps(3);
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        panic!("nothing happened");
    };
    // turned off, it doesn't look by itself
    h.state_mut().prefs.no_update_check = true;
    h.state_mut().updates = Some(Updates::of(dir.join("app.exe"), &format!("{at}/latest")));
    h.run_steps(5);
    assert!(matches!(h.state().updates.as_ref().unwrap().state, State::Idle));
    // the help menu does it right away
    menu(&mut h, "Help");
    shot(&mut h, "help");
    h.get_by_label("Report an issue");
    h.get_by_label("Donate");
    h.get_by_label("Check for updates").click();
    wait(&mut h, &|s| matches!(s, State::Available(_)));
    assert!(matches!(h.state().dialog, Some(Dialog::Preferences(excalidraw_rs::app::Page::Updates))));
    h.state_mut().dialog = None;
    h.run_steps(3);
    menu(&mut h, "Help");
    assert_eq!(h.query_all_by_label("Update to 99.1.0").count(), 2);
    shot(&mut h, "help-newer");
    press(&mut h, Key::Escape);
    h.state_mut().updates = Some(Updates::of(dir.join("app.exe"), &format!("{at}/latest")));
    h.state_mut().dialog = Some(Dialog::Preferences(excalidraw_rs::app::Page::Updates));
    h.run_steps(3);
    shot(&mut h, "updates-idle");
    h.get_by_label("Check for updates automatically").click();
    h.run_steps(3);
    assert!(!h.state().prefs.no_update_check);
    h.get_by_label("Close").click();
    wait(&mut h, &|s| matches!(s, State::Available(_)));
    assert!(h.state().dialog.is_none(), "it doesn't get in the way");
    shot(&mut h, "updates-offered");
    h.get_by_label("Update to 99.1.0").click();
    h.run_steps(3);
    h.get_by_label("Version 99.1.0 is available");
    shot(&mut h, "updates-available");
    h.get_by_label("Update").click();
    wait(&mut h, &|s| matches!(s, State::Failed(..)));
    h.get_by_label("The download was damaged. Try again.");
    shot(&mut h, "updates-failed");
    h.get_by_label("Retry").click();
    h.run_steps(1);
    wait(&mut h, &|s| matches!(s, State::Failed(..)));

    // restarting asks about unsaved changes first. Closing later, for another reason, doesn't install it
    let restarts = |h: &H| h.state().updates.as_ref().unwrap().restart;
    let u = h.state_mut().updates.as_mut().unwrap();
    let State::Failed(_, Some(release)) = std::mem::replace(&mut u.state, State::Idle) else { panic!() };
    u.state = State::Ready { release, start: dir.join("app.exe") };
    h.state_mut().dialog = None;
    press(&mut h, Key::R);
    drag(&mut h, pos2(400.0, 300.0), pos2(500.0, 380.0));
    h.get_by_label("Update to 99.1.0").click();
    h.run_steps(3);
    shot(&mut h, "updates-ready");
    h.get_by_label("Restart now").click();
    h.run_steps(3);
    assert!(restarts(&h) && matches!(h.state().dialog, Some(Dialog::Unsaved(Next::Quit))));
    h.get_by_label("Cancel").click();
    h.run_steps(3);
    let ctx = h.ctx.clone();
    h.state_mut().leave(&ctx, Next::Quit);
    assert!(!restarts(&h));
    h.run_steps(2);
    h.get_by_label("Cancel").click();
    h.run_steps(3);
    h.get_by_label("Update to 99.1.0").click();
    h.run_steps(3);
    h.get_by_label("Restart now").click();
    h.run_steps(3);
    h.get_by_label("Don't save").click();
    let mut sent = vec![];
    for _ in 0..4 {
        h.step();
        sent.extend(h.output().viewport_output.values().flat_map(|v| v.commands.clone()));
    }
    assert!(restarts(&h) && sent.contains(&egui::ViewportCommand::Close));

    // the drawings that were open are there again, once
    let paths = ["one", "two"].map(|n| dir.join(format!("{n}.excalidraw")));
    for p in &paths {
        std::fs::write(p, r##"{"type":"excalidraw","version":2,"elements":[]}"##).unwrap();
    }
    h.state_mut().prefs.reopen = vec![paths[0].clone(), dir.join("gone.excalidraw"), paths[1].clone()];
    // it closes as always, or what was drawn would be recovered
    h.state_mut().updates = None;
    leave(&mut h);
    drop(h);
    let h = start_with(Some(dir.clone()), None);
    assert_eq!((h.state().tab_count(), h.state().path.as_ref()), (2, Some(&paths[1])));
    assert!(h.state().prefs.reopen.is_empty());
    drop(h);
    std::fs::remove_dir_all(&dir).unwrap();
}

/// Presses the buttons for what's really on this computer. Opens VS Code and a folder,
/// so it only runs when asked to. PROGRAM is the program to connect.
#[test]
#[ignore]
fn real_ai_apps_are_offered_the_connection() {
    let dir = std::env::temp_dir().join("excalidraw-rs-real");
    let mut h = start_with(Some(dir.clone()), None);
    let mut c = Connections::new(excalidraw_rs::connect::Places::usual().unwrap(), &dir);
    c.program = std::env::var("PROGRAM").unwrap().into();
    c.look(&h.ctx);
    h.state_mut().connections = Some(c);
    h.state_mut().dialog = Some(Dialog::Preferences(excalidraw_rs::app::Page::Ai));
    for _ in 0..50 {
        std::thread::sleep(std::time::Duration::from_millis(20));
        h.step();
    }
    println!("{:?}", h.state().connections.as_ref().unwrap().statuses);
    for b in ["Connect VS Code", "Connect Claude chats"] {
        h.get_by_label(b).click();
        h.run_steps(5);
        println!("{:?}", h.state().connections.as_ref().unwrap().note);
        shot(&mut h, &b.replace(' ', "-"));
    }
}

/// As in the original: grey, and equally thin at every zoom.
#[test]
fn frames_have_a_thin_grey_line() {
    let mut h = start();
    press(&mut h, Key::F);
    drag(&mut h, pos2(500.0, 250.0), pos2(900.0, 550.0));
    press(&mut h, Key::Escape);
    h.state_mut().ed.selected.clear();
    for dark in [false, true] {
        h.state_mut().prefs.dark = dark;
        let color::Rgba(r, g, b, _) = color::resolve("#bbb", dark);
        for zoom in [0.5, 1.0, 3.0] {
            h.state_mut().canvas.zoom_to(zoom);
            h.run_steps(3);
            let edge = h.state().canvas.to_screen([els(&h)[0].x, els(&h)[0].y + 150.0]);
            let img = shot(&mut h, &format!("frame-{dark}-{zoom}"));
            let line = |x: &i32| img.get_pixel(*x as u32, edge.y as u32).0[..3] == [r, g, b];
            let x = edge.x.round() as i32;
            assert_eq!((x - 12..x + 12).filter(line).count(), 2, "dark: {dark}, zoom: {zoom}");
            // the name is there for clicks as it's shown
            let hit = |x: f32, y: f32| {
                let c = &h.state().canvas;
                let at = c.to_scene(c.to_screen([els(&h)[0].x, els(&h)[0].y]) + vec2(x, y));
                h.state().ed.hit(at, 6.0 / c.zoom).is_some()
            };
            assert!(hit(20.0, -14.0) && !hit(20.0, -30.0) && !hit(80.0, -14.0), "zoom: {zoom}");
        }
    }
}

#[test]
fn frames_are_renamed() {
    let mut h = start();
    press(&mut h, Key::F);
    drag(&mut h, pos2(500.0, 250.0), pos2(900.0, 550.0));
    press(&mut h, Key::Escape);
    let name = |h: &H| els(h)[0].name.clone();
    let twice = |h: &mut H, at: Pos2| {
        pause(h);
        click(h, at);
        click(h, at);
        h.run_steps(3);
    };
    let on_name = pos2(515.0, 238.0);
    twice(&mut h, on_name);
    assert!(h.state().canvas.editing.is_some());
    shot(&mut h, "name-selected");
    // all of it is selected, letters aren't shortcuts, and Enter ends it
    write(&mut h, " Sign in ");
    shot(&mut h, "name-typed");
    press(&mut h, Key::Enter);
    assert!(h.state().canvas.editing.is_none());
    assert_eq!((name(&h).as_deref(), els(&h).len(), h.state().tool), (Some("Sign in"), 1, Tool::Select));
    shot(&mut h, "name-done");
    // in one step
    key(&mut h, Key::Z, CTRL);
    assert_eq!(name(&h), None);
    key(&mut h, Key::Z, CTRL | Modifiers::SHIFT);
    assert_eq!(name(&h).as_deref(), Some("Sign in"));
    // a click beside it ends it as well, and zooming doesn't move the name away
    h.state_mut().canvas.zoom_to(2.0);
    h.run_steps(3);
    let at = h.state().canvas.to_screen([els(&h)[0].x, els(&h)[0].y]) + vec2(15.0, -12.0);
    twice(&mut h, at);
    write(&mut h, "Home");
    click(&mut h, at + vec2(200.0, 150.0));
    h.run_steps(3);
    assert!(h.state().canvas.editing.is_none());
    assert_eq!(name(&h).as_deref(), Some("Home"));
    // without a name it's a frame again, and nothing changes if nothing's typed
    twice(&mut h, at);
    press(&mut h, Key::Backspace);
    press(&mut h, Key::Escape);
    assert_eq!((name(&h), els(&h).len()), (None, 1));
    twice(&mut h, at);
    press(&mut h, Key::Escape);
    assert_eq!((name(&h), els(&h).len()), (None, 1));
    h.state_mut().prefs.dark = true;
    twice(&mut h, at);
    write(&mut h, "A name that's longer than the one before");
    shot(&mut h, "name-dark");
    press(&mut h, Key::Escape);
    // elsewhere in it, a text begins as before
    twice(&mut h, at + vec2(200.0, 150.0));
    assert_eq!(els(&h).len(), 2);
}

#[test]
fn held_keys_count_without_moving_the_mouse() {
    let mut h = start();
    let size = |h: &H| {
        let e = &els(h)[0];
        [e.x, e.y, e.width, e.height].map(f64::round)
    };
    let hold = |h: &mut H, m: Modifiers| {
        h.event(Event::ModifiersChanged(m));
        h.step();
    };
    let begin = |h: &mut H, a: Pos2, b: Pos2| {
        h.event(Event::PointerMoved(a));
        h.step();
        button(h, a, PointerButton::Primary, true, Modifiers::NONE);
        h.event(Event::PointerMoved(b));
        h.step();
    };
    press(&mut h, Key::R);
    let (a, b) = (pos2(500.0, 300.0), pos2(600.0, 360.0));
    begin(&mut h, a, b);
    let [x, y, w, t] = size(&h);
    assert_eq!([w, t], [100.0, 60.0]);
    // from the middle, and back
    hold(&mut h, Modifiers::ALT);
    assert_eq!(size(&h), [x - 100.0, y - 60.0, 200.0, 120.0]);
    hold(&mut h, Modifiers::ALT | Modifiers::SHIFT);
    assert_eq!(size(&h), [x - 100.0, y - 100.0, 200.0, 200.0]);
    hold(&mut h, Modifiers::SHIFT);
    assert_eq!(size(&h), [x, y, 100.0, 100.0]);
    hold(&mut h, Modifiers::NONE);
    assert_eq!(size(&h), [x, y, 100.0, 60.0]);
    button(&mut h, b, PointerButton::Primary, false, Modifiers::NONE);
    h.run_steps(2);
    // once it's drawn, keys don't change it
    hold(&mut h, Modifiers::ALT);
    hold(&mut h, Modifiers::NONE);
    assert_eq!(size(&h), [x, y, 100.0, 60.0]);
    // the same when resizing
    let corner = h.state().canvas.to_screen([x + w, y + t]) + vec2(4.0, 4.0);
    begin(&mut h, corner, corner + vec2(20.0, 10.0));
    assert_eq!(size(&h), [x, y, 120.0, 70.0]);
    hold(&mut h, Modifiers::ALT);
    assert_eq!(size(&h), [x - 20.0, y - 10.0, 140.0, 80.0]);
    button(&mut h, corner + vec2(20.0, 10.0), PointerButton::Primary, false, Modifiers::ALT);
}

/// Three frames beside each other, each with a shape of its own colour in it.
fn with_slides() -> H {
    let mut h = start();
    for (i, (name, color)) in [("One", "#ff0000"), ("Two", "#00ff00"), ("Three", "#0000ff")].into_iter().enumerate() {
        let x = 100.0 + 400.0 * i as f64;
        let id = format!("f{}", i + 1);
        let ed = &mut h.state_mut().ed;
        ed.add(Element {
            id: format!("r{}", i + 1), x: x + 50.0, y: 250.0, width: 200.0, height: 80.0, frame_id: Some(id.clone()),
            background_color: color.into(), stroke_color: color.into(), roughness: 0.0,
            ..Element::new(Kind::Rectangle)
        });
        ed.add(Element { id, x, y: 200.0, width: 320.0, height: 180.0, name: Some(name.into()), ..Element::new(Kind::Frame) });
        ed.commit();
    }
    h.run_steps(2);
    h
}

fn full_screen(h: &H) -> Option<bool> {
    let out = h.output().viewport_output.values().flat_map(|v| v.commands.clone());
    out.rev().find_map(|c| if let egui::ViewportCommand::Fullscreen(on) = c { Some(on) } else { None })
}

#[test]
fn frames_are_presented() {
    let mut h = with_slides();
    // it's started from the panel, the menu or with the key, not from below the canvas
    assert!(h.query_by_label("Side panel").is_some() && h.query_by_label("Start presentation (F5)").is_none());
    let before = (els(&h), h.state().canvas.view());
    h.state_mut().ed.selected = ["r2".to_string()].into();
    h.key_down(Key::F5);
    h.step();
    assert_eq!(full_screen(&h), Some(true));
    h.key_up(Key::F5);
    h.run_steps(2);
    assert_eq!(h.state().presented(), Some("f2"), "it starts where the selection is");
    assert!(h.state().ed.selected.is_empty());
    assert!(h.query_by_label("2 / 3").is_some() && h.query_by_label("File").is_none());
    // the frame is as wide as fits, and there's nothing of the others beside it
    let img = shot(&mut h, "presentation");
    assert_eq!(img.get_pixel(720, 300).0[..3], [0, 255, 0]);
    let only_green = img.pixels().all(|p| !(p.0[0] > 200 && p.0[1] < 60) && !(p.0[2] > 200 && p.0[0] < 60 && p.0[1] < 60));
    assert!(only_green);

    for (k, slide) in [
        (Key::ArrowRight, "f3"), (Key::Space, "f3"), (Key::PageUp, "f2"), (Key::ArrowLeft, "f1"), (Key::ArrowLeft, "f1"),
        (Key::PageDown, "f2"), (Key::End, "f3"), (Key::Home, "f1"), (Key::Enter, "f2"), (Key::Backspace, "f1"),
    ] {
        press(&mut h, k);
        assert_eq!(h.state().presented(), Some(slide), "after {k:?}");
    }
    // the bar
    h.get_by_label("Next slide").click();
    h.run_steps(2);
    assert_eq!(h.state().presented(), Some("f2"));
    press(&mut h, Key::Space);
    assert_eq!(h.state().presented(), Some("f3"), "the button that was clicked doesn't hear it as well");

    // it stays under the mouse, goes when that rests elsewhere, and comes back
    h.run_steps(200);
    assert!(h.query_by_label("3 / 3").is_some());
    h.event(Event::PointerMoved(pos2(300.0, 320.0)));
    h.run_steps(200);
    assert!(h.query_by_label("3 / 3").is_none());
    h.event(Event::PointerMoved(pos2(300.0, 300.0)));
    h.run_steps(2);
    assert!(h.query_by_label("3 / 3").is_some());

    // nothing changes anything
    for k in [Key::Delete, Key::R, Key::D] {
        press(&mut h, k);
    }
    key(&mut h, Key::A, CTRL);
    key(&mut h, Key::Z, CTRL);
    drag(&mut h, pos2(400.0, 300.0), pos2(700.0, 400.0));
    assert_eq!(h.state().presented(), Some("f3"));
    h.key_down(Key::Escape);
    h.step();
    assert_eq!(full_screen(&h), Some(false));
    h.key_up(Key::Escape);
    h.run_steps(2);
    assert_eq!(h.state().presented(), None);
    assert!(h.query_by_label("File").is_some());
    assert_eq!((els(&h), h.state().canvas.view()), before);
    assert_eq!(h.state().tool, Tool::Select);
    assert!(h.state().ed.selected.contains("r2"));
}

#[test]
fn a_click_points_or_goes_on() {
    let mut h = with_slides();
    press(&mut h, Key::F5);
    click(&mut h, pos2(600.0, 300.0));
    assert_eq!((h.state().presented(), h.state().tool), (Some("f1"), Tool::Laser));
    press(&mut h, Key::K);
    pause(&mut h);
    click(&mut h, pos2(600.0, 300.0));
    assert_eq!(h.state().presented(), Some("f2"));
    press(&mut h, Key::K);
    assert_eq!(h.state().tool, Tool::Laser);
    h.get_by_label("End presentation (Esc)").click();
    h.run_steps(2);
    assert_eq!((h.state().presented(), h.state().tool), (None, Tool::Select));
    // opening something ends it
    press(&mut h, Key::F5);
    h.state_mut().new_tab();
    h.run_steps(2);
    assert_eq!(h.state().presented(), None);
}

#[test]
fn slides_are_listed_and_put_in_order() {
    let mut h = with_slides();
    h.state_mut().prefs.side_pinned = true;
    press(&mut h, Key::F4);
    h.run_steps(6);
    let at = |h: &H, label: &str| h.get_by_label(label).rect();
    let img = shot(&mut h, "slides");
    let c = at(&h, "2 Two").center_top() + vec2(0.0, 40.0);
    assert_eq!(img.get_pixel(c.x as u32, c.y as u32).0[..3], [0, 255, 0], "it's a picture of the frame");

    // a click goes to it
    let p = at(&h, "3 Three").center();
    click(&mut h, p);
    assert!(h.state().ed.selected.contains("f3"));
    let view = h.state().canvas.view_bounds();
    assert!(view.contains_bounds(&shape::unrotated_bounds(&h.state().ed.get("f3").unwrap().clone())));
    pause(&mut h);

    // the last one to the top
    let (from, to) = (at(&h, "3 Three").center(), at(&h, "1 One").center_top() + vec2(0.0, 5.0));
    drag(&mut h, from, to);
    pause(&mut h);
    let order = |h: &H| h.state().slides().iter().map(|f| f.id.clone()).collect::<Vec<_>>().join(" ");
    assert_eq!(order(&h), "f3 f1 f2");
    assert!(h.query_by_label("1 Three").is_some());
    let again = Scene::parse(&h.state().ed.scene.to_file()).unwrap();
    let ids: Vec<_> = excalidraw_rs::present::slides(&again.elements).iter().map(|f| f.id.clone()).collect();
    assert_eq!(ids, ["f3", "f1", "f2"], "it's in the file");
    // it's one step, and dropping one where it was is none
    let was = els(&h);
    let r = at(&h, "2 One");
    drag(&mut h, r.center(), r.center() + vec2(0.0, 12.0));
    assert_eq!(els(&h), was);
    key(&mut h, Key::Z, CTRL);
    assert_eq!(order(&h), "f1 f2 f3");
    pause(&mut h);

    // a new name
    let p = at(&h, "2 Two").center();
    click(&mut h, p);
    click(&mut h, p);
    h.run_steps(2);
    write(&mut h, "Plan r");
    press(&mut h, Key::Enter);
    assert_eq!(h.state().ed.get("f2").unwrap().name.as_deref(), Some("Plan r"));
    assert_eq!(h.state().tool, Tool::Select, "the letters weren't shortcuts");
    pause(&mut h);
    click(&mut h, p);
    click(&mut h, p);
    h.run_steps(2);
    write(&mut h, "no");
    press(&mut h, Key::Escape);
    assert_eq!(h.state().ed.get("f2").unwrap().name.as_deref(), Some("Plan r"));
    assert!(h.state().ed.selected.contains("f2"), "Esc only ended the typing");

    h.get_by_label("Start presentation").click();
    h.run_steps(2);
    assert_eq!(h.state().presented(), Some("f2"));
}

#[test]
fn slides_make_room_for_the_one_being_dragged() {
    let mut h = with_slides();
    press(&mut h, Key::F4);
    h.run_steps(6);
    let at = |h: &H, name: &str| h.get_by_label_contains(name).rect();
    let homes = ["1 One", "2 Two", "3 Three"].map(|n| at(&h, n));
    let (from, to) = (homes[0].center(), homes[1].center() + vec2(-30.0, 10.0));
    let was = els(&h);
    let pick_up = |h: &mut H| {
        h.event(Event::PointerMoved(from));
        h.step();
        button(h, from, PointerButton::Primary, true, Modifiers::NONE);
        for i in 1..=5 {
            h.event(Event::PointerMoved(from + (to - from) * (i as f32 / 5.0)));
            h.step();
        }
    };
    pick_up(&mut h);
    h.step();
    // it's at the mouse, and the second one on its way to the first place
    assert!((at(&h, "One").center() - to).length() < 1.0, "{:?} isn't at {to:?}", at(&h, "One"));
    let between = at(&h, "Two").top();
    assert!(between > homes[0].top() + 1.0 && between < homes[1].top() - 1.0, "{between}");
    pause(&mut h);
    assert_eq!((at(&h, "1 Two").top(), at(&h, "3 Three").top()), (homes[0].top(), homes[2].top()));
    assert_eq!(els(&h), was, "nothing is changed yet");
    shot(&mut h, "slide-dragged");
    // Esc puts it back, and leaves the selection
    h.state_mut().ed.selected = ["r2".to_string()].into();
    press(&mut h, Key::Escape);
    pause(&mut h);
    button(&mut h, to, PointerButton::Primary, false, Modifiers::NONE);
    pause(&mut h);
    assert_eq!(["1 One", "2 Two", "3 Three"].map(|n| at(&h, n)), homes);
    assert_eq!(els(&h), was);
    assert!(h.state().ed.selected.contains("r2"));
    // let go, it glides to its place
    pick_up(&mut h);
    button(&mut h, to, PointerButton::Primary, false, Modifiers::NONE);
    h.step();
    let settling = at(&h, "2 One").left();
    assert!(settling < homes[1].left() - 1.0 && settling > homes[1].left() - 30.0, "{settling}");
    pause(&mut h);
    assert_eq!(at(&h, "2 One"), homes[1]);
    let order: Vec<_> = h.state().slides().iter().map(|f| f.id.clone()).collect();
    assert_eq!(order, ["f2", "f1", "f3"]);
}

#[test]
fn slides_change_by_themselves() {
    let mut h = with_slides();
    press(&mut h, Key::F5);
    let (auto, seconds) = ("Change slides by themselves", |n: usize| n * 60);
    assert_eq!(h.state().presented(), Some("f1"));
    h.run_steps(seconds(6));
    assert_eq!(h.state().presented(), Some("f1"), "not unless asked to");
    for x in [590.0, 600.0] {
        h.event(Event::PointerMoved(pos2(x, 300.0)));
        h.step();
    }
    shot(&mut h, "slides-bar");
    h.get_by_label(auto).click();
    h.run_steps(seconds(5) - 30);
    assert_eq!(h.state().presented(), Some("f1"));
    h.run_steps(60);
    assert_eq!(h.state().presented(), Some("f2"));
    // another time, during whose choice nothing changes
    h.event(Event::PointerMoved(pos2(600.0, 320.0)));
    h.run_steps(2);
    h.get_by_label("5 s").click();
    h.run_steps(4);
    shot(&mut h, "slides-time");
    h.run_steps(seconds(6));
    assert_eq!(h.state().presented(), Some("f2"));
    h.get_by_label("2 s").click();
    h.run_steps(2);
    h.get_by_label("Start over after the last slide").click();
    h.run_steps(2);
    assert_eq!((h.state().prefs.slide_seconds, h.state().prefs.slides_repeat), (2, true));
    // Esc closes the menu, not the presentation
    press(&mut h, Key::Escape);
    assert_eq!(h.state().presented(), Some("f2"));
    h.run_steps(seconds(2) + 10);
    assert_eq!(h.state().presented(), Some("f3"));
    h.run_steps(seconds(2) + 10);
    assert_eq!(h.state().presented(), Some("f1"), "it starts over");
    // changing it by hand starts the time again, and pointing at something holds it
    h.run_steps(90);
    press(&mut h, Key::ArrowRight);
    h.run_steps(90);
    assert_eq!(h.state().presented(), Some("f2"));
    h.event(Event::PointerMoved(pos2(600.0, 300.0)));
    h.step();
    button(&mut h, pos2(600.0, 300.0), PointerButton::Primary, true, Modifiers::NONE);
    h.run_steps(seconds(3));
    assert_eq!(h.state().presented(), Some("f2"));
    button(&mut h, pos2(600.0, 300.0), PointerButton::Primary, false, Modifiers::NONE);
    h.run_steps(3);
    assert_eq!(h.state().presented(), Some("f3"));
    // or it stops at the last one
    h.state_mut().prefs.slides_repeat = false;
    h.run_steps(seconds(5));
    assert_eq!(h.state().presented(), Some("f3"));
    press(&mut h, Key::Home);
    h.run_steps(seconds(3));
    assert_eq!(h.state().presented(), Some("f1"), "it's off now");
    press(&mut h, Key::Escape);
    assert_eq!(h.state().presented(), None);
}

#[test]
fn slides_are_exported() {
    let mut h = with_slides();
    // in the order of the slides
    h.state_mut().ed.edit("f3", |e| {
        e.extra.insert("customData".into(), serde_json::json!({"slide": 1}));
    });
    let open = |h: &mut H, format: &str| {
        key(h, Key::E, CTRL | Modifiers::SHIFT);
        pause(h);
        h.get_by_label(format).click();
        h.run_steps(3);
    };
    let close = |h: &mut H| {
        h.get_by_label("Close").click();
        pause(h);
    };
    let pages = |h: &H, count: &str| h.state().export_pages(false).unwrap().windows(8).any(|w| w == count.as_bytes());
    let slide = |h: &H, name: &str| {
        let mut zip = zip::ZipArchive::new(std::io::Cursor::new(h.state().export_pages(true).unwrap())).unwrap();
        zip.by_name(name).ok().map(|f| std::io::read_to_string(f).unwrap_or_default())
    };
    open(&mut h, "PDF");
    assert!(pages(&h, "/Count 3"));
    // each page can be looked at
    assert!(h.query_by_label("Page 1 of 3").is_some());
    h.get_by_label("Next page").click();
    h.run_steps(3);
    assert!(h.query_by_label("Page 2 of 3").is_some());
    shot(&mut h, "export-pdf");
    // on paper of a size, upright or not
    h.get_by_label("Page size").rect();
    assert!(h.query_by_label("Portrait").is_none() && h.query_by_label("Landscape").is_none());
    h.get_by_value("As drawn").click();
    h.run_steps(3);
    shot(&mut h, "export-pdf-sizes");
    h.get_by_label("A4").click();
    h.run_steps(3);
    let sized = |h: &H, size: &str| {
        let pdf = String::from_utf8_lossy(&h.state().export_pages(false).unwrap()).into_owned();
        assert_eq!(pdf.matches(&format!("/MediaBox [0 0 {size}]")).count(), 3, "{:?}", pdf.find("MediaBox").map(|i| &pdf[i..i + 40]));
    };
    sized(&h, "595.27559 841.88976");
    shot(&mut h, "export-pdf-a4");
    h.get_by_label("Landscape").click();
    h.run_steps(3);
    sized(&h, "841.88976 595.27559");
    shot(&mut h, "export-pdf-landscape");
    h.get_by_label("Portrait").click();
    h.run_steps(3);
    sized(&h, "595.27559 841.88976");
    // everything on one
    h.get_by_label("One page per frame").click();
    h.run_steps(3);
    assert!(pages(&h, "/Count 1") && h.query_by_label("Next page").is_none());
    shot(&mut h, "export-pdf-one");
    close(&mut h);

    open(&mut h, "PowerPoint");
    let first = slide(&h, "ppt/slides/slide1.xml").unwrap();
    assert!(first.contains("name=\"Three\"") && first.contains("0000FF") && !first.contains("FF0000"));
    shot(&mut h, "export-slides");
    // as pictures, which is kept for the next time
    h.get_by_label("Editable shapes").click();
    h.run_steps(2);
    assert!(slide(&h, "ppt/media/image3.png").is_some());
    h.get_by_label("One slide per frame").click();
    h.run_steps(2);
    assert!(slide(&h, "ppt/slides/slide2.xml").is_none());
    close(&mut h);
    open(&mut h, "PowerPoint");
    assert!(h.state().prefs.slide_pictures && h.state().export_scope().1.pictures);
    assert!(h.query_by_label("Only selected").is_none());
    close(&mut h);
    // only what's selected
    h.state_mut().ed.selected = ["f2".to_string()].into();
    open(&mut h, "PDF");
    assert!(pages(&h, "/Count 1"));
    h.get_by_label("Only selected").click();
    h.run_steps(2);
    assert!(pages(&h, "/Count 3"));
}

/// The new windows with the longest texts, and in a language that's read from the right.
#[test]
fn export_and_general_in_other_languages() {
    let mut h = with_slides();
    system_fonts(&h);
    h.state_mut().prefs.toolbar = excalidraw_rs::app::Toolbar::Top;
    for (code, dark) in [("de-DE", false), ("ar-SA", true), ("hu-HU", true)] {
        excalidraw_rs::lang::set(code);
        h.state_mut().prefs.dark = dark;
        h.state_mut().ed.selected = ["f2".to_string()].into();
        for page in [excalidraw_rs::app::Page::General, excalidraw_rs::app::Page::Appearance] {
            h.state_mut().dialog = Some(Dialog::Preferences(page));
            shot(&mut h, &format!("lang-{page:?}-{code}"));
        }
        h.state_mut().dialog = None;
        h.state_mut().open_export();
        shot(&mut h, &format!("lang-png-{code}"));
        for format in ["PDF", "PowerPoint"] {
            h.get_by_label(format).click();
            h.run_steps(3);
            if let Some(Dialog::Export { settings, .. }) = &mut h.state_mut().dialog {
                settings.paper = excalidraw_rs::export::Paper::A4;
            }
            shot(&mut h, &format!("lang-{format}-{code}"));
        }
        // nothing is out of the window
        let named: Vec<_> = h.query_all_by_label_contains("PowerPoint").map(|n| n.rect()).collect();
        assert!(named.len() == 2 && named.iter().all(|r| r.right() < 1140.0), "{named:?}");
        h.state_mut().dialog = None;
    }
    // it fits into the smallest window
    excalidraw_rs::lang::set("en");
    h.set_size(vec2(680.0, 420.0));
    h.run_steps(3);
    h.state_mut().open_export();
    let img = shot(&mut h, "export-small");
    assert_eq!(img.dimensions(), (680, 420));
    let save = h.get_by_label("Save PNG").rect();
    assert!(save.bottom() < 410.0 && save.left() > 340.0, "{save:?}");
}

/// A picture with the drawing in it is a drawing again when it's opened or dropped.
#[test]
fn pictures_can_have_the_drawing_in_them() {
    let dir = test_dir("embedded");
    std::fs::create_dir_all(&dir).unwrap();
    let mut h = start();
    draw_box(&mut h, pos2(400.0, 200.0), "Größe");
    let drawn = els(&h);
    key(&mut h, Key::E, CTRL | Modifiers::SHIFT);
    pause(&mut h);
    let plain = h.state().export_png().unwrap();
    h.get_by_label("Include drawing data").click();
    h.run_steps(2);
    shot(&mut h, "export-png");
    // the scale changes how many pixels there are
    let size = |b: &[u8]| image::load_from_memory(b).unwrap().width();
    h.get_by_label("3×").click();
    h.run_steps(2);
    let png = h.state().export_png().unwrap();
    assert!((size(&png) as f64 / size(&plain) as f64 - 1.5).abs() < 0.01);
    h.get_by_label("SVG").click();
    h.run_steps(3);
    shot(&mut h, "export-svg");
    let svg = h.state().export_svg().unwrap();
    assert!(svg.contains("<metadata>") && h.query_by_label("3×").is_some());
    press(&mut h, Key::Escape);
    assert!(h.state().dialog.is_none());
    for (name, bytes) in [("one.png", &png[..]), ("two.svg", svg.as_bytes()), ("none.png", &plain)] {
        std::fs::write(dir.join(name), bytes).unwrap();
    }
    let ctx = h.ctx.clone();
    for (name, tab) in [("one.png", "one"), ("two.svg", "two")] {
        h.state_mut().open_path(&ctx, &dir.join(name));
        h.run_steps(3);
        assert_eq!(h.state().document_name(), tab);
        // saving asks for a place, as the picture isn't the drawing's file
        assert!(h.state().tab_path(h.state().front_tab()).is_none() && !h.state().ed.is_dirty());
        let now = els(&h);
        assert_eq!(now.len(), drawn.len());
        assert!(now.iter().zip(&drawn).all(|(a, b)| a.id == b.id && a.source_text() == b.source_text() && a.x == b.x));
    }
    let before = h.state().front_tab();
    h.state_mut().open_path(&ctx, &dir.join("none.png"));
    h.run_steps(3);
    assert!(h.state().front_tab() == before && h.query_by_label_contains("isn't an Excalidraw drawing").is_some());
    drop(h);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn without_frames_the_panel_says_how_to_make_slides() {
    let mut h = start();
    h.state_mut().prefs.side_pinned = true;
    press(&mut h, Key::F5);
    assert_eq!(h.state().presented(), None);
    shot(&mut h, "no-slides");
    assert!(h.query_by_label_contains("Each frame becomes a slide").is_some());
    // the toolbar has one as well
    let right = h.get_all_by_label("Frame tool (F)").map(|n| n.rect().center()).max_by(|a, b| a.x.total_cmp(&b.x));
    click(&mut h, right.unwrap());
    h.run_steps(2);
    assert_eq!(h.state().tool, Tool::Frame);
    drag(&mut h, pos2(300.0, 200.0), pos2(700.0, 450.0));
    h.run_steps(3);
    assert!(h.query_by_label("1 Frame").is_some());
}

/// A box with a text in it, that's selected.
fn draw_box(h: &mut H, from: Pos2, text: &str) {
    press(h, Key::R);
    drag(h, from, from + vec2(160.0, 80.0));
    if !text.is_empty() {
        press(h, Key::Enter);
        write(h, text);
        press(h, Key::Escape);
    }
    pause(h);
}

/// The names in the library, in the order they're shown.
fn kept(h: &mut H) -> Vec<String> {
    h.state_mut().library.items().into_iter().map(|i| i.name).collect()
}

/// Where something in the library is, or its tick box.
fn tile(h: &H, name: &str, role: egui::accesskit::Role) -> egui::Rect {
    h.get_by_role_and_label(role, name).rect()
}

const TILE: egui::accesskit::Role = egui::accesskit::Role::Button;
const TICK: egui::accesskit::Role = egui::accesskit::Role::CheckBox;

/// Opening the panel again shows the pictures there were, without drawing them again.
#[test]
fn a_closed_library_keeps_its_pictures() {
    use excalidraw_rs::side::Side;
    let dir = test_dir("library-pictures");
    let mut h = start_with(Some(dir.clone()), None);
    draw_box(&mut h, pos2(400.0, 200.0), "Log in");
    let ctx = h.ctx.clone();
    h.state_mut().add_to_library(&ctx);
    h.run_steps(5);
    press(&mut h, Key::Enter);
    let pictures = |h: &H| -> Vec<egui::TextureId> {
        h.ctx.tex_manager().read().allocated().filter(|(_, m)| m.name == "library item").map(|(id, _)| *id).collect()
    };
    let before = pictures(&h);
    assert_eq!(before.len(), 1);
    h.state_mut().open_side(None);
    h.run_steps(5);
    h.state_mut().open_side(Some(Side::Library));
    h.run_steps(5);
    assert_eq!(pictures(&h), before);
    std::fs::remove_dir_all(&dir).unwrap();
}

/// The library only has previews of large images, and the drawing gets them as they were.
#[test]
fn large_images_are_beside_the_library() {
    use excalidraw_rs::side::Side;
    let dir = test_dir("library-originals");
    std::fs::create_dir_all(&dir).unwrap();
    let photo = dir.join("photo.jpg");
    let mut s = 1u32;
    let noise = image::RgbImage::from_fn(1600, 1200, |x, y| {
        s = s.wrapping_mul(1664525).wrapping_add(1013904223);
        image::Rgb([(x / 7) as u8 ^ (s >> 27) as u8, (y / 5) as u8 ^ (s >> 27) as u8, 90])
    });
    noise.save(&photo).unwrap();
    let bytes = std::fs::read(&photo).unwrap();
    let shelf = dir.join("library").join("personal.excalidrawlib");
    let images = || -> Vec<PathBuf> {
        dir.join("library").join("images").read_dir().map(|d| d.map(|f| f.unwrap().path()).collect()).unwrap_or_default()
    };
    // what the drawing has of its images
    let drawn = |h: &H| -> Vec<Option<Vec<u8>>> {
        let ed = &h.state().ed;
        let ids = ed.elements().iter().filter_map(|e| e.file_id.clone());
        ids.map(|id| ed.scene.files[&id].bytes().filter(|_| ed.scene.files[&id].extra.is_empty())).collect()
    };
    let add = |h: &mut H, name: &str| {
        let ctx = h.ctx.clone();
        h.state_mut().add_to_library(&ctx);
        h.run_steps(3);
        write(h, name);
        press(h, Key::Enter);
        h.run_steps(3);
    };
    // reading and saving is done aside
    let said = |h: &mut H, text: &str| {
        for _ in 0..400 {
            h.step();
            if h.state().toast.as_ref().is_some_and(|t| t.0.contains(text)) {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        panic!("{text} isn't said, but {:?}", h.state().toast);
    };
    let clear = |h: &mut H| {
        h.state_mut().ed.select_all();
        h.state_mut().ed.delete_selected();
        h.run_steps(2);
    };
    let insert = |h: &mut H, name: &str| {
        let id = h.state_mut().library.items().into_iter().find(|i| i.name == name).unwrap().id;
        h.state_mut().insert_items(&[id], [300.0, 300.0]);
        h.run_steps(2);
    };

    let mut h = start_with(Some(dir.clone()), None);
    let ctx = h.ctx.clone();
    h.state_mut().insert_image_file(&ctx, &photo, [300.0, 300.0]);
    h.run_steps(3);
    add(&mut h, "Photo");
    assert_eq!((images().len(), std::fs::read(&images()[0]).unwrap() == bytes), (1, true));
    assert!(shelf.metadata().unwrap().len() < 60_000 && bytes.len() > 200_000);
    assert!(drawn(&h) == [Some(bytes.clone())], "the drawing keeps its own");
    shot(&mut h, "library-preview");
    // the one that's there already is used
    insert(&mut h, "Photo");
    assert_eq!((els(&h).len(), h.state().ed.scene.files.len()), (2, 1));
    h.state_mut().ed.selected = [els(&h)[0].id.clone()].into();
    add(&mut h, "Again");
    assert_eq!((kept(&mut h).len(), images().len()), (2, 1));
    leave(&mut h);
    drop(h);

    let mut h = start_with(Some(dir.clone()), None);
    let ctx = h.ctx.clone();
    clear(&mut h);
    insert(&mut h, "Photo");
    assert!(drawn(&h) == [Some(bytes.clone())]);

    // a file for others has it all, and nothing of where it was
    let out = dir.join("out.excalidrawlib");
    h.state_mut().save_library(&ctx, &out);
    said(&mut h, "The images in this library only show in Excalidraw RS");
    let text = std::fs::read_to_string(&out).unwrap();
    assert!(!text.contains("\"original\"") && !dir.join("out.excalidrawlib.tmp").exists());
    let all = excalidraw_rs::library::parse(&text).unwrap();
    assert!(all.len() == 2 && all.iter().all(|i| i.files.values().all(|f| f.bytes().unwrap() == bytes)));
    // where it can't be saved
    h.state_mut().save_library(&ctx, &dir.join("nowhere").join("out.excalidrawlib"));
    for _ in 0..200 {
        h.step();
        if h.state().dialog.is_some() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert!(matches!(h.state().dialog, Some(Dialog::CantSave { .. })) && h.state().toast.is_none());
    press(&mut h, Key::Escape);
    h.run_steps(3);
    h.state_mut().dialog = None;

    // opening it changes nothing, as it's all there
    h.state_mut().open_path(&ctx, &out);
    said(&mut h, "Added to library");
    assert_eq!((kept(&mut h).len(), images().len()), (2, 1));

    // someone took the image away
    let (place, before) = (images()[0].clone(), els(&h).len());
    std::fs::remove_file(&place).unwrap();
    insert(&mut h, "Photo");
    said(&mut h, "The full image is missing from the library folder");
    assert_eq!(els(&h).len(), before);
    shot(&mut h, "library-image-missing");
    h.state_mut().save_library(&ctx, &dir.join("less.excalidrawlib"));
    said(&mut h, "Excalidraw RS\nThe full image is missing");
    let less = excalidraw_rs::library::parse(&std::fs::read_to_string(dir.join("less.excalidrawlib")).unwrap()).unwrap();
    assert!(less.iter().all(|i| i.files.values().all(|f| f.bytes().unwrap().len() < 60_000)));
    // opening the file brings it back
    h.state_mut().open_path(&ctx, &out);
    said(&mut h, "Added to library");
    insert(&mut h, "Photo");
    assert!(els(&h).len() == before + 1 && drawn(&h).iter().all(|b| b.as_ref() == Some(&bytes)));

    // it goes with the last one that has it
    let id = |h: &mut H, name: &str| h.state_mut().library.items().into_iter().find(|i| i.name == name).unwrap().id;
    let one = id(&mut h, "Again");
    h.state_mut().remove_items(&ctx, &[one]);
    assert!(images() == std::slice::from_ref(&place));
    let one = id(&mut h, "Photo");
    h.state_mut().remove_items(&ctx, &[one]);
    assert!(kept(&mut h).is_empty() && !place.parent().unwrap().exists());
    assert!(drawn(&h).iter().all(|b| b.as_ref() == Some(&bytes)));
    leave(&mut h);
    drop(h);

    // one with everything in it, as they were for a while, is changed once it's read
    std::fs::copy(&out, &shelf).unwrap();
    let mut h = start_with(Some(dir.clone()), None);
    let ctx = h.ctx.clone();
    h.state_mut().open_side(Some(Side::Library));
    wait_for(&mut h, "Browse libraries");
    assert_eq!((kept(&mut h).len(), images()), (2, vec![place.clone()]));
    assert!(shelf.metadata().unwrap().len() < 60_000);
    // nothing is lost if it can't be kept
    std::fs::remove_file(&shelf).unwrap();
    std::fs::create_dir(&shelf).unwrap();
    let other = dir.join("other.png");
    noise.save(&other).unwrap();
    clear(&mut h);
    h.state_mut().insert_image_file(&ctx, &other, [300.0, 300.0]);
    h.run_steps(3);
    h.state_mut().add_to_library(&ctx);
    assert_eq!((kept(&mut h).len(), images()), (2, vec![place]));
    drop(h);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn things_are_kept_in_the_library() {
    let dir = test_dir("library");
    let mut h = start_with(Some(dir.clone()), None);
    h.state_mut().prefs.side_pinned = true;
    h.get_by_label("Side panel").click();
    h.run_steps(5);
    wait_for(&mut h, "No items added yet...");
    shot(&mut h, "library-empty");
    h.get_by_label("Side panel").click();
    h.run_steps(3);
    assert!(h.query_by_label("Browse libraries").is_none());

    // from the menu, and it opens the panel and asks for a name
    draw_box(&mut h, pos2(400.0, 200.0), "Log in");
    right_click(&mut h, pos2(480.0, 201.0));
    h.get_by_label("Add to library").click();
    h.run_steps(5);
    assert_eq!(kept(&mut h), ["Log in"]);
    shot(&mut h, "library-naming");
    assert!(h.query_by_label("Type a name, then press Enter").is_some());
    write(&mut h, "Sign r");
    press(&mut h, Key::Enter);
    assert_eq!(kept(&mut h), ["Sign r"]);
    assert_eq!((els(&h).len(), h.state().tool), (2, Tool::Select), "the letters weren't shortcuts");
    press(&mut h, Key::F6);
    assert!(!h.state().library.open, "F6 closes it");
    press(&mut h, Key::F6);
    assert!(h.state().library.open, "and opens it again");
    press(&mut h, Key::F4);
    assert!(h.state().slides.open && !h.state().library.open, "F4 shows the slides instead");
    press(&mut h, Key::F6);
    assert!(h.state().library.open && !h.state().slides.open);
    h.get_by_label("Menu").click();
    h.run_steps(3);
    offers(&h, &["Export library"], &["Export 1..."]);
    shot(&mut h, "library-menu-all");
    press(&mut h, Key::Escape);

    // with the + and with Esc, which keeps what was suggested
    h.state_mut().ed.selected.clear();
    draw_box(&mut h, pos2(400.0, 400.0), "");
    h.get_by_label("Add to library").click();
    h.run_steps(3);
    write(&mut h, "no");
    press(&mut h, Key::Escape);
    assert_eq!(kept(&mut h), ["Item 1", "Sign r"]);
    assert_eq!(h.state().ed.selected.len(), 1, "Esc only ended the typing");

    // a click puts one in the middle, a drag where it's dropped
    let before = els(&h).len();
    let p = tile(&h, "Sign r", TILE).center();
    click(&mut h, p);
    h.run_steps(2);
    assert_eq!(els(&h).len(), before + 2);
    let ids = h.state().ed.selected.clone();
    let c = h.state().ed.bounds_of(&ids).unwrap().center();
    let seen = h.state().canvas.rect.center() - vec2(excalidraw_rs::side::PANEL / 2.0, 0.0);
    let middle = h.state().canvas.to_scene(seen);
    assert!((c[0] - middle[0]).abs() < 1.0 && (c[1] - middle[1]).abs() < 1.0);
    pause(&mut h);
    let to = pos2(300.0, 600.0);
    h.event(Event::PointerMoved(p));
    h.step();
    button(&mut h, p, PointerButton::Primary, true, Modifiers::NONE);
    for i in 1..=5 {
        h.event(Event::PointerMoved(p + (to - p) * (i as f32 / 5.0)));
        h.step();
    }
    shot(&mut h, "library-dragging");
    button(&mut h, to, PointerButton::Primary, false, Modifiers::NONE);
    h.run_steps(2);
    assert_eq!(els(&h).len(), before + 4);
    let ids = h.state().ed.selected.clone();
    let c = h.state().ed.bounds_of(&ids).unwrap().center();
    assert_eq!(c, h.state().canvas.to_scene(to));
    // back on the panel, or with Esc, nothing comes of it
    pause(&mut h);
    drag(&mut h, p, p + vec2(20.0, 200.0));
    h.event(Event::PointerMoved(p));
    h.step();
    button(&mut h, p, PointerButton::Primary, true, Modifiers::NONE);
    h.event(Event::PointerMoved(to));
    h.run_steps(2);
    press(&mut h, Key::Escape);
    button(&mut h, to, PointerButton::Primary, false, Modifiers::NONE);
    h.run_steps(2);
    assert_eq!(els(&h).len(), before + 4);
    key(&mut h, Key::Z, CTRL);
    assert_eq!(els(&h).len(), before + 2, "each is one step");

    // both together
    pause(&mut h);
    for n in ["Sign r", "Item 1"] {
        let t = tile(&h, n, TICK).center();
        click(&mut h, t);
        pause(&mut h);
    }
    shot(&mut h, "library-ticked");
    click(&mut h, p);
    h.run_steps(2);
    assert_eq!(els(&h).len(), before + 5);
    h.get_by_label("Menu").click();
    h.run_steps(3);
    offers(&h, &["Export 2..."], &["Export library"]);
    shot(&mut h, "library-menu");
    press(&mut h, Key::Escape);

    // a new name, with a double click and from the menu
    for n in ["Item 1", "Sign r"] {
        let t = tile(&h, n, TICK).center();
        click(&mut h, t);
        pause(&mut h);
    }
    let r = tile(&h, "Item 1", TILE);
    let name = r.center_bottom() + vec2(0.0, 10.0);
    click(&mut h, name);
    click(&mut h, name);
    h.run_steps(2);
    write(&mut h, "Box");
    click(&mut h, pos2(200.0, 700.0));
    h.run_steps(2);
    assert_eq!(kept(&mut h), ["Box", "Sign r"]);
    pause(&mut h);
    right_click(&mut h, r.center());
    shot(&mut h, "library-item-menu");
    h.get_by_label("Rename").click();
    h.run_steps(3);
    write(&mut h, "no");
    press(&mut h, Key::Escape);
    assert_eq!(kept(&mut h), ["Box", "Sign r"], "Esc keeps the old one");

    // it's there the next time, and in dark mode
    leave(&mut h);
    drop(h);
    let mut h = start_with(Some(dir.clone()), None);
    h.state_mut().prefs.dark = true;
    h.get_by_label("Side panel").click();
    wait_for(&mut h, "Browse libraries");
    h.run_steps(5);
    assert_eq!(kept(&mut h), ["Box", "Sign r"]);
    shot(&mut h, "library-dark");

    // looking for something
    h.get_by_role(egui::accesskit::Role::TextInput).focus();
    h.run_steps(2);
    write(&mut h, "SIGN");
    assert!(h.query_by_label("Library matches").is_some() && h.query_by_role_and_label(TILE, "Box").is_none());
    h.get_by_label("Clear search").click();
    h.run_steps(2);

    // deleting asks first
    for (button, left) in [("Cancel", 2), ("Delete", 1)] {
        let at = tile(&h, "Box", TILE).center();
        right_click(&mut h, at);
        h.get_by_label("Delete").click();
        h.run_steps(3);
        assert!(h.query_by_label("Delete 1 item(s) from library?").is_some());
        h.get_by_label(button).click();
        h.run_steps(3);
        assert_eq!(kept(&mut h).len(), left);
    }
    // the slides are in the same place, so it's one or the other
    press(&mut h, Key::F4);
    h.run_steps(3);
    assert!(h.query_by_label("Browse libraries").is_none());
    press(&mut h, Key::F6);
    h.run_steps(3);
    assert!(h.query_by_label("Browse libraries").is_some() && h.query_by_label("Start presentation").is_none());
    h.get_by_label("Menu").click();
    h.run_steps(3);
    h.get_by_label("Reset library").click();
    h.run_steps(3);
    h.get_by_label("Delete").click();
    h.run_steps(3);
    assert!(kept(&mut h).is_empty());
    drop(h);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_loose_panel_closes_by_a_click_elsewhere() {
    let dir = test_dir("side");
    let mut h = start_with(Some(dir.clone()), None);
    let open = |h: &H| (h.state().library.open, h.state().slides.open);
    let pin = "Keep sidebar open";
    draw_box(&mut h, pos2(400.0, 200.0), "Log in");
    assert!(h.query_by_label("Opacity").is_some());
    h.get_by_label("Side panel").click();
    h.run_steps(3);
    wait_for(&mut h, "Browse libraries");
    shot(&mut h, "side-loose");
    assert!(h.query_by_label("Opacity").is_none(), "the panel lies over the properties");
    // the search and the dots are there without anything in it, on one line
    let (search, menu) = (h.get_by_role(egui::accesskit::Role::TextInput).rect(), h.get_by_label("Menu").rect());
    assert!((search.center().y - menu.center().y).abs() < 1.0 && search.right() < menu.left(), "{search:?} {menu:?}");

    // what's selected is still so, and naming it isn't a reason to close
    h.get_by_label("Add to library").click();
    h.run_steps(3);
    write(&mut h, "Door");
    click(&mut h, pos2(300.0, 600.0));
    h.run_steps(3);
    assert_eq!((kept(&mut h), open(&h)), (vec!["Door".to_string()], (true, false)));
    pause(&mut h);

    // nor is dragging something out of it
    let (from, to) = (tile(&h, "Door", TILE).center(), pos2(300.0, 500.0));
    let before = els(&h).len();
    drag(&mut h, from, to);
    h.run_steps(2);
    assert_eq!((els(&h).len(), open(&h)), (before + 2, (true, false)));
    pause(&mut h);

    // nor its menus, which are closed first, and what they ask
    h.get_by_label("Menu").click();
    h.run_steps(3);
    click(&mut h, pos2(300.0, 650.0));
    h.run_steps(3);
    assert!(h.query_by_label("Reset library").is_none() && open(&h).0);
    pause(&mut h);
    h.get_by_label("Menu").click();
    h.run_steps(3);
    press(&mut h, Key::Escape);
    h.run_steps(2);
    assert!(h.query_by_label("Reset library").is_none() && open(&h).0);
    h.get_by_label("Menu").click();
    h.run_steps(3);
    h.get_by_label("Reset library").click();
    h.run_steps(3);
    let p = h.get_by_label("Cancel").rect().center();
    click(&mut h, p);
    h.run_steps(3);
    assert!(h.state().dialog.is_none() && open(&h).0);
    pause(&mut h);

    // the button below closes it, and doesn't open it again right away
    let p = h.get_by_label("Side panel").rect().center();
    click(&mut h, p);
    h.run_steps(3);
    assert_eq!(open(&h), (false, false));
    pause(&mut h);
    // the one that was open last comes back
    click(&mut h, p);
    h.run_steps(3);
    assert_eq!(open(&h), (true, false));
    h.get_by_role_and_label(TILE, "Slides").click();
    h.run_steps(3);
    assert_eq!(open(&h), (false, true));
    pause(&mut h);
    click(&mut h, p);
    h.run_steps(3);
    assert_eq!(open(&h), (false, false));
    pause(&mut h);
    click(&mut h, p);
    h.run_steps(3);
    assert_eq!(open(&h), (false, true));
    shot(&mut h, "side-slides-loose");
    pause(&mut h);
    click(&mut h, pos2(300.0, 650.0));
    h.run_steps(3);
    assert_eq!(open(&h), (false, false), "the slides close too");
    pause(&mut h);

    // Esc closes it and nothing else
    key(&mut h, Key::A, CTRL);
    let selected = h.state().ed.selected.clone();
    press(&mut h, Key::F6);
    h.run_steps(3);
    press(&mut h, Key::Escape);
    assert_eq!((open(&h), &h.state().ed.selected), ((false, false), &selected));
    press(&mut h, Key::Escape);
    assert!(h.state().ed.selected.is_empty());

    // pinned it stays, beside the properties
    key(&mut h, Key::A, CTRL);
    press(&mut h, Key::F6);
    h.run_steps(3);
    h.get_by_label(pin).click();
    h.run_steps(3);
    shot(&mut h, "side-pinned");
    let edge = h.get_by_label("Opacity").rect().right();
    assert!(edge < h.get_by_label("Menu").rect().right() - 200.0);
    click(&mut h, pos2(300.0, 650.0));
    press(&mut h, Key::Escape);
    h.run_steps(3);
    assert_eq!(open(&h), (true, false));
    pause(&mut h);
    // for both, and one is as wide as the other
    let close = h.get_by_label("Close").rect();
    h.get_by_role_and_label(TILE, "Slides").click();
    h.run_steps(3);
    assert_eq!((open(&h), h.get_by_label("Close").rect()), ((false, true), close));
    click(&mut h, pos2(300.0, 650.0));
    h.run_steps(3);
    assert_eq!(open(&h), (false, true));
    h.get_by_role_and_label(TILE, "Library").click();
    h.run_steps(3);
    assert_eq!(open(&h), (true, false));

    // it's as it was the next time
    leave(&mut h);
    drop(h);
    let mut h = start_with(Some(dir.clone()), None);
    assert!(h.state().prefs.side_pinned);
    h.state_mut().prefs.dark = true;
    press(&mut h, Key::F6);
    wait_for(&mut h, "Browse libraries");
    shot(&mut h, "side-pinned-dark");
    h.get_by_label(pin).click();
    h.run_steps(3);
    shot(&mut h, "side-loose-dark");
    pause(&mut h);
    click(&mut h, pos2(300.0, 650.0));
    h.run_steps(3);
    assert_eq!(open(&h), (false, false));
    drop(h);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn library_files_are_opened_and_saved() {
    let dir = test_dir("library-files");
    let mut h = start();
    let ctx = h.ctx.clone();
    let shape = |id: &str| serde_json::json!({ "id": id, "type": "ellipse", "x": 0, "y": 0, "width": 90, "height": 60 });
    let items = serde_json::json!([
        { "id": "a", "status": "unpublished", "name": "Mine", "elements": [shape("1")] },
        { "id": "b", "status": "published", "name": "Theirs", "elements": [shape("2")] },
        { "id": "c", "status": "published", "elements": [shape("3")] },
    ]);
    let file = dir.join("things.excalidrawlib");
    std::fs::write(&file, serde_json::json!({ "type": "excalidrawlib", "version": 2, "libraryItems": items }).to_string()).unwrap();
    h.state_mut().open_path(&ctx, &file);
    h.run_steps(5);
    assert!(h.state().library.open && els(&h).is_empty() && h.state().tab_count() == 1, "it isn't a drawing");
    assert_eq!(kept(&mut h), ["Mine", "Theirs", "Item 1"]);
    assert!(h.query_by_label("Excalidraw Library").is_some());
    // what's there isn't added again
    h.state_mut().open_path(&ctx, &file);
    assert_eq!(kept(&mut h).len(), 3);

    let out = dir.join("out.excalidrawlib");
    h.state_mut().save_library(&ctx, &out);
    let saved = excalidraw_rs::library::parse(&std::fs::read_to_string(&out).unwrap()).unwrap();
    assert_eq!(saved.iter().map(|i| i.name.as_str()).collect::<Vec<_>>(), ["Mine", "Theirs", "Item 1"]);
    std::fs::write(&file, "something else").unwrap();
    h.state_mut().open_path(&ctx, &file);
    assert!(h.state().toast.as_ref().unwrap().0.contains("Couldn't load library"));
    // image without backing file data is rejected
    let id = new_id();
    h.state_mut().ed.add(Element { id: id.clone(), width: 50.0, height: 50.0, ..Element::new(Kind::Image) });
    h.state_mut().ed.selected = [id].into();
    h.state_mut().add_to_library(&ctx);
    assert_eq!(kept(&mut h).len(), 3);

    // image with backing file data is kept, rendered in the panel, saved and inserted back
    let img_path = dir.join("red.png");
    image::RgbaImage::from_pixel(40, 40, image::Rgba([220, 20, 20, 255])).save(&img_path).unwrap();
    h.state_mut().ed.selected.clear();
    h.state_mut().insert_image_file(&ctx, &img_path, [500.0, 300.0]);
    h.run_steps(3);
    h.state_mut().add_to_library(&ctx);
    h.run_steps(5);
    assert_eq!(kept(&mut h), ["Item 1", "Mine", "Theirs", "Item 1"], "the published one doesn't count");
    write(&mut h, "Red");
    press(&mut h, Key::Enter);
    h.run_steps(5);
    assert_eq!(kept(&mut h), ["Red", "Mine", "Theirs", "Item 1"]);
    let panel_img = shot(&mut h, "library-with-image");
    let red_in_panel = panel_img
        .enumerate_pixels()
        .filter(|(x, _, p)| *x > 1000 && p.0[0] > 180 && p.0[1] < 80 && p.0[2] < 80)
        .count();
    assert!(red_in_panel > 200, "expected red image thumbnail in library panel, got {red_in_panel}");

    let out_with_img = dir.join("out-img.excalidrawlib");
    h.state_mut().save_library(&ctx, &out_with_img);
    let saved_with_img = excalidraw_rs::library::parse(&std::fs::read_to_string(&out_with_img).unwrap()).unwrap();
    assert!(saved_with_img.iter().any(|i| !i.files.is_empty()));
    let note = "The images in this library only show in Excalidraw RS";
    assert!(h.state().toast.as_ref().unwrap().0.ends_with(note));
    h.run_steps(2);
    shot(&mut h, "library-images-note");

    // inserting the library image restores its file payload on the canvas
    h.state_mut().ed.scene.elements.clear();
    h.state_mut().ed.scene.files.clear();
    let r = tile(&h, "Red", TILE);
    click(&mut h, r.center());
    h.run_steps(3);
    assert_eq!(els(&h).len(), 1);
    assert_eq!(els(&h)[0].kind, Kind::Image);
    let fid = els(&h)[0].file_id.clone().unwrap();
    assert!(h.state().ed.scene.files.contains_key(&fid));

    drop(h);
    std::fs::remove_dir_all(&dir).unwrap();
}

/// A site with public libraries, on this computer. Gives its address, and what it was asked for.
fn library_site() -> (String, std::sync::mpsc::Receiver<String>) {
    use std::io::{BufRead, BufReader, Write};
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let at = format!("http://{}", l.local_addr().unwrap());
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let names = ["Cloud icons", "Stick figures", "Web kit", "UML", "Drwnio", "Data flow", "Forms", "Office plan"];
        let list: Vec<_> = names.iter().enumerate().map(|(i, n)| serde_json::json!({
            "name": n, "description": "Shapes to draw with", "authors": [{ "name": format!("Author {i}") }],
            "source": format!("a{i}/my lib.excalidrawlib"), "preview": format!("a{i}/p.png"), "created": format!("2024-01-0{}", i + 1),
        })).collect();
        let shape = |id: &str, kind: &str| serde_json::json!({ "id": id, "type": kind, "x": 0, "y": 0, "width": 90, "height": 60 });
        let library = serde_json::json!({ "type": "excalidrawlib", "version": 1,
            "library": [[shape("1", "ellipse")], [shape("2", "diamond")]] });
        let mut png = std::io::Cursor::new(vec![]);
        image::RgbaImage::from_pixel(600, 300, image::Rgba([0, 0, 255, 255])).write_to(&mut png, image::ImageFormat::Png).unwrap();
        for s in l.incoming() {
            let mut s = s.unwrap();
            let lines = BufReader::new(s.try_clone().unwrap()).lines().map_while(Result::ok);
            let head: Vec<String> = lines.take_while(|l| !l.is_empty()).collect();
            let path = head[0].split(' ').nth(1).unwrap_or_default().to_string();
            let body = match path.as_str() {
                "/libraries.json" => serde_json::to_vec(&list).unwrap(),
                "/stats.json" => br#"{"a1-my lib":{"total":201634},"a2-my lib":{"total":50}}"#.to_vec(),
                p if p.ends_with(".png") => png.get_ref().clone(),
                p if p.starts_with("/libraries/a5/") => b"broken".to_vec(),
                p if p.ends_with("/my%20lib.excalidrawlib") => library.to_string().into_bytes(),
                _ => b"no".to_vec(),
            };
            let _ = tx.send(path);
            let _ = write!(s, "HTTP/1.1 200 OK\r\ncontent-length: {}\r\nconnection: close\r\n\r\n", body.len());
            let _ = s.write_all(&body);
        }
    });
    (at, rx)
}

#[test]
fn public_libraries_are_browsed() {
    let (site, asked) = library_site();
    let dir = test_dir("browse");
    let mut h = start_with(Some(dir.clone()), None);
    // without a connection it says so
    h.state_mut().library.browse.site = Some("http://127.0.0.1:9".into());
    h.get_by_label("Side panel").click();
    wait_for(&mut h, "Browse libraries");
    h.get_by_label("Browse libraries").click();
    wait_for(&mut h, "The libraries couldn't be loaded.");
    shot(&mut h, "browse-failed");
    assert!(asked.try_recv().is_err());
    h.state_mut().library.browse.site = Some(site);
    h.get_by_label("Try again").click();
    wait_for(&mut h, "Add Stick figures");
    // the pictures come by themselves
    let blue = |img: &image::RgbaImage| img.pixels().filter(|p| p.0[..3] == [0, 0, 255]).count();
    for _ in 0..200 {
        h.step();
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(blue(&shot(&mut h, "browse")) > 20000);
    let left = |h: &H, n: &str| h.get_by_label(&format!("Add {n}")).rect().min;
    // the one that's downloaded most is the first
    assert!(left(&h, "Stick figures").y == left(&h, "Web kit").y && left(&h, "Stick figures").x < left(&h, "Web kit").x);
    h.get_by_label("Newest").click();
    h.run_steps(3);
    assert!(left(&h, "Office plan").x < left(&h, "Forms").x);

    // one that can't be added says so
    h.get_by_label("Add Data flow").click();
    for _ in 0..200 {
        h.step();
        std::thread::sleep(std::time::Duration::from_millis(10));
        if h.state().toast.is_some() {
            break;
        }
    }
    assert!(h.state().toast.as_ref().unwrap().0.contains("Data flow") && h.query_by_label("Add Data flow").is_some());
    shot(&mut h, "browse-broken");

    // the field has the focus
    write(&mut h, "author 1");
    h.run_steps(3);
    assert!(h.query_by_label("Add Forms").is_none());
    h.get_by_label("Add Stick figures").click();
    wait_for(&mut h, "Added Stick figures");
    assert_eq!(kept(&mut h), ["Item 1", "Item 2"]);
    assert!(els(&h).is_empty() && h.state().tool == Tool::Select);
    // however slowly the mouse gets there, past the hint of the card
    let (button, about) = (h.get_by_label("Added Stick figures").rect(), "Shapes to draw with");
    let hint = "Click to remove its items from your library";
    h.event(Event::PointerMoved(button.left_center() - vec2(12.0, 0.0)));
    h.run_steps(60);
    assert!(h.query_by_label(about).is_some() && h.query_by_label(hint).is_none());
    for x in 0..30 {
        h.event(Event::PointerMoved(button.left_center() + vec2(x as f32 - 10.0, 0.0)));
        h.step();
    }
    h.run_steps(60);
    shot(&mut h, "browse-hint");
    assert!(h.query_by_label(hint).is_some() && h.query_by_label(about).is_none());
    // and it can be taken out again
    h.get_by_label("Added Stick figures").click();
    h.run_steps(3);
    assert!(kept(&mut h).is_empty());
    h.get_by_label("Add Stick figures").click();
    wait_for(&mut h, "Added Stick figures");
    h.state_mut().prefs.dark = true;
    shot(&mut h, "browse-dark");
    h.state_mut().prefs.dark = false;
    press(&mut h, Key::Escape);
    h.run_steps(3);
    assert!(h.state().dialog.is_none() && h.query_by_label("Excalidraw Library").is_some());
    shot(&mut h, "browse-after");
    leave(&mut h);
    drop(h);

    // it's there without the site
    let mut h = start_with(Some(dir.clone()), None);
    assert_eq!(kept(&mut h), ["Item 1", "Item 2"]);
    drop(h);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn the_library_fits_in_every_language() {
    let (site, _asked) = library_site();
    let mut h = start();
    system_fonts(&h);
    h.state_mut().library.browse.site = Some(site);
    draw_box(&mut h, pos2(400.0, 200.0), "Log in");
    let ctx = h.ctx.clone();
    h.state_mut().add_to_library(&ctx);
    h.run_steps(5);
    press(&mut h, Key::Enter);
    h.state_mut().browse_libraries(&ctx);
    for _ in 0..60 {
        h.step();
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    h.set_size(vec2(900.0, 560.0));
    for code in ["de-DE", "ru-RU", "fr-FR", "he-IL", "ja-JP", "hu-HU"] {
        excalidraw_rs::lang::set(code);
        shot(&mut h, &format!("browse-{code}"));
    }
    h.state_mut().dialog = None;
    for code in ["de-DE", "ru-RU", "he-IL"] {
        excalidraw_rs::lang::set(code);
        shot(&mut h, &format!("library-{code}"));
    }
}

/// Whether each entry is in the menu that's open.
fn offers(h: &H, there: &[&str], missing: &[&str]) {
    for name in there {
        assert!(h.query_all_by_label(name).next().is_some(), "{name} is missing");
    }
    for name in missing {
        assert!(h.query_all_by_label(name).next().is_none(), "{name} is there");
    }
}

/// Clicks an entry of the menu that "Arrange" opens.
fn arrange(h: &mut H, name: &str) {
    let p = h.get_by_label("Arrange").rect().center();
    h.event(Event::PointerMoved(p));
    h.run_steps(4);
    // the panel at the right can have the same
    let all = h.query_all_by_label(name).map(|n| n.rect().center());
    let to = all.min_by(|a, b| a.x.total_cmp(&b.x)).unwrap();
    // across to it, along the entry
    for i in 1..=6 {
        h.event(Event::PointerMoved(p + vec2((to.x - p.x) * i as f32 / 6.0, 0.0)));
        h.step();
    }
    click(h, to);
    h.run_steps(3);
}

#[test]
fn the_selection_has_a_menu() {
    let mut h = start();
    draw_box(&mut h, pos2(300.0, 150.0), "One");
    right_click(&mut h, pos2(380.0, 151.0));
    shot(&mut h, "menu-one");
    offers(
        &h,
        &["Cut", "Copy", "Paste", "Wrap selection in frame", "Copy to clipboard as PNG", "Copy to clipboard as SVG",
          "Copy to clipboard as text", "Copy styles", "Paste styles", "Unbind text", "Add to library", "Arrange", "Duplicate", "Lock", "Delete"],
        &["Group selection", "Ungroup selection", "Wrap text in a container", "Copy link to object", "Edit line", "Remove frame"],
    );
    // the texts, those in shapes too
    let out = copied(&mut h, "Copy to clipboard as text");
    assert!(matches!(&out[..], [egui::OutputCommand::CopyText(s)] if s == "One"));
    assert!(h.query_by_label("Cut").is_none(), "it closed");

    // what's beside "Arrange" depends on how much there is
    right_click(&mut h, pos2(380.0, 151.0));
    let p = h.get_by_label("Arrange").rect().center();
    h.event(Event::PointerMoved(p));
    h.run_steps(4);
    offers(&h, &["Send to back", "Flip horizontal"], &["Center horizontally", "Distribute horizontally"]);
    press(&mut h, Key::Escape);
    press(&mut h, Key::Escape);
    draw_box(&mut h, pos2(520.0, 280.0), "");
    draw_box(&mut h, pos2(340.0, 430.0), "");
    key(&mut h, Key::A, CTRL);
    pause(&mut h);
    right_click(&mut h, pos2(380.0, 151.0));
    let p = h.get_by_label("Arrange").rect().center();
    h.event(Event::PointerMoved(p));
    h.run_steps(4);
    shot(&mut h, "menu-arrange");
    offers(&h, &["Align left", "Center horizontally", "Distribute vertically", "Group selection"], &[]);
    h.state_mut().prefs.dark = true;
    shot(&mut h, "menu-arrange-dark");
    h.state_mut().prefs.dark = false;
    arrange(&mut h, "Align left");
    assert!(h.query_by_label("Cut").is_none(), "both menus closed");
    assert!(els(&h).iter().filter(|e| e.kind == Kind::Rectangle).all(|e| e.x == 300.0));
    key(&mut h, Key::Z, CTRL);
    assert_eq!(els(&h).iter().filter(|e| e.kind == Kind::Rectangle).map(|e| e.x).collect::<Vec<_>>(), [300.0, 520.0, 340.0]);

    // a frame around them, and away again
    pause(&mut h);
    key(&mut h, Key::A, CTRL);
    right_click(&mut h, pos2(380.0, 151.0));
    h.get_by_label("Wrap selection in frame").click();
    h.run_steps(3);
    let frame = els(&h).iter().find(|e| e.kind == Kind::Frame).cloned().unwrap();
    assert_eq!((frame.x, frame.y, frame.width, frame.height), (284.0, 134.0, 412.0, 392.0));
    assert_eq!(h.state().ed.selected, [frame.id.clone()].into());
    shot(&mut h, "menu-framed");
    pause(&mut h);
    right_click(&mut h, pos2(284.0, 300.0));
    offers(&h, &["Select all elements in frame", "Remove all elements from frame"], &["Wrap selection in frame", "Paste text"]);
    h.get_by_label("Select all elements in frame").click();
    h.run_steps(3);
    assert_eq!(h.state().ed.selected.len(), 3);
    right_click(&mut h, pos2(380.0, 151.0));
    h.get_by_label("Remove frame").click();
    h.run_steps(3);
    assert!(els(&h).iter().all(|e| e.kind != Kind::Frame && e.frame_id.is_none()));
    assert_eq!((els(&h).len(), h.state().ed.selected.len()), (4, 3));

    // a small window scrolls it
    h.set_size(vec2(680.0, 420.0));
    h.run_steps(3);
    right_click(&mut h, pos2(380.0, 151.0));
    shot(&mut h, "menu-low");
    let below = h.get_by_label("Cut").rect().top();
    assert!(below > 32.0, "it's below the title bar, not at {below}");
    // the last entry is reached with the wheel
    h.event(Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: vec2(0.0, -900.0),
        source: egui::MouseWheelSource::Unknown,
        modifiers: Modifiers::NONE,
        phase: egui::TouchPhase::Move,
    });
    h.run_steps(40);
    let last = h.get_by_label("Delete").rect();
    assert!(last.bottom() < 420.0);
    click(&mut h, last.center());
    h.run_steps(3);
    assert!(els(&h).is_empty());
}

#[test]
fn texts_go_in_and_out_of_shapes_from_the_menu() {
    let mut h = start();
    press(&mut h, Key::T);
    click(&mut h, pos2(400.0, 250.0));
    write(&mut h, "Hello there");
    press(&mut h, Key::Escape);
    pause(&mut h);
    let text = els(&h)[0].clone();
    let middle = pos2((text.x + text.width / 2.0) as f32, (text.y + text.height / 2.0) as f32);
    right_click(&mut h, middle);
    offers(&h, &["Wrap text in a container"], &["Unbind text", "Bind text to the container", "Enable text auto-resizing"]);
    h.get_by_label("Wrap text in a container").click();
    h.run_steps(3);
    let (list, chosen) = (els(&h), h.state().ed.selected.clone());
    assert_eq!((list.len(), list[0].kind.clone()), (2, Kind::Rectangle));
    assert_eq!((chosen, list[1].container_id.as_ref()), ([list[0].id.clone()].into(), Some(&list[0].id)));
    shot(&mut h, "menu-wrapped");
    pause(&mut h);
    right_click(&mut h, middle);
    h.get_by_label("Unbind text").click();
    h.run_steps(3);
    assert!(els(&h)[1].container_id.is_none() && h.state().ed.selected.len() == 2);
    right_click(&mut h, middle);
    offers(&h, &["Bind text to the container"], &["Wrap text in a container", "Unbind text"]);
    press(&mut h, Key::Escape);
    h.state_mut().ed.selected = [text.id.clone()].into();
    pause(&mut h);
    right_click(&mut h, middle);
    h.get_by_label("Enable text auto-resizing").click();
    h.run_steps(3);
    assert_eq!(els(&h).iter().find(|e| e.is_text()).unwrap().auto_resize, Some(true));

    // the points of a line
    h.state_mut().ed.selected.clear();
    press(&mut h, Key::L);
    drag(&mut h, pos2(400.0, 400.0), pos2(600.0, 500.0));
    pause(&mut h);
    right_click(&mut h, pos2(460.0, 430.0));
    in_menu(&h, "Edit line").click();
    h.run_steps(3);
    assert!(h.state().line_editing().is_some());
}

#[test]
fn the_menu_of_the_selection_fits_in_every_language() {
    let mut h = start();
    system_fonts(&h);
    draw_box(&mut h, pos2(100.0, 150.0), "One");
    draw_box(&mut h, pos2(100.0, 300.0), "Two");
    draw_box(&mut h, pos2(100.0, 450.0), "Three");
    press(&mut h, Key::T);
    click(&mut h, pos2(100.0, 600.0));
    write(&mut h, "Four");
    press(&mut h, Key::Escape);
    key(&mut h, Key::A, CTRL);
    h.state_mut().ed.group_selected();
    pause(&mut h);
    for code in ["de-DE", "ru-RU", "fr-FR", "he-IL", "hu-HU", "el-GR"] {
        excalidraw_rs::lang::set(code);
        right_click(&mut h, pos2(180.0, 151.0));
        let p = h.get_by_label(excalidraw_rs::lang::t("labels.arrange", "Arrange")).rect().center();
        h.event(Event::PointerMoved(p));
        h.run_steps(4);
        shot(&mut h, &format!("menu-{code}"));
        press(&mut h, Key::Escape);
        press(&mut h, Key::Escape);
    }
}

/// Drawings and folders to choose from.
fn files_dir(name: &str) -> PathBuf {
    let dir = test_dir(name);
    std::fs::create_dir_all(dir.join("Sub")).unwrap();
    for f in ["b.excalidraw", "a.png", ".hidden.excalidraw", "Sub/c.excalidraw"] {
        std::fs::write(dir.join(f), Scene::default().to_file()).unwrap();
    }
    dir
}

#[test]
fn the_file_window_saves() {
    let dir = files_dir("own_save");
    let mut h = start_with(None, Some(dir.join("b.excalidraw")));
    press(&mut h, Key::R);
    drag(&mut h, pos2(400.0, 200.0), pos2(600.0, 320.0));
    h.state_mut().ask_here(Ask::SaveAs);
    h.run_steps(3);
    assert!(h.query_by_label("Sub").is_some() && h.query_by_label("b.excalidraw").is_some());
    assert!(h.query_by_label("a.png").is_none() && h.query_by_label(".hidden.excalidraw").is_none());
    // the name is ready to be typed over, but not its ending
    h.event(Event::Text("new".into()));
    h.run_steps(2);
    h.get_by_label("Sub").click();
    h.run_steps(3);
    h.get_by_label("Save").click();
    h.run_steps(3);
    let new = dir.join("Sub").join("new.excalidraw");
    assert!(std::fs::read_to_string(&new).unwrap().contains("rectangle"));
    assert!(h.state().files.is_none() && !h.state().ed.is_dirty());

    // replacing a file takes a second look
    let was = std::fs::read(dir.join("Sub/c.excalidraw")).unwrap();
    h.state_mut().ask_here(Ask::SaveAs);
    h.run_steps(3);
    h.get_by_label("c.excalidraw").click();
    h.run_steps(3);
    h.get_by_label("Save").click();
    h.run_steps(3);
    shot(&mut h, "file-window");
    assert!(h.query_by_label_contains("is already there").is_some());
    assert_eq!(std::fs::read(dir.join("Sub/c.excalidraw")).unwrap(), was);
    h.get_by_label("Replace").click();
    h.run_steps(3);
    assert_ne!(std::fs::read(dir.join("Sub/c.excalidraw")).unwrap(), was);
    assert!(h.state().files.is_none());
}

#[test]
fn the_file_window_opens_and_cancels() {
    let dir = files_dir("own_open");
    let mut h = start_with(None, Some(dir.join("b.excalidraw")));
    h.state_mut().ask_here(Ask::Open);
    h.run_steps(3);
    h.get_by_label("Sub").click();
    // or it would go on with the click on the folder
    h.run_steps(25);
    let c = h.get_by_label("c.excalidraw").rect().center();
    click(&mut h, c);
    click(&mut h, c);
    h.run_steps(3);
    assert!(h.state().files.is_none());
    assert_eq!(h.state().document_name(), "c");

    // the export's own dialog stays when this one is closed
    press(&mut h, Key::R);
    drag(&mut h, pos2(400.0, 200.0), pos2(600.0, 320.0));
    h.state_mut().dialog = Some(Dialog::Export {
        format: excalidraw_rs::app::Format::Png,
        settings: Default::default(),
        selection: false,
        page: 0,
        preview: None,
    });
    h.run_steps(3);
    h.state_mut().ask_here(Ask::ExportPng);
    h.run_steps(3);
    h.key_press(Key::Escape);
    h.run_steps(3);
    assert!(h.state().files.is_none() && h.state().dialog.is_some());
    h.state_mut().ask_here(Ask::ExportPng);
    h.run_steps(3);
    h.key_press(Key::Enter);
    h.run_steps(3);
    assert!(std::fs::read(dir.join("Sub/c.png")).unwrap().starts_with(b"\x89PNG"));
}

#[test]
fn a_file_dialog_that_fails_or_hangs_is_stood_in_for() {
    use std::time::{Duration, Instant};
    let ago = |s| Instant::now() - Duration::from_secs(s);
    let mut h = start();
    press(&mut h, Key::R);
    drag(&mut h, pos2(400.0, 200.0), pos2(600.0, 320.0));
    // cancelled by the user, who went to it
    let (send, receive) = std::sync::mpsc::channel();
    h.state_mut().wait_for_dialog(Ask::SaveAs, ago(20), receive);
    let ctx = h.ctx.clone();
    let mut input = egui::RawInput { events: vec![Event::WindowFocused(false), Event::Text("x".into())], ..Default::default() };
    eframe::App::raw_input_hook(h.state_mut(), &ctx, &mut input);
    assert_eq!(input.events.len(), 1);
    h.run_steps(2);
    assert!(h.state().is_asking() && h.state().files.is_none());
    send.send(vec![]).unwrap();
    h.run_steps(2);
    assert!(!h.state().is_asking());

    // never answers
    let (send, receive) = std::sync::mpsc::channel();
    h.state_mut().wait_for_dialog(Ask::SaveAs, ago(1), receive);
    h.run_steps(2);
    assert!(h.state().files.is_none());
    h.state_mut().wait_for_dialog(Ask::SaveAs, ago(6), std::sync::mpsc::channel().1);
    drop(send);
    h.run_steps(3);
    assert!(h.state().files.is_some());
    h.get_by_label("Cancel").click();
    h.run_steps(3);
    assert!(!h.state().is_asking());

    // fails after a while, with nothing shown
    let (send, receive) = std::sync::mpsc::channel();
    h.state_mut().wait_for_dialog(Ask::SaveAs, ago(2), receive);
    send.send(vec![]).unwrap();
    h.run_steps(3);
    assert!(h.state().files.is_some() && h.state().ed.is_dirty());
}

#[test]
fn the_middles_of_a_line_show_while_its_points_are_edited() {
    let dir = test_dir("middles");
    let file = dir.join("hexagon.excalidraw");
    let points = "[[0,0],[-62,19],[-63,79],[-8,104],[52,79],[53,21],[0,0]]";
    let e = format!(r##"{{"id":"h","type":"line","x":413,"y":280,"width":116,"height":104,"points":{points},"backgroundColor":"#228be6","fillStyle":"solid","seed":3}}"##);
    std::fs::write(&file, format!(r#"{{"type":"excalidraw","version":2,"elements":[{e}],"appState":{{}},"files":{{}}}}"#)).unwrap();
    let mut h = start_with(None, Some(file));
    let middles = |h: &H| h.state().middles(&els(h)[0], &global_points(&els(h)[0]));
    let at = |h: &H, p: Pt| h.state().canvas.to_screen(p);
    // selected, it has only its points
    let center = at(&h, [405.0, 330.0]);
    click(&mut h, center);
    h.run_steps(30);
    assert_eq!(h.state().ed.selected.len(), 1);
    assert!(middles(&h).is_empty());
    let before = shot(&mut h, "line-selected");

    // edited, each side has one that's easy to see
    click(&mut h, center);
    click(&mut h, center);
    h.run_steps(3);
    assert!(h.state().line_editing().is_some());
    let mids = middles(&h);
    assert_eq!(mids.len(), 6);
    let img = shot(&mut h, "line-edited");
    for (i, m) in &mids {
        let p = at(&h, *m);
        let (a, b) = (before.get_pixel(p.x as u32, p.y as u32), img.get_pixel(p.x as u32, p.y as u32));
        let change: i32 = (0..3).map(|c| (a[c] as i32 - b[c] as i32).abs()).sum();
        assert!(change > 60, "side {i}: {a:?} {b:?}");
    }

    // and dragging it makes a corner of it
    let from = at(&h, mids[1].1);
    drag(&mut h, from, from - vec2(40.0, 0.0));
    assert_eq!(els(&h)[0].points.len(), 8);
}

#[test]
fn a_slide_alone_does_not_change_by_itself() {
    let mut h = with_slides();
    let (auto, all) = ("Change slides by themselves", h.state().ed.scene.elements.clone());
    let mut only = all.clone();
    only.retain(|e| e.id == "f1" || e.id == "r1");
    h.state_mut().ed.scene.elements = only.clone();
    press(&mut h, Key::F5);
    let wake = |h: &mut H| {
        for x in [590.0, 600.0] {
            h.event(Event::PointerMoved(pos2(x, 300.0)));
            h.step();
        }
    };
    wake(&mut h);
    shot(&mut h, "slides-bar-one");
    for name in [auto, "5 s"] {
        assert!(h.get_by_label(name).accesskit_node().is_disabled(), "{name}");
        let at = h.get_by_label(name).rect().center();
        click(&mut h, at);
        h.run_steps(3);
        assert!(h.query_by_label("Start over after the last slide").is_none());
    }
    // it can be left
    assert!(!h.get_by_label("End presentation (Esc)").accesskit_node().is_disabled());

    // with more of them both can be used
    h.state_mut().ed.scene.elements = all;
    wake(&mut h);
    for name in [auto, "5 s"] {
        assert!(!h.get_by_label(name).accesskit_node().is_disabled(), "{name}");
    }
    // and it's over when the others are gone meanwhile
    h.get_by_label(auto).click();
    h.run_steps(2);
    h.state_mut().ed.scene.elements = only;
    h.run_steps(2);
    let node = h.get_by_label(auto);
    assert!(node.accesskit_node().is_disabled() && node.accesskit_node().is_selected() != Some(true));
}

#[test]
fn trails_are_as_long_with_a_mouse_that_reports_often() {
    // half a second along a curve, with one report or 16 in each picture
    let mut widths = vec![];
    for reports in [1, 16] {
        for (key, name) in [(Key::K, "laser"), (Key::E, "eraser")] {
            let mut h = start();
            press(&mut h, key);
            let at = |k: f32| pos2(300.0 + 500.0 * k, 350.0 + 80.0 * (k * 9.0).sin());
            h.event(Event::PointerMoved(at(0.0)));
            h.step();
            button(&mut h, at(0.0), PointerButton::Primary, true, Modifiers::NONE);
            for i in 0..30 {
                // all at once: `event` would draw a picture for each
                for r in 1..=reports {
                    let to = at((i as f32 + r as f32 / reports as f32) / 30.0);
                    h.input_mut().events.push(Event::PointerMoved(to));
                }
                h.step();
            }
            let img = shot(&mut h, &format!("trail-{name}-{reports}"));
            let marked = |x: u32| (255..445).any(|y| {
                let p = img.get_pixel(x, y).0;
                if name == "laser" { p[0] > 200 && p[1] < 120 } else { p[0] < 225 }
            });
            widths.push(800 - (300..800).find(|x| marked(*x)).expect("a trail"));
            // once the mouse rests it's gone, though it's still held
            h.run_steps(70);
            let img = shot(&mut h, "trail-gone");
            let left = (300..780).flat_map(|x| (255..445).map(move |y| (x, y))).filter(|(x, y)| img.get_pixel(*x, *y).0[1] < 225).count();
            assert_eq!(left, 0, "{name}");
        }
    }
    let [l1, e1, l16, e16] = widths[..] else { unreachable!() };
    assert!(l1 > 350 && l1.abs_diff(l16) < 50, "{l1} {l16}");
    assert!((60..200).contains(&e1) && e1.abs_diff(e16) < 40, "{e1} {e16}");
}

/// Holds down, or lets go of, keys such as Ctrl.
fn hold(h: &mut H, m: Modifiers) {
    h.event(Event::ModifiersChanged(m));
    h.step();
}

/// A key while others are held.
fn held(h: &mut H, key: Key, m: Modifiers) {
    for pressed in [true, false] {
        h.event(Event::ModifiersChanged(m));
        h.event(Event::Key { key, pressed, modifiers: m, repeat: false, physical_key: None });
        h.step();
    }
}

fn twice(h: &mut H, p: Pos2) {
    click(h, p);
    click(h, p);
    pause(h);
}

fn one(h: &H) -> std::sync::Arc<Element> {
    h.state().single().expect("one is selected")
}

#[test]
fn flowcharts_grow_with_the_arrow_keys() {
    let mut h = start();
    draw_box(&mut h, pos2(400.0, 300.0), "Start");
    let first = one(&h);
    h.get_by_label_contains("to create a flowchart");
    held(&mut h, Key::ArrowRight, CTRL);
    assert_eq!(els(&h).len(), 4, "a shape and an arrow");
    shot(&mut h, "flow-one");
    held(&mut h, Key::ArrowRight, CTRL);
    assert_eq!(els(&h).len(), 6, "two of them now");
    shot(&mut h, "flow-two");
    // nothing stays after Esc
    held(&mut h, Key::Escape, CTRL);
    hold(&mut h, Modifiers::NONE);
    assert_eq!(els(&h).len(), 2);
    assert_eq!(one(&h).id, first.id);

    held(&mut h, Key::ArrowRight, CTRL);
    held(&mut h, Key::ArrowRight, CTRL);
    hold(&mut h, Modifiers::NONE);
    let all = els(&h);
    let boxes: Vec<_> = all.iter().filter(|e| e.kind == Kind::Rectangle).cloned().collect();
    let arrows: Vec<_> = all.iter().filter(|e| e.kind == Kind::Arrow).cloned().collect();
    assert_eq!((boxes.len(), arrows.len()), (3, 2));
    for a in &arrows {
        assert_eq!(a.start_binding.as_ref().unwrap().element_id, first.id);
        assert!(boxes.iter().any(|b| b.id == a.end_binding.as_ref().unwrap().element_id));
        assert!(a.points.last().unwrap()[0] > 20.0, "it points to the right");
    }
    assert!(boxes.iter().filter(|b| b.id != first.id).all(|b| b.x > first.x + first.width && b.width == first.width));
    assert!(boxes[1].y != boxes[2].y);
    shot(&mut h, "flow-kept");
    // on to the next shape, and back
    let there = one(&h);
    assert_ne!(there.id, first.id);
    held(&mut h, Key::ArrowLeft, Modifiers::ALT);
    assert_eq!(one(&h).id, first.id);
    held(&mut h, Key::ArrowRight, Modifiers::ALT);
    assert_ne!(one(&h).id, first.id);
    hold(&mut h, Modifiers::NONE);
    assert_eq!(els(&h).len(), 6 );
    // it was one step
    key(&mut h, Key::Z, CTRL);
    assert_eq!(els(&h).len(), 2);
}

#[test]
fn a_box_with_ctrl_selects_single_shapes() {
    let mut h = start();
    draw_box(&mut h, pos2(400.0, 300.0), "");
    draw_box(&mut h, pos2(700.0, 300.0), "");
    key(&mut h, Key::A, CTRL);
    key(&mut h, Key::G, CTRL);
    press(&mut h, Key::Escape);
    let before: Vec<_> = els(&h).iter().map(|e| (e.x, e.y)).collect();
    // from the edge of the first one, around all of it: without Ctrl it'd be moved
    let (a, b) = (els(&h)[0].id.clone(), els(&h)[1].id.clone());
    drag_with(&mut h, &[pos2(700.0, 330.0), pos2(380.0, 280.0), pos2(600.0, 410.0)], CTRL);
    hold(&mut h, Modifiers::NONE);
    assert_eq!(els(&h).iter().map(|e| (e.x, e.y)).collect::<Vec<_>>(), before, "nothing moved");
    drag_with(&mut h, &[pos2(380.0, 280.0), pos2(600.0, 410.0)], CTRL);
    hold(&mut h, Modifiers::NONE);
    assert_eq!(h.state().ed.selected.iter().collect::<Vec<_>>(), [&a]);
    pause(&mut h);
    press(&mut h, Key::Escape);
    press(&mut h, Key::Escape);
    drag_with(&mut h, &[pos2(380.0, 280.0), pos2(900.0, 410.0)], Modifiers::NONE);
    assert_eq!(h.state().ed.selected.len(), 2, "the group");
    pause(&mut h);
    // one of a group with a click
    press(&mut h, Key::Escape);
    let p = pos2(700.0, 340.0);
    h.event(Event::PointerMoved(p));
    button(&mut h, p, PointerButton::Primary, true, CTRL);
    button(&mut h, p, PointerButton::Primary, false, CTRL);
    assert_eq!(h.state().ed.selected.iter().collect::<Vec<_>>(), [&b]);
    // the hint, while there's nothing in the box yet
    hold(&mut h, Modifiers::NONE);
    press(&mut h, Key::Escape);
    press(&mut h, Key::Escape);
    let from = pos2(500.0, 550.0);
    h.event(Event::PointerMoved(from));
    button(&mut h, from, PointerButton::Primary, true, Modifiers::NONE);
    h.event(Event::PointerMoved(from + vec2(50.0, 50.0)));
    h.run_steps(2);
    h.get_by_label_contains("to deep select, and to prevent dragging");
}

#[test]
fn tab_changes_the_type_of_a_shape() {
    let mut h = start();
    draw_box(&mut h, pos2(400.0, 300.0), "A label that is long");
    let first = one(&h);
    let label = |h: &H| els(h).iter().find(|e| e.is_text()).unwrap().clone();
    let size = label(&h).size();
    press(&mut h, Key::Tab);
    assert_eq!(one(&h).kind, Kind::Rectangle, "at first the types are only shown");
    shot(&mut h, "switch-bar");
    press(&mut h, Key::Tab);
    assert_eq!(one(&h).kind, Kind::Diamond);
    assert_eq!((one(&h).x, one(&h).width, one(&h).height), (first.x, first.width, first.height));
    assert!(label(&h).size() < size, "the text fits");
    shot(&mut h, "switch-diamond");
    press(&mut h, Key::Tab);
    assert_eq!(one(&h).kind, Kind::Ellipse);
    press(&mut h, Key::Tab);
    assert_eq!((one(&h).kind.clone(), label(&h).size()), (Kind::Rectangle, size), "as it was");
    key(&mut h, Key::Tab, Modifiers::SHIFT);
    assert_eq!(one(&h).kind, Kind::Ellipse);
    press(&mut h, Key::Escape);
    assert!(h.state().switcher.is_none() && h.state().ed.selected.len() == 1, "only the bar is gone");
    press(&mut h, Key::Escape);

    // lines and arrows
    press(&mut h, Key::L);
    drag(&mut h, pos2(800.0, 300.0), pos2(1000.0, 420.0));
    pause(&mut h);
    let line = one(&h);
    press(&mut h, Key::Tab);
    for (kind, t) in [(Kind::Arrow, ArrowType::Sharp), (Kind::Arrow, ArrowType::Round), (Kind::Arrow, ArrowType::Elbow)] {
        press(&mut h, Key::Tab);
        assert_eq!((one(&h).kind.clone(), excalidraw_rs::editor::arrow_type(&one(&h))), (kind, t));
        assert!(one(&h).end_arrowhead.is_some());
    }
    shot(&mut h, "switch-elbow");
    press(&mut h, Key::Tab);
    assert_eq!((one(&h).kind.clone(), one(&h).points.clone(), one(&h).end_arrowhead.clone()), (Kind::Line, line.points.clone(), None));
    // with the mouse
    h.get_by_label("Curved arrow").click();
    h.run_steps(2);
    assert_eq!(excalidraw_rs::editor::arrow_type(&one(&h)), ArrowType::Round);
    key(&mut h, Key::Z, CTRL);
    assert_eq!(one(&h).kind, Kind::Line);
}

#[test]
fn an_ellipse_becomes_a_pie_slice() {
    let mut h = start();
    press(&mut h, Key::O);
    drag(&mut h, pos2(500.0, 250.0), pos2(700.0, 450.0));
    pause(&mut h);
    right_click(&mut h, pos2(500.0, 350.0));
    h.get_by_label("Convert to pie slice").click();
    h.run_steps(3);
    let arc = one(&h).arc.expect("a slice");
    assert!((arc.sweep / std::f64::consts::TAU - 0.35).abs() < 1e-9 && (arc.start.to_degrees() - 270.0).abs() < 1e-6);
    shot(&mut h, "pie");
    // the side it ends at, from there to nine o'clock
    let c = pos2(600.0, 350.0);
    let at = |deg: f32| c + egui::Vec2::angled(deg.to_radians()) * 70.0;
    drag(&mut h, at(36.0), at(36.0));
    pause(&mut h);
    button(&mut h, at(36.0), PointerButton::Primary, true, Modifiers::NONE);
    for d in [60.0, 100.0, 140.0, 180.0] {
        h.event(Event::PointerMoved(at(d)));
        h.step();
    }
    shot(&mut h, "pie-dragged");
    button(&mut h, at(180.0), PointerButton::Primary, false, Modifiers::NONE);
    let arc = one(&h).arc.unwrap();
    assert!((arc.sweep.to_degrees() - 270.0).abs() < 3.0, "{arc:?}");
    // the one it starts at turns it, in steps with Shift
    pause(&mut h);
    drag_with(&mut h, &[at(-90.0), at(-70.0), at(-50.0)], Modifiers::SHIFT);
    hold(&mut h, Modifiers::NONE);
    let turned = one(&h).arc.unwrap();
    assert!((turned.sweep - arc.sweep).abs() < 1e-9 && (turned.start.to_degrees() - 306.0).abs() < 1e-6, "{turned:?}");
    assert_eq!((one(&h).x, one(&h).width), (one(&h).x, 200.0), "it isn't moved");
}

#[test]
fn lines_are_closed_and_arrows_get_heads() {
    let mut h = start();
    press(&mut h, Key::L);
    for p in [pos2(500.0, 300.0), pos2(700.0, 300.0), pos2(600.0, 450.0)] {
        click(&mut h, p);
        pause(&mut h);
    }
    press(&mut h, Key::Escape);
    let id = one(&h).id.clone();
    assert_eq!(one(&h).points.len(), 3);
    h.get_by_label("Convert to polygon").click();
    h.run_steps(2);
    let e = one(&h);
    assert_eq!((e.points.len(), e.points[0] == e.points[3], e.extra["polygon"].as_bool()), (4, true, Some(true)));
    shot(&mut h, "polygon");
    h.state_mut().ed.edit(&id, |e| e.background_color = "#ffc9c9".into());
    // apart again, by the menu; its ends can be moved one by one then
    right_click(&mut h, pos2(600.0, 300.0));
    let entry = h.get_all_by_label("Break polygon").last().unwrap();
    entry.click();
    h.run_steps(3);
    let e = one(&h);
    assert_eq!((&*e.background_color, e.extra["polygon"].as_bool()), ("transparent", Some(false)));
    pause(&mut h);
    drag(&mut h, pos2(500.0, 300.0), pos2(450.0, 250.0));
    let e = one(&h);
    assert_ne!(e.points[0], e.points[3]);

    press(&mut h, Key::Escape);
    press(&mut h, Key::A);
    drag(&mut h, pos2(800.0, 300.0), pos2(1000.0, 300.0));
    pause(&mut h);
    h.event(Event::PointerMoved(pos2(1000.0, 300.0)));
    h.run_steps(2);
    h.get_by_label_contains("Double-click to toggle the arrowhead");
    assert!(one(&h).end_arrowhead.is_some() && one(&h).start_arrowhead.is_none());
    twice(&mut h, pos2(1000.0, 300.0));
    assert!(one(&h).end_arrowhead.is_none());
    twice(&mut h, pos2(800.0, 300.0));
    assert!(one(&h).start_arrowhead.is_some() && one(&h).points.len() == 2);
    twice(&mut h, pos2(1000.0, 300.0));
    assert!(one(&h).end_arrowhead.is_some());
}

/// An image of four colours, 200×100, in the middle, selected.
fn draw_image(h: &mut H, name: &str) -> String {
    let dir = files_dir(name);
    let file = dir.join("four.png");
    let mut img = image::RgbaImage::new(400, 200);
    let colors = [[220, 40, 40], [40, 160, 60], [40, 80, 220], [240, 190, 0]];
    for (x, y, p) in img.enumerate_pixels_mut() {
        let c = colors[(x / 200 + y / 100 * 2) as usize];
        *p = image::Rgba([c[0], c[1], c[2], 255]);
    }
    img.save(&file).unwrap();
    let ctx = h.ctx.clone();
    h.state_mut().insert_image_file(&ctx, &file, [0.0, 0.0]);
    h.run_steps(3);
    let id = els(h).last().unwrap().id.clone();
    let at = h.state().canvas.to_scene(pos2(600.0, 300.0));
    h.state_mut().ed.edit(&id, |e| (e.x, e.y, e.width, e.height) = (at[0], at[1], 200.0, 100.0));
    h.state_mut().ed.selected = [id.clone()].into();
    h.run_steps(2);
    pause(h);
    id
}

#[test]
fn an_image_is_cropped_and_nothing_is_lost() {
    let mut h = start();
    let id = draw_image(&mut h, "crop");
    let start = one(&h);
    h.get_by_label_contains("to crop the image");
    twice(&mut h, pos2(650.0, 330.0));
    assert_eq!(h.state().canvas.cropping.as_deref(), Some(&*id));
    h.get_by_label_contains("to finish cropping");
    // the right side to the middle, then the picture below it to the left
    drag(&mut h, pos2(800.0, 350.0), pos2(700.0, 350.0));
    let e = one(&h);
    let c = e.crop.clone().unwrap();
    assert_eq!((e.x, e.width, c.x, c.width, c.natural_width), (start.x, 100.0, 0.0, 200.0, 400.0));
    pause(&mut h);
    shot(&mut h, "crop");
    drag(&mut h, pos2(650.0, 330.0), pos2(600.0, 330.0));
    let e = one(&h);
    assert_eq!((e.x, e.width, e.crop.clone().unwrap().x), (start.x, 100.0, 100.0));
    pause(&mut h);
    shot(&mut h, "crop-moved");
    // with Shift it keeps its shape
    drag_with(&mut h, &[pos2(700.0, 400.0), pos2(670.0, 390.0), pos2(650.0, 380.0)], Modifiers::SHIFT);
    hold(&mut h, Modifiers::NONE);
    let e = one(&h);
    assert!((e.width - e.height).abs() < 1e-9 && e.width < 100.0, "{} {}", e.width, e.height);
    h.run_steps(2);
    press(&mut h, Key::Enter);
    assert!(h.state().canvas.cropping.is_none() && h.state().ed.selected.len() == 1);
    shot(&mut h, "crop-done");
    // each drag is undone by itself
    for width in [100.0, 100.0, 200.0] {
        key(&mut h, Key::Z, CTRL);
        assert_eq!(one(&h).width, width);
    }
    assert!(one(&h).crop.is_none());
    for _ in 0..3 {
        key(&mut h, Key::Z, CTRL | Modifiers::SHIFT);
    }
    // Enter starts it too, and a double click on a corner brings back what was there
    pause(&mut h);
    press(&mut h, Key::Enter);
    assert!(h.state().canvas.cropping.is_some());
    let b = one(&h);
    let corner = h.state().canvas.to_screen([b.x + b.width, b.y + b.height]);
    twice(&mut h, corner);
    let e = one(&h);
    assert_eq!((e.x, e.y, e.width, e.height), (start.x, start.y, 150.0, 100.0));
    // a click outside ends it
    pause(&mut h);
    click(&mut h, pos2(1000.0, 600.0));
    assert!(h.state().canvas.cropping.is_none() && h.state().ed.selected.is_empty());
    // the button in Actions and the menu
    pause(&mut h);
    click(&mut h, pos2(620.0, 330.0));
    pause(&mut h);
    h.get_by_label_contains("Crop image").click();
    h.run_steps(2);
    assert!(h.state().canvas.cropping.is_some());
    press(&mut h, Key::Escape);
    assert!(h.state().canvas.cropping.is_none());
}

#[test]
fn texts_and_frames_are_found() {
    let mut h = start();
    draw_box(&mut h, pos2(500.0, 250.0), "red apple and pear");
    press(&mut h, Key::Escape);
    draw_box(&mut h, pos2(800.0, 250.0), "green Apple");
    press(&mut h, Key::Escape);
    press(&mut h, Key::F);
    drag(&mut h, pos2(450.0, 400.0), pos2(700.0, 600.0));
    let frame = one(&h).id.clone();
    h.state_mut().ed.edit(&frame, |e| e.name = Some("My apple pie".into()));
    let far = els(&h).iter().find(|e| e.is_text()).unwrap().id.clone();
    pause(&mut h);
    key(&mut h, Key::F, CTRL);
    h.run_steps(2);
    write(&mut h, "apple");
    h.run_steps(3);
    h.get_by_label("1 / 3 results");
    h.get_by_label_contains("to dismiss search");
    for label in ["Frames", "Texts", "My apple pie", "red apple and pear", "green Apple"] {
        assert!(h.query_all_by_label(label).count() > 0, "{label}");
    }
    let img = shot(&mut h, "find");
    let orange = img.pixels().filter(|p| p[0] == 255 && (150..220).contains(&p[1]) && (100..170).contains(&p[2])).count();
    assert!(orange > 100, "the one that's shown is marked: {orange}");
    press(&mut h, Key::Enter);
    h.get_by_label("2 / 3 results");
    press(&mut h, Key::ArrowDown);
    h.get_by_label("3 / 3 results");
    press(&mut h, Key::ArrowUp);
    h.get_by_label("2 / 3 results");
    // far away it's shown, and what's found follows the drawing
    let label = els(&h).iter().find(|e| e.is_text() && e.id != far).unwrap().container_id.clone().unwrap();
    let ids = [label.clone(), els(&h).iter().find(|e| e.container_id.as_ref() == Some(&label)).unwrap().id.clone()];
    for id in &ids {
        h.state_mut().ed.edit(id, |e| e.x += 5000.0);
    }
    h.run_steps(2);
    press(&mut h, Key::Enter);
    h.run_steps(30);
    let e = els(&h).iter().find(|e| e.id == label).unwrap().clone();
    let at = h.state().canvas.to_screen([e.x + 80.0, e.y + 40.0]);
    assert!((300.0..1200.0).contains(&at.x) && (100.0..700.0).contains(&at.y), "{at:?}");
    shot(&mut h, "find-far");
    write(&mut h, " zzz");
    h.run_steps(2);
    h.get_by_label("No matches found...");
    press(&mut h, Key::Escape);
    h.run_steps(2);
    assert!(!h.state().find.open);
    // it writes there again, with what's there selected
    key(&mut h, Key::F, CTRL);
    h.run_steps(2);
    write(&mut h, "pear");
    h.run_steps(2);
    // (it's out of sight)
    h.get_by_label("1 result");
    press(&mut h, Key::Enter);
    h.get_by_label("1 / 1 result");
}

#[test]
fn colours_are_picked_from_the_canvas() {
    let mut h = start();
    draw_image(&mut h, "pick");
    press(&mut h, Key::Escape);
    draw_box(&mut h, pos2(500.0, 500.0), "");
    press(&mut h, Key::Escape);
    click(&mut h, pos2(500.0, 540.0));
    assert_eq!(els(&h).len(), 2);
    let id = one(&h).id.clone();
    pause(&mut h);
    press(&mut h, Key::I);
    h.event(Event::PointerMoved(pos2(620.0, 320.0)));
    h.run_steps(2);
    shot(&mut h, "pick");
    click(&mut h, pos2(620.0, 320.0));
    assert_eq!((&*one(&h).background_color, &one(&h).id), ("#dc2828", &id));
    assert!(h.state().picking.is_none(), "once is enough");
    // Alt gives it to the other one, and there can be more
    press(&mut h, Key::I);
    drag_with(&mut h, &[pos2(720.0, 320.0)], Modifiers::ALT);
    hold(&mut h, Modifiers::NONE);
    assert_eq!((&*one(&h).background_color, &*one(&h).stroke_color), ("#dc2828", "#28a03c"));
    assert!(h.state().picking.is_some());
    press(&mut h, Key::Escape);
    assert!(h.state().picking.is_none() && h.state().ed.selected.len() == 1);
    // each is one step
    pause(&mut h);
    key(&mut h, Key::Z, CTRL);
    assert_eq!((&*one(&h).background_color, &*one(&h).stroke_color), ("#dc2828", "#1e1e1e"));
    key(&mut h, Key::S, Modifiers::SHIFT);
    click(&mut h, pos2(620.0, 370.0));
    assert_eq!(one(&h).stroke_color, "#2850dc");
    // the dropper beside the colours
    pause(&mut h);
    h.get_by_label("background palette").click();
    h.run_steps(2);
    shot(&mut h, "pick-palette");
    h.get_by_label("Pick color from canvas").click();
    h.run_steps(2);
    assert!(h.state().picking.is_some());
    // in dark mode what's set looks like what was picked
    h.state_mut().prefs.dark = true;
    h.run_steps(2);
    click(&mut h, pos2(720.0, 370.0));
    let c = excalidraw_rs::color::resolve(&one(&h).background_color, true);
    // (not as strong a yellow: there's none in dark mode)
    assert!(c.0 > 200 && c.1.abs_diff(190) < 40 && c.2 < 130, "{c:?}");
    // the colour of a shape is the one that's set, not the darkened one
    pause(&mut h);
    let red = "#e03131".to_string();
    h.state_mut().ed.edit(&id, |e| (e.background_color, e.fill_style) = (red.clone(), "solid".into()));
    draw_box(&mut h, pos2(900.0, 500.0), "");
    press(&mut h, Key::Escape);
    click(&mut h, pos2(900.0, 540.0));
    pause(&mut h);
    press(&mut h, Key::I);
    click(&mut h, pos2(560.0, 540.0));
    assert_eq!(one(&h).background_color, red);
}

/// With nothing selected it's only for what's drawn next.
#[test]
fn picking_leaves_what_isnt_selected() {
    let mut h = start();
    draw_image(&mut h, "pick-none");
    press(&mut h, Key::Escape);
    draw_box(&mut h, pos2(500.0, 500.0), "");
    press(&mut h, Key::Escape);
    click(&mut h, pos2(500.0, 540.0));
    let id = one(&h).id.clone();
    click(&mut h, pos2(1000.0, 650.0));
    assert!(h.state().ed.selected.is_empty());
    let before = els(&h);
    for (k, m) in [(Key::I, Modifiers::NONE), (Key::S, Modifiers::SHIFT)] {
        pause(&mut h);
        key(&mut h, k, m);
        drag(&mut h, pos2(620.0, 320.0), pos2(625.0, 325.0));
        assert!(h.state().picking.is_none());
        assert!(h.state().ed.selected.is_empty(), "nothing is selected by it");
        assert_eq!(els(&h), before);
    }
    let style = &h.state().ed.style;
    assert_eq!((&*style.background, &*style.stroke), ("#dc2828", "#dc2828"));
    // stopping halfway doesn't either
    press(&mut h, Key::I);
    button(&mut h, pos2(620.0, 370.0), PointerButton::Primary, true, Modifiers::NONE);
    press(&mut h, Key::Escape);
    button(&mut h, pos2(620.0, 370.0), PointerButton::Primary, false, Modifiers::NONE);
    assert!(h.state().ed.selected.is_empty() && els(&h) == before);
    // nor does stopping while something is drawn
    pause(&mut h);
    press(&mut h, Key::R);
    let esc = |h: &mut H, from: Pos2, to: Pos2| {
        button(h, from, PointerButton::Primary, true, Modifiers::NONE);
        for p in [from.lerp(to, 0.5), to] {
            h.event(Event::PointerMoved(p));
            h.step();
        }
        let changed = els(h) != before;
        press(h, Key::Escape);
        button(h, to, PointerButton::Primary, false, Modifiers::NONE);
        changed
    };
    assert!(esc(&mut h, pos2(900.0, 300.0), pos2(1000.0, 400.0)));
    assert!(h.state().ed.selected.is_empty() && els(&h) == before);
    // what was selected still is, after it was dragged
    press(&mut h, Key::V);
    h.state_mut().ed.selected = [id.clone()].into();
    h.run_steps(2);
    pause(&mut h);
    assert!(esc(&mut h, pos2(500.0, 540.0), pos2(560.0, 600.0)));
    assert!(h.state().ed.selected == [id].into() && els(&h) == before);
}

/// What has an exact size: in the window at the left if that's open, or else below the properties.
fn field<'a>(h: &'a H, role: egui::accesskit::Role, name: &'a str) -> egui_kittest::Node<'a> {
    let all = h.get_all_by_role_and_label(role, name);
    all.min_by(|a, b| a.rect().left().total_cmp(&b.rect().left())).unwrap()
}

/// Types one of them.
fn set_number(h: &mut H, name: &str, value: &str) {
    pause(h);
    field(h, egui::accesskit::Role::TextInput, name).click();
    h.run_steps(2);
    write(h, value);
    press(h, Key::Enter);
    h.run_steps(2);
}

#[test]
fn sizes_and_places_are_exact() {
    exact_sizes(true);
}

#[test]
fn exact_sizes_are_below_the_other_properties() {
    exact_sizes(false);
}

fn exact_sizes(window: bool) {
    let mut h = start();
    // all the properties are to be seen
    h.set_size(vec2(1440.0, 1200.0));
    let shot = |h: &mut H, name: &str| shot(h, &if window { name.to_string() } else { format!("{name}-below") });
    draw_box(&mut h, pos2(400.0, 300.0), "label");
    press(&mut h, Key::Escape);
    draw_box(&mut h, pos2(700.0, 300.0), "");
    press(&mut h, Key::Escape);
    if window {
        key(&mut h, Key::Slash, Modifiers::ALT);
    }
    assert!(h.state().numbers.open == window && h.query_by_label("Shape properties").is_none());
    shot(&mut h, "numbers-none");
    click(&mut h, pos2(700.0, 340.0));
    let id = one(&h).id.clone();
    shot(&mut h, "numbers");
    for (name, value) in [("X", "50"), ("Y", "-20.5"), ("Width", "200"), ("Height", "90")] {
        set_number(&mut h, name, value);
    }
    let e = one(&h);
    assert_eq!((e.x, e.y, e.width, e.height), (50.0, -20.5, 200.0, 90.0));
    // turned, the corner is where it says
    set_number(&mut h, "Angle", "90");
    let e = one(&h);
    assert!((e.angle - std::f64::consts::FRAC_PI_2).abs() < 1e-9 && e.width == 200.0);
    set_number(&mut h, "Width", "300");
    assert!((one(&h).width - 300.0).abs() < 1e-6);
    // what's no number changes nothing, and each is one step
    let before = one(&h);
    set_number(&mut h, "Width", "wide");
    assert_eq!(one(&h).width, before.width);
    key(&mut h, Key::Z, CTRL);
    assert!((one(&h).width - 200.0).abs() < 1e-6);
    set_number(&mut h, "Angle", "0");

    // dragging the letter: a pixel is one, in steps with Shift
    let x = one(&h).x;
    let at = field(&h, egui::accesskit::Role::TextInput, "X").rect().left_center() - vec2(14.0, 0.0);
    pause(&mut h);
    drag(&mut h, at, at + vec2(37.0, 0.0));
    assert!((one(&h).x - x - 37.0).abs() < 4.0, "{} {x}", one(&h).x);
    assert_eq!(one(&h).x, one(&h).x.round());
    key(&mut h, Key::Z, CTRL);
    assert_eq!(one(&h).x, x);

    // several at once
    key(&mut h, Key::A, CTRL);
    shot(&mut h, "numbers-many");
    assert!(h.query_all_by_label("Mixed").next().is_some() || field(&h, egui::accesskit::Role::TextInput, "Width").value().as_deref() == Some("Mixed"));
    set_number(&mut h, "Height", "120");
    let tall: Vec<f64> = els(&h).iter().filter(|e| !e.is_text()).map(|e| e.height).collect();
    assert_eq!(tall, [120.0, 120.0]);
    set_number(&mut h, "Font size", "32");
    assert_eq!(els(&h).iter().find(|e| e.is_text()).unwrap().font_size, Some(32.0));
    // a frame, an ellipse, a crop
    press(&mut h, Key::Escape);
    h.state_mut().ed.selected = [id.clone()].into();
    h.state_mut().ed.edit(&id, |e| e.kind = Kind::Ellipse);
    h.run_steps(2);
    // in percent, from the top
    set_number(&mut h, "Sweep", "342");
    assert!(one(&h).arc.is_none(), "more than all of it is all of it");
    set_number(&mut h, "Sweep", "25");
    assert!(h.query_all_by_role_and_label(egui::accesskit::Role::TextInput, "Start").next().is_some());
    assert!((one(&h).arc.unwrap().sweep.to_degrees() - 90.0).abs() < 1e-6);
    assert!((one(&h).arc.unwrap().start.to_degrees() - 270.0).abs() < 1e-6);
    h.state_mut().ed.edit(&id, |e| (e.x, e.y) = (600.0, 300.0));
    h.run_steps(2);
    shot(&mut h, "numbers-slice");
    set_number(&mut h, "Start", "50");
    assert!((one(&h).arc.unwrap().start.to_degrees() - 90.0).abs() < 1e-6);
    set_number(&mut h, "Start", "0");
    set_number(&mut h, "Sweep", "100");
    assert!(one(&h).arc.is_none());
    set_number(&mut h, "Sweep", "25%");
    // a click on either icon changes the unit of both, and nothing else
    let value = |h: &H, name: &str| field(h, egui::accesskit::Role::TextInput, name).value();
    let slice = one(&h).arc;
    pause(&mut h);
    field(&h, egui::accesskit::Role::Button, "Sweep (click for degrees)").hover();
    h.run_steps(60);
    shot(&mut h, "numbers-hover");
    field(&h, egui::accesskit::Role::Button, "Sweep (click for degrees)").click();
    h.run_steps(3);
    assert_eq!(value(&h, "Sweep").as_deref(), Some("90"));
    assert_eq!(one(&h).arc, slice);
    set_number(&mut h, "Start", "90");
    assert!(one(&h).arc.unwrap().start.to_degrees() < 1e-6);
    shot(&mut h, "numbers-degrees");
    pause(&mut h);
    field(&h, egui::accesskit::Role::Button, "Start (click for percent)").click();
    h.run_steps(3);
    assert_eq!(value(&h, "Start").as_deref(), Some("25"));
    // dragging it still changes the value, and not the unit
    let grip = field(&h, egui::accesskit::Role::Button, "Sweep (click for degrees)").rect().center();
    pause(&mut h);
    drag(&mut h, grip, grip + vec2(30.0, 0.0));
    assert!(one(&h).arc.unwrap().sweep.to_degrees() > 120.0 && !h.state().numbers.degrees);
    shot(&mut h, "numbers-slice");
    if window {
        key(&mut h, Key::Slash, Modifiers::ALT);
    }
    // with a tool there's nothing with a size yet
    press(&mut h, Key::R);
    assert!(!h.state().numbers.open && h.query_by_label("Opacity").is_some() && h.query_by_label("Shape properties").is_none());
}

#[test]
fn a_crop_has_exact_numbers() {
    let mut h = start();
    draw_image(&mut h, "crop-numbers");
    key(&mut h, Key::Slash, Modifiers::ALT);
    press(&mut h, Key::Enter);
    assert!(h.state().cropping().is_some());
    set_number(&mut h, "Width", "120");
    shot(&mut h, "numbers-crop");
    assert!((one(&h).width - 120.0).abs() < 1e-6 && one(&h).crop.is_some());
    set_number(&mut h, "X", "30");
    let cut = excalidraw_rs::crop::cut_off(&one(&h));
    assert!((cut[0] - 30.0).abs() < 1e-6, "{cut:?}");
    assert!(h.state().cropping().is_some(), "it goes on");
}

#[test]
fn everything_is_in_the_command_palette() {
    let dir = test_dir("palette");
    let mut h = start_with(Some(dir.clone()), None);
    draw_box(&mut h, pos2(400.0, 300.0), "");
    key(&mut h, Key::Slash, CTRL);
    shot(&mut h, "palette");
    // it starts at the top again after it was left at the end
    let first = |h: &H| h.get_all_by_label("Rectangle").map(|r| r.rect().top()).fold(f32::MAX, f32::min);
    let top = first(&h);
    press(&mut h, Key::ArrowUp);
    pause(&mut h);
    assert!(h.query_all_by_label("Rectangle").all(|r| r.rect().top() != top));
    press(&mut h, Key::Escape);
    h.run_steps(2);
    assert!(h.state().dialog.is_none());
    key(&mut h, Key::Slash, CTRL);
    h.run_steps(3);
    assert_eq!(first(&h), top);
    write(&mut h, "dupl");
    h.run_steps(2);
    shot(&mut h, "palette-found");
    press(&mut h, Key::Enter);
    h.run_steps(2);
    assert!(h.state().dialog.is_none());
    assert_eq!(els(&h).len(), 2);
    // a tool, with the arrow keys; the last ones come first
    key(&mut h, Key::Slash, CTRL);
    h.run_steps(2);
    assert!(h.query_by_label("Recently used").is_some());
    write(&mut h, "ellipse");
    press(&mut h, Key::Enter);
    h.run_steps(2);
    assert_eq!(h.state().tool, Tool::Ellipse);
    key(&mut h, Key::A, CTRL);
    key(&mut h, Key::Slash, CTRL);
    assert_eq!(h.state().recent_commands.len(), 2);
    h.run_steps(2);
    press(&mut h, Key::ArrowDown);
    press(&mut h, Key::Enter);
    h.run_steps(2);
    assert_eq!(h.state().recent_commands[0], excalidraw_rs::keys::Action::Duplicate.name());
    // settings and pages
    for (typed, check) in [
        ("toolbar right", (|h: &H| h.state().prefs.toolbar == excalidraw_rs::app::Toolbar::Right) as fn(&H) -> bool),
        ("hints", |h| h.state().prefs.hide_hints),
        ("updates", |h| matches!(h.state().dialog, Some(Dialog::Preferences(excalidraw_rs::app::Page::Updates)))),
    ] {
        key(&mut h, Key::Slash, CTRL);
        h.run_steps(2);
        write(&mut h, typed);
        press(&mut h, Key::Enter);
        h.run_steps(3);
        assert!(check(&h), "{typed}");
    }
    press(&mut h, Key::Escape);
    // nothing fits, and Esc
    key(&mut h, Key::Slash, CTRL);
    h.run_steps(2);
    write(&mut h, "qqqq");
    h.run_steps(2);
    assert!(h.query_by_label("No matching commands...").is_some());
    press(&mut h, Key::Enter);
    assert!(h.state().dialog.is_some());
    press(&mut h, Key::Escape);
    press(&mut h, Key::Escape);
    h.run_steps(2);
    assert!(h.state().dialog.is_none());
}

#[test]
fn a_table_becomes_a_chart() {
    let mut h = start();
    let cells = "Month\tTea\tCoffee\nJan\t10\t30\nFeb\t20\t25\nMarch\t35\t5";
    let paste = |h: &mut H| {
        h.event(Event::Paste(cells.into()));
        h.run_steps(3);
    };
    paste(&mut h);
    shot(&mut h, "chart-choose");
    for (i, name) in ["Bar chart", "Line chart", "Radar chart"].into_iter().enumerate() {
        if i > 0 {
            paste(&mut h);
        }
        h.get_by_label("Other colours").click();
        h.run_steps(2);
        h.get_by_label(name).click();
        h.run_steps(4);
        assert!(h.state().dialog.is_none() && els(&h).len() > 10, "{name}: {}", els(&h).len());
        assert_eq!(h.state().ed.selected.len(), els(&h).len());
        press(&mut h, Key::Escape);
        shot(&mut h, &format!("chart-{i}"));
        // one step
        key(&mut h, Key::Z, CTRL);
        assert!(els(&h).is_empty());
    }
    paste(&mut h);
    h.get_by_label("Plain text").click();
    h.run_steps(3);
    assert_eq!(els(&h).len(), 1);
    assert_eq!(one(&h).kind, Kind::Text);
    // closed, nothing is pasted
    paste(&mut h);
    press(&mut h, Key::Escape);
    h.run_steps(2);
    assert!(h.state().dialog.is_none() && els(&h).len() == 1);
}

#[test]
fn text_is_pasted_as_it_is() {
    let mut h = start();
    let cells = "a\t1\nb\t2";
    hold(&mut h, CTRL | Modifiers::SHIFT);
    h.event(Event::Paste(cells.into()));
    h.run_steps(3);
    hold(&mut h, Modifiers::NONE);
    assert!(h.state().dialog.is_none());
    assert_eq!((els(&h).len(), one(&h).kind.clone()), (1, Kind::Text));
    // a drawing too
    let drawing = r#"{"type":"excalidraw/clipboard","elements":[{"type":"rectangle","id":"r","x":0,"y":0,"width":50,"height":50}]}"#;
    hold(&mut h, CTRL | Modifiers::SHIFT);
    h.event(Event::Paste(drawing.into()));
    h.run_steps(3);
    hold(&mut h, Modifiers::NONE);
    assert!(els(&h).len() == 2 && els(&h).iter().all(|e| e.is_text()));
    press(&mut h, Key::Escape);
    right_click(&mut h, pos2(1000.0, 650.0));
    shot(&mut h, "paste-plain");
    assert!(h.query_by_label_contains("Paste as plaintext").is_some());
}

#[test]
fn page_keys_move_by_a_screen() {
    let mut h = start();
    draw_box(&mut h, pos2(400.0, 300.0), "");
    let size = h.state().canvas.rect.size();
    let corner = |h: &H| h.state().canvas.to_scene(h.state().canvas.rect.min);
    let from = corner(&h);
    let moved = |h: &H| {
        let s = corner(h);
        [(s[0] - from[0]).round(), (s[1] - from[1]).round()]
    };
    press(&mut h, Key::PageUp);
    let up = moved(&h);
    assert_eq!((up[0], up[1].abs()), (0.0, size.y as f64));
    // what's above comes down
    let seen = h.state().canvas.to_scene(h.state().canvas.rect.center())[1];
    assert!(seen < 0.0 || els(&h)[0].y > seen);
    press(&mut h, Key::PageDown);
    assert_eq!(moved(&h), [0.0, 0.0]);
    key(&mut h, Key::PageDown, Modifiers::SHIFT);
    let right = moved(&h);
    assert_eq!((right[0].abs(), right[1]), (size.x as f64, 0.0));
    assert!(h.state().canvas.to_scene(h.state().canvas.rect.center())[0] > els(&h)[0].x);
    key(&mut h, Key::PageUp, Modifiers::SHIFT);
    assert_eq!(moved(&h), [0.0, 0.0]);
}

#[test]
fn texts_and_shapes_have_more_shortcuts() {
    let mut h = start();
    let ctrl_shift = CTRL | Modifiers::SHIFT;
    draw_box(&mut h, pos2(400.0, 200.0), "one");
    press(&mut h, Key::Escape);
    click(&mut h, pos2(400.0, 240.0));
    let size = |h: &H| els(h).iter().find(|e| e.is_text()).unwrap().font_size.unwrap();
    assert_eq!(size(&h), 20.0);
    key(&mut h, Key::Period, ctrl_shift);
    assert_eq!(size(&h), 22.0);
    key(&mut h, Key::Comma, ctrl_shift);
    assert_eq!(size(&h), 20.0);
    // colours and fonts open and close
    let popup = |h: &H, name: &str| h.query_all_by_label(name).count();
    let closed = popup(&h, "#ffc9c9");
    press(&mut h, Key::S);
    h.run_steps(3);
    shot(&mut h, "stroke-colours");
    assert!(popup(&h, "#ffc9c9") > closed);
    press(&mut h, Key::S);
    h.run_steps(3);
    assert_eq!(popup(&h, "#ffc9c9"), closed);
    press(&mut h, Key::G);
    h.run_steps(3);
    assert!(popup(&h, "#ffc9c9") > closed);
    press(&mut h, Key::Escape);
    h.run_steps(3);
    assert_eq!(popup(&h, "#ffc9c9"), closed);
    assert_eq!(h.state().ed.selected.len(), 1, "Esc only closed the colours");
    let fonts = popup(&h, "Lilita One");
    key(&mut h, Key::F, Modifiers::SHIFT);
    h.run_steps(3);
    shot(&mut h, "fonts");
    assert!(popup(&h, "Lilita One") > fonts);
    press(&mut h, Key::Escape);
    h.run_steps(3);

    // spread evenly
    press(&mut h, Key::Escape);
    draw_box(&mut h, pos2(600.0, 330.0), "");
    press(&mut h, Key::Escape);
    draw_box(&mut h, pos2(1100.0, 520.0), "");
    key(&mut h, Key::A, CTRL);
    key(&mut h, Key::H, Modifiers::ALT);
    let shapes = |h: &H| els(h).into_iter().filter(|e| !e.is_text()).collect::<Vec<_>>();
    let s = shapes(&h);
    assert!(((s[1].x - s[0].x) - (s[2].x - s[1].x)).abs() < 1e-6);
    key(&mut h, Key::V, Modifiers::ALT);
    let s = shapes(&h);
    assert!(((s[1].y - s[0].y) - (s[2].y - s[1].y)).abs() < 1e-6);
}

#[test]
fn w_wraps_and_unwraps() {
    let mut h = start();
    h.event(Event::Paste("some text".into()));
    h.run_steps(3);
    let text = one(&h);
    press(&mut h, Key::W);
    assert_eq!(els(&h).len(), 2);
    let shape = els(&h).into_iter().find(|e| !e.is_text()).unwrap();
    assert_eq!(els(&h).iter().find(|e| e.is_text()).unwrap().container_id.as_deref(), Some(&*shape.id));
    // the shape was only there for the text
    press(&mut h, Key::W);
    assert_eq!((els(&h).len(), one(&h).id.clone(), one(&h).container_id.clone()), (1, text.id.clone(), None));
    press(&mut h, Key::W);
    assert_eq!(els(&h).iter().filter(|e| e.id == shape.id).count(), 1, "the same one again");
    press(&mut h, Key::W);
    press(&mut h, Key::Escape);

    // a label comes out, its shape stays; and in again
    draw_box(&mut h, pos2(400.0, 500.0), "inside");
    press(&mut h, Key::Escape);
    click(&mut h, pos2(400.0, 540.0));
    press(&mut h, Key::W);
    assert!(els(&h).iter().all(|e| e.container_id.is_none()) && els(&h).len() == 3);
    press(&mut h, Key::W);
    assert_eq!(els(&h).iter().filter(|e| e.container_id.is_some()).count(), 1);

    // a frame for the rest
    press(&mut h, Key::Escape);
    draw_box(&mut h, pos2(1000.0, 500.0), "");
    press(&mut h, Key::W);
    assert_eq!(one(&h).kind, Kind::Frame);
    let n = els(&h).len();
    press(&mut h, Key::W);
    assert_eq!((els(&h).len(), one(&h).kind.clone()), (n - 1, Kind::Rectangle));
}

#[test]
fn a_text_keeps_its_width_or_not() {
    let mut h = start();
    h.event(Event::Paste("a text of several words".into()));
    h.run_steps(3);
    let before = one(&h);
    assert_ne!(before.auto_resize, Some(false));
    key(&mut h, Key::W, Modifiers::ALT);
    assert_eq!(one(&h).auto_resize, Some(false));
    assert!((one(&h).width - before.width).abs() < 2.0 && one(&h).height == before.height);
    // narrower, it wraps; and then it's one line again
    let id = before.id.clone();
    h.state_mut().ed.edit(&id, |e| (e.width, e.text_align) = (100.0, Some("right".into())));
    h.state_mut().ed.remeasure(&id);
    let narrow = one(&h);
    assert!(narrow.height > before.height);
    key(&mut h, Key::W, Modifiers::ALT);
    let e = one(&h);
    assert!((e.width - before.width).abs() < 1e-6 && e.height == before.height);
    assert!((e.x + e.width - narrow.x - narrow.width).abs() < 1e-6, "its right side stays");
}

#[test]
fn text_shortcuts_work_while_writing() {
    let mut h = start();
    press(&mut h, Key::T);
    click(&mut h, pos2(500.0, 300.0));
    write(&mut h, "words");
    key(&mut h, Key::Period, CTRL | Modifiers::SHIFT);
    h.run_steps(2);
    assert!(h.state().canvas.editing.is_some());
    assert_eq!(els(&h)[0].font_size, Some(22.0));
    key(&mut h, Key::W, Modifiers::ALT);
    h.run_steps(2);
    write(&mut h, "!");
    press(&mut h, Key::Escape);
    h.run_steps(2);
    assert_eq!((els(&h)[0].source_text(), els(&h)[0].auto_resize), ("words!", Some(false)));
    // a letter alone is only a letter there
    press(&mut h, Key::Escape);
    press(&mut h, Key::T);
    click(&mut h, pos2(500.0, 500.0));
    press(&mut h, Key::W);
    write(&mut h, "w");
    press(&mut h, Key::Escape);
    h.run_steps(2);
    assert_eq!((els(&h).len(), els(&h)[1].source_text()), (2, "w"));
}

/// The window that makes a chart: its kind, then its numbers.
#[test]
fn a_chart_is_made_from_typed_numbers() {
    use egui::accesskit::Role;
    let mut h = start();
    right_click(&mut h, pos2(800.0, 400.0));
    shot(&mut h, "insert-chart-menu");
    h.get_by_label("Insert chart...").click();
    h.run_steps(3);
    shot(&mut h, "insert-chart-1");
    h.get_by_label("Line chart").click();
    h.run_steps(2);
    assert!(h.query_by_label("Clear table").is_none());
    h.get_by_label("Next").click();
    h.run_steps(4);
    shot(&mut h, "insert-chart-2");
    let insert = |h: &mut H| {
        h.get_by_role_and_label(Role::Button, "Insert").click();
        h.run_steps(4);
    };
    // it's empty, and ready to be filled in
    h.get_by_label("A chart needs at least 2 rows.");
    insert(&mut h);
    assert!(h.state().dialog.is_some() && els(&h).is_empty());
    let cell = |h: &H, r: usize, c: usize| h.ctx.read_response(egui::Id::unique(("chart cell", r, c))).unwrap().rect.center();
    let at = cell(&h, 0, 0);
    click(&mut h, at);
    h.run_steps(3);
    for s in ["Month", "Tea", "Coffee", "Jan", "10", "30", "Feb", "20", "25", "March", "35", "5"] {
        write(&mut h, s);
        key(&mut h, Key::Tab, Modifiers::NONE);
        h.run_steps(3);
    }
    assert!(h.query_by_label("The cells in red aren't numbers.").is_none() && h.query_by_label("A chart needs at least 2 rows.").is_none());
    shot(&mut h, "insert-chart-filled");
    let at = cell(&h, 1, 1);
    click(&mut h, at);
    h.run_steps(3);
    write(&mut h, "ten");
    h.run_steps(2);
    h.get_by_label("The cells in red aren't numbers.");
    shot(&mut h, "insert-chart-red");
    insert(&mut h);
    assert!(h.state().dialog.is_some() && els(&h).is_empty());
    // a click is enough to type over it
    let at = cell(&h, 1, 1);
    click(&mut h, at);
    h.run_steps(3);
    write(&mut h, "10");
    // the one beside it, and the one below
    key(&mut h, Key::Tab, Modifiers::NONE);
    h.run_steps(3);
    write(&mut h, "44");
    key(&mut h, Key::Enter, Modifiers::NONE);
    h.run_steps(3);
    write(&mut h, "55");
    key(&mut h, Key::Tab, Modifiers::SHIFT);
    h.run_steps(3);
    key(&mut h, Key::ArrowUp, Modifiers::NONE);
    h.run_steps(3);
    write(&mut h, "12");
    h.run_steps(3);
    shot(&mut h, "insert-chart-typed");
    insert(&mut h);
    assert!(h.state().dialog.is_none() && els(&h).len() > 10);
    let dots = |h: &H| els(h).iter().filter(|e| e.kind == Kind::Ellipse).count();
    assert_eq!(dots(&h), 6);
    // the highest is 55
    assert!(els(&h).iter().any(|e| e.text.as_deref() == Some("55")), "{:?}", els(&h).iter().map(|e| e.text.clone()).collect::<Vec<_>>());
    key(&mut h, Key::Z, CTRL);
    assert!(els(&h).is_empty());

    // it's as it was left; pasted cells replace it, as many as fit
    let open = |h: &mut H| {
        right_click(h, pos2(800.0, 400.0));
        h.get_by_label("Insert chart...").click();
        h.run_steps(3);
    };
    open(&mut h);
    h.get_by_label("Next").click();
    h.run_steps(4);
    shot(&mut h, "insert-chart-again");
    let row = |r: usize| format!("r{r}\t{r}\t{}\r\n", 90 - r);
    h.event(Event::Paste(format!("Row\tUp\tDown\r\n{}", (1..70).map(row).collect::<String>())));
    h.run_steps(4);
    h.get_by_label("50 of 50 rows, 2 of 10 columns");
    assert!(h.state().toast.as_ref().is_some_and(|t| t.0.starts_with("Only 50 rows")));
    shot(&mut h, "insert-chart-full");
    h.get_by_label("Clear table").click();
    h.run_steps(4);
    shot(&mut h, "insert-chart-clear");
    h.get_by_label("3 of 50 rows, 2 of 10 columns");
    h.event(Event::Paste("Who\tTea\r\nAnna\t1\r\nBen\t2\r\nCleo\t3\r\n".into()));
    h.run_steps(4);
    h.get_by_label("3 of 50 rows, 1 of 10 columns");
    // two rows are too few for a radar
    h.get_by_label("Back").click();
    h.run_steps(3);
    h.get_by_label("Radar chart").click();
    h.run_steps(2);
    h.get_by_label("Next").click();
    h.run_steps(4);
    shot(&mut h, "insert-chart-radar");
    let at = cell(&h, 3, 0);
    h.event(Event::PointerMoved(at));
    h.run_steps(3);
    shot(&mut h, "insert-chart-cross");
    h.get_by_role_and_label(Role::Button, "Remove this row").click();
    h.run_steps(4);
    h.get_by_label("A radar chart needs at least 3 rows.");
    press(&mut h, Key::Escape);
    h.run_steps(2);
    assert!(h.state().dialog.is_none() && els(&h).is_empty());
    // from the menu and the palette as well
    h.get_by_label("Tools").click();
    h.run_steps(3);
    shot(&mut h, "insert-chart-tools");
    h.get_by_label("Insert chart...").click();
    h.run_steps(3);
    h.get_by_label("Example of the table");
    press(&mut h, Key::Escape);
    h.run_steps(2);
    key(&mut h, Key::Slash, CTRL);
    h.run_steps(3);
    write(&mut h, "insert ch");
    h.run_steps(2);
    press(&mut h, Key::Enter);
    h.run_steps(3);
    h.get_by_label("Example of the table");
}

/// Opens the list of fonts for the text that's selected or about to be typed.
fn open_fonts(h: &mut H) {
    key(h, Key::F, Modifiers::SHIFT);
    h.run_steps(3);
    wait_for(h, "On this computer");
}

#[test]
fn texts_can_have_the_computers_fonts() {
    let dir = test_dir("fonts");
    let all = excalidraw_rs::fonts::installed();
    let name = all.iter().find(|n| *n == "Georgia").unwrap_or(&all[0]).clone();
    let family = serde_json::json!(excalidraw_rs::fonts::family_of(&name));
    let mut h = start_with(Some(dir.clone()), None);
    let font = |h: &H| els(h)[0].font_family.clone();
    press(&mut h, Key::T);
    click(&mut h, pos2(600.0, 300.0));
    write(&mut h, "Hello fonts");
    press(&mut h, Key::Escape);
    let hand = els(&h)[0].width;
    open_fonts(&mut h);
    h.get_by_label("Built-in");
    shot(&mut h, "font-list");
    assert!(h.query_by_label("Favorites").is_none());
    // what's typed goes into the search box, and not to the tools
    write(&mut h, "no such font");
    h.run_steps(2);
    h.get_by_label("No fonts found");
    assert!(h.query_by_label("Built-in").is_none());
    h.get_by_label("Clear search").click();
    h.run_steps(3);
    h.get_by_label("Built-in");
    press(&mut h, Key::Escape);
    h.run_steps(3);
    assert!(h.query_by_label("On this computer").is_none());
    assert_eq!((h.state().ed.selected.len(), els(&h).len()), (1, 1));
    // it starts over the next time, and is as high as the window has room for
    h.set_size(vec2(1000.0, 520.0));
    h.run_steps(3);
    key(&mut h, Key::F, Modifiers::SHIFT);
    h.run_steps(4);
    shot(&mut h, "font-list-small");
    press(&mut h, Key::Escape);
    h.set_size(vec2(1440.0, 800.0));
    h.run_steps(3);
    open_fonts(&mut h);
    h.get_by_label("Built-in");
    write(&mut h, &name.to_uppercase());
    h.run_steps(3);
    shot(&mut h, "font-search");
    h.get_by_role_and_label(egui::accesskit::Role::Button, &name).click();
    h.run_steps(4);
    assert!(h.query_by_label("On this computer").is_none(), "it closes");
    assert_eq!(font(&h), Some(family.clone()));
    assert_ne!(els(&h)[0].width, hand);
    shot(&mut h, "font-used");
    // undone and redone like anything else
    key(&mut h, Key::Z, CTRL);
    assert_eq!((font(&h), els(&h)[0].width), (Some(serde_json::json!(5)), hand));
    key(&mut h, Key::Z, CTRL | Modifiers::SHIFT);
    assert_eq!(font(&h), Some(family.clone()));
    // files have its name
    let path = dir.join("a.excalidraw");
    write_drawing(&path, &[]);
    h.state_mut().path = Some(path.clone());
    key(&mut h, Key::S, CTRL);
    let saved = std::fs::read_to_string(&path).unwrap();
    assert!(saved.contains(&format!("\"fontFamily\": {family}")), "{saved}");
    // it can be typed in, and the list opened meanwhile
    press(&mut h, Key::Enter);
    h.run_steps(4);
    write(&mut h, "Typing");
    h.run_steps(2);
    shot(&mut h, "font-typing");
    h.query_all_by_role(egui::accesskit::Role::ComboBox).next().unwrap().click();
    h.run_steps(3);
    wait_for(&mut h, "On this computer");
    write(&mut h, "lilita");
    press(&mut h, Key::Enter);
    h.run_steps(4);
    assert_eq!(font(&h), Some(serde_json::json!(7)), "Enter takes the first");
    press(&mut h, Key::Escape);
    assert_eq!(els(&h)[0].source_text(), "Typing");
}

#[test]
fn favourite_fonts_come_first() {
    let dir = test_dir("favourite-fonts");
    let all = excalidraw_rs::fonts::installed();
    let name = all.iter().find(|n| *n == "Georgia").unwrap_or(&all[0]).clone();
    let family = serde_json::json!(excalidraw_rs::fonts::family_of(&name));
    let mut h = start_with(Some(dir.clone()), None);
    press(&mut h, Key::T);
    h.run_steps(2);
    open_fonts(&mut h);
    let place = |h: &H, label: &str| h.get_by_label(label).rect().top();
    let before = place(&h, "Code");
    h.get_by_label("Add to favorites: Code").click();
    h.run_steps(3);
    write(&mut h, &name);
    h.run_steps(3);
    h.get_by_label(&format!("Add to favorites: {name}")).click();
    h.run_steps(3);
    h.get_by_label("Clear search").click();
    h.run_steps(3);
    shot(&mut h, "font-favorites");
    assert_eq!(h.state().prefs.favorite_fonts, [serde_json::json!(8), family]);
    let code = place(&h, "Code");
    assert!(place(&h, "Favorites") < code && code < place(&h, "Built-in"));
    assert_eq!(h.query_all_by_label("Code").count(), 1, "it's only there once");
    // a star doesn't choose the font
    assert_eq!(h.state().ed.style.font, 5);
    leave(&mut h);
    drop(h);
    let mut h = start_with(Some(dir), None);
    press(&mut h, Key::T);
    h.run_steps(2);
    open_fonts(&mut h);
    assert_eq!(h.state().prefs.favorite_fonts.len(), 2);
    for f in ["Code", &name] {
        h.get_by_label(&format!("Remove favorite: {f}")).click();
        h.run_steps(3);
    }
    assert!(h.query_by_label("Favorites").is_none());
    assert_eq!(place(&h, "Code"), before);
}

#[test]
fn missing_fonts_are_told() {
    let dir = test_dir("missing-fonts");
    let path = dir.join("a.excalidraw");
    let mut s = Scene::default();
    let text = |family: &str, y: f64| {
        let (font_family, text) = (Some(serde_json::json!(family)), Some("Hello".to_string()));
        let e = Element { y, width: 60.0, height: 25.0, font_family, text, font_size: Some(20.0), ..Element::new(Kind::Text) };
        std::sync::Arc::new(e)
    };
    s.elements = vec![text("com.example.fonts:Nobody Has This", 0.0), text("nonsense", 60.0)];
    std::fs::write(&path, s.to_file()).unwrap();
    let mut h = start_with(Some(dir.join("data")), None);
    let ctx = h.ctx.clone();
    h.state_mut().open_path(&ctx, &path);
    h.run_steps(3);
    assert_eq!(h.state().toast.as_ref().unwrap().0, "This drawing uses fonts this computer doesn't have: Nobody Has This");
    key(&mut h, Key::A, CTRL);
    shot(&mut h, "font-missing");
    // it's still known when it's saved again
    key(&mut h, Key::ArrowRight, Modifiers::NONE);
    key(&mut h, Key::S, CTRL);
    let saved = std::fs::read_to_string(&path).unwrap();
    assert!(saved.contains("com.example.fonts:Nobody Has This") && saved.contains("\"nonsense\""));
}

#[test]
fn the_font_list_in_other_looks() {
    for (code, dark) in [("de-DE", true), ("hu-HU", false), ("ar-SA", false)] {
        let mut h = start_with(Some(test_dir("fonts-looks")), None);
        system_fonts(&h);
        h.state_mut().prefs.dark = dark;
        excalidraw_rs::lang::set(code);
        h.state_mut().prefs.favorite_fonts = vec![serde_json::json!(6)];
        press(&mut h, Key::T);
        h.run_steps(2);
        key(&mut h, Key::F, Modifiers::SHIFT);
        h.run_steps(3);
        let label = excalidraw_rs::lang::t("app.on_computer", "On this computer");
        wait_for(&mut h, label);
        shot(&mut h, &format!("font-list-{code}"));
        excalidraw_rs::lang::set("en");
    }
}

/// Where the cursor is in the text that's written, and the other end of what's selected.
fn caret(h: &H) -> (usize, usize) {
    let id = h.ctx.memory(|m| m.focused()).expect("something is written in");
    let r = egui::text_edit::TextEditState::load(&h.ctx, id).unwrap().cursor.char_range().unwrap();
    let len = h.state().canvas.editing.as_ref().unwrap().text.chars().count();
    (usize::from(r.secondary.index).min(len), usize::from(r.primary.index).min(len))
}

/// The place of the cursor before a letter of a text, on the screen.
fn before_letter(h: &H, i: usize) -> Pos2 {
    let e = &els(h)[0];
    let l = excalidraw_rs::typing::Lines::new(e);
    let [x, y] = l.cursor(i);
    h.state().canvas.to_screen([e.x + x, e.y + y + l.height / 2.0])
}

/// The first and the last column with a bright pixel, in each line of a text on the screen.
fn sides(h: &H, image: &image::RgbaImage, e: &Element) -> Vec<Option<(u32, u32)>> {
    let (b, canvas) = (shape::unrotated_bounds(e), &h.state().canvas);
    let r = egui::Rect::from_min_max(canvas.to_screen([b.x1, b.y1]), canvas.to_screen([b.x2, b.y2]));
    let lines = e.shown_text().split('\n').count();
    let high = r.height() / lines as f32;
    let (from, to) = (r.left() as u32 - 8, r.right() as u32 + 8);
    let line = |n: usize| {
        let y = r.top() + n as f32 * high;
        let inked = |x: &u32| (y as u32 + 2..(y + high) as u32 - 2).any(|y| image.get_pixel(*x, y)[0] < 90);
        Some(((from..to).find(inked)?, (from..to).rev().find(inked)?))
    };
    (0..lines).map(line).collect()
}

/// Texts look the same while they're written in shapes of many widths and when they're done.
fn lines_stay(tool: Key, font: i64, first: f32) {
    let mut h = start();
    system_fonts(&h);
    let texts = ["sdfdsfsdsdfsd", "some words and a verylongwordindeed", "one\n\ntwo of them  here"];
    let name = format!("lines-{tool:?}-{font}");
    for (i, wide) in (0..9).map(|i| (i, first + i as f32 * 13.0)) {
        h.state_mut().ed.style.font = font;
        press(&mut h, tool);
        drag(&mut h, pos2(500.0, 250.0), pos2(500.0 + wide, 480.0));
        press(&mut h, Key::Enter);
        for (k, line) in texts[i % 3].split('\n').enumerate() {
            if k > 0 {
                press(&mut h, Key::Enter);
            }
            write(&mut h, line);
        }
        h.event(Event::PointerMoved(pos2(1000.0, 650.0)));
        h.run_steps(2);
        let typing = shot(&mut h, &format!("{name}-typing"));
        if i == 0 {
            key(&mut h, Key::A, CTRL);
            shot(&mut h, &format!("{name}-selected"));
        }
        press(&mut h, Key::Escape);
        press(&mut h, Key::Escape);
        h.run_steps(2);
        let done = shot(&mut h, &format!("{name}-done-{i}"));
        let label = els(&h).into_iter().find(|e| e.is_text()).unwrap();
        let (a, b) = (sides(&h, &typing, &label), sides(&h, &done, &label));
        let near = |a: u32, b: u32| a.abs_diff(b) <= 5;
        let same = a.iter().zip(&b).all(|(a, b)| match (a, b) {
            (Some(a), Some(b)) => near(a.0, b.0) && near(a.1, b.1),
            (a, b) => a.is_none() && b.is_none(),
        });
        assert!(same, "{wide}: {:?}\n{a:?}\n{b:?}", label.shown_text());
        key(&mut h, Key::A, CTRL);
        press(&mut h, Key::Delete);
        assert!(els(&h).is_empty());
        pause(&mut h);
    }
}

#[test]
fn lines_stay_in_ellipses() {
    lines_stay(Key::O, 2, 150.0);
}

#[test]
fn lines_stay_in_ellipses_by_hand() {
    lines_stay(Key::O, 5, 159.0);
}

#[test]
fn lines_stay_in_diamonds() {
    lines_stay(Key::D, 5, 153.0);
}

#[test]
fn lines_stay_in_rectangles() {
    lines_stay(Key::R, 2, 156.0);
}

#[test]
fn right_to_left_is_typed_as_its_shown() {
    let mut h = start();
    system_fonts(&h);
    press(&mut h, Key::T);
    // chosen before anything is typed
    h.get_by_label("Right to left").click();
    h.run_steps(2);
    shot(&mut h, "direction-tool");
    assert!(els(&h).is_empty());
    click(&mut h, pos2(600.0, 300.0));
    write(&mut h, "مرحبا");
    write(&mut h, " ");
    write(&mut h, "بالعالم");
    h.event(Event::PointerMoved(pos2(900.0, 600.0)));
    let typed = shot(&mut h, "rtl-typing");
    assert_eq!(caret(&h), (13, 13));
    // the cursor is at the left end, and the text looks the same when it's done
    let left = before_letter(&h, 13).x;
    assert!((left - h.state().canvas.to_screen([els(&h)[0].x, 0.0]).x).abs() < 1.0);
    // the arrows go the way they point
    press(&mut h, Key::ArrowRight);
    assert_eq!(caret(&h), (12, 12));
    press(&mut h, Key::ArrowLeft);
    press(&mut h, Key::ArrowLeft);
    assert_eq!(caret(&h), (13, 13));
    press(&mut h, Key::Home);
    assert_eq!(caret(&h), (0, 0));
    key(&mut h, Key::ArrowLeft, Modifiers::SHIFT);
    key(&mut h, Key::ArrowLeft, Modifiers::SHIFT);
    assert_eq!(caret(&h), (0, 2));
    shot(&mut h, "rtl-selected");
    // a click puts it where it is, a drag selects from there, and a double click a word
    let to = before_letter(&h, 3);
    click(&mut h, to);
    h.run_steps(2);
    assert_eq!(caret(&h), (3, 3));
    write(&mut h, "X");
    assert_eq!(els(&h)[0].source_text(), "مرحXبا بالعالم");
    press(&mut h, Key::Backspace);
    pause(&mut h);
    let (from, to) = (before_letter(&h, 2), before_letter(&h, 9));
    drag(&mut h, from, to);
    h.run_steps(2);
    assert_eq!(caret(&h), (2, 9));
    pause(&mut h);
    let on = before_letter(&h, 9);
    click(&mut h, on);
    click(&mut h, on);
    h.run_steps(2);
    assert_eq!(caret(&h), (6, 13));
    // a line further down, and up again to where it was
    pause(&mut h);
    press(&mut h, Key::End);
    press(&mut h, Key::Enter);
    write(&mut h, "سطر آخر");
    press(&mut h, Key::Home);
    press(&mut h, Key::ArrowUp);
    let up = caret(&h).1;
    assert!(up < 13 && (before_letter(&h, up).x - before_letter(&h, 14).x).abs() < 8.0, "{up}");
    press(&mut h, Key::ArrowDown);
    assert_eq!(caret(&h), (14, 14));
    press(&mut h, Key::ArrowDown);
    assert_eq!(caret(&h), (21, 21));
    key(&mut h, Key::A, CTRL);
    write(&mut h, "مرحبا بالعالم");
    press(&mut h, Key::Escape);
    press(&mut h, Key::Escape);
    h.event(Event::PointerMoved(pos2(900.0, 600.0)));
    let done = shot(&mut h, "rtl-done");
    // the cursor is all that's different around the text
    let part = |i: &image::RgbaImage| image::imageops::crop_imm(i, left as u32 + 5, 285, 100, 40).to_image();
    let differ = part(&typed).pixels().zip(part(&done).pixels()).filter(|(a, b)| a != b).count();
    assert!(differ < 40, "{differ} pixels are different");
}

#[test]
fn texts_can_be_turned_around() {
    let dir = test_dir("direction");
    let mut h = start_with(Some(dir.clone()), None);
    system_fonts(&h);
    press(&mut h, Key::T);
    click(&mut h, pos2(600.0, 300.0));
    write(&mut h, "WhatsApp رسالة إلى الزبون.");
    h.get_by_label("Text direction");
    let now = |h: &H| (els(h)[0].direction(), els(h)[0].text_align.clone().unwrap());
    assert_eq!(now(&h), (Some(false), "left".into()));
    let ltr = shot(&mut h, "direction-ltr");
    // also while it's written, which goes on
    h.get_by_label("Right to left").click();
    h.run_steps(4);
    assert_eq!(now(&h), (Some(true), "right".into()));
    assert!(h.state().canvas.editing.is_some());
    assert_ne!(shot(&mut h, "direction-rtl"), ltr);
    write(&mut h, "!");
    assert!(els(&h)[0].source_text().ends_with("الزبون.!"));
    press(&mut h, Key::Escape);
    shot(&mut h, "direction-done");
    // when it's selected, and back again
    h.get_by_label("Left to right").click();
    h.run_steps(3);
    assert_eq!(now(&h), (Some(false), "left".into()));
    key(&mut h, Key::Z, CTRL);
    assert_eq!(now(&h), (Some(true), "right".into()));
    // it's in the file, where the web app leaves it
    let path = dir.join("a.excalidraw");
    write_drawing(&path, &[]);
    h.state_mut().path = Some(path.clone());
    key(&mut h, Key::S, CTRL);
    let saved: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(saved["elements"][0]["customData"]["textDirection"], "rtl");
    drop(h);
    // a label in a shape, which stays in the middle, with lines that are broken
    let mut h = start();
    system_fonts(&h);
    h.state_mut().prefs.dark = true;
    press(&mut h, Key::R);
    drag(&mut h, pos2(500.0, 300.0), pos2(700.0, 420.0));
    press(&mut h, Key::Enter);
    write(&mut h, "رسالة WhatsApp إلى الزبون ثم الدفع عند التسليم");
    shot(&mut h, "direction-label");
    let e = els(&h)[1].clone();
    assert!(e.shown_text().contains('\n') && e.text_align.as_deref() == Some("center"));
    h.get_by_label("Right to left").click();
    h.run_steps(3);
    assert_eq!((els(&h)[1].direction(), els(&h)[1].text_align.clone()), (Some(true), e.text_align.clone()));
    press(&mut h, Key::Escape);
    shot(&mut h, "direction-label-done");
    // and a text without such letters
    let mut h = start();
    press(&mut h, Key::T);
    click(&mut h, pos2(600.0, 300.0));
    write(&mut h, "Hello there.");
    h.get_by_label("Right to left").click();
    h.run_steps(3);
    shot(&mut h, "direction-latin");
    let lines = excalidraw_rs::typing::Lines::new(&els(&h)[0]);
    assert!(lines.is_rtl(0) && lines.cursor(12)[0] < lines.cursor(11)[0], "the full stop is at the left");
}

#[test]
fn only_the_buttons_turn_texts() {
    let mut h = start();
    system_fonts(&h);
    let last = |h: &H| els(h).last().unwrap().clone();
    let turned = |h: &H, i: usize| excalidraw_rs::typing::Lines::new(&last(h)).is_rtl(i);
    let new = |h: &mut H, at: Pos2, parts: &[&str]| {
        press(h, Key::T);
        click(h, at);
        for (i, s) in parts.iter().enumerate() {
            write(h, s);
            if i == 0 {
                press(h, Key::Enter);
            }
        }
    };
    // Arabic first, and a line that starts with it, change nothing
    new(&mut h, pos2(400.0, 200.0), &["مرحبا abc", "سطر"]);
    assert!(!turned(&h, 0) && !turned(&h, 12));
    shot(&mut h, "manual-ltr");
    // and neither does English once it's turned
    h.get_by_label("Right to left").click();
    h.run_steps(3);
    key(&mut h, Key::A, CTRL);
    for s in ["abc ", "مرحبا"] {
        write(&mut h, s);
        assert!(turned(&h, 0));
    }
    press(&mut h, Key::Escape);
    assert_eq!(last(&h).direction(), Some(true));
    // the next text is like it, until the other one is chosen
    new(&mut h, pos2(600.0, 400.0), &["Hello.", "مرحبا"]);
    assert!(turned(&h, 0) && turned(&h, 8) && last(&h).text_align.as_deref() == Some("right"));
    press(&mut h, Key::Escape);
    press(&mut h, Key::Escape);
    press(&mut h, Key::T);
    h.get_by_label("Left to right").click();
    h.run_steps(2);
    new(&mut h, pos2(800.0, 500.0), &["Hello", "there"]);
    press(&mut h, Key::Escape);
    // which is one step, and it isn't kept where it makes no difference
    let count = els(&h).len();
    key(&mut h, Key::Z, CTRL);
    assert_eq!(els(&h).len(), count - 1);
    key(&mut h, Key::Z, CTRL | Modifiers::SHIFT);
    assert!(last(&h).direction().is_none() && !last(&h).extra.contains_key("customData"));
    assert_eq!(last(&h).text_align.as_deref(), Some("left"));

    // older texts look as they did, also when they're changed
    let mut h = start();
    system_fonts(&h);
    new(&mut h, pos2(400.0, 200.0), &["مرحبا", "abc"]);
    press(&mut h, Key::Escape);
    let id = last(&h).id.clone();
    h.state_mut().ed.edit(&id, |e| e.forget_direction());
    h.run_steps(2);
    assert!(turned(&h, 0) && !turned(&h, 7));
    press(&mut h, Key::Enter);
    h.run_steps(3);
    press(&mut h, Key::Escape);
    assert_eq!(last(&h).direction(), None);
    press(&mut h, Key::Enter);
    key(&mut h, Key::A, CTRL);
    write(&mut h, "abc مرحبا");
    assert_eq!(last(&h).direction(), Some(true));
}

/// Nothing but the app's logic runs while the window is covered or minimised.
#[test]
fn a_hidden_window_asks_before_it_closes() {
    let mut h = start();
    let close = |h: &mut H| {
        let ctx = h.ctx.clone();
        let mut input = egui::RawInput::default();
        input.viewports.entry(egui::ViewportId::ROOT).or_default().events.push(egui::ViewportEvent::Close);
        let mut frame = eframe::Frame::_new_kittest();
        let out = ctx.run_logic(&input, |ctx| eframe::App::logic(h.state_mut(), ctx, &mut frame));
        out.viewport_commands.get(&egui::ViewportId::ROOT).cloned().unwrap_or_default()
    };
    use egui::ViewportCommand as V;
    h.state_mut().set_tool(Tool::Rectangle);
    drag(&mut h, pos2(400.0, 300.0), pos2(500.0, 400.0));
    assert!(h.state().ed.is_dirty());
    let told = close(&mut h);
    assert!(told.contains(&V::CancelClose) && told.contains(&V::Focus) && !told.contains(&V::Close), "{told:?}");
    assert!(matches!(h.state().dialog, Some(Dialog::Unsaved(Next::Quit))));
    // with nothing to save it closes
    let mut h = start();
    let told = close(&mut h);
    assert!(told.contains(&V::Close) && h.state().dialog.is_none(), "{told:?}");
}
