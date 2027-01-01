//! Does the same things in this app as were done in the original (`scenarios.json`), and
//! compares what comes out with what came out there (`original.json`).

use egui::{Event, Key, Modifiers, PointerButton, Pos2, vec2};
use egui_kittest::Harness;
use excalidraw_rs::app::{App, Dialog, Tool};
use excalidraw_rs::canvas::Gesture;
use excalidraw_rs::model::Kind;
use excalidraw_rs::snapping::Guide;
use serde_json::{Map, Value, json};

/// Where this app does something else on purpose: the scenario, what differs, and why.
const ON_PURPOSE: &[(&str, &str, &str)] = &[
    ("move esc", ".", "Escape puts what's being dragged back, there it only deselects"),
    ("note alt", ".els.0.box", "there a note drawn from its centre jumps when the mouse is let go"),
    ("note alt", ".els.1.box", "its label"),
    ("note alt shift", ".els.0.box", "the same"),
    ("note alt shift", ".els.1.box", "its label"),
    ("sketch arrow", ".els.0", "there it has a size of 0 until it's touched"),
    ("sketch arrow side", ".els.0.box", "the same"),
    ("sketch line", ".els.0.box", "the same"),
    ("text small drag", ".els.0.box.1", "there a mouse that moves a little while clicking puts the text lower"),
    ("filled double click off", ".els.1.bg", "a background that's never shown"),
    ("erase undo", ".tool", "there undoing goes back to selecting"),
    ("key 0", ".tool", "each tool has one key, a letter"),
    ("key 2", ".tool", "the same"),
    ("key 3", ".tool", "the same"),
    ("key 4", ".tool", "the same"),
    ("key 5", ".tool", "the same"),
    ("key 6", ".tool", "the same"),
    ("key 7", ".tool", "the same"),
    ("key 8", ".tool", "the same"),
    ("key x", ".tool", "the same"),
    ("image key", ".tool", "the same"),
    ("snap move alt", ".els.2.box", "there a copy lines up with where it just was, not with what it's a copy of"),
    ("snap move alt", ".guides", "the same"),
    ("snap draw text far", ".els.2.box", "there the text ends beside the line it should end at"),
    ("snap draw text far", ".guides", "the same"),
];

type H = Harness<'static, App>;

fn modifiers(v: &Value) -> Modifiers {
    let on = |k: &str| v[k] == true;
    Modifiers { shift: on("shift"), alt: on("alt"), ctrl: on("ctrl"), command: on("ctrl"), ..Modifiers::NONE }
}

/// Where a point of the drawing is in the window.
fn on(h: &H, x: &Value, y: &Value) -> Pos2 {
    h.state().canvas.to_screen([x.as_f64().unwrap(), y.as_f64().unwrap()])
}

struct Runner {
    h: H,
    guides: Value,
}

impl Runner {
    fn button(&mut self, p: Pos2, pressed: bool, m: Modifiers) {
        self.h.event(Event::ModifiersChanged(m));
        self.h.event(Event::PointerButton { pos: p, button: PointerButton::Primary, pressed, modifiers: m });
        self.h.step();
        self.h.event(Event::ModifiersChanged(Modifiers::NONE));
    }

    fn go(&mut self, p: Pos2, m: Modifiers) {
        self.h.event(Event::ModifiersChanged(m));
        self.h.event(Event::PointerMoved(p));
        self.h.step();
    }

    fn click(&mut self, p: Pos2, m: Modifiers) {
        self.go(p, m);
        self.button(p, true, m);
        self.button(p, false, m);
    }

    fn step(&mut self, a: &Value) {
        // where the points of this step are, as far as it has any
        let p = if a[1].is_number() { on(&self.h, &a[1], &a[2]) } else { Pos2::ZERO };
        let h = &mut self.h;
        match a[0].as_str().unwrap() {
            "key" | "tkey" => {
                let k = a[1].as_str().unwrap();
                let key = Key::from_name(k).or(Key::from_name(&k.to_uppercase())).unwrap();
                h.key_press_modifiers(modifiers(&a[2]), key);
            }
            "tool" => {
                let tool = match a[1].as_str().unwrap() {
                    "lasso" => Tool::Lasso,
                    "embeddable" => Tool::Embed,
                    t => panic!("{t}"),
                };
                h.state_mut().set_tool(tool);
            }
            "wait" => self.h.run_steps(40),
            "grid" => h.state_mut().prefs.grid = true,
            "snap" => h.state_mut().prefs.snap = true,
            // the clicks say themselves that Ctrl is held
            "hold" | "let" => {}
            "nobind" => h.state_mut().prefs.no_binding = true,
            "nomid" => h.state_mut().prefs.no_midpoints = true,
            "view" => h.state_mut().toggle_view(),
            // the lines that show what's lined up, as they are at this moment
            "guides" => self.guides = guides(h),
            "bg" => h.state_mut().ed.style.background = a[1].as_str().unwrap().into(),
            "down" => {
                self.go(p, modifiers(&a[3]));
                self.button(p, true, modifiers(&a[3]));
            }
            "move" => self.go(p, modifiers(&a[3])),
            "up" => self.button(p, false, modifiers(&a[3])),
            "click" => self.click(p, modifiers(&a[3])),
            "dbl" => {
                // earlier clicks don't count
                h.run_steps(30);
                self.click(p, Modifiers::NONE);
                self.click(p, Modifiers::NONE);
            }
            "drag" => {
                let m = modifiers(&a[2]);
                let path: Vec<Pos2> = a[1].as_array().unwrap().iter().map(|p| on(h, &p[0], &p[1])).collect();
                self.go(path[0], m);
                self.button(path[0], true, m);
                for w in path.windows(2) {
                    for i in 1..=4 {
                        self.go(w[0] + (w[1] - w[0]) * (i as f32 / 4.0), m);
                    }
                }
                self.button(path[path.len() - 1], false, m);
            }
            "type" => h.event(Event::Text(a[1].as_str().unwrap().into())),
            "retype" => {
                h.key_press_modifiers(Modifiers::COMMAND, Key::A);
                h.key_press(Key::Backspace);
                h.event(Event::Text(a[1].as_str().unwrap().into()));
            }
            op => panic!("{op}"),
        }
        self.h.run_steps(3);
    }
}

/// Each line as its points.
fn guides(h: &H) -> Value {
    let list = h.state().guides(&h.ctx).into_iter().map(|g| match g {
        Guide::Points(pts) => ("points", pts),
        Guide::Pointer(p, q) => ("pointer", vec![p, q]),
        Guide::Gap(a, b, _) => ("gap", vec![a, b]),
    });
    let list: Vec<_> = list.map(|(kind, pts)| (kind, pts.iter().map(|p| p.map(|v| v.round() as i64)).collect::<Vec<_>>())).collect();
    json!(list)
}

fn tool(t: Tool) -> &'static str {
    match t {
        Tool::Select => "selection",
        Tool::Hand => "hand",
        Tool::Rectangle => "rectangle",
        Tool::Diamond => "diamond",
        Tool::Ellipse => "ellipse",
        Tool::Arrow => "arrow",
        Tool::Line => "line",
        Tool::Draw => "freedraw",
        Tool::Text => "text",
        Tool::Image => "image",
        Tool::Eraser => "eraser",
        Tool::Frame => "frame",
        Tool::Note => "stickynote",
        Tool::Embed => "embeddable",
        Tool::Sketch => "autoshape",
        Tool::Laser => "laser",
        Tool::Fill => "bucketfill",
        Tool::Lasso => "lasso",
        Tool::Diagram => "diagram",
    }
}

fn state(h: &H) -> Value {
    let app = h.state();
    let els = app.ed.elements();
    let ix = |id: &str| els.iter().position(|e| e.id == id);
    let n = |v: f64| (v * 10.0).round() / 10.0;
    let r = |v: f64| (v * 100.0).round() / 100.0;
    let mut selected: Vec<_> = app.ed.selected.iter().filter_map(|i| ix(i)).collect();
    selected.sort();
    let list: Vec<Value> = els
        .iter()
        .map(|e| {
            let bind = |b: &Option<excalidraw_rs::model::Binding>| {
                let b = serde_json::to_value(b).unwrap();
                if b.is_null() {
                    return b;
                }
                let f = |i: usize| r(b["fixedPoint"][i].as_f64().unwrap_or(-9.0));
                json!([ix(b["elementId"].as_str().unwrap()), f(0), f(1), b["mode"]])
            };
            let mut v = json!({
                "type": serde_json::to_value(&e.kind).unwrap(),
                "box": [n(e.x), n(e.y), n(e.width), n(e.height)], "angle": (e.angle * 1000.0).round() / 1000.0,
                "bg": e.background_color, "stroke": e.stroke_color, "strokeWidth": e.stroke_width, "fill": e.fill_style,
                "opacity": e.opacity, "round": serde_json::to_value(e.roundness).unwrap()["type"],
                "start": bind(&e.start_binding), "end": bind(&e.end_binding),
                "container": e.container_id.as_ref().and_then(|c| ix(c)), "frame": e.frame_id.as_ref().and_then(|c| ix(c)),
                "groups": e.group_ids.len(),
            });
            if !e.points.is_empty() {
                v["points"] = json!(e.points.iter().map(|p| [n(p[0]), n(p[1])]).collect::<Vec<_>>());
            }
            if e.kind == Kind::Arrow {
                v["heads"] = json!([e.start_arrowhead, e.end_arrowhead]);
                v["elbowed"] = json!(e.elbowed);
            }
            if e.is_text() {
                v["text"] = json!(e.text);
                v["size"] = json!(e.font_size);
                v["autoResize"] = json!(e.auto_resize);
                let part = |a: &Option<String>| a.clone().unwrap_or_default();
                v["align"] = json!(format!("{} {}", part(&e.text_align), part(&e.vertical_align)));
            }
            v
        })
        .collect();
    json!({
        "tool": tool(app.tool), "locked": app.keep_tool, "editing": app.canvas.editing.is_some(),
        "lineEditing": app.line_editing().is_some(),
        "multi": matches!(app.canvas.gesture, Gesture::Points { .. }), "selected": selected,
        "popup": matches!(app.dialog, Some(Dialog::Address { .. })), "toast": app.toast.as_ref().map(|t| &t.0),
        "bg": app.ed.style.background, "els": list,
    })
}

fn run(steps: &Value) -> Value {
    let mut h = Harness::builder()
        .with_size(vec2(1440.0, 800.0))
        .with_max_steps(30)
        .with_step_dt(1.0 / 60.0)
        .build_eframe(|cc| {
            let mut app = App::new(&cc.egui_ctx, None, None);
            app.new_tab();
            app.file_dialogs = false;
            app
        });
    h.run_steps(3);
    let mut r = Runner { h, guides: Value::Null };
    for a in steps.as_array().unwrap() {
        r.step(a);
    }
    r.h.run_steps(3);
    let mut out = state(&r.h);
    out["guides"] = r.guides;
    let n = |v: f64| (v * 10.0).round() / 10.0;
    let at = r.h.state().canvas.to_scene(Pos2::ZERO);
    out["scroll"] = json!([n(-at[0]), n(-at[1])]);
    out
}

fn once(points: &Value) -> Value {
    let mut p = points.as_array().cloned().unwrap_or_default();
    let near = |a: &Value, b: &Value| (0..2).all(|i| (a[i].as_f64().unwrap() - b[i].as_f64().unwrap()).abs() < 0.6);
    p.dedup_by(|a, b| near(a, b));
    Value::Array(p)
}

/// The top left of an element's points.
fn corner(e: &Map<String, Value>) -> Value {
    let least = |i: usize| e["points"].as_array().unwrap().iter().map(|p| p[i].as_f64().unwrap()).fold(f64::INFINITY, f64::min);
    json!([e["box"][0].as_f64().unwrap() + least(0), e["box"][1].as_f64().unwrap() + least(1), e["box"][2], e["box"][3]])
}

/// What's different, `path` being where.
fn differences(path: &str, a: &Value, b: &Value, out: &mut Vec<String>) {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => {
            // text is measured by another program there
            let near = if path.contains("points") || path.contains("box") { 1.5 } else { 0.021 };
            if (x.as_f64().unwrap() - y.as_f64().unwrap()).abs() > near {
                out.push(format!("{path}: {a} there, {b} here"));
            }
        }
        (Value::Array(x), Value::Array(y)) if x.len() == y.len() => {
            for (i, (a, b)) in x.iter().zip(y).enumerate() {
                differences(&format!("{path}.{i}"), a, b, out);
            }
        }
        (Value::Object(x), Value::Object(y)) => {
            for (k, b) in y {
                let a = x.get(k).unwrap_or(&Value::Null);
                match k.as_str() {
                    // a kind of popup
                    // drawn in another order
                    "guides" if a.is_array() && b.is_array() => {
                        let sorted = |v: &Value| {
                            let mut list = v.as_array().unwrap().clone();
                            list.sort_by_key(|g| g.to_string());
                            Value::Array(list)
                        };
                        differences(&format!("{path}.{k}"), &sorted(a), &sorted(b), out);
                    }
                    "popup" if *a != "editor" && *b == false || *a == "editor" && *b == true => {}
                    // freehand lines may have the same point twice; and the bucket's
                    // outlines are put together otherwise, their boxes have to do
                    "points" if x["type"] == "freedraw" => differences(&format!("{path}.{k}"), &once(a), &once(b), out),
                    "points" if x["type"] == "line" && x["stroke"] == "transparent" => {}
                    "box" if x["type"] == "line" && x["stroke"] == "transparent" => {
                        differences(&format!("{path}.{k}"), &corner(x), &corner(y), out);
                    }
                    // the empty label of a new note
                    "box" if x["type"] == "text" && x["text"] == "" => {}
                    _ => differences(&format!("{path}.{k}"), a, b, out),
                }
            }
        }
        _ if a != b => out.push(format!("{path}: {a} there, {b} here")),
        _ => {}
    }
}

fn read(name: &str) -> Map<String, Value> {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests");
    let s = std::fs::read_to_string(dir.join(name)).unwrap();
    serde_json::from_str(&s).unwrap()
}

#[test]
fn everything_comes_out_as_in_the_original() {
    let (all, original) = (read("scenarios.json"), read("original.json"));
    let only = std::env::var("ONLY").unwrap_or_default();
    let names: Vec<&String> = all.keys().filter(|n| n.contains(&only) && original.contains_key(*n)).collect();
    let part = names.len().div_ceil(std::thread::available_parallelism().map_or(4, |n| n.get().clamp(1, 12)));
    let mut report: Vec<(String, Vec<String>)> = std::thread::scope(|s| {
        let parts: Vec<_> = names
            .chunks(part.max(1))
            .map(|names| {
                let (all, original) = (&all, &original);
                s.spawn(move || {
                    let one = |n: &&String| {
                        let mut out = vec![];
                        match std::panic::catch_unwind(|| run(&all[*n])) {
                            Ok(v) => differences("", &original[*n], &v, &mut out),
                            Err(_) => out.push("panicked".into()),
                        }
                        (n.to_string(), out)
                    };
                    names.iter().map(one).collect::<Vec<_>>()
                })
            })
            .collect();
        parts.into_iter().flat_map(|p| p.join().unwrap()).collect()
    });
    for (name, out) in &mut report {
        out.retain(|o| !ON_PURPOSE.iter().any(|(n, path, _)| n == name && o.starts_with(path)));
    }
    report.retain(|r| !r.1.is_empty());
    for (name, out) in &report {
        println!("== {name}");
        for o in out {
            println!("   {o}");
        }
    }
    assert!(report.is_empty(), "{} of {} are different", report.len(), names.len());
}
