//! The scene model and the `.excalidraw` file format.
//!
//! Properties this app doesn't know are kept in `extra` maps, so opening and
//! saving a file made elsewhere doesn't lose them.

use crate::geom::Pt;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(from = "String", into = "String")]
pub enum Kind {
    #[default]
    Rectangle,
    Diamond,
    Ellipse,
    Arrow,
    Line,
    Freedraw,
    Text,
    Image,
    Frame,
    StickyNote,
    /// Anything else (embeds, iframes, future types): shown as a placeholder.
    Other(String),
}

impl From<String> for Kind {
    fn from(s: String) -> Self {
        match s.as_str() {
            "rectangle" => Kind::Rectangle,
            "diamond" => Kind::Diamond,
            "ellipse" => Kind::Ellipse,
            "arrow" => Kind::Arrow,
            "line" => Kind::Line,
            "freedraw" => Kind::Freedraw,
            "text" => Kind::Text,
            "image" => Kind::Image,
            "frame" => Kind::Frame,
            "stickynote" => Kind::StickyNote,
            _ => Kind::Other(s),
        }
    }
}

impl From<Kind> for String {
    fn from(k: Kind) -> Self {
        match k {
            Kind::Rectangle => "rectangle",
            Kind::Diamond => "diamond",
            Kind::Ellipse => "ellipse",
            Kind::Arrow => "arrow",
            Kind::Line => "line",
            Kind::Freedraw => "freedraw",
            Kind::Text => "text",
            Kind::Image => "image",
            Kind::Frame => "frame",
            Kind::StickyNote => "stickynote",
            Kind::Other(s) => return s,
        }
        .into()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Roundness {
    #[serde(rename = "type")]
    pub kind: u8,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<f64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BoundRef {
    pub id: String,
    #[serde(rename = "type")]
    pub kind: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Binding {
    pub element_id: String,
    /// Where the arrow aims, as a fraction of the shape's size.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fixed_point: Option<Pt>,
    /// "orbit" stops at the outline, "inside" goes all the way to the point.
    #[serde(default = "orbit")]
    pub mode: String,
}

fn orbit() -> String {
    "orbit".into()
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Crop {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    pub natural_width: f64,
    pub natural_height: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Arc2 {
    pub start: f64,
    pub sweep: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StrokeOptions {
    pub variability: String,
    #[serde(default = "half")]
    pub streamline: f64,
}

fn half() -> f64 {
    0.5
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Element {
    pub id: String,
    #[serde(rename = "type")]
    pub kind: Kind,
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    pub angle: f64,
    pub stroke_color: String,
    pub background_color: String,
    pub fill_style: String,
    pub stroke_width: f64,
    pub stroke_style: String,
    pub roughness: f64,
    pub opacity: f64,
    pub group_ids: Vec<String>,
    pub frame_id: Option<String>,
    pub roundness: Option<Roundness>,
    pub seed: i64,
    pub version: i64,
    pub version_nonce: i64,
    pub is_deleted: bool,
    pub bound_elements: Option<Vec<BoundRef>>,
    pub updated: i64,
    pub link: Option<String>,
    pub locked: bool,

    // text
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub original_text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub font_size: Option<f64>,
    /// A number for built-in fonts, "provider:Name" for custom ones.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub font_family: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text_align: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub vertical_align: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub container_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub auto_resize: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line_height: Option<f64>,

    // line, arrow, freedraw
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub points: Vec<Pt>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub start_binding: Option<Binding>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub end_binding: Option<Binding>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub start_arrowhead: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub end_arrowhead: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub elbowed: Option<bool>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub pressures: Vec<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub simulate_pressure: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stroke_options: Option<StrokeOptions>,

    // image
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scale: Option<Pt>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub crop: Option<Crop>,

    // ellipse wedge
    #[serde(skip_serializing_if = "Option::is_none")]
    pub arc: Option<Arc2>,

    // frame
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,

    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl Default for Element {
    fn default() -> Self {
        Element {
            id: String::new(),
            kind: Kind::Rectangle,
            x: 0.0,
            y: 0.0,
            width: 0.0,
            height: 0.0,
            angle: 0.0,
            stroke_color: "#1e1e1e".into(),
            background_color: "transparent".into(),
            fill_style: "solid".into(),
            stroke_width: 2.0,
            stroke_style: "solid".into(),
            roughness: 1.0,
            opacity: 100.0,
            group_ids: vec![],
            frame_id: None,
            roundness: None,
            seed: 1,
            version: 1,
            version_nonce: 0,
            is_deleted: false,
            bound_elements: None,
            updated: 1,
            link: None,
            locked: false,
            text: None,
            original_text: None,
            font_size: None,
            font_family: None,
            text_align: None,
            vertical_align: None,
            container_id: None,
            auto_resize: None,
            line_height: None,
            points: vec![],
            start_binding: None,
            end_binding: None,
            start_arrowhead: None,
            end_arrowhead: None,
            elbowed: None,
            pressures: vec![],
            simulate_pressure: None,
            stroke_options: None,
            file_id: None,
            scale: None,
            crop: None,
            arc: None,
            name: None,
            extra: Map::new(),
        }
    }
}

pub fn new_id() -> String {
    const CHARS: &[u8] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz_-";
    (0..21).map(|_| CHARS[rand::random_range(0..CHARS.len())] as char).collect()
}

pub fn random_int() -> i64 {
    rand::random_range(1..i32::MAX) as i64
}

pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

impl Element {
    pub fn new(kind: Kind) -> Self {
        Element {
            id: new_id(),
            kind,
            seed: random_int(),
            version_nonce: random_int(),
            updated: now_ms(),
            ..Default::default()
        }
    }
    pub fn is_linear(&self) -> bool {
        matches!(self.kind, Kind::Line | Kind::Arrow)
    }
    pub fn has_points(&self) -> bool {
        self.is_linear() || self.kind == Kind::Freedraw
    }
    pub fn is_text(&self) -> bool {
        self.kind == Kind::Text
    }
    pub fn is_elbow(&self) -> bool {
        self.kind == Kind::Arrow && self.elbowed == Some(true)
    }
    /// Shapes that can hold a label.
    pub fn can_hold_text(&self) -> bool {
        matches!(
            self.kind,
            Kind::Rectangle | Kind::Diamond | Kind::Ellipse | Kind::Arrow | Kind::StickyNote
        )
    }
    /// Shapes arrows can attach to.
    pub fn is_bindable(&self) -> bool {
        match self.kind {
            Kind::Line | Kind::Arrow | Kind::Freedraw => false,
            Kind::Text => self.container_id.is_none(),
            _ => true,
        }
    }
    pub fn bound_text_id(&self) -> Option<&str> {
        self.bound_elements.iter().flatten().find(|b| b.kind == "text").map(|b| b.id.as_str())
    }
    pub fn font(&self) -> i64 {
        self.font_family.as_ref().and_then(crate::fonts::number).unwrap_or(5)
    }
    pub fn size(&self) -> f64 {
        self.font_size.unwrap_or(20.0)
    }
    /// The size a text was given. On a sticky note it's shown smaller if need be.
    pub fn base_size(&self) -> f64 {
        self.extra.get("baseFontSize").and_then(Value::as_f64).unwrap_or(self.size())
    }
    pub fn set_font_size(&mut self, size: f64) {
        self.font_size = Some(size);
        if let Some(v) = self.extra.get_mut("baseFontSize").filter(|v| !v.is_null()) {
            *v = size.into();
        }
    }
    /// The height a sticky note was given. It gets larger if its text needs it.
    pub fn base_height(&self) -> f64 {
        self.extra.get("baseHeight").and_then(Value::as_f64).filter(|h| *h > 0.0).unwrap_or(self.height)
    }
    /// Something of ours that the web app keeps, but has no use for.
    pub fn custom(&self, key: &str) -> Option<&Value> {
        self.extra.get("customData")?.get(key)
    }
    pub fn set_custom(&mut self, key: &str, v: Value) {
        let data = self.extra.entry("customData").or_insert_with(|| serde_json::json!({}));
        if !data.is_object() {
            *data = serde_json::json!({});
        }
        data[key] = v;
    }
    /// Whether a text is to be read from right to left, or from left to right, if that was chosen.
    pub fn direction(&self) -> Option<bool> {
        match self.custom("textDirection")?.as_str()? {
            "rtl" => Some(true),
            "ltr" => Some(false),
            _ => None,
        }
    }
    pub fn set_direction(&mut self, rtl: bool) {
        self.set_custom("textDirection", if rtl { "rtl" } else { "ltr" }.into());
    }
    pub fn forget_direction(&mut self) {
        if let Some(Value::Object(data)) = self.extra.get_mut("customData") {
            data.remove("textDirection");
            if data.is_empty() {
                self.extra.remove("customData");
            }
        }
    }
    /// When it was made, in milliseconds since 1970.
    pub fn created(&self) -> Option<f64> {
        self.extra.get("created").and_then(Value::as_f64)
    }
    /// What a frame is called.
    pub fn title(&self) -> &str {
        self.name.as_deref().unwrap_or("Frame")
    }

    pub fn is_embed(&self) -> bool {
        matches!(&self.kind, Kind::Other(k) if k == "embeddable" || k == "iframe")
    }
    pub fn line_height(&self) -> f64 {
        self.line_height.unwrap_or_else(|| crate::text::default_line_height(self.font()))
    }
    pub fn shown_text(&self) -> &str {
        self.text.as_deref().unwrap_or("")
    }
    pub fn source_text(&self) -> &str {
        self.original_text.as_deref().unwrap_or(self.shown_text())
    }
    /// Records that the element changed.
    pub fn touch(&mut self) {
        self.version += 1;
        self.version_nonce = random_int();
        self.updated = now_ms();
    }
    pub fn add_bound(&mut self, id: &str, kind: &str) {
        let list = self.bound_elements.get_or_insert_default();
        if !list.iter().any(|b| b.id == id) {
            list.push(BoundRef { id: id.into(), kind: kind.into() });
        }
    }
    pub fn remove_bound(&mut self, id: &str) {
        if let Some(list) = &mut self.bound_elements {
            list.retain(|b| b.id != id);
        }
    }

    /// Reads an element, tolerating the gaps and oddities of older files.
    pub fn from_json(v: &Value) -> Option<Element> {
        let mut m = v.as_object()?.clone();
        m.get("type")?.as_str()?;
        // what lines were once called
        let old_line = v["type"] == "draw";
        if old_line {
            m.insert("type".into(), "line".into());
        }
        let is = |t: &str| v["type"] == t || old_line && t == "line";
        // a missing end arrowhead means "arrow", an explicit null means none
        if is("arrow") && !m.contains_key("endArrowhead") {
            m.insert("endArrowhead".into(), "arrow".into());
        }
        if m.get("roundness").is_none_or(Value::is_null) && m.remove("strokeSharpness") == Some(json!("round")) {
            let kind = if is("rectangle") { 1 } else { 2 };
            m.insert("roundness".into(), json!({ "type": kind }));
        }
        m.retain(|_, v| !v.is_null());
        for k in ["x", "y", "width", "height", "angle", "strokeWidth", "roughness", "opacity", "fontSize", "lineHeight"] {
            // some have numbers in quotes
            if let Some(f) = m.get(k).and_then(Value::as_str).and_then(|s| s.parse::<f64>().ok()) {
                m.insert(k.into(), json!(f));
            }
        }
        for k in ["seed", "version", "versionNonce", "updated"] {
            if let Some(f) = m.get(k).and_then(Value::as_f64) {
                m.insert(k.into(), json!(f as i64));
            }
        }
        if is("line") || is("arrow") || is("freedraw") {
            // points may carry a third coordinate or be damaged
            let pts: Vec<Pt> = m
                .get("points")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|p| Some([p.get(0)?.as_f64()?, p.get(1)?.as_f64()?]))
                .collect();
            m.insert("points".into(), json!(pts));
        }
        let mut e: Element = match serde_json::from_value(Value::Object(m)) {
            Ok(e) => e,
            Err(err) => {
                eprintln!("skipping unreadable element: {err}");
                return None;
            }
        };
        if e.id.is_empty() {
            e.id = new_id();
        }
        if ![e.x, e.y, e.width, e.height, e.angle].iter().all(|v| v.is_finite()) {
            return None;
        }
        if e.has_points() {
            if e.points.is_empty() {
                return None;
            }
            // the first point is the element's origin
            let o = e.points[0];
            if o != [0.0, 0.0] && e.angle == 0.0 && e.is_linear() {
                e.x += o[0];
                e.y += o[1];
                e.points.iter_mut().for_each(|p| *p = crate::geom::sub(*p, o));
            }
        }
        for head in [&mut e.start_arrowhead, &mut e.end_arrowhead] {
            let new = match head.as_deref() {
                Some("dot") => "circle",
                Some("crowfoot_one") => "cardinality_one",
                Some("crowfoot_many") => "cardinality_many",
                Some("crowfoot_one_or_many") => "cardinality_one_or_many",
                _ => continue,
            };
            *head = Some(new.into());
        }
        Some(e)
    }

    pub fn to_json(&self) -> Value {
        let mut v = serde_json::to_value(self).expect("elements are plain data");
        let m = v.as_object_mut().expect("elements serialize to objects");
        // the web app reassigns these from the element order when missing
        m.insert("index".into(), Value::Null);
        let nullable: &[&str] = match self.kind {
            Kind::Arrow | Kind::Line => {
                &["startBinding", "endBinding", "startArrowhead", "endArrowhead"]
            }
            Kind::Text => &["containerId"],
            Kind::Image => &["fileId", "crop"],
            Kind::Frame => &["name"],
            _ => &[],
        };
        for k in nullable {
            m.entry(*k).or_insert(Value::Null);
        }
        v
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileData {
    pub mime_type: String,
    pub id: String,
    #[serde(rename = "dataURL")]
    pub data_url: String,
    #[serde(default)]
    pub created: i64,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl FileData {
    pub fn from_bytes(mime: &str, bytes: &[u8]) -> Self {
        use base64::Engine;
        let b64 = base64::engine::general_purpose::STANDARD.encode(bytes);
        FileData {
            mime_type: mime.into(),
            id: new_id(),
            data_url: format!("data:{mime};base64,{b64}"),
            created: now_ms(),
            extra: Map::new(),
        }
    }
    pub fn bytes(&self) -> Option<Vec<u8>> {
        use base64::Engine;
        let (head, body) = self.data_url.split_once(',')?;
        if head.ends_with(";base64") {
            base64::engine::general_purpose::STANDARD.decode(body.trim()).ok()
        } else {
            Some(percent_decode(body))
        }
    }
}

/// The type of an image file, going by its name.
pub fn image_type(path: &std::path::Path) -> Option<&'static str> {
    let ext = path.extension()?.to_string_lossy().to_lowercase();
    Some(match ext.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "bmp" => "image/bmp",
        "svg" => "image/svg+xml",
        _ => return None,
    })
}

fn percent_decode(s: &str) -> Vec<u8> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = (b[i] == b'%')
            .then(|| b.get(i + 1..i + 3))
            .flatten()
            .and_then(|h| std::str::from_utf8(h).ok())
            .and_then(|h| u8::from_str_radix(h, 16).ok());
        match hex {
            Some(v) => {
                out.push(v);
                i += 3;
            }
            None => {
                out.push(b[i]);
                i += 1;
            }
        }
    }
    out
}

pub type Files = BTreeMap<String, Arc<FileData>>;

pub(crate) fn files_from_json(v: &mut Value) -> Files {
    let Value::Object(map) = v.take() else {
        return Files::new();
    };
    map.into_iter()
        .filter_map(|(k, f)| Some((k, Arc::new(serde_json::from_value(f).ok()?))))
        .collect()
}

pub(crate) fn files_to_json(files: &Files) -> Value {
    let entries: Map<String, Value> = files
        .iter()
        .filter_map(|(id, f)| {
            let mut v = serde_json::to_value(&**f).ok()?;
            // the same data can be there under several ids, and the web app goes by this one
            v["id"] = id.as_str().into();
            Some((id.clone(), v))
        })
        .collect();
    Value::Object(entries)
}

#[derive(Clone, Debug, Default)]
pub struct Scene {
    pub elements: Vec<Arc<Element>>,
    pub files: Files,
    pub app_state: Map<String, Value>,
}

pub fn not_a_drawing() -> &'static str {
    crate::lang::plain("app.not_drawing", "This isn't an Excalidraw drawing.")
}

impl Scene {
    /// Parses a file, a clipboard payload or a library's worth of elements.
    pub fn parse(text: &str) -> Result<Scene, String> {
        let mut v: Value = serde_json::from_str(text.trim_start_matches('\u{feff}'))
            .map_err(|e| format!("{} ({e})", not_a_drawing()))?;
        let known = v["type"].as_str().is_some_and(|t| {
            matches!(t, "excalidraw" | "excalidraw/clipboard" | "excalidraw-api/clipboard")
        });
        if !known {
            return Err(not_a_drawing().into());
        }
        let files = files_from_json(&mut v["files"]);
        let raw = v["elements"].as_array().ok_or_else(not_a_drawing)?;
        let elements = raw
            .iter()
            .filter_map(Element::from_json)
            .filter(|e| !e.is_deleted)
            .map(Arc::new)
            .collect::<Vec<_>>();
        if elements.is_empty() && !raw.is_empty() && raw.iter().any(|e| e["isDeleted"] != true) {
            return Err(not_a_drawing().into());
        }
        let app_state = match v["appState"].take() {
            Value::Object(m) => m,
            _ => Map::new(),
        };
        Ok(Scene { elements, files, app_state })
    }

    fn files_json(&self) -> Value {
        let used: Files = self
            .elements
            .iter()
            .filter_map(|e| e.file_id.as_ref())
            .filter_map(|id| Some((id.clone(), self.files.get(id)?.clone())))
            .collect();
        files_to_json(&used)
    }

    pub fn to_file(&self) -> String {
        let v = json!({
            "type": "excalidraw",
            "version": 2,
            "source": "excalidraw-rs",
            "elements": self.elements.iter().map(|e| e.to_json()).collect::<Vec<_>>(),
            "appState": self.app_state,
            "files": self.files_json(),
        });
        serde_json::to_string_pretty(&v).expect("scenes are plain data")
    }

    /// The payload the web app reads and writes on copy and paste.
    pub fn to_clipboard(&self) -> String {
        json!({
            "type": "excalidraw/clipboard",
            "elements": self.elements.iter().map(|e| e.to_json()).collect::<Vec<_>>(),
            "files": self.files_json(),
        })
        .to_string()
    }

    pub fn background(&self) -> &str {
        self.app_state.get("viewBackgroundColor").and_then(Value::as_str).unwrap_or("#ffffff")
    }
}
