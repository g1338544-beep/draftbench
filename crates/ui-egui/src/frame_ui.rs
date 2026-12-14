//! Frame Stress (owner: "like a beam study: the frame of tubes coloured by stress, bent as it
//! bends, held at the feet, the loads on top"): a window to pick the frame (a table, a rack, a
//! portal, a bracket or the lines of a 3D sketch), its section, material, how the feet are held
//! and the load; `frame.analyze` works it out and the 3D view draws it ([`overlay`]).

use egui::{Color32, Pos2, Rect, Stroke, pos2, vec2};
use serde_json::{Value, json};
use solidcraft_engine::cmd::frame::FrameView;
use solidcraft_engine::doc::frame_fea::Hold;
use solidcraft_engine::doc::mech_calc::METALS;

use crate::i18n::tr_label;
use crate::ui_kit::{choice_row, hint_row};
use crate::viewport::Proj;
use crate::{SolveApp, ui_kit};

const FRAMES: &[&str] = &["Table (4 legs)", "Table with lower rails", "Rack (shelves)", "Portal", "Bracket (post and arm)", "Lines of a 3D sketch"];
const SECTIONS: &[(&str, &str, &[(&str, &str, &str)])] = &[
    ("Box tube", "box", &[("b", "Width (mm)", "50"), ("h", "Height (mm)", "50"), ("t", "Wall (mm)", "3.2")]),
    ("Round tube", "tube", &[("d", "Outside diameter (mm)", "48.6"), ("t", "Wall (mm)", "2.3")]),
    ("Flat bar / plate", "rect", &[("b", "Width (mm)", "50"), ("h", "Height (mm)", "10")]),
    ("Round bar / shaft", "round", &[("d", "Diameter (mm)", "30")]),
    ("I / H beam", "i", &[("h", "Height (mm)", "100"), ("b", "Flange width (mm)", "50"), ("tw", "Web (mm)", "5"), ("tf", "Flange (mm)", "7")]),
];

/// How the view shows the result.
#[derive(Clone, Debug)]
pub struct FrameShow {
    /// 0 stress, 1 how far it moved.
    pub channel: usize,
    /// How much the bending is drawn larger (0: chosen to show).
    pub scale: f64,
    pub undeformed: bool,
}

impl Default for FrameShow {
    fn default() -> Self {
        FrameShow { channel: 0, scale: 0.0, undeformed: true }
    }
}

pub struct FrameWindow {
    pub frame: usize,
    pub values: std::collections::HashMap<String, String>,
    pub section: usize,
    pub metal: usize,
    pub hold: usize,
    pub on: usize,
    pub own_weight: bool,
    pub result: Option<Value>,
    pub error: Option<String>,
    pub go: bool,
    /// What the window shows as typed and chosen (words, value), for the report.
    pub inputs: Vec<(String, String)>,
    /// The inputs of the result shown.
    pub ran: Vec<(String, String)>,
}

impl FrameWindow {
    pub fn new() -> FrameWindow {
        FrameWindow {
            frame: 0,
            values: Default::default(),
            section: 0,
            metal: 0,
            hold: 0,
            on: 1,
            own_weight: true,
            result: None,
            error: None,
            go: false,
            inputs: Vec::new(),
            ran: Vec::new(),
        }
    }
    fn value(&mut self, key: &str, default: &str) -> String {
        self.values.entry(key.to_string()).or_insert_with(|| default.to_string()).clone()
    }
}

fn number(t: &str) -> Option<f64> {
    let t = t.trim();
    let end = t.find(|c: char| !(c.is_ascii_digit() || c == '.' || c == '-' || c == '+')).unwrap_or(t.len());
    t.get(..end).and_then(|n| n.parse::<f64>().ok()).filter(|v| v.is_finite())
}

/// A number row: its typed text kept, the number put in `p[key]`.
fn row(ui: &mut egui::Ui, w: &mut FrameWindow, p: &mut Value, key: &str, label: &str, default: &str, bad: &mut Option<String>) {
    let mut text = w.value(key, default);
    hint_row(ui, label, &mut text, default);
    w.inputs.push((tr_label(label).to_string(), text.clone()));
    let k = key.rsplit('.').next().unwrap_or(key);
    match number(&text) {
        Some(v) => p[k] = json!(v),
        None => *bad = Some(format!("{} {label}", tr_label("Not a number:"))),
    }
    w.values.insert(key.to_string(), text);
}

/// The 3D sketch with the most straight 3D lines (the latest when equal).
fn frame_sketch(app: &SolveApp) -> Option<u64> {
    let doc = &app.session.doc;
    let mut best: Option<(usize, u64)> = None;
    for f in &doc.features {
        if let Ok(sk) = doc.sketch(f.id) {
            let lines = sk.wires.iter().filter(|w| w.fit.len() >= 2).count();
            if lines > 0 && best.is_none_or(|b| lines >= b.0) {
                best = Some((lines, f.id));
            }
        }
    }
    best.map(|b| b.1)
}

/// Turn the view to isometric and frame the analysed frame, so the result is seen whole.
fn frame_camera(app: &mut SolveApp) {
    use solidcraft_engine::geom::{Aabb3, Vec3};
    let Some(view) = app.session.frame_view.clone() else { return };
    let mut b = Aabb3::EMPTY;
    for m in &view.members {
        for p in &m.points {
            b.add(Vec3::new(p[0], p[1], p[2]));
        }
    }
    if b.is_empty() {
        return;
    }
    app.cam.set_view(solidcraft_engine::render::StandardView::Iso);
    app.fit_bounds(b.inflated(view.half_width * 4.0));
}

pub fn show(app: &mut SolveApp, ctx: &egui::Context) {
    let Some(mut w) = app.frame_window.take() else { return };
    let viewport = crate::agent_chat::tool_space(app, crate::shell::content_rect(app, app.viewport.rect.unwrap_or_else(|| ctx.content_rect())));
    if !viewport.is_finite() || !viewport.is_positive() {
        app.frame_window = Some(w);
        return;
    }
    let side = crate::frame::Side::Right;
    let top = crate::shell::panel_top(app, viewport, viewport.bottom(), side);
    let docked = egui::pos2(side.anchor_x(viewport), top);
    let title = tr_label("Frame Stress");
    let moved = crate::frame::dock_offset(ctx, "frame_window");
    let drag_bounds = crate::shell::tool_drag_rect(app, viewport);
    let anchor = crate::frame::offset_anchor(docked, moved, drag_bounds, side);
    let panel = ui_kit::Panel::new(
        title,
        egui::Id::new("sc_frame_window"),
        anchor,
        drag_bounds,
        side,
        ui_kit::Panel::feature_frame(ctx, app.ui.layout, side),
    );
    let mut close = false;
    panel.window(ctx).show(ctx, |ui| {
        let (closed, action) = panel.feature(
            ui,
            ui_kit::FeatureOptions {
                icon: solidcraft_engine::find_command("frame.analyze").map_or("", |c| c.icon),
                title,
                drag_key: "frame_window",
                moved,
                docked,
                apply_label: Some(tr_label("Analyze")),
            },
            false,
            true,
            |ui| {
                egui::ScrollArea::vertical().max_height(ui.ctx().content_rect().height() * 0.7).show(ui, |ui| page(app, ui, &mut w));
                ui_kit::ComputeStatus { text: None, busy: false, applying: false }
            },
        );
        if action == ui_kit::Action::Apply {
            w.go = true;
            ctx.request_repaint();
        }
        close = closed || matches!(action, ui_kit::Action::Ok | ui_kit::Action::Cancel);
    });
    if !close {
        app.frame_window = Some(w);
    }
}

fn page(app: &mut SolveApp, ui: &mut egui::Ui, w: &mut FrameWindow) {
    let mut p = json!({});
    let mut bad: Option<String> = None;
    w.inputs.clear();
    choice_row(ui, "Frame", "frame_kind", &mut w.frame, FRAMES);
    chosen(w, "Frame", FRAMES.get(w.frame).copied().unwrap_or(""));
    let mut t = json!({});
    match w.frame {
        0 | 1 => {
            t["kind"] = json!("table");
            row(ui, w, &mut t, "table.length", "Length (mm)", "1200", &mut bad);
            row(ui, w, &mut t, "table.width", "Width (mm)", "600", &mut bad);
            row(ui, w, &mut t, "table.height", "Height (mm)", "800", &mut bad);
            if w.frame == 1 {
                row(ui, w, &mut t, "table.rail", "Lower rails at (mm)", "150", &mut bad);
            }
        }
        2 => {
            t["kind"] = json!("rack");
            row(ui, w, &mut t, "rack.length", "Length (mm)", "1200", &mut bad);
            row(ui, w, &mut t, "rack.width", "Width (mm)", "500", &mut bad);
            row(ui, w, &mut t, "rack.height", "Height (mm)", "1800", &mut bad);
            row(ui, w, &mut t, "rack.shelves", "Shelves", "4", &mut bad);
        }
        3 => {
            t["kind"] = json!("portal");
            row(ui, w, &mut t, "portal.span", "Span (mm)", "2000", &mut bad);
            row(ui, w, &mut t, "portal.height", "Height (mm)", "1500", &mut bad);
        }
        4 => {
            t["kind"] = json!("bracket");
            row(ui, w, &mut t, "bracket.length", "Arm (mm)", "600", &mut bad);
            row(ui, w, &mut t, "bracket.height", "Post (mm)", "1000", &mut bad);
        }
        _ => {}
    }
    if w.frame == 5 {
        match frame_sketch(app) {
            Some(id) => {
                p["sketch"] = json!(id);
                ui_kit::text(
                    ui,
                    tr_label("The 3D sketch's straight lines are the members; the lowest points are the feet, the highest level is loaded."),
                    ui_kit::Text::Hint("frame_hint"),
                );
            }
            None => bad = Some(tr_label("Draw the frame's members as lines in a 3D sketch first").to_string()),
        }
    } else {
        p["template"] = t;
    }
    let names: Vec<&str> = SECTIONS.iter().map(|s| s.0).collect();
    choice_row(ui, "Section", "frame_section", &mut w.section, &names);
    let (section_name, kind, dims) = SECTIONS.get(w.section).copied().unwrap_or(SECTIONS[0]);
    chosen(w, "Section", section_name);
    let mut sec = json!({"type": kind});
    for (k, label, default) in dims {
        row(ui, w, &mut sec, &format!("{kind}.{k}"), label, default, &mut bad);
    }
    p["section"] = sec;
    let metals: Vec<&str> = METALS.iter().map(|m| m.name).collect();
    choice_row(ui, "Material", "frame_metal", &mut w.metal, &metals);
    p["material"] = json!(METALS.get(w.metal).map_or("ss400", |m| m.id));
    chosen(w, "Material", METALS.get(w.metal).map_or("", |m| m.name));
    const FEET: [&str; 2] = ["Fixed (welded, bolted)", "Pinned (free to turn)"];
    choice_row(ui, "Feet", "frame_hold", &mut w.hold, &FEET);
    chosen(w, "Feet", FEET[w.hold.min(1)]);
    p["hold"] = json!(if w.hold == 1 { "pinned" } else { "fixed" });
    let mut load = json!({});
    row(ui, w, &mut load, "load.kg", "Load (kg)", "500", &mut bad);
    p["load"] = load["kg"].clone();
    const ON: [&str; 3] = ["Spread over the top", "At the middle of each top side", "At the top corners"];
    choice_row(ui, "Load on", "frame_on", &mut w.on, &ON);
    p["on"] = json!(["top", "middle", "corners"][w.on.min(2)]);
    chosen(w, "Load on", ON[w.on.min(2)]);
    ui.checkbox(&mut w.own_weight, tr_label("Its own weight too"));
    chosen(w, "Its own weight too", if w.own_weight { "Yes" } else { "No" });
    p["own_weight"] = json!(w.own_weight);
    if std::mem::take(&mut w.go) || ui.button(tr_label("Analyze")).clicked() {
        match &bad {
            Some(e) => w.error = Some(e.clone()),
            None => match app.run("frame.analyze", p) {
                Ok(r) => {
                    w.result = Some(r);
                    w.error = None;
                    w.ran = w.inputs.clone();
                    app.frame_show.scale = 0.0;
                    frame_camera(app);
                }
                Err(e) => {
                    w.result = None;
                    w.error = Some(e.to_string());
                }
            },
        }
    }
    if let Some(r) = w.result.clone() {
        let f = |k: &str| r[k].as_f64().unwrap_or(0.0);
        let safety = f("safety");
        let line = |ui: &mut egui::Ui, label: &str, v: String, warn: bool| {
            ui_kit::text(ui, &format!("{}   {v}", tr_label(label)), ui_kit::Text::Report("frame_line", warn))
        };
        line(ui, "Highest stress", format!("{:.1} MPa  (yield {:.0} MPa)", f("max_stress"), f("yield")), safety < 1.5);
        line(ui, "Safety on yield", format!("{safety:.2}"), safety < 1.5);
        line(ui, "Most it bends", format!("{:.2} mm", f("max_moved")), false);
        line(ui, "Frame weight", format!("{:.1} kg", f("weight_kg")), false);
        for (k, rc) in r["reactions"].as_array().into_iter().flatten().enumerate().take(24) {
            let fz = rc["force"][2].as_f64().unwrap_or(0.0);
            ui_kit::text(ui, &format!("{} {}   {:.0} N  ({:.1} kg)", tr_label("Foot"), k + 1, fz, fz / 9.80665), ui_kit::Text::Note("frame_foot"));
        }
        if safety < 1.0 {
            ui_kit::text(ui, tr_label("It yields: a bigger section, shorter spans or more legs"), ui_kit::Text::Report("frame_warn", true));
        } else if safety < 1.5 {
            ui_kit::text(ui, tr_label("Less than 1.5 on yield: too little margin for a machine frame"), ui_kit::Text::Report("frame_warn", true));
        }
        let o = &mut app.frame_show;
        choice_row(ui, "Show", "frame_channel", &mut o.channel, &["Stress", "How far it moves"]);
        ui.checkbox(&mut o.undeformed, tr_label("Show the frame as drawn"));
        if ui.button(tr_label("Save the report (PDF)")).clicked() {
            match report(app, w, &crate::draft2d_ui::chrono_free_date()) {
                Ok(bytes) => {
                    let name = crate::report_pdf::file_name(&app.session.doc.name, "frame-report");
                    crate::report_pdf::save(app, bytes, &name);
                }
                Err(e) => w.error = Some(e),
            }
        }
    }
    if let Some(e) = &w.error {
        ui_kit::text(ui, &crate::mold_ui::say(e), ui_kit::Text::Error("frame_error"));
    }
    if app.session.frame_view.is_some() && ui.button(tr_label("Clear the result")).clicked() {
        let _ = app.run("frame.clear", json!({}));
        w.result = None;
    }
}

/// A choice as the report shows it.
fn chosen(w: &mut FrameWindow, label: &str, value: &str) {
    w.inputs.push((tr_label(label).to_string(), tr_label(value).to_string()));
}

/// How much larger the bending is drawn (0 asked: about 6 % of the frame's size).
fn bend_scale(view: &FrameView, asked: f64) -> f64 {
    let (mut lo, mut hi) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
    for m in &view.members {
        for p in &m.points {
            for k in 0..3 {
                lo[k] = lo[k].min(p[k]);
                hi[k] = hi[k].max(p[k]);
            }
        }
    }
    let size = (0..3).map(|k| hi[k] - lo[k]).fold(0.0, f64::max).max(1.0);
    if asked > 0.0 {
        asked
    } else if view.max_moved > 1e-12 {
        (0.06 * size / view.max_moved).clamp(1.0, 1e5)
    } else {
        1.0
    }
}

/// The frame as a report picture: bent `scale` times, coloured by stress (`channel` 0) or by how
/// far it moved (1), with the feet and the loads.
fn report_scene(view: &FrameView, channel: usize, scale: f64) -> crate::report_pdf::Scene {
    use crate::report_pdf::{Mark, Scene, rgb};
    use solidcraft_engine::geom::Vec3;
    let v3 = |p: [f64; 3]| Vec3::new(p[0], p[1], p[2]);
    let top = if channel == 1 { view.max_moved.max(1e-12) } else { view.max_stress.max(1e-12) };
    let mut s = Scene { seg_width: view.half_width * 2.0, ..Scene::default() };
    for m in &view.members {
        let at = |i: usize| {
            let p = m.points.get(i).copied().unwrap_or([0.0; 3]);
            let d = m.moved.get(i).copied().unwrap_or([0.0; 3]);
            v3([p[0] + d[0] * scale, p[1] + d[1] * scale, p[2] + d[2] * scale])
        };
        let value = |i: usize| {
            if channel == 1 {
                let d = m.moved.get(i).copied().unwrap_or([0.0; 3]);
                (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt()
            } else {
                m.stress.get(i).copied().unwrap_or(0.0)
            }
        };
        for k in 0..m.points.len().saturating_sub(1) {
            let v = (value(k) + value(k + 1)) / 2.0;
            s.segs.push((at(k), at(k + 1), rgb(crate::mold_ui::ramp((v / top) as f32))));
            if let (Some(a), Some(b)) = (m.points.get(k), m.points.get(k + 1)) {
                s.ghost.push((v3(*a), v3(*b)));
            }
        }
    }
    for (p, h) in &view.supports {
        s.marks.push((v3(*p), if *h == Hold::Pinned { Mark::Pinned } else { Mark::Fixed }));
    }
    let biggest = view.loads.iter().map(|l| (l.1[0].powi(2) + l.1[1].powi(2) + l.1[2].powi(2)).sqrt()).fold(0.0, f64::max).max(1e-9);
    for (p, f) in &view.loads {
        let n = (f[0].powi(2) + f[1].powi(2) + f[2].powi(2)).sqrt();
        s.marks.push((v3(*p), Mark::Load(n / biggest)));
    }
    s
}

/// The frame study as a PDF report: what went in, the frame coloured by stress and by how far it
/// moved, the numbers, the forces on the feet, whether it holds and what the study leaves out.
fn report(app: &SolveApp, w: &FrameWindow, date: &str) -> Result<Vec<u8>, String> {
    use crate::report_pdf::{Key, Report};
    let (Some(r), Some(view)) = (w.result.as_ref(), app.session.frame_view.as_ref()) else {
        return Err(tr_label("Analyze the frame first").to_string());
    };
    let f = |k: &str| r[k].as_f64().unwrap_or(0.0);
    let at = |k: &str| {
        let v: Vec<String> = r[k].as_array().into_iter().flatten().filter_map(Value::as_f64).map(|v| format!("{v:.0}")).collect();
        format!("X{} Y{} Z{}", v.first().cloned().unwrap_or_default(), v.get(1).cloned().unwrap_or_default(), v.get(2).cloned().unwrap_or_default())
    };
    let subject = if app.session.doc.name.is_empty() { tr_label("Frame Stress").to_string() } else { app.session.doc.name.clone() };
    let mut rep = Report::new(tr_label("Frame stress report"), &subject, date);
    rep.heading(tr_label("What went in"));
    let inputs: Vec<(String, String, bool)> = w.ran.iter().map(|(a, b)| (a.clone(), b.clone(), false)).collect();
    rep.rows(&inputs);
    let safety = f("safety");
    let (stress, moved, yield_mpa) = (f("max_stress"), f("max_moved"), f("yield"));
    let level = if safety < 1.0 {
        2
    } else if safety < 1.5 {
        1
    } else {
        0
    };
    let verdict = match level {
        0 => format!("{}  ({} {safety:.2})", tr_label("PASS: the frame holds the load with margin"), tr_label("safety")),
        1 => format!("{}  ({} {safety:.2})", tr_label("CAUTION: it holds, but with less than 1.5 on yield"), tr_label("safety")),
        _ => format!("{}  ({} {safety:.2})", tr_label("FAIL: the frame yields under this load"), tr_label("safety")),
    };
    rep.heading(tr_label("Result"));
    rep.verdict(level, &verdict);
    let scale = bend_scale(view, 0.0);
    let foot = vec![format!("{} {scale:.0}×", tr_label("Bending shown"))];
    let key = Key {
        title: tr_label("Stress").to_string(),
        lo: 0.0,
        hi: view.max_stress,
        unit: "MPa".into(),
        decimals: 1,
        mark: Some((yield_mpa, format!("{} {yield_mpa:.0} MPa", tr_label("Yield")))),
        foot: foot.clone(),
        ..Key::default()
    };
    rep.picture(&report_scene(view, 0, scale), 108.0, tr_label("Stress (pull or push plus bending) on the bent shape"), Some(&key));
    let rows = vec![
        (tr_label("Highest stress").to_string(), format!("{stress:.1} MPa  ({} {})", tr_label("at"), at("at_max_stress")), level > 0),
        (tr_label("Yield of the material").to_string(), format!("{yield_mpa:.0} MPa"), false),
        (tr_label("Safety on yield").to_string(), format!("{safety:.2}"), level > 0),
        (tr_label("Most it bends").to_string(), format!("{moved:.2} mm  ({} {})", tr_label("at"), at("at_max_moved")), false),
        (tr_label("Frame weight").to_string(), format!("{:.1} kg", f("weight_kg")), false),
        (tr_label("Members").to_string(), format!("{}", r["members"].as_u64().unwrap_or(0)), false),
    ];
    rep.rows(&rows);
    let key =
        Key { title: tr_label("How far it moves").to_string(), lo: 0.0, hi: view.max_moved, unit: "mm".into(), decimals: 3, foot, ..Key::default() };
    rep.picture(&report_scene(view, 1, scale), 100.0, tr_label("How far each point moves under the load"), Some(&key));
    rep.heading(tr_label("Forces on the feet"));
    let mut feet = Vec::new();
    let mut total = 0.0;
    for (k, rc) in r["reactions"].as_array().into_iter().flatten().enumerate().take(48) {
        let v = |a: &Value, i: usize| a.get(i).and_then(Value::as_f64).unwrap_or(0.0);
        let (fx, fy, fz) = (v(&rc["force"], 0), v(&rc["force"], 1), v(&rc["force"], 2));
        total += fz;
        feet.push((
            format!("{} {}  (X{:.0} Y{:.0} Z{:.0})", tr_label("Foot"), k + 1, v(&rc["at"], 0), v(&rc["at"], 1), v(&rc["at"], 2)),
            format!("{fz:.0} N  ({:.1} kg)   {} {:.0} N", fz / 9.80665, tr_label("sideways"), (fx * fx + fy * fy).sqrt()),
            false,
        ));
    }
    feet.push((tr_label("All the feet together").to_string(), format!("{total:.0} N  ({:.1} kg)", total / 9.80665), false));
    rep.rows(&feet);
    rep.heading(tr_label("Notes"));
    let mut notes = Vec::new();
    if level == 2 {
        notes.push((tr_label("It yields: a bigger section, shorter spans or more legs").to_string(), true));
    } else if level == 1 {
        notes.push((tr_label("Less than 1.5 on yield: too little margin for a machine frame").to_string(), true));
    }
    for n in [
        "Worked out as a 3D frame of straight beams (linear, static): each member bends, twists and stretches; the joints are rigid.",
        "Not checked: the welds and bolts, local buckling of thin walls, long posts buckling, fatigue under repeated loads and shocks.",
        "Use a safety of 1.5 or more for a still load, 2 to 3 for machines that move or shake.",
    ] {
        notes.push((tr_label(n).to_string(), false));
    }
    rep.notes(&notes);
    Ok(rep.finish())
}

/// The frame drawn over the view: each member on its bent shape, coloured by the stress (or how
/// far it moved), the supports and the loads, the colour key with the yield.
pub fn overlay(app: &SolveApp, painter: &egui::Painter, proj: &Proj) {
    let Some(view) = app.session.frame_view.clone() else { return };
    draw(&view, &app.frame_show, painter, proj);
}

fn draw(view: &FrameView, o: &FrameShow, painter: &egui::Painter, proj: &Proj) {
    use solidcraft_engine::geom::Vec3;
    let v3 = |p: [f64; 3]| Vec3::new(p[0], p[1], p[2]);
    // The frame's size, for the bending's scale.
    let (mut lo, mut hi) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
    for m in &view.members {
        for p in &m.points {
            for k in 0..3 {
                lo[k] = lo[k].min(p[k]);
                hi[k] = hi[k].max(p[k]);
            }
        }
    }
    let size = (0..3).map(|k| hi[k] - lo[k]).fold(0.0, f64::max).max(1.0);
    let scale = if o.scale > 0.0 {
        o.scale
    } else if view.max_moved > 1e-12 {
        (0.06 * size / view.max_moved).clamp(1.0, 1e5)
    } else {
        1.0
    };
    let top = if o.channel == 1 { view.max_moved.max(1e-12) } else { view.max_stress.max(1e-12) };
    // Pixels per mm at the frame's middle, for the members' thickness.
    let mid = Vec3::new((lo[0] + hi[0]) / 2.0, (lo[1] + hi[1]) / 2.0, (lo[2] + hi[2]) / 2.0);
    let px = match (proj.to_screen(mid), proj.to_screen(mid + Vec3::new(0.0, 0.0, size))) {
        (Some(a), Some(b)) => (a.distance(b) as f64 / size).max(1e-6),
        _ => 0.1,
    };
    let thick = ((view.half_width * 2.0 * px) as f32).clamp(3.0, 28.0);
    // The undeformed frame, thin and grey.
    if o.undeformed {
        for m in &view.members {
            for w in m.points.windows(2) {
                if let (Some(a), Some(b)) = (proj.to_screen(v3(w[0])), proj.to_screen(v3(w[1]))) {
                    painter.line_segment([a, b], Stroke::new(1.0, Color32::from_rgba_unmultiplied(120, 130, 145, 160)));
                }
            }
        }
    }
    // The segments, far ones first.
    let mut segs: Vec<(f64, Pos2, Pos2, Color32)> = Vec::new();
    for m in &view.members {
        for k in 0..m.points.len().saturating_sub(1) {
            let at = |i: usize| {
                let p = m.points.get(i).copied().unwrap_or([0.0; 3]);
                let d = m.moved.get(i).copied().unwrap_or([0.0; 3]);
                v3([p[0] + d[0] * scale, p[1] + d[1] * scale, p[2] + d[2] * scale])
            };
            let (a, b) = (at(k), at(k + 1));
            let value = |i: usize| {
                if o.channel == 1 {
                    let d = m.moved.get(i).copied().unwrap_or([0.0; 3]);
                    (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt()
                } else {
                    m.stress.get(i).copied().unwrap_or(0.0)
                }
            };
            let v = (value(k) + value(k + 1)) / 2.0;
            let (Some(sa), Some(sb)) = (proj.to_screen(a), proj.to_screen(b)) else { continue };
            let c = (a + b) * 0.5;
            let Some(sc) = proj.to_screen(c) else { continue };
            let (origin, dir) = proj.ray(sc);
            segs.push(((c - origin).dot(dir), sa, sb, crate::mold_ui::ramp((v / top) as f32)));
        }
    }
    segs.sort_by(|a, b| b.0.total_cmp(&a.0));
    for (_, a, b, c) in &segs {
        painter.line_segment([*a, *b], Stroke::new(thick + 2.0, Color32::from_rgb(40, 45, 55)));
        painter.line_segment([*a, *b], Stroke::new(thick, *c));
        painter.circle_filled(*a, thick / 2.0, *c);
        painter.circle_filled(*b, thick / 2.0, *c);
    }
    // Supports: green, a fixed one square, a pinned one a triangle.
    for (p, h) in &view.supports {
        if let Some(s) = proj.to_screen(v3(*p)) {
            let g = Color32::from_rgb(40, 190, 80);
            match h {
                Hold::Fixed => {
                    painter.rect_filled(Rect::from_center_size(s + vec2(0.0, thick / 2.0 + 5.0), vec2(18.0, 8.0)), 1.0, g);
                }
                Hold::Pinned => {
                    painter.add(egui::Shape::convex_polygon(vec![s, s + vec2(-8.0, 13.0), s + vec2(8.0, 13.0)], g, Stroke::new(1.0, Color32::BLACK)));
                }
            }
        }
    }
    // Loads: magenta arrows down onto the points.
    let biggest = view.loads.iter().map(|l| (l.1[0].powi(2) + l.1[1].powi(2) + l.1[2].powi(2)).sqrt()).fold(0.0, f64::max).max(1e-9);
    for (p, f) in &view.loads {
        let n = (f[0].powi(2) + f[1].powi(2) + f[2].powi(2)).sqrt();
        if let Some(s) = proj.to_screen(v3(*p)) {
            let l = 22.0 + 26.0 * (n / biggest) as f32;
            let tip = s - vec2(0.0, thick / 2.0);
            let tail = tip - vec2(0.0, l);
            let m = Color32::from_rgb(210, 40, 200);
            painter.line_segment([tail, tip], Stroke::new(2.5, m));
            painter.add(egui::Shape::convex_polygon(vec![tip, tip + vec2(-5.0, -9.0), tip + vec2(5.0, -9.0)], m, Stroke::NONE));
        }
    }
    // The colour key, bottom left (clear of the ribbon and the view cube), with the yield.
    let r = Rect::from_min_size(pos2(proj.rect.left() + 26.0, proj.rect.bottom() - 320.0), vec2(22.0, 180.0));
    let ink = Color32::from_gray(40);
    let bg = Rect::from_min_max(r.min - vec2(10.0, 34.0), pos2(r.left() + 112.0, r.max.y + 52.0));
    painter.rect_filled(bg, 6.0, Color32::from_rgba_unmultiplied(255, 255, 255, 215));
    for k in 0..40 {
        let f0 = k as f32 / 40.0;
        let band = Rect::from_min_max(pos2(r.left(), r.bottom() - r.height() * (f0 + 1.0 / 40.0)), pos2(r.right(), r.bottom() - r.height() * f0));
        painter.rect_filled(band, 0.0, crate::mold_ui::ramp(f0));
    }
    let unit = if o.channel == 1 { "mm" } else { "MPa" };
    painter.text(
        bg.min + vec2(6.0, 6.0),
        egui::Align2::LEFT_TOP,
        if o.channel == 1 { tr_label("Moved (mm)") } else { tr_label("Stress (MPa)") },
        egui::FontId::proportional(12.0),
        ink,
    );
    for k in 0..=6 {
        let f = k as f64 / 6.0;
        let y = r.bottom() - r.height() * f as f32;
        painter.text(
            pos2(r.right() + 5.0, y),
            egui::Align2::LEFT_CENTER,
            if o.channel == 1 { format!("{:.3}", top * f) } else { format!("{:.1}", top * f) },
            egui::FontId::monospace(11.0),
            ink,
        );
    }
    if o.channel == 0 {
        let red = Color32::from_rgb(220, 30, 30);
        let y = if view.yield_mpa <= top { r.bottom() - r.height() * (view.yield_mpa / top) as f32 } else { r.bottom() + 18.0 };
        painter.line_segment([pos2(r.left() - 8.0, y), pos2(r.left(), y)], Stroke::new(2.0, red));
        painter.text(
            pos2(r.left() - 8.0, r.bottom() + 30.0),
            egui::Align2::LEFT_CENTER,
            format!("{} {:.0}", tr_label("Yield"), view.yield_mpa),
            egui::FontId::proportional(12.0),
            red,
        );
    }
    painter.text(
        pos2(r.left() - 8.0, r.bottom() + 44.0),
        egui::Align2::LEFT_CENTER,
        format!("{} {scale:.0}×", tr_label("Bending shown")),
        egui::FontId::proportional(11.0),
        ink,
    );
    let _ = unit;
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Owner: a table frame worked out from the window's defaults, the result shown.
    #[test]
    fn the_frame_window_works_out_a_table() {
        let mut app = SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
        let r = app.run("frame.analyze", json!({"template": {"kind": "table", "length": 1200, "width": 600, "height": 800}, "section": {"type": "box", "b": 50, "h": 50, "t": 3.2}, "load": 500, "on": "middle"})).unwrap();
        assert!(r["safety"].as_f64().unwrap() > 0.0);
        assert!(app.session.frame_view.is_some());
        assert_eq!(number("50 mm"), Some(50.0));
        // The report: what went in, the verdict, the pictures, the feet.
        let mut w = FrameWindow::new();
        assert!(report(&app, &w, "2026-12-14").is_err(), "no report before a result");
        w.result = Some(r);
        w.ran = vec![("Load (kg)".into(), "500".into())];
        let pdf = report(&app, &w, "2026-12-14").unwrap();
        let t = String::from_utf8_lossy(&pdf);
        assert!(pdf.starts_with(b"%PDF"));
        for want in ["(Frame stress report)", "(500)", "(PASS", "(Foot 4", "(All the feet together)", "(Yield 245 MPa)"] {
            assert!(t.contains(want), "{want} missing");
        }
        assert_eq!(number("x"), None);
    }
}
