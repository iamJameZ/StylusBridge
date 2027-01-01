//! Drawings inside of the pictures made of them, as the original has them: a PNG has a text for it,
//! an SVG its metadata.

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use flate2::Compression;
use flate2::read::{ZlibDecoder, ZlibEncoder};
use serde_json::{Value, json};
use std::io::Read;
use std::path::Path;

const KIND: &str = "application/vnd.excalidraw+json";
const SIGNATURE: &[u8] = b"\x89PNG\r\n\x1a\n";
/// How the end of a PNG begins: its length and its name.
const END: &[u8] = b"\0\0\0\0IEND";
/// No drawing is larger.
const MOST: u64 = 1 << 30;

/// A character for each byte, as JavaScript has them.
fn characters(bytes: &[u8]) -> String {
    bytes.iter().map(|b| *b as char).collect()
}

fn bytes(s: &str) -> Option<Vec<u8>> {
    s.chars().map(|c| u8::try_from(c as u32).ok()).collect()
}

fn pack(drawing: &str) -> Vec<u8> {
    let mut small = vec![];
    let _ = ZlibEncoder::new(drawing.as_bytes(), Compression::default()).read_to_end(&mut small);
    let v = json!({ "version": "1", "encoding": "bstring", "compressed": true, "encoded": characters(&small) });
    bytes(&v.to_string()).expect("a character for each byte")
}

fn unpack(json: &str) -> Option<String> {
    let v: Value = serde_json::from_str(json).ok()?;
    let Some(encoded) = v["encoded"].as_str() else {
        // as it was at first: the drawing itself
        return (v["type"] == "excalidraw").then(|| json.into());
    };
    let raw = bytes(encoded)?;
    if v["compressed"] != true {
        return String::from_utf8(raw).ok();
    }
    let mut out = String::new();
    ZlibDecoder::new(&*raw).take(MOST).read_to_string(&mut out).ok()?;
    Some(out)
}

/// Puts a drawing into the PNG made of it.
pub fn into_png(mut png: Vec<u8>, drawing: &str) -> Vec<u8> {
    let Some(end) = png.windows(END.len()).rposition(|w| w == END) else { return png };
    let mut chunk = b"tEXt".to_vec();
    chunk.extend(KIND.as_bytes());
    chunk.push(0);
    chunk.extend(pack(drawing));
    let mut all = ((chunk.len() - 4) as u32).to_be_bytes().to_vec();
    let sum = crc32fast::hash(&chunk);
    all.extend(chunk);
    all.extend(sum.to_be_bytes());
    png.splice(end..end, all);
    png
}

fn from_png(png: &[u8]) -> Option<String> {
    let mut rest = png.strip_prefix(SIGNATURE)?;
    while let Some((head, after)) = rest.split_at_checked(8) {
        let length = u32::from_be_bytes(head[..4].try_into().ok()?) as usize;
        let data = after.get(..length)?;
        if &head[4..] == b"tEXt"
            && let Some(packed) = data.strip_prefix(KIND.as_bytes()).and_then(|d| d.strip_prefix(b"\0"))
        {
            return unpack(&characters(packed)).or_else(|| unpack(std::str::from_utf8(packed).ok()?));
        }
        rest = after.get(length.checked_add(4)?..)?;
    }
    None
}

/// What an SVG begins with to have a drawing in it.
pub fn for_svg(drawing: &str) -> String {
    format!(
        "<!-- svg-source:excalidraw -->\n<metadata><!-- payload-type:{KIND} --><!-- payload-version:2 --><!-- payload-start -->{}<!-- payload-end --></metadata>\n",
        STANDARD.encode(pack(drawing))
    )
}

fn from_svg(svg: &str) -> Option<String> {
    if !svg.contains(&format!("payload-type:{KIND}")) {
        return None;
    }
    let (_, rest) = svg.split_once("<!-- payload-start -->")?;
    let (packed, _) = rest.split_once("<!-- payload-end -->")?;
    let raw = STANDARD.decode(packed.trim()).ok()?;
    // the first ones had texts as they are everywhere else
    let old = !svg.contains("<!-- payload-version:") || svg.contains("<!-- payload-version:1 -->");
    unpack(&if old { String::from_utf8(raw).ok()? } else { characters(&raw) })
}

/// Whether it's a picture that can have a drawing in it, by its name.
pub fn can_have(path: &Path) -> bool {
    path.extension().is_some_and(|e| e.eq_ignore_ascii_case("png") || e.eq_ignore_ascii_case("svg"))
}

/// The drawing in a picture, if there's one.
pub fn drawing(picture: &[u8]) -> Option<String> {
    if picture.starts_with(SIGNATURE) { from_png(picture) } else { from_svg(std::str::from_utf8(picture).ok()?) }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DRAWING: &str = "{\"type\":\"excalidraw\",\"elements\":[],\"text\":\"Ünï – 日本\"}";

    fn small_png() -> Vec<u8> {
        tiny_skia::Pixmap::new(3, 2).unwrap().encode_png().unwrap()
    }

    #[test]
    fn a_drawing_comes_out_as_it_went_in() {
        let png = into_png(small_png(), DRAWING);
        assert_eq!(drawing(&png).as_deref(), Some(DRAWING));
        // still a picture, with the right sums
        assert_eq!(image::load_from_memory(&png).unwrap().width(), 3);
        assert_eq!(drawing(&small_png()), None);
        let svg = format!("<svg>\n{}</svg>", for_svg(DRAWING));
        assert_eq!(drawing(svg.as_bytes()).as_deref(), Some(DRAWING));
        for bad in [&b"<svg></svg>"[..], b"", &png[..png.len() - 30], b"\xff\xfe"] {
            assert_eq!(drawing(bad), None);
        }
    }

    #[test]
    fn old_pictures_are_read_too() {
        // the drawing itself in a PNG, and an SVG of the first version
        let mut chunk = b"tEXt".to_vec();
        chunk.extend(KIND.bytes().chain([0]).chain(b"{\"type\":\"excalidraw\"}".iter().copied()));
        let mut png = small_png();
        let end = png.windows(END.len()).rposition(|w| w == END).unwrap();
        let length = (chunk.len() - 4) as u32;
        let sum = crc32fast::hash(&chunk);
        png.splice(end..end, length.to_be_bytes().into_iter().chain(chunk).chain(sum.to_be_bytes()));
        assert_eq!(drawing(&png).as_deref(), Some("{\"type\":\"excalidraw\"}"));
        let svg = format!("<svg><!-- payload-type:{KIND} --><!-- payload-start -->{}<!-- payload-end --></svg>", STANDARD.encode(DRAWING));
        assert_eq!(drawing(svg.as_bytes()).as_deref(), Some(DRAWING));
    }
}
