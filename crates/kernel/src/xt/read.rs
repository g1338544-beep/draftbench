//! An XT file restated as a STEP exchange (millimetres) and read by the STEP reader, as IGES is.
//! Bodies placed by assembly instances are written at their places.

use std::collections::{HashMap, HashSet};
use std::f64::consts::{PI, TAU};
use std::fmt::Write as _;

use super::{File, Node, R};
use crate::iges_in::{Out, V3, add, dot, mul, norm, r, sub, unit};
use crate::iges_out::cross;

/// Metres to millimetres.
const MM: f64 = 1000.0;
const MAX_CHAIN: usize = 5_000_000;
const MAX_DEPTH: usize = 24;

/// A placement: columns of the rotation, then the translation (mm).
#[derive(Clone, Copy)]
struct Place([V3; 3], V3);

impl Place {
    const HOME: Place = Place([[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]], [0.0; 3]);
    fn dir(&self, d: V3) -> V3 {
        add(add(mul(self.0[0], d[0]), mul(self.0[1], d[1])), mul(self.0[2], d[2]))
    }
    /// A point of the file (metres) in the model (mm).
    fn point(&self, p: V3) -> V3 {
        self.at(mul(p, MM))
    }
    fn at(&self, p: V3) -> V3 {
        add(self.dir(p), self.1)
    }
    fn then(&self, inner: &Place) -> Place {
        Place(inner.0.map(|c| self.dir(c)), self.at(inner.1))
    }
}

/// A clamped rational B-spline curve; points homogeneous (`xw yw zw w`), mm.
#[derive(Clone, Debug)]
pub(super) struct Spl {
    pub(super) deg: usize,
    pub(super) knots: Vec<f64>,
    pub(super) ctrl: Vec<[f64; 4]>,
}

fn lerp4(a: [f64; 4], b: [f64; 4], t: f64) -> [f64; 4] {
    std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t)
}

/// Point of a B-spline (homogeneous) by de Boor's algorithm.
fn boor(deg: usize, knots: &[f64], ctrl: &[[f64; 4]], t: f64) -> Option<[f64; 4]> {
    let n = ctrl.len();
    let t = t.clamp(*knots.get(deg)?, *knots.get(n)?);
    let k = (knots.partition_point(|k| *k <= t).max(deg + 1) - 1).min(n - 1);
    let mut d: Vec<[f64; 4]> = ctrl.get(k.checked_sub(deg)?..=k)?.to_vec();
    for j in 1..=deg {
        for i in (j..=deg).rev() {
            let (a, b) = (*knots.get(i + k - deg)?, *knots.get(i + 1 + k - j)?);
            let f = if b > a { (t - a) / (b - a) } else { 0.0 };
            d[i] = lerp4(d[i - 1], d[i], f);
        }
    }
    d.last().copied()
}

impl Spl {
    pub(super) fn range(&self) -> (f64, f64) {
        (self.knots.get(self.deg).copied().unwrap_or(0.0), self.knots.get(self.ctrl.len()).copied().unwrap_or(1.0))
    }
    pub(super) fn at(&self, t: f64) -> Option<V3> {
        let h = boor(self.deg, &self.knots, &self.ctrl, t)?;
        (h[3].abs() > 1e-300).then(|| [h[0] / h[3], h[1] / h[3], h[2] / h[3]])
    }
    /// End knots with full multiplicity (a periodic curve is stored without).
    fn clamped(mut self) -> Spl {
        let (a, b) = self.range();
        for (t, front) in [(a, true), (b, false)] {
            for _ in 0..self.deg {
                let have = self.knots.iter().filter(|k| **k == t).count();
                if have >= self.deg {
                    break;
                }
                self.insert(t);
            }
            if front {
                // Drop what lies before the first full knot.
                let first = self.knots.iter().position(|k| *k == t).unwrap_or(0);
                let have = self.knots.iter().filter(|k| **k == t).count();
                if have > self.deg && first == 0 {
                    continue;
                }
                let cut = (first + have).saturating_sub(self.deg + 1);
                self.knots.drain(..cut.min(self.knots.len()));
                self.ctrl.drain(..cut.min(self.ctrl.len()));
                if let Some(k) = self.knots.first_mut() {
                    *k = t;
                }
            } else {
                let first = self.knots.iter().position(|k| *k == t).unwrap_or(0);
                self.knots.truncate(first + self.deg + 1);
                while self.knots.len() < first + self.deg + 1 {
                    self.knots.push(t);
                }
                self.ctrl.truncate(first);
                if let Some(k) = self.knots.last_mut() {
                    *k = t;
                }
            }
        }
        self
    }
    /// One knot more at `t` (Boehm).
    fn insert(&mut self, t: f64) {
        let p = self.deg;
        let k = self.knots.partition_point(|x| *x <= t).saturating_sub(1);
        let mut out = Vec::with_capacity(self.ctrl.len() + 1);
        for i in 0..=self.ctrl.len() {
            let c = |i: usize| self.ctrl.get(i.min(self.ctrl.len() - 1)).copied().unwrap_or([0.0; 4]);
            if i + p <= k {
                out.push(c(i));
            } else if i > k {
                out.push(c(i - 1));
            } else {
                let (a, b) = (self.knots.get(i).copied().unwrap_or(t), self.knots.get(i + p).copied().unwrap_or(t));
                let f = if b > a { (t - a) / (b - a) } else { 0.0 };
                out.push(lerp4(c(i.saturating_sub(1)), c(i), f));
            }
        }
        self.ctrl = out;
        self.knots.insert(k + 1, t);
    }
}

/// Control values and knots of a cubic through `pts` (C1, Catmull–Rom tangents by `u`).
fn hermite(u: &[f64], pts: &[[f64; 4]]) -> Option<(Vec<f64>, Vec<[f64; 4]>)> {
    let n = pts.len().checked_sub(1).filter(|n| *n >= 1)?;
    let slope = |a: usize, b: usize| -> [f64; 4] { std::array::from_fn(|k| (pts[b][k] - pts[a][k]) / (u[b] - u[a])) };
    let tangent = |i: usize| -> [f64; 4] {
        if n == 1 {
            return slope(0, 1);
        }
        // Parabola through three neighbours.
        let m = i.clamp(1, n - 1);
        let (s0, s1) = (slope(m - 1, m), slope(m, m + 1));
        let (h0, h1) = (u[m] - u[m - 1], u[m + 1] - u[m]);
        std::array::from_fn(|k| {
            let c = (s1[k] - s0[k]) / (h0 + h1);
            let mid = s0[k] + c * h0;
            mid + 2.0 * c * (u[i] - u[m])
        })
    };
    let mut knots = vec![u[0]; 4];
    let mut ctrl = vec![pts[0]];
    for i in 0..n {
        let h = (u[i + 1] - u[i]) / 3.0;
        let (a, b) = (tangent(i), tangent(i + 1));
        ctrl.push(std::array::from_fn(|k| pts[i][k] + a[k] * h));
        ctrl.push(std::array::from_fn(|k| pts[i + 1][k] - b[k] * h));
        ctrl.push(pts[i + 1]);
        knots.extend(std::iter::repeat_n(u[i + 1], if i + 1 == n { 4 } else { 3 }));
    }
    Some((knots, ctrl))
}

/// A cubic through points, by chord length.
fn through(pts: &[V3]) -> Option<Spl> {
    let mut u: Vec<f64> = Vec::new();
    let mut p: Vec<[f64; 4]> = Vec::new();
    let mut last: Option<V3> = None;
    for q in pts.iter().filter(|q| q.iter().all(|x| x.is_finite())) {
        let d = last.map_or(0.0, |l| norm(sub(*q, l)));
        if last.is_some() && d < 1e-7 {
            continue;
        }
        u.push(u.last().copied().unwrap_or(0.0) + d);
        p.push([q[0], q[1], q[2], 1.0]);
        last = Some(*q);
    }
    let (knots, ctrl) = hermite(&u, &p)?;
    Some(Spl { deg: 3, knots, ctrl })
}

/// A B-spline surface: control rows along u, each running along v.
#[derive(Clone, Debug)]
struct Net {
    deg: [usize; 2],
    knots: [Vec<f64>; 2],
    rows: Vec<Vec<[f64; 4]>>,
    /// Points of a coarse grid with their parameters, to start searches from.
    grid: std::cell::OnceCell<Vec<([f64; 2], V3)>>,
}

impl Net {
    fn at(&self, u: f64, v: f64) -> Option<V3> {
        let col: Option<Vec<[f64; 4]>> = self.rows.iter().map(|r| boor(self.deg[1], &self.knots[1], r, v)).collect();
        let h = boor(self.deg[0], &self.knots[0], &col?, u)?;
        (h[3].abs() > 1e-300).then(|| [h[0] / h[3], h[1] / h[3], h[2] / h[3]])
    }
    fn range(&self) -> [(f64, f64); 2] {
        let g = |k: &[f64], d: usize, n: usize| (k.get(d).copied().unwrap_or(0.0), k.get(n).copied().unwrap_or(1.0));
        [g(&self.knots[0], self.deg[0], self.rows.len()), g(&self.knots[1], self.deg[1], self.rows.first().map_or(0, Vec::len))]
    }
    fn flipped(&self) -> Net {
        let w = self.rows.first().map_or(0, Vec::len);
        let rows = (0..w).map(|j| self.rows.iter().filter_map(|r| r.get(j).copied()).collect()).collect();
        Net { deg: [self.deg[1], self.deg[0]], knots: [self.knots[1].clone(), self.knots[0].clone()], rows, grid: Default::default() }
    }
    fn clamped_u(self) -> Net {
        let w = self.rows.first().map_or(0, Vec::len);
        let cols: Vec<Spl> = (0..w)
            .map(|j| {
                Spl { deg: self.deg[0], knots: self.knots[0].clone(), ctrl: self.rows.iter().filter_map(|r| r.get(j).copied()).collect() }.clamped()
            })
            .collect();
        let (Some(k), Some(n)) = (cols.first().map(|c| c.knots.clone()), cols.first().map(|c| c.ctrl.len())) else { return self };
        Net {
            deg: self.deg,
            knots: [k, self.knots[1].clone()],
            rows: (0..n).map(|i| cols.iter().filter_map(|c| c.ctrl.get(i).copied()).collect()).collect(),
            grid: Default::default(),
        }
    }
    fn clamped(self) -> Net {
        self.clamped_u().flipped().clamped_u().flipped()
    }
    /// A bicubic surface through a grid of points.
    fn through(u: &[f64], v: &[f64], grid: &[Vec<V3>]) -> Option<Net> {
        let mut kv = Vec::new();
        let mut rows = Vec::new();
        for g in grid {
            let (k, c) = hermite(v, &g.iter().map(|p| [p[0], p[1], p[2], 1.0]).collect::<Vec<_>>())?;
            kv = k;
            rows.push(c);
        }
        Net::skin(u, rows, 3, kv)
    }
    /// Rows of control values at `u` joined by cubics.
    fn skin(u: &[f64], rows: Vec<Vec<[f64; 4]>>, deg_v: usize, kv: Vec<f64>) -> Option<Net> {
        let w = rows.first()?.len();
        let mut ku = Vec::new();
        let mut cols = Vec::new();
        for j in 0..w {
            let col: Option<Vec<[f64; 4]>> = rows.iter().map(|r| r.get(j).copied()).collect();
            let (k, c) = hermite(u, &col?)?;
            ku = k;
            cols.push(c);
        }
        let n = cols.first()?.len();
        Some(Net {
            deg: [3, deg_v],
            knots: [ku, kv],
            rows: (0..n).map(|i| cols.iter().filter_map(|c| c.get(i).copied()).collect()).collect(),
            grid: Default::default(),
        })
    }
}

/// A curve in the model (mm), in its own direction.
#[derive(Clone)]
enum Cv {
    Line(V3, V3),
    /// Centre, normal, x axis, radii.
    Conic(V3, V3, V3, f64, f64),
    Spline(Spl),
}

impl Cv {
    /// A point at `t` of the natural range (0 to 1 for splines, an angle for conics, mm on lines).
    fn at(&self, t: f64) -> Option<V3> {
        Some(match self {
            Cv::Line(p, d) => add(*p, mul(*d, t)),
            Cv::Conic(c, z, x, a, b) => add(*c, add(mul(*x, a * t.cos()), mul(cross(*z, *x), b * t.sin()))),
            Cv::Spline(s) => {
                let (a, b) = s.range();
                return s.at(a + (b - a) * t);
            }
        })
    }
    fn param(&self, p: V3) -> f64 {
        match self {
            Cv::Line(o, d) => dot(sub(p, *o), *d),
            Cv::Conic(c, z, x, a, b) => {
                let q = sub(p, *c);
                (dot(q, cross(*z, *x)) / b).atan2(dot(q, *x) / a)
            }
            Cv::Spline(_) => {
                let d = |t: f64| self.at(t).map_or(f64::INFINITY, |q| norm(sub(q, p)));
                let n = 256;
                let i = (0..=n).min_by(|a, b| d(*a as f64 / n as f64).total_cmp(&d(*b as f64 / n as f64))).unwrap_or(0);
                let (mut lo, mut hi) = ((i as f64 - 1.0).max(0.0) / n as f64, (i as f64 + 1.0).min(n as f64) / n as f64);
                for _ in 0..50 {
                    let (a, b) = (lo + (hi - lo) / 3.0, hi - (hi - lo) / 3.0);
                    if d(a) < d(b) { hi = b } else { lo = a }
                }
                (lo + hi) * 0.5
            }
        }
    }
    /// Points from `a` to `b` in the curve's direction (all of it when they are the same).
    fn between(&self, a: V3, b: V3, n: usize) -> Vec<V3> {
        let whole = norm(sub(a, b)) < 1e-6;
        let (t0, mut t1) = (self.param(a), self.param(b));
        match self {
            Cv::Conic(..) if whole || t1 <= t0 => t1 += TAU,
            Cv::Spline(_) if whole => return (0..=n).filter_map(|i| self.at(i as f64 / n as f64)).collect(),
            Cv::Spline(_) if t1 <= t0 => t1 += 1.0,
            _ => {}
        }
        (0..=n)
            .filter_map(|i| {
                let t = t0 + (t1 - t0) * i as f64 / n as f64;
                self.at(if matches!(self, Cv::Spline(_)) && t > 1.0 { t - 1.0 } else { t })
            })
            .collect()
    }
    fn write(&self, o: &mut Out) -> u64 {
        match self {
            Cv::Line(p, d) => {
                let (p, d) = (o.point(*p), o.dir(*d));
                let v = o.add(format!("VECTOR('',#{d},1.)"));
                o.add(format!("LINE('',#{p},#{v})"))
            }
            Cv::Conic(c, z, x, a, b) => {
                let f = o.placement(*c, *z, *x);
                if a == b { o.add(format!("CIRCLE('',#{f},{})", r(*a))) } else { o.add(format!("ELLIPSE('',#{f},{},{})", r(*a), r(*b))) }
            }
            Cv::Spline(s) => {
                let pts: Vec<String> = s
                    .ctrl
                    .iter()
                    .map(|c| format!("#{}", o.point(if c[3].abs() > 1e-300 { [c[0] / c[3], c[1] / c[3], c[2] / c[3]] } else { [c[0], c[1], c[2]] })))
                    .collect();
                let (m, k) = knot_text(&s.knots);
                let w: Vec<f64> = s.ctrl.iter().map(|c| c[3]).collect();
                if even(&w) {
                    o.add(format!("B_SPLINE_CURVE_WITH_KNOTS('',{},({}),.UNSPECIFIED.,.F.,.F.,({m}),({k}),.UNSPECIFIED.)", s.deg, pts.join(",")))
                } else {
                    o.add(format!(
                        "(BOUNDED_CURVE()B_SPLINE_CURVE({},({}),.UNSPECIFIED.,.F.,.F.)B_SPLINE_CURVE_WITH_KNOTS(({m}),({k}),.UNSPECIFIED.)CURVE()GEOMETRIC_REPRESENTATION_ITEM()RATIONAL_B_SPLINE_CURVE(({}))REPRESENTATION_ITEM(''))",
                        s.deg,
                        pts.join(","),
                        w.iter().map(|x| r(*x)).collect::<Vec<_>>().join(",")
                    ))
                }
            }
        }
    }
}

fn even(w: &[f64]) -> bool {
    w.first().is_none_or(|a| w.iter().all(|b| (b - a).abs() <= 1e-12 * a.abs()))
}

/// Multiplicities and distinct knots, as STEP lists.
fn knot_text(knots: &[f64]) -> (String, String) {
    let mut m: Vec<usize> = Vec::new();
    let mut k: Vec<f64> = Vec::new();
    for x in knots {
        if k.last() == Some(x) {
            if let Some(n) = m.last_mut() {
                *n += 1;
            }
        } else {
            k.push(*x);
            m.push(1);
        }
    }
    (m.iter().map(usize::to_string).collect::<Vec<_>>().join(","), k.iter().map(|x| r(*x)).collect::<Vec<_>>().join(","))
}

/// A surface in the model (mm) with its natural normal.
#[derive(Clone)]
enum Sf {
    /// Origin, normal, x.
    Plane(V3, V3, V3),
    Cylinder(V3, V3, V3, f64),
    /// Origin, axis the way the cone widens, x, radius at the origin, half angle.
    Cone(V3, V3, V3, f64, f64),
    Sphere(V3, V3, V3, f64),
    Torus(V3, V3, V3, f64, f64),
    Net(std::rc::Rc<Net>),
    /// Section swept along a direction.
    Swept(Cv, V3),
    /// Profile, axis point, axis.
    Spun(Cv, V3, V3),
    /// A surface moved along its natural normal.
    Off(Box<Sf>, f64),
}

impl Sf {
    /// The nearest point of the surface (extended) to `p` and the natural normal there.
    fn foot(&self, p: V3) -> Option<(V3, V3)> {
        let radial = |o: V3, z: V3| {
            let q = sub(p, o);
            let h = dot(q, z);
            (h, sub(q, mul(z, h)))
        };
        Some(match self {
            Sf::Plane(o, z, _) => (sub(p, mul(*z, dot(sub(p, *o), *z))), *z),
            Sf::Cylinder(o, z, _, rad) => {
                let (h, q) = radial(*o, *z);
                let n = unit(q)?;
                (add(*o, add(mul(*z, h), mul(n, *rad))), n)
            }
            Sf::Cone(o, z, _, rad, a) => {
                let (h, q) = radial(*o, *z);
                let e = unit(q)?;
                let n = sub(mul(e, a.cos()), mul(*z, a.sin()));
                let on = add(*o, mul(e, *rad));
                let _ = h;
                (sub(p, mul(n, dot(sub(p, on), n))), n)
            }
            Sf::Sphere(o, _, _, rad) => {
                let n = unit(sub(p, *o))?;
                (add(*o, mul(n, *rad)), n)
            }
            Sf::Torus(o, z, _, big, small) => {
                let (_, q) = radial(*o, *z);
                let c = add(*o, mul(unit(q)?, *big));
                let n = unit(sub(p, c))?;
                (add(c, mul(n, *small)), n)
            }
            Sf::Off(s, d) => {
                let (q, n) = s.foot(p)?;
                (add(q, mul(n, *d)), n)
            }
            Sf::Swept(c, d) => {
                // Across the sweep the section is a plane curve problem.
                let flat = |q: V3| sub(q, mul(*d, dot(q, *d)));
                let target = flat(p);
                let t = nearest(|t| c.at(t).map(flat), cv_range(c, target), target)?;
                let q = c.at(t)?;
                let h = cv_step(c);
                let tan = sub(c.at(t + h)?, c.at(t - h)?);
                (add(q, mul(*d, dot(sub(p, q), *d))), unit(cross(tan, *d))?)
            }
            Sf::Spun(c, o, z) => {
                let (h, q) = radial(*o, *z);
                let e = unit(q)?;
                let half = |s: V3| {
                    let w = sub(s, *o);
                    let h = dot(w, *z);
                    [norm(sub(w, mul(*z, h))), h, 0.0]
                };
                let target = [norm(q), h, 0.0];
                let t = nearest(|t| c.at(t).map(half), cv_range(c, p), target)?;
                let s = half(c.at(t)?);
                let st = cv_step(c);
                let tan = sub(half(c.at(t + st)?), half(c.at(t - st)?));
                let on = add(*o, add(mul(*z, s[1]), mul(e, s[0])));
                let tan = add(mul(*z, tan[1]), mul(e, tan[0]));
                (on, unit(cross(tan, cross(*z, e)))?)
            }
            Sf::Net(n) => {
                let [(u0, u1), (v0, v1)] = n.range();
                let g = 24;
                let grid = n.grid.get_or_init(|| {
                    (0..=g * g + 2 * g)
                        .map(|k| (k / (g + 1), k % (g + 1)))
                        .filter_map(|(i, j)| {
                            let (u, v) = (u0 + (u1 - u0) * i as f64 / g as f64, v0 + (v1 - v0) * j as f64 / g as f64);
                            Some(([u, v], n.at(u, v)?))
                        })
                        .collect()
                });
                let mut best = (f64::INFINITY, u0, v0);
                for (uv, q) in grid {
                    let e = sub(*q, p);
                    let d = dot(e, e);
                    if d < best.0 {
                        best = (d, uv[0], uv[1]);
                    }
                }
                let (mut u, mut v) = (best.1, best.2);
                let (hu, hv) = ((u1 - u0) * 1e-5, (v1 - v0) * 1e-5);
                let frame = |u: f64, v: f64| -> Option<(V3, V3, V3)> {
                    let (a, b) = ((u - hu).max(u0), (u + hu).min(u1));
                    let (c, d) = ((v - hv).max(v0), (v + hv).min(v1));
                    Some((n.at(u, v)?, mul(sub(n.at(b, v)?, n.at(a, v)?), 1.0 / (b - a)), mul(sub(n.at(u, d)?, n.at(u, c)?), 1.0 / (d - c))))
                };
                for _ in 0..20 {
                    let (s, du, dv) = frame(u, v)?;
                    let e = sub(p, s);
                    let (a, b, c) = (dot(du, du), dot(du, dv), dot(dv, dv));
                    let det = a * c - b * b;
                    if det.abs() < 1e-300 {
                        break;
                    }
                    let (x, y) = (dot(e, du), dot(e, dv));
                    let (nu, nv) = ((u + (x * c - y * b) / det).clamp(u0, u1), (v + (y * a - x * b) / det).clamp(v0, v1));
                    let moved = (nu - u).abs() / (u1 - u0) + (nv - v).abs() / (v1 - v0);
                    (u, v) = (nu, nv);
                    if moved < 1e-13 {
                        break;
                    }
                }
                let (s, du, dv) = frame(u, v)?;
                (s, unit(cross(du, dv))?)
            }
        })
    }
    /// The surface at its own parameters, as the file's curves on surfaces use them (lengths in
    /// metres).
    fn at(&self, u: f64, v: f64) -> Option<V3> {
        let ring = |z: V3, x: V3, a: f64| add(mul(x, a.cos()), mul(cross(z, x), a.sin()));
        Some(match self {
            Sf::Plane(o, z, x) => add(*o, add(mul(*x, u * MM), mul(cross(*z, *x), v * MM))),
            Sf::Cylinder(o, z, x, rad) => add(*o, add(mul(ring(*z, *x, u), *rad), mul(*z, v * MM))),
            Sf::Cone(o, z, x, rad, a) => add(*o, add(mul(ring(*z, *x, u), rad + v * MM * a.tan()), mul(*z, v * MM))),
            Sf::Sphere(o, z, x, rad) => add(*o, add(mul(ring(*z, *x, u), rad * v.cos()), mul(*z, rad * v.sin()))),
            Sf::Torus(o, z, x, big, small) => add(*o, add(mul(ring(*z, *x, u), big + small * v.cos()), mul(*z, small * v.sin()))),
            Sf::Net(n) => return n.at(u, v),
            Sf::Swept(c, d) => add(natural(c, u)?, mul(*d, v * MM)),
            Sf::Spun(c, o, z) => {
                let w = sub(natural(c, u)?, *o);
                let h = mul(*z, dot(w, *z));
                let q = sub(w, h);
                add(*o, add(h, add(mul(q, v.cos()), mul(cross(*z, q), v.sin()))))
            }
            Sf::Off(s, d) => {
                let (q, n) = s.foot(s.at(u, v)?)?;
                add(q, mul(n, *d))
            }
        })
    }
}

/// A curve at the file's own parameter (metres along a line, a spline's knots).
fn natural(c: &Cv, t: f64) -> Option<V3> {
    match c {
        Cv::Line(..) => c.at(t * MM),
        Cv::Conic(..) => c.at(t),
        Cv::Spline(s) => s.at(t),
    }
}

fn cv_step(c: &Cv) -> f64 {
    if matches!(c, Cv::Line(..)) { 1e-3 } else { 1e-5 }
}

/// Parameters to search for the nearest point to `p`.
fn cv_range(c: &Cv, p: V3) -> (f64, f64) {
    match c {
        Cv::Line(o, _) => {
            let l = norm(sub(p, *o)) + 1.0;
            (-2.0 * l, 2.0 * l)
        }
        Cv::Conic(..) => (-PI, PI),
        Cv::Spline(_) => (0.0, 1.0),
    }
}

fn nearest(f: impl Fn(f64) -> Option<V3>, (a, b): (f64, f64), p: V3) -> Option<f64> {
    let d = |t: f64| f(t).map_or(f64::INFINITY, |q| norm(sub(q, p)));
    let n = 128;
    let at = |i: f64| a + (b - a) * i / n as f64;
    let i = (0..=n).min_by(|x, y| d(at(*x as f64)).total_cmp(&d(at(*y as f64))))? as f64;
    let (mut lo, mut hi) = (at(i - 1.0), at(i + 1.0));
    for _ in 0..80 {
        let (x, y) = (lo + (hi - lo) / 3.0, hi - (hi - lo) / 3.0);
        if d(x) < d(y) { hi = y } else { lo = x }
    }
    Some((lo + hi) * 0.5)
}

type Known = HashMap<(u32, [u64; 12]), (Sf, bool)>;

struct Tr<'a> {
    f: &'a File,
    /// Surfaces read already in this file, by node and place: every edge where two of them meet
    /// asks for both.
    known: std::cell::RefCell<Known>,
    o: Out,
    warnings: Vec<String>,
}

/// An edge written for one placement: its id and samples from start to end.
#[derive(Clone)]
struct Edge {
    id: u64,
    pts: Vec<V3>,
}

/// What one placed body shares between its faces.
#[derive(Default)]
struct Shared {
    edges: HashMap<u32, Edge>,
    vertices: HashMap<u32, (u64, V3)>,
}

impl<'a> Tr<'a> {
    fn warn(&mut self, s: String) {
        if self.warnings.len() < 200 {
            self.warnings.push(s);
        }
    }
    fn n(&self, i: u32) -> Option<&'a Node> {
        self.f.nodes.get(&i)
    }
    fn need(&self, i: u32, what: &str) -> R<&'a Node> {
        self.n(i).ok_or_else(|| format!("missing {what}"))
    }
    /// Nodes linked by `next`.
    fn chain(&self, mut i: u32, next: &str) -> Vec<u32> {
        let mut out = Vec::new();
        let mut seen = HashSet::new();
        while let Some(n) = self.n(i) {
            if !seen.insert(i) || out.len() >= MAX_CHAIN {
                break;
            }
            out.push(i);
            i = n.ptr(next);
        }
        out
    }

    fn spline(&self, nurbs: u32, data: impl Fn(&[f64]) -> Option<[f64; 4]>) -> R<Spl> {
        let n = self.need(nurbs, "B-spline")?;
        let deg = n.f("degree").filter(|d| (1.0..=64.0).contains(d)).ok_or("bad B-spline degree")? as usize;
        let dim = n.f("vertex_dim").filter(|d| (2.0..=4.0).contains(d)).ok_or("bad B-spline dimension")? as usize;
        let ctrl: Option<Vec<[f64; 4]>> =
            self.need(n.ptr("bspline_vertices"), "B-spline vertices")?.all("vertices").chunks_exact(dim).map(data).collect();
        let ctrl = ctrl.ok_or("bad B-spline vertices")?;
        let knots = self.knots(n.ptr("knots"), n.ptr("knot_mult"))?;
        if ctrl.len() <= deg || knots.len() != ctrl.len() + deg + 1 || ctrl.iter().flatten().any(|x| !x.is_finite()) {
            return Err("B-spline whose knots and vertices do not match".into());
        }
        Ok(Spl { deg, knots, ctrl })
    }
    fn knots(&self, set: u32, mult: u32) -> R<Vec<f64>> {
        let (k, m) = (self.need(set, "knots")?.all("knots"), self.need(mult, "knot multiplicities")?.all("mult"));
        let mut out = Vec::new();
        // Entries past the knots in use have no value and no multiplicity.
        for (k, m) in k.iter().zip(m).filter(|(_, m)| **m != 0.0) {
            if !k.is_finite() || !(0.0..=65.0).contains(m) || out.last().is_some_and(|l| l > k) {
                return Err("bad knots".into());
            }
            out.extend(std::iter::repeat_n(*k, *m as usize));
        }
        Ok(out)
    }

    fn curve(&self, i: u32, x: &Place, depth: usize) -> R<Cv> {
        if depth > MAX_DEPTH {
            return Err("curves nested too deeply".into());
        }
        let n = self.need(i, "curve")?;
        let v = |name: &str| n.v(name).ok_or_else(|| format!("curve without {name}"));
        let dir = |name: &str| v(name).and_then(|d| unit(x.dir(d)).ok_or_else(|| "zero direction".to_string()));
        let len = |name: &str| n.f(name).map(|a| a * MM).filter(|a| *a > 0.0).ok_or_else(|| format!("curve with a bad {name}"));
        Ok(match n.kind {
            30 => Cv::Line(x.point(v("pvec")?), dir("direction")?),
            31 => {
                let rad = len("radius")?;
                Cv::Conic(x.point(v("centre")?), dir("normal")?, dir("x_axis")?, rad, rad)
            }
            32 => Cv::Conic(x.point(v("centre")?), dir("normal")?, dir("x_axis")?, len("major_radius")?, len("minor_radius")?),
            38 => {
                let chart = self.need(n.ptr("chart"), "intersection chart")?;
                let mut pts: Vec<V3> = chart.all("hvec").chunks_exact(3).map(|p| [p[0], p[1], p[2]]).collect();
                let end = |name: &str| {
                    let l = self.n(n.ptr(name))?;
                    let p = l.all("hvec").get(..3)?;
                    Some((l.ch("type"), [p[0], p[1], p[2]]))
                };
                match (end("start"), end("end")) {
                    (Some((b'H', _)), _) | (_, Some((b'H', _))) => {
                        if let (Some(a), Some(b)) = (pts.first().copied(), pts.last())
                            && norm(sub(a, *b)) > 1e-10
                        {
                            pts.push(a);
                        }
                    }
                    (a, b) => {
                        if let (Some((_, p)), Some(q)) = (a, pts.first())
                            && norm(sub(p, *q)) > 1e-10
                        {
                            pts.insert(0, p);
                        }
                        if let (Some((_, p)), Some(q)) = (b, pts.last())
                            && norm(sub(p, *q)) > 1e-10
                        {
                            pts.push(p);
                        }
                    }
                }
                let pts: Vec<V3> = pts.into_iter().map(|p| x.point(p)).collect();
                Cv::Spline(through(&self.dense(&pts, n, x, depth)).ok_or("intersection curve without points")?)
            }
            133 => self.curve(n.ptr("basis_curve"), x, depth + 1)?,
            134 => {
                let nurbs = n.ptr("nurbs");
                let rational = self.n(nurbs).is_some_and(|n| n.f("vertex_dim") == Some(4.0));
                let s = self.spline(nurbs, |c| match c {
                    [a, b, d, w] if rational && *w > 0.0 => Some(homogeneous(x, [*a / w, *b / w, *d / w], *w)),
                    [a, b, d] => Some(homogeneous(x, [*a, *b, *d], 1.0)),
                    _ => None,
                })?;
                Cv::Spline(s.clamped())
            }
            137 => {
                let s = self.surface(n.ptr("surface"), x, depth + 1)?.0;
                let c = self.need(n.ptr("b_curve"), "curve on a surface")?;
                let c = if c.kind == 133 { self.need(c.ptr("basis_curve"), "curve on a surface")? } else { c };
                let p = self
                    .spline(c.ptr("nurbs"), |c| match c {
                        [u, v] => Some([*u, *v, 0.0, 1.0]),
                        [u, v, w] if *w > 0.0 => Some([*u, *v, 0.0, *w]),
                        _ => None,
                    })?
                    .clamped();
                let (a, b) = p.range();
                let spans = p.ctrl.len().saturating_sub(p.deg).clamp(1, 400);
                let m = (spans * 8).max(24);
                let pts: Option<Vec<V3>> = (0..=m).map(|i| p.at(a + (b - a) * i as f64 / m as f64).and_then(|q| s.at(q[0], q[1]))).collect();
                Cv::Spline(through(&pts.ok_or("curve on a surface could not be evaluated")?).ok_or("curve on a surface without points")?)
            }
            k => return Err(format!("curve type {k} is not supported")),
        })
    }

    /// An intersection curve's chart with points between its own where it bends, on both surfaces.
    fn dense(&self, pts: &[V3], n: &Node, x: &Place, depth: usize) -> Vec<V3> {
        let two: Vec<Sf> = n.ptrs("surface").iter().filter_map(|s| self.surface(*s, x, depth + 1).ok().map(|s| s.0)).collect();
        let [a, b] = two.as_slice() else { return pts.to_vec() };
        let mut out: Vec<V3> = pts.first().copied().into_iter().collect();
        for w in pts.windows(2) {
            // A step that cannot be followed stays as it is.
            let had = out.len();
            if out.len() > 20_000 || !track(a, b, w[0], w[1], 0, &mut out) {
                out.truncate(had);
            }
            out.push(w[1]);
        }
        out
    }

    /// A surface and whether its sense is `+`.
    fn surface(&self, i: u32, x: &Place, depth: usize) -> R<(Sf, bool)> {
        let ([a, b, c], d) = (x.0, x.1);
        let place = [a, b, c, d].map(|v| v.map(f64::to_bits));
        let mut key = [0; 12];
        for (k, v) in key.iter_mut().zip(place.iter().flatten()) {
            *k = *v;
        }
        if let Some(s) = self.known.borrow().get(&(i, key)) {
            return Ok(s.clone());
        }
        let s = self.surface_new(i, x, depth)?;
        self.known.borrow_mut().insert((i, key), s.clone());
        Ok(s)
    }
    fn surface_new(&self, i: u32, x: &Place, depth: usize) -> R<(Sf, bool)> {
        if depth > MAX_DEPTH {
            return Err("surfaces nested too deeply".into());
        }
        let n = self.need(i, "surface")?;
        let v = |name: &str| n.v(name).ok_or_else(|| format!("surface without {name}"));
        let dir = |name: &str| v(name).and_then(|d| unit(x.dir(d)).ok_or_else(|| "zero direction".to_string()));
        let len = |name: &str| n.f(name).map(|a| a * MM).ok_or_else(|| format!("surface without {name}"));
        let s = match n.kind {
            50 => Sf::Plane(x.point(v("pvec")?), dir("normal")?, dir("x_axis")?),
            51 => Sf::Cylinder(x.point(v("pvec")?), dir("axis")?, dir("x_axis")?, len("radius")?.abs()),
            52 => {
                let (a, b) = (n.f("sin_half_angle").ok_or("cone without an angle")?, n.f("cos_half_angle").ok_or("cone without an angle")?);
                let half = a.atan2(b);
                // The cone widens along its axis (NX; the format reference says against it).
                let axis = dir("axis")?;
                let (axis, half) = if half < 0.0 { (mul(axis, -1.0), -half) } else { (axis, half) };
                Sf::Cone(x.point(v("pvec")?), axis, dir("x_axis")?, len("radius")?.abs(), half)
            }
            53 => Sf::Sphere(x.point(v("centre")?), dir("axis")?, dir("x_axis")?, len("radius")?.abs()),
            // A lemon: the inner side of a torus that crosses its axis.
            54 if n.f("major_radius").is_some_and(|r| r < 0.0) => return Err("a torus that crosses its axis is not supported".into()),
            54 => Sf::Torus(x.point(v("centre")?), dir("axis")?, dir("x_axis")?, len("major_radius")?, len("minor_radius")?.abs()),
            60 => {
                let (s, plus) = self.surface(n.ptr("surface"), x, depth + 1)?;
                let d = len("offset")? * if plus { 1.0 } else { -1.0 };
                match s {
                    Sf::Plane(o, z, a) => Sf::Plane(add(o, mul(z, d)), z, a),
                    Sf::Cylinder(o, z, a, rad) if rad + d > 0.0 => Sf::Cylinder(o, z, a, rad + d),
                    Sf::Sphere(o, z, a, rad) if rad + d > 0.0 => Sf::Sphere(o, z, a, rad + d),
                    Sf::Torus(o, z, a, big, small) if small + d > 0.0 => Sf::Torus(o, z, a, big, small + d),
                    s => Sf::Off(Box::new(s), d),
                }
            }
            67 => Sf::Swept(self.curve(n.ptr("section"), x, depth + 1)?, dir("sweep")?),
            68 => Sf::Spun(self.curve(n.ptr("profile"), x, depth + 1)?, x.point(v("base")?), dir("axis")?),
            124 => {
                let b = self.need(n.ptr("nurbs"), "B-surface")?;
                let int = |name: &str, max: f64| b.f(name).filter(|d| (1.0..=max).contains(d)).map(|d| d as usize).ok_or("bad B-surface");
                let (du, dv) = (int("u_degree", 64.0)?, int("v_degree", 64.0)?);
                let (nu, nv) = (int("n_u_vertices", 1e6)?, int("n_v_vertices", 1e6)?);
                let dim = int("vertex_dim", 4.0)?;
                let pts = self.need(b.ptr("bspline_vertices"), "B-surface vertices")?.all("vertices");
                let (ku, kv) = (self.knots(b.ptr("u_knots"), b.ptr("u_knot_mult"))?, self.knots(b.ptr("v_knots"), b.ptr("v_knot_mult"))?);
                if dim < 3
                    || nu.checked_mul(nv).and_then(|k| k.checked_mul(dim)) != Some(pts.len())
                    || ku.len() != nu + du + 1
                    || kv.len() != nv + dv + 1
                    || nu <= du
                    || nv <= dv
                {
                    return Err("B-surface whose knots and vertices do not match".into());
                }
                let mut rows = Vec::with_capacity(nu);
                for row in pts.chunks_exact(nv * dim) {
                    let row: Option<Vec<[f64; 4]>> = row
                        .chunks_exact(dim)
                        .map(|c| match c {
                            [a, b, d, w] if *w > 0.0 => Some(homogeneous(x, [a / w, b / w, d / w], *w)),
                            [a, b, d] => Some(homogeneous(x, [*a, *b, *d], 1.0)),
                            _ => None,
                        })
                        .collect();
                    rows.push(row.filter(|r| r.iter().flatten().all(|x| x.is_finite())).ok_or("bad B-surface vertices")?);
                }
                Sf::Net(std::rc::Rc::new(Net { deg: [du, dv], knots: [ku, kv], rows, grid: Default::default() }.clamped()))
            }
            56 => Sf::Net(std::rc::Rc::new(self.blend(n, x, depth)?)),
            k => return Err(format!("surface type {k} is not supported")),
        };
        Ok((s, n.plus()))
    }

    /// A rolling-ball blend: arcs about the spine between the two surfaces it touches.
    fn blend(&self, n: &Node, x: &Place, depth: usize) -> R<Net> {
        if n.ch("blend_type") != b'R' {
            return Err(format!("blend type '{}' is not supported", char::from(n.ch("blend_type"))));
        }
        let sides: Vec<Sf> = n.ptrs("surface").iter().map(|s| self.surface(*s, x, depth + 1).map(|s| s.0)).collect::<R<_>>()?;
        let [a, b] = sides.as_slice() else { return Err("blend without two surfaces".into()) };
        let rad = n.all("range").first().copied().filter(|x| x.is_finite() && *x != 0.0).ok_or("blend without a radius")?.abs() * MM;
        let spine = self.curve(n.ptr("spine"), x, depth + 1)?;
        let (t0, t1, m) = match &spine {
            // A straight or round spine: long enough for any face on it.
            Cv::Line(..) => {
                let (lo, hi) = self.reach(n, x, &spine);
                (lo, hi, 1)
            }
            Cv::Conic(..) => (0.0, TAU, 48),
            Cv::Spline(s) => (0.0, 1.0, (s.ctrl.len()).clamp(8, 600)),
        };
        let mut us = Vec::new();
        let mut rows = Vec::new();
        for i in 0..=m {
            let t = t0 + (t1 - t0) * i as f64 / m as f64;
            let c = spine.at(t).ok_or("blend spine could not be evaluated")?;
            let touch = |s: &Sf| s.foot(c).map(|f| f.0).ok_or("blend without a contact point");
            let (p, q) = (touch(a)?, touch(b)?);
            let (dp, dq) = (unit(sub(p, c)).ok_or("blend touching its spine")?, unit(sub(q, c)).ok_or("blend touching its spine")?);
            let half = dot(dp, dq).clamp(-1.0, 1.0).acos() * 0.5;
            if half > 1.5 {
                return Err("blend wider than half a turn".into());
            }
            let w = half.cos();
            let e = |d: V3| add(c, mul(d, rad));
            let mid = add(c, mul(unit(add(dp, dq)).ok_or("bad blend")?, rad / w));
            let h = |p: V3, w: f64| [p[0] * w, p[1] * w, p[2] * w, w];
            us.push(t);
            rows.push(vec![h(e(dp), 1.0), h(mid, w), h(e(dq), 1.0)]);
        }
        Net::skin(&us, rows, 2, vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0]).ok_or_else(|| "blend could not be built".into())
    }

    /// The part of a straight spine beside all vertices of the file.
    fn reach(&self, _n: &Node, x: &Place, spine: &Cv) -> (f64, f64) {
        let mut out = (f64::INFINITY, f64::NEG_INFINITY);
        for n in self.f.nodes.values().filter(|n| n.kind == 29) {
            if let Some(p) = n.v("pvec") {
                let t = spine.param(x.point(p));
                out = (out.0.min(t), out.1.max(t));
            }
        }
        if out.0 < out.1 { (out.0 - 1.0, out.1 + 1.0) } else { (-1000.0, 1000.0) }
    }

    fn write_surface(&mut self, s: &Sf, extent: &[V3]) -> R<u64> {
        let o = &mut self.o;
        Ok(match s {
            Sf::Plane(p, z, x) => {
                let f = o.placement(*p, *z, *x);
                o.add(format!("PLANE('',#{f})"))
            }
            Sf::Cylinder(p, z, x, rad) => {
                let f = o.placement(*p, *z, *x);
                o.add(format!("CYLINDRICAL_SURFACE('',#{f},{})", r(*rad)))
            }
            Sf::Cone(p, z, x, rad, a) => {
                let f = o.placement(*p, *z, *x);
                o.add(format!("CONICAL_SURFACE('',#{f},{},{})", r(*rad), r(*a)))
            }
            Sf::Sphere(p, z, x, rad) => {
                let f = o.placement(*p, *z, *x);
                o.add(format!("SPHERICAL_SURFACE('',#{f},{})", r(*rad)))
            }
            Sf::Torus(p, z, x, big, small) => {
                let f = o.placement(*p, *z, *x);
                o.add(format!("TOROIDAL_SURFACE('',#{f},{},{})", r(*big), r(*small)))
            }
            Sf::Net(n) => write_net(o, n),
            Sf::Swept(c, d) => {
                let (c, d) = (c.write(o), o.dir(*d));
                let v = o.add(format!("VECTOR('',#{d},1.)"));
                o.add(format!("SURFACE_OF_LINEAR_EXTRUSION('',#{c},#{v})"))
            }
            Sf::Spun(c, p, z) => {
                let (c, p, z) = (c.write(o), o.point(*p), o.dir(*z));
                let a = o.add(format!("AXIS1_PLACEMENT('',#{p},#{z})"));
                o.add(format!("SURFACE_OF_REVOLUTION('',#{c},#{a})"))
            }
            Sf::Off(inner, d) => {
                let g = 40;
                let grid = |f: &dyn Fn(f64, f64) -> Option<V3>, u: (f64, f64), v: (f64, f64)| -> Option<Net> {
                    let us: Vec<f64> = (0..=g).map(|i| u.0 + (u.1 - u.0) * i as f64 / g as f64).collect();
                    let vs: Vec<f64> = (0..=g).map(|i| v.0 + (v.1 - v.0) * i as f64 / g as f64).collect();
                    let pts: Option<Vec<Vec<V3>>> = us
                        .iter()
                        .map(|u| {
                            vs.iter()
                                .map(|v| {
                                    let (q, n) = inner.foot(f(*u, *v)?)?;
                                    Some(add(q, mul(n, *d)))
                                })
                                .collect()
                        })
                        .collect();
                    Net::through(&us, &vs, &pts?)
                };
                let net = match &**inner {
                    Sf::Net(n) => {
                        let [u, v] = n.range();
                        grid(&|u, v| n.at(u, v), u, v)
                    }
                    Sf::Swept(c, z) => {
                        let hs = extent.iter().map(|p| dot(*p, *z));
                        let (lo, hi) = hs.fold((f64::INFINITY, f64::NEG_INFINITY), |a, h| (a.0.min(h), a.1.max(h)));
                        let u = if matches!(c, Cv::Line(..)) { return Err("offset of a flat swept surface".into()) } else { cv_range(c, [0.0; 3]) };
                        grid(&|u, v| c.at(u).map(|p| add(p, mul(*z, v - dot(p, *z)))), u, (lo - 1.0, hi + 1.0))
                    }
                    Sf::Cone(p, z, x, rad, a) => {
                        // Still a cone, moved along its axis.
                        let r1 = rad + d / a.cos();
                        let (p, r1) = if r1 >= 0.0 { (*p, r1) } else { (add(*p, mul(*z, -r1 / a.tan())), 0.0) };
                        let f = o.placement(p, *z, *x);
                        return Ok(o.add(format!("CONICAL_SURFACE('',#{f},{},{})", r(r1), r(*a))));
                    }
                    _ => None,
                };
                write_net(o, &net.ok_or("offset surface could not be built")?)
            }
        })
    }

    fn vertex(&mut self, i: u32, x: &Place, sh: &mut Shared) -> R<(u64, V3)> {
        if let Some(v) = sh.vertices.get(&i) {
            return Ok(*v);
        }
        let p = x.point(self.need(self.need(i, "vertex")?.ptr("point"), "point")?.v("pvec").ok_or("point without coordinates")?);
        let c = self.o.point(p);
        let v = (self.o.add(format!("VERTEX_POINT('',#{c})")), p);
        sh.vertices.insert(i, v);
        Ok(v)
    }

    fn edge(&mut self, i: u32, x: &Place, sh: &mut Shared) -> R<Edge> {
        if let Some(e) = sh.edges.get(&i) {
            return Ok(e.clone());
        }
        let n = self.need(i, "edge")?;
        let fins: Vec<&Node> = self.chain(n.ptr("halfedge"), "other").into_iter().filter_map(|f| self.n(f)).collect();
        // A fin ends at its vertex: the forward one at the edge's end, the backward one at its start.
        let end = |plus: bool| fins.iter().filter(|f| f.plus() == plus).map(|f| f.ptr("vertex")).find(|v| *v != 0);
        let back = |plus: bool| {
            fins.iter().filter(|f| f.plus() == plus).filter_map(|f| self.n(f.ptr("backward"))).map(|f| f.ptr("vertex")).find(|v| *v != 0)
        };
        let (start, stop) = (end(false).or_else(|| back(true)), end(true).or_else(|| back(false)));
        // A tolerant edge has no curve of its own; its fins do.
        let mut from_fin = None;
        let ci = match n.ptr("curve") {
            0 => {
                let f = fins.iter().find(|f| f.ptr("curve") != 0).ok_or("edge without a curve")?;
                from_fin = Some(f.plus());
                f.ptr("curve")
            }
            c => c,
        };
        let cn = self.need(ci, "curve")?;
        let mut same = cn.plus();
        // A trimmed curve runs from its first point to its second, against the curve under it when
        // that one has the opposite sense (its parameters then fall).
        if cn.kind == 133
            && let (Some(p), Some(q)) = (cn.f("parm_1"), cn.f("parm_2"))
            && q < p
        {
            same = !same;
        }
        if from_fin == Some(false) {
            same = !same;
        }
        let mut c = self.curve(ci, x, 0)?;
        let (a, b) = match (start, stop) {
            (Some(a), Some(b)) => (self.vertex(a, x, sh)?, self.vertex(b, x, sh)?),
            (None, None) => {
                let p = c.at(0.0).ok_or("edge without a start")?;
                let q = self.o.point(p);
                let v = (self.o.add(format!("VERTEX_POINT('',#{q})")), p);
                (v, v)
            }
            (Some(v), None) | (None, Some(v)) => {
                let v = self.vertex(v, x, sh)?;
                (v, v)
            }
        };
        // A curve that misses the edge's own ends (one drawn in a surface's parameters, on a
        // surface rebuilt here with others) gives way to the line where the edge's faces meet.
        let mut lost = false;
        let miss = |p: V3| c.at(c.param(p)).map_or(f64::INFINITY, |q| norm(sub(p, q)));
        if matches!(c, Cv::Spline(_)) && start != stop && miss(a.1).max(miss(b.1)) > 5e-3 {
            let sides: Vec<Sf> = fins
                .iter()
                .filter_map(|f| self.n(self.n(f.ptr("loop"))?.ptr("face")))
                .filter_map(|f| self.surface(f.ptr("surface"), x, 0).ok())
                .map(|s| s.0)
                .collect();
            let mut pts = vec![a.1];
            let met = matches!(sides.as_slice(), [p, q] if track(p, q, a.1, b.1, 0, &mut pts));
            pts.push(b.1);
            // The curve of the face on the other side of a tolerant edge.
            let other = || {
                fins.iter().filter(|f| f.ptr("curve") != 0 && f.ptr("curve") != ci).find_map(|f| {
                    let k = self.curve(f.ptr("curve"), x, 0).ok()?;
                    let miss = |p: V3| k.at(k.param(p)).map_or(f64::INFINITY, |q| norm(sub(p, q)));
                    (miss(a.1).max(miss(b.1)) < 5e-2).then_some(k)
                })
            };
            if met && let Some(s) = through(&pts) {
                c = Cv::Spline(s);
                same = true;
            } else if miss(a.1).max(miss(b.1)) > 5e-2 {
                if let Some(k) = other() {
                    let along = k.between(a.1, b.1, 24);
                    let back: Vec<V3> = k.between(b.1, a.1, 24).into_iter().rev().collect();
                    let len = |p: &[V3]| p.windows(2).map(|w| norm(sub(w[1], w[0]))).sum::<f64>();
                    if let Some(s) = through(if len(&along) <= len(&back) { &along } else { &back }) {
                        c = Cv::Spline(s);
                        same = true;
                    }
                } else if let Some(d) = unit(sub(b.1, a.1)) {
                    c = Cv::Line(a.1, d);
                    same = true;
                    lost = true;
                }
            }
        }
        if lost {
            self.warn("an edge whose curve could not be followed was drawn straight".into());
        }
        let pts = if same { c.between(a.1, b.1, 12) } else { c.between(b.1, a.1, 12).into_iter().rev().collect() };
        let c = c.write(&mut self.o);
        let id = self.o.add(format!("EDGE_CURVE('',#{},#{},#{c},{})", a.0, b.0, if same { ".T." } else { ".F." }));
        let e = Edge { id, pts };
        sh.edges.insert(i, e.clone());
        Ok(e)
    }

    /// A face, seen from its front or its back; its id and colour.
    fn face(&mut self, i: u32, back: bool, x: &Place, sh: &mut Shared) -> R<(u64, Option<[f32; 3]>)> {
        let n = self.need(i, "face")?;
        let given = self.surface(n.ptr("surface"), x, 0);
        let mut loops: Vec<Vec<(Edge, bool)>> = Vec::new();
        for l in self.chain(n.ptr("loop"), "next") {
            let first = self.need(l, "loop")?.ptr("halfedge");
            let mut run = Vec::new();
            for f in self.chain(first, "forward") {
                let f = self.need(f, "fin")?;
                if f.ptr("edge") != 0 {
                    run.push((self.edge(f.ptr("edge"), x, sh)?, f.plus()));
                }
            }
            if !run.is_empty() {
                loops.push(run);
            }
        }
        let extent: Vec<V3> = loops.iter().flatten().flat_map(|(e, _)| e.pts.iter().copied()).collect();
        let (s, plus) = match given {
            Ok(g) => g,
            // A surface not known here on a face of three or four sides: spanned between them.
            Err(e) => match spanned(&loops) {
                Some(net) => {
                    self.warn(format!("a face was rebuilt from its edges ({e})"));
                    (Sf::Net(std::rc::Rc::new(net)), n.plus())
                }
                None => return Err(e),
            },
        };
        let mut sense = n.plus() == plus;
        // Which way a cone widens is taken from its edges: writers disagree with the format
        // reference on where its axis points.
        let s = match s {
            Sf::Cone(p, z, x, rad, half) => {
                let other = Sf::Cone(p, mul(z, -1.0), x, rad, half);
                let here = Sf::Cone(p, z, x, rad, half);
                let off = |c: &Sf| extent.iter().filter_map(|p| c.foot(*p).map(|f| norm(sub(f.0, *p)))).fold(0.0, f64::max);
                if off(&other) < off(&here) { other } else { here }
            }
            s => s,
        };
        // A cone's normal and a built surface's are told from the boundary, which runs with the
        // face on its left: files and their readers disagree on which way these point.
        if matches!(s, Sf::Cone(..) | Sf::Net(_) | Sf::Spun(..) | Sf::Off(..))
            && let Some(v) = vote(&s, &loops, &extent)
        {
            sense = v;
        }
        // The normal of STEP's surface of revolution is the other way.
        if matches!(s, Sf::Spun(..)) {
            sense = !sense;
        }
        let id = self.write_surface(&s, &extent)?;
        let mut bounds = Vec::new();
        for l in &loops {
            let oes: Vec<String> = l
                .iter()
                .map(|(e, d)| format!("#{}", self.o.add(format!("ORIENTED_EDGE('',*,*,#{},{})", e.id, if *d { ".T." } else { ".F." }))))
                .collect();
            bounds.push(self.bound(&oes, back));
        }
        if bounds.is_empty() {
            let oes = self.seams(&s)?;
            bounds.push(self.bound(&oes, back));
        }
        let id = self.o.add(format!("ADVANCED_FACE('',({}),#{id},{})", bounds.join(","), if sense != back { ".T." } else { ".F." }));
        Ok((id, self.colour(n)))
    }

    fn bound(&mut self, oes: &[String], back: bool) -> String {
        let l = self.o.add(format!("EDGE_LOOP('',({}))", oes.join(",")));
        format!("#{}", self.o.add(format!("FACE_BOUND('',#{l},{})", if back { ".F." } else { ".T." })))
    }

    /// The seam of a whole closed surface, which has no edges of its own: out and back.
    fn seams(&mut self, s: &Sf) -> R<Vec<String>> {
        let o = &mut self.o;
        let vertex = |o: &mut Out, p: V3| {
            let c = o.point(p);
            o.add(format!("VERTEX_POINT('',#{c})"))
        };
        let oe = |o: &mut Out, e: u64, d: bool| format!("#{}", o.add(format!("ORIENTED_EDGE('',*,*,#{e},{})", if d { ".T." } else { ".F." })));
        match s {
            Sf::Sphere(c, z, x, rad) => {
                let (a, b) = (vertex(o, sub(*c, mul(*z, *rad))), vertex(o, add(*c, mul(*z, *rad))));
                let k = Cv::Conic(*c, cross(*x, *z), *x, *rad, *rad).write(o);
                let e = o.add(format!("EDGE_CURVE('',#{a},#{b},#{k},.T.)"));
                Ok(vec![oe(o, e, true), oe(o, e, false)])
            }
            Sf::Torus(c, z, x, big, small) if *big > *small => {
                let m = add(*c, mul(*x, *big));
                let p = add(*c, mul(*x, big + small));
                let v = vertex(o, p);
                let around = Cv::Conic(*c, *z, *x, big + small, big + small).write(o);
                let tube = Cv::Conic(m, cross(*x, *z), *x, *small, *small).write(o);
                let (a, b) = (o.add(format!("EDGE_CURVE('',#{v},#{v},#{around},.T.)")), o.add(format!("EDGE_CURVE('',#{v},#{v},#{tube},.T.)")));
                Ok(vec![oe(o, a, true), oe(o, b, true), oe(o, a, false), oe(o, b, false)])
            }
            _ => Err("a face without edges on this surface is not supported".into()),
        }
    }

    /// The attributes on a node with the definition named `name`.
    fn attribute(&self, n: &Node, name: &str) -> Option<&'a Node> {
        self.chain(n.ptr("attributes_features"), "next").into_iter().filter_map(|a| self.n(a)).filter(|a| a.kind == 81).find(|a| {
            self.n(a.ptr("definition")).and_then(|d| self.n(d.ptr("identifier"))).is_some_and(|i| {
                let s: String = i.all("string").iter().map(|c| char::from(*c as u8)).collect();
                s == name
            })
        })
    }
    fn colour(&self, n: &Node) -> Option<[f32; 3]> {
        let a = self.attribute(n, "SDL/TYSA_COLOUR").or_else(|| self.attribute(n, "SDL/TYSA_COLOUR_2"))?;
        match self.n(*a.ptrs("fields").first()?)?.all("values") {
            [r, g, b, ..] if r.is_finite() && g.is_finite() && b.is_finite() => Some([*r, *g, *b].map(|c| c.clamp(0.0, 1.0) as f32)),
            _ => None,
        }
    }
    fn name(&self, n: &Node) -> Option<String> {
        let text = |a: &Node| -> Option<String> {
            let v = self.n(*a.ptrs("fields").first()?)?;
            let units: Vec<u16> = v.all("values").iter().filter(|c| c.is_finite()).map(|c| *c as u16).collect();
            let s = if v.kind == 98 {
                String::from_utf16_lossy(&units)
            } else {
                String::from_utf8_lossy(&units.iter().map(|c| *c as u8).collect::<Vec<_>>()).to_string()
            };
            let s: String = s.chars().filter(|c| !c.is_control()).take(128).collect();
            (!s.trim().is_empty()).then(|| s.trim().to_string())
        };
        self.attribute(n, "SDL/TYSA_UNAME").and_then(text).or_else(|| self.attribute(n, "SDL/TYSA_NAME").and_then(text))
    }

    /// Parts under a node with their places: bodies, and the bodies of an assembly's instances.
    fn parts(&mut self, i: u32, x: Place, depth: usize, out: &mut Vec<(u32, Place)>) {
        if depth > MAX_DEPTH || out.len() > 100_000 {
            return;
        }
        let Some(n) = self.n(i) else { return };
        match n.kind {
            12 => out.push((i, x)),
            10 => {
                for s in self.chain(n.ptr("sub_instance"), "next_in_part") {
                    let Some(s) = self.n(s) else { continue };
                    let t = match self.n(s.ptr("transform")) {
                        None => Place::HOME,
                        Some(t) => {
                            let m = t.all("rotation_matrix");
                            let scale = t.f("scale").unwrap_or(1.0);
                            let [a, b, c, d, e, f, g, h, k] = m else { continue };
                            let cols = [[*a, *d, *g], [*b, *e, *h], [*c, *f, *k]];
                            let det = dot(cross(cols[0], cols[1]), cols[2]);
                            if (det - 1.0).abs() > 1e-6 || (scale - 1.0).abs() > 1e-9 {
                                self.warn("a mirrored or scaled part of the assembly was left out".into());
                                continue;
                            }
                            Place(cols, mul(t.v("translation_vector").unwrap_or([0.0; 3]), MM))
                        }
                    };
                    self.parts(s.ptr("part"), x.then(&t), depth + 1, out);
                }
            }
            74 => {
                for p in n.ptrs("entries") {
                    self.parts(p, x, depth + 1, out);
                }
                self.parts(n.ptr("next_block"), x, depth + 1, out);
            }
            101 => {
                for a in self.chain(n.ptr("assembly"), "next") {
                    self.parts(a, x, depth + 1, out);
                }
                if out.is_empty() {
                    for b in self.chain(n.ptr("body"), "next") {
                        self.parts(b, x, depth + 1, out);
                    }
                }
            }
            _ => {}
        }
    }

    /// A body as STEP items.
    fn body(&mut self, i: u32, x: &Place, label: &str, styles: &mut Vec<(u64, [f32; 3])>) -> Vec<u64> {
        let Some(n) = self.n(i) else { return Vec::new() };
        let mut sh = Shared::default();
        let mut items = Vec::new();
        let regions = self.chain(n.ptr("region"), "next");
        let solid = |t: &Self, r: &u32| t.n(*r).is_some_and(|r| r.ch("type") == b'S');
        let any_solid = regions.iter().any(|r| solid(self, r));
        let mut faces_seen = HashSet::new();
        let mut lost = 0usize;
        let mut why = String::new();
        let colour = self.colour(n);
        let regions: Vec<u32> = regions.into_iter().filter(|r| !any_solid || solid(self, r)).collect();
        for rg in &regions {
            let Some(rn) = self.n(*rg) else { continue };
            let mut shells: Vec<(f64, u64)> = Vec::new();
            for s in self.chain(rn.ptr("shell"), "next") {
                let Some(s) = self.n(s) else { continue };
                let mut faces: Vec<(u32, bool)> = self.chain(s.ptr("face"), "next").into_iter().map(|f| (f, false)).collect();
                faces.extend(self.chain(s.ptr("front_face"), "next_front").into_iter().map(|f| (f, true)));
                let mut ids = Vec::new();
                let mut at = Vec::new();
                for (f, back) in faces {
                    if !any_solid && !faces_seen.insert(f) {
                        continue;
                    }
                    match self.face(f, back && any_solid, x, &mut sh) {
                        Ok((id, c)) => {
                            if let Some(c) = c {
                                styles.push((id, c));
                            }
                            ids.push(format!("#{id}"));
                        }
                        Err(e) => {
                            lost += 1;
                            why = e;
                        }
                    }
                    if let Some(f) = self.n(f)
                        && let Some(first) = self.n(f.ptr("loop")).and_then(|l| self.n(l.ptr("halfedge")))
                        && let Some(e) = sh.edges.get(&first.ptr("edge"))
                    {
                        at.extend(e.pts.iter().copied());
                    }
                }
                if ids.is_empty() {
                    continue;
                }
                let kind = if any_solid { "CLOSED_SHELL" } else { "OPEN_SHELL" };
                let id = self.o.add(format!("{kind}('',({}))", ids.join(",")));
                shells.push((spread(&at), id));
            }
            // The outer shell reaches furthest; the others are voids.
            shells.sort_by(|a, b| b.0.total_cmp(&a.0));
            let Some((_, outer)) = shells.first().copied() else { continue };
            let label = label.replace('\'', "''");
            let id = if !any_solid {
                let all: Vec<String> = shells.iter().map(|s| format!("#{}", s.1)).collect();
                self.o.add(format!("SHELL_BASED_SURFACE_MODEL('{label}',({}))", all.join(",")))
            } else if shells.len() == 1 {
                self.o.add(format!("MANIFOLD_SOLID_BREP('{label}',#{outer})"))
            } else {
                let voids: Vec<String> =
                    shells.iter().skip(1).map(|s| format!("#{}", self.o.add(format!("ORIENTED_CLOSED_SHELL('',*,#{},.T.)", s.1)))).collect();
                self.o.add(format!("BREP_WITH_VOIDS('{label}',#{outer},({}))", voids.join(",")))
            };
            if let Some(c) = colour {
                styles.push((id, c));
            }
            items.push(id);
        }
        if lost > 0 {
            self.warn(format!("{label}: {lost} faces could not be read ({why})"));
        }
        if items.is_empty() && lost == 0 {
            self.warn(format!("{label}: a body without faces was left out"));
        }
        items
    }
}

fn homogeneous(x: &Place, p: V3, w: f64) -> [f64; 4] {
    let p = x.point(p);
    [p[0] * w, p[1] * w, p[2] * w, w]
}

fn write_net(o: &mut Out, n: &Net) -> u64 {
    let rows: Vec<String> = n
        .rows
        .iter()
        .map(|row| {
            let ids: Vec<String> = row
                .iter()
                .map(|c| format!("#{}", o.point(if c[3].abs() > 1e-300 { [c[0] / c[3], c[1] / c[3], c[2] / c[3]] } else { [c[0], c[1], c[2]] })))
                .collect();
            format!("({})", ids.join(","))
        })
        .collect();
    let ((mu, ku), (mv, kv)) = (knot_text(&n.knots[0]), knot_text(&n.knots[1]));
    let w: Vec<f64> = n.rows.iter().flatten().map(|c| c[3]).collect();
    let [du, dv] = n.deg;
    let rows = rows.join(",");
    if even(&w) {
        return o
            .add(format!("B_SPLINE_SURFACE_WITH_KNOTS('',{du},{dv},({rows}),.UNSPECIFIED.,.F.,.F.,.F.,({mu}),({mv}),({ku}),({kv}),.UNSPECIFIED.)"));
    }
    let w: Vec<String> = n.rows.iter().map(|row| format!("({})", row.iter().map(|c| r(c[3])).collect::<Vec<_>>().join(","))).collect();
    o.add(format!(
        "(BOUNDED_SURFACE()B_SPLINE_SURFACE({du},{dv},({rows}),.UNSPECIFIED.,.F.,.F.,.F.)B_SPLINE_SURFACE_WITH_KNOTS(({mu}),({mv}),({ku}),({kv}),.UNSPECIFIED.)GEOMETRIC_REPRESENTATION_ITEM()RATIONAL_B_SPLINE_SURFACE(({}))REPRESENTATION_ITEM('')SURFACE())",
        w.join(",")
    ))
}

/// The point where two surfaces meet nearest to `p`.
fn meet(a: &Sf, b: &Sf, mut p: V3) -> Option<V3> {
    let mut last = f64::INFINITY;
    for _ in 0..20 {
        let ((pa, na), (pb, nb)) = (a.foot(p)?, b.foot(p)?);
        // The point on both tangent planes nearest to p.
        let (da, db, m) = (dot(sub(pa, p), na), dot(sub(pb, p), nb), dot(na, nb));
        let det = 1.0 - m * m;
        if det < 1e-9 {
            return None;
        }
        let step = add(mul(na, (da - m * db) / det), mul(nb, (db - m * da) / det));
        p = add(p, step);
        last = norm(step);
        if last < 1e-9 {
            break;
        }
    }
    (last < 1e-6).then_some(p)
}

/// Points of the curve where two surfaces meet between `p` and `q` (neither end), close enough
/// that a cubic through them is the curve. False when it cannot be followed.
fn track(a: &Sf, b: &Sf, p: V3, q: V3, depth: usize, out: &mut Vec<V3>) -> bool {
    let chord = norm(sub(q, p));
    if chord < 1e-4 {
        return true;
    }
    let half = mul(add(p, q), 0.5);
    let Some(m) = meet(a, b, half) else { return false };
    let bend = norm(sub(m, half));
    if bend > 0.45 * chord {
        return false;
    }
    let on = depth < 9 && (bend > 0.01 * chord || depth == 0 && bend > 1e-5);
    if on && !track(a, b, p, m, depth + 1, out) {
        return false;
    }
    out.push(m);
    !on || track(a, b, m, q, depth + 1, out)
}

/// Diagonal of the box around points.
fn spread(p: &[V3]) -> f64 {
    let mut lo = [f64::INFINITY; 3];
    let mut hi = [f64::NEG_INFINITY; 3];
    for q in p {
        for k in 0..3 {
            lo[k] = lo[k].min(q[k]);
            hi[k] = hi[k].max(q[k]);
        }
    }
    if p.is_empty() { 0.0 } else { norm(sub(hi, lo)) }
}

/// A smooth surface through the edges of a face with one loop of three or four (a Coons patch),
/// its normal the way the loop has the face on its left.
fn spanned(loops: &[Vec<(Edge, bool)>]) -> Option<Net> {
    const N: usize = 12;
    let [l] = loops else { return None };
    let mut sides: Vec<Vec<V3>> = l.iter().map(|(e, d)| if *d { e.pts.clone() } else { e.pts.iter().rev().copied().collect() }).collect();
    if sides.len() == 3 {
        let end = *sides.last()?.last()?;
        sides.push(vec![end; N + 1]);
    }
    let [bottom, right, top, left] = sides.as_slice() else { return None };
    if sides.iter().any(|s| s.len() != N + 1) {
        return None;
    }
    let at = |s: &[V3], i: usize| s.get(i).copied().unwrap_or([0.0; 3]);
    let (p00, p10, p11, p01) = (at(bottom, 0), at(bottom, N), at(top, 0), at(top, N));
    let t: Vec<f64> = (0..=N).map(|i| i as f64 / N as f64).collect();
    let grid: Vec<Vec<V3>> = (0..=N)
        .map(|i| {
            (0..=N)
                .map(|j| {
                    let (u, v) = (i as f64 / N as f64, j as f64 / N as f64);
                    let a = add(mul(at(bottom, i), 1.0 - v), mul(at(top, N - i), v));
                    let b = add(mul(at(left, N - j), 1.0 - u), mul(at(right, j), u));
                    let c = add(add(mul(p00, (1.0 - u) * (1.0 - v)), mul(p10, u * (1.0 - v))), add(mul(p11, u * v), mul(p01, (1.0 - u) * v)));
                    sub(add(a, b), c)
                })
                .collect()
        })
        .collect();
    Net::through(&t, &t, &grid)
}

/// Whether the face's normal is the surface's natural one, from its boundary: the face lies to
/// the left of its loops, so most of the boundary has the face's middle on that side. `None`
/// when the boundary does not say clearly.
fn vote(s: &Sf, loops: &[Vec<(Edge, bool)>], extent: &[V3]) -> Option<bool> {
    let mid = mul(extent.iter().fold([0.0; 3], |a, p| add(a, *p)), 1.0 / extent.len().max(1) as f64);
    let (mut sum, mut all) = (0.0, 0.0);
    for (e, d) in loops.iter().flatten() {
        for w in e.pts.windows(2) {
            let (a, b) = if *d { (w[0], w[1]) } else { (w[1], w[0]) };
            let p = mul(add(a, b), 0.5);
            let Some((_, n)) = s.foot(p) else { continue };
            let left = dot(cross(n, sub(b, a)), sub(mid, p));
            sum += left;
            all += left.abs();
        }
    }
    (all > 0.0 && sum.abs() > 0.3 * all).then_some(sum > 0.0)
}

/// XT bytes (text or binary) restated as a STEP exchange, with what could not be read.
pub fn xt_to_step(bytes: &[u8]) -> std::result::Result<(String, Vec<String>), String> {
    xt_streams_to_step(&[bytes])
}

/// [`xt_to_step`] of several files that make one part, as an NX part keeps each of its bodies in a
/// stream of its own. A body that is there more than once comes once, and an earlier state of a
/// body (a partition's, in the place of a finished one) is left out.
pub fn xt_streams_to_step(files: &[&[u8]]) -> std::result::Result<(String, Vec<String>), String> {
    crate::guard("Parasolid import", || translate(files).map_err(crate::KernelError::Invalid)).map_err(|e| match e {
        crate::KernelError::Invalid(m) => m,
        other => other.to_string(),
    })
}

/// The points of the body at `i`, rounded to a hundredth of a micrometre and sorted.
fn outline(t: &Tr, i: u32) -> Vec<[i64; 3]> {
    let points = t.n(i).map(|b| t.chain(b.ptr("vertex"), "next")).unwrap_or_default();
    let mut v: Vec<[i64; 3]> =
        points.into_iter().filter_map(|v| t.n(t.n(v)?.ptr("point"))?.v("pvec")).map(|p| p.map(|x| (x * 1e8).round() as i64)).collect();
    v.sort_unstable();
    v
}

/// The corners of the box round sorted points, to a micrometre.
fn room(p: &[[i64; 3]]) -> [[i64; 3]; 2] {
    let side = |f: fn(i64, i64) -> i64, from: i64| p.iter().fold([from; 3], |a, p| std::array::from_fn(|k| f(a[k], p[k]))).map(|x| x / 100);
    [side(i64::min, i64::MAX), side(i64::max, i64::MIN)]
}

fn translate(streams: &[&[u8]]) -> R<(String, Vec<String>)> {
    let mut first = None;
    let mut files = Vec::new();
    for s in streams {
        match super::parse(s) {
            Ok(f) => files.push((f, super::is_partition(s))),
            Err(e) => first = first.or(Some(e)),
        }
    }
    // Finished bodies before the states of a partition.
    files.sort_by_key(|f| f.1);
    let Some((f, _)) = files.first() else { return Err(first.unwrap_or_else(|| "no Parasolid data".into())) };
    let mut t = Tr { f, known: Default::default(), o: Out { lines: Vec::new() }, warnings: Vec::new() };
    let mm = t.o.add("(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.))");
    let rad = t.o.add("(NAMED_UNIT(*)PLANE_ANGLE_UNIT()SI_UNIT($,.RADIAN.))");
    let sr = t.o.add("(NAMED_UNIT(*)SI_UNIT($,.STERADIAN.)SOLID_ANGLE_UNIT())");
    let unc = t.o.add(format!("UNCERTAINTY_MEASURE_WITH_UNIT(LENGTH_MEASURE(1.E-4),#{mm},'distance_accuracy_value','')"));
    let ctx = t.o.add(format!(
        "(GEOMETRIC_REPRESENTATION_CONTEXT(3)GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT((#{unc}))GLOBAL_UNIT_ASSIGNED_CONTEXT((#{mm},#{rad},#{sr}))REPRESENTATION_CONTEXT('',''))"
    ));
    let mut parts = Vec::new();
    let mut seen: Vec<(Vec<[i64; 3]>, [[i64; 3]; 2])> = Vec::new();
    for (k, (f, partition)) in files.iter().enumerate() {
        t.f = f;
        t.known.borrow_mut().clear();
        let mut here = Vec::new();
        t.parts(f.root, Place::HOME, 0, &mut here);
        if here.is_empty() {
            let mut bodies: Vec<u32> = f.nodes.iter().filter(|(_, n)| n.kind == 12).map(|(i, _)| *i).collect();
            bodies.sort_unstable();
            here = bodies.into_iter().map(|b| (b, Place::HOME)).collect();
        }
        if files.len() > 1 {
            here.retain(|(b, _)| {
                let p = outline(&t, *b);
                let r = room(&p);
                let known = !p.is_empty() && seen.iter().any(|s| s.0 == p || (*partition && s.1 == r));
                if !known {
                    seen.push((p, r));
                }
                !known
            });
        }
        parts.extend(here.into_iter().map(|(b, x)| (k, b, x)));
    }
    let watch = crate::watch::current();
    let mut styles = Vec::new();
    let mut items = Vec::new();
    for (k, (file, b, x)) in parts.iter().enumerate() {
        if watch.as_ref().is_some_and(|w| w.cancelled()) {
            return Err("Parasolid import cancelled".into());
        }
        if let Some((f, _)) = files.get(*file)
            && !std::ptr::eq(t.f, f)
        {
            t.f = f;
            t.known.borrow_mut().clear();
        }
        let label = t.n(*b).and_then(|n| t.name(n)).unwrap_or_else(|| format!("Body{}", k + 1));
        items.extend(t.body(*b, x, &label, &mut styles));
    }
    if items.is_empty() {
        let why = t.warnings.first().map_or("no bodies in it", String::as_str);
        return Err(format!("Parasolid import: nothing to read ({why})"));
    }
    let list: Vec<String> = items.iter().map(|i| format!("#{i}")).collect();
    t.o.add(format!("ADVANCED_BREP_SHAPE_REPRESENTATION('',({}),#{ctx})", list.join(",")));
    for (item, c) in styles {
        let rgb = t.o.add(format!("COLOUR_RGB('',{},{},{})", r(c[0] as f64), r(c[1] as f64), r(c[2] as f64)));
        let fasc = t.o.add(format!("FILL_AREA_STYLE_COLOUR('',#{rgb})"));
        let fas = t.o.add(format!("FILL_AREA_STYLE('',(#{fasc}))"));
        let ssfa = t.o.add(format!("SURFACE_STYLE_FILL_AREA(#{fas})"));
        let sss = t.o.add(format!("SURFACE_SIDE_STYLE('',(#{ssfa}))"));
        let ssu = t.o.add(format!("SURFACE_STYLE_USAGE(.BOTH.,#{sss})"));
        let psa = t.o.add(format!("PRESENTATION_STYLE_ASSIGNMENT((#{ssu}))"));
        t.o.add(format!("STYLED_ITEM('color',(#{psa}),#{item})"));
    }
    let mut s = String::from(
        "ISO-10303-21;\nHEADER;\nFILE_DESCRIPTION(('Parasolid import'),'2;1');\nFILE_NAME('','',(''),(''),'DraftNew','','');\nFILE_SCHEMA(('AUTOMOTIVE_DESIGN'));\nENDSEC;\nDATA;\n",
    );
    for (i, l) in t.o.lines.iter().enumerate() {
        let _ = writeln!(s, "#{}={l};", i + 1);
    }
    s.push_str("ENDSEC;\nEND-ISO-10303-21;\n");
    Ok((s, t.warnings))
}

/// Read an XT file as the STEP reader gives it.
pub fn xt_import(bytes: &[u8]) -> crate::Result<crate::StepImport> {
    let (step, warnings) = xt_to_step(bytes).map_err(crate::KernelError::Invalid)?;
    let mut imp = crate::step_import(&step)?;
    imp.warnings.splice(0..0, warnings);
    imp.schema = "Parasolid".into();
    Ok(imp)
}

/// A B-spline curve of a file, in metres as stored.
#[cfg(test)]
pub(super) fn test_spline(f: &File, nurbs: u32) -> Spl {
    let t = Tr { f, known: Default::default(), o: Out { lines: Vec::new() }, warnings: Vec::new() };
    t.spline(nurbs, |c| match c {
        [a, b, c, w] => Some([*a, *b, *c, *w]),
        [a, b, c] => Some([*a, *b, *c, 1.0]),
        _ => None,
    })
    .unwrap()
}
