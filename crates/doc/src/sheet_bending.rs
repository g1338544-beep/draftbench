//! A bent sheet part on its press brake: unfolded to its flat blank and bent again, one bend after
//! another, over a V die and under a blade made for it.
//!
//! The flats and the bends are read off the finished part (a bend is a round outside face and a
//! round inside face one sheet thickness apart about one axis). Each bend keeps the length of its
//! neutral line, so the part, its holes and its cut-outs go flat and come back exactly. Springback,
//! force and limits are the usual workshop figures ([`crate::mold`]): estimates, not a finite
//! element analysis.

use solidcraft_geom::{Aabb3, Mesh, Vec2, Vec3};

use crate::mold::{self, Bend, SheetMaterial};
use crate::sheet_cutting::{Sides, frame, prism};
use crate::sheet_forming::{Net, Shown, normals, refined};
use crate::{IDENTITY, Mat, apply_point, apply_vector, mat_inverse, mat_mul};

/// Where in the sheet its length stays the same, from the inside (of the thickness).
const NEUTRAL: f64 = 0.44;
const MAX_BENDS: usize = 40;

enum Kind {
    Flat { n: Vec3, d: f64 },
    Round { c: Vec3, a: Vec3, r: f64, out: bool },
    Other,
}

struct Face {
    points: Vec<Vec3>,
    area: f64,
    kind: Kind,
    bounds: Aabb3,
}

/// A flat of the sheet: its middle plane, and its box along two axes in it.
struct Panel {
    n: Vec3,
    d: f64,
    x: Vec3,
    y: Vec3,
    lo: [f64; 2],
    hi: [f64; 2],
    area: f64,
    points: Vec<Vec3>,
}

impl Panel {
    fn away(&self, p: Vec3) -> f64 {
        let out = |v: f64, k: usize| (self.lo[k] - v).max(v - self.hi[k]).max(0.0);
        (p.dot(self.n) - self.d).abs() + out(p.dot(self.x), 0) + out(p.dot(self.y), 1)
    }
}

/// A bend: about axis `a` through `c`, from the direction `u` (where the flat nearer the root
/// ends) by `angle` toward `w`.
struct Fold {
    c: Vec3,
    a: Vec3,
    u: Vec3,
    w: Vec3,
    angle: f64,
    /// Inside radius.
    r: f64,
    along: (f64, f64),
    parent: usize,
    child: usize,
}

#[derive(Clone, Copy, PartialEq)]
enum Spot {
    Panel(usize),
    /// Which, how far round, how far from the axis.
    Bend(usize, f64, f64),
}

/// One bend's numbers.
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct BendNumbers {
    /// How far the sheet is bent (degrees), and how far it must be to come back to that.
    pub angle: f64,
    pub over: f64,
    pub springback: f64,
    pub radius: f64,
    /// The bend line (mm), the V's opening (mm), the force (kN).
    pub length: f64,
    pub opening: f64,
    pub force: f64,
    /// The shorter flat beside it and the least the V holds (mm).
    pub flange: f64,
    pub flange_least: f64,
    /// 0 good, 1 near a limit, 2 past it; and why.
    pub risk: u8,
    pub why: String,
}

/// The pieces at a moment, in the part's own coordinates.
#[derive(Default)]
pub struct Scene {
    /// With how much the outside is stretched (−: squeezed) at each corner.
    pub sheet: Shown,
    pub blade: Shown,
    pub die: Shown,
    /// Which bend (in the order they are made), how far it is bent now (degrees), and whether the
    /// blade is on the sheet.
    pub bend: usize,
    pub angle: f64,
    pub pressed: bool,
}

pub struct Bending {
    panels: Vec<Panel>,
    folds: Vec<Fold>,
    net: Net,
    spots: Vec<Spot>,
    /// Folds from the root out, and in the order they are bent.
    tree: Vec<usize>,
    order: Vec<usize>,
    middle: Vec3,
    bounds: Aabb3,
    size: f64,
    reach: f64,
    pub thickness: f64,
    /// The flat blank (mm).
    pub blank: [f64; 2],
    /// In the order they are bent.
    pub bends: Vec<BendNumbers>,
}

/// The parts of a stroke.
const PLACED: f64 = 0.28;
const DOWN: f64 = 0.36;
const BENT: f64 = 0.72;
const HELD: f64 = 0.78;
const SPRUNG: f64 = 0.84;

fn smooth(t: f64) -> f64 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn faces(mesh: &Mesh) -> Vec<Face> {
    let count = mesh.tri_face.iter().max().map_or(0, |m| *m as usize + 1).min(20_000);
    let mut lists: Vec<Vec<[Vec3; 3]>> = vec![Vec::new(); count];
    for (t, f) in mesh.triangles.iter().zip(&mesh.tri_face) {
        if let (Some(t), Some(l)) = (mesh.tri(t), lists.get_mut(*f as usize)) {
            l.push(t);
        }
    }
    lists.into_iter().filter(|l| !l.is_empty()).map(|l| face(&l)).collect()
}

fn face(tris: &[[Vec3; 3]]) -> Face {
    let mut sum = Vec3::ZERO;
    let mut area = 0.0;
    let mut ns: Vec<(Vec3, f64)> = Vec::new();
    let mut bounds = Aabb3::EMPTY;
    for t in tris {
        let a = (t[1] - t[0]).cross(t[2] - t[0]) * 0.5;
        area += a.len();
        sum = sum + a;
        if let Some(n) = a.normalized() {
            ns.push((n, a.len()));
        }
        for p in t {
            bounds = bounds.union(&Aabb3 { min: *p, max: *p });
        }
    }
    let points: Vec<Vec3> = tris.iter().flatten().copied().collect();
    ns.retain(|n| n.1 > 1e-6 * area);
    let kind = (|| {
        let flat = sum.normalized().filter(|n| ns.iter().filter(|m| m.0.dot(*n) <= 0.99999).map(|m| m.1).sum::<f64>() < 0.002 * area);
        if let Some(n) = flat {
            return Kind::Flat { n, d: points.iter().map(|p| p.dot(n)).sum::<f64>() / points.len() as f64 };
        }
        // Round: every normal square to one axis, every corner as far from it.
        // (Slivers along a trimmed edge have normals of their own: the area decides.)
        let Some(first) = ns.iter().max_by(|a, b| a.1.total_cmp(&b.1)).map(|n| n.0) else { return Kind::Other };
        let turns: Vec<Vec3> = ns.iter().map(|n| first.cross(n.0) * n.1).collect();
        let Some(widest) = turns.iter().max_by(|a, b| a.len2().total_cmp(&b.len2())).copied() else { return Kind::Other };
        let sum = turns.iter().fold(Vec3::ZERO, |s, c| if c.dot(widest) < 0.0 { s - *c } else { s + *c });
        let Some(a) = sum.normalized().filter(|_| sum.len() > 0.005 * area) else { return Kind::Other };
        if ns.iter().filter(|n| n.0.dot(a).abs() > 0.02).map(|n| n.1).sum::<f64>() > 0.02 * area {
            return Kind::Other;
        }
        let x = a.any_perp();
        let y = a.cross(x);
        let o = points[0];
        // The circle through them all, by least squares.
        let mut m = [[0.0f64; 4]; 3];
        for p in &points {
            let (px, py) = ((*p - o).dot(x), (*p - o).dot(y));
            let row = [px, py, 1.0, px * px + py * py];
            for i in 0..3 {
                for j in 0..4 {
                    m[i][j] += row[i] * row[j];
                }
            }
        }
        for i in 0..3 {
            let Some(k) = (i..3).max_by(|a, b| m[*a][i].abs().total_cmp(&m[*b][i].abs())) else { return Kind::Other };
            m.swap(i, k);
            if m[i][i].abs() < 1e-12 {
                return Kind::Other;
            }
            for k in 0..3 {
                if k != i {
                    let f = m[k][i] / m[i][i];
                    for j in 0..4 {
                        m[k][j] -= f * m[i][j];
                    }
                }
            }
        }
        let (cx, cy, e) = (m[0][3] / m[0][0] / 2.0, m[1][3] / m[1][1] / 2.0, m[2][3] / m[2][2]);
        let r = (e + cx * cx + cy * cy).max(0.0).sqrt();
        let c = o + x * cx + y * cy;
        let off = |p: Vec3| {
            let q = p - c;
            q - a * q.dot(a)
        };
        if !(r > 1e-3 && r < 1e5) || points.iter().any(|p| (off(*p).len() - r).abs() > 5e-3 * r + 2e-3) {
            return Kind::Other;
        }
        let outward: f64 = tris.iter().map(|t| (t[1] - t[0]).cross(t[2] - t[0]).dot(off((t[0] + t[1] + t[2]) / 3.0))).sum();
        Kind::Round { c, a, r, out: outward > 0.0 }
    })();
    Face { points, area, kind, bounds }
}

fn near(a: &Aabb3, b: &Aabb3, by: f64) -> bool {
    a.min.x < b.max.x + by && b.min.x < a.max.x + by && a.min.y < b.max.y + by && b.min.y < a.max.y + by && a.min.z < b.max.z + by && b.min.z < a.max.z + by
}

/// `p` turned round `a` through the origin.
fn spin(p: Vec3, a: Vec3, by: f64) -> Vec3 {
    let (s, c) = by.sin_cos();
    p * c + a.cross(p) * s + a * (a.dot(p) * (1.0 - c))
}

/// The turn from `a` to `b` (rigid placements) as an axis and an angle.
fn turn(a: &Mat, b: &Mat) -> (Vec3, f64) {
    let r = mat_mul(b, &mat_inverse(a).unwrap_or(IDENTITY));
    let cos = ((r[0][0] + r[1][1] + r[2][2] - 1.0) / 2.0).clamp(-1.0, 1.0);
    let v = Vec3::new(r[1][2] - r[2][1], r[2][0] - r[0][2], r[0][1] - r[1][0]);
    if cos > -0.9999 {
        return (v.normalized().unwrap_or(Vec3::X), cos.acos());
    }
    // Half a turn: the axis is what stays.
    let best = [Vec3::X, Vec3::Y, Vec3::Z].map(|e| e + apply_vector(&r, e));
    let axis = best.into_iter().max_by(|a, b| a.len2().total_cmp(&b.len2())).and_then(Vec3::normalized).unwrap_or(Vec3::X);
    (axis, cos.acos())
}

/// Between two placements, `middle` (of the part) going straight, `lift` added on the way.
fn between(a: &Mat, b: &Mat, middle: Vec3, f: f64, lift: Vec3) -> Mat {
    let (axis, by) = turn(a, b);
    let (p, q) = (apply_point(a, middle), apply_point(b, middle));
    let at = p + (q - p) * f + lift * (std::f64::consts::PI * f).sin();
    let col = |k: usize| spin(Vec3::new(a[k][0], a[k][1], a[k][2]), axis, by * f);
    let m = frame(Vec3::ZERO, col(0), col(1), col(2));
    let o = at - apply_vector(&m, middle);
    frame(o, col(0), col(1), col(2))
}

impl Fold {
    /// The neutral line's radius.
    fn rn(&self, t: f64) -> f64 {
        self.r + NEUTRAL * t
    }

    /// Where a point `round` the bend, `rho` from its axis and `along` it, is when it is bent `f`
    /// of the way, and the directions out from the axis and on round there.
    fn at(&self, t: f64, f: f64, round: f64, rho: f64, along: f64) -> (Vec3, Vec3, Vec3) {
        let rn = self.rn(t);
        let f = f.max(1e-6);
        let g = round * f;
        let (s, c) = g.sin_cos();
        let half = (g / 2.0).sin();
        let out = self.u * c + self.w * s;
        let on = self.w * c - self.u * s;
        // From where the neutral line starts.
        let start = self.c + self.u * rn;
        (start - self.u * (2.0 * half * half * rn / f) + self.w * (s * rn / f) + out * (rho - rn) + self.a * along, out, on)
    }

    /// Where the flat beyond the bend goes when it is bent `f` of the way.
    fn carry(&self, t: f64, f: f64) -> Mat {
        let place = |f: f64| {
            let (p, out, on) = self.at(t, f, self.angle, self.rn(t), 0.0);
            frame(p, self.a, out, on)
        };
        mat_mul(&place(f), &mat_inverse(&place(1.0)).unwrap_or(IDENTITY))
    }
}

/// The blade's and the die's sizes for a bend.
struct Tools {
    opening: f64,
    /// The groove's sides and the blade's, from level.
    groove: f64,
    flank: f64,
    tip: f64,
    blade: f64,
    height: f64,
    block: f64,
    deep: f64,
    /// How far the die and the blade reach either side of the bend's middle. The blade is made up
    /// of pieces to the bend's own length, so it goes in between walls already bent.
    x: f64,
    blade_x: f64,
}

impl Tools {
    /// Half the blade's width `h` over its tip.
    fn half(&self, h: f64) -> f64 {
        let turn = self.tip * (1.0 - self.flank.cos());
        if h < 0.0 {
            -1.0
        } else if h < turn {
            (self.tip * self.tip - (self.tip - h).powi(2)).max(0.0).sqrt()
        } else {
            (self.tip * self.flank.sin() + (h - turn) / self.flank.tan().max(1e-3)).min(self.blade)
        }
    }
}

impl Bending {
    pub fn new(mesh: &Mesh, material: &SheetMaterial) -> Result<Bending, String> {
        let faces = faces(mesh);
        let flats: Vec<(usize, Vec3, f64)> =
            faces.iter().enumerate().filter_map(|(i, f)| if let Kind::Flat { n, d } = f.kind { Some((i, n, d)) } else { None }).collect();
        let big = flats.iter().max_by(|a, b| faces[a.0].area.total_cmp(&faces[b.0].area)).ok_or("the part has no flat side")?;
        // How thick it is: straight through its biggest flat.
        let mut through: Vec<f64> = Vec::new();
        for c in faces[big.0].points.chunks_exact(3).take(400) {
            let o = (c[0] + c[1] + c[2]) / 3.0;
            if let Some((d, _)) = mesh.raycast(o - big.1 * 1e-4, -big.1) {
                through.push(d + 1e-4);
            }
            if through.len() >= 25 {
                break;
            }
        }
        through.sort_by(f64::total_cmp);
        let t = through.get(through.len() / 2).copied().filter(|t| (0.05..=30.0).contains(t)).ok_or("the part is not bent sheet metal")?;
        let tol = 0.03 * t + 2e-3;
        // Flats: two sides one thickness apart, the steel between them.
        let mut of: Vec<usize> = (0..flats.len()).collect();
        fn root(of: &mut [usize], mut i: usize) -> usize {
            while let Some(p) = of.get(i).copied().filter(|p| *p != i) {
                i = p;
            }
            i
        }
        let mut paired = vec![false; flats.len()];
        for i in 0..flats.len() {
            for j in 0..i {
                let ((a, na, da), (b, nb, db)) = (flats[i], flats[j]);
                if na.dot(nb) < -0.99999 && (da + db - t).abs() < tol && near(&faces[a].bounds, &faces[b].bounds, 1.1 * t) {
                    let (x, y) = (root(&mut of, i), root(&mut of, j));
                    of[x] = y;
                    paired[i] = true;
                    paired[j] = true;
                }
            }
        }
        let mut panels: Vec<Panel> = Vec::new();
        for g in 0..flats.len() {
            if root(&mut of, g) != g || !paired[g] {
                continue;
            }
            let (_, n, d) = flats[g];
            let mut p = Panel { n, d: d - t / 2.0, x: Vec3::X, y: Vec3::Y, lo: [f64::INFINITY; 2], hi: [f64::NEG_INFINITY; 2], area: 0.0, points: Vec::new() };
            for i in 0..flats.len() {
                if root(&mut of, i) == g {
                    p.area += faces[flats[i].0].area / 2.0;
                    p.points.extend(&faces[flats[i].0].points);
                }
            }
            // A strip as wide as the sheet is thick is an edge, not a flat.
            if p.area > 4.0 * t * t {
                panels.push(p);
            }
        }
        // Bends: round outside and inside about one axis, a thickness apart.
        let mut folds: Vec<Fold> = Vec::new();
        let mut sharp = false;
        for o in &faces {
            let Kind::Round { c, a, r, out: true } = o.kind else { continue };
            let inner = faces.iter().find(|i| match i.kind {
                Kind::Round { c: c2, a: a2, r: r2, out: false } => {
                    let off = c2 - c;
                    a.dot(a2).abs() > 0.9999 && (off - a * off.dot(a)).len() < tol && (r - r2 - t).abs() < tol && near(&o.bounds, &i.bounds, 1.1 * t)
                }
                _ => false,
            });
            let Some(inner) = inner else { continue };
            let Kind::Round { r, .. } = inner.kind else { continue };
            let off = |p: Vec3| {
                let q = p - c;
                q - a * q.dot(a)
            };
            let mean = o.points.iter().fold(Vec3::ZERO, |m, p| m + off(*p));
            let Some(mid) = mean.normalized() else { continue };
            let side = a.cross(mid);
            let round = |p: Vec3| off(p).dot(side).atan2(off(p).dot(mid));
            let (lo, hi) = o.points.iter().map(|p| round(*p)).fold((f64::INFINITY, f64::NEG_INFINITY), |m, x| (m.0.min(x), m.1.max(x)));
            let along = o.points.iter().map(|p| (*p - c).dot(a)).fold((f64::INFINITY, f64::NEG_INFINITY), |m, x| (m.0.min(x), m.1.max(x)));
            if hi - lo > 160f64.to_radians() {
                return Err("a bend closed over on itself (a hem) is not shown yet".into());
            }
            if hi - lo < 1f64.to_radians() {
                continue;
            }
            // The flat it runs into at either end.
            let flat_at = |g: f64| {
                let u = mid * g.cos() + side * g.sin();
                let ends: Vec<Vec3> = o.points.iter().filter(|p| (round(**p) - g).abs() < 1e-3).copied().collect();
                let m = c + u * (r + t / 2.0);
                panels.iter().position(|p| {
                    p.n.dot(u).abs() > 0.9995 && (m.dot(p.n) - p.d).abs() < tol && ends.iter().any(|e| p.points.iter().any(|q| q.dist(*e) < 2e-3 + 0.01 * t))
                })
            };
            let (Some(p), Some(q)) = (flat_at(lo), flat_at(hi)) else {
                sharp = true;
                continue;
            };
            let u = mid * lo.cos() + side * lo.sin();
            let w = a.cross(u);
            // A bend cut in pieces by a notch is one bend.
            if let Some(f) = folds.iter_mut().find(|f| ((f.parent, f.child) == (p, q) || (f.parent, f.child) == (q, p)) && {
                let q = f.c - c;
                (q - a * q.dot(a)).len() < tol
            }) {
                let (x, y) = ((c + a * along.0 - f.c).dot(f.a), (c + a * along.1 - f.c).dot(f.a));
                f.along = (f.along.0.min(x.min(y)), f.along.1.max(x.max(y)));
                continue;
            }
            folds.push(Fold { c, a, u, w, angle: hi - lo, r, along, parent: p, child: q });
        }
        if folds.is_empty() {
            return Err("no bends found: the part needs bends with a radius inside and outside (a sharp corner is not a bend)".into());
        }
        if folds.len() > MAX_BENDS {
            return Err(format!("the part has more than {MAX_BENDS} bends"));
        }
        // From the biggest flat out.
        let first = panels.iter().enumerate().max_by(|a, b| a.1.area.total_cmp(&b.1.area)).map_or(0, |p| p.0);
        let mut depth: Vec<Option<usize>> = vec![None; panels.len()];
        depth[first] = Some(0);
        let mut tree = Vec::new();
        loop {
            let next = (0..folds.len()).find(|i| !tree.contains(i) && (depth[folds[*i].parent].is_some() || depth[folds[*i].child].is_some()));
            let Some(i) = next else { break };
            let f = &mut folds[i];
            if depth[f.parent].is_some() && depth[f.child].is_some() {
                return Err("the sheet closes on itself: a closed box or tube is not bent from one flat blank".into());
            }
            if depth[f.parent].is_none() {
                // Turned round, to go from the root out.
                let end = f.u * f.angle.cos() + f.w * f.angle.sin();
                f.a = -f.a;
                f.along = (-f.along.1, -f.along.0);
                f.u = end;
                f.w = f.a.cross(end);
                std::mem::swap(&mut f.parent, &mut f.child);
            }
            depth[f.child] = depth[f.parent].map(|d| d + 1);
            tree.push(i);
        }
        let whole: f64 = panels.iter().map(|p| p.area).sum();
        let left: f64 = panels.iter().zip(&depth).filter(|(_, d)| d.is_none()).map(|(p, _)| p.area).sum();
        if left > 0.02 * whole || sharp {
            return Err("some corners have no bend radius, or are not one sheet: give every bend a radius inside and outside".into());
        }
        // Boxes along the bend at each flat.
        for (i, p) in panels.iter_mut().enumerate() {
            let a = folds.iter().find(|f| f.child == i || f.parent == i).map(|f| f.a);
            p.x = a.map(|a| a - p.n * a.dot(p.n)).and_then(Vec3::normalized).unwrap_or_else(|| p.n.any_perp());
            p.y = p.n.cross(p.x);
            for q in &p.points {
                for (k, v) in [q.dot(p.x), q.dot(p.y)].into_iter().enumerate() {
                    p.lo[k] = p.lo[k].min(v);
                    p.hi[k] = p.hi[k].max(v);
                }
            }
        }
        // The surface, cut fine where it bends.
        let e = 1e-3 * t + 1e-4;
        let round = |f: &Fold, p: Vec3| -> Option<(f64, f64)> {
            let q = p - f.c;
            let (x, y, z) = (q.dot(f.u), q.dot(f.w), q.dot(f.a));
            let (rho, g) = (x.hypot(y), y.atan2(x));
            let slack = 0.01 * t + 2e-3;
            (z > f.along.0 - slack && z < f.along.1 + slack && rho > f.r - slack && rho < f.r + t + slack && g > -e / f.r.max(t) && g < f.angle + e / f.r.max(t))
                .then_some((g.clamp(0.0, f.angle), rho))
        };
        let known: Vec<usize> = (0..panels.len()).filter(|i| depth[*i].is_some()).collect();
        let spot = |p: Vec3| -> Spot {
            for (i, f) in folds.iter().enumerate() {
                if let Some((g, rho)) = round(f, p).filter(|x| x.0 > 1e-4 && x.0 < f.angle - 1e-4) {
                    return Spot::Bend(i, g, rho);
                }
            }
            Spot::Panel(known.iter().copied().min_by(|a, b| panels[*a].away(p).total_cmp(&panels[*b].away(p))).unwrap_or(first))
        };
        let fine = folds.iter().map(|f| (f.r + t) * f.angle / 6.0).fold(f64::INFINITY, f64::min).max(0.3 * t);
        let long = |a: Vec3, b: Vec3| {
            for f in &folds {
                if let (Some(x), Some(y)) = (round(f, a), round(f, b)) {
                    return (x.0 - y.0).abs() > (f.angle / 5.0).clamp(0.06, 0.3) && a.dist(b) > 1e-3;
                }
            }
            match (spot(a), spot(b)) {
                (Spot::Panel(x), Spot::Panel(y)) if x == y => false,
                _ => a.dist(b) > fine,
            }
        };
        let tris: Vec<[Vec3; 3]> = mesh.triangles.iter().filter_map(|t| mesh.tri(t)).collect();
        if tris.len() > 60_000 {
            return Err("the part is too finely shaped to be shown bending".into());
        }
        let net = refined(&tris, 16, long);
        let spots: Vec<Spot> = net.positions.iter().map(|p| spot(*p)).collect();
        // What is on no flat and in no bend (an emboss, a corner that is not sheet) can't follow.
        let lost = net.positions.iter().zip(&spots).filter(|(p, s)| if let Spot::Panel(i) = s { panels[*i].away(**p) > 6.0 * t } else { false }).count();
        if lost * 50 > net.positions.len() {
            return Err("some of the part is neither a flat nor a bend of one sheet".into());
        }
        let bounds = net.positions.iter().fold(Aabb3::EMPTY, |b, p| b.union(&Aabb3 { min: *p, max: *p }));
        let mut out = Bending {
            order: tree.clone(),
            tree,
            panels,
            folds,
            net,
            spots,
            middle: (bounds.min + bounds.max) * 0.5,
            bounds,
            size: (bounds.max - bounds.min).len(),
            reach: 0.0,
            thickness: t,
            blank: [0.0; 2],
            bends: Vec::new(),
        };
        // The flat blank, along the root's own axes.
        let flat = out.poses(&vec![0.0; out.folds.len()]);
        let r = &out.panels[first];
        let (mut lo, mut hi) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
        for i in 0..out.net.positions.len() {
            let (p, _) = out.point(i, &flat, &|_| 0.0);
            for (k, v) in [p.dot(r.x), p.dot(r.y)].into_iter().enumerate() {
                lo[k] = lo[k].min(v);
                hi[k] = hi[k].max(v);
            }
        }
        out.blank = [hi[0] - lo[0], hi[1] - lo[1]];
        out.reach = out.blank[0].hypot(out.blank[1]);
        // Outer bends first is the usual way; when a flange would then be in the way, whichever
        // order keeps clear.
        out.order.reverse();
        let points = out.probes();
        let mut hits = out.hits(&out.order, material, &points);
        if hits.iter().any(|h| *h) && out.order.len() <= 5 {
            let mut list = vec![Vec::new()];
            for _ in 0..out.order.len() {
                list = list.iter().flat_map(|l: &Vec<usize>| (0..out.folds.len()).filter(|i| !l.contains(i)).map(|i| [l.as_slice(), &[i]].concat())).collect();
            }
            for o in list {
                let h = out.hits(&o, material, &points);
                if h.iter().filter(|x| **x).count() < hits.iter().filter(|x| **x).count() {
                    hits = h;
                    out.order = o;
                }
            }
        }
        out.bends = out.order.iter().zip(hits).map(|(i, hit)| out.numbers(*i, material, hit)).collect();
        Ok(out)
    }

    fn numbers(&self, i: usize, m: &SheetMaterial, hit: bool) -> BendNumbers {
        let (t, f) = (self.thickness, &self.folds[i]);
        let tools = self.tools(i, m);
        let least = mold::bend_limits(m).1;
        let back = self.springback(i, m);
        let length = f.along.1 - f.along.0;
        let force = mold::bending(length, t, m, Bend::V, tools.opening, 1.0).ok().and_then(|c| c.value("Bending force")).unwrap_or(0.0);
        // How far the flats go on from the bend's middle.
        let beside = |panel: usize, from: Vec3, way: Vec3| self.panels[panel].points.iter().map(|p| (*p - from).dot(way)).fold(0.0, f64::max);
        let end = f.at(t, 1.0, f.angle, f.rn(t), 0.0);
        let half = f.rn(t) * f.angle / 2.0;
        let flange = half + beside(f.parent, f.c, -f.w).min(beside(f.child, end.0, end.2));
        let flange_least = 0.5 * tools.opening / (f.angle / 2.0).cos().max(0.2) + t;
        let (risk, why) = if hit {
            (2, "A flange already bent hits the blade or the die: a gooseneck blade is needed (estimate)")
        } else if f.r < 0.95 * least * t {
            (2, "The inside radius is too small for this material: it may crack outside (estimate)")
        } else if flange < flange_least {
            (2, "The flange is too short: it slips into the die (estimate)")
        } else if f.r < 1.2 * least * t || flange < 1.15 * flange_least {
            (1, "Close to the limit for this thickness (estimate)")
        } else {
            (0, "Bends well (estimate)")
        };
        BendNumbers {
            angle: f.angle.to_degrees(),
            over: f.angle.to_degrees() + back,
            springback: back,
            radius: f.r,
            length,
            opening: tools.opening,
            force,
            flange,
            flange_least,
            risk,
            why: why.into(),
        }
    }

    /// Degrees; a wide radius springs back more.
    fn springback(&self, i: usize, m: &SheetMaterial) -> f64 {
        let f = &self.folds[i];
        (mold::bend_limits(m).0 * f.angle.to_degrees() / 90.0 * (0.6 + 0.4 * f.r / self.thickness)).min(12.0)
    }

    fn tools(&self, i: usize, m: &SheetMaterial) -> Tools {
        let (t, f) = (self.thickness, &self.folds[i]);
        let most = (f.angle + self.springback(i, m).to_radians()) / 2.0;
        // Wide enough that the flats, not the bend, lie on its edges.
        let opening = (8.0 * t).max(2.5 * (f.r + t) * most.sin().max(0.3)).max(1.15 * f.rn(t) * f.angle);
        let groove = (most + 0.05).min(1.45);
        let flank = (most + 0.035).min(1.5);
        let deep = opening / 2.0 * groove.tan();
        let blade = (3.0 * t).max(5.0).max(f.r * 1.2);
        let half = (f.along.1 - f.along.0) / 2.0;
        Tools {
            opening,
            groove,
            flank,
            tip: f.r.max(0.2),
            blade,
            height: (0.42 * self.size).clamp(45.0, 180.0),
            block: opening / 2.0 + (4.0 * t).max(6.0),
            deep: deep + (6.0 * t).max(16.0),
            x: 1.04 * half + 4.0,
            blade_x: half - (0.02 * half).min(1.0),
        }
    }

    /// Where each flat is (from where it is in the finished part, the root staying), each bend
    /// bent `f` of its way.
    fn poses(&self, f: &[f64]) -> Vec<Mat> {
        let mut out = vec![IDENTITY; self.panels.len()];
        for i in &self.tree {
            let b = &self.folds[*i];
            out[b.child] = mat_mul(&out[b.parent], &b.carry(self.thickness, f[*i]));
        }
        out
    }

    /// Where a corner of the net is, and how much it is stretched.
    fn point(&self, i: usize, poses: &[Mat], f: &dyn Fn(usize) -> f64) -> (Vec3, f32) {
        let p = self.net.positions[i];
        match self.spots[i] {
            Spot::Panel(k) => (apply_point(&poses[k], p), 0.0),
            Spot::Bend(b, g, rho) => {
                let (b, f) = (&self.folds[b], f(b));
                let q = b.at(self.thickness, f, g, rho, (p - b.c).dot(b.a)).0;
                (apply_point(&poses[b.parent], q), ((rho - b.rn(self.thickness)) / b.rn(self.thickness) * f) as f32)
            }
        }
    }

    /// The machine's frame looks along the bend: x along it, z up, the V's edges at z = 0. How the
    /// root lies in it with bend `i` bent `f`, and how high the blade's tip is.
    fn set(&self, i: usize, f: f64, poses: &[Mat], tools: &Tools) -> (Mat, f64) {
        let (t, b) = (self.thickness, &self.folds[i]);
        let f = f.max(1e-5);
        let rn = b.rn(t) / f;
        let ro = rn + (1.0 - NEUTRAL) * t;
        let a = b.angle * f / 2.0;
        // The middle of the bend's inside, in the parent's place.
        let (p, out, on) = b.at(t, f, b.angle / 2.0, b.rn(t) - NEUTRAL * t, (b.along.0 + b.along.1) / 2.0);
        let local = mat_mul(&poses[b.parent], &frame(p, b.a, on, -out));
        // The outside of the flat beside the bend rests on the V's edge.
        let low = (ro - tools.opening / 2.0 * a.sin()) / a.cos() - ro;
        let tip = low + t;
        (mat_mul(&frame(Vec3::new(0.0, 0.0, tip), Vec3::X, Vec3::Y, Vec3::Z), &mat_inverse(&local).unwrap_or(IDENTITY)), tip)
    }

    /// Points over the part's flats, each with its flat, to feel for the tools with.
    fn probes(&self) -> Vec<(usize, Vec3)> {
        let gap = (self.size / 40.0).max(self.thickness);
        let mut seen = std::collections::HashSet::new();
        let mut out = Vec::new();
        for t in &self.net.triangles {
            for k in 0..3 {
                let (i, j) = (t[k] as usize, t[(k + 1) % 3] as usize);
                let Spot::Panel(p) = self.spots[i] else { continue };
                if self.spots[j] != Spot::Panel(p) {
                    continue;
                }
                let (a, b) = (self.net.positions[i], self.net.positions[j]);
                let n = (a.dist(b) / gap).ceil().clamp(1.0, 60.0) as usize;
                for s in 0..=n {
                    let q = a + (b - a) * (s as f64 / n as f64);
                    if out.len() < 6000 && seen.insert([q.x, q.y, q.z].map(|v| (v / gap * 1.5).round() as i64)) {
                        out.push((p, q));
                    }
                }
            }
        }
        out
    }

    /// Which strokes of this order drive a flat into the blade or the die.
    fn hits(&self, order: &[usize], m: &SheetMaterial, points: &[(usize, Vec3)]) -> Vec<bool> {
        let mut f = vec![0.0; self.folds.len()];
        let slack = 0.35 * self.thickness;
        order
            .iter()
            .map(|i| {
                let tools = self.tools(*i, m);
                let mut hit = false;
                for g in [0.0, 0.5, 1.0] {
                    f[*i] = g;
                    let poses = self.poses(&f);
                    let (at, tip) = self.set(*i, g, &poses, &tools);
                    let at: Vec<Mat> = poses.iter().map(|p| mat_mul(&at, p)).collect();
                    hit |= points.iter().any(|(k, p)| {
                        let q = apply_point(&at[*k], *p);
                        let blade = q.x.abs() < tools.blade_x && q.z > tip && q.z < tip + tools.height && q.y.abs() < tools.half(q.z - tip) - slack;
                        let groove = (tools.opening / 2.0 + q.z / tools.groove.tan()).max(0.0);
                        blade || (q.x.abs() < tools.x && q.z < -slack && q.z > -tools.deep && q.y.abs() < tools.block - slack && q.y.abs() > groove + slack)
                    });
                }
                f[*i] = 1.0;
                hit
            })
            .collect()
    }

    /// Bend `nth` (in the order they are made) `q` (0 to 1) of the way through its stroke; `after`:
    /// seconds since the last stroke ended. `up` and `back` (away from who looks) are the part's
    /// own directions of those.
    pub fn at(&self, nth: usize, q: f64, after: f64, up: Vec3, back: Vec3, material: &SheetMaterial) -> Scene {
        let nth = nth.min(self.order.len().saturating_sub(1));
        let Some(i) = self.order.get(nth).copied() else { return Scene::default() };
        let q = if q.is_finite() { q.clamp(0.0, 1.0) } else { 1.0 };
        let tools = self.tools(i, material);
        let over = self.bends.get(nth).map_or(1.0, |b| b.over / b.angle.max(1e-6));
        let now = if q < DOWN {
            0.0
        } else if q < BENT {
            over * (q - DOWN) / (BENT - DOWN)
        } else if q < HELD {
            over
        } else {
            over + (1.0 - over) * smooth((q - HELD) / (SPRUNG - HELD))
        };
        let bent = |n: usize, now: f64| -> Vec<f64> {
            (0..self.folds.len()).map(|k| self.order.iter().position(|o| *o == k).map_or(0.0, |p| if p < n { 1.0 } else if p == n { now } else { 0.0 })).collect()
        };
        let f = bent(nth, now);
        let poses = self.poses(&f);
        let (mut root, tip) = self.set(i, now, &poses, &tools);
        // Drawn out to the front and put back in for the next bend.
        let out = Vec3::new(0.0, -(0.75 * self.reach + tools.block), 0.0);
        if q < PLACED {
            let (g, m) = (smooth(q / PLACED), self.middle);
            root = if let Some(last) = nth.checked_sub(1).and_then(|n| self.order.get(n)) {
                let done = self.set(*last, 1.0, &self.poses(&bent(nth, 0.0)), &self.tools(*last, material)).0;
                between(&done, &root, m, g, out)
            } else {
                let mut from = root;
                from[3][1] += out.y;
                between(&from, &root, m, g, Vec3::ZERO)
            };
        }
        // The machine stands where the part will lie, its die as high as the part is low.
        let z = up.normalized().unwrap_or(Vec3::Z);
        let level = |v: Vec3| (v - z * v.dot(z)).normalized();
        let first = &self.folds[self.order[0]];
        let y = level(back).unwrap_or_else(|| z.any_perp());
        // Along the first bend, so the part hardly turns to lie down again.
        let y = level(first.a.cross(z)).map_or(y, |s| if s.dot(y) < 0.0 { -s } else { s });
        let corner = |k: usize| Vec3::new([self.bounds.min.x, self.bounds.max.x][k & 1], [self.bounds.min.y, self.bounds.max.y][k >> 1 & 1], [self.bounds.min.z, self.bounds.max.z][k >> 2 & 1]);
        let low = (0..8).map(|k| corner(k).dot(z)).fold(f64::INFINITY, f64::min);
        let floor = self.middle - z * (self.middle.dot(z) - low - tools.deep);
        let machine = frame(floor, y.cross(z), y, z);
        let home = smooth((after - 0.7) / 1.2);
        let mut whole = mat_mul(&machine, &root);
        if home > 0.0 {
            // Laid down where it belongs, the tools gone.
            whole = between(&whole, &IDENTITY, self.middle, home, z * (0.2 * self.size));
        }
        let mut sheet = Shown { triangles: self.net.triangles.clone(), ..Default::default() };
        let of = |k: usize| f[k];
        for k in 0..self.net.positions.len() {
            let (p, v) = self.point(k, &poses, &of);
            sheet.positions.push(apply_point(&whole, p));
            sheet.values.push(v);
        }
        sheet.normals = normals(&sheet.positions, &sheet.triangles);
        let mut scene = Scene { sheet, bend: nth, angle: now * self.folds[i].angle.to_degrees(), pressed: (DOWN..HELD).contains(&q) && after <= 0.0, ..Default::default() };
        if home < 1.0 {
            // Up far enough for the flanges to come out.
            let raise = (1.3 * self.bends.get(nth).map_or(20.0, |b| b.flange)).clamp(25.0, 160.0);
            let lift = if q < PLACED {
                raise
            } else if q < DOWN {
                raise * (1.0 - smooth((q - PLACED) / (DOWN - PLACED)))
            } else {
                raise * smooth((q - SPRUNG) / (1.0 - SPRUNG))
            } + home * 2.0 * self.size;
            let mut blade = vec![Vec2::new(0.0, 0.0)];
            let turn = tools.tip * (1.0 - tools.flank.cos());
            for k in 1..=6 {
                let a = tools.flank * f64::from(k) / 6.0;
                blade.push(Vec2::new(tools.tip * a.sin(), tools.tip * (1.0 - a.cos())));
            }
            let wide = turn + (tools.blade - tools.tip * tools.flank.sin()).max(0.0) * tools.flank.tan();
            blade.push(Vec2::new(tools.half(wide), wide.min(0.8 * tools.height)));
            blade.push(Vec2::new(tools.blade, tools.height));
            let mut outline = blade.clone();
            outline.extend(blade.iter().skip(1).rev().map(|p| Vec2::new(-p.x, p.y)));
            // The outline lies across the bend: its x is the machine's y, its y the machine's z.
            let across = |z: f64| mat_mul(&machine, &frame(Vec3::new(0.0, 0.0, z), Vec3::Y, Vec3::Z, Vec3::X));
            prism(&[outline], -tools.blade_x, tools.blade_x, Sides::default(), &across(tip + lift), &mut scene.blade);
            let (w, b) = (tools.opening / 2.0, tools.block);
            let groove = w * tools.groove.tan();
            let block = vec![
                Vec2::new(-b, -tools.deep),
                Vec2::new(b, -tools.deep),
                Vec2::new(b, 0.0),
                Vec2::new(w, 0.0),
                Vec2::new(0.0, -groove),
                Vec2::new(-w, 0.0),
                Vec2::new(-b, 0.0),
            ];
            prism(&[block], -tools.x, tools.x, Sides::default(), &across(-0.02 - home * 0.6 * self.size), &mut scene.die);
        }
        scene
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mold::sheet_material;

    /// Sheet `t` thick and `wide`, its middle going straight, round, straight, … (lengths, then the
    /// turn after each in degrees, + up), bent at inside radius `r`.
    fn strip(t: f64, r: f64, wide: f64, path: &[(f64, f64)]) -> Mesh {
        let (mut p, mut g) = (Vec2::new(0.0, 0.0), 0.0f64);
        // Both sides of the sheet, point by point, and the piece each step belongs to.
        let mut rows: Vec<(Vec2, Vec2, u32)> = Vec::new();
        let mut piece = 0;
        for (len, by) in path {
            let side = |p: Vec2, g: f64| (p + Vec2::new(-g.sin(), g.cos()) * (t / 2.0), p - Vec2::new(-g.sin(), g.cos()) * (t / 2.0));
            let (a, b) = side(p, g);
            rows.push((a, b, piece));
            p = p + Vec2::new(g.cos(), g.sin()) * *len;
            let (a, b) = side(p, g);
            rows.push((a, b, piece));
            piece += 1;
            let turn = by.to_radians();
            if turn != 0.0 {
                let m = r + t / 2.0;
                let c = p + Vec2::new(-g.sin(), g.cos()) * (m * turn.signum());
                for k in 0..=12 {
                    let h = g + turn * f64::from(k) / 12.0;
                    let q = c - Vec2::new(-h.sin(), h.cos()) * (m * turn.signum());
                    let (a, b) = side(q, h);
                    rows.push((a, b, piece));
                    p = q;
                }
                g += turn;
                piece += 1;
            }
        }
        let mut m = Mesh::default();
        let mut quad = |q: [Vec3; 4], f: u32| {
            for t in [[q[0], q[1], q[2]], [q[0], q[2], q[3]]] {
                let b = m.positions.len() as u32;
                m.positions.extend(t);
                m.triangles.push([b, b + 1, b + 2]);
                m.tri_face.push(f);
            }
        };
        let v = |p: Vec2, x: f64| Vec3::new(x, p.x, p.y);
        for w in rows.windows(2).filter(|w| w[0].2 == w[1].2) {
            let ((a0, b0, k), (a1, b1, _)) = (w[0], w[1]);
            quad([v(a0, 0.0), v(a0, wide), v(a1, wide), v(a1, 0.0)], 10 + 2 * k);
            quad([v(b0, wide), v(b0, 0.0), v(b1, 0.0), v(b1, wide)], 11 + 2 * k);
            quad([v(b0, 0.0), v(a0, 0.0), v(a1, 0.0), v(b1, 0.0)], 0);
            quad([v(a0, wide), v(b0, wide), v(b1, wide), v(a1, wide)], 1);
        }
        let (s, e) = (rows[0], rows[rows.len() - 1]);
        quad([v(s.1, 0.0), v(s.1, wide), v(s.0, wide), v(s.0, 0.0)], 2);
        quad([v(e.0, 0.0), v(e.0, wide), v(e.1, wide), v(e.1, 0.0)], 3);
        m
    }

    fn volume(s: &Shown) -> f64 {
        s.triangles.iter().map(|t| t.map(|i| s.positions[i as usize])).map(|t| t[0].dot(t[1].cross(t[2])) / 6.0).sum()
    }

    fn box_of(s: &Shown) -> Vec3 {
        let b = s.positions.iter().fold(Aabb3::EMPTY, |b, p| b.union(&Aabb3 { min: *p, max: *p }));
        b.max - b.min
    }

    #[test]
    fn a_channel_goes_flat_and_comes_back() {
        let m = sheet_material("spcc").unwrap();
        let mesh = strip(1.5, 1.5, 80.0, &[(30.0, 90.0), (100.0, 90.0), (30.0, 0.0)]);
        let b = Bending::new(&mesh, m).unwrap();
        assert!((b.thickness - 1.5).abs() < 1e-6, "{}", b.thickness);
        assert_eq!(b.bends.len(), 2);
        assert!(b.bends.iter().all(|x| (x.angle - 90.0).abs() < 0.01 && (x.length - 80.0).abs() < 1e-6 && x.risk == 0), "{:?}", b.bends);
        // Flat: the two flanges, the web and the neutral lines of both bends.
        let long = 160.0 + 2.0 * std::f64::consts::FRAC_PI_2 * (1.5 + NEUTRAL * 1.5);
        assert!((b.blank[0].max(b.blank[1]) - long).abs() < 1e-3 && (b.blank[0].min(b.blank[1]) - 80.0).abs() < 1e-6, "{:?} {long}", b.blank);
        let flat = b.at(0, 0.0, 0.0, Vec3::Z, Vec3::Y, m);
        assert!((box_of(&flat.sheet).z - 1.5).abs() < 0.01, "{:?}", box_of(&flat.sheet));
        assert!((volume(&flat.sheet).abs() / (1.5 * 80.0 * long) - 1.0).abs() < 0.03, "{}", volume(&flat.sheet));
        // Bent and laid down it is the part itself.
        let end = b.at(1, 1.0, 9.0, Vec3::Z, Vec3::Y, m);
        assert!(end.blade.triangles.is_empty());
        for (p, q) in end.sheet.positions.iter().zip(&b.net.positions) {
            assert!(p.dist(*q) < 1e-6, "{p:?} {q:?}");
        }
    }

    /// While it is bent the sheet stays on the V's edges, under the blade and out of both.
    #[test]
    fn the_sheet_lies_on_the_die_under_the_blade() {
        let m = sheet_material("sus304").unwrap();
        let mesh = strip(2.0, 2.0, 60.0, &[(40.0, 90.0), (50.0, -60.0), (40.0, 0.0)]);
        let b = Bending::new(&mesh, m).unwrap();
        for nth in 0..2 {
            for q in [DOWN, 0.45, 0.6, HELD] {
                let s = b.at(nth, q, 0.0, Vec3::Z, Vec3::Y, m);
                let i = b.order[nth];
                let f = s.angle / b.folds[i].angle.to_degrees();
                let mut all = vec![0.0; 2];
                all[b.order[0]] = 1.0;
                all[i] = f;
                let poses = b.poses(&all);
                let tools = b.tools(i, m);
                let (at, tip) = b.set(i, f, &poses, &tools);
                let mut low = f64::INFINITY;
                for k in 0..b.net.positions.len() {
                    let p = apply_point(&at, b.point(k, &poses, &|k| all[k]).0);
                    let half = tools.half(p.z - tip);
                    assert!(p.z <= tip || p.z > tip + tools.height || p.y.abs() > half - 0.15, "bend {nth} at {q}: {p:?} in the blade ({half})");
                    let over = p.z - (p.y.abs() - tools.opening / 2.0) * tools.groove.tan();
                    if p.y.abs() < tools.opening / 2.0 {
                        low = low.min(over);
                    }
                }
                assert!(low > -0.15, "bend {nth} at {q}: {low} into the die");
            }
        }
    }

    #[test]
    fn what_can_not_be_bent_is_refused_and_a_narrow_channel_flagged() {
        let m = sheet_material("spcc").unwrap();
        let e = Bending::new(&strip(2.0, 2.0, 60.0, &[(40.0, 0.0)]), m).err().unwrap();
        assert!(e.contains("no bends"), "{e}");
        // Deep and narrow: the first flange meets the blade.
        let b = Bending::new(&strip(1.5, 1.5, 60.0, &[(60.0, 90.0), (14.0, 90.0), (60.0, 0.0)]), m).unwrap();
        assert_eq!(b.bends[1].risk, 2, "{:?}", b.bends);
        assert!(b.bends[1].why.contains("gooseneck"));
        // Bent sharper than aluminium bears.
        let b = Bending::new(&strip(2.0, 0.5, 60.0, &[(40.0, 90.0), (40.0, 0.0)]), sheet_material("al5052").unwrap()).unwrap();
        assert!(b.bends[0].risk == 2 && b.bends[0].why.contains("crack"), "{:?}", b.bends);
    }
}
