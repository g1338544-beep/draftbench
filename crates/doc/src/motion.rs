//! Assembly extras: contact sets (occurrences that stop each other when joints are driven),
//! motion studies (joint values keyed along a timeline) and exploded views (occurrence moves
//! shown without changing the design).

use serde::{Deserialize, Serialize};
use solidcraft_geom::Vec3;

/// Occurrences whose bodies may touch but not pass through each other while joints move.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ContactSet {
    pub id: u64,
    pub name: String,
    pub occurrences: Vec<u64>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub suppressed: bool,
}

/// One joint value along a motion study: (step, value) points, values in internal units
/// (radians, mm), linear in between and held before the first and after the last.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StudyKey {
    pub joint: u64,
    #[serde(default)]
    pub index: usize,
    pub points: Vec<(f64, f64)>,
}

impl StudyKey {
    pub fn value_at(&self, step: f64) -> Option<f64> {
        let first = self.points.first()?;
        let last = self.points.last()?;
        if step <= first.0 {
            return Some(first.1);
        }
        if step >= last.0 {
            return Some(last.1);
        }
        self.points.windows(2).find_map(|w| {
            let (a, b) = (w.first()?, w.get(1)?);
            (step >= a.0 && step <= b.0).then(|| if b.0 - a.0 < 1e-12 { b.1 } else { a.1 + (b.1 - a.1) * (step - a.0) / (b.0 - a.0) })
        })
    }
}

/// How a part travels during a [`Carry`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum CarryBy {
    /// Held by an occurrence (a gripper, a ram, a pallet): the part keeps this pose in its frame.
    Holder { occurrence: u64, grip: crate::Mat },
    /// Moved straight along at an even speed (a conveyor): the whole way in world millimetres.
    Travel(Vec3),
    /// Taken round at an even speed (a curved conveyor): the whole turn in radians about the
    /// upright line through `center`.
    Turn { center: Vec3, angle: f64 },
}

/// A part taken along by something other than a joint, from one step of a study to another.
/// Before it the part stands at `start`, after it at `end`, until its next carry.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Carry {
    /// The part: an occurrence placed directly in the design.
    pub part: u64,
    pub from: f64,
    pub to: f64,
    pub start: crate::Mat,
    pub end: crate::Mat,
    pub by: CarryBy,
}

/// An occurrence shown only in these ranges of steps `[from, to)` while a study plays: a blank
/// that becomes a formed part, a lamp that is lit.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Shown {
    pub occurrence: u64,
    pub ranges: Vec<(f64, f64)>,
}

/// A named stretch of a study's timeline: one step of the job.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StudyMark {
    pub name: String,
    pub from: f64,
    pub to: f64,
}

/// What is done to a part itself while a study plays: it is not moved, it changes.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum WorkKind {
    /// A sheet drawn into the part's shape, from `start` to `depth` of its way (0 flat, 1 done).
    /// `way`: the way the punch goes, in the part's own coordinates (none: found from the part).
    /// `tools`: a die set made from the part's shape is shown with it, cut in half.
    Form {
        way: Option<Vec3>,
        material: String,
        start: f64,
        depth: f64,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        tools: bool,
    },
    /// Plastic filling the part from `gate` (its own coordinates; none: the best place).
    Fill { gate: Option<Vec3>, material: String },
    /// A weld laid on the part along `path` (its own coordinates), `size` mm wide.
    Weld { path: Vec<Vec3>, size: f64 },
    /// The part checked on its fixture, point after point.
    Check { points: Vec<CheckPoint> },
    /// Bend `nth` of the part made on a press brake (0 the first); `up` and `back` (away from who
    /// looks) in the part's own coordinates.
    Bend { material: String, nth: usize, up: Vec3, back: Vec3 },
    /// The flat part cut from its strip: `station` 0 pierces the holes, 1 blanks the part.
    Cut { material: String, station: usize, up: Vec3, back: Vec3 },
    /// Air let into a cylinder (`part` is its barrel) to push its rod `out` or back in.
    Air { cylinder: Box<Cylinder>, out: bool },
}

/// An air cylinder, or with no air a spring being pressed: what moves in it and how it is made.
/// Places are in the barrel's own coordinates.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Cylinder {
    /// The component with the piston and the rod.
    pub rod: u64,
    /// The middle of the piston's back at home, and the way it goes.
    pub at: Vec3,
    pub axis: Vec3,
    /// Diameters of the bore and the rod (mm).
    pub bore: f64,
    pub shaft: f64,
    /// The piston's thickness, its stroke, and what is left in front of it at the end.
    pub piston: f64,
    pub stroke: f64,
    pub room: f64,
    /// The outer ends of the two ports: behind the piston and in front of it.
    pub ports: [Vec3; 2],
    /// The air's pressure (MPa); 0: no air.
    pub mpa: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spring: Option<CoilSpring>,
}

/// A compression spring of the assembly, as it is wound.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CoilSpring {
    /// Its [`crate::joints::Spring`].
    pub id: u64,
    /// N/mm.
    pub rate: f64,
    /// Its length with nothing on it, and with its coils touching (mm).
    pub free: f64,
    pub solid: f64,
}

impl WorkKind {
    /// Whether the part itself has another shape while it is done.
    pub fn reshapes(&self) -> bool {
        matches!(self, WorkKind::Form { .. } | WorkKind::Fill { .. } | WorkKind::Bend { .. } | WorkKind::Cut { .. })
    }
}

/// A place a checking fixture checks: what was measured there and what is allowed.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CheckPoint {
    pub name: String,
    /// `gap`, `flush` or `hole`.
    pub what: String,
    /// In the world.
    pub at: Vec3,
    pub value: f64,
    pub low: f64,
    pub high: f64,
    /// The step it is read at.
    pub when: f64,
}

impl CheckPoint {
    pub fn ok(&self) -> bool {
        self.value >= self.low - 1e-6 && self.value <= self.high + 1e-6
    }
}

/// Work on a part between two steps of a study.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Work {
    /// The part: an occurrence placed directly in the design.
    pub part: u64,
    pub from: f64,
    pub to: f64,
    pub kind: WorkKind,
    /// The tools round the part stay solid instead of being seen through.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub solid: bool,
}

/// A photoelectric sensor: on while a part a study carries crosses its beam.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SimSensor {
    pub id: u64,
    pub name: String,
    pub at: Vec3,
    pub direction: Vec3,
    pub range: f64,
    /// Its lamp: an occurrence shown only while the sensor is on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lamp: Option<u64>,
}

/// A conveyor a live simulation runs: where parts stand on it and which way they go, in its
/// component's own coordinates.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SimConveyor {
    pub name: String,
    pub occurrence: u64,
    /// The start of its top face, on its middle line.
    pub at: Vec3,
    pub along: Vec3,
    pub length: f64,
    pub width: f64,
    /// A curve: the middle it goes round and the turn in radians (left is +).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn: Option<(Vec3, f64)>,
}

/// A motion study: a timeline of `steps` steps along which joints follow their keys. A simulation
/// (`sim.program`) also carries parts, shows and hides them, and names its steps.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct MotionStudy {
    pub id: u64,
    pub name: String,
    pub steps: u32,
    pub keys: Vec<StudyKey>,
    /// Steps per second (0: not timed).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub rate: f64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub carries: Vec<Carry>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub shown: Vec<Shown>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub marks: Vec<StudyMark>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub works: Vec<Work>,
    /// The program the study was made from (JSON text), so its steps can be edited.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub program: String,
}

fn is_zero(x: &f64) -> bool {
    *x == 0.0
}

impl MotionStudy {
    /// The carry that places `part` at `step`: the last one begun, else its first.
    pub fn carry_at(&self, part: u64, step: f64) -> Option<&Carry> {
        let mut mine = self.carries.iter().filter(|c| c.part == part);
        let first = mine.next()?;
        Some(mine.filter(|c| c.from <= step).last().unwrap_or(first))
    }
}

/// An exploded view: occurrences moved apart (shown only; the design keeps its placements).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ExplodedView {
    pub id: u64,
    pub name: String,
    /// (occurrence, world translation)
    pub moves: Vec<(u64, Vec3)>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_interpolate_and_hold() {
        let k = StudyKey { joint: 1, index: 0, points: vec![(0.0, 0.0), (10.0, 1.0), (20.0, -1.0)] };
        assert_eq!(k.value_at(-5.0), Some(0.0));
        assert_eq!(k.value_at(5.0), Some(0.5));
        assert_eq!(k.value_at(15.0), Some(0.0));
        assert_eq!(k.value_at(99.0), Some(-1.0));
        assert_eq!(StudyKey { joint: 1, index: 0, points: vec![] }.value_at(1.0), None);
    }
}
