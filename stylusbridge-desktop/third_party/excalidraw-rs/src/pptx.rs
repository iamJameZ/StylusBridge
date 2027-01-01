//! PowerPoint export: a slide for each frame, with shapes and texts that can be changed there.
//! The lines are the drawing's own, so they look drawn by hand there as well.
//! Or with a picture on each slide, which looks exactly like the drawing.

use crate::color::{self, Rgba};
use crate::editor::label_room;
use crate::export::{Page, escape, shown_part};
use crate::fonts;
use crate::geom::*;
use crate::lang::plain;
use crate::model::{Element, Kind, StrokeOptions};
use crate::raster::{self, Context};
use crate::shape::{self, Item, Paint};
use crate::text;
use std::collections::{BTreeMap, HashSet};
use std::fmt::Write as _;
use std::io::{Cursor, Write as _};
use zip::{ZipWriter, write::SimpleFileOptions};

/// How long the longer side of a slide is: 13 1/3 inches, in the format's units.
const LONG: f64 = 12_192_000.0;
/// The shortest a side may be.
const SHORT: f64 = 914_400.0;
/// The widest a line may be.
const THICK: i64 = 20_116_800;
/// PowerPoint opens nothing with a number from 2^31 on in it. This leaves some room for lines.
const FAR: f64 = (1u64 << 30) as f64;
/// Units in a point.
const POINT: f64 = 12700.0;
/// How many pixels the longer side of a slide has as a picture: sharp on large screens too.
const PIXELS: f64 = 2560.0;

const HEAD: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n";
const SPACES: &str = "xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\" \
    xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\" \
    xmlns:p=\"http://schemas.openxmlformats.org/presentationml/2006/main\"";
const REL: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
/// The group all shapes of a slide are in.
const TREE: &str = "<p:nvGrpSpPr><p:cNvPr id=\"1\" name=\"\"/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr/>";

/// How wide the characters from the space on are in Comic Sans MS, in thousandths of its size.
/// It takes the place of the handwriting, which other computers don't have.
const COMIC: [u16; 95] = [
    299, 238, 424, 843, 693, 820, 654, 388, 366, 366, 530, 480, 277, 417, 249, 512, 610, 450, 610, 610, 610, 610, 610,
    610, 610, 610, 299, 299, 381, 510, 381, 524, 931, 731, 630, 603, 722, 625, 607, 680, 768, 546, 665, 611, 551, 883,
    797, 798, 521, 876, 628, 693, 680, 737, 650, 1040, 724, 635, 693, 376, 550, 376, 581, 627, 556, 512, 593, 514, 587,
    548, 508, 531, 578, 280, 403, 540, 274, 777, 523, 526, 535, 520, 480, 487, 471, 520, 486, 684, 590, 521, 538, 366,
    421, 366, 598,
];

/// A font most computers have that comes close to one of ours. The user's own are used as they are.
fn typeface(font: i64) -> String {
    if font >= fonts::FIRST && !fonts::is_missing(font) {
        return fonts::name(font).unwrap_or_default();
    }
    match font {
        2 | 6 | 9 | 10 => "Arial",
        3 | 8 => "Consolas",
        7 => "Impact",
        _ => "Comic Sans MS",
    }
    .into()
}

/// How much smaller a text has to be in that font to take as much room as in ours.
fn shrink(e: &Element) -> f64 {
    let font = e.font();
    if font >= fonts::FIRST && !fonts::is_missing(font) {
        return 1.0;
    }
    let face = typeface(font);
    let width = |line: &str| match &*face {
        "Comic Sans MS" => line.chars().map(|c| match (c as usize).checked_sub(32).and_then(|i| COMIC.get(i)) {
            Some(w) => *w as f64 / 1000.0,
            None => text::line_width(font, 1.0, c.encode_utf8(&mut [0; 4])),
        }).sum(),
        "Arial" => text::line_width(2, 1.0, line),
        "Consolas" => line.chars().count() as f64 * 0.55,
        _ => 0.0,
    };
    let ratio = |line: &str| text::line_width(font, 1.0, line) / width(line).max(0.01);
    e.shown_text().lines().filter(|l| !l.trim().is_empty()).map(ratio).fold(1.0, f64::min).max(0.5)
}

fn color(c: Rgba, opacity: f64) -> String {
    let a = c.3 as f64 / 255.0 * opacity;
    if a <= 0.0 {
        return "<a:noFill/>".into();
    }
    let alpha = if a < 0.999 { format!("<a:alpha val=\"{}\"/>", (a * 1e5) as i64) } else { String::new() };
    format!("<a:solidFill><a:srgbClr val=\"{:02X}{:02X}{:02X}\">{alpha}</a:srgbClr></a:solidFill>", c.0, c.1, c.2)
}

/// A line of text, which has no other breaks.
fn xml_text(s: &str) -> String {
    escape(&s.chars().filter(|c| *c >= ' ' || *c == '\t').collect::<String>())
}

/// Something with one fill and one line, as shapes have there.
#[derive(Default)]
struct Part {
    fill: Option<Rgba>,
    line: Option<(Rgba, f64, Option<[f64; 2]>)>,
    /// Paths, and whether they're filled or drawn as a line.
    paths: Vec<(Vec<PathOp>, bool)>,
}

/// Puts what's drawn into as few shapes as possible.
fn parts(e: &Element, items: Vec<Item>) -> Vec<Part> {
    let shape = holds_text(e);
    let mut out: Vec<Part> = vec![];
    let mut lines: Vec<Part> = vec![];
    for i in items {
        let Item::Path { mut ops, paint } = i else { continue };
        // ellipses, also at the ends of arrows, are traced twice. There, that makes a hole
        if matches!(paint, Paint::Fill { .. }) && matches!(e.kind, Kind::Ellipse | Kind::Arrow) {
            let again = ops.iter().skip(1).position(|o| matches!(o, PathOp::M(_)));
            ops.truncate(again.map_or(ops.len(), |i| i + 1));
        }
        match paint {
            Paint::Fill { color, .. } | Paint::Stroke { color, .. } if color.3 == 0 => {}
            // what covers a line has to be a shape of its own
            Paint::Fill { color, .. } => match out.last_mut().filter(|p| {
                p.fill.is_none_or(|f| f == color) && p.line.is_none_or(|l| l.0 == color)
            }) {
                Some(p) => {
                    p.fill = Some(color);
                    p.paths.push((ops, true));
                }
                None => out.push(Part { fill: Some(color), line: None, paths: vec![(ops, true)] }),
            },
            // the lines a shape is filled with
            Paint::Stroke { color, width, .. } if width < e.stroke_width && e.kind != Kind::StickyNote => {
                lines.push(Part { fill: None, line: Some((color, width, None)), paths: vec![(ops, false)] });
            }
            Paint::Stroke { color, width, dash } => {
                let line = (color, width, dash);
                match out.last_mut().filter(|p| p.line.is_none_or(|l| l == line)) {
                    Some(p) => {
                        p.line = Some(line);
                        p.paths.push((ops, false));
                    }
                    None => out.push(Part { fill: None, line: Some(line), paths: vec![(ops, false)] }),
                }
            }
        }
    }
    if shape && out.last().is_none_or(|p| p.fill.is_none()) {
        // so that it can be given a colour there
        if out.is_empty() {
            out.push(Part::default());
        }
        let area = shape::visible_outline(e);
        let mut ops: Vec<_> = area.iter().map(|p| PathOp::L(*p)).collect();
        if let Some(p) = area.first() {
            ops[0] = PathOp::M(*p);
            ops.push(PathOp::Z);
        }
        out.last_mut().expect("just added").paths.insert(0, (ops, true));
    }
    lines.extend(out);
    lines
}

/// Pen strokes that get thicker and thinner are outlines, which can't cross themselves there.
/// So this makes them a line as wide as they are on average.
fn even_line(e: &Element, mut items: Vec<Item>, cx: &Context) -> Vec<Item> {
    let Some(Item::Path { ops, paint: Paint::Fill { .. } }) = items.last() else { return items };
    let area: f64 = flatten(ops, 2).iter().map(|p| signed_area(p).abs()).sum();
    let streamline = e.stroke_options.as_ref().map_or(0.5, |s| s.streamline);
    let options = Some(StrokeOptions { variability: "constant".into(), streamline });
    let line = shape::draw(&Element { stroke_options: options, ..e.clone() }, cx.dark, cx.canvas).pop();
    // a dot stays as it is
    if let Some(Item::Path { ops, paint: Paint::Stroke { color, .. } }) = line {
        let length: f64 = flatten(&ops, 2).iter().flat_map(|l| l.windows(2)).map(|p| dist(p[0], p[1])).sum();
        let width = (area / length.max(1.0)).clamp(e.stroke_width * 0.5, e.stroke_width * 5.0);
        items.pop();
        items.push(Item::Path { ops, paint: Paint::Stroke { color, width, dash: None } });
    }
    items
}

/// Whether its text is a part of it there too.
fn holds_text(e: &Element) -> bool {
    matches!(e.kind, Kind::Rectangle | Kind::Diamond | Kind::Ellipse | Kind::StickyNote)
}

struct Slide<'a, 'b> {
    page: &'a Page,
    files: &'a mut Pictures<'b>,
    cx: &'a Context<'b>,
    /// Units in a pixel of the drawing, and where that starts.
    k: f64,
    at: Pt,
    id: usize,
    /// The pictures on it.
    used: Vec<usize>,
}

/// The images in the file, by their names in the drawing: a number and an ending.
struct Pictures<'b> {
    cx: &'b Context<'b>,
    known: BTreeMap<String, Option<usize>>,
    all: Vec<(&'static str, Vec<u8>)>,
}

impl Pictures<'_> {
    fn get(&mut self, file: &str) -> Option<usize> {
        if let Some(n) = self.known.get(file) {
            return *n;
        }
        let made = self.make(file).map(|p| {
            self.all.push(p);
            self.all.len()
        });
        self.known.insert(file.into(), made);
        made
    }
    fn make(&self, file: &str) -> Option<(&'static str, Vec<u8>)> {
        let bytes = self.cx.files.get(file)?.bytes()?;
        let kind = image::guess_format(&bytes).ok();
        match kind {
            Some(image::ImageFormat::Png) => return Some(("png", bytes)),
            Some(image::ImageFormat::Gif) => return Some(("gif", bytes)),
            Some(image::ImageFormat::Jpeg) if raster::plain_jpeg(&bytes).is_some() => return Some(("jpeg", bytes)),
            _ => {}
        }
        Some(("png", self.cx.images.get(file, self.cx.files)?.encode_png().ok()?))
    }
}

impl Slide<'_, '_> {
    fn units(&self, v: f64) -> i64 {
        (v * self.k).round() as i64
    }

    fn name(&mut self, name: &str) -> String {
        self.id += 1;
        format!("<p:cNvPr id=\"{0}\" name=\"{name} {0}\"/>", self.id)
    }

    /// Where a box of the drawing goes, turned about its middle.
    fn place(&self, b: Bounds, angle: f64, more: &str) -> String {
        let turn = (angle.to_degrees().rem_euclid(360.0) * 60000.0) as i64;
        let turn = if turn == 0 { String::new() } else { format!(" rot=\"{turn}\"") };
        let x = (self.at[0] + (b.x1 - self.page.bounds.x1) * self.k).round() as i64;
        let y = (self.at[1] + (b.y1 - self.page.bounds.y1) * self.k).round() as i64;
        let (w, h) = (self.units(b.width()), self.units(b.height()));
        format!("<a:xfrm{turn}{more}><a:off x=\"{x}\" y=\"{y}\"/><a:ext cx=\"{w}\" cy=\"{h}\"/></a:xfrm>")
    }

    fn part(&mut self, e: &Element, b: Bounds, p: &Part, body: &str) -> String {
        let (w, h) = (self.units(b.width()), self.units(b.height()));
        let mut paths = String::new();
        for (ops, filled) in &p.paths {
            let how = if *filled { "stroke=\"0\"" } else { "fill=\"none\"" };
            let _ = write!(paths, "<a:path w=\"{w}\" h=\"{h}\" {how} extrusionOk=\"0\">");
            let pt = |p: Pt| format!("<a:pt x=\"{}\" y=\"{}\"/>", self.units(p[0] - b.x1), self.units(p[1] - b.y1));
            for op in ops {
                let _ = match *op {
                    PathOp::M(p) => write!(paths, "<a:moveTo>{}</a:moveTo>", pt(p)),
                    PathOp::L(p) => write!(paths, "<a:lnTo>{}</a:lnTo>", pt(p)),
                    PathOp::Q(c, p) => write!(paths, "<a:quadBezTo>{}{}</a:quadBezTo>", pt(c), pt(p)),
                    PathOp::C(c, d, p) => write!(paths, "<a:cubicBezTo>{}{}{}</a:cubicBezTo>", pt(c), pt(d), pt(p)),
                    PathOp::Z => write!(paths, "<a:close/>"),
                };
            }
            paths += "</a:path>";
        }
        let opacity = e.opacity / 100.0;
        let line = p.line.map_or("<a:ln><a:noFill/></a:ln>".into(), |(c, width, dash)| {
            let dash = dash.map_or(String::new(), |d| {
                // in thousandths of a percent of the line's width. The round ends are a part of it there
                let [d, s] = [d[0] + width, d[1] - width].map(|v| (v / width * 1e5) as i64);
                format!("<a:custDash><a:ds d=\"{d}\" sp=\"{s}\"/></a:custDash>")
            });
            format!("<a:ln w=\"{}\" cap=\"rnd\">{}{dash}<a:round/></a:ln>", self.units(width).min(THICK), color(c, opacity))
        });
        // where arrows can be attached
        let sites = if holds_text(e) {
            [("16200000", "hc", "t"), ("10800000", "l", "vc"), ("5400000", "hc", "b"), ("0", "r", "vc")]
                .map(|(a, x, y)| format!("<a:cxn ang=\"{a}\"><a:pos x=\"{x}\" y=\"{y}\"/></a:cxn>"))
                .concat()
        } else {
            String::new()
        };
        let kind = match e.kind {
            Kind::Rectangle => "Rectangle",
            Kind::Diamond => "Diamond",
            Kind::Ellipse => "Ellipse",
            Kind::Arrow => "Arrow",
            Kind::Line => "Line",
            Kind::StickyNote => "Note",
            _ => "Drawing",
        };
        format!(
            "<p:sp><p:nvSpPr>{}<p:cNvSpPr/><p:nvPr/></p:nvSpPr><p:spPr>{}<a:custGeom><a:avLst/><a:gdLst/><a:ahLst/>\
             <a:cxnLst>{sites}</a:cxnLst><a:rect l=\"0\" t=\"0\" r=\"r\" b=\"b\"/><a:pathLst>{paths}</a:pathLst></a:custGeom>\
             {}{line}</p:spPr>{body}</p:sp>",
            self.name(kind),
            self.place(b.translate([e.x, e.y]), e.angle, ""),
            p.fill.map_or("<a:noFill/>".into(), |c| color(c, opacity)),
        )
    }

    /// A text, `insets` being the room left around it: left, top, right and bottom.
    fn body(&self, t: &Element, wrap: bool, anchor: &str, insets: [f64; 4]) -> String {
        let size = t.size() * self.k / POINT;
        let sz = ((size * shrink(t) * 100.0) as i64).clamp(100, 400_000);
        let spacing = ((size * t.line_height() * 100.0) as i64).clamp(0, 158_400);
        let align = match t.text_align.as_deref() {
            Some("center") => "ctr",
            Some("right") => "r",
            _ => "l",
        };
        let face = xml_text(&typeface(t.font()));
        let ink = color(color::resolve(&t.stroke_color, self.cx.dark), t.opacity / 100.0);
        let run = format!("sz=\"{sz}\">{ink}<a:latin typeface=\"{face}\"/><a:cs typeface=\"{face}\"/>");
        let mut out = format!(
            "<p:txBody><a:bodyPr wrap=\"{}\" lIns=\"{}\" tIns=\"{}\" rIns=\"{}\" bIns=\"{}\" anchor=\"{anchor}\"><a:noAutofit/></a:bodyPr><a:lstStyle/>",
            if wrap { "square" } else { "none" },
            self.units(insets[0]), self.units(insets[1]), self.units(insets[2]), self.units(insets[3]),
        );
        for l in if wrap { t.source_text() } else { t.shown_text() }.split('\n') {
            let rtl = if t.direction().unwrap_or_else(|| text::is_rtl(l)) { " rtl=\"1\"" } else { "" };
            let _ = write!(out, "<a:p><a:pPr algn=\"{align}\"{rtl}><a:lnSpc><a:spcPts val=\"{spacing}\"/></a:lnSpc></a:pPr>");
            if !l.trim().is_empty() {
                let _ = write!(out, "<a:r><a:rPr {run}</a:rPr><a:t>{}</a:t></a:r>", xml_text(l));
            }
            let _ = write!(out, "<a:endParaRPr {run}</a:endParaRPr></a:p>");
        }
        out + "</p:txBody>"
    }

    fn text(&mut self, t: &Element) -> String {
        let b = shape::unrotated_bounds(t);
        // an arrow leaves a gap for its label
        let label = t.container_id.as_ref().is_some_and(|c| {
            self.page.elements.iter().any(|e| e.id == *c && e.kind == Kind::Arrow)
        });
        let pad = if label { 5.0 } else { 0.0 };
        let fill = if label { color(color::resolve(self.cx.canvas, self.cx.dark), 1.0) } else { "<a:noFill/>".into() };
        let wrap = t.auto_resize == Some(false) || label;
        format!(
            "<p:sp><p:nvSpPr>{}<p:cNvSpPr txBox=\"1\"/><p:nvPr/></p:nvSpPr><p:spPr>{}<a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom>{fill}</p:spPr>{}</p:sp>",
            self.name("Text"),
            self.place(b.expand(pad), t.angle, ""),
            self.body(t, wrap, "t", [pad; 4]),
        )
    }

    /// The text in a shape.
    fn label(&self, e: &Element, t: &Element) -> String {
        let side = ((e.width - label_room(&e.kind, e.width)) / 2.0).max(0.0);
        let (above, below) = (t.y - e.y, e.y + e.height - t.y - t.height);
        let (anchor, top, bottom) = match t.vertical_align.as_deref() {
            Some("top") => ("t", above, 0.0),
            Some("bottom") => ("b", 0.0, below),
            _ => ("ctr", (above - below).max(0.0), (below - above).max(0.0)),
        };
        self.body(t, true, anchor, [side, top, side, bottom])
    }

    fn image(&mut self, e: &Element, i: &Item) -> String {
        let Item::Image { file, w, h, scale, crop, radius } = i else { return String::new() };
        let b = Bounds { x1: e.x, y1: e.y, x2: e.x + w.max(1.0), y2: e.y + h.max(1.0) };
        let Some(n) = self.files.get(file) else {
            let grey = Part { fill: Some(Rgba(0xce, 0xd4, 0xda, 160)), line: None, paths: vec![(shape::round_rect(*w, *h, *radius), true)] };
            return self.part(e, b.translate([-e.x, -e.y]), &grey, "");
        };
        if !self.used.contains(&n) {
            self.used.push(n);
        }
        let [x, y, pw, ph] = shown_part(crop);
        let [l, t, r, bottom] = [x, y, 1.0 - x - pw, 1.0 - y - ph].map(|v| (v * 1e5).round() as i64);
        let flip = |s: f64, name: &str| if s < 0.0 { format!(" {name}=\"1\"") } else { String::new() };
        let flip = flip(scale[0], "flipH") + &flip(scale[1], "flipV");
        let alpha = if e.opacity < 100.0 { format!("<a:alphaModFix amt=\"{}\"/>", (e.opacity * 1000.0) as i64) } else { String::new() };
        let round = if *radius > 0.0 {
            // as a part of the shorter side
            let r = (radius / w.min(*h).max(1.0) * 1e5) as i64;
            format!("<a:prstGeom prst=\"roundRect\"><a:avLst><a:gd name=\"adj\" fmla=\"val {r}\"/></a:avLst></a:prstGeom>")
        } else {
            "<a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom>".into()
        };
        format!(
            "<p:pic><p:nvPicPr>{}<p:cNvPicPr><a:picLocks noChangeAspect=\"1\"/></p:cNvPicPr><p:nvPr/></p:nvPicPr>\
             <p:blipFill><a:blip r:embed=\"rId{}\">{alpha}</a:blip><a:srcRect l=\"{l}\" t=\"{t}\" r=\"{r}\" b=\"{bottom}\"/>\
             <a:stretch><a:fillRect/></a:stretch></p:blipFill><p:spPr>{}{round}</p:spPr></p:pic>",
            self.name("Picture"),
            n + 1,
            self.place(b, e.angle, &flip),
        )
    }

    fn element(&mut self, e: &Element) -> String {
        let items = shape::draw(e, self.cx.dark, self.cx.canvas);
        let items = if e.kind == Kind::Freedraw { even_line(e, items, self.cx) } else { items };
        if let Some(i) = items.first().filter(|i| matches!(i, Item::Image { .. })) {
            return self.image(e, i);
        }
        let label = holds_text(e).then(|| self.page.elements.iter().find(|t| t.container_id.as_ref() == Some(&e.id))).flatten();
        let label = label.map_or(String::new(), |t| self.label(e, t));
        let parts = parts(e, items);
        // lines that are level need some height too
        let b = shape::local_bounds(e);
        let more = |side: f64| ((1.0 - side) / 2.0).max(0.0);
        let (x, y) = (more(b.width()), more(b.height()));
        let b = Bounds { x1: b.x1 - x, y1: b.y1 - y, x2: b.x2 + x, y2: b.y2 + y };
        let count = parts.len();
        let shapes: String = parts
            .iter()
            .enumerate()
            .map(|(i, p)| self.part(e, b, p, if i + 1 == count { &label } else { "" }))
            .collect();
        if count < 2 {
            return shapes;
        }
        let place = self.place(b.translate([e.x, e.y]), 0.0, "");
        let inner = place.replace("a:off", "a:chOff").replace("a:ext", "a:chExt");
        let inner = inner.replace("<a:xfrm>", "").replace("</a:xfrm>", "");
        let place = place.replace("</a:xfrm>", &(inner + "</a:xfrm>"));
        let name = self.name("Group");
        format!("<p:grpSp><p:nvGrpSpPr>{name}<p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr>{place}</p:grpSpPr>{shapes}</p:grpSp>")
    }

    /// Whether a shape is too large for PowerPoint, as one that reaches far over a small frame.
    fn too_large(&self) -> bool {
        let from = [self.page.bounds.x1, self.page.bounds.y1];
        self.page.elements.iter().map(|e| shape::unrotated_bounds(e)).any(|b| {
            [b.x1 - from[0], b.x2 - from[0], b.y1 - from[1], b.y2 - from[1], b.width(), b.height()].iter().any(|v| v.abs() * self.k > FAR)
        })
    }

    /// All of the slide as one picture. Who can't see it hears its texts.
    fn picture(&mut self) -> Result<String, String> {
        let page = self.page;
        if page.elements.is_empty() {
            return Ok(String::new());
        }
        let b = page.bounds;
        let scale = PIXELS / b.width().max(b.height()).max(1.0);
        let too_large = || plain("app.too_large", "The image would be too large. Try a smaller scale.").to_string();
        let p = raster::render_scene(&page.elements, b, scale, None, self.cx).ok_or_else(too_large)?;
        let area = Bounds { x2: b.x1 + p.width() as f64 / scale, y2: b.y1 + p.height() as f64 / scale, ..b };
        self.files.all.push(("png", p.encode_png().map_err(|e| e.to_string())?));
        let n = self.files.all.len();
        self.used.push(n);
        let texts: Vec<_> = page.elements.iter().filter(|e| e.is_text()).map(|e| e.source_text().replace('\n', " ")).collect();
        self.id += 1;
        Ok(format!(
            "<p:pic><p:nvPicPr><p:cNvPr id=\"{0}\" name=\"Picture {0}\" descr=\"{1}\"/><p:cNvPicPr><a:picLocks noChangeAspect=\"1\"/></p:cNvPicPr>\
             <p:nvPr/></p:nvPicPr><p:blipFill><a:blip r:embed=\"rId{2}\"/><a:stretch><a:fillRect/></a:stretch></p:blipFill>\
             <p:spPr>{3}<a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom></p:spPr></p:pic>",
            self.id,
            xml_text(&texts.join(". ")),
            n + 1,
            self.place(area, 0.0, ""),
        ))
    }

    fn all(&mut self) -> String {
        let page = self.page;
        let holders: HashSet<&str> = page.elements.iter().filter(|e| holds_text(e)).map(|e| e.id.as_str()).collect();
        let mut out = String::new();
        for e in &page.elements {
            out += &match &e.container_id {
                Some(c) if holders.contains(c.as_str()) => continue,
                _ if e.is_text() => self.text(e),
                _ => self.element(e),
            };
        }
        out
    }
}

/// The width and height of the slides: as most frames are.
pub fn slide_size(pages: &[Page]) -> (f64, f64) {
    let shape = |p: &Page| p.bounds.width().max(1.0) / p.bounds.height().max(1.0);
    let like = |a: f64| pages.iter().filter(|p| (shape(p) / a - 1.0).abs() < 0.02).count();
    let mut best = shape(&pages[0]);
    for p in pages {
        if like(shape(p)) > like(best) {
            best = shape(p);
        }
    }
    if best >= 1.0 { (LONG, (LONG / best).max(SHORT)) } else { ((LONG * best).max(SHORT), LONG) }
}

fn relations(all: &[(String, &str, String)]) -> String {
    let mut out = format!("{HEAD}<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">");
    for (id, kind, target) in all {
        let _ = write!(out, "<Relationship Id=\"{id}\" Type=\"{REL}/{kind}\" Target=\"{target}\"/>");
    }
    out + "</Relationships>"
}

/// `pictures` has each slide be one picture, instead of shapes that can be changed.
pub fn pptx(pages: &[Page], background: bool, pictures: bool, cx: &Context) -> Result<Vec<u8>, String> {
    let (w, h) = slide_size(pages);
    let mut files = Pictures { cx, known: BTreeMap::new(), all: vec![] };
    let mut zip = ZipWriter::new(Cursor::new(vec![]));
    let mut add = |name: &str, data: &[u8]| -> Result<(), String> {
        zip.start_file(name, SimpleFileOptions::default()).map_err(|e| e.to_string())?;
        zip.write_all(data).map_err(|e| e.to_string())
    };

    let mut types = String::new();
    let mut list = String::new();
    let mut links = vec![
        ("rId1".into(), "slideMaster", "slideMasters/slideMaster1.xml".into()),
        ("rId2".into(), "theme", "theme/theme1.xml".into()),
    ];
    let mut slides = vec![];
    for (i, page) in pages.iter().enumerate() {
        let n = i + 1;
        let (pw, ph) = (page.bounds.width().max(1.0), page.bounds.height().max(1.0));
        let k = (w / pw).min(h / ph);
        let at = [(w - pw * k) / 2.0, (h - ph * k) / 2.0];
        let mut s = Slide { page, files: &mut files, cx, k, at, id: 1, used: vec![] };
        let shapes = if pictures || s.too_large() { s.picture()? } else { s.all() };
        let bg = if background {
            let c = color(color::resolve(cx.canvas, cx.dark), 1.0);
            format!("<p:bg><p:bgPr>{c}<a:effectLst/></p:bgPr></p:bg>")
        } else {
            String::new()
        };
        let xml = format!(
            "{HEAD}<p:sld {SPACES}><p:cSld name=\"{}\">{bg}<p:spTree>{TREE}{shapes}</p:spTree></p:cSld>\
             <p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr></p:sld>",
            xml_text(&page.name)
        );
        slides.push((xml, std::mem::take(&mut s.used)));
        let _ = write!(
            types,
            "<Override PartName=\"/ppt/slides/slide{n}.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.presentationml.slide+xml\"/>"
        );
        let _ = write!(list, "<p:sldId id=\"{}\" r:id=\"rId{}\"/>", 255 + n, n + 2);
        links.push((format!("rId{}", n + 2), "slide", format!("slides/slide{n}.xml")));
    }

    let kind = "application/vnd.openxmlformats-officedocument";
    add("[Content_Types].xml", format!(
        "{HEAD}<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\">\
         <Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/>\
         <Default Extension=\"xml\" ContentType=\"application/xml\"/><Default Extension=\"png\" ContentType=\"image/png\"/>\
         <Default Extension=\"jpeg\" ContentType=\"image/jpeg\"/><Default Extension=\"gif\" ContentType=\"image/gif\"/>\
         <Override PartName=\"/ppt/presentation.xml\" ContentType=\"{kind}.presentationml.presentation.main+xml\"/>\
         <Override PartName=\"/ppt/slideMasters/slideMaster1.xml\" ContentType=\"{kind}.presentationml.slideMaster+xml\"/>\
         <Override PartName=\"/ppt/slideLayouts/slideLayout1.xml\" ContentType=\"{kind}.presentationml.slideLayout+xml\"/>\
         <Override PartName=\"/ppt/theme/theme1.xml\" ContentType=\"{kind}.theme+xml\"/>{types}</Types>"
    ).as_bytes())?;
    add("_rels/.rels", relations(&[("rId1".into(), "officeDocument", "ppt/presentation.xml".into())]).as_bytes())?;
    add("ppt/presentation.xml", format!(
        "{HEAD}<p:presentation {SPACES}><p:sldMasterIdLst><p:sldMasterId id=\"2147483648\" r:id=\"rId1\"/></p:sldMasterIdLst>\
         <p:sldIdLst>{list}</p:sldIdLst><p:sldSz cx=\"{}\" cy=\"{}\"/><p:notesSz cx=\"6858000\" cy=\"9144000\"/></p:presentation>",
        w as i64, h as i64
    ).as_bytes())?;
    add("ppt/_rels/presentation.xml.rels", relations(&links).as_bytes())?;
    add("ppt/slideMasters/slideMaster1.xml", format!(
        "{HEAD}<p:sldMaster {SPACES}><p:cSld><p:bg><p:bgPr><a:solidFill><a:schemeClr val=\"bg1\"/></a:solidFill><a:effectLst/></p:bgPr></p:bg>\
         <p:spTree>{TREE}</p:spTree></p:cSld><p:clrMap bg1=\"lt1\" tx1=\"dk1\" bg2=\"lt2\" tx2=\"dk2\" accent1=\"accent1\" accent2=\"accent2\" \
         accent3=\"accent3\" accent4=\"accent4\" accent5=\"accent5\" accent6=\"accent6\" hlink=\"hlink\" folHlink=\"folHlink\"/>\
         <p:sldLayoutIdLst><p:sldLayoutId id=\"2147483649\" r:id=\"rId1\"/></p:sldLayoutIdLst></p:sldMaster>"
    ).as_bytes())?;
    add("ppt/slideMasters/_rels/slideMaster1.xml.rels", relations(&[
        ("rId1".into(), "slideLayout", "../slideLayouts/slideLayout1.xml".into()),
        ("rId2".into(), "theme", "../theme/theme1.xml".into()),
    ]).as_bytes())?;
    add("ppt/slideLayouts/slideLayout1.xml", format!(
        "{HEAD}<p:sldLayout {SPACES} type=\"blank\" preserve=\"1\"><p:cSld name=\"Blank\"><p:spTree>{TREE}</p:spTree></p:cSld>\
         <p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr></p:sldLayout>"
    ).as_bytes())?;
    let master = ("rId1".into(), "slideMaster", "../slideMasters/slideMaster1.xml".into());
    add("ppt/slideLayouts/_rels/slideLayout1.xml.rels", relations(&[master]).as_bytes())?;
    add("ppt/theme/theme1.xml", theme().as_bytes())?;
    for (i, (xml, used)) in slides.iter().enumerate() {
        add(&format!("ppt/slides/slide{}.xml", i + 1), xml.as_bytes())?;
        let mut links = vec![("rId1".into(), "slideLayout", "../slideLayouts/slideLayout1.xml".into())];
        links.extend(used.iter().map(|n| (format!("rId{}", n + 1), "image", format!("../media/image{n}.{}", files.all[n - 1].0))));
        add(&format!("ppt/slides/_rels/slide{}.xml.rels", i + 1), relations(&links).as_bytes())?;
    }
    for (i, (ending, bytes)) in files.all.iter().enumerate() {
        add(&format!("ppt/media/image{}.{ending}", i + 1), bytes)?;
    }
    Ok(zip.finish().map_err(|e| e.to_string())?.into_inner())
}

/// The colours to pick from there are the ones of our palette.
fn theme() -> String {
    let named = [
        ("dk1", "1E1E1E"), ("lt1", "FFFFFF"), ("dk2", "343A40"), ("lt2", "E9ECEF"), ("accent1", "1971C2"), ("accent2", "E03131"),
        ("accent3", "2F9E44"), ("accent4", "F08C00"), ("accent5", "6741D9"), ("accent6", "0C8599"), ("hlink", "1971C2"), ("folHlink", "6741D9"),
    ];
    let colors: String = named.iter().map(|(n, c)| format!("<a:{n}><a:srgbClr val=\"{c}\"/></a:{n}>")).collect();
    let font = "<a:latin typeface=\"Comic Sans MS\"/><a:ea typeface=\"\"/><a:cs typeface=\"\"/>";
    let fill = "<a:solidFill><a:schemeClr val=\"phClr\"/></a:solidFill>".repeat(3);
    let line = "<a:ln w=\"19050\"><a:solidFill><a:schemeClr val=\"phClr\"/></a:solidFill></a:ln>".repeat(3);
    let effect = "<a:effectStyle><a:effectLst/></a:effectStyle>".repeat(3);
    format!(
        "{HEAD}<a:theme xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\" name=\"Excalidraw\"><a:themeElements>\
         <a:clrScheme name=\"Excalidraw\">{colors}</a:clrScheme><a:fontScheme name=\"Excalidraw\"><a:majorFont>{font}</a:majorFont>\
         <a:minorFont>{font}</a:minorFont></a:fontScheme><a:fmtScheme name=\"Excalidraw\"><a:fillStyleLst>{fill}</a:fillStyleLst>\
         <a:lnStyleLst>{line}</a:lnStyleLst><a:effectStyleLst>{effect}</a:effectStyleLst><a:bgFillStyleLst>{fill}</a:bgFillStyleLst>\
         </a:fmtScheme></a:themeElements></a:theme>"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_computers_fonts_keep_their_name() {
        let font = |f: &str| fonts::number(&f.into()).unwrap();
        let some = &fonts::installed()[0];
        assert_eq!(typeface(font(&fonts::family_of(some))), *some);
        let e = Element { font_family: Some(fonts::family_of(some).into()), ..Element::new(Kind::Text) };
        assert_eq!(shrink(&e), 1.0);
        // like the hand-drawn one, which it looks like here
        assert_eq!(typeface(font("com.example:Nobody Has This")), typeface(5));
    }
}
