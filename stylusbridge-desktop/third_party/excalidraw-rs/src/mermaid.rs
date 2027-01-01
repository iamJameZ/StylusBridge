//! Reads Mermaid, the language AI services and many documents describe diagrams in.

use crate::color;
use crate::layout::Direction;

/// What's wrong, and in which line. Without a line it isn't a kind of diagram that's known.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Fault {
    UnknownKind(String),
    Line(usize, String),
    Empty,
}

pub enum Diagram {
    Graph(Graph),
    Sequence(Sequence),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Shape {
    #[default]
    Rectangle,
    Rounded,
    Stadium,
    Subroutine,
    Cylinder,
    Circle,
    DoubleCircle,
    Diamond,
    /// Where states begin and end.
    Start,
    End,
    /// Where states split up or come together.
    Bar,
    Note,
    /// A name with lists below.
    Table,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Style {
    pub fill: Option<String>,
    pub stroke: Option<String>,
    pub color: Option<String>,
    pub dashed: bool,
    pub bold: bool,
}

/// A box, or a group of them.
#[derive(Clone, Debug, Default)]
pub struct Item {
    pub id: String,
    pub label: String,
    pub shape: Shape,
    /// The lists of a table. Tabs separate columns.
    pub lists: Vec<Vec<String>>,
    pub parent: Option<usize>,
    pub is_group: bool,
    pub direction: Option<Direction>,
    pub style: Style,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Line {
    #[default]
    Solid,
    Dashed,
    Thick,
    /// Only there to arrange boxes.
    Hidden,
}

#[derive(Clone, Debug, Default)]
pub struct Edge {
    pub from: usize,
    pub to: usize,
    pub label: String,
    pub line: Line,
    /// The arrowheads at the start and the end, as elements have them.
    pub heads: [Option<&'static str>; 2],
    /// What's written next to the ends.
    pub ends: [String; 2],
}

#[derive(Clone, Debug)]
pub struct Graph {
    pub title: String,
    pub direction: Direction,
    pub items: Vec<Item>,
    pub edges: Vec<Edge>,
}

#[derive(Clone, Debug, Default)]
pub struct Person {
    pub id: String,
    pub label: String,
    pub is_actor: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Left,
    Right,
    Over,
}

#[derive(Clone, Debug)]
pub enum Step {
    Message { from: usize, to: usize, text: String, dashed: bool, heads: [Option<&'static str>; 2] },
    Note { side: Side, first: usize, last: usize, text: String },
    /// The start of a part that's repeated, or only done sometimes.
    Open { kind: String, text: String },
    Else(String),
    Close,
    Activate(usize),
    Deactivate(usize),
}

#[derive(Clone, Debug, Default)]
pub struct Sequence {
    pub title: String,
    pub people: Vec<Person>,
    pub steps: Vec<Step>,
}

/// The Mermaid in an answer, which may have words or a code block around it.
pub fn find(text: &str) -> &str {
    let text = text.rsplit("</think>").next().unwrap_or_default();
    let Some(start) = text.find("```") else { return text.trim() };
    let rest = &text[start + 3..];
    let rest = rest.split_once('\n').map_or("", |r| r.1);
    rest.split("```").next().unwrap_or_default().trim()
}

pub fn parse(source: &str) -> Result<Diagram, Fault> {
    let source = find(source);
    let mut title = String::new();
    let mut lines: Vec<(usize, &str)> = vec![];
    let mut in_front = false;
    for (i, l) in source.lines().enumerate() {
        let s = l.trim();
        if s == "---" && (in_front || lines.is_empty()) {
            in_front = !in_front;
        } else if in_front {
            if let Some(t) = s.strip_prefix("title:") {
                title = clean(t);
            }
        } else if !s.is_empty() && !s.starts_with("%%") && !s.starts_with("accTitle") && !s.starts_with("accDescr") {
            lines.push((i + 1, l.trim_end()));
        }
    }
    if lines.is_empty() {
        return Err(Fault::Empty);
    }
    let (first, body) = (lines[0].1.trim(), &lines[1..]);
    let kind = first.split([' ', ';', ':']).next().unwrap_or_default();
    let mut g = Builder::new(title);
    match kind {
        "graph" | "flowchart" | "flowchart-elk" => {
            let mut words = first[kind.len()..].splitn(2, ';');
            if let Some(d) = words.next().and_then(|w| direction(w.trim())) {
                g.graph.direction = d;
            }
            // more may follow on the same line
            if let Some(rest) = words.next() {
                g.run(&[(lines[0].0, rest)], Builder::flow_line)?;
            }
            g.run(body, Builder::flow_line)?;
        }
        "stateDiagram" | "stateDiagram-v2" => g.run(body, Builder::state_line)?,
        "classDiagram" | "classDiagram-v2" => g.run(body, Builder::class_line)?,
        "erDiagram" => g.run(body, Builder::entity_line)?,
        "mindmap" => g.mind_map(body)?,
        "sequenceDiagram" => return sequence(g.graph.title, body).map(Diagram::Sequence),
        _ => return Err(Fault::UnknownKind(kind.chars().take(40).collect())),
    }
    g.finish()
}

fn direction(s: &str) -> Option<Direction> {
    Some(match s {
        "TB" | "TD" => Direction::Down,
        "BT" => Direction::Up,
        "LR" => Direction::Right,
        "RL" => Direction::Left,
        _ => return None,
    })
}

/// A text without quotes, markup and codes for characters.
fn clean(s: &str) -> String {
    let mut s = s.trim();
    for q in ["\"", "'", "`"] {
        if s.len() > 1
            && let Some(inner) = s.strip_prefix(q).and_then(|r| r.strip_suffix(q))
        {
            s = inner.trim();
        }
    }
    let s = s.replace("\\n", "\n").replace("**", "");
    let mut out = String::new();
    let mut rest = &s[..];
    while let Some(c) = rest.chars().next() {
        let code = |open: char| -> Option<(&str, usize)> {
            let end = rest.find(';').filter(|e| *e < 10 && c == open)?;
            Some((&rest[1..end], end + 1))
        };
        if c == '<'
            && let Some(end) = rest.find('>')
            && rest[1..].starts_with(|c: char| c.is_ascii_alphabetic() || c == '/')
            && ["br", "b", "i", "u", "em", "strong", "small", "sub", "sup", "span", "div", "p", "code"]
                .contains(&rest[1..end].trim_start_matches('/').split([' ', '/']).next().unwrap_or_default().to_lowercase().as_str())
        {
            if rest[1..end].to_lowercase().starts_with("br") {
                out.push('\n');
            }
            rest = &rest[end + 1..];
            continue;
        }
        if let Some((name, len)) = code('&').or_else(|| code('#')) {
            let number = name.trim_start_matches('#').parse().ok().and_then(char::from_u32);
            let known = match name {
                "amp" => Some('&'),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "quot" => Some('"'),
                "apos" => Some('\''),
                "nbsp" => Some(' '),
                _ => number,
            };
            if let Some(k) = known {
                out.push(k);
                rest = &rest[len..];
                continue;
            }
        }
        // the names of icons
        if out.is_empty() || out.ends_with(' ') {
            let word = rest.split(' ').next().unwrap_or_default();
            if ["fa:fa-", "fas:fa-", "fab:fa-", "far:fa-", "fal:fa-"].iter().any(|p| word.starts_with(p)) {
                rest = rest[word.len()..].trim_start();
                continue;
            }
        }
        out.push(c);
        rest = &rest[c.len_utf8()..];
    }
    out.lines().map(str::trim).collect::<Vec<_>>().join("\n").trim().to_string()
}

/// Reads `fill:#fff,stroke:#000` and so on.
fn style(s: &str) -> Style {
    let mut out = Style::default();
    for part in s.trim_end_matches(';').split(',') {
        let Some((k, v)) = part.split_once(':') else { continue };
        let v = v.trim().trim_end_matches("!important").trim();
        let color = || color::parse(v).map(|_| v.to_string());
        match k.trim() {
            "fill" => out.fill = color(),
            "stroke" => out.stroke = color(),
            "color" => out.color = color(),
            "stroke-dasharray" => out.dashed = v != "0",
            "stroke-width" => out.bold = v.trim_end_matches("px").trim().parse::<f64>().is_ok_and(|w| w >= 3.0),
            _ => {}
        }
    }
    out
}

/// What's left of a line that's read from left to right.
struct Rest<'a>(&'a str);

impl<'a> Rest<'a> {
    fn space(&mut self) {
        self.0 = self.0.trim_start();
    }

    fn take(&mut self, s: &str) -> bool {
        let r = self.0.strip_prefix(s);
        self.0 = r.unwrap_or(self.0);
        r.is_some()
    }

    fn run(&mut self, of: impl Fn(char) -> bool) -> &'a str {
        let n = self.0.find(|c| !of(c)).unwrap_or(self.0.len());
        let (a, b) = self.0.split_at(n);
        self.0 = b;
        a
    }

    fn until(&mut self, s: &str) -> Option<&'a str> {
        let (a, b) = self.0.split_once(s)?;
        self.0 = b;
        Some(a)
    }

    /// A word that names something.
    fn id(&mut self) -> &'a str {
        let mut end = 0;
        let mut chars = self.0.char_indices().peekable();
        while let Some((i, c)) = chars.next() {
            let next = chars.peek().map(|n| n.1);
            let joins = matches!(c, '-' | '.' | '/') && i > 0 && next.is_some_and(char::is_alphanumeric);
            if !c.is_alphanumeric() && c != '_' && !joins {
                break;
            }
            end = i + c.len_utf8();
        }
        let (a, b) = self.0.split_at(end);
        self.0 = b;
        a
    }
}

struct Builder {
    graph: Graph,
    /// The groups that are open, or something else that ends the same way.
    open: Vec<Option<usize>>,
    styles: Vec<(String, Style)>,
    /// Which boxes have which styles.
    styled: Vec<(String, String)>,
    /// A table or a note that goes on in the next lines.
    into: Option<usize>,
}

type Done = Option<()>;

impl Builder {
    fn new(title: String) -> Self {
        let graph = Graph { title, direction: Direction::Down, items: vec![], edges: vec![] };
        Builder { graph, open: vec![], styles: vec![], styled: vec![], into: None }
    }

    fn run(&mut self, lines: &[(usize, &str)], one: fn(&mut Self, &str) -> Done) -> Result<(), Fault> {
        for (n, l) in lines {
            if self.common(l.trim()).is_none() {
                one(self, l.trim()).ok_or_else(|| Fault::Line(*n, l.trim().chars().take(80).collect()))?;
            }
        }
        Ok(())
    }

    fn finish(mut self) -> Result<Diagram, Fault> {
        for (id, name) in std::mem::take(&mut self.styled) {
            let found = self.styles.iter().rev().find(|s| s.0 == name).map(|s| s.1.clone());
            if let (Some(s), Some(i)) = (found, self.find(&id)) {
                let own = &mut self.graph.items[i].style;
                own.fill = own.fill.take().or(s.fill);
                own.stroke = own.stroke.take().or(s.stroke);
                own.color = own.color.take().or(s.color);
                own.dashed |= s.dashed;
                own.bold |= s.bold;
            }
        }
        if let Some((_, s)) = self.styles.iter().find(|s| s.0 == "default") {
            for i in self.graph.items.iter_mut().filter(|i| i.style == Style::default() && !i.is_group) {
                i.style = s.clone();
            }
        }
        // a group without anything in it is a box
        for i in 0..self.graph.items.len() {
            if self.graph.items[i].is_group && !self.graph.items.iter().any(|o| o.parent == Some(i)) {
                self.graph.items[i].is_group = false;
            }
        }
        if self.graph.items.is_empty() { Err(Fault::Empty) } else { Ok(Diagram::Graph(self.graph)) }
    }

    /// What several kinds have in common: styles, and what isn't drawn.
    fn common(&mut self, l: &str) -> Done {
        if self.into.is_some() {
            return None;
        }
        let (word, rest) = l.split_once(' ').unwrap_or((l, ""));
        let rest = rest.trim();
        match word {
            "classDef" => {
                let (names, s) = rest.split_once(' ')?;
                let s = style(s);
                names.split(',').for_each(|n| self.styles.push((n.trim().into(), s.clone())));
            }
            "style" => {
                let (ids, s) = rest.split_once(' ')?;
                let s = style(s);
                for id in ids.split(',') {
                    let i = self.item(id.trim());
                    self.graph.items[i].style = s.clone();
                }
            }
            "class" | "cssClass" if !rest.contains('{') => {
                let (ids, name) = rest.trim_end_matches(';').rsplit_once(' ')?;
                if name.contains(['[', '"', '~', ':']) {
                    return None;
                }
                ids.replace('"', "").split(',').for_each(|i| self.styled.push((i.trim().into(), name.trim().into())));
            }
            "linkStyle" | "click" | "link" | "callback" | "href" if !rest.starts_with(['-', '=', '<', ':']) => {}
            "direction" => {
                let d = direction(rest.trim_end_matches(';'))?;
                match self.open.iter().rev().flatten().next() {
                    Some(g) => self.graph.items[*g].direction = Some(d),
                    None => self.graph.direction = d,
                }
            }
            "title" | "title:" => self.graph.title = clean(rest),
            _ => return None,
        }
        Some(())
    }

    fn find(&self, id: &str) -> Option<usize> {
        self.graph.items.iter().position(|i| i.id == id)
    }

    fn is_inside(&self, mut i: usize, of: usize) -> bool {
        while i != of {
            match self.graph.items[i].parent {
                Some(p) => i = p,
                None => return false,
            }
        }
        true
    }

    /// The box with this name, new if there's none yet. It's in the group it's first mentioned in.
    fn item(&mut self, id: &str) -> usize {
        let group = self.open.iter().rev().flatten().next().copied();
        let i = self.find(id).unwrap_or_else(|| {
            self.graph.items.push(Item { id: id.into(), label: clean(id), ..Default::default() });
            self.graph.items.len() - 1
        });
        if let Some(g) = group.filter(|g| self.graph.items[i].parent.is_none() && !self.is_inside(*g, i)) {
            self.graph.items[i].parent = Some(g);
        }
        i
    }

    fn open_group(&mut self, id: &str, label: &str) {
        let i = self.item(id);
        let item = &mut self.graph.items[i];
        item.is_group = true;
        item.label = label.into();
        self.open.push(Some(i));
    }

    // ------------------------------------------------------------- flowcharts

    fn flow_line(&mut self, l: &str) -> Done {
        // several may be on a line
        let mut quoted = false;
        let mut depth = 0i32;
        let cut = l.char_indices().find(|(_, c)| {
            match c {
                '"' => quoted = !quoted,
                '[' | '(' | '{' if !quoted => depth += 1,
                ']' | ')' | '}' if !quoted => depth -= 1,
                _ => {}
            }
            *c == ';' && !quoted && depth <= 0
        });
        if let Some((i, _)) = cut {
            self.flow_line(&l[..i])?;
            return self.flow_line(l[i + 1..].trim());
        }
        if l.is_empty() || self.common(l).is_some() {
            return Some(());
        }
        if l == "end" {
            return self.open.pop().map(|_| ());
        }
        if let Some(rest) = l.strip_prefix("subgraph").filter(|r| r.is_empty() || r.starts_with([' ', '"'])) {
            let rest = rest.trim();
            let number = self.graph.items.len();
            match rest.split_once('[').filter(|_| rest.ends_with(']')) {
                Some((id, label)) if !id.trim().is_empty() => self.open_group(id.trim(), &clean(&label[..label.len() - 1])),
                Some((_, label)) => self.open_group(&format!("group {number}"), &clean(&label[..label.len() - 1])),
                None if rest.is_empty() => self.open_group(&format!("group {number}"), ""),
                None => self.open_group(rest.trim_matches('"'), &clean(rest)),
            }
            return Some(());
        }
        let mut r = Rest(l);
        let mut from = self.flow_boxes(&mut r)?;
        loop {
            r.space();
            if r.0.is_empty() {
                return Some(());
            }
            let edge = link(&mut r)?;
            r.space();
            let to = self.flow_boxes(&mut r)?;
            for a in &from {
                for b in &to {
                    self.graph.edges.push(Edge { from: *a, to: *b, ..edge.clone() });
                }
            }
            from = to;
        }
    }

    /// One box, or several with `&` between them.
    fn flow_boxes(&mut self, r: &mut Rest) -> Option<Vec<usize>> {
        let mut out = vec![];
        loop {
            r.space();
            out.push(self.flow_box(r)?);
            let before = r.0;
            r.space();
            if !r.take("&") {
                r.0 = before;
                return Some(out);
            }
        }
    }

    fn flow_box(&mut self, r: &mut Rest) -> Option<usize> {
        let id = r.id();
        if id.is_empty() {
            return None;
        }
        let i = self.item(id);
        if r.take("@{") {
            let inside = r.until("}")?;
            for part in inside.split(',') {
                let Some((k, v)) = part.split_once(':') else { continue };
                match k.trim() {
                    "label" => self.graph.items[i].label = clean(v),
                    "shape" => self.graph.items[i].shape = shape_named(v.trim()),
                    _ => {}
                }
            }
        } else if let Some((shape, label)) = shape_and_label(r)? {
            let item = &mut self.graph.items[i];
            (item.shape, item.label) = (shape, label);
        }
        if r.take(":::") {
            let class = r.id();
            self.styled.push((id.into(), class.into()));
        }
        Some(i)
    }

    // ----------------------------------------------------------------- states

    fn state(&mut self, name: &str, starts: bool) -> Option<usize> {
        let (name, class) = name.split_once(":::").map_or((name, None), |(n, c)| (n, Some(c)));
        let name = name.trim();
        if name == "[*]" {
            let group = self.open.iter().rev().flatten().next().map_or(usize::MAX, |g| *g);
            let i = self.item(&format!("{} {group}", if starts { "start" } else { "end" }));
            let item = &mut self.graph.items[i];
            item.shape = if starts { Shape::Start } else { Shape::End };
            item.label.clear();
            return Some(i);
        }
        if name.is_empty() || name.contains(char::is_whitespace) {
            return None;
        }
        if let Some(c) = class {
            self.styled.push((name.into(), c.trim().into()));
        }
        let i = self.item(name);
        if self.graph.items[i].shape == Shape::Rectangle {
            self.graph.items[i].shape = Shape::Rounded;
        }
        Some(i)
    }

    fn note(&mut self, of: usize, text: String) -> usize {
        // next to what it's about
        let parent = self.graph.items[of].parent;
        let id = format!("note {}", self.graph.items.len());
        self.graph.items.push(Item { id, label: text, shape: Shape::Note, parent, ..Default::default() });
        let to = self.graph.items.len() - 1;
        self.graph.edges.push(Edge { from: of, to, line: Line::Dashed, ..Default::default() });
        to
    }

    fn state_line(&mut self, l: &str) -> Done {
        if let Some(i) = self.into {
            if l == "end note" {
                self.into = None;
            } else {
                let label = &mut self.graph.items[i].label;
                *label = format!("{label}\n{}", clean(l)).trim().into();
            }
            return Some(());
        }
        if l == "}" {
            return self.open.pop().map(|_| ());
        }
        if l == "--" || l.starts_with("hide ") || l.starts_with("scale ") {
            return Some(());
        }
        if let Some(rest) = l.strip_prefix("note ") {
            let rest = rest.strip_prefix("left of ").or_else(|| rest.strip_prefix("right of "))?;
            let (name, text) = rest.split_once(':').map_or((rest, None), |(n, t)| (n, Some(t)));
            let of = self.state(name, true)?;
            let note = self.note(of, text.map(clean).unwrap_or_default());
            if text.is_none() {
                self.into = Some(note);
            }
            return Some(());
        }
        if let Some(rest) = l.strip_prefix("state ") {
            let (rest, opens) = rest.trim().strip_suffix('{').map_or((rest.trim(), false), |r| (r.trim(), true));
            let (rest, special) = rest.strip_suffix(">>").and_then(|r| r.split_once("<<")).map_or((rest, ""), |(r, s)| (r.trim(), s));
            let (label, id) = match rest.split_once(" as ") {
                Some((label, id)) => (clean(label), id.trim()),
                None => (clean(rest), rest.trim_matches('"')),
            };
            if opens {
                self.open_group(id, &label);
                return Some(());
            }
            let i = self.item(id);
            (self.graph.items[i].label, self.graph.items[i].shape) = (label, Shape::Rounded);
            match special {
                "choice" => self.graph.items[i].shape = Shape::Diamond,
                "fork" | "join" => self.graph.items[i].shape = Shape::Bar,
                _ => return Some(()),
            }
            self.graph.items[i].label.clear();
            return Some(());
        }
        if let Some((from, rest)) = l.split_once("-->") {
            let (to, label) = split_label(rest);
            let (from, to) = (self.state(from, true)?, self.state(to, false)?);
            self.graph.edges.push(Edge { from, to, label, heads: [None, Some("arrow")], ..Default::default() });
            return Some(());
        }
        let (name, text) = split_label(l);
        let i = self.state(name, true)?;
        if !text.is_empty() {
            let item = &mut self.graph.items[i];
            item.label = if item.label == item.id { text } else { format!("{}\n{text}", item.label) };
        }
        Some(())
    }

    // ---------------------------------------------------------------- classes

    fn class(&mut self, r: &mut Rest) -> Option<usize> {
        r.space();
        let id = if r.take("`") { r.until("`")? } else { r.id() };
        if id.is_empty() {
            return None;
        }
        let i = self.item(id);
        if self.graph.items[i].shape != Shape::Table {
            self.graph.items[i].shape = Shape::Table;
            self.graph.items[i].lists = vec![vec![], vec![]];
        }
        if r.take("~") {
            let of = r.until("~")?;
            self.graph.items[i].label = format!("{id}<{of}>");
        }
        if r.take("[") {
            self.graph.items[i].label = clean(r.until("]")?);
        }
        if r.take(":::") {
            let class = r.id();
            self.styled.push((id.into(), class.into()));
        }
        Some(i)
    }

    fn member(&mut self, class: usize, s: &str) {
        let item = &mut self.graph.items[class];
        if let Some(kind) = s.strip_prefix("<<").and_then(|r| r.strip_suffix(">>")) {
            item.label = format!("«{}»\n{}", kind.trim(), item.label);
            return;
        }
        let s = clean(s.trim_end_matches(['$', '*']));
        // List~int~
        let mut open = true;
        let s: String = s
            .chars()
            .map(|c| match c {
                '~' if !std::mem::replace(&mut open, false) => {
                    open = true;
                    '>'
                }
                '~' => '<',
                c => c,
            })
            .collect();
        item.lists[s.contains('(') as usize].push(s);
    }

    fn class_line(&mut self, l: &str) -> Done {
        if let Some(i) = self.into {
            if l == "}" {
                self.into = None;
            } else {
                self.member(i, l);
            }
            return Some(());
        }
        if l == "}" {
            return self.open.pop().map(|_| ());
        }
        if let Some(name) = l.strip_prefix("namespace ").and_then(|r| r.strip_suffix('{')) {
            self.open_group(name.trim(), &clean(name));
            return Some(());
        }
        if let Some(rest) = l.strip_prefix("note ") {
            match rest.strip_prefix("for ") {
                Some(rest) => {
                    let mut r = Rest(rest);
                    let of = self.class(&mut r)?;
                    self.note(of, clean(r.0));
                }
                None => {
                    let i = self.item(&format!("note {}", self.graph.items.len()));
                    let item = &mut self.graph.items[i];
                    (item.shape, item.label) = (Shape::Note, clean(rest));
                }
            }
            return Some(());
        }
        if let Some((kind, name)) = l.strip_prefix("<<").and_then(|r| r.split_once(">>")) {
            let i = self.class(&mut Rest(name))?;
            self.member(i, &format!("<<{kind}>>"));
            return Some(());
        }
        if let Some(rest) = l.strip_prefix("class ") {
            let mut r = Rest(rest);
            let i = self.class(&mut r)?;
            r.space();
            if r.take("{") {
                match r.0.trim().strip_suffix('}') {
                    Some(inside) => inside.split(';').filter(|m| !m.trim().is_empty()).for_each(|m| self.member(i, m.trim())),
                    None if r.0.trim().is_empty() => self.into = Some(i),
                    None => return None,
                }
            }
            return Some(());
        }
        let mut r = Rest(l);
        let from = self.class(&mut r)?;
        r.space();
        if r.take(":") {
            self.member(from, r.0.trim());
            return Some(());
        }
        let quoted = |r: &mut Rest| {
            r.space();
            if r.take("\"") { r.until("\"").map(clean) } else { Some(String::new()) }
        };
        let first = quoted(&mut r)?;
        r.space();
        let start = [("<|", "triangle_outline"), ("*", "diamond"), ("o", "diamond_outline"), ("<", "arrow"), ("()", "circle_outline")];
        let start = start.iter().find(|h| r.take(h.0)).map(|h| h.1);
        let line = if r.take("--") {
            Line::Solid
        } else if r.take("..") {
            Line::Dashed
        } else {
            return None;
        };
        let end = [("|>", "triangle_outline"), ("*", "diamond"), (">", "arrow"), ("()", "circle_outline")];
        let mut end = end.iter().find(|h| r.take(h.0)).map(|h| h.1);
        if end.is_none() && (r.0.starts_with("o ") || r.0.starts_with("o\"")) {
            r.take("o");
            end = Some("diamond_outline");
        }
        let second = quoted(&mut r)?;
        let to = self.class(&mut r)?;
        let (rest, label) = split_label(r.0);
        rest.is_empty().then_some(())?;
        self.graph.edges.push(Edge { from, to, label, line, heads: [start, end], ends: [first, second] });
        Some(())
    }

    // --------------------------------------------------------------- entities

    fn entity(&mut self, r: &mut Rest) -> Option<usize> {
        r.space();
        let id = if r.take("\"") { r.until("\"")? } else { r.id() };
        if id.is_empty() {
            return None;
        }
        let i = self.item(id);
        if self.graph.items[i].shape != Shape::Table {
            self.graph.items[i].shape = Shape::Table;
            self.graph.items[i].lists = vec![vec![]];
        }
        if r.take("[") {
            self.graph.items[i].label = clean(r.until("]")?);
        }
        if r.take(":::") {
            let class = r.id();
            self.styled.push((id.into(), class.into()));
        }
        Some(i)
    }

    fn entity_line(&mut self, l: &str) -> Done {
        if let Some(i) = self.into {
            if l == "}" {
                self.into = None;
                return Some(());
            }
            // what's said about it would make the table too wide
            let l = l.split('"').next().unwrap_or_default();
            let mut words = l.split_whitespace();
            let (kind, name) = (words.next()?, words.next()?);
            let keys: String = words.collect::<Vec<_>>().join(" ");
            self.graph.items[i].lists[0].push(format!("{kind}\t{name}\t{keys}"));
            return Some(());
        }
        let mut r = Rest(l);
        let from = self.entity(&mut r)?;
        r.space();
        if r.0.is_empty() {
            return Some(());
        }
        if r.take("{") {
            if r.0.trim() != "}" {
                r.0.trim().is_empty().then_some(())?;
                self.into = Some(from);
            }
            return Some(());
        }
        const ONE: &str = "cardinality_exactly_one";
        const MAYBE: &str = "cardinality_zero_or_one";
        const ANY: &str = "cardinality_zero_or_many";
        const SOME: &str = "cardinality_one_or_many";
        let start = [("|o", MAYBE), ("||", ONE), ("}o", ANY), ("}|", SOME)].into_iter().find(|h| r.take(h.0))?.1;
        let line = if r.take("--") {
            Line::Solid
        } else if r.take("..") || r.take(".-") || r.take("-.") {
            Line::Dashed
        } else {
            return None;
        };
        let end = [("o|", MAYBE), ("||", ONE), ("o{", ANY), ("|{", SOME)].into_iter().find(|h| r.take(h.0))?.1;
        let to = self.entity(&mut r)?;
        let (rest, label) = split_label(r.0);
        rest.is_empty().then_some(())?;
        self.graph.edges.push(Edge { from, to, label, line, heads: [Some(start), Some(end)], ..Default::default() });
        Some(())
    }

    // -------------------------------------------------------------- mind maps

    fn mind_map(&mut self, lines: &[(usize, &str)]) -> Result<(), Fault> {
        const BRANCHES: [&str; 6] = ["#a5d8ff", "#b2f2bb", "#ffec99", "#ffc9c9", "#d0bfff", "#99e9f2"];
        self.graph.direction = Direction::Right;
        // how far in each one is that others may belong to
        let mut above: Vec<(usize, usize)> = vec![];
        let mut branches = 0;
        for (n, l) in lines {
            let s = l.trim();
            if s.starts_with("::") {
                continue;
            }
            let depth = l.len() - l.trim_start().len();
            let s = s.split(":::").next().unwrap_or_default().trim();
            let mut r = Rest(s);
            r.id();
            let shaped = shape_and_label(&mut r).flatten().filter(|_| r.0.is_empty());
            let (shape, label) = shaped.unwrap_or((Shape::Rounded, clean(s)));
            above.retain(|a| a.0 < depth);
            let i = self.graph.items.len();
            let mut item = Item { id: i.to_string(), label, shape, ..Default::default() };
            match above.last() {
                Some((_, parent)) => {
                    item.style.fill = self.graph.items[*parent].style.fill.clone();
                    if above.len() == 1 {
                        item.style.fill = Some(BRANCHES[branches % BRANCHES.len()].into());
                        branches += 1;
                    }
                    self.graph.edges.push(Edge { from: *parent, to: i, ..Default::default() });
                }
                None if i > 0 => return Err(Fault::Line(*n, s.into())),
                None => {}
            }
            self.graph.items.push(item);
            above.push((depth, i));
        }
        Ok(())
    }
}

/// `b : what's written on it`
fn split_label(s: &str) -> (&str, String) {
    // not the ::: of a style
    let at = s.char_indices().find(|(i, c)| *c == ':' && !s[i + 1..].starts_with(':') && !s[..*i].ends_with(':'));
    at.map_or((s.trim(), String::new()), |(i, _)| (s[..i].trim(), clean(&s[i + 1..])))
}

const BRACKETS: [(&str, &[&str], Shape); 13] = [
    ("(((", &[")))"], Shape::DoubleCircle),
    ("([", &["])"], Shape::Stadium),
    ("((", &["))"], Shape::Circle),
    ("(", &[")"], Shape::Rounded),
    ("[[", &["]]"], Shape::Subroutine),
    ("[(", &[")]"], Shape::Cylinder),
    ("[/", &["/]", "\\]"], Shape::Rectangle),
    ("[\\", &["\\]", "/]"], Shape::Rectangle),
    ("[", &["]"], Shape::Rectangle),
    ("{{", &["}}"], Shape::Rectangle),
    ("{", &["}"], Shape::Diamond),
    (">", &["]"], Shape::Rectangle),
    ("))", &["(("], Shape::Rectangle),
];

/// The outer `None` is for a bracket that isn't closed.
fn shape_and_label(r: &mut Rest) -> Option<Option<(Shape, String)>> {
    let Some((_, ends, shape)) = BRACKETS.iter().find(|b| r.take(b.0)) else { return Some(None) };
    let before = r.0;
    if before.trim_start().starts_with('"') {
        r.space();
        r.take("\"");
        let label = r.until("\"")?;
        r.space();
        if ends.iter().any(|e| r.take(e)) {
            return Some(Some((*shape, clean(label))));
        }
        // quotes only around a part of it
        r.0 = before;
    }
    let (at, end) = ends.iter().filter_map(|e| Some((r.0.find(e)?, e))).min()?;
    // the text may end with the same bracket: f(x))
    let label = &r.0[..at];
    r.0 = &r.0[at + end.len()..];
    let mut label = label.to_string();
    let missing = label.matches('(').count().saturating_sub(label.matches(')').count());
    if *ends == [")"] {
        for _ in 0..missing {
            if let Some(more) = r.until(")") {
                label = format!("{label}){more}");
            }
        }
    }
    Some(Some((*shape, clean(&label))))
}

fn shape_named(s: &str) -> Shape {
    match s.trim_matches('"') {
        "stadium" | "pill" | "terminal" => Shape::Stadium,
        "fr-rect" | "subroutine" | "subprocess" | "subproc" | "framed-rectangle" => Shape::Subroutine,
        "cyl" | "cylinder" | "database" | "db" | "disk" | "lin-cyl" | "das" | "h-cyl" => Shape::Cylinder,
        "circle" | "circ" | "sm-circ" => Shape::Circle,
        "dbl-circ" | "double-circle" | "fr-circ" | "stop" => Shape::DoubleCircle,
        "diam" | "diamond" | "decision" | "question" => Shape::Diamond,
        "fork" | "join" => Shape::Bar,
        "comment" | "brace" | "note" => Shape::Note,
        "rounded" | "event" => Shape::Rounded,
        _ => Shape::Rectangle,
    }
}

/// The line between two boxes, with what's written on it.
fn link(r: &mut Rest) -> Option<Edge> {
    let mut e = Edge::default();
    // a name for the line
    if let Some((id, rest)) = r.0.split_once('@').filter(|(id, rest)| id.chars().all(char::is_alphanumeric) && rest.starts_with(['-', '=', '<'])) {
        let _ = id;
        r.0 = rest;
    }
    if r.0.starts_with("~~~") {
        r.run(|c| c == '~');
        e.line = Line::Hidden;
        return Some(e);
    }
    for (c, head) in [("<", "arrow"), ("o", "circle"), ("x", "bar")] {
        if r.0.strip_prefix(c).is_some_and(|n| ["--", "==", "-."].iter().any(|l| n.starts_with(l))) {
            r.take(c);
            e.heads[0] = Some(head);
        }
    }
    let end = |r: &mut Rest, e: &mut Edge| {
        for (c, head) in [(">", "arrow"), ("o", "circle"), ("x", "bar")] {
            let after = r.0.strip_prefix(c).map(|n| c == ">" || n.starts_with([' ', '|']));
            if after == Some(true) {
                r.take(c);
                e.heads[1] = Some(head);
                return true;
            }
        }
        false
    };
    let (body, close) = if r.0.starts_with("==") {
        e.line = Line::Thick;
        ('=', "==")
    } else if r.0.starts_with("-.") {
        e.line = Line::Dashed;
        ('.', ".-")
    } else if r.0.starts_with("--") {
        ('-', "--")
    } else {
        return None;
    };
    let whole = if body == '.' {
        r.take("-");
        r.run(|c| c == '.');
        r.take("-")
    } else {
        r.run(|c| c == body).len() > 2
    };
    let ended = end(r, &mut e);
    if !ended && !whole {
        // the text is in the middle of the line
        let text = r.until(close)?;
        e.label = clean(text);
        r.run(|c| c == body || c == '-');
        end(r, &mut e);
    }
    r.space();
    if r.take("|") {
        e.label = clean(r.until("|")?);
        // a common slip: -->|text|> B
        r.take(">");
    }
    Some(e)
}

// ----------------------------------------------------------------- sequences

fn sequence(title: String, lines: &[(usize, &str)]) -> Result<Sequence, Fault> {
    let mut s = Sequence { title, ..Default::default() };
    // whether the parts that are open are drawn
    let mut open: Vec<bool> = vec![];
    let mut number: Option<usize> = None;
    for (n, l) in lines {
        let l = l.trim().trim_end_matches(';');
        sequence_line(&mut s, l, &mut open, &mut number).ok_or_else(|| Fault::Line(*n, l.chars().take(80).collect()))?;
    }
    s.steps.extend(open.iter().filter(|o| **o).map(|_| Step::Close));
    if s.people.is_empty() { Err(Fault::Empty) } else { Ok(s) }
}

fn sequence_line(s: &mut Sequence, l: &str, open: &mut Vec<bool>, number: &mut Option<usize>) -> Done {
    fn person(s: &mut Sequence, id: &str) -> Option<usize> {
        let id = id.trim();
        if id.is_empty() {
            return None;
        }
        Some(s.people.iter().position(|p| p.id == id).unwrap_or_else(|| {
            s.people.push(Person { id: id.into(), label: clean(id), is_actor: false });
            s.people.len() - 1
        }))
    }
    let l = l.strip_prefix("create ").unwrap_or(l);
    let (word, rest) = l.split_once(' ').unwrap_or((l, ""));
    let rest = rest.trim();
    // people can have these names as well
    let is_message = ["->", "-x", "-)", "--"].iter().any(|a| rest.starts_with(a));
    match word.to_lowercase().as_str() {
        _ if is_message => {}
        "participant" | "actor" => {
            let (id, label) = rest.split_once(" as ").unwrap_or((rest, rest));
            let id = id.split("@{").next().unwrap_or_default();
            let label = if label == rest { id } else { label };
            let i = person(s, id)?;
            s.people[i].label = clean(label);
            s.people[i].is_actor = word.eq_ignore_ascii_case("actor");
            return Some(());
        }
        "autonumber" => {
            *number = (rest != "off").then(|| rest.split(' ').next().and_then(|n| n.parse().ok()).unwrap_or(1));
            return Some(());
        }
        "title" | "title:" => {
            s.title = clean(rest);
            return Some(());
        }
        "activate" | "deactivate" => {
            let i = person(s, rest)?;
            s.steps.push(if word.eq_ignore_ascii_case("activate") { Step::Activate(i) } else { Step::Deactivate(i) });
            return Some(());
        }
        "destroy" | "link" | "links" | "properties" | "details" => return Some(()),
        "note" => {
            let (at, text) = rest.split_once(':')?;
            let lower = at.to_lowercase();
            let (side, skip) = [("left of ", Side::Left), ("right of ", Side::Right), ("over ", Side::Over)]
                .into_iter()
                .find(|p| lower.starts_with(p.0))
                .map(|p| (p.1, p.0.len()))?;
            let mut people = at[skip..].split(',');
            let first = person(s, people.next()?)?;
            let last = people.next().map_or(Some(first), |p| person(s, p))?;
            s.steps.push(Step::Note { side, first: first.min(last), last: first.max(last), text: clean(text) });
            return Some(());
        }
        "box" | "rect" => {
            open.push(false);
            return Some(());
        }
        "loop" | "alt" | "opt" | "par" | "critical" | "break" | "par_over" => {
            open.push(true);
            s.steps.push(Step::Open { kind: word.replace("_over", ""), text: clean(rest) });
            return Some(());
        }
        "else" | "and" | "option" => {
            if *open.last()? {
                s.steps.push(Step::Else(clean(rest)));
            }
            return Some(());
        }
        "end" => {
            if open.pop()? {
                s.steps.push(Step::Close);
            }
            return Some(());
        }
        _ => {}
    }
    const ARROWS: [(&str, bool, [Option<&str>; 2]); 10] = [
        ("<<-->>", true, [Some("arrow"), Some("arrow")]),
        ("<<->>", false, [Some("arrow"), Some("arrow")]),
        ("-->>", true, [None, Some("arrow")]),
        ("->>", false, [None, Some("arrow")]),
        ("--x", true, [None, Some("bar")]),
        ("-x", false, [None, Some("bar")]),
        ("--)", true, [None, Some("arrow")]),
        ("-)", false, [None, Some("arrow")]),
        ("-->", true, [None, None]),
        ("->", false, [None, None]),
    ];
    let (head, text) = l.split_once(':').unwrap_or((l, ""));
    let (at, arrow) = head.char_indices().find_map(|(i, _)| Some((i, ARROWS.iter().find(|a| head[i..].starts_with(a.0))?)))?;
    let to = head[at + arrow.0.len()..].trim();
    let (to, change) = match to.chars().next()? {
        c @ ('+' | '-') => (&to[1..], c),
        _ => (to, ' '),
    };
    let (from, to) = (person(s, &head[..at])?, person(s, to)?);
    let mut text = clean(text);
    if let Some(n) = number {
        text = format!("{n}. {text}");
        *n += 1;
    }
    s.steps.push(Step::Message { from, to, text, dashed: arrow.1, heads: arrow.2 });
    match change {
        '+' => s.steps.push(Step::Activate(to)),
        '-' => s.steps.push(Step::Deactivate(from)),
        _ => {}
    }
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn graph(s: &str) -> Graph {
        match parse(s) {
            Ok(Diagram::Graph(g)) => g,
            Ok(_) => panic!("a sequence"),
            Err(e) => panic!("{e:?}"),
        }
    }

    fn edges(g: &Graph) -> Vec<String> {
        let id = |i: usize| g.items[i].id.as_str();
        g.edges.iter().map(|e| format!("{}>{}:{}", id(e.from), id(e.to), e.label)).collect()
    }

    fn item<'a>(g: &'a Graph, id: &str) -> &'a Item {
        g.items.iter().find(|i| i.id == id).unwrap_or_else(|| panic!("no {id}"))
    }

    #[test]
    fn flowcharts() {
        let g = graph(
            "Here you are:\n```mermaid\n---\ntitle: Orders\n---\nflowchart LR\n  %% a comment\n  classDef hot fill:#ffc9c9,stroke:#e03131,color:#000\n\
             A([Start]) --> B{\"Paid (now)?\"}\n  B -->|yes| C[(Orders<br/>database)]:::hot & D\n  B -- no --> E((x));  E -.-> A\n\
             subgraph back [Back end]\n    direction TB\n    C ==> F[[Job]]\n    F -. later .-> G(run f(x))\n  end\n  back --o H\n  D x--x H; H ~~~ A\n\
             style D fill:#b2f2bb,stroke-width:4px\n  linkStyle 0 stroke:red\n  A <--> H\n  A---D\n```\nEnjoy!",
        );
        assert_eq!((g.title.as_str(), g.direction), ("Orders", Direction::Right));
        assert_eq!(
            edges(&g),
            ["A>B:", "B>C:yes", "B>D:yes", "B>E:no", "E>A:", "C>F:", "F>G:later", "back>H:", "D>H:", "H>A:", "A>H:", "A>D:"]
        );
        let lines: Vec<Line> = g.edges.iter().map(|e| e.line).collect();
        assert_eq!((lines[4], lines[5], lines[6], lines[9]), (Line::Dashed, Line::Thick, Line::Dashed, Line::Hidden));
        assert_eq!(g.edges[7].heads, [None, Some("circle")]);
        assert_eq!(g.edges[8].heads, [Some("bar"), Some("bar")]);
        assert_eq!(g.edges[10].heads, [Some("arrow"), Some("arrow")]);
        assert_eq!(g.edges[11].heads, [None, None]);
        assert_eq!((item(&g, "A").shape, item(&g, "B").label.as_str()), (Shape::Stadium, "Paid (now)?"));
        let c = item(&g, "C");
        assert_eq!((c.shape, c.label.as_str(), c.style.fill.as_deref()), (Shape::Cylinder, "Orders\ndatabase", Some("#ffc9c9")));
        assert_eq!(item(&g, "G").label, "run f(x)");
        assert!(item(&g, "D").style.bold);
        let back = g.items.iter().position(|i| i.id == "back").unwrap();
        assert_eq!((g.items[back].label.as_str(), g.items[back].direction), ("Back end", Some(Direction::Down)));
        assert!(["C", "F", "G"].iter().all(|i| item(&g, i).parent == Some(back)) && item(&g, "D").parent.is_none());
    }

    #[test]
    fn states() {
        let g = graph(
            "stateDiagram-v2\n[*] --> Idle\nIdle --> Busy : a job comes\nstate Busy {\n [*] --> Work\n Work --> [*]\n}\nstate \"All done\" as done\n\
             state c <<choice>>\nBusy --> c\nc --> done: fine\ndone --> [*]\nnote right of Idle : waits\nnote left of done\n two\n lines\nend note\nIdle : Nothing to do",
        );
        assert_eq!(item(&g, "done").label, "All done");
        assert_eq!(item(&g, "Idle").label, "Nothing to do");
        assert_eq!(item(&g, "c").shape, Shape::Diamond);
        assert_eq!(g.items.iter().filter(|i| i.shape == Shape::Start).count(), 2);
        assert_eq!(g.items.iter().filter(|i| i.shape == Shape::End).count(), 2);
        let notes: Vec<&str> = g.items.iter().filter(|i| i.shape == Shape::Note).map(|i| i.label.as_str()).collect();
        assert_eq!(notes, ["waits", "two\nlines"]);
        assert!(item(&g, "Busy").is_group && edges(&g).contains(&"Idle>Busy:a job comes".into()));
    }

    #[test]
    fn classes() {
        let g = graph(
            "classDiagram\nclass Animal {\n  <<abstract>>\n  +String name\n  +List~int~ ages\n  +speak()* void\n}\nAnimal <|-- Dog\n\
             Dog : +fetch()\nOwner \"1\" o-- \"many\" Dog : has\nclass Shape~T~\nDog ..> Shape : uses\nA --> B\nnote for Dog \"good\"",
        );
        let a = item(&g, "Animal");
        assert_eq!(a.label, "«abstract»\nAnimal");
        assert_eq!(a.lists, [vec!["+String name".to_string(), "+List<int> ages".into()], vec!["+speak()* void".into()]]);
        assert_eq!(item(&g, "Dog").lists[1], ["+fetch()"]);
        assert_eq!(item(&g, "Shape").label, "Shape<T>");
        assert_eq!(g.edges[0].heads, [Some("triangle_outline"), None]);
        assert_eq!((g.edges[1].heads, &g.edges[1].ends[1]), ([Some("diamond_outline"), None], &"many".to_string()));
        assert_eq!((g.edges[2].line, g.edges[2].heads[1]), (Line::Dashed, Some("arrow")));
    }

    #[test]
    fn entities_and_mind_maps() {
        let g = graph("erDiagram\nCUSTOMER ||--o{ ORDER : places\nORDER {\n int id PK \"the number\"\n string note\n}\nORDER }|..|| LINE-ITEM : \"has a\"");
        assert_eq!(g.edges[0].heads, [Some("cardinality_exactly_one"), Some("cardinality_zero_or_many")]);
        assert_eq!(item(&g, "ORDER").lists[0], ["int\tid\tPK", "string\tnote\t"]);
        assert_eq!(edges(&g), ["CUSTOMER>ORDER:places", "ORDER>LINE-ITEM:has a"]);
        let g = graph("mindmap\n  root((Trip))\n    Travel\n      Train\n      Plane[By air]\n    Stay\n    ::icon(x)");
        assert_eq!(edges(&g), ["0>1:", "1>2:", "1>3:", "0>4:"]);
        assert_eq!((g.items[0].shape, g.items[3].label.as_str()), (Shape::Circle, "By air"));
        assert!(g.items[2].style.fill == g.items[1].style.fill && g.items[4].style.fill != g.items[1].style.fill);
    }

    #[test]
    fn sequences() {
        let s = "sequenceDiagram\nautonumber\nactor U as User\nparticipant S as Web server\nU->>+S: GET /page\nalt it's cached\nS-->>U: 304\nelse\n\
                 loop 3 times\nS->>S: try\nend\nS--x-U: error: no\nend\nNote over U,S: done\nNote right of S: idle";
        let Ok(Diagram::Sequence(s)) = parse(s) else { panic!() };
        assert_eq!(s.people.iter().map(|p| (p.label.as_str(), p.is_actor)).collect::<Vec<_>>(), [("User", true), ("Web server", false)]);
        let texts: Vec<&str> = s.steps.iter().filter_map(|s| if let Step::Message { text, .. } = s { Some(text.as_str()) } else { None }).collect();
        assert_eq!(texts, ["1. GET /page", "2. 304", "3. try", "4. error: no"]);
        assert!(matches!(s.steps[1], Step::Activate(1)) && s.steps.iter().any(|s| matches!(s, Step::Deactivate(1))));
        assert_eq!(s.steps.iter().filter(|s| matches!(s, Step::Open { .. })).count(), s.steps.iter().filter(|s| matches!(s, Step::Close)).count());
        assert!(matches!(s.steps.last(), Some(Step::Note { side: Side::Right, first: 1, last: 1, .. })));
    }

    #[test]
    fn faults_say_where() {
        let fault = |s: &str| parse(s).err();
        assert_eq!(fault("flowchart TD\n\nA --> B\nA --> [x"), Some(Fault::Line(4, "A --> [x".into())));
        assert_eq!(fault("gantt\n title x"), Some(Fault::UnknownKind("gantt".into())));
        assert_eq!(fault("I can't draw that"), Some(Fault::UnknownKind("I".into())));
        assert_eq!(fault("  \n"), Some(Fault::Empty));
        assert_eq!(fault("flowchart TD"), Some(Fault::Empty));
        assert_eq!(fault("sequenceDiagram\nA->>B: hi\nwhat"), Some(Fault::Line(3, "what".into())));
        // nothing in it makes it crash
        let all = "flowchart TD\nA[\"x\"] -->|y| B{z}\nsubgraph s\nC\nend\nsequenceDiagram classDiagram\nA \"1\" <|-- B : é&#x;<br\nstate x {\n}}))[[(";
        for head in ["flowchart TD", "sequenceDiagram", "classDiagram", "stateDiagram-v2", "erDiagram", "mindmap"] {
            for (i, _) in all.char_indices() {
                for l in all[i..].lines() {
                    let _ = parse(&format!("{head}\n{l}"));
                }
            }
        }
    }
}
