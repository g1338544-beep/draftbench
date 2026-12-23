//! Sheet metal bent on a press brake and cut in a die, an air cylinder and a spring at work
//! (owner: "everything the machines do, shown so a customer understands it"). The shapes and
//! numbers come from [`solidcraft_doc::sheet_bending`] and [`solidcraft_doc::sheet_cutting`]; the
//! cylinder's are the usual p × A and the spring's G d⁴ / 8 D³ n.

use std::f64::consts::PI;

use serde_json::{Value, json};
use solidcraft_doc::motion::{Cylinder, Work, WorkKind};
use solidcraft_doc::sheet_bending::Bending;
use solidcraft_doc::sheet_cutting::{BROKEN, Cutting, SECTION, SHEARED};
use solidcraft_doc::sheet_forming::Shown;
use solidcraft_doc::{Mat, apply_point, apply_vector, joints, mold};
use solidcraft_geom::{Mesh, Vec3};

use super::CommandSpec;
use super::sim_kit::{BLUE, DARK, FRAME, ORANGE, Part, STEEL, at, ground, make, named, num, slider, whole};
use super::sim_work::{Legend, Spot, What, WorkPart, WorkView, made, mixed, part_of, place, ramp, rows};
use crate::params::{bad, str_};
use crate::{Result, Session};

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new("sim.bending", "Sheet Bending", bending).at("SOLID", "SIM").icon("sim_bending").params(
        "body? (name) or component?: the finished bent sheet part (every bend with a radius inside and outside); material?: \
         spcc|sphc|secc|spfh590|sus304|sus430|al1100|al5052|brass|copper (default spcc); time?: s for each bend (default 4). Makes a simulation \
         of the flat blank bent on a press brake, one bend after another, with the blade and V die for each and its springback (an estimate, \
         not a finite element analysis). → study, thickness, blank: [mm, mm], bends: [{angle, over, springback, radius, length, opening, force \
         (kN), flange, flange_least, risk: 0|1|2, why}]",
    ),
    CommandSpec::new("sim.cutting", "Punching and Cutting", cutting).at("SOLID", "SIM").icon("sim_cutting").params(
        "body? (name) or component?: a flat sheet part; material?: as sim.bending; time?: s a stroke (default 2.5). Makes a simulation of its \
         holes pierced and the part blanked out of the strip in a progressive die made from its outline, cut open so the slugs are seen \
         falling. → study, thickness, holes, pierce_length, blank_length, pierce_force, blank_force, strip_force (kN), clearance, strip, pitch, \
         used (%), narrowest, web, risk: 0|1|2, why",
    ),
    CommandSpec::new("sim.actuator", "Cylinder and Spring", actuator).at("SOLID", "SIM").icon("sim_actuator").params(
        "kind?: double|single|spring (default double: air both ways; single: a spring brings the rod back; spring: a compression spring alone, \
         pressed); at?: [x,y,z] (middle of the base's top; default the origin); bore?: mm (default 40); rod?: mm (default 16); stroke?: mm (default \
         80); pressure?: MPa (default 0.5); wire?, coil? (its middle diameter), turns?: the spring's; time?: s a stroke (default 1.2); name?. \
         Makes it cut open, and its cycle with the air going in and out and the forces. → joint, study, push, pull (N), air (normal litres a \
         cycle), rate (N/mm), spring_force (N at the end), squeezed (% of what the coils allow)",
    ),
];

const TOOL: [u8; 3] = [236, 140, 44];
const STEEL_CUT: [u8; 3] = [222, 228, 235];
const BLOCK: [u8; 3] = [150, 160, 172];
const SPRING_BLUE: [u8; 3] = [58, 120, 190];

/// All that study `id` shows of the parts it works on while its tools are on them: what a view of
/// it must hold.
pub fn reach(s: &Session, id: u64) -> solidcraft_geom::Aabb3 {
    let mut out = solidcraft_geom::Aabb3::EMPTY;
    let Some(m) = s.doc.assembly.studies.iter().find(|m| m.id == id) else { return out };
    let mut t = s.scratch();
    for w in m.works.iter().filter(|w| w.kind.reshapes()).take(40) {
        if t.execute("motion.play", &json!({"study": id, "step": w.from + 0.75 * (w.to - w.from)})).is_ok() {
            for p in t.work_view.iter().flat_map(|v| &v.parts).filter(|p| !p.mesh.triangles.is_empty()) {
                out = out.union(&p.mesh.bounds());
            }
        }
    }
    out
}

/// Where a stroke is.
pub(super) struct Stroke {
    /// How far through (0 to 1), and seconds since the part's last one ended.
    pub q: f64,
    pub after: f64,
    /// Seconds it takes.
    pub time: f64,
    pub begun: bool,
}

fn coloured(s: &Shown, outside: [u8; 3], inner: [u8; 3]) -> Vec<[u8; 3]> {
    s.values.iter().map(|v| if (*v - SECTION).abs() < 0.1 { inner } else { outside }).collect()
}

/// The sheet on its press brake; whether it stands for the part.
pub(super) fn bend(view: &mut WorkView, b: &Bending, (material, nth): (&str, usize), (up, back): (Vec3, Vec3), s: &Stroke, own: [u8; 3], pose: &Mat) -> bool {
    let Some(m) = mold::sheet_material(material) else { return false };
    let scene = b.at(nth, s.q, s.after, up, back, m);
    let most = b.bends.iter().map(|x| 1.0 / (2.0 * x.radius / b.thickness + 1.0)).fold(0.05, f64::max) as f32;
    let colours = scene.sheet.values.iter().map(|v| mixed(own, ramp(0.5 + 0.5 * v / most), (v.abs() / most * 2.0).min(1.0))).collect();
    place(view, scene.sheet, colours, pose);
    let (blade, die) = (coloured(&scene.blade, TOOL, TOOL), coloured(&scene.die, BLOCK, BLOCK));
    place(view, scene.blade, blade, pose);
    place(view, scene.die, die, pose);
    let Some(n) = b.bends.get(scene.bend).filter(|_| s.begun) else { return true };
    let worst = b.bends.iter().max_by_key(|x| x.risk).filter(|_| s.after > 0.0).unwrap_or(n);
    view.legend = Some(Legend {
        title: "Stretch of the steel at the bend",
        ramp: (0..=8).map(|i| ramp(i as f32 / 8.0)).collect(),
        low: format!("-{:.0} %", most * 100.0),
        high: format!("+{:.0} %", most * 100.0),
        rows: rows(vec![
            ("Bend number", format!("{} / {}", scene.bend + 1, b.bends.len())),
            ("Bent now", format!("{:.0}° / {:.0}°", scene.angle, n.angle)),
            ("Press to, then it springs back", format!("{:.1}° → {:.1}°", n.over, n.angle)),
            ("Bending force", format!("{:.1} kN", if scene.pressed { n.force } else { 0.0 })),
            ("V opening", format!("{:.0} mm", n.opening)),
            ("Flange (at least)", format!("{:.0} mm (≥ {:.0})", n.flange, n.flange_least)),
            ("Flat blank", format!("{:.1} × {:.1} × {:.1} mm", b.blank[0].max(b.blank[1]), b.blank[0].min(b.blank[1]), b.thickness)),
        ]),
        verdict: Some((worst.risk, worst.why.clone())),
        dots: Vec::new(),
    });
    true
}

/// The strip, its slugs and the die; whether they stand for the part.
pub(super) fn cut(view: &mut WorkView, c: &Cutting, station: usize, s: &Stroke, own: [u8; 3], pose: &Mat) -> bool {
    let scene = c.at(station, s.q, s.time, s.after);
    let edges = |x: &Shown, body: [u8; 3]| -> Vec<[u8; 3]> {
        x.values
            .iter()
            .map(|v| if (*v - SHEARED).abs() < 0.1 { [240, 244, 248] } else if (*v - BROKEN).abs() < 0.1 { [112, 118, 126] } else { body })
            .collect()
    };
    let (strip, part, slugs) = (edges(&scene.strip, mixed(own, [120, 132, 146], 0.35)), edges(&scene.part, own), edges(&scene.slugs, [245, 178, 60]));
    let (punch, die, plate) = (coloured(&scene.punches, TOOL, TOOL), coloured(&scene.die, BLOCK, STEEL_CUT), coloured(&scene.stripper, SPRING_BLUE, [186, 212, 240]));
    for (x, colours) in [(scene.strip, strip), (scene.part, part), (scene.slugs, slugs), (scene.punches, punch), (scene.die, die), (scene.stripper, plate)] {
        if !x.triangles.is_empty() {
            place(view, x, colours, pose);
        }
    }
    if s.begun {
        let n = &c.cut;
        let now = |i: usize, kn: f64| if scene.station == i && scene.through > 0.0 && scene.through < 1.0 { format!("▶ {kn:.1} kN") } else { format!("{kn:.1} kN") };
        view.legend = Some(Legend {
            title: "Cut in the die",
            ramp: Vec::new(),
            low: String::new(),
            high: String::new(),
            rows: rows(vec![
                ("Holes pierced", n.holes.to_string()),
                ("Force to pierce", now(0, n.pierce_force)),
                ("Force to blank", now(1, n.blank_force)),
                ("Length cut", format!("{:.0} mm", n.pierce_length + n.blank_length)),
                ("Clearance each side", format!("{:.2} mm", n.clearance)),
                ("Strip and step", format!("{:.0} / {:.0} mm", n.strip, n.pitch)),
                ("Steel used", format!("{:.0} %", n.used)),
            ]),
            verdict: Some((n.risk, n.why.clone())),
            dots: vec![([240, 244, 248], "Edge: sheared bright"), ([112, 118, 126], "Edge: broken rough"), ([245, 178, 60], "Slugs that fall")],
        });
    }
    true
}

const PRESSED: [u8; 3] = [40, 130, 240];
const VENTED: [u8; 3] = [196, 214, 232];

/// A round wire along `line`.
fn wire(line: &[Vec3], thick: f64) -> Mesh {
    const ROUND: u32 = 8;
    let mut m = Mesh::default();
    let mut side: Option<Vec3> = None;
    for (k, p) in line.iter().enumerate() {
        let (a, b) = (line[k.saturating_sub(1)], line[(k + 1).min(line.len() - 1)]);
        let t = (b - a).normalized().unwrap_or(Vec3::Z);
        // Carried on from the last ring, so the wire is not twisted.
        let u = side.map(|s| s - t * s.dot(t)).and_then(Vec3::normalized).unwrap_or_else(|| t.any_perp());
        side = Some(u);
        let v = t.cross(u);
        for j in 0..ROUND {
            let g = f64::from(j) / f64::from(ROUND) * 2.0 * PI;
            let n = u * g.cos() + v * g.sin();
            m.positions.push(*p + n * (thick / 2.0));
            m.normals.push(n);
        }
        if k > 0 {
            let b = (k as u32 - 1) * ROUND;
            for j in 0..ROUND {
                let (a0, a1) = (b + j, b + (j + 1) % ROUND);
                m.triangles.extend([[a0, a1, a0 + ROUND], [a1, a1 + ROUND, a0 + ROUND]]);
            }
        }
    }
    m
}

/// The air in a cylinder and its spring, where the rod is now. `out`: which way the air pushes
/// (none: it has not begun).
pub(super) fn air(s: &Session, view: &mut WorkView, w: &Work, c: &Cylinder, out: Option<bool>, step: f64, rate: f64) {
    let (barrel, rod) = (joints::occurrence_world(&s.doc, w.part), joints::occurrence_world(&s.doc, c.rod));
    let axis = apply_vector(&barrel, c.axis);
    let home = apply_point(&barrel, c.at);
    // How far out it is: both parts are made where the rod is home.
    let x = (apply_point(&rod, c.at) - home).dot(axis).clamp(0.0, c.stroke) + 0.0;
    let time = ((w.to - w.from) / rate).max(1e-6);
    let moving = out.is_some() && step > w.from && step < w.to;
    let round = |d: f64| PI / 4.0 * d * d;
    let (push, pull) = (c.mpa * round(c.bore), c.mpa * (round(c.bore) - round(c.shaft)));
    let mut table: Vec<(&str, String)> = Vec::new();
    let mut verdict = None;
    let mut dots = Vec::new();
    if c.mpa > 0.0 {
        let sprung = c.spring.is_some();
        let into = out.unwrap_or(false);
        // The half away from who looks.
        let back = (Vec3::Y - axis * axis.y).normalized().unwrap_or_else(|| axis.any_perp());
        let across = back.cross(axis);
        let put = |o: Vec3| -> Mat { [[across.x, across.y, across.z, 0.0], [back.x, back.y, back.z, 0.0], [axis.x, axis.y, axis.z, 0.0], [o.x, o.y, o.z, 1.0]] };
        let ring = |d: f64| -> Vec<solidcraft_geom::Vec2> {
            (0..48).map(|k| f64::from(k) / 48.0 * 2.0 * PI).map(|g| solidcraft_geom::Vec2::new(g.cos() * d / 2.0, g.sin() * d / 2.0)).collect()
        };
        let colour = |on: bool| if on && out.is_some() { PRESSED } else { VENTED };
        let mut fill = |from: f64, to: f64, hole: f64, on: bool| {
            if to - from > 0.05 {
                let mut loops = vec![ring(c.bore - 0.3)];
                if hole > 0.0 {
                    loops.push(ring(hole + 0.2));
                }
                let mut shown = Shown::default();
                solidcraft_doc::sheet_cutting::half_prism(&loops, from, to, &put(home), &mut shown);
                let colours = vec![colour(on); shown.values.len()];
                place(view, shown, colours, &solidcraft_doc::IDENTITY);
            }
        };
        // Behind the piston, and in front of it (left out where the spring is to be seen).
        fill(-0.5 * c.room.min(4.0), x, 0.0, into);
        if !sprung {
            fill(x + c.piston, c.piston + c.stroke + c.room, c.shaft, !into);
        }
        // Air through the ports: in under pressure, out where it is let go.
        if moving {
            for (i, port) in c.ports.iter().enumerate() {
                let entering = (i == 0) == into;
                if sprung && i == 1 {
                    continue;
                }
                let at = apply_point(&barrel, *port);
                let up = (at - home - axis * (at - home).dot(axis)).normalized().unwrap_or(Vec3::Z);
                for k in 0..14 {
                    let f = (step / rate * 2.2 + f64::from(k) / 14.0).fract();
                    let f = if entering { 1.0 - f } else { f };
                    let g = f64::from(k) * 2.4;
                    let wide = (0.05 + 0.10 * f) * c.bore;
                    let p = at + up * (f * 0.9 * c.bore) + axis * (g.cos() * wide) + axis.cross(up) * (g.sin() * wide);
                    view.sparks.push((p, p + up * (0.13 * c.bore), if entering { PRESSED } else { [130, 160, 190] }));
                }
            }
        }
        let speed = if moving { c.stroke / time } else { 0.0 };
        table.push(("Air pressure", format!("{:.2} MPa", c.mpa)));
        if sprung {
            table.push(("Push (air less spring)", String::new()));
        } else {
            table.push(("Push out / pull in", format!("{push:.0} / {pull:.0} N")));
        }
        table.push(("Out by", format!("{x:.0} / {:.0} mm", c.stroke)));
        table.push(("Speed", format!("{speed:.0} mm/s")));
        table.push(("Air a cycle", format!("{:.2} L", litres(c))));
        dots.push((PRESSED, "Air pushing in"));
        dots.push((VENTED, "Air let out"));
        if c.stroke / time > 500.0 {
            verdict = Some((1, "Fast: it needs cushions or a shock absorber".to_string()));
        }
    }
    if let Some(k) = &c.spring
        && let Some(sp) = s.doc.assembly.springs.iter().find(|x| x.id == k.id)
    {
        let (a, b) = super::motion_kit::spring_ends(&s.doc, sp);
        let long = a.dist(b);
        let squeezed = (k.free - long).max(0.0);
        let part = squeezed / (k.free - k.solid).max(1e-6);
        let force = squeezed * k.rate;
        let mesh = wire(&sp.coil(a, b, 24), sp.wire);
        let tone = mixed([120, 200, 130], if part > 0.6 { [230, 70, 45] } else { [245, 190, 60] }, (if part > 0.6 { part } else { part / 0.6 }) as f32);
        let colours = vec![tone; mesh.positions.len()];
        view.parts.push(WorkPart { mesh, colours });
        view.coils.push(k.id);
        if c.mpa > 0.0 {
            if let Some(r) = table.iter_mut().find(|r| r.0.starts_with("Push (")) {
                r.1 = format!("{:.0} N", (push - force).max(0.0));
            }
        } else {
            table.push(("Pressed down", format!("{x:.0} / {:.0} mm", c.stroke)));
        }
        table.push(("Spring force", format!("{force:.0} N")));
        table.push(("Spring rate", format!("{:.2} N/mm", k.rate)));
        table.push(("Spring length", format!("{long:.0} mm ({:.0} → {:.0})", k.free, k.solid)));
        table.push(("Squeezed", format!("{:.0} %", part * 100.0)));
        view.spots.push(Spot { at: b, colour: tone, label: "Spring force".into(), value: format!("{force:.0} N") });
        let end = (squeezed + c.stroke - x) / (k.free - k.solid).max(1e-6);
        let worst = if end > 1.0 {
            (2, "The coils touch before the end of the stroke: a longer spring".to_string())
        } else if end > 0.8 {
            (1, "Squeezed over 80 %: it will tire early".to_string())
        } else if c.mpa > 0.0 && push < 1.3 * (k.free - long + c.stroke - x) * k.rate {
            (2, "The spring is too strong for the air".to_string())
        } else {
            (0, "The spring works within its range".to_string())
        };
        if verdict.as_ref().is_none_or(|v| v.0 < worst.0) {
            verdict = Some(worst);
        }
    }
    view.legend = Some(Legend {
        title: if c.mpa > 0.0 { "Air cylinder" } else { "Compression spring" },
        ramp: Vec::new(),
        low: String::new(),
        high: String::new(),
        rows: rows(table),
        verdict,
        dots,
    });
}

/// Air at the room's pressure a cycle uses (L).
fn litres(c: &Cylinder) -> f64 {
    let round = |d: f64| PI / 4.0 * d * d;
    let area = if c.spring.is_some() { round(c.bore) } else { 2.0 * round(c.bore) - round(c.shaft) };
    area * c.stroke * 1e-6 * (c.mpa + 0.1) / 0.1
}

/// The study of steps `steps` on the part, with the numbers `of` gives.
fn job(s: &mut Session, p: &Value, cmd: &str, word: &str, steps: impl Fn(u64, &What) -> Vec<Value>, probe: impl Fn(&Session, u64) -> WorkKind) -> Result<(Value, std::sync::Arc<What>)> {
    let part = part_of(s, p, cmd)?;
    let kind = probe(s, part);
    let what = made(s, part, &kind).map_err(|e| bad(cmd, e))?;
    let name = s.doc.occurrences.iter().find(|o| o.id == part).map_or("", |o| o.name.trim_end_matches(":1")).to_string();
    let r = s.execute("sim.program", &json!({"name": format!("{name} {word}"), "steps": steps(part, &what)}))?;
    Ok((r, what))
}

fn sides(s: &Session, part: u64) -> (Vec3, Vec3) {
    let back = solidcraft_doc::mat_inverse(&joints::occurrence_world(&s.doc, part)).unwrap_or(solidcraft_doc::IDENTITY);
    (apply_vector(&back, Vec3::Z), apply_vector(&back, Vec3::Y))
}

fn merged(mut r: Value, numbers: serde_json::Result<Value>) -> Value {
    if let (Some(o), Ok(Value::Object(d))) = (r.as_object_mut(), numbers) {
        o.extend(d);
    }
    r
}

fn bending(s: &mut Session, p: &Value) -> Result<Value> {
    whole(s, p, |s, p| {
        let cmd = "sim.bending";
        let time = num(p, "time", 4.0, 0.2..=120.0, cmd)?;
        let material = str_(p, "material").unwrap_or("spcc").to_string();
        let steps = |part: u64, w: &What| {
            let What::Bend(b) = w else { return Vec::new() };
            let mut list = vec![json!({"name": "The flat sheet", "wait": 1.0})];
            list.extend((1..=b.bends.len()).map(|n| json!({"name": format!("Bend {n}"), "bend": part, "nth": n, "material": material, "time": time})));
            list.push(json!({"name": "The bent part", "wait": 3.0}));
            list
        };
        let (r, what) = job(s, p, cmd, "bending", steps, |s, part| {
            let (up, back) = sides(s, part);
            WorkKind::Bend { material: material.clone(), nth: 0, up, back }
        })?;
        let What::Bend(b) = &*what else { return Ok(r) };
        Ok(merged(r, Ok(json!({"thickness": b.thickness, "blank": b.blank, "bends": b.bends}))))
    })
}

fn cutting(s: &mut Session, p: &Value) -> Result<Value> {
    whole(s, p, |s, p| {
        let cmd = "sim.cutting";
        let time = num(p, "time", 2.5, 0.2..=120.0, cmd)?;
        let material = str_(p, "material").unwrap_or("spcc").to_string();
        let steps = |part: u64, w: &What| {
            let What::Cut(c) = w else { return Vec::new() };
            let mut list = vec![json!({"name": "The strip is fed in", "wait": 1.0})];
            if c.pierces() {
                list.push(json!({"name": "Pierce the holes", "cut": part, "station": "pierce", "material": material, "time": time}));
            }
            list.push(json!({"name": "Blank the part", "cut": part, "station": "blank", "material": material, "time": time}));
            list.push(json!({"name": "The part and its edges", "wait": 3.0}));
            list
        };
        let (r, what) = job(s, p, cmd, "cutting", steps, |s, part| {
            let (up, back) = sides(s, part);
            WorkKind::Cut { material: material.clone(), station: 0, up, back }
        })?;
        let What::Cut(c) = &*what else { return Ok(r) };
        Ok(merged(r, serde_json::to_value(&c.cut)))
    })
}

fn actuator(s: &mut Session, p: &Value) -> Result<Value> {
    whole(s, p, actuator_steps)
}

/// N/mm of a steel compression spring: wire, middle diameter (mm) and working turns.
fn rate_of(wire: f64, coil: f64, turns: f64) -> f64 {
    78_500.0 * wire.powi(4) / (8.0 * coil.powi(3) * turns)
}

fn actuator_steps(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sim.actuator";
    let o = at(p, cmd)?;
    let kind = str_(p, "kind").unwrap_or("double").to_string();
    let time = num(p, "time", 1.2, 0.1..=60.0, cmd)?;
    let q = |x: f64, y: f64, z: f64| o + Vec3::new(x, y, z);
    if kind == "spring" {
        return spring_steps(s, p, o, time);
    }
    if kind != "double" && kind != "single" {
        return Err(bad(cmd, "`kind` is double, single or spring"));
    }
    let bore = num(p, "bore", 40.0, 10.0..=320.0, cmd)?;
    let shaft = num(p, "rod", 0.4 * bore, 0.15 * bore..=0.7 * bore, cmd)?;
    let stroke = num(p, "stroke", 80.0, 5.0..=2000.0, cmd)?;
    let mpa = num(p, "pressure", 0.5, 0.05..=1.0, cmd)?;
    let sprung = kind == "single";
    let wall = 0.08 * bore + 1.5;
    let (cap, piston) = (0.5 * bore, 0.32 * bore);
    let coil = num(p, "coil", (bore + shaft) / 2.0, 2.0..=bore, cmd)?;
    let thick = num(p, "wire", 0.055 * bore, 0.2..=0.4 * bore, cmd)?;
    let turns = num(p, "turns", (stroke / (0.22 * bore)).clamp(6.0, 60.0).round(), 2.0..=200.0, cmd)?;
    if sprung && (coil + thick > bore || coil - thick < shaft) {
        return Err(bad(cmd, "the spring does not fit between the rod and the bore: change `coil` or `wire`"));
    }
    let solid = (turns + 1.0) * thick;
    let room = if sprung { solid + 0.4 * stroke } else { 0.04 * bore + 1.0 };
    let name = named(s, p, if sprung { "Spring Cylinder" } else { "Cylinder" }, " Barrel", cmd)?;
    let c = |x: &str| format!("{name} {x}");
    // Lying along X, its axis this high over the base.
    let (side, high) = (1.25 * bore + 4.0, 0.85 * bore + 14.0);
    let inside = piston + stroke + room;
    let start = -inside / 2.0;
    let (rear, front) = (start - cap, start + inside + cap);
    let tall = side / 2.0;
    let open = |a: f64, b: f64| Part::block(q(a - 1.0, -side, high - side), q(b + 1.0, 0.0, high + side), STEEL).cut();
    let port = |x: f64| q(x, 0.25 * bore, high + tall + 0.16 * bore);
    let ports = [port(start - 0.35 * cap), port(start + inside + 0.35 * cap)];
    let mut barrel = vec![
        Part::block(q(rear - 25.0, -0.8 * bore, 0.0), q(front + 25.0, 0.8 * bore, 10.0), DARK),
        Part::block(q(rear, -tall, 10.0), q(rear + cap, tall, high + tall), FRAME),
        Part::rod(q(start - 0.35 * cap, 0.25 * bore, high - 0.2 * bore), Vec3::Z, 0.12 * bore, bore, FRAME).cut(),
        Part::rod(q(start - 0.35 * cap, 0.25 * bore, high - 0.2 * bore), Vec3::X, 0.12 * bore, 0.5 * cap, FRAME).cut(),
        open(rear, start),
        Part::block(q(start + inside, -tall, 10.0), q(front, tall, high + tall), FRAME),
        Part::rod(q(start + inside - 1.0, 0.0, high), Vec3::X, shaft + 0.4, cap + 2.0, FRAME).cut(),
        open(start + inside, front),
        Part::rod(q(start, 0.0, high), Vec3::X, bore + 2.0 * wall, inside, STEEL),
        Part::rod(q(start - 1.0, 0.0, high), Vec3::X, bore, inside + 2.0, STEEL).cut(),
        open(start, start + inside),
    ];
    for at in &ports {
        barrel.push(Part::rod(*at - Vec3::Z * (0.16 * bore), Vec3::Z, 0.26 * bore, 0.16 * bore, ORANGE));
        barrel.push(Part::rod(*at - Vec3::Z * (0.3 * bore), Vec3::Z, 0.13 * bore, 0.4 * bore, ORANGE).cut());
    }
    make(s, &c("Barrel"), &barrel)?;
    let reach = inside - piston + cap + 0.35 * bore;
    make(
        s,
        &c("Rod"),
        &[
            Part::rod(q(start, 0.0, high), Vec3::X, bore - 0.4, piston, BLUE),
            Part::rod(q(start + piston * 0.38, 0.0, high), Vec3::X, bore - 0.1, piston * 0.24, DARK),
            Part::rod(q(start + piston, 0.0, high), Vec3::X, shaft, reach, STEEL),
            Part::rod(q(start + piston + reach, 0.0, high), Vec3::X, 0.9 * bore, 0.25 * bore, ORANGE),
        ],
    )?;
    ground(s, &c("Barrel"))?;
    let joint = c("Stroke");
    slider(s, &joint, &c("Barrel"), &c("Rod"), q(start, 0.0, high), Vec3::X, stroke)?;
    let mut spring = Value::Null;
    let mut out = json!({"name": name, "joint": joint, "barrel": c("Barrel"), "rod": c("Rod")});
    let area = |d: f64| PI / 4.0 * d * d;
    if sprung {
        let rate = rate_of(thick, coil, turns);
        // Already pressed a little at home, so the rod comes all the way back.
        let free = stroke + room + (0.12 * mpa * area(bore) / rate).min(0.35 * stroke);
        let r = s.execute(
            "motion.spring",
            &json!({"from": [q(start + inside, 0.0, high).x, o.y, o.z + high], "to": [q(start + piston, 0.0, high).x, o.y, o.z + high], "from_body": format!("{} 1", c("Barrel")),
                "to_body": format!("{} 1", c("Rod")), "radius": coil / 2.0, "wire": thick, "turns": turns, "name": c("Spring")}),
        )?;
        spring = json!({"id": r["spring"], "rate": rate, "free": free, "solid": solid});
        out["rate"] = json!(rate);
        out["spring_force"] = json!(rate * (free - room));
        out["squeezed"] = json!(100.0 * (free - room) / (free - solid).max(1e-6));
    }
    let xyz = |p: Vec3| json!([p.x, p.y, p.z]);
    let cylinder = json!({"rod": c("Rod"), "at": xyz(q(start, 0.0, high)), "axis": xyz(Vec3::X), "bore": bore, "shaft": shaft, "piston": piston, "stroke": stroke,
        "room": room, "ports": [xyz(ports[0]), xyz(ports[1])], "mpa": mpa, "spring": spring});
    if let Ok(k) = serde_json::from_value::<Cylinder>(with_rod(&cylinder, 0)) {
        out["push"] = json!(mpa * area(bore));
        out["pull"] = if sprung { out["spring_force"].clone() } else { json!(mpa * (area(bore) - area(shaft))) };
        out["air"] = json!(litres(&k));
    }
    let stroke_of = |to: f64, way: bool| json!([{"move": joint, "to": to, "time": time}, {"air": c("Barrel"), "cylinder": cylinder, "out": way, "time": time}]);
    let steps = json!([
        {"name": "At rest", "wait": 0.8},
        {"name": "Air in behind the piston: the rod goes out", "together": stroke_of(stroke, true)},
        {"name": "Held out by the air", "wait": 0.8},
        {"name": if sprung { "Air let out: the spring pushes the rod back" } else { "Air in at the front: the rod comes back" }, "together": stroke_of(0.0, false)},
        {"name": "Back home", "wait": 0.8},
    ]);
    let r = s.execute("sim.program", &json!({"name": format!("{name} cycle"), "steps": steps}))?;
    out["study"] = r["study"].clone();
    out["seconds"] = r["seconds"].clone();
    Ok(out)
}

fn with_rod(c: &Value, id: u64) -> Value {
    let mut c = c.clone();
    c["rod"] = json!(id);
    c
}

/// A compression spring on its guide pin, pressed by a plate.
fn spring_steps(s: &mut Session, p: &Value, o: Vec3, time: f64) -> Result<Value> {
    let cmd = "sim.actuator";
    let q = |x: f64, y: f64, z: f64| o + Vec3::new(x, y, z);
    let thick = num(p, "wire", 4.0, 0.2..=60.0, cmd)?;
    let coil = num(p, "coil", 8.0 * thick, 3.0 * thick..=30.0 * thick, cmd)?;
    let turns = num(p, "turns", 8.0, 2.0..=200.0, cmd)?;
    let rate = rate_of(thick, coil, turns);
    let solid = (turns + 1.0) * thick;
    // Wound with room between its coils for the stroke and a quarter more.
    let stroke = num(p, "stroke", (0.35 * coil * turns).min(80.0), 0.5..=2000.0, cmd)?;
    let first = 0.08 * stroke;
    let free = solid + (stroke + first) * 1.35;
    let long = free - first;
    let name = named(s, p, "Spring", " Base", cmd)?;
    let c = |x: &str| format!("{name} {x}");
    let (wide, guide) = (coil + thick, (coil - thick) * 0.82);
    let base = 0.4 * wide + 6.0;
    let plate = 0.3 * wide + 4.0;
    make(
        s,
        &c("Base"),
        &[
            Part::block(q(-1.3 * wide, -0.9 * wide, 0.0), q(1.3 * wide, 0.9 * wide, base), FRAME),
            Part::rod(q(0.0, 0.0, base), Vec3::Z, guide, solid.min(long - stroke) * 0.95, STEEL),
            Part::rod(q(-1.05 * wide, 0.0, base), Vec3::Z, 0.22 * wide, long + 2.2 * plate, STEEL),
            Part::rod(q(1.05 * wide, 0.0, base), Vec3::Z, 0.22 * wide, long + 2.2 * plate, STEEL),
        ],
    )?;
    make(
        s,
        &c("Plate"),
        &[
            Part::block(q(-1.3 * wide, -0.8 * wide, base + long), q(1.3 * wide, 0.8 * wide, base + long + plate), BLUE),
            Part::rod(q(-1.05 * wide, 0.0, base + long - 1.0), Vec3::Z, 0.23 * wide, plate + 2.0, BLUE).cut(),
            Part::rod(q(1.05 * wide, 0.0, base + long - 1.0), Vec3::Z, 0.23 * wide, plate + 2.0, BLUE).cut(),
            Part::rod(q(0.0, 0.0, base + long + plate), Vec3::Z, 0.7 * wide, 1.5 * plate, ORANGE),
        ],
    )?;
    ground(s, &c("Base"))?;
    let joint = c("Press");
    slider(s, &joint, &c("Base"), &c("Plate"), q(0.0, 0.0, base + long), -Vec3::Z, stroke)?;
    let r = s.execute(
        "motion.spring",
        &json!({"from": [o.x, o.y, o.z + base + thick / 2.0], "to": [o.x, o.y, o.z + base + long - thick / 2.0], "from_body": format!("{} 1", c("Base")), "to_body": format!("{} 1", c("Plate")),
            "radius": coil / 2.0, "wire": thick, "turns": turns, "name": c("Coil")}),
    )?;
    let xyz = |p: Vec3| json!([p.x, p.y, p.z]);
    let top = q(0.0, 0.0, base + long);
    // Its line runs between the middles of the end coils, half a wire in at each end.
    let cylinder = json!({"rod": c("Plate"), "at": xyz(top), "axis": xyz(-Vec3::Z), "bore": 0, "shaft": 0, "piston": 0, "stroke": stroke, "room": 0,
        "ports": [xyz(top), xyz(top)], "mpa": 0, "spring": {"id": r["spring"], "rate": rate, "free": free - thick, "solid": solid - thick}});
    let press = |to: f64, down: bool| json!([{"move": joint, "to": to, "time": time}, {"air": c("Base"), "cylinder": cylinder, "out": down, "time": time}]);
    let steps = json!([
        {"name": "The spring at rest", "wait": 0.8},
        {"name": "Pressed: the coils come together, the force grows", "together": press(stroke, true)},
        {"name": "Held down", "wait": 1.0},
        {"name": "Let go: it pushes back", "together": press(0.0, false)},
        {"name": "Back at rest", "wait": 0.8},
    ]);
    let r = s.execute("sim.program", &json!({"name": format!("{name} press"), "steps": steps}))?;
    let force = rate * (first + stroke);
    Ok(json!({"name": name, "joint": joint, "study": r["study"], "seconds": r["seconds"], "rate": rate, "spring_force": force,
        "squeezed": 100.0 * (first + stroke) / (free - solid)}))
}

/// The examples `bend`, `cut`, `cylinder` and `spring`.
pub(super) fn example(s: &mut Session, kind: &str) -> Result<Value> {
    if kind == "cylinder" || kind == "spring" {
        return actuator_steps(s, &json!({"kind": if kind == "spring" { "spring" } else { "double" }}));
    }
    s.execute("component.activate", &json!({"component": "root"}))?;
    s.execute("component.create", &json!({"name": if kind == "bend" { "Bracket" } else { "Plate" }}))?;
    let body = if kind == "bend" { "Bracket" } else { "Plate" };
    let steel = |s: &mut Session| s.execute("appearance.assign", &json!({"bodies": [body], "color": "#b9c4d0"}));
    if kind == "bend" {
        // A hat: two feet, two walls, a top; 2 thick, bent at radius 2.
        let (t, r, w) = (2.0, 2.0, 90.0);
        let (foot, wall, top) = (32.0, 40.0, 100.0);
        // Its middle line, corner by corner (y, z).
        let line: [[f64; 2]; 6] = [[-foot - top / 2.0, 0.0], [-top / 2.0, 0.0], [-top / 2.0, wall], [top / 2.0, wall], [top / 2.0, 0.0], [top / 2.0 + foot, 0.0]];
        let b = |a: [f64; 3], c: [f64; 3], op: &str| json!({"corner": a, "length": c[0] - a[0], "width": c[1] - a[1], "height": c[2] - a[2], "body_name": body, "operation": op, "targets": [body]});
        let h = t / 2.0;
        for (i, x) in line.windows(2).enumerate() {
            let (y0, y1) = (x[0][0].min(x[1][0]) - if i == 0 { 0.0 } else { h }, x[0][0].max(x[1][0]) + if i == 4 { 0.0 } else { h });
            let (z0, z1) = (x[0][1].min(x[1][1]) - h, x[0][1].max(x[1][1]) + h);
            let mut q = b([-w / 2.0, y0, z0], [w / 2.0, y1, z1], if i == 0 { "new" } else { "join" });
            if i == 0 {
                q["targets"] = Value::Null;
            }
            s.execute("solid.box", &q)?;
        }
        // Rounded inside and out at every corner.
        for (radius, side) in [(r, 1.0), (r + t, -1.0)] {
            let mut edges = Vec::new();
            for (i, turn) in [(1, [-1.0, 1.0]), (2, [1.0, -1.0]), (3, [-1.0, -1.0]), (4, [1.0, 1.0])] {
                let c: [f64; 2] = line[i];
                edges.push(json!([0.0, c[0] + side * turn[0] * h, c[1] + side * turn[1] * h]));
            }
            s.execute("solid.fillet", &json!({"body": body, "edges": edges, "radius": radius}))?;
        }
        for x in [-28.0, 28.0] {
            for y in [-1.0, 1.0] {
                let at = [x, y * (top / 2.0 + 0.6 * foot), -h - 1.0];
                s.execute("solid.cylinder", &json!({"base": at, "axis": [0, 0, 1], "diameter": 9, "height": t + 2.0, "operation": "cut", "targets": [body]}))?;
            }
        }
        s.execute("solid.cylinder", &json!({"base": [0, 0, wall - h - 1.0], "axis": [0, 0, 1], "diameter": 30, "height": t + 2.0, "operation": "cut", "targets": [body]}))?;
    } else {
        s.execute("solid.box", &json!({"corner": [-60, -40, 0], "length": 120, "width": 80, "height": 2, "operation": "new", "body_name": body}))?;
        s.execute("solid.fillet", &json!({"body": body, "edges": [[-60, -40, 1], [60, -40, 1], [-60, 40, 1], [60, 40, 1]], "radius": 14}))?;
        for (x, y, d) in [(0.0, 0.0, 34.0), (-42.0, -22.0, 9.0), (42.0, -22.0, 9.0), (-42.0, 22.0, 9.0), (42.0, 22.0, 9.0)] {
            s.execute("solid.cylinder", &json!({"base": [x, y, -1], "axis": [0, 0, 1], "diameter": d, "height": 4, "operation": "cut", "targets": [body]}))?;
        }
    }
    steel(s)?;
    s.execute("component.activate", &json!({"component": "root"}))?;
    s.execute(if kind == "bend" { "sim.bending" } else { "sim.cutting" }, &json!({"component": body}))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(s: &mut Session, id: &str, p: Value) -> Value {
        s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"))
    }

    fn views(s: &Session, study: &Value, step: f64) -> (std::sync::Arc<WorkView>, Session) {
        let mut t = s.scratch();
        run(&mut t, "motion.play", json!({"study": study, "step": step}));
        (t.work_view.clone().unwrap(), t)
    }

    /// The hat bracket is unfolded, bent four times and ends as itself.
    #[test]
    fn a_bracket_is_bent_from_its_blank() {
        let mut s = Session::default();
        let r = run(&mut s, "sim.example", json!({"kind": "bend"}));
        assert_eq!(r["bends"].as_array().unwrap().len(), 4, "{r}");
        assert!((r["thickness"].as_f64().unwrap() - 2.0).abs() < 1e-3);
        for b in r["bends"].as_array().unwrap() {
            assert!((b["angle"].as_f64().unwrap() - 90.0).abs() < 0.1 && b["over"].as_f64().unwrap() > 90.0, "{b}");
            assert!(b["risk"].as_u64().unwrap() < 2, "{b}");
        }
        let (flat, t) = views(&s, &r["study"], 0.0);
        assert_eq!(flat.parts.len(), 3);
        assert_eq!(t.visibility.hidden_occurrences.len(), 1);
        let b = flat.parts[0].mesh.bounds();
        assert!((b.max.z - b.min.z - 2.0).abs() < 0.05, "{b:?}");
        let (end, _) = views(&s, &r["study"], r["steps"].as_f64().unwrap());
        assert_eq!(end.parts[0].mesh.triangles.len(), flat.parts[0].mesh.triangles.len());
        let b = end.parts[0].mesh.bounds();
        assert!((b.max.z - 41.0).abs() < 1e-3 && (b.max.y - 82.0).abs() < 1e-3, "{b:?}");
        assert_eq!(end.legend.as_ref().unwrap().rows.len(), 7);
        // Undone and saved like any other study.
        let text = serde_json::to_string(&s.doc.assembly.studies).unwrap();
        assert_eq!(serde_json::from_str::<Vec<solidcraft_doc::motion::MotionStudy>>(&text).unwrap(), s.doc.assembly.studies);
    }

    /// Sheet Metal's own tray, four walls with notched corners, is bent like any other.
    #[test]
    fn a_sheet_metal_tray_is_bent() {
        let mut s = Session::default();
        run(&mut s, "sheet.manage_rules", json!({"name": "Two", "thickness": "2 mm", "k_factor": "0.44", "bend_radius": "2 mm", "active": true}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [140, 80]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "sheet.flange", json!({"sketch": "Base"}));
        run(&mut s, "sheet.flange", json!({"edges": [[70, 0, 2], [140, 40, 2], [70, 80, 2], [0, 40, 2]], "height": 25}));
        let r = run(&mut s, "sim.bending", json!({"body": "Body1"}));
        assert_eq!(r["bends"].as_array().unwrap().len(), 4, "{r}");
        // The blade for the last two goes in between the walls already up.
        assert!(r["bends"].as_array().unwrap().iter().all(|b| b["risk"] == 0), "{r}");
    }

    /// A part that is not bent sheet is refused with a
    /// reason, nothing left behind.
    #[test]
    fn a_plate_is_not_bent_and_a_block_not_cut() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 60, "width": 40, "height": 30, "body_name": "Block"}));
        let before = serde_json::to_string(&*s.doc).unwrap();
        let e = s.execute("sim.bending", &json!({"body": "Block"})).unwrap_err().to_string();
        assert!(e.contains("bend") || e.contains("sheet"), "{e}");
        let e = s.execute("sim.cutting", &json!({"body": "Block"})).unwrap_err().to_string();
        assert!(e.contains("not a flat sheet"), "{e}");
        for p in [json!({"kind": "magnet"}), json!({"bore": -4}), json!({"stroke": 1e9}), json!({"kind": "single", "wire": 15}), json!({"kind": "spring", "wire": 0})] {
            assert!(s.execute("sim.actuator", &p).is_err(), "{p}");
        }
        assert_eq!(serde_json::to_string(&*s.doc).unwrap(), before);
    }

    /// The plate's holes fall as slugs, then the part drops out of the strip.
    #[test]
    fn a_plate_is_cut_from_its_strip() {
        let mut s = Session::default();
        let r = run(&mut s, "sim.example", json!({"kind": "cut"}));
        assert_eq!(r["holes"], 5, "{r}");
        let long = PI * (34.0 + 4.0 * 9.0);
        assert!((r["pierce_length"].as_f64().unwrap() / long - 1.0).abs() < 0.01 && r["risk"] == 0, "{r}");
        let marks: Vec<(f64, f64)> = r["marks"].as_array().unwrap().iter().map(|m| (m["from"].as_f64().unwrap() * 20.0, m["to"].as_f64().unwrap() * 20.0)).collect();
        // Strip, slugs, punches, die and stripper; later the part as well.
        let (a, _) = views(&s, &r["study"], marks[1].0 + 0.6 * (marks[1].1 - marks[1].0));
        assert_eq!(a.parts.len(), 5);
        let (end, _) = views(&s, &r["study"], r["steps"].as_f64().unwrap());
        assert_eq!(end.parts.len(), 1);
        let b = end.parts[0].mesh.bounds();
        assert!(b.min.z.abs() < 1e-6 && (b.max.x - 60.0).abs() < 1e-3, "{b:?}");
    }

    /// The air follows the piston, and the spring shortens by the stroke and pushes harder.
    #[test]
    fn a_cylinder_fills_and_its_spring_is_squeezed() {
        let mut s = Session::default();
        let r = run(&mut s, "sim.actuator", json!({"kind": "double"}));
        assert!((r["push"].as_f64().unwrap() - 0.5 * PI * 400.0).abs() < 0.1, "{r}");
        assert!(r["pull"].as_f64().unwrap() < r["push"].as_f64().unwrap());
        let long = |v: &WorkView, i: usize| {
            let b = v.parts[i].mesh.bounds();
            b.max.x - b.min.x
        };
        let (home, _) = views(&s, &r["study"], 0.0);
        let (half, _) = views(&s, &r["study"], (0.8 + 0.6) * 20.0);
        let (out, _) = views(&s, &r["study"], (0.8 + 1.2 + 0.4) * 20.0);
        assert!((long(&out, 0) - long(&home, 0) - 80.0).abs() < 0.5 && (long(&home, 1) - long(&out, 1) - 80.0).abs() < 0.5);
        assert!(!half.sparks.is_empty() && out.sparks.is_empty() && half.legend.is_some());
        assert!(run(&mut s, "sim.report", json!({"study": r["study"]}))["clear"].as_bool().unwrap());
        for kind in ["single", "spring"] {
            let mut s = Session::default();
            let r = run(&mut s, "sim.actuator", json!({"kind": kind}));
            assert!(r["squeezed"].as_f64().unwrap() < 85.0, "{r}");
            let force = |step: f64| -> f64 {
                let (v, _) = views(&s, &r["study"], step);
                assert!(v.legend.as_ref().unwrap().verdict.as_ref().unwrap().0 < 2, "{:?}", v.legend);
                v.spots[0].value.trim_end_matches(" N").parse().unwrap()
            };
            let (a, b) = (force(0.0), force((0.8 + 1.2 + 0.4) * 20.0));
            assert!(b > 2.0 * a && (b - r["spring_force"].as_f64().unwrap()).abs() < 1.0, "{kind}: {a} {b} {r}");
            assert!(run(&mut s, "sim.report", json!({"study": r["study"]}))["clear"].as_bool().unwrap(), "{kind}");
        }
    }
}
