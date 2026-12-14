//! A part checked for a mold and the fill of its mold, from its triangles.
//!
//! The part is turned so the mold opens along +Z (`pull`), cut into small cubes (voxels) inside
//! it, and from those:
//! - **check**: the area it shows to the mold opening (projected area, what the clamp holds), its
//!   volume, each face's side (the cavity's, coming away up; the core's, down; an undercut that
//!   neither releases, needing a slide or a lifter; or walls with too little draft), its wall
//!   thickness, and where to part it;
//! - **fill**: the melt flowing from the gate through the walls, slower where they are thin
//!   (Hele-Shaw: the flow's resistance goes as 1/h², so a thin wall fills late), the order it
//!   fills in, the pressure it takes, where flow fronts meet (weld lines), where air is caught
//!   (vents and overflows), and where a thin wall freezes before the melt arrives.
//!
//! An estimate for the shape of the fill and its trouble spots, not a full mold-filling
//! simulation (no packing, warping or temperature field).

use std::cmp::Ordering;
use std::collections::{BinaryHeap, HashSet};

use serde::Serialize;

use crate::mold::{MoldMaterial, Process, injection_fill_time};

pub type P3 = [f64; 3];

fn sub(a: P3, b: P3) -> P3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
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
    (l > 1e-12 && l.is_finite()).then(|| [a[0] / l, a[1] / l, a[2] / l])
}

/// The mold's frame: `w` the way it opens (pull), `u` and `v` across it.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct Frame {
    pub u: P3,
    pub v: P3,
    pub w: P3,
}

impl Frame {
    pub fn new(pull: P3) -> Option<Frame> {
        let w = unit(pull)?;
        let helper = if w[2].abs() < 0.9 { [0.0, 0.0, 1.0] } else { [1.0, 0.0, 0.0] };
        let u = unit(cross(helper, w))?;
        let v = cross(w, u);
        Some(Frame { u, v, w })
    }
    pub fn to(&self, p: P3) -> P3 {
        [dot(p, self.u), dot(p, self.v), dot(p, self.w)]
    }
    pub fn from(&self, q: P3) -> P3 {
        let (u, v, w) = (self.u, self.v, self.w);
        [u[0] * q[0] + v[0] * q[1] + w[0] * q[2], u[1] * q[0] + v[1] * q[1] + w[1] * q[2], u[2] * q[0] + v[2] * q[1] + w[2] * q[2]]
    }
}

/// The triangles bucketed by where they lie seen along the pull, for rays along it.
struct Buckets {
    lo: [f64; 2],
    cell: f64,
    nx: usize,
    ny: usize,
    lists: Vec<Vec<u32>>,
}

/// The most triangles a part may have to be checked.
pub const MAX_TRIANGLES: usize = 2_000_000;

impl Buckets {
    fn new(tris: &[[P3; 3]], lo: [f64; 2], hi: [f64; 2]) -> Buckets {
        let (w, h) = ((hi[0] - lo[0]).max(1e-6), (hi[1] - lo[1]).max(1e-6));
        let target = (tris.len() as f64 / 2.0).clamp(1.0, 250_000.0);
        let cell = ((w * h) / target).sqrt().max(w.max(h) / 500.0).max(1e-4);
        let nx = ((w / cell).ceil() as usize).clamp(1, 500);
        let ny = ((h / cell).ceil() as usize).clamp(1, 500);
        let mut lists = vec![Vec::new(); nx * ny];
        let mut total = 0usize;
        for (k, t) in tris.iter().enumerate() {
            let (mut x0, mut x1, mut y0, mut y1) = (f64::INFINITY, f64::NEG_INFINITY, f64::INFINITY, f64::NEG_INFINITY);
            for p in t {
                x0 = x0.min(p[0]);
                x1 = x1.max(p[0]);
                y0 = y0.min(p[1]);
                y1 = y1.max(p[1]);
            }
            let i0 = (((x0 - lo[0]) / cell).floor().max(0.0) as usize).min(nx - 1);
            let i1 = (((x1 - lo[0]) / cell).floor().max(0.0) as usize).min(nx - 1);
            let j0 = (((y0 - lo[1]) / cell).floor().max(0.0) as usize).min(ny - 1);
            let j1 = (((y1 - lo[1]) / cell).floor().max(0.0) as usize).min(ny - 1);
            for j in j0..=j1 {
                for i in i0..=i1 {
                    if let Some(l) = lists.get_mut(j * nx + i) {
                        l.push(k as u32);
                        total += 1;
                    }
                }
            }
            if total > 40_000_000 {
                break;
            }
        }
        Buckets { lo, cell, nx, ny, lists }
    }

    fn at(&self, x: f64, y: f64) -> &[u32] {
        let i = ((x - self.lo[0]) / self.cell).floor();
        let j = ((y - self.lo[1]) / self.cell).floor();
        if !(i >= 0.0 && j >= 0.0 && (i as usize) < self.nx && (j as usize) < self.ny) {
            return &[];
        }
        self.lists.get(j as usize * self.nx + i as usize).map_or(&[], |l| l.as_slice())
    }
}

/// Where the line along +Z at (x, y) crosses triangle `t`: its z.
fn cross_z(t: &[P3; 3], x: f64, y: f64) -> Option<f64> {
    let [a, b, c] = *t;
    let d = (b[1] - c[1]) * (a[0] - c[0]) + (c[0] - b[0]) * (a[1] - c[1]);
    if d.abs() < 1e-18 {
        return None;
    }
    let l1 = ((b[1] - c[1]) * (x - c[0]) + (c[0] - b[0]) * (y - c[1])) / d;
    let l2 = ((c[1] - a[1]) * (x - c[0]) + (a[0] - c[0]) * (y - c[1])) / d;
    let l3 = 1.0 - l1 - l2;
    // Edges shared by two triangles count once: one side open, one closed.
    let inside = |l: f64| l > 0.0 || (l == 0.0 && d > 0.0);
    (inside(l1) && inside(l2) && inside(l3)).then(|| l1 * a[2] + l2 * b[2] + l3 * c[2])
}

/// A part in the mold's frame.
pub struct Part {
    pub frame: Frame,
    /// The triangles in the frame, their normals (unit, outward as given) and areas.
    pub tris: Vec<[P3; 3]>,
    pub normals: Vec<P3>,
    pub areas: Vec<f64>,
    pub lo: P3,
    pub hi: P3,
    buckets: Buckets,
}

impl Part {
    /// The part from its triangles (world coordinates, outward normals by their winding), the
    /// mold opening along `pull`.
    pub fn new(tris_world: &[[P3; 3]], pull: P3) -> Result<Part, String> {
        let frame = Frame::new(pull).ok_or("the pull direction must not be zero")?;
        if tris_world.is_empty() {
            return Err("the part has no faces".into());
        }
        if tris_world.len() > MAX_TRIANGLES {
            return Err(format!("the part has more than {MAX_TRIANGLES} triangles"));
        }
        let mut tris = Vec::with_capacity(tris_world.len());
        let mut normals = Vec::with_capacity(tris_world.len());
        let mut areas = Vec::with_capacity(tris_world.len());
        let (mut lo, mut hi) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
        for t in tris_world {
            if !t.iter().all(|p| p.iter().all(|v| v.is_finite())) {
                continue;
            }
            let q = [frame.to(t[0]), frame.to(t[1]), frame.to(t[2])];
            let nrm = cross(sub(q[1], q[0]), sub(q[2], q[0]));
            let a = len(nrm) / 2.0;
            for p in &q {
                for k in 0..3 {
                    lo[k] = lo[k].min(p[k]);
                    hi[k] = hi[k].max(p[k]);
                }
            }
            tris.push(q);
            normals.push(unit(nrm).unwrap_or([0.0, 0.0, 0.0]));
            areas.push(a);
        }
        if tris.is_empty() || !(hi[0] > lo[0] && hi[1] > lo[1] && hi[2] > lo[2]) {
            return Err("the part is flat or empty".into());
        }
        let buckets = Buckets::new(&tris, [lo[0], lo[1]], [hi[0], hi[1]]);
        Ok(Part { frame, tris, normals, areas, lo, hi, buckets })
    }

    /// The heights (sorted) where the line along +Z at (x, y) goes through the surface.
    fn crossings(&self, x: f64, y: f64) -> Vec<f64> {
        let mut out: Vec<f64> = self.buckets.at(x, y).iter().filter_map(|k| self.tris.get(*k as usize)).filter_map(|t| cross_z(t, x, y)).collect();
        out.sort_by(f64::total_cmp);
        out
    }

    /// The volume (mm³), from the closed surface.
    pub fn volume(&self) -> f64 {
        self.tris.iter().map(|t| dot(t[0], cross(t[1], t[2])) / 6.0).sum::<f64>().abs()
    }

    /// The area seen along the pull (mm²): what the mold's halves press on.
    pub fn projected_area(&self) -> f64 {
        let (w, h) = (self.hi[0] - self.lo[0], self.hi[1] - self.lo[1]);
        let cell = (w.max(h) / 800.0).max(0.02);
        let nx = ((w / cell).ceil() as usize + 1).min(1000);
        let ny = ((h / cell).ceil() as usize + 1).min(1000);
        let mut on = vec![false; nx * ny];
        for t in &self.tris {
            let (x0, x1) = (t.iter().map(|p| p[0]).fold(f64::INFINITY, f64::min), t.iter().map(|p| p[0]).fold(f64::NEG_INFINITY, f64::max));
            let (y0, y1) = (t.iter().map(|p| p[1]).fold(f64::INFINITY, f64::min), t.iter().map(|p| p[1]).fold(f64::NEG_INFINITY, f64::max));
            let i0 = ((x0 - self.lo[0]) / cell).floor().max(0.0) as usize;
            let i1 = (((x1 - self.lo[0]) / cell).ceil().max(0.0) as usize).min(nx - 1);
            let j0 = ((y0 - self.lo[1]) / cell).floor().max(0.0) as usize;
            let j1 = (((y1 - self.lo[1]) / cell).ceil().max(0.0) as usize).min(ny - 1);
            for j in j0..=j1 {
                for i in i0..=i1 {
                    let (x, y) = (self.lo[0] + (i as f64 + 0.5) * cell, self.lo[1] + (j as f64 + 0.5) * cell);
                    if let Some(c) = on.get_mut(j * nx + i)
                        && !*c
                        && (cross_z(t, x, y).is_some() || cross_z(&[t[0], t[2], t[1]], x, y).is_some())
                    {
                        *c = true;
                    }
                }
            }
        }
        on.iter().filter(|c| **c).count() as f64 * cell * cell
    }

    /// Whether a point leaves the part going along +Z (`up`) or −Z without meeting it again.
    fn free(&self, p: P3, up: bool) -> bool {
        let z = self.crossings(p[0], p[1]);
        if up { !z.iter().any(|h| *h > p[2] + 1e-6) } else { !z.iter().any(|h| *h < p[2] - 1e-6) }
    }
}

/// Which side of the mold a face comes away from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Side {
    /// Moulded by the cavity (the half that opens away along the pull).
    Cavity,
    /// Moulded by the core (the half the part stays on).
    Core,
    /// A wall along the pull with less draft than asked: it scrapes as the mold opens.
    NoDraft,
    /// Neither half releases it: a slide or a lifter is needed.
    Undercut,
}

/// The cubes inside a part.
pub struct Voxels {
    pub lo: P3,
    pub cell: f64,
    pub n: [usize; 3],
    /// For each cube of the grid, its index among those inside + 1 (0: outside).
    pub index: Vec<u32>,
    /// The inside ones' grid places.
    pub cells: Vec<[u32; 3]>,
    /// Their wall thickness (mm) and whether they touch the surface.
    pub thick: Vec<f32>,
    pub skin: Vec<bool>,
}

/// The most cubes a part is cut into.
pub const MAX_CELLS: usize = 1_500_000;

impl Voxels {
    /// The part cut into cubes `cell` mm (None: as fine as `budget` cubes over its box allows).
    pub fn new(part: &Part, cell: Option<f64>, budget: usize) -> Result<Voxels, String> {
        let size = sub(part.hi, part.lo);
        let budget = budget.clamp(1000, MAX_CELLS) as f64;
        let auto = (size[0] * size[1] * size[2] / budget).cbrt();
        let mut cell = cell.filter(|c| c.is_finite() && *c > 0.0).unwrap_or(auto).max(auto).max(0.02);
        // At least a cube's room round the part on each side.
        let mut n = [0usize; 3];
        for _ in 0..8 {
            n = [0, 1, 2].map(|k| (size[k] / cell).ceil() as usize + 2);
            if n[0] * n[1] * n[2] <= MAX_CELLS && n.iter().all(|v| *v <= 600) {
                break;
            }
            cell *= 1.25;
        }
        if n[0] * n[1] * n[2] > MAX_CELLS || n.iter().any(|v| *v > 600) {
            return Err("the part is too large for its detail".into());
        }
        let lo = [part.lo[0] - cell, part.lo[1] - cell, part.lo[2] - cell];
        let mut index = vec![0u32; n[0] * n[1] * n[2]];
        let mut cells = Vec::new();
        let at = |i: usize, j: usize, k: usize| (k * n[1] + j) * n[0] + i;
        for j in 0..n[1] {
            for i in 0..n[0] {
                // A hair off the cubes' middles, clear of edges lined up with them.
                let x = lo[0] + (i as f64 + 0.5) * cell + cell * 1.3e-4;
                let y = lo[1] + (j as f64 + 0.5) * cell + cell * 2.1e-4;
                let z = part.crossings(x, y);
                for pair in z.chunks_exact(2) {
                    let (z0, z1) = (pair[0], pair[1]);
                    let k0 = ((z0 - lo[2]) / cell - 0.5).ceil().max(0.0) as usize;
                    let k1 = ((z1 - lo[2]) / cell - 0.5).floor();
                    if k1 < 0.0 {
                        continue;
                    }
                    for k in k0..=(k1 as usize).min(n[2] - 1) {
                        if let Some(slot) = index.get_mut(at(i, j, k))
                            && *slot == 0
                        {
                            cells.push([i as u32, j as u32, k as u32]);
                            *slot = cells.len() as u32;
                        }
                    }
                }
            }
        }
        if cells.is_empty() {
            return Err("nothing inside the part: is it a closed solid?".into());
        }
        let mut vx = Voxels { lo, cell, n, index, cells, thick: Vec::new(), skin: Vec::new() };
        vx.measure();
        Ok(vx)
    }

    /// The inside cube at a grid place.
    pub fn id(&self, i: i64, j: i64, k: i64) -> Option<usize> {
        if i < 0 || j < 0 || k < 0 || i as usize >= self.n[0] || j as usize >= self.n[1] || k as usize >= self.n[2] {
            return None;
        }
        let g = (k as usize * self.n[1] + j as usize) * self.n[0] + i as usize;
        self.index.get(g).copied().filter(|v| *v > 0).map(|v| v as usize - 1)
    }

    /// A cube's middle (frame coordinates).
    pub fn centre(&self, id: usize) -> P3 {
        let c = self.cells.get(id).copied().unwrap_or([0; 3]);
        [0, 1, 2].map(|k| self.lo[k] + (f64::from(c[k]) + 0.5) * self.cell)
    }

    /// The inside cube a point (frame coordinates) is in, else the nearest within two cubes.
    pub fn find(&self, p: P3) -> Option<usize> {
        let g = [0, 1, 2].map(|k| ((p[k] - self.lo[k]) / self.cell).floor() as i64);
        if let Some(id) = self.id(g[0], g[1], g[2]) {
            return Some(id);
        }
        let mut best: Option<(f64, usize)> = None;
        for dk in -2..=2 {
            for dj in -2..=2 {
                for di in -2..=2 {
                    if let Some(id) = self.id(g[0] + di, g[1] + dj, g[2] + dk) {
                        let d = len(sub(self.centre(id), p));
                        if best.is_none_or(|b| d < b.0) {
                            best = Some((d, id));
                        }
                    }
                }
            }
        }
        best.map(|b| b.1)
    }

    fn neighbours(&self, id: usize) -> impl Iterator<Item = (usize, f64)> + '_ {
        let c = self.cells.get(id).copied().unwrap_or([0; 3]);
        let cell = self.cell;
        (0..27).filter(|m| *m != 13).filter_map(move |m: i64| {
            let (di, dj, dk) = (m % 3 - 1, (m / 3) % 3 - 1, m / 9 - 1);
            let id = self.id(i64::from(c[0]) + di, i64::from(c[1]) + dj, i64::from(c[2]) + dk)?;
            Some((id, ((di * di + dj * dj + dk * dk) as f64).sqrt() * cell))
        })
    }

    /// The wall thickness at each cube: the shortest run of inside cubes through it along the
    /// 13 directions of the grid (the axes and the diagonals), so a plate's is its thickness, not
    /// its length or width.
    fn measure(&mut self) {
        let count = self.cells.len();
        let mut skin = vec![false; count];
        for (id, s) in skin.iter_mut().enumerate() {
            let c = self.cells.get(id).copied().unwrap_or([0; 3]);
            *s = [(-1, 0, 0), (1, 0, 0), (0, -1, 0), (0, 1, 0), (0, 0, -1), (0, 0, 1)]
                .iter()
                .any(|(a, b, d)| self.id(i64::from(c[0]) + a, i64::from(c[1]) + b, i64::from(c[2]) + d).is_none());
        }
        // The cubes in the grid's order: one a step back along a direction (pointing up the grid)
        // comes before.
        let grid = |c: [u32; 3]| (c[2] as usize * self.n[1] + c[1] as usize) * self.n[0] + c[0] as usize;
        let mut order: Vec<usize> = (0..count).collect();
        order.sort_by_key(|id| self.cells.get(*id).copied().map_or(0, grid));
        let mut thick = vec![f32::INFINITY; count];
        let mut back = vec![0u16; count];
        let mut fwd = vec![0u16; count];
        let dirs: Vec<(i64, i64, i64)> = (0..27i64)
            .map(|m| (m % 3 - 1, (m / 3) % 3 - 1, m / 9 - 1))
            .filter(|(a, b, c)| *c > 0 || (*c == 0 && *b > 0) || (*c == 0 && *b == 0 && *a > 0))
            .collect();
        for (a, b, c) in dirs {
            let step = ((a * a + b * b + c * c) as f64).sqrt() * self.cell;
            let at = |id: usize, sign: i64| {
                let q = self.cells.get(id).copied().unwrap_or([0; 3]);
                self.id(i64::from(q[0]) + sign * a, i64::from(q[1]) + sign * b, i64::from(q[2]) + sign * c)
            };
            for &id in &order {
                back[id] = at(id, -1).map_or(1, |p| back[p].saturating_add(1));
            }
            for &id in order.iter().rev() {
                fwd[id] = at(id, 1).map_or(1, |p| fwd[p].saturating_add(1));
            }
            for id in 0..count {
                let run = (f64::from(back[id]) + f64::from(fwd[id]) - 1.0) * step;
                if (run as f32) < thick[id] {
                    thick[id] = run as f32;
                }
            }
        }
        // A part's edges and corners read thin along their diagonals: each cube takes the
        // middle value of those round it (a real thin wall is thin all round).
        let raw = thick;
        let mut thick = raw.clone();
        for (id, t) in thick.iter_mut().enumerate() {
            let mut near: Vec<f32> = self.neighbours(id).filter_map(|(m, _)| raw.get(m).copied()).collect();
            near.push(raw.get(id).copied().unwrap_or(0.0));
            near.sort_by(f32::total_cmp);
            if let Some(m) = near.get(near.len() / 2) {
                *t = *m;
            }
        }
        self.thick = thick;
        self.skin = skin;
    }
}

/// A heap entry, the least cost first.
#[derive(Clone, Copy, PartialEq)]
struct Item(f64, u32);
impl Eq for Item {}
impl PartialOrd for Item {
    fn partial_cmp(&self, o: &Self) -> Option<Ordering> {
        Some(self.cmp(o))
    }
}
impl Ord for Item {
    fn cmp(&self, o: &Self) -> Ordering {
        o.0.total_cmp(&self.0).then(o.1.cmp(&self.1))
    }
}

/// A part checked for a mold.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Check {
    pub projected_area: f64,
    pub volume: f64,
    pub surface_area: f64,
    /// Each triangle's side, in the order given.
    pub sides: Vec<Side>,
    /// The area of each side (mm²): cavity, core, no draft, undercut.
    pub side_areas: [f64; 4],
    /// Wall thickness (mm): thinnest (the thinnest 3 % of the cubes), mean, thickest.
    pub wall: [f64; 3],
    /// Where to part it (a height along the pull, frame coordinates): where it is widest.
    pub parting: f64,
    /// The part's extent along the pull (from, to).
    pub height: [f64; 2],
    pub cell: f64,
}

/// A part checked: its sides for a mold opening along the pull, walls with less than
/// `min_draft` degrees of draft, its walls' thickness.
pub fn check(part: &Part, min_draft: f64, budget: usize) -> Result<Check, String> {
    let sin_draft = min_draft.clamp(0.0, 45.0).to_radians().sin();
    let mut sides = Vec::with_capacity(part.tris.len());
    let mut side_areas = [0.0; 4];
    for (k, t) in part.tris.iter().enumerate() {
        let nrm = part.normals.get(k).copied().unwrap_or([0.0; 3]);
        let a = part.areas.get(k).copied().unwrap_or(0.0);
        let c = [0, 1, 2].map(|i| (t[0][i] + t[1][i] + t[2][i]) / 3.0);
        // A hair off the face, out of the part.
        let off = (part.hi[2] - part.lo[2]).max(1.0) * 1e-5;
        let p = [c[0] + nrm[0] * off, c[1] + nrm[1] * off, c[2] + nrm[2] * off];
        let (up, down) = (part.free(p, true), part.free(p, false));
        let side = if nrm[2] > sin_draft + 1e-9 && up {
            Side::Cavity
        } else if nrm[2] < -sin_draft - 1e-9 && down {
            Side::Core
        } else if nrm[2].abs() <= sin_draft + 1e-9 && (up || down) {
            if nrm[2].abs() > 0.9999 { if up { Side::Cavity } else { Side::Core } } else { Side::NoDraft }
        } else if up {
            Side::Cavity
        } else if down {
            Side::Core
        } else {
            Side::Undercut
        };
        let slot = match side {
            Side::Cavity => 0,
            Side::Core => 1,
            Side::NoDraft => 2,
            Side::Undercut => 3,
        };
        side_areas[slot] += a;
        sides.push(side);
    }
    let vx = Voxels::new(part, None, budget)?;
    let mean = vx.thick.iter().map(|t| f64::from(*t)).sum::<f64>() / vx.thick.len().max(1) as f64;
    // The thinnest wall: of the thinnest few per cent (a part's edges and corners read thin on
    // their own).
    let mut sorted: Vec<f64> = vx.thick.iter().map(|t| f64::from(*t)).collect();
    sorted.sort_by(f64::total_cmp);
    let thin = sorted.get(sorted.len() * 3 / 100).copied().unwrap_or(f64::INFINITY);
    let thickest = vx.thick.iter().map(|t| f64::from(*t)).fold(0.0, f64::max);
    // The widest layer along the pull.
    let mut layers = vec![0usize; vx.n[2]];
    for c in &vx.cells {
        if let Some(l) = layers.get_mut(c[2] as usize) {
            *l += 1;
        }
    }
    let widest = layers.iter().enumerate().max_by(|a, b| a.1.cmp(b.1).then(b.0.cmp(&a.0))).map_or(0, |l| l.0);
    let parting = vx.lo[2] + (widest as f64 + 0.5) * vx.cell;
    Ok(Check {
        projected_area: part.projected_area(),
        volume: part.volume(),
        surface_area: part.areas.iter().sum(),
        sides,
        side_areas,
        wall: [if thin.is_finite() { thin } else { 0.0 }, mean, thickest],
        parting: parting.clamp(part.lo[2], part.hi[2]),
        height: [part.lo[2], part.hi[2]],
        cell: vx.cell,
    })
}

/// The fill of a mold.
pub struct Fill {
    pub frame: Frame,
    pub vox: Voxels,
    /// When each cube fills (s from the start), the pressure in it at the end of the fill (MPa).
    pub time: Vec<f32>,
    pub pressure: Vec<f32>,
    pub gate: P3,
    pub fill_time: f64,
    /// The pressure at the gate to fill it (MPa), the longest flow (mm).
    pub pressure_needed: f64,
    pub flow_length: f64,
    /// Where flow fronts meet, air is caught, a thin wall freezes first (world coordinates).
    pub welds: Vec<P3>,
    pub air: Vec<P3>,
    pub frozen: Vec<P3>,
    /// The last place to fill (world).
    pub last: P3,
    pub volume: f64,
    pub notes: Vec<String>,
}

/// Points kept apart by `gap` (at most `max`).
fn thin_out(points: Vec<P3>, gap: f64, max: usize) -> Vec<P3> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for p in points {
        let key = [0, 1, 2].map(|k| (p[k] / gap.max(1e-6)).floor() as i64);
        if seen.insert(key) {
            out.push(p);
            if out.len() >= max {
                break;
            }
        }
    }
    out
}

/// The mold filled from `gate` (world; None: chosen) with `m`, in `fill_time` s (None: the
/// usual for its volume).
pub fn fill(part: &Part, m: &MoldMaterial, gate: Option<P3>, fill_time: Option<f64>, budget: usize) -> Result<Fill, String> {
    let vx = Voxels::new(part, None, budget)?;
    let count = vx.cells.len();
    let volume = part.volume();
    let die = m.process == Process::DieCasting;
    let mean_wall = vx.thick.iter().map(|t| f64::from(*t)).sum::<f64>() / count.max(1) as f64;
    let fill_time = match fill_time {
        Some(t) if t.is_finite() && t > 0.0 && t <= 60.0 => t,
        Some(_) => return Err("the fill time must be 0 to 60 s".into()),
        None if die => crate::mold::die_fill_time(m, mean_wall.max(0.5)),
        None => injection_fill_time(volume / 1000.0),
    };
    // The gate: as asked (the nearest cube), else on the surface near the middle where the wall
    // is thickest.
    let start = match gate {
        Some(g) => {
            if !g.iter().all(|v| v.is_finite()) {
                return Err("the gate must be a point".into());
            }
            vx.find(part.frame.to(g)).ok_or("the gate is not on the part")?
        }
        None => {
            let c = [0, 1, 2].map(|k| (part.lo[k] + part.hi[k]) / 2.0);
            let mut best: Option<(f64, usize)> = None;
            for id in (0..count).filter(|i| vx.skin.get(*i).copied().unwrap_or(false)) {
                let score = f64::from(vx.thick.get(id).copied().unwrap_or(0.0)) - 0.05 * len(sub(vx.centre(id), c));
                if best.is_none_or(|b| score > b.0) {
                    best = Some((score, id));
                }
            }
            best.map(|b| b.1).ok_or("the part has no surface")?
        }
    };
    // The flow: least resistance from the gate (Σ step / h², or / h for a casting's fast,
    // thin melt).
    let q = if die { 1.0 } else { 2.0 };
    let mut r = vec![f64::INFINITY; count];
    let mut along = vec![0f64; count];
    let mut parent = vec![u32::MAX; count];
    r[start] = 0.0;
    let mut heap = BinaryHeap::new();
    heap.push(Item(0.0, start as u32));
    while let Some(Item(d, id)) = heap.pop() {
        let id = id as usize;
        if d > r[id] + 1e-15 {
            continue;
        }
        let ns: Vec<(usize, f64)> = vx.neighbours(id).collect();
        for (mm, step) in ns {
            let h = f64::from(vx.thick[id].min(vx.thick[mm])).max(vx.cell);
            let nd = d + step / h.powf(q);
            if nd < r[mm] - 1e-15 {
                r[mm] = nd;
                along[mm] = along[id] + step;
                parent[mm] = id as u32;
                heap.push(Item(nd, mm as u32));
            }
        }
    }
    let reached: Vec<usize> = (0..count).filter(|i| r[*i].is_finite()).collect();
    let r_max = reached.iter().map(|i| r[*i]).fold(0.0, f64::max).max(1e-12);
    let flow_length = reached.iter().map(|i| along[*i]).fold(0.0, f64::max);
    // When each fills: the share of the volume nearer the gate (the melt comes at a steady rate).
    let mut order = reached.clone();
    order.sort_by(|a, b| r[*a].total_cmp(&r[*b]));
    let mut time = vec![f32::INFINITY; count];
    let total = order.len().max(1) as f64;
    for (rank, id) in order.iter().enumerate() {
        time[*id] = ((rank as f64 + 1.0) / total * fill_time) as f32;
    }
    // The pressure to push the front to the end in the fill time (Hele-Shaw, the wall thinned
    // by the frozen skin to 3/4): Δp = 12 μ v Σ ds / h².
    let v = flow_length / 1000.0 / fill_time;
    let pressure_needed = if die {
        // A casting's pressure is the machine's (intensification), not the flow's.
        m.cavity_mpa
    } else {
        12.0 * m.viscosity * v * r_max * 1000.0 / 0.5625 / 1e6
    };
    let pressure: Vec<f32> =
        (0..count).map(|i| if r[i].is_finite() { (pressure_needed * (1.0 - r[i] / r_max)).max(0.0) as f32 } else { 0.0 }).collect();
    let world = |id: usize| part.frame.from(vx.centre(id));
    // Weld lines: next to each other, reached from opposite ways at about the same time.
    let dir = |id: usize| {
        let mut a = id;
        for _ in 0..3 {
            match parent.get(a) {
                Some(p) if *p != u32::MAX => a = *p as usize,
                _ => break,
            }
        }
        unit(sub(vx.centre(id), vx.centre(a)))
    };
    let mut welds = Vec::new();
    let near_gate = (vx.cell * 4.0).max(flow_length * 0.03);
    for id in 0..count {
        if !r[id].is_finite() || along[id] < near_gate {
            continue;
        }
        let Some(di) = dir(id) else { continue };
        let c = vx.cells[id];
        for (a, b, k) in [(1, 0, 0), (0, 1, 0), (0, 0, 1)] {
            let Some(m2) = vx.id(i64::from(c[0]) + a, i64::from(c[1]) + b, i64::from(c[2]) + k) else { continue };
            if !r[m2].is_finite() || parent[m2] as usize == id || parent[id] as usize == m2 || along[m2] < near_gate {
                continue;
            }
            if let Some(dm) = dir(m2)
                && dot(di, dm) < -0.5
                && (time[id] - time[m2]).abs() < (0.04 * fill_time) as f32
            {
                welds.push(world(id));
            }
        }
    }
    let welds = thin_out(welds, vx.cell * 3.0, 400);
    // Air traps: on the surface, filled after everything round it.
    let mut air = Vec::new();
    for id in 0..count {
        if !vx.skin[id] || !time[id].is_finite() || f64::from(time[id]) < 0.05 * fill_time {
            continue;
        }
        if vx.neighbours(id).all(|(m2, _)| time[m2] <= time[id]) {
            air.push(world(id));
        }
    }
    // The latest to fill first, kept apart: where vents and overflows go.
    air.sort_by(|a, b| {
        let t = |p: &P3| vx.find(part.frame.to(*p)).and_then(|i| time.get(i).copied()).unwrap_or(0.0);
        t(b).total_cmp(&t(a))
    });
    let air = thin_out(air, (vx.cell * 4.0).max(flow_length / 12.0), 16);
    let last = order.last().map_or(world(start), |id| world(*id));
    // A thin wall that freezes before the melt reaches it: t > s²/(π² α) ln(4/π (Tm−Tw)/(Tnf−Tw)).
    let mut frozen = Vec::new();
    let mut frozen_n = 0usize;
    if !die {
        let ratio = 4.0 / std::f64::consts::PI * (m.melt_c - m.mold_c) / (m.no_flow_c - m.mold_c).max(1.0);
        let k = ratio.max(1.0001).ln() / (std::f64::consts::PI.powi(2) * m.diffusivity.max(1e-6));
        for (id, t) in time.iter().enumerate() {
            let h = f64::from(vx.thick.get(id).copied().unwrap_or(0.0));
            if t.is_finite() && f64::from(*t) > h * h * k * 4.0 {
                frozen_n += 1;
                frozen.push(world(id));
            }
        }
    }
    let frozen = thin_out(frozen, vx.cell * 4.0, 150);
    let mut notes = Vec::new();
    if reached.len() < count {
        notes.push(format!("! {} % of the part is not joined to the gate (a separate piece?)", (100 * (count - reached.len())) / count.max(1)));
    }
    if die {
        notes.push(format!("the die fills in about {} ms; vents and overflows at the last places to fill", (fill_time * 1000.0).round()));
    } else {
        if pressure_needed > 140.0 {
            notes.push(format!(
                "! about {} MPa to fill: more than most machines give (140 to 180 MPa): a short shot; thicker walls, more gates or a hotter melt",
                pressure_needed.round()
            ));
        } else if pressure_needed > 100.0 {
            notes.push(format!("! about {} MPa to fill: high; consider a second gate or thicker walls", pressure_needed.round()));
        }
        let ratio = flow_length / mean_wall.max(0.1);
        if m.flow_ratio > 0.0 && ratio > m.flow_ratio {
            notes.push(format!(
                "! the flow is {} times the wall ({} mm / {} mm): more than {} flows ({}): add a gate",
                ratio.round(),
                flow_length.round(),
                (mean_wall * 10.0).round() / 10.0,
                m.name,
                m.flow_ratio
            ));
        }
        if frozen_n > count / 200 {
            notes.push(format!("! thin walls may freeze before they fill ({} places marked): thicken them or fill faster", frozen.len()));
        }
    }
    if !welds.is_empty() {
        notes.push(format!("weld lines at {} places: keep them off loaded or seen faces (move the gate)", welds.len()));
    }
    if !air.is_empty() {
        notes.push(format!("air caught at {} places: vent them{}", air.len(), if die { " and put overflows there" } else { "" }));
    }
    Ok(Fill {
        frame: part.frame,
        gate: world(start),
        vox: vx,
        time,
        pressure,
        fill_time,
        pressure_needed,
        flow_length,
        welds,
        air,
        frozen,
        last,
        volume,
        notes,
    })
}

impl Fill {
    /// The fill at a point of the part's surface (world, `normal` its outward normal): when it
    /// fills (s), the pressure there (MPa) and the wall (mm).
    pub fn at(&self, p: P3, normal: P3) -> Option<(f32, f32, f32)> {
        let q = self.frame.to(p);
        let nrm = self.frame.to(normal);
        let h = self.vox.cell * 0.5;
        let id = self.vox.find([q[0] - nrm[0] * h, q[1] - nrm[1] * h, q[2] - nrm[2] * h])?;
        Some((self.time.get(id).copied()?, self.pressure.get(id).copied()?, self.vox.thick.get(id).copied()?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mold::mold_material;

    /// A box's 12 triangles, outward.
    fn boxed(lo: P3, hi: P3) -> Vec<[P3; 3]> {
        let p = |x: usize, y: usize, z: usize| {
            [if x == 0 { lo[0] } else { hi[0] }, if y == 0 { lo[1] } else { hi[1] }, if z == 0 { lo[2] } else { hi[2] }]
        };
        let quads = [
            (p(0, 0, 0), p(0, 1, 0), p(1, 1, 0), p(1, 0, 0)),
            (p(0, 0, 1), p(1, 0, 1), p(1, 1, 1), p(0, 1, 1)),
            (p(0, 0, 0), p(1, 0, 0), p(1, 0, 1), p(0, 0, 1)),
            (p(0, 1, 0), p(0, 1, 1), p(1, 1, 1), p(1, 1, 0)),
            (p(0, 0, 0), p(0, 0, 1), p(0, 1, 1), p(0, 1, 0)),
            (p(1, 0, 0), p(1, 1, 0), p(1, 1, 1), p(1, 0, 1)),
        ];
        quads.iter().flat_map(|(a, b, c, d)| [[*a, *b, *c], [*a, *c, *d]]).collect()
    }

    fn flipped(t: Vec<[P3; 3]>) -> Vec<[P3; 3]> {
        t.into_iter().map(|t| [t[0], t[2], t[1]]).collect()
    }

    #[test]
    fn a_plate_checks_out_with_its_area_volume_and_wall() {
        let part = Part::new(&boxed([0.0, 0.0, 0.0], [100.0, 50.0, 3.0]), [0.0, 0.0, 1.0]).unwrap();
        let c = check(&part, 1.0, 400_000).unwrap();
        assert!((c.projected_area - 5000.0).abs() < 60.0, "{}", c.projected_area);
        assert!((c.volume - 15000.0).abs() < 1e-6);
        // The top from the cavity, the bottom from the core, the sides square: no draft.
        assert!((c.side_areas[0] - 5000.0).abs() < 1e-6 && (c.side_areas[1] - 5000.0).abs() < 1e-6, "{:?}", c.side_areas);
        assert!((c.side_areas[2] - 2.0 * (100.0 + 50.0) * 3.0).abs() < 1e-6);
        assert_eq!(c.side_areas[3], 0.0);
        assert!((c.wall[2] - 3.0).abs() < 0.8, "{:?}", c.wall);
    }

    #[test]
    fn a_side_hole_is_an_undercut() {
        // A block with a pocket opening sideways (−X), its roof over it: the roof's underside
        // and the pocket's back see neither way out along Z.
        let mut t = boxed([0.0, 0.0, 0.0], [40.0, 40.0, 30.0]);
        t.extend(flipped(boxed([-1.0, 10.0, 10.0], [20.0, 30.0, 20.0])));
        // The pocket box sticks out past the block at −X: drop its outside end so the block
        // and pocket make one surface (good enough here: the inside faces are what count).
        let part = Part::new(&t, [0.0, 0.0, 1.0]).unwrap();
        let c = check(&part, 0.5, 200_000).unwrap();
        assert!(c.side_areas[3] > 100.0, "{:?}", c.side_areas);
    }

    #[test]
    fn the_far_end_of_a_bar_fills_last_and_a_thin_bar_needs_more_pressure() {
        let abs = mold_material("abs").unwrap();
        let bar = Part::new(&boxed([0.0, 0.0, 0.0], [120.0, 20.0, 3.0]), [0.0, 0.0, 1.0]).unwrap();
        let f = fill(&bar, abs, Some([1.0, 10.0, 3.0]), Some(1.0), 300_000).unwrap();
        assert!(f.last[0] > 100.0, "{:?}", f.last);
        assert!((f.flow_length - 119.0).abs() < 6.0, "{}", f.flow_length);
        assert!(f.pressure_needed > 1.0 && f.pressure_needed < 200.0, "{}", f.pressure_needed);
        // At the far end the fill time is near the end; near the gate early.
        let near = f.at([2.0, 10.0, 3.0], [0.0, 0.0, 1.0]).unwrap();
        let far = f.at([118.0, 10.0, 3.0], [0.0, 0.0, 1.0]).unwrap();
        assert!(near.0 < 0.1 && far.0 > 0.9, "{near:?} {far:?}");
        assert!(near.1 > far.1);
        let thin = Part::new(&boxed([0.0, 0.0, 0.0], [120.0, 20.0, 1.5]), [0.0, 0.0, 1.0]).unwrap();
        let g = fill(&thin, abs, Some([1.0, 10.0, 1.5]), Some(1.0), 300_000).unwrap();
        assert!(g.pressure_needed > 2.5 * f.pressure_needed, "{} vs {}", g.pressure_needed, f.pressure_needed);
        // Gated in the middle, the two ends fill together: air at both ends.
        let mid = fill(&bar, abs, Some([60.0, 10.0, 3.0]), Some(1.0), 300_000).unwrap();
        assert!(mid.air.iter().any(|p| p[0] < 10.0) && mid.air.iter().any(|p| p[0] > 110.0), "{:?}", mid.air);
    }

    #[test]
    fn flow_round_a_hole_meets_behind_it_in_a_weld_line() {
        // A plate 100 × 40 × 3 with a square hole 20 × 20 in the middle, gated at one end.
        let mut t = Vec::new();
        t.extend(boxed([0.0, 0.0, 0.0], [40.0, 40.0, 3.0]));
        let ring = [([40.0, 0.0], [60.0, 10.0]), ([40.0, 30.0], [60.0, 40.0])];
        for (lo, hi) in ring {
            t.extend(boxed([lo[0], lo[1], 0.0], [hi[0], hi[1], 3.0]));
        }
        t.extend(boxed([60.0, 0.0, 0.0], [100.0, 40.0, 3.0]));
        // Touching boxes leave inner faces; the inside test still sees one solid at their middles.
        let part = Part::new(&t, [0.0, 0.0, 1.0]).unwrap();
        let al = mold_material("pp").unwrap();
        let f = fill(&part, al, Some([1.0, 20.0, 3.0]), Some(1.0), 300_000).unwrap();
        assert!(f.welds.iter().any(|p| p[0] > 58.0 && p[0] < 75.0 && (p[1] - 20.0).abs() < 8.0), "{:?}", f.welds);
        // A die casting of it fills in milliseconds.
        let adc = mold_material("adc12").unwrap();
        let d = fill(&part, adc, None, None, 300_000).unwrap();
        assert!(d.fill_time < 0.2, "{}", d.fill_time);
    }

    #[test]
    fn hostile_input_is_refused() {
        assert!(Part::new(&[], [0.0, 0.0, 1.0]).is_err());
        assert!(Part::new(&boxed([0.0; 3], [1.0; 3]), [0.0, 0.0, 0.0]).is_err());
        assert!(Part::new(&[[[f64::NAN; 3]; 3]], [0.0, 0.0, 1.0]).is_err());
        let part = Part::new(&boxed([0.0; 3], [10.0; 3]), [0.0, 0.0, 1.0]).unwrap();
        let pp = mold_material("pp").unwrap();
        assert!(fill(&part, pp, Some([f64::NAN, 0.0, 0.0]), None, 10_000).is_err());
        assert!(fill(&part, pp, Some([500.0, 500.0, 500.0]), None, 10_000).is_err());
        assert!(fill(&part, pp, None, Some(-1.0), 10_000).is_err());
    }
}
