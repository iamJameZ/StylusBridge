//! Draws the diagrams that Mermaid describes.

use crate::agent::{room_for, size_for};
use crate::color;
use crate::editor::{ArrowType, Editor, global_points, set_arrow_type, set_global_points};
use crate::geom::*;
use crate::layout::{Direction, Pin, Plan, backward, crosses, layered, straighten};
use crate::mermaid::*;
use crate::model::*;
use crate::text;

const INK: &str = "#1e1e1e";
/// Boxes hide what's behind them, like in the original.
const PAPER: &str = "#ffffff";
const GREY: &str = "#868e96";
const LIGHT: &str = "#e9ecef";
const GROUP: &str = "#f8f9fa";
const NOTE: &str = "#fff3bf";
const HEADER: &str = "#a5d8ff";
/// The header of interfaces and so on.
const SPECIAL: &str = "#d0bfff";
const HAND: i64 = 5;

/// The diagram as a drawing of its own.
pub fn draw(d: &Diagram) -> Scene {
    let mut pen = Pen { ed: Editor::default(), groups: vec![] };
    match d {
        Diagram::Graph(g) => graph(&mut pen, g),
        Diagram::Sequence(s) => sequence(&mut pen, s),
    }
    pen.ed.scene
}

fn measure(s: &str, size: f64) -> Pt {
    let (w, h) = text::measure(HAND, size, text::default_line_height(HAND), s);
    [w, h]
}

fn around(c: Pt, size: Pt) -> Bounds {
    Bounds::from_corners(sub(c, mul(size, 0.5)), add(c, mul(size, 0.5)))
}

struct Pen {
    ed: Editor,
    /// What's drawn belongs to these, the innermost first.
    groups: Vec<String>,
}

#[derive(Clone, Copy)]
struct Look<'a> {
    fill: &'a str,
    stroke: &'a str,
    dashed: bool,
    /// 0 thin, 1 medium, 2 bold
    width: usize,
    round: bool,
}

const PLAIN: Look = Look { fill: PAPER, stroke: INK, dashed: false, width: 1, round: false };

impl Pen {
    fn add(&mut self, mut e: Element) -> String {
        e.group_ids = self.groups.clone();
        self.ed.add(e)
    }

    /// Runs with everything it draws in a group.
    fn grouped<T>(&mut self, f: impl FnOnce(&mut Self) -> T) -> T {
        self.groups.insert(0, new_id());
        let out = f(self);
        self.groups.remove(0);
        out
    }

    fn style(e: &mut Element, look: Look) {
        e.stroke_color = look.stroke.into();
        e.stroke_width = crate::editor::stroke_width(&e.kind, look.width);
        e.stroke_style = if look.dashed { "dashed" } else { "solid" }.into();
    }

    fn shape(&mut self, kind: Kind, b: Bounds, look: Look) -> String {
        let mut e = self.ed.new_element(kind, [b.x1, b.y1]);
        (e.width, e.height) = (b.width(), b.height());
        Self::style(&mut e, look);
        e.background_color = look.fill.into();
        if !look.round {
            e.roundness = None;
        }
        self.add(e)
    }

    fn line(&mut self, pts: &[Pt], look: Look) {
        let mut e = self.ed.new_element(Kind::Line, pts[0]);
        Self::style(&mut e, look);
        e.background_color = "transparent".into();
        e.roundness = None;
        set_global_points(&mut e, pts);
        self.add(e);
    }

    /// A text whose lines are centred at x, or start there.
    fn text(&mut self, s: &str, at: Pt, centered: bool, size: f64, color: &str) {
        if s.is_empty() {
            return;
        }
        let w = measure(s, size)[0];
        let mut e = self.ed.new_element(Kind::Text, [if centered { at[0] - w / 2.0 } else { at[0] }, at[1]]);
        e.width = w;
        e.stroke_color = color.into();
        e.set_font_size(size);
        if centered {
            e.text_align = Some("center".into());
        }
        let id = self.add(e);
        self.ed.set_text(&id, s);
    }

    fn label(&mut self, id: &str, s: &str, size: f64, color: &str) {
        if let Some(t) = Some(s).filter(|s| !s.is_empty()).and_then(|_| self.ed.ensure_label(id)) {
            self.ed.edit(&t, |e| {
                e.set_font_size(size);
                e.stroke_color = color.into();
            });
            self.ed.set_text(&t, s);
        }
    }

    fn arrow(&mut self, pts: &[Pt], look: Look, heads: [Option<&str>; 2]) -> String {
        let mut e = self.ed.new_element(Kind::Arrow, pts[0]);
        Self::style(&mut e, look);
        set_arrow_type(&mut e, ArrowType::Round);
        [e.start_arrowhead, e.end_arrowhead] = heads.map(|h| h.map(String::from));
        set_global_points(&mut e, pts);
        self.add(e)
    }

    /// Above everything there is.
    fn title(&mut self, s: &str) {
        let all = self.ed.elements().iter().fold(Bounds::EMPTY, |b, e| b.union(crate::shape::scene_bounds(e)));
        if !s.is_empty() && !all.is_empty() {
            self.text(s, [all.center()[0], all.y1 - 40.0 - measure(s, 28.0)[1]], true, 28.0, INK);
        }
    }
}

// -------------------------------------------------------- boxes with arrows

fn is_across(d: Direction) -> bool {
    matches!(d, Direction::Left | Direction::Right)
}

const CELL: f64 = 12.0;
const ROW: f64 = 24.0;

struct Table {
    size: Pt,
    header: f64,
    columns: Vec<f64>,
}

fn table(i: &Item) -> Table {
    let name = measure(&i.label, 20.0);
    let rows = || i.lists.iter().flatten().map(|r| r.split('\t').collect::<Vec<_>>());
    let count = rows().map(|r| r.iter().rposition(|c| !c.is_empty()).map_or(0, |p| p + 1)).max().unwrap_or(0);
    let mut columns: Vec<f64> = (0..count)
        .map(|c| rows().filter_map(|r| r.get(c).map(|s| measure(s, 16.0)[0])).fold(0.0, f64::max) + 2.0 * CELL)
        .collect();
    let missing = (name[0] + 40.0).max(120.0) - columns.iter().sum::<f64>();
    if missing > 0.0 {
        // the names of attributes get the room
        let at = count.min(2).saturating_sub(1);
        match columns.get_mut(at) {
            Some(c) => *c += missing,
            None => columns.push(missing),
        }
    }
    let header = name[1] + 20.0;
    let lists = i.lists.iter().filter(|l| !l.is_empty()).map(|l| l.len() as f64 * ROW + CELL);
    Table { size: [columns.iter().sum(), (header + lists.sum::<f64>()).max(50.0)], header, columns }
}

fn size_of(i: &Item, across: bool) -> Pt {
    let fit = |kind| size_for(&kind, &i.label, HAND, 20.0);
    match i.shape {
        Shape::Start | Shape::End => [30.0, 30.0],
        Shape::Bar if across => [12.0, 100.0],
        Shape::Bar => [100.0, 12.0],
        Shape::Table => table(i).size,
        Shape::Diamond if i.label.is_empty() => [50.0, 50.0],
        Shape::Diamond => fit(Kind::Diamond),
        Shape::Circle | Shape::DoubleCircle => {
            let [w, h] = fit(Kind::Ellipse);
            let more = if i.shape == Shape::DoubleCircle { 16.0 } else { 0.0 };
            if w < 170.0 { [w.max(h) + more; 2] } else { [w + more, h + more] }
        }
        Shape::Cylinder => add(fit(Kind::Rectangle), [0.0, 40.0]),
        Shape::Subroutine => add(fit(Kind::Rectangle), [20.0, 0.0]),
        Shape::Note => size_for(&Kind::Rectangle, &i.label, HAND, 16.0),
        Shape::Rectangle | Shape::Rounded | Shape::Stadium => fit(Kind::Rectangle),
    }
}

/// How far the inside of a group is from its sides.
const INSET: f64 = 28.0;

struct Arranged<'a> {
    g: &'a Graph,
    /// The groups each one is in, from the outside to itself.
    chains: Vec<Vec<usize>>,
    /// How many of these the two ends of a line have in common.
    shared: Vec<usize>,
    back: Vec<bool>,
    sizes: Vec<Pt>,
    /// The centres, in the group each one is in.
    centers: Vec<Pt>,
    /// Where lines bend outside of all groups that only one end is in.
    bends: Vec<Vec<Pt>>,
    /// Where they bend in those, by group, out to its edge.
    ways: Vec<((usize, usize), Vec<Pt>)>,
    /// How far along the edge of a group they'd best leave, by line and whether it's its start.
    places: Vec<((usize, bool), f64)>,
}

impl<'a> Arranged<'a> {
    fn new(g: &'a Graph) -> Self {
        let chains: Vec<Vec<usize>> = (0..g.items.len())
            .map(|i| {
                let mut chain = vec![i];
                while let Some(p) = g.items[chain[0]].parent {
                    chain.insert(0, p);
                }
                chain
            })
            .collect();
        let shared = |e: &Edge| chains[e.from].iter().zip(&chains[e.to]).take_while(|(a, b)| a == b).count();
        let shared: Vec<usize> = g.edges.iter().map(shared).collect();
        let n = g.items.len();
        let mut a = Arranged {
            g,
            chains,
            shared,
            back: vec![false; g.edges.len()],
            sizes: vec![[0.0; 2]; n],
            centers: vec![[0.0; 2]; n],
            bends: vec![vec![]; g.edges.len()],
            ways: vec![],
            places: vec![],
        };
        for group in std::iter::once(None).chain((0..n).filter(|i| g.items[*i].is_group).map(Some)) {
            let here = a.lines_in(group);
            let ends: Vec<_> = here.iter().map(|e| a.lifted(*e)).collect();
            for (e, b) in here.iter().zip(backward(n, &ends)) {
                a.back[*e] = b;
            }
        }
        a.arrange(None, g.direction);
        // once more, now that it's known where the lines go
        let axis = is_across(g.direction) as usize;
        let ends = g.edges.iter().enumerate();
        a.places = ends.flat_map(|(e, l)| [((e, true), a.center(l.to)[axis]), ((e, false), a.center(l.from)[axis])]).collect();
        a.ways.clear();
        a.arrange(None, g.direction);
        a
    }

    /// The lines between what's directly in a group, or in groups directly in it.
    fn lines_in(&self, group: Option<usize>) -> Vec<usize> {
        let holds = |e: &usize| {
            let (chain, n) = (&self.chains[self.g.edges[*e].from], self.shared[*e]);
            let other = &self.chains[self.g.edges[*e].to];
            let inside = if n == 0 { None } else { Some(chain[n - 1]) };
            inside == group && chain.len() > n && other.len() > n
        };
        (0..self.g.edges.len()).filter(holds).collect()
    }

    fn lifted(&self, e: usize) -> (usize, usize) {
        let (edge, n) = (&self.g.edges[e], self.shared[e]);
        (self.chains[edge.from][n], self.chains[edge.to][n])
    }

    /// The lines that leave a group from something in it: which, from what, and whether that's its start.
    fn leaving(&self, group: usize) -> Vec<(usize, usize, bool)> {
        let mut out = vec![];
        for (e, edge) in self.g.edges.iter().enumerate() {
            let n = self.shared[e];
            let ends = [(edge.from, true), (edge.to, false)];
            if ends.iter().any(|(i, _)| self.chains[*i].len() <= n) {
                continue;
            }
            for (i, start) in ends {
                let chain = &self.chains[i];
                if let Some(at) = chain.iter().position(|c| *c == group).filter(|at| *at >= n && at + 1 < chain.len()) {
                    out.push((e, chain[at + 1], start));
                }
            }
        }
        out
    }

    /// Arranges what's in a group, and gives the room it takes.
    fn arrange(&mut self, group: Option<usize>, direction: Direction) -> Pt {
        let children: Vec<usize> = (0..self.g.items.len()).filter(|i| self.g.items[*i].parent == group).collect();
        for c in &children {
            let item = &self.g.items[*c];
            self.sizes[*c] = if item.is_group {
                // like Mermaid, only when nothing leads out of it
                let own = item.direction.filter(|_| self.leaving(*c).is_empty()).unwrap_or(direction);
                self.arrange(Some(*c), own)
            } else {
                size_of(item, is_across(direction))
            };
        }
        let at = |i: usize| children.iter().position(|c| *c == i).expect("directly in it");
        let here = self.lines_in(group);
        let mut edges: Vec<(usize, usize)> = here.iter().map(|e| self.lifted(*e)).map(|(a, b)| (at(a), at(b))).collect();
        let written = |e: &usize| Some(&self.g.edges[*e].label).filter(|l| !l.is_empty()).map_or([0.0; 2], |l| room_for(l));
        let labels: Vec<Pt> = here.iter().map(written).collect();
        let mut sizes: Vec<Pt> = children.iter().map(|c| self.sizes[*c]).collect();
        let out = group.map(|g| self.leaving(g)).unwrap_or_default();
        let mut pins = vec![];
        if !out.is_empty() {
            pins = vec![None; sizes.len()];
            for (e, i, start) in &out {
                let last = *start != self.back[*e];
                let pin = sizes.len();
                sizes.push([0.0; 2]);
                let order = self.places.iter().find(|p| p.0 == (*e, *start)).map(|p| p.1);
                pins.push(Some(Pin { last, order }));
                edges.push(if last { (at(*i), pin) } else { (pin, at(*i)) });
            }
        }
        let gap = if self.g.items.iter().any(|i| i.shape == Shape::Table) { 90.0 } else { 70.0 };
        let l = layered(&Plan { sizes: &sizes, edges: &edges, labels: &labels, direction, gap, pins: &pins });
        let mut b = Bounds::EMPTY;
        for (c, s) in l.centers.iter().zip(&sizes).take(children.len()) {
            b = b.union(around(*c, *s));
        }
        for p in l.bends.iter().take(here.len()).flatten() {
            b.include(*p);
        }
        // out of the way of those at the sides
        for p in l.centers.iter().skip(children.len()) {
            b.include(if is_across(direction) { [b.x1, p[1]] } else { [p[0], b.y1] });
        }
        let (mut size, mut middle) = ([b.width(), b.height()], b.center());
        if let Some(g) = group {
            let title = measure(&self.g.items[g].label, 20.0);
            let header = if self.g.items[g].label.is_empty() { 0.0 } else { title[1] + 2.0 };
            size = [(size[0] + 2.0 * INSET).max(title[0] + 40.0), size[1] + 2.0 * INSET + header];
            middle[1] -= header / 2.0;
        }
        for (i, c) in children.iter().enumerate() {
            self.centers[*c] = sub(l.centers[i], middle);
        }
        for (i, e) in here.iter().enumerate() {
            self.bends[*e] = l.bends[i].iter().map(|p| sub(*p, middle)).collect();
        }
        for (i, (e, _, start)) in out.iter().enumerate() {
            let mut p = sub(l.centers[children.len() + i], middle);
            let last = *start != self.back[*e];
            let (axis, side) = match direction {
                Direction::Down => (1, 0.5),
                Direction::Up => (1, -0.5),
                Direction::Right => (0, 0.5),
                Direction::Left => (0, -0.5),
            };
            p[axis] = size[axis] * if last { side } else { -side };
            // from inside to the edge
            let mut way: Vec<Pt> = l.bends[here.len() + i].iter().map(|p| sub(*p, middle)).collect();
            if !last {
                way.reverse();
            }
            way.push(p);
            self.ways.push(((group.expect("only those are left"), *e), way));
        }
        size
    }

    fn center(&self, i: usize) -> Pt {
        self.chains[i].iter().fold([0.0; 2], |p, c| add(p, self.centers[*c]))
    }

    fn bounds(&self, i: usize) -> Bounds {
        around(self.center(i), self.sizes[i])
    }

    /// Where a line bends, from its first box to its second.
    fn path(&self, e: usize) -> Vec<Pt> {
        let (edge, n) = (&self.g.edges[e], self.shared[e]);
        // the way out of all the groups that the other end isn't in
        let out = |i: usize| -> Vec<Pt> {
            let groups = self.chains[i].iter().skip(n).rev().skip(1);
            let way = |g: &usize| {
                let c = self.center(*g);
                let way = self.ways.iter().find(|w| w.0 == (*g, e)).map(|w| &w.1[..]).unwrap_or_default();
                way.iter().map(move |p| add(*p, c)).collect::<Vec<_>>()
            };
            groups.flat_map(way).collect()
        };
        let (mut path, end) = (out(edge.from), out(edge.to));
        let c = if n == 0 { [0.0; 2] } else { self.center(self.chains[edge.from][n - 1]) };
        let between: Vec<Pt> = self.bends[e].iter().map(|p| add(*p, c)).collect();
        if path.is_empty() && end.is_empty() {
            return between;
        }
        let label = (!edge.label.is_empty() && !between.is_empty()).then_some(path.len() + between.len() / 2);
        path.extend(between);
        path.extend(end.into_iter().rev());
        let boxes: Vec<Bounds> = (0..self.g.items.len()).map(|i| self.bounds(i)).collect();
        straighten(&mut path, label, self.center(edge.from), self.center(edge.to), &boxes);
        path
    }
}

fn graph(pen: &mut Pen, g: &Graph) {
    let a = Arranged::new(g);
    let mut ids = vec![String::new(); g.items.len()];
    inside(pen, &a, None, &mut ids);
    pen.title(&g.title);
}

/// Draws what's in a group, and the lines between that.
fn inside(pen: &mut Pen, a: &Arranged, group: Option<usize>, ids: &mut [String]) {
    for (i, item) in a.g.items.iter().enumerate().filter(|i| i.1.parent == group) {
        if item.is_group {
            pen.grouped(|pen| {
                let s = &item.style;
                let look = Look {
                    fill: s.fill.as_deref().unwrap_or(GROUP),
                    stroke: s.stroke.as_deref().unwrap_or(GREY),
                    dashed: s.dashed,
                    ..PLAIN
                };
                let b = a.bounds(i);
                ids[i] = pen.shape(Kind::Rectangle, b, look);
                pen.label(&ids[i], &item.label, 20.0, ink_on(s, look.fill));
                if let Some(t) = pen.ed.get(&ids[i]).and_then(|e| e.bound_text_id()).map(String::from) {
                    // at the side, where fewer lines come in
                    pen.ed.edit(&t, |e| (e.vertical_align, e.text_align) = (Some("top".into()), Some("left".into())));
                    pen.ed.remeasure(&t);
                }
                inside(pen, a, Some(i), ids);
            });
        } else {
            ids[i] = draw_item(pen, item, a.bounds(i));
        }
    }
    // those from a group into itself aren't in either's
    let own = |e: &usize| {
        let (edge, n) = (&a.g.edges[*e], a.shared[*e]);
        let short = a.chains[edge.from].len().min(a.chains[edge.to].len()) == n;
        short && a.g.items[if a.chains[edge.from].len() == n { edge.from } else { edge.to }].parent == group
    };
    let mut lines = a.lines_in(group);
    lines.extend((0..a.g.edges.len()).filter(own));
    for e in lines {
        draw_edge(pen, a, e, ids);
    }
}

/// Dark on light and light on dark, unless it's given.
fn ink_on<'a>(s: &'a Style, fill: &str) -> &'a str {
    let light = |c: color::Rgba| 0.299 * c.0 as f64 + 0.587 * c.1 as f64 + 0.114 * c.2 as f64 > 125.0 || c.3 < 128;
    match &s.color {
        Some(c) => c,
        None if color::parse(fill).is_none_or(light) => INK,
        None => PAPER,
    }
}

fn draw_item(pen: &mut Pen, item: &Item, b: Bounds) -> String {
    let s = &item.style;
    let fill = s.fill.as_deref().unwrap_or(match item.shape {
        Shape::Note => NOTE,
        _ => PAPER,
    });
    let stroke = s.stroke.as_deref().unwrap_or(INK);
    let look = Look { fill, stroke, dashed: s.dashed, width: 1 + s.bold as usize, round: false };
    let ink = ink_on(s, fill);
    let clear = Look { fill: "transparent", ..look };
    let bare = Look { stroke: "transparent", ..look };
    let labelled = |pen: &mut Pen, kind, look, size| {
        let id = pen.shape(kind, b, look);
        pen.label(&id, &item.label, size, ink);
        id
    };
    match item.shape {
        Shape::Rectangle => labelled(pen, Kind::Rectangle, look, 20.0),
        Shape::Rounded | Shape::Stadium => labelled(pen, Kind::Rectangle, Look { round: true, ..look }, 20.0),
        Shape::Circle => labelled(pen, Kind::Ellipse, look, 20.0),
        Shape::Diamond => labelled(pen, Kind::Diamond, Look { round: true, ..look }, 20.0),
        Shape::Note => labelled(pen, Kind::Rectangle, Look { width: 0, ..look }, 16.0),
        Shape::Bar | Shape::Start => {
            let kind = if item.shape == Shape::Bar { Kind::Rectangle } else { Kind::Ellipse };
            pen.shape(kind, b, Look { fill: s.fill.as_deref().unwrap_or(stroke), ..look })
        }
        Shape::End => pen.grouped(|pen| {
            let id = pen.shape(Kind::Ellipse, b, look);
            pen.shape(Kind::Ellipse, b.expand(-8.0), Look { fill: stroke, ..look });
            id
        }),
        Shape::DoubleCircle => pen.grouped(|pen| {
            let id = pen.shape(Kind::Ellipse, b, look);
            let inner = pen.shape(Kind::Ellipse, b.expand(-6.0), look);
            pen.label(&inner, &item.label, 20.0, ink);
            id
        }),
        Shape::Subroutine => pen.grouped(|pen| {
            let id = labelled(pen, Kind::Rectangle, look, 20.0);
            for x in [b.x1 + 10.0, b.x2 - 10.0] {
                pen.line(&[[x, b.y1], [x, b.y2]], look);
            }
            id
        }),
        Shape::Cylinder => pen.grouped(|pen| {
            let lid = 26.0;
            let (top, bottom) = (b.y1 + lid / 2.0, b.y2 - lid / 2.0);
            pen.shape(Kind::Ellipse, Bounds { y1: b.y2 - lid, ..b }, look);
            pen.shape(Kind::Rectangle, Bounds { y1: top, y2: bottom, ..b }, bare);
            for x in [b.x1, b.x2] {
                pen.line(&[[x, top], [x, bottom]], look);
            }
            pen.shape(Kind::Ellipse, Bounds { y2: b.y1 + lid, ..b }, look);
            // arrows go to all of it, and the text is in the middle of what's below the lid
            let id = pen.shape(Kind::Rectangle, b, Look { fill: "transparent", ..bare });
            let [w, h] = size_for(&Kind::Rectangle, &item.label, HAND, 20.0);
            let c = [b.center()[0], b.center()[1] + lid / 2.0 - 3.0];
            let words = pen.shape(Kind::Rectangle, around(c, [w, h]), Look { fill: "transparent", ..bare });
            pen.label(&words, &item.label, 20.0, ink);
            id
        }),
        Shape::Table => pen.grouped(|pen| {
            let t = table(item);
            let header = s.fill.as_deref().unwrap_or(if item.label.starts_with('«') { SPECIAL } else { HEADER });
            let has_rows = item.lists.iter().any(|l| !l.is_empty());
            let edge = if has_rows { b.y1 + t.header } else { b.y2 };
            if has_rows {
                pen.shape(Kind::Rectangle, b, Look { fill: PAPER, ..bare });
            }
            pen.shape(Kind::Rectangle, Bounds { y2: edge, ..b }, Look { fill: header, ..bare });
            let id = pen.shape(Kind::Rectangle, b, clear);
            let name = measure(&item.label, 20.0);
            pen.text(&item.label, [b.center()[0], (b.y1 + edge - name[1]) / 2.0], true, 20.0, ink_on(s, header));
            let thin = Look { width: 0, ..clear };
            let mut y = edge;
            for list in item.lists.iter().filter(|l| !l.is_empty()) {
                pen.line(&[[b.x1, y], [b.x2, y]], if y == edge { clear } else { thin });
                y += CELL / 2.0;
                for row in list {
                    let mut x = b.x1;
                    for (cell, w) in row.split('\t').zip(&t.columns) {
                        pen.text(cell, [x + CELL, y + 2.0], false, 16.0, INK);
                        x += w;
                    }
                    y += ROW;
                }
                y += CELL / 2.0;
            }
            if has_rows {
                let mut x = b.x1;
                for w in &t.columns[..t.columns.len() - 1] {
                    x += w;
                    pen.line(&[[x, edge], [x, b.y2]], thin);
                }
            }
            id
        }),
    }
}

fn draw_edge(pen: &mut Pen, a: &Arranged, e: usize, ids: &[String]) {
    let edge = &a.g.edges[e];
    if edge.line == Line::Hidden {
        return;
    }
    let look = Look { dashed: edge.line == Line::Dashed, width: if edge.line == Line::Thick { 2 } else { 1 }, ..PLAIN };
    let pts = if edge.from == edge.to {
        // around the bottom right corner
        let b = a.bounds(edge.from);
        let c = b.center();
        vec![[b.x2, c[1]], [b.x2 + 40.0, c[1]], [b.x2 + 40.0, b.y2 + 40.0], [c[0], b.y2 + 40.0], [c[0], b.y2]]
    } else {
        let mut pts = vec![a.center(edge.from)];
        pts.extend(a.path(e));
        pts.push(a.center(edge.to));
        pts
    };
    if pts.windows(2).all(|w| dist(w[0], w[1]) < 1.0) {
        return;
    }
    let id = pen.arrow(&pts, look, edge.heads);
    pen.ed.connect(&id, Some(&ids[edge.from]), Some(&ids[edge.to]));
    let Some(mut pts) = pen.ed.get(&id).map(|e| global_points(e)) else { return };
    if edge.from != edge.to {
        // a bend right next to a box would only be a hook
        let boxes: Vec<Bounds> = (0..a.g.items.len()).filter(|i| !a.g.items[*i].is_group).map(|i| a.bounds(i)).collect();
        for _ in 0..2 {
            let clear = |p: &[Pt]| boxes.iter().all(|b| b.expand(3.0).contains(p[0]) || !crosses(p[0], p[2], b));
            if pts.len() > 3 && dist(pts[0], pts[1]) < 40.0 && clear(&pts) {
                pts.remove(1);
            }
            pts.reverse();
        }
        pts = even(&pts);
        pen.ed.edit(&id, |e| set_global_points(e, &pts));
    }
    pen.label(&id, &edge.label, 16.0, INK);
    for s in &edge.ends {
        if !s.is_empty() && pts.len() > 1 {
            // next to the line, clear of the arrowhead
            let d = sub(pts[1], pts[0]);
            let d = mul(d, 1.0 / dist(pts[0], pts[1]).max(1.0));
            let size = measure(s, 16.0);
            let side = 8.0 + (d[1] * size[0] / 2.0).abs() + (d[0] * size[1] / 2.0).abs();
            let c = add(add(pts[0], mul(d, 24.0)), [-d[1].abs() * side, -d[0].abs() * side]);
            pen.text(s, [c[0], c[1] - size[1] / 2.0], true, 16.0, INK);
        }
        pts.reverse();
    }
}

/// Curves swing out where a long piece follows a short one, so long ones get a point more.
fn even(pts: &[Pt]) -> Vec<Pt> {
    let mut out = vec![pts[0]];
    for i in 1..pts.len() {
        let (a, b) = (pts[i - 1], pts[i]);
        let length = dist(a, b);
        let near = |other: Option<f64>| other.map(|o| o.max(30.0)).filter(|o| length > 2.0 * o).map(|o| o / length);
        let before = near((i > 1).then(|| dist(pts[i - 2], a)));
        let after = near(pts.get(i + 1).map(|c| dist(b, *c)));
        out.extend(before.map(|t| lerp(a, b, t)));
        out.extend(after.map(|t| lerp(a, b, 1.0 - t)));
        out.push(b);
    }
    out
}

// ----------------------------------------------------------------- sequences

/// A part around some steps.
struct Part {
    kind: String,
    text: String,
    top: f64,
    x: [f64; 2],
    /// Where the other cases begin.
    cases: Vec<(f64, String)>,
}

fn sequence(pen: &mut Pen, s: &Sequence) {
    let n = s.people.len();
    let head = |p: &Person| if p.is_actor { [measure(&p.label, 20.0)[0].max(60.0), 100.0] } else { size_for(&Kind::Rectangle, &p.label, HAND, 20.0) };
    let heads: Vec<Pt> = s.people.iter().map(head).collect();
    let tallest = heads.iter().map(|h| h[1]).fold(0.0, f64::max);
    let loops = |t: &str| 70.0 + measure(&text::wrap(HAND, 16.0, t, 176.0), 16.0)[0];
    let note = |t: &str| add(room_for(t), [20.0, 14.0]);

    // far enough apart for what's between them
    let mut apart: Vec<(usize, usize, f64)> = (1..n).map(|i| (i - 1, i, (heads[i - 1][0] + heads[i][0]) / 2.0 + 40.0)).collect();
    for step in &s.steps {
        match step {
            Step::Message { from, to, text, .. } if from == to => apart.push((*from, from + 1, loops(text) + 10.0)),
            Step::Message { from, to, text, .. } => apart.push((*from.min(to), *from.max(to), room_for(text)[0] + 60.0)),
            Step::Note { side: Side::Right, last, text, .. } => apart.push((*last, last + 1, note(text)[0] + 40.0)),
            Step::Note { side: Side::Left, first, text, .. } if *first > 0 => apart.push((first - 1, *first, note(text)[0] + 40.0)),
            Step::Note { first, last, text, .. } if first == last => {
                let half = note(text)[0] / 2.0 + 20.0;
                apart.push((*first, first + 1, half));
                if *first > 0 {
                    apart.push((first - 1, *first, half));
                }
            }
            Step::Note { side: Side::Over, first, last, text } => apart.push((*first, *last, note(text)[0] - 60.0)),
            _ => {}
        }
    }
    let mut x = vec![0.0; n];
    for i in 1..n {
        x[i] = apart.iter().filter(|a| a.1 == i).map(|a| x[a.0] + a.2).fold(x[i - 1], f64::max);
    }

    let mut y = tallest + 20.0;
    let mut bars: Vec<(usize, usize, f64, f64)> = vec![];
    let mut active: Vec<Vec<f64>> = vec![vec![]; n];
    let mut parts: Vec<Part> = vec![];
    let mut open: Vec<Part> = vec![];
    let mut notes = vec![];
    let mut messages = vec![];
    let mut latest = y;
    fn reach(open: &mut [Part], a: f64, b: f64) {
        for (i, p) in open.iter_mut().rev().enumerate() {
            let more = 20.0 + 12.0 * i as f64;
            p.x = [p.x[0].min(a - more), p.x[1].max(b + more)];
        }
    }
    for (k, step) in s.steps.iter().enumerate() {
        match step {
            Step::Message { from, to, text, dashed, heads } => {
                let depth = |i: usize| active[i].len() + matches!(s.steps.get(k + 1), Some(Step::Activate(a)) if *a == i && i == *to) as usize;
                // the side of the bar, if there's one
                let side = |i: usize, right: bool| match depth(i) {
                    0 => x[i],
                    d => x[i] + (d - 1) as f64 * 5.0 + if right { 6.0 } else { -6.0 },
                };
                let h = if from == to { measure(&text::wrap(HAND, 16.0, text, 176.0), 16.0)[1].max(30.0) } else { room_for(text)[1] };
                y += h / 2.0 + 12.0;
                latest = y;
                if from == to {
                    let a = side(*from, true);
                    messages.push((vec![[a, y - 14.0], [a + 45.0, y - 14.0], [a + 45.0, y + 14.0], [a, y + 14.0]], text, *dashed, *heads));
                    reach(&mut open, x[*from], x[*from] + loops(text));
                } else {
                    messages.push((vec![[side(*from, from < to), y], [side(*to, to < from), y]], text, *dashed, *heads));
                    reach(&mut open, x[*from.min(to)], x[*from.max(to)]);
                }
                y += h / 2.0 + 12.0;
            }
            Step::Note { side, first, last, text } => {
                let [w, h] = note(text);
                let (a, b) = match side {
                    Side::Left => (x[*first] - 20.0 - w, x[*first] - 20.0),
                    Side::Right => (x[*last] + 20.0, x[*last] + 20.0 + w),
                    Side::Over => {
                        let half = (w / 2.0).max((x[*last] - x[*first]) / 2.0 + 30.0);
                        let c = (x[*first] + x[*last]) / 2.0;
                        (c - half, c + half)
                    }
                };
                y += 12.0;
                notes.push((Bounds { x1: a, y1: y, x2: b, y2: y + h }, text));
                reach(&mut open, a, b);
                y += h + 12.0;
            }
            Step::Open { kind, text } => {
                y += 16.0;
                open.push(Part { kind: kind.clone(), text: text.clone(), top: y, x: [f64::MAX, f64::MIN], cases: vec![] });
                y += 34.0;
            }
            Step::Else(text) => {
                y += 10.0;
                if let Some(p) = open.last_mut() {
                    p.cases.push((y, text.clone()));
                }
                y += if text.is_empty() { 8.0 } else { 30.0 };
            }
            Step::Close => {
                if let Some(mut p) = open.pop() {
                    if p.x[0] > p.x[1] {
                        p.x = [x[0] - 20.0, x[n - 1] + 20.0];
                    }
                    let title = measure(&p.kind, 16.0)[0] + measure(&p.text, 16.0)[0] + 60.0;
                    let widest = p.cases.iter().map(|c| measure(&c.1, 16.0)[0] + 40.0).fold(title, f64::max);
                    p.x[1] = p.x[1].max(p.x[0] + widest);
                    reach(&mut open, p.x[0] + 8.0, p.x[1] - 8.0);
                    y += 12.0;
                    // its height, from here on
                    p.cases.push((y, String::new()));
                    parts.push(p);
                    y += 12.0;
                }
            }
            Step::Activate(i) => active[*i].push(latest),
            Step::Deactivate(i) => {
                if let Some(top) = active[*i].pop() {
                    bars.push((*i, active[*i].len(), top, latest));
                }
            }
        }
    }
    y += 24.0;
    for (i, a) in active.iter().enumerate() {
        bars.extend(a.iter().enumerate().map(|(d, top)| (i, d, *top, y - 12.0)));
    }

    for (i, p) in s.people.iter().enumerate() {
        pen.line(&[[x[i], heads[i][1].max(tallest)], [x[i], y]], Look { stroke: GREY, width: 0, dashed: true, ..PLAIN });
        for top in [tallest - heads[i][1], y] {
            let b = Bounds { x1: x[i] - heads[i][0] / 2.0, y1: top, x2: x[i] + heads[i][0] / 2.0, y2: top + heads[i][1] };
            if p.is_actor {
                actor(pen, &p.label, b);
            } else {
                let id = pen.shape(Kind::Rectangle, b, Look { fill: HEADER, round: true, ..PLAIN });
                pen.label(&id, &p.label, 20.0, INK);
            }
        }
    }
    bars.sort_by_key(|b| b.1);
    for (i, depth, top, bottom) in bars {
        let c = x[i] + depth as f64 * 5.0;
        let b = Bounds { x1: c - 6.0, y1: top, x2: c + 6.0, y2: bottom.max(top + 16.0) };
        pen.shape(Kind::Rectangle, b, Look { fill: LIGHT, width: 0, ..PLAIN });
    }
    // the outer ones first
    parts.sort_by(|a, b| a.top.total_cmp(&b.top));
    for p in parts {
        let bottom = p.cases.last().map_or(p.top, |c| c.0);
        let frame = Look { fill: "transparent", stroke: GREY, width: 0, ..PLAIN };
        pen.shape(Kind::Rectangle, Bounds { x1: p.x[0], y1: p.top, x2: p.x[1], y2: bottom }, frame);
        let w = measure(&p.kind, 16.0)[0] + 20.0;
        let tag = pen.shape(Kind::Rectangle, Bounds { x1: p.x[0], y1: p.top, x2: p.x[0] + w, y2: p.top + 26.0 }, Look { fill: LIGHT, ..frame });
        pen.label(&tag, &p.kind, 16.0, INK);
        pen.text(&p.text, [p.x[0] + w + 10.0, p.top + 4.0], false, 16.0, INK);
        for (at, text) in &p.cases[..p.cases.len() - 1] {
            pen.line(&[[p.x[0], *at], [p.x[1], *at]], Look { dashed: true, ..frame });
            pen.text(text, [p.x[0] + 10.0, at + 5.0], false, 16.0, INK);
        }
    }
    for (pts, text, dashed, heads) in messages {
        let id = pen.arrow(&pts, Look { dashed, ..PLAIN }, heads);
        if pts.len() > 2 {
            pen.ed.edit(&id, |e| set_arrow_type(e, ArrowType::Sharp));
            let text = text::wrap(HAND, 16.0, text, 176.0);
            let h = measure(&text, 16.0)[1];
            pen.text(&text, [pts[1][0] + 10.0, (pts[1][1] + pts[2][1] - h) / 2.0], false, 16.0, INK);
        } else {
            pen.label(&id, text, 16.0, INK);
        }
    }
    for (b, text) in notes {
        let id = pen.shape(Kind::Rectangle, b, Look { fill: NOTE, width: 0, ..PLAIN });
        pen.label(&id, text, 16.0, INK);
    }
    pen.title(&s.title);
}

/// A stick figure with a name below.
fn actor(pen: &mut Pen, name: &str, b: Bounds) {
    pen.grouped(|pen| {
        let (x, y) = (b.center()[0], b.y1);
        pen.shape(Kind::Ellipse, Bounds { x1: x - 10.0, y1: y, x2: x + 10.0, y2: y + 20.0 }, PLAIN);
        pen.line(&[[x, y + 20.0], [x, y + 46.0]], PLAIN);
        pen.line(&[[x - 18.0, y + 30.0], [x + 18.0, y + 30.0]], PLAIN);
        pen.line(&[[x - 14.0, y + 66.0], [x, y + 46.0], [x + 14.0, y + 66.0]], PLAIN);
        pen.text(name, [x, y + 72.0], true, 20.0, INK);
    });
}
