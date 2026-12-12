//! 3-axis milling of a 3D model's surfaces: the model as a height map seen from above (its top
//! at Z0), the height the tool's tip can go down to at each place without cutting into it (for
//! a ball, flat or bull nose end mill), and from that the roughing (level by level, leaving a
//! little on) and finishing (parallel passes following the surface) tool paths.

use solidcraft_geom::Vec2;

use crate::cam2d::{CamKind, CamOp, Move};
use crate::cam_sim::Cutter;

/// The model seen from above: the height of its top surface in each cell (the model's top is
/// 0, so heights are 0 or below; `None` where there is no model).
#[derive(Clone, Debug, PartialEq)]
pub struct SurfaceMap {
    pub lo: Vec2,
    pub cell: f64,
    pub nx: usize,
    pub ny: usize,
    pub z: Vec<Option<f32>>,
    /// The model's lowest point (the floor the tool can go to round it).
    pub floor: f64,
    /// The model's exact size seen from above (the cells reach a little past it).
    pub size: Vec2,
}

/// Most cells of a map.
pub const MAX_MAP_CELLS: usize = 1_500_000;

impl SurfaceMap {
    /// A map of triangles (world points): `top` is the model's highest Z (it becomes Z0), cells as
    /// fine as `cell` allows within the size limit.
    pub fn from_triangles(tris: &[[[f64; 3]; 3]], cell: f64) -> Option<SurfaceMap> {
        let (mut lo, mut hi) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
        for t in tris {
            for p in t {
                for k in 0..3 {
                    lo[k] = lo[k].min(p[k]);
                    hi[k] = hi[k].max(p[k]);
                }
            }
        }
        if !lo.iter().chain(hi.iter()).all(|v| v.is_finite()) || hi[0] - lo[0] < 1e-6 || hi[1] - lo[1] < 1e-6 {
            return None;
        }
        let (w, h) = (hi[0] - lo[0], hi[1] - lo[1]);
        let cell = cell.max((w * h / MAX_MAP_CELLS as f64).sqrt()).max(0.01);
        let nx = (w / cell).ceil() as usize + 1;
        let ny = (h / cell).ceil() as usize + 1;
        let top = hi[2];
        let mut z: Vec<Option<f32>> = vec![None; nx * ny];
        for t in tris {
            // Each cell centre under the triangle: the triangle's height there.
            let (a, b, c) = (t[0], t[1], t[2]);
            let d = (b[1] - c[1]) * (a[0] - c[0]) + (c[0] - b[0]) * (a[1] - c[1]);
            if d.abs() < 1e-14 {
                continue;
            }
            let i0 = (((a[0].min(b[0]).min(c[0]) - lo[0]) / cell).floor().max(0.0)) as usize;
            let i1 = ((((a[0].max(b[0]).max(c[0]) - lo[0]) / cell).ceil()).max(0.0) as usize).min(nx - 1);
            let j0 = (((a[1].min(b[1]).min(c[1]) - lo[1]) / cell).floor().max(0.0)) as usize;
            let j1 = ((((a[1].max(b[1]).max(c[1]) - lo[1]) / cell).ceil()).max(0.0) as usize).min(ny - 1);
            for j in j0..=j1 {
                for i in i0..=i1 {
                    let (x, y) = (lo[0] + i as f64 * cell, lo[1] + j as f64 * cell);
                    let w0 = ((b[1] - c[1]) * (x - c[0]) + (c[0] - b[0]) * (y - c[1])) / d;
                    let w1 = ((c[1] - a[1]) * (x - c[0]) + (a[0] - c[0]) * (y - c[1])) / d;
                    let w2 = 1.0 - w0 - w1;
                    if w0 < -1e-9 || w1 < -1e-9 || w2 < -1e-9 {
                        continue;
                    }
                    let zz = (w0 * a[2] + w1 * b[2] + w2 * c[2] - top) as f32;
                    if let Some(slot) = z.get_mut(j * nx + i) {
                        *slot = Some(slot.map_or(zz, |v| v.max(zz)));
                    }
                }
            }
        }
        Some(SurfaceMap { lo: Vec2::new(lo[0], lo[1]), cell, nx, ny, z, floor: lo[2] - top, size: Vec2::new(w, h) })
    }

    /// Covers a hole drilled at `c` of radius `r`: its cells take the highest height round its
    /// rim, so the 3D passes go over it instead of down it.
    pub fn cap(&mut self, c: Vec2, r: f64) {
        if !(r.is_finite() && r > 0.0 && r < 1000.0) {
            return;
        }
        let n = ((r + 3.0 * self.cell) / self.cell).ceil() as i64;
        let ci = ((c.x - self.lo.x) / self.cell).round() as i64;
        let cj = ((c.y - self.lo.y) / self.cell).round() as i64;
        let mut rim: Option<f32> = None;
        let mut inside = Vec::new();
        for j in (cj - n).max(0)..=(cj + n).min(self.ny as i64 - 1) {
            for i in (ci - n).max(0)..=(ci + n).min(self.nx as i64 - 1) {
                let p = self.lo + Vec2::new(i as f64 * self.cell, j as f64 * self.cell);
                let d = p.dist(c);
                let k = j as usize * self.nx + i as usize;
                if d <= r + self.cell {
                    inside.push(k);
                } else if d <= r + 3.0 * self.cell
                    && let Some(Some(z)) = self.z.get(k)
                {
                    rim = Some(rim.map_or(*z, |m: f32| m.max(*z)));
                }
            }
        }
        if let Some(top) = rim {
            for k in inside {
                if let Some(z) = self.z.get_mut(k) {
                    *z = Some(top);
                }
            }
        }
    }

    pub fn hi(&self) -> Vec2 {
        self.lo + Vec2::new((self.nx - 1) as f64 * self.cell, (self.ny - 1) as f64 * self.cell)
    }

    /// The lowest the tool's tip may go at (x, y) without cutting into the model: for each cell
    /// under the tool, the model's height less how far the cutter's bottom stands above its tip
    /// there. Round the model (no cell under the tool) it is the floor.
    pub fn tip(&self, x: f64, y: f64, c: &Cutter) -> f64 {
        let n = (c.r / self.cell).ceil() as i64;
        let ci = ((x - self.lo.x) / self.cell).round() as i64;
        let cj = ((y - self.lo.y) / self.cell).round() as i64;
        let mut best = f64::NEG_INFINITY;
        for dj in -n..=n {
            let j = cj + dj;
            if j < 0 || j >= self.ny as i64 {
                continue;
            }
            for di in -n..=n {
                let i = ci + di;
                if i < 0 || i >= self.nx as i64 {
                    continue;
                }
                let (px, py) = (self.lo.x + i as f64 * self.cell, self.lo.y + j as f64 * self.cell);
                let d = ((px - x).powi(2) + (py - y).powi(2)).sqrt();
                let Some(lift) = c.lift(d) else { continue };
                if let Some(Some(z)) = self.z.get(j as usize * self.nx + i as usize) {
                    best = best.max(f64::from(*z) - lift);
                }
            }
        }
        // Never below the model's lowest point (its base).
        if best.is_finite() { best.max(self.floor) } else { self.floor }
    }
}

/// Drops points that lie on the line between their neighbours (within `tol`), keeping the ends.
fn simplify(pts: Vec<[f64; 3]>, tol: f64) -> Vec<[f64; 3]> {
    if pts.len() < 3 {
        return pts;
    }
    let mut out = vec![pts[0]];
    for k in 1..pts.len() - 1 {
        let (a, b, c) = (out.last().copied().unwrap_or(pts[0]), pts[k], pts[k + 1]);
        let ab = [c[0] - a[0], c[1] - a[1], c[2] - a[2]];
        let l2 = ab[0] * ab[0] + ab[1] * ab[1] + ab[2] * ab[2];
        let t = if l2 > 1e-18 { (((b[0] - a[0]) * ab[0] + (b[1] - a[1]) * ab[1] + (b[2] - a[2]) * ab[2]) / l2).clamp(0.0, 1.0) } else { 0.0 };
        let q = [a[0] + ab[0] * t, a[1] + ab[1] * t, a[2] + ab[2] * t];
        let d = ((b[0] - q[0]).powi(2) + (b[1] - q[1]).powi(2) + (b[2] - q[2]).powi(2)).sqrt();
        if d > tol {
            out.push(b);
        }
    }
    if let Some(l) = pts.last() {
        out.push(*l);
    }
    out
}

/// Most points a 3D operation may make.
const MAX_POINTS: usize = 3_000_000;

/// The moves of a 3D operation over the map: parallel passes `stepover` apart at `angle` across
/// the model (and a tool's radius past it), zig-zag, each following the height the tool may go
/// to (plus the stock left on); roughing does it level by level `step_down` apart.
pub fn moves(op: &CamOp, map: &SurfaceMap, c: &Cutter) -> Result<(Vec<Move>, Vec<String>), String> {
    op.check()?;
    if op.kind == CamKind::Waterline3d {
        return waterline(op, map, c);
    }
    let d = op.diameter.max(0.1);
    let step = (op.stepover * d).max(0.02);
    let along = (map.cell * 1.5).clamp(0.05, 1.0);
    let ang = op.angle_deg().to_radians();
    let (u, v) = (Vec2::new(ang.cos(), ang.sin()), Vec2::new(-ang.sin(), ang.cos()));
    // The area to cover, a tool's radius past the model, in the passes' own directions.
    let (lo, hi) = (map.lo - Vec2::new(c.r, c.r), map.hi() + Vec2::new(c.r, c.r));
    let corners = [lo, Vec2::new(hi.x, lo.y), hi, Vec2::new(lo.x, hi.y)];
    let (mut s0, mut s1, mut t0, mut t1) = (f64::INFINITY, f64::NEG_INFINITY, f64::INFINITY, f64::NEG_INFINITY);
    for p in corners {
        s0 = s0.min(p.dot(u));
        s1 = s1.max(p.dot(u));
        t0 = t0.min(p.dot(v));
        t1 = t1.max(p.dot(v));
    }
    let n_pass = ((t1 - t0) / step).ceil() as usize + 1;
    let n_pt = ((s1 - s0) / along).ceil() as usize + 1;
    if n_pass.saturating_mul(n_pt) > MAX_POINTS {
        return Err(format!("too many points ({} passes of {}): use a bigger stepover", n_pass, n_pt));
    }
    // The tip height along each pass, worked out once.
    let rows: Vec<Vec<[f64; 3]>> = (0..n_pass)
        .map(|k| {
            let t = t0 + (k as f64 * step).min(t1 - t0);
            (0..n_pt)
                .map(|m| {
                    let s = s0 + (m as f64 * along).min(s1 - s0);
                    let p = u * s + v * t;
                    [p.x, p.y, map.tip(p.x, p.y, c) + op.stock]
                })
                .collect()
        })
        .collect();
    let levels: Vec<f64> = if op.kind == CamKind::Rough3d {
        let bottom = map.floor + op.stock;
        let n = ((-bottom) / op.step_down.max(0.05)).ceil().clamp(1.0, 1000.0) as usize;
        (1..=n).map(|k| -(-bottom) * k as f64 / n as f64).collect()
    } else {
        vec![f64::NEG_INFINITY]
    };
    let mut m = vec![Move::Comment(format!("{} - T{} D{}", op.name, op.tool, d))];
    m.push(Move::Tool { tool: op.tool, rpm: op.rpm, coolant: op.coolant, name: op.name.clone() });
    let mut count = 0usize;
    for level in &levels {
        let mut first = true;
        for (k, row) in rows.iter().enumerate() {
            // Zig-zag: every other pass the other way.
            let pts: Vec<[f64; 3]> = if k % 2 == 0 { row.clone() } else { row.iter().rev().copied().collect() };
            let pts: Vec<[f64; 3]> = pts.into_iter().map(|p| [p[0], p[1], p[2].max(*level)]).collect();
            // Roughing a level: only where it is below the level above (else it is air).
            let pts = simplify(pts, 0.005);
            let Some(start) = pts.first().copied() else { continue };
            if first {
                m.push(Move::Rapid { x: Some(start[0]), y: Some(start[1]), z: None });
                m.push(Move::Rapid { x: None, y: None, z: Some(op.retract.max(start[2] + op.retract)) });
                m.push(Move::Feed { x: None, y: None, z: Some(start[2]), f: op.plunge });
                first = false;
            } else {
                // Over to the next pass at the height the tool needs there.
                m.push(Move::Feed { x: Some(start[0]), y: Some(start[1]), z: Some(start[2]), f: op.feed });
            }
            for p in pts.iter().skip(1) {
                m.push(Move::Feed { x: Some(p[0]), y: Some(p[1]), z: Some(p[2]), f: op.feed });
                count += 1;
            }
            if count > MAX_POINTS {
                return Err("the path has too many points: use a bigger stepover".into());
            }
        }
        m.push(Move::Rapid { x: None, y: None, z: Some(op.safe_z) });
    }
    let notes = vec![format!("{} passes {} mm apart, {} level(s)", rows.len(), (step * 1000.0).round() / 1000.0, levels.len())];
    Ok((m, notes))
}

/// The tip heights on a grid `g` apart over the model and a tool's radius (and a cell) past it.
struct Field {
    lo: Vec2,
    g: f64,
    nx: usize,
    ny: usize,
    z: Vec<f64>,
}

impl Field {
    fn at(&self, i: usize, j: usize) -> f64 {
        self.z.get(j * self.nx + i).copied().unwrap_or(f64::NEG_INFINITY)
    }
}

/// The loops where the field crosses `level` (marching squares): each a list of points, the
/// ends joined for a closed loop. A cell's corners are "in" where the field is above the level
/// (the tool cannot go that low there).
fn iso_loops(f: &Field, level: f64) -> Vec<(Vec<Vec2>, bool)> {
    use std::collections::HashMap;
    // An edge crossing is named by its lower corner and whether it runs along X (0) or Y (1).
    type Key = (usize, usize, u8);
    let point = |k: Key| -> Vec2 {
        let (i, j, d) = k;
        let (i2, j2) = if d == 0 { (i + 1, j) } else { (i, j + 1) };
        let (a, b) = (f.at(i, j), f.at(i2, j2));
        let t = if (b - a).abs() > 1e-12 { ((level - a) / (b - a)).clamp(0.0, 1.0) } else { 0.5 };
        let pa = f.lo + Vec2::new(i as f64 * f.g, j as f64 * f.g);
        let pb = f.lo + Vec2::new(i2 as f64 * f.g, j2 as f64 * f.g);
        pa + (pb - pa) * t
    };
    let mut next: HashMap<Key, Key> = HashMap::new();
    for j in 0..f.ny.saturating_sub(1) {
        for i in 0..f.nx.saturating_sub(1) {
            let v = [f.at(i, j), f.at(i + 1, j), f.at(i + 1, j + 1), f.at(i, j + 1)];
            let inside = |x: f64| x > level;
            let code = (inside(v[0]) as u8) | (inside(v[1]) as u8) << 1 | (inside(v[2]) as u8) << 2 | (inside(v[3]) as u8) << 3;
            // The cell's edges: bottom, right, top, left.
            let (b, r, t, l): (Key, Key, Key, Key) = ((i, j, 0), (i + 1, j, 1), (i, j + 1, 0), (i, j, 1));
            let mid = (v[0] + v[1] + v[2] + v[3]) / 4.0 > level;
            // Segments run with the "in" side on their left (each chain is turned round after).
            let segs: Vec<(Key, Key)> = match code {
                0 | 15 => vec![],
                1 => vec![(b, l)],
                2 => vec![(r, b)],
                3 => vec![(r, l)],
                4 => vec![(t, r)],
                5 => if mid { vec![(t, l), (b, r)] } else { vec![(b, l), (t, r)] },
                6 => vec![(t, b)],
                7 => vec![(t, l)],
                8 => vec![(l, t)],
                9 => vec![(b, t)],
                10 => if mid { vec![(l, b), (r, t)] } else { vec![(r, b), (l, t)] },
                11 => vec![(r, t)],
                12 => vec![(l, r)],
                13 => vec![(b, r)],
                14 => vec![(l, b)],
                _ => vec![],
            };
            for (a, z) in segs {
                next.insert(a, z);
            }
        }
    }
    // Follow the segments into chains.
    let mut out = Vec::new();
    let mut has_prev: std::collections::HashSet<Key> = next.values().copied().collect();
    let mut keys: Vec<Key> = next.keys().copied().collect();
    keys.sort();
    // Open chains first (they start where nothing runs in), then the closed loops.
    let starts: Vec<Key> = keys.iter().copied().filter(|k| !has_prev.contains(k)).chain(keys.iter().copied()).collect();
    for s in starts {
        if !next.contains_key(&s) {
            continue;
        }
        let mut pts = vec![point(s)];
        let mut k = s;
        let mut closed = false;
        while let Some(n) = next.remove(&k) {
            has_prev.remove(&n);
            if n == s {
                closed = true;
                break;
            }
            pts.push(point(n));
            k = n;
        }
        if pts.len() >= 2 {
            // The material on the right: round it clockwise (climb milling, spindle clockwise).
            pts.reverse();
            out.push((pts, closed));
        }
    }
    out
}

/// Waterline finishing: the tool round the model at one height after another, `step_down`
/// apart, from the top down to the floor, each loop following the walls (the steep faces the
/// parallel passes leave rough), climb milling.
fn waterline(op: &CamOp, map: &SurfaceMap, c: &Cutter) -> Result<(Vec<Move>, Vec<String>), String> {
    let g = (map.cell * 1.5).clamp(0.05, 1.0);
    let pad = c.r + 2.0 * g;
    let lo = map.lo - Vec2::new(pad, pad);
    let hi = map.hi() + Vec2::new(pad, pad);
    let nx = ((hi.x - lo.x) / g).ceil() as usize + 1;
    let ny = ((hi.y - lo.y) / g).ceil() as usize + 1;
    if nx.saturating_mul(ny) > MAX_POINTS {
        return Err("the model is too big for this cell size: use a coarser map".into());
    }
    let mut z = Vec::with_capacity(nx * ny);
    for j in 0..ny {
        for i in 0..nx {
            z.push(map.tip(lo.x + i as f64 * g, lo.y + j as f64 * g, c) + op.stock);
        }
    }
    let f = Field { lo, g, nx, ny, z };
    let bottom = map.floor + op.stock;
    let step = op.step_down.max(0.02);
    let n = ((-bottom) / step).ceil().clamp(1.0, 5000.0) as usize;
    // Just above the floor for the last loop (at the floor itself the field is flat).
    let levels: Vec<f64> = (1..=n).map(|k| (-step * k as f64).max(bottom + 0.01)).collect();
    let mut m = vec![Move::Comment(format!("{} - T{} D{}", op.name, op.tool, op.diameter))];
    m.push(Move::Tool { tool: op.tool, rpm: op.rpm, coolant: op.coolant, name: op.name.clone() });
    let clear = op.retract.max(1.0);
    let (mut loops, mut count) = (0usize, 0usize);
    let mut last = f64::NAN;
    for level in levels {
        if (level - last).abs() < 1e-9 {
            continue;
        }
        last = level;
        for (pts, closed) in iso_loops(&f, level) {
            let mut pts: Vec<[f64; 3]> = pts.iter().map(|p| [p.x, p.y, level]).collect();
            if closed && let Some(p) = pts.first().copied() {
                pts.push(p);
            }
            let pts = simplify(pts, 0.005);
            // Skip specks (a loop shorter than the tool's width goes round nothing).
            let len: f64 = pts.windows(2).map(|w| ((w[1][0] - w[0][0]).powi(2) + (w[1][1] - w[0][1]).powi(2)).sqrt()).sum();
            if len < op.diameter * 0.5 {
                continue;
            }
            let Some(s) = pts.first().copied() else { continue };
            // Above the start the tool is clear all the way up (the tip height is the highest
            // the model reaches under it), so it goes down there fast and feeds the last bit.
            m.push(Move::Rapid { x: None, y: None, z: Some(clear) });
            m.push(Move::Rapid { x: Some(s[0]), y: Some(s[1]), z: None });
            m.push(Move::Rapid { x: None, y: None, z: Some((level + clear).min(clear)) });
            m.push(Move::Feed { x: None, y: None, z: Some(level), f: op.plunge });
            for p in pts.iter().skip(1) {
                m.push(Move::Feed { x: Some(p[0]), y: Some(p[1]), z: Some(level), f: op.feed });
                count += 1;
            }
            if count > MAX_POINTS {
                return Err("the path has too many points: use a bigger step down".into());
            }
            loops += 1;
        }
    }
    m.push(Move::Rapid { x: None, y: None, z: Some(op.safe_z) });
    let notes = vec![format!("{} loop(s), {} mm apart in Z", loops, (step * 1000.0).round() / 1000.0)];
    Ok((m, notes))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A dome: a sphere's cap of radius 50, 20 high, as triangles.
    fn dome() -> Vec<[[f64; 3]; 3]> {
        let mut tris = Vec::new();
        let (r, h) = (50.0f64, 20.0f64);
        let base = (r * r - (r - h) * (r - h)).sqrt();
        let n = 60;
        let p = |i: usize, j: usize| {
            let x = -base + 2.0 * base * i as f64 / n as f64;
            let y = -base + 2.0 * base * j as f64 / n as f64;
            let z = (r * r - x * x - y * y).max((r - h) * (r - h)).sqrt() - (r - h);
            [x, y, z]
        };
        for j in 0..n {
            for i in 0..n {
                tris.push([p(i, j), p(i + 1, j), p(i + 1, j + 1)]);
                tris.push([p(i, j), p(i + 1, j + 1), p(i, j + 1)]);
            }
        }
        tris
    }

    #[test]
    fn a_ball_end_mill_follows_a_dome_without_cutting_into_it() {
        let map = SurfaceMap::from_triangles(&dome(), 0.25).unwrap();
        // The top is Z0.
        let top = map.z.iter().flatten().fold(f32::MIN, |a, b| a.max(*b));
        assert!(top.abs() < 0.05, "{top}");
        let ball = Cutter { r: 3.0, corner: 3.0, half_angle: 0.0 };
        // At the top the ball's tip sits on it.
        assert!(map.tip(0.0, 0.0, &ball).abs() < 0.05);
        let op = CamOp { kind: CamKind::Finish3d, tool: 4, diameter: 6.0, stepover: 0.2, stock: 0.0, ..CamOp::new(CamKind::Finish3d) };
        let (fm, notes) = moves(&op, &map, &ball).unwrap();
        assert!(!notes.is_empty());
        // Every cutting point: the ball touches the dome but stays out of it (its centre is a
        // radius from the sphere's surface or more).
        let (r, h) = (50.0f64, 20.0f64);
        let centre_z = -(r - h) - h; // the sphere's centre, with the top at 0
        for mv in &fm {
            if let Move::Feed { x: Some(x), y: Some(y), z: Some(z), .. } = mv {
                if x * x + y * y > 36.0 * 36.0 {
                    continue; // past the dome's foot the test sphere is not the model
                }
                let bc = [*x, *y, *z + 3.0];
                let dist = (bc[0] * bc[0] + bc[1] * bc[1] + (bc[2] - centre_z).powi(2)).sqrt();
                assert!(dist >= r + 3.0 - 0.15, "gouge at {x},{y},{z}: {dist}");
            }
        }
        // Roughing goes down in levels and leaves the stock on.
        let rough = CamOp { kind: CamKind::Rough3d, tool: 1, diameter: 10.0, stepover: 0.5, step_down: 5.0, stock: 0.5, ..CamOp::new(CamKind::Rough3d) };
        let flat = Cutter { r: 5.0, corner: 0.0, half_angle: 0.0 };
        let (rm, notes) = moves(&rough, &map, &flat).unwrap();
        assert!(notes[0].contains("4 level"), "{notes:?}");
        for mv in &rm {
            if let Move::Feed { x: Some(x), y: Some(y), z: Some(z), .. } = *mv {
                assert!(z >= map.tip(x, y, &flat) + 0.5 - 1e-6);
            }
        }
    }

    #[test]
    fn waterline_goes_round_the_dome_clockwise_without_cutting_into_it() {
        let map = SurfaceMap::from_triangles(&dome(), 0.25).unwrap();
        let ball = Cutter { r: 3.0, corner: 3.0, half_angle: 0.0 };
        let op = CamOp { tool: 4, diameter: 6.0, step_down: 2.0, stock: 0.0, ..CamOp::new(CamKind::Waterline3d) };
        let (wm, notes) = moves(&op, &map, &ball).unwrap();
        assert!(notes[0].contains("loop"), "{notes:?}");
        let (r, h) = (50.0f64, 20.0f64);
        let centre_z = -(r - h) - h;
        // Each loop: the points of one height, going round clockwise (negative area).
        let mut loops: Vec<Vec<(f64, f64)>> = Vec::new();
        let mut cur: Vec<(f64, f64)> = Vec::new();
        for mv in &wm {
            match *mv {
                Move::Feed { x: Some(x), y: Some(y), z: Some(z), .. } => {
                    cur.push((x, y));
                    if x * x + y * y < 35.0 * 35.0 {
                        let dist = (x * x + y * y + (z + 3.0 - centre_z).powi(2)).sqrt();
                        assert!(dist >= r + 3.0 - 0.2, "gouge at {x},{y},{z}: {dist}");
                    }
                }
                Move::Rapid { .. } if !cur.is_empty() => loops.push(std::mem::take(&mut cur)),
                _ => {}
            }
        }
        assert!(loops.len() >= 8, "{}", loops.len());
        for l in &loops {
            let a: f64 = l.windows(2).map(|w| w[0].0 * w[1].1 - w[1].0 * w[0].1).sum::<f64>() / 2.0;
            assert!(a < 0.0, "a loop goes anticlockwise: {a}");
        }
    }
}