//! Assembly dialogs: New Component, Joint, As-built Joint, Joint Origin, Rigid Group, Drive
//! Joints, Motion Link, Gear, Rack and Pinion, Screw, Cam (`dialogs_coupling`) and Interference. Joint origins are picked by hovering geometry: a face
//! snaps to its centre (or a round face to the centre of its nearer end), an edge to its middle
//! (a round edge to its centre), a vertex to itself; the snap shows as a glyph with its z axis
//! before the click. Joints and drives preview on the placed (world) model: the moving
//! component shows where it goes, and with Animate the joint plays its motion.

use crate::fonts::RichTextExt as _;
use crate::ui_kit::{choice_row, expr_row, text_row};
use egui::{Color32, Pos2, RichText, Stroke, vec2};
use serde_json::{Value, json};
use solidcraft_engine::Sel;
use solidcraft_engine::Session;
use solidcraft_engine::doc::expr::Kind as ValueKind;
use solidcraft_engine::doc::joints::JointKind;
use solidcraft_engine::geom::{Aabb3, Mesh, Vec3};

use crate::SolveApp;
use crate::dialogs::{Dialog, Kind, combo, field, form_row};
use crate::preview::{Built, Colors};
use crate::selection::{BODIES, EDGES, FACES, SelInput, SelectionExt as _, VERTICES, items as sel_items, point_value as pt, polyline_mid};
use crate::theme::Tokens;

use crate::viewport::Proj;

#[path = "dialogs_trace.rs"]
mod trace;
pub(crate) use trace::stop_text;
pub use trace::{TraceForm, picked_point};

/// Joint types in the order the Type box lists them (command names).
pub const TYPES: [&str; 14] = [
    "rigid",
    "revolute",
    "slider",
    "cylindrical",
    "pin_slot",
    "planar",
    "ball",
    "parallel",
    "perpendicular",
    "angle",
    "point_on_plane",
    "point_on_line",
    "line_on_plane",
    "pin_path",
];
/// The As-Built joint's axis choices: as the Position gives it, or along X, Y or Z.
const AXIS_LABELS: [&str; 4] = ["As picked", "X", "Y", "Z"];

fn axis_dir(axis: usize) -> Option<[f64; 3]> {
    match axis {
        1 => Some([1.0, 0.0, 0.0]),
        2 => Some([0.0, 1.0, 0.0]),
        3 => Some([0.0, 0.0, 1.0]),
        _ => None,
    }
}

const TYPE_LABELS: [&str; 14] = [
    "Rigid",
    "Revolute",
    "Slider",
    "Cylindrical",
    "Pin-slot",
    "Planar",
    "Ball",
    "Parallel",
    "Perpendicular",
    "Angle",
    "Point on plane",
    "Point on line",
    "Line on plane",
    "Pin in Path",
];

/// The pin's slot: its centre line (sketch curves or model edges), for a Pin in Path joint.
const SLOT_PATH: &str = "Slot path";

/// Joints with one axis of their own (turning or sliding on it): the As-Built Axis applies.
fn has_axis(kind: JointKind) -> bool {
    matches!(
        kind,
        JointKind::Revolute | JointKind::Slider | JointKind::Cylindrical | JointKind::PinSlot | JointKind::PinPath | JointKind::PointOnLine
    )
}

/// The As-Built dialog's inputs follow its type (owner: each type shows only what it uses):
/// a Pin in Path joint picks its slot's centre line too.
pub fn sync_inputs(d: &mut crate::dialogs::Dialog) {
    let Kind::Assembly(Asm::Joint(f)) = &d.kind else { return };
    if !f.as_built || f.editing.is_some() {
        return;
    }
    let want = f.joint_kind() == JointKind::PinPath;
    let has = d.inputs.iter().position(|i| i.label == SLOT_PATH);
    match (want, has) {
        (true, None) => d.inputs.push(SelInput::new(SLOT_PATH, crate::selection::CURVES | EDGES | FACES, true)),
        (false, Some(i)) => {
            d.inputs.remove(i);
            d.active = d.active.min(d.inputs.len().saturating_sub(1));
        }
        _ => {}
    }
}
thread_local! {
    /// The joint command the Joint dialog's Placement switched to: started on the dialog's next
    /// close, with the parts picked so far selected.
    pub(crate) static SWITCH: std::cell::Cell<Option<&'static str>> = const { std::cell::Cell::new(None) };
}

/// What a joint origin input accepts (snaps on faces, edges and vertices).
pub const SNAPS: u16 = FACES | EDGES | VERTICES;
/// Commands whose effect is where occurrences sit (previewed on the placed model).
const MOVES: [&str; 12] = [
    "joint.create",
    "joint.as_built",
    "joint.drive",
    "joint.edit",
    "joint.limits",
    "joint.rigid_group",
    "joint.gear",
    "joint.rack_pinion",
    "joint.screw",
    "joint.cam",
    "parts.insert",
    "parts.fastener",
];

#[derive(Clone, Debug)]
pub enum Asm {
    NewComponent {
        name: String,
        activate: bool,
    },
    Joint(Box<JointForm>),
    JointOrigin {
        name: String,
        hover: Hover,
    },
    RigidGroup,
    /// `focus`: the first value takes the keyboard (its text selected) on the next frame.
    Drive {
        joint: usize,
        values: Vec<String>,
        focus: bool,
        /// More joints driven at the same time, each by its own value (owner: up to four
        /// apart): an index into the movable joints' list (None: not used) and its value.
        more: [(Option<usize>, String); 3],
    },
    MotionLink {
        a: usize,
        b: usize,
        ia: usize,
        ib: usize,
        ratio: String,
        offset: String,
    },
    Coupling(Box<crate::dialogs_coupling::CouplingForm>),
    Cam(Box<crate::dialogs_coupling::cam::CamForm>),
    Interference {
        result: Option<Value>,
        overlaps: Vec<Mesh>,
        of: Vec<Sel>,
        /// Pairs closer than this (mm, as typed) are listed too.
        clearance: String,
    },
    /// Motion Trace: a picked point's path, previewed; OK keeps it as a 3D sketch spline.
    Trace(Box<TraceForm>),
    /// Air Cylinder: a barrel, a rod and the slider between them (`axis`: X, Y, Z, -X, -Y, -Z).
    AirCylinder {
        bore: String,
        stroke: String,
        axis: usize,
    },
    /// Motion Sequence: moves one after another, each (joint, to, seconds); a joint index of
    /// `usize::MAX` is a wait.
    Sequence {
        name: String,
        moves: Vec<(usize, String, String)>,
    },
    /// Spring: its two ends picked; coil radius, wire and turns typed.
    Spring {
        radius: String,
        wire: String,
        turns: String,
    },
    /// Roller on Surface: the roller and the surface picked; the way it travels and how far.
    Roller {
        direction: usize,
        length: String,
    },
    /// Part Feeder: the part picked; how many queue, their gap, the feed way and the index time.
    Feeder {
        count: String,
        gap: String,
        direction: usize,
        time: String,
    },
    /// Wedge Cam: the wedge's slider and the follower's joint (indices into the joints); the
    /// wedge and the roller picked.
    Wedge {
        a: usize,
        b: usize,
    },
    /// Gripper: the body and its fingers picked, the stroke typed.
    Gripper {
        stroke: String,
    },
    /// Pick and Place: the lift, travel and (optional) grip joints and their values.
    PickPlace {
        lift: usize,
        travel: usize,
        grip: usize,
        values: [String; 7],
    },
}

const CYLINDER_AXES: [&str; 6] = ["X", "Y", "Z", "-X", "-Y", "-Z"];

/// The snap under the cursor, remembered for the selection it was found for.
pub type Hover = Option<(Sel, Option<SnapPt>)>;

/// The Joint and As-built Joint dialogs.
#[derive(Clone, Debug)]
pub struct JointForm {
    pub as_built: bool,
    /// Editing this joint (its origins stay; type, alignment and limits change).
    pub editing: Option<u64>,
    pub kind: usize,
    /// Flip B relative to the mate (faces apart instead of together).
    pub flip: bool,
    pub angle: String,
    pub offset: [String; 3],
    /// Per joint value: limited, minimum, maximum.
    pub limits: Vec<(bool, String, String)>,
    pub animate: bool,
    /// Animation phase, 0…1.
    pub phase: f64,
    pub hover: Hover,
    /// As-built: the joint's axis as picked (0), or turned onto X, Y or Z (owner's request: a
    /// round edge along a rod gives an axis along it, and the pin turns about Z).
    pub axis: usize,
    /// As-built with several moving parts: 0 they move together, 1 they open and close as a
    /// gripper's fingers (each its own joint; the ones across the middle go the other way).
    pub gripper: usize,
    /// Pin in Path: the slot is on the fixed part (0) or on the moving one (1).
    pub slot_on: usize,
}

impl JointForm {
    fn new(as_built: bool) -> JointForm {
        JointForm {
            as_built,
            editing: None,
            kind: 0,
            flip: false,
            angle: "0 deg".into(),
            offset: ["0 mm".into(), "0 mm".into(), "0 mm".into()],
            limits: Vec::new(),
            animate: false,
            phase: 0.0,
            hover: None,
            axis: 0,
            gripper: 0,
            slot_on: 0,
        }
    }

    fn joint_kind(&self) -> JointKind {
        TYPES.get(self.kind).and_then(|t| JointKind::parse(t)).unwrap_or(JointKind::Rigid)
    }

    /// Limits rows sized to the joint's values.
    fn fit_limits(&mut self) {
        let k = self.joint_kind();
        let n = k.dofs().len();
        while self.limits.len() < n {
            let i = self.limits.len();
            self.limits.push(if k.is_angle(i) { (false, "-90 deg".into(), "90 deg".into()) } else { (false, "0 mm".into(), "20 mm".into()) });
        }
        self.limits.truncate(n);
    }
}

impl Asm {
    pub fn title(&self) -> &'static str {
        match self {
            Asm::NewComponent { .. } => "NEW COMPONENT",
            Asm::Joint(j) if j.editing.is_some() => "EDIT JOINT",
            Asm::Joint(j) if j.as_built => "AS-BUILT JOINT",
            Asm::Joint(_) => "JOINT",
            Asm::JointOrigin { .. } => "JOINT ORIGIN",
            Asm::RigidGroup => "RIGID GROUP",
            Asm::Drive { .. } => "DRIVE JOINTS",
            Asm::MotionLink { .. } => "MOTION LINK",
            Asm::AirCylinder { .. } => "AIR CYLINDER",
            Asm::Sequence { .. } => "MOTION SEQUENCE",
            Asm::PickPlace { .. } => "PICK AND PLACE",
            Asm::Gripper { .. } => "GRIPPER",
            Asm::Spring { .. } => "SPRING",
            Asm::Roller { .. } => "ROLLER ON SURFACE",
            Asm::Feeder { .. } => "PART FEEDER",
            Asm::Wedge { .. } => "WEDGE CAM",
            Asm::Coupling(f) => match f.command {
                "joint.gear" => "GEAR",
                "joint.rack_pinion" => "RACK AND PINION",
                _ => "SCREW",
            },
            Asm::Cam(_) => "CAM",
            Asm::Interference { .. } => "INTERFERENCE",
            Asm::Trace(_) => "MOTION TRACE",
        }
    }

    pub fn previews(&self) -> bool {
        matches!(self, Asm::Joint(_) | Asm::Drive { .. } | Asm::RigidGroup | Asm::Coupling(_) | Asm::Cam(_))
    }
}

/// The dialog for an assembly command: its state and selection inputs.
pub fn start(app: &SolveApp, id: &str) -> Option<(Kind, Vec<SelInput>)> {
    let s = &app.session;
    let (asm, inputs) = match id {
        "component.create" => (Asm::NewComponent { name: String::new(), activate: true }, vec![SelInput::new("Bodies (optional)", BODIES, true)]),
        "joint.create" => {
            (Asm::Joint(Box::new(JointForm::new(false))), vec![SelInput::new("Fixed part", SNAPS, false), SelInput::new("Moving part", SNAPS, false)])
        }
        // Named as the Joint dialog names them (owner's request): the part that stays, the part
        // that moves, then where the joint is.
        "joint.as_built" => (
            Asm::Joint(Box::new(JointForm::new(true))),
            // Several moving parts move as one (owner: two blocks sliding together).
            vec![SelInput::new("Fixed part", BODIES, false), SelInput::new("Moving part", BODIES, true), SelInput::new("Position", SNAPS, false)],
        ),
        "joint.origin" => (Asm::JointOrigin { name: String::new(), hover: None }, vec![SelInput::new("Snap", SNAPS, false)]),
        "joint.rigid_group" => (Asm::RigidGroup, vec![SelInput::new("Components", BODIES, true)]),
        "joint.drive" => {
            let joint = picked_joint(app);
            (Asm::Drive { joint, values: current_values(s, joint), focus: true, more: Default::default() }, vec![])
        }
        "motion.trace" => (Asm::Trace(Box::new(trace::form(s, picked_joint(app)))), vec![SelInput::new("Point", SNAPS, false)]),
        "joint.motion_link" => {
            let b = usize::from(movable(s).len() > 1);
            (Asm::MotionLink { a: 0, b, ia: 0, ib: 0, ratio: "1".into(), offset: "0".into() }, vec![])
        }
        "parts.air_cylinder" => (
            Asm::AirCylinder { bore: "20 mm".into(), stroke: "50 mm".into(), axis: 2 },
            vec![SelInput::new("Back end (point, optional)", SNAPS, false)],
        ),
        "motion.sequence" => {
            let first = movable(s).first().copied().unwrap_or(0);
            (Asm::Sequence { name: "Sequence".into(), moves: vec![(first, String::new(), "1".into())] }, vec![])
        }
        "motion.spring" => (
            Asm::Spring { radius: "5 mm".into(), wire: "1 mm".into(), turns: "8".into() },
            vec![SelInput::new("End 1 (a point on a part)", SNAPS, false), SelInput::new("End 2 (a point on the other part)", SNAPS, false)],
        ),
        "motion.roller" => (
            Asm::Roller { direction: 0, length: "100 mm".into() },
            vec![SelInput::new("Roller (a wheel on the surface)", BODIES, false), SelInput::new("Surface (what it rolls over)", BODIES, false)],
        ),
        "joint.wedge" => {
            let m = movable(s);
            let kind = |i: usize, k: JointKind| s.doc.assembly.joints.get(i).is_some_and(|j| j.kind == k);
            let a = m.iter().copied().find(|i| kind(*i, JointKind::Slider)).unwrap_or(0);
            // The next lever not yet driven by a link (one Wedge Cam per lever).
            let driven = |i: usize| s.doc.assembly.joints.get(i).is_some_and(|j| s.doc.assembly.links.iter().any(|l| l.b == j.id));
            let b = m
                .iter()
                .copied()
                .find(|i| *i != a && kind(*i, JointKind::Revolute) && !driven(*i))
                .or_else(|| m.iter().copied().find(|i| *i != a && kind(*i, JointKind::Revolute)))
                .or_else(|| m.iter().copied().find(|i| *i != a))
                .unwrap_or(0);
            (
                Asm::Wedge { a, b },
                vec![SelInput::new("Wedge or cone (body)", BODIES, false), SelInput::new("Roller (optional: found on the lever)", BODIES, false)],
            )
        }
        "parts.feeder" => (
            Asm::Feeder { count: "4".into(), gap: "5 mm".into(), direction: 0, time: "1".into() },
            vec![SelInput::new("Part to feed", BODIES, false)],
        ),
        "motion.gripper" => (
            Asm::Gripper { stroke: "10 mm".into() },
            vec![SelInput::new("Gripper body (holds the fingers)", BODIES, false), SelInput::new("Fingers (2 or more)", BODIES, true)],
        ),
        "motion.pick_place" => {
            let m = movable(s);
            let (lift, travel) = (m.first().copied().unwrap_or(0), m.get(1).copied().unwrap_or(0));
            (Asm::PickPlace { lift, travel, grip: usize::MAX, values: Default::default() }, vec![])
        }
        "joint.gear" | "joint.rack_pinion" | "joint.screw" => crate::dialogs_coupling::start(app, id)?,
        "joint.cam" => crate::dialogs_coupling::cam::start(app),
        "inspect.interference" => (
            Asm::Interference { result: None, overlaps: Vec::new(), of: Vec::new(), clearance: "0".into() },
            vec![SelInput::new("Bodies (all if none)", BODIES, true)],
        ),
        _ => return None,
    };
    Some((Kind::Assembly(asm), inputs))
}

/// What an open dialog starts on when the control channel's `ui.start` passes `params`. Drive
/// Joints takes `joint` (id or name) and `values` (numbers: degrees or millimetres; text: an
/// expression), as `joint.drive` does. Nothing is driven until OK.
pub fn preset(s: &Session, k: &mut Asm, p: &Value) -> Result<(), String> {
    let Asm::Drive { joint, values, .. } = k else { return Err(format!("{} takes no params yet", k.title())) };
    let o = p.as_object().ok_or("`params` must be an object")?;
    if let Some(key) = o.keys().find(|k| !matches!(k.as_str(), "joint" | "values")) {
        return Err(format!("unknown param `{key}` (Drive Joints takes joint, values)"));
    }
    if let Some(v) = o.get("joint") {
        let key = match v {
            Value::Number(n) => n.to_string(),
            Value::String(x) => x.clone(),
            _ => return Err("`joint` must be an id or a name".into()),
        };
        let i = s.doc.assembly.joints.iter().position(|j| j.id.to_string() == key || j.name == key).ok_or_else(|| format!("no joint `{key}`"))?;
        if !movable(s).contains(&i) {
            return Err(format!("joint `{key}` is rigid: it has nothing to drive"));
        }
        *joint = i;
        *values = current_values(s, i);
    }
    if let Some(v) = o.get("values") {
        let j = s.doc.assembly.joints.get(*joint).ok_or("no joint that moves yet")?;
        let list = v.as_array().ok_or("`values` must be a list")?;
        if list.len() > values.len() {
            return Err(format!("`{}` takes {} value(s)", j.name, values.len()));
        }
        for (i, (slot, v)) in values.iter_mut().zip(list).enumerate() {
            *slot = match v {
                Value::Number(n) => {
                    let x = n.as_f64().filter(|x| x.is_finite() && x.abs() < 1e9).ok_or("values must be finite numbers")?;
                    num(x, if j.kind.is_angle(i) { "deg" } else { "mm" })
                }
                Value::String(t) if t.len() <= 1000 => t.clone(),
                _ => return Err("values must be numbers or expressions".into()),
            };
        }
    }
    Ok(())
}

/// The joint picked in the browser, else the first that moves (an index into the design's joints).
fn picked_joint(app: &SolveApp) -> usize {
    let s = &app.session;
    let list = movable(s);
    let picked =
        app.tree.picked_joints.iter().find_map(|id| list.iter().copied().find(|i| s.doc.assembly.joints.get(*i).is_some_and(|j| j.id == *id)));
    picked.or(list.first().copied()).unwrap_or(0)
}

/// Indices (into the design's joints) of joints that move (not rigid).
fn movable(s: &Session) -> Vec<usize> {
    s.doc.assembly.joints.iter().enumerate().filter(|(_, j)| j.kind != JointKind::Rigid).map(|(i, _)| i).collect()
}

/// A joint's values as the Drive dialog shows them (degrees, millimetres).
fn current_values(s: &Session, index: usize) -> Vec<String> {
    let Some(j) = s.doc.assembly.joints.get(index) else { return Vec::new() };
    (0..j.kind.dofs().len())
        .map(|i| {
            let v = j.values.get(i).copied().unwrap_or(0.0);
            if j.kind.is_angle(i) { num(v.to_degrees(), "deg") } else { num(v, "mm") }
        })
        .collect()
}

/// A value with its unit, without trailing zeros ("12 mm", "37.5 deg").
pub(crate) fn num(v: f64, unit: &str) -> String {
    format!("{} {unit}", crate::dialogs_coupling::trim(v))
}

/// The Edit Joint dialog for a joint (by id).
pub fn edit_joint(app: &SolveApp, id: u64) -> Option<Dialog> {
    let j = app.session.doc.assembly.joints.iter().find(|j| j.id == id)?;
    let mut f = JointForm::new(false);
    f.editing = Some(id);
    f.kind = TYPES.iter().position(|t| JointKind::parse(t) == Some(j.kind)).unwrap_or(0);
    f.flip = j.flip;
    // An offset or angle typed as an expression shows (and is sent back) as that expression, so
    // the joint keeps following its parameters.
    f.angle = j.exprs.angle.clone().unwrap_or_else(|| num(j.angle.to_degrees(), "deg"));
    f.offset[2] = j.exprs.offset.clone().unwrap_or_else(|| num(j.offset, "mm"));
    f.fit_limits();
    for (i, l) in f.limits.iter_mut().enumerate() {
        if let Some(Some((lo, hi))) = j.limits.get(i) {
            let fmt = |v: f64| if j.kind.is_angle(i) { num(v.to_degrees(), "deg") } else { num(v, "mm") };
            *l = (true, fmt(*lo), fmt(*hi));
        }
    }
    // Its parts and places can be picked again (owner); left empty, the joint keeps them.
    let mut d = Dialog::new(
        Kind::Assembly(Asm::Joint(Box::new(f))),
        vec![SelInput::new("Fixed part (pick to change)", SNAPS, false), SelInput::new("Moving part (pick to change)", SNAPS, false)],
    );
    d.active = 0;
    Some(d)
}

/// The Drive Joints dialog on a joint (by id).
/// Edit Joint with its motion playing (the browser's Animate Joint).
pub fn animate_joint(app: &SolveApp, id: u64) -> Option<Dialog> {
    let mut d = edit_joint(app, id)?;
    if let Kind::Assembly(Asm::Joint(f)) = &mut d.kind {
        f.animate = true;
    }
    Some(d)
}

/// Frame the two components a joint connects (the browser's Find in Window).
pub fn find_joint(app: &mut SolveApp, id: u64) {
    let s = &app.session;
    let Some(j) = s.doc.assembly.joints.iter().find(|j| j.id == id) else { return };
    let bb = occurrence_bounds(s, &[j.a.occurrence, j.b.occurrence]);
    if bb.is_empty() {
        return;
    }
    let mut cam = app.cam;
    cam.fit(&bb);
    app.animate_to(cam);
}

/// The box around the bodies of occurrences (and of the occurrences inside them), where they
/// are placed; occurrence 0 is the root, holding the bodies outside every occurrence.
pub fn occurrence_bounds(s: &Session, occs: &[u64]) -> Aabb3 {
    let model = s.model.state();
    let world = s.world_state();
    let mut bb = Aabb3::default();
    for (name, _, path, _) in s.doc.body_frames(&model) {
        let on = occs.iter().any(|o| if *o == 0 { path.is_empty() } else { path.contains(o) });
        if on && let Some(b) = world.body(&name) {
            bb = bb.union(&b.mesh().bounds());
        }
    }
    bb
}

pub fn drive_joint(app: &SolveApp, id: u64) -> Option<Dialog> {
    let joint = app.session.doc.assembly.joints.iter().position(|j| j.id == id)?;
    Some(Dialog::new(
        Kind::Assembly(Asm::Drive { joint, values: current_values(&app.session, joint), focus: true, more: Default::default() }),
        vec![],
    ))
}

// ---- snaps ----

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SnapKind {
    FaceCenter,
    CircleCenter,
    EdgeMid,
    Vertex,
}

/// A joint origin snap (world): where it sits, its z axis, and the command's origin parameter.
#[derive(Clone, Debug)]
pub struct SnapPt {
    pub at: Vec3,
    pub z: Vec3,
    pub kind: SnapKind,
    pub param: Value,
}

/// The occurrence placing a body (0: the root design), when the body is its primary instance.
pub(crate) fn occurrence_of_body(s: &Session, body: &str) -> Option<u64> {
    let st = s.world_state();
    let b = st.body(body)?;
    let comp = s.doc.model_body_component(b);
    if comp == 0 { Some(0) } else { s.doc.occurrence_of(comp).map(|o| o.id) }
}

/// Centre and unit normal of the circle through a polyline's points, if it lies on one.
pub fn circle_of(pts: &[Vec3]) -> Option<(Vec3, Vec3)> {
    let n = pts.len();
    if n < 4 {
        return None;
    }
    let (a, b, c) = (*pts.first()?, *pts.get(n / 3)?, *pts.get(2 * n / 3)?);
    let (ab, ac) = (b - a, c - a);
    let nn = ab.cross(ac);
    let l2 = nn.len2();
    if l2 < 1e-18 {
        return None;
    }
    let center = a + (nn.cross(ab) * ac.len2() + ac.cross(nn) * ab.len2()) / (2.0 * l2);
    let r = center.dist(a);
    if !r.is_finite() || r > 1e6 {
        return None;
    }
    let tol = (r * 2e-3).max(1e-6);
    let normal = nn.normalized()?;
    pts.iter().all(|p| (p.dist(center) - r).abs() < tol && (*p - center).dot(normal).abs() < tol).then_some((center, normal))
}

/// Normal of the mesh face `f` near `p`.
fn face_normal_near(m: &Mesh, f: u32, p: Vec3) -> Option<Vec3> {
    m.triangles
        .iter()
        .zip(&m.tri_face)
        .filter(|(_, tf)| **tf == f)
        .filter_map(|(t, _)| m.tri(t))
        .min_by(|a, b| ((a[0] + a[1] + a[2]) / 3.0).dist(p).total_cmp(&((b[0] + b[1] + b[2]) / 3.0).dist(p)))
        .and_then(|[a, b, c]| (b - a).cross(c - a).normalized())
}

/// The snap a picked item stands for (world coordinates, as the viewport shows them).
pub fn snap_of(s: &Session, sel: &Sel) -> Option<SnapPt> {
    let st = s.world_state();
    let (body, mut snap) = match sel {
        Sel::Face { body, index, point } => {
            let b = st.body(body)?;
            let tol = (b.body.size() * 2e-3).max(1e-3);
            let f = b.body.faces(tol).ok()?.into_iter().find(|f| f.index == *index)?;
            match f.plane_normal {
                Some(n) => (body, SnapPt { at: f.centroid, z: n, kind: SnapKind::FaceCenter, param: json!({"face": pt(*point)}) }),
                None => {
                    let c = solidcraft_engine::kernel::cylinder_face_at(&b.body, *point)?;
                    let sv = (*point - c.axis_point).dot(c.axis);
                    let (at, dir) = if (sv - c.start).abs() <= (c.end - sv).abs() { (c.start, -1.0) } else { (c.end, 1.0) };
                    (
                        body,
                        SnapPt {
                            at: c.axis_point + c.axis * at,
                            z: c.axis * dir,
                            kind: SnapKind::CircleCenter,
                            param: json!({"circle": pt(*point)}),
                        },
                    )
                }
            }
        }
        Sel::Edge { body, index, point } => {
            let b = st.body(body)?;
            let m = b.mesh();
            let e = m.edges.get(*index)?;
            match circle_of(e) {
                Some((c, n)) => {
                    // The axis points out of the material: away from the faces' side.
                    let faces = m.edge_faces.get(*index).cloned().unwrap_or_default();
                    let out = faces.iter().filter_map(|f| face_normal_near(&m, *f, *point)).fold(Vec3::ZERO, |a, x| a + x);
                    let z = if out.dot(n) < 0.0 { -n } else { n };
                    (body, SnapPt { at: c, z, kind: SnapKind::CircleCenter, param: json!({"point": pt(c), "z": pt(z)}) })
                }
                None => {
                    let mid = polyline_mid(e);
                    let z = m.edge_faces.get(*index).and_then(|fs| fs.first()).and_then(|f| face_normal_near(&m, *f, mid)).unwrap_or(Vec3::Z);
                    (body, SnapPt { at: mid, z, kind: SnapKind::EdgeMid, param: json!({"point": pt(mid), "z": pt(z)}) })
                }
            }
        }
        Sel::Vertex { body, point } => {
            let b = st.body(body)?;
            let m = b.mesh();
            let tol = (b.body.size() * 1e-4).max(1e-6);
            let ends_here = |e: &Vec<Vec3>| e.first().is_some_and(|a| a.dist(*point) < tol) || e.last().is_some_and(|a| a.dist(*point) < tol);
            // The seam point of a round edge (a hole's or a boss's rim) stands for the circle: a
            // pick near the rim snaps to its centre, with the circle's axis, not to a point whose
            // axis is just "up" (the owner's rod was stood across the cylinder that way).
            let round = m.edges.iter().enumerate().find_map(|(i, e)| if ends_here(e) { circle_of(e).map(|cn| (i, cn)) } else { None });
            if let Some((i, (c, n))) = round {
                let faces = m.edge_faces.get(i).cloned().unwrap_or_default();
                let out = faces.iter().filter_map(|f| face_normal_near(&m, *f, *point)).fold(Vec3::ZERO, |a, x| a + x);
                let z = if out.dot(n) < 0.0 { -n } else { n };
                (body, SnapPt { at: c, z, kind: SnapKind::CircleCenter, param: json!({"point": pt(c), "z": pt(z)}) })
            } else {
                // A corner: its axis points out of the material, along the faces' normals there.
                let mut out = Vec3::ZERO;
                for (i, e) in m.edges.iter().enumerate().filter(|(_, e)| ends_here(e)).take(16) {
                    for f in m.edge_faces.get(i).cloned().unwrap_or_default() {
                        if let Some(n) = face_normal_near(&m, f, *point) {
                            out = out + n;
                        }
                    }
                }
                let z = out.normalized().unwrap_or(Vec3::Z);
                (body, SnapPt { at: *point, z, kind: SnapKind::Vertex, param: json!({"point": pt(*point), "z": pt(z)}) })
            }
        }
        _ => return None,
    };
    if let (Some(occ), Value::Object(m)) = (occurrence_of_body(s, body), &mut snap.param) {
        m.insert("occurrence".into(), json!(occ));
    }
    Some(snap)
}

/// A snap moved across its own plane by (x, y) (the joint's offset), as an explicit frame.
fn shifted(s: &SnapPt, x: f64, y: f64) -> Value {
    let ax = s.z.any_perp();
    let ay = s.z.cross(ax);
    let mut p = json!({"frame": {"origin": pt(s.at + ax * x + ay * y), "z": pt(s.z), "x": pt(ax)}});
    if let Some(o) = s.param.get("occurrence") {
        p["occurrence"] = o.clone();
    }
    p
}

// ---- rows ----

/// The dialog's own rows (after the selection inputs); true when Enter was pressed in a value.
pub fn rows(app: &mut SolveApp, ui: &mut egui::Ui, k: &mut Asm, inputs: &mut [SelInput], active: &mut usize) -> bool {
    // A short how-to on the dialogs people find hard to start (Joint, Cam, Drive Joints).
    let guide = match k {
        Asm::Joint(f) if f.as_built => Some(
            "1. Fixed part: click the part that stays put. 2. Moving part: click the part that moves. 3. Position: click the pin, hole or face the joint is at. 4. Type, Range, Play, OK.",
        ),
        Asm::Joint(_) => Some(
            "1. Fixed part: click where the part that stays put joins. 2. Moving part: click the matching place on the part that moves. 3. Type, Range, Play, OK.",
        ),
        Asm::Cam(_) => Some(
            "How to: first make a Revolute joint for the cam and a Slider (or Revolute) joint for the follower. 1. Profile = click the cam's outline edges. 2. Pick the cam joint and the follower joint below. 3. Optional: a round Roller on the follower, or its Tip. 4. Animate to check, then OK.",
        ),
        Asm::Drive { .. } => {
            Some("How to: pick the joint, then drag the slider or type a value to move it. OK keeps the position; Cancel puts it back.")
        }
        _ => None,
    };
    if let Some(text) = guide {
        let t = crate::theme::Tokens::get();
        ui.vertical(|ui| {
            ui.add(egui::Label::new(egui::RichText::new(crate::i18n::tr_label(text)).color(t.text_dim)).wrap());
        });
    }
    let t = Tokens::get();
    let mut enter = false;
    let problem = joint_problem(app, k, inputs);
    match k {
        Asm::NewComponent { name, activate } => {
            enter |= text_row(ui, "Name", name, crate::i18n::tr_label("Component1")).0;
            crate::ui_kit::options(ui, "component_options", &mut [("Activate", activate)]);
        }
        Asm::Joint(f) => {
            // Joint and As-Built Joint are one button (owner's ribbon plan): how the parts are
            // placed switches between them, keeping the parts picked.
            if f.editing.is_none() {
                let mut how = usize::from(f.as_built);
                choice_row(ui, "Placement", "jt_placement", &mut how, &["Match two points", "As they are now"]);
                if how != usize::from(f.as_built) {
                    SWITCH.with(|c| c.set(Some(if how == 1 { "joint.as_built" } else { "joint.create" })));
                }
            }
            // As-built: both parts picked (pre-selected), the position comes next.
            if f.as_built && *active == 0 && (0..2).all(|i| !sel_items(inputs, i).is_empty()) {
                *active = 2;
            }
            // Picks that make no joint say why, under them, and offer the way out (#1239).
            if let Some((why, bodies)) = problem {
                ui.vertical(|ui| {
                    ui.add(egui::Label::new(RichText::new(why).color(t.warning)).wrap());
                    if !bodies.is_empty()
                        && crate::ui_kit::button(ui, crate::i18n::tr("cmd.component_from_bodies"), crate::ui_kit::Button::Normal)
                            .on_hover_text(crate::i18n::tr("joint.from_bodies_hint"))
                            .clicked()
                    {
                        // A refusal shows on the status line; the picks stay either way.
                        let _ = app.run("component.from_bodies", json!({ "bodies": bodies }));
                    }
                });
            }
            form_row(ui, "Motion", |ui| {
                ui.label("");
            });
            // Pin in Path is Pin-slot with a slot along a path (owner: one type, not two): the Type
            // list shows Pin-slot for both, and its Slot row picks straight or along a path.
            let path_kind = TYPES.iter().position(|t| *t == "pin_path").unwrap_or(13);
            let slot_kind = TYPES.iter().position(|t| *t == "pin_slot").unwrap_or(4);
            let mut shown = if f.kind == path_kind { slot_kind } else { f.kind };
            let before = shown;
            choice_row(ui, "Type", "jt_type", &mut shown, &TYPE_LABELS[..TYPE_LABELS.len() - 1]);
            if shown != before {
                f.kind = shown;
            }
            // A slot along a path is made as built (the slot is where it is drawn).
            if f.as_built && f.editing.is_none() && (f.kind == slot_kind || f.kind == path_kind) {
                let mut along = usize::from(f.kind == path_kind);
                choice_row(ui, "Slot", "jt_slot_kind", &mut along, &["Straight", "Along a path (curved)"]);
                f.kind = if along == 1 { path_kind } else { slot_kind };
            }
            // Each type shows only the options it uses (owner).
            let jk = f.joint_kind();
            if f.as_built && f.editing.is_none() {
                // A whole layer as the fixed or the moving parts (owner: "pick a layer, the whole
                // set goes").
                let layers: Vec<(String, Vec<String>)> = app.session.visibility.layers.iter().map(|l| (l.name.clone(), l.items.clone())).collect();
                if !layers.is_empty() {
                    let names: Vec<&str> = std::iter::once("—").chain(layers.iter().map(|l| l.0.as_str())).collect();
                    for (input, label, id) in [(0usize, "Fixed parts: a layer", "jt_layer_fixed"), (1, "Moving parts: a layer", "jt_layer_moving")] {
                        let mut pick = 0usize;
                        choice_row(ui, label, id, &mut pick, &names);
                        if let Some((_, items)) = pick.checked_sub(1).and_then(|i| layers.get(i))
                            && let Some(inp) = inputs.get_mut(input)
                        {
                            let st = app.session.world_state();
                            for b in items.iter().filter(|b| st.body(b).is_some()) {
                                let sel = Sel::Body { name: b.clone() };
                                if !inp.items.iter().any(|x| crate::selection::same_item(x, &sel)) {
                                    inp.items.push(sel);
                                }
                            }
                        }
                    }
                }
                if has_axis(jk) {
                    choice_row(ui, "Axis", "jt_axis", &mut f.axis, &AXIS_LABELS);
                }
                if jk == JointKind::PinPath {
                    choice_row(ui, "Slot on", "jt_slot_on", &mut f.slot_on, &["Fixed part", "Moving part"]);
                    crate::ui_kit::caption(
                        ui,
                        "Slot on",
                        crate::i18n::tr_label(
                            "Slot path: click a face of the slot (its floor or a side wall): the pin runs along its middle. Or click a centre line drawn in a sketch, or model edges.",
                        ),
                    );
                }
                if sel_items(inputs, 1).len() > 1 && matches!(jk, JointKind::Slider | JointKind::Revolute) {
                    choice_row(ui, "Moving parts", "jt_gripper", &mut f.gripper, &["Together", "Gripper (in / out)"]);
                }
            }
            // The motion in plain words.
            let says = match f.kind {
                0 => "Locked together: no motion",
                1 => "Turns about one axis (a hinge, a wheel, a cam)",
                2 => "Slides along one axis (a cylinder rod, a rail)",
                3 => "Slides and turns on one axis (a shaft in a bore)",
                6 => "Turns every way about a point",
                13 => "A pin turns and runs along a slot of any shape (straight, bent or curved)",
                _ => "",
            };
            if !says.is_empty() {
                crate::ui_kit::caption(ui, "Type", crate::i18n::tr_label(says));
            }
            f.fit_limits();
            if !f.as_built {
                enter |= expr_row(ui, "Angle", &mut f.angle);
                crate::ui_kit::section(ui, "joint_position", "Position", false, |ui| {
                    for (l, v) in ["Offset X", "Offset Y", "Offset Z"].iter().zip(f.offset.iter_mut()) {
                        if f.editing.is_some() && *l != "Offset Z" {
                            continue;
                        }
                        enter |= expr_row(ui, l, v);
                    }
                });
                crate::ui_kit::options(ui, "joint_options", &mut [("Flip", &mut f.flip)]);
            }
            let kind = f.joint_kind();
            if kind != JointKind::Rigid {
                form_row(ui, "Animate", |ui| {
                    ui.horizontal(|ui| {
                        let label = if f.animate { "■ Stop" } else { "▶ Play" };
                        if crate::ui_kit::button(ui, label, crate::ui_kit::Button::Normal)
                            .on_hover_text("Play the joint's motion in the view")
                            .clicked()
                        {
                            f.animate = !f.animate;
                        }
                        // How fast Play goes (kept while the app runs), and the saved video too.
                        let mut speed = SPEED.load(std::sync::atomic::Ordering::Relaxed);
                        let names: Vec<String> = crate::dialogs_motion::SPEEDS.iter().map(|x| format!("{x}×")).collect();
                        let refs: Vec<&str> = names.iter().map(String::as_str).collect();
                        ui.allocate_ui(egui::vec2(t.form_label_width, t.control_height), |ui| combo(ui, "jt_speed", &refs, &mut speed));
                        SPEED.store(speed, std::sync::atomic::Ordering::Relaxed);
                    });
                });
                // Owner: the yellow start position can be turned off while watching the motion.
                let mut ghost = START_GHOST.load(std::sync::atomic::Ordering::Relaxed);
                crate::ui_kit::options(ui, "joint_ghost", &mut [("Show the start position", &mut ghost)]);
                START_GHOST.store(ghost, std::sync::atomic::Ordering::Relaxed);
                // Owner: a way to keep the motion as a video to show (the dialog saves it).
                form_row(ui, "", |ui| {
                    if crate::ui_kit::button(ui, crate::i18n::tr_label("Save Video…"), crate::ui_kit::Button::Normal)
                        .on_hover_text(crate::i18n::tr_label("Save the joint's motion back and forth as an animated GIF, seen as the view shows it"))
                        .clicked()
                    {
                        SAVE_VIDEO.with(|v| v.set(true));
                    }
                });
                // How far it may go: open by default, in plain words.
                crate::ui_kit::section(ui, "joint_limits", "Range", true, |ui| {
                    for (i, (on, lo, hi)) in f.limits.iter_mut().enumerate() {
                        let name = kind.dofs().get(i).copied().unwrap_or("value");
                        form_row(ui, &format!("{} limits", capital(name)), |ui| {
                            crate::ui_kit::checkbox(ui, crate::i18n::tr_label("Keep within"), on);
                        });
                        if *on {
                            enter |= expr_row(ui, "  From", lo);
                            enter |= expr_row(ui, "  To (no further)", hi);
                        }
                    }
                });
            } else {
                f.animate = false;
            }
            if f.animate {
                // One small step a frame (120 over a cycle), never a jump: a slow preview slows the
                // motion down instead of skipping ahead, so it can be followed by eye.
                // The next step only once the last one is on the screen: the screen repaints every
                // 16 ms while a preview computes, so stepping on each repaint skipped several steps
                // at once, unevenly (owner: a 98-body gripper jerked while its joint played).
                if animation_may_step(app.preview.busy) {
                    let speed = speed_factor();
                    f.phase = (f.phase + speed / 120.0).fract();
                }
                ui.ctx().request_repaint_after(std::time::Duration::from_millis(40));
            }
        }
        Asm::JointOrigin { name, .. } => {
            enter |= text_row(ui, "Name", name, crate::i18n::tr_label("Joint Origin1")).0;
        }
        Asm::RigidGroup => {}
        Asm::Drive { joint, values, focus, more } => {
            let s = &app.session;
            let list = movable(s);
            if list.is_empty() {
                ui.vertical(|ui| {
                    ui.label(RichText::new(crate::i18n::tr_label("no joint that moves yet")).color(t.text_dim));
                });
                return false;
            }
            let labels: Vec<String> =
                list.iter().filter_map(|i| s.doc.assembly.joints.get(*i)).map(|j| format!("{} ({:?})", j.name, j.kind)).collect();
            let refs: Vec<&str> = labels.iter().map(String::as_str).collect();
            let mut pos = list.iter().position(|i| i == joint).unwrap_or(0);
            choice_row(ui, "Joint", "drv_joint", &mut pos, &refs);
            let pick = list.get(pos).copied().unwrap_or(0);
            if pick != *joint || values.is_empty() {
                *joint = pick;
                *values = current_values(s, pick);
            }
            let Some(j) = s.doc.assembly.joints.get(*joint).cloned() else { return false };
            for (i, v) in values.iter_mut().enumerate() {
                let angle = j.kind.is_angle(i);
                let unit_kind = if angle { ValueKind::Angle } else { ValueKind::Length };
                let name = j.kind.dofs().get(i).copied().unwrap_or("value");
                form_row(ui, &capital(name), |ui| {
                    if i == 0 {
                        // Typing replaces the value at once, as in the other dialogs' value boxes.
                        let id = egui::Id::new("sc_drive_value");
                        let r = crate::ui_kit::cell_editor(ui, id, v, "", false);
                        crate::params_dialog::complete(ui, &r, v);
                        if std::mem::take(focus) {
                            r.request_focus();
                            let n = v.chars().count();
                            let mut st = egui::text_edit::TextEditState::load(ui.ctx(), id).unwrap_or_default();
                            st.cursor.set_char_range(Some(egui::text_selection::CCursorRange::two(
                                egui::text::CCursor::new(0),
                                egui::text::CCursor::new(n),
                            )));
                            st.store(ui.ctx(), id);
                        }
                        enter |= r.lost_focus() && ui.input(|x| x.key_pressed(egui::Key::Enter));
                    } else {
                        enter |= field(ui, v);
                    }
                });
                // A slider over the limits (or a turn, or ±100 mm).
                let (lo, hi) = match j.limits.get(i).copied().flatten() {
                    Some((a, b)) => (a.min(b), a.max(b)),
                    None if angle => (-std::f64::consts::PI, std::f64::consts::PI),
                    None => (-100.0, 100.0),
                };
                let cur = s.doc.eval(v, unit_kind).ok().filter(|x| x.is_finite()).unwrap_or(0.0);
                let (mut shown, scale) = if angle { (cur.to_degrees(), 1f64.to_degrees()) } else { (cur, 1.0) };
                ui.vertical(|ui| {
                    let r = crate::ui_kit::slider(
                        ui,
                        &mut shown,
                        lo * scale..=hi * scale,
                        crate::ui_kit::Slider { show_value: false, ..Default::default() },
                    );
                    crate::scenario::publish_handle(&format!("drive_slider:{i}"), r.rect.center());
                    if r.changed() {
                        *v = if angle { format!("{shown:.1} deg") } else { format!("{shown:.2} mm") };
                    }
                });
                // The slider's range: the joint's limits, or the default span when it has none.
                let limited = j.limits.get(i).copied().flatten().is_some();
                let fmt = |x: f64| {
                    let (x, unit) = if angle { (x.to_degrees(), "°") } else { (x, " mm") };
                    if x.fract().abs() < 1e-6 { format!("{x:.0}{unit}") } else { format!("{x:.1}{unit}") }
                };
                ui.vertical(|ui| {
                    ui.label(
                        RichText::new(format!("{} … {}{}", fmt(lo), fmt(hi), if limited { "  (limits)" } else { "  (no limits)" }))
                            .size(crate::theme::Tokens::get().font_small)
                            .color(if limited { t.text } else { t.text_dim }),
                    );
                });
            }
            // Up to three more joints, each moved by its own value and slider (owner).
            for (k, (pick, value)) in more.iter_mut().enumerate() {
                let mut names: Vec<&str> = vec!["—"];
                names.extend(refs.iter().copied());
                let mut at = pick.and_then(|i| list.iter().position(|x| *x == i)).map_or(0, |p| p + 1);
                let before = at;
                choice_row(ui, &format!("Joint {}", k + 2), &format!("drv_more_{k}"), &mut at, &names);
                *pick = at.checked_sub(1).and_then(|p| list.get(p).copied());
                let Some(j) = pick.and_then(|i| s.doc.assembly.joints.get(i)).cloned() else { continue };
                if at != before || value.trim().is_empty() {
                    *value = current_values(s, pick.unwrap_or(0)).first().cloned().unwrap_or_default();
                }
                let angle = j.kind.is_angle(0);
                let name = j.kind.dofs().first().copied().unwrap_or("value");
                form_row(ui, &format!("  {}", capital(name)), |ui| {
                    enter |= field(ui, value);
                });
                let (lo, hi) = match j.limits.first().copied().flatten() {
                    Some((a, b)) => (a.min(b), a.max(b)),
                    None if angle => (-std::f64::consts::PI, std::f64::consts::PI),
                    None => (-100.0, 100.0),
                };
                let kind = if angle { ValueKind::Angle } else { ValueKind::Length };
                let cur = s.doc.eval(value, kind).ok().filter(|x| x.is_finite()).unwrap_or(0.0);
                let scale = if angle { 1f64.to_degrees() } else { 1.0 };
                let mut shown = cur * scale;
                ui.vertical(|ui| {
                    let r = crate::ui_kit::slider(
                        ui,
                        &mut shown,
                        lo * scale..=hi * scale,
                        crate::ui_kit::Slider { show_value: false, ..Default::default() },
                    );
                    if r.changed() {
                        *value = if angle { format!("{shown:.1} deg") } else { format!("{shown:.2} mm") };
                    }
                });
            }
            // The preview drove the joint: where it stopped short, and why (a closed loop or a
            // contact set), so the values asked for are not taken for where it is.
            if let Some(why) = app.preview.stopped.as_ref().and_then(drive_stop) {
                ui.vertical(|ui| {
                    ui.label(RichText::new(why).color(t.warning));
                });
            }
        }
        Asm::AirCylinder { bore, stroke, axis } => {
            enter |= expr_row(ui, "Bore", bore);
            enter |= expr_row(ui, "Stroke", stroke);
            choice_row(ui, "Rod comes out along", "ac_axis", axis, &CYLINDER_AXES);
            crate::ui_kit::caption(
                ui,
                "Bore",
                crate::i18n::tr_label(
                    "The barrel and the rod become components; the rod slides its stroke (drive it, or use it in a Motion Sequence).",
                ),
            );
        }
        Asm::Spring { radius, wire, turns } => {
            enter |= expr_row(ui, "Coil radius", radius);
            enter |= expr_row(ui, "Wire", wire);
            enter |= expr_row(ui, "Turns", turns);
            crate::ui_kit::caption(
                ui,
                "Coil radius",
                crate::i18n::tr_label(
                    "Each end stays on its part: the spring stretches and squeezes as they move (it shows the motion; it pushes nothing).",
                ),
            );
        }
        Asm::Roller { direction, length } => {
            choice_row(ui, "Travels along", "rl_dir", direction, &FEED_WAYS);
            enter |= expr_row(ui, "Travel", length);
            crate::ui_kit::caption(
                ui,
                "Travel",
                crate::i18n::tr_label(
                    "Stand the roller on the surface first. Its centre keeps its height over the surface as it goes, up slopes and down again; drive the joint (or use it in a Motion Sequence).",
                ),
            );
        }
        Asm::Wedge { a, b } => {
            let s = &app.session;
            let joints: Vec<(usize, String)> =
                movable(s).into_iter().filter_map(|i| s.doc.assembly.joints.get(i).map(|j| (i, j.name.clone()))).collect();
            if joints.len() < 2 {
                ui.label(
                    RichText::new(crate::i18n::tr_label(
                        "Make the joints first: a slider for the wedge (e.g. an Air Cylinder) and a revolute joint for each lever.",
                    ))
                    .color(t.text_dim),
                );
                return false;
            }
            let names: Vec<&str> = joints.iter().map(|j| j.1.as_str()).collect();
            for (label, id, slot) in [("Wedge slides on", "wd_a", &mut *a), ("Lever turns on", "wd_b", &mut *b)] {
                let mut pick = joints.iter().position(|j| j.0 == *slot).unwrap_or(0);
                choice_row(ui, label, id, &mut pick, &names);
                *slot = joints.get(pick).map_or(0, |j| j.0);
            }
            crate::ui_kit::caption(
                ui,
                "Wedge slides on",
                crate::i18n::tr_label(
                    "The roller stays on the wedge as it slides (a spring holds it there), so the lever turns by the wedge's shape. Make one for each lever.",
                ),
            );
        }
        Asm::Feeder { count, gap, direction, time } => {
            enter |= expr_row(ui, "Parts in the queue", count);
            enter |= expr_row(ui, "Gap between parts", gap);
            choice_row(ui, "Feeds along", "pf_dir", direction, &FEED_WAYS[..4]);
            enter |= expr_row(ui, "Seconds per index", time);
            crate::ui_kit::caption(
                ui,
                "Parts in the queue",
                crate::i18n::tr_label(
                    "Makes a track under the part, copies it into a queue behind, and a Motion Sequence that moves them forward one part at a time.",
                ),
            );
        }
        Asm::Gripper { stroke } => {
            enter |= expr_row(ui, "Stroke (each finger)", stroke);
            crate::ui_kit::caption(
                ui,
                "Stroke (each finger)",
                crate::i18n::tr_label(
                    "1. Click the gripper's body.  2. Click the fingers.  3. Set how far each finger moves. The fingers close toward the middle together; drive the first finger's joint (or use it in a Motion Sequence) to open and close.",
                ),
            );
        }
        Asm::Sequence { name, moves } => {
            let s = &app.session;
            let joints: Vec<(usize, String)> =
                movable(s).into_iter().filter_map(|i| s.doc.assembly.joints.get(i).map(|j| (i, j.name.clone()))).collect();
            if joints.is_empty() {
                ui.label(
                    RichText::new(crate::i18n::tr_label("Make the joints first (Joint, or Air Cylinder), then list their moves here."))
                        .color(t.text_dim),
                );
                return false;
            }
            crate::ui_kit::row(ui, crate::i18n::tr_label("Name"), |ui| crate::ui_kit::text_field(ui, name, ""));
            let mut names: Vec<&str> = joints.iter().map(|j| j.1.as_str()).collect();
            names.push("(wait)");
            let mut remove = None;
            for (k, (joint, to, time)) in moves.iter_mut().enumerate() {
                let mut pick = joints.iter().position(|j| j.0 == *joint).unwrap_or(joints.len());
                choice_row(ui, &format!("{} {}", crate::i18n::tr_label("Move"), k + 1), &format!("seq_joint_{k}"), &mut pick, &names);
                *joint = joints.get(pick).map_or(usize::MAX, |j| j.0);
                ui.horizontal(|ui| {
                    if *joint != usize::MAX {
                        ui.label(crate::i18n::tr_label("to"));
                        crate::ui_kit::text_field(ui, to, "0");
                    }
                    ui.label(crate::i18n::tr_label("seconds"));
                    crate::ui_kit::text_field(ui, time, "1");
                    if crate::ui_kit::button(ui, "✕", crate::ui_kit::Button::Small).clicked() {
                        remove = Some(k);
                    }
                });
            }
            if let Some(k) = remove.filter(|_| moves.len() > 1) {
                moves.remove(k);
            }
            if crate::ui_kit::button(ui, crate::i18n::tr_label("Add a move"), crate::ui_kit::Button::Normal).clicked() && moves.len() < 100 {
                let last = moves.last().map_or(joints[0].0, |m| m.0);
                moves.push((if last == usize::MAX { joints[0].0 } else { last }, String::new(), "1".into()));
            }
        }
        Asm::PickPlace { lift, travel, grip, values } => {
            let s = &app.session;
            let joints: Vec<(usize, String)> =
                movable(s).into_iter().filter_map(|i| s.doc.assembly.joints.get(i).map(|j| (i, j.name.clone()))).collect();
            if joints.len() < 2 {
                ui.label(
                    RichText::new(crate::i18n::tr_label("Needs a joint that lifts and one that travels (e.g. two Air Cylinders).")).color(t.text_dim),
                );
                return false;
            }
            let names: Vec<&str> = joints.iter().map(|j| j.1.as_str()).collect();
            let mut with_none = names.clone();
            with_none.push("(none)");
            for (label, id, slot, list) in [
                ("Lift (up and down)", "pp_lift", &mut *lift, &names),
                ("Travel (across)", "pp_travel", &mut *travel, &names),
                ("Grip (optional)", "pp_grip", &mut *grip, &with_none),
            ] {
                let mut pick = joints.iter().position(|j| j.0 == *slot).unwrap_or(joints.len());
                choice_row(ui, label, id, &mut pick, list);
                *slot = joints.get(pick).map_or(usize::MAX, |j| j.0);
            }
            let labels =
                ["Lift down to", "Lift up to", "Travel to the drop", "Travel back to", "Grip closes to", "Grip opens to", "Seconds per move"];
            for (k, (label, v)) in labels.iter().zip(values.iter_mut()).enumerate() {
                if k >= 4 && k < 6 && *grip == usize::MAX {
                    continue;
                }
                enter |= expr_row(ui, label, v);
            }
        }
        Asm::MotionLink { a, b, ia, ib, ratio, offset } => {
            // One Motion Link button for every kind of link (owner's ribbon plan): the gear, rack,
            // screw and cam links are its other types.
            let mut link = 0usize;
            choice_row(ui, "Link type", "ml_type", &mut link, &["Ratio (two joints)", "Gear", "Rack and Pinion", "Screw", "Cam"]);
            if link != 0 {
                SWITCH.with(|c| c.set(["joint.motion_link", "joint.gear", "joint.rack_pinion", "joint.screw", "joint.cam"].get(link).copied()));
            }
            let s = &app.session;
            let joints = &s.doc.assembly.joints;
            if joints.len() < 2 {
                // Owner: "needs two joints" said nothing about what to do.
                ui.add(
                    egui::Label::new(
                        RichText::new(crate::i18n::tr_label(
                            "A motion link makes one joint move another (turn this, that slides). Make the two joints first, e.g. a Revolute for the wheel and a Slider for the rack, then come back here.",
                        ))
                        .color(t.text_dim),
                    )
                    .wrap(),
                );
                if crate::ui_kit::button(ui, crate::i18n::tr_label("Make a joint"), crate::ui_kit::Button::Normal).clicked() {
                    SWITCH.with(|c| c.set(Some("joint.create")));
                }
                return false;
            }
            let labels: Vec<&str> = joints.iter().map(|j| j.name.as_str()).collect();
            for (l, sel, idx, id) in [("Joint 1", &mut *a, &mut *ia, "ml_a"), ("Joint 2", &mut *b, &mut *ib, "ml_b")] {
                choice_row(ui, l, id, sel, &labels);
                let dofs = joints.get(*sel).map(|j| j.kind.dofs()).unwrap_or(&[]);
                if dofs.len() > 1 {
                    form_row(ui, "  Value", |ui| {
                        let caps: Vec<String> = dofs.iter().map(|d| capital(d)).collect();
                        let refs: Vec<&str> = caps.iter().map(String::as_str).collect();
                        combo(ui, &format!("{id}_i"), &refs, idx);
                    });
                } else {
                    *idx = 0;
                }
            }
            enter |= expr_row(ui, "Ratio", ratio);
            enter |= expr_row(ui, "Offset", offset);
        }
        Asm::Coupling(f) => enter |= crate::dialogs_coupling::rows(app, ui, f, inputs),
        Asm::Cam(f) => enter |= crate::dialogs_coupling::cam::rows(app, ui, f, inputs),
        Asm::Interference { result, overlaps, of, clearance } => {
            let picked: Vec<Sel> = inputs.first().map(|i| i.items.clone()).unwrap_or_default();
            enter |= expr_row(ui, "Clearance", clearance);
            form_row(ui, "", |ui| {
                let stale = result.is_some() && *of != picked;
                if crate::ui_kit::button(
                    ui,
                    crate::i18n::tr(if stale { "dialog.compute_again" } else { "dialog.compute" }),
                    crate::ui_kit::Button::Normal,
                )
                .clicked()
                {
                    let (r, o) = interference(app, &picked, clearance);
                    *result = Some(r);
                    *overlaps = o;
                    *of = picked;
                }
            });
            if let Some(r) = result.as_ref() {
                interference_rows(app, ui, r);
            }
        }
        Asm::Trace(f) => enter |= trace::rows(app, ui, f, inputs),
    }
    enter
}

fn capital(s: &str) -> String {
    let mut c = s.chars();
    c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
}

/// Run the check (overlaps, pairs closer than the clearance, each body's nearest neighbour) and
/// find the overlapping volumes (world placement) to show in red.
fn interference(app: &mut SolveApp, picked: &[Sel], clearance: &str) -> (Value, Vec<Mesh>) {
    let names: Vec<String> = picked.body_names();
    let (scale, _) = crate::prefs::unit_scale(&app.session.doc.units);
    let clearance = match crate::prefs::parse_length_mm(clearance, scale) {
        Some(v) if v >= 0.0 => v,
        _ => return (json!({ "error": crate::i18n::tr("dialog.clearance_invalid") }), Vec::new()),
    };
    let mut p = json!({ "clearance": clearance, "nearest": 1 });
    if !names.is_empty() {
        p["bodies"] = json!(names);
    }
    let r = match app.run("inspect.clearance", p) {
        Ok(v) => v,
        Err(e) => return (json!({ "error": e }), Vec::new()),
    };
    let st = app.session.world_state();
    let mut meshes = Vec::new();
    for hit in r["overlaps"].as_array().into_iter().flatten() {
        let (Some(a), Some(b)) = (hit["a"].as_str().and_then(|n| st.body(n)), hit["b"].as_str().and_then(|n| st.body(n))) else { continue };
        if let Ok(Some(o)) = solidcraft_engine::kernel::boolean(&a.body, &b.body, solidcraft_engine::kernel::BoolOp::Intersect)
            && let Ok(m) = o.tessellate((o.size() * 2e-3).max(1e-3))
        {
            meshes.push(m);
        }
    }
    (r, meshes)
}

fn interference_rows(app: &SolveApp, ui: &mut egui::Ui, r: &Value) {
    let t = Tokens::get();
    if let Some(e) = r.get("error").and_then(Value::as_str) {
        form_row(ui, "", |ui| {
            ui.label(RichText::new(e).color(t.error));
        });
        return;
    }
    let hits = r["overlaps"].as_array().cloned().unwrap_or_default();
    form_row(ui, "Checked", |ui| {
        ui.label(crate::i18n::format("dialog.bodies_count", &[("count", &r["bodies"].as_u64().unwrap_or(0).to_string())]));
    });
    let unchecked = r["unchecked"].as_array().cloned().unwrap_or_default();
    let near = r["near"].as_array().cloned().unwrap_or_default();
    let pair = |h: &Value| format!("{} · {}", h["a"].as_str().unwrap_or(""), h["b"].as_str().unwrap_or(""));
    if hits.is_empty() && unchecked.is_empty() {
        form_row(ui, "Result", |ui| {
            ui.label(RichText::new(crate::i18n::tr_label("no interference")).color(t.text_dim));
        });
    }
    // Pairs closer than the clearance, nearest first.
    if !near.is_empty() {
        form_row(ui, "Too close", |ui| {
            ui.label(RichText::new(crate::i18n::tr("ui.distance")).semibold().color(crate::theme::Tokens::get().text));
        });
    }
    for h in &near {
        form_row(ui, &pair(h), |ui| {
            ui.label(RichText::new(crate::prefs::show_mm(app, h["distance_mm"].as_f64().unwrap_or(0.0), 1)).color(t.warning));
        });
    }
    // Each body's nearest neighbour.
    let nearest = r["nearest"].as_object().cloned().unwrap_or_default();
    if !nearest.is_empty() {
        form_row(ui, "Nearest", |ui| {
            ui.label(RichText::new(crate::i18n::tr("ui.distance")).semibold().color(crate::theme::Tokens::get().text));
        });
    }
    for (body, list) in &nearest {
        let Some(n) = list.get(0) else { continue };
        form_row(ui, &format!("{body} → {}", n["body"].as_str().unwrap_or("")), |ui| {
            ui.label(crate::prefs::show_mm(app, n["distance_mm"].as_f64().unwrap_or(0.0), 1));
        });
    }
    if hits.is_empty() && unchecked.is_empty() {
        return;
    }
    if !hits.is_empty() {
        form_row(ui, "Interferes", |ui| {
            ui.label(RichText::new(crate::i18n::tr_label("Volume")).semibold().color(crate::theme::Tokens::get().text));
        });
    }
    for h in hits {
        form_row(ui, &format!("{} · {}", h["a"].as_str().unwrap_or(""), h["b"].as_str().unwrap_or("")), |ui| {
            ui.label(RichText::new(crate::prefs::show_mm(app, h["volume_mm3"].as_f64().unwrap_or(0.0), 3)).color(t.error));
        });
    }
    // Pairs the check could not work out: not clear, not known to interfere.
    for u in unchecked {
        form_row(ui, &format!("{} · {}", u["a"].as_str().unwrap_or(""), u["b"].as_str().unwrap_or("")), |ui| {
            ui.label(RichText::new(crate::i18n::tr("dialog.could_not_be_checked")).color(t.warning))
                .on_hover_text(u["reason"].as_str().unwrap_or(""));
        });
    }
}

// ---- commands ----

/// The body a pick is on.
pub(crate) fn body_of(sel: &Sel) -> Option<&str> {
    match sel {
        Sel::Face { body, .. } | Sel::Edge { body, .. } | Sel::Vertex { body, .. } => Some(body),
        Sel::Body { name } => Some(name),
        _ => None,
    }
}

/// Why the Joint dialog's picks, all in, make no joint: without it the preview and OK just go
/// quiet, and no option seems to do anything (#1239). With it, the bodies Create Components from
/// Bodies would part (none when that would not help). The usual case is every pick on one
/// component: a STEP file with several parts often brings them as bodies of one component.
fn joint_problem(app: &SolveApp, k: &Asm, inputs: &[SelInput]) -> Option<(String, Vec<String>)> {
    let Asm::Joint(f) = k else { return None };
    let picks: Vec<&Sel> = (0..2).filter_map(|i| sel_items(inputs, i).first()).collect();
    if f.editing.is_some() || picks.len() < 2 {
        return None;
    }
    let mut bodies: Vec<String> = Vec::new();
    for b in picks.iter().filter_map(|p| body_of(p)) {
        if !bodies.iter().any(|x| x == b) {
            bodies.push(b.to_string());
        }
    }
    let occs: Vec<Option<u64>> = bodies.iter().map(|b| occurrence_of_body(&app.session, b)).collect();
    if occs.first().is_some_and(|first| first.is_some() && occs.iter().all(|o| o == first)) {
        return Some(match bodies.as_slice() {
            [body] => (crate::i18n::format("joint.one_body", &[("body", body.as_str())]), Vec::new()),
            _ => (crate::i18n::format("joint.one_component", &[("bodies", &bodies.join(", "))]), bodies),
        });
    }
    commands(app, k, inputs).err().map(|e| (e, Vec::new()))
}

/// A slot's centre line from the curves or edges picked: their polylines joined end to end, in
/// the world.
fn slot_path(s: &Session, items: &[Sel]) -> Option<Vec<Vec3>> {
    let st = s.world_state();
    let mut parts: Vec<Vec<Vec3>> = Vec::new();
    for x in items {
        match x {
            Sel::ExternalSketchCurve { sketch, id } => {
                let ss = st.sketch(*sketch)?;
                let i = ss.sketch.curves.iter().position(|c| &c.id == id)?;
                parts.extend(solidcraft_engine::view::world_curve_parts(&ss.sketch, i, &ss.plane));
            }
            Sel::Edge { body, index, .. } => {
                let b = st.body(body)?;
                parts.push(b.mesh().edges.get(*index)?.clone());
            }
            // A face of the slot: the middle of its outline (owner: "click the slot, the pin runs
            // down its middle").
            Sel::Face { body, index, .. } => {
                let b = st.body(body)?;
                return slot_centre_line(&b.mesh(), *index);
            }
            _ => {}
        }
    }
    chain(parts)
}

/// The centre line of a slot from one of its faces (its floor, or a side wall): the face's
/// longest boundary loop (the slot's outline) split at its two farthest points (the slot's ends),
/// the two sides walked together and averaged, then cut back by half the slot's width at each
/// end, so the pin stops where it touches an end. Straight, curved and S-shaped slots alike.
pub(crate) fn slot_centre_line(m: &solidcraft_engine::geom::Mesh, face: usize) -> Option<Vec<Vec3>> {
    let parts: Vec<Vec<Vec3>> = (0..m.edges.len())
        .filter(|&e| m.edge_faces.get(e).is_some_and(|f| f.contains(&(face as u32))))
        .filter_map(|e| m.edges.get(e).cloned())
        .collect();
    let loops = loops_of(parts);
    let len = |l: &[Vec3]| l.windows(2).map(|w| w[0].dist(w[1])).sum::<f64>();
    let outline = loops.into_iter().max_by(|a, b| len(a).total_cmp(&len(b)))?;
    // Resampled evenly, closed.
    let ring = resample_closed(&outline, 400)?;
    let n = ring.len();
    // The slot's ends: where the outline turns most over a short run (its round or square
    // caps), two of them apart along the outline. (Farthest points would be wrong for a curved
    // slot, whose outer arc's ends lie farther apart than its own ends.)
    let turn: Vec<f64> = (0..n)
        .map(|i| {
            let (a, b, c) = (ring[(i + n - 1) % n], ring[i], ring[(i + 1) % n]);
            match ((b - a).normalized(), (c - b).normalized()) {
                (Some(u), Some(v)) => u.dot(v).clamp(-1.0, 1.0).acos(),
                _ => 0.0,
            }
        })
        .collect();
    let w = (n / 20).max(2);
    let windowed: Vec<f64> = (0..n).map(|i| (0..w).map(|k| turn[(i + n + k - w / 2) % n]).sum()).collect();
    let ia = (0..n).max_by(|a, b| windowed[*a].total_cmp(&windowed[*b]))?;
    let apart = |j: usize| {
        let d = (j + n - ia) % n;
        d.min(n - d)
    };
    let ib = (0..n).filter(|j| apart(*j) >= n / 4).max_by(|a, b| windowed[*a].total_cmp(&windowed[*b]))?;
    let (ia, ib) = (ia.min(ib), ia.max(ib));
    let side1: Vec<Vec3> = (ia..=ib).map(|i| ring[i % n]).collect();
    let side2: Vec<Vec3> = (ib..=ia + n).map(|i| ring[i % n]).rev().collect();
    let k = 64;
    let s1 = resample_open(&side1, k)?;
    // Each point of one side with the nearest point of the other (sides of unequal length, as
    // on a curved slot, still pair across the slot).
    let nearest_on = |p: Vec3, line: &[Vec3]| -> Vec3 {
        line.windows(2)
            .map(|w| {
                let d = w[1] - w[0];
                let t = if d.len2() > 0.0 { ((p - w[0]).dot(d) / d.len2()).clamp(0.0, 1.0) } else { 0.0 };
                w[0] + d * t
            })
            .min_by(|a, b| a.dist(p).total_cmp(&b.dist(p)))
            .unwrap_or(p)
    };
    // Where the slot has its full width (the caps narrow it): the midpoints there run from one
    // end's centre to the other's.
    // Across: from each point of one side straight over (square to that side, in the slot's
    // plane) to the other side.
    let plane = ring.iter().enumerate().fold(Vec3::ZERO, |acc, (i, a)| acc + a.cross(ring[(i + 1) % n]));
    let fine = resample_open(&side2, 400)?;
    let pairs: Vec<(Vec3, f64)> = (0..s1.len())
        .filter_map(|i| {
            let a = s1[i];
            let t = (s1[(i + 1).min(s1.len() - 1)] - s1[i.saturating_sub(1)]).normalized()?;
            let across = plane.cross(t).normalized()?;
            let b = fine
                .iter()
                .filter(|q| (**q - a).dot(across).abs() > 1e-9)
                .min_by(|p, q| {
                    let off = |x: &Vec3| ((*x - a) - across * (*x - a).dot(across)).len();
                    off(p).total_cmp(&off(q))
                })
                .copied()?;
            Some(((a + b) * 0.5, a.dist(b)))
        })
        .collect();
    let mut widths: Vec<f64> = pairs.iter().map(|p| p.1).collect();
    widths.sort_by(f64::total_cmp);
    let full = *widths.get(widths.len() * 3 / 4)?;
    // A true middle point is as far from every part of the outline as from the two sides it
    // pairs (a point paired across a cap sits nearer the cap).
    let mut closed = ring.clone();
    closed.extend(ring.first().copied());
    let mid: Vec<Vec3> =
        pairs.into_iter().filter(|p| p.1 >= full * 0.97 && nearest_on(p.0, &closed).dist(p.0) >= p.1 * 0.5 * 0.97).map(|p| p.0).collect();
    (mid.len() >= 2 && len(&mid) > 1e-6).then_some(mid)
}

/// Polylines joined end to end into closed loops (each as a point list, first point not repeated).
fn loops_of(mut parts: Vec<Vec<Vec3>>) -> Vec<Vec<Vec3>> {
    parts.retain(|p| p.len() >= 2);
    let tol = 1e-4;
    let mut out = Vec::new();
    while let Some(mut line) = (!parts.is_empty()).then(|| parts.remove(0)) {
        while let (Some(head), Some(tail)) = (line.first().copied(), line.last().copied()) {
            if head.dist(tail) < tol && line.len() > 2 {
                break;
            }
            let Some(i) = parts.iter().position(|p| p.first().is_some_and(|q| q.dist(tail) < tol) || p.last().is_some_and(|q| q.dist(tail) < tol))
            else {
                break;
            };
            let mut next = parts.remove(i);
            if next.first().is_some_and(|q| q.dist(tail) >= tol) {
                next.reverse();
            }
            line.extend(next.into_iter().skip(1));
        }
        if line.first().zip(line.last()).is_some_and(|(a, b)| a.dist(*b) < tol) {
            line.pop();
        }
        out.push(line);
    }
    out
}

/// `count` points evenly along a closed loop.
fn resample_closed(pts: &[Vec3], count: usize) -> Option<Vec<Vec3>> {
    let mut closed = pts.to_vec();
    closed.push(*pts.first()?);
    let mut out = resample_open(&closed, count + 1)?;
    out.pop();
    Some(out)
}

/// `count` points evenly along a polyline, its ends included.
fn resample_open(pts: &[Vec3], count: usize) -> Option<Vec<Vec3>> {
    let total: f64 = pts.windows(2).map(|w| w[0].dist(w[1])).sum();
    if !(total > 0.0) || count < 2 {
        return None;
    }
    (0..count).map(|i| point_at(pts, total * i as f64 / (count - 1) as f64)).collect()
}

/// The point `at` along a polyline.
fn point_at(pts: &[Vec3], at: f64) -> Option<Vec3> {
    let mut left = at;
    for w in pts.windows(2) {
        let l = w[0].dist(w[1]);
        if left <= l && l > 0.0 {
            return Some(w[0] + (w[1] - w[0]) * (left / l));
        }
        left -= l;
    }
    pts.last().copied()
}

/// A Pin in Path joint's travel from the pin to each end of the slot (the `path` and `at` of its
/// command, in the world).
fn path_range(p: &Value) -> Option<(f64, f64)> {
    let pt = |v: &Value| -> Option<Vec3> {
        let a = v.as_array()?;
        Some(Vec3::new(a.first()?.as_f64()?, a.get(1)?.as_f64()?, a.get(2)?.as_f64()?))
    };
    let path: Vec<Vec3> = p.get("path")?.as_array()?.iter().filter_map(pt).collect();
    let at = p.get("at").and_then(|a| a.get("point")).and_then(pt).or_else(|| path.first().copied())?;
    let (mut total, mut best, mut s0) = (0.0, f64::INFINITY, 0.0);
    for w in path.windows(2) {
        let (a, b) = (w[0], w[1]);
        let d = b - a;
        let l = d.len();
        let t = if l > 1e-12 { ((at - a).dot(d) / (l * l)).clamp(0.0, 1.0) } else { 0.0 };
        let dist = (a + d * t).dist(at);
        if dist < best {
            best = dist;
            s0 = total + l * t;
        }
        total += l;
    }
    Some((-s0, total - s0))
}

/// Polylines joined end to end into one (each turned round as needed); None when they do not
/// meet.
fn chain(mut parts: Vec<Vec<Vec3>>) -> Option<Vec<Vec3>> {
    parts.retain(|p| p.len() >= 2);
    if parts.is_empty() {
        return None;
    }
    let mut line = parts.remove(0);
    while !parts.is_empty() {
        let (head, tail) = (*line.first()?, *line.last()?);
        let tol = 1e-3;
        let k = parts.iter().position(|p| {
            let (a, b) = (p[0], p[p.len() - 1]);
            a.dist(tail) < tol || b.dist(tail) < tol || a.dist(head) < tol || b.dist(head) < tol
        })?;
        let mut p = parts.remove(k);
        let (a, b) = (p[0], p[p.len() - 1]);
        if a.dist(tail) < tol {
            line.extend(p.into_iter().skip(1));
        } else if b.dist(tail) < tol {
            p.reverse();
            line.extend(p.into_iter().skip(1));
        } else if b.dist(head) < tol {
            p.pop();
            p.extend(line);
            line = p;
        } else {
            p.reverse();
            p.pop();
            p.extend(line);
            line = p;
        }
    }
    Some(line)
}

/// The occurrences of picked bodies (deduplicated, in pick order).
fn occurrences(s: &Session, items: &[Sel]) -> Vec<u64> {
    let mut out = Vec::new();
    for x in items {
        if let Sel::Body { name } = x
            && let Some(o) = occurrence_of_body(s, name)
            && !out.contains(&o)
        {
            out.push(o);
        }
    }
    out
}

/// The commands the dialog's OK runs.
pub fn commands(app: &SolveApp, k: &Asm, inputs: &[SelInput]) -> Result<Vec<(String, Value)>, String> {
    let s = &app.session;
    let snap = |i: usize, what: &str| -> Result<SnapPt, String> {
        sel_items(inputs, i).first().and_then(|x| snap_of(s, x)).ok_or_else(|| format!("select {what} first"))
    };
    let eval = |e: &str, kind: ValueKind| -> Result<f64, String> {
        if e.trim().is_empty() { Ok(0.0) } else { s.doc.eval(e, kind).map_err(|e| e.to_string()) }
    };
    let cmd = |id: &str, p: Value| vec![(id.to_string(), p)];
    Ok(match k {
        Asm::NewComponent { name, activate } => {
            let bodies: Vec<String> = sel_items(inputs, 0).body_names();
            if bodies.is_empty() {
                let mut p = json!({ "activate": activate });
                if !name.trim().is_empty() {
                    p["name"] = json!(name.trim());
                }
                cmd("component.create", p)
            } else {
                cmd("component.from_bodies", json!({ "bodies": bodies }))
            }
        }
        Asm::Joint(f) => {
            let kind = TYPES.get(f.kind).copied().unwrap_or("rigid");
            let jk = f.joint_kind();
            let limits: Vec<Value> =
                f.limits.iter().take(jk.dofs().len()).map(|(on, lo, hi)| if *on { json!([lo, hi]) } else { Value::Null }).collect();
            // Edit Joint with new parts or places picked (owner: "when editing, let me pick here
            // again"): the joint is made again on the new picks, its settings kept.
            if let Some(id) = f.editing
                && !sel_items(inputs, 0).is_empty()
                && !sel_items(inputs, 1).is_empty()
            {
                let mut again = f.clone();
                again.editing = None;
                let mut out = cmd("joint.delete", json!({"joint": id}));
                out.extend(commands(app, &Asm::Joint(again), inputs)?);
                return Ok(out);
            }
            if let Some(id) = f.editing {
                let mut out = cmd("joint.edit", json!({"joint": id, "type": kind, "flip": f.flip, "offset": f.offset[2], "angle": f.angle}));
                for (i, l) in limits.iter().enumerate() {
                    let p = match l.as_array() {
                        Some(a) => json!({"joint": id, "index": i, "min": a.first(), "max": a.get(1)}),
                        None => json!({"joint": id, "index": i}),
                    };
                    out.push(("joint.limits".into(), p));
                }
                return Ok(out);
            }
            if f.as_built {
                let fixed = occurrences(s, sel_items(inputs, 0));
                let Some(a) = fixed.first() else {
                    return Err("select the fixed part and the moving part".into());
                };
                let moving: Vec<u64> = occurrences(s, sel_items(inputs, 1)).into_iter().filter(|o| o != a).collect();
                let Some(b) = moving.first() else {
                    return Err(
                        if sel_items(inputs, 1).is_empty() { "select the fixed part and the moving part" } else { "select two components" }.into()
                    );
                };
                let mut p = json!({"type": kind, "a": a, "b": b, "limits": limits});
                if jk == JointKind::PinPath {
                    let i = inputs.iter().position(|i| i.label == SLOT_PATH).ok_or("pick the slot path")?;
                    let path = slot_path(s, &inputs[i].items).ok_or("pick the slot's centre line (sketch curves or edges, joined end to end)")?;
                    p["path"] = json!(path.iter().map(|q| [q.x, q.y, q.z]).collect::<Vec<_>>());
                    p["path_on"] = json!(if f.slot_on == 1 { "b" } else { "a" });
                    // Its range is the slot's ends unless limits were set.
                    if f.limits.iter().all(|l| !l.0) {
                        p.as_object_mut().map(|o| o.remove("limits"));
                    }
                }
                if let Some(x) = sel_items(inputs, 2).first().and_then(|x| snap_of(s, x)) {
                    p["at"] = match axis_dir(f.axis) {
                        // The point picked, its axis turned onto the one chosen.
                        Some(z) => json!({"occurrence": 0, "point": [x.at.x, x.at.y, x.at.z], "z": z}),
                        None => x.param,
                    };
                }
                // A gripper: a joint for each finger, linked to the first; a finger across the
                // middle (along the axis) goes the other way, so they close and open together.
                if f.gripper == 1 && moving.len() > 1 && matches!(jk, JointKind::Slider | JointKind::Revolute) {
                    let at = sel_items(inputs, 2).first().and_then(|x| snap_of(s, x)).ok_or("pick the Position: the way the fingers move")?;
                    let dir = axis_dir(f.axis).map_or(at.z, |d| Vec3::new(d[0], d[1], d[2]));
                    let centre = |occ: u64| -> Option<Vec3> {
                        let st = s.world_state();
                        let bodies: Vec<Vec3> = sel_items(inputs, 1)
                            .iter()
                            .filter_map(body_of)
                            .filter(|b| occurrence_of_body(s, b) == Some(occ))
                            .filter_map(|b| st.body(b).map(|m| m.mesh().bounds().center()))
                            .collect();
                        (!bodies.is_empty()).then(|| bodies.iter().fold(Vec3::ZERO, |a, b| a + *b) * (1.0 / bodies.len() as f64))
                    };
                    let centres: Vec<Vec3> = moving.iter().map(|o| centre(*o).unwrap_or(at.at)).collect();
                    let middle = centres.iter().fold(Vec3::ZERO, |a, b| a + *b) * (1.0 / centres.len() as f64);
                    let side = |c: Vec3| if (c - middle).dot(dir) < 0.0 { -1.0 } else { 1.0 };
                    let n = s.doc.assembly.joints.len() + 1;
                    let names: Vec<String> = (1..=moving.len()).map(|k| format!("Gripper{n}-{k}")).collect();
                    let mut out = Vec::new();
                    for (k, occ) in moving.iter().enumerate() {
                        let mut q = p.clone();
                        q["b"] = json!(occ);
                        q["name"] = json!(names[k]);
                        out.push(("joint.as_built".to_string(), q));
                    }
                    for k in 1..moving.len() {
                        let ratio = side(centres[k]) * side(centres[0]);
                        out.push(("joint.motion_link".to_string(), json!({"a": names[0], "b": names[k], "ratio": ratio})));
                    }
                    return Ok(out);
                }
                // Several moving parts: held together first, then the joint moves them as one.
                let mut out = Vec::new();
                if moving.len() > 1 {
                    out.push(("joint.rigid_group".to_string(), json!({"occurrences": moving})));
                }
                out.push(("joint.as_built".to_string(), p));
                return Ok(out);
            }
            // The first pick is the part that stays (`a`), the second the part that moves: the engine
            // places `b` against `a`.
            let (a, b) = (snap(0, "the fixed part's joint origin")?, snap(1, "the moving part's joint origin")?);
            if a.param.get("occurrence").is_some() && a.param.get("occurrence") == b.param.get("occurrence") {
                return Err("the two origins are on the same component".into());
            }
            let (x, y) = (eval(&f.offset[0], ValueKind::Length)?, eval(&f.offset[1], ValueKind::Length)?);
            let a_param = if x.abs() > 1e-12 || y.abs() > 1e-12 { shifted(&a, x, y) } else { a.param };
            // Picked origins mate by default (the engine's default: B's z opposite A's, faces
            // meet face to face, a pin goes into its hole); the dialog's Flip is the command's
            // `flip`, which turns B the other way.
            let p = json!({"type": kind, "a": a_param, "b": b.param, "flip": f.flip, "offset": f.offset[2], "angle": f.angle, "limits": limits});
            cmd("joint.create", p)
        }
        Asm::JointOrigin { name, .. } => {
            let mut p = snap(0, "a snap")?.param;
            if !name.trim().is_empty() {
                p["name"] = json!(name.trim());
            }
            cmd("joint.origin", p)
        }
        Asm::RigidGroup => {
            let occs = occurrences(s, sel_items(inputs, 0));
            if occs.len() < 2 {
                return Err("select two or more components".into());
            }
            cmd("joint.rigid_group", json!({ "occurrences": occs }))
        }
        Asm::Drive { joint, values, more, .. } => {
            let j = s.doc.assembly.joints.get(*joint).ok_or("no joint that moves yet")?;
            let mut out = cmd("joint.drive", json!({"joint": j.id, "values": values}));
            for (pick, value) in more {
                if let Some(other) = pick.and_then(|i| s.doc.assembly.joints.get(i))
                    && other.id != j.id
                    && !value.trim().is_empty()
                {
                    out.push(("joint.drive".to_string(), json!({"joint": other.id, "values": [value]})));
                }
            }
            out
        }
        Asm::MotionLink { a, b, ia, ib, ratio, offset } => {
            let js = &s.doc.assembly.joints;
            let (Some(ja), Some(jb)) = (js.get(*a), js.get(*b)) else { return Err("needs two joints".into()) };
            // The offset as typed: the engine reads it in Joint 2's units (deg or mm), and the
            // ratio in Joint 2's units per Joint 1's.
            let ratio = eval(ratio, ValueKind::Unitless)?;
            cmd("joint.motion_link", json!({"a": ja.id, "b": jb.id, "ia": ia, "ib": ib, "ratio": ratio, "offset": offset.trim()}))
        }
        Asm::Coupling(f) => return crate::dialogs_coupling::commands(app, f, inputs),
        Asm::Cam(f) => return crate::dialogs_coupling::cam::commands(app, f, inputs),
        // The check runs from its Compute button; OK only closes.
        Asm::Interference { .. } => Vec::new(),
        Asm::Trace(f) => cmd("motion.trace.keep", trace::params(s, f, inputs)?),
        Asm::AirCylinder { bore, stroke, axis } => {
            let mut p = json!({"bore": eval(bore, ValueKind::Length)?, "stroke": eval(stroke, ValueKind::Length)?, "axis": CYLINDER_AXES.get(*axis).copied().unwrap_or("Z")});
            if let Some(at) = crate::dialogs_move::sel_point(app, sel_items(inputs, 0).first()) {
                p["at"] = json!([at.x, at.y, at.z]);
            }
            cmd("parts.air_cylinder", p)
        }
        Asm::Sequence { name, moves } => {
            let js = &s.doc.assembly.joints;
            let list: Vec<Value> = moves
                .iter()
                .map(|(j, to, time)| {
                    let secs: f64 = time.trim().parse().map_err(|_| format!("`{time}` is not seconds"))?;
                    Ok(match js.get(*j) {
                        Some(joint) => json!({"joint": joint.id, "to": to.trim(), "time": secs}),
                        None => json!({"wait": secs}),
                    })
                })
                .collect::<Result<_, String>>()?;
            cmd("motion.sequence", json!({"name": name.trim(), "moves": list}))
        }
        Asm::Spring { radius, wire, turns } => {
            let end = |i: usize, what: &str| -> Result<(Vec3, Option<String>), String> {
                let x = sel_items(inputs, i).first().ok_or(format!("pick {what}"))?;
                let at = crate::dialogs_move::sel_point(app, Some(x)).ok_or(format!("pick {what}"))?;
                Ok((at, body_of(x).map(str::to_string)))
            };
            let ((a, ba), (b, bb)) = (end(0, "the spring's first end")?, end(1, "its other end")?);
            let turns: f64 = turns.trim().parse().map_err(|_| "Turns must be a number".to_string())?;
            let mut p = json!({"from": [a.x, a.y, a.z], "to": [b.x, b.y, b.z], "radius": eval(radius, ValueKind::Length)?, "wire": eval(wire, ValueKind::Length)?, "turns": turns});
            if let Some(n) = ba {
                p["from_body"] = json!(n);
            }
            if let Some(n) = bb {
                p["to_body"] = json!(n);
            }
            cmd("motion.spring", p)
        }
        Asm::Roller { direction, length } => {
            let roller = sel_items(inputs, 0).iter().find_map(body_of).ok_or("click the roller")?;
            let surface = sel_items(inputs, 1).iter().find_map(body_of).ok_or("click the surface it rolls over")?;
            let d = match FEED_WAYS.get(*direction).copied().unwrap_or("X") {
                "-X" => [-1.0, 0.0, 0.0],
                "Y" => [0.0, 1.0, 0.0],
                "-Y" => [0.0, -1.0, 0.0],
                _ => [1.0, 0.0, 0.0],
            };
            cmd("motion.roller", json!({"roller": roller, "surface": surface, "direction": d, "length": eval(length, ValueKind::Length)?}))
        }
        Asm::Wedge { a, b } => {
            let js = &s.doc.assembly.joints;
            let (Some(ja), Some(jb)) = (js.get(*a).map(|j| j.id), js.get(*b).map(|j| j.id)) else {
                return Err("pick the wedge's joint and the lever's".into());
            };
            let wedge = sel_items(inputs, 0).iter().find_map(body_of).ok_or("click the wedge or cone")?;
            let mut p = json!({"a": ja, "b": jb, "wedge": wedge});
            if let Some(roller) = sel_items(inputs, 1).iter().find_map(body_of) {
                p["roller"] = json!(roller);
            }
            cmd("joint.wedge", p)
        }
        Asm::Feeder { count, gap, direction, time } => {
            let part = sel_items(inputs, 0).iter().find_map(body_of).ok_or("click the part to feed")?;
            let n: u64 = count.trim().parse().map_err(|_| "Parts in the queue must be a whole number".to_string())?;
            let secs: f64 = time.trim().parse().map_err(|_| "Seconds per index must be a number".to_string())?;
            cmd(
                "parts.feeder",
                json!({"part": part, "count": n, "gap": eval(gap, ValueKind::Length)?, "direction": FEED_WAYS.get(*direction).copied().unwrap_or("X"), "time": secs}),
            )
        }
        Asm::Gripper { stroke } => {
            let base = sel_items(inputs, 0).iter().find_map(body_of).ok_or("click the gripper's body")?;
            let fingers: Vec<String> = sel_items(inputs, 1).iter().filter_map(body_of).map(str::to_string).collect();
            if fingers.len() < 2 {
                return Err("click two or more fingers".into());
            }
            cmd("motion.gripper", json!({"base": base, "fingers": fingers, "stroke": eval(stroke, ValueKind::Length)?}))
        }
        Asm::PickPlace { lift, travel, grip, values } => {
            let js = &s.doc.assembly.joints;
            let id = |i: usize| js.get(i).map(|j| j.id);
            let (Some(l), Some(tr)) = (id(*lift), id(*travel)) else { return Err("pick the lift and the travel joints".into()) };
            let v = |k: usize| values[k].trim().to_string();
            let mut p = json!({"lift": l, "travel": tr, "down": v(0), "there": v(2)});
            for (k, key) in [(1, "up"), (3, "back")] {
                if !v(k).is_empty() {
                    p[key] = json!(v(k));
                }
            }
            if let Some(g) = id(*grip) {
                p["grip"] = json!(g);
                p["close"] = json!(v(4));
                p["open"] = json!(v(5));
            }
            if let Ok(secs) = v(6).parse::<f64>() {
                p["time"] = json!(secs);
            }
            cmd("motion.pick_place", p)
        }
    })
}

/// Whether a playing joint may take its next step: not while the preview of the last step is still
/// being computed (so a slow preview slows the motion down instead of skipping ahead).
pub(crate) fn animation_may_step(preview_busy: bool) -> bool {
    !preview_busy
}

/// The preview's commands: OK's, with the joint's values playing its motion while animating.
pub fn animate(app: &SolveApp, k: &Asm, cmds: &mut Vec<(String, Value)>) {
    if let Asm::Coupling(f) = k {
        crate::dialogs_coupling::animate(&app.session, f, cmds);
    }
    if let Asm::Cam(f) = k {
        crate::dialogs_coupling::cam::animate(&app.session, f, cmds);
    }
    let Asm::Joint(f) = k else { return };
    if !f.animate {
        return;
    }
    let kind = f.joint_kind();
    let tau = std::f64::consts::TAU;
    let wave = (f.phase * tau).sin();
    let values: Vec<String> = (0..kind.dofs().len())
        .map(|i| {
            let limited = f.limits.get(i).filter(|l| l.0);
            let angle = kind.is_angle(i);
            let vk = if angle { ValueKind::Angle } else { ValueKind::Length };
            match limited.and_then(|(_, lo, hi)| Some((app.session.doc.eval(lo, vk).ok()?, app.session.doc.eval(hi, vk).ok()?))) {
                // Back and forth between the limits.
                Some((lo, hi)) => {
                    let v = lo + (hi - lo) * (0.5 - 0.5 * (f.phase * tau).cos());
                    if angle { format!("{} deg", v.to_degrees()) } else { format!("{v} mm") }
                }
                None if angle && i == 0 => format!("{} deg", f.phase * 360.0),
                None if angle => format!("{} deg", 30.0 * wave),
                None => format!("{} mm", 20.0 * wave),
            }
        })
        .collect();
    let drive = match f.editing {
        Some(id) => Some(id),
        None => match cmds.iter_mut().find(|(c, _)| c == "joint.create") {
            Some((_, p)) => {
                p["values"] = json!(values);
                None
            }
            // As-built joints start at zero: drive the new one after it is made, by its name
            // (several moving parts make a group or more joints first: owner, two blocks did
            // not slide).
            None => {
                if let Some((_, p)) = cmds.iter_mut().find(|(c, _)| c == "joint.as_built") {
                    // A pin in a path runs from one end of the slot to the other (owner).
                    let values = match path_range(p).filter(|_| kind == JointKind::PinPath && !f.limits.get(1).is_some_and(|l| l.0)) {
                        Some((lo, hi)) => vec!["0 deg".to_string(), format!("{} mm", lo + (hi - lo) * (0.5 - 0.5 * (f.phase * tau).cos()))],
                        None => values,
                    };
                    if p.get("name").and_then(Value::as_str).is_none() {
                        p["name"] = json!("Joint preview");
                    }
                    let name = p["name"].clone();
                    cmds.push(("joint.drive".into(), json!({"joint": name, "values": values})));
                    return;
                }
                Some(next_joint_id(&app.session))
            }
        },
    };
    if let Some(id) = drive {
        cmds.push(("joint.drive".into(), json!({"joint": id, "values": values})));
    }
}

/// Joint and drive previews show where the moved parts were (a yellow ghost); off, only where
/// they go. Kept while the app runs.
/// The joint dialog's Animate speed: an index into [`crate::dialogs_motion::SPEEDS`] (1× first).
static SPEED: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(2);

fn speed_factor() -> f64 {
    crate::dialogs_motion::SPEEDS.get(SPEED.load(std::sync::atomic::Ordering::Relaxed)).copied().unwrap_or(1.0)
}

/// Frames of one way of the saved video at the dialog's speed (owner: the GIF was slow). At 25
/// frames a second, 1× takes 2.4 s each way, as Play does; 4× takes 0.6 s.
pub(crate) fn video_frames(speed: f64) -> u32 {
    (60.0 / speed.max(0.25)).round().clamp(6.0, 240.0) as u32
}

static START_GHOST: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

thread_local! {
    /// Save Video… was pressed in the joint dialog; [`save_video`] runs it with the dialog.
    static SAVE_VIDEO: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Was Save Video… pressed (once)?
pub fn take_save_video() -> bool {
    SAVE_VIDEO.with(|v| v.replace(false))
}

/// The joint the dialog makes (or edits), driven back and forth over its range (or ±45° / ±20 mm)
/// and saved as an animated GIF from the view's camera. Drawn on a copy: the design is not
/// changed, and the joint need not be made first.
pub fn save_video(app: &mut SolveApp, d: &Dialog) {
    let Kind::Assembly(Asm::Joint(f)) = &d.kind else { return };
    let cmds = match crate::dialogs::apply_commands(app, d) {
        Ok(c) => c,
        Err(e) => {
            app.set_status(e, true);
            return;
        }
    };
    let kind = f.joint_kind();
    let (lo, hi) = match f.limits.first() {
        Some((true, lo, hi)) => (lo.clone(), hi.clone()),
        _ if kind.is_angle(0) => ("-45 deg".to_string(), "45 deg".to_string()),
        _ => ("-20 mm".to_string(), "20 mm".to_string()),
    };
    let joint = f.editing.unwrap_or_else(|| next_joint_id(&app.session));
    let (camera, guides) = (app.cam, crate::control::window_guides(app));
    let samples = video_frames(speed_factor());
    app.pick_save("Joint motion.gif", &["gif"], move |app, path| {
        let Some(mut path) = path else { return };
        if !path.to_ascii_lowercase().ends_with(".gif") {
            path.push_str(".gif");
        }
        let mut sc = app.session.scratch();
        sc.section = app.session.section;
        let made = cmds.iter().try_for_each(|(c, p)| sc.execute(c, p).map(|_| ())).and_then(|()| {
            sc.execute(
                "motion.export_animation",
                &json!({"joint": joint, "from": lo, "to": hi, "path": path, "camera": camera, "grid": guides.grid, "axes": guides.axes, "back_and_forth": true, "samples": samples, "fps": 25}),
            )
        });
        match made {
            Ok(_) => app.set_status(crate::i18n::format("ui.saved_to", &[("path", &path)]), false),
            Err(e) => app.set_status(e.to_string(), true),
        }
    });
}

fn next_joint_id(s: &Session) -> u64 {
    s.doc.assembly.joints.iter().map(|j| j.id).max().unwrap_or(0) + 1
}

/// Joint and drive previews: the commands run on a scratch copy and the placed model before and
/// after is compared, so the components that move show where they go (`None`: not such
/// commands).
pub fn world_preview(s: &Session, cmds: &[(String, Value)], colors: Colors) -> Option<Result<Built, String>> {
    // Any feature, when components are placed away from their frames: the preview must show
    // the world the viewport shows.
    let moves = cmds.iter().all(|(c, _)| MOVES.contains(&c.as_str()));
    if cmds.is_empty() || !(moves || solidcraft_engine::frames::placed(s)) {
        return None;
    }
    let preview = match s.preview_visible_world(cmds) {
        Ok(preview) => preview,
        Err(error) => return Some(Err(error.to_string())),
    };
    let stopped = cmds
        .iter()
        .zip(&preview.replies)
        .find(|((c, _), r)| {
            c == "joint.drive" && (r["stopped_by_loop"].is_object() || r["stopped_by_contact"].is_object() || r["unconnected"].is_string())
        })
        .map(|(_, r)| r.clone());
    let (before, after) = (preview.before, preview.after);
    // A moved component looks like itself (no new surface), with its old place as the ghost
    // (yellow) unless that is turned off in the joint dialog (owner).
    let removed = if START_GHOST.load(std::sync::atomic::Ordering::Relaxed) { colors.removed } else { [0, 0, 0, 0] };
    let colors = Colors { added: colors.body, new_body: colors.body, removed, ..colors };
    let built = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| crate::preview::build(&before, &after, colors)));
    Some(match built {
        Ok(mut b) => {
            b.bounds = after.bodies.iter().fold(Aabb3::EMPTY, |acc, x| acc.union(&x.mesh().bounds()));
            b.stopped = stopped;
            Ok(b)
        }
        Err(_) => Err("the preview failed".into()),
    })
}

/// What a drive that stopped short of the asked values says: where the joint got to and why
/// (`None`: it went all the way). `reply` is `joint.drive`'s result. A drive whose joint is
/// joined to nothing grounded moves nothing, and says which part that is.
pub fn drive_stop(reply: &Value) -> Option<String> {
    if let Some(part) = reply.get("unconnected").and_then(Value::as_str) {
        return Some(crate::i18n::format("drive.unconnected", &[("part", part)]));
    }
    // The values come as joint.list gives them: degrees and millimetres.
    let at: Vec<String> = reply
        .get("values")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|v| Some((v.get("value")?.as_f64()?, v.get("unit")?.as_str()?)))
        .map(|(v, unit)| if unit == "deg" { num((v * 10.0).round() / 10.0, "deg") } else { num((v * 100.0).round() / 100.0, "mm") })
        .collect();
    let at = at.join(", ");
    let name = |v: &Value| v.as_str().unwrap_or_default().to_string();
    if let Some(l) = reply.get("stopped_by_loop").filter(|v| v.is_object()) {
        return Some(crate::i18n::format("drive.stopped_by_loop", &[("value", &at), ("joint", &name(&l["joint"]))]));
    }
    let c = reply.get("stopped_by_contact").filter(|v| v.is_object())?;
    Some(crate::i18n::format("drive.stopped_by_contact", &[("value", &at), ("a", &name(&c["a"])), ("b", &name(&c["b"]))]))
}

// ---- overlay ----

/// Snap glyphs under the cursor and at the picked origins; the overlap of an interference.
pub fn overlay(app: &SolveApp, painter: &egui::Painter, proj: &Proj, d: &mut Dialog) {
    let t = Tokens::get();
    let Kind::Assembly(k) = &mut d.kind else { return };
    if let Asm::Interference { overlaps, .. } = k {
        // Front faces only, shaded by how they face the view.
        let back = proj.cam.back();
        for m in overlaps.iter() {
            let mut em = egui::Mesh::default();
            for tri in &m.triangles {
                let Some(ps) = m.tri(tri) else { continue };
                let Some(n) = (ps[1] - ps[0]).cross(ps[2] - ps[0]).normalized() else { continue };
                let facing = n.dot(back);
                if facing <= 0.0 {
                    continue;
                }
                let k = 0.55 + 0.45 * facing;
                let shade = |c: u8| (f64::from(c) * k) as u8;
                let ic = t.interference;
                let fill = Color32::from_rgba_unmultiplied(shade(ic.r()), shade(ic.g()), shade(ic.b()), 210);
                let sp: Vec<Pos2> = ps.iter().filter_map(|p| proj.to_screen(*p)).collect();
                if sp.len() == 3 {
                    let base = em.vertices.len() as u32;
                    for p in sp {
                        em.colored_vertex(p, fill);
                    }
                    em.add_triangle(base, base + 1, base + 2);
                }
            }
            painter.add(egui::Shape::mesh(em));
        }
        return;
    }
    if let Asm::Trace(f) = k {
        trace::overlay(painter, proj, f);
    }
    // A joint names its two picks; a joint origin and a trace have one. As-built picks its
    // parts as bodies: its one snap is the joint's Position.
    let two = matches!(k, Asm::Joint(_));
    let as_built = matches!(k, Asm::Joint(f) if f.as_built);
    let hover = match k {
        Asm::Joint(f) => Some(&mut f.hover),
        Asm::JointOrigin { hover, .. } => Some(hover),
        Asm::Trace(f) => Some(&mut f.hover),
        _ => None,
    };
    let Some(hover) = hover else { return };
    // The picked origins: Component 1 in the accent colour, Component 2 in orange.
    let picked: Vec<(SnapPt, Color32)> = d
        .inputs
        .iter()
        .enumerate()
        .filter(|(_, i)| i.accept == SNAPS)
        .filter_map(|(n, i)| i.items.first().and_then(|x| snap_of(&app.session, x)).map(|s| (s, if n == 0 { t.accent } else { t.warning })))
        .collect();
    for (n, (s, c)) in picked.iter().enumerate() {
        let tag = if as_built {
            "Position".to_string()
        } else if n == 0 {
            "Fixed part".to_string()
        } else {
            "Moving part".to_string()
        };
        glyph(painter, proj, s, *c, app.cam.half_height(), two.then_some(tag.as_str()));
    }
    // The snap under the cursor (found again only when the hovered item changes).
    let accepting = d.inputs.get(d.active).is_some_and(|i| i.accept == SNAPS);
    let under = app.viewport.hover.as_ref().and_then(crate::viewport::hit_sel).filter(|_| accepting);
    match under {
        Some(sel) => {
            let fresh = !matches!(hover, Some((s, _)) if *s == sel);
            if fresh {
                *hover = Some((sel.clone(), snap_of(&app.session, &sel)));
            }
            if let Some((_, Some(s))) = hover.as_ref() {
                glyph(painter, proj, s, t.hover_profile_edge, app.cam.half_height(), Some(snap_name(s.kind)));
            }
        }
        None => *hover = None,
    }
}

thread_local! {
    /// The last hovered pick and where it snaps, for point inputs outside joints (found again only
    /// when the hovered item changes: a hole's centre is fitted from its facets).
    static POINT_HOVER: std::cell::RefCell<Option<(Sel, Option<SnapPt>)>> = const { std::cell::RefCell::new(None) };
}

/// For a dialog whose active input takes points (it accepts vertices): the snap under the cursor
/// with its name, so a hole's centre or an edge's middle shows before the click (sel_point uses
/// the same snap on the click).
pub fn point_hover(app: &SolveApp, painter: &egui::Painter, proj: &Proj, d: &Dialog) {
    let takes_points = d.inputs.get(d.active).is_some_and(|i| i.accept & crate::selection::VERTICES != 0);
    let under = app.viewport.hover.as_ref().and_then(crate::viewport::hit_sel).filter(|_| takes_points && app.session.active_sketch.is_none());
    let Some(sel) = under else {
        POINT_HOVER.with(|h| *h.borrow_mut() = None);
        return;
    };
    let snap = POINT_HOVER.with(|h| {
        let mut h = h.borrow_mut();
        if !matches!(h.as_ref(), Some((s, _)) if *s == sel) {
            *h = Some((sel.clone(), snap_of(&app.session, &sel)));
        }
        h.as_ref().and_then(|(_, s)| s.clone())
    });
    if let Some(s) = snap {
        let t = Tokens::get();
        glyph(painter, proj, &s, t.hover_profile_edge, app.cam.half_height(), Some(snap_name(s.kind)));
    }
}

/// A snap: its kind's marker at the point and the z axis as an arrow.
fn glyph(painter: &egui::Painter, proj: &Proj, s: &SnapPt, col: Color32, half_height: f64, tag: Option<&str>) {
    let Some(c) = proj.to_screen(s.at) else { return };
    let len = half_height * 2.0 * 0.06;
    crate::icons::markers::snap(painter, c, proj.to_screen(s.at + s.z * len), s.kind, col, tag);
}

/// What a snap is called (the hover label).
fn snap_name(k: SnapKind) -> &'static str {
    match k {
        SnapKind::FaceCenter => "Face center",
        SnapKind::CircleCenter => "Circle center",
        SnapKind::EdgeMid => "Edge midpoint",
        SnapKind::Vertex => "Vertex",
    }
}

// ---- timeline and browser ----

/// A joint's menu (timeline and browser): Edit, Drive, Suppress, Delete.
fn joint_menu(
    app: &SolveApp,
    ui: &mut egui::Ui,
    (id, kind, suppressed): (u64, JointKind, bool),
    open: &mut Option<Dialog>,
    run: &mut Option<(&'static str, Value)>,
) {
    if crate::ui_kit::button(ui, crate::i18n::tr_label("Edit Joint"), crate::ui_kit::Button::Normal).clicked() {
        *open = edit_joint(app, id);
        ui.close();
    }
    if kind != JointKind::Rigid && crate::ui_kit::button(ui, crate::i18n::tr_label("Drive Joint"), crate::ui_kit::Button::Normal).clicked() {
        *open = drive_joint(app, id);
        ui.close();
    }
    if crate::ui_kit::button(ui, crate::i18n::tr_label(if suppressed { "Unsuppress" } else { "Suppress" }), crate::ui_kit::Button::Normal).clicked() {
        *run = Some(("joint.edit", json!({"joint": id, "suppressed": !suppressed})));
        ui.close();
    }
    ui.separator();
    if crate::ui_kit::button(ui, crate::i18n::tr_label("Delete"), crate::ui_kit::Button::Normal).clicked() {
        *run = Some(("selection.delete", json!({ "joints": [id] })));
        ui.close();
    }
}

/// Joints after the features in the timeline: double-click edits, the menu drives, suppresses
/// or deletes. Returns the x after them.
pub fn timeline_joints(app: &mut SolveApp, ui: &mut egui::Ui, p: &egui::Painter, mut x: f32, r: egui::Rect) -> f32 {
    let t = Tokens::get();
    let joints: Vec<(u64, String, JointKind, bool)> =
        app.session.doc.assembly.joints.iter().map(|j| (j.id, j.name.clone(), j.kind, j.suppressed)).collect();
    if joints.is_empty() {
        return x;
    }
    x += 8.0;
    let mut open: Option<Dialog> = None;
    let mut run: Option<(&'static str, Value)> = None;
    for (id, name, kind, suppressed) in joints {
        let br = egui::Rect::from_min_size(egui::pos2(x, r.top() + 6.0), vec2(28.0, 28.0));
        crate::scenario::publish_handle(&format!("timeline-joint:{name}"), br.center());
        let resp = ui.interact(br, ui.id().with(("joint", id)), egui::Sense::click());
        let bg = if app.tree.picked_joints.contains(&id) {
            t.accent_soft
        } else if resp.hovered() {
            t.hover
        } else {
            t.timeline_item
        };
        p.rect(br, 3.0, bg, Stroke::new(1.0, t.border), egui::StrokeKind::Inside);
        crate::icons::paint_icon(p, br.shrink(4.0), "joint", f32::from((if suppressed { t.border } else { t.icon }).a()) / 255.0);
        if suppressed {
            p.line_segment([br.left_bottom() + vec2(4.0, -4.0), br.right_top() + vec2(-4.0, 4.0)], Stroke::new(1.5, t.text_dim));
        }
        let resp = resp.on_hover_text(format!("{name}  ({kind:?} joint)\nDouble-click to edit · right-click for more"));
        if resp.double_clicked() {
            open = edit_joint(app, id);
        } else if resp.clicked() {
            pick_joint(app, id, ui.input(|i| i.modifiers.command || i.modifiers.ctrl));
        }
        if resp.secondary_clicked() && !app.tree.picked_joints.contains(&id) {
            pick_joint(app, id, false);
        }
        crate::ui_kit::Menu::context(&resp, |ui| joint_menu(app, ui, (id, kind, suppressed), &mut open, &mut run));
        x += 32.0;
    }
    if let Some((c, prm)) = run {
        if c == "selection.delete" {
            crate::delete::request(app, prm);
        } else {
            let _ = app.run(c, prm);
        }
    }
    if let Some(d) = open {
        app.tool = None;
        app.dialog = Some(d);
    }
    x
}

/// Named joint rows for the vertical feature-history layout.
pub fn timeline_joints_vertical(app: &mut SolveApp, ui: &mut egui::Ui) {
    let t = Tokens::get();
    let joints: Vec<(u64, String, JointKind, bool)> =
        app.session.doc.assembly.joints.iter().map(|joint| (joint.id, joint.name.clone(), joint.kind, joint.suppressed)).collect();
    if joints.is_empty() {
        return;
    }
    ui.add_space(4.0);
    ui.label(egui::RichText::new("JOINTS").size(crate::theme::Tokens::get().font_micro).semibold().color(t.text_dim));
    let mut open = None;
    let mut run = None;
    for (id, name, kind, suppressed) in joints {
        let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 30.0), egui::Sense::click());
        crate::scenario::publish_handle(&format!("timeline-joint:{name}"), rect.center());
        if app.tree.picked_joints.contains(&id) {
            ui.painter().rect_filled(rect, 3.0, t.accent_soft);
        } else if response.hovered() {
            ui.painter().rect_filled(rect, 3.0, t.hover);
        }
        let icon = egui::Rect::from_min_size(egui::pos2(rect.left() + 4.0, rect.top() + 4.0), vec2(22.0, 22.0));
        crate::icons::paint_icon(ui.painter(), icon, "joint", f32::from((if suppressed { t.border } else { t.icon }).a()) / 255.0);
        if suppressed {
            ui.painter().line_segment([icon.left_bottom(), icon.right_top()], Stroke::new(1.5, t.text_dim));
        }
        ui.painter().text(
            egui::pos2(icon.right() + 7.0, rect.center().y),
            egui::Align2::LEFT_CENTER,
            &name,
            egui::FontId::proportional(crate::theme::Tokens::get().font_body),
            if suppressed { t.text_dim } else { t.text },
        );
        let response = response.on_hover_text(format!("{name}  ({kind:?} joint)\nDouble-click to edit · right-click for more"));
        if response.double_clicked() {
            open = edit_joint(app, id);
        } else if response.clicked() {
            pick_joint(app, id, ui.input(|i| i.modifiers.command || i.modifiers.ctrl));
        }
        if response.secondary_clicked() && !app.tree.picked_joints.contains(&id) {
            pick_joint(app, id, false);
        }
        crate::ui_kit::Menu::context(&response, |ui| joint_menu(app, ui, (id, kind, suppressed), &mut open, &mut run));
    }
    if let Some((command, params)) = run {
        if command == "selection.delete" {
            crate::delete::request(app, params);
        } else {
            let _ = app.run(command, params);
        }
    }
    if let Some(dialog) = open {
        app.tool = None;
        app.dialog = Some(dialog);
    }
}

/// The Joints folder at the end of the Browser: a row per joint (double-click edits, the menu
/// edits, drives, suppresses or deletes).
pub fn browser_joints(app: &mut SolveApp, ui: &mut egui::Ui, depth: usize) {
    use crate::browser::{Row, draw_row, is_open, toggle};
    let joints: Vec<(u64, String, JointKind, bool)> =
        app.session.doc.assembly.joints.iter().map(|j| (j.id, j.name.clone(), j.kind, j.suppressed)).collect();
    app.tree.picked_joints.retain(|p| joints.iter().any(|j| j.0 == *p));
    if joints.is_empty() {
        return;
    }
    // Drawn like every other browser node (its fold, eye and rows publish `fold:Joints`,
    // `eye:Joints`, `row:<name>`). The folder's eye is its own: hiding it hides every joint's
    // glyph without changing each joint's eye.
    let key = "c0/joints";
    let open = is_open(app, key, true);
    let folder_shown = !app.session.folder_hidden(key);
    let r = draw_row(
        ui,
        ui.id().with(key),
        &Row { depth, fold: Some(open), eye: Some(folder_shown), icon: "folder", label: "Joints", dim: !folder_shown, ..Default::default() },
    );
    if r.eye {
        crate::browser::toggle_folder(app, key);
    } else if r.fold || r.clicked {
        toggle(app, key, true);
    }
    if !open {
        return;
    }
    let mut dialog: Option<Dialog> = None;
    for (id, name, kind, suppressed) in joints {
        let visible = app.session.joint_visible(id);
        let selected = app.tree.picked_joints.contains(&id);
        let r = draw_row(
            ui,
            ui.id().with(("joint", id)),
            &Row {
                depth: depth + 1,
                eye: Some(visible),
                icon: "joint",
                label: &name,
                name: true,
                selected,
                dim: suppressed || !visible || !folder_shown,
                ..Default::default()
            },
        );
        if let Some(resp) = &r.resp {
            resp.clone().on_hover_text(format!("{kind:?} joint"));
        }
        if r.eye {
            let _ = app.run("browser.visibility", json!({ "joints": [id], "visible": !visible }));
        } else if r.clicked {
            pick_joint(app, id, ui.input(|i| i.modifiers.command || i.modifiers.ctrl));
        }
        if r.double {
            dialog = edit_joint(app, id);
        }
        // The same menus as the rest of the browser.
        if let Some(at) = r.secondary {
            if !app.tree.picked_joints.contains(&id) {
                pick_joint(app, id, false);
            }
            crate::context_menu::open_for(app, at, crate::context_menu::Target::Joint { id });
        }
    }
    if let Some(d) = dialog {
        app.tool = None;
        app.dialog = Some(d);
    }
}

/// A click on a joint's browser row: it becomes the pick (or, with Ctrl, toggles in or out of
/// it). Picked joints draw highlighted in the viewport, even hidden ones.
pub fn pick_joint(app: &mut SolveApp, id: u64, add: bool) {
    app.tree.picked_timeline_groups.clear();
    app.tree.timeline_anchor = None;
    if !add {
        let was = app.tree.picked_joints == [id];
        app.tree.picked_joints.clear();
        app.tree.picked_canvases.clear();
        app.tree.picked_components.clear();
        let _ = app.run("select.clear", json!({}));
        if !was {
            app.tree.picked_joints.push(id);
        }
    } else if app.tree.picked_joints.contains(&id) {
        app.tree.picked_joints.retain(|j| *j != id);
    } else {
        app.tree.picked_joints.push(id);
    }
}

#[cfg(test)]
#[path = "dialogs_assembly_tests.rs"]
mod tests;

thread_local! {
    /// Named joint origins in the world, for the design state they were found in.
    static ORIGINS: std::cell::RefCell<Option<(String, Vec<(String, solidcraft_engine::doc::Mat)>)>> = const { std::cell::RefCell::new(None) };
}

/// Named joint origins in the world: on their occurrence's component, so they move with it
/// (joint drives, free moves not captured yet, Capture Position).
pub fn origins_world(s: &Session) -> Vec<(String, solidcraft_engine::doc::Mat)> {
    if s.doc.assembly.origins.is_empty() {
        return Vec::new();
    }
    let key = format!("{}:{:?}", s.revision, s.pending_moves);
    if let Some(v) = ORIGINS.with(|o| o.borrow().as_ref().filter(|(k, _)| *k == key).map(|(_, v)| v.clone())) {
        return v;
    }
    let doc: std::borrow::Cow<solidcraft_engine::doc::Document> = if s.pending_moves.is_empty() {
        std::borrow::Cow::Borrowed(&*s.doc)
    } else {
        let mut d = (*s.doc).clone();
        for o in &mut d.occurrences {
            if let Some(m) = s.pending_moves.get(&o.id) {
                o.transform = *m;
            }
        }
        std::borrow::Cow::Owned(d)
    };
    let st = s.model.state();
    let v: Vec<_> = doc.assembly.origins.iter().filter_map(|o| doc.origin_world(&st, &o.origin).ok().map(|m| (o.name.clone(), m))).collect();
    ORIGINS.with(|o| *o.borrow_mut() = Some((key, v.clone())));
    v
}

/// Named joint origins in the viewport: a small triad where each sits.
pub fn origins(app: &SolveApp, painter: &egui::Painter, proj: &Proj) {
    let t = Tokens::get();
    let len = app.cam.half_height() * 2.0 * 0.04;
    for (_, m) in origins_world(&app.session) {
        let at = solidcraft_engine::doc::apply_point(&m, Vec3::ZERO);
        let Some(c) = proj.to_screen(at) else { continue };
        for (axis, col) in [(Vec3::X, t.axis_x), (Vec3::Y, t.axis_y), (Vec3::Z, t.axis_z)] {
            if let Some(tip) = proj.to_screen(at + solidcraft_engine::doc::apply_vector(&m, axis) * len) {
                painter.line_segment([c, tip], Stroke::new(2.0, col));
            }
        }
        painter.circle(c, 4.5, t.panel, Stroke::new(1.5, t.text));
    }
}

thread_local! {
    /// Joint frames in the world (joint id → A's frame), for the design state they were found in.
    static JOINT_FRAMES: std::cell::RefCell<Option<(String, Vec<(u64, solidcraft_engine::doc::Mat)>)>> = const { std::cell::RefCell::new(None) };
}

/// Each joint's frame in the world (where its glyph sits): the frame of its first origin, on
/// its occurrence as placed (including moves not captured yet).
pub fn joint_frames_world(s: &Session) -> Vec<(u64, solidcraft_engine::doc::Mat)> {
    if s.doc.assembly.joints.is_empty() {
        return Vec::new();
    }
    let key = format!("{}:{:?}", s.revision, s.pending_moves);
    if let Some(v) = JOINT_FRAMES.with(|o| o.borrow().as_ref().filter(|(k, _)| *k == key).map(|(_, v)| v.clone())) {
        return v;
    }
    let doc: std::borrow::Cow<solidcraft_engine::doc::Document> = if s.pending_moves.is_empty() {
        std::borrow::Cow::Borrowed(&*s.doc)
    } else {
        let mut d = (*s.doc).clone();
        for o in &mut d.occurrences {
            if let Some(m) = s.pending_moves.get(&o.id) {
                o.transform = *m;
            }
        }
        std::borrow::Cow::Owned(d)
    };
    let st = s.model.state();
    let v: Vec<_> = doc.assembly.joints.iter().filter_map(|j| doc.origin_world(&st, &j.a).ok().map(|m| (j.id, m))).collect();
    JOINT_FRAMES.with(|o| *o.borrow_mut() = Some((key, v.clone())));
    v
}

/// The joints whose glyph the viewport draws, and whether each is highlighted. A hidden joint
/// isn't drawn (it still constrains and moves the parts), except while it is picked in the
/// browser: then it shows highlighted until the pick goes away.
pub fn drawn_joints(app: &SolveApp) -> Vec<(u64, bool)> {
    app.session
        .doc
        .assembly
        .joints
        .iter()
        .filter_map(|j| {
            let picked = app.tree.picked_joints.contains(&j.id);
            (picked || app.session.joint_drawn(j.id)).then_some((j.id, picked))
        })
        .collect()
}

/// Joint glyphs in the viewport: a ring where the joint sits, its motion axis, and its limits
/// (ticks on the ring for a turn, along the axis for a slide). Glyphs are only drawn; they are
/// never picked in the viewport.
/// The ways a roller travels or a feeder feeds.
const FEED_WAYS: [&str; 4] = ["X", "-X", "Y", "-Y"];

/// The springs (Spring), each a coil between its two parts wherever they are now.
pub fn spring_glyphs(app: &SolveApp, painter: &egui::Painter, proj: &Proj) {
    let doc = &app.session.doc;
    if doc.assembly.springs.is_empty() {
        return;
    }
    let t = Tokens::get();
    for sp in doc.assembly.springs.iter().take(500) {
        // A simulation shows some as they really are, wire and all.
        if app.session.work_view.as_ref().is_some_and(|w| w.coils.contains(&sp.id)) {
            continue;
        }
        let (a, b) = solidcraft_engine::cmd::motion_kit::spring_ends(doc, sp);
        // With its parts, where a drag or a simulation has them now.
        let moved = |occ: u64, at: [f64; 3], p: Vec3| {
            app.session.pending_moves.get(&occ).map_or(p, |m| solidcraft_engine::doc::apply_point(m, Vec3::new(at[0], at[1], at[2])))
        };
        let (a, b) = (moved(sp.a, sp.at_a, a), moved(sp.b, sp.at_b, b));
        let pts: Vec<Pos2> = sp.coil(a, b, 16).into_iter().filter_map(|q| proj.to_screen(q)).collect();
        if pts.len() > 1 {
            painter.add(egui::Shape::line(pts, Stroke::new(2.0, t.accent)));
        }
        for end in [a, b] {
            if let Some(c) = proj.to_screen(end) {
                painter.circle_filled(c, 3.0, t.accent);
            }
        }
    }
}

pub fn joint_glyphs(app: &SolveApp, painter: &egui::Painter, proj: &Proj) {
    let drawn = drawn_joints(app);
    if drawn.is_empty() {
        return;
    }
    let t = Tokens::get();
    let frames = joint_frames_world(&app.session);
    let len = app.cam.half_height() * 2.0 * 0.05;
    let at = |m: &solidcraft_engine::doc::Mat, x: f64, y: f64, z: f64| solidcraft_engine::doc::apply_point(m, Vec3::new(x, y, z));
    for (id, picked) in drawn {
        let Some(j) = app.session.doc.assembly.joints.iter().find(|j| j.id == id) else { continue };
        let Some((_, m)) = frames.iter().find(|(f, _)| *f == id) else { continue };
        let col = if picked {
            t.sel_edge
        } else if j.suppressed {
            t.text_dim
        } else {
            t.accent
        };
        let width = if picked { 2.5 } else { 1.5 };
        let stroke = Stroke::new(width, col);
        let Some(c) = proj.to_screen(at(m, 0.0, 0.0, 0.0)) else { continue };
        // The motion axis (z), both ways.
        if let (Some(a), Some(b)) = (proj.to_screen(at(m, 0.0, 0.0, -len)), proj.to_screen(at(m, 0.0, 0.0, len))) {
            painter.line_segment([a, b], stroke);
        }
        // A ring about the axis.
        let r = len * 0.5;
        let ring: Vec<Pos2> = (0..=32)
            .filter_map(|k| {
                let a = k as f64 / 32.0 * std::f64::consts::TAU;
                proj.to_screen(at(m, r * a.cos(), r * a.sin(), 0.0))
            })
            .collect();
        if ring.len() > 1 {
            painter.add(egui::Shape::line(ring, stroke));
        }
        // Limits: ticks across the ring for a turn, across the axis (or slot) for a slide.
        for (i, lim) in j.limits.iter().enumerate() {
            let Some((lo, hi)) = lim else { continue };
            let name = j.kind.dofs().get(i).copied().unwrap_or("");
            for v in [*lo, *hi] {
                if !v.is_finite() {
                    continue;
                }
                let (p, q) = match name {
                    "angle" => ((v.cos() * r * 0.7, v.sin() * r * 0.7, 0.0), (v.cos() * r * 1.3, v.sin() * r * 1.3, 0.0)),
                    "distance" if v.abs() < 1e6 => ((-r * 0.3, 0.0, v), (r * 0.3, 0.0, v)),
                    "slide" if v.abs() < 1e6 => ((v, -r * 0.3, 0.0), (v, r * 0.3, 0.0)),
                    _ => continue,
                };
                if let (Some(p), Some(q)) = (proj.to_screen(at(m, p.0, p.1, p.2)), proj.to_screen(at(m, q.0, q.1, q.2))) {
                    painter.line_segment([p, q], Stroke::new(width, t.warning));
                }
            }
        }
        painter.circle(c, if picked { 4.5 } else { 3.5 }, t.panel, stroke);
    }
}

#[cfg(test)]
#[path = "joint_browser_tests.rs"]
mod joint_browser_tests;
