//! The languages of the interface, with the translations of the original Excalidraw in `assets/locales`,
//! and those of texts it doesn't have, or didn't translate, in `assets/ours`.

use std::cell::Cell;
use std::collections::HashMap;
use std::sync::OnceLock;
use unicode_bidi::{BidiInfo, Level};

pub struct Language {
    pub code: &'static str,
    pub name: &'static str,
    texts: &'static str,
    ours: &'static str,
}

macro_rules! languages {
    ($($code:literal $name:literal)*) => {
        /// As in the original: those translated for at least 85%, by name.
        pub const LANGUAGES: &[Language] = &[$(Language {
            code: $code,
            name: $name,
            texts: include_str!(concat!("../assets/locales/", $code, ".json")),
            ours: include_str!(concat!("../assets/ours/", $code, ".json")),
        }),*];
    };
}

languages! {
    "en" "English"
    "id-ID" "Bahasa Indonesia"
    "de-DE" "Deutsch"
    "es-ES" "Español"
    "eu-ES" "Euskara"
    "fr-FR" "Français"
    "it-IT" "Italiano"
    "hu-HU" "Magyar"
    "nl-NL" "Nederlands"
    "nb-NO" "Norsk bokmål"
    "nn-NO" "Norsk nynorsk"
    "pl-PL" "Polski"
    "pt-PT" "Português"
    "pt-BR" "Português Brasileiro"
    "ro-RO" "Română"
    "sk-SK" "Slovenčina"
    "sl-SI" "Slovenščina"
    "sv-SE" "Svenska"
    "tr-TR" "Türkçe"
    "cs-CZ" "Česky"
    "ru-RU" "Русский"
    "uk-UA" "Українська"
    "he-IL" "עברית"
    "ar-SA" "العربية"
    "fa-IR" "فارسی"
    "hi-IN" "हिन्दी"
    "ja-JP" "日本語"
    "zh-CN" "简体中文"
    "zh-TW" "繁體中文"
    "ko-KR" "한국어"
}

/// A text as it is, and the way it has to be handed to egui.
struct Text {
    plain: String,
    shown: String,
}

type Texts = HashMap<String, Text>;

static LOADED: [OnceLock<Texts>; LANGUAGES.len()] = [const { OnceLock::new() }; LANGUAGES.len()];

thread_local! {
    // the interface is one thread; tests run several of them
    static CURRENT: Cell<usize> = const { Cell::new(0) };
}

/// The language of the interface.
pub fn code() -> &'static str {
    LANGUAGES[CURRENT.get()].code
}

/// Switches the interface to a language, or to English if there's no such. Each thread has its own.
pub fn set(code: &str) {
    CURRENT.set(LANGUAGES.iter().position(|l| l.code == code).unwrap_or(0));
}

pub fn is_rtl() -> bool {
    matches!(code(), "he-IL" | "ar-SA" | "fa-IR")
}

fn flatten(v: &serde_json::Value, path: &str, out: &mut Texts) {
    match v {
        serde_json::Value::Object(o) => {
            for (k, v) in o {
                let path = if path.is_empty() { k.clone() } else { format!("{path}.{k}") };
                flatten(v, &path, out);
            }
        }
        serde_json::Value::String(s) if !s.is_empty() => {
            out.insert(path.into(), Text { plain: s.clone(), shown: visual(s) });
        }
        _ => {}
    }
}

fn read(i: usize) -> Texts {
    let mut out = Texts::new();
    for texts in [LANGUAGES[i].texts, LANGUAGES[i].ours] {
        flatten(&serde_json::from_str(texts).expect("valid JSON"), "", &mut out);
    }
    out
}

fn find(key: &str) -> Option<&'static Text> {
    match CURRENT.get() {
        0 => None,
        i => LOADED[i].get_or_init(|| read(i)).get(key),
    }
}

/// The original's text with this key in the current language, or else the English one.
pub fn t(key: &str, english: &'static str) -> &'static str {
    find(key).map_or(english, |t| &t.shown)
}

/// The same for text Windows draws itself, or that gets wrapped by [`lines`].
pub fn plain(key: &str, english: &'static str) -> &'static str {
    find(key).map_or(english, |t| &t.plain)
}

/// A text with places to fill in, as `{{name}}` or `{name}`.
pub fn fill(key: &str, english: &'static str, values: &[(&str, &str)]) -> String {
    visual(&fill_plain(key, english, values))
}

/// The same as [`plain`] is to [`t`].
pub fn fill_plain(key: &str, english: &'static str, values: &[(&str, &str)]) -> String {
    let mut s = plain(key, english).to_string();
    for (name, v) in values {
        s = s.replace(&format!("{{{{{name}}}}}"), v).replace(&format!("{{{name}}}"), v);
    }
    s
}

/// Breaks a text into lines that fit, given how to measure one. Only texts that run from right to
/// left need this, as egui would put their first words on the last line.
pub fn lines(s: &str, fits: impl Fn(&str) -> bool) -> String {
    let mut out: Vec<String> = vec![];
    for line in s.lines() {
        let mut now = String::new();
        for word in line.split_whitespace() {
            let longer = if now.is_empty() { word.to_string() } else { format!("{now} {word}") };
            if !now.is_empty() && !fits(&longer) {
                out.push(visual(&now));
                now = word.into();
            } else {
                now = longer;
            }
        }
        out.push(visual(&now));
    }
    out.join("\n")
}

/// Letters that are written from right to left, with what goes between them.
fn is_rtl_letter(c: char) -> bool {
    matches!(c, '\u{590}'..='\u{8ff}' | '\u{fb1d}'..='\u{fdff}' | '\u{fe70}'..='\u{feff}')
}

/// egui draws words from right to left, but puts them next to each other from left to right.
/// This puts them in the order they're seen in, each word still in the order it's read.
pub fn visual(s: &str) -> String {
    if !s.chars().any(is_rtl_letter) {
        return s.to_string();
    }
    let info = BidiInfo::new(s, Some(Level::rtl()));
    let mut out = String::new();
    for p in &info.paragraphs {
        let text = &s[p.range.clone()];
        let end = if text.ends_with('\n') { "\n" } else { "" };
        let line = p.range.start..p.range.end - end.len();
        let (levels, runs) = info.visual_runs(p, line);
        for run in runs {
            let part = &s[run.clone()];
            if levels[run.start].is_ltr() {
                out.push_str(part);
                continue;
            }
            // words whole, and what's between them mirrored
            let mut words: Vec<String> = vec![];
            let mut in_word = false;
            for c in part.chars() {
                // Persian has words with a joint in them that isn't seen
                let letter = is_rtl_letter(c) || in_word && matches!(c, '\u{200c}' | '\u{200d}');
                match words.last_mut().filter(|_| letter && in_word) {
                    Some(w) => w.push(c),
                    None => words.push(if letter { c } else { mirrored(c) }.to_string()),
                }
                in_word = letter;
            }
            out.extend(words.into_iter().rev());
        }
        out.push_str(end);
    }
    // it has done its work, keeping signs with the Latin word they belong to
    out.replace('\u{200e}', "")
}

fn mirrored(c: char) -> char {
    match c {
        '(' => ')',
        ')' => '(',
        '[' => ']',
        ']' => '[',
        '«' => '»',
        '»' => '«',
        c => c,
    }
}

/// A text about Windows, for the system that this is.
pub fn system(text: &str) -> String {
    match std::env::consts::OS {
        "windows" => text.into(),
        "macos" => text.replace("Windows", "macOS").replace("ویندوز", "macOS"),
        _ => text.replace("Windows", "Linux").replace("ویندوز", "لینوکس"),
    }
}

/// Keys as they're called on this system's keyboards.
pub fn keys(text: &str) -> String {
    if !cfg!(target_os = "macos") {
        return text.into();
    }
    // Cmd+Tab goes from app to app
    let tab = text.ends_with("Tab");
    // some languages have their own name for it
    text.replace("Strg", "Ctrl").replace("Ctrl", if tab { "Ctrl" } else { "Cmd" }).replace("Alt", "Option")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_language_can_be_read() {
        for (i, l) in LANGUAGES.iter().enumerate() {
            assert!(read(i).contains_key("labels.paste"), "{}", l.code);
        }
    }

    /// A typo in a key would silently leave the text in English.
    #[test]
    fn the_keys_used_exist() {
        let known = read(0);
        let mut n = 0;
        for file in ["ui.rs", "app.rs", "canvas.rs", "preferences.rs", "connect.rs", "ai.rs", "agent.rs", "model.rs", "export.rs", "export_window.rs", "hyperlink.rs", "update.rs", "keys.rs", "numbers.rs", "describe.rs", "present.rs", "home.rs", "library.rs", "originals.rs", "browse.rs", "commands.rs", "chart.rs", "chart_window.rs", "font_window.rs"] {
            let Ok(code) = std::fs::read_to_string(format!("{}/src/{file}", env!("CARGO_MANIFEST_DIR"))) else { continue };
            let parts: Vec<&str> = code.split('"').collect();
            for s in parts.iter().skip(1) {
                let family = s.split('.').next().unwrap_or_default();
                let families = [
                    "labels", "buttons", "toolBar", "hints", "helpDialog", "imageExportDialog", "alerts", "errors", "toast",
                    "chat", "colors", "colorPicker", "welcomeScreen", "bucketfill", "clearCanvasDialog", "stats", "element",
                    "publishDialog", "keys", "mermaid", "library", "confirmDialog", "fontList", "app",
                ];
                let is_key = s.contains('.') && ![".excalidrawlib", ".json"].iter().any(|e| s.ends_with(e)) && s.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_'));
                if is_key && families.contains(&family) {
                    assert!(known.contains_key(*s), "{file}: {s}");
                    // ours are translated from what the code has
                    assert!(family != "app" || parts.contains(&known[*s].plain.as_str()), "{file}: {s}");
                    n += 1;
                }
            }
        }
        assert!(n > 100, "{n}");
    }

    /// Ours are complete, have the same places to fill in, and only replace what wasn't translated.
    #[test]
    fn nothing_is_left_in_english() {
        let one = |s: &str| {
            let mut out = Texts::new();
            flatten(&serde_json::from_str(s).unwrap(), "", &mut out);
            out
        };
        let places = |s: &str| {
            let mut p: Vec<String> = s.split('{').skip(1).filter_map(|r| r.split_once('}')).map(|r| r.0.into()).collect();
            p.sort();
            p
        };
        let (original, ours) = (one(LANGUAGES[0].texts), one(LANGUAGES[0].ours));
        for (i, l) in LANGUAGES.iter().enumerate().skip(1) {
            let (theirs, own, all) = (one(l.texts), one(l.ours), read(i));
            for (k, en) in &ours {
                let here = own.get(k).unwrap_or_else(|| panic!("{}: {k} is missing", l.code));
                assert_eq!(places(&here.plain), places(&en.plain), "{}: {k}", l.code);
            }
            for k in own.keys().filter(|k| !ours.contains_key(*k)) {
                let en = &original.get(k).unwrap_or_else(|| panic!("{}: {k} isn't known", l.code)).plain;
                assert!(theirs.get(k).is_none_or(|t| t.plain == *en), "{}: {k} has a translation", l.code);
            }
            for k in ["toolBar.stickynote", "toolBar.autoshape", "labels.pressure", "hints.stickynote", "bucketfill.noRegion"] {
                assert!(all.contains_key(k), "{}: {k}", l.code);
            }
        }
    }

    #[test]
    fn right_to_left_words_are_put_in_order() {
        assert_eq!(visual("abc def"), "abc def");
        // "one two" and "one (two)..." in Hebrew letters
        assert_eq!(visual("אחד שתיים"), "שתיים אחד");
        assert_eq!(visual("אחד (שתיים)..."), "...(שתיים) אחד");
        assert_eq!(visual("אחד PNG שתיים"), "שתיים PNG אחד");
        assert_eq!(visual("אחד \u{200e}--mcp שתיים"), "שתיים --mcp אחד");
        assert_eq!(visual("برنامه\u{200c}های دیگر"), "دیگر برنامه\u{200c}های");
        let fits = |s: &str| s.chars().count() <= 9;
        assert_eq!(lines("אחד שתיים שלוש", fits), "שתיים אחד\nשלוש");
    }

    #[test]
    fn texts_are_filled_in() {
        set("fr-FR");
        assert_eq!(t("labels.paste", "Paste"), "Coller");
        assert_eq!(fill("toast.fileSavedToFilename", "Saved {filename}", &[("filename", "a.excalidraw")]), "Enregistré sous a.excalidraw");
        set("nowhere");
        assert_eq!(t("labels.paste", "Paste"), "Paste");
        assert_eq!(fill("x", "Hold {{key}}", &[("key", "Alt")]), "Hold Alt");
    }
}
