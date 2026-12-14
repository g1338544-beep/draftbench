//! A small software renderer for the CAM simulation's 3D view: triangles with smooth normals,
//! a perspective camera, a depth buffer (so parts never show through each other) and lighting
//! for machined metal, drawn into a picture that the page shows. Also the shapes the machine is
//! made of: cutters with real flutes, holders, the spindle and its head, the table and clamps,
//! a lathe's chuck and turret.

use egui::{Color32, ColorImage};

pub type V3 = [f32; 3];

fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn add(a: V3, b: V3) -> V3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
fn mul(a: V3, k: f32) -> V3 {
    [a[0] * k, a[1] * k, a[2] * k]
}
fn dot(a: V3, b: V3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn cross(a: V3, b: V3) -> V3 {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}
fn norm(a: V3) -> V3 {
    let l = dot(a, a).sqrt();
    if l > 1e-12 { mul(a, 1.0 / l) } else { [0.0, 0.0, 1.0] }
}

/// What a surface is like: its colour (0…1), how shiny and how sharp its highlight is.
#[derive(Clone, Copy, Debug)]
pub struct Mat {
    pub col: V3,
    pub spec: f32,
    pub gloss: f32,
}

impl Mat {
    pub const fn new(r: f32, g: f32, b: f32, spec: f32, gloss: f32) -> Mat {
        Mat { col: [r, g, b], spec, gloss }
    }
}

/// Machined aluminium, carbide, TiN coating, steel, cast iron, machine paint, …
pub mod mats {
    use super::Mat;
    pub const STOCK: Mat = Mat::new(0.70, 0.72, 0.75, 0.35, 30.0);
    pub const CUT: Mat = Mat::new(0.80, 0.83, 0.88, 0.75, 70.0);
    pub const CARBIDE: Mat = Mat::new(0.55, 0.57, 0.60, 0.9, 80.0);
    pub const TIN: Mat = Mat::new(0.86, 0.68, 0.28, 0.9, 60.0);
    pub const HSS: Mat = Mat::new(0.62, 0.63, 0.66, 0.8, 60.0);
    pub const STEEL: Mat = Mat::new(0.68, 0.70, 0.73, 0.9, 90.0);
    pub const DARK_STEEL: Mat = Mat::new(0.25, 0.26, 0.28, 0.6, 50.0);
    pub const IRON: Mat = Mat::new(0.30, 0.32, 0.35, 0.25, 20.0);
    pub const TABLE: Mat = Mat::new(0.46, 0.48, 0.51, 0.55, 40.0);
    pub const PAINT: Mat = Mat::new(0.86, 0.87, 0.88, 0.3, 25.0);
    pub const PAINT_DARK: Mat = Mat::new(0.16, 0.17, 0.19, 0.3, 25.0);
    pub const ACCENT: Mat = Mat::new(0.12, 0.42, 0.62, 0.35, 30.0);
    pub const INSERT: Mat = Mat::new(0.20, 0.20, 0.22, 0.7, 60.0);
    pub const CHIP: Mat = Mat::new(0.85, 0.87, 0.90, 1.0, 90.0);
    pub const HOT: Mat = Mat::new(1.0, 0.65, 0.25, 0.0, 1.0);
}

/// Triangles with a normal and a material at each corner.
#[derive(Default)]
pub struct Scene {
    pub pos: Vec<V3>,
    pub nrm: Vec<V3>,
    pub mat: Vec<Mat>,
    pub tri: Vec<[u32; 3]>,
    /// Glows (drawn without lighting).
    pub glow: Vec<bool>,
}

impl Scene {
    fn vert(&mut self, p: V3, n: V3, m: Mat) -> u32 {
        self.pos.push(p);
        self.nrm.push(n);
        self.mat.push(m);
        self.glow.push(false);
        (self.pos.len() - 1) as u32
    }

    /// A flat triangle.
    pub fn flat(&mut self, a: V3, b: V3, c: V3, m: Mat) {
        let n = norm(cross(sub(b, a), sub(c, a)));
        let (i, j, k) = (self.vert(a, n, m), self.vert(b, n, m), self.vert(c, n, m));
        self.tri.push([i, j, k]);
    }

    pub fn glow_tri(&mut self, a: V3, b: V3, c: V3, m: Mat) {
        let n0 = self.pos.len();
        self.flat(a, b, c, m);
        for g in self.glow.iter_mut().skip(n0) {
            *g = true;
        }
    }

    pub fn quad(&mut self, a: V3, b: V3, c: V3, d: V3, m: Mat) {
        self.flat(a, b, c, m);
        self.flat(a, c, d, m);
    }

    /// A grid of points `rows` × `cols` (row major) joined into a smooth surface; `wrap` closes
    /// it round (the last column joins the first).
    pub fn grid(&mut self, pts: &[V3], mats: &[Mat], rows: usize, cols: usize, wrap: bool) {
        if rows < 2 || cols < 2 || pts.len() < rows * cols {
            return;
        }
        let base = self.pos.len() as u32;
        let mut acc = vec![[0.0f32; 3]; rows * cols];
        let cc = if wrap { cols } else { cols - 1 };
        let at = |r: usize, c: usize| r * cols + (c % cols);
        for r in 0..rows - 1 {
            for c in 0..cc {
                let (i, j, k, l) = (at(r, c), at(r, c + 1), at(r + 1, c + 1), at(r + 1, c));
                let n1 = cross(sub(pts[j], pts[i]), sub(pts[k], pts[i]));
                let n2 = cross(sub(pts[k], pts[i]), sub(pts[l], pts[i]));
                for (v, n) in [(i, n1), (j, n1), (k, n1), (i, n2), (k, n2), (l, n2)] {
                    acc[v] = add(acc[v], n);
                }
            }
        }
        for (k, p) in pts.iter().take(rows * cols).enumerate() {
            let m = mats.get(k).or(mats.first()).copied().unwrap_or(mats::STOCK);
            self.vert(*p, norm(acc[k]), m);
        }
        for r in 0..rows - 1 {
            for c in 0..cc {
                let (i, j, k, l) = (at(r, c) as u32, at(r, c + 1) as u32, at(r + 1, c + 1) as u32, at(r + 1, c) as u32);
                self.tri.push([base + i, base + j, base + k]);
                self.tri.push([base + i, base + k, base + l]);
            }
        }
    }

    /// A box from `lo` to `hi`, its edges broken by a small chamfer `ch`.
    pub fn cuboid(&mut self, lo: V3, hi: V3, m: Mat) {
        let p = |x: usize, y: usize, z: usize| {
            [if x == 0 { lo[0] } else { hi[0] }, if y == 0 { lo[1] } else { hi[1] }, if z == 0 { lo[2] } else { hi[2] }]
        };
        for (a, b, c, d) in [
            (p(0, 0, 0), p(0, 1, 0), p(1, 1, 0), p(1, 0, 0)),
            (p(0, 0, 1), p(1, 0, 1), p(1, 1, 1), p(0, 1, 1)),
            (p(0, 0, 0), p(1, 0, 0), p(1, 0, 1), p(0, 0, 1)),
            (p(0, 1, 0), p(0, 1, 1), p(1, 1, 1), p(1, 1, 0)),
            (p(0, 0, 0), p(0, 0, 1), p(0, 1, 1), p(0, 1, 0)),
            (p(1, 0, 0), p(1, 1, 0), p(1, 1, 1), p(1, 0, 1)),
        ] {
            self.quad(a, b, c, d, m);
        }
    }

    /// A solid of revolution round the axis from `base` along `axis` (unit): `profile` is
    /// (radius, distance along the axis); `shape(angle, along)` scales the radius (flutes,
    /// knurls); `seg` steps round.
    pub fn revolve(
        &mut self,
        base: V3,
        axis: V3,
        profile: &[(f32, f32)],
        seg: usize,
        m: Mat,
        shape: Option<&dyn Fn(f32, f32) -> f32>,
        mats: Option<&dyn Fn(f32, f32) -> Mat>,
    ) {
        // A sharp turn in the profile is an edge: each smooth run is its own surface.
        let mut runs: Vec<Vec<(f32, f32)>> = vec![Vec::new()];
        for (k, p) in profile.iter().enumerate() {
            if let Some(run) = runs.last_mut() {
                run.push(*p);
            }
            if k > 0 && k + 1 < profile.len() {
                let (a0, a1, a2) = (profile[k - 1], profile[k], profile[k + 1]);
                let (d1, d2) = ((a1.0 - a0.0, a1.1 - a0.1), (a2.0 - a1.0, a2.1 - a1.1));
                let l = ((d1.0 * d1.0 + d1.1 * d1.1) * (d2.0 * d2.0 + d2.1 * d2.1)).sqrt();
                if l > 1e-12 && (d1.0 * d2.0 + d1.1 * d2.1) / l < 0.85 {
                    runs.push(vec![*p]);
                }
            }
        }
        if runs.len() > 1 {
            for run in runs.iter().filter(|r| r.len() >= 2) {
                self.revolve_smooth(base, axis, run, seg, m, shape, mats);
            }
            self.revolve_caps(base, axis, profile, seg, m, shape);
            return;
        }
        self.revolve_smooth(base, axis, profile, seg, m, shape, mats);
        self.revolve_caps(base, axis, profile, seg, m, shape);
    }

    #[allow(clippy::too_many_arguments)]
    fn revolve_smooth(
        &mut self,
        base: V3,
        axis: V3,
        profile: &[(f32, f32)],
        seg: usize,
        m: Mat,
        shape: Option<&dyn Fn(f32, f32) -> f32>,
        mats: Option<&dyn Fn(f32, f32) -> Mat>,
    ) {
        let a = norm(axis);
        let u = norm(if a[2].abs() < 0.9 { cross(a, [0.0, 0.0, 1.0]) } else { cross(a, [1.0, 0.0, 0.0]) });
        let v = cross(a, u);
        let rows = profile.len();
        let mut pts = Vec::with_capacity(rows * seg);
        let mut ms = Vec::with_capacity(rows * seg);
        for (r, z) in profile {
            for k in 0..seg {
                let t = std::f32::consts::TAU * k as f32 / seg as f32;
                let rr = r * shape.map_or(1.0, |f| f(t, *z));
                let (c, s) = (t.cos() * rr, t.sin() * rr);
                pts.push(add(add(base, mul(a, *z)), add(mul(u, c), mul(v, s))));
                ms.push(mats.map_or(m, |f| f(t, *z)));
            }
        }
        self.grid(&pts, &ms, rows, seg, true);
    }

    /// Flat discs closing the two ends of a solid of revolution.
    fn revolve_caps(&mut self, base: V3, axis: V3, profile: &[(f32, f32)], seg: usize, m: Mat, shape: Option<&dyn Fn(f32, f32) -> f32>) {
        let a = norm(axis);
        let u = norm(if a[2].abs() < 0.9 { cross(a, [0.0, 0.0, 1.0]) } else { cross(a, [1.0, 0.0, 0.0]) });
        let v = cross(a, u);
        let rows = profile.len();
        let point = |r: f32, z: f32, k: usize| {
            let t = std::f32::consts::TAU * k as f32 / seg as f32;
            let rr = r * shape.map_or(1.0, |f| f(t, z));
            add(add(base, mul(a, z)), add(mul(u, t.cos() * rr), mul(v, t.sin() * rr)))
        };
        // Close the ends with flat discs.
        for (idx, (r, z)) in [(0usize, profile.first().copied()), (rows - 1, profile.last().copied())].iter().filter_map(|(i, p)| p.map(|p| (*i, p)))
        {
            if r < 1e-4 {
                continue;
            }
            let c = add(base, mul(a, z));
            for k in 0..seg {
                let (p, q) = (point(r, z, k), point(r, z, (k + 1) % seg));
                if idx == 0 { self.flat(c, q, p, m) } else { self.flat(c, p, q, m) }
            }
        }
    }
}

/// A look at the scene from `eye` towards `target`.
#[derive(Clone, Copy, Debug)]
pub struct Camera {
    pub eye: V3,
    pub target: V3,
    /// Vertical field of view (radians).
    pub fov: f32,
}

/// Draws the scene into a `w` × `h` picture (drawn `ss` times larger and shrunk, for smooth edges).
pub fn render(scene: &Scene, cam: &Camera, w: usize, h: usize, ss: usize) -> ColorImage {
    render_with(scene, cam, w, h, ss, false)
}

/// As [`render`]; `fast` lights each corner and blends the colours across (owner: "as smooth as
/// it can be"): several times quicker, the shine a little softer.
pub fn render_with(scene: &Scene, cam: &Camera, w: usize, h: usize, ss: usize, fast: bool) -> ColorImage {
    let ss = ss.clamp(1, 3);
    let (rw, rh) = (w * ss, h * ss);
    let mut col = vec![[0f32; 3]; rw * rh];
    let mut depth = vec![0f32; rw * rh];
    // The background: a soft gradient, darker at the bottom.
    for y in 0..rh {
        let t = y as f32 / rh as f32;
        let c = [0.20 - 0.08 * t, 0.23 - 0.09 * t, 0.28 - 0.10 * t];
        for x in 0..rw {
            col[y * rw + x] = c;
        }
    }
    let fwd = norm(sub(cam.target, cam.eye));
    let right = norm(cross(fwd, [0.0, 0.0, 1.0]));
    let up = cross(right, fwd);
    let f = 1.0 / (cam.fov / 2.0).tan();
    let aspect = rw as f32 / rh as f32;
    // To camera space (x right, y up, z forward).
    let to_cam = |p: V3| {
        let d = sub(p, cam.eye);
        [dot(d, right), dot(d, up), dot(d, fwd)]
    };
    let lights = [(norm([-0.45, -0.6, 0.8]), 0.62f32), (norm([0.7, 0.3, 0.4]), 0.26), (norm([0.1, 0.9, -0.2]), 0.12)];
    let lc: Vec<(V3, f32)> = lights.iter().map(|(l, k)| ([dot(*l, right), dot(*l, up), dot(*l, fwd)], *k)).collect();
    let vp: Vec<V3> = scene.pos.iter().map(|p| to_cam(*p)).collect();
    let vn: Vec<V3> = scene.nrm.iter().map(|n| [dot(*n, right), dot(*n, up), dot(*n, fwd)]).collect();
    let near = 1.0f32;
    // Lit as the light falls on a point (`base` its colour, `n` its normal, `pos` where it is).
    let shade = |base: V3, spec: f32, gloss: f32, n: V3, pos: V3| {
        let view = norm(mul(pos, -1.0));
        let n = if dot(n, view) < 0.0 { mul(n, -1.0) } else { n };
        let mut c = mul(base, 0.2);
        for (l, kl) in &lc {
            let d = dot(n, *l).max(0.0);
            c = add(c, mul(base, d * kl));
            let hv = norm(add(*l, view));
            let s = dot(n, hv).max(0.0).powf(gloss) * spec * kl * 0.8;
            c = add(c, [s, s, s]);
        }
        let fog = ((pos[2] - 200.0) / 4000.0).clamp(0.0, 0.35);
        add(mul(c, 1.0 - fog), mul([0.18, 0.21, 0.26], fog))
    };
    // Fast: each corner lit once.
    let lit: Vec<V3> = if fast {
        vp.iter()
            .enumerate()
            .map(|(i, p)| {
                let (Some(m), Some(n)) = (scene.mat.get(i), vn.get(i)) else { return [0.0; 3] };
                if scene.glow.get(i).copied().unwrap_or(false) { m.col } else { shade(m.col, m.spec, m.gloss, *n, *p) }
            })
            .collect()
    } else {
        Vec::new()
    };
    let sx = |p: V3| ((p[0] * f / aspect / p[2]) * 0.5 + 0.5) * rw as f32;
    let sy = |p: V3| (0.5 - (p[1] * f / p[2]) * 0.5) * rh as f32;
    for t in &scene.tri {
        let (i0, i1, i2) = (t[0] as usize, t[1] as usize, t[2] as usize);
        let (Some(p0), Some(p1), Some(p2)) = (vp.get(i0), vp.get(i1), vp.get(i2)) else { continue };
        if p0[2] < near || p1[2] < near || p2[2] < near {
            continue;
        }
        let (x0, y0, x1, y1, x2, y2) = (sx(*p0), sy(*p0), sx(*p1), sy(*p1), sx(*p2), sy(*p2));
        let area = (x1 - x0) * (y2 - y0) - (x2 - x0) * (y1 - y0);
        if area.abs() < 1e-9 {
            continue;
        }
        let minx = x0.min(x1).min(x2).floor().max(0.0) as usize;
        let maxx = (x0.max(x1).max(x2).ceil().min(rw as f32 - 1.0)).max(0.0) as usize;
        let miny = y0.min(y1).min(y2).floor().max(0.0) as usize;
        let maxy = (y0.max(y1).max(y2).ceil().min(rh as f32 - 1.0)).max(0.0) as usize;
        if minx > maxx || miny > maxy || maxx - minx > 6000 || maxy - miny > 6000 {
            continue;
        }
        let (iz0, iz1, iz2) = (1.0 / p0[2], 1.0 / p1[2], 1.0 / p2[2]);
        let glow = scene.glow.get(i0).copied().unwrap_or(false);
        let (m0, m1, m2) = (scene.mat[i0], scene.mat[i1], scene.mat[i2]);
        let (n0, n1, n2) = (vn[i0], vn[i1], vn[i2]);
        let corners = if fast { (lit.get(i0).copied(), lit.get(i1).copied(), lit.get(i2).copied()) } else { (None, None, None) };
        for py in miny..=maxy {
            let yc = py as f32 + 0.5;
            for px in minx..=maxx {
                let xc = px as f32 + 0.5;
                let w0 = ((x1 - xc) * (y2 - yc) - (x2 - xc) * (y1 - yc)) / area;
                let w1 = ((x2 - xc) * (y0 - yc) - (x0 - xc) * (y2 - yc)) / area;
                let w2 = 1.0 - w0 - w1;
                if w0 < -1e-5 || w1 < -1e-5 || w2 < -1e-5 {
                    continue;
                }
                let iz = w0 * iz0 + w1 * iz1 + w2 * iz2;
                let k = py * rw + px;
                if iz <= depth[k] {
                    continue;
                }
                depth[k] = iz;
                // Perspective-correct weights.
                let (a0, a1, a2) = (w0 * iz0 / iz, w1 * iz1 / iz, w2 * iz2 / iz);
                if let (Some(c0), Some(c1), Some(c2)) = corners {
                    col[k] = add(add(mul(c0, a0), mul(c1, a1)), mul(c2, a2));
                    continue;
                }
                let base = add(add(mul(m0.col, a0), mul(m1.col, a1)), mul(m2.col, a2));
                if glow {
                    col[k] = base;
                    continue;
                }
                let spec = m0.spec * a0 + m1.spec * a1 + m2.spec * a2;
                let gloss = m0.gloss * a0 + m1.gloss * a1 + m2.gloss * a2;
                let n = norm(add(add(mul(n0, a0), mul(n1, a1)), mul(n2, a2)));
                let pos = add(add(mul(*p0, a0), mul(*p1, a1)), mul(*p2, a2));
                col[k] = shade(base, spec, gloss, n, pos);
            }
        }
    }
    let mut img = ColorImage::new([w, h], vec![Color32::BLACK; w * h]);
    let inv = 1.0 / (ss * ss) as f32;
    // A gentle tone curve, worked out once (a power for every pixel was slow).
    const TONE_STEPS: f32 = 512.0;
    thread_local! {
        static TONE_TABLE: Vec<u8> = (0..=1024)
            .map(|i| {
                let v = i as f32 / TONE_STEPS;
                ((v / (1.0 + 0.25 * v) * 1.2).powf(1.0 / 1.1).min(1.0) * 255.0) as u8
            })
            .collect();
    }
    let tone_table = TONE_TABLE.with(Clone::clone);
    for y in 0..h {
        for x in 0..w {
            let mut c = [0f32; 3];
            for dy in 0..ss {
                for dx in 0..ss {
                    c = add(c, col[(y * ss + dy) * rw + x * ss + dx]);
                }
            }
            let tone = |v: f32| {
                let i = ((v * inv).max(0.0) * TONE_STEPS).min(tone_table.len().saturating_sub(1) as f32) as usize;
                tone_table.get(i).copied().unwrap_or(255)
            };
            if let Some(px) = img.pixels.get_mut(y * w + x) {
                *px = Color32::from_rgb(tone(c[0]), tone(c[1]), tone(c[2]));
            }
        }
    }
    img
}

/// What a cutter looks like.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CutterLook {
    EndMill,
    Ball,
    Bull,
    Drill,
    Spot,
    Tap,
    Chamfer,
    FaceMill,
}

/// A cutter standing on its tip at `tip`, turned by `turn` radians: the fluted part, the shank,
/// as the tool's kind.
#[allow(clippy::too_many_arguments)]
pub fn cutter(s: &mut Scene, tip: V3, look: CutterLook, d: f32, corner: f32, flutes: u32, flute_len: f32, stick: f32, pitch: f32, turn: f32) {
    let r = d / 2.0;
    let z = flutes.max(1) as f32;
    let helix = match look {
        CutterLook::Drill => 30f32.to_radians(),
        CutterLook::Tap | CutterLook::Spot | CutterLook::Chamfer => 0.0,
        _ => 35f32.to_radians(),
    };
    // A groove a flute: the radius dips where the chip space is.
    let groove = move |t: f32, h: f32| {
        let twist = if r > 0.0 { h * helix.tan() / r } else { 0.0 };
        let ph = ((t + turn - twist) * z / std::f32::consts::TAU).rem_euclid(1.0);
        let depth = if look == CutterLook::Drill { 0.38 } else { 0.3 };
        // Cutting edge at 0, then the gullet.
        if ph < 0.55 { 1.0 - depth * (ph / 0.55 * std::f32::consts::PI).sin().powf(0.8) } else { 1.0 }
    };
    let coat = match look {
        CutterLook::Drill | CutterLook::Tap => mats::TIN,
        CutterLook::Spot => mats::HSS,
        _ => mats::CARBIDE,
    };
    let fl = flute_len.min(stick).max(r * 0.5);
    if look == CutterLook::FaceMill {
        // A body with inserts round its rim.
        let prof = [(r * 0.92, 0.0), (r, 3.0), (r, 14.0), (r * 0.7, 22.0), (r * 0.45, 30.0)];
        s.revolve(tip, [0.0, 0.0, 1.0], &prof, 48, mats::DARK_STEEL, None, None);
        for k in 0..flutes.max(3) {
            let a = std::f32::consts::TAU * k as f32 / flutes.max(3) as f32 + turn;
            let (c, sn) = (a.cos(), a.sin());
            let p = [tip[0] + c * (r - 3.0), tip[1] + sn * (r - 3.0), tip[2]];
            s.cuboid([p[0] - 3.5, p[1] - 3.5, p[2] - 0.5], [p[0] + 3.5, p[1] + 3.5, p[2] + 6.0], mats::TIN);
        }
        return;
    }
    // The tip's shape, then the flutes up to the flute length.
    let mut prof: Vec<(f32, f32)> = Vec::new();
    match look {
        CutterLook::Ball => {
            for k in 0..=8 {
                let a = std::f32::consts::FRAC_PI_2 * k as f32 / 8.0;
                prof.push((r * a.sin(), r - r * a.cos()));
            }
        }
        CutterLook::Bull => {
            let c = corner.min(r);
            prof.push((r - c, 0.0));
            for k in 1..=5 {
                let a = std::f32::consts::FRAC_PI_2 * k as f32 / 5.0;
                prof.push((r - c + c * a.sin(), c - c * a.cos()));
            }
        }
        CutterLook::Drill | CutterLook::Spot | CutterLook::Chamfer => {
            let half = if look == CutterLook::Drill { 59f32 } else { 45f32 }.to_radians();
            prof.push((0.0, 0.0));
            prof.push((r, r / half.tan()));
        }
        CutterLook::Tap => {
            prof.push((r * 0.7, 0.0));
            prof.push((r, pitch.max(0.5) * 2.0));
        }
        _ => {
            prof.push((r * 0.15, 0.0));
            prof.push((r * 0.97, 0.0));
            prof.push((r, 0.3));
        }
    }
    let z0 = prof.last().map_or(0.0, |p| p.1);
    let n = 24;
    for k in 1..=n {
        let h = z0 + (fl - z0).max(0.1) * k as f32 / n as f32;
        prof.push((r, h));
    }
    let tap_thread = move |t: f32, h: f32| {
        let p = pitch.max(0.3);
        let ph = ((h + t / std::f32::consts::TAU * p) / p).rem_euclid(1.0);
        1.0 - 0.08 * (1.0 - (ph * 2.0 - 1.0).abs())
    };
    let shape = move |t: f32, h: f32| {
        let g = groove(t, h);
        let g = if look == CutterLook::Tap { g.max(0.92) * tap_thread(t, h) } else { g };
        if h <= 0.01 { g.max(0.9) } else { g }
    };
    s.revolve(tip, [0.0, 0.0, 1.0], &prof, 64, coat, Some(&shape), None);
    // The shank: a little smaller, a chamfer up from the flutes.
    let shank = [(r * 0.94, fl), (r * 0.96, fl + 1.0), (r * 0.96, stick - 1.0), (r * 0.9, stick)];
    s.revolve(tip, [0.0, 0.0, 1.0], &shank, 36, if look == CutterLook::Drill { mats::TIN } else { mats::STEEL }, None, None);
}

/// A holder above a tool of diameter `d`, starting at `base` (where the tool goes in): a collet
/// nut, the body, the taper and its V flange; then the spindle nose and the head round it.
pub fn holder(s: &mut Scene, base: V3, d: f32, hd: f32, hl: f32, turn: f32) -> f32 {
    let nut = (d * 1.4 + 18.0).min(hd * 0.95).max(d + 8.0);
    let knurl = move |t: f32, _h: f32| 1.0 - 0.025 * ((t + turn) * 24.0).sin().abs();
    let nut_prof = [(d * 0.6 + 2.0, 0.0), (nut / 2.0 - 2.0, 0.0), (nut / 2.0, 2.0), (nut / 2.0, 18.0), (nut / 2.0 - 2.0, 20.0)];
    s.revolve(base, [0.0, 0.0, 1.0], &nut_prof, 48, mats::STEEL, Some(&knurl), None);
    let body_len = (hl - 40.0).max(15.0);
    let body = [(nut / 2.0 - 3.0, 20.0), (nut / 2.0 - 3.0, 22.0), (hd * 0.45, 20.0 + body_len * 0.4), (hd * 0.45, 20.0 + body_len)];
    s.revolve(base, [0.0, 0.0, 1.0], &body, 48, mats::STEEL, None, None);
    // The V flange.
    let fz = 20.0 + body_len;
    let fr = hd / 2.0 + 6.0;
    let flange = [(hd * 0.45, fz), (fr, fz + 2.0), (fr, fz + 5.0), (fr - 4.0, fz + 8.0), (fr, fz + 11.0), (fr, fz + 15.0), (hd * 0.42, fz + 16.0)];
    s.revolve(base, [0.0, 0.0, 1.0], &flange, 56, mats::DARK_STEEL, None, None);
    // The taper into the spindle (mostly hidden in it).
    let taper = [(hd * 0.42, fz + 16.0), (hd * 0.3, fz + 40.0)];
    s.revolve(base, [0.0, 0.0, 1.0], &taper, 40, mats::STEEL, None, None);
    fz + 16.0
}

/// The spindle nose from `z` up and the head housing round it, reaching back to `back_y`.
pub fn spindle_head(s: &mut Scene, at: V3, hd: f32, back_y: f32) {
    let nr = hd / 2.0 + 22.0;
    let nose = [(nr - 4.0, 0.0), (nr, 3.0), (nr, 28.0), (nr + 8.0, 30.0), (nr + 8.0, 70.0)];
    s.revolve(at, [0.0, 0.0, 1.0], &nose, 56, mats::DARK_STEEL, None, None);
    // Two drive keys on the nose face.
    for sx in [-1.0f32, 1.0] {
        let c = [at[0] + sx * (hd / 2.0 + 10.0), at[1], at[2]];
        s.cuboid([c[0] - 5.0, c[1] - 9.0, c[2] - 6.0], [c[0] + 5.0, c[1] + 9.0, c[2] + 1.0], mats::STEEL);
    }
    // The housing: a rounded block (a superellipse round the spindle) up and back to the column.
    let (hw, hdp) = (nr + 70.0, nr + 70.0);
    let z0 = at[2] + 70.0;
    let rows = [z0, z0 + 8.0, z0 + 320.0];
    let seg = 48;
    let mut pts = Vec::new();
    let mut ms = Vec::new();
    for (ri, z) in rows.iter().enumerate() {
        for k in 0..seg {
            let t = std::f32::consts::TAU * k as f32 / seg as f32;
            let (c, sn) = (t.cos(), t.sin());
            let e = 0.35f32;
            let x = hw * c.signum() * c.abs().powf(e);
            let mut y = hdp * sn.signum() * sn.abs().powf(e);
            if ri == 0 {
                y *= 0.94;
            }
            // The back runs on to the column.
            if y > 0.0 {
                y = y / hdp * (back_y - at[1]).max(hdp);
            }
            pts.push([at[0] + x * if ri == 0 { 0.94 } else { 1.0 }, at[1] + y, *z]);
            ms.push(if sn < -0.3 && ri > 0 { mats::PAINT_DARK } else { mats::PAINT });
        }
    }
    s.grid(&pts, &ms, rows.len(), seg, true);
    // Its underside.
    let c = [at[0], at[1], z0];
    for k in 0..seg {
        let (p, q) = (pts[k], pts[(k + 1) % seg]);
        s.flat(c, q, p, mats::PAINT_DARK);
    }
    // A coloured band and a lamp on the front.
    let fy = at[1] - hdp;
    s.cuboid([at[0] - hw * 0.8, fy - 1.0, z0 + 60.0], [at[0] + hw * 0.8, fy + 2.0, z0 + 70.0], mats::ACCENT);
}

/// A machine table from `lo` to `hi` (its top at `hi[2]`) with T-slots along X every `pitch`,
/// one of them with its middle at `slot_y`.
pub fn table(s: &mut Scene, lo: V3, hi: V3, pitch: f32, slot_y: f32) {
    let top = hi[2];
    let (y0, y1) = (lo[1], hi[1]);
    s.cuboid([lo[0], lo[1], lo[2]], [hi[0], hi[1], top - 18.0], mats::TABLE);
    let slot = 18.0f32;
    let pitch = pitch.max(slot * 2.0);
    // The first slot's middle at or after the table's front edge.
    let mut c = slot_y - ((slot_y - y0) / pitch).floor() * pitch;
    let mut y = y0;
    let mut k = 0;
    while y < y1 - 1e-3 && k < 60 {
        let land_end = (c - slot / 2.0).clamp(y, y1);
        if land_end > y {
            s.cuboid([lo[0], y, top - 18.0], [hi[0], land_end, top], mats::TABLE);
        }
        if land_end < y1 {
            // The slot: narrow at the top, wide below.
            s.cuboid([lo[0], land_end, top - 18.0], [hi[0], (land_end + slot).min(y1), top - 16.0], mats::IRON);
        }
        y = land_end + slot;
        c += pitch;
        k += 1;
    }
}

/// A box in plan from `a` to `b` (any direction), `hw` either side, from `z0` up to `z1`.
pub fn plan_box(s: &mut Scene, a: [f32; 2], b: [f32; 2], hw: f32, z0: f32, z1: f32, m: Mat) {
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let l = (dx * dx + dy * dy).sqrt();
    if !(l > 1e-4) {
        return;
    }
    let (ux, uy) = (dx / l, dy / l);
    let (nx, ny) = (-uy, ux);
    let p = |x: usize, y: usize, z: usize| {
        let t = if x == 0 { 0.0 } else { l };
        let w = if y == 0 { -hw } else { hw };
        [a[0] + ux * t + nx * w, a[1] + uy * t + ny * w, if z == 0 { z0 } else { z1 }]
    };
    for (q0, q1, q2, q3) in [
        (p(0, 0, 0), p(0, 1, 0), p(1, 1, 0), p(1, 0, 0)),
        (p(0, 0, 1), p(1, 0, 1), p(1, 1, 1), p(0, 1, 1)),
        (p(0, 0, 0), p(1, 0, 0), p(1, 0, 1), p(0, 0, 1)),
        (p(0, 1, 0), p(0, 1, 1), p(1, 1, 1), p(1, 1, 0)),
        (p(0, 0, 0), p(0, 0, 1), p(0, 1, 1), p(0, 1, 0)),
        (p(1, 0, 0), p(1, 1, 0), p(1, 1, 1), p(1, 0, 1)),
    ] {
        s.quad(q0, q1, q2, q3, m);
    }
}

/// A strap clamp as it stands: the strap from its nose on the stock's top (`top`) out over the
/// stud (in its T-slot, from the table at `tt`) to the step block under the heel, the nut and
/// washer on the strap.
pub fn clamp(s: &mut Scene, c: &solidcraft_engine::doc::cam_sim::Clamp, top: f32, tt: f32) {
    let at = |d: f64| {
        let p = c.nose + c.dir * d;
        [p.x as f32, p.y as f32]
    };
    let (stud, heel) = (c.stud as f32, c.heel as f32);
    // The strap, its nose slightly rounded down onto the stock, a slot for the stud.
    s.plan_strap(at(-4.0), at(f64::from(heel + 14.0)), top, mats::DARK_STEEL);
    // The step block under the heel, its steps facing the work.
    let hb = at(f64::from(heel + 12.0));
    plan_box(s, at(f64::from(heel - 12.0)), hb, 13.0, tt, top + 0.5, mats::IRON);
    // The stud from its T-nut in the slot up through the strap, the washer and nut on top.
    let sp = at(f64::from(stud));
    s.revolve(
        [sp[0], sp[1], tt - 14.0],
        [0.0, 0.0, 1.0],
        &[(7.0, 0.0), (7.0, 12.0), (5.0, 12.0), (5.0, top - tt + 42.0)],
        16,
        mats::STEEL,
        None,
        None,
    );
    s.revolve([sp[0], sp[1], top + 10.5], [0.0, 0.0, 1.0], &[(11.0, 0.0), (11.0, 2.5)], 20, mats::STEEL, None, None);
    s.revolve([sp[0], sp[1], top + 13.0], [0.0, 0.0, 1.0], &[(9.0, 0.0), (9.0, 10.0)], 6, mats::STEEL, None, None);
}

impl Scene {
    /// A clamp's strap: 22 wide, 10 thick, standing on `top` from `a` to `b`.
    fn plan_strap(&mut self, a: [f32; 2], b: [f32; 2], top: f32, m: Mat) {
        plan_box(self, a, b, 11.0, top + 0.5, top + 10.5, m);
    }
}

/// A machine vise round the stock: its base on the table at `tt`, the fixed jaw at `y0` and
/// the moving jaw at `y1` (their tops at `top`), the screw and handle out past the moving jaw.
#[allow(clippy::too_many_arguments)]
pub fn vise(s: &mut Scene, xc: f32, w: f32, y0: f32, y1: f32, top: f32, pb: f32, tt: f32) {
    let (xa, xb) = (xc - w / 2.0, xc + w / 2.0);
    let body = Mat::new(0.16, 0.30, 0.52, 0.35, 30.0);
    // As on the machine: the fixed jaw at the back (+Y, by the column), the moving jaw, its
    // screw and handle at the front, towards the operator.
    // The base and its bed, the slide the moving jaw runs on.
    s.cuboid([xa - 12.0, y0 - 150.0, tt], [xb + 12.0, y1 + 70.0, tt + 28.0], body);
    s.cuboid([xa + 10.0, y0 - 140.0, tt + 28.0], [xb - 10.0, y1 + 40.0, pb], mats::STEEL);
    // The fixed jaw body (back) and the moving one (front), with hardened jaw plates facing the stock.
    s.cuboid([xa, y1 + 8.0, tt + 28.0], [xb, y1 + 70.0, top], body);
    s.cuboid([xa, y1, pb], [xb, y1 + 8.0, top], mats::STEEL);
    s.cuboid([xa, y0 - 70.0, pb], [xb, y0 - 8.0, top], body);
    s.cuboid([xa, y0 - 8.0, pb], [xb, y0, top], mats::STEEL);
    // The screw and its handle, out of the front.
    let zc = (tt + 28.0 + top) / 2.0;
    s.revolve([xc, y0 - 160.0, zc], [0.0, 1.0, 0.0], &[(9.0, 0.0), (9.0, 90.0)], 20, mats::STEEL, None, None);
    s.revolve([xc, y0 - 182.0, zc], [0.0, 1.0, 0.0], &[(16.0, 0.0), (16.0, 22.0)], 6, mats::STEEL, None, None);
    s.revolve([xc - 70.0, y0 - 171.0, zc], [1.0, 0.0, 0.0], &[(6.0, 0.0), (6.0, 140.0)], 16, mats::STEEL, None, None);
}

/// A three-jaw chuck facing +X at `x` (the axis is the X axis), turned by `turn`, its jaws
/// gripping a bar of radius `grip`.
pub fn chuck(s: &mut Scene, x: f32, r: f32, grip: f32, turn: f32) {
    let body = [(0.0, -110.0), (r, -110.0), (r, -15.0), (r - 6.0, 0.0), (r * 0.3, 0.0)];
    s.revolve([x, 0.0, 0.0], [1.0, 0.0, 0.0], &body, 64, mats::DARK_STEEL, None, None);
    for k in 0..3 {
        let a = turn + std::f32::consts::TAU * k as f32 / 3.0;
        let (c, sn) = (a.cos(), a.sin());
        // A stepped jaw: three steps out from the bar.
        for (st, (r0, r1, l)) in [(grip, grip + 14.0, 28.0), (grip + 14.0, grip + 26.0, 20.0), (grip + 26.0, r - 4.0, 12.0)].iter().enumerate() {
            let w = 9.0f32;
            let p = |rr: f32, along: f32, side: f32| [x + along, c * rr - sn * side, sn * rr + c * side];
            let (a0, a1) = (0.0f32, *l);
            let corners =
                [p(*r0, a0, -w), p(*r1, a0, -w), p(*r1, a0, w), p(*r0, a0, w), p(*r0, a1, -w), p(*r1, a1, -w), p(*r1, a1, w), p(*r0, a1, w)];
            let m = if st == 0 { mats::STEEL } else { mats::DARK_STEEL };
            let q = |s: &mut Scene, i: [usize; 4]| s.quad(corners[i[0]], corners[i[1]], corners[i[2]], corners[i[3]], m);
            q(s, [0, 1, 2, 3]);
            q(s, [4, 7, 6, 5]);
            q(s, [0, 4, 5, 1]);
            q(s, [3, 2, 6, 7]);
            q(s, [1, 5, 6, 2]);
            q(s, [0, 3, 7, 4]);
        }
    }
}

/// A lathe tool: a rhombic insert with its nose at `tip`, its holder up the +Y side and the
/// turret disc behind.
pub fn turning_tool(s: &mut Scene, tip: V3) {
    let (x, y, z) = (tip[0], tip[1], tip[2]);
    // An 80° rhombus, its nose at the tip and its sides running up from it.
    let l = 12.0f32;
    let (e1, e2) = (50f32.to_radians(), 130f32.to_radians());
    let p = [x, y];
    let q1 = [p[0] + e1.cos() * l, p[1] + e1.sin() * l];
    let q2 = [p[0] + e2.cos() * l, p[1] + e2.sin() * l];
    let q3 = [q1[0] + e2.cos() * l, q1[1] + e2.sin() * l];
    for (zz, m) in [(z - 2.4, mats::INSERT), (z + 2.4, mats::INSERT)] {
        s.quad([p[0], p[1], zz], [q1[0], q1[1], zz], [q3[0], q3[1], zz], [q2[0], q2[1], zz], m);
    }
    for (u, v) in [(p, q1), (q1, q3), (q3, q2), (q2, p)] {
        s.quad([u[0], u[1], z - 2.4], [v[0], v[1], z - 2.4], [v[0], v[1], z + 2.4], [u[0], u[1], z + 2.4], mats::TIN);
    }
    // The shank holding it, and the turret.
    s.cuboid([x + 4.0, y + 8.0, z - 10.0], [x + 24.0, y + 110.0, z + 10.0], mats::DARK_STEEL);
    let disc = [(0.0, -40.0), (150.0, -40.0), (150.0, 40.0), (0.0, 40.0)];
    s.revolve([x + 14.0, y + 260.0, z], [0.0, 0.0, 1.0], &disc, 12, mats::PAINT, None, None);
}
