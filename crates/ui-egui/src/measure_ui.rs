//! What Measure picks (owner: "it only takes the face; let me choose hole to hole or edge to
//! edge, and make it easy"): a row of buttons for the kind of measurement, what to click next in
//! words, holes taken by a click anywhere in them, and the edges and flat faces of mesh parts
//! (STL, OBJ, GLB), which the kernel knows only as one face.

use std::sync::Arc;

use egui::{Color32, Pos2, Stroke};
use serde_json::{Map, Value, json};
use solidcraft_engine::Sel;
use solidcraft_engine::cmd::measure_facets::{Facets, facets};
use solidcraft_engine::doc::ModelState;
use solidcraft_engine::geom::{Mesh, Vec3};

use crate::SolveApp;
use crate::dialogs::Kind;
use crate::i18n::tr_label;
use crate::selection::{CURVES, EDGES, FACES, PROFILES, SelInput, VERTICES};
use crate::theme::Tokens;
use crate::ui_kit;
use crate::viewport::{Hit, Proj, polyline_mid};

const KEY: &str = "measure_mode";
const POINTS: u64 = 1;
pub(crate) const HOLES: u64 = 3;

/// The kinds of measurement: its button, what it takes, and what to click first and second.
const MODES: [(&str, u16, &str, &str); 5] = [
    (
        "Anything",
        FACES | EDGES | VERTICES | CURVES | PROFILES,
        "Click a corner, an edge, a hole or a face: its own size shows at once",
        "Click another one for the distance between them",
    ),
    ("Point to point", VERTICES, "Click the first corner, middle of an edge or centre", "Click the second point"),
    ("Edge to edge", EDGES | CURVES, "Click the first edge", "Click the second edge"),
    ("Hole to hole", EDGES, "Click in the first hole", "Click in the second hole"),
    ("Face to face", FACES, "Click the first face", "Click the second face"),
];

fn of(extra: &Map<String, Value>) -> u64 {
    extra.get(KEY).and_then(Value::as_u64).filter(|m| *m < MODES.len() as u64).unwrap_or(0)
}

/// The kind of measurement chosen (0: anything).
pub(crate) fn mode(app: &SolveApp) -> u64 {
    app.dialog.as_ref().filter(|d| matches!(d.kind, Kind::Measure { .. })).map_or(0, |d| of(&d.extra))
}

pub(crate) fn takes_points(extra: &Map<String, Value>) -> bool {
    matches!(of(extra), 0 | POINTS)
}

/// The buttons, and what to click next.
pub(crate) fn modes(ui: &mut egui::Ui, extra: &mut Map<String, Value>, inputs: &mut [SelInput], result: Option<&Value>) {
    let now = of(extra);
    let mut pick = now;
    let half = (ui.available_width() - 6.0) / 2.0;
    let t = Tokens::get();
    let one = |ui: &mut egui::Ui, i: usize, width: f32, pick: &mut u64| {
        let Some(m) = MODES.get(i) else { return };
        let b = egui::Button::selectable(now == i as u64, egui::RichText::new(tr_label(m.0)).font(crate::fonts::semibold(t.font_label))).frame_when_inactive(true);
        let r = ui.add_sized(egui::vec2(width, 28.0), b);
        crate::scenario::publish_target(&format!("measure:mode:{i}"), r.rect);
        if r.clicked() {
            *pick = i as u64;
        }
    };
    one(ui, 0, half * 2.0 + 6.0, &mut pick);
    for row in [[1, 2], [3, 4]] {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            for i in row {
                one(ui, i, half, &mut pick);
            }
        });
    }
    if pick != now {
        extra.insert(KEY.into(), json!(pick));
        if let Some(inp) = inputs.first_mut() {
            inp.items.clear();
        }
    }
    if let (Some(inp), Some(m)) = (inputs.first_mut(), MODES.get(pick as usize)) {
        inp.accept = m.1;
        let picked = result.and_then(|r| r["items"].as_array()).map_or(0, Vec::len).min(inp.items.len());
        ui.add_space(4.0);
        if picked < 2 {
            ui_kit::text(ui, tr_label(if picked == 0 { m.2 } else { m.3 }), ui_kit::Text::Hint("measure"));
        }
    }
}

/// The face number a measurement knows a mesh body's triangle by: its flat face, from 1.
pub(crate) fn face_of(m: &Arc<Mesh>, triangle: usize) -> Option<usize> {
    facets(m)?.face.get(triangle).map(|f| *f as usize + 1)
}

/// The found edges' segments that show within `px` of `pos`.
pub(crate) fn segments_near(f: &Facets, proj: &Proj, pos: Pos2, px: f32) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    for (ei, e) in f.edges.iter().enumerate() {
        let mut last: Option<Pos2> = None;
        for (i, p) in e.iter().enumerate() {
            let at = proj.to_screen(*p);
            if let (Some(a), Some(b)) = (last, at) {
                let r = egui::Rect::from_two_pos(a, b).expand(px);
                if r.contains(pos) {
                    out.push((ei, i - 1));
                }
            }
            last = at;
        }
    }
    out
}

/// The hole or round edge the pointer is in or on: the smallest, and of two alike the nearer.
pub(crate) fn hole_under(app: &SolveApp, proj: &Proj, pos: Pos2, st: &ModelState, visible: &dyn Fn(Vec3) -> bool) -> Option<Hit> {
    let (eye, ray) = proj.ray(pos);
    let mut best: Option<(f64, f64, Hit)> = None;
    for b in st.bodies.iter().filter(|b| app.session.body_visible(&b.name)) {
        let m = b.mesh();
        let found = facets(&m);
        let edges = found.as_ref().map_or(&m.edges, |f| &f.edges);
        for (ei, e) in edges.iter().enumerate() {
            if e.len() < 5 || (found.is_none() && !m.edge_pickable(ei)) {
                continue;
            }
            let Some(c) = crate::sketch3d::edge_circle_centre(e) else { continue };
            let (Some(p), Some(q)) = (e.first().copied(), e.get(e.len() / 3).copied()) else { continue };
            let Some(n) = (p - c).cross(q - c).normalized() else { continue };
            let r = p.dist(c);
            // Where the pointer goes through the hole's plane; seen from the side, its rim.
            let den = n.dot(ray);
            let at = (den.abs() > 1e-3).then(|| eye + ray * (n.dot(c - eye) / den));
            let inside = at.is_some_and(|x| x.dist(c) <= r && visible(x));
            let on = || {
                e.windows(2).any(|w| {
                    let (Some(a), Some(b)) = (proj.to_screen(w[0]), proj.to_screen(w[1])) else { return false };
                    crate::viewport::seg_dist(pos, a, b) < 9.0 && visible(w[0])
                })
            };
            if !inside && !on() {
                continue;
            }
            let depth = (c - eye).dot(ray);
            let better = best.as_ref().is_none_or(|(br, bd, _)| r < br * (1.0 - 1e-4) || (r < br * (1.0 + 1e-4) && depth < *bd));
            if better {
                best = Some((r, depth, Hit::Edge { body: b.name.clone(), index: ei, mid: polyline_mid(e) }));
            }
        }
    }
    best.map(|x| x.2)
}

/// Marks what is picked or under the pointer where the model has nothing of its own to light up:
/// a mesh body's edges and faces, and the centres of holes.
pub(crate) fn overlay(app: &SolveApp, p: &egui::Painter, proj: &Proj) {
    let Some(d) = app.dialog.as_ref().filter(|d| matches!(d.kind, Kind::Measure { .. })) else { return };
    let t = Tokens::get();
    let hover = app.viewport.hover.as_ref().and_then(crate::viewport::hit_sel);
    let picked = d.inputs.first().map(|i| i.items.as_slice()).unwrap_or(&[]);
    let holes = of(&d.extra) == HOLES;
    let st = crate::open_meshing::shown_world(app);
    for (sel, colour) in hover.iter().map(|s| (s, t.hover_profile_edge)).chain(picked.iter().map(|s| (s, t.manipulator))) {
        match sel {
            Sel::Edge { body, index, .. } => {
                let Some(m) = st.body(body).map(|b| b.mesh()) else { continue };
                let found = facets(&m);
                let Some(e) = found.as_ref().map_or(&m.edges, |f| &f.edges).get(*index) else { continue };
                if found.is_some() || holes {
                    let line: Vec<Pos2> = e.iter().filter_map(|q| proj.to_screen(*q)).collect();
                    p.add(egui::Shape::line(line, Stroke::new(3.0, colour)));
                }
                if holes && let Some(c) = crate::sketch3d::edge_circle_centre(e).and_then(|c| proj.to_screen(c)) {
                    p.circle(c, 4.0, colour, Stroke::new(1.0, Color32::WHITE));
                }
            }
            Sel::Face { body, index, .. } if *index > 0 => {
                let Some(m) = st.body(body).map(|b| b.mesh()) else { continue };
                let Some(f) = facets(&m) else { continue };
                let mut shape = egui::Mesh::default();
                for tri in f.triangles(&m, (*index - 1) as u32).take(20_000) {
                    let [Some(a), Some(b), Some(c)] = tri.map(|q| proj.to_screen(q)) else { continue };
                    let k = shape.vertices.len() as u32;
                    for q in [a, b, c] {
                        shape.colored_vertex(q, colour.gamma_multiply(0.4));
                    }
                    shape.add_triangle(k, k + 1, k + 2);
                }
                p.add(egui::Shape::mesh(shape));
            }
            Sel::Vertex { point, .. } => {
                if let Some(c) = proj.to_screen(*point) {
                    p.circle(c, 5.0, colour, Stroke::new(1.5, Color32::WHITE));
                }
            }
            _ => {}
        }
    }
}
