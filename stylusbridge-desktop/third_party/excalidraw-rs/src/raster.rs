//! Draws elements to pixels with tiny-skia, for the canvas and for PNG export.

use crate::color::Rgba;
use crate::geom::*;
use crate::model::{Element, Files, Kind};
use crate::shape::{self, Drawing, Item, Paint};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;
use tiny_skia::{
    FillRule, FilterQuality, LineCap, LineJoin, Mask, Path, PathBuilder, Pixmap, PixmapPaint, Rect,
    Stroke, StrokeDash, Transform,
};

/// For how many seconds a decoded image is kept once nothing shows it, as undoing may bring it back.
const KEEP: f64 = 10.0;

#[derive(Default)]
pub struct Images {
    /// By file id. `None` marks files that can't be shown.
    decoded: RefCell<HashMap<String, Option<Rc<Pixmap>>>>,
    /// Since when nothing shows them.
    unused: HashMap<String, f64>,
}

impl Images {
    /// How large an image is by itself.
    pub fn natural_size(&self, id: &str, files: &Files) -> Option<(f64, f64)> {
        let file = files.get(id)?;
        if file.mime_type.contains("svg") {
            let tree = resvg::usvg::Tree::from_data_nested(&file.bytes()?, &Default::default(), &Default::default()).ok()?;
            return Some((tree.size().width() as f64, tree.size().height() as f64));
        }
        self.get(id, files).map(|p| (p.width() as f64, p.height() as f64))
    }

    pub fn get(&self, id: &str, files: &Files) -> Option<Rc<Pixmap>> {
        if let Some(p) = self.decoded.borrow().get(id) {
            return p.clone();
        }
        let file = files.get(id)?;
        let p = file
            .bytes()
            .and_then(|b| if file.mime_type.contains("svg") { decode_svg(&b) } else { decode(&b) })
            .map(Rc::new);
        self.decoded.borrow_mut().insert(id.into(), p.clone());
        p
    }

    pub fn is_empty(&self) -> bool {
        self.decoded.borrow().is_empty()
    }

    /// Drops those that nothing shows, without waiting.
    pub fn drop_unused(&mut self) {
        self.decoded.get_mut().retain(|id, _| !self.unused.contains_key(id));
        self.unused.clear();
    }

    /// Drops those that nothing has shown for a while. Gives whether there were any, and in how
    /// many seconds the next one is due.
    pub fn sweep(&mut self, used: &HashSet<&str>, now: f64) -> (bool, Option<f64>) {
        let decoded = self.decoded.get_mut();
        self.unused.retain(|id, _| !used.contains(id.as_str()) && decoded.contains_key(id));
        for id in decoded.keys().filter(|id| !used.contains(id.as_str())) {
            if !self.unused.contains_key(id) {
                self.unused.insert(id.clone(), now);
            }
        }
        let before = decoded.len();
        decoded.retain(|id, _| self.unused.get(id).is_none_or(|since| now - since < KEEP));
        self.unused.retain(|id, _| decoded.contains_key(id));
        let next = self.unused.values().map(|since| since + KEEP - now).min_by(f64::total_cmp);
        (decoded.len() < before, next)
    }
}

/// An image, turned as the camera noted.
pub fn decode_upright(bytes: &[u8]) -> Option<image::DynamicImage> {
    use image::ImageDecoder;
    let reader = image::ImageReader::new(std::io::Cursor::new(bytes)).with_guessed_format().ok()?;
    let mut decoder = reader.into_decoder().ok()?;
    let orientation = decoder.orientation().ok();
    let mut img = image::DynamicImage::from_decoder(decoder).ok()?;
    if let Some(o) = orientation {
        img.apply_orientation(o);
    }
    Some(img)
}

pub fn decode(bytes: &[u8]) -> Option<Pixmap> {
    let img = decode_upright(bytes)?.into_rgba8();
    from_rgba(img.width(), img.height(), img.into_raw())
}

/// The width, height and number of colours of a JPEG that others show as we do: not turned
/// by what the camera noted, and not made for printing.
pub fn plain_jpeg(bytes: &[u8]) -> Option<(u32, u32, u8)> {
    use image::ImageDecoder;
    let reader = image::ImageReader::new(std::io::Cursor::new(bytes)).with_guessed_format().ok()?;
    if reader.format() != Some(image::ImageFormat::Jpeg) {
        return None;
    }
    let turned = reader.into_decoder().ok()?.orientation().ok()? != image::metadata::Orientation::NoTransforms;
    let mut at = 2;
    while !turned && at + 9 < bytes.len() && bytes[at] == 0xff {
        let two = |i: usize| u16::from_be_bytes([bytes[at + i], bytes[at + i + 1]]) as u32;
        match bytes[at + 1] {
            0xc0..=0xc2 => return Some((two(7), two(5), bytes[at + 9])).filter(|j| matches!(j.2, 1 | 3)),
            0xff => at += 1,
            _ => at += 2 + two(2) as usize,
        }
    }
    None
}

/// From straight (not premultiplied) RGBA.
pub fn from_rgba(w: u32, h: u32, mut data: Vec<u8>) -> Option<Pixmap> {
    for p in data.as_chunks_mut::<4>().0 {
        let a = p[3] as u16;
        for c in &mut p[..3] {
            *c = ((*c as u16 * a + 127) / 255) as u8;
        }
    }
    Pixmap::from_vec(data, tiny_skia::IntSize::from_wh(w, h)?)
}

fn decode_svg(bytes: &[u8]) -> Option<Pixmap> {
    use resvg::{tiny_skia as sk, usvg};
    let fonts = usvg::FontdbResolver::system();
    let resolvers = usvg::Resolvers { font: &fonts, ..Default::default() };
    // "nested": an image inside of a drawing must not load other files
    let tree = usvg::Tree::from_data_nested(bytes, &Default::default(), &resolvers).ok()?;
    let (w, h) = (tree.size().width(), tree.size().height());
    // vector images are kept at a size that still looks sharp zoomed in, however large they say they are
    let k = (2048.0 / w.max(h)).min(4.0);
    let mut p = sk::Pixmap::new((w * k).ceil() as u32, (h * k).ceil() as u32)?;
    resvg::render(&tree, sk::Transform::from_scale(k, k), &mut p.as_mut());
    let (w, h) = (p.width(), p.height());
    Pixmap::from_vec(p.take(), tiny_skia::IntSize::from_wh(w, h)?)
}

/// What an element needs besides itself to be drawn.
pub struct Context<'a> {
    pub dark: bool,
    pub canvas: &'a str,
    pub files: &'a Files,
    pub images: &'a Images,
}

pub(crate) fn build(ops: &[PathOp]) -> Option<Path> {
    let mut b = PathBuilder::new();
    let f = |p: Pt| (p[0] as f32, p[1] as f32);
    for op in ops {
        match *op {
            PathOp::M(p) => b.move_to(f(p).0, f(p).1),
            PathOp::L(p) => b.line_to(f(p).0, f(p).1),
            PathOp::Q(c, p) => b.quad_to(f(c).0, f(c).1, f(p).0, f(p).1),
            PathOp::C(c, d, p) => b.cubic_to(f(c).0, f(c).1, f(d).0, f(d).1, f(p).0, f(p).1),
            PathOp::Z => b.close(),
        }
    }
    b.finish()
}

fn paint_of(c: Rgba) -> tiny_skia::Paint<'static> {
    let mut p = tiny_skia::Paint::default();
    p.set_color_rgba8(c.0, c.1, c.2, c.3);
    p.anti_alias = true;
    p
}

/// Maps an element's own coordinates to pixels, `origin` being the scene point at
/// the top left pixel.
fn transform(e: &Element, scale: f64, origin: Pt) -> Transform {
    let c = shape::local_bounds(e).center();
    let (s, k) = e.angle.sin_cos();
    // rotate about c, move to the scene, scale
    let tx = c[0] - (c[0] * k - c[1] * s) + e.x - origin[0];
    let ty = c[1] - (c[0] * s + c[1] * k) + e.y - origin[1];
    let f = |v: f64| (v * scale) as f32;
    Transform::from_row(f(k), f(s), f(-s), f(k), f(tx), f(ty))
}

fn paint(pm: &mut Pixmap, d: &Drawing, t: Transform, mask: Option<&Mask>, cx: &Context) {
    for item in d {
        match item {
            Item::Path { ops, paint } => {
                let Some(path) = build(ops) else { continue };
                match *paint {
                    Paint::Fill { color, even_odd } => {
                        let rule = if even_odd { FillRule::EvenOdd } else { FillRule::Winding };
                        pm.fill_path(&path, &paint_of(color), rule, t, mask);
                    }
                    Paint::Stroke { color, width, dash } => {
                        let stroke = Stroke {
                            width: width as f32,
                            line_cap: LineCap::Round,
                            line_join: LineJoin::Round,
                            dash: dash.and_then(|d| StrokeDash::new(vec![d[0] as f32, d[1] as f32], 0.0)),
                            ..Default::default()
                        };
                        pm.stroke_path(&path, &paint_of(color), &stroke, t, mask);
                    }
                }
            }
            Item::Image { file, w, h, scale, crop, radius } => {
                let img = cx.images.get(file, cx.files);
                let frame = build(&shape::round_rect(*w, *h, *radius));
                let (Some(img), Some(frame)) = (img, frame) else {
                    if let Some(r) = Rect::from_xywh(0.0, 0.0, *w as f32, *h as f32) {
                        pm.fill_rect(r, &paint_of(Rgba(0xce, 0xd4, 0xda, 160)), t, mask);
                    }
                    continue;
                };
                let (iw, ih) = (img.width() as f64, img.height() as f64);
                // the part of the image shown, in its own pixels
                let (sx, sy, sw, sh) = match crop {
                    Some(c) if c.natural_width > 0.0 && c.natural_height > 0.0 => {
                        let (kx, ky) = (iw / c.natural_width, ih / c.natural_height);
                        (c.x * kx, c.y * ky, c.width * kx, c.height * ky)
                    }
                    _ => (0.0, 0.0, iw, ih),
                };
                if sw <= 0.0 || sh <= 0.0 || *w <= 0.0 || *h <= 0.0 {
                    continue;
                }
                let flip = t
                    .pre_translate((w / 2.0) as f32, (h / 2.0) as f32)
                    .pre_scale(scale[0].signum() as f32, scale[1].signum() as f32)
                    .pre_translate((-w / 2.0) as f32, (-h / 2.0) as f32);
                let (kx, ky) = (w / sw, h / sh);
                // shrink first when much smaller than the original, or it looks grainy
                let on_screen = (t.sx.hypot(t.ky) as f64) * kx.max(ky);
                let small = (on_screen < 0.6).then(|| shrink(&img, on_screen)).flatten();
                let (src, r) = match &small {
                    Some((p, r)) => (p, *r),
                    None => (&*img, 1.0),
                };
                let place = Transform::from_row(
                    (kx / r) as f32,
                    0.0,
                    0.0,
                    (ky / r) as f32,
                    (-sx * kx) as f32,
                    (-sy * ky) as f32,
                );
                let shader = tiny_skia::Pattern::new(
                    src.as_ref(),
                    tiny_skia::SpreadMode::Pad,
                    FilterQuality::Bilinear,
                    1.0,
                    place,
                );
                let p = tiny_skia::Paint { shader, anti_alias: true, ..Default::default() };
                pm.fill_path(&frame, &p, FillRule::Winding, flip, mask);
            }
        }
    }
}

/// Halves an image until it's close to `k` times its size. Returns the factor used.
fn shrink(img: &Pixmap, k: f64) -> Option<(Pixmap, f64)> {
    let mut n = 1u32;
    while 1.0 / (n * 2) as f64 >= k * 0.9 && n < 64 {
        n *= 2;
    }
    if n == 1 {
        return None;
    }
    let (w, h) = ((img.width() / n).max(1), (img.height() / n).max(1));
    let mut out = Pixmap::new(w, h)?;
    let (src, stride) = (img.data(), img.width() as usize * 4);
    for (i, px) in out.data_mut().as_chunks_mut::<4>().0.iter_mut().enumerate() {
        let (x, y) = (i as u32 % w, i as u32 / w);
        let mut sum = [0u32; 4];
        let mut count = 0;
        for yy in y * n..((y + 1) * n).min(img.height()) {
            let row = yy as usize * stride;
            for xx in x * n..((x + 1) * n).min(img.width()) {
                let at = row + xx as usize * 4;
                for c in 0..4 {
                    sum[c] += src[at + c] as u32;
                }
                count += 1;
            }
        }
        for c in 0..4 {
            px[c] = (sum[c] / count.max(1)) as u8;
        }
    }
    Some((out, w as f64 / img.width() as f64))
}

fn rect_path(b: Bounds) -> Option<Path> {
    let r = Rect::from_ltrb(b.x1 as f32, b.y1 as f32, b.x2 as f32, b.y2 as f32)?;
    Some(PathBuilder::from_rect(r))
}

/// The box around everything drawn for an element, relative to its `x`, `y`.
pub fn ink_bounds(e: &Element, d: &Drawing) -> Bounds {
    let mut b = Bounds::EMPTY;
    for item in d {
        match item {
            Item::Path { ops, paint } => {
                let mut p = Bounds::EMPTY;
                for op in ops {
                    match *op {
                        PathOp::M(a) | PathOp::L(a) => p.include(a),
                        PathOp::Q(a, c) => [a, c].into_iter().for_each(|q| p.include(q)),
                        PathOp::C(a, c, f) => [a, c, f].into_iter().for_each(|q| p.include(q)),
                        PathOp::Z => {}
                    }
                }
                let pad = if let Paint::Stroke { width, .. } = paint { width / 2.0 } else { 0.0 };
                if !p.is_empty() {
                    b = b.union(p.expand(pad));
                }
            }
            Item::Image { w, h, .. } => {
                b = b.union(Bounds { x1: 0.0, y1: 0.0, x2: *w, y2: *h });
            }
        }
    }
    if b.is_empty() { b } else { b.rotated(shape::local_bounds(e).center(), e.angle) }
}

/// A rectangle of pixels; the scene origin times the scale is pixel 0, 0.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PixelRect {
    pub x: i64,
    pub y: i64,
    pub w: u32,
    pub h: u32,
}

/// Renders part of one element. `region` is relative to the element's `x`, `y`,
/// in pixels. `hole` is left empty, for an arrow's label; relative as well.
pub fn render_element(
    e: &Element,
    d: &Drawing,
    scale: f64,
    region: PixelRect,
    hole: Option<Bounds>,
    cx: &Context,
) -> Option<Pixmap> {
    let mut pm = Pixmap::new(region.w, region.h)?;
    let origin = [e.x + region.x as f64 / scale, e.y + region.y as f64 / scale];
    let mask = hole.and_then(|h| hole_mask(h.translate([e.x, e.y]), origin, scale, region.w, region.h));
    paint(&mut pm, d, transform(e, scale, origin), mask.as_ref(), cx);
    Some(pm)
}

fn hole_mask(hole: Bounds, origin: Pt, scale: f64, w: u32, h: u32) -> Option<Mask> {
    let mut m = Mask::new(w, h)?;
    let t = Transform::from_row(
        scale as f32,
        0.0,
        0.0,
        scale as f32,
        (-origin[0] * scale) as f32,
        (-origin[1] * scale) as f32,
    );
    m.fill_path(&rect_path(hole)?, FillRule::Winding, true, t);
    m.invert();
    Some(m)
}

/// The gap an arrow leaves for its label, in the scene.
pub fn label_hole(e: &Element, elements: &[Arc<Element>]) -> Option<Bounds> {
    if e.kind != Kind::Arrow {
        return None;
    }
    let id = e.bound_text_id()?;
    let t = elements.iter().find(|t| t.id == id)?;
    (!t.shown_text().is_empty()).then(|| shape::unrotated_bounds(t).expand(5.0))
}

/// The box around a set of elements as drawn.
pub fn drawn_bounds(elements: &[Arc<Element>], cx: &Context) -> Bounds {
    elements.iter().fold(Bounds::EMPTY, |b, e| {
        let ink = ink_bounds(e, &shape::draw(e, cx.dark, cx.canvas));
        let own = shape::scene_bounds(e);
        if ink.is_empty() { b.union(own) } else { b.union(own).union(ink.translate([e.x, e.y])) }
    })
}

/// Renders a whole drawing.
pub fn render_scene(
    elements: &[Arc<Element>],
    bounds: Bounds,
    scale: f64,
    background: Option<Rgba>,
    cx: &Context,
) -> Option<Pixmap> {
    let (w, h) = ((bounds.width() * scale).ceil(), (bounds.height() * scale).ceil());
    if !(w >= 1.0 && h >= 1.0 && w * h <= 400e6) {
        return None;
    }
    let (w, h) = (w as u32, h as u32);
    let mut pm = Pixmap::new(w, h)?;
    if let Some(c) = background {
        pm.fill(tiny_skia::Color::from_rgba8(c.0, c.1, c.2, c.3));
    }
    let origin = [bounds.x1, bounds.y1];
    for e in elements {
        let d = shape::draw(e, cx.dark, cx.canvas);
        let mut mask = label_hole(e, elements).and_then(|b| hole_mask(b, origin, scale, w, h));
        if let Some(frame) = e.frame_id.as_ref().and_then(|id| elements.iter().find(|f| f.id == *id)) {
            let b = shape::unrotated_bounds(frame);
            let t = Transform::from_row(
                scale as f32,
                0.0,
                0.0,
                scale as f32,
                (-origin[0] * scale) as f32,
                (-origin[1] * scale) as f32,
            );
            if let Some(p) = rect_path(b) {
                match &mut mask {
                    Some(m) => m.intersect_path(&p, FillRule::Winding, true, t),
                    None => {
                        let mut m = Mask::new(w, h)?;
                        m.fill_path(&p, FillRule::Winding, true, t);
                        mask = Some(m);
                    }
                }
            }
        }
        let t = transform(e, scale, origin);
        if e.opacity >= 100.0 {
            paint(&mut pm, &d, t, mask.as_ref(), cx);
        } else {
            // overlapping strokes of one element mustn't add up
            let mut layer = Pixmap::new(w, h)?;
            paint(&mut layer, &d, t, mask.as_ref(), cx);
            let p = PixmapPaint { opacity: (e.opacity / 100.0).clamp(0.0, 1.0) as f32, ..Default::default() };
            pm.draw_pixmap(0, 0, layer.as_ref(), &p, Transform::identity(), None);
        }
    }
    Some(pm)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::FileData;

    #[test]
    fn unused_decoded_images_are_dropped_after_a_while() {
        let mut buf = std::io::Cursor::new(vec![]);
        image::RgbaImage::from_pixel(2, 2, image::Rgba([255, 0, 0, 255]))
            .write_to(&mut buf, image::ImageFormat::Png)
            .unwrap();
        let a = FileData::from_bytes("image/png", buf.get_ref());
        let b = FileData::from_bytes("image/png", buf.get_ref());
        let (id_a, id_b) = (a.id.clone(), b.id.clone());
        let files = Files::from([(id_a.clone(), Arc::new(a)), (id_b.clone(), Arc::new(b))]);
        let mut cache = Images::default();
        assert!(cache.get(&id_a, &files).is_some());
        assert!(cache.get(&id_b, &files).is_some());
        let has = |c: &Images, id: &str| c.decoded.borrow().contains_key(id);
        let (both, only_b) = (HashSet::from([id_a.as_str(), &id_b]), HashSet::from([id_b.as_str()]));
        assert_eq!(cache.sweep(&both, 0.0), (false, None));
        assert_eq!(cache.sweep(&only_b, 1.0), (false, Some(KEEP)));
        // it came back in time, which starts over
        assert_eq!(cache.sweep(&both, KEEP), (false, None));
        assert_eq!(cache.sweep(&only_b, KEEP + 1.0), (false, Some(KEEP)));
        assert_eq!(cache.sweep(&only_b, KEEP + 2.0), (false, Some(KEEP - 1.0)));
        assert!(has(&cache, &id_a));
        assert_eq!(cache.sweep(&only_b, KEEP * 2.0 + 1.0), (true, None));
        assert!(!has(&cache, &id_a) && has(&cache, &id_b));
        // what's in use stays when another tab is shown
        cache.drop_unused();
        assert!(has(&cache, &id_b));
        cache.sweep(&HashSet::new(), 100.0);
        cache.drop_unused();
        assert!(cache.is_empty());
    }
}
