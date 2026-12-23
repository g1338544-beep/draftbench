//! Checking-fixture parts (owner: "make the CF like the NX example: base plate, blocks, RPS
//! pins and pads, clamps, handles, name plate, and check it"): each command places one kind
//! of fixture part from a pick on the part, by ordinary commands (boxes, cylinders, combines,
//! moves), so every part is a feature of the timeline and follows a change of its numbers. Each
//! is one undo step and leaves nothing behind when it fails.
//!
//! - `cf.rest_pad`: an RPS rest pad under a point of the part's face.
//! - `cf.pin`: an RPS locating pin in a hole of the part, round (4-way) or with flats (2-way),
//!   with its bushing cut into the block under it.
//! - `cf.clamp`: a clamp pressing the part square onto a point of its face.
//! - `cf.base_plate`: the base plate under the fixture with feet, handles, reference holes, the
//!   car-coordinate grid and the name plate.
//! - `cf.check`: the fixture checked against the part (gaps, what touches it, what is in the
//!   way when it is put in or taken out).

use std::collections::HashSet;

use serde_json::{Value, json};
use solidcraft_geom::Vec3;
use solidcraft_geom::compare::closest_on_triangle;

use super::CommandSpec;
use crate::params::{bad, str_, vec3};
use crate::{Result, Session};

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new("cf.rest_pad", "CF Rest Pad", rest_pad).at("SOLID", "CF").icon("cf_rest_pad").params(
        "at: [x,y,z] (a point on the part's face the pad holds: an RPS point); body?: the part (default: the body nearest `at`); \
         diameter?: length (default 12); height?: length (default 3: from the pad's foot up to the part, usually the blocks' gap); \
         below?: length (default 0: the pad stops this much short of the part, e.g. 0.5 for an extra support under nominal); \
         direction?: [x,y,z] (the way from the part to the pad; default: out of the part's face there); name?: (default `A1`, `A2`, …). \
         → body, direction",
    ),
    CommandSpec::new("cf.pin", "CF Locating Pin", pin).at("SOLID", "CF").icon("cf_pin").params(
        "at: [x,y,z] (a point in a hole of the part or on its rim: an RPS hole); body?: the part; kind?: round | diamond (default round: \
         a 4-way pin; diamond: a 2-way pin, flats across its taper, narrow along the line to `toward`); toward?: [x,y,z] (the 4-way \
         pin's hole, for a diamond pin); gap?: length (default 3: the bushing's flange, as thick as the blocks' gap, lies between the \
         block and the part, which sits on it); bush_length?: length (default 22: the bushing's body in the block); bush?: bool \
         (default true); block?: body (the bushing's hole is cut in it); direction?: [x,y,z] (the way from the part into the fixture; \
         default: along the hole, into `block`, else away from the part's middle); name?: (default `B`, then `C`, …). The pin is put \
         in from the other side: a grip Ø1.47 × the hole, 74 long, a taper from the hole less 1 to the hole plus 1 over 10 mm seating \
         in the hole's rim, its shank (0.735 × the hole) in the bushing's bore. → pin, bush, kind, sizes, hole: {center, diameter, axis}",
    ),
    CommandSpec::new("cf.clamp", "CF Clamp", clamp).at("SOLID", "CF").icon("cf_clamp").params(
        "at: [x,y,z] (where it presses on the part: over an RPS pad); body?: the part; direction?: [x,y,z] (the way it presses; default: \
         into the part's face there); base?: length (how far below `at`, along the pressing way, it stands: the base plate's top; default \
         down to the lowest point of the other fixture bodies); reach?: length (default 40: its foot this far beside the point); \
         side?: [x,y,z] (the way to its foot; default away from the part's middle); tip?: length (default 16: the rubber tip's \
         diameter); name?: (default `Clamp 1`, …). → bodies",
    ),
    CommandSpec::new("cf.base_plate", "CF Base Plate", base_plate).at("SOLID", "CF").icon("cf_base_plate").params(
        "part?: body (the part: kept off the plate's footprint count only by its blocks); bodies?: [names] (what it carries; default every \
         body but `part`); down?: [x,y,z] (default [0,0,-1]: from the part to the plate; one of the axes); margin?: length (default 40); \
         thickness?: length (default 20); feet?: bool (default true: four feet 30 × 30 × 20); handles?: bool (default true: two handles \
         at the short sides); datums?: bool (default true: three reference holes Ø10 H7 near the corners); grid?: length (default 50: \
         car-coordinate lines on the top every this much, 0: none); spare_pins?: [hole diameter…] (a holder block for each, with a spare pin for that hole \
         standing in it, at the free corners, as the example keeps them); name?: text (the name plate; default the design's name; \"\": none). \
         → plate, feet, handles, datums, name_plate, size: [length, width, thickness], top",
    ),
    CommandSpec::new("cf.round_outline", "CF Block Outline", round_outline).at("SOLID", "CF").icon("cf_round_outline").params(
        "block: body; part: body; margin?: length (default 8: the block's sides this far out from the part's outline, rounded at its \
         corners, so a corner of the part with radius r is a corner of the block with radius r + margin); down?: [x,y,z] (default \
         [0,0,-1]: from the part to the plate, the outline is seen along it). The block keeps what lies inside. → block, corners",
    ),
    CommandSpec::new("cf.check", "CF Check", check).at("SOLID", "CF").icon("cf_check").noundo().params(
        "part: body; bodies?: [names] (the fixture; default every shown solid but the part); gap?: length (default 3: the blocks' nominal \
         gap); contact?: length (default 0.05: closer counts as touching); removable?: [names or name beginnings] (default `Pin`, `Clamp`: \
         taken off to put the part in); load?: [x,y,z] (the way the part is lifted out; default [0,0,1]). → items: [{body, role, min_gap, \
         at, touches, inside}], touching: [names], blocking: [names], interfering: [names], ok, findings: [text]",
    ),
];

/// A length: a number (mm) or an expression ("3 mm", "gap + 1").
fn num(s: &Session, p: &Value, key: &str, default: f64, cmd: &str) -> Result<f64> {
    let Some(e) = crate::params::expr(p, key).filter(|e| !e.trim().is_empty()) else { return Ok(default) };
    s.doc
        .eval(&e, solidcraft_doc::expr::Kind::Length)
        .ok()
        .filter(|x| x.is_finite() && x.abs() < 1e5)
        .ok_or_else(|| bad(cmd, format!("`{key}` must be a length (mm)")))
}

/// Runs `f` as one undo step (the nested steps' own snapshots dropped, whether it worked or not).
fn one_step(s: &mut Session, p: &Value, f: fn(&mut Session, &Value) -> Result<Value>) -> Result<Value> {
    let depth = s.undo.len();
    let r = f(s, p);
    s.undo.truncate(depth);
    r
}

fn bodies(s: &Session) -> HashSet<String> {
    s.world_state().bodies.iter().map(|b| b.name.clone()).collect()
}

/// The one body a step made.
fn made_one(s: &Session, before: &HashSet<String>, cmd: &str, what: &str) -> Result<String> {
    let mut v: Vec<String> = bodies(s).into_iter().filter(|b| !before.contains(b)).collect();
    v.sort();
    v.into_iter().next().ok_or_else(|| bad(cmd, format!("{what} was not made")))
}

/// A unit direction from the parameters, if given.
fn dir_param(p: &Value, key: &str, cmd: &str) -> Result<Option<Vec3>> {
    match p.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => vec3(v).and_then(|d| d.normalized()).map(Some).ok_or_else(|| bad(cmd, format!("`{key}` must be a direction [x, y, z]"))),
    }
}

fn point_param(p: &Value, key: &str, cmd: &str) -> Result<Vec3> {
    p.get(key).and_then(vec3).filter(|q| q.is_finite() && q.len() < 1e6).ok_or_else(|| bad(cmd, format!("`{key}` must be a point [x, y, z]")))
}

/// The part: named, or the body nearest the point.
fn part_name(s: &Session, p: &Value, near: Vec3, cmd: &str) -> Result<String> {
    let st = s.world_state();
    if let Some(b) = str_(p, "body").or_else(|| str_(p, "part")) {
        return st.body(b).map(|_| b.to_string()).ok_or_else(|| bad(cmd, format!("no body `{b}`")));
    }
    let mut best: Option<(f64, String)> = None;
    for b in &st.bodies {
        let m = b.mesh();
        for t in m.triangles.iter().take(400_000) {
            let (Some(a), Some(bb), Some(c)) = (m.positions.get(t[0] as usize), m.positions.get(t[1] as usize), m.positions.get(t[2] as usize))
            else {
                continue;
            };
            let d = closest_on_triangle(near, *a, *bb, *c).dist(near);
            if best.as_ref().is_none_or(|x| d < x.0) {
                best = Some((d, b.name.clone()));
            }
        }
    }
    best.map(|b| b.1).ok_or_else(|| bad(cmd, "no part under the picked point"))
}

/// The nearest point on a mesh, with the outward normal of its triangle.
fn nearest_on(m: &solidcraft_geom::Mesh, q: Vec3) -> Option<(Vec3, Vec3, f64)> {
    let mut best: Option<(Vec3, Vec3, f64)> = None;
    for t in &m.triangles {
        let (Some(a), Some(b), Some(c)) = (m.positions.get(t[0] as usize), m.positions.get(t[1] as usize), m.positions.get(t[2] as usize)) else {
            continue;
        };
        let on = closest_on_triangle(q, *a, *b, *c);
        let d = on.dist(q);
        if best.is_none_or(|x| d < x.2)
            && let Some(n) = (*b - *a).cross(*c - *a).normalized()
        {
            best = Some((on, n, d));
        }
    }
    best
}

/// An orthonormal frame: `w` up (out of the base), `u` and `v` across it.
#[derive(Clone, Copy, Debug)]
struct Frame {
    origin: Vec3,
    u: Vec3,
    v: Vec3,
    w: Vec3,
}

impl Frame {
    /// A frame whose `w` is `up`, `u` as near `hint` as it can be.
    fn new(origin: Vec3, up: Vec3, hint: Vec3) -> Option<Frame> {
        let w = up.normalized()?;
        let u = (hint - w * hint.dot(w)).normalized().or_else(|| {
            let other = if w.x.abs() < 0.9 { Vec3::X } else { Vec3::Y };
            (other - w * other.dot(w)).normalized()
        })?;
        Some(Frame { origin, u, v: w.cross(u), w })
    }
    fn at(&self, x: f64, y: f64, z: f64) -> Vec3 {
        self.origin + self.u * x + self.v * y + self.w * z
    }
    fn local(&self, q: Vec3) -> Vec3 {
        let d = q - self.origin;
        Vec3::new(d.dot(self.u), d.dot(self.v), d.dot(self.w))
    }
}

/// The turn about `axis` (unit) by `angle` radians.
fn turn(v: Vec3, axis: Vec3, angle: f64) -> Vec3 {
    let (sn, cs) = angle.sin_cos();
    v * cs + axis.cross(v) * sn + axis * (axis.dot(v) * (1.0 - cs))
}

/// A box in a frame: `lo`..`hi` in its local axes, a body of its own.
fn frame_box(s: &mut Session, f: &Frame, lo: Vec3, hi: Vec3, name: &str, cmd: &str) -> Result<String> {
    let size = hi - lo;
    if !(size.x > 1e-6 && size.y > 1e-6 && size.z > 1e-6) {
        return Err(bad(cmd, format!("{name}: no room for it")));
    }
    let before = bodies(s);
    s.execute(
        "solid.box",
        &json!({"length": size.x, "width": size.y, "height": size.z, "corner": [lo.x, lo.y, lo.z], "operation": "new", "body_name": name}),
    )?;
    let b = made_one(s, &before, cmd, name)?;
    place(s, &b, f)?;
    Ok(b)
}

/// A cylinder in world space from `base` along `axis` (unit) for `length`.
fn cylinder(s: &mut Session, base: Vec3, axis: Vec3, diameter: f64, length: f64, name: &str, cmd: &str) -> Result<String> {
    if !(diameter > 1e-6 && length > 1e-6) {
        return Err(bad(cmd, format!("{name}: no room for it")));
    }
    let before = bodies(s);
    s.execute(
        "solid.cylinder",
        &json!({"diameter": diameter, "height": length, "base": [base.x, base.y, base.z], "axis": [axis.x, axis.y, axis.z], "operation": "new", "body_name": name}),
    )?;
    made_one(s, &before, cmd, name)
}

/// Moves a body made at the origin in world axes into the frame (turned, then moved).
fn place(s: &mut Session, body: &str, f: &Frame) -> Result<()> {
    // World Z onto w.
    let c = f.w.dot(Vec3::Z).clamp(-1.0, 1.0);
    let (axis1, angle1) = match Vec3::Z.cross(f.w).normalized() {
        Some(a) => (a, c.acos()),
        None if c < 0.0 => (Vec3::X, std::f64::consts::PI),
        None => (Vec3::Z, 0.0),
    };
    // Then about w, so world X lands on u.
    let u0 = turn(Vec3::X, axis1, angle1);
    let angle2 = (u0.cross(f.u).dot(f.w)).atan2(u0.dot(f.u));
    if angle1.abs() > 1e-9 {
        s.execute("solid.move", &json!({"bodies": [body], "axis": [axis1.x, axis1.y, axis1.z], "angle": format!("{} deg", angle1.to_degrees())}))?;
    }
    if angle2.abs() > 1e-9 {
        s.execute("solid.move", &json!({"bodies": [body], "axis": [f.w.x, f.w.y, f.w.z], "angle": format!("{} deg", angle2.to_degrees())}))?;
    }
    if f.origin.len() > 1e-12 {
        s.execute("solid.move", &json!({"bodies": [body], "translate": [f.origin.x, f.origin.y, f.origin.z]}))?;
    }
    Ok(())
}

fn colour(s: &mut Session, bodies: &[String], hex: &str) {
    let _ = s.execute("appearance.assign", &json!({"bodies": bodies, "color": hex}));
}

/// Joins the tools to the target; where the kernel cannot, they stay bodies of their own (a
/// fixture part made of several touching pieces is as good for the check and the drawing).
fn join(s: &mut Session, target: &str, tools: &[String]) -> Result<()> {
    if !tools.is_empty() && s.execute("solid.combine", &json!({"target": target, "tools": tools, "operation": "join"})).is_err() {
        for t in tools {
            let _ = s.execute("solid.combine", &json!({"target": target, "tools": [t], "operation": "join"}));
        }
    }
    Ok(())
}

/// The next free name `prefix<n>` (A1, A2, … or "Clamp 1", …).
fn next_name(s: &Session, prefix: &str) -> String {
    let have = bodies(s);
    (1..1000)
        .map(|n| format!("{prefix}{n}"))
        .find(|n| !have.iter().any(|b| b == n || b.starts_with(&format!("{n} "))))
        .unwrap_or_else(|| prefix.to_string())
}

// ---------------------------------------------------------------------------------------------
// Rest pad

fn rest_pad(s: &mut Session, p: &Value) -> Result<Value> {
    one_step(s, p, rest_pad_steps)
}

fn rest_pad_steps(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "cf.rest_pad";
    let at = point_param(p, "at", cmd)?;
    let part = part_name(s, p, at, cmd)?;
    let dia = num(s, p, "diameter", 12.0, cmd)?;
    let height = num(s, p, "height", 3.0, cmd)?;
    let below = num(s, p, "below", 0.0, cmd)?;
    if !(dia > 0.5 && dia < 500.0) || !(height > 0.0 && height < 1000.0) || !(below >= 0.0 && below < height) {
        return Err(bad(cmd, "the pad needs a diameter, a height more than 0, and `below` less than the height"));
    }
    let (on, n) = {
        let st = s.world_state();
        let m = st.body(&part).ok_or_else(|| bad(cmd, format!("no body `{part}`")))?.mesh();
        let (on, n, d) = nearest_on(&m, at).ok_or_else(|| bad(cmd, "the part has no faces"))?;
        if d > 2.0 {
            return Err(bad(cmd, format!("`at` is {d:.1} mm off the part: pick a point on its face")));
        }
        (on, n)
    };
    let out = dir_param(p, "direction", cmd)?.unwrap_or(n);
    let name = str_(p, "name").map(str::to_string).unwrap_or_else(|| next_name(s, "A"));
    // From its foot (the gap out from the part) up to the part, less `below`.
    let foot = on + out * height;
    let pad = cylinder(s, foot, out * -1.0, dia, height - below, &name, cmd)?;
    colour(s, std::slice::from_ref(&pad), "#c9a227");
    Ok(json!({"body": pad, "direction": [out.x, out.y, out.z], "at": [on.x, on.y, on.z]}))
}

// ---------------------------------------------------------------------------------------------
// Locating pin

/// A hole of a mesh found from a point in it or on its rim: its two rims' centres, its axis
/// (from the first rim to the second) and diameter.
#[derive(Clone, Copy, Debug)]
struct Hole {
    near: Vec3,
    far: Vec3,
    diameter: f64,
}

/// Closed round loops of the mesh's edges (a hole's rims): centre, unit normal, radius.
fn round_loops(m: &solidcraft_geom::Mesh, near: Vec3, within: f64) -> Vec<(Vec3, Vec3, f64)> {
    let parts: Vec<Vec<Vec3>> = m
        .edges
        .iter()
        .enumerate()
        .filter(|(e, _)| !m.seams.get(*e).copied().unwrap_or(false))
        .map(|(_, l)| l.clone())
        .filter(|l| l.iter().any(|q| q.dist(near) < within))
        .collect();
    let mut out = Vec::new();
    for mut l in super::cf::closed_loops(parts) {
        // The closing point once only, or it pulls the centre its way.
        if l.len() > 3 && l.first().zip(l.last()).is_some_and(|(a, b)| a.dist(*b) < 1e-6) {
            l.pop();
        }
        let n = l.len().max(1) as f64;
        let c = l.iter().fold(Vec3::ZERO, |a, q| a + *q) * (1.0 / n);
        // Newell's normal.
        let mut nn = Vec3::ZERO;
        for i in 0..l.len() {
            let (a, b) = (l[i], l[(i + 1) % l.len()]);
            nn += Vec3::new((a.y - b.y) * (a.z + b.z), (a.z - b.z) * (a.x + b.x), (a.x - b.x) * (a.y + b.y));
        }
        let Some(normal) = nn.normalized() else { continue };
        let r: Vec<f64> = l.iter().map(|q| q.dist(c)).collect();
        let mean = r.iter().sum::<f64>() / n;
        let spread = r.iter().map(|x| (x - mean).abs()).fold(0.0, f64::max);
        // Round and flat: every point near the mean radius, in the loop's plane.
        let flat = l.iter().map(|q| (*q - c).dot(normal).abs()).fold(0.0, f64::max);
        if mean > 0.2 && spread < mean * 0.08 + 0.02 && flat < mean * 0.08 + 0.02 && l.len() >= 6 {
            out.push((c, normal, mean));
        }
    }
    out
}

fn find_hole(m: &solidcraft_geom::Mesh, at: Vec3, middle: Vec3, toward: Option<Vec3>) -> Option<Hole> {
    let loops = round_loops(m, at, 60.0);
    // The rim nearest the point (by its axis line), then its partner along the axis.
    let axis_dist = |c: Vec3, n: Vec3| {
        let d = at - c;
        (d - n * d.dot(n)).len()
    };
    let (i, &(c1, n1, r1)) = loops.iter().enumerate().filter(|(_, l)| axis_dist(l.0, l.1) <= l.2 + 1.0).min_by(|a, b| {
        let da = a.1.0.dist(at);
        let db = b.1.0.dist(at);
        da.total_cmp(&db)
    })?;
    let partner = loops
        .iter()
        .enumerate()
        .filter(|(j, l)| *j != i && (l.2 - r1).abs() < r1 * 0.1 + 0.05 && l.1.cross(n1).len() < 0.05 && (l.0 - c1).cross(n1).len() < r1 * 0.05 + 0.1)
        .min_by(|a, b| a.1.0.dist(c1).total_cmp(&b.1.0.dist(c1)))
        .map(|(_, l)| l.0);
    let (a, b) = match partner {
        Some(c2) => (c1, c2),
        None => (c1, c1 + n1 * 0.0),
    };
    // Near rim: on the fixture's side.
    let axis = if a.dist(b) > 1e-6 { (b - a).normalized()? } else { n1 };
    let into = toward.unwrap_or_else(|| {
        let mid = (a + b) * 0.5;
        let lean = (mid - middle).dot(axis);
        // Level with the middle (a flat plate): down, under it.
        if lean.abs() < 1e-6 {
            if axis.z <= 0.0 { axis } else { axis * -1.0 }
        } else if lean > 0.0 {
            axis
        } else {
            axis * -1.0
        }
    });
    let (near, far) = if (b - a).dot(into) >= 0.0 { (b, a) } else { (a, b) };
    Some(Hole { near, far, diameter: 2.0 * r1 })
}

fn pin(s: &mut Session, p: &Value) -> Result<Value> {
    one_step(s, p, pin_steps)
}

/// A body turned about `up` through `origin` from a closed profile of (radius, height) points.
fn turned(s: &mut Session, origin: Vec3, up: Vec3, profile: &[(f64, f64)], name: &str, cmd: &str) -> Result<String> {
    let w = up.normalized().ok_or_else(|| bad(cmd, format!("{name}: no axis")))?;
    let hint = if w.x.abs() < 0.9 { Vec3::X } else { Vec3::Y };
    let x = (hint - w * hint.dot(w)).normalized().ok_or_else(|| bad(cmd, format!("{name}: no axis")))?;
    let mut pts: Vec<[f64; 2]> = profile.iter().map(|(r, h)| [*r, *h]).collect();
    pts.dedup_by(|a, b| (a[0] - b[0]).abs() < 1e-9 && (a[1] - b[1]).abs() < 1e-9);
    if let Some(first) = pts.first().copied() {
        pts.push(first);
    }
    let before = bodies(s);
    s.execute(
        "sketch.create",
        &json!({"plane": {"origin": [origin.x, origin.y, origin.z], "x_dir": [x.x, x.y, x.z], "y_dir": [w.x, w.y, w.z]}, "name": format!("{name} profile")}),
    )?;
    s.execute("sketch.line", &json!({"points": pts}))?;
    s.execute("sketch.finish", &json!({}))?;
    s.execute("solid.revolve", &json!({"axis": "y", "operation": "new", "body_name": name}))?;
    made_one(s, &before, cmd, name)
}

/// The sizes of a locating pin and its bushing for a hole, scaled from the usual proportions
/// (a Ø6.8 hole: grip Ø10, shank Ø5, flange Ø14, bushing Ø10 × 22).
struct PinSize {
    hole: f64,
    grip: f64,
    shank: f64,
    flange: f64,
    body: f64,
}

fn pin_size(hole: f64) -> PinSize {
    let r = |x: f64| (x * 2.0).round() / 2.0;
    let shank = r(hole * 0.735).max(1.5);
    PinSize { hole, grip: r(hole * 1.47).max(hole + 2.0), shank, flange: r(hole * 2.06).max(hole + 4.0), body: r(hole * 1.47).max(shank + 3.0) }
}

/// The pin, as the example draws it: a straight grip to hold it by (a tapped hole in its end
/// for the tether), a taper that seats in the hole's far rim (`rim`: the hole less 1 mm to the
/// hole plus 1 mm over 10 mm, the hole's size at the rim), and the shank down into the bushing,
/// `tail` below the rim, its last 8 mm the thread.
fn pin_body(s: &mut Session, rim: Vec3, up: Vec3, z: &PinSize, tail: f64, name: &str, cmd: &str) -> Result<String> {
    let (g, d, sh) = (z.grip / 2.0, z.hole / 2.0, z.shank / 2.0);
    let top = 5.3 + 74.0;
    let tail = tail.max(8.0);
    let thread = sh * 0.8;
    let tap = (z.grip * 0.33 / 2.0).max(0.6);
    let profile = [
        (0.0, -tail),
        (thread - 0.3, -tail),
        (thread, -tail + 0.3),
        (thread, -tail + 8.0),
        (sh, -tail + 8.0),
        (sh, -5.0),
        (d - 0.5, -5.0),
        (d + 0.5, 5.0),
        (g - 0.3, 5.0),
        (g, 5.3),
        (g, top - 0.3),
        (g - 0.3, top),
        (tap, top),
        (tap, top - 15.0),
        (0.0, top - 15.0),
    ];
    turned(s, rim, up, &profile, name, cmd)
}

fn pin_steps(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "cf.pin";
    let at = point_param(p, "at", cmd)?;
    let part = part_name(s, p, at, cmd)?;
    let diamond = match str_(p, "kind").unwrap_or("round") {
        "round" | "4way" | "4-way" => false,
        "diamond" | "2way" | "2-way" | "flat" => true,
        _ => return Err(bad(cmd, "`kind` must be round (4-way) or diamond (2-way)")),
    };
    let toward = match p.get("toward") {
        None | Some(Value::Null) => None,
        Some(v) => Some(vec3(v).ok_or_else(|| bad(cmd, "`toward` must be a point [x, y, z]"))?),
    };
    if diamond && toward.is_none() {
        return Err(bad(cmd, "a diamond (2-way) pin needs `toward`: the 4-way pin's hole, so its flats face along the line to it"));
    }
    let gap = num(s, p, "gap", 3.0, cmd)?;
    let length = num(s, p, "bush_length", 22.0, cmd)?;
    if !(0.0..=50.0).contains(&gap) || !(5.0..=200.0).contains(&length) {
        return Err(bad(cmd, "`gap` must be 0 to 50 mm and `bush_length` 5 to 200 mm"));
    }
    let bush = p.get("bush").and_then(Value::as_bool).unwrap_or(true);
    let given_dir = dir_param(p, "direction", cmd)?;
    let hole = {
        let st = s.world_state();
        let m = st.body(&part).ok_or_else(|| bad(cmd, format!("no body `{part}`")))?.mesh();
        let bb = m.bounds();
        let middle = (bb.min + bb.max) * 0.5;
        let found = find_hole(&m, at, middle, given_dir);
        // Into the fixture: the way along the hole that runs into the named block, else away
        // from the part's middle.
        match (found, str_(p, "block").and_then(|b| st.body(b)), given_dir) {
            (Some(h), Some(b), None) => {
                let bm = b.mesh();
                let mid = (h.near + h.far) * 0.5;
                let Some(axis) = (h.near - h.far).normalized() else { return Err(bad(cmd, "the hole has no depth")) };
                let reach = h.near.dist(h.far) * 0.5 + gap + 6.0;
                let (fwd, back) = (inside_mesh(&bm, mid + axis * reach), inside_mesh(&bm, mid - axis * reach));
                if back && !fwd { Some(Hole { near: h.far, far: h.near, diameter: h.diameter }) } else { Some(h) }
            }
            (h, _, _) => h,
        }
        .ok_or_else(|| bad(cmd, "no round hole of the part at the picked point: pick a point on the hole's rim or inside it"))?
    };
    // `axis`: from the part into the fixture; `up`: out of it, the way the pin is put in from.
    let axis = (hole.near - hole.far).normalized().or(given_dir).unwrap_or(Vec3::Z * -1.0);
    let up = axis * -1.0;
    if !(hole.diameter > 2.0 && hole.diameter < 60.0) {
        return Err(bad(cmd, format!("the hole (Ø{:.2}) must be 2 to 60 mm for a pin", hole.diameter)));
    }
    let z = pin_size(hole.diameter);
    let thick = hole.near.dist(hole.far);
    let letter = str_(p, "name").map(str::to_string).unwrap_or_else(|| {
        let have = bodies(s);
        ["B", "C", "D", "E", "F", "G", "H"].iter().find(|l| !have.contains(&format!("Pin {l}"))).copied().unwrap_or("P").to_string()
    });
    let pin_name = format!("Pin {letter}");
    // Down through the part and the bushing's flange, to 3 mm short of the bushing's end.
    let tail = thick + gap + length - 3.0;
    let pin = pin_body(s, hole.far, up, &z, tail, &pin_name, cmd)?;
    // Flats of a 2-way pin across its taper: narrow along the line to the 4-way pin, so it
    // holds only across that line.
    if diamond && let Some(t) = toward {
        let line = t - hole.far;
        let along = (line - axis * line.dot(axis)).normalized().ok_or_else(|| bad(cmd, "`toward` lies on the pin's own axis"))?;
        let keep = (z.hole * 0.35).max(1.0);
        let f = Frame::new(hole.far, up, along).ok_or_else(|| bad(cmd, "the pin's frame"))?;
        let span = z.grip + 2.0;
        let mut cuts = Vec::new();
        for side in [-1.0, 1.0] {
            let (x0, x1) = if side > 0.0 { (keep / 2.0, span) } else { (-span, -keep / 2.0) };
            cuts.push(frame_box(s, &f, Vec3::new(x0, -span, -5.5), Vec3::new(x1, span, 5.0), &format!("{pin_name} flat"), cmd)?);
        }
        s.execute("solid.combine", &json!({"target": pin, "tools": cuts, "operation": "cut"}))?;
    }
    colour(s, std::slice::from_ref(&pin), "#22c7d6");
    // The bushing: its flange (as thick as the gap) between the block and the part, which sits
    // on it; its body pressed into the block; its bore the pin's shank, opened at the top for the
    // taper where the part is thinner than the taper's lower half, tapped at the bottom.
    let mut bush_name = Value::Null;
    if bush {
        let name = format!("Bush {letter}");
        let h0 = -thick;
        let fl = gap;
        let bore = z.shank / 2.0 + 0.01;
        let open = (5.0 - thick + 0.5).max(0.0);
        let open_r = z.hole / 2.0 + 0.2;
        let tap = (z.shank * 0.8 / 2.0 - 0.35).max(0.5);
        let end = h0 - fl - length;
        let mut profile = Vec::new();
        if open > 0.0 {
            profile.push((open_r, h0));
        } else {
            profile.push((bore, h0));
        }
        if fl >= 0.5 {
            profile.extend([(z.flange / 2.0 - 0.3, h0), (z.flange / 2.0, h0 - 0.3), (z.flange / 2.0, h0 - fl), (z.body / 2.0, h0 - fl)]);
        } else {
            profile.push((z.body / 2.0, h0));
        }
        profile.extend([(z.body / 2.0, end + 0.5), (z.body / 2.0 - 0.5, end), (tap, end), (tap, end + 6.0), (bore, end + 6.0)]);
        if open > 0.0 {
            profile.extend([(bore, h0 - open), (open_r, h0 - open)]);
        }
        let b = turned(s, hole.far, up, &profile, &name, cmd)?;
        if let Some(block) = str_(p, "block") {
            // Its hole in the block, from the block's face (the flange's underside) down.
            let seat = hole.far + up * (h0 - fl + 0.01);
            let cut = cylinder(s, seat, axis, z.body, length + 1.0, &format!("{name} seat"), cmd)?;
            s.execute("solid.combine", &json!({"target": block, "tools": [cut], "operation": "cut"}))?;
        }
        colour(s, std::slice::from_ref(&b), "#8b95a1");
        bush_name = json!(b);
    }
    let c = (hole.near + hole.far) * 0.5;
    Ok(json!({
        "pin": pin, "bush": bush_name, "kind": if diamond { "diamond" } else { "round" },
        "sizes": {"grip": z.grip, "shank": z.shank, "taper": [z.hole - 1.0, z.hole + 1.0], "flange": z.flange, "bush": z.body, "bush_length": length},
        "hole": {"center": [c.x, c.y, c.z], "diameter": hole.diameter, "axis": [axis.x, axis.y, axis.z]},
    }))
}

// ---------------------------------------------------------------------------------------------
// Clamp

fn clamp(s: &mut Session, p: &Value) -> Result<Value> {
    one_step(s, p, clamp_steps)
}

fn clamp_steps(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "cf.clamp";
    let at = point_param(p, "at", cmd)?;
    let part = part_name(s, p, at, cmd)?;
    let reach = num(s, p, "reach", 40.0, cmd)?;
    let tip_d = num(s, p, "tip", 16.0, cmd)?;
    if !(reach > 10.0 && reach < 1000.0) || !(tip_d > 2.0 && tip_d < 100.0) {
        return Err(bad(cmd, "`reach` must be 10 to 1000 mm and `tip` 2 to 100 mm"));
    }
    let (on, n, middle, lowest) = {
        let st = s.world_state();
        let m = st.body(&part).ok_or_else(|| bad(cmd, format!("no body `{part}`")))?.mesh();
        let (on, n, d) = nearest_on(&m, at).ok_or_else(|| bad(cmd, "the part has no faces"))?;
        if d > 2.0 {
            return Err(bad(cmd, format!("`at` is {d:.1} mm off the part: pick a point on its face")));
        }
        let bb = m.bounds();
        // The lowest point of the other bodies along the pressing way: the plate's top.
        let press = dir_param(p, "direction", cmd)?.unwrap_or(n * -1.0);
        let mut lowest: Option<f64> = None;
        for b in st.bodies.iter().filter(|b| b.name != part) {
            for q in &b.mesh().positions {
                let h = (*q - on).dot(press);
                if lowest.is_none_or(|l| h > l) {
                    lowest = Some(h);
                }
            }
        }
        (on, n, (bb.min + bb.max) * 0.5, lowest)
    };
    let press = dir_param(p, "direction", cmd)?.unwrap_or(n * -1.0);
    let up = press * -1.0;
    let base = match p.get("base") {
        None | Some(Value::Null) => lowest
            .filter(|h| *h > 5.0)
            .ok_or_else(|| bad(cmd, "nothing under the point to stand on: give `base` (how far below the point the plate's top is)"))?,
        Some(_) => num(s, p, "base", 0.0, cmd)?,
    };
    if !(base > 1.0) {
        return Err(bad(cmd, "`base` must be more than 1 mm below the point"));
    }
    let side = match dir_param(p, "side", cmd)? {
        Some(sd) => sd,
        None => {
            let away = on - middle;
            (away - up * away.dot(up)).normalized().unwrap_or_else(|| {
                let o = if up.x.abs() < 0.9 { Vec3::X } else { Vec3::Y };
                (o - up * o.dot(up)).normalized().unwrap_or(Vec3::X)
            })
        }
    };
    let name = str_(p, "name").map(str::to_string).unwrap_or_else(|| next_name(s, "Clamp "));
    // In its frame: the point at the origin, pressing down -w, its foot out along +u.
    let f = Frame::new(on, up, side).ok_or_else(|| bad(cmd, "the clamp's frame"))?;
    let top = 28.0;
    let pillar = frame_box(s, &f, Vec3::new(reach - 12.0, -12.0, -base), Vec3::new(reach + 12.0, 12.0, top + 8.0), &name, cmd)?;
    let foot = frame_box(s, &f, Vec3::new(reach - 22.0, -20.0, -base), Vec3::new(reach + 22.0, 20.0, -base + 10.0), &format!("{name} foot"), cmd)?;
    let arm = frame_box(s, &f, Vec3::new(-(tip_d / 2.0 + 2.0), -8.0, top), Vec3::new(reach + 12.0, 8.0, top + 10.0), &format!("{name} arm"), cmd)?;
    // The handle, standing back from the pillar.
    let handle = frame_box(s, &f, Vec3::new(reach + 6.0, -5.0, top + 2.0), Vec3::new(reach + 70.0, 5.0, top + 7.0), &format!("{name} handle"), cmd)?;
    join(s, &pillar, &[foot, arm, handle])?;
    colour(s, std::slice::from_ref(&pillar), "#3555c8");
    // The spindle down to the part, with its rubber tip just touching.
    let spindle = cylinder(s, f.at(0.0, 0.0, top), press, (tip_d * 0.6).min(10.0), top - 4.0, &format!("{name} spindle"), cmd)?;
    let tip = cylinder(s, f.at(0.0, 0.0, 4.0), press, tip_d, 4.0, &format!("{name} tip"), cmd)?;
    join(s, &spindle, &[tip])?;
    colour(s, std::slice::from_ref(&spindle), "#2b2b2b");
    Ok(json!({"bodies": [pillar, spindle], "at": [on.x, on.y, on.z], "direction": [press.x, press.y, press.z]}))
}

// ---------------------------------------------------------------------------------------------
// Base plate

fn base_plate(s: &mut Session, p: &Value) -> Result<Value> {
    one_step(s, p, base_plate_steps)
}

fn base_plate_steps(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "cf.base_plate";
    let down = dir_param(p, "down", cmd)?.unwrap_or(Vec3::Z * -1.0);
    let axes = [Vec3::X, Vec3::Y, Vec3::Z];
    if !axes.iter().any(|a| a.dot(down).abs() > 0.999) {
        return Err(bad(cmd, "`down` must be along an axis: [0,0,-1], [0,-1,0], …"));
    }
    let margin = num(s, p, "margin", 40.0, cmd)?;
    let thick = num(s, p, "thickness", 20.0, cmd)?;
    let grid = num(s, p, "grid", 50.0, cmd)?;
    if !(margin >= 0.0 && thick > 2.0 && grid >= 0.0) {
        return Err(bad(cmd, "`margin` must not be negative and `thickness` more than 2 mm"));
    }
    let up = down * -1.0;
    // The plate's axes: u along the world axis that is not up, longest first later.
    let u_axis = axes.iter().copied().find(|a| a.dot(up).abs() < 0.5).unwrap_or(Vec3::X);
    let f0 = Frame::new(Vec3::ZERO, up, u_axis).ok_or_else(|| bad(cmd, "the plate's frame"))?;
    let part = str_(p, "part").map(str::to_string);
    let carried: Vec<String> = match p.get("bodies").and_then(Value::as_array) {
        Some(list) => list.iter().filter_map(Value::as_str).map(str::to_string).collect(),
        // The solids shown (a block's hidden trim surface is no part of the fixture).
        None => s
            .world_state()
            .bodies
            .iter()
            .filter(|b| !b.body.is_surface() && s.body_visible(&b.name))
            .map(|b| b.name.clone())
            .filter(|b| Some(b) != part.as_ref())
            .collect(),
    };
    if carried.is_empty() {
        return Err(bad(cmd, "nothing to carry: make the blocks first (or list `bodies`)"));
    }
    // Their footprint and lowest point in the plate's frame.
    let (mut lo, mut hi) = (Vec3::new(f64::MAX, f64::MAX, f64::MAX), Vec3::new(f64::MIN, f64::MIN, f64::MIN));
    {
        let st = s.world_state();
        for b in &carried {
            let body = st.body(b).ok_or_else(|| bad(cmd, format!("no body `{b}`")))?;
            for q in &body.mesh().positions {
                let l = f0.local(*q);
                lo = Vec3::new(lo.x.min(l.x), lo.y.min(l.y), lo.z.min(l.z));
                hi = Vec3::new(hi.x.max(l.x), hi.y.max(l.y), hi.z.max(l.z));
            }
        }
        if let Some(pn) = &part
            && let Some(b) = st.body(pn)
        {
            for q in &b.mesh().positions {
                let l = f0.local(*q);
                lo = Vec3::new(lo.x.min(l.x), lo.y.min(l.y), lo.z);
                hi = Vec3::new(hi.x.max(l.x), hi.y.max(l.y), hi.z);
            }
        }
    }
    if !(lo.is_finite() && hi.is_finite()) {
        return Err(bad(cmd, "the bodies have no extent"));
    }
    // Rounded out to 10 mm, the margin round them.
    let r10 = |x: f64, out: f64| if out > 0.0 { (x / 10.0).ceil() * 10.0 } else { (x / 10.0).floor() * 10.0 };
    let (x0, x1) = (r10(lo.x - margin, -1.0), r10(hi.x + margin, 1.0));
    let (y0, y1) = (r10(lo.y - margin, -1.0), r10(hi.y + margin, 1.0));
    let top = lo.z;
    let f = f0;
    let plate = frame_box(s, &f, Vec3::new(x0, y0, top - thick), Vec3::new(x1, y1, top), "Base plate", cmd)?;
    // Corner notches in the top, to lift it by (as the example's plate).
    let mut notches = Vec::new();
    for (cx, cy) in [(x0, y0), (x1, y0), (x0, y1), (x1, y1)] {
        let (ax, bx) = if cx == x0 { (x0 - 1.0, x0 + 15.0) } else { (x1 - 15.0, x1 + 1.0) };
        let (ay, by) = if cy == y0 { (y0 - 1.0, y0 + 15.0) } else { (y1 - 15.0, y1 + 1.0) };
        notches.push(frame_box(s, &f, Vec3::new(ax, ay, top - 6.0), Vec3::new(bx, by, top + 1.0), "notch", cmd)?);
    }
    s.execute("solid.combine", &json!({"target": plate, "tools": notches, "operation": "cut"}))?;
    let mut out = json!({"plate": plate, "size": [x1 - x0, y1 - y0, thick], "top": top});
    // Feet under the corners.
    let mut feet = Vec::new();
    if p.get("feet").and_then(Value::as_bool).unwrap_or(true) {
        for (k, (cx, cy)) in [(x0 + 35.0, y0 + 35.0), (x1 - 35.0, y0 + 35.0), (x0 + 35.0, y1 - 35.0), (x1 - 35.0, y1 - 35.0)].iter().enumerate() {
            let b = frame_box(
                s,
                &f,
                Vec3::new(cx - 15.0, cy - 15.0, top - thick - 20.0),
                Vec3::new(cx + 15.0, cy + 15.0, top - thick),
                &format!("Foot {}", k + 1),
                cmd,
            )?;
            feet.push(b);
        }
        colour(s, &feet, "#5b6470");
    }
    out["feet"] = json!(feet);
    // Handles at the two short sides: a bent tube standing on the top near the edge, out past it.
    let mut handles = Vec::new();
    if p.get("handles").and_then(Value::as_bool).unwrap_or(true) {
        let along_x = (x1 - x0) <= (y1 - y0);
        for (k, sign) in [-1.0f64, 1.0].iter().enumerate() {
            let name = format!("Handle {}", k + 1);
            // In the plate's axes: (across the edge, along it).
            let pts: Vec<Vec3> = if along_x {
                let (yin, yout) = if *sign < 0.0 { (y0 + 14.0, y0 - 30.0) } else { (y1 - 14.0, y1 + 30.0) };
                let xm = (x0 + x1) / 2.0;
                [
                    (xm - 35.0, yin, 0.0),
                    (xm - 35.0, yin, 32.0),
                    (xm - 35.0, yout, 32.0),
                    (xm + 35.0, yout, 32.0),
                    (xm + 35.0, yin, 32.0),
                    (xm + 35.0, yin, 0.0),
                ]
                .iter()
                .map(|(x, y, z)| f.at(*x, *y, top + z))
                .collect()
            } else {
                let (xin, xout) = if *sign < 0.0 { (x0 + 14.0, x0 - 30.0) } else { (x1 - 14.0, x1 + 30.0) };
                let ym = (y0 + y1) / 2.0;
                [
                    (xin, ym - 35.0, 0.0),
                    (xin, ym - 35.0, 32.0),
                    (xout, ym - 35.0, 32.0),
                    (xout, ym + 35.0, 32.0),
                    (xin, ym + 35.0, 32.0),
                    (xin, ym + 35.0, 0.0),
                ]
                .iter()
                .map(|(x, y, z)| f.at(*x, *y, top + z))
                .collect()
            };
            handles.push(bent_tube(s, &pts, 10.0, 16.0, &name, cmd)?);
        }
        colour(s, &handles, "#9b95c9");
    }
    out["handles"] = json!(handles);
    // Reference holes near three corners (the CMM aligns to them), with their bushings.
    let mut datums = Vec::new();
    if p.get("datums").and_then(Value::as_bool).unwrap_or(true) {
        let spots = [(x0 + 30.0, y0 + 30.0), (x1 - 30.0, y0 + 30.0), (x0 + 30.0, y1 - 30.0)];
        let mut cut = Vec::new();
        for (k, (cx, cy)) in spots.iter().enumerate() {
            let name = format!("Datum D{}", k + 1);
            let ring = cylinder(s, f.at(*cx, *cy, top), up, 18.0, 1.0, &name, cmd)?;
            let hole = cylinder(s, f.at(*cx, *cy, top - thick - 1.0), up, 10.0, thick + 3.0, &format!("{name} hole"), cmd)?;
            s.execute("solid.combine", &json!({"target": ring.clone(), "tools": [hole.clone()], "operation": "cut", "keep_tools": true}))?;
            cut.push(hole);
            datums.push(ring);
        }
        s.execute("solid.combine", &json!({"target": out["plate"].as_str().unwrap_or("Base plate"), "tools": cut, "operation": "cut"}))?;
        colour(s, &datums, "#d64545");
    }
    out["datums"] = json!(datums);
    colour(s, &[out["plate"].as_str().unwrap_or("Base plate").to_string()], "#d9dde2");
    // Holders for the spare pins, at the corners left free.
    let mut holders = Vec::new();
    if let Some(list) = p.get("spare_pins").and_then(Value::as_array) {
        // The free corner, then along the sides clear of the datums, the handles and what stands on it.
        let spots: Vec<(f64, f64)> = [(x1 - 50.0, y1 - 18.0), (x0 + 90.0, y0 + 18.0), (x1 - 90.0, y0 + 18.0)]
            .into_iter()
            .filter(|(cx, cy)| *cx + 25.0 < lo.x - 5.0 || *cx - 25.0 > hi.x + 5.0 || *cy + 12.0 < lo.y - 5.0 || *cy - 12.0 > hi.y + 5.0)
            .collect();
        for (k, d) in list.iter().filter_map(Value::as_f64).filter(|d| *d > 2.0 && *d < 40.0).take(4).enumerate() {
            let Some(&(cx, cy)) = spots.get(k) else { break };
            let name = format!("Pin holder {}", k + 1);
            // As the example: a block 30 × 20, 45 high, the spare pin standing nose down in its
            // hole, its grip's shoulder on the top.
            let z = pin_size(d);
            let hb = frame_box(s, &f, Vec3::new(cx - 15.0, cy - 10.0, top), Vec3::new(cx + 15.0, cy + 10.0, top + 45.0), &name, cmd)?;
            let bore = cylinder(s, f.at(cx + 5.0, cy, top - 1.0), up, d + 2.0, 47.0, &format!("{name} bore"), cmd)?;
            s.execute("solid.combine", &json!({"target": hb.clone(), "tools": [bore], "operation": "cut"}))?;
            colour(s, std::slice::from_ref(&hb), "#1f45d8");
            let spare = pin_body(s, f.at(cx + 5.0, cy, top + 45.0 - 5.3), up, &z, 25.0, &format!("Spare pin {}", k + 1), cmd)?;
            colour(s, std::slice::from_ref(&spare), "#4d4d4d");
            holders.push(hb);
        }
    }
    out["pin_holders"] = json!(holders);
    // The car-coordinate grid on the top, and its labels.
    if grid > 0.0 {
        let o = f.at(0.0, 0.0, top);
        s.execute(
            "sketch.create",
            &json!({"plane": {"origin": [o.x, o.y, o.z], "x_dir": [f.u.x, f.u.y, f.u.z], "y_dir": [f.v.x, f.v.y, f.v.z]}, "name": "CF grid"}),
        )?;
        let (gx0, gx1) = ((x0 / grid).ceil() as i64, (x1 / grid).floor() as i64);
        let (gy0, gy1) = ((y0 / grid).ceil() as i64, (y1 / grid).floor() as i64);
        let world_axis = |a: Vec3| {
            if a.x.abs() > 0.5 {
                ("X", a.x.signum())
            } else if a.y.abs() > 0.5 {
                ("Y", a.y.signum())
            } else {
                ("Z", a.z.signum())
            }
        };
        let (un, us) = world_axis(f.u);
        let (vn, vs) = world_axis(f.v);
        for i in (gx0..=gx1).take(200) {
            let x = i as f64 * grid;
            s.execute("sketch.line", &json!({"points": [[x, y0 + 5.0], [x, y1 - 5.0]]}))?;
            let _ = s.execute("sketch.text", &json!({"text": format!("{un}{}", (x * us).round()), "at": [x + 1.5, y0 + 7.0], "height": 3.5}));
        }
        for j in (gy0..=gy1).take(200) {
            let y = j as f64 * grid;
            s.execute("sketch.line", &json!({"points": [[x0 + 5.0, y], [x1 - 5.0, y]]}))?;
            let _ = s.execute("sketch.text", &json!({"text": format!("{vn}{}", (y * vs).round()), "at": [x0 + 7.0, y + 1.5], "height": 3.5}));
        }
        s.execute("sketch.finish", &json!({}))?;
    }
    // The name plate in a free corner.
    let name = match p.get("name") {
        Some(Value::String(t)) => t.clone(),
        _ => s.doc.name.clone(),
    };
    if !name.trim().is_empty() {
        // As tall as the margin beside the bodies takes (20 to 40).
        let room = (y1 - hi.y).max(lo.y - y0);
        let (w, h) = (90.0, (room - 10.0).clamp(20.0, 40.0));
        // Away from what stands on the plate: the corner farthest from the bodies' middle.
        // On a long side, left of its middle, in the margin clear of the bodies (else a corner).
        let mx = (x0 + x1) / 2.0;
        let (cx, cy) = if y1 - hi.y >= h + 10.0 - 1e-9 {
            (mx - 15.0, y1 - 8.0 - h / 2.0)
        } else if lo.y - y0 >= h + 10.0 - 1e-9 {
            (mx - 15.0, y0 + 8.0 + h / 2.0)
        } else {
            (x0 + 10.0 + w / 2.0, y1 - 45.0 - h / 2.0)
        };
        let np = frame_box(s, &f, Vec3::new(cx - w / 2.0, cy - h / 2.0, top), Vec3::new(cx + w / 2.0, cy + h / 2.0, top + 2.0), "Name plate", cmd)?;
        colour(s, std::slice::from_ref(&np), "#e8b77d");
        let o = f.at(cx - w / 2.0 + 5.0, cy - h / 2.0, top + 2.0);
        s.execute(
            "sketch.create",
            &json!({"plane": {"origin": [o.x, o.y, o.z], "x_dir": [f.u.x, f.u.y, f.u.z], "y_dir": [f.v.x, f.v.y, f.v.z]}, "name": "Name plate text"}),
        )?;
        let title: String = name.chars().filter(|c| c.is_ascii_graphic() || *c == ' ').take(28).collect();
        let _ = s.execute("sketch.text", &json!({"text": "CHECKING FIXTURE", "at": [0, h * 0.7], "height": h / 8.0}));
        let _ = s.execute(
            "sketch.text",
            &json!({"text": if title.trim().is_empty() { "PART".to_string() } else { title }, "at": [0, h * 0.42], "height": h / 8.0}),
        );
        let _ = s.execute("sketch.text", &json!({"text": "RPS 3-2-1  GAP 3.0", "at": [0, h * 0.15], "height": h / 10.0}));
        s.execute("sketch.finish", &json!({}))?;
        out["name_plate"] = json!(np);
    }
    Ok(out)
}

/// A tube bent along the points, each corner rounded by `bend` (a 3D sketch path: straight
/// lines and the bends as arcs, then a pipe of `diameter` along it).
fn bent_tube(s: &mut Session, pts: &[Vec3], bend: f64, diameter: f64, name: &str, cmd: &str) -> Result<String> {
    if pts.len() < 2 {
        return Err(bad(cmd, format!("{name}: no path")));
    }
    s.execute("sketch.create", &json!({"plane": "XY", "name": format!("{name} path")}))?;
    s.execute("sketch.options", &json!({"sketch_3d": true}))?;
    let mut curves: Vec<Value> = Vec::new();
    let mut from = pts[0];
    for i in 1..pts.len() {
        let here = pts[i];
        let last = i + 1 == pts.len();
        let (Some(a), Some(b)) = ((from - here).normalized(), if last { Some(Vec3::ZERO) } else { (pts[i + 1] - here).normalized() }) else {
            continue;
        };
        if last {
            let r = s.execute("sketch.line3d", &json!({"points": [[from.x, from.y, from.z], [here.x, here.y, here.z]]}))?;
            curves.extend(r["curves"].as_array().or(r["created"]["curves"].as_array()).cloned().unwrap_or_default());
            break;
        }
        // The bend: tangent points `t` back along each side, the arc between them.
        let half = (a.dot(b).clamp(-1.0, 1.0)).acos() / 2.0;
        let t = (bend / half.tan().max(1e-6)).min(from.dist(here) * 0.45).min(pts[i + 1].dist(here) * 0.45);
        let (p1, p2) = (here + a * t, here + b * t);
        let r = s.execute("sketch.line3d", &json!({"points": [[from.x, from.y, from.z], [p1.x, p1.y, p1.z]]}))?;
        curves.extend(r["curves"].as_array().or(r["created"]["curves"].as_array()).cloned().unwrap_or_default());
        let rad = t * half.tan();
        let Some(bis) = (a + b).normalized() else { continue };
        let centre = here + bis * (rad / half.sin().max(1e-6));
        let arc: Vec<[f64; 3]> = (0..=6)
            .map(|k| {
                let w = k as f64 / 6.0;
                let q = p1 + (p2 - p1) * w;
                let d = (q - centre).normalized().unwrap_or(bis);
                let on = centre + d * rad;
                [on.x, on.y, on.z]
            })
            .collect();
        let r = s.execute("sketch.spline3d", &json!({"points": arc}))?;
        curves.extend(r["curves"].as_array().or(r["created"]["curves"].as_array()).cloned().unwrap_or_default());
        from = p2;
    }
    let sketch = s.active_sketch;
    s.execute("sketch.finish", &json!({}))?;
    let before = bodies(s);
    s.execute("solid.pipe", &json!({"path_sketch": sketch, "path": curves, "diameter": diameter, "operation": "new", "body_name": name}))?;
    made_one(s, &before, cmd, name)
}

// ---------------------------------------------------------------------------------------------
// Block outline

fn round_outline(s: &mut Session, p: &Value) -> Result<Value> {
    one_step(s, p, round_outline_steps)
}

/// The convex hull of points in a plane, counter-clockwise.
fn hull(mut pts: Vec<(f64, f64)>) -> Vec<(f64, f64)> {
    pts.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
    pts.dedup_by(|a, b| (a.0 - b.0).abs() < 1e-6 && (a.1 - b.1).abs() < 1e-6);
    if pts.len() < 3 {
        return pts;
    }
    let cross = |o: (f64, f64), a: (f64, f64), b: (f64, f64)| (a.0 - o.0) * (b.1 - o.1) - (a.1 - o.1) * (b.0 - o.0);
    let mut lower: Vec<(f64, f64)> = Vec::new();
    for q in &pts {
        while lower.len() >= 2 && cross(lower[lower.len() - 2], lower[lower.len() - 1], *q) <= 1e-9 {
            lower.pop();
        }
        lower.push(*q);
    }
    let mut upper: Vec<(f64, f64)> = Vec::new();
    for q in pts.iter().rev() {
        while upper.len() >= 2 && cross(upper[upper.len() - 2], upper[upper.len() - 1], *q) <= 1e-9 {
            upper.pop();
        }
        upper.push(*q);
    }
    lower.pop();
    upper.pop();
    lower.extend(upper);
    lower
}

fn round_outline_steps(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "cf.round_outline";
    let block = str_(p, "block").ok_or_else(|| bad(cmd, "`block` must name the block"))?.to_string();
    let part = str_(p, "part").ok_or_else(|| bad(cmd, "`part` must name the part"))?.to_string();
    let margin = num(s, p, "margin", 8.0, cmd)?;
    if !(margin > 0.5 && margin < 500.0) {
        return Err(bad(cmd, "`margin` must be 0.5 to 500 mm"));
    }
    let down = dir_param(p, "down", cmd)?.unwrap_or(Vec3::Z * -1.0);
    let up = down * -1.0;
    let f = Frame::new(Vec3::ZERO, up, Vec3::X).ok_or_else(|| bad(cmd, "`down` has no length"))?;
    let (pts, lo, hi) = {
        let st = s.world_state();
        let pm = st.body(&part).ok_or_else(|| bad(cmd, format!("no body `{part}`")))?.mesh();
        let bm = st.body(&block).ok_or_else(|| bad(cmd, format!("no body `{block}`")))?.mesh();
        let pts: Vec<(f64, f64)> = pm.positions.iter().map(|q| (q.dot(f.u), q.dot(f.v))).collect();
        let hs = bm.positions.iter().map(|q| q.dot(up));
        let (lo, hi) = hs.fold((f64::MAX, f64::MIN), |(a, b), h| (a.min(h), b.max(h)));
        (pts, lo, hi)
    };
    if !(hi > lo) {
        return Err(bad(cmd, "the block has no height along `down`"));
    }
    let ring = hull(pts);
    if ring.len() < 3 {
        return Err(bad(cmd, "the part has no outline seen along `down`"));
    }
    // Each side moved out by the margin; at each corner an arc round the part's corner.
    let n = ring.len();
    let side_n = |a: (f64, f64), b: (f64, f64)| -> Option<(f64, f64)> {
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let l = (dx * dx + dy * dy).sqrt();
        (l > 1e-9).then(|| (dy / l, -dx / l))
    };
    let origin = f.at(0.0, 0.0, lo - 1.0);
    let name = format!("{block} outline");
    s.execute(
        "sketch.create",
        &json!({"plane": {"origin": [origin.x, origin.y, origin.z], "x_dir": [f.u.x, f.u.y, f.u.z], "y_dir": [f.v.x, f.v.y, f.v.z]}, "name": name}),
    )?;
    let mut corners = 0;
    for i in 0..n {
        let (prev, here, next) = (ring[(i + n - 1) % n], ring[i], ring[(i + 1) % n]);
        let (Some(n1), Some(n2)) = (side_n(prev, here), side_n(here, next)) else { continue };
        let start = (here.0 + n1.0 * margin, here.1 + n1.1 * margin);
        let end = (here.0 + n2.0 * margin, here.1 + n2.1 * margin);
        let turn = (n1.0 * n2.1 - n1.1 * n2.0).atan2(n1.0 * n2.0 + n1.1 * n2.1);
        if turn > 0.01 {
            s.execute("sketch.arc.center_point", &json!({"center": [here.0, here.1], "start": [start.0, start.1], "end": [end.0, end.1]}))?;
            corners += 1;
        } else if (start.0 - end.0).hypot(start.1 - end.1) > 1e-6 {
            s.execute("sketch.line", &json!({"points": [[start.0, start.1], [end.0, end.1]]}))?;
        }
        // The side to the next corner.
        let a = end;
        let b = (next.0 + n2.0 * margin, next.1 + n2.1 * margin);
        if (a.0 - b.0).hypot(a.1 - b.1) > 1e-6 {
            s.execute("sketch.line", &json!({"points": [[a.0, a.1], [b.0, b.1]]}))?;
        }
    }
    s.execute("sketch.finish", &json!({}))?;
    s.execute("solid.extrude", &json!({"sketch": name, "distance": hi - lo + 2.0, "operation": "intersect", "targets": [block]}))?;
    let _ = s.execute("browser.visibility", &json!({"visible": false, "items": [name]}));
    Ok(json!({"block": block, "corners": corners}))
}

// ---------------------------------------------------------------------------------------------
// Check

/// Is `q` inside a closed mesh (rays along three directions, the majority)?
fn inside_mesh(m: &solidcraft_geom::Mesh, q: Vec3) -> bool {
    let dirs = [Vec3::new(1.0, 0.000_37, 0.000_11), Vec3::new(0.000_23, 1.0, 0.000_41), Vec3::new(0.000_17, 0.000_29, 1.0)];
    let mut votes = 0;
    for d in dirs {
        let mut hits = 0;
        for t in &m.triangles {
            let (Some(a), Some(b), Some(c)) = (m.positions.get(t[0] as usize), m.positions.get(t[1] as usize), m.positions.get(t[2] as usize)) else {
                continue;
            };
            if ray_hits(q, d, *a, *b, *c).is_some() {
                hits += 1;
            }
        }
        if hits % 2 == 1 {
            votes += 1;
        }
    }
    votes >= 2
}

/// Where a ray from `o` along `d` meets a triangle (its distance along the ray).
fn ray_hits(o: Vec3, d: Vec3, a: Vec3, b: Vec3, c: Vec3) -> Option<f64> {
    let (e1, e2) = (b - a, c - a);
    let pv = d.cross(e2);
    let det = e1.dot(pv);
    if det.abs() < 1e-12 {
        return None;
    }
    let inv = 1.0 / det;
    let tv = o - a;
    let u = tv.dot(pv) * inv;
    if !(0.0..=1.0).contains(&u) {
        return None;
    }
    let qv = tv.cross(e1);
    let v = d.dot(qv) * inv;
    if v < 0.0 || u + v > 1.0 {
        return None;
    }
    let t = e2.dot(qv) * inv;
    (t > 1e-9).then_some(t)
}

fn check(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "cf.check";
    let part = str_(p, "part").ok_or_else(|| bad(cmd, "`part` must name the part"))?.to_string();
    let gap = num(s, p, "gap", 3.0, cmd)?;
    let contact = num(s, p, "contact", 0.05, cmd)?.max(0.0);
    let load = dir_param(p, "load", cmd)?.unwrap_or(Vec3::Z);
    let removable: Vec<String> = match p.get("removable").and_then(Value::as_array) {
        Some(l) => l.iter().filter_map(Value::as_str).map(str::to_string).collect(),
        None => vec!["Pin".into(), "Clamp".into()],
    };
    let st = s.world_state();
    let pb = st.body(&part).ok_or_else(|| bad(cmd, format!("no body `{part}`")))?;
    let pm = pb.mesh();
    let names: Vec<String> = match p.get("bodies").and_then(Value::as_array) {
        Some(l) => l.iter().filter_map(Value::as_str).map(str::to_string).collect(),
        None => st.bodies.iter().filter(|b| b.name != part && !b.body.is_surface() && s.body_visible(&b.name)).map(|b| b.name.clone()).collect(),
    };
    // The part's points: its corners and the middles of its triangles.
    let mut samples: Vec<Vec3> = pm.positions.clone();
    for t in &pm.triangles {
        if let (Some(a), Some(b), Some(c)) = (pm.positions.get(t[0] as usize), pm.positions.get(t[1] as usize), pm.positions.get(t[2] as usize)) {
            samples.push((*a + *b + *c) * (1.0 / 3.0));
        }
    }
    let pbb = pm.bounds();
    let mut items = Vec::new();
    let (mut touching, mut blocking, mut interfering) = (Vec::new(), Vec::new(), Vec::new());
    let mut findings = Vec::new();
    for name in names.iter().take(500) {
        let Some(b) = st.body(name) else { continue };
        let m = b.mesh();
        let bb = m.bounds();
        // Far off the part: no gap to read.
        let reach = 25.0;
        let near_box = bb.min.x - reach <= pbb.max.x
            && bb.max.x + reach >= pbb.min.x
            && bb.min.y - reach <= pbb.max.y
            && bb.max.y + reach >= pbb.min.y
            && bb.min.z - reach <= pbb.max.z
            && bb.max.z + reach >= pbb.min.z;
        let role = if removable.iter().any(|r| name.starts_with(r.as_str())) {
            "removable"
        } else if name.starts_with('A') && name.len() <= 3 {
            "rps pad"
        } else if name.starts_with("Bush") {
            "bushing"
        } else if name.contains("lock") {
            "block"
        } else {
            "fixture"
        };
        let mut min = (f64::MAX, Vec3::ZERO);
        let mut inside = false;
        if near_box {
            // Both ways: the part's points to the body, the body's corners to the part.
            for q in samples.iter().filter(|q| {
                q.x >= bb.min.x - reach
                    && q.x <= bb.max.x + reach
                    && q.y >= bb.min.y - reach
                    && q.y <= bb.max.y + reach
                    && q.z >= bb.min.z - reach
                    && q.z <= bb.max.z + reach
            }) {
                if let Some((on, _, d)) = nearest_on(&m, *q)
                    && d < min.0
                {
                    min = (d, on);
                }
            }
            for q in m.positions.iter().filter(|q| {
                q.x >= pbb.min.x - reach
                    && q.x <= pbb.max.x + reach
                    && q.y >= pbb.min.y - reach
                    && q.y <= pbb.max.y + reach
                    && q.z >= pbb.min.z - reach
                    && q.z <= pbb.max.z + reach
            }) {
                if let Some((on, _, d)) = nearest_on(&pm, *q)
                    && d < min.0
                {
                    min = (d, on);
                }
            }
            // Material of one in the other: a few of the body's corners inside the part, or the part's inside it.
            // How deep: the farthest a point of one inside the other is from its surface (more than
            // the meshes' own facets differ by, 0.1 mm, cuts into it).
            if min.0 < 1.0 {
                let mut deep = 0.0f64;
                for q in m.positions.iter().filter(|q| q.dist(min.1) < 6.0).take(80) {
                    if inside_mesh(&pm, *q) {
                        deep = deep.max(nearest_on(&pm, *q).map_or(0.0, |x| x.2));
                    }
                }
                for q in samples.iter().filter(|q| q.dist(min.1) < 6.0).take(80) {
                    if inside_mesh(&m, *q) {
                        deep = deep.max(nearest_on(&m, *q).map_or(0.0, |x| x.2));
                    }
                }
                inside = deep > 0.1;
            }
        }
        let touches = min.0 <= contact;
        if touches {
            touching.push(name.clone());
        }
        if inside {
            interfering.push(name.clone());
        }
        // In the way of lifting the part out: a ray up from the part meets it.
        if role != "removable" && near_box {
            let hit = pm.positions.iter().step_by((pm.positions.len() / 3000).max(1)).any(|q| {
                m.triangles.iter().any(|t| {
                    let (Some(a), Some(b2), Some(c)) =
                        (m.positions.get(t[0] as usize), m.positions.get(t[1] as usize), m.positions.get(t[2] as usize))
                    else {
                        return false;
                    };
                    ray_hits(*q + load * 0.01, load, *a, *b2, *c).is_some()
                })
            });
            if hit {
                blocking.push(name.clone());
            }
        }
        let min_gap = if min.0 == f64::MAX { Value::Null } else { json!((min.0 * 1000.0).round() / 1000.0) };
        items.push(json!({"body": name, "role": role, "min_gap": min_gap, "at": [min.1.x, min.1.y, min.1.z], "touches": touches, "inside": inside}));
        if role == "block" && min.0 < f64::MAX && (min.0 - gap).abs() > 0.5 && !touches {
            findings.push(format!("{name}: its closest gap to the part is {:.2} mm (nominal {gap})", min.0));
        }
        if role == "block" && touches {
            findings.push(format!("{name} touches the part: only the RPS pads and pins may"));
        }
    }
    for n in &blocking {
        findings.push(format!("{n} is in the way of lifting the part out"));
    }
    for n in &interfering {
        findings.push(format!("{n} cuts into the part"));
    }
    // What holds it up: the rest pads and the pins' bushes it sits on.
    let pads = touching.iter().filter(|n| (n.starts_with('A') && n.len() <= 3) || n.starts_with("Bush")).count();
    if pads < 3 {
        findings.push(format!("only {pads} rest pads or bushes hold the part: RPS needs 3 (3-2-1)"));
    }
    let ok = blocking.is_empty() && interfering.is_empty() && pads >= 3;
    Ok(json!({"items": items, "touching": touching, "blocking": blocking, "interfering": interfering, "ok": ok, "findings": findings, "gap": gap}))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A sheet part: a flat plate 120 × 40 × 3 on top of z = 20 with two Ø9 holes 90 apart.
    fn plate_part(s: &mut Session) -> String {
        s.execute("solid.box", &json!({"length": 120, "width": 40, "height": 3, "corner": [-60, -20, 20], "body_name": "Part"})).unwrap();
        for x in [-45, 45] {
            s.execute("solid.cylinder", &json!({"diameter": 9, "height": 10, "base": [x, 0, 15], "operation": "cut", "targets": ["Part"]})).unwrap();
        }
        "Part".into()
    }

    /// Owner: RPS pads under the part, a 4-way pin and a 2-way pin in its holes, a clamp on
    /// a pad, a base plate under it all, then the check: three pads and nothing in the way.
    #[test]
    fn a_fixture_for_a_plate_holds_it_by_its_rps() {
        let mut s = Session::default();
        let part = plate_part(&mut s);
        // A block under the part, 3 below it.
        s.execute("solid.box", &json!({"length": 140, "width": 60, "height": 30, "corner": [-70, -30, -13], "body_name": "Block 1"})).unwrap();
        let undo = s.undo.len();
        let r = s.execute("cf.rest_pad", &json!({"at": [-30, 10, 20]})).unwrap();
        assert_eq!(s.undo.len(), undo + 1, "one undo step");
        assert_eq!(r["body"], "A1");
        let bb = s.world_state().body("A1").unwrap().mesh().bounds();
        assert!((bb.max.z - 20.0).abs() < 1e-6 && (bb.min.z - 17.0).abs() < 1e-6, "from the gap up to the part: {bb:?}");
        s.execute("cf.rest_pad", &json!({"at": [-30, -10, 20]})).unwrap();
        s.execute("cf.rest_pad", &json!({"at": [30, 0, 20]})).unwrap();
        // The 4-way pin in the left hole: 0.05 under it, down into the block.
        let r = s.execute("cf.pin", &json!({"at": [-45, 4.5, 23], "block": "Block 1"})).unwrap();
        // Sizes as the example's, scaled to the hole: a taper Ø8 to Ø10, shank Ø6.5, grip Ø13.
        let taper: Vec<f64> = r["sizes"]["taper"].as_array().unwrap().iter().filter_map(Value::as_f64).collect();
        assert!(taper.len() == 2 && (taper[0] - 8.0).abs() < 1e-6 && (taper[1] - 10.0).abs() < 1e-6, "{r}");
        assert_eq!((r["sizes"]["shank"].as_f64(), r["sizes"]["grip"].as_f64()), (Some(6.5), Some(13.0)), "{r}");
        assert!((r["hole"]["diameter"].as_f64().unwrap() - 9.0).abs() < 0.02, "{r}");
        let ax = r["hole"]["axis"].as_array().unwrap().iter().map(|v| v.as_f64().unwrap()).collect::<Vec<_>>();
        assert!(ax[2] < -0.99, "into the fixture, down: {ax:?}");
        let pin = s.world_state().body("Pin B").unwrap().mesh().bounds();
        assert!(pin.max.z > 23.0 + 70.0 && pin.min.z < 0.0, "put in from above, through the hole into the bushing: {pin:?}");
        // The part sits on the bushing's flange, which sits on the block 3 below the part.
        let bush = s.world_state().body("Bush B").unwrap().mesh().bounds();
        assert!((bush.max.z - 20.0).abs() < 1e-6 && bush.min.z < 17.0 - 20.0, "{bush:?}");
        // The 2-way pin: its flats along the line to the 4-way pin (narrow in x, full in y).
        let r = s.execute("cf.pin", &json!({"at": [45, 4.5, 23], "kind": "diamond", "toward": [-45, 0, 23], "block": "Block 1"})).unwrap();
        assert_eq!(r["pin"], "Pin C");
        let st = s.world_state();
        let m = st.body("Pin C").unwrap().mesh();
        // Inside the hole's depth: cut away along x (toward the 4-way pin), whole across y.
        assert!(!inside_mesh(&m, Vec3::new(48.5, 0.0, 21.5)) && !inside_mesh(&m, Vec3::new(41.5, 0.0, 21.5)), "flats along x");
        assert!(inside_mesh(&m, Vec3::new(45.0, 4.0, 21.5)) && inside_mesh(&m, Vec3::new(45.0, -4.0, 21.5)), "full across y");
        drop(st);
        // The block's corners round the part's: 10 out from its outline, R10 at its corners.
        let r = s.execute("cf.round_outline", &json!({"block": "Block 1", "part": part, "margin": 10})).unwrap();
        assert_eq!(r["corners"], 4, "{r}");
        let st = s.world_state();
        let m = st.body("Block 1").unwrap().mesh();
        assert!(!inside_mesh(&m, Vec3::new(-69.0, -29.0, 0.0)) && inside_mesh(&m, Vec3::new(-69.0, 0.0, 0.0)), "corner rounded, side kept");
        drop(st);
        // A clamp pressing on A1 from above, standing on the block's bottom.
        let r = s.execute("cf.clamp", &json!({"at": [-30, 10, 23]})).unwrap();
        assert_eq!(r["bodies"][0], "Clamp 1");
        // The plate under everything, with feet, handles, datums and a name plate.
        let r = s.execute("cf.base_plate", &json!({"part": part, "name": "PLATE TEST"})).unwrap();
        let st = s.world_state();
        let plate = st.body("Base plate").unwrap().mesh().bounds();
        assert!((plate.max.z - -13.0).abs() < 1e-6 && (plate.min.z - -33.0).abs() < 1e-6, "under the lowest body: {plate:?}");
        assert!(plate.min.x <= -100.0 && plate.max.x >= 100.0, "the margin round it: {plate:?}");
        assert_eq!(r["feet"].as_array().unwrap().len(), 4);
        assert_eq!(r["handles"].as_array().unwrap().len(), 2);
        assert_eq!(r["datums"].as_array().unwrap().len(), 3);
        assert!(st.sketches.iter().any(|k| k.name == "CF grid"));
        drop(st);
        // The check: three pads hold it, the pins and clamp touch (removable), nothing blocks.
        let c = s.execute("cf.check", &json!({"part": part})).unwrap();
        let touching: Vec<&str> = c["touching"].as_array().unwrap().iter().filter_map(Value::as_str).collect();
        for want in ["A1", "A2", "A3"] {
            assert!(touching.contains(&want), "{want} touches: {c}");
        }
        assert!(c["blocking"].as_array().unwrap().is_empty(), "{c}");
        assert!(!touching.contains(&"Block 1"), "the block keeps its gap: {c}");
        assert_eq!(c["ok"], true, "{c}");
    }

    #[test]
    fn fixture_parts_refuse_bad_picks_with_advice() {
        let mut s = Session::default();
        plate_part(&mut s);
        let e = s.execute("cf.pin", &json!({"at": [0, 0, 23]})).unwrap_err().to_string();
        assert!(e.contains("no round hole"), "{e}");
        let e = s.execute("cf.pin", &json!({"at": [45, 4.5, 23], "kind": "diamond"})).unwrap_err().to_string();
        assert!(e.contains("toward"), "{e}");
        let e = s.execute("cf.rest_pad", &json!({"at": [0, 0, 80]})).unwrap_err().to_string();
        assert!(e.contains("off the part"), "{e}");
        assert_eq!(s.world_state().bodies.len(), 1, "nothing left behind");
        assert!(s.execute("cf.base_plate", &json!({"part": "Part", "down": [1, 1, 0]})).is_err());
    }
}
