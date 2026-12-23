//! How a welding jig and a checking fixture are used, step by step (owner: "how is it welded, how
//! do the parts go in and out; how is the CF used, what comes first and what after"): each is
//! made with its parts and its whole job as a simulation.

use serde_json::{Value, json};
use solidcraft_geom::Vec3;

use super::CommandSpec;
use super::sim_kit::{BLUE, FRAME, ORANGE, Part, STEEL, at, ground, make, named, whole};
use crate::{Result, Session};

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new("sim.weld_jig", "Welding Jig", weld_jig).at("SOLID", "SIM").icon("sim_welding").params(
        "at?: [x,y,z] (middle of the base's top; default the origin); name?. Makes a welding jig with rests, pins and four clamps, a plate and a \
         bracket, a torch, and its job: parts on, clamps closed in order, two seams welded, clamps opened, the welded part out. → plate, bracket, \
         torch, clamps (joints), study",
    ),
    CommandSpec::new("sim.check_fixture", "Checking Fixture Use", check_fixture).at("SOLID", "SIM").icon("sim_checking").params(
        "at?: [x,y,z] (middle of the base's top; default the origin); name?. Makes a checking fixture (rests, pins, two clamps, blocks 3 mm from the \
         part), a cover with one side made wrong, a gauge, and its job: part on, clamps, gap, flush and holes checked one by one and measured on \
         the model, result, part off. → part, gauge, clamps (joints), study, points",
    ),
];

/// An arm swinging about `axis` through `o`; at 0 it is closed, at `open` degrees open.
fn hinge(s: &mut Session, name: &str, a: &str, b: &str, o: Vec3, axis: Vec3, open: f64) -> Result<()> {
    s.execute(
        "joint.as_built",
        &json!({"type": "revolute", "a": a, "b": b, "name": name, "limits": [[0, open]],
            "at": {"frame": {"origin": [o.x, o.y, o.z], "z": [axis.x, axis.y, axis.z]}}}),
    )
    .map(|_| ())
}

const YELLOW: &str = "#e0b13a";
const COPPER: &str = "#c8793a";
const DARK: &str = "#3a4048";
const PART: &str = "#b9c4d0";

fn pt(v: Vec3) -> Value {
    json!([v.x, v.y, v.z])
}

fn weld_jig(s: &mut Session, p: &Value) -> Result<Value> {
    whole(s, p, weld_steps)
}

pub(super) fn weld_steps(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sim.weld_jig";
    let o = at(p, cmd)?;
    let name = named(s, p, "Weld Jig", " Base", cmd)?;
    let c = |x: &str| format!("{name} {x}");
    let q = |x: f64, y: f64, z: f64| o + Vec3::new(x, y, z);
    let boxed = |a: [f64; 3], b: [f64; 3], colour| Part::block(q(a[0], a[1], a[2]), q(b[0], b[1], b[2]), colour);
    // The parts: a plate on rests 40 high, a bracket standing on it.
    let (rest, t, tall) = (40.0, 3.0, 90.0);
    let top = rest + t;
    // The clamps on the bracket work this high, over the torch.
    let high = top + 81.0;
    let mut base = vec![boxed([-210.0, -170.0, -25.0], [210.0, 170.0, 0.0], FRAME)];
    for x in [-1.0, 1.0] {
        for y in [-1.0, 1.0] {
            base.push(Part::rod(q(x * 85.0, y * 35.0, 0.0), Vec3::Z, 24.0, rest, STEEL));
            // The posts the bracket's clamps turn on.
            base.push(boxed([x * 25.0 - 14.0, y * 118.0 - 10.0, 0.0], [x * 25.0 + 14.0, y * 118.0 + 10.0, high - 16.0], DARK));
        }
        // A pin with its collar, and the post of the plate's clamp.
        base.push(Part::rod(q(x * 88.0, 0.0, 0.0), Vec3::Z, 16.0, rest, STEEL));
        base.push(Part::rod(q(x * 88.0, 0.0, 0.0), Vec3::Z, 10.0, top + 5.0, YELLOW));
        base.push(boxed([x * 150.0 - 10.0, -49.0, 0.0], [x * 150.0 + 10.0, -21.0, top + 8.0], DARK));
    }
    make(s, &c("Base"), &base)?;
    make(
        s,
        &c("Plate"),
        &[
            boxed([-105.0, -60.0, rest], [105.0, 60.0, top], PART),
            Part::rod(q(-88.0, 0.0, rest - 1.0), Vec3::Z, 10.3, t + 2.0, PART).cut(),
            Part::rod(q(88.0, 0.0, rest - 1.0), Vec3::Z, 10.3, t + 2.0, PART).cut(),
        ],
    )?;
    make(s, &c("Bracket"), &[boxed([-60.0, -t / 2.0, top], [60.0, t / 2.0, top + tall], "#8fb7dd")])?;
    // The plate's clamps, one each side, over a rest.
    for (n, x) in [("Clamp 1", -1.0f64), ("Clamp 2", 1.0)] {
        let (a, b) = (x * 160.0, x * 77.0);
        make(
            s,
            &c(n),
            &[
                boxed([a.min(b), -43.0, top + 16.0], [a.max(b), -27.0, top + 30.0], BLUE),
                Part::rod(q(x * 85.0, -35.0, top), Vec3::Z, 12.0, 18.0, COPPER),
            ],
        )?;
    }
    // The bracket's: the stop behind it, then the clamp against it; two arms each on one shaft.
    for (n, y, colour) in [("Stop 3", 1.0f64, YELLOW), ("Clamp 4", -1.0, BLUE)] {
        let mut arm = vec![Part::rod(q(-48.0, y * 118.0, high), Vec3::X, 14.0, 96.0, STEEL)];
        for x in [-25.0, 25.0] {
            let (a, b) = (y * 124.0, y * 12.0);
            arm.push(boxed([x - 7.0, a.min(b), high - 6.0], [x + 7.0, a.max(b), high + 6.0], colour));
            let face = y * t / 2.0;
            arm.push(Part::rod(q(x, face, high), Vec3::Y * y, 14.0, 12.0, COPPER));
        }
        make(s, &c(n), &arm)?;
    }
    // The torch stands beside the jig, its nozzle down at 45° toward the seam.
    let tip = q(-50.0, -170.0, top + 150.0);
    let back = Vec3::new(0.0, -1.0, 1.0) * std::f64::consts::FRAC_1_SQRT_2;
    make(
        s,
        &c("Torch"),
        &[
            Part::rod(tip + back * 1.0, back, 2.0, 14.0, COPPER),
            Part::rod(tip + back * 12.0, back, 15.0, 34.0, COPPER),
            Part::rod(tip + back * 44.0, back, 19.0, 44.0, DARK),
        ],
    )?;
    ground(s, &c("Base"))?;
    let joints = [c("Clamp 1 swing"), c("Clamp 2 swing"), c("Stop 3 swing"), c("Clamp 4 swing")];
    hinge(s, &joints[0], &c("Base"), &c("Clamp 1"), q(-150.0, -35.0, top + 23.0), -Vec3::Y, 95.0)?;
    hinge(s, &joints[1], &c("Base"), &c("Clamp 2"), q(150.0, -35.0, top + 23.0), Vec3::Y, 95.0)?;
    hinge(s, &joints[2], &c("Base"), &c("Stop 3"), q(0.0, 118.0, high), -Vec3::X, 95.0)?;
    hinge(s, &joints[3], &c("Base"), &c("Clamp 4"), q(0.0, -118.0, high), Vec3::X, 95.0)?;
    let mut out = json!({"name": name, "plate": c("Plate"), "bracket": c("Bracket"), "torch": c("Torch"), "clamps": joints});
    if !p.get("program").and_then(Value::as_bool).unwrap_or(true) {
        return Ok(out);
    }
    // The parts wait on a table in front of the jig, as high as they are brought in.
    let (front, up) = (430.0, 250.0);
    for (n, dx) in [("Plate", -130.0), ("Bracket", 130.0)] {
        let id = s.doc.find_component(&c(n)).and_then(|x| s.doc.occurrence_of(x)).map(|o| o.id);
        if let Some(x) = s.doc_mut().occurrences.iter_mut().find(|x| Some(x.id) == id) {
            x.transform[3][0] += dx;
            x.transform[3][1] -= front;
        }
    }
    let bring = |n: &str, dx: f64| {
        json!({"sequence": [
            {"convey": c(n), "along": [0, 0, 1], "distance": up, "time": 0.5},
            {"convey": c(n), "along": [-dx, front, 0], "distance": dx.hypot(front), "time": 0.9},
            {"convey": c(n), "along": [0, 0, -1], "distance": up, "time": 0.8},
        ], "name": if n == "Plate" { "1st part in: the plate onto its pins and rests" } else { "2nd part in: the bracket against the stop" }})
    };
    let swing = |j: usize, to: f64| json!({"move": joints[j], "to": to, "time": 0.6});
    let seam = |y: f64, x0: f64, x1: f64| json!([pt(q(x0, y, top)), pt(q(x1, y, top))]);
    let gone = up + 60.0;
    let both = json!([c("Plate"), c("Bracket")]);
    let steps = json!([
        {"name": "All clamps open, jig clean", "together": [swing(0, 95.0), swing(1, 95.0), swing(2, 95.0), swing(3, 95.0)]},
        bring("Plate", -130.0),
        {"name": "Clamp 1 closes on the plate", "move": joints[0], "to": 0, "time": 0.6},
        {"name": "Clamp 2 closes on the plate", "move": joints[1], "to": 0, "time": 0.6},
        {"name": "The stop for the bracket comes down", "move": joints[2], "to": 0, "time": 0.6},
        bring("Bracket", 130.0),
        {"name": "Clamp 4 pushes the bracket on its stop", "move": joints[3], "to": 0, "time": 0.6},
        {"name": "Weld seam 1", "weld": c("Plate"), "along": seam(-t / 2.0, -50.0, 50.0), "torch": c("Torch"), "tip": pt(tip), "size": 5, "time": 3.0},
        {"name": "Torch round to the other side", "convey": c("Torch"), "round": [o.x, o.y], "angle": 180, "time": 1.0},
        {"name": "Weld seam 2", "weld": c("Plate"), "along": seam(t / 2.0, 50.0, -50.0), "torch": c("Torch"), "tip": pt(tip), "size": 5, "time": 3.0},
        {"name": "Torch away, let it cool", "together": [{"convey": c("Torch"), "round": [o.x, o.y], "angle": -180, "time": 1.2}, {"wait": 1.8}]},
        {"name": "Clamp 4 opens first", "move": joints[3], "to": 95, "time": 0.5},
        {"name": "The stop opens", "move": joints[2], "to": 95, "time": 0.5},
        {"name": "Clamps 1 and 2 open last", "together": [swing(0, 95.0), swing(1, 95.0)]},
        {"name": "The welded part straight up off the pins", "convey": both, "along": [0, 0, 1], "distance": gone, "time": 1.0},
        {"name": "Part out", "convey": both, "along": [0, -1, 0], "distance": front, "time": 1.0},
        {"name": "Set it down", "convey": both, "along": [0, 0, -1], "distance": gone, "time": 0.7},
    ]);
    let r = s.execute("sim.program", &json!({"name": format!("{name} job"), "steps": steps}))?;
    out["study"] = r["study"].clone();
    out["seconds"] = r["seconds"].clone();
    Ok(out)
}

fn check_fixture(s: &mut Session, p: &Value) -> Result<Value> {
    whole(s, p, check_steps)
}

pub(super) fn check_steps(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sim.check_fixture";
    let o = at(p, cmd)?;
    let name = named(s, p, "CF", " Base", cmd)?;
    let c = |x: &str| format!("{name} {x}");
    let q = |x: f64, y: f64, z: f64| o + Vec3::new(x, y, z);
    let boxed = |a: [f64; 3], b: [f64; 3], colour| Part::block(q(a[0], a[1], a[2]), q(b[0], b[1], b[2]), colour);
    // The cover: a tray upside down, its top at `top`, its sides `side` deep.
    let (l, w, t, rest) = (120.0, 70.0, 2.0, 60.0);
    let (top, side, gap) = (rest + t, 26.0, 3.0);
    let mut base = vec![boxed([-220.0, -170.0, -25.0], [220.0, 170.0, 0.0], FRAME)];
    for (x, y) in [(-95.0, -48.0), (95.0, -48.0), (0.0, 48.0)] {
        base.push(Part::rod(q(x, y, 0.0), Vec3::Z, 20.0, rest, STEEL));
    }
    for x in [-1.0, 1.0] {
        // The pins the part is located by.
        base.push(Part::rod(q(x * 70.0, 0.0, 0.0), Vec3::Z, 18.0, rest, STEEL));
        base.push(Part::rod(q(x * 70.0, 0.0, 0.0), Vec3::Z, 9.95, top + 6.0, YELLOW));
        // The blocks round it, a gap off its sides and level with its top.
        base.push(boxed([(x * (l + gap)).min(x * (l + gap + 26.0)), -52.0, 0.0], [(x * (l + gap)).max(x * (l + gap + 26.0)), 52.0, top], "#d8b26a"));
        for y in [-1.0, 1.0] {
            let (a, b) = (y * (w + gap), y * (w + gap + 26.0));
            base.push(boxed([x * 62.0 - 36.0, a.min(b), 0.0], [x * 62.0 + 36.0, a.max(b), top], "#d8b26a"));
        }
        base.push(boxed([-14.0, (x * 116.0 - 10.0).min(x * 116.0 + 10.0), 0.0], [14.0, (x * 116.0 - 10.0).max(x * 116.0 + 10.0), top + 14.0], DARK));
    }
    make(s, &c("Base"), &base)?;
    // One end of one side stands 1.4 mm out: the fixture finds it.
    let wrong = 1.4;
    make(
        s,
        &c("Cover"),
        &[
            boxed([-l, -w, top - side], [l, w, top], PART),
            boxed([-l + t, -w + t, top - side - 1.0], [l - t, w - t, top - t], PART).cut(),
            Part::rod(q(-70.0, 0.0, rest - 1.0), Vec3::Z, 10.0, t + 2.0, PART).cut(),
            Part::rod(q(70.0, 0.0, rest - 1.0), Vec3::Z, 10.0, t + 2.0, PART).cut(),
            Part::rod(q(-35.0, 25.0, rest - 1.0), Vec3::Z, 16.0, t + 2.0, PART).cut(),
            Part::rod(q(40.0, -25.0, rest - 1.0), Vec3::Z, 16.0, t + 2.0, PART).cut(),
        ],
    )?;
    let body = s.model.state().bodies.last().map(|b| b.name.clone()).unwrap_or_default();
    s.execute("component.activate", &json!({"component": c("Cover")}))?;
    let k = q(45.0, w - 0.5, top - side);
    s.execute(
        "solid.box",
        &json!({"corner": pt(k), "length": 40.0, "width": wrong + 0.5, "height": side, "operation": "join", "targets": [body]}),
    )?;
    s.execute("component.activate", &json!({"component": "root"}))?;
    for (n, y) in [("Clamp 1", -1.0f64), ("Clamp 2", 1.0)] {
        let (a, b) = (y * 124.0, y * 38.0);
        make(
            s,
            &c(n),
            &[
                boxed([-7.0, a.min(b), top + 24.0], [7.0, a.max(b), top + 36.0], BLUE),
                Part::rod(q(0.0, y * 46.0, top), Vec3::Z, 12.0, 26.0, "#20242a"),
            ],
        )?;
    }
    let tip = q(-190.0, -140.0, 45.0);
    make(
        s,
        &c("Gauge"),
        &[
            Part::rod(tip, Vec3::Z, 1.6, 22.0, STEEL),
            Part::rod(tip + Vec3::Z * 20.0, Vec3::Z, 9.0, 34.0, ORANGE),
        ],
    )?;
    ground(s, &c("Base"))?;
    let joints = [c("Clamp 1 swing"), c("Clamp 2 swing")];
    hinge(s, &joints[0], &c("Base"), &c("Clamp 1"), q(0.0, -116.0, top + 30.0), Vec3::X, 100.0)?;
    hinge(s, &joints[1], &c("Base"), &c("Clamp 2"), q(0.0, 116.0, top + 30.0), -Vec3::X, 100.0)?;
    // Gaps are read half way down the sides, from the blocks; flush where top meets top.
    let mid = top - 6.0;
    let gap_at = |n: &str, x: f64, y: f64, d: [f64; 3]| json!({"name": n, "what": "gap", "at": pt(q(x, y, mid)), "toward": d, "nominal": gap, "tol": 0.5});
    let flush = |n: &str, x: f64, y: f64, d: [f64; 3]| json!({"name": n, "what": "flush", "at": pt(q(x, y, top)), "toward": d, "nominal": 0, "tol": 0.5});
    let hole = |n: &str, x: f64, y: f64| json!({"name": n, "what": "hole", "at": pt(q(x, y, top)), "toward": [0, 0, 1], "nominal": 15.8, "tol": 0.5});
    let out_x = l + gap;
    let out_y = w + gap;
    let gaps = json!([
        gap_at("Gap 1", -out_x, 0.0, [1.0, 0.0, 0.0]),
        gap_at("Gap 2", -62.0, -out_y, [0.0, 1.0, 0.0]),
        gap_at("Gap 3", 62.0, -out_y, [0.0, 1.0, 0.0]),
        gap_at("Gap 4", out_x, 0.0, [-1.0, 0.0, 0.0]),
        gap_at("Gap 5", 62.0, out_y, [0.0, -1.0, 0.0]),
        gap_at("Gap 6", -62.0, out_y, [0.0, -1.0, 0.0]),
        flush("Flush 1", -out_x - 1.0, 30.0, [8.0, 0.0, 0.0]),
        flush("Flush 2", out_x + 1.0, -30.0, [-8.0, 0.0, 0.0]),
        hole("Hole 1", -35.0, 25.0),
        hole("Hole 2", 40.0, -25.0),
    ]);
    let mut out = json!({"name": name, "part": c("Cover"), "gauge": c("Gauge"), "clamps": joints, "points": gaps});
    if !p.get("program").and_then(Value::as_bool).unwrap_or(true) {
        return Ok(out);
    }
    let (front, up) = (420.0, 190.0);
    let id = s.doc.find_component(&c("Cover")).and_then(|x| s.doc.occurrence_of(x)).map(|o| o.id);
    if let Some(x) = s.doc_mut().occurrences.iter_mut().find(|x| Some(x.id) == id) {
        x.transform[3][1] -= front;
    }
    let swing = |j: usize, to: f64| json!({"move": joints[j], "to": to, "time": 0.6});
    let steps = json!([
        {"name": "Clamps open; wipe the rests and pins", "together": [swing(0, 100.0), swing(1, 100.0), {"wait": 1.0}]},
        {"name": "Part in from the front", "sequence": [
            {"convey": c("Cover"), "along": [0, 0, 1], "distance": up, "time": 0.5},
            {"convey": c("Cover"), "along": [0, 1, 0], "distance": front, "time": 0.9}]},
        {"name": "Onto the pins, down to the rests", "convey": c("Cover"), "along": [0, 0, -1], "distance": up, "time": 0.9},
        {"name": "Clamp 1", "move": joints[0], "to": 0, "time": 0.6},
        {"name": "Clamp 2", "move": joints[1], "to": 0, "time": 0.6},
        {"name": "Check Gap, Flush, then the holes", "check": c("Cover"), "points": gaps, "gauge": c("Gauge"), "tip": pt(tip), "each": 1.1},
        {"name": "Read the result: OK or NG", "wait": 2.5},
        {"name": "Clamps open", "together": [swing(0, 100.0), swing(1, 100.0)]},
        {"name": "Part straight up off the pins", "convey": c("Cover"), "along": [0, 0, 1], "distance": up, "time": 0.8},
        {"name": "Part out", "convey": c("Cover"), "along": [0, -1, 0], "distance": front, "time": 0.9},
    ]);
    let r = s.execute("sim.program", &json!({"name": format!("{name} check"), "steps": steps}))?;
    out["study"] = r["study"].clone();
    out["seconds"] = r["seconds"].clone();
    Ok(out)
}

#[cfg(test)]
mod tests {
    use solidcraft_doc::motion::WorkKind;

    use super::*;

    fn run(s: &mut Session, id: &str, p: Value) -> Value {
        s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"))
    }

    /// The jig's whole job runs without anything hitting anything, lays both seams and brings the
    /// two parts out together.
    #[test]
    fn a_welding_jig_does_its_job_clear() {
        let mut s = Session::default();
        let r = run(&mut s, "sim.weld_jig", json!({}));
        let rep = run(&mut s, "sim.report", json!({"study": r["study"]}));
        assert_eq!(rep["clear"], true, "{}", rep["collisions"]);
        let m = s.doc.assembly.studies[0].clone();
        assert_eq!(m.works.iter().filter(|w| matches!(w.kind, WorkKind::Weld { .. })).count(), 2);
        let mut t = s.scratch();
        let w = m.works[1].clone();
        run(&mut t, "motion.play", json!({"study": m.id, "step": 0.5 * (w.from + w.to)}));
        let v = t.work_view.clone().unwrap();
        // The first seam whole, half of the second; one arc.
        let len = |i: usize| (v.parts[i].mesh.bounds().max - v.parts[i].mesh.bounds().min).x;
        assert!((len(0) - 100.0).abs() < 6.0 && (len(1) - 50.0).abs() < 6.0, "{} {}", len(0), len(1));
        assert!(v.arcs.len() == 1 && !v.sparks.is_empty() && v.arcs[0].dist(Vec3::new(0.0, 1.5, 43.0)) < 3.0, "{:?}", v.arcs);
        // The beads leave with the plate.
        run(&mut t, "motion.play", json!({"study": m.id, "step": m.steps}));
        let b = t.work_view.as_ref().unwrap().parts[0].mesh.bounds();
        assert!(b.max.y < -400.0, "{b:?}");
        run(&mut s, "edit.undo", json!({}));
        assert!(s.doc.assembly.studies.is_empty());
    }

    /// Every point is measured on the model: the side made 1.4 mm out reads 1.6 and is the one NG.
    #[test]
    fn a_checking_fixture_measures_its_part() {
        let mut s = Session::default();
        let r = run(&mut s, "sim.check_fixture", json!({}));
        let rep = run(&mut s, "sim.report", json!({"study": r["study"]}));
        assert_eq!(rep["clear"], true, "{}", rep["collisions"]);
        let m = s.doc.assembly.studies[0].clone();
        let WorkKind::Check { points } = &m.works[0].kind else { panic!() };
        for p in points {
            let want = match p.name.as_str() {
                "Gap 5" => 1.6,
                n if n.starts_with("Gap") => 3.0,
                n if n.starts_with("Flush") => 0.0,
                _ => 16.0,
            };
            assert!((p.value - want).abs() < 0.03, "{p:?}");
            assert_eq!(p.ok(), p.name != "Gap 5");
        }
        let e = s.execute("sim.program", &json!({"steps": [{"check": r["part"], "points": [{"name": "X", "at": [0, 0, 900], "toward": [0, 0, 1]}]}]}));
        assert!(e.unwrap_err().to_string().contains("point X"));
        assert!(s.execute("sim.program", &json!({"steps": [{"weld": r["part"], "along": [[0, 0, 0]]}]})).is_err());
    }
}
