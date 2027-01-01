//! Fonts that drawings have by name, which are those of this computer. Those that come
//! with the program have numbers in files, as in the original. Here each of them has one as well,
//! as long as the program runs.

use crate::text;
use resvg::usvg::fontdb::{Database, Family, ID, Query};
use rustybuzz::ttf_parser;
use serde_json::{Value, json};
use std::collections::{BTreeSet, HashMap};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex, RwLock};

/// The numbers of fonts with names start here, which is far above those in files.
pub const FIRST: i64 = 1 << 40;

/// Where fonts come from is before their name in files, as in "google:Kalam". The original wants
/// an address the wrong way around for all but Google's. It's in drawings, so it has to stay.
const OURS: &str = "io.github.venom-a.fonts";
const GOOGLE: &str = "google";

/// Google's fonts that the original has: how far they go up and down, in ems.
const GOOGLES: [(&str, f64, f64); 9] = [
    ("Kalam", 1.063, -0.531),
    ("Patrick Hand", 1.042, -0.312),
    ("Pacifico", 1.303, -0.453),
    ("Open Sans", 2189.0 / 2048.0, -600.0 / 2048.0),
    ("Literata", 1.177, -0.308),
    ("Fira Mono", 0.935, -0.265),
    ("Bevan", 2366.0 / 2048.0, -925.0 / 2048.0),
    ("Zen Maru Gothic", 1.160, -0.288),
    ("Gowun Dodum", 1.160, -0.288),
];

/// A font's file, and which one in it.
pub type Data = (&'static [u8], u32);

#[derive(Clone, Copy)]
struct Found {
    data: Data,
    /// Ascender, descender and line height in ems.
    metrics: (f64, f64, f64),
}

struct Known {
    family: String,
    /// Nothing until it's looked for.
    found: Option<Option<Found>>,
}

#[derive(Default)]
struct Fonts {
    known: Vec<Known>,
    numbers: HashMap<String, i64>,
}

static FONTS: LazyLock<RwLock<Fonts>> = LazyLock::new(RwLock::default);
static CHANGES: AtomicU64 = AtomicU64::new(0);
/// The computer's, once they're needed.
static SYSTEM: Mutex<Option<Arc<Database>>> = Mutex::new(None);

/// Goes up whenever a font may look different from before.
pub fn changes() -> u64 {
    CHANGES.load(Ordering::Relaxed)
}

fn name_in(family: &str) -> Option<&str> {
    family.split_once(':').filter(|(from, name)| !from.is_empty() && !name.is_empty()).map(|p| p.1)
}

/// What a font with this name is called in drawings.
pub fn family_of(name: &str) -> String {
    let from = if GOOGLES.iter().any(|g| g.0 == name) { GOOGLE } else { OURS };
    format!("{from}:{name}")
}

/// The number of a font from a drawing.
pub fn number(family: &Value) -> Option<i64> {
    let Some(family) = family.as_str() else { return family.as_i64().filter(|i| *i < FIRST) };
    name_in(family)?;
    let fonts = &*FONTS;
    if let Some(i) = fonts.read().expect("not poisoned").numbers.get(family) {
        return Some(*i);
    }
    let mut f = fonts.write().expect("not poisoned");
    let next = FIRST + f.known.len() as i64;
    let i = *f.numbers.entry(family.into()).or_insert(next);
    if i == next {
        f.known.push(Known { family: family.into(), found: None });
    }
    Some(i)
}

fn family(font: i64) -> Option<String> {
    let i = usize::try_from(font.checked_sub(FIRST)?).ok()?;
    FONTS.read().expect("not poisoned").known.get(i).map(|k| k.family.clone())
}

/// How drawings have it.
pub fn value(font: i64) -> Value {
    family(font).map_or(json!(font), Value::String)
}

/// What it's called.
pub fn name(font: i64) -> Option<String> {
    if let Some(f) = text::FONTS.iter().find(|f| f.0 == font) {
        return Some(f.1.into());
    }
    name_in(&family(font)?).map(Into::into)
}

fn found(font: i64) -> Option<Found> {
    let i = usize::try_from(font.checked_sub(FIRST)?).ok()?;
    let (family, before) = {
        let f = FONTS.read().expect("not poisoned");
        let k = f.known.get(i)?;
        if let Some(found) = k.found {
            return found;
        }
        (k.family.clone(), changes())
    };
    // this can take a moment, in which others may look something up
    let name = name_in(&family)?;
    let found = installed_data(name).and_then(|(bytes, i)| {
        let data = (keep(bytes), i);
        Some(Found { data, metrics: metrics_of(&family, data)? })
    });
    let mut f = FONTS.write().expect("not poisoned");
    if changes() == before {
        f.known[i].found = Some(found);
    }
    found
}

pub fn data(font: i64) -> Option<Data> {
    found(font).map(|f| f.data)
}

pub fn metrics(font: i64) -> Option<(f64, f64, f64)> {
    found(font).map(|f| f.metrics)
}

/// Whether it's one this computer doesn't have.
pub fn is_missing(font: i64) -> bool {
    font >= FIRST && data(font).is_none()
}

fn metrics_of(family: &str, data: Data) -> Option<(f64, f64, f64)> {
    let google = GOOGLES.iter().find(|g| family.strip_prefix(GOOGLE).and_then(|s| s.strip_prefix(':')) == Some(g.0));
    if let Some((_, up, down)) = google {
        return Some((*up, *down, up - down));
    }
    let face = ttf_parser::Face::parse(data.0, data.1).ok()?;
    let em = face.units_per_em() as f64;
    let (up, down) = (face.ascender() as f64 / em, face.descender() as f64 / em);
    let line = up - down + face.line_gap() as f64 / em;
    // some files have nonsense there
    Some(if up > 0.0 && down <= 0.0 && (0.5..=4.0).contains(&line) { (up, down, line) } else { (0.886, -0.374, 1.25) })
}

/// Has a font's file stay in memory, but only once however often it's read.
fn keep(bytes: Vec<u8>) -> &'static [u8] {
    static KEPT: Mutex<Vec<&'static [u8]>> = Mutex::new(vec![]);
    let mut kept = KEPT.lock().expect("not poisoned");
    if let Some(k) = kept.iter().find(|k| ***k == *bytes) {
        return k;
    }
    let new: &'static [u8] = Box::leak(bytes.into_boxed_slice());
    kept.push(new);
    new
}

/// Whether texts can be drawn with it: some only have pictures, or signs in the place of letters.
fn usable(bytes: &[u8], index: u32) -> bool {
    let Ok(face) = ttf_parser::Face::parse(bytes, index) else { return false };
    let t = face.tables();
    let outlines = t.glyf.is_some() || t.cff.is_some() || t.cff2.is_some();
    outlines && t.cmap.is_some_and(|c| c.subtables.into_iter().any(|s| s.is_unicode())) && face.units_per_em() > 0
}

// ------------------------------------------------------------- the computer's

pub fn system() -> Arc<Database> {
    SYSTEM.lock().expect("not poisoned").get_or_insert_with(load).clone()
}

fn load() -> Arc<Database> {
    let mut d = Database::new();
    d.load_system_fonts();
    Arc::new(d)
}

/// Takes in fonts that were installed since they were last looked at.
pub fn look_again() {
    // others can go on with what was there until it's done
    let new = load();
    *SYSTEM.lock().expect("not poisoned") = Some(new);
    let mut f = FONTS.write().expect("not poisoned");
    let mut some = false;
    for k in f.known.iter_mut().filter(|k| matches!(k.found, Some(None))) {
        k.found = None;
        some = true;
    }
    if some {
        CHANGES.fetch_add(1, Ordering::Relaxed);
    }
}

/// The upright one of normal weight, or what's closest to it.
fn face_named(d: &Database, name: &str) -> Option<ID> {
    d.query(&Query { families: &[Family::Name(name)], ..Default::default() })
}

fn installed_data(name: &str) -> Option<(Vec<u8>, u32)> {
    let d = system();
    let id = face_named(&d, name)?;
    d.with_face_data(id, |b, i| usable(b, i).then(|| (b.to_vec(), i)))?
}

/// The names of the computer's fonts that can be used, without those that are there anyway.
pub fn installed() -> Vec<String> {
    let d = system();
    let names: BTreeSet<&str> = d.faces().filter_map(|f| Some(f.families.first()?.0.as_str())).collect();
    let ours = |n: &str| text::FONTS.iter().any(|f| f.1 == n);
    let good = |n: &&str| {
        !n.is_empty() && !n.starts_with(['.', '@']) && !ours(n)
            && face_named(&d, n).and_then(|id| d.with_face_data(id, usable)) == Some(true)
    };
    let mut out: Vec<String> = names.into_iter().filter(good).map(Into::into).collect();
    out.sort_by_cached_key(|n| n.to_lowercase());
    out
}

/// A name as it looks in a font, white on nothing, if the font has all the letters for it.
pub fn picture(bytes: &[u8], index: u32, name: &str, size: f32) -> Option<egui::ColorImage> {
    let face = rustybuzz::Face::from_slice(bytes, index)?;
    let (ops, width) = text::one_line(&face, name, size as f64)?;
    let (w, h) = ((width.ceil() as u32 + 4).min(2000), (size * LINE).ceil() as u32);
    let mut p = tiny_skia::Pixmap::new(w, h)?;
    let at = tiny_skia::Transform::from_translate(1.0, size * BASE);
    let mut paint = tiny_skia::Paint::default();
    paint.set_color_rgba8(255, 255, 255, 255);
    p.fill_path(&crate::raster::build(&ops)?, &paint, tiny_skia::FillRule::Winding, at, None);
    Some(egui::ColorImage::from_rgba_premultiplied([w as usize, h as usize], p.data()))
}

/// How high such a picture is, and where the letters stand, for a size of one.
pub const LINE: f32 = 1.7;
const BASE: f32 = 1.2;

/// The same for a font of the computer's.
pub fn installed_picture(name: &str, size: f32) -> Option<egui::ColorImage> {
    let d = system();
    d.with_face_data(face_named(&d, name)?, |b, i| picture(b, i, name, size))?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fonts_are_named_as_in_the_original() {
        assert_eq!(family_of("Kalam"), "google:Kalam");
        assert_eq!(family_of("Georgia"), "io.github.venom-a.fonts:Georgia");
        let kalam = number(&json!("google:Kalam")).unwrap();
        assert!(kalam >= FIRST);
        assert_eq!(number(&json!("google:Kalam")), Some(kalam));
        assert_eq!((value(kalam), name(kalam).as_deref()), (json!("google:Kalam"), Some("Kalam")));
        // names can have a colon in them, but both parts have to be there
        let odd = number(&json!("com.acme:A: B")).unwrap();
        assert_eq!(name(odd).as_deref(), Some("A: B"));
        for bad in [json!("Comic Sans MS"), json!(":A"), json!("a:"), json!(FIRST), json!(null)] {
            assert_eq!(number(&bad), None, "{bad}");
        }
        assert_eq!((number(&json!(6)), value(6), name(6).as_deref()), (Some(6), json!(6), Some("Normal")));
    }

    #[test]
    fn texts_in_unknown_fonts_look_hand_drawn() {
        let font = number(&json!("test.fonts:No computer has this")).unwrap();
        assert!(is_missing(font) && metrics(font).is_none());
        assert_eq!(text::line_width(font, 20.0, "Hello"), text::line_width(5, 20.0, "Hello"));
        assert_eq!(text::default_line_height(font), 1.25);
        // the sizes the original has for these don't need the font's file
        assert_eq!(metrics_of("google:Kalam", (&[], 0)), Some((1.063, -0.531, 1.063 + 0.531)));
        let file = include_bytes!("../assets/fonts/Lilita-0.ttf");
        let picture = picture(file, 0, "Lilita", 20.0).unwrap();
        assert!(picture.pixels().iter().any(|p| p.a() == 255), "nothing is drawn");
        assert!(usable(file, 0) && !usable(b"something else", 0));
    }

    #[test]
    fn the_computers_fonts_are_found() {
        let all = installed();
        assert!(!all.is_empty());
        let font = number(&json!(family_of(&all[0]))).unwrap();
        assert!(!is_missing(font), "{}", all[0]);
        assert!(text::line_width(font, 20.0, "Hello") > 0.0);
        if cfg!(windows) {
            assert!(all.iter().any(|n| n == "Georgia"), "{all:?}");
            assert!(!all.iter().any(|n| n == "Wingdings" || n == "Arial"), "{all:?}");
            assert!(installed_picture("Georgia", 20.0).is_some());
        }
    }
}
