//! CAM on the 2D page as commands: operations (profile, pocket, drill, laser or plasma cut) on
//! the page's shapes, kept in the design with the page, and their Fanuc-style G-code.

use serde_json::{Value, json};
use solidcraft_doc::cam2d::{self, CamKind, CamOp, Side};
use solidcraft_doc::draft2d::Draft2d;

use super::CommandSpec;
use crate::params::{bad, bool_, num, str_};
use crate::{EngineError, Result, Session};

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new("cam.add", "Add CAM Operation", add).icon("compute").doc_only().params(
        "kind: profile|pocket|drill|cut (laser or plasma), ids: [2D page entity ids], and any of the settings of cam.edit → index, ops",
    ),
    CommandSpec::new("cam.edit", "Change CAM Operation", edit).icon("edit").doc_only().params(
        "index, and any of: name, ids, side: outside|inside|on, tool (number), diameter (mm; the kerf for a cut), depth, step_down, stepover (share of the diameter), stock, rpm, feed, plunge, safe_z, retract, peck, pierce (seconds), coolant, enabled → ops",
    ),
    CommandSpec::new("cam.remove", "Remove CAM Operation", remove).icon("delete").doc_only().params("index → ops"),
    CommandSpec::new("cam.gcode", "CAM Program", program).noundo().doc_only().params(
        "program?: O number (default 1000) → gcode (Fanuc style: G21, G90, G54, G43 tool length, G02/G03 arcs, G81/G83 drilling, M30), notes, cut_mm, rapid_mm, minutes (an estimate)",
    ),
    CommandSpec::new("cam.export", "Export NC", export).noundo().doc_only().params("path: the .nc file to write, program?: O number → path, lines"),
];

fn page(s: &Session) -> Draft2d {
    s.doc.draft2d.clone()
}

fn commit(s: &mut Session, d: Draft2d) {
    if d != s.doc.draft2d {
        s.doc_mut().draft2d = d;
    }
}

fn ops_json(d: &Draft2d) -> Value {
    json!(d.cam)
}

/// Apply the settings in `p` to `op`.
fn settings(cmd: &str, op: &mut CamOp, p: &Value) -> Result<()> {
    if let Some(n) = str_(p, "name") {
        op.name = n.chars().take(60).collect();
    }
    if let Some(a) = p.get("ids") {
        let a = a.as_array().ok_or_else(|| bad(cmd, "`ids` must list entity ids"))?;
        op.ids = a.iter().take(100_000).filter_map(|v| v.as_str().map(str::to_string)).collect();
    }
    if let Some(sd) = str_(p, "side") {
        op.side = match sd {
            "outside" => Side::Outside,
            "inside" => Side::Inside,
            "on" => Side::On,
            _ => return Err(bad(cmd, "`side` must be outside, inside or on")),
        };
    }
    if let Some(t) = num(p, "tool") {
        op.tool = t.round().clamp(1.0, 999.0) as u32;
    }
    for (k, f) in [
        ("diameter", &mut op.diameter as &mut f64),
        ("depth", &mut op.depth),
        ("step_down", &mut op.step_down),
        ("stepover", &mut op.stepover),
        ("stock", &mut op.stock),
        ("rpm", &mut op.rpm),
        ("feed", &mut op.feed),
        ("plunge", &mut op.plunge),
        ("safe_z", &mut op.safe_z),
        ("retract", &mut op.retract),
        ("peck", &mut op.peck),
        ("pierce", &mut op.pierce),
    ] {
        if let Some(v) = p.get(k) {
            *f = v.as_f64().filter(|x| x.is_finite()).ok_or_else(|| bad(cmd, format!("`{k}` must be a number")))?;
        }
    }
    if let Some(b) = bool_(p, "coolant") {
        op.coolant = b;
    }
    if let Some(b) = bool_(p, "enabled") {
        op.enabled = b;
    }
    op.check().map_err(|e| bad(cmd, e))
}

fn add(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "cam.add";
    let kind = match str_(p, "kind").unwrap_or("profile") {
        "profile" => CamKind::Profile,
        "pocket" => CamKind::Pocket,
        "drill" => CamKind::Drill,
        "cut" | "laser" | "plasma" => CamKind::Cut,
        _ => return Err(bad(cmd, "`kind` must be profile, pocket, drill or cut")),
    };
    let mut d = page(s);
    if d.cam.len() >= cam2d::MAX_OPS {
        return Err(bad(cmd, format!("a page holds at most {} operations", cam2d::MAX_OPS)));
    }
    let mut op = CamOp::new(kind);
    if str_(p, "kind") == Some("plasma") {
        op.name = "Plasma cut".into();
        op.diameter = 1.5;
        op.feed = 2500.0;
    }
    settings(cmd, &mut op, p)?;
    if op.ids.is_empty() {
        return Err(bad(cmd, "`ids` must name the shapes to cut"));
    }
    let n = d.cam.iter().filter(|o| o.kind == op.kind).count();
    if n > 0 && str_(p, "name").is_none() {
        op.name = format!("{} {}", op.name, n + 1);
    }
    d.cam.push(op);
    let index = d.cam.len() - 1;
    let ops = ops_json(&d);
    commit(s, d);
    Ok(json!({"index": index, "ops": ops}))
}

fn index(cmd: &str, d: &Draft2d, p: &Value) -> Result<usize> {
    let i = num(p, "index").ok_or_else(|| bad(cmd, "`index` must be an operation number"))?;
    let i = i as usize;
    if i >= d.cam.len() || i as f64 != num(p, "index").unwrap_or(-1.0) {
        return Err(bad(cmd, "no operation with that index"));
    }
    Ok(i)
}

fn edit(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "cam.edit";
    let mut d = page(s);
    let i = index(cmd, &d, p)?;
    let mut op = d.cam.get(i).cloned().ok_or_else(|| bad(cmd, "no operation"))?;
    settings(cmd, &mut op, p)?;
    if let Some(o) = d.cam.get_mut(i) {
        *o = op;
    }
    let ops = ops_json(&d);
    commit(s, d);
    Ok(json!({"ops": ops}))
}

fn remove(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "cam.remove";
    let mut d = page(s);
    let i = index(cmd, &d, p)?;
    d.cam.remove(i);
    let ops = ops_json(&d);
    commit(s, d);
    Ok(json!({"ops": ops}))
}

fn make(s: &Session, p: &Value, cmd: &str) -> Result<(String, Vec<String>)> {
    let d = page(s);
    let program = num(p, "program").map_or(1000, |n| n.round().clamp(1.0, 9999.0) as u32);
    cam2d::gcode(&d, &d.cam, program, &s.doc.name).map_err(|e| bad(cmd, e))
}

fn program(s: &mut Session, p: &Value) -> Result<Value> {
    let (g, notes) = make(s, p, "cam.gcode")?;
    let d = page(s);
    let (cut, rapid, minutes) = cam2d::stats(&d, &d.cam);
    Ok(json!({"gcode": g, "notes": notes, "cut_mm": cut, "rapid_mm": rapid, "minutes": minutes}))
}

fn export(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "cam.export";
    let path = str_(p, "path").filter(|x| !x.is_empty()).ok_or_else(|| bad(cmd, "`path` must name the file to write"))?;
    let (g, notes) = make(s, p, cmd)?;
    // Controls want CR LF line ends.
    let text = g.replace('\n', "\r\n");
    solidcraft_io::vfs::write(path, text.as_bytes()).map_err(|e| EngineError::Other(format!("{path}: {e}")))?;
    Ok(json!({"path": path, "lines": g.lines().count(), "notes": notes}))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use crate::Session;

    fn run(s: &mut Session, id: &str, p: serde_json::Value) -> serde_json::Value {
        s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"))
    }

    #[test]
    fn operations_are_kept_with_the_page_and_make_a_program() {
        let mut s = Session::default();
        let r = run(
            &mut s,
            "draft2d.add",
            json!({"shapes": [{"kind": "rectangle", "p0": [0, 0], "p1": [120, 80]}, {"kind": "circle", "c": [60, 40], "r": 6}]}),
        );
        let ids: Vec<String> = r["ids"].as_array().unwrap().iter().map(|v| v.as_str().unwrap().to_string()).collect();
        run(&mut s, "cam.add", json!({"kind": "drill", "ids": [ids[1]], "depth": 12, "peck": 3}));
        run(&mut s, "cam.add", json!({"kind": "profile", "ids": [ids[0]], "diameter": 8, "depth": 10, "step_down": 5}));
        run(&mut s, "cam.edit", json!({"index": 1, "tool": 3, "feed": 800}));
        let g = run(&mut s, "cam.gcode", json!({"program": 1234}));
        let text = g["gcode"].as_str().unwrap();
        assert!(text.starts_with("%\nO1234"), "{text}");
        assert!(text.contains("G83") && text.contains("T03 M06") && text.contains("F800"), "{text}");
        assert!(g["minutes"].as_f64().unwrap() > 0.0);
        // Saved with the design, one undo step each.
        let again = solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap();
        assert_eq!(again.draft2d.cam.len(), 2);
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(s.doc.draft2d.cam[1].tool, 1);
        run(&mut s, "cam.remove", json!({"index": 0}));
        assert_eq!(s.doc.draft2d.cam.len(), 1);
        // Bad settings are refused.
        assert!(s.execute("cam.edit", &json!({"index": 0, "diameter": -3})).is_err());
        assert!(s.execute("cam.edit", &json!({"index": 9})).is_err());
        assert!(s.execute("cam.add", &json!({"kind": "lathe", "ids": ["e1"]})).is_err());
        assert!(s.execute("cam.add", &json!({"kind": "profile", "ids": []})).is_err());
    }
}
