//! Cutting off parts of an image. Nothing is lost: the whole picture shows faintly around what's
//! left of it meanwhile, and can be brought back.

use crate::app::{App, Tool};
use crate::editor::*;
use crate::geom::*;
use crate::model::*;
use crate::shape;
use std::sync::Arc;

/// The least that's left of an image, in the scene.
const LEAST: f64 = 10.0;

/// How large the image would be with all of it shown.
fn whole_size(e: &Element) -> (f64, f64) {
    match &e.crop {
        Some(c) if c.width > 0.0 && c.height > 0.0 => (e.width * c.natural_width / c.width, e.height * c.natural_height / c.height),
        _ => (e.width, e.height),
    }
}

fn flips(e: &Element) -> (bool, bool) {
    let s = e.scale.unwrap_or([1.0, 1.0]);
    (s[0] < 0.0, s[1] < 0.0)
}

/// What's cut off at the left and at the top, as it's seen, in the scene.
pub fn cut_off(e: &Element) -> Pt {
    let Some(c) = &e.crop else { return [0.0, 0.0] };
    let (w, h) = whole_size(e);
    let (fx, fy) = flips(e);
    let x = if fx { c.natural_width - c.width - c.x } else { c.x };
    let y = if fy { c.natural_height - c.height - c.y } else { c.y };
    [x * w / c.natural_width.max(1e-9), y * h / c.natural_height.max(1e-9)]
}

/// The image with all of it shown, where that would be.
pub fn whole(e: &Element) -> Element {
    let ((w, h), cut) = (whole_size(e), cut_off(e));
    let shown = shape::center(e);
    let middle = [e.x - cut[0] + w / 2.0, e.y - cut[1] + h / 2.0];
    let c = rotate(middle, shown, e.angle);
    Element { x: c[0] - w / 2.0, y: c[1] - h / 2.0, width: w, height: h, crop: None, ..e.clone() }
}

/// Shows the part in `b`, which is relative to what's shown now.
fn show(e: &mut Element, natural: (f64, f64), b: Bounds) {
    let (nw, nh) = natural;
    let old = e.crop.clone().unwrap_or(Crop { x: 0.0, y: 0.0, width: nw, height: nh, natural_width: nw, natural_height: nh });
    let (kx, ky) = (old.width / e.width, old.height / e.height);
    let (fx, fy) = flips(e);
    let c = rotate(add([e.x, e.y], b.center()), shape::center(e), e.angle);
    let crop = Crop {
        x: old.x + if fx { e.width - b.x2 } else { b.x1 } * kx,
        y: old.y + if fy { e.height - b.y2 } else { b.y1 } * ky,
        width: b.width() * kx,
        height: b.height() * ky,
        natural_width: nw,
        natural_height: nh,
    };
    (e.width, e.height) = (b.width(), b.height());
    (e.x, e.y) = (c[0] - e.width / 2.0, c[1] - e.height / 2.0);
    let all = (crop.width - nw).abs() < 1e-3 && (crop.height - nh).abs() < 1e-3;
    e.crop = (!all).then_some(crop);
}

/// Drags a side or a corner to `p`, as far as the image reaches.
fn cut(e: &mut Element, natural: (f64, f64), h: Handle, p: Pt, ratio: bool, centered: bool) {
    let q = sub(rotate(p, shape::center(e), -e.angle), [e.x, e.y]);
    let (dx, dy) = h.dir();
    let (ww, wh) = whole_size(e);
    let off = cut_off(e);
    // what stays put, as a part of the size; the size that the mouse asks for; and the largest
    let side = |d: i32, q: f64, size: f64, off: f64, all: f64| {
        let anchor = if centered || d == 0 { 0.5 } else if d < 0 { 1.0 } else { 0.0 };
        let wanted = match d {
            0 => size,
            _ if centered => (q - size / 2.0) * 2.0 * d as f64,
            1 => q,
            _ => size - q,
        };
        let before = off + anchor * size;
        let after = all - before;
        let most = if anchor == 0.0 { after } else if anchor == 1.0 { before } else { before.min(after) * 2.0 };
        (anchor, wanted, most, LEAST.min(size))
    };
    let (ax, mut w, most_w, least_w) = side(dx, q[0], e.width, off[0], ww);
    let (ay, mut t, most_h, least_h) = side(dy, q[1], e.height, off[1], wh);
    if ratio {
        let r = e.width / e.height;
        let by = if dx == 0 { t * r } else if dy == 0 { w } else { w.max(t * r) };
        w = by.min(most_w.min(most_h * r)).max(least_w.max(least_h * r));
        t = w / r;
    } else {
        w = w.min(most_w).max(least_w);
        t = t.min(most_h).max(least_h);
    }
    let (x, y) = (ax * (e.width - w), ay * (e.height - t));
    show(e, natural, Bounds { x1: x, y1: y, x2: x + w, y2: y + t });
}

/// Brings back what's cut off at a side or a corner, and at the opposite one too if `both`.
fn uncut(e: &mut Element, h: Handle, both: bool) {
    let Some(c) = &e.crop else { return };
    let natural = (c.natural_width, c.natural_height);
    let ((w, t), off, (dx, dy)) = (whole_size(e), cut_off(e), h.dir());
    let b = Bounds {
        x1: if dx < 0 || both && dx > 0 { -off[0] } else { 0.0 },
        y1: if dy < 0 || both && dy > 0 { -off[1] } else { 0.0 },
        x2: if dx > 0 || both && dx < 0 { w - off[0] } else { e.width },
        y2: if dy > 0 || both && dy < 0 { t - off[1] } else { e.height },
    };
    show(e, natural, b);
}

/// Moves the picture below what's shown of it.
fn slide(e: &mut Element, d: Pt) {
    let (w, h) = whole_size(e);
    let d = rotate(d, [0.0, 0.0], -e.angle);
    let (fx, fy) = flips(e);
    let Some(c) = &mut e.crop else { return };
    let d = [d[0] * c.natural_width / w, d[1] * c.natural_height / h];
    c.x = (c.x - if fx { -d[0] } else { d[0] }).min(c.natural_width - c.width).max(0.0);
    c.y = (c.y - if fy { -d[1] } else { d[1] }).min(c.natural_height - c.height).max(0.0);
}

impl App {
    /// The one image that's selected.
    pub fn single_image(&self) -> Option<Arc<Element>> {
        self.single().filter(|e| e.kind == Kind::Image && !e.locked && !self.view)
    }

    /// The image that's being cropped.
    pub fn cropping(&self) -> Option<Arc<Element>> {
        let id = self.canvas.cropping.as_ref()?;
        self.single_image().filter(|e| e.id == *id && self.tool == Tool::Select)
    }

    pub fn start_cropping(&mut self) {
        if let Some(e) = self.single_image().filter(|e| !self.canvas.busy() && self.natural_size(e).is_some()) {
            self.canvas.cropping = Some(e.id.clone());
        }
    }

    /// How large the image is by itself.
    fn natural_size(&self, e: &Element) -> Option<(f64, f64)> {
        if let Some(c) = e.crop.as_ref().filter(|c| c.natural_width > 0.0 && c.natural_height > 0.0) {
            return Some((c.natural_width, c.natural_height));
        }
        let id = e.file_id.as_ref()?;
        self.canvas.images.natural_size(id, &self.ed.scene.files)
    }

    pub fn crop_to(&mut self, from: &Snapshot, h: Handle, p: Pt, ratio: bool, centered: bool) {
        self.change_crop(from, |e, natural| cut(e, natural, h, p, ratio, centered));
    }

    pub fn slide_image(&mut self, from: &Snapshot, d: Pt) {
        self.change_crop(from, |e, _| slide(e, d));
    }

    pub fn uncrop(&mut self, h: Handle, both: bool) {
        self.change_crop(&self.ed.scene.elements.clone(), |e, _| uncut(e, h, both));
    }

    fn change_crop(&mut self, from: &Snapshot, change: impl FnOnce(&mut Element, (f64, f64))) {
        let Some(e) = self.cropping() else { return };
        let Some(natural) = self.natural_size(&e) else { return };
        self.ed.scene.elements = from.clone();
        self.ed.edit(&e.id, |e| change(e, natural));
        self.ed.refresh(&[e.id.clone()].into());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn image() -> Element {
        let mut e = Element::new(Kind::Image);
        (e.x, e.y, e.width, e.height) = (100.0, 100.0, 200.0, 100.0);
        e
    }

    #[test]
    fn a_side_is_cut_off_and_brought_back() {
        let natural = (400.0, 200.0);
        let mut e = image();
        cut(&mut e, natural, Handle::E, [250.0, 0.0], false, false);
        let c = e.crop.clone().unwrap();
        assert_eq!((e.x, e.width, c.x, c.width, c.height), (100.0, 150.0, 0.0, 300.0, 200.0));
        cut(&mut e, natural, Handle::NW, [120.0, 130.0], false, false);
        let c = e.crop.clone().unwrap();
        assert_eq!((e.x, e.y, e.width, e.height, c.x, c.y), (120.0, 130.0, 130.0, 70.0, 40.0, 60.0));
        let all = whole(&e);
        assert_eq!((all.x, all.y, all.width, all.height, all.crop), (100.0, 100.0, 200.0, 100.0, None));
        // not past its edges, nor to nothing
        cut(&mut e, natural, Handle::W, [-500.0, 0.0], false, false);
        assert_eq!((e.x, e.width), (100.0, 150.0));
        let mut small = e.clone();
        cut(&mut small, natural, Handle::W, [900.0, 0.0], false, false);
        assert_eq!(small.width, 10.0);
        uncut(&mut e, Handle::NE, false);
        assert_eq!((e.x, e.y, e.width, e.height, e.crop), (100.0, 100.0, 200.0, 100.0, None));
    }

    #[test]
    fn turned_and_flipped_images_keep_their_place() {
        for (angle, scale) in [(0.7, [1.0, 1.0]), (0.0, [-1.0, 1.0]), (-2.1, [-1.0, -1.0])] {
            let mut e = image();
            (e.angle, e.scale) = (angle, Some(scale));
            let before = e.clone();
            // a corner towards the middle, wherever it is now
            let c = shape::center(&e);
            let p = rotate([c[0] + 40.0, c[1] + 20.0], c, angle);
            cut(&mut e, (400.0, 200.0), Handle::SE, p, false, false);
            assert!((e.width - 140.0).abs() < 1e-9 && (e.height - 70.0).abs() < 1e-9);
            let all = whole(&e);
            assert!(dist([all.x, all.y], [before.x, before.y]) < 1e-9 && (all.width - 200.0).abs() < 1e-9, "{angle} {scale:?}");
            // the picture goes with the mouse
            slide(&mut e, rotate([-30.0, 0.0], [0.0, 0.0], angle));
            let moved = whole(&e);
            let d = rotate([-30.0, 0.0], [0.0, 0.0], angle);
            assert!(dist([moved.x, moved.y], add([all.x, all.y], d)) < 1e-6, "{angle} {scale:?}");
            slide(&mut e, rotate([500.0, 500.0], [0.0, 0.0], angle));
            let c = e.crop.clone().unwrap();
            assert!(c.x >= 0.0 && c.x + c.width <= 400.0 + 1e-9 && c.y >= 0.0 && c.y + c.height <= 200.0 + 1e-9);
        }
    }
}
