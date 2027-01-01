//! Turns elements into paths. A port of Excalidraw's `packages/element/src/shape.ts`.
//!
//! Drawings are in the element's own coordinates: its `x`, `y` is the origin and
//! its rotation isn't applied yet.

use crate::color::{self, Rgba};
use crate::freehand;
use crate::geom::*;
use crate::model::{Crop, Element, Kind};
use crate::note;
use crate::rough::{self, Drawable, Fill, Op, Options, Seg, SetKind};
use crate::text;
use std::f64::consts::PI;

#[derive(Clone, Debug)]
pub enum Paint {
    Fill { color: Rgba, even_odd: bool },
    Stroke { color: Rgba, width: f64, dash: Option<[f64; 2]> },
}

#[derive(Clone, Debug)]
pub enum Item {
    Path { ops: Vec<PathOp>, paint: Paint },
    Image { file: String, w: f64, h: f64, scale: Pt, crop: Option<Crop>, radius: f64 },
}

pub type Drawing = Vec<Item>;

// ------------------------------------------------------------------- bounds

/// The unrotated box of an element relative to its `x`, `y`.
pub fn local_bounds(e: &Element) -> Bounds {
    if e.has_points() {
        Bounds::from_points(centerline(e))
    } else {
        Bounds { x1: 0.0, y1: 0.0, x2: e.width, y2: e.height }
    }
}

/// The unrotated box of an element in the scene.
pub fn unrotated_bounds(e: &Element) -> Bounds {
    local_bounds(e).translate([e.x, e.y])
}

pub fn center(e: &Element) -> Pt {
    unrotated_bounds(e).center()
}

/// The axis-aligned box around an element as it's shown.
pub fn scene_bounds(e: &Element) -> Bounds {
    let c = center(e);
    if e.angle == 0.0 {
        return unrotated_bounds(e);
    }
    let pts = if e.has_points() { centerline(e) } else { outline(e) };
    Bounds::from_points(pts.into_iter().map(|p| rotate(add(p, [e.x, e.y]), c, e.angle)))
}

/// The line a linear or freehand element follows, flattened.
pub fn centerline(e: &Element) -> Vec<Pt> {
    if e.is_elbow() {
        let ops: Vec<PathOp> = elbow_path(&e.points)
            .into_iter()
            .map(|s| match s {
                Seg::M(p) => PathOp::M(p),
                Seg::L(p) => PathOp::L(p),
                Seg::Q(c, p) => PathOp::Q(c, p),
                Seg::C(a, b, p) => PathOp::C(a, b, p),
            })
            .collect();
        return flatten(&ops, 6).concat();
    }
    if e.is_linear() && e.roundness.is_some() && e.points.len() > 2 {
        return flatten(&to_path(&rough::smooth_curve(&e.points)), 12).concat();
    }
    e.points.clone()
}

/// The outline polygon of a closed shape, flattened.
pub fn outline(e: &Element) -> Vec<Pt> {
    let (w, h) = (e.width, e.height);
    match e.kind {
        Kind::Ellipse => {
            let at = |a: f64| [w / 2.0 * (1.0 + a.cos()), h / 2.0 * (1.0 + a.sin())];
            match e.arc.filter(|a| a.sweep < PI * 2.0) {
                Some(a) => {
                    let mut p: Vec<Pt> =
                        (0..=48).map(|i| at(a.start + a.sweep * i as f64 / 48.0)).collect();
                    p.push([w / 2.0, h / 2.0]);
                    p
                }
                None => (0..64).map(|i| at(PI * 2.0 * i as f64 / 64.0)).collect(),
            }
        }
        Kind::Diamond => vec![[w / 2.0, 0.0], [w, h / 2.0], [w / 2.0, h], [0.0, h / 2.0]],
        Kind::Rectangle | Kind::StickyNote | Kind::Other(_) if e.roundness.is_some() => {
            flatten(&round_rect(w, h, corner_radius(w.min(h), e)), 6).concat()
        }
        _ => vec![[0.0, 0.0], [w, 0.0], [w, h], [0.0, h]],
    }
}

/// The outline as it's drawn: `outline` leaves out that a diamond's corners are rounded.
pub fn visible_outline(e: &Element) -> Vec<Pt> {
    if e.kind != Kind::Diamond || e.roundness.is_none() {
        return outline(e);
    }
    let (w, h) = (e.width, e.height);
    let (x, y) = (w / 2.0, h / 2.0);
    let (v, z) = (corner_radius(x, e), corner_radius(y, e));
    use PathOp::*;
    let ops = [
        M([x + v, z]),
        L([w - v, y - z]),
        C([w, y], [w, y], [w - v, y + z]),
        L([x + v, h - z]),
        C([x, h], [x, h], [x - v, h - z]),
        L([v, y + z]),
        C([0.0, y], [0.0, y], [v, y - z]),
        L([x - v, z]),
        C([x, 0.0], [x, 0.0], [x + v, z]),
    ];
    flatten(&ops, 8).concat()
}

pub fn round_rect(w: f64, h: f64, r: f64) -> Vec<PathOp> {
    use PathOp::*;
    vec![
        M([r, 0.0]),
        L([w - r, 0.0]),
        Q([w, 0.0], [w, r]),
        L([w, h - r]),
        Q([w, h], [w - r, h]),
        L([r, h]),
        Q([0.0, h], [0.0, h - r]),
        L([0.0, r]),
        Q([0.0, 0.0], [r, 0.0]),
        Z,
    ]
}

pub fn corner_radius(side: f64, e: &Element) -> f64 {
    if e.kind == Kind::StickyNote {
        return note::corner_radius(e);
    }
    match e.roundness {
        Some(r) if r.kind == 3 => (side * 0.25).min(r.value.unwrap_or(32.0)),
        Some(_) => side * 0.25,
        None => 0.0,
    }
}

/// Whether a line's ends meet, which makes it a fillable shape.
pub fn is_loop(pts: &[Pt]) -> bool {
    pts.len() >= 3 && dist(pts[0], pts[pts.len() - 1]) <= 8.0
}

// ----------------------------------------------------------------- drawings

fn to_path(ops: &[Op]) -> Vec<PathOp> {
    ops.iter()
        .map(|op| match *op {
            Op::Move(p) => PathOp::M(p),
            Op::Line(p) => PathOp::L(p),
            Op::Curve(a, b, p) => PathOp::C(a, b, p),
        })
        .collect()
}

fn dash(e: &Element, width: f64) -> Option<[f64; 2]> {
    match e.stroke_style.as_str() {
        "dashed" => Some([8.0, 8.0 + width]),
        "dotted" => Some([1.5, 6.0 + width]),
        _ => None,
    }
}

fn adjusted_roughness(e: &Element) -> f64 {
    let (max, min) = (e.width.max(e.height), e.width.min(e.height));
    let can_round = matches!(e.kind, Kind::Rectangle | Kind::Diamond | Kind::Line | Kind::Image)
        || (e.kind == Kind::Arrow && !e.is_elbow());
    if (min >= 20.0 && max >= 50.0)
        || (min >= 15.0 && e.roundness.is_some() && can_round)
        || (e.is_linear() && max >= 50.0)
    {
        return e.roughness;
    }
    (e.roughness / if max < 10.0 { 3.0 } else { 2.0 }).min(2.5)
}

fn options(e: &Element, continuous: bool) -> Options {
    let mut o = Options::new(e.seed as i32);
    let solid = e.stroke_style == "solid";
    o.single_stroke = !solid;
    o.stroke_width = e.stroke_width + if solid { 0.0 } else { 0.5 };
    o.fill_weight = e.stroke_width / 2.0;
    o.hachure_gap = e.stroke_width * 4.0;
    o.roughness = adjusted_roughness(e);
    o.preserve_vertices = continuous || e.roughness < 2.0;
    let fillable = match e.kind {
        Kind::Rectangle | Kind::Diamond | Kind::Ellipse | Kind::Other(_) => true,
        Kind::Line | Kind::Freedraw => is_loop(&e.points),
        _ => false,
    };
    if fillable && !color::is_transparent(&e.background_color) {
        o.fill = Some(Fill::parse(&e.fill_style));
    }
    if e.kind == Kind::Ellipse {
        o.curve_fitting = 1.0;
    }
    o
}

struct Style {
    stroke: Rgba,
    fill: Rgba,
    width: f64,
    fill_width: f64,
    dash: Option<[f64; 2]>,
}

fn push(out: &mut Drawing, d: &Drawable, s: &Style) {
    for set in &d.sets {
        let paint = match set.kind {
            SetKind::Path => Paint::Stroke { color: s.stroke, width: s.width, dash: s.dash },
            SetKind::FillPath => Paint::Fill { color: s.fill, even_odd: d.even_odd },
            SetKind::FillSketch => Paint::Stroke { color: s.fill, width: s.fill_width, dash: None },
        };
        out.push(Item::Path { ops: to_path(&set.ops), paint });
    }
}

/// The line around frames, before the theme.
pub const FRAME_LINE: &str = "#bbbbbb";

pub fn frame_name_color(dark: bool) -> Rgba {
    if dark { Rgba(0x7a, 0x7a, 0x7a, 255) } else { Rgba(0x99, 0x99, 0x99, 255) }
}

/// Draws an element. `canvas` is the background colour, which outlined arrowheads show.
pub fn draw(e: &Element, dark: bool, canvas: &str) -> Drawing {
    let stroke = color::resolve(&e.stroke_color, dark);
    let fill = color::resolve(&e.background_color, dark);
    let mut out = vec![];
    let (w, h) = (e.width, e.height);
    let style = |o: &Options| Style {
        stroke,
        fill,
        width: o.stroke_width,
        fill_width: o.fill_weight,
        dash: dash(e, e.stroke_width),
    };
    match &e.kind {
        Kind::Rectangle => {
            let o = options(e, e.roundness.is_some());
            let d = if e.roundness.is_some() {
                let r = corner_radius(w.min(h), e);
                use Seg::*;
                rough::path(
                    &[
                        M([r, 0.0]),
                        L([w - r, 0.0]),
                        Q([w, 0.0], [w, r]),
                        L([w, h - r]),
                        Q([w, h], [w - r, h]),
                        L([r, h]),
                        Q([0.0, h], [0.0, h - r]),
                        L([0.0, r]),
                        Q([0.0, 0.0], [r, 0.0]),
                    ],
                    &o,
                )
            } else {
                rough::rectangle(w, h, &o)
            };
            push(&mut out, &d, &style(&o));
        }
        Kind::Diamond => {
            let o = options(e, e.roundness.is_some());
            let (tx, ry) = ((w / 2.0).floor() + 1.0, (h / 2.0).floor() + 1.0);
            let d = if e.roundness.is_some() {
                let v = corner_radius(tx, e);
                let z = corner_radius(ry, e);
                use Seg::*;
                rough::path(
                    &[
                        M([tx + v, z]),
                        L([w - v, ry - z]),
                        C([w, ry], [w, ry], [w - v, ry + z]),
                        L([tx + v, h - z]),
                        C([tx, h], [tx, h], [tx - v, h - z]),
                        L([v, ry + z]),
                        C([0.0, ry], [0.0, ry], [v, ry - z]),
                        L([tx - v, z]),
                        C([tx, 0.0], [tx, 0.0], [tx + v, z]),
                    ],
                    &o,
                )
            } else {
                rough::polygon(&[[tx, 0.0], [w, ry], [tx, h], [0.0, ry]], &o)
            };
            push(&mut out, &d, &style(&o));
        }
        Kind::Ellipse => {
            let o = options(e, false);
            let d = match e.arc.filter(|a| a.sweep.abs() < PI * 2.0) {
                Some(a) => rough::ellipse_arc([w / 2.0, h / 2.0], w, h, a.start, a.sweep, &o),
                None => rough::ellipse(w / 2.0, h / 2.0, w, h, &o),
            };
            push(&mut out, &d, &style(&o));
        }
        Kind::Line | Kind::Arrow => {
            let o = options(e, e.is_elbow());
            let main = if e.is_elbow() {
                rough::path(&elbow_path(&e.points), &o)
            } else if e.roundness.is_some() {
                rough::curve(&e.points, &o)
            } else if o.fill.is_some() {
                rough::polygon(&e.points, &o)
            } else {
                rough::linear_path(&e.points, &o)
            };
            push(&mut out, &main, &style(&o));
            if e.kind == Kind::Arrow {
                let o = options(e, false);
                let canvas = color::resolve(canvas, dark);
                for (start, head) in [(true, &e.start_arrowhead), (false, &e.end_arrowhead)] {
                    if let Some(head) = head {
                        arrowhead(e, &main, start, head, &o, &style(&o), canvas, &mut out);
                    }
                }
            }
        }
        Kind::Freedraw => {
            if is_loop(&e.points) {
                let mut o = options(e, false);
                o.stroke = false;
                let pts = rough::simplify(&e.points, 0.75);
                push(&mut out, &rough::curve(&pts, &o), &style(&o));
            }
            out.extend(freehand_stroke(e, stroke));
        }
        Kind::Text => {
            let ops = text::outlines_read(
                e.font(),
                e.size(),
                e.line_height(),
                e.shown_text(),
                e.text_align.as_deref().unwrap_or("left"),
                w,
                e.direction(),
            );
            out.push(Item::Path { ops, paint: Paint::Fill { color: stroke, even_odd: false } });
        }
        Kind::Image => {
            if let Some(file) = &e.file_id {
                out.push(Item::Image {
                    file: file.clone(),
                    w,
                    h,
                    scale: e.scale.unwrap_or([1.0, 1.0]),
                    crop: e.crop.clone(),
                    radius: corner_radius(w.min(h), e),
                });
            }
        }
        Kind::Frame => {
            out.push(Item::Path {
                ops: round_rect(w, h, 8f64.min(w.min(h) / 2.0)),
                paint: Paint::Stroke { color: color::resolve(FRAME_LINE, dark), width: 2.0, dash: None },
            });
            let name = e.title();
            let ops = text::outlines(2, 14.0, 1.25, name, "left", 0.0);
            let grey = frame_name_color(dark);
            out.push(Item::Path {
                ops: translate(ops, [0.0, -3.0 - 14.0 * 1.25]),
                paint: Paint::Fill { color: grey, even_odd: false },
            });
        }
        Kind::StickyNote => {
            let fill = if fill.3 == 0 { color::resolve(note::BACKGROUND, dark) } else { fill };
            let mut paint = |ops, color| out.push(Item::Path { ops, paint: Paint::Fill { color, even_odd: false } });
            paint(note::paper(e, true), Rgba(0, 0, 0, 41));
            paint(note::paper(e, false), fill);
            paint(note::footer(e), stroke);
            let edge = Paint::Stroke { color: Rgba(0, 0, 0, 20), width: 0.5, dash: None };
            out.push(Item::Path { ops: note::paper(e, false), paint: edge });
        }
        Kind::Other(_) if e.is_embed() => {
            // web pages aren't shown, only their address
            let shape = Element { kind: Kind::Rectangle, ..e.clone() };
            out = draw(&shape, dark, canvas);
            let label = e.link.as_deref().unwrap_or("Empty web embed");
            let label = label.trim_start_matches("https://").trim_start_matches("http://").trim_end_matches('/');
            let label = text::wrap(2, 16.0, label, (w - 24.0).max(20.0));
            let height = text::measure(2, 16.0, 1.25, &label).1;
            if height < h {
                let ops = text::outlines(2, 16.0, 1.25, &label, "center", w);
                out.push(Item::Path {
                    ops: translate(ops, [0.0, (h - height) / 2.0]),
                    paint: Paint::Fill { color: stroke, even_odd: false },
                });
            }
        }
        Kind::Other(kind) => {
            let grey = color::resolve("#868e96", dark);
            let shape = round_rect(w, h, 8f64.min(w.min(h) / 2.0));
            out.push(Item::Path {
                ops: shape.clone(),
                paint: Paint::Fill { color: color::resolve("#f1f3f5", dark), even_odd: false },
            });
            out.push(Item::Path {
                ops: shape,
                paint: Paint::Stroke { color: grey, width: 1.0, dash: None },
            });
            let label = e.link.as_deref().unwrap_or(kind);
            let label = text::wrap(2, 14.0, label, (w - 16.0).max(20.0));
            let height = text::measure(2, 14.0, 1.25, &label).1;
            let ops = text::outlines(2, 14.0, 1.25, &label, "center", w);
            out.push(Item::Path {
                ops: translate(ops, [0.0, (h - height) / 2.0]),
                paint: Paint::Fill { color: grey, even_odd: false },
            });
        }
    }
    out
}

fn translate(ops: Vec<PathOp>, d: Pt) -> Vec<PathOp> {
    ops.into_iter().map(|op| op.translate(d)).collect()
}

fn freehand_stroke(e: &Element, color: Rgba) -> Option<Item> {
    let streamline = e.stroke_options.as_ref().map_or(0.5, |s| s.streamline);
    let constant = e.stroke_options.as_ref().is_some_and(|s| s.variability == "constant");
    let mid = |a: Pt, b: Pt| lerp(a, b, 0.5);
    if constant {
        let r = e.stroke_width * freehand::CONSTANT_RADIUS_FACTOR;
        let pts = freehand::constant_centerline(&e.points, streamline);
        let first = *pts.first()?;
        let last = *pts.last()?;
        if pts.len() < 2 || Bounds::from_points(pts.iter().copied()).expand(-0.01).is_empty() && first == last {
            let k = 0.5523 * r;
            let [x, y] = first;
            let ops = vec![
                PathOp::M([x + r, y]),
                PathOp::C([x + r, y + k], [x + k, y + r], [x, y + r]),
                PathOp::C([x - k, y + r], [x - r, y + k], [x - r, y]),
                PathOp::C([x - r, y - k], [x - k, y - r], [x, y - r]),
                PathOp::C([x + k, y - r], [x + r, y - k], [x + r, y]),
                PathOp::Z,
            ];
            return Some(Item::Path { ops, paint: Paint::Fill { color, even_odd: false } });
        }
        let mut ops = vec![PathOp::M(first)];
        for w in pts.windows(2).skip(1) {
            ops.push(PathOp::Q(w[0], mid(w[0], w[1])));
        }
        ops.push(PathOp::L(last));
        return Some(Item::Path { ops, paint: Paint::Stroke { color, width: r * 2.0, dash: None } });
    }
    let pressures = (e.simulate_pressure == Some(false) && !e.pressures.is_empty())
        .then_some(e.pressures.as_slice());
    let pts = freehand::variable_outline(&e.points, pressures, e.stroke_width, streamline);
    let first = *pts.first()?;
    let mut ops = vec![PathOp::M(first)];
    for (i, p) in pts.iter().enumerate() {
        ops.push(PathOp::Q(*p, mid(*p, pts[(i + 1) % pts.len()])));
    }
    ops.push(PathOp::L(first));
    ops.push(PathOp::Z);
    Some(Item::Path { ops, paint: Paint::Fill { color, even_odd: false } })
}

fn elbow_path(route: &[Pt]) -> Vec<Seg> {
    let jog = |i: usize| {
        if i < 2 || i + 2 > route.len() {
            return false;
        }
        let Some(&[a, b, c, d]) = route.get(i - 2..i + 2) else { return false };
        dist(b, c) < 1.0
            && dist(a, b) >= 1.0
            && dist(c, d) >= 1.0
            && (b[0] - a[0]) * (d[0] - c[0]) + (b[1] - a[1]) * (d[1] - c[1]) > 0.0
    };
    let pts: Vec<Pt> =
        (0..route.len()).filter(|&i| !jog(i) && !jog(i + 1)).map(|i| route[i]).collect();
    let Some(&first) = pts.first() else { return vec![] };
    let mut out = vec![Seg::M(first)];
    for w in pts.windows(3) {
        let (prev, p, next) = (w[0], w[1], w[2]);
        let r = 16f64.min(dist(p, next) / 2.0).min(dist(p, prev) / 2.0);
        let toward = |q: Pt| {
            if (q[0] - p[0]).abs() > (q[1] - p[1]).abs() {
                [p[0] + r * (q[0] - p[0]).signum(), p[1]]
            } else if q[1] != p[1] {
                [p[0], p[1] + r * (q[1] - p[1]).signum()]
            } else {
                p
            }
        };
        out.push(Seg::L(toward(prev)));
        out.push(Seg::Q(p, toward(next)));
    }
    out.push(Seg::L(pts[pts.len() - 1]));
    out
}

// --------------------------------------------------------------- arrowheads

fn head_size(head: &str) -> f64 {
    match head {
        "arrow" => 25.0,
        "diamond" | "diamond_outline" => 12.0,
        "cardinality_one" | "cardinality_exactly_one" | "cardinality_zero_or_one" => 20.0,
        _ => 15.0,
    }
}

/// In degrees; shrunken arrows open up so they don't collapse into the line.
fn head_angle(head: &str, size: f64) -> f64 {
    match head {
        "bar" => 90.0,
        "arrow" => 20.0 + 10.0 * ((25.0 - size) / 15.0).clamp(0.0, 1.0),
        _ => 25.0,
    }
}

/// How large a head may be when the last segment is too short for it.
fn size_beyond_segment(e: &Element, start: bool, part: &str) -> f64 {
    let p = &e.points;
    let n = p.len();
    if n < 3 {
        return 0.0;
    }
    let (tip, corner, prev) =
        if start { (p[0], p[1], p[2]) } else { (p[n - 1], p[n - 2], p[n - 3]) };
    let (mut length, mut prev_length) = (dist(tip, corner), dist(corner, prev));
    if length == 0.0 || prev_length == 0.0 {
        return 0.0;
    }
    if e.is_elbow() {
        let rounding = 16f64.min(length / 2.0).min(prev_length / 2.0) / 2.0;
        length -= rounding;
        prev_length -= rounding;
    }
    let (a, b) = (sub(tip, corner), sub(corner, prev));
    let turn = ((a[0] * b[0] + a[1] * b[1]) / (length * prev_length)).clamp(-1.0, 1.0).acos();
    let max = (length + prev_length) / 2.0;
    let curved = e.roundness.is_some() && !e.is_elbow();
    let clear = |angle: f64, clearance: f64| {
        let angle = angle.to_radians();
        if turn <= angle {
            f64::INFINITY
        } else {
            (length * turn.sin() - clearance) / (turn - angle).sin()
        }
    };
    let marker = if start { &e.start_arrowhead } else { &e.end_arrowhead };
    if let Some(m) = marker.as_deref().filter(|m| m.starts_with("cardinality_")) {
        if curved {
            return 0.0;
        }
        let bar = |offset: f64| {
            let (s, c) = 25f64.to_radians().sin_cos();
            length / (20.0 * (offset + c + s * (turn / 2.0).tan()))
        };
        let foot = length / 15.0;
        let circle =
            (length - (e.stroke_width - 2.0) * 0.8 / 2.0 - e.stroke_width) / (15.0 * (1.5 + 0.4));
        let scale = match m {
            "cardinality_one" => bar(0.0),
            "cardinality_many" => foot,
            "cardinality_one_or_many" => foot.min(bar(-0.25)),
            "cardinality_exactly_one" => bar(-0.5).min(bar(0.0)),
            "cardinality_zero_or_one" => circle.min(bar(-0.5)),
            _ => foot.min(circle),
        };
        return head_size(part) * scale.min(1.0);
    }
    if part.starts_with("circle") {
        return max;
    }
    if curved {
        return 0.0;
    }
    match part {
        "bar" => max.min(length / (turn / 2.0).tan()),
        "diamond" | "diamond_outline" => length / 2.0,
        "triangle" | "triangle_outline" => max.min(clear(25.0, 0.0)),
        "arrow" => 12.5f64
            .min(max)
            .min(clear(head_angle("arrow", 12.5), e.stroke_width))
            .min(clear(head_angle("arrow", 0.0), e.stroke_width)),
        _ => 0.0,
    }
}

struct HeadPoints {
    tip: Pt,
    left: Pt,
    right: Pt,
    /// Diameter for circles.
    diameter: f64,
    /// The far corner of a diamond.
    back: Pt,
}

fn head_points(e: &Element, shaft: &Drawable, start: bool, part: &str, shift: f64) -> Option<HeadPoints> {
    // solid fills come first, the stroke is the last set
    let ops = &shaft.sets.last()?.ops;
    let i = if start { 1 } else { ops.len().checked_sub(1)? };
    let Op::Curve(p1, p2, p3) = *ops.get(i)? else { return None };
    let p0 = match ops[i - 1] {
        Op::Move(p) | Op::Line(p) | Op::Curve(_, _, p) => p,
    };
    let at = |k: usize| {
        let t = 0.3f64;
        let u = 1.0 - t;
        u.powi(3) * p3[k] + 3.0 * t * u * u * p2[k] + 3.0 * t * t * u * p1[k] + p0[k] * t.powi(3)
    };
    let end = if start { p0 } else { p3 };
    let from = [at(0), at(1)];
    let distance = dist(end, from);
    if distance == 0.0 {
        return None;
    }
    let n = mul(sub(end, from), 1.0 / distance);
    let size = head_size(part);
    let m = e.points.len();
    let length = match (m, start) {
        (0 | 1, _) => 0.0,
        (_, true) => dist(e.points[0], e.points[1]),
        (_, false) => dist(e.points[m - 1], e.points[m - 2]),
    };
    let diamond = part.starts_with("diamond");
    let mut min = size.min(length * if diamond { 0.25 } else { 0.5 });
    if min < size {
        min = size.min(min.max(size_beyond_segment(e, start, part)));
    }
    let tip = sub(end, mul(n, min * shift));
    let base = sub(tip, mul(n, min));
    let angle = head_angle(part, min).to_radians();
    let mut hp = HeadPoints {
        tip,
        left: rotate(base, tip, -angle),
        right: rotate(base, tip, angle),
        diameter: dist(base, tip) + e.stroke_width - 2.0,
        back: tip,
    };
    if part == "cardinality_many" {
        // a crow's foot opens towards the shape
        hp.left = rotate(tip, base, -angle);
        hp.right = rotate(tip, base, angle);
        hp.tip = base;
    }
    if diamond {
        let p = if m < 2 {
            [0.0, 0.0]
        } else if start {
            e.points[1]
        } else {
            e.points[m - 2]
        };
        let d = sub(p, tip);
        let l = d[0].hypot(d[1]);
        if l > 0.0 {
            hp.back = add(tip, mul(d, min * 2.0 / l));
        }
    }
    Some(hp)
}

#[allow(clippy::too_many_arguments)]
fn arrowhead(
    e: &Element,
    shaft: &Drawable,
    start: bool,
    head: &str,
    o: &Options,
    style: &Style,
    canvas: Rgba,
    out: &mut Drawing,
) {
    let mut lo = o.clone();
    lo.fill = None;
    lo.roughness = o.roughness.min(1.0);
    let line_style = Style {
        dash: (e.stroke_style == "dotted").then_some([1.5, 5.0 + e.stroke_width - 1.0]),
        ..*style
    };
    let points = |part: &str, shift: f64| head_points(e, shaft, start, part, shift);
    let solid = Style { dash: None, ..*style };
    let mut line = |a: Pt, b: Pt| push(out, &rough::line(a, b, &lo), &line_style);

    let mut bar = |shift: f64| {
        if let Some(p) = points("cardinality_one", shift) {
            line(p.left, p.right);
        }
    };
    match head {
        "cardinality_one" => return bar(0.0),
        "cardinality_exactly_one" => {
            bar(-0.5);
            return bar(0.0);
        }
        "cardinality_zero_or_one" => bar(-0.5),
        "cardinality_one_or_many" => bar(-0.25),
        _ => {}
    }
    match head {
        "cardinality_many" | "cardinality_one_or_many" | "cardinality_zero_or_many" => {
            if let Some(p) = points("cardinality_many", 0.0) {
                line(p.left, p.tip);
                line(p.right, p.tip);
            }
        }
        _ => {}
    }

    // closed heads are filled along their own, single stroke
    let mut closed = |d: Drawable, fill: Rgba| {
        let ops: Vec<PathOp> = d
            .sets
            .iter()
            .flat_map(|s| to_path(&s.ops))
            .enumerate()
            .map(|(i, op)| match op {
                PathOp::M(p) if i > 0 => PathOp::L(p),
                op => op,
            })
            .collect();
        out.push(Item::Path { ops, paint: Paint::Fill { color: fill, even_odd: false } });
        push(out, &d, &solid);
    };
    let mut co = lo.clone();
    co.single_stroke = true;
    let mut circle = |p: HeadPoints, scale: f64, fill: Rgba| {
        let mut co = co.clone();
        co.roughness = o.roughness.min(0.5);
        let d = p.diameter * scale;
        closed(rough::ellipse(p.tip[0], p.tip[1], d, d, &co), fill);
    };
    let fill = if head.ends_with("_outline") { canvas } else { style.stroke };
    match head {
        "circle" | "circle_outline" => {
            if let Some(p) = points(head, 0.0) {
                circle(p, 1.0, fill);
            }
        }
        "cardinality_zero_or_one" | "cardinality_zero_or_many" => {
            if let Some(p) = points("circle_outline", 1.5) {
                circle(p, 0.8, canvas);
            }
        }
        "triangle" | "triangle_outline" | "diamond" | "diamond_outline" => {
            if let Some(p) = points(head, 0.0) {
                co.preserve_vertices = true;
                let pts = if head.starts_with("triangle") {
                    vec![p.tip, p.left, p.right]
                } else {
                    vec![p.tip, p.left, p.back, p.right]
                };
                closed(rough::polygon(&pts, &co), fill);
            }
        }
        h if h.starts_with("cardinality_") => {}
        _ => {
            if let Some(p) = points(head, 0.0) {
                push(out, &rough::line(p.left, p.tip, &lo), &line_style);
                push(out, &rough::line(p.right, p.tip, &lo), &line_style);
            }
        }
    }
}
