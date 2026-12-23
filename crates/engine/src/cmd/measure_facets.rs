//! The flat faces and sharp edges of a mesh body (an STL, OBJ or GLB file). Such a body is one
//! face without edges to the kernel, so nothing on it but the whole could be measured (owner:
//! "it only takes the face, not a line or a point"). Found from its triangles: neighbours that
//! lie flat with each other are one face, sides where the surface turns are edges, joined into
//! runs so that a hole's rim is one edge with a centre.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, Weak};

use solidcraft_geom::{Mesh, Vec3};

/// Larger meshes keep only their whole face: working it out would hold the pointer up.
const MAX_TRIANGLES: usize = 1_500_000;
/// Triangles turned less than this (degrees) from the first of a face belong to it.
const FLAT: f64 = 0.6;
/// The surface turning more than this over a side makes it an edge; more than the second one, an
/// edge that runs on into others.
const TURN: f64 = 5.0;
const SHARP: f64 = 28.0;

pub struct Facets {
    /// Per triangle, its flat face.
    pub face: Vec<u32>,
    pub edges: Vec<Vec<Vec3>>,
}

impl Facets {
    pub fn triangles<'a>(&'a self, m: &'a Mesh, face: u32) -> impl Iterator<Item = [Vec3; 3]> + 'a {
        m.triangles.iter().zip(&self.face).filter(move |(_, f)| **f == face).filter_map(|(t, _)| m.tri(t))
    }
}

/// The facets of `mesh` when it has no edges of its own; worked out once and kept while it is.
pub fn facets(mesh: &Arc<Mesh>) -> Option<Arc<Facets>> {
    type Kept = Vec<(Weak<Mesh>, Arc<Facets>)>;
    static KEPT: Mutex<Kept> = Mutex::new(Vec::new());
    if !mesh.edges.is_empty() || mesh.triangles.len() > MAX_TRIANGLES || mesh.triangles.is_empty() {
        return None;
    }
    if let Ok(k) = KEPT.lock()
        && let Some(f) = k.iter().find(|x| x.0.upgrade().is_some_and(|m| Arc::ptr_eq(&m, mesh)))
    {
        return Some(f.1.clone());
    }
    let made = Arc::new(work_out(mesh));
    if let Ok(mut k) = KEPT.lock() {
        k.retain(|x| x.0.strong_count() > 0);
        if k.len() >= 64 {
            k.remove(0);
        }
        k.push((Arc::downgrade(mesh), made.clone()));
    }
    Some(made)
}

fn work_out(m: &Mesh) -> Facets {
    let mut ids: HashMap<[u64; 3], u32> = HashMap::new();
    let mut points: Vec<Vec3> = Vec::new();
    let mut tris: Vec<[u32; 3]> = Vec::with_capacity(m.triangles.len());
    for t in &m.triangles {
        tris.push(t.map(|i| {
            let p = m.positions.get(i as usize).copied().unwrap_or_default();
            *ids.entry([(p.x + 0.0).to_bits(), (p.y + 0.0).to_bits(), (p.z + 0.0).to_bits()]).or_insert_with(|| {
                points.push(p);
                points.len() as u32 - 1
            })
        }));
    }
    let at = |i: u32| points.get(i as usize).copied().unwrap_or_default();
    let normals: Vec<Option<Vec3>> = tris.iter().map(|t| (at(t[1]) - at(t[0])).cross(at(t[2]) - at(t[0])).normalized()).collect();
    let mut sides: HashMap<(u32, u32), Vec<u32>> = HashMap::with_capacity(tris.len() * 3 / 2);
    for (i, t) in tris.iter().enumerate() {
        for (a, b) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
            if a != b {
                sides.entry((a.min(b), a.max(b))).or_default().push(i as u32);
            }
        }
    }
    let normal = |i: u32| normals.get(i as usize).copied().flatten();
    let flat = FLAT.to_radians().cos();
    let mut face = vec![u32::MAX; tris.len()];
    let mut faces = 0;
    let mut todo: Vec<u32> = Vec::new();
    for start in 0..tris.len() {
        if face[start] != u32::MAX {
            continue;
        }
        face[start] = faces;
        let first = normal(start as u32);
        todo.push(start as u32);
        while let Some(i) = todo.pop() {
            let Some(t) = tris.get(i as usize) else { continue };
            for (a, b) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
                for j in sides.get(&(a.min(b), a.max(b))).into_iter().flatten() {
                    let Some(f) = face.get_mut(*j as usize).filter(|f| **f == u32::MAX) else { continue };
                    // A sliver without a normal goes with whatever it touches.
                    let same = match (first, normal(*j)) {
                        (Some(x), Some(y)) => x.dot(y) > flat,
                        _ => true,
                    };
                    if same {
                        *f = faces;
                        todo.push(*j);
                    }
                }
            }
        }
        faces += 1;
    }
    // Sides where the surface turns, or ends.
    let (turn, sharp) = (TURN.to_radians().cos(), SHARP.to_radians().cos());
    let mut lines: Vec<((u32, u32), bool)> = sides
        .iter()
        .filter_map(|(s, on)| match on.as_slice() {
            [a, b] => {
                let c = normal(*a)?.dot(normal(*b)?);
                (c < turn).then_some((*s, c < sharp))
            }
            _ => Some((*s, true)),
        })
        .collect();
    lines.sort_unstable_by_key(|x| x.0);
    let mut edges = joined(&lines.iter().filter(|x| x.1).map(|x| x.0).collect::<Vec<_>>(), &at);
    edges.extend(joined(&lines.iter().filter(|x| !x.1).map(|x| x.0).collect::<Vec<_>>(), &at));
    Facets { face, edges }
}

/// Two sides of lengths `l` and `k` with cosine `c` between them are one arc's when neither
/// alone would turn much more than it may: a long side against a short one is a line that ends.
fn even(l: f64, k: f64, c: f64) -> bool {
    let turn = c.clamp(-1.0, 1.0).acos();
    turn * l.max(k) / (0.5 * (l + k)) < 45f64.to_radians()
}

/// Sides joined end to end where just two meet and run on: straight on, or round in even steps.
fn joined(sides: &[(u32, u32)], at: &dyn Fn(u32) -> Vec3) -> Vec<Vec<Vec3>> {
    let mut ends: HashMap<u32, Vec<usize>> = HashMap::new();
    for (i, (a, b)) in sides.iter().enumerate() {
        ends.entry(*a).or_default().push(i);
        ends.entry(*b).or_default().push(i);
    }
    // The side that goes on past `v` from side `i`.
    let next = |i: usize, v: u32| -> Option<(usize, u32)> {
        let list = ends.get(&v)?;
        let [x, y] = list[..] else { return None };
        let j = if x == i { y } else { x };
        let (s, t) = (sides.get(i)?, sides.get(j)?);
        let from = if s.0 == v { s.1 } else { s.0 };
        let to = if t.0 == v { t.1 } else { t.0 };
        let (u, w) = (at(v) - at(from), at(to) - at(v));
        let (l, k) = (u.len(), w.len());
        let c = u.dot(w) / (l * k).max(1e-300);
        let straight = c > 0.5f64.to_radians().cos();
        let round = c > 40f64.to_radians().cos() && l.max(k) < 6.0 * l.min(k) && even(l, k, c);
        (straight || round).then_some((j, to))
    };
    let mut done = vec![false; sides.len()];
    let mut out = Vec::new();
    for i in 0..sides.len() {
        if done[i] {
            continue;
        }
        done[i] = true;
        let Some((a, b)) = sides.get(i).copied() else { continue };
        let mut run = std::collections::VecDeque::from([a, b]);
        for back in [false, true] {
            let (mut s, mut v) = (i, if back { a } else { b });
            while let Some((j, to)) = next(s, v) {
                if done.get(j).copied().unwrap_or(true) {
                    break;
                }
                done[j] = true;
                if back { run.push_front(to) } else { run.push_back(to) };
                (s, v) = (j, to);
            }
        }
        // Points along a straight run say nothing.
        let pts: Vec<Vec3> = run.iter().map(|v| at(*v)).collect();
        let bent = |w: &[Vec3]| (w[1] - w[0]).cross(w[2] - w[1]).len() > 1e-4 * (w[1] - w[0]).len() * (w[2] - w[1]).len();
        if pts.windows(3).any(bent) {
            out.push(pts);
        } else if let (Some(p), Some(q)) = (pts.first(), pts.last()) {
            out.push(vec![*p, *q]);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::Session;

    /// A plate with a hole, saved as an STL and opened again.
    fn plate() -> Session {
        let mut s = Session::default();
        let mut run = |id: &str, p: serde_json::Value| s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"));
        run("solid.box", json!({"corner": [0, 0, 0], "length": 60, "width": 40, "height": 10, "body_name": "P"}));
        run("solid.hole", json!({"body": "P", "position": [20, 20, 10], "diameter": 12, "through": true}));
        let path = std::env::temp_dir().join(format!("facets-{}.stl", std::process::id())).to_string_lossy().to_string();
        run("file.export", json!({"path": path}));
        let mut t = Session::default();
        t.execute("file.insert_mesh", &json!({"path": path})).unwrap();
        std::fs::remove_file(&path).ok();
        t
    }

    /// Owner: on such a part only the face could be picked. Its corners, edges, flat faces and
    /// holes are measured like any other part's.
    #[test]
    fn a_mesh_part_is_measured_by_its_edges_faces_and_holes() {
        let s = plate();
        let st = s.world_state();
        let b = &st.bodies[0];
        let m = b.mesh();
        assert!(m.edges.is_empty(), "this is a mesh");
        let f = facets(&m).unwrap();
        assert!(Arc::ptr_eq(&f, &facets(&m).unwrap()));
        let long: Vec<usize> = (0..f.edges.len()).filter(|i| f.edges[*i].len() == 2 && (f.edges[*i][0].dist(f.edges[*i][1]) - 60.0).abs() < 1e-6).collect();
        assert_eq!(long.len(), 4);
        let rims: Vec<usize> = (0..f.edges.len()).filter(|i| f.edges[*i].len() > 8).collect();
        assert_eq!(rims.len(), 2, "{:?}", f.edges.iter().map(Vec::len).collect::<Vec<_>>());
        let edge = |i: usize| json!({"type": "edge", "body": b.name, "index": i, "point": f.edges[i][0]});
        let m1 = crate::cmd::measure_items(&s, &json!([edge(rims[0])])).unwrap();
        assert!((m1["diameter"].as_f64().unwrap() - 12.0).abs() < 0.05, "{m1}");
        let m2 = crate::cmd::measure_items(&s, &json!([edge(rims[0]), edge(long[0])])).unwrap();
        assert!(m2["center_distance"].as_f64().is_some(), "{m2}");
        // Its two big flat faces: 10 apart and level.
        let level = |z: f64| {
            let k = m.triangles.iter().position(|t| m.tri(t).unwrap().iter().all(|p| (p.z - z).abs() < 1e-9)).unwrap();
            json!({"type": "face", "body": b.name, "index": f.face[k] + 1, "point": m.tri(&m.triangles[k]).unwrap()[0]})
        };
        let m3 = crate::cmd::measure_items(&s, &json!([level(0.0), level(10.0)])).unwrap();
        assert!((m3["distance_mm"].as_f64().unwrap() - 10.0).abs() < 1e-6, "{m3}");
        assert!((m3["items"][0]["area_mm2"].as_f64().unwrap() - (2400.0 - 113.1)).abs() < 2.0, "{m3}");
    }
}
