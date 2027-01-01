//! What AI apps can do with the drawing: the tools offered by `mcp.rs`, run in the window.

use crate::keys::Action;
use crate::lang::{fill, fill_plain, plain, visual};
use crate::app::{App, Dialog};
use crate::canvas::Gesture;
use crate::color;
use crate::editor::*;
use crate::embed;
use crate::export;
use crate::geom::*;
use crate::hyperlink::{can_open, completed};
use crate::layout::{Direction, Plan, layered};
use crate::link::PATIENCE;
use crate::model::*;
use crate::pdf;
use crate::pptx;
use crate::present;
use crate::raster::{self, Images};
use crate::shape;
use crate::text;
use base64::Engine;
use egui::Context;
use serde_json::{Map, Value, json};
use std::path::{Component, Path, PathBuf, Prefix};
use std::sync::Arc;

/// The most elements to list or to add at a time.
const MANY: usize = 500;
/// The longest side of a picture for an AI to look at, in pixels.
const PICTURE: f64 = 1400.0;
/// The longest side of an added image, unless a size is given.
const IMAGE: f64 = 500.0;
/// The longest code of an image that is sent as such.
const SVG: usize = 1 << 20;

type Answer = Result<Value, String>;

// ------------------------------------------------------------------ the tools

pub const INSTRUCTIONS: &str = "Draws in Excalidraw RS, a hand-drawn style whiteboard app open on the user's screen; \
the user sees every change right away and can undo it. For flowcharts, architecture, processes, mind maps and other \
boxes with arrows, use create_diagram: it places everything itself. Use add_elements for anything else, with \
positions of your own: x grows to the right, y downwards, in pixels, and a box with a short label is about 160x70. \
It also adds images, from files on this computer or from SVG code of your own, for logos, icons and simple pictures. \
Look at the result with view_drawing and correct overlaps with update_elements, or order_elements if something is \
hidden behind something else. Call get_drawing first when the user \
refers to what's already there. The user's own work is in the same drawing, so only change or delete what they asked for. \
Several drawings can be open in tabs; all of this is about the one in front. \
Use export_drawing to make a PDF, PowerPoint, SVG or PNG file of it when the user asks for one. For a presentation, draw \
each slide in a frame of its own, all of the same size such as 960x540, with nothing outside of them; each becomes a \
slide or page, and order_slides sets their order.";

fn style_properties() -> Map<String, Value> {
    let v = json!({
        "stroke_color": { "type": "string", "description": "Outline or text colour as hex, e.g. #1e1e1e (default), #e03131, #2f9e44, #1971c2, #f08c00" },
        "background_color": { "type": "string", "description": "Fill colour as hex or \"transparent\", e.g. #ffc9c9, #b2f2bb, #a5d8ff, #ffec99, #d0bfff" },
        "fill_style": { "type": "string", "enum": ["solid", "hachure", "cross-hatch"] },
        "stroke_width": { "type": "string", "enum": ["thin", "medium", "bold"] },
        "stroke_style": { "type": "string", "enum": ["solid", "dashed", "dotted"] },
        "roughness": { "type": "string", "enum": ["architect", "artist", "cartoonist"], "description": "How sketchy: architect is clean, artist is the default" },
        "opacity": { "type": "number", "minimum": 0, "maximum": 100 },
        "font_size": { "type": "number", "description": "16, 20 (default), 28 or 36, or any other size" },
        "font": { "type": "string", "enum": ["hand-drawn", "normal", "code"] },
        "text_align": { "type": "string", "enum": ["left", "center", "right"] },
    });
    v.as_object().expect("an object").clone()
}

fn schema(properties: Value, required: &[&str]) -> Value {
    json!({ "type": "object", "properties": properties, "required": required, "additionalProperties": false })
}

/// The tools, as MCP describes them.
pub fn tools() -> Value {
    let id_list = json!({ "type": "array", "items": { "type": "string" } });
    let link = json!({ "type": "string", "description": "A web or email address that a click on it opens. An empty text removes it" });
    let points = json!({ "type": "array", "items": { "type": "array", "items": { "type": "number" }, "minItems": 2, "maxItems": 2 },
        "description": "For arrows, lines and freehand: absolute [x, y] positions" });
    let new_points = json!({ "type": "array", "items": points["items"], "minItems": 2,
        "description": "For arrows and lines: all of its new absolute [x, y] positions, instead of x and y. Attached ends stay attached, and an elbow arrow finds its own way between its ends" });
    let arrow_types = json!({ "type": "string", "enum": ["straight", "curved", "elbow"] });
    let heads = json!({ "type": "string", "enum": ["end", "start", "both", "none"] });
    let place = json!({
        "x": { "type": "number", "description": "Left edge" }, "y": { "type": "number", "description": "Top edge" },
        "width": { "type": "number" }, "height": { "type": "number" },
        "angle": { "type": "number", "description": "Degrees, clockwise" },
        "text": { "type": "string", "description": "The text, a shape's or arrow's label, or a frame's name" },
    });
    let with = |more: Value| {
        let mut all = place.as_object().expect("an object").clone();
        all.extend(style_properties());
        all.extend(more.as_object().expect("an object").clone());
        all
    };
    let element = schema(
        Value::Object(with(json!({
            "type": { "type": "string", "enum": ["rectangle", "diamond", "ellipse", "text", "arrow", "line", "freedraw", "sticky_note", "frame", "image"] },
            "id": { "type": "string", "description": "A name of your choice, to connect arrows to it or change it later" },
            "from": { "type": "string", "description": "For arrows: the id of the shape it starts at. It stays attached" },
            "to": { "type": "string", "description": "For arrows: the id of the shape it points to" },
            "points": points,
            "link": link,
            "path": { "type": "string", "description": "For images: the full path of a PNG, JPEG, GIF, WebP, BMP or SVG file. With only a width or a height the image keeps its proportions, and with neither it's at most 500 large" },
            "svg": { "type": "string", "description": "For images, instead of a path: the picture itself as SVG code, at most 1 MB. It needs xmlns=\"http://www.w3.org/2000/svg\", a width and a height, which should be about as large as it's shown to look sharp. It can't load anything from elsewhere" },
            "arrow_type": arrow_types,
            "heads": heads,
            "rounded": { "type": "boolean", "description": "Rounded corners, the default except for images" },
            "group": { "type": "string", "description": "Elements with the same name here are grouped" },
        }))),
        &["type"],
    );
    let change = schema(Value::Object(with(json!({
            "id": { "type": "string" },
            "points": new_points,
            "from": { "type": "string", "description": "For arrows: the id of another shape to start at, or an empty text to let go of the one it's attached to" },
            "to": { "type": "string", "description": "For arrows: the id of another shape to point to, or an empty text to let go of it. The arrow goes straight there unless points are given. An elbow arrow keeps its sides when its shapes are moved; give from and to again to have it choose new ones" },
            "arrow_type": arrow_types,
            "heads": heads,
            "link": link,
        }))), &["id"]);
    let tool = |name: &str, title: &str, description: &str, input: Value, reads: bool, destroys: bool| {
        json!({ "name": name, "title": title, "description": description, "inputSchema": input,
            "annotations": { "title": title, "readOnlyHint": reads, "destructiveHint": destroys, "openWorldHint": false } })
    };
    json!([
        tool("get_drawing", "Read the drawing",
            "Lists what's in the open drawing, from the back to the front: ids, types, positions, texts, colours, links and what arrows connect. Also what the user has selected, and the order of the slides if there are frames.",
            schema(json!({ "ids": id_list }), &[]), true, false),
        tool("view_drawing", "Look at the drawing",
            "Gives a picture of the drawing, or of some of its elements. Use it to check how something you drew looks.",
            schema(json!({ "ids": id_list }), &[]), true, false),
        tool("create_diagram", "Draw a diagram",
            "Draws a diagram of nodes and the arrows between them, and arranges it by itself. It goes next to what's already there unless x and y are given.",
            schema(json!({
                "title": { "type": "string" },
                "direction": { "type": "string", "enum": ["down", "right", "up", "left"], "description": "Where arrows lead; down is the default" },
                "nodes": { "type": "array", "minItems": 1, "items": schema(json!({
                    "id": { "type": "string" },
                    "label": { "type": "string" },
                    "shape": { "type": "string", "enum": ["rectangle", "diamond", "ellipse", "sticky_note", "text"], "description": "rectangle is the default; diamond suits decisions, ellipse start and end" },
                    "background_color": { "type": "string", "description": "Hex, e.g. #a5d8ff, #b2f2bb, #ffec99, #ffc9c9, #d0bfff" },
                    "stroke_color": { "type": "string" },
                    "link": link,
                }), &["id", "label"]) },
                "edges": { "type": "array", "items": schema(json!({
                    "from": { "type": "string" }, "to": { "type": "string" },
                    "label": { "type": "string" },
                    "stroke_style": { "type": "string", "enum": ["solid", "dashed", "dotted"] },
                    "stroke_color": { "type": "string" },
                    "heads": { "type": "string", "enum": ["end", "start", "both", "none"] },
                }), &["from", "to"]) },
                "x": { "type": "number" }, "y": { "type": "number" },
            }), &["nodes"]), false, false),
        tool("add_elements", "Add to the drawing",
            "Adds shapes, texts, arrows, lines, sticky notes, frames and images at positions you choose. Arrows with from and to attach to those shapes and need no positions. Shapes without a size fit their text.",
            schema(json!({ "elements": { "type": "array", "minItems": 1, "items": element } }), &["elements"]), false, false),
        tool("update_elements", "Change elements",
            "Moves, resizes, rewrites, restyles or links existing elements, and gives arrows and lines another course or other ends. Only what's given changes. Attached arrows follow.",
            schema(json!({ "elements": { "type": "array", "minItems": 1, "items": change } }), &["elements"]), false, true),
        tool("delete_elements", "Delete elements", "Deletes elements, with their labels.",
            schema(json!({ "ids": id_list }), &["ids"]), false, true),
        tool("order_elements", "Bring to front or send to back",
            "Changes what covers what. Labels, and what's in a frame, go along. All of them keep their order among each other.",
            schema(json!({ "ids": id_list, "to": { "type": "string", "enum": ["front", "back", "forward", "backward"],
                "description": "front is above everything, back is below everything, forward and backward are a single step" } }), &["ids", "to"]), false, true),
        tool("group_elements", "Group elements", "Makes elements one group, that the user selects and moves as one. Groups among them stay, inside of the new one.",
            schema(json!({ "ids": id_list }), &["ids"]), false, true),
        tool("ungroup_elements", "Ungroup elements", "Takes the groups apart that these elements are in. Only the outermost group, if it has others in it.",
            schema(json!({ "ids": id_list }), &["ids"]), false, true),
        tool("order_slides", "Order the slides",
            "Sets the order in which frames are presented and exported. Without it they go from top to bottom, those beside each other from left to right.",
            schema(json!({ "ids": { "type": "array", "items": { "type": "string" }, "description": "The ids of frames, the first slide first. Those left out follow in the order they had" } }), &["ids"]), false, true),
        tool("undo", "Undo", "Takes back the last change made with these tools, if the user hasn't changed anything since.",
            schema(json!({}), &[]), false, true),
        tool("new_drawing", "New drawing", "Starts an empty drawing in a new tab. The others stay open.",
            schema(json!({}), &[]), false, true),
        tool("open_drawing", "Open a drawing", "Opens an .excalidraw file in a new tab, or shows the tab it's open in. The others stay open.",
            schema(json!({ "path": { "type": "string", "description": "A full path" } }), &["path"]), false, false),
        tool("save_drawing", "Save the drawing", "Saves the drawing, to its own file or to another .excalidraw file. Only when the user asks for it.",
            schema(json!({
                "path": { "type": "string", "description": "A full path ending in .excalidraw. Needed when the drawing has no file yet" },
                "overwrite": { "type": "boolean", "description": "Replace a file that's already there. Only if the user agreed" },
            }), &[]), false, true),
        tool("export_drawing", "Export the drawing",
            "Exports the drawing, or some of its elements, to a PDF, PowerPoint, SVG or PNG file. The format is chosen from the file extension (.pdf, .pptx, .svg, .png). In a PowerPoint file each frame is a slide, with shapes and texts that can be edited there.",
            schema(json!({
                "path": { "type": "string", "description": "A full path ending in .pdf, .pptx, .svg or .png" },
                "overwrite": { "type": "boolean", "description": "Replace a file that's already there. Only if the user agreed" },
                "ids": id_list,
                "background": { "type": "boolean", "description": "Include the canvas background colour (default true)" },
                "dark": { "type": "boolean", "description": "Export in dark mode (default false)" },
                "padding": { "type": "number", "minimum": 0, "maximum": 500, "description": "Empty margin around the drawing in pixels (default 10)" },
                "scale": { "type": "number", "minimum": 0.25, "maximum": 8, "description": "For PNG and SVG: how many pixels there are for each one of the drawing (default 2)" },
                "paper": { "type": "string", "enum": ["as_drawn", "a3", "a4", "a5", "letter", "legal", "tabloid"], "description": "For PDF: page size; as_drawn (default) fits each page tightly to the content" },
                "landscape": { "type": "boolean", "description": "For PDF with a page size: pages are wider than high, which suits wide drawings (default false)" },
                "each_frame": { "type": "boolean", "description": "For PDF and PowerPoint: put each frame on its own page or slide when frames exist, without what's outside of them (default true; set false to put everything on one page)" },
                "pictures": { "type": "boolean", "description": "For PowerPoint: make each slide one picture that looks exactly like the drawing, but can't be edited (default false)" },
                "embed_scene": { "type": "boolean", "description": "For PNG and SVG: include editable drawing data inside the file (default false)" },
            }), &["path"]), false, true),
    ])
}

// --------------------------------------------------------------- the arguments

/// Says what's missing or unknown, rather than leaving it out silently.
fn check(v: &Value, schema: &Value, at: &str) -> Result<(), String> {
    let place = |s: String| if at.is_empty() { s } else { format!("{at}: {s}") };
    if let Some(known) = schema["properties"].as_object() {
        let empty = Map::new();
        let given = if v.is_null() && at.is_empty() { &empty } else { v.as_object().ok_or_else(|| place("this has to be an object".into()))? };
        if let Some(k) = given.keys().find(|k| !known.contains_key(*k)) {
            let names = known.keys().map(String::as_str).collect::<Vec<_>>().join(", ");
            return Err(place(format!("\"{k}\" isn't known here, only {names}")));
        }
        for r in schema["required"].as_array().into_iter().flatten().filter_map(Value::as_str) {
            if given.get(r).is_none_or(Value::is_null) {
                return Err(place(format!("{r} is missing")));
            }
        }
        for (k, inner) in given {
            check(inner, &known[k], &if at.is_empty() { k.clone() } else { format!("{at}.{k}") })?;
        }
    } else if schema["items"]["properties"].is_object() {
        for (i, inner) in v.as_array().into_iter().flatten().enumerate() {
            check(inner, &schema["items"], &format!("{at}[{i}]"))?;
        }
    }
    Ok(())
}

fn string<'a>(v: &'a Value, k: &str) -> Result<Option<&'a str>, String> {
    match &v[k] {
        Value::Null => Ok(None),
        Value::String(s) => Ok(Some(s)),
        other => Err(format!("{k} has to be a text, not {other}")),
    }
}

fn number(v: &Value, k: &str) -> Result<Option<f64>, String> {
    match &v[k] {
        Value::Null => Ok(None),
        n => match n.as_f64().filter(|n| n.abs() <= 1e6) {
            Some(n) => Ok(Some(n)),
            None => Err(format!("{k} has to be a number up to 1000000, not {n}")),
        },
    }
}

fn flag(v: &Value, k: &str) -> Result<Option<bool>, String> {
    match &v[k] {
        Value::Null => Ok(None),
        Value::Bool(b) => Ok(Some(*b)),
        other => Err(format!("{k} has to be true or false, not {other}")),
    }
}

fn choice<T: Copy>(v: &Value, k: &str, of: &[(&str, T)]) -> Result<Option<T>, String> {
    let Some(s) = string(v, k)? else { return Ok(None) };
    let names = || of.iter().map(|o| o.0).collect::<Vec<_>>().join(", ");
    of.iter().find(|o| o.0 == s).map(|o| Some(o.1)).ok_or_else(|| format!("{k} can't be \"{s}\", only {}", names()))
}

fn color_of(v: &Value, k: &str) -> Result<Option<String>, String> {
    match string(v, k)? {
        Some(c) if color::parse(c).is_none() => {
            Err(format!("{k}: \"{c}\" isn't a colour, use hex such as #a5d8ff"))
        }
        c => Ok(c.map(Into::into)),
    }
}

fn list<'a>(v: &'a Value, k: &str) -> Result<&'a [Value], String> {
    match &v[k] {
        Value::Null => Ok(&[]),
        Value::Array(a) if a.len() <= MANY => Ok(a),
        Value::Array(_) => Err(format!("{k}: at most {MANY} at a time")),
        _ => Err(format!("{k} has to be a list")),
    }
}

fn ids_of(ed: &Editor, v: &Value) -> Result<Ids, String> {
    let mut out = Ids::new();
    for id in list(v, "ids")? {
        let id = id.as_str().ok_or("ids have to be texts")?;
        ed.get(id).ok_or_else(|| missing(id))?;
        out.insert(id.into());
    }
    Ok(out)
}

/// The elements that are to be changed, not locked ones. A label counts as what it's on.
fn free_ids(ed: &Editor, v: &Value) -> Result<Ids, String> {
    let ids: Ids = ids_of(ed, v)?.into_iter().map(|i| ed.get(&i).and_then(|e| e.container_id.clone()).unwrap_or(i)).collect();
    if ids.is_empty() {
        return Err("ids is empty".into());
    }
    unlocked(ed, &ids)?;
    Ok(ids)
}

fn unlocked(ed: &Editor, ids: &Ids) -> Result<(), String> {
    match ids.iter().find(|i| ed.get(i).is_some_and(|e| e.locked)) {
        Some(l) => Err(format!("\"{l}\" is locked by the user")),
        None => Ok(()),
    }
}

fn missing(id: &str) -> String {
    format!("There's no element \"{id}\". get_drawing lists the ids")
}

const FONTS: [(&str, i64); 3] = [("hand-drawn", 5), ("normal", 6), ("code", 8)];
const ARROWS: [(&str, ArrowType); 3] = [("straight", ArrowType::Sharp), ("curved", ArrowType::Round), ("elbow", ArrowType::Elbow)];
const HEADS: [(&str, (bool, bool)); 4] =
    [("end", (false, true)), ("start", (true, false)), ("both", (true, true)), ("none", (false, false))];

/// Applies the colours and so on that are given.
fn restyle(e: &mut Element, v: &Value) -> Result<(), String> {
    if let Some(c) = color_of(v, "stroke_color")? {
        e.stroke_color = c;
    }
    if let Some(c) = color_of(v, "background_color")?.filter(|_| !e.is_text()) {
        e.background_color = c;
    }
    if let Some(s) = choice(v, "fill_style", &[("solid", "solid"), ("hachure", "hachure"), ("cross-hatch", "cross-hatch")])? {
        e.fill_style = s.into();
    }
    if let Some(w) = choice(v, "stroke_width", &[("thin", 0), ("medium", 1), ("bold", 2)])? {
        e.stroke_width = stroke_width(&e.kind, w);
    }
    if let Some(s) = choice(v, "stroke_style", &[("solid", "solid"), ("dashed", "dashed"), ("dotted", "dotted")])? {
        e.stroke_style = s.into();
    }
    if let Some(r) = choice(v, "roughness", &[("architect", 0.0), ("artist", 1.0), ("cartoonist", 2.0)])? {
        e.roughness = r;
    }
    if let Some(o) = number(v, "opacity")? {
        e.opacity = o.clamp(0.0, 100.0);
    }
    if e.is_text() {
        if let Some(s) = number(v, "font_size")? {
            e.set_font_size(s.clamp(4.0, 400.0));
        }
        if let Some(f) = choice(v, "font", &FONTS)? {
            e.font_family = Some(json!(f));
            e.line_height = Some(text::default_line_height(f));
        }
        if let Some(a) = choice(v, "text_align", &[("left", "left"), ("center", "center"), ("right", "right")])? {
            e.text_align = Some(a.into());
        }
    }
    Ok(())
}

/// The size of a shape that a text fits in without looking cramped.
pub fn size_for(kind: &Kind, label: &str, font: i64, size: f64) -> Pt {
    if *kind == Kind::StickyNote {
        return [200.0, 200.0];
    }
    let measure = |max: f64| text::measure(font, size, text::default_line_height(font), &text::wrap(font, size, label, max));
    // the box is a little wider than the text, and nothing more should fit on a line then
    let widths = (6..=11).rev().map(|n| n as f64 * size);
    let settled = widths.map(measure).find(|(w, _)| measure(w + 30.0).0 <= w + 1.0);
    let (w, h) = settled.unwrap_or_else(|| measure(size * 11.0));
    let (w, h) = match kind {
        Kind::Diamond => (w * 2.0 + 20.0, h * 2.0 + 20.0),
        Kind::Ellipse => (w * 1.42 + 24.0, h * 1.42 + 20.0),
        Kind::Text => return [w, h],
        _ => (w + 40.0, h + 30.0),
    };
    [(w / 10.0).ceil().max(12.0) * 10.0, (h / 10.0).ceil().max(6.0) * 10.0]
}

// ------------------------------------------------------------------- drawing

fn label(ed: &mut Editor, id: &str, s: &str, style: &Value) -> Result<(), String> {
    let old = ed.get(id).and_then(|e| e.bound_text_id()).map(String::from);
    if s.is_empty() {
        if let Some(t) = old {
            ed.delete(&Ids::from([t]));
        }
        return Ok(());
    }
    let t = ed.ensure_label(id).ok_or("Only shapes, arrows and sticky notes can have a label")?;
    let mut problem = Ok(());
    // the shape's colours aren't the label's
    let mut own = style.clone();
    if let Some(o) = own.as_object_mut() {
        ["stroke_color", "background_color", "opacity"].iter().for_each(|k| drop(o.remove(*k)));
    }
    ed.edit(&t, |e| problem = restyle(e, &own));
    problem?;
    ed.set_text(&t, s);
    Ok(())
}

/// The id for a new element: the one asked for, if it's free.
fn new_name(ed: &Editor, v: &Value) -> Result<Option<String>, String> {
    let Some(id) = string(v, "id")? else { return Ok(None) };
    if id.is_empty() || id.len() > 100 {
        return Err("An id needs 1 to 100 characters".into());
    }
    if ed.get(id).is_some() {
        return Err(format!("There's an element \"{id}\" already; use update_elements to change it, or another id"));
    }
    Ok(Some(id.into()))
}

fn points_of(v: &Value) -> Result<Vec<Pt>, String> {
    let point = |p: &Value| Some([p[0].as_f64()?, p[1].as_f64()?]).filter(|p| p.iter().all(|c| c.abs() <= 1e6));
    let all = match &v["points"] {
        Value::Null => return Ok(vec![]),
        Value::Array(a) if a.len() <= 5000 => a,
        _ => return Err("points has to be a list of at most 5000 [x, y] pairs".into()),
    };
    all.iter().map(|p| point(p).ok_or_else(|| format!("{p} isn't an [x, y] point"))).collect()
}

/// Whether an arrow can be attached to this.
fn holds_arrows(ed: &Editor, id: &str) -> Result<(), String> {
    let e = ed.get(id).ok_or_else(|| missing(id))?;
    if e.is_bindable() { Ok(()) } else { Err(format!("Arrows can't attach to \"{id}\"")) }
}

/// From a side of a shape to the one below, around the corner.
fn loop_around(e: &Element) -> Vec<Pt> {
    let b = shape::scene_bounds(e);
    let c = b.center();
    vec![[b.x2, c[1]], [b.x2 + 40.0, c[1]], [b.x2 + 40.0, b.y2 + 40.0], [c[0], b.y2 + 40.0], [c[0], b.y2]]
}

/// Only addresses that the app opens: not files or programs.
fn set_link(ed: &mut Editor, id: &str, v: &Value) -> Result<(), String> {
    let Some(s) = string(v, "link")? else { return Ok(()) };
    if ed.get(id).is_some_and(|e| e.is_embed()) {
        return Err("The address of an embedded web page can't be changed".into());
    }
    let link = completed(s);
    if !link.is_empty() && (!can_open(&link) || link.contains(|c: char| c.is_whitespace() || c.is_control())) {
        return Err(format!("\"{s}\" isn't a web or email address"));
    }
    ed.edit(id, |e| e.link = Some(link).filter(|l| !l.is_empty()));
    Ok(())
}

fn add_line(ed: &mut Editor, kind: Kind, v: &Value, bends: &[Pt]) -> Result<String, String> {
    let (from, to) = (string(v, "from")?, string(v, "to")?);
    if (from.is_some() || to.is_some()) && kind != Kind::Arrow {
        return Err("Only arrows can attach to shapes with from and to".into());
    }
    for id in [from, to].into_iter().flatten() {
        holds_arrows(ed, id)?;
    }
    let mut pts = points_of(v)?;
    let middle = |ed: &Editor, id: Option<&str>| id.and_then(|i| ed.get(i)).map(|e| shape::center(e));
    let start = middle(ed, from);
    let end = middle(ed, to);
    if let Some(own) = from.filter(|_| from == to).and_then(|id| ed.get(id)) {
        pts = loop_around(own);
    } else {
        // the ends given are those of the arrow; attached ones find their own place
        if pts.is_empty() {
            pts = [start.unwrap_or([0.0; 2]), end.unwrap_or([0.0; 2])].into();
            if start.is_none() || end.is_none() {
                match kind {
                    Kind::Arrow => return Err("An arrow needs points, or both from and to".into()),
                    _ => return Err("A line needs points".into()),
                }
            }
        }
        if let Some(p) = start {
            pts[0] = p;
        }
        if let (Some(p), Some(last)) = (end, pts.last_mut()) {
            *last = p;
        }
        let at = pts.len() - 1;
        pts.splice(at..at, bends.iter().copied());
    }
    if pts.len() < 2 || pts.iter().all(|p| *p == pts[0]) {
        return Err("At least two different points are needed".into());
    }
    let mut e = ed.new_element(kind.clone(), pts[0]);
    if let Some(id) = new_name(ed, v)? {
        e.id = id;
    }
    restyle(&mut e, v)?;
    if kind == Kind::Arrow {
        let t = choice(v, "arrow_type", &ARROWS)?.unwrap_or(ArrowType::Round);
        set_arrow_type(&mut e, t);
        let (s, t) = choice(v, "heads", &HEADS)?.unwrap_or((false, true));
        e.start_arrowhead = s.then(|| "arrow".into());
        e.end_arrowhead = t.then(|| "arrow".into());
    } else if v["rounded"] == false || kind == Kind::Line && v["rounded"].is_null() {
        e.roundness = None;
    }
    set_global_points(&mut e, &pts);
    let id = ed.add(e);
    if from.is_some() || to.is_some() {
        ed.connect(&id, from, to);
    }
    if let Some(s) = string(v, "text")?.filter(|s| !s.is_empty()) {
        if kind != Kind::Arrow {
            return Err("Lines can't have a text, add one next to it".into());
        }
        label(ed, &id, s, v)?;
    }
    Ok(id)
}

fn add_box(ed: &mut Editor, kind: Kind, v: &Value) -> Result<String, String> {
    let (Some(x), Some(y)) = (number(v, "x")?, number(v, "y")?) else {
        return Err("x and y are needed".into());
    };
    let s = string(v, "text")?.unwrap_or_default();
    let mut e = ed.new_element(kind.clone(), [x, y]);
    if let Some(id) = new_name(ed, v)? {
        e.id = id;
    }
    restyle(&mut e, v)?;
    let (width, height) = (number(v, "width")?, number(v, "height")?);
    if kind == Kind::Text {
        if s.trim().is_empty() {
            return Err("A text needs a text".into());
        }
        if let Some(w) = width {
            e.auto_resize = Some(false);
            e.width = w.max(10.0);
        } else {
            // so that x is the left side, however it's aligned
            e.width = text::measure(e.font(), e.size(), e.line_height(), s).0;
        }
        let id = ed.add(e);
        ed.set_text(&id, s);
        return Ok(id);
    }
    let font = choice(v, "font", &FONTS)?.unwrap_or(5);
    let size = number(v, "font_size")?.unwrap_or(20.0).clamp(4.0, 400.0);
    let fit = if kind == Kind::Frame { [500.0, 400.0] } else { size_for(&kind, s, font, size) };
    e.width = width.unwrap_or(fit[0]).max(1.0);
    e.height = height.unwrap_or(fit[1]).max(1.0);
    if v["rounded"] == false || matches!(kind, Kind::Diamond) && v["rounded"].is_null() {
        e.roundness = None;
    }
    match kind {
        Kind::StickyNote => drop(e.extra.insert("baseHeight".into(), json!(e.height))),
        Kind::Frame if !s.is_empty() => e.name = Some(s.into()),
        _ => {}
    }
    let id = ed.add(e);
    if kind != Kind::Frame && !s.is_empty() {
        label(ed, &id, s, v)?;
    }
    Ok(id)
}

/// An image from the disk, and what to say if it turns out not to be one.
fn image_file(path: &str) -> Result<(FileData, String), String> {
    let path = local_path(path)?;
    let mime = image_type(&path).ok_or("Only PNG, JPEG, GIF, WebP, BMP and SVG files can be added as images")?;
    if !path.is_file() {
        return Err(format!("There's no file {}", path.display()));
    }
    let bytes = std::fs::read(&path).map_err(|e| format!("{} can't be read: {e}", path.display()))?;
    Ok((FileData::from_bytes(mime, &bytes), format!("{} isn't an image that can be read", path.display())))
}

fn add_image(ed: &mut Editor, images: &Images, v: &Value) -> Result<String, String> {
    let (Some(x), Some(y)) = (number(v, "x")?, number(v, "y")?) else {
        return Err("x and y are needed".into());
    };
    if string(v, "text")?.is_some_and(|s| !s.is_empty()) {
        return Err("Images can't have a text, add one next to it".into());
    }
    let (file, unreadable) = match (string(v, "path")?, string(v, "svg")?) {
        (Some(_), Some(_)) => return Err("An image has either a path or an svg, not both".into()),
        (None, None) => return Err("An image needs a path or an svg".into()),
        (Some(path), None) => image_file(path)?,
        (None, Some(svg)) if svg.len() > SVG => return Err("This SVG is larger than 1 MB".into()),
        (None, Some(svg)) => {
            let help = "This SVG can't be read. It needs xmlns=\"http://www.w3.org/2000/svg\", a width and a height, and all tags closed";
            // it can be drawn here without, but not in a browser
            if !svg.contains("http://www.w3.org/2000/svg") {
                return Err(help.into());
            }
            (FileData::from_bytes("image/svg+xml", svg.trim().as_bytes()), help.into())
        }
    };
    let files = Files::from([(file.id.clone(), Arc::new(file))]);
    let (id, file) = files.first_key_value().expect("just put there");
    let size = images.get(id, &files).and_then(|_| images.natural_size(id, &files));
    let (w, h) = size.ok_or(unreadable)?;
    let mut e = ed.new_element(Kind::Image, [x, y]);
    if let Some(id) = new_name(ed, v)? {
        e.id = id;
    }
    restyle(&mut e, v)?;
    if v["rounded"] == true {
        e.roundness = Some(Roundness { kind: 3, value: None });
    }
    if let Some(a) = number(v, "angle")? {
        e.angle = a.to_radians().rem_euclid(std::f64::consts::TAU);
    }
    (e.width, e.height) = match (number(v, "width")?, number(v, "height")?) {
        (Some(width), Some(height)) => (width, height),
        (Some(width), None) => (width, width * h / w),
        (None, Some(height)) => (height * w / h, height),
        (None, None) => {
            let k = (IMAGE / w.max(h)).min(1.0);
            (w * k, h * k)
        }
    };
    (e.width, e.height) = (e.width.max(1.0), e.height.max(1.0));
    e.file_id = Some(id.clone());
    ed.scene.files.insert(id.clone(), file.clone());
    Ok(ed.add(e))
}

const KINDS: [(&str, Kind); 10] = [
    ("rectangle", Kind::Rectangle),
    ("diamond", Kind::Diamond),
    ("ellipse", Kind::Ellipse),
    ("text", Kind::Text),
    ("arrow", Kind::Arrow),
    ("line", Kind::Line),
    ("freedraw", Kind::Freedraw),
    ("sticky_note", Kind::StickyNote),
    ("frame", Kind::Frame),
    ("image", Kind::Image),
];

fn add_elements(ed: &mut Editor, images: &Images, args: &Value) -> Result<(Vec<String>, Value), String> {
    let specs = list(args, "elements")?;
    if specs.is_empty() {
        return Err("elements is empty".into());
    }
    let mut ids = vec![String::new(); specs.len()];
    let mut kinds = vec![];
    for (i, v) in specs.iter().enumerate() {
        let name = string(v, "type")?.unwrap_or_default();
        let kind = KINDS.iter().find(|k| k.0 == name).map(|k| k.1.clone());
        kinds.push(kind.ok_or_else(|| format!("elements[{i}]: \"{name}\" isn't a type that can be drawn"))?);
        if kinds[i] != Kind::Image && !(v["path"].is_null() && v["svg"].is_null()) {
            return Err(format!("elements[{i}]: Only images have a path or an svg"));
        }
    }
    // shapes first, for arrows to attach to
    let lines = |k: &Kind| matches!(k, Kind::Arrow | Kind::Line | Kind::Freedraw);
    for pass in [false, true] {
        for (i, v) in specs.iter().enumerate().filter(|(i, _)| lines(&kinds[*i]) == pass) {
            let kind = kinds[i].clone();
            let added = match kind {
                Kind::Image => add_image(ed, images, v),
                _ if pass => add_line(ed, kind, v, &[]),
                _ => add_box(ed, kind, v),
            };
            ids[i] = added.and_then(|id| set_link(ed, &id, v).map(|_| id)).map_err(|e| format!("elements[{i}]: {e}"))?;
        }
    }
    // frames take in what's inside of them, and are on top of it
    let frames: Vec<&String> = ids.iter().zip(&kinds).filter(|k| *k.1 == Kind::Frame).map(|k| k.0).collect();
    ed.selected = frames.iter().map(|f| f.to_string()).collect();
    ed.reorder(Order::Front);
    frames.iter().for_each(|f| ed.fill_frame(f));
    for id in &ids {
        if let Some(c) = ed.get(id).filter(|e| e.kind != Kind::Frame).map(|e| shape::scene_bounds(e).center()) {
            ed.place_in_frame(id, c);
        }
    }
    let mut groups: Vec<(&str, Ids)> = vec![];
    for (v, id) in specs.iter().zip(&ids) {
        let Some(g) = string(v, "group")? else { continue };
        match groups.iter_mut().find(|o| o.0 == g) {
            Some(o) => drop(o.1.insert(id.clone())),
            None => groups.push((g, Ids::from([id.clone()]))),
        }
    }
    for (_, members) in groups.into_iter().filter(|g| g.1.len() > 1) {
        ed.selected = members;
        ed.group_selected();
    }
    let v = json!({ "ids": ids });
    Ok((ids, v))
}

/// The room for what's written on an arrow.
pub fn room_for(label: &str) -> Pt {
    let (w, h) = text::measure(5, 16.0, 1.25, &text::wrap(5, 16.0, label, 176.0));
    [w + 10.0, h + 10.0]
}

fn create_diagram(ed: &mut Editor, args: &Value) -> Result<(Vec<String>, Value), String> {
    let (nodes, edges) = (list(args, "nodes")?, list(args, "edges")?);
    if nodes.is_empty() {
        return Err("nodes is empty".into());
    }
    let ways = [("down", Direction::Down), ("right", Direction::Right), ("up", Direction::Up), ("left", Direction::Left)];
    let direction = choice(args, "direction", &ways)?.unwrap_or(Direction::Down);
    let mut names: Vec<&str> = vec![];
    let mut boxes = vec![];
    for (i, v) in nodes.iter().enumerate() {
        let fault = |e: String| format!("nodes[{i}]: {e}");
        let id = string(v, "id").map_err(fault)?.ok_or_else(|| fault("id is missing".into()))?;
        if names.contains(&id) {
            return Err(fault(format!("there are two nodes \"{id}\"")));
        }
        names.push(id);
        let text = string(v, "label").map_err(fault)?.unwrap_or(id);
        let shape = string(v, "shape").map_err(fault)?.unwrap_or("rectangle");
        let kind = KINDS[..4].iter().chain([&KINDS[7]]).find(|k| k.0 == shape).map(|k| k.1.clone());
        let kind = kind.ok_or_else(|| fault(format!("\"{shape}\" isn't a shape for nodes")))?;
        boxes.push((shape, text, size_for(&kind, text, 5, 20.0)));
    }
    let mut lines = vec![];
    let mut labels = vec![];
    for (i, v) in edges.iter().enumerate() {
        let end = |k: &str| {
            let id = string(v, k)?.ok_or_else(|| format!("{k} is missing"))?;
            names.iter().position(|n| *n == id).ok_or_else(|| format!("there's no node \"{id}\""))
        };
        let ends = end("from").and_then(|a| Ok((a, end("to")?))).map_err(|e| format!("edges[{i}]: {e}"))?;
        lines.push(ends);
        labels.push(string(v, "label")?.filter(|l| !l.is_empty()).map_or([0.0; 2], room_for));
    }
    let sizes: Vec<Pt> = boxes.iter().map(|b| b.2).collect();
    let l = layered(&Plan { sizes: &sizes, edges: &lines, labels: &labels, direction, gap: 70.0, pins: &[] });
    let mut b = Bounds::EMPTY;
    for (c, s) in l.centers.iter().zip(&sizes) {
        b = b.union(Bounds::from_corners(sub(*c, mul(*s, 0.5)), add(*c, mul(*s, 0.5))));
    }
    l.bends.iter().flatten().for_each(|p| b.include(*p));

    // below what's there already
    let there = ed.elements().iter().fold(Bounds::EMPTY, |b, e| b.union(shape::scene_bounds(e)));
    let corner = if there.is_empty() { [0.0, 0.0] } else { [there.x1, there.y2 + 80.0] };
    let mut at = [number(args, "x")?.unwrap_or(corner[0]), number(args, "y")?.unwrap_or(corner[1])];
    let mut all = vec![];
    if let Some(title) = string(args, "title")?.filter(|t| !t.trim().is_empty()) {
        let t = json!({ "x": at[0], "y": at[1], "text": title, "font_size": 28 });
        let id = add_box(ed, Kind::Text, &t)?;
        let (w, h) = ed.get(&id).map_or((0.0, 0.0), |e| (e.width, e.height));
        // in the middle above the diagram
        let shift = ((b.width() - w) / 2.0).max(0.0);
        ed.edit(&id, |e| e.x += shift);
        at[1] += h + 40.0;
        all.push(id);
    }
    let d = sub(at, [b.x1, b.y1]);
    let mut ids = Map::new();
    for (i, (shape, text, size)) in boxes.iter().enumerate() {
        let mut v = nodes[i].clone();
        let corner = add(sub(l.centers[i], mul(*size, 0.5)), d);
        // the id may be taken by an earlier diagram
        let taken = ed.get(names[i]).is_some();
        let o = v.as_object_mut().ok_or("nodes have to be objects")?;
        if taken {
            o.remove("id");
        }
        o.extend([("x", corner[0]), ("y", corner[1]), ("width", size[0]), ("height", size[1])].map(|(k, n)| (k.into(), json!(n))));
        o.insert("text".into(), json!(text));
        if *shape == "text" {
            o.insert("text_align".into(), json!("center"));
        }
        let kind = KINDS.iter().find(|k| k.0 == *shape).expect("checked above").1.clone();
        let added = add_box(ed, kind, &v).and_then(|id| set_link(ed, &id, &v).map(|_| id));
        let id = added.map_err(|e| format!("nodes[{i}]: {e}"))?;
        ids.insert(names[i].into(), json!(id));
        all.push(id);
    }
    let mut arrows = vec![];
    for (i, v) in edges.iter().enumerate() {
        let mut v = v.clone();
        let o = v.as_object_mut().ok_or("edges have to be objects")?;
        o.insert("from".into(), ids[names[lines[i].0]].clone());
        o.insert("to".into(), ids[names[lines[i].1]].clone());
        o.insert("font_size".into(), json!(16));
        if let Some(t) = o.remove("label") {
            o.insert("text".into(), t);
        }
        let bends: Vec<Pt> = l.bends[i].iter().map(|p| add(*p, d)).collect();
        arrows.push(add_line(ed, Kind::Arrow, &v, &bends).map_err(|e| format!("edges[{i}]: {e}"))?);
    }
    all.extend(arrows.iter().cloned());
    Ok((all, json!({ "node_ids": ids, "arrow_ids": arrows })))
}

fn update_elements(ed: &mut Editor, args: &Value) -> Result<(Vec<String>, Value), String> {
    let mut ids = vec![];
    for (i, v) in list(args, "elements")?.iter().enumerate() {
        let id = update(ed, v).map_err(|e| format!("elements[{i}]: {e}"))?;
        ids.push(id);
    }
    if ids.is_empty() {
        return Err("elements is empty".into());
    }
    let v = json!({ "changed": ids });
    Ok((ids, v))
}

fn update(ed: &mut Editor, v: &Value) -> Result<String, String> {
    let id = string(v, "id")?.ok_or("id is missing")?.to_string();
    let e = ed.get(&id).ok_or_else(|| missing(&id))?.clone();
    if e.locked {
        return Err(format!("\"{id}\" is locked by the user"));
    }
    let to = [number(v, "x")?.unwrap_or(e.x), number(v, "y")?.unwrap_or(e.y)];
    if to != [e.x, e.y] {
        let from = ed.scene.elements.clone();
        ed.translate(&from, &Ids::from([id.clone()]), sub(to, [e.x, e.y]));
    }
    let mut problem = Ok(());
    let size = [number(v, "width")?, number(v, "height")?];
    if size.iter().any(Option::is_some) && e.has_points() {
        return Err("Arrows and lines can't be resized, give them other points instead".into());
    }
    reshape(ed, &id, v)?;
    set_link(ed, &id, v)?;
    let angle = number(v, "angle")?;
    ed.edit(&id, |e| {
        problem = restyle(e, v);
        if let Some(w) = size[0] {
            e.width = w.max(1.0);
            if e.is_text() {
                e.auto_resize = Some(false);
            }
        }
        if let Some(h) = size[1].filter(|_| !e.is_text()) {
            e.height = h.max(1.0);
            if e.kind == Kind::StickyNote {
                e.extra.insert("baseHeight".into(), json!(h.max(1.0)));
            }
        }
        if let Some(a) = angle {
            e.angle = a.to_radians().rem_euclid(std::f64::consts::TAU);
        }
    });
    problem?;
    let words = string(v, "text")?;
    match e.kind {
        Kind::Text => {
            let s = words.unwrap_or(e.source_text()).to_string();
            if s.trim().is_empty() {
                return Err("A text can't be empty, delete it instead".into());
            }
            ed.set_text(&id, &s);
        }
        Kind::Frame => {
            if let Some(s) = words {
                ed.edit(&id, |e| e.name = Some(s.into()));
            }
        }
        _ => {
            let old = e.bound_text_id().and_then(|t| ed.get(t)).map(|t| t.source_text().to_string());
            let fonts = ["font", "font_size", "text_align"].iter().any(|k| !v[*k].is_null());
            if let Some(s) = words.map(String::from).or(old.filter(|_| fonts)) {
                label(ed, &id, &s, v)?;
            }
        }
    }
    ed.refresh(&[id.clone()].into());
    Ok(id)
}

/// Gives an arrow or line other points, ends or heads.
fn reshape(ed: &mut Editor, id: &str, v: &Value) -> Result<(), String> {
    let given = |k: &str| !v[k].is_null();
    let own = ["from", "to", "arrow_type", "heads"].into_iter().find(|k| given(k));
    if own.is_none() && !given("points") {
        return Ok(());
    }
    let e = ed.get(id).ok_or_else(|| missing(id))?.clone();
    match own {
        Some(k) if e.kind != Kind::Arrow => return Err(format!("Only arrows have {k}")),
        _ if !e.is_linear() => return Err("Only arrows and lines can get other points".into()),
        _ => {}
    }
    if given("points") && (given("x") || given("y") || given("angle")) {
        return Err("Give either points, or x, y and angle".into());
    }
    if let Some((s, t)) = choice(v, "heads", &HEADS)? {
        // those of another form stay
        ed.edit(id, |e| {
            for (on, head) in [(s, &mut e.start_arrowhead), (t, &mut e.end_arrowhead)] {
                *head = on.then(|| head.take().unwrap_or("arrow".into()));
            }
        });
    }
    let form = choice(v, "arrow_type", &ARROWS)?.filter(|t| *t != arrow_type(&e));
    if !given("points") && !given("from") && !given("to") && form.is_none() {
        return Ok(());
    }
    let end = |k: &str, now: &Option<Binding>| match string(v, k)? {
        None => Ok(now.as_ref().map(|b| b.element_id.clone())),
        Some("") => Ok(None),
        Some(s) => holds_arrows(ed, s).map(|_| Some(s.to_string())),
    };
    let was = (e.start_binding.as_ref().map(|b| &b.element_id), e.end_binding.as_ref().map(|b| &b.element_id));
    let (from, to) = (end("from", &e.start_binding)?, end("to", &e.end_binding)?);
    let new = (given("from") && from.is_some(), given("to") && to.is_some());
    let around = |a: Option<&String>, b: Option<&String>| a.is_some() && a == b;
    let circles = around(from.as_ref(), to.as_ref());

    let mut pts = points_of(v)?;
    if !given("points") {
        pts = global_points(&e);
        // the bends were for where it went before
        if new.0 || new.1 || e.is_elbow() && form.is_some() {
            pts = vec![pts[0], pts[pts.len() - 1]];
        }
    }
    let last = pts.len().max(1) - 1;
    if let Some(s) = from.as_ref().and_then(|i| ed.get(i)).filter(|_| circles && !given("points")) {
        pts = loop_around(s);
    } else if last > 0 {
        for (id, new, i) in [(&from, new.0, 0), (&to, new.1, last)] {
            if let Some(s) = id.as_ref().filter(|_| new).and_then(|i| ed.get(i)) {
                pts[i] = shape::center(s);
            }
        }
    }
    if pts.len() < 2 || pts.iter().all(|p| *p == pts[0]) {
        return Err("At least two different points are needed".into());
    }
    for (k, start) in [("from", true), ("to", false)] {
        if given(k) {
            ed.bind(id, start, None);
        }
    }
    ed.edit(id, |e| {
        set_global_points(e, &pts);
        if form.is_some() || e.is_elbow() {
            set_arrow_type(e, form.unwrap_or(ArrowType::Elbow));
        }
    });
    // an end that stays is aimed anew if the arrow leaves it by another side
    let both = (new.0 || new.1) && (circles || around(was.0, was.1) || form.unwrap_or(arrow_type(&e)) == ArrowType::Elbow);
    // and so is one that was an elbow's: that's a point beside the shape, which goes off when the shape is resized
    let was_elbow = |b: &Option<Binding>| e.is_elbow() && form.is_some() && b.as_ref().is_some_and(|b| b.mode != "inside");
    let (start, end) = (new.0 || both || was_elbow(&e.start_binding), new.1 || both || was_elbow(&e.end_binding));
    ed.connect(id, from.as_deref().filter(|_| start), to.as_deref().filter(|_| end));
    let Some(e) = ed.get(id).cloned() else { return Ok(()) };
    // it would be there, but nobody could see it
    if (given("from") || given("to")) && global_points(&e).windows(2).all(|p| dist(p[0], p[1]) < 1.0) {
        return Err("The arrow would have no length, because its other end is at that shape already. Give points too, or move one of them".into());
    }
    ed.place_in_frame(id, shape::scene_bounds(&e).center());
    Ok(())
}

fn order_elements(ed: &mut Editor, args: &Value) -> Result<(Vec<String>, Value), String> {
    let ways = [("front", Order::Front), ("back", Order::Back), ("forward", Order::Forward), ("backward", Order::Backward)];
    let to = choice(args, "to", &ways)?.ok_or("to is missing")?;
    ed.selected = free_ids(ed, args)?;
    ed.reorder(to);
    let order: Vec<&String> = ed.elements().iter().filter(|e| e.container_id.is_none()).map(|e| &e.id).collect();
    let v = json!({ "back_to_front": order.iter().take(MANY).collect::<Vec<_>>() });
    Ok((vec![], v))
}

fn group_elements(ed: &mut Editor, args: &Value, apart: bool) -> Result<(Vec<String>, Value), String> {
    let ids = free_ids(ed, args)?;
    // groups are only taken as a whole
    let all: Ids = ids.iter().flat_map(|i| ed.whole_group(i)).map(|i| ed.get(&i).and_then(|e| e.container_id.clone()).unwrap_or(i)).collect();
    unlocked(ed, &all)?;
    if apart && ids.iter().all(|i| ed.get(i).is_none_or(|e| e.group_ids.is_empty())) {
        return Err("None of these are in a group".into());
    }
    ed.selected = all.clone();
    if apart {
        ed.ungroup();
    } else if all.len() < 2 {
        return Err("At least two elements are needed for a group".into());
    } else if !ed.can_group() {
        return Err("These are one group already, or a frame with what's in it".into());
    } else {
        ed.group_selected();
    }
    let mut all: Vec<String> = all.into_iter().collect();
    all.sort();
    let v = json!({ (if apart { "ungrouped" } else { "grouped" }): all });
    Ok((vec![], v))
}

fn order_slides(ed: &mut Editor, args: &Value) -> Result<(Vec<String>, Value), String> {
    free_ids(ed, args)?;
    let now = present::slides(ed.elements());
    let mut order: Vec<usize> = vec![];
    for id in list(args, "ids")?.iter().filter_map(Value::as_str) {
        let i = now.iter().position(|f| f.id == id).ok_or_else(|| format!("\"{id}\" isn't a frame"))?;
        if order.contains(&i) {
            return Err(format!("\"{id}\" is there twice"));
        }
        order.push(i);
    }
    order.extend((0..now.len()).filter(|i| !order.contains(i)).collect::<Vec<_>>());
    present::put_in_order(ed, &now, &order);
    let v = json!({ "slides": present::slides(ed.elements()).iter().map(|f| &f.id).collect::<Vec<_>>() });
    Ok((vec![], v))
}

// ------------------------------------------------------------------- reading

fn describe(ed: &Editor, e: &Element) -> Value {
    let n = |v: f64| json!(v.round() as i64);
    let kind = KINDS.iter().find(|k| k.1 == e.kind).map_or_else(|| String::from(e.kind.clone()), |k| k.0.into());
    let b = shape::local_bounds(e);
    let mut v = json!({
        "id": e.id, "type": kind, "x": n(e.x + b.x1.min(0.0)), "y": n(e.y + b.y1.min(0.0)), "width": n(e.width), "height": n(e.height),
    });
    let words = match &e.kind {
        Kind::Text => Some(e.source_text().to_string()),
        Kind::Frame => e.name.clone(),
        _ => e.bound_text_id().and_then(|t| ed.get(t)).map(|t| t.source_text().to_string()),
    };
    let mut put = |k: &str, x: Value| {
        if !x.is_null() {
            v[k] = x;
        }
    };
    put("text", json!(words));
    if e.has_points() && e.kind != Kind::Freedraw {
        put("points", global_points(e).iter().map(|p| json!([n(p[0]), n(p[1])])).collect());
    }
    if e.kind == Kind::Arrow {
        put("from", json!(e.start_binding.as_ref().map(|b| &b.element_id)));
        put("to", json!(e.end_binding.as_ref().map(|b| &b.element_id)));
        let heads = (e.start_arrowhead.is_some(), e.end_arrowhead.is_some());
        put("arrow_type", json!(ARROWS.iter().find(|t| t.1 == arrow_type(e)).map(|t| t.0).filter(|t| *t != "curved")));
        put("heads", json!(HEADS.iter().find(|h| h.1 == heads).map(|h| h.0).filter(|h| *h != "end")));
    }
    put("stroke_color", json!(Some(&e.stroke_color).filter(|c| *c != "#1e1e1e")));
    put("background_color", json!(Some(&e.background_color).filter(|c| !color::is_transparent(c))));
    put("stroke_style", json!(Some(&e.stroke_style).filter(|s| *s != "solid")));
    put("font_size", json!(e.font_size));
    put("angle", if e.angle == 0.0 { Value::Null } else { n(e.angle.to_degrees()) });
    put("frame", json!(e.frame_id));
    put("group", json!(e.group_ids.last()));
    put("link", json!(e.link));
    put("locked", if e.locked { json!(true) } else { Value::Null });
    v
}

impl App {
    /// Does what AI apps asked for, as soon as the user isn't in the middle of something.
    pub fn serve_agents(&mut self, ctx: &Context) {
        let Some(mut link) = self.link.take() else { return };
        link.receive();
        let mut later = std::collections::VecDeque::new();
        for r in std::mem::take(&mut link.waiting) {
            let reads = matches!(r.tool.as_str(), "get_drawing" | "view_drawing");
            // someone who only typed nothing yet is still busy
            let busy = !matches!(self.canvas.gesture, Gesture::None)
                || self.canvas.editing.is_some()
                || self.is_asking()
                || matches!(self.dialog, Some(Dialog::Unsaved(_) | Dialog::Address { .. }))
                || ctx.input(|i| i.pointer.any_down());
            if self.presented().is_some() && !reads {
                let _ = r.reply.send(Err("The user is giving a presentation. Try again when it's over.".into()));
                continue;
            }
            if busy && !reads {
                if r.since.elapsed() < PATIENCE {
                    later.push_back(r);
                } else {
                    let _ = r.reply.send(Err("The user is in the middle of drawing or typing. Try again in a moment.".into()));
                }
                continue;
            }
            let _ = r.reply.send(self.do_for(ctx, &r.tool, &r.args, &r.client));
        }
        if !later.is_empty() {
            ctx.request_repaint_after(std::time::Duration::from_millis(150));
        }
        link.waiting = later;
        self.link = Some(link);
    }

    /// Runs one tool.
    pub fn do_for(&mut self, ctx: &Context, tool: &str, args: &Value, client: &str) -> Answer {
        let who: String = client.chars().filter(|c| !c.is_control()).take(40).collect();
        let who = if who.is_empty() { plain("app.ai_app", "An AI app").to_string() } else { who };
        let known = tools();
        if let Some(t) = known.as_array().into_iter().flatten().find(|t| t["name"] == tool) {
            check(args, &t["inputSchema"], "")?;
        }
        match tool {
            "get_drawing" => self.describe_drawing(args),
            "view_drawing" => self.picture(args),
            "create_diagram" | "add_elements" | "update_elements" | "delete_elements" | "order_elements" | "group_elements"
            | "ungroup_elements" | "order_slides" => {
                self.ed.commit();
                let before = (self.ed.scene.elements.clone(), self.ed.selected.clone(), self.ed.scene.files.clone());
                // not in whatever colours the user has at the moment
                let style = std::mem::take(&mut self.ed.style);
                let group = self.ed.open_group.take();
                let done = match tool {
                    "create_diagram" => create_diagram(&mut self.ed, args),
                    "add_elements" => add_elements(&mut self.ed, &self.canvas.images, args),
                    "update_elements" => update_elements(&mut self.ed, args),
                    "order_elements" => order_elements(&mut self.ed, args),
                    "group_elements" => group_elements(&mut self.ed, args, false),
                    "ungroup_elements" => group_elements(&mut self.ed, args, true),
                    "order_slides" => order_slides(&mut self.ed, args),
                    _ => ids_of(&self.ed, args).and_then(|ids| {
                        unlocked(&self.ed, &ids)?;
                        self.ed.delete(&ids);
                        Ok((vec![], json!({ "deleted": ids.len() })))
                    }),
                };
                self.ed.style = style;
                self.ed.open_group = group;
                let (ids, answer) = match done {
                    Ok(d) => d,
                    Err(e) => {
                        // all or nothing
                        (self.ed.scene.elements, self.ed.selected, self.ed.scene.files) = before;
                        return Err(format!("{e}. Nothing was changed."));
                    }
                };
                self.ed.selected = before.1.into_iter().filter(|i| self.ed.get(i).is_some()).collect();
                if tool == "group_elements" {
                    // what's now one is selected as one
                    self.ed.selected = self.ed.selected.iter().flat_map(|i| self.ed.group_of(i)).collect();
                }
                self.ed.commit();
                self.home.open &= self.ed.elements().is_empty();
                self.agent_left = Some(self.ed.scene.elements.clone());
                let ids: Ids = ids.into_iter().collect();
                if let Some(b) = self.ed.bounds_of(&ids).filter(|b| !self.canvas.shows(b)) {
                    self.canvas.fit(b);
                }
                let undo = match self.keys(Action::Undo) {
                    k if k.is_empty() => plain("buttons.undo", "Undo").to_string(),
                    k => k,
                };
                let message = fill_plain("app.ai_changed", "{who} changed the drawing. Ctrl+Z takes it back.", &[("who", &who)]);
                self.say(ctx, visual(&message.replace("Ctrl+Z", &undo)));
                Ok(answer)
            }
            "undo" => {
                self.ed.commit();
                let same = self.agent_left.take().is_some_and(|l| same_elements(&l, &self.ed.scene.elements));
                if !same {
                    return Err("There's nothing of yours to take back, or the user changed the drawing since".into());
                }
                self.ed.undo();
                self.say(ctx, fill("app.ai_undid", "{who} took back its last change", &[("who", &who)]));
                Ok(json!({ "undone": true }))
            }
            "new_drawing" => {
                self.new_tab();
                Ok(json!({ "document": self.document_name() }))
            }
            "open_drawing" => {
                let path = drawing_path(args)?.ok_or("path is missing")?;
                if !path.is_file() {
                    return Err(format!("There's no file {}", path.display()));
                }
                self.toast = None;
                self.open_path(ctx, &path);
                if self.path.is_none() || self.toast.is_some() {
                    return Err(self.toast.as_ref().map_or("It couldn't be opened".into(), |t| t.0.clone()));
                }
                self.describe_drawing(&json!({}))
            }
            "save_drawing" => {
                let given = drawing_path(args)?;
                let path = given.or(self.path.clone()).ok_or("The drawing has no file yet, so path is needed")?;
                if self.path.as_ref() != Some(&path) && path.exists() && args["overwrite"] != true {
                    return Err(format!("{} exists already. Ask the user before replacing it", path.display()));
                }
                self.ed.commit();
                if !self.save_path(ctx, &path) {
                    return Err(self.toast.as_ref().map_or("It couldn't be saved".into(), |t| t.0.clone()));
                }
                Ok(json!({ "saved": path }))
            }
            "export_drawing" => self.export_for_agent(ctx, args),
            other => Err(format!("There's no tool \"{other}\"")),
        }
    }

    fn describe_drawing(&self, args: &Value) -> Answer {
        let ids = ids_of(&self.ed, args)?;
        let all: Vec<&Arc<Element>> = self
            .ed
            .elements()
            .iter()
            .filter(|e| e.container_id.is_none() && (ids.is_empty() || ids.contains(&e.id)))
            .collect();
        let mut v = json!({
            "document": self.document_name(),
            "file": self.path,
            "unsaved_changes": self.ed.is_dirty(),
            "background": self.ed.scene.background(),
            "selected": self.ed.selected,
            "elements": all.iter().take(MANY).map(|e| describe(&self.ed, e)).collect::<Vec<_>>(),
        });
        let slides = self.slides();
        if !slides.is_empty() {
            v["slides"] = slides.iter().map(|f| json!(f.id)).collect();
        }
        if self.at_home() {
            v["note"] = json!("No drawing is open yet. Whatever you add starts a new one");
        }
        if self.tab_count() > 1 {
            let others = (0..self.tab_count()).filter(|i| *i != self.front_tab());
            v["other_tabs"] = others.map(|i| json!({ "document": self.tab_name(i), "file": self.tab_path(i) })).collect();
        }
        if all.len() > MANY {
            v["note"] = json!(format!("Only the first {MANY} of {} elements are listed", all.len()));
        }
        Ok(v)
    }

    fn picture(&self, args: &Value) -> Answer {
        let ids = ids_of(&self.ed, args)?;
        let wanted = self.ed.with_dependents(&ids);
        let els: Vec<Arc<Element>> =
            self.ed.elements().iter().filter(|e| ids.is_empty() || wanted.contains(&e.id)).cloned().collect();
        if els.is_empty() {
            return Ok(json!({ "note": "The drawing is empty" }));
        }
        let b = els.iter().fold(Bounds::EMPTY, |b, e| b.union(shape::scene_bounds(e)));
        let scale = (PICTURE / (b.width().max(b.height()) + 40.0)).min(1.5);
        let s = export::Settings { scale, padding: 20.0, ..Default::default() };
        let png = export::png(&els, &self.ed.scene.files, self.ed.scene.background(), &s)?;
        Ok(json!({ "image": base64::engine::general_purpose::STANDARD.encode(png) }))
    }

    fn export_for_agent(&mut self, ctx: &Context, args: &Value) -> Answer {
        let (path, format) = export_path(args)?;
        if path.is_dir() {
            return Err(format!("{} is a folder, not a file", path.display()));
        }
        let overwrite = flag(args, "overwrite")?.unwrap_or(false);
        if path.exists() && !overwrite {
            return Err(format!("{} exists already. Ask the user before replacing it", path.display()));
        }
        let defaults = export::Settings::default();
        let background = flag(args, "background")?.unwrap_or(defaults.background);
        let dark = flag(args, "dark")?.unwrap_or(defaults.dark);
        let padding = match number(args, "padding")? {
            Some(p) if (0.0..=500.0).contains(&p) => p,
            Some(_) => return Err("padding has to be between 0 and 500".into()),
            None => defaults.padding,
        };
        let scale = match number(args, "scale")? {
            Some(k) if (0.25..=8.0).contains(&k) => k,
            Some(_) => return Err("scale has to be between 0.25 and 8".into()),
            None => defaults.scale,
        };
        let paper = choice(args, "paper", &PAPERS)?.unwrap_or(defaults.paper);
        let landscape = flag(args, "landscape")?.unwrap_or(defaults.landscape);
        let each_frame = flag(args, "each_frame")?.unwrap_or(defaults.each_frame);
        let embed_scene = flag(args, "embed_scene")?.unwrap_or(defaults.drawing);
        let pictures = flag(args, "pictures")?.unwrap_or(defaults.pictures);
        if matches!(format, ExportFormat::Pdf | ExportFormat::PowerPoint) && embed_scene {
            return Err("PDF and PowerPoint files can't include drawing data, only PNG and SVG can".into());
        }
        let ids = ids_of(&self.ed, args)?;
        let elements = if ids.is_empty() {
            self.ed.elements().to_vec()
        } else {
            self.ed.elements_of(&self.ed.with_dependents(&ids))
        };
        if elements.is_empty() {
            return Err("The drawing is empty".into());
        }
        let s = export::Settings {
            scale,
            background,
            dark,
            padding,
            each_frame,
            paper,
            landscape,
            pictures,
            drawing: embed_scene,
        };
        let scene = Scene {
            elements,
            files: self.ed.scene.files.clone(),
            app_state: self.ed.scene.app_state.clone(),
        };
        let mut left_out = 0;
        let (bytes, pages) = match format {
            ExportFormat::Pdf | ExportFormat::PowerPoint => {
                let cx = raster::Context {
                    dark: s.dark,
                    canvas: scene.background(),
                    files: &scene.files,
                    images: &self.canvas.images,
                };
                let name = self.document_name();
                let pages = export::pages(&scene.elements, &name, &s, &cx)?;
                let count = pages.len();
                let shown: Ids = pages.iter().flat_map(|p| p.elements.iter().map(|e| e.id.clone())).collect();
                let counts = |e: &&Arc<Element>| e.kind != Kind::Frame && e.container_id.is_none() && !shown.contains(&e.id);
                left_out = scene.elements.iter().filter(counts).count();
                let bytes = match format {
                    ExportFormat::PowerPoint => pptx::pptx(&pages, s.background, s.pictures, &cx)?,
                    _ => pdf::pdf(&pages, &name, s.page_size(), s.background, &cx),
                };
                (bytes, Some(count))
            }
            ExportFormat::Svg => {
                let drawing = s.drawing.then(|| scene.to_file());
                let svg = export::svg(&scene.elements, &scene.files, scene.background(), &s, drawing.as_deref())?;
                (svg.into_bytes(), None)
            }
            ExportFormat::Png => {
                let png = export::png(&scene.elements, &scene.files, scene.background(), &s)?;
                let bytes = if s.drawing { embed::into_png(png, &scene.to_file()) } else { png };
                (bytes, None)
            }
        };
        crate::app::write_file(&path, &bytes).map_err(|e| {
            // Windows says no more than that access is denied, or that it's being used
            let used = cfg!(windows) && path.exists() && matches!(e.raw_os_error(), Some(5 | 32));
            let hint = if used { ". It may be open in another program, such as PowerPoint; ask the user to close it there" } else { "" };
            format!("{} can't be written: {}{hint}", path.display(), crate::app::reason(&path, &e))
        })?;
        self.say(ctx, fill("toast.fileSavedToFilename", "Saved {filename}", &[("filename", &crate::app::file_name(&path))]));
        let mut out = json!({
            "exported": path,
            "format": format.name(),
            "bytes": bytes.len(),
        });
        if let Some(n) = pages {
            out[if format == ExportFormat::PowerPoint { "slides" } else { "pages" }] = json!(n);
        }
        if left_out > 0 {
            out["left_out"] = json!(left_out);
            out["note"] = json!("Elements outside of the frames aren't in the file. Tell the user, \
or use each_frame: false to have everything on one page");
        }
        Ok(out)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ExportFormat {
    Pdf,
    PowerPoint,
    Svg,
    Png,
}

impl ExportFormat {
    fn name(self) -> &'static str {
        match self {
            ExportFormat::Pdf => "pdf",
            ExportFormat::PowerPoint => "pptx",
            ExportFormat::Svg => "svg",
            ExportFormat::Png => "png",
        }
    }
}

const PAPERS: [(&str, export::Paper); 7] = [
    ("as_drawn", export::Paper::AsDrawn),
    ("a3", export::Paper::A3),
    ("a4", export::Paper::A4),
    ("a5", export::Paper::A5),
    ("letter", export::Paper::Letter),
    ("legal", export::Paper::Legal),
    ("tabloid", export::Paper::Tabloid),
];

fn export_path(args: &Value) -> Result<(PathBuf, ExportFormat), String> {
    let p = string(args, "path")?.ok_or("path is missing")?;
    let path = local_path(p)?;
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or_default();
    let format = if ext.eq_ignore_ascii_case("pdf") {
        ExportFormat::Pdf
    } else if ext.eq_ignore_ascii_case("pptx") {
        ExportFormat::PowerPoint
    } else if ext.eq_ignore_ascii_case("svg") {
        ExportFormat::Svg
    } else if ext.eq_ignore_ascii_case("png") {
        ExportFormat::Png
    } else {
        return Err("Only .pdf, .pptx, .svg and .png files can be exported".into());
    };
    Ok((path, format))
}

fn drawing_path(args: &Value) -> Result<Option<PathBuf>, String> {
    let Some(p) = string(args, "path")? else { return Ok(None) };
    let path = local_path(p)?;
    if path.extension().is_none_or(|e| !e.eq_ignore_ascii_case("excalidraw")) {
        return Err("Only .excalidraw files can be used".into());
    }
    Ok(Some(path))
}

fn local_path(p: &str) -> Result<PathBuf, String> {
    let path = Path::new(p);
    if !path.is_absolute() {
        return Err(format!("\"{p}\" isn't a full path"));
    }
    // reaching for another computer could give away the user's sign-in. On Linux a path can't do that
    if cfg!(windows) && !matches!(path.components().next(), Some(Component::Prefix(p)) if matches!(p.kind(), Prefix::Disk(_))) {
        return Err("Only files on this computer's drives can be used".into());
    }
    // that would be hidden in another file
    if cfg!(windows) && path.components().skip(1).any(|c| c.as_os_str().to_string_lossy().contains(':')) {
        return Err("A file's name can't have a colon in it".into());
    }
    // PowerPoint and others don't open files with the names of old devices
    let name = path.file_name().unwrap_or_default().to_string_lossy().to_uppercase();
    let first = name.split('.').next().unwrap_or_default().trim_end();
    let port = first.strip_prefix("COM").or(first.strip_prefix("LPT")).is_some_and(|n| n.len() == 1 && n != "0" && n.parse::<u8>().is_ok());
    if cfg!(windows) && (port || ["CON", "PRN", "AUX", "NUL"].contains(&first)) {
        return Err(format!("Windows keeps the name \"{first}\" for itself, take another one"));
    }
    Ok(path.into())
}
