//! What a part looks like while it is being made: a sheet drawn into its shape, and a mold filled.
//!
//! **Forming**: from the finished part alone. Seen along the punch, the sheet is taken in thin
//! wedges round the middle of the drawn shape; in each, material keeps its area (the usual way a
//! blank is developed), so the flat blank, how far the flange is drawn in and where every bit of
//! the sheet is at any depth follow. How much it thins comes from the draw ratio and where the
//! material is (most at the punch's nose, the flange thickens as it is squeezed round).
//!
//! **Filling**: the part's surface up to where [`crate::mold_flow`] says the melt has come.
//!
//! Both are estimates to see and explain a process, not a finite element forming or mold-filling
//! simulation.

use std::collections::HashMap;

use solidcraft_geom::{Mesh, Vec3};

use crate::mold::{MoldMaterial, SheetMaterial};
use crate::mold_flow as mf;

/// Wedges round the middle, and the most triangles shown.
const WEDGES: usize = 96;
const MAX_TRIANGLES: usize = 90_000;

/// A part's surface at a moment, with a number at every corner to colour it by.
#[derive(Clone, Debug, Default)]
pub struct Shown {
    pub positions: Vec<Vec3>,
    pub normals: Vec<Vec3>,
    pub triangles: Vec<[u32; 3]>,
    /// Forming: the change of thickness (−0.2 is 20 % thinner). Filling: when the melt came
    /// (0 the start, 1 the end).
    pub values: Vec<f32>,
}

/// Triangles with shared corners: a corner is shared where the surface runs on smoothly.
pub(crate) struct Net {
    pub(crate) positions: Vec<Vec3>,
    pub(crate) triangles: Vec<[u32; 3]>,
    /// Per corner, the outward normal of the triangles that share it.
    normals: Vec<Vec3>,
    /// Per triangle, which of the triangles given it came from.
    from: Vec<u32>,
}

fn place_key(p: Vec3) -> [i64; 3] {
    [p.x, p.y, p.z].map(|v| (v * 2048.0).round() as i64)
}

/// The triangles with their sides cut where a neighbour's corner stands on them: faces sampled
/// differently along a shared edge lie together in the finished part, but come apart as it bends.
pub(crate) fn stitched(tris: &[[Vec3; 3]]) -> Vec<([Vec3; 3], u32)> {
    let whole = || tris.iter().enumerate().map(|(i, t)| (*t, i as u32)).collect::<Vec<_>>();
    let mut sides: HashMap<([i64; 3], [i64; 3]), u32> = HashMap::new();
    let ends = |a: Vec3, b: Vec3| {
        let (a, b) = (place_key(a), place_key(b));
        if a <= b { (a, b) } else { (b, a) }
    };
    for t in tris {
        for i in 0..3 {
            *sides.entry(ends(t[i], t[(i + 1) % 3])).or_default() += 1;
        }
    }
    let alone = |a: Vec3, b: Vec3| sides.get(&ends(a, b)) == Some(&1);
    let mut corners: HashMap<[i64; 3], Vec3> = HashMap::new();
    let mut open = 0usize;
    for t in tris {
        for i in 0..3 {
            let (a, b) = (t[i], t[(i + 1) % 3]);
            if alone(a, b) {
                open += 1;
                corners.insert(place_key(a), a);
                corners.insert(place_key(b), b);
            }
        }
    }
    if open == 0 || open.saturating_mul(corners.len()) > 200_000_000 {
        return whole();
    }
    let mut corners: Vec<Vec3> = corners.into_values().collect();
    corners.sort_by(|a, b| a.x.total_cmp(&b.x));
    let mut out = Vec::with_capacity(tris.len());
    for (t, from) in whole() {
        let mut todo = vec![t];
        for i in 0..3 {
            let (a, b) = (t[i], t[(i + 1) % 3]);
            if !alone(a, b) {
                continue;
            }
            let (d, l2) = (b - a, (b - a).len2());
            let (lo, hi) = (a.x.min(b.x) - 1e-3, a.x.max(b.x) + 1e-3);
            let first = corners.partition_point(|c| c.x < lo);
            for c in corners.iter().skip(first).take_while(|c| c.x <= hi) {
                let f = (*c - a).dot(d) / l2.max(1e-300);
                if !(f > 1e-4 && f < 1.0 - 1e-4) || (a + d * f).dist(*c) > 2e-3 {
                    continue;
                }
                // The piece whose side it stands on becomes two.
                let hit = todo.iter().enumerate().find_map(|(k, q)| {
                    (0..3).find_map(|j| {
                        let (p, r) = (q[j], q[(j + 1) % 3]);
                        let g = (*c - p).dot(r - p) / (r - p).len2().max(1e-300);
                        (g > 1e-6 && g < 1.0 - 1e-6 && (p + (r - p) * g).dist(*c) <= 2e-3).then_some((k, j))
                    })
                });
                if let Some((k, j)) = hit
                    && todo.len() < 10_000
                {
                    let q = todo.swap_remove(k);
                    let (p, r, o) = (q[j], q[(j + 1) % 3], q[(j + 2) % 3]);
                    todo.extend([[p, *c, o], [*c, r, o]]);
                }
            }
        }
        out.extend(todo.into_iter().map(|q| (q, from)));
    }
    out
}

/// Cuts every side longer than `h` in halves until none is (a side two triangles share is cut the
/// same in both, so no gaps open), then joins the corners.
fn net(tris: &[[Vec3; 3]], mut h: f64) -> Net {
    let count = |h: f64| -> f64 {
        tris.iter()
            .map(|t| {
                let area = (t[1] - t[0]).cross(t[2] - t[0]).len() / 2.0;
                1.0 + 2.5 * area / (h * h) + [t[1] - t[0], t[2] - t[1], t[0] - t[2]].iter().map(|e| e.len() / h).sum::<f64>()
            })
            .sum()
    };
    for _ in 0..40 {
        if count(h) <= MAX_TRIANGLES as f64 {
            break;
        }
        h *= 1.25;
    }
    refined(tris, 12, |a, b| a.dist(b) > h)
}

/// The triangles stitched, the sides `long` says cut in halves until none is (or `rounds` are done),
/// and their corners joined.
pub(crate) fn refined(tris: &[[Vec3; 3]], rounds: usize, long: impl Fn(Vec3, Vec3) -> bool) -> Net {
    let mut now = stitched(tris);
    for _ in 0..rounds {
        let mut next = Vec::with_capacity(now.len() * 2);
        let mut cut = false;
        for (t, from) in &now {
            let long = [0, 1, 2].map(|i| long(t[i], t[(i + 1) % 3]));
            let mid = [0, 1, 2].map(|i| (t[i] + t[(i + 1) % 3]) * 0.5);
            match long.iter().filter(|x| **x).count() {
                0 => next.push((*t, *from)),
                3 => {
                    next.extend([[t[0], mid[0], mid[2]], [mid[0], t[1], mid[1]], [mid[2], mid[1], t[2]], [mid[0], mid[1], mid[2]]].map(|x| (x, *from)));
                }
                1 => {
                    let i = long.iter().position(|x| *x).unwrap_or(0);
                    let (a, b, c, m) = (t[i], t[(i + 1) % 3], t[(i + 2) % 3], mid[i]);
                    next.extend([[a, m, c], [m, b, c]].map(|x| (x, *from)));
                }
                _ => {
                    // The side not cut runs from a to b.
                    let i = long.iter().position(|x| !*x).unwrap_or(0);
                    let (a, b, c) = (t[i], t[(i + 1) % 3], t[(i + 2) % 3]);
                    let (mb, ma) = (mid[(i + 1) % 3], mid[(i + 2) % 3]);
                    next.extend([[ma, mb, c], [a, b, mb], [a, mb, ma]].map(|x| (x, *from)));
                }
            }
            cut |= long.iter().any(|x| *x);
        }
        now = next;
        if !cut || now.len() > MAX_TRIANGLES * 3 {
            break;
        }
    }
    let mut out = Net { positions: Vec::new(), triangles: Vec::new(), normals: Vec::new(), from: Vec::new() };
    let mut seen: HashMap<[i64; 3], Vec<u32>> = HashMap::new();
    for (t, from) in now {
        let Some(n) = (t[1] - t[0]).cross(t[2] - t[0]).normalized() else { continue };
        let ids = t.map(|p| {
            let list = seen.entry(place_key(p)).or_default();
            let same = list.iter().copied().find(|i| out.normals.get(*i as usize).is_some_and(|m| m.dot(n) > 0.8));
            same.unwrap_or_else(|| {
                let id = out.positions.len() as u32;
                out.positions.push(p);
                out.normals.push(n);
                list.push(id);
                id
            })
        });
        out.triangles.push(ids);
        out.from.push(from);
    }
    out
}

/// Normals from the triangles as they lie now.
pub(crate) fn normals(positions: &[Vec3], triangles: &[[u32; 3]]) -> Vec<Vec3> {
    let mut out = vec![Vec3::ZERO; positions.len()];
    for t in triangles {
        let [Some(a), Some(b), Some(c)] = t.map(|i| positions.get(i as usize).copied()) else { continue };
        let n = (b - a).cross(c - a);
        for i in t {
            if let Some(o) = out.get_mut(*i as usize) {
                *o = *o + n;
            }
        }
    }
    out.iter_mut().for_each(|n| *n = n.normalized().unwrap_or(Vec3::Z));
    out
}

/// The section of the drawn shape along one wedge, from the middle out.
#[derive(Clone, Default)]
struct Wedge {
    /// Radius, depth below the flange, and the material inside (∫ρ ds) at the finished shape.
    rho: Vec<f64>,
    depth: Vec<f64>,
    inside: Vec<f64>,
    /// The last point still below the flange.
    open: usize,
}

impl Wedge {
    /// The material inside each point when the draw is `p` of its depth.
    fn at(&self, p: f64) -> Vec<f64> {
        let mut a = 0.0;
        let mut out = Vec::with_capacity(self.rho.len());
        for i in 0..self.rho.len() {
            if i > 0 {
                let (dr, dz) = (self.rho[i] - self.rho[i - 1], (self.depth[i] - self.depth[i - 1]) * p);
                a += 0.5 * (self.rho[i] + self.rho[i - 1]) * dr.hypot(dz);
            }
            out.push(a);
        }
        out
    }

    /// Where the material with `a` inside it is (radius, depth), `inside` being [`Wedge::at`].
    fn place(&self, inside: &[f64], p: f64, a: f64) -> (f64, f64) {
        let o = self.open.min(self.rho.len().saturating_sub(1));
        let (Some(ro), Some(ao)) = (self.rho.get(o), inside.get(o)) else { return (0.0, 0.0) };
        if a >= *ao {
            return ((ro * ro + 2.0 * (a - ao)).max(0.0).sqrt(), 0.0);
        }
        let i = inside.partition_point(|x| *x < a).clamp(1, o.max(1));
        let (a0, a1) = (inside[i - 1], inside[i]);
        let g = if a1 > a0 { ((a - a0) / (a1 - a0)).clamp(0.0, 1.0) } else { 0.0 };
        // Material grows with the square of the radius along a run of the section.
        let (r0, dr) = (self.rho[i - 1], self.rho[i] - self.rho[i - 1]);
        let c = g * (2.0 * r0 + dr);
        let f = c / (r0 + (r0 * r0 + dr * c).max(0.0).sqrt()).max(1e-12);
        (self.rho[i - 1] + (self.rho[i] - self.rho[i - 1]) * f, (self.depth[i - 1] + (self.depth[i] - self.depth[i - 1]) * f) * p)
    }

    /// The angle the section runs at round the material `a`, over about a sheet's thickness `t`.
    fn angle(&self, inside: &[f64], p: f64, a: f64, t: f64) -> f64 {
        let step = t * (2.0 * a.max(t * t)).sqrt();
        let (lo, hi) = (self.place(inside, p, (a - step).max(0.0)), self.place(inside, p, a + step));
        (hi.1 - lo.1).atan2((hi.0 - lo.0).max(1e-9))
    }

    /// The material inside the point of the finished section nearest to (`rho`, `depth`).
    fn material(&self, rho: f64, depth: f64) -> f64 {
        let mut best = (f64::INFINITY, 0.0);
        for i in 1..self.rho.len() {
            let (a, b) = ((self.rho[i - 1], self.depth[i - 1]), (self.rho[i], self.depth[i]));
            let d = (b.0 - a.0, b.1 - a.1);
            let l2 = d.0 * d.0 + d.1 * d.1;
            let f = if l2 > 0.0 { (((rho - a.0) * d.0 + (depth - a.1) * d.1) / l2).clamp(0.0, 1.0) } else { 0.0 };
            let off = (a.0 + d.0 * f - rho).powi(2) + (a.1 + d.1 * f - depth).powi(2);
            if off < best.0 {
                best = (off, self.inside[i - 1] + (self.inside[i] - self.inside[i - 1]) * f * (2.0 * a.0 + f * d.0) / (2.0 * a.0 + d.0).max(1e-12));
            }
        }
        // Past the edge of the section (another wedge's flange is wider): flat on.
        match self.rho.last() {
            Some(last) if rho > *last => self.inside.last().copied().unwrap_or(0.0) + (rho * rho - last * last) / 2.0,
            _ => best.1,
        }
    }
}

/// A corner of the sheet: which wedges it is between, and its material in each.
struct Corner {
    dir: (f64, f64),
    wedge: usize,
    share: f64,
    held: [Held; 2],
}

/// A corner by one wedge: the material under it, how far off the section it lies (radius, depth:
/// the sheet's thickness on the outer skin) and how the section runs there, in the finished part.
#[derive(Clone, Copy, Default)]
struct Held {
    material: f64,
    off: (f64, f64),
    angle: f64,
    /// Which skin it is of: a thickness off the section or none; no telling at the rim.
    skin: Option<f64>,
}

/// What a draw comes to.
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct Draw {
    /// The sheet (mm), the deepest it goes, the flat blank (mm, its long and short side; mm²).
    pub thickness: f64,
    pub depth: f64,
    pub blank: [f64; 2],
    pub blank_area: f64,
    /// Blank to opening, both as circles of the same area; and the most one draw takes.
    pub ratio: f64,
    pub ratio_limit: f64,
    /// The most it thins (%), where, and what the material bears.
    pub thinning: f64,
    pub thinning_at: [f64; 3],
    pub thinning_limit: f64,
    /// The punch's force (kN).
    pub force: f64,
    /// 0 it draws, 1 close to its limit, 2 likely to tear: more draws or bigger radii.
    pub risk: u8,
}

/// The most a material is drawn at once (blank to punch), and the thinning it bears (%): usual
/// workshop figures.
fn limits(m: &SheetMaterial) -> (f64, f64) {
    match m.id {
        "spfh590" => (1.8, 14.0),
        "sphc" => (1.95, 22.0),
        "sus304" => (2.0, 28.0),
        "sus430" => (1.9, 20.0),
        "al1100" => (1.9, 20.0),
        "al5052" => (1.8, 15.0),
        "brass" | "copper" => (2.0, 27.0),
        _ => (2.05, 25.0),
    }
}

/// A sheet part, able to show itself at any depth of its draw.
pub struct Forming {
    frame: mf::Frame,
    middle: (f64, f64),
    level: f64,
    net: Net,
    corners: Vec<Corner>,
    wedges: Vec<Wedge>,
    /// The material inside the punch's nose and inside the opening, over the wedges.
    nose: f64,
    ln_ratio: f64,
    pub draw: Draw,
}

fn arr(v: Vec3) -> [f64; 3] {
    [v.x, v.y, v.z]
}

impl Forming {
    /// `way`: the way the punch goes (None: found from the part).
    pub fn new(mesh: &Mesh, way: Option<Vec3>, material: &SheetMaterial) -> Result<Forming, String> {
        if mesh.triangles.is_empty() || mesh.triangles.len() > 400_000 {
            return Err("the part has no solid, or too detailed a one".into());
        }
        let b = mesh.bounds();
        match way {
            Some(w) => Forming::along(mesh, w, material),
            None => {
                // A drawn part is flattest along the punch; either way up.
                let s = b.max - b.min;
                let axis = if s.z <= s.x.min(s.y) * 1.5 || (s.z <= s.x && s.z <= s.y) {
                    Vec3::Z
                } else if s.x <= s.y {
                    Vec3::X
                } else {
                    Vec3::Y
                };
                match (Forming::along(mesh, -axis, material), Forming::along(mesh, axis, material)) {
                    (Ok(a), Ok(b)) => Ok(if a.draw.depth >= b.draw.depth { a } else { b }),
                    (Ok(a), Err(_)) | (Err(_), Ok(a)) => Ok(a),
                    (Err(e), Err(_)) => Err(e),
                }
            }
        }
    }

    fn along(mesh: &Mesh, way: Vec3, material: &SheetMaterial) -> Result<Forming, String> {
        let frame = mf::Frame::new(arr(-way)).ok_or("the punch needs a direction")?;
        let local = |p: Vec3| {
            let [x, y, z] = frame.to(arr(p));
            Vec3::new(x, y, z)
        };
        let faces: Vec<u32> = (0..mesh.triangles.len()).map(|i| mesh.tri_face.get(i).copied().unwrap_or(i as u32)).collect();
        let tris: Vec<[Vec3; 3]> = mesh.triangles.iter().filter_map(|t| mesh.tri(t)).map(|t| t.map(local)).collect();
        if tris.len() != faces.len() || tris.iter().flatten().any(|p| !p.is_finite()) {
            return Err("the part's surface can't be read".into());
        }
        let up = |t: &[Vec3; 3]| (t[1] - t[0]).cross(t[2] - t[0]).normalized().map_or(0.0, |n| n.z);
        let (mut volume, mut area) = (0.0, 0.0);
        for t in &tris {
            volume += t[0].dot(t[1].cross(t[2])) / 6.0;
            area += (t[1] - t[0]).cross(t[2] - t[0]).len() / 2.0;
        }
        let thickness = 2.0 * volume.abs() / area.max(1e-9);
        let (lo, hi) = tris.iter().flatten().fold((f64::INFINITY, f64::NEG_INFINITY), |a, p| (a.0.min(p.z), a.1.max(p.z)));
        let size = tris.iter().flatten().fold(0.0f64, |a, p| a.max(p.dist(tris[0][0])));
        if !(thickness > 1e-4 && thickness < size * 0.2) {
            return Err("this is no sheet part: its walls are too thick for its size".into());
        }
        // The middle of what is drawn: the lower half's upward faces.
        let half = 0.5 * (lo + hi);
        let (mut w, mut c) = (0.0, (0.0, 0.0));
        for t in tris.iter().filter(|t| up(t) > 0.3) {
            let m = (t[0] + t[1] + t[2]) * (1.0 / 3.0);
            if m.z < half {
                let a = (t[1] - t[0]).cross(t[2] - t[0]).len();
                (w, c) = (w + a, (c.0 + m.x * a, c.1 + m.y * a));
            }
        }
        if w < 1e-9 {
            return Err("nothing is drawn that way: give the way the punch goes".into());
        }
        let middle = (c.0 / w, c.1 / w);
        // The upward skin cut by a plane in each wedge.
        let mut wedges: Vec<Wedge> = Vec::with_capacity(WEDGES);
        let mut edge = Vec::with_capacity(WEDGES);
        for k in 0..WEDGES {
            let (sin, cos) = (k as f64 / WEDGES as f64 * std::f64::consts::TAU).sin_cos();
            let mut segs: Vec<[f64; 4]> = Vec::new();
            for t in tris.iter().filter(|t| up(t) > 0.02) {
                let q = t.map(|p| {
                    let (x, y) = (p.x - middle.0, p.y - middle.1);
                    // A corner on the cutting plane is on it exactly, so an edge along the plane is
                    // cut at its ends and not somewhere between.
                    let off = y * cos - x * sin;
                    (x * cos + y * sin, if off.abs() < size * 1e-9 { 0.0 } else { off }, p.z)
                });
                let mut hit: Vec<(f64, f64)> = Vec::with_capacity(3);
                for i in 0..3 {
                    let (a, b) = (q[i], q[(i + 1) % 3]);
                    if (a.1 < 0.0) != (b.1 < 0.0) {
                        let f = a.1 / (a.1 - b.1);
                        hit.push((a.0 + (b.0 - a.0) * f, a.2 + (b.2 - a.2) * f));
                    }
                }
                if let [a, b] = hit[..] {
                    let (a, b) = if a.0 <= b.0 { (a, b) } else { (b, a) };
                    if b.0 > 0.0 && b.0 - a.0 > 1e-9 {
                        segs.push([a.0, a.1, b.0, b.1]);
                    }
                }
            }
            let tiny = size * 1e-6;
            let mut at: Vec<f64> = segs.iter().flat_map(|s| [s[0] - tiny, s[0] + tiny, s[2] - tiny, s[2] + tiny]).filter(|r| *r > 0.0).collect();
            at.push(tiny);
            at.sort_by(f64::total_cmp);
            at.dedup_by(|a, b| (*a - *b).abs() < tiny * 0.5);
            let mut wedge = Wedge::default();
            for r in at.iter().take(4000) {
                let z = segs.iter().filter(|s| s[0] <= *r && *r <= s[2]).map(|s| s[1] + (s[3] - s[1]) * (r - s[0]) / (s[2] - s[0])).fold(f64::NEG_INFINITY, f64::max);
                // A hole in the sheet: as if it were closed.
                let z = if z.is_finite() { z } else { wedge.depth.last().copied().unwrap_or(f64::NAN) };
                if z.is_finite() {
                    wedge.rho.push(*r);
                    wedge.depth.push(z);
                }
            }
            if wedge.rho.len() < 2 {
                return Err("the middle of the drawn shape is open: it can't be shown forming".into());
            }
            edge.push(wedge.depth.last().copied().unwrap_or(hi));
            wedges.push(wedge);
        }
        edge.sort_by(f64::total_cmp);
        let level = edge[edge.len() / 2];
        let depth = level - wedges.iter().flat_map(|w| w.depth.iter().copied()).fold(f64::INFINITY, f64::min);
        if depth < thickness * 0.8 {
            return Err("nothing is drawn that way: give the way the punch goes".into());
        }
        let (mut blank_area, mut open_area, mut nose, mut around) = (0.0, 0.0, 0.0, 0.0);
        let step = std::f64::consts::TAU / WEDGES as f64;
        let (mut ext, mut last_open) = ([0.0f64; 4], None);
        for (k, w) in wedges.iter_mut().enumerate() {
            w.depth.iter_mut().for_each(|z| *z = level - *z);
            w.open = w.depth.iter().rposition(|d| *d > (depth * 0.03).max(thickness * 0.05)).unwrap_or(0);
            // The flange itself is taken as flat.
            for d in w.depth.iter_mut().skip(w.open + 1) {
                *d = 0.0;
            }
            // The step up out of the shape is part of it.
            w.open = (w.open + 1).min(w.rho.len() - 1);
            w.inside = w.at(1.0);
            let total = w.inside.last().copied().unwrap_or(0.0);
            let ro = w.rho[w.open];
            blank_area += total * step;
            open_area += ro * ro / 2.0 * step;
            let foot = w.depth.iter().position(|d| *d < depth * 0.9).unwrap_or(1).max(1) - 1;
            nose += w.inside[foot] / WEDGES as f64;
            let (sin, cos) = (k as f64 * step).sin_cos();
            let r0 = (2.0 * total).sqrt();
            ext = [ext[0].max(r0 * cos), ext[1].max(-r0 * cos), ext[2].max(r0 * sin), ext[3].max(-r0 * sin)];
            let o = (ro * cos, ro * sin);
            around += last_open.map_or(0.0, |l: (f64, f64)| (o.0 - l.0).hypot(o.1 - l.1));
            last_open = Some(o);
        }
        around *= WEDGES as f64 / (WEDGES as f64 - 1.0);
        let ratio = (blank_area / open_area.max(1e-9)).sqrt().max(1.0);
        // Fine enough for the sheet to run over the die's edge.
        let h = (size / 60.0).min(depth / 6.0).max(size / 160.0);
        let net = net(&tris, h);
        let corners = net
            .positions
            .iter()
            .zip(&net.normals)
            .map(|(p, n)| {
                let (x, y) = (p.x - middle.0, p.y - middle.1);
                let (rho, d) = (x.hypot(y), level - p.z);
                let turn = y.atan2(x).rem_euclid(std::f64::consts::TAU) / step;
                let wedge = (turn as usize).min(WEDGES - 1);
                let of = |k: usize| {
                    let Some(w) = wedges.get(k % WEDGES) else { return Held::default() };
                    let material = w.material(rho, d);
                    let (r, z) = w.place(&w.inside, 1.0, material);
                    let angle = w.angle(&w.inside, 1.0, material, thickness);
                    let out = if rho > 1e-9 { (n.x * x + n.y * y) / rho } else { 0.0 };
                    let up = out * angle.sin() + n.z * angle.cos();
                    let skin = if up > 0.35 { Some(0.0) } else if up < -0.35 { Some(thickness) } else { None };
                    Held { material, off: (rho - r, d - z), angle, skin }
                };
                Corner {
                    dir: if rho > 1e-9 { (x / rho, y / rho) } else { (0.0, 0.0) },
                    wedge,
                    share: (turn - wedge as f64).clamp(0.0, 1.0),
                    held: [of(wedge), of(wedge + 1)],
                }
            })
            .collect();
        let (ratio_limit, thinning_limit) = limits(material);
        let mut out = Forming {
            frame,
            middle,
            level,
            net,
            corners,
            wedges,
            nose,
            ln_ratio: ratio.ln(),
            draw: Draw {
                thickness,
                depth,
                blank: [(ext[0] + ext[1]).max(ext[2] + ext[3]), (ext[0] + ext[1]).min(ext[2] + ext[3])],
                blank_area,
                ratio,
                ratio_limit,
                thinning: 0.0,
                thinning_at: [0.0; 3],
                thinning_limit,
                force: around * thickness * material.uts * ((ratio - 1.0) / (ratio_limit - 1.0)).clamp(0.15, 1.0) / 1000.0,
                risk: 0,
            },
        };
        let last = out.at(1.0);
        if let Some((v, p)) = last.values.iter().zip(&last.positions).min_by(|a, b| a.0.total_cmp(b.0)) {
            out.draw.thinning = f64::from(-*v).max(0.0) * 100.0;
            out.draw.thinning_at = arr(*p);
        }
        let near = (ratio / ratio_limit).max(out.draw.thinning / thinning_limit);
        out.draw.risk = if near >= 1.0 { 2 } else { u8::from(near >= 0.85) };
        Ok(out)
    }

    /// How much thicker (thinner: below 0, as a strain) the material `a` of wedge `w` is, now at
    /// radius `r`.
    fn strain(&self, w: &Wedge, inside: &[f64], a: f64, r: f64, p: f64) -> f64 {
        let pull = 0.30 * self.ln_ratio * (p / 0.45).min(1.0);
        // Squeezed round as it is drawn in: thicker.
        let first = (2.0 * a).max(1e-12).sqrt();
        let round = if r > 1e-6 { (r / first).ln().min(0.0) } else { 0.0 };
        let opened = inside.get(w.open).copied().unwrap_or(0.0);
        let total = w.inside.last().copied().unwrap_or(a).max(opened + 1e-9);
        let where_ = if a <= self.nose {
            0.35 + 0.65 * (a / self.nose.max(1e-9)).powi(4)
        } else if a <= opened {
            1.0 - 0.65 * (a - self.nose) / (opened - self.nose).max(1e-9)
        } else {
            0.35 * (1.0 - (a - opened) / (total - opened)).clamp(0.0, 1.0).powi(2)
        };
        0.45 * (-round).min(0.6) - pull * where_
    }

    /// The sheet when the punch is `p` (0 flat, 1 finished) of the way.
    pub fn at(&self, p: f64) -> Shown {
        let p = if p.is_finite() { p.clamp(0.0, 1.0) } else { 1.0 };
        let now: Vec<Vec<f64>> = self.wedges.iter().map(|w| w.at(p)).collect();
        let t = self.draw.thickness;
        let mut positions = Vec::with_capacity(self.corners.len());
        let mut values = Vec::with_capacity(self.corners.len());
        for (q, c) in self.net.positions.iter().zip(&self.corners) {
            let (mut dr, mut dz, mut thick) = (0.0, 0.0, 0.0);
            for (j, share) in [(0, 1.0 - c.share), (1, c.share)] {
                let k = (c.wedge + j) % WEDGES;
                let (Some(w), Some(inside)) = (self.wedges.get(k), now.get(k)) else { continue };
                let held = c.held[j];
                let a = held.material;
                let (r1, d1) = w.place(&w.inside, 1.0, a);
                let (r, d) = w.place(inside, p, a);
                // The outer skin stays a thickness off, square to the sheet as this turns.
                let angle = w.angle(inside, p, a, t);
                let (sin, cos) = (angle - held.angle).sin_cos();
                let mut off = (held.off.0 * cos - held.off.1 * sin, held.off.0 * sin + held.off.1 * cos);
                if let Some(skin) = held.skin {
                    let (sin, cos) = angle.sin_cos();
                    off = (off.0 * p - sin * skin * (1.0 - p), off.1 * p + cos * skin * (1.0 - p));
                } else {
                    off = (off.0 * p, off.1 * p + off.1.clamp(0.0, t) * (1.0 - p));
                }
                dr += (r + off.0 - r1 - held.off.0) * share;
                dz += (d1 + held.off.1 - d - off.1) * share;
                thick += share * self.strain(w, inside, a, r, p);
            }
            positions.push(Vec3::new(q.x + c.dir.0 * dr, q.y + c.dir.1 * dr, q.z + dz));
            values.push((thick.exp() - 1.0) as f32);
        }
        let normals = normals(&positions, &self.net.triangles);
        let back = |v: Vec3| {
            let [x, y, z] = self.frame.from(arr(v));
            Vec3::new(x, y, z)
        };
        Shown {
            positions: positions.into_iter().map(back).collect(),
            normals: normals.into_iter().map(back).collect(),
            triangles: self.net.triangles.clone(),
            values,
        }
    }
}

/// A die set made from the part itself, with what it is of.
pub struct Tools {
    /// `values` are 1 on the faces the cut makes.
    pub punch: Shown,
    pub die: Shown,
    pub holder: Shown,
}

/// Surfaces put together from rows of points.
#[derive(Default)]
struct Skin {
    out: Shown,
}

impl Skin {
    /// A strip between rows of as many points each, smooth within itself; `flip` turns it over.
    fn rows(&mut self, rows: &[Vec<Vec3>], wrap: bool, flip: bool) {
        let n = rows.first().map_or(0, Vec::len);
        if n < 2 || rows.iter().any(|r| r.len() != n) {
            return;
        }
        let base = self.out.positions.len() as u32;
        let (count, n) = (rows.len() as u32, n as u32);
        let positions: Vec<Vec3> = rows.iter().flatten().copied().collect();
        let mut tris = Vec::new();
        for k in 0..if wrap { count } else { count.saturating_sub(1) } {
            let m = (k + 1) % count;
            for i in 0..n - 1 {
                let (a, b, c, d) = (k * n + i, k * n + i + 1, m * n + i, m * n + i + 1);
                let two = if flip { [[a, c, b], [b, c, d]] } else { [[a, b, c], [b, d, c]] };
                tris.extend(two);
            }
        }
        self.out.normals.extend(normals(&positions, &tris));
        self.out.values.extend(std::iter::repeat_n(0.0, positions.len()));
        self.out.positions.extend(positions);
        self.out.triangles.extend(tris.into_iter().map(|t| t.map(|i| i + base)));
    }
}

/// Points along each half of a section, and round it.
const ALONG: usize = 44;

impl Forming {
    /// The way the punch goes, in the part's coordinates.
    pub fn way(&self) -> Vec3 {
        let [x, y, z] = self.frame.from([0.0, 0.0, -1.0]);
        Vec3::new(x, y, z)
    }

    fn dir(&self, k: usize) -> (f64, f64) {
        let (sin, cos) = ((k % WEDGES) as f64 / WEDGES as f64 * std::f64::consts::TAU).sin_cos();
        (cos, sin)
    }

    fn at_wedge(&self, k: usize, rho: f64, z: f64) -> Vec3 {
        let (x, y) = self.dir(k);
        Vec3::new(self.middle.0 + x * rho, self.middle.1 + y * rho, z)
    }

    fn back(&self, s: &mut Shown) {
        let back = |v: Vec3| {
            let [x, y, z] = self.frame.from(arr(v));
            Vec3::new(x, y, z)
        };
        s.positions.iter_mut().for_each(|p| *p = back(*p));
        s.normals.iter_mut().for_each(|p| *p = back(*p));
    }

    /// The wedge the cut starts at, when the half of the part that lies `side` ways is left away.
    fn cut_from(&self, side: Vec3) -> usize {
        let [x, y, _] = self.frame.to(arr(side));
        // From there half way round everything lies the other way.
        let turn = (y.atan2(x) + std::f64::consts::FRAC_PI_2).rem_euclid(std::f64::consts::TAU);
        (turn / std::f64::consts::TAU * WEDGES as f64).round() as usize % WEDGES
    }

    /// The part's section along a wedge from the middle to its opening, in even steps:
    /// (radius, depth).
    fn section(&self, w: &Wedge) -> Vec<(f64, f64)> {
        let end = (w.open + 1).min(w.rho.len());
        let pts: Vec<(f64, f64)> = w.rho.iter().copied().zip(w.depth.iter().copied()).take(end).collect();
        let gap = |a: (f64, f64), b: (f64, f64)| (a.0 - b.0).hypot(a.1 - b.1);
        let whole: f64 = pts.windows(2).map(|p| gap(p[0], p[1])).sum();
        let mut out = Vec::with_capacity(ALONG + 1);
        let (mut i, mut past) = (1, 0.0);
        for k in 0..=ALONG {
            let want = whole * k as f64 / ALONG as f64;
            while i + 1 < pts.len() && past + gap(pts[i - 1], pts[i]) < want {
                past += gap(pts[i - 1], pts[i]);
                i += 1;
            }
            let (Some(a), Some(b)) = (pts.get(i - 1), pts.get(i)) else { break };
            let f = ((want - past) / gap(*a, *b).max(1e-12)).clamp(0.0, 1.0);
            out.push((a.0 + (b.0 - a.0) * f, a.1 + (b.1 - a.1) * f));
        }
        out
    }

    /// A punch, a die and a blank holder that make this part. The punch is `up` over the bottom
    /// of its way, the holder `off` over the sheet. With `side` the half that way is cut off.
    pub fn tools(&self, up: f64, off: f64, side: Option<Vec3>) -> Tools {
        let (t, depth) = (self.draw.thickness, self.draw.depth);
        let ks: Vec<usize> = match side {
            Some(s) => {
                let k = self.cut_from(s);
                (k..=k + WEDGES / 2).collect()
            }
            None => (0..WEDGES).collect(),
        };
        let wrap = side.is_none();
        // The blocks are square to the part's own axes, a margin round the blank.
        let to = |v: Vec3| self.frame.to(arr(v));
        let mut axes = [Vec3::X, Vec3::Y, Vec3::Z].map(to);
        axes.sort_by(|a, b| a[2].abs().total_cmp(&b[2].abs()));
        let along = |k: usize| {
            let (x, y) = self.dir(k);
            (( x * axes[0][0] + y * axes[0][1]).abs(), (x * axes[1][0] + y * axes[1][1]).abs())
        };
        let (mut hx, mut hy) = (0.0f64, 0.0f64);
        for (k, w) in self.wedges.iter().enumerate() {
            let r = (2.0 * w.inside.last().copied().unwrap_or(0.0)).sqrt();
            let (x, y) = along(k);
            (hx, hy) = (hx.max(r * x), hy.max(r * y));
        }
        let margin = 0.06 * (hx + hy) + 4.0 * t;
        let edge = |k: usize, less: f64| {
            let (x, y) = along(k);
            ((hx + margin - less) / x.max(1e-9)).min((hy + margin - less) / y.max(1e-9))
        };
        let (mut punch, mut die, mut holder) = (Skin::default(), Skin::default(), Skin::default());
        let base = self.level - depth - t - (0.35 * depth).max(12.0 * t).max(8.0);
        let crown = self.level + up + (0.9 * depth).max(14.0 * t);
        let high = self.level + off + (0.35 * depth).max(7.0 * t);
        let mut rows: [Vec<Vec<Vec3>>; 6] = Default::default();
        for k in &ks {
            let Some(w) = self.wedges.get(k % WEDGES) else { continue };
            let pts = self.section(w);
            if pts.len() != ALONG + 1 {
                return Tools { punch: Shown::default(), die: Shown::default(), holder: Shown::default() };
            }
            let slope = |i: usize| {
                let (a, b) = (pts[i.saturating_sub(1)], pts[(i + 1).min(ALONG)]);
                (b.1 - a.1).atan2((b.0 - a.0).max(1e-9))
            };
            // The punch goes straight up from where the wall turns out into the flange.
            let turn = (0..=ALONG).find(|i| pts[*i].1 < 0.5 * depth && slope(*i).abs() < 0.9).unwrap_or(ALONG);
            let top_r = pts[turn].0;
            let mut under = Vec::new();
            let mut over = Vec::new();
            let mut shoulder = Vec::new();
            for (i, p) in pts.iter().enumerate() {
                let r = p.0.min(top_r);
                let z = if i > turn { self.level + up } else { self.level - p.1 + up };
                under.push(self.at_wedge(*k, r, z + 0.02 * t));
                over.push(self.at_wedge(*k, r, crown));
                let a = slope(i);
                shoulder.push(self.at_wedge(*k, p.0 - a.sin() * t, (self.level - p.1 - a.cos() * t).min(self.level - t)));
            }
            let rim = edge(*k, 0.0);
            let open = pts[ALONG].0;
            for i in 1..=4 {
                shoulder.push(self.at_wedge(*k, open + (rim - open) * f64::from(i) / 4.0, self.level - t));
            }
            let floor: Vec<Vec3> = shoulder.iter().map(|p| Vec3::new(p.x, p.y, base)).collect();
            let hold = |z: f64| -> Vec<Vec3> {
                let (a, b) = (open + 2.0 * t, edge(*k, 0.3 * margin));
                (0..=4).map(|i| self.at_wedge(*k, a + (b.max(a) - a) * f64::from(i) / 4.0, z)).collect()
            };
            for (row, new) in rows.iter_mut().zip([under, over, floor, shoulder, hold(self.level + off), hold(high)]) {
                row.push(new);
            }
        }
        let end = |row: &[Vec<Vec3>], first: bool| -> Vec<Option<Vec3>> { row.iter().map(|r| if first { r.first() } else { r.last() }.copied()).collect() };
        for (skin, low, top, ring) in [(&mut punch, 0, 1, false), (&mut die, 2, 3, false), (&mut holder, 4, 5, true)] {
            let (Some(low), Some(top)) = (rows.get(low), rows.get(top)) else { continue };
            skin.rows(low, wrap, true);
            skin.rows(top, wrap, false);
            let sides = if ring { vec![false, true] } else { vec![false] };
            for first in sides {
                let wall: Vec<Vec<Vec3>> = end(low, first).into_iter().zip(end(top, first)).filter_map(|(a, b)| Some(vec![a?, b?])).collect();
                skin.rows(&wall, wrap, !first);
            }
            if !wrap && let (Some(a), Some(b), Some(c), Some(d)) = (low.first(), top.first(), low.last(), top.last()) {
                skin.rows(&[a.clone(), b.clone()], false, false);
                skin.rows(&[c.clone(), d.clone()], false, true);
                // Marked, so a cut face can be told from an outside.
                let cut = 2 * a.len() + 2 * c.len();
                let from = skin.out.values.len().saturating_sub(cut);
                skin.out.values.iter_mut().skip(from).for_each(|v| *v = 1.0);
            }
            self.back(&mut skin.out);
        }
        Tools { punch: punch.out, die: die.out, holder: holder.out }
    }

    /// The sheet at `p` with the half that lies `side` ways cut off and the cut closed.
    ///
    /// Also the line of the steel in the cut (each piece with its change of thickness), to be
    /// drawn over it: a sheet is thin beside its tools.
    pub fn cut(&self, p: f64, side: Vec3) -> (Shown, Vec<(Vec3, Vec3, f32)>) {
        let p = if p.is_finite() { p.clamp(0.0, 1.0) } else { 1.0 };
        let whole = self.at(p);
        let k0 = self.cut_from(side);
        // Square to the cut, toward what is left away.
        let (x, y) = self.dir(k0);
        let away = {
            let [a, b, c] = self.frame.from([y, -x, 0.0]);
            Vec3::new(a, b, c)
        };
        let mid = {
            let [a, b, c] = self.frame.from([self.middle.0, self.middle.1, self.level]);
            Vec3::new(a, b, c)
        };
        let far: Vec<f64> = whole.positions.iter().map(|q| (*q - mid).dot(away)).collect();
        let mut out = Shown { positions: whole.positions.clone(), normals: whole.normals.clone(), triangles: Vec::new(), values: whole.values.clone() };
        for t in &whole.triangles {
            let [Some(a), Some(b), Some(c)] = t.map(|i| far.get(i as usize).copied()) else { continue };
            let v = [a, b, c];
            let mut ring: Vec<u32> = Vec::with_capacity(4);
            for i in 0..3 {
                let j = (i + 1) % 3;
                if v[i] <= 0.0 {
                    ring.push(t[i]);
                }
                if (v[i] <= 0.0) != (v[j] <= 0.0) {
                    let f = v[i] / (v[i] - v[j]);
                    let (m, n) = (t[i] as usize, t[j] as usize);
                    let id = out.positions.len() as u32;
                    out.positions.push(whole.positions[m] + (whole.positions[n] - whole.positions[m]) * f);
                    out.normals.push(whole.normals[m]);
                    out.values.push(whole.values[m] + (whole.values[n] - whole.values[m]) * f as f32);
                    ring.push(id);
                }
            }
            for k in 1..ring.len().saturating_sub(1) {
                out.triangles.push([ring[0], ring[k], ring[k + 1]]);
            }
        }
        let mut line = Vec::new();
        // The cut through the steel itself.
        let t = self.draw.thickness;
        for (k, flip) in [(k0, false), (k0 + WEDGES / 2, true)] {
            let Some(w) = self.wedges.get(k % WEDGES) else { continue };
            let inside = w.at(p);
            let total = w.inside.last().copied().unwrap_or(0.0);
            let (mut low, mut top, mut values) = (Vec::new(), Vec::new(), Vec::new());
            for i in 0..=160 {
                let f = f64::from(i) / 160.0;
                let a = total * f * f;
                let (r, d) = w.place(&inside, p, a);
                let angle = w.angle(&inside, p, a, t);
                let strain = self.strain(w, &inside, a, r, p);
                let thick = t * strain.exp();
                top.push(self.at_wedge(k, r, self.level - d));
                low.push(self.at_wedge(k, r - angle.sin() * thick, self.level - d - angle.cos() * thick));
                values.push((strain.exp() - 1.0) as f32);
            }
            let mid: Vec<Vec3> = low.iter().zip(&top).map(|(a, b)| (*a + *b) * 0.5).collect();
            for (m, v) in mid.windows(2).zip(&values) {
                let ends = [m[0], m[1]].map(|q| {
                    let [a, b, c] = self.frame.from(arr(q));
                    Vec3::new(a, b, c) + away * (0.2 * t)
                });
                line.push((ends[0], ends[1], *v));
            }
            let mut skin = Skin::default();
            skin.rows(&[low, top], false, flip);
            self.back(&mut skin.out);
            let base = out.positions.len() as u32;
            out.positions.extend(skin.out.positions);
            out.normals.extend(skin.out.normals);
            out.values.extend(values.iter().chain(&values));
            out.triangles.extend(skin.out.triangles.into_iter().map(|t| t.map(|i| i + base)));
        }
        (out, line)
    }
}

/// What a fill comes to.
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct FillNumbers {
    pub fill_time: f64,
    pub pressure: f64,
    pub flow_length: f64,
    /// cm³.
    pub volume: f64,
    pub gate: [f64; 3],
    /// Trouble spots and when the melt gets there (0 to 1).
    pub welds: Vec<([f64; 3], f32)>,
    pub air: Vec<([f64; 3], f32)>,
    pub frozen: Vec<([f64; 3], f32)>,
    pub last: [f64; 3],
}

/// A molded part, able to show how far the melt has come.
pub struct Filling {
    net: Net,
    time: Vec<f32>,
    pub numbers: FillNumbers,
}

impl Filling {
    pub fn new(mesh: &Mesh, gate: Option<Vec3>, material: &MoldMaterial) -> Result<Filling, String> {
        if mesh.triangles.len() > 400_000 {
            return Err("the part is too detailed".into());
        }
        let tris: Vec<[Vec3; 3]> = mesh.triangles.iter().filter_map(|t| mesh.tri(t)).collect();
        let part = mf::Part::new(&tris.iter().map(|t| t.map(arr)).collect::<Vec<_>>(), [0.0, 0.0, 1.0])?;
        let f = mf::fill(&part, material, gate.map(arr), None, 120_000)?;
        let net = net(&tris, f.vox.cell * 1.5);
        let total = f.fill_time.max(1e-9) as f32;
        let mut time: Vec<f32> =
            net.positions.iter().zip(&net.normals).map(|(p, n)| f.at(arr(*p), arr(*n)).map_or(f32::NAN, |x| (x.0 / total).clamp(0.0, 1.0))).collect();
        // A corner between two cubes takes its neighbours' time.
        for _ in 0..6 {
            let mut sum = vec![(0.0f32, 0u32); time.len()];
            for t in &net.triangles {
                for i in t {
                    if let Some(v) = time.get(*i as usize).copied().filter(|v| v.is_finite()) {
                        for j in t {
                            if let Some(s) = sum.get_mut(*j as usize) {
                                *s = (s.0 + v, s.1 + 1);
                            }
                        }
                    }
                }
            }
            for (v, s) in time.iter_mut().zip(&sum) {
                if !v.is_finite() && s.1 > 0 {
                    *v = s.0 / s.1 as f32;
                }
            }
        }
        time.iter_mut().filter(|v| !v.is_finite()).for_each(|v| *v = 1.0);
        // The front runs smoothly, not along the cubes the fill was worked out in.
        for _ in 0..8 {
            let mut sum: Vec<(f32, u32)> = time.iter().map(|v| (*v, 1)).collect();
            for t in &net.triangles {
                for (i, j) in [(0, 1), (1, 2), (2, 0)] {
                    let (Some(i), Some(j)) = (t.get(i), t.get(j)) else { continue };
                    let (a, b) = (time.get(*i as usize).copied().unwrap_or(1.0), time.get(*j as usize).copied().unwrap_or(1.0));
                    for (k, v) in [(i, b), (j, a)] {
                        if let Some(s) = sum.get_mut(*k as usize) {
                            *s = (s.0 + v, s.1 + 1);
                        }
                    }
                }
            }
            time.iter_mut().zip(&sum).for_each(|(v, s)| *v = s.0 / s.1 as f32);
        }
        // All of it, from the first drop to the last.
        let (lo, hi) = time.iter().fold((1.0f32, 0.0f32), |a, v| (a.0.min(*v), a.1.max(*v)));
        if hi > lo {
            time.iter_mut().for_each(|v| *v = (*v - lo) / (hi - lo));
        }
        let when = |list: &[mf::P3]| -> Vec<([f64; 3], f32)> {
            list.iter()
                .map(|p| {
                    let t = f.vox.find(f.frame.to(*p)).and_then(|i| f.time.get(i)).map_or(1.0, |t| (*t / total).clamp(0.0, 1.0));
                    (*p, t)
                })
                .collect()
        };
        let numbers = FillNumbers {
            fill_time: f.fill_time,
            pressure: f.pressure_needed,
            flow_length: f.flow_length,
            volume: f.volume / 1000.0,
            gate: f.gate,
            welds: when(&f.welds),
            air: when(&f.air),
            frozen: when(&f.frozen),
            last: f.last,
        };
        Ok(Filling { net, time, numbers })
    }

    /// The surface the melt has reached when `p` (0 to 1) of the fill is over.
    pub fn at(&self, p: f64) -> Shown {
        let p = if p.is_finite() { p.clamp(0.0, 1.0) as f32 } else { 1.0 };
        let n = &self.net;
        if p >= 1.0 {
            return Shown { positions: n.positions.clone(), normals: n.normals.clone(), triangles: n.triangles.clone(), values: self.time.clone() };
        }
        let mut out = Shown { positions: n.positions.clone(), normals: n.normals.clone(), triangles: Vec::new(), values: self.time.clone() };
        for t in &n.triangles {
            let [Some(a), Some(b), Some(c)] = t.map(|i| self.time.get(i as usize).copied()) else { continue };
            let v = [a, b, c];
            let wet = v.iter().filter(|x| **x <= p).count();
            if wet == 3 {
                out.triangles.push(*t);
            }
            if wet == 0 || wet == 3 {
                continue;
            }
            // Up to the front, straight across the triangle.
            let mut ring: Vec<u32> = Vec::with_capacity(4);
            for i in 0..3 {
                let j = (i + 1) % 3;
                if v[i] <= p {
                    ring.push(t[i]);
                }
                if (v[i] <= p) != (v[j] <= p) {
                    let f = f64::from((p - v[i]) / (v[j] - v[i]));
                    let (x, y) = (t[i] as usize, t[j] as usize);
                    let id = out.positions.len() as u32;
                    out.positions.push(n.positions[x] + (n.positions[y] - n.positions[x]) * f);
                    out.normals.push(n.normals[x]);
                    out.values.push(p);
                    ring.push(id);
                }
            }
            for k in 1..ring.len().saturating_sub(1) {
                out.triangles.push([ring[0], ring[k], ring[k + 1]]);
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mold::{mold_material, sheet_material};

    /// A round cup of sheet `t`, opening `r` inside, `h` deep under a flange out to `f`.
    fn cup(r: f64, h: f64, f: f64, t: f64) -> Mesh {
        // The section, outward from the middle along the top skin and back along the underside.
        let ring = [(r, -h), (r, 0.0), (f, 0.0), (f, -t), (r + t, -t), (r + t, -h - t)];
        let n = 72;
        let mut m = Mesh::default();
        let at = |(rho, z): (f64, f64), k: usize| {
            let a = k as f64 / n as f64 * std::f64::consts::TAU;
            Vec3::new(rho * a.cos(), rho * a.sin(), z)
        };
        let mut tri = |p: [Vec3; 3], face: u32| {
            let i = m.positions.len() as u32;
            let nn = (p[1] - p[0]).cross(p[2] - p[0]).normalized().unwrap();
            m.positions.extend(p);
            m.normals.extend([nn; 3]);
            m.triangles.push([i, i + 1, i + 2]);
            m.tri_face.push(face);
        };
        for k in 0..n {
            tri([Vec3::new(0.0, 0.0, -h), at(ring[0], k), at(ring[0], k + 1)], 0);
            tri([Vec3::new(0.0, 0.0, -h - t), at(ring[5], k + 1), at(ring[5], k)], 6);
            for i in 0..5 {
                let (a, b, c, d) = (at(ring[i], k), at(ring[i + 1], k), at(ring[i + 1], k + 1), at(ring[i], k + 1));
                tri([a, b, c], i as u32 + 1);
                tri([a, c, d], i as u32 + 1);
            }
        }
        m
    }

    /// The blank of a cup is the workshop's: D² = d_f² + 4·d·h; flat it is one sheet of its
    /// thickness, half way it is half as deep and its flange wider, at the end it is the part.
    #[test]
    fn a_cup_is_drawn_from_its_flat_blank() {
        let (r, h, f, t) = (30.0, 25.0, 45.0, 1.0);
        let m = cup(r, h, f, t);
        let g = Forming::new(&m, None, sheet_material("spcc").unwrap()).unwrap();
        let d = &g.draw;
        let blank = (4.0 * f * f + 4.0 * 2.0 * r * h).sqrt();
        assert!((d.blank[0] - blank).abs() < blank * 0.02, "{:?} for {blank}", d.blank);
        assert!((d.thickness - t).abs() < 0.08 && (d.depth - h).abs() < 1e-6, "{d:?}");
        let height = |s: &Shown| s.positions.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |a, p| (a.0.min(p.z), a.1.max(p.z)));
        let radius = |s: &Shown| s.positions.iter().map(|p| p.x.hypot(p.y)).fold(0.0, f64::max);
        let flat = g.at(0.0);
        let (lo, hi) = height(&flat);
        assert!((hi - lo - t).abs() < 0.12, "flat it is {} thick", hi - lo);
        assert!((radius(&flat) - blank / 2.0).abs() < blank * 0.02);
        let mid = g.at(0.5);
        assert!((height(&mid).0 + h / 2.0 + t).abs() < 0.2, "{:?}", height(&mid));
        assert!(radius(&mid) < radius(&flat) - 1.0 && radius(&mid) > f + 1.0);
        let end = g.at(1.0);
        assert!((radius(&end) - f).abs() < 1e-6 && (height(&end).0 + h + t).abs() < 1e-6);
        // Thinnest at the punch's nose; the rim is thicker than the sheet.
        assert!(d.thinning > 3.0 && d.thinning < 25.0, "{d:?}");
        assert!(end.values.iter().copied().fold(0.0, f32::max) > 0.02);
        // A blank twice the opening is close to what one draw of this steel takes.
        assert_eq!(d.risk, 1);
        // The floor never thickens on the way.
        for (q, v) in mid.positions.iter().zip(&mid.values).filter(|(q, _)| q.x.hypot(q.y) < r * 0.8) {
            assert!(*v < 0.001 && *v > -0.2, "{q:?} {v}");
        }
        // Nothing jumps between two moments.
        let next = g.at(0.51);
        let most = mid.positions.iter().zip(&next.positions).map(|(a, b)| a.dist(*b)).fold(0.0, f64::max);
        assert!(most < 1.5, "{most}");
    }

    /// The die set made from the part fits it: the punch stands in the cup, the die goes round it,
    /// and cut in half nothing of them is on the side left away.
    #[test]
    fn a_die_set_is_made_from_the_part() {
        let (r, h, f, t) = (30.0, 25.0, 45.0, 1.0);
        let g = Forming::new(&cup(r, h, f, t), Some(-Vec3::Z), sheet_material("spcc").unwrap()).unwrap();
        let tools = g.tools(0.0, 0.0, Some(-Vec3::Y));
        let ends = |s: &Shown| s.positions.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |a, p| (a.0.min(p.z), a.1.max(p.z)));
        assert!((ends(&tools.punch).0 + h).abs() < 0.1, "{:?}", ends(&tools.punch));
        assert!(tools.punch.positions.iter().all(|p| p.x.hypot(p.y) < r + 0.1));
        assert!(ends(&tools.die).0 < -h - t - 5.0 && (ends(&tools.die).1 + t).abs() < 0.1, "{:?}", ends(&tools.die));
        for s in [&tools.punch, &tools.die, &tools.holder] {
            assert!(!s.triangles.is_empty() && s.positions.iter().all(|p| p.is_finite() && p.y > -0.01));
            assert!(s.triangles.iter().flatten().all(|i| (*i as usize) < s.positions.len()));
            // Outsides look outward: the solid they close has its volume the right way round.
            let v: f64 = s.triangles.iter().map(|t| t.map(|i| s.positions[i as usize])).map(|[a, b, c]| a.dot(b.cross(c)) / 6.0).sum();
            assert!(v > 1000.0, "{v}");
        }
        // Up by its way the punch is clear of the flat blank.
        assert!(ends(&g.tools(h + 5.0, 3.0, None).punch).0 > 4.0);
        let (half, line) = g.cut(0.5, -Vec3::Y);
        assert!(line.len() > 100 && line.iter().all(|l| l.0.y.abs() < 0.5));
        assert!(half.triangles.iter().flatten().all(|i| half.positions[*i as usize].y > -0.01));
        assert_eq!(half.positions.len(), half.values.len());
    }

    /// Faces sampled differently along the edge they share still hold together.
    #[test]
    fn a_shared_edge_is_cut_alike_on_both_sides() {
        let v = |x: f64, y: f64| Vec3::new(x, y, 0.0);
        // One long triangle above the X axis, three short ones below it.
        let t = [[v(0.0, 0.0), v(9.0, 0.0), v(4.0, 5.0)], [v(0.0, 0.0), v(4.0, -5.0), v(2.0, 0.0)], [v(2.0, 0.0), v(4.0, -5.0), v(7.0, 0.0)], [v(7.0, 0.0), v(4.0, -5.0), v(9.0, 0.0)]];
        let s = stitched(&t);
        assert_eq!(s.len(), 6);
        let area: f64 = s.iter().map(|(t, _)| (t[1] - t[0]).cross(t[2] - t[0]).z / 2.0).filter(|a| *a > 0.0).sum();
        assert!((area - 45.0).abs() < 1e-9, "{area}");
    }

    /// Twice as deep the same cup is past one draw, and says so; a plain box is no sheet.
    #[test]
    fn a_deep_cup_is_flagged_and_a_block_refused() {
        let g = Forming::new(&cup(20.0, 60.0, 30.0, 1.0), Some(-Vec3::Z), sheet_material("al5052").unwrap()).unwrap();
        assert_eq!(g.draw.risk, 2, "{:?}", g.draw);
        let easy = Forming::new(&cup(40.0, 12.0, 55.0, 1.0), Some(-Vec3::Z), sheet_material("spcc").unwrap()).unwrap();
        assert!(easy.draw.thinning < g.draw.thinning && easy.draw.force > 1.0);
        assert!(Forming::new(&cup(20.0, 1.0, 21.0, 19.0), None, sheet_material("spcc").unwrap()).is_err());
        assert!(Forming::new(&Mesh::default(), None, sheet_material("spcc").unwrap()).is_err());
        assert!(Forming::new(&cup(30.0, 20.0, 45.0, 1.0), Some(Vec3::new(f64::NAN, 0.0, 0.0)), sheet_material("spcc").unwrap()).is_err());
    }

    /// The melt starts at the gate and covers more and more until the part is whole.
    #[test]
    fn a_mold_fills_from_its_gate() {
        let m = cup(30.0, 40.0, 33.0, 2.0);
        let g = Filling::new(&m, Some(Vec3::new(0.0, 0.0, -42.0)), mold_material("pp").unwrap()).unwrap();
        let area = |s: &Shown| s.triangles.iter().map(|t| {
            let [a, b, c] = t.map(|i| s.positions[i as usize]);
            (b - a).cross(c - a).len() / 2.0
        }).sum::<f64>();
        let steps: Vec<f64> = [0.1, 0.4, 0.7, 1.0].iter().map(|p| area(&g.at(*p))).collect();
        assert!(steps.windows(2).all(|w| w[0] < w[1]), "{steps:?}");
        let first = g.at(0.05);
        assert!(!first.triangles.is_empty());
        let far = first.triangles.iter().flatten().map(|i| first.positions[*i as usize]).map(|p| p.z).fold(f64::NEG_INFINITY, f64::max);
        assert!(far < -30.0, "only the bottom at the start: {far}");
        assert!(g.numbers.fill_time > 0.0 && g.numbers.last[2] > -10.0, "{:?}", g.numbers);
    }
}
