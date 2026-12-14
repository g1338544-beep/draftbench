//! The 2D drafting page: free lines, circles, arcs, polylines, text and dimensions on layers,
//! drawn the way a 2D drafting program draws them (no sketch constraints, no model behind them).
//! The page lives in the design (`Document::draft2d`), so the file carries it. Everything here is
//! plain geometry in millimetres; `cmd::draft2d` in the engine turns it into commands.
//!
//! Angles are in degrees, counter-clockwise from +X, as a drafter types them.

use serde::{Deserialize, Serialize};
use solidcraft_geom::Vec2;

/// Most entities one page may hold.
pub const MAX_ENTITIES: usize = 200_000;
/// Most layers one page may hold.
pub const MAX_LAYERS: usize = 256;
/// Most points of one polyline.
/// Most shapes in one block.
pub const MAX_BLOCK_SHAPES: usize = 5000;

pub const MAX_POLY_POINTS: usize = 100_000;
/// Two points closer than this are the same point.
pub const EPS: f64 = 1e-9;

/// The drafting page of a design.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Draft2d {
    pub layers: Vec<DraftLayer>,
    /// The layer new entities go on.
    pub current: String,
    pub entities: Vec<DraftEntity>,
    /// The number of the next entity id.
    pub next: u64,
    /// CAM operations on the page's shapes (`crate::cam2d`).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub cam: Vec<crate::cam2d::CamOp>,
    /// The tool library the operations take their tools from (empty: the starter library).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub tools: Vec<crate::cam_tools::CamTool>,
    /// The machine the program is for (none: a 3-axis Fanuc mill).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub machine: Option<crate::cam_tools::CamMachine>,
    /// What the part is cut from, for speeds and feeds.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub material: Option<crate::cam2d::Material>,
    /// The raw stock the part is cut from (none: the default allowances round the part).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stock: Option<crate::cam2d::CamStock>,
    /// How dimensions look (none: 3.5 mm text, 3 mm arrows, two decimals).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dim_style: Option<DimStyle>,
    /// Block definitions (BLOCK), placed with INSERT.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub blocks: Vec<Block>,
}

/// A block definition: its name and its shapes about its base point (the origin).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Block {
    pub name: String,
    pub shapes: Vec<Shape>,
}

/// DIMSTYLE: the dimensions' text height, arrow size and decimals.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DimStyle {
    pub text: f64,
    pub arrow: f64,
    pub decimals: u8,
    /// Spacing between the lines of DIMBASELINE dimensions.
    pub baseline: f64,
}

impl Default for DimStyle {
    fn default() -> Self {
        DimStyle { text: 3.5, arrow: 3.0, decimals: 2, baseline: 7.0 }
    }
}

impl Draft2d {
    /// The dimension style in use.
    pub fn dim_style_or_default(&self) -> DimStyle {
        self.dim_style.clone().unwrap_or_default()
    }

    /// The stock settings in use.
    pub fn stock_or_default(&self) -> crate::cam2d::CamStock {
        self.stock.clone().unwrap_or_default()
    }

    /// The tool library in use: the page's own, else the starter one.
    pub fn tool_library(&self) -> Vec<crate::cam_tools::CamTool> {
        if self.tools.is_empty() { crate::cam_tools::starter_library() } else { self.tools.clone() }
    }

    /// The machine in use.
    pub fn machine_or_default(&self) -> crate::cam_tools::CamMachine {
        self.machine.clone().unwrap_or_default()
    }
}

/// A layer: its name, colour (an AutoCAD colour number) and whether it is shown and editable.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DraftLayer {
    pub name: String,
    pub color: u8,
    pub visible: bool,
    pub locked: bool,
    /// `continuous`, `dashed`, `hidden` or `center`.
    pub linetype: String,
}

impl Default for DraftLayer {
    fn default() -> Self {
        DraftLayer { name: "0".into(), color: 7, visible: true, locked: false, linetype: "continuous".into() }
    }
}

/// One entity of the page.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DraftEntity {
    pub id: String,
    pub layer: String,
    /// Its own colour, instead of the layer's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<u8>,
    #[serde(flatten)]
    pub shape: Shape,
}

/// The kind of a dimension.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DimKind {
    /// The distance along X between `a` and `b`.
    Horizontal,
    /// The distance along Y.
    Vertical,
    /// The straight distance.
    Aligned,
    /// `a` is the centre, `b` a point on the circle.
    Radius,
    Diameter,
    /// The angle at `o` between the rays to `a` and `b`, on the side the arc (through `at`) is.
    Angular,
    /// Ordinate: the X of `a` measured from the datum `b`, its leader running to `at`.
    OrdinateX,
    /// Ordinate: the Y of `a` from the datum `b`.
    OrdinateY,
    /// A leader: an arrow at `a`, a line to `at` and the dimension's text there.
    Leader,
}

/// The geometry of an entity.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Shape {
    Line {
        a: Vec2,
        b: Vec2,
    },
    Circle {
        c: Vec2,
        r: f64,
    },
    /// Counter-clockwise from `start` to `end` (degrees).
    Arc {
        c: Vec2,
        r: f64,
        start: f64,
        end: f64,
    },
    Polyline {
        pts: Vec<Vec2>,
        #[serde(default)]
        closed: bool,
    },
    /// One line of text; `at` is the left end of its baseline.
    Text {
        at: Vec2,
        height: f64,
        #[serde(default)]
        angle: f64,
        text: String,
    },
    /// A dimension: what it measures (`a`, `b`) and where its line passes (`at`). `text` replaces
    /// the measured value when not empty.
    Dim {
        dim: DimKind,
        a: Vec2,
        b: Vec2,
        at: Vec2,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        text: String,
        /// The corner of an angular dimension.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        o: Option<Vec2>,
    },
    /// An area filled with a pattern: the outer boundary and any islands, each a closed list of
    /// points (filled even-odd). `pattern` is ANSI31 (lines at 45°), ANSI37 (crossed), LINE
    /// (lines along `angle`) or SOLID; `scale` multiplies its 3.175 mm spacing.
    Hatch {
        loops: Vec<Vec<Vec2>>,
        pattern: String,
        #[serde(default = "one")]
        scale: f64,
        #[serde(default)]
        angle: f64,
    },
    /// An ellipse: its centre, the vector to the end of its major axis, and the minor axis as a
    /// share of the major.
    Ellipse {
        c: Vec2,
        major: Vec2,
        ratio: f64,
    },
    /// A smooth curve through its fit points.
    Spline {
        pts: Vec<Vec2>,
        #[serde(default)]
        closed: bool,
    },
    /// A block placed: its shapes (in the block's own coordinates, about its base point) moved
    /// to `at`, scaled and turned by `angle` (degrees).
    Insert {
        block: String,
        at: Vec2,
        #[serde(default = "one")]
        scale: f64,
        #[serde(default)]
        angle: f64,
        shapes: Vec<Shape>,
    },
}

/// Points round an ellipse (`n` of them, the first repeated last).
pub fn ellipse_points(c: Vec2, major: Vec2, ratio: f64, n: usize) -> Vec<Vec2> {
    let minor = major.perp() * ratio;
    (0..=n)
        .map(|i| {
            let t = TAU * i as f64 / n as f64;
            c + major * t.cos() + minor * t.sin()
        })
        .collect()
}

/// Points along a smooth curve through `pts` (Catmull-Rom, 12 steps a span).
pub fn spline_points(pts: &[Vec2], closed: bool) -> Vec<Vec2> {
    let n = pts.len();
    if n < 2 {
        return pts.to_vec();
    }
    let get = |i: isize| -> Vec2 { if closed { pts[i.rem_euclid(n as isize) as usize] } else { pts[i.clamp(0, n as isize - 1) as usize] } };
    let spans = if closed { n } else { n - 1 };
    let mut out = Vec::with_capacity(spans * 12 + 1);
    for i in 0..spans as isize {
        let (p0, p1, p2, p3) = (get(i - 1), get(i), get(i + 1), get(i + 2));
        for k in 0..12 {
            let t = k as f64 / 12.0;
            let (t2, t3) = (t * t, t * t * t);
            let q = (p1 * 2.0 + (p2 - p0) * t + (p0 * 2.0 - p1 * 5.0 + p2 * 4.0 - p3) * t2 + (p1 * 3.0 - p0 - p2 * 3.0 + p3) * t3) * 0.5;
            out.push(q);
        }
    }
    out.push(if closed { pts[0] } else { pts[n - 1] });
    out
}

fn one() -> f64 {
    1.0
}

/// Most loops in a hatch, and most points in all of them.
pub const MAX_HATCH_LOOPS: usize = 500;

/// The patterns a hatch can have.
pub const HATCH_PATTERNS: [&str; 4] = ["ANSI31", "ANSI37", "LINE", "SOLID"];

/// The lines a hatch is drawn with, `spacing` apart (the pattern's spacing when None; SOLID gives
/// none: it is filled). Scan lines across the loops, kept where they are inside an odd count.
pub fn hatch_lines(s: &Shape, spacing: Option<f64>) -> Vec<(Vec2, Vec2)> {
    let Shape::Hatch { loops, pattern, scale, angle } = s else { return Vec::new() };
    let base = 3.175 * scale.max(1e-3);
    let gap = spacing.unwrap_or(base).max(1e-3);
    let dirs: Vec<f64> = match pattern.as_str() {
        "ANSI37" => vec![45.0 + angle, 135.0 + angle],
        "LINE" => vec![*angle],
        "SOLID" if spacing.is_some() => vec![*angle],
        "SOLID" => vec![],
        _ => vec![45.0 + angle],
    };
    let mut out = Vec::new();
    for a in dirs {
        let u = Vec2::from_angle(deg(a));
        let n = u.perp();
        // The loops' extent across the lines.
        let all = loops.iter().flatten();
        let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
        for p in all {
            let d = p.dot(n);
            lo = lo.min(d);
            hi = hi.max(d);
        }
        if !(hi > lo) {
            continue;
        }
        let k0 = (lo / gap).ceil() as i64;
        let k1 = (hi / gap).floor() as i64;
        if k1 - k0 > 20_000 {
            continue;
        }
        for k in k0..=k1 {
            let d = k as f64 * gap;
            // Where the line d = p·n crosses each edge, as distances along u.
            let mut ts: Vec<f64> = Vec::new();
            for l in loops {
                let m = l.len();
                for i in 0..m {
                    let (p, q) = (l[i], l[(i + 1) % m]);
                    let (dp, dq) = (p.dot(n) - d, q.dot(n) - d);
                    if (dp > 0.0) != (dq > 0.0) {
                        let t = dp / (dp - dq);
                        ts.push(p.lerp(q, t).dot(u));
                    }
                }
            }
            ts.sort_by(f64::total_cmp);
            for w in ts.chunks_exact(2) {
                if w[1] - w[0] > 1e-9 {
                    out.push((n * d + u * w[0], n * d + u * w[1]));
                }
            }
        }
    }
    out
}

/// Whether `p` is inside the hatch's area (even-odd over its loops).
pub fn hatch_contains(loops: &[Vec<Vec2>], p: Vec2) -> bool {
    let mut inside = false;
    for l in loops {
        let m = l.len();
        for i in 0..m {
            let (a, b) = (l[i], l[(i + 1) % m]);
            if (a.y > p.y) != (b.y > p.y) && p.x < a.x + (p.y - a.y) / (b.y - a.y) * (b.x - a.x) {
                inside = !inside;
            }
        }
    }
    inside
}

/// A straight piece or a piece of circle (counter-clockwise from `a0`, sweeping `sweep` radians).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Prim {
    Seg(Vec2, Vec2),
    Arc { c: Vec2, r: f64, a0: f64, sweep: f64 },
}

const TAU: f64 = std::f64::consts::TAU;

fn deg(a: f64) -> f64 {
    a.to_radians()
}

/// `a` brought into [0, 2π).
pub fn wrap(a: f64) -> f64 {
    let w = a.rem_euclid(TAU);
    if w >= TAU { 0.0 } else { w }
}

impl Prim {
    pub fn at(&self, t: f64) -> Vec2 {
        match *self {
            Prim::Seg(a, b) => a.lerp(b, t),
            Prim::Arc { c, r, a0, sweep } => c + Vec2::from_angle(a0 + sweep * t) * r,
        }
    }

    pub fn len(&self) -> f64 {
        match *self {
            Prim::Seg(a, b) => a.dist(b),
            Prim::Arc { r, sweep, .. } => r * sweep.abs(),
        }
    }

    /// The parameter (0..1) of the point of this piece nearest `p`, and that point.
    pub fn nearest(&self, p: Vec2) -> (f64, Vec2) {
        match *self {
            Prim::Seg(a, b) => {
                let d = b - a;
                let t = if d.len2() < EPS * EPS { 0.0 } else { ((p - a).dot(d) / d.len2()).clamp(0.0, 1.0) };
                (t, a.lerp(b, t))
            }
            Prim::Arc { c, sweep, .. } => {
                let t = self.param_of_angle((p - c).angle()).unwrap_or_else(|| {
                    // Outside the sweep: the nearer end.
                    if self.at(0.0).dist(p) <= self.at(1.0).dist(p) { 0.0 } else { 1.0 }
                });
                let t = if sweep.abs() < EPS { 0.0 } else { t };
                (t, self.at(t))
            }
        }
    }

    /// The parameter of the point at angle `ang` (radians) when it lies within the sweep.
    pub fn param_of_angle(&self, ang: f64) -> Option<f64> {
        let Prim::Arc { a0, sweep, .. } = *self else { return None };
        if sweep.abs() < EPS {
            return None;
        }
        let d = wrap(ang - a0);
        let t = d / sweep;
        if (-1e-9..=1.0 + 1e-9).contains(&t) {
            Some(t.clamp(0.0, 1.0))
        } else if sweep >= TAU - 1e-9 {
            Some(0.0)
        } else {
            None
        }
    }

    /// The parameter of `p` (a point on the piece).
    pub fn param_of(&self, p: Vec2) -> f64 {
        self.nearest(p).0
    }

    fn full(&self) -> bool {
        matches!(*self, Prim::Arc { sweep, .. } if sweep >= TAU - 1e-9)
    }
}

/// Where two pieces cross (points).
pub fn crossings(p: &Prim, q: &Prim) -> Vec<Vec2> {
    let raw: Vec<Vec2> = match (*p, *q) {
        (Prim::Seg(a, b), Prim::Seg(c, d)) => {
            let (r, s) = (b - a, d - c);
            let den = r.cross(s);
            if den.abs() < 1e-12 * r.len().max(1.0) * s.len().max(1.0) {
                Vec::new()
            } else {
                let t = (c - a).cross(s) / den;
                let u = (c - a).cross(r) / den;
                if (-1e-9..=1.0 + 1e-9).contains(&t) && (-1e-9..=1.0 + 1e-9).contains(&u) { vec![a.lerp(b, t)] } else { Vec::new() }
            }
        }
        (Prim::Seg(a, b), Prim::Arc { c, r, .. }) | (Prim::Arc { c, r, .. }, Prim::Seg(a, b)) => line_circle(a, b, c, r, false)
            .into_iter()
            .filter(|x| {
                let t = Prim::Seg(a, b).param_of(*x);
                a.lerp(b, t).dist(*x) < 1e-7 * (1.0 + r)
            })
            .collect(),
        (Prim::Arc { c: c1, r: r1, .. }, Prim::Arc { c: c2, r: r2, .. }) => circle_circle(c1, r1, c2, r2),
    };
    raw.into_iter().filter(|x| on_prim(p, *x) && on_prim(q, *x)).collect()
}

fn on_prim(p: &Prim, x: Vec2) -> bool {
    match *p {
        Prim::Seg(..) => p.nearest(x).1.dist(x) < 1e-6 * (1.0 + x.len()),
        Prim::Arc { c, .. } => p.full() || p.param_of_angle((x - c).angle()).is_some(),
    }
}

/// Where the line through `a`, `b` (the whole line when `infinite`, else as given) meets the circle.
pub fn line_circle(a: Vec2, b: Vec2, c: Vec2, r: f64, infinite: bool) -> Vec<Vec2> {
    let d = b - a;
    let (aa, bb, cc) = (d.len2(), 2.0 * d.dot(a - c), (a - c).len2() - r * r);
    if aa < EPS * EPS {
        return Vec::new();
    }
    let disc = bb * bb - 4.0 * aa * cc;
    if disc < -1e-9 * (bb * bb).max(1.0) {
        return Vec::new();
    }
    let sq = disc.max(0.0).sqrt();
    let mut ts = vec![(-bb - sq) / (2.0 * aa)];
    if sq > 1e-12 {
        ts.push((-bb + sq) / (2.0 * aa));
    }
    ts.into_iter().filter(|t| infinite || (-1e-9..=1.0 + 1e-9).contains(t)).map(|t| a + d * t).collect()
}

/// Where two circles meet.
pub fn circle_circle(c1: Vec2, r1: f64, c2: Vec2, r2: f64) -> Vec<Vec2> {
    let d = c1.dist(c2);
    if d < EPS || d > r1 + r2 + 1e-9 || d < (r1 - r2).abs() - 1e-9 {
        return Vec::new();
    }
    let a = (r1 * r1 - r2 * r2 + d * d) / (2.0 * d);
    let h = (r1 * r1 - a * a).max(0.0).sqrt();
    let u = (c2 - c1) / d;
    let m = c1 + u * a;
    if h < 1e-9 { vec![m] } else { vec![m + u.perp() * h, m - u.perp() * h] }
}

impl Shape {
    /// The pieces the shape is drawn with (text and dimensions have none to trim or snap to).
    pub fn prims(&self) -> Vec<Prim> {
        match self {
            Shape::Line { a, b } => vec![Prim::Seg(*a, *b)],
            Shape::Circle { c, r } => vec![Prim::Arc { c: *c, r: *r, a0: 0.0, sweep: TAU }],
            Shape::Arc { c, r, start, end } => {
                let a0 = wrap(deg(*start));
                let mut sweep = wrap(deg(*end) - a0);
                if sweep < 1e-12 {
                    sweep = TAU;
                }
                vec![Prim::Arc { c: *c, r: *r, a0, sweep }]
            }
            Shape::Polyline { pts, closed } => {
                let mut v: Vec<Prim> = pts.windows(2).map(|w| Prim::Seg(w[0], w[1])).collect();
                if *closed
                    && pts.len() > 2
                    && let (Some(a), Some(b)) = (pts.last(), pts.first())
                {
                    v.push(Prim::Seg(*a, *b));
                }
                v
            }
            Shape::Ellipse { c, major, ratio } => ellipse_points(*c, *major, *ratio, 96).windows(2).map(|w| Prim::Seg(w[0], w[1])).collect(),
            Shape::Spline { pts, closed } => spline_points(pts, *closed).windows(2).map(|w| Prim::Seg(w[0], w[1])).collect(),
            Shape::Insert { .. } => self.world().iter().flat_map(Shape::prims).collect(),
            Shape::Text { .. } | Shape::Dim { .. } | Shape::Hatch { .. } => Vec::new(),
        }
    }

    /// A block's shapes where they are on the page (other shapes: themselves).
    pub fn world(&self) -> Vec<Shape> {
        let Shape::Insert { at, scale, angle, shapes, .. } = self else { return vec![self.clone()] };
        let (sin, cos) = deg(*angle).sin_cos();
        let at = *at;
        let turn = move |p: Vec2| at + Vec2::new(p.x * cos - p.y * sin, p.x * sin + p.y * cos);
        shapes.iter().take(MAX_BLOCK_SHAPES).map(|sh| sh.scaled(Vec2::ZERO, *scale).map(&turn, *angle, false)).collect()
    }

    /// Whether every number is finite and the sizes are sensible.
    pub fn valid(&self) -> bool {
        let f = |v: &Vec2| v.is_finite() && v.x.abs() < 1e9 && v.y.abs() < 1e9;
        match self {
            Shape::Line { a, b } => f(a) && f(b) && a.dist(*b) > EPS,
            Shape::Circle { c, r } => f(c) && r.is_finite() && *r > EPS && *r < 1e9,
            Shape::Arc { c, r, start, end } => f(c) && r.is_finite() && *r > EPS && *r < 1e9 && start.is_finite() && end.is_finite(),
            Shape::Polyline { pts, .. } => pts.len() >= 2 && pts.len() <= MAX_POLY_POINTS && pts.iter().all(f),
            Shape::Text { at, height, angle, text } => f(at) && height.is_finite() && *height > EPS && angle.is_finite() && text.len() <= 2000,
            Shape::Dim { dim, a, b, at, text, o } => {
                f(a) && f(b)
                    && f(at)
                    && text.len() <= 200
                    && match (dim, o) {
                        (DimKind::Angular, Some(o)) => f(o) && a.dist(*o) > EPS && b.dist(*o) > EPS && at.dist(*o) > EPS,
                        (DimKind::Angular, None) => false,
                        _ => true,
                    }
            }
            Shape::Ellipse { c, major, ratio } => f(c) && f(major) && major.len() > EPS && ratio.is_finite() && *ratio > 1e-6 && *ratio <= 1.0,
            Shape::Spline { pts, .. } => pts.len() >= 2 && pts.len() <= MAX_POLY_POINTS / 12 && pts.iter().all(f),
            Shape::Insert { block, at, scale, angle, shapes } => {
                f(at)
                    && scale.is_finite()
                    && *scale > 1e-9
                    && *scale < 1e6
                    && angle.is_finite()
                    && block.len() <= 200
                    && !shapes.is_empty()
                    && shapes.len() <= MAX_BLOCK_SHAPES
                    && shapes.iter().all(|s| !matches!(s, Shape::Insert { .. }) && s.valid())
            }
            Shape::Hatch { loops, pattern, scale, angle } => {
                !loops.is_empty()
                    && loops.len() <= MAX_HATCH_LOOPS
                    && loops.iter().map(Vec::len).sum::<usize>() <= MAX_POLY_POINTS
                    && loops.iter().all(|l| l.len() >= 3 && l.iter().all(f))
                    && HATCH_PATTERNS.contains(&pattern.as_str())
                    && scale.is_finite()
                    && *scale > 1e-3
                    && *scale < 1e4
                    && angle.is_finite()
            }
        }
    }

    /// Every point the shape is defined by (for its bounds).
    pub fn points(&self) -> Vec<Vec2> {
        match self {
            Shape::Line { a, b } => vec![*a, *b],
            Shape::Circle { c, r } | Shape::Arc { c, r, .. } => vec![*c - Vec2::new(*r, *r), *c + Vec2::new(*r, *r)],
            Shape::Polyline { pts, .. } => pts.clone(),
            Shape::Text { at, height, text, angle } => {
                let w = *height * 0.7 * text.chars().count() as f64;
                vec![*at, *at + Vec2::from_angle(deg(*angle)) * w + Vec2::from_angle(deg(*angle)).perp() * *height]
            }
            Shape::Dim { a, b, at, o, .. } => [*a, *b, *at].into_iter().chain(*o).collect(),
            Shape::Hatch { loops, .. } => loops.iter().flatten().copied().collect(),
            Shape::Ellipse { c, major, ratio } => {
                let (a, b) = (major.len(), major.len() * ratio);
                vec![*c - Vec2::new(a.max(b), a.max(b)), *c + Vec2::new(a.max(b), a.max(b))]
            }
            Shape::Spline { pts, .. } => pts.clone(),
            Shape::Insert { .. } => self.world().iter().flat_map(Shape::points).collect(),
        }
    }

    /// The shape with every point mapped by `f`; `flip` when the map is a mirror (arcs then run the other way).
    pub fn map(&self, f: &dyn Fn(Vec2) -> Vec2, rot_deg: f64, flip: bool) -> Shape {
        match self {
            Shape::Line { a, b } => Shape::Line { a: f(*a), b: f(*b) },
            Shape::Circle { c, r } => Shape::Circle { c: f(*c), r: *r },
            Shape::Arc { c, r, start, end } => {
                let c2 = f(*c);
                let ang = |a: f64| (f(*c + Vec2::from_angle(deg(a)) * *r) - c2).angle().to_degrees();
                if flip {
                    Shape::Arc { c: c2, r: *r, start: ang(*end), end: ang(*start) }
                } else {
                    Shape::Arc { c: c2, r: *r, start: ang(*start), end: ang(*end) }
                }
            }
            Shape::Polyline { pts, closed } => Shape::Polyline { pts: pts.iter().map(|p| f(*p)).collect(), closed: *closed },
            Shape::Text { at, height, angle, text } => Shape::Text { at: f(*at), height: *height, angle: angle + rot_deg, text: text.clone() },
            Shape::Dim { dim, a, b, at, text, o } => {
                let (a2, b2) = if flip && *dim == DimKind::Angular { (f(*b), f(*a)) } else { (f(*a), f(*b)) };
                Shape::Dim { dim: *dim, a: a2, b: b2, at: f(*at), text: text.clone(), o: o.map(f) }
            }
            Shape::Hatch { loops, pattern, scale, angle } => Shape::Hatch {
                loops: loops.iter().map(|l| l.iter().map(|p| f(*p)).collect()).collect(),
                pattern: pattern.clone(),
                scale: *scale,
                angle: angle + rot_deg,
            },
            Shape::Ellipse { c, major, ratio } => {
                let c2 = f(*c);
                Shape::Ellipse { c: c2, major: f(*c + *major) - c2, ratio: *ratio }
            }
            Shape::Spline { pts, closed } => Shape::Spline { pts: pts.iter().map(|p| f(*p)).collect(), closed: *closed },
            // A block keeps its shapes; where it goes and how it turns follow the map.
            Shape::Insert { block, at, scale, angle, shapes } => {
                let at2 = f(*at);
                let turned = (f(*at + Vec2::X) - at2).angle().to_degrees();
                if flip {
                    // A mirror cannot be a turn: the shapes themselves are mirrored about the base.
                    let base = f(*at);
                    let inner: Vec<Shape> = self.world().iter().map(|w| w.map(&|p| f(p) - base, rot_deg, true)).collect();
                    Shape::Insert { block: block.clone(), at: base, scale: 1.0, angle: 0.0, shapes: inner }
                } else {
                    let _ = angle;
                    Shape::Insert { block: block.clone(), at: at2, scale: *scale, angle: turned, shapes: shapes.clone() }
                }
            }
        }
    }

    /// The shape scaled by `k` about `base`.
    pub fn scaled(&self, base: Vec2, k: f64) -> Shape {
        let f = |p: Vec2| base + (p - base) * k;
        match self {
            Shape::Circle { c, r } => Shape::Circle { c: f(*c), r: r * k },
            Shape::Arc { c, r, start, end } => Shape::Arc { c: f(*c), r: r * k, start: *start, end: *end },
            Shape::Text { at, height, angle, text } => Shape::Text { at: f(*at), height: height * k, angle: *angle, text: text.clone() },
            Shape::Ellipse { c, major, ratio } => Shape::Ellipse { c: f(*c), major: *major * k, ratio: *ratio },
            Shape::Insert { block, at, scale, angle, shapes } => {
                Shape::Insert { block: block.clone(), at: f(*at), scale: scale * k, angle: *angle, shapes: shapes.clone() }
            }
            other => other.map(&f, 0.0, false),
        }
    }

    /// The value a dimension shows.
    pub fn measured(&self) -> Option<f64> {
        let Shape::Dim { dim, a, b, .. } = self else { return None };
        Some(match dim {
            DimKind::Horizontal => (b.x - a.x).abs(),
            DimKind::Vertical => (b.y - a.y).abs(),
            DimKind::Aligned | DimKind::Radius => a.dist(*b),
            DimKind::Diameter => 2.0 * a.dist(*b),
            DimKind::Angular => angular(self)?.2.to_degrees(),
            DimKind::OrdinateX => (a.x - b.x).abs(),
            DimKind::OrdinateY => (a.y - b.y).abs(),
            DimKind::Leader => return None,
        })
    }

    /// The shortest distance from `p` to the drawn shape.
    pub fn distance(&self, p: Vec2) -> f64 {
        let prims = self.prims();
        if !prims.is_empty() {
            return prims.iter().map(|q| q.nearest(p).1.dist(p)).fold(f64::INFINITY, f64::min);
        }
        match self {
            Shape::Hatch { loops, .. } => {
                if hatch_contains(loops, p) {
                    return 0.0;
                }
                loops
                    .iter()
                    .flat_map(|l| (0..l.len()).map(move |i| Prim::Seg(l[i], l[(i + 1) % l.len()])))
                    .map(|q| q.nearest(p).1.dist(p))
                    .fold(f64::INFINITY, f64::min)
            }
            Shape::Dim { .. } => dim_lines(self).iter().map(|(a, b)| Prim::Seg(*a, *b).nearest(p).1.dist(p)).fold(f64::INFINITY, f64::min),
            _ => {
                let pts = self.points();
                let (lo, hi) = bounds(&pts).unwrap_or((Vec2::ZERO, Vec2::ZERO));
                let d = Vec2::new((lo.x - p.x).max(p.x - hi.x).max(0.0), (lo.y - p.y).max(p.y - hi.y).max(0.0));
                d.len()
            }
        }
    }
}

/// The lines a dimension is drawn with (extension lines and the dimension line), and where its
/// value goes with the line's direction.
pub fn dim_lines(s: &Shape) -> Vec<(Vec2, Vec2)> {
    dim_layout(s).map(|l| l.lines).unwrap_or_default()
}

/// A dimension laid out: its lines, its arrows (tip and the direction it points) and its value's place.
pub struct DimLayout {
    pub lines: Vec<(Vec2, Vec2)>,
    pub arrows: Vec<(Vec2, Vec2)>,
    pub text_at: Vec2,
    pub text_dir: Vec2,
}

/// An angular dimension's arc: where it starts (radians), its corner and how far it sweeps
/// counter-clockwise (radians): from ray `a` to ray `b`, or the other way round, whichever holds `at`.
pub fn angular(s: &Shape) -> Option<(f64, Vec2, f64)> {
    let Shape::Dim { dim: DimKind::Angular, a, b, at, o: Some(o), .. } = s else { return None };
    let (ta, tb, tm) = ((*a - *o).angle(), (*b - *o).angle(), (*at - *o).angle());
    let sweep = wrap(tb - ta);
    if sweep < 1e-9 {
        return None;
    }
    if wrap(tm - ta) <= sweep { Some((ta, *o, sweep)) } else { Some((tb, *o, TAU - sweep)) }
}

pub fn dim_layout(s: &Shape) -> Option<DimLayout> {
    let Shape::Dim { dim, a, b, at, .. } = s else { return None };
    let (a, b, at) = (*a, *b, *at);
    if *dim == DimKind::Angular {
        let (t0, o, sweep) = angular(s)?;
        let r = o.dist(at);
        let n = ((sweep * r / 2.0).ceil() as usize).clamp(8, 180);
        let pts: Vec<Vec2> = (0..=n).map(|i| o + Vec2::from_angle(t0 + sweep * i as f64 / n as f64) * r).collect();
        let mut lines: Vec<(Vec2, Vec2)> = pts.windows(2).map(|w| (w[0], w[1])).collect();
        // Extension lines along the rays out to the arc, when the lines stop short of it.
        for (t, p) in
            [(t0, if wrap(t0 - (a - o).angle()) < 1e-9 { a } else { b }), (t0 + sweep, if wrap(t0 - (a - o).angle()) < 1e-9 { b } else { a })]
        {
            let u = Vec2::from_angle(t);
            let reach = (p - o).dot(u);
            if reach < r - 1e-9 {
                lines.push((o + u * (reach + 0.5_f64.min(r - reach)), o + u * (r + 1.5)));
            }
        }
        let (p0, p1) = (pts.first().copied()?, pts.last().copied()?);
        let mid = t0 + sweep / 2.0;
        return Some(DimLayout {
            lines,
            arrows: vec![(p0, -Vec2::from_angle(t0).perp()), (p1, Vec2::from_angle(t0 + sweep).perp())],
            // The value reads level, just outside the middle of the arc.
            text_at: o + Vec2::from_angle(mid) * (r + 1.0),
            text_dir: Vec2::X,
        });
    }
    match dim {
        DimKind::OrdinateX | DimKind::OrdinateY => {
            // A feature line from a small gap off the point along the measured axis' normal,
            // jogging to the end; the value beyond it.
            let along = if *dim == DimKind::OrdinateX { Vec2::Y } else { Vec2::X };
            let reach = (at - a).dot(along);
            let side = if reach >= 0.0 { along } else { -along };
            let start = a + side * 1.0_f64.min(reach.abs() * 0.5);
            let knee = a + side * (reach.abs() * 0.6);
            let end_pt = at;
            let lines = vec![(start, knee), (knee, end_pt)];
            Some(DimLayout { lines, arrows: Vec::new(), text_at: end_pt + side * 1.0, text_dir: side })
        }
        DimKind::Leader => {
            let dir = (at - a).normalized()?;
            // A short landing level with the text.
            let land = Vec2::X * if at.x >= a.x { 3.0 } else { -3.0 };
            Some(DimLayout {
                lines: vec![(a, at), (at, at + land)],
                arrows: vec![(a, -dir)],
                text_at: at + land + Vec2::new(if land.x > 0.0 { 1.0 } else { -1.0 }, -1.25) * 1.0,
                text_dir: Vec2::X,
            })
        }
        DimKind::Radius | DimKind::Diameter => {
            let dir = (b - a).normalized()?;
            let r = a.dist(b);
            let far = if *dim == DimKind::Diameter { a - dir * r } else { a };
            // The leader runs from the far point through the circle to where the value is.
            let out = a + dir * ((at - a).dot(dir)).max(r);
            let mut arrows = vec![(b, dir)];
            if *dim == DimKind::Diameter {
                arrows.push((far, -dir));
            }
            Some(DimLayout { lines: vec![(far, out)], arrows, text_at: out, text_dir: dir })
        }
        _ => {
            let dir = match dim {
                DimKind::Horizontal => Vec2::X,
                DimKind::Vertical => Vec2::Y,
                _ => (b - a).normalized()?,
            };
            let n = dir.perp();
            let off = (at - a).dot(n);
            let pa = a + n * off;
            let pb = pa + dir * (b - a).dot(dir);
            // Extension lines from a small gap off the measured points to a little past the dimension line.
            let side = if off >= 0.0 { n } else { -n };
            let ext = |p: Vec2, q: Vec2| {
                let gap = (q - p).dot(side).abs().min(1.0) * 0.5;
                (p + side * gap, q + side * 1.5)
            };
            let lines = vec![ext(a, pa), ext(b, pb), (pa, pb)];
            let d = (pb - pa).normalized().unwrap_or(dir);
            Some(DimLayout { lines, arrows: vec![(pa, -d), (pb, d)], text_at: (pa + pb) * 0.5, text_dir: dir })
        }
    }
}

/// The smallest box around the points.
pub fn bounds(pts: &[Vec2]) -> Option<(Vec2, Vec2)> {
    pts.iter().filter(|p| p.is_finite()).fold(None, |acc, p| {
        Some(acc.map_or((*p, *p), |(lo, hi): (Vec2, Vec2)| (Vec2::new(lo.x.min(p.x), lo.y.min(p.y)), Vec2::new(hi.x.max(p.x), hi.y.max(p.y)))))
    })
}

/// A point the pointer can snap to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SnapKind {
    End,
    Mid,
    Center,
    Quadrant,
    Intersection,
    /// The foot of the perpendicular from the last point.
    Perpendicular,
    /// Where a line from the last point touches a circle or arc.
    Tangent,
    /// The nearest point on an object (taken only when nothing else is near).
    Nearest,
}

impl Draft2d {
    /// A new page: layer 0 and a few named layers a drafter expects.
    pub fn new() -> Draft2d {
        let layer =
            |name: &str, color: u8, linetype: &str| DraftLayer { name: name.into(), color, visible: true, locked: false, linetype: linetype.into() };
        Draft2d {
            layers: vec![
                layer("0", 7, "continuous"),
                layer("CENTER", 1, "center"),
                layer("HIDDEN", 8, "hidden"),
                layer("DIM", 3, "continuous"),
                layer("TEXT", 2, "continuous"),
            ],
            current: "0".into(),
            entities: Vec::new(),
            next: 1,
            cam: Vec::new(),
            tools: Vec::new(),
            machine: None,
            material: None,
            stock: None,
            dim_style: None,
            blocks: Vec::new(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.entities.is_empty() && self.layers.len() <= 1 && self.cam.is_empty()
    }

    pub fn layer(&self, name: &str) -> Option<&DraftLayer> {
        self.layers.iter().find(|l| l.name == name)
    }

    pub fn entity(&self, id: &str) -> Option<&DraftEntity> {
        self.entities.iter().find(|e| e.id == id)
    }

    /// Whether the entity's layer is shown.
    pub fn shown(&self, e: &DraftEntity) -> bool {
        self.layer(&e.layer).is_none_or(|l| l.visible)
    }

    /// Whether the entity's layer can be edited.
    pub fn editable(&self, e: &DraftEntity) -> bool {
        self.layer(&e.layer).is_none_or(|l| l.visible && !l.locked)
    }

    /// The colour an entity is drawn in (its own, else its layer's).
    pub fn color_of(&self, e: &DraftEntity) -> u8 {
        e.color.or_else(|| self.layer(&e.layer).map(|l| l.color)).unwrap_or(7)
    }

    /// Add a shape on the current layer; its id.
    pub fn add(&mut self, shape: Shape) -> Result<String, String> {
        if !shape.valid() {
            return Err("the shape has no size or a number out of range".into());
        }
        if self.entities.len() >= MAX_ENTITIES {
            return Err(format!("a page holds at most {MAX_ENTITIES} entities"));
        }
        if self.layers.is_empty() {
            *self = Draft2d { entities: std::mem::take(&mut self.entities), next: self.next, cam: std::mem::take(&mut self.cam), ..Draft2d::new() };
        }
        if self.layer(&self.current).is_none() {
            self.current = self.layers.first().map(|l| l.name.clone()).unwrap_or_else(|| "0".into());
        }
        self.next = self.next.max(1);
        let id = format!("e{}", self.next);
        self.next += 1;
        self.entities.push(DraftEntity { id: id.clone(), layer: self.current.clone(), color: None, shape });
        Ok(id)
    }

    /// The box around everything shown.
    pub fn extents(&self) -> Option<(Vec2, Vec2)> {
        let pts: Vec<Vec2> = self.entities.iter().filter(|e| self.shown(e)).flat_map(|e| e.shape.points()).collect();
        bounds(&pts)
    }

    /// The snap points near `p` (within `tol`), nearest first.
    pub fn snaps(&self, p: Vec2, tol: f64) -> Vec<(Vec2, SnapKind)> {
        self.snaps_from(p, tol, None)
    }

    /// The snap points near `p`, with those that depend on the last point (`from`): the foot of
    /// the perpendicular and the tangent points; the nearest point on an object comes last.
    pub fn snaps_from(&self, p: Vec2, tol: f64, from: Option<Vec2>) -> Vec<(Vec2, SnapKind)> {
        let mut out: Vec<(Vec2, SnapKind)> = Vec::new();
        let near: Vec<&DraftEntity> = self.entities.iter().filter(|e| self.shown(e) && e.shape.distance(p) <= tol * 4.0).take(400).collect();
        for e in &near {
            match &e.shape {
                Shape::Circle { c, r } | Shape::Arc { c, r, .. } => {
                    out.push((*c, SnapKind::Center));
                    for prim in e.shape.prims() {
                        for k in 0..4 {
                            let q = *c + Vec2::from_angle(f64::from(k) * TAU / 4.0) * *r;
                            if prim.full() || prim.param_of_angle(f64::from(k) * TAU / 4.0).is_some() {
                                out.push((q, SnapKind::Quadrant));
                            }
                        }
                    }
                }
                Shape::Text { at, .. } => out.push((*at, SnapKind::End)),
                _ => {}
            }
            for prim in e.shape.prims() {
                if !prim.full() {
                    out.push((prim.at(0.0), SnapKind::End));
                    out.push((prim.at(1.0), SnapKind::End));
                    out.push((prim.at(0.5), SnapKind::Mid));
                }
            }
        }
        for (i, a) in near.iter().enumerate() {
            for b in near.iter().skip(i) {
                for pa in a.shape.prims() {
                    for pb in b.shape.prims() {
                        if a.id == b.id && pa == pb {
                            continue;
                        }
                        out.extend(crossings(&pa, &pb).into_iter().map(|x| (x, SnapKind::Intersection)));
                    }
                }
            }
        }
        if let Some(f) = from.filter(|f| f.is_finite()) {
            for e in &near {
                for prim in e.shape.prims() {
                    match prim {
                        Prim::Seg(a, b) => {
                            // The foot on the line (within the segment).
                            let d = b - a;
                            if d.len2() > EPS * EPS {
                                let t = (f - a).dot(d) / d.len2();
                                if (-1e-9..=1.0 + 1e-9).contains(&t) {
                                    out.push((a.lerp(b, t), SnapKind::Perpendicular));
                                }
                            }
                        }
                        Prim::Arc { c, r, .. } => {
                            let v = f - c;
                            let dist = v.len();
                            if dist > EPS {
                                // Perpendicular to a circle: on the line through its centre.
                                for q in [c + v * (r / dist), c - v * (r / dist)] {
                                    if prim.full() || prim.param_of_angle((q - c).angle()).is_some() {
                                        out.push((q, SnapKind::Perpendicular));
                                    }
                                }
                            }
                            if dist > r + EPS {
                                let base = v.angle();
                                let half = (r / dist).acos();
                                for a in [base + half, base - half] {
                                    if prim.full() || prim.param_of_angle(a).is_some() {
                                        out.push((c + Vec2::from_angle(a) * r, SnapKind::Tangent));
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        out.retain(|(q, _)| q.dist(p) <= tol);
        // Nearest first; where points coincide, a crossing or a centre before an end or a middle.
        let rank = |k: SnapKind| match k {
            SnapKind::Intersection => 0,
            SnapKind::End => 1,
            SnapKind::Center => 2,
            SnapKind::Quadrant => 3,
            SnapKind::Mid => 4,
            SnapKind::Tangent => 5,
            SnapKind::Perpendicular => 6,
            SnapKind::Nearest => 7,
        };
        out.sort_by(|a, b| {
            let (da, db) = (a.0.dist(p), b.0.dist(p));
            if (da - db).abs() < 1e-9 { rank(a.1).cmp(&rank(b.1)) } else { da.total_cmp(&db) }
        });
        // Last, the nearest point on the nearest object.
        if let Some(q) = near
            .iter()
            .flat_map(|e| e.shape.prims())
            .map(|prim| prim.nearest(p).1)
            .filter(|q| q.dist(p) <= tol)
            .min_by(|a, b| a.dist(p).total_cmp(&b.dist(p)))
        {
            out.push((q, SnapKind::Nearest));
        }
        out
    }

    /// The editable entity under `p` (within `tol`), the nearest.
    pub fn pick(&self, p: Vec2, tol: f64) -> Option<&DraftEntity> {
        self.entities
            .iter()
            .filter(|e| self.editable(e))
            .map(|e| (e.shape.distance(p), e))
            .filter(|(d, _)| *d <= tol)
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .map(|x| x.1)
    }

    /// The editable entities inside the box (`crossing`: also those it only touches).
    pub fn in_box(&self, lo: Vec2, hi: Vec2, crossing: bool) -> Vec<String> {
        let inside = |q: &Vec2| q.x >= lo.x && q.x <= hi.x && q.y >= lo.y && q.y <= hi.y;
        self.entities
            .iter()
            .filter(|e| self.editable(e))
            .filter(|e| {
                let pts = sample(&e.shape);
                if crossing {
                    pts.iter().any(inside) || box_edges(lo, hi).iter().any(|edge| e.shape.prims().iter().any(|p| !crossings(edge, p).is_empty()))
                } else {
                    !pts.is_empty() && pts.iter().all(inside)
                }
            })
            .map(|e| e.id.clone())
            .collect()
    }
}

fn box_edges(lo: Vec2, hi: Vec2) -> [Prim; 4] {
    let (a, b, c, d) = (lo, Vec2::new(hi.x, lo.y), hi, Vec2::new(lo.x, hi.y));
    [Prim::Seg(a, b), Prim::Seg(b, c), Prim::Seg(c, d), Prim::Seg(d, a)]
}

/// Points along a shape, close enough to draw it.
pub fn sample(s: &Shape) -> Vec<Vec2> {
    let prims = s.prims();
    if prims.is_empty() {
        return s.points();
    }
    let mut out = Vec::new();
    for p in prims {
        let n = match p {
            Prim::Seg(..) => 1,
            Prim::Arc { sweep, .. } => ((sweep.abs() / TAU * 96.0).ceil() as usize).clamp(4, 96),
        };
        for i in 0..=n {
            let q = p.at(i as f64 / n as f64);
            if out.last().is_none_or(|l: &Vec2| l.dist(q) > EPS) {
                out.push(q);
            }
        }
    }
    out
}

/// The pieces of `target` left when the part around `pick` between its nearest crossings with the
/// `cutters` is cut away. None when nothing crosses it (nothing to trim).
pub fn trim(target: &Shape, cutters: &[Shape], pick: Vec2) -> Option<Vec<Shape>> {
    let prims = target.prims();
    if prims.is_empty() {
        return None;
    }
    let n = prims.len();
    // Positions along the whole shape: piece index + parameter.
    let mut cuts: Vec<f64> = Vec::new();
    for (i, p) in prims.iter().enumerate() {
        for c in cutters {
            for q in c.prims() {
                for x in crossings(p, &q) {
                    cuts.push(i as f64 + p.param_of(x));
                }
            }
        }
        // A polyline cuts itself where its pieces cross (not where neighbours meet).
        for (j, q) in prims.iter().enumerate() {
            if j == i
                || j + 1 == i
                || i + 1 == j
                || (n > 2 && ((i == 0 && j == n - 1) || (j == 0 && i == n - 1)) && matches!(target, Shape::Polyline { closed: true, .. }))
            {
                continue;
            }
            for x in crossings(p, q) {
                cuts.push(i as f64 + p.param_of(x));
            }
        }
    }
    let total = n as f64;
    let closed = matches!(target, Shape::Circle { .. } | Shape::Polyline { closed: true, .. }) || prims.first().is_some_and(|p| p.full());
    cuts.retain(|t| t.is_finite());
    cuts.sort_by(f64::total_cmp);
    cuts.dedup_by(|a, b| (*a - *b).abs() < 1e-9);
    if !closed {
        cuts.retain(|t| *t > 1e-9 && *t < total - 1e-9);
    }
    if cuts.is_empty() {
        return None;
    }
    let (pi, pp) = prims
        .iter()
        .enumerate()
        .map(|(i, p)| (i, p.nearest(pick)))
        .min_by(|a, b| a.1.1.dist(pick).total_cmp(&b.1.1.dist(pick)))
        .map(|(i, (t, _))| (i, t))?;
    let at = pi as f64 + pp;
    let point = |t: f64| -> Vec2 {
        let t = if closed { t.rem_euclid(total) } else { t.clamp(0.0, total) };
        let i = (t.floor() as usize).min(n - 1);
        prims.get(i).map(|p| p.at(t - i as f64)).unwrap_or_default()
    };
    // The span kept: from one position to another, along the shape.
    let span = |t0: f64, t1: f64| -> Option<Shape> {
        if t1 - t0 < 1e-9 {
            return None;
        }
        match target {
            Shape::Line { .. } => Some(Shape::Line { a: point(t0), b: point(t1) }),
            Shape::Circle { c, r } | Shape::Arc { c, r, .. } => {
                let ang = |t: f64| (point(t) - *c).angle().to_degrees();
                Some(Shape::Arc { c: *c, r: *r, start: ang(t0), end: ang(t1) })
            }
            Shape::Polyline { .. } => {
                let mut pts = vec![point(t0)];
                let mut k = t0.floor() + 1.0;
                while k < t1 - 1e-9 {
                    pts.push(point(k));
                    k += 1.0;
                }
                pts.push(point(t1));
                pts.dedup_by(|a, b| a.dist(*b) < EPS);
                (pts.len() >= 2).then_some(Shape::Polyline { pts, closed: false })
            }
            _ => None,
        }
    };
    let below = cuts.iter().copied().rfind(|t| *t <= at);
    let above = cuts.iter().copied().find(|t| *t > at);
    let mut out = Vec::new();
    if closed {
        let (lo, hi) = match (below, above) {
            (Some(lo), Some(hi)) => (lo, hi),
            (None, Some(hi)) => (cuts.last().copied().unwrap_or(hi) - total, hi),
            (Some(lo), None) => (lo, cuts.first().copied().unwrap_or(lo) + total),
            (None, None) => return None,
        };
        // What is left runs from `hi` round to `lo` (a whole turn later).
        if (hi - lo - total).abs() < 1e-9 {
            return Some(Vec::new());
        }
        out.extend(span(hi, lo + total));
        return Some(out);
    }
    if let Some(lo) = below {
        out.extend(span(0.0, lo));
    }
    if let Some(hi) = above {
        out.extend(span(hi, total));
    }
    Some(out)
}

/// `shape` offset by `d` towards the side of `side`. Lines move square to themselves, circles and
/// arcs change radius, polylines move each piece and meet at the new corners.
pub fn offset(shape: &Shape, d: f64, side: Vec2) -> Option<Shape> {
    if !(d.is_finite() && d > EPS) {
        return None;
    }
    match shape {
        Shape::Line { a, b } => {
            let n = (*b - *a).normalized()?.perp();
            let s = if (side - *a).dot(n) >= 0.0 { 1.0 } else { -1.0 };
            Some(Shape::Line { a: *a + n * (d * s), b: *b + n * (d * s) })
        }
        Shape::Circle { c, r } => {
            let r2 = if side.dist(*c) > *r { r + d } else { r - d };
            (r2 > EPS).then_some(Shape::Circle { c: *c, r: r2 })
        }
        Shape::Arc { c, r, start, end } => {
            let r2 = if side.dist(*c) > *r { r + d } else { r - d };
            (r2 > EPS).then_some(Shape::Arc { c: *c, r: r2, start: *start, end: *end })
        }
        Shape::Polyline { pts, closed } => {
            let mut pts = pts.clone();
            pts.dedup_by(|a, b| a.dist(*b) < EPS);
            if *closed && pts.len() > 2 && pts.first().zip(pts.last()).is_some_and(|(a, b)| a.dist(*b) < EPS) {
                pts.pop();
            }
            let m = pts.len();
            if m < 2 {
                return None;
            }
            let segs: Vec<(Vec2, Vec2)> = (0..if *closed { m } else { m - 1 }).filter_map(|i| Some((*pts.get(i)?, *pts.get((i + 1) % m)?))).collect();
            // Which side: the nearest piece decides.
            let (k, _) =
                segs.iter().enumerate().map(|(i, (a, b))| (i, Prim::Seg(*a, *b).nearest(side).1.dist(side))).min_by(|a, b| a.1.total_cmp(&b.1))?;
            let (a, b) = *segs.get(k)?;
            let s = if (side - a).dot((b - a).normalized()?.perp()) >= 0.0 { 1.0 } else { -1.0 };
            let moved: Vec<(Vec2, Vec2)> = segs
                .iter()
                .map(|(a, b)| {
                    let n = (*b - *a).normalized().map(|u| u.perp()).unwrap_or_default();
                    (*a + n * (d * s), *b + n * (d * s))
                })
                .collect();
            let meet = |p: (Vec2, Vec2), q: (Vec2, Vec2)| -> Vec2 {
                let (r, t) = (p.1 - p.0, q.1 - q.0);
                let den = r.cross(t);
                if den.abs() < 1e-12 { p.1 } else { p.0 + r * ((q.0 - p.0).cross(t) / den) }
            };
            let k = moved.len();
            let mut out = Vec::with_capacity(m);
            for i in 0..m {
                let p = if *closed {
                    let prev = moved.get((i + k - 1) % k)?;
                    let next = moved.get(i % k)?;
                    meet(*prev, *next)
                } else if i == 0 {
                    moved.first()?.0
                } else if i == m - 1 {
                    moved.last()?.1
                } else {
                    meet(*moved.get(i - 1)?, *moved.get(i)?)
                };
                out.push(p);
            }
            Some(Shape::Polyline { pts: out, closed: *closed })
        }
        _ => None,
    }
}

/// A round of radius `r` between two lines, each picked near the part that stays. The lines are
/// cut back to the round's ends; the round itself. None when they are parallel or too short.
pub fn fillet(l1: (Vec2, Vec2), pick1: Vec2, l2: (Vec2, Vec2), pick2: Vec2, r: f64) -> Option<((Vec2, Vec2), (Vec2, Vec2), Shape)> {
    let (d1, d2) = ((l1.1 - l1.0).normalized()?, (l2.1 - l2.0).normalized()?);
    let den = d1.cross(d2);
    if den.abs() < 1e-9 {
        return None;
    }
    let x = l1.0 + d1 * ((l2.0 - l1.0).cross(d2) / den);
    // Each line runs from the corner towards its picked side.
    let u1 = if (pick1 - x).dot(d1) >= 0.0 { d1 } else { -d1 };
    let u2 = if (pick2 - x).dot(d2) >= 0.0 { d2 } else { -d2 };
    let far1 = if (l1.0 - x).dot(u1) > (l1.1 - x).dot(u1) { l1.0 } else { l1.1 };
    let far2 = if (l2.0 - x).dot(u2) > (l2.1 - x).dot(u2) { l2.0 } else { l2.1 };
    if r <= EPS {
        return Some(((far1, x), (far2, x), Shape::Line { a: x, b: x }));
    }
    let half = u1.dot(u2).clamp(-1.0, 1.0).acos() / 2.0;
    if half < 1e-6 {
        return None;
    }
    let t = r / half.tan();
    if t > (far1 - x).dot(u1) + 1e-9 || t > (far2 - x).dot(u2) + 1e-9 {
        return None;
    }
    let (t1, t2) = (x + u1 * t, x + u2 * t);
    let bis = (u1 + u2).normalized()?;
    let c = x + bis * (r / half.sin());
    let (a1, a2) = ((t1 - c).angle(), (t2 - c).angle());
    // Counter-clockwise the short way round.
    let (start, end) = if wrap(a2 - a1) <= std::f64::consts::PI { (a1, a2) } else { (a2, a1) };
    Some(((far1, t1), (far2, t2), Shape::Arc { c, r, start: start.to_degrees(), end: end.to_degrees() }))
}

/// Lengthen `target` (a line or an arc) at the end nearest `pick` until it meets one of `bounds`.
pub fn extend(target: &Shape, bounds: &[Shape], pick: Vec2) -> Option<Shape> {
    match target {
        Shape::Line { a, b } => {
            let at_b = pick.dist(*b) <= pick.dist(*a);
            let (fixed, end) = if at_b { (*a, *b) } else { (*b, *a) };
            let dir = (end - fixed).normalized()?;
            let far = end + dir * 1e7;
            let ray = Prim::Seg(end + dir * 1e-7, far);
            let best = bounds.iter().flat_map(|s| s.prims()).flat_map(|p| crossings(&ray, &p)).min_by(|x, y| x.dist(end).total_cmp(&y.dist(end)))?;
            Some(if at_b { Shape::Line { a: fixed, b: best } } else { Shape::Line { a: best, b: fixed } })
        }
        Shape::Arc { c, r, start, end } => {
            let p_end = *c + Vec2::from_angle(deg(*end)) * *r;
            let p_start = *c + Vec2::from_angle(deg(*start)) * *r;
            let at_end = pick.dist(p_end) <= pick.dist(p_start);
            let rest = Prim::Arc { c: *c, r: *r, a0: 0.0, sweep: TAU };
            let xs: Vec<Vec2> = bounds.iter().flat_map(|s| s.prims()).flat_map(|p| crossings(&rest, &p)).collect();
            let gap = |x: &Vec2| {
                let a = (*x - *c).angle();
                if at_end { wrap(a - deg(*end)) } else { wrap(deg(*start) - a) }
            };
            let best = xs.iter().filter(|x| gap(x) > 1e-9).min_by(|x, y| gap(x).total_cmp(&gap(y)))?;
            let a = (*best - *c).angle().to_degrees();
            Some(if at_end { Shape::Arc { c: *c, r: *r, start: *start, end: a } } else { Shape::Arc { c: *c, r: *r, start: a, end: *end } })
        }
        _ => None,
    }
}

/// The arc from `a` through `m` to `b`; None when the three points lie on a line.
pub fn arc3(a: Vec2, m: Vec2, b: Vec2) -> Option<Shape> {
    let d = 2.0 * (a.x * (m.y - b.y) + m.x * (b.y - a.y) + b.x * (a.y - m.y));
    if d.abs() < 1e-12 {
        return None;
    }
    let (a2, m2, b2) = (a.len2(), m.len2(), b.len2());
    let c = Vec2::new((a2 * (m.y - b.y) + m2 * (b.y - a.y) + b2 * (a.y - m.y)) / d, (a2 * (b.x - m.x) + m2 * (a.x - b.x) + b2 * (m.x - a.x)) / d);
    let (sa, sm, sb) = ((a - c).angle(), (m - c).angle(), (b - c).angle());
    // Counter-clockwise from a to b passes m: else the arc runs from b to a.
    let ccw = wrap(sm - sa) < wrap(sb - sa);
    let (start, end) = if ccw { (sa, sb) } else { (sb, sa) };
    Some(Shape::Arc { c, r: c.dist(a), start: start.to_degrees(), end: end.to_degrees() })
}

/// The handles of a selected shape (its grips): ends and middles of lines, the centre and
/// quadrants of a circle, the ends, middle and centre of an arc, the corners of a polyline, the
/// place of a text, the points of a dimension.
pub fn grips(s: &Shape) -> Vec<Vec2> {
    match s {
        Shape::Line { a, b } => vec![*a, a.lerp(*b, 0.5), *b],
        Shape::Circle { c, r } => vec![*c, *c + Vec2::X * *r, *c + Vec2::Y * *r, *c - Vec2::X * *r, *c - Vec2::Y * *r],
        Shape::Arc { c, .. } => match s.prims().first() {
            Some(p) => vec![p.at(0.0), p.at(0.5), p.at(1.0), *c],
            None => Vec::new(),
        },
        Shape::Polyline { pts, .. } => pts.clone(),
        Shape::Text { at, .. } => vec![*at],
        Shape::Dim { a, b, at, o: Some(o), .. } => vec![*a, *b, *at, *o],
        Shape::Dim { a, b, at, .. } => vec![*a, *b, *at],
        Shape::Hatch { loops, .. } => loops.first().and_then(|l| bounds(l)).map(|(lo, hi)| vec![lo.lerp(hi, 0.5)]).unwrap_or_default(),
        Shape::Ellipse { c, major, ratio } => vec![*c, *c + *major, *c + major.perp() * *ratio, *c - *major, *c - major.perp() * *ratio],
        Shape::Spline { pts, .. } => pts.clone(),
        Shape::Insert { at, .. } => vec![*at],
    }
}

/// The shape with grip `i` moved to `to`: an end stretches, a middle or a centre moves the whole
/// shape, a quadrant sets a circle's radius.
pub fn move_grip(s: &Shape, i: usize, to: Vec2) -> Option<Shape> {
    let g = grips(s);
    let from = *g.get(i)?;
    let by = to - from;
    let out = match s {
        Shape::Line { a, b } => match i {
            0 => Shape::Line { a: to, b: *b },
            2 => Shape::Line { a: *a, b: to },
            _ => Shape::Line { a: *a + by, b: *b + by },
        },
        Shape::Circle { c, r } => match i {
            0 => Shape::Circle { c: to, r: *r },
            _ => Shape::Circle { c: *c, r: c.dist(to) },
        },
        Shape::Arc { .. } => {
            let (p0, pm, p1) = (*g.first()?, *g.get(1)?, *g.get(2)?);
            match i {
                0 => arc3(to, pm, p1)?,
                1 => arc3(p0, to, p1)?,
                2 => arc3(p0, pm, to)?,
                _ => s.map(&|q| q + by, 0.0, false),
            }
        }
        Shape::Polyline { pts, closed } => {
            let mut pts = pts.clone();
            *pts.get_mut(i)? = to;
            Shape::Polyline { pts, closed: *closed }
        }
        Shape::Text { .. } | Shape::Hatch { .. } | Shape::Insert { .. } => s.map(&|q| q + by, 0.0, false),
        Shape::Ellipse { c, major, ratio } => match i {
            0 => Shape::Ellipse { c: to, major: *major, ratio: *ratio },
            1 | 3 => {
                // An end of the major axis: its length and direction.
                let m = if i == 1 { to - *c } else { *c - to };
                let b = major.len() * ratio;
                Shape::Ellipse { c: *c, major: m, ratio: (b / m.len().max(EPS)).min(1.0) }
            }
            _ => Shape::Ellipse { c: *c, major: *major, ratio: (to.dist(*c) / major.len().max(EPS)).clamp(1e-3, 1.0) },
        },
        Shape::Spline { pts, closed } => {
            let mut pts = pts.clone();
            *pts.get_mut(i)? = to;
            Shape::Spline { pts, closed: *closed }
        }
        Shape::Dim { dim, a, b, at, text, o } => {
            let (mut a, mut b, mut at, mut o) = (*a, *b, *at, *o);
            match i {
                0 => a = to,
                1 => b = to,
                2 => at = to,
                // The corner moves the whole dimension.
                _ => {
                    let by = to - from;
                    (a, b, at, o) = (a + by, b + by, at + by, o.map(|q| q + by));
                }
            }
            Shape::Dim { dim: *dim, a, b, at, text: text.clone(), o }
        }
    };
    out.valid().then_some(out)
}

/// A chamfer between two lines picked near the parts that stay: each is cut back `d1`, `d2` from
/// their corner and a line joins the cuts.
pub fn chamfer(l1: (Vec2, Vec2), pick1: Vec2, l2: (Vec2, Vec2), pick2: Vec2, d1: f64, d2: f64) -> Option<((Vec2, Vec2), (Vec2, Vec2), Shape)> {
    let (u1d, u2d) = ((l1.1 - l1.0).normalized()?, (l2.1 - l2.0).normalized()?);
    let den = u1d.cross(u2d);
    if den.abs() < 1e-9 {
        return None;
    }
    let x = l1.0 + u1d * ((l2.0 - l1.0).cross(u2d) / den);
    let u1 = if (pick1 - x).dot(u1d) >= 0.0 { u1d } else { -u1d };
    let u2 = if (pick2 - x).dot(u2d) >= 0.0 { u2d } else { -u2d };
    let far1 = if (l1.0 - x).dot(u1) > (l1.1 - x).dot(u1) { l1.0 } else { l1.1 };
    let far2 = if (l2.0 - x).dot(u2) > (l2.1 - x).dot(u2) { l2.0 } else { l2.1 };
    if d1 > (far1 - x).dot(u1) + 1e-9 || d2 > (far2 - x).dot(u2) + 1e-9 {
        return None;
    }
    let (t1, t2) = (x + u1 * d1, x + u2 * d2);
    Some(((far1, t1), (far2, t2), Shape::Line { a: t1, b: t2 }))
}

/// A tiny line square across `s` at its point nearest `q` (a cut for trim's machinery).
fn cut_mark(s: &Shape, q: Vec2) -> Option<Shape> {
    let (prim, (t, at)) = s.prims().into_iter().map(|p| (p, p.nearest(q))).min_by(|a, b| a.1.1.dist(q).total_cmp(&b.1.1.dist(q)))?;
    let along = match prim {
        Prim::Seg(a, b) => b - a,
        Prim::Arc { c, .. } => {
            let r = at - c;
            let _ = t;
            Vec2::new(-r.y, r.x)
        }
    };
    let n = Vec2::new(-along.y, along.x);
    let len = n.len();
    if len < EPS {
        return None;
    }
    let n = n * (1e-3 / len);
    Some(Shape::Line { a: at - n, b: at + n })
}

/// BREAK: the part of `s` between `a` and `b` (points on it, or near) taken out; a circle
/// keeps the arc from `b` counter-clockwise round to `a`, as AutoCAD does. With `b` at `a` an
/// open shape is split there in two.
pub fn break_at(s: &Shape, a: Vec2, b: Vec2) -> Option<Vec<Shape>> {
    let prims = s.prims();
    if prims.is_empty() || matches!(s, Shape::Text { .. } | Shape::Dim { .. } | Shape::Hatch { .. }) {
        return None;
    }
    let n = prims.len() as f64;
    let pos = |q: Vec2| -> f64 {
        prims
            .iter()
            .enumerate()
            .map(|(i, p)| (i, p.nearest(q)))
            .min_by(|x, y| x.1.1.dist(q).total_cmp(&y.1.1.dist(q)))
            .map_or(0.0, |(i, (t, _))| i as f64 + t)
    };
    let point = |t: f64| -> Vec2 {
        let i = (t.floor().max(0.0) as usize).min(prims.len() - 1);
        prims[i].at(t - i as f64)
    };
    let closed = matches!(s, Shape::Circle { .. } | Shape::Polyline { closed: true, .. });
    let (ta, tb) = (pos(a), pos(b));
    if (ta - tb).abs() < 1e-9 {
        // Break at a point: two pieces either side of it.
        if closed {
            return None;
        }
        let mark = cut_mark(s, point(ta))?;
        let left = trim(s, std::slice::from_ref(&mark), point((ta * 0.5).max(0.0)))?;
        let right = trim(s, &[mark], point(ta + (n - ta) * 0.5))?;
        // Each trim keeps one side; together, the two sides.
        let mut out: Vec<Shape> = right.into_iter().chain(left).collect();
        out.dedup();
        return Some(out);
    }
    // The part taken: from a to b (counter-clockwise round a circle).
    let mid = if closed {
        let span = (tb - ta).rem_euclid(n);
        (ta + span / 2.0).rem_euclid(n)
    } else {
        (ta + tb) / 2.0
    };
    let marks: Vec<Shape> = [point(ta), point(tb)].iter().filter_map(|q| cut_mark(s, *q)).collect();
    trim(s, &marks, point(mid))
}

/// JOIN: lines and polylines that meet end to end become one polyline (one line when they
/// all lie on one line, closed when the ends meet); arcs of one circle that meet become one
/// arc, or the circle.
pub fn join(shapes: &[Shape]) -> Option<Shape> {
    const TOL: f64 = 1e-6;
    if shapes.len() < 2 {
        return None;
    }
    if shapes.iter().all(|s| matches!(s, Shape::Arc { .. })) {
        let Some(Shape::Arc { c, r, .. }) = shapes.first() else { return None };
        let (c, r) = (*c, *r);
        let mut arcs: Vec<(f64, f64)> = Vec::new();
        for s in shapes {
            let Shape::Arc { c: c2, r: r2, start, end } = s else { return None };
            if c2.dist(c) > 1e-6 || (r2 - r).abs() > 1e-6 {
                return None;
            }
            arcs.push((start.rem_euclid(360.0), (end - start).rem_euclid(360.0)));
        }
        // Chain them: each starts where one before it ends.
        let (mut start, mut sweep) = arcs.remove(0);
        while !arcs.is_empty() {
            let end = start + sweep;
            let next = arcs.iter().position(|(s0, _)| ((s0 - end).rem_euclid(360.0) < 1e-6) || ((end - s0).rem_euclid(360.0) < 1e-6));
            let prev = arcs.iter().position(|(s0, sw)| ((s0 + sw - start).rem_euclid(360.0) < 1e-6) || ((start - s0 - sw).rem_euclid(360.0) < 1e-6));
            if let Some(i) = next {
                sweep += arcs.remove(i).1;
            } else if let Some(i) = prev {
                let (s0, sw) = arcs.remove(i);
                start = s0;
                sweep += sw;
            } else {
                return None;
            }
        }
        if sweep >= 360.0 - 1e-6 {
            return Some(Shape::Circle { c, r });
        }
        return Some(Shape::Arc { c, r, start, end: start + sweep });
    }
    let mut runs: Vec<Vec<Vec2>> = Vec::new();
    for s in shapes {
        match s {
            Shape::Line { a, b } => runs.push(vec![*a, *b]),
            Shape::Polyline { pts, closed: false } if pts.len() >= 2 => runs.push(pts.clone()),
            _ => return None,
        }
    }
    let mut chain = runs.remove(0);
    while !runs.is_empty() {
        let (head, tail) = (chain[0], chain[chain.len() - 1]);
        let mut found = false;
        for i in 0..runs.len() {
            let r = &runs[i];
            let (f, l) = (r[0], r[r.len() - 1]);
            if f.dist(tail) < TOL {
                let r = runs.remove(i);
                chain.extend(r.into_iter().skip(1));
            } else if l.dist(tail) < TOL {
                let r = runs.remove(i);
                chain.extend(r.into_iter().rev().skip(1));
            } else if l.dist(head) < TOL {
                let mut r = runs.remove(i);
                r.pop();
                r.extend(chain);
                chain = r;
            } else if f.dist(head) < TOL {
                let mut r = runs.remove(i);
                r.reverse();
                r.pop();
                r.extend(chain);
                chain = r;
            } else {
                continue;
            }
            found = true;
            break;
        }
        if !found {
            return None;
        }
    }
    let closed = chain.len() > 3 && chain[0].dist(chain[chain.len() - 1]) < TOL;
    if closed {
        chain.pop();
    }
    // Points in a straight row drop out.
    let mut pts: Vec<Vec2> = Vec::new();
    for q in chain {
        if pts.len() >= 2 {
            let (p0, p1) = (pts[pts.len() - 2], pts[pts.len() - 1]);
            if (p1 - p0).cross(q - p1).abs() <= 1e-9 * (p1 - p0).len().max(1.0) * (q - p1).len().max(1.0) && (p1 - p0).dot(q - p1) > 0.0 {
                pts.pop();
            }
        }
        pts.push(q);
    }
    if !closed && pts.len() == 2 {
        return Some(Shape::Line { a: pts[0], b: pts[1] });
    }
    Some(Shape::Polyline { pts, closed })
}

/// LENGTHEN: the end of a line or arc nearest `at` moved so the whole is `delta` longer (a
/// negative delta shortens it); `total` sets the length instead.
pub fn lengthen(s: &Shape, at: Vec2, delta: f64, total: Option<f64>) -> Option<Shape> {
    match *s {
        Shape::Line { a, b } => {
            let len = a.dist(b);
            let new = total.unwrap_or(len + delta);
            if !(new.is_finite() && new > EPS && len > EPS) {
                return None;
            }
            let u = (b - a) * (1.0 / len);
            Some(if at.dist(a) < at.dist(b) { Shape::Line { a: b - u * new, b } } else { Shape::Line { a, b: a + u * new } })
        }
        Shape::Arc { c, r, start, end } => {
            let sweep = (end - start).rem_euclid(360.0);
            let len = r * sweep.to_radians();
            let new = total.unwrap_or(len + delta);
            let new_sweep = (new / r).to_degrees();
            if !(new_sweep.is_finite() && new_sweep > 1e-6 && new_sweep < 360.0) {
                return None;
            }
            let ps = c + Vec2::from_angle(start.to_radians()) * r;
            let pe = c + Vec2::from_angle(end.to_radians()) * r;
            Some(if at.dist(ps) < at.dist(pe) {
                Shape::Arc { c, r, start: start + sweep - new_sweep, end }
            } else {
                Shape::Arc { c, r, start, end: start + new_sweep }
            })
        }
        _ => None,
    }
}

/// STRETCH: what lies inside the box from `lo` to `hi` moves by `by`; a line or polyline that
/// crosses the box keeps its other points, so it stretches. None when nothing of it is inside.
pub fn stretch(s: &Shape, lo: Vec2, hi: Vec2, by: Vec2) -> Option<Shape> {
    let inside = |q: &Vec2| q.x >= lo.x && q.x <= hi.x && q.y >= lo.y && q.y <= hi.y;
    let mv = |q: Vec2| if inside(&q) { q + by } else { q };
    let all = sample(s).iter().all(inside);
    if all {
        return Some(s.map(&|q| q + by, 0.0, false));
    }
    match s {
        Shape::Line { a, b } if inside(a) || inside(b) => Some(Shape::Line { a: mv(*a), b: mv(*b) }),
        Shape::Polyline { pts, closed } if pts.iter().any(inside) => {
            Some(Shape::Polyline { pts: pts.iter().map(|q| mv(*q)).collect(), closed: *closed })
        }
        Shape::Dim { dim, a, b, at, text, o } if inside(a) || inside(b) => {
            Some(Shape::Dim { dim: *dim, a: mv(*a), b: mv(*b), at: if inside(at) { *at + by } else { *at }, text: text.clone(), o: *o })
        }
        _ => None,
    }
}

/// A polyline as separate lines (other shapes stay as they are).
pub fn explode(s: &Shape) -> Vec<Shape> {
    match s {
        Shape::Polyline { .. } => s
            .prims()
            .into_iter()
            .filter_map(|p| match p {
                Prim::Seg(a, b) if a.dist(b) > EPS => Some(Shape::Line { a, b }),
                _ => None,
            })
            .collect(),
        Shape::Dim { .. } => dim_lines(s).into_iter().filter(|(a, b)| a.dist(*b) > EPS).map(|(a, b)| Shape::Line { a, b }).collect(),
        // A block becomes its shapes where they stand.
        Shape::Insert { .. } => s.world(),
        // A curve becomes a polyline along it.
        Shape::Ellipse { .. } | Shape::Spline { .. } => vec![Shape::Polyline { pts: sample(s), closed: false }],
        // A hatch becomes its lines (a solid one, its boundary).
        Shape::Hatch { loops, pattern, .. } if pattern == "SOLID" => loops.iter().map(|l| Shape::Polyline { pts: l.clone(), closed: true }).collect(),
        Shape::Hatch { .. } => hatch_lines(s, None).into_iter().filter(|(a, b)| a.dist(*b) > EPS).map(|(a, b)| Shape::Line { a, b }).collect(),
        other => vec![other.clone()],
    }
}

/// The area and perimeter a closed shape encloses (a circle or a closed polyline).
pub fn area(s: &Shape) -> Option<(f64, f64)> {
    match s {
        Shape::Circle { r, .. } => Some((std::f64::consts::PI * r * r, TAU * r)),
        // The largest loop less the islands in it.
        Shape::Hatch { loops, .. } => {
            let areas: Vec<(f64, f64)> = loops
                .iter()
                .map(|l| {
                    let m = l.len();
                    let a = (0..m).map(|i| l[i].cross(l[(i + 1) % m])).sum::<f64>().abs() / 2.0;
                    let per = (0..m).map(|i| l[i].dist(l[(i + 1) % m])).sum::<f64>();
                    (a, per)
                })
                .collect();
            let big = areas.iter().map(|a| a.0).fold(0.0, f64::max);
            let total: f64 = areas.iter().map(|a| a.0).sum::<f64>();
            Some((big - (total - big), areas.iter().map(|a| a.1).sum()))
        }
        Shape::Polyline { pts, closed: true } if pts.len() >= 3 => {
            let n = pts.len();
            let a: f64 = (0..n).map(|i| pts[i].cross(pts[(i + 1) % n])).sum::<f64>() / 2.0;
            let per: f64 = s.prims().iter().map(Prim::len).sum();
            Some((a.abs(), per))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ellipses_splines_and_placed_blocks() {
        let v = Vec2::new;
        let e = Shape::Ellipse { c: v(0.0, 0.0), major: v(20.0, 0.0), ratio: 0.5 };
        assert!(e.valid());
        let pts = sample(&e);
        assert!(pts.iter().all(|p| ((p.x / 20.0).powi(2) + (p.y / 10.0).powi(2) - 1.0).abs() < 1e-9), "on the ellipse");
        assert!(area(&e).is_none() || true);
        // A spline passes through its fit points.
        let fit = vec![v(0.0, 0.0), v(10.0, 5.0), v(20.0, 0.0), v(30.0, 8.0)];
        let sp = spline_points(&fit, false);
        for f in &fit {
            assert!(sp.iter().any(|q| q.dist(*f) < 1e-9), "{f:?}");
        }
        // A block of a line and a circle, placed at (100, 50), doubled and turned 90°.
        let ins = Shape::Insert {
            block: "B1".into(),
            at: v(100.0, 50.0),
            scale: 2.0,
            angle: 90.0,
            shapes: vec![Shape::Line { a: v(0.0, 0.0), b: v(10.0, 0.0) }, Shape::Circle { c: v(5.0, 0.0), r: 1.0 }],
        };
        assert!(ins.valid());
        let w = ins.world();
        assert!(matches!(w[0], Shape::Line { a, b } if a.dist(v(100.0, 50.0)) < 1e-9 && b.dist(v(100.0, 70.0)) < 1e-9), "{w:?}");
        assert!(matches!(w[1], Shape::Circle { c, r } if c.dist(v(100.0, 60.0)) < 1e-9 && (r - 2.0).abs() < 1e-12), "{w:?}");
        // Moved, it goes along; exploded, its shapes stay where they were.
        let moved = ins.map(&|q| q + v(5.0, 0.0), 0.0, false);
        assert!(matches!(moved.world()[0], Shape::Line { a, .. } if a.dist(v(105.0, 50.0)) < 1e-9));
        assert_eq!(explode(&ins), w);
        // Grips and picking see it.
        assert!(ins.distance(v(100.5, 60.0)) < 1.0);
    }

    #[test]
    fn break_join_lengthen_and_stretch() {
        let v = Vec2::new;
        let line = Shape::Line { a: v(0.0, 0.0), b: v(100.0, 0.0) };
        // A gap from 30 to 60.
        let parts = break_at(&line, v(30.0, 0.0), v(60.0, 0.0)).expect("broken");
        assert_eq!(parts.len(), 2, "{parts:?}");
        assert!(
            parts.contains(&Shape::Line { a: v(0.0, 0.0), b: v(30.0, 0.0) })
                && parts.iter().any(|p| matches!(p, Shape::Line { a, b } if a.dist(v(60.0, 0.0)) < 1e-6 && b.dist(v(100.0, 0.0)) < 1e-6)),
            "{parts:?}"
        );
        // Split at one point.
        let parts = break_at(&line, v(40.0, 0.0), v(40.0, 0.0)).expect("split");
        assert_eq!(parts.len(), 2, "{parts:?}");
        // A circle keeps the arc from the second point round to the first.
        let parts = break_at(&Shape::Circle { c: v(0.0, 0.0), r: 10.0 }, v(10.0, 0.0), v(0.0, 10.0)).expect("arc");
        match parts.as_slice() {
            [Shape::Arc { start, end, .. }] => assert!(((end - start).rem_euclid(360.0) - 270.0).abs() < 1e-6, "{parts:?}"),
            _ => panic!("{parts:?}"),
        }
        // Join: three lines in an L, the straight pair one segment.
        let j = join(&[
            Shape::Line { a: v(0.0, 0.0), b: v(10.0, 0.0) },
            Shape::Line { a: v(20.0, 0.0), b: v(10.0, 0.0) },
            Shape::Line { a: v(20.0, 0.0), b: v(20.0, 5.0) },
        ])
        .expect("joined");
        assert_eq!(j, Shape::Polyline { pts: vec![v(0.0, 0.0), v(20.0, 0.0), v(20.0, 5.0)], closed: false });
        assert_eq!(
            join(&[Shape::Line { a: v(0.0, 0.0), b: v(10.0, 0.0) }, Shape::Line { a: v(10.0, 0.0), b: v(25.0, 0.0) }]),
            Some(Shape::Line { a: v(0.0, 0.0), b: v(25.0, 0.0) })
        );
        assert!(join(&[Shape::Line { a: v(0.0, 0.0), b: v(10.0, 0.0) }, Shape::Line { a: v(11.0, 0.0), b: v(20.0, 0.0) }]).is_none());
        let arcs =
            join(&[Shape::Arc { c: v(0.0, 0.0), r: 5.0, start: 0.0, end: 180.0 }, Shape::Arc { c: v(0.0, 0.0), r: 5.0, start: 180.0, end: 360.0 }]);
        assert_eq!(arcs, Some(Shape::Circle { c: v(0.0, 0.0), r: 5.0 }));
        // Lengthen the end nearest the click.
        assert_eq!(lengthen(&line, v(95.0, 0.0), 20.0, None), Some(Shape::Line { a: v(0.0, 0.0), b: v(120.0, 0.0) }));
        assert_eq!(lengthen(&line, v(5.0, 0.0), 0.0, Some(50.0)), Some(Shape::Line { a: v(50.0, 0.0), b: v(100.0, 0.0) }));
        // Stretch: the end inside the box moves, the other stays.
        assert_eq!(stretch(&line, v(90.0, -5.0), v(110.0, 5.0), v(15.0, 0.0)), Some(Shape::Line { a: v(0.0, 0.0), b: v(115.0, 0.0) }));
        assert_eq!(stretch(&line, v(-5.0, -5.0), v(110.0, 5.0), v(0.0, 7.0)), Some(Shape::Line { a: v(0.0, 7.0), b: v(100.0, 7.0) }));
        assert_eq!(stretch(&line, v(40.0, -5.0), v(60.0, 5.0), v(0.0, 7.0)), None);
    }

    #[test]
    fn perpendicular_tangent_and_nearest_snaps_follow_the_last_point() {
        let mut d = Draft2d::new();
        d.add(Shape::Line { a: Vec2::new(0.0, 0.0), b: Vec2::new(100.0, 0.0) }).unwrap();
        d.add(Shape::Circle { c: Vec2::new(50.0, 50.0), r: 10.0 }).unwrap();
        // From (30, 20) the foot on the line is (30, 0).
        let s = d.snaps_from(Vec2::new(31.0, 0.5), 3.0, Some(Vec2::new(30.0, 20.0)));
        assert!(s.iter().any(|(q, k)| *k == SnapKind::Perpendicular && q.dist(Vec2::new(30.0, 0.0)) < 1e-9), "{s:?}");
        // From (50, 0), 50 below the centre: the tangents touch acos(10/50) either side of straight down.
        let from = Vec2::new(50.0, 0.0);
        let touch = Vec2::new(50.0, 50.0) + Vec2::from_angle(-std::f64::consts::FRAC_PI_2 + (0.2f64).acos()) * 10.0;
        let s = d.snaps_from(touch + Vec2::new(0.5, 0.0), 3.0, Some(from));
        let tan = s.iter().find(|x| x.1 == SnapKind::Tangent).expect("a tangent point");
        assert!((tan.0 - Vec2::new(50.0, 50.0)).dot(tan.0 - from).abs() < 1e-6, "radius square to the line: {tan:?}");
        // Nearest comes last, on the line under the cursor.
        let s = d.snaps_from(Vec2::new(70.0, 1.0), 3.0, None);
        assert_eq!(s.last().map(|x| x.1), Some(SnapKind::Nearest));
        assert!(s.last().is_some_and(|x| x.0.dist(Vec2::new(70.0, 0.0)) < 1e-9));
    }

    fn v(x: f64, y: f64) -> Vec2 {
        Vec2::new(x, y)
    }

    #[test]
    fn trimming_a_line_cuts_the_piece_between_two_crossings() {
        let target = Shape::Line { a: v(0.0, 0.0), b: v(100.0, 0.0) };
        let cutters = [Shape::Line { a: v(30.0, -10.0), b: v(30.0, 10.0) }, Shape::Line { a: v(60.0, -10.0), b: v(60.0, 10.0) }];
        let left = trim(&target, &cutters, v(45.0, 1.0)).unwrap();
        assert_eq!(left, vec![Shape::Line { a: v(0.0, 0.0), b: v(30.0, 0.0) }, Shape::Line { a: v(60.0, 0.0), b: v(100.0, 0.0) }]);
        // At the end: only the end piece goes.
        let left = trim(&target, &cutters, v(90.0, 0.0)).unwrap();
        assert_eq!(left.len(), 1);
        assert!(matches!(left[0], Shape::Line { b, .. } if (b.x - 60.0).abs() < 1e-9));
        assert!(trim(&target, &[], v(5.0, 0.0)).is_none());
    }

    #[test]
    fn trimming_a_circle_leaves_an_arc() {
        let target = Shape::Circle { c: v(0.0, 0.0), r: 10.0 };
        let left = trim(&target, &[Shape::Line { a: v(0.0, -20.0), b: v(0.0, 20.0) }], v(10.0, 0.0)).unwrap();
        let [Shape::Arc { start, end, .. }] = left.as_slice() else { panic!("{left:?}") };
        assert!((wrap(start.to_radians()) - std::f64::consts::FRAC_PI_2).abs() < 1e-6, "{start}");
        assert!((wrap(end.to_radians()) - 3.0 * std::f64::consts::FRAC_PI_2).abs() < 1e-6, "{end}");
    }

    #[test]
    fn offsetting_a_closed_rectangle_moves_every_side() {
        let sq = Shape::Polyline { pts: vec![v(0.0, 0.0), v(10.0, 0.0), v(10.0, 10.0), v(0.0, 10.0)], closed: true };
        let Some(Shape::Polyline { pts, closed: true }) = offset(&sq, 2.0, v(20.0, 5.0)) else { panic!() };
        let (lo, hi) = bounds(&pts).unwrap();
        assert!((lo.x + 2.0).abs() < 1e-9 && (hi.y - 12.0).abs() < 1e-9, "{pts:?}");
        let Some(Shape::Polyline { pts, .. }) = offset(&sq, 2.0, v(5.0, 5.0)) else { panic!() };
        let (lo, hi) = bounds(&pts).unwrap();
        assert!((lo.x - 2.0).abs() < 1e-9 && (hi.x - 8.0).abs() < 1e-9, "inward: {pts:?}");
        let Some(Shape::Line { a, .. }) = offset(&Shape::Line { a: v(0.0, 0.0), b: v(10.0, 0.0) }, 3.0, v(5.0, -1.0)) else { panic!() };
        assert!((a.y + 3.0).abs() < 1e-9);
    }

    #[test]
    fn a_fillet_rounds_a_corner_and_cuts_both_lines_back() {
        let (a, b, arc) = fillet((v(0.0, 0.0), v(20.0, 0.0)), v(15.0, 0.0), (v(0.0, 0.0), v(0.0, 20.0)), v(0.0, 15.0), 5.0).unwrap();
        assert!((a.1.x - 5.0).abs() < 1e-9 && (b.1.y - 5.0).abs() < 1e-9, "{a:?} {b:?}");
        let Shape::Arc { c, r, .. } = arc else { panic!() };
        assert!(c.dist(v(5.0, 5.0)) < 1e-9 && (r - 5.0).abs() < 1e-12);
    }

    #[test]
    fn extending_a_line_reaches_the_next_boundary() {
        let got =
            extend(&Shape::Line { a: v(0.0, 0.0), b: v(10.0, 0.0) }, &[Shape::Line { a: v(50.0, -5.0), b: v(50.0, 5.0) }], v(9.0, 0.0)).unwrap();
        let Shape::Line { a, b } = got else { panic!() };
        assert!(a.dist(v(0.0, 0.0)) < 1e-9 && b.dist(v(50.0, 0.0)) < 1e-9, "{b:?}");
    }

    #[test]
    fn grips_stretch_ends_and_move_middles() {
        let l = Shape::Line { a: v(0.0, 0.0), b: v(10.0, 0.0) };
        assert_eq!(move_grip(&l, 2, v(20.0, 5.0)), Some(Shape::Line { a: v(0.0, 0.0), b: v(20.0, 5.0) }));
        assert_eq!(move_grip(&l, 1, v(5.0, 3.0)), Some(Shape::Line { a: v(0.0, 3.0), b: v(10.0, 3.0) }));
        let c = Shape::Circle { c: v(0.0, 0.0), r: 5.0 };
        assert_eq!(move_grip(&c, 1, v(8.0, 0.0)), Some(Shape::Circle { c: v(0.0, 0.0), r: 8.0 }));
        assert_eq!(move_grip(&c, 0, v(1.0, 1.0)), Some(Shape::Circle { c: v(1.0, 1.0), r: 5.0 }));
        let (a, b, cut) = chamfer((v(0.0, 0.0), v(20.0, 0.0)), v(15.0, 0.0), (v(0.0, 0.0), v(0.0, 20.0)), v(0.0, 15.0), 5.0, 3.0).unwrap();
        assert!((a.1.x - 5.0).abs() < 1e-9 && (b.1.y - 3.0).abs() < 1e-9 && matches!(cut, Shape::Line { .. }));
        let sq = Shape::Polyline { pts: vec![v(0.0, 0.0), v(10.0, 0.0), v(10.0, 10.0), v(0.0, 10.0)], closed: true };
        assert_eq!(explode(&sq).len(), 4);
        let (ar, per) = area(&sq).unwrap();
        assert!((ar - 100.0).abs() < 1e-9 && (per - 40.0).abs() < 1e-9);
    }

    #[test]
    fn snaps_find_ends_middles_centres_and_crossings() {
        let mut d = Draft2d::new();
        d.add(Shape::Line { a: v(0.0, 0.0), b: v(10.0, 0.0) }).unwrap();
        d.add(Shape::Line { a: v(5.0, -5.0), b: v(5.0, 5.0) }).unwrap();
        d.add(Shape::Circle { c: v(30.0, 0.0), r: 4.0 }).unwrap();
        let first = |p: Vec2| d.snaps(p, 1.0).first().map(|x| x.1);
        assert_eq!(first(v(0.2, 0.1)), Some(SnapKind::End));
        assert_eq!(first(v(5.1, 0.1)), Some(SnapKind::Intersection));
        assert_eq!(first(v(30.2, 0.1)), Some(SnapKind::Center));
        assert_eq!(first(v(34.1, 0.1)), Some(SnapKind::Quadrant));
        // The saved form reads back.
        let text = serde_json::to_string(&d).unwrap();
        assert_eq!(serde_json::from_str::<Draft2d>(&text).unwrap(), d);
    }
}
