//! Simulation of a whole job (owner: "simulate every step"): a program of steps, one after
//! another (joints moving, a conveyor carrying parts up to a sensor, a gripper picking and
//! releasing, a press turning a blank into a part), compiled into a Motion Study with its named
//! steps. The study then plays, traces, exports and checks for collisions as any other does.

use std::collections::BTreeMap;

use serde_json::{Value, json};
use solidcraft_doc::motion::{Carry, CarryBy, CheckPoint, Cylinder, MotionStudy, Shown, SimSensor, StudyKey, StudyMark, Work, WorkKind};
use solidcraft_doc::{IDENTITY, Mat, joints, mat_inverse, mat_mul};
use solidcraft_geom::{Mesh, Vec3};

use super::{analysis, bad, drive_with_contact, joint_id, keyed, next_id, str_, study_index, value, values_at, vec3};
use crate::cmd::CommandSpec;
use crate::cmd::joints::occurrence_id;
use crate::cmd::sim_work::What;
use crate::{Result, Session};

#[path = "sim_arm.rs"]
pub mod arm;
#[path = "sim_live.rs"]
pub mod live;

/// Steps a second a program is compiled at.
const RATE: f64 = 20.0;
/// Most steps of a program, and the longest one may take.
const MAX_ACTIONS: usize = 500;
const MAX_SECONDS: f64 = 3600.0;
/// How far a conveyor looks for its sensor.
const MAX_CONVEY: f64 = 20_000.0;
/// Parts this deep in each other (mm) are touching, not colliding.
const TOUCH: f64 = 0.5;
/// Most collision work of one report (see `ContactGeometry::hits`).
const BUDGET: usize = 2_000_000_000;

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new("sim.program", "Simulation Program", program).at("SOLID", "SIM").icon("sim_program").params(
        "steps: a list, one after another, each with an optional `name`: {move: joint, to: deg|mm, time?: s, index?} | {convey: part|[parts], \
         along: [x,y,z], distance: mm | until: sensor (stops where the first part reaches its beam), speed?: mm/s (default 200) or time?: s} | \
         {convey: part|[parts], round: [x,y] (the middle of a curved conveyor), angle: deg (left is +), speed?|time?} | {reach: component (a robot's \
         hand), to: [x,y,z] | {over: part, up?: mm} (its top middle), up?: mm (that much over it), line?: bool (straight there, default the \
         quick way), pointing?: [x,y,z] (where the tool points, default down), turn?: deg (about that way; default the hand keeps facing as \
         it does), tip?: [x,y,z] (the tool's point, in the hand's own coordinates; default between its fingers), time?: s} | \
         {pick: part|[parts], by: occurrence (the part moves with it from here on)} | {release: part|[parts]} | \
         {swap: [from, to]} (one part becomes another where it stands: a blank becomes the formed part) | {show: part} | {hide: part} | \
         {form: part (the finished sheet part: shown flat until then, drawn into its shape during this step), punch?: [x,y,z] (the way the punch \
         goes; default found from the part), depth?: 0…1 (how far it is drawn, default 1), material?: a sheet of mold.materials (default spcc), \
         time?: s (default 1.5), solid?: bool (the tools stay solid), tools?: bool (a die set made from the part is shown with it, cut in half)} | \
         {fill: part (the molded part: not there until then, filled during this step), gate?: [x,y,z] (default the best place), material?: see \
         mold.materials (default pp), time?: s (default 3), solid?} | \
         {weld: part (the bead stays on it), along: [[x,y,z], …] (the seam, in the world), torch?: component (goes to the seam, along it and back), \
         tip?: [x,y,z] (the torch's point where it stands in the design), size?: mm (default 4), speed?: mm/s (default 25) or time?: s} | \
         {check: part (on its fixture), points: [{name, what: gap|flush|hole, at: [x,y,z], toward?: [x,y,z], nominal?: mm, tol?: mm}] (gap: from `at` \
         on the fixture, how far the part is `toward`; flush: `at` on the fixture, `toward` over the part: how much higher the part is; hole: `at` \
         its middle, `toward` its axis, nominal: the pin's diameter that must go in), gauge?: component (goes from point to point), tip?: [x,y,z], \
         each?: s a point (default 1)} | \
         {bend: part (the finished bent sheet part: shown flat until its first bend), nth?: 1… (which bend, in the order they are made; default the \
         next), material?, time?: s (default 4)} | {cut: part (a flat sheet part), station: pierce|blank, material?, time?: s (default 2)} | \
         {air: component (a cylinder's barrel), cylinder: {rod, at, axis, bore, shaft, piston, stroke, room, ports, mpa, spring?: {id, rate, free, \
         solid}} (as sim.actuator makes it), out: bool, time?: s} | \
         {wait: s} | {together: [steps]} (start at the same time) | {sequence: [steps]} (one after another, inside a together); name?; study?: id|name (replace that one); rate?: steps per second \
         (default 20). → study, steps, seconds, marks: [{name, from, to}] (seconds)",
    ),
    CommandSpec::new("sim.sensor", "Sensor", sensor).at("SOLID", "SIM").icon("sim_sensor").params(
        "at: [x,y,z] (where the beam leaves the sensor); direction: [x,y,z]; range?: mm (default 200); name?. Makes a photoelectric \
         sensor with a lamp that lights while a part crosses the beam, and a thin red beam. → sensor, name",
    ),
    CommandSpec::new("sim.sensors", "List Sensors", sensors).icon("list").noundo().doc_only().params("→ sensors"),
    CommandSpec::new("sim.live", "Live / PLC", live_signals).at("SOLID", "SIM").icon("sim_live").noundo().params(
        "out_bits?, out_words?, in_bits?, in_words?: first address of each kind in the PLC (default 0, 0, 100, 100, counted from 0). In the app: \
         runs the machines by their own switches, by hand or from a PLC over Modbus TCP. As a command: → outputs (PLC → simulation) and \
         inputs (simulation → PLC): [{name, kind: coil|register, address, points?}]",
    ),
    CommandSpec::new("sim.report", "Cycle Report", report).at("SOLID", "SIM").icon("sim_report").noundo().params(
        "study: id|name; collisions?: bool (default true: check the parts for collisions, touching up to 0.5 mm allowed; parts a joint joins are not checked against each other) → name, seconds, \
         steps: [{name, from, to, seconds}], sensors: [{name, on: [[from, to]]}] (seconds), collisions: [{a, b, from, to, depth_mm, step}], \
         parts_per_hour",
    ),
];

/// Is occurrence `o` shown at `step`? (Yes unless the study says when.)
pub fn is_shown(m: &MotionStudy, o: u64, step: f64) -> bool {
    m.shown.iter().find(|x| x.occurrence == o).is_none_or(|x| x.ranges.iter().any(|(a, b)| step >= a - 1e-9 && step < b - 1e-9))
}

/// Puts the parts study `m` carries where they are at `step` (its joints already driven there),
/// and shows and hides what it does.
pub fn place_carried(s: &mut Session, m: &MotionStudy, step: f64) {
    if !m.carries.is_empty() {
        let mut parts: Vec<u64> = m.carries.iter().map(|c| c.part).collect();
        parts.sort_unstable();
        parts.dedup();
        // A holder may itself be carried (a pallet on a conveyor): it goes first.
        let mut done: Vec<u64> = Vec::new();
        for _ in 0..=parts.len() {
            let now: Vec<u64> = parts.iter().copied().filter(|p| !done.contains(p)).collect();
            if now.is_empty() {
                break;
            }
            for p in now {
                let Some(c) = m.carry_at(p, step) else { continue };
                let held = step >= c.from && step <= c.to;
                if held
                    && let CarryBy::Holder { occurrence, .. } = c.by
                    && parts.contains(&occurrence)
                    && !done.contains(&occurrence)
                {
                    continue;
                }
                let pose = pose_at(s, c, step);
                if let Some(o) = s.doc_mut().occurrences.iter_mut().find(|o| o.id == p) {
                    o.transform = pose;
                }
                done.push(p);
            }
        }
        s.revision += 1;
    }
    if !m.shown.is_empty() {
        let hidden = &mut s.visibility.hidden_occurrences;
        for x in &m.shown {
            hidden.retain(|p| p.as_slice() != [x.occurrence]);
            if !is_shown(m, x.occurrence, step) {
                hidden.push(vec![x.occurrence]);
            }
        }
    }
}

fn pose_at(s: &Session, c: &Carry, step: f64) -> Mat {
    if step < c.from {
        return c.start;
    }
    if step > c.to {
        return c.end;
    }
    match &c.by {
        CarryBy::Holder { occurrence, grip } => mat_mul(&joints::occurrence_world(&s.doc, *occurrence), grip),
        CarryBy::Travel(d) => shifted(&c.start, *d * ((step - c.from) / (c.to - c.from).max(1e-9))),
        CarryBy::Turn { center, angle } => turned(&c.start, *center, angle * ((step - c.from) / (c.to - c.from).max(1e-9))),
    }
}

/// `m` turned by `angle` about the upright line through `center`.
fn turned(m: &Mat, center: Vec3, angle: f64) -> Mat {
    let (sin, cos) = angle.sin_cos();
    let mut r = IDENTITY;
    r[0] = [cos, sin, 0.0, 0.0];
    r[1] = [-sin, cos, 0.0, 0.0];
    shifted(&mat_mul(&r, &shifted(m, -center)), center)
}

/// `m` moved by `d` in the world.
fn shifted(m: &Mat, d: Vec3) -> Mat {
    let mut out = *m;
    out[3][0] += d.x;
    out[3][1] += d.y;
    out[3][2] += d.z;
    out
}

/// A part's bodies in its own frame.
fn part_meshes(s: &Session, part: u64) -> Vec<Mesh> {
    let Some(comp) = s.doc.occurrences.iter().find(|o| o.id == part).map(|o| o.component) else { return Vec::new() };
    s.model.state().bodies.iter().filter(|b| s.doc.model_body_component(b) == comp).map(|b| (*b.mesh()).clone()).collect()
}

/// Does the sensor's beam hit the meshes placed at `pose`?
fn blocked(x: &SimSensor, meshes: &[Mesh], pose: &Mat) -> bool {
    let (Some(inv), Some(d)) = (mat_inverse(pose), x.direction.normalized()) else { return false };
    let (o, d) = (solidcraft_doc::apply_point(&inv, x.at), solidcraft_doc::apply_vector(&inv, d));
    meshes.iter().any(|m| m.raycast(o, d).is_some_and(|(t, _)| t >= 0.0 && t <= x.range))
}

/// What a program is being compiled into: the design as it stands after each step.
struct Build {
    /// A copy whose joints follow the program.
    at: Session,
    /// Seconds from the start.
    keys: Vec<((u64, usize), Vec<(f64, f64)>)>,
    carries: Vec<Carry>,
    /// Open holds: part, holder, grip, index into `carries`.
    held: BTreeMap<u64, (u64, Mat, usize)>,
    pose: BTreeMap<u64, Mat>,
    /// When parts are shown: (part, shown at the start, changes).
    shows: BTreeMap<u64, (bool, Vec<(f64, bool)>)>,
    marks: Vec<StudyMark>,
    works: Vec<Work>,
    count: usize,
}

const CMD: &str = "sim.program";

fn seconds(v: Option<&Value>, what: &str) -> Result<Option<f64>> {
    match v {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v
            .as_f64()
            .filter(|x| x.is_finite() && *x >= 0.0 && *x <= MAX_SECONDS)
            .map(Some)
            .ok_or_else(|| bad(CMD, format!("`{what}` must be seconds"))),
    }
}

impl Build {
    fn parts(&self, v: &Value) -> Result<Vec<u64>> {
        let list: Vec<&Value> = v.as_array().map_or_else(|| vec![v], |a| a.iter().collect());
        if list.is_empty() || list.len() > 200 {
            return Err(bad(CMD, "name 1 to 200 parts"));
        }
        list.into_iter()
            .map(|x| {
                let id = occurrence_id(&self.at, Some(x), CMD)?;
                match self.at.doc.occurrences.iter().find(|o| o.id == id) {
                    Some(o) if o.parent == 0 => Ok(id),
                    Some(o) => Err(bad(CMD, format!("`{}` is inside a sub-assembly: carry the sub-assembly", o.name))),
                    None => Err(bad(CMD, "a part must be a component placed in the design")),
                }
            })
            .collect()
    }

    fn name(&self, id: u64) -> String {
        self.at
            .doc
            .occurrences
            .iter()
            .find(|o| o.id == id)
            .map_or_else(|| id.to_string(), |o| o.name.split(':').next().unwrap_or(&o.name).to_string())
    }

    fn now(&self, part: u64) -> Mat {
        self.pose.get(&part).copied().unwrap_or_else(|| self.at.doc.occurrences.iter().find(|o| o.id == part).map_or(IDENTITY, |o| o.transform))
    }

    fn holder_pose(&self, holder: u64) -> Mat {
        self.pose.get(&holder).copied().unwrap_or_else(|| joints::occurrence_world(&self.at.doc, holder))
    }

    /// Held parts follow their holders to where these are now.
    fn follow(&mut self) {
        for _ in 0..=self.held.len().min(8) {
            let moves: Vec<(u64, Mat)> = self.held.iter().map(|(p, (h, grip, _))| (*p, mat_mul(&self.holder_pose(*h), grip))).collect();
            self.pose.extend(moves);
        }
    }

    /// One step beginning at `t`; when it ends, and what it does in words.
    fn step(&mut self, v: &Value, t: f64, depth: usize) -> Result<(f64, String)> {
        self.count += 1;
        if self.count > MAX_ACTIONS || depth > 4 {
            return Err(bad(CMD, format!("a program has at most {MAX_ACTIONS} steps")));
        }
        if let Some(list) = v.get("together").and_then(Value::as_array) {
            let (mut end, mut words) = (t, Vec::new());
            for x in list {
                let (e, w) = self.step(x, t, depth + 1)?;
                end = end.max(e);
                words.push(w);
            }
            return Ok((end, words.join(" + ")));
        }
        if let Some(list) = v.get("sequence").and_then(Value::as_array) {
            let (mut end, mut words) = (t, Vec::new());
            for x in list {
                let (e, w) = self.step(x, end, depth + 1)?;
                end = e;
                words.push(w);
            }
            return Ok((end, words.join(", ")));
        }
        if let Some(h) = v.get("reach") {
            return self.reach(h, v, t);
        }
        if let Some(w) = v.get("wait") {
            let w = seconds(Some(w), "wait")?.unwrap_or(0.0);
            return Ok((t + w, format!("Wait {w} s")));
        }
        if let Some(j) = v.get("move") {
            return self.drive(j, v, t);
        }
        if let Some(p) = v.get("convey") {
            let parts = self.parts(p)?;
            return self.convey(&parts, v, t);
        }
        if let Some(p) = v.get("pick") {
            let parts = self.parts(p)?;
            let by = occurrence_id(&self.at, v.get("by"), CMD)?;
            if by == 0 || parts.contains(&by) {
                return Err(bad(CMD, "`by` must be the component that takes the part along"));
            }
            for part in &parts {
                if self.held.contains_key(part) {
                    self.release(*part, t);
                }
                let (start, h) = (self.now(*part), self.holder_pose(by));
                let grip = mat_mul(&mat_inverse(&h).ok_or_else(|| bad(CMD, "the holder's placement"))?, &start);
                self.carries.push(Carry { part: *part, from: t, to: t, start, end: start, by: CarryBy::Holder { occurrence: by, grip } });
                self.pose.insert(*part, start);
                self.held.insert(*part, (by, grip, self.carries.len() - 1));
            }
            return Ok((t, format!("Pick {}", self.name(parts[0]))));
        }
        if let Some(p) = v.get("release") {
            let parts = self.parts(p)?;
            for part in &parts {
                if !self.release(*part, t) {
                    return Err(bad(CMD, format!("`{}` is not held here: pick it first", self.name(*part))));
                }
            }
            return Ok((t, format!("Release {}", self.name(parts[0]))));
        }
        if let Some(p) = v.get("swap") {
            let parts = self.parts(p)?;
            let [from, to] = parts[..] else { return Err(bad(CMD, "`swap` is [the part before, the part after]")) };
            self.show(from, t, false);
            self.show(to, t, true);
            return Ok((t, format!("{} → {}", self.name(from), self.name(to))));
        }
        for (key, on) in [("show", true), ("hide", false)] {
            if let Some(p) = v.get(key) {
                let parts = self.parts(p)?;
                for part in &parts {
                    self.show(*part, t, on);
                }
                return Ok((t, format!("{} {}", if on { "Show" } else { "Hide" }, self.name(parts[0]))));
            }
        }
        if let Some(p) = v.get("weld") {
            let parts = self.parts(p)?;
            let [part] = parts[..] else { return Err(bad(CMD, "`weld` takes one part")) };
            return self.weld(part, v, t);
        }
        if let Some(p) = v.get("check") {
            let parts = self.parts(p)?;
            let [part] = parts[..] else { return Err(bad(CMD, "`check` takes one part")) };
            return self.check(part, v, t);
        }
        if let Some(p) = v.get("air") {
            let parts = self.parts(p)?;
            let [part] = parts[..] else { return Err(bad(CMD, "`air` takes one cylinder")) };
            return self.air(part, v, t);
        }
        for key in ["form", "fill", "bend", "cut"] {
            if let Some(p) = v.get(key) {
                let parts = self.parts(p)?;
                let [part] = parts[..] else { return Err(bad(CMD, format!("`{key}` takes one part"))) };
                return self.work(key, part, v, t);
            }
        }
        Err(bad(CMD, "a step is one of move, reach, convey, pick, release, swap, show, hide, form, fill, bend, cut, weld, check, air, wait, together or sequence"))
    }

    /// A tool sent through points (world) with the times it takes to each, from where it is.
    fn tool(&mut self, v: &Value, key: &str) -> Result<Option<(u64, Vec3)>> {
        let Some(c) = v.get(key).filter(|c| !c.is_null()) else { return Ok(None) };
        let parts = self.parts(c)?;
        let [tool] = parts[..] else { return Err(bad(CMD, format!("`{key}` is one component"))) };
        let home = self.at.doc.occurrences.iter().find(|o| o.id == tool).map_or(IDENTITY, |o| o.transform);
        let tip = match v.get("tip").filter(|x| !x.is_null()) {
            Some(x) => vec3(x).filter(|x| x.len() < 1e6).ok_or_else(|| bad(CMD, "`tip` must be [x, y, z]"))?,
            // Its lowest point, where it stands in the design.
            None => part_meshes(&self.at, tool)
                .iter()
                .flat_map(|m| m.positions.iter().map(|p| solidcraft_doc::apply_point(&home, *p)))
                .min_by(|a, b| a.z.total_cmp(&b.z))
                .ok_or_else(|| bad(CMD, format!("`{key}` has no solid")))?,
        };
        // Where the tip is now, with the tool wherever the steps before left it.
        let back = mat_inverse(&home).ok_or_else(|| bad(CMD, "the tool's placement"))?;
        Ok(Some((tool, solidcraft_doc::apply_point(&mat_mul(&self.now(tool), &back), tip))))
    }

    fn send(&mut self, tool: u64, d: Vec3, t: f64, time: f64) {
        let start = self.now(tool);
        let end = shifted(&start, d);
        self.carries.push(Carry { part: tool, from: t, to: t + time, start, end, by: CarryBy::Travel(d) });
        self.pose.insert(tool, end);
        self.follow();
    }

    fn weld(&mut self, part: u64, v: &Value, t: f64) -> Result<(f64, String)> {
        let path: Vec<Vec3> = v
            .get("along")
            .and_then(Value::as_array)
            .filter(|l| (2..=2000).contains(&l.len()))
            .and_then(|l| l.iter().map(|p| vec3(p).filter(|p| p.len() < 1e6)).collect())
            .ok_or_else(|| bad(CMD, "`along` must list two or more points [x, y, z] of the seam"))?;
        let length: f64 = path.windows(2).map(|w| w[0].dist(w[1])).sum();
        if length < 0.1 {
            return Err(bad(CMD, "the seam has no length"));
        }
        let size = match v.get("size") {
            None | Some(Value::Null) => 4.0,
            Some(x) => x.as_f64().filter(|x| (0.5..=50.0).contains(x)).ok_or_else(|| bad(CMD, "`size` must be 0.5 to 50 mm"))?,
        };
        let speed = v.get("speed").and_then(Value::as_f64).filter(|x| *x > 0.0 && *x < 1e4).unwrap_or(25.0);
        let time = seconds(v.get("time"), "time")?.unwrap_or(length / speed).max(1.0 / RATE);
        let torch = self.tool(v, "torch")?;
        let mut from = t;
        let first = path.first().copied().unwrap_or_default();
        if let Some((tool, tip)) = torch {
            self.send(tool, first - tip, from, 0.6);
            from += 0.6;
        }
        let mut x = from;
        if let Some((tool, _)) = torch {
            for w in path.windows(2) {
                let dt = time * w[0].dist(w[1]) / length;
                self.send(tool, w[1] - w[0], x, dt);
                x += dt;
            }
        }
        let mut end = from + time;
        if let Some((tool, tip)) = torch {
            // Out the way it came in, then back to where it was.
            self.send(tool, tip - first, end, 0.4);
            self.send(tool, first - path.last().copied().unwrap_or(first), end + 0.4, 0.3);
            end += 0.7;
        }
        let back = mat_inverse(&self.now(part)).ok_or_else(|| bad(CMD, "the part's placement"))?;
        let path = path.iter().map(|p| solidcraft_doc::apply_point(&back, *p)).collect();
        self.works.push(Work { part, from, to: from + time, kind: WorkKind::Weld { path, size }, solid: true });
        Ok((end, format!("Weld {}", self.name(part))))
    }

    fn check(&mut self, part: u64, v: &Value, t: f64) -> Result<(f64, String)> {
        let list = v.get("points").and_then(Value::as_array).filter(|l| (1..=200).contains(&l.len()));
        let list = list.ok_or_else(|| bad(CMD, "`points` must list 1 to 200 places to check"))?;
        let each = seconds(v.get("each"), "each")?.unwrap_or(1.0).max(0.3);
        let pose = self.now(part);
        let meshes: Vec<Mesh> = part_meshes(&self.at, part);
        let world = |q: Vec3| solidcraft_doc::apply_point(&pose, q);
        let back = mat_inverse(&pose).ok_or_else(|| bad(CMD, "the part's placement"))?;
        let ray = |o: Vec3, d: Vec3| {
            let (o, d) = (solidcraft_doc::apply_point(&back, o), solidcraft_doc::apply_vector(&back, d));
            meshes.iter().filter_map(|m| m.raycast(o, d)).map(|h| h.0).fold(f64::INFINITY, f64::min)
        };
        let gauge = self.tool(v, "gauge")?;
        let home = gauge.map(|g| g.1);
        let mut points = Vec::new();
        for (i, p) in list.iter().enumerate() {
            let name = str_(p, "name").map_or_else(|| format!("{}", i + 1), |n| n.chars().take(60).collect());
            let what = str_(p, "what").unwrap_or("gap");
            let wrong = |m: &str| bad(CMD, format!("point {name}: {m}"));
            let at = p.get("at").and_then(vec3).filter(|x| x.len() < 1e6).ok_or_else(|| wrong("`at` must be [x, y, z]"))?;
            let toward = p.get("toward").filter(|x| !x.is_null()).map(|x| vec3(x).ok_or_else(|| wrong("`toward` must be [x, y, z]"))).transpose()?;
            let number = |k: &str, d: f64| match p.get(k) {
                None | Some(Value::Null) => Ok(d),
                Some(x) => x.as_f64().filter(|x| x.abs() < 1e5).ok_or_else(|| wrong("`nominal` and `tol` are mm")),
            };
            let (value, low, high) = match what {
                "gap" => {
                    let d = toward.and_then(Vec3::normalized).ok_or_else(|| wrong("which way is the part? Give `toward`"))?;
                    let (n, tol) = (number("nominal", 3.0)?, number("tol", 0.5)?);
                    (ray(at, d), n - tol, n + tol)
                }
                "flush" => {
                    let d = toward.ok_or_else(|| wrong("where is the part? Give `toward`"))?;
                    let (n, tol) = (number("nominal", 0.0)?, number("tol", 0.5)?);
                    let over = at + d + Vec3::Z * 50.0;
                    (over.z - ray(over, -Vec3::Z) - at.z, n - tol, n + tol)
                }
                "hole" => {
                    let axis = toward.unwrap_or(Vec3::Z).normalized().ok_or_else(|| wrong("`toward` is the hole's axis"))?;
                    // The biggest pin that goes in there: to the nearest of the part's edges, square to the axis.
                    let (near, corner) = meshes
                        .iter()
                        .flat_map(|m| m.triangles.iter().filter_map(|t| m.tri(t)))
                        .flat_map(|t| [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])])
                        .map(|(a, b)| {
                            let flat = |q: Vec3| {
                                let d = world(q) - at;
                                d - axis * d.dot(axis)
                            };
                            let (a, b) = (flat(a), flat(b));
                            (Vec3::ZERO.dist_to_segment(a, b), a.len().min(b.len()))
                        })
                        .fold((f64::INFINITY, f64::INFINITY), |m, d| (m.0.min(d.0), m.1.min(d.1)));
                    // A round hole is drawn as a many-sided one with its corners on the circle.
                    let near = if corner - near < 0.025 * corner { corner } else { near };
                    let pin = number("nominal", 0.0)?;
                    (2.0 * near, pin, pin + number("tol", 5.0)?)
                }
                _ => return Err(wrong("`what` is gap, flush or hole")),
            };
            if !value.is_finite() || value.abs() > 1e5 {
                return Err(wrong("the part is not there: check `at` and `toward`"));
            }
            let start = t + each * i as f64;
            if let Some((tool, _)) = gauge {
                // Over the point, down on it (into a gap, not into its block), and up again.
                let over = Vec3::Z * 45.0;
                let at = if what == "gap" { at + toward.and_then(Vec3::normalized).unwrap_or_default() * (0.4 * value).min(1.0) } else { at };
                let tip = self.tool(v, "gauge")?.map_or(at, |g| g.1);
                self.send(tool, at + over - tip, start, each * 0.4);
                self.send(tool, -over, start + each * 0.4, each * 0.15);
                self.send(tool, over, start + each * 0.85, each * 0.15);
            }
            points.push(CheckPoint { name, what: what.to_string(), at, value, low, high, when: start + each * 0.6 });
        }
        let to = t + each * points.len() as f64;
        let mut end = to;
        if let (Some((tool, _)), Some(home)) = (gauge, home) {
            let tip = self.tool(v, "gauge")?.map_or(home, |g| g.1);
            self.send(tool, home - tip, end, 0.6);
            end += 0.6;
        }
        self.works.push(Work { part, from: t, to, kind: WorkKind::Check { points }, solid: true });
        Ok((end, format!("Check {}", self.name(part))))
    }

    /// Air let into a cylinder while its rod is moved.
    fn air(&mut self, part: u64, v: &Value, t: f64) -> Result<(f64, String)> {
        let mut c = v.get("cylinder").cloned().unwrap_or_default();
        c["rod"] = json!(occurrence_id(&self.at, c.get("rod"), CMD)?);
        let cylinder: Cylinder = serde_json::from_value(c).map_err(|e| bad(CMD, format!("`cylinder`: {e}")))?;
        let size = |x: f64, most: f64| x.is_finite() && (0.0..=most).contains(&x);
        let place = |p: Vec3| p.is_finite() && p.len() < 1e6;
        let fine = size(cylinder.bore, 1000.0)
            && size(cylinder.shaft, cylinder.bore)
            && [cylinder.piston, cylinder.stroke, cylinder.room].iter().all(|x| size(*x, 1e5))
            && size(cylinder.mpa, 100.0)
            && [cylinder.at, cylinder.ports[0], cylinder.ports[1]].into_iter().all(place)
            && (cylinder.axis.len() - 1.0).abs() < 1e-3
            && cylinder.spring.as_ref().is_none_or(|s| size(s.rate, 1e6) && size(s.free, 1e5) && size(s.solid, s.free));
        if !fine {
            return Err(bad(CMD, "`cylinder` has a size that can't be"));
        }
        let out = v.get("out").and_then(Value::as_bool).unwrap_or(true);
        let time = seconds(v.get("time"), "time")?.unwrap_or(1.0).max(1.0 / RATE);
        self.works.push(Work { part, from: t, to: t + time, kind: WorkKind::Air { cylinder: Box::new(cylinder), out }, solid: true });
        Ok((t + time, format!("{} {}", self.name(part), if out { "out" } else { "in" })))
    }

    /// A part formed, filled, bent or cut during the step.
    fn work(&mut self, key: &str, part: u64, v: &Value, t: f64) -> Result<(f64, String)> {
        let back = mat_inverse(&self.now(part)).ok_or_else(|| bad(CMD, "the part's placement"))?;
        let given = |k: &str| match v.get(k) {
            None | Some(Value::Null) => Ok(None),
            Some(x) => vec3(x).filter(|x| x.len() < 1e6).map(Some).ok_or_else(|| bad(CMD, format!("`{k}` must be [x, y, z]"))),
        };
        let material = |d: &str| str_(v, "material").unwrap_or(d).to_string();
        let kind = if key == "form" {
            let way = given("punch")?.map(|w| solidcraft_doc::apply_vector(&back, w));
            let start = self.works.iter().rev().find(|w| w.part == part).map_or(0.0, |w| if let WorkKind::Form { depth, .. } = w.kind { depth } else { 0.0 });
            let depth = match v.get("depth") {
                None | Some(Value::Null) => 1.0,
                Some(x) => x.as_f64().filter(|x| *x > 0.0 && *x <= 1.0).ok_or_else(|| bad(CMD, "`depth` is how far it is drawn: over 0, up to 1"))?,
            };
            WorkKind::Form { way, material: material("spcc"), start, depth, tools: v.get("tools").and_then(Value::as_bool).unwrap_or(false) }
        } else if key == "bend" || key == "cut" {
            let (up, back) = (solidcraft_doc::apply_vector(&back, Vec3::Z), solidcraft_doc::apply_vector(&back, Vec3::Y));
            if key == "cut" {
                let station = match str_(v, "station").unwrap_or("blank") {
                    "pierce" => 0,
                    "blank" => 1,
                    _ => return Err(bad(CMD, "`station` is pierce or blank")),
                };
                WorkKind::Cut { material: material("spcc"), station, up, back }
            } else {
                let done = self.works.iter().filter(|w| w.part == part && matches!(w.kind, WorkKind::Bend { .. })).count();
                let nth = match v.get("nth") {
                    None | Some(Value::Null) => done,
                    Some(x) => x.as_u64().and_then(|x| (x as usize).checked_sub(1)).ok_or_else(|| bad(CMD, "`nth` counts the bends from 1"))?,
                };
                WorkKind::Bend { material: material("spcc"), nth, up, back }
            }
        } else {
            WorkKind::Fill { gate: given("gate")?.map(|g| solidcraft_doc::apply_point(&back, g)), material: material("pp") }
        };
        // Worked out now, so a part it can't be done to is refused here and not while it plays.
        let made = crate::cmd::sim_work::made(&self.at, part, &kind).map_err(|e| bad(CMD, e))?;
        match (&*made, &kind) {
            (What::Bend(b), WorkKind::Bend { nth, .. }) if *nth >= b.bends.len() => {
                return Err(bad(CMD, format!("{} has only {} bends", self.name(part), b.bends.len())));
            }
            (What::Cut(c), WorkKind::Cut { station: 0, .. }) if !c.pierces() => return Err(bad(CMD, format!("{} has no holes to pierce", self.name(part)))),
            _ => {}
        }
        let (first, word) = match key {
            "form" => (1.5, "Form"),
            "bend" => (4.0, "Bend"),
            "cut" => (2.0, "Cut"),
            _ => (3.0, "Fill"),
        };
        let time = seconds(v.get("time"), "time")?.unwrap_or(first).max(1.0 / RATE);
        self.works.push(Work { part, from: t, to: t + time, kind, solid: v.get("solid").and_then(Value::as_bool).unwrap_or(false) });
        Ok((t + time, format!("{word} {}", self.name(part))))
    }

    fn show(&mut self, part: u64, t: f64, on: bool) {
        self.shows.entry(part).or_insert((!on, Vec::new())).1.push((t, on));
    }

    fn release(&mut self, part: u64, t: f64) -> bool {
        let Some((_, _, i)) = self.held.remove(&part) else { return false };
        let end = self.now(part);
        if let Some(c) = self.carries.get_mut(i) {
            c.to = t;
            c.end = end;
        }
        true
    }

    fn drive(&mut self, j: &Value, v: &Value, t: f64) -> Result<(f64, String)> {
        let joint = joint_id(&self.at, Some(j), CMD)?;
        let index = v.get("index").and_then(Value::as_u64).unwrap_or(0) as usize;
        let j = self.at.doc.assembly.joints.iter().find(|x| x.id == joint).cloned().ok_or_else(|| bad(CMD, "joint"))?;
        if index >= j.kind.dofs().len() {
            return Err(bad(CMD, format!("`{}` has no moving value {index}", j.name)));
        }
        let to = value(&self.at, v.get("to").ok_or_else(|| bad(CMD, "a move needs `to`"))?, j.kind.is_angle(index), CMD)?;
        let time = seconds(v.get("time"), "time")?.unwrap_or(1.0).max(1.0 / RATE);
        let mut q = j.values.clone();
        q.resize(q.len().max(index + 1), 0.0);
        self.key(&j, index, t, &[(t + time, to)])?;
        q[index] = to;
        let (r, _) = drive_with_contact(&mut self.at, &[(joint, q)], &[(joint, index)].into())?;
        if r["stopped_by_loop"].is_object() || r["stopped_by_contact"].is_object() {
            return Err(bad(CMD, format!("`{}` can't reach {}: something stops it on the way", j.name, v["to"])));
        }
        self.follow();
        let shown = if j.kind.is_angle(index) { format!("{:.0}°", to.to_degrees()) } else { format!("{to:.0} mm") };
        Ok((t + time, format!("{} → {shown}", j.name)))
    }

    /// Joint `j`'s value `index` holds until `t`, then goes through `pts` (seconds, value).
    fn key(&mut self, j: &joints::Joint, index: usize, t: f64, pts: &[(f64, f64)]) -> Result<()> {
        let from = j.values.get(index).copied().unwrap_or(0.0);
        let list = match self.keys.iter_mut().position(|k| k.0 == (j.id, index)) {
            Some(i) => self.keys.get_mut(i),
            None => {
                self.keys.push(((j.id, index), vec![(0.0, from)]));
                self.keys.last_mut()
            }
        };
        let list = &mut list.ok_or_else(|| bad(CMD, "keys"))?.1;
        if list.last().is_some_and(|p| t < p.0 - 1e-9) {
            return Err(bad(CMD, format!("`{}` is moved twice at the same time", j.name)));
        }
        let held = list.last().map_or(from, |p| p.1);
        list.push((t, held));
        list.extend_from_slice(pts);
        Ok(())
    }

    /// The top middle of a part where it is now.
    fn top_of(&self, part: u64) -> Result<Vec3> {
        let pose = self.now(part);
        let mut b: Option<solidcraft_geom::Aabb3> = None;
        for m in part_meshes(&self.at, part) {
            for p in &m.positions {
                let p = solidcraft_doc::apply_point(&pose, *p);
                b = Some(b.map_or(solidcraft_geom::Aabb3 { min: p, max: p }, |b| solidcraft_geom::Aabb3 { min: b.min.min(p), max: b.max.max(p) }));
            }
        }
        let b = b.ok_or_else(|| bad(CMD, format!("`{}` has no body", self.name(part))))?;
        Ok(Vec3::new(b.center().x, b.center().y, b.max.z))
    }

    /// A robot's hand goes to a point, its tool pointing as asked: every joint of the arm at once
    /// (the quick way), or straight there.
    fn reach(&mut self, hand: &Value, v: &Value, t: f64) -> Result<(f64, String)> {
        let hand = occurrence_id(&self.at, Some(hand), CMD)?;
        let given = |k: &str| match v.get(k) {
            None | Some(Value::Null) => Ok(None),
            Some(x) => vec3(x).filter(|p| p.len() < 1e6).map(Some).ok_or_else(|| bad(CMD, format!("`{k}` must be [x, y, z]"))),
        };
        let number = |x: Option<&Value>, k: &str| match x {
            None | Some(Value::Null) => Ok(0.0),
            Some(x) => x.as_f64().filter(|x| x.abs() < 1e5).ok_or_else(|| bad(CMD, format!("`{k}` must be a number"))),
        };
        let tip = match given("tip")? {
            Some(p) => p,
            None => arm::tip(&self.at, hand).ok_or_else(|| bad(CMD, "give the tool's `tip`: this hand has no fingers to work it out from"))?,
        };
        let to = v.get("to").ok_or_else(|| bad(CMD, "a reach needs `to`"))?;
        let mut words = String::new();
        let mut goal = if to.is_object() {
            let part = self.parts(to.get("over").ok_or_else(|| bad(CMD, "`to` is [x, y, z] or {over: part}"))?)?[0];
            words = format!(" over {}", self.name(part));
            self.top_of(part)? + Vec3::Z * number(to.get("up"), "up")?
        } else {
            vec3(to).filter(|p| p.len() < 1e6).ok_or_else(|| bad(CMD, "`to` must be [x, y, z] or {over: part}"))?
        };
        goal.z += number(v.get("up"), "up")?;
        let pointing = given("pointing")?.map_or(Some(-Vec3::Z), Vec3::normalized).ok_or_else(|| bad(CMD, "`pointing` must be a direction"))?;
        let turn = number(v.get("turn"), "turn")?.to_radians();
        let time = seconds(v.get("time"), "time")?.unwrap_or(1.0).max(1.0 / RATE);
        let line = v.get("line").and_then(Value::as_bool).unwrap_or(false);
        let chain = arm::chain(&self.at, hand);
        let before: Vec<joints::Joint> = chain.iter().filter_map(|id| self.at.doc.assembly.joints.iter().find(|j| j.id == *id)).cloned().collect();
        let start = solidcraft_doc::apply_point(&joints::occurrence_world(&self.at.doc, hand), tip);
        // Speeding up and slowing down evenly.
        let ease = |x: f64| x * x * (3.0 - 2.0 * x);
        let n = if line { (start.dist(goal) / 15.0).ceil().clamp(4.0, 40.0) } else { 8.0 } as usize;
        let mut path: Vec<Vec<f64>> = Vec::new();
        let target = arm::Target { hand, tip, pointing, turn };
        let last = |b: &Build| -> Vec<f64> {
            chain
                .iter()
                .map(|id| b.at.doc.assembly.joints.iter().find(|j| j.id == *id).and_then(|j| j.values.first().copied()).unwrap_or(0.0))
                .collect()
        };
        if line {
            for k in 1..=n {
                let p = start + (goal - start) * ease(k as f64 / n as f64);
                let turn = if k == 1 { turn } else { 0.0 };
                arm::go(&mut self.at, &chain, &arm::Target { turn, ..target }, p, false)?;
                path.push(last(self));
            }
        } else {
            arm::go(&mut self.at, &chain, &target, goal, true)?;
            let end = last(self);
            for k in 1..=n {
                let x = ease(k as f64 / n as f64);
                path.push(before.iter().zip(&end).map(|(j, e)| j.values.first().map_or(*e, |a| a + (e - a) * x)).collect());
            }
        }
        for (i, j) in before.iter().enumerate() {
            let pts: Vec<(f64, f64)> =
                path.iter().enumerate().filter_map(|(k, q)| Some((t + time * (k + 1) as f64 / n as f64, *q.get(i)?))).collect();
            self.key(j, 0, t, &pts)?;
        }
        self.follow();
        if words.is_empty() {
            words = format!(" to {:.0}, {:.0}, {:.0}", goal.x, goal.y, goal.z);
        }
        Ok((t + time, format!("Robot{words}")))
    }

    /// Round a curved conveyor.
    fn convey_round(&mut self, parts: &[u64], v: &Value, t: f64) -> Result<(f64, String)> {
        let c = v.get("round").and_then(Value::as_array).filter(|c| c.len() >= 2);
        let xy = |i: usize| c.and_then(|c| c.get(i)).and_then(Value::as_f64).filter(|x| x.abs() < 1e6);
        let (Some(x), Some(y)) = (xy(0), xy(1)) else { return Err(bad(CMD, "`round` must be [x, y], the middle of the curve")) };
        let center = Vec3::new(x, y, 0.0);
        let angle = v
            .get("angle")
            .and_then(Value::as_f64)
            .filter(|a| a.abs() > 1e-6 && a.abs() <= 3600.0)
            .ok_or_else(|| bad(CMD, "`angle` must be the degrees to turn"))?
            .to_radians();
        let first = *parts.first().ok_or_else(|| bad(CMD, "name the parts"))?;
        let at = self.top_of(first)?;
        let way = Vec3::new(at.x - x, at.y - y, 0.0).len() * angle.abs();
        let speed = v.get("speed").and_then(Value::as_f64).filter(|x| *x > 0.0 && *x <= MAX_CONVEY).unwrap_or(200.0);
        let time = seconds(v.get("time"), "time")?.unwrap_or(way / speed).max(1.0 / RATE);
        for p in parts {
            let start = self.now(*p);
            let end = turned(&start, center, angle);
            self.carries.push(Carry { part: *p, from: t, to: t + time, start, end, by: CarryBy::Turn { center, angle } });
            self.pose.insert(*p, end);
        }
        self.follow();
        Ok((t + time, format!("Convey {} round", self.name(first))))
    }

    fn convey(&mut self, parts: &[u64], v: &Value, t: f64) -> Result<(f64, String)> {
        if let Some(p) = parts.iter().find(|p| self.held.contains_key(p)) {
            return Err(bad(CMD, format!("`{}` is still held: release it first", self.name(*p))));
        }
        if v.get("round").is_some_and(|x| !x.is_null()) {
            return self.convey_round(parts, v, t);
        }
        let along = v.get("along").and_then(vec3).and_then(|d| d.normalized()).ok_or_else(|| bad(CMD, "`along` must be a direction [x, y, z]"))?;
        let positive = |k: &str| match v.get(k) {
            None | Some(Value::Null) => Ok(None),
            Some(x) => x
                .as_f64()
                .filter(|x| x.is_finite() && *x > 0.0 && *x <= MAX_CONVEY)
                .map(Some)
                .ok_or_else(|| bad(CMD, format!("`{k}` must be more than 0"))),
        };
        let mut until = String::new();
        let distance = match (positive("distance")?, v.get("until")) {
            (Some(d), _) => d,
            (None, Some(Value::Null) | None) => return Err(bad(CMD, "a conveyor step needs `distance`, or `until` a sensor")),
            (None, Some(x)) => {
                let x = find_sensor(&self.at, x)?;
                until = format!(" until {}", x.name);
                let lead = parts.iter().map(|p| (part_meshes(&self.at, *p), self.now(*p))).collect::<Vec<_>>();
                let hit = |d: f64| lead.iter().any(|(m, pose)| blocked(&x, m, &shifted(pose, along * d)));
                // Coarse to where the beam is first broken, then to a hundredth.
                let step = 2.0;
                let k = (0..(MAX_CONVEY / step) as usize)
                    .find(|k| hit(*k as f64 * step))
                    .ok_or_else(|| bad(CMD, format!("the parts never reach `{}` going that way", x.name)))?;
                let (mut lo, mut hi) = ((k as f64 - 1.0).max(0.0) * step, k as f64 * step);
                for _ in 0..12 {
                    let mid = 0.5 * (lo + hi);
                    if hit(mid) { hi = mid } else { lo = mid }
                }
                hi
            }
        };
        let time = match seconds(v.get("time"), "time")? {
            Some(x) => x,
            None => distance / positive("speed")?.unwrap_or(200.0),
        }
        .max(1.0 / RATE);
        for p in parts {
            let start = self.now(*p);
            let end = shifted(&start, along * distance);
            self.carries.push(Carry { part: *p, from: t, to: t + time, start, end, by: CarryBy::Travel(along * distance) });
            self.pose.insert(*p, end);
        }
        self.follow();
        Ok((t + time, format!("Convey {}{until}", self.name(parts[0]))))
    }
}

fn find_sensor(s: &Session, v: &Value) -> Result<SimSensor> {
    let key = v.as_str().map_or_else(|| v.to_string(), str::to_string);
    s.doc.assembly.sensors.iter().find(|x| x.name == key || x.id.to_string() == key).cloned().ok_or_else(|| bad(CMD, format!("no sensor `{key}`")))
}

fn program(s: &mut Session, p: &Value) -> Result<Value> {
    let list = p.get("steps").and_then(Value::as_array).filter(|l| !l.is_empty()).ok_or_else(|| bad(CMD, "`steps` must list the steps in order"))?;
    let rate = match p.get("rate") {
        None | Some(Value::Null) => RATE,
        Some(v) => v.as_f64().filter(|x| (1.0..=100.0).contains(x)).ok_or_else(|| bad(CMD, "`rate` must be 1…100 steps per second"))?,
    };
    let existing = if p.get("study").is_some_and(|v| !v.is_null()) { Some(study_index(s, p, CMD)?) } else { None };
    let mut at = s.scratch();
    at.pending_moves.clear();
    let mut b = Build {
        at,
        keys: Vec::new(),
        carries: Vec::new(),
        held: BTreeMap::new(),
        pose: BTreeMap::new(),
        shows: BTreeMap::new(),
        marks: Vec::new(),
        works: Vec::new(),
        count: 0,
    };
    let mut t = 0.0;
    for (i, v) in list.iter().enumerate() {
        let (end, words) = b.step(v, t, 0).map_err(|e| match e {
            crate::EngineError::BadParams { msg, .. } => bad(CMD, format!("step {}: {msg}", i + 1)),
            e => e,
        })?;
        if end > MAX_SECONDS {
            return Err(bad(CMD, "the program is longer than an hour"));
        }
        let name = str_(v, "name").filter(|n| !n.trim().is_empty()).map_or(words, |n| n.chars().take(200).collect());
        b.marks.push(StudyMark { name, from: t, to: end });
        t = end;
    }
    let total = t.max(1.0 / rate);
    // Parts still held at the end stay held.
    for part in b.held.keys().copied().collect::<Vec<_>>() {
        b.release(part, total);
    }
    let steps = (total * rate).ceil().clamp(1.0, 100_000.0);
    let mut study = MotionStudy {
        steps: steps as u32,
        rate,
        keys: b
            .keys
            .iter()
            .map(|((joint, index), pts)| StudyKey { joint: *joint, index: *index, points: pts.iter().map(|(x, v)| (x * rate, *v)).collect() })
            .collect(),
        carries: b.carries.iter().map(|c| Carry { from: c.from * rate, to: c.to * rate, ..c.clone() }).collect(),
        shown: b
            .shows
            .iter()
            .map(|(o, (first, changes))| {
                let (mut ranges, mut since) = (Vec::new(), first.then_some(0.0));
                for (x, on) in changes {
                    match (since, on) {
                        (Some(a), false) => {
                            ranges.push((a, x * rate));
                            since = None;
                        }
                        (None, true) => since = Some(x * rate),
                        _ => {}
                    }
                }
                ranges.extend(since.map(|a| (a, steps + 1.0)));
                Shown { occurrence: *o, ranges }
            })
            .collect(),
        marks: b.marks.iter().map(|m| StudyMark { from: m.from * rate, to: m.to * rate, ..m.clone() }).collect(),
        works: b
            .works
            .iter()
            .map(|w| {
                let mut w = Work { from: w.from * rate, to: w.to * rate, ..w.clone() };
                if let WorkKind::Check { points } = &mut w.kind {
                    points.iter_mut().for_each(|p| p.when *= rate);
                }
                w
            })
            .collect(),
        program: serde_json::to_string(list).unwrap_or_default(),
        ..Default::default()
    };
    // The sensors' lamps light while a part is in their beam.
    for (x, on) in sensed(s, &study)? {
        if let Some(lamp) = x.lamp.filter(|l| s.doc.occurrences.iter().any(|o| o.id == *l)) {
            study.shown.push(Shown { occurrence: lamp, ranges: on });
        }
    }
    let id = next_id(s, CMD)?;
    let count = s.doc.assembly.studies.len();
    if existing.is_none() && count >= super::MAX_ITEMS {
        return Err(bad(CMD, "too many motion studies"));
    }
    let given = str_(p, "name").filter(|n| !n.trim().is_empty()).map(str::to_string);
    let studies = &mut s.doc_mut().assembly.studies;
    match existing.and_then(|i| studies.get_mut(i)) {
        Some(old) => {
            study.id = old.id;
            study.name = given.unwrap_or_else(|| old.name.clone());
            *old = study.clone();
        }
        None => {
            study.id = id;
            study.name = given.unwrap_or_else(|| format!("Simulation{}", count + 1));
            studies.push(study.clone());
        }
    }
    Ok(json!({"study": study.id, "name": study.name, "steps": study.steps, "seconds": total,
        "marks": b.marks.iter().map(|m| json!({"name": m.name, "from": m.from, "to": m.to})).collect::<Vec<_>>()}))
}

/// When each sensor is on as study `m` plays: ranges of steps.
fn sensed(s: &Session, m: &MotionStudy) -> Result<Vec<(SimSensor, Vec<(f64, f64)>)>> {
    let sensors = &s.doc.assembly.sensors;
    if sensors.is_empty() || m.carries.is_empty() {
        return Ok(sensors.iter().map(|x| (x.clone(), Vec::new())).collect());
    }
    let mut parts: Vec<u64> = m.carries.iter().map(|c| c.part).collect();
    parts.sort_unstable();
    parts.dedup();
    let meshes: Vec<(u64, Vec<Mesh>)> = parts.iter().map(|p| (*p, part_meshes(s, *p))).collect();
    let mut out: Vec<(SimSensor, Vec<(f64, f64)>)> = sensors.iter().map(|x| (x.clone(), Vec::new())).collect();
    let mut t = s.scratch();
    t.pending_moves.clear();
    let given = keyed(m);
    let n = (m.steps as usize).min(5000);
    for k in 0..=n {
        let step = f64::from(m.steps) * k as f64 / n.max(1) as f64;
        // Joints are only solved while something is held.
        if m.carries.iter().any(|c| matches!(c.by, CarryBy::Holder { .. }) && step >= c.from && step <= c.to) {
            let want = values_at(&t, m, step);
            drive_with_contact(&mut t, &want, &given)?;
        }
        place_carried(&mut t, m, step);
        let next = f64::from(m.steps) * (k + 1) as f64 / n.max(1) as f64;
        for (x, on) in &mut out {
            let hit = meshes
                .iter()
                .any(|(p, ms)| is_shown(m, *p, step) && t.doc.occurrences.iter().find(|o| o.id == *p).is_some_and(|o| blocked(x, ms, &o.transform)));
            if hit {
                match on.last_mut().filter(|r| (r.1 - step).abs() < 1e-6) {
                    Some(r) => r.1 = next,
                    None => on.push((step, next)),
                }
            }
        }
    }
    Ok(out)
}

fn sensor(s: &mut Session, p: &Value) -> Result<Value> {
    let depth = s.undo.len();
    let r = sensor_steps(s, p);
    s.undo.truncate(depth);
    r
}

fn sensor_steps(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sim.sensor";
    let at = p.get("at").and_then(vec3).ok_or_else(|| bad(cmd, "`at` must be a point [x, y, z]"))?;
    let d = p.get("direction").and_then(vec3).and_then(|d| d.normalized()).ok_or_else(|| bad(cmd, "`direction` must be [x, y, z]"))?;
    let range = match p.get("range") {
        None | Some(Value::Null) => 200.0,
        Some(v) => v.as_f64().filter(|x| *x >= 5.0 && *x <= 10_000.0).ok_or_else(|| bad(cmd, "`range` must be 5…10000 mm"))?,
    };
    if s.doc.assembly.sensors.len() >= 100 {
        return Err(bad(cmd, "too many sensors"));
    }
    let id = s.doc.assembly.sensors.iter().map(|x| x.id).max().unwrap_or(0) + 1;
    let name = str_(p, "name").filter(|n| !n.trim().is_empty()).map_or_else(|| format!("S{id}"), str::to_string);
    if s.doc.assembly.sensors.iter().any(|x| x.name == name) {
        return Err(bad(cmd, format!("there is a sensor `{name}` already")));
    }
    let up = if d.z.abs() < 0.9 { Vec3::Z } else { Vec3::X };
    let pt = |v: Vec3| json!([v.x, v.y, v.z]);
    use crate::cmd::sim_kit::{Part, make};
    make(
        s,
        &format!("{name} Sensor"),
        &[
            Part::rod(at - d * 26.0, d, 18.0, 24.0, "#f2b51d"),
            Part::rod(at - d * 2.0, d, 12.0, 2.0, "#20242a"),
            Part::rod(at, d, 0.8, range, "#ff2a2a"),
        ],
    )?;
    make(s, &format!("{name} Lamp"), &[Part::rod(at - d * 16.0 + up * 8.0, up, 9.0, 7.0, "#19e35a")])?;
    let lamp = s.doc.find_component(&format!("{name} Lamp")).and_then(|c| s.doc.occurrence_of(c)).map(|o| o.id);
    s.doc_mut().assembly.sensors.push(SimSensor { id, name: name.clone(), at, direction: d, range, lamp });
    Ok(json!({"sensor": id, "name": name, "at": pt(at)}))
}

fn live_signals(s: &mut Session, p: &Value) -> Result<Value> {
    let l = live::Live::new(s)?;
    let first = |k: &str, d: u16| match p.get(k) {
        None | Some(Value::Null) => Ok(d),
        Some(v) => v.as_u64().and_then(|x| u16::try_from(x).ok()).ok_or_else(|| bad("sim.live", format!("`{k}` must be 0 to 65535"))),
    };
    let d = crate::modbus::Map::default();
    let map = crate::modbus::Map {
        unit: d.unit,
        out_bits: first("out_bits", d.out_bits)?,
        out_words: first("out_words", d.out_words)?,
        in_bits: first("in_bits", d.in_bits)?,
        in_words: first("in_words", d.in_words)?,
    };
    let row = |(name, word, address): (String, bool, u32)| json!({"name": name, "kind": if word { "register" } else { "coil" }, "address": address});
    let (outputs, inputs) = l.addresses(&map);
    let mut outputs: Vec<Value> = outputs.into_iter().map(row).collect();
    for (o, v) in l.outputs.iter().zip(&mut outputs) {
        if let live::Act::Robot(i) = o.act {
            v["points"] = l.points(i).iter().map(|(n, p)| json!({"name": n, "at": [p.x, p.y, p.z]})).collect();
        }
    }
    Ok(json!({"outputs": outputs, "inputs": inputs.into_iter().map(row).collect::<Vec<_>>()}))
}

fn sensors(s: &mut Session, _p: &Value) -> Result<Value> {
    Ok(json!({"sensors": s.doc.assembly.sensors}))
}

fn report(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sim.report";
    let m = s.doc.assembly.studies.get(study_index(s, p, cmd)?).cloned().ok_or_else(|| bad(cmd, "study"))?;
    let rate = if m.rate > 0.0 { m.rate } else { RATE };
    let secs = |x: f64| (x / rate * 1000.0).round() / 1000.0;
    let total = secs(f64::from(m.steps));
    let step_name = |x: f64| m.marks.iter().enumerate().find(|(_, k)| x >= k.from - 1e-9 && x < k.to).map(|(i, k)| format!("{}. {}", i + 1, k.name));
    let sensors: Vec<Value> = sensed(s, &m)?
        .iter()
        .map(|(x, on)| json!({"name": x.name, "on": on.iter().map(|(a, b)| json!([secs(*a), secs(b.min(f64::from(m.steps)))])).collect::<Vec<_>>()}))
        .collect();
    let mut out = json!({
        "study": m.id, "name": m.name, "seconds": total,
        "parts_per_hour": if total > 0.0 { (3600.0 / total * 10.0).round() / 10.0 } else { 0.0 },
        "steps": m.marks.iter().map(|k| json!({"name": k.name, "from": secs(k.from), "to": secs(k.to), "seconds": secs(k.to - k.from)})).collect::<Vec<_>>(),
        "sensors": sensors,
    });
    if p.get("collisions").and_then(Value::as_bool).unwrap_or(true) {
        let hidden: Vec<u64> = s
            .doc
            .occurrences
            .iter()
            // A sensor is light and a lamp.
            .filter(|o| s.doc.assembly.sensors.iter().any(|x| [" Sensor:", " Lamp:"].iter().any(|k| o.name.starts_with(&format!("{}{k}", x.name)))))
            .map(|o| o.id)
            .collect();
        // Only pairs that move against each other, and not two parts a joint joins (a rod in its
        // guide): those slide on each other by design.
        // Nor a part against what holds it.
        let held = m.carries.iter().filter_map(|c| match c.by {
            CarryBy::Holder { occurrence, .. } => Some((c.part, occurrence)),
            CarryBy::Travel(_) | CarryBy::Turn { .. } => None,
        });
        let joined: Vec<(u64, u64)> = s.doc.assembly.joints.iter().map(|j| (j.a.occurrence, j.b.occurrence)).chain(held).collect();
        let groups = moving_groups(s, &m)?;
        let group = |o: u64| groups.iter().find(|g| g.0 == o).map(|g| g.1);
        let all: Vec<u64> = s.doc.occurrences.iter().map(|o| o.id).filter(|o| !hidden.contains(o)).collect();
        let mut samples = (m.steps as usize + 1).clamp(2, 100);
        let r = loop {
            let mut pairs = super::contact_sweep::ContactGeometry::of_sets(s, &[all.clone()])?;
            pairs.keep_pairs(|x, y| group(x) != group(y) && !joined.contains(&(x, y)) && !joined.contains(&(y, x)));
            let r = analysis::interference_of(s, &m, samples, pairs, false, BUDGET)?;
            // Fewer looks along the way when the machine is too detailed for the check's budget.
            if r["truncated"] != json!(true) || samples <= 25 {
                break r;
            }
            samples /= 2;
        };
        out["samples"] = json!(samples);
        // Parts that rest on each other or are gripped touch by a hair (and round ones are
        // checked by their facets): only deeper counts.
        let hits: Vec<Value> = r["collisions"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|c| c["depth_mm"].as_f64().unwrap_or(0.0) > TOUCH)
            // Drawn into each other from the start (a screw in its thread, a pressed-in pin): only
            // going deeper is a collision.
            .filter(|c| {
                let start = c["start_mm"].as_f64().unwrap_or(0.0);
                start <= TOUCH || c["depth_mm"].as_f64().unwrap_or(0.0) > start + 2.0 * TOUCH
            })
            .map(|c| {
                let at = c["first_step"].as_f64().unwrap_or(0.0);
                json!({"a": c["a"], "b": c["b"], "from": secs(at), "to": secs(c["last_step"].as_f64().unwrap_or(at)),
                    "depth_mm": c["depth_mm"], "step": step_name(at)})
            })
            .collect();
        out["clear"] = json!(hits.is_empty() && r["truncated"] != json!(true));
        out["collisions"] = json!(hits);
        out["truncated"] = r["truncated"].clone();
    }
    Ok(out)
}

/// The occurrences by what they move with over the whole study: (occurrence, group). Two in one
/// group never move against each other.
fn moving_groups(s: &Session, m: &MotionStudy) -> Result<Vec<(u64, usize)>> {
    let mut t = s.scratch();
    t.pending_moves.clear();
    let given = keyed(m);
    let mut tracks: Vec<(u64, Vec<f64>)> = s.doc.occurrences.iter().map(|o| (o.id, Vec::new())).collect();
    let mut steps: Vec<f64> = m.marks.iter().flat_map(|k| [k.from, 0.5 * (k.from + k.to), k.to]).collect();
    steps.extend([0.0, f64::from(m.steps)]);
    steps.sort_by(f64::total_cmp);
    steps.dedup();
    let origin: Vec<Mat> = s.doc.occurrences.iter().map(|o| joints::occurrence_world(&s.doc, o.id)).collect();
    for step in steps {
        let want = values_at(&t, m, step);
        drive_with_contact(&mut t, &want, &given)?;
        place_carried(&mut t, m, step);
        for ((id, track), from) in tracks.iter_mut().zip(&origin) {
            let now = joints::occurrence_world(&t.doc, *id);
            let moved = mat_inverse(from).map_or(now, |inv| mat_mul(&now, &inv));
            track.extend(moved.iter().flatten());
        }
    }
    let mut kinds: Vec<Vec<f64>> = Vec::new();
    Ok(tracks
        .into_iter()
        .map(|(id, track)| {
            let same = |k: &Vec<f64>| k.iter().zip(&track).all(|(a, b)| (a - b).abs() < 1e-6);
            let g = kinds.iter().position(same).unwrap_or_else(|| {
                kinds.push(track.clone());
                kinds.len() - 1
            });
            (id, g)
        })
        .collect())
}
