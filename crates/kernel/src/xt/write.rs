//! Parasolid XT export: the bodies are first written as STEP (so faces are merged and surfaces
//! recognised exactly as in a STEP export) and restated node by node, in metres, as schema
//! 12006 that every later Parasolid reads.
//!
//! Parasolid has no seam edges on cylinders, cones, spheres and tori: ours are left out, which
//! turns the loop along a seam into two rings.

use std::collections::HashMap;
use std::rc::Rc;

use super::read::Spl;
use super::{Def, Node, base, width};
use crate::iges_in::{V3, add, dot, mul, norm, sub, unit};
use crate::iges_out::{S, colours, cross, curve_start, spline};
use crate::step_in::p21::{self, Param};
use crate::step_out::{AnalyticKind, analytic_bspline, analytic_revolution};
use crate::{ExportBody, KernelError, Result, StepHeader};

const M: f64 = 1e-3;

fn fail(s: impl Into<String>) -> KernelError {
    KernelError::Failed(format!("Parasolid export: {}", s.into()))
}

struct W {
    defs: HashMap<u16, Rc<Def>>,
    nodes: Vec<Node>,
    ids: f64,
    /// Definitions of the name and colour attributes, once used.
    attr: [usize; 2],
}

impl W {
    /// A node with everything null; its index.
    fn node(&mut self, kind: u16, var: usize) -> Result<usize> {
        let def = self.defs.get(&kind).ok_or_else(|| fail(format!("no node type {kind}")))?.clone();
        let mut vals = Vec::new();
        for f in &def.fields {
            let n = width(f.ty) * if f.count == 1 { var } else { f.count.max(1) };
            let null = match f.ty {
                b'f' | b'v' | b'h' | b'i' | b'b' => f64::NAN,
                b'c' => f64::from(b'?'),
                _ => 0.0,
            };
            vals.extend(std::iter::repeat_n(null, n));
        }
        self.nodes.push(Node { kind, def, var, vals });
        let i = self.nodes.len();
        self.ids += 1.0;
        let id = self.ids;
        self.set(i, "node_id", &[id]);
        self.set(i, "sense", &[f64::from(b'+')]);
        Ok(i)
    }
    fn set(&mut self, i: usize, name: &str, v: &[f64]) {
        if let Some(n) = i.checked_sub(1).and_then(|i| self.nodes.get_mut(i)) {
            n.set(name, v);
        }
    }
    fn ptr(&mut self, i: usize, name: &str, to: usize) {
        self.set(i, name, &[to as f64]);
    }
    fn sense(&mut self, i: usize, plus: bool) {
        self.set(i, "sense", &[f64::from(if plus { b'+' } else { b'-' })]);
    }
    fn point(&mut self, i: usize, name: &str, p: V3) {
        self.set(i, name, &mul(p, M));
    }
    /// Link nodes both ways and return the first.
    fn chain(&mut self, list: &[usize], next: &str, previous: &str) -> usize {
        for w in list.windows(2) {
            self.ptr(w[0], next, w[1]);
            self.ptr(w[1], previous, w[0]);
        }
        list.first().copied().unwrap_or(0)
    }
    fn array(&mut self, kind: u16, name: &str, v: &[f64]) -> Result<usize> {
        let i = self.node(kind, v.len())?;
        self.set(i, name, v);
        Ok(i)
    }
    fn text(&mut self, kind: u16, name: &str, s: &str) -> Result<usize> {
        self.array(kind, name, &s.bytes().map(f64::from).collect::<Vec<_>>())
    }

    /// Put a name (0) or colour (1) on a node.
    fn attribute(&mut self, which: usize, owner: usize, value: usize) -> Result<usize> {
        if self.attr.get(which) == Some(&0) {
            // The system attributes of the format reference: token, legal owners, field types.
            let (name, token, owners, field) = if which == 0 {
                ("SDL/TYSA_NAME", 8017.0, [1., 1., 1., 1., 1., 1., 1., 1., 1., 1., 1., 1., 0., 0.], 3.0)
            } else {
                ("SDL/TYSA_COLOUR", 8001.0, [0., 0., 0., 0., 1., 0., 1., 0., 0., 0., 0., 0., 0., 0.], 2.0)
            };
            let id = self.text(79, "string", name)?;
            let d = self.node(80, 1)?;
            self.ptr(d, "identifier", id);
            self.set(d, "type_id", &[token]);
            self.set(d, "actions", &[0., 0., 0., 0., 3., 5., 0., 0.]);
            self.set(d, "legal_owners", &owners);
            self.set(d, "fields", &[field]);
            if let Some(a) = self.attr.get_mut(which) {
                *a = d;
            }
        }
        let a = self.node(81, 1)?;
        let def = self.attr.get(which).copied().unwrap_or(0);
        self.ptr(a, "definition", def);
        self.ptr(a, "owner", owner);
        self.ptr(a, "fields", value);
        self.ptr(owner, "attributes_features", a);
        Ok(a)
    }

    /// Distinct knots and multiplicities as nodes: (count, multiplicities, knots).
    fn knots(&mut self, k: &[f64]) -> Result<(f64, usize, usize)> {
        let mut m: Vec<f64> = Vec::new();
        let mut d: Vec<f64> = Vec::new();
        for x in k {
            if d.last() == Some(x) {
                if let Some(n) = m.last_mut() {
                    *n += 1.0;
                }
            } else {
                d.push(*x);
                m.push(1.0);
            }
        }
        Ok((d.len() as f64, self.array(127, "mult", &m)?, self.array(128, "knots", &d)?))
    }
    fn b_surface(&mut self, n: &Grid) -> Result<usize> {
        let (nu, nv) = (n.pts.len(), n.pts.first().map_or(0, Vec::len));
        if nu == 0 || nv == 0 || n.pts.iter().any(|r| r.len() != nv) {
            return Err(fail("ragged B-spline surface"));
        }
        let w0 = n.pts.first().and_then(|r| r.first()).map_or(1.0, |c| c.1);
        let rational = n.pts.iter().flatten().any(|c| (c.1 - w0).abs() > 1e-12);
        let vals: Vec<f64> = n.pts.iter().flatten().flat_map(|(p, w)| vertex(*p, *w, rational)).collect();
        let v = self.array(45, "vertices", &vals)?;
        let ((cu, mu, ku), (cv, mv, kv)) = (self.knots(&n.knots[0])?, self.knots(&n.knots[1])?);
        let b = self.node(126, 0)?;
        self.set(b, "u_degree", &[n.deg[0] as f64]);
        self.set(b, "v_degree", &[n.deg[1] as f64]);
        self.set(b, "n_u_vertices", &[nu as f64]);
        self.set(b, "n_v_vertices", &[nv as f64]);
        self.set(b, "u_knot_type", &[1.0]);
        self.set(b, "v_knot_type", &[1.0]);
        self.set(b, "n_u_knots", &[cu]);
        self.set(b, "n_v_knots", &[cv]);
        self.set(b, "rational", &[f64::from(u8::from(rational))]);
        let gap = |a: Option<&Vec<(V3, f64)>>, b: Option<&Vec<(V3, f64)>>| match (a, b) {
            (Some(a), Some(b)) => a.iter().zip(b).all(|(a, b)| norm(sub(a.0, b.0)) < 1e-6),
            _ => false,
        };
        self.set(b, "u_closed", &[f64::from(u8::from(gap(n.pts.first(), n.pts.last())))]);
        let closed_v = n.pts.iter().all(|r| matches!((r.first(), r.last()), (Some(a), Some(b)) if norm(sub(a.0, b.0)) < 1e-6));
        self.set(b, "v_closed", &[f64::from(u8::from(closed_v))]);
        self.set(b, "surface_form", &[1.0]);
        self.set(b, "vertex_dim", &[if rational { 4.0 } else { 3.0 }]);
        self.ptr(b, "bspline_vertices", v);
        self.ptr(b, "u_knot_mult", mu);
        self.ptr(b, "v_knot_mult", mv);
        self.ptr(b, "u_knots", ku);
        self.ptr(b, "v_knots", kv);
        let s = self.node(124, 0)?;
        self.ptr(s, "nurbs", b);
        Ok(s)
    }
    fn b_curve(&mut self, c: &Bar) -> Result<usize> {
        let w0 = c.pts.first().map_or(1.0, |c| c.1);
        let rational = c.pts.iter().any(|c| (c.1 - w0).abs() > 1e-12);
        let vals: Vec<f64> = c.pts.iter().flat_map(|(p, w)| vertex(*p, *w, rational)).collect();
        let v = self.array(45, "vertices", &vals)?;
        let (n, m, k) = self.knots(&c.knots)?;
        let b = self.node(136, 0)?;
        self.set(b, "degree", &[c.deg as f64]);
        self.set(b, "n_vertices", &[c.pts.len() as f64]);
        self.set(b, "vertex_dim", &[if rational { 4.0 } else { 3.0 }]);
        self.set(b, "n_knots", &[n]);
        self.set(b, "knot_type", &[1.0]);
        let closed = matches!((c.pts.first(), c.pts.last()), (Some(a), Some(b)) if norm(sub(a.0, b.0)) < 1e-6);
        self.set(b, "closed", &[f64::from(u8::from(closed))]);
        self.set(b, "rational", &[f64::from(u8::from(rational))]);
        self.set(b, "curve_form", &[1.0]);
        self.ptr(b, "bspline_vertices", v);
        self.ptr(b, "knot_mult", m);
        self.ptr(b, "knots", k);
        let s = self.node(134, 0)?;
        self.ptr(s, "nurbs", b);
        Ok(s)
    }
}

/// A control point as stored: metres, times its weight when rational.
fn vertex(p: V3, w: f64, rational: bool) -> Vec<f64> {
    let q = mul(p, M);
    if rational { vec![q[0] * w, q[1] * w, q[2] * w, w] } else { q.to_vec() }
}

/// A B-spline curve: points (mm) with weights.
struct Bar {
    deg: usize,
    knots: Vec<f64>,
    pts: Vec<(V3, f64)>,
}

/// A B-spline surface: rows along u.
struct Grid {
    deg: [usize; 2],
    knots: [Vec<f64>; 2],
    pts: Vec<Vec<(V3, f64)>>,
}

fn weighted(row: &[V3], w: Option<&Vec<f64>>) -> Vec<(V3, f64)> {
    row.iter().enumerate().map(|(i, p)| (*p, w.and_then(|w| w.get(i)).copied().unwrap_or(1.0))).collect()
}

/// A whole turn as nine points: factors of the x and y directions, and weights.
fn turn() -> (Vec<f64>, Vec<([f64; 2], f64)>) {
    let h = std::f64::consts::FRAC_1_SQRT_2;
    let c = [[1., 0.], [1., 1.], [0., 1.], [-1., 1.], [-1., 0.], [-1., -1.], [0., -1.], [1., -1.], [1., 0.]];
    let q = std::f64::consts::FRAC_PI_2;
    let knots = [0., 0., 0., 1., 1., 2., 2., 3., 3., 4., 4., 4.].map(|k| k * q).to_vec();
    (knots, c.iter().enumerate().map(|(i, c)| (*c, if i % 2 == 1 { h } else { 1.0 })).collect())
}

/// A STEP curve as a B-spline (a line over its vector, a circle or ellipse whole).
fn as_spline(s: &S, id: u64) -> Result<Bar> {
    let e = s.e(id)?;
    let p = e.params();
    match e.name() {
        "LINE" => {
            let o = s.point(s.r(p.get(1))?)?;
            let v = s.e(s.r(p.get(2))?)?;
            let d = mul(s.dir(s.r(v.params().get(1))?)?, s.f(v.params().get(2))?);
            Ok(Bar { deg: 1, knots: vec![0., 0., 1., 1.], pts: vec![(o, 1.0), (add(o, d), 1.0)] })
        }
        "CIRCLE" | "ELLIPSE" => {
            let (o, z, x) = s.placement(s.r(p.get(1))?)?;
            let (a, b) = (s.f(p.get(2))?, if e.name() == "CIRCLE" { s.f(p.get(2))? } else { s.f(p.get(3))? });
            let y = cross(z, x);
            let (knots, t) = turn();
            Ok(Bar { deg: 2, knots, pts: t.iter().map(|(c, w)| (add(o, add(mul(x, c[0] * a), mul(y, c[1] * b))), *w)).collect() })
        }
        _ => {
            let sp = spline(s, e, false)?;
            match (sp.pts.first(), sp.knots.first(), sp.deg.first()) {
                (Some(pts), Some(k), Some(d)) => {
                    Ok(Bar { deg: *d, knots: k.clone(), pts: weighted(pts, sp.weights.as_ref().and_then(|w| w.first())) })
                }
                _ => Err(fail("empty curve")),
            }
        }
    }
}

fn curve(w: &mut W, s: &S, id: u64) -> Result<usize> {
    let e = s.e(id)?;
    let p = e.params();
    match e.name() {
        "LINE" => {
            let i = w.node(30, 0)?;
            let v = s.e(s.r(p.get(2))?)?;
            w.point(i, "pvec", s.point(s.r(p.get(1))?)?);
            w.set(i, "direction", &s.dir(s.r(v.params().get(1))?)?);
            Ok(i)
        }
        "CIRCLE" | "ELLIPSE" => {
            let (o, z, x) = s.placement(s.r(p.get(1))?)?;
            let a = s.f(p.get(2))?;
            let round = e.name() == "CIRCLE";
            let i = w.node(if round { 31 } else { 32 }, 0)?;
            w.point(i, "centre", o);
            w.set(i, "normal", &z);
            if round {
                w.set(i, "radius", &[a * M]);
                w.set(i, "x_axis", &x);
            } else {
                // The major radius lies along x; a quarter turn keeps the direction.
                let b = s.f(p.get(3))?;
                let (x, a, b) = if a >= b { (x, a, b) } else { (cross(z, x), b, a) };
                w.set(i, "x_axis", &x);
                w.set(i, "major_radius", &[a * M]);
                w.set(i, "minor_radius", &[b * M]);
            }
            Ok(i)
        }
        _ => {
            let b = as_spline(s, id)?;
            match simple(&b) {
                Some(Simple::Line(o, d)) => {
                    let i = w.node(30, 0)?;
                    w.point(i, "pvec", o);
                    w.set(i, "direction", &d);
                    Ok(i)
                }
                Some(Simple::Circle(o, z, x, r)) => {
                    let i = w.node(31, 0)?;
                    w.point(i, "centre", o);
                    w.set(i, "normal", &z);
                    w.set(i, "x_axis", &x);
                    w.set(i, "radius", &[r * M]);
                    Ok(i)
                }
                None => w.b_curve(&b),
            }
        }
    }
}

/// What a B-spline curve really is.
enum Simple {
    /// A point and the direction it runs.
    Line(V3, V3),
    /// Centre, the normal it runs counter-clockwise about, the way to its start, and radius.
    Circle(V3, V3, V3, f64),
}

/// The straight line or circle a B-spline curve lies on, run through the same way.
fn simple(b: &Bar) -> Option<Simple> {
    let c = Spl { deg: b.deg, knots: b.knots.clone(), ctrl: b.pts.iter().map(|(p, w)| [p[0] * w, p[1] * w, p[2] * w, *w]).collect() };
    let (t0, t1) = c.range();
    const N: usize = 48;
    let pts: Vec<V3> = (0..=N).map(|i| c.at(t0 + (t1 - t0) * i as f64 / N as f64)).collect::<Option<_>>()?;
    let (a, z) = (*pts.first()?, *pts.last()?);
    let tol = 1e-7 * (1.0 + pts.iter().map(|p| norm(sub(*p, a))).fold(0.0, f64::max));
    if let Some(d) = unit(sub(z, a)) {
        let along: Vec<f64> = pts.iter().map(|p| dot(sub(*p, a), d)).collect();
        if pts.iter().zip(&along).all(|(p, h)| norm(sub(sub(*p, a), mul(d, *h))) <= tol) {
            return along.windows(2).all(|w| w[1] > w[0]).then_some(Simple::Line(a, d));
        }
    }
    let (p, q) = (sub(*pts.get(N / 3)?, a), sub(*pts.get(2 * N / 3)?, a));
    let n = cross(p, q);
    let nn = dot(n, n);
    if nn < 1e-20 {
        return None;
    }
    let to = mul(add(mul(cross(n, p), dot(q, q)), mul(cross(q, n), dot(p, p))), 0.5 / nn);
    let (o, r, n) = (add(a, to), norm(to), unit(n)?);
    let x = unit(sub(a, o))?;
    let y = cross(n, x);
    if r > 1e5 || pts.iter().any(|p| (norm(sub(*p, o)) - r).abs() > tol || dot(sub(*p, o), n).abs() > tol) {
        return None;
    }
    // Once round at most, never back.
    let mut turned = 0.0;
    for w in pts.windows(2) {
        let at = |p: V3| dot(sub(p, o), y).atan2(dot(sub(p, o), x));
        let mut step = at(w[1]) - at(w[0]);
        if step < -std::f64::consts::PI {
            step += std::f64::consts::TAU;
        }
        if step <= 0.0 {
            return None;
        }
        turned += step;
    }
    (turned < std::f64::consts::TAU + 1e-6).then_some(Simple::Circle(o, n, x, r))
}

/// Is this a surface whose seam Parasolid leaves out?
fn seamless(s: &S, id: u64) -> bool {
    s.ex.get(id).is_some_and(|e| matches!(e.name(), "CYLINDRICAL_SURFACE" | "CONICAL_SURFACE" | "SPHERICAL_SURFACE" | "TOROIDAL_SURFACE"))
}

/// A surface node, and whether its natural normal is the STEP surface's. Cylinders, cones and
/// the like that arrive as B-splines are written as what they are: exact, and still a hole or a
/// shaft to the program that opens the file.
fn surface(w: &mut W, s: &S, id: u64, near: &[V3]) -> Result<(usize, bool)> {
    let e = s.e(id)?;
    let found = if e.name() == "SURFACE_OF_REVOLUTION" { analytic_revolution(s.ex, e) } else { analytic_bspline(s.ex, e) };
    let Some(a) = found else { return Ok((given_surface(w, s, id, near)?, true)) };
    let (kind, at, origin, axis, x) = match a.kind {
        AnalyticKind::Plane { o, z, x } => (50, "pvec", o, ("normal", z), x),
        AnalyticKind::Cylinder { o, z, x, .. } => (51, "pvec", o, ("axis", z), x),
        AnalyticKind::Cone { o, z, x, .. } => (52, "pvec", o, ("axis", z), x),
        AnalyticKind::Sphere { o, z, x, .. } => (53, "centre", o, ("axis", z), x),
        AnalyticKind::Torus { o, z, x, .. } => (54, "centre", o, ("axis", z), x),
        AnalyticKind::HornTorus { .. } => return Ok((given_surface(w, s, id, near)?, true)),
    };
    let x = sub(x, mul(axis.1, dot(x, axis.1)));
    let Some(x) = unit(x) else { return Ok((given_surface(w, s, id, near)?, true)) };
    let i = w.node(kind, 0)?;
    w.point(i, at, origin);
    w.set(i, axis.0, &axis.1);
    w.set(i, "x_axis", &x);
    match a.kind {
        AnalyticKind::Cylinder { r, .. } | AnalyticKind::Sphere { r, .. } => w.set(i, "radius", &[r * M]),
        AnalyticKind::Cone { r, angle, .. } => {
            w.set(i, "radius", &[r * M]);
            w.set(i, "sin_half_angle", &[angle.sin()]);
            w.set(i, "cos_half_angle", &[angle.cos()]);
        }
        AnalyticKind::Torus { big, small, .. } => {
            w.set(i, "major_radius", &[big * M]);
            w.set(i, "minor_radius", &[small * M]);
        }
        _ => {}
    }
    Ok((i, !a.flip))
}

/// A surface as the STEP text has it, its natural normal the STEP one. `near` are points on its
/// face.
fn given_surface(w: &mut W, s: &S, id: u64, near: &[V3]) -> Result<usize> {
    let e = s.e(id)?;
    let p = e.params();
    let len = |i: usize| s.f(p.get(i)).map(|x| x * M);
    match e.name() {
        "PLANE" => {
            let (o, z, x) = s.placement(s.r(p.get(1))?)?;
            let i = w.node(50, 0)?;
            w.point(i, "pvec", o);
            w.set(i, "normal", &z);
            w.set(i, "x_axis", &x);
            Ok(i)
        }
        "CYLINDRICAL_SURFACE" => {
            let (o, z, x) = s.placement(s.r(p.get(1))?)?;
            let i = w.node(51, 0)?;
            w.point(i, "pvec", o);
            w.set(i, "axis", &z);
            w.set(i, "radius", &[len(2)?]);
            w.set(i, "x_axis", &x);
            Ok(i)
        }
        "CONICAL_SURFACE" => {
            let (o, z, x) = s.placement(s.r(p.get(1))?)?;
            let a = s.f(p.get(3))?;
            let i = w.node(52, 0)?;
            w.point(i, "pvec", o);
            // The stored axis points the way the cone widens. The format reference has it the other
            // way round, but NX shows such a face broken.
            w.set(i, "axis", &if a > 0.0 { z } else { mul(z, -1.0) });
            w.set(i, "radius", &[len(2)?]);
            w.set(i, "sin_half_angle", &[a.abs().sin()]);
            w.set(i, "cos_half_angle", &[a.abs().cos()]);
            w.set(i, "x_axis", &x);
            Ok(i)
        }
        "SPHERICAL_SURFACE" => {
            let (o, z, x) = s.placement(s.r(p.get(1))?)?;
            let i = w.node(53, 0)?;
            w.point(i, "centre", o);
            w.set(i, "radius", &[len(2)?]);
            w.set(i, "axis", &z);
            w.set(i, "x_axis", &x);
            Ok(i)
        }
        "TOROIDAL_SURFACE" => {
            let (o, z, x) = s.placement(s.r(p.get(1))?)?;
            let i = w.node(54, 0)?;
            w.point(i, "centre", o);
            w.set(i, "axis", &z);
            w.set(i, "major_radius", &[len(2)?]);
            w.set(i, "minor_radius", &[len(3)?]);
            w.set(i, "x_axis", &x);
            Ok(i)
        }
        "SURFACE_OF_REVOLUTION" => {
            let c = as_spline(s, s.r(p.get(1))?)?;
            let ax = s.e(s.r(p.get(2))?)?;
            let o = s.point(s.r(ax.params().get(1))?)?;
            let z = s.dir(s.r(ax.params().get(2))?)?;
            let (ku, t) = turn();
            let pts = t
                .iter()
                .map(|(k, wu)| {
                    c.pts
                        .iter()
                        .map(|(q, wv)| {
                            let d = sub(*q, o);
                            let h = mul(z, dot(d, z));
                            let x = sub(d, h);
                            (add(o, add(h, add(mul(x, k[0]), mul(cross(z, x), k[1])))), wu * wv)
                        })
                        .collect()
                })
                .collect();
            w.b_surface(&Grid { deg: [2, c.deg], knots: [ku, c.knots], pts })
        }
        "SURFACE_OF_LINEAR_EXTRUSION" => {
            let cid = s.r(p.get(1))?;
            let c = as_spline(s, cid)?;
            let v = s.e(s.r(p.get(2))?)?;
            let d = s.dir(s.r(v.params().get(1))?)?;
            let start = curve_start(s, cid)?;
            // Long enough for the face, along the sweep and whatever way the section leans.
            let lean = c.pts.iter().map(|(q, _)| dot(sub(*q, start), d)).fold((0.0_f64, 0.0_f64), |a, x| (a.0.min(x), a.1.max(x)));
            let (lo, hi) = near.iter().map(|q| dot(sub(*q, start), d)).fold((f64::INFINITY, f64::NEG_INFINITY), |a, x| (a.0.min(x), a.1.max(x)));
            if !(lo.is_finite() && hi.is_finite()) {
                return Err(fail("a swept face without edges"));
            }
            let (lo, hi) = (lo - lean.1 - 1e-3, hi - lean.0 + 1e-3);
            let pts = c.pts.iter().map(|(q, w)| vec![(add(*q, mul(d, lo)), *w), (add(*q, mul(d, hi)), *w)]).collect();
            w.b_surface(&Grid { deg: [c.deg, 1], knots: [c.knots, vec![lo * M, lo * M, hi * M, hi * M]], pts })
        }
        _ if e.has("B_SPLINE_SURFACE") || e.name() == "B_SPLINE_SURFACE_WITH_KNOTS" => {
            let sp = spline(s, e, true)?;
            let ([du, dv], [ku, kv]) = (sp.deg.as_slice(), sp.knots.as_slice()) else { return Err(fail("bad B-spline surface")) };
            let pts = sp.pts.iter().enumerate().map(|(i, r)| weighted(r, sp.weights.as_ref().and_then(|w| w.get(i)))).collect();
            w.b_surface(&Grid { deg: [*du, *dv], knots: [ku.clone(), kv.clone()], pts })
        }
        n => Err(fail(format!("surface {n} is not written yet"))),
    }
}

/// A run round a face: (edge, along it).
type Run = Vec<(u64, bool)>;

/// Loops with the edges the face has on both sides taken out: a loop that runs along one twice
/// falls in two, two loops it joins become one.
fn unseam(mut loops: Vec<Run>) -> Vec<Run> {
    loop {
        let mut at: HashMap<u64, (usize, usize)> = HashMap::new();
        let mut twice = None;
        'find: for (i, l) in loops.iter().enumerate() {
            for (k, (e, _)) in l.iter().enumerate() {
                if let Some(first) = at.insert(*e, (i, k)) {
                    twice = Some((first, (i, k)));
                    break 'find;
                }
            }
        }
        let Some(((i, a), (j, b))) = twice else { return loops };
        if i == j {
            let l = loops.remove(i);
            let inner = l.get(a + 1..b).unwrap_or(&[]).to_vec();
            let mut outer = l.get(b + 1..).unwrap_or(&[]).to_vec();
            outer.extend(l.get(..a).unwrap_or(&[]));
            loops.extend([inner, outer].into_iter().filter(|l| !l.is_empty()));
        } else {
            let l2 = loops.remove(j);
            let l1 = loops.remove(i);
            let mut joined = l1.get(a + 1..).unwrap_or(&[]).to_vec();
            joined.extend(l1.get(..a).unwrap_or(&[]));
            joined.extend(l2.get(b + 1..).unwrap_or(&[]));
            joined.extend(l2.get(..b).unwrap_or(&[]));
            if !joined.is_empty() {
                loops.push(joined);
            }
        }
    }
}

/// A face read from the STEP text.
struct Face {
    id: u64,
    surface: u64,
    sense: bool,
    loops: Vec<Run>,
    /// Points on the surface that are corners without an edge (a cone's tip).
    tips: Vec<V3>,
    near: Vec<V3>,
}

struct Ends {
    v: [u64; 2],
    curve: u64,
    same: bool,
}

fn faces(s: &S, shell: u64, edges: &mut HashMap<u64, Ends>) -> Result<Vec<Face>> {
    let mut e = s.e(shell)?;
    let mut flip = false;
    if e.name().starts_with("ORIENTED_") {
        flip = !e.params().get(3).and_then(Param::as_bool).unwrap_or(true);
        e = s.e(s.r(e.params().get(2))?)?;
    }
    let mut out = Vec::new();
    for f in s.list(e.params().get(1))? {
        let id = s.r(Some(f))?;
        let fe = s.e(id)?;
        let surface = s.r(fe.params().get(2))?;
        let sense = fe.params().get(3).and_then(Param::as_bool).unwrap_or(true) != flip;
        let mut loops: Vec<Run> = Vec::new();
        for b in s.list(fe.params().get(1))? {
            let be = s.e(s.r(Some(b))?)?;
            let along = be.params().get(2).and_then(Param::as_bool).unwrap_or(true) != flip;
            let lp = s.e(s.r(be.params().get(1))?)?;
            if lp.name() != "EDGE_LOOP" {
                continue;
            }
            let mut l = Vec::new();
            for oe in s.list(lp.params().get(1))? {
                let oe = s.e(s.r(Some(oe))?)?;
                let ec = s.r(oe.params().get(3))?;
                let d = oe.params().get(4).and_then(Param::as_bool).unwrap_or(true);
                if !edges.contains_key(&ec) {
                    let q = s.e(ec)?;
                    let q = q.params();
                    edges.insert(
                        ec,
                        Ends { v: [s.r(q.get(1))?, s.r(q.get(2))?], curve: s.r(q.get(3))?, same: q.get(4).and_then(Param::as_bool).unwrap_or(true) },
                    );
                }
                l.push((ec, d));
            }
            if !along {
                l.reverse();
                for x in &mut l {
                    x.1 = !x.1;
                }
            }
            let outer = be.name() == "FACE_OUTER_BOUND";
            if outer { loops.insert(0, l) } else { loops.push(l) }
        }
        let mut near = Vec::new();
        let mut ends: Vec<u64> = Vec::new();
        for (ec, _) in loops.iter().flatten() {
            let Some(ed) = edges.get(ec) else { continue };
            for v in ed.v {
                near.push(s.vertex(v)?);
                if !ends.contains(&v) {
                    ends.push(v);
                }
            }
            near.extend(
                as_spline(s, ed.curve).ok().filter(|_| s.e(ed.curve).is_ok_and(|c| c.name() != "LINE")).into_iter().flat_map(|b| b.pts).map(|p| p.0),
            );
        }
        let mut tips = Vec::new();
        if seamless(s, surface) {
            loops = unseam(loops);
            if s.e(surface)?.name() == "CONICAL_SURFACE" {
                for v in ends {
                    let used = loops.iter().flatten().any(|(e, _)| edges.get(e).is_some_and(|e| e.v.contains(&v)));
                    if !used {
                        tips.push(s.vertex(v)?);
                    }
                }
            }
        }
        out.push(Face { id, surface, sense, loops, tips, near });
    }
    Ok(out)
}

/// One body: `shells` of a solid (the outer one first), or of a surface body.
fn body(
    w: &mut W,
    s: &S,
    b: usize,
    name: &str,
    shells: &[u64],
    solid: bool,
    colors: &HashMap<u64, [f32; 3]>,
    colour: Option<[f32; 3]>,
) -> Result<()> {
    w.set(b, "res_size", &[1000.0]);
    w.set(b, "res_linear", &[1e-8]);
    w.set(b, "state", &[1.0]);
    w.set(b, "body_type", &[if solid { 1.0 } else { 3.0 }]);
    w.set(b, "nom_geom_state", &[1.0]);
    // The space around first, then the material, then the space in each void.
    let void = |w: &mut W, kind: u8| -> Result<usize> {
        let r = w.node(19, 0)?;
        w.ptr(r, "body", b);
        w.set(r, "type", &[f64::from(kind)]);
        Ok(r)
    };
    let mut regions = vec![void(w, b'V')?];
    let inside = if solid { void(w, b'S')? } else { 0 };
    if solid {
        regions.push(inside);
    }
    let mut ends: HashMap<u64, Ends> = HashMap::new();
    let mut vertices: HashMap<u64, usize> = HashMap::new();
    let mut fins_at: HashMap<usize, Vec<usize>> = HashMap::new();
    let mut edge_ids: Vec<(u64, usize)> = Vec::new();
    let mut fins: HashMap<u64, Vec<(usize, bool)>> = HashMap::new();
    let (mut surfaces, mut curves, mut points) = (Vec::new(), Vec::new(), Vec::new());
    let mut vlist: Vec<usize> = Vec::new();
    let mut solid_shells = Vec::new();
    let place = |w: &mut W, p: V3, points: &mut Vec<usize>, vlist: &mut Vec<usize>| -> Result<usize> {
        let q = w.node(29, 0)?;
        w.point(q, "pvec", p);
        let v = w.node(18, 0)?;
        w.ptr(q, "owner", v);
        w.ptr(v, "point", q);
        w.ptr(v, "owner", b);
        points.push(q);
        vlist.push(v);
        Ok(v)
    };
    let lists: Vec<Vec<Face>> = shells.iter().map(|sid| faces(s, *sid, &mut ends)).collect::<Result<_>>()?;
    let mut at: HashMap<u64, std::collections::HashSet<u64>> = HashMap::new();
    for ec in lists.iter().flatten().flat_map(|f| f.loops.iter().flatten()).map(|x| x.0) {
        for v in ends.get(&ec).map(|e| e.v).unwrap_or_default() {
            at.entry(v).or_default().insert(ec);
        }
    }
    let rings: std::collections::HashSet<u64> =
        at.iter().filter(|(_, e)| e.len() == 1 && e.iter().all(|e| ends.get(e).is_some_and(|e| e.v[0] == e.v[1]))).map(|(v, _)| *v).collect();
    for (k, list) in lists.iter().enumerate() {
        // The shell on the material's side has the faces' backs, the one outside their fronts.
        let front = w.node(13, 0)?;
        let back = if solid { w.node(13, 0)? } else { front };
        w.ptr(back, "body", b);
        if solid {
            let r = if k == 0 {
                regions[0]
            } else {
                let r = void(w, b'V')?;
                regions.push(r);
                r
            };
            w.ptr(r, "shell", front);
            w.ptr(front, "region", r);
            w.ptr(back, "region", inside);
            solid_shells.push(back);
        } else {
            w.ptr(front, "region", regions[0]);
            solid_shells.push(front);
        }
        let mut fl = Vec::new();
        for f in list {
            let n = w.node(14, 0)?;
            let (sf, same) = surface(w, s, f.surface, &f.near)?;
            w.ptr(sf, "owner", n);
            surfaces.push(sf);
            w.ptr(n, "surface", sf);
            w.sense(n, f.sense == same);
            w.ptr(n, "shell", back);
            w.ptr(n, "front_shell", front);
            if let Some(c) = colors.get(&f.id).copied().or(colour) {
                let v = w.array(83, "values", &c.map(f64::from))?;
                w.attribute(1, n, v)?;
            }
            let mut ll = Vec::new();
            for l in &f.loops {
                let lp = w.node(15, 0)?;
                w.ptr(lp, "face", n);
                let mut run = Vec::new();
                for (ec, d) in l {
                    let e = ends.get(ec).ok_or_else(|| fail("lost an edge"))?;
                    let to = e.v[usize::from(*d)];
                    let v = match vertices.get(&to) {
                        // A closed edge alone at its vertex is a ring: Parasolid keeps no vertex there.
                        _ if rings.contains(&to) => 0,
                        Some(v) => *v,
                        None => {
                            let v = place(w, s.vertex(to)?, &mut points, &mut vlist)?;
                            vertices.insert(to, v);
                            v
                        }
                    };
                    let i = w.node(17, 0)?;
                    w.ptr(i, "loop", lp);
                    w.ptr(i, "vertex", v);
                    w.sense(i, *d);
                    if v != 0 {
                        fins_at.entry(v).or_default().push(i);
                    }
                    let uses = fins.entry(*ec).or_default();
                    if uses.is_empty() {
                        edge_ids.push((*ec, 0));
                    }
                    uses.push((i, *d));
                    run.push(i);
                }
                for (a, i) in run.iter().enumerate() {
                    let next = run.get((a + 1) % run.len()).copied().unwrap_or(*i);
                    w.ptr(*i, "forward", next);
                    w.ptr(next, "backward", *i);
                }
                w.ptr(lp, "halfedge", run.first().copied().unwrap_or(0));
                ll.push(lp);
            }
            for t in &f.tips {
                let v = place(w, *t, &mut points, &mut vlist)?;
                let lp = w.node(15, 0)?;
                let i = w.node(17, 0)?;
                w.ptr(lp, "face", n);
                w.ptr(lp, "halfedge", i);
                w.ptr(i, "loop", lp);
                w.ptr(i, "forward", i);
                w.ptr(i, "backward", i);
                w.ptr(i, "vertex", v);
                fins_at.entry(v).or_default().push(i);
                ll.push(lp);
            }
            for p in ll.windows(2) {
                w.ptr(p[0], "next", p[1]);
            }
            w.ptr(n, "loop", ll.first().copied().unwrap_or(0));
            fl.push(n);
        }
        let first = w.chain(&fl, "next", "previous");
        w.chain(&fl, "next_front", "previous_front");
        w.ptr(back, "face", first);
        w.ptr(front, "front_face", first);
    }
    for p in solid_shells.windows(2) {
        w.ptr(p[0], "next", p[1]);
    }
    let first = solid_shells.first().copied().unwrap_or(0);
    w.ptr(if solid { inside } else { regions[0] }, "shell", first);
    w.ptr(b, "shell", first);
    let mut elist = Vec::new();
    for (ec, _) in &edge_ids {
        let e = ends.get(ec).ok_or_else(|| fail("lost an edge"))?;
        let n = w.node(16, 0)?;
        let c = curve(w, s, e.curve)?;
        w.sense(c, e.same);
        w.ptr(c, "owner", n);
        curves.push(c);
        w.ptr(n, "curve", c);
        w.ptr(n, "owner", b);
        let mut uses = fins.remove(ec).unwrap_or_default();
        if uses.len() == 1 && !solid {
            // The free side of an open edge: a fin of no loop.
            let d = !uses.first().is_some_and(|u| u.1);
            let i = w.node(17, 0)?;
            w.sense(i, d);
            let v = match vertices.get(&e.v[usize::from(d)]) {
                Some(v) => *v,
                None if rings.contains(&e.v[usize::from(d)]) => 0,
                None => {
                    let v = place(w, s.vertex(e.v[usize::from(d)])?, &mut points, &mut vlist)?;
                    vertices.insert(e.v[usize::from(d)], v);
                    v
                }
            };
            w.ptr(i, "vertex", v);
            uses.push((i, d));
        }
        uses.sort_by_key(|u| !u.1);
        match uses.as_slice() {
            [(a, true), (z, false)] => {
                w.ptr(*a, "other", *z);
                w.ptr(*z, "other", *a);
                w.ptr(*a, "edge", n);
                w.ptr(*z, "edge", n);
                w.ptr(n, "halfedge", *a);
            }
            _ => return Err(fail("an edge that does not join exactly two faces is not written yet")),
        }
        elist.push(n);
    }
    let mut order: Vec<(&usize, &Vec<usize>)> = fins_at.iter().collect();
    order.sort();
    for (v, f) in order {
        for p in f.windows(2) {
            w.ptr(p[0], "next_at_vx", p[1]);
        }
        w.ptr(*v, "halfedge", f.first().copied().unwrap_or(0));
    }
    let heads = [
        ("region", w.chain(&regions, "next", "previous")),
        ("edge", w.chain(&elist, "next", "previous")),
        ("vertex", w.chain(&vlist, "next", "previous")),
        ("boundary_surface", w.chain(&surfaces, "next", "previous")),
        ("boundary_curve", w.chain(&curves, "next", "previous")),
        ("boundary_point", w.chain(&points, "next", "previous")),
    ];
    for (n, h) in heads {
        w.ptr(b, n, h);
    }
    let name: String = name.chars().filter(|c| c.is_ascii() && !c.is_ascii_control() && *c != '\\').collect();
    if !name.trim().is_empty() {
        let v = w.text(84, "values", name.trim())?;
        w.attribute(0, b, v)?;
    }
    let id = w.ids;
    w.set(b, "highest_node_id", &[id]);
    Ok(())
}

/// How a file is written.
#[derive(Clone, Copy)]
pub(super) struct Style {
    /// Schema 13006 instead of 12006.
    pub thirteen: bool,
}

pub(super) const STYLE: Style = Style { thirteen: false };

/// The node types of the schema written: attribute definitions have no field names in 12006.
fn schema(style: Style) -> HashMap<u16, Rc<Def>> {
    let mut defs = base();
    if !style.thirteen
        && let Some(d) = defs.get(&80)
    {
        let fields = d.fields.iter().filter(|f| f.name != "field_names").cloned().collect();
        defs.insert(80, Rc::new(Def { fields }));
    }
    defs
}

/// A Parasolid transmit file of bodies: text (`.x_t`) or `binary` (`.x_b`).
pub fn xt_export_bodies(bodies: &[ExportBody], header: &StepHeader, binary: bool) -> Result<Vec<u8>> {
    export(bodies, header, binary, STYLE)
}

pub(super) fn export(bodies: &[ExportBody], header: &StepHeader, binary: bool, style: Style) -> Result<Vec<u8>> {
    let step = crate::step_export_bodies(bodies, header)?;
    let ex = p21::parse(&step).map_err(fail)?;
    let s = S { ex: &ex };
    let colors = colours(&ex);
    let mut items: Vec<u64> = ex
        .entities
        .iter()
        .filter(|(_, e)| matches!(e.name(), "MANIFOLD_SOLID_BREP" | "BREP_WITH_VOIDS" | "SHELL_BASED_SURFACE_MODEL"))
        .map(|(i, _)| *i)
        .collect();
    items.sort_unstable();
    if items.is_empty() {
        return Err(KernelError::Invalid("nothing to export".into()));
    }
    let mut w = W { defs: schema(style), nodes: Vec::new(), ids: 0.0, attr: [0, 0] };
    let mut list = 0;
    if items.len() > 1 {
        list = w.node(74, items.len().max(20))?;
        w.set(list, "n_entries", &[items.len() as f64]);
    }
    let mut parts = Vec::new();
    for id in items {
        let e = s.e(id)?;
        let name = e.params().first().and_then(Param::as_str).unwrap_or("").to_string();
        let solid = e.name() != "SHELL_BASED_SURFACE_MODEL";
        let shells: Vec<u64> = if solid {
            let mut v = vec![s.r(e.params().get(1))?];
            if e.name() == "BREP_WITH_VOIDS" {
                for q in s.list(e.params().get(2))? {
                    v.push(s.r(Some(q))?);
                }
            }
            v
        } else {
            s.list(e.params().get(1))?.iter().map(|q| s.r(Some(q))).collect::<Result<_>>()?
        };
        // Node ids count within a part, and so do attribute definitions.
        w.ids = 0.0;
        w.attr = [0, 0];
        let b = w.node(12, 0)?;
        body(&mut w, &s, b, &name, &shells, solid, &colors, colors.get(&id).copied())?;
        parts.push(b as f64);
    }
    if list > 0 {
        parts.resize(parts.len().max(20), 0.0);
        w.set(list, "entries", &parts);
    }
    Ok(super::emit(&w.nodes, binary, style.thirteen))
}
