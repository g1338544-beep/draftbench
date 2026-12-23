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
    let sheet = doc.occurrence_of(doc.find_component("Press Formed").unwrap()).unwrap().id;
    assert!(h.app.session.visibility.hidden_occurrences.contains(&vec![sheet]), "the sheet is drawn as it is formed");
    assert!(h.app.session.work_view.as_ref().is_some_and(|w| w.parts.len() == 1 && w.legend.is_some()));
    assert!(std::sync::Arc::ptr_eq(&doc, &h.app.session.doc));
    h.app.ui.tab = "MODEL".into();
    h.frames(2);
    assert!(h.app.session.work_view.is_none());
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
    for id in ["sim.conveyor", "sim.gantry", "sim.sensor", "sim.press", "sim.robot", "sim.machine", "sim.fence", "sim.rack"] {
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

/// The counters: each part counted once as it passes a sensor, and on through the cycles.
#[test]
fn counters_count_the_parts_past_each_sensor() {
    let h = sim("line");
    let m = current(&h.app).unwrap();
    assert_eq!(counted(&h.app, m, 0.0, 0), [("S1".to_string(), 0)]);
    assert_eq!(counted(&h.app, m, f64::from(m.steps), 0), [("S1".to_string(), 1)]);
    assert_eq!(counted(&h.app, m, 0.0, 2), [("S1".to_string(), 2)]);
}

/// A robot's hand led with the pointer keeps its tool upright, and Record makes a step of it.
#[test]
fn a_robot_led_by_its_hand_is_recorded_as_a_step() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.run("sim.robot", json!({})).unwrap();
    h.app.start("sim.program");
    h.frames(2);
    let hand = json!("Robot Hand");
    let r = h.app.run("joint.reach", json!({"occurrence": hand, "point": [450, 250, 400], "z": [0, 0, 1], "axis": [0, 0, 1]})).unwrap();
    assert_eq!(r["reached"], true, "{r}");
    let n = h.app.sim.program.len();
    record(&mut h.app);
    assert_eq!(h.app.sim.error, None);
    assert_eq!(h.app.sim.program.len(), n + 1);
    assert!(h.app.sim.program[n]["together"].as_array().unwrap().len() >= 4);
}

/// Live: a switch pressed in the panel runs its conveyor on the screen, and leaving puts the
/// design back as it was.
#[test]
fn live_switches_run_the_machines_and_leave_the_design_alone() {
    let mut h = sim("line");
    let doc = h.app.session.doc.clone();
    h.app.start("sim.live");
    h.frames(3);
    assert!(h.app.sim.live.on());
    let at = crate::scenario::rect_of("sim:live:Infeed").expect("the conveyor's switch is drawn").center();
    h.call("ui.click", json!({"x": at.x, "y": at.y}));
    h.frames(30);
    assert!(!h.app.session.pending_moves.is_empty(), "the parts travel");
    assert!(std::sync::Arc::ptr_eq(&doc, &h.app.session.doc));
    rest(&mut h.app);
    assert!(!h.app.sim.live.on() && h.app.session.pending_moves.is_empty());
}

/// Owner: "if the program lacks a command (a long presentation video), make it": Save video (MP4)
/// plays the job once from its start, tells the host when to film and when to stop, and leaves
/// the panel as it was.
#[test]
fn a_video_films_the_job_played_once() {
    use std::cell::RefCell;
    use std::rc::Rc;
    let mut h = sim("press");
    let calls: Rc<RefCell<Vec<String>>> = Rc::default();
    let (started, stopped) = (calls.clone(), calls.clone());
    h.app.services.video = Some(VideoRecorder {
        start: Box::new(move |part, name| {
            assert!(part.iter().all(|x| (0.0..=1.0).contains(x)) && part[2] > 0.1 && part[3] > 0.1, "{part:?}");
            started.borrow_mut().push(format!("start {name}"));
            Ok(())
        }),
        stop: Box::new(move || {
            stopped.borrow_mut().push("stop".into());
            Ok(())
        }),
    });
    h.app.sim.speed = SPEEDS.len() - 1;
    let name = current(&h.app).unwrap().name.clone();
    let (looping, folded) = (h.app.sim.looping, h.app.sim.folded);
    start_video(&mut h.app);
    h.frames(6);
    assert_eq!(*calls.borrow(), [format!("start {name}")]);
    // On to the end of the job, whatever a frame's time is here.
    h.app.sim.step = f64::from(current(&h.app).unwrap().steps) - 1.0;
    for _ in 0..1000 {
        if h.app.sim.video.is_none() {
            break;
        }
        h.frames(1);
    }
    assert!(h.app.sim.video.is_none(), "it ends with the job");
    assert_eq!(*calls.borrow(), [format!("start {name}"), "stop".to_string()]);
    assert_eq!((h.app.sim.looping, h.app.sim.folded, h.app.sim.playing), (looping, folded, false));

    // Leaving the tab ends a video too; a host that can't record says so.
    start_video(&mut h.app);
    h.frames(6);
    h.app.ui.tab = "MODEL".into();
    h.frames(2);
    assert!(h.app.sim.video.is_none() && calls.borrow().last().is_some_and(|c| c == "stop"));
    h.app.ui.tab = TAB.into();
    h.app.services.video = Some(VideoRecorder { start: Box::new(|_, _| Err("no".into())), stop: Box::new(|| Ok(())) });
    start_video(&mut h.app);
    h.frames(6);
    assert!(h.app.sim.video.is_none());
}

/// The window follows the clicks: solids come in and go out, an edge gives the way, what is made
/// moves on the screen only, and its out and back become steps.
#[test]
fn solids_clicked_are_made_to_move_and_put_in_the_steps() {
    use solidcraft_engine::Sel;
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.run("solid.box", json!({"length": 300, "width": 60, "height": 20, "body_name": "Rail"})).unwrap();
    h.app.run("solid.box", json!({"corner": [0, 0, 20], "length": 60, "width": 60, "height": 40, "body_name": "Slide", "operation": "new"})).unwrap();
    h.app.start("sim.mover");
    h.frames(2);
    let face = |b: &str| Sel::Face { body: b.into(), index: 0, point: solidcraft_engine::geom::Vec3::ZERO };
    h.app.session.selection = vec![face("Slide"), face("Rail")];
    h.frames(2);
    assert_eq!(h.app.session.selection, [Sel::Body { name: "Slide".into() }, Sel::Body { name: "Rail".into() }]);
    // Clicked again with Ctrl, the rail goes out.
    h.app.session.selection.push(face("Rail"));
    h.frames(2);
    assert_eq!(h.app.session.selection, [Sel::Body { name: "Slide".into() }]);
    let press = |h: &mut Harness, n: &str| {
        let at = crate::scenario::rect_of(n).unwrap_or_else(|| panic!("{n} is drawn")).center();
        h.call("ui.click", json!({"x": at.x, "y": at.y}));
        h.frames(4);
    };
    press(&mut h, "sim:mover:aim");
    let rail = h.app.session.world_state().body("Rail").unwrap().mesh();
    let index = rail.edges.iter().position(|e| (e[0] - e[e.len() - 1]).x.abs() > 100.0).unwrap();
    h.app.session.selection = vec![Sel::Edge { body: "Rail".into(), index, point: rail.edges[index][0] }];
    h.frames(2);
    press(&mut h, "sim:mover:make");
    let doc = h.app.session.doc.clone();
    assert_eq!(doc.assembly.joints.len(), 1);
    h.frames(20);
    let moved = h.app.session.pending_moves.values().next().expect("it is shown moving").clone();
    let p = solidcraft_engine::doc::apply_point(&moved, solidcraft_engine::geom::Vec3::ZERO);
    assert!(p.x > 0.0 && p.y.abs() + p.z.abs() < 1e-9, "{p:?}");
    assert!(std::sync::Arc::ptr_eq(&doc, &h.app.session.doc));
    press(&mut h, "sim:mover:flip");
    assert_eq!(h.app.session.doc.assembly.joints.len(), 1, "made again, not twice");
    press(&mut h, "sim:mover:steps");
    assert_eq!(current(&h.app).unwrap().marks.len(), 2);
    press(&mut h, "sim:mover:next");
    h.app.start("solid.extrude");
    h.frames(3);
    assert!(h.app.sim.mover.is_none() && h.app.session.pending_moves.is_empty());
}

/// Shown to a customer: nothing of the program is drawn, the job plays to its numbers, and Esc
/// gives back the camera and the design as they were.
#[test]
fn a_customer_sees_the_job_and_esc_gives_the_program_back() {
    let mut h = sim("line");
    let (doc, cam) = (h.app.session.doc.clone(), h.app.cam);
    h.app.start("sim.present");
    h.frames(3);
    let at = crate::scenario::rect_of("sim:present:show").expect("the button is drawn").center();
    h.call("ui.click", json!({"x": at.x, "y": at.y}));
    h.frames(200);
    assert!(present::active(&h.app));
    assert!(panel(&h.app).is_none() && h.app.shell.browser.is_none());
    assert!(!h.app.session.pending_moves.is_empty(), "the job plays");
    h.call("ui.key", json!({"key": "Escape"}));
    h.frames(3);
    assert!(!present::active(&h.app));
    assert_eq!(format!("{cam:?}"), format!("{:?}", h.app.cam));
    assert!(h.app.session.pending_moves.is_empty() && std::sync::Arc::ptr_eq(&doc, &h.app.session.doc));
    assert!(panel(&h.app).is_some());
}
