//! A simulation told to a customer: every step with its words, its time and the place to look at.

use std::collections::BTreeMap;

use serde_json::{Value, json};
use solidcraft_doc::{Mat, apply_point, joints, mat_inverse, mat_mul};
use solidcraft_geom::{Aabb3, Vec3};

use super::CommandSpec;
use crate::{Result, Session};

pub static COMMANDS: &[CommandSpec] = &[CommandSpec::new("sim.present", "Present to Customer", present).at("SOLID", "SIM").icon("sim_present").noundo().params(
    "study?: id|name (default the first). In the app: fills the window with the machine at work, the camera on what moves, a line of text for \
     each step, and saves it as an MP4 film. As a command: → study, title, rate (steps a second), steps, seconds, parts_per_hour, \
     shots: [{name, from, to (steps), focus?: [[x,y,z],[x,y,z]] (what moves in it, everywhere it goes)}]",
)];

/// Each occurrence with solids of its own: where it stands, and its solids' bounds there.
fn boxes(s: &Session) -> BTreeMap<u64, (Mat, Aabb3)> {
    let mut out: BTreeMap<u64, (Mat, Aabb3)> = BTreeMap::new();
    for b in &s.world_state().bodies {
        let Some(o) = s.doc.occurrence_of(s.doc.model_body_component(b)).map(|o| o.id) else { continue };
        let e = out.entry(o).or_insert_with(|| (joints::occurrence_world(&s.doc, o), Aabb3::EMPTY));
        e.1 = e.1.union(&b.mesh().bounds());
    }
    out
}

fn corners(b: &Aabb3) -> [Vec3; 8] {
    std::array::from_fn(|i| {
        Vec3::new(
            if i & 1 == 0 { b.min.x } else { b.max.x },
            if i & 2 == 0 { b.min.y } else { b.max.y },
            if i & 4 == 0 { b.min.z } else { b.max.z },
        )
    })
}

fn present(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sim.present";
    let first = json!({"study": s.doc.assembly.studies.first().map(|m| m.id)});
    let i = super::motion::study_index(s, if p.get("study").is_some_and(|x| !x.is_null()) { p } else { &first }, cmd)?;
    let m = s.doc.assembly.studies.get(i).cloned().ok_or_else(|| crate::params::bad(cmd, "study"))?;
    let last = f64::from(m.steps);
    let rate = if m.rate > 0.0 { m.rate } else { 24.0 };
    let mut t = s.scratch();
    let rest = boxes(&t);
    let mut at = |step: f64| -> Result<BTreeMap<u64, Mat>> {
        t.execute("motion.play", &json!({"study": m.id, "step": step, "quiet": true}))?;
        Ok(rest.keys().map(|o| (*o, joints::occurrence_world(&t.doc, *o))).collect())
    };
    let marks: Vec<(String, f64, f64)> = if m.marks.is_empty() {
        vec![(m.name.clone(), 0.0, last)]
    } else {
        m.marks.iter().map(|k| (k.name.clone(), k.from.clamp(0.0, last), k.to.clamp(0.0, last))).filter(|k| k.2 > k.1).collect()
    };
    let mut shots = Vec::new();
    let mut kept: Option<(f64, BTreeMap<u64, Mat>)> = None;
    for (name, from, to) in marks {
        let start = match kept.take().filter(|k| k.0 == from) {
            Some(k) => k.1,
            None => at(from)?,
        };
        let (mid, end) = (at(0.5 * (from + to))?, at(to)?);
        let mut focus = Aabb3::EMPTY;
        for (o, (home, b)) in &rest {
            let Some(back) = mat_inverse(home).filter(|_| !b.is_empty()) else { continue };
            let there: Vec<&Mat> = [&start, &mid, &end].into_iter().filter_map(|x| x.get(o)).collect();
            let still = there.windows(2).all(|w| corners(b).iter().all(|c| apply_point(&mat_mul(w[0], &back), *c).dist(apply_point(&mat_mul(w[1], &back), *c)) < 0.05));
            if still {
                continue;
            }
            for w in there {
                let go = mat_mul(w, &back);
                for c in corners(b) {
                    let q = apply_point(&go, c);
                    focus = focus.union(&Aabb3 { min: q, max: q });
                }
            }
        }
        kept = Some((to, end));
        let mut shot = json!({"name": name, "from": from, "to": to});
        if !focus.is_empty() {
            shot["focus"] = json!([[focus.min.x, focus.min.y, focus.min.z], [focus.max.x, focus.max.y, focus.max.z]]);
        }
        shots.push(shot);
    }
    // Parts a cycle: the most any sensor sees, or one.
    let seen = m.shown.iter().filter(|x| s.doc.assembly.sensors.iter().any(|n| n.lamp == Some(x.occurrence))).map(|x| x.ranges.len()).max().unwrap_or(1).max(1);
    let seconds = last / rate;
    Ok(json!({"study": m.id, "title": m.name, "rate": rate, "steps": m.steps, "seconds": seconds,
        "parts_per_hour": if seconds > 0.0 { (3600.0 / seconds * seen as f64).round() } else { 0.0 }, "shots": shots}))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every step says where to look: the box round what moves in it, wherever it goes.
    #[test]
    fn every_step_says_where_to_look() {
        let mut s = Session::default();
        s.execute("sim.example", &json!({"kind": "line", "count": 1})).unwrap();
        let doc = s.doc.clone();
        let r = s.execute("sim.present", &json!({})).unwrap();
        assert!(std::sync::Arc::ptr_eq(&doc, &s.doc));
        let shots = r["shots"].as_array().unwrap();
        assert!(shots.len() > 4 && r["parts_per_hour"].as_f64().unwrap() > 1.0);
        let whole = s.world_state().bodies.iter().fold(Aabb3::EMPTY, |a, b| a.union(&b.mesh().bounds()));
        let mut small = 0;
        for k in shots {
            assert!(k["to"].as_f64() > k["from"].as_f64());
            let Some(f) = k["focus"].as_array() else { continue };
            let n = |i: usize, j: usize| f[i][j].as_f64().unwrap();
            assert!((0..3).all(|j| n(0, j) <= n(1, j)));
            small += usize::from((0..3).map(|j| (n(1, j) - n(0, j)).powi(2)).sum::<f64>().sqrt() < whole.diagonal() * 0.7);
        }
        assert!(small >= 2, "some steps are seen close: {shots:?}");
        assert!(Session::default().execute("sim.present", &json!({})).is_err());
        assert!(s.execute("sim.present", &json!({"study": 1e300})).is_err());
    }
}
