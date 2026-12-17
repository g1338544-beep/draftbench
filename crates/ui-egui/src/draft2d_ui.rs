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
/// Manufacture: the same page with the CAM ribbon and side panel.
pub const CAM_TAB: &str = "CAM";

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
    /// MEASUREGEOM: distance, radius, angle or area (`mode` "", "R", "A", "AR").
    Measure,
    /// ID: a point's coordinates.
    Id,
    /// BREAK: pick the object (the first point), then the second point (@ for the same).
    Break,
    /// JOIN: select, Enter.
    Join,
    /// LENGTHEN: click near ends (DElta or Total, a number sets it).
    Lengthen,
    /// STRETCH: a crossing box (two corners), then base and second point.
    Stretch,
    /// MATCHPROP: the source, then the objects to take its layer and colour.
    MatchProp,
    /// PEDIT: a polyline (or line), then Close, Open or Join.
    Pedit,
    /// DIMBASELINE (`mode` "B") or DIMCONTINUE ("C"): more dimensions from the last one.
    DimChain,
    /// DIMORDINATE: a point, then where the leader ends (X or Y by its direction).
    DimOrdinate,
    /// MLEADER: the arrow's point, the landing, then the text.
    Leader,
    /// CENTERMARK: click circles and arcs.
    CenterMark,
    /// ELLIPSE: the centre, an end of one axis, then the other axis' half length.
    Ellipse,
    /// SPLINE: the fit points, Enter ends (C closes).
    Spline,
    /// XLINE: a point, then points it runs through (both ways, very long); RAY: one way.
    Xline,
    Ray,
    /// BLOCK: select, Enter, the base point, then the name.
    Block,
    /// INSERT: the block's name, then click where each goes (S scale, R rotation).
    Insert,
    /// PLOT: options one at a time (paper, P, a scale, COLOR), Enter plots.
    Plot,
    /// DIMSTYLE: T, A, D or B then its value, Enter ends.
    DimStyle,
    /// FROM3D: the side to look from (Enter: the top).
    From3d,
    List,
    Zoom,
    Hatch,
    Array,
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
            ToolKind::Measure => "MEASUREGEOM",
            ToolKind::Id => "ID",
            ToolKind::Break => "BREAK",
            ToolKind::Join => "JOIN",
            ToolKind::Lengthen => "LENGTHEN",
            ToolKind::Stretch => "STRETCH",
            ToolKind::MatchProp => "MATCHPROP",
            ToolKind::Pedit => "PEDIT",
            ToolKind::DimChain => "DIMCHAIN",
            ToolKind::DimOrdinate => "DIMORDINATE",
            ToolKind::Leader => "MLEADER",
            ToolKind::CenterMark => "CENTERMARK",
            ToolKind::Ellipse => "ELLIPSE",
            ToolKind::Spline => "SPLINE",
            ToolKind::Xline => "XLINE",
            ToolKind::Ray => "RAY",
            ToolKind::Block => "BLOCK",
            ToolKind::Insert => "INSERT",
            ToolKind::Plot => "PLOT",
            ToolKind::DimStyle => "DIMSTYLE",
            ToolKind::From3d => "FROM3D",
            ToolKind::List => "LIST",
            ToolKind::Zoom => "ZOOM",
            ToolKind::Hatch => "HATCH",
            ToolKind::Array => "ARRAY",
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
                | ToolKind::Array
                | ToolKind::Join
                | ToolKind::Block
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
            "DI" | "DIST" | "DISTANCE" => ToolKind::Distance,
            "MEA" | "MEASUREGEOM" | "MEASURE" => ToolKind::Measure,
            "ID" => ToolKind::Id,
            "BR" | "BREAK" => ToolKind::Break,
            "J" | "JOIN" => ToolKind::Join,
            "LEN" | "LENGTHEN" => ToolKind::Lengthen,
            "S" | "STRETCH" => ToolKind::Stretch,
            "MA" | "MATCHPROP" | "PAINTER" => ToolKind::MatchProp,
            "PE" | "PEDIT" => ToolKind::Pedit,
            "DBA" | "DIMBASELINE" | "DCO" | "DIMCONTINUE" => ToolKind::DimChain,
            "DOR" | "DIMORDINATE" => ToolKind::DimOrdinate,
            "MLD" | "MLEADER" | "LE" | "LEADER" | "QLEADER" => ToolKind::Leader,
            "CM" | "CENTERMARK" | "DCE" | "DIMCENTER" => ToolKind::CenterMark,
            "EL" | "ELLIPSE" => ToolKind::Ellipse,
            "SPL" | "SPLINE" => ToolKind::Spline,
            "XL" | "XLINE" => ToolKind::Xline,
            "RAY" => ToolKind::Ray,
            "B" | "BLOCK" | "BMAKE" => ToolKind::Block,
            "I" | "INSERT" | "DDINSERT" => ToolKind::Insert,
            "LI" | "LIST" | "AA" | "AREA" => ToolKind::List,
            "Z" | "ZOOM" => ToolKind::Zoom,
            "H" | "BH" | "HATCH" | "BHATCH" => ToolKind::Hatch,
            "AR" | "ARRAY" | "ARRAYRECT" | "ARRAYPOLAR" => ToolKind::Array,
            _ => return None,
        })
    }
}

/// Every alias, for HELP.
pub const HELP: &str = "L line  PL polyline  REC rectangle  POL polygon  C circle  A arc  T text  DIM dimension  H hatch  O offset  TR trim  EX extend  F fillet  CHA chamfer  M move  CO copy  RO rotate  MI mirror  SC scale  AR array  X explode  E erase  DI distance  MEA measure (D/R/A/AR)  ID point  QM quick measure  LI list/area  Z zoom  U undo  LA layers  F3 snaps  F8 ortho  F10 polar  END MID CEN INT QUA PER TAN NEA one snap";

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
    /// A snap typed for the next point only (END, MID, CEN, INT, QUA, PER, TAN, NEA).
    pub snap_once: Option<SnapKind>,
    /// Quick measure: the size of the object under the cursor shown beside it (QM).
    pub quick: bool,
    /// Where the side panel was last drawn (zooming keeps clear of it).
    pub panel_rect: Option<Rect>,
    pub polar: bool,
    pub panel_open: bool,
    /// Tool paths of the CAM operations drawn on the page.
    pub cam_show: bool,
    pub local_depth:f64,
    pub finish_spacing:f64,
    pub local_only:bool,
    pub local_spiral:bool,
    /// The paths last worked out, and the design revision they belong to.
    cam_paths: Option<(u64, Vec<(usize, bool, Vec<[f64; 3]>)>)>,
    /// The G-code last made (shown in the panel).
    cam_code: Option<String>,
    /// What Auto CAM makes the program for.
    pub cam_machine: solidcraft_engine::doc::cam2d::Machine,
    pub cam_material: solidcraft_engine::doc::cam2d::Material,
    pub cam_thickness: f64,
    /// The lathe's bar diameter (0: worked out from the part).
    pub cam_bar: f64,
    /// Auto CAM's steps on a mill: facing (mm off, 0: none), semi-finishing (else only for
    /// steel and stainless), spot drilling, tapping, chamfer (mm, 0: none).
    pub cam_face: f64,
    pub cam_semi: bool,
    pub cam_spot: bool,
    pub cam_tap: bool,
    pub cam_chamfer: f64,
    /// The check before cutting, last run: (operation, stop or only a warning, what).
    pub cam_checks: Vec<(Option<usize>, bool, String)>,
    /// The stock's size and the setups, as the last program worked them out.
    pub cam_setup: Vec<String>,
    /// How the simulation holds the stock on a mill.
    pub cam_hold: crate::draft2d_sim::Hold,
    /// Strap clamps put by hand (side, place along it, angle); None: put clear of the moves.
    pub cam_clamps: Option<Vec<solidcraft_engine::doc::cam_sim::ClampSpec>>,
    /// The program's zero point being typed or dragged (sent when let go).
    pub cam_zero_buf: Option<[f64; 3]>,
    /// The library tool open for changes, and the kind and size of the next one added.
    pub cam_tool_sel: Option<u32>,
    pub cam_new_kind: solidcraft_engine::doc::cam_tools::ToolType,
    pub cam_new_dia: f64,
    /// Open the tool library on the next frame (to show a tool).
    pub cam_lib_open: bool,
    /// Open the G-code in the panel on the next frame (the ribbon's G-code button).
    pub cam_code_open: bool,
    /// The language the setup sheet is written in.
    pub cam_sheet_lang: crate::cam_sheet::SheetLang,
    /// The simulation of the program, while it runs.
    pub sim: Option<crate::draft2d_sim::SimState>,
    pub design_camera: Option<(Camera, bool)>,
    drag: Option<Drag>,
    pub offset_distance: f64,
    /// LENGTHEN: the amount, and whether it is the total length (else a change).
    pub lengthen: (f64, bool),
    /// INSERT: the scale and rotation of the next blocks placed.
    pub insert: (f64, f64),
    pub fillet_radius: f64,
    pub chamfer: (f64, f64),
    pub polygon_sides: u32,
    pub text_height: f64,
    /// Hatch pattern, scale and angle.
    pub hatch: (String, f64, f64),
    pub array: ArraySet,
    /// The last command, which Enter on an empty line repeats.
    last: Option<ToolKind>,
    /// The canvas size the view was last fitted to.
    fitted: Option<egui::Vec2>,
    /// The point under the cursor (snapped) and the snap that found it.
    cursor: Option<(Vec2, Option<SnapKind>)>,
    /// The polar tracking angle the cursor was held to (degrees).
    tracking: Option<f64>,
}

/// The numbers of the last array.
#[derive(Clone, Debug)]
pub struct ArraySet {
    pub rows: u32,
    pub cols: u32,
    pub dy: f64,
    pub dx: f64,
    pub count: u32,
    pub fill: f64,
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
            panel_rect: None,
            quick: false,
            snap_once: None,
            osnap: true,
            polar: true,
            panel_open: true,
            cam_show: true,
            local_depth:0.,finish_spacing:0.30,local_only:true,local_spiral:false,
            cam_paths: None,
            cam_code: None,
            cam_machine: Default::default(),
            cam_material: Default::default(),
            cam_thickness: 10.0,
            cam_face: 0.5,
            cam_semi: false,
            cam_spot: true,
            cam_tap: false,
            cam_chamfer: 0.5,
            cam_checks: Vec::new(),
            cam_setup: Vec::new(),
            cam_bar: 0.0,
            cam_hold: Default::default(),
            cam_clamps: None,
            cam_zero_buf: None,
            cam_tool_sel: None,
            cam_new_kind: Default::default(),
            cam_new_dia: 8.0,
            cam_lib_open: false,
            cam_code_open: false,
            cam_sheet_lang: crate::cam_sheet::SheetLang::default(),
            sim: None,
            design_camera: None,
            drag: None,
            insert: (1.0, 0.0),
            lengthen: (10.0, false),
            offset_distance: 10.0,
            fillet_radius: 0.0,
            chamfer: (5.0, 5.0),
            polygon_sides: 6,
            hatch: ("ANSI31".into(), 1.0, 0.0),
            array: ArraySet { rows: 3, cols: 4, dy: 20.0, dx: 20.0, count: 6, fill: 360.0 },
            text_height: 3.5,
            last: None,
            fitted: None,
            cursor: None,
            tracking: None,
        }
    }
}

pub fn active(app: &SolveApp) -> bool {
    app.ui.tab == TAB || app.ui.tab == CAM_TAB
}

/// The Manufacture workspace (CAM) rather than 2D drafting.
pub fn cam_mode(app: &SolveApp) -> bool {
    app.ui.tab == CAM_TAB
}

/// Manufacture: the page with its CAM ribbon and panel (opened if need be).
pub fn enter_cam(app: &mut SolveApp) -> Result<(), String> {
    enter(app)?;
    app.ui.tab = CAM_TAB.into();
    app.draft2d.panel_open = true;
    Ok(())
}

/// Back to 2D drafting from Manufacture (the page stays).
pub fn enter_drafting(app: &mut SolveApp) -> Result<(), String> {
    enter(app)?;
    app.ui.tab = TAB.into();
    Ok(())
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
/// The part of the canvas not under the ribbon or the side panel.
fn visible_rect(app: &SolveApp, rect: Rect) -> Rect {
    let mut v = rect;
    if app.draft2d.panel_open
        && let Some(p) = app.draft2d.panel_rect
        && p.min.x > v.min.x + 100.0
    {
        v.max.x = v.max.x.min(p.min.x);
    }
    for c in &app.shell.cards {
        // A card across the top (the ribbon) covers what is above its bottom edge.
        if c.width() > rect.width() * 0.5 && c.top() <= v.min.y + 80.0 && c.bottom() > v.min.y && c.bottom() < v.max.y - 100.0 {
            v.min.y = v.min.y.max(c.bottom());
        }
    }
    v
}

fn zoom_to(app: &mut SolveApp, lo: Vec2, hi: Vec2) {
    let (w, h) = ((hi.x - lo.x).abs().max(1e-3), (hi.y - lo.y).abs().max(1e-3));
    let full = app.viewport.rect.unwrap_or(Rect::from_min_size(Pos2::ZERO, vec2(1000.0, 700.0)));
    let vis = visible_rect(app, full);
    let rect = full.size();
    let aspect = f64::from(rect.x / rect.y.max(1.0));
    // As much of the canvas as is seen: the box fills that, not the part under the panels.
    let shrink = f64::from((vis.width() / full.width().max(1.0)).min(vis.height() / full.height().max(1.0))).clamp(0.2, 1.0);
    let need = (h * 0.5).max(w * 0.5 / aspect.max(0.1)) / shrink;
    app.cam = Camera {
        target: Vec3::new((lo.x + hi.x) / 2.0, (lo.y + hi.y) / 2.0, 0.0),
        yaw: 0.0,
        pitch: std::f64::consts::FRAC_PI_2,
        roll: 0.0,
        fov: 0.0,
        distance: need / 0.4 * 1.12,
        up: solidcraft_engine::render::UpAxis::Z,
    };
    // The box's centre to the middle of what is seen.
    if let Some(m) = map_of(app, full) {
        let c = (lo + hi) * 0.5;
        let off = vis.center() - m.to_screen(c);
        let px = f64::from(m.px_per_mm().max(1e-9));
        let t = app.cam.target;
        app.cam.target = Vec3::new(t.x - f64::from(off.x) / px, t.y + f64::from(off.y) / px, 0.0);
    }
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

pub(crate) fn apply_selected3(app:&mut SolveApp,params:Value)->Result<Value,String>{
    let result=app.run("cam.selected",params)?;
    app.draft2d.cam_code=None;
    app.draft2d.cam_paths=None;
    app.draft2d.cam_checks.clear();
    app.draft2d.cam_setup.clear();
    Ok(result)
}

fn run(app: &mut SolveApp, id: &str, p: Value) -> Option<Value> {
    match app.run(id, p) {
        Ok(v) => {
            if (id.starts_with("cam.") && !matches!(id,"cam.check"|"cam.tools"|"cam.gcode"|"cam.export")) || id=="draft2d.from_model" {
                app.draft2d.cam_code=None;
                app.draft2d.cam_paths=None;
                app.draft2d.cam_checks.clear();
                app.draft2d.cam_setup.clear();
            }
            Some(v)
        },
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
        ToolKind::Dim if t.mode == "ANG" && t.picks.is_empty() => "Select first line:",
        ToolKind::Dim if t.mode == "ANG" && n == 0 => "Select second line:",
        ToolKind::Dim if t.mode == "ANG" => "Specify dimension arc line location:",
        ToolKind::Dim if n == 0 && t.picks.is_empty() => "Specify first extension line origin or click a circle or arc:",
        ToolKind::Dim if n == 1 && t.picks.is_empty() => "Specify second extension line origin:",
        ToolKind::Dim => "Specify dimension line location or [Aligned/ANGular]:",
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
        ToolKind::Erase | ToolKind::Explode | ToolKind::List | ToolKind::Join => "Select objects:",
        ToolKind::Distance if n == 0 => "Specify first point:",
        ToolKind::Distance => "Specify second point:",
        ToolKind::Id => "Specify point:",
        ToolKind::Break if t.picks.is_empty() => "Select object (where you click is the first break point):",
        ToolKind::Break => "Specify second break point or [First point/@]:",
        ToolKind::Lengthen => "Select an object to change or [DElta/Total]:",
        ToolKind::Stretch if n == 0 => "Select objects to stretch by crossing-window: first corner:",
        ToolKind::Stretch if n == 1 => "Specify opposite corner:",
        ToolKind::Stretch if n == 2 => "Specify base point:",
        ToolKind::Stretch => "Specify second point or @dx,dy:",
        ToolKind::MatchProp if t.picks.is_empty() => "Select source object:",
        ToolKind::MatchProp => "Select destination object(s) (Enter ends):",
        ToolKind::DimChain if t.ids.is_empty() => "Select a linear dimension to go on from:",
        ToolKind::DimChain => "Specify next extension line origin (Enter ends):",
        ToolKind::DimOrdinate if n == 0 => "Specify feature location (Enter ends):",
        ToolKind::DimOrdinate => "Specify leader endpoint (up/down: X, sideways: Y):",
        ToolKind::Leader if n == 0 => "Specify leader arrowhead location:",
        ToolKind::Leader if t.typing => "Enter the text:",
        ToolKind::Leader => "Specify leader landing location:",
        ToolKind::CenterMark => "Select circle or arc (Enter ends):",
        ToolKind::Ellipse if n == 0 => "Specify center of ellipse:",
        ToolKind::Ellipse if n == 1 => "Specify endpoint of axis:",
        ToolKind::Ellipse => "Specify distance to other axis:",
        ToolKind::Spline if n == 0 => "Specify first point:",
        ToolKind::Spline => "Enter next point or [Close/Undo] (Enter ends):",
        ToolKind::Xline | ToolKind::Ray if n == 0 => "Specify a point:",
        ToolKind::Xline | ToolKind::Ray => "Specify through point (Enter ends):",
        ToolKind::Block if t.typing => "Enter block name:",
        ToolKind::Block => "Specify insertion base point:",
        ToolKind::Insert if t.mode.is_empty() => "Enter block name:",
        ToolKind::Insert => "Specify insertion point or [Scale/Rotate] (Enter ends):",
        ToolKind::Plot => "Paper [A4/A3/A2/A1/A0], Portrait, scale (1:2, 2:1, FIT), COLOR; Enter plots:",
        ToolKind::From3d => "Enter view [Top/Front/Right/Left/Back/BOttom] <Top>:",
        ToolKind::DimStyle if t.mode.is_empty() => "Enter an option [Text height/Arrow/Decimals/Baseline] (Enter ends):",
        ToolKind::DimStyle => "Enter the value:",
        ToolKind::Pedit if t.picks.is_empty() => "Select polyline or line:",
        ToolKind::Pedit => "Enter an option [Close/Open/Join] (Enter ends):",
        ToolKind::Measure => match (t.mode.as_str(), n, t.picks.len()) {
            ("R", ..) => "Select arc or circle:",
            ("A", _, 0) => "Select first line, arc or circle, or [Vertex] for three points:",
            ("A", _, _) => "Select second line:",
            ("AV", 0, _) => "Specify angle vertex:",
            ("AV", 1, _) => "Specify first angle endpoint:",
            ("AV", _, _) => "Specify second angle endpoint:",
            ("AR", 0, _) => "Specify first corner point (Enter: area and perimeter):",
            ("AR", ..) => "Specify next corner point or press Enter:",
            (_, 0, _) => "Enter an option [Distance/Radius/Angle/ARea] <Distance>, or specify first point:",
            _ => "Specify second point:",
        },
        ToolKind::Zoom if n == 0 => "Specify corner of window or [All/Extents] <Extents>:",
        ToolKind::Zoom => "Specify opposite corner:",
        ToolKind::Hatch => "Pick an internal point or [Pattern/Scale/Angle] (Enter ends):",
        ToolKind::Array => match t.mode.as_str() {
            "R" => "Enter rows,columns:",
            "R2" => "Enter row spacing,column spacing (Y,X):",
            "P" => "Specify center point of array:",
            "P2" => "Enter number of items:",
            "P3" => "Specify the angle to fill (+ counter-clockwise, - clockwise):",
            _ => "Enter array type [Rectangular/Polar] <Rectangular>:",
        },
        ToolKind::Grip => "Specify stretch point (or type it):",
    };
    let extra = match t.kind {
        ToolKind::Offset => format!("  <{}>", trim_num(st.offset_distance)),
        ToolKind::Fillet => format!("  <radius {}>", trim_num(st.fillet_radius)),
        ToolKind::Chamfer => format!("  <distances {}, {}>", trim_num(st.chamfer.0), trim_num(st.chamfer.1)),
        ToolKind::Lengthen => format!("  <{} {}>", if st.lengthen.1 { "Total" } else { "DElta" }, trim_num(st.lengthen.0)),
        ToolKind::Text => format!("  <height {}>", trim_num(st.text_height)),
        ToolKind::Polygon => format!("  <sides {}>", st.polygon_sides),
        ToolKind::Hatch => format!("  <{}, scale {}, angle {}>", st.hatch.0, trim_num(st.hatch.1), trim_num(st.hatch.2)),
        ToolKind::Array => match t.mode.as_str() {
            "R" => format!("  <{},{}>", st.array.rows, st.array.cols),
            "R2" => format!("  <{},{}>", trim_num(st.array.dy), trim_num(st.array.dx)),
            "P2" => format!("  <{}>", st.array.count),
            "P3" => format!("  <{}>", trim_num(st.array.fill)),
            _ => String::new(),
        },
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
    if !sel.is_empty() && matches!(kind, ToolKind::Erase | ToolKind::Explode | ToolKind::List | ToolKind::Join) {
        app.draft2d.selection.clear();
        act_on(app, kind, sel);
        return;
    }
    if kind == ToolKind::Zoom {
        say(app, "ZOOM");
    }
    let mut t = Tool::new(kind);
    if kind == ToolKind::DimChain {
        // Going on from the last linear dimension drawn.
        let page = &app.session.doc.draft2d;
        t.ids = page
            .entities
            .iter()
            .rev()
            .find(|e| matches!(e.shape, Shape::Dim { dim: DimKind::Horizontal | DimKind::Vertical | DimKind::Aligned, .. }))
            .map(|e| vec![e.id.clone()])
            .unwrap_or_default();
        t.mode = "C".into();
    }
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
        ToolKind::Join => {
            if let Some(r) = run(app, "draft2d.join", json!({"ids": ids})) {
                say(app, format!("JOIN  {} object(s) joined into one", r["removed"].as_array().map_or(0, Vec::len) + 1));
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
        ToolKind::From3d => from_model(app, "top"),
        ToolKind::Plot => {
            let words: Vec<String> = t.ids.clone();
            let words: Vec<&str> = words.iter().map(String::as_str).collect();
            plot(app, &words);
        }
        ToolKind::Spline if t.pts.len() >= 2 => {
            let pts: Vec<Value> = t.pts.iter().map(|q| pt(*q)).collect();
            run(app, "draft2d.add", json!({"shape": {"kind": "spline", "pts": pts, "closed": false}}));
        }
        ToolKind::Pedit if t.mode == "J" && t.ids.len() >= 2 => act_on(app, ToolKind::Join, t.ids),
        ToolKind::Measure if t.mode == "AR" && t.pts.len() >= 3 => {
            let m = t.pts.len();
            let area = (0..m).map(|i| t.pts[i].cross(t.pts[(i + 1) % m])).sum::<f64>().abs() / 2.0;
            let per = (0..m).map(|i| t.pts[i].dist(t.pts[(i + 1) % m])).sum::<f64>();
            say(
                app,
                format!("  Area = {}     Perimeter = {}", trim_num((area * 1000.0).round() / 1000.0), trim_num((per * 1000.0).round() / 1000.0)),
            );
        }
        ToolKind::Array if !t.selecting => array_step(app, t, None),
        kind if kind.selects() && t.selecting && !t.ids.is_empty() => {
            if matches!(kind, ToolKind::Erase | ToolKind::Explode | ToolKind::List | ToolKind::Join) {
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
    app.draft2d.snap_once = None;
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
        ToolKind::Dim if t.mode == "ANG" => {
            if let [o, a, b] = t.pts[..] {
                run(
                    app,
                    "draft2d.add",
                    json!({"shape": {"kind": "dim", "dim": "angular", "a": pt(a), "b": pt(b), "at": pt(p), "o": pt(o)}, "layer": dim_layer(app)}),
                );
                return done(app);
            }
            let Some(seg) = picked.as_deref().and_then(|id| line_at(app, id, p)) else {
                say(app, "  Click a line (or a side of a polyline).");
                app.draft2d.tool = Some(t);
                return;
            };
            match (t.picks.first().map(|x| x.1), t.picks.get(1).map(|x| x.1)) {
                (Some(p0), Some(p1)) => {
                    let l1 = (p0, p1);
                    let (u1, u2) = ((l1.1 - l1.0), (seg.1 - seg.0));
                    let den = u1.cross(u2);
                    if den.abs() < 1e-9 * u1.len() * u2.len() {
                        say(app, "  The lines are parallel: they make no angle.");
                        app.draft2d.tool = Some(t);
                        return;
                    }
                    let o = l1.0 + u1 * ((seg.0 - l1.0).cross(u2) / den);
                    // Each ray runs to the end of its line farther from the corner.
                    let far = |l: (Vec2, Vec2)| if l.0.dist(o) > l.1.dist(o) { l.0 } else { l.1 };
                    t.pts = vec![o, far(l1), far(seg)];
                }
                _ => t.picks = vec![("line".into(), seg.0), ("line".into(), seg.1)],
            }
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
        ToolKind::Erase | ToolKind::Explode | ToolKind::List | ToolKind::Join => {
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
        ToolKind::Break => {
            match t.picks.first().cloned() {
                None => match picked.or_else(|| (!t.mode.is_empty()).then(|| t.mode.clone())) {
                    Some(id) => {
                        t.picks.push((id, p));
                        app.draft2d.tool = Some(t);
                    }
                    None => say(app, "  Select an object"),
                },
                Some((id, a)) => {
                    run(app, "draft2d.break", json!({"id": id, "a": pt(a), "b": pt(p)}));
                    return done(app);
                }
            }
            return;
        }
        ToolKind::Lengthen => {
            if let Some(id) = picked {
                let (v, total) = app.draft2d.lengthen;
                let mut q = json!({"id": id, "at": pt(p)});
                q[if total { "total" } else { "delta" }] = json!(v);
                run(app, "draft2d.lengthen", q);
            }
        }
        ToolKind::Stretch => {
            t.pts.push(p);
            if let [a, b, base, to] = t.pts[..] {
                if let Some(r) = run(app, "draft2d.stretch", json!({"lo": pt(a), "hi": pt(b), "by": pt(to - base)})) {
                    say(app, format!("  {} object(s) stretched", r["changed"].as_array().map_or(0, Vec::len)));
                }
                return done(app);
            }
        }
        ToolKind::MatchProp => {
            let Some(id) = picked else {
                say(app, "  Select an object");
                app.draft2d.tool = Some(t);
                return;
            };
            match t.picks.first().cloned() {
                None => {
                    if let Some(e) = app.session.doc.draft2d.entity(&id) {
                        say(app, format!("  Source: layer {}, colour {}", e.layer, e.color.map_or("ByLayer".to_string(), |c| c.to_string())));
                    }
                    t.picks.push((id, p));
                }
                Some((src, _)) => {
                    if let Some(e) = app.session.doc.draft2d.entity(&src).cloned() {
                        run(app, "draft2d.set", json!({"ids": [id], "layer": e.layer, "color": e.color}));
                    }
                }
            }
        }
        ToolKind::Pedit => {
            if t.mode == "J" {
                if let Some(id) = picked
                    && !t.ids.contains(&id)
                {
                    t.ids.push(id);
                }
            } else if t.picks.is_empty() {
                match picked {
                    Some(id) => {
                        t.ids = vec![id.clone()];
                        t.picks.push((id, p));
                    }
                    None => say(app, "  Select a polyline or a line"),
                }
            }
        }
        ToolKind::DimChain => {
            let page = app.session.doc.draft2d.clone();
            if t.ids.is_empty() {
                match picked.and_then(|id| page.entity(&id).cloned()) {
                    Some(e) if matches!(e.shape, Shape::Dim { dim: DimKind::Horizontal | DimKind::Vertical | DimKind::Aligned, .. }) => {
                        t.ids = vec![e.id]
                    }
                    _ => say(app, "  Select a linear dimension"),
                }
                app.draft2d.tool = Some(t);
                return;
            }
            let Some(Shape::Dim { dim, a, b, at, .. }) = t.ids.first().and_then(|id| page.entity(id)).map(|e| e.shape.clone()) else {
                return done(app);
            };
            let dir = match dim {
                DimKind::Horizontal => Vec2::X,
                DimKind::Vertical => Vec2::Y,
                _ => (b - a).normalized().unwrap_or(Vec2::X),
            };
            let n = dir.perp();
            let (na, nb, nat) = if t.mode == "B" {
                // From the same first point, the line a spacing further out.
                let off = (at - a).dot(n);
                let step = page.dim_style_or_default().baseline * if off >= 0.0 { 1.0 } else { -1.0 };
                (a, p, at + n * step)
            } else {
                // From the last one's second point, on the same line.
                (b, p, at)
            };
            let kind = match dim {
                DimKind::Horizontal => "horizontal",
                DimKind::Vertical => "vertical",
                _ => "aligned",
            };
            if let Some(r) = run(
                app,
                "draft2d.add",
                json!({"shape": {"kind": "dim", "dim": kind, "a": pt(na), "b": pt(nb), "at": pt(nat)}, "layer": dim_layer(app)}),
            ) {
                t.ids = r["ids"].as_array().into_iter().flatten().filter_map(|v| v.as_str().map(str::to_string)).take(1).collect();
            }
        }
        ToolKind::DimOrdinate => {
            t.pts.push(p);
            if let [f, end] = t.pts[..] {
                let d = end - f;
                let kind = if d.y.abs() >= d.x.abs() { "ordinate_x" } else { "ordinate_y" };
                run(
                    app,
                    "draft2d.add",
                    json!({"shape": {"kind": "dim", "dim": kind, "a": pt(f), "b": [0.0, 0.0], "at": pt(end)}, "layer": dim_layer(app)}),
                );
                t.pts.clear();
            }
        }
        ToolKind::Leader => {
            t.pts.push(p);
            if t.pts.len() == 2 {
                t.typing = true;
            }
        }
        // Clicks mean nothing to these: they take typed words.
        ToolKind::Plot | ToolKind::DimStyle | ToolKind::From3d => {}
        ToolKind::Ellipse => {
            t.pts.push(p);
            if let [c, end, other] = t.pts[..] {
                let major = end - c;
                // The other half axis: how far the point is off the first axis (or from the centre).
                let off = (other - c).dot(major.perp().normalized().unwrap_or(Vec2::Y)).abs();
                let b = if off > 1e-9 { off } else { other.dist(c) };
                let (major, ratio) = if b <= major.len() {
                    (major, b / major.len().max(1e-9))
                } else {
                    (major.perp().normalized().unwrap_or(Vec2::Y) * b, major.len() / b)
                };
                add_shape(app, &Shape::Ellipse { c, major, ratio });
                return done(app);
            }
        }
        ToolKind::Spline => t.pts.push(p),
        ToolKind::Xline | ToolKind::Ray => {
            if let Some(o) = t.pts.first().copied() {
                if let Some(u) = (p - o).normalized() {
                    const FAR: f64 = 100_000.0;
                    let a = if t.kind == ToolKind::Xline { o - u * FAR } else { o };
                    run(app, "draft2d.add", json!({"shape": {"kind": "line", "a": pt(a), "b": pt(o + u * FAR)}}));
                }
            } else {
                t.pts.push(p);
            }
        }
        ToolKind::Block => {
            if t.pts.is_empty() {
                t.pts.push(p);
                t.typing = true;
            }
        }
        ToolKind::Insert => {
            if !t.mode.is_empty() {
                let (scale, angle) = app.draft2d.insert;
                run(app, "draft2d.insert", json!({"name": t.mode, "at": pt(p), "scale": scale, "angle": angle}));
            }
        }
        ToolKind::CenterMark => {
            let page = app.session.doc.draft2d.clone();
            if let Some(e) = picked.and_then(|id| page.entity(&id).cloned())
                && let Shape::Circle { c, r } | Shape::Arc { c, r, .. } = e.shape
            {
                let ext = r + 2.0_f64.min(r * 0.5).max(r * 0.15);
                let layer = if page.layer("CENTER").is_some() { json!("CENTER") } else { Value::Null };
                for (a, b) in [(c - Vec2::X * ext, c + Vec2::X * ext), (c - Vec2::Y * ext, c + Vec2::Y * ext)] {
                    run(app, "draft2d.add", json!({"shape": {"kind": "line", "a": pt(a), "b": pt(b)}, "layer": layer}));
                }
            } else {
                say(app, "  Select a circle or an arc");
            }
        }
        ToolKind::Id => {
            say(app, format!("  X = {}     Y = {}", trim_num((p.x * 10000.0).round() / 10000.0), trim_num((p.y * 10000.0).round() / 10000.0)));
            return done(app);
        }
        ToolKind::Measure => {
            let page = app.session.doc.draft2d.clone();
            match t.mode.as_str() {
                "R" => {
                    match picked.as_deref().and_then(|id| page.entity(id)).map(|e| e.shape.clone()) {
                        Some(Shape::Circle { r, .. }) => say(app, format!("  Radius = {}     Diameter = {}", trim_num(r), trim_num(2.0 * r))),
                        Some(Shape::Arc { r, start, end, .. }) => {
                            let sweep = (end - start).rem_euclid(360.0);
                            say(
                                app,
                                format!(
                                    "  Radius = {}     Diameter = {}     Angle = {}°     Arc length = {}",
                                    trim_num(r),
                                    trim_num(2.0 * r),
                                    trim_num(sweep),
                                    trim_num(r * sweep.to_radians())
                                ),
                            );
                        }
                        _ => {
                            say(app, "  Select an arc or a circle");
                            app.draft2d.tool = Some(t);
                            return;
                        }
                    }
                    app.draft2d.tool = Some(t);
                    return;
                }
                "A" => {
                    let Some(id) = picked else {
                        say(app, "  Select a line, an arc or a circle (or V for three points)");
                        app.draft2d.tool = Some(t);
                        return;
                    };
                    let shape = page.entity(&id).map(|e| e.shape.clone());
                    if t.picks.is_empty() {
                        if let Some(Shape::Arc { start, end, .. }) = shape {
                            say(app, format!("  Angle = {}°", trim_num((end - start).rem_euclid(360.0))));
                            return done(app);
                        }
                        t.picks.push((id, p));
                        app.draft2d.tool = Some(t);
                        return;
                    }
                    let dir = |sh: &Option<Shape>, at: Vec2| -> Option<Vec2> {
                        match sh {
                            Some(Shape::Line { a, b }) => Some(if at.dist(*a) < at.dist(*b) { *b - *a } else { *a - *b }),
                            Some(s) => s
                                .prims()
                                .into_iter()
                                .filter_map(|pr| if let draft2d::Prim::Seg(a, b) = pr { Some((a, b)) } else { None })
                                .min_by(|x, y| {
                                    draft2d::Prim::Seg(x.0, x.1)
                                        .nearest(at)
                                        .1
                                        .dist(at)
                                        .total_cmp(&draft2d::Prim::Seg(y.0, y.1).nearest(at).1.dist(at))
                                })
                                .map(|(a, b)| b - a),
                            None => None,
                        }
                    };
                    let first = t.picks.first().cloned();
                    let d1 = first.as_ref().and_then(|(fid, at)| dir(&page.entity(fid).map(|e| e.shape.clone()), *at));
                    match (d1, dir(&shape, p)) {
                        (Some(u), Some(v)) if u.len() > 1e-9 && v.len() > 1e-9 => {
                            let a = (u.dot(v) / (u.len() * v.len())).clamp(-1.0, 1.0).acos().to_degrees();
                            let a = if a > 90.0 { 180.0 - a } else { a };
                            say(
                                app,
                                format!(
                                    "  Angle = {}°     (the other side {}°)",
                                    trim_num((a * 1000.0).round() / 1000.0),
                                    trim_num(((180.0 - a) * 1000.0).round() / 1000.0)
                                ),
                            );
                        }
                        _ => say(app, "  Select two lines"),
                    }
                    return done(app);
                }
                "AV" => {
                    t.pts.push(p);
                    if let [v, a, b] = t.pts[..] {
                        let (u, w) = (a - v, b - v);
                        if u.len() > 1e-9 && w.len() > 1e-9 {
                            let ang = (u.dot(w) / (u.len() * w.len())).clamp(-1.0, 1.0).acos().to_degrees();
                            say(app, format!("  Angle = {}°", trim_num((ang * 1000.0).round() / 1000.0)));
                        }
                        return done(app);
                    }
                    app.draft2d.tool = Some(t);
                    return;
                }
                "AR" => {
                    t.pts.push(p);
                    app.draft2d.tool = Some(t);
                    return;
                }
                _ => {
                    if let Some(a) = t.pts.first().copied() {
                        let d = p - a;
                        say(
                            app,
                            format!(
                                "  Distance = {},  Angle in XY = {}°,  Delta X = {},  Delta Y = {}",
                                trim_num((d.len() * 10000.0).round() / 10000.0),
                                trim_num((d.y.atan2(d.x).to_degrees() * 1000.0).round() / 1000.0),
                                trim_num(d.x),
                                trim_num(d.y)
                            ),
                        );
                        // Measure on (a new pair) until Esc, as MEASUREGEOM does.
                        t.pts.clear();
                        app.draft2d.tool = Some(t);
                        return;
                    }
                    t.pts.push(p);
                }
            }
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
        ToolKind::Hatch => {
            let (pattern, scale, angle) = app.draft2d.hatch.clone();
            let layer = if app.session.doc.draft2d.layer("HATCH").is_some() { json!("HATCH") } else { Value::Null };
            run(app, "draft2d.hatch", json!({"points": [pt(p)], "pattern": pattern, "scale": scale, "angle": angle, "layer": layer}));
        }
        ToolKind::Array => {
            if t.mode == "P" {
                t.pts = vec![p];
                t.mode = "P2".into();
            }
        }
    }
    app.draft2d.tool = Some(t);
}

/// One answer to ARRAY (None: Enter, keeping the value shown).
fn array_step(app: &mut SolveApp, mut t: Tool, text: Option<&str>) {
    let nums: Vec<f64> = text.map(|x| x.split([',', ' ']).filter(|w| !w.is_empty()).filter_map(number).collect()).unwrap_or_default();
    let word = text.map(|x| x.trim().to_ascii_uppercase()).unwrap_or_default();
    let set = &mut app.draft2d.array;
    let mut run_it = None;
    match t.mode.as_str() {
        "" => match word.as_str() {
            "" | "R" | "RECTANGULAR" => {
                // Spacing a little more than the objects' size, as a start.
                let page = &app.session.doc.draft2d;
                let pts: Vec<Vec2> = t.ids.iter().filter_map(|id| page.entity(id)).flat_map(|e| e.shape.points()).collect();
                if let Some((lo, hi)) = draft2d::bounds(&pts) {
                    let (w, h) = ((hi.x - lo.x) * 1.5, (hi.y - lo.y) * 1.5);
                    if w > 1e-6 {
                        set.dx = (w * 100.0).round() / 100.0;
                    }
                    if h > 1e-6 {
                        set.dy = (h * 100.0).round() / 100.0;
                    }
                }
                t.mode = "R".into();
            }
            "P" | "PO" | "POLAR" => t.mode = "P".into(),
            _ => say(app, "  Type R (rows and columns) or P (round a centre)."),
        },
        "R" => {
            match nums.as_slice() {
                [] => {}
                [r, c, ..] if *r >= 1.0 && *c >= 1.0 => (set.rows, set.cols) = (r.round().min(1000.0) as u32, c.round().min(1000.0) as u32),
                [r] if *r >= 1.0 => set.rows = r.round().min(1000.0) as u32,
                _ => return say(app, "  Type rows,columns (for example 3,4)."),
            }
            t.mode = "R2".into();
        }
        "R2" => {
            match nums.as_slice() {
                [] => {}
                [y, x, ..] => (set.dy, set.dx) = (*y, *x),
                [d] => (set.dy, set.dx) = (*d, *d),
            }
            run_it = Some(json!({"ids": t.ids, "rows": set.rows, "cols": set.cols, "row_spacing": set.dy, "col_spacing": set.dx}));
        }
        "P2" => {
            match nums.first() {
                None => {}
                Some(n) if *n >= 2.0 => set.count = n.round().min(10_000.0) as u32,
                _ => return say(app, "  The number of items must be 2 or more."),
            }
            t.mode = "P3".into();
        }
        "P3" => {
            if let Some(a) = nums.first() {
                set.fill = *a;
            }
            let c = t.pts.first().copied().unwrap_or(Vec2::ZERO);
            run_it = Some(json!({"ids": t.ids, "polar": {"center": pt(c), "count": set.count, "angle": set.fill}}));
        }
        _ => {}
    }
    if let Some(p) = run_it {
        if let Some(r) = run(app, "draft2d.array", p) {
            say(app, format!("ARRAY  {} copies made", r["ids"].as_array().map_or(0, Vec::len)));
        }
        app.draft2d.tool = None;
        return;
    }
    app.draft2d.tool = Some(t);
}

/// The straight piece of entity `id` nearest `p` (a line, or a side of a polyline).
fn line_at(app: &SolveApp, id: &str, p: Vec2) -> Option<(Vec2, Vec2)> {
    let e = app.session.doc.draft2d.entity(id)?;
    e.shape
        .prims()
        .into_iter()
        .filter_map(|q| if let draft2d::Prim::Seg(a, b) = q { Some((a, b)) } else { None })
        .min_by(|x, y| draft2d::Prim::Seg(x.0, x.1).nearest(p).1.dist(p).total_cmp(&draft2d::Prim::Seg(y.0, y.1).nearest(p).1.dist(p)))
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
            "LA" | "LAYER" | "PR" | "PROPERTIES" | "CH" => app.draft2d.panel_open = !app.draft2d.panel_open,
            "?" | "HELP" => say(app, HELP),
            "ORTHO" => app.draft2d.ortho = !app.draft2d.ortho,
            "OSNAP" | "OS" => app.draft2d.osnap = !app.draft2d.osnap,
            "DBA" | "DIMBASELINE" | "DCO" | "DIMCONTINUE" => {
                start(app, ToolKind::DimChain);
                if let Some(t) = app.draft2d.tool.as_mut() {
                    t.mode = if upper.starts_with("DB") || upper == "DIMBASELINE" { "B".into() } else { "C".into() };
                }
            }
            "DIMSTYLE" | "D" | "DDIM" => {
                dimstyle_say(app, json!({}));
                start(app, ToolKind::DimStyle);
            }
            w if w.starts_with("DIMSTYLE ") => {
                let words: Vec<&str> = w.split_whitespace().skip(1).collect();
                let mut p = json!({});
                for pair in words.chunks(2) {
                    if let [k, v] = pair
                        && let Some(x) = number(v)
                    {
                        let key = match *k {
                            "T" | "TEXT" => "text",
                            "A" | "ARROW" => "arrow",
                            "D" | "DEC" | "DECIMALS" => "decimals",
                            "B" | "BASELINE" => "baseline",
                            _ => continue,
                        };
                        p[key] = json!(x);
                    }
                }
                dimstyle_say(app, p);
            }
            "PLOT" | "PRINT" => start(app, ToolKind::Plot),
            w if w.starts_with("PLOT ") || w.starts_with("PRINT ") => {
                let words: Vec<&str> = w.split_whitespace().skip(1).collect();
                plot(app, &words);
            }
            "QM" | "QUICK" | "QUICKMEASURE" => {
                app.draft2d.quick = !app.draft2d.quick;
                say(
                    app,
                    if app.draft2d.quick {
                        "QUICK MEASURE on: point at an object to see its size (QM again turns it off)"
                    } else {
                        "QUICK MEASURE off"
                    },
                );
            }
            "AI_SELALL" | "ALL" => app.draft2d.selection = selectable(app),
            "CLOSE" | "QUIT" => leave(app),
            "CAM" | "AUTOCAM" => ribbon(app, "draft2d.ribbon.cam_auto"),
            "CAM3D" | "3DCAM" | "AUTOCAM3D" => ribbon(app, "draft2d.ribbon.cam_3d"),
            "SIM" | "SIMULATE" | "VERIFY" => {
                app.ui.tab = CAM_TAB.into();
                ribbon(app, "draft2d.ribbon.cam_sim");
            }
            "FROM3D" | "MODEL" | "F3D" => start(app, ToolKind::From3d),
            w if w.starts_with("FROM3D ") || w.starts_with("MODEL ") || w.starts_with("F3D ") => {
                let view = w.split_whitespace().nth(1).map_or("top", view_word);
                from_model(app, view);
            }
            "DAN" | "DIMANGULAR" => {
                start(app, ToolKind::Dim);
                if let Some(t) = app.draft2d.tool.as_mut() {
                    t.mode = "ANG".into();
                }
                let p = prompt(&app.draft2d);
                say(app, p);
            }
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
    // A snap for the next point only, typed at a point prompt (as in AutoCAD).
    let once = match upper.as_str() {
        "END" | "ENDP" => Some(SnapKind::End),
        "MID" => Some(SnapKind::Mid),
        "CEN" => Some(SnapKind::Center),
        "INT" => Some(SnapKind::Intersection),
        "QUA" => Some(SnapKind::Quadrant),
        "PER" => Some(SnapKind::Perpendicular),
        "TAN" => Some(SnapKind::Tangent),
        "NEA" => Some(SnapKind::Nearest),
        _ => None,
    };
    if let Some(k) = once
        && !(t.kind == ToolKind::Text && t.typing)
    {
        app.draft2d.snap_once = Some(k);
        say(app, format!("  {} for the next point", snap_name(k)));
        return;
    }
    let num = number(&text).filter(|x| *x >= 0.0);
    let mut keep = Some(t.clone());
    match (t.kind, words.as_slice()) {
        (ToolKind::Block, _) if t.typing => {
            if let Some(base) = t.pts.first().copied()
                && let Some(r) = run(app, "draft2d.block", json!({"name": text.trim(), "ids": t.ids, "base": pt(base)}))
            {
                say(app, format!("BLOCK  \"{}\" made of {} object(s); INSERT places more", r["name"].as_str().unwrap_or_default(), t.ids.len()));
            }
            keep = None;
        }
        (ToolKind::Insert, _) if t.mode.is_empty() => {
            let name = text.trim().to_string();
            if app.session.doc.draft2d.blocks.iter().any(|b| b.name.eq_ignore_ascii_case(&name)) {
                keep = Some(Tool { mode: name, ..t.clone() });
            } else {
                let names: Vec<String> = app.session.doc.draft2d.blocks.iter().map(|b| b.name.clone()).collect();
                say(
                    app,
                    format!(
                        "  No block \"{name}\".  Blocks: {}",
                        if names.is_empty() { "none yet (make one with B)".to_string() } else { names.join(", ") }
                    ),
                );
            }
        }
        (ToolKind::From3d, [w]) => {
            app.draft2d.tool = None;
            from_model(app, view_word(w));
            keep = None;
        }
        (ToolKind::Plot, [w]) => {
            // The options gather; an empty line (handled as finish) plots.
            let mut t2 = t.clone();
            t2.ids.push((*w).to_string());
            say(app, format!("  {}", t2.ids.join(" ")));
            keep = Some(t2);
        }
        (ToolKind::DimStyle, [w]) if t.mode.is_empty() => {
            let key = match *w {
                "T" | "TEXT" | "H" | "HEIGHT" => "text",
                "A" | "ARROW" => "arrow",
                "D" | "DEC" | "DECIMALS" => "decimals",
                "B" | "BASELINE" => "baseline",
                _ => "",
            };
            if key.is_empty() {
                say(app, "  T text height, A arrow size, D decimals, B baseline spacing");
            } else {
                keep = Some(Tool { mode: key.into(), ..t.clone() });
            }
        }
        (ToolKind::DimStyle, [v]) if number(v).is_some() => {
            let mut p = json!({});
            p[t.mode.as_str()] = json!(number(v).unwrap_or(0.0));
            dimstyle_say(app, p);
            keep = Some(Tool { mode: String::new(), ..t.clone() });
        }
        (ToolKind::Insert, [w]) if !t.mode.is_empty() && matches!(*w, "S" | "SCALE" | "R" | "ROTATE") => {
            let mut t2 = t.clone();
            t2.ids = vec![if w.starts_with('S') { "S".into() } else { "R".into() }];
            say(app, if w.starts_with('S') { "  Enter the scale:" } else { "  Enter the rotation angle:" });
            keep = Some(t2);
        }
        (ToolKind::Insert, [v]) if !t.mode.is_empty() && !t.ids.is_empty() && number(v).is_some() => {
            let x = number(v).unwrap_or(1.0);
            if t.ids[0] == "S" {
                if x > 0.0 {
                    app.draft2d.insert.0 = x;
                }
            } else {
                app.draft2d.insert.1 = x;
            }
            keep = Some(Tool { ids: Vec::new(), ..t.clone() });
        }
        (ToolKind::Insert, ["S" | "SCALE", v]) if number(v).is_some_and(|v| v > 0.0) => app.draft2d.insert.0 = number(v).unwrap_or(1.0),
        (ToolKind::Insert, ["R" | "ROTATE", v]) if number(v).is_some() => app.draft2d.insert.1 = number(v).unwrap_or(0.0),
        (ToolKind::Spline, ["C" | "CLOSE"]) => {
            if t.pts.len() >= 3 {
                let pts: Vec<Value> = t.pts.iter().map(|q| pt(*q)).collect();
                run(app, "draft2d.add", json!({"shape": {"kind": "spline", "pts": pts, "closed": true}}));
            }
            keep = None;
        }
        (ToolKind::Spline, ["U" | "UNDO"]) => {
            let mut t2 = t.clone();
            t2.pts.pop();
            keep = Some(t2);
        }
        (ToolKind::Leader, _) if t.typing => {
            if let [tip, land] = t.pts[..] {
                run(
                    app,
                    "draft2d.add",
                    json!({"shape": {"kind": "dim", "dim": "leader", "a": pt(tip), "b": pt(tip), "at": pt(land), "text": text}, "layer": dim_layer(app)}),
                );
            }
            keep = None;
        }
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
        (ToolKind::Break, ["@"]) => {
            if let Some((id, a)) = t.picks.first().cloned() {
                run(app, "draft2d.break", json!({"id": id, "a": pt(a)}));
            }
            keep = None;
        }
        (ToolKind::Break, ["F" | "FIRST"]) if !t.picks.is_empty() => {
            // The next click (on the same object) is the first point.
            let (id, _) = t.picks[0].clone();
            keep = Some(Tool { picks: Vec::new(), mode: id, ..t.clone() });
        }
        (ToolKind::Lengthen, ["DE" | "DELTA"]) => app.draft2d.lengthen.1 = false,
        (ToolKind::Lengthen, ["T" | "TOTAL"]) => app.draft2d.lengthen.1 = true,
        (ToolKind::Lengthen, [v]) if number(v).is_some() => {
            app.draft2d.lengthen.0 = number(v).unwrap_or(0.0);
        }
        (ToolKind::Pedit, [w]) if !t.picks.is_empty() && matches!(*w, "C" | "CLOSE" | "O" | "OPEN") => {
            let close = matches!(*w, "C" | "CLOSE");
            if let Some(e) = t.ids.first().and_then(|id| app.session.doc.draft2d.entity(id)).cloned() {
                let pts = match &e.shape {
                    Shape::Polyline { pts, .. } => Some(pts.clone()),
                    Shape::Line { a, b } => Some(vec![*a, *b]),
                    _ => None,
                };
                match pts {
                    Some(pts) if !close || pts.len() > 2 => {
                        let pts: Vec<Value> = pts.iter().map(|q| pt(*q)).collect();
                        run(app, "draft2d.edit", json!({"id": e.id, "shape": {"kind": "polyline", "pts": pts, "closed": close}}));
                    }
                    _ => say(app, "  Close needs a polyline of three points or more"),
                }
            }
        }
        (ToolKind::Pedit, ["J" | "JOIN"]) if !t.picks.is_empty() => {
            say(app, "  Select the objects to join, Enter joins them");
            keep = Some(Tool { mode: "J".into(), ..t.clone() });
        }
        (ToolKind::Measure, [w])
            if t.pts.is_empty() && matches!(*w, "D" | "DISTANCE" | "R" | "RADIUS" | "A" | "ANGLE" | "AR" | "AREA" | "V" | "VERTEX") =>
        {
            let mode = match *w {
                "R" | "RADIUS" => "R",
                "A" | "ANGLE" => "A",
                "V" | "VERTEX" => "AV",
                "AR" | "AREA" => "AR",
                _ => "",
            };
            keep = Some(Tool { mode: mode.into(), picks: Vec::new(), ..t.clone() });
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
        (ToolKind::Dim, ["ANG" | "ANGULAR"]) if t.pts.is_empty() => keep = Some(Tool { mode: "ANG".into(), ..t }),
        (ToolKind::Dim, ["A" | "ALIGNED"]) => keep = Some(Tool { mode: "A".into(), ..t }),
        (ToolKind::Array, _) if !t.selecting && t.mode != "P" => {
            array_step(app, t, Some(&text));
            keep = app.draft2d.tool.clone();
        }
        (ToolKind::Hatch, ["P" | "PATTERN", name]) | (ToolKind::Hatch, [name]) if draft2d::HATCH_PATTERNS.contains(name) => {
            app.draft2d.hatch.0 = (*name).to_string();
        }
        (ToolKind::Hatch, ["P" | "PATTERN"]) => say(app, format!("  Patterns: {}  (type one)", draft2d::HATCH_PATTERNS.join(", "))),
        (ToolKind::Hatch, ["S" | "SCALE", k]) if number(k).is_some_and(|k| k > 0.0) => app.draft2d.hatch.1 = number(k).unwrap_or(1.0),
        (ToolKind::Hatch, ["A" | "ANGLE", a]) if number(a).is_some() => app.draft2d.hatch.2 = number(a).unwrap_or(0.0),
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
/// tracking angle (every 45°) when the direction from the last point is close to one.
fn cursor_point(app: &SolveApp, raw: Vec2, tol: f64) -> (Vec2, Option<SnapKind>, Option<f64>) {
    let last = app.draft2d.tool.as_ref().and_then(|t| if t.selecting || t.kind == ToolKind::Grip { None } else { t.pts.last().copied() });
    // A snap typed for this point takes only that kind (and reaches a little further).
    if let Some(once) = app.draft2d.snap_once {
        if let Some((q, k)) = app.session.doc.draft2d.snaps_from(raw, tol * 2.0, last).into_iter().find(|s| s.1 == once) {
            return (q, Some(k), None);
        }
        return (raw, None, None);
    }
    // Running snaps: all but Nearest (which would hold the cursor to every line).
    if app.draft2d.osnap
        && let Some((q, k)) = app.session.doc.draft2d.snaps_from(raw, tol, last).into_iter().find(|s| s.1 != SnapKind::Nearest)
    {
        return (q, Some(k), None);
    }
    let last = last.or_else(|| app.draft2d.tool.as_ref().filter(|t| t.kind == ToolKind::Grip).and_then(|t| t.pts.first().copied()));
    let Some(b) = last else { return (raw, None, None) };
    let d = raw - b;
    if app.draft2d.ortho {
        return (if d.x.abs() >= d.y.abs() { Vec2::new(raw.x, b.y) } else { Vec2::new(b.x, raw.y) }, None, None);
    }
    // Polar tracking every 45° (as AutoCAD's 90° and 45° settings); not for a rectangle's
    // second corner, which is free.
    let free = app.draft2d.tool.as_ref().is_some_and(|t| t.kind == ToolKind::Rectangle);
    if app.draft2d.polar && !free && d.len() > tol {
        let ang = d.y.atan2(d.x).to_degrees();
        let near = (ang / 45.0).round() * 45.0;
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
        (ToolKind::Dim, [o, a, b]) if t.mode == "ANG" => {
            vec![Shape::Dim { dim: DimKind::Angular, a: *a, b: *b, at: c, text: String::new(), o: Some(*o) }]
                .into_iter()
                .filter(Shape::valid)
                .collect()
        }
        (ToolKind::Dim, _) if t.mode == "ANG" => Vec::new(),
        (ToolKind::Dim, [a, b]) if t.picks.is_empty() => {
            let dim = match linear_kind(*a, *b, c, t.mode == "A") {
                "vertical" => DimKind::Vertical,
                "aligned" => DimKind::Aligned,
                _ => DimKind::Horizontal,
            };
            vec![Shape::Dim { dim, a: *a, b: *b, at: c, text: String::new(), o: None }]
        }
        (ToolKind::Dim, [a]) if t.picks.is_empty() => vec![rubber(*a)],
        (ToolKind::Dim, [on]) => {
            let (kind, center) = t.picks.first().cloned().unwrap_or_default();
            let r = center.dist(*on);
            let b = center + (c - center).normalized().unwrap_or(Vec2::X) * r;
            vec![Shape::Dim {
                dim: if kind == "diameter" { DimKind::Diameter } else { DimKind::Radius },
                a: center,
                b,
                at: c,
                text: String::new(),
                o: None,
            }]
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
        (ToolKind::DimOrdinate, [f]) => {
            let d = c - *f;
            let kind = if d.y.abs() >= d.x.abs() { DimKind::OrdinateX } else { DimKind::OrdinateY };
            vec![Shape::Dim { dim: kind, a: *f, b: Vec2::ZERO, at: c, text: String::new(), o: None }]
        }
        (ToolKind::Ellipse, [c0, end]) => {
            let major = *end - *c0;
            let b = (c - *c0).dot(major.perp().normalized().unwrap_or(Vec2::Y)).abs();
            if b > 1e-9 && b <= major.len() { vec![Shape::Ellipse { c: *c0, major, ratio: b / major.len() }] } else { vec![rubber(*c0)] }
        }
        (ToolKind::Ellipse, [c0]) => vec![rubber(*c0)],
        (ToolKind::Spline, pts) if !pts.is_empty() => {
            let mut p: Vec<Vec2> = pts.to_vec();
            p.push(c);
            vec![Shape::Spline { pts: p, closed: false }]
        }
        (ToolKind::Xline | ToolKind::Ray, [o]) => match (c - *o).normalized() {
            Some(u) => vec![Shape::Line { a: if t.kind == ToolKind::Xline { *o - u * 1e5 } else { *o }, b: *o + u * 1e5 }],
            None => Vec::new(),
        },
        (ToolKind::Leader, [tip]) => vec![Shape::Dim { dim: DimKind::Leader, a: *tip, b: *tip, at: c, text: String::new(), o: None }],
        (ToolKind::Measure, [a]) if t.mode.is_empty() || t.mode == "AV" => vec![rubber(*a)],
        (ToolKind::Measure, [v, a]) if t.mode == "AV" => vec![Shape::Line { a: *a, b: *v }, rubber(*v)],
        (ToolKind::Measure, pts) if t.mode == "AR" && !pts.is_empty() => {
            let mut p: Vec<Vec2> = pts.to_vec();
            p.push(c);
            vec![Shape::Polyline { pts: p, closed: true }]
        }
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
    // Points that repeat (a drill's plunge seen from above) would give a line no direction.
    let mut kept: Vec<Pos2> = Vec::with_capacity(pts.len());
    for p in pts.iter().filter(|p| p.x.is_finite() && p.y.is_finite()) {
        if kept.last().is_none_or(|q| q.distance(*p) > 0.01) {
            kept.push(*p);
        }
    }
    let pts = &kept[..];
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

thread_local! {
    /// The page's dimension style, for drawing (set each frame before the entities are drawn).
    static DIM_STYLE: std::cell::RefCell<draft2d::DimStyle> = std::cell::RefCell::new(draft2d::DimStyle::default());
}

fn draw_shape(painter: &egui::Painter, m: &Map, s: &Shape, stroke: Stroke, dashes: &[f32]) {
    match s {
        Shape::Insert { .. } => {
            for w in s.world() {
                draw_shape(painter, m, &w, stroke, dashes);
            }
        }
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
            let style = DIM_STYLE.with(|s| s.borrow().clone());
            let arrow = style.arrow.max(f64::from(6.0 / m.px_per_mm()));
            for (tip, dir) in &l.arrows {
                let (b, n) = (*tip - *dir * arrow, dir.perp() * (arrow / 3.0));
                painter.add(egui::Shape::convex_polygon(vec![m.to_screen(*tip), m.to_screen(b + n), m.to_screen(b - n)], stroke.color, Stroke::NONE));
            }
            let value = symbols(&solidcraft_engine::cmd::draft2d::dim_text_with(s, text, style.decimals));
            let mut ang = l.text_dir.angle().to_degrees();
            if !(-90.0..=90.0).contains(&ang) {
                ang += 180.0;
            }
            let size = ((style.text as f32) * m.px_per_mm() * 1.35).clamp(9.0, 40.0);
            let galley = painter.layout_no_wrap(value, egui::FontId::proportional(size), stroke.color);
            let theta = -(ang as f32).to_radians();
            let (sin, cos) = theta.sin_cos();
            let (qx, qy) = (galley.size().x / 2.0, galley.size().y + 2.0);
            let turned = vec2(qx * cos - qy * sin, qx * sin + qy * cos);
            painter.add(egui::epaint::TextShape::new(m.to_screen(l.text_at) - turned, galley, stroke.color).with_angle(theta));
        }
        Shape::Hatch { pattern, .. } => {
            // A solid fill as close lines a pixel and a half apart; a pattern at its own spacing,
            // or sparser when zoomed so far out that its lines would run together.
            let px = f64::from(m.px_per_mm().max(1e-6));
            let solid = pattern == "SOLID";
            let gap = if solid { Some(1.5 / px) } else { None };
            let mut lines = draft2d::hatch_lines(s, gap);
            if !solid && lines.len() > 6000 {
                lines = draft2d::hatch_lines(s, Some(4.0 / px));
            }
            let thin = Stroke::new(if solid { 1.6 } else { stroke.width.min(1.0) }, stroke.color);
            for (a, b) in lines.into_iter().take(20_000) {
                painter.line_segment([m.to_screen(a), m.to_screen(b)], thin);
            }
        }
        _ => {
            let pts: Vec<Pos2> = draft2d::sample(s).into_iter().map(|p| m.to_screen(p)).collect();
            stroke_path(painter, &pts, stroke, dashes);
        }
    }
}

/// A snap's name, as the marker's label shows it.
fn snap_name(k: SnapKind) -> &'static str {
    match k {
        SnapKind::End => "Endpoint",
        SnapKind::Mid => "Midpoint",
        SnapKind::Center => "Center",
        SnapKind::Quadrant => "Quadrant",
        SnapKind::Intersection => "Intersection",
        SnapKind::Perpendicular => "Perpendicular",
        SnapKind::Tangent => "Tangent",
        SnapKind::Nearest => "Nearest",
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
        SnapKind::Perpendicular => {
            painter.line_segment([at + vec2(-r, r), at + vec2(r, r)], s);
            painter.line_segment([at + vec2(-r, r), at + vec2(-r, -r)], s);
            painter.line_segment([at + vec2(-r, 0.0), at + vec2(0.0, 0.0)], s);
            painter.line_segment([at + vec2(0.0, 0.0), at + vec2(0.0, r)], s);
        }
        SnapKind::Tangent => {
            painter.circle_stroke(at, r * 0.8, s);
            painter.line_segment([at + vec2(-r, -r * 0.8), at + vec2(r, -r * 0.8)], s);
        }
        SnapKind::Nearest => {
            painter.add(egui::Shape::closed_line(vec![at + vec2(-r, -r), at + vec2(r, -r), at + vec2(-r, r), at + vec2(r, r)], s));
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
    if crate::draft2d_sim::active(app) {
        crate::draft2d_sim::step(app, ui.ctx());
        crate::draft2d_sim::draw(app, &painter, &|p| m.to_screen(p), px);
    }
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
    DIM_STYLE.with(|s| *s.borrow_mut() = page.dim_style_or_default());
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
                let still = scr.iter().all(|p| p.distance(scr[0]) < 0.5);
                if *cut && still && !scr.is_empty() {
                    // A drilled hole seen from above: a ring and a cross.
                    let colour = OP_COLOURS[i % OP_COLOURS.len()];
                    painter.circle_stroke(scr[0], 5.0, Stroke::new(1.6, colour));
                    painter.line_segment([scr[0] - vec2(7.0, 0.0), scr[0] + vec2(7.0, 0.0)], Stroke::new(1.0, colour));
                    painter.line_segment([scr[0] - vec2(0.0, 7.0), scr[0] + vec2(0.0, 7.0)], Stroke::new(1.0, colour));
                } else if *cut {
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
                || matches!(
                    t.kind,
                    ToolKind::Trim | ToolKind::Extend | ToolKind::Fillet | ToolKind::Chamfer | ToolKind::Lengthen | ToolKind::MatchProp
                )
                || (t.kind == ToolKind::Break && t.picks.is_empty() && t.mode.is_empty())
                || (t.kind == ToolKind::Pedit && (t.picks.is_empty() || t.mode == "J"))
                || (t.kind == ToolKind::Offset && t.picks.is_empty())
        });
        if picking {
            painter.rect_stroke(Rect::from_center_size(at, vec2(9.0, 9.0)), 0.0, cross, egui::StrokeKind::Middle);
        }
        if let Some(k) = snap {
            draw_snap(&painter, at, k);
            let name = snap_name(k);
            painter.text(at + vec2(10.0, 10.0), egui::Align2::LEFT_TOP, name, egui::FontId::proportional(12.0), Color32::from_rgb(255, 200, 40));
        }
        // Quick measure: the size of the object under the cursor.
        if app.draft2d.quick
            && let Some(e) = hovered.as_deref().and_then(|id| page.entity(id))
        {
            let r3 = |v: f64| trim_num((v * 1000.0).round() / 1000.0);
            let info = match &e.shape {
                Shape::Line { a, b } => format!("L {}   < {}°", r3(a.dist(*b)), r3((b.y - a.y).atan2(b.x - a.x).to_degrees())),
                Shape::Circle { r, .. } => format!("Ø {}   R {}", r3(2.0 * r), r3(*r)),
                Shape::Arc { r, start, end, .. } => {
                    let sweep = (end - start).rem_euclid(360.0);
                    format!("R {}   {}°   L {}", r3(*r), r3(sweep), r3(r * sweep.to_radians()))
                }
                other => match draft2d::area(other) {
                    Some((a, p)) => format!("Area {}   Perimeter {}", r3(a), r3(p)),
                    None => describe(other),
                },
            };
            let pos = at + vec2(14.0, -30.0);
            let galley = painter.layout_no_wrap(info, egui::FontId::monospace(13.0), Color32::from_rgb(20, 20, 20));
            painter.rect_filled(Rect::from_min_size(pos - vec2(4.0, 2.0), galley.size() + vec2(8.0, 4.0)), 3.0, Color32::from_rgb(255, 210, 80));
            painter.galley(pos, galley, Color32::from_rgb(20, 20, 20));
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
    let in_3d = app.draft2d.sim.as_ref().is_some_and(|s| s.view3d);
    let vis = visible_rect(app, rect);
    let (bar, _, view) = crate::draft2d_sim::layout(vis);
    // The setup alone has no control's screen: the view takes the width.
    let view = if app.draft2d.sim.as_ref().is_some_and(|s| s.setup_only && s.manual.is_none()) {
        egui::Rect::from_min_max(egui::pos2(vis.min.x, bar.max.y + 4.0), vis.max)
    } else {
        view
    };
    crate::draft2d_sim::draw_3d(app, ui, view);
    crate::draft2d_sim::controls(app, ui, vis);
    if !in_3d {
        handle_pointer(app, ui, &response, &m, &painter, raw, hovered, hot_grip);
    }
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
                    .is_some_and(|t| !t.selecting && !matches!(t.kind, ToolKind::Erase | ToolKind::Explode | ToolKind::List | ToolKind::Join));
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
                || matches!(
                    t.kind,
                    ToolKind::Trim | ToolKind::Extend | ToolKind::Fillet | ToolKind::Chamfer | ToolKind::Lengthen | ToolKind::MatchProp
                )
                || (t.kind == ToolKind::Break && t.picks.is_empty() && t.mode.is_empty())
                || (t.kind == ToolKind::Pedit && (t.picks.is_empty() || t.mode == "J"))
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
    // The first log line stops short of the status on its right.
    let status_w = 440.0_f32.min(area.width() * 0.5);
    for (i, l) in shown.iter().enumerate() {
        let right = if i == 0 { area.max.x - status_w } else { area.max.x - 8.0 };
        let clip = Rect::from_min_max(area.min, pos2(right.max(area.min.x + 40.0), area.max.y));
        painter.with_clip_rect(clip).text(
            pos2(area.min.x + 8.0, area.min.y + 4.0 + line_h * i as f32),
            egui::Align2::LEFT_TOP,
            l,
            font.clone(),
            Color32::from_gray(170),
        );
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
                i.modifiers.command && i.key_pressed(egui::Key::Num1),
            ),
            (i.key_pressed(egui::Key::ArrowUp), i.key_pressed(egui::Key::ArrowDown)),
        )
    });
    let (esc, [f3, f8, f10, f1], del, (undo, redo, all, props), (up, down)) = keys;
    // Ctrl+1: the Properties palette (with the layers) shown or hidden.
    if props {
        app.draft2d.panel_open = !app.draft2d.panel_open;
    }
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
    // While the simulation runs in 3D the control's screen takes the right side.
    if !app.draft2d.panel_open || app.draft2d.sim.as_ref().is_some_and(|s| s.view3d && (!s.setup_only || s.manual.is_some())) {
        app.draft2d.panel_rect = None;
        return;
    }
    let shown = Container::new(ui.ctx(), Surface::Panel)
        .edge("sc_draft2d_layers", Edge::Right)
        .default_size(330.0)
        .size_range(220.0..=480.0)
        .resizable(true)
        .frame(Container::new(ui.ctx(), Surface::Panel).edge_frame(crate::theme::Tokens::get().panel).inner_margin(10))
        .show(ui, |ui| {
            crate::ui_kit::scope(ui, |ui| {
                egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| layers_ui(app, ui));
            });
        });
    app.draft2d.panel_rect = Some(shown.response.rect);
}

fn layers_ui(app: &mut SolveApp, ui: &mut egui::Ui) {
    // Manufacture shows only CAM; 2D drafting only the page's layers.
    if cam_mode(app) {
        cam_ui(app, ui);
        return;
    }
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
            && let Some(e) = page.entity(one).cloned()
        {
            properties_ui(app, ui, &e);
        }
    }
    ui.separator();
    ui.small("Typed points: x,y   @dx,dy   @length<angle   or a length along the cursor.");
    ui.small("Enter or Space repeats the last command; Esc cancels; F3 snaps, F8 ortho, F10 polar; HELP lists the commands.");
    ui.small("Click an object to select it; click a blue grip to stretch it, or drag the object to move it. Text codes: %%c Ø  %%d °  %%p ±");
}

/// The Properties palette for one object: its colour and its geometry, typed in.
fn properties_ui(app: &mut SolveApp, ui: &mut egui::Ui, e: &draft2d::DraftEntity) {
    ui.strong("Properties");
    ui.label(describe(&e.shape));
    let mut shape = e.shape.clone();
    let mut changed = false;
    let mut color: Option<Option<u8>> = None;
    egui::Grid::new(("draft2d_props", e.id.as_str())).num_columns(2).min_col_width(130.0).spacing([8.0, 3.0]).show(ui, |ui| {
        let by_layer = e.color.is_none();
        ui.label("Colour");
        ui.horizontal(|ui| {
            if ui.selectable_label(by_layer, "ByLayer").clicked() && !by_layer {
                color = Some(None);
            }
            let mut c = i32::from(e.color.unwrap_or(7));
            if ui.add(egui::DragValue::new(&mut c).range(1..=255)).changed() {
                color = Some(Some(c.clamp(1, 255) as u8));
            }
            let (r, painter) = ui.allocate_painter(vec2(14.0, 14.0), Sense::hover());
            painter.rect_filled(r.rect, 2.0, aci(app.session.doc.draft2d.color_of(e)));
        });
        ui.end_row();
        let big = 1e7;
        let mut num = |ui: &mut egui::Ui, key: &str, label: &str, v: &mut f64, lo: f64| {
            if let Some(x) = value_row(ui, ("draft2d_prop", e.id.as_str(), key), label, *v, lo..=big, 0.1) {
                *v = x;
                changed = true;
            }
        };
        match &mut shape {
            Shape::Line { a, b } => {
                num(ui, "ax", "Start X", &mut a.x, -big);
                num(ui, "ay", "Start Y", &mut a.y, -big);
                num(ui, "bx", "End X", &mut b.x, -big);
                num(ui, "by", "End Y", &mut b.y, -big);
                let (a0, b0) = (*a, *b);
                let mut len = a0.dist(b0);
                num(ui, "len", "Length", &mut len, 0.001);
                if (len - a0.dist(b0)).abs() > 1e-12 && a0.dist(b0) > 1e-9 {
                    *b = a0 + (b0 - a0) * (len / a0.dist(b0));
                }
                ui.label("Angle");
                ui.label(format!("{}°", trim_num(((b0 - a0).angle().to_degrees() * 1000.0).round() / 1000.0)));
                ui.end_row();
            }
            Shape::Circle { c, r } => {
                num(ui, "cx", "Centre X", &mut c.x, -big);
                num(ui, "cy", "Centre Y", &mut c.y, -big);
                num(ui, "r", "Radius", r, 0.001);
                let mut d = *r * 2.0;
                num(ui, "d", "Diameter", &mut d, 0.002);
                if (d - *r * 2.0).abs() > 1e-12 {
                    *r = d / 2.0;
                }
            }
            Shape::Arc { c, r, start, end } => {
                num(ui, "cx", "Centre X", &mut c.x, -big);
                num(ui, "cy", "Centre Y", &mut c.y, -big);
                num(ui, "r", "Radius", r, 0.001);
                num(ui, "s", "Start angle", start, -big);
                num(ui, "e", "End angle", end, -big);
            }
            Shape::Text { at, height, angle, text } => {
                num(ui, "x", "X", &mut at.x, -big);
                num(ui, "y", "Y", &mut at.y, -big);
                num(ui, "h", "Height", height, 0.01);
                num(ui, "a", "Rotation", angle, -big);
                ui.label("Contents");
                let mut t = text.clone();
                if ui.text_edit_singleline(&mut t).lost_focus() && t != *text {
                    *text = t;
                    changed = true;
                }
                ui.end_row();
            }
            Shape::Polyline { closed, pts } => {
                ui.label("Closed");
                if ui.checkbox(closed, "").changed() {
                    changed = true;
                }
                ui.end_row();
                ui.label("Vertices");
                ui.label(pts.len().to_string());
                ui.end_row();
            }
            Shape::Dim { text, .. } => {
                ui.label("Text override");
                let mut t = text.clone();
                if ui.text_edit_singleline(&mut t).lost_focus() && t != *text {
                    *text = t;
                    changed = true;
                }
                ui.end_row();
            }
            Shape::Hatch { scale, angle, .. } => {
                num(ui, "sc", "Scale", scale, 0.01);
                num(ui, "an", "Angle", angle, -big);
            }
            Shape::Ellipse { c, major, ratio } => {
                num(ui, "cx", "Centre X", &mut c.x, -big);
                num(ui, "cy", "Centre Y", &mut c.y, -big);
                let mut a = major.len();
                num(ui, "ma", "Major radius", &mut a, 0.001);
                let mut b = major.len() * *ratio;
                num(ui, "mi", "Minor radius", &mut b, 0.001);
                if (a - major.len()).abs() > 1e-12 || (b - major.len() * *ratio).abs() > 1e-12 {
                    if let Some(u) = major.normalized() {
                        *major = u * a.max(b);
                    }
                    *ratio = (a.min(b) / a.max(b).max(1e-9)).clamp(1e-6, 1.0);
                }
            }
            Shape::Spline { closed, pts } => {
                ui.label("Closed");
                if ui.checkbox(closed, "").changed() {
                    changed = true;
                }
                ui.end_row();
                ui.label("Fit points");
                ui.label(pts.len().to_string());
                ui.end_row();
            }
            Shape::Insert { block, at, scale, angle, .. } => {
                ui.label("Block");
                ui.label(block.as_str());
                ui.end_row();
                num(ui, "x", "X", &mut at.x, -big);
                num(ui, "y", "Y", &mut at.y, -big);
                num(ui, "s", "Scale", scale, 0.0001);
                num(ui, "a", "Rotation", angle, -big);
            }
        }
    });
    if let Some(c) = color {
        run(app, "draft2d.set", json!({"ids": [e.id.clone()], "color": c}));
    }
    if changed
        && shape.valid()
        && let Ok(v) = serde_json::to_value(&shape)
    {
        run(app, "draft2d.edit", json!({"id": e.id, "shape": v}));
    }
}

fn describe(s: &Shape) -> String {
    match s {
        Shape::Line { a, b } => format!("Line, length {}, angle {}°", trim_num(a.dist(*b)), trim_num((*b - *a).angle().to_degrees())),
        Shape::Circle { c, r } => format!("Circle at {}, {}, diameter {}", trim_num(c.x), trim_num(c.y), trim_num(2.0 * r)),
        Shape::Arc { r, start, end, .. } => format!("Arc, radius {}, from {}° to {}°", trim_num(*r), trim_num(*start), trim_num(*end)),
        Shape::Polyline { pts, closed } => format!("Polyline, {} points{}", pts.len(), if *closed { ", closed" } else { "" }),
        Shape::Text { text, height, .. } => format!("Text \"{text}\", height {}", trim_num(*height)),
        Shape::Dim { .. } => format!("Dimension {}", trim_num(s.measured().unwrap_or(0.0))),
        Shape::Hatch { loops, pattern, scale, .. } => format!("Hatch {pattern}, scale {}, {} boundary loop(s)", trim_num(*scale), loops.len()),
        Shape::Ellipse { major, ratio, .. } => format!("Ellipse, axes {} × {}", trim_num(2.0 * major.len()), trim_num(2.0 * major.len() * ratio)),
        Shape::Spline { pts, closed } => format!("Spline, {} fit points{}", pts.len(), if *closed { ", closed" } else { "" }),
        Shape::Insert { block, scale, angle, shapes, .. } => {
            format!("Block \"{block}\" ({} objects), scale {}, rotation {}°", shapes.len(), trim_num(*scale), trim_num(*angle))
        }
    }
}

/// Paper sizes (landscape, mm).
const PAPERS: [(&str, f64, f64); 5] = [("A4", 297.0, 210.0), ("A3", 420.0, 297.0), ("A2", 594.0, 420.0), ("A1", 841.0, 594.0), ("A0", 1189.0, 841.0)];

/// Standard drawing scales (paper mm for one model mm), largest first.
const SCALES: [f64; 14] = [10.0, 5.0, 2.0, 1.0, 0.5, 0.4, 0.2, 0.1, 0.05, 0.04, 0.02, 0.01, 0.005, 0.002];

/// How a plot is set: paper, portrait or not, the scale (0: the largest standard one that fits),
/// the part of the page (None: everything drawn) and the title.
#[derive(Clone, Debug)]
pub struct PlotSettings {
    pub paper: String,
    pub portrait: bool,
    pub scale: f64,
    pub window: Option<(Vec2, Vec2)>,
    pub title: String,
    /// In the layers' colours (else black, as monochrome plotting does).
    pub color: bool,
}

/// "1:2", "2:1", "1:1".
fn scale_name(k: f64) -> String {
    if k >= 1.0 { format!("{}:1", trim_num(k)) } else { format!("1:{}", trim_num((1.0 / k * 1000.0).round() / 1000.0)) }
}

/// PLOT: the page (or a window of it) on paper with a border and a title block, to scale, as a
/// vector PDF. Returns the PDF and the scale used.
pub fn plot_pdf(page: &Draft2d, set: &PlotSettings) -> Result<(Vec<u8>, f64), String> {
    use std::fmt::Write as _;
    let (_, w0, h0) = PAPERS.iter().copied().find(|p| p.0.eq_ignore_ascii_case(&set.paper)).ok_or("paper must be A4, A3, A2, A1 or A0")?;
    let (pw, ph) = if set.portrait { (h0, w0) } else { (w0, h0) };
    let (lo, hi) = set.window.or_else(|| page.extents()).ok_or("there is nothing drawn to plot")?;
    let (lo, hi) = (Vec2::new(lo.x.min(hi.x), lo.y.min(hi.y)), Vec2::new(lo.x.max(hi.x), lo.y.max(hi.y)));
    // The border 10 mm in (20 on the left, for binding); the title block in its bottom right corner.
    let (bx0, by0, bx1, by1) = (20.0, 10.0, pw - 10.0, ph - 10.0);
    let (tw, th) = (180.0_f64.min(bx1 - bx0), 32.0);
    // The drawing goes in the border above the title block's height (and a margin).
    let (ax0, ay0, ax1, ay1) = (bx0 + 8.0, by0 + th + 8.0, bx1 - 8.0, by1 - 8.0);
    let (aw, ah) = (ax1 - ax0, ay1 - ay0);
    let (mw, mh) = ((hi.x - lo.x).max(1e-6), (hi.y - lo.y).max(1e-6));
    let k = if set.scale > 0.0 && set.scale.is_finite() {
        set.scale
    } else {
        SCALES.iter().copied().find(|k| mw * k <= aw && mh * k <= ah).unwrap_or(SCALES[SCALES.len() - 1])
    };
    let mid = (lo + hi) * 0.5;
    let (cx, cy) = ((ax0 + ax1) / 2.0, (ay0 + ay1) / 2.0);
    let to = |p: Vec2| -> (f64, f64) { (cx + (p.x - mid.x) * k, cy + (p.y - mid.y) * k) };
    let mut c = String::new();
    let mm = 72.0 / 25.4;
    let _ = writeln!(c, "{mm:.5} 0 0 {mm:.5} 0 0 cm 1 J 1 j");
    // Only what is inside the drawing area.
    let _ = writeln!(c, "q {ax0:.3} {ay0:.3} {aw:.3} {ah:.3} re W n");
    let style = page.dim_style_or_default();
    let rgb = |n: u8| -> (f32, f32, f32) {
        if !set.color {
            return (0.0, 0.0, 0.0);
        }
        let col = aci(n);
        // White and the near-white of the screen print black.
        if col.r() > 200 && col.g() > 200 && col.b() > 200 {
            (0.0, 0.0, 0.0)
        } else {
            (f32::from(col.r()) / 255.0, f32::from(col.g()) / 255.0, f32::from(col.b()) / 255.0)
        }
    };
    let text_op = |c: &mut String, at: (f64, f64), size: f64, angle: f64, text: &str, (r, g, b): (f32, f32, f32), centred: bool| {
        let text = symbols(text);
        if crate::drawing_workspace::pdf_has_thai(&text) {
            if let Some((hex, w)) = crate::drawing_workspace::pdf_thai_run(&text, size as f32) {
                let w = if centred { w } else { 0.0 };
                let _ = writeln!(
                    c,
                    "BT {r:.3} {g:.3} {b:.3} rg /F2 {size:.3} Tf {} <{hex}> Tj ET",
                    crate::drawing_workspace::pdf_text_place(pos2(at.0 as f32, at.1 as f32), w, angle as f32)
                );
            }
            return;
        }
        let mut esc = String::new();
        for ch in text.chars() {
            let b = if (ch as u32) < 256 { ch as u32 as u8 } else { b'?' };
            match b {
                b'(' | b')' | b'\\' => {
                    esc.push('\\');
                    esc.push(b as char);
                }
                32..=126 => esc.push(b as char),
                _ => {
                    let _ = write!(esc, "\\{b:03o}");
                }
            }
        }
        let w = if centred { size * 0.5 * text.chars().count() as f64 } else { 0.0 };
        let _ = writeln!(
            c,
            "BT {r:.3} {g:.3} {b:.3} rg /F1 {size:.3} Tf {} ({esc}) Tj ET",
            crate::drawing_workspace::pdf_text_place(pos2(at.0 as f32, at.1 as f32), w as f32, angle as f32)
        );
    };
    let path = |c: &mut String, pts: &[Vec2]| {
        for (i, p) in pts.iter().enumerate() {
            let (x, y) = to(*p);
            let _ = writeln!(c, "{x:.3} {y:.3} {}", if i == 0 { "m" } else { "l" });
        }
    };
    for e in page.entities.iter().filter(|e| page.shown(e)).take(200_000) {
        let col = rgb(page.color_of(e));
        let layer = page.layer(&e.layer);
        let dash = match layer.map_or("continuous", |l| l.linetype.as_str()) {
            "dashed" | "hidden" => "[2 1] 0 d",
            "center" => "[6 1.2 1 1.2] 0 d",
            _ => "[] 0 d",
        };
        let width = if e.layer == "DIM" || e.layer == "CENTER" || e.layer == "HIDDEN" { 0.18 } else { 0.35 };
        for sh in e.shape.world() {
            match &sh {
                Shape::Text { at, height, angle, text } => text_op(&mut c, to(*at), height * k, *angle, text, col, false),
                Shape::Dim { text, .. } => {
                    let Some(l) = draft2d::dim_layout(&sh) else { continue };
                    let _ = writeln!(c, "q {:.3} {:.3} {:.3} RG 0.18 w [] 0 d", col.0, col.1, col.2);
                    for (a, b) in &l.lines {
                        path(&mut c, &[*a, *b]);
                    }
                    let _ = writeln!(c, "S Q");
                    // Arrows and text keep their paper size (DIMSTYLE), whatever the scale.
                    let ar = style.arrow / k;
                    for (tip, dir) in &l.arrows {
                        let (b, n) = (*tip - *dir * ar, dir.perp() * (ar / 3.0));
                        let _ = writeln!(c, "q {:.3} {:.3} {:.3} rg", col.0, col.1, col.2);
                        path(&mut c, &[*tip, b + n, b - n]);
                        let _ = writeln!(c, "h f Q");
                    }
                    let value = solidcraft_engine::cmd::draft2d::dim_text_with(&sh, text, style.decimals);
                    let mut ang = l.text_dir.angle().to_degrees();
                    if !(-90.0..=90.0).contains(&ang) {
                        ang += 180.0;
                    }
                    let (x, y) = to(l.text_at);
                    let up = Vec2::from_angle(ang.to_radians()).perp() * 0.8;
                    text_op(&mut c, (x + up.x, y + up.y), style.text, ang, &value, col, true);
                }
                Shape::Hatch { pattern, .. } => {
                    let _ = writeln!(c, "q {:.3} {:.3} {:.3} RG 0.13 w [] 0 d", col.0, col.1, col.2);
                    let gap = if pattern == "SOLID" { Some(0.3 / k) } else { None };
                    for (a, b) in draft2d::hatch_lines(&sh, gap).into_iter().take(50_000) {
                        path(&mut c, &[a, b]);
                    }
                    let _ = writeln!(c, "S Q");
                }
                other => {
                    let pts = draft2d::sample(other);
                    if pts.len() < 2 {
                        continue;
                    }
                    let _ = writeln!(c, "q {:.3} {:.3} {:.3} RG {width} w {dash}", col.0, col.1, col.2);
                    path(&mut c, &pts);
                    let closed = matches!(other, Shape::Polyline { closed: true, .. } | Shape::Spline { closed: true, .. });
                    let _ = writeln!(c, "{} Q", if closed { "s" } else { "S" });
                }
            }
        }
    }
    let _ = writeln!(c, "Q");
    // The border and the title block.
    let _ = writeln!(c, "q 0 0 0 RG 0.5 w [] 0 d {bx0:.3} {by0:.3} {:.3} {:.3} re S", bx1 - bx0, by1 - by0);
    let (tx0, ty0) = (bx1 - tw, by0);
    let _ = writeln!(c, "{tx0:.3} {ty0:.3} {tw:.3} {th:.3} re S");
    let rows = [ty0 + th * 0.5];
    for y in rows {
        let _ = writeln!(c, "{tx0:.3} {y:.3} m {bx1:.3} {y:.3} l S");
    }
    for x in [tx0 + tw * 0.55, tx0 + tw * 0.75] {
        let _ = writeln!(c, "{x:.3} {ty0:.3} m {x:.3} {:.3} l S", ty0 + th * 0.5);
    }
    let _ = writeln!(c, "Q");
    let black = (0.0, 0.0, 0.0);
    let small = 2.2;
    let title = if set.title.trim().is_empty() { "Untitled".to_string() } else { set.title.clone() };
    text_op(&mut c, (tx0 + 3.0, ty0 + th - 5.0), small, 0.0, "TITLE", black, false);
    text_op(&mut c, (tx0 + 3.0, ty0 + th * 0.5 + 4.0), 6.0, 0.0, &title, black, false);
    let date = chrono_free_date();
    let cells =
        [("SCALE", scale_name(k)), ("PAPER", format!("{}{}", set.paper.to_uppercase(), if set.portrait { " portrait" } else { "" })), ("DATE", date)];
    let xs = [tx0, tx0 + tw * 0.55, tx0 + tw * 0.75];
    for ((label, value), x) in cells.iter().zip(xs) {
        text_op(&mut c, (x + 3.0, ty0 + th * 0.5 - 5.0), small, 0.0, label, black, false);
        text_op(&mut c, (x + 3.0, ty0 + 5.0), 4.0, 0.0, value, black, false);
    }
    text_op(&mut c, (bx1 - 30.0, by0 - 5.5), small, 0.0, "DraftNew", (0.45, 0.45, 0.45), false);
    let pdf = crate::drawing_workspace::pdf_document(&[crate::drawing_workspace::PdfPage {
        content: c,
        w: (pw * mm) as f32,
        h: (ph * mm) as f32,
        images: Vec::new(),
    }]);
    Ok((pdf, k))
}

/// Today's date (UTC) as YYYY-MM-DD, without a date library.
pub(crate) fn chrono_free_date() -> String {
    let secs = web_time::SystemTime::now().duration_since(web_time::UNIX_EPOCH).map_or(0, |d| d.as_secs()) as i64;
    let days = secs.div_euclid(86_400);
    // Civil from days (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}")
}

/// The side a FROM3D view looks from, by its typed word.
fn view_word(v: &str) -> &'static str {
    match v {
        "F" | "FRONT" => "front",
        "R" | "RIGHT" => "right",
        "L" | "LEFT" => "left",
        "B" | "BACK" => "back",
        "BO" | "BOTTOM" => "bottom",
        _ => "top",
    }
}

/// DIMSTYLE: change what `p` gives and say what the style is now.
fn dimstyle_say(app: &mut SolveApp, p: Value) {
    if let Some(r) = run(app, "draft2d.dimstyle", p) {
        let st = &r["style"];
        say(app, format!("DIMSTYLE  text {}  arrow {}  decimals {}  baseline spacing {}", st["text"], st["arrow"], st["decimals"], st["baseline"]));
    }
}

/// PLOT typed: "PLOT [A4…A0] [P] [1:N | N:1 | FIT]", then where to save the PDF.
fn plot(app: &mut SolveApp, words: &[&str]) {
    let mut set = PlotSettings { paper: "A3".into(), portrait: false, scale: 0.0, window: None, title: app.session.doc.name.clone(), color: false };
    for w in words {
        let w = w.to_ascii_uppercase();
        if PAPERS.iter().any(|p| p.0 == w) {
            set.paper = w;
        } else if w == "P" || w == "PORTRAIT" {
            set.portrait = true;
        } else if w == "COLOR" || w == "COLOUR" {
            set.color = true;
        } else if w == "FIT" {
            set.scale = 0.0;
        } else if let Some((a, b)) = w.split_once(':')
            && let (Some(a), Some(b)) = (number(a), number(b))
            && a > 0.0
            && b > 0.0
        {
            set.scale = a / b;
        }
    }
    match plot_pdf(&app.session.doc.draft2d, &set) {
        Err(e) => say(app, format!("PLOT  {e}")),
        Ok((bytes, k)) => {
            say(
                app,
                format!(
                    "PLOT  {} {} at {}: choose where to save the PDF  (PLOT A4 P 1:2 COLOR sets paper, portrait, scale, colour)",
                    set.paper,
                    if set.portrait { "portrait" } else { "landscape" },
                    scale_name(k)
                ),
            );
            let name = format!("{}-2d.pdf", app.session.doc.name);
            app.pick_save(&name, &["pdf"], move |app, path| {
                let Some(path) = path else { return };
                match solidcraft_engine::io::vfs::write(&path, &bytes) {
                    Ok(()) => app.set_status(format!("Plotted to {path}"), false),
                    Err(e) => app.set_status(format!("Could not save the PDF: {e}"), true),
                }
            });
        }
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
    if let Some(v) = value_row(ui, ("cam_value", index, key), label, value, range, speed) {
        run(app, "cam.edit", json!({"index": index, key: v}));
    }
}

/// A labelled number in a grid row; the new value once typing ends or a drag stops (so a change
/// is one undo step).
fn value_row(
    ui: &mut egui::Ui,
    salt: impl std::hash::Hash + std::fmt::Debug,
    label: &str,
    value: f64,
    range: std::ops::RangeInclusive<f64>,
    speed: f64,
) -> Option<f64> {
    let id = egui::Id::new(salt);
    let mut v: f64 = ui.data(|d| d.get_temp(id)).unwrap_or(value);
    ui.label(label);
    let r = ui.add(egui::DragValue::new(&mut v).range(range).speed(speed).max_decimals(3));
    ui.end_row();
    if r.dragged() || r.has_focus() {
        ui.data_mut(|d| d.insert_temp(id, v));
    } else {
        ui.data_mut(|d| d.remove::<f64>(id));
    }
    ((r.drag_stopped() || r.lost_focus() || (r.changed() && !r.dragged() && !r.has_focus())) && (v - value).abs() > 1e-12).then_some(v)
}

/// The machine and spindle, the material, and the tool library, as other CAM programs keep them.
fn library_ui(app: &mut SolveApp, ui: &mut egui::Ui) {
    use solidcraft_engine::doc::cam_tools::{SPINDLES, ToolType};
    use solidcraft_engine::doc::cam2d::Material;
    let page = app.session.doc.draft2d.clone();
    let mach = page.machine_or_default();
    egui::CollapsingHeader::new(format!("Machine: {}  ({}, {} rpm)", mach.name, mach.spindle, trim_num(mach.max_rpm))).id_salt("cam_machine").show(
        ui,
        |ui| {
            let mut change: Option<Value> = None;
            egui::Grid::new("cam_machine_grid").num_columns(2).min_col_width(130.0).spacing([8.0, 3.0]).show(ui, |ui| {
                ui.label("Hold with");
                {
                    use crate::draft2d_sim::Hold;
                    let now = app.draft2d.cam_hold;
                    let name = |h: Hold| match h {
                        Hold::Auto => "Auto (vise, or clamps for a cut through)",
                        Hold::Vise => "Vise",
                        Hold::Clamps => "Strap clamps",
                    };
                    egui::ComboBox::from_id_salt("cam_hold").selected_text(name(now)).show_ui(ui, |ui| {
                        for h in [Hold::Auto, Hold::Vise, Hold::Clamps] {
                            ui.selectable_value(&mut app.draft2d.cam_hold, h, name(h));
                        }
                    });
                }
                ui.end_row();
                ui.label("Spindle");
                egui::ComboBox::from_id_salt("cam_spindle").selected_text(&mach.spindle).show_ui(ui, |ui| {
                    for sp in SPINDLES {
                        if ui.selectable_label(mach.spindle == sp, sp).clicked() {
                            change = Some(json!({"spindle": sp}));
                        }
                    }
                });
                ui.end_row();
                ui.label("Material");
                let mat = page.material.unwrap_or_default();
                egui::ComboBox::from_id_salt("cam_page_material").selected_text(mat.label()).show_ui(ui, |ui| {
                    for m in Material::ALL {
                        if ui.selectable_label(mat == m, m.label()).clicked() {
                            change = Some(json!({"material": m}));
                        }
                    }
                });
                ui.end_row();
                for (key, label, v, hi, sp) in [
                    ("max_rpm", "Spindle max (rpm)", mach.max_rpm, 100_000.0, 50.0),
                    ("max_feed", "Max feed (mm/min)", mach.max_feed, 100_000.0, 50.0),
                    ("rapid", "Rapid (mm/min)", mach.rapid, 200_000.0, 100.0),
                    ("tool_change", "Tool change (s)", mach.tool_change, 600.0, 0.5),
                ] {
                    if let Some(x) = value_row(ui, ("cam_mach", key), label, v, 1.0..=hi, sp) {
                        change = Some(json!({key: x}));
                    }
                }
            });
            if let Some(c) = change {
                run(app, "cam.machine", c);
            }
        },
    );
    let lib = page.tool_library();
    let open = std::mem::take(&mut app.draft2d.cam_lib_open).then_some(true);
    egui::CollapsingHeader::new(format!("Tool library ({} tools)", lib.len())).id_salt("cam_library").open(open).show(ui, |ui| {
        let sel = app.draft2d.cam_tool_sel.filter(|n| lib.iter().any(|t| t.number == *n));
        egui::ScrollArea::vertical().id_salt("cam_lib_scroll").max_height(180.0).show(ui, |ui| {
            for t in &lib {
                let text = format!("T{:<3} {}", t.number, t.name);
                if ui.selectable_label(sel == Some(t.number), egui::RichText::new(text).monospace().small()).clicked() {
                    app.draft2d.cam_tool_sel = Some(t.number);
                }
            }
        });
        ui.horizontal(|ui| {
            egui::ComboBox::from_id_salt("cam_new_kind").selected_text(app.draft2d.cam_new_kind.label()).show_ui(ui, |ui| {
                for k in ToolType::ALL {
                    ui.selectable_value(&mut app.draft2d.cam_new_kind, k, k.label());
                }
            });
            ui.add(egui::DragValue::new(&mut app.draft2d.cam_new_dia).range(0.1..=500.0).speed(0.1).prefix("Ø"));
            if ui.button("Add tool").clicked() {
                let kind = app.draft2d.cam_new_kind.id();
                if let Some(r) = run(app, "cam.tool_set", json!({"tool": {"kind": kind, "diameter": app.draft2d.cam_new_dia}})) {
                    app.draft2d.cam_tool_sel =
                        r["tools"].as_array().and_then(|a| a.iter().filter_map(|t| t["number"].as_u64()).max()).map(|n| n as u32);
                }
            }
        });
        let Some(t) = sel.and_then(|n| lib.iter().find(|t| t.number == n)).cloned() else {
            ui.small("Click a tool to change it.");
            return;
        };
        ui.separator();
        ui.strong(format!("T{}  {}", t.number, t.kind.label()));
        let mut change: Option<Value> = None;
        let mut name = t.name.clone();
        if ui.add(egui::TextEdit::singleline(&mut name).hint_text("Name")).lost_focus() && name != t.name {
            change = Some(json!({"name": name}));
        }
        egui::Grid::new("cam_tool_grid").num_columns(2).min_col_width(130.0).spacing([8.0, 3.0]).show(ui, |ui| {
            let mut rows: Vec<(&str, &str, f64, f64, f64)> =
                vec![("number", "Tool number T", f64::from(t.number), 999.0, 0.1), ("diameter", "Diameter (mm)", t.diameter, 1000.0, 0.05)];
            if matches!(t.kind, ToolType::BullMill | ToolType::Turning) {
                rows.push(("corner_radius", "Corner / nose radius", t.corner_radius, 50.0, 0.05));
            }
            if !matches!(t.kind, ToolType::Laser | ToolType::Plasma | ToolType::Turning) {
                rows.push(("flutes", "Flutes", f64::from(t.flutes), 100.0, 0.1));
                rows.push(("flute_length", "Flute length (mm)", t.flute_length, 1000.0, 0.5));
                rows.push(("stickout", "Out of holder (mm)", t.stickout, 1000.0, 0.5));
            }
            if matches!(t.kind, ToolType::Drill | ToolType::SpotDrill | ToolType::ChamferMill) {
                rows.push(("tip_angle", "Point angle (°)", t.tip_angle, 180.0, 1.0));
            }
            if t.kind == ToolType::Tap {
                rows.push(("pitch", "Pitch (mm)", t.pitch, 20.0, 0.05));
            }
            rows.push(("holder_diameter", "Holder Ø (mm)", t.holder_diameter, 1000.0, 0.5));
            rows.push(("holder_length", "Holder length (mm)", t.holder_length, 1000.0, 0.5));
            rows.push(("vc", "Cutting speed Vc (0: table)", t.vc, 2000.0, 1.0));
            rows.push(("fz", "Feed a tooth (0: table)", t.fz, 10.0, 0.001));
            for (key, label, v, hi, sp) in rows {
                if let Some(x) = value_row(ui, ("cam_tool", t.number, key), label, v, 0.0..=hi, sp) {
                    let x = if matches!(key, "number" | "flutes") { x.round() } else { x };
                    change = Some(json!({key: x}));
                }
            }
            ui.label("Grade");
            let carbide = t.grade == solidcraft_engine::doc::cam_tools::Grade::Carbide;
            ui.horizontal(|ui| {
                if ui.selectable_label(carbide, "Carbide").clicked() && !carbide {
                    change = Some(json!({"grade": "carbide"}));
                }
                if ui.selectable_label(!carbide, "HSS").clicked() && carbide {
                    change = Some(json!({"grade": "hss"}));
                }
            });
            ui.end_row();
        });
        let mat = page.material.unwrap_or_default();
        let sp = solidcraft_engine::doc::cam_tools::speeds(&t, mat, &mach);
        ui.small(if t.kind == ToolType::Tap {
            format!(
                "{}: S{} F{} (pitch {} × rpm), tap drill Ø{}",
                mat.label(),
                sp.rpm,
                sp.feed,
                trim_num(t.pitch),
                trim_num(solidcraft_engine::doc::cam_tools::tap_drill(t.diameter, t.pitch))
            )
        } else if t.kind == ToolType::Turning {
            format!("{}: G96 S{} (m/min), F{} mm/rev", mat.label(), sp.rpm, sp.feed)
        } else {
            format!("{}: Vc {} m/min → S{}, fz {} → F{}", mat.label(), trim_num(sp.vc), sp.rpm, trim_num(sp.fz), sp.feed)
        });
        ui.horizontal(|ui| {
            if ui.small_button("Remove tool").clicked() {
                run(app, "cam.tool_remove", json!({"number": t.number}));
                app.draft2d.cam_tool_sel = None;
            }
        });
        if let Some(mut c) = change {
            let renumber = c.get("number").and_then(Value::as_f64).map(|n| n as u32).filter(|n| *n != t.number);
            match renumber {
                // A new number: the tool moves there (unless that number is taken).
                Some(n) if lib.iter().any(|x| x.number == n) => say(app, format!("CAM  T{n} is taken: remove it first or pick another number")),
                Some(n) => {
                    let mut moved = serde_json::to_value(&t).unwrap_or(Value::Null);
                    if let Some(o) = moved.as_object_mut() {
                        o.insert("number".into(), json!(n));
                    }
                    if run(app, "cam.tool_set", json!({"tool": moved})).is_some() {
                        run(app, "cam.tool_remove", json!({"number": t.number}));
                        app.draft2d.cam_tool_sel = Some(n);
                    }
                }
                None => {
                    if let Some(o) = c.as_object_mut() {
                        o.insert("number".into(), json!(t.number));
                    }
                    run(app, "cam.tool_set", json!({"tool": c}));
                }
            }
        }
    });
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
    // The steps for a 3D part, in the order the shop works: the part, the stock round it, how it
    // is held (seen on the machine), then the program in one press.
    if app.draft2d.cam_machine == solidcraft_engine::doc::cam2d::Machine::Mill {
        use crate::draft2d_sim::Hold;
        let has_model = !app.session.model.state().bodies.is_empty();
        let has_ops = !app.session.doc.draft2d.cam.is_empty();
        let st = app.session.doc.draft2d.stock_or_default();
        egui::Frame::group(ui.style()).show(ui, |ui| {
            if has_model && ui.add_sized([240.,33.],egui::Button::new("Pick directly on 3D")).clicked(){
                if let Err(e)=crate::draft2d_sim::start_manual3(app){say(app,e);}
            }
            ui.strong("Manual CAM • Selected features");
            if has_model && app.session.doc.draft2d.entities.is_empty() && ui.button("Project top view only").clicked(){from_model(app,"top");}
            let ids=app.draft2d.selection.clone();
            ui.small(format!("{} selected • Pick circles for holes or a closed boundary for milling.",ids.len()));
            ui.checkbox(&mut app.draft2d.local_only,"Only these • disable earlier operations");
            ui.horizontal_wrapped(|ui|{
                ui.label("Depth from part top");
                ui.add(egui::DragValue::new(&mut app.draft2d.local_depth).speed(0.1).range(0.0..=1000.).suffix(" mm"));
            });
            let mut action=None;
            if ui.add_enabled(!ids.is_empty() && app.draft2d.local_depth>0.,egui::Button::new("Drill selected circles")).clicked(){action=Some("drill");}
            if has_model{
                ui.horizontal_wrapped(|ui|{
                    ui.label("Finish spacing");
                    ui.add(egui::DragValue::new(&mut app.draft2d.finish_spacing).speed(0.01).range(0.02..=5.).suffix(" mm"));
                });
                ui.checkbox(&mut app.draft2d.local_spiral,"Spiral • rough / finish");
                ui.horizontal_wrapped(|ui|{
                    for (label,kind) in [("Local rough","rough3d"),("Local finish","finish3d"),("Walls","waterline3d")]{
                        if ui.add_enabled(!ids.is_empty(),egui::Button::new(label)).clicked(){action=Some(kind);}
                    }
                });
                ui.small("3D review only • NC locked. Auto 3D skips drilling. Select holes explicitly.");
            }
            if let Some(kind)=action {
                let params=json!({"kind":kind,"ids":ids,"depth":app.draft2d.local_depth,"only":app.draft2d.local_only,
                    "stepover":app.draft2d.finish_spacing,"spiral":app.draft2d.local_spiral,"material":app.draft2d.cam_material});
                if let Some(v)=run(app,"cam.selected",params){
                    app.draft2d.cam_show=true;
                    say(app,format!("Added {} local operation(s). Review Tools, Check and Simulate.",v["added"]));
                }
            }
        });
        egui::Frame::group(ui.style()).show(ui, |ui| {
            ui.strong("Steps for a 3D part");
            let mut done = has_model;
            ui.add_enabled(false, egui::Checkbox::new(&mut done, "1  The part: a 3D model is open"));
            let mut stock_done = has_model;
            ui.add_enabled(
                false,
                egui::Checkbox::new(
                    &mut stock_done,
                    if st.fixed {
                        format!("2  Stock: fixed {} × {} × {} mm (below)", trim_num(st.size[0]), trim_num(st.size[1]), trim_num(st.size[2]))
                    } else {
                        format!("2  Stock: part + {} a side, {} on top, {} under (below)", trim_num(st.side), trim_num(st.top), trim_num(st.bottom))
                    },
                ),
            );
            ui.horizontal_wrapped(|ui| {
                ui.label("3  Hold with");
                for (h, label, tip) in [
                    (Hold::Auto, "Auto", "A vise when there is stock under the part to grip, else strap clamps"),
                    (Hold::Vise, "Vise", "The fixed jaw at the back, the handle to the front; it grips the stock left under the part"),
                    (Hold::Clamps, "Clamps", "Strap clamps on the table: for thin plates and cuts right through"),
                ] {
                    if ui.selectable_label(app.draft2d.cam_hold == h, label).on_hover_text(tip).clicked() {
                        app.draft2d.cam_hold = h;
                        if app.draft2d.sim.as_ref().is_some_and(|s| s.setup_only)
                            && let Err(e) = crate::draft2d_sim::start_setup(app)
                        {
                            say(app, format!("SETUP  {e}"));
                        }
                    }
                }
            });
            clamps_ui(app, ui);
            zero_ui(app, ui);
            if ui
                .add_enabled(has_model, egui::Button::new("Show the setup in 3D"))
                .on_hover_text("The stock and how it is held, on the machine, before any program")
                .clicked()
                && let Err(e) = crate::draft2d_sim::start_setup(app)
            {
                say(app, format!("SETUP  {e}"));
            }
            if ui
                .add_enabled(
                    has_model,
                    egui::Button::new(if has_ops { "4  Auto CAM 3D (replace plan)" } else { "4  Auto CAM 3D" }).min_size(egui::vec2(200.0, 26.0)),
                )
                .clicked()
            {
                auto_cam3d(app);
            }
        });
    }
    // Auto CAM: three choices and one button make the whole program.
    {
        use solidcraft_engine::doc::cam2d::{Machine, Material};
        egui::Frame::group(ui.style()).show(ui, |ui| {
            ui.strong("Auto CAM");
            ui.horizontal(|ui| {
                for (m, label) in [(Machine::Mill, "Mill"), (Machine::Laser, "Laser"), (Machine::Plasma, "Plasma"), (Machine::Lathe, "Lathe")] {
                    if ui.selectable_label(app.draft2d.cam_machine == m, label).clicked() {
                        app.draft2d.cam_machine = m;
                    }
                }
            });
            ui.horizontal(|ui| {
                ui.label("Material");
                egui::ComboBox::from_id_salt("cam_material").selected_text(app.draft2d.cam_material.label()).show_ui(ui, |ui| {
                    for m in Material::ALL {
                        ui.selectable_value(&mut app.draft2d.cam_material, m, m.label());
                    }
                });
            });
            ui.horizontal(|ui| {
                if app.draft2d.cam_machine == Machine::Lathe {
                    ui.label("Bar diameter (0: auto)");
                    ui.add(egui::DragValue::new(&mut app.draft2d.cam_bar).range(0.0..=2000.0).speed(0.5));
                } else {
                    ui.label("Thickness (mm)");
                    ui.add(egui::DragValue::new(&mut app.draft2d.cam_thickness).range(0.1..=500.0).speed(0.1));
                }
            });
            if app.draft2d.cam_machine == Machine::Lathe {
                ui.small("Draw the top half of the part: page X along the spindle (Z), Y the radius, the front face at the right.");
            }
            if app.draft2d.cam_machine == Machine::Mill {
                stock_ui(app, ui);
                ui.small("Steps, in machining order:");
                egui::Grid::new("cam_steps").num_columns(2).min_col_width(170.0).spacing([8.0, 2.0]).show(ui, |ui| {
                    let mut face = app.draft2d.cam_face > 0.0;
                    if ui.checkbox(&mut face, "Face").on_hover_text("A face mill takes the stock's top allowance off, down to Z0").changed() {
                        app.draft2d.cam_face = if face { 0.5 } else { 0.0 };
                    }
                    ui.end_row();
                    ui.label("Rough (0.3 left)");
                    ui.end_row();
                    ui.checkbox(&mut app.draft2d.cam_semi, "Semi (0.1 left)").on_hover_text("Always for steel and stainless");
                    ui.end_row();
                    ui.checkbox(&mut app.draft2d.cam_spot, "Spot drill").on_hover_text("A 90° spot starts each drill true and chamfers the hole");
                    ui.end_row();
                    ui.label("Drill");
                    ui.end_row();
                    ui.checkbox(&mut app.draft2d.cam_tap, "Tap threads")
                        .on_hover_text("Holes of a metric tap drill size (Ø2.5 → M3 … Ø10.2 → M12) are tapped with G84");
                    ui.end_row();
                    let mut ch = app.draft2d.cam_chamfer > 0.0;
                    if ui.checkbox(&mut ch, "Chamfer").on_hover_text("A 90° chamfer mill, before the finishing pass frees the part").changed() {
                        app.draft2d.cam_chamfer = if ch { 0.5 } else { 0.0 };
                    }
                    if ch {
                        ui.add(egui::DragValue::new(&mut app.draft2d.cam_chamfer).range(0.1..=5.0).speed(0.05).suffix(" mm"));
                    }
                    ui.end_row();
                    ui.label("Finish (cut free)");
                    ui.end_row();
                });
            }
            // Wrapped: the panel is narrow, every button stays in sight.
            ui.horizontal_wrapped(|ui| {
                if ui
                    .button("Make program")
                    .on_hover_text("Every closed shape on the page: drill-size holes drilled, the rest milled or cut")
                    .clicked()
                {
                    auto_cam(app);
                }
                if app.draft2d.cam_machine == Machine::Mill
                    && ui.button("3D model").on_hover_text("CAM3D: face, rough and finish. Use Manual CAM to choose holes.").clicked()
                {
                    auto_cam3d(app);
                }
                if ui
                    .add_enabled(!app.session.doc.draft2d.cam.is_empty(), egui::Button::new("Save NC file"))
                    .on_hover_text("The whole program in one file")
                    .clicked()
                {
                    ribbon(app, "draft2d.ribbon.cam_nc");
                }
                if ui
                    .add_enabled(!app.session.doc.draft2d.cam.is_empty(), egui::Button::new("NC by tool"))
                    .on_hover_text("One program for each tool in turn (rough, then drill, …), to send one at a time and change the tool between")
                    .clicked()
                {
                    ribbon(app, "draft2d.ribbon.cam_nc_split");
                }
                if ui.add_enabled(!app.session.doc.draft2d.cam.is_empty(), egui::Button::new("Setup sheet")).clicked() {
                    ribbon(app, "draft2d.ribbon.cam_sheet");
                }
                {
                    use crate::cam_sheet::SheetLang;
                    let lang = &mut app.draft2d.cam_sheet_lang;
                    egui::ComboBox::from_id_salt("cam_sheet_lang")
                        .width(110.0)
                        .selected_text(lang.label())
                        .show_ui(ui, |ui| {
                            for l in [SheetLang::Thai, SheetLang::English, SheetLang::Both] {
                                ui.selectable_value(lang, l, l.label());
                            }
                        })
                        .response
                        .on_hover_text("The language of the setup sheet");
                }
                if ui.add_enabled(!app.session.doc.draft2d.cam.is_empty(), egui::Button::new("Simulate")).clicked() {
                    ribbon(app, "draft2d.ribbon.cam_sim");
                }
            });
        });
    }
    library_ui(app, ui);
    let ops = app.session.doc.draft2d.cam.clone();
    let lib = app.session.doc.draft2d.tool_library();
    if ops.is_empty() {
        ui.small("Or by hand: select shapes, then Profile, Pocket, Drill or Laser on the CAM part of the ribbon.");
        return;
    }
    ui.horizontal(|ui| {
        if ui.button("Sort").on_hover_text("Machining order: face, rough, semi-finish, spot, drill, tap, chamfer, finish").clicked() {
            run(app, "cam.sort", json!({}));
            app.draft2d.cam_code = None;
        }
        if ui.button("Check").on_hover_text("The check before cutting: tool reach, flutes, speeds, order, threads").clicked()
            && let Some(c) = run(app, "cam.check", json!({}))
        {
            take_checks(app, &c["findings"]);
        }
    });
    if !app.draft2d.cam_checks.is_empty() {
        let tok = crate::theme::Tokens::get();
        egui::Frame::group(ui.style()).show(ui, |ui| {
            for (op, stop, text) in app.draft2d.cam_checks.clone().iter().take(12) {
                let colour = if *stop { tok.error } else { tok.warning };
                let at = op.map_or(String::new(), |i| format!("{}. ", i + 1));
                ui.colored_label(colour, format!("{} {at}{text}", if *stop { "STOP" } else { "LOOK" }));
            }
        });
    }
    ui.small("Operations (open one to change its tool, depth or feeds):");
    let mut remove = None;
    for (i, op) in ops.iter().enumerate() {
        egui::CollapsingHeader::new(format!("{}. [{}] {}  (T{}  Ø{})", i + 1, op.stage().label().to_uppercase(), op.name, op.tool, trim_num(op.diameter)))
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
                if op.kind.is_3d() {
                    ui.small(if op.ids.is_empty() { "Cuts the whole model (Use selection: only inside the picked shapes)".to_string() } else { format!("Cuts only inside {} picked shape(s)", op.ids.len()) });
                    ui.horizontal_wrapped(|ui| {
                        let sel = app.draft2d.selection.clone();
                        if ui.small_button(format!("Cover ({})", op.caps.len())).on_hover_text("The selected closed shapes (a hole, slot or pocket) are covered over for this operation: the tool passes over them; cut them with another").clicked() {
                            run(app, "cam.edit", json!({"index": i, "caps": sel}));
                        }
                        if ui.small_button(format!("Avoid ({})", op.avoid.len())).on_hover_text("The tool keeps out of the selected closed shapes").clicked() {
                            run(app, "cam.edit", json!({"index": i, "avoid": app.draft2d.selection.clone()}));
                        }
                        if (!op.ids.is_empty() || !op.caps.is_empty() || !op.avoid.is_empty()) && ui.small_button("Clear").on_hover_text("Cut everywhere again").clicked() {
                            run(app, "cam.edit", json!({"index": i, "ids": [], "caps": [], "avoid": []}));
                        }
                    });
                } else {
                    ui.small(format!("{} shape(s)", op.ids.len()));
                }
                // The tool, from the library: its size and speeds and feeds come with it.
                {
                    use solidcraft_engine::doc::cam_tools::ToolType;
                    let fits = |k: ToolType| match op.kind {
                        CamKind::Profile | CamKind::Pocket | CamKind::Rough3d | CamKind::Finish3d | CamKind::Waterline3d => k.mills(),
                        CamKind::Drill | CamKind::Spot => k.drills(),
                        CamKind::Face => matches!(k, ToolType::FaceMill | ToolType::FlatMill | ToolType::BullMill),
                        CamKind::Chamfer => matches!(k, ToolType::ChamferMill | ToolType::SpotDrill),
                        CamKind::Cut => matches!(k, ToolType::Laser | ToolType::Plasma),
                        CamKind::Turn => k == ToolType::Turning,
                    };
                    let now = lib.iter().find(|t| t.number == op.tool).map_or(format!("T{} (not in the library)", op.tool), |t| format!("T{} {}", t.number, t.name));
                    ui.horizontal(|ui| {
                        ui.label("Tool");
                        if ui.small_button("✎").on_hover_text("Open this tool in the library").clicked() {
                            app.draft2d.cam_tool_sel = Some(op.tool);
                            app.draft2d.cam_lib_open = true;
                        }
                        egui::ComboBox::from_id_salt(("cam_op_tool", i)).selected_text(now).width(200.0).show_ui(ui, |ui| {
                            for t in lib.iter().filter(|t| fits(t.kind)) {
                                let label=format!("T{} {}  Ø{}  L{} / F{}",t.number,t.name,trim_num(t.diameter),trim_num(t.stickout),trim_num(t.flute_length));
                                if ui.selectable_label(t.number == op.tool,label).on_hover_text(format!("Stick-out {} mm • Flute {} mm • Holder Ø{} × {} mm",t.stickout,t.flute_length,t.holder_diameter,t.holder_length)).clicked() {
                                    run(app, "cam.use_tool", json!({"index": i, "tool": t.number}));
                                }
                            }
                        });
                    });
                }
                if let Some(t)=lib.iter().find(|t|t.number==op.tool){
                    ui.small(format!("Stick-out {} • Flute {} • Holder Ø{} × {} mm",t.stickout,t.flute_length,t.holder_diameter,t.holder_length));
                    if matches!(op.kind,CamKind::Finish3d|CamKind::Waterline3d){
                        ui.small(format!("Finish spacing {} mm",trim_num(if op.kind==CamKind::Finish3d{op.diameter*op.stepover}else{op.step_down})));
                    }
                }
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
                if op.kind.is_3d() {
                    egui::Grid::new(("grid3d", i)).num_columns(2).min_col_width(130.0).spacing([8.0, 3.0]).show(ui, |ui| {
                        cam_number(app, ui, i, "tool", "Tool number T", f64::from(op.tool), 1.0..=999.0, 0.1);
                        cam_number(app, ui, i, "diameter", "Tool diameter (mm)", op.diameter, 0.1..=100.0, 0.05);
                        cam_number(app, ui, i, "rpm", "Spindle S (rpm)", op.rpm, 0.0..=100_000.0, 10.0);
                        cam_number(app, ui, i, "feed", "Feed F (mm/min)", op.feed, 1.0..=100_000.0, 10.0);
                        cam_number(app, ui, i, "plunge", "Plunge feed (mm/min)", op.plunge, 0.0..=100_000.0, 10.0);
                        if op.kind != CamKind::Waterline3d {
                            ui.label("Tool path");
                            let mut spiral = op.spiral;
                            ui.horizontal(|ui| {
                                ui.selectable_value(&mut spiral, false, "Linear");
                                ui.selectable_value(&mut spiral, true, "Spiral").on_hover_text("Rectangular, outside in");
                            });
                            ui.end_row();
                            if spiral != op.spiral {
                                run(app, "cam.edit", json!({"index": i, "spiral": spiral}));
                                app.draft2d.cam_code = None;
                            }
                            cam_number(app, ui, i, "stepover", "Stepover (× diameter)", op.stepover, 0.01..=1.0, 0.005);
                        }
                        if op.kind == CamKind::Rough3d {
                            cam_number(app, ui, i, "step_down", "Step down (mm)", op.step_down, 0.05..=50.0, 0.1);
                        }
                        if op.kind == CamKind::Waterline3d {
                            cam_number(app, ui, i, "step_down", "Z step between loops (mm)", op.step_down, 0.02..=10.0, 0.01);
                        }
                        if op.kind == CamKind::Finish3d {
                            cam_number(app, ui, i, "steep", "Only flatter than (°, 0: all)", op.steep, 0.0..=90.0, 1.0);
                        }
                        cam_number(app, ui, i, "rest", "Rest after Ø (0: off)", op.rest, 0.0..=200.0, 0.5);
                        cam_number(app, ui, i, "stock", "Leave on the model (mm)", op.stock, 0.0..=10.0, 0.05);
                        cam_number(app, ui, i, "angle", "Pass angle (°)", op.angle, -180.0..=180.0, 1.0);
                        cam_number(app, ui, i, "safe_z", "Safe height Z (mm)", op.safe_z, 0.1..=500.0, 0.5);
                    });
                    let mut cool = op.coolant;
                    if ui.checkbox(&mut cool, "Coolant M08").changed() {
                        run(app, "cam.edit", json!({"index": i, "coolant": cool}));
                    }
                    return;
                }
                if op.kind == CamKind::Turn {
                    egui::Grid::new(("turn_grid", i)).num_columns(2).min_col_width(130.0).spacing([8.0, 3.0]).show(ui, |ui| {
                        cam_number(app, ui, i, "tool", "Tool number T", f64::from(op.tool), 1.0..=99.0, 0.1);
                        cam_number(app, ui, i, "bar", "Bar diameter (0: auto)", op.bar, 0.0..=2000.0, 0.5);
                        cam_number(app, ui, i, "depth", "Depth of cut a side (mm)", op.depth, 0.05..=20.0, 0.05);
                        cam_number(app, ui, i, "stock", "Finish allowance (mm)", op.stock, 0.0..=5.0, 0.01);
                        cam_number(app, ui, i, "rpm", "Surface speed Vc (m/min)", op.rpm, 1.0..=2000.0, 1.0);
                        cam_number(app, ui, i, "max_rpm", "Spindle limit G50 (rpm)", op.max_rpm, 1.0..=50_000.0, 10.0);
                        cam_number(app, ui, i, "feed", "Rough feed (mm/rev)", op.feed, 0.01..=5.0, 0.01);
                        cam_number(app, ui, i, "plunge", "Finish feed (mm/rev)", op.plunge, 0.01..=5.0, 0.01);
                        cam_number(app, ui, i, "safe_z", "Start clear of the face (mm)", op.safe_z, 0.1..=100.0, 0.1);
                    });
                    let mut cool = op.coolant;
                    if ui.checkbox(&mut cool, "Coolant M08").changed() {
                        run(app, "cam.edit", json!({"index": i, "coolant": cool}));
                    }
                    return;
                }
                egui::Grid::new(("cam_grid", i)).num_columns(2).min_col_width(130.0).spacing([8.0, 3.0]).show(ui, |ui| {
                    cam_number(app, ui, i, "tool", "Tool number T", f64::from(op.tool), 1.0..=999.0, 0.1);
                    let dia = if op.kind == CamKind::Cut { "Kerf width (mm)" } else { "Tool diameter (mm)" };
                    cam_number(app, ui, i, "diameter", dia, op.diameter, 0.0..=500.0, 0.05);
                    if op.kind != CamKind::Cut {
                        let depth = match op.kind {
                            CamKind::Face => "Face off above Z0 (mm)",
                            CamKind::Chamfer => "Chamfer width (mm)",
                            _ => "Depth (mm)",
                        };
                        cam_number(app, ui, i, "depth", depth, op.depth, 0.01..=1000.0, 0.1);
                        cam_number(app, ui, i, "rpm", "Spindle S (rpm)", op.rpm, 0.0..=100_000.0, 10.0);
                    }
                    if matches!(op.kind, CamKind::Profile | CamKind::Pocket | CamKind::Face) {
                        cam_number(app, ui, i, "step_down", "Step down (mm)", op.step_down, 0.01..=1000.0, 0.1);
                    }
                    if matches!(op.kind, CamKind::Profile | CamKind::Pocket | CamKind::Chamfer) {
                        cam_number(app, ui, i, "stock", "Leave on walls (mm)", op.stock, 0.0..=50.0, 0.05);
                    }
                    if matches!(op.kind, CamKind::Pocket | CamKind::Face) {
                        cam_number(app, ui, i, "stepover", "Stepover (× diameter)", op.stepover, 0.05..=1.0, 0.01);
                    }
                    cam_number(app, ui, i, "feed", "Feed F (mm/min)", op.feed, 1.0..=100_000.0, 10.0);
                    if matches!(op.kind, CamKind::Profile | CamKind::Pocket | CamKind::Face) {
                        cam_number(app, ui, i, "plunge", "Plunge feed (mm/min)", op.plunge, 0.0..=100_000.0, 10.0);
                    }
                    if matches!(op.kind, CamKind::Drill | CamKind::Spot) {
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
        if ui.button("Make G-code again").clicked()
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
    });
    if let Some(code) = app.draft2d.cam_code.clone() {
        let open = std::mem::take(&mut app.draft2d.cam_code_open).then_some(true);
        egui::CollapsingHeader::new(format!("G-code ({} lines)", code.lines().count())).id_salt("cam_code").open(open).show(ui, |ui| {
            egui::ScrollArea::vertical().max_height(260.0).show(ui, |ui| {
                ui.add(egui::Label::new(egui::RichText::new(code.lines().take(2000).collect::<Vec<_>>().join("\n")).monospace().small()));
            });
        });
    }
    ui.small("Check the program in a simulator before cutting.");
}

/// A ribbon button of the 2D tab.
/// Saves the NC program where the user picks: whole, or one program for each tool in turn
/// (named on from the file picked), to send one at a time and change the tool between.
fn save_nc(app: &mut SolveApp, split: bool) {
    if !app.session.model.state().bodies.is_empty() || app.session.doc.draft2d.cam.iter().any(|o|o.enabled && !matches!(o.kind,solidcraft_engine::doc::cam2d::CamKind::Cut|solidcraft_engine::doc::cam2d::CamKind::Turn)){
        say(app,"STOP: Mill simulation only. NC export locked.");
        return;
    }
    let file = format!("{}.nc", app.session.doc.name);
    app.pick_save(&file, &["nc", "tap", "txt"], move |app, path| {
        let Some(path) = path else { return };
        if let Some(r) = run(app, "cam.export", json!({"path": path, "split": split})) {
            match r["files"].as_array() {
                Some(files) => {
                    say(app, format!("NC  {} programs, one for each tool in turn:", files.len()));
                    for f in files {
                        let ops: Vec<&str> = f["ops"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
                        say(
                            app,
                            format!(
                                "  {}  T{}  {}  ({} lines)  {}",
                                f["program"].as_str().unwrap_or(""),
                                f["tool"],
                                ops.join(" + "),
                                f["lines"],
                                f["path"].as_str().unwrap_or("")
                            ),
                        );
                    }
                    app.set_status(format!("Saved {} NC programs, one for each tool", files.len()), false);
                }
                None => app.set_status(format!("Saved the NC program ({} lines) to {path}", r["lines"]), false),
            }
        }
    });
}

/// Where the program's zero (G54) is set: X0 Y0 (auto by the holding, the drawing's origin, the
/// stock's centre or a corner, the part's centre, or a point) and Z0 (the part's top, the stock's
/// top or underside, or a height). The program is written from it; the setup shows it.
fn zero_ui(app: &mut SolveApp, ui: &mut egui::Ui) {
    use solidcraft_engine::doc::cam2d::{ZeroXy, ZeroZ};
    let st = app.session.doc.draft2d.stock_or_default();
    let vise = app.draft2d.cam_hold != crate::draft2d_sim::Hold::Clamps;
    let mut send: Option<serde_json::Value> = None;
    ui.horizontal_wrapped(|ui| {
        ui.label("   Zero (G54)  X0 Y0");
        let mut xy = st.zero_xy;
        let shown = if xy == ZeroXy::Auto { format!("auto: {}", st.zero_words(vise).0) } else { xy.label().to_string() };
        egui::ComboBox::from_id_salt("cam_zero_xy").width(170.0).selected_text(shown).show_ui(ui, |ui| {
            for k in ZeroXy::ALL {
                ui.selectable_value(&mut xy, k, k.label());
            }
        });
        if xy != st.zero_xy {
            send = Some(json!({"zero_xy": xy}));
        }
    });
    ui.horizontal_wrapped(|ui| {
        ui.label("   Z0");
        let mut z = st.zero_z;
        egui::ComboBox::from_id_salt("cam_zero_z").width(150.0).selected_text(z.label()).show_ui(ui, |ui| {
            for k in ZeroZ::ALL {
                ui.selectable_value(&mut z, k, k.label());
            }
        });
        if z != st.zero_z {
            send = Some(json!({"zero_z": z}));
        }
    });
    if st.zero_xy == ZeroXy::Custom || st.zero_z == ZeroZ::Custom {
        let mut at = app.draft2d.cam_zero_buf.unwrap_or(st.zero_at);
        let mut done = false;
        ui.horizontal_wrapped(|ui| {
            ui.label("   at");
            for (k, name) in [(0, "X"), (1, "Y"), (2, "Z")] {
                let on = if k == 2 { st.zero_z == ZeroZ::Custom } else { st.zero_xy == ZeroXy::Custom };
                if !on {
                    continue;
                }
                let r = ui.add(egui::DragValue::new(&mut at[k]).range(-10_000.0..=10_000.0).speed(0.5).prefix(format!("{name} ")));
                if r.changed() {
                    app.draft2d.cam_zero_buf = Some(at);
                }
                done |= r.drag_stopped() || r.lost_focus() || (r.changed() && !r.dragged() && !r.has_focus());
            }
        });
        if done && let Some(at) = app.draft2d.cam_zero_buf.take() {
            send = Some(json!({"zero_at": at}));
        }
    }
    if let Some(p) = send {
        match app.run("cam.stock", p) {
            Ok(_) => {
                if app.draft2d.sim.is_some() {
                    crate::draft2d_sim::remake(app, true);
                }
            }
            Err(e) => say(app, format!("ZERO  {e}")),
        }
    }
}

/// The strap clamps: left to the setup (clear of the moves) or put by hand, each on a side of
/// the stock, where along it and at what angle (square, 45 for a corner, or any), its stud in a
/// T-slot. A change shows on the setup at once, with the moves that would hit it.
fn clamps_ui(app: &mut SolveApp, ui: &mut egui::Ui) {
    use solidcraft_engine::doc::cam_sim::{ClampSpec, Side};
    let clamped = app.draft2d.sim.as_ref().and_then(|s| s.fixture.as_ref()).is_some_and(|f| f.vise.is_none());
    if app.draft2d.cam_hold != crate::draft2d_sim::Hold::Clamps && !clamped {
        return;
    }
    let mut changed = false;
    ui.horizontal(|ui| {
        ui.label("   Clamps");
        if ui
            .selectable_label(app.draft2d.cam_clamps.is_none(), "Auto")
            .on_hover_text("Try both opposing side pairs with cutter and holder clearance")
            .clicked()
            && app.draft2d.cam_clamps.is_some()
        {
            app.draft2d.cam_clamps = None;
            changed = true;
        }
        if ui.selectable_label(app.draft2d.cam_clamps.is_some(), "By hand").on_hover_text("Put each clamp yourself: side, place, angle").clicked()
            && app.draft2d.cam_clamps.is_none()
        {
            // From where they stand now.
            let now = app.draft2d.sim.as_ref().map(|s| s.clamp_specs()).filter(|v| !v.is_empty());
            app.draft2d.cam_clamps = Some(now.unwrap_or_else(|| {
                vec![
                    ClampSpec { side: Side::Front, along: 20.0, angle: 0.0 },
                    ClampSpec { side: Side::Front, along: 80.0, angle: 0.0 },
                    ClampSpec { side: Side::Back, along: 20.0, angle: 0.0 },
                    ClampSpec { side: Side::Back, along: 80.0, angle: 0.0 },
                ]
            }));
            changed = true;
        }
    });
    let fixture = app.draft2d.sim.as_ref().and_then(|s| s.fixture.clone());
    if let Some(specs) = app.draft2d.cam_clamps.as_mut() {
        let mut remove = None;
        egui::Grid::new("cam_clamps").num_columns(5).spacing([6.0, 3.0]).show(ui, |ui| {
            ui.weak("#");
            ui.weak("Side");
            ui.weak("Along (mm)");
            ui.weak("Angle (°)");
            ui.end_row();
            for (k, c) in specs.iter_mut().enumerate() {
                ui.label(format!("{}", k + 1));
                egui::ComboBox::from_id_salt(("clamp_side", k)).width(64.0).selected_text(c.side.label()).show_ui(ui, |ui| {
                    for side in Side::ALL {
                        changed |= ui.selectable_value(&mut c.side, side, side.label()).changed();
                    }
                });
                let len = fixture.as_ref().map_or(1000.0, |f| f.side_len(c.side));
                changed |= ui
                    .add(egui::DragValue::new(&mut c.along).range(0.0..=len.max(1.0)).speed(0.5))
                    .on_hover_text("From the left end (front and back sides) or the front end (left and right)")
                    .changed();
                ui.horizontal(|ui| {
                    for a in [-45.0, 0.0, 45.0] {
                        if ui.selectable_label((c.angle - a).abs() < 1e-9, format!("{a:+}").replace("+0", "0")).clicked() {
                            c.angle = a;
                            changed = true;
                        }
                    }
                    changed |= ui.add(egui::DragValue::new(&mut c.angle).range(-60.0..=60.0).speed(0.5).suffix("°")).changed();
                    if ui.small_button("x").on_hover_text("Take this clamp off").clicked() {
                        remove = Some(k);
                    }
                });
                ui.end_row();
                if let Some(f) = &fixture
                    && f.clamp_from(*c).is_none()
                {
                    ui.label("");
                    ui.colored_label(egui::Color32::from_rgb(220, 90, 60), "no T-slot in reach");
                    ui.end_row();
                }
            }
        });
        if let Some(k) = remove {
            specs.remove(k);
            changed = true;
        }
        ui.horizontal(|ui| {
            if specs.len() < 16 && ui.small_button("+ Add clamp").clicked() {
                let along = fixture.as_ref().map_or(50.0, |f| f.side_len(Side::Front) / 2.0);
                specs.push(ClampSpec { side: Side::Front, along, angle: 0.0 });
                changed = true;
            }
            ui.weak("studs go in the T-slots; a strap along a slot moves onto one");
        });
    }
    if let Some(st) = app.draft2d.sim.as_ref() {
        if let Some(f) = &st.fixture
            && f.vise.is_none()
        {
            if f.clamps.is_empty() {
                ui.colored_label(egui::Color32::from_rgb(230, 70, 60), "NO CLAMPS — no setup verified. Review stock, tools and holding before use.");
            } else if app.draft2d.cam_clamps.as_ref().is_some_and(|v| v.len() != f.clamps.len()) {
                ui.colored_label(egui::Color32::from_rgb(230, 70, 60), "Some manual clamps could not reach a slot. Review the setup.");
            }
        }
        let hits = st.fixture_alarm_count();
        if hits > 0 {
            ui.colored_label(egui::Color32::from_rgb(220, 70, 60), format!("   {hits} moves hit the setup: see the alarms, move the clamps"));
        }
    }
    if changed && let Some(st) = app.draft2d.sim.as_mut() {
        let specs = app.draft2d.cam_clamps.clone();
        st.refit_clamps(specs.as_deref());
    }
}

/// The setup sheet for the machine (a PDF), saved where the user picks.
fn setup_sheet(app: &mut SolveApp) {
    let hold = if app.draft2d.cam_hold == crate::draft2d_sim::Hold::Clamps { "clamps" } else { "vise" };
    let Some(g) = run(app, "cam.gcode", json!({"hold": hold})) else { return };
    let name = app.session.doc.name.clone();
    match crate::cam_sheet::pdf(&app.session.doc.draft2d, &g, &name, &chrono_free_date(), app.draft2d.cam_sheet_lang) {
        Err(e) => say(app, format!("SHEET  {e}")),
        Ok(bytes) => {
            say(app, "SHEET  the setup sheet (stock, holding, G54, tools with stick-out, operations and times): choose where to save the PDF");
            app.pick_save(&format!("{name}-setup-sheet.pdf"), &["pdf"], move |app, path| {
                let Some(path) = path else { return };
                match solidcraft_engine::io::vfs::write(&path, &bytes) {
                    Ok(()) => app.set_status(format!("Setup sheet saved to {path}"), false),
                    Err(e) => app.set_status(format!("Could not save the setup sheet: {e}"), true),
                }
            });
        }
    }
}

/// The 3D model's edges seen from one side, onto the page (round edges as circles and arcs).
fn from_model(app: &mut SolveApp, view: &str) {
    if let Some(r) = run(app, "draft2d.from_model", json!({"view": view})) {
        say(
            app,
            format!(
                "FROM3D  {view}: {} lines, {} circles, {} arcs from the model.  FROM3D FRONT / RIGHT / LEFT / BACK / BOTTOM for another side",
                r["lines"], r["circles"], r["arcs"]
            ),
        );
        fit(app);
    }
}

/// Auto CAM: the whole program from the machine, material and thickness set in the panel.
fn auto_cam(app: &mut SolveApp) {
    use solidcraft_engine::doc::cam2d::{Machine, Material};
    let machine = match app.draft2d.cam_machine {
        Machine::Mill => "mill",
        Machine::Laser => "laser",
        Machine::Plasma => "plasma",
        Machine::Lathe => "lathe",
    };
    let material = match app.draft2d.cam_material {
        Material::Aluminium => "aluminium",
        Material::Steel => "steel",
        Material::Stainless => "stainless",
        Material::Plastic => "plastic",
        Material::Wood => "wood",
    };
    app.draft2d.panel_open = true;
    app.ui.tab = CAM_TAB.into();
    let mut params = json!({"machine": machine, "material": material, "thickness": app.draft2d.cam_thickness, "bar": app.draft2d.cam_bar});
    if machine == "mill" {
        params["face"] = json!(app.draft2d.cam_face > 0.0);
        params["spot"] = json!(app.draft2d.cam_spot);
        params["tap"] = json!(app.draft2d.cam_tap);
        params["chamfer"] = json!(app.draft2d.cam_chamfer);
        if app.draft2d.cam_semi {
            params["semi"] = json!(true);
        }
    }
    let Some(r) = run(app, "cam.auto", params) else {
        return;
    };
    app.draft2d.cam_show = true;
    app.draft2d.cam_code = None;
    let size = if machine == "lathe" {
        if app.draft2d.cam_bar > 0.0 { format!("bar Ø{}", trim_num(app.draft2d.cam_bar)) } else { "bar".into() }
    } else {
        format!("{} mm", trim_num(app.draft2d.cam_thickness))
    };
    say(app, format!("CAM  {} {size} on the {machine}: {} operation(s)", app.draft2d.cam_material.label(), r["ops"].as_array().map_or(0, Vec::len)));
    for l in r["summary"].as_array().into_iter().flatten().filter_map(Value::as_str) {
        say(app, format!("  {l}"));
    }
    if let Some(g) = run(app, "cam.gcode", json!({})) {
        app.draft2d.cam_code = g["gcode"].as_str().map(str::to_string);
        take_checks(app, &g["checks"]);
        take_setup(app, &g);
        say(
            app,
            format!(
                "  about {} min of cutting.  Save NC writes the program.",
                trim_num((g["minutes"].as_f64().unwrap_or(0.0) * 10.0).round() / 10.0)
            ),
        );
    }
}

/// The raw stock: allowances round the part (or a fixed size), and what that makes.
fn stock_ui(app: &mut SolveApp, ui: &mut egui::Ui) {
    let st = app.session.doc.draft2d.stock_or_default();
    egui::CollapsingHeader::new("Stock (raw material)").id_salt("cam_stock").default_open(true).show(ui, |ui| {
        let mut fixed = st.fixed;
        ui.horizontal(|ui| {
            if ui.selectable_label(!fixed, "Part + allowance").clicked() {
                fixed = false;
            }
            if ui.selectable_label(fixed, "Fixed size").clicked() {
                fixed = true;
            }
        });
        let mut changed: Option<Value> = None;
        if fixed != st.fixed {
            let mut p = json!({"fixed": fixed});
            if fixed && st.size.iter().any(|v| *v <= 0.0) {
                // Start from the size the allowances give.
                let size = app.draft2d.cam_setup.iter().find_map(|l| stock_size(l)).unwrap_or([100.0, 100.0, 30.0]);
                p["size"] = json!(size);
            }
            changed = Some(p);
        }
        egui::Grid::new("cam_stock_grid").num_columns(2).min_col_width(110.0).spacing([8.0, 2.0]).show(ui, |ui| {
            let field = |ui: &mut egui::Ui, key: &str, label: &str, tip: &str, v: f64, max: f64| -> Option<Value> {
                ui.label(label).on_hover_text(tip);
                let mut x = v;
                let r = ui.add(egui::DragValue::new(&mut x).range(0.0..=max).speed(0.1).suffix(" mm")).changed().then(|| json!({ key: x }));
                ui.end_row();
                r
            };
            if st.fixed {
                for (k, (name, v)) in [("Length X", st.size[0]), ("Width Y", st.size[1]), ("Height Z", st.size[2])].into_iter().enumerate() {
                    ui.label(name);
                    let mut x = v;
                    if ui.add(egui::DragValue::new(&mut x).range(1.0..=5000.0).speed(0.5).suffix(" mm")).changed() {
                        let mut size = st.size;
                        if let Some(slot) = size.get_mut(k) {
                            *slot = x;
                        }
                        changed = Some(json!({"size": size}));
                    }
                    ui.end_row();
                }
                if let Some(v) = field(ui, "top", "Above the part", "How far the stock's top stands above the part's top (Z0)", st.top, 50.0) {
                    changed = Some(v);
                }
            } else {
                for (key, label, tip, v, max) in [
                    ("side", "Sides", "Sawn oversize round the part (X and Y)", st.side, 100.0),
                    ("top", "Top (faced)", "Faced off down to the part's top, Z0", st.top, 50.0),
                    ("bottom", "Under (grip)", "Left under the part for the vise jaws; taken off in setup 2", st.bottom, 200.0),
                    ("round", "Round up", "Sizes rounded up to this, as bought or sawn", st.round, 100.0),
                ] {
                    if let Some(p) = field(ui, key, label, tip, v, max) {
                        changed = Some(p);
                    }
                }
            }
        });
        if let Some(p) = changed {
            run(app, "cam.stock", p);
            app.draft2d.cam_code = None;
            if !app.session.doc.draft2d.cam.is_empty()
                && let Some(g) = run(app, "cam.gcode", json!({}))
            {
                app.draft2d.cam_setup = g["setup"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect();
            }
        }
        let tok = crate::theme::Tokens::get();
        for l in &app.draft2d.cam_setup {
            if let Some(w) = l.strip_prefix("! ") {
                ui.colored_label(tok.warning, w);
            } else if l.starts_with("Stock:") {
                ui.strong(l);
            } else {
                ui.label(l);
            }
        }
        let (xy, z) = app.session.doc.draft2d.stock_or_default().zero_words(app.draft2d.cam_hold != crate::draft2d_sim::Hold::Clamps);
        ui.label(format!("G54: X0 Y0 at {xy}, Z0 on {z}."));
    });
}

/// The stock's sizes from its setup line ("Stock: 105 × 75 × 39 mm …").
fn stock_size(line: &str) -> Option<[f64; 3]> {
    let rest = line.strip_prefix("Stock: ")?;
    let mut it = rest.split(" mm").next()?.split(" × ").map(|v| v.trim().parse::<f64>().ok());
    Some([it.next()??, it.next()??, it.next()??])
}

/// Keeps the stock and setups the program was made for, and tells them.
fn take_setup(app: &mut SolveApp, g: &Value) {
    app.draft2d.cam_setup = g["setup"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect();
    for l in app.draft2d.cam_setup.clone() {
        if !l.starts_with('!') {
            say(app, format!("  {l}"));
        }
    }
}

/// Keeps the findings of the check before cutting for the panel, and says how many there are.
fn take_checks(app: &mut SolveApp, v: &Value) {
    app.draft2d.cam_checks = v
        .as_array()
        .into_iter()
        .flatten()
        .map(|f| (f["op"].as_u64().map(|i| i as usize), f["severity"] == "stop", f["text"].as_str().unwrap_or_default().to_string()))
        .collect();
    let stops = app.draft2d.cam_checks.iter().filter(|c| c.1).count();
    let warns = app.draft2d.cam_checks.len() - stops;
    if stops + warns == 0 {
        say(app, "  CHECK  all clear: tools reach, speeds within the machine, the order is right");
    } else {
        say(app, format!("  CHECK  {stops} to fix before cutting, {warns} to look at (in the CAM panel)"));
    }
}

/// Auto CAM 3D: the shown 3D model roughed with a flat end mill and finished with a ball end mill.
fn auto_cam3d(app: &mut SolveApp) {
    use solidcraft_engine::doc::cam2d::Material;
    let material = match app.draft2d.cam_material {
        Material::Aluminium => "aluminium",
        Material::Steel => "steel",
        Material::Stainless => "stainless",
        Material::Plastic => "plastic",
        Material::Wood => "wood",
    };
    app.draft2d.panel_open = true;
    app.ui.tab = CAM_TAB.into();
    // One button from the part to the program: the model's outline and holes onto the page
    // first when the page is empty (the holes are drilled from them).
    if app.session.doc.draft2d.entities.is_empty() {
        from_model(app, "top");
        if app.session.doc.draft2d.entities.is_empty() {
            say(app, "Auto CAM stopped: no top-view geometry. Check the import and visible bodies.");
            return;
        }
    }
    let Some(r) = run(app, "cam.auto3d", json!({"material": material,"stepover":app.draft2d.finish_spacing,"include_holes":false})) else {
        return;
    };
    app.draft2d.cam_show = true;
    app.draft2d.cam_code = None;
    say(app, format!("CAM3D  {} on the mill, 3-axis: rough then finish", app.draft2d.cam_material.label()));
    for l in r["summary"].as_array().into_iter().flatten().filter_map(Value::as_str) {
        say(app, format!("  {l}"));
    }
    let hold = if app.draft2d.cam_hold == crate::draft2d_sim::Hold::Clamps { "clamps" } else { "vise" };
    if let Some(g) = run(app, "cam.gcode", json!({"hold": hold})) {
        app.draft2d.cam_code = g["gcode"].as_str().map(str::to_string);
        take_checks(app, &g["checks"]);
        take_setup(app, &g);
        say(
            app,
            format!(
                "  about {} min of cutting.  Change anything in the panel; Setup Sheet prints the sheet for the machine.",
                trim_num((g["minutes"].as_f64().unwrap_or(0.0) * 10.0).round() / 10.0)
            ),
        );
        // Straight into the simulation, standing still with every tool path shown in its
        // tool's colour: a check before anything moves; Run plays it.
        if let Err(e) = crate::draft2d_sim::start_generated(app, &g) {
            say(app, format!("CAM preview failed: {e}"));
            return;
        }
        if let Some(st) = app.draft2d.sim.as_mut() {
            st.view3d = true;
            st.speed = 100.0;
            st.playing = false;
            st.preview = true;
            st.head = false;
            say(app, "  PATH PREVIEW: check every tool path (each tool in its colour, rapids dashed red), then press Run");
        }
    }
}

pub fn ribbon(app: &mut SolveApp, id: &str) {
    let name = id.trim_start_matches("draft2d.ribbon.");
    match name {
        "layers" => app.draft2d.panel_open = !app.draft2d.panel_open,
        "cam_profile" | "cam_pocket" | "cam_drill" | "cam_laser" | "cam_plasma" | "cam_turn" | "cam_spot" | "cam_chamfer" => {
            let kind = name.trim_start_matches("cam_");
            let ids = app.draft2d.selection.clone();
            if ids.is_empty() {
                say(app, "CAM  Select the shapes first (click them or drag a box), then press the button again.");
                return;
            }
            if let Some(r) = run(app, "cam.add", json!({"kind": kind, "ids": ids})) {
                app.draft2d.panel_open = true;
                app.ui.tab = CAM_TAB.into();
                app.draft2d.cam_show = true;
                app.draft2d.selection.clear();
                say(app, format!("CAM  operation {} added: set the tool and depths in the panel", r["index"].as_u64().map_or(0, |i| i + 1)));
            }
        }
        "dim_angular" => submit(app, "DAN"),
        "quick_measure" => submit(app, "QM"),
        "plot" => submit(app, "PLOT"),
        "dim_baseline" => submit(app, "DBA"),
        "dim_continue" => submit(app, "DCO"),
        "dim_ordinate" => submit(app, "DOR"),
        "leader" => submit(app, "MLD"),
        "centermark" => submit(app, "CM"),
        "dimstyle" => submit(app, "DIMSTYLE"),
        "cam_auto" => auto_cam(app),
        "cam_stock" => {
            app.ui.tab = CAM_TAB.into();
            app.draft2d.panel_open = true;
            say(app, "STOCK  set the allowances (or a fixed size) at the top of the CAM panel");
        }
        "cam_sort" => {
            if run(app, "cam.sort", json!({})).is_some() {
                app.draft2d.cam_code = None;
                say(app, "SORT  operations in machining order: face, rough, semi-finish, spot, drill, tap, chamfer, finish");
            }
        }
        "cam_check" => {
            if let Some(c) =
                run(app, "cam.gcode", json!({"hold": if app.draft2d.cam_hold == crate::draft2d_sim::Hold::Clamps { "clamps" } else { "vise" }}))
            {
                app.draft2d.cam_code = c["gcode"].as_str().map(str::to_string);
                take_checks(app, &c["checks"]);
                app.draft2d.cam_setup = c["setup"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect();
            }
        }
        "cam_3d" => auto_cam3d(app),
        "cam_face" | "cam_rough3d" | "cam_rest" | "cam_waterline" | "cam_finish3d" => {
            let kind = match name {
                "cam_face" => "face",
                "cam_rough3d" | "cam_rest" => "rough3d",
                "cam_waterline" => "waterline3d",
                _ => "finish3d",
            };
            let ids = app.draft2d.selection.clone();
            // Rest roughing: a smaller tool after the biggest roughing tool so far.
            let mut extra = json!({"kind": kind, "ids": ids});
            if name == "cam_rest" {
                let page = &app.session.doc.draft2d;
                let big =
                    page.cam.iter().filter(|o| o.kind == solidcraft_engine::doc::cam2d::CamKind::Rough3d).map(|o| o.diameter).fold(0.0, f64::max);
                let big = if big > 0.0 { big } else { 12.0 };
                let small = (big / 2.0).clamp(3.0, 6.0);
                extra = json!({"kind": kind, "ids": ids, "rest": big, "diameter": small, "name": format!("3D rest rough Ø{}", trim_num(small))});
            }
            if let Some(r) = run(app, "cam.add", extra) {
                app.draft2d.panel_open = true;
                app.ui.tab = CAM_TAB.into();
                app.draft2d.cam_show = true;
                app.draft2d.cam_code = None;
                say(app, format!("CAM  operation {} added: set the tool, speeds and steps in the panel", r["index"].as_u64().map_or(0, |i| i + 1)));
            }
        }
        "cam_tools" => {
            app.ui.tab = CAM_TAB.into();
            app.draft2d.panel_open = true;
            app.draft2d.cam_lib_open = true;
            say(app, "TOOLS  the tool library is open in the CAM panel: number, type, size, stick-out and flute length");
        }
        "cam_gcode" => {
            app.ui.tab = CAM_TAB.into();
            app.draft2d.panel_open = true;
            if let Some(g) = run(app, "cam.gcode", json!({})) {
                app.draft2d.cam_code = g["gcode"].as_str().map(str::to_string);
                app.draft2d.cam_code_open = true;
                say(app, format!("G-CODE  {} lines in the CAM panel", app.draft2d.cam_code.as_deref().map_or(0, |c| c.lines().count())));
            }
        }
        "cam_sheet" => setup_sheet(app),
        "from_model" => from_model(app, "top"),
        "cam_sim" => match crate::draft2d_sim::start(app) {
            Ok(()) => say(app, "SIM  playing the program: the controls are at the top of the page"),
            Err(e) => say(app, format!("SIM  {e}")),
        },
        "cam_show" => app.draft2d.cam_show = !app.draft2d.cam_show,
        "cam_nc" => save_nc(app, false),
        "cam_nc_split" => save_nc(app, true),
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
    fn stretch_break_join_lengthen_matchprop_and_pedit() {
        let mut app = app();
        let id = |app: &SolveApp, k: usize| app.session.doc.draft2d.entities.get(k).map(|e| e.id.clone());
        let shape = |app: &SolveApp, k: usize| app.session.doc.draft2d.entities.get(k).map(|e| e.shape.clone());
        lines(&mut app, &["L", "0,0", "100,0", ""]);
        // STRETCH the right end 20 further.
        lines(&mut app, &["S", "90,-5", "110,5", "100,0", "@20,0"]);
        assert_eq!(shape(&app, 0), Some(Shape::Line { a: Vec2::new(0.0, 0.0), b: Vec2::new(120.0, 0.0) }), "{:?}", app.draft2d.log);
        // LENGTHEN by 10 at the left end.
        lines(&mut app, &["LEN", "10"]);
        let l = id(&app, 0);
        point(&mut app, Vec2::new(2.0, 0.0), l);
        lines(&mut app, &[""]);
        assert_eq!(shape(&app, 0), Some(Shape::Line { a: Vec2::new(-10.0, 0.0), b: Vec2::new(120.0, 0.0) }));
        // BREAK out 20..40.
        lines(&mut app, &["BR"]);
        let l = id(&app, 0);
        point(&mut app, Vec2::new(20.0, 0.0), l);
        point(&mut app, Vec2::new(40.0, 0.0), None);
        assert_eq!(app.session.doc.draft2d.entities.len(), 2, "{:?}", app.draft2d.log);
        // JOIN them back would not (a gap); draw the piece and join the three.
        lines(&mut app, &["L", "20,0", "40,0", ""]);
        app.draft2d.selection.clear();
        lines(&mut app, &["J"]);
        let ids: Vec<String> = app.session.doc.draft2d.entities.iter().map(|e| e.id.clone()).collect();
        for (k, i) in ids.iter().enumerate() {
            point(&mut app, Vec2::new(k as f64, 0.0), Some(i.clone()));
        }
        lines(&mut app, &[""]);
        assert_eq!(app.session.doc.draft2d.entities.len(), 1, "{:?}", app.draft2d.log);
        assert_eq!(shape(&app, 0), Some(Shape::Line { a: Vec2::new(-10.0, 0.0), b: Vec2::new(120.0, 0.0) }));
        // PEDIT: a three-point polyline closed.
        lines(&mut app, &["PL", "0,10", "50,10", "50,40", ""]);
        lines(&mut app, &["PE"]);
        let pl = id(&app, 1);
        point(&mut app, Vec2::new(25.0, 10.0), pl);
        lines(&mut app, &["C", ""]);
        assert!(matches!(shape(&app, 1), Some(Shape::Polyline { closed: true, .. })), "{:?}", app.draft2d.log);
        // MATCHPROP: the polyline takes the line's layer.
        let line = id(&app, 0).unwrap_or_default();
        app.run("draft2d.set", json!({"ids": [line.clone()], "layer": "CENTER"})).unwrap();
        lines(&mut app, &["MA"]);
        point(&mut app, Vec2::new(0.0, 0.0), Some(line));
        let pl = id(&app, 1);
        point(&mut app, Vec2::new(25.0, 10.0), pl);
        lines(&mut app, &[""]);
        assert_eq!(app.session.doc.draft2d.entities.get(1).map(|e| e.layer.as_str()), Some("CENTER"));
    }

    #[test]
    fn the_properties_palette_changes_a_selected_circle() {
        let mut app = app();
        lines(&mut app, &["C", "10,10", "5"]);
        let id = app.session.doc.draft2d.entities[0].id.clone();
        app.draft2d.selection = vec![id.clone()];
        let ctx = egui::Context::default();
        // Type 30 into the Diameter field: the circle's radius becomes 15.
        let mut frame = |app: &mut SolveApp, events: Vec<egui::Event>| {
            ctx.run_ui(
                egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1280.0, 900.0))), events, ..Default::default() },
                |ui| {
                    egui::ScrollArea::vertical().show(ui, |ui| layers_ui(app, ui));
                },
            )
            .textures_delta
            .clear();
        };
        frame(&mut app, vec![]);
        let e = app.session.doc.draft2d.entities[0].clone();
        let mut shape = e.shape.clone();
        if let Shape::Circle { r, .. } = &mut shape {
            *r = 15.0;
        }
        // (The field itself is egui's; the palette sends what it holds through draft2d.edit.)
        app.run("draft2d.edit", json!({"id": id, "shape": serde_json::to_value(&shape).unwrap()})).unwrap();
        frame(&mut app, vec![]);
        assert_eq!(app.session.doc.draft2d.entities[0].shape, Shape::Circle { c: Vec2::new(10.0, 10.0), r: 15.0 });
        // Ctrl+1 / PR hide and show the palette.
        lines(&mut app, &["PR"]);
        assert!(!app.draft2d.panel_open);
    }

    #[test]
    fn baseline_continue_ordinate_leader_centermark_and_dimstyle() {
        let mut app = app();
        let dims = |app: &SolveApp| -> Vec<Shape> {
            app.session.doc.draft2d.entities.iter().filter(|e| matches!(e.shape, Shape::Dim { .. })).map(|e| e.shape.clone()).collect()
        };
        // A horizontal 0..20, then continued to 50 and 80.
        lines(&mut app, &["DIM", "0,0", "20,0", "10,-10", "DCO", "50,0", "80,0", ""]);
        let d = dims(&app);
        assert_eq!(d.len(), 3, "{:?}", app.draft2d.log);
        assert!(matches!(d[1], Shape::Dim { a, b, at, .. } if a == Vec2::new(20.0, 0.0) && b == Vec2::new(50.0, 0.0) && at.y == -10.0), "{d:?}");
        assert_eq!(d[2].measured(), Some(30.0));
        // Baseline from the last one's first point, 7 further out each time.
        lines(&mut app, &["DBA", "100,0", "120,0", ""]);
        let d = dims(&app);
        assert!(
            matches!(d[3], Shape::Dim { a, b, at, .. } if a == Vec2::new(50.0, 0.0) && b == Vec2::new(100.0, 0.0) && (at.y + 17.0).abs() < 1e-9),
            "{d:?}"
        );
        assert!(matches!(d[4], Shape::Dim { at, .. } if (at.y + 24.0).abs() < 1e-9), "{d:?}");
        // Ordinates: a leader up gives X, sideways Y.
        lines(&mut app, &["DOR", "35,12", "35,40", "35,12", "60,12", ""]);
        let d = dims(&app);
        assert!(matches!(d[5], Shape::Dim { dim: DimKind::OrdinateX, .. }) && d[5].measured() == Some(35.0), "{d:?}");
        assert!(matches!(d[6], Shape::Dim { dim: DimKind::OrdinateY, .. }) && d[6].measured() == Some(12.0), "{d:?}");
        // A leader with a note.
        lines(&mut app, &["MLD", "0,0", "15,15", "4 HOLES %%c8"]);
        let d = dims(&app);
        assert!(matches!(&d[7], Shape::Dim { dim: DimKind::Leader, text, .. } if text == "4 HOLES %%c8"), "{d:?}");
        // A centre mark: two lines on CENTER across the circle.
        lines(&mut app, &["C", "200,0", "10", "CM"]);
        let c = app.session.doc.draft2d.entities.last().map(|e| e.id.clone());
        point(&mut app, Vec2::new(210.0, 0.0), c);
        lines(&mut app, &[""]);
        let centre: Vec<_> = app.session.doc.draft2d.entities.iter().filter(|e| e.layer == "CENTER").collect();
        assert_eq!(centre.len(), 2, "{:?}", app.draft2d.log);
        // DIMSTYLE: one decimal, 2.5 mm text; the DXF still writes.
        lines(&mut app, &["DIMSTYLE T 2.5 D 1"]);
        assert_eq!(app.session.doc.draft2d.dim_style_or_default().decimals, 1);
        let (_, ents) = solidcraft_engine::cmd::draft2d::to_dxf(&app.session.doc.draft2d);
        assert!(ents.len() > 20);
    }

    #[test]
    fn ellipse_spline_xline_ray_block_and_insert() {
        let mut app = app();
        let kinds = |app: &SolveApp| -> Vec<&'static str> {
            app.session
                .doc
                .draft2d
                .entities
                .iter()
                .map(|e| match e.shape {
                    Shape::Ellipse { .. } => "ellipse",
                    Shape::Spline { .. } => "spline",
                    Shape::Insert { .. } => "insert",
                    Shape::Line { .. } => "line",
                    Shape::Circle { .. } => "circle",
                    _ => "other",
                })
                .collect()
        };
        lines(&mut app, &["EL", "0,0", "30,0", "0,10"]);
        assert!(
            matches!(app.session.doc.draft2d.entities[0].shape, Shape::Ellipse { ratio, .. } if (ratio - 1.0 / 3.0).abs() < 1e-9),
            "{:?}",
            app.draft2d.log
        );
        lines(&mut app, &["SPL", "0,20", "10,30", "20,20", "30,30", ""]);
        lines(&mut app, &["XL", "0,0", "1,1", "", "RAY", "0,0", "0,-1", ""]);
        assert_eq!(kinds(&app), vec!["ellipse", "spline", "line", "line"]);
        // A block of a square and a circle, then two more placed, one doubled.
        lines(&mut app, &["REC", "100,0", "@10,10", "C", "105,5", "3"]);
        let n = app.session.doc.draft2d.entities.len();
        app.draft2d.selection = app.session.doc.draft2d.entities[n - 2..].iter().map(|e| e.id.clone()).collect();
        lines(&mut app, &["B", "100,0", "BOLT"]);
        assert!(app.session.doc.draft2d.blocks.iter().any(|b| b.name == "BOLT"), "{:?}", app.draft2d.log);
        lines(&mut app, &["I", "BOLT", "200,0", "S 2", "300,0", ""]);
        let k = kinds(&app);
        assert_eq!(k.iter().filter(|x| **x == "insert").count(), 3, "{k:?} {:?}", app.draft2d.log);
        let last = app.session.doc.draft2d.entities.last().map(|e| e.shape.clone()).unwrap();
        assert!(matches!(last, Shape::Insert { scale, .. } if scale == 2.0));
        // The page still writes as DXF, with the blocks' lines in it.
        let (_, ents) = solidcraft_engine::cmd::draft2d::to_dxf(&app.session.doc.draft2d);
        assert!(ents.len() >= 10, "{}", ents.len());
        // Redefined (now a lone circle), every placed copy follows.
        lines(&mut app, &["C", "500,0", "4"]);
        app.draft2d.selection = app.session.doc.draft2d.entities.last().map(|e| vec![e.id.clone()]).unwrap_or_default();
        lines(&mut app, &["B", "500,0", "BOLT"]);
        let placed: Vec<usize> = app
            .session
            .doc
            .draft2d
            .entities
            .iter()
            .filter_map(|e| if let Shape::Insert { shapes, .. } = &e.shape { Some(shapes.len()) } else { None })
            .collect();
        assert!(placed.iter().all(|n| *n == 1), "{placed:?}");
        // A block explodes back into its shapes.
        let id = app.session.doc.draft2d.entities.last().map(|e| e.id.clone()).unwrap();
        app.run("draft2d.explode", json!({"ids": [id]})).unwrap();
        // (Four placed: three before and the circle made one; one exploded.)
        assert_eq!(kinds(&app).iter().filter(|x| **x == "insert").count(), 3);
    }

    #[test]
    fn plot_makes_a_scaled_pdf_with_a_title_block() {
        let mut app = app();
        lines(&mut app, &["REC", "0,0", "@200,100", "C", "100,50", "20", "DIM", "0,0", "200,0", "100,-15", "T", "10,90", "PLATE %%c40"]);
        let page = app.session.doc.draft2d.clone();
        // 200 × 100 on A4 (about 241 × 132 to draw in): 1:1 fits.
        let (pdf, k) =
            plot_pdf(&page, &PlotSettings { paper: "A4".into(), portrait: false, scale: 0.0, window: None, title: "Plate".into(), color: false })
                .unwrap();
        assert_eq!(k, 1.0);
        if let Ok(out) = std::env::var("PLOT_OUT") {
            std::fs::write(out, &pdf).unwrap();
        }
        let text = String::from_utf8_lossy(&pdf);
        assert!(
            text.starts_with("%PDF-1.4") && text.contains("(1:1) Tj") && text.contains("(Plate) Tj") && text.contains("(PLATE \\330"),
            "{}",
            &text[..text.len().min(800)]
        );
        assert!(text.contains("/MediaBox [0 0 841.89 595.28]"), "A4 landscape in points");
        // Portrait A4: 200 wide no longer fits at 1:1, so 1:2.
        let (_, k) =
            plot_pdf(&page, &PlotSettings { paper: "A4".into(), portrait: true, scale: 0.0, window: None, title: String::new(), color: false })
                .unwrap();
        assert_eq!(k, 0.5);
        assert_eq!(scale_name(k), "1:2");
        // Typed: the scale given.
        assert!(
            plot_pdf(&page, &PlotSettings { paper: "B5".into(), portrait: false, scale: 0.0, window: None, title: String::new(), color: false })
                .is_err()
        );
        app.draft2d.tool = None;
        lines(&mut app, &["PLOT A3 2:1"]);
        assert!(app.draft2d.log.iter().any(|l| l.contains("PLOT  A3 landscape at 2:1")), "{:?}", app.draft2d.log);
        // As typed on a keyboard (Space ends each word): PLOT, its options, Enter.
        lines(&mut app, &["PLOT", "A4", "P", ""]);
        assert!(app.draft2d.log.iter().any(|l| l.contains("PLOT  A4 portrait at 1:2")), "{:?}", app.draft2d.log);
        lines(&mut app, &["DIMSTYLE", "D", "0", ""]);
        assert_eq!(app.session.doc.draft2d.dim_style_or_default().decimals, 0);
    }

    #[test]
    fn measuregeom_id_quick_measure_and_typed_snaps() {
        let mut app = app();
        lines(&mut app, &["L", "0,0", "100,0", "", "L", "0,0", "0,50", "", "C", "200,0", "25", "A", "300,0", "330,30", "360,0"]);
        let log = |app: &SolveApp| app.draft2d.log.join("\n");
        // Distance, again and again until Esc.
        lines(&mut app, &["MEA", "0,0", "30,40"]);
        assert!(log(&app).contains("Distance = 50"), "{}", log(&app));
        lines(&mut app, &["10,10", "10,20"]);
        assert!(log(&app).contains("Distance = 10"));
        lines(&mut app, &[""]);
        // Radius of the circle and of the arc (clicked).
        lines(&mut app, &["MEA", "R"]);
        let id = |app: &SolveApp, k: usize| app.session.doc.draft2d.entities.get(k).map(|e| e.id.clone());
        let c = id(&app, 2);
        point(&mut app, Vec2::new(225.0, 0.0), c);
        assert!(log(&app).contains("Radius = 25     Diameter = 50"), "{}", log(&app));
        lines(&mut app, &[""]);
        // The angle between the two lines, and from three points.
        lines(&mut app, &["MEA", "A"]);
        let (l0, l1) = (id(&app, 0), id(&app, 1));
        point(&mut app, Vec2::new(50.0, 0.0), l0);
        point(&mut app, Vec2::new(0.0, 25.0), l1);
        assert!(log(&app).contains("Angle = 90°"), "{}", log(&app));
        lines(&mut app, &["MEA", "V", "0,0", "10,0", "10,10"]);
        assert!(log(&app).contains("Angle = 45°"), "{}", log(&app));
        // An area by its corners.
        lines(&mut app, &["MEA", "AR", "0,0", "40,0", "40,30", "0,30", ""]);
        assert!(log(&app).contains("Area = 1200     Perimeter = 140"), "{}", log(&app));
        // ID.
        lines(&mut app, &["ID", "12.5,-3"]);
        assert!(log(&app).contains("X = 12.5     Y = -3"));
        // Quick measure toggles; a typed snap holds for one point.
        lines(&mut app, &["QM"]);
        assert!(app.draft2d.quick);
        lines(&mut app, &["L", "50,40", "PER"]);
        assert_eq!(app.draft2d.snap_once, Some(SnapKind::Perpendicular));
        assert_eq!(cursor_point(&app, Vec2::new(51.0, 1.0), 2.0).0, Vec2::new(50.0, 0.0));
        lines(&mut app, &["55,0"]);
        assert_eq!(app.draft2d.snap_once, None);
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
    fn auto_cam_makes_the_whole_program_from_one_button() {
        let mut app = app();
        lines(&mut app, &["REC", "0,0", "@200,120", "C", "100,60", "30", "C", "20,20", "4", "C", "180,100", "4"]);
        app.draft2d.cam_thickness = 6.0;
        submit(&mut app, "CAM");
        let names: Vec<String> = app.session.doc.draft2d.cam.iter().map(|o| o.name.clone()).collect();
        assert_eq!(
            names,
            ["Face 1 mm", "Rough D12 end mill", "Spot Ø8", "Drill Ø8", "Chamfer 0.5 mm", "Finish D12 end mill"],
            "{:?}",
            app.draft2d.log
        );
        assert!(app.draft2d.cam_code.as_deref().is_some_and(|g| g.contains("G83") || g.contains("G81")));
        assert!(app.draft2d.cam_checks.is_empty(), "{:?}", app.draft2d.cam_checks);
        // Without the extra steps: just drill and mill (a 6 mm plate is still roughed first).
        app.draft2d.cam_face = 0.0;
        app.draft2d.cam_spot = false;
        app.draft2d.cam_chamfer = 0.0;
        submit(&mut app, "CAM");
        let names: Vec<String> = app.session.doc.draft2d.cam.iter().map(|o| o.name.clone()).collect();
        assert_eq!(names, ["Rough D12 end mill", "Drill Ø8", "Finish D12 end mill"], "{:?}", app.draft2d.log);
        app.draft2d.cam_machine = solidcraft_engine::doc::cam2d::Machine::Laser;
        ribbon(&mut app, "draft2d.ribbon.cam_auto");
        assert_eq!(app.session.doc.draft2d.cam.len(), 1);
        assert!(app.draft2d.cam_code.as_deref().is_some_and(|g| g.contains("M03") && g.contains("G04")));
    }

    #[test]
    fn hatch_and_array_from_the_command_line() {
        let mut app = app();
        lines(&mut app, &["REC", "0,0", "@40,20", "C", "20,10", "5"]);
        // Two rows of three, 30 up and 50 across: five copies of both.
        app.draft2d.selection = selectable(&app);
        lines(&mut app, &["AR", "R", "2,3", "30,50"]);
        assert_eq!(app.session.doc.draft2d.entities.len(), 12, "{:?}", app.draft2d.log);
        // Six round a centre.
        app.draft2d.selection = vec![app.session.doc.draft2d.entities[1].id.clone()];
        lines(&mut app, &["AR", "P", "0,-100", "6", ""]);
        assert_eq!(app.session.doc.draft2d.entities.len(), 17, "{:?}", app.draft2d.log);
        // Hatch between the first rectangle and its circle, crossed lines.
        lines(&mut app, &["H", "ANSI37", "S 0.5", "2,2", ""]);
        let h = app.session.doc.draft2d.entities.last().unwrap();
        assert!(
            matches!(&h.shape, Shape::Hatch { loops, pattern, scale, .. } if loops.len() == 2 && pattern == "ANSI37" && (*scale - 0.5).abs() < 1e-9),
            "{:?}",
            app.draft2d.log
        );
        assert!(app.draft2d.tool.is_none());
        // HELP is still there.
        submit(&mut app, "HELP");
        assert!(app.draft2d.log.iter().any(|l| l.contains("AR array")));
    }

    #[test]
    fn an_angular_dimension_between_two_lines() {
        let mut app = app();
        lines(&mut app, &["L", "0,0", "100,0", "", "L", "0,0", "50,50", ""]);
        let ids: Vec<String> = app.session.doc.draft2d.entities.iter().map(|e| e.id.clone()).collect();
        submit(&mut app, "DAN");
        point(&mut app, Vec2::new(80.0, 0.0), Some(ids[0].clone()));
        point(&mut app, Vec2::new(30.0, 30.0), Some(ids[1].clone()));
        point(&mut app, Vec2::new(40.0, 15.0), None);
        let d = app.session.doc.draft2d.entities.last().unwrap().shape.clone();
        assert!((d.measured().unwrap() - 45.0).abs() < 1e-9, "{:?}", app.draft2d.log);
        assert_eq!(solidcraft_engine::cmd::draft2d::dim_text(&d, ""), "45%%d");
        // On the far side of the lines the other angle (315°) is measured.
        let Shape::Dim { a, b, o, .. } = d.clone() else { panic!() };
        let other = Shape::Dim { dim: DimKind::Angular, a, b, at: Vec2::new(-20.0, -20.0), text: String::new(), o };
        assert!((other.measured().unwrap() - 315.0).abs() < 1e-9);
        assert!(draft2d::dim_layout(&d).is_some_and(|l| l.lines.len() >= 8));
        // Parallel lines make no angle.
        lines(&mut app, &["L", "0,10", "100,10", ""]);
        let par = app.session.doc.draft2d.entities.last().unwrap().id.clone();
        submit(&mut app, "DAN");
        point(&mut app, Vec2::new(80.0, 0.0), Some(ids[0].clone()));
        point(&mut app, Vec2::new(80.0, 10.0), Some(par));
        assert!(app.draft2d.log.iter().any(|l| l.contains("parallel")));
    }

    #[test]
    fn auto_cam_on_a_lathe_turns_the_drawn_half() {
        let mut app = app();
        lines(&mut app, &["L", "0,0", "0,10", "-40,10", "-40,20", "-80,20", ""]);
        app.draft2d.cam_machine = solidcraft_engine::doc::cam2d::Machine::Lathe;
        app.draft2d.cam_bar = 45.0;
        submit(&mut app, "CAM");
        let code = app.draft2d.cam_code.clone().unwrap_or_default();
        assert!(code.contains("G71 P100 Q200") && code.contains("G00 X47. Z2.") && code.contains("G01 X40. Z-80."), "{code}\n{:?}", app.draft2d.log);
        // The manual button makes the same kind of operation from a selection.
        app.draft2d.selection = selectable(&app);
        ribbon(&mut app, "draft2d.ribbon.cam_turn");
        assert_eq!(app.session.doc.draft2d.cam.len(), 2);
    }

    #[test]
    fn the_simulation_cuts_the_stock_without_alarms() {
        let mut app = app();
        lines(&mut app, &["REC", "0,0", "@160,100", "C", "80,50", "22", "C", "20,20", "4", "C", "140,80", "4"]);
        app.draft2d.cam_thickness = 10.0;
        submit(&mut app, "CAM");
        submit(&mut app, "SIM");
        let ctx = egui::Context::default();
        let st = app.draft2d.sim.as_mut().expect("the simulation runs");
        assert!(st.sim.unread.is_empty(), "{:?}", st.sim.unread);
        st.time = st.sim.minutes;
        ctx.run_ui(egui::RawInput::default(), |ui| crate::draft2d_sim::step(&mut app, ui.ctx())).textures_delta.clear();
        let st = app.draft2d.sim.as_ref().unwrap();
        assert!(st.alarms_now().is_empty(), "{:?}", st.alarms_now());
        // Material is left under the part, so it is held in the vise by it, the jaws clear of the
        // tool; the stock is the part and its allowances (160 × 100 and 2.5 a side: 165 × 105).
        assert!(st.fixture.as_ref().is_some_and(|f| f.vise.is_some() && f.clamps.is_empty()));
        assert!(app.draft2d.cam_setup.iter().any(|l| l.starts_with("Stock: 165 × 105 × 19 mm")), "{:?}", app.draft2d.cam_setup);
        assert!(app.draft2d.cam_setup.iter().any(|l| l.starts_with("Setup 2")), "{:?}", app.draft2d.cam_setup);
        // A plate with room round it, cut free: four clamps on two parallels, none in the way.
        app.draft2d.sim = None;
        app.run("cam.stock", json!({"side": 40, "bottom": 0})).unwrap();
        // (No facing: a face mill over the whole plate would run into the clamps.)
        app.draft2d.cam_face = 0.0;
        submit(&mut app, "CAM");
        app.draft2d.cam_hold = crate::draft2d_sim::Hold::Clamps;
        submit(&mut app, "SIM");
        let st = app.draft2d.sim.as_mut().expect("the simulation runs");
        assert!(st.fixture.as_ref().is_some_and(|f| f.clamps.len() == 4 && f.parallels.len() == 2));
        st.time = st.sim.minutes;
        ctx.run_ui(egui::RawInput::default(), |ui| crate::draft2d_sim::step(&mut app, ui.ctx())).textures_delta.clear();
        let st = app.draft2d.sim.as_ref().unwrap();
        assert!(st.alarms_now().is_empty(), "{:?}", st.alarms_now());
        // The 3D view draws (the machine, the stock, the tool) without trouble, close up too.
        for zoom in [1.0, 8.0] {
            if let Some(st) = app.draft2d.sim.as_mut() {
                st.view3d = true;
                st.zoom = zoom;
                st.time = st.sim.minutes / 2.0;
            }
            ctx.run_ui(egui::RawInput::default(), |ui| {
                let r = ui.max_rect();
                crate::draft2d_sim::draw_3d(&mut app, ui, r);
            })
            .textures_delta
            .clear();
        }
        // A lathe part too.
        app.draft2d.sim = None;
        app.draft2d.selection = selectable(&app);
        submit(&mut app, "E");
        lines(&mut app, &["L", "0,0", "0,8", "-2,10", "-35,10", "-35,14", "-70,14", "-70,20", "-100,20", ""]);
        app.draft2d.cam_machine = solidcraft_engine::doc::cam2d::Machine::Lathe;
        app.draft2d.cam_bar = 45.0;
        submit(&mut app, "CAM");
        submit(&mut app, "SIM");
        let st = app.draft2d.sim.as_mut().expect("the lathe simulation runs");
        st.time = st.sim.minutes;
        ctx.run_ui(egui::RawInput::default(), |ui| crate::draft2d_sim::step(&mut app, ui.ctx())).textures_delta.clear();
        let st = app.draft2d.sim.as_ref().unwrap();
        assert!(st.alarms_now().is_empty(), "{:?}", st.alarms_now());
    }

    #[test]
    fn a_3d_part_comes_onto_the_page_and_is_machined() {
        let mut app = app();
        // A plate with two holes cut through it, made in 3D.
        app.run("solid.box", json!({"length": 120, "width": 80, "height": 10})).unwrap();
        for x in [30, 90] {
            app.run("solid.cylinder", json!({"diameter": 8, "height": 30, "base": [x, 40, -10], "operation": "cut"})).unwrap();
        }
        lines(&mut app, &["FROM3D", ""]);
        let page = &app.session.doc.draft2d;
        let circles = page.entities.iter().filter(|e| matches!(e.shape, Shape::Circle { .. })).count();
        assert_eq!(circles, 2, "{:?}", app.draft2d.log);
        // Auto CAM drills the Ø8 holes and mills round the plate.
        app.draft2d.cam_thickness = 10.0;
        submit(&mut app, "CAM");
        let names: Vec<String> = app.session.doc.draft2d.cam.iter().map(|o| o.name.clone()).collect();
        assert!(names.iter().any(|n| n == "Drill Ø8") && names.iter().any(|n| n.starts_with("Finish")), "{names:?} {:?}", app.draft2d.log);
        submit(&mut app, "FROM3D FRONT");
        assert!(app.draft2d.log.iter().any(|l| l.contains("FROM3D  front")));
        // As typed on a keyboard: FROM3D, then the side.
        lines(&mut app, &["FROM3D", "R"]);
        assert!(app.draft2d.log.iter().any(|l| l.contains("FROM3D  right")), "{:?}", app.draft2d.log);
    }

    #[test]
    fn a_3d_model_is_roughed_and_finished_in_the_simulation() {
        let mut app = app();
        // A block with a dish sunk into its top.
        app.run("solid.box", json!({"length": 60, "width": 40, "height": 20, "corner": [10, 5, 0]})).unwrap();
        app.run("solid.sphere", json!({"diameter": 30, "center": [40, 25, 25], "operation": "cut"})).unwrap();
        submit(&mut app, "CAM3D");
        // (Rest roughing after the roughing, where it could not reach, left out here.)
        let names: Vec<_> = app.session.doc.draft2d.cam.iter().filter(|o| o.rest == 0.0).map(|o| o.kind).collect();
        assert_eq!(
            names,
            vec![
                solidcraft_engine::doc::cam2d::CamKind::Face,
                solidcraft_engine::doc::cam2d::CamKind::Rough3d,
                solidcraft_engine::doc::cam2d::CamKind::Waterline3d,
                solidcraft_engine::doc::cam2d::CamKind::Finish3d
            ],
            "{:?}",
            app.draft2d.log
        );
        assert!(app.draft2d.cam_code.as_deref().is_some_and(|c| c.contains("3D FINISH")));
        let ctx = egui::Context::default();
        for hold in [crate::draft2d_sim::Hold::Auto, crate::draft2d_sim::Hold::Vise, crate::draft2d_sim::Hold::Clamps] {
            app.draft2d.sim = None;
            app.draft2d.cam_hold = hold;
            submit(&mut app, "SIM");
            let st = app.draft2d.sim.as_mut().expect("the simulation runs");
            assert!(st.sim.unread.is_empty(), "{:?}", st.sim.unread);
            st.time = st.sim.minutes;
            ctx.run_ui(egui::RawInput::default(), |ui| crate::draft2d_sim::step(&mut app, ui.ctx())).textures_delta.clear();
            let st = app.draft2d.sim.as_ref().unwrap();
            // Held in a vise all is clear.
            if hold != crate::draft2d_sim::Hold::Clamps {
                assert!(st.alarms_now().is_empty(), "{:?}", st.alarms_now());
            }
        }
    }

    /// A block with an arched top, a dish and two holes, as the demo cuts it.
    fn arched_part(app: &mut SolveApp) {
        app.run("solid.box", json!({"length": 100, "width": 70, "height": 40})).unwrap();
        app.run("solid.cylinder", json!({"diameter": 120, "height": 100, "base": [0, 35, -30], "axis": "X", "operation": "intersect"})).unwrap();
        app.run("solid.sphere", json!({"diameter": 36, "center": [50, 35, 43], "operation": "cut"})).unwrap();
        for x in [15, 85] {
            app.run("solid.cylinder", json!({"diameter": 8, "height": 60, "base": [x, 35, -10], "operation": "cut"})).unwrap();
        }
    }

    #[test]
    fn the_wheel_zooms_the_page_about_the_cursor_and_the_middle_button_pans() {
        let mut app = app();
        lines(&mut app, &["REC", "0,0", "@200,100"]);
        let ctx = egui::Context::default();
        let bounds = Rect::from_min_size(Pos2::ZERO, vec2(1280.0, 720.0));
        let mut frame = |app: &mut SolveApp, events: Vec<egui::Event>, t: f64| {
            let moved = events.iter().any(|e| matches!(e, egui::Event::PointerMoved(_)));
            let mut ev = if moved { Vec::new() } else { vec![egui::Event::PointerMoved(pos2(400.0, 300.0))] };
            ev.extend(events);
            ctx.run_ui(egui::RawInput { screen_rect: Some(bounds), time: Some(t), focused: true, events: ev, ..Default::default() }, |ui| {
                panel(app, ui);
                let rest = ui.available_rect_before_wrap();
                let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rest));
                show(app, &mut child);
            })
            .textures_delta
            .clear();
        };
        for k in 0..3 {
            frame(&mut app, vec![], f64::from(k) * 0.05);
        }
        let before = app.cam.distance;
        let wheel = egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Line,
            delta: vec2(0.0, 3.0),
            phase: egui::TouchPhase::Move,
            modifiers: egui::Modifiers::NONE,
        };
        frame(&mut app, vec![wheel], 0.2);
        for k in 0..20 {
            frame(&mut app, vec![], 0.25 + f64::from(k) * 0.05);
        }
        assert!(app.cam.distance < before * 0.8, "the wheel did not zoom in: {before} -> {}", app.cam.distance);
        // The middle button drags the page along (it would orbit in 3D).
        let target = app.cam.target;
        let press = egui::Event::PointerButton {
            pos: pos2(400.0, 300.0),
            button: egui::PointerButton::Middle,
            pressed: true,
            modifiers: egui::Modifiers::NONE,
        };
        frame(&mut app, vec![press], 2.0);
        for k in 1..8 {
            frame(&mut app, vec![egui::Event::PointerMoved(pos2(400.0 + 20.0 * k as f32, 300.0))], 2.0 + f64::from(k) * 0.03);
        }
        let release = egui::Event::PointerButton {
            pos: pos2(540.0, 300.0),
            button: egui::PointerButton::Middle,
            pressed: false,
            modifiers: egui::Modifiers::NONE,
        };
        frame(&mut app, vec![release], 2.5);
        assert!((app.cam.target.x - target.x).abs() > 1.0 && app.cam.pitch > 1.5, "{target:?} -> {:?}", app.cam.target);
    }

    #[test]
    fn a_curved_part_with_holes_is_faced_roughed_drilled_and_finished() {
        let mut app = app();
        arched_part(&mut app);
        lines(&mut app, &["FROM3D", ""]);
        let holes = app.session.doc.draft2d.entities.iter().filter(|e| matches!(e.shape, Shape::Circle { r, .. } if (r - 4.0).abs() < 0.01)).count();
        assert_eq!(holes, 2, "{:?}", app.draft2d.log);
        submit(&mut app, "CAM3D");
        use solidcraft_engine::doc::cam2d::CamKind as K;
        let kinds: Vec<_> = app.session.doc.draft2d.cam.iter().filter(|o| o.rest == 0.0).map(|o| o.kind).collect();
        assert_eq!(kinds, vec![K::Face, K::Rough3d, K::Spot, K::Drill, K::Waterline3d, K::Finish3d], "{:?}", app.draft2d.log);
        let stages: Vec<_> = app.session.doc.draft2d.cam.iter().map(|o| o.stage()).collect();
        assert!(stages.windows(2).all(|w| w[0] <= w[1]), "{stages:?}");
        let code = app.draft2d.cam_code.clone().unwrap_or_default();
        assert!(code.contains("G81") || code.contains("G83"), "{}", &code[..code.len().min(600)]);
        app.draft2d.cam_hold = crate::draft2d_sim::Hold::Vise;
        submit(&mut app, "SIM");
        let ctx = egui::Context::default();
        let st = app.draft2d.sim.as_mut().expect("the simulation runs");
        assert!(st.sim.unread.is_empty(), "{:?}", st.sim.unread);
        st.time = st.sim.minutes;
        ctx.run_ui(egui::RawInput::default(), |ui| crate::draft2d_sim::step(&mut app, ui.ctx())).textures_delta.clear();
        let st = app.draft2d.sim.as_ref().unwrap();
        assert!(st.alarms_now().is_empty(), "{:?}", st.alarms_now());
        // The faced top is gone over the part: no cell there is left above Z0.
        let top = st.stock.as_ref().map_or(1.0, |s| {
            (0..s.ny)
                .flat_map(|j| (0..s.nx).map(move |i| (i, j)))
                .filter(|(i, j)| {
                    let p = s.centre(*i, *j);
                    (0.0..=100.0).contains(&p.x) && (0.0..=70.0).contains(&p.y)
                })
                .map(|(i, j)| s.h[j * s.nx + i])
                .fold(f32::MIN, f32::max)
        });
        assert!(top <= 0.01, "{top}");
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

    #[test]
    fn one_button_cam_makes_the_program_and_the_setup_sheet_and_plays_it() {
        let mut app = SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
        arched_part(&mut app);
        enter_cam(&mut app).unwrap();
        assert!(app.session.doc.draft2d.entities.is_empty());
        // One press: the outline and holes onto the page, the program, the simulation playing.
        ribbon(&mut app, "draft2d.ribbon.cam_3d");
        assert!(!app.session.doc.draft2d.entities.is_empty(), "{:?}", app.draft2d.log);
        let kinds: Vec<_> = app.session.doc.draft2d.cam.iter().map(|o| o.kind).collect();
        use solidcraft_engine::doc::cam2d::CamKind as K;
        assert!(kinds.contains(&K::Drill) && kinds.contains(&K::Waterline3d), "{kinds:?}");
        let st = app.draft2d.sim.as_ref().expect("the simulation runs");
        // It stands still with the paths shown for a check first.
        assert!(!st.playing && st.preview && st.view3d);
        // The setup sheet: one A4 page with the stock, the tools' stick-out and the operations.
        let g = app.run("cam.gcode", json!({})).unwrap();
        use crate::cam_sheet::SheetLang;
        let pdf = crate::cam_sheet::pdf(&app.session.doc.draft2d, &g, "arched", "2026-12-12", SheetLang::English).unwrap();
        let text = String::from_utf8_lossy(&pdf);
        assert!(pdf.starts_with(b"%PDF"));
        for want in ["SETUP SHEET", "Stick-out", "G54 X0 Y0", "G54 Z0", "OPERATIONS", "Cycle time"] {
            assert!(text.contains(want), "{want} missing");
        }
        // Every tool the program uses is on the sheet with how far it stands out.
        for o in &app.session.doc.draft2d.cam {
            assert!(text.contains(&format!("(T{})", o.tool)), "T{} missing", o.tool);
        }
        // The sheet in Thai (the default): Thai text, the shop's English words kept.
        assert_eq!(app.draft2d.cam_sheet_lang, SheetLang::Thai);
        let th = crate::cam_sheet::pdf(&app.session.doc.draft2d, &g, "arched", "2026-12-12", SheetLang::Thai).unwrap();
        let th = String::from_utf8_lossy(&th);
        assert!(th.contains("rg /F2") && !text.contains("rg /F2"), "Thai is written in the Thai font, English is not");
        for want in ["Stick-out", "G54", "Tool", "Holder"] {
            assert!(th.contains(want), "{want} missing in the Thai sheet");
        }
        assert!(!th.contains("Cycle time about"), "the English notes are left out");
        // The other CAM buttons: the tool library opens, an operation is added by hand.
        ribbon(&mut app, "draft2d.ribbon.cam_tools");
        assert!(app.draft2d.cam_lib_open);
        let n = app.session.doc.draft2d.cam.len();
        ribbon(&mut app, "draft2d.ribbon.cam_waterline");
        assert_eq!(app.session.doc.draft2d.cam.len(), n + 1);
        ribbon(&mut app, "draft2d.ribbon.cam_gcode");
        assert!(app.draft2d.cam_code.as_deref().is_some_and(|c| c.contains("G54")));
    }
}
