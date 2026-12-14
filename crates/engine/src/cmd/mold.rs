//! Molds and dies (owner: "a mold area: stamping dies, plastic molds, die casting, like NX; a
//! plastic flow analysis, die casting too; the press, pull and torque worked out; the easiest to
//! use").
//!
//! - `mold.check`: the part checked for a mold opening along a pull: which faces each half
//!   moulds, undercuts (a slide or a lifter), walls without draft, wall thickness, projected
//!   area, volume and weight, where to part it. The viewport colours the faces by side.
//! - `mold.core_cavity`: the mold block round the part (larger by the shrinkage), the part cut
//!   out of it and the block split at the parting height into the core and the cavity, as
//!   features of the timeline.
//! - `mold.flow`: the fill of an injection mold or a die-casting die from a gate: the order it
//!   fills, the pressure, weld lines, air traps, freezing; the viewport colours the part.
//! - `mold.calc`: clamping and locking force, blanking, bending and drawing force, strip layout,
//!   bolt torque, each with how it was worked out.

use std::sync::Arc;

use serde_json::{Value, json};
use solidcraft_doc::mold::{self as m, Bend, Calc};
use solidcraft_doc::mold_flow::{self as mf, P3};
use solidcraft_geom::Vec3;

use super::CommandSpec;
use crate::params::{bad, bool_, str_, vec3};
use crate::{Result, Session};

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new("mold.check", "Mold Check", check).at("MOLD", "PART").icon("mold_check").noundo().params(
        "body: the part, pull?: [x, y, z] (the way the mold opens; default +Z), draft?: degrees (the least draft a wall along the pull needs; default 1), material?: a `mold.materials` id (for the weight; default abs). Colours the part: cavity side, core side, no draft, undercut → projected_area (mm² and cm²), volume, mass, surface_area, side_areas {cavity, core, no_draft, undercut}, wall {thinnest, mean, thickest}, parting (the height to split at), findings",
    ),
    CommandSpec::new("mold.core_cavity", "Core & Cavity", core_cavity).at("MOLD", "CORE CAVITY").icon("mold_core_cavity").params(
        "body: the part, parting?: the height (Z) to split the mold at (default: where the part is widest, from `mold.check`), shrink?: % (default the material's), material?: a `mold.materials` id (default abs), margin?: mm of block round the part (default: a quarter of its size, at least 15) → core, cavity (the bodies made), block size. The mold opens along +Z; the part stays.",
    ),
    CommandSpec::new("mold.flow", "Fill Analysis", flow).at("MOLD", "FLOW").icon("mold_flow").noundo().params(
        "body: the part, material?: a `mold.materials` id (plastics for injection moulding, alloys for die casting; default abs), gate?: [x, y, z] on the part (default: chosen on the surface near the middle where the wall is thickest), fill_time?: s (default the usual for the volume), pull?: [x, y, z], detail?: cubes the part is cut into (default 400000). Colours the part by when it fills → fill_time, pressure (MPa at the gate), flow_length, gate, last (the last place to fill), welds, air, frozen (points), notes",
    ),
    CommandSpec::new("mold.clear", "Clear Mold Colours", clear).icon("view_show_all").noundo().params("No parameters: takes the mold check or fill colours off the part."),
    CommandSpec::new("mold.calc", "Injection Force", calc).at("MOLD", "PRESS").icon("mold_clamp").noundo().params(
        "kind: injection | die_casting | blanking | bending | drawing | strip | bolt, and its numbers: \
         injection: area (cm², projected, one cavity) or body, volume (cm³) or body, wall (mm), material, cavities?, runners? (% more area), safety?; \
         die_casting: area or body, volume or body, wall, material (adc12, a380, zamak3, az91d), cavities?, overflow? (%), pressure? (MPa), safety?; \
         blanking: length (mm cut round, all punches), thickness, sheet (spcc, sus304, al5052 …), safety?; \
         bending: length, thickness, sheet, bend? (v|u|wipe), opening? (mm), safety?; \
         drawing: diameter, depth, thickness, sheet, safety?; \
         strip: width (across), length (along), thickness, area? (the blank's, mm²); \
         bolt: size (M4…M30), grade (8.8|10.9|12.9), k? (0.2 dry), torque? (N·m), load? (kN) \
         → lines [{label, value, unit, how}], notes",
    ),
    // Ribbon buttons opening the MOLD window at a page (the window runs the commands above).
    CommandSpec::new("mold.ribbon.die_flow", "Die Cast Flow", ui_only).noundo().at("MOLD", "FLOW").icon("mold_die_flow").params("No parameters: opens the fill analysis for die casting (the desktop app; scripts use mold.flow with an alloy)."),
    CommandSpec::new("mold.ribbon.die_force", "Die Cast Force", ui_only).noundo().at("MOLD", "PRESS").icon("mold_lock").params("No parameters: opens the locking force calculator (mold.calc kind die_casting)."),
    CommandSpec::new("mold.ribbon.blanking", "Blanking Force", ui_only).noundo().at("MOLD", "PRESS").icon("mold_blank").params("No parameters: opens the blanking and piercing force calculator (mold.calc kind blanking)."),
    CommandSpec::new("mold.ribbon.bending", "Bending Force", ui_only).noundo().at("MOLD", "PRESS").icon("mold_bend").params("No parameters: opens the bending force calculator (mold.calc kind bending)."),
    CommandSpec::new("mold.ribbon.drawing", "Drawing Force", ui_only).noundo().at("MOLD", "PRESS").icon("mold_draw").params("No parameters: opens the deep drawing calculator (mold.calc kind drawing)."),
    CommandSpec::new("mold.ribbon.strip", "Strip Layout", ui_only).noundo().at("MOLD", "PRESS").icon("mold_strip").params("No parameters: opens the strip layout calculator (mold.calc kind strip)."),
    CommandSpec::new("mold.ribbon.bolt", "Bolt Torque", ui_only).noundo().at("MOLD", "MACHINE").icon("mold_bolt").params("No parameters: opens the bolt torque calculator (mold.calc kind bolt)."),
    CommandSpec::new("mold.ribbon.roller", "Conveyor Roller", ui_only).noundo().at("MOLD", "MACHINE").icon("mold_roller").params("No parameters: opens the conveyor roller calculator (calc.machine kind roller)."),
    CommandSpec::new("mold.ribbon.conveyor", "Conveyor Drive", ui_only).noundo().at("MOLD", "MACHINE").icon("mold_conveyor").params("No parameters: opens the conveyor drive calculator (calc.machine kind conveyor)."),
    CommandSpec::new("mold.materials", "Mold Materials", materials).icon("material").noundo().params(
        "No parameters → plastics and casting alloys (id, name, process, melt, mold, shrink %, cavity pressure …), sheets (id, name, uts, shear, clearance %), bolts, grades",
    ),
];

/// What the viewport colours over the part after a check or a fill: the part's triangles
/// (world) and each one's value.
#[derive(Clone, Debug, PartialEq)]
pub struct MoldView {
    pub body: String,
    pub tris: Vec<[Vec3; 3]>,
    pub normals: Vec<Vec3>,
    pub what: MoldShow,
}

#[derive(Clone, Debug, PartialEq)]
pub enum MoldShow {
    /// Each triangle's side: 0 cavity, 1 core, 2 no draft, 3 undercut.
    Check { sides: Vec<u8> },
    /// The fill time (s), pressure at the end of fill (MPa) and wall (mm) at each corner of the
    /// (finely cut) triangles; the gate, the last place, weld lines, air traps and frozen walls.
    Fill {
        /// At each corner of each triangle.
        time: Vec<[f32; 3]>,
        pressure: Vec<[f32; 3]>,
        wall: Vec<[f32; 3]>,
        fill_time: f64,
        pressure_max: f64,
        gate: Vec3,
        last: Vec3,
        welds: Vec<Vec3>,
        air: Vec<Vec3>,
        frozen: Vec<Vec3>,
        die: bool,
    },
}

/// The body named (the part).
fn body_name(s: &Session, p: &Value, cmd: &str) -> Result<String> {
    let st = s.world_state();
    let b = str_(p, "body").ok_or_else(|| bad(cmd, "`body` must name the part"))?;
    st.body(b).map(|_| b.to_string()).ok_or_else(|| bad(cmd, format!("no body `{b}`")))
}

/// A body's triangles in the world, outward.
fn triangles(s: &Session, body: &str, cmd: &str) -> Result<Vec<[Vec3; 3]>> {
    let st = s.world_state();
    let b = st.body(body).ok_or_else(|| bad(cmd, format!("no body `{body}`")))?;
    let mesh = b.body.display_mesh(0.02).map_err(|e| bad(cmd, format!("the part cannot be meshed: {e}")))?;
    let mut out = Vec::with_capacity(mesh.triangles.len());
    for t in &mesh.triangles {
        let q = |i: u32| mesh.positions.get(i as usize).copied();
        if let (Some(a), Some(b), Some(c)) = (q(t[0]), q(t[1]), q(t[2])) {
            out.push([a, b, c]);
        }
        if out.len() > mf::MAX_TRIANGLES {
            return Err(bad(cmd, "the part has too many faces to check"));
        }
    }
    if out.is_empty() {
        return Err(bad(cmd, "the part has no faces"));
    }
    Ok(out)
}

fn p3(v: Vec3) -> P3 {
    [v.x, v.y, v.z]
}
fn v3(p: P3) -> Vec3 {
    Vec3::new(p[0], p[1], p[2])
}

fn pull_of(p: &Value, cmd: &str) -> Result<P3> {
    match p.get("pull") {
        None | Some(Value::Null) => Ok([0.0, 0.0, 1.0]),
        Some(Value::String(a)) => match a.trim().to_ascii_lowercase().as_str() {
            "x" | "+x" => Ok([1.0, 0.0, 0.0]),
            "-x" => Ok([-1.0, 0.0, 0.0]),
            "y" | "+y" => Ok([0.0, 1.0, 0.0]),
            "-y" => Ok([0.0, -1.0, 0.0]),
            "z" | "+z" => Ok([0.0, 0.0, 1.0]),
            "-z" => Ok([0.0, 0.0, -1.0]),
            _ => Err(bad(cmd, "`pull` is x, y, z (or −) or [x, y, z]")),
        },
        Some(v) => vec3(v).filter(|v| v.is_finite() && v.len() > 1e-9).map(p3).ok_or_else(|| bad(cmd, "`pull` must be a direction [x, y, z]")),
    }
}

fn material_of(p: &Value, cmd: &str) -> Result<&'static m::MoldMaterial> {
    let id = str_(p, "material").unwrap_or("abs");
    m::mold_material(id).ok_or_else(|| bad(cmd, format!("unknown material `{id}` (see mold.materials)")))
}

fn normal_of(t: &[Vec3; 3]) -> Vec3 {
    let n = (t[1] - t[0]).cross(t[2] - t[0]);
    let l = n.len();
    if l > 1e-15 { n * (1.0 / l) } else { Vec3::Z }
}

fn check(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "mold.check";
    let body = body_name(s, p, cmd)?;
    let pull = pull_of(p, cmd)?;
    let draft = match opt(p, "draft", cmd)? {
        Some(d) if d.is_finite() && (0.0..=30.0).contains(&d) => d,
        Some(_) => return Err(bad(cmd, "`draft` must be 0 to 30 degrees")),
        None => 1.0,
    };
    let mat = material_of(p, cmd)?;
    let tris = triangles(s, &body, cmd)?;
    let world: Vec<[P3; 3]> = tris.iter().map(|t| [p3(t[0]), p3(t[1]), p3(t[2])]).collect();
    let part = mf::Part::new(&world, pull).map_err(|e| bad(cmd, e))?;
    let c = mf::check(&part, draft, 400_000).map_err(|e| bad(cmd, e))?;
    let sides: Vec<u8> = c
        .sides
        .iter()
        .map(|x| match x {
            mf::Side::Cavity => 0,
            mf::Side::Core => 1,
            mf::Side::NoDraft => 2,
            mf::Side::Undercut => 3,
        })
        .collect();
    let mass_g = c.volume / 1000.0 * mat.density;
    let mut findings = Vec::new();
    if c.side_areas[3] > 0.5 {
        findings.push(format!("! undercuts: {:.0} mm² no half of the mold releases (red): a slide or a lifter, or change the part", c.side_areas[3]));
    }
    if c.side_areas[2] > 0.5 {
        findings
            .push(format!("! {:.0} mm² of walls have less than {draft}° draft (yellow): add draft (1° to 2°, more for texture)", c.side_areas[2]));
    }
    if c.wall[0] < mat.wall.0 - 1e-6 {
        findings
            .push(format!("! walls as thin as {:.2} mm: thinner than {} is usually moulded ({}–{} mm)", c.wall[0], mat.name, mat.wall.0, mat.wall.1));
    }
    if c.wall[2] > mat.wall.1 * 1.5 {
        findings.push(format!("! walls up to {:.1} mm thick: sink marks and a long cycle; core them out", c.wall[2]));
    }
    if c.wall[2] > 2.5 * c.wall[1].max(0.1) {
        findings.push("! the wall changes a lot: keep it even (thick spots sink, warp)".to_string());
    }
    if findings.is_empty() {
        findings.push("the part moulds in a two-plate mold as it is".into());
    }
    // The parting height back in the world (along the pull).
    let frame = part.frame;
    let parting = frame.from([0.0, 0.0, c.parting]);
    let along = Vec3::new(pull[0], pull[1], pull[2]).normalized().unwrap_or(Vec3::Z);
    s.mold_view =
        Some(Arc::new(MoldView { body: body.clone(), normals: tris.iter().map(normal_of).collect(), tris, what: MoldShow::Check { sides } }));
    Ok(json!({
        "body": body,
        "projected_area": c.projected_area, "projected_area_cm2": c.projected_area / 100.0,
        "volume": c.volume, "volume_cm3": c.volume / 1000.0, "mass_g": mass_g, "surface_area": c.surface_area,
        "side_areas": {"cavity": c.side_areas[0], "core": c.side_areas[1], "no_draft": c.side_areas[2], "undercut": c.side_areas[3]},
        "wall": {"thinnest": c.wall[0], "mean": c.wall[1], "thickest": c.wall[2]},
        "parting": v3(parting).dot(along),
        "height": [c.height[0], c.height[1]],
        "detail_mm": c.cell,
        "findings": findings,
    }))
}

fn clear(s: &mut Session, _p: &Value) -> Result<Value> {
    s.mold_view = None;
    Ok(json!({}))
}

fn flow(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "mold.flow";
    let body = body_name(s, p, cmd)?;
    let pull = pull_of(p, cmd)?;
    let mat = material_of(p, cmd)?;
    let gate = match p.get("gate") {
        None | Some(Value::Null) => None,
        Some(v) => Some(vec3(v).filter(|g| g.is_finite()).map(p3).ok_or_else(|| bad(cmd, "`gate` must be a point [x, y, z]"))?),
    };
    let fill_time = match opt(p, "fill_time", cmd)? {
        Some(t) if t.is_finite() && t > 0.0 && t <= 60.0 => Some(t),
        Some(_) => return Err(bad(cmd, "`fill_time` must be 0 to 60 s")),
        None => None,
    };
    let detail = match opt(p, "detail", cmd)? {
        Some(d) if d.is_finite() && (1000.0..=mf::MAX_CELLS as f64).contains(&d) => d as usize,
        Some(_) => return Err(bad(cmd, format!("`detail` must be 1000 to {}", mf::MAX_CELLS))),
        None => 400_000,
    };
    let tris = triangles(s, &body, cmd)?;
    let world: Vec<[P3; 3]> = tris.iter().map(|t| [p3(t[0]), p3(t[1]), p3(t[2])]).collect();
    let part = mf::Part::new(&world, pull).map_err(|e| bad(cmd, e))?;
    let f = mf::fill(&part, mat, gate, fill_time, detail).map_err(|e| bad(cmd, e))?;
    // The triangles cut finer (about two cubes a side) so the colours run smoothly over them.
    let tris = finer(&tris, f.vox.cell * 2.0, 400_000);
    let normals: Vec<Vec3> = tris.iter().map(normal_of).collect();
    let (mut time, mut pressure, mut wall) = (Vec::with_capacity(tris.len()), Vec::with_capacity(tris.len()), Vec::with_capacity(tris.len()));
    for (t, n) in tris.iter().zip(&normals) {
        let mut v = [[f32::NAN; 3]; 3];
        for (k, q) in t.iter().enumerate() {
            let (a, b, w) = f.at(p3(*q), p3(*n)).unwrap_or((f32::NAN, f32::NAN, f32::NAN));
            v[0][k] = a;
            v[1][k] = b;
            v[2][k] = w;
        }
        time.push(v[0]);
        pressure.push(v[1]);
        wall.push(v[2]);
    }
    let die = mat.process == m::Process::DieCasting;
    let pts = |v: &[P3]| v.iter().map(|q| json!([q[0], q[1], q[2]])).collect::<Vec<_>>();
    let out = json!({
        "body": body,
        "material": mat.id,
        "process": if die { "die_casting" } else { "injection" },
        "fill_time": f.fill_time,
        "pressure": f.pressure_needed,
        "flow_length": f.flow_length,
        "volume": f.volume,
        "gate": [f.gate[0], f.gate[1], f.gate[2]],
        "last": [f.last[0], f.last[1], f.last[2]],
        "welds": pts(&f.welds),
        "air": pts(&f.air),
        "frozen": pts(&f.frozen),
        "detail_mm": f.vox.cell,
        "notes": f.notes,
    });
    s.mold_view = Some(Arc::new(MoldView {
        body,
        tris,
        normals,
        what: MoldShow::Fill {
            time,
            pressure,
            wall,
            fill_time: f.fill_time,
            pressure_max: f.pressure_needed,
            gate: v3(f.gate),
            last: v3(f.last),
            welds: f.welds.iter().copied().map(v3).collect(),
            air: f.air.iter().copied().map(v3).collect(),
            frozen: f.frozen.iter().copied().map(v3).collect(),
            die,
        },
    }));
    Ok(out)
}

fn ui_only(_: &mut Session, _: &Value) -> Result<Value> {
    Ok(json!({"ui_only": true}))
}

/// Triangles cut into smaller ones with sides about `edge` long (longer when that would make more
/// than `max`).
fn finer(tris: &[[Vec3; 3]], edge: f64, max: usize) -> Vec<[Vec3; 3]> {
    let longest = |t: &[Vec3; 3]| (t[1] - t[0]).len().max((t[2] - t[1]).len()).max((t[0] - t[2]).len());
    let mut edge = edge.max(1e-6);
    for _ in 0..20 {
        let total: usize = tris.iter().map(|t| ((longest(t) / edge).ceil().clamp(1.0, 32.0) as usize).pow(2)).sum();
        if total <= max {
            break;
        }
        edge *= 1.4;
    }
    let mut out = Vec::new();
    for t in tris {
        let n = (longest(t) / edge).ceil().clamp(1.0, 32.0) as usize;
        let at = |i: usize, j: usize| t[0] + (t[1] - t[0]) * (i as f64 / n as f64) + (t[2] - t[0]) * (j as f64 / n as f64);
        for i in 0..n {
            for j in 0..(n - i) {
                out.push([at(i, j), at(i + 1, j), at(i, j + 1)]);
                if i + j + 1 < n {
                    out.push([at(i + 1, j), at(i + 1, j + 1), at(i, j + 1)]);
                }
            }
        }
        if out.len() > max * 2 {
            break;
        }
    }
    out
}

fn materials(_s: &mut Session, _p: &Value) -> Result<Value> {
    Ok(json!({
        "molding": m::MOLD_MATERIALS,
        "sheets": m::SHEET_MATERIALS,
        "bolts": m::BOLTS.iter().map(|b| b.0).collect::<Vec<_>>(),
        "grades": m::BOLT_GRADES.iter().map(|g| g.0).collect::<Vec<_>>(),
    }))
}

/// A number given, else from the body (projected area cm² along +Z, volume cm³), else an error.
fn area_volume(s: &Session, p: &Value, cmd: &str) -> Result<(f64, f64)> {
    let (area, volume) = (opt(p, "area", cmd)?, opt(p, "volume", cmd)?);
    if let (Some(a), Some(v)) = (area, volume) {
        return Ok((a, v));
    }
    if str_(p, "body").is_none() {
        return Err(bad(cmd, "give the projected `area` (cm²) and the `volume` (cm³), or a `body`"));
    }
    let body = body_name(s, p, cmd)?;
    let tris = triangles(s, &body, cmd)?;
    let world: Vec<[P3; 3]> = tris.iter().map(|t| [p3(t[0]), p3(t[1]), p3(t[2])]).collect();
    let part = mf::Part::new(&world, pull_of(p, cmd)?).map_err(|e| bad(cmd, e))?;
    Ok((area.unwrap_or_else(|| part.projected_area() / 100.0), volume.unwrap_or_else(|| part.volume() / 1000.0)))
}

fn sheet_of(p: &Value, cmd: &str) -> Result<&'static m::SheetMaterial> {
    let id = str_(p, "sheet").unwrap_or("spcc");
    m::sheet_material(id).ok_or_else(|| bad(cmd, format!("unknown sheet `{id}` (see mold.materials)")))
}

/// A number if given: anything else under the key is refused.
fn opt(p: &Value, k: &str, cmd: &str) -> Result<Option<f64>> {
    match p.get(k) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v.as_f64().filter(|x| x.is_finite() && x.abs() < 1e9).map(Some).ok_or_else(|| bad(cmd, format!("`{k}` must be a number"))),
    }
}

fn need(p: &Value, k: &str, cmd: &str) -> Result<f64> {
    opt(p, k, cmd)?.ok_or_else(|| bad(cmd, format!("`{k}` must be a number")))
}

fn calc(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "mold.calc";
    let safety = opt(p, "safety", cmd)?.unwrap_or(1.2);
    let kind = str_(p, "kind").unwrap_or("");
    let r: std::result::Result<Calc, String> = match kind {
        "injection" => {
            let (a, v) = area_volume(s, p, cmd)?;
            let cav = opt(p, "cavities", cmd)?.unwrap_or(1.0);
            if !(cav.is_finite() && (1.0..=128.0).contains(&cav)) {
                return Err(bad(cmd, "`cavities` must be 1 to 128"));
            }
            m::injection(
                a,
                v,
                opt(p, "wall", cmd)?.unwrap_or(2.0),
                material_of(p, cmd)?,
                cav.round() as u32,
                opt(p, "runners", cmd)?.unwrap_or(10.0),
                safety,
            )
        }
        "die_casting" => {
            let (a, v) = area_volume(s, p, cmd)?;
            let mat = m::mold_material(str_(p, "material").unwrap_or("adc12")).ok_or_else(|| bad(cmd, "unknown alloy (see mold.materials)"))?;
            let cav = opt(p, "cavities", cmd)?.unwrap_or(1.0);
            if !(cav.is_finite() && (1.0..=32.0).contains(&cav)) {
                return Err(bad(cmd, "`cavities` must be 1 to 32"));
            }
            m::die_casting(
                a,
                v,
                opt(p, "wall", cmd)?.unwrap_or(3.0),
                mat,
                cav.round() as u32,
                opt(p, "overflow", cmd)?.unwrap_or(30.0),
                opt(p, "pressure", cmd)?.unwrap_or(mat.cavity_mpa),
                safety,
            )
        }
        "blanking" => m::blanking(need(p, "length", cmd)?, need(p, "thickness", cmd)?, sheet_of(p, cmd)?, opt(p, "safety", cmd)?.unwrap_or(1.25)),
        "bending" => {
            let bend = match str_(p, "bend").unwrap_or("v") {
                "v" | "V" => Bend::V,
                "u" | "U" => Bend::U,
                "wipe" | "edge" | "l" | "L" => Bend::Wipe,
                _ => return Err(bad(cmd, "`bend` is v, u or wipe")),
            };
            m::bending(need(p, "length", cmd)?, need(p, "thickness", cmd)?, sheet_of(p, cmd)?, bend, opt(p, "opening", cmd)?.unwrap_or(0.0), safety)
        }
        "drawing" => m::drawing(need(p, "diameter", cmd)?, need(p, "depth", cmd)?, need(p, "thickness", cmd)?, sheet_of(p, cmd)?, safety),
        "strip" => m::strip(need(p, "width", cmd)?, need(p, "length", cmd)?, need(p, "thickness", cmd)?, opt(p, "area", cmd)?),
        "bolt" => m::bolt(
            str_(p, "size").unwrap_or("M10"),
            str_(p, "grade").unwrap_or("10.9"),
            opt(p, "k", cmd)?.unwrap_or(0.2),
            opt(p, "torque", cmd)?,
            opt(p, "load", cmd)?,
        ),
        _ => return Err(bad(cmd, "`kind` is injection, die_casting, blanking, bending, drawing, strip or bolt")),
    };
    let c = r.map_err(|e| bad(cmd, e))?;
    Ok(json!({"kind": kind, "lines": c.lines, "notes": c.notes}))
}

/// The bodies' names now.
fn names(s: &Session) -> Vec<String> {
    s.model.state().bodies.iter().map(|b| b.name.clone()).collect()
}

fn core_cavity(s: &mut Session, p: &Value) -> Result<Value> {
    // One undo step: the steps' own are dropped (this command's goes on after).
    let depth = s.undo.len();
    let r = build_core_cavity(s, p);
    s.undo.truncate(depth);
    r
}

fn build_core_cavity(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "mold.core_cavity";
    let body = str_(p, "body").map(str::to_string).ok_or_else(|| bad(cmd, "`body` must name the part"))?;
    let mat = material_of(p, cmd)?;
    let shrink = match opt(p, "shrink", cmd)? {
        Some(v) if v.is_finite() && (0.0..=5.0).contains(&v) => v,
        Some(_) => return Err(bad(cmd, "`shrink` must be 0 to 5 %")),
        None => mat.shrink,
    };
    let st = s.world_state();
    let pb = st.body(&body).ok_or_else(|| bad(cmd, format!("no body `{body}`")))?;
    let bb = pb.mesh().bounds();
    let size = bb.max - bb.min;
    if !(size.x > 0.0 && size.y > 0.0 && size.z > 0.0) {
        return Err(bad(cmd, "the part is flat or empty"));
    }
    let margin = match opt(p, "margin", cmd)? {
        Some(v) if v.is_finite() && (1.0..=1000.0).contains(&v) => v,
        Some(_) => return Err(bad(cmd, "`margin` must be 1 to 1000 mm")),
        None => (size.x.max(size.y).max(size.z) / 4.0).max(15.0).round(),
    };
    let parting = match opt(p, "parting", cmd)? {
        Some(z) if z.is_finite() => z,
        Some(_) => return Err(bad(cmd, "`parting` must be a height")),
        None => {
            let r = check(s, &json!({"body": body}))?;
            s.mold_view = None;
            r["parting"].as_f64().unwrap_or((bb.min.z + bb.max.z) / 2.0)
        }
    };
    let k = 1.0 + shrink / 100.0;
    let c = (bb.min + bb.max) * 0.5;
    // The part made larger by the shrinkage (a copy; the part stays as drawn).
    let before = names(s);
    let r = s.execute("solid.move", &json!({"bodies": [body.clone()], "translate": [0, 0, 0], "copy": true}))?;
    let copy = r
        .get("created_bodies")
        .and_then(Value::as_array)
        .and_then(|a| a.first())
        .and_then(Value::as_str)
        .map(str::to_string)
        .or_else(|| names(s).into_iter().find(|n| !before.contains(n)))
        .ok_or_else(|| bad(cmd, "the copy of the part could not be made"))?;
    if shrink > 0.0 {
        s.execute("solid.scale", &json!({"bodies": [copy.clone()], "factor": format!("{k}"), "origin": [c.x, c.y, c.z]}))?;
    }
    // The block round it, square, its sizes rounded up to 5 mm.
    let up = |v: f64| (v / 5.0).ceil() * 5.0;
    let (w, d, h) = (up(size.x * k + 2.0 * margin), up(size.y * k + 2.0 * margin), up(size.z * k + 2.0 * margin));
    let corner = [c.x - w / 2.0, c.y - d / 2.0, c.z - h / 2.0];
    if !(parting > corner[2] + 1.0 && parting < corner[2] + h - 1.0) {
        return Err(bad(cmd, "the parting height must be inside the mold block"));
    }
    let before = names(s);
    s.execute("solid.box", &json!({"length": w, "width": d, "height": h, "corner": corner, "operation": "new"}))?;
    let block = names(s).into_iter().find(|n| !before.contains(n)).ok_or_else(|| bad(cmd, "the mold block could not be made"))?;
    s.execute("solid.cavity", &json!({"target": block.clone(), "tools": [copy.clone()], "keep_tools": false}))?;
    let before = names(s);
    s.execute("solid.split_body", &json!({"body": block.clone(), "plane": {"origin": [c.x, c.y, parting], "normal": [0, 0, 1]}}))?;
    let mut halves: Vec<String> = vec![block.clone()];
    halves.extend(names(s).into_iter().filter(|n| !before.contains(n)));
    halves.retain(|n| s.world_state().body(n).is_some());
    if halves.len() < 2 {
        return Err(bad(cmd, "the block could not be split at the parting height"));
    }
    // The upper half is the cavity, the lower the core.
    let mid_z = |n: &String| {
        let st = s.world_state();
        st.body(n).map_or(0.0, |b| {
            let bb = b.mesh().bounds();
            (bb.min.z + bb.max.z) / 2.0
        })
    };
    halves.sort_by(|a, b| mid_z(a).total_cmp(&mid_z(b)));
    let (low, high) = (halves.first().cloned().unwrap_or_default(), halves.last().cloned().unwrap_or_default());
    let name = |s: &Session, want: &str| {
        let taken = names(s);
        if !taken.iter().any(|n| n == want) {
            return want.to_string();
        }
        (2..1000).map(|i| format!("{want} {i}")).find(|n| !taken.contains(n)).unwrap_or_else(|| want.to_string())
    };
    let core = name(s, "Core");
    s.execute("body.rename", &json!({"body": low, "name": core}))?;
    let cavity = name(s, "Cavity");
    s.execute("body.rename", &json!({"body": high, "name": cavity}))?;
    let _ = bool_(p, "keep");
    Ok(json!({"core": core, "cavity": cavity, "block": [w, d, h], "parting": parting, "shrink": shrink, "margin": margin}))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use crate::Session;

    fn run(s: &mut Session, id: &str, p: serde_json::Value) -> serde_json::Value {
        s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"))
    }

    #[test]
    fn a_box_part_checks_and_fills() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 100, "width": 60, "height": 3}));
        assert!(s.execute("mold.check", &json!({})).is_err(), "the part must be named");
        let c = run(&mut s, "mold.check", json!({"body": "Body1"}));
        assert!((c["projected_area_cm2"].as_f64().unwrap() - 60.0).abs() < 1.0, "{c}");
        assert!((c["volume_cm3"].as_f64().unwrap() - 18.0).abs() < 0.01);
        // Square sides: no draft.
        assert!(c["side_areas"]["no_draft"].as_f64().unwrap() > 900.0, "{c}");
        assert!(s.mold_view.is_some());
        let f = run(&mut s, "mold.flow", json!({"body": "Body1", "material": "pp", "detail": 100000}));
        assert!(f["fill_time"].as_f64().unwrap() > 0.2 && f["pressure"].as_f64().unwrap() > 0.0, "{f}");
        let f2 = run(&mut s, "mold.flow", json!({"body": "Body1", "material": "adc12", "detail": 50000}));
        assert_eq!(f2["process"], "die_casting");
        run(&mut s, "mold.clear", json!({}));
        assert!(s.mold_view.is_none());
        // The calculator, from the body.
        let r = run(&mut s, "mold.calc", json!({"kind": "injection", "body": "Body1", "material": "abs", "wall": 3}));
        assert_eq!(r["lines"][0]["label"], "Clamping force");
        let r = run(&mut s, "mold.calc", json!({"kind": "bolt", "size": "M12", "grade": "12.9"}));
        assert!(r["lines"][1]["value"].as_f64().unwrap() > 100.0, "{r}");
        for bad in [
            json!({"kind": "nope"}),
            json!({"kind": "injection"}),
            json!({"kind": "blanking", "length": -1, "thickness": 1}),
            json!({"kind": "bolt", "size": "M100"}),
            json!({"kind": "injection", "area": 10, "volume": 5, "cavities": 1e9}),
        ] {
            assert!(s.execute("mold.calc", &bad).is_err(), "{bad}");
        }
        assert!(s.execute("mold.flow", &json!({"body": "Body1", "material": "unobtainium"})).is_err());
        assert!(s.execute("mold.flow", &json!({"body": "Body1", "gate": [1e8, 0, 0]})).is_err());
        assert!(s.execute("mold.check", &json!({"body": "Body1", "pull": [0, 0, 0]})).is_err());
    }

    #[test]
    fn core_and_cavity_split_round_the_part() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 60, "width": 40, "height": 20}));
        let undo = s.undo.len();
        let r = run(&mut s, "mold.core_cavity", json!({"body": "Body1", "parting": 0, "material": "abs"}));
        assert_eq!(s.undo.len(), undo + 1, "one undo step");
        let st = s.world_state();
        let core = st.body(r["core"].as_str().unwrap()).unwrap().mesh().bounds();
        let cavity = st.body(r["cavity"].as_str().unwrap()).unwrap().mesh().bounds();
        assert!((core.max.z).abs() < 1e-6 && (cavity.min.z).abs() < 1e-6, "{core:?} {cavity:?}");
        // The part stays as it was.
        assert!(st.body("Body1").is_some());
        assert!(s.execute("mold.core_cavity", &json!({"body": "Body1", "parting": 1e6})).is_err());
    }
}
