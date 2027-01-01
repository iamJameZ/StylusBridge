//! Sticky notes: their looks, and how their text is fitted. A port of Excalidraw's
//! `packages/element/src/stickyNote.ts`.

use crate::geom::*;
use crate::model::Element;
use crate::text;
use chrono::{Datelike, Local, TimeZone};

pub const BACKGROUND: &str = "#ffdf6b";
pub const BACKGROUND_PICKS: [&str; 5] = [BACKGROUND, "#fcc2d7", "#b2f2bb", "#a5d8ff", "#ffd8a8"];
pub const INK: &str = "#1e1e1e";
/// The size of a note made with a click.
pub const SIZE: f64 = 250.0;
pub const MIN_SIZE: f64 = 75.0;
pub const PADDING: f64 = 16.0;
const FOOTER: f64 = 20.0;
/// What the text can't use of a note's height: the date goes below it.
pub const INSET: f64 = PADDING * 2.0 + FOOTER;
const SHADOW: f64 = 3.0;
const MIN_FONT: f64 = 16.0;
const FONT_STEP: f64 = 2.0;

fn clamp_font(size: f64) -> f64 {
    size.clamp(1.0, 512.0)
}

/// The smallest note a line of text of this size fits in.
pub fn min_size(font: i64, size: f64) -> (f64, f64) {
    let line = (clamp_font(size) * text::default_line_height(font)).ceil();
    ((line + PADDING * 2.0).max(MIN_SIZE), (line + INSET).max(MIN_SIZE))
}

/// A note's text, wrapped at the largest size that fits.
pub struct Fit {
    pub text: String,
    pub size: f64,
    pub width: f64,
    pub height: f64,
}

/// Fits a label into a note of this size, at most at the size it was given.
pub fn fit(label: &Element, width: f64, height: f64) -> Fit {
    let (font, lh) = (label.font(), label.line_height());
    let base = clamp_font(label.base_size());
    let min = MIN_FONT.min(base);
    let steps = ((base - min) / FONT_STEP).ceil() as usize;
    let at = |i: usize| {
        let size = if i >= steps { min } else { base - i as f64 * FONT_STEP };
        let text = text::wrap(font, size, label.source_text(), (width - PADDING * 2.0).max(size));
        let (width, height) = text::measure(font, size, lh, &text);
        Fit { text, size, width, height }
    };
    let (mut lo, mut hi) = (0, steps);
    while lo < hi {
        let mid = (lo + hi) / 2;
        let f = at(mid);
        if f.width <= width - PADDING * 2.0 && f.height <= height - INSET {
            hi = mid;
        } else {
            lo = mid + 1;
        }
    }
    at(lo)
}

pub fn corner_radius(e: &Element) -> f64 {
    if e.roundness.is_none() { 0.0 } else { (e.width.min(e.height) * 0.04).min(16.0) }
}

/// The web app's random numbers for things other than strokes.
fn random(seed: i64) -> impl FnMut() -> f64 {
    let mut value = seed as u32;
    move || {
        value = value.wrapping_add(0x6d2b79f5);
        let mut next = value;
        next = (next ^ (next >> 15)).wrapping_mul(next | 1);
        next ^= next.wrapping_add((next ^ (next >> 7)).wrapping_mul(next | 61));
        (next ^ (next >> 14)) as f64 / 4294967296.0
    }
}

fn towards(from: Pt, to: Pt, d: f64) -> Pt {
    let l = dist(from, to);
    if l == 0.0 { from } else { lerp(from, to, (d / l).min(1.0)) }
}

/// The outline of the paper, or of its shadow: slightly off, with a corner that
/// lifts for the roughest look.
pub fn paper(e: &Element, shadow: bool) -> Vec<PathOp> {
    let (w, h) = (e.width, e.height);
    let small = w.min(h);
    let amount = f64::min([0.0, 1.5, 8.0][e.roughness.round().clamp(0.0, 2.0) as usize], small * 0.012);
    let offset = if shadow { SHADOW } else { 0.0 };
    let mut next = random(e.seed + shadow as i64);
    let corners = [[0.0, 0.0], [w, 0.0], [w, h], [0.0, h]].map(|c| {
        let mut jitter = || if amount > 0.0 { (next() * 2.0 - 1.0) * amount } else { 0.0 };
        let (x, y) = (jitter(), jitter());
        [c[0] + offset + x, c[1] + offset + y]
    });
    let radius = corner_radius(e);
    let lifted = (e.roughness == 2.0).then(|| (random(e.seed)() * 4.0) as usize);
    let mut ops: Vec<PathOp> = vec![];
    for (i, p) in corners.into_iter().enumerate() {
        let (before, after) = (corners[(i + 3) % 4], corners[(i + 1) % 4]);
        let r = radius.min(dist(p, before) / 2.0).min(dist(p, after) / 2.0);
        if lifted == Some(i) {
            let reach = (small * 0.18).min(40.0);
            let lift = (small * 0.02).min(5.0) * if shadow { 0.5 } else { 1.0 };
            let tip = [
                p[0] + if i == 1 || i == 2 { -lift } else { lift },
                p[1] + if i >= 2 { -lift } else { lift },
            ];
            let (start, end) = (towards(p, before, reach), towards(p, after, reach));
            ops.push(PathOp::L(start));
            ops.push(PathOp::Q(towards(p, before, reach / 2.0), towards(tip, start, r)));
            ops.push(PathOp::Q(tip, towards(tip, end, r)));
            ops.push(PathOp::Q(towards(p, after, reach / 2.0), end));
        } else {
            ops.push(PathOp::L(towards(p, before, r)));
            ops.push(PathOp::Q(p, towards(p, after, r)));
        }
    }
    if let Some(PathOp::L(p)) = ops.first().cloned() {
        ops[0] = PathOp::M(p);
    }
    ops.push(PathOp::Z);
    ops
}

/// The day a note was made, as shown at its bottom.
pub fn date(e: &Element) -> Option<String> {
    if e.width < MIN_SIZE || e.height < MIN_SIZE {
        return None;
    }
    let day = Local.timestamp_millis_opt(e.created()? as i64).single()?;
    let short = day.format("%-d %b").to_string();
    let fits = e.width - PADDING * 2.0 >= 80.0;
    Some(if fits && day.year() != Local::now().year() { format!("{short} {}", day.year()) } else { short })
}

/// The outlines of the date.
pub fn footer(e: &Element) -> Vec<PathOp> {
    let Some(date) = date(e) else { return vec![] };
    let y = e.height - 14.0 - text::baseline(2, 12.0, 1.25);
    text::outlines(2, 12.0, 1.25, &date, "right", e.width - PADDING)
        .into_iter()
        .map(|op| op.translate([0.0, y]))
        .collect()
}
