//! What a study shows happening to a part itself (owner: "I want to see the steel being drawn, the
//! plastic flowing"): a sheet formed by its press, a mold filling. The shapes and numbers come
//! from [`solidcraft_doc::sheet_forming`]; here they are put where the part is, coloured, and
//! given a legend, for the viewport, the video and the pictures alike.

use std::sync::Arc;

use serde_json::{Value, json};
use solidcraft_doc::motion::{MotionStudy, Work, WorkKind};
use solidcraft_doc::sheet_bending::Bending;
use solidcraft_doc::sheet_cutting::Cutting;
use solidcraft_doc::sheet_forming::{Filling, Forming, Shown};
use solidcraft_doc::{Mat, apply_point, apply_vector, joints, mat_inverse, mold};
use solidcraft_geom::{Aabb3, Mesh, Vec3};

use super::CommandSpec;
use super::sim_kit::{num, whole};
use crate::params::{bad, str_};
use crate::{Result, Session};

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new("sim.forming", "Sheet Forming", forming).at("SOLID", "SIM").icon("sim_forming").params(
        "body? (name) or component?: the finished sheet part; punch?: [x,y,z] or X|-X|Y|-Y|Z|-Z (the way the punch goes, default found from the \
         part); tools?: bool (default true: with a punch, die and blank holder made from the part's shape, cut in half); material?: spcc|sphc|secc|spfh590|sus304|sus430|al1100|al5052|brass|copper (default spcc); time?: s (default 3). Makes a simulation \
         of the flat blank being drawn into the part, coloured by how much it thins (an estimate, not a finite element forming analysis). → study, \
         thickness, depth, blank: [mm, mm], ratio, ratio_limit, thinning (%), thinning_at, thinning_limit, force (kN), risk: 0|1|2",
    ),
    CommandSpec::new("sim.filling", "Plastic Filling", filling).at("SOLID", "SIM").icon("sim_filling").params(
        "body? (name) or component?: the molded part; gate?: [x,y,z] (default the best place); material?: see mold.materials (default pp); time?: s \
         shown (default 5). Makes a simulation of the plastic filling the part from its gate, with weld lines and air traps (an estimate, not a \
         mold-filling analysis). → study, fill_time (s), pressure (MPa), flow_length, volume (cm³), gate, welds, air, last",
    ),
];

/// A forming or filling worked out for a part's meshes.
#[derive(Clone)]
pub struct Made {
    meshes: Vec<Arc<Mesh>>,
    kind: WorkKind,
    what: std::result::Result<Arc<What>, String>,
}

pub enum What {
    Form(Forming),
    Fill(Filling),
    Bend(Bending),
    Cut(Cutting),
}

/// Most of them kept.
const KEPT: usize = 12;

/// A part as it is at the step shown, in the world.
pub struct WorkPart {
    pub mesh: Mesh,
    /// Per corner.
    pub colours: Vec<[u8; 3]>,
}

impl WorkPart {
    /// For a renderer that colours whole faces: triangles of about one colour made one face.
    pub fn by_colour(&self) -> (Mesh, Vec<(u32, crate::render::Rgb)>) {
        let mut mesh = self.mesh.clone();
        let mut colours: Vec<(u32, crate::render::Rgb)> = Vec::new();
        let mut known = std::collections::HashMap::new();
        mesh.tri_face = mesh
            .triangles
            .iter()
            .map(|t| {
                let c = t.map(|i| self.colours.get(i as usize).copied().unwrap_or([200; 3]));
                let mid = [0, 1, 2].map(|k| ((c.iter().map(|x| u32::from(x[k])).sum::<u32>() / 3) as u8) & 0xF8 | 4);
                *known.entry(mid).or_insert_with(|| {
                    let f = colours.len() as u32;
                    colours.push((f, crate::render::Rgb(mid[0], mid[1], mid[2])));
                    f
                })
            })
            .collect();
        (mesh, colours)
    }
}

/// A place worth pointing at.
#[derive(Clone, Debug)]
pub struct Spot {
    pub at: Vec3,
    pub colour: [u8; 3],
    /// What it is (English, translated where shown) and its number; empty: only a dot.
    pub label: String,
    pub value: String,
}

/// What the colours mean, and the numbers of the moment.
#[derive(Clone, Debug, Default)]
pub struct Legend {
    pub title: &'static str,
    /// From the low end to the high end.
    pub ramp: Vec<[u8; 3]>,
    pub low: String,
    pub high: String,
    pub rows: Vec<(String, String)>,
    /// 0 good, 1 near a limit, 2 past it; and what to say.
    pub verdict: Option<(u8, String)>,
    /// Dots of the picture explained.
    pub dots: Vec<([u8; 3], &'static str)>,
}

#[derive(Default)]
pub struct WorkView {
    pub parts: Vec<WorkPart>,
    /// Bodies seen through, and how solid they are left.
    pub glass: Vec<(String, f32)>,
    pub spots: Vec<Spot>,
    /// A sheet or a melt is shown on its way to its shape.
    pub reshaping: bool,
    /// Sparks flying: each a short line.
    pub sparks: Vec<(Vec3, Vec3, [u8; 3])>,
    /// The steel in a cut, drawn thick: each a piece of line.
    pub seams: Vec<(Vec3, Vec3, [u8; 3])>,
    /// The springs already among the parts, wire and all.
    pub coils: Vec<u64>,
    /// Arcs burning: where.
    pub arcs: Vec<Vec3>,
    pub legend: Option<Legend>,
}

impl WorkView {
    pub fn opacity(&self, body: &str) -> f32 {
        self.glass.iter().find(|g| g.0 == body).map_or(1.0, |g| g.1)
    }
}

/// Blue, cyan, green, yellow, red.
pub fn ramp(t: f32) -> [u8; 3] {
    let stops = [[40.0, 70.0, 220.0], [40.0, 200.0, 220.0], [70.0, 200.0, 80.0], [240.0, 210.0, 40.0], [225.0, 50.0, 40.0f32]];
    let t = if t.is_finite() { t.clamp(0.0, 1.0) * 4.0 } else { 0.0 };
    let i = (t as usize).min(3);
    let f = t - i as f32;
    [0, 1, 2].map(|k| (stops[i][k] + (stops[i + 1][k] - stops[i][k]) * f) as u8)
}

/// Where a change of thickness is on the ramp: as it was in the middle, at its limit red.
fn thinned(v: f32, limit: f32) -> f32 {
    if v < 0.0 { 0.5 - 0.5 * v / limit.max(1e-3) } else { 0.5 - 0.5 * v / 0.2 }
}

pub(super) fn mixed(a: [u8; 3], b: [u8; 3], f: f32) -> [u8; 3] {
    [0, 1, 2].map(|k| (f32::from(a[k]) + (f32::from(b[k]) - f32::from(a[k])) * f.clamp(0.0, 1.0)) as u8)
}

fn meshes(s: &Session, part: u64) -> Vec<Arc<Mesh>> {
    let Some(comp) = s.doc.occurrences.iter().find(|o| o.id == part).map(|o| o.component) else { return Vec::new() };
    s.model.state().bodies.iter().filter(|b| s.doc.model_body_component(b) == comp).map(|b| b.mesh()).collect()
}

/// The work on a part, worked out once and kept.
pub fn made(s: &Session, part: u64, kind: &WorkKind) -> std::result::Result<Arc<What>, String> {
    let meshes = meshes(s, part);
    // How far one step draws changes nothing of the draw itself.
    let kind = match kind.clone() {
        WorkKind::Form { way, material, .. } => WorkKind::Form { way, material, start: 0.0, depth: 1.0, tools: false },
        WorkKind::Bend { material, up, back, .. } => WorkKind::Bend { material, nth: 0, up, back },
        WorkKind::Cut { material, up, back, .. } => WorkKind::Cut { material, station: 0, up, back },
        k => k,
    };
    let same = |m: &Made| m.kind == kind && m.meshes.len() == meshes.len() && m.meshes.iter().zip(&meshes).all(|(a, b)| Arc::ptr_eq(a, b));
    if let Some(m) = s.work_cache.lock().ok().and_then(|c| c.iter().find(|m| same(m)).cloned()) {
        return m.what;
    }
    let mut whole = Mesh::default();
    for m in &meshes {
        let (at, face) = (whole.positions.len() as u32, whole.tri_face.iter().max().map_or(0, |f| f + 1));
        whole.positions.extend(&m.positions);
        whole.normals.extend(&m.normals);
        whole.triangles.extend(m.triangles.iter().map(|t| t.map(|i| i + at)));
        whole.tri_face.extend((0..m.triangles.len()).map(|i| m.tri_face.get(i).copied().unwrap_or(0) + face));
    }
    let what = if whole.triangles.is_empty() {
        Err("the part has no solid of its own".to_string())
    } else {
        match &kind {
            WorkKind::Form { way, material, .. } => mold::sheet_material(material)
                .ok_or_else(|| format!("unknown sheet material `{material}`"))
                .and_then(|m| Forming::new(&whole, *way, m))
                .map(What::Form),
            WorkKind::Bend { material, .. } => mold::sheet_material(material)
                .ok_or_else(|| format!("unknown sheet material `{material}`"))
                .and_then(|m| Bending::new(&whole, m))
                .map(What::Bend),
            WorkKind::Cut { material, up, back, .. } => mold::sheet_material(material)
                .ok_or_else(|| format!("unknown sheet material `{material}`"))
                .and_then(|m| Cutting::new(&whole, *up, *back, m))
                .map(What::Cut),
            WorkKind::Weld { .. } | WorkKind::Check { .. } | WorkKind::Air { .. } => Err("nothing to work out".to_string()),
            WorkKind::Fill { gate, material } => mold::mold_material(material)
                .ok_or_else(|| format!("unknown material `{material}` (see mold.materials)"))
                .and_then(|m| Filling::new(&whole, *gate, m))
                .map(What::Fill),
        }
        .map(Arc::new)
    };
    if let Ok(mut c) = s.work_cache.lock() {
        if c.len() >= KEPT {
            c.remove(0);
        }
        c.push(Made { meshes, kind, what: what.clone() });
    }
    what
}

const WELD: [u8; 3] = [190, 60, 230];
const AIR: [u8; 3] = [255, 70, 50];
const GATE: [u8; 3] = [255, 255, 255];
const LAST: [u8; 3] = [255, 170, 30];

/// Seconds the punch rests at the bottom, and takes to come and go.
const HOLD: f64 = 0.4;
const AWAY: f64 = 1.0;

/// The side a die set is cut open at: the front, or for a punch that goes front to back the right.
fn front_of(way: Vec3) -> Vec3 {
    if way.y.abs() > 0.8 { Vec3::X } else { -Vec3::Y }
}

/// Shows the parts study `m` works on as they are at `step` (its joints and carried parts already
/// there): their finished bodies are hidden while something else stands for them.
pub fn show(s: &mut Session, m: &MotionStudy, step: f64) {
    if m.works.is_empty() {
        s.work_view = None;
        return;
    }
    let rate = if m.rate > 0.0 { m.rate } else { 24.0 };
    let mut view = WorkView::default();
    let mut parts: Vec<u64> = m.works.iter().filter(|w| w.kind.reshapes()).map(|w| w.part).collect();
    parts.sort_unstable();
    parts.dedup();
    let mut hide = Vec::new();
    for part in parts {
        if !super::motion::sim::is_shown(m, part, step) {
            continue;
        }
        let mine: Vec<&Work> = m.works.iter().filter(|w| w.kind.reshapes() && w.part == part).collect();
        // The work begun last, else the one to come.
        let Some(w) = mine.iter().rev().find(|w| w.from <= step).or(mine.first()) else { continue };
        let Ok(what) = made(s, part, &w.kind) else { continue };
        let pose = joints::occurrence_world(&s.doc, part);
        let done = ((step - w.from) / (w.to - w.from).max(1e-9)).clamp(0.0, 1.0);
        // Seconds since it ended.
        let since = ((step - w.to) / rate).max(0.0) as f32;
        let own = own_colour(s, part);
        let mut box_ = Aabb3::EMPTY;
        match (&*what, &w.kind) {
            (What::Form(f), WorkKind::Form { start, depth, tools, .. }) => {
                let p = start + (depth - start) * done;
                let limit = f.draw.thinning_limit as f32 / 100.0;
                // With its die set, all of it is cut in half until the punch is up again.
                let t = (step - w.from) / rate;
                let set = *tools && f64::from(since) < HOLD + AWAY + 0.2;
                let front = apply_vector(&mat_inverse(&pose).unwrap_or(pose), front_of(apply_vector(&pose, f.way())));
                let (shown, line) = if set { f.cut(p, front) } else { (f.at(p), Vec::new()) };
                let sheet = view.parts.len();
                let most = shown.values.iter().enumerate().min_by(|a, b| a.1.total_cmp(b.1)).map(|(i, v)| (i, *v));
                let on = ((p * 8.0) as f32).min(1.0);
                let colours: Vec<[u8; 3]> = shown.values.iter().map(|v| mixed(own, ramp(thinned(*v, limit)), on)).collect();
                box_ = place(&mut view, shown, colours, &pose);
                hide.push(part);
                if set {
                    let d = &f.draw;
                    let lift = d.depth + 14.0 * d.thickness;
                    let gone = if t < 0.0 { (-t / AWAY).min(1.0) } else { ((f64::from(since) - HOLD) / AWAY).clamp(0.0, 1.0) };
                    let gone = gone * gone * (3.0 - 2.0 * gone);
                    let made = f.tools(d.depth * (1.0 - p) + lift * gone, 0.4 * lift * gone, Some(front));
                    view.seams.extend(line.iter().map(|(a, b, v)| (apply_point(&pose, *a), apply_point(&pose, *b), mixed([90, 100, 112], ramp(thinned(*v, limit)), on))));
                    // Outside and, paler, where it is cut.
                    for (s, c, inner) in [
                        (made.punch, [236, 140, 44], [255, 222, 180]),
                        (made.die, [150, 160, 172], [222, 228, 235]),
                        (made.holder, [58, 120, 190], [186, 212, 240]),
                    ] {
                        let colours = s.values.iter().map(|v| if *v > 0.5 { inner } else { c }).collect();
                        place(&mut view, s, colours, &pose);
                    }
                }
                // Until the part is taken away.
                let gone = m.carries.iter().any(|c| c.part == part && c.from >= w.to - 1e-6 && step > c.from && since > 1.5);
                if step >= w.from && !gone {
                    let thinnest = most.map_or(0.0, |x| f64::from(-x.1) * 100.0).max(0.0);
                    let d = &f.draw;
                    if let Some(at) = most.and_then(|x| view.parts.get(sheet)?.mesh.positions.get(x.0).copied()).filter(|_| p > 0.3) {
                        let colour = [[70, 200, 90], [240, 190, 40], [230, 50, 40]][usize::from((thinnest / d.thinning_limit * 2.0 - 0.7).clamp(0.0, 2.0) as u8)];
                        let label = if d.risk >= 2 && thinnest >= d.thinning * 0.99 { "It may crack here" } else { "Thinnest here" };
                        view.spots.push(Spot { at, colour, label: label.into(), value: format!("-{thinnest:.0} %") });
                    }
                    view.legend = Some(Legend {
                        title: "Change of thickness",
                        ramp: (0..=8).map(|i| ramp(i as f32 / 8.0)).collect(),
                        low: "+20 %".into(),
                        high: format!("-{:.0} %", d.thinning_limit),
                        rows: rows(vec![
                            ("Drawn", format!("{:.1} / {:.1} mm", d.depth * p, d.depth)),
                            ("Flat blank", format!("{:.0} × {:.0} × {:.1} mm", d.blank[0], d.blank[1], d.thickness)),
                            ("Draw ratio", format!("{:.2} (≤ {:.2})", d.ratio, d.ratio_limit)),
                            ("Thins by", format!("{thinnest:.0} % (≤ {:.0} %)", d.thinning_limit)),
                            ("Punch force", format!("{:.0} kN", d.force)),
                        ]),
                        verdict: Some((
                            d.risk,
                            ["Draws well (estimate)", "Close to its limit (estimate)", "Likely to crack: more draws or bigger radii (estimate)"]
                                [usize::from(d.risk.min(2))]
                            .into(),
                        )),
                        dots: Vec::new(),
                    });
                }
            }
            (What::Fill(f), WorkKind::Fill { .. }) => {
                if step < w.from {
                    // Not there yet.
                    hide.push(part);
                    continue;
                }
                // Taken out of its mold it is the part's own colour again; one nobody takes stays
                // as it filled, to be looked at.
                let taken = m.carries.iter().any(|c| c.part == part && c.from >= w.to - 1e-6);
                let cool = if taken { ((since - 0.4) / 1.0).clamp(0.0, 1.0) } else { 0.0 };
                if cool < 1.0 {
                    let shown = f.at(done);
                    let front = done as f32;
                    let colours = shown
                        .values
                        .iter()
                        .map(|v| {
                            // The front itself glows.
                            let c = ramp(*v);
                            let c = if done < 1.0 && front - v < 0.025 { mixed(c, [255, 255, 255], 0.55) } else { c };
                            mixed(c, own, cool)
                        })
                        .collect();
                    box_ = place(&mut view, shown, colours, &pose);
                    hide.push(part);
                    let n = &f.numbers;
                    let now = |list: &[([f64; 3], f32)]| -> Vec<Vec3> {
                        list.iter().filter(|x| f64::from(x.1) <= done).map(|x| apply_point(&pose, Vec3::new(x.0[0], x.0[1], x.0[2]))).collect()
                    };
                    // One dot for a run of them close together.
                    let apart = (box_.max - box_.min).len() * 0.05;
                    let thin = |list: Vec<Vec3>| {
                        list.into_iter().fold(Vec::<Vec3>::new(), |mut a, p| {
                            if a.iter().all(|q| q.dist(p) > apart) {
                                a.push(p);
                            }
                            a
                        })
                    };
                    let (welds, air) = (thin(now(&n.welds)), thin(now(&n.air)));
                    let dot = |at: &Vec3, colour| Spot { at: *at, colour, label: String::new(), value: String::new() };
                    let at = |p: [f64; 3]| apply_point(&pose, Vec3::new(p[0], p[1], p[2]));
                    view.spots.push(Spot { at: at(n.gate), colour: GATE, label: "Gate".into(), value: String::new() });
                    view.spots.extend(welds.iter().take(60).map(|p| dot(p, WELD)));
                    view.spots.extend(air.iter().take(30).map(|p| dot(p, AIR)));
                    if done >= 1.0 {
                        view.spots.push(Spot { at: at(n.last), colour: LAST, label: "Fills last".into(), value: String::new() });
                    }
                    let mut dots = Vec::new();
                    if !welds.is_empty() {
                        dots.push((WELD, "Weld line: two fronts meet"));
                    }
                    if !air.is_empty() {
                        dots.push((AIR, "Air is trapped: vent here"));
                    }
                    view.legend = Some(Legend {
                        title: "When the plastic arrives",
                        ramp: (0..=8).map(|i| ramp(i as f32 / 8.0)).collect(),
                        low: "0 s".into(),
                        high: format!("{:.2} s", n.fill_time),
                        rows: rows(vec![
                            ("Filled", format!("{:.0} %", done * 100.0)),
                            ("Time in the machine", format!("{:.2} / {:.2} s", n.fill_time * done, n.fill_time)),
                            ("Injection pressure", format!("{:.0} MPa", n.pressure)),
                            ("Flow length", format!("{:.0} mm", n.flow_length)),
                            ("Plastic", format!("{:.1} cm³", n.volume)),
                        ]),
                        verdict: (done >= 1.0).then_some(if n.frozen.is_empty() {
                            (0, "It fills (estimate)".to_string())
                        } else {
                            (2, "It freezes before it is full: thicker walls or more gates (estimate)".to_string())
                        }),
                        dots,
                    });
                }
            }
            (What::Bend(b), WorkKind::Bend { material, nth, up, back }) => {
                let more = mine.last().is_some_and(|l| step < l.from);
                let stroke = super::sim_shop::Stroke { q: done, after: if more { 0.0 } else { f64::from(since) }, time: (w.to - w.from) / rate, begun: step >= w.from };
                if super::sim_shop::bend(&mut view, b, (material, *nth), (*up, *back), &stroke, own, &pose) {
                    hide.push(part);
                }
            }
            (What::Cut(c), WorkKind::Cut { station, .. }) => {
                let more = mine.last().is_some_and(|l| step < l.from);
                let stroke = super::sim_shop::Stroke { q: done, after: if more { 0.0 } else { f64::from(since) }, time: (w.to - w.from) / rate, begun: step >= w.from };
                if super::sim_shop::cut(&mut view, c, *station, &stroke, own, &pose) {
                    hide.push(part);
                }
            }
            _ => {}
        }
        // The tools in front of it are seen through from a little before to a little after.
        let early = ((w.from - step) / rate) as f32;
        let see = (1.0 - (early.max(0.0) / 0.4)).min(1.0 - (since - 1.0).max(0.0) / 0.5).clamp(0.0, 1.0);
        let own_tools = matches!(w.kind, WorkKind::Form { tools: true, .. } | WorkKind::Bend { .. } | WorkKind::Cut { .. });
        if !w.solid && !own_tools && see > 0.0 && !box_.is_empty() {
            // Whatever stands close enough to hide it from any side: the ram over a sheet and the
            // platens of a mold as much as the die itself.
            let d = (box_.max - box_.min).len();
            let grown = Aabb3 { min: box_.min - Vec3::new(d, d, d), max: box_.max + Vec3::new(d, d, d) };
            for b in &s.world_state().bodies {
                let of = s.doc.occurrence_of(s.doc.model_body_component(b)).map(|o| o.id);
                let o = b.mesh().bounds();
                let near = o.min.x < grown.max.x && o.max.x > grown.min.x && o.min.y < grown.max.y && o.max.y > grown.min.y && o.min.z < grown.max.z && o.max.z > grown.min.z;
                if of != Some(part) && near && !view.glass.iter().any(|g| g.0 == b.name) {
                    view.glass.push((b.name.clone(), 1.0 - 0.92 * see));
                }
            }
        }
    }
    view.reshaping = !view.parts.is_empty();
    let welds: Vec<&Work> = m.works.iter().filter(|w| matches!(w.kind, WorkKind::Weld { .. })).collect();
    for (i, w) in welds.iter().enumerate().filter(|(_, w)| step >= w.from && super::motion::sim::is_shown(m, w.part, step)) {
        weld(s, &mut view, w, (i + 1, welds.len()), step, rate);
    }
    // Every cylinder as its last stroke left it.
    for (i, w) in m.works.iter().enumerate() {
        let WorkKind::Air { cylinder, out } = &w.kind else { continue };
        let of = |x: &Work| x.part == w.part && matches!(x.kind, WorkKind::Air { .. });
        let later = m.works.iter().skip(i + 1).any(|x| of(x) && x.from <= step);
        let first = !m.works.iter().take(i).any(of);
        if !later && (step >= w.from || first) {
            let on = (step >= w.from).then_some(*out);
            super::sim_shop::air(s, &mut view, w, cylinder, on, step, rate);
        }
    }
    for w in m.works.iter().filter(|w| step >= w.from) {
        if let WorkKind::Check { points } = &w.kind {
            let gone = m.carries.iter().any(|c| c.part == w.part && c.from >= w.to - 1e-6 && step > c.from);
            if !gone {
                checked(&mut view, points, step);
            }
        }
    }
    for part in hide {
        if !s.visibility.hidden_occurrences.iter().any(|p| p.as_slice() == [part]) {
            s.visibility.hidden_occurrences.push(vec![part]);
        }
    }
    s.work_view = Some(Arc::new(view));
    s.revision += 1;
}

pub(super) fn rows(list: Vec<(&str, String)>) -> Vec<(String, String)> {
    list.into_iter().map(|(a, b)| (a.to_string(), b)).collect()
}

/// How a weld looks `t` seconds after the arc passed: white hot, orange, red, then grey.
fn heat(t: f64) -> [u8; 3] {
    let stops: [(f64, [u8; 3]); 6] =
        [(0.0, [255, 250, 220]), (0.25, [255, 200, 70]), (0.8, [245, 110, 30]), (1.6, [170, 40, 25]), (2.8, [92, 72, 70]), (4.0, [112, 118, 126])];
    for w in stops.windows(2) {
        if t < w[1].0 {
            return mixed(w[0].1, w[1].1, ((t - w[0].0) / (w[1].0 - w[0].0)).clamp(0.0, 1.0) as f32);
        }
    }
    [112, 118, 126]
}

/// The bead laid so far on the part, its heat, and the arc with its sparks while it burns.
fn weld(s: &Session, view: &mut WorkView, w: &Work, (i, of): (usize, usize), step: f64, rate: f64) {
    let WorkKind::Weld { path, size } = &w.kind else { return };
    let pose = joints::occurrence_world(&s.doc, w.part);
    let path: Vec<Vec3> = path.iter().map(|p| apply_point(&pose, *p)).collect();
    let length: f64 = path.windows(2).map(|p| p[0].dist(p[1])).sum();
    let done = length * ((step - w.from) / (w.to - w.from).max(1e-9)).clamp(0.0, 1.0);
    // Even points along what is laid.
    let gap = (size * 0.3).max(length / 1500.0);
    let count = (done / gap).ceil().clamp(1.0, 2000.0) as usize;
    let along = |d: f64| -> (Vec3, Vec3) {
        let mut left = d;
        for p in path.windows(2) {
            let l = p[0].dist(p[1]);
            if left <= l || l <= 0.0 {
                return (p[0] + (p[1] - p[0]) * (left / l.max(1e-9)).clamp(0.0, 1.0), (p[1] - p[0]).normalized().unwrap_or(Vec3::X));
            }
            left -= l;
        }
        (path.last().copied().unwrap_or_default(), Vec3::X)
    };
    let mut mesh = Mesh::default();
    let mut colours = Vec::new();
    const ROUND: u32 = 10;
    for k in 0..=count {
        let d = done * k as f64 / count as f64;
        let (p, t) = along(d);
        let u = t.cross(if t.z.abs() < 0.9 { Vec3::Z } else { Vec3::X }).normalized().unwrap_or(Vec3::Y);
        let v = t.cross(u);
        // The scales a weld is laid in, and its rounded ends.
        let end = (d.min(done - d) / (size * 0.5)).clamp(0.0, 1.0);
        let r = size * 0.5 * (0.35 + 0.65 * end.sqrt()) * (0.93 + 0.07 * (d / (size * 0.35) * std::f64::consts::TAU * 0.5).sin());
        let age = (step - (w.from + (w.to - w.from) * d / length.max(1e-9))) / rate;
        for j in 0..ROUND {
            let a = f64::from(j) / f64::from(ROUND) * std::f64::consts::TAU;
            let n = u * a.cos() + v * a.sin();
            mesh.positions.push(p + n * r);
            mesh.normals.push(n);
            colours.push(heat(age));
        }
        if k > 0 {
            let b = (k as u32 - 1) * ROUND;
            for j in 0..ROUND {
                let (a0, a1) = (b + j, b + (j + 1) % ROUND);
                mesh.triangles.extend([[a0, a0 + ROUND, a1], [a1, a0 + ROUND, a1 + ROUND]]);
            }
        }
    }
    view.parts.push(WorkPart { mesh, colours });
    if step >= w.to {
        return;
    }
    let (arc, _) = along(done);
    view.arcs.push(arc);
    // The same step always throws the same sparks.
    let mut seed = (step * 7919.0) as u64 ^ 0x9E37_79B9;
    let mut next = || {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        ((seed >> 33) as f64 / f64::from(1u32 << 31)) * 2.0 - 1.0
    };
    for _ in 0..26 {
        let d = Vec3::new(next(), next(), next() * 0.7 + 0.5).normalized().unwrap_or(Vec3::Z);
        let (a, l) = ((next() + 1.0) * size * 2.0, (next() + 1.2) * size * 2.2);
        let c = mixed([255, 240, 170], [255, 120, 30], ((next() + 1.0) * 0.5) as f32);
        view.sparks.push((arc + d * a, arc + d * (a + l), c));
    }
    view.legend = Some(Legend {
        title: "Heat of the weld",
        ramp: [4.0, 2.8, 1.6, 0.8, 0.25, 0.0].iter().map(|t| heat(*t)).collect(),
        low: String::new(),
        high: String::new(),
        rows: rows(vec![
            ("Seam", format!("{i} / {of}")),
            ("Welded", format!("{done:.0} / {length:.0} mm")),
            ("Travel speed", format!("{:.0} mm/s", length / ((w.to - w.from) / rate).max(1e-9))),
            ("Weld size", format!("{size:.1} mm")),
        ]),
        verdict: None,
        dots: Vec::new(),
    });
}

const OK: [u8; 3] = [60, 200, 90];
const NG: [u8; 3] = [235, 55, 45];

/// What the checking fixture has read so far, as its check sheet.
fn checked(view: &mut WorkView, points: &[solidcraft_doc::motion::CheckPoint], step: f64) {
    let read: Vec<_> = points.iter().filter(|p| step >= p.when).collect();
    let bad = read.iter().filter(|p| !p.ok()).count();
    let number = |p: &solidcraft_doc::motion::CheckPoint| match p.what.as_str() {
        "hole" => format!("Ø {:.2}", p.value),
        // No minus before a nought.
        _ => format!("{:.2}", (p.value * 100.0).round() / 100.0 + 0.0),
    };
    for p in points {
        let (colour, value) = match step >= p.when {
            true => (if p.ok() { OK } else { NG }, format!("{} {}", number(p), if p.ok() { "OK" } else { "NG" })),
            false => ([190, 198, 208], String::new()),
        };
        // Only the one just read is written out: the rest are dots and rows.
        let now = step >= p.when && points.iter().all(|q| q.when <= p.when || step < q.when);
        view.spots.push(Spot { at: p.at, colour, label: if now || (step >= p.when && !p.ok()) { p.name.clone() } else { String::new() }, value });
    }
    let last = points.len();
    view.legend = Some(Legend {
        title: "Check sheet",
        ramp: Vec::new(),
        low: String::new(),
        high: String::new(),
        rows: points
            .iter()
            .take(14)
            .map(|p| {
                let limits = if p.what == "hole" { format!("≥ {:.1}", p.low) } else { format!("{:.1}…{:.1}", p.low, p.high) };
                let v = if step >= p.when { format!("{} {}", number(p), if p.ok() { "OK" } else { "NG" }) } else { "–".to_string() };
                (format!("{} ({limits})", p.name), v)
            })
            .collect(),
        verdict: (read.len() == last).then(|| if bad == 0 { (0, "OK: every point is within its limits".to_string()) } else { (2, "NG: a point is out of its limits".to_string()) }),
        dots: Vec::new(),
    });
}

/// Puts a part's surface into the view at its pose; the box it takes.
pub(super) fn place(view: &mut WorkView, shown: Shown, colours: Vec<[u8; 3]>, pose: &Mat) -> Aabb3 {
    let mut mesh = Mesh { triangles: shown.triangles, ..Default::default() };
    mesh.positions = shown.positions.iter().map(|p| apply_point(pose, *p)).collect();
    mesh.normals = shown.normals.iter().map(|n| apply_vector(pose, *n)).collect();
    // Only what is drawn counts: a mold not yet filled has corners no triangle uses.
    let mut out = Aabb3::EMPTY;
    for p in mesh.triangles.iter().flatten().filter_map(|i| mesh.positions.get(*i as usize)) {
        out = out.union(&Aabb3 { min: *p, max: *p });
    }
    view.parts.push(WorkPart { mesh, colours });
    out
}

/// The part's own colour, as its first body shows it.
fn own_colour(s: &Session, part: u64) -> [u8; 3] {
    let comp = s.doc.occurrences.iter().find(|o| o.id == part).map(|o| o.component);
    let st = s.model.state();
    let body = st.bodies.iter().find(|b| Some(s.doc.model_body_component(b)) == comp);
    body.and_then(|b| s.doc.body_color(b)).map_or([190, 200, 212], |c| c.map(|x| (x.clamp(0.0, 1.0) * 255.0).round() as u8))
}

/// The part named, as a component of its own placed in the design.
pub(super) fn part_of(s: &mut Session, p: &Value, cmd: &str) -> Result<u64> {
    if let Some(c) = p.get("component").filter(|v| !v.is_null()) {
        let id = super::joints::occurrence_id(s, Some(c), cmd)?;
        if s.doc.occurrences.iter().any(|o| o.id == id && o.parent == 0) && !meshes(s, id).is_empty() {
            return Ok(id);
        }
        return Err(bad(cmd, "pick the part itself: a component placed in the design with a solid in it"));
    }
    let body = str_(p, "body").ok_or_else(|| bad(cmd, "pick the part first"))?.to_string();
    let st = s.model.state();
    let b = st.body(&body).ok_or_else(|| bad(cmd, format!("no body `{body}`")))?;
    let comp = s.doc.model_body_component(b);
    let alone = st.bodies.iter().filter(|x| s.doc.model_body_component(x) == comp).count() == 1;
    if comp != 0
        && alone
        && let Some(o) = s.doc.occurrences.iter().find(|o| o.component == comp && o.parent == 0)
    {
        return Ok(o.id);
    }
    let r = s.execute("sim.mover", &json!({"bodies": [body], "kind": "part"}))?;
    r["occurrence"].as_u64().ok_or_else(|| bad(cmd, "the part could not be taken on its own"))
}

fn study(s: &mut Session, p: &Value, cmd: &str, key: &str, first: Value, wait: f64) -> Result<(u64, Value)> {
    let part = part_of(s, p, cmd)?;
    let name = s.doc.occurrences.iter().find(|o| o.id == part).map_or("", |o| o.name.trim_end_matches(":1")).to_string();
    let mut step = first;
    step[key] = json!(part);
    let words = if key == "form" { "Draw the sheet" } else { "Fill the mold" };
    step["name"] = json!(words);
    let before = if key == "form" { "The flat blank" } else { "The empty mold" };
    let after = if key == "form" { "The formed part" } else { "Full: pack and cool" };
    let steps = json!([{"name": before, "wait": if step["tools"] == json!(true) { 1.6 } else { 0.8 }}, step, {"name": after, "wait": wait}]);
    let r = s.execute("sim.program", &json!({"name": format!("{name} {}", if key == "form" { "forming" } else { "filling" }), "steps": steps}))?;
    Ok((part, r))
}

fn direction(p: &Value, cmd: &str) -> Result<Value> {
    Ok(match p.get("punch") {
        None | Some(Value::Null) => Value::Null,
        Some(Value::String(t)) => match t.as_str() {
            "auto" | "" => Value::Null,
            "X" => json!([1, 0, 0]),
            "-X" => json!([-1, 0, 0]),
            "Y" => json!([0, 1, 0]),
            "-Y" => json!([0, -1, 0]),
            "Z" => json!([0, 0, 1]),
            "-Z" => json!([0, 0, -1]),
            _ => return Err(bad(cmd, "`punch` is X, -X, Y, -Y, Z, -Z or [x, y, z]")),
        },
        Some(v) => v.clone(),
    })
}

fn forming(s: &mut Session, p: &Value) -> Result<Value> {
    whole(s, p, |s, p| {
        let cmd = "sim.forming";
        let time = num(p, "time", 3.0, 0.1..=120.0, cmd)?;
        let material = str_(p, "material").unwrap_or("spcc");
        let tools = p.get("tools").and_then(Value::as_bool).unwrap_or(true);
        let (part, r) = study(s, p, cmd, "form", json!({"punch": direction(p, cmd)?, "material": material, "time": time, "tools": tools}), if tools { 3.5 } else { 2.5 })?;
        let kind = s.doc.assembly.studies.iter().find(|m| Some(m.id) == r["study"].as_u64()).and_then(|m| m.works.first()).map(|w| w.kind.clone());
        let mut out = r;
        if let Some(What::Form(f)) = kind.and_then(|k| made(s, part, &k).ok()).as_deref()
            && let (Some(o), Ok(Value::Object(d))) = (out.as_object_mut(), serde_json::to_value(&f.draw))
        {
            o.extend(d);
        }
        Ok(out)
    })
}

fn filling(s: &mut Session, p: &Value) -> Result<Value> {
    whole(s, p, |s, p| {
        let cmd = "sim.filling";
        let time = num(p, "time", 5.0, 0.1..=120.0, cmd)?;
        let material = str_(p, "material").unwrap_or("pp");
        let (part, r) = study(s, p, cmd, "fill", json!({"gate": p.get("gate"), "material": material, "time": time}), 2.5)?;
        let kind = s.doc.assembly.studies.iter().find(|m| Some(m.id) == r["study"].as_u64()).and_then(|m| m.works.first()).map(|w| w.kind.clone());
        let mut out = r;
        if let Some(What::Fill(f)) = kind.and_then(|k| made(s, part, &k).ok()).as_deref()
            && let (Some(o), Ok(Value::Object(d))) = (out.as_object_mut(), serde_json::to_value(&f.numbers))
        {
            o.extend(d);
        }
        Ok(out)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(s: &mut Session, id: &str, p: Value) -> Value {
        s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"))
    }

    fn height(v: &WorkView) -> f64 {
        let b = v.parts[0].mesh.bounds();
        b.max.z - b.min.z
    }

    /// The press's own blank is drawn by its punch: flat before, in its shape after, the tools
    /// seen through meanwhile, and the finished body never shown on top.
    #[test]
    fn a_press_draws_its_sheet() {
        let mut s = Session::default();
        let r = run(&mut s, "sim.example", json!({"kind": "press"}));
        let m = s.doc.assembly.studies.iter().find(|m| Some(m.id) == r["study"].as_u64()).unwrap().clone();
        let w = m.works[0].clone();
        let at = |step: f64| {
            let mut t = s.scratch();
            run(&mut t, "motion.play", json!({"study": m.id, "step": step}));
            assert!(t.visibility.hidden_occurrences.contains(&vec![w.part]));
            t.work_view.clone().unwrap()
        };
        let (flat, half, end) = (at(0.0), at(0.5 * (w.from + w.to)), at(w.to));
        assert!(height(&flat) < 3.0, "{}", height(&flat));
        assert!(height(&half) > 10.0 && height(&half) < height(&end) - 5.0);
        assert!(flat.glass.is_empty() && !half.glass.is_empty() && half.legend.is_some());
        assert_eq!(end.legend.as_ref().unwrap().rows.len(), 5);
        // The punch and the sheet go down together: half way the ram is half way in.
        assert!(run(&mut s, "sim.report", json!({"study": m.id}))["clear"].as_bool().unwrap());
        // Undone and saved like any other study.
        let text = serde_json::to_string(&s.doc.assembly.studies).unwrap();
        assert_eq!(serde_json::from_str::<Vec<MotionStudy>>(&text).unwrap(), s.doc.assembly.studies);
    }

    /// A mold's part is not there until it is injected; it grows from the gate; once cool it is
    /// the part's own body again.
    #[test]
    fn a_mold_fills_its_part() {
        let mut s = Session::default();
        let r = run(&mut s, "sim.example", json!({"kind": "mold"}));
        let m = s.doc.assembly.studies.iter().find(|m| Some(m.id) == r["study"].as_u64()).unwrap().clone();
        let w = m.works[0].clone();
        let mut t = s.scratch();
        let mut at = |step: f64| {
            t.visibility.hidden_occurrences.clear();
            run(&mut t, "motion.play", json!({"study": m.id, "step": step}));
            let v = t.work_view.clone().unwrap();
            (t.visibility.hidden_occurrences.contains(&vec![w.part]), v.parts.first().map_or(0, |p| p.mesh.triangles.len()))
        };
        assert_eq!(at(0.0), (true, 0));
        let (a, b, c) = (at(w.from + 0.2 * (w.to - w.from)), at(w.from + 0.6 * (w.to - w.from)), at(w.to));
        assert!(a.0 && a.1 > 0 && a.1 < b.1 && b.1 < c.1, "{a:?} {b:?} {c:?}");
        assert_eq!(at(f64::from(m.steps)), (false, 0));
    }

    /// A part alone is enough; a block is refused with a reason, and nothing is left behind.
    #[test]
    fn a_part_alone_can_be_formed_or_filled() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 60, "width": 40, "height": 3, "body_name": "Plate"}));
        let before = serde_json::to_string(&*s.doc).unwrap();
        let e = s.execute("sim.forming", &json!({"body": "Plate"})).unwrap_err().to_string();
        assert!(e.contains("nothing is drawn"), "{e}");
        // A blind cup is drawn by a die set of its own, seen cut open.
        let mut c = Session::default();
        run(&mut c, "solid.box", json!({"corner": [0, 0, 0], "length": 60, "width": 40, "height": 15, "body_name": "Cup"}));
        run(&mut c, "solid.box", json!({"corner": [1, 1, 1], "length": 58, "width": 38, "height": 20, "operation": "cut", "targets": ["Cup"]}));
        let r = run(&mut c, "sim.forming", json!({"body": "Cup"}));
        let mut t = c.scratch();
        run(&mut t, "motion.play", json!({"study": r["study"], "step": 60}));
        assert_eq!(t.work_view.as_ref().unwrap().parts.len(), 4);
        run(&mut t, "motion.play", json!({"study": r["study"], "step": r["steps"]}));
        assert_eq!(t.work_view.as_ref().unwrap().parts.len(), 1);
        assert!(s.execute("sim.filling", &json!({"body": "Nobody"})).is_err());
        assert_eq!(serde_json::to_string(&*s.doc).unwrap(), before);
        let r = run(&mut s, "sim.filling", json!({"body": "Plate", "gate": [0, 20, 1.5]}));
        let mut t = s.scratch();
        run(&mut t, "motion.play", json!({"study": r["study"], "step": r["steps"]}));
        assert!(t.work_view.as_ref().is_some_and(|w| w.legend.is_some() && w.spots.iter().any(|x| x.label == "Fills last")));
        assert!(r["fill_time"].as_f64().unwrap() > 0.0 && r["last"][0].as_f64().unwrap() > 30.0, "{r}");
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(serde_json::to_string(&*s.doc).unwrap(), before);
    }
}
