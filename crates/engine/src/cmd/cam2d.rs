//! CAM on the 2D page as commands: operations (profile, pocket, drill, laser or plasma cut) on
//! the page's shapes, kept in the design with the page, and their Fanuc-style G-code.

use serde_json::{Value, json};
use solidcraft_doc::cam_tools::{self, CamMachine, CamTool, ToolType};
use solidcraft_doc::cam2d::{self, CamKind, CamOp, Side};
use solidcraft_doc::draft2d::Draft2d;

use super::CommandSpec;
use crate::params::{bad, bool_, num, str_};
use crate::{EngineError, Result, Session};

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new("cam.face_only","Face stock only",face_only).icon("compute").doc_only().params("tool?: face mill number. Use Stock top and disable other operations."),
    CommandSpec::new("cam.selected","CAM selection",selected).icon("compute").doc_only().params("kind: drill|finish3d|rough3d|waterline3d, ids, depth (drill), stepover (mm), only (disable previous operations), material, spiral"),
    CommandSpec::new("cam.tools", "CAM Tool Library", tools).icon("list").noundo().doc_only().params(
        "No parameters → tools (the library: number, name, kind, grade, diameter, corner_radius, flutes, flute_length, stickout, tip_angle, pitch, holder, holder_diameter, holder_length, vc, fz), machine {name, spindle, max_rpm, max_feed, rapid, travel, tool_change}, material, kinds, spindles",
    ),
    CommandSpec::new("cam.tool_set", "Set CAM Tool", tool_set).icon("edit").doc_only().params(
        "tool: {number, and any of the library fields; kind: flat_mill|ball_mill|bull_mill|face_mill|chamfer_mill|drill|spot_drill|tap|turning|laser|plasma}: adds the tool or changes the one with that number (a new one from kind and diameter gets the usual shape) → tools",
    ),
    CommandSpec::new("cam.tool_remove", "Remove CAM Tool", tool_remove).icon("delete").doc_only().params("number → tools"),
    CommandSpec::new("cam.machine", "CAM Machine", machine_set).icon("settings").doc_only().params(
        "any of: name, spindle (BT30, BT40, HSK63A, …), max_rpm, max_feed, rapid (mm/min), travel: [x, y, z], tool_change (s); material: CAM material id → machine, material",
    ),
    CommandSpec::new("cam.use_tool", "Use Tool", use_tool).icon("edit").doc_only().params(
        "index (an operation), tool: a library tool number: the operation takes its size and speeds and feeds for the page's material on the machine (a tap sets the pitch) → ops",
    ),
    CommandSpec::new("cam.add", "Add CAM Operation", add).icon("compute").doc_only().params(
        "kind: profile|pocket|drill|cut (laser or plasma)|turn (lathe: the top half of the part drawn, page X along the spindle), ids: [2D page entity ids], and any of the settings of cam.edit → index, ops",
    ),
    CommandSpec::new("cam.auto", "Auto CAM", auto).icon("compute").doc_only().params(
        "machine: mill|laser|plasma|lathe, material: CAM material id, thickness (mm; for a lathe, bar: its diameter, 0 or none to work it out): replaces the operations with a whole program for every closed shape on the page (drill-size holes drilled, the rest milled or cut, speeds and feeds from the material); on a mill, in machining order: face?: bool or mm (the top faced first, the stock's allowance above the part, cam.stock top; a number sets it; default true; 0 or false: none), rough leaving 0.3 mm, semi?: bool (a pass leaving 0.1 mm; default for steel and stainless), spot?: bool (default true), drill, tap?: bool (holes of a metric tap drill size tapped M3–M12; default false), chamfer?: mm (default 0.5; 0 or false: none), then finishing cuts the part free → ops, summary",
    ),
    CommandSpec::new("cam.stock", "CAM Stock", stock_cmd).icon("compute").doc_only().params(
        "side?, top?, bottom?: mm (allowances round the part: each side, on top to face off, under it to hold by in the vise and take off in a second setup; default 2.5, 1, 8), round?: mm (sizes rounded up to it; default 1), height?: mm (a flat part's height), fixed?: bool, size?: [length, width, height] (a fixed stock, the part centred, its top `top` below the stock's), zero_xy?: auto|drawing|stock_centre|stock_front_left|stock_front_right|stock_back_left|stock_back_right|part_centre|custom (X0 Y0 of G54; auto: the back left corner in a vise, the front left on clamps; default drawing), zero_z?: part_top|stock_top|stock_bottom|custom (Z0), zero_at?: [x, y, z] (the custom point, in the drawing, the part's top at Z 0) → stock",
    ),
    CommandSpec::new("cam.sort", "Sort CAM Operations", sort).icon("compute").doc_only().params(
        "No parameters: puts the operations in machining order (face, rough, semi-finish, spot drill, drill, tap, early chamfers, finish, chamfers), keeping the order within each step → ops",
    ),
    CommandSpec::new("cam.check", "Check CAM Program", check).icon("compute").doc_only().noundo().params(
        "No parameters: the check before cutting → findings: [{op (from 0, or null), severity: warn|stop, text}], ok (no stop)",
    ),
    CommandSpec::new("cam.auto3d", "Auto CAM 3D", auto3d).icon("compute").doc_only().params(
        "material?: aluminium|steel|stainless|plastic|wood (default the page's), rough_tool?, finish_tool? (library numbers; default the biggest flat end mill up to 12 and the smallest ball end mill of 6 mm or more), stepover? (finishing, mm; default 0.5), waterline? (bool, default true: waterline loops round the steep walls before the parallel finish), rest? (bool, default true: a smaller flat end mill roughs where the roughing tool could not reach): replaces the operations with 3-axis roughing and finishing of the shown 3D model → ops, summary",
    ),
    CommandSpec::new("cam.edit", "Change CAM Operation", edit).icon("edit").doc_only().params(
        "index, and any of: name, ids, side: outside|inside|on, tool (number), diameter (mm; the kerf for a cut), depth, step_down, stepover (share of the diameter), stock, rpm, feed, plunge, safe_z, retract, peck, pierce (seconds), bar (lathe bar diameter, 0: worked out), max_rpm (lathe G50), pitch, angle, spiral (bool, 3D rough/finish), steep (3D finish: only where flatter than this many degrees, 0: all over), caps: [ids] (3D: closed shapes covered over at their rim for this operation), avoid: [ids] (3D: closed shapes the tool keeps out of), rest (3D: rest machining after a bigger flat end mill of this diameter, 0: off; ids is the boundary cut inside), coolant, enabled → ops",
    ),
    CommandSpec::new("cam.remove", "Remove CAM Operation", remove).icon("delete").doc_only().params("index → ops"),
    CommandSpec::new("cam.gcode", "CAM Program", program).icon("cam_gcode").noundo().doc_only().params(
        "program?: O number (default 1000), hold?: vise|clamps (default vise) → gcode (Fanuc style: G21, G90, G54, G43 tool length, G02/G03 arcs, G81/G83 drilling, M30), notes, cut_mm, rapid_mm, minutes (an estimate), checks (as cam.check), stock {lo, hi, top, bottom, size, part} (mill), setup: the setups as the shop would make them",
    ),
    CommandSpec::new("cam.export", "Export NC", export).icon("cam_nc").noundo().doc_only().params("path: the .nc file to write, program?: O number, split?: bool (false: one program; true: one program for each tool in turn, written next to `path` as <name>-01-T3-<operations>.nc and numbered on from the O number, to send one at a time and change the tool between) → path, lines, or files: [{path, program, tool, ops, lines}]"),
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
    for (key, list) in [("caps", &mut op.caps), ("avoid", &mut op.avoid)] {
        if let Some(a) = p.get(key) {
            let a = a.as_array().ok_or_else(|| bad(cmd, format!("`{key}` must list entity ids")))?;
            *list = a.iter().take(10_000).filter_map(|v| v.as_str().map(str::to_string)).collect();
        }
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
        ("steep", &mut op.steep),
        ("rest", &mut op.rest),
    ] {
        if let Some(v) = p.get(k) {
            *f = v.as_f64().filter(|x| x.is_finite()).ok_or_else(|| bad(cmd, format!("`{k}` must be a number")))?;
        }
    }
    if let Some(v) = p.get("spiral") {
        op.spiral = v.as_bool().ok_or_else(|| bad(cmd, "spiral must be a boolean"))?;
    }
    if let Some(b) = bool_(p, "coolant") {
        op.coolant = b;
    }
    if let Some(b) = bool_(p, "enabled") {
        op.enabled = b;
    }
    op.check().map_err(|e| bad(cmd, e))
}

fn face_only(s:&mut Session,p:&Value)->Result<Value>{
    let cmd="cam.face_only";
    let mut d=page(s);
    let depth=d.stock_or_default().top;
    if !depth.is_finite() || depth<=0. {return Err(bad(cmd,"Set a positive Top / facing allowance in Stock first."));}
    let map=map_for_plan(s,1e12).ok_or_else(||bad(cmd,"No visible part"))?;
    let part=cam2d::PartBox{lo:map.lo,hi:map.lo+map.size,height:-map.floor};
    let blank=d.stock_or_default().around(&part);
    if blank.size()[0]+1e-6<map.size.x || blank.size()[1]+1e-6<map.size.y || blank.bottom>map.floor+1e-6{return Err(bad(cmd,"Stock too small"));}
    let lib=d.tool_library();
    let t=lib.iter().find(|t|t.kind==ToolType::FaceMill && p["tool"].as_u64().is_none_or(|n|n==u64::from(t.number))).ok_or_else(||bad(cmd,"Select a face mill in Tools"))?;
    let material=d.material.unwrap_or_default();
    let sp=cam_tools::speeds(t,material,&d.machine_or_default());
    let at=d.cam.iter().position(|o|o.kind==CamKind::Face && o.ids.is_empty() && o.tool==t.number && (o.depth-depth).abs()<1e-6);
    for o in &mut d.cam{o.enabled=false;}
    if let Some(i)=at{d.cam[i].enabled=true;}else{
        if d.cam.len()>=cam2d::MAX_OPS{return Err(bad(cmd,"Too many operations"));}
        let op=CamOp{name:format!("Face {} mm",num_s(depth)),depth,tool:t.number,diameter:t.diameter,
            step_down:depth.min(sp.step_down).min(1.),rpm:sp.rpm,feed:sp.feed,plunge:sp.plunge,coolant:material.metal(),
            safe_z:(depth+5.).max(10.),..CamOp::new(CamKind::Face)};
        op.check().map_err(|e|bad(cmd,e))?;
        d.cam.insert(0,op);
    }
    let ops=ops_json(&d);commit(s,d);Ok(json!({"ops":ops}))
}

/// Build the requested operations atomically. A failed selection never falls back to the whole model.
fn selected(s:&mut Session,p:&Value)->Result<Value>{
    use solidcraft_doc::draft2d::Shape;
    let cmd="cam.selected";
    let mut d=page(s);
    let material=if let Some(v)=p.get("material"){serde_json::from_value(v.clone()).map_err(|_|bad(cmd,"invalid material"))?}else{d.material.unwrap_or_default()};
    // Build local helper geometry on the draft copy, committing it with the operation.
    let ids:Vec<String>=if let Some(shapes)=p.get("shapes"){
        let list=shapes.as_array().filter(|a|!a.is_empty()&&a.len()<=10000).ok_or_else(||bad(cmd,"Invalid pick list"))?;
        let mut ids=Vec::new();
        for v in list {
            let shape=super::draft2d::shape_of(cmd,v)?;
            ids.push(d.add(shape).map_err(|e|bad(cmd,e))?);
        }
        ids
    }else{serde_json::from_value(p["ids"].clone()).map_err(|_|bad(cmd,"Select circles or a closed boundary"))?};
    let mut unique=std::collections::HashSet::new();
    if ids.is_empty() || ids.len()>10000 || ids.iter().any(|id|!unique.insert(id)||d.entity(id).is_none_or(|e|!d.shown(e)||["DIM","CENTER","HIDDEN","TEXT"].contains(&e.layer.as_str()))) {
        return Err(bad(cmd,"Select visible geometry without duplicates"));
    }
    let kind=match str_(p,"kind"){
        Some("spot")=>CamKind::Spot,Some("drill")=>CamKind::Drill,Some("rough3d")=>CamKind::Rough3d,Some("finish3d")=>CamKind::Finish3d,Some("waterline3d")=>CamKind::Waterline3d,_=>return Err(bad(cmd,"Unknown local operation"))
    };
    let lib=d.tool_library();
    let mut groups=std::collections::BTreeMap::<u32,Vec<String>>::new();
    let mut regions:Vec<(Vec<String>,Vec<String>)>=Vec::new();
    let mut depth=0.;
    if matches!(kind,CamKind::Drill|CamKind::Spot) {
        depth=num(p,"depth").filter(|x|x.is_finite()&&*x>0.).ok_or_else(||bad(cmd,"Enter drill depth from part top in mm"))?;
        let mut centres=Vec::new();
        for id in ids {
            let Some(Shape::Circle{c,r})=d.entity(&id).map(|e|&e.shape) else{return Err(bad(cmd,"Drill only accepts full circles"));};
            if centres.iter().any(|pt|c.dist(*pt)<1e-5){return Err(bad(cmd,"Same centre selected twice. Select a single diameter per hole."));}
            centres.push(*c);
            let t=lib.iter().filter(|t|p["drill_number"].as_u64().is_none_or(|n|n==u64::from(t.number))).filter(|t|if kind==CamKind::Spot{t.kind==ToolType::SpotDrill}else{t.kind==ToolType::Drill && (t.diameter-2.0*r).abs()<1e-5})
                .max_by_key(|t| (t.flute_length>=depth && t.stickout>=depth+3.) as u8)
                .ok_or_else(||bad(cmd,format!("Add a matching drill to Tools first: diameter {:.4} mm",2.*r)))?;
            groups.entry(t.number).or_default().push(id);
        }
    }else{
        let (loops,open)=cam2d::outlines(&d,&ids);
        if loops.is_empty() || open!=0 || ids.iter().any(|id|d.entity(id).is_none_or(|e|!matches!(e.shape,Shape::Line{..}|Shape::Arc{..}|Shape::Circle{..}|Shape::Polyline{..}))) {
            return Err(bad(cmd,"Local milling needs a closed boundary"));
        }
        if s.model.state().bodies.is_empty(){return Err(bad(cmd,"Open a 3D part first"));}
        let rough=kind==CamKind::Rough3d;
        let target=if rough{12.}else{6.};
        let number=p.get("mill_number").map(|v|v.as_u64().and_then(|x|u32::try_from(x).ok()).ok_or_else(||bad(cmd,"Invalid tool number"))).transpose()?;
        let tool=lib.iter().filter(|t|number.is_none_or(|n|n==t.number)).filter(|t|t.kind==if rough{ToolType::FlatMill}else{ToolType::BallMill})
           .min_by(|a,b|(a.diameter-target).abs().total_cmp(&(b.diameter-target).abs())).ok_or_else(||bad(cmd,"No matching mill in Tools"))?;
        if let Some(counts)=p["regions"].as_array(){
            if counts.is_empty()||counts.len()>cam2d::MAX_OPS || loops.len()!=ids.len(){return Err(bad(cmd,"Invalid face list"));}
            let mut rest=ids.as_slice();
            for count in counts{
                let n=count.as_u64().filter(|n|*n>0 && *n<=rest.len() as u64).ok_or_else(||bad(cmd,"Invalid boundary count"))? as usize;
                regions.push((vec![rest[0].clone()],rest[1..n].to_vec()));rest=&rest[n..];
            }
            if !rest.is_empty(){return Err(bad(cmd,"Incomplete region list"));}
        }else if bool_(p,"face_region").unwrap_or(false){
            if loops.len()!=ids.len(){return Err(bad(cmd,"Invalid projected face"));}
            regions.push((vec![ids[0].clone()],ids[1..].to_vec()));
        }
        groups.insert(tool.number,ids);
    }
    if d.cam.len()+groups.len().max(regions.len())>cam2d::MAX_OPS{return Err(bad(cmd,"Too many operations"));}
    let start=d.cam.len();
    if bool_(p,"only").unwrap_or(false){for op in &mut d.cam{op.enabled=false;}}
    for (number,ids) in groups {
        let t=lib.iter().find(|t|t.number==number).ok_or_else(||bad(cmd,"Tool missing"))?;
        let sp=cam_tools::speeds(t,material,&d.machine_or_default());
        let mut op=CamOp{ids,coolant:material.metal(),tool:number,diameter:t.diameter,rpm:sp.rpm,feed:sp.feed,plunge:sp.plunge,..CamOp::new(kind)};
        op.name=format!("Local {} D{}",op.name,num_s(t.diameter));
        if matches!(kind,CamKind::Drill|CamKind::Spot){
            op.depth=depth;
            if kind==CamKind::Drill && p.get("peck").is_some(){
                op.peck=num(p,"peck").filter(|q|q.is_finite() && *q>=0.05 && *q<=depth && (depth+op.retract)/q<=2000.).ok_or_else(||bad(cmd,"Check Q: 0.05 mm to hole depth, max 2000 pecks"))?;
                op.name=format!("Peck D{} Q{}",num_s(t.diameter),num_s(op.peck));
            }
        }
        else if kind==CamKind::Rough3d {op.step_down=sp.step_down;op.stock=0.3;op.spiral=bool_(p,"spiral").unwrap_or(false);}
        else{
            let step=num(p,"stepover").unwrap_or(0.3);
            if !step.is_finite()||step<=0.01||step>=t.diameter{return Err(bad(cmd,"Check finish spacing"));}
            op.stepover=step/t.diameter;op.step_down=step;
            if let Some(v)=p.get("inside_r"){
                let r=v.as_f64().filter(|v|v.is_finite()&&*v>0.).ok_or_else(||bad(cmd,"Check inside radius"))?;
                if t.kind==ToolType::BallMill && t.diameter/2.>r{
                    op.name=format!("REST LEFT R{} / T{} R{}",num_s(r),number,num_s(t.diameter/2.));
                }
            }
            op.spiral=kind==CamKind::Finish3d && bool_(p,"spiral").unwrap_or(false);
        }
        if matches!(kind,CamKind::Rough3d|CamKind::Finish3d){
            op.angle=num(p,"angle").unwrap_or(0.);
            if !op.angle.is_finite() || op.angle.abs()>180.{return Err(bad(cmd,"Check pass angle"));}
            let method=if op.spiral{"Spiral".to_string()}else{format!("{} deg",num_s(op.angle))};
            op.name=format!("{} {}",op.name,method);
        }
        op.check().map_err(|e|bad(cmd,e))?;
        if regions.is_empty(){d.cam.push(op);}else{
            for (id,skip) in &regions{
                let mut part=op.clone();part.ids=id.clone();part.avoid=skip.clone();d.cam.push(part);
            }
        }
    }
    if let Some(i)=p["reselect"].as_u64(){
        let i=i as usize;
        if i>=start || !kind.is_3d() || d.cam[i].kind!=kind{return Err(bad(cmd,"Select the original operation type"));}
        let old=d.cam[i].clone();
        let mut parts=d.cam.split_off(start);
        for part in &mut parts{
            let ids=std::mem::take(&mut part.ids);let avoid=std::mem::take(&mut part.avoid);
            *part=old.clone();part.ids=ids;part.avoid=avoid;
        }
        d.cam.splice(i..=i,parts);
    }
    d.material=Some(material);
    let r=json!({"ops":ops_json(&d),"start":start,"added":d.cam.len()-start});
    commit(s,d);Ok(r)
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
    let material = match str_(p,"material"){
        Some("aluminum")=>cam2d::Material::Aluminium,
        Some(m)=>serde_json::from_value(json!(m)).map_err(|_|bad(cmd,"Unknown CAM material"))?,
        None=>page(s).material.unwrap_or_default(),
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
        let found = lib
            .iter()
            .find(|t| {
                t.kind == want && (t.diameter - op.diameter).abs() < 1e-6
                    || (t.kind == want && matches!(want, ToolType::Laser | ToolType::Plasma | ToolType::Turning))
            })
            .cloned();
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
                if !matches!(op.kind,CamKind::Waterline3d|CamKind::Finish3d){
                op.step_down = sp.step_down.min(op.depth.max(0.1));
            }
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

fn material_name(m:cam2d::Material)->Value{json!(m)}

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
            let kind =
                str_(t, "kind").map(|k| ToolType::from_id(k).ok_or_else(|| bad(cmd, format!("no tool kind `{k}`")))).transpose()?.unwrap_or_default();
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
        let m: cam2d::Material =
            serde_json::from_value(v).map_err(|_| bad(cmd, "Unknown CAM material"))?;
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
    if let Some(old)=d.cam.get(i) && old.kind==CamKind::Drill && tool.kind==ToolType::Drill {
        for id in &old.ids {
            if let Some(solidcraft_doc::draft2d::Shape::Circle{r,..})=d.entity(id).map(|e|&e.shape)
                && (2.*r-tool.diameter).abs()>0.00001 {
                return Err(bad(cmd, "Drill diameter differs from the selected circle. Change the hole selection or select a matching tool."));
            }
        }
    }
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
    let spacing=op.stepover*op.diameter;
    op.tool = tool.number;
    op.diameter = tool.diameter;
    if matches!(op.kind,CamKind::Waterline3d|CamKind::Finish3d) {
        if spacing>=tool.diameter{return Err(bad(cmd,"Reduce pass spacing before choosing this smaller tool"));}
        op.stepover=spacing/tool.diameter;
    }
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
            if !matches!(op.kind,CamKind::Waterline3d|CamKind::Finish3d){
                op.step_down = sp.step_down.min(op.depth.max(0.1));
            }
        }
    }
    op.check().map_err(|e|bad(cmd,e))?;
    let ops = ops_json(&d);
    commit(s, d);
    Ok(json!({"ops": ops}))
}

// Bounded ranking pass. Only the direction is carried into full-resolution CAM.
fn rank_angles(map:&solidcraft_doc::cam3d::SurfaceMap,op:&cam2d::CamOp,rapid:f64)->Vec<(f64,f64)>{
    let w=map.size.x+op.diameter;
    let h=map.size.y+op.diameter;
    let pitch=(op.diameter*op.stepover).max(0.02);
    let rough=op.kind==CamKind::Rough3d;
    let layers=if rough{((-map.floor-op.stock)/op.step_down.max(0.05)).ceil().clamp(1.,1000.)}else{1.};
    let samples=(layers as usize).min(6);
    let mut scores=vec![];
    for deg in [0_f64,90.,45.,135.]{
        let (sin,cos)=deg.to_radians().sin_cos();
        let length=w*cos.abs()+h*sin.abs();
        let width=w*sin.abs()+h*cos.abs();
        let rows=(width/pitch-1e-9).ceil()+1.;
        let nr=(rows as usize).min(40);
        let mut minutes=0.;
        for layer in 0..samples{
            let previous=if layer==0{f64::INFINITY}else{(map.floor+op.stock)*layer as f64/samples as f64};
            let level=if rough{(map.floor+op.stock)*(layer+1) as f64/samples as f64}else{map.floor};
            for j in 0..nr{
                let v=width*((j as f64+0.5)/nr as f64-0.5);
                let mut active=false;
                let mut last=0.;
                for i in 0..64{
                    let u=length*((i as f64+0.5)/64.-0.5);
                    let x=u*cos-v*sin+map.size.x/2.;
                    let y=u*sin+v*cos+map.size.y/2.;
                    let z=if x>=0. && y>=0. && x<=map.size.x && y<=map.size.y{
                        let ix=((x/map.cell).floor() as usize).min(map.nx-1);
                        let iy=((y/map.cell).floor() as usize).min(map.ny-1);
                        map.z[iy*map.nx+ix].map_or(map.floor,f64::from)
                    }else{map.floor}+op.stock;
                    if z>=previous{active=false;continue;}
                    let tip=z.max(level);
                    if !active{
                        // Allow an estimated 0.15 s to change direction (ranking only).
                        minutes+=pitch/op.feed.max(1.)+0.15/60.;
                        if i>0{
                            minutes+=(op.safe_z-tip).abs()/rapid.max(1.)+(op.retract-tip).abs()/op.plunge.max(1.);
                        }
                        last=tip;
                    }
                    minutes+=(length/64.).hypot(tip-last)/op.feed.max(1.);
                    last=tip;
                    active=true;
                }
            }
        }
        scores.push((deg,minutes*rows/nr as f64*layers/samples as f64));
    }
    scores.sort_by(|a,b|a.1.total_cmp(&b.1));
    scores
}

fn auto3d(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "cam.auto3d";
    // The non-rest planner only needs bounds. Never rasterize the high resolution cutting surface here.
    let rank=bool_(p,"compare_angles").unwrap_or(false);
    let map = map_for_plan(s,if bool_(p,"rest").unwrap_or(true){0.25}else if rank{0.}else{1.0e12}).ok_or_else(|| bad(cmd, "there is no 3D model shown to cut"))?;
    let mut d = page(s);
    let material = match str_(p, "material") {
        Some(m) => serde_json::from_value::<cam2d::Material>(json!(m))
            .map_err(|_| bad(cmd, "Unknown CAM material"))?,
        None => d.material.unwrap_or_default(),
    };
    let mut lib = d.tool_library();
    let mach = d.machine_or_default();
    let reachable=|t:&CamTool|t.stickout>=-map.floor+3. && t.flute_length>=-map.floor;
    let pick = |lib: &Vec<CamTool>, key: &str, kind: ToolType, best: &dyn Fn(&CamTool, &CamTool) -> std::cmp::Ordering| -> Option<CamTool> {
        match num(p, key) {
            Some(n) => lib.iter().find(|t| t.number == n.round() as u32).cloned(),
            None => lib.iter().filter(|t| t.kind == kind).max_by(|a, b| reachable(a).cmp(&reachable(b)).then_with(||best(a,b))).cloned(),
        }
    };
    let rough_t = pick(&lib, "rough_tool", ToolType::FlatMill, &|a, b| {
        let ok = |t: &CamTool| t.diameter <= 12.0;
        (ok(a), a.diameter).partial_cmp(&(ok(b), b.diameter)).unwrap_or(std::cmp::Ordering::Equal)
    });
    // The finishing ball: the smallest of 6 mm or more (smaller ones are for rest finishing
    // after it), else the biggest there is.
    let mut finish_t = pick(&lib, "finish_tool", ToolType::BallMill, &|a, b| {
        let key = |t: &CamTool| (t.diameter >= 6.0 - 1e-9, if t.diameter >= 6.0 - 1e-9 { -t.diameter } else { t.diameter });
        key(a).partial_cmp(&key(b)).unwrap_or(std::cmp::Ordering::Equal)
    });
    if p.get("finish_tool").is_some() && finish_t.as_ref().is_none_or(|t|t.kind!=ToolType::BallMill){return Err(bad(cmd,"Select a ball mill"));}
    if p.get("rough_tool").is_some() && rough_t.as_ref().is_none_or(|t|t.kind!=ToolType::FlatMill){return Err(bad(cmd,"Select a flat mill"));}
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
    let coolant = material.metal();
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
    let reach = |lib: &mut Vec<CamTool>, summary: &mut Vec<String>, number: u32| {
        let need = (deep + 8.0).ceil();
        // Never change the user's physical tool library to make a reach check pass.
        if let Some(x) = lib.iter().find(|x| x.number == number)
            && x.stickout < need
        {
            summary.push(format!(
                "T{}: verify holder clearance. Library stick-out {} mm, model depth {} mm",
                x.number,
                num_s(x.stickout),
                num_s(deep)
            ));
        }
    };
    for t in [&rough_t, &finish_t] {
        reach(&mut lib, &mut summary, t.number);
    }
    let mut rest_op: Option<CamOp> = None;
    for (kind, t) in [(CamKind::Rough3d, &rough_t), (CamKind::Finish3d, &finish_t)] {
        let sp = cam_tools::speeds(t, material, &mach);
        let mut op = CamOp {
            tool: t.number,
            diameter: t.diameter,
            rpm: sp.rpm,
            feed: sp.feed,
            plunge: sp.plunge,
            coolant: material.metal(),
            ..CamOp::new(kind)
        };
        if kind == CamKind::Rough3d {
            op.step_down = sp.step_down.min(deep.max(0.1));
            summary
                .push(format!("T{} {}: roughing {} mm a level, {} mm left on, S{} F{}", t.number, t.name, op.step_down, op.stock, sp.rpm, sp.feed));
            // Where the roughing tool cannot get in (corners, narrow slots, small hollows): a
            // second, smaller tool roughs only what it left (rest machining), one step after it.
            let big = solidcraft_doc::cam_sim::Cutter::of(Some(t), t.diameter);
            let small_d = (t.diameter / 2.0).clamp(3.0, 6.0);
            if t.diameter > small_d + 1.0 && bool_(p, "rest").unwrap_or(true) {
                let small = solidcraft_doc::cam_sim::Cutter { r: small_d / 2.0, corner: 0.0, half_angle: 0.0 };
                let step = (map.cell * 4.0).max(1.0);
                let (mut left, mut y) = (0usize, map.lo.y);
                if let Some(rm) = solidcraft_doc::cam3d::RestMap::new(&map, &big, &small) {
                    while y <= map.hi().y {
                        let mut x = map.lo.x;
                        while x <= map.hi().x {
                            if rm.left(x, y) > 0.5 {
                                left += 1;
                            }
                            x += step;
                        }
                        y += step;
                    }
                }
                let area = left as f64 * step * step;
                if area >= 6.0 {
                    let rt = tool_of(&mut lib, ToolType::FlatMill, small_d);
                    reach(&mut lib, &mut summary, rt.number);
                    let rsp = cam_tools::speeds(&rt, material, &mach);
                    rest_op = Some(CamOp {
                        name: format!("3D rest rough Ø{}", num_s(small_d)),
                        tool: rt.number,
                        diameter: rt.diameter,
                        rpm: rsp.rpm,
                        feed: rsp.feed,
                        plunge: rsp.plunge,
                        coolant: op.coolant,
                        step_down: rsp.step_down.min(op.step_down).max(0.1),
                        stepover: 0.4,
                        stock: op.stock,
                        rest: t.diameter,
                        ..CamOp::new(CamKind::Rough3d)
                    });
                    summary.push(format!(
                        "T{} {}: rest roughing where the Ø{} could not reach (about {} mm² seen from above)",
                        rt.number,
                        rt.name,
                        num_s(t.diameter),
                        area.round()
                    ));
                }
            }
        } else {
            let step = num(p, "stepover").filter(|v| *v > 0.01 && *v < 50.0).unwrap_or(0.5);
            op.stepover = step / t.diameter.max(0.1);
            // The steep walls first, round and round at one height after another (parallel
            // passes leave them rough), when the model is deep enough to have walls.
            if deep > 2.0 && bool_(p, "waterline").unwrap_or(true) {
                // The parallel passes then keep to the flatter faces (overlapping the walls a little).
                op.steep = 50.0;
                let wl = CamOp {
                    step_down: step,
                    stepover: op.stepover,
                    ..CamOp {
                        tool: op.tool,
                        diameter: op.diameter,
                        rpm: op.rpm,
                        feed: op.feed,
                        plunge: op.plunge,
                        coolant: op.coolant,
                        ..CamOp::new(CamKind::Waterline3d)
                    }
                };
                summary.push(format!("T{} {}: waterline round the walls every {} mm down, S{} F{}", t.number, t.name, step, sp.rpm, sp.feed));
                ops.push(wl);
            }
            summary.push(format!(
                "T{} {}: finishing passes {} mm apart{}, S{} F{}",
                t.number,
                t.name,
                step,
                if op.steep > 0.0 { format!(" on the faces flatter than {}°", op.steep) } else { String::new() },
                sp.rpm,
                sp.feed
            ));
        }
        if rank {
            let scores=rank_angles(&map,&op,mach.rapid);
            op.angle=scores[0].0;
            op.name=format!("{} {}deg",op.name,op.angle);
            summary.push(format!("{}: estimated order (degrees) {:?}",op.name,scores.iter().map(|p|p.0).collect::<Vec<_>>()));
        }
        let finish = op.kind == CamKind::Finish3d;
        let (fd, fcool, fstep) = (op.diameter, op.coolant, op.stepover * op.diameter);
        ops.push(op);
        if let Some(r) = rest_op.take() {
            ops.push(r);
        }
        // Rest finishing: where the finishing ball cannot get into (narrow slots, tight corners),
        // a smaller ball finishes after it, walls round by round and floors in passes.
        if finish && bool_(p, "rest").unwrap_or(true) && fd > 3.5 {
            let big = solidcraft_doc::cam_sim::Cutter { r: fd / 2.0, corner: fd / 2.0, half_angle: 0.0 };
            let sd = (fd / 2.0).clamp(2.0, 3.0);
            let small = solidcraft_doc::cam_sim::Cutter { r: sd / 2.0, corner: sd / 2.0, half_angle: 0.0 };
            let step = (map.cell * 4.0).max(1.0);
            let mut left = 0usize;
            if let Some(rm) = solidcraft_doc::cam3d::RestMap::new(&map, &big, &small) {
                let mut y = map.lo.y;
                while y <= map.hi().y {
                    let mut x = map.lo.x;
                    while x <= map.hi().x {
                        if rm.left(x, y) > 0.1 {
                            left += 1;
                        }
                        x += step;
                    }
                    y += step;
                }
            }
            let area = left as f64 * step * step;
            if area >= 4.0 {
                let bt = tool_of(&mut lib, ToolType::BallMill, sd);
                reach(&mut lib, &mut summary, bt.number);
                let bsp = cam_tools::speeds(&bt, material, &mach);
                let base = CamOp {
                    tool: bt.number,
                    diameter: bt.diameter,
                    rpm: bsp.rpm,
                    feed: bsp.feed,
                    plunge: bsp.plunge,
                    coolant: fcool,
                    rest: fd,
                    ..CamOp::new(CamKind::Finish3d)
                };
                let s_small = (fstep * sd / fd).max(0.1);
                // (The finishing op just pushed is last: the rest finishing follows it.)
                ops.push(CamOp {
                    name: format!("3D rest waterline Ø{}", num_s(sd)),
                    step_down: s_small,
                    stepover: s_small / sd,
                    ..CamOp { kind: CamKind::Waterline3d, ..base.clone() }
                });
                ops.push(CamOp { name: format!("3D rest finish Ø{}", num_s(sd)), stepover: s_small / sd, ..base });
                summary.push(format!(
                    "T{} {}: rest finishing where the Ø{} ball could not reach (about {} mm² seen from above)",
                    bt.number,
                    bt.name,
                    num_s(fd),
                    area.round()
                ));
            }
        }
    }
    // The holes on the page (circles of a drill size, as FROM3D draws them): spot drilled, then
    // drilled through the model, before the finishing passes.
    let mut holes: Vec<(f64, Vec<String>)> = Vec::new();
    for e in &d.entities {
        if bool_(p,"include_holes").unwrap_or(false) && d.shown(e) && let solidcraft_doc::draft2d::Shape::Circle { r, .. } = e.shape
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
            hole_ops.push(CamOp {
                name: format!("Spot Ø{}", size),
                ids: ids.clone(),
                tool: t.number,
                diameter: t.diameter,
                depth,
                rpm: sp.rpm,
                feed: sp.feed,
                plunge: sp.plunge,
                coolant,
                ..CamOp::new(CamKind::Spot)
            });
        }
        summary.push(format!(
            "T{} {}: spot drill {} hole(s), each chamfered 0.2 mm",
            t.number,
            t.name,
            holes.iter().map(|h| h.1.len()).sum::<usize>()
        ));
        for (size, ids) in &holes {
            let t = tool_of(&mut lib, ToolType::Drill, *size);
            let sp = cam_tools::speeds(&t, material, &mach);
            let depth = ((deep + 0.3 * size + 0.5) * 10.0).round() / 10.0;
            let peck = if depth > 3.0 * size { *size } else { 0.0 };
            hole_ops.push(CamOp {
                name: format!("Drill Ø{}", size),
                ids: ids.clone(),
                tool: t.number,
                diameter: t.diameter,
                depth,
                peck,
                rpm: sp.rpm,
                feed: sp.feed,
                plunge: sp.plunge,
                coolant,
                ..CamOp::new(CamKind::Drill)
            });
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
    if bool_(p,"append_plan").unwrap_or(false){
        if d.cam.len()+ops.len()>cam2d::MAX_OPS{return Err(bad(cmd,"Too many operations"));}
        d.cam.extend(ops);
    }else{d.cam=ops;}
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

fn check(s: &mut Session, p: &Value) -> Result<Value> {
    let d = page(s);
    if !s.model.state().bodies.is_empty() || d.cam.iter().any(|o| o.enabled && o.kind.is_3d()) {
        let g = program(s, p)?;
        let findings = &g["checks"];
        let ok = !findings.as_array().into_iter().flatten().any(|f| f["severity"] == "stop");
        return Ok(json!({"findings": findings, "ok": ok}));
    }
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
    if let Some(j)=p["move_to"].as_u64(){
        if j>=d.cam.len() as u64{return Err(bad(cmd,"Bad position"));}
        d.cam.remove(i);d.cam.insert(j as usize,op);
        let ops=ops_json(&d);commit(s,d);return Ok(json!({"ops":ops}));
    }
    if let Some(raw)=p.get("assembly"){
        let mut tool:CamTool=serde_json::from_value(raw.clone()).map_err(|_|bad(cmd,"Invalid tool assembly"))?;
        tool.check().map_err(|e|bad(cmd,e))?;
        let mut lib=d.tool_library();
        let old=lib.iter().find(|t|t.number==tool.number).ok_or_else(||bad(cmd,"Unknown tool"))?;
        if old.kind!=tool.kind || tool.stickout<=0. || tool.flute_length<=0. || tool.holder_diameter<=0. || tool.holder_length<=0. ||
           (op.kind==CamKind::Drill && ((tool.diameter-op.diameter).abs()>1e-6 || tool.kind!=ToolType::Drill)){
            return Err(bad(cmd,"Check tool geometry and drill diameter"));
        }
        if old!=&tool{
            if lib.len()>=500{return Err(bad(cmd,"Tool library full"));}
            tool.number=(1..=999).find(|n|!lib.iter().any(|t|t.number==*n)&&!d.cam.iter().any(|o|o.tool==*n)).ok_or_else(||bad(cmd,"No free tool number"))?;
            tool.name=tool.default_name();
            lib.push(tool.clone());
            d.tools=lib;
        }
        op.tool=tool.number;
        op.diameter=tool.diameter;
    }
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
pub fn surface_map(s: &Session) -> Option<solidcraft_doc::cam3d::SurfaceMap> {map_for_plan(s,0.25)}
fn map_for_plan(s:&Session,cell:f64)->Option<solidcraft_doc::cam3d::SurfaceMap>{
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
    let cell=if cell==0.{
        let mut lo=[f64::INFINITY;2];let mut hi=[f64::NEG_INFINITY;2];
        for p in tris.iter().flatten(){for i in 0..2{lo[i]=lo[i].min(p[i]);hi[i]=hi[i].max(p[i]);}}
        ((hi[0]-lo[0]).max(hi[1]-lo[1])/80.).max(0.25)
    }else{cell};
    solidcraft_doc::cam3d::SurfaceMap::from_triangles(&tris, cell)
}

type Made = (String, Vec<String>, Option<solidcraft_doc::cam3d::SurfaceMap>);

/// Where the program's zero (G54) is in the drawing's coordinates, as the stock settings put it
/// (for the whole page, so a program sent one tool at a time has the same zero in every file).
/// `hold` "clamps" for auto's corner on clamps, else in a vise.
fn zero(s: &Session, p: &Value) -> [f64; 3] {
    let d = page(s);
    let st = d.stock_or_default();
    if (st.zero_xy == cam2d::ZeroXy::Drawing && st.zero_z == cam2d::ZeroZ::PartTop) || d.cam.iter().all(|o| !o.enabled || o.kind == CamKind::Turn) {
        return [0.0; 3];
    }
    let map =
        if d.cam.iter().any(|o| o.enabled && (o.kind.is_3d() || (o.kind == CamKind::Face && o.ids.is_empty()))) { map_for_plan(s,1.0e12) } else { None };
    let vise = p.get("hold").and_then(Value::as_str) != Some("clamps");
    cam2d::part_box(&d, &d.cam, map.as_ref()).map_or([0.0; 3], |part| st.zero_point(&st.around(&part), &part, vise))
}

/// The program of some of the page's operations (each with its own start and end, so it runs on
/// its own).
fn make_ops(s: &Session, ops: &[cam2d::CamOp], program: u32, cmd: &str, zero: [f64; 3]) -> Result<Made> {
    let mut d = page(s);
    d.cam = ops.to_vec();
    let mut map =
        if d.cam.iter().any(|o| o.enabled && (o.kind.is_3d() || (o.kind == CamKind::Face && o.ids.is_empty()))) { surface_map(s) } else { None };
    // Web builds generate synchronously. Reject oversized batches before allocating paths.
    #[cfg(target_arch="wasm32")]
    if let Some(m)=map.as_ref(){
        let stride=(1.5*m.cell).clamp(0.05,1.);
        let mut work=0.;
        for op in d.cam.iter().filter(|o|o.enabled && o.kind.is_3d()){
            let d=op.diameter.max(0.1);
            let w=m.size.x+d;
            let h=m.size.y+d;
            let (sin,cos)=op.angle_deg().to_radians().sin_cos();
            let step=(op.stepover*d).max(0.02);
            let points=if op.kind==CamKind::Waterline3d{
                (w/stride+6.)*(h/stride+6.)
            }else{
                ((w*cos.abs()+h*sin.abs())/stride+2.)*((h*cos.abs()+w*sin.abs())/step+2.)
            };
            let layers=if op.kind==CamKind::Finish3d{1.}else{(-m.floor/op.step_down.max(0.02)).ceil().max(1.)};
            work+=points*((2.*(d*0.5/m.cell).ceil()+1.).powi(2)+layers*8.);
            if op.rest>0.{work+=m.nx as f64*m.ny as f64*(op.rest/m.cell+1.).powi(2);}
            if !work.is_finite() || work>350_000_000.{
                return Err(bad(cmd,"Web preview too large. Disable some operations in Operations or use Windows Portable. No paths generated."));
            }
        }
    }
    // Holes drilled are passed over by the 3D passes, not dipped into.
    if let Some(m) = map.as_mut() {
        let ids: Vec<String> =
            d.cam.iter().filter(|o| o.enabled && matches!(o.kind, CamKind::Drill | CamKind::Spot)).flat_map(|o| o.ids.clone()).collect();
        for o in cam2d::outlines(&d, &ids).0 {
            if let cam2d::Outline::Circle(c, r) = o {
                m.cap(c, r);
            }
        }
    }
    let (g, notes) = cam2d::gcode_with(&d, &d.cam, program, &s.doc.name, map.as_ref()).map_err(|e| bad(cmd, e))?;
    // Written from the program's zero (the lathe's stays at its own).
    let g = if d.cam.iter().all(|o| o.kind == CamKind::Turn) { g } else { cam2d::shift_program(&g, zero) };
    Ok((g, notes, map))
}

fn program(s: &mut Session, p: &Value) -> Result<Value> {
    let origin_xyz=zero(s,p);
    let number=num(p,"program").map_or(1000,|n|n.round().clamp(1.,9999.) as u32);
    let (g, notes, map) = make_ops(s,&page(s).cam,number,"cam.gcode",origin_xyz)?;
    let d = page(s);
    let (mut cut, mut rapid, mut minutes) = cam2d::stats(&d, &d.cam);
    let mut depths = std::collections::BTreeMap::<u32, f64>::new();
    let mut worst=std::collections::BTreeMap::new();
    // 3D passes and facing over the model are counted from the program itself.
    if d.cam.iter().any(|o| o.enabled && (o.kind.is_3d() || (o.kind == CamKind::Face && o.ids.is_empty()))) {
        use solidcraft_doc::cam_sim::{SimKind, read};
        let sim = read(&g, SimKind::Mill, &d.machine_or_default());
        if sim.truncated {
            return Err(bad("cam.gcode", "Incomplete CAM program: split operations before simulating"));
        }
        let origin = origin_xyz[2];
        for q in &sim.segs {
            let depth = -q.a[2].min(q.b[2]) - origin;
            let previous = depths.entry(q.tool).or_default();
            if depth>*previous{worst.insert(q.tool,q.line+1);}
            *previous = previous.max(depth);
        }
        let len = |q: &solidcraft_doc::cam_sim::Seg| ((q.b[0] - q.a[0]).powi(2) + (q.b[1] - q.a[1]).powi(2) + (q.b[2] - q.a[2]).powi(2)).sqrt();
        cut = (sim.segs.iter().filter(|q| !q.rapid).map(len).sum::<f64>()).round();
        rapid = (sim.segs.iter().filter(|q| q.rapid).map(len).sum::<f64>()).round();
        minutes = (sim.minutes * 100.0).round() / 100.0;
    }
    let mut checks = cam2d::preflight(&d, &d.cam);
    if let Some(mat)=d.material && let Some(family)=mat.preview_family(){
        checks.push(cam2d::Finding{op:None,severity:cam2d::Severity::Warn,text:format!("{}: {} family preview only. Verify feeds, RPM and tool data.",mat.label(),family)});
    }
    let tools = d.tool_library();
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
                checks.push(cam2d::Finding {
                    op: None,
                    severity: cam2d::Severity::Warn,
                    text: format!("{} mm of stock stands above Z0 but {} mm is faced off: the first cuts meet it", num_s(b.top), num_s(face)),
                });
            }
            (
                json!({"lo": [b.lo.x, b.lo.y], "hi": [b.hi.x, b.hi.y], "top": b.top, "bottom": b.bottom, "size": b.size(), "part": {"lo": [part.lo.x, part.lo.y], "hi": [part.hi.x, part.hi.y], "height": part.height}}),
                notes,
            )
        }
        _ => (Value::Null, Vec::new()),
    };
    let raw_top = stock["top"].as_f64().unwrap_or(0.0);
    for (number, depth) in depths {
        if !d.cam.iter().any(|o| o.enabled && o.tool == number) {continue;}
        let reach=(depth+raw_top).max(0.0);
        let mut stop=|text|checks.push(cam2d::Finding{op:None,severity:cam2d::Severity::Stop,text});
        let Some(t)=tools.iter().find(|t|t.number==number) else {stop(format!("T{number}: missing assembly"));continue;};
        if ![t.stickout,t.flute_length,t.holder_diameter,t.diameter].iter().all(|x|x.is_finite() && *x>0.) {
            stop(format!("T{number}: invalid tool or holder dimensions"));continue;
        }
        let projection=((reach+3.0)*100.).ceil()/100.;
        if projection>t.stickout || reach>=t.flute_length {
            let line=worst.get(&number).copied().unwrap_or(0);
            stop(format!("ALARM T{number} L{line}: out {:.2} / stock bound {projection:.2} mm (+3 incl.) | depth {reach:.2} / flute {:.2}. Recheck.",t.stickout,t.flute_length));
        }
    }
    if !s.model.state().bodies.is_empty() || d.cam.iter().any(|o|o.enabled && (o.kind.is_3d() || (o.kind==CamKind::Face && o.ids.is_empty()))) {
        checks.push(cam2d::Finding{op:None,severity:cam2d::Severity::Stop,text:"Check before machining: complete spindle, arbor and fixture clearance unverified.".into()});
    }
    // Where G54 is in the drawing's coordinates (the program is written from there).
    let zero = origin_xyz;
    Ok(
        json!({"gcode": g, "notes": notes, "cut_mm": cut, "rapid_mm": rapid, "minutes": minutes, "checks": checks, "stock": stock, "setup": setup, "zero": zero}),
    )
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
    if let Some(v) = p.get("zero_xy") {
        st.zero_xy = serde_json::from_value(v.clone()).map_err(|_| bad(cmd, "`zero_xy` is auto, drawing, stock_centre, stock_front_left, stock_front_right, stock_back_left, stock_back_right, part_centre or custom"))?;
    }
    if let Some(v) = p.get("zero_z") {
        st.zero_z = serde_json::from_value(v.clone()).map_err(|_| bad(cmd, "`zero_z` is part_top, stock_top, stock_bottom or custom"))?;
    }
    if let Some(a) = p.get("zero_at").and_then(Value::as_array) {
        for (k, v) in a.iter().take(3).enumerate() {
            if let (Some(x), Some(slot)) = (v.as_f64(), st.zero_at.get_mut(k)) {
                *slot = x;
            }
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

/// The operations in the groups a split program sends: one group for each tool in turn (the
/// operations one after another that use the same tool).
pub fn tool_groups(ops: &[cam2d::CamOp]) -> Vec<Vec<cam2d::CamOp>> {
    let mut out: Vec<Vec<cam2d::CamOp>> = Vec::new();
    for o in ops.iter().filter(|o| o.enabled) {
        match out.last_mut() {
            Some(g) if g.last().is_some_and(|l| l.tool == o.tool) => g.push(o.clone()),
            _ => out.push(vec![o.clone()]),
        }
    }
    out
}

/// A file name part from an operation's name: lower case, letters and digits, dashes between.
fn slug(name: &str) -> String {
    let mut out = String::new();
    for c in name.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !out.ends_with('-') && !out.is_empty() {
            out.push('-');
        }
    }
    out.trim_end_matches('-').chars().take(24).collect()
}

fn export(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "cam.export";
    let path = str_(p, "path").filter(|x| !x.is_empty()).ok_or_else(|| bad(cmd, "`path` must name the file to write"))?;
    // Saving a program is independent of clearance verification. Keep all
    // diagnostics visible and mark the exported copies without shifting line numbers.
    let made = program(s,p)?;
    let checks = &made["checks"];
    let stop = checks.as_array().into_iter().flatten().any(|v| v["severity"]=="stop");
    let mill = page(s).cam.iter().any(|o|o.enabled && !matches!(o.kind,CamKind::Cut|CamKind::Turn));
    // Controls want CR LF line ends.
    let write = |path: &str, g: &str| {
        let marked;
        let g = if stop || mill {
            let label = if stop { "(STOP - UNRESOLVED CHECKS - DO NOT RUN)" } else { "(VERIFY MACHINE AND FIXTURE CLEARANCE BEFORE USE)" };
            marked = g.replacen("(MADE BY DRAFTNEW - CHECK BEFORE CUTTING)",label,1);
            &marked
        } else {g};
        solidcraft_io::vfs::write(path, g.replace('\n', "\r\n").as_bytes()).map_err(|e| EngineError::Other(format!("{path}: {e}")))
    };
    if !bool_(p, "split").unwrap_or(false) {
        let g = made["gcode"].as_str().ok_or_else(||bad(cmd,"Missing program"))?;
        let notes = &made["notes"];
        write(path,g)?;
        return Ok(json!({"path": path, "lines": g.lines().count(), "notes": notes, "checks":checks, "zero":made["zero"]}));
    }
    // One program for each tool in turn, sent to the machine one after the other: its own
    // number, start (tool change, spindle, coolant) and end, so the operator changes the tool and
    // runs the next.
    let d = page(s);
    let groups = tool_groups(&d.cam);
    if groups.is_empty() {
        return Err(bad(cmd, "there are no operations to write"));
    }
    let first = num(p, "program").map_or(1000, |n| n.round().clamp(1.0, 9000.0) as u32);
    let stem = path.strip_suffix(".nc").or_else(|| path.strip_suffix(".NC")).or_else(|| path.strip_suffix(".tap")).unwrap_or(path);
    let mut files = Vec::new();
    let at = zero(s, p);
    for (k, ops) in groups.iter().enumerate() {
        let program = first + 1 + k as u32;
        let (g, notes, _) = make_ops(s, ops, program, cmd, at)?;
        let name = ops.iter().map(|o| slug(&o.name)).filter(|x| !x.is_empty()).collect::<Vec<_>>().join("+");
        let file = format!("{stem}-{:02}-T{}-{}.nc", k + 1, ops[0].tool, if name.is_empty() { "op".into() } else { name });
        write(&file, &g)?;
        files.push(json!({"path": file, "program": format!("O{program}"), "tool": ops[0].tool, "ops": ops.iter().map(|o| o.name.clone()).collect::<Vec<_>>(), "lines": g.lines().count(), "notes": notes}));
    }
    Ok(json!({"files": files, "checks":checks, "zero":made["zero"]}))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use crate::Session;

    fn run(s: &mut Session, id: &str, p: serde_json::Value) -> serde_json::Value {
        s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"))
    }

    #[test]
    fn the_program_is_written_from_the_zero_chosen() {
        let mut s = Session::default();
        // A 60 × 40 plate profiled with a hole drilled, the stock 2.5 round it.
        let r = run(
            &mut s,
            "draft2d.add",
            json!({"shapes": [{"kind": "rectangle", "p0": [0, 0], "p1": [60, 40]}, {"kind": "circle", "c": [30, 20], "r": 6}]}),
        );
        run(&mut s, "cam.add", json!({"kind": "drill", "ids": [r["ids"][1].clone()], "depth": 10}));
        run(&mut s, "cam.add", json!({"kind": "profile", "ids": [r["ids"][0].clone()], "depth": 5}));
        let at = |g: &serde_json::Value| {
            let code = g["gcode"].as_str().unwrap().to_string();
            let line = code.lines().find(|l| l.contains("G81") || l.contains("G83")).unwrap().to_string();
            line
        };
        let g = run(&mut s, "cam.gcode", json!({}));
        assert!(at(&g).contains("X30. Y20.") && at(&g).contains("Z-10."), "{}", at(&g));
        // The stock's front left corner, Z0 on the stock's top (1 above the part's).
        run(&mut s, "cam.stock", json!({"zero_xy": "stock_front_left", "zero_z": "stock_top"}));
        let g = run(&mut s, "cam.gcode", json!({}));
        assert!(at(&g).contains("X32.5 Y22.5") && at(&g).contains("Z-11.") && at(&g).contains("R1."), "{}", at(&g));
        assert_eq!(g["zero"], json!([-2.5, -2.5, 1.0]));
        // Auto: the back left corner in a vise, the front left on clamps.
        run(&mut s, "cam.stock", json!({"zero_xy": "auto", "zero_z": "part_top"}));
        let g = run(&mut s, "cam.gcode", json!({}));
        assert!(at(&g).contains("X32.5 Y-22.5"), "{}", at(&g));
        let g = run(&mut s, "cam.gcode", json!({"hold": "clamps"}));
        assert!(at(&g).contains("X32.5 Y22.5"), "{}", at(&g));
        // A point of one's own; nonsense is refused.
        run(&mut s, "cam.stock", json!({"zero_xy": "custom", "zero_at": [10, 5, 0]}));
        let g = run(&mut s, "cam.gcode", json!({}));
        assert!(at(&g).contains("X20. Y15."), "{}", at(&g));
        assert!(s.execute("cam.stock", &json!({"zero_xy": "nowhere"})).is_err());
        assert!(s.execute("cam.stock", &json!({"zero_at": [1e9, 0, 0]})).is_err());
        // Going home stays a machine move.
        assert!(g["gcode"].as_str().unwrap().contains("G91 G28 Z0."));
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
        let r = run(
            &mut s,
            "draft2d.add",
            json!({"shapes": [{"kind": "rectangle", "p0": [0, 0], "p1": [60, 40]}, {"kind": "circle", "c": [30, 20], "r": 6}]}),
        );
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
        // Face, rough, rest rough in the bottom of the dish (the Ø12 cannot follow its curve
        // down), waterline and finish.
        let kinds: Vec<&str> = ops.iter().map(|o| o["kind"].as_str().unwrap()).collect();
        assert_eq!(kinds, ["face", "rough3d", "rough3d", "waterline3d", "finish3d"], "{r}");
        assert!(ops[2]["rest"].as_f64().unwrap() > 0.0, "{r}");
        assert!(r["summary"][0].as_str().unwrap().contains("60.0 × 40.0 × 20.0"), "{r}");
        let g = run(&mut s, "cam.gcode", json!({}));
        let code = g["gcode"].as_str().unwrap();
        // The model sits from X10 to X70: the passes run a tool radius past it, the top is Z0.
        let rough = code.find("3D ROUGH").unwrap_or(0);
        let xs: Vec<f64> = code[rough..]
            .lines()
            .filter(|l| !l.contains("G28"))
            .filter_map(|l| l.split_whitespace().find(|w| w.starts_with('X')).and_then(|w| w[1..].parse().ok()))
            .collect();
        let (lo, hi) = (xs.iter().copied().fold(f64::MAX, f64::min), xs.iter().copied().fold(f64::MIN, f64::max));
        assert!(lo > 0.0 && lo < 10.0 && hi > 70.0 && hi < 80.0, "{lo} {hi}");
        // The dish's bottom (Z-15 from the top, less the ball's radius share) is reached by finishing.
        let zs: Vec<f64> = code
            .lines()
            .filter(|l| !l.contains("G28"))
            .filter_map(|l| l.split_whitespace().find(|w| w.starts_with('Z')).and_then(|w| w[1..].parse().ok()))
            .collect();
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
        assert_eq!(
            names,
            ["Face 1 mm", "Rough D12 end mill", "Spot Ø6", "Spot Ø8", "Drill Ø6", "Drill Ø8", "Chamfer 0.5 mm", "Finish D12 end mill"],
            "{r}"
        );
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
        let r = run(
            &mut s,
            "cam.auto",
            json!({"machine": "mill", "material": "steel", "thickness": 10, "face": 0, "spot": false, "chamfer": false, "tap": true}),
        );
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

    #[test]
    fn mill_export_writes_whole_and_split_with_checks() {
        let mut s = Session::default();
        run(
            &mut s,
            "draft2d.add",
            json!({"shapes": [{"kind": "rectangle", "p0": [0, 0], "p1": [60, 40]}, {"kind": "circle", "c": [30, 20], "r": 4}]}),
        );
        run(&mut s, "cam.auto", json!({"machine": "mill", "material": "aluminium", "thickness": 10}));
        let dir = std::env::temp_dir().join(format!("cam-split-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let whole = dir.join("part.nc");
        for split in [false,true] {
            let result=run(&mut s,"cam.export",json!({"path":whole.to_str().unwrap(),"split":split}));
            assert!(result["checks"].is_array());
            if split { assert!(!result["files"].as_array().unwrap().is_empty()); }
            else { assert!(whole.is_file()); }
        }
        let _=std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_slot_too_narrow_for_the_roughing_tool_gets_rest_roughing() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 80, "width": 50, "height": 20}));
        // A slot 7 wide and 8 deep: the Ø12 roughing tool cannot get in.
        run(&mut s, "solid.box", json!({"length": 50, "width": 7, "height": 10, "corner": [15, 21.5, 12], "operation": "cut"}));
        let r = run(&mut s, "cam.auto3d", json!({"material": "aluminium"}));
        let ops = r["ops"].as_array().unwrap();
        let rest: Vec<_> = ops.iter().filter(|o| o["kind"] == "rough3d" && o["rest"].as_f64().unwrap_or(0.0) > 0.0).collect();
        assert_eq!(rest.len(), 1, "{r}");
        assert!(rest[0]["diameter"].as_f64().unwrap() <= 6.0, "{r}");
        // It cuts in the slot only: its cutting moves all lie along the slot.
        let g = run(&mut s, "cam.gcode", json!({}));
        let code = g["gcode"].as_str().unwrap();
        let from = code.find("(3D REST ROUGH").expect("the rest roughing is in the program");
        let to = code[from + 5..].find("\n(").map_or(code.len(), |k| from + 5 + k);
        let ys: Vec<f64> = code[from..to]
            .lines()
            .filter(|l| l.starts_with("G01") || l.starts_with('X') || l.starts_with('Y'))
            .filter_map(|l| l.split_whitespace().find(|w| w.starts_with('Y')).and_then(|w| w[1..].parse().ok()))
            .collect();
        assert!(!ys.is_empty());
        assert!(ys.iter().all(|y| (14.0..=36.0).contains(y)), "{ys:?}");
        // Turned off, there is none.
        let r = run(&mut s, "cam.auto3d", json!({"material": "aluminium", "rest": false}));
        assert!(!r["ops"].as_array().unwrap().iter().any(|o| o["rest"].as_f64().unwrap_or(0.0) > 0.0));
        // The slot is narrower than the finishing ball too: a smaller ball finishes it.
        let r = run(&mut s, "cam.auto3d", json!({"material": "aluminium"}));
        let names: Vec<&str> = r["ops"].as_array().unwrap().iter().map(|o| o["name"].as_str().unwrap()).collect();
        assert!(names.iter().any(|n| n.starts_with("3D rest finish")) && names.iter().any(|n| n.starts_with("3D rest waterline")), "{names:?}");
    }
}
