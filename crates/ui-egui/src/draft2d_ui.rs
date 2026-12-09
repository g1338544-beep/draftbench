//! The 2D page: free 2D drafting the way AutoCAD users work. A dark canvas with a crosshair and
//! pickbox, object snaps (end, middle, centre, quadrant, crossing; F3), ortho (F8), polar tracking
//! (F10), grips on selected objects (click a grip, then where it goes; or drag it), dragging a
//! selection to move it, window (left to right) and crossing (right to left) selection, and a
//! command line: aliases typed and Enter or Space (L, PL, REC, POL, C, A, T, DIM, O, TR, EX, F,
//! CHA, M, CO, RO, MI, SC, X, E, DI, LI, Z, U, LA, HELP), typed points (`x,y`, `@dx,dy`,
//! `@length<angle`, or a length along the cursor), Enter on an empty line repeats the last
//! command, up and down recall earlier lines, Esc cancels. Every change goes through the
//! `draft2d.*` commands, so it is one undo step and is saved in the design.

use egui::{Color32, Pos2, Rect, Sense, Stroke, pos2, vec2};
use serde_json::{Value, json};
use solidcraft_engine::doc::draft2d::{self, DimKind, Draft2d, Shape, SnapKind};
use solidcraft_engine::geom::{Vec2, Vec3};
use solidcraft_engine::render::Camera;

use crate::SolveApp;
use crate::ui_kit::{Container, Edge, Surface};

/// The tab the page shows.
pub const TAB: &str = "2D";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToolKind {
    Line,
    Polyline,
    Rectangle,
    Polygon,
    Circle,
    Arc,
    Text,
    Dim,
    Offset,
    Trim,
    Extend,
    Fillet,
    Chamfer,
    Move,
    Copy,
    Rotate,
    Mirror,
    Scale,
    Explode,
    Erase,
    Distance,
    List,
    Zoom,
    /// A grip of a selected object being moved.
    Grip,
}

impl ToolKind {
    fn name(self) -> &'static str {
        match self {
            ToolKind::Line => "LINE",
            ToolKind::Polyline => "PLINE",
            ToolKind::Rectangle => "RECTANG",
            ToolKind::Polygon => "POLYGON",
            ToolKind::Circle => "CIRCLE",
            ToolKind::Arc => "ARC",
            ToolKind::Text => "TEXT",
            ToolKind::Dim => "DIM",
            ToolKind::Offset => "OFFSET",
            ToolKind::Trim => "TRIM",
            ToolKind::Extend => "EXTEND",
            ToolKind::Fillet => "FILLET",
            ToolKind::Chamfer => "CHAMFER",
            ToolKind::Move => "MOVE",
            ToolKind::Copy => "COPY",
            ToolKind::Rotate => "ROTATE",
            ToolKind::Mirror => "MIRROR",
            ToolKind::Scale => "SCALE",
            ToolKind::Explode => "EXPLODE",
            ToolKind::Erase => "ERASE",
            ToolKind::Distance => "DIST",
            ToolKind::List => "LIST",
            ToolKind::Zoom => "ZOOM",
            ToolKind::Grip => "STRETCH",
        }
    }

    /// Tools that work on a selection first.
    fn selects(self) -> bool {
        matches!(
            self,
            ToolKind::Move
                | ToolKind::Copy
                | ToolKind::Rotate
                | ToolKind::Mirror
                | ToolKind::Scale
                | ToolKind::Erase
                | ToolKind::Explode
                | ToolKind::List
        )
    }

    /// The tool a typed alias or ribbon name starts.
    pub fn parse(s: &str) -> Option<ToolKind> {
        Some(match s.trim().to_ascii_uppercase().as_str() {
            "L" | "LINE" => ToolKind::Line,
            "PL" | "PLINE" | "POLYLINE" => ToolKind::Polyline,
            "REC" | "RECT" | "RECTANG" | "RECTANGLE" => ToolKind::Rectangle,
            "POL" | "POLYGON" => ToolKind::Polygon,
            "C" | "CIRCLE" => ToolKind::Circle,
            "A" | "ARC" => ToolKind::Arc,
            "T" | "DT" | "MT" | "TEXT" | "DTEXT" | "MTEXT" => ToolKind::Text,
            "DIM" | "DLI" | "DIMLINEAR" | "DAL" | "DIMALIGNED" | "DRA" | "DIMRADIUS" | "DDI" | "DIMDIAMETER" => ToolKind::Dim,
            "O" | "OFFSET" => ToolKind::Offset,
            "TR" | "TRIM" => ToolKind::Trim,
            "EX" | "EXTEND" => ToolKind::Extend,
            "F" | "FILLET" => ToolKind::Fillet,
            "CHA" | "CHAMFER" => ToolKind::Chamfer,
            "M" | "MOVE" => ToolKind::Move,
            "CO" | "CP" | "COPY" => ToolKind::Copy,
            "RO" | "ROTATE" => ToolKind::Rotate,
            "MI" | "MIRROR" => ToolKind::Mirror,
            "SC" | "SCALE" => ToolKind::Scale,
            "X" | "EXPLODE" => ToolKind::Explode,
            "E" | "ERASE" | "DELETE" => ToolKind::Erase,
            "DI" | "DIST" | "DISTANCE" | "MEA" | "MEASUREGEOM" => ToolKind::Distance,
            "LI" | "LIST" | "AA" | "AREA" => ToolKind::List,
            "Z" | "ZOOM" => ToolKind::Zoom,
            _ => return None,
        })
    }
}

/// Every alias, for HELP.
pub const HELP: &str = "L line  PL polyline  REC rectangle  POL polygon  C circle  A arc  T text  DIM dimension  O offset  TR trim  EX extend  F fillet  CHA chamfer  M move  CO copy  RO rotate  MI mirror  SC scale  X explode  E erase  DI distance  LI list/area  Z zoom  U undo  LA layers  F3 snaps  F8 ortho  F10 polar";

/// A tool in progress: the points clicked so far and the entities it works on.
#[derive(Clone, Debug)]
pub struct Tool {
    pub kind: ToolKind,
    pub pts: Vec<Vec2>,
    pub ids: Vec<String>,
    /// Picks on entities (where each was clicked), for offset, fillet and the like.
    pub picks: Vec<(String, Vec2)>,
    /// Still collecting the selection (modify tools).
    pub selecting: bool,
    /// A text tool waiting for its words.
    pub typing: bool,
    /// An option chosen on the command line (circle 2P/3P, aligned dimension, zoom window…).
    pub mode: String,
    /// The grip being moved (`ToolKind::Grip`).
    pub grip: usize,
}

impl Tool {
    fn new(kind: ToolKind) -> Tool {
        Tool { kind, pts: Vec::new(), ids: Vec::new(), picks: Vec::new(), selecting: false, typing: false, mode: String::new(), grip: 0 }
    }
}

/// What a press on the canvas started.
#[derive(Clone, Debug)]
enum Drag {
    /// A selection box from this page point.
    Box(Vec2),
    /// A grip of an entity (id, grip index) dragged.
    Grip(String, usize),
    /// The selection dragged from this point.
    Selection(Vec2),
}

pub struct State {
    pub tool: Option<Tool>,
    pub selection: Vec<String>,
    /// The command line.
    pub input: String,
    /// The last lines the command line printed.
    pub log: Vec<String>,
    /// Lines typed before (up and down recall them).
    history: Vec<String>,
    history_at: Option<usize>,
    pub ortho: bool,
    pub osnap: bool,
    pub polar: bool,
    pub panel_open: bool,
    /// Tool paths of the CAM operations drawn on the page.
    pub cam_show: bool,
    /// The paths last worked out, and the design revision they belong to.
    cam_paths: Option<(u64, Vec<(usize, bool, Vec<[f64; 3]>)>)>,
    /// The G-code last made (shown in the panel).
    cam_code: Option<String>,
    pub design_camera: Option<(Camera, bool)>,
    drag: Option<Drag>,
    pub offset_distance: f64,
    pub fillet_radius: f64,
    pub chamfer: (f64, f64),
    pub polygon_sides: u32,
    pub text_height: f64,
    /// The last command, which Enter on an empty line repeats.
    last: Option<ToolKind>,
    /// The canvas size the view was last fitted to.
    fitted: Option<egui::Vec2>,
    /// The point under the cursor (snapped) and the snap that found it.
    cursor: Option<(Vec2, Option<SnapKind>)>,
    /// The polar tracking angle the cursor was held to (degrees).
    tracking: Option<f64>,
}

impl Default for State {
    fn default() -> Self {
        State {
            tool: None,
            selection: Vec::new(),
            input: String::new(),
            log: vec!["2D page: type a command and press Enter or Space (HELP lists them), or pick one above.".into()],
            history: Vec::new(),
            history_at: None,
            ortho: false,
            osnap: true,
            polar: true,
            panel_open: true,
            cam_show: true,
            cam_paths: None,
            cam_code: None,
            design_camera: None,
            drag: None,
            offset_distance: 10.0,
            fillet_radius: 0.0,
            chamfer: (5.0, 5.0),
            polygon_sides: 6,
            text_height: 3.5,
            last: None,
            fitted: None,
            cursor: None,
            tracking: None,
        }
    }
}

pub fn active(app: &SolveApp) -> bool {
    app.ui.tab == TAB
}

pub fn enter(app: &mut SolveApp) -> Result<(), String> {
    if active(app) {
        return Ok(());
    }
    if app.session.active_sketch.is_some() || app.tool.is_some() || app.dialog.is_some() || app.file_load.busy() {
        return Err("finish the current modelling operation before opening the 2D page".into());
    }
    if crate::render_workspace::active(app) {
        crate::render_workspace::enter(app, false)?;
    }
    crate::drawing_workspace::leave(app);
    app.draft2d.design_camera = Some((app.cam, app.ui.perspective));
    app.ui.perspective = false;
    app.ui.tab = TAB.into();
    app.draft2d.tool = None;
    app.draft2d.selection.clear();
    fit(app);
    Ok(())
}

pub fn leave(app: &mut SolveApp) {
    if !active(app) {
        return;
    }
    if let Some((camera, perspective)) = app.draft2d.design_camera.take() {
        app.cam = camera;
        app.ui.up_axis = camera.up;
        app.ui.perspective = perspective;
    }
    app.draft2d.tool = None;
    app.ui.tab = "MODEL".into();
    app.cancel_view_animation();
}

/// Frame everything on the page (an A3-sized area when it is empty).
pub fn fit(app: &mut SolveApp) {
    let (lo, hi) = app.session.doc.draft2d.extents().unwrap_or((Vec2::ZERO, Vec2::new(420.0, 297.0)));
    zoom_to(app, lo, hi);
    app.draft2d.fitted = app.viewport.rect.map(|r| r.size()).or(Some(vec2(1000.0, 700.0)));
}

/// Frame the box from `lo` to `hi`.
fn zoom_to(app: &mut SolveApp, lo: Vec2, hi: Vec2) {
    let (w, h) = ((hi.x - lo.x).abs().max(1e-3), (hi.y - lo.y).abs().max(1e-3));
    let rect = app.viewport.rect.map(|r| r.size()).unwrap_or(vec2(1000.0, 700.0));
    let aspect = f64::from(rect.x / rect.y.max(1.0));
    let need = (h * 0.5).max(w * 0.5 / aspect.max(0.1));
    app.cam = Camera {
        target: Vec3::new((lo.x + hi.x) / 2.0, (lo.y + hi.y) / 2.0, 0.0),
        yaw: 0.0,
        pitch: std::f64::consts::FRAC_PI_2,
        roll: 0.0,
        fov: 0.0,
        distance: need / 0.4 * 1.12,
        up: solidcraft_engine::render::UpAxis::Z,
    };
    app.cancel_view_animation();
}
/// Screen ⇄ page millimetres.
#[derive(Clone, Copy)]
struct Map {
    origin: Pos2,
    ax: f32,
    ay: f32,
    bx: f32,
    by: f32,
}

impl Map {
    fn to_screen(self, p: Vec2) -> Pos2 {
        let (x, y) = (p.x as f32, p.y as f32);
        self.origin + vec2(x * self.ax + y * self.bx, x * self.ay + y * self.by)
    }
    fn to_page(self, q: Pos2) -> Option<Vec2> {
        let d = q - self.origin;
        let det = self.ax * self.by - self.bx * self.ay;
        (det.abs() > 1e-12).then(|| Vec2::new(f64::from((d.x * self.by - self.bx * d.y) / det), f64::from((self.ax * d.y - self.ay * d.x) / det)))
    }
    fn px_per_mm(&self) -> f32 {
        self.ax.hypot(self.ay)
    }
}

fn map_of(app: &SolveApp, rect: Rect) -> Option<Map> {
    let cam = app.cam;
    let (w, h) = (f64::from(rect.width()), f64::from(rect.height().max(1.0)));
    let radius = cam.distance * 4.0 + 1e3;
    // The page is drawn around the camera's target, so large coordinates keep their precision.
    let t = cam.target;
    let at = |x: f64, y: f64| cam.to_screen(Vec3::new(t.x + x, t.y + y, 0.0), w, h, radius);
    let (o, ex, ey) = (at(0.0, 0.0)?, at(1.0, 0.0)?, at(0.0, 1.0)?);
    let (ax, ay, bx, by) = ((ex.0 - o.0) as f32, (ex.1 - o.1) as f32, (ey.0 - o.0) as f32, (ey.1 - o.1) as f32);
    let origin = rect.min + vec2(o.0 as f32, o.1 as f32) - vec2(ax * t.x as f32 + bx * t.y as f32, ay * t.x as f32 + by * t.y as f32);
    let m = Map { origin, ax, ay, bx, by };
    let px = m.px_per_mm();
    (px.is_finite() && px > 0.0).then_some(m)
}

/// An AutoCAD colour number as it shows on the dark canvas (7 is white here).
pub fn aci(n: u8) -> Color32 {
    match n {
        1 => Color32::from_rgb(255, 60, 60),
        2 => Color32::from_rgb(255, 235, 60),
        3 => Color32::from_rgb(60, 230, 80),
        4 => Color32::from_rgb(60, 230, 230),
        5 => Color32::from_rgb(80, 110, 255),
        6 => Color32::from_rgb(240, 70, 240),
        7 | 0 => Color32::from_rgb(235, 235, 235),
        8 => Color32::from_rgb(128, 128, 128),
        9 => Color32::from_rgb(192, 192, 192),
        250..=255 => Color32::from_gray(51 + (n - 250) * 40),
        _ => {
            // 10…249: 24 hues of ten shades each.
            let hue = f32::from((n - 10) / 10) / 24.0;
            let shade = (n - 10) % 10;
            let v = [1.0, 1.0, 0.8, 0.8, 0.6, 0.6, 0.5, 0.5, 0.3, 0.3][usize::from(shade)];
            let s = if shade.is_multiple_of(2) { 1.0 } else { 0.5 };
            let c = egui::ecolor::Hsva::new(hue, s, v, 1.0);
            Color32::from(c)
        }
    }
}

/// The colours offered in the layer list.
pub const COLOURS: [(u8, &str); 12] = [
    (7, "White"),
    (1, "Red"),
    (2, "Yellow"),
    (3, "Green"),
    (4, "Cyan"),
    (5, "Blue"),
    (6, "Magenta"),
    (8, "Grey"),
    (9, "Light grey"),
    (30, "Orange"),
    (150, "Sky blue"),
    (230, "Pink"),
];

const BACKGROUND: Color32 = Color32::from_rgb(33, 40, 48);

/// A point typed on the command line: `x,y`, `@dx,dy`, `@length<angle`, or a bare length along
/// the direction from the last point to the cursor.
pub fn parse_point(text: &str, last: Option<Vec2>, cursor: Option<Vec2>) -> Option<Vec2> {
    let t = text.trim().replace(' ', "");
    let num = |s: &str| s.parse::<f64>().ok().filter(|x| x.is_finite() && x.abs() < 1e9);
    if let Some(rel) = t.strip_prefix('@') {
        let base = last?;
        if let Some((l, a)) = rel.split_once('<') {
            return Some(base + Vec2::from_angle(num(a)?.to_radians()) * num(l)?);
        }
        let (x, y) = rel.split_once(',')?;
        return Some(base + Vec2::new(num(x)?, num(y)?));
    }
    if let Some((x, y)) = t.split_once(',') {
        return Some(Vec2::new(num(x)?, num(y)?));
    }
    if let Some((l, a)) = t.split_once('<') {
        return Some(last.unwrap_or(Vec2::ZERO) + Vec2::from_angle(num(a)?.to_radians()) * num(l)?);
    }
    let len = num(&t)?;
    let base = last?;
    let dir = (cursor? - base).normalized()?;
    Some(base + dir * len)
}

fn say(app: &mut SolveApp, line: impl Into<String>) {
    let log = &mut app.draft2d.log;
    log.push(line.into());
    if log.len() > 40 {
        log.remove(0);
    }
}

fn run(app: &mut SolveApp, id: &str, p: Value) -> Option<Value> {
    match app.run(id, p) {
        Ok(v) => Some(v),
        Err(e) => {
            say(app, format!("  {e}"));
            None
        }
    }
}

/// What the current tool asks for, AutoCAD style.
pub fn prompt(st: &State) -> String {
    let Some(t) = &st.tool else { return "Command:".into() };
    let n = t.pts.len();
    let s = match t.kind {
        _ if t.selecting => "Select objects (click, or drag a box), Enter when done:",
        ToolKind::Line if n == 0 => "Specify first point:",
        ToolKind::Line if n >= 3 => "Specify next point or [Close/Undo]:",
        ToolKind::Line => "Specify next point or [Undo]:",
        ToolKind::Polyline if n == 0 => "Specify start point:",
        ToolKind::Polyline => "Specify next point or [Close/Undo]:",
        ToolKind::Rectangle if n == 0 => "Specify first corner point:",
        ToolKind::Rectangle => "Specify other corner point or @width,height:",
        ToolKind::Polygon if n == 0 => "Specify center of polygon or [Sides] (type the number of sides):",
        ToolKind::Polygon => "Specify radius of circle (corners on it):",
        ToolKind::Circle if t.mode == "2P" && n == 0 => "Specify first end point of circle's diameter:",
        ToolKind::Circle if t.mode == "2P" => "Specify second end point of circle's diameter:",
        ToolKind::Circle if t.mode == "3P" => "Specify a point on the circle:",
        ToolKind::Circle if n == 0 => "Specify center point for circle or [3P/2P]:",
        ToolKind::Circle => "Specify radius of circle or [Diameter]:",
        ToolKind::Arc if n == 0 => "Specify start point of arc:",
        ToolKind::Arc if n == 1 => "Specify second point of arc:",
        ToolKind::Arc => "Specify end point of arc:",
        ToolKind::Text if t.typing => "Enter text:",
        ToolKind::Text => "Specify start point of text or [Height]:",
        ToolKind::Dim if n == 0 && t.picks.is_empty() => "Specify first extension line origin or click a circle or arc:",
        ToolKind::Dim if n == 1 && t.picks.is_empty() => "Specify second extension line origin:",
        ToolKind::Dim => "Specify dimension line location or [Aligned]:",
        ToolKind::Offset if t.picks.is_empty() => "Specify offset distance (type it) or select object to offset:",
        ToolKind::Offset => "Specify point on side to offset:",
        ToolKind::Trim => "Select object to trim (Enter to end):",
        ToolKind::Extend => "Select object to extend, near the end (Enter to end):",
        ToolKind::Fillet if t.picks.is_empty() => "Select first object or [Radius]:",
        ToolKind::Fillet => "Select second object:",
        ToolKind::Chamfer if t.picks.is_empty() => "Select first line or [Distance]:",
        ToolKind::Chamfer => "Select second line:",
        ToolKind::Move | ToolKind::Copy | ToolKind::Rotate | ToolKind::Scale if n == 0 => "Specify base point:",
        ToolKind::Move => "Specify second point or @dx,dy:",
        ToolKind::Copy => "Specify second point (Enter to end):",
        ToolKind::Rotate => "Specify rotation angle (degrees) or a point:",
        ToolKind::Scale => "Specify scale factor:",
        ToolKind::Mirror if n == 0 => "Specify first point of mirror line:",
        ToolKind::Mirror => "Specify second point of mirror line:",
        ToolKind::Erase | ToolKind::Explode | ToolKind::List => "Select objects:",
        ToolKind::Distance if n == 0 => "Specify first point:",
        ToolKind::Distance => "Specify second point:",
        ToolKind::Zoom if n == 0 => "Specify corner of window or [All/Extents] <Extents>:",
        ToolKind::Zoom => "Specify opposite corner:",
        ToolKind::Grip => "Specify stretch point (or type it):",
    };
    let extra = match t.kind {
        ToolKind::Offset => format!("  <{}>", trim_num(st.offset_distance)),
        ToolKind::Fillet => format!("  <radius {}>", trim_num(st.fillet_radius)),
        ToolKind::Chamfer => format!("  <distances {}, {}>", trim_num(st.chamfer.0), trim_num(st.chamfer.1)),
        ToolKind::Text => format!("  <height {}>", trim_num(st.text_height)),
        ToolKind::Polygon => format!("  <sides {}>", st.polygon_sides),
        _ => String::new(),
    };
    format!("{}  {s}{extra}", t.kind.name())
}

fn trim_num(v: f64) -> String {
    let s = format!("{v:.4}");
    let s = s.trim_end_matches('0').trim_end_matches('.').to_string();
    if s == "-0" { "0".into() } else { s }
}

/// Start a tool (from the ribbon, an alias or a repeat).
pub fn start(app: &mut SolveApp, kind: ToolKind) {
    let sel: Vec<String> = app.draft2d.selection.clone();
    app.draft2d.last = Some(kind);
    // Noun then verb: a command that works on a selection runs on the one there is.
    if !sel.is_empty() && matches!(kind, ToolKind::Erase | ToolKind::Explode | ToolKind::List) {
        app.draft2d.selection.clear();
        act_on(app, kind, sel);
        return;
    }
    if kind == ToolKind::Zoom {
        say(app, "ZOOM");
    }
    let mut t = Tool::new(kind);
    if kind.selects() {
        t.selecting = sel.is_empty();
        t.ids = sel;
    } else {
        app.draft2d.selection.clear();
    }
    app.draft2d.tool = Some(t);
    let p = prompt(&app.draft2d);
    say(app, p);
}

/// Erase, explode or list the objects.
fn act_on(app: &mut SolveApp, kind: ToolKind, ids: Vec<String>) {
    match kind {
        ToolKind::Erase => {
            if let Some(r) = run(app, "draft2d.delete", json!({"ids": ids})) {
                say(app, format!("ERASE  {} object(s) erased", r["removed"]));
            }
        }
        ToolKind::Explode => {
            if let Some(r) = run(app, "draft2d.explode", json!({"ids": ids})) {
                say(app, format!("EXPLODE  {} object(s) made", r["ids"].as_array().map_or(0, Vec::len)));
            }
        }
        _ => {
            let page = app.session.doc.draft2d.clone();
            let mut total = 0.0;
            for e in ids.iter().filter_map(|id| page.entity(id)) {
                let mut line = format!("  {}  layer {}  {}", e.id, e.layer, describe(&e.shape));
                if let Some((a, p)) = draft2d::area(&e.shape) {
                    line.push_str(&format!("  area {}  perimeter {}", trim_num(a), trim_num(p)));
                    total += a;
                }
                say(app, line);
            }
            if total > 0.0 {
                say(app, format!("  Total area {}", trim_num(total)));
            }
        }
    }
    app.draft2d.tool = None;
}

/// End the tool in progress (Enter, Space or a right-click).
fn finish(app: &mut SolveApp, close: bool) {
    let Some(t) = app.draft2d.tool.take() else { return };
    match t.kind {
        ToolKind::Polyline if t.pts.len() >= 2 => {
            let pts: Vec<[f64; 2]> = t.pts.iter().map(|p| [p.x, p.y]).collect();
            run(app, "draft2d.add", json!({"shape": {"kind": "polyline", "pts": pts, "closed": close && t.pts.len() > 2}}));
        }
        ToolKind::Zoom => fit(app),
        kind if kind.selects() && t.selecting && !t.ids.is_empty() => {
            if matches!(kind, ToolKind::Erase | ToolKind::Explode | ToolKind::List) {
                act_on(app, kind, t.ids);
                return;
            }
            // Selection done: go on to the points.
            app.draft2d.tool = Some(Tool { selecting: false, ..t });
        }
        _ => {}
    }
}

fn pt(v: Vec2) -> Value {
    json!([v.x, v.y])
}

/// A point given to the tool (a click or a typed point); `picked` is the object under it.
fn point(app: &mut SolveApp, p: Vec2, picked: Option<String>) {
    let Some(mut t) = app.draft2d.tool.clone() else {
        select_at(app, picked, false);
        return;
    };
    if t.selecting {
        if let Some(id) = picked
            && !t.ids.contains(&id)
        {
            t.ids.push(id);
        }
        app.draft2d.tool = Some(t);
        return;
    }
    let done = |app: &mut SolveApp| app.draft2d.tool = None;
    match t.kind {
        ToolKind::Line => {
            if let Some(a) = t.pts.last().copied()
                && let Some(r) = run(app, "draft2d.add", json!({"shape": {"kind": "line", "a": pt(a), "b": pt(p)}}))
            {
                t.ids.extend(r["ids"].as_array().into_iter().flatten().filter_map(|v| v.as_str().map(str::to_string)));
            }
            t.pts.push(p);
        }
        ToolKind::Polyline => t.pts.push(p),
        ToolKind::Rectangle => {
            if let Some(a) = t.pts.first().copied() {
                run(app, "draft2d.add", json!({"shape": {"kind": "rectangle", "p0": pt(a), "p1": pt(p)}}));
                return done(app);
            }
            t.pts.push(p);
        }
        ToolKind::Polygon => {
            if let Some(c) = t.pts.first().copied() {
                if let Some(s) = polygon(c, p, app.draft2d.polygon_sides) {
                    add_shape(app, &s);
                }
                return done(app);
            }
            t.pts.push(p);
        }
        ToolKind::Circle => {
            t.pts.push(p);
            let shape = match (t.mode.as_str(), t.pts.as_slice()) {
                ("2P", [a, b]) => Some(Shape::Circle { c: a.lerp(*b, 0.5), r: a.dist(*b) / 2.0 }),
                ("3P", [a, b, c]) => match draft2d::arc3(*a, *b, *c) {
                    Some(Shape::Arc { c, r, .. }) => Some(Shape::Circle { c, r }),
                    _ => None,
                },
                ("", [c, q]) => Some(Shape::Circle { c: *c, r: c.dist(*q) }),
                _ => None,
            };
            if let Some(s) = shape {
                add_shape(app, &s);
                return done(app);
            }
            if t.pts.len() >= 3 {
                return done(app);
            }
        }
        ToolKind::Arc => {
            t.pts.push(p);
            if let [a, m, b] = t.pts[..] {
                run(app, "draft2d.add", json!({"shape": {"kind": "arc3", "p0": pt(a), "p1": pt(m), "p2": pt(b)}}));
                return done(app);
            }
        }
        ToolKind::Text => {
            t.pts = vec![p];
            t.typing = true;
        }
        ToolKind::Dim => {
            // A circle or arc clicked first (not at a snap point): its diameter or radius.
            if t.pts.is_empty()
                && t.picks.is_empty()
                && app.draft2d.cursor.and_then(|c| c.1).is_none()
                && let Some(id) = picked.clone()
                && let Some(e) = app.session.doc.draft2d.entity(&id)
                && let Shape::Circle { c, r } | Shape::Arc { c, r, .. } = e.shape
            {
                let dim = if matches!(e.shape, Shape::Circle { .. }) { "diameter" } else { "radius" };
                t.picks.push((dim.into(), c));
                t.pts = vec![c + (p - c).normalized().unwrap_or(Vec2::X) * r];
                app.draft2d.tool = Some(t);
                return;
            }
            if let Some((dim, c)) = t.picks.first().cloned() {
                let r = t.pts.first().map_or(0.0, |on| c.dist(*on));
                let b = c + (p - c).normalized().unwrap_or(Vec2::X) * r;
                run(app, "draft2d.add", json!({"shape": {"kind": "dim", "dim": dim, "a": pt(c), "b": pt(b), "at": pt(p)}, "layer": dim_layer(app)}));
                return done(app);
            }
            t.pts.push(p);
            if let [a, b, at] = t.pts[..] {
                let dim = linear_kind(a, b, at, t.mode == "A");
                run(app, "draft2d.add", json!({"shape": {"kind": "dim", "dim": dim, "a": pt(a), "b": pt(b), "at": pt(at)}, "layer": dim_layer(app)}));
                return done(app);
            }
        }
        ToolKind::Offset => match (t.picks.first().cloned(), picked) {
            (None, Some(id)) => t.picks.push((id, p)),
            (Some((id, _)), _) => {
                run(app, "draft2d.offset", json!({"id": id, "distance": app.draft2d.offset_distance, "side": pt(p)}));
                t.picks.clear();
            }
            _ => {}
        },
        ToolKind::Trim => {
            if let Some(id) = picked {
                run(app, "draft2d.trim", json!({"id": id, "at": pt(p), "erase_alone": true}));
            }
        }
        ToolKind::Extend => {
            if let Some(id) = picked {
                run(app, "draft2d.extend", json!({"id": id, "at": pt(p)}));
            }
        }
        ToolKind::Fillet | ToolKind::Chamfer => {
            if let Some(id) = picked {
                match t.picks.first().cloned() {
                    Some((a, at_a)) if a != id => {
                        if t.kind == ToolKind::Fillet {
                            run(
                                app,
                                "draft2d.fillet",
                                json!({"a": a, "b": id, "at_a": pt(at_a), "at_b": pt(p), "radius": app.draft2d.fillet_radius}),
                            );
                        } else {
                            let (d1, d2) = app.draft2d.chamfer;
                            run(app, "draft2d.chamfer", json!({"a": a, "b": id, "at_a": pt(at_a), "at_b": pt(p), "distance": d1, "distance2": d2}));
                        }
                        return done(app);
                    }
                    Some(_) => {}
                    None => t.picks.push((id, p)),
                }
            }
        }
        ToolKind::Move | ToolKind::Copy => {
            if let Some(base) = t.pts.first().copied() {
                let copy = t.kind == ToolKind::Copy;
                run(app, "draft2d.transform", json!({"ids": t.ids, "move": pt(p - base), "copy": copy}));
                if !copy {
                    return done(app);
                }
            } else {
                t.pts.push(p);
            }
        }
        ToolKind::Rotate => {
            if let Some(base) = t.pts.first().copied() {
                let angle = (p - base).angle().to_degrees();
                run(app, "draft2d.transform", json!({"ids": t.ids, "rotate": {"center": pt(base), "angle": angle}}));
                return done(app);
            }
            t.pts.push(p);
        }
        ToolKind::Scale => {
            if let Some(base) = t.pts.first().copied() {
                let k = base.dist(p);
                if k > 1e-9 {
                    run(app, "draft2d.transform", json!({"ids": t.ids, "scale": {"base": pt(base), "factor": k}}));
                }
                return done(app);
            }
            t.pts.push(p);
        }
        ToolKind::Mirror => {
            if let Some(a) = t.pts.first().copied() {
                run(app, "draft2d.transform", json!({"ids": t.ids, "mirror": {"a": pt(a), "b": pt(p)}, "copy": true}));
                return done(app);
            }
            t.pts.push(p);
        }
        ToolKind::Erase | ToolKind::Explode | ToolKind::List => {
            if let Some(id) = picked
                && !t.ids.contains(&id)
            {
                t.ids.push(id);
            }
        }
        ToolKind::Distance => {
            if let Some(a) = t.pts.first().copied() {
                let d = p - a;
                say(
                    app,
                    format!(
                        "  Distance = {},  Angle = {}°,  Delta X = {},  Delta Y = {}",
                        trim_num(d.len()),
                        trim_num(d.y.atan2(d.x).to_degrees()),
                        trim_num(d.x),
                        trim_num(d.y)
                    ),
                );
                return done(app);
            }
            t.pts.push(p);
        }
        ToolKind::Zoom => {
            if let Some(a) = t.pts.first().copied() {
                zoom_to(app, a, p);
                return done(app);
            }
            t.pts.push(p);
        }
        ToolKind::Grip => {
            if let Some(id) = t.ids.first().cloned() {
                move_grip(app, &id, t.grip, p);
            }
            return done(app);
        }
    }
    app.draft2d.tool = Some(t);
}

/// Grip `grip` of entity `id` moved to `to`.
fn move_grip(app: &mut SolveApp, id: &str, grip: usize, to: Vec2) {
    let Some(e) = app.session.doc.draft2d.entity(id) else { return };
    match draft2d::move_grip(&e.shape, grip, to) {
        Some(s) => match serde_json::to_value(&s) {
            Ok(v) => drop(run(app, "draft2d.edit", json!({"id": id, "shape": v}))),
            Err(e) => say(app, format!("  {e}")),
        },
        None => say(app, "  That would leave the object with no size"),
    }
}

fn add_shape(app: &mut SolveApp, s: &Shape) {
    match serde_json::to_value(s) {
        Ok(v) => drop(run(app, "draft2d.add", json!({"shape": v}))),
        Err(e) => say(app, format!("  {e}")),
    }
}

/// A regular polygon around `c` with a corner at `corner`.
fn polygon(c: Vec2, corner: Vec2, sides: u32) -> Option<Shape> {
    let r = c.dist(corner);
    if r < 1e-9 || !(3..=1024).contains(&sides) {
        return None;
    }
    let a0 = (corner - c).angle();
    let pts = (0..sides).map(|i| c + Vec2::from_angle(a0 + std::f64::consts::TAU * f64::from(i) / f64::from(sides)) * r).collect();
    Some(Shape::Polyline { pts, closed: true })
}

fn dim_layer(app: &SolveApp) -> Value {
    if app.session.doc.draft2d.layer("DIM").is_some() { json!("DIM") } else { Value::Null }
}

/// Horizontal, vertical or aligned, from where the dimension line is put (as DIMLINEAR does).
fn linear_kind(a: Vec2, b: Vec2, at: Vec2, aligned: bool) -> &'static str {
    if aligned {
        return "aligned";
    }
    let (lo, hi) = (Vec2::new(a.x.min(b.x), a.y.min(b.y)), Vec2::new(a.x.max(b.x), a.y.max(b.y)));
    let outside_y = at.y > hi.y || at.y < lo.y;
    let outside_x = at.x > hi.x || at.x < lo.x;
    match (outside_x, outside_y) {
        (true, false) => "vertical",
        (false, true) => "horizontal",
        _ if (b.x - a.x).abs() >= (b.y - a.y).abs() => "horizontal",
        _ => "vertical",
    }
}

fn select_at(app: &mut SolveApp, picked: Option<String>, add: bool) {
    let sel = &mut app.draft2d.selection;
    match picked {
        Some(id) => match sel.iter().position(|x| *x == id) {
            Some(i) if add => drop(sel.remove(i)),
            Some(_) => {}
            None => sel.push(id),
        },
        None if !add => {}
        None => {}
    }
}

fn number(text: &str) -> Option<f64> {
    text.trim().parse::<f64>().ok().filter(|x| x.is_finite() && x.abs() < 1e9)
}

/// A line typed on the command line and Enter (or Space) pressed.
pub fn submit(app: &mut SolveApp, text: &str) {
    let text = text.trim().to_string();
    if !text.is_empty() {
        let h = &mut app.draft2d.history;
        if h.last() != Some(&text) {
            h.push(text.clone());
            if h.len() > 100 {
                h.remove(0);
            }
        }
    }
    app.draft2d.history_at = None;
    let last = app.draft2d.tool.as_ref().and_then(|t| t.pts.last().copied());
    let cursor = app.draft2d.cursor.map(|c| c.0);
    let upper = text.to_ascii_uppercase();
    let Some(t) = app.draft2d.tool.clone() else {
        if text.is_empty() {
            match app.draft2d.last {
                Some(k) => start(app, k),
                None => say(app, "Command:"),
            }
            return;
        }
        say(app, format!("Command: {text}"));
        match upper.as_str() {
            "U" | "UNDO" => drop(run(app, "edit.undo", json!({}))),
            "REDO" | "MREDO" => drop(run(app, "edit.redo", json!({}))),
            "LA" | "LAYER" => app.draft2d.panel_open = !app.draft2d.panel_open,
            "?" | "HELP" | "H" => say(app, HELP),
            "ORTHO" => app.draft2d.ortho = !app.draft2d.ortho,
            "OSNAP" | "OS" => app.draft2d.osnap = !app.draft2d.osnap,
            "AI_SELALL" | "ALL" => app.draft2d.selection = selectable(app),
            "CLOSE" | "QUIT" => leave(app),
            _ => match ToolKind::parse(&text) {
                Some(k) => start(app, k),
                None => say(app, format!("Unknown command \"{text}\".  Type HELP for the list.")),
            },
        }
        return;
    };
    say(app, format!("{}  {text}", t.kind.name()));
    if text.is_empty() {
        if t.kind == ToolKind::Text && t.typing {
            app.draft2d.tool = Some(Tool { pts: Vec::new(), typing: false, ..t });
        } else {
            finish(app, false);
        }
        let p = prompt(&app.draft2d);
        say(app, p);
        return;
    }
    let words: Vec<&str> = upper.split_whitespace().collect();
    let num = number(&text).filter(|x| *x >= 0.0);
    let mut keep = Some(t.clone());
    match (t.kind, words.as_slice()) {
        (ToolKind::Text, _) if t.typing => {
            if let Some(at) = t.pts.first().copied() {
                let layer = if app.session.doc.draft2d.layer("TEXT").is_some() { json!("TEXT") } else { Value::Null };
                run(
                    app,
                    "draft2d.add",
                    json!({"shape": {"kind": "text", "at": pt(at), "height": app.draft2d.text_height, "text": text}, "layer": layer}),
                );
            }
            keep = Some(Tool { pts: Vec::new(), typing: false, ..t });
        }
        (ToolKind::Text, ["H" | "HEIGHT", h]) | (ToolKind::Text, [h]) if number(h).is_some_and(|h| h > 0.0) => {
            app.draft2d.text_height = number(h).unwrap_or(3.5);
        }
        (ToolKind::Polyline, ["C" | "CLOSE"]) => {
            finish(app, true);
            keep = None;
        }
        (ToolKind::Polyline, ["U" | "UNDO"]) => {
            let mut t = t;
            t.pts.pop();
            keep = Some(t);
        }
        (ToolKind::Line, ["U" | "UNDO"]) => {
            // The last segment goes and the line goes on from the point before.
            let mut t = t;
            if t.pts.len() >= 2
                && let Some(id) = t.ids.pop()
            {
                run(app, "draft2d.delete", json!({"ids": [id]}));
            }
            t.pts.pop();
            keep = Some(t);
        }
        (ToolKind::Line, ["C" | "CLOSE"]) => {
            if let (Some(a), Some(b)) = (t.pts.first().copied(), t.pts.last().copied())
                && t.pts.len() >= 3
            {
                run(app, "draft2d.add", json!({"shape": {"kind": "line", "a": pt(b), "b": pt(a)}}));
            }
            keep = None;
        }
        (ToolKind::Circle, ["2P"]) if t.pts.is_empty() => keep = Some(Tool { mode: "2P".into(), ..t }),
        (ToolKind::Circle, ["3P"]) if t.pts.is_empty() => keep = Some(Tool { mode: "3P".into(), ..t }),
        (ToolKind::Circle, ["D" | "DIAMETER", d]) if t.pts.len() == 1 && t.mode.is_empty() => {
            if let (Some(c), Some(d)) = (t.pts.first().copied(), number(d)) {
                add_shape(app, &Shape::Circle { c, r: d / 2.0 });
            }
            keep = None;
        }
        (ToolKind::Circle, ["D" | "DIAMETER"]) if t.pts.len() == 1 => keep = Some(Tool { mode: "D".into(), ..t }),
        (ToolKind::Circle, _) if t.pts.len() == 1 && (t.mode.is_empty() || t.mode == "D") && num.is_some_and(|r| r > 0.0) => {
            if let (Some(c), Some(r)) = (t.pts.first().copied(), num) {
                add_shape(app, &Shape::Circle { c, r: if t.mode == "D" { r / 2.0 } else { r } });
            }
            keep = None;
        }
        (ToolKind::Polygon, _) if t.pts.is_empty() && num.is_some_and(|n| (3.0..=1024.0).contains(&n)) && !text.contains(',') => {
            app.draft2d.polygon_sides = num.map_or(6, |n| n.round() as u32);
        }
        (ToolKind::Polygon, _) if t.pts.len() == 1 && num.is_some_and(|r| r > 0.0) => {
            if let (Some(c), Some(r)) = (t.pts.first().copied(), num)
                && let Some(s) = polygon(c, c + Vec2::new(0.0, r), app.draft2d.polygon_sides)
            {
                add_shape(app, &s);
            }
            keep = None;
        }
        (ToolKind::Offset, _) if num.is_some_and(|d| d > 0.0) && t.picks.is_empty() => {
            app.draft2d.offset_distance = num.unwrap_or(app.draft2d.offset_distance);
        }
        (ToolKind::Fillet, ["R" | "RADIUS", r]) | (ToolKind::Fillet, [r]) if number(r).is_some_and(|r| r >= 0.0) => {
            app.draft2d.fillet_radius = number(r).unwrap_or(0.0);
        }
        (ToolKind::Chamfer, ["D" | "DISTANCE", a]) | (ToolKind::Chamfer, [a]) if number(a).is_some_and(|d| d >= 0.0) => {
            let d = number(a).unwrap_or(0.0);
            app.draft2d.chamfer = (d, d);
        }
        (ToolKind::Chamfer, ["D" | "DISTANCE", a, b]) | (ToolKind::Chamfer, [a, b]) if number(a).is_some() && number(b).is_some() => {
            app.draft2d.chamfer = (number(a).unwrap_or(0.0).max(0.0), number(b).unwrap_or(0.0).max(0.0));
        }
        (ToolKind::Rotate, _) if t.pts.len() == 1 && number(&text).is_some() => {
            if let (Some(base), Some(a)) = (t.pts.first().copied(), number(&text)) {
                run(app, "draft2d.transform", json!({"ids": t.ids, "rotate": {"center": pt(base), "angle": a}}));
            }
            keep = None;
        }
        (ToolKind::Scale, _) if t.pts.len() == 1 && num.is_some_and(|k| k > 0.0) => {
            if let (Some(base), Some(k)) = (t.pts.first().copied(), num) {
                run(app, "draft2d.transform", json!({"ids": t.ids, "scale": {"base": pt(base), "factor": k}}));
            }
            keep = None;
        }
        (ToolKind::Dim, ["A" | "ALIGNED"]) => keep = Some(Tool { mode: "A".into(), ..t }),
        (ToolKind::Zoom, ["E" | "EXTENTS" | "A" | "ALL"]) => {
            fit(app);
            keep = None;
        }
        (ToolKind::Zoom, ["W" | "WINDOW"]) => {}
        _ => {
            // A typed point; inside a selecting step, a typed point is not taken.
            match parse_point(&text, last, cursor).filter(|_| !t.selecting) {
                Some(p) => {
                    app.draft2d.tool = Some(t);
                    point(app, p, None);
                    let p = prompt(&app.draft2d);
                    say(app, p);
                    return;
                }
                None => say(app, "  Point or option not valid. Points: x,y   @dx,dy   @length<angle   or a length along the cursor."),
            }
        }
    }
    app.draft2d.tool = keep;
    let p = prompt(&app.draft2d);
    say(app, p);
}

/// Every object that can be edited.
fn selectable(app: &SolveApp) -> Vec<String> {
    let d = &app.session.doc.draft2d;
    d.entities.iter().filter(|e| d.editable(e)).map(|e| e.id.clone()).collect()
}

/// The point the cursor stands for: snapped to geometry, else held square (ortho) or on a polar
/// tracking angle (every 15°) when the direction from the last point is close to one.
fn cursor_point(app: &SolveApp, raw: Vec2, tol: f64) -> (Vec2, Option<SnapKind>, Option<f64>) {
    if app.draft2d.osnap
        && let Some((q, k)) = app.session.doc.draft2d.snaps(raw, tol).first().copied()
    {
        return (q, Some(k), None);
    }
    let last = app.draft2d.tool.as_ref().and_then(|t| if t.selecting || t.kind == ToolKind::Grip { None } else { t.pts.last().copied() });
    let last = last.or_else(|| app.draft2d.tool.as_ref().filter(|t| t.kind == ToolKind::Grip).and_then(|t| t.pts.first().copied()));
    let Some(b) = last else { return (raw, None, None) };
    let d = raw - b;
    if app.draft2d.ortho {
        return (if d.x.abs() >= d.y.abs() { Vec2::new(raw.x, b.y) } else { Vec2::new(b.x, raw.y) }, None, None);
    }
    if app.draft2d.polar && d.len() > tol {
        let ang = d.y.atan2(d.x).to_degrees();
        let near = (ang / 15.0).round() * 15.0;
        // Within about 3° (or the snap distance at the cursor) the cursor sits on the angle.
        if (ang - near).abs() < 3.0_f64.max((tol / d.len()).to_degrees()).min(4.0) {
            let u = Vec2::from_angle(near.to_radians());
            return (b + u * d.dot(u), None, Some(near));
        }
    }
    (raw, None, None)
}

/// The shapes the tool would make with the cursor at `c` (drawn as a preview).
fn preview(app: &SolveApp, c: Vec2) -> Vec<Shape> {
    let Some(t) = &app.draft2d.tool else { return Vec::new() };
    if t.selecting {
        return Vec::new();
    }
    let d = &app.session.doc.draft2d;
    let moved = |f: &dyn Fn(&Shape) -> Shape| -> Vec<Shape> { t.ids.iter().filter_map(|id| d.entity(id)).map(|e| f(&e.shape)).collect() };
    let rubber = |a: Vec2| Shape::Line { a, b: c };
    match (t.kind, t.pts.as_slice()) {
        (ToolKind::Line, [.., last]) => vec![rubber(*last)],
        (ToolKind::Polyline, [.., last]) => {
            let mut v: Vec<Shape> = t.pts.windows(2).map(|w| Shape::Line { a: w[0], b: w[1] }).collect();
            v.push(rubber(*last));
            v
        }
        (ToolKind::Rectangle, [a]) => vec![Shape::Polyline { pts: vec![*a, Vec2::new(c.x, a.y), c, Vec2::new(a.x, c.y)], closed: true }],
        (ToolKind::Polygon, [a]) => polygon(*a, c, app.draft2d.polygon_sides).into_iter().collect(),
        (ToolKind::Circle, [a]) if t.mode == "2P" => vec![Shape::Circle { c: a.lerp(c, 0.5), r: a.dist(c) / 2.0 }],
        (ToolKind::Circle, [a, b]) if t.mode == "3P" => match draft2d::arc3(*a, *b, c) {
            Some(Shape::Arc { c, r, .. }) => vec![Shape::Circle { c, r }],
            _ => Vec::new(),
        },
        (ToolKind::Circle, [a]) if a.dist(c) > 1e-9 && t.mode.is_empty() => vec![Shape::Circle { c: *a, r: a.dist(c) }, rubber(*a)],
        (ToolKind::Circle, [a]) if a.dist(c) > 1e-9 && t.mode == "D" => vec![Shape::Circle { c: *a, r: a.dist(c) / 2.0 }],
        (ToolKind::Arc, [a]) => vec![rubber(*a)],
        (ToolKind::Arc, [a, m]) => draft2d::arc3(*a, *m, c).into_iter().collect(),
        (ToolKind::Dim, [a, b]) if t.picks.is_empty() => {
            let dim = match linear_kind(*a, *b, c, t.mode == "A") {
                "vertical" => DimKind::Vertical,
                "aligned" => DimKind::Aligned,
                _ => DimKind::Horizontal,
            };
            vec![Shape::Dim { dim, a: *a, b: *b, at: c, text: String::new() }]
        }
        (ToolKind::Dim, [a]) if t.picks.is_empty() => vec![rubber(*a)],
        (ToolKind::Dim, [on]) => {
            let (kind, center) = t.picks.first().cloned().unwrap_or_default();
            let r = center.dist(*on);
            let b = center + (c - center).normalized().unwrap_or(Vec2::X) * r;
            vec![Shape::Dim { dim: if kind == "diameter" { DimKind::Diameter } else { DimKind::Radius }, a: center, b, at: c, text: String::new() }]
        }
        (ToolKind::Move | ToolKind::Copy, [base]) => {
            let by = c - *base;
            let mut v = moved(&|s| s.map(&|q| q + by, 0.0, false));
            v.push(rubber(*base));
            v
        }
        (ToolKind::Rotate, [base]) => {
            let a = (c - *base).angle();
            let (sn, cs) = a.sin_cos();
            let mut v = moved(&|s| {
                s.map(
                    &|q| {
                        let d = q - *base;
                        *base + Vec2::new(d.x * cs - d.y * sn, d.x * sn + d.y * cs)
                    },
                    a.to_degrees(),
                    false,
                )
            });
            v.push(rubber(*base));
            v
        }
        (ToolKind::Scale, [base]) => {
            let k = base.dist(c);
            if k < 1e-9 {
                return Vec::new();
            }
            let mut v = moved(&|s| s.scaled(*base, k));
            v.push(rubber(*base));
            v
        }
        (ToolKind::Mirror, [a]) => match (c - *a).normalized() {
            Some(u) => {
                let mut v = moved(&|s| {
                    s.map(
                        &|q| {
                            let d = q - *a;
                            *a + u * (2.0 * d.dot(u)) - d
                        },
                        0.0,
                        true,
                    )
                });
                v.push(rubber(*a));
                v
            }
            None => Vec::new(),
        },
        (ToolKind::Distance, [a]) => vec![rubber(*a)],
        (ToolKind::Zoom, [a]) => vec![Shape::Polyline { pts: vec![*a, Vec2::new(c.x, a.y), c, Vec2::new(a.x, c.y)], closed: true }],
        (ToolKind::Grip, [from]) => {
            let mut v: Vec<Shape> =
                t.ids.first().and_then(|id| d.entity(id)).and_then(|e| draft2d::move_grip(&e.shape, t.grip, c)).into_iter().collect();
            v.push(rubber(*from));
            v
        }
        (ToolKind::Offset, _) => match t.picks.first().and_then(|(id, _)| d.entity(id)) {
            Some(e) => draft2d::offset(&e.shape, app.draft2d.offset_distance, c).into_iter().collect(),
            None => Vec::new(),
        },
        _ => Vec::new(),
    }
}
/// AutoCAD's text codes as the signs they stand for: %%c diameter, %%d degree, %%p plus-minus.
pub fn symbols(text: &str) -> String {
    text.replace("%%c", "Ø").replace("%%C", "Ø").replace("%%d", "°").replace("%%D", "°").replace("%%p", "±").replace("%%P", "±")
}

/// Dashes for a linetype, in screen points (dash, gap, …); empty for a continuous line.
fn pattern(linetype: &str) -> &'static [f32] {
    match linetype {
        "dashed" => &[12.0, 6.0],
        "hidden" => &[6.0, 4.0],
        "center" => &[20.0, 4.0, 4.0, 4.0],
        _ => &[],
    }
}

fn stroke_path(painter: &egui::Painter, pts: &[Pos2], stroke: Stroke, dashes: &[f32]) {
    if dashes.is_empty() {
        if pts.len() == 2 {
            painter.line_segment([pts[0], pts[1]], stroke);
        } else if pts.len() > 2 {
            painter.add(egui::Shape::line(pts.to_vec(), stroke));
        }
        return;
    }
    let (mut k, mut left, mut on) = (0usize, dashes[0], true);
    for w in pts.windows(2) {
        let (mut a, b) = (w[0], w[1]);
        let mut len = a.distance(b);
        while len > 1e-3 {
            let step = left.min(len);
            let q = a + (b - a) * (step / len);
            if on {
                painter.line_segment([a, q], stroke);
            }
            a = q;
            len -= step;
            left -= step;
            if left <= 1e-3 {
                k = (k + 1) % dashes.len();
                left = dashes[k];
                on = !on;
            }
        }
    }
}

fn draw_shape(painter: &egui::Painter, m: &Map, s: &Shape, stroke: Stroke, dashes: &[f32]) {
    match s {
        Shape::Text { at, height, angle, text } => {
            let size = (*height as f32 * m.px_per_mm() * 1.35).clamp(1.0, 400.0);
            if size < 3.0 {
                return;
            }
            let galley = painter.layout_no_wrap(symbols(text), egui::FontId::proportional(size), stroke.color);
            let theta = -(*angle as f32).to_radians();
            let (sin, cos) = theta.sin_cos();
            let qy = galley.size().y * 0.8;
            // The baseline's left end at `at`: the galley's top-left is above it.
            let up = vec2(qy * sin, -qy * cos);
            painter.add(egui::epaint::TextShape::new(m.to_screen(*at) + up, galley, stroke.color).with_angle(theta));
        }
        Shape::Dim { text, .. } => {
            let Some(l) = draft2d::dim_layout(s) else { return };
            let thin = Stroke::new(stroke.width.min(1.0), stroke.color);
            for (a, b) in &l.lines {
                painter.line_segment([m.to_screen(*a), m.to_screen(*b)], thin);
            }
            let arrow = 3.0f64.max(f64::from(6.0 / m.px_per_mm()));
            for (tip, dir) in &l.arrows {
                let (b, n) = (*tip - *dir * arrow, dir.perp() * (arrow / 3.0));
                painter.add(egui::Shape::convex_polygon(vec![m.to_screen(*tip), m.to_screen(b + n), m.to_screen(b - n)], stroke.color, Stroke::NONE));
            }
            let value = symbols(&solidcraft_engine::cmd::draft2d::dim_text(s, text));
            let mut ang = l.text_dir.angle().to_degrees();
            if !(-90.0..=90.0).contains(&ang) {
                ang += 180.0;
            }
            let size = (3.5 * m.px_per_mm() * 1.35).clamp(9.0, 40.0);
            let galley = painter.layout_no_wrap(value, egui::FontId::proportional(size), stroke.color);
            let theta = -(ang as f32).to_radians();
            let (sin, cos) = theta.sin_cos();
            let (qx, qy) = (galley.size().x / 2.0, galley.size().y + 2.0);
            let turned = vec2(qx * cos - qy * sin, qx * sin + qy * cos);
            painter.add(egui::epaint::TextShape::new(m.to_screen(l.text_at) - turned, galley, stroke.color).with_angle(theta));
        }
        _ => {
            let pts: Vec<Pos2> = draft2d::sample(s).into_iter().map(|p| m.to_screen(p)).collect();
            stroke_path(painter, &pts, stroke, dashes);
        }
    }
}

fn draw_snap(painter: &egui::Painter, at: Pos2, k: SnapKind) {
    let s = Stroke::new(2.0, Color32::from_rgb(255, 200, 40));
    let r = 6.0;
    match k {
        SnapKind::End => drop(painter.rect_stroke(Rect::from_center_size(at, vec2(2.0 * r, 2.0 * r)), 0.0, s, egui::StrokeKind::Middle)),
        SnapKind::Mid => {
            painter.add(egui::Shape::closed_line(vec![at + vec2(0.0, -r), at + vec2(r, r * 0.8), at + vec2(-r, r * 0.8)], s));
        }
        SnapKind::Center => drop(painter.circle_stroke(at, r, s)),
        SnapKind::Quadrant => {
            painter.add(egui::Shape::closed_line(vec![at + vec2(0.0, -r), at + vec2(r, 0.0), at + vec2(0.0, r), at + vec2(-r, 0.0)], s));
        }
        SnapKind::Intersection => {
            painter.line_segment([at + vec2(-r, -r), at + vec2(r, r)], s);
            painter.line_segment([at + vec2(-r, r), at + vec2(r, -r)], s);
        }
    }
}

/// Space a grid line every step that leaves at least 12 points between lines.
fn grid_step(px_per_mm: f32) -> f64 {
    let mut step = 1.0;
    while (step as f32) * px_per_mm < 12.0 && step < 1e6 {
        step *= if format!("{step}").starts_with('1') { 5.0 } else { 2.0 };
    }
    step
}

/// The grip of a selected object under screen point `s`: (entity id, grip index, grip point).
fn grip_at(app: &SolveApp, m: &Map, s: Pos2) -> Option<(String, usize, Vec2)> {
    let d = &app.session.doc.draft2d;
    app.draft2d
        .selection
        .iter()
        .filter_map(|id| d.entity(id))
        .filter(|e| d.editable(e))
        .flat_map(|e| draft2d::grips(&e.shape).into_iter().enumerate().map(move |(i, g)| (e.id.clone(), i, g)))
        .map(|(id, i, g)| (m.to_screen(g).distance(s), id, i, g))
        .filter(|x| x.0 <= 7.0)
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, id, i, g)| (id, i, g))
}

/// The UCS icon in the lower left corner: X and Y arrows.
fn ucs_icon(painter: &egui::Painter, rect: Rect) {
    let o = rect.left_bottom() + vec2(28.0, -28.0);
    let s = Stroke::new(1.5, Color32::from_gray(200));
    painter.line_segment([o, o + vec2(36.0, 0.0)], Stroke::new(1.5, Color32::from_rgb(220, 80, 80)));
    painter.line_segment([o, o + vec2(0.0, -36.0)], Stroke::new(1.5, Color32::from_rgb(80, 200, 100)));
    painter.rect_stroke(Rect::from_min_size(o + vec2(0.0, -6.0), vec2(6.0, 6.0)), 0.0, s, egui::StrokeKind::Middle);
    painter.text(o + vec2(40.0, 0.0), egui::Align2::LEFT_CENTER, "X", egui::FontId::proportional(12.0), Color32::from_rgb(220, 80, 80));
    painter.text(o + vec2(0.0, -40.0), egui::Align2::CENTER_BOTTOM, "Y", egui::FontId::proportional(12.0), Color32::from_rgb(80, 200, 100));
}

pub fn show(app: &mut SolveApp, ui: &mut egui::Ui) {
    let full = ui.max_rect();
    let line_h = 22.0;
    let log_lines = 3.0;
    let rect = Rect::from_min_max(full.min, pos2(full.max.x, full.max.y - line_h * (log_lines + 1.0) - 6.0));
    app.viewport.rect = Some(rect);
    if app.draft2d.fitted.is_some_and(|s| (s.x - rect.width()).abs() > 2.0 || (s.y - rect.height()).abs() > 2.0) {
        fit(app);
    }
    crate::viewport::refresh_layout(app, ui.ctx().pixels_per_point());
    let response = ui.interact(rect, ui.id().with("draft2d_canvas"), Sense::click_and_drag());
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 0.0, BACKGROUND);
    crate::navigation::handle(app, ui, rect, &response, crate::navigation::NavCaps { orbit: false, pick: false });
    let Some(m) = map_of(app, rect) else { return };
    let px = m.px_per_mm();
    // Grid.
    let step = grid_step(px);
    if let (Some(lo), Some(hi)) = (m.to_page(rect.left_bottom()), m.to_page(rect.right_top())) {
        let grid = Stroke::new(1.0, Color32::from_rgb(40, 48, 58));
        let major = Stroke::new(1.0, Color32::from_rgb(50, 60, 72));
        let n0 = (lo.x / step).floor() as i64;
        let n1 = (hi.x / step).ceil() as i64;
        if n1 - n0 < 400 {
            for i in n0..=n1 {
                let x = i as f64 * step;
                painter.line_segment([m.to_screen(Vec2::new(x, lo.y)), m.to_screen(Vec2::new(x, hi.y))], if i % 5 == 0 { major } else { grid });
            }
        }
        let n0 = (lo.y / step).floor() as i64;
        let n1 = (hi.y / step).ceil() as i64;
        if n1 - n0 < 400 {
            for i in n0..=n1 {
                let y = i as f64 * step;
                painter.line_segment([m.to_screen(Vec2::new(lo.x, y)), m.to_screen(Vec2::new(hi.x, y))], if i % 5 == 0 { major } else { grid });
            }
        }
    }
    ucs_icon(&painter, rect);
    let page: Draft2d = app.session.doc.draft2d.clone();
    let hover = ui.input(|i| i.pointer.hover_pos()).filter(|p| rect.contains(*p) && !crate::shell::covered(app, *p));
    let raw = hover.and_then(|p| m.to_page(p));
    let tol = f64::from(10.0 / px);
    app.draft2d.tracking = None;
    app.draft2d.cursor = raw.map(|r| {
        let (q, k, track) = cursor_point(app, r, tol);
        app.draft2d.tracking = track;
        (q, k)
    });
    let hovered = raw.and_then(|r| page.pick(r, f64::from(5.0 / px))).map(|e| e.id.clone());
    let hot_grip = if app.draft2d.tool.is_none() { hover.and_then(|h| grip_at(app, &m, h)) } else { None };
    // Entities.
    let picked_ids: Vec<String> = app.draft2d.tool.as_ref().map(|t| t.ids.clone()).unwrap_or_default();
    let grip_tool = app.draft2d.tool.as_ref().is_some_and(|t| t.kind == ToolKind::Grip);
    for e in page.entities.iter().filter(|e| page.shown(e)) {
        let layer = page.layer(&e.layer);
        let mut color = aci(page.color_of(e));
        if layer.is_some_and(|l| l.locked) {
            color = color.gamma_multiply(0.55);
        }
        let selected = app.draft2d.selection.contains(&e.id) || (!grip_tool && picked_ids.contains(&e.id));
        let hot = hovered.as_deref() == Some(&e.id) && layer.is_none_or(|l| !l.locked);
        let stroke = Stroke::new(if hot { 2.4 } else { 1.2 }, if selected { Color32::from_rgb(90, 160, 255) } else { color });
        let dashes = if selected { &[6.0f32, 4.0][..] } else { pattern(layer.map_or("continuous", |l| l.linetype.as_str())) };
        draw_shape(&painter, &m, &e.shape, stroke, dashes);
    }
    // Grips of the selection (a hot grip is red, as in AutoCAD).
    if app.draft2d.tool.is_none() {
        for e in app.draft2d.selection.iter().filter_map(|id| page.entity(id)) {
            for (i, g) in draft2d::grips(&e.shape).into_iter().enumerate() {
                let hot = hot_grip.as_ref().is_some_and(|(id, k, _)| *id == e.id && *k == i);
                let r = Rect::from_center_size(m.to_screen(g), vec2(9.0, 9.0));
                painter.rect_filled(r, 0.0, if hot { Color32::from_rgb(235, 60, 60) } else { Color32::from_rgb(40, 110, 255) });
                painter.rect_stroke(r, 0.0, Stroke::new(1.0, Color32::from_gray(230)), egui::StrokeKind::Middle);
            }
        }
    }
    // CAM tool paths: rapids dashed red, cuts in the operation's colour.
    if app.draft2d.cam_show && !page.cam.is_empty() {
        let rev = app.session.revision;
        if app.draft2d.cam_paths.as_ref().is_none_or(|(r, _)| *r != rev) {
            let mut paths = Vec::new();
            for (i, op) in page.cam.iter().enumerate().filter(|(_, o)| o.enabled) {
                paths.extend(solidcraft_engine::doc::cam2d::preview(&page, op).into_iter().map(|(c, p)| (i, c, p)));
            }
            app.draft2d.cam_paths = Some((rev, paths));
        }
        const OP_COLOURS: [Color32; 4] =
            [Color32::from_rgb(80, 230, 120), Color32::from_rgb(250, 200, 60), Color32::from_rgb(90, 200, 255), Color32::from_rgb(255, 120, 200)];
        if let Some((_, paths)) = &app.draft2d.cam_paths {
            for (i, cut, pts) in paths {
                let scr: Vec<Pos2> = pts.iter().map(|p| m.to_screen(Vec2::new(p[0], p[1]))).collect();
                if *cut {
                    stroke_path(&painter, &scr, Stroke::new(1.6, OP_COLOURS[i % OP_COLOURS.len()]), &[]);
                } else {
                    stroke_path(&painter, &scr, Stroke::new(0.8, Color32::from_rgb(220, 70, 70)), &[4.0, 4.0]);
                }
            }
        }
    }
    // The tool's preview, and a dragged grip or selection.
    if let Some((c, _)) = app.draft2d.cursor {
        let ghost = Stroke::new(1.2, Color32::from_rgb(140, 200, 255));
        for s in preview(app, c) {
            draw_shape(&painter, &m, &s, ghost, &[]);
        }
        match app.draft2d.drag.clone() {
            Some(Drag::Grip(id, i)) => {
                if let Some(s) = page.entity(&id).and_then(|e| draft2d::move_grip(&e.shape, i, c)) {
                    draw_shape(&painter, &m, &s, ghost, &[]);
                }
            }
            Some(Drag::Selection(from)) => {
                let by = c - from;
                for e in app.draft2d.selection.iter().filter_map(|id| page.entity(id)) {
                    draw_shape(&painter, &m, &e.shape.map(&|q| q + by, 0.0, false), ghost, &[]);
                }
            }
            _ => {}
        }
    }
    // Polar tracking line.
    if let (Some(angle), Some(base)) = (app.draft2d.tracking, app.draft2d.tool.as_ref().and_then(|t| t.pts.last().copied())) {
        let far = base + Vec2::from_angle(angle.to_radians()) * f64::from(rect.width() / px) * 2.0;
        stroke_path(&painter, &[m.to_screen(base), m.to_screen(far)], Stroke::new(1.0, Color32::from_rgb(90, 200, 90)), &[3.0, 4.0]);
    }
    // Crosshair, pickbox, snap marker and the dynamic input near the cursor.
    if let (Some(h), Some((c, snap))) = (hover, app.draft2d.cursor) {
        let at = m.to_screen(c);
        let cross = Stroke::new(1.0, Color32::from_rgb(225, 225, 225));
        let size = 60.0;
        painter.line_segment([pos2(at.x - size, at.y), pos2(at.x + size, at.y)], cross);
        painter.line_segment([pos2(at.x, at.y - size), pos2(at.x, at.y + size)], cross);
        let picking = app.draft2d.tool.as_ref().is_none_or(|t| {
            t.selecting
                || matches!(t.kind, ToolKind::Trim | ToolKind::Extend | ToolKind::Fillet | ToolKind::Chamfer)
                || (t.kind == ToolKind::Offset && t.picks.is_empty())
        });
        if picking {
            painter.rect_stroke(Rect::from_center_size(at, vec2(9.0, 9.0)), 0.0, cross, egui::StrokeKind::Middle);
        }
        if let Some(k) = snap {
            draw_snap(&painter, at, k);
            let name = match k {
                SnapKind::End => "Endpoint",
                SnapKind::Mid => "Midpoint",
                SnapKind::Center => "Center",
                SnapKind::Quadrant => "Quadrant",
                SnapKind::Intersection => "Intersection",
            };
            painter.text(at + vec2(10.0, 10.0), egui::Align2::LEFT_TOP, name, egui::FontId::proportional(12.0), Color32::from_rgb(255, 200, 40));
        }
        let mut tip = format!("{}, {}", trim_num((c.x * 1000.0).round() / 1000.0), trim_num((c.y * 1000.0).round() / 1000.0));
        if let Some(b) = app.draft2d.tool.as_ref().filter(|t| !t.selecting).and_then(|t| t.pts.last().copied()) {
            let d = c - b;
            tip = format!(
                "{}   L {}  < {}°",
                tip,
                trim_num((d.len() * 1000.0).round() / 1000.0),
                trim_num((d.y.atan2(d.x).to_degrees() * 100.0).round() / 100.0)
            );
        }
        if !app.draft2d.input.is_empty() {
            tip = format!("{}   [{}]", tip, app.draft2d.input);
        }
        let galley = painter.layout_no_wrap(tip, egui::FontId::monospace(12.0), Color32::from_gray(235));
        let mut at_tip = h + vec2(18.0, -30.0);
        if at_tip.x + galley.size().x + 6.0 > rect.right() {
            at_tip.x = h.x - 18.0 - galley.size().x;
        }
        painter.rect_filled(
            Rect::from_min_size(at_tip - vec2(3.0, 2.0), galley.size() + vec2(6.0, 4.0)),
            2.0,
            Color32::from_rgba_unmultiplied(20, 24, 30, 220),
        );
        painter.galley(at_tip, galley, Color32::from_gray(235));
        ui.ctx().set_cursor_icon(egui::CursorIcon::None);
    }
    handle_pointer(app, ui, &response, &m, &painter, raw, hovered, hot_grip);
    command_line(app, ui, Rect::from_min_max(pos2(full.min.x, rect.max.y), full.max), line_h);
}

#[allow(clippy::too_many_arguments)]
fn handle_pointer(
    app: &mut SolveApp,
    ui: &egui::Ui,
    response: &egui::Response,
    m: &Map,
    painter: &egui::Painter,
    raw: Option<Vec2>,
    hovered: Option<String>,
    hot_grip: Option<(String, usize, Vec2)>,
) {
    let primary = egui::PointerButton::Primary;
    let page = app.session.doc.draft2d.clone();
    let shift = ui.input(|i| i.modifiers.shift);
    if response.drag_started_by(primary) {
        let start = ui.input(|i| i.pointer.press_origin()).and_then(|p| m.to_page(p)).or(raw);
        app.draft2d.drag = match (&app.draft2d.tool, &hot_grip, start) {
            (None, Some((id, i, _)), _) => Some(Drag::Grip(id.clone(), *i)),
            (None, None, Some(s)) if hovered.as_ref().is_some_and(|h| app.draft2d.selection.contains(h)) && !shift => Some(Drag::Selection(s)),
            (_, _, Some(s)) => Some(Drag::Box(s)),
            _ => None,
        };
    }
    if let (Some(Drag::Box(a)), Some(b)) = (&app.draft2d.drag, raw)
        && response.dragged_by(primary)
    {
        let crossing = b.x < a.x;
        let r = Rect::from_two_pos(m.to_screen(*a), m.to_screen(b));
        let fill = if crossing { Color32::from_rgba_unmultiplied(60, 200, 90, 40) } else { Color32::from_rgba_unmultiplied(60, 110, 255, 40) };
        painter.rect_filled(r, 0.0, fill);
        let edge = Stroke::new(1.0, if crossing { Color32::from_rgb(90, 220, 120) } else { Color32::from_rgb(110, 150, 255) });
        if crossing {
            stroke_path(painter, &[r.left_top(), r.right_top(), r.right_bottom(), r.left_bottom(), r.left_top()], edge, &[6.0, 4.0]);
        } else {
            painter.rect_stroke(r, 0.0, edge, egui::StrokeKind::Middle);
        }
    }
    if response.drag_stopped_by(primary) {
        let c = app.draft2d.cursor.map(|c| c.0).or(raw);
        let small = response.drag_delta().length() < 0.0
            || ui.input(|i| i.pointer.press_origin().zip(i.pointer.interact_pos()).is_some_and(|(a, b)| a.distance(b) < 5.0));
        match (app.draft2d.drag.take(), c) {
            (Some(Drag::Grip(id, i)), Some(c)) => move_grip(app, &id, i, c),
            (Some(Drag::Selection(from)), Some(c)) => {
                let ids = app.draft2d.selection.clone();
                run(app, "draft2d.transform", json!({"ids": ids, "move": pt(c - from)}));
            }
            (Some(Drag::Box(a)), Some(b)) if !small => {
                let drawing = app
                    .draft2d
                    .tool
                    .as_ref()
                    .is_some_and(|t| !t.selecting && !matches!(t.kind, ToolKind::Erase | ToolKind::Explode | ToolKind::List));
                if drawing {
                    // A press that moved while drawing is a click where it was let go.
                    point(app, b, hovered.clone());
                } else {
                    let crossing = b.x < a.x;
                    let (lo, hi) = (Vec2::new(a.x.min(b.x), a.y.min(b.y)), Vec2::new(a.x.max(b.x), a.y.max(b.y)));
                    let found = page.in_box(lo, hi, crossing);
                    let removing = shift && app.draft2d.tool.is_none();
                    let target = match app.draft2d.tool.as_mut() {
                        Some(t) => &mut t.ids,
                        None => &mut app.draft2d.selection,
                    };
                    for id in found {
                        if removing {
                            target.retain(|x| *x != id);
                        } else if !target.contains(&id) {
                            target.push(id);
                        }
                    }
                }
            }
            (Some(Drag::Box(_)), Some(b)) => click(app, b, raw, hovered.clone(), hot_grip.clone(), shift),
            _ => {}
        }
    } else if response.clicked_by(primary)
        && let Some((c, _)) = app.draft2d.cursor
    {
        click(app, c, raw, hovered.clone(), hot_grip.clone(), shift);
    }
    if response.clicked_by(egui::PointerButton::Secondary) {
        // A right-click is Enter (AutoCAD's default with no menu): it ends or repeats.
        let text = String::new();
        submit(app, &text);
    }
}

fn click(app: &mut SolveApp, c: Vec2, raw: Option<Vec2>, hovered: Option<String>, hot_grip: Option<(String, usize, Vec2)>, shift: bool) {
    match &app.draft2d.tool {
        None => {
            if let Some((id, i, g)) = hot_grip {
                // A grip clicked: it follows the cursor until the next click (or a typed point).
                let mut t = Tool::new(ToolKind::Grip);
                t.ids = vec![id];
                t.grip = i;
                t.pts = vec![g];
                app.draft2d.tool = Some(t);
                let p = prompt(&app.draft2d);
                say(app, format!("** STRETCH **  {p}"));
            } else {
                select_at(app, hovered, shift);
            }
        }
        Some(t) => {
            // Picking tools take the point where the object was clicked, not a snap.
            let at = if t.selecting
                || matches!(t.kind, ToolKind::Trim | ToolKind::Extend | ToolKind::Fillet | ToolKind::Chamfer)
                || (t.kind == ToolKind::Offset && t.picks.is_empty())
            {
                raw.unwrap_or(c)
            } else {
                c
            };
            point(app, at, hovered);
            if app.draft2d.tool.is_none() {
                say(app, "Command:");
            }
        }
    }
}

/// Feeds the keys of this frame to the command line in the order they were typed, so a pasted
/// or fast-typed "REC, Enter, 0,0, Enter, …" runs every line.
/// Space works as Enter, except while the words of a text are typed.
fn type_keys(app: &mut SolveApp, ui: &egui::Ui) {
    let events = ui.input(|i| i.events.clone());
    for e in events {
        let typing_text = app.draft2d.tool.as_ref().is_some_and(|t| t.kind == ToolKind::Text && t.typing);
        match e {
            egui::Event::Text(t) => {
                for ch in t.chars() {
                    if ch == ' ' && !typing_text {
                        continue; // the Space key event submits the line
                    }
                    if !ch.is_control() && app.draft2d.input.chars().count() < 500 {
                        app.draft2d.input.push(ch);
                    }
                }
            }
            egui::Event::Paste(t) => {
                for line in t.split_inclusive('\n') {
                    let done = line.ends_with('\n');
                    app.draft2d.input.push_str(line.trim_end_matches(['\r', '\n']));
                    if done {
                        let text = std::mem::take(&mut app.draft2d.input);
                        submit(app, &text);
                    }
                }
            }
            egui::Event::Key { key, pressed: true, modifiers, .. } if !modifiers.command => match key {
                egui::Key::Backspace => {
                    app.draft2d.input.pop();
                }
                egui::Key::Enter => {
                    let text = std::mem::take(&mut app.draft2d.input);
                    submit(app, &text);
                }
                egui::Key::Space if !typing_text => {
                    let text = std::mem::take(&mut app.draft2d.input);
                    submit(app, text.trim_end());
                }
                _ => {}
            },
            _ => {}
        }
    }
}

fn command_line(app: &mut SolveApp, ui: &mut egui::Ui, area: Rect, line_h: f32) {
    let painter = ui.painter_at(area);
    painter.rect_filled(area, 0.0, Color32::from_rgb(24, 29, 35));
    let font = egui::FontId::monospace(13.0);
    let shown: Vec<String> = app.draft2d.log.iter().rev().take(3).rev().cloned().collect();
    for (i, l) in shown.iter().enumerate() {
        painter.text(pos2(area.min.x + 8.0, area.min.y + 4.0 + line_h * i as f32), egui::Align2::LEFT_TOP, l, font.clone(), Color32::from_gray(170));
    }
    let on = |b: bool| if b { "ON " } else { "off" };
    let status = format!(
        "OSNAP {} F3   ORTHO {} F8   POLAR {} F10   {} selected",
        on(app.draft2d.osnap),
        on(app.draft2d.ortho),
        on(app.draft2d.polar),
        app.draft2d.selection.len()
    );
    painter.text(pos2(area.max.x - 8.0, area.min.y + 4.0), egui::Align2::RIGHT_TOP, status, egui::FontId::monospace(12.0), Color32::from_gray(150));
    let y = area.max.y - line_h - 4.0;
    let prompt_text = prompt(&app.draft2d);
    let galley_w = painter.layout_no_wrap(prompt_text.clone(), font.clone(), Color32::WHITE).size().x;
    painter.text(pos2(area.min.x + 8.0, y + 3.0), egui::Align2::LEFT_TOP, &prompt_text, font.clone(), Color32::WHITE);
    // The typed line is painted here, not in a text field: a one-line field gives the keys
    // away on Enter, and the lines that follow in the same burst of typing were lost.
    let x0 = (area.min.x + 16.0 + galley_w).min(area.max.x - 120.0);
    let input_galley = painter.layout_no_wrap(app.draft2d.input.clone(), font.clone(), Color32::from_rgb(255, 236, 150));
    let caret_x = x0 + input_galley.size().x + 1.0;
    painter.galley(pos2(x0, y + 3.0), input_galley, Color32::WHITE);
    let blink = (ui.input(|i| i.time) * 2.0) as i64 % 2 == 0;
    if blink {
        painter.line_segment([pos2(caret_x, y + 3.0), pos2(caret_x, y + line_h - 2.0)], egui::Stroke::new(1.5, Color32::WHITE));
    }
    ui.ctx().request_repaint_after(std::time::Duration::from_millis(500));
    // Typing anywhere on the page goes to the command line, unless another field has the keys.
    let other_focus = ui.ctx().memory(|mem| mem.focused()).is_some();
    if other_focus || app.dialog.is_some() {
        return;
    }
    type_keys(app, ui);
    let keys = ui.input(|i| {
        (
            i.key_pressed(egui::Key::Escape),
            [i.key_pressed(egui::Key::F3), i.key_pressed(egui::Key::F8), i.key_pressed(egui::Key::F10), i.key_pressed(egui::Key::F1)],
            i.key_pressed(egui::Key::Delete),
            (
                i.modifiers.command && i.key_pressed(egui::Key::Z),
                i.modifiers.command && i.key_pressed(egui::Key::Y),
                i.modifiers.command && i.key_pressed(egui::Key::A),
            ),
            (i.key_pressed(egui::Key::ArrowUp), i.key_pressed(egui::Key::ArrowDown)),
        )
    });
    let (esc, [f3, f8, f10, f1], del, (undo, redo, all), (up, down)) = keys;
    if f3 {
        app.draft2d.osnap = !app.draft2d.osnap;
        say(app, format!("<Osnap {}>", if app.draft2d.osnap { "on" } else { "off" }));
    }
    if f8 {
        app.draft2d.ortho = !app.draft2d.ortho;
        if app.draft2d.ortho {
            app.draft2d.polar = false;
        }
        say(app, format!("<Ortho {}>", if app.draft2d.ortho { "on" } else { "off" }));
    }
    if f10 {
        app.draft2d.polar = !app.draft2d.polar;
        if app.draft2d.polar {
            app.draft2d.ortho = false;
        }
        say(app, format!("<Polar {}>", if app.draft2d.polar { "on" } else { "off" }));
    }
    if f1 {
        say(app, HELP);
    }
    if esc {
        app.draft2d.input.clear();
        app.draft2d.drag = None;
        if app.draft2d.tool.take().is_some() {
            say(app, "*Cancel*");
        } else {
            app.draft2d.selection.clear();
        }
    }
    let empty = app.draft2d.input.is_empty();
    if del && empty && !app.draft2d.selection.is_empty() {
        start(app, ToolKind::Erase);
    }
    if undo && empty {
        run(app, "edit.undo", json!({}));
    }
    if redo && empty {
        run(app, "edit.redo", json!({}));
    }
    if all && app.draft2d.tool.is_none() {
        app.draft2d.input.clear();
        app.draft2d.selection = selectable(app);
    }
    // Up and down recall the lines typed before.
    if up || down {
        let n = app.draft2d.history.len();
        if n > 0 {
            let at = match (app.draft2d.history_at, up) {
                (None, true) => n - 1,
                (Some(i), true) => i.saturating_sub(1),
                (Some(i), false) => (i + 1).min(n - 1),
                (None, false) => n - 1,
            };
            app.draft2d.history_at = Some(at);
            app.draft2d.input = app.draft2d.history.get(at).cloned().unwrap_or_default();
        }
    }
}

pub fn panel(app: &mut SolveApp, ui: &mut egui::Ui) {
    if !app.draft2d.panel_open {
        return;
    }
    Container::new(ui.ctx(), Surface::Panel)
        .edge("sc_draft2d_layers", Edge::Right)
        .default_size(260.0)
        .size_range(220.0..=480.0)
        .resizable(true)
        .frame(Container::new(ui.ctx(), Surface::Panel).edge_frame(crate::theme::Tokens::get().panel).inner_margin(10))
        .show(ui, |ui| {
            crate::ui_kit::scope(ui, |ui| {
                egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| layers_ui(app, ui));
            });
        });
}

fn layers_ui(app: &mut SolveApp, ui: &mut egui::Ui) {
    ui.heading("Layers");
    let page = app.session.doc.draft2d.clone();
    let layers = if page.layers.is_empty() { Draft2d::new().layers } else { page.layers.clone() };
    let current = if page.layers.is_empty() { "0".to_string() } else { page.current.clone() };
    let mut change: Option<Value> = None;
    egui::Grid::new("draft2d_layers").num_columns(5).spacing([6.0, 4.0]).show(ui, |ui| {
        for h in ["Current", "Show", "Lock", "Colour", "Name and line"] {
            ui.small(h);
        }
        ui.end_row();
        for l in &layers {
            if ui.radio(l.name == current, "").on_hover_text("Current layer (new lines go on it)").clicked() {
                change = Some(json!({"name": l.name, "current": true}));
            }
            let mut visible = l.visible;
            if ui.checkbox(&mut visible, "").on_hover_text("Shown").changed() {
                change = Some(json!({"name": l.name, "visible": visible}));
            }
            let mut locked = l.locked;
            if ui.checkbox(&mut locked, "").on_hover_text("Locked (shown, cannot be changed)").changed() {
                change = Some(json!({"name": l.name, "locked": locked}));
            }
            let (r, painter) = ui.allocate_painter(vec2(14.0, 14.0), Sense::click());
            painter.rect_filled(r.rect, 2.0, aci(l.color));
            let r = r.on_hover_text("Colour");
            egui::Popup::menu(&r).show(|ui| {
                for (n, name) in COLOURS {
                    if ui.button(format!("{name} ({n})")).clicked() {
                        change = Some(json!({"name": l.name, "color": n}));
                    }
                }
            });
            ui.horizontal(|ui| {
                ui.label(&l.name);
                egui::ComboBox::from_id_salt(("draft2d_lt", &l.name)).selected_text(l.linetype.as_str()).width(90.0).show_ui(ui, |ui| {
                    for t in ["continuous", "dashed", "hidden", "center"] {
                        if ui.selectable_label(l.linetype == t, t).clicked() {
                            change = Some(json!({"name": l.name, "linetype": t}));
                        }
                    }
                });
            });
            ui.end_row();
        }
    });
    ui.horizontal(|ui| {
        let id = egui::Id::new("draft2d_new_layer");
        let mut name: String = ui.data(|d| d.get_temp(id)).unwrap_or_default();
        ui.add(egui::TextEdit::singleline(&mut name).hint_text("New layer name").desired_width(130.0));
        if ui.button("Add layer").clicked() && !name.trim().is_empty() {
            change = Some(json!({"name": name.trim(), "current": true}));
            name.clear();
        }
        ui.data_mut(|d| d.insert_temp(id, name));
    });
    if let Some(p) = change {
        run(app, "draft2d.layer", p);
    }
    ui.separator();
    let sel = app.draft2d.selection.clone();
    ui.label(format!("Selected: {}", sel.len()));
    if !sel.is_empty() {
        let mut to: Option<String> = None;
        ui.horizontal_wrapped(|ui| {
            ui.label("Move to layer:");
            for l in &layers {
                if ui.small_button(&l.name).clicked() {
                    to = Some(l.name.clone());
                }
            }
        });
        if let Some(l) = to {
            run(app, "draft2d.set", json!({"ids": sel, "layer": l}));
        }
        if let [one] = sel.as_slice()
            && let Some(e) = page.entity(one)
        {
            ui.label(describe(&e.shape));
        }
    }
    ui.separator();
    cam_ui(app, ui);
    ui.separator();
    ui.small("Typed points: x,y   @dx,dy   @length<angle   or a length along the cursor.");
    ui.small("Enter or Space repeats the last command; Esc cancels; F3 snaps, F8 ortho, F10 polar; HELP lists the commands.");
    ui.small("Click an object to select it; click a blue grip to stretch it, or drag the object to move it. Text codes: %%c Ø  %%d °  %%p ±");
}

fn describe(s: &Shape) -> String {
    match s {
        Shape::Line { a, b } => format!("Line, length {}, angle {}°", trim_num(a.dist(*b)), trim_num((*b - *a).angle().to_degrees())),
        Shape::Circle { c, r } => format!("Circle at {}, {}, diameter {}", trim_num(c.x), trim_num(c.y), trim_num(2.0 * r)),
        Shape::Arc { r, start, end, .. } => format!("Arc, radius {}, from {}° to {}°", trim_num(*r), trim_num(*start), trim_num(*end)),
        Shape::Polyline { pts, closed } => format!("Polyline, {} points{}", pts.len(), if *closed { ", closed" } else { "" }),
        Shape::Text { text, height, .. } => format!("Text \"{text}\", height {}", trim_num(*height)),
        Shape::Dim { .. } => format!("Dimension {}", trim_num(s.measured().unwrap_or(0.0))),
    }
}

/// One number of an operation: it is sent when typing ends or a drag stops (one undo step).
fn cam_number(
    app: &mut SolveApp,
    ui: &mut egui::Ui,
    index: usize,
    key: &str,
    label: &str,
    value: f64,
    range: std::ops::RangeInclusive<f64>,
    speed: f64,
) {
    let id = egui::Id::new(("cam_value", index, key));
    let mut v: f64 = ui.data(|d| d.get_temp(id)).unwrap_or(value);
    ui.label(label);
    let r = ui.add(egui::DragValue::new(&mut v).range(range).speed(speed).max_decimals(3));
    ui.end_row();
    if r.dragged() || r.has_focus() {
        ui.data_mut(|d| d.insert_temp(id, v));
    } else {
        ui.data_mut(|d| d.remove::<f64>(id));
    }
    if (r.drag_stopped() || r.lost_focus() || (r.changed() && !r.dragged() && !r.has_focus())) && (v - value).abs() > 1e-12 {
        run(app, "cam.edit", json!({"index": index, key: v}));
    }
}

/// The CAM part of the panel: the operations, their settings, and the program.
fn cam_ui(app: &mut SolveApp, ui: &mut egui::Ui) {
    use solidcraft_engine::doc::cam2d::{CamKind, Side};
    ui.horizontal(|ui| {
        ui.heading("CAM");
        let mut show = app.draft2d.cam_show;
        if ui.checkbox(&mut show, "Show paths").changed() {
            app.draft2d.cam_show = show;
        }
    });
    let ops = app.session.doc.draft2d.cam.clone();
    if ops.is_empty() {
        ui.small("Select shapes, then Profile, Pocket, Drill or Laser on the CAM part of the ribbon.");
        return;
    }
    let mut remove = None;
    for (i, op) in ops.iter().enumerate() {
        egui::CollapsingHeader::new(format!("{}. {}  (T{}  Ø{})", i + 1, op.name, op.tool, trim_num(op.diameter)))
            .id_salt(("cam_op", i))
            .default_open(i + 1 == ops.len())
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    let mut on = op.enabled;
                    if ui.checkbox(&mut on, "On").changed() {
                        run(app, "cam.edit", json!({"index": i, "enabled": on}));
                    }
                    if ui.small_button("Use selection").on_hover_text("The shapes selected now become this operation's shapes").clicked()
                        && !app.draft2d.selection.is_empty()
                    {
                        let ids = app.draft2d.selection.clone();
                        run(app, "cam.edit", json!({"index": i, "ids": ids}));
                    }
                    if ui.small_button("Remove").clicked() {
                        remove = Some(i);
                    }
                });
                ui.small(format!("{} shape(s)", op.ids.len()));
                if matches!(op.kind, CamKind::Profile | CamKind::Cut) {
                    ui.horizontal(|ui| {
                        for (side, label) in [(Side::Outside, "Outside"), (Side::Inside, "Inside"), (Side::On, "On line")] {
                            if ui.selectable_label(op.side == side, label).clicked() && op.side != side {
                                let v = match side {
                                    Side::Outside => "outside",
                                    Side::Inside => "inside",
                                    Side::On => "on",
                                };
                                run(app, "cam.edit", json!({"index": i, "side": v}));
                            }
                        }
                    });
                }
                egui::Grid::new(("cam_grid", i)).num_columns(2).spacing([8.0, 3.0]).show(ui, |ui| {
                    cam_number(app, ui, i, "tool", "Tool number T", f64::from(op.tool), 1.0..=999.0, 0.1);
                    let dia = if op.kind == CamKind::Cut { "Kerf width (mm)" } else { "Tool diameter (mm)" };
                    cam_number(app, ui, i, "diameter", dia, op.diameter, 0.0..=500.0, 0.05);
                    if op.kind != CamKind::Cut {
                        cam_number(app, ui, i, "depth", "Depth (mm)", op.depth, 0.01..=1000.0, 0.1);
                        cam_number(app, ui, i, "rpm", "Spindle S (rpm)", op.rpm, 0.0..=100_000.0, 10.0);
                    }
                    if matches!(op.kind, CamKind::Profile | CamKind::Pocket) {
                        cam_number(app, ui, i, "step_down", "Step down (mm)", op.step_down, 0.01..=1000.0, 0.1);
                        cam_number(app, ui, i, "stock", "Leave on walls (mm)", op.stock, 0.0..=50.0, 0.05);
                    }
                    if op.kind == CamKind::Pocket {
                        cam_number(app, ui, i, "stepover", "Stepover (× diameter)", op.stepover, 0.05..=1.0, 0.01);
                    }
                    cam_number(app, ui, i, "feed", "Feed F (mm/min)", op.feed, 1.0..=100_000.0, 10.0);
                    if matches!(op.kind, CamKind::Profile | CamKind::Pocket) {
                        cam_number(app, ui, i, "plunge", "Plunge feed (mm/min)", op.plunge, 0.0..=100_000.0, 10.0);
                    }
                    if op.kind == CamKind::Drill {
                        cam_number(app, ui, i, "peck", "Peck Q (0: G81)", op.peck, 0.0..=100.0, 0.1);
                        cam_number(app, ui, i, "retract", "R plane (mm)", op.retract, 0.0..=100.0, 0.1);
                    }
                    if op.kind == CamKind::Cut {
                        cam_number(app, ui, i, "pierce", "Pierce time (s)", op.pierce, 0.0..=60.0, 0.05);
                    } else {
                        cam_number(app, ui, i, "safe_z", "Safe height Z (mm)", op.safe_z, 0.1..=500.0, 0.5);
                    }
                });
                if op.kind != CamKind::Cut {
                    let mut cool = op.coolant;
                    if ui.checkbox(&mut cool, "Coolant M08").changed() {
                        run(app, "cam.edit", json!({"index": i, "coolant": cool}));
                    }
                }
            });
    }
    if let Some(i) = remove {
        run(app, "cam.remove", json!({"index": i}));
    }
    ui.horizontal(|ui| {
        if ui.button("Make G-code").clicked()
            && let Some(r) = run(app, "cam.gcode", json!({}))
        {
            app.draft2d.cam_code = r["gcode"].as_str().map(str::to_string);
            say(
                app,
                format!(
                    "CAM  cut {} mm, rapid {} mm, about {} min",
                    trim_num(r["cut_mm"].as_f64().unwrap_or(0.0).round()),
                    trim_num(r["rapid_mm"].as_f64().unwrap_or(0.0).round()),
                    trim_num((r["minutes"].as_f64().unwrap_or(0.0) * 10.0).round() / 10.0)
                ),
            );
            for n in r["notes"].as_array().into_iter().flatten().filter_map(Value::as_str) {
                say(app, format!("  {n}"));
            }
        }
        if ui.button("Save NC file").clicked() {
            ribbon(app, "draft2d.ribbon.cam_nc");
        }
    });
    if let Some(code) = app.draft2d.cam_code.clone() {
        egui::CollapsingHeader::new(format!("G-code ({} lines)", code.lines().count())).id_salt("cam_code").show(ui, |ui| {
            egui::ScrollArea::vertical().max_height(260.0).show(ui, |ui| {
                ui.add(egui::Label::new(egui::RichText::new(code.lines().take(2000).collect::<Vec<_>>().join("\n")).monospace().small()));
            });
        });
    }
    ui.small("Check the program in a simulator before cutting.");
}

/// A ribbon button of the 2D tab.
pub fn ribbon(app: &mut SolveApp, id: &str) {
    let name = id.trim_start_matches("draft2d.ribbon.");
    match name {
        "layers" => app.draft2d.panel_open = !app.draft2d.panel_open,
        "cam_profile" | "cam_pocket" | "cam_drill" | "cam_laser" | "cam_plasma" => {
            let kind = name.trim_start_matches("cam_");
            let ids = app.draft2d.selection.clone();
            if ids.is_empty() {
                say(app, "CAM  Select the shapes first (click them or drag a box), then press the button again.");
                return;
            }
            if let Some(r) = run(app, "cam.add", json!({"kind": kind, "ids": ids})) {
                app.draft2d.panel_open = true;
                app.draft2d.cam_show = true;
                app.draft2d.selection.clear();
                say(app, format!("CAM  operation {} added: set the tool and depths in the panel", r["index"].as_u64().map_or(0, |i| i + 1)));
            }
        }
        "cam_show" => app.draft2d.cam_show = !app.draft2d.cam_show,
        "cam_nc" => {
            let file = format!("{}.nc", app.session.doc.name);
            app.pick_save(&file, &["nc", "tap", "txt"], move |app, path| {
                let Some(path) = path else { return };
                if let Some(r) = run(app, "cam.export", json!({"path": path})) {
                    app.set_status(format!("Saved the NC program ({} lines) to {path}", r["lines"]), false);
                }
            });
        }
        "fit" => fit(app),
        "close" => leave(app),
        "export" => {
            let file = format!("{}-2d.dxf", app.session.doc.name);
            app.pick_save(&file, &["dxf"], move |app, path| {
                let Some(path) = path else { return };
                if let Some(r) = run(app, "draft2d.export_dxf", json!({"path": path})) {
                    app.set_status(format!("Exported the 2D page ({} entities) to {path}", r["entities"]), false);
                }
            });
        }
        "import" => {
            app.pick_open_for(&["dxf"], move |app, path| {
                let Some(path) = path else { return };
                if let Some(r) = run(app, "draft2d.import_dxf", json!({"path": path})) {
                    say(app, format!("Imported {} entities", r["ids"].as_array().map_or(0, Vec::len)));
                    fit(app);
                }
            });
        }
        "undo" => drop(run(app, "edit.undo", json!({}))),
        "ortho" => app.draft2d.ortho = !app.draft2d.ortho,
        other => match ToolKind::parse(other) {
            Some(k) => start(app, k),
            None => app.set_status(format!("unknown 2D button {other}"), true),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typed_points_follow_drafting_conventions() {
        let last = Some(Vec2::new(10.0, 10.0));
        assert_eq!(parse_point("20,5", last, None), Some(Vec2::new(20.0, 5.0)));
        assert_eq!(parse_point("@5,-2", last, None), Some(Vec2::new(15.0, 8.0)));
        let p = parse_point("@10<90", last, None).unwrap();
        assert!(p.dist(Vec2::new(10.0, 20.0)) < 1e-9);
        // A bare length goes along the cursor.
        let p = parse_point("30", last, Some(Vec2::new(10.0, 50.0))).unwrap();
        assert!(p.dist(Vec2::new(10.0, 40.0)) < 1e-9);
        assert_eq!(parse_point("abc", last, None), None);
        assert_eq!(ToolKind::parse("rec"), Some(ToolKind::Rectangle));
        assert_eq!(ToolKind::parse("tr"), Some(ToolKind::Trim));
    }

    fn app() -> SolveApp {
        let mut app = SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
        enter(&mut app).unwrap();
        app
    }

    fn lines(app: &mut SolveApp, list: &[&str]) {
        for l in list {
            submit(app, l);
        }
    }

    #[test]
    fn line_undo_and_close_work_like_autocad() {
        let mut app = app();
        lines(&mut app, &["L", "0,0", "@100,0", "@0,50", "U", "@0,40", "@-100,0", "C"]);
        let d = &app.session.doc.draft2d;
        assert_eq!(d.entities.len(), 4, "U took the 50 back, C closed: {:?}", app.draft2d.log);
        assert!(app.draft2d.tool.is_none());
        // Enter on an empty line repeats LINE; a bare number goes along the cursor.
        lines(&mut app, &[""]);
        assert_eq!(app.draft2d.tool.as_ref().map(|t| t.kind), Some(ToolKind::Line));
        lines(&mut app, &["200,0"]);
        app.draft2d.cursor = Some((Vec2::new(200.0, 10.0), None));
        lines(&mut app, &["30", ""]);
        let last = app.session.doc.draft2d.entities.last().unwrap().shape.clone();
        assert_eq!(last, Shape::Line { a: Vec2::new(200.0, 0.0), b: Vec2::new(200.0, 30.0) });
    }

    #[test]
    fn grips_and_noun_verb_editing() {
        let mut app = app();
        lines(&mut app, &["L", "0,0", "100,0", ""]);
        let id = app.session.doc.draft2d.entities[0].id.clone();
        // Select it, click its end grip, type where it goes.
        app.draft2d.selection = vec![id.clone()];
        click(&mut app, Vec2::new(100.0, 0.0), None, None, Some((id.clone(), 2, Vec2::new(100.0, 0.0))), false);
        assert_eq!(app.draft2d.tool.as_ref().map(|t| t.kind), Some(ToolKind::Grip));
        lines(&mut app, &["@0,20"]);
        assert_eq!(app.session.doc.draft2d.entity(&id).unwrap().shape, Shape::Line { a: Vec2::ZERO, b: Vec2::new(100.0, 20.0) });
        // Select, then MOVE: base point and a typed displacement.
        app.draft2d.selection = vec![id.clone()];
        lines(&mut app, &["M", "0,0", "@10,5"]);
        assert_eq!(app.session.doc.draft2d.entity(&id).unwrap().shape, Shape::Line { a: Vec2::new(10.0, 5.0), b: Vec2::new(110.0, 25.0) });
        // Circle 2P, polygon by sides, chamfer, explode, distance.
        lines(&mut app, &["C", "2P", "0,100", "20,100"]);
        assert!(matches!(app.session.doc.draft2d.entities.last().unwrap().shape, Shape::Circle { r, .. } if (r - 10.0).abs() < 1e-9));
        lines(&mut app, &["POL", "5", "0,200", "10"]);
        assert!(matches!(&app.session.doc.draft2d.entities.last().unwrap().shape, Shape::Polyline { pts, closed: true } if pts.len() == 5));
        let poly = app.session.doc.draft2d.entities.last().unwrap().id.clone();
        app.draft2d.selection = vec![poly];
        lines(&mut app, &["X"]);
        assert!(app.session.doc.draft2d.entities.iter().filter(|e| matches!(e.shape, Shape::Line { .. })).count() >= 6);
        lines(&mut app, &["DI", "0,0", "3,4"]);
        assert!(app.draft2d.log.iter().any(|l| l.contains("Distance = 5")), "{:?}", app.draft2d.log);
        lines(&mut app, &["HELP"]);
        assert!(app.draft2d.log.iter().any(|l| l.contains("TR trim")));
        assert_eq!(symbols("%%c20 %%p0.1 45%%d"), "Ø20 ±0.1 45°");
    }

    #[test]
    fn cam_buttons_take_the_selection_and_make_a_program() {
        let mut app = app();
        lines(&mut app, &["REC", "0,0", "@100,60", "C", "50,30", "8"]);
        ribbon(&mut app, "draft2d.ribbon.cam_profile");
        assert!(app.session.doc.draft2d.cam.is_empty(), "nothing selected: nothing added");
        app.draft2d.selection = app.session.doc.draft2d.entities.iter().map(|e| e.id.clone()).collect();
        ribbon(&mut app, "draft2d.ribbon.cam_profile");
        assert_eq!(app.session.doc.draft2d.cam.len(), 1);
        let circle = app.session.doc.draft2d.entities[1].id.clone();
        app.draft2d.selection = vec![circle];
        ribbon(&mut app, "draft2d.ribbon.cam_drill");
        let g = app.run("cam.gcode", json!({})).unwrap();
        let code = g["gcode"].as_str().unwrap();
        assert!(code.contains("T01 M06") && code.contains("T02 M06") && code.contains("G81"), "{code}");
    }

    #[test]
    fn keys_typed_in_one_frame_run_every_line() {
        // Typing "REC⏎0,0⏎@100,50⏎C⏎200,0⏎25⏎" fast (or pasting it) arrives in one frame.
        let mut app = SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
        enter(&mut app).unwrap();
        let ctx = egui::Context::default();
        let key = |key| egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE };
        let mut events = Vec::new();
        for line in ["REC", "0,0", "@100,50", "C", "200,0"] {
            events.push(egui::Event::Text(line.into()));
            events.push(key(egui::Key::Enter));
        }
        // A mistyped digit fixed with Backspace, then Space as Enter.
        events.push(egui::Event::Text("29".into()));
        events.push(key(egui::Key::Backspace));
        events.push(egui::Event::Text("5".into()));
        events.push(egui::Event::Text(" ".into()));
        events.push(key(egui::Key::Space));
        let input = egui::RawInput { events, ..Default::default() };
        ctx.run_ui(input, |ui| type_keys(&mut app, ui)).textures_delta.clear();
        assert_eq!(app.session.doc.draft2d.entities.len(), 2, "{:?}", app.draft2d.log);
        let has_r25 = app.session.doc.draft2d.entities.iter().any(|e| matches!(e.shape, Shape::Circle { r, .. } if (r - 25.0).abs() < 1e-9));
        assert!(has_r25, "{:?}", app.draft2d.log);
        // A pasted block of lines runs too.
        let input = egui::RawInput { events: vec![egui::Event::Paste("L\n0,0\n10,10\n\n".into())], ..Default::default() };
        ctx.run_ui(input, |ui| type_keys(&mut app, ui)).textures_delta.clear();
        assert_eq!(app.session.doc.draft2d.entities.len(), 3, "{:?}", app.draft2d.log);
    }

    #[test]
    fn the_command_line_draws_a_rectangle_and_trims_through_it() {
        let mut app = SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
        enter(&mut app).unwrap();
        assert!(active(&app));
        for line in ["REC", "0,0", "@100,50", "L", "50,-20", "50,80", ""] {
            submit(&mut app, line);
        }
        assert_eq!(app.session.doc.draft2d.entities.len(), 2, "{:?}", app.draft2d.log);
        submit(&mut app, "TR");
        let line = app.session.doc.draft2d.entities.iter().find(|e| matches!(e.shape, Shape::Line { .. })).unwrap().id.clone();
        point(&mut app, Vec2::new(50.0, 70.0), Some(line.clone()));
        let Shape::Line { a, b } = app.session.doc.draft2d.entity(&line).unwrap().shape else { panic!() };
        assert!(a.y.max(b.y) <= 50.0 + 1e-9, "trimmed at the rectangle");
        submit(&mut app, "");
        // Circle by typed radius, then undo removes it.
        for line in ["C", "200,0", "25"] {
            submit(&mut app, line);
        }
        assert_eq!(app.session.doc.draft2d.entities.len(), 3);
        submit(&mut app, "U");
        assert_eq!(app.session.doc.draft2d.entities.len(), 2);
        leave(&mut app);
        assert!(!active(&app));
    }
}
