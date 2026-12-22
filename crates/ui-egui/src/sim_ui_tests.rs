use serde_json::json;

use super::*;
use crate::scenario::Harness;

fn sim(kind: &str) -> Harness {
    let mut h = Harness::new();
    h.app.home.open = false;
    let r = h.app.run("sim.example", json!({"kind": kind, "count": 1})).unwrap();
    h.app.ui.tab = TAB.into();
    open(&mut h.app, r["study"].as_u64().unwrap());
    h.frames(3);
    h
}

/// Owner: "simulate every step": a step shows its pose, the design itself never moves, and
/// leaving the tab puts back what was shown.
#[test]
fn stepping_shows_the_pose_and_leaves_the_design_alone() {
    let mut h = sim("press");
    let doc = h.app.session.doc.clone();
    let m = current(&h.app).cloned().unwrap();
    h.app.sim.step = m.marks[3].to;
    h.frames(2);
    assert!(!h.app.session.pending_moves.is_empty(), "the ram is down");
    let blank = doc.occurrence_of(doc.find_component("Press Blank").unwrap()).unwrap().id;
    assert!(h.app.session.visibility.hidden_occurrences.contains(&vec![blank]), "the blank is a cup now");
    assert!(std::sync::Arc::ptr_eq(&doc, &h.app.session.doc));
    h.app.ui.tab = "MODEL".into();
    h.frames(2);
    assert!(h.app.session.pending_moves.is_empty() && h.app.session.visibility.hidden_occurrences.is_empty());
}

#[test]
fn an_edited_step_makes_the_study_again_and_a_wrong_one_says_why() {
    let mut h = sim("line");
    let seconds = |h: &Harness| current(&h.app).unwrap().steps;
    let was = seconds(&h);
    let mut p = h.app.sim.program.clone();
    p[1]["time"] = json!(3.0);
    rebuild(&mut h.app, p);
    assert_eq!(seconds(&h), was + 48, "2.4 s more at 20 a second");
    assert_eq!(h.app.session.doc.assembly.studies.len(), 1);
    let now = seconds(&h);
    let mut p = h.app.sim.program.clone();
    p[1]["to"] = json!("nonsense!");
    rebuild(&mut h.app, p);
    assert!(h.app.sim.error.is_some());
    assert_eq!(seconds(&h), now, "the study is as it was");
    h.frames(2);
}

/// Record: the joints moved by hand become the next step, and go back to the start.
#[test]
fn record_takes_the_pose_as_a_step() {
    let mut h = sim("press");
    let n = h.app.sim.program.len();
    h.app.run("joint.drive", json!({"joint": "Press Ram stroke", "values": ["30 mm"]})).unwrap();
    h.frames(2);
    record(&mut h.app);
    assert_eq!(h.app.sim.error, None);
    assert_eq!(h.app.sim.program.len(), n + 1);
    assert_eq!(h.app.sim.program[n]["to"], json!(30.0));
    let j = h.app.session.doc.assembly.joints.iter().find(|j| j.name == "Press Ram stroke").unwrap();
    assert!(j.values[0].abs() < 1e-9);
}

/// Every form's defaults make something, and the panel draws with each result.
#[test]
fn every_machine_form_makes_its_machine() {
    for id in ["sim.conveyor", "sim.gantry", "sim.sensor", "sim.press"] {
        let mut h = Harness::new();
        h.app.start(id);
        h.frames(2);
        assert_eq!(h.app.ui.tab, TAB);
        let f = h.app.sim.form.take().unwrap_or_else(|| panic!("{id} opens its form"));
        h.app.run(id, form_params(&f).unwrap()).unwrap();
        h.frames(2);
        assert!(!h.app.session.doc.occurrences.is_empty());
    }
}

#[test]
fn step_names_read_in_the_ui_language() {
    assert_eq!(say("Hold Part 1"), "Hold Part 1");
    assert_eq!(say("My own step"), "My own step");
}

/// The panel along the bottom hides nothing: models are fitted, and the view's buttons stand,
/// above it in both layouts.
#[test]
fn models_and_view_buttons_stay_above_the_panel() {
    for mode in [crate::shell::LayoutMode::Docked, crate::shell::LayoutMode::Floating] {
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.ui.layout = mode;
        h.app.run("sim.example", json!({"kind": "press"})).unwrap();
        h.app.ui.tab = TAB.into();
        h.frames(4);
        let top = panel(&h.app).unwrap().top();
        let layout = h.app.viewport.layout.as_ref().unwrap();
        assert!(layout.drawable.is_positive() && layout.drawable.bottom() <= top, "{mode:?}: {:?} under {top}", layout.drawable);
        assert!(layout.navigation.bottom() <= top, "{mode:?}: {:?} under {top}", layout.navigation);
    }
}
