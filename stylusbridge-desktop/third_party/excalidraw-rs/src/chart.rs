//! Charts made of normal shapes, from cells that are pasted or typed. As the original makes them.

use crate::app::{App, Dialog, Tool};
use crate::editor::set_global_points;
use crate::geom::*;
use crate::icons;
use crate::lang::t;
use crate::model::*;
use crate::raster::render_scene;
use crate::shape;
use crate::text;
use crate::ui::{accent, icon_button};
use egui::{Color32, Rect, Sense, Stroke, StrokeKind, Ui, pos2, vec2};
use serde_json::json;
use std::f64::consts::PI;
use std::sync::Arc;

const INK: &str = "#1e1e1e";
const COLORS: [&str; 10] =
    ["#0c8599", "#1971c2", "#6741d9", "#9c36b5", "#c2255c", "#2f9e44", "#099268", "#f08c00", "#e8590c", "#e03131"];
const GAP: f64 = 14.0;
/// Labels below a chart lean.
const LEAN: f64 = 5.87;
const RADIUS: f64 = 128.0;
const TITLE_FONT: i64 = 7;
const FONT: i64 = 5;

/// What's in the cells.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Table {
    title: Option<String>,
    labels: Option<Vec<String>>,
    series: Vec<Series>,
}

#[derive(Clone, Debug, Default, PartialEq)]
struct Series {
    title: Option<String>,
    values: Vec<f64>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Chart {
    #[default]
    Bars,
    Line,
    Radar,
}

impl Chart {
    pub const ALL: [Chart; 3] = [Chart::Bars, Chart::Line, Chart::Radar];

    pub fn name(self) -> &'static str {
        match self {
            Chart::Bars => t("labels.chartType_bar", "Bar chart"),
            Chart::Line => t("labels.chartType_line", "Line chart"),
            Chart::Radar => t("labels.chartType_radar", "Radar chart"),
        }
    }
}

// ------------------------------------------------------------------ reading cells

pub fn number(s: &str) -> Option<f64> {
    let (minus, s) = sign(s);
    let s = s.strip_prefix(['$', '€', '£', '¥', '₩']).unwrap_or(s);
    let (again, s) = sign(s);
    let s = s.strip_suffix('%').unwrap_or(s);
    if s.is_empty() || !s.chars().all(|c| c.is_ascii_digit() || matches!(c, '.' | ',')) {
        return None;
    }
    let n: f64 = s.replace(',', "").parse().ok()?;
    Some(if minus || again { -n } else { n })
}

fn sign(s: &str) -> (bool, &str) {
    (s.starts_with('-'), s.strip_prefix(['-', '+']).unwrap_or(s))
}

/// Rows of cells, without the empty rows. A cell that's quoted as a whole can have everything in it.
pub fn cells(s: &str, between: char) -> Vec<Vec<String>> {
    let mut rows = vec![vec![]];
    let mut rest = s;
    loop {
        let quoted = rest.trim_start_matches(' ').strip_prefix('"').and_then(|r| {
            let mut from = 0;
            loop {
                let at = from + r[from..].find('"')?;
                if r[at + 1..].starts_with('"') {
                    from = at + 2;
                    continue;
                }
                let after = r[at + 1..].trim_start_matches(' ');
                let ends = after.is_empty() || after.starts_with([between, '\n']);
                return ends.then(|| (r[..at].replace("\"\"", "\""), after));
            }
        });
        let (cell, after) = quoted.unwrap_or_else(|| {
            let end = rest.find([between, '\n']).unwrap_or(rest.len());
            (rest[..end].to_string(), &rest[end..])
        });
        rows.last_mut().expect("has one").push(cell.trim().to_string());
        let Some(c) = after.chars().next() else { break };
        if c == '\n' {
            rows.push(vec![]);
        }
        rest = &after[c.len_utf8()..];
    }
    rows.retain(|r| r.iter().any(|c| !c.is_empty()));
    rows
}

/// The table in a text, if it's one of numbers.
pub fn table(s: &str) -> Option<Table> {
    let s = s.replace("\r\n", "\n").replace('\r', "\n");
    let all = ['\t', ',', ';'].map(|c| cells(&s, c));
    let even = |r: &&Vec<Vec<String>>| !r.is_empty() && r.iter().all(|l| l.len() == r[0].len());
    let rows = all.iter().filter(even).find(|r| r[0].len() > 1).or_else(|| all.iter().find(even))?;
    from_cells(rows)
}

fn from_cells(rows: &[Vec<String>]) -> Option<Table> {
    let named = |s: &str| Some(s.trim().to_string()).filter(|s| !s.is_empty());
    let first = &rows[0];
    let column = |rows: &[Vec<String>], i: usize| rows.iter().map(|r| number(&r[i])).collect::<Option<Vec<f64>>>();
    match first.len() {
        1 => {
            let title = number(&first[0]).is_none().then(|| first[0].clone());
            let values = column(&rows[usize::from(title.is_some())..], 0)?;
            (values.len() > 1).then(|| Table { title: title.clone(), labels: None, series: vec![Series { title, values }] })
        }
        2 => {
            let title = number(&first[1]).is_none().then(|| first[1].clone());
            let rows = &rows[usize::from(title.is_some())..];
            let values = column(rows, 1)?;
            let labels = Some(rows.iter().map(|r| r[0].clone()).collect());
            (values.len() > 1).then(|| Table { title: title.clone(), labels, series: vec![Series { title, values }] })
        }
        n => {
            let header = first.iter().all(|c| number(c).is_none());
            let rows = &rows[usize::from(header)..];
            let columns = (1..n).map(|i| column(rows, i)).collect::<Option<Vec<_>>>().filter(|_| !rows.is_empty())?;
            // more columns than rows: each row is a series
            if n - 1 > rows.len() {
                let labels = header.then(|| first[1..].to_vec());
                let one = |(i, r): (usize, &Vec<String>)| Series { title: named(&r[0]), values: columns.iter().map(|c| c[i]).collect() };
                let series: Vec<Series> = rows.iter().enumerate().map(one).collect();
                let title = if series.len() == 1 { series[0].title.clone() } else { named(&first[0]).filter(|_| header) };
                return Some(Table { title, labels, series });
            }
            let one = |(i, values): (usize, Vec<f64>)| {
                let title = named(&first[i + 1]).filter(|_| header).unwrap_or(format!("Series {}", i + 1));
                Series { title: Some(title), values }
            };
            Some(Table {
                title: named(&first[0]).filter(|_| header),
                labels: Some(rows.iter().map(|r| r[0].clone()).collect()),
                series: columns.into_iter().enumerate().map(one).collect(),
            })
        }
    }
}

// ------------------------------------------------------------------ making charts

/// Another first colour.
pub fn other_colors(start: usize) -> usize {
    (start + rand::random_range(1..COLORS.len())) % COLORS.len()
}

/// Colours as far from each other as there are.
fn colors(n: usize, start: usize) -> Vec<&'static str> {
    let all = COLORS.len();
    let apart = |a: usize, b: usize| a.abs_diff(b).min(all - a.abs_diff(b));
    let mut taken = vec![start % all];
    while taken.len() < n.min(all) {
        let score = |c: usize| (taken.iter().map(|t| apart(c, *t)).min(), taken.iter().map(|t| apart(c, *t)).sum::<usize>());
        let mut best = None;
        for c in (0..all).filter(|c| !taken.contains(c)) {
            if best.is_none_or(|b| score(c) > score(b)) {
                best = Some(c);
            }
        }
        taken.extend(best);
    }
    (0..n).map(|i| COLORS[taken[i % taken.len()]]).collect()
}

fn element(kind: Kind, back: &str) -> Element {
    let mut e = Element::new(kind);
    e.background_color = back.into();
    e.fill_style = "hachure".into();
    e.roughness = 1.0;
    e.opacity = 100.0;
    e.stroke_color = INK.into();
    e.stroke_style = "solid".into();
    e.stroke_width = 1.0;
    e
}

/// Placed by the part of its box that `at` is: 0 is the start, 1 the end.
fn label(s: &str, whole: &str, font: i64, size: f64, at: Pt, part: Pt) -> Element {
    let mut e = element(Kind::Text, "transparent");
    let height = text::default_line_height(font);
    let (w, h) = text::measure(font, size, height, s);
    (e.width, e.height) = (w, h);
    [e.x, e.y] = [at[0] - w * part[0], at[1] - h * part[1]];
    e.font_family = Some(crate::fonts::value(font));
    e.font_size = Some(size);
    e.line_height = Some(height);
    e.text_align = Some(if part[0] == 0.0 { "left" } else if part[0] == 1.0 { "right" } else { "center" }.into());
    e.vertical_align = Some("top".into());
    e.text = Some(s.into());
    e.original_text = Some(whole.into());
    e.auto_resize = Some(s == whole);
    e
}

fn line(pts: &[Pt], color: &str, width: f64) -> Element {
    let mut e = element(Kind::Line, "transparent");
    e.extra.insert("polygon".into(), json!(false));
    e.stroke_color = color.into();
    e.stroke_width = width;
    set_global_points(&mut e, pts);
    e
}

fn faint(mut e: Element, dotted: bool) -> Element {
    e.opacity = 10.0;
    if dotted {
        e.stroke_style = "dotted".into();
    } else {
        e.roughness = 0.0;
    }
    e
}

fn area(b: Bounds, kind: Kind, back: &str, edge: &str) -> Element {
    let mut e = element(kind, back);
    (e.x, e.y, e.width, e.height) = (b.x1, b.y1, b.width(), b.height());
    e.stroke_color = edge.into();
    e
}

fn turned(w: f64, h: f64) -> (f64, f64) {
    let (sin, cos) = (LEAN.sin().abs(), LEAN.cos().abs());
    (w * cos + h * sin, w * sin + h * cos)
}

/// As much of a label as there's room for: on several lines, or cut off.
fn fit_label(s: &str, wide: f64, most: f64) -> String {
    const SIZE: f64 = 16.0;
    let width = |s: &str| text::measure(FONT, SIZE, 1.0, s).0;
    let fitted = |max: f64| {
        if width(s) <= max {
            return s.to_string();
        }
        let words: Vec<&str> = s.split_whitespace().collect();
        if words.len() > 1 && words.iter().all(|w| width(w) <= max) {
            return text::wrap(FONT, SIZE, s, max);
        }
        let all: Vec<char> = s.chars().collect();
        let cut = |n: usize| format!("{}...", all[..n].iter().collect::<String>());
        (1..=all.len()).rev().map(cut).find(|c| width(c) <= max).unwrap_or_else(|| cut(1))
    };
    let least = 28.0;
    let mut max = wide.floor().max(least);
    let mut best: Option<((bool, i64, usize, i64), String)> = None;
    let mut near: Option<(f64, String)> = None;
    while max >= least {
        let c = fitted(max);
        let lines = c.split('\n').count();
        let (w, h) = turned(width(&c), lines as f64 * SIZE * text::default_line_height(FONT));
        // whole ones first, then as much as possible, on few lines
        let rank = (c.contains("..."), -(c.replace("...", "").replace('\n', "").chars().count() as i64), lines, h as i64);
        if w <= most {
            if best.as_ref().is_none_or(|b| rank < b.0) {
                best = Some((rank, c));
            }
        } else {
            // a whole one may stick out a little more
            let over = w - most + if rank.0 { 8.0 } else { 0.0 };
            if near.as_ref().is_none_or(|n| over < n.0) {
                near = Some((over, c));
            }
        }
        max -= 4.0;
    }
    best.map(|b| b.1).or(near.map(|n| n.1)).unwrap_or_else(|| s.into())
}

/// 1234.5 as 1,234.5
fn written(n: f64) -> String {
    let s = format!("{:.3}", n.abs());
    let s = s.trim_end_matches('0').trim_end_matches('.');
    let (whole, part) = s.split_once('.').map_or((s, String::new()), |(a, b)| (a, format!(".{b}")));
    let mut out = String::new();
    for (i, c) in whole.chars().enumerate() {
        if i > 0 && (whole.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    format!("{}{out}{part}", if n < 0.0 { "-" } else { "" })
}

impl Table {
    /// Each series has a name and its values.
    pub fn new(title: Option<String>, labels: Option<Vec<String>>, series: Vec<(Option<String>, Vec<f64>)>) -> Table {
        let series = series.into_iter().enumerate();
        let series = series.map(|(i, (title, values))| Series { title: title.or(Some(format!("Series {}", i + 1))), values }).collect();
        Table { title, labels, series }
    }

    fn count(&self) -> usize {
        self.labels.as_ref().map_or(self.series[0].values.len(), Vec::len)
    }

    pub fn fits(&self, c: Chart) -> bool {
        self.count() >= if c == Chart::Radar { 3 } else { 2 }
    }

    /// The shapes of a chart. `start` is its first colour.
    pub fn draw(&self, c: Chart, start: usize) -> Vec<Element> {
        match c {
            Chart::Radar => self.radar(start),
            _ => self.upright(c == Chart::Bars, start),
        }
    }

    fn upright(&self, bars: bool, start: usize) -> Vec<Element> {
        let n = self.series.len();
        let (base, height) = if bars { (44.0, 304.0) } else { (48.0, 320.0) };
        let slot = base + ((n - 1) as f64 * 22.0).min(66.0);
        let step = slot + GAP;
        let count = self.series[0].values.len();
        let (width, back) = (step * count as f64 + GAP, COLORS[start % COLORS.len()]);
        let colors = colors(n, start);
        let most = self.series.iter().flat_map(|s| &s.values).fold(1.0f64, |a, b| a.max(*b));
        let mut out = vec![];
        if let Some(s) = &self.title {
            out.push(label(s, s, TITLE_FONT, 28.0, [width / 2.0, -height - GAP * 2.0 - 20.0], [0.5, 0.5]));
        }
        let mut bottom = GAP / 2.0;
        for (i, s) in self.labels.iter().flatten().enumerate() {
            let shown = fit_label(s, slot + GAP * 3.0 + 10.0, step - 8.0 + 10.0);
            let whole = if shown.contains('\n') { s } else { &shown };
            let mut e = label(&shown, whole, FONT, 16.0, [i as f64 * step + GAP + slot / 2.0, 0.0], [0.5, 0.0]);
            let tall = turned(e.width, e.height).1;
            e.y = 2.0 + (tall - e.height) / 2.0;
            e.angle = LEAN;
            bottom = bottom.max(e.y + e.height / 2.0 + tall / 2.0);
            out.push(e);
        }
        let zero = label("0", "0", FONT, 20.0, [-GAP, -GAP], [1.0, 0.5]);
        let top = written(most);
        out.push(label(&top, &top, FONT, 20.0, [-GAP, -height - zero.height / 2.0], [1.0, 0.5]));
        out.push(zero);
        out.push(line(&[[0.0, 0.0], [width, 0.0]], INK, 1.0));
        out.push(line(&[[0.0, 0.0], [0.0, -height - GAP * 2.0]], INK, 1.0));
        out.push(faint(line(&[[0.0, -height - GAP], [width, -height - GAP]], INK, 1.0), true));
        if bars {
            let between = if n > 1 { (GAP / (n + 1) as f64).floor().max(1.0) } else { 0.0 };
            let wide = if n > 1 { ((slot - between * (n - 1) as f64) / n as f64).max(2.0) } else { slot };
            let offset = (slot - (n as f64 * wide + between * (n - 1) as f64)) / 2.0;
            for i in 0..count {
                for (k, s) in self.series.iter().enumerate() {
                    let tall = s.values[i].max(0.0) / most * height;
                    let x = i as f64 * step + GAP + offset + k as f64 * (wide + between);
                    let b = Bounds { x1: x, y1: -tall - GAP, x2: x + wide, y2: -GAP };
                    let mut e = area(b, Kind::Rectangle, if n > 1 { colors[k] } else { back }, if n > 1 { colors[k] } else { INK });
                    if n > 1 {
                        e.fill_style = "solid".into();
                    }
                    out.push(e);
                }
            }
        } else {
            let at = |i: usize, v: f64| [i as f64 * step + GAP + slot / 2.0, -v / most * height - GAP];
            for (s, c) in self.series.iter().zip(&colors) {
                let pts: Vec<Pt> = s.values.iter().enumerate().map(|(i, v)| at(i, *v)).collect();
                out.push(line(&pts, c, 2.0));
            }
            for i in 0..count {
                let highest = self.series.iter().map(|s| s.values[i]).fold(0.0, f64::max);
                let p = at(i, highest);
                out.push(faint(line(&[[p[0], p[1] - GAP / 2.0], [p[0], 0.0]], INK, 1.0), true));
            }
            for (s, c) in self.series.iter().zip(&colors) {
                for (i, v) in s.values.iter().enumerate() {
                    let p = at(i, *v);
                    let mut e = area(Bounds::from_points([p]).expand(GAP / 2.0), Kind::Ellipse, c, c);
                    e.fill_style = "solid".into();
                    e.stroke_width = 2.0;
                    out.push(e);
                }
            }
        }
        out.extend(self.legend(&colors, width / 2.0, bottom, GAP * 5.0));
        out
    }

    fn radar(&self, start: usize) -> Vec<Element> {
        let labels = self.labels.clone().unwrap_or_else(|| (1..=self.count()).map(|i| format!("Value {i}")).collect());
        let n = labels.len();
        let angle = |i: usize| -PI / 2.0 + PI * 2.0 * i as f64 / n as f64;
        let at = |i: usize, r: f64| [angle(i).cos() * r, angle(i).sin() * r];
        let colors = colors(self.series.len(), start);
        let values: Vec<f64> = self.series.iter().flat_map(|s| &s.values).map(|v| v.max(0.0)).collect();
        let most = values.iter().copied().fold(1.0, f64::max);
        let least = values.iter().copied().filter(|v| *v > 0.0).fold(f64::INFINITY, f64::min);
        // very different values are all to be seen
        let log = self.series.len() == 1 && least.is_finite() && most / least >= 100.0;
        let part = |v: f64| if log { (v.max(0.0) + 1.0).log10() / (most + 1.0).log10() } else { v.max(0.0) / most };
        let mut out = vec![];
        let (mut top, mut bottom) = (f64::INFINITY, f64::NEG_INFINITY);
        let wide = (RADIUS * if n > 8 { 0.56 } else { 0.72 }).min(140.0);
        for (i, s) in labels.iter().enumerate() {
            let longest = s.split_whitespace().map(|w| text::line_width(FONT, 16.0, w)).fold(28.0, f64::max);
            let shown = if s.trim().contains(char::is_whitespace) { text::wrap(FONT, 16.0, s, wide.max(longest)) } else { s.clone() };
            let (sin, cos) = angle(i).sin_cos();
            let side = if cos > 0.35 { 0.0 } else if cos < -0.35 { 1.0 } else { 0.5 };
            let (w, h) = text::measure(FONT, 16.0, text::default_line_height(FONT), &shown);
            let reach = cos.abs() * if side == 0.5 { w / 2.0 } else { 0.0 } + sin.abs() * h / 2.0;
            let p = at(i, RADIUS + 24.0 + reach + 6.0);
            let more = if sin > 0.35 { 4.0 } else if sin < -0.35 { -4.0 } else { 0.0 };
            let e = label(&shown, s, FONT, 16.0, [p[0], p[1] + more], [side, 0.5]);
            (top, bottom) = (top.min(e.y), bottom.max(e.y + e.height));
            out.push(e);
        }
        if let Some(s) = &self.title {
            let room = RADIUS * 2.0 + 96.0;
            let shown = if s.trim().contains(char::is_whitespace) { text::wrap(TITLE_FONT, 28.0, s, room) } else { s.clone() };
            let h = text::measure(TITLE_FONT, 28.0, text::default_line_height(TITLE_FONT), &shown).1;
            out.insert(0, label(&shown, s, TITLE_FONT, 28.0, [0.0, top - 24.0 - h / 2.0], [0.5, 0.5]));
        }
        out.extend((0..n).map(|i| faint(line(&[[0.0, 0.0], at(i, RADIUS)], INK, 1.0), false)));
        for (s, c) in self.series.iter().zip(&colors) {
            let mut pts: Vec<Pt> = (0..n).map(|i| at(i, part(s.values.get(i).copied().unwrap_or(0.0)) * RADIUS)).collect();
            pts.push(pts[0]);
            let mut e = line(&pts, c, 2.0);
            e.extra.insert("polygon".into(), json!(true));
            out.push(e);
        }
        out.extend(self.legend(&colors, 0.0, bottom, RADIUS + 24.0 + 60.0));
        out
    }

    /// Which colour is which, if there's more than one.
    fn legend(&self, colors: &[&str], x: f64, below: f64, at_least: f64) -> Vec<Element> {
        const BOX: f64 = 20.0;
        if self.series.len() < 2 {
            return vec![];
        }
        let name = |(i, s): (usize, &Series)| s.title.clone().unwrap_or(format!("Series {}", i + 1));
        let names: Vec<String> = self.series.iter().enumerate().map(name).collect();
        let shown: Vec<String> = names.iter().map(|n| text::wrap(TITLE_FONT, BOX, n, 256.0)).collect();
        let size = |s: &String| text::measure(TITLE_FONT, BOX, text::default_line_height(TITLE_FONT), s);
        let half = shown.iter().map(|s| size(s).1 / 2.0).fold(BOX / 2.0, f64::max);
        let y = at_least.max(below + half + 24.0);
        let wide: f64 = shown.iter().map(|s| BOX + 12.0 + size(s).0).sum::<f64>() + 24.0 * (shown.len() - 1) as f64;
        let around = Bounds { x1: x - wide / 2.0 - 24.0, y1: y - half - 12.0, x2: x + wide / 2.0 + 24.0, y2: y + half + 12.0 };
        let round = |mut e: Element| {
            e.fill_style = "solid".into();
            e.roughness = 0.0;
            e.roundness = Some(Roundness { kind: 2, value: None });
            e
        };
        let mut out = vec![round(area(around, Kind::Rectangle, "transparent", INK))];
        let mut left = x - wide / 2.0;
        for ((s, whole), c) in shown.iter().zip(&names).zip(colors) {
            let b = Bounds { x1: left, y1: y - BOX / 2.0, x2: left + BOX, y2: y + BOX / 2.0 };
            out.push(round(area(b, Kind::Rectangle, c, c)));
            out.push(label(s, whole, TITLE_FONT, BOX, [left + BOX + 12.0, y], [0.0, 0.5]));
            left += BOX + 12.0 + size(s).0 + 24.0;
        }
        out
    }
}

// ------------------------------------------------------------------ choosing one

/// The window that asks what a table is to become.
pub struct Pasted {
    table: Table,
    text: String,
    start: usize,
    pictures: Vec<(Option<Chart>, Option<egui::TextureHandle>)>,
    dark: bool,
}

impl App {
    /// Asks what to make of a text, if it's a table.
    pub fn offer_chart(&mut self, s: &str) -> bool {
        let Some(table) = table(s) else { return false };
        self.canvas.finish(&mut self.ed);
        let start = rand::random_range(0..COLORS.len());
        self.dialog = Some(Dialog::Chart(Pasted { table, text: s.into(), start, pictures: vec![], dark: false }));
        true
    }

    /// Returns whether it stays open.
    pub fn chart_dialog(&mut self, ui: &mut Ui, p: &mut Pasted) -> bool {
        const SIZE: egui::Vec2 = vec2(250.0, 190.0);
        ui.set_width(SIZE.x * 2.0 + 12.0);
        ui.horizontal(|ui| {
            ui.heading(t("labels.pasteCharts", "Paste charts"));
            if icon_button(ui, icons::BUCKET, t("app.other_colors", "Other colours"), false, true, 28.0, "").clicked() {
                p.start = other_colors(p.start);
                p.pictures.clear();
            }
        });
        if p.pictures.is_empty() || p.dark != self.prefs.dark {
            p.dark = self.prefs.dark;
            let kinds = [Some(Chart::Bars), Some(Chart::Line), Some(Chart::Radar), None];
            let kinds = kinds.into_iter().filter(|c| c.is_none_or(|c| p.table.fits(c)));
            let elements = |c| match c {
                Some(c) => p.table.draw(c, p.start),
                None => vec![label(&p.text.replace('\t', "    "), &p.text, FONT, 20.0, [0.0, 0.0], [0.0, 0.0])],
            };
            p.pictures = kinds.map(|c| (c, self.chart_picture(ui, elements(c), SIZE - vec2(24.0, 48.0)))).collect();
        }
        let mut chosen = None;
        egui::Grid::new("charts").spacing(vec2(12.0, 12.0)).show(ui, |ui| {
            for (i, (chart, picture)) in p.pictures.iter().enumerate() {
                let name = chart.map_or_else(|| t("labels.chartType_plaintext", "Plain text"), Chart::name);
                let (r, resp) = ui.allocate_exact_size(SIZE, Sense::CLICK);
                resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, name));
                let v = ui.visuals();
                let edge = if resp.hovered() || resp.has_focus() { accent(v.dark_mode) } else { v.window_stroke.color };
                ui.painter().rect(r, 8.0, v.extreme_bg_color, Stroke::new(1.0, edge), StrokeKind::Inside);
                if let Some(t) = picture {
                    let k = ui.ctx().pixels_per_point();
                    let at = Rect::from_center_size(r.center() - vec2(0.0, 12.0), t.resolution_vec2() / k);
                    ui.painter().image(t.id(), at, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
                }
                let at = pos2(r.center().x, r.bottom() - 15.0);
                ui.painter().text(at, egui::Align2::CENTER_CENTER, name, egui::FontId::proportional(13.0), v.text_color());
                if resp.clicked() {
                    chosen = Some(*chart);
                }
                if i % 2 == 1 {
                    ui.end_row();
                }
            }
        });
        let Some(chart) = chosen else { return true };
        match chart {
            Some(c) => self.add_chart(&p.table, c, p.start),
            None => self.paste_plain(&p.text.clone(), self.canvas.view_center()),
        }
        false
    }

    /// Puts one in the middle of what's seen.
    pub fn add_chart(&mut self, table: &Table, c: Chart, start: usize) {
        let elements = table.draw(c, start).into_iter().map(Arc::new).collect();
        let scene = Scene { elements, ..Default::default() };
        let at = self.canvas.view_center();
        self.ed.paste(&scene, at);
        self.tool = Tool::Select;
        if let Some(b) = self.ed.bounds_of(&self.ed.selected) {
            self.canvas.reveal(b);
        }
    }

    pub fn chart_picture(&self, ui: &Ui, elements: Vec<Element>, room: egui::Vec2) -> Option<egui::TextureHandle> {
        let elements: Vec<Arc<Element>> = elements.into_iter().map(Arc::new).collect();
        let b = elements.iter().fold(Bounds::EMPTY, |b, e| b.union(shape::scene_bounds(e))).expand(6.0);
        let sharp = ui.ctx().pixels_per_point() as f64;
        let k = (room.x as f64 / b.width()).min(room.y as f64 / b.height()).min(1.0) * sharp;
        let cx = crate::app::context(&self.ed, &self.canvas.images, self.prefs.dark);
        let pm = render_scene(&elements, b, k, None, &cx)?;
        let img = egui::ColorImage::from_rgba_premultiplied([pm.width() as usize, pm.height() as usize], pm.data());
        Some(ui.ctx().load_texture("chart", img, egui::TextureOptions::LINEAR))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn values(t: &Table) -> Vec<Vec<f64>> {
        t.series.iter().map(|s| s.values.clone()).collect()
    }

    #[test]
    fn tables_are_recognised() {
        let t = table("Month\tSales\r\nJan\t$1,200\r\nFeb\t-3.5%\r\n").unwrap();
        assert_eq!((t.title.as_deref(), values(&t)), (Some("Sales"), vec![vec![1200.0, -3.5]]));
        assert_eq!(t.labels.unwrap(), ["Jan", "Feb"]);
        // quoted cells can have the sign between cells in them
        let t = table("a,\"8,456\"\n\"b \"\"x\"\"\",2").unwrap();
        assert_eq!((values(&t), t.labels.unwrap()), (vec![vec![8456.0, 2.0]], vec!["a".to_string(), "b \"x\"".into()]));
        let t = table("City;2024;2025\nParis;1;2\nRome;3;4\nOslo;5;6").unwrap();
        assert_eq!(values(&t), [[2024.0, 1.0, 3.0, 5.0], [2025.0, 2.0, 4.0, 6.0]]);
        let t = table("City\tLast\tThis\nParis\t1\t2\nRome\t3\t4\nOslo\t5\t6").unwrap();
        assert_eq!((t.title.as_deref(), values(&t)), (Some("City"), vec![vec![1.0, 3.0, 5.0], vec![2.0, 4.0, 6.0]]));
        assert_eq!(t.series[1].title.as_deref(), Some("This"));
        // wide: the rows are what's compared
        let t = table("Who\tSpeed\tPower\tSize\nAnna\t1\t2\t3").unwrap();
        assert_eq!((t.title.as_deref(), t.labels.clone().unwrap().len(), t.series.len()), (Some("Anna"), 3, 1));
        assert!(t.fits(Chart::Radar));
        assert_eq!(values(&table("4\n5\n6").unwrap()), [[4.0, 5.0, 6.0]]);
        for s in ["", "hello", "Hello, world\nhow are you", "a\tb\nc\td", "1", "one line of text", "x\t1\ny"] {
            assert!(table(s).is_none(), "{s:?}");
        }
    }

    #[test]
    fn charts_are_as_high_as_their_values() {
        let t = table("What\tA\tB\nx\t10\t5\ny\t20\t0\nz\t5\t15").unwrap();
        let bars: Vec<Element> = t.draw(Chart::Bars, 0).into_iter().filter(|e| e.kind == Kind::Rectangle && e.y + e.height == -GAP).collect();
        let high: Vec<f64> = bars.iter().map(|e| (e.height / 304.0 * 20.0).round()).collect();
        assert_eq!(high, [10.0, 5.0, 20.0, 0.0, 5.0, 15.0]);
        assert!(bars[0].background_color != bars[1].background_color && bars[0].background_color == bars[2].background_color);
        let lines = t.draw(Chart::Line, 0);
        assert_eq!(lines.iter().filter(|e| e.kind == Kind::Ellipse).count(), 6);
        assert_eq!(lines.iter().filter(|e| e.kind == Kind::Line && e.points.len() == 3).count(), 2);
        let radar = t.draw(Chart::Radar, 3);
        assert_eq!(radar.iter().filter(|e| e.kind == Kind::Line && e.points.len() == 4 && e.points[0] == e.points[3]).count(), 2);
        assert_eq!((written(1234567.0), written(-0.5), written(1200.25)), ("1,234,567".into(), "-0.5".into(), "1,200.25".into()));
        let four = colors(4, 2);
        assert!((0..4).all(|i| (0..i).all(|k| four[i] != four[k])));
    }
}
