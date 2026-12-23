//! The SIM tab's panel (owner: "simulate every step, managed better than SolidWorks' Motion
//! Study"): under the 3D view, the job's steps in order on the left, a timeline with a row for
//! every joint, carried part and sensor in the middle, and the picked step's values on the right.
//! What it shows while it plays is display only: the study is played on a copy of the design and
//! the design put back when the panel closes, another tab opens or a command starts.
//!
//! The UI only runs commands (`sim.program`, `sim.report`, the machines of `sim.*`).

use std::collections::BTreeMap;

use egui::{Align2, Color32, FontId, Rect, Sense, Stroke, StrokeKind, pos2, vec2};
use serde_json::{Value, json};
use solidcraft_engine::Session;
use solidcraft_engine::doc::Mat;
use solidcraft_engine::doc::motion::{CarryBy, MotionStudy};

use crate::i18n::tr_label;
use crate::theme::Tokens;
use crate::ui_kit::{Container, Surface, choice_row, hint_row};
use crate::{SolveApp, ui_kit};

#[path = "sim_live_ui.rs"]
mod live;
#[path = "sim_mover_ui.rs"]
mod mover;
#[path = "sim_present_ui.rs"]
pub(crate) mod present;
#[path = "sim_work_ui.rs"]
pub(crate) mod work;

pub const TAB: &str = "SIM";
/// The panel's height, and its two side columns.
const HEIGHT: f32 = 268.0;
const LIST: f32 = 272.0;
const EDIT: f32 = 284.0;
const ROW: f32 = 18.0;
const SPEEDS: [f64; 6] = [0.1, 0.25, 0.5, 1.0, 2.0, 4.0];

/// The host's recorder of a part of the window: `start` with where it is (left, top, width and
/// height as fractions of the window) and the file's name, `stop` ends and saves it.
pub struct VideoRecorder {
    pub start: Box<dyn Fn([f32; 4], &str) -> Result<(), String>>,
    pub stop: Box<dyn Fn() -> Result<(), String>>,
}

/// A video being made: what the panel goes back to afterwards.
struct Video {
    looping: bool,
    folded: bool,
    /// When recording began (none: the view is still taking its size), and when the job ended.
    began: Option<f64>,
    ended: Option<f64>,
}

/// Seconds the first and the last picture of a video stay.
const VIDEO_HOLD: f64 = 1.0;

/// The panel's state.
pub struct SimUi {
    /// The study shown (its id); none: the design's first.
    study: Option<u64>,
    step: f64,
    playing: bool,
    looping: bool,
    speed: usize,
    folded: bool,
    /// The design played (the study's copy), for `for_doc`.
    player: Option<Box<Session>>,
    for_doc: Option<std::sync::Arc<solidcraft_engine::doc::Document>>,
    /// The step shown now, and what the design showed before.
    shown: Option<f64>,
    saved: Option<(BTreeMap<u64, Mat>, solidcraft_engine::Visibility)>,
    /// Where the panel was drawn this frame.
    panel: Option<Rect>,
    report: Option<Value>,
    /// Whole cycles played since the counters were zeroed.
    laps: usize,
    counters_closed: bool,
    live: live::LiveUi,
    mover: Option<mover::Mover>,
    pub(crate) present: present::Present,
    picked: Option<usize>,
    /// A video being made of the job played once.
    video: Option<Video>,
    /// The program being edited.
    program: Vec<Value>,
    /// The joints' values the program starts from: (joint, values).
    rest: Vec<(u64, Vec<f64>)>,
    error: Option<String>,
    form: Option<Form>,
}

impl Default for SimUi {
    fn default() -> Self {
        SimUi {
            study: None,
            step: 0.0,
            playing: false,
            looping: true,
            speed: 3,
            folded: false,
            player: None,
            for_doc: None,
            shown: None,
            saved: None,
            panel: None,
            report: None,
            laps: 0,
            video: None,
            counters_closed: false,
            live: live::LiveUi::default(),
            mover: None,
            present: present::Present::default(),
            picked: None,
            program: Vec::new(),
            rest: Vec::new(),
            error: None,
            form: None,
        }
    }
}

// ---- Forms: a machine, a sensor ----

enum Field {
    Num(&'static str, &'static str, &'static str),
    Point(&'static str, &'static str, &'static str),
    /// Points in a row: `x, y; x, y; …`.
    Path(&'static str, &'static str, &'static str),
    Text(&'static str, &'static str),
    Choice(&'static str, &'static str, &'static [&'static str]),
}

/// A command's window: its fields and what is typed in them.
struct Form {
    command: &'static str,
    text: Vec<String>,
    pick: Vec<usize>,
    error: Option<String>,
    /// What it is done to, picked before (merged into the command's parameters).
    given: Value,
}

fn fields(command: &str) -> Option<&'static [Field]> {
    use Field::*;
    Some(match command {
        "sim.conveyor" => &[
            Choice("kind", "Kind", &["belt", "roller", "chain", "curve"]),
            Point("at", "Start (x, y, z)", "0, 0, 200"),
            Choice("direction", "Direction", &["X", "-X", "Y", "-Y"]),
            Num("length", "Length", "600"),
            Num("width", "Width", "120"),
            Num("height", "Height", "200"),
            Choice("turn", "Curve turns", &["left", "right"]),
            Text("name", "Name"),
        ],
        "sim.robot" => &[
            Point("at", "Foot (x, y, z)", "0, 0, 0"),
            Choice("facing", "Facing", &["X", "-X", "Y", "-Y"]),
            Num("reach", "Reach", "900"),
            Num("part_width", "Part width", "50"),
            Num("part_height", "Part height", "40"),
            Text("name", "Name"),
        ],
        "sim.machine" => &[
            Point("at", "Front, on the floor (x, y, z)", "560, 0, 0"),
            Choice("facing", "Door looks", &["-X", "X", "Y", "-Y"]),
            Num("width", "Width", "640"),
            Num("depth", "Depth", "520"),
            Num("height", "Height", "900"),
            Text("name", "Name"),
        ],
        "sim.fence" => &[
            Path("points", "Corners (x, y; x, y; …)", "-450, -340; -450, 340"),
            Num("height", "Height", "1000"),
            Num("floor", "Floor height", "0"),
            Text("name", "Name"),
        ],
        "sim.rack" => &[
            Point("at", "First corner (x, y, z)", "-1000, 800, 0"),
            Choice("along", "Along", &["X", "Y"]),
            Num("columns", "Columns", "4"),
            Num("levels", "Levels", "4"),
            Num("cell_width", "Cell width", "200"),
            Num("cell_height", "Cell height", "180"),
            Num("depth", "Depth", "200"),
            Text("name", "Name"),
        ],
        // Only asked when a robot does the job (`start`).
        "sim.auto" => &[
            Point("place", "Place point (x, y, z)", "0, 480, 340"),
            Point("step", "Next part this much further (x, y, z)", "0, 0, 0"),
            Num("speed", "Speed (mm/s)", "220"),
        ],
        "sim.gantry" => &[
            Point("pick", "Pick point (x, y, z)", "0, 0, 240"),
            Point("place", "Place point (x, y, z)", "0, 330, 240"),
            Num("part_width", "Part width", "50"),
            Num("part_height", "Part height", "40"),
            Num("lift", "Lift", "100"),
            Text("name", "Name"),
        ],
        "sim.sensor" => &[
            Point("at", "Sensor at (x, y, z)", "25, -95, 220"),
            Point("direction", "Beam direction", "0, 1, 0"),
            Num("range", "Range", "190"),
            Text("name", "Name"),
        ],
        "sim.press" => &[
            Point("at", "Die top (x, y, z)", "0, 0, 120"),
            Num("length", "Blank length", "120"),
            Num("width", "Blank width", "90"),
            Num("depth", "Draw depth", "25"),
            Num("thickness", "Thickness", "2"),
            Text("name", "Name"),
        ],
        "sim.mold" => &[
            Point("at", "Parting face (x, y, z)", "0, 0, 150"),
            Num("diameter", "Diameter", "60"),
            Num("depth", "Depth", "40"),
            Num("wall", "Wall thickness", "2.5"),
            Text("name", "Name"),
        ],
        "sim.forming" => &[
            Choice("material", "Material", work::SHEETS),
            Choice("punch", "The punch goes", &["auto", "-Z", "Z", "X", "-X", "Y", "-Y"]),
            Num("time", "Time (s)", "3"),
            Choice("show", "Show", &["tools", "part"]),
        ],
        "sim.filling" => &[Choice("material", "Material", work::PLASTICS), Num("time", "Time (s)", "5")],
        "sim.bending" => &[Choice("material", "Material", work::SHEETS), Num("time", "Time a bend (s)", "4")],
        "sim.cutting" => &[Choice("material", "Material", work::SHEETS), Num("time", "Time a stroke (s)", "2.5")],
        "sim.actuator" => &[
            Choice("kind", "Kind", &["double", "single", "spring"]),
            Point("at", "Base top (x, y, z)", "0, 0, 0"),
            Num("bore", "Bore", "40"),
            Num("rod", "Rod diameter", "16"),
            Num("stroke", "Stroke", "80"),
            Num("pressure", "Air pressure (MPa)", "0.5"),
            Num("time", "Time a stroke (s)", "1.2"),
            Text("name", "Name"),
        ],
        "sim.weld_jig" => &[Point("at", "Base top (x, y, z)", "0, 0, 0"), Text("name", "Name")],
        "sim.check_fixture" => &[Point("at", "Base top (x, y, z)", "0, 0, 0"), Text("name", "Name")],
        "sim.example" => &[Choice("kind", "Example", &["line", "cell", "press", "mold", "bend", "cut", "weld", "check", "cylinder", "spring"])],
        _ => return None,
    })
}

/// A choice's value as people read it.
fn choice_name(v: &str) -> &'static str {
    match v {
        "belt" => tr_label("Belt"),
        "roller" => tr_label("Rollers"),
        "chain" => tr_label("Chain"),
        "curve" => tr_label("Curve, rollers"),
        "left" => tr_label("Left"),
        "right" => tr_label("Right"),
        "cell" => tr_label("Robot cell with a machine"),
        "line" => tr_label("Conveyor, sensor and gripper"),
        "press" => tr_label("Stamping press"),
        "mold" => tr_label("Injection mold"),
        "weld" => tr_label("Welding jig"),
        "check" => tr_label("Checking fixture (CF)"),
        "bend" => tr_label("Bracket on a press brake"),
        "cut" => tr_label("Plate pierced and blanked"),
        "cylinder" => tr_label("Air cylinder, cut open"),
        "spring" => tr_label("Compression spring"),
        "double" => tr_label("Air both ways"),
        "single" => tr_label("Air out, spring back"),
        "X" => "+X",
        "-X" => "-X",
        "Y" => "+Y",
        "-Y" => "-Y",
        "Z" => "+Z",
        "-Z" => "-Z",
        "auto" => tr_label("Automatic"),
        "tools" => tr_label("With punch and die, cut in half"),
        "part" => tr_label("The part alone"),
        v => work::material_name(v),
    }
}

/// `start(id)` for the SIM tab's commands: opens their form or the panel. True when it was one.
pub fn start(app: &mut SolveApp, id: &str) -> bool {
    rest(app);
    let joints = &app.session.doc.assembly.joints;
    let robot = joints.iter().any(|j| j.name.ends_with(" J6")) && !joints.iter().any(|j| j.name.ends_with(" Travel"));
    if let Some(f) = fields(id).filter(|_| id != "sim.auto" || robot) {
        let given = match work::given(app, id) {
            Ok(v) => v,
            Err(e) => {
                app.set_status(e, true);
                return true;
            }
        };
        let command = solidcraft_engine::find_command(id).map_or("sim.example", |c| c.id);
        let text = f
            .iter()
            .map(|f| match f {
                Field::Num(_, _, d) | Field::Point(_, _, d) | Field::Path(_, _, d) => (*d).to_string(),
                _ => String::new(),
            })
            .collect();
        app.sim.form = Some(Form { command, text, pick: vec![0; f.len()], error: None, given });
    } else if id == "sim.program" {
        app.sim.folded = false;
        new_program(app);
    } else if id == "sim.report" {
        app.sim.folded = false;
        make_report(app);
    } else if id == "sim.mover" {
        mover::start(app);
    } else if id == "sim.present" {
        present::ask(app);
    } else if id == "sim.live" {
        app.sim.folded = false;
        live::open(app);
    } else if id == "sim.auto" {
        app.sim.folded = false;
        match app.run(id, json!({})) {
            Ok(r) => {
                if let Some(study) = r["study"].as_u64() {
                    open(app, study);
                }
            }
            Err(e) => app.set_status(e, true),
        }
    } else {
        return false;
    }
    app.home.open = false;
    app.ui.tab = TAB.into();
    true
}

fn form_params(f: &Form) -> Result<Value, String> {
    let mut p = f.given.as_object().cloned().unwrap_or_default();
    for ((field, text), pick) in fields(f.command).unwrap_or(&[]).iter().zip(&f.text).zip(&f.pick) {
        let text = text.trim();
        match field {
            Field::Num(k, label, _) => {
                let x: f64 = text.parse().map_err(|_| format!("{}: {}", tr_label(label), tr_label("type a number")))?;
                p.insert((*k).into(), json!(x));
            }
            Field::Point(k, label, _) => {
                let v: Vec<f64> = text.split([',', ' ']).filter(|x| !x.is_empty()).map_while(|x| x.parse().ok()).collect();
                if v.len() != 3 {
                    return Err(format!("{}: {}", tr_label(label), tr_label("type three numbers: x, y, z")));
                }
                // No step: the parts leave on the conveyor.
                if *k != "step" || v.iter().any(|x| *x != 0.0) {
                    p.insert((*k).into(), json!(v));
                }
            }
            Field::Path(k, label, _) => {
                let v: Vec<Vec<f64>> = text
                    .split(';')
                    .filter(|x| !x.trim().is_empty())
                    .map(|x| x.split([',', ' ']).filter(|x| !x.is_empty()).map_while(|x| x.parse().ok()).collect())
                    .collect();
                if v.len() < 2 || v.iter().any(|x| x.len() != 2) {
                    return Err(format!("{}: {}", tr_label(label), tr_label("type two or more points: x, y; x, y")));
                }
                p.insert((*k).into(), json!(v));
            }
            Field::Text(k, _) if !text.is_empty() => {
                p.insert((*k).into(), json!(text));
            }
            Field::Text(..) => {}
            Field::Choice(k, _, list) => {
                p.insert((*k).into(), json!(list.get(*pick)));
            }
        }
    }
    if let Some(x) = p.remove("show") {
        p.insert("tools".into(), json!(x == "tools"));
    }
    Ok(Value::Object(p))
}

fn show_form(app: &mut SolveApp, ctx: &egui::Context) {
    let Some(mut f) = app.sim.form.take() else { return };
    let title = tr_label(solidcraft_engine::find_command(f.command).map_or("Simulation", |c| c.label));
    let mut go = false;
    let closed = ui_kit::Window::new(egui::Id::new("sc_sim_form"), solidcraft_engine::find_command(f.command).map_or("compute", |c| c.icon), title).cards(2.6).show_body(ctx, |ui| {
        for (i, field) in fields(f.command).unwrap_or(&[]).iter().enumerate() {
            let (Some(text), Some(pick)) = (f.text.get_mut(i), f.pick.get_mut(i)) else { continue };
            let top = ui.cursor().top();
            match field {
                Field::Num(_, label, d) | Field::Point(_, label, d) | Field::Path(_, label, d) => go |= hint_row(ui, tr_label(label), text, d),
                // A name is no expression: no units are offered for it.
                Field::Text(_, label) => go |= ui_kit::text_row(ui, tr_label(label), text, "").0,
                Field::Choice(_, label, list) => {
                    let names: Vec<&str> = list.iter().map(|v| choice_name(v)).collect();
                    choice_row(ui, tr_label(label), &format!("sim_form_{i}"), pick, &names);
                }
            }
            crate::scenario::publish_handle(&format!("sim:form:{i}"), pos2(ui.max_rect().right() - 60.0, 0.5 * (top + ui.cursor().top())));
        }
        if let Some(e) = &f.error {
            ui_kit::text(ui, e, ui_kit::Text::Error("sim_form_error"));
        }
        ui.add_space(6.0);
        let make = ui_kit::wide_primary_button(ui, tr_label("Make it"));
        crate::scenario::publish_target("sim:make", make.rect);
        go |= make.clicked();
    });
    if go {
        match form_params(&f).and_then(|p| app.run(f.command, p)) {
            Ok(r) => {
                if let Some(id) = r.get("study").and_then(Value::as_u64) {
                    open(app, id);
                }
                if f.command == "sim.example" {
                    look_in(app, r["name"].as_str().map_or("", |n| if n == "Robot cell" { "cell" } else { "" }));
                }
                // A machine's many bodies stay folded in the Browser until they are wanted.
                crate::browser::fold_components(app, true);
                app.fit_view();
                // The tools round a part, and the blank it came from, are bigger than it is.
                if let Some((_, bounds, _)) = &mut app.pending_fit
                    && let Some(id) = r.get("study").and_then(Value::as_u64)
                {
                    let all = solidcraft_engine::cmd::sim_shop::reach(&app.session, id);
                    if !all.is_empty() {
                        *bounds = bounds.union(&all);
                    }
                }
                // Made to be watched: it plays at once, over nothing selected.
                if matches!(f.command, "sim.forming" | "sim.filling" | "sim.bending" | "sim.cutting" | "sim.actuator") {
                    app.session.selection.clear();
                    app.sim.playing = true;
                }
                return;
            }
            Err(e) => f.error = Some(e),
        }
    }
    if !closed {
        app.sim.form = Some(f);
    }
}

/// The robot cell is seen from its open side.
fn look_in(app: &mut SolveApp, kind: &str) {
    if kind == "cell" {
        (app.cam.yaw, app.cam.pitch) = (2.5, 0.62);
    }
}

// ---- The study shown ----

fn current(app: &SolveApp) -> Option<&MotionStudy> {
    let studies = &app.session.doc.assembly.studies;
    app.sim.study.and_then(|id| studies.iter().find(|m| m.id == id)).or(studies.first())
}

/// Shows study `id` from its start.
fn open(app: &mut SolveApp, id: u64) {
    rest(app);
    app.sim.study = Some(id);
    app.sim.laps = 0;
    app.sim.step = 0.0;
    app.sim.picked = None;
    app.sim.report = None;
    app.sim.error = None;
    load(app);
}

/// Takes the shown study's program in for editing.
fn load(app: &mut SolveApp) {
    app.sim.program = current(app).and_then(|m| serde_json::from_str(&m.program).ok()).unwrap_or_default();
    app.sim.rest = app.session.doc.assembly.joints.iter().map(|j| (j.id, j.values.clone())).collect();
    app.sim.for_doc = Some(app.session.doc.clone());
    app.sim.player = None;
}

/// The design as it is again: nothing of the simulation shown, playing stopped.
pub fn rest(app: &mut SolveApp) {
    app.sim.playing = false;
    app.sim.shown = None;
    app.sim.player = None;
    app.sim.live.stop();
    app.session.work_view = None;
    if let Some((moves, visibility)) = app.sim.saved.take() {
        app.session.pending_moves = moves;
        app.session.visibility = visibility;
        app.session.revision += 1;
    }
}

/// Shows the study at its step.
/// Shows the design as copy `player` stands.
fn display(app: &mut SolveApp, player: &Session, mut moves: BTreeMap<u64, Mat>) {
    for o in &player.doc.occurrences {
        if app.session.doc.occurrences.iter().any(|b| b.id == o.id && b.transform != o.transform) {
            moves.insert(o.id, o.transform);
        }
    }
    app.session.pending_moves = moves;
    app.session.work_view = player.work_view.clone();
    app.session.visibility.hidden_occurrences = player.visibility.hidden_occurrences.clone();
    // The joints' marks would cover the machine while it runs.
    app.session.visibility.hidden_joints = app.session.doc.assembly.joints.iter().map(|j| j.id).collect();
    app.session.revision += 1;
}

fn pose(app: &mut SolveApp) {
    let Some(m) = current(app).cloned() else { return };
    let step = app.sim.step.clamp(0.0, f64::from(m.steps));
    if app.sim.shown == Some(step) {
        return;
    }
    let mut player = app.sim.player.take().unwrap_or_else(|| {
        let mut t = app.session.scratch();
        t.pending_moves.clear();
        Box::new(t)
    });
    let (base_moves, base) = app.sim.saved.get_or_insert_with(|| (app.session.pending_moves.clone(), app.session.visibility.clone())).clone();
    player.visibility.hidden_occurrences = base.hidden_occurrences;
    match player.execute("motion.play", &json!({"study": m.id, "step": step, "quiet": true})) {
        Ok(_) => {
            display(app, &player, base_moves);
        }
        Err(e) => {
            app.sim.error = Some(e.to_string());
            app.sim.playing = false;
        }
    }
    app.sim.player = Some(player);
    app.sim.shown = Some(step);
}

// ---- Editing the program ----

fn new_program(app: &mut SolveApp) {
    match app.run("sim.program", json!({"steps": [{"name": tr_label("Start"), "wait": 1}]})) {
        Ok(r) => {
            if let Some(id) = r["study"].as_u64() {
                open(app, id);
                app.sim.picked = Some(0);
            }
        }
        Err(e) => app.set_status(e, true),
    }
}

/// Makes the study again from the edited program, staying at the step being looked at.
fn rebuild(app: &mut SolveApp, program: Vec<Value>) {
    let Some(id) = current(app).map(|m| m.id) else { return };
    let (step, picked, joints) = (app.sim.step, app.sim.picked, app.sim.rest.clone());
    rest(app);
    match app.run("sim.program", json!({"study": id, "steps": program})) {
        Ok(_) => {
            open(app, id);
            app.sim.step = step;
            app.sim.rest = joints;
        }
        Err(e) => {
            // The edit stays on screen with why it can't be; the study is as it was.
            app.sim.program = program;
            app.sim.error = Some(e);
        }
    }
    app.sim.picked = picked;
}

/// The joints moved since the simulation started, as a step that takes them there; the joints go
/// back to where the simulation starts.
fn record(app: &mut SolveApp) {
    let end: BTreeMap<(u64, usize), f64> =
        current(app).map(|m| m.keys.iter().filter_map(|k| k.points.last().map(|p| ((k.joint, k.index), p.1))).collect()).unwrap_or_default();
    let start = app.sim.rest.clone();
    let (mut moves, mut back) = (Vec::new(), Vec::new());
    for j in &app.session.doc.assembly.joints {
        let was = start.iter().find(|r| r.0 == j.id).map(|r| r.1.clone()).unwrap_or_default();
        for (i, v) in j.values.iter().enumerate() {
            let first = was.get(i).copied().unwrap_or(0.0);
            let from = end.get(&(j.id, i)).copied().unwrap_or(first);
            let shown = if j.kind.is_angle(i) { v.to_degrees() } else { *v };
            if (v - first).abs() > 1e-6 && (v - from).abs() > 1e-6 {
                moves.push(json!({"move": j.name, "index": i, "to": (shown * 1000.0).round() / 1000.0, "time": 1.0}));
            }
        }
        if was.iter().zip(&j.values).any(|(a, b)| (a - b).abs() > 1e-9) {
            let q: Vec<Value> = was
                .iter()
                .enumerate()
                .map(|(i, v)| if j.kind.is_angle(i) { json!(format!("{} deg", v.to_degrees())) } else { json!(format!("{v} mm")) })
                .collect();
            back.push((j.id, q));
        }
    }
    let step = match moves.len() {
        0 => {
            app.sim.error = Some(tr_label("Move a joint first (drag the part, or Drive Joint), then press Record.").to_string());
            return;
        }
        1 => moves.remove(0),
        _ => json!({"together": moves}),
    };
    for (id, q) in back {
        if let Err(e) = app.run("joint.drive", json!({"joint": id, "values": q})) {
            app.sim.error = Some(e);
            return;
        }
    }
    let mut program = app.sim.program.clone();
    let at = app.sim.picked.map_or(program.len(), |i| (i + 1).min(program.len()));
    program.insert(at, step);
    app.sim.picked = Some(at);
    rebuild(app, program);
}

/// The kinds of step, by the key that makes one.
const KINDS: [(&str, &str); 18] = [
    ("move", "Move a joint"),
    ("reach", "Robot goes to"),
    ("convey", "Conveyor moves parts"),
    ("pick", "Pick: the part goes with"),
    ("release", "Release the part"),
    ("swap", "Turn a part into another"),
    ("show", "Show a part"),
    ("hide", "Hide a part"),
    ("wait", "Wait"),
    ("together", "At the same time"),
    ("sequence", "One after another"),
    ("form", "Form the sheet"),
    ("fill", "Fill with plastic"),
    ("weld", "Weld a seam"),
    ("check", "Check on a fixture"),
    ("bend", "Bend the sheet"),
    ("cut", "Pierce or blank the sheet"),
    ("air", "Air in a cylinder"),
];

fn kind_of(v: &Value) -> usize {
    KINDS.iter().position(|(k, _)| v.get(*k).is_some()).unwrap_or(8)
}

struct Names {
    joints: Vec<String>,
    parts: Vec<String>,
    sensors: Vec<String>,
    /// The robots' hands.
    hands: Vec<String>,
    /// The line along the edges selected in the view, and the points and faces selected there.
    seam: Vec<[f64; 3]>,
    spots: Vec<([f64; 3], Option<[f64; 3]>)>,
}

fn names(app: &SolveApp) -> Names {
    let doc = &app.session.doc;
    Names {
        joints: doc.assembly.joints.iter().filter(|j| !j.kind.dofs().is_empty()).map(|j| j.name.clone()).collect(),
        parts: doc.occurrences.iter().filter(|o| o.parent == 0).map(|o| o.name.clone()).collect(),
        sensors: doc.assembly.sensors.iter().map(|x| x.name.clone()).collect(),
        hands: doc
            .assembly
            .joints
            .iter()
            .filter(|j| j.name.ends_with(" J6"))
            .filter_map(|j| doc.occurrences.iter().find(|o| o.id == j.b.occurrence))
            .map(|o| o.name.clone())
            .collect(),
        seam: work::picked_seam(app),
        spots: work::picked_spots(app),
    }
}

fn blank_step(kind: usize, n: &Names) -> Value {
    let (joint, part) = (n.joints.first().cloned().unwrap_or_default(), n.parts.first().cloned().unwrap_or_default());
    match KINDS.get(kind).map_or("wait", |k| k.0) {
        "move" => json!({"move": joint, "to": 10, "time": 1.0}),
        "convey" => json!({"convey": part, "along": [1, 0, 0], "distance": 100, "speed": 200}),
        "reach" => json!({"reach": n.hands.first().cloned().unwrap_or(part), "to": [500, 0, 300], "time": 1.0}),
        "sequence" => json!({"sequence": [{"wait": 0.5}, {"wait": 0.5}]}),
        "pick" => json!({"pick": part, "by": n.parts.last().cloned().unwrap_or_default()}),
        "release" => json!({"release": part}),
        "swap" => json!({"swap": [part, n.parts.last().cloned().unwrap_or_default()]}),
        "show" => json!({"show": part}),
        "hide" => json!({"hide": part}),
        "form" => json!({"form": part, "material": "spcc", "time": 1.5}),
        "fill" => json!({"fill": part, "material": "pp", "time": 3.0}),
        "weld" => json!({"weld": part, "along": [], "size": 4, "time": 3.0}),
        "check" => json!({"check": part, "points": [], "each": 1.0}),
        "bend" => json!({"bend": part, "nth": 1, "material": "spcc", "time": 4.0}),
        "cut" => json!({"cut": part, "station": "blank", "material": "spcc", "time": 2.5}),
        "together" => json!({"together": [{"wait": 0.5}, {"wait": 0.5}]}),
        _ => json!({"wait": 1.0}),
    }
}

/// A component as its occurrence is named (`Ram` is `Ram:1`).
fn same(name: &str, given: &str) -> bool {
    name == given || name.strip_suffix(":1") == Some(given)
}

/// A dropdown of `list` for the text at `v`; true when another was picked.
fn pick_row(ui: &mut egui::Ui, label: &str, id: &str, v: &mut Value, list: &[String]) -> bool {
    let given = match &*v {
        Value::Array(a) => a.first().and_then(Value::as_str).unwrap_or_default(),
        v => v.as_str().unwrap_or_default(),
    };
    let was = list.iter().position(|n| same(n, given));
    let mut at = was.unwrap_or(0);
    let shown: Vec<&str> = list.iter().map(|n| n.strip_suffix(":1").unwrap_or(n)).collect();
    choice_row(ui, tr_label(label), id, &mut at, &shown);
    if (Some(at) != was && was.is_some()) || (was.is_none() && at != 0) {
        *v = json!(list.get(at));
        return true;
    }
    false
}

fn number_row(ui: &mut egui::Ui, label: &str, id: egui::Id, v: &mut Value) -> bool {
    let now = v.as_f64().map_or_else(|| v.as_str().unwrap_or_default().to_string(), |x| format!("{}", (x * 1000.0).round() / 1000.0));
    // Typed text is kept until Enter or another field takes over.
    let mut text = ui.data(|d| d.get_temp::<(String, String)>(id)).filter(|(was, _)| *was == now).map_or_else(|| now.clone(), |x| x.1);
    let top = ui.cursor().top();
    let enter = hint_row(ui, tr_label(label), &mut text, "");
    crate::scenario::publish_handle(&format!("sim:field:{label}"), pos2(ui.max_rect().right() - 40.0, 0.5 * (top + ui.cursor().top())));
    let done = enter || (text != now && ui.memory(|m| m.focused().is_none()));
    if done && text != now {
        ui.data_mut(|d| d.remove::<(String, String)>(id));
        *v = text.trim().parse::<f64>().map_or_else(|_| json!(text.trim()), |x| json!(x));
        return true;
    }
    ui.data_mut(|d| d.insert_temp(id, (now, text)));
    false
}

/// A point typed as `x, y, z`; true when it changed.
fn point_row(ui: &mut egui::Ui, label: &str, id: egui::Id, v: &mut Value) -> bool {
    let now = v.as_array().into_iter().flatten().map(shown).collect::<Vec<_>>().join(", ");
    let mut text = json!(now);
    if !number_row(ui, label, id, &mut text) {
        return false;
    }
    let p: Vec<f64> = text.as_str().unwrap_or_default().split([',', ' ']).filter(|x| !x.is_empty()).map_while(|x| x.parse().ok()).collect();
    if p.len() != 3 {
        return false;
    }
    *v = json!(p);
    true
}

const WAYS: [(&str, [i64; 3]); 6] =
    [("+X", [1, 0, 0]), ("-X", [-1, 0, 0]), ("+Y", [0, 1, 0]), ("-Y", [0, -1, 0]), ("+Z", [0, 0, 1]), ("-Z", [0, 0, -1])];

/// The rows of one step; true when something in it changed.
fn step_form(ui: &mut egui::Ui, n: &Names, v: &mut Value, id: &str) -> bool {
    let mut changed = false;
    let was = kind_of(v);
    let mut kind = was;
    let kinds: Vec<&str> = KINDS.iter().map(|k| tr_label(k.1)).collect();
    choice_row(ui, tr_label("Does"), &format!("{id}_kind"), &mut kind, &kinds);
    if kind != was {
        let name = v.get("name").cloned();
        *v = blank_step(kind, n);
        if let Some(name) = name {
            v["name"] = name;
        }
        return true;
    }
    let key = |k: &str| egui::Id::new((id, k));
    match KINDS[was].0 {
        "move" => {
            changed |= pick_row(ui, "Joint", &format!("{id}_joint"), &mut v["move"], &n.joints);
            changed |= number_row(ui, "To (mm or °)", key("to"), &mut v["to"]);
            if v.get("time").is_none() {
                v["time"] = json!(1.0);
            }
            changed |= number_row(ui, "Time (s)", key("time"), &mut v["time"]);
        }
        "reach" => {
            changed |= pick_row(ui, "Hand", &format!("{id}_hand"), &mut v["reach"], if n.hands.is_empty() { &n.parts } else { &n.hands });
            let mut over = usize::from(v["to"].is_object());
            let before = over;
            choice_row(ui, tr_label("Goes to"), &format!("{id}_goal"), &mut over, &[tr_label("A point"), tr_label("Over a part")]);
            if over != before {
                v["to"] = if over == 1 { json!({"over": n.parts.last()}) } else { json!([500, 0, 300]) };
                return true;
            }
            if over == 1 {
                changed |= pick_row(ui, "Part", &format!("{id}_over"), &mut v["to"]["over"], &n.parts);
            } else {
                changed |= point_row(ui, "Point (x, y, z)", key("to"), &mut v["to"]);
            }
            for (k, label, first) in [("up", "Higher by (mm)", 0.0), ("turn", "Turn the hand (°)", 0.0), ("time", "Time (s)", 1.0)] {
                if v.get(k).is_none_or(Value::is_null) {
                    v[k] = json!(first);
                }
                changed |= number_row(ui, label, key(k), &mut v[k]);
            }
            let mut line = usize::from(v["line"] == json!(true));
            let was = line;
            choice_row(ui, tr_label("Way"), &format!("{id}_line"), &mut line, &[tr_label("The quick way"), tr_label("Straight line")]);
            if line != was {
                v["line"] = json!(line == 1);
                changed = true;
            }
        }
        "convey" if v.get("round").is_some_and(|x| !x.is_null()) => {
            changed |= pick_row(ui, "Part", &format!("{id}_part"), &mut v["convey"], &n.parts);
            changed |= number_row(ui, "Round by (°)", key("angle"), &mut v["angle"]);
            let k = if v.get("time").is_some_and(|x| !x.is_null()) { "time" } else { "speed" };
            if v.get(k).is_none() {
                v[k] = json!(200);
            }
            changed |= number_row(ui, if k == "time" { "Time (s)" } else { "Speed (mm/s)" }, key(k), &mut v[k]);
        }
        "convey" => {
            let many = v["convey"].as_array().map_or(1, Vec::len);
            if many > 1 {
                ui_kit::text(ui, &crate::i18n::format("sim.parts_together", &[("count", &many.to_string())]), ui_kit::Text::Note("sim_note"));
            } else {
                changed |= pick_row(ui, "Part", &format!("{id}_part"), &mut v["convey"], &n.parts);
            }
            let along: Vec<i64> = v["along"].as_array().into_iter().flatten().filter_map(Value::as_f64).map(|x| x.round() as i64).collect();
            let at = WAYS.iter().position(|w| w.1.as_slice() == along).unwrap_or(0);
            let mut pick = at;
            choice_row(ui, tr_label("Direction"), &format!("{id}_way"), &mut pick, &WAYS.map(|w| w.0));
            if pick != at {
                v["along"] = json!(WAYS[pick].1);
                changed = true;
            }
            if !n.sensors.is_empty() {
                let mut stop = usize::from(v.get("until").is_some_and(|x| !x.is_null()));
                let before = stop;
                choice_row(ui, tr_label("Stops"), &format!("{id}_stop"), &mut stop, &[tr_label("After a distance"), tr_label("At a sensor")]);
                if stop != before
                    && let Some(o) = v.as_object_mut()
                {
                    if stop == 1 {
                        o.remove("distance");
                        o.insert("until".into(), json!(n.sensors.first()));
                    } else {
                        o.remove("until");
                        o.insert("distance".into(), json!(100));
                    }
                    return true;
                }
            }
            if v.get("until").is_some_and(|x| !x.is_null()) {
                changed |= pick_row(ui, "Sensor", &format!("{id}_sensor"), &mut v["until"], &n.sensors);
            } else {
                changed |= number_row(ui, "Distance (mm)", key("distance"), &mut v["distance"]);
            }
            if v.get("time").is_some_and(|x| !x.is_null()) {
                changed |= number_row(ui, "Time (s)", key("time"), &mut v["time"]);
            } else {
                if v.get("speed").is_none() {
                    v["speed"] = json!(200);
                }
                changed |= number_row(ui, "Speed (mm/s)", key("speed"), &mut v["speed"]);
            }
        }
        "pick" => {
            changed |= pick_row(ui, "Part", &format!("{id}_part"), &mut v["pick"], &n.parts);
            changed |= pick_row(ui, "Goes with", &format!("{id}_by"), &mut v["by"], &n.parts);
        }
        "swap" => {
            for (i, label) in ["Before", "After"].iter().enumerate() {
                if let Some(x) = v["swap"].get_mut(i) {
                    changed |= pick_row(ui, label, &format!("{id}_swap{i}"), x, &n.parts);
                }
            }
        }
        k @ ("release" | "show" | "hide") => changed |= pick_row(ui, "Part", &format!("{id}_part"), &mut v[k], &n.parts),
        k @ ("form" | "fill") => {
            changed |= pick_row(ui, "Part", &format!("{id}_part"), &mut v[k], &n.parts);
            changed |= work::rows(ui, k, id, v);
            if v.get("time").is_none_or(Value::is_null) {
                v["time"] = json!(if k == "form" { 1.5 } else { 3.0 });
            }
            changed |= number_row(ui, "Time (s)", key("time"), &mut v["time"]);
            if k == "form" {
                let mut tools = v["tools"] == json!(true);
                if ui_kit::checkbox(ui, tr_label("With a die set made from the part"), &mut tools).changed() {
                    v["tools"] = json!(tools);
                    changed = true;
                }
            }
            let mut clear = v["solid"] != json!(true);
            if ui_kit::checkbox(ui, tr_label("See through the tools"), &mut clear).changed() {
                v["solid"] = json!(!clear);
                changed = true;
            }
        }
        "weld" => changed |= work::weld_rows(ui, n, id, v),
        "check" => changed |= work::check_rows(ui, n, id, v),
        k @ ("bend" | "cut" | "air") => {
            changed |= pick_row(ui, "Part", &format!("{id}_part"), &mut v[k], &n.parts);
            if k != "air" {
                changed |= work::rows(ui, k, id, v);
            }
            changed |= work::shop_rows(ui, k, id, v);
            if v.get("time").is_none_or(Value::is_null) {
                v["time"] = json!(match k {
                    "bend" => 4.0,
                    "cut" => 2.5,
                    _ => 1.2,
                });
            }
            changed |= number_row(ui, "Time (s)", key("time"), &mut v["time"]);
        }
        k @ ("together" | "sequence") => {
            let mut gone = None;
            if let Some(list) = v[k].as_array_mut() {
                for (i, x) in list.iter_mut().enumerate() {
                    ui_kit::divider(ui, &format!("{id}_{i}"));
                    changed |= step_form(ui, n, x, &format!("{id}_{i}"));
                    if ui_kit::button(ui, tr_label("Remove"), ui_kit::Button::Small).clicked() {
                        gone = Some(i);
                    }
                }
                if let Some(i) = gone.filter(|_| list.len() > 1) {
                    list.remove(i);
                    changed = true;
                }
                if ui_kit::button(
                    ui,
                    tr_label(if k == "together" { "+ One more at the same time" } else { "+ One more after it" }),
                    ui_kit::Button::Small,
                )
                .clicked()
                {
                    list.push(blank_step(0, n));
                    changed = true;
                }
            }
        }
        _ => changed |= number_row(ui, "Time (s)", key("wait"), &mut v["wait"]),
    }
    changed
}

// ---- The panel ----

/// The height the panel takes from the bottom of a workspace `height` high; none off its tab.
pub(crate) fn reserved(app: &SolveApp, height: f32) -> f32 {
    if app.ui.tab != TAB || app.home.open || height < 200.0 {
        return 0.0;
    }
    if app.sim.folded { 46.0 } else { HEIGHT.min(height * 0.55) }
}

/// Where the panel lies over the view, while it is shown.
pub(crate) fn panel(app: &SolveApp) -> Option<Rect> {
    app.sim.panel.filter(|_| app.ui.tab == TAB && !app.home.open)
}

/// The part of the view `rect` left above the panel, where models are fitted and the view's own
/// buttons stand.
pub(crate) fn above_panel(app: &SolveApp, mut rect: Rect) -> Rect {
    if let Some(panel) = panel(app) {
        rect.max.y = panel.top().clamp(rect.top(), rect.bottom());
    }
    rect
}

/// Draws the panel (and the open form). Once a frame.
pub fn show(app: &mut SolveApp, ctx: &egui::Context) {
    app.sim.panel = None;
    show_form(app, ctx);
    mover::show(app, ctx);
    present::window(app, ctx);
    if app.ui.tab != TAB || app.home.open {
        // Left while a video was being made: it ends here.
        stop_video(app);
        if app.sim.saved.is_some() {
            rest(app);
        }
        return;
    }
    // Another design, or this one changed by a command: played from the new one.
    if app.sim.for_doc.as_ref().is_none_or(|d| !std::sync::Arc::ptr_eq(d, &app.session.doc)) {
        let step = app.sim.step;
        rest(app);
        let kept = app.sim.rest.clone();
        load(app);
        // Joints driven by hand are what Record looks for: the start stays the one known.
        if !kept.is_empty() && kept.len() == app.sim.rest.len() {
            app.sim.rest = kept;
        }
        app.sim.step = step.min(current(app).map_or(0.0, |m| f64::from(m.steps)));
    }
    let viewport = crate::shell::content_rect(app, app.viewport.rect.unwrap_or_else(|| ctx.content_rect()));
    if !viewport.is_finite() || viewport.width() < 300.0 || viewport.height() < 60.0 {
        return;
    }
    // The workspace leaves this much free below it (`reserved`, of its height with the panel).
    let height = if app.sim.folded { 46.0 } else { HEIGHT.min(viewport.height() * 0.55 / 0.45) };
    let rect = Rect::from_min_size(pos2(viewport.left() + 4.0, viewport.bottom() + 4.0), vec2(viewport.width() - 8.0, height - 10.0));
    app.sim.panel = Some(rect);
    let t = Tokens::get();
    let host = Container::new(ctx, Surface::Panel);
    host.area(egui::Id::new("sc_sim_panel")).order(egui::Order::Middle).fixed_pos(rect.min).constrain(false).show(ctx, |ui| {
        host.frame(ctx, t.panel, crate::frame::Side::Left).inner_margin(6.0).show(ui, |ui| {
            let size = rect.size() - vec2(14.0, 14.0);
            ui.set_min_size(size);
            ui.set_max_size(size);
            contents(app, ui, size);
        });
    });
    if app.sim.live.on() {
        live::advance(app, ctx);
    } else {
        counters(app, ctx, viewport);
        film(app, ctx, viewport);
        advance(app, ctx);
    }
}

/// What each sensor has counted by step `step` after `laps` whole cycles: (sensor, parts).
fn counted(app: &SolveApp, m: &MotionStudy, step: f64, laps: usize) -> Vec<(String, usize)> {
    let count = |lamp: Option<u64>| {
        let ranges = m.shown.iter().find(|x| Some(x.occurrence) == lamp).map(|x| x.ranges.as_slice()).unwrap_or_default();
        // Each time it comes on: ranges that touch are one part.
        let mut starts: Vec<f64> = Vec::new();
        let mut end = f64::NEG_INFINITY;
        for (a, b) in ranges {
            if *a > end + 1e-6 {
                starts.push(*a);
            }
            end = end.max(*b);
        }
        laps * starts.len() + starts.iter().filter(|a| **a <= step).count()
    };
    app.session.doc.assembly.sensors.iter().map(|x| (x.name.clone(), count(x.lamp))).collect()
}

/// The counters over the view while a job with sensors plays: parts past each sensor, cycles
/// done, and what that makes an hour.
fn counters(app: &mut SolveApp, ctx: &egui::Context, viewport: Rect) {
    let Some(m) = current(app).filter(|m| m.shown.len() + m.carries.len() > 0 && m.rate > 0.0) else { return };
    let (step, laps) = (app.sim.step, app.sim.laps);
    let mut rows = counted(app, m, step, laps);
    if rows.is_empty() {
        return;
    }
    let most = m.steps.max(1);
    let each = counted(app, m, f64::from(most), 0).iter().map(|x| x.1).max().unwrap_or(0);
    rows.push((tr_label("Cycles done").to_string(), laps));
    rows.push((tr_label("Parts per hour").to_string(), (3600.0 * m.rate / f64::from(most) * each as f64).round() as usize));
    let t = Tokens::get();
    let host = Container::new(ctx, Surface::Palette);
    let at = viewport.min + vec2(8.0, 8.0);
    host.area(egui::Id::new("sc_sim_counters")).order(egui::Order::Middle).fixed_pos(at).constrain(false).show(ctx, |ui| {
        host.frame(ctx, t.panel, crate::frame::Side::Left).inner_margin(6.0).show(ui, |ui| {
            ui.set_width(186.0);
            ui.horizontal(|ui| {
                let fold = ui_kit::compact_button(ui, if app.sim.counters_closed { "+" } else { "-" }, tr_label("Fold the counters"), true, false);
                if fold.clicked() {
                    app.sim.counters_closed = !app.sim.counters_closed;
                }
                ui.label(egui::RichText::new(tr_label("Counters")).font(crate::fonts::semibold(t.font_label)).color(t.text));
            });
            if app.sim.counters_closed {
                return;
            }
            for (name, n) in rows {
                let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::hover());
                let p = ui.painter();
                p.text(pos2(r.left() + 4.0, r.center().y), Align2::LEFT_CENTER, name, FontId::proportional(t.font_label), t.text);
                p.text(pos2(r.right() - 4.0, r.center().y), Align2::RIGHT_CENTER, n.to_string(), crate::fonts::semibold(t.font_label), t.accent);
            }
        });
    });
}

fn advance(app: &mut SolveApp, ctx: &egui::Context) {
    let Some((steps, rate)) = current(app).map(|m| (f64::from(m.steps), if m.rate > 0.0 { m.rate } else { 24.0 })) else { return };
    if app.sim.playing {
        let dt = f64::from(ctx.input(|i| i.stable_dt).min(0.1));
        app.sim.step += dt * rate * SPEEDS.get(app.sim.speed).copied().unwrap_or(1.0);
        if app.sim.step >= steps {
            app.sim.laps += 1;
            if app.sim.looping {
                app.sim.step = 0.0;
            } else {
                app.sim.step = steps;
                app.sim.playing = false;
            }
        }
        ctx.request_repaint();
    }
    // Before it is first played, moved or picked the design shows as it is, free to edit.
    if app.sim.playing || app.sim.step > 0.0 || app.sim.shown.is_some() {
        pose(app);
    }
}

fn contents(app: &mut SolveApp, ui: &mut egui::Ui, size: egui::Vec2) {
    if app.sim.live.on() {
        live::contents(app, ui, size);
        return;
    }
    transport(app, ui);
    if app.sim.folded {
        return;
    }
    let Some(m) = current(app).cloned() else {
        ui.add_space(18.0);
        ui.vertical_centered(|ui| {
            ui.label(tr_label("No simulation yet: open an example to see how it works, or make your own."));
            ui.horizontal(|ui| {
                ui.add_space((size.x - 720.0).max(0.0) / 2.0);
                for kind in ["line", "cell", "press", "mold"] {
                    if ui_kit::button(ui, choice_name(kind), ui_kit::Button::Normal).clicked() {
                        match app.run("sim.example", json!({"kind": kind})) {
                            Ok(r) => {
                                if let Some(id) = r["study"].as_u64() {
                                    open(app, id);
                                }
                                look_in(app, kind);
                                crate::browser::fold_components(app, true);
                                app.fit_view();
                            }
                            Err(e) => app.set_status(e, true),
                        }
                    }
                }
            });
        });
        return;
    };
    ui.add_space(4.0);
    let body = Rect::from_min_size(ui.cursor().min, vec2(size.x, (size.y - 34.0).max(40.0)));
    let edit = if app.sim.picked.is_some() || app.sim.error.is_some() || app.sim.report.is_some() { EDIT.min(body.width() * 0.35) } else { 0.0 };
    let list = LIST.min(body.width() * 0.3);
    let column = |ui: &mut egui::Ui, r: Rect, id: &str| ui.new_child(egui::UiBuilder::new().max_rect(r).id_salt(id.to_string()));
    let mut a = column(ui, Rect::from_min_size(body.min, vec2(list, body.height())), "sim_list");
    steps_list(app, &mut a, &m);
    let mut b =
        column(ui, Rect::from_min_max(pos2(body.left() + list + 8.0, body.top()), pos2(body.right() - edit - 8.0, body.bottom())), "sim_time");
    timeline(app, &mut b, &m);
    if edit > 0.0 {
        let mut c = column(ui, Rect::from_min_max(pos2(body.right() - edit, body.top()), body.max), "sim_edit");
        side(app, &mut c, &m);
    }
    ui.advance_cursor_after_rect(body);
}

fn transport(app: &mut SolveApp, ui: &mut egui::Ui) {
    let t = Tokens::get();
    // A narrow window gets the short names, so every button stays in reach.
    let narrow = ui.available_width() < if app.services.video.is_some() { 1470.0 } else { 1180.0 };
    // Beside the History and the Browser in a small window: the shortest words there are.
    let tiny = ui.available_width() < if app.services.video.is_some() { 980.0 } else { 930.0 };
    ui.horizontal(|ui| {
        if narrow {
            ui.spacing_mut().item_spacing.x = if tiny { 2.0 } else { 4.0 };
        }
        if tiny {
            ui.spacing_mut().button_padding.x = 4.0;
        }
        let fold = ui_kit::compact_button(ui, if app.sim.folded { "▲" } else { "▼" }, tr_label("Fold the panel"), true, false);
        if fold.clicked() {
            app.sim.folded = !app.sim.folded;
        }
        let studies: Vec<(u64, String)> = app.session.doc.assembly.studies.iter().map(|m| (m.id, m.name.clone())).collect();
        let Some(m) = current(app).cloned() else {
            ui.label(egui::RichText::new(tr_label("Simulation")).font(crate::fonts::semibold(t.font_heading)).color(t.text));
            return;
        };
        let was = studies.iter().position(|(id, _)| *id == m.id).unwrap_or(0);
        let mut at = was;
        let labels: Vec<&str> = studies.iter().map(|x| x.1.as_str()).collect();
        ui.allocate_ui(vec2(if tiny { 84.0 } else if narrow { 110.0 } else { 170.0 }, t.control_height), |ui| ui_kit::dropdown(ui, "sim_study", &mut at, &labels));
        if at != was
            && let Some((id, _)) = studies.get(at)
        {
            open(app, *id);
            return;
        }
        let last = f64::from(m.steps);
        // To the start or the end of a step of the job.
        let edges: Vec<f64> = m.marks.iter().map(|k| k.from).chain([0.0, last]).collect();
        let step = app.sim.step;
        if ui_kit::compact_button(ui, "⏮", tr_label("To the start"), true, false).clicked() {
            (app.sim.step, app.sim.playing, app.sim.shown) = (0.0, false, app.sim.shown.or(Some(-1.0)));
            app.sim.laps = 0;
        }
        if ui_kit::compact_button(ui, "◀", tr_label("Step before"), true, false).clicked() {
            app.sim.step = edges.iter().copied().filter(|e| *e < step - 0.5).fold(0.0, f64::max);
            app.sim.playing = false;
        }
        let playing = app.sim.playing;
        let play = ui_kit::primary_button(ui, if playing { "⏸" } else { "▶" }).on_hover_text(tr_label("Play / pause"));
        crate::scenario::publish_target("sim:play", play.rect);
        if play.clicked() {
            app.sim.playing = !playing;
            if !playing && step >= last {
                app.sim.step = 0.0;
            }
        }
        if ui_kit::compact_button(ui, "▶|", tr_label("Step after"), true, false).clicked() {
            app.sim.step = edges.iter().copied().filter(|e| *e > step + 0.5).fold(last, f64::min);
            app.sim.playing = false;
        }
        ui_kit::checkbox(ui, tr_label("Loop"), &mut app.sim.looping);
        let speeds = SPEEDS.map(|x| format!("{x}×"));
        let refs: Vec<&str> = speeds.iter().map(String::as_str).collect();
        ui.allocate_ui(vec2(64.0, t.control_height), |ui| ui_kit::dropdown(ui, "sim_speed", &mut app.sim.speed, &refs));
        let rate = if m.rate > 0.0 { m.rate } else { 24.0 };
        let time = if tiny { format!("{:.1}/{:.1}s", app.sim.step / rate, last / rate) } else { format!("{:.2} / {:.2} s", app.sim.step / rate, last / rate) };
        ui.label(egui::RichText::new(time).monospace().color(t.text));
        if !m.program.is_empty()
            && ui_kit::button(ui, if tiny { "●" } else { tr_label("● Record pose") }, ui_kit::Button::Small)
                .on_hover_text(tr_label("Go to the start, move the joints where you want them, then press: that move becomes the next step"))
                .clicked()
        {
            record(app);
        }
        let show = ui_kit::button(ui, tr_label(if narrow { "Present" } else { "Present to Customer" }), ui_kit::Button::Small)
            .on_hover_text(tr_label("The machine at work in the whole window, with a text for each step; also as an MP4 video"));
        crate::scenario::publish_target("sim:present", show.rect);
        if show.clicked() {
            present::ask(app);
        }
        if ui_kit::button(ui, if tiny { "PLC" } else { tr_label("Live / PLC") }, ui_kit::Button::Small)
            .on_hover_text(tr_label("Work every machine by its own switch, or from a PLC"))
            .clicked()
        {
            live::open(app);
        }
        let check = ui_kit::button(ui, tr_label(if narrow { "Check" } else { "Check & cycle time" }), ui_kit::Button::Small)
            .on_hover_text(tr_label("Check & cycle time"));
        crate::scenario::publish_target("sim:check", check.rect);
        if check.clicked() {
            make_report(app);
        }
        if app.services.video.is_some() {
            let filming = app.sim.video.is_some();
            let label = if filming {
                tr_label("Stop video")
            } else if narrow {
                "MP4"
            } else {
                tr_label("Save video (MP4)")
            };
            let tip = tr_label("Play the job once and save the view as a video, as long as the job is. Set the view and the speed first");
            if ui_kit::button(ui, label, ui_kit::Button::Small).on_hover_text(tip).clicked() {
                if filming { stop_video(app) } else { start_video(app) }
            }
        }
        if ui_kit::button(ui, if narrow { "GIF" } else { tr_label("Save video (GIF)") }, ui_kit::Button::Small)
            .on_hover_text(tr_label("Save video (GIF)"))
            .clicked()
        {
            rest(app);
            save_video(app, &m);
        }
        if ui_kit::button(ui, if narrow { "PDF" } else { tr_label("Steps report (PDF)") }, ui_kit::Button::Small)
            .on_hover_text(tr_label("Steps report (PDF)"))
            .clicked()
        {
            rest(app);
            let bytes = pdf(app, &m);
            let name = crate::report_pdf::file_name(&m.name, "steps");
            crate::report_pdf::save(app, bytes, &name);
        }
    });
}

fn steps_list(app: &mut SolveApp, ui: &mut egui::Ui, m: &MotionStudy) {
    let t = Tokens::get();
    let editable = !m.program.is_empty();
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new(tr_label("Steps")).font(crate::fonts::semibold(t.font_label)).color(t.text));
        if editable {
            let at = app.sim.picked;
            let n = app.sim.program.len();
            let mut program = app.sim.program.clone();
            let mut done = None;
            if ui_kit::compact_button(ui, "+", tr_label("Add a step after this one"), true, false).clicked() {
                let i = at.map_or(n, |i| (i + 1).min(n));
                program.insert(i, json!({"wait": 0.5}));
                done = Some(i);
            }
            if let Some(i) = at.filter(|i| *i < n) {
                if ui_kit::compact_button(ui, "++", tr_label("Copy this step"), true, false).clicked() {
                    program.insert(i + 1, program[i].clone());
                    done = Some(i + 1);
                }
                if ui_kit::compact_button(ui, "↑", tr_label("Move the step up"), i > 0, false).clicked() && i > 0 {
                    program.swap(i, i - 1);
                    done = Some(i - 1);
                }
                if ui_kit::compact_button(ui, "↓", tr_label("Move the step down"), i + 1 < n, false).clicked() && i + 1 < n {
                    program.swap(i, i + 1);
                    done = Some(i + 1);
                }
                if ui_kit::compact_button(ui, "×", tr_label("Delete this step"), n > 1, false).clicked() && n > 1 {
                    program.remove(i);
                    done = Some(i.min(n - 2));
                }
            }
            if let Some(i) = done {
                app.sim.picked = Some(i);
                rebuild(app, program);
            }
        }
    });
    let rate = if m.rate > 0.0 { m.rate } else { 24.0 };
    let now = m.marks.iter().rposition(|k| app.sim.step >= k.from - 1e-6 && k.to > k.from).unwrap_or(0);
    egui::ScrollArea::vertical().id_salt("sim_steps").auto_shrink([false, false]).show(ui, |ui| {
        for (i, k) in m.marks.iter().enumerate() {
            let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 21.0), Sense::click());
            let on = app.sim.picked == Some(i);
            if on || resp.hovered() {
                ui.painter().rect_filled(r, t.radius_sm, if on { t.accent.gamma_multiply(0.28) } else { t.hover });
            }
            if i == now {
                ui.painter().rect_filled(Rect::from_min_size(r.min, vec2(3.0, r.height())), 1.0, t.accent);
            }
            let time = format!("{:.1}s", (k.to - k.from) / rate);
            let p = ui.painter().with_clip_rect(Rect::from_min_max(r.min, pos2(r.right() - 38.0, r.bottom())));
            p.text(
                pos2(r.left() + 8.0, r.center().y),
                Align2::LEFT_CENTER,
                format!("{}. {}", i + 1, say(&k.name)),
                FontId::proportional(t.font_label),
                t.text,
            );
            ui.painter().text(pos2(r.right() - 4.0, r.center().y), Align2::RIGHT_CENTER, time, FontId::proportional(t.font_label), t.text_dim);
            crate::scenario::publish_target(&format!("sim:step:{}", i + 1), r);
            let resp = resp.on_hover_text(say(&k.name));
            if resp.clicked() {
                app.sim.picked = Some(i);
                app.sim.playing = false;
                app.sim.report = None;
                app.sim.step = k.to;
            }
        }
    });
}

/// A step's name in the UI's language: the machines' own names are in the catalogs, with the
/// part's name put in.
fn say(name: &str) -> String {
    let whole = tr_label(name);
    if whole != name {
        return whole.to_string();
    }
    if let Some((part, sensor)) =
        name.strip_prefix("Conveyor brings ").and_then(|x| x.strip_suffix(" stops it")).and_then(|x| x.split_once("; sensor "))
    {
        return tr_label("Conveyor brings {part}; sensor {sensor} stops it").replace("{part}", part).replace("{sensor}", sensor);
    }
    for (head, tail) in [("Hold ", ""), ("Let go of ", ""), ("The table holds ", ""), ("The table lets go of ", "")] {
        if let Some(part) = name.strip_prefix(head).and_then(|x| x.strip_suffix(tail)) {
            let key = format!("{head}{{part}}{tail}");
            return tr_label(&key).replace("{part}", part);
        }
    }
    // A mover's own steps (`Lift out`).
    for tail in [" out", " back"] {
        if let Some(head) = name.strip_suffix(tail) {
            return format!("{head} {}", tr_label(tail.trim_start()));
        }
    }
    name.to_string()
}

/// A row of the timeline: its name, bars (from, to, colour) and keys.
struct Lane {
    name: String,
    bars: Vec<(f64, f64, Color32)>,
    keys: Vec<f64>,
}

fn lanes(app: &SolveApp, m: &MotionStudy, t: &Tokens) -> Vec<Lane> {
    let doc = &app.session.doc;
    let name =
        |id: u64| doc.occurrences.iter().find(|o| o.id == id).map_or_else(String::new, |o| o.name.strip_suffix(":1").unwrap_or(&o.name).to_string());
    let mut out = Vec::new();
    let hits: Vec<(f64, f64, Color32)> = app
        .sim
        .report
        .iter()
        .flat_map(|r| r["collisions"].as_array().into_iter().flatten())
        .map(|c| (c["from"].as_f64().unwrap_or(0.0) * m.rate, c["to"].as_f64().unwrap_or(0.0) * m.rate + 1.0, t.error))
        .collect();
    if !hits.is_empty() {
        out.push(Lane { name: tr_label("Collisions").to_string(), bars: hits, keys: Vec::new() });
    }
    // A robot's joints all move at once: one row for the arm.
    let mut arms: BTreeMap<String, Vec<(f64, f64, Color32)>> = BTreeMap::new();
    for k in &m.keys {
        let joint = doc.assembly.joints.iter().find(|j| j.id == k.joint).map_or_else(String::new, |j| j.name.clone());
        let bars = k.points.windows(2).filter(|w| (w[1].1 - w[0].1).abs() > 1e-9).map(|w| (w[0].0, w[1].0, t.accent)).collect();
        if let Some(robot) = joint.rsplit_once(" J").filter(|x| x.1.parse::<u8>().is_ok()).map(|x| x.0.to_string()) {
            arms.entry(robot).or_default().extend::<Vec<_>>(bars);
            continue;
        }
        out.push(Lane { name: joint, bars, keys: k.points.iter().map(|p| p.0).collect() });
    }
    for (name, mut bars) in arms {
        bars.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut whole: Vec<(f64, f64, Color32)> = Vec::new();
        for b in bars {
            match whole.last_mut().filter(|w| b.0 <= w.1 + 1e-6) {
                Some(w) => w.1 = w.1.max(b.1),
                None => whole.push(b),
            }
        }
        out.insert(0, Lane { name, bars: whole, keys: Vec::new() });
    }
    let mut parts: Vec<u64> = m.carries.iter().map(|c| c.part).chain(m.works.iter().map(|w| w.part)).collect();
    parts.dedup();
    parts.sort_unstable();
    parts.dedup();
    for p in parts {
        let bars = m
            .carries
            .iter()
            .filter(|c| c.part == p)
            .map(|c| {
                (c.from, c.to, if matches!(c.by, CarryBy::Holder { .. }) { Color32::from_rgb(240, 138, 36) } else { Color32::from_rgb(40, 160, 140) })
            })
            // Being formed or filled.
            .chain(m.works.iter().filter(|w| w.part == p).map(|w| (w.from, w.to, Color32::from_rgb(196, 70, 170))))
            .collect();
        out.push(Lane { name: name(p), bars, keys: Vec::new() });
    }
    for x in &doc.assembly.sensors {
        let bars = x
            .lamp
            .and_then(|l| m.shown.iter().find(|s| s.occurrence == l))
            .map(|s| s.ranges.iter().map(|(a, b)| (*a, *b, Color32::from_rgb(46, 190, 90))).collect())
            .unwrap_or_default();
        out.push(Lane { name: format!("{} {}", tr_label("Sensor"), x.name), bars, keys: Vec::new() });
    }
    out
}

fn timeline(app: &mut SolveApp, ui: &mut egui::Ui, m: &MotionStudy) {
    let t = Tokens::get();
    let full = ui.max_rect();
    let rate = if m.rate > 0.0 { m.rate } else { 24.0 };
    let last = f64::from(m.steps).max(1.0);
    let label = 118.0_f32.min(full.width() * 0.3);
    let (x0, x1) = (full.left() + label, full.right() - 8.0);
    let x = |s: f64| x0 + (x1 - x0) * (s / last) as f32;
    let font = FontId::proportional(t.font_label - 1.0);
    // The ruler, and the steps of the job as blocks: dragging on them moves through time.
    let head = Rect::from_min_max(full.min, pos2(full.right(), full.top() + 40.0));
    let resp =
        ui.interact(Rect::from_min_max(pos2(x0 - 6.0, head.top()), pos2(x1 + 6.0, full.bottom())), ui.id().with("scrub"), Sense::click_and_drag());
    if let Some(p) = resp.interact_pointer_pos()
        && (resp.dragged() || resp.clicked())
    {
        app.sim.step = f64::from(((p.x - x0) / (x1 - x0)).clamp(0.0, 1.0)) * last;
        app.sim.playing = false;
        app.sim.shown = app.sim.shown.or(Some(-1.0));
    }
    crate::scenario::publish_target("sim:time", Rect::from_min_max(pos2(x0, full.top()), pos2(x1, full.top() + 14.0)));
    let p = ui.painter().clone();
    p.rect_filled(full, t.radius_sm, t.field);
    let seconds = last / rate;
    let every = [0.1, 0.2, 0.5, 1.0, 2.0, 5.0, 10.0, 30.0, 60.0, 300.0, 600.0]
        .into_iter()
        .find(|e| f64::from(x1 - x0) * e / seconds > 38.0)
        .unwrap_or(1200.0);
    for i in 0..=(seconds / every).floor() as usize {
        let at = x(i as f64 * every * rate);
        p.line_segment([pos2(at, full.top() + 14.0), pos2(at, full.bottom())], Stroke::new(1.0, t.border.gamma_multiply(0.6)));
        p.text(
            pos2(at + 2.0, full.top() + 7.0),
            Align2::LEFT_CENTER,
            format!("{}", (i as f64 * every * 10.0).round() / 10.0),
            font.clone(),
            t.text_dim,
        );
    }
    for (i, k) in m.marks.iter().enumerate().filter(|(_, k)| k.to > k.from) {
        let r = Rect::from_min_max(pos2(x(k.from), full.top() + 17.0), pos2(x(k.to) - 1.0, full.top() + 37.0));
        let now = app.sim.step >= k.from && app.sim.step < k.to;
        let fill = if app.sim.picked == Some(i) || now { t.accent } else { t.accent.gamma_multiply(if i % 2 == 0 { 0.45 } else { 0.3 }) };
        p.rect_filled(r, 3.0, fill);
        p.with_clip_rect(r).text(
            pos2(r.left() + 3.0, r.center().y),
            Align2::LEFT_CENTER,
            format!("{} {}", i + 1, say(&k.name)),
            font.clone(),
            if now { t.on_accent } else { t.text },
        );
    }
    let list = lanes(app, m, &t);
    let mut rows =
        ui.new_child(egui::UiBuilder::new().max_rect(Rect::from_min_max(pos2(full.left(), full.top() + 42.0), full.max)).id_salt("sim_lanes"));
    egui::ScrollArea::vertical()
        .id_salt("sim_lane_scroll")
        .auto_shrink([false, false])
        .scroll_source(egui::scroll_area::ScrollSource { scroll_bar: true, mouse_wheel: true, ..egui::scroll_area::ScrollSource::NONE })
        .show(&mut rows, |ui| {
            for lane in &list {
                let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::hover());
                let p = ui.painter();
                p.with_clip_rect(Rect::from_min_max(r.min, pos2(x0 - 6.0, r.bottom())).intersect(ui.clip_rect())).text(
                    pos2(r.left() + 6.0, r.center().y),
                    Align2::LEFT_CENTER,
                    &lane.name,
                    font.clone(),
                    t.text,
                );
                p.line_segment([pos2(x0, r.center().y), pos2(x1, r.center().y)], Stroke::new(1.0, t.border));
                for (a, b, c) in &lane.bars {
                    let bar = Rect::from_min_max(pos2(x(*a), r.top() + 4.0), pos2(x(b.min(last)).max(x(*a) + 2.0), r.bottom() - 4.0));
                    p.rect(bar, 3.0, *c, Stroke::NONE, StrokeKind::Inside);
                }
                for k in &lane.keys {
                    let c = pos2(x(*k), r.center().y);
                    p.add(egui::Shape::convex_polygon(
                        vec![c + vec2(0.0, -4.5), c + vec2(4.5, 0.0), c + vec2(0.0, 4.5), c + vec2(-4.5, 0.0)],
                        t.text,
                        Stroke::new(1.0, t.panel),
                    ));
                }
            }
        });
    let at = x(app.sim.step);
    p.line_segment([pos2(at, full.top() + 8.0), pos2(at, full.bottom())], Stroke::new(2.0, t.warning));
    p.add(egui::Shape::convex_polygon(
        vec![pos2(at - 6.0, full.top()), pos2(at + 6.0, full.top()), pos2(at, full.top() + 10.0)],
        t.warning,
        Stroke::NONE,
    ));
}

/// The right column: why an edit failed, the picked step's values, the check's result.
fn side(app: &mut SolveApp, ui: &mut egui::Ui, m: &MotionStudy) {
    let t = Tokens::get();
    egui::ScrollArea::vertical().id_salt("sim_side").auto_shrink([false, false]).show(ui, |ui| {
        if let Some(e) = app.sim.error.clone() {
            ui_kit::text(ui, &e, ui_kit::Text::Error("sim_error"));
        }
        if let Some(r) = app.sim.report.clone() {
            report_rows(app, ui, &r);
            return;
        }
        let Some(i) = app.sim.picked.filter(|i| *i < app.sim.program.len()) else { return };
        if m.program.is_empty() {
            return;
        }
        ui.label(
            egui::RichText::new(crate::i18n::format("sim.step_number", &[("number", &(i + 1).to_string())]))
                .font(crate::fonts::semibold(t.font_label))
                .color(t.text),
        );
        let n = names(app);
        let mut program = app.sim.program.clone();
        let Some(v) = program.get_mut(i) else { return };
        let mut changed = false;
        let was = v.get("name").and_then(Value::as_str).map(say).unwrap_or_default();
        let id = egui::Id::new(("sim_name", i));
        let mut name = ui.data(|d| d.get_temp::<(String, String)>(id)).filter(|x| x.0 == was).map_or_else(|| was.clone(), |x| x.1);
        let enter = ui_kit::text_row(ui, tr_label("Name"), &mut name, &m.marks.get(i).map(|k| say(&k.name)).unwrap_or_default()).0;
        if name != was && (enter || ui.memory(|m| m.focused().is_none())) {
            v["name"] = json!(name);
            changed = true;
        } else {
            ui.data_mut(|d| d.insert_temp(id, (was, name)));
        }
        changed |= step_form(ui, &n, v, &format!("sim_step_{i}"));
        if changed {
            rebuild(app, program);
        }
    });
}

fn report_rows(app: &mut SolveApp, ui: &mut egui::Ui, r: &Value) {
    let t = Tokens::get();
    let line = |ui: &mut egui::Ui, text: String, c: Color32| {
        ui.add(egui::Label::new(egui::RichText::new(text).color(c)).wrap());
    };
    line(ui, crate::i18n::format("sim.cycle", &[("seconds", &shown(&r["seconds"])), ("rate", &shown(&r["parts_per_hour"]))]), t.text);
    let hits: Vec<Value> = r["collisions"].as_array().cloned().unwrap_or_default();
    if r["truncated"] == json!(true) {
        line(ui, tr_label("Too detailed to check all the way: not every collision may be listed.").to_string(), t.warning);
    } else if hits.is_empty() {
        line(ui, tr_label("✔ No collisions in the whole cycle").to_string(), Color32::from_rgb(46, 170, 90));
    }
    for c in hits {
        let text = format!("✖ {} ↔ {}  {} mm  ({} s)", bare(&c["a"]), bare(&c["b"]), shown(&c["depth_mm"]), shown(&c["from"]));
        if ui
            .add(egui::Label::new(egui::RichText::new(text).color(t.error)).wrap().sense(Sense::click()))
            .on_hover_text(tr_label("Go there"))
            .clicked()
        {
            let rate = current(app).map_or(20.0, |m| m.rate);
            app.sim.step = c["from"].as_f64().unwrap_or(0.0) * rate;
            app.sim.playing = false;
        }
    }
    let longest = r["steps"]
        .as_array()
        .into_iter()
        .flatten()
        .max_by(|a, b| a["seconds"].as_f64().unwrap_or(0.0).total_cmp(&b["seconds"].as_f64().unwrap_or(0.0)));
    if let Some(k) = longest {
        line(
            ui,
            crate::i18n::format("sim.longest", &[("name", &say(k["name"].as_str().unwrap_or(""))), ("seconds", &shown(&k["seconds"]))]),
            t.text_dim,
        );
    }
    for x in r["sensors"].as_array().into_iter().flatten() {
        let on: Vec<String> = x["on"].as_array().into_iter().flatten().map(|a| format!("{}–{} s", shown(&a[0]), shown(&a[1]))).collect();
        line(
            ui,
            format!("{} {}: {}", tr_label("Sensor"), x["name"].as_str().unwrap_or(""), if on.is_empty() { "—".into() } else { on.join(", ") }),
            t.text_dim,
        );
    }
    let close = ui_kit::button(ui, tr_label("Close the result"), ui_kit::Button::Small);
    crate::scenario::publish_target("sim:close_result", close.rect);
    if close.clicked() {
        app.sim.report = None;
    }
}

fn shown(v: &Value) -> String {
    v.as_f64().map_or_else(String::new, |x| format!("{}", (x * 100.0).round() / 100.0))
}

fn bare(v: &Value) -> String {
    v.as_str().map(|n| n.strip_suffix(":1").unwrap_or(n).to_string()).unwrap_or_default()
}

fn make_report(app: &mut SolveApp) {
    let Some(id) = current(app).map(|m| m.id) else {
        app.set_status(tr_label("No simulation yet: open an example to see how it works, or make your own."), true);
        return;
    };
    rest(app);
    match app.session.scratch().execute("sim.report", &json!({"study": id})) {
        Ok(r) => (app.sim.report, app.sim.error) = (Some(r), None),
        Err(e) => app.sim.error = Some(e.to_string()),
    }
}

/// Plays the job once from its start and records the view as a video.
fn start_video(app: &mut SolveApp) {
    app.sim.video = Some(Video { looping: app.sim.looping, folded: app.sim.folded, began: None, ended: None });
    (app.sim.step, app.sim.playing, app.sim.shown) = (0.0, false, app.sim.shown.or(Some(-1.0)));
    (app.sim.looping, app.sim.folded, app.sim.laps, app.sim.picked) = (false, true, 0, None);
}

/// Ends the video and saves it; the panel is as it was.
fn stop_video(app: &mut SolveApp) {
    let Some(v) = app.sim.video.take() else { return };
    (app.sim.looping, app.sim.folded, app.sim.playing) = (v.looping, v.folded, false);
    if v.began.is_none() {
        return;
    }
    match app.services.video.as_ref().map(|r| (r.stop)()) {
        Some(Err(e)) => app.set_status(e, true),
        _ => app.set_status(tr_label("Video saved: see the browser's downloads.").to_string(), false),
    }
}

/// The video's next moment: recording starts once the panel is folded and the view has its size,
/// the job plays once, and the file is saved at its end.
fn film(app: &mut SolveApp, ctx: &egui::Context, view: Rect) {
    let Some(v) = app.sim.video.as_ref() else { return };
    let (now, began, ended) = (ctx.input(|i| i.time), v.began, v.ended);
    ctx.request_repaint();
    match (began, ended) {
        (None, _) => {
            // The view above the folded panel is known one frame after folding.
            let window = ctx.content_rect();
            let settled = app.sim.panel.is_some_and(|p| p.height() < 60.0);
            if !settled || window.width() < 1.0 || window.height() < 1.0 {
                return;
            }
            let part = [
                (view.left() - window.left()) / window.width(),
                (view.top() - window.top()) / window.height(),
                view.width() / window.width(),
                view.height() / window.height(),
            ]
            .map(|x| x.clamp(0.0, 1.0));
            let name = current(app).map_or_else(|| "Simulation".to_string(), |m| m.name.clone());
            match app.services.video.as_ref().map(|r| (r.start)(part, &name)) {
                Some(Ok(())) => {
                    if let Some(v) = app.sim.video.as_mut() {
                        v.began = Some(now);
                    }
                }
                other => {
                    stop_video(app);
                    if let Some(Err(e)) = other {
                        app.set_status(e, true);
                    }
                }
            }
        }
        (Some(t), None) => {
            let last = current(app).map_or(0.0, |m| f64::from(m.steps));
            if app.sim.step >= last && !app.sim.playing {
                if let Some(v) = app.sim.video.as_mut() {
                    v.ended = Some(now);
                }
            } else if !app.sim.playing && now - t >= VIDEO_HOLD {
                app.sim.playing = true;
            }
        }
        (Some(_), Some(t)) => {
            if now - t >= VIDEO_HOLD {
                stop_video(app);
            }
        }
    }
}

fn save_video(app: &mut SolveApp, m: &MotionStudy) {
    let (camera, guides, id) = (app.cam, crate::control::window_guides(app), m.id);
    // Ten frames a second at the machine's own speed, as many as a GIF holds.
    let rate = if m.rate > 0.0 { m.rate } else { 24.0 };
    let seconds = f64::from(m.steps) / rate;
    let samples = (seconds * 10.0).round().clamp(2.0, 160.0);
    let fps = (samples / seconds.max(0.1)).clamp(1.0, 50.0);
    app.pick_save(&format!("{}.gif", m.name), &["gif"], move |app, path| {
        let Some(mut path) = path else { return };
        if !path.to_ascii_lowercase().ends_with(".gif") {
            path.push_str(".gif");
        }
        let made = app.session.scratch().execute(
            "motion.export_animation",
            &json!({"study": id, "path": path, "camera": camera, "grid": guides.grid, "axes": false, "samples": samples, "fps": fps, "width": 800, "height": 500}),
        );
        match made {
            Ok(_) => app.set_status(crate::i18n::format("ui.saved_to", &[("path", &path)]), false),
            Err(e) => app.set_status(e.to_string(), true),
        }
    });
}

/// The job's steps on paper: the cycle, the check, every step with its time.
fn pdf(app: &SolveApp, m: &MotionStudy) -> Vec<u8> {
    use crate::report_pdf::Report;
    let r = app.session.scratch().execute("sim.report", &json!({"study": m.id})).unwrap_or(Value::Null);
    let mut out = Report::new(tr_label("Simulation report"), &m.name, &crate::draft2d_ui::chrono_free_date());
    let hits = r["collisions"].as_array().cloned().unwrap_or_default();
    if r["truncated"] == json!(true) {
        out.verdict(1, tr_label("Too detailed to check all the way: not every collision may be listed."));
    } else if hits.is_empty() {
        out.verdict(0, tr_label("✔ No collisions in the whole cycle").trim_start_matches("✔ "));
    } else {
        out.verdict(2, tr_label("Collisions"));
    }
    out.rows(&[
        (tr_label("Cycle time").to_string(), format!("{} s", shown(&r["seconds"])), false),
        (tr_label("Cycles an hour").to_string(), shown(&r["parts_per_hour"]), false),
    ]);
    out.heading(tr_label("Steps"));
    let rows: Vec<crate::report_pdf::Row> = r["steps"]
        .as_array()
        .into_iter()
        .flatten()
        .enumerate()
        .map(|(i, k)| (format!("{}. {} – {} s", i + 1, shown(&k["from"]), shown(&k["to"])), say(k["name"].as_str().unwrap_or("")), false))
        .collect();
    out.rows(&rows);
    if !hits.is_empty() {
        out.heading(tr_label("Collisions"));
        let rows: Vec<crate::report_pdf::Row> = hits
            .iter()
            .map(|c| (format!("{} s", shown(&c["from"])), format!("{} - {}: {} mm", bare(&c["a"]), bare(&c["b"]), shown(&c["depth_mm"])), true))
            .collect();
        out.rows(&rows);
    }
    out.finish()
}

#[cfg(test)]
#[path = "sim_ui_tests.rs"]
mod tests;
