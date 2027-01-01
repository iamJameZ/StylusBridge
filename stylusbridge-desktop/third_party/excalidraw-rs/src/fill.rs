//! Finds the area a bucket of paint would fill: the smallest region around a point
//! that lines and shapes enclose together. After Excalidraw's
//! `packages/element/src/bucketFill.ts`.
//!
//! Outlines are cut where they cross, which gives a graph whose faces are the regions.

use crate::color;
use crate::freehand;
use crate::geom::*;
use crate::model::{Element, Kind};
use crate::rough::simplify;
use crate::shape;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::Arc;

/// Points closer than this are one.
const EPS: f64 = 0.5;
/// Ends of lines this near to another line count as touching it.
const GAP: f64 = 6.0;
const MIN_AREA: f64 = 4.0;
const MAX_SEGMENTS: usize = 2560;
const MAX_POINTS: usize = 1536;

#[derive(Debug, PartialEq, Eq)]
pub enum Problem {
    NotEnclosed,
    TooComplex,
}

pub struct Region {
    /// Closed, with holes joined to the outline by a seam.
    pub points: Vec<Pt>,
    /// Where in the order of elements the fill belongs.
    pub at: usize,
    /// The shape the region is in.
    pub owner: Option<String>,
    pub boundaries: Vec<String>,
}

// ------------------------------------------------------------------ elements

/// An element's outline, or the line it follows, in the scene.
fn path(e: &Element) -> Vec<Pt> {
    let c = shape::center(e);
    let local = match e.kind {
        Kind::Freedraw => {
            freehand::constant_centerline(&e.points, e.stroke_options.as_ref().map_or(0.5, |s| s.streamline))
        }
        Kind::Line | Kind::Arrow => shape::centerline(e),
        _ => {
            let mut p = shape::visible_outline(e);
            p.extend(p.first().copied());
            p
        }
    };
    local.into_iter().map(|p| rotate(add(p, [e.x, e.y]), c, e.angle)).collect()
}

fn is_closed(e: &Element) -> bool {
    match e.kind {
        Kind::Line => e.points.len() > 3 && e.points[0] == e.points[e.points.len() - 1],
        Kind::Freedraw => shape::is_loop(&e.points),
        _ => true,
    }
}

fn can_be_boundary(e: &Element) -> bool {
    let kind = matches!(
        e.kind,
        Kind::Rectangle | Kind::Diamond | Kind::Ellipse | Kind::Frame | Kind::Line | Kind::Freedraw
    );
    kind && e.opacity > 0.0 && !color::is_transparent(&e.stroke_color)
}

fn has_background(e: &Element) -> bool {
    let kind = !matches!(e.kind, Kind::Text | Kind::Arrow | Kind::Image | Kind::Frame);
    kind && !color::is_transparent(&e.background_color)
}

fn shows(e: &Element) -> bool {
    e.opacity > 0.0 && (e.kind == Kind::Image || has_background(e) || !color::is_transparent(&e.stroke_color))
}

/// Whether nothing shows through it.
fn covers(e: &Element) -> bool {
    has_background(e)
        && (e.fill_style == "solid" || e.kind == Kind::StickyNote)
        && e.opacity >= 100.0
        && color::parse(&e.background_color).is_some_and(|c| c.3 == 255)
        && (!matches!(e.kind, Kind::Line | Kind::Freedraw) || shape::is_loop(&e.points))
}

/// Whether an element is nothing but paint, like what the bucket leaves.
pub fn is_paint(e: &Element) -> bool {
    e.kind == Kind::Line
        && is_closed(e)
        && e.opacity > 0.0
        && has_background(e)
        && color::is_transparent(&e.stroke_color)
}

/// Whether some paint fills just this region.
pub fn is_same(e: &Element, region: &[Pt]) -> bool {
    let ring = path(e);
    let (a, b) = (signed_area(&ring).abs(), signed_area(region).abs());
    let (p, q) = (Bounds::from_points(ring), Bounds::from_points(region.iter().copied()));
    let near = |a: f64, b: f64| (a - b).abs() <= 2.0;
    (a - b).abs() <= 0.05 * a.max(b) && near(p.x1, q.x1) && near(p.y1, q.y1) && near(p.x2, q.x2) && near(p.y2, q.y2)
}

pub fn contains(e: &Element, p: Pt) -> bool {
    shape::scene_bounds(e).contains(p) && in_polygon(p, &path(e))
}

// --------------------------------------------------------------------- graph

struct Segment {
    a: Pt,
    b: Pt,
    element: usize,
}

/// How far along a segment the point next to `p` is, from 0 to 1.
fn param(a: Pt, b: Pt, p: Pt) -> f64 {
    let d = sub(b, a);
    let l = d[0] * d[0] + d[1] * d[1];
    if l == 0.0 { 0.0 } else { ((p[0] - a[0]) * d[0] + (p[1] - a[1]) * d[1]) / l }
}

#[derive(Default)]
struct Nodes {
    at: Vec<Pt>,
    cells: HashMap<(i64, i64), Vec<usize>>,
}

impl Nodes {
    fn cell(p: Pt) -> (i64, i64) {
        (p[0].floor() as i64, p[1].floor() as i64)
    }
    fn near(&self, p: Pt, r: f64) -> impl Iterator<Item = usize> {
        let ((x1, y1), (x2, y2)) = (Self::cell([p[0] - r, p[1] - r]), Self::cell([p[0] + r, p[1] + r]));
        (x1..=x2)
            .flat_map(move |x| (y1..=y2).map(move |y| (x, y)))
            .filter_map(|c| self.cells.get(&c))
            .flatten()
            .copied()
            .filter(move |n| dist(self.at[*n], p) <= r)
    }
    fn get(&mut self, p: Pt) -> usize {
        if let Some(n) = self.near(p, EPS).next() {
            return n;
        }
        self.at.push(p);
        self.cells.entry(Self::cell(p)).or_default().push(self.at.len() - 1);
        self.at.len() - 1
    }
}

type Edges = BTreeMap<(usize, usize), BTreeSet<usize>>;

fn edge(u: usize, v: usize) -> (usize, usize) {
    (u.min(v), u.max(v))
}

struct Face {
    ring: Vec<Pt>,
    elements: BTreeSet<usize>,
    /// Which connected part of the graph it's of.
    part: usize,
}

fn faces(segments: &[Segment]) -> Option<Vec<Face>> {
    let mut nodes = Nodes::default();
    struct Work {
        a: Pt,
        b: Pt,
        bounds: Bounds,
        element: usize,
        on: Vec<usize>,
    }
    let mut work: Vec<Work> = vec![];
    for s in segments {
        let (u, v) = (nodes.get(s.a), nodes.get(s.b));
        if u != v {
            let (a, b) = (nodes.at[u], nodes.at[v]);
            work.push(Work { a, b, bounds: Bounds::from_corners(a, b), element: s.element, on: vec![u, v] });
        }
    }
    work.sort_by(|a, b| a.bounds.x1.total_cmp(&b.bounds.x1));
    for i in 0..work.len() {
        for j in i + 1..work.len() {
            if work[j].bounds.x1 > work[i].bounds.x2 + EPS {
                break;
            }
            if !work[i].bounds.expand(EPS).intersects(&work[j].bounds) {
                continue;
            }
            if let Some(p) = segment_intersection(work[i].a, work[i].b, work[j].a, work[j].b) {
                let n = nodes.get(p);
                work[i].on.push(n);
                work[j].on.push(n);
            }
        }
    }
    if nodes.at.len() > MAX_SEGMENTS * 4 {
        return None;
    }
    // nodes on or next to a segment are a part of it
    let mut by_x: Vec<usize> = (0..nodes.at.len()).collect();
    by_x.sort_by(|a, b| nodes.at[*a][0].total_cmp(&nodes.at[*b][0]));
    let mut edges = Edges::new();
    for w in &mut work {
        let from = by_x.partition_point(|n| nodes.at[*n][0] < w.bounds.x1 - EPS);
        for n in by_x[from..].iter().copied() {
            let p = nodes.at[n];
            if p[0] > w.bounds.x2 + EPS {
                break;
            }
            if dist(p, closest_on_segment(p, w.a, w.b)) <= EPS && (0.0..=1.0).contains(&param(w.a, w.b, p)) {
                w.on.push(n);
            }
        }
        w.on.sort_by(|m, n| param(w.a, w.b, nodes.at[*m]).total_cmp(&param(w.a, w.b, nodes.at[*n])));
        w.on.dedup();
        for p in w.on.windows(2) {
            if p[0] != p[1] {
                edges.entry(edge(p[0], p[1])).or_default().insert(w.element);
            }
        }
    }

    bridge(&mut nodes, &mut edges);

    // neighbours of each node, by angle
    let mut around: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for (u, v) in edges.keys() {
        around.entry(*u).or_default().push(*v);
        around.entry(*v).or_default().push(*u);
    }
    for (n, list) in &mut around {
        let angle = |m: &usize| {
            let d = sub(nodes.at[*m], nodes.at[*n]);
            d[1].atan2(d[0])
        };
        list.sort_by(|a, b| angle(a).total_cmp(&angle(b)));
    }
    let mut part_of: HashMap<usize, usize> = HashMap::new();
    for (part, start) in around.keys().enumerate() {
        let mut queue = vec![*start];
        while let Some(n) = queue.pop() {
            if let std::collections::hash_map::Entry::Vacant(v) = part_of.entry(n) {
                v.insert(part);
                queue.extend(&around[&n]);
            }
        }
    }
    // turning as sharply as possible at each node goes around a face
    let mut seen = HashSet::new();
    let mut out = vec![];
    for (start, list) in &around {
        for first in list {
            let (mut u, mut v) = (*start, *first);
            let mut ring = vec![];
            let mut elements = BTreeSet::new();
            while seen.insert((u, v)) {
                ring.push(nodes.at[u]);
                elements.extend(&edges[&edge(u, v)]);
                let next = &around[&v];
                let back = next.iter().position(|n| *n == u).expect("edges go both ways");
                (u, v) = (v, next[(back + next.len() - 1) % next.len()]);
            }
            if ring.len() > 2 {
                out.push(Face { ring, elements, part: part_of[start] });
            }
        }
    }
    Some(out)
}

/// Connects ends of lines to what's right next to them, as drawings by hand have
/// little gaps.
fn bridge(nodes: &mut Nodes, edges: &mut Edges) {
    let neighbours = |edges: &Edges, n: usize| -> Vec<usize> {
        edges.keys().filter(|(u, v)| *u == n || *v == n).map(|(u, v)| if *u == n { *v } else { *u }).collect()
    };
    let mut degree: BTreeMap<usize, usize> = BTreeMap::new();
    for (u, v) in edges.keys() {
        *degree.entry(*u).or_default() += 1;
        *degree.entry(*v).or_default() += 1;
    }
    for loose in degree.into_iter().filter(|d| d.1 == 1).map(|d| d.0) {
        let next = neighbours(edges, loose);
        if next.len() != 1 {
            continue; // something was connected to it meanwhile
        }
        let p = nodes.at[loose];
        let node = nodes
            .near(p, GAP)
            .filter(|n| *n != loose && !next.contains(n))
            .min_by(|a, b| dist(nodes.at[*a], p).total_cmp(&dist(nodes.at[*b], p)));
        let to_node = node.map_or(f64::INFINITY, |n| dist(nodes.at[n], p));
        let line = edges
            .keys()
            .filter(|(u, v)| *u != loose && *v != loose)
            .filter_map(|(u, v)| {
                let (a, b) = (nodes.at[*u], nodes.at[*v]);
                let t = param(a, b, p);
                (t > 0.0 && t < 1.0).then(|| ((*u, *v), lerp(a, b, t)))
            })
            .min_by(|a, b| dist(a.1, p).total_cmp(&dist(b.1, p)));
        let own = edges[&edge(loose, next[0])].clone();
        match (line, node) {
            (Some(((u, v), q)), _) if dist(q, p) <= GAP && dist(q, p) < to_node => {
                let n = nodes.get(q);
                if n != u && n != v {
                    let of = edges.remove(&(u, v)).expect("was found in there");
                    for e in [edge(u, n), edge(n, v)] {
                        edges.entry(e).or_default().extend(&of);
                    }
                }
                if n != loose {
                    edges.entry(edge(loose, n)).or_default().extend(own);
                }
            }
            (_, Some(n)) => edges.entry(edge(loose, n)).or_default().extend(own),
            _ => {}
        }
    }
}

/// The smallest face around a point, and what lies in it without touching it.
/// Faces are gone around the opposite way from the outside.
fn select(faces: Vec<Face>, p: Pt) -> Option<(Face, Vec<Face>)> {
    let area = |f: &Face| signed_area(&f.ring);
    let best = (0..faces.len())
        .filter(|i| area(&faces[*i]) >= MIN_AREA && winding(p, &faces[*i].ring) != 0)
        .min_by(|a, b| area(&faces[*a]).total_cmp(&area(&faces[*b])))?;
    let mut faces = faces;
    let face = faces.swap_remove(best);
    let inside: Vec<Face> = faces
        .into_iter()
        .filter(|f| f.part != face.part && area(f) <= -MIN_AREA && winding(f.ring[0], &face.ring) != 0)
        .collect();
    // only the outermost ones
    let outermost: Vec<bool> = (0..inside.len())
        .map(|i| !(0..inside.len()).any(|j| i != j && winding(inside[i].ring[0], &inside[j].ring) != 0))
        .collect();
    let holes = inside.into_iter().zip(outermost).filter(|(_, o)| *o).map(|(f, _)| f).collect();
    Some((face, holes))
}

// ------------------------------------------------------------------- outline

fn simplify_ring(ring: &[Pt], budget: usize) -> Option<Vec<Pt>> {
    let mut pts: Vec<Pt> = vec![];
    for p in ring {
        if pts.last().is_none_or(|l| dist(*l, *p) >= EPS) {
            pts.push(*p);
        }
    }
    while pts.len() > 1 && dist(pts[0], pts[pts.len() - 1]) < EPS {
        pts.pop();
    }
    if pts.len() < 3 {
        return None;
    }
    let mut tolerance = 0.75;
    let mut out = simplify(&pts, tolerance);
    while out.len() > budget && tolerance < 1e6 {
        tolerance *= 2.0;
        out = simplify(&pts, tolerance);
    }
    (3..=budget).contains(&out.len()).then_some(out)
}

/// Joins a hole to the outline around it.
fn splice(ring: Vec<Pt>, mut hole: Vec<Pt>) -> Vec<Pt> {
    if (signed_area(&hole) > 0.0) == (signed_area(&ring) > 0.0) {
        hole.reverse();
    }
    let mut best = (f64::INFINITY, 0, 0);
    for (i, p) in ring.iter().enumerate() {
        for (j, q) in hole.iter().enumerate() {
            if dist(*p, *q) < best.0 {
                best = (dist(*p, *q), i, j);
            }
        }
    }
    let (_, i, j) = best;
    let mut out = ring[..=i].to_vec();
    out.extend((0..=hole.len()).map(|k| hole[(j + k) % hole.len()]));
    out.extend(&ring[i..]);
    out
}

// -------------------------------------------------------------------- region

struct Scene<'a> {
    elements: &'a [Arc<Element>],
    paths: Vec<Vec<Pt>>,
    bounds: Vec<Bounds>,
}

impl Scene<'_> {
    fn within(&self, i: usize, p: Pt) -> bool {
        self.bounds[i].contains(p) && in_polygon(p, &self.paths[i])
    }

    /// The lines that show within `area`.
    fn segments(&self, area: Bounds, owner: Option<usize>) -> Option<Vec<Segment>> {
        let mut out = vec![];
        for (i, e) in self.elements.iter().enumerate() {
            if Some(i) != owner && !(can_be_boundary(e) && self.bounds[i].intersects(&area)) {
                continue;
            }
            let above: Vec<usize> = (i + 1..self.elements.len())
                .filter(|j| covers(&self.elements[*j]) && self.bounds[*j].intersects(&area))
                .collect();
            let margin = (e.stroke_width / 2.0).max(2.0);
            let mut line = self.paths[i].clone();
            if matches!(e.kind, Kind::Line | Kind::Freedraw) && shape::is_loop(&e.points) {
                line.extend(line.first().copied());
            }
            for w in line.windows(2) {
                for (a, b) in self.visible(w[0], w[1], &above, margin) {
                    out.push(Segment { a, b, element: i });
                }
                if out.len() > MAX_SEGMENTS {
                    return None;
                }
            }
        }
        Some(out)
    }

    /// The parts of a segment that aren't hidden by the given elements.
    fn visible(&self, a: Pt, b: Pt, above: &[usize], margin: f64) -> Vec<(Pt, Pt)> {
        let mut parts = vec![(0.0, 1.0)];
        for i in above {
            let poly = &self.paths[*i];
            let mut cuts: Vec<f64> = poly
                .windows(2)
                .filter_map(|w| segment_intersection(a, b, w[0], w[1]))
                .map(|p| param(a, b, p))
                .chain([0.0, 1.0])
                .collect();
            cuts.sort_by(f64::total_cmp);
            for c in cuts.windows(2) {
                let mid = lerp(a, b, (c[0] + c[1]) / 2.0);
                if c[1] - c[0] < 1e-9 || !self.within(*i, mid) || dist_to_polyline(mid, poly, false) <= margin {
                    continue;
                }
                parts = parts
                    .into_iter()
                    .flat_map(|(s, t): (f64, f64)| [(s, t.min(c[0])), (s.max(c[1]), t)])
                    .filter(|(s, t)| s < t)
                    .collect();
            }
        }
        let at = |t: f64| lerp(a, b, t);
        let whole = parts == [(0.0, 1.0)] && a != b;
        parts.retain(|(s, t)| whole || dist(at(*s), at(*t)) >= EPS);
        parts.into_iter().map(|(s, t)| (at(s), at(t))).collect()
    }

    /// Whether a fill would be hidden by this opaque element, or hide it.
    fn overlaps(&self, i: usize, p: Pt, region: &[Pt]) -> bool {
        let sample = |pts: &[Pt], test: &dyn Fn(Pt) -> bool| {
            pts.iter().step_by((pts.len() / 16).max(1)).any(|p| test(*p))
        };
        self.within(i, p)
            || sample(&self.paths[i], &|q| in_polygon(q, region))
            || sample(region, &|q| self.within(i, q))
    }

    fn is_in(&self, i: usize, region: &[Pt]) -> bool {
        let e = &self.elements[i];
        let line = if e.has_points() { &self.paths[i][..] } else { &[] };
        in_polygon(self.bounds[i].center(), region)
            || line.iter().step_by((line.len() / 8).max(1)).any(|q| in_polygon(*q, region))
    }
}

/// The region around `p`.
pub fn region(elements: &[Arc<Element>], p: Pt) -> Result<Region, Problem> {
    let paths: Vec<_> = elements.iter().map(|e| path(e)).collect();
    let bounds = paths.iter().map(|p| Bounds::from_points(p.iter().copied())).collect();
    let scene = Scene { elements, paths, bounds };
    let owner = (0..elements.len()).rev().find(|i| {
        let e = &elements[*i];
        let kind = can_be_boundary(e) || (shows(e) && matches!(e.kind, Kind::Rectangle | Kind::Diamond | Kind::Ellipse | Kind::Line | Kind::Freedraw));
        kind && is_closed(e) && !is_paint(e) && scene.within(*i, p)
    });

    let mut found = None;
    if let Some(i) = owner {
        let area = scene.bounds[i].expand(GAP + 2.0 + elements[i].stroke_width.max(1.0));
        let segments = scene.segments(area, owner).ok_or(Problem::TooComplex)?;
        found = select(faces(&segments).ok_or(Problem::TooComplex)?, p);
    } else {
        let all: Vec<usize> = (0..elements.len()).filter(|i| can_be_boundary(&elements[*i])).collect();
        let mut r = 512.0;
        for attempt in 0..4 {
            let area = Bounds { x1: p[0] - r, y1: p[1] - r, x2: p[0] + r, y2: p[1] + r };
            r *= 2.0;
            let near = all.iter().filter(|i| scene.bounds[**i].intersects(&area)).count();
            let last = attempt == 3 || near == all.len();
            if near > 0 {
                let segments = scene.segments(area, None).ok_or(Problem::TooComplex)?;
                found = select(faces(&segments).ok_or(Problem::TooComplex)?, p)
                    // or something further away may matter
                    .filter(|(f, _)| last || f.ring.iter().all(|q| area.expand(-GAP).contains(*q)));
            }
            if last || found.is_some() {
                break;
            }
        }
    }
    let (face, mut holes) = found.ok_or(Problem::NotEnclosed)?;
    let mut points = simplify_ring(&face.ring, MAX_POINTS).ok_or(Problem::NotEnclosed)?;
    let mut touched = face.elements.clone();
    holes.sort_by(|a, b| signed_area(&a.ring).total_cmp(&signed_area(&b.ring)));
    for h in &holes {
        touched.extend(&h.elements);
        let Some(budget) = MAX_POINTS.checked_sub(points.len() + 2).filter(|b| *b > 2) else { continue };
        if let Some(hole) = simplify_ring(&h.ring, budget) {
            points = splice(points, hole);
        }
    }
    points.push(points[0]);
    if signed_area(&points).abs() < MIN_AREA {
        return Err(Problem::NotEnclosed);
    }

    // above what would hide it, or below everything that's drawn in or around it
    let around = Bounds::from_points(points.iter().copied());
    let near = |i: &usize| scene.bounds[*i].intersects(&around);
    let cover = (0..elements.len()).rev().filter(near).find(|i| covers(&elements[*i]) && scene.overlaps(*i, p, &points));
    let lowest = (0..elements.len())
        .find(|i| owner == Some(*i) || touched.contains(i) || (near(i) && shows(&elements[*i]) && scene.is_in(*i, &points)));
    Ok(Region {
        at: cover.map_or(lowest.unwrap_or(elements.len()), |i| i + 1),
        owner: owner.map(|i| elements[i].id.clone()),
        boundaries: face.elements.iter().map(|i| elements[*i].id.clone()).collect(),
        points,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shape(kind: Kind, b: [f64; 4]) -> Arc<Element> {
        let mut e = Element::new(kind);
        (e.x, e.y, e.width, e.height) = (b[0], b[1], b[2], b[3]);
        e.stroke_width = 2.0;
        Arc::new(e)
    }

    fn line(pts: &[Pt]) -> Arc<Element> {
        let mut e = Element::new(Kind::Line);
        crate::editor::set_global_points(&mut e, pts);
        Arc::new(e)
    }

    fn area(els: &[Arc<Element>], p: Pt) -> Option<f64> {
        region(els, p).ok().map(|r| signed_area(&r.points).abs())
    }

    fn about(a: Option<f64>, b: f64) -> bool {
        a.is_some_and(|a| (a - b).abs() < b * 0.03)
    }

    #[test]
    fn overlapping_shapes_cut_each_other() {
        let els = [shape(Kind::Rectangle, [0.0, 0.0, 100.0, 100.0]), shape(Kind::Rectangle, [60.0, 40.0, 100.0, 100.0])];
        assert!(about(area(&els, [80.0, 70.0]), 40.0 * 60.0));
        assert!(about(area(&els, [10.0, 10.0]), 10000.0 - 2400.0));
        assert!(about(area(&els, [150.0, 130.0]), 10000.0 - 2400.0));
        assert!(area(&els, [300.0, 300.0]).is_none());
        let r = region(&els, [80.0, 70.0]).unwrap();
        assert_eq!((r.at, r.boundaries.len()), (0, 2));
    }

    #[test]
    fn what_floats_inside_is_left_out() {
        let els = [
            shape(Kind::Rectangle, [0.0, 0.0, 200.0, 200.0]),
            shape(Kind::Ellipse, [50.0, 50.0, 40.0, 40.0]),
            shape(Kind::Rectangle, [120.0, 120.0, 50.0, 50.0]),
        ];
        let hole = std::f64::consts::PI * 400.0 + 2500.0;
        assert!(about(area(&els, [10.0, 100.0]), 40000.0 - hole), "{:?}", area(&els, [10.0, 100.0]));
        assert!(about(area(&els, [70.0, 70.0]), std::f64::consts::PI * 400.0));
    }

    #[test]
    fn lines_enclose_a_region_together_across_small_gaps() {
        let mut els = vec![
            line(&[[0.0, 0.0], [100.0, 0.0]]),
            line(&[[100.0, 4.0], [100.0, 100.0]]),
            line(&[[104.0, 100.0], [-20.0, 100.0]]),
            line(&[[0.0, 97.0], [0.0, 3.0]]),
        ];
        assert!(about(area(&els, [50.0, 50.0]), 10000.0), "{:?}", area(&els, [50.0, 50.0]));
        els[1] = line(&[[100.0, 30.0], [100.0, 100.0]]);
        assert!(area(&els, [50.0, 50.0]).is_none());
    }

    #[test]
    fn regions_of_a_tangle_have_their_point_inside() {
        let mut n = 7u64;
        let mut next = |max: f64| {
            n = n.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (n >> 40) as f64 / (1u64 << 24) as f64 * max
        };
        for _ in 0..60 {
            let mut els = vec![];
            for i in 0..25 {
                let (a, b) = ([next(400.0).round(), next(400.0).round()], [next(400.0), next(400.0)]);
                els.push(match i % 5 {
                    0 => shape(Kind::Ellipse, [a[0], a[1], b[0] / 2.0 + 1.0, b[1] / 2.0 + 1.0]),
                    1 => shape(Kind::Rectangle, [a[0], a[1], b[0] / 2.0 + 1.0, b[1] / 2.0 + 1.0]),
                    _ => line(&[a, b]),
                });
            }
            for _ in 0..5 {
                let p = [next(400.0), next(400.0)];
                if let Ok(r) = region(&els, p) {
                    // simplifying moves outlines a little
                    let d = dist_to_polyline(p, &r.points, false);
                    assert!(winding(p, &r.points) != 0 || d < 1.5, "{p:?} {d}");
                }
            }
        }
    }

    #[test]
    fn hidden_lines_do_not_count() {
        let mut top = (*shape(Kind::Rectangle, [50.0, -20.0, 100.0, 140.0])).clone();
        top.background_color = "#ffc9c9".into();
        let els = [shape(Kind::Rectangle, [0.0, 0.0, 100.0, 100.0]), Arc::new(top)];
        let r = region(&els, [75.0, 50.0]).unwrap();
        assert!((signed_area(&r.points).abs() - 14000.0).abs() < 200.0, "{}", signed_area(&r.points));
        assert_eq!(r.at, 2, "above the background that would hide it");
    }
}
