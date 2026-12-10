//! CAM on the 2D page as commands: operations (profile, pocket, drill, laser or plasma cut) on
//! the page's shapes, kept in the design with the page, and their Fanuc-style G-code.

use serde_json::{Value, json};
use solidcraft_doc::cam2d::{self, CamKind, CamOp, Side};
use solidcraft_doc::cam_tools::{self, CamMachine, CamTool, ToolType};
use solidcraft_doc::draft2d::Draft2d;

use super::CommandSpec;
use crate::params::{bad, bool_, num, str_};
use crate::{EngineError, Result, Session};

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new("cam.tools", "CAM Tool Library", tools).icon("list").noundo().doc_only().params(
        "No parameters → tools (the library: number, name, kind, grade, diameter, corner_radius, flutes, flute_length, stickout, tip_angle, pitch, holder, holder_diameter, holder_length, vc, fz), machine {name, spindle, max_rpm, max_feed, rapid, travel, tool_change}, material, kinds, spindles",
    ),
    CommandSpec::new("cam.tool_set", "Set CAM Tool", tool_set).icon("edit").doc_only().params(
        "tool: {number, and any of the library fields; kind: flat_mill|ball_mill|bull_mill|face_mill|chamfer_mill|drill|spot_drill|tap|turning|laser|plasma}: adds the tool or changes the one with that number (a new one from kind and diameter gets the usual shape) → tools",
    ),
    CommandSpec::new("cam.tool_remove", "Remove CAM Tool", tool_remove).icon("delete").doc_only().params("number → tools"),
    CommandSpec::new("cam.machine", "CAM Machine", machine_set).icon("settings").doc_only().params(
        "any of: name, spindle (BT30, BT40, HSK63A, …), max_rpm, max_feed, rapid (mm/min), travel: [x, y, z], tool_change (s); material: aluminium|steel|stainless|plastic|wood → machine, material",
    ),
    CommandSpec::new("cam.use_tool", "Use Tool", use_tool).icon("edit").doc_only().params(
        "index (an operation), tool: a library tool number: the operation takes its size and speeds and feeds for the page's material on the machine (a tap sets the pitch) → ops",
    ),
    CommandSpec::new("cam.add", "Add CAM Operation", add).icon("compute").doc_only().params(
        "kind: profile|pocket|drill|cut (laser or plasma)|turn (lathe: the top half of the part drawn, page X along the spindle), ids: [2D page entity ids], and any of the settings of cam.edit → index, ops",
    ),
    CommandSpec::new("cam.auto", "Auto CAM", auto).icon("compute").doc_only().params(
        "machine: mill|laser|plasma|lathe, material: aluminium|steel|stainless|plastic|wood, thickness (mm; for a lathe, bar: its diameter, 0 or none to work it out): replaces the operations with a whole program for every closed shape on the page (drill-size holes drilled, the rest milled or cut, speeds and feeds from the material) → ops, summary",
    ),
    CommandSpec::new("cam.edit", "Change CAM Operation", edit).icon("edit").doc_only().params(
        "index, and any of: name, ids, side: outside|inside|on, tool (number), diameter (mm; the kerf for a cut), depth, step_down, stepover (share of the diameter), stock, rpm, feed, plunge, safe_z, retract, peck, pierce (seconds), bar (lathe bar diameter, 0: worked out), max_rpm (lathe G50), coolant, enabled → ops",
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
        ("bar", &mut op.bar),
        ("max_rpm", &mut op.max_rpm),
        ("pitch", &mut op.pitch),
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
        "turn" | "lathe" => CamKind::Turn,
        _ => return Err(bad(cmd, "`kind` must be profile, pocket, drill, cut or turn")),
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

fn auto(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "cam.auto";
    let machine = match str_(p, "machine").unwrap_or("mill") {
        "mill" | "router" => cam2d::Machine::Mill,
        "laser" => cam2d::Machine::Laser,
        "plasma" => cam2d::Machine::Plasma,
        "lathe" => cam2d::Machine::Lathe,
        _ => return Err(bad(cmd, "`machine` must be mill, laser, plasma or lathe")),
    };
    let material = match str_(p, "material").unwrap_or("aluminium") {
        "aluminium" | "aluminum" => cam2d::Material::Aluminium,
        "steel" => cam2d::Material::Steel,
        "stainless" => cam2d::Material::Stainless,
        "plastic" => cam2d::Material::Plastic,
        "wood" => cam2d::Material::Wood,
        _ => return Err(bad(cmd, "`material` must be aluminium, steel, stainless, plastic or wood")),
    };
    let thickness = match machine {
        cam2d::Machine::Lathe => num(p, "bar").or_else(|| num(p, "thickness")).unwrap_or(0.0),
        _ => num(p, "thickness").ok_or_else(|| bad(cmd, "`thickness` must be the material's thickness in mm"))?,
    };
    let mut d = page(s);
    let (mut ops, mut summary) = cam2d::auto(&d, machine, material, thickness).map_err(|e| bad(cmd, e))?;
    // The tools come from the library (a size it lacks is added to it), with its speeds and feeds.
    let mut lib = d.tool_library();
    let mach = d.machine_or_default();
    for op in &mut ops {
        let want = match op.kind {
            CamKind::Drill => ToolType::Drill,
            CamKind::Turn => ToolType::Turning,
            CamKind::Cut if op.name.starts_with("Plasma") => ToolType::Plasma,
            CamKind::Cut => ToolType::Laser,
            CamKind::Profile | CamKind::Pocket => ToolType::FlatMill,
        };
        let found = lib.iter().find(|t| t.kind == want && (t.diameter - op.diameter).abs() < 1e-6 || (t.kind == want && matches!(want, ToolType::Laser | ToolType::Plasma | ToolType::Turning))).cloned();
        let tool = match found {
            Some(t) => t,
            None => {
                let n = lib.iter().map(|t| t.number).max().unwrap_or(0) + 1;
                let t = CamTool::new(n, want, op.diameter);
                summary.push(format!("added T{n} {} to the tool library", t.name));
                lib.push(t.clone());
                t
            }
        };
        op.tool = tool.number;
        if want.mills() || want.drills() {
            let sp = cam_tools::speeds(&tool, material, &mach);
            op.rpm = sp.rpm;
            op.feed = sp.feed;
            op.plunge = sp.plunge;
            if want.mills() {
                op.step_down = sp.step_down.min(op.depth.max(0.1));
            }
        }
    }
    // The summary's "T<k>" (the k-th operation) becomes the library tool's number.
    let summary: Vec<String> = summary
        .into_iter()
        .map(|l| {
            let digits: String = l.chars().skip(1).take_while(char::is_ascii_digit).collect();
            match (l.starts_with('T'), digits.parse::<usize>().ok().and_then(|k| k.checked_sub(1)).and_then(|k| ops.get(k))) {
                (true, Some(op)) if l[1 + digits.len()..].starts_with(' ') => format!("T{}{}", op.tool, &l[1 + digits.len()..]),
                _ => l,
            }
        })
        .collect();
    d.tools = lib;
    d.material = Some(material);
    d.cam = ops;
    let ops = ops_json(&d);
    commit(s, d);
    Ok(json!({"ops": ops, "summary": summary}))
}

fn material_name(m: cam2d::Material) -> &'static str {
    match m {
        cam2d::Material::Aluminium => "aluminium",
        cam2d::Material::Steel => "steel",
        cam2d::Material::Stainless => "stainless",
        cam2d::Material::Plastic => "plastic",
        cam2d::Material::Wood => "wood",
    }
}

fn tools(s: &mut Session, _: &Value) -> Result<Value> {
    let d = page(s);
    Ok(json!({
        "tools": d.tool_library(),
        "machine": d.machine_or_default(),
        "material": material_name(d.material.unwrap_or_default()),
        "kinds": ToolType::ALL.iter().map(|k| json!({"id": k.id(), "label": k.label()})).collect::<Vec<_>>(),
        "spindles": cam_tools::SPINDLES,
    }))
}

/// `base` with the keys of `over` laid on it (as JSON), read back.
fn merged<T: serde::Serialize + serde::de::DeserializeOwned>(cmd: &str, base: &T, over: &Value) -> Result<T> {
    let mut v = serde_json::to_value(base).map_err(|e| bad(cmd, e.to_string()))?;
    if let (Some(o), Some(src)) = (v.as_object_mut(), over.as_object()) {
        for (k, x) in src {
            o.insert(k.clone(), x.clone());
        }
    }
    serde_json::from_value(v).map_err(|e| bad(cmd, e.to_string()))
}

fn tool_set(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "cam.tool_set";
    let t = p.get("tool").filter(|t| t.is_object()).ok_or_else(|| bad(cmd, "`tool` must be an object with the tool's fields"))?;
    let mut d = page(s);
    let mut lib = d.tool_library();
    let number = num(t, "number").map(|n| n.round().clamp(1.0, 999.0) as u32).unwrap_or_else(|| lib.iter().map(|t| t.number).max().unwrap_or(0) + 1);
    let base = match lib.iter().find(|x| x.number == number) {
        Some(x) => x.clone(),
        None => {
            let kind = str_(t, "kind").map(|k| ToolType::from_id(k).ok_or_else(|| bad(cmd, format!("no tool kind `{k}`")))).transpose()?.unwrap_or_default();
            CamTool::new(number, kind, num(t, "diameter").unwrap_or(10.0))
        }
    };
    let mut tool: CamTool = merged(cmd, &base, t)?;
    tool.number = number;
    // A new size or kind with the old automatic name gets a new one.
    if tool.name.trim().is_empty() || (tool.name == base.default_name() && t.get("name").is_none()) {
        tool.name = tool.default_name();
    }
    tool.check().map_err(|e| bad(cmd, e))?;
    match lib.iter_mut().find(|x| x.number == number) {
        Some(x) => *x = tool,
        None => lib.push(tool),
    }
    if lib.len() > 500 {
        return Err(bad(cmd, "a library holds at most 500 tools"));
    }
    lib.sort_by_key(|t| t.number);
    d.tools = lib;
    let out = json!(d.tools);
    commit(s, d);
    Ok(json!({"tools": out}))
}

fn tool_remove(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "cam.tool_remove";
    let n = num(p, "number").ok_or_else(|| bad(cmd, "`number` must be a tool number"))?.round() as u32;
    let mut d = page(s);
    let mut lib = d.tool_library();
    let before = lib.len();
    lib.retain(|t| t.number != n);
    if lib.len() == before {
        return Err(bad(cmd, format!("no tool T{n}")));
    }
    if lib.is_empty() {
        return Err(bad(cmd, "the library needs at least one tool"));
    }
    d.tools = lib;
    let out = json!(d.tools);
    commit(s, d);
    Ok(json!({"tools": out}))
}

fn machine_set(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "cam.machine";
    let mut d = page(s);
    let mut over = p.clone();
    let material = over.as_object_mut().and_then(|o| o.remove("material"));
    let m: CamMachine = merged(cmd, &d.machine_or_default(), &over)?;
    m.check().map_err(|e| bad(cmd, e))?;
    d.machine = Some(m);
    if let Some(v) = material {
        let m: cam2d::Material = serde_json::from_value(v).map_err(|_| bad(cmd, "`material` must be aluminium, steel, stainless, plastic or wood"))?;
        d.material = Some(m);
    }
    let out = json!({"machine": d.machine_or_default(), "material": material_name(d.material.unwrap_or_default())});
    commit(s, d);
    Ok(out)
}

fn use_tool(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "cam.use_tool";
    let mut d = page(s);
    let i = index(cmd, &d, p)?;
    let n = num(p, "tool").ok_or_else(|| bad(cmd, "`tool` must be a library tool number"))?.round() as u32;
    let lib = d.tool_library();
    let tool = lib.iter().find(|t| t.number == n).cloned().ok_or_else(|| bad(cmd, format!("no tool T{n} in the library")))?;
    let mach = d.machine_or_default();
    let material = d.material.unwrap_or_default();
    let Some(op) = d.cam.get_mut(i) else { return Err(bad(cmd, "no operation")) };
    let fits = match op.kind {
        CamKind::Profile | CamKind::Pocket => tool.kind.mills(),
        CamKind::Drill => tool.kind.drills(),
        CamKind::Cut => matches!(tool.kind, ToolType::Laser | ToolType::Plasma),
        CamKind::Turn => tool.kind == ToolType::Turning,
    };
    if !fits {
        return Err(bad(cmd, format!("a {} does not do this operation", tool.kind.label().to_lowercase())));
    }
    op.tool = tool.number;
    op.diameter = tool.diameter;
    op.pitch = if tool.kind == ToolType::Tap { tool.pitch } else { 0.0 };
    if op.kind == CamKind::Drill && tool.kind == ToolType::Tap {
        op.peck = 0.0;
    }
    if tool.kind.mills() || tool.kind.drills() {
        let sp = cam_tools::speeds(&tool, material, &mach);
        op.rpm = sp.rpm;
        op.feed = sp.feed;
        op.plunge = sp.plunge;
        if tool.kind.mills() {
            op.step_down = sp.step_down.min(op.depth.max(0.1));
        }
    }
    let ops = ops_json(&d);
    commit(s, d);
    Ok(json!({"ops": ops}))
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
    fn the_tool_library_machine_and_tapping() {
        let mut s = Session::default();
        let lib = run(&mut s, "cam.tools", json!({}));
        assert!(lib["tools"].as_array().unwrap().len() >= 10);
        assert_eq!(lib["machine"]["spindle"], "BT40");
        run(&mut s, "cam.machine", json!({"spindle": "HSK63A", "max_rpm": 12000, "material": "steel"}));
        let t = run(&mut s, "cam.tool_set", json!({"tool": {"number": 30, "kind": "tap", "diameter": 12}}));
        let tap = t["tools"].as_array().unwrap().iter().find(|t| t["number"] == 30).unwrap().clone();
        assert_eq!((tap["pitch"].as_f64(), tap["name"].as_str()), (Some(1.75), Some("M12x1.75 tap")));
        let r = run(&mut s, "draft2d.add", json!({"shapes": [{"kind": "rectangle", "p0": [0, 0], "p1": [60, 40]}, {"kind": "circle", "c": [30, 20], "r": 6}]}));
        let hole = r["ids"][1].clone();
        run(&mut s, "cam.add", json!({"kind": "drill", "ids": [hole], "depth": 20}));
        let r = run(&mut s, "cam.use_tool", json!({"index": 0, "tool": 30}));
        let op = &r["ops"][0];
        assert_eq!(op["pitch"].as_f64(), Some(1.75));
        assert!((op["feed"].as_f64().unwrap() - op["rpm"].as_f64().unwrap() * 1.75).abs() < 0.01, "{op}");
        let g = run(&mut s, "cam.gcode", json!({}));
        let code = g["gcode"].as_str().unwrap();
        assert!(code.contains("T30 M06 (M12X1.75 TAP)") && code.contains("M29 S") && code.contains("G98 G84"), "{code}");
        // A tap cannot mill; a tool not in the library is refused; removing a tool works.
        run(&mut s, "cam.add", json!({"kind": "profile", "ids": [r["ops"][0]["ids"][0]]}));
        assert!(s.execute("cam.use_tool", &json!({"index": 1, "tool": 30})).is_err());
        assert!(s.execute("cam.use_tool", &json!({"index": 1, "tool": 999})).is_err());
        run(&mut s, "cam.tool_remove", json!({"number": 30}));
        assert!(run(&mut s, "cam.tools", json!({}))["tools"].as_array().unwrap().iter().all(|t| t["number"] != 30));
        // Auto CAM takes its tools from the library and adds the sizes it lacks.
        let r = run(&mut s, "cam.auto", json!({"machine": "mill", "material": "steel", "thickness": 8}));
        let lib = run(&mut s, "cam.tools", json!({}));
        for op in r["ops"].as_array().unwrap() {
            assert!(lib["tools"].as_array().unwrap().iter().any(|t| t["number"] == op["tool"]), "{op}");
            assert!(op["rpm"].as_f64().unwrap() <= 12000.0);
        }
        assert!(r["summary"].as_array().unwrap().iter().any(|l| l.as_str().unwrap().starts_with('T')), "{r}");
    }

    #[test]
    fn auto_cam_drills_the_drill_sizes_and_mills_the_rest() {
        let mut s = Session::default();
        run(
            &mut s,
            "draft2d.add",
            json!({"shapes": [
                {"kind": "rectangle", "p0": [0, 0], "p1": [200, 120]},
                {"kind": "circle", "c": [100, 60], "r": 30},
                {"kind": "circle", "c": [20, 20], "r": 4},
                {"kind": "circle", "c": [180, 20], "r": 4},
                {"kind": "circle", "c": [20, 100], "r": 3}
            ]}),
        );
        let r = run(&mut s, "cam.auto", json!({"machine": "mill", "material": "aluminium", "thickness": 10}));
        let ops = r["ops"].as_array().unwrap();
        let names: Vec<&str> = ops.iter().map(|o| o["name"].as_str().unwrap()).collect();
        assert_eq!(names, ["Drill Ø6", "Drill Ø8", "Profile D12 end mill"], "{r}");
        assert_eq!(ops[1]["ids"].as_array().unwrap().len(), 2);
        assert!(ops.iter().all(|o| o["kind"] != "pocket"));
        let g = run(&mut s, "cam.gcode", json!({}));
        assert!(g["gcode"].as_str().unwrap().contains("T03 M06"), "{g}");
        // The D12 end mill is the library's T3; the drills it lacked are added to it.
        assert_eq!(ops[2]["tool"], 3);
        assert!(ops[0]["tool"] != ops[1]["tool"] && ops[0]["tool"].as_u64().unwrap() > 15, "{r}");
        // The same page on a laser is one cut; plasma refuses wood.
        let r = run(&mut s, "cam.auto", json!({"machine": "laser", "material": "steel", "thickness": 3}));
        assert_eq!(r["ops"].as_array().unwrap().len(), 1);
        assert!(s.execute("cam.auto", &json!({"machine": "plasma", "material": "wood", "thickness": 3})).is_err());
        assert!(s.execute("cam.auto", &json!({"machine": "mill", "material": "steel", "thickness": 0})).is_err());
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
        assert!(s.execute("cam.add", &json!({"kind": "grind", "ids": ["e1"]})).is_err());
        assert!(s.execute("cam.add", &json!({"kind": "profile", "ids": []})).is_err());
    }
}
