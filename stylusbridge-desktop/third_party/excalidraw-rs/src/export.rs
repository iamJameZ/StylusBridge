//! PNG and SVG export, and what the exports with pages have in common.

use crate::lang::plain;
use crate::color::{self, Rgba};
use crate::geom::*;
use crate::model::{Crop, Element, Files};
use crate::raster::{self, Context, Images};
use crate::shape::{self, Item, Paint};
use std::fmt::Write;
use std::sync::Arc;

#[derive(Clone, Copy, Debug)]
pub struct Settings {
    pub scale: f64,
    pub background: bool,
    pub dark: bool,
    pub padding: f64,
    /// Whether slides for PowerPoint are pictures, instead of shapes that can be changed.
    pub pictures: bool,
    /// Whether each frame gets a page or slide of its own.
    pub each_frame: bool,
    pub paper: Paper,
    /// Whether paper lies on its long side.
    pub landscape: bool,
    /// Whether the drawing goes into the picture, to go on with it later.
    pub drawing: bool,
}

/// How large the pages of a PDF are.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Paper {
    /// As large as what's on them.
    AsDrawn,
    A3,
    A4,
    A5,
    Letter,
    Legal,
    Tabloid,
}

impl Paper {
    pub const ALL: [Paper; 7] = [Paper::AsDrawn, Paper::A3, Paper::A4, Paper::A5, Paper::Letter, Paper::Legal, Paper::Tabloid];

    /// The short and the long side, in points.
    fn sides(self) -> Option<(f64, f64)> {
        let mm = |v: f64| v * 72.0 / 25.4;
        Some(match self {
            Paper::AsDrawn => return None,
            Paper::A3 => (mm(297.0), mm(420.0)),
            Paper::A4 => (mm(210.0), mm(297.0)),
            Paper::A5 => (mm(148.0), mm(210.0)),
            Paper::Letter => (612.0, 792.0),
            Paper::Legal => (612.0, 1008.0),
            Paper::Tabloid => (792.0, 1224.0),
        })
    }
}

impl Settings {
    /// How wide and high the pages of a PDF are, in points. None if that depends on what's on them.
    pub fn page_size(&self) -> Option<(f64, f64)> {
        self.paper.sides().map(|(short, long)| if self.landscape { (long, short) } else { (short, long) })
    }
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            scale: 2.0,
            background: true,
            dark: false,
            padding: 10.0,
            pictures: false,
            each_frame: true,
            paper: Paper::AsDrawn,
            landscape: false,
            drawing: false,
        }
    }
}

pub fn pixmap(
    elements: &[Arc<Element>],
    files: &Files,
    canvas: &str,
    s: &Settings,
) -> Result<tiny_skia::Pixmap, String> {
    if elements.is_empty() {
        return Err(plain("alerts.cannotExportEmptyCanvas", "There is nothing to export.").into());
    }
    let images = Images::default();
    let cx = Context { dark: s.dark, canvas, files, images: &images };
    let bounds = raster::drawn_bounds(elements, &cx).expand(s.padding);
    let bg = s.background.then(|| color::resolve(canvas, s.dark));
    raster::render_scene(elements, bounds, s.scale, bg, &cx)
        .ok_or_else(|| plain("app.too_large", "The image would be too large. Try a smaller scale.").into())
}

pub fn png(
    elements: &[Arc<Element>],
    files: &Files,
    canvas: &str,
    s: &Settings,
) -> Result<Vec<u8>, String> {
    pixmap(elements, files, canvas, s)?.encode_png().map_err(|e| e.to_string())
}

fn num(v: f64) -> String {
    let s = format!("{v:.2}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" { "0".into() } else { s.into() }
}

fn path_data(ops: &[PathOp]) -> String {
    let mut d = String::new();
    let p = |q: Pt| format!("{} {}", num(q[0]), num(q[1]));
    for op in ops {
        let _ = match *op {
            PathOp::M(a) => write!(d, "M{}", p(a)),
            PathOp::L(a) => write!(d, "L{}", p(a)),
            PathOp::Q(a, b) => write!(d, "Q{} {}", p(a), p(b)),
            PathOp::C(a, b, c) => write!(d, "C{} {} {}", p(a), p(b), p(c)),
            PathOp::Z => write!(d, "Z"),
        };
    }
    d
}

fn paint_attr(name: &str, c: Rgba) -> String {
    match c.3 {
        0 => format!("{name}=\"none\""),
        255 => format!("{name}=\"{}\"", c.css()),
        a => format!("{name}=\"{}\" {name}-opacity=\"{}\"", c.css(), num(a as f64 / 255.0)),
    }
}

/// A slide to export, or the whole drawing if it has none.
pub struct Page {
    pub name: String,
    pub bounds: Bounds,
    pub elements: Vec<Arc<Element>>,
}

/// A page for each frame, in the order they're presented. Or one with everything.
pub fn pages(elements: &[Arc<Element>], name: &str, s: &Settings, cx: &Context) -> Result<Vec<Page>, String> {
    if elements.is_empty() {
        return Err(plain("alerts.cannotExportEmptyCanvas", "There is nothing to export.").into());
    }
    let page = |f: &Arc<Element>| Page {
        name: f.title().into(),
        bounds: shape::unrotated_bounds(f),
        elements: crate::present::contents(elements, f),
    };
    let frames = if s.each_frame { crate::present::slides(elements) } else { vec![] };
    let mut pages: Vec<Page> = frames.iter().map(page).collect();
    if pages.is_empty() {
        let bounds = raster::drawn_bounds(elements, cx).expand(s.padding);
        pages.push(Page { name: name.into(), bounds, elements: elements.to_vec() });
    }
    Ok(pages)
}

/// The part of an image that's shown: left, top, width and height, all of it being 1.
pub fn shown_part(crop: &Option<Crop>) -> [f64; 4] {
    match crop {
        Some(c) if [c.width, c.height, c.natural_width, c.natural_height].iter().all(|v| *v > 0.0) => {
            let (w, h) = (c.natural_width, c.natural_height);
            [c.x / w, c.y / h, c.width / w, c.height / h]
        }
        _ => [0.0, 0.0, 1.0, 1.0],
    }
}

/// For XML, without the characters it can't have: a program wouldn't open the file at all.
pub fn escape(s: &str) -> String {
    let fits = |c: &char| !matches!(c, '\0'..='\x08' | '\x0b' | '\x0c' | '\x0e'..='\x1f' | '\u{fffe}' | '\u{ffff}');
    s.chars().filter(fits).collect::<String>().replace('&', "&amp;").replace('"', "&quot;").replace('<', "&lt;").replace('>', "&gt;")
}

pub fn svg(
    elements: &[Arc<Element>],
    files: &Files,
    canvas: &str,
    s: &Settings,
    drawing: Option<&str>,
) -> Result<String, String> {
    if elements.is_empty() {
        return Err(plain("alerts.cannotExportEmptyCanvas", "There is nothing to export.").into());
    }
    let images = Images::default();
    let cx = Context { dark: s.dark, canvas, files, images: &images };
    let b = raster::drawn_bounds(elements, &cx).expand(s.padding);
    let (w, h) = (b.width(), b.height());
    let mut out = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 {0} {1}\" width=\"{2}\" height=\"{3}\">\n",
        num(w),
        num(h),
        num(w * s.scale),
        num(h * s.scale)
    );
    out.extend(drawing.map(crate::embed::for_svg));
    if s.background {
        let c = color::resolve(canvas, s.dark);
        let _ = writeln!(out, "<rect width=\"100%\" height=\"100%\" {}/>", paint_attr("fill", c));
    }
    for (i, e) in elements.iter().enumerate() {
        let origin = [e.x - b.x1, e.y - b.y1];
        // clips are in the drawing's coordinates, outside of the element's transform
        let mut clip = String::new();
        if let Some(hole) = raster::label_hole(e, elements) {
            let r = hole.translate([-b.x1, -b.y1]);
            let _ = write!(
                clip,
                "<mask id=\"m{i}\" maskUnits=\"userSpaceOnUse\" x=\"0\" y=\"0\" width=\"{0}\" height=\"{1}\"><rect width=\"{0}\" height=\"{1}\" fill=\"#fff\"/><rect x=\"{2}\" y=\"{3}\" width=\"{4}\" height=\"{5}\" fill=\"#000\"/></mask>",
                num(w), num(h), num(r.x1), num(r.y1), num(r.width()), num(r.height())
            );
        }
        let frame = e.frame_id.as_ref().and_then(|id| elements.iter().find(|f| f.id == *id));
        if let Some(f) = frame {
            let r = shape::unrotated_bounds(f).translate([-b.x1, -b.y1]);
            let _ = write!(
                clip,
                "<clipPath id=\"c{i}\"><rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\"/></clipPath>",
                num(r.x1), num(r.y1), num(r.width()), num(r.height())
            );
        }
        out.push_str(&clip);
        // a click on it opens its link
        let link = crate::hyperlink::link_of(e).map(crate::hyperlink::completed).filter(|l| crate::hyperlink::can_open(l));
        if let Some(l) = &link {
            let _ = write!(out, "<a href=\"{}\">", escape(l));
        }
        out.push_str("<g");
        if clip.contains("<mask") {
            let _ = write!(out, " mask=\"url(#m{i})\"");
        }
        if frame.is_some() {
            let _ = write!(out, " clip-path=\"url(#c{i})\"");
        }
        if e.opacity < 100.0 {
            let _ = write!(out, " opacity=\"{}\"", num(e.opacity / 100.0));
        }
        let c = shape::local_bounds(e).center();
        let _ = write!(out, "><g transform=\"translate({} {})", num(origin[0]), num(origin[1]));
        if e.angle != 0.0 {
            let _ = write!(out, " rotate({} {} {})", num(e.angle.to_degrees()), num(c[0]), num(c[1]));
        }
        out.push_str("\">\n");
        for (k, item) in shape::draw(e, s.dark, canvas).iter().enumerate() {
            match item {
                Item::Path { ops, paint } => {
                    let attrs = match paint {
                        Paint::Fill { color, even_odd } => format!(
                            "{}{}",
                            paint_attr("fill", *color),
                            if *even_odd { " fill-rule=\"evenodd\"" } else { "" }
                        ),
                        Paint::Stroke { color, width, dash } => format!(
                            "fill=\"none\" {} stroke-width=\"{}\" stroke-linecap=\"round\" stroke-linejoin=\"round\"{}",
                            paint_attr("stroke", *color),
                            num(*width),
                            dash.map_or(String::new(), |d| format!(
                                " stroke-dasharray=\"{} {}\"",
                                num(d[0]),
                                num(d[1])
                            ))
                        ),
                    };
                    let _ = writeln!(out, "<path d=\"{}\" {attrs}/>", path_data(ops));
                }
                Item::Image { file, w, h, scale, crop, radius } => {
                    let Some(f) = files.get(file) else { continue };
                    let (sx, sy) = (scale[0].signum(), scale[1].signum());
                    let view = match crop {
                        Some(c) => (c.x, c.y, c.width, c.height, c.natural_width, c.natural_height),
                        None => (0.0, 0.0, *w, *h, *w, *h),
                    };
                    let _ = writeln!(
                        out,
                        "<clipPath id=\"r{i}_{k}\"><rect width=\"{0}\" height=\"{1}\" rx=\"{2}\"/></clipPath><g clip-path=\"url(#r{i}_{k})\"><g transform=\"translate({3} {4}) scale({sx} {sy})\"><svg width=\"{0}\" height=\"{1}\" viewBox=\"{5} {6} {7} {8}\" preserveAspectRatio=\"none\"><image width=\"{9}\" height=\"{10}\" preserveAspectRatio=\"none\" href=\"{11}\"/></svg></g></g>",
                        num(*w), num(*h), num(*radius),
                        num(if sx < 0.0 { *w } else { 0.0 }), num(if sy < 0.0 { *h } else { 0.0 }),
                        num(view.0), num(view.1), num(view.2), num(view.3), num(view.4), num(view.5),
                        escape(&f.data_url)
                    );
                }
            }
        }
        out.push_str(if link.is_some() { "</g></g></a>\n" } else { "</g></g>\n" });
    }
    out.push_str("</svg>\n");
    Ok(out)
}
