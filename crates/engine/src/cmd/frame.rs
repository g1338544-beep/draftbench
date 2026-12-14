//! Frame analysis (owner: "like this: a frame of 50 × 50 × 3.2 tubes, held at the feet, loaded
//! on top, coloured by the stress and bent as it bends"): `frame.analyze` builds the frame from a
//! template (table, rack, portal, bracket), the straight lines of a 3D sketch or listed members,
//! loads it and works it out (`solidcraft_doc::frame_fea`). The viewport draws the members
//! coloured by their stress on the bent shape, the supports and the loads.

use std::sync::Arc;

use serde_json::{Value, json};
use solidcraft_doc::frame_fea::{self as ff, Frame, Hold, P3, Template};
use solidcraft_doc::mech_calc::{self as mc, G, Section};

use super::CommandSpec;
use crate::params::{bad, bool_, str_, vec3};
use crate::{Result, Session};

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new("frame.analyze", "Frame Stress", analyze).at("MOLD", "MACHINE").icon("mold_frame").noundo().params(
        "The frame: template: {kind: table | rack | portal | bracket, length, width, height, rail? (table: rails round the legs that high), shelves? (rack), span? (portal)} \
         | sketch: a 3D sketch's id (its straight lines are the members; the lowest points are the feet) \
         | members: [[[x,y,z], [x,y,z]] …]; \
         section: {type: box | rect | round | tube | i, b, h, t, d, tw, tf (mm)}; material? (ss400, s45c, sus304, al6061, al6063); \
         hold?: fixed | pinned (the feet; default fixed); load?: kg (default 100); on?: top (spread over the top members) | middle (at the middle of each top member) | corners (the top's corners); \
         own_weight? (default true) → max_stress (MPa), yield, safety, max_moved (mm), weight_kg, reactions [{at, force: [x,y,z] N}], members; the viewport shows it",
    ),
    CommandSpec::new("frame.clear", "Clear Frame Result", clear).icon("view_show_all").noundo().params("No parameters: takes the frame result off the view."),
];

/// What the viewport draws: each member's stations (where, how far it moved, the stress), the
/// supports, the loads (point and force, N).
#[derive(Clone, Debug, PartialEq)]
pub struct FrameView {
    pub members: Vec<ff::MemberResult>,
    pub supports: Vec<(P3, Hold)>,
    pub loads: Vec<(P3, P3)>,
    pub max_stress: f64,
    pub max_moved: f64,
    pub yield_mpa: f64,
    /// The section's half width (mm), to draw the members about as thick.
    pub half_width: f64,
}

fn opt(p: &Value, k: &str, cmd: &str) -> Result<Option<f64>> {
    match p.get(k) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v.as_f64().filter(|x| x.is_finite() && x.abs() < 1e7).map(Some).ok_or_else(|| bad(cmd, format!("`{k}` must be a number"))),
    }
}

fn need(p: &Value, k: &str, cmd: &str) -> Result<f64> {
    opt(p, k, cmd)?.ok_or_else(|| bad(cmd, format!("`{k}` must be a number")))
}

fn section(p: &Value, cmd: &str) -> Result<(Section, f64)> {
    let s = p.get("section").ok_or_else(|| bad(cmd, "`section` must give the members' section"))?;
    let sec = match str_(s, "type").unwrap_or("box") {
        "box" => Section::Box { b: need(s, "b", cmd)?, h: need(s, "h", cmd)?, t: need(s, "t", cmd)? },
        "rect" => Section::Rect { b: need(s, "b", cmd)?, h: need(s, "h", cmd)? },
        "round" => Section::Round { d: need(s, "d", cmd)? },
        "tube" => Section::Tube { d: need(s, "d", cmd)?, t: need(s, "t", cmd)? },
        "i" | "h" => Section::I { h: need(s, "h", cmd)?, b: need(s, "b", cmd)?, tw: need(s, "tw", cmd)?, tf: need(s, "tf", cmd)? },
        _ => return Err(bad(cmd, "the section's `type` is box, rect, round, tube or i")),
    };
    let half = match sec {
        Section::Box { b, h, .. } | Section::Rect { b, h } | Section::I { b, h, .. } => b.max(h) / 2.0,
        Section::Round { d } | Section::Tube { d, .. } => d / 2.0,
    };
    Ok((sec, half))
}

/// The frame asked for, its top members and the height of its top.
fn frame_of(s: &Session, p: &Value, hold: Hold, cmd: &str) -> Result<(Frame, Vec<usize>)> {
    let tol = 0.5;
    if let Some(t) = p.get("template") {
        let kind = str_(t, "kind").unwrap_or("table");
        let tpl = match kind {
            "table" => Template::Table {
                length: need(t, "length", cmd)?,
                width: need(t, "width", cmd)?,
                height: need(t, "height", cmd)?,
                rail: opt(t, "rail", cmd)?.unwrap_or(0.0),
            },
            "rack" => {
                let shelves = opt(t, "shelves", cmd)?.unwrap_or(3.0);
                if !(1.0..=20.0).contains(&shelves) {
                    return Err(bad(cmd, "`shelves` must be 1 to 20"));
                }
                Template::Rack {
                    length: need(t, "length", cmd)?,
                    width: need(t, "width", cmd)?,
                    height: need(t, "height", cmd)?,
                    shelves: shelves.round() as u32,
                }
            }
            "portal" => Template::Portal { span: need(t, "span", cmd)?, height: need(t, "height", cmd)? },
            "bracket" => Template::Bracket { length: need(t, "length", cmd)?, height: need(t, "height", cmd)? },
            _ => return Err(bad(cmd, "the template's `kind` is table, rack, portal or bracket")),
        };
        return ff::template(tpl, hold).map_err(|e| bad(cmd, e));
    }
    let mut segs: Vec<(P3, P3)> = Vec::new();
    if let Some(id) = p.get("sketch").and_then(Value::as_u64) {
        let sk = s.doc.sketch(id).map_err(|e| bad(cmd, e.to_string()))?;
        for w in &sk.wires {
            if w.fit.len() >= 2 {
                for pair in w.fit.windows(2) {
                    segs.push(([pair[0].x, pair[0].y, pair[0].z], [pair[1].x, pair[1].y, pair[1].z]));
                }
            }
        }
        if segs.is_empty() {
            return Err(bad(cmd, "the sketch has no 3D lines: draw the frame's members as lines in a 3D sketch"));
        }
    } else if let Some(list) = p.get("members").and_then(Value::as_array) {
        for m in list.iter().take(ff::MAX_MEMBERS) {
            let pts: Vec<P3> = m.as_array().into_iter().flatten().filter_map(vec3).map(|v| [v.x, v.y, v.z]).collect();
            match pts.as_slice() {
                [a, b] => segs.push((*a, *b)),
                _ => return Err(bad(cmd, "each member is [[x,y,z], [x,y,z]]")),
            }
        }
    } else {
        return Err(bad(cmd, "give a `template`, a 3D `sketch` or the `members`"));
    }
    let mut f = Frame::default();
    for (a, b) in &segs {
        f.point(*a, tol);
        f.point(*b, tol);
    }
    for (a, b) in &segs {
        f.member(*a, *b, 4, tol);
    }
    f.split_at_points(tol);
    if f.members.is_empty() {
        return Err(bad(cmd, "the members have no length"));
    }
    // The feet: the lowest points; the top: the members at the highest level.
    let low = f.points.iter().map(|q| q[2]).fold(f64::INFINITY, f64::min);
    let high = f.points.iter().map(|q| q[2]).fold(f64::NEG_INFINITY, f64::max);
    f.supports = f.points.iter().enumerate().filter(|(_, q)| q[2] <= low + tol).map(|(i, _)| (i, hold)).collect();
    let top = ff::top_members(&f, high);
    Ok((f, top))
}

fn clear(s: &mut Session, _p: &Value) -> Result<Value> {
    s.frame_view = None;
    Ok(json!({}))
}

fn analyze(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "frame.analyze";
    let hold = match str_(p, "hold").unwrap_or("fixed") {
        "fixed" => Hold::Fixed,
        "pinned" => Hold::Pinned,
        _ => return Err(bad(cmd, "`hold` is fixed or pinned")),
    };
    let (sec, half) = section(p, cmd)?;
    let mid = str_(p, "material").unwrap_or("ss400");
    let m = mc::metal(mid).ok_or_else(|| bad(cmd, format!("unknown material `{mid}`")))?;
    let kg = opt(p, "load", cmd)?.unwrap_or(100.0);
    if !(0.0..=1e6).contains(&kg) {
        return Err(bad(cmd, "`load` must be 0 to 1000000 kg"));
    }
    let (mut f, top) = frame_of(s, p, hold, cmd)?;
    if top.is_empty() && kg > 0.0 {
        return Err(bad(cmd, "the frame has no level members on top to load"));
    }
    let newtons = kg * G;
    let mut loads: Vec<(P3, P3)> = Vec::new();
    let length = |f: &Frame, k: usize| {
        let [i, j] = f.members[k];
        let (a, b) = (f.points[i], f.points[j]);
        ((b[0] - a[0]).powi(2) + (b[1] - a[1]).powi(2) + (b[2] - a[2]).powi(2)).sqrt()
    };
    match str_(p, "on").unwrap_or("top") {
        "top" => {
            let total: f64 = top.iter().map(|k| length(&f, *k)).sum();
            for k in &top {
                f.spread.push((*k, [0.0, 0.0, -newtons / total.max(1e-9)]));
            }
            // Arrows at the middle of each top member, for the view.
            for k in &top {
                let [i, j] = f.members[*k];
                let (a, b) = (f.points[i], f.points[j]);
                loads
                    .push(([(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0, (a[2] + b[2]) / 2.0], [0.0, 0.0, -newtons * length(&f, *k) / total.max(1e-9)]));
            }
        }
        how @ ("middle" | "corners") => {
            // The points the load goes to: the top members' ends (corners: where two meet at an
            // angle) or the middle point of each straight run of top members.
            let mut ends: Vec<usize> = Vec::new();
            for k in &top {
                for i in f.members[*k] {
                    if !ends.contains(&i) {
                        ends.push(i);
                    }
                }
            }
            let dir = |k: usize| {
                let [i, j] = f.members[k];
                let (a, b) = (f.points[i], f.points[j]);
                let l = length(&f, k).max(1e-9);
                [(b[0] - a[0]) / l, (b[1] - a[1]) / l]
            };
            let corner = |i: usize| {
                let at: Vec<usize> = top.iter().copied().filter(|k| f.members[*k].contains(&i)).collect();
                at.len() == 1
                    || at.windows(2).any(|w| {
                        let (a, b) = (dir(w[0]), dir(w[1]));
                        (a[0] * b[1] - a[1] * b[0]).abs() > 0.3
                    })
            };
            let corners: Vec<usize> = ends.iter().copied().filter(|i| corner(*i)).collect();
            let pts: Vec<usize> = if how == "corners" {
                corners
            } else {
                // The middle of each straight run between corners.
                let mut out = Vec::new();
                for &c in &corners {
                    for &d in &corners {
                        if c < d {
                            let (a, b) = (f.points[c], f.points[d]);
                            let m = [(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0, (a[2] + b[2]) / 2.0];
                            if let Some(i) = ends.iter().copied().find(|i| {
                                let q = f.points[*i];
                                ((q[0] - m[0]).powi(2) + (q[1] - m[1]).powi(2) + (q[2] - m[2]).powi(2)).sqrt() < 0.5
                            }) && !out.contains(&i)
                            {
                                out.push(i);
                            }
                        }
                    }
                }
                out
            };
            if pts.is_empty() {
                return Err(bad(cmd, "no points on top to load"));
            }
            let each = newtons / pts.len() as f64;
            for i in pts {
                f.forces.push((i, [0.0, 0.0, -each]));
                loads.push((f.points[i], [0.0, 0.0, -each]));
            }
        }
        _ => return Err(bad(cmd, "`on` is top, middle or corners")),
    }
    let own = bool_(p, "own_weight").unwrap_or(true);
    let r = ff::solve(&f, sec, m, own).map_err(|e| bad(cmd, e))?;
    let supports: Vec<(P3, Hold)> = f.supports.iter().map(|(i, h)| (f.points[*i], *h)).collect();
    s.frame_view = Some(Arc::new(FrameView {
        members: r.members.clone(),
        supports,
        loads,
        max_stress: r.max_stress,
        max_moved: r.max_moved,
        yield_mpa: r.yield_mpa,
        half_width: half,
    }));
    Ok(json!({
        "max_stress": r.max_stress,
        "yield": r.yield_mpa,
        "safety": if r.safety.is_finite() { r.safety } else { 9999.0 },
        "max_moved": r.max_moved,
        "weight_kg": r.weight_kg,
        "at_max_stress": r.at_max_stress,
        "at_max_moved": r.at_max_moved,
        "members": f.members.len(),
        "reactions": r.reactions.iter().map(|(at, force, _)| json!({"at": at, "force": force})).collect::<Vec<_>>(),
    }))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use crate::Session;

    #[test]
    fn a_table_frame_is_worked_out_and_shown() {
        let mut s = Session::default();
        let p = json!({
            "template": {"kind": "table", "length": 1200, "width": 600, "height": 800},
            "section": {"type": "box", "b": 50, "h": 50, "t": 3.2},
            "load": 1000, "on": "middle"
        });
        let r = s.execute("frame.analyze", &p).unwrap();
        assert!(r["max_stress"].as_f64().unwrap() > 1.0 && r["max_moved"].as_f64().unwrap() > 0.0, "{r}");
        assert_eq!(r["reactions"].as_array().unwrap().len(), 4);
        assert!(s.frame_view.is_some());
        // Spread and at the corners too; and the same frame given as members.
        for on in ["top", "corners"] {
            assert!(s.execute("frame.analyze", &json!({"template": {"kind": "rack", "length": 1000, "width": 500, "height": 1500, "shelves": 3}, "section": {"type": "tube", "d": 48.6, "t": 2.3}, "on": on})).is_ok(), "{on}");
        }
        let m = |a: [i32; 3], b: [i32; 3]| json!([a, b]);
        let members = json!([m([0, 0, 0], [0, 0, 500]), m([800, 0, 0], [800, 0, 500]), m([0, 0, 500], [800, 0, 500])]);
        let r = s.execute("frame.analyze", &json!({"members": members, "section": {"type": "rect", "b": 40, "h": 80}, "load": 200})).unwrap();
        assert_eq!(r["reactions"].as_array().unwrap().len(), 2);
        s.execute("frame.clear", &json!({})).unwrap();
        assert!(s.frame_view.is_none());
        for bad in [
            json!({}),
            json!({"template": {"kind": "table", "length": 1, "width": 1, "height": 1}}),
            json!({"template": {"kind": "boat"}, "section": {"type": "box", "b": 50, "h": 50, "t": 3}}),
            json!({"template": {"kind": "table", "length": -5, "width": 1, "height": 1}, "section": {"type": "box", "b": 50, "h": 50, "t": 3}}),
            json!({"template": {"kind": "table", "length": 500, "width": 500, "height": 500}, "section": {"type": "box", "b": 50, "h": 50, "t": 30}}),
            json!({"members": [[[0, 0, 0]]], "section": {"type": "round", "d": 10}}),
            json!({"template": {"kind": "table", "length": 500, "width": 500, "height": 500}, "section": {"type": "round", "d": 10}, "load": "lots"}),
        ] {
            assert!(s.execute("frame.analyze", &bad).is_err(), "{bad}");
        }
    }
}
