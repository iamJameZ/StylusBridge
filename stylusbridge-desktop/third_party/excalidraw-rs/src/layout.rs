//! Places the boxes of a diagram in layers, with few crossing lines.

use crate::geom::*;

/// Where something has to go, whatever it's connected with.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pin {
    /// Behind everything else, or before it.
    pub last: bool,
    /// Its place among the others there, if that's known.
    pub order: Option<f64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    Down,
    Right,
    Up,
    Left,
}

pub struct Layout {
    /// The centre of each box.
    pub centers: Vec<Pt>,
    /// Where each line bends, from its first box to its second.
    pub bends: Vec<Vec<Pt>>,
}

/// What's to be arranged.
pub struct Plan<'a> {
    pub sizes: &'a [Pt],
    pub edges: &'a [(usize, usize)],
    /// The sizes of what's written on the lines, or zeros.
    pub labels: &'a [Pt],
    pub direction: Direction,
    /// The room between layers.
    pub gap: f64,
    /// Points, not boxes, where lines leave to somewhere else. None or one for each box.
    pub pins: &'a [Option<Pin>],
}

/// Which lines lead back to where they came from.
pub fn backward(n: usize, edges: &[(usize, usize)]) -> Vec<bool> {
    let mut state = vec![0u8; n];
    let mut back = vec![false; edges.len()];
    let has_entry = |i: usize| edges.iter().any(|l| l.1 == i && l.0 != i);
    let starts = (0..n).filter(|i| !has_entry(*i)).chain(0..n).collect::<Vec<_>>();
    for s in starts {
        if state[s] != 0 {
            continue;
        }
        state[s] = 1;
        let mut stack = vec![(s, 0)];
        while let Some((i, next)) = stack.pop() {
            match (next..edges.len()).find(|l| edges[*l].0 == i) {
                Some(l) => {
                    stack.push((i, l + 1));
                    let to = edges[l].1;
                    match state[to] {
                        0 => {
                            state[to] = 1;
                            stack.push((to, 0));
                        }
                        1 => back[l] = true,
                        _ => {}
                    }
                }
                None => state[i] = 2,
            }
        }
    }
    back
}

pub fn layered(plan: &Plan) -> Layout {
    let Plan { sizes, edges, direction, .. } = *plan;
    let across = matches!(direction, Direction::Right | Direction::Left);
    // laid out downwards; the rest is turned at the end
    let turned = |s: &[Pt]| s.iter().map(|s| if across { [s[1], s[0]] } else { *s }).collect::<Vec<Pt>>();
    let (sizes, labels) = (turned(sizes), turned(plan.labels));
    let plan = &Plan { sizes: &sizes, labels: &labels, ..*plan };
    let mut centers = vec![[0.0, 0.0]; sizes.len()];
    let mut bends = vec![vec![]; edges.len()];
    let mut placed = vec![];
    for part in parts(sizes.len(), edges) {
        let own: Vec<usize> = (0..edges.len()).filter(|e| part.contains(&edges[*e].0) && edges[*e].0 != edges[*e].1).collect();
        let b = place(&part, &own, plan, &mut centers, &mut bends);
        placed.push((part, own, b));
    }
    // next to each other, in several rows when that would get very wide
    let area: f64 = placed.iter().map(|p| (p.2.width() + 60.0) * (p.2.height() + 60.0)).sum();
    let widest = placed.iter().map(|p| p.2.width()).fold(0.0, f64::max);
    let limit = if plan.pins.is_empty() { widest.max((area * if across { 0.7 } else { 2.0 }).sqrt()).max(700.0) } else { f64::MAX };
    let (mut at, mut below) = ([0.0, 0.0], 0.0);
    for (part, own, b) in placed {
        if at[0] > 0.0 && at[0] + b.width() > limit {
            at = [0.0, below + 60.0];
        }
        let d = [at[0] - b.x1, at[1] - b.y1];
        part.iter().for_each(|i| centers[*i] = add(centers[*i], d));
        own.iter().for_each(|e| bends[*e].iter_mut().for_each(|p| *p = add(*p, d)));
        at[0] += b.width() + 60.0;
        below = f64::max(below, at[1] + b.height());
    }
    let turn = |p: &mut Pt| {
        *p = match direction {
            Direction::Down => *p,
            Direction::Up => [p[0], -p[1]],
            Direction::Right => [p[1], p[0]],
            Direction::Left => [-p[1], p[0]],
        }
    };
    centers.iter_mut().for_each(turn);
    bends.iter_mut().flatten().for_each(turn);
    Layout { centers, bends }
}

/// The boxes that are connected with each other.
fn parts(n: usize, edges: &[(usize, usize)]) -> Vec<Vec<usize>> {
    let mut group: Vec<usize> = (0..n).collect();
    loop {
        let mut changed = false;
        for (a, b) in edges {
            let least = group[*a].min(group[*b]);
            changed |= group[*a] != least || group[*b] != least;
            (group[*a], group[*b]) = (least, least);
        }
        if !changed {
            break;
        }
    }
    let of = |g: usize| (0..n).filter(|i| group[*i] == g).collect::<Vec<_>>();
    (0..n).map(of).filter(|p| !p.is_empty()).collect()
}

fn place(
    part: &[usize],
    own: &[usize],
    plan: &Plan,
    centers: &mut [Pt],
    bends: &mut [Vec<Pt>],
) -> Bounds {
    let Plan { sizes, edges, labels, .. } = *plan;
    // lines that go back to where they came from count the other way around
    let n = part.len();
    let at = |i: usize| part.iter().position(|p| *p == i).expect("in this part");
    let lines: Vec<(usize, usize)> = own.iter().map(|e| (at(edges[*e].0), at(edges[*e].1))).collect();
    let back = backward(n, &lines);
    let down: Vec<(usize, usize)> = lines.iter().zip(&back).map(|(l, b)| if *b { (l.1, l.0) } else { *l }).collect();
    let pin = |i: usize| plan.pins.get(part[i]).copied().flatten();
    // what's written on lines gets a layer of its own in between
    let written = |k: usize| labels.get(own[k]).copied().unwrap_or_default();
    let step = if (0..own.len()).any(|k| written(k)[0] > 0.0) { 2 } else { 1 };
    let gap = plan.gap / step as f64;
    let mut layer = vec![0usize; n];
    for _ in 0..n {
        for (a, b) in &down {
            layer[*b] = layer[*b].max(layer[*a] + 1);
        }
    }
    // boxes nothing leads to go right before what they lead to
    for i in 0..n {
        if !down.iter().any(|l| l.1 == i)
            && let Some(first) = down.iter().filter(|l| l.0 == i).map(|l| layer[l.1]).min()
        {
            layer[i] = first - 1;
        }
    }
    let pinned = (0..n).any(|i| pin(i).is_some_and(|p| !p.last));
    let shift = usize::from(pinned && (0..n).any(|i| pin(i).is_none() && layer[i] == 0));
    let end = (0..n).filter(|i| pin(*i).is_none()).map(|i| layer[i] + shift + 1).max().unwrap_or(1);
    for (i, l) in layer.iter_mut().enumerate() {
        *l = step
            * match pin(i) {
                Some(p) if p.last => end,
                Some(_) => 0,
                None => *l + shift,
            };
    }

    // lines across several layers get a place in each of them
    let mut width: Vec<f64> = part.iter().map(|p| sizes[*p][0]).collect();
    let mut links: Vec<(usize, usize)> = vec![];
    let mut chains: Vec<Vec<usize>> = vec![];
    let mut tall = vec![0.0; n];
    for (k, (a, b)) in down.iter().enumerate() {
        let mut chain = vec![*a];
        let middle = (layer[*a] + layer[*b]) / 2;
        for l in layer[*a] + 1..layer[*b] {
            chain.push(layer.len());
            layer.push(l);
            let size = if l == middle { written(k) } else { [0.0; 2] };
            width.push(20f64.max(size[0] + 10.0));
            tall.push(size[1]);
        }
        chain.push(*b);
        links.extend(chain.windows(2).map(|w| (w[0], w[1])));
        chains.push(chain);
    }
    let count = layer.iter().max().map_or(0, |m| m + 1);
    let mut rows: Vec<Vec<usize>> = vec![vec![]; count];
    layer.iter().enumerate().for_each(|(i, l)| rows[*l].push(i));

    // each one goes near the average of those it's connected with
    let neighbours = |i: usize, up: bool| -> Vec<usize> {
        links.iter().filter_map(|(a, b)| if up { (*b == i).then_some(*a) } else { (*a == i).then_some(*b) }).collect()
    };
    let crossings = |rows: &[Vec<usize>]| {
        let mut place = vec![0; layer.len()];
        rows.iter().for_each(|r| r.iter().enumerate().for_each(|(k, i)| place[*i] = k));
        let crosses = |(a, b): &(usize, usize), (c, d): &(usize, usize)| {
            layer[*a] == layer[*c] && (place[*a] as i64 - place[*c] as i64) * (place[*b] as i64 - place[*d] as i64) < 0
        };
        links.iter().enumerate().map(|(k, l)| links[k + 1..].iter().filter(|m| crosses(l, m)).count()).sum::<usize>()
    };
    let mut best = (crossings(&rows), rows.clone());
    for round in 0..12 {
        let up = round % 2 == 0;
        let order: Vec<usize> = if up { (1..count).collect() } else { (0..count.saturating_sub(1)).rev().collect() };
        for r in order {
            let other = if up { &rows[r - 1] } else { &rows[r + 1] };
            let key = |i: usize, k: usize| {
                if let Some(order) = (i < n).then(|| pin(i)).flatten().and_then(|p| p.order) {
                    return order;
                }
                let near = neighbours(i, up);
                let sum: usize = near.iter().filter_map(|o| other.iter().position(|p| p == o)).sum();
                if near.is_empty() { k as f64 } else { sum as f64 / near.len() as f64 }
            };
            let mut sorted: Vec<(f64, usize)> = rows[r].iter().enumerate().map(|(k, i)| (key(*i, k), *i)).collect();
            sorted.sort_by(|a, b| a.0.total_cmp(&b.0));
            rows[r] = sorted.into_iter().map(|s| s.1).collect();
        }
        let c = crossings(&rows);
        if c < best.0 {
            best = (c, rows.clone());
        }
    }
    let rows = best.1;

    let mut x = vec![0.0; layer.len()];
    for row in &rows {
        row.iter().enumerate().for_each(|(k, i)| x[*i] = k as f64);
        spread(row, &width, &mut x, |_| 1.0);
    }
    for round in 0..24 {
        let order: Vec<usize> = if round % 2 == 0 { (0..count).collect() } else { (0..count).rev().collect() };
        for r in order {
            let wanted: Vec<f64> = rows[r]
                .iter()
                .map(|i| {
                    let mut near = neighbours(*i, true);
                    near.extend(neighbours(*i, false));
                    let all: f64 = near.iter().map(|o| x[*o]).sum();
                    if near.is_empty() { x[*i] } else { all / near.len() as f64 }
                })
                .collect();
            rows[r].iter().zip(wanted).for_each(|(i, w)| x[*i] = w);
            // straight long lines matter more
            spread(&rows[r], &width, &mut x, |i| if i >= n { 4.0 } else { 1.0 });
        }
    }

    let height = |r: &Vec<usize>| r.iter().map(|i| if *i < n { sizes[part[*i]][1] } else { tall[*i] }).fold(0.0, f64::max);
    let mut tops = vec![0.0; count];
    for r in 1..count {
        tops[r] = tops[r - 1] + height(&rows[r - 1]) + gap;
    }
    let mut b = Bounds::EMPTY;
    let y = |i: usize| tops[layer[i]] + height(&rows[layer[i]]) / 2.0;
    for (k, i) in part.iter().enumerate() {
        centers[*i] = [x[k], y(k)];
        if pin(k).is_some() {
            // out of the way, and no reason to be any taller
            b.x1 = b.x1.min(x[k]);
            b.x2 = b.x2.max(x[k]);
            continue;
        }
        let half = [sizes[*i][0] / 2.0, sizes[*i][1] / 2.0];
        b = b.union(Bounds::from_corners(sub(centers[*i], half), add(centers[*i], half)));
    }
    // where nothing should be crossed: the boxes, then what's written on other lines
    let mut inner: Vec<Bounds> = (0..n)
        .filter(|i| pin(*i).is_none())
        .map(|i| {
            let half = mul(sizes[part[i]], 0.5);
            Bounds::from_corners(sub(centers[part[i]], half), add(centers[part[i]], half))
        })
        .collect();
    let first = inner.len();
    let mut written_at = vec![];
    for (k, chain) in chains.iter().enumerate() {
        if let Some(i) = chain.iter().find(|i| **i >= n && tall[**i] > 0.0) {
            let half = [width[*i] / 2.0 - 12.0, tall[*i] / 2.0 - 12.0].map(|h: f64| h.max(1.0));
            written_at.push(k);
            inner.push(Bounds::from_corners(sub([x[*i], y(*i)], half), add([x[*i], y(*i)], half)));
        }
    }
    for (k, (e, (chain, back))) in own.iter().zip(chains.iter().zip(&back)).enumerate() {
        let mut pts: Vec<Pt> = chain[1..chain.len() - 1].iter().map(|i| [x[*i], y(*i)]).collect();
        // back along a way of its own when there's one there already
        let (a, z) = (chain[0], chain[chain.len() - 1]);
        let twin = own.iter().zip(&down).any(|(o, d)| o != e && *d == (a, z));
        let later = own.iter().zip(&down).any(|(o, d)| o < e && *d == (a, z));
        if !twin {
            let label = (written(k)[0] > 0.0).then(|| chain.iter().position(|i| *i >= n && tall[*i] > 0.0)).flatten();
            let own = written_at.iter().position(|w| *w == k).map(|w| inner[first + w]);
            let others: Vec<Bounds> = inner.iter().copied().filter(|b| Some(*b) != own).collect();
            straighten(&mut pts, label.map(|l| l - 1), centers[part[a]], centers[part[z]], &others);
        }
        if pts.is_empty() && (*back || later) && twin {
            let side = (width[a].max(width[z]) / 2.0).min(40.0) + 20.0;
            pts.push([(x[a] + x[z]) / 2.0 + side, (y(a) + y(z)) / 2.0]);
        }
        if *back {
            pts.reverse();
        }
        for p in &pts {
            b.x1 = b.x1.min(p[0]);
            b.x2 = b.x2.max(p[0]);
        }
        bends[*e] = pts;
    }
    for (i, t) in tall.iter().enumerate().filter(|t| *t.1 > 0.0) {
        let half = [width[i] / 2.0, t / 2.0];
        b = b.union(Bounds::from_corners(sub([x[i], y(i)], half), add([x[i], y(i)], half)));
    }
    b
}

/// Takes out bends that aren't needed to stay clear of the boxes. The one with the label
/// stays, unless it's on the way anyhow.
pub fn straighten(pts: &mut Vec<Pt>, mut label: Option<usize>, a: Pt, z: Pt, boxes: &[Bounds]) {
    let mut i = 0;
    while i < pts.len() {
        let before = if i == 0 { a } else { pts[i - 1] };
        let after = pts.get(i + 1).copied().unwrap_or(z);
        let off = dist(pts[i], closest_on_segment(pts[i], before, after));
        let clear = || {
            boxes.iter().all(|b| {
                let ends = b.contains(a) || b.contains(z);
                ends || !crosses(before, after, &b.expand(12.0))
            })
        };
        if off < 3.0 || label != Some(i) && clear() {
            pts.remove(i);
            label = label.filter(|l| *l != i).map(|l| if l > i { l - 1 } else { l });
            // the one before may not be needed any more either
            i = i.saturating_sub(1);
        } else {
            i += 1;
        }
    }
}

pub fn crosses(a: Pt, z: Pt, b: &Bounds) -> bool {
    let c = b.corners();
    b.contains(a) || b.contains(z) || (0..4).any(|i| segment_intersection(a, z, c[i], c[(i + 1) % 4]).is_some())
}

/// Moves what's in a row as little as possible so that nothing overlaps.
fn spread(row: &[usize], width: &[f64], x: &mut [f64], weight: impl Fn(usize) -> f64) {
    let mut offset = 0.0;
    let mut offsets = vec![];
    for (k, i) in row.iter().enumerate() {
        if k > 0 {
            offset += (width[row[k - 1]] + width[*i]) / 2.0 + 50.0;
        }
        offsets.push(offset);
    }
    // those that would overlap move together: their mean, how many, and how much they count
    let mut blocks: Vec<(f64, usize, f64)> = vec![];
    for (i, o) in row.iter().zip(&offsets) {
        let mut b = (x[*i] - o, 1, weight(*i));
        while let Some(last) = blocks.last().filter(|l| l.0 > b.0) {
            let w = last.2 + b.2;
            b = ((last.0 * last.2 + b.0 * b.2) / w, last.1 + b.1, w);
            blocks.pop();
        }
        blocks.push(b);
    }
    let places = blocks.iter().flat_map(|b| std::iter::repeat_n(b.0, b.1));
    for ((i, o), p) in row.iter().zip(offsets).zip(places) {
        x[*i] = p + o;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check(n: usize, edges: &[(usize, usize)], d: Direction) -> Layout {
        let sizes = vec![[120.0, 60.0]; n];
        let l = layered(&Plan { sizes: &sizes, edges, labels: &[], direction: d, gap: 70.0, pins: &[] });
        for i in 0..n {
            for j in i + 1..n {
                let d = sub(l.centers[i], l.centers[j]);
                assert!(d[0].abs() >= 119.0 || d[1].abs() >= 59.0, "{i} and {j} overlap: {:?}", l.centers);
            }
        }
        l
    }

    #[test]
    fn a_chain_is_a_straight_line() {
        let l = check(4, &[(0, 1), (1, 2), (2, 3)], Direction::Down);
        assert!(l.centers.windows(2).all(|w| (w[0][0] - w[1][0]).abs() < 0.1 && w[1][1] - w[0][1] == 130.0));
        let l = check(3, &[(0, 1), (1, 2)], Direction::Right);
        assert!(l.centers.windows(2).all(|w| (w[0][1] - w[1][1]).abs() < 0.1 && w[0][0] < w[1][0]));
        assert!(check(2, &[(0, 1)], Direction::Up).centers[1][1] < 0.0);
        assert!(check(2, &[(0, 1)], Direction::Left).centers[1][0] < 0.0);
    }

    #[test]
    fn a_choice_is_symmetric_and_loops_go_back() {
        let l = check(5, &[(0, 1), (0, 2), (1, 3), (2, 3), (3, 0), (4, 4)], Direction::Down);
        assert!((l.centers[1][0] + l.centers[2][0] - 2.0 * l.centers[0][0]).abs() < 1.0 || !l.bends[4].is_empty());
        assert!(l.centers[3][1] > l.centers[1][1], "{:?}", l.centers);
        assert!(!l.bends[4].is_empty(), "goes around");
    }

    #[test]
    fn many_boxes_stay_apart() {
        let edges: Vec<_> = (0..60).map(|i| (i * 7 % 40, (i * 11 + 3) % 40)).collect();
        for d in [Direction::Down, Direction::Right, Direction::Up, Direction::Left] {
            check(40, &edges, d);
        }
        let none = Plan { sizes: &[], edges: &[], labels: &[], direction: Direction::Down, gap: 70.0, pins: &[] };
        assert!(layered(&none).centers.is_empty());
        // loose ones don't get into one long row
        let l = check(30, &[], Direction::Down);
        assert!(l.centers.iter().all(|c| c[0] < 1500.0));
    }

    #[test]
    fn labels_have_room_and_pins_are_at_the_ends() {
        let sizes = [[100.0, 60.0], [100.0, 60.0], [100.0, 60.0], [0.0, 0.0], [0.0, 0.0]];
        let edges = [(0, 1), (0, 2), (1, 3), (4, 2), (0, 3)];
        let labels = [[170.0, 20.0], [170.0, 20.0], [0.0; 2], [0.0; 2], [0.0; 2]];
        let pins = [None, None, None, Some(Pin { last: true, order: None }), Some(Pin { last: false, order: None })];
        let l = layered(&Plan { sizes: &sizes, edges: &edges, labels: &labels, direction: Direction::Down, gap: 70.0, pins: &pins });
        assert!((l.bends[0][0][0] - l.bends[1][0][0]).abs() >= 170.0, "{:?}", l.bends);
        assert!(l.centers[3][1] > l.centers[1][1] && l.centers[4][1] < l.centers[0][1], "{:?}", l.centers);
        assert!(l.centers[1][1] - l.centers[0][1] == 150.0);
    }
}
