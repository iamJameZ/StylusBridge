//! The hand-drawn look: a port of Excalidraw's `packages/sloppy`, itself a port of
//! rough.js 4.6.4 (MIT, (c) 2019 Preet Shihn; see licenses/roughjs-LICENSE.txt).
//!
//! Random numbers are drawn in the same order as the original, so an element's
//! `seed` yields the same strokes as in the web app. `tests/reference.rs` checks
//! this against output of the original code.

use crate::geom::{Pt, dist, lerp};
use std::cell::Cell;
use std::f64::consts::PI;
use std::rc::Rc;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Op {
    Move(Pt),
    Line(Pt),
    Curve(Pt, Pt, Pt),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SetKind {
    Path,
    FillPath,
    FillSketch,
}

#[derive(Clone, Debug)]
pub struct OpSet {
    pub kind: SetKind,
    pub ops: Vec<Op>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fill {
    Solid,
    Hachure,
    CrossHatch,
    Zigzag,
}

impl Fill {
    pub fn parse(s: &str) -> Fill {
        match s {
            "solid" => Fill::Solid,
            "cross-hatch" => Fill::CrossHatch,
            "zigzag" => Fill::Zigzag,
            _ => Fill::Hachure,
        }
    }
}

/// Lehmer generator, as `Random` in `packages/math`.
#[derive(Clone, Debug)]
struct Rng(Rc<Cell<i32>>);

impl Rng {
    fn new(seed: i32) -> Self {
        // the original falls back to Math.random() for seed 0; stay deterministic
        Rng(Rc::new(Cell::new(if seed == 0 { 1 } else { seed })))
    }
    fn next(&self) -> f64 {
        let s = self.0.get().wrapping_mul(48271);
        self.0.set(if s == 0 { 1 } else { s });
        (s & 0x7fff_ffff) as f64 / 2f64.powi(31)
    }
}

/// Cloning shares the random stream, like copying the options object does in JS.
#[derive(Clone, Debug)]
pub struct Options {
    pub roughness: f64,
    pub stroke_width: f64,
    pub fill_weight: f64,
    pub hachure_gap: f64,
    pub hachure_angle: f64,
    pub curve_fitting: f64,
    pub fill: Option<Fill>,
    pub stroke: bool,
    pub single_stroke: bool,
    pub preserve_vertices: bool,
    seed: i32,
    rng: Rng,
}

const MAX_OFFSET: f64 = 2.0;
const STEP_COUNT: f64 = 9.0;
const FILL_ROUGHNESS_GAIN: f64 = 0.8;

impl Options {
    pub fn new(seed: i32) -> Self {
        Options {
            roughness: 1.0,
            stroke_width: 1.0,
            fill_weight: 0.5,
            hachure_gap: 4.0,
            hachure_angle: -41.0,
            curve_fitting: 0.95,
            fill: None,
            stroke: true,
            single_stroke: false,
            preserve_vertices: false,
            seed,
            rng: Rng::new(seed),
        }
    }
    /// The same options with the random stream back at its start.
    pub fn fresh(&self) -> Self {
        Options { rng: Rng::new(self.seed), ..self.clone() }
    }
    fn reseeded(&self, seed: i32) -> Self {
        Options { seed, rng: Rng::new(seed), ..self.clone() }
    }
    fn offset(&self, min: f64, max: f64) -> f64 {
        self.roughness * (self.rng.next() * (max - min) + min)
    }
    fn jitter(&self, x: f64) -> f64 {
        self.jitter_gain(x, 1.0)
    }
    fn jitter_gain(&self, x: f64, gain: f64) -> f64 {
        self.roughness * gain * (self.rng.next() * (x + x) - x)
    }
    fn jitter_pt(&self, p: Pt, x: f64) -> Pt {
        let dx = self.jitter(x);
        let dy = self.jitter(x);
        [p[0] + dx, p[1] + dy]
    }
}

#[derive(Clone, Debug)]
pub struct Drawable {
    pub sets: Vec<OpSet>,
    pub even_odd: bool,
}

fn set(kind: SetKind, ops: Vec<Op>) -> OpSet {
    OpSet { kind, ops }
}

// ---------------------------------------------------------------- generator

pub fn line(a: Pt, b: Pt, o: &Options) -> Drawable {
    let o = o.fresh();
    Drawable { sets: vec![set(SetKind::Path, double_line(a, b, &o, false))], even_odd: false }
}

pub fn rectangle(w: f64, h: f64, o: &Options) -> Drawable {
    let pts = [[0.0, 0.0], [w, 0.0], [w, h], [0.0, h]];
    Drawable { even_odd: false, ..polygon(&pts, o) }
}

pub fn polygon(pts: &[Pt], o: &Options) -> Drawable {
    let o = o.fresh();
    let outline = linear_ops(pts, true, &o);
    let mut sets = vec![];
    match o.fill {
        Some(Fill::Solid) => sets.push(solid_fill(&[pts.to_vec()], &o)),
        Some(f) => sets.push(pattern_fill(&[pts.to_vec()], f, &o)),
        None => {}
    }
    if o.stroke {
        sets.push(set(SetKind::Path, outline));
    }
    Drawable { sets, even_odd: true }
}

pub fn linear_path(pts: &[Pt], o: &Options) -> Drawable {
    let o = o.fresh();
    Drawable { sets: vec![set(SetKind::Path, linear_ops(pts, false, &o))], even_odd: false }
}

pub fn ellipse(cx: f64, cy: f64, w: f64, h: f64, o: &Options) -> Drawable {
    let o = o.fresh();
    let params = ellipse_params(w, h, &o);
    let (ops, estimated) = ellipse_ops(cx, cy, &params, &o);
    let mut sets = vec![];
    match o.fill {
        Some(Fill::Solid) => sets.push(set(SetKind::FillPath, ellipse_ops(cx, cy, &params, &o).0)),
        Some(f) => sets.push(pattern_fill(&[estimated], f, &o)),
        None => {}
    }
    if o.stroke {
        sets.push(set(SetKind::Path, ops));
    }
    Drawable { sets, even_odd: false }
}

pub fn curve(pts: &[Pt], o: &Options) -> Drawable {
    let o = o.fresh();
    let outline = curve_ops(pts, &o);
    let mut sets = vec![];
    if pts.len() >= 3 {
        match o.fill {
            Some(Fill::Solid) => {
                let ops = curve_ops(pts, &fill_shape_options(&o));
                sets.push(set(SetKind::FillPath, merged(ops)));
            }
            Some(f) => {
                let poly = points_on_beziers(&curve_to_bezier(pts), 10.0, (1.0 + o.roughness) / 2.0);
                sets.push(pattern_fill(&[poly], f, &o));
            }
            None => {}
        }
    }
    if o.stroke {
        sets.push(set(SetKind::Path, outline));
    }
    Drawable { sets, even_odd: true }
}

#[derive(Clone, Copy, Debug)]
pub enum Seg {
    M(Pt),
    L(Pt),
    Q(Pt, Pt),
    C(Pt, Pt, Pt),
}

/// Strokes and fills a path given as absolute segments with a single subpath.
pub fn path(segs: &[Seg], o: &Options) -> Drawable {
    let o = o.fresh();
    let segs = to_cubics(segs);
    let poly = points_on_path(&segs, 1.0, (1.0 + o.roughness) / 2.0);
    let outline = path_ops(&segs, &o);
    let mut sets = vec![];
    match o.fill {
        Some(Fill::Solid) => {
            let ops = path_ops(&segs, &fill_shape_options(&o));
            sets.push(set(SetKind::FillPath, merged(ops)));
        }
        Some(f) => sets.push(pattern_fill(&[poly], f, &o)),
        None => {}
    }
    if o.stroke {
        sets.push(set(SetKind::Path, outline));
    }
    Drawable { sets, even_odd: true }
}

/// A wedge of an ellipse from angle `start` over `sweep`, closed through the centre.
pub fn ellipse_arc(c: Pt, w: f64, h: f64, start: f64, sweep: f64, o: &Options) -> Drawable {
    let (start, sweep) = if sweep < 0.0 { (start + sweep, -sweep) } else { (start, sweep) };
    let sweep = sweep.min(PI * 2.0);
    let stroke = with_stream(o, 0);
    let params = ellipse_params(w, h, &stroke);
    let (mut ops, mut points) = arc_ops(c, &params, start, sweep, 1.0, &stroke);
    if !o.single_stroke && o.roughness != 0.0 {
        ops.extend(arc_ops(c, &params, start, sweep, 1.5, &with_stream(o, 1)).0);
    }
    let mut edges = with_stream(o, 2);
    edges.single_stroke = o.single_stroke || o.roughness == 0.0;
    let at = |a: f64| [c[0] + params.0 * a.cos(), c[1] + params.1 * a.sin()];
    ops.extend(double_line(c, at(start), &edges, false));
    ops.extend(double_line(at(start + sweep), c, &edges, false));

    let mut sets = vec![];
    if let Some(f) = o.fill {
        let fill = with_stream(o, 3);
        if f == Fill::Solid {
            let mut ops = arc_ops(c, &params, start, sweep, 1.0, &fill).0;
            ops.push(Op::Line(c));
            sets.push(set(SetKind::FillPath, ops));
        } else {
            points.push(c);
            sets.push(pattern_fill(&[points], f, &fill));
        }
    }
    if o.stroke {
        sets.push(set(SetKind::Path, ops));
    }
    Drawable { sets, even_odd: false }
}

fn fill_shape_options(o: &Options) -> Options {
    let mut f = o.clone();
    f.single_stroke = true;
    if f.roughness != 0.0 {
        f.roughness += FILL_ROUGHNESS_GAIN;
    }
    f
}

/// Drops all but the first move, so the strokes join up as one outline.
fn merged(ops: Vec<Op>) -> Vec<Op> {
    ops.into_iter()
        .enumerate()
        .filter(|(i, op)| *i == 0 || !matches!(op, Op::Move(_)))
        .map(|(_, op)| op)
        .collect()
}

fn with_stream(o: &Options, stream: i32) -> Options {
    let mut seed = o.seed;
    if seed != 0 {
        seed = (seed ^ (stream + 1).wrapping_mul(0x9e37_79b1_u32 as i32))
            .wrapping_mul(0x85eb_ca6b_u32 as i32);
        seed = (((seed ^ ((seed as u32) >> 15) as i32) as u32 >> 1) | 1) as i32;
    }
    o.reseeded(seed)
}

// ----------------------------------------------------------------- renderer

fn linear_ops(pts: &[Pt], close: bool, o: &Options) -> Vec<Op> {
    match pts.len() {
        0 | 1 => vec![],
        2 => double_line(pts[0], pts[1], o, false),
        n => {
            let mut ops = vec![];
            for w in pts.windows(2) {
                ops.extend(double_line(w[0], w[1], o, false));
            }
            if close {
                ops.extend(double_line(pts[n - 1], pts[0], o, false));
            }
            ops
        }
    }
}

fn double_line(a: Pt, b: Pt, o: &Options, filling: bool) -> Vec<Op> {
    let mut ops = single_line(a, b, o, false).to_vec();
    if filling || !o.single_stroke {
        ops.extend(single_line(a, b, o, true));
    }
    ops
}

fn single_line(a: Pt, b: Pt, o: &Options, overlay: bool) -> [Op; 2] {
    let ([x1, y1], [x2, y2]) = (a, b);
    let length_sq = (x1 - x2).powi(2) + (y1 - y2).powi(2);
    let length = length_sq.sqrt();
    let gain = if length < 200.0 {
        1.0
    } else if length > 500.0 {
        0.4
    } else {
        -0.0016668 * length + 1.233334
    };
    let mut offset = MAX_OFFSET;
    if offset * offset * 100.0 > length_sq {
        offset = length / 10.0;
    }
    let diverge = 0.2 + o.rng.next() * 0.2;
    let mid_x = o.jitter_gain(MAX_OFFSET * (y2 - y1) / 200.0, gain);
    let mid_y = o.jitter_gain(MAX_OFFSET * (x1 - x2) / 200.0, gain);
    let r = if overlay { offset / 2.0 } else { offset };
    let j = || o.jitter_gain(r, gain);
    let end = |p: Pt| {
        if o.preserve_vertices {
            p
        } else {
            let dx = j();
            let dy = j();
            [p[0] + dx, p[1] + dy]
        }
    };
    let start = end(a);
    let c1 = [mid_x + x1 + (x2 - x1) * diverge + j(), mid_y + y1 + (y2 - y1) * diverge + j()];
    let c2 = [
        mid_x + x1 + 2.0 * (x2 - x1) * diverge + j(),
        mid_y + y1 + 2.0 * (y2 - y1) * diverge + j(),
    ];
    [Op::Move(start), Op::Curve(c1, c2, end(b))]
}

fn curve_ops(pts: &[Pt], o: &Options) -> Vec<Op> {
    if pts.is_empty() {
        return vec![];
    }
    let mut ops = curve_with_offset(pts, 1.0 + o.roughness * 0.2, o);
    if !o.single_stroke {
        let o2 = o.reseeded(if o.seed != 0 { o.seed.wrapping_add(1) } else { 0 });
        ops.extend(curve_with_offset(pts, 1.5 * (1.0 + o.roughness * 0.22), &o2));
    }
    ops
}

fn curve_with_offset(pts: &[Pt], offset: f64, o: &Options) -> Vec<Op> {
    let mut ps = vec![o.jitter_pt(pts[0], offset), o.jitter_pt(pts[0], offset)];
    for (i, p) in pts.iter().enumerate().skip(1) {
        ps.push(o.jitter_pt(*p, offset));
        if i == pts.len() - 1 {
            ps.push(o.jitter_pt(*p, offset));
        }
    }
    spline(&ps, o)
}

/// A Catmull-Rom spline through all but the first and last points.
fn spline(p: &[Pt], o: &Options) -> Vec<Op> {
    match p.len() {
        0 | 1 => vec![],
        2 => double_line(p[0], p[1], o, false),
        3 => vec![Op::Move(p[1]), Op::Curve(p[1], p[2], p[2])],
        n => {
            let mut ops = vec![Op::Move(p[1])];
            for i in 1..n - 2 {
                let (c1, c2) = spline_handles(p[i - 1], p[i], p[i + 1], p[i + 2]);
                ops.push(Op::Curve(c1, c2, p[i + 1]));
            }
            ops
        }
    }
}

fn spline_handles(p0: Pt, p1: Pt, p2: Pt, p3: Pt) -> (Pt, Pt) {
    (
        [p1[0] + (p2[0] - p0[0]) / 6.0, p1[1] + (p2[1] - p0[1]) / 6.0],
        [p2[0] + (p1[0] - p3[0]) / 6.0, p2[1] + (p1[1] - p3[1]) / 6.0],
    )
}

/// (rx, ry, increment)
type EllipseParams = (f64, f64, f64);

fn ellipse_params(w: f64, h: f64, o: &Options) -> EllipseParams {
    let psq = (PI * 2.0 * (((w / 2.0).powi(2) + (h / 2.0).powi(2)) / 2.0).sqrt()).sqrt();
    let steps = STEP_COUNT.max(STEP_COUNT / 200f64.sqrt() * psq).ceil();
    let (mut rx, mut ry) = ((w / 2.0).abs(), (h / 2.0).abs());
    let fit = 1.0 - o.curve_fitting;
    rx += o.jitter(rx * fit);
    ry += o.jitter(ry * fit);
    (rx, ry, PI * 2.0 / steps)
}

fn ellipse_ops(cx: f64, cy: f64, params: &EllipseParams, o: &Options) -> (Vec<Op>, Vec<Pt>) {
    let inner = o.offset(0.4, 1.0);
    let overlap = params.2 * o.offset(0.1, inner);
    let (all, core) = ellipse_points(cx, cy, params, 1.0, overlap, o);
    let mut ops = spline(&all, o);
    if !o.single_stroke && o.roughness != 0.0 {
        ops.extend(spline(&ellipse_points(cx, cy, params, 1.5, 0.0, o).0, o));
    }
    (ops, core)
}

fn ellipse_points(
    cx: f64,
    cy: f64,
    &(rx, ry, inc): &EllipseParams,
    offset: f64,
    overlap: f64,
    o: &Options,
) -> (Vec<Pt>, Vec<Pt>) {
    let (mut core, mut all) = (vec![], vec![]);
    let at = |a: f64, k: f64| [cx + k * rx * a.cos(), cy + k * ry * a.sin()];
    if o.roughness == 0.0 {
        let inc = inc / 4.0;
        all.push(at(-inc, 1.0));
        let mut a = 0.0;
        while a <= PI * 2.0 {
            core.push(at(a, 1.0));
            all.push(at(a, 1.0));
            a += inc;
        }
        all.push(at(0.0, 1.0));
        all.push(at(inc, 1.0));
    } else {
        let start = o.jitter(0.5) - PI / 2.0;
        all.push(o.jitter_pt(at(start - inc, 0.9), offset));
        let end = PI * 2.0 + start - 0.01;
        let mut a = start;
        while a < end {
            let p = o.jitter_pt(at(a, 1.0), offset);
            core.push(p);
            all.push(p);
            a += inc;
        }
        all.push(o.jitter_pt(at(start + PI * 2.0 + overlap * 0.5, 1.0), offset));
        all.push(o.jitter_pt(at(start + overlap, 0.98), offset));
        all.push(o.jitter_pt(at(start + overlap * 0.5, 0.9), offset));
    }
    (all, core)
}

fn arc_ops(
    c: Pt,
    &(rx, ry, inc): &EllipseParams,
    start: f64,
    sweep: f64,
    offset: f64,
    o: &Options,
) -> (Vec<Op>, Vec<Pt>) {
    let step = if o.roughness == 0.0 { inc / 4.0 } else { inc };
    let mut steps = (sweep / step).floor();
    let mut rest = sweep / step - steps;
    if rest < 1e-9 && steps > 0.0 {
        steps -= 1.0;
        rest = 1.0;
    }
    let steps = steps as i64;
    let point = |i: i64, d: Pt| {
        let a = start + i as f64 * step;
        [d[0] + c[0] + rx * a.cos(), d[1] + c[1] + ry * a.sin()]
    };
    let roughen = || o.jitter_pt([0.0, 0.0], offset);
    let mut pts = vec![point(-1, roughen())];
    pts.push(point(0, if o.preserve_vertices { [0.0, 0.0] } else { roughen() }));
    for i in 1..=steps {
        let d = roughen();
        let settled = (sweep / step - i as f64).min(1.0);
        pts.push(point(i, [d[0] * settled, d[1] * settled]));
    }
    pts.push(point(steps + 1, [0.0, 0.0]));
    pts.push(point(steps + 2, [0.0, 0.0]));
    let mut ops = spline(&pts, o);
    // cut the last curve where the sweep ends
    let from = pts[steps as usize + 1];
    let a = start + sweep;
    let end = [c[0] + rx * a.cos(), c[1] + ry * a.sin()];
    if let Some(Op::Curve(h1, h2, to)) = ops.last().copied() {
        let (p, q, r) = (lerp(from, h1, rest), lerp(h1, h2, rest), lerp(h2, to, rest));
        let (u, v) = (lerp(p, q, rest), lerp(q, r, rest));
        let cut = lerp(u, v, rest);
        let n = ops.len();
        ops[n - 1] = Op::Curve(p, [u[0] + end[0] - cut[0], u[1] + end[1] - cut[1]], end);
    }
    let mut est = pts[1..steps as usize + 2].to_vec();
    est.push(end);
    (ops, est)
}

fn to_cubics(segs: &[Seg]) -> Vec<Seg> {
    let mut cur = [0.0, 0.0];
    segs.iter()
        .map(|s| match *s {
            Seg::Q(c, p) => {
                let c1 = [cur[0] + 2.0 * (c[0] - cur[0]) / 3.0, cur[1] + 2.0 * (c[1] - cur[1]) / 3.0];
                let c2 = [p[0] + 2.0 * (c[0] - p[0]) / 3.0, p[1] + 2.0 * (c[1] - p[1]) / 3.0];
                cur = p;
                Seg::C(c1, c2, p)
            }
            Seg::M(p) | Seg::L(p) | Seg::C(_, _, p) => {
                cur = p;
                *s
            }
        })
        .collect()
}

fn path_ops(segs: &[Seg], o: &Options) -> Vec<Op> {
    let mut ops = vec![];
    let mut cur = [0.0, 0.0];
    for s in segs {
        match *s {
            Seg::M(p) => cur = p,
            Seg::L(p) => {
                ops.extend(double_line(cur, p, o, false));
                cur = p;
            }
            Seg::C(c1, c2, p) => {
                bezier_to(c1, c2, p, cur, o, &mut ops);
                cur = p;
            }
            Seg::Q(..) => unreachable!("converted by to_cubics"),
        }
    }
    ops
}

fn bezier_to(c1: Pt, c2: Pt, p: Pt, cur: Pt, o: &Options, ops: &mut Vec<Op>) {
    let ros = [MAX_OFFSET, MAX_OFFSET + 0.3];
    for (i, ro) in ros.iter().enumerate().take(if o.single_stroke { 1 } else { 2 }) {
        ops.push(Op::Move(if i == 0 || o.preserve_vertices {
            cur
        } else {
            o.jitter_pt(cur, ros[0])
        }));
        let f = if o.preserve_vertices { p } else { o.jitter_pt(p, *ro) };
        let a = o.jitter_pt(c1, *ro);
        let b = o.jitter_pt(c2, *ro);
        ops.push(Op::Curve(a, b, f));
    }
}

// -------------------------------------------------------------------- fills

fn solid_fill(polys: &[Vec<Pt>], o: &Options) -> OpSet {
    let mut ops = vec![];
    for poly in polys.iter().filter(|p| p.len() > 2) {
        for (i, p) in poly.iter().enumerate() {
            let p = o.jitter_pt(*p, MAX_OFFSET);
            ops.push(if i == 0 { Op::Move(p) } else { Op::Line(p) });
        }
    }
    set(SetKind::FillPath, ops)
}

fn pattern_fill(polys: &[Vec<Pt>], fill: Fill, o: &Options) -> OpSet {
    let sketch = |lines: Vec<[Pt; 2]>| -> Vec<Op> {
        lines.iter().flat_map(|l| double_line(l[0], l[1], o, true)).collect()
    };
    let ops = match fill {
        Fill::CrossHatch => {
            let mut ops = sketch(hachure_lines(polys, o.hachure_angle, o));
            ops.extend(sketch(hachure_lines(polys, o.hachure_angle + 90.0, o)));
            ops
        }
        Fill::Zigzag => {
            let lines = hachure_lines(polys, o.hachure_angle, o);
            let gap = o.hachure_gap.max(0.1);
            let (s, c) = o.hachure_angle.to_radians().sin_cos();
            let (dx, dy) = (gap * 0.5 * c, gap * 0.5 * s);
            let mut zig = vec![];
            for [p1, p2] in lines {
                if dist(p1, p2) != 0.0 {
                    zig.push([[p1[0] - dx, p1[1] + dy], p2]);
                    zig.push([[p1[0] + dx, p1[1] - dy], p2]);
                }
            }
            sketch(zig)
        }
        _ => sketch(hachure_lines(polys, o.hachure_angle, o)),
    };
    set(SetKind::FillSketch, ops)
}

fn hachure_lines(polys: &[Vec<Pt>], angle: f64, o: &Options) -> Vec<[Pt; 2]> {
    let angle = angle + 90.0;
    let gap = o.hachure_gap.max(0.1);
    let mut step = 1.0;
    if o.roughness >= 1.0 && o.rng.next() > 0.7 {
        step = gap;
    }
    let turn = |p: Pt, deg: f64| {
        let (s, c) = (PI / 180.0 * deg).sin_cos();
        [p[0] * c - p[1] * s, p[0] * s + p[1] * c]
    };
    let polys: Vec<Vec<Pt>> =
        polys.iter().map(|p| p.iter().map(|q| turn(*q, angle)).collect()).collect();
    let mut lines = straight_hachure(&polys, gap, step);
    for l in &mut lines {
        *l = l.map(|p| turn(p, -angle));
    }
    lines
}

struct Edge {
    ymin: f64,
    ymax: f64,
    x: f64,
    islope: f64,
}

fn straight_hachure(polys: &[Vec<Pt>], gap: f64, step: f64) -> Vec<[Pt; 2]> {
    let mut edges = vec![];
    for poly in polys {
        let mut v = poly.clone();
        if v.is_empty() {
            continue;
        }
        if v[0] != v[v.len() - 1] {
            v.push(v[0]);
        }
        if v.len() <= 2 {
            continue;
        }
        for w in v.windows(2) {
            let (a, b) = (w[0], w[1]);
            if a[1] != b[1] {
                let ymin = a[1].min(b[1]);
                edges.push(Edge {
                    ymin,
                    ymax: a[1].max(b[1]),
                    x: if ymin == a[1] { a[0] } else { b[0] },
                    islope: (b[0] - a[0]) / (b[1] - a[1]),
                });
            }
        }
    }
    edges.retain(|e| e.x.is_finite() && e.ymin.is_finite() && e.ymax.is_finite());
    edges.sort_by(|a, b| {
        a.ymin.total_cmp(&b.ymin).then(a.x.total_cmp(&b.x)).then(a.ymax.total_cmp(&b.ymax))
    });
    let mut lines = vec![];
    let Some(first) = edges.first() else { return lines };
    let mut y = first.ymin;
    let mut pending = edges.into_iter().peekable();
    let mut active: Vec<Edge> = vec![];
    let mut iteration = 0u64;
    let js_round = |v: f64| (v + 0.5).floor();
    while !active.is_empty() || pending.peek().is_some() {
        while pending.peek().is_some_and(|e| e.ymin <= y) {
            active.extend(pending.next());
        }
        active.retain(|e| e.ymax > y);
        active.sort_by(|a, b| a.x.total_cmp(&b.x));
        if step != 1.0 || iteration as f64 % gap == 0.0 {
            for pair in active.as_chunks::<2>().0 {
                lines.push([[js_round(pair[0].x), y], [js_round(pair[1].x), y]]);
            }
        }
        y += step;
        for e in &mut active {
            e.x += step * e.islope;
        }
        iteration += 1;
    }
    lines
}

// --------------------------------------------------------- points on curves

fn curve_to_bezier(pts: &[Pt]) -> Vec<Pt> {
    if pts.len() == 3 {
        return vec![pts[0], pts[1], pts[2], pts[2]];
    }
    let mut p = vec![pts[0]];
    p.extend(pts);
    p.push(pts[pts.len() - 1]);
    let mut out = vec![p[0]];
    for i in 1..p.len() - 2 {
        let (c1, c2) = spline_handles(p[i - 1], p[i], p[i + 1], p[i + 2]);
        out.extend([c1, c2, p[i + 1]]);
    }
    out
}

/// The control points of the smooth curve through `pts`, without any jitter.
pub fn smooth_curve(pts: &[Pt]) -> Vec<Op> {
    let o = Options { roughness: 0.0, single_stroke: true, ..Options::new(1) };
    curve_ops(pts, &o)
}

fn flatness(p: &[Pt; 4]) -> f64 {
    let f = |i: usize| {
        let u = (3.0 * p[1][i] - 2.0 * p[0][i] - p[3][i]).powi(2);
        let v = (3.0 * p[2][i] - 2.0 * p[3][i] - p[0][i]).powi(2);
        u.max(v)
    };
    f(0) + f(1)
}

fn split_bezier(p: [Pt; 4], tolerance: f64, depth: u32, out: &mut Vec<Pt>) {
    if depth == 0 || flatness(&p) < tolerance {
        match out.last() {
            Some(l) if dist(*l, p[0]) <= 1.0 => {}
            _ => out.push(p[0]),
        }
        out.push(p[3]);
        return;
    }
    let (q1, q2, q3) = (lerp(p[0], p[1], 0.5), lerp(p[1], p[2], 0.5), lerp(p[2], p[3], 0.5));
    let (r1, r2) = (lerp(q1, q2, 0.5), lerp(q2, q3, 0.5));
    let mid = lerp(r1, r2, 0.5);
    split_bezier([p[0], q1, r1, mid], tolerance, depth - 1, out);
    split_bezier([mid, r2, q3, p[3]], tolerance, depth - 1, out);
}

fn points_on_beziers(p: &[Pt], tolerance: f64, distance: f64) -> Vec<Pt> {
    let mut out = vec![];
    for i in (0..p.len().saturating_sub(3)).step_by(3) {
        split_bezier([p[i], p[i + 1], p[i + 2], p[i + 3]], tolerance, 24, &mut out);
    }
    if distance > 0.0 { simplify(&out, distance) } else { out }
}

/// Ramer-Douglas-Peucker.
pub fn simplify(pts: &[Pt], epsilon: f64) -> Vec<Pt> {
    fn go(p: &[Pt], eps: f64, out: &mut Vec<Pt>) {
        let (s, e) = (p[0], p[p.len() - 1]);
        let (mut max, mut at) = (0.0, 1);
        for (i, q) in p.iter().enumerate().take(p.len() - 1).skip(1) {
            let d = dist(*q, crate::geom::closest_on_segment(*q, s, e)).powi(2);
            if d > max {
                (max, at) = (d, i);
            }
        }
        if max.sqrt() > eps {
            go(&p[..=at], eps, out);
            go(&p[at..], eps, out);
        } else {
            if out.is_empty() {
                out.push(s);
            }
            out.push(e);
        }
    }
    let mut out = vec![];
    if !pts.is_empty() {
        go(pts, epsilon, &mut out);
    }
    out
}

fn points_on_path(segs: &[Seg], tolerance: f64, distance: f64) -> Vec<Pt> {
    let mut pts: Vec<Pt> = vec![];
    let mut pending: Vec<Pt> = vec![];
    let flush = |pending: &mut Vec<Pt>, pts: &mut Vec<Pt>| {
        if pending.len() >= 4 {
            pts.extend(points_on_beziers(pending, tolerance, 0.0));
        }
        pending.clear();
    };
    for s in segs {
        match *s {
            Seg::M(p) | Seg::L(p) => {
                flush(&mut pending, &mut pts);
                pts.push(p);
            }
            Seg::C(a, b, p) => {
                if pending.is_empty() {
                    pending.push(pts.last().copied().unwrap_or([0.0, 0.0]));
                }
                pending.extend([a, b, p]);
            }
            Seg::Q(..) => unreachable!("converted by to_cubics"),
        }
    }
    flush(&mut pending, &mut pts);
    simplify(&pts, distance)
}
