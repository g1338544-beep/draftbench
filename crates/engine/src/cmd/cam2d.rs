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
        "machine: mill|laser|plasma|lathe, material: aluminium|steel|stainless|plastic|wood, thickness (mm; for a lathe, bar: its diameter, 0 or none to work it out): replaces the operations with a whole program for every closed shape on the page (drill-size holes drilled, the rest milled or cut, speeds and feeds from the material); on a mill, in machining order: face?: bool or mm (the top faced first, the stock's allowance above the part, cam.stock top; a number sets it; default true; 0 or false: none), rough leaving 0.3 mm, semi?: bool (a pass leaving 0.1 mm; default for steel and stainless), spot?: bool (default true), drill, tap?: bool (holes of a metric tap drill size tapped M3–M12; default false), chamfer?: mm (default 0.5; 0 or false: none), then finishing cuts the part free → ops, summary",
    ),
    CommandSpec::new("cam.stock", "CAM Stock", stock_cmd).icon("compute").doc_only().params(
        "side?, top?, bottom?: mm (allowances round the part: each side, on top to face off, under it to hold by in the vise and take off in a second setup; default 2.5, 1, 8), round?: mm (sizes rounded up to it; default 1), height?: mm (a flat part's height), fixed?: bool, size?: [length, width, height] (a fixed stock, the part centred, its top `top` below the stock's) → stock",
    ),
    CommandSpec::new("cam.sort", "Sort CAM Operations", sort).icon("compute").doc_only().params(
        "No parameters: puts the operations in machining order (face, rough, semi-finish, spot drill, drill, tap, early chamfers, finish, chamfers), keeping the order within each step → ops",
    ),
    CommandSpec::new("cam.check", "Check CAM Program", check).icon("compute").doc_only().noundo().params(
        "No parameters: the check before cutting → findings: [{op (from 0, or null), severity: warn|stop, text}], ok (no stop)",
    ),
    CommandSpec::new("cam.auto3d", "Auto CAM 3D", auto3d).icon("compute").doc_only().params(
        "material?: aluminium|steel|stainless|plastic|wood (default the page's), rough_tool?, finish_tool? (library numbers; default the biggest flat end mill up to 12 and the smallest ball end mill), stepover? (finishing, mm; default 0.5), waterline? (bool, default true: waterline loops round the steep walls before the parallel finish): replaces the operations with 3-axis roughing and finishing of the shown 3D model → ops, summary",
    ),
    CommandSpec::new("cam.edit", "Change CAM Operation", edit).icon("edit").doc_only().params(
        "index, and any of: name, ids, side: outside|inside|on, tool (number), diameter (mm; the kerf for a cut), depth, step_down, stepover (share of the diameter), stock, rpm, feed, plunge, safe_z, retract, peck, pierce (seconds), bar (lathe bar diameter, 0: worked out), max_rpm (lathe G50), coolant, enabled → ops",
    ),
    CommandSpec::new("cam.remove", "Remove CAM Operation", remove).icon("delete").doc_only().params("index → ops"),
    CommandSpec::new("cam.gcode", "CAM Program", program).noundo().doc_only().params(
        "program?: O number (default 1000), hold?: vise|clamps (default vise) → gcode (Fanuc style: G21, G90, G54, G43 tool length, G02/G03 arcs, G81/G83 drilling, M30), notes, cut_mm, rapid_mm, minutes (an estimate), checks (as cam.check), stock {lo, hi, top, bottom, size, part} (mill), setup: the setups as the shop would make them",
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
        ("angle", &mut op.angle),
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
        "rough3d" => CamKind::Rough3d,
        "finish3d" => CamKind::Finish3d,
        "waterline3d" | "waterline" => CamKind::Waterline3d,
        "face" => CamKind::Face,
        "spot" => CamKind::Spot,
        "chamfer" => CamKind::Chamfer,
        _ => return Err(bad(cmd, "`kind` must be profile, pocket, drill, cut, turn, rough3d, finish3d, waterline3d, face, spot or chamfer")),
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
    if op.ids.is_empty() && !op.kind.is_3d() && op.kind != CamKind::Face {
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
    let flag = |k: &str| p.get(k).and_then(Value::as_bool);
    let size = |k: &str, dflt: f64| match p.get(k) {
        Some(Value::Bool(false)) => Some(0.0),
        Some(Value::Bool(true)) => Some(if dflt > 0.0 { dflt } else { 0.5 }),
        Some(v) => v.as_f64().filter(|x| x.is_finite() && (0.0..=10.0).contains(x)),
        None => Some(dflt),
    };
    let dflt = cam2d::AutoOptions::default();
    let opt = cam2d::AutoOptions {
        face: size("face", dflt.face).ok_or_else(|| bad(cmd, "`face` must be 0 to 10 mm (or false)"))?,
        semi: flag("semi"),
        spot: flag("spot").unwrap_or(dflt.spot),
        tap: flag("tap").unwrap_or(dflt.tap),
        chamfer: size("chamfer", dflt.chamfer).ok_or_else(|| bad(cmd, "`chamfer` must be 0 to 10 mm (or false)"))?,
    };
    // The stock: the part's height, and the face allowance when one is given in mm.
    if machine == cam2d::Machine::Mill {
        let mut st = d.stock_or_default();
        st.height = thickness;
        if let Some(f) = num(p, "face").filter(|f| *f > 0.0 && *f <= 10.0) {
            st.top = f;
        }
        d.stock = Some(st);
    }
    let (mut ops, mut summary) = cam2d::auto_with(&d, machine, material, thickness, &opt).map_err(|e| bad(cmd, e))?;
    // The tools come from the library (a size it lacks is added to it), with its speeds and feeds.
    let mut lib = d.tool_library();
    let mach = d.machine_or_default();
    for op in &mut ops {
        let want = match op.kind {
            CamKind::Drill if op.pitch > 0.0 => ToolType::Tap,
            CamKind::Drill => ToolType::Drill,
            CamKind::Spot => ToolType::SpotDrill,
            CamKind::Face => ToolType::FaceMill,
            CamKind::Chamfer => ToolType::ChamferMill,
            CamKind::Turn => ToolType::Turning,
            CamKind::Cut if op.name.starts_with("Plasma") => ToolType::Plasma,
            CamKind::Cut => ToolType::Laser,
            CamKind::Profile | CamKind::Pocket | CamKind::Rough3d => ToolType::FlatMill,
            CamKind::Finish3d | CamKind::Waterline3d => ToolType::BallMill,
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
            if want.mills() && op.stage() == cam2d::Stage::Rough {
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
        CamKind::Profile | CamKind::Pocket | CamKind::Rough3d | CamKind::Finish3d | CamKind::Waterline3d => tool.kind.mills(),
        CamKind::Drill | CamKind::Spot => tool.kind.drills(),
        CamKind::Face => matches!(tool.kind, ToolType::FaceMill | ToolType::FlatMill | ToolType::BullMill),
        CamKind::Chamfer => matches!(tool.kind, ToolType::ChamferMill | ToolType::SpotDrill),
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

fn auto3d(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "cam.auto3d";
    let map = surface_map(s).ok_or_else(|| bad(cmd, "there is no 3D model shown to cut"))?;
    let mut d = page(s);
    let material = match str_(p, "material") {
        Some(m) => serde_json::from_value::<cam2d::Material>(json!(m)).map_err(|_| bad(cmd, "`material` must be aluminium, steel, stainless, plastic or wood"))?,
        None => d.material.unwrap_or_default(),
    };
    let mut lib = d.tool_library();
    let mach = d.machine_or_default();
    let pick = |lib: &Vec<CamTool>, key: &str, kind: ToolType, best: &dyn Fn(&CamTool, &CamTool) -> std::cmp::Ordering| -> Option<CamTool> {
        match num(p, key) {
            Some(n) => lib.iter().find(|t| t.number == n.round() as u32).cloned(),
            None => lib.iter().filter(|t| t.kind == kind).max_by(|a, b| best(a, b)).cloned(),
        }
    };
    let rough_t = pick(&lib, "rough_tool", ToolType::FlatMill, &|a, b| {
        let ok = |t: &CamTool| t.diameter <= 12.0;
        (ok(a), a.diameter).partial_cmp(&(ok(b), b.diameter)).unwrap_or(std::cmp::Ordering::Equal)
    });
    let mut finish_t = pick(&lib, "finish_tool", ToolType::BallMill, &|a, b| b.diameter.total_cmp(&a.diameter));
    if finish_t.is_none() {
        let n = lib.iter().map(|t| t.number).max().unwrap_or(0) + 1;
        let t = CamTool::new(n, ToolType::BallMill, 6.0);
        lib.push(t.clone());
        finish_t = Some(t);
    }
    let rough_t = rough_t.ok_or_else(|| bad(cmd, "the library has no flat end mill for roughing"))?;
    let finish_t = finish_t.ok_or_else(|| bad(cmd, "no ball end mill"))?;
    let deep = -map.floor;
    let mut ops = Vec::new();
    let mut summary = Vec::new();
    let coolant = material != cam2d::Material::Wood && material != cam2d::Material::Plastic;
    let tool_of = |lib: &mut Vec<CamTool>, kind: ToolType, dia: f64| -> CamTool {
        if let Some(t) = lib.iter().find(|t| t.kind == kind && (t.diameter - dia).abs() < 1e-6) {
            return t.clone();
        }
        if matches!(kind, ToolType::FaceMill | ToolType::SpotDrill)
            && let Some(t) = lib.iter().find(|t| t.kind == kind)
        {
            return t.clone();
        }
        let n = lib.iter().map(|t| t.number).max().unwrap_or(0) + 1;
        let t = CamTool::new(n, kind, dia);
        lib.push(t.clone());
        t
    };
    // 1. Face the raw top down to the model's top (Z0).
    let mut st = d.stock_or_default();
    if let Some(f) = num(p, "face").filter(|v| v.is_finite() && (0.0..=10.0).contains(v)) {
        st.top = f;
    }
    st.height = 0.0;
    let face = st.top;
    d.stock = Some(st);
    if face > 0.0 {
        let t = tool_of(&mut lib, ToolType::FaceMill, 50.0);
        let sp = cam_tools::speeds(&t, material, &mach);
        let op = CamOp {
            name: format!("Face {} mm", face),
            tool: t.number,
            diameter: t.diameter,
            depth: face,
            step_down: face.max(0.1),
            rpm: sp.rpm,
            feed: sp.feed,
            plunge: sp.plunge,
            coolant,
            ids: Vec::new(),
            ..CamOp::new(CamKind::Face)
        };
        summary.push(format!("T{} {}: face {} mm off the top, S{} F{}", t.number, t.name, face, sp.rpm, sp.feed));
        ops.push(op);
    }
    // The cutters must reach the bottom of the model with their holders clear of the top.
    for t in [&rough_t, &finish_t] {
        let need = (deep + 8.0).ceil();
        if t.stickout < need
            && let Some(x) = lib.iter_mut().find(|x| x.number == t.number)
        {
            x.stickout = need.min(x.diameter * 12.0).max(x.stickout);
            if x.flute_length < deep + 1.0 {
                x.flute_length = x.flute_length.max((deep + 1.0).min(x.stickout - 2.0));
            }
            summary.push(format!("T{}: stick-out set to {} mm to reach {} mm down: set the tool out that far", x.number, x.stickout, deep));
        }
    }
    for (kind, t) in [(CamKind::Rough3d, &rough_t), (CamKind::Finish3d, &finish_t)] {
        let sp = cam_tools::speeds(t, material, &mach);
        let mut op = CamOp { tool: t.number, diameter: t.diameter, rpm: sp.rpm, feed: sp.feed, plunge: sp.plunge, coolant: material != cam2d::Material::Wood && material != cam2d::Material::Plastic, ..CamOp::new(kind) };
        if kind == CamKind::Rough3d {
            op.step_down = sp.step_down.min(deep.max(0.1));
            summary.push(format!("T{} {}: roughing {} mm a level, {} mm left on, S{} F{}", t.number, t.name, op.step_down, op.stock, sp.rpm, sp.feed));
        } else {
            let step = num(p, "stepover").filter(|v| *v > 0.01 && *v < 50.0).unwrap_or(0.5);
            op.stepover = step / t.diameter.max(0.1);
            // The steep walls first, round and round at one height after another (parallel
            // passes leave them rough), when the model is deep enough to have walls.
            if deep > 2.0 && bool_(p, "waterline").unwrap_or(true) {
                let wl = CamOp { step_down: step, stepover: op.stepover, ..CamOp { tool: op.tool, diameter: op.diameter, rpm: op.rpm, feed: op.feed, plunge: op.plunge, coolant: op.coolant, ..CamOp::new(CamKind::Waterline3d) } };
                summary.push(format!("T{} {}: waterline round the walls every {} mm down, S{} F{}", t.number, t.name, step, sp.rpm, sp.feed));
                ops.push(wl);
            }
            summary.push(format!("T{} {}: finishing passes {} mm apart, S{} F{}", t.number, t.name, step, sp.rpm, sp.feed));
        }
        ops.push(op);
    }
    // The holes on the page (circles of a drill size, as FROM3D draws them): spot drilled, then
    // drilled through the model, before the finishing passes.
    let mut holes: Vec<(f64, Vec<String>)> = Vec::new();
    for e in &d.entities {
        if let solidcraft_doc::draft2d::Shape::Circle { r, .. } = e.shape
            && !["DIM", "TEXT", "CENTER", "HIDDEN"].contains(&e.layer.as_str())
            && let Some(size) = cam2d::drill_size(2.0 * r)
        {
            match holes.iter_mut().find(|h| (h.0 - size).abs() < 1e-9) {
                Some(h) => h.1.push(e.id.clone()),
                None => holes.push((size, vec![e.id.clone()])),
            }
        }
    }
    holes.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut hole_ops = Vec::new();
    if !holes.is_empty() {
        let t = tool_of(&mut lib, ToolType::SpotDrill, 10.0);
        let sp = cam_tools::speeds(&t, material, &mach);
        for (size, ids) in &holes {
            // A 90° point as wide as the hole and 0.4 mm more: it starts the drill and chamfers the hole.
            let depth = ((size.min(t.diameter) + 0.4) / 2.0 * 100.0).round() / 100.0;
            hole_ops.push(CamOp { name: format!("Spot Ø{}", size), ids: ids.clone(), tool: t.number, diameter: t.diameter, depth, rpm: sp.rpm, feed: sp.feed, plunge: sp.plunge, coolant, ..CamOp::new(CamKind::Spot) });
        }
        summary.push(format!("T{} {}: spot drill {} hole(s), each chamfered 0.2 mm", t.number, t.name, holes.iter().map(|h| h.1.len()).sum::<usize>()));
        for (size, ids) in &holes {
            let t = tool_of(&mut lib, ToolType::Drill, *size);
            let sp = cam_tools::speeds(&t, material, &mach);
            let depth = ((deep + 0.3 * size + 0.5) * 10.0).round() / 10.0;
            let peck = if depth > 3.0 * size { *size } else { 0.0 };
            hole_ops.push(CamOp { name: format!("Drill Ø{}", size), ids: ids.clone(), tool: t.number, diameter: t.diameter, depth, peck, rpm: sp.rpm, feed: sp.feed, plunge: sp.plunge, coolant, ..CamOp::new(CamKind::Drill) });
            summary.push(format!(
                "T{} {}: drill {} hole(s) through, {} mm{}",
                t.number,
                t.name,
                ids.len(),
                depth,
                if peck > 0.0 { format!(", peck {peck} (G83)") } else { String::new() }
            ));
        }
    }
    let at = ops.iter().position(|o| matches!(o.kind, CamKind::Finish3d | CamKind::Waterline3d)).unwrap_or(ops.len());
    for (k, op) in hole_ops.into_iter().enumerate() {
        ops.insert(at + k, op);
    }
    let size = map.size;
    summary.insert(0, format!("3D model {:.1} × {:.1} × {:.1} mm, its top at Z0", size.x, size.y, deep));
    d.tools = lib;
    d.material = Some(material);
    d.cam = ops;
    let ops = ops_json(&d);
    commit(s, d);
    Ok(json!({"ops": ops, "summary": summary}))
}

fn sort(s: &mut Session, _p: &Value) -> Result<Value> {
    let mut d = page(s);
    cam2d::sort_ops(&mut d.cam);
    let ops = ops_json(&d);
    commit(s, d);
    Ok(json!({"ops": ops}))
}

fn check(s: &mut Session, _p: &Value) -> Result<Value> {
    let d = page(s);
    let f = cam2d::preflight(&d, &d.cam);
    let ok = !f.iter().any(|x| x.severity == cam2d::Severity::Stop);
    Ok(json!({"findings": f, "ok": ok}))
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

/// The shown bodies of the 3D model as a height map (their top at Z0), for 3D operations.
pub fn surface_map(s: &Session) -> Option<solidcraft_doc::cam3d::SurfaceMap> {
    let world = s.world_state();
    let mut tris: Vec<[[f64; 3]; 3]> = Vec::new();
    for b in world.bodies.iter().filter(|b| s.body_visible(&b.name)) {
        let Ok(mesh) = b.body.display_mesh(0.02) else { continue };
        for t in &mesh.triangles {
            let p = |i: u32| mesh.positions.get(i as usize).map(|v| [v.x, v.y, v.z]);
            if let (Some(a), Some(b), Some(c)) = (p(t[0]), p(t[1]), p(t[2])) {
                tris.push([a, b, c]);
            }
            if tris.len() > 4_000_000 {
                return None;
            }
        }
    }
    solidcraft_doc::cam3d::SurfaceMap::from_triangles(&tris, 0.25)
}

type Made = (String, Vec<String>, Option<solidcraft_doc::cam3d::SurfaceMap>);

fn make(s: &Session, p: &Value, cmd: &str) -> Result<Made> {
    let d = page(s);
    let program = num(p, "program").map_or(1000, |n| n.round().clamp(1.0, 9999.0) as u32);
    let mut map = if d.cam.iter().any(|o| o.enabled && (o.kind.is_3d() || (o.kind == CamKind::Face && o.ids.is_empty()))) { surface_map(s) } else { None };
    // Holes drilled are passed over by the 3D passes, not dipped into.
    if let Some(m) = map.as_mut() {
        let ids: Vec<String> = d.cam.iter().filter(|o| o.enabled && matches!(o.kind, CamKind::Drill | CamKind::Spot)).flat_map(|o| o.ids.clone()).collect();
        for o in cam2d::outlines(&d, &ids).0 {
            if let cam2d::Outline::Circle(c, r) = o {
                m.cap(c, r);
            }
        }
    }
    let (g, notes) = cam2d::gcode_with(&d, &d.cam, program, &s.doc.name, map.as_ref()).map_err(|e| bad(cmd, e))?;
    Ok((g, notes, map))
}

fn program(s: &mut Session, p: &Value) -> Result<Value> {
    let (g, notes, map) = make(s, p, "cam.gcode")?;
    let d = page(s);
    let (mut cut, mut rapid, mut minutes) = cam2d::stats(&d, &d.cam);
    // 3D passes and facing over the model are counted from the program itself.
    if d.cam.iter().any(|o| o.enabled && (o.kind.is_3d() || (o.kind == CamKind::Face && o.ids.is_empty()))) {
        use solidcraft_doc::cam_sim::{SimKind, read};
        let sim = read(&g, SimKind::Mill, &d.machine_or_default());
        let len = |q: &solidcraft_doc::cam_sim::Seg| ((q.b[0] - q.a[0]).powi(2) + (q.b[1] - q.a[1]).powi(2) + (q.b[2] - q.a[2]).powi(2)).sqrt();
        cut = (sim.segs.iter().filter(|q| !q.rapid).map(len).sum::<f64>()).round();
        rapid = (sim.segs.iter().filter(|q| q.rapid).map(len).sum::<f64>()).round();
        minutes = (sim.minutes * 100.0).round() / 100.0;
    }
    let mut checks = cam2d::preflight(&d, &d.cam);
    // The stock and how the part is set up on the machine.
    let mill = d.cam.iter().any(|o| o.enabled && !matches!(o.kind, CamKind::Cut | CamKind::Turn));
    let (stock, setup) = match (mill, cam2d::part_box(&d, &d.cam, map.as_ref())) {
        (true, Some(part)) => {
            let st = d.stock_or_default();
            let b = st.around(&part);
            let vise = p.get("hold").and_then(Value::as_str) != Some("clamps");
            let notes = cam2d::setup_notes(&d, &part, vise);
            for n in notes.iter().filter(|n| n.starts_with('!')) {
                checks.push(cam2d::Finding { op: None, severity: cam2d::Severity::Warn, text: n.trim_start_matches("! ").to_string() });
            }
            let face = d.cam.iter().filter(|o| o.enabled && o.kind == CamKind::Face).map(|o| o.depth).fold(0.0, f64::max);
            if b.top > 0.05 && face + 1e-6 < b.top {
                checks.push(cam2d::Finding { op: None, severity: cam2d::Severity::Warn, text: format!("{} mm of stock stands above Z0 but {} mm is faced off: the first cuts meet it", num_s(b.top), num_s(face)) });
            }
            (
                json!({"lo": [b.lo.x, b.lo.y], "hi": [b.hi.x, b.hi.y], "top": b.top, "bottom": b.bottom, "size": b.size(), "part": {"lo": [part.lo.x, part.lo.y], "hi": [part.hi.x, part.hi.y], "height": part.height}}),
                notes,
            )
        }
        _ => (Value::Null, Vec::new()),
    };
    Ok(json!({"gcode": g, "notes": notes, "cut_mm": cut, "rapid_mm": rapid, "minutes": minutes, "checks": checks, "stock": stock, "setup": setup}))
}

fn num_s(v: f64) -> String {
    let t = format!("{:.2}", v);
    t.trim_end_matches('0').trim_end_matches('.').to_string()
}

fn stock_cmd(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "cam.stock";
    let mut d = page(s);
    let mut st = d.stock_or_default();
    if let Some(f) = p.get("fixed").and_then(Value::as_bool) {
        st.fixed = f;
    }
    for (k, v) in [("side", &mut st.side), ("top", &mut st.top), ("bottom", &mut st.bottom), ("round", &mut st.round), ("height", &mut st.height)] {
        if let Some(x) = num(p, k) {
            *v = x;
        }
    }
    if let Some(a) = p.get("size").and_then(Value::as_array) {
        for (k, v) in a.iter().take(3).enumerate() {
            if let (Some(x), Some(slot)) = (v.as_f64(), st.size.get_mut(k)) {
                *slot = x;
            }
        }
        st.fixed = true;
    }
    st.check().map_err(|e| bad(cmd, e))?;
    d.stock = Some(st.clone());
    commit(s, d);
    Ok(json!({"stock": st}))
}

fn export(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "cam.export";
    let path = str_(p, "path").filter(|x| !x.is_empty()).ok_or_else(|| bad(cmd, "`path` must name the file to write"))?;
    let (g, notes, _) = make(s, p, cmd)?;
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
    fn auto_cam_3d_roughs_and_finishes_the_model() {
        let mut s = Session::default();
        // A box with a sphere sunk into its top: a dish to machine.
        run(&mut s, "solid.box", json!({"length": 60, "width": 40, "height": 20, "corner": [10, 5, 0]}));
        run(&mut s, "solid.sphere", json!({"diameter": 30, "center": [40, 25, 25], "operation": "cut"}));
        let r = run(&mut s, "cam.auto3d", json!({"material": "aluminium"}));
        let ops = r["ops"].as_array().unwrap();
        assert_eq!(ops.len(), 4, "{r}");
        assert_eq!(ops[0]["kind"], "face", "{r}");
        assert_eq!(ops[2]["kind"], "waterline3d", "{r}");
        assert!(r["summary"][0].as_str().unwrap().contains("60.0 × 40.0 × 20.0"), "{r}");
        let g = run(&mut s, "cam.gcode", json!({}));
        let code = g["gcode"].as_str().unwrap();
        // The model sits from X10 to X70: the passes run a tool radius past it, the top is Z0.
        let rough = code.find("3D ROUGH").unwrap_or(0);
        let xs: Vec<f64> = code[rough..].lines().filter(|l| !l.contains("G28")).filter_map(|l| l.split_whitespace().find(|w| w.starts_with('X')).and_then(|w| w[1..].parse().ok())).collect();
        let (lo, hi) = (xs.iter().copied().fold(f64::MAX, f64::min), xs.iter().copied().fold(f64::MIN, f64::max));
        assert!(lo > 0.0 && lo < 10.0 && hi > 70.0 && hi < 80.0, "{lo} {hi}");
        // The dish's bottom (Z-15 from the top, less the ball's radius share) is reached by finishing.
        let zs: Vec<f64> = code.lines().filter(|l| !l.contains("G28")).filter_map(|l| l.split_whitespace().find(|w| w.starts_with('Z')).and_then(|w| w[1..].parse().ok())).collect();
        let deepest = zs.iter().copied().fold(f64::MAX, f64::min);
        assert!(deepest < -14.0 && deepest > -20.5, "{deepest}");
        assert!(code.contains("3D ROUGH") && code.contains("3D FINISH") && code.contains("3D WATERLINE"), "{}", &code[..400]);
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
        // In machining order: face, rough, spot, drill, chamfer while the part is held, then the
        // finishing pass cuts it free.
        assert_eq!(names, ["Face 1 mm", "Rough D12 end mill", "Spot Ø6", "Spot Ø8", "Drill Ø6", "Drill Ø8", "Chamfer 0.5 mm", "Finish D12 end mill"], "{r}");
        assert_eq!(ops[5]["ids"].as_array().unwrap().len(), 2);
        assert!(ops.iter().all(|o| o["kind"] != "pocket"));
        assert_eq!((ops[1]["stock"].as_f64(), ops[7]["stock"].as_f64(), ops[7]["depth"].as_f64()), (Some(0.3), Some(0.0), Some(10.5)));
        let g = run(&mut s, "cam.gcode", json!({}));
        assert!(g["gcode"].as_str().unwrap().contains("T03 M06"), "{g}");
        assert_eq!(g["checks"].as_array().map(Vec::len), Some(0), "{}", g["checks"]);
        // The D12 end mill is the library's T3 (roughing and finishing); the drills it lacked are added.
        assert_eq!((ops[1]["tool"].as_u64(), ops[7]["tool"].as_u64()), (Some(3), Some(3)));
        assert!(ops[4]["tool"] != ops[5]["tool"] && ops[4]["tool"].as_u64().unwrap() > 15, "{r}");
        // Steel adds a semi-finishing pass; options leave steps out; taps follow their drills.
        let r = run(&mut s, "cam.auto", json!({"machine": "mill", "material": "steel", "thickness": 10, "face": 0, "spot": false, "chamfer": false, "tap": true}));
        let names: Vec<&str> = r["ops"].as_array().unwrap().iter().map(|o| o["name"].as_str().unwrap()).collect();
        assert_eq!(names, ["Rough D12 end mill", "Semi-finish D12 end mill", "Drill Ø6", "Drill Ø8", "Finish D12 end mill"], "{r}");
        // Out of order, Sort puts it right and the check says so before.
        let mut d = s.doc.draft2d.clone();
        d.cam.swap(0, 4);
        super::commit(&mut s, d);
        let c = run(&mut s, "cam.check", json!({}));
        assert!(c["findings"].as_array().unwrap().iter().any(|f| f["text"].as_str().unwrap().contains("Sort")), "{c}");
        run(&mut s, "cam.sort", json!({}));
        let names: Vec<String> = s.doc.draft2d.cam.iter().map(|o| o.name.clone()).collect();
        assert_eq!(names[0], "Rough D12 end mill");
        assert_eq!(names[4], "Finish D12 end mill");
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
