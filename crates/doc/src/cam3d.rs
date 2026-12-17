//! 3-axis milling of a 3D model's surfaces: the model as a height map seen from above (its top
//! at Z0), the height the tool's tip can go down to at each place without cutting into it (for
//! a ball, flat or bull nose end mill), and from that the roughing (level by level, leaving a
//! little on) and finishing (parallel passes following the surface) tool paths.

use solidcraft_geom::Vec2;

use crate::cam_sim::Cutter;
use crate::cam2d::{CamKind, CamOp, Move, Outline};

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

    /// Covers a closed outline over: the cells inside it raised to the highest model cell just
    /// round its edge (its rim), so the tool passes over the hole, slot or pocket.
    pub fn cap_outline(&mut self, o: &Outline) {
        let (lo, hi) = match o {
            Outline::Circle(c, r) => {
                self.cap(*c, *r);
                return;
            }
            Outline::Polygon(p) => match o.bounds() {
                Some(b) if p.len() >= 3 => b,
                _ => return,
            },
        };
        let pad = 3.0 * self.cell;
        let i0 = (((lo.x - pad - self.lo.x) / self.cell).floor().max(0.0)) as usize;
        let j0 = (((lo.y - pad - self.lo.y) / self.cell).floor().max(0.0)) as usize;
        let i1 = ((((hi.x + pad - self.lo.x) / self.cell).ceil()).max(0.0) as usize).min(self.nx.saturating_sub(1));
        let j1 = ((((hi.y + pad - self.lo.y) / self.cell).ceil()).max(0.0) as usize).min(self.ny.saturating_sub(1));
        if (i1.saturating_sub(i0)).saturating_mul(j1.saturating_sub(j0)) > MAX_MAP_CELLS {
            return;
        }
        let at = |i: usize, j: usize| self.lo + Vec2::new(i as f64 * self.cell, j as f64 * self.cell);
        let mut inside = Vec::new();
        let mut rim: Option<f32> = None;
        for j in j0..=j1 {
            for i in i0..=i1 {
                let k = j * self.nx + i;
                if o.contains(at(i, j)) {
                    inside.push(k);
                } else {
                    // A cell just outside: one within three cells of an inside one.
                    let near =
                        (j.saturating_sub(3)..=(j + 3).min(j1)).any(|jj| (i.saturating_sub(3)..=(i + 3).min(i1)).any(|ii| o.contains(at(ii, jj))));
                    if near && let Some(Some(z)) = self.z.get(k) {
                        rim = Some(rim.map_or(*z, |m: f32| m.max(*z)));
                    }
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

/// Visit the perimeter, then shrink one edge after each turn. Evenly spaced
/// divisions leave no narrow sliver at the centre, including for thin stock.
fn spiral_xy(lo: Vec2, hi: Vec2, step: f64, along: f64) -> Result<Vec<Vec2>, String> {
    let nx = ((hi.x - lo.x) / step).ceil().max(1.0);
    let ny = ((hi.y - lo.y) / step).ceil().max(1.0);
    if !((nx + 1.0) * (ny + 1.0) <= MAX_POINTS as f64) {
        return Err("spiral too dense: increase stepover".into());
    }
    let (dx, dy) = ((hi.x - lo.x) / nx, (hi.y - lo.y) / ny);
    let (mut l, mut r, mut b, mut t) = (0, nx as i32, 0, ny as i32);
    let mut points = vec![lo];
    let mut prev = lo;
    let mut line = |x: i32, y: i32| -> Result<(), String> {
        let end = lo + Vec2::new(f64::from(x) * dx, f64::from(y) * dy);
        let delta = end - prev;
        let n = (delta.dot(delta).sqrt() / along).ceil() as usize;
        if points.len().saturating_add(n) > MAX_POINTS {
            return Err("spiral too long: increase stepover".into());
        }
        for k in 1..=n {
            points.push(prev + delta * (k as f64 / n as f64));
        }
        prev = end;
        Ok(())
    };
    while l <= r && b <= t {
        line(r, b)?;
        b += 1;
        if b > t {
            break;
        }
        line(r, t)?;
        r -= 1;
        if l > r {
            break;
        }
        line(l, t)?;
        t -= 1;
        if b > t {
            break;
        }
        line(l, b)?;
        l += 1;
    }
    Ok(points)
}

/// Most points a 3D operation may make.
const MAX_POINTS: usize = 3_000_000;

/// The moves of a 3D operation over the map: parallel passes `stepover` apart at `angle` across
/// the model (and a tool's radius past it), zig-zag, each following the height the tool may go
/// to (plus the stock left on); roughing does it level by level `step_down` apart.
pub fn moves(op: &CamOp, map: &SurfaceMap, c: &Cutter) -> Result<(Vec<Move>, Vec<String>), String> {
    moves_within(op, map, c, &[])
}

/// Where a 3D operation may cut.
#[derive(Clone, Copy, Debug, Default)]
pub struct Limits<'a> {
    /// Closed outlines it cuts inside (the tool's centre in one of them); none: everywhere.
    pub bound: &'a [Outline],
    /// Closed outlines it keeps out of.
    pub avoid: &'a [Outline],
    /// Rest machining: the bigger tool that went before; only where it could not reach.
    pub rest: Option<Cutter>,
}

/// As [`moves`], kept inside a boundary when one is given (closed outlines on the page: the
/// tool's centre stays inside one of them, so only that region is cut).
pub fn moves_within(op: &CamOp, map: &SurfaceMap, c: &Cutter, bound: &[Outline]) -> Result<(Vec<Move>, Vec<String>), String> {
    moves_limited(op, map, c, &Limits { bound, ..Limits::default() })
}

/// Where a bigger tool left material that a smaller one can take: on a grid over the model, the
/// height each tool's body leaves (the lowest its tip got within its radius, for a flat end
/// mill), and their difference.
pub struct RestMap {
    lo: Vec2,
    g: f64,
    nx: usize,
    ny: usize,
    left: Vec<f32>,
}

impl RestMap {
    pub fn new(map: &SurfaceMap, big: &Cutter, small: &Cutter) -> Option<RestMap> {
        let g = (map.cell * 2.0).clamp(0.5, 2.0);
        let pad = big.r + g;
        let lo = map.lo - Vec2::new(pad, pad);
        let hi = map.hi() + Vec2::new(pad, pad);
        let nx = ((hi.x - lo.x) / g).ceil() as usize + 1;
        let ny = ((hi.y - lo.y) / g).ceil() as usize + 1;
        if nx.saturating_mul(ny) > 400_000 {
            return None;
        }
        let tips = |c: &Cutter| -> Vec<f64> {
            (0..ny).flat_map(|j| (0..nx).map(move |i| (i, j))).map(|(i, j)| map.tip(lo.x + i as f64 * g, lo.y + j as f64 * g, c)).collect()
        };
        // The height a tool's body leaves: the lowest tip within its radius.
        let swept = |t: &[f64], r: f64| -> Vec<f64> {
            let n = (r / g).floor() as i64;
            let mut out = vec![0.0; nx * ny];
            for j in 0..ny as i64 {
                for i in 0..nx as i64 {
                    let mut m = f64::INFINITY;
                    for dj in -n..=n {
                        for di in -n..=n {
                            if (di * di + dj * dj) as f64 * g * g > r * r + 1e-9 {
                                continue;
                            }
                            let (a, b) = (i + di, j + dj);
                            if a < 0 || b < 0 || a >= nx as i64 || b >= ny as i64 {
                                continue;
                            }
                            m = m.min(t[b as usize * nx + a as usize]);
                        }
                    }
                    out[j as usize * nx + i as usize] = m;
                }
            }
            out
        };
        let hb = swept(&tips(big), big.r);
        let hs = swept(&tips(small), small.r);
        let left = hb.iter().zip(&hs).map(|(b, s)| (b - s).max(0.0) as f32).collect();
        Some(RestMap { lo, g, nx, ny, left })
    }

    /// The material left at (x, y) for the smaller tool (mm).
    pub fn left(&self, x: f64, y: f64) -> f64 {
        let i = ((x - self.lo.x) / self.g).round();
        let j = ((y - self.lo.y) / self.g).round();
        if i < 0.0 || j < 0.0 || i >= self.nx as f64 || j >= self.ny as f64 {
            return 0.0;
        }
        f64::from(self.left.get(j as usize * self.nx + i as usize).copied().unwrap_or(0.0))
    }
}

/// How much more a bigger tool leaves at (x, y) than a smaller one, from their tips there (a
/// quick look; [`RestMap`] for the whole of a part).
pub fn left_by(map: &SurfaceMap, big: &Cutter, small: &Cutter, x: f64, y: f64) -> f64 {
    let n = |c: &Cutter| {
        let r = c.r * 0.9;
        [(0.0, 0.0), (r, 0.0), (-r, 0.0), (0.0, r), (0.0, -r)].iter().map(|(dx, dy)| map.tip(x + dx, y + dy, c)).fold(f64::INFINITY, f64::min)
    };
    n(big) - n(small)
}

/// As [`moves`], within the limits: a boundary, places to avoid, and rest machining.
pub fn moves_limited(op: &CamOp, map: &SurfaceMap, c: &Cutter, lim: &Limits) -> Result<(Vec<Move>, Vec<String>), String> {
    op.check()?;
    let (bound, avoid) = (lim.bound, lim.avoid);
    let rest = match lim.rest {
        Some(big) => Some(RestMap::new(map, &big, c).ok_or("the model is too big for rest machining at this size")?),
        None => None,
    };
    let inside = |x: f64, y: f64| {
        let p = Vec2::new(x, y);
        (bound.is_empty() || bound.iter().any(|o| o.contains(p)))
            && !avoid.iter().any(|o| o.contains(p))
            // Rest machining: where the bigger tool left more than a few hundredths (looked for
            // half a tool's radius round, so the passes run on into what is left).
            && rest.as_ref().is_none_or(|rm| {
                let r = c.r * 0.5;
                [(0.0, 0.0), (r, 0.0), (-r, 0.0), (0.0, r), (0.0, -r)].iter().any(|(dx, dy)| rm.left(x + dx, y + dy) > 0.05)
            })
    };
    if op.kind == CamKind::Waterline3d {
        return waterline(op, map, c, &inside);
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
    let n_pass = ((t1 - t0) / step - 1e-9).ceil() as usize + 1;
    let n_pt = ((s1 - s0) / along).ceil() as usize + 1;
    if n_pass.saturating_mul(n_pt) > MAX_POINTS {
        return Err(format!("too many points ({} passes of {}): use a bigger stepover", n_pass, n_pt));
    }
    // The tip height along each pass, worked out once.
    let rows: Vec<Vec<[f64; 3]>> = if op.spiral {
        let path = spiral_xy(Vec2::new(s0, t0), Vec2::new(s1, t1), step, along)?;
        vec![
            path.into_iter()
                .map(|q| {
                    let p = u * q.x + v * q.y;
                    [p.x, p.y, map.tip(p.x, p.y, c) + op.stock]
                })
                .collect(),
        ]
    } else {
        (0..n_pass)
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
            .collect()
    };
    let levels: Vec<f64> = if op.kind == CamKind::Rough3d {
        let bottom = map.floor + op.stock;
        let n = ((-bottom) / op.step_down.max(0.05)).ceil().clamp(1.0, 1000.0) as usize;
        (1..=n).map(|k| -(-bottom) * k as f64 / n as f64).collect()
    } else {
        vec![f64::NEG_INFINITY]
    };
    // Steep and shallow: the finishing passes keep to where the surface is flatter than
    // `steep` (its slope from the heights round each point), lifting over the walls.
    let steep = op.kind == CamKind::Finish3d && op.steep > 0.0 && op.steep < 90.0;
    let limited = !lim.bound.is_empty() || !lim.avoid.is_empty() || rest.is_some();
    let keep: Option<Vec<Vec<bool>>> = (steep || limited).then(|| {
        let lim = if steep { op.steep.to_radians().tan() } else { f64::INFINITY };
        (0..rows.len())
            .map(|k| {
                let row = &rows[k];
                (0..row.len())
                    .map(|i| {
                        if op.spiral {
                            let [x, y, _] = row[i];
                            if !inside(x, y) {
                                return false;
                            }
                            if !steep {
                                return true;
                            }
                            // A single path has no adjacent row. Sample the local gradient in XY.
                            let h = map.cell;
                            let dx = (map.tip(x + h, y, c) - map.tip(x - h, y, c)) / (2.0 * h);
                            let dy = (map.tip(x, y + h, c) - map.tip(x, y - h, c)) / (2.0 * h);
                            return dx.hypot(dy) <= lim;
                        }
                        let z = |kk: usize, ii: usize| rows.get(kk).and_then(|r| r.get(ii)).map_or(row[i][2], |p| p[2]);
                        let (i0, i1) = (i.saturating_sub(1), (i + 1).min(row.len() - 1));
                        let (k0, k1) = (k.saturating_sub(1), (k + 1).min(rows.len() - 1));
                        let ds = if i1 > i0 { (z(k, i1) - z(k, i0)) / ((i1 - i0) as f64 * along) } else { 0.0 };
                        let dt = if k1 > k0 { (z(k1, i) - z(k0, i)) / ((k1 - k0) as f64 * step) } else { 0.0 };
                        (ds * ds + dt * dt).sqrt() <= lim && inside(row[i][0], row[i][1])
                    })
                    .collect()
            })
            .collect()
    });
    let mut m = vec![Move::Comment(format!("{} - T{} D{}", op.name, op.tool, d))];
    m.push(Move::Tool { tool: op.tool, rpm: op.rpm, coolant: op.coolant, name: op.name.clone() });
    let mut count = 0usize;
    for (li, level) in levels.iter().enumerate() {
        // Roughing comes down into the material in a helix (not a straight plunge), from just
        // over the level above (cut already) or the top.
        let helix_from = if li == 0 { 1.0 } else { levels.get(li - 1).copied().unwrap_or(0.0) + 0.5 };
        let mut first = true;
        // The last piece ended at its pass's end (the next pass starts beside it).
        let mut linked = false;
        for (k, row) in rows.iter().enumerate() {
            // The runs of the pass to cut (all of it, or its flatter stretches).
            let runs: Vec<(usize, usize)> = match &keep {
                None => vec![(0, row.len())],
                Some(keep) => {
                    let mut runs = Vec::new();
                    let mut from = None;
                    for (i, ok) in keep[k].iter().copied().chain(std::iter::once(false)).enumerate() {
                        match (ok, from) {
                            (true, None) => from = Some(i),
                            (false, Some(f)) => {
                                if i - f >= 2 {
                                    runs.push((f, i));
                                }
                                from = None;
                            }
                            _ => {}
                        }
                    }
                    runs
                }
            };
            // Same operation, same samples, same cutter. A point already at its
            // final tip height on the previous level cannot remove a deeper layer.
            // Keep one unchanged neighbour on either side of each transition.
            // Leave short gaps linked since a fresh entry costs more than a short feed.
            let runs = if li==0 { runs } else {
                let previous=levels[li-1];
                let mut trimmed=Vec::new();
                for (a,b) in runs {
                    let mut span:Option<(usize,usize)>=None;
                    for i in a..b {
                        if row[i][2]>=previous {continue;}
                        let start=i.saturating_sub(1).max(a);
                        let end=(i+2).min(b);
                        if let Some((l,r))=span {
                            let gap=start.saturating_sub(r) as f64*along;
                            let cost=2.*(op.safe_z.max(op.retract)-row[start][2]).max(d);
                            if gap<=cost {span=Some((l,end));continue;}
                            trimmed.push((l,r));
                        }
                        span=Some((start,end));
                    }
                    if let Some(run)=span {trimmed.push(run);}
                }
                trimmed
            };
            // Zig-zag: every other pass the other way.
            // Each piece, and whether it starts at the pass's start and ends at its end.
            let mut pieces: Vec<(Vec<[f64; 3]>, bool, bool)> = runs.iter().map(|&(a, b)| (row[a..b].to_vec(), a == 0, b == row.len())).collect();
            if k % 2 == 1 {
                pieces.reverse();
                for p in &mut pieces {
                    p.0.reverse();
                    std::mem::swap(&mut p.1, &mut p.2);
                }
            }
            if pieces.is_empty() {
                linked = false;
            }
            for (pts, at_start, at_end) in pieces {
                // Roughing a level: no lower than the level.
                let pts: Vec<[f64; 3]> = pts.into_iter().map(|p| [p[0], p[1], p[2].max(*level)]).collect();
                let pts = simplify(pts, 0.005);
                let Some(start) = pts.first().copied() else { continue };
                if first || !(linked && at_start) {
                    // From above: up clear of the model, over, and down.
                    if !first {
                        m.push(Move::Rapid { x: None, y: None, z: Some(op.safe_z.max(op.retract).max(1.0)) });
                    }
                    m.push(Move::Rapid { x: Some(start[0]), y: Some(start[1]), z: None });
                    m.push(Move::Rapid { x: None, y: None, z: Some(op.retract.max(start[2] + op.retract)) });
                    // (Only where the whole circle may go down to the start's height: by a wall it
                    // comes straight down instead, on the side away from it.)
                    let rh = (d * 0.25).max(0.2);
                    let (hx, hy) = pts.get(1).map_or((1.0, 0.0), |q| (q[0] - start[0], q[1] - start[1]));
                    let hl = (hx * hx + hy * hy).sqrt();
                    let (hx, hy) = if hl > 1e-9 { (hx / hl, hy / hl) } else { (1.0, 0.0) };
                    let clear = op.kind == CamKind::Rough3d && at_start && (0..16).all(|k| {
                        let a = std::f64::consts::TAU * f64::from(k) / 16.0;
                        let (x, y) = (start[0] + hx * rh + rh * a.cos(), start[1] + hy * rh + rh * a.sin());
                        inside(x,y) && map.tip(x, y, c) + op.stock <= start[2] + 1e-6
                    });
                    if op.kind == CamKind::Rough3d && !(op.spiral && limited) && clear && helix_from > start[2] + 0.6 && helix_from < op.retract {
                        // Down fast to just over the material, then round and down, 1 mm a turn,
                        // on a circle a quarter of the tool across through the start (riding over
                        // the model wherever the circle meets it).
                        m.push(Move::Rapid { x: None, y: None, z: Some(helix_from) });
                        // The circle lies ahead, along the pass (into what it will cut).
                        let (dx, dy) = (hx, hy);
                        let (cx, cy) = (start[0] + dx * rh, start[1] + dy * rh);
                        let a0 = (-dy).atan2(-dx);
                        let turns = ((helix_from - start[2]) / 1.0).ceil().clamp(1.0, 200.0) as usize;
                        let n = turns * 16;
                        for k in 1..=n {
                            let a = a0 + std::f64::consts::TAU * k as f64 / 16.0;
                            let (x, y) = (cx + rh * a.cos(), cy + rh * a.sin());
                            let z = helix_from + (start[2] - helix_from) * k as f64 / n as f64;
                            let floor = map.tip(x, y, c) + op.stock;
                            m.push(Move::Feed { x: Some(x), y: Some(y), z: Some(z.max(floor)), f: op.plunge.max(op.feed * 0.5) });
                        }
                        m.push(Move::Feed { x: Some(start[0]), y: Some(start[1]), z: Some(start[2]), f: op.plunge });
                    } else {
                        m.push(Move::Feed { x: None, y: None, z: Some(start[2]), f: op.plunge });
                    }
                    first = false;
                } else {
                    // Over to the next pass at the height the tool needs there.
                    m.push(Move::Feed { x: Some(start[0]), y: Some(start[1]), z: Some(start[2]), f: op.feed });
                }
                linked = at_end;
                let mut prev = start;
                for p in pts.iter().skip(1) {
                    // A wall between two samples: up before going on (or on before going down),
                    // so the tool never cuts the corner into it.
                    let run = ((p[0] - prev[0]).powi(2) + (p[1] - prev[1]).powi(2)).sqrt();
                    if (p[2] - prev[2]).abs() > run.max(1e-9) * 1.5 {
                        let up = p[2] > prev[2];
                        let corner = if up { [prev[0], prev[1], p[2]] } else { [p[0], p[1], prev[2]] };
                        m.push(Move::Feed { x: Some(corner[0]), y: Some(corner[1]), z: Some(corner[2]), f: op.feed });
                        count += 1;
                        if !up {
                            // Down off a wall at the plunge feed.
                            m.push(Move::Feed { x: Some(p[0]), y: Some(p[1]), z: Some(p[2]), f: op.plunge.max(1.0) });
                            count += 1;
                            prev = *p;
                            continue;
                        }
                    }
                    m.push(Move::Feed { x: Some(p[0]), y: Some(p[1]), z: Some(p[2]), f: op.feed });
                    count += 1;
                    prev = *p;
                }
                if count > MAX_POINTS {
                    return Err("the path has too many points: use a bigger stepover".into());
                }
            }
        }
        m.push(Move::Rapid { x: None, y: None, z: Some(op.safe_z) });
    }
    if op.spiral {
        return Ok((m, vec![format!("Rectangular spiral, max {step:.3} mm spacing, {} level(s)", levels.len())]));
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
fn iso_loops(f: &Field, level: f64, exact: &dyn Fn(Vec2) -> f64) -> Vec<(Vec<Vec2>, bool)> {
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
        // The grid's straight-line reading, then the crossing found on the model itself (a wall
        // is a step in the heights: read between two grid points it could be anywhere between).
        let (mut lo, mut hi) = (pa, pb);
        if (exact(lo) > level) == (exact(hi) > level) {
            return pa + (pb - pa) * t;
        }
        if exact(lo) > level {
            std::mem::swap(&mut lo, &mut hi);
        }
        for _ in 0..12 {
            let mid = (lo + hi) * 0.5;
            if exact(mid) > level {
                hi = mid;
            } else {
                lo = mid;
            }
        }
        // On the side the tool may go to (at or under the level), so it never cuts in.
        lo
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
                5 => {
                    if mid {
                        vec![(t, l), (b, r)]
                    } else {
                        vec![(b, l), (t, r)]
                    }
                }
                6 => vec![(t, b)],
                7 => vec![(t, l)],
                8 => vec![(l, t)],
                9 => vec![(b, t)],
                10 => {
                    if mid {
                        vec![(l, b), (r, t)]
                    } else {
                        vec![(r, b), (l, t)]
                    }
                }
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
fn waterline(op: &CamOp, map: &SurfaceMap, c: &Cutter, inside: &dyn Fn(f64, f64) -> bool) -> Result<(Vec<Move>, Vec<String>), String> {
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
        // Each loop, cut into the stretches inside the boundary.
        let mut runs: Vec<Vec<[f64; 3]>> = Vec::new();
        let exact = |p: Vec2| map.tip(p.x, p.y, c) + op.stock;
        for (pts, closed) in iso_loops(&f, level, &exact) {
            let mut pts: Vec<[f64; 3]> = pts.iter().map(|p| [p.x, p.y, level]).collect();
            if closed && let Some(p) = pts.first().copied() {
                pts.push(p);
            }
            let mut run: Vec<[f64; 3]> = Vec::new();
            for q in pts {
                if inside(q[0], q[1]) {
                    run.push(q);
                } else if !run.is_empty() {
                    runs.push(std::mem::take(&mut run));
                }
            }
            if !run.is_empty() {
                runs.push(run);
            }
        }
        for pts in runs {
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

    #[test]
    fn spiral_covers_every_grid_point_once_and_follows_surface() {
        for x in 1..10 {
            for y in 1..10 {
                let path = spiral_xy(Vec2::ZERO, Vec2::new(f64::from(x), f64::from(y)), 1.0, 1.0).unwrap();
                let seen: std::collections::HashSet<_> = path.iter().map(|p| (p.x.round() as i32, p.y.round() as i32)).collect();
                assert_eq!(path.len(), ((x + 1) * (y + 1)) as usize);
                assert_eq!(path.len(), seen.len());
                assert!(path.windows(2).all(|p| ((p[0] - p[1]).dot(p[0] - p[1]) - 1.0).abs() < 1e-8));
            }
        }
        let map = SurfaceMap::from_triangles(&dome(), 0.25).unwrap();
        let ball = Cutter { r: 3.0, corner: 3.0, half_angle: 0.0 };
        let op = CamOp { spiral: true, diameter: 6.0, stepover: 0.2, stock: 0.0, ..CamOp::new(CamKind::Finish3d) };
        let (path, notes) = moves(&op, &map, &ball).unwrap();
        assert!(notes[0].contains("spiral"));
        let mut samples = 0;
        for mv in path {
            if let Move::Feed { x: Some(x), y: Some(y), z: Some(z), .. } = mv {
                assert!(z >= map.tip(x, y, &ball) - 1e-6);
                samples += 1;
            }
        }
        assert!(samples > 100);
    }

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
        let rough =
            CamOp { kind: CamKind::Rough3d, tool: 1, diameter: 10.0, stepover: 0.5, step_down: 5.0, stock: 0.5, ..CamOp::new(CamKind::Rough3d) };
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

    #[test]
    fn steep_and_shallow_finishing_keeps_to_the_flatter_faces() {
        let map = SurfaceMap::from_triangles(&dome(), 0.25).unwrap();
        let ball = Cutter { r: 3.0, corner: 3.0, half_angle: 0.0 };
        let all = CamOp { tool: 4, diameter: 6.0, stepover: 0.25, ..CamOp::new(CamKind::Finish3d) };
        let flat = CamOp { steep: 20.0, ..all.clone() };
        let (am, _) = moves(&all, &map, &ball).unwrap();
        let (fm, _) = moves(&flat, &map, &ball).unwrap();
        // The dome's slope at radius q is asin(q / 50): flatter than 20° within q < 17.1. Its foot
        // (q about 36) is about 46° steep, so no finishing cut lands on the dome's lower slope.
        let feeds = |mv: &[Move]| mv.iter().filter(|x| matches!(x, Move::Feed { x: Some(_), .. })).count();
        assert!(feeds(&fm) < feeds(&am), "{} {}", feeds(&fm), feeds(&am));
        for mv in &fm {
            if let Move::Feed { x: Some(x), y: Some(y), z: Some(z), .. } = *mv {
                let q = (x * x + y * y).sqrt();
                assert!(!(22.0..34.0).contains(&q) || z > -1.0, "a cut on the steep slope at {x},{y},{z}");
            }
        }
    }

    #[test]
    fn a_boundary_keeps_the_passes_inside_it() {
        let map = SurfaceMap::from_triangles(&dome(), 0.25).unwrap();
        let ball = Cutter { r: 3.0, corner: 3.0, half_angle: 0.0 };
        let bound = [Outline::Circle(Vec2::new(0.0, 0.0), 30.0)];
        for kind in [CamKind::Finish3d, CamKind::Waterline3d, CamKind::Rough3d] {
            let op = CamOp { tool: 4, diameter: 6.0, stepover: 0.2, step_down: 2.0, ..CamOp::new(kind) };
            let (all, _) = moves(&op, &map, &ball).unwrap();
            let (inner, _) = moves_within(&op, &map, &ball, &bound).unwrap();
            let cuts = |mv: &[Move]| {
                mv.iter().filter_map(|m| if let Move::Feed { x: Some(x), y: Some(y), .. } = *m { Some((x, y)) } else { None }).collect::<Vec<_>>()
            };
            let (a, b) = (cuts(&all), cuts(&inner));
            // (Roughing comes in by a helix at each start, so it may have more moves.)
            assert!(!b.is_empty() && (kind == CamKind::Rough3d || b.len() < a.len()), "{kind:?}: {} {}", b.len(), a.len());
            // Every cut inside the circle (a link between passes, or a helix by the edge, may
            // cross a little).
            let outside = b.iter().filter(|(x, y)| x * x + y * y > 33.5 * 33.5).count();
            assert!(outside * 50 < b.len(), "{kind:?}: {outside} of {} outside", b.len());
        }
    }

    #[test]
    fn a_covered_pocket_and_an_avoided_place_are_passed_over() {
        // A flat top with a square pocket 20 × 20, 10 deep, in the middle.
        let mut tris = Vec::new();
        let mut quad = |a: [f64; 3], b: [f64; 3], c: [f64; 3], d: [f64; 3]| {
            tris.push([a, b, c]);
            tris.push([a, c, d]);
        };
        for (x0, y0, x1, y1) in [(0.0, 0.0, 60.0, 20.0), (0.0, 40.0, 60.0, 60.0), (0.0, 20.0, 20.0, 40.0), (40.0, 20.0, 60.0, 40.0)] {
            quad([x0, y0, 10.0], [x1, y0, 10.0], [x1, y1, 10.0], [x0, y1, 10.0]);
        }
        quad([20.0, 20.0, 0.0], [40.0, 20.0, 0.0], [40.0, 40.0, 0.0], [20.0, 40.0, 0.0]);
        let map = SurfaceMap::from_triangles(&tris, 0.5).unwrap();
        let flat = Cutter { r: 3.0, corner: 0.0, half_angle: 0.0 };
        assert!(map.tip(30.0, 30.0, &flat) < -9.0);
        let square = Outline::Polygon(vec![Vec2::new(20.0, 20.0), Vec2::new(40.0, 20.0), Vec2::new(40.0, 40.0), Vec2::new(20.0, 40.0)]);
        let mut capped = map.clone();
        capped.cap_outline(&square);
        assert!(capped.tip(30.0, 30.0, &flat).abs() < 0.05, "{}", capped.tip(30.0, 30.0, &flat));
        let op = CamOp { tool: 1, diameter: 6.0, stepover: 0.4, ..CamOp::new(CamKind::Finish3d) };
        // The deepest cut over the part (past its edges the tool goes down to the floor).
        let deepest = |mv: &[Move]| {
            mv.iter()
                .filter_map(|m| {
                    if let Move::Feed { x: Some(x), y: Some(y), z: Some(z), .. } = *m {
                        ((5.0..=55.0).contains(&x) && (5.0..=55.0).contains(&y)).then_some(z)
                    } else {
                        None
                    }
                })
                .fold(f64::MAX, f64::min)
        };
        let (open, _) = moves(&op, &map, &flat).unwrap();
        let (over, _) = moves(&op, &capped, &flat).unwrap();
        assert!(deepest(&open) < -9.0 && deepest(&over) > -0.1, "{} {}", deepest(&open), deepest(&over));
        // Avoided: no cut with its centre in the square.
        let lim = Limits { avoid: std::slice::from_ref(&square), ..Limits::default() };
        let (kept, _) = moves_limited(&op, &map, &flat, &lim).unwrap();
        let cuts_in = kept
            .windows(2)
            .filter(|w| {
                matches!(w[0], Move::Feed { .. })
                    && matches!(w[1], Move::Feed { x: Some(x), y: Some(y), .. } if x > 22.0 && x < 38.0 && y > 22.0 && y < 38.0)
            })
            .count();
        assert_eq!(cuts_in, 0);
        // Rest machining after a Ø30 flat: only in and round the pocket it could not get into.
        let lim = Limits { rest: Some(Cutter { r: 15.0, corner: 0.0, half_angle: 0.0 }), ..Limits::default() };
        let (rest, _) = moves_limited(&op, &map, &flat, &lim).unwrap();
        let far = rest.iter().filter(|m| matches!(**m, Move::Feed { x: Some(x), y: Some(y), z: Some(z), .. } if z < -0.5 && (!(14.0..=46.0).contains(&x) || !(14.0..=46.0).contains(&y)))).count();
        assert!(far == 0 && deepest(&rest) < -9.0, "{far} {}", deepest(&rest));
    }

    #[test]
    fn roughing_comes_down_in_a_helix_and_waterline_keeps_off_a_wall() {
        // A block 40 × 40 × 20 standing on its base (the floor round it is 20 down).
        let mut tris = Vec::new();
        let mut quad = |a: [f64; 3], b: [f64; 3], c: [f64; 3], d: [f64; 3]| {
            tris.push([a, b, c]);
            tris.push([a, c, d]);
        };
        quad([0.0, 0.0, 20.0], [40.0, 0.0, 20.0], [40.0, 40.0, 20.0], [0.0, 40.0, 20.0]);
        quad([-20.0, -20.0, 0.0], [60.0, -20.0, 0.0], [60.0, -19.0, 0.0], [-20.0, -19.0, 0.0]);
        let map = SurfaceMap::from_triangles(&tris, 0.5).unwrap();
        let flat = Cutter { r: 5.0, corner: 0.0, half_angle: 0.0 };
        let rough = CamOp { tool: 1, diameter: 10.0, stepover: 0.5, step_down: 5.0, stock: 0.3, ..CamOp::new(CamKind::Rough3d) };
        let (m, _) = moves(&rough, &map, &flat).unwrap();
        // No straight plunge deeper than a millimetre: the way down turns round.
        let mut z_prev = 10.0;
        let mut xy_prev = (f64::NAN, f64::NAN);
        for mv in &m {
            match *mv {
                Move::Feed { x, y, z: Some(z), .. } => {
                    let (x, y) = (x.unwrap_or(xy_prev.0), y.unwrap_or(xy_prev.1));
                    if (x, y) == xy_prev {
                        // (Down off the block's top beside it is into what this level clears.)
                        assert!(z_prev - z < 1.01 || z_prev > -0.5, "a plunge of {} at {x},{y}", z_prev - z);
                    }
                    xy_prev = (x, y);
                    z_prev = z;
                }
                Move::Rapid { x, y, z } => {
                    xy_prev = (x.unwrap_or(xy_prev.0), y.unwrap_or(xy_prev.1));
                    if let Some(z) = z {
                        z_prev = z;
                    }
                }
                _ => {}
            }
        }
        // The waterline round the block: lower than the ball's radius under its top, every
        // point a tool's radius or more off its walls (higher up the ball rounds its edge).
        let ball = Cutter { r: 3.0, corner: 3.0, half_angle: 0.0 };
        let op = CamOp { tool: 4, diameter: 6.0, step_down: 2.0, stock: 0.0, ..CamOp::new(CamKind::Waterline3d) };
        let (w, _) = moves(&op, &map, &ball).unwrap();
        let mut n = 0;
        for mv in &w {
            if let Move::Feed { x: Some(x), y: Some(y), z: Some(z), .. } = *mv
                && z < -3.5
            {
                let dx = (0.0 - x).max(x - 40.0).max(0.0);
                let dy = (0.0 - y).max(y - 40.0).max(0.0);
                let d = (dx * dx + dy * dy).sqrt();
                assert!(d > 3.0 - 0.02, "{x},{y},{z}: {d} off the wall");
                n += 1;
            }
        }
        assert!(n > 50);
    }
}
