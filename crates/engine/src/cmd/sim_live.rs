//! A live simulation: instead of a program of steps, every actuator follows its own switch, as a
//! machine does under a PLC. The switches are set by hand in the SIM panel or read from a PLC over
//! Modbus TCP ([`crate::modbus`]); the sensors and end switches go back to it.
//!
//! What moves: conveyors take along the parts standing on them (a part stops behind the one in
//! front), slides and hinges go between their two ends, grippers take the part between their
//! fingers, robots go to numbered points, and a feeder puts parts back at the start.

use std::collections::BTreeMap;

use solidcraft_doc::motion::{SimConveyor, SimSensor};
use solidcraft_doc::{Mat, apply_point, apply_vector, joints, mat_inverse, mat_mul};
use solidcraft_geom::{Mesh, Vec3};

use super::{arm, blocked, part_meshes, shifted, turned};
use crate::cmd::motion::drive_with_contact;
use crate::{Result, Session};

/// How far off a surface (mm) still counts as standing on it.
const ON: f64 = 4.0;
/// How far from between the fingers (mm) a part's top may be to be taken.
const GRAB: f64 = 18.0;
/// Speeds: slides mm/s, hinges rad/s, and the seconds a robot takes from point to point.
const SLIDE: f64 = 400.0;
const HINGE: f64 = 1.6;
const MOVE: f64 = 0.9;
const MAX_POINTS: usize = 60;

/// What a switch works.
#[derive(Clone, Debug, PartialEq)]
pub enum Act {
    Conveyor(usize),
    /// A joint between its two ends: off is the first.
    Joint {
        joint: u64,
        ends: [f64; 2],
        speed: f64,
    },
    Grip {
        joint: u64,
        holder: u64,
        tip: Vec3,
        ends: [f64; 2],
    },
    /// Each time it goes on, a part that has gone comes back to where it started.
    Feed,
    /// A number: the robot's point.
    Robot(usize),
}

/// A signal from the PLC: a bit, or a number for a robot.
#[derive(Clone, Debug, PartialEq)]
pub struct Output {
    pub name: String,
    pub act: Act,
    pub value: u16,
}

impl Output {
    pub fn is_word(&self) -> bool {
        matches!(self.act, Act::Robot(_))
    }
}

#[derive(Clone, Debug, PartialEq)]
enum Sense {
    Sensor(usize),
    /// A joint standing at a value.
    End(u64, f64),
    Holding(u64),
    /// The point a robot stands at (0 on its way).
    RobotAt(usize),
}

/// A signal to the PLC.
#[derive(Clone, Debug, PartialEq)]
pub struct Input {
    pub name: String,
    what: Sense,
    pub value: u16,
}

impl Input {
    pub fn is_word(&self) -> bool {
        matches!(self.what, Sense::RobotAt(_))
    }
}

struct Robot {
    hand: u64,
    chain: Vec<u64>,
    tip: Vec3,
    points: Vec<(String, Vec3)>,
    at: u16,
    /// Under way: to which point, the joints' values from and to, the time gone.
    going: Option<(u16, Vec<f64>, Vec<f64>, f64)>,
}

struct Part {
    id: u64,
    start: Mat,
    meshes: Vec<Mesh>,
    /// In its own coordinates: the middle of its foot, the height, the radius round it.
    foot: Vec3,
    height: f64,
    radius: f64,
}

/// A signal: its name, whether it is a number (a register), its address.
pub type Address = (String, bool, u32);

/// A design running live.
pub struct Live {
    /// The copy that moves; the design itself stays as it is.
    pub s: Session,
    pub outputs: Vec<Output>,
    pub inputs: Vec<Input>,
    pub speed: f64,
    /// Worked by hand: a belt switches itself off when a part on it reaches a sensor.
    pub stop_at_sensors: bool,
    conveyors: Vec<SimConveyor>,
    sensors: Vec<SimSensor>,
    parts: Vec<Part>,
    robots: Vec<Robot>,
    pose: BTreeMap<u64, Mat>,
    /// Parts taken along: by what, how they stand in it, and whether they are gripped.
    held: BTreeMap<u64, (u64, Mat, bool)>,
    fed: bool,
    next_part: usize,
    /// What stopped a robot last.
    pub trouble: Option<String>,
}

impl Live {
    /// Everything in the design that can be switched, and every signal it gives back.
    pub fn new(from: &Session) -> Result<Live> {
        let mut s = from.scratch();
        s.pending_moves.clear();
        let doc = s.doc.clone();
        let asm = &doc.assembly;
        let bare = |n: &str| n.strip_suffix(":1").unwrap_or(n).to_string();
        let (mut outputs, mut inputs) = (Vec::new(), Vec::new());
        for (i, x) in asm.sensors.iter().enumerate() {
            inputs.push(Input { name: x.name.clone(), what: Sense::Sensor(i), value: 0 });
        }
        for (i, c) in asm.conveyors.iter().enumerate().filter(|(_, c)| c.occurrence == 0 || doc.occurrences.iter().any(|o| o.id == c.occurrence)) {
            outputs.push(Output { name: c.name.clone(), act: Act::Conveyor(i), value: 0 });
        }
        // Robots: a hand carried by five joints or more; their joints are not switched singly.
        let mut robots = Vec::new();
        let mut taken: Vec<u64> = Vec::new();
        for j in asm.joints.iter().filter(|j| j.name.ends_with(" J6")) {
            let hand = j.b.occurrence;
            let chain = arm::chain(&s, hand);
            let Some(tip) = arm::tip(&s, hand) else { continue };
            taken.extend(&chain);
            let points = reach_points(&s, hand, tip);
            let name = j.name.trim_end_matches(" J6").to_string();
            outputs.push(Output { name: format!("{name} point"), act: Act::Robot(robots.len()), value: 0 });
            inputs.push(Input { name: format!("{name} at point"), what: Sense::RobotAt(robots.len()), value: 0 });
            robots.push(Robot { hand, chain, tip, points, at: 0, going: None });
        }
        // Grippers: two slides on one holder, the second following the first.
        for l in &asm.links {
            let find = |id: u64| asm.joints.iter().find(|j| j.id == id && j.kind == joints::JointKind::Slider);
            let (Some(a), Some(b)) = (find(l.a), find(l.b)) else { continue };
            if a.a.occurrence != b.a.occurrence {
                continue;
            }
            taken.extend([a.id, b.id]);
            let (Some(tip), Some((lo, hi))) = (arm::tip(&s, a.a.occurrence), a.limits.first().copied().flatten()) else { continue };
            outputs.push(Output { name: a.name.clone(), act: Act::Grip { joint: a.id, holder: a.a.occurrence, tip, ends: [lo, hi] }, value: 0 });
            inputs.push(Input { name: format!("{} holds", a.name), what: Sense::Holding(a.a.occurrence), value: 0 });
        }
        taken.extend(asm.links.iter().map(|l| l.b));
        for j in asm.joints.iter().filter(|j| !j.suppressed && !taken.contains(&j.id)) {
            let turns = match j.kind {
                joints::JointKind::Slider => false,
                joints::JointKind::Revolute => true,
                _ => continue,
            };
            let Some((lo, hi)) = j.limits.first().copied().flatten().filter(|l| l.1 - l.0 > 1e-6 && l.0.is_finite() && l.1.is_finite()) else {
                continue;
            };
            outputs.push(Output {
                name: j.name.clone(),
                act: Act::Joint { joint: j.id, ends: [lo, hi], speed: if turns { HINGE } else { SLIDE } },
                value: 0,
            });
            inputs.push(Input { name: format!("{} back", j.name), what: Sense::End(j.id, lo), value: 0 });
            inputs.push(Input { name: format!("{} out", j.name), what: Sense::End(j.id, hi), value: 0 });
        }
        // The parts: what the design's programs carry, else what stands loose.
        let mut ids: Vec<u64> = Vec::new();
        for c in asm.studies.iter().flat_map(|m| &m.carries) {
            if !ids.contains(&c.part) {
                ids.push(c.part);
            }
        }
        if ids.is_empty() {
            let names = crate::cmd::sim_kit::loose_parts(&s, &serde_json::Value::Null, "sim.live").unwrap_or_default();
            ids = doc.occurrences.iter().filter(|o| names.iter().any(|n| n.0 == bare(&o.name))).map(|o| o.id).collect();
        }
        let parts: Vec<Part> = ids.iter().filter_map(|id| part(&s, *id)).collect();
        if !parts.is_empty() && !asm.conveyors.is_empty() {
            outputs.push(Output { name: "Feed a part".into(), act: Act::Feed, value: 0 });
        }
        let pose = parts.iter().map(|p| (p.id, p.start)).collect();
        let mut live = Live {
            s,
            outputs,
            inputs,
            speed: 120.0,
            stop_at_sensors: false,
            conveyors: asm.conveyors.clone(),
            sensors: asm.sensors.clone(),
            parts,
            robots,
            pose,
            held: BTreeMap::new(),
            fed: false,
            next_part: 0,
            trouble: None,
        };
        live.sense();
        Ok(live)
    }

    /// Each signal's name, whether it is a number, and its address in the PLC: outputs, inputs.
    pub fn addresses(&self, map: &crate::modbus::Map) -> (Vec<Address>, Vec<Address>) {
        fn number(list: impl Iterator<Item = (String, bool)>, bits: u16, words: u16) -> Vec<Address> {
            let (mut b, mut w) = (u32::from(bits), u32::from(words));
            list.map(|(name, word)| {
                let next = if word { &mut w } else { &mut b };
                *next += 1;
                (name, word, *next - 1)
            })
            .collect()
        }
        (
            number(self.outputs.iter().map(|o| (o.name.clone(), o.is_word())), map.out_bits, map.out_words),
            number(self.inputs.iter().map(|o| (o.name.clone(), o.is_word())), map.in_bits, map.in_words),
        )
    }

    /// The signals to the PLC as they are now.
    pub fn signals(&self) -> crate::modbus::Signals {
        crate::modbus::Signals {
            bits: self.inputs.iter().filter(|i| !i.is_word()).map(|i| i.value != 0).collect(),
            words: self.inputs.iter().filter(|i| i.is_word()).map(|i| i.value).collect(),
        }
    }

    /// Sets every switch as the PLC has it.
    pub fn command(&mut self, x: &crate::modbus::Signals) {
        for (o, on) in self.outputs.iter_mut().filter(|o| !o.is_word()).zip(&x.bits) {
            o.value = u16::from(*on);
        }
        for (o, v) in self.outputs.iter_mut().filter(|o| o.is_word()).zip(&x.words) {
            o.value = *v;
        }
    }

    /// A robot's numbered points, the first being 1.
    pub fn points(&self, robot: usize) -> Vec<(String, Vec3)> {
        self.robots.get(robot).map(|r| r.points.clone()).unwrap_or_default()
    }

    fn value(&self, joint: u64) -> f64 {
        self.s.doc.assembly.joints.iter().find(|j| j.id == joint).and_then(|j| j.values.first().copied()).unwrap_or(0.0)
    }

    fn world(&self, occurrence: u64) -> Mat {
        if occurrence == 0 { solidcraft_doc::IDENTITY } else { joints::occurrence_world(&self.s.doc, occurrence) }
    }

    /// Runs `dt` seconds on (at most a tenth at a time, so nothing jumps past a sensor).
    pub fn tick(&mut self, dt: f64) -> Result<()> {
        let mut left = if dt.is_finite() { dt.clamp(0.0, 1.0) } else { 0.0 };
        while left > 1e-9 {
            let d = left.min(0.05);
            self.once(d)?;
            left -= d;
        }
        Ok(())
    }

    fn once(&mut self, dt: f64) -> Result<()> {
        self.feed();
        self.convey(dt);
        // Every joint that has somewhere to go, together.
        let mut want: Vec<(u64, Vec<f64>)> = Vec::new();
        for o in &self.outputs {
            let (joint, ends, speed) = match &o.act {
                Act::Joint { joint, ends, speed } => (*joint, *ends, *speed),
                Act::Grip { joint, ends, .. } => (*joint, *ends, 60.0),
                _ => continue,
            };
            let (now, to) = (self.value(joint), if o.value != 0 { ends[1] } else { ends[0] });
            if (now - to).abs() > 1e-9 {
                want.push((joint, vec![now + (to - now).clamp(-speed * dt, speed * dt)]));
            }
        }
        for i in 0..self.robots.len() {
            want.extend(self.robot(i, dt)?);
        }
        // A gripper told to open lets go at once.
        let open: Vec<u64> = self
            .outputs
            .iter()
            .filter(|o| o.value == 0)
            .filter_map(|o| if let Act::Grip { holder, .. } = o.act { Some(holder) } else { None })
            .collect();
        let gone: Vec<u64> = self.held.iter().filter(|(_, h)| h.2 && open.contains(&h.0)).map(|(p, _)| *p).collect();
        for p in gone {
            self.held.remove(&p);
            self.rest_on(p);
        }
        if !want.is_empty() {
            let given = want.iter().map(|w| (w.0, 0)).collect();
            drive_with_contact(&mut self.s, &want, &given)?;
        }
        for _ in 0..2 {
            let moved: Vec<(u64, Mat)> = self.held.iter().map(|(p, (h, grip, _))| (*p, mat_mul(&self.world(*h), grip))).collect();
            self.pose.extend(moved);
        }
        self.grab();
        self.sense();
        let doc = self.s.doc_mut();
        for (id, m) in &self.pose {
            if let Some(o) = doc.occurrences.iter_mut().find(|o| o.id == *id) {
                o.transform = *m;
            }
        }
        self.s.revision += 1;
        Ok(())
    }

    fn foot(&self, p: &Part) -> Vec3 {
        self.pose.get(&p.id).map_or(p.foot, |m| apply_point(m, p.foot))
    }

    /// A part put back at the start each time the feeder is switched on.
    fn feed(&mut self) {
        let on = self.outputs.iter().any(|o| o.act == Act::Feed && o.value != 0);
        let rising = on && !self.fed;
        self.fed = on;
        if !rising {
            return;
        }
        for k in 0..self.parts.len() {
            let i = (self.next_part + k) % self.parts.len();
            let Some(p) = self.parts.get(i) else { continue };
            let start = apply_point(&p.start, p.foot);
            let gone = !self.held.contains_key(&p.id) && self.foot(p).dist(start) > 2.0 * p.radius;
            let free = self.parts.iter().filter(|q| q.id != p.id).all(|q| self.foot(q).dist(start) > p.radius + q.radius);
            if gone && free {
                self.pose.insert(p.id, p.start);
                self.next_part = i + 1;
                return;
            }
        }
    }

    fn convey(&mut self, dt: f64) {
        let on: Vec<SimConveyor> = self
            .outputs
            .iter()
            .filter(|o| o.value != 0)
            .filter_map(|o| if let Act::Conveyor(i) = o.act { self.conveyors.get(i).cloned() } else { None })
            .collect();
        for i in 0..self.parts.len() {
            let Some(p) = self.parts.get(i) else { continue };
            if self.held.contains_key(&p.id) {
                continue;
            }
            let foot = self.foot(p);
            let Some(now) = self.pose.get(&p.id).copied() else { continue };
            let Some(next) = on.iter().find_map(|c| along(c, &self.world(c.occurrence), foot, &now, self.speed * dt)) else { continue };
            // Behind another part it waits.
            let to = apply_point(&next, p.foot);
            let clear = self.parts.iter().filter(|q| q.id != p.id).all(|q| {
                let at = self.foot(q);
                (at.z - to.z).abs() > p.height.max(q.height) || at.dist(to) >= p.radius + q.radius || at.dist(to) >= at.dist(foot)
            });
            if clear {
                self.pose.insert(p.id, next);
            }
        }
    }

    /// A part let go stands on whatever moving thing is right under it, and goes with it.
    fn rest_on(&mut self, id: u64) {
        let Some(p) = self.parts.iter().find(|p| p.id == id) else { return };
        let Some(m) = self.pose.get(&id).copied() else { return };
        let from = apply_point(&m, p.foot) + Vec3::Z;
        let under = self.outputs.iter().filter_map(|o| if let Act::Joint { joint, .. } = o.act { Some(joint) } else { None }).find_map(|j| {
            let b = self.s.doc.assembly.joints.iter().find(|x| x.id == j)?.b.occurrence;
            let inv = mat_inverse(&self.world(b))?;
            let (o, d) = (apply_point(&inv, from), apply_vector(&inv, -Vec3::Z));
            part_meshes(&self.s, b).iter().any(|m| m.raycast(o, d).is_some_and(|(t, _)| t >= 0.0 && t <= ON)).then_some((b, inv))
        });
        if let Some((b, inv)) = under {
            self.held.insert(id, (b, mat_mul(&inv, &m), false));
        }
    }

    /// Closed grippers take the part between their fingers.
    fn grab(&mut self) {
        let grips: Vec<(u64, Vec3)> = self
            .outputs
            .iter()
            .filter(|o| o.value != 0)
            .filter_map(|o| match &o.act {
                Act::Grip { joint, holder, tip, ends } if (self.value(*joint) - ends[1]).abs() < 1e-6 => Some((*holder, *tip)),
                _ => None,
            })
            .collect();
        for (holder, tip) in grips {
            if self.held.values().any(|h| h.0 == holder && h.2) {
                continue;
            }
            let world = self.world(holder);
            let at = apply_point(&world, tip);
            let near = self
                .parts
                .iter()
                .filter(|p| self.held.get(&p.id).is_none_or(|h| !h.2))
                .map(|p| (p.id, (self.foot(p) + Vec3::Z * p.height).dist(at), p.radius))
                // A part stopped a little late is still between the fingers.
                .filter(|x| x.1 <= x.2.max(GRAB))
                .min_by(|a, b| a.1.total_cmp(&b.1));
            if let Some((id, ..)) = near
                && let (Some(inv), Some(m)) = (mat_inverse(&world), self.pose.get(&id))
            {
                self.held.insert(id, (holder, mat_mul(&inv, m), true));
            }
        }
    }

    /// Robot `i` on its way to the point it is told: its joints' next values.
    fn robot(&mut self, i: usize, dt: f64) -> Result<Vec<(u64, Vec<f64>)>> {
        let told = self.outputs.iter().find(|o| o.act == Act::Robot(i)).map_or(0, |o| o.value);
        let Some(r) = self.robots.get(i) else { return Ok(Vec::new()) };
        let goal = r.points.get(usize::from(told).wrapping_sub(1)).map(|p| p.1);
        let heading = r.going.as_ref().map_or(r.at, |g| g.0);
        if let Some(goal) = goal.filter(|_| told != heading) {
            let from: Vec<f64> = r.chain.iter().map(|j| self.value(*j)).collect();
            let mut t = self.s.scratch();
            let target = arm::Target { hand: r.hand, tip: r.tip, pointing: -Vec3::Z, turn: 0.0 };
            let chain = r.chain.clone();
            match arm::go(&mut t, &chain, &target, goal, true) {
                Ok(()) => {
                    let to = chain
                        .iter()
                        .map(|id| t.doc.assembly.joints.iter().find(|j| j.id == *id).and_then(|j| j.values.first().copied()).unwrap_or(0.0))
                        .collect();
                    if let Some(r) = self.robots.get_mut(i) {
                        (r.at, r.going) = (0, Some((told, from, to, 0.0)));
                    }
                    self.trouble = None;
                }
                Err(e) => self.trouble = Some(e.to_string()),
            }
        }
        let Some(r) = self.robots.get_mut(i) else { return Ok(Vec::new()) };
        let Some((point, from, to, gone)) = r.going.as_mut() else { return Ok(Vec::new()) };
        *gone += dt;
        let x = (*gone / MOVE).min(1.0);
        let e = x * x * (3.0 - 2.0 * x);
        let want = r.chain.iter().zip(from.iter().zip(to.iter())).map(|(j, (a, b))| (*j, vec![a + (b - a) * e])).collect();
        if x >= 1.0 {
            r.at = *point;
            r.going = None;
        }
        Ok(want)
    }

    fn sense(&mut self) {
        let lit: Vec<bool> =
            self.sensors.iter().map(|x| self.parts.iter().any(|p| self.pose.get(&p.id).is_some_and(|m| blocked(x, &p.meshes, m)))).collect();
        if self.stop_at_sensors {
            let was = |k: usize| self.inputs.iter().any(|i| i.what == Sense::Sensor(k) && i.value != 0);
            let reached: Vec<Vec3> = self
                .sensors
                .iter()
                .enumerate()
                .filter(|(k, _)| lit.get(*k) == Some(&true) && !was(*k))
                .flat_map(|(_, x)| self.parts.iter().filter(|p| self.pose.get(&p.id).is_some_and(|m| blocked(x, &p.meshes, m))))
                .map(|p| self.foot(p))
                .collect();
            let off: Vec<usize> = (0..self.conveyors.len())
                .filter(|i| {
                    self.conveyors.get(*i).is_some_and(|c| {
                        let w = self.world(c.occurrence);
                        reached.iter().any(|f| along(c, &w, *f, &solidcraft_doc::IDENTITY, 0.0).is_some())
                    })
                })
                .collect();
            for o in &mut self.outputs {
                if let Act::Conveyor(i) = o.act
                    && off.contains(&i)
                {
                    o.value = 0;
                }
            }
        }
        let values: Vec<u16> = self
            .inputs
            .iter()
            .map(|i| match i.what {
                Sense::Sensor(k) => u16::from(lit.get(k).copied().unwrap_or(false)),
                Sense::End(j, at) => u16::from((self.value(j) - at).abs() < 1e-3),
                Sense::Holding(h) => u16::from(self.held.values().any(|x| x.0 == h && x.2)),
                Sense::RobotAt(k) => self.robots.get(k).map_or(0, |r| r.at),
            })
            .collect();
        for (i, v) in self.inputs.iter_mut().zip(values) {
            i.value = v;
        }
        let hidden = &mut self.s.visibility.hidden_occurrences;
        for (x, on) in self.sensors.iter().zip(&lit) {
            if let Some(l) = x.lamp {
                hidden.retain(|p| p.as_slice() != [l]);
                if !on {
                    hidden.push(vec![l]);
                }
            }
        }
    }
}

/// Where a part `now` standing at `foot` gets to on conveyor `c` in `d` mm; none when it is not
/// on it or is past its end.
fn along(c: &SimConveyor, world: &Mat, foot: Vec3, now: &Mat, d: f64) -> Option<Mat> {
    let at = apply_point(world, c.at);
    if (foot.z - at.z).abs() > ON {
        return None;
    }
    let u = apply_vector(world, c.along);
    match c.turn {
        None => {
            let (x, y) = ((foot - at).dot(u), (foot - at).dot(Vec3::Z.cross(u)));
            (x >= -1.0 && x < c.length && y.abs() <= c.width / 2.0).then(|| shifted(now, u * d))
        }
        Some((center, angle)) => {
            let center = apply_point(world, center);
            let flat = |v: Vec3| Vec3::new(v.x, v.y, 0.0);
            let (a, b) = (flat(at - center), flat(foot - center));
            let r = b.len();
            let gone = a.cross(b).z.atan2(a.dot(b)) * angle.signum();
            let on = (r - a.len()).abs() <= c.width / 2.0 && gone >= -0.02 && gone < angle.abs();
            (on && r > 1.0).then(|| turned(now, center, d / r * angle.signum()))
        }
    }
}

fn part(s: &Session, id: u64) -> Option<Part> {
    let start = s.doc.occurrences.iter().find(|o| o.id == id && o.parent == 0)?.transform;
    let meshes = part_meshes(s, id);
    let mut b = solidcraft_geom::Aabb3::EMPTY;
    for m in &meshes {
        b = b.union(&m.bounds());
    }
    if b.is_empty() {
        return None;
    }
    let c = b.center();
    let size = b.max - b.min;
    Some(Part { id, start, meshes, foot: Vec3::new(c.x, c.y, b.min.z), height: size.z, radius: 0.5 * size.x.max(size.y) })
}

/// The points the design's simulations take `hand` to, each once, by the name of the step.
fn reach_points(s: &Session, hand: u64, tip: Vec3) -> Vec<(String, Vec3)> {
    let mut out: Vec<(String, Vec3)> = Vec::new();
    for m in &s.doc.assembly.studies {
        let mut t = s.scratch();
        for k in m.marks.iter().filter(|k| k.to > k.from) {
            if t.execute("motion.play", &serde_json::json!({"study": m.id, "step": k.to})).is_err() {
                continue;
            }
            let at = apply_point(&joints::occurrence_world(&t.doc, hand), tip);
            if out.len() < MAX_POINTS && !out.iter().any(|p| p.1.dist(at) < 1.0) {
                out.push((k.name.clone(), at));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn set(l: &mut Live, name: &str, v: u16) {
        l.outputs.iter_mut().find(|o| o.name == name).unwrap_or_else(|| panic!("output {name}")).value = v;
    }

    fn get(l: &Live, name: &str) -> u16 {
        l.inputs.iter().find(|o| o.name == name).unwrap_or_else(|| panic!("input {name}")).value
    }

    fn until(l: &mut Live, what: &str, f: impl Fn(&Live) -> bool) {
        for _ in 0..400 {
            if f(l) {
                return;
            }
            l.tick(0.05).unwrap();
        }
        panic!("never: {what}");
    }

    /// The line run by switches, as a PLC would: belt until the sensor, down, close, up, across,
    /// down, open; the part is then on the second conveyor and goes off on it.
    #[test]
    fn a_line_runs_by_its_switches() {
        let mut s = Session::default();
        s.execute("sim.example", &json!({})).unwrap();
        let doc = s.doc.clone();
        let mut l = Live::new(&s).unwrap();
        set(&mut l, "Infeed", 1);
        until(&mut l, "S1", |l| get(l, "S1") == 1);
        set(&mut l, "Infeed", 0);
        let first = l.parts[0].id;
        assert!((l.foot(&l.parts[0]).x).abs() < 12.0, "{:?}", l.foot(&l.parts[0]));
        set(&mut l, "Gantry Lift", 1);
        until(&mut l, "down", |l| get(l, "Gantry Lift out") == 1);
        set(&mut l, "Gantry Grip", 1);
        until(&mut l, "held", |l| get(l, "Gantry Grip holds") == 1);
        set(&mut l, "Gantry Lift", 0);
        until(&mut l, "up", |l| get(l, "Gantry Lift back") == 1);
        assert_eq!(get(&l, "S1"), 0);
        set(&mut l, "Gantry Travel", 1);
        until(&mut l, "across", |l| get(l, "Gantry Travel out") == 1);
        set(&mut l, "Gantry Lift", 1);
        until(&mut l, "down", |l| get(l, "Gantry Lift out") == 1);
        set(&mut l, "Gantry Grip", 0);
        set(&mut l, "Outfeed", 1);
        l.tick(1.0).unwrap();
        let p = l.foot(&l.parts[0]);
        assert_eq!(l.parts[0].id, first);
        assert!((p.y - 330.0).abs() < 0.1 && (p.z - 200.0).abs() < 0.1 && p.x > 80.0, "{p:?}");
        // Far enough on, the feeder brings it back to where it began.
        l.tick(1.0).unwrap();
        set(&mut l, "Feed a part", 1);
        l.tick(0.05).unwrap();
        assert!(l.foot(&l.parts[0]).y.abs() < 0.1);
        assert!(std::sync::Arc::ptr_eq(&doc, &s.doc), "the design itself is as it was");
    }

    /// By hand, a belt stops itself when its part breaks the beam, and starts again when pressed.
    #[test]
    fn a_belt_worked_by_hand_stops_at_its_sensor() {
        let mut s = Session::default();
        s.execute("sim.example", &json!({})).unwrap();
        let mut l = Live::new(&s).unwrap();
        l.stop_at_sensors = true;
        set(&mut l, "Infeed", 1);
        set(&mut l, "Outfeed", 1);
        for _ in 0..8 {
            l.tick(1.0).unwrap();
        }
        let on = |l: &Live, n: &str| l.outputs.iter().find(|o| o.name == n).unwrap().value;
        assert_eq!((on(&l, "Infeed"), on(&l, "Outfeed"), get(&l, "S1")), (0, 1, 1));
        assert!(l.foot(&l.parts[0]).x.abs() < 8.0);
        set(&mut l, "Infeed", 1);
        l.tick(0.5).unwrap();
        assert!(l.foot(&l.parts[0]).x > 40.0);
    }

    /// A stopped part holds the ones behind it up; a curve hands parts on to the next conveyor.
    #[test]
    fn parts_queue_and_go_round_curves() {
        let mut s = Session::default();
        s.execute("sim.conveyor", &json!({"name": "A", "at": [0, 0, 200], "length": 300})).unwrap();
        s.execute("sim.conveyor", &json!({"name": "B", "kind": "curve", "at": [300, 0, 200], "radius": 250})).unwrap();
        s.execute("sim.conveyor", &json!({"name": "C", "at": [550, 250, 200], "direction": "Y"})).unwrap();
        use crate::cmd::sim_kit::{Part as P, make};
        for (n, x) in [("Box 1", 200.0), ("Box 2", 60.0)] {
            make(&mut s, n, &[P::block(Vec3::new(x - 20.0, -20.0, 200.0), Vec3::new(x + 20.0, 20.0, 230.0), "#ff0000")]).unwrap();
        }
        let mut l = Live::new(&s).unwrap();
        l.speed = 200.0;
        set(&mut l, "A", 1);
        l.tick(1.0).unwrap();
        l.tick(1.0).unwrap();
        let x = |l: &Live, k: usize| l.foot(&l.parts[k]).x;
        // The first left A's end and stands at the start of B; the second waits right behind it.
        assert!((x(&l, 0) - 300.0).abs() < 12.0 && (x(&l, 0) - x(&l, 1) - 40.0).abs() < 12.0, "{} {}", x(&l, 0), x(&l, 1));
        set(&mut l, "B", 1);
        set(&mut l, "C", 1);
        for _ in 0..3 {
            l.tick(1.0).unwrap();
        }
        let p = l.foot(&l.parts[0]);
        assert!((p.x - 550.0).abs() < 1.0 && p.y > 300.0, "{p:?}");
    }

    /// The robot cell: told a point's number, the robot goes there and says so; the table takes
    /// the part it is given in under the spindle.
    #[test]
    fn a_robot_goes_to_the_point_it_is_told() {
        let mut s = Session::default();
        s.execute("sim.example", &json!({"kind": "cell", "count": 1})).unwrap();
        let mut l = Live::new(&s).unwrap();
        let points = l.points(0);
        assert!(points.len() >= 6 && points.len() < 20, "{points:?}");
        for (k, p) in points.iter().enumerate().take(4) {
            set(&mut l, "Robot point", k as u16 + 1);
            until(&mut l, "there", |l| get(l, "Robot at point") == k as u16 + 1);
            let r = &l.robots[0];
            assert!(apply_point(&l.world(r.hand), r.tip).dist(p.1) < 0.05, "{k}");
        }
        assert_eq!(l.trouble, None);
    }
}
