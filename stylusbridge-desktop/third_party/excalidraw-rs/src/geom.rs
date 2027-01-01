//! Small 2D geometry helpers. Everything is `f64` in scene coordinates.

pub type Pt = [f64; 2];

pub fn add(a: Pt, b: Pt) -> Pt {
    [a[0] + b[0], a[1] + b[1]]
}
pub fn sub(a: Pt, b: Pt) -> Pt {
    [a[0] - b[0], a[1] - b[1]]
}
pub fn mul(a: Pt, n: f64) -> Pt {
    [a[0] * n, a[1] * n]
}
pub fn lerp(a: Pt, b: Pt, t: f64) -> Pt {
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]
}
pub fn dist(a: Pt, b: Pt) -> f64 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

/// Rotates `p` around `c` by `angle` radians (clockwise on screen).
pub fn rotate(p: Pt, c: Pt, angle: f64) -> Pt {
    if angle == 0.0 {
        return p;
    }
    let (s, k) = angle.sin_cos();
    let (dx, dy) = (p[0] - c[0], p[1] - c[1]);
    [dx * k - dy * s + c[0], dx * s + dy * k + c[1]]
}

pub fn closest_on_segment(p: Pt, a: Pt, b: Pt) -> Pt {
    let l2 = (a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2);
    if l2 == 0.0 {
        return a;
    }
    let t = ((p[0] - a[0]) * (b[0] - a[0]) + (p[1] - a[1]) * (b[1] - a[1])) / l2;
    lerp(a, b, t.clamp(0.0, 1.0))
}

/// Distance from `p` to a polyline.
pub fn dist_to_polyline(p: Pt, pts: &[Pt], closed: bool) -> f64 {
    match pts {
        [] => return f64::INFINITY,
        [only] => return dist(p, *only),
        _ => {}
    }
    let mut best = pts
        .windows(2)
        .map(|w| dist(p, closest_on_segment(p, w[0], w[1])))
        .fold(f64::INFINITY, f64::min);
    if closed {
        best = best.min(dist(p, closest_on_segment(p, pts[pts.len() - 1], pts[0])));
    }
    best
}

/// Even-odd point in polygon test.
pub fn in_polygon(p: Pt, poly: &[Pt]) -> bool {
    let mut inside = false;
    let mut j = poly.len().wrapping_sub(1);
    for i in 0..poly.len() {
        let (a, b) = (poly[i], poly[j]);
        if (a[1] > p[1]) != (b[1] > p[1])
            && p[0] < (b[0] - a[0]) * (p[1] - a[1]) / (b[1] - a[1]) + a[0]
        {
            inside = !inside;
        }
        j = i;
    }
    inside
}

/// The area of a polygon, positive if it's gone around clockwise on screen.
pub fn signed_area(poly: &[Pt]) -> f64 {
    let n = poly.len();
    (0..n).map(|i| poly[i][0] * poly[(i + 1) % n][1] - poly[(i + 1) % n][0] * poly[i][1]).sum::<f64>() / 2.0
}

/// How many times a polygon goes around a point.
pub fn winding(p: Pt, poly: &[Pt]) -> i32 {
    let mut n = 0;
    for (i, a) in poly.iter().enumerate() {
        let b = poly[(i + 1) % poly.len()];
        let side = (b[0] - a[0]) * (p[1] - a[1]) - (p[0] - a[0]) * (b[1] - a[1]);
        if a[1] <= p[1] && b[1] > p[1] && side > 0.0 {
            n += 1;
        } else if a[1] > p[1] && b[1] <= p[1] && side < 0.0 {
            n -= 1;
        }
    }
    n
}

/// How far apart two segments are.
pub fn segments_apart([a, b]: [Pt; 2], [c, d]: [Pt; 2]) -> f64 {
    if segment_intersection(a, b, c, d).is_some() {
        return 0.0;
    }
    let to = |p: Pt, a: Pt, b: Pt| dist(p, closest_on_segment(p, a, b));
    to(a, c, d).min(to(b, c, d)).min(to(c, a, b)).min(to(d, a, b))
}

/// Where segments `a`-`b` and `c`-`d` cross.
pub fn segment_intersection(a: Pt, b: Pt, c: Pt, d: Pt) -> Option<Pt> {
    let (r, s) = (sub(b, a), sub(d, c));
    let den = r[0] * s[1] - r[1] * s[0];
    if den.abs() < 1e-12 {
        return None;
    }
    let q = sub(c, a);
    let t = (q[0] * s[1] - q[1] * s[0]) / den;
    let u = (q[0] * r[1] - q[1] * r[0]) / den;
    ((0.0..=1.0).contains(&t) && (0.0..=1.0).contains(&u)).then(|| lerp(a, b, t))
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bounds {
    pub x1: f64,
    pub y1: f64,
    pub x2: f64,
    pub y2: f64,
}

impl Bounds {
    pub const EMPTY: Bounds = Bounds {
        x1: f64::INFINITY,
        y1: f64::INFINITY,
        x2: f64::NEG_INFINITY,
        y2: f64::NEG_INFINITY,
    };
    pub fn from_points(pts: impl IntoIterator<Item = Pt>) -> Self {
        let mut b = Self::EMPTY;
        for p in pts {
            b.include(p);
        }
        b
    }
    pub fn from_corners(a: Pt, b: Pt) -> Self {
        Self::from_points([a, b])
    }
    pub fn include(&mut self, p: Pt) {
        self.x1 = self.x1.min(p[0]);
        self.y1 = self.y1.min(p[1]);
        self.x2 = self.x2.max(p[0]);
        self.y2 = self.y2.max(p[1]);
    }
    pub fn union(self, o: Bounds) -> Self {
        Bounds {
            x1: self.x1.min(o.x1),
            y1: self.y1.min(o.y1),
            x2: self.x2.max(o.x2),
            y2: self.y2.max(o.y2),
        }
    }
    pub fn is_empty(&self) -> bool {
        self.x1 > self.x2 || self.y1 > self.y2
    }
    pub fn width(&self) -> f64 {
        self.x2 - self.x1
    }
    pub fn height(&self) -> f64 {
        self.y2 - self.y1
    }
    pub fn center(&self) -> Pt {
        [(self.x1 + self.x2) / 2.0, (self.y1 + self.y2) / 2.0]
    }
    pub fn expand(self, d: f64) -> Self {
        Bounds { x1: self.x1 - d, y1: self.y1 - d, x2: self.x2 + d, y2: self.y2 + d }
    }
    pub fn translate(self, d: Pt) -> Self {
        Bounds { x1: self.x1 + d[0], y1: self.y1 + d[1], x2: self.x2 + d[0], y2: self.y2 + d[1] }
    }
    pub fn contains(&self, p: Pt) -> bool {
        p[0] >= self.x1 && p[0] <= self.x2 && p[1] >= self.y1 && p[1] <= self.y2
    }
    pub fn contains_bounds(&self, o: &Bounds) -> bool {
        o.x1 >= self.x1 && o.x2 <= self.x2 && o.y1 >= self.y1 && o.y2 <= self.y2
    }
    pub fn intersects(&self, o: &Bounds) -> bool {
        self.x1 <= o.x2 && self.x2 >= o.x1 && self.y1 <= o.y2 && self.y2 >= o.y1
    }
    pub fn corners(&self) -> [Pt; 4] {
        [[self.x1, self.y1], [self.x2, self.y1], [self.x2, self.y2], [self.x1, self.y2]]
    }
    /// The axis-aligned box around this box rotated about `c`.
    pub fn rotated(&self, c: Pt, angle: f64) -> Self {
        if angle == 0.0 {
            return *self;
        }
        Self::from_points(self.corners().map(|p| rotate(p, c, angle)))
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PathOp {
    M(Pt),
    L(Pt),
    Q(Pt, Pt),
    C(Pt, Pt, Pt),
    Z,
}

impl PathOp {
    pub fn translate(self, d: Pt) -> PathOp {
        match self {
            PathOp::M(p) => PathOp::M(add(p, d)),
            PathOp::L(p) => PathOp::L(add(p, d)),
            PathOp::Q(a, p) => PathOp::Q(add(a, d), add(p, d)),
            PathOp::C(a, b, p) => PathOp::C(add(a, d), add(b, d), add(p, d)),
            PathOp::Z => PathOp::Z,
        }
    }
}

/// Flattens a path to polylines, one per subpath.
pub fn flatten(ops: &[PathOp], steps: usize) -> Vec<Vec<Pt>> {
    let mut out: Vec<Vec<Pt>> = vec![];
    let mut cur = [0.0, 0.0];
    for op in ops {
        match *op {
            PathOp::M(p) => {
                out.push(vec![p]);
                cur = p;
            }
            PathOp::L(p) => {
                if let Some(l) = out.last_mut() {
                    l.push(p)
                }
                cur = p;
            }
            PathOp::Q(a, p) => {
                for i in 1..=steps {
                    let t = i as f64 / steps as f64;
                    let q = lerp(lerp(cur, a, t), lerp(a, p, t), t);
                    if let Some(l) = out.last_mut() {
                        l.push(q)
                    }
                }
                cur = p;
            }
            PathOp::C(a, b, p) => {
                for i in 1..=steps {
                    let t = i as f64 / steps as f64;
                    let (u, v, w) = (lerp(cur, a, t), lerp(a, b, t), lerp(b, p, t));
                    let q = lerp(lerp(u, v, t), lerp(v, w, t), t);
                    if let Some(l) = out.last_mut() {
                        l.push(q)
                    }
                }
                cur = p;
            }
            PathOp::Z => {
                if let Some(l) = out.last_mut() {
                    let f = l[0];
                    l.push(f);
                    cur = f;
                }
            }
        }
    }
    out
}
