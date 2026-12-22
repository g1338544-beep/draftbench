//! A whole robot cell for simulations: a six-axis robot with its gripper, a machine tool with a
//! door, safety fence, storage rack and the curved conveyor. As in `sim_kit`, all of it is
//! ordinary components, joints and solids; the shapes are our own, plain and generic.

use std::f64::consts::FRAC_PI_2;

use serde_json::{Value, json};
use solidcraft_geom::Vec3;

use super::CommandSpec;
use super::sim_kit::{BLUE, DARK, FRAME, ORANGE, Part, STEEL, at, conveyor_steps, ground, loose_parts, make, named, num, point, slider, whole};
use crate::params::{bad, str_, vec3};
use crate::{Result, Session};

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new("sim.robot", "Robot Arm", robot).at("SOLID", "SIM").icon("reach").params(
        "at?: [x,y,z] (the middle of its foot; default the origin); facing?: X|-X|Y|-Y (default X); reach?: mm (shoulder to wrist, default 900); \
         part_width?: mm (between the fingers, default 50); part_height?: mm (default 40); name?. A six-axis arm with a gripper, its joints \
         J1…J6 with their limits: drag its hand and the arm follows, or take it to points with sim.program's reach. → joints, grip, \
         fingers_close, hand, tip",
    ),
    CommandSpec::new("sim.machine", "Machine Tool", machine).at("SOLID", "SIM").icon("mold_core_cavity").params(
        "at?: [x,y,z] (the floor in the middle of its front; default the origin); facing?: X|-X|Y|-Y (the way its door looks, default -X); width?, depth?, \
         height?: mm (default 640 × 520 × 900); table?: mm (the table's height, default 0.45 of the height); name?. An enclosed machine \
         with a sliding door, a table that goes under the spindle, and the spindle. → door, table, spindle (joints), their strokes, table_at \
         (the middle of its table), holds (the component that takes a part)",
    ),
    CommandSpec::new("sim.fence", "Safety Fence", fence).at("SOLID", "SIM").icon("frame").params(
        "points: [[x,y], …] (along the floor, each stretch along X or Y); height?: mm (default 1000); floor?: mm (default 0); name?. → component",
    ),
    CommandSpec::new("sim.rack", "Storage Rack", rack).at("SOLID", "SIM").icon("rectangular_pattern").params(
        "at?: [x,y,z] (the floor at its first corner; default the origin); along?: X|Y (default X); columns?: 1…12 (default 4); levels?: 1…10 (default 4); \
         cell_width?, cell_height?, depth?: mm (default 200, 180, 200); name?. → component, cells: [[x,y,z], …] (the middle of each shelf, the \
         lowest level first)",
    ),
];

const PAINT: &str = "#e8ebef";
const YELLOW: &str = "#f2c21d";

/// A machine's own directions: forward, left and up from `o`.
#[derive(Clone, Copy)]
struct Place {
    o: Vec3,
    u: Vec3,
    v: Vec3,
}

impl Place {
    fn new(o: Vec3, u: Vec3) -> Place {
        Place { o, u, v: Vec3::Z.cross(u) }
    }

    fn at(&self, x: f64, y: f64, z: f64) -> Vec3 {
        self.o + self.u * x + self.v * y + Vec3::Z * z
    }

    fn block(&self, x: [f64; 2], y: [f64; 2], z: [f64; 2], colour: &'static str) -> Part {
        Part::block(self.at(x[0], y[0], z[0]), self.at(x[1], y[1], z[1]), colour)
    }
}

fn way(p: &Value, key: &str, default: Vec3, cmd: &str) -> Result<Vec3> {
    match str_(p, key) {
        None => Ok(default),
        Some("X") => Ok(Vec3::X),
        Some("-X") => Ok(-Vec3::X),
        Some("Y") => Ok(Vec3::Y),
        Some("-Y") => Ok(-Vec3::Y),
        Some(_) => Err(bad(cmd, format!("`{key}` is X, -X, Y or -Y"))),
    }
}

fn robot(s: &mut Session, p: &Value) -> Result<Value> {
    whole(s, p, robot_parts)
}

fn robot_parts(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sim.robot";
    let g = Place::new(at(p, cmd)?, way(p, "facing", Vec3::X, cmd)?);
    let r = num(p, "reach", 900.0, 300.0..=4000.0, cmd)?;
    let (pw, ph) = (num(p, "part_width", 50.0, 2.0..=600.0, cmd)?, num(p, "part_height", 40.0, 2.0..=600.0, cmd)?);
    let name = named(s, p, "Robot", " Base", cmd)?;
    let c = |x: &str| format!("{name} {x}");
    let (u, v, z) = (g.u, g.v, Vec3::Z);
    // Where the axes cross: the shoulder, the elbow, the wrist (upper arm up, forearm level, the
    // tool down).
    let (a1, h1) = (0.1 * r, 0.42 * r);
    let (l2, l3) = (0.5 * r, 0.5 * r);
    let (elbow, wrist) = (h1 + l2, a1 + l3);
    let gap = 0.004 * r;
    let across = |x: f64, y: f64, h: f64, d: f64, len: f64, colour| Part::rod(g.at(x, y, h), v, d, len, colour);
    make(
        s,
        &c("Base"),
        &[
            g.block([-0.17 * r, 0.17 * r], [-0.17 * r, 0.17 * r], [0.0, 0.03 * r], DARK),
            Part::rod(g.at(0.0, 0.0, 0.03 * r), z, 0.27 * r, 0.05 * r, ORANGE),
            Part::rod(g.at(0.0, 0.0, 0.08 * r), z, 0.22 * r, 0.08 * r, ORANGE),
        ],
    )?;
    let mut turret = vec![
        Part::rod(g.at(0.0, 0.0, 0.16 * r + gap), z, 0.24 * r, 0.06 * r, ORANGE),
        g.block([-0.12 * r, a1 + 0.08 * r], [-0.1 * r, 0.1 * r], [0.21 * r, 0.31 * r], ORANGE),
        Part::rod(g.at(-0.06 * r, 0.0, 0.31 * r), z, 0.09 * r, 0.12 * r, DARK),
    ];
    for y in [-1.0, 1.0] {
        let (near, far) = (y * (0.055 * r + gap), y * 0.1 * r);
        turret.push(g.block([a1 - 0.075 * r, a1 + 0.075 * r], [near, far], [0.31 * r, h1], ORANGE));
        turret.push(across(a1, near.min(far), h1, 0.15 * r, (far - near).abs(), ORANGE));
    }
    turret.push(across(a1, -0.17 * r, h1, 0.1 * r, 0.07 * r, DARK));
    make(s, &c("Turret"), &turret)?;
    make(
        s,
        &c("Upper Arm"),
        &[
            across(a1, -0.055 * r, h1, 0.14 * r, 0.11 * r, ORANGE),
            g.block([a1 - 0.05 * r, a1 + 0.05 * r], [-0.05 * r, 0.05 * r], [h1, elbow], ORANGE),
            across(a1, -0.055 * r, elbow, 0.12 * r, 0.11 * r, ORANGE),
        ],
    )?;
    let mut fore = Vec::new();
    for y in [-1.0, 1.0] {
        let (near, far) = (y * (0.055 * r + gap), y * 0.088 * r);
        fore.push(across(a1, near.min(far), elbow, 0.13 * r, (far - near).abs(), ORANGE));
        fore.push(g.block([a1, a1 + 0.1 * r], [near, far], [elbow - 0.05 * r, elbow + 0.05 * r], ORANGE));
    }
    fore.push(g.block([a1 + 0.075 * r, a1 + 0.16 * r], [-0.088 * r, 0.088 * r], [elbow - 0.055 * r, elbow + 0.055 * r], ORANGE));
    fore.push(across(a1, 0.088 * r, elbow, 0.08 * r, 0.06 * r, DARK));
    make(s, &c("Forearm"), &fore)?;
    let mut tube = vec![
        Part::rod(g.at(a1 + 0.16 * r + gap, 0.0, elbow), u, 0.1 * r, l3 - 0.16 * r - gap - 0.06 * r, ORANGE),
        g.block([wrist - 0.075 * r, wrist - 0.045 * r], [-0.056 * r, 0.056 * r], [elbow - 0.04 * r, elbow + 0.04 * r], ORANGE),
    ];
    for y in [-1.0, 1.0] {
        let (near, far) = (y * (0.034 * r + gap), y * 0.056 * r);
        tube.push(g.block([wrist - 0.05 * r, wrist], [near, far], [elbow - 0.035 * r, elbow + 0.035 * r], ORANGE));
        tube.push(across(wrist, near.min(far), elbow, 0.07 * r, (far - near).abs(), DARK));
    }
    make(s, &c("Wrist"), &tube)?;
    make(
        s,
        &c("Tilt"),
        &[across(wrist, -0.034 * r, elbow, 0.066 * r, 0.068 * r, STEEL), Part::rod(g.at(wrist, 0.0, elbow - 0.06 * r), z, 0.06 * r, 0.06 * r, STEEL)],
    )?;
    // The hand: a flange, the gripper's body, its fingers either side of the part.
    let open = 12.0;
    let grab = (ph * 0.7).min(60.0);
    let w = pw / 2.0 + open + 16.0;
    let flange = elbow - 0.06 * r - gap;
    let tip = flange - 0.03 * r - 40.0 - 26.0;
    make(
        s,
        &c("Hand"),
        &[
            Part::rod(g.at(wrist, 0.0, flange - 0.03 * r), z, 0.075 * r, 0.03 * r, DARK),
            g.block([wrist - 22.0, wrist + 22.0], [-w, w], [tip + 26.0, tip + 66.0], DARK),
            g.block([wrist - 23.0, wrist + 23.0], [-w * 0.5, w * 0.5], [tip + 40.0, tip + 54.0], BLUE),
        ],
    )?;
    for (side, finger) in [(1.0, "Finger L"), (-1.0, "Finger R")] {
        let y = side * (pw / 2.0 + open);
        make(
            s,
            &c(finger),
            &[
                g.block([wrist - 10.0, wrist + 10.0], [y, y + side * 10.0], [tip - grab, tip + 25.5], STEEL),
                g.block([wrist - 12.0, wrist + 12.0], [y, y + side * 4.0], [tip - grab, tip - 4.0], DARK),
            ],
        )?;
    }
    ground(s, &c("Base"))?;
    let axes: [(&str, &str, Vec3, Vec3, [f64; 2]); 6] = [
        ("Base", "Turret", g.at(0.0, 0.0, 0.16 * r), z, [-185.0, 185.0]),
        ("Turret", "Upper Arm", g.at(a1, 0.0, h1), v, [-100.0, 125.0]),
        ("Upper Arm", "Forearm", g.at(a1, 0.0, elbow), v, [-125.0, 160.0]),
        ("Forearm", "Wrist", g.at(a1 + 0.16 * r, 0.0, elbow), u, [-190.0, 190.0]),
        ("Wrist", "Tilt", g.at(wrist, 0.0, elbow), v, [-210.0, 40.0]),
        ("Tilt", "Hand", g.at(wrist, 0.0, flange), -z, [-360.0, 360.0]),
    ];
    let mut joints = Vec::new();
    for (k, (a, b, o, axis, lim)) in axes.iter().enumerate() {
        let joint = format!("{name} J{}", k + 1);
        s.execute(
            "joint.as_built",
            &json!({"type": "revolute", "a": c(a), "b": c(b), "name": joint, "limits": [lim],
                "at": {"frame": {"origin": [o.x, o.y, o.z], "z": [axis.x, axis.y, axis.z]}}}),
        )?;
        joints.push(joint);
    }
    let (grip, second) = (c("Grip"), c("Grip 2"));
    slider(s, &grip, &c("Hand"), &c("Finger L"), g.at(wrist, pw / 2.0 + open, tip), -v, open)?;
    slider(s, &second, &c("Hand"), &c("Finger R"), g.at(wrist, -pw / 2.0 - open, tip), v, open)?;
    s.execute("joint.motion_link", &json!({"a": grip, "b": second, "ratio": 1}))?;
    let t = g.at(wrist, 0.0, tip);
    Ok(json!({"name": name, "joints": joints, "grip": grip, "fingers_close": open, "hand": c("Hand"), "tip": [t.x, t.y, t.z]}))
}

fn machine(s: &mut Session, p: &Value) -> Result<Value> {
    whole(s, p, machine_parts)
}

fn machine_parts(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sim.machine";
    // x goes in from the door, y across it.
    let g = Place::new(at(p, cmd)?, -way(p, "facing", -Vec3::X, cmd)?);
    let (w, d) = (num(p, "width", 640.0, 300.0..=5000.0, cmd)?, num(p, "depth", 520.0, 300.0..=5000.0, cmd)?);
    let h = num(p, "height", 900.0, 400.0..=5000.0, cmd)?;
    let table = num(p, "table", h * 0.45, h * 0.2..=h * 0.6, cmd)?;
    let name = named(s, p, "Machine", " Body", cmd)?;
    let c = |x: &str| format!("{name} {x}");
    let (half, t) = (w / 2.0, 14.0);
    let sill = table - 45.0;
    let (top, side) = (h * 0.9, w * 0.27);
    make(
        s,
        &c("Body"),
        &[
            g.block([0.0, d], [-half, half], [40.0, sill], PAINT),
            g.block([30.0, d - 30.0], [-half + 30.0, half - 30.0], [0.0, 40.0], DARK),
            g.block([0.0, d], [-half, -half + t], [sill, h], PAINT),
            g.block([0.0, d], [half - t, half], [sill, h], PAINT),
            g.block([d - t, d], [-half + t, half - t], [sill, h], PAINT),
            g.block([0.0, d - t], [-half + t, half - t], [h - t, h], PAINT),
            // The front round its opening.
            g.block([0.0, t], [-half + t, -side], [sill, h - t], PAINT),
            g.block([0.0, t], [side, half - t], [sill, h - t], PAINT),
            g.block([0.0, t], [-side, side], [top, h - t], PAINT),
            g.block([-12.0, 0.0], [-half, half], [sill - 16.0, sill - 2.0], DARK),
            g.block([-12.0, 0.0], [-half, half], [top + 12.0, top + 26.0], DARK),
            // The panel, and a lamp on top.
            g.block([-26.0, -12.0], [-half, -half + 90.0], [h * 0.55, h * 0.8], DARK),
            g.block([-28.0, -26.0], [-half + 10.0, -half + 80.0], [h * 0.67, h * 0.78], "#4fb3ff"),
            Part::rod(g.at(60.0, half - 60.0, h), Vec3::Z, 24.0, 30.0, "#19c95a"),
            Part::rod(g.at(60.0, half - 60.0, h + 30.0), Vec3::Z, 24.0, 24.0, YELLOW),
            Part::rod(g.at(60.0, half - 60.0, h + 54.0), Vec3::Z, 24.0, 24.0, "#e23b3b"),
        ],
    )?;
    make(
        s,
        &c("Door"),
        &[
            g.block([-11.0, -1.0], [-side - 6.0, side + 6.0], [sill, sill + 60.0], BLUE),
            g.block([-11.0, -1.0], [-side - 6.0, side + 6.0], [top - 50.0, top + 10.0], BLUE),
            g.block([-11.0, -1.0], [-side - 6.0, -side + 44.0], [sill + 60.0, top - 50.0], BLUE),
            g.block([-11.0, -1.0], [side - 44.0, side + 6.0], [sill + 60.0, top - 50.0], BLUE),
            g.block([-8.0, -4.0], [-side + 44.0, side - 44.0], [sill + 60.0, top - 50.0], "#33475c"),
            Part::rod(g.at(-24.0, -side + 18.0, sill + 110.0), Vec3::Z, 12.0, 110.0, STEEL),
        ],
    )?;
    let (load, under) = (d * 0.3, d * 0.62);
    let bed = 70.0;
    make(
        s,
        &c("Table"),
        &[
            g.block([load - bed, load + bed], [-side * 0.8, side * 0.8], [table - 22.0, table], STEEL),
            g.block([load - bed + 10.0, load + bed - 10.0], [-40.0, 40.0], [sill + 0.5, table - 22.0], DARK),
        ],
    )?;
    let nose = table + (h - table) * 0.52;
    make(
        s,
        &c("Spindle"),
        &[
            g.block([under - 45.0, d - t - 1.0], [-48.0, 48.0], [nose + 60.0, h - t - 6.0], FRAME),
            Part::rod(g.at(under, 0.0, nose), Vec3::Z, 56.0, 60.0, STEEL),
            Part::rod(g.at(under, 0.0, nose - 50.0), Vec3::Z, 10.0, 50.0, YELLOW),
        ],
    )?;
    ground(s, &c("Body"))?;
    let door = 2.0 * side;
    let (jd, jt, js) = (c("Door slide"), c("Table slide"), c("Spindle down"));
    let down = nose - 50.0 - table - 20.0;
    slider(s, &jd, &c("Body"), &c("Door"), g.at(0.0, 0.0, sill), g.v, door)?;
    slider(s, &jt, &c("Body"), &c("Table"), g.at(load, 0.0, sill), g.u, under - load)?;
    slider(s, &js, &c("Body"), &c("Spindle"), g.at(under, 0.0, nose), -Vec3::Z, down)?;
    let q = g.at(load, 0.0, table);
    Ok(json!({"name": name, "door": jd, "door_stroke": door, "table": jt, "table_stroke": under - load, "spindle": js, "spindle_stroke": down,
        "table_at": [q.x, q.y, q.z], "holds": c("Table")}))
}

fn fence(s: &mut Session, p: &Value) -> Result<Value> {
    whole(s, p, fence_parts)
}

fn fence_parts(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sim.fence";
    let floor = num(p, "floor", 0.0, -1e5..=1e5, cmd)?;
    let h = num(p, "height", 1000.0, 200.0..=5000.0, cmd)?;
    let points: Vec<Vec3> = p
        .get("points")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|x| Some(Vec3::new(x.get(0)?.as_f64()?, x.get(1)?.as_f64()?, floor)))
        .filter(|x| x.len() < 1e6)
        .collect();
    if points.len() < 2 || points.len() > 40 {
        return Err(bad(cmd, "`points` must list 2 to 40 corners [x, y]"));
    }
    let mut parts = Vec::new();
    let post = |o: Vec3| {
        [
            Part::block(o - Vec3::new(20.0, 20.0, 0.0), o + Vec3::new(20.0, 20.0, h), YELLOW),
            Part::block(o - Vec3::new(45.0, 45.0, 0.0), o + Vec3::new(45.0, 45.0, 8.0), DARK),
        ]
    };
    for w in points.windows(2) {
        let (a, b) = (w[0], w[1]);
        let len = a.dist(b);
        let u = (b - a).normalized().filter(|u| len > 60.0 && (u.x.abs() > 0.9999 || u.y.abs() > 0.9999));
        let u = u.ok_or_else(|| bad(cmd, "each stretch of fence runs along X or Y, 60 mm or longer"))?;
        let v = Vec3::Z.cross(u);
        let n = (len / 1000.0).ceil().clamp(1.0, 50.0) as usize;
        for k in 0..n {
            let (x0, x1) = (len * k as f64 / n as f64, len * (k + 1) as f64 / n as f64);
            parts.extend(post(a + u * x0));
            let bar = |x0: f64, x1: f64, z0: f64, z1: f64, half: f64| {
                Part::block(a + u * x0 - v * half + Vec3::Z * z0, a + u * x1 + v * half + Vec3::Z * z1, DARK)
            };
            for z in [h * 0.12, h * 0.53, h * 0.94] {
                parts.push(bar(x0 + 20.0, x1 - 20.0, z, z + 14.0, 7.0));
            }
            let m = ((x1 - x0) / 110.0).floor().clamp(1.0, 12.0) as usize;
            for i in 1..=m {
                let x = x0 + (x1 - x0) * i as f64 / (m + 1) as f64;
                parts.push(bar(x - 2.5, x + 2.5, h * 0.12 + 14.0, h * 0.94, 2.5));
            }
        }
    }
    if let Some(end) = points.last() {
        parts.extend(post(*end));
    }
    let name = named(s, p, "Fence", "", cmd)?;
    make(s, &name, &parts)?;
    ground(s, &name)?;
    Ok(json!({"component": name, "name": name}))
}

fn rack(s: &mut Session, p: &Value) -> Result<Value> {
    whole(s, p, rack_parts)
}

fn rack_parts(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sim.rack";
    let g = Place::new(at(p, cmd)?, way(p, "along", Vec3::X, cmd)?);
    let (columns, levels) = (num(p, "columns", 4.0, 1.0..=12.0, cmd)? as usize, num(p, "levels", 4.0, 1.0..=10.0, cmd)? as usize);
    let (w, h) = (num(p, "cell_width", 200.0, 50.0..=3000.0, cmd)?, num(p, "cell_height", 180.0, 50.0..=3000.0, cmd)?);
    let d = num(p, "depth", 200.0, 50.0..=3000.0, cmd)?;
    let (foot, post) = (60.0, 24.0);
    let (len, top) = (columns as f64 * w, foot + levels as f64 * h);
    let mut parts = Vec::new();
    for k in 0..=columns {
        let x = k as f64 * w;
        for y in [0.0, d - post] {
            parts.push(g.block([x - post / 2.0, x + post / 2.0], [y, y + post], [0.0, top], BLUE));
        }
    }
    let mut cells = Vec::new();
    for l in 0..levels {
        let z = foot + l as f64 * h;
        for y in [0.0, d - post] {
            parts.push(g.block([post / 2.0, len - post / 2.0], [y + 4.0, y + post - 4.0], [z - 30.0, z - 8.0], ORANGE));
        }
        parts.push(g.block([post / 2.0, len - post / 2.0], [post, d - post], [z - 8.0, z], STEEL));
        for k in 0..columns {
            let q = g.at((k as f64 + 0.5) * w, d / 2.0, z);
            cells.push(json!([q.x, q.y, q.z]));
        }
    }
    let name = named(s, p, "Rack", "", cmd)?;
    make(s, &name, &parts)?;
    ground(s, &name)?;
    Ok(json!({"component": name, "name": name, "cells": cells}))
}

/// A quarter turn of roller conveyor from `o` along `a` (`sim.conveyor` with kind curve).
pub(super) fn curve(s: &mut Session, p: &Value, o: Vec3, a: Vec3, width: f64, height: f64) -> Result<Value> {
    let cmd = "sim.conveyor";
    let left = match str_(p, "turn").unwrap_or("left") {
        "left" => 1.0,
        "right" => -1.0,
        _ => return Err(bad(cmd, "`turn` is left or right")),
    };
    let half = width / 2.0;
    let r = num(p, "radius", (width * 2.1).max(half + 100.0), half + 60.0..=10_000.0, cmd)?;
    let z = Vec3::Z;
    // Out from the middle to where it starts, and where it ends.
    let start = z.cross(a) * -left;
    let center = o - start * r;
    let out = |angle: f64| start * angle.cos() + a * angle.sin();
    let d = 40.0;
    let inner = r - half;
    let each = (d * 1.06 / inner).min(0.5);
    let n = (FRAC_PI_2 / each).floor().clamp(2.0, 60.0);
    let mut parts = Vec::new();
    for i in 0..n as usize {
        let e = out(FRAC_PI_2 * (i as f64 + 0.5) / n);
        parts.push(Part::rod(center + e * inner - z * (d / 2.0), e, d, width, STEEL));
    }
    // The rails: rings with all but the quarter cut away.
    let big = r + half + 60.0;
    for radius in [inner - 14.0, r + half + 4.0] {
        parts.push(Part::rod(center - z * (d + 8.0), z, 2.0 * (radius + 10.0), d + 4.0, BLUE));
        parts.push(Part::rod(center - z * (d + 9.0), z, 2.0 * radius, d + 6.0, BLUE).cut());
        let (lo, hi) = (-z * (d + 9.0), -z * 3.0);
        parts.push(Part::block(center - start * big - a * big + lo, center + a * big + hi, BLUE).cut());
        parts.push(Part::block(center - a * big + lo - start * 1.0, center + start * big + hi, BLUE).cut());
        for angle in [0.18, FRAC_PI_2 - 0.18] {
            parts.push(Part::rod(center + out(angle) * (radius + 5.0) - z * height, z, 26.0, height - d - 8.0, FRAME));
        }
    }
    let name = named(s, p, "Curve", "", cmd)?;
    make(s, &name, &parts)?;
    ground(s, &name)?;
    super::sim_kit::keep_conveyor(s, &name, o, a, r * FRAC_PI_2, width, Some((center, FRAC_PI_2 * left)));
    let end = center + a * r;
    let on = -start;
    Ok(
        json!({"component": name, "kind": "curve", "along": [a.x, a.y, a.z], "top": o.z, "name": name, "center": [center.x, center.y], "angle": 90.0 * left,
        "end": [end.x, end.y, end.z], "out": [on.x, on.y, on.z]}),
    )
}

/// Auto Steps for a robot: each part brought to the sensor (or taken where it stands), picked,
/// set down at `place`, and on.
pub(super) fn robot_steps(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sim.auto";
    let doc = s.doc.clone();
    let name = match str_(p, "robot").filter(|r| !r.is_empty()) {
        Some(r) => r.to_string(),
        None => {
            doc.assembly.joints.iter().find_map(|j| j.name.strip_suffix(" J6")).map(str::to_string).ok_or_else(|| bad(cmd, "make a robot first"))?
        }
    };
    let (hand, grip) = (format!("{name} Hand"), format!("{name} Grip"));
    let close = doc
        .assembly
        .joints
        .iter()
        .find(|j| j.name == grip)
        .and_then(|j| j.limits.first().copied().flatten())
        .ok_or_else(|| bad(cmd, format!("no robot `{name}`")))?
        .1;
    let place =
        point(p, "place", cmd).map_err(|_| bad(cmd, "a robot needs `place`: [x, y, z], the top middle of the first part where it is set down"))?;
    let step = p.get("step").filter(|v| !v.is_null()).map(|_| point(p, "step", cmd)).transpose()?;
    let speed = num(p, "speed", 220.0, 1.0..=5000.0, cmd)?;
    let sensor = str_(p, "sensor").filter(|x| !x.is_empty()).map(str::to_string).or_else(|| doc.assembly.sensors.first().map(|x| x.name.clone()));
    let mut parts = loose_parts(s, p, cmd)?;
    let flat = |v: Vec3| Vec3::new(v.x, v.y, 0.0);
    let mut along = Vec3::X;
    let mut spacing = 140.0;
    if let Some(x) = sensor.as_ref().and_then(|n| doc.assembly.sensors.iter().find(|x| x.name == *n)) {
        // Across the beam, the way the farthest part has to go.
        let beam = flat(x.direction).normalized().unwrap_or(Vec3::Y);
        let to = |v: Vec3| flat(x.at - v) - beam * flat(x.at - v).dot(beam);
        parts.sort_by(|a, b| to(a.1).len().total_cmp(&to(b.1).len()));
        along = parts.last().and_then(|q| to(q.1).normalized()).unwrap_or(Vec3::X);
        spacing = parts.windows(2).map(|w| to(w[0].1).dist(to(w[1].1))).fold(0.0, f64::max).max(60.0);
    }
    let out = num(p, "out", spacing, 1.0..=5000.0, cmd)?;
    let names: Vec<&str> = parts.iter().map(|x| x.0.as_str()).collect();
    let way = [along.x, along.y, along.z];
    let over = 70.0;
    let mut steps = Vec::new();
    for (k, part) in names.iter().enumerate() {
        if let Some(x) = &sensor {
            steps.push(json!({"name": format!("Conveyor brings {part}; sensor {x} stops it"), "convey": &names[k..], "along": way, "speed": speed, "until": x}));
        }
        let q = place + step.unwrap_or_default() * k as f64;
        let to = [q.x, q.y, q.z];
        steps.extend([
            json!({"name": "Robot over the part", "reach": hand, "to": {"over": part}, "up": over, "time": 0.9}),
            json!({"name": "Robot down to the part", "reach": hand, "to": {"over": part}, "line": true, "time": 0.5}),
            json!({"name": "Close on the part", "move": grip, "to": close, "time": 0.3}),
            json!({"name": format!("Hold {part}"), "pick": part, "by": hand}),
            json!({"name": "Lift the part", "reach": hand, "to": {"over": part}, "up": over, "line": true, "time": 0.5}),
            json!({"name": "Robot over the place", "reach": hand, "to": to, "up": over, "time": 1.1}),
            json!({"name": "Set the part down", "reach": hand, "to": to, "line": true, "time": 0.5}),
            json!({"name": "Open the gripper", "move": grip, "to": 0, "time": 0.3}),
            json!({"name": format!("Let go of {part}"), "release": part}),
            json!({"name": "Lift clear", "reach": hand, "to": to, "up": over, "line": true, "time": 0.4}),
        ]);
        if step.is_none() {
            steps.push(json!({"name": "The part leaves", "convey": &names[..=k], "along": way, "distance": out, "speed": speed}));
        }
    }
    let name = str_(p, "name").filter(|n| !n.is_empty()).unwrap_or("Robot job");
    s.execute("sim.program", &json!({"name": name, "steps": steps}))
}

/// The robot cell: parts come in, a sensor stops them, the robot loads a machine, waits for it,
/// unloads it and sends the parts out round a curve.
pub(super) fn example(s: &mut Session, p: &Value) -> Result<Value> {
    let n = num(p, "count", 2.0, 1.0..=3.0, "sim.example")? as usize;
    let (top, y, d, h, pitch) = (300.0, 480.0, 60.0, 40.0, 160.0);
    let run = pitch * n as f64 + 120.0;
    conveyor_steps(s, &json!({"name": "Infeed", "at": [-run, -y, top], "length": run + 150.0, "height": top}))?;
    conveyor_steps(s, &json!({"name": "Outfeed", "kind": "roller", "at": [-150, y, top], "length": 500, "height": top}))?;
    let bend = conveyor_steps(s, &json!({"name": "Bend", "kind": "curve", "at": [350, y, top], "radius": 250, "height": top}))?;
    let away = 260.0 + pitch * n as f64;
    conveyor_steps(s, &json!({"name": "To store", "kind": "roller", "at": bend["end"], "direction": "Y", "length": away, "height": top}))?;
    robot_parts(s, &json!({"name": "Robot", "facing": "-Y", "reach": 900, "part_width": d, "part_height": h}))?;
    let m = machine_parts(s, &json!({"name": "CNC", "at": [560, 0, 0], "facing": "-X"}))?;
    for (name, points) in [
        ("Fence A", json!([[-450, -340], [-450, 340]])),
        ("Fence B", json!([[-450, -640], [500, -640], [500, -380]])),
        ("Fence C", json!([[-450, 640], [230, 640]])),
    ] {
        fence_parts(s, &json!({"name": name, "points": points, "height": 620}))?;
    }
    let parts: Vec<String> = (1..=n).map(|k| format!("Part {k}")).collect();
    for (k, name) in parts.iter().enumerate() {
        let x = -run + 60.0 + pitch * (n - 1 - k) as f64;
        make(
            s,
            name,
            &[
                Part::rod(Vec3::new(x, -y, top), Vec3::Z, d, h, "#35b86b"),
                Part::rod(Vec3::new(x, -y, top - 1.0), Vec3::Z, d * 0.45, h + 2.0, "#35b86b").cut(),
            ],
        )?;
    }
    s.execute("sim.sensor", &json!({"name": "S1", "at": [d / 2.0 - 0.5, -y - 95.0, top + h / 2.0], "direction": [0, 1, 0], "range": 190}))?;
    s.execute("sim.sensor", &json!({"name": "S2", "at": [600.0 - 95.0, 760, top + h / 2.0], "direction": [1, 0, 0], "range": 190}))?;
    let table = m["table_at"].as_array().and_then(|_| vec3(&m["table_at"])).ok_or_else(|| bad("sim.example", "table"))?;
    let (hand, grip, close) = ("Robot Hand", "Robot Grip", 12.0);
    let there = json!([table.x, table.y, table.z + h]);
    let before = json!([330, 0, table.z + h + 90.0]);
    let put = json!([0, y, top + h]);
    let open = m["door_stroke"].clone();
    let mut steps = Vec::new();
    for (k, part) in parts.iter().enumerate() {
        let take = |from: Value, up: f64, name: &str| {
            vec![
                json!({"name": name, "reach": hand, "to": from, "line": true, "time": 0.5}),
                json!({"name": "Close on the part", "move": grip, "to": close, "time": 0.25}),
                json!({"name": format!("Hold {part}"), "pick": part, "by": hand}),
                json!({"name": "Lift the part", "reach": hand, "to": from, "up": up, "line": true, "time": 0.45}),
            ]
        };
        let put_down = |to: &Value, up: f64, name: &str| {
            vec![
                json!({"name": name, "reach": hand, "to": to, "line": true, "time": 0.5}),
                json!({"name": "Open the gripper", "move": grip, "to": 0, "time": 0.25}),
                json!({"name": format!("Let go of {part}"), "release": part}),
                json!({"name": "Lift clear", "reach": hand, "to": to, "up": up, "line": true, "time": 0.4}),
            ]
        };
        steps.push(json!({"name": format!("Conveyor brings {part}; sensor S1 stops it"), "together": [
            {"convey": &parts[k..], "along": [1, 0, 0], "speed": 220, "until": "S1"},
            {"reach": hand, "to": [0, -y, top + h + 90.0], "time": 1.1}]}));
        steps.extend(take(json!({"over": part}), 90.0, "Robot down to the part"));
        steps.push(json!({"name": "The door opens; the robot turns to the machine", "together": [
            {"move": m["door"], "to": open, "time": 0.8}, {"reach": hand, "to": before, "time": 1.1}]}));
        steps.push(json!({"name": "Into the machine", "reach": hand, "to": there, "up": 50, "line": true, "time": 0.7}));
        steps.extend(put_down(&there, 50.0, "Set the part on the table"));
        steps.push(json!({"name": "The robot comes out", "reach": hand, "to": before, "line": true, "time": 0.6}));
        steps.push(json!({"name": format!("The table holds {part}"), "pick": part, "by": m["holds"]}));
        steps.push(json!({"name": "The door closes; the table goes in", "together": [
            {"move": m["door"], "to": 0, "time": 0.8}, {"move": m["table"], "to": m["table_stroke"], "time": 0.8}]}));
        steps.push(json!({"name": "Machining", "sequence": [
            {"move": m["spindle"], "to": m["spindle_stroke"].as_f64().unwrap_or(60.0) - h + 10.0, "time": 0.6}, {"wait": 1.0},
            {"move": m["spindle"], "to": 0, "time": 0.4}]}));
        steps.push(json!({"name": "The door opens; the table comes out", "together": [
            {"move": m["door"], "to": open, "time": 0.8}, {"move": m["table"], "to": 0, "time": 0.8}]}));
        steps.push(json!({"name": format!("The table lets go of {part}"), "release": part}));
        steps.push(json!({"name": "Into the machine", "reach": hand, "to": there, "up": 50, "line": true, "time": 0.6}));
        steps.extend(take(there.clone(), 50.0, "Robot down to the part"));
        steps.push(json!({"name": "The robot comes out", "reach": hand, "to": before, "line": true, "time": 0.7}));
        steps.push(json!({"name": "The door closes; the robot turns to the outfeed", "together": [
            {"move": m["door"], "to": 0, "time": 0.8}, {"reach": hand, "to": put, "up": 90, "time": 1.1}]}));
        steps.extend(put_down(&put, 90.0, "Set the part down"));
        steps.push(json!({"name": "The part goes round to the store", "sequence": [
            {"convey": part, "along": [1, 0, 0], "distance": 350, "speed": 320},
            {"convey": part, "round": bend["center"], "angle": bend["angle"], "speed": 320},
            {"convey": part, "along": [0, 1, 0], "distance": 130.0 + pitch * (n - 1 - k) as f64, "speed": 320}]}));
    }
    let r = s.execute("sim.program", &json!({"name": "Robot cell", "steps": steps}))?;
    Ok(json!({"study": r["study"], "name": "Robot cell", "seconds": r["seconds"]}))
}

#[cfg(test)]
mod tests {
    use super::*;
    use solidcraft_doc::{apply_point, joints};

    fn run(s: &mut Session, id: &str, p: Value) -> Value {
        s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"))
    }

    fn occurrence(s: &Session, name: &str) -> u64 {
        s.doc.occurrence_of(s.doc.find_component(name).unwrap()).unwrap().id
    }

    fn play(s: &Session, study: &Value, step: f64) -> Session {
        let mut t = s.scratch();
        t.execute("motion.play", &json!({"study": study, "step": step})).unwrap();
        t
    }

    /// Owner: "a robot arm whose hand is led and the joints work themselves out". Its tool point
    /// goes to each point, the tool down, the hand keeping the way it faces.
    #[test]
    fn a_robot_reaches_points_with_its_tool_down() {
        let mut s = Session::default();
        let r = run(&mut s, "sim.robot", json!({"at": [100, 50, 0], "facing": "Y"}));
        assert_eq!(s.undo.len(), 1);
        let hand = occurrence(&s, "Robot Hand");
        let tip = crate::cmd::motion::sim::arm::tip(&s, hand).unwrap();
        assert!(tip.dist(vec3(&r["tip"]).unwrap()) < 1e-6, "{tip:?} {r}");
        let goals = [[600.0, 50.0, 200.0], [100.0, -500.0, 300.0], [-400.0, 200.0, 150.0], [300.0, 500.0, 500.0]];
        let steps: Vec<Value> = goals.iter().enumerate().map(|(k, g)| json!({"reach": "Robot Hand", "to": g, "line": k == 3, "time": 1})).collect();
        let r = run(&mut s, "sim.program", json!({"steps": steps[..3]}));
        for (k, g) in goals.iter().take(3).enumerate() {
            let t = play(&s, &r["study"], 20.0 * (k + 1) as f64);
            let w = joints::occurrence_world(&t.doc, hand);
            let at = apply_point(&w, tip);
            assert!(at.dist(Vec3::new(g[0], g[1], g[2])) < 0.02, "{k}: {at:?}");
            // Modelled with the tool down and facing Y: still so.
            let (down, facing) = (solidcraft_doc::apply_vector(&w, Vec3::Z), solidcraft_doc::apply_vector(&w, Vec3::X));
            assert!(down.dist(Vec3::Z) < 1e-3 && facing.dist(Vec3::X) < 1e-3, "{k}: {down:?} {facing:?}");
        }
        // Turned a quarter, and straight there: every step of the way on the line.
        let r = run(
            &mut s,
            "sim.program",
            json!({"steps": [{"reach": "Robot Hand", "to": [500, 300, 300]}, {"reach": "Robot Hand", "to": [500, 300, 150], "line": true, "turn": 90}]}),
        );
        for k in 0..=20 {
            let t = play(&s, &r["study"], 20.0 + f64::from(k));
            let at = apply_point(&joints::occurrence_world(&t.doc, hand), tip);
            assert!((at.x - 500.0).abs() < 1.0 && (at.y - 300.0).abs() < 1.0, "{k}: {at:?}");
        }
        let e = s.execute("sim.program", &json!({"steps": [{"reach": "Robot Hand", "to": [3000, 0, 0]}]})).unwrap_err().to_string();
        assert!(e.contains("can't reach"), "{e}");
    }

    /// A curve takes parts round a quarter turn, still riding on it.
    #[test]
    fn a_curved_conveyor_takes_parts_round() {
        for (turn, y) in [("left", 250.0), ("right", -250.0)] {
            let mut s = Session::default();
            let c = run(&mut s, "sim.conveyor", json!({"kind": "curve", "turn": turn, "radius": 250, "at": [0, 0, 200]}));
            let end = vec3(&c["end"]).unwrap();
            assert!(end.dist(Vec3::new(250.0, y, 200.0)) < 1e-9, "{c}");
            make(&mut s, "Box", &[Part::block(Vec3::new(-20.0, -10.0, 200.0), Vec3::new(20.0, 10.0, 230.0), ORANGE)]).unwrap();
            let r = run(&mut s, "sim.program", json!({"steps": [{"convey": "Box", "round": c["center"], "angle": c["angle"]}]}));
            let id = occurrence(&s, "Box");
            let last = f64::from(s.doc.assembly.studies[0].steps);
            for (step, want) in [(last, Vec3::new(250.0, y, 0.0)), (last / 2.0, Vec3::new(250.0 * 0.5f64.sqrt(), y * (1.0 - 0.5f64.sqrt()), 0.0))] {
                let t = play(&s, &r["study"], step);
                let at = apply_point(&joints::occurrence_world(&t.doc, id), Vec3::ZERO);
                assert!(at.dist(want) < 5.0, "{turn}: {at:?} wants {want:?}");
            }
        }
    }

    /// The whole cell runs without anything running into anything, and the parts end past S2.
    #[test]
    fn a_robot_cell_runs_its_cycle_clear() {
        let mut s = Session::default();
        let r = run(&mut s, "sim.example", json!({"kind": "cell", "count": 1}));
        assert_eq!(s.undo.len(), 1);
        let rep = run(&mut s, "sim.report", json!({"study": r["study"]}));
        assert_eq!(rep["clear"], true, "{}", serde_json::to_string_pretty(&rep["collisions"]).unwrap());
        for x in rep["sensors"].as_array().unwrap() {
            assert_eq!(x["on"].as_array().unwrap().len(), 1, "{x}");
        }
        let back = solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap();
        assert_eq!(back.assembly, s.doc.assembly);
    }

    #[test]
    fn auto_steps_run_a_robot_onto_a_pallet() {
        let mut s = Session::default();
        run(&mut s, "sim.robot", json!({}));
        run(&mut s, "sim.rack", json!({"at": [-300, 380, 0], "columns": 3, "levels": 1}));
        for k in 0..2 {
            let x = 400.0;
            let y = -200.0 * f64::from(k) - 100.0;
            make(&mut s, &format!("Cup {k}"), &[Part::rod(Vec3::new(x, y, 100.0), Vec3::Z, 50.0, 40.0, ORANGE)]).unwrap();
        }
        let e = s.execute("sim.auto", &json!({})).unwrap_err().to_string();
        assert!(e.contains("place"), "{e}");
        let r = run(&mut s, "sim.auto", json!({"place": [-200, 480, 100], "step": [200, 0, 0]}));
        let t = play(&s, &r["study"], 1e6);
        for k in 0..2 {
            let at = apply_point(
                &joints::occurrence_world(&t.doc, occurrence(&s, &format!("Cup {k}"))),
                Vec3::new(400.0, -200.0 * f64::from(k) - 100.0, 140.0),
            );
            assert!(at.dist(Vec3::new(-200.0 + 200.0 * f64::from(k), 480.0, 100.0)) < 0.05, "{k} {at:?}");
        }
    }

    /// Wrong and huge values are refused; nothing panics, and nothing is left behind.
    #[test]
    fn hostile_values_are_refused() {
        let values =
            [json!(-1), json!(1e300), json!("x"), json!([]), json!({}), json!([1e300, -1e300, 1e300]), json!([[0, 0], [1e300, 0]]), json!(true)];
        let robot = {
            let mut s = Session::default();
            run(&mut s, "sim.robot", json!({}));
            s
        };
        let mut check = |id: &str, p: Value| {
            let mut s = robot.scratch();
            let n = s.doc.features.len();
            match s.execute(id, &p) {
                Err(crate::EngineError::Internal(_, e)) => panic!("{id} {p}: {e}"),
                Err(_) => assert_eq!(s.doc.features.len(), n, "{id} {p}"),
                Ok(_) => {}
            }
        };
        for v in &values {
            for (id, keys) in [
                ("sim.robot", &["at", "facing", "reach", "part_width"][..]),
                ("sim.machine", &["at", "facing", "table"]),
                ("sim.fence", &["points"]),
                ("sim.rack", &["at", "columns", "levels"]),
                ("sim.live", &["out_bits"]),
                ("sim.auto", &["place"]),
            ] {
                for k in keys {
                    check(id, json!({*k: v}));
                }
            }
            for k in ["to", "up", "pointing", "turn", "tip", "time"] {
                let mut step = json!({"reach": "Robot Hand", "to": [500, 0, 300]});
                step[k] = v.clone();
                check("sim.program", json!({"steps": [step]}));
            }
            for k in ["round", "angle", "speed"] {
                let mut step = json!({"convey": "Robot Base", "round": [0, 0], "angle": 90});
                step[k] = v.clone();
                check("sim.program", json!({"steps": [step]}));
            }
        }
    }
}
