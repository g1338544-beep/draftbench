//! What a simulation says about a part being made (owner: "I want to see the steel being drawn,
//! the plastic flowing"): dots and labels on the part, and a card with what the colours mean and
//! the numbers of the moment, over the view, in the presentation and in its video. The part
//! itself is drawn with the model (`viewport::build_scene`) from `Session::work_view`.

use egui::{Align2, Color32, Pos2, Rect, Stroke, pos2, vec2};
use serde_json::{Value, json};
use solidcraft_engine::Sel;
use solidcraft_engine::doc::mold;
use solidcraft_engine::geom::Vec3;

use super::{Names, number_row, pick_row};

use crate::i18n::tr_label;
use crate::ui_kit::choice_row;
use crate::viewport::Proj;
use crate::{SolveApp, ui_kit};

pub(super) const SHEETS: &[&str] = &["spcc", "sphc", "secc", "spfh590", "sus304", "sus430", "al1100", "al5052", "brass", "copper"];
pub(super) const PLASTICS: &[&str] = &["pp", "abs", "pc", "pa66", "pa66_gf30", "pom", "hdpe", "ps", "pmma"];

const INK: Color32 = Color32::from_rgb(245, 247, 250);
const SOFT: Color32 = Color32::from_rgb(180, 192, 206);
const SHADE: Color32 = Color32::from_rgba_premultiplied(16, 21, 29, 222);

fn rgb(c: [u8; 3]) -> Color32 {
    Color32::from_rgb(c[0], c[1], c[2])
}

pub(super) fn material_name(id: &str) -> &'static str {
    mold::sheet_material(id).map(|m| m.name).or_else(|| mold::mold_material(id).map(|m| m.name)).unwrap_or("")
}

/// What a forming or filling is done to: the part picked, or the only solid there is.
pub(super) fn given(app: &SolveApp, command: &str) -> Result<Value, String> {
    if !matches!(command, "sim.forming" | "sim.filling" | "sim.bending" | "sim.cutting") {
        return Ok(json!({}));
    }
    for x in &app.session.selection {
        match x {
            Sel::Body { name } => return Ok(json!({"body": name})),
            Sel::Face { body, .. } | Sel::Edge { body, .. } | Sel::Vertex { body, .. } => return Ok(json!({"body": body})),
            Sel::Occurrence { path } if path.len() == 1 => return Ok(json!({"component": path.first()})),
            _ => {}
        }
    }
    match app.session.model.state().bodies.as_slice() {
        [one] => Ok(json!({"body": one.name})),
        _ => Err(tr_label("Click the part first, then this command").into()),
    }
}

/// The rows of a `form` or `fill` step; true when something changed.
pub(super) fn rows(ui: &mut egui::Ui, kind: &str, id: &str, v: &mut Value) -> bool {
    let list = if kind == "fill" { PLASTICS } else { SHEETS };
    let was = list.iter().position(|m| v["material"].as_str() == Some(m)).unwrap_or(0);
    let mut at = was;
    choice_row(ui, tr_label("Material"), &format!("{id}_material"), &mut at, &list.iter().map(|m| material_name(m)).collect::<Vec<_>>());
    if at != was {
        v["material"] = json!(list.get(at));
        return true;
    }
    false
}

fn triple(p: Vec3) -> [f64; 3] {
    [p.x, p.y, p.z].map(|x| (x * 1000.0).round() / 1000.0)
}

/// The edges selected in the view as one line, each joined to the end it is nearest to.
pub(super) fn picked_seam(app: &SolveApp) -> Vec<[f64; 3]> {
    let st = app.session.world_state();
    let mut out: Vec<Vec3> = Vec::new();
    for x in &app.session.selection {
        let Sel::Edge { body, index, .. } = x else { continue };
        let Some(e) = st.body(body).and_then(|b| b.mesh().edges.get(*index).cloned()).filter(|e| e.len() > 1) else { continue };
        let (Some(a), Some(b)) = (e.first().copied(), e.last().copied()) else { continue };
        let back = match (out.first(), out.last()) {
            (Some(s), Some(t)) => {
                // The first edge may have been taken the wrong way round.
                if s.dist(a).min(s.dist(b)) < t.dist(a).min(t.dist(b)) {
                    out.reverse();
                }
                out.last().is_some_and(|t| t.dist(b) < t.dist(a))
            }
            _ => false,
        };
        let line: Vec<Vec3> = if back { e.into_iter().rev().collect() } else { e };
        out.extend(line);
    }
    out.truncate(2000);
    out.into_iter().map(triple).collect()
}

/// The points selected in the view, a face's with the way it looks.
pub(super) fn picked_spots(app: &SolveApp) -> Vec<([f64; 3], Option<[f64; 3]>)> {
    let st = app.session.world_state();
    let spot = |x: &Sel| match x {
        Sel::Vertex { point, .. } => Some((triple(*point), None)),
        Sel::Face { body, index, point } => {
            let m = st.body(body)?.mesh();
            let tri = m.triangles.iter().zip(&m.tri_face).filter(|(_, f)| **f as usize == *index).filter_map(|(t, _)| m.tri(t));
            let near = tri.min_by(|a, b| {
                let d = |t: &[Vec3; 3]| ((t[0] + t[1] + t[2]) / 3.0).dist(*point);
                d(a).total_cmp(&d(b))
            })?;
            let n = (near[1] - near[0]).cross(near[2] - near[0]).normalized()?;
            Some((triple(*point), Some(triple(n))))
        }
        _ => None,
    };
    app.session.selection.iter().filter_map(spot).collect()
}

/// The rows of a `weld` step.
pub(super) fn weld_rows(ui: &mut egui::Ui, n: &Names, id: &str, v: &mut Value) -> bool {
    let mut changed = pick_row(ui, "Welded part", &format!("{id}_part"), &mut v["weld"], &n.parts);
    let points = v["along"].as_array().map_or(0, Vec::len);
    let length: f64 = v["along"]
        .as_array()
        .into_iter()
        .flat_map(|l| l.windows(2))
        .filter_map(|w| Some(solidcraft_engine::params::vec3(&w[0])?.dist(solidcraft_engine::params::vec3(&w[1])?)))
        .sum();
    let text = if points < 2 { tr_label("Click the edges of the seam in the view, then this button").to_string() } else { format!("{} {length:.0} mm", tr_label("Seam:")) };
    ui_kit::text(ui, &text, ui_kit::Text::Note("sim_seam"));
    let press = ui_kit::button(ui, tr_label("Seam from the picked edges"), ui_kit::Button::Enabled(n.seam.len() > 1));
    crate::scenario::publish_target("sim:seam", press.rect);
    if press.clicked() {
        v["along"] = json!(n.seam);
        changed = true;
    }
    changed |= tool_row(ui, n, "Torch", id, "torch", v);
    for (k, label, first) in [("size", "Weld size (mm)", 4.0), ("time", "Time (s)", 3.0)] {
        if v.get(k).is_none_or(Value::is_null) {
            v[k] = json!(first);
        }
        changed |= number_row(ui, label, egui::Id::new((id, k)), &mut v[k]);
    }
    changed
}

/// A tool that may be left out.
fn tool_row(ui: &mut egui::Ui, n: &Names, label: &str, id: &str, key: &str, v: &mut Value) -> bool {
    let given = v[key].as_str().unwrap_or_default().to_string();
    let was = n.parts.iter().position(|p| super::same(p, &given)).map_or(0, |i| i + 1);
    let mut at = was;
    let mut list = vec![tr_label("None")];
    list.extend(n.parts.iter().map(|p| p.strip_suffix(":1").unwrap_or(p)));
    choice_row(ui, tr_label(label), &format!("{id}_{key}"), &mut at, &list);
    if at == was {
        return false;
    }
    if let Some(o) = v.as_object_mut() {
        // Its point is found again from the tool itself.
        o.remove("tip");
        match at.checked_sub(1).and_then(|i| n.parts.get(i)) {
            Some(p) => o.insert(key.into(), json!(p)),
            None => o.remove(key),
        };
    }
    true
}

/// The rows of a `check` step.
pub(super) fn check_rows(ui: &mut egui::Ui, n: &Names, id: &str, v: &mut Value) -> bool {
    let mut changed = pick_row(ui, "Checked part", &format!("{id}_part"), &mut v["check"], &n.parts);
    changed |= tool_row(ui, n, "Gauge", id, "gauge", v);
    if v.get("each").is_none_or(Value::is_null) {
        v["each"] = json!(1.0);
    }
    changed |= number_row(ui, "Time a point (s)", egui::Id::new((id, "each")), &mut v["each"]);
    ui_kit::text(ui, tr_label("Click a face of a fixture block that looks at the part, then + Gap"), ui_kit::Text::Note("sim_points"));
    let press = ui_kit::button(ui, tr_label("+ Gap at the picked faces"), ui_kit::Button::Enabled(n.spots.iter().any(|s| s.1.is_some())));
    crate::scenario::publish_target("sim:gap", press.rect);
    if press.clicked() {
        let count = v["points"].as_array().map_or(0, Vec::len);
        let new = n.spots.iter().filter_map(|(at, way)| way.map(|w| (at, w))).enumerate();
        let new: Vec<Value> = new.map(|(i, (at, w))| json!({"name": format!("Gap {}", count + i + 1), "what": "gap", "at": at, "toward": w, "nominal": 3, "tol": 0.5})).collect();
        if !v["points"].is_array() {
            v["points"] = json!([]);
        }
        if let Some(l) = v["points"].as_array_mut() {
            l.extend(new);
            changed = true;
        }
    }
    let mut gone = None;
    for (i, p) in v["points"].as_array_mut().into_iter().flatten().enumerate() {
        ui_kit::divider(ui, &format!("{id}_{i}"));
        let mut name = p["name"].clone();
        if number_row(ui, "Name", egui::Id::new((id, i, "name")), &mut name) {
            p["name"] = json!(name.as_str().map_or_else(|| name.to_string(), str::to_string));
            changed = true;
        }
        for (k, label, first) in [("nominal", "Should be (mm)", 3.0), ("tol", "± (mm)", 0.5)] {
            if p.get(k).is_none_or(Value::is_null) {
                p[k] = json!(first);
            }
            changed |= number_row(ui, label, egui::Id::new((id, i, k)), &mut p[k]);
        }
        if ui_kit::button(ui, tr_label("Remove"), ui_kit::Button::Small).clicked() {
            gone = Some(i);
        }
    }
    if let (Some(i), Some(l)) = (gone, v["points"].as_array_mut()) {
        l.remove(i);
        changed = true;
    }
    changed
}

/// The rows of a `bend`, a `cut` or an `air` step beside its part, material and time.
pub(super) fn shop_rows(ui: &mut egui::Ui, kind: &str, id: &str, v: &mut Value) -> bool {
    match kind {
        "bend" => {
            if v.get("nth").is_none_or(Value::is_null) {
                v["nth"] = json!(1);
            }
            let changed = number_row(ui, "Which bend (1, 2, …)", egui::Id::new((id, "nth")), &mut v["nth"]);
            // Counted, not measured.
            if let Some(n) = v["nth"].as_f64().filter(|n| *n >= 1.0) {
                v["nth"] = json!(n.round() as u64);
            }
            changed
        }
        "cut" => {
            let mut at = usize::from(v["station"].as_str() != Some("pierce"));
            let was = at;
            choice_row(ui, tr_label("Station"), &format!("{id}_station"), &mut at, &[tr_label("Pierce the holes"), tr_label("Blank the part")]);
            if at != was {
                v["station"] = json!(["pierce", "blank"][at.min(1)]);
            }
            at != was
        }
        _ => {
            let mut at = usize::from(v["out"] == json!(false));
            let was = at;
            choice_row(ui, tr_label("The air pushes the rod"), &format!("{id}_out"), &mut at, &[tr_label("Out"), tr_label("In")]);
            if at != was {
                v["out"] = json!(at == 0);
            }
            at != was
        }
    }
}

/// Dots and labels on the parts, and the card in the view's lower left corner. The presentation
/// puts the card in its own place.
pub(crate) fn overlay(app: &SolveApp, p: &egui::Painter, proj: &Proj) {
    let Some(view) = app.session.work_view.clone() else { return };
    let showing = super::present::active(app);
    let u = if showing { (proj.rect.height() / 40.0).clamp(9.0, 60.0) * 0.62 } else { 11.0 };
    let font = crate::fonts::semibold(u * 1.15);
    // The light of the arc, over everything near it.
    for a in &view.arcs {
        let (Some(c), Some(e)) = (proj.to_screen(*a), proj.to_screen(*a + app.cam.up_dir() * 26.0)) else { continue };
        let size = (e - c).length().clamp(10.0, 260.0);
        for (f, k) in [(1.0, 10u8), (0.72, 18), (0.48, 34), (0.28, 70), (0.14, 170)] {
            p.circle_filled(c, size * f, Color32::from_rgba_premultiplied(k, (f32::from(k) * 0.95) as u8, (f32::from(k) * 0.8) as u8, k / 2));
        }
        p.circle_filled(c, size * 0.07, Color32::WHITE);
    }
    for s in &view.spots {
        let Some(at) = proj.to_screen(s.at) else { continue };
        let r = if s.label.is_empty() { u * 0.28 } else { u * 0.42 };
        p.circle(at, r, rgb(s.colour), Stroke::new((u * 0.1).max(1.0), Color32::BLACK));
        if s.label.is_empty() {
            continue;
        }
        let text = if s.value.is_empty() { tr_label(&s.label).to_string() } else { format!("{}  {}", tr_label(&s.label), s.value) };
        let g = p.layout_no_wrap(text, font.clone(), INK);
        let to = at + vec2(u * 2.2, -u * 2.2);
        let plate = Rect::from_min_size(pos2(to.x, to.y - g.size().y - u * 0.5), g.size() + vec2(u * 1.2, u * 0.5));
        p.line_segment([at, plate.left_bottom()], Stroke::new((u * 0.12).max(1.0), rgb(s.colour)));
        p.rect_filled(plate, u * 0.35, SHADE);
        p.galley(plate.min + vec2(u * 0.6, u * 0.25), g, INK);
    }
    if !showing {
        let rect = crate::shell::content_rect(app, proj.rect);
        legend(app, p, pos2(rect.left() + 10.0, rect.bottom() - 10.0), u);
    }
}

/// The card with its lower left corner at `corner`, letters `u` high.
pub(super) fn legend(app: &SolveApp, p: &egui::Painter, corner: Pos2, u: f32) {
    let Some(l) = app.session.work_view.as_ref().and_then(|w| w.legend.as_ref()) else { return };
    let (line, w) = (u * 1.75, u * 25.0);
    let (small, bold) = (egui::FontId::proportional(u * 1.05), crate::fonts::semibold(u * 1.1));
    let inner = w - u * 1.6;
    let verdict = l.verdict.as_ref().map(|(k, text)| {
        let c = [Color32::from_rgb(110, 220, 130), Color32::from_rgb(250, 200, 70), Color32::from_rgb(255, 120, 100)][usize::from((*k).min(2))];
        p.layout(tr_label(text).to_string(), bold.clone(), c, inner)
    });
    let h = u * 1.4 + line * (if l.ramp.is_empty() { 1.1 } else { 2.6 } + l.rows.len() as f32 + l.dots.len() as f32) + verdict.as_ref().map_or(0.0, |g| g.size().y + u * 0.6);
    let r = Rect::from_min_size(pos2(corner.x, corner.y - h), vec2(w, h));
    p.rect_filled(r, u * 0.6, SHADE);
    let (left, right) = (r.left() + u * 0.8, r.right() - u * 0.8);
    let mut y = r.top() + u * 0.7 + line * 0.5;
    p.text(pos2(left, y), Align2::LEFT_CENTER, tr_label(l.title), crate::fonts::semibold(u * 1.25), INK);
    y += line * 0.65;
    if l.ramp.is_empty() {
        y += line * 0.45;
    } else {
    let mut bar = egui::Mesh::default();
    let n = l.ramp.len().max(2) - 1;
    for (i, c) in l.ramp.iter().enumerate() {
        let x = left + (right - left) * i as f32 / n as f32;
        let k = bar.vertices.len() as u32;
        bar.colored_vertex(pos2(x, y), rgb(*c));
        bar.colored_vertex(pos2(x, y + u * 0.8), rgb(*c));
        if i > 0 {
            bar.add_triangle(k - 2, k - 1, k);
            bar.add_triangle(k - 1, k, k + 1);
        }
    }
    p.add(egui::Shape::mesh(bar));
    y += u * 0.8 + line * 0.5;
    p.text(pos2(left, y), Align2::LEFT_CENTER, &l.low, small.clone(), SOFT);
    p.text(pos2(right, y), Align2::RIGHT_CENTER, &l.high, small.clone(), SOFT);
    y += line;
    }
    for (name, value) in &l.rows {
        p.text(pos2(left, y), Align2::LEFT_CENTER, tr_label(name), small.clone(), SOFT);
        p.text(pos2(right, y), Align2::RIGHT_CENTER, value, bold.clone(), INK);
        y += line;
    }
    for (c, text) in &l.dots {
        p.circle(pos2(left + u * 0.4, y), u * 0.35, rgb(*c), Stroke::new(1.0, Color32::BLACK));
        p.text(pos2(left + u * 1.3, y), Align2::LEFT_CENTER, tr_label(text), small.clone(), INK);
        y += line;
    }
    if let Some(g) = verdict {
        p.galley(pos2(left, y - line * 0.5 + u * 0.4), g, INK);
    }
}
