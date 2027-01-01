//! Where the cursor and the selection go in a text that's read from right to left, or has parts
//! that are. egui knows only one direction, so such a text is drawn as when it's done, and what's
//! typed goes where that has it. In all other texts egui is told where the lines break.

use crate::geom::Bounds;
use crate::model::Element;
use crate::text::{self, Place};

/// A line as it's shown, `x` being the space before it.
struct Row {
    /// Its first character, in what was typed.
    start: usize,
    places: Vec<Place>,
    x: f64,
    width: f64,
    rtl: bool,
}

/// The lines of a text, relative to its top left corner.
pub struct Lines {
    rows: Vec<Row>,
    /// How high a line is.
    pub height: f64,
    space: f64,
    len: usize,
}

/// Whether a text has to be drawn this way while it's written.
pub fn is_mixed(e: &Element) -> bool {
    e.direction() == Some(true) || text::has_rtl(e.source_text())
}

/// The lines of a text as it's shown, with the spaces they were broken at. The second value is
/// whether a line ends where a new one was typed.
pub fn broken<'a>(source: &'a str, shown: &str) -> Vec<(&'a str, bool)> {
    let mut out = vec![];
    let mut rest = source;
    for line in shown.split('\n') {
        // it may have lost spaces in front too
        let front = if line.starts_with(char::is_whitespace) { 0 } else { rest.len() - rest.trim_start_matches(blank).len() };
        let mut end = rest[front..].char_indices().nth(line.chars().count()).map_or(rest.len(), |(i, _)| front + i);
        end = rest[..end].find('\n').unwrap_or(end);
        end = rest.len() - rest[end..].trim_start_matches(blank).len();
        let typed = rest[end..].starts_with('\n');
        out.push((&rest[..end], typed));
        rest = &rest[end + usize::from(typed)..];
        if rest.is_empty() && !typed {
            return out;
        }
    }
    // nothing that was typed may be missing
    let left = rest.split('\n').count();
    out.extend(rest.split('\n').enumerate().map(|(i, l)| (l, i + 1 < left)));
    out
}

fn blank(c: char) -> bool {
    c.is_whitespace() && c != '\n'
}

impl Lines {
    pub fn new(e: &Element) -> Lines {
        let (font, size) = (e.font(), e.size());
        let source: Vec<char> = e.source_text().chars().collect();
        let mut at = 0;
        let mut rows = vec![];
        for line in e.shown_text().split('\n') {
            let (places, rtl) = text::places(font, size, line, e.direction());
            let start = at;
            at += places.len();
            // spaces a line was broken at aren't shown
            while source.get(at).is_some_and(|c| blank(*c)) {
                at += 1;
            }
            at += usize::from(source.get(at) == Some(&'\n'));
            let width = text::line_width(font, size, line);
            let x = match e.text_align.as_deref() {
                Some("center") => (e.width - width) / 2.0,
                Some("right") => e.width - width,
                _ => 0.0,
            };
            rows.push(Row { start: start.min(source.len()), places, x, width, rtl });
        }
        Lines { rows, height: size * e.line_height(), space: text::line_width(font, size, " "), len: source.len() }
    }

    fn row(&self, i: usize) -> usize {
        self.rows.iter().rposition(|r| r.start <= i).unwrap_or(0)
    }

    /// Whether the line a character is in is read from right to left.
    pub fn is_rtl(&self, i: usize) -> bool {
        self.rows[self.row(i)].rtl
    }

    /// The top of the cursor before a character: after the one that was typed last.
    pub fn cursor(&self, i: usize) -> [f64; 2] {
        // egui lets it be one too far until it's used again
        let i = i.min(self.len);
        let n = self.row(i);
        let r = &self.rows[n];
        let k = i - r.start.min(i);
        let x = match k.checked_sub(1).map(|k| r.places.get(k)) {
            None if r.rtl => r.width,
            None => 0.0,
            Some(Some(p)) => if p.rtl { p.left } else { p.right },
            // among spaces that aren't shown
            Some(None) => {
                let more = (k - r.places.len()) as f64 * self.space;
                if r.rtl { -more } else { r.width + more }
            }
        };
        [r.x + x, n as f64 * self.height]
    }

    /// The place in the text that's nearest to a point.
    pub fn at(&self, p: [f64; 2]) -> usize {
        let n = ((p[1] / self.height).floor().max(0.0) as usize).min(self.rows.len() - 1);
        self.in_row(n, p[0])
    }

    fn in_row(&self, n: usize, x: f64) -> usize {
        let r = &self.rows[n];
        let x = x - r.x;
        let k = if x <= 0.0 || x >= r.width {
            if (x <= 0.0) == r.rtl { r.places.len() } else { 0 }
        } else {
            let far = |p: &Place| (p.left - x).max(x - p.right).max(0.0);
            let near = r.places.iter().enumerate().filter(|(_, p)| p.right > p.left).min_by(|a, b| far(a.1).total_cmp(&far(b.1)));
            near.map_or(0, |(k, p)| {
                let second = (x > (p.left + p.right) / 2.0) != p.rtl;
                // with the marks on it
                let marks = r.places[k + 1..].iter().take_while(|p| p.right <= p.left).count();
                if second { k + 1 + marks } else { k }
            })
        };
        (r.start + k).min(self.len)
    }

    /// The place above or below another, as far to the right as `x`.
    pub fn next(&self, i: usize, x: f64, down: bool) -> usize {
        match (self.row(i), down) {
            (0, false) => 0,
            (n, true) if n + 1 == self.rows.len() => self.len,
            (n, down) => self.in_row(if down { n + 1 } else { n - 1 }, x),
        }
    }

    /// The first or the last place in a line.
    pub fn end(&self, i: usize, last: bool) -> usize {
        let r = &self.rows[self.row(i)];
        r.start + if last { r.places.len() } else { 0 }
    }

    /// The areas of a part of the text.
    pub fn areas(&self, from: usize, to: usize) -> Vec<Bounds> {
        let mut out: Vec<Bounds> = vec![];
        for (n, r) in self.rows.iter().enumerate() {
            let y = n as f64 * self.height;
            let first = out.len();
            let inside = |k: usize| (from..to).contains(&(r.start + k));
            let mut parts: Vec<(f64, f64)> =
                r.places.iter().enumerate().filter(|(k, p)| inside(*k) && p.right > p.left).map(|(_, p)| (p.left, p.right)).collect();
            // an empty line is seen too
            if r.places.is_empty() && inside(0) {
                parts.push((0.0, self.space));
            }
            parts.sort_by(|a, b| a.0.total_cmp(&b.0));
            for (left, right) in parts {
                match out[first..].last_mut() {
                    Some(b) if (b.x2 - r.x - left).abs() < 0.01 => b.x2 = r.x + right,
                    _ => out.push(Bounds { x1: r.x + left, y1: y, x2: r.x + right, y2: y + self.height }),
                }
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Kind;

    fn text(source: &str, shown: &str, align: &str, rtl: Option<bool>) -> Element {
        let mut e = Element::new(Kind::Text);
        (e.font_size, e.font_family) = (Some(20.0), Some(5.into()));
        (e.original_text, e.text) = (Some(source.into()), Some(shown.into()));
        (e.text_align, e.width) = (Some(align.into()), 300.0);
        if let Some(r) = rtl {
            e.set_direction(r);
        }
        e
    }

    #[test]
    fn broken_lines_have_everything_that_was_typed() {
        let l = |a, b| broken(a, b);
        assert_eq!(l("one two  three", "one\ntwo\nthree"), [("one ", false), ("two  ", false), ("three", false)]);
        assert_eq!(l("abcdef", "abc\ndef"), [("abc", false), ("def", false)]);
        assert_eq!(l("a \n\n b\n", "a \n\n b\n"), [("a ", true), ("", true), (" b", true), ("", false)]);
        assert_eq!(l("", ""), [("", false)]);
        assert_eq!(l("  long er", "long\ner"), [("  long ", false), ("er", false)]);
        // when they don't belong together
        for (source, shown) in [("a b\nc", "x"), ("a", "a\nb\nc"), ("a\nb\n", "a"), ("é\nü", "éüö"), ("a\n", "a")] {
            let lines = l(source, shown);
            let all: String = lines.iter().map(|(l, typed)| format!("{l}{}", if *typed { "\n" } else { "" })).collect();
            assert_eq!(all, source);
            assert!(!lines.last().unwrap().1 && lines.iter().all(|(l, _)| !l.contains('\n')), "{lines:?}");
        }
    }

    #[test]
    fn every_place_can_be_clicked() {
        for (s, shown) in [("مرحبا بالعالم", "مرحبا بالعالم"), ("Hello world", "Hello world"), ("سطر\n\nثانٍ هنا", "سطر\n\nثانٍ هنا"), ("مرحبا  بالعالم", "مرحبا\nبالعالم")] {
            for align in ["left", "center", "right"] {
                let l = Lines::new(&text(s, shown, align, None));
                for i in 0..=s.chars().count() {
                    let [x, y] = l.cursor(i);
                    let found = l.at([x, y + 1.0]);
                    let [x2, y2] = l.cursor(found);
                    assert!((x - x2).abs() < 9.0 && y == y2, "{s:?} {align} {i} {found} {x} {x2}");
                }
            }
        }
    }

    #[test]
    fn the_cursor_is_where_the_next_letter_goes() {
        let l = Lines::new(&text("مرحبا", "مرحبا", "right", None));
        let x: Vec<f64> = (0..=5).map(|i| l.cursor(i)[0]).collect();
        assert!((x[0] - 300.0).abs() < 0.01 && x.windows(2).all(|w| w[1] < w[0]), "{x:?}");
        // latin letters go on to the right, also there
        let s = "مرحبا WhatsApp";
        let l = Lines::new(&text(s, s, "right", None));
        assert!(l.cursor(14)[0] > l.cursor(10)[0] && l.cursor(14)[0] < l.cursor(5)[0]);
        assert!(l.is_rtl(14) && !Lines::new(&text(s, s, "left", Some(false))).is_rtl(14));
        // spaces where a line is broken move it on, and the next letter is on the next line
        let l = Lines::new(&text("ab  cd", "ab\ncd", "left", None));
        assert!(l.cursor(3)[0] > l.cursor(2)[0] && l.cursor(3)[1] == 0.0 && l.cursor(4) == [0.0, l.height]);
        assert_eq!(l.cursor(7), l.cursor(6));
        assert_eq!((l.end(5, false), l.end(5, true), l.end(1, true)), (4, 6, 2));
        assert_eq!((l.next(1, l.cursor(1)[0], true), l.next(5, 0.0, false), l.next(5, 0.0, true)), (5, 0, 6));
    }

    #[test]
    fn a_selection_can_be_in_parts() {
        let s = "مرحبا WhatsApp";
        let l = Lines::new(&text(s, s, "left", None));
        assert_eq!(l.areas(0, 14).len(), 1);
        // the end of one word and the start of the other aren't beside each other
        assert_eq!(l.areas(3, 9).len(), 2);
        assert!(l.areas(3, 3).is_empty());
        assert_eq!(Lines::new(&text("ا\n\nب", "ا\n\nب", "left", None)).areas(0, 4).len(), 3);
    }
}
