//! A flat sheet part being cut: its holes pierced, then the part itself blanked out of the strip,
//! as a progressive die does it. Everything shown (punches, die, strip, slugs) is made from the
//! part's own outline; the forces and clearances are the usual workshop figures ([`crate::mold`]).

use std::collections::HashMap;

use solidcraft_geom::{Loop2, Mesh, Region2, Seg2, Vec2, Vec3};

use crate::mold::{self, SheetMaterial};
use crate::sheet_forming::{Shown, stitched};
use crate::{Mat, apply_point, apply_vector};

/// What a corner of a [`prism`] is on, as its value.
pub const OUTSIDE: f32 = 0.0;
/// Where a tool is cut open to look inside.
pub const SECTION: f32 = 1.0;
/// A cut edge: the bright band the punch sheared, and the rough one that broke.
pub const SHEARED: f32 = 2.0;
pub const BROKEN: f32 = 3.0;

/// A right-handed frame at `o`.
pub(crate) fn frame(o: Vec3, x: Vec3, y: Vec3, z: Vec3) -> Mat {
    [[x.x, x.y, x.z, 0.0], [y.x, y.y, y.z, 0.0], [z.x, z.y, z.z, 0.0], [o.x, o.y, o.z, 1.0]]
}

fn signed_area(l: &[Vec2]) -> f64 {
    (0..l.len()).map(|i| (l[i], l[(i + 1) % l.len()])).map(|(a, b)| a.x * b.y - a.y * b.x).sum::<f64>() / 2.0
}

fn turned(l: &[Vec2], left: bool) -> Vec<Vec2> {
    let mut l = l.to_vec();
    if (signed_area(&l) > 0.0) != left {
        l.reverse();
    }
    l
}

/// Where a line `y = at` runs inside the loops.
fn inside_at(loops: &[Vec<Vec2>], at: f64) -> Vec<(f64, f64)> {
    let mut xs: Vec<f64> = Vec::new();
    for l in loops {
        for i in 0..l.len() {
            let (a, b) = (l[i], l[(i + 1) % l.len()]);
            if (a.y > at) != (b.y > at) {
                xs.push(a.x + (b.x - a.x) * (at - a.y) / (b.y - a.y));
            }
        }
    }
    xs.sort_by(f64::total_cmp);
    xs.chunks_exact(2).map(|c| (c[0], c[1])).collect()
}

/// How a prism's sides are marked, and whether its front is cut off.
#[derive(Clone, Copy, Default)]
pub(crate) struct Sides {
    /// Its sides are cut edges: this much of them from the top is sheared, the rest broken.
    pub sheared: Option<f64>,
    /// Only what lies beyond `y` = this is kept, the cut closed.
    pub open: Option<f64>,
}

/// A solid of outline `loops` (the first the outside, the others holes) from `z0` up to `z1`, put
/// by `at` (a rigid placement).
pub(crate) fn prism(loops: &[Vec<Vec2>], z0: f64, z1: f64, sides: Sides, at: &Mat, out: &mut Shown) {
    let loops: Vec<Vec<Vec2>> = loops.iter().filter(|l| l.len() > 2).enumerate().map(|(i, l)| turned(l, i == 0)).collect();
    let Some((outer, holes)) = loops.split_first() else { return };
    let line = |l: &Vec<Vec2>| Loop2 { segs: (0..l.len()).map(|i| Seg2::Line { a: l[i], b: l[(i + 1) % l.len()] }).collect() };
    let region = Region2 { outer: line(outer), holes: holes.iter().map(line).collect() };
    let mut face = |points: &[(Vec3, Vec3)], value: f32| {
        let base = out.positions.len() as u32;
        for (p, n) in points {
            out.positions.push(apply_point(at, *p));
            out.normals.push(apply_vector(at, *n));
            out.values.push(value);
        }
        // Points go round the face; turned to agree with its normal.
        for i in 1..points.len().saturating_sub(1) {
            let (a, b, c) = (points[0], points[i], points[i + 1]);
            let up = (b.0 - a.0).cross(c.0 - a.0).dot(a.1) >= 0.0;
            let (i, j) = if up { (i as u32, i as u32 + 1) } else { (i as u32 + 1, i as u32) };
            out.triangles.push([base, base + i, base + j]);
        }
    };
    let keep = sides.open.unwrap_or(f64::NEG_INFINITY);
    for t in region.triangulate(0.05) {
        // The part of the triangle beyond the cut.
        let mut poly: Vec<Vec2> = Vec::new();
        for i in 0..3 {
            let (a, b) = (t[i], t[(i + 1) % 3]);
            if a.y >= keep {
                poly.push(a);
            }
            if (a.y >= keep) != (b.y >= keep) {
                poly.push(a + (b - a) * ((keep - a.y) / (b.y - a.y)));
            }
        }
        if poly.len() > 2 {
            for (z, n) in [(z0, -Vec3::Z), (z1, Vec3::Z)] {
                let points: Vec<_> = poly.iter().map(|p| (Vec3::new(p.x, p.y, z), n)).collect();
                face(&points, OUTSIDE);
            }
        }
    }
    for l in &loops {
        let n = l.len();
        let normal = |i: usize| {
            let d = l[(i + 1) % n] - l[i % n];
            Vec3::new(d.y, -d.x, 0.0).normalized().unwrap_or(Vec3::X)
        };
        for i in 0..n {
            let (a, b, m) = (l[i], l[(i + 1) % n], normal(i));
            let smooth = |o: Vec3| if o.dot(m) > 0.85 { (o + m).normalized().unwrap_or(m) } else { m };
            let (mut a, na) = (a, smooth(normal(i + n - 1)));
            let (mut b, nb) = (b, smooth(normal(i + 1)));
            if a.y < keep && b.y < keep {
                continue;
            }
            let cut = |p: Vec2, q: Vec2| p + (q - p) * ((keep - p.y) / (q.y - p.y));
            if a.y < keep {
                a = cut(a, b);
            } else if b.y < keep {
                b = cut(b, a);
            }
            let bands = match sides.sheared {
                Some(s) => vec![(z1 - s.clamp(0.0, z1 - z0), z1, SHEARED), (z0, z1 - s.clamp(0.0, z1 - z0), BROKEN)],
                None => vec![(z0, z1, OUTSIDE)],
            };
            for (lo, hi, v) in bands {
                let p = |q: Vec2, z: f64| Vec3::new(q.x, q.y, z);
                face(&[(p(a, lo), na), (p(b, lo), nb), (p(b, hi), nb), (p(a, hi), na)], v);
            }
        }
    }
    if keep.is_finite() {
        for (x0, x1) in inside_at(&loops, keep) {
            let p = |x: f64, z: f64| (Vec3::new(x, keep, z), -Vec3::Y);
            face(&[p(x0, z0), p(x1, z0), p(x1, z1), p(x0, z1)], SECTION);
        }
    }
}

/// The far half (`y` over 0) of a solid of outline `loops` from `z0` to `z1`, placed by `at`.
pub fn half_prism(loops: &[Vec<Vec2>], z0: f64, z1: f64, at: &Mat, out: &mut Shown) {
    prism(loops, z0, z1, Sides { sheared: None, open: Some(0.0) }, at, out);
}

/// What cutting the part comes to.
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct Cut {
    pub thickness: f64,
    /// The part's own size (mm), as it lies in the strip.
    pub size: [f64; 2],
    pub holes: usize,
    /// The length cut (mm) and the force (kN) of piercing and of blanking.
    pub pierce_length: f64,
    pub blank_length: f64,
    pub pierce_force: f64,
    pub blank_force: f64,
    pub strip_force: f64,
    /// Between punch and die, each side (mm).
    pub clearance: f64,
    /// The strip: its width, how far it moves on each stroke (mm), and how much of it becomes part (%).
    pub strip: f64,
    pub pitch: f64,
    pub used: f64,
    /// The narrowest hole, and the least steel left between two cuts (mm; 0 without holes).
    pub narrowest: f64,
    pub web: f64,
    /// 0 good, 1 near a limit, 2 past it; and why.
    pub risk: u8,
    pub why: String,
}

/// The pieces at a moment, in the part's own coordinates.
#[derive(Default)]
pub struct Scene {
    pub strip: Shown,
    pub part: Shown,
    pub slugs: Shown,
    pub punches: Shown,
    pub die: Shown,
    pub stripper: Shown,
    /// How far through the sheet the punch is (0 to 1) and which station works: 0 piercing, 1 blanking.
    pub through: f64,
    pub station: usize,
    /// The part is where it belongs.
    pub landed: bool,
}

/// A flat part, able to show itself at any moment of its cutting.
pub struct Cutting {
    /// The outline and the holes round `middle`, in the sheet's plane.
    loops: Vec<Vec<Vec2>>,
    /// The part's underside in the middle, and the plane's axes: across, away from the viewer, up.
    at: Mat,
    /// How far the strip is over where the part lands.
    drop: f64,
    die: f64,
    open: f64,
    size: Vec2,
    pub cut: Cut,
}

/// The parts of a stroke: the punch reaches the sheet, is through, starts up, is up.
const TOUCH: f64 = 0.35;
const THROUGH: f64 = 0.5;
const UP: f64 = 0.62;
const CLEAR: f64 = 0.85;
/// How fast things fall in the picture (mm/s²): slow enough to be seen.
const FALL: f64 = 700.0;

fn smooth(t: f64) -> f64 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn far(a: &[Vec2], b: &[Vec2]) -> f64 {
    let near = |p: Vec2, l: &[Vec2]| {
        (0..l.len()).map(|i| (l[i], l[(i + 1) % l.len()])).fold(f64::INFINITY, |m, (a, b)| {
            let d = b - a;
            let f = ((p - a).dot(d) / d.dot(d).max(1e-12)).clamp(0.0, 1.0);
            m.min((a + d * f - p).len())
        })
    };
    a.iter().map(|p| near(*p, b)).chain(b.iter().map(|p| near(*p, a))).fold(f64::INFINITY, f64::min)
}

impl Cutting {
    /// `up`: the side the punches come from, `back`: away from who looks, both in the part's own
    /// coordinates (only which side of the sheet and which way round matter).
    pub fn new(mesh: &Mesh, up: Vec3, back: Vec3, material: &SheetMaterial) -> Result<Cutting, String> {
        let tris: Vec<[Vec3; 3]> = mesh.triangles.iter().filter_map(|t| mesh.tri(t)).collect();
        let area = |t: &[Vec3; 3]| (t[1] - t[0]).cross(t[2] - t[0]) * 0.5;
        // The sheet's own two sides hold most of its surface.
        let mut ways: Vec<(Vec3, f64)> = Vec::new();
        for t in &tris {
            let a = area(t);
            let Some(n) = a.normalized() else { continue };
            if let Some(w) = ways.iter_mut().find(|w| w.0.dot(n).abs() > 0.99999) {
                w.1 += a.len();
            } else if ways.len() < 400 {
                ways.push((n, a.len()));
            }
        }
        let total: f64 = tris.iter().map(|t| area(t).len()).sum();
        let (mut n, _) = ways.into_iter().max_by(|a, b| a.1.total_cmp(&b.1)).ok_or("the part has no surface")?;
        if n.dot(up) < 0.0 {
            n = -n;
        }
        let (lo, hi) = mesh.positions.iter().map(|p| p.dot(n)).fold((f64::INFINITY, f64::NEG_INFINITY), |m, d| (m.0.min(d), m.1.max(d)));
        let t = hi - lo;
        let eps = 1e-3 * t + 1e-4;
        let top: Vec<[Vec3; 3]> = tris.iter().filter(|q| q.iter().all(|p| hi - p.dot(n) < eps)).copied().collect();
        let top: Vec<[Vec3; 3]> = stitched(&top).into_iter().map(|t| t.0).collect();
        let face: f64 = top.iter().map(|t| area(t).len()).sum();
        if !(t > 0.01 && t <= 50.0) || t > 0.35 * face.sqrt() {
            return Err("the part is not a flat sheet: pick a flat plate, cut before it is bent or drawn".into());
        }
        // Everything between the two sides stands square to them.
        let level = |t: &[Vec3; 3]| t.iter().all(|p| hi - p.dot(n) < eps) || t.iter().all(|p| p.dot(n) - lo < eps);
        let slanted: f64 = tris.iter().filter(|t| !level(t)).map(|t| area(t)).filter(|a| a.normalized().is_some_and(|m| m.dot(n).abs() > 0.05)).map(Vec3::len).sum();
        if slanted > 0.03 * total {
            return Err("the part is not a flat sheet: pick a flat plate, cut before it is bent or drawn".into());
        }
        // The sides of the top no two triangles share run round the outline and the holes.
        let y = (back - n * back.dot(n)).normalized().unwrap_or_else(|| n.any_perp());
        let x = y.cross(n);
        let key = |p: Vec3| [p.dot(x), p.dot(y)].map(|v| (v * 1024.0).round() as i64);
        let mut sides: HashMap<([i64; 2], [i64; 2]), (Vec3, Vec3)> = HashMap::new();
        for t in &top {
            for i in 0..3 {
                let (a, b) = (t[i], t[(i + 1) % 3]);
                if sides.remove(&(key(b), key(a))).is_none() {
                    sides.insert((key(a), key(b)), (a, b));
                }
            }
        }
        let mut next: HashMap<[i64; 2], Vec<([i64; 2], Vec3)>> = HashMap::new();
        for ((a, b), (p, _)) in &sides {
            next.entry(*a).or_default().push((*b, *p));
        }
        let mut loops: Vec<Vec<Vec2>> = Vec::new();
        while let Some(first) = next.keys().min().copied() {
            let (mut l, mut now) = (Vec::new(), first);
            while let Some(mut list) = next.remove(&now) {
                let Some((to, p)) = list.pop() else { break };
                if !list.is_empty() {
                    next.insert(now, list);
                }
                l.push(Vec2::new(p.dot(x), p.dot(y)));
                now = to;
                if now == first || l.len() > 100_000 {
                    break;
                }
            }
            if l.len() > 2 && signed_area(&l).abs() > 1e-4 {
                loops.push(l);
            }
        }
        loops.sort_by(|a, b| signed_area(b).abs().total_cmp(&signed_area(a).abs()));
        if loops.is_empty() || loops.len() > 400 || loops.iter().map(Vec::len).sum::<usize>() > 12_000 {
            return Err("the part's outline could not be read, or has too many holes to show".into());
        }
        let bounds = |l: &[Vec2]| {
            l.iter().fold((Vec2::new(f64::INFINITY, f64::INFINITY), Vec2::new(f64::NEG_INFINITY, f64::NEG_INFINITY)), |m, p| {
                (Vec2::new(m.0.x.min(p.x), m.0.y.min(p.y)), Vec2::new(m.1.x.max(p.x), m.1.y.max(p.y)))
            })
        };
        let (min, max) = bounds(&loops[0]);
        let middle = (min + max) * 0.5;
        let size = max - min;
        for p in loops.iter_mut().flatten() {
            *p = *p - middle;
        }
        // Cut open through the middle of the biggest hole, so its slug is seen in the die.
        let open = loops.get(1).map_or(0.0, |l| {
            let (a, b) = bounds(l);
            (a.y + b.y) * 0.5
        });
        let round = |l: &[Vec2]| (0..l.len()).map(|i| (l[(i + 1) % l.len()] - l[i]).len()).sum::<f64>();
        let holes = &loops[1..];
        let (pierce, blank) = (holes.iter().map(|l| round(l)).sum::<f64>(), round(&loops[0]));
        let force = |l: f64| if l > 0.0 { mold::blanking(l, t, material, 1.0).ok().and_then(|c| c.value("Cutting force")).unwrap_or(0.0) } else { 0.0 };
        let bridge = (1.2 * t).max(1.5) + 0.01 * size.x.max(size.y);
        let (strip, pitch) = (size.y + 2.0 * bridge, size.x + bridge);
        let net = signed_area(&loops[0]).abs() - holes.iter().map(|l| signed_area(l).abs()).sum::<f64>();
        let line = |l: &Vec<Vec2>| Loop2 { segs: (0..l.len()).map(|i| Seg2::Line { a: l[i], b: l[(i + 1) % l.len()] }).collect() };
        let narrowest = holes.iter().map(|l| 2.0 * line(l).inradius(0.05)).fold(f64::INFINITY, f64::min);
        let mut web = f64::INFINITY;
        if loops.iter().map(Vec::len).sum::<usize>() < 3000 {
            for (i, a) in loops.iter().enumerate() {
                for b in &loops[i + 1..] {
                    web = web.min(far(a, b));
                }
            }
        }
        let hard = if material.shear > 400.0 { 1.5 } else { 1.0 };
        let (risk, why) = if narrowest < hard * t {
            (2, "A hole narrower than the sheet is thick: its punch may break (estimate)")
        } else if web < t {
            (2, "Too little steel between two cuts: it tears or twists (estimate)")
        } else if web < 1.5 * t || narrowest < 1.3 * hard * t {
            (1, "Close to the limit for this thickness (estimate)")
        } else {
            (0, "Cuts well (estimate)")
        };
        let known = |v: f64| if v.is_finite() { v } else { 0.0 };
        let cut = Cut {
            thickness: t,
            size: [size.x, size.y],
            holes: holes.len(),
            pierce_length: pierce,
            blank_length: blank,
            pierce_force: force(pierce),
            blank_force: force(blank),
            strip_force: 0.1 * (force(pierce) + force(blank)),
            clearance: material.clearance_pct / 100.0 * t,
            strip,
            pitch,
            used: 100.0 * net / (strip * pitch),
            narrowest: known(narrowest),
            web: known(web),
            risk,
            why: why.into(),
        };
        let die = (6.0 * t).max(0.16 * size.x.min(size.y)).clamp(12.0, 60.0);
        let at = frame(x * middle.x + y * middle.y + n * lo, x, y, n);
        Ok(Cutting { loops, at, drop: die + 2.0 * t + 0.35 * size.x.min(size.y).max(30.0), die, open, size, cut })
    }

    /// Whether there is anything to pierce before the part is blanked.
    pub fn pierces(&self) -> bool {
        self.loops.len() > 1
    }

    /// `station`: 0 piercing the holes, 1 blanking the part. `q` is how far through that stroke it
    /// is (0 to 1), which takes `time` seconds; `after`: seconds since the last one ended.
    pub fn at(&self, station: usize, q: f64, time: f64, after: f64) -> Scene {
        let mut s = Scene { station, ..Default::default() };
        let c = &self.cut;
        let (t, h) = (c.thickness, self.drop);
        let q = if q.is_finite() { q.clamp(0.0, 1.0) } else { 1.0 };
        let raise = 10.0 * t + 14.0;
        // The tip of the punch over the top of the sheet.
        let deep = t + 0.8;
        let tip = if q < TOUCH {
            raise * (1.0 - smooth(q / TOUCH))
        } else if q < THROUGH {
            -deep * ((q - TOUCH) / (THROUGH - TOUCH))
        } else if q < UP {
            -deep
        } else {
            -deep + (raise + deep) * smooth((q - UP) / (CLEAR - UP))
        };
        s.through = if q < TOUCH { 0.0 } else { ((q - TOUCH) / (THROUGH - TOUCH)).min(1.0) };
        // The dies and what is left of the strip go up and away when the job is done.
        let gone = smooth((after - 0.9) / 1.2);
        let here = |x: f64, z: f64| {
            let mut m = self.at;
            let p = apply_point(&self.at, Vec3::new(x, 0.0, z));
            m[3] = [p.x, p.y, p.z, 1.0];
            m
        };
        let away = gone * (h + 0.8 * self.size.x.max(self.size.y) + 40.0);
        let pierced = self.pierces();
        // The part is blanked over where it belongs, its holes pierced one step of the strip before.
        let before = -c.pitch;
        // The strip moves on while the punches are up.
        let feed = if station == 0 { before } else if pierced { before * (1.0 - smooth(q / (0.7 * TOUCH))) } else { 0.0 };
        let cut_through = |now: usize| station > now || (station == now && s.through >= 1.0);
        let fallen = |now: usize| if station == now { ((q - THROUGH) * time + after).max(0.0) } else { (1.0 - THROUGH) * time + q * time + after };
        // What the punch has not cut through yet it only pushes in a little.
        let pushed = |now: usize| -> f64 {
            if station != now || s.through <= 0.0 { 0.0 } else { deep * s.through }
        };
        let edge = Sides { sheared: Some(t / 3.0), open: None };
        let plain = Sides::default();
        let half = Vec2::new(c.pitch * 0.5, c.strip * 0.5);
        let rect = |x0: f64, x1: f64, y: f64| vec![Vec2::new(x0, -y), Vec2::new(x1, -y), Vec2::new(x1, y), Vec2::new(x0, y)];
        let shift = |l: &[Vec2], by: f64| -> Vec<Vec2> { l.iter().map(|p| *p + Vec2::new(by, 0.0)).collect() };
        let holes = &self.loops[1..];
        let sheared = [cut_through(0), cut_through(1)];
        // The strip, with whatever has been cut out of it.
        if gone < 1.0 {
            let mut loops = vec![rect(-half.x - 0.12 * c.pitch, half.x + 0.12 * c.pitch, half.y)];
            if sheared[1] || station == 1 && s.through > 0.0 {
                loops.push(self.loops[0].clone());
            } else {
                loops.extend(holes.iter().cloned());
            }
            prism(&loops, h, h + t, edge, &here(feed, away), &mut s.strip);
        }
        // The part: one with the strip until the punch pushes it out, then it falls to its place.
        let blanking = station == 1 && s.through > 0.0;
        if blanking {
            let down = if sheared[1] { deep + 0.5 * FALL * fallen(1).powi(2) } else { pushed(1) };
            s.landed = down >= h;
            prism(&self.loops, h, h + t, edge, &here(0.0, -down.min(h)), &mut s.part);
        }
        // The slugs, pushed out below their punches and falling clear.
        for l in holes.iter().filter(|_| pierced) {
            let down = if sheared[0] { deep + 0.5 * FALL * fallen(0).powi(2) } else { pushed(0) };
            if down < h + 1.2 * self.die + 60.0 {
                prism(std::slice::from_ref(l), h, h + t, edge, &here(if sheared[0] { before } else { feed }, -down), &mut s.slugs);
            }
        }
        if gone < 1.0 {
            // A hair smaller than what they cut, so the two walls are not drawn on top of each other.
            let slim = |l: &[Vec2]| -> Vec<Vec2> {
                let m = l.iter().fold(Vec2::new(0.0, 0.0), |a, p| a + *p) * (1.0 / l.len().max(1) as f64);
                l.iter().map(|p| m + (*p - m) * 0.992).collect()
            };
            let top = h + t + raise + 2.2 * self.die + 6.0;
            let m = here(0.0, away);
            let z = h + t + tip;
            if pierced {
                for l in holes {
                    prism(&[shift(&slim(l), before)], z, top + tip - raise, plain, &m, &mut s.punches);
                }
            }
            prism(&[slim(&self.loops[0])], z, top + tip - raise, plain, &m, &mut s.punches);
            // The die under both stations and the plate that holds the strip down, cut open in front.
            let (x0, x1) = (if pierced { before - half.x } else { -half.x } - 0.15 * c.pitch, half.x + 0.15 * c.pitch);
            let y = half.y + 0.08 * c.strip + 4.0;
            let mut plate = vec![rect(x0, x1, y), self.loops[0].clone()];
            plate.extend(holes.iter().map(|l| shift(l, before)));
            let open = Sides { sheared: None, open: Some(self.open) };
            prism(&plate, h - self.die, h - 0.02, open, &m, &mut s.die);
            // It lifts off the strip as the punches go up.
            let off = (tip - 0.3 * raise).max(0.0) * 0.5;
            let base = h + t + 0.02 + off;
            prism(&plate, base, base + 0.35 * self.die, open, &m, &mut s.stripper);
        }
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mold::sheet_material;

    fn plate(t: f64) -> Mesh {
        let sq = |a: f64, b: f64, c: f64, d: f64| vec![Vec2::new(a, b), Vec2::new(c, b), Vec2::new(c, d), Vec2::new(a, d)];
        let mut out = Shown::default();
        prism(&[sq(0.0, 0.0, 100.0, 60.0), sq(20.0, 20.0, 40.0, 40.0), sq(70.0, 25.0, 80.0, 35.0)], 0.0, t, Sides::default(), &crate::IDENTITY, &mut out);
        Mesh { positions: out.positions, normals: out.normals, triangles: out.triangles, ..Default::default() }
    }

    fn volume(s: &Shown) -> f64 {
        s.triangles.iter().map(|t| t.map(|i| s.positions[i as usize])).map(|t| t[0].dot(t[1].cross(t[2])) / 6.0).sum()
    }

    /// The numbers of a 100 × 60 plate with two square holes are its own lengths and areas.
    #[test]
    fn a_plate_is_pierced_and_blanked() {
        let c = Cutting::new(&plate(2.0), Vec3::Z, Vec3::Y, sheet_material("spcc").unwrap()).unwrap();
        assert_eq!(c.cut.holes, 2);
        assert!((c.cut.pierce_length - 120.0).abs() < 1e-6 && (c.cut.blank_length - 320.0).abs() < 1e-6);
        assert!((c.cut.blank_force - 320.0 * 2.0 * 270.0 / 1000.0).abs() < 0.01, "{}", c.cut.blank_force);
        assert!((c.cut.web - 20.0).abs() < 0.01 && (c.cut.narrowest - 10.0).abs() < 0.1, "{:?}", c.cut);
        assert_eq!(c.cut.risk, 0);
        // Nothing is lost: strip, part and slugs always add up to the strip there was.
        let whole = volume(&c.at(0, 0.0, 2.0, 0.0).strip) + volume(&c.at(0, 0.0, 2.0, 0.0).slugs);
        let end = c.at(0, 0.55, 2.0, 0.0);
        assert!((volume(&end.strip) + volume(&end.slugs) - whole).abs() < 1.0);
        let blanked = c.at(1, 0.55, 2.0, 0.0);
        assert!((volume(&blanked.strip) + volume(&blanked.part) + 1000.0 - whole).abs() < 1.0);
        // The part ends exactly where it belongs, the dies gone.
        let done = c.at(1, 1.0, 2.0, 5.0);
        let z = done.part.positions.iter().map(|p| p.z).fold(f64::INFINITY, f64::min);
        assert!(z.abs() < 1e-9 && done.landed && done.die.triangles.is_empty() && done.strip.triangles.is_empty());
        assert!((volume(&done.part) - 2.0 * (6000.0 - 500.0)).abs() < 1e-6);
    }

    #[test]
    fn thin_holes_are_flagged_and_a_block_refused() {
        let c = Cutting::new(&plate(12.0), Vec3::Z, Vec3::Y, sheet_material("spcc").unwrap()).unwrap();
        assert_eq!(c.cut.risk, 2);
        let e = Cutting::new(&plate(60.0), Vec3::Z, Vec3::Y, sheet_material("spcc").unwrap()).err().unwrap();
        assert!(e.contains("not a flat sheet"), "{e}");
    }

    /// Cut open, a prism is half of itself and closed.
    #[test]
    fn a_die_is_cut_open_and_closed() {
        let sq = |r: f64| vec![Vec2::new(-r, -r), Vec2::new(r, -r), Vec2::new(r, r), Vec2::new(-r, r)];
        let mut s = Shown::default();
        prism(&[sq(10.0), sq(4.0)], 0.0, 5.0, Sides { sheared: None, open: Some(0.0) }, &crate::IDENTITY, &mut s);
        assert!((volume(&s) - 5.0 * (400.0 - 64.0) / 2.0).abs() < 1e-9, "{}", volume(&s));
        assert!(s.values.contains(&SECTION));
    }
}
