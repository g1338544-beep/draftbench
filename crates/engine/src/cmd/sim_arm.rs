//! A robot arm in a simulation: which joints carry its hand, where its tool's point is, and the
//! joint values that take it somewhere (through `joints::reach`), whatever arm it is: ours
//! (`sim.robot`) or one imported and jointed by hand.

use solidcraft_doc::{apply_point, apply_vector, joints, mat_inverse};
use solidcraft_geom::Vec3;

use super::{bad, drive_with_contact};
use crate::{Result, Session};

const CMD: &str = "sim.program";

/// What the hand must do: its tool's point `tip` (own coordinates) with the tool (its own -Z)
/// `pointing` that way in the world, turned by `turn` about it from how it faces now.
#[derive(Clone, Copy)]
pub struct Target {
    pub hand: u64,
    pub tip: Vec3,
    pub pointing: Vec3,
    pub turn: f64,
}

/// The joints from the ground to `hand`, the ground's first.
pub fn chain(s: &Session, hand: u64) -> Vec<u64> {
    let (mut at, mut out) = (hand, Vec::new());
    while out.len() < 32 {
        let up = s.doc.assembly.joints.iter().find(|j| {
            j.b.occurrence == at && !j.suppressed && !out.contains(&j.id) && matches!(j.kind, joints::JointKind::Revolute | joints::JointKind::Slider)
        });
        let Some(j) = up else { break };
        out.push(j.id);
        at = j.a.occurrence;
    }
    out.reverse();
    out
}

/// Midway between the hand's fingers: the mean of the frames its finger slides start from.
pub fn tip(s: &Session, hand: u64) -> Option<Vec3> {
    let st = s.model.state();
    let inv = mat_inverse(&joints::occurrence_world(&s.doc, hand))?;
    let at: Vec<Vec3> = s
        .doc
        .assembly
        .joints
        .iter()
        .filter(|j| j.a.occurrence == hand && j.kind == joints::JointKind::Slider)
        .filter_map(|j| s.doc.origin_world(&st, &j.a).ok())
        .map(|m| Vec3::new(m[3][0], m[3][1], m[3][2]))
        .collect();
    (!at.is_empty()).then(|| apply_point(&inv, at.iter().fold(Vec3::ZERO, |a, b| a + *b) * (1.0 / at.len() as f64)))
}

fn value(s: &Session, joint: u64) -> f64 {
    s.doc.assembly.joints.iter().find(|j| j.id == joint).and_then(|j| j.values.first().copied()).unwrap_or(0.0)
}

fn limits(s: &Session, joint: u64) -> (f64, f64) {
    s.doc.assembly.joints.iter().find(|j| j.id == joint).and_then(|j| j.limits.first().copied().flatten()).unwrap_or((-1e9, 1e9))
}

fn set(s: &mut Session, chain: &[u64], q: &[f64]) -> Result<()> {
    let want: Vec<(u64, Vec<f64>)> = chain.iter().zip(q).map(|(id, x)| (*id, vec![*x])).collect();
    drive_with_contact(s, &want, &chain.iter().map(|id| (*id, 0)).collect())?;
    Ok(())
}

/// The turn from `a` to `b` about `axis`, in (-π, π].
fn angle_about(a: Vec3, b: Vec3, axis: Vec3) -> f64 {
    let flat = |v: Vec3| v - axis * v.dot(axis);
    let (a, b) = (flat(a), flat(b));
    axis.dot(a.cross(b)).atan2(a.dot(b))
}

/// `x`, or a whole turn from it, within `lim` and nearest `near`.
fn wrapped(x: f64, near: f64, lim: (f64, f64)) -> Option<f64> {
    (-2..=2)
        .map(|k| x + f64::from(k) * std::f64::consts::TAU)
        .filter(|v| *v >= lim.0 - 1e-9 && *v <= lim.1 + 1e-9)
        .min_by(|a, b| (a - near).abs().total_cmp(&(b - near).abs()))
}

/// Puts the hand's tool on `goal` as `t` asks, moving the joints of `chain`; `far`: it may turn
/// the arm's base there first, as a robot does.
pub fn go(s: &mut Session, chain: &[u64], t: &Target, goal: Vec3, far: bool) -> Result<()> {
    if chain.is_empty() {
        return Err(bad(CMD, "no joints carry that hand: name a robot's hand"));
    }
    let start: Vec<f64> = chain.iter().map(|id| value(s, *id)).collect();
    let world = joints::occurrence_world(&s.doc, t.hand);
    let facing = apply_vector(&world, Vec3::Y);
    let now = apply_point(&world, t.tip);
    let mut seeds = Vec::new();
    // The base turned toward the goal.
    let st = s.model.state();
    let base = chain.first().and_then(|id| s.doc.assembly.joints.iter().find(|j| j.id == *id)).cloned();
    if far
        && let Some(j) = base.filter(|j| j.kind == joints::JointKind::Revolute)
        && let Ok(f) = s.doc.origin_world(&st, &j.a)
    {
        let (o, z) = (Vec3::new(f[3][0], f[3][1], f[3][2]), Vec3::new(f[2][0], f[2][1], f[2][2]));
        let turn = angle_about(now - o, goal - o, z);
        if let Some(q) = wrapped(start[0] + turn, start[0], limits(s, j.id)) {
            let mut seed = start.clone();
            seed[0] = q;
            seeds.push(seed);
        }
    }
    seeds.push(start.clone());
    let mut best: Option<(f64, Vec<f64>)> = None;
    for seed in seeds {
        set(s, chain, &seed)?;
        let r = joints::Reach {
            occurrence: t.hand,
            point: t.tip,
            to: goal,
            axis: Some((-Vec3::Z, t.pointing)),
            joints: Some(chain.iter().copied().collect()),
        };
        let Ok(x) = joints::reach(&s.doc, &s.model.state(), &r) else { continue };
        let q: Vec<f64> = chain.iter().zip(&seed).map(|(id, q)| x.values.get(id).and_then(|v| v.first().copied()).unwrap_or(*q)).collect();
        set(s, chain, &q)?;
        let w = joints::occurrence_world(&s.doc, t.hand);
        if apply_point(&w, t.tip).dist(goal) > 0.01 || apply_vector(&w, -Vec3::Z).cross(t.pointing).len() > 1e-3 {
            continue;
        }
        let far = q.iter().zip(&start).map(|(a, b)| (a - b).abs()).fold(0.0, f64::max);
        if best.as_ref().is_none_or(|b| far < b.0) {
            best = Some((far, q));
        }
    }
    let Some((_, mut q)) = best else {
        set(s, chain, &start)?;
        return Err(bad(CMD, format!("the robot can't reach {:.0}, {:.0}, {:.0}: move it nearer or give it a longer reach", goal.x, goal.y, goal.z)));
    };
    set(s, chain, &q)?;
    // The last joint turns the hand about its tool: it keeps facing as it did, plus `turn`.
    let last = chain.len() - 1;
    let j = s.doc.assembly.joints.iter().find(|j| Some(&j.id) == chain.last()).cloned();
    if let Some(j) = j.filter(|j| j.kind == joints::JointKind::Revolute)
        && let Ok(f) = s.doc.origin_world(&s.model.state(), &j.a)
    {
        let z = Vec3::new(f[2][0], f[2][1], f[2][2]);
        let along = z.dot(t.pointing);
        // The tool pointing the way the hand faced leaves nothing to keep.
        let kept = facing - t.pointing * facing.dot(t.pointing);
        if along.abs() > 0.999 && kept.len() > 1e-3 {
            let is = apply_vector(&joints::occurrence_world(&s.doc, t.hand), Vec3::Y);
            let turn = (angle_about(is, kept, t.pointing) + t.turn) * along.signum();
            if let Some(x) = wrapped(q[last] + turn, start[last], limits(s, j.id)) {
                q[last] = x;
            }
        }
    }
    set(s, chain, &q)
}
