//! Ready machines for simulations (owner: "conveyors of every kind, presses, moulds"): each is
//! built from ordinary components, joints and solids, so its sizes, joints and parts can be
//! changed afterwards, and returns the joint and part names a `sim.program` drives.

use std::collections::HashSet;

use serde_json::{Value, json};
use solidcraft_geom::Vec3;

use super::CommandSpec;
use crate::params::{bad, str_, vec3};
use crate::{Result, Session};

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new("sim.conveyor", "Conveyor", conveyor).at("SOLID", "SIM").icon("sim_conveyor").params(
        "kind?: belt|roller|chain|curve (default belt; curve: rollers round a quarter turn); turn?: left|right (curve, default left); radius?: mm (curve, to its middle line, default 250); at?: [x,y,z] (the start of its top face, on its middle line; default the origin); \
         direction?: X|-X|Y|-Y (default X); length?: mm (default 600); width?: mm (default 120); height?: mm (default 200: the top over the \
         floor); name?. → component, along, top; a curve: center, angle, end, out",
    ),
    CommandSpec::new("sim.gantry", "Gantry Gripper", gantry).at("SOLID", "SIM").icon("sim_gantry").params(
        "pick: [x,y,z], place: [x,y,z] (the top middle of the part where it is taken and where it is set down, at one height); part_width?: mm (between the fingers, \
         default 50); part_height?: mm (default 40); lift?: mm (default 100); floor?: mm (the floor's height, default 0); name?. Makes a \
         frame, a carriage, a ram and two fingers with their joints. → travel, lift, grip (joints), fingers_close, travel_to, down, hold \
         (the component that holds the part)",
    ),
    CommandSpec::new("sim.press", "Stamping Press", press).at("SOLID", "SIM").icon("sim_press").params(
        "at?: [x,y,z] (middle of the die's top face; default the origin); length?, width?: mm (the blank, default 120 × 90); depth?: mm (how deep the cup is \
         drawn, default 25); thickness?: mm (default 2); name?; program?: bool (default true: also its working cycle). Makes the bed, the \
         die, the ram with its punch, the ejector pad and the sheet part it draws. → ram, pad (joints), formed, study",
    ),
    CommandSpec::new("sim.mold", "Injection Mold Cycle", mold).at("SOLID", "SIM").icon("sim_mold").params(
        "at?: [x,y,z] (middle of the parting face; default the origin); diameter?: mm (the cup, default 60); depth?: mm (default 40); wall?: mm (default \
         2.5); name?; program?: bool (default true: also its working cycle). Makes both mold halves, a side slide, the ejector and the \
         molded cup. → clamp, ejector, slide (joints), part, study",
    ),
    CommandSpec::new("sim.auto", "Auto Steps", auto).at("SOLID", "SIM").icon("sim_auto").params(
        "robot?: its name (a robot instead of a gantry: it takes each part where it is stopped and sets it down at) place: [x,y,z] (the top middle of the \
         part there); step?: [x,y,z] (each next part this much further, a row on a pallet; without it the parts leave as on the conveyor); gantry?: its name (default the first); parts?: [components] (default every loose one that is not a machine, nearest the pick first); \
         sensor?: name (default the first: it stops the parts at the pick); out?: mm (how far each part is carried off after it is set \
         down, default the parts' spacing); speed?: mm/s (default 220); name?. Writes the whole pick-and-place job as a simulation: \
         bring, down, close, lift, across, set down, open, back, for every part. → study, seconds",
    ),
    CommandSpec::new("sim.example", "Simulation Example", example).at("SOLID", "SIM").icon("sim_example").params(
        "kind?: line|cell|press|mold|weld|check|bend|cut|cylinder|spring (weld: a welding jig, check: a checking fixture; bend: a bracket on a press brake; cut: a plate pierced and blanked; cylinder, spring: cut open to look inside; cell: a robot loads a machine and sends the parts out round a curved conveyor; default line: parts come on a conveyor, a sensor stops them, a gripper moves them to a second conveyor); \
         count?: 1…6 parts (line, default 3). → study",
    ),
];

/// A solid of a machine.
pub struct Part {
    shape: Shape,
    colour: &'static str,
    /// Cut out of the solid before it instead of making one.
    cut: bool,
}

enum Shape {
    Box(Vec3, Vec3),
    Rod(Vec3, Vec3, f64, f64),
}

impl Part {
    pub fn block(a: Vec3, b: Vec3, colour: &'static str) -> Part {
        Part { shape: Shape::Box(a.min(b), a.max(b)), colour, cut: false }
    }

    /// A cylinder from `base` along `axis`.
    pub fn rod(base: Vec3, axis: Vec3, diameter: f64, length: f64, colour: &'static str) -> Part {
        Part { shape: Shape::Rod(base, axis, diameter, length), colour, cut: false }
    }

    pub(super) fn cut(self) -> Part {
        Part { cut: true, ..self }
    }
}

/// Makes component `name` of `parts`, each its own coloured body.
pub fn make(s: &mut Session, name: &str, parts: &[Part]) -> Result<()> {
    s.execute("component.activate", &json!({"component": "root"}))?;
    s.execute("component.create", &json!({"name": name}))?;
    let pt = |v: Vec3| json!([v.x, v.y, v.z]);
    let mut last = String::new();
    let mut k = 0;
    for p in parts {
        let (id, mut q) = match &p.shape {
            Shape::Box(a, b) => ("solid.box", json!({"corner": pt(*a), "length": b.x - a.x, "width": b.y - a.y, "height": b.z - a.z})),
            Shape::Rod(o, axis, d, l) => ("solid.cylinder", json!({"base": pt(*o), "axis": pt(*axis), "diameter": d, "height": l})),
        };
        if p.cut {
            q["operation"] = json!("cut");
            q["targets"] = json!([last]);
            s.execute(id, &q)?;
            continue;
        }
        k += 1;
        q["operation"] = json!("new");
        q["body_name"] = json!(format!("{name} {k}"));
        let before: HashSet<String> = s.model.state().bodies.iter().map(|b| b.name.clone()).collect();
        s.execute(id, &q)?;
        last = s.model.state().bodies.iter().map(|b| b.name.clone()).find(|n| !before.contains(n)).unwrap_or_else(|| format!("{name} {k}"));
        s.execute("appearance.assign", &json!({"bodies": [last], "color": p.colour}))?;
    }
    s.execute("component.activate", &json!({"component": "root"}))?;
    Ok(())
}

/// A slider between two components.
pub(super) fn slider(s: &mut Session, name: &str, a: &str, b: &str, at: Vec3, z: Vec3, stroke: f64) -> Result<()> {
    s.execute(
        "joint.as_built",
        &json!({"type": "slider", "a": a, "b": b, "at": {"frame": {"origin": [at.x, at.y, at.z], "z": [z.x, z.y, z.z]}}, "name": name, "limits": [[0, stroke]]}),
    )
    .map(|_| ())
}

pub(super) fn ground(s: &mut Session, component: &str) -> Result<()> {
    let id = super::joints::occurrence_id(s, Some(&json!(component)), "occurrence.ground")?;
    s.execute("occurrence.ground", &json!({"occurrence": id, "grounded": true})).map(|_| ())
}

/// `run` as one undo step.
pub(super) fn whole(s: &mut Session, p: &Value, run: fn(&mut Session, &Value) -> Result<Value>) -> Result<Value> {
    let depth = s.undo.len();
    let r = run(s, p);
    s.undo.truncate(depth);
    r
}

pub(super) fn num(p: &Value, key: &str, default: f64, range: std::ops::RangeInclusive<f64>, cmd: &str) -> Result<f64> {
    match p.get(key) {
        None | Some(Value::Null) => Ok(default),
        Some(v) => v.as_f64().filter(|x| range.contains(x)).ok_or_else(|| bad(cmd, format!("`{key}` must be {} to {}", range.start(), range.end()))),
    }
}

pub(super) fn point(p: &Value, key: &str, cmd: &str) -> Result<Vec3> {
    p.get(key).and_then(vec3).filter(|v| v.len() < 1e6).ok_or_else(|| bad(cmd, format!("`{key}` must be a point [x, y, z]")))
}

pub(super) fn at(p: &Value, cmd: &str) -> Result<Vec3> {
    if p.get("at").is_none_or(Value::is_null) { Ok(Vec3::ZERO) } else { point(p, "at", cmd) }
}

/// The name given, or the first free of `base`, `base 2`, …; a name already used is refused.
pub(super) fn named(s: &Session, p: &Value, base: &str, probe: &str, cmd: &str) -> Result<String> {
    let used = |n: &str| s.doc.find_component(&format!("{n}{probe}")).is_some();
    match str_(p, "name").map(str::trim).filter(|n| !n.is_empty()) {
        Some(n) if n.len() > 60 => Err(bad(cmd, "the name is too long")),
        Some(n) if used(n) => Err(bad(cmd, format!("there is a `{n}` already"))),
        Some(n) => Ok(n.to_string()),
        None => Ok((1..1000)
            .map(|k| if k == 1 { base.to_string() } else { format!("{base} {k}") })
            .find(|n| !used(n))
            .unwrap_or_else(|| base.to_string())),
    }
}

pub(super) const FRAME: &str = "#8d99a8";
pub(super) const DARK: &str = "#2a2e35";
pub(super) const STEEL: &str = "#c3cad3";
pub(super) const BLUE: &str = "#2f6fb5";
pub(super) const ORANGE: &str = "#f08a24";

fn conveyor(s: &mut Session, p: &Value) -> Result<Value> {
    whole(s, p, conveyor_steps)
}

pub(super) fn conveyor_steps(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sim.conveyor";
    let o = at(p, cmd)?;
    let (length, width) = (num(p, "length", 600.0, 150.0..=20_000.0, cmd)?, num(p, "width", 120.0, 30.0..=3000.0, cmd)?);
    let height = num(p, "height", 200.0, 80.0..=3000.0, cmd)?;
    let a = match str_(p, "direction").unwrap_or("X") {
        "X" => Vec3::X,
        "-X" => -Vec3::X,
        "Y" => Vec3::Y,
        "-Y" => -Vec3::Y,
        _ => return Err(bad(cmd, "`direction` is X, -X, Y or -Y")),
    };
    let kind = str_(p, "kind").unwrap_or("belt");
    let (b, z) = (Vec3::Z.cross(a), Vec3::Z);
    let q = |x: f64, y: f64, h: f64| o + a * x + b * y + z * h;
    let w = width / 2.0;
    let d = 40.0;
    if kind == "curve" {
        return super::sim_cell::curve(s, p, o, a, width, height);
    }
    let mut parts = Vec::new();
    match kind {
        "belt" => {
            parts.push(Part::block(q(d / 2.0, -w, -d), q(length - d / 2.0, w, 0.0), DARK));
            for x in [d / 2.0, length - d / 2.0] {
                parts.push(Part::rod(q(x, -w, -d / 2.0), b, d, width, DARK));
                parts.push(Part::rod(q(x, -w - 12.0, -d / 2.0), b, 14.0, width + 24.0, STEEL));
            }
        }
        "roller" => {
            let n = ((length - d) / (d * 1.3)).floor().clamp(2.0, 60.0);
            for i in 0..=n as usize {
                parts.push(Part::rod(q(d / 2.0 + (length - d) * i as f64 / n, -w, -d / 2.0), b, d, width, STEEL));
            }
        }
        "chain" => {
            for y in [-w * 0.7, w * 0.7] {
                parts.push(Part::block(q(d / 2.0, y - 10.0, -8.0), q(length - d / 2.0, y + 10.0, 0.0), DARK));
                parts.push(Part::block(q(d / 2.0, y - 10.0, -d), q(length - d / 2.0, y + 10.0, -d + 8.0), DARK));
                for x in [d / 2.0, length - d / 2.0] {
                    parts.push(Part::rod(q(x, y - 7.0, -d / 2.0), b, d, 14.0, ORANGE));
                }
            }
            for x in [d / 2.0, length - d / 2.0] {
                parts.push(Part::rod(q(x, -w - 5.0, -d / 2.0), b, 16.0, width + 10.0, STEEL));
            }
        }
        _ => return Err(bad(cmd, "`kind` is belt, roller, chain or curve")),
    }
    for y in [-1.0, 1.0] {
        parts.push(Part::block(q(0.0, y * (w + 4.0), -d - 8.0), q(length, y * (w + 14.0), -4.0), BLUE));
        for x in [40.0, length - 80.0] {
            parts.push(Part::block(q(x, y * (w + 4.0), -height), q(x + 40.0, y * (w + 14.0) + y * 4.0, -d - 8.0), FRAME));
        }
    }
    for x in [40.0, length - 80.0] {
        parts.push(Part::block(q(x + 10.0, -w - 4.0, -height * 0.75), q(x + 30.0, w + 4.0, -height * 0.75 + 20.0), FRAME));
    }
    // The drive.
    parts.push(Part::block(q(length - 85.0, -w - 14.0, -d - 45.0), q(length - 15.0, -w - 74.0, -d + 15.0), FRAME));
    parts.push(Part::rod(q(length - 85.0, -w - 44.0, -d - 15.0), -a, 50.0, 80.0, BLUE));
    let name = named(s, p, "Conveyor", "", cmd)?;
    make(s, &name, &parts)?;
    ground(s, &name)?;
    keep_conveyor(s, &name, o, a, length, width, None);
    Ok(json!({"component": name, "kind": kind, "along": [a.x, a.y, a.z], "top": o.z, "name": name}))
}

/// Remembers conveyor `name` for a live simulation.
pub(super) fn keep_conveyor(s: &mut Session, name: &str, at: Vec3, along: Vec3, length: f64, width: f64, turn: Option<(Vec3, f64)>) {
    // Solids made a conveyor where they are (`sim.mover`) have no component of that name: 0.
    let occurrence = s.doc.find_component(name).and_then(|c| s.doc.occurrence_of(c)).map_or(0, |o| o.id);
    let conveyor = solidcraft_doc::motion::SimConveyor { name: name.to_string(), occurrence, at, along, length, width, turn };
    s.doc_mut().assembly.conveyors.push(conveyor);
}

fn gantry(s: &mut Session, p: &Value) -> Result<Value> {
    whole(s, p, gantry_steps)
}

fn gantry_steps(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sim.gantry";
    let (from, to) = (point(p, "pick", cmd)?, point(p, "place", cmd)?);
    let (pw, ph) = (num(p, "part_width", 50.0, 2.0..=1000.0, cmd)?, num(p, "part_height", 40.0, 2.0..=1000.0, cmd)?);
    let lift = num(p, "lift", 100.0, 10.0..=2000.0, cmd)?;
    let floor = num(p, "floor", 0.0, -1e5..=1e5, cmd)?;
    let way = to - from;
    if way.z.abs() > 1e-6 {
        return Err(bad(cmd, "`pick` and `place` must be at one height"));
    }
    let travel = way.len();
    let u = way.normalized().filter(|_| travel > 20.0).ok_or_else(|| bad(cmd, "`pick` and `place` must be more than 20 mm apart"))?;
    if u.x.abs() < 0.999 && u.y.abs() < 0.999 {
        return Err(bad(cmd, "the gantry travels along X or Y: line `pick` and `place` up"));
    }
    let (v, z) = (z_cross(u), Vec3::Z);
    // From the part's top at the pick, lifted.
    let q = |x: f64, y: f64, h: f64| from + u * x + v * y + z * (h + lift);
    let open = 12.0;
    let beam = lift + 175.0;
    let name = named(s, p, "Gantry", " Frame", cmd)?;
    let c = |x: &str| format!("{name} {x}");
    let (frame, carriage, ram, left, right) = (c("Frame"), c("Carriage"), c("Ram"), c("Finger L"), c("Finger R"));
    // The frame stands behind the parts' line, clear of what passes under it.
    let foot = floor - (from.z + lift);
    if foot > -40.0 {
        return Err(bad(cmd, "`floor` must be below the part"));
    }
    let (y0, y1) = (62.0, 122.0);
    let ends = [-215.0, travel + 175.0];
    let mut parts = vec![
        Part::block(q(-215.0, y0, beam), q(travel + 215.0, y1, beam + 60.0), FRAME),
        Part::block(q(-130.0, y0 - 8.0, beam + 8.0), q(travel + 130.0, y0, beam + 18.0), STEEL),
        Part::block(q(-130.0, y0 - 8.0, beam + 42.0), q(travel + 130.0, y0, beam + 52.0), STEEL),
    ];
    for x in ends {
        parts.push(Part::block(q(x, y0, foot), q(x + 40.0, y1, beam), FRAME));
        parts.push(Part::block(q(x - 25.0, y0 - 25.0, foot), q(x + 65.0, y1 + 25.0, foot + 10.0), DARK));
    }
    make(s, &frame, &parts)?;
    make(
        s,
        &carriage,
        &[
            Part::block(q(-45.0, y0 - 22.0, beam - 10.0), q(45.0, y0 - 8.5, beam + 70.0), BLUE),
            Part::block(q(-30.0, -28.0, beam - 5.0), q(30.0, y0 - 22.0, beam + 65.0), BLUE),
            Part::rod(q(0.0, 0.0, beam - 5.0), z, 22.0, 200.0, BLUE).cut(),
            Part::rod(q(0.0, 0.0, beam + 65.0), z, 48.0, lift + 50.0, STEEL),
            Part::rod(q(0.0, 0.0, beam + 65.0), z, 40.0, lift + 42.0, STEEL).cut(),
        ],
    )?;
    let body = 56.0;
    let w = pw / 2.0 + open + 16.0;
    make(
        s,
        &ram,
        &[
            Part::rod(q(0.0, 0.0, body), z, 20.0, beam - body + lift + 90.0, STEEL),
            Part::rod(q(0.0, 0.0, beam + lift + 90.0), z, 39.0, 10.0, DARK),
            Part::block(q(-22.0, -w, 26.0), q(22.0, w, body), DARK),
        ],
    )?;
    let grab = (ph * 0.7).min(60.0);
    for (side, finger) in [(1.0, &left), (-1.0, &right)] {
        let y = side * (pw / 2.0 + open);
        make(
            s,
            finger,
            &[
                Part::block(q(-10.0, y, -grab), q(10.0, y + side * 10.0, 25.5), ORANGE),
                Part::block(q(-12.0, y, -grab), q(12.0, y + side * 4.0, -4.0), DARK),
            ],
        )?;
    }
    ground(s, &frame)?;
    let (jt, jl, jg) = (c("Travel"), c("Lift"), c("Grip"));
    slider(s, &jt, &frame, &carriage, q(0.0, 0.0, beam), u, travel)?;
    slider(s, &jl, &carriage, &ram, q(0.0, 0.0, body), -z, lift)?;
    slider(s, &jg, &ram, &left, q(0.0, pw / 2.0 + open, 0.0), -v, open)?;
    let second = c("Grip 2");
    slider(s, &second, &ram, &right, q(0.0, -pw / 2.0 - open, 0.0), v, open)?;
    s.execute("joint.motion_link", &json!({"a": jg, "b": second, "ratio": 1}))?;
    Ok(json!({"name": name, "travel": jt, "lift": jl, "grip": jg, "fingers_close": open, "travel_to": travel, "down": lift, "hold": ram}))
}

fn z_cross(u: Vec3) -> Vec3 {
    u.cross(Vec3::Z)
}

fn press(s: &mut Session, p: &Value) -> Result<Value> {
    whole(s, p, press_steps)
}

fn press_steps(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sim.press";
    let o = at(p, cmd)?;
    let (l, w) = (num(p, "length", 120.0, 40.0..=1000.0, cmd)?, num(p, "width", 90.0, 40.0..=1000.0, cmd)?);
    let depth = num(p, "depth", 25.0, 3.0..=200.0, cmd)?;
    let t = num(p, "thickness", 2.0, 0.3..=10.0, cmd)?;
    let name = named(s, p, "Press", " Bed", cmd)?;
    let c = |x: &str| format!("{name} {x}");
    let q = |x: f64, y: f64, h: f64| o + Vec3::new(x, y, h);
    let boxed = |x: f64, y: f64, lo: f64, hi: f64, colour| Part::block(q(-x, -y, lo), q(x, y, hi), colour);
    // The cup: its outside size, a flange all round it.
    let (cx, cy) = (l / 2.0 - 15.0, w / 2.0 - 15.0);
    if t * 2.0 + 4.0 > cx.min(cy) {
        return Err(bad(cmd, "the blank is too small for that thickness"));
    }
    let (gap, die) = (0.3, depth + 35.0);
    let open = depth + 60.0;
    let (bx, by) = (l / 2.0 + 60.0, w / 2.0 + 60.0);
    let crown = open + depth + 150.0;
    let mut bed = vec![
        boxed(bx, by, -die - 60.0, -die, FRAME),
        Part::rod(q(0.0, 0.0, -die - 61.0), Vec3::Z, 21.0, 62.0, FRAME).cut(),
        boxed(l / 2.0 + 20.0, w / 2.0 + 20.0, -die, 0.0, STEEL),
        boxed(cx + gap, cy + gap, -depth - t - 14.0, 1.0, STEEL).cut(),
        Part::rod(q(0.0, 0.0, -die - 1.0), Vec3::Z, 21.0, die, STEEL).cut(),
        boxed(bx, by, crown, crown + 60.0, FRAME),
        Part::rod(q(0.0, 0.0, crown - 1.0), Vec3::Z, 44.0, 70.0, FRAME).cut(),
        Part::rod(q(0.0, 0.0, crown + 60.0), Vec3::Z, 80.0, open + 40.0, BLUE),
        Part::rod(q(0.0, 0.0, crown + 60.0), Vec3::Z, 62.0, open + 30.0, BLUE).cut(),
    ];
    for x in [-1.0, 1.0] {
        for y in [-1.0, 1.0] {
            bed.push(Part::rod(q(x * (bx - 18.0), y * (by - 18.0), -die), Vec3::Z, 22.0, crown + die, STEEL));
        }
    }
    make(s, &c("Bed"), &bed)?;
    // The ram and its punch, up: the punch's face `open` over the blank.
    let up = t + open;
    let mut ram = vec![
        Part::rod(q(0.0, 0.0, up + depth + 40.0), Vec3::Z, 43.0, crown - up - depth + 24.0, STEEL),
        boxed(bx, by, up + depth + 10.0, up + depth + 40.0, BLUE),
    ];
    for x in [-1.0, 1.0] {
        for y in [-1.0, 1.0] {
            ram.push(Part::rod(q(x * (bx - 18.0), y * (by - 18.0), up + depth), Vec3::Z, 22.5, 60.0, BLUE).cut());
        }
    }
    ram.push(boxed(cx - t - gap, cy - t - gap, up, up + depth + 10.0, ORANGE));
    make(s, &c("Ram"), &ram)?;
    make(
        s,
        &c("Pad"),
        &[
            boxed(cx - 1.0, cy - 1.0, -depth - t - 12.0, -depth, "#e0b13a"),
            Part::rod(q(0.0, 0.0, -die - 55.0), Vec3::Z, 20.0, 55.0 + die - depth - t - 12.0, STEEL),
        ],
    )?;
    make(s, &c("Formed"), &[boxed(l / 2.0, w / 2.0, 0.0, t, "#8fd0ff"), boxed(cx, cy, -depth, 0.0, "#8fd0ff")])?;
    // The cup is one hollow piece.
    s.execute("component.activate", &json!({"component": c("Formed")}))?;
    s.execute("solid.combine", &json!({"target": format!("{} 1", c("Formed")), "tools": [format!("{} 2", c("Formed"))], "operation": "join"}))?;
    let (ix, iy) = (cx - t, cy - t);
    let k = q(-ix, -iy, -depth + t);
    s.execute(
        "solid.box",
        &json!({"corner": [k.x, k.y, k.z], "length": 2.0 * ix, "width": 2.0 * iy, "height": depth + 1.0, "operation": "cut", "targets": [format!("{} 1", c("Formed"))]}),
    )?;
    s.execute("component.activate", &json!({"component": "root"}))?;
    ground(s, &c("Bed"))?;
    // Down to the cup's floor; the pad up until the cup is clear of the die.
    let stroke = open + depth;
    let (jr, jp) = (c("Ram stroke"), c("Ejector"));
    slider(s, &jr, &c("Bed"), &c("Ram"), q(0.0, 0.0, up), -Vec3::Z, stroke)?;
    slider(s, &jp, &c("Bed"), &c("Pad"), q(0.0, 0.0, -depth), Vec3::Z, depth + 3.0)?;
    let mut out = json!({"name": name, "ram": jr, "pad": jp, "formed": c("Formed"), "stroke": stroke});
    if p.get("program").and_then(Value::as_bool).unwrap_or(true) {
        // The blank waits beside the die: it is brought in from there.
        let away = bx + l / 2.0 + 60.0;
        let id = s.doc.find_component(&c("Formed")).and_then(|x| s.doc.occurrence_of(x)).map(|o| o.id);
        if let Some(o) = s.doc_mut().occurrences.iter_mut().find(|o| Some(o.id) == id) {
            o.transform[3][0] -= away;
        }
        let steps = json!([
            {"name": "Feed the blank", "convey": c("Formed"), "along": [1, 0, 0], "distance": away, "time": 1.2},
            {"name": "Ram down to the sheet", "move": jr, "to": open, "time": 0.7},
            {"name": "Draw the cup", "together": [
                {"move": jr, "to": stroke, "time": 1.8},
                {"form": c("Formed"), "punch": [0, 0, -1], "time": 1.8},
            ]},
            {"name": "Hold the pressure", "wait": 0.4},
            {"name": "Ram up", "move": jr, "to": 0, "time": 0.9},
            {"name": "Ejector takes the part", "pick": c("Formed"), "by": c("Pad")},
            {"name": "Eject the part", "move": jp, "to": depth + 3.0, "time": 0.5},
            {"name": "Ejector lets go", "release": c("Formed")},
            {"name": "Part out", "convey": c("Formed"), "along": [1, 0, 0], "distance": away, "time": 1.2},
            {"name": "Ejector back", "move": jp, "to": 0, "time": 0.4},
        ]);
        let r = s.execute("sim.program", &json!({"name": format!("{name} cycle"), "steps": steps}))?;
        out["study"] = r["study"].clone();
        out["seconds"] = r["seconds"].clone();
    }
    Ok(out)
}

fn mold(s: &mut Session, p: &Value) -> Result<Value> {
    whole(s, p, mold_steps)
}

fn mold_steps(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sim.mold";
    let o = at(p, cmd)?;
    let d = num(p, "diameter", 60.0, 30.0..=500.0, cmd)?;
    let depth = num(p, "depth", 40.0, 10.0..=300.0, cmd)?;
    let wall = num(p, "wall", 2.5, 0.8..=8.0, cmd)?;
    let name = named(s, p, "Mold", " Cavity", cmd)?;
    let c = |x: &str| format!("{name} {x}");
    let q = |x: f64, y: f64, h: f64| o + Vec3::new(x, y, h);
    let half = d / 2.0 + 45.0;
    let bar = half + 35.0;
    let plate = |x0: f64, x1: f64, r: f64, colour| Part::block(q(x0, -r, -r), q(x1, r, r), colour);
    let open = depth * 2.0 + 60.0;
    let (cav, core) = (depth + 25.0, 40.0);
    let back = -core - depth - 45.0;
    let reach = back - open - 70.0;
    let mid = depth * 0.5;
    let corners = [(-1.0, -1.0), (-1.0, 1.0), (1.0, -1.0), (1.0, 1.0)];
    // The fixed side: the cavity, its platen, the nozzle and the tie bars.
    let mut fixed = vec![
        plate(0.0, cav, half, STEEL),
        Part::rod(q(-1.0, 0.0, 0.0), Vec3::X, d, depth + 1.0, STEEL).cut(),
        Part::rod(q(depth - 1.0, 0.0, 0.0), Vec3::X, 5.0, 60.0, STEEL).cut(),
        Part::rod(q(mid, 0.0, d * 0.3), Vec3::Z, 10.4, half, STEEL).cut(),
        plate(cav, cav + 40.0, bar + 20.0, FRAME),
        Part::rod(q(cav + 40.0, 0.0, 0.0), Vec3::X, 50.0, 90.0, ORANGE),
        plate(reach - 30.0, reach, bar + 20.0, FRAME),
        Part::rod(q(reach - 31.0, 0.0, 0.0), Vec3::X, 62.0, 40.0, FRAME).cut(),
    ];
    for (y, z) in corners {
        fixed.push(Part::rod(q(reach, y * bar, z * bar), Vec3::X, 20.0, cav - reach, STEEL));
    }
    make(s, &c("Cavity"), &fixed)?;
    // The moving side: the core on its plate, spacers, the back platen, the clamp's rod.
    let pins: Vec<(f64, f64)> =
        (0..3).map(|k| (k as f64 * std::f64::consts::TAU / 3.0).sin_cos()).map(|(a, b)| (a * d * 0.28, b * d * 0.28)).collect();
    let tip = depth - wall;
    let mut moving = vec![plate(-core, 0.0, half, BLUE)];
    let holes = |v: &mut Vec<Part>, x0: f64, len: f64| {
        for (y, z) in &pins {
            v.push(Part::rod(q(x0, *y, *z), Vec3::X, 6.4, len, BLUE).cut());
        }
    };
    holes(&mut moving, -core - 1.0, core + 2.0);
    moving.push(Part::rod(q(0.0, 0.0, 0.0), Vec3::X, d - 2.0 * wall, tip, "#e0b13a"));
    holes(&mut moving, -1.0, tip + 2.0);
    for y in [-1.0, 1.0] {
        moving.push(Part::block(q(back, y * half, -half), q(-core, y * (half - 18.0), half), FRAME));
    }
    moving.push(plate(back - 30.0, back, bar + 20.0, FRAME));
    for (y, z) in corners {
        moving.push(Part::rod(q(back - 31.0, y * bar, z * bar), Vec3::X, 20.6, 32.0, FRAME).cut());
    }
    moving.push(Part::rod(q(back - 30.0, 0.0, 0.0), -Vec3::X, 60.0, open + 60.0, STEEL));
    make(s, &c("Core"), &moving)?;
    let mut ejector = vec![Part::block(q(back + 8.0, -half + 22.0, -half + 6.0), q(back + 24.0, half - 22.0, half - 6.0), ORANGE)];
    for (y, z) in &pins {
        ejector.push(Part::rod(q(back + 24.0, *y, *z), Vec3::X, 6.0, tip - back - 24.0, STEEL));
    }
    make(s, &c("Ejector plate"), &ejector)?;
    // The side slide: a pin from above makes the hole in the cup's side.
    let r_in = d / 2.0 - wall;
    let lift = 30.0 + wall;
    make(
        s,
        &c("Slide"),
        &[
            Part::rod(q(mid, 0.0, r_in + 0.1), Vec3::Z, 10.0, half - r_in + 4.0, STEEL),
            Part::block(q(mid - 18.0, -22.0, half + 1.0), q(mid + 18.0, 22.0, half + 28.0), "#e0b13a"),
        ],
    )?;
    make(
        s,
        &c("Part"),
        &[
            // A hair smaller than its cavity, as plastic is once it has cooled.
            Part::rod(q(0.0, 0.0, 0.0), Vec3::X, d - 0.3, depth - 0.1, "#ff6a5a"),
            Part::rod(q(-1.0, 0.0, 0.0), Vec3::X, d - 2.0 * wall + 0.3, depth - wall + 1.1, "#ff6a5a").cut(),
            Part::rod(q(mid, 0.0, d * 0.3), Vec3::Z, 10.4, d, "#ff6a5a").cut(),
        ],
    )?;
    ground(s, &c("Cavity"))?;
    let (jc, je, js) = (c("Clamp"), c("Ejector"), c("Slide out"));
    let push = depth + 6.0;
    let room = -core - back - 24.0 - 1.0;
    let push = push.min(room);
    slider(s, &jc, &c("Cavity"), &c("Core"), q(0.0, 0.0, 0.0), -Vec3::X, open)?;
    slider(s, &je, &c("Core"), &c("Ejector plate"), q(back + 24.0, 0.0, 0.0), Vec3::X, push)?;
    slider(s, &js, &c("Cavity"), &c("Slide"), q(mid, 0.0, half), Vec3::Z, lift)?;
    let mut out = json!({"name": name, "clamp": jc, "ejector": je, "slide": js, "part": c("Part"), "open": open});
    if p.get("program").and_then(Value::as_bool).unwrap_or(true) {
        let gate = q(depth, 0.0, 0.0);
        let steps = json!([
            {"name": "Open, ready", "together": [{"move": jc, "to": open, "time": 0.1}, {"move": js, "to": lift, "time": 0.1}]},
            {"name": "Close the mold", "move": jc, "to": 0, "time": 1.4},
            {"name": "Slide in", "move": js, "to": 0, "time": 0.5},
            {"name": "Inject the plastic", "fill": c("Part"), "gate": [gate.x, gate.y, gate.z], "time": 2.5},
            {"name": "Cool down", "wait": 1.6},
            {"name": "Slide out", "move": js, "to": lift, "time": 0.5},
            {"name": "The part stays on the core", "pick": c("Part"), "by": c("Core")},
            {"name": "Open the mold", "move": jc, "to": open, "time": 1.4},
            {"name": "Ejector takes over", "pick": c("Part"), "by": c("Ejector plate")},
            {"name": "Eject the part", "move": je, "to": push, "time": 0.7},
            {"name": "Let go", "release": c("Part")},
            {"name": "The part drops", "convey": c("Part"), "along": [0, 0, -1], "distance": bar + half + 40.0, "time": 0.6},
            {"name": "Ejector back", "move": je, "to": 0, "time": 0.4},
        ]);
        let r = s.execute("sim.program", &json!({"name": format!("{name} cycle"), "steps": steps}))?;
        out["study"] = r["study"].clone();
        out["seconds"] = r["seconds"].clone();
    }
    Ok(out)
}

fn example(s: &mut Session, p: &Value) -> Result<Value> {
    whole(s, p, example_steps)
}

fn example_steps(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sim.example";
    match str_(p, "kind").unwrap_or("line") {
        "line" => {}
        "press" => return press_steps(s, &json!({"at": [0, 0, 120]})),
        "mold" => return mold_steps(s, &json!({"at": [0, 0, 150]})),
        "cell" => return super::sim_cell::example(s, p),
        "weld" => return super::sim_jigs::weld_steps(s, &json!({})),
        "check" => return super::sim_jigs::check_steps(s, &json!({})),
        k @ ("bend" | "cut" | "cylinder" | "spring") => return super::sim_shop::example(s, k),
        _ => return Err(bad(cmd, "`kind` is line, cell, press, mold, weld, check, bend, cut, cylinder or spring")),
    }
    let n = num(p, "count", 3.0, 1.0..=6.0, cmd)? as usize;
    // Two conveyors side by side, 200 over the floor; the pick is over the middle of the first.
    let (top, side) = (200.0, 330.0);
    let (d, h, pitch) = (50.0, 40.0, 140.0);
    let run = pitch * n as f64 + 120.0;
    let a = conveyor_steps(s, &json!({"name": "Infeed", "at": [-run, 0, top], "length": run + 150.0}))?["component"].clone();
    let b =
        conveyor_steps(s, &json!({"name": "Outfeed", "kind": "roller", "at": [-150, side, top], "length": 420.0 + pitch * n as f64}))?["component"]
            .clone();
    let parts: Vec<String> = (1..=n).map(|k| format!("Part {k}")).collect();
    for (k, name) in parts.iter().enumerate() {
        let x = -run + 60.0 + pitch * (n - 1 - k) as f64;
        make(
            s,
            name,
            &[
                Part::rod(Vec3::new(x, 0.0, top), Vec3::Z, d, h, ORANGE),
                Part::rod(Vec3::new(x, 0.0, top - 1.0), Vec3::Z, d * 0.5, h + 2.0, ORANGE).cut(),
            ],
        )?;
    }
    s.execute("sim.sensor", &json!({"name": "S1", "at": [d / 2.0 - 0.5, -95, top + h / 2.0], "direction": [0, 1, 0], "range": 190}))?;
    let g = gantry_steps(s, &json!({"name": "Gantry", "pick": [0, 0, top + h], "place": [0, side, top + h], "part_width": d, "part_height": h}))?;
    let r = auto_steps(s, &json!({"gantry": "Gantry", "parts": parts, "sensor": "S1", "name": "Conveyor line"}))?;
    Ok(json!({"study": r["study"], "name": "Conveyor line", "seconds": r["seconds"], "conveyors": [a, b], "gantry": g}))
}

/// The parts a job moves, with their middles: those named, or every loose component.
pub(super) fn loose_parts(s: &Session, p: &Value, cmd: &str) -> Result<Vec<(String, Vec3)>> {
    let doc = s.doc.clone();
    let state = s.world_state();
    let bare = |n: &str| n.strip_suffix(":1").unwrap_or(n).to_string();
    let middle = |component: u64| middle_of(&doc, &state, component);
    // Loose components: no joint, not standing on the floor for good, not a sensor's.
    let loose = |o: &&solidcraft_doc::Occurrence| {
        o.parent == 0
            && !o.grounded
            && !doc.assembly.joints.iter().any(|j| j.a.occurrence == o.id || j.b.occurrence == o.id)
            && !doc.assembly.sensors.iter().any(|x| [" Sensor", " Lamp"].iter().any(|k| bare(&o.name) == format!("{}{k}", x.name)))
    };
    let parts: Vec<(String, Vec3)> = match p.get("parts").and_then(Value::as_array).filter(|l| !l.is_empty()) {
        Some(list) => {
            let mut out = Vec::new();
            for x in list {
                let id = super::joints::occurrence_id(s, Some(x), cmd)?;
                let o = doc.occurrences.iter().find(|o| o.id == id).ok_or_else(|| bad(cmd, "`parts` must name components"))?;
                out.push((bare(&o.name), middle(o.component).unwrap_or_default()));
            }
            out
        }
        None => doc.occurrences.iter().filter(loose).filter_map(|o| Some((bare(&o.name), middle(o.component)?))).collect(),
    };
    if parts.is_empty() || parts.len() > 20 {
        return Err(bad(cmd, "there must be 1 to 20 parts standing loose: make each a component on the conveyor"));
    }
    Ok(parts)
}

fn middle_of(doc: &solidcraft_doc::Document, state: &solidcraft_doc::ModelState, component: u64) -> Option<Vec3> {
    let mut b: Option<solidcraft_geom::Aabb3> = None;
    for x in state.bodies.iter().filter(|x| doc.model_body_component(x) == component) {
        let m = x.mesh().bounds();
        b = Some(b.map_or(m, |b| solidcraft_geom::Aabb3 { min: b.min.min(m.min), max: b.max.max(m.max) }));
    }
    b.map(|b| b.center())
}

fn auto(s: &mut Session, p: &Value) -> Result<Value> {
    whole(s, p, auto_steps)
}

fn auto_steps(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sim.auto";
    let doc = s.doc.clone();
    let ends = |k: &str| doc.assembly.joints.iter().filter_map(|j| j.name.strip_suffix(k).map(str::to_string)).next();
    if str_(p, "robot").is_some_and(|r| !r.is_empty()) || ends(" Travel").is_none() && ends(" J6").is_some() {
        return super::sim_cell::robot_steps(s, p);
    }
    let gantry = match str_(p, "gantry").filter(|g| !g.is_empty()) {
        Some(g) => g.to_string(),
        None => ends(" Travel").ok_or_else(|| bad(cmd, "make a gantry gripper or a robot first"))?,
    };
    let joint = |k: &str| {
        let name = format!("{gantry} {k}");
        doc.assembly.joints.iter().find(|j| j.name == name).ok_or_else(|| bad(cmd, format!("no gantry gripper `{gantry}`")))
    };
    let stroke = |j: &solidcraft_doc::joints::Joint| j.limits.first().copied().flatten().map_or(0.0, |l| l.1);
    let (travel, lift, grip) = (joint("Travel")?, joint("Lift")?, joint("Grip")?);
    let hold = format!("{gantry} Ram");
    let state = s.world_state();
    let middle = |component: u64| middle_of(&doc, &state, component);
    let pick = [" Finger L", " Finger R"]
        .iter()
        .filter_map(|k| doc.find_component(&format!("{gantry}{k}")).and_then(&middle))
        .fold(Vec3::ZERO, |a, b| a + b * 0.5);
    let mut parts = loose_parts(s, p, cmd)?;
    let flat = |v: Vec3| Vec3::new(v.x, v.y, 0.0);
    parts.sort_by(|a, b| flat(a.1 - pick).len().total_cmp(&flat(b.1 - pick).len()));
    // They come straight along X or Y, toward the pick.
    let far = parts.last().map_or(Vec3::X, |x| flat(pick - x.1));
    let along = if far.x.abs() >= far.y.abs() { Vec3::X * far.x.signum() } else { Vec3::Y * far.y.signum() };
    let spacing = parts.windows(2).map(|w| flat(w[0].1 - w[1].1).len()).fold(0.0, f64::max);
    let out = num(p, "out", if spacing > 1.0 { spacing } else { 140.0 }, 1.0..=5000.0, cmd)?;
    let speed = num(p, "speed", 220.0, 1.0..=5000.0, cmd)?;
    let sensor = str_(p, "sensor").filter(|x| !x.is_empty()).map(str::to_string).or_else(|| doc.assembly.sensors.first().map(|x| x.name.clone()));
    let way = [along.x, along.y, along.z];
    let (down, across, close) = (stroke(lift), stroke(travel), stroke(grip));
    let names: Vec<&str> = parts.iter().map(|x| x.0.as_str()).collect();
    let (travel, lift, grip) = (&travel.name, &lift.name, &grip.name);
    let mut steps = Vec::new();
    let mut gone_so_far = 0.0;
    for (k, part) in names.iter().enumerate() {
        let mut bring = json!({"convey": &names[k..], "along": way, "speed": speed});
        match &sensor {
            Some(x) => {
                bring["name"] = json!(format!("Conveyor brings {part}; sensor {x} stops it"));
                bring["until"] = json!(x);
            }
            None => {
                let d = flat(pick - parts[k].1).dot(along) - gone_so_far;
                gone_so_far += d;
                if d < 0.01 {
                    bring = json!({"wait": 0.2});
                } else {
                    bring["distance"] = json!(d);
                }
            }
        }
        steps.push(bring);
        steps.push(json!({"name": "Gripper down", "move": lift, "to": down, "time": 0.6}));
        steps.push(json!({"name": "Close on the part", "move": grip, "to": close, "time": 0.3}));
        steps.push(json!({"name": format!("Hold {part}"), "pick": part, "by": hold}));
        steps.push(json!({"name": "Lift the part", "move": lift, "to": 0, "time": 0.6}));
        steps.push(json!({"name": "Across to the second conveyor", "move": travel, "to": across, "time": 0.9}));
        steps.push(json!({"name": "Set the part down", "move": lift, "to": down, "time": 0.6}));
        steps.push(json!({"name": "Open the gripper", "move": grip, "to": 0, "time": 0.3}));
        steps.push(json!({"name": format!("Let go of {part}"), "release": part}));
        steps.push(json!({"name": "Lift clear", "move": lift, "to": 0, "time": 0.6}));
        steps.push(json!({"name": "Back for the next; the part leaves", "together": [
            {"move": travel, "to": 0, "time": 0.9},
            {"convey": &names[..=k], "along": way, "distance": out, "time": 0.9}]}));
    }
    let name = str_(p, "name").filter(|n| !n.is_empty()).unwrap_or("Pick and place line");
    s.execute("sim.program", &json!({"name": name, "steps": steps}))
}

#[cfg(test)]
mod tests {
    /// Machines made one by one, then Auto Steps: the job is written without typing a step, with
    /// a sensor or without one.
    #[test]
    fn auto_steps_write_the_job_for_what_stands_there() {
        for with_sensor in [true, false] {
            let mut s = Session::default();
            run(&mut s, "sim.conveyor", json!({"name": "A", "at": [-400, 0, 200]}));
            run(&mut s, "sim.conveyor", json!({"name": "B", "at": [-150, 330, 200], "kind": "chain"}));
            run(&mut s, "sim.gantry", json!({"pick": [0, 0, 240], "place": [0, 330, 240]}));
            for (n, x) in [("Cup 1", -300.0), ("Cup 2", -180.0)] {
                make(&mut s, n, &[Part::rod(Vec3::new(x, 0.0, 200.0), Vec3::Z, 50.0, 40.0, ORANGE)]).unwrap();
            }
            if with_sensor {
                run(&mut s, "sim.sensor", json!({"at": [24.5, -95, 220], "direction": [0, 1, 0], "range": 190}));
            }
            let r = run(&mut s, "sim.auto", json!({}));
            let id = r["study"].as_u64().unwrap();
            let end = f64::from(s.doc.assembly.studies[0].steps);
            // The nearest goes first; both end on the second conveyor.
            assert!(r["marks"][3]["name"].as_str().unwrap().contains("Cup 2"), "{r}");
            for (n, x) in [("Cup 1", 300.0 + 120.0), ("Cup 2", 180.0 + 240.0)] {
                let p = place(&s, n, id, end);
                assert!((p.y - 330.0).abs() < 0.01 && (p.x - x).abs() < 1.5 && p.z.abs() < 0.01, "{with_sensor} {n} {p:?}");
            }
        }
        let e = Session::default().execute("sim.auto", &json!({})).unwrap_err().to_string();
        assert!(e.contains("a gantry gripper or a robot first"), "{e}");
    }

    use super::*;

    fn run(s: &mut Session, id: &str, p: Value) -> Value {
        s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"))
    }

    fn place(s: &Session, part: &str, study: u64, step: f64) -> Vec3 {
        let mut t = s.scratch();
        t.execute("motion.play", &json!({"study": study, "step": step})).unwrap();
        let c = t.doc.find_component(part).unwrap();
        let m = t.doc.occurrence_of(c).unwrap().transform;
        Vec3::new(m[3][0], m[3][1], m[3][2])
    }

    /// Owner: parts come on a conveyor, a sensor stops them, a gripper takes each across.
    #[test]
    fn a_line_brings_parts_to_a_sensor_and_a_gripper_moves_them() {
        let mut s = Session::default();
        let r = run(&mut s, "sim.example", json!({"count": 2}));
        let id = r["study"].as_u64().unwrap();
        assert_eq!(s.undo.len(), 1, "one undo step");
        let m = s.doc.assembly.studies[0].clone();
        assert_eq!(m.marks.len(), 22);
        // Stopped by the beam with the part's middle under the gripper (part 1 starts at -200).
        let at = |k: usize| m.marks[k].to;
        let p = place(&s, "Part 1", id, at(0));
        assert!((p.x - 200.0).abs() < 1.5 && p.y == 0.0 && p.z == 0.0, "{p:?}");
        // Lifted, carried across, set down on the second conveyor, taken away.
        let p = place(&s, "Part 1", id, at(4));
        assert!((p.z - 100.0).abs() < 0.01, "{p:?}");
        let p = place(&s, "Part 1", id, at(6));
        assert!((p.y - 330.0).abs() < 0.01 && p.z.abs() < 0.01, "{p:?}");
        let last = place(&s, "Part 1", id, f64::from(m.steps));
        assert!((last.x - p.x - 280.0).abs() < 0.01 && (last.y - 330.0).abs() < 0.01, "{last:?}");
        let rep = run(&mut s, "sim.report", json!({"study": id}));
        assert_eq!(rep["clear"], true, "{rep}");
        assert_eq!(rep["steps"].as_array().unwrap().len(), 22);
        assert_eq!(rep["sensors"][0]["on"].as_array().unwrap().len(), 2, "each part breaks the beam once: {}", rep["sensors"]);
        // Playing on a copy leaves the design where it is; saved and read back the same.
        let back = solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap();
        assert_eq!(back.assembly, s.doc.assembly);
    }

    /// A press draws a blank into a cup and a mold makes one: nothing runs into anything.
    #[test]
    fn a_press_and_a_mold_run_their_cycles_clear() {
        for kind in ["press", "mold"] {
            let mut s = Session::default();
            let r = run(&mut s, "sim.example", json!({"kind": kind}));
            let rep = run(&mut s, "sim.report", json!({"study": r["study"]}));
            assert_eq!(rep["clear"], true, "{kind}: {rep}");
            assert!(rep["seconds"].as_f64().unwrap() > 4.0);
        }
        // One sheet, drawn while the ram goes down.
        let mut s = Session::default();
        let r = run(&mut s, "sim.press", json!({}));
        let m = s.doc.assembly.studies[0].clone();
        let part = s.doc.occurrence_of(s.doc.find_component(r["formed"].as_str().unwrap()).unwrap()).unwrap().id;
        assert_eq!(m.works.len(), 1);
        assert_eq!(m.works[0].part, part);
    }

    #[test]
    fn a_program_says_which_step_is_wrong() {
        let mut s = Session::default();
        run(&mut s, "sim.conveyor", json!({"kind": "chain"}));
        make(&mut s, "Box", &[Part::block(Vec3::new(0.0, -10.0, 0.0), Vec3::new(20.0, 10.0, 20.0), ORANGE)]).unwrap();
        for (steps, want) in [
            (json!([{"wait": 1}, {"release": "Box"}]), "step 2"),
            (json!([{"convey": "Box", "along": [1, 0, 0]}]), "distance"),
            (json!([{"convey": "Box", "along": [1, 0, 0], "until": "S9"}]), "no sensor"),
            (json!([{"jump": 1}]), "a step is one of"),
        ] {
            let e = s.execute("sim.program", &json!({"steps": steps})).unwrap_err().to_string();
            assert!(e.contains(want), "{e}");
            assert!(s.doc.assembly.studies.is_empty());
        }
    }
}
