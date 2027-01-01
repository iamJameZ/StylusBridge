//! CSS colour parsing, Excalidraw's palette and its dark-mode colour filter.

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Rgba(pub u8, pub u8, pub u8, pub u8);

impl Rgba {
    pub const TRANSPARENT: Rgba = Rgba(0, 0, 0, 0);
    pub fn css(&self) -> String {
        format!("#{:02x}{:02x}{:02x}", self.0, self.1, self.2)
    }
}

pub const STROKE_PICKS: [&str; 5] = ["#1e1e1e", "#e03131", "#2f9e44", "#1971c2", "#f08c00"];
pub const BACKGROUND_PICKS: [&str; 5] = ["transparent", "#ffc9c9", "#b2f2bb", "#a5d8ff", "#ffec99"];
pub const CANVAS_PICKS: [&str; 5] = ["#ffffff", "#f8f9fa", "#f5faff", "#fffce8", "#fdf8f6"];

/// Rows of the full picker; each entry is a hue with five shades.
pub const PALETTE: [(&str, [&str; 5]); 12] = [
    ("gray", ["#f8f9fa", "#e9ecef", "#ced4da", "#868e96", "#343a40"]),
    ("bronze", ["#f8f1ee", "#eaddd7", "#d2bab0", "#a18072", "#846358"]),
    ("red", ["#fff5f5", "#ffc9c9", "#ff8787", "#fa5252", "#e03131"]),
    ("pink", ["#fff0f6", "#fcc2d7", "#f783ac", "#e64980", "#c2255c"]),
    ("grape", ["#f8f0fc", "#eebefa", "#da77f2", "#be4bdb", "#9c36b5"]),
    ("violet", ["#f3f0ff", "#d0bfff", "#9775fa", "#7950f2", "#6741d9"]),
    ("blue", ["#e7f5ff", "#a5d8ff", "#4dabf7", "#228be6", "#1971c2"]),
    ("cyan", ["#e3fafc", "#99e9f2", "#3bc9db", "#15aabf", "#0c8599"]),
    ("teal", ["#e6fcf5", "#96f2d7", "#38d9a9", "#12b886", "#099268"]),
    ("green", ["#ebfbee", "#b2f2bb", "#69db7c", "#40c057", "#2f9e44"]),
    ("yellow", ["#fff9db", "#ffec99", "#ffd43b", "#fab005", "#f08c00"]),
    ("orange", ["#fff4e6", "#ffd8a8", "#ffa94d", "#fd7e14", "#e8590c"]),
];

pub fn is_transparent(s: &str) -> bool {
    parse(s).is_none_or(|c| c.3 == 0)
}

/// Parses the CSS colours Excalidraw files contain. `None` if not understood.
pub fn parse(s: &str) -> Option<Rgba> {
    let s = s.trim().to_ascii_lowercase();
    if let Some(h) = s.strip_prefix('#') {
        if !h.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        let one = |i: usize| u8::from_str_radix(&h[i..i + 1], 16).map(|v| v * 17).ok();
        let two = |i: usize| u8::from_str_radix(&h[i..i + 2], 16).ok();
        return match h.len() {
            3 => Some(Rgba(one(0)?, one(1)?, one(2)?, 255)),
            4 => Some(Rgba(one(0)?, one(1)?, one(2)?, one(3)?)),
            6 => Some(Rgba(two(0)?, two(2)?, two(4)?, 255)),
            8 => Some(Rgba(two(0)?, two(2)?, two(4)?, two(6)?)),
            _ => None,
        };
    }
    if let Some(body) = s.strip_prefix("rgba(").or_else(|| s.strip_prefix("rgb(")) {
        let v: Vec<f64> = body
            .trim_end_matches(')')
            .split([',', ' ', '/'])
            .filter(|t| !t.is_empty())
            .map(|t| match t.strip_suffix('%') {
                Some(p) => p.parse::<f64>().map(|v| v / 100.0),
                None => t.parse(),
            })
            .collect::<Result<_, _>>()
            .ok()?;
        let a = v.get(3).copied().unwrap_or(1.0);
        return Some(Rgba(
            *v.first()? as u8,
            *v.get(1)? as u8,
            *v.get(2)? as u8,
            (a * 255.0).round() as u8,
        ));
    }
    let hex = match s.as_str() {
        "transparent" => return Some(Rgba::TRANSPARENT),
        "black" => "#000000",
        "white" => "#ffffff",
        "red" => "#ff0000",
        "green" => "#008000",
        "blue" => "#0000ff",
        "yellow" => "#ffff00",
        "orange" => "#ffa500",
        "purple" => "#800080",
        "pink" => "#ffc0cb",
        "gray" | "grey" => "#808080",
        "lightgray" | "lightgrey" => "#d3d3d3",
        "darkgray" | "darkgrey" => "#a9a9a9",
        "brown" => "#a52a2a",
        "cyan" | "aqua" => "#00ffff",
        "magenta" | "fuchsia" => "#ff00ff",
        "lime" => "#00ff00",
        "navy" => "#000080",
        "teal" => "#008080",
        "olive" => "#808000",
        "maroon" => "#800000",
        "silver" => "#c0c0c0",
        "gold" => "#ffd700",
        "tomato" => "#ff6347",
        "coral" => "#ff7f50",
        "salmon" => "#fa8072",
        "indigo" => "#4b0082",
        "violet" => "#ee82ee",
        _ => return None,
    };
    parse(hex)
}

/// `filter: invert(93%) hue-rotate(180deg)`, as the web app does in dark mode.
pub fn dark_filter(c: Rgba) -> Rgba {
    let inv = |v: u8| (v as f64 * 0.07 + (255.0 - v as f64) * 0.93).round() / 255.0;
    let q = |v: f64| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    let [r, g, b] = turn_hue([inv(c.0), inv(c.1), inv(c.2)]).map(q);
    Rgba(r, g, b, c.3)
}

/// What looks like this in dark mode, as near as there is something.
pub fn undo_dark_filter(c: Rgba) -> Rgba {
    // half a turn twice is a whole one
    let q = |v: f64| (((0.93 - v) / 0.86).clamp(0.0, 1.0) * 255.0).round() as u8;
    let [r, g, b] = turn_hue([c.0, c.1, c.2].map(|v| v as f64 / 255.0)).map(q);
    Rgba(r, g, b, c.3)
}

/// By half a turn.
fn turn_hue([r, g, b]: [f64; 3]) -> [f64; 3] {
    let (s, k) = std::f64::consts::PI.sin_cos();
    let m = [
        0.213 + k * 0.787 - s * 0.213,
        0.715 - k * 0.715 - s * 0.715,
        0.072 - k * 0.072 + s * 0.928,
        0.213 - k * 0.213 + s * 0.143,
        0.715 + k * 0.285 + s * 0.14,
        0.072 - k * 0.072 - s * 0.283,
        0.213 - k * 0.213 - s * 0.787,
        0.715 - k * 0.715 + s * 0.715,
        0.072 + k * 0.928 + s * 0.072,
    ];
    [0, 3, 6].map(|i| r * m[i] + g * m[i + 1] + b * m[i + 2])
}

/// Resolves a CSS colour for the given theme; unknown colours become transparent.
pub fn resolve(s: &str, dark: bool) -> Rgba {
    let c = parse(s).unwrap_or(Rgba::TRANSPARENT);
    if dark && c.3 > 0 { dark_filter(c) } else { c }
}
