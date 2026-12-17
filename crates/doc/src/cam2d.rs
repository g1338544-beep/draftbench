//! CAM on the 2D page: 2.5-axis milling (profile, pocket, drilling) and 2D cutting (laser or
//! plasma) of the page's shapes, as tool paths and Fanuc-style G-code. Millimetres throughout;
//! the work's top is Z0 and cuts go down to negative Z.
//!
//! The paths keep their arcs: a circle is cut with G02/G03, and a profile offset round a corner
//! gets an arc round that corner, so the G-code is short and the part keeps its shape. Milling
//! climbs (with a clockwise spindle: outside profiles run clockwise, inside ones and pockets
//! counter-clockwise).

use serde::{Deserialize, Serialize};
use solidcraft_geom::Vec2;

use crate::draft2d::{Draft2d, Shape};

/// Most operations on one page, and most moves one operation may make.
pub const MAX_OPS: usize = 200;
const MAX_MOVES: usize = 2_000_000;
const MAX_PASSES: usize = 1000;
const MAX_RINGS: usize = 2000;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CamKind {
    /// Mill round the shapes (outside, inside or on the line), in passes down to the depth.
    #[default]
    Profile,
    /// Clear the inside of closed shapes, ring by ring, in passes down to the depth.
    Pocket,
    /// Drill the centres of circles (a peck cycle when `peck` is set).
    Drill,
    /// Laser or plasma: cut each shape once, holes first, the beam off between them.
    Cut,
    /// Lathe: the outside of a part turned to the drawn profile (the top half, the page's X
    /// along the spindle as Z and its Y as the radius), roughed with G71 and finished with G70.
    Turn,
    /// 3-axis roughing of the 3D model: level by level, leaving the stock on.
    Rough3d,
    /// 3-axis finishing of the 3D model: parallel passes following its surface.
    Finish3d,
    /// 3-axis waterline finishing: the tool round the model at one height after another
    /// (`step_down` apart), for the steep walls that parallel passes leave rough.
    Waterline3d,
    /// Facing: the top skimmed flat down to Z0 (`depth` is how much is taken off above Z0),
    /// in parallel passes over the shapes and a little past them.
    Face,
    /// Spot drilling: a short 90° point at the centres of circles, so the drill starts true
    /// (and, cut deep enough, a small chamfer on the hole).
    Spot,
    /// Chamfering the top edges of the shapes with a 90° chamfer mill (`depth` is the
    /// chamfer's width; the tip runs 1 mm off the wall, plus `stock` if the wall is still to be
    /// finished).
    Chamfer,
}

/// The raw stock: a box round the part with allowances (as the shop saws it), or a fixed size.
/// The program's zero (G54) is the part's top (Z0) at the page's (model's) X0 Y0.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CamStock {
    /// A fixed size (`size`) instead of the part with allowances.
    pub fixed: bool,
    /// Allowance on each side (X and Y) of the part (mm).
    pub side: f64,
    /// Allowance on top, faced off down to Z0 (mm).
    pub top: f64,
    /// Material left under the part to hold it by (in the vise jaws), cut off in a second setup.
    pub bottom: f64,
    /// A fixed stock's length, width and height (mm), the part centred in it, its top `top` below.
    pub size: [f64; 3],
    /// The stock's sizes rounded up to this (mm; 0: not rounded).
    pub round: f64,
    /// A flat part's height (mm) when it is not a 3D model (the thickness Auto CAM was given).
    pub height: f64,
    /// Where the program's zero (G54) is set: X0 Y0, Z0, and the point for `custom` (the drawing's
    /// X, Y and Z, the part's top at Z 0).
    pub zero_xy: ZeroXy,
    pub zero_z: ZeroZ,
    pub zero_at: [f64; 3],
}

impl Default for CamStock {
    fn default() -> Self {
        CamStock {
            fixed: false,
            side: 2.5,
            top: 1.0,
            bottom: 8.0,
            size: [0.0; 3],
            round: 1.0,
            height: 0.0,
            zero_xy: ZeroXy::default(),
            zero_z: ZeroZ::default(),
            zero_at: [0.0; 3],
        }
    }
}

/// Where X0 Y0 of the program (G54) is set.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ZeroXy {
    /// The drawing's (model's) origin.
    #[default]
    Drawing,
    /// Chosen for the holding: in a vise the stock's back left corner (against the fixed jaw),
    /// on clamps its front left corner.
    Auto,
    StockCentre,
    StockFrontLeft,
    StockFrontRight,
    StockBackLeft,
    StockBackRight,
    PartCentre,
    /// `zero_at`'s X and Y.
    Custom,
}

/// Where Z0 of the program is set.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ZeroZ {
    /// The part's top (the stock above it faced off).
    #[default]
    PartTop,
    /// The stock's top as sawn (touched off straight on it).
    StockTop,
    /// The stock's underside (on the parallels).
    StockBottom,
    /// `zero_at`'s Z.
    Custom,
}

impl ZeroXy {
    pub const ALL: [ZeroXy; 9] = [
        ZeroXy::Auto,
        ZeroXy::Drawing,
        ZeroXy::StockCentre,
        ZeroXy::StockFrontLeft,
        ZeroXy::StockFrontRight,
        ZeroXy::StockBackLeft,
        ZeroXy::StockBackRight,
        ZeroXy::PartCentre,
        ZeroXy::Custom,
    ];
    pub fn label(self) -> &'static str {
        match self {
            ZeroXy::Drawing => "the drawing's origin",
            ZeroXy::Auto => "auto (by the holding)",
            ZeroXy::StockCentre => "the stock's centre",
            ZeroXy::StockFrontLeft => "the stock's front left corner",
            ZeroXy::StockFrontRight => "the stock's front right corner",
            ZeroXy::StockBackLeft => "the stock's back left corner",
            ZeroXy::StockBackRight => "the stock's back right corner",
            ZeroXy::PartCentre => "the part's centre",
            ZeroXy::Custom => "a point (X, Y)",
        }
    }
}

impl ZeroZ {
    pub const ALL: [ZeroZ; 4] = [ZeroZ::PartTop, ZeroZ::StockTop, ZeroZ::StockBottom, ZeroZ::Custom];
    pub fn label(self) -> &'static str {
        match self {
            ZeroZ::PartTop => "the part's top",
            ZeroZ::StockTop => "the stock's top",
            ZeroZ::StockBottom => "the stock's underside",
            ZeroZ::Custom => "a height (Z)",
        }
    }
}

/// The part's box seen from above (its lowest and highest X, Y) and its height below Z0.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PartBox {
    pub lo: Vec2,
    pub hi: Vec2,
    pub height: f64,
}

/// The stock worked out: its corners seen from above, its top (above Z0) and bottom (below).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StockBox {
    pub lo: Vec2,
    pub hi: Vec2,
    pub top: f64,
    pub bottom: f64,
}

impl StockBox {
    pub fn size(&self) -> [f64; 3] {
        [self.hi.x - self.lo.x, self.hi.y - self.lo.y, self.top - self.bottom]
    }
}

impl CamStock {
    /// Whether the numbers can make a stock.
    pub fn check(&self) -> Result<(), String> {
        let ok = |v: f64, max: f64| v.is_finite() && (0.0..=max).contains(&v);
        if !(ok(self.side, 100.0) && ok(self.top, 50.0) && ok(self.bottom, 200.0) && ok(self.round, 100.0) && ok(self.height, 2000.0)) {
            return Err("the stock allowances must be 0 to 100 mm (top 50, under the part 200)".into());
        }
        if !self.zero_at.iter().all(|v| v.is_finite() && v.abs() <= 10_000.0) {
            return Err("the program's zero must be within 10 m of the drawing's origin".into());
        }
        if self.fixed && !self.size.iter().all(|v| v.is_finite() && *v > 0.0 && *v <= 5000.0) {
            return Err("a fixed stock needs its length, width and height (mm)".into());
        }
        Ok(())
    }

    /// The stock round `part`.
    pub fn around(&self, part: &PartBox) -> StockBox {
        let up = |v: f64| if self.round > 0.0 { (v / self.round - 1e-9).ceil() * self.round } else { v };
        let c = (part.lo + part.hi) * 0.5;
        let (w, d, h) = if self.fixed {
            (self.size[0], self.size[1], self.size[2])
        } else {
            (up(part.hi.x - part.lo.x + 2.0 * self.side), up(part.hi.y - part.lo.y + 2.0 * self.side), up(part.height + self.top + self.bottom))
        };
        // What rounding the height up adds goes under the part (more to grip), so the top to face
        // off stays the allowance set.
        let top = self.top;
        StockBox { lo: c - Vec2::new(w / 2.0, d / 2.0), hi: c + Vec2::new(w / 2.0, d / 2.0), top, bottom: top - h }
    }
}

impl CamStock {
    /// Where the program's zero (G54) is, in the drawing's coordinates (the part's top at Z 0),
    /// for stock `b` round `part`, held in a vise or not (for `auto`).
    pub fn zero_point(&self, b: &StockBox, part: &PartBox, vise: bool) -> [f64; 3] {
        let (lo, hi) = (b.lo, b.hi);
        let (x, y) = match self.zero_xy {
            ZeroXy::Drawing => (0.0, 0.0),
            ZeroXy::Auto if vise => (lo.x, hi.y),
            ZeroXy::Auto | ZeroXy::StockFrontLeft => (lo.x, lo.y),
            ZeroXy::StockCentre => ((lo.x + hi.x) / 2.0, (lo.y + hi.y) / 2.0),
            ZeroXy::StockFrontRight => (hi.x, lo.y),
            ZeroXy::StockBackLeft => (lo.x, hi.y),
            ZeroXy::StockBackRight => (hi.x, hi.y),
            ZeroXy::PartCentre => ((part.lo.x + part.hi.x) / 2.0, (part.lo.y + part.hi.y) / 2.0),
            ZeroXy::Custom => (self.zero_at[0], self.zero_at[1]),
        };
        let z = match self.zero_z {
            ZeroZ::PartTop => 0.0,
            ZeroZ::StockTop => b.top,
            ZeroZ::StockBottom => b.bottom,
            ZeroZ::Custom => self.zero_at[2],
        };
        [x, y, z]
    }

    /// Where X0 Y0 and Z0 are, in words for the setup.
    pub fn zero_words(&self, vise: bool) -> (String, String) {
        let xy = match self.zero_xy {
            ZeroXy::Auto if vise => "the stock's back left corner (on the fixed jaw)".to_string(),
            ZeroXy::Auto => ZeroXy::StockFrontLeft.label().to_string(),
            ZeroXy::Custom => format!("X{} Y{} of the drawing", trim(self.zero_at[0]), trim(self.zero_at[1])),
            k => k.label().to_string(),
        };
        let z = match self.zero_z {
            ZeroZ::Custom => format!("Z{} of the drawing (the part's top is Z 0)", trim(self.zero_at[2])),
            k => k.label().to_string(),
        };
        (xy, z)
    }
}

/// The program moved to its zero: every absolute X, Y and Z (and a drilling cycle's R) less
/// `off` (the zero in the drawing's coordinates). Comments, moves home (G28) and machine moves
/// (G53) and incremental moves (G91) stay as they are.
pub fn shift_program(code: &str, off: [f64; 3]) -> String {
    if off.iter().all(|v| v.abs() < 1e-9) || !off.iter().all(|v| v.is_finite()) {
        return code.to_string();
    }
    let mut out = String::with_capacity(code.len() + code.len() / 8);
    let (mut abs, mut cycle) = (true, false);
    for line in code.lines() {
        // The words outside comments.
        let mut words: Vec<(usize, usize)> = Vec::new();
        let (mut depth, mut start) = (0usize, None::<usize>);
        let b = line.as_bytes();
        for (i, c) in line.char_indices() {
            match c {
                '(' => {
                    if let Some(s0) = start.take() {
                        words.push((s0, i));
                    }
                    depth += 1;
                }
                ')' => depth = depth.saturating_sub(1),
                _ if depth == 0 && c.is_ascii_alphabetic() => {
                    if let Some(s0) = start.take() {
                        words.push((s0, i));
                    }
                    start = Some(i);
                }
                _ if depth == 0 && (c == ' ' || c == '\t') => {
                    if let Some(s0) = start.take() {
                        words.push((s0, i));
                    }
                }
                _ => {}
            }
        }
        if let Some(s0) = start {
            words.push((s0, b.len()));
        }
        let gs: Vec<u32> = words
            .iter()
            .filter(|(a, _)| b[*a].eq_ignore_ascii_case(&b'G'))
            .filter_map(|(a, e)| line.get(a + 1..*e)?.parse::<f64>().ok())
            .map(|v| v as u32)
            .collect();
        for g in &gs {
            match g {
                90 => abs = true,
                91 => abs = false,
                80 | 0..=3 => cycle = false,
                73 | 74 | 76 | 81..=89 => cycle = true,
                _ => {}
            }
        }
        let keep = !abs || gs.iter().any(|g| matches!(g, 28 | 30 | 53 | 92));
        let mut at = 0;
        for (a, e) in &words {
            let letter = b[*a].to_ascii_uppercase();
            let k = match letter {
                b'X' => Some(0),
                b'Y' => Some(1),
                b'Z' => Some(2),
                b'R' if cycle => Some(2),
                _ => None,
            };
            if let (false, Some(k), Some(v)) = (keep, k, line.get(a + 1..*e).and_then(|t| t.trim().parse::<f64>().ok())) {
                out.push_str(line.get(at..*a).unwrap_or(""));
                out.push(letter as char);
                out.push_str(&num(v - off[k]));
                at = *e;
            }
        }
        out.push_str(line.get(at..).unwrap_or(""));
        out.push('\n');
    }
    out
}

/// The part's box: the 3D model's when it is cut in 3D, else the shapes the operations cut
/// (`height` from the stock settings, else the deepest operation).
pub fn part_box(page: &Draft2d, ops: &[CamOp], surface: Option<&crate::cam3d::SurfaceMap>) -> Option<PartBox> {
    if let Some(m) = surface {
        return Some(PartBox { lo: m.lo, hi: m.lo + m.size, height: -m.floor });
    }
    let ids: Vec<String> = ops.iter().filter(|o| o.enabled && !matches!(o.kind, CamKind::Turn | CamKind::Cut)).flat_map(|o| o.ids.clone()).collect();
    let (outs, _) = outlines(page, &ids);
    let (lo, hi) = outs
        .iter()
        .filter_map(Outline::bounds)
        .reduce(|a, b| (Vec2::new(a.0.x.min(b.0.x), a.0.y.min(b.0.y)), Vec2::new(a.1.x.max(b.1.x), a.1.y.max(b.1.y))))?;
    let st = page.stock_or_default();
    let height = if st.height > 0.0 {
        st.height
    } else {
        ops.iter().filter(|o| o.enabled && matches!(o.kind, CamKind::Profile | CamKind::Pocket)).map(|o| o.depth).fold(0.0, f64::max).max(1.0)
    };
    Some(PartBox { lo, hi, height })
}

/// How the part is made, as the shop would set it up: the stock to saw, the first setup (held in
/// the vise by the material left under the part, G54 on the part's top) and the second (turned
/// over to take that material off). Warnings come first, marked "!".
pub fn setup_notes(page: &Draft2d, part: &PartBox, vise: bool) -> Vec<String> {
    let st = page.stock_or_default();
    let b = st.around(part);
    let [w, d, h] = b.size();
    let mut out = Vec::new();
    let material = page.material.unwrap_or_default();
    if vise && st.bottom < 5.0 - 1e-9 && !st.fixed {
        out.push(format!("! only {} mm under the part for the vise jaws to hold: leave 5 to 10 mm", trim(st.bottom)));
    }
    if b.lo.x > part.lo.x + 1e-6
        || b.lo.y > part.lo.y + 1e-6
        || b.hi.x < part.hi.x - 1e-6
        || b.hi.y < part.hi.y - 1e-6
        || b.bottom > -part.height + 1e-6
    {
        out.push("! the stock is smaller than the part".into());
    }
    out.push(format!(
        "Stock: {} × {} × {} mm {} (the part {} × {} × {})",
        trim(w),
        trim(d),
        trim(h),
        material.label().to_lowercase(),
        trim(part.hi.x - part.lo.x),
        trim(part.hi.y - part.lo.y),
        trim(part.height)
    ));
    out.push(format!(
        "Setup 1: {}; G54 X0 Y0 at {}, Z0 on {} ({} mm of stock above the part's top is faced off)",
        if vise {
            format!("in the vise, the jaws on the {} mm left under the part", trim(-part.height - b.bottom))
        } else {
            "clamped on parallels".to_string()
        },
        st.zero_words(vise).0,
        st.zero_words(vise).1,
        trim(b.top)
    ));
    let z = st.zero_point(&b, part, vise);
    if z.iter().any(|v| v.abs() > 1e-9) {
        out.push(format!("G54 is the drawing's X{} Y{} Z{}: the program is written from there", trim(z[0]), trim(z[1]), trim(z[2])));
    }
    let under = -part.height - b.bottom;
    if under > 0.05 {
        out.push(format!("Setup 2: turn the part over and face off the {} mm under it (or saw it off and face)", trim(under)));
    }
    out
}

/// Where an operation comes in the machining order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Stage {
    Face,
    Rough,
    Semi,
    Spot,
    Drill,
    Tap,
    /// Chamfers made before the walls are finished (so the part is still held when it is cut free).
    ChamferEarly,
    Finish,
    Chamfer,
    /// Laser, plasma and lathe operations: not reordered.
    Other,
}

impl Stage {
    pub fn label(self) -> &'static str {
        match self {
            Stage::Face => "Face",
            Stage::Rough => "Rough",
            Stage::Semi => "Semi-finish",
            Stage::Spot => "Spot drill",
            Stage::Drill => "Drill",
            Stage::Tap => "Tap",
            Stage::ChamferEarly | Stage::Chamfer => "Chamfer",
            Stage::Finish => "Finish",
            Stage::Other => "Cut",
        }
    }
}

impl CamKind {
    /// Cut from the 3D model (not from shapes on the page).
    pub fn is_3d(self) -> bool {
        matches!(self, CamKind::Rough3d | CamKind::Finish3d | CamKind::Waterline3d)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Side {
    #[default]
    Outside,
    Inside,
    On,
}

/// One operation: what it cuts (entity ids of the 2D page) and how.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CamOp {
    pub name: String,
    pub kind: CamKind,
    pub ids: Vec<String>,
    pub side: Side,
    /// Tool number (T) and diameter (mm); for a laser or plasma the diameter is the kerf.
    pub tool: u32,
    pub diameter: f64,
    /// Final depth below the top (positive mm) and the most taken in one pass.
    pub depth: f64,
    pub step_down: f64,
    /// Sideways step of a pocket, as a share of the diameter.
    pub stepover: f64,
    /// Material left on the walls for a finishing cut.
    pub stock: f64,
    /// Spindle speed (rpm), cutting feed and plunge feed (mm/min).
    pub rpm: f64,
    pub feed: f64,
    pub plunge: f64,
    /// Height for rapid moves, and the R plane of a drilling cycle.
    pub safe_z: f64,
    pub retract: f64,
    /// Peck depth of a drilling cycle (0: no pecking).
    pub peck: f64,
    /// Laser or plasma: dwell after piercing (seconds).
    pub pierce: f64,
    pub coolant: bool,
    pub enabled: bool,
    /// Lathe: the bar's diameter (0: a little more than the part) and the highest spindle speed
    /// allowed while the surface speed is held (G50).
    pub bar: f64,
    pub max_rpm: f64,
    /// Drilling with a tap: the thread pitch (mm); the cycle is then rigid tapping (G84) at a
    /// feed of the pitch a turn.
    pub pitch: f64,
    /// 3D operations: the direction of the parallel passes (degrees from X).
    pub angle: f64,
    /// Rectangular spiral from the outside in, instead of parallel passes.
    #[serde(default)]
    pub spiral: bool,
    /// 3D finishing passes: only where the surface is less steep than this (degrees; 0: all
    /// over). The steeper walls are left to a waterline operation.
    pub steep: f64,
    /// 3D operations: closed shapes on the page covered over for this operation (a hole, slot or
    /// pocket capped at its rim, so the tool passes over it; it is cut by another operation).
    pub caps: Vec<String>,
    /// 3D operations: closed shapes on the page the tool keeps out of.
    pub avoid: Vec<String>,
    /// 3D operations: rest machining after a bigger flat end mill of this diameter (mm; 0: off):
    /// only where that tool could not reach.
    pub rest: f64,
}

impl Default for CamOp {
    fn default() -> Self {
        CamOp {
            name: String::new(),
            kind: CamKind::Profile,
            ids: Vec::new(),
            side: Side::Outside,
            tool: 1,
            diameter: 10.0,
            depth: 5.0,
            step_down: 2.0,
            stepover: 0.5,
            stock: 0.0,
            rpm: 3000.0,
            feed: 600.0,
            plunge: 200.0,
            safe_z: 10.0,
            retract: 2.0,
            peck: 0.0,
            pierce: 0.5,
            coolant: true,
            enabled: true,
            bar: 0.0,
            max_rpm: 2500.0,
            pitch: 0.0,
            angle: 0.0,
            spiral: false,
            steep: 0.0,
            caps: Vec::new(),
            avoid: Vec::new(),
            rest: 0.0,
        }
    }
}

impl CamOp {
    pub fn angle_deg(&self) -> f64 {
        if self.angle.is_finite() { self.angle } else { 0.0 }
    }

    /// Defaults that suit the kind of operation.
    pub fn new(kind: CamKind) -> CamOp {
        let base = CamOp { kind, ..CamOp::default() };
        match kind {
            CamKind::Profile => CamOp { name: "Profile".into(), ..base },
            CamKind::Pocket => CamOp { name: "Pocket".into(), side: Side::Inside, ..base },
            CamKind::Drill => CamOp { name: "Drill".into(), tool: 2, diameter: 8.0, depth: 10.0, feed: 120.0, rpm: 1200.0, ..base },
            CamKind::Cut => CamOp { name: "Laser cut".into(), tool: 1, diameter: 0.2, depth: 0.0, feed: 2000.0, coolant: false, ..base },
            // Depth of cut a side, finish allowance, surface speed (m/min), feeds (mm/rev).
            CamKind::Rough3d => CamOp {
                name: "3D rough".into(),
                tool: 1,
                diameter: 10.0,
                stepover: 0.45,
                step_down: 3.0,
                stock: 0.3,
                safe_z: 15.0,
                retract: 3.0,
                ..base
            },
            CamKind::Waterline3d => CamOp {
                name: "3D waterline".into(),
                tool: 4,
                diameter: 6.0,
                stepover: 0.1,
                step_down: 0.3,
                stock: 0.0,
                safe_z: 15.0,
                retract: 3.0,
                ..base
            },
            CamKind::Finish3d => CamOp {
                name: "3D finish".into(),
                tool: 4,
                diameter: 6.0,
                stepover: 0.08,
                step_down: 100.0,
                stock: 0.0,
                safe_z: 15.0,
                retract: 3.0,
                ..base
            },
            CamKind::Face => CamOp {
                name: "Face".into(),
                tool: 5,
                diameter: 50.0,
                depth: 0.5,
                step_down: 1.0,
                stepover: 0.7,
                rpm: 1500.0,
                feed: 1000.0,
                plunge: 300.0,
                ..base
            },
            CamKind::Spot => CamOp { name: "Spot drill".into(), tool: 6, diameter: 10.0, depth: 2.0, feed: 150.0, rpm: 2000.0, ..base },
            CamKind::Chamfer => {
                CamOp { name: "Chamfer".into(), tool: 14, diameter: 10.0, depth: 0.5, step_down: 100.0, rpm: 4000.0, feed: 600.0, ..base }
            }
            CamKind::Turn => CamOp {
                name: "Turn".into(),
                tool: 1,
                diameter: 0.8,
                depth: 1.5,
                stock: 0.2,
                rpm: 180.0,
                feed: 0.25,
                plunge: 0.1,
                safe_z: 2.0,
                retract: 0.5,
                ..base
            },
        }
    }

    /// Where the operation comes in the machining order: face, rough (0.2 mm or more left on the
    /// walls), semi-finish, the holes, then finishing (nothing left on) and chamfers.
    pub fn stage(&self) -> Stage {
        match self.kind {
            CamKind::Face => Stage::Face,
            CamKind::Rough3d => Stage::Rough,
            CamKind::Finish3d | CamKind::Waterline3d => Stage::Finish,
            CamKind::Spot => Stage::Spot,
            CamKind::Drill if self.pitch > 0.0 => Stage::Tap,
            CamKind::Drill => Stage::Drill,
            CamKind::Chamfer if self.stock > 0.0 => Stage::ChamferEarly,
            CamKind::Chamfer => Stage::Chamfer,
            CamKind::Profile | CamKind::Pocket if self.stock >= 0.2 => Stage::Rough,
            CamKind::Profile | CamKind::Pocket if self.stock > 0.0 => Stage::Semi,
            CamKind::Profile | CamKind::Pocket => Stage::Finish,
            CamKind::Cut | CamKind::Turn => Stage::Other,
        }
    }

    /// Whether the numbers make a path that can be cut.
    pub fn check(&self) -> Result<(), String> {
        let ok = |v: f64| v.is_finite() && v.abs() < 1e7;
        if ![
            self.diameter,
            self.depth,
            self.step_down,
            self.stepover,
            self.stock,
            self.rpm,
            self.feed,
            self.plunge,
            self.safe_z,
            self.retract,
            self.peck,
            self.pierce,
        ]
        .into_iter()
        .all(ok)
        {
            return Err("a number is out of range".into());
        }
        if self.diameter < 0.0 || (self.kind != CamKind::Cut && self.diameter <= 0.0) {
            return Err("the tool diameter must be more than 0".into());
        }
        if self.kind != CamKind::Cut && self.depth <= 0.0 {
            return Err("the depth must be more than 0".into());
        }
        if matches!(self.kind, CamKind::Profile | CamKind::Pocket | CamKind::Face | CamKind::Chamfer) && self.step_down <= 0.0 {
            return Err("the step down must be more than 0".into());
        }
        if matches!(self.kind, CamKind::Pocket | CamKind::Face) && !(0.05..=1.0).contains(&self.stepover) {
            return Err("the stepover must be between 0.05 and 1 (a share of the diameter)".into());
        }
        if !(self.rest.is_finite() && (0.0..=200.0).contains(&self.rest)) {
            return Err("the rest diameter must be 0 to 200 mm".into());
        }
        if !(0.0..=90.0).contains(&self.steep) {
            return Err("the steep angle must be 0 to 90°".into());
        }
        if self.feed <= 0.0 || self.plunge < 0.0 || self.safe_z <= 0.0 || self.tool > 999 {
            return Err("feeds, the safe height and the tool number must be sensible".into());
        }
        Ok(())
    }
}

/// A piece of a path: a straight move or an arc (centre, counter-clockwise or not) to `to`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Piece {
    Line(Vec2),
    Arc { to: Vec2, c: Vec2, ccw: bool },
}

impl Piece {
    fn end(&self) -> Vec2 {
        match *self {
            Piece::Line(p) | Piece::Arc { to: p, .. } => p,
        }
    }
}

/// A closed path: its start and its pieces (the last ends at the start).
#[derive(Clone, Debug, PartialEq)]
pub struct Loop {
    pub start: Vec2,
    pub pieces: Vec<Piece>,
}

impl Loop {
    fn reversed(&self) -> Loop {
        let mut pts = vec![self.start];
        pts.extend(self.pieces.iter().map(Piece::end));
        let mut pieces = Vec::new();
        for i in (0..self.pieces.len()).rev() {
            let to = pts[i];
            pieces.push(match self.pieces[i] {
                Piece::Line(_) => Piece::Line(to),
                Piece::Arc { c, ccw, .. } => Piece::Arc { to, c, ccw: !ccw },
            });
        }
        Loop { start: *pts.last().unwrap_or(&self.start), pieces }
    }

    /// Points along it (arcs sampled), for drawing and for areas.
    pub fn sample(&self) -> Vec<Vec2> {
        let mut out = vec![self.start];
        let mut at = self.start;
        for p in &self.pieces {
            match *p {
                Piece::Line(to) => out.push(to),
                Piece::Arc { to, c, ccw } => {
                    let (a0, mut sw) = ((at - c).angle(), (to - c).angle() - (at - c).angle());
                    if ccw && sw <= 1e-12 {
                        sw += std::f64::consts::TAU;
                    }
                    if !ccw && sw >= -1e-12 {
                        sw -= std::f64::consts::TAU;
                    }
                    let r = c.dist(at);
                    let n = ((sw.abs() / std::f64::consts::TAU * 64.0).ceil() as usize).clamp(2, 64);
                    out.extend((1..=n).map(|i| c + Vec2::from_angle(a0 + sw * i as f64 / n as f64) * r));
                }
            }
            at = p.end();
        }
        out
    }

    fn area(&self) -> f64 {
        let p = self.sample();
        let n = p.len();
        (0..n).map(|i| p[i].cross(p[(i + 1) % n])).sum::<f64>() / 2.0
    }
}

/// A closed outline the page's shapes make: a circle, or a polygon (counter-clockwise; arcs of
/// the drawing in it are kept as many short lines).
#[derive(Clone, Debug, PartialEq)]
pub enum Outline {
    Circle(Vec2, f64),
    Polygon(Vec<Vec2>),
}

impl Outline {
    pub fn contains(&self, p: Vec2) -> bool {
        match self {
            Outline::Circle(c, r) => c.dist(p) < *r,
            Outline::Polygon(pts) => {
                let mut inside = false;
                let n = pts.len();
                for i in 0..n {
                    let (a, b) = (pts[i], pts[(i + n - 1) % n]);
                    if (a.y > p.y) != (b.y > p.y) && p.x < (b.x - a.x) * (p.y - a.y) / (b.y - a.y) + a.x {
                        inside = !inside;
                    }
                }
                inside
            }
        }
    }

    /// The corners of the box round it.
    pub fn bounds(&self) -> Option<(Vec2, Vec2)> {
        match self {
            Outline::Circle(c, r) => Some((*c - Vec2::new(*r, *r), *c + Vec2::new(*r, *r))),
            Outline::Polygon(p) => crate::draft2d::bounds(p),
        }
    }

    fn a_point(&self) -> Vec2 {
        match self {
            Outline::Circle(c, r) => *c + Vec2::X * *r,
            Outline::Polygon(p) => p.first().copied().unwrap_or_default(),
        }
    }

    fn size(&self) -> f64 {
        match self {
            Outline::Circle(_, r) => 2.0 * r,
            Outline::Polygon(p) => crate::draft2d::bounds(p).map_or(0.0, |(lo, hi)| (hi - lo).len()),
        }
    }
}

fn signed_area(p: &[Vec2]) -> f64 {
    let n = p.len();
    (0..n).map(|i| p[i].cross(p[(i + 1) % n])).sum::<f64>() / 2.0
}

/// The closed outlines the entities `ids` make: circles, closed polylines, and lines and arcs
/// that meet end to end. Open chains are left out (and counted).
pub fn outlines(page: &Draft2d, ids: &[String]) -> (Vec<Outline>, usize) {
    let shapes: Vec<&Shape> = ids.iter().filter_map(|id| page.entity(id)).map(|e| &e.shape).collect();
    let mut out = Vec::new();
    let mut chains: Vec<Vec<Vec2>> = Vec::new();
    for s in shapes {
        match s {
            Shape::Circle { c, r } => out.push(Outline::Circle(*c, *r)),
            Shape::Polyline { pts, closed: true } if pts.len() >= 3 => out.push(Outline::Polygon(pts.clone())),
            Shape::Line { .. } | Shape::Arc { .. } | Shape::Polyline { .. } => chains.push(crate::draft2d::sample(s)),
            _ => {}
        }
    }
    // Join open pieces end to end into loops.
    let tol = 1e-4;
    let mut open = 0;
    while let Some(mut cur) = chains.pop() {
        let mut grew = true;
        while grew && cur.first().zip(cur.last()).is_none_or(|(a, b)| a.dist(*b) > tol) {
            grew = false;
            for i in 0..chains.len() {
                let (Some(e), Some(s0), Some(s1)) = (cur.last().copied(), chains[i].first().copied(), chains[i].last().copied()) else { continue };
                if e.dist(s0) < tol {
                    let w = chains.remove(i);
                    cur.extend(w.into_iter().skip(1));
                } else if e.dist(s1) < tol {
                    let mut w = chains.remove(i);
                    w.reverse();
                    cur.extend(w.into_iter().skip(1));
                } else {
                    continue;
                }
                grew = true;
                break;
            }
        }
        if cur.len() > 3 && cur.first().zip(cur.last()).is_some_and(|(a, b)| a.dist(*b) < tol) {
            cur.pop();
            out.push(Outline::Polygon(cur));
        } else {
            open += 1;
        }
    }
    for o in &mut out {
        if let Outline::Polygon(p) = o {
            p.dedup_by(|a, b| a.dist(*b) < 1e-9);
            if signed_area(p) < 0.0 {
                p.reverse();
            }
        }
    }
    (out, open)
}

/// A counter-clockwise polygon offset by `d` (out when positive, in when negative), with an arc
/// round each corner the tool rolls round and a sharp corner where the offsets cross. None when the
/// offset turns the shape inside out (too small for the tool).
pub fn offset_polygon(p: &[Vec2], d: f64) -> Option<Loop> {
    let n = p.len();
    if n < 3 {
        return None;
    }
    if d.abs() < 1e-12 {
        return Some(Loop { start: p[0], pieces: (1..=n).map(|i| Piece::Line(p[i % n])).collect() });
    }
    let dirs: Vec<Vec2> = (0..n).map(|i| (p[(i + 1) % n] - p[i]).normalized()).collect::<Option<Vec<_>>>()?;
    let normal = |u: Vec2| Vec2::new(u.y, -u.x);
    let mut pieces: Vec<Piece> = Vec::new();
    let mut corners: Vec<(Vec2, Vec2)> = Vec::new(); // (arrive, leave) at each vertex
    for i in 0..n {
        let (u, v) = (dirs[(i + n - 1) % n], dirs[i]);
        let cross = u.cross(v);
        let (a, b) = (p[i] + normal(u) * d, p[i] + normal(v) * d);
        if cross * d > 1e-12 {
            corners.push((a, b));
        } else {
            // The offset lines meet: a sharp corner.
            let den = u.cross(v);
            let x = if den.abs() < 1e-12 { b } else { a + u * ((b - a).cross(v) / den) };
            corners.push((x, x));
        }
    }
    let start = corners[0].1;
    for i in 0..n {
        let (_, leave) = corners[i];
        let (arrive, next_leave) = corners[(i + 1) % n];
        // The edge from this corner to the next must still run the original way.
        if (arrive - leave).dot(dirs[i]) < -1e-9 {
            return None;
        }
        pieces.push(Piece::Line(arrive));
        let j = (i + 1) % n;
        if arrive.dist(next_leave) > 1e-12 {
            pieces.push(Piece::Arc { to: next_leave, c: p[j], ccw: d > 0.0 });
        }
    }
    let l = Loop { start, pieces };
    // An inward offset that turned over has a negative area.
    (l.area() > 1e-9).then_some(l)
}

/// The path round an outline for a cutting side: offset by the tool's radius (and the stock).
fn around(o: &Outline, side: Side, r: f64) -> Option<Loop> {
    let d = match side {
        Side::Outside => r,
        Side::Inside => -r,
        Side::On => 0.0,
    };
    match o {
        Outline::Circle(c, rc) => {
            let rr = rc + d;
            (rr > 1e-6).then(|| circle_loop(*c, rr))
        }
        Outline::Polygon(p) => offset_polygon(p, d),
    }
}

/// A whole circle, counter-clockwise, as two half arcs (from its right-hand point).
fn circle_loop(c: Vec2, r: f64) -> Loop {
    let a = c + Vec2::X * r;
    Loop { start: a, pieces: vec![Piece::Arc { to: c - Vec2::X * r, c, ccw: true }, Piece::Arc { to: a, c, ccw: true }] }
}

/// A tool move.
#[derive(Clone, Debug, PartialEq)]
pub enum Move {
    Comment(String),
    /// Tool change and spindle start (tool, rpm; 0 rpm for a laser or plasma).
    Tool {
        tool: u32,
        rpm: f64,
        coolant: bool,
        name: String,
    },
    Rapid {
        x: Option<f64>,
        y: Option<f64>,
        z: Option<f64>,
    },
    Feed {
        x: Option<f64>,
        y: Option<f64>,
        z: Option<f64>,
        f: f64,
    },
    Arc {
        x: f64,
        y: f64,
        i: f64,
        j: f64,
        ccw: bool,
        f: f64,
    },
    /// A drilling cycle at these points.
    Drill {
        pts: Vec<Vec2>,
        z: f64,
        r: f64,
        peck: f64,
        f: f64,
        pitch: f64,
    },
    /// Beam or torch on (with the pierce dwell) or off.
    Beam {
        on: bool,
        dwell: f64,
    },
}

/// The moves of one operation, and notes on what was left out.
pub fn op_moves(page: &Draft2d, op: &CamOp) -> Result<(Vec<Move>, Vec<String>), String> {
    op.check()?;
    let (outlines, open) = outlines(page, &op.ids);
    let mut notes = Vec::new();
    if open > 0 {
        notes.push(format!("{open} open chain(s) left out (only closed shapes are cut)"));
    }
    let mut m: Vec<Move> = vec![Move::Comment(format!("{} - T{} D{}", op.name, op.tool, num(op.diameter)))];
    let r = op.diameter / 2.0 + op.stock;
    let passes = || -> Vec<f64> {
        let n = ((op.depth / op.step_down).ceil() as usize).clamp(1, MAX_PASSES);
        (1..=n).map(|k| -(op.depth * k as f64 / n as f64)).collect()
    };
    match op.kind {
        CamKind::Turn => return Err("a lathe operation is cut by the lathe program (G71 and G70)".into()),
        CamKind::Rough3d | CamKind::Finish3d | CamKind::Waterline3d => {
            return Err("a 3D operation needs the 3D model: make its program with cam.gcode".into());
        }
        CamKind::Face => {
            let Some((lo, hi)) = outlines
                .iter()
                .filter_map(Outline::bounds)
                .reduce(|a, b| (Vec2::new(a.0.x.min(b.0.x), a.0.y.min(b.0.y)), Vec2::new(a.1.x.max(b.1.x), a.1.y.max(b.1.y))))
            else {
                return Err("select the part's shapes to face over".into());
            };
            // Over the whole stock.
            let b = page.stock_or_default().around(&PartBox { lo, hi, height: 0.0 });
            m.extend(face_moves(op, b.lo, b.hi));
        }
        CamKind::Chamfer => {
            // A one-pass profile at the depth where the 90° cone, its tip 1 mm off the wall
            // (more by the stock still on it), takes the chamfer's width off the top edge.
            let off = 1.0 + op.stock;
            let edge = CamOp {
                kind: CamKind::Profile,
                diameter: 2.0 * off,
                stock: 0.0,
                depth: op.depth + off,
                step_down: op.depth + off + 1.0,
                ..op.clone()
            };
            let (mut mv, n) = op_moves(page, &edge)?;
            if let Some(Move::Comment(c)) = mv.first_mut() {
                *c = format!("{} - T{} {} MM CHAMFER", op.name, op.tool, num(op.depth));
            }
            return Ok((mv, n));
        }
        CamKind::Drill | CamKind::Spot => {
            let pts: Vec<Vec2> = outlines.iter().filter_map(|o| if let Outline::Circle(c, _) = o { Some(*c) } else { None }).collect();
            if pts.is_empty() {
                return Err("drilling takes circles: none is selected".into());
            }
            m.push(Move::Tool { tool: op.tool, rpm: op.rpm, coolant: op.coolant, name: op.name.clone() });
            m.push(Move::Drill { pts: order(pts), z: -op.depth, r: op.retract, peck: op.peck, f: op.feed, pitch: op.pitch });
        }
        CamKind::Profile => {
            if outlines.is_empty() {
                return Err("select closed shapes to profile".into());
            }
            m.push(Move::Tool { tool: op.tool, rpm: op.rpm, coolant: op.coolant, name: op.name.clone() });
            // A shape inside another selected shape is a hole of that part: it is cut first, on
            // the side away from the part (an outside profile cuts its holes on their inside).
            let mut list: Vec<(usize, &Outline)> =
                outlines.iter().map(|o| (outlines.iter().filter(|x| *x != o && x.contains(o.a_point())).count(), o)).collect();
            list.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.size().total_cmp(&b.1.size())));
            for (depth, o) in list {
                let side = match (op.side, depth % 2 == 1) {
                    (Side::Outside, true) => Side::Inside,
                    (Side::Inside, true) => Side::Outside,
                    (s, _) => s,
                };
                let Some(l) = around(o, side, r) else {
                    notes.push("a shape is too small for this tool and was left out".into());
                    continue;
                };
                // Climb milling: outside clockwise, inside counter-clockwise.
                let l = if side == Side::Outside { l.reversed() } else { l };
                for z in passes() {
                    cut_loop(&mut m, &l, z, op);
                }
                m.push(Move::Rapid { x: None, y: None, z: Some(op.safe_z) });
            }
        }
        CamKind::Pocket => {
            if outlines.is_empty() {
                return Err("select closed shapes to pocket".into());
            }
            m.push(Move::Tool { tool: op.tool, rpm: op.rpm, coolant: op.coolant, name: op.name.clone() });
            let step = op.diameter * op.stepover;
            for o in &outlines {
                // Rings from the wall inwards, cut from the middle out.
                let mut rings = Vec::new();
                for k in 0..MAX_RINGS {
                    let d = r + step * k as f64;
                    match o {
                        Outline::Circle(c, rc) if rc - d > 1e-6 => rings.push(circle_loop(*c, rc - d)),
                        Outline::Circle(..) => break,
                        Outline::Polygon(p) => match offset_polygon(p, -d) {
                            Some(l) => rings.push(l),
                            None => break,
                        },
                    }
                }
                if rings.is_empty() {
                    notes.push("a pocket is too small for this tool and was left out".into());
                    continue;
                }
                rings.reverse();
                for z in passes() {
                    for l in &rings {
                        cut_loop(&mut m, l, z, op);
                    }
                }
                m.push(Move::Rapid { x: None, y: None, z: Some(op.safe_z) });
            }
        }
        CamKind::Cut => {
            if outlines.is_empty() {
                return Err("select closed shapes to cut".into());
            }
            m.push(Move::Tool { tool: op.tool, rpm: 0.0, coolant: false, name: op.name.clone() });
            // Holes before the shapes around them, so a part does not drop before its holes are cut.
            let mut list: Vec<(usize, &Outline)> =
                outlines.iter().map(|o| (outlines.iter().filter(|x| *x != o && x.contains(o.a_point())).count(), o)).collect();
            list.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.size().total_cmp(&b.1.size())));
            for (depth, o) in list {
                // Inside a part (an odd count of outlines round it) the kerf goes in, else out.
                let side = if op.side == Side::On {
                    Side::On
                } else if depth % 2 == 1 {
                    Side::Inside
                } else {
                    Side::Outside
                };
                let Some(l) = around(o, side, op.diameter / 2.0) else { continue };
                m.push(Move::Rapid { x: Some(l.start.x), y: Some(l.start.y), z: None });
                m.push(Move::Beam { on: true, dwell: op.pierce });
                push_loop(&mut m, &l, op.feed);
                m.push(Move::Beam { on: false, dwell: 0.0 });
            }
        }
    }
    if m.len() > MAX_MOVES {
        return Err("the path is too long (lower the passes or the rings)".into());
    }
    Ok((m, notes))
}

/// Points in a short travelling order (nearest next).
fn order(mut pts: Vec<Vec2>) -> Vec<Vec2> {
    let mut out = Vec::with_capacity(pts.len());
    let mut at = Vec2::ZERO;
    while !pts.is_empty() {
        let (i, _) = pts.iter().enumerate().min_by(|a, b| a.1.dist(at).total_cmp(&b.1.dist(at))).unwrap_or((0, &at));
        at = pts.remove(i);
        out.push(at);
    }
    out
}

fn cut_loop(m: &mut Vec<Move>, l: &Loop, z: f64, op: &CamOp) {
    m.push(Move::Rapid { x: None, y: None, z: Some(op.safe_z) });
    m.push(Move::Rapid { x: Some(l.start.x), y: Some(l.start.y), z: None });
    m.push(Move::Rapid { x: None, y: None, z: Some(op.retract) });
    m.push(Move::Feed { x: None, y: None, z: Some(z), f: if op.plunge > 0.0 { op.plunge } else { op.feed } });
    push_loop(m, l, op.feed);
}

fn push_loop(m: &mut Vec<Move>, l: &Loop, f: f64) {
    let mut at = l.start;
    for p in &l.pieces {
        match *p {
            Piece::Line(to) => m.push(Move::Feed { x: Some(to.x), y: Some(to.y), z: None, f }),
            Piece::Arc { to, c, ccw } => m.push(Move::Arc { x: to.x, y: to.y, i: c.x - at.x, j: c.y - at.y, ccw, f }),
        }
        at = p.end();
    }
}

fn num(v: f64) -> String {
    let v = if v.abs() < 5e-4 { 0.0 } else { v };
    let s = format!("{v:.3}");
    // Trailing zeros go but the point stays: Fanuc reads "10." as 10 mm (without the point, some
    // controls read 10 µm).
    s.trim_end_matches('0').to_string()
}

/// The page's operations as one Fanuc-style program (O number, G21 metric, absolute, G54).
pub fn gcode(page: &Draft2d, ops: &[CamOp], program: u32, title: &str) -> Result<(String, Vec<String>), String> {
    gcode_with(page, ops, program, title, None)
}

/// The program, with the 3D model's height map for 3D operations.
pub fn gcode_with(
    page: &Draft2d,
    ops: &[CamOp],
    program: u32,
    title: &str,
    surface: Option<&crate::cam3d::SurfaceMap>,
) -> Result<(String, Vec<String>), String> {
    let turns = ops.iter().filter(|o| o.enabled && o.kind == CamKind::Turn).count();
    if turns > 0 {
        if turns != ops.iter().filter(|o| o.enabled).count() {
            return Err("a program is for a lathe or for a mill: turn off the lathe operations or the others".into());
        }
        return lathe_gcode(page, ops, program, title);
    }
    let mut out = String::new();
    let mut notes = Vec::new();
    let title: String = title.chars().filter(|c| c.is_ascii_alphanumeric() || " -_.".contains(*c)).take(40).collect::<String>().to_uppercase();
    out.push_str(&format!("%\nO{:04} ({})\n(MADE BY DRAFTNEW - CHECK BEFORE CUTTING)\nG21 G17 G40 G49 G80 G90\n", program.min(9999), title));
    let mut feed_now = -1.0;
    let mut last_tool: Option<u32> = None;
    let mut spindle = false;
    let mut coolant = false;
    let mut laser = false;
    let mut safe = 10.0;
    let mut rpm_now = 0.0;
    let library = page.tool_library();
    for op in ops.iter().filter(|o| o.enabled) {
        let (moves, n) = if op.kind.is_3d() {
            let map = surface.ok_or_else(|| format!("{}: there is no 3D model to cut", op.name))?;
            let tool = library.iter().find(|t| t.number == op.tool);
            let c = crate::cam_sim::Cutter::of(tool.filter(|t| (t.diameter - op.diameter).abs() < 1e-6), op.diameter);
            // Shapes picked for a 3D operation are its boundary: it cuts only inside them; those
            // to avoid it keeps out of; those to cover it passes over (capped at their rim).
            for ids in [&op.ids,&op.caps,&op.avoid] {
                if ids.is_empty(){continue;}
                let (loops,open)=outlines(page,ids);
                if loops.is_empty() || open!=0 || ids.iter().any(|id|page.entity(id).is_none_or(|e|!matches!(e.shape,Shape::Line{..}|Shape::Arc{..}|Shape::Circle{..}|Shape::Polyline{..}))) {
                    return Err(format!("{}: missing or open local boundary. Re-select closed shapes.",op.name));
                }
            }
            let (bound, _) = outlines(page, &op.ids);
            let (avoid, _) = outlines(page, &op.avoid);
            let (caps, _) = outlines(page, &op.caps);
            let capped;
            let map = if caps.is_empty() {
                map
            } else {
                let mut m = map.clone();
                for o in &caps {
                    m.cap_outline(o);
                }
                capped = m;
                &capped
            };
            // The bigger tool that went before: a flat end mill before roughing, a ball before
            // finishing.
            let rest = (op.rest > op.diameter + 1e-9).then(|| {
                let r = op.rest / 2.0;
                crate::cam_sim::Cutter { r, corner: if op.kind == CamKind::Rough3d { 0.0 } else { r }, half_angle: 0.0 }
            });
            let limits = crate::cam3d::Limits { bound: &bound, avoid: &avoid, rest };
            crate::cam3d::moves_limited(op, map, &c, &limits).map_err(|e| format!("{}: {e}", op.name))?
        } else if op.kind == CamKind::Face && op.ids.is_empty() {
            // Facing over the 3D model.
            let map = surface.ok_or_else(|| format!("{}: select the shapes to face over, or show the 3D model", op.name))?;
            op.check().map_err(|e| format!("{}: {e}", op.name))?;
            let mut m = vec![Move::Comment(format!("{} - T{} D{}", op.name, op.tool, num(op.diameter)))];
            let b = page.stock_or_default().around(&PartBox { lo: map.lo, hi: map.lo + map.size, height: -map.floor });
            m.extend(face_moves(op, b.lo, b.hi));
            (m, Vec::new())
        } else {
            op_moves(page, op).map_err(|e| format!("{}: {e}", op.name))?
        };
        notes.extend(n.into_iter().map(|x| format!("{}: {x}", op.name)));
        safe = op.safe_z;
        for mv in moves {
            match mv {
                Move::Comment(c) => {
                    let c: String = c.chars().filter(|c| c.is_ascii() && *c != '(' && *c != ')').collect();
                    out.push_str(&format!("({})\n", c.to_uppercase()));
                }
                Move::Tool { tool, rpm, coolant: cool, .. } => {
                    laser = rpm <= 0.0;
                    rpm_now = rpm;
                    if last_tool != Some(tool) {
                        if coolant {
                            out.push_str("M09\n");
                            coolant = false;
                        }
                        if spindle {
                            out.push_str("M05\n");
                            spindle = false;
                        }
                        if !laser {
                            out.push_str("G91 G28 Z0.\nG90\n");
                        }
                        let named = library.iter().find(|t| t.number == tool).map(|t| t.name.to_uppercase());
                        let named: String = named.unwrap_or_default().chars().filter(|c| c.is_ascii() && *c != '(' && *c != ')').collect();
                        if named.is_empty() {
                            out.push_str(&format!("T{tool:02} M06\n"));
                        } else {
                            out.push_str(&format!("T{tool:02} M06 ({named})\n"));
                        }
                        last_tool = Some(tool);
                    }
                    out.push_str("G54\n");
                    if laser {
                        out.push_str("G00 Z0.\n");
                    } else {
                        out.push_str(&format!("S{} M03\nG43 H{tool:02} Z{}\n", rpm.round() as i64, num(op.safe_z)));
                        spindle = true;
                        if cool {
                            out.push_str("M08\n");
                            coolant = true;
                        }
                    }
                    feed_now = -1.0;
                }
                Move::Rapid { x, y, z } => {
                    let mut l = String::from("G00");
                    for (k, v) in [("X", x), ("Y", y), ("Z", z)] {
                        if let Some(v) = v {
                            l.push_str(&format!(" {k}{}", num(v)));
                        }
                    }
                    if l.len() > 3 {
                        out.push_str(&l);
                        out.push('\n');
                    }
                }
                Move::Feed { x, y, z, f } => {
                    let mut l = String::from("G01");
                    for (k, v) in [("X", x), ("Y", y), ("Z", z)] {
                        if let Some(v) = v {
                            l.push_str(&format!(" {k}{}", num(v)));
                        }
                    }
                    if (f - feed_now).abs() > 1e-9 {
                        l.push_str(&format!(" F{}", f.round() as i64));
                        feed_now = f;
                    }
                    out.push_str(&l);
                    out.push('\n');
                }
                Move::Arc { x, y, i, j, ccw, f } => {
                    let mut l = format!("{} X{} Y{} I{} J{}", if ccw { "G03" } else { "G02" }, num(x), num(y), num(i), num(j));
                    if (f - feed_now).abs() > 1e-9 {
                        l.push_str(&format!(" F{}", f.round() as i64));
                        feed_now = f;
                    }
                    out.push_str(&l);
                    out.push('\n');
                }
                Move::Drill { pts, z, r, f, pitch, .. } if pitch > 0.0 => {
                    // Rigid tapping: the spindle follows the feed, a pitch a turn.
                    for (k, p) in pts.iter().enumerate() {
                        if k == 0 {
                            out.push_str(&format!("G00 X{} Y{}\n", num(p.x), num(p.y)));
                            out.push_str(&format!("M29 S{}\n", rpm_now.round() as i64));
                            out.push_str(&format!("G98 G84 X{} Y{} Z{} R{} F{}\n", num(p.x), num(p.y), num(z), num(r), num(f)));
                        } else {
                            out.push_str(&format!("X{} Y{}\n", num(p.x), num(p.y)));
                        }
                    }
                    out.push_str("G80\n");
                    feed_now = -1.0;
                }
                Move::Drill { pts, z, r, peck, f, .. } => {
                    for (k, p) in pts.iter().enumerate() {
                        if k == 0 {
                            out.push_str(&format!("G00 X{} Y{}\n", num(p.x), num(p.y)));
                            let q = if peck > 0.0 { format!(" Q{}", num(peck)) } else { String::new() };
                            out.push_str(&format!(
                                "G98 {} X{} Y{} Z{} R{}{q} F{}\n",
                                if peck > 0.0 { "G83" } else { "G81" },
                                num(p.x),
                                num(p.y),
                                num(z),
                                num(r),
                                f.round() as i64
                            ));
                        } else {
                            out.push_str(&format!("X{} Y{}\n", num(p.x), num(p.y)));
                        }
                    }
                    out.push_str("G80\n");
                    feed_now = -1.0;
                }
                Move::Beam { on, dwell } => {
                    if on {
                        out.push_str("M03\n");
                        if dwell > 0.0 {
                            out.push_str(&format!("G04 P{}\n", (dwell * 1000.0).round() as i64));
                        }
                    } else {
                        out.push_str("M05\n");
                    }
                }
            }
        }
    }
    if last_tool.is_none() {
        return Err("there is no operation to cut".into());
    }
    if coolant {
        out.push_str("M09\n");
    }
    if spindle {
        out.push_str("M05\n");
    }
    if laser {
        out.push_str("G00 Z0.\n");
    } else {
        out.push_str(&format!("G00 Z{}\nG91 G28 Z0.\nG28 X0. Y0.\nG90\n", num(safe)));
    }
    out.push_str("M30\n%\n");
    Ok((out, notes))
}

/// Points of the path for drawing: (cutting, polyline in X, Y, Z).
pub fn preview(page: &Draft2d, op: &CamOp) -> Vec<(bool, Vec<[f64; 3]>)> {
    if op.kind == CamKind::Turn {
        return turn_preview(page, op);
    }
    let Ok((moves, _)) = op_moves(page, op) else { return Vec::new() };
    let mut out: Vec<(bool, Vec<[f64; 3]>)> = Vec::new();
    let (mut x, mut y, mut z) = (0.0, 0.0, op.safe_z);
    let mut beam = op.kind != CamKind::Cut;
    let mut push = |cut: bool, from: [f64; 3], pts: Vec<[f64; 3]>| match out.last_mut() {
        Some((c, l)) if *c == cut && l.last() == Some(&from) => l.extend(pts),
        _ => {
            let mut l = vec![from];
            l.extend(pts);
            out.push((cut, l));
        }
    };
    for mv in moves {
        let from = [x, y, z];
        match mv {
            Move::Rapid { x: nx, y: ny, z: nz } => {
                x = nx.unwrap_or(x);
                y = ny.unwrap_or(y);
                z = nz.unwrap_or(z);
                push(false, from, vec![[x, y, z]]);
            }
            Move::Feed { x: nx, y: ny, z: nz, .. } => {
                x = nx.unwrap_or(x);
                y = ny.unwrap_or(y);
                z = nz.unwrap_or(z);
                push(beam, from, vec![[x, y, z]]);
            }
            Move::Arc { x: nx, y: ny, i, j, ccw, .. } => {
                let l = Loop { start: Vec2::new(x, y), pieces: vec![Piece::Arc { to: Vec2::new(nx, ny), c: Vec2::new(x + i, y + j), ccw }] };
                let pts = l.sample().into_iter().skip(1).map(|p| [p.x, p.y, z]).collect();
                push(beam, from, pts);
                x = nx;
                y = ny;
            }
            Move::Drill { pts, z: depth, .. } => {
                for p in pts {
                    push(false, [x, y, z], vec![[p.x, p.y, op.safe_z]]);
                    push(true, [p.x, p.y, op.safe_z], vec![[p.x, p.y, depth], [p.x, p.y, op.safe_z]]);
                    x = p.x;
                    y = p.y;
                    z = op.safe_z;
                }
            }
            Move::Beam { on, .. } => beam = on,
            _ => {}
        }
    }
    out
}

/// The cutting length, the rapid length and an estimate of the time (minutes) of the operations.
/// How serious a finding of the check before cutting is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    /// Worth a look; the program can run.
    Warn,
    /// Would break a tool, crash or spoil the part: fix it before cutting.
    Stop,
}

/// One finding of the check before cutting: which operation (from 0), how serious, what.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Finding {
    pub op: Option<usize>,
    pub severity: Severity,
    pub text: String,
}

/// The check before cutting: tools that cannot reach or are not in the library, speeds past the
/// machine, steps too heavy, threads without a hole, finishing before roughing.
pub fn preflight(page: &Draft2d, ops: &[CamOp]) -> Vec<Finding> {
    let lib = page.tool_library();
    let mach = page.machine_or_default();
    let mut out = Vec::new();
    let mut add = |op: Option<usize>, severity: Severity, text: String| {
        if out.len() < 200 {
            out.push(Finding { op, severity, text });
        }
    };
    let on: Vec<(usize, &CamOp)> = ops.iter().enumerate().filter(|(_, o)| o.enabled).collect();
    if on.is_empty() {
        add(None, Severity::Stop, "no operation is turned on".into());
    }
    for (i, op) in &on {
        let (i, op) = (*i, *op);
        if let Err(e) = op.check() {
            add(Some(i), Severity::Stop, e);
            continue;
        }
        if matches!(op.kind, CamKind::Cut | CamKind::Turn) {
            continue;
        }
        // The same T number for two different cutters.
        if let Some((j, other)) = on
            .iter()
            .find(|(j, o)| *j < i && o.tool == op.tool && (o.diameter - op.diameter).abs() > 1e-6 && !matches!(o.kind, CamKind::Cut | CamKind::Turn))
        {
            add(
                Some(i),
                Severity::Stop,
                format!(
                    "T{} is Ø{} here but Ø{} in operation {}: give each cutter its own number",
                    op.tool,
                    trim(op.diameter),
                    trim(other.diameter),
                    j + 1
                ),
            );
        }
        if op.rpm > mach.max_rpm + 0.5 {
            add(Some(i), Severity::Stop, format!("S{} is faster than the spindle's {} rpm", op.rpm.round(), mach.max_rpm.round()));
        }
        if op.feed > mach.max_feed + 0.5 {
            add(Some(i), Severity::Stop, format!("F{} is faster than the machine's {} mm/min", op.feed.round(), mach.max_feed.round()));
        }
        if op.safe_z < 2.0 {
            add(Some(i), Severity::Warn, format!("safe height Z{} is low: rapids pass close over clamps", trim(op.safe_z)));
        }
        let tool = lib.iter().find(|t| t.number == op.tool);
        let Some(t) = tool else {
            add(Some(i), Severity::Stop, format!("T{} is not in the tool library: its length and holder are not checked", op.tool));
            continue;
        };
        if (t.diameter - op.diameter).abs() > 0.01 && op.kind != CamKind::Chamfer {
            add(Some(i), Severity::Stop, format!("T{} in the library is Ø{}, the operation says Ø{}", t.number, trim(t.diameter), trim(op.diameter)));
        }
        if op.kind==CamKind::Drill && op.pitch==0. {
            if t.kind!=crate::cam_tools::ToolType::Drill || op.ids.iter().any(|id|page.entity(id).is_none_or(|e|matches!(e.shape,Shape::Circle{r,..} if (2.*r-t.diameter).abs()>0.00001))) {
                add(Some(i),Severity::Stop,"Drill does not match hole geometry or tool type".into());
            }
        }
        if (t.kind.drills() || t.kind.mills()) && [t.holder_diameter,t.holder_length,t.stickout,t.flute_length].iter().any(|v|!v.is_finite()||*v<=0.) {
            add(Some(i),Severity::Stop,"Invalid holder, stick-out or flute length".into());
        }
        // How deep the cutter goes below the top, and how much it takes at once.
        let reach = match op.kind {
            CamKind::Face => 0.0,
            CamKind::Chamfer => op.depth + 1.0 + op.stock,
            _ => op.depth,
        };
        if !op.kind.is_3d() && reach > t.stickout - 3.0 {
            add(
                Some(i),
                Severity::Stop,
                format!("{} mm deep but T{} stands out only {} mm: the holder would hit the part", trim(reach), t.number, trim(t.stickout)),
            );
        }
        if matches!(op.kind, CamKind::Profile | CamKind::Pocket | CamKind::Rough3d) && op.step_down > t.flute_length + 1e-6 {
            add(Some(i), Severity::Stop, format!("step down {} mm is more than the {} mm of flutes", trim(op.step_down), trim(t.flute_length)));
        }
        if matches!(op.kind, CamKind::Drill | CamKind::Spot) && op.depth > t.flute_length + 1e-6 {
            add(
                Some(i),
                Severity::Stop,
                format!("{} mm deep is past the {} mm of flutes: chips cannot get out", trim(op.depth), trim(t.flute_length)),
            );
        }
        if matches!(op.kind, CamKind::Profile | CamKind::Pocket) && op.stock < 0.2 && op.step_down > 2.0 * op.diameter + 1e-6 {
            add(Some(i), Severity::Warn, format!("a finishing pass {} mm deep with a Ø{} cutter may chatter", trim(op.step_down), trim(op.diameter)));
        }
        if matches!(op.kind, CamKind::Profile | CamKind::Pocket) && op.stock >= 0.2 && op.step_down > op.diameter + 1e-6 {
            add(
                Some(i),
                Severity::Warn,
                format!("step down {} mm is more than the cutter's Ø{}: a heavy cut", trim(op.step_down), trim(op.diameter)),
            );
        }
        if op.kind == CamKind::Drill && op.pitch == 0.0 && op.depth > 3.0 * op.diameter && op.peck <= 0.0 {
            add(
                Some(i),
                Severity::Warn,
                format!("a hole {} × its diameter deep without pecking (Q): set a peck so the chips break", trim(op.depth / op.diameter)),
            );
        }
        if op.kind == CamKind::Drill && op.pitch > 0.0 {
            if t.kind != crate::cam_tools::ToolType::Tap {
                add(Some(i), Severity::Stop, format!("tapping with T{}, which is not a tap", t.number));
            }
            let drilled = on.iter().any(|(j, o)| *j < i && o.kind == CamKind::Drill && o.pitch == 0.0 && o.ids.iter().any(|id| op.ids.contains(id)));
            if !drilled {
                add(Some(i), Severity::Stop, "tapping a hole no operation before it drills".into());
            }
            if (t.pitch - op.pitch).abs() > 1e-6 {
                add(Some(i), Severity::Warn, format!("the tap's pitch is {} but the operation feeds {}", trim(t.pitch), trim(op.pitch)));
            }
        }
        if op.kind == CamKind::Spot && t.kind != crate::cam_tools::ToolType::SpotDrill {
            add(Some(i), Severity::Warn, format!("spot drilling with T{}, which is not a spot drill", t.number));
        }
        // Finishing before the roughing of the same shapes.
        if op.stage() > Stage::Semi
            && op.stage() != Stage::Other
            && let Some((j, _)) =
                on.iter().find(|(j, o)| *j > i && matches!(o.stage(), Stage::Rough | Stage::Semi) && o.ids.iter().any(|id| op.ids.contains(id)))
        {
            add(Some(i), Severity::Warn, format!("finished before operation {} roughs the same shapes: press Sort", j + 1));
        }
    }
    out
}

/// The operations in machining order: face, rough, semi-finish, spot, drill, tap, then finish and
/// chamfer (laser, plasma and lathe operations keep their place at the end); otherwise as listed.
pub fn sort_ops(ops: &mut [CamOp]) {
    ops.sort_by_key(|o| o.stage());
}

pub fn stats(page: &Draft2d, ops: &[CamOp]) -> (f64, f64, f64) {
    let (mut cut, mut rapid, mut minutes) = (0.0, 0.0, 0.0);
    for op in ops.iter().filter(|o| o.enabled) {
        for (c, pts) in preview(page, op) {
            let len: f64 =
                pts.windows(2).map(|w| ((w[1][0] - w[0][0]).powi(2) + (w[1][1] - w[0][1]).powi(2) + (w[1][2] - w[0][2]).powi(2)).sqrt()).sum();
            if c {
                cut += len;
                // A lathe's feed is a turn's worth: at the speed the surface speed gives on the bar.
                let f = if op.kind == CamKind::Turn {
                    let d = turn_profile(page, op).map_or(50.0, |p| bar_of(op, &p));
                    op.feed * (op.rpm * 1000.0 / (std::f64::consts::PI * d.max(1.0))).min(op.max_rpm.max(1.0))
                } else {
                    op.feed
                };
                minutes += len / f.max(1.0);
            } else {
                rapid += len;
                minutes += len / 5000.0;
            }
        }
    }
    (cut, rapid, minutes)
}

/// The machine an automatic program is made for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Machine {
    /// A milling machine or router: holes drilled, the rest milled round.
    #[default]
    Mill,
    Laser,
    Plasma,
    /// A lathe: the drawn top half of the part is turned from bar.
    Lathe,
}

/// What the part is cut from.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Material {
    #[default]
    Aluminium,
    Steel,
    Stainless,
    Plastic,
    Wood,
    Epoxy,
    EpoxyBoard,
    PuBoard,
    Acrylic,
    Pom,
    Nylon,
    Hdpe,
    Pvc,
    Abs,
    Polycarbonate,
    Softwood,
    Hardwood,
    Plywood,
    Mdf,
    Hdf,
    Particleboard,
    Bamboo,
}

impl Material {
    pub const ALL: [Material; 22] = [
        Self::Aluminium, Self::Steel, Self::Stainless,
        Self::Epoxy, Self::EpoxyBoard, Self::PuBoard,
        Self::Wood, Self::Softwood, Self::Hardwood, Self::Plywood, Self::Mdf, Self::Hdf, Self::Particleboard, Self::Bamboo,
        Self::Plastic, Self::Acrylic, Self::Pom, Self::Nylon, Self::Hdpe, Self::Pvc, Self::Abs, Self::Polycarbonate,
    ];
    pub fn label(self) -> &'static str {
        match self {
            Self::Aluminium => "Aluminium",
            Self::Steel => "Mild steel",
            Self::Stainless => "Stainless steel",
            Self::Plastic => "Plastic (general)",
            Self::Wood => "Wood (general)",
            Self::Epoxy => "Epoxy resin (cured)",
            Self::EpoxyBoard => "Epoxy tooling board",
            Self::PuBoard => "PU tooling board",
            Self::Acrylic => "Acrylic / PMMA",
            Self::Pom => "POM / Acetal",
            Self::Nylon => "Nylon / PA",
            Self::Hdpe => "HDPE",
            Self::Pvc => "Rigid PVC",
            Self::Abs => "ABS",
            Self::Polycarbonate => "Polycarbonate",
            Self::Softwood => "Softwood",
            Self::Hardwood => "Hardwood",
            Self::Plywood => "Plywood",
            Self::Mdf => "MDF",
            Self::Hdf => "HDF",
            Self::Particleboard => "Particle board",
            Self::Bamboo => "Bamboo",
        }
    }
    pub fn preview_family(self)->Option<&'static str>{
        match self {
            Self::Wood|Self::Plastic|Self::Aluminium|Self::Steel|Self::Stainless=>None,
            Self::Softwood | Self::Hardwood | Self::Plywood | Self::Mdf | Self::Hdf | Self::Particleboard | Self::Bamboo => Some("wood"),
            _ => Some("plastic"),
        }
    }
    pub fn metal(self) -> bool {
        matches!(self, Material::Aluminium | Material::Steel | Material::Stainless)
    }
}

/// Drill sizes a shop has (mm): a circle this size (within 0.05) is drilled, not milled.
const DRILLS: [f64; 22] = [2.0, 2.5, 3.0, 3.3, 3.5, 4.0, 4.2, 4.5, 5.0, 5.5, 6.0, 6.5, 6.8, 7.0, 8.0, 8.5, 9.0, 10.0, 10.2, 10.5, 11.0, 12.0];
/// End mills to choose from, largest first.
const END_MILLS: [f64; 8] = [12.0, 10.0, 8.0, 6.0, 5.0, 4.0, 3.0, 2.0];

/// Facing passes over the box `lo`..`hi` (with the tool change).
pub fn face_moves(op: &CamOp, lo: Vec2, hi: Vec2) -> Vec<Move> {
    let mut m = vec![Move::Tool { tool: op.tool, rpm: op.rpm, coolant: op.coolant, name: op.name.clone() }];
    let r = op.diameter / 2.0;
    // Rows along X, the cutter past both ends; the first and last rows reach 15% of the
    // diameter over the edges.
    let over = 0.15 * op.diameter;
    let step = (op.diameter * op.stepover).max(0.1);
    let mut rows = Vec::new();
    let mut y = lo.y - over + r;
    while rows.len() < MAX_RINGS {
        rows.push(y.min(hi.y + over - r).max(lo.y - over + r));
        if y + r >= hi.y + over - 1e-9 {
            break;
        }
        y += step;
    }
    let (x0, x1) = (lo.x - r - 2.0, hi.x + r + 2.0);
    let n = ((op.depth / op.step_down).ceil() as usize).clamp(1, MAX_PASSES);
    for k in 1..=n {
        let z = op.depth - op.depth * k as f64 / n as f64;
        for (i, y) in rows.iter().enumerate() {
            let (a, b) = if i % 2 == 0 { (x0, x1) } else { (x1, x0) };
            if i == 0 {
                m.push(Move::Rapid { x: None, y: None, z: Some(op.safe_z) });
                m.push(Move::Rapid { x: Some(a), y: Some(*y), z: None });
                m.push(Move::Rapid { x: None, y: None, z: Some(z + op.retract.max(1.0)) });
                m.push(Move::Feed { x: None, y: None, z: Some(z), f: op.plunge.max(1.0) });
            } else {
                m.push(Move::Feed { x: Some(a), y: Some(*y), z: None, f: op.feed });
            }
            m.push(Move::Feed { x: Some(b), y: None, z: None, f: op.feed });
        }
        m.push(Move::Rapid { x: None, y: None, z: Some(op.safe_z) });
    }
    m
}

/// The standard drill a hole of this diameter is drilled with, if there is one.
pub fn drill_size(d: f64) -> Option<f64> {
    // The nearest drill within 0.1 mm: a circle read off a model's tessellated (or curved-face)
    // edge comes out a few hundredths small.
    DRILLS.iter().copied().filter(|x| (x - d).abs() <= 0.1).min_by(|a, b| (a - d).abs().total_cmp(&(b - d).abs()))
}

fn r1(v: f64) -> f64 {
    (v * 10.0).round() / 10.0
}

/// A whole program from the page in one go: every closed shape on a layer that is shown (but not
/// the DIM, TEXT, CENTER or HIDDEN layers) is a part or a hole of one. For a mill, round holes of
/// a drill size are drilled (one tool per size) and everything else is milled round with the
/// largest end mill that fits the smallest hole, holes inside, parts outside; for a laser or
/// plasma, all of it is cut, holes first. Speeds and feeds come from the material and thickness.
/// Returns the operations and a line for each, to show the person what was decided.
/// What Auto CAM on a mill puts in besides roughing and finishing.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AutoOptions {
    /// Facing: how much is taken off the top first (0: no facing).
    pub face: f64,
    /// A semi-finishing pass leaving 0.1 mm (None: for steel and stainless).
    pub semi: Option<bool>,
    /// Spot drill the holes before drilling.
    pub spot: bool,
    /// Tap the holes drilled to a metric tap drill size (M3 to M12).
    pub tap: bool,
    /// Chamfer the milled edges this wide (0: none).
    pub chamfer: f64,
}

impl Default for AutoOptions {
    fn default() -> Self {
        AutoOptions { face: 0.5, semi: None, spot: true, tap: false, chamfer: 0.5 }
    }
}

/// Metric coarse threads: tap drill, nominal size, pitch.
const TAPS: [(f64, f64, f64); 7] =
    [(2.5, 3.0, 0.5), (3.3, 4.0, 0.7), (4.2, 5.0, 0.8), (5.0, 6.0, 1.0), (6.8, 8.0, 1.25), (8.5, 10.0, 1.5), (10.2, 12.0, 1.75)];

pub fn auto(page: &Draft2d, machine: Machine, material: Material, thickness: f64) -> Result<(Vec<CamOp>, Vec<String>), String> {
    auto_with(page, machine, material, thickness, &AutoOptions::default())
}

/// Auto CAM: the whole program from the page's closed shapes, in machining order (on a mill:
/// face, rough, semi-finish, spot, drill, tap, chamfer, then finish, the part cut free last).
pub fn auto_with(
    page: &Draft2d,
    machine: Machine,
    material: Material,
    thickness: f64,
    opt: &AutoOptions,
) -> Result<(Vec<CamOp>, Vec<String>), String> {
    if material.preview_family().is_some() && machine!=Machine::Mill{
        return Err("This material is for mill previews only".into());
    }
    if machine == Machine::Lathe {
        return auto_lathe(page, material, thickness);
    }
    if !thickness.is_finite() || thickness <= 0.0 || thickness > 500.0 {
        return Err("give the thickness of the material (more than 0 mm)".into());
    }
    if machine == Machine::Plasma && !material.metal() {
        return Err("plasma cuts metal only: choose a laser or a mill for this material".into());
    }
    const SKIP: [&str; 4] = ["DIM", "TEXT", "CENTER", "HIDDEN"];
    let ids: Vec<String> = page
        .entities
        .iter()
        .filter(|e| !SKIP.contains(&e.layer.as_str()) && page.layer(&e.layer).is_none_or(|l| l.visible))
        .filter(|e| matches!(e.shape, Shape::Line { .. } | Shape::Arc { .. } | Shape::Circle { .. } | Shape::Polyline { .. }))
        .map(|e| e.id.clone())
        .collect();
    let (all, open) = outlines(page, &ids);
    if all.is_empty() {
        return Err("there is no closed shape to cut: draw the part's outline (REC, PL, C or joined lines)".into());
    }
    let mut lines = Vec::new();
    if open > 0 {
        lines.push(format!("{open} open line chain(s) left out: only closed shapes are cut"));
    }
    let inside = |o: &Outline| all.iter().filter(|x| *x != o && x.contains(o.a_point())).count() % 2 == 1;
    let parts = all.iter().filter(|o| !inside(o)).count();
    let holes = all.len() - parts;
    let metal = material.metal();
    match machine {
        Machine::Lathe => auto_lathe(page, material, thickness),
        Machine::Laser | Machine::Plasma => {
            let laser = machine == Machine::Laser;
            let (kerf, base, power) = if laser {
                let base = match material {
                    Material::Steel => 7000.0,
                    Material::Stainless => 7500.0,
                    Material::Aluminium => 8000.0,
                    Material::Plastic | Material::Epoxy | Material::EpoxyBoard | Material::PuBoard | Material::Acrylic | Material::Pom | Material::Nylon | Material::Hdpe | Material::Pvc | Material::Abs | Material::Polycarbonate => 2500.0,
                    Material::Wood | Material::Softwood | Material::Hardwood | Material::Plywood | Material::Mdf | Material::Hdf | Material::Particleboard | Material::Bamboo => 1800.0,
                };
                (0.15, base, 0.8)
            } else {
                (1.5, 6000.0, 0.7)
            };
            let feed = (base / thickness.max(0.5).powf(power)).round().clamp(100.0, 20_000.0);
            let pierce = if laser { r1(0.1 * thickness).max(0.1) } else { r1(0.2 + 0.05 * thickness) };
            let op = CamOp {
                name: if laser { "Laser cut".into() } else { "Plasma cut".into() },
                ids,
                diameter: kerf,
                feed,
                pierce,
                ..CamOp::new(CamKind::Cut)
            };
            lines.push(format!("{}: {parts} part(s), {holes} hole(s), holes first; kerf {kerf} mm, F{feed}, pierce {pierce} s", op.name));
            if all.iter().any(|o| inside(o) && o.size() < thickness) {
                lines.push("a hole smaller than the thickness will not cut cleanly".into());
            }
            Ok((vec![op], lines))
        }
        Machine::Mill => {
            // Round holes of a drill size are drilled; everything else is milled.
            let mut drills: Vec<(f64, Vec<String>)> = Vec::new();
            let mut mill_ids = Vec::new();
            for id in &ids {
                let Some(e) = page.entity(id) else { continue };
                if let Shape::Circle { c, r } = e.shape {
                    let o = Outline::Circle(c, r);
                    if let Some(d) = DRILLS.iter().copied().find(|d| (d - 2.0 * r).abs() <= 0.05)
                        && inside(&o)
                    {
                        match drills.iter_mut().find(|(x, _)| (*x - d).abs() < 1e-9) {
                            Some((_, v)) => v.push(id.clone()),
                            None => drills.push((d, vec![id.clone()])),
                        }
                        continue;
                    }
                }
                mill_ids.push(id.clone());
            }
            drills.sort_by(|a, b| a.0.total_cmp(&b.0));
            // Cutting speed (m/min) and feed per tooth per mm of diameter, carbide end mill.
            let (vc, fz, ap, flutes) = match material {
                Material::Aluminium => (250.0, 0.006, 0.5, 3.0),
                Material::Steel => (100.0, 0.004, 0.25, 4.0),
                Material::Stainless => (70.0, 0.003, 0.2, 4.0),
                Material::Plastic | Material::Epoxy | Material::EpoxyBoard | Material::PuBoard | Material::Acrylic | Material::Pom | Material::Nylon | Material::Hdpe | Material::Pvc | Material::Abs | Material::Polycarbonate => (200.0, 0.008, 1.0, 2.0),
                Material::Wood | Material::Softwood | Material::Hardwood | Material::Plywood | Material::Mdf | Material::Hdf | Material::Particleboard | Material::Bamboo => (300.0, 0.01, 1.0, 2.0),
            };
            // Drill: cutting speed (m/min) and feed per turn per mm of diameter, HSS-Co drill.
            let (vd, fd) = match material {
                Material::Aluminium => (60.0, 0.025),
                Material::Steel => (25.0, 0.015),
                Material::Stainless => (12.0, 0.012),
                Material::Plastic | Material::Epoxy | Material::EpoxyBoard | Material::PuBoard | Material::Acrylic | Material::Pom | Material::Nylon | Material::Hdpe | Material::Pvc | Material::Abs | Material::Polycarbonate => (40.0, 0.02),
                Material::Wood | Material::Softwood | Material::Hardwood | Material::Plywood | Material::Mdf | Material::Hdf | Material::Particleboard | Material::Bamboo => (50.0, 0.03),
            };
            let rpm = |v: f64, d: f64| (v * 1000.0 / (std::f64::consts::PI * d)).round().clamp(100.0, 18_000.0);
            // Each operation with what to tell the person about it; tools are numbered at the end,
            // in the order they are used.
            let semi = opt.semi.unwrap_or(matches!(material, Material::Steel | Material::Stainless));
            let through = r1(thickness + 0.5);
            // Each operation with what to tell the person about it; tools are numbered at the end,
            // in the order they are used.
            let mut list: Vec<(CamOp, String)> = Vec::new();
            let (mill_outlines, _) = outlines(page, &mill_ids);
            let st = page.stock_or_default();
            if opt.face > 0.0 && opt.face.is_finite() && st.top > 0.0 {
                // The stock standing above the part's top.
                let face = r1(st.top.min(10.0)).max(0.1);
                let d = 50.0;
                let n = rpm(vc * 0.8, d);
                let feed = (n * 5.0 * fz * 12.0).round().clamp(50.0, 5000.0);
                list.push((
                    CamOp {
                        name: format!("Face {} mm", trim(face)),
                        ids: ids.clone(),
                        diameter: d,
                        depth: face,
                        step_down: face,
                        rpm: n,
                        feed,
                        plunge: (feed / 3.0).round(),
                        coolant: metal,
                        ..CamOp::new(CamKind::Face)
                    },
                    format!("face mill Ø{}: face {} mm off the top down to Z0", trim(d), trim(face)),
                ));
            }
            let mut finish: Option<(CamOp, String)> = None;
            let mut chamfer: Option<(CamOp, String)> = None;
            if !mill_outlines.is_empty() {
                // The largest end mill that fits the smallest milled hole (with room to move).
                let smallest = mill_outlines
                    .iter()
                    .filter(|o| inside(o))
                    .map(|o| match o {
                        Outline::Circle(_, r) => 2.0 * r,
                        Outline::Polygon(p) => crate::draft2d::bounds(p).map_or(f64::MAX, |(lo, hi)| (hi.x - lo.x).min(hi.y - lo.y)),
                    })
                    .fold(f64::MAX, f64::min);
                let Some(d) = END_MILLS.iter().copied().find(|d| *d <= 0.8 * smallest) else {
                    return Err(format!("a hole of {} mm is too small to mill: draw it as a drill size or leave it out", r1(smallest)));
                };
                let n = rpm(vc, d);
                let feed = (n * flutes * fz * d).round().clamp(20.0, 20_000.0);
                let base = CamOp {
                    ids: mill_ids.clone(),
                    diameter: d,
                    rpm: n,
                    feed,
                    plunge: (feed / 3.0).round(),
                    coolant: metal,
                    ..CamOp::new(CamKind::Profile)
                };
                // Roughing leaves 0.3 mm on the walls and a 0.3 mm skin under the part, so it is
                // still held until the finishing pass cuts it free.
                let roughed = thickness > 1.5;
                let left = if semi { 0.1 } else { 0.3 };
                if roughed {
                    let depth = r1(thickness - 0.3).max(0.5);
                    let op = CamOp {
                        name: format!("Rough D{} end mill", trim(d)),
                        depth,
                        step_down: r1((ap * d).min(depth)).max(0.1),
                        stock: 0.3,
                        ..base.clone()
                    };
                    let line = format!(
                        "end mill Ø{}: rough {} shape(s) {} mm deep, 0.3 mm left on, {} mm a pass, S{n} F{feed}",
                        trim(d),
                        mill_outlines.len(),
                        trim(depth),
                        trim(op.step_down)
                    );
                    list.push((op, line));
                    if semi {
                        let op = CamOp {
                            name: format!("Semi-finish D{} end mill", trim(d)),
                            depth,
                            step_down: r1((2.0 * d).min(depth)).max(0.1),
                            stock: 0.1,
                            ..base.clone()
                        };
                        list.push((op, format!("end mill Ø{}: semi-finish, 0.1 mm left on", trim(d))));
                    }
                }
                let steps = (through / (2.0 * d)).ceil().max(1.0);
                let op = CamOp {
                    name: format!("Finish D{} end mill", trim(d)),
                    depth: through,
                    step_down: r1(through / steps).max(0.1),
                    stock: 0.0,
                    ..base.clone()
                };
                let line = format!(
                    "end mill Ø{}: finish the walls {} mm deep in {} pass(es), holes inside then the outside{}",
                    trim(d),
                    trim(through),
                    steps,
                    if st.bottom > 0.5 {
                        format!(", 0.5 mm into the {} mm held under the part", trim(st.bottom))
                    } else {
                        ", cutting the part free last".into()
                    }
                );
                finish = Some((op, line));
                if opt.chamfer > 0.0 && opt.chamfer.is_finite() {
                    let w = r1(opt.chamfer.min(5.0)).max(0.1);
                    if roughed {
                        let n = rpm(vc * 0.8, 10.0);
                        let feed = (n * 4.0 * fz * 6.0).round().clamp(20.0, 5000.0);
                        let op = CamOp {
                            name: format!("Chamfer {} mm", trim(w)),
                            ids: mill_ids.clone(),
                            diameter: 10.0,
                            depth: w,
                            stock: left,
                            rpm: n,
                            feed,
                            plunge: (feed / 3.0).round(),
                            coolant: metal,
                            ..CamOp::new(CamKind::Chamfer)
                        };
                        chamfer = Some((
                            op,
                            format!("chamfer mill 90°: {} mm chamfer on the edges, before the finishing pass so the part is still held", trim(w)),
                        ));
                    } else {
                        lines.push("no chamfer: a part this thin is cut free in its one pass".into());
                    }
                }
            }
            let mut holes = Vec::new();
            let spot_d = 10.0;
            for (d, hole_ids) in &drills {
                let d = *d;
                if opt.spot {
                    let depth = ((d.min(spot_d) + 0.4) / 2.0 * 100.0).round() / 100.0;
                    let n = rpm(vd, spot_d);
                    let feed = (n * fd * spot_d).round().clamp(10.0, 5_000.0);
                    holes.push((
                        0,
                        CamOp {
                            name: format!("Spot Ø{}", trim(d)),
                            ids: hole_ids.clone(),
                            diameter: spot_d,
                            depth,
                            rpm: n,
                            feed,
                            coolant: metal,
                            ..CamOp::new(CamKind::Spot)
                        },
                        format!("spot drill: {} hole(s) Ø{} started and chamfered 0.2 mm", hole_ids.len(), trim(d)),
                    ));
                }
                let depth = r1(thickness + 0.3 * d + 0.5);
                let n = rpm(vd, d);
                let feed = (n * fd * d).round().clamp(10.0, 5_000.0);
                let peck = if depth > 3.0 * d { r1(d) } else { 0.0 };
                holes.push((
                    1,
                    CamOp {
                        name: format!("Drill Ø{}", trim(d)),
                        ids: hole_ids.clone(),
                        diameter: d,
                        depth,
                        rpm: n,
                        feed,
                        peck,
                        coolant: metal,
                        ..CamOp::new(CamKind::Drill)
                    },
                    format!(
                        "drill Ø{}: {} hole(s), through {depth} mm, S{n} F{feed}{}",
                        trim(d),
                        hole_ids.len(),
                        if peck > 0.0 { format!(", peck {peck}") } else { String::new() }
                    ),
                ));
                if opt.tap
                    && let Some((_, m, pitch)) = TAPS.iter().find(|t| (t.0 - d).abs() < 1e-6)
                {
                    let n = rpm(
                        match material {
                            Material::Aluminium => 15.0,
                            Material::Steel => 8.0,
                            Material::Stainless => 5.0,
                            _ => 12.0,
                        },
                        *m,
                    )
                    .min(1500.0);
                    let feed = (n * pitch * 100.0).round() / 100.0;
                    holes.push((
                        2,
                        CamOp {
                            name: format!("Tap M{}", trim(*m)),
                            ids: hole_ids.clone(),
                            diameter: *m,
                            depth: r1(thickness + 1.0),
                            pitch: *pitch,
                            rpm: n,
                            feed,
                            retract: 5.0,
                            coolant: metal,
                            ..CamOp::new(CamKind::Drill)
                        },
                        format!("tap M{}×{}: {} hole(s), rigid tapping G84, S{n} F{feed}", trim(*m), trim(*pitch), hole_ids.len()),
                    ));
                }
            }
            // Spot all, then drill all, then tap all (one tool change each).
            holes.sort_by_key(|h| h.0);
            list.extend(holes.into_iter().map(|h| (h.1, h.2)));
            list.extend(chamfer);
            list.extend(finish);
            let mut ops = Vec::new();
            for (k, (mut op, line)) in list.into_iter().enumerate() {
                op.tool = k as u32 + 1;
                lines.push(format!("T{} {line}", op.tool));
                ops.push(op);
            }
            Ok((ops, lines))
        }
    }
}

/// Auto CAM on a lathe: every line and arc on a working layer is the profile; `bar` is the bar's
/// diameter (0: a little more than the part).
fn auto_lathe(page: &Draft2d, material: Material, bar: f64) -> Result<(Vec<CamOp>, Vec<String>), String> {
    if !bar.is_finite() || !(0.0..=2000.0).contains(&bar) {
        return Err("the bar diameter must be 0 (worked out) or a size in mm".into());
    }
    const SKIP: [&str; 5] = ["DIM", "TEXT", "CENTER", "HIDDEN", "HATCH"];
    let ids: Vec<String> = page
        .entities
        .iter()
        .filter(|e| !SKIP.contains(&e.layer.as_str()) && page.layer(&e.layer).is_none_or(|l| l.visible))
        .filter(|e| matches!(e.shape, Shape::Line { .. } | Shape::Arc { .. } | Shape::Polyline { closed: false, .. }))
        .map(|e| e.id.clone())
        .collect();
    // Surface speed (m/min), depth of cut a side, rough and finish feeds (mm/rev), carbide insert.
    let (vc, ap, f, ff) = match material {
        Material::Aluminium => (300.0, 2.0, 0.25, 0.1),
        Material::Steel => (180.0, 1.5, 0.25, 0.1),
        Material::Stainless => (120.0, 1.0, 0.2, 0.08),
        Material::Plastic | Material::Epoxy | Material::EpoxyBoard | Material::PuBoard | Material::Acrylic | Material::Pom | Material::Nylon | Material::Hdpe | Material::Pvc | Material::Abs | Material::Polycarbonate => (200.0, 2.0, 0.2, 0.1),
        Material::Wood | Material::Softwood | Material::Hardwood | Material::Plywood | Material::Mdf | Material::Hdf | Material::Particleboard | Material::Bamboo => (150.0, 2.0, 0.3, 0.15),
    };
    let op = CamOp { ids, rpm: vc, depth: ap, feed: f, plunge: ff, bar, coolant: material.metal(), ..CamOp::new(CamKind::Turn) };
    let prof = turn_profile(page, &op)?;
    let d = bar_of(&op, &prof);
    let line = format!(
        "T0101 turning from a {} mm bar: G71 rough {} mm a side at F{}, G70 finish at F{}, G96 S{} (at most {} rpm)",
        trim(d),
        trim(ap),
        trim(f),
        trim(ff),
        vc,
        op.max_rpm
    );
    Ok((vec![op], vec![line]))
}

fn trim(v: f64) -> String {
    let s = format!("{:.2}", v);
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

/// One piece of a lathe profile in page coordinates (x along the spindle, y the radius).
#[derive(Clone, Copy, Debug, PartialEq)]
enum TurnPiece {
    Line(Vec2),
    /// To the point, round the centre, counter-clockwise on the page or not.
    Arc(Vec2, Vec2, bool),
}

impl TurnPiece {
    fn end(&self) -> Vec2 {
        match self {
            TurnPiece::Line(q) | TurnPiece::Arc(q, ..) => *q,
        }
    }
}

/// The profile to turn: the op's lines and arcs joined end to end, from the end nearest the
/// front of the part (largest X on the page) towards the chuck.
fn turn_profile(page: &Draft2d, op: &CamOp) -> Result<(Vec2, Vec<TurnPiece>), String> {
    // Each piece with both ends, as (start, end, arc).
    let mut pieces: Vec<(Vec2, Vec2, Option<(Vec2, bool)>)> = Vec::new();
    for e in op.ids.iter().filter_map(|id| page.entity(id)) {
        match &e.shape {
            Shape::Line { a, b } => pieces.push((*a, *b, None)),
            Shape::Arc { .. } => {
                for p in e.shape.prims() {
                    if let crate::draft2d::Prim::Arc { c, .. } = p {
                        pieces.push((p.at(0.0), p.at(1.0), Some((c, true))));
                    }
                }
            }
            Shape::Polyline { .. } => {
                for p in e.shape.prims() {
                    if let crate::draft2d::Prim::Seg(a, b) = p {
                        pieces.push((a, b, None));
                    }
                }
            }
            _ => {}
        }
    }
    if pieces.is_empty() {
        return Err("select the lines and arcs of the part's profile (its top half)".into());
    }
    if pieces.len() > 5000 {
        return Err("the profile has too many pieces".into());
    }
    // Start at the end with the largest X that only one piece reaches.
    let tol = 1e-4;
    let ends: Vec<Vec2> = pieces.iter().flat_map(|p| [p.0, p.1]).collect();
    let lone = |q: Vec2| ends.iter().filter(|e| e.dist(q) < tol).count() == 1;
    let start = ends
        .iter()
        .copied()
        .filter(|q| lone(*q))
        .max_by(|a, b| a.x.total_cmp(&b.x))
        .ok_or("the profile is closed: draw only the outline to turn, not a closed shape")?;
    let mut at = start;
    let mut out = Vec::new();
    while !pieces.is_empty() {
        let Some(i) = pieces.iter().position(|p| p.0.dist(at) < tol || p.1.dist(at) < tol) else {
            return Err("the profile has a gap: its lines must meet end to end".into());
        };
        let (a, b, arc) = pieces.swap_remove(i);
        let (to, ccw) = if a.dist(at) < tol { (b, true) } else { (a, false) };
        out.push(match arc {
            Some((c, _)) => TurnPiece::Arc(to, c, ccw),
            None => TurnPiece::Line(to),
        });
        at = to;
    }
    Ok((start, out))
}

/// A lathe operation's profile as points (front first) and the bar's diameter, for the simulation.
pub fn turn_outline(page: &Draft2d, op: &CamOp) -> Option<(Vec<Vec2>, f64)> {
    let prof = turn_profile(page, op).ok()?;
    let bar = bar_of(op, &prof);
    let (start, pieces) = &prof;
    let mut pts = vec![*start];
    let mut at = *start;
    for p in pieces {
        match *p {
            TurnPiece::Line(q) => pts.push(q),
            TurnPiece::Arc(q, c, ccw) => {
                let l = Loop { start: at, pieces: vec![Piece::Arc { to: q, c, ccw }] };
                pts.extend(l.sample().into_iter().skip(1));
            }
        }
        at = p.end();
    }
    Some((pts, bar))
}

fn bar_of(op: &CamOp, (start, pieces): &(Vec2, Vec<TurnPiece>)) -> f64 {
    let top = pieces.iter().map(|p| p.end().y);
    let r = top.fold(start.y, f64::max);
    if op.bar > 0.0 { op.bar } else { (2.0 * r + 2.0).ceil() }
}

/// The lathe program (Fanuc style, diameters in X): G71 roughing and G70 finishing of each profile.
fn lathe_gcode(page: &Draft2d, ops: &[CamOp], program: u32, title: &str) -> Result<(String, Vec<String>), String> {
    let mut out = String::new();
    let mut notes = Vec::new();
    let title: String = title.chars().filter(|c| c.is_ascii_alphanumeric() || " -_.".contains(*c)).take(40).collect::<String>().to_uppercase();
    out.push_str(&format!(
        "%\nO{:04} ({})\n(MADE BY DRAFTNEW - CHECK BEFORE CUTTING)\n(LATHE: X IS DIAMETER, Z0 AT PAGE X0)\nG21 G18 G40 G99\nG28 U0. W0.\n",
        program.min(9999),
        title
    ));
    let mut block = 100;
    for op in ops.iter().filter(|o| o.enabled && o.kind == CamKind::Turn) {
        op.check()?;
        let prof = turn_profile(page, op).map_err(|e| format!("{}: {e}", op.name))?;
        let (start, pieces) = &prof;
        let bar = bar_of(op, &prof);
        let dia = |y: f64| num(2.0 * y);
        // G71 type I wants the diameter to grow (or stay) from the first block to the last.
        let mut last = *start;
        for p in pieces {
            let q = &p.end();
            if q.y < last.y - 1e-6 {
                notes.push(format!("{}: the profile goes in again (a groove or undercut): G71 type I does not cut it, check the program", op.name));
                break;
            }
            last = *q;
        }
        if pieces.iter().any(|p| p.end().y < -1e-9) || start.y < -1e-9 {
            return Err(format!("{}: draw the top half of the part (the radius is the page's Y, above 0)", op.name));
        }
        let (p_no, q_no) = (block, block + 100);
        block += 200;
        let tool = op.tool.min(99);
        out.push_str(&format!(
            "({} - T{tool:02}{tool:02})\n",
            op.name.to_uppercase().chars().filter(|c| c.is_ascii() && *c != '(' && *c != ')').collect::<String>()
        ));
        out.push_str(&format!("T{tool:02}{tool:02}\nG50 S{}\nG96 S{} M03\n", op.max_rpm.round() as i64, op.rpm.round() as i64));
        if op.coolant {
            out.push_str("M08\n");
        }
        let z_start = start.x + op.safe_z;
        out.push_str(&format!("G00 X{} Z{}\n", num(bar + 2.0), num(z_start)));
        out.push_str(&format!("G71 U{} R{}\n", num(op.depth), num(op.retract)));
        out.push_str(&format!("G71 P{p_no} Q{q_no} U{} W{} F{}\n", num(2.0 * op.stock), num(op.stock / 2.0), num(op.feed)));
        out.push_str(&format!("N{p_no} G00 X{}\n", dia(start.y)));
        out.push_str(&format!("G01 Z{} F{}\n", num(start.x), num(op.plunge)));
        let mut at = *start;
        for p in pieces {
            match *p {
                TurnPiece::Line(q) => out.push_str(&format!("G01 X{} Z{}\n", dia(q.y), num(q.x))),
                TurnPiece::Arc(q, c, ccw) => {
                    // Seen as drawn (X up, Z to the right), clockwise is G02.
                    out.push_str(&format!("{} X{} Z{} R{}\n", if ccw { "G03" } else { "G02" }, dia(q.y), num(q.x), num(c.dist(at))));
                }
            }
            let q = &p.end();
            at = *q;
        }
        out.push_str(&format!("N{q_no} G01 X{}\n", num(bar + 2.0)));
        out.push_str(&format!("G70 P{p_no} Q{q_no}\n"));
        out.push_str(&format!("G00 X{} Z{}\n", num(bar + 20.0), num(z_start)));
        if op.coolant {
            out.push_str("M09\n");
        }
        out.push_str("M05\nG28 U0. W0.\n");
    }
    if block == 100 {
        return Err("there is no operation to cut".into());
    }
    out.push_str("M30\n%\n");
    Ok((out, notes))
}

/// A lathe operation drawn on the page: the roughing passes (as G71 would take them, the
/// allowance left) and the finished profile.
fn turn_preview(page: &Draft2d, op: &CamOp) -> Vec<(bool, Vec<[f64; 3]>)> {
    let Ok(prof) = turn_profile(page, op) else { return Vec::new() };
    let bar_r = bar_of(op, &prof) / 2.0;
    let (start, pieces) = &prof;
    // The profile as points, start to end.
    let mut pts = vec![*start];
    let mut at = *start;
    for p in pieces {
        match *p {
            TurnPiece::Line(q) => pts.push(q),
            TurnPiece::Arc(q, c, ccw) => {
                let l = Loop { start: at, pieces: vec![Piece::Arc { to: q, c, ccw }] };
                pts.extend(l.sample().into_iter().skip(1));
            }
        }
        let q = &p.end();
        at = *q;
    }
    let mut out = Vec::new();
    let front = start.x + op.safe_z;
    // Roughing: one pass a depth down from the bar, from the front to where the profile (with
    // its allowance) stands in the way.
    let depth = op.depth.max(0.05);
    let mut r = bar_r - depth;
    let mut passes = 0;
    while r > start.y + op.stock && passes < 400 {
        let stop = pts.windows(2).find_map(|w| {
            let (a, b) = (w[0], w[1]);
            let (ya, yb) = (a.y + op.stock, b.y + op.stock);
            ((ya - r) * (yb - r) <= 0.0 && (ya - yb).abs() > 1e-12).then(|| a.x + (b.x - a.x) * (r - ya) / (yb - ya))
        });
        let end = stop.unwrap_or_else(|| pts.last().map_or(start.x, |p| p.x));
        out.push((false, vec![[front, r + op.retract, 0.0], [front, r, 0.0]]));
        out.push((true, vec![[front, r, 0.0], [end + op.stock, r, 0.0]]));
        r -= depth;
        passes += 1;
    }
    out.push((false, vec![[front, bar_r + 1.0, 0.0], [front, start.y, 0.0], [start.x, start.y, 0.0]]));
    out.push((true, pts.iter().map(|p| [p.x, p.y, 0.0]).collect()));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page_with(shapes: Vec<Shape>) -> (Draft2d, Vec<String>) {
        let mut d = Draft2d::new();
        let ids = shapes.into_iter().map(|s| d.add(s).unwrap()).collect();
        (d, ids)
    }

    fn v(x: f64, y: f64) -> Vec2 {
        Vec2::new(x, y)
    }

    #[test]
    fn an_outside_profile_of_a_square_rolls_round_its_corners() {
        let (d, ids) = page_with(vec![Shape::Polyline { pts: vec![v(0.0, 0.0), v(100.0, 0.0), v(100.0, 50.0), v(0.0, 50.0)], closed: true }]);
        let op = CamOp { ids, depth: 6.0, step_down: 2.0, ..CamOp::new(CamKind::Profile) };
        let (g, notes) = gcode(&d, &[op], 1, "plate").unwrap();
        assert!(notes.is_empty(), "{notes:?}");
        // Three passes, four corner arcs each, cut clockwise (G02) outside the square.
        assert_eq!(g.matches("G02").count(), 12, "{g}");
        assert!(g.contains("Z-2.") && g.contains("Z-4.") && g.contains("Z-6."), "{g}");
        assert!(g.contains("T01 M06") && g.contains("S3000 M03") && g.contains("G43 H01") && g.ends_with("M30\n%\n"));
        // The path stays one radius (5) outside.
        let lines: Vec<&str> = g.lines().filter(|l| l.starts_with("G01 X")).collect();
        assert!(lines.iter().any(|l| l.contains("Y-5.")), "{lines:?}");
    }

    #[test]
    fn an_outside_profile_cuts_the_holes_of_the_part_inside_and_first() {
        let plate = Shape::Polyline { pts: vec![v(0.0, 0.0), v(200.0, 0.0), v(200.0, 120.0), v(0.0, 120.0)], closed: true };
        let (d, ids) = page_with(vec![plate, Shape::Circle { c: v(100.0, 60.0), r: 30.0 }]);
        let op = CamOp { ids, depth: 3.0, step_down: 3.0, diameter: 10.0, ..CamOp::new(CamKind::Profile) };
        let (moves, _) = op_moves(&d, &op).unwrap();
        // The first cut is the hole, one radius inside it: 30 - 5 = 25 from its centre.
        let first = moves.iter().find_map(|m| if let Move::Arc { x, y, .. } = m { Some(v(*x, *y)) } else { None }).unwrap();
        assert!((first.dist(v(100.0, 60.0)) - 25.0).abs() < 1e-6, "{first:?}");
    }

    #[test]
    fn a_lathe_profile_becomes_a_g71_and_g70_program() {
        // The top half of a shaft: the face, a round on its corner, Ø20 for 30, then Ø30.
        let (d, ids) = page_with(vec![
            Shape::Line { a: v(0.0, 0.0), b: v(0.0, 8.0) },
            Shape::Arc { c: v(-2.0, 8.0), r: 2.0, start: 0.0, end: 90.0 },
            Shape::Line { a: v(-30.0, 10.0), b: v(-2.0, 10.0) },
            Shape::Line { a: v(-30.0, 10.0), b: v(-30.0, 15.0) },
            Shape::Line { a: v(-30.0, 15.0), b: v(-60.0, 15.0) },
        ]);
        let op = CamOp { ids, ..CamOp::new(CamKind::Turn) };
        let (g, notes) = gcode(&d, std::slice::from_ref(&op), 1, "shaft").unwrap();
        assert!(notes.is_empty(), "{notes:?}");
        for want in [
            "G21 G18 G40 G99",
            "T0101",
            "G50 S2500",
            "G96 S180 M03",
            "G00 X34. Z2.",
            "G71 U1.5 R0.5",
            "G71 P100 Q200 U0.4 W0.1 F0.25",
            "N100 G00 X0.",
            "G01 Z0. F0.1",
            "G01 X16. Z0.",
            "G03 X20. Z-2. R2.",
            "G01 X20. Z-30.",
            "G01 X30. Z-30.",
            "G01 X30. Z-60.",
            "N200 G01 X34.",
            "G70 P100 Q200",
            "M30",
        ] {
            assert!(g.contains(want), "{want} missing in\n{g}");
        }
        // The passes shown: from the bar (r 16) down 1.5 at a time.
        let pv = preview(&d, &op);
        assert!(pv.iter().filter(|(c, _)| *c).count() >= 5);
        // A lathe operation and a mill one do not share a program; a closed shape is not a profile.
        let mill = CamOp { ids: op.ids.clone(), ..CamOp::new(CamKind::Profile) };
        assert!(gcode(&d, &[op, mill], 1, "x").is_err());
        let (d2, ids2) = page_with(vec![Shape::Circle { c: v(0.0, 5.0), r: 3.0 }]);
        assert!(gcode(&d2, &[CamOp { ids: ids2, ..CamOp::new(CamKind::Turn) }], 1, "x").is_err());
        // Auto CAM on a lathe: the whole page, the bar worked out.
        let (ops, lines) = auto(&d, Machine::Lathe, Material::Steel, 0.0).unwrap();
        assert_eq!(ops.len(), 1);
        assert!(lines[0].contains("32 mm bar"), "{lines:?}");
    }

    #[test]
    fn a_pocket_cuts_rings_from_the_middle_out_and_a_hole_is_drilled() {
        let (d, ids) = page_with(vec![Shape::Circle { c: v(0.0, 0.0), r: 20.0 }]);
        let op = CamOp { ids: ids.clone(), depth: 3.0, step_down: 3.0, diameter: 10.0, stepover: 0.5, ..CamOp::new(CamKind::Pocket) };
        let (moves, _) = op_moves(&d, &op).unwrap();
        let rings = moves.iter().filter(|m| matches!(m, Move::Arc { .. })).count() / 2;
        assert_eq!(rings, 3, "radii 15, 10 and 5");
        let drill = CamOp { ids, peck: 2.0, ..CamOp::new(CamKind::Drill) };
        let (g, _) = gcode(&d, &[drill], 2, "holes").unwrap();
        assert!(g.contains("G98 G83 X0. Y0. Z-10. R2. Q2. F120") && g.contains("G80"), "{g}");
    }

    #[test]
    fn laser_cuts_holes_before_the_part_and_lines_that_meet_make_a_shape() {
        let (d, ids) = page_with(vec![
            Shape::Line { a: v(0.0, 0.0), b: v(80.0, 0.0) },
            Shape::Line { a: v(80.0, 0.0), b: v(80.0, 40.0) },
            Shape::Line { a: v(80.0, 40.0), b: v(0.0, 40.0) },
            Shape::Line { a: v(0.0, 0.0), b: v(0.0, 40.0) },
            Shape::Circle { c: v(40.0, 20.0), r: 5.0 },
        ]);
        let (o, open) = outlines(&d, &ids);
        assert_eq!((o.len(), open), (2, 0));
        let op = CamOp { ids, ..CamOp::new(CamKind::Cut) };
        let (moves, _) = op_moves(&d, &op).unwrap();
        let first_arc = moves.iter().position(|m| matches!(m, Move::Arc { .. })).unwrap();
        let first_line = moves.iter().position(|m| matches!(m, Move::Feed { x: Some(_), .. })).unwrap();
        assert!(first_arc < first_line, "the hole is cut first");
        let (g, _) = gcode(&d, &[op], 3, "laser").unwrap();
        assert_eq!(g.matches("M03").count(), 2);
        assert!(g.contains("G04 P500"));
        // Bad numbers are refused.
        assert!(CamOp { diameter: -1.0, ..CamOp::default() }.check().is_err());
        assert!(gcode(&d, &[], 1, "x").is_err());
    }

    #[test]
    fn an_inside_offset_too_big_for_the_shape_is_refused() {
        let sq = [v(0.0, 0.0), v(8.0, 0.0), v(8.0, 8.0), v(0.0, 8.0)];
        assert!(offset_polygon(&sq, -3.0).is_some());
        assert!(offset_polygon(&sq, -5.0).is_none());
        // A notched (concave) shape offset outwards stays one closed loop.
        let l = offset_polygon(&[v(0.0, 0.0), v(30.0, 0.0), v(30.0, 30.0), v(15.0, 10.0), v(0.0, 30.0)], 2.0).unwrap();
        assert!(l.area() > 900.0 * 0.5);
    }
}
