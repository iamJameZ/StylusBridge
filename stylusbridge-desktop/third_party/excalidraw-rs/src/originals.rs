//! Large images in the library. What the library keeps of each is a small preview, and the image as
//! it was is a file of its own, which is read only when it's needed.

use crate::app::{private_dir, write_file};
use crate::model::{FileData, Files, image_type};
use crate::raster;
use crate::update::sha256;
use std::path::{Path, PathBuf};
use std::sync::Arc;

const FOLDER: &str = "images";
/// What a preview says of where the image is.
const KEY: &str = "original";
/// How much text the data can be without it being worth a file.
const SMALL: usize = 100_000;
/// How many pixels wide or high a preview is, and the most it is if only a part of it is shown.
const SIDE: f64 = 256.0;
const MOST: f64 = 1024.0;

/// The file with the image that this is a preview of. It's never one that's somewhere else.
pub fn name(f: &FileData) -> Option<&str> {
    let name = f.extra.get(KEY)?.as_str()?;
    let (hash, ending) = name.split_once('.')?;
    let ours = hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()) && ["png", "jpg", "gif", "webp", "bmp"].contains(&ending);
    ours.then_some(name)
}

/// Files that come from elsewhere can't say that they're previews.
pub fn distrust(files: &mut Files) {
    for f in files.values_mut().filter(|f| f.extra.contains_key(KEY)) {
        Arc::make_mut(f).extra.remove(KEY);
    }
}

pub fn is_large(f: &FileData) -> bool {
    f.data_url.len() > SMALL && name(f).is_none()
}

fn path(library: &Path, name: &str) -> PathBuf {
    library.join(FOLDER).join(name)
}

/// Writes a large image to a file, and gives the preview for it. `part` is how much of its width or
/// height is shown. Gives nothing if it's better left as it is.
pub fn keep(library: &Path, f: &FileData, part: f64) -> Option<FileData> {
    let ending = match f.mime_type.as_str() {
        "image/png" => "png",
        "image/jpeg" | "image/jpg" => "jpg",
        "image/gif" => "gif",
        "image/webp" => "webp",
        "image/bmp" => "bmp",
        _ => return None,
    };
    let bytes = f.bytes().filter(|_| is_large(f))?;
    let (mime, small) = preview(&bytes, part)?;
    if small.len() > bytes.len() / 2 {
        return None;
    }
    let name = format!("{}.{ending}", sha256(&bytes)?);
    let path = path(library, &name);
    let there = || path.metadata().is_ok_and(|m| m.len() == bytes.len() as u64);
    if !there() {
        private_dir(library).and_then(|()| private_dir(&library.join(FOLDER))).ok()?;
        // the same one can be written at the same time
        if write_file(&path, &bytes).is_err() && !there() {
            return None;
        }
    }
    let mut out = FileData { id: f.id.clone(), created: f.created, extra: f.extra.clone(), ..FileData::from_bytes(mime, &small) };
    out.extra.insert(KEY.into(), name.into());
    Some(out)
}

fn preview(bytes: &[u8], part: f64) -> Option<(&'static str, Vec<u8>)> {
    let mut image = raster::decode_upright(bytes)?;
    let side = (SIDE / part.max(0.01)).clamp(SIDE, MOST) as u32;
    if image.width().max(image.height()) > side {
        image = image.thumbnail(side, side);
    }
    let image = image.into_rgba8();
    let mut out = std::io::Cursor::new(vec![]);
    if image.pixels().any(|p| p.0[3] < 255) {
        image.write_to(&mut out, image::ImageFormat::Png).ok()?;
        return Some(("image/png", out.into_inner()));
    }
    let image = image::DynamicImage::ImageRgba8(image).into_rgb8();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 85).encode_image(&image).ok()?;
    Some(("image/jpeg", out.into_inner()))
}

/// The image as it was. Gives nothing if its file isn't there or isn't what it was.
pub fn load(library: Option<&Path>, f: &Arc<FileData>) -> Option<Arc<FileData>> {
    let Some(name) = name(f) else { return Some(f.clone()) };
    let path = path(library?, name);
    let bytes = std::fs::read(&path).ok()?;
    if !name.starts_with(&sha256(&bytes)?) {
        return None;
    }
    let mut extra = f.extra.clone();
    extra.remove(KEY);
    Some(Arc::new(FileData { id: f.id.clone(), created: f.created, extra, ..FileData::from_bytes(image_type(&path)?, &bytes) }))
}

pub fn delete(library: &Path, name: &str) {
    let _ = std::fs::remove_file(path(library, name));
    // only if that was the last one
    let _ = std::fs::remove_dir(library.join(FOLDER));
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Something that no format makes small.
    fn noise(w: u32, h: u32, alpha: u8) -> Vec<u8> {
        let mut s = 1u32;
        let i = image::RgbaImage::from_fn(w, h, |x, _| {
            s = s.wrapping_mul(1664525).wrapping_add(1013904223);
            image::Rgba([(s >> 24) as u8, (s >> 16) as u8, 90, if x < 9 { alpha } else { 255 }])
        });
        let mut out = std::io::Cursor::new(vec![]);
        i.write_to(&mut out, image::ImageFormat::Png).unwrap();
        out.into_inner()
    }

    #[test]
    fn large_images_become_previews() {
        let dir = std::env::temp_dir().join(format!("excalidraw-rs-originals-{}", crate::model::new_id()));
        let bytes = noise(1600, 800, 255);
        let mut f = FileData::from_bytes("image/png", &bytes);
        f.extra.insert("lastRetrieved".into(), 7.into());
        let small = keep(&dir, &f, 1.0).unwrap();
        let size = |f: &FileData| image::load_from_memory(&f.bytes().unwrap()).map(|i| (i.width(), i.height())).unwrap();
        assert_eq!((size(&small), small.mime_type.as_str(), &small.id), ((256, 128), "image/jpeg", &f.id));
        assert!(!is_large(&small));
        let name = name(&small).unwrap().to_string();
        assert_eq!(std::fs::read(dir.join(FOLDER).join(&name)).unwrap(), bytes);
        let whole = load(Some(&dir), &Arc::new(small.clone())).unwrap();
        assert_eq!((&whole.data_url, &whole.mime_type, &whole.id, whole.created), (&f.data_url, &f.mime_type, &f.id, f.created));
        assert_eq!(whole.extra, f.extra);
        // more of it if only a part is shown, and see-through stays so
        assert_eq!(size(&keep(&dir, &f, 0.5).unwrap()), (512, 256));
        assert_eq!(size(&keep(&dir, &f, 0.0001).unwrap()), (1024, 512));
        let clear = FileData::from_bytes("image/png", &noise(1600, 800, 0));
        assert_eq!(keep(&dir, &clear, 1.0).unwrap().mime_type, "image/png");
        // what isn't what it was is as good as gone
        let file = dir.join(FOLDER).join(&name);
        std::fs::write(&file, &bytes[..bytes.len() / 2]).unwrap();
        assert!(load(Some(&dir), &Arc::new(small.clone())).is_none());
        assert!(keep(&dir, &f, 1.0).is_some() && load(Some(&dir), &Arc::new(small.clone())).is_some());
        delete(&dir, &name);
        assert!(!file.exists() && load(Some(&dir), &Arc::new(small)).is_none());

        // these stay as they are
        let svg = format!("<svg xmlns='http://www.w3.org/2000/svg'><!--{}--></svg>", "x".repeat(200_000));
        for (mime, bytes) in [("image/svg+xml", svg.as_bytes()), ("image/png", &noise(20, 20, 255)), ("image/png", &[1; 200_000])] {
            assert!(keep(&dir, &FileData::from_bytes(mime, bytes), 1.0).is_none());
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn previews_only_lead_to_the_library() {
        let hash = "0123456789abcdef".repeat(4);
        for (value, good) in [
            (format!("{hash}.jpg"), true),
            (format!("{hash}.exe"), false),
            (format!("../{hash}.jpg"), false),
            (format!("{hash}.jpg/../../x"), false),
            ("C:\\secret.png".into(), false),
            (format!("{}.png", "../".repeat(21) + "x"), false),
            (String::new(), false),
        ] {
            let mut f = FileData::from_bytes("image/png", &[1]);
            f.extra.insert(KEY.into(), value.as_str().into());
            assert_eq!(name(&f).is_some(), good, "{value}");
            let mut files = Files::from([("a".into(), Arc::new(f))]);
            distrust(&mut files);
            assert!(name(&files["a"]).is_none() && files["a"].extra.is_empty());
        }
    }
}
