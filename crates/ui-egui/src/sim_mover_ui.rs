//! "Make It Move": the solids of any file (a customer's STEP) made to slide, turn, be carried or
//! carry, by clicking them. The window follows the selection; what it makes is tried at once.

use solidcraft_engine::Sel;
use solidcraft_engine::geom::Vec3;

use super::*;
use crate::dialogs_assembly::circle_of;

const KINDS: [(&str, &str); 4] =
    [("slide", "Slides (cylinder, rail)"), ("turn", "Turns (hinge, motor)"), ("part", "A part that is carried"), ("belt", "A conveyor")];
const WAYS: [&str; 6] = ["X", "-X", "Y", "-Y", "Z", "-Z"];
/// The direction choice after the six ways: from an edge or face.
const PICKED: usize = 7;

#[derive(Default)]
pub struct Mover {
    parts: Vec<String>,
    kind: usize,
    way: usize,
    /// The next click gives the direction, not a part.
    aim: bool,
    picked: Option<(Vec3, Vec3)>,
    stroke: String,
    against: usize,
    name: String,
    error: Option<String>,
    made: Option<Made>,
}

/// What the window made last, and the design it left.
struct Made {
    result: Value,
    doc: std::sync::Arc<solidcraft_engine::doc::Document>,
    /// Seconds it has been shown moving; none: standing still.
    trying: Option<f64>,
    in_steps: bool,
}

pub fn start(app: &mut SolveApp) {
    super::rest(app);
    (app.sim.step, app.sim.folded) = (0.0, true);
    app.sim.mover = Some(Mover::default());
}

/// The solids of a selected thing.
fn solids(app: &SolveApp, x: &Sel) -> Vec<String> {
    match x {
        Sel::Body { name } => vec![name.clone()],
        Sel::Face { body, .. } | Sel::Edge { body, .. } | Sel::Vertex { body, .. } => vec![body.clone()],
        Sel::Occurrence { path } => {
            let doc = &app.session.doc;
            let Some(top) = path.last().and_then(|id| doc.occurrences.iter().find(|o| o.id == *id)) else { return Vec::new() };
            let (mut all, mut todo) = (std::collections::BTreeSet::new(), vec![top.component]);
            while let Some(c) = todo.pop() {
                if all.insert(c) {
                    todo.extend(doc.occurrences.iter().filter(|o| o.parent == c).map(|o| o.component));
                }
            }
            app.session.model.state().bodies.iter().filter(|b| all.contains(&doc.model_body_component(b))).map(|b| b.name.clone()).collect()
        }
        _ => Vec::new(),
    }
}

/// Follows the clicks: a solid clicked with Ctrl comes in, or goes out when it was in.
fn follow(app: &mut SolveApp, m: &mut Mover) {
    let items = app.session.selection.clone();
    if m.aim {
        if let Some(x) = items.iter().rev().find(|x| matches!(x, Sel::Edge { .. } | Sel::Face { .. })) {
            match line_of(app, x) {
                Some(l) => (m.picked, m.way, m.error) = (Some(l), PICKED, None),
                None => m.error = Some(tr_label("That edge or face has no direction: pick a straight or round one").to_string()),
            }
            m.aim = false;
            select(app, &m.parts);
        }
        return;
    }
    if m.made.is_some() || items.iter().all(|x| matches!(x, Sel::Body { .. })) {
        if m.made.is_none() {
            m.parts = items.iter().flat_map(|x| solids(app, x)).collect();
        }
        return;
    }
    let mut parts: Vec<String> = Vec::new();
    for x in &items {
        let new = solids(app, x);
        let whole = matches!(x, Sel::Body { .. } | Sel::Occurrence { .. });
        for b in new {
            match parts.iter().position(|p| *p == b) {
                Some(i) if !whole => {
                    parts.remove(i);
                }
                Some(_) => {}
                None => parts.push(b),
            }
        }
    }
    select(app, &parts);
    m.parts = parts;
}

fn select(app: &mut SolveApp, parts: &[String]) {
    let items: Vec<Sel> = parts.iter().map(|n| Sel::Body { name: n.clone() }).collect();
    let _ = app.run("select.set", json!({"items": items}));
}

/// The line a picked edge or face gives: a point on it and its direction. A round one gives its
/// axis, a flat face the way it looks.
fn line_of(app: &SolveApp, x: &Sel) -> Option<(Vec3, Vec3)> {
    let st = app.session.world_state();
    match x {
        Sel::Edge { body, index, .. } => {
            let e = st.body(body)?.mesh().edges.get(*index).cloned()?;
            circle_of(&e).or_else(|| {
                let (a, b) = (*e.first()?, *e.last()?);
                let d = (b - a).normalized()?;
                // Edges run either way: the way that adds is the one people mean first.
                let most = [d.x, d.y, d.z].into_iter().max_by(|a, b| a.abs().total_cmp(&b.abs()))?;
                let d = if most < 0.0 { -d } else { d };
                e.iter().all(|p| (*p - a).cross(d).len() < 1e-3).then_some(((a + b) * 0.5, d))
            })
        }
        Sel::Face { .. } => crate::dialogs_assembly::snap_of(&app.session, x).map(|q| (q.at, q.z)),
        _ => None,
    }
}

/// `+Y`, or the numbers of a slanting one.
fn way_name(d: Vec3) -> String {
    let near = |i: usize| [Vec3::X, -Vec3::X, Vec3::Y, -Vec3::Y, Vec3::Z, -Vec3::Z].get(i).is_some_and(|w| w.dot(d) > 0.9999);
    WAYS.iter().enumerate().find(|(i, _)| near(*i)).map_or_else(|| format!("{:.2}, {:.2}, {:.2}", d.x, d.y, d.z), |(_, w)| choice_name(w).to_string())
}

/// An arrow over the view the way the parts will go (or the axis they turn about).
fn arrow(app: &SolveApp, ctx: &egui::Context, m: &Mover) {
    let Some(rect) = app.viewport.rect.filter(|_| !m.parts.is_empty() && m.kind != 2) else { return };
    if m.made.as_ref().is_some_and(|x| x.trying.is_some()) {
        return;
    }
    let way = match m.way {
        PICKED => m.picked.map(|x| x.1),
        i => i.checked_sub(1).and_then(|i| [Vec3::X, -Vec3::X, Vec3::Y, -Vec3::Y, Vec3::Z, -Vec3::Z].get(i).copied()),
    };
    let mut b = solidcraft_engine::geom::Aabb3::EMPTY;
    for x in app.session.world_state().bodies.iter().filter(|x| m.parts.contains(&x.name)) {
        b = b.union(&x.mesh().bounds());
    }
    let Some(way) = way.filter(|_| !b.is_empty()) else { return };
    let from = m.picked.filter(|_| m.way == PICKED && m.kind == 1).map_or(b.center(), |x| x.0);
    let proj = crate::viewport::projection(app, rect);
    let long = proj.cam.half_height() * 0.3;
    let (Some(a), Some(z)) = (proj.to_screen(from), proj.to_screen(from + way * long)) else { return };
    let ink = Tokens::get().warning;
    let p = ctx.layer_painter(egui::LayerId::background()).with_clip_rect(above_panel(app, rect));
    p.circle_filled(a, 4.0, ink);
    p.arrow(a, z - a, Stroke::new(3.0, ink));
    p.text(z, Align2::LEFT_BOTTOM, way_name(way), crate::fonts::semibold(14.0), ink);
}

/// What it can move on: (occurrence, name) of everything a joint already moves.
fn bases(app: &SolveApp) -> Vec<(u64, String)> {
    let doc = &app.session.doc;
    let mut out: Vec<(u64, String)> = Vec::new();
    for j in doc.assembly.joints.iter().filter(|j| !j.kind.dofs().is_empty()) {
        let id = j.b.occurrence;
        if let Some(o) = doc.occurrences.iter().find(|o| o.id == id).filter(|_| !out.iter().any(|x| x.0 == id)) {
            out.push((id, o.name.strip_suffix(":1").unwrap_or(&o.name).to_string()));
        }
    }
    out
}

fn params(app: &SolveApp, m: &Mover) -> Result<Value, String> {
    let kind = KINDS.get(m.kind).map_or("slide", |k| k.0);
    let mut p = json!({"bodies": m.parts, "kind": kind});
    if !m.name.trim().is_empty() {
        p["name"] = json!(m.name.trim());
    }
    if kind == "part" {
        return Ok(p);
    }
    match (m.way, m.picked) {
        (PICKED, Some((at, d))) => {
            p["direction"] = json!([d.x, d.y, d.z]);
            if kind == "turn" {
                p["at"] = json!([at.x, at.y, at.z]);
            }
        }
        (i, _) => {
            if let Some(w) = i.checked_sub(1).and_then(|i| WAYS.get(i)) {
                p["direction"] = json!(w);
            }
        }
    }
    if kind != "belt" {
        if !m.stroke.trim().is_empty() {
            let x: f64 = m.stroke.trim().parse().map_err(|_| format!("{}: {}", tr_label("Stroke"), tr_label("type a number")))?;
            p["stroke"] = json!(x);
        }
        if let Some((id, _)) = m.against.checked_sub(1).and_then(|i| bases(app).into_iter().nth(i)) {
            p["against"] = json!(id);
        }
    }
    Ok(p)
}

/// Makes it, or makes it again as the window now says.
fn make(app: &mut SolveApp, m: &mut Mover) {
    let p = match params(app, m) {
        Ok(p) => p,
        Err(e) => {
            m.error = Some(e);
            return;
        }
    };
    super::rest(app);
    let again = m.made.take();
    if let Some(old) = &again {
        if !std::sync::Arc::ptr_eq(&old.doc, &app.session.doc) {
            m.error = Some(tr_label("The design has changed since: undo to there, or make another one").to_string());
            m.made = again;
            return;
        }
        let _ = app.run("edit.undo", json!({}));
    }
    match app.run("sim.mover", p) {
        Ok(result) => {
            m.error = None;
            let trying = result["joint"].is_string().then_some(0.0);
            m.made = Some(Made { result, doc: app.session.doc.clone(), trying, in_steps: false });
            crate::browser::fold_components(app, true);
        }
        Err(e) => {
            let e = e.strip_prefix("invalid parameters for `sim.mover`: ").unwrap_or(&e);
            m.error = Some(tr_label(e).to_string());
            if again.is_some() {
                let _ = app.run("edit.redo", json!({}));
                m.made = again;
            }
        }
    }
}

/// Shows the mover going out and back on a copy of the design.
fn try_it(app: &mut SolveApp, m: &mut Mover, ctx: &egui::Context) {
    let Some(made) = m.made.as_mut() else { return };
    let (Some(t), Some(joint)) = (made.trying.as_mut(), made.result["joint"].as_str()) else { return };
    if !std::sync::Arc::ptr_eq(&made.doc, &app.session.doc) {
        made.trying = None;
        return;
    }
    *t += f64::from(ctx.input(|i| i.stable_dt).min(0.1));
    let share = 0.5 - 0.5 * (*t * std::f64::consts::TAU / 3.0).cos();
    let mut player = app.sim.player.take().unwrap_or_else(|| {
        let mut t = app.session.scratch();
        t.pending_moves.clear();
        Box::new(t)
    });
    let (moves, _) = app.sim.saved.get_or_insert_with(|| (app.session.pending_moves.clone(), app.session.visibility.clone())).clone();
    let to = made.result["stroke"].as_f64().unwrap_or(0.0) * share;
    match player.execute("joint.drive", &json!({"joint": joint, "value": to})) {
        Ok(_) => display(app, &player, moves),
        Err(e) => {
            m.error = Some(e.to_string());
            made.trying = None;
        }
    }
    app.sim.player = Some(player);
    ctx.request_repaint();
}

/// The mover's way out and back, at the end of the job's steps.
fn add_steps(app: &mut SolveApp, m: &mut Mover) {
    let Some(made) = m.made.as_mut() else { return };
    let (Some(joint), Some(stroke)) = (made.result["joint"].as_str().map(str::to_string), made.result["stroke"].as_f64()) else { return };
    // About 250 mm or 120° a second, never a blink.
    let time = ((stroke / if made.result["kind"] == "turn" { 120.0 } else { 250.0 }).max(0.5) * 10.0).round() / 10.0;
    let name = |out: bool| format!("{joint} {}", if out { "out" } else { "back" });
    let new = [json!({"name": name(true), "move": joint, "to": stroke, "time": time}), json!({"name": name(false), "move": joint, "to": 0, "time": time})];
    super::rest(app);
    let program: Vec<Value> = current(app).filter(|m| !m.program.is_empty()).and_then(|m| serde_json::from_str(&m.program).ok()).unwrap_or_default();
    // A new program's own waiting step makes room.
    let blank = program.len() == 1 && program.iter().all(|x| x.get("wait").is_some());
    let steps: Vec<Value> = program.iter().filter(|_| !blank).cloned().chain(new).collect();
    let mut p = json!({"steps": steps});
    if let Some(id) = current(app).filter(|m| !m.program.is_empty()).map(|m| m.id) {
        p["study"] = json!(id);
    }
    match app.run("sim.program", p) {
        Ok(r) => {
            if let Some(id) = r["study"].as_u64() {
                open(app, id);
            }
            (made.in_steps, made.trying, made.doc) = (true, None, app.session.doc.clone());
            (app.sim.playing, app.sim.folded) = (true, false);
        }
        Err(e) => m.error = Some(e),
    }
}

pub fn show(app: &mut SolveApp, ctx: &egui::Context) {
    let Some(mut m) = app.sim.mover.take() else { return };
    // Another tool or tab has taken over.
    if app.dialog.is_some() || app.tool.is_some() || app.ui.tab != TAB || app.home.open {
        super::rest(app);
        app.sim.folded = false;
        return;
    }
    follow(app, &mut m);
    let bases = bases(app);
    let (mut go, mut flip, mut steps, mut next) = (false, false, false, false);
    let title = tr_label("Make It Move");
    // Beside the machine, not over it.
    let view = above_panel(app, crate::shell::content_rect(app, app.viewport.rect.unwrap_or_else(|| ctx.content_rect())));
    let at = pos2(view.right() - 118.0, view.top() + 10.0);
    let window = ui_kit::Window::new(egui::Id::new(("sc_sim_mover", m.made.is_some())), "drive", title).cards(1.75).placed(Align2::RIGHT_TOP, at);
    let closed = window.show_body(ctx, |ui| {
        let count = crate::i18n::format("sim.solids_picked", &[("count", &m.parts.len().to_string())]);
        ui_kit::text(ui, &if m.parts.is_empty() { tr_label("1. Click the parts that move together (Ctrl-click for more)").to_string() } else { count }, ui_kit::Text::Note("sim_mover_parts"));
        if m.made.is_none() && !m.parts.is_empty() {
            let group = ui_kit::button(ui, tr_label("Take its whole group"), ui_kit::Button::Small)
                .on_hover_text(tr_label("Every solid in the same component of the file"));
            crate::scenario::publish_target("sim:mover:group", group.rect);
            if group.clicked() {
                let doc = &app.session.doc;
                let st = app.session.model.state();
                let homes: std::collections::BTreeSet<u64> =
                    st.bodies.iter().filter(|b| m.parts.contains(&b.name)).map(|b| doc.model_body_component(b)).collect();
                m.parts = st.bodies.iter().filter(|b| homes.contains(&doc.model_body_component(b))).map(|b| b.name.clone()).collect();
                select(app, &m.parts);
            }
        }
        // Once made, only what is still wanted: how far, which way round, and on.
        let made = m.made.is_some();
        if !made {
            choice_row(ui, tr_label("2. It"), "sim_mover_kind", &mut m.kind, &KINDS.map(|k| tr_label(k.1)));
        }
        let kind = KINDS.get(m.kind).map_or("", |k| k.0);
        if kind != "part" && !made {
            let mut names = vec![tr_label(if kind == "belt" { "Its long side" } else { "Found from its round faces" })];
            names.extend(WAYS.map(choice_name));
            let picked = m.picked.map(|(_, d)| format!("{} ({})", tr_label("The picked edge or face"), way_name(d)));
            names.extend(picked.as_deref());
            m.way = m.way.min(names.len() - 1);
            choice_row(ui, tr_label(if kind == "turn" { "Turns about" } else { "Direction" }), "sim_mover_way", &mut m.way, &names);
            let label = if m.aim { "Now click a straight or round edge, or a face…" } else { "Direction from an edge or face…" };
            let aim = ui_kit::button(ui, tr_label(label), ui_kit::Button::Small);
            crate::scenario::publish_target("sim:mover:aim", aim.rect);
            if aim.clicked() {
                m.aim = !m.aim;
                if m.aim {
                    let _ = app.run("select.set", json!({"items": []}));
                } else {
                    select(app, &m.parts);
                }
            }
        }
        if matches!(kind, "slide" | "turn") {
            go |= hint_row(ui, tr_label(if kind == "turn" { "How far (°)" } else { "Stroke (mm)" }), &mut m.stroke, if kind == "turn" { "90" } else { "50" });
            let mut names = vec![tr_label("What stands still")];
            names.extend(bases.iter().map(|b| b.1.as_str()));
            m.against = m.against.min(names.len() - 1);
            if names.len() > 1 && !made {
                choice_row(ui, tr_label("Rides on"), "sim_mover_on", &mut m.against, &names);
            }
        }
        if !made {
            go |= ui_kit::text_row(ui, tr_label("Name"), &mut m.name, tr_label("automatic")).0;
        }
        if let Some(e) = &m.error {
            ui_kit::text(ui, e, ui_kit::Text::Error("sim_mover_error"));
        }
        ui.add_space(6.0);
        if !made || matches!(kind, "slide" | "turn") {
            let press = ui_kit::wide_primary_button(ui, tr_label(if made { "Apply the change" } else { "Make it move" }));
            crate::scenario::publish_target("sim:mover:make", press.rect);
            go |= press.clicked();
        }
        let Some(made) = m.made.as_mut() else { return };
        ui.add_space(6.0);
        let name = [&made.result["joint"], &made.result["component"], &made.result["conveyor"]].into_iter().find_map(Value::as_str).unwrap_or_default();
        let done = match kind {
            "part" => "✔ {name} can now be picked and carried in the steps",
            "belt" => "✔ {name} now carries the parts on it",
            _ => "✔ {name} moves",
        };
        ui_kit::text(ui, &tr_label(done).replace("{name}", name), ui_kit::Text::Note("sim_mover_done"));
        if made.result["joint"].is_string() {
            ui.horizontal_wrapped(|ui| {
                let on = made.trying.is_some();
                if ui_kit::button(ui, tr_label(if on { "Stop" } else { "Try it" }), ui_kit::Button::Small).clicked() {
                    made.trying = if on { None } else { Some(0.0) };
                    if on {
                        super::rest(app);
                    }
                }
                let turn = ui_kit::button(ui, tr_label("The other way"), ui_kit::Button::Small);
                crate::scenario::publish_target("sim:mover:flip", turn.rect);
                flip = turn.clicked();
                if !made.in_steps {
                    let add = ui_kit::button(ui, tr_label("Add out and back to the steps"), ui_kit::Button::Small);
                    crate::scenario::publish_target("sim:mover:steps", add.rect);
                    steps = add.clicked();
                }
            });
        }
        let another = ui_kit::button(ui, tr_label("Make another"), ui_kit::Button::Normal);
        crate::scenario::publish_target("sim:mover:next", another.rect);
        next = another.clicked();
    });
    arrow(app, ctx, &m);
    if flip && let Some(made) = &m.made {
        let v = |k: &str| solidcraft_engine::params::vec3(&made.result[k]);
        if let (Some(d), Some(at)) = (v("direction"), v("at")) {
            (m.picked, m.way, go) = (Some((at, -d)), PICKED, true);
        }
    }
    if go {
        make(app, &mut m);
    }
    if steps {
        add_steps(app, &mut m);
    }
    if next {
        super::rest(app);
        (app.sim.step, app.sim.folded) = (0.0, true);
        let _ = app.run("select.set", json!({"items": []}));
        m = Mover { kind: m.kind, ..Mover::default() };
    }
    if closed {
        super::rest(app);
        app.sim.folded = false;
        return;
    }
    try_it(app, &mut m, ctx);
    app.sim.mover = Some(m);
}
