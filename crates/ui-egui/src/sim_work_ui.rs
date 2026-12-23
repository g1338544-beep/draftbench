//! What a simulation says about a part being made (owner: "I want to see the steel being drawn,
//! the plastic flowing"): dots and labels on the part, and a card with what the colours mean and
//! the numbers of the moment, over the view, in the presentation and in its video. The part
//! itself is drawn with the model (`viewport::build_scene`) from `Session::work_view`.

use egui::{Align2, Color32, Pos2, Rect, Stroke, pos2, vec2};
use serde_json::{Value, json};
use solidcraft_engine::Sel;
use solidcraft_engine::doc::mold;

use crate::i18n::tr_label;
use crate::ui_kit::choice_row;
use crate::viewport::Proj;
use crate::SolveApp;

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
    if !matches!(command, "sim.forming" | "sim.filling") {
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
    let list = if kind == "form" { SHEETS } else { PLASTICS };
    let was = list.iter().position(|m| v["material"].as_str() == Some(m)).unwrap_or(0);
    let mut at = was;
    choice_row(ui, tr_label("Material"), &format!("{id}_material"), &mut at, &list.iter().map(|m| material_name(m)).collect::<Vec<_>>());
    if at != was {
        v["material"] = json!(list.get(at));
        return true;
    }
    false
}

/// Dots and labels on the parts, and the card in the view's lower left corner. The presentation
/// puts the card in its own place.
pub(crate) fn overlay(app: &SolveApp, p: &egui::Painter, proj: &Proj) {
    let Some(view) = app.session.work_view.clone() else { return };
    let showing = super::present::active(app);
    let u = if showing { (proj.rect.height() / 40.0).clamp(9.0, 60.0) * 0.62 } else { 11.0 };
    let font = crate::fonts::semibold(u * 1.15);
    for s in &view.spots {
        let Some(at) = proj.to_screen(s.at) else { continue };
        let r = if s.label.is_empty() { u * 0.28 } else { u * 0.42 };
        p.circle(at, r, rgb(s.colour), Stroke::new((u * 0.1).max(1.0), Color32::BLACK));
        if s.label.is_empty() {
            continue;
        }
        let text = if s.value.is_empty() { tr_label(s.label).to_string() } else { format!("{}  {}", tr_label(s.label), s.value) };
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
    let verdict = l.verdict.map(|(k, text)| {
        let c = [Color32::from_rgb(110, 220, 130), Color32::from_rgb(250, 200, 70), Color32::from_rgb(255, 120, 100)][usize::from(k.min(2))];
        p.layout(tr_label(text).to_string(), bold.clone(), c, inner)
    });
    let h = u * 1.4 + line * (2.6 + l.rows.len() as f32 + l.dots.len() as f32) + verdict.as_ref().map_or(0.0, |g| g.size().y + u * 0.6);
    let r = Rect::from_min_size(pos2(corner.x, corner.y - h), vec2(w, h));
    p.rect_filled(r, u * 0.6, SHADE);
    let (left, right) = (r.left() + u * 0.8, r.right() - u * 0.8);
    let mut y = r.top() + u * 0.7 + line * 0.5;
    p.text(pos2(left, y), Align2::LEFT_CENTER, tr_label(l.title), crate::fonts::semibold(u * 1.25), INK);
    y += line * 0.65;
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
