//! A machine from a file made ready to simulate (owner: "it must work on real jobs"): pick the
//! solids that move, say how, and they get a component and a joint of their own; or make them a
//! part that is carried, or a conveyor that carries. Whatever tree the file came with stays as it
//! is but for the solids picked.

use std::collections::BTreeSet;

use serde_json::{Value, json};
use solidcraft_geom::{Aabb3, Vec3};

use super::CommandSpec;
use super::sim_kit::{keep_conveyor, num, whole};
use crate::params::{bad, str_, string_list, vec3};
use crate::{Result, Session};

pub static COMMANDS: &[CommandSpec] = &[CommandSpec::new("sim.mover", "Make It Move", mover).at("SOLID", "SIM").icon("sim_mover").params(
    "bodies?: [names], components?: [ids or names] (every solid in them): what moves together; kind?: slide|turn|part|belt (default slide; part: \
     carried by grippers and conveyors; belt: a conveyor, parts stand on its top); direction?: X|-X|Y|-Y|Z|-Z or [x,y,z] (the way it goes, \
     or the axis it turns about; default worked out from its round faces); at?: [x,y,z] (turn: a point on the axis; default the middle of its \
     largest round face); stroke?: mm or deg (default 50 mm, 90°); against?: component it moves on (default what stands still; another mover \
     carries it along); name?. → kind, component, joint?, direction, stroke",
)];

fn mover(s: &mut Session, p: &Value) -> Result<Value> {
    whole(s, p, steps)
}

const CMD: &str = "sim.mover";
const TWICE: &str =
    "that part is placed more than once in the file, so one of them can't be taken alone yet: save the file without repeated instances, or pick another";

/// Every component in `top`'s contents, itself first.
fn within(s: &Session, top: u64) -> BTreeSet<u64> {
    let (mut all, mut todo) = (BTreeSet::new(), vec![top]);
    while let Some(c) = todo.pop() {
        if all.insert(c) {
            todo.extend(s.doc.occurrences.iter().filter(|o| o.parent == c).map(|o| o.component));
        }
    }
    all
}

/// The bodies meant, by name.
fn picked(s: &Session, p: &Value) -> Result<BTreeSet<String>> {
    let st = s.model.state();
    let mut out: BTreeSet<String> = string_list(p, "bodies").into_iter().collect();
    if let Some(b) = out.iter().find(|b| st.body(b).is_none()) {
        if s.world_state().body(b).is_some() {
            return Err(bad(CMD, TWICE));
        }
        return Err(bad(CMD, format!("no body `{b}`")));
    }
    for v in p.get("components").and_then(Value::as_array).into_iter().flatten() {
        let id = super::joints::occurrence_id(s, Some(v), CMD)?;
        let top = s.doc.occurrences.iter().find(|o| o.id == id).map(|o| o.component).ok_or_else(|| bad(CMD, "pick a component, not the whole design"))?;
        let all = within(s, top);
        out.extend(st.bodies.iter().filter(|b| all.contains(&s.doc.model_body_component(b))).map(|b| b.name.clone()));
    }
    if out.is_empty() {
        return Err(bad(CMD, "pick the solids that move first"));
    }
    if out.len() > 1000 {
        return Err(bad(CMD, "pick at most 1000 solids"));
    }
    Ok(out)
}

/// The slanting triangles of the bodies' round faces about `w` (world): middle, normal, area.
/// Whatever program made the file, a round face is strips whose normals stand square to its axis.
fn strips(s: &Session, bodies: &BTreeSet<String>, w: Vec3) -> Vec<(Vec3, Vec3, f64)> {
    let st = s.world_state();
    let mut out = Vec::new();
    for b in st.bodies.iter().filter(|b| bodies.contains(&b.name)) {
        let m = b.mesh();
        for t in &m.triangles {
            let [a, b, c] = t.map(|i| m.positions.get(i as usize).copied().unwrap_or_default());
            let n = (b - a).cross(c - a);
            let (area, Some(n)) = (n.len() / 2.0, n.normalized()) else { continue };
            // Flat faces square to the axes say nothing.
            let flat = [Vec3::X, Vec3::Y, Vec3::Z].iter().any(|v| n.dot(*v).abs() > 0.9999);
            if !flat && n.dot(w).abs() < 1e-3 {
                // The middle across the strip, not of the triangle: only that lies square over the axis.
                let side = n.cross(w);
                let x = [a, b, c].map(|v| (v - a).dot(side));
                let (lo, hi) = (x.iter().copied().fold(f64::INFINITY, f64::min), x.iter().copied().fold(f64::NEG_INFINITY, f64::max));
                out.push((a + side * ((lo + hi) / 2.0), n, area));
            }
        }
    }
    out.sort_by(|a: &(Vec3, Vec3, f64), b| b.2.total_cmp(&a.2));
    out
}

/// The way (X, Y or Z) the most round face of the bodies runs along, when there is any.
fn round_axis(s: &Session, bodies: &BTreeSet<String>) -> Option<Vec3> {
    [Vec3::X, Vec3::Y, Vec3::Z]
        .into_iter()
        .filter(|w| axis_point(s, bodies, *w).is_some())
        .map(|w| (w, strips(s, bodies, w).iter().map(|x| x.2).sum::<f64>()))
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .map(|x| x.0)
}

/// How far the line through `mid` along `n` passes from the axis `w` through `at`.
fn line_gap(at: Vec3, mid: Vec3, n: Vec3, w: Vec3) -> f64 {
    (at - mid).dot(n.cross(w)).abs()
}

/// The point the most round face about `w` turns round: every pair of slanting strips gives one;
/// the one most area agrees on.
fn axis_point(s: &Session, bodies: &BTreeSet<String>, w: Vec3) -> Option<Vec3> {
    let mut strips = strips(s, bodies, w);
    strips.truncate(600);
    let mut best: Option<(f64, Vec3)> = None;
    for (i, (p, n, _)) in strips.iter().enumerate().take(80) {
        for (q, m, _) in strips.iter().skip(i + 1).take(40) {
            // Where the two normals' lines meet, seen along the axis.
            let side = m.cross(w);
            let turn = n.dot(side);
            if turn.abs() < 0.05 {
                continue;
            }
            let c = *p + *n * ((*q - *p).dot(side) / turn);
            // Any two lines meet somewhere: five that agree make a round face.
            let area: f64 = strips.iter().filter(|x| line_gap(c, x.0, x.1, w) < 0.05).map(|x| x.2).sum();
            let ways = strips.iter().filter(|x| line_gap(c, x.0, x.1, w) < 0.05).count();
            if ways >= 5 && best.as_ref().is_none_or(|b| area > b.0) {
                best = Some((area, c));
            }
        }
    }
    best.map(|b| b.1)
}

fn direction(p: &Value) -> Result<Option<Vec3>> {
    match p.get("direction") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(t)) => match t.as_str() {
            "X" => Ok(Some(Vec3::X)),
            "-X" => Ok(Some(-Vec3::X)),
            "Y" => Ok(Some(Vec3::Y)),
            "-Y" => Ok(Some(-Vec3::Y)),
            "Z" => Ok(Some(Vec3::Z)),
            "-Z" => Ok(Some(-Vec3::Z)),
            _ => Err(bad(CMD, "`direction` is X, -X, Y, -Y, Z, -Z or [x, y, z]")),
        },
        Some(v) => vec3(v).and_then(Vec3::normalized).map(Some).ok_or_else(|| bad(CMD, "`direction` must be a direction")),
    }
}

fn steps(s: &mut Session, p: &Value) -> Result<Value> {
    let kind = str_(p, "kind").unwrap_or("slide");
    if !["slide", "turn", "part", "belt"].contains(&kind) {
        return Err(bad(CMD, "`kind` is slide, turn, part or belt"));
    }
    let bodies = picked(s, p)?;
    let given = direction(p)?;
    let mut bounds = Aabb3::EMPTY;
    for b in s.world_state().bodies.iter().filter(|b| bodies.contains(&b.name)) {
        bounds = bounds.union(&b.mesh().bounds());
    }
    if bounds.is_empty() {
        return Err(bad(CMD, "what is picked has no solid"));
    }
    let used = |n: &str| s.doc.find_component(n).is_some() || s.doc.assembly.joints.iter().any(|j| j.name == n) || s.doc.assembly.conveyors.iter().any(|c| c.name == n);
    let base = match kind {
        "part" => "Part",
        "belt" => "Conveyor",
        _ => "Mover",
    };
    let name = match str_(p, "name").map(str::trim).filter(|n| !n.is_empty()) {
        Some(n) if n.len() > 60 => return Err(bad(CMD, "the name is too long")),
        Some(n) if used(n) => return Err(bad(CMD, format!("there is a `{n}` already"))),
        Some(n) => n.to_string(),
        None => (1..1000).map(|k| format!("{base} {k}")).find(|n| !used(n)).unwrap_or_else(|| base.to_string()),
    };
    if kind == "belt" {
        let size = bounds.max - bounds.min;
        let along = given.unwrap_or(if size.x >= size.y { Vec3::X } else { Vec3::Y });
        let level = along.z.abs() < 1e-9 && (along.x.abs() > 0.9999 || along.y.abs() > 0.9999);
        if !level {
            return Err(bad(CMD, "a conveyor runs along X, -X, Y or -Y"));
        }
        let (length, width) = if along.x.abs() > 0.5 { (size.x, size.y) } else { (size.y, size.x) };
        let c = bounds.center();
        let at = Vec3::new(c.x, c.y, bounds.max.z) - along * (length / 2.0);
        keep_conveyor(s, &name, at, along, length, width, None);
        return Ok(json!({"kind": kind, "conveyor": name, "direction": [along.x, along.y, along.z], "length": length, "width": width, "top": at.z}));
    }
    // Before the solids are taken: a round face says which way.
    let axis = (kind != "part" && given.is_none()).then(|| round_axis(s, &bodies)).flatten();
    let way = given.or(axis);
    let turns = kind == "turn";
    let stroke = num(p, "stroke", if turns { 90.0 } else { 50.0 }, 0.01..=if turns { 3600.0 } else { 100_000.0 }, CMD)?;
    let at = match p.get("at").filter(|v| !v.is_null()) {
        Some(v) => vec3(v).filter(|v| v.len() < 1e6).ok_or_else(|| bad(CMD, "`at` must be a point [x, y, z]"))?,
        None if turns => way
            .and_then(|w| axis_point(s, &bodies, w))
            .ok_or_else(|| bad(CMD, "no round face to turn about: pick its shaft or hole too, or give `at`"))?,
        None => bounds.center(),
    };
    let against = match p.get("against").filter(|v| !v.is_null() && v.as_str() != Some("")) {
        None => 0,
        Some(v) => super::joints::occurrence_id(s, Some(v), CMD)?,
    };
    if kind != "part" && way.is_none() {
        return Err(bad(CMD, "which way does it go? Give a direction: it has no round face to tell from"));
    }
    let occurrence = gather(s, &bodies, &name)?;
    if occurrence == against {
        return Err(bad(CMD, "it can't move against itself"));
    }
    let component = s.doc.occurrences.iter().find(|o| o.id == occurrence).map(|o| o.component).and_then(|c| s.doc.components.iter().find(|x| x.id == c)).map(|c| c.name.clone());
    let mut out = json!({"kind": kind, "component": component, "occurrence": occurrence});
    let Some(way) = way.filter(|_| kind != "part") else { return Ok(out) };
    s.execute(
        "joint.as_built",
        &json!({"type": if turns { "revolute" } else { "slider" }, "a": against, "b": occurrence, "name": name, "limits": [[0, stroke]],
            "at": {"frame": {"origin": [at.x, at.y, at.z], "z": [way.x, way.y, way.z]}}}),
    )?;
    out["joint"] = json!(name);
    out["direction"] = json!([way.x, way.y, way.z]);
    out["stroke"] = json!(stroke);
    out["at"] = json!([at.x, at.y, at.z]);
    Ok(out)
}

/// The occurrence that holds exactly `bodies` and stands free in the design: the one there is,
/// or a new component they are moved to.
fn gather(s: &mut Session, bodies: &BTreeSet<String>, name: &str) -> Result<u64> {
    let st = s.model.state();
    let homes: BTreeSet<u64> = st.bodies.iter().filter(|b| bodies.contains(&b.name)).map(|b| s.doc.model_body_component(b)).collect();
    if let Some(only) = homes.first().copied().filter(|c| homes.len() == 1 && *c != 0) {
        let whole = st.bodies.iter().filter(|b| s.doc.model_body_component(b) == only).all(|b| bodies.contains(&b.name));
        let placed: Vec<_> = s.doc.occurrences.iter().filter(|o| o.component == only).collect();
        if let [o] = placed.as_slice()
            && whole
            && o.parent == 0
            && !o.grounded
            && !s.doc.assembly.joints.iter().any(|j| j.a.occurrence == o.id || j.b.occurrence == o.id)
            && !s.doc.occurrences.iter().any(|x| x.parent == only)
        {
            return Ok(o.id);
        }
    }
    s.execute("component.activate", &json!({"component": "root"}))?;
    let made = s.execute("component.create", &json!({"name": name}))?;
    let to = made["component"].as_u64().or_else(|| s.doc.find_component(name)).ok_or_else(|| bad(CMD, "component"))?;
    s.execute("component.activate", &json!({"component": "root"}))?;
    s.execute("component.move_bodies", &json!({"bodies": bodies, "component": to})).map_err(|e| {
        if e.to_string().contains("shared instances") {
            bad(CMD, TWICE)
        } else {
            e
        }
    })?;
    s.doc.occurrence_of(to).map(|o| o.id).ok_or_else(|| bad(CMD, "component"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use solidcraft_doc::{apply_point, joints};

    fn run(s: &mut Session, id: &str, p: Value) -> Value {
        s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"))
    }

    /// The gantry as a customer's file: written as STEP and read into a new design.
    fn from_file() -> Session {
        let mut a = Session::default();
        run(&mut a, "sim.gantry", json!({"pick": [0, 0, 240], "place": [0, 330, 240]}));
        let dir = std::env::temp_dir().join(format!("solidcraft-mover-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("machine.step");
        run(&mut a, "file.export", json!({"path": path.to_string_lossy()}));
        let mut s = Session::default();
        run(&mut s, "file.insert_step", json!({"path": path.to_string_lossy()}));
        let _ = std::fs::remove_dir_all(&dir);
        s
    }

    fn names(s: &Session, has: &str) -> Vec<String> {
        s.model.state().bodies.iter().filter(|b| b.name.contains(has)).map(|b| b.name.clone()).collect()
    }

    fn center(s: &Session, body: &str) -> Vec3 {
        s.world_state().body(body).unwrap().mesh().bounds().center()
    }

    /// Owner: a customer's machine opened from STEP gets its movements by picking solids: the
    /// carriage along the beam, the ram on it down its own rod; both go in a program, and the
    /// check does not call parts that fit into each other a collision.
    #[test]
    fn a_step_machine_is_made_to_move() {
        let mut s = from_file();
        let before: Vec<(String, Vec3)> = s.world_state().bodies.iter().map(|b| (b.name.clone(), b.mesh().bounds().center())).collect();
        let (carriage, mut ram) = (names(&s, "Carriage"), names(&s, "Ram"));
        ram.extend(names(&s, "Finger"));
        assert!(carriage.len() >= 3 && ram.len() >= 7, "{carriage:?} {ram:?}");
        let undo = s.undo.len();
        let r = run(&mut s, "sim.mover", json!({"bodies": carriage, "direction": "Y", "stroke": 330, "name": "Travel"}));
        assert_eq!(s.undo.len(), undo + 1);
        assert_eq!(r["joint"], "Travel");
        // Down its rod: the way comes from the round faces.
        let r = run(&mut s, "sim.mover", json!({"bodies": ram, "against": "Travel", "stroke": 100, "name": "Lift"}));
        assert_eq!(r["direction"], json!([0.0, 0.0, 1.0]), "{r}");
        for (n, c) in &before {
            assert!(center(&s, n).dist(*c) < 1e-6, "{n} stays where it was");
        }
        run(&mut s, "joint.drive", json!({"joint": "Travel", "value": 200}));
        run(&mut s, "joint.drive", json!({"joint": "Lift", "value": 50}));
        let was = |n: &str| before.iter().find(|b| b.0 == n).unwrap().1;
        assert!(center(&s, &ram[0]).dist(was(&ram[0]) + Vec3::new(0.0, 200.0, 50.0)) < 1e-6);
        assert!(center(&s, &carriage[0]).dist(was(&carriage[0]) + Vec3::new(0.0, 200.0, 0.0)) < 1e-6);
        run(&mut s, "joint.drive", json!({"joint": "Travel", "value": 0}));
        run(&mut s, "joint.drive", json!({"joint": "Lift", "value": 0}));
        let p = run(&mut s, "sim.program", json!({"steps": [{"move": "Travel", "to": 330}, {"move": "Travel", "to": 0}]}));
        let rep = run(&mut s, "sim.report", json!({"study": p["study"]}));
        assert_eq!(rep["clear"], true, "{}", rep["collisions"]);
    }

    /// A door on its pin turns about the pin, wherever that is.
    #[test]
    fn a_door_turns_about_its_pin() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"corner": [100, 40, 0], "length": 200, "width": 10, "height": 150, "body_name": "Leaf"}));
        run(&mut s, "solid.cylinder", json!({"base": [100, 45, 0], "diameter": 16, "height": 160, "body_name": "Pin", "operation": "new"}));
        let r = run(&mut s, "sim.mover", json!({"bodies": ["Leaf", "Pin"], "kind": "turn", "name": "Door"}));
        assert_eq!(r["direction"], json!([0.0, 0.0, 1.0]));
        let at = vec3(&r["at"]).unwrap();
        assert!((at.x - 100.0).abs() < 0.05 && (at.y - 45.0).abs() < 0.05, "{at:?}");
        run(&mut s, "joint.drive", json!({"joint": "Door", "value": 90}));
        let c = center(&s, "Leaf");
        assert!((c.x - 100.0).abs() < 0.2 && (c.y - 145.0).abs() < 0.2, "{c:?}");
    }

    /// Solids made a conveyor and a part run in a live simulation and in a program.
    #[test]
    fn parts_and_belts_come_from_any_solids() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 600, "width": 100, "height": 200, "body_name": "Frame"}));
        run(&mut s, "solid.box", json!({"corner": [20, 30, 200], "length": 40, "width": 40, "height": 30, "body_name": "Plate", "operation": "new"}));
        let r = run(&mut s, "sim.mover", json!({"bodies": ["Frame"], "kind": "belt"}));
        assert_eq!((r["length"].as_f64(), r["top"].as_f64()), (Some(600.0), Some(200.0)));
        let r = run(&mut s, "sim.mover", json!({"bodies": ["Plate"], "kind": "part"}));
        assert_eq!(r["component"], "Part 1");
        let mut l = crate::sim_live::Live::new(&s).unwrap();
        l.outputs[0].value = 1;
        l.tick(1.0).unwrap();
        let o = l.s.doc.occurrence_of(l.s.doc.find_component("Part 1").unwrap()).unwrap().id;
        let x = apply_point(&joints::occurrence_world(&l.s.doc, o), Vec3::ZERO).x;
        assert!((x - 120.0).abs() < 1.0, "{x}");
        let p = run(&mut s, "sim.program", json!({"steps": [{"convey": "Part 1", "along": [1, 0, 0], "distance": 300}]}));
        assert_eq!(run(&mut s, "sim.report", json!({"study": p["study"]}))["clear"], true);
    }

    #[test]
    fn what_can_not_move_says_why() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Cube"}));
        for (p, want) in [
            (json!({}), "pick the solids"),
            (json!({"bodies": ["Nope"]}), "no body"),
            (json!({"bodies": ["Cube"]}), "which way"),
            (json!({"bodies": ["Cube"], "kind": "turn", "direction": "Z"}), "no round face"),
            (json!({"bodies": ["Cube"], "direction": "up"}), "direction"),
            (json!({"bodies": ["Cube"], "direction": "X", "stroke": -4}), "stroke"),
            (json!({"bodies": ["Cube"], "kind": "belt", "direction": "Z"}), "conveyor runs"),
        ] {
            let n = s.doc.occurrences.len();
            let e = s.execute("sim.mover", &p).unwrap_err().to_string();
            assert!(e.contains(want), "{p}: {e}");
            assert_eq!(s.doc.occurrences.len(), n);
        }
    }
}
