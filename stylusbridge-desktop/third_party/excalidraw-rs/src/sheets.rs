//! Many small pictures on a few textures, sent there together. A graphics card may take only so many: a Mac with an
//! Intel processor stood still with 2000 shapes that had a texture each, and with 3000 that were sent one by one.

use egui::{Color32, ColorImage, Context, Rect, TextureHandle, TextureId, TextureOptions, pos2};
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::{Rc, Weak};

/// The most pixels a picture may have to share a texture, and how long the sides of that are at most.
const PIXELS: usize = 512 * 512;
const SIDE: usize = 2048;

/// How many a list keeps, and not more after one has scrolled through thousands.
pub const LISTED: usize = 200;

/// A texture that's divided into cells of the same size.
struct Sheet {
    texture: TextureHandle,
    cell: [usize; 2],
    across: usize,
    cells: usize,
    free: RefCell<Vec<usize>>,
    /// What's to be sent, by cell.
    waiting: RefCell<BTreeMap<usize, ColorImage>>,
}

/// The ones in use. Each goes away with the last picture on it.
#[derive(Default)]
pub struct Sheets(Vec<Weak<Sheet>>);

/// A cell with a picture, which is free again once this is dropped.
pub struct Place {
    sheet: Rc<Sheet>,
    at: usize,
    size: [usize; 2],
}

impl Drop for Place {
    fn drop(&mut self) {
        self.sheet.free.borrow_mut().push(self.at);
    }
}

/// Where a picture is.
pub enum Picture {
    Own(TextureHandle),
    Shared(Place),
}

impl Picture {
    pub fn id(&self) -> TextureId {
        match self {
            Picture::Own(t) => t.id(),
            Picture::Shared(p) => p.sheet.texture.id(),
        }
    }

    /// The part of the texture that it takes.
    pub fn uv(&self) -> Rect {
        let Picture::Shared(p) = self else { return Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)) };
        let ([x, y], [w, h]) = (p.sheet.corner(p.at), p.sheet.texture.resolution());
        let at = |x: usize, y: usize| pos2(x as f32 / w as f32, y as f32 / h as f32);
        Rect::from_min_max(at(x + 1, y + 1), at(x + 1 + p.size[0], y + 1 + p.size[1]))
    }
}

impl Sheet {
    fn corner(&self, at: usize) -> [usize; 2] {
        [at % self.across * self.cell[0], at / self.across * self.cell[1]]
    }
}

/// The side of the cell for something this long: 32, 48, 64, 96, 128 and so on.
fn step(long: usize) -> usize {
    let mut side = 32;
    while side < long {
        side = if side.is_power_of_two() { side / 2 * 3 } else { side / 3 * 4 };
    }
    side
}

impl Sheets {
    /// Puts a picture on one of them, if it's small enough. It's there after `send`.
    pub fn place(&mut self, ctx: &Context, image: ColorImage, max_side: usize) -> Result<Place, ColorImage> {
        let [w, h] = image.resolution();
        let (cell, side) = ([step(w + 2), step(h + 2)], SIDE.min(max_side));
        if cell[0] * cell[1] > PIXELS || cell[0].max(cell[1]) > side {
            return Err(image);
        }
        self.0.retain(|s| s.strong_count() > 0);
        let alike = || self.0.iter().filter_map(Weak::upgrade).filter(|s| s.cell == cell);
        let sheet = alike().find(|s| !s.free.borrow().is_empty()).unwrap_or_else(|| {
            // the more there are, the larger the next one
            let many = alike().map(|s| s.cells).sum::<usize>().clamp(16, 256);
            let across = ((many * cell[1]) as f64 / cell[0] as f64).sqrt().round() as usize;
            let across = across.clamp(1, side / cell[0]);
            let down = many.div_ceil(across).clamp(1, side / cell[1]);
            let empty = ColorImage::filled([across * cell[0], down * cell[1]], Color32::TRANSPARENT);
            let texture = ctx.load_texture("shapes", empty, TextureOptions::LINEAR);
            let cells = across * down;
            Rc::new(Sheet { texture, cell, across, cells, free: RefCell::new((0..cells).rev().collect()), waiting: Default::default() })
        });
        if !self.0.iter().any(|s| s.as_ptr() == Rc::as_ptr(&sheet)) {
            self.0.push(Rc::downgrade(&sheet));
        }
        let Some(at) = sheet.free.borrow_mut().pop() else { return Err(image) };
        sheet.waiting.borrow_mut().insert(at, image);
        Ok(Place { sheet, at, size: [w, h] })
    }

    /// Sends the new ones, those next to each other as one.
    pub fn send(&self) {
        for sheet in self.0.iter().filter_map(Weak::upgrade) {
            let mut waiting = sheet.waiting.take().into_iter().peekable();
            while let Some((first, image)) = waiting.next() {
                let mut run = vec![image];
                while let Some((_, image)) = waiting.next_if(|(at, _)| *at == first + run.len() && at % sheet.across != 0) {
                    run.push(image);
                }
                // with an empty line around each, or it would have a bit of its neighbours at the edges
                let long = run.len() * sheet.cell[0];
                let mut all = ColorImage::filled([long, sheet.cell[1]], Color32::TRANSPARENT);
                for (i, image) in run.iter().enumerate() {
                    let w = image.width();
                    for (y, row) in image.pixels().chunks_exact(w).enumerate() {
                        let to = (y + 1) * long + i * sheet.cell[0] + 1;
                        all.pixels_mut()[to..to + w].copy_from_slice(row);
                    }
                }
                sheet.texture.clone().set_partial(sheet.corner(first), all, TextureOptions::LINEAR);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pictures_share_textures_without_touching() {
        let ctx = Context::default();
        let count = || ctx.tex_manager().read().num_allocated();
        let (mut sheets, before) = (Sheets::default(), count());
        let image = |w, h| ColorImage::filled([w, h], Color32::RED);
        let mut places: Vec<Place> = vec![];
        for i in 0..3000 {
            places.push(sheets.place(&ctx, image(1 + i * 7 % 300, 1 + i * 13 % 200), 2048).unwrap());
        }
        assert!(count() - before < 250, "{}", count() - before);
        // each has its own cell, and room around the picture
        let mut taken = std::collections::HashSet::new();
        for p in &places {
            assert!(taken.insert((p.sheet.texture.id(), p.at)));
            let ([x, y], [w, h]) = (p.sheet.corner(p.at), p.sheet.texture.resolution());
            assert!(p.size[0] + 2 <= p.sheet.cell[0] && p.size[1] + 2 <= p.sheet.cell[1]);
            assert!(x + p.sheet.cell[0] <= w && y + p.sheet.cell[1] <= h && w.max(h) <= 2048);
        }
        // and they're sent in a few parts
        let sent = || {
            let mut delta = ctx.tex_manager().write().take_delta();
            let parts = delta.set.values().map(|v| v.len()).sum::<usize>();
            delta.clear();
            parts
        };
        sent();
        sheets.send();
        let parts = sent();
        assert!((1..900).contains(&parts), "{parts}");
        // a free one is used again, and nothing stays once all are gone
        let many = count();
        places.truncate(1500);
        for i in 1500..3000 {
            places.push(sheets.place(&ctx, image(1 + i * 7 % 300, 1 + i * 13 % 200), 2048).unwrap());
        }
        assert!(count() <= many + 20, "{} {many}", count());
        places.clear();
        sheets.send();
        sent();
        assert_eq!(count(), before);
        assert!(sheets.place(&ctx, image(600, 600), 2048).is_err(), "a large one gets its own");
        assert!(sheets.place(&ctx, image(1500, 100), 2048).is_ok());
        assert!(sheets.place(&ctx, image(1500, 100), 1024).is_err());
    }

    #[test]
    fn neighbours_are_sent_together() {
        let ctx = Context::default();
        let mut sheets = Sheets::default();
        let parts = |sheets: &Sheets| {
            ctx.tex_manager().write().take_delta().clear();
            sheets.send();
            let mut delta = ctx.tex_manager().write().take_delta();
            let parts: Vec<_> = delta.set.values().flatten().map(|d| (d.pos.unwrap(), d.image.clone())).collect();
            delta.clear();
            parts
        };
        let colors: Vec<Color32> = (0..3000).map(|i| Color32::from_rgb((i % 250) as u8, (i / 250) as u8, 9)).collect();
        let places: Vec<Place> =
            colors.iter().map(|c| sheets.place(&ctx, ColorImage::filled([50, 40], *c), 2048).ok().unwrap()).collect();
        let sent = parts(&sheets);
        assert!(sent.len() < 250, "{}", sent.len());
        assert!(parts(&sheets).is_empty(), "only once");
        // each arrived where it's looked for, with nothing around it
        let place = &places[0];
        let (corner, egui::ImageData::Color(image)) = sent.iter().find(|(at, i)| {
            let egui::ImageData::Color(i) = i;
            *at == place.sheet.corner(place.at) && i.pixels()[i.width() + 1] == colors[0]
        }).unwrap();
        assert_eq!(*corner, [0, 0]);
        let (w, [cw, ch]) = (image.width(), place.sheet.cell);
        for (n, place) in places.iter().take(w / cw).enumerate() {
            assert_eq!(place.sheet.corner(place.at), [n * cw, 0]);
            for y in 0..ch {
                for x in 0..cw {
                    let inside = (1..51).contains(&x) && (1..41).contains(&y);
                    let expected = if inside { colors[n] } else { Color32::TRANSPARENT };
                    assert_eq!(image.pixels()[y * w + n * cw + x], expected, "{n} {x} {y}");
                }
            }
        }
        drop(places);
        ctx.tex_manager().write().take_delta().clear();
    }

    #[test]
    fn steps_grow() {
        assert_eq!([1, 32, 33, 49, 65, 97, 129, 200, 2048].map(step), [32, 32, 48, 64, 96, 128, 192, 256, 2048]);
    }
}
