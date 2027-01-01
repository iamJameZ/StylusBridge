//! Paths for elbow arrows: right angles only, around the shapes they connect.

use crate::geom::*;

/// One end of an elbow arrow.
#[derive(Clone, Copy, Debug)]
pub struct End {
    pub p: Pt,
    /// The direction in which the arrow leaves this end, along one axis.
    pub dir: Pt,
    /// The box of the shape it's attached to.
    pub shape: Option<Bounds>,
}

/// How far to go before turning, if there's room.
const STUB: f64 = 20.0;
/// How near to a shape the path may get.
const MARGIN: f64 = 4.0;
/// What a bend costs, in length.
const BEND: f64 = 1000.0;

const DIRS: [Pt; 4] = [[1.0, 0.0], [0.0, 1.0], [-1.0, 0.0], [0.0, -1.0]];

/// The axis direction closest to `d`.
pub fn heading(d: Pt) -> Pt {
    if d[0].abs() >= d[1].abs() { [1f64.copysign(d[0]), 0.0] } else { [0.0, 1f64.copysign(d[1])] }
}

fn axis(d: Pt) -> usize {
    usize::from(d[0] == 0.0)
}

fn side(b: Bounds, axis: usize, sign: f64) -> f64 {
    match (axis, sign > 0.0) {
        (0, true) => b.x2,
        (0, false) => b.x1,
        (_, true) => b.y2,
        (_, false) => b.y1,
    }
}

/// Where the arrow may turn first: a bit outside of the end's shape.
fn stub(end: &End, other: &End) -> Pt {
    let Some(b) = end.shape else { return end.p };
    let (k, sign) = (axis(end.dir), end.dir[0] + end.dir[1]);
    let edge = side(b, k, sign);
    // half of the room there is, when the other end lies ahead
    let ahead = other.shape.map_or(other.p[k], |o| side(o, k, -sign));
    let room = (ahead - edge) * sign;
    let far = edge + sign * if room > 0.0 { STUB.min(room / 2.0) } else { STUB };
    let mut p = end.p;
    p[k] = if (far - p[k]) * sign > 0.0 { far } else { p[k] };
    p
}

/// Whether an axis-parallel segment passes through a box.
fn crosses(a: Pt, b: Pt, o: &Bounds) -> bool {
    let s = Bounds::from_corners(a, b);
    s.x1 < o.x2 && s.x2 > o.x1 && s.y1 < o.y2 && s.y2 > o.y1
}

pub fn route(s: &End, e: &End) -> Vec<Pt> {
    // straight, if it's as good as straight
    let k = axis(s.dir);
    let facing = s.dir[k] == -e.dir[k] && (e.p[k] - s.p[k]) * s.dir[k] > 0.0;
    if facing && (s.p[1 - k] - e.p[1 - k]).abs() < 1.0 {
        return vec![s.p, e.p];
    }
    let (from, to) = (stub(s, e), stub(e, s));
    let obstacles: Vec<Bounds> = [s.shape, e.shape]
        .into_iter()
        .flatten()
        .map(|b| b.expand(MARGIN))
        // one that has the other end in it can't be avoided
        .filter(|b| !b.contains(from) && !b.contains(to))
        .collect();
    let mut pts = vec![s.p];
    pts.extend(search(s, e, from, to, &obstacles).unwrap_or_else(|| {
        let mid = lerp(from, to, 0.5);
        if k == 0 {
            vec![from, [mid[0], from[1]], [mid[0], to[1]], to]
        } else {
            vec![from, [from[0], mid[1]], [to[0], mid[1]], to]
        }
    }));
    pts.push(e.p);
    tidy(pts)
}

/// The cheapest way between two points, along lines through them, around the
/// shapes and halfway in between.
fn search(s: &End, e: &End, from: Pt, to: Pt, obstacles: &[Bounds]) -> Option<Vec<Pt>> {
    let mut mid = lerp(from, to, 0.5);
    let mut lines = [vec![from[0], to[0]], vec![from[1], to[1]]];
    if let (Some(a), Some(b)) = (s.shape, e.shape) {
        for (k, m) in mid.iter_mut().enumerate() {
            // between the shapes, if they are apart
            let (lo, hi) = if side(a, k, 1.0) < side(b, k, 1.0) { (a, b) } else { (b, a) };
            let gap = (side(lo, k, 1.0), side(hi, k, -1.0));
            if gap.0 < gap.1 {
                *m = (gap.0 + gap.1) / 2.0;
            }
        }
    }
    for (k, l) in lines.iter_mut().enumerate() {
        l.push(mid[k]);
        for b in [s.shape, e.shape].into_iter().flatten() {
            l.extend([side(b, k, -1.0) - STUB, side(b, k, 1.0) + STUB]);
        }
        l.sort_by(f64::total_cmp);
        l.dedup();
    }
    let [xs, ys] = &lines;
    let find = |l: &[f64], v: f64| l.iter().position(|x| *x == v);
    let id = |x: usize, y: usize, d: usize| (y * xs.len() + x) * 4 + d;
    let at = |n: usize| [xs[n / 4 % xs.len()], ys[n / 4 / xs.len()]];
    let dir_of = |d: Pt| DIRS.iter().position(|q| *q == d);

    let n = xs.len() * ys.len() * 4;
    let mut cost = vec![f64::INFINITY; n];
    let mut prev = vec![usize::MAX; n];
    let mut done = vec![false; n];
    let start = id(find(xs, from[0])?, find(ys, from[1])?, dir_of(s.dir)?);
    let end = (find(xs, to[0])?, find(ys, to[1])?);
    let last_dir = dir_of([-e.dir[0], -e.dir[1]])?;
    cost[start] = 0.0;
    // a turn away from the middle costs a little more, to prefer going there
    let turn = |p: Pt| BEND + 0.01 * ((p[0] - mid[0]).abs() + (p[1] - mid[1]).abs());
    // the grid has some hundred nodes at most: no need for a queue
    loop {
        let now = (0..n).filter(|i| !done[*i] && cost[*i].is_finite()).min_by(|a, b| cost[*a].total_cmp(&cost[*b]))?;
        done[now] = true;
        let (x, y, d) = (now / 4 % xs.len(), now / 4 / xs.len(), now % 4);
        if (x, y) == end && d == last_dir {
            let mut path = vec![at(now)];
            let mut i = now;
            while prev[i] != usize::MAX {
                i = prev[i];
                path.push(at(i));
            }
            path.reverse();
            return Some(path);
        }
        let mut reach = |next: usize, c: f64| {
            if cost[now] + c < cost[next] {
                cost[next] = cost[now] + c;
                prev[next] = now;
            }
        };
        for t in [(d + 1) % 4, (d + 3) % 4] {
            reach(id(x, y, t), turn(at(now)));
        }
        let (nx, ny) = (x as i64 + DIRS[d][0] as i64, y as i64 + DIRS[d][1] as i64);
        if (0..xs.len() as i64).contains(&nx) && (0..ys.len() as i64).contains(&ny) {
            let next = id(nx as usize, ny as usize, d);
            let (a, b) = (at(now), at(next));
            if !obstacles.iter().any(|o| crosses(a, b, o)) {
                reach(next, dist(a, b));
            }
        }
    }
}

/// Drops points that aren't corners.
fn tidy(pts: Vec<Pt>) -> Vec<Pt> {
    let mut out: Vec<Pt> = vec![];
    for p in pts {
        if out.last().is_some_and(|l| dist(*l, p) < 1e-9) {
            continue;
        }
        if let [.., a, b] = out[..]
            && ((a[0] == b[0] && b[0] == p[0]) || (a[1] == b[1] && b[1] == p[1]))
        {
            out.pop();
        }
        out.push(p);
    }
    if out.len() == 1 {
        out.push(out[0]);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn end(p: Pt, dir: Pt, shape: Option<[f64; 4]>) -> End {
        End { p, dir, shape: shape.map(|[x1, y1, x2, y2]| Bounds { x1, y1, x2, y2 }) }
    }

    #[test]
    fn routes_go_around_the_shapes() {
        let a = [0.0, 0.0, 100.0, 100.0];
        for b in [[300.0, 0.0, 400.0, 100.0], [300.0, 250.0, 400.0, 350.0], [-300.0, 20.0, -200.0, 90.0], [20.0, 200.0, 90.0, 260.0], [130.0, 10.0, 200.0, 60.0]] {
            for (i, d) in DIRS.iter().enumerate() {
                for (j, f) in DIRS.iter().enumerate() {
                    let on = |r: [f64; 4], d: Pt| {
                        let c = [(r[0] + r[2]) / 2.0, (r[1] + r[3]) / 2.0];
                        [c[0] + d[0] * ((r[2] - r[0]) / 2.0 + 6.0), c[1] + d[1] * ((r[3] - r[1]) / 2.0 + 6.0)]
                    };
                    let (s, e) = (end(on(a, *d), *d, Some(a)), end(on(b, *f), *f, Some(b)));
                    let pts = route(&s, &e);
                    assert_eq!((pts[0], pts[pts.len() - 1]), (s.p, e.p));
                    for w in pts.windows(2) {
                        let straight = (w[0][0] - w[1][0]).abs() < 1.0 || (w[0][1] - w[1][1]).abs() < 1.0;
                        assert!(straight, "{i} {j} {b:?} {pts:?}");
                        for r in [s.shape.unwrap(), e.shape.unwrap()] {
                            assert!(!crosses(w[0], w[1], &r), "{i} {j} {b:?} {pts:?}");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn loose_ends_turn_halfway() {
        let pts = route(&end([0.0, 0.0], [1.0, 0.0], None), &end([100.0, 60.0], [-1.0, 0.0], None));
        assert_eq!(pts, [[0.0, 0.0], [50.0, 0.0], [50.0, 60.0], [100.0, 60.0]]);
    }
}
