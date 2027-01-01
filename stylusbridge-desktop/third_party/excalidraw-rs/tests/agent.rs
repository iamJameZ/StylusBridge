//! What AI apps can do with the drawing.

use base64::Engine;
use excalidraw_rs::app::App;
use excalidraw_rs::link;
use excalidraw_rs::mcp::Server;
use excalidraw_rs::model::*;
use excalidraw_rs::shape;
use serde_json::{Value, json};

struct Agent {
    ctx: egui::Context,
    app: App,
}

impl Agent {
    fn new() -> Self {
        let ctx = egui::Context::default();
        let mut app = App::new(&ctx, None, None);
        app.file_dialogs = false;
        Agent { ctx, app }
    }
    fn ask(&mut self, tool: &str, args: Value) -> Result<Value, String> {
        self.app.do_for(&self.ctx, tool, &args, "Claude")
    }
    fn ok(&mut self, tool: &str, args: Value) -> Value {
        self.ask(tool, args).unwrap_or_else(|e| panic!("{tool}: {e}"))
    }
    fn fails(&mut self, tool: &str, args: Value, with: &str) {
        let before = self.app.ed.scene.elements.clone();
        let e = self.ask(tool, args).expect_err("has to fail");
        assert!(e.contains(with), "{e}");
        assert_eq!(before, self.app.ed.scene.elements, "nothing changed");
    }
    fn get(&self, id: &str) -> &Element {
        self.app.ed.get(id).unwrap_or_else(|| panic!("{id} is there"))
    }
    fn picture(&mut self, name: &str) {
        let v = self.ok("view_drawing", json!({}));
        let png = base64::engine::general_purpose::STANDARD.decode(v["image"].as_str().unwrap()).unwrap();
        assert!(image::load_from_memory(&png).unwrap().width() <= 1500);
        if let Ok(dir) = std::env::var("PICTURES") {
            std::fs::write(format!("{dir}/{name}.png"), png).unwrap();
        }
    }
}

fn login() -> Value {
    json!({
        "title": "Signing in",
        "nodes": [
            { "id": "start", "label": "Start", "shape": "ellipse", "background_color": "#b2f2bb" },
            { "id": "form", "label": "Show the sign-in form" },
            { "id": "check", "label": "Is the password right?", "shape": "diamond", "background_color": "#ffec99" },
            { "id": "home", "label": "Open the home page", "background_color": "#a5d8ff" },
            { "id": "tries", "label": "More than 5 tries?", "shape": "diamond" },
            { "id": "lock", "label": "Lock the account for 15 minutes and send an email", "background_color": "#ffc9c9" },
        ],
        "edges": [
            { "from": "start", "to": "form" },
            { "from": "form", "to": "check" },
            { "from": "check", "to": "home", "label": "yes" },
            { "from": "check", "to": "tries", "label": "no" },
            { "from": "tries", "to": "form", "label": "no, try again", "stroke_style": "dashed" },
            { "from": "tries", "to": "lock", "label": "yes" },
        ],
    })
}

#[test]
fn a_new_diagram_is_in_view() {
    let mut a = Agent::new();
    // it starts in the corner, which the toolbar and the tabs are over
    a.ok("create_diagram", json!({ "nodes": [{ "id": "a", "label": "Start" }, { "id": "b", "label": "End" }], "edges": [{ "from": "a", "to": "b" }] }));
    let all = a.app.ed.scene.elements.iter().map(|e| e.id.clone()).collect();
    let b = a.app.ed.bounds_of(&all).unwrap();
    assert!(a.app.canvas.shows(&b));
}

#[test]
fn diagrams() {
    let mut a = Agent::new();
    let v = a.ok("create_diagram", login());
    assert_eq!(v["arrow_ids"].as_array().unwrap().len(), 6);
    for id in v["arrow_ids"].as_array().unwrap() {
        let e = a.get(id.as_str().unwrap());
        assert!(e.start_binding.is_some() && e.end_binding.is_some() && e.points.len() >= 2);
    }
    let label = a.get("check").bound_text_id().unwrap().to_string();
    assert_eq!(a.get(&label).source_text(), "Is the password right?");
    // its text didn't make it grow, so what was laid out holds
    let boxes: Vec<_> = ["start", "form", "check", "home", "tries", "lock"].map(|i| shape::scene_bounds(a.get(i))).into();
    for (i, b) in boxes.iter().enumerate() {
        assert!(boxes[i + 1..].iter().all(|o| !o.intersects(b)), "{i} overlaps");
    }
    a.picture("login-down");

    // the user can take all of it back in one step
    let n = a.app.ed.elements().len();
    a.app.ed.undo();
    assert!(a.app.ed.elements().is_empty());
    a.app.ed.redo();
    assert_eq!(a.app.ed.elements().len(), n);

    // a second one goes below, and the same names give new elements
    let lowest = a.app.ed.elements().iter().map(|e| shape::scene_bounds(e).y2).fold(0.0, f64::max);
    let mut right = login();
    right["direction"] = json!("right");
    let v = a.ok("create_diagram", right);
    let id = v["node_ids"]["check"].as_str().unwrap();
    assert!(id != "check" && a.get(id).y > lowest);
    a.picture("login-both");

    a.fails("create_diagram", json!({ "nodes": [{ "id": "a", "label": "A" }], "edges": [{ "from": "a", "to": "b" }] }), "no node \"b\"");
    a.fails("create_diagram", json!({ "nodes": [{ "id": "a", "label": "A" }, { "id": "a", "label": "B" }] }), "two nodes");
    a.fails("create_diagram", json!({ "nodes": [{ "id": "a", "label": "A", "color": "red" }] }), "\"color\" isn't known");
    a.fails("create_diagram", json!({ "nodes": [{ "id": "a" }] }), "label is missing");
    a.fails("create_diagram", json!({ "nodes": [{ "id": "a", "label": "A", "background_color": "nice" }] }), "isn't a colour");
}

#[test]
fn elements() {
    let mut a = Agent::new();
    let v = a.ok(
        "add_elements",
        json!({ "elements": [
            { "type": "arrow", "id": "ab", "from": "a", "to": "b", "text": "asks", "arrow_type": "elbow" },
            { "type": "frame", "id": "f", "x": -40, "y": -60, "width": 620, "height": 240, "text": "Services" },
            { "type": "rectangle", "id": "a", "x": 0, "y": 0, "text": "Client", "background_color": "#a5d8ff", "fill_style": "hachure", "group": "g" },
            { "type": "ellipse", "id": "b", "x": 380, "y": 40, "text": "Server", "stroke_color": "#e03131", "group": "g" },
            { "type": "text", "id": "t", "x": 0, "y": 220, "text": "A note below\nof two lines", "font": "code", "font_size": 16 },
            { "type": "line", "id": "l", "points": [[0, 300], [200, 320], [400, 300]], "stroke_width": "bold" },
            { "type": "sticky_note", "id": "n", "x": 640, "y": 0, "text": "Remember this" },
            { "type": "freedraw", "id": "d", "points": [[640, 260], [680, 280], [720, 250], [760, 290]] },
            { "type": "arrow", "id": "own", "from": "n", "to": "n" },
        ] }),
    );
    assert_eq!(v["ids"], json!(["ab", "f", "a", "b", "t", "l", "n", "d", "own"]));
    assert_eq!(a.get("a").frame_id.as_deref(), Some("f"));
    assert_eq!(a.get("ab").frame_id.as_deref(), Some("f"));
    assert_eq!(a.get("t").frame_id, None);
    assert!(!a.get("a").group_ids.is_empty() && a.get("a").group_ids == a.get("b").group_ids);
    assert!(a.get("ab").is_elbow());
    assert!(a.app.ed.selected.is_empty(), "the selection is the user's");
    a.picture("elements");

    let seen = a.ok("get_drawing", json!({}));
    let find = |id: &str| seen["elements"].as_array().unwrap().iter().find(|e| e["id"] == id).unwrap().clone();
    assert_eq!(seen["elements"].as_array().unwrap().len(), 9, "labels belong to their shapes");
    assert_eq!((&find("ab")["from"], &find("ab")["to"], &find("ab")["text"]), (&json!("a"), &json!("b"), &json!("asks")));
    assert_eq!(find("f")["text"], "Services");
    assert_eq!(a.get("f").name.as_deref(), Some("Services"));
    assert_eq!(find("n")["type"], "sticky_note");

    // an arrow follows what it's attached to
    let end = shape::scene_bounds(a.get("ab")).x2;
    a.ok("update_elements", json!({ "elements": [
        { "id": "b", "x": 430, "text": "Database", "background_color": "#ffec99" },
        { "id": "t", "text": "Changed" },
    ] }));
    assert!((shape::scene_bounds(a.get("ab")).x2 - end - 50.0).abs() < 2.0);
    let label = a.get("b").bound_text_id().unwrap().to_string();
    assert_eq!(a.get(&label).source_text(), "Database");
    assert_eq!(a.get("t").source_text(), "Changed");

    a.fails("update_elements", json!({ "elements": [{ "id": "a", "x": 5 }, { "id": "nope", "x": 5 }] }), "no element \"nope\"");
    a.fails("add_elements", json!({ "elements": [{ "type": "rectangle", "id": "a", "x": 0, "y": 0 }] }), "already");
    a.fails("add_elements", json!({ "elements": [{ "type": "arrow", "from": "a", "to": "l" }] }), "can't attach");
    a.fails("add_elements", json!({ "elements": [{ "type": "circle", "x": 0, "y": 0 }] }), "isn't a type");
    a.fails("add_elements", json!({ "elements": [{ "type": "rectangle", "x": 1e300, "y": 0 }] }), "number");
    a.fails("delete_elements", json!({ "ids": ["a", "nope"] }), "no element");

    a.ok("delete_elements", json!({ "ids": ["b"] }));
    assert!(a.app.ed.get("b").is_none() && a.app.ed.get(&label).is_none());
    assert!(a.get("ab").end_binding.is_none());
    a.ok("undo", json!({}));
    assert!(a.app.ed.get("b").is_some());
    // not what the user did
    a.fails("undo", json!({}), "nothing of yours");
    a.app.ed.edit("a", |e| e.locked = true);
    a.fails("update_elements", json!({ "elements": [{ "id": "a", "x": 5 }] }), "locked");
    a.fails("delete_elements", json!({ "ids": ["a"] }), "locked");
}

#[test]
fn files() {
    let dir = std::env::temp_dir().join(format!("excalidraw-rs-agent-{}", new_id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("a.excalidraw");
    let mut a = Agent::new();
    a.ok("add_elements", json!({ "elements": [{ "type": "rectangle", "id": "r", "x": 0, "y": 0 }] }));
    a.fails("save_drawing", json!({}), "path is needed");
    a.fails("save_drawing", json!({ "path": "a.excalidraw" }), "full path");
    a.fails("save_drawing", json!({ "path": dir.join("a.exe") }), "Only .excalidraw");
    if cfg!(windows) {
        a.fails("open_drawing", json!({ "path": r"\\somewhere\share\a.excalidraw" }), "this computer");
    }
    std::fs::write(&file, "something else").unwrap();
    let broken = dir.join("broken.excalidraw");
    std::fs::write(&broken, "something else").unwrap();
    a.fails("save_drawing", json!({ "path": file }), "exists already");
    a.ok("save_drawing", json!({ "path": file, "overwrite": true }));
    // the user's drawings stay open
    a.ok("new_drawing", json!({}));
    assert!(a.app.ed.elements().is_empty());
    assert_eq!(a.ok("get_drawing", json!({}))["other_tabs"][0]["document"], "a");
    let v = a.ok("open_drawing", json!({ "path": file }));
    assert_eq!(v["elements"][0]["id"], "r");
    assert_eq!(a.app.tab_count(), 2);
    a.fails("open_drawing", json!({ "path": broken }), "Couldn't open");
    assert_eq!(a.app.tab_count(), 2);
    // to its own file without asking
    a.ok("update_elements", json!({ "elements": [{ "id": "r", "x": 9 }] }));
    a.ok("save_drawing", json!({}));
    assert!(!a.app.ed.is_dirty());
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn images() {
    let dir = std::env::temp_dir().join(format!("excalidraw-rs-images-{}", new_id()));
    std::fs::create_dir_all(&dir).unwrap();
    let [png, svg, broken, text, drawing] = ["a.png", "b.SVG", "broken.png", "a.txt", "a.excalidraw"].map(|n| dir.join(n));
    image::RgbaImage::from_pixel(1000, 500, image::Rgba([224, 49, 49, 255])).save(&png).unwrap();
    std::fs::write(&svg, r#"<svg xmlns="http://www.w3.org/2000/svg" width="80" height="40"><rect width="80" height="40" fill="blue"/></svg>"#).unwrap();
    std::fs::write(&broken, "something else").unwrap();
    std::fs::write(&text, "something else").unwrap();

    let mut a = Agent::new();
    a.ok("add_elements", json!({ "elements": [
        { "type": "arrow", "id": "to", "from": "box", "to": "large" },
        { "type": "rectangle", "id": "box", "x": -300, "y": 100, "text": "Photo" },
        { "type": "image", "id": "large", "x": 0, "y": 0, "path": png },
        { "type": "image", "id": "wide", "x": 0, "y": 300, "width": 200, "path": png, "angle": 90, "opacity": 50 },
        { "type": "image", "id": "high", "x": 300, "y": 300, "height": 200, "path": png, "rounded": true },
        { "type": "image", "id": "both", "x": 800, "y": 300, "width": 70, "height": 70, "path": png },
        { "type": "image", "id": "small", "x": 0, "y": 600, "path": svg },
    ] }));
    let size = |a: &Agent, id: &str| (a.get(id).width, a.get(id).height);
    assert_eq!(size(&a, "large"), (500.0, 250.0), "not larger than fits");
    assert_eq!(size(&a, "wide"), (200.0, 100.0));
    assert_eq!(size(&a, "high"), (400.0, 200.0));
    assert_eq!(size(&a, "both"), (70.0, 70.0));
    assert_eq!(size(&a, "small"), (80.0, 40.0), "a vector image has its own size");
    assert_eq!((a.get("large").x, a.get("large").y), (0.0, 0.0));
    assert_eq!((a.get("wide").opacity, a.get("wide").angle.to_degrees().round()), (50.0, 90.0));
    assert!(a.get("high").roundness.is_some() && a.get("large").roundness.is_none());
    assert_eq!(a.get("to").end_binding.as_ref().unwrap().element_id, "large");
    let seen = a.ok("get_drawing", json!({ "ids": ["large"] }));
    assert_eq!(seen["elements"][0]["type"], "image");

    // it's really in the picture
    let v = a.ok("view_drawing", json!({ "ids": ["large"] }));
    let seen = base64::engine::general_purpose::STANDARD.decode(v["image"].as_str().unwrap()).unwrap();
    let seen = image::load_from_memory(&seen).unwrap().into_rgba8();
    assert_eq!(seen.get_pixel(seen.width() / 2, seen.height() / 2).0, [224, 49, 49, 255]);
    a.picture("images");

    // and in the file
    a.ok("save_drawing", json!({ "path": drawing }));
    let saved = Scene::parse(&std::fs::read_to_string(&drawing).unwrap()).unwrap();
    assert_eq!(saved.files.len(), 5);
    assert_eq!(saved.files[a.get("large").file_id.as_ref().unwrap()].bytes().unwrap(), std::fs::read(&png).unwrap());

    let files = a.app.ed.scene.files.len();
    let one = |more: Value| {
        let mut v = json!({ "type": "image", "x": 0, "y": 0 });
        v.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        json!({ "elements": [v] })
    };
    a.fails("add_elements", one(json!({})), "needs a path or an svg");
    a.fails("add_elements", one(json!({ "path": "a.png" })), "full path");
    a.fails("add_elements", one(json!({ "path": dir.join("nope.png") })), "no file");
    a.fails("add_elements", one(json!({ "path": text })), "Only PNG");
    a.fails("add_elements", one(json!({ "path": broken })), "isn't an image");
    a.fails("add_elements", one(json!({ "path": png, "text": "Label" })), "can't have a text");
    a.fails("add_elements", one(json!({ "path": png, "type": "rectangle" })), "Only images");
    if cfg!(windows) {
        a.fails("add_elements", one(json!({ "path": r"\\somewhere\share\a.png" })), "this computer");
    }
    // all or nothing, also for what's in the files
    a.fails("add_elements", json!({ "elements": [{ "type": "image", "x": 0, "y": 0, "path": png }, { "type": "text", "x": 0, "y": 0 }] }), "needs a text");
    assert_eq!(a.app.ed.scene.files.len(), files);

    a.ok("undo", json!({}));
    assert!(a.app.ed.elements().is_empty());
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn pictures_as_code() {
    let mut a = Agent::new();
    let svg = |size: &str, inside: &str| format!(r#"<svg xmlns="http://www.w3.org/2000/svg" {size}>{inside}</svg>"#);
    let blue = svg(r#"width="80" height="40""#, r##"<rect width="80" height="40" fill="#0000ff"/>"##);
    a.ok("add_elements", json!({ "elements": [
        { "type": "image", "id": "logo", "x": 0, "y": 0, "width": 160, "svg": format!("\n  {blue}\n") },
        { "type": "rectangle", "id": "box", "x": -300, "y": 0, "text": "Shop" },
        { "type": "arrow", "id": "to", "from": "box", "to": "logo" },
        { "type": "image", "id": "own", "x": 0, "y": 200, "svg": blue },
    ] }));
    assert_eq!((a.get("logo").width, a.get("logo").height), (160.0, 80.0));
    assert_eq!((a.get("own").width, a.get("own").height), (80.0, 40.0));
    assert_eq!(a.get("to").end_binding.as_ref().unwrap().element_id, "logo");
    // it's kept in the drawing as it was sent
    let file = &a.app.ed.scene.files[a.get("logo").file_id.as_ref().unwrap()];
    assert_eq!((file.mime_type.as_str(), file.bytes().unwrap()), ("image/svg+xml", blue.clone().into_bytes()));
    let colour = |a: &mut Agent, id: &str| {
        let v = a.ok("view_drawing", json!({ "ids": [id] }));
        let seen = base64::engine::general_purpose::STANDARD.decode(v["image"].as_str().unwrap()).unwrap();
        let seen = image::load_from_memory(&seen).unwrap().into_rgba8();
        seen.get_pixel(seen.width() / 2, seen.height() / 2).0
    };
    assert_eq!(colour(&mut a, "logo"), [0, 0, 255, 255]);

    let (files, elements) = (a.app.ed.scene.files.len(), a.app.ed.elements().len());
    let one = |svg: &str| json!({ "elements": [{ "type": "image", "x": 0, "y": 0, "svg": svg }] });
    a.fails("add_elements", one("a logo"), "can't be read");
    a.fails("add_elements", one(""), "can't be read");
    a.fails("add_elements", one("<svg width='9' height='9'></svg>"), "xmlns");
    a.fails("add_elements", one(&blue.replace("/>", ">")), "can't be read");
    a.fails("add_elements", one(&svg("width='9' height='9'", &" ".repeat(1 << 20))), "larger than 1 MB");
    a.fails("add_elements", json!({ "elements": [{ "type": "image", "x": 0, "y": 0, "svg": blue, "path": "a.png" }] }), "not both");
    a.fails("add_elements", json!({ "elements": [{ "type": "rectangle", "x": 0, "y": 0, "svg": blue }] }), "Only images");
    assert_eq!((a.app.ed.scene.files.len(), a.app.ed.elements().len()), (files, elements));

    // other files aren't loaded, and scripts are left out
    let dir = std::env::temp_dir().join(format!("excalidraw-rs-svg-{}", new_id()));
    std::fs::create_dir_all(&dir).unwrap();
    let secret = dir.join("secret.png");
    image::RgbaImage::from_pixel(80, 40, image::Rgba([224, 49, 49, 255])).save(&secret).unwrap();
    for (i, href) in [secret.display().to_string(), format!("file:///{}", secret.display())].iter().enumerate() {
        let id = format!("outside{i}");
        let inside = format!(
            r##"<rect width="80" height="40" fill="#0000ff"/><script>alert(1)</script><image href="{href}" width="80" height="40"/>"##
        );
        let svg = svg(r#"width="80" height="40""#, &inside);
        a.ok("add_elements", json!({ "elements": [{ "type": "image", "id": id, "x": 0, "y": 400, "svg": svg }] }));
        assert_eq!(colour(&mut a, &id), [0, 0, 255, 255]);
    }
    std::fs::remove_dir_all(&dir).unwrap();

    // one that says it's enormous takes no more memory than others
    let huge = svg(r#"width="4000000" height="2000000""#, r##"<rect width="4000000" height="2000000" fill="#0000ff"/>"##);
    a.ok("add_elements", json!({ "elements": [{ "type": "image", "id": "huge", "x": 0, "y": 600, "svg": huge }] }));
    assert_eq!((a.get("huge").width, a.get("huge").height), (500.0, 250.0));
    let id = a.get("huge").file_id.clone().unwrap();
    assert_eq!(a.app.canvas.images.get(&id, &a.app.ed.scene.files).unwrap().width(), 2048);

    a.ok("undo", json!({}));
    assert!(a.app.ed.get("huge").is_none());
}

#[test]
fn protocol() {
    let mut a = Agent::new();
    let mut s = Server::new(|tool, args, client| {
        assert_eq!(client, "Claude");
        a.ask(tool, args.clone())
    });
    let mut say = |v: Value| s.handle(&v.to_string());
    let hello = json!({ "jsonrpc": "2.0", "id": 0, "method": "initialize", "params": {
        "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": { "name": "claude-ai", "version": "1" } } });
    let v = say(hello).unwrap();
    assert_eq!((&v["id"], &v["result"]["protocolVersion"]), (&json!(0), &json!("2025-06-18")));
    assert!(say(json!({ "jsonrpc": "2.0", "method": "notifications/initialized" })).is_none());
    let v = say(json!({ "jsonrpc": "2.0", "id": "x", "method": "tools/list" })).unwrap();
    let tools = v["result"]["tools"].as_array().unwrap();
    assert!(tools.iter().all(|t| t["inputSchema"]["type"] == "object"));
    assert!(tools.iter().any(|t| t["name"] == "export_drawing"));
    let mut call = |name: &str, args: Value| {
        say(json!({ "jsonrpc": "2.0", "id": 5, "method": "tools/call", "params": { "name": name, "arguments": args } })).unwrap()
    };
    assert!(call("create_diagram", login())["result"]["isError"].is_null());
    let v = call("view_drawing", json!({}));
    assert_eq!(v["result"]["content"][0]["mimeType"], "image/png");
    assert_eq!(call("delete_elements", json!({ "ids": ["nope"] }))["result"]["isError"], true);
    assert_eq!(call("format_disk", json!({}))["error"]["code"], -32602);
    assert_eq!(say(json!({ "jsonrpc": "2.0", "id": 6, "method": "resources/list" })).unwrap()["error"]["code"], -32601);
    assert_eq!(s.handle("{").unwrap()["error"]["code"], -32700);
}

#[test]
fn connection() {
    let dir = std::env::temp_dir().join(format!("excalidraw-rs-link-{}", new_id()));
    let ctx = egui::Context::default();
    let mut app = App::new(&ctx, Some(dir.clone()), None);
    let ask = |tool: &'static str, args: Value| {
        let dir = dir.clone();
        std::thread::spawn(move || link::ask(&dir, tool, &args, "Claude"))
    };
    let asked = ask("add_elements", json!({ "elements": [{ "type": "ellipse", "id": "e", "x": 0, "y": 0 }] }));
    while !asked.is_finished() {
        app.serve_agents(&ctx);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert_eq!(asked.join().unwrap().unwrap().unwrap()["ids"][0], "e");
    assert!(app.toast.as_ref().unwrap().0.starts_with("Claude changed the drawing"));

    // not in the middle of a presentation, though it may look
    app.ed.add(Element { width: 300.0, height: 200.0, ..Element::new(Kind::Frame) });
    app.ed.commit();
    app.present();
    let before = app.ed.elements().to_vec();
    for (tool, args, works) in [("delete_elements", json!({ "ids": ["e"] }), false), ("get_drawing", json!({}), true)] {
        let asked = ask(tool, args);
        while !asked.is_finished() {
            app.serve_agents(&ctx);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert_eq!(asked.join().unwrap().unwrap().is_ok(), works, "{tool}");
    }
    assert!(app.presented().is_some() && app.ed.elements() == before);
    app.stop_presenting();

    // without the key there's no answer
    use std::io::{Read, Write};
    let notice = std::fs::read_dir(dir.join("windows")).unwrap().next().unwrap().unwrap().path();
    let notice: Value = serde_json::from_str(&std::fs::read_to_string(notice).unwrap()).unwrap();
    let mut s = std::net::TcpStream::connect(("127.0.0.1", notice["port"].as_u64().unwrap() as u16)).unwrap();
    s.write_all(b"{\"key\":\"guess\",\"tool\":\"get_drawing\"}\n").unwrap();
    let mut got = String::new();
    let _ = s.read_to_string(&mut got);
    assert_eq!(got, "");

    // turned off, nobody gets in
    app.allow_agents(&ctx, false);
    assert!(ask("get_drawing", json!({})).join().unwrap().is_none());
    drop(app);
    std::fs::remove_dir_all(&dir).unwrap();
}

/// While no drawing is open, looking leaves the page there, and drawing starts one.
#[test]
fn drawing_from_the_home_page() {
    let mut a = Agent::new();
    assert!(a.app.at_home());
    let v = a.ok("get_drawing", json!({}));
    assert!(v["note"].as_str().unwrap().starts_with("No drawing is open") && v["other_tabs"].is_null());
    a.fails("add_elements", json!({ "elements": [{ "type": "ellipse", "x": "far" }] }), "x");
    a.fails("delete_elements", json!({ "ids": ["nope"] }), "nope");
    assert!(a.app.at_home());
    a.ok("add_elements", json!({ "elements": [{ "type": "ellipse", "id": "e", "x": 0, "y": 0 }] }));
    assert!(!a.app.at_home() && a.app.tab_count() == 1);
    assert!(a.ok("get_drawing", json!({}))["note"].is_null());
    a.ok("undo", json!({}));
    assert!(!a.app.at_home());

    let mut a = Agent::new();
    a.ok("new_drawing", json!({}));
    assert!(!a.app.at_home() && a.app.tab_count() == 1);
}

#[test]
fn exporting() {
    let dir = std::env::temp_dir().join(format!("excalidraw-rs-export-{}", new_id()));
    std::fs::create_dir_all(&dir).unwrap();
    let pdf = dir.join("slides.pdf");
    let pdf_upper = dir.join("ONE.PDF");
    let svg = dir.join("diagram.svg");
    let png = dir.join("diagram.png");
    let folder = dir.join("dir.pdf");
    std::fs::create_dir_all(&folder).unwrap();

    let mut a = Agent::new();
    a.fails("export_drawing", json!({ "path": pdf }), "empty");

    a.ok("add_elements", json!({ "elements": [
        { "type": "frame", "id": "f1", "x": 0, "y": 0, "width": 300, "height": 200, "text": "První" },
        { "type": "rectangle", "id": "a", "x": 40, "y": 40, "text": "Příliš žluťoučký kůň" },
        { "type": "frame", "id": "f2", "x": 400, "y": 0, "width": 300, "height": 200, "text": "Druhý" },
        { "type": "ellipse", "id": "b", "x": 440, "y": 40, "text": "Výstup" },
    ] }));

    // Multi-page PDF by default when frames exist
    let v = a.ok("export_drawing", json!({ "path": pdf }));
    assert_eq!((&v["format"], &v["pages"]), (&json!("pdf"), &json!(2)));
    let bytes = std::fs::read(&pdf).unwrap();
    assert!(bytes.starts_with(b"%PDF-"));
    assert!(String::from_utf8_lossy(&bytes).contains("/Count 2"));

    // Overwrite protection
    a.fails("export_drawing", json!({ "path": pdf }), "exists already");

    // Single-page A4 PDF overwriting existing file
    let v = a.ok("export_drawing", json!({
        "path": pdf,
        "overwrite": true,
        "each_frame": false,
        "paper": "a4",
        "background": false,
        "dark": true,
        "padding": 20,
    }));
    assert_eq!(v["pages"], json!(1));
    let bytes = std::fs::read(&pdf).unwrap();
    let text = String::from_utf8_lossy(&bytes);
    assert!(text.contains("/Count 1") && text.contains("/MediaBox [0 0 595.27559 841.88976]"));
    a.ok("export_drawing", json!({ "path": pdf, "overwrite": true, "paper": "a4", "landscape": true }));
    assert!(String::from_utf8_lossy(&std::fs::read(&pdf).unwrap()).contains("/MediaBox [0 0 841.88976 595.27559]"));

    // Subset export & uppercase extension
    let v = a.ok("export_drawing", json!({ "path": pdf_upper, "ids": ["a"] }));
    assert_eq!((&v["format"], &v["pages"]), (&json!("pdf"), &json!(1)));
    assert!(std::fs::read(&pdf_upper).unwrap().starts_with(b"%PDF-"));

    // SVG export with embedded drawing data
    let v = a.ok("export_drawing", json!({ "path": svg, "embed_scene": true }));
    assert_eq!(v["format"], json!("svg"));
    assert!(v["pages"].is_null());
    let svg_bytes = std::fs::read(&svg).unwrap();
    let svg_text = std::str::from_utf8(&svg_bytes).unwrap();
    assert!(svg_text.starts_with("<svg ") && svg_text.trim_end().ends_with("</svg>"));
    let embedded = excalidraw_rs::embed::drawing(&svg_bytes).unwrap();
    assert!(Scene::parse(&embedded).is_ok());

    // PNG export with scale and embedded drawing data
    let v = a.ok("export_drawing", json!({ "path": png, "scale": 1, "embed_scene": true }));
    assert_eq!(v["format"], json!("png"));
    let png_bytes = std::fs::read(&png).unwrap();
    let img = image::load_from_memory(&png_bytes).unwrap();
    assert!(img.width() > 0 && img.height() > 0);
    let embedded = excalidraw_rs::embed::drawing(&png_bytes).unwrap();
    assert!(Scene::parse(&embedded).is_ok());

    // an SVG has the size that's asked for
    let mut width = |scale: Value| {
        let v = a.ok("export_drawing", json!({ "path": svg, "overwrite": true, "scale": scale }));
        assert!(v["left_out"].is_null());
        let text = std::fs::read_to_string(&svg).unwrap();
        text.split(" width=\"").nth(1).unwrap().split('"').next().unwrap().parse::<f64>().unwrap()
    };
    let one = width(json!(1));
    assert!((width(json!(3)) - 3.0 * one).abs() < 0.1 && (width(Value::Null) - 2.0 * one).abs() < 0.1);

    // it's said when something isn't in a frame
    a.ok("add_elements", json!({ "elements": [{ "type": "rectangle", "id": "out", "x": 900, "y": 40, "text": "Venku" }] }));
    let v = a.ok("export_drawing", json!({ "path": pdf, "overwrite": true }));
    assert_eq!((&v["pages"], &v["left_out"]), (&json!(2), &json!(1)));
    let v = a.ok("export_drawing", json!({ "path": pdf, "overwrite": true, "each_frame": false }));
    assert!(v["left_out"].is_null() && v["note"].is_null());

    // Validation errors
    a.fails("export_drawing", json!({}), "path is missing");
    a.fails("export_drawing", json!({ "path": dir.join("none").join("a.png") }), "can't be written");
    a.fails("export_drawing", json!({ "path": "relative.pdf" }), "full path");
    a.fails("export_drawing", json!({ "path": dir.join("bad.docx") }), "Only .pdf, .pptx, .svg and .png");
    a.fails("export_drawing", json!({ "path": folder }), "folder");
    a.fails("export_drawing", json!({ "path": pdf, "overwrite": true, "embed_scene": true }), "can't include drawing data");
    a.fails("export_drawing", json!({ "path": pdf, "overwrite": true, "paper": "b5" }), "paper can't be");
    a.fails("export_drawing", json!({ "path": pdf, "overwrite": true, "padding": -1 }), "padding");
    a.fails("export_drawing", json!({ "path": png, "overwrite": true, "scale": 0 }), "scale");
    a.fails("export_drawing", json!({ "path": pdf, "overwrite": "yes" }), "true or false");
    a.fails("export_drawing", json!({ "path": pdf, "overwrite": true, "ids": ["nope"] }), "no element");
    if cfg!(windows) {
        a.fails("export_drawing", json!({ "path": r"\\somewhere\share\a.pdf" }), "this computer");
    }

    std::fs::remove_dir_all(&dir).unwrap();
}

fn listed(a: &mut Agent, id: &str) -> Value {
    a.ok("get_drawing", json!({ "ids": [id] }))["elements"][0].clone()
}

/// Each end of the arrow is next to the shape it's attached to, or at a point.
fn ends_at(a: &Agent, arrow: &str, near: [[f64; 2]; 2]) {
    let pts = excalidraw_rs::editor::global_points(a.get(arrow));
    for (p, q) in [pts[0], pts[pts.len() - 1]].iter().zip(near) {
        assert!((p[0] - q[0]).hypot(p[1] - q[1]) < 12.0, "{pts:?} instead of {near:?}");
    }
}

#[test]
fn slides_for_powerpoint() {
    let dir = std::env::temp_dir().join(format!("excalidraw-rs-slides-{}", new_id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("talk.PPTX");
    let mut a = Agent::new();
    a.fails("order_slides", json!({ "ids": ["one"] }), "no element");
    let slide = |id: &str, x: f64| json!([
        { "type": "frame", "id": id, "x": x, "y": 0, "width": 960, "height": 540, "text": format!("Slide {id}") },
        { "type": "text", "id": format!("{id} title"), "x": x + 40.0, "y": 40, "text": format!("Words of {id}") },
    ]);
    for (i, id) in ["one", "two", "three"].into_iter().enumerate() {
        a.ok("add_elements", json!({ "elements": slide(id, i as f64 * 1000.0) }));
    }
    assert_eq!(a.ok("get_drawing", json!({}))["slides"], json!(["one", "two", "three"]));

    let read = |name: &str| {
        let mut zip = zip::ZipArchive::new(std::fs::File::open(&file).unwrap()).unwrap();
        zip.by_name(name).ok().map(|f| std::io::read_to_string(f).unwrap_or_default())
    };
    let v = a.ok("export_drawing", json!({ "path": file }));
    assert_eq!((&v["format"], &v["slides"], &v["pages"], &v["left_out"]), (&json!("pptx"), &json!(3), &Value::Null, &Value::Null));
    assert!(read("ppt/slides/slide1.xml").unwrap().contains("<a:t>Words of one") && read("ppt/slides/slide4.xml").is_none());

    // one that's named goes first, the others follow
    assert_eq!(a.ok("order_slides", json!({ "ids": ["three"] }))["slides"], json!(["three", "one", "two"]));
    assert_eq!(a.ok("order_slides", json!({ "ids": ["two", "three"] }))["slides"], json!(["two", "three", "one"]));
    a.ok("undo", json!({}));
    assert_eq!(a.ok("get_drawing", json!({}))["slides"], json!(["three", "one", "two"]));
    a.fails("order_slides", json!({ "ids": ["one title"] }), "isn't a frame");
    a.fails("order_slides", json!({ "ids": ["one", "one"] }), "twice");
    a.fails("order_slides", json!({ "ids": [] }), "empty");
    a.fails("order_slides", json!({}), "missing");

    a.fails("export_drawing", json!({ "path": file }), "exists already");
    a.fails("export_drawing", json!({ "path": file, "overwrite": true, "embed_scene": true }), "can't include");
    a.ok("add_elements", json!({ "elements": [{ "type": "rectangle", "id": "out", "x": 0, "y": 900 }] }));
    let v = a.ok("export_drawing", json!({ "path": file, "overwrite": true, "pictures": true }));
    assert_eq!((&v["slides"], &v["left_out"]), (&json!(3), &json!(1)));
    assert!(!read("ppt/slides/slide1.xml").unwrap().contains("<a:t>") && read("ppt/media/image3.png").is_some());
    let v = a.ok("export_drawing", json!({ "path": file, "overwrite": true, "each_frame": false }));
    assert_eq!((&v["slides"], &v["left_out"]), (&json!(1), &Value::Null));
    #[cfg(windows)]
    {
        // a file hidden in another one
        let hidden = format!("{}:hidden.pptx", dir.join("x.pptx").display());
        a.fails("export_drawing", json!({ "path": hidden }), "can't have a colon");
        assert!(!dir.join("x.pptx").exists());
        for name in ["CON.pptx", "nul.pptx", "Com1.x.pptx"] {
            a.fails("export_drawing", json!({ "path": dir.join(name) }), "keeps the name");
        }
        // PowerPoint doesn't let others replace what it has open
        use std::os::windows::fs::OpenOptionsExt;
        let held = std::fs::OpenOptions::new().read(true).share_mode(1).open(&file).unwrap();
        a.fails("export_drawing", json!({ "path": file, "overwrite": true }), "open in another program");
        drop(held);
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1, "nothing is left behind");
    }
    let v = a.ok("export_drawing", json!({ "path": file, "overwrite": true, "ids": ["two"] }));
    assert_eq!(v["slides"], json!(1));
    assert!(read("ppt/slides/slide1.xml").unwrap().contains("Words of two"));
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn front_back_and_groups() {
    let mut a = Agent::new();
    a.ok("add_elements", json!({ "elements": [
        { "type": "rectangle", "id": "a", "x": 0, "y": 0, "text": "A" },
        { "type": "rectangle", "id": "b", "x": 40, "y": 20, "text": "B" },
        { "type": "rectangle", "id": "c", "x": 80, "y": 40, "text": "C" },
        { "type": "rectangle", "id": "d", "x": 400, "y": 40 },
    ] }));
    let order = |a: &mut Agent, ids: Value, to: &str| {
        a.ok("order_elements", json!({ "ids": ids, "to": to }))["back_to_front"].as_array().unwrap().iter().map(|v| v.as_str().unwrap()).collect::<String>()
    };
    assert_eq!(order(&mut a, json!(["a"]), "front"), "bcda");
    assert_eq!(order(&mut a, json!(["d"]), "back"), "dbca");
    assert_eq!(order(&mut a, json!(["d"]), "forward"), "bdca");
    assert_eq!(order(&mut a, json!(["c", "a"]), "backward"), "bcad");
    let label = a.get("a").bound_text_id().unwrap().to_string();
    let at = |a: &Agent, id: &str| a.app.ed.elements().iter().position(|e| e.id == id).unwrap();
    assert_eq!(at(&a, &label), at(&a, "a") + 1, "its text goes along");
    // a label stands for its shape
    assert_eq!(order(&mut a, json!([label]), "back"), "abcd");
    a.ok("undo", json!({}));
    assert_eq!(at(&a, "b"), 0);
    a.fails("order_elements", json!({ "ids": ["a"], "to": "top" }), "to can't be");
    a.fails("order_elements", json!({ "ids": ["a"] }), "to is missing");
    a.fails("order_elements", json!({ "ids": [], "to": "front" }), "empty");
    a.fails("order_elements", json!({ "ids": ["x"], "to": "front" }), "no element");

    // the user has one of them selected
    a.app.ed.selected = ["a".to_string()].into();
    assert_eq!(a.ok("group_elements", json!({ "ids": ["a", "b"] }))["grouped"], json!(["a", "b"]));
    assert_eq!(a.app.ed.selected, ["a".to_string(), "b".to_string()].into());
    assert!(a.get(&label).group_ids == a.get("a").group_ids && a.get("a").group_ids == a.get("b").group_ids);
    a.fails("group_elements", json!({ "ids": ["a", "b"] }), "one group already");
    a.fails("group_elements", json!({ "ids": ["c"] }), "At least two");
    // a group in a group, named by one of its elements
    assert_eq!(a.ok("group_elements", json!({ "ids": ["b", "c"] }))["grouped"], json!(["a", "b", "c"]));
    assert_eq!((a.get("a").group_ids.len(), a.get("c").group_ids.len()), (2, 1));
    assert_eq!(a.ok("ungroup_elements", json!({ "ids": ["c"] }))["ungrouped"], json!(["a", "b", "c"]));
    assert_eq!((a.get("a").group_ids.len(), a.get("c").group_ids.len()), (1, 0));
    a.ok("ungroup_elements", json!({ "ids": ["a"] }));
    a.fails("ungroup_elements", json!({ "ids": ["a", "d"] }), "None of these");
    a.ok("undo", json!({}));
    assert_eq!(a.get("b").group_ids.len(), 1);

    a.app.ed.edit("b", |e| e.locked = true);
    a.fails("order_elements", json!({ "ids": ["b"], "to": "front" }), "locked");
    a.fails("group_elements", json!({ "ids": ["a", "c"] }), "locked");
    a.fails("ungroup_elements", json!({ "ids": ["a"] }), "locked");
}

#[test]
fn links() {
    let mut a = Agent::new();
    a.ok("add_elements", json!({ "elements": [
        { "type": "rectangle", "id": "a", "x": 0, "y": 0, "text": "Shop", "link": "example.com/shop" },
        { "type": "text", "id": "t", "x": 0, "y": 200, "text": "Write to us", "link": "someone@example.com" },
        { "type": "line", "id": "l", "points": [[0, 300], [100, 300]] },
    ] }));
    assert_eq!(listed(&mut a, "a")["link"], "https://example.com/shop");
    assert_eq!(listed(&mut a, "t")["link"], "mailto:someone@example.com");
    let v = a.ok("create_diagram", json!({ "nodes": [{ "id": "home", "label": "Home", "link": "https://example.com" }, { "id": "b", "label": "B" }] }));
    assert_eq!(v["node_ids"]["home"], "home");
    assert_eq!(listed(&mut a, "home")["link"], "https://example.com");
    assert!(listed(&mut a, "b")["link"].is_null());

    a.ok("update_elements", json!({ "elements": [{ "id": "a", "link": "" }, { "id": "l", "link": "http://localhost:3000" }] }));
    assert!(a.get("a").link.is_none() && a.get("l").link.as_deref() == Some("http://localhost:3000"));
    // nothing that starts a program or opens a file
    for bad in ["javascript:alert(1)", "file:///C:/Windows/System32/calc.exe", "C:\\Windows\\System32\\calc.exe", "a note", "https://example.com/a b",
        "\\\\server\\share\\x.exe", "https://", "mailto:"] {
        a.fails("update_elements", json!({ "elements": [{ "id": "a", "link": bad }] }), "isn't a web or email address");
        a.fails("add_elements", json!({ "elements": [{ "type": "ellipse", "x": 0, "y": 0, "link": bad }] }), "isn't a web or email address");
    }
}

#[test]
fn arrows_and_lines_get_another_shape() {
    let mut a = Agent::new();
    a.ok("add_elements", json!({ "elements": [
        { "type": "rectangle", "id": "a", "x": 0, "y": 0, "width": 100, "height": 60 },
        { "type": "rectangle", "id": "b", "x": 300, "y": 0, "width": 100, "height": 60 },
        { "type": "rectangle", "id": "c", "x": 0, "y": 300, "width": 100, "height": 60 },
        { "type": "arrow", "id": "x", "from": "a", "to": "b", "text": "asks", "stroke_color": "#e03131", "stroke_style": "dashed" },
        { "type": "line", "id": "l", "points": [[600, 0], [700, 0]] },
        { "type": "freedraw", "id": "d", "points": [[600, 200], [640, 240], [700, 200]] },
    ] }));
    let update = |a: &mut Agent, v: Value| a.ok("update_elements", json!({ "elements": [v] }));
    let bound = |a: &Agent, id: &str| a.get(id).bound_elements.iter().flatten().any(|b| b.id == "x");
    ends_at(&a, "x", [[100.0, 30.0], [300.0, 30.0]]);

    // around something, with both ends where they were
    update(&mut a, json!({ "id": "x", "points": [[50, 30], [200, -150], [350, 30]] }));
    let v = listed(&mut a, "x");
    assert_eq!((v["points"].as_array().unwrap().len(), &v["points"][1]), (3, &json!([200, -150])));
    assert_eq!((&v["from"], &v["to"], &v["text"]), (&json!("a"), &json!("b"), &json!("asks")));

    // to another shape
    update(&mut a, json!({ "id": "x", "to": "c" }));
    ends_at(&a, "x", [[50.0, 60.0], [50.0, 300.0]]);
    assert!(bound(&a, "a") && !bound(&a, "b") && bound(&a, "c"));
    let e = a.get("x");
    assert_eq!((&*e.stroke_color, &*e.stroke_style, e.points.len()), ("#e03131", "dashed", 2));
    let label = a.get(e.bound_text_id().unwrap());
    assert!((label.y + label.height / 2.0 - 180.0).abs() < 15.0, "the label is in the middle of it");

    // other forms
    update(&mut a, json!({ "id": "x", "arrow_type": "elbow", "to": "b" }));
    assert!(a.get("x").is_elbow() && listed(&mut a, "x")["arrow_type"] == "elbow");
    ends_at(&a, "x", [[100.0, 30.0], [300.0, 30.0]]);
    update(&mut a, json!({ "id": "x", "to": "c" }));
    ends_at(&a, "x", [[50.0, 60.0], [50.0, 300.0]]);
    // when its shapes were moved, it finds new sides if it's attached again
    a.ok("update_elements", json!({ "elements": [{ "id": "c", "x": 300, "y": 0 }, { "id": "b", "x": 0, "y": 300 }] }));
    update(&mut a, json!({ "id": "x", "from": "a", "to": "c" }));
    ends_at(&a, "x", [[100.0, 30.0], [300.0, 30.0]]);
    a.ok("update_elements", json!({ "elements": [{ "id": "c", "x": 0, "y": 300 }, { "id": "b", "x": 300, "y": 0 }] }));
    update(&mut a, json!({ "id": "x", "from": "a", "to": "c" }));
    ends_at(&a, "x", [[50.0, 60.0], [50.0, 300.0]]);
    update(&mut a, json!({ "id": "x", "arrow_type": "straight", "heads": "both" }));
    let e = a.get("x");
    assert!(!e.is_elbow() && e.roundness.is_none() && e.points.len() == 2 && e.start_arrowhead.is_some());

    // heads of another form stay, and the rest isn't touched
    a.app.ed.edit("x", |e| e.end_arrowhead = Some("triangle".into()));
    let pts = a.get("x").points.clone();
    update(&mut a, json!({ "id": "x", "heads": "end" }));
    let e = a.get("x");
    assert_eq!((e.start_arrowhead.as_deref(), e.end_arrowhead.as_deref(), &e.points), (None, Some("triangle"), &pts));

    // from a shape to itself and back
    update(&mut a, json!({ "id": "x", "to": "a" }));
    ends_at(&a, "x", [[100.0, 30.0], [50.0, 60.0]]);
    assert!(a.get("x").points.len() == 5 && !bound(&a, "c"));
    update(&mut a, json!({ "id": "x", "to": "b" }));
    ends_at(&a, "x", [[100.0, 30.0], [300.0, 30.0]]);

    // let go of
    update(&mut a, json!({ "id": "x", "from": "", "points": [[150, 200], [350, 30]] }));
    ends_at(&a, "x", [[150.0, 200.0], [315.0, 60.0]]);
    assert!(a.get("x").start_binding.is_none() && !bound(&a, "a") && bound(&a, "b"));

    update(&mut a, json!({ "id": "l", "points": [[600, 0], [700, 0], [650, 80], [600, 0]] }));
    assert_eq!((a.get("l").width, a.get("l").height, a.get("l").points.len()), (100.0, 80.0, 4));
    a.picture("reshaped");
    a.ok("undo", json!({}));
    // in a frame it's shown with what else is in there
    a.ok("add_elements", json!({ "elements": [{ "type": "frame", "id": "f", "x": 1000, "y": 0 }] }));
    a.ok("update_elements", json!({ "elements": [{ "id": "l", "points": [[1100, 100], [1200, 100]] }] }));
    assert_eq!(a.get("l").frame_id.as_deref(), Some("f"));
    assert_eq!(a.get("l").points.len(), 2);

    let mut no = |v: Value, with: &str| a.fails("update_elements", json!({ "elements": [v] }), with);
    no(json!({ "id": "l", "to": "a" }), "Only arrows have to");
    no(json!({ "id": "a", "points": [[0, 0], [5, 5]] }), "Only arrows and lines");
    no(json!({ "id": "d", "points": [[0, 0], [5, 5]] }), "Only arrows and lines");
    no(json!({ "id": "l", "points": [[5, 5]] }), "At least two");
    no(json!({ "id": "l", "points": [] }), "At least two");
    no(json!({ "id": "l", "points": [[5, 5], [5, 5]] }), "At least two");
    no(json!({ "id": "l", "points": [[5, 5], ["a", 5]] }), "isn't an [x, y] point");
    no(json!({ "id": "l", "points": [[5, 5], [9, 9]], "x": 4 }), "either points");
    no(json!({ "id": "l", "width": 50 }), "other points");
    no(json!({ "id": "x", "to": "nope" }), "no element");
    no(json!({ "id": "x", "to": "l" }), "can't attach");
    no(json!({ "id": "x", "arrow_type": "wavy" }), "arrow_type can't be");
    a.app.ed.edit("x", |e| e.locked = true);
    a.fails("update_elements", json!({ "elements": [{ "id": "x", "to": "c" }] }), "locked");
}

/// Exports a PowerPoint and an SVG file, and reads them as strictly as other programs do.
fn sound_files(a: &mut Agent, after: &str) {
    let dir = std::env::temp_dir().join(format!("excalidraw-rs-sound-{}", new_id()));
    std::fs::create_dir_all(&dir).unwrap();
    let frames = a.app.ed.elements().iter().any(|e| e.kind == Kind::Frame);
    let numbers = |xml: &str, name: &str| -> Vec<i64> {
        xml.split(&format!(" {name}=\"")).skip(1).filter_map(|s| s.split('"').next()?.parse().ok()).collect()
    };
    for pictures in [false, true] {
        let file = dir.join("a.pptx");
        a.ok("export_drawing", json!({ "path": file, "overwrite": true, "each_frame": frames, "pictures": pictures }));
        let mut zip = zip::ZipArchive::new(std::fs::File::open(&file).unwrap()).unwrap();
        for i in 0..zip.len() {
            let f = zip.by_index(i).unwrap();
            let name = f.name().unwrap().to_string();
            if name.ends_with(".xml") || name.ends_with(".rels") {
                let xml = std::io::read_to_string(f).unwrap();
                resvg::usvg::roxmltree::Document::parse(&xml).unwrap_or_else(|e| panic!("{after}: {name}: {e}"));
                let far = ["x", "y", "cx", "cy", "w", "h", "lIns", "tIns", "rIns", "bIns"].iter().flat_map(|n| numbers(&xml, n)).map(i64::abs).max();
                assert!(far.is_none_or(|n| n < 1 << 31), "{after}: {name} has a {far:?}");
                let lines = xml.split("<a:ln w=\"").skip(1).filter_map(|s| s.split('"').next()?.parse::<i64>().ok());
                assert!(lines.into_iter().all(|w| (0..=20_116_800).contains(&w)), "{after}: a line in {name} is too thick");
                assert!(numbers(&xml, "sz").iter().all(|s| (100..=400_000).contains(s)), "{after}: {name}");
            }
        }
    }
    let file = dir.join("a.svg");
    a.ok("export_drawing", json!({ "path": file }));
    let svg = std::fs::read_to_string(&file).unwrap();
    let options = resvg::usvg::roxmltree::ParsingOptions { allow_dtd: true, ..Default::default() };
    resvg::usvg::roxmltree::Document::parse_with_options(&svg, options).unwrap_or_else(|e| panic!("{after}: SVG: {e}"));
    std::fs::remove_dir_all(&dir).unwrap();
}

/// PowerPoint doesn't open a file with one wrong character or number in it.
#[test]
fn strange_slides_open_in_other_programs() {
    let mut a = Agent::new();
    let text = "a\u{0}b\u{1}c\u{8}d\u{b}e\u{1f}f\u{7f}g\u{fffe}h\u{ffff}i\u{2028}j ]]> </a:t> & \"'\t😀";
    a.ok("add_elements", json!({ "elements": [
        { "type": "frame", "id": "f", "x": 0, "y": 0, "width": 960, "height": 540, "text": text },
        { "type": "rectangle", "id": "r", "x": 40, "y": 40, "text": text, "link": "https://example.com/?a=\u{fffe}<b>&c=\"" },
        { "type": "text", "id": "t", "x": 400, "y": 40, "text": text },
    ] }));
    sound_files(&mut a, "strange texts");
    a.ok("add_elements", json!({ "elements": [
        { "type": "frame", "id": "tiny", "x": 5000, "y": 0, "width": 1, "height": 1 },
        { "type": "ellipse", "id": "giant", "x": 4000, "y": -1000, "width": 100000, "height": 100000, "text": "A" },
    ] }));
    a.ok("delete_elements", json!({ "ids": ["f"] }));
    sound_files(&mut a, "a tiny frame");
}

/// An arrow that was an elbow one stays at its shape when that gets much larger.
#[test]
fn an_elbow_arrow_made_straight_stays_at_its_shape() {
    let mut a = Agent::new();
    a.ok("add_elements", json!({ "elements": [
        { "type": "rectangle", "id": "thin", "x": 0, "y": 0, "width": 4, "height": 200 },
        { "type": "rectangle", "id": "far", "x": 600, "y": 0, "width": 100, "height": 200 },
        { "type": "arrow", "id": "x", "from": "thin", "to": "far", "arrow_type": "elbow" },
    ] }));
    a.ok("update_elements", json!({ "elements": [{ "id": "x", "arrow_type": "straight" }] }));
    a.ok("update_elements", json!({ "elements": [{ "id": "thin", "width": 300 }] }));
    ends_at(&a, "x", [[300.0, 100.0], [600.0, 100.0]]);
}

/// Nor does it get lost at a shape that it touches already.
#[test]
fn an_arrow_doesnt_lose_its_length() {
    let mut a = Agent::new();
    a.ok("add_elements", json!({ "elements": [
        { "type": "rectangle", "id": "r", "x": 0, "y": 0, "width": 100, "height": 100 },
        { "type": "arrow", "id": "x", "from": "r", "to": "r" },
    ] }));
    a.ok("update_elements", json!({ "elements": [{ "id": "x", "from": "", "to": "" }] }));
    a.fails("update_elements", json!({ "elements": [{ "id": "x", "to": "r" }] }), "no length");
    assert!(a.get("x").end_binding.is_none());
    a.ok("update_elements", json!({ "elements": [{ "id": "x", "to": "r", "points": [[300, 50], [100, 50]] }] }));
    ends_at(&a, "x", [[300.0, 50.0], [100.0, 50.0]]);
}

/// A frame drawn around the label of an arrow doesn't take it from its arrow.
#[test]
fn a_frame_takes_no_label_alone() {
    let mut a = Agent::new();
    a.ok("add_elements", json!({ "elements": [{ "type": "arrow", "id": "x", "points": [[0, 0], [1000, 0]], "text": "in the middle" }] }));
    a.ok("add_elements", json!({ "elements": [{ "type": "frame", "id": "f", "x": 350, "y": -100, "width": 300, "height": 200 }] }));
    sound(&a, "a frame around a label");
    let label = a.get("x").bound_text_id().unwrap().to_string();
    assert_eq!(a.get(&label).frame_id, a.get("x").frame_id);
}

/// What has to be true of every drawing, whatever was done to it.
fn sound(a: &Agent, after: &str) {
    let els = a.app.ed.elements();
    let find = |id: &str| els.iter().find(|e| e.id == id);
    let ids: std::collections::HashSet<&str> = els.iter().map(|e| e.id.as_str()).collect();
    assert_eq!(ids.len(), els.len(), "{after}: every id is there once");
    for (i, e) in els.iter().enumerate() {
        let all = [e.x, e.y, e.width, e.height, e.angle];
        assert!(all.iter().chain(e.points.iter().flatten()).all(|n| n.is_finite()), "{after}: {} {all:?}", e.id);
        assert!(e.width >= 0.0 && e.height >= 0.0, "{after}: {} {all:?}", e.id);
        if let Some(f) = &e.frame_id {
            assert!(find(f).is_some_and(|f| f.kind == Kind::Frame), "{after}: the frame of {}", e.id);
        }
        if let Some(c) = &e.container_id {
            let c = find(c).unwrap_or_else(|| panic!("{after}: {} is on nothing", e.id));
            assert_eq!(c.bound_text_id(), Some(e.id.as_str()), "{after}");
            assert_eq!((&c.group_ids, &c.frame_id), (&e.group_ids, &e.frame_id), "{after}: {} and its label", c.id);
            assert_eq!(els[i - 1].id, c.id, "{after}: a label is right above its shape");
        }
        for b in e.bound_elements.iter().flatten() {
            let o = find(&b.id).unwrap_or_else(|| panic!("{after}: {} knows {}, which isn't there", e.id, b.id));
            let back = [&o.start_binding, &o.end_binding].into_iter().flatten().any(|b| b.element_id == e.id);
            assert!(back || o.container_id.as_ref() == Some(&e.id), "{after}: {} doesn't know {}", o.id, e.id);
        }
        if e.kind != Kind::Arrow {
            continue;
        }
        let pts = excalidraw_rs::editor::global_points(e);
        for (b, p) in [(&e.start_binding, pts[0]), (&e.end_binding, pts[pts.len() - 1])] {
            let Some(b) = b else { continue };
            let s = find(&b.element_id).unwrap_or_else(|| panic!("{after}: {} is attached to nothing", e.id));
            assert!(s.bound_elements.iter().flatten().any(|r| r.id == e.id), "{after}: {} doesn't know its arrow {}", s.id, e.id);
            let r = shape::scene_bounds(s);
            let off = [r.x1 - p[0], p[0] - r.x2, r.y1 - p[1], p[1] - r.y2].into_iter().fold(0.0, f64::max);
            assert!(off < 20.0, "{after}: {} ends {off} away from {}", e.id, s.id);
        }
    }
}

/// Many changes in no order at all. Each either works or changes nothing, and can be taken back.
#[test]
fn nothing_breaks_a_drawing() {
    let runs: u64 = std::env::var("RUNS").ok().and_then(|r| r.parse().ok()).unwrap_or(6);
    let first: u64 = std::env::var("FIRST").ok().and_then(|r| r.parse().ok()).unwrap_or(1);
    let mut done = std::collections::BTreeMap::<&str, (usize, usize)>::new();
    for seed in first..first + runs {
        let mut state = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
        let mut roll = move |n: u64| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state >> 11) % n
        };
        let mut a = Agent::new();
        a.ok("new_drawing", json!({}));
        for step in 0..250 {
            let ids: Vec<String> = a.app.ed.elements().iter().map(|e| e.id.clone()).collect();
            let mut some = |n: u64| -> Vec<String> {
                (0..=roll(n)).filter_map(|_| ids.get(roll(ids.len().max(1) as u64) as usize).cloned()).collect()
            };
            let (one, other, few) = (some(1).pop(), some(1).pop(), some(5));
            let mut one = one.unwrap_or("nobody".into());
            let other = if roll(8) == 0 { String::new() } else { other.unwrap_or("nobody".into()) };
            let mut at = || json!([roll(3000) as f64 - 1500.0, roll(3000) as f64 - 1500.0]);
            let (p, q, r) = (at(), at(), at());
            let kinds = ["rectangle", "ellipse", "diamond", "text", "sticky_note", "frame", "arrow", "line", "freedraw"];
            let kind = kinds[roll(kinds.len() as u64) as usize];
            let form = ["straight", "curved", "elbow"][roll(3) as usize];
            let heads = ["end", "start", "both", "none"][roll(4) as usize];
            let text = ["", "yes", "A longer text that needs more than one line", "سلام world", "😀 & <b>\u{1}\u{fffe}"][roll(5) as usize];
            let (tool, args) = match roll(16) {
                0..=3 => ("add_elements", match kind {
                    "arrow" if roll(3) > 0 => json!({ "elements": [{ "type": kind, "from": one, "to": other, "arrow_type": form, "text": text }] }),
                    "arrow" => json!({ "elements": [{ "type": kind, "points": [p, q, r], "arrow_type": form, "heads": heads }] }),
                    "line" | "freedraw" => json!({ "elements": [{ "type": kind, "points": [p, q, r] }] }),
                    _ => json!({ "elements": [{ "type": kind, "x": p[0], "y": p[1], "text": if kind == "text" { "Words" } else { text },
                        "angle": if kind != "frame" && roll(4) == 0 { json!(roll(360)) } else { Value::Null } }] }),
                }),
                4 => ("order_elements", json!({ "ids": few, "to": (["front", "back", "forward", "backward"][roll(4) as usize]) })),
                5 => ("group_elements", json!({ "ids": few })),
                6 => ("ungroup_elements", json!({ "ids": few })),
                7 => ("order_slides", json!({ "ids": few })),
                8 => ("delete_elements", json!({ "ids": [one] })),
                9 => ("update_elements", json!({ "elements": [{ "id": one, "x": p[0], "y": p[1] }] })),
                10 => ("update_elements", json!({ "elements": [{ "id": one, "to": other, "arrow_type": form }] })),
                11 => ("update_elements", json!({ "elements": [{ "id": one, "from": other, "heads": heads }] })),
                12 => ("update_elements", json!({ "elements": [{ "id": one, "points": [p, q, r] }] })),
                13 => ("update_elements", json!({ "elements": [{ "id": one, "from": other, "to": few.first(), "points": [p, q, r] }] })),
                14 => ("update_elements", json!({ "elements": [{ "id": one, "text": text, "link": "example.com" }] })),
                _ => ("update_elements", json!({ "elements": [{ "id": one, "width": roll(400), "height": roll(400) }] })),
            };
            // mostly with what each is for
            let mut args = args;
            let of = |kinds: &[Kind]| -> Vec<String> {
                a.app.ed.elements().iter().filter(|e| kinds.contains(&e.kind)).map(|e| e.id.clone()).collect()
            };
            let (arrows, mut frames) = (of(&[Kind::Arrow, Kind::Line]), of(&[Kind::Frame]));
            let reshapes = ["points", "from", "to"].iter().any(|k| !args["elements"][0][*k].is_null());
            if tool == "update_elements" && reshapes && !arrows.is_empty() && roll(6) > 0 {
                one = arrows[roll(arrows.len() as u64) as usize].clone();
                args["elements"][0]["id"] = json!(one);
            }
            if tool == "order_slides" && roll(6) > 0 {
                for i in (1..frames.len()).rev() {
                    frames.swap(i, roll(i as u64 + 1) as usize);
                }
                frames.truncate(roll(6) as usize + 1);
                args = json!({ "ids": frames });
            }
            let what = format!("seed {seed}, step {step}: {tool} {args}");
            let mut asked = args["ids"].as_array().cloned().unwrap_or_default();
            let mut seen = std::collections::HashSet::new();
            asked.retain(|id| seen.insert(id.clone()));
            let before = a.app.ed.scene.elements.clone();
            let worked = a.ask(tool, args).is_ok();
            let n = done.entry(tool).or_default();
            if worked { n.0 += 1 } else { n.1 += 1 }
            sound(&a, &what);
            let same = |x: &[std::sync::Arc<Element>], y: &[std::sync::Arc<Element>]| excalidraw_rs::editor::same_elements(x, y);
            if !worked {
                assert!(same(&before, a.app.ed.elements()), "{what} failed but changed something");
                continue;
            }
            if tool == "order_slides" {
                let now = a.ok("get_drawing", json!({}))["slides"].clone();
                assert_eq!(now.as_array().unwrap()[..asked.len()], asked, "{what}");
            }
            if roll(4) == 0 && !same(&before, a.app.ed.elements()) {
                a.ok("undo", json!({}));
                sound(&a, &format!("{what}, taken back"));
                assert!(same(&before, a.app.ed.elements()), "{what}, taken back, but not as it was");
            }
        }
        if !a.app.ed.elements().is_empty() {
            sound_files(&mut a, &format!("seed {seed}"));
        }
        let again = Scene::parse(&a.app.ed.scene.to_file()).unwrap();
        assert_eq!(again.elements.len(), a.app.ed.elements().len(), "seed {seed}: the file has everything");
    }
    println!("{done:?}");
    assert!(first > 1 || done.values().all(|n| n.0 > 5), "all of them worked sometimes: {done:?}");
}
