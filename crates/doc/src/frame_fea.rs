//! A frame of beams worked out (owner: "a frame like this: the tubes coloured by their stress,
//! bent as they bend, held at the feet, loaded on top"): each member a straight 3D beam
//! (stretching, bending both ways, twisting), joined rigidly at shared points, held at supports,
//! loaded by forces at points, loads spread along members and its own weight. The stiffness
//! method (Euler-Bernoulli beams, small deflections, linear elastic), as beam studies do.
//!
//! Results along each member: the stress (axial plus bending, at the outermost fibre: the upper
//! bound a beam study reports), how far it moves, the support reactions.

use serde::Serialize;

use crate::mech_calc::{G, Metal, Section};

pub type P3 = [f64; 3];

fn sub(a: P3, b: P3) -> P3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn add(a: P3, b: P3) -> P3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
fn scale(a: P3, k: f64) -> P3 {
    [a[0] * k, a[1] * k, a[2] * k]
}
fn dot(a: P3, b: P3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn cross(a: P3, b: P3) -> P3 {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}
fn len(a: P3) -> f64 {
    dot(a, a).sqrt()
}
fn unit(a: P3) -> Option<P3> {
    let l = len(a);
    (l > 1e-12 && l.is_finite()).then(|| scale(a, 1.0 / l))
}

/// A section's properties for a 3D beam: area, second moments about the local y (the section's
/// height along z) and z axes, the torsion constant, the outermost fibres along z and y (mm).
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct Props {
    pub area: f64,
    pub iy: f64,
    pub iz: f64,
    pub j: f64,
    pub cz: f64,
    pub cy: f64,
}

pub fn props(s: Section) -> Result<Props, String> {
    let (_, _, area) = s.props()?;
    let pi = std::f64::consts::PI;
    Ok(match s {
        Section::Rect { b, h } => {
            let (a, c) = (b.max(h), b.min(h));
            let j = a * c.powi(3) * (1.0 / 3.0 - 0.21 * c / a * (1.0 - c.powi(4) / (12.0 * a.powi(4))));
            Props { area, iy: b * h.powi(3) / 12.0, iz: h * b.powi(3) / 12.0, j, cz: h / 2.0, cy: b / 2.0 }
        }
        Section::Round { d } => {
            let i = pi * d.powi(4) / 64.0;
            Props { area, iy: i, iz: i, j: 2.0 * i, cz: d / 2.0, cy: d / 2.0 }
        }
        Section::Tube { d, t } => {
            let di = d - 2.0 * t;
            let i = pi * (d.powi(4) - di.powi(4)) / 64.0;
            Props { area, iy: i, iz: i, j: 2.0 * i, cz: d / 2.0, cy: d / 2.0 }
        }
        Section::Box { b, h, t } => {
            let (bi, hi) = (b - 2.0 * t, h - 2.0 * t);
            let (bm, hm) = (b - t, h - t);
            Props {
                area,
                iy: (b * h.powi(3) - bi * hi.powi(3)) / 12.0,
                iz: (h * b.powi(3) - hi * bi.powi(3)) / 12.0,
                j: 2.0 * t * bm * bm * hm * hm / (bm + hm),
                cz: h / 2.0,
                cy: b / 2.0,
            }
        }
        Section::I { h, b, tw, tf } => {
            let hw = h - 2.0 * tf;
            Props {
                area,
                iy: (b * h.powi(3) - (b - tw) * hw.powi(3)) / 12.0,
                iz: (2.0 * tf * b.powi(3) + hw * tw.powi(3)) / 12.0,
                j: (2.0 * b * tf.powi(3) + hw * tw.powi(3)) / 3.0,
                cz: h / 2.0,
                cy: b / 2.0,
            }
        }
    })
}

/// How a support holds its point.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Hold {
    /// Fixed: no moving, no turning (a foot welded or bolted down).
    Fixed,
    /// Pinned: no moving, free to turn.
    Pinned,
}

/// A frame: its points, its members (two points each), supports and loads.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Frame {
    pub points: Vec<P3>,
    pub members: Vec<[usize; 2]>,
    pub supports: Vec<(usize, Hold)>,
    /// Forces at points (N).
    pub forces: Vec<(usize, P3)>,
    /// Loads spread along members (N/mm, the world's directions).
    pub spread: Vec<(usize, P3)>,
}

/// The most members and points a frame may have.
pub const MAX_MEMBERS: usize = 4000;

impl Frame {
    /// A point, merged with one already within `tol`.
    pub fn point(&mut self, p: P3, tol: f64) -> usize {
        if let Some(i) = self.points.iter().position(|q| len(sub(*q, p)) <= tol) {
            return i;
        }
        self.points.push(p);
        self.points.len() - 1
    }

    /// A member from `a` to `b` cut at the points already on it (so members crossing at a joint
    /// meet there), in `parts` equal pieces at least.
    pub fn member(&mut self, a: P3, b: P3, parts: usize, tol: f64) {
        let d = sub(b, a);
        let l = len(d);
        if !(l > tol) || self.members.len() >= MAX_MEMBERS {
            return;
        }
        let n = parts.clamp(1, 64);
        let mut cuts: Vec<f64> = (0..=n).map(|k| k as f64 / n as f64).collect();
        for q in &self.points {
            let t = dot(sub(*q, a), d) / (l * l);
            if t > 1e-6 && t < 1.0 - 1e-6 && len(sub(add(a, scale(d, t)), *q)) <= tol {
                cuts.push(t);
            }
        }
        cuts.sort_by(f64::total_cmp);
        cuts.dedup_by(|x, y| (*x - *y).abs() * l < tol);
        let ids: Vec<usize> = cuts.iter().map(|t| self.point(add(a, scale(d, *t)), tol)).collect();
        for w in ids.windows(2) {
            if w[0] != w[1] && self.members.len() < MAX_MEMBERS {
                self.members.push([w[0], w[1]]);
            }
        }
    }

    /// Members already there cut where a point lies on them (after adding members whose ends
    /// land in the middle of others).
    pub fn split_at_points(&mut self, tol: f64) {
        let mut k = 0;
        while k < self.members.len() && k < MAX_MEMBERS * 4 {
            let [i, j] = self.members[k];
            let (a, b) = (self.points[i], self.points[j]);
            let d = sub(b, a);
            let l2 = dot(d, d);
            let hit = (0..self.points.len()).find(|q| {
                if *q == i || *q == j {
                    return false;
                }
                let p = self.points[*q];
                let t = dot(sub(p, a), d) / l2;
                t > 1e-6 && t < 1.0 - 1e-6 && len(sub(add(a, scale(d, t)), p)) <= tol
            });
            match hit {
                Some(q) if self.members.len() < MAX_MEMBERS => {
                    self.members[k] = [i, q];
                    self.members.push([q, j]);
                }
                _ => k += 1,
            }
        }
    }
}

/// The frames to start from.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Template {
    /// A table: `length` (X) × `width` (Y), `height`, four legs, a top frame and, `rail` > 0,
    /// rails round the legs that high.
    Table { length: f64, width: f64, height: f64, rail: f64 },
    /// A rack: a table with `shelves` levels evenly up its height.
    Rack { length: f64, width: f64, height: f64, shelves: u32 },
    /// A portal: two legs `height` high, a beam `span` across.
    Portal { span: f64, height: f64 },
    /// A bracket: a post `height` high, an arm `length` out from its top.
    Bracket { length: f64, height: f64 },
}

/// A frame from a template: the feet held as `hold`, its top members (the ones loads go on).
pub fn template(t: Template, hold: Hold) -> Result<(Frame, Vec<usize>), String> {
    let ok = |v: f64| v.is_finite() && v > 0.0 && v <= 100_000.0;
    let mut f = Frame::default();
    let tol = 1e-6;
    let parts = 4;
    let mut feet = Vec::new();
    #[allow(clippy::needless_late_init)]
    let top_z;
    match t {
        Template::Table { length: l, width: w, height: h, rail } => {
            if !(ok(l) && ok(w) && ok(h)) || !(rail.is_finite() && rail >= 0.0 && rail < h) {
                return Err("the table's length, width and height must be over 0 (the rails below the top)".into());
            }
            let c = [[0.0, 0.0], [l, 0.0], [l, w], [0.0, w]];
            for p in c {
                feet.push(f.point([p[0], p[1], 0.0], tol));
            }
            for p in c {
                f.member([p[0], p[1], 0.0], [p[0], p[1], h], parts, tol);
            }
            for k in 0..4 {
                let (a, b) = (c[k], c[(k + 1) % 4]);
                f.member([a[0], a[1], h], [b[0], b[1], h], parts, tol);
                if rail > 0.0 {
                    f.member([a[0], a[1], rail], [b[0], b[1], rail], parts, tol);
                }
            }
            top_z = h;
        }
        Template::Rack { length: l, width: w, height: h, shelves } => {
            if !(ok(l) && ok(w) && ok(h)) || !(1..=20).contains(&shelves) {
                return Err("the rack's sizes must be over 0, 1 to 20 shelves".into());
            }
            let c = [[0.0, 0.0], [l, 0.0], [l, w], [0.0, w]];
            for p in c {
                feet.push(f.point([p[0], p[1], 0.0], tol));
            }
            for s in 1..=shelves {
                let z = h * f64::from(s) / f64::from(shelves);
                for k in 0..4 {
                    let (a, b) = (c[k], c[(k + 1) % 4]);
                    f.member([a[0], a[1], z], [b[0], b[1], z], parts, tol);
                }
            }
            for p in c {
                f.member([p[0], p[1], 0.0], [p[0], p[1], h], parts, tol);
            }
            f.split_at_points(tol);
            top_z = h;
        }
        Template::Portal { span, height } => {
            if !(ok(span) && ok(height)) {
                return Err("the portal's span and height must be over 0".into());
            }
            feet.push(f.point([0.0, 0.0, 0.0], tol));
            feet.push(f.point([span, 0.0, 0.0], tol));
            f.member([0.0, 0.0, 0.0], [0.0, 0.0, height], parts, tol);
            f.member([span, 0.0, 0.0], [span, 0.0, height], parts, tol);
            f.member([0.0, 0.0, height], [span, 0.0, height], parts * 2, tol);
            top_z = height;
        }
        Template::Bracket { length, height } => {
            if !(ok(length) && ok(height)) {
                return Err("the bracket's arm and post must be over 0".into());
            }
            feet.push(f.point([0.0, 0.0, 0.0], tol));
            f.member([0.0, 0.0, 0.0], [0.0, 0.0, height], parts, tol);
            f.member([0.0, 0.0, height], [length, 0.0, height], parts, tol);
            top_z = height;
        }
    }
    f.supports = feet.into_iter().map(|p| (p, hold)).collect();
    let top = top_members(&f, top_z);
    Ok((f, top))
}

/// The level members at height `z`.
pub fn top_members(f: &Frame, z: f64) -> Vec<usize> {
    f.members
        .iter()
        .enumerate()
        .filter(|(_, m)| m.iter().all(|i| f.points.get(*i).is_some_and(|p| (p[2] - z).abs() < 1e-3)))
        .map(|(k, _)| k)
        .collect()
}

/// A member's local axes: x along it, z "up" (the world's Z, or X for an upright member), y across.
fn axes(a: P3, b: P3) -> Option<[P3; 3]> {
    let x = unit(sub(b, a))?;
    let up = if x[2].abs() > 0.995 { [1.0, 0.0, 0.0] } else { [0.0, 0.0, 1.0] };
    let y = unit(cross(up, x))?;
    let z = cross(x, y);
    Some([x, y, z])
}

/// A member's 12×12 stiffness in its own axes (u, v, w, θx, θy, θz at each end).
fn local_k(e: f64, g: f64, p: &Props, l: f64) -> [[f64; 12]; 12] {
    let mut k = [[0.0; 12]; 12];
    let mut set = |i: usize, j: usize, v: f64| {
        k[i][j] += v;
        if i != j {
            k[j][i] += v;
        }
    };
    let ea = e * p.area / l;
    set(0, 0, ea);
    set(6, 6, ea);
    set(0, 6, -ea);
    let gj = g * p.j / l;
    set(3, 3, gj);
    set(9, 9, gj);
    set(3, 9, -gj);
    // Bending in the x-y plane (about z): v and θz.
    let (a, b, c, d) = (12.0 * e * p.iz / l.powi(3), 6.0 * e * p.iz / l.powi(2), 4.0 * e * p.iz / l, 2.0 * e * p.iz / l);
    set(1, 1, a);
    set(7, 7, a);
    set(1, 7, -a);
    set(1, 5, b);
    set(1, 11, b);
    set(7, 5, -b);
    set(7, 11, -b);
    set(5, 5, c);
    set(11, 11, c);
    set(5, 11, d);
    // Bending in the x-z plane (about y): w and θy (signs flipped: θy = −dw/dx).
    let (a, b, c, d) = (12.0 * e * p.iy / l.powi(3), 6.0 * e * p.iy / l.powi(2), 4.0 * e * p.iy / l, 2.0 * e * p.iy / l);
    set(2, 2, a);
    set(8, 8, a);
    set(2, 8, -a);
    set(2, 4, -b);
    set(2, 10, -b);
    set(8, 4, b);
    set(8, 10, b);
    set(4, 4, c);
    set(10, 10, c);
    set(4, 10, d);
    k
}

/// The loads at a member's ends equal to `w` (N/mm, local axes) spread along it.
fn spread_ends(w: P3, l: f64) -> [f64; 12] {
    let mut f = [0.0; 12];
    f[0] = w[0] * l / 2.0;
    f[6] = w[0] * l / 2.0;
    f[1] = w[1] * l / 2.0;
    f[7] = w[1] * l / 2.0;
    f[5] = w[1] * l * l / 12.0;
    f[11] = -w[1] * l * l / 12.0;
    f[2] = w[2] * l / 2.0;
    f[8] = w[2] * l / 2.0;
    f[4] = -w[2] * l * l / 12.0;
    f[10] = w[2] * l * l / 12.0;
    f
}

/// One member's results: at each station along it, where it is, how far it moved, the stress.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct MemberResult {
    pub points: Vec<P3>,
    pub moved: Vec<P3>,
    pub stress: Vec<f64>,
    /// The largest axial force (N, + pulling), bending moment (N·mm), shear (N), torque (N·mm).
    pub axial: f64,
    pub moment: f64,
    pub shear: f64,
    pub torque: f64,
}

/// The frame worked out.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct FrameResult {
    pub members: Vec<MemberResult>,
    /// Each support's reaction: point, force (N), moment (N·mm).
    pub reactions: Vec<(P3, P3, P3)>,
    pub max_stress: f64,
    pub max_moved: f64,
    pub yield_mpa: f64,
    pub safety: f64,
    pub weight_kg: f64,
    /// Where the most stress and the most movement are.
    pub at_max_stress: P3,
    pub at_max_moved: P3,
}

/// Stations a member is drawn and checked at.
const STATIONS: usize = 9;

/// The frame `f` of members of section `s` and material `m` worked out (with its own weight when
/// `own_weight`, pulling along −Z).
pub fn solve(f: &Frame, s: Section, m: &Metal, own_weight: bool) -> Result<FrameResult, String> {
    let p = props(s)?;
    if f.members.is_empty() {
        return Err("the frame has no members".into());
    }
    if f.members.len() > MAX_MEMBERS || f.points.len() > MAX_MEMBERS * 2 {
        return Err(format!("the frame has more than {MAX_MEMBERS} members"));
    }
    if f.supports.is_empty() {
        return Err("the frame is not held: add a support".into());
    }
    if !f.points.iter().all(|q| q.iter().all(|v| v.is_finite())) {
        return Err("the frame's points must be numbers".into());
    }
    let (e, g) = (m.e, m.e / 2.6);
    let n = f.points.len() * 6;
    // Each member: its axes, length, stiffness in the world.
    struct El {
        i: usize,
        j: usize,
        l: f64,
        ax: [P3; 3],
        k: [[f64; 12]; 12],
        w: P3,
    }
    let mut els = Vec::with_capacity(f.members.len());
    let gravity = p.area * m.density * 1e-6 * G; // N/mm
    let mut weight = 0.0;
    for (k, [i, j]) in f.members.iter().enumerate() {
        let (a, b) = (*f.points.get(*i).ok_or("a member's point is missing")?, *f.points.get(*j).ok_or("a member's point is missing")?);
        let l = len(sub(b, a));
        let ax = axes(a, b).ok_or("a member has no length")?;
        weight += p.area * l * m.density * 1e-6;
        let mut w = if own_weight { [0.0, 0.0, -gravity] } else { [0.0; 3] };
        for (mk, q) in &f.spread {
            if *mk == k {
                w = add(w, *q);
            }
        }
        els.push(El { i: *i, j: *j, l, ax, k: local_k(e, g, &p, l), w });
    }
    // Rotate a 12-vector between local and world.
    let to_local = |ax: &[P3; 3], v: &[f64; 12]| {
        let mut o = [0.0; 12];
        for blk in 0..4 {
            for r in 0..3 {
                o[blk * 3 + r] = (0..3).map(|c| ax[r][c] * v[blk * 3 + c]).sum();
            }
        }
        o
    };
    let to_world = |ax: &[P3; 3], v: &[f64; 12]| {
        let mut o = [0.0; 12];
        for blk in 0..4 {
            for c in 0..3 {
                o[blk * 3 + c] = (0..3).map(|r| ax[r][c] * v[blk * 3 + r]).sum();
            }
        }
        o
    };
    // The world stiffness of each member: Tᵀ k T, as sparse rows.
    let mut rows: Vec<std::collections::BTreeMap<usize, f64>> = vec![std::collections::BTreeMap::new(); n];
    let mut load = vec![0.0; n];
    for el in &els {
        let dofs: Vec<usize> = (0..6).map(|d| el.i * 6 + d).chain((0..6).map(|d| el.j * 6 + d)).collect();
        // Columns: K_world = Tᵀ k T, built a column at a time from unit vectors.
        for c in 0..12 {
            let mut unit_c = [0.0; 12];
            unit_c[c] = 1.0;
            let lc = to_local(&el.ax, &unit_c);
            let mut kl = [0.0; 12];
            for (v, row) in kl.iter_mut().zip(el.k.iter()) {
                *v = row.iter().zip(lc.iter()).map(|(a, b)| a * b).sum();
            }
            let kw = to_world(&el.ax, &kl);
            for r in 0..12 {
                if kw[r] != 0.0 {
                    *rows[dofs[r]].entry(dofs[c]).or_insert(0.0) += kw[r];
                }
            }
        }
        let wl = [dot(el.ax[0], el.w), dot(el.ax[1], el.w), dot(el.ax[2], el.w)];
        let fe = to_world(&el.ax, &spread_ends(wl, el.l));
        for r in 0..12 {
            load[dofs[r]] += fe[r];
        }
    }
    for (pt, force) in &f.forces {
        if *pt >= f.points.len() || !force.iter().all(|v| v.is_finite()) {
            return Err("a force is not at a point of the frame".into());
        }
        for d in 0..3 {
            load[pt * 6 + d] += force[d];
        }
    }
    // Held degrees of freedom.
    let mut held = vec![false; n];
    for (pt, h) in &f.supports {
        if *pt >= f.points.len() {
            return Err("a support is not at a point of the frame".into());
        }
        let k = if *h == Hold::Fixed { 6 } else { 3 };
        for d in 0..k {
            held[pt * 6 + d] = true;
        }
    }
    // A point only members' ends meet with no turning stiffness of its own stays put in
    // rotation where nothing turns it (none here: members are joined rigidly).
    let free: Vec<usize> = (0..n).filter(|d| !held[*d]).collect();
    let mut index = vec![usize::MAX; n];
    for (k, d) in free.iter().enumerate() {
        index[*d] = k;
    }
    let nf = free.len();
    let csr: Vec<Vec<(usize, f64)>> =
        free.iter().map(|d| rows[*d].iter().filter(|(c, _)| index[**c] != usize::MAX).map(|(c, v)| (index[*c], *v)).collect()).collect();
    let b: Vec<f64> = free.iter().map(|d| load[*d]).collect();
    let diag: Vec<f64> = csr.iter().enumerate().map(|(r, row)| row.iter().find(|(c, _)| *c == r).map_or(0.0, |x| x.1)).collect();
    if diag.iter().any(|d| !(*d > 0.0)) {
        return Err("part of the frame is not held: it moves freely (add a support or join it)".into());
    }
    let mul = |x: &[f64], out: &mut [f64]| {
        for (r, row) in csr.iter().enumerate() {
            out[r] = row.iter().map(|(c, v)| v * x[*c]).sum();
        }
    };
    // Conjugate gradients, scaled by the diagonal.
    let mut x = vec![0.0; nf];
    let mut r = b.clone();
    let mut z: Vec<f64> = r.iter().zip(&diag).map(|(a, d)| a / d).collect();
    let mut pv = z.clone();
    let mut rz: f64 = r.iter().zip(&z).map(|(a, b)| a * b).sum();
    let bnorm = b.iter().map(|v| v * v).sum::<f64>().sqrt().max(1e-30);
    let mut ap = vec![0.0; nf];
    let mut converged = bnorm <= 1e-30;
    for _ in 0..(20 * nf + 200).min(400_000) {
        mul(&pv, &mut ap);
        let pap: f64 = pv.iter().zip(&ap).map(|(a, b)| a * b).sum();
        if !(pap > 0.0) {
            break;
        }
        let alpha = rz / pap;
        for k in 0..nf {
            x[k] += alpha * pv[k];
            r[k] -= alpha * ap[k];
        }
        if r.iter().map(|v| v * v).sum::<f64>().sqrt() <= 1e-10 * bnorm {
            converged = true;
            break;
        }
        for k in 0..nf {
            z[k] = r[k] / diag[k];
        }
        let rz2: f64 = r.iter().zip(&z).map(|(a, b)| a * b).sum();
        let beta = rz2 / rz;
        rz = rz2;
        for k in 0..nf {
            pv[k] = z[k] + beta * pv[k];
        }
    }
    if !converged || !x.iter().all(|v| v.is_finite()) {
        return Err("the frame is not held firmly: it would move (fix the feet or add a support)".into());
    }
    let mut u = vec![0.0; n];
    for (k, d) in free.iter().enumerate() {
        u[*d] = x[k];
    }
    // Reactions: K u − load at the held points.
    let mut reactions = Vec::new();
    for (pt, _) in &f.supports {
        let mut rf = [0.0; 6];
        for (d, slot) in rf.iter_mut().enumerate() {
            let dof = pt * 6 + d;
            *slot = rows[dof].iter().map(|(c, v)| v * u[*c]).sum::<f64>() - load[dof];
        }
        reactions.push((f.points[*pt], [rf[0], rf[1], rf[2]], [rf[3], rf[4], rf[5]]));
    }
    // Along each member.
    let mut members = Vec::with_capacity(els.len());
    let (mut max_stress, mut max_moved) = (0.0f64, 0.0f64);
    let (mut at_s, mut at_m) = ([0.0; 3], [0.0; 3]);
    for el in &els {
        let dw: Vec<f64> = (0..6).map(|d| u[el.i * 6 + d]).chain((0..6).map(|d| u[el.j * 6 + d])).collect();
        let mut dw12 = [0.0; 12];
        dw12.copy_from_slice(&dw);
        let dl = to_local(&el.ax, &dw12);
        let wl = [dot(el.ax[0], el.w), dot(el.ax[1], el.w), dot(el.ax[2], el.w)];
        let fe = spread_ends(wl, el.l);
        // The forces at the ends on the member: k d − the spread load's share.
        let mut fl = [0.0; 12];
        for r in 0..12 {
            fl[r] = (0..12).map(|q| el.k[r][q] * dl[q]).sum::<f64>() - fe[r];
        }
        let (a, b) = (f.points[el.i], f.points[el.j]);
        let mut res =
            MemberResult { points: Vec::new(), moved: Vec::new(), stress: Vec::new(), axial: 0.0, moment: 0.0, shear: 0.0, torque: fl[3].abs() };
        for st in 0..STATIONS {
            let t = st as f64 / (STATIONS - 1) as f64;
            let xx = t * el.l;
            let nx = fl[0] + wl[0] * xx;
            let mz = fl[5] - fl[1] * xx - wl[1] * xx * xx / 2.0;
            let my = fl[4] + fl[2] * xx + wl[2] * xx * xx / 2.0;
            let vy = fl[1] + wl[1] * xx;
            let vz = fl[2] + wl[2] * xx;
            let sigma = nx.abs() / p.area + my.abs() * p.cz / p.iy + mz.abs() * p.cy / p.iz;
            if nx.abs() > res.axial.abs() {
                res.axial = -nx;
            }
            res.moment = res.moment.max((my * my + mz * mz).sqrt());
            res.shear = res.shear.max((vy * vy + vz * vz).sqrt());
            // Where it moved: the ends' movement and turning (cubic) plus the sag of a spread
            // load between held ends.
            let (n1, n2, n3, n4) = (
                1.0 - 3.0 * t * t + 2.0 * t.powi(3),
                el.l * (t - 2.0 * t * t + t.powi(3)),
                3.0 * t * t - 2.0 * t.powi(3),
                el.l * (-t * t + t.powi(3)),
            );
            let ux = dl[0] * (1.0 - t) + dl[6] * t;
            let sag = |w: f64, i: f64| w * xx * xx * (el.l - xx).powi(2) / (24.0 * e * i);
            let vy_ = n1 * dl[1] + n2 * dl[5] + n3 * dl[7] + n4 * dl[11] + sag(wl[1], p.iz);
            let wz_ = n1 * dl[2] - n2 * dl[4] + n3 * dl[8] - n4 * dl[10] + sag(wl[2], p.iy);
            let moved = add(add(scale(el.ax[0], ux), scale(el.ax[1], vy_)), scale(el.ax[2], wz_));
            let at = add(a, scale(sub(b, a), t));
            if sigma > max_stress {
                max_stress = sigma;
                at_s = at;
            }
            if len(moved) > max_moved {
                max_moved = len(moved);
                at_m = at;
            }
            res.points.push(at);
            res.moved.push(moved);
            res.stress.push(sigma);
        }
        members.push(res);
    }
    Ok(FrameResult {
        members,
        reactions,
        max_stress,
        max_moved,
        yield_mpa: m.yield_mpa,
        safety: if max_stress > 0.0 { m.yield_mpa / max_stress } else { f64::INFINITY },
        weight_kg: weight,
        at_max_stress: at_s,
        at_max_moved: at_m,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mech_calc::metal;

    fn ss400() -> &'static Metal {
        metal("ss400").unwrap()
    }

    #[test]
    fn a_cantilever_matches_the_beam_table() {
        // 1 m arm, 50 × 100 flat bar (h up), 1000 N down at the end: δ = P L³ / 3 E I, σ = P L / Z.
        let mut f = Frame::default();
        f.member([0.0, 0.0, 0.0], [1000.0, 0.0, 0.0], 4, 1e-6);
        f.supports.push((0, Hold::Fixed));
        let end = f.points.iter().position(|q| q[0] == 1000.0).unwrap();
        f.forces.push((end, [0.0, 0.0, -1000.0]));
        let r = solve(&f, Section::Rect { b: 50.0, h: 100.0 }, ss400(), false).unwrap();
        let i = 50.0 * 100f64.powi(3) / 12.0;
        let want = 1000.0 * 1000f64.powi(3) / (3.0 * 205_000.0 * i);
        assert!((r.max_moved - want).abs() / want < 1e-6, "{} vs {want}", r.max_moved);
        let sigma = 1000.0 * 1000.0 / (i / 50.0);
        assert!((r.max_stress - sigma).abs() / sigma < 1e-6, "{}", r.max_stress);
        // The support holds the load: 1000 N up and the moment.
        assert!((r.reactions[0].1[2] - 1000.0).abs() < 1e-6, "{:?}", r.reactions);
    }

    #[test]
    fn a_spread_load_on_a_beam_on_two_pins_sags_5wl4_over_384ei() {
        let mut f = Frame::default();
        f.member([0.0, 0.0, 0.0], [2000.0, 0.0, 0.0], 2, 1e-6);
        let last = f.points.iter().position(|q| q[0] == 2000.0).unwrap();
        // Pins, and one held against twisting and sliding so it does not spin about its axis.
        f.supports.push((0, Hold::Fixed));
        f.supports.push((last, Hold::Pinned));
        // A fixed and a pinned end: δmax = w L⁴ / 185 E I (about); spread 1 N/mm.
        for k in 0..f.members.len() {
            f.spread.push((k, [0.0, 0.0, -1.0]));
        }
        let s = Section::Box { b: 50.0, h: 50.0, t: 3.2 };
        let r = solve(&f, s, ss400(), false).unwrap();
        let i = props(s).unwrap().iy;
        let want = 1.0 * 2000f64.powi(4) / (185.0 * 205_000.0 * i);
        assert!((r.max_moved - want).abs() / want < 0.03, "{} vs {want}", r.max_moved);
        // The reactions add up to the load.
        let up: f64 = r.reactions.iter().map(|x| x.1[2]).sum();
        assert!((up - 2000.0).abs() < 1e-6, "{up}");
    }

    #[test]
    fn a_table_carries_its_load_down_its_legs() {
        let (mut f, top) = template(Template::Table { length: 1200.0, width: 600.0, height: 800.0, rail: 0.0 }, Hold::Fixed).unwrap();
        // 100 kg spread on the top frame.
        let total: f64 = top
            .iter()
            .map(|k| {
                let [i, j] = f.members[*k];
                len(sub(f.points[j], f.points[i]))
            })
            .sum();
        for k in &top {
            f.spread.push((*k, [0.0, 0.0, -100.0 * G / total]));
        }
        let r = solve(&f, Section::Box { b: 50.0, h: 50.0, t: 3.2 }, ss400(), true).unwrap();
        let up: f64 = r.reactions.iter().map(|x| x.1[2]).sum();
        assert!((up - (100.0 + r.weight_kg) * G).abs() < 1e-3, "{up}");
        assert_eq!(r.reactions.len(), 4);
        // Each leg takes a quarter (symmetric).
        assert!(r.reactions.iter().all(|x| (x.1[2] - up / 4.0).abs() < 1e-6));
        assert!(r.max_stress > 1.0 && r.max_stress < 245.0 && r.max_moved > 0.0, "{} {}", r.max_stress, r.max_moved);
        // A pinned table without rails is a mechanism side to side but holds the vertical load:
        // its sway is not loaded, so it solves; a frame with no supports does not.
        f.supports.clear();
        assert!(solve(&f, Section::Box { b: 50.0, h: 50.0, t: 3.2 }, ss400(), true).is_err());
    }

    #[test]
    fn hostile_frames_are_refused() {
        assert!(template(Template::Table { length: -1.0, width: 1.0, height: 1.0, rail: 0.0 }, Hold::Fixed).is_err());
        assert!(template(Template::Rack { length: 1.0, width: 1.0, height: 1.0, shelves: 0 }, Hold::Fixed).is_err());
        let f = Frame { points: vec![[f64::NAN; 3], [1.0, 0.0, 0.0]], members: vec![[0, 1]], supports: vec![(0, Hold::Fixed)], ..Default::default() };
        assert!(solve(&f, Section::Round { d: 10.0 }, metal("ss400").unwrap(), true).is_err());
        let g = Frame { points: vec![[0.0; 3], [1.0, 0.0, 0.0]], members: vec![[0, 5]], supports: vec![(0, Hold::Fixed)], ..Default::default() };
        assert!(solve(&g, Section::Round { d: 10.0 }, metal("ss400").unwrap(), true).is_err());
    }
}
