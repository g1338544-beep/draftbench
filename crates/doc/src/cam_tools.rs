//! The CAM tool library and machine of the 2D page: the cutters (end mills, drills, taps, …) and
//! their holders, the machine's spindle and limits, and spindle speeds and feeds worked out from a
//! tool, the material and the machine. Every number can be set by hand; a 0 in a tool's cutting
//! speed or feed per tooth means "from the tables".

use serde::{Deserialize, Serialize};

use crate::cam2d::Material;

/// What a tool is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolType {
    /// Flat end mill.
    #[default]
    FlatMill,
    /// Ball nose end mill.
    BallMill,
    /// End mill with a corner radius.
    BullMill,
    FaceMill,
    ChamferMill,
    Drill,
    /// Short stiff drill that marks a hole's centre.
    SpotDrill,
    /// Tap: cuts a thread of its pitch (G84).
    Tap,
    /// Lathe turning insert (the diameter is twice its nose radius).
    Turning,
    Laser,
    Plasma,
}

impl ToolType {
    pub const ALL: [ToolType; 11] = [
        ToolType::FlatMill,
        ToolType::BallMill,
        ToolType::BullMill,
        ToolType::FaceMill,
        ToolType::ChamferMill,
        ToolType::Drill,
        ToolType::SpotDrill,
        ToolType::Tap,
        ToolType::Turning,
        ToolType::Laser,
        ToolType::Plasma,
    ];

    pub fn label(self) -> &'static str {
        match self {
            ToolType::FlatMill => "Flat end mill",
            ToolType::BallMill => "Ball end mill",
            ToolType::BullMill => "Bull nose end mill",
            ToolType::FaceMill => "Face mill",
            ToolType::ChamferMill => "Chamfer mill",
            ToolType::Drill => "Drill",
            ToolType::SpotDrill => "Spot drill",
            ToolType::Tap => "Tap",
            ToolType::Turning => "Turning insert",
            ToolType::Laser => "Laser head",
            ToolType::Plasma => "Plasma torch",
        }
    }

    pub fn id(self) -> &'static str {
        match self {
            ToolType::FlatMill => "flat_mill",
            ToolType::BallMill => "ball_mill",
            ToolType::BullMill => "bull_mill",
            ToolType::FaceMill => "face_mill",
            ToolType::ChamferMill => "chamfer_mill",
            ToolType::Drill => "drill",
            ToolType::SpotDrill => "spot_drill",
            ToolType::Tap => "tap",
            ToolType::Turning => "turning",
            ToolType::Laser => "laser",
            ToolType::Plasma => "plasma",
        }
    }

    pub fn from_id(s: &str) -> Option<ToolType> {
        ToolType::ALL.into_iter().find(|t| t.id() == s)
    }

    /// Mills cut sideways; drills, spot drills and taps go straight down.
    pub fn mills(self) -> bool {
        matches!(self, ToolType::FlatMill | ToolType::BallMill | ToolType::BullMill | ToolType::FaceMill | ToolType::ChamferMill)
    }

    pub fn drills(self) -> bool {
        matches!(self, ToolType::Drill | ToolType::SpotDrill | ToolType::Tap)
    }
}

/// What the cutting edge is made of.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Grade {
    #[default]
    Carbide,
    /// High speed steel (with cobalt).
    Hss,
}

/// One cutter of the library.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CamTool {
    /// T number (also its length offset H and radius offset D).
    pub number: u32,
    pub name: String,
    pub kind: ToolType,
    pub grade: Grade,
    pub diameter: f64,
    /// Corner radius of a bull nose (a ball's is half the diameter).
    pub corner_radius: f64,
    pub flutes: u32,
    pub flute_length: f64,
    /// How far it stands out of its holder.
    pub stickout: f64,
    /// Point angle of a drill or spot drill, or the angle of a chamfer mill (degrees).
    pub tip_angle: f64,
    /// Thread pitch of a tap (mm).
    pub pitch: f64,
    /// The holder: its name, diameter and length (drawn in the simulation).
    pub holder: String,
    pub holder_diameter: f64,
    pub holder_length: f64,
    /// Cutting speed (m/min) and feed per tooth (mm); 0 takes them from the tables.
    pub vc: f64,
    pub fz: f64,
}

impl Default for CamTool {
    fn default() -> Self {
        CamTool {
            number: 1,
            name: String::new(),
            kind: ToolType::FlatMill,
            grade: Grade::Carbide,
            diameter: 10.0,
            corner_radius: 0.0,
            flutes: 3,
            flute_length: 22.0,
            stickout: 40.0,
            tip_angle: 118.0,
            pitch: 0.0,
            holder: "ER32 collet".into(),
            holder_diameter: 50.0,
            holder_length: 60.0,
            vc: 0.0,
            fz: 0.0,
        }
    }
}

fn trim(v: f64) -> String {
    let s = format!("{v:.2}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

impl CamTool {
    /// A tool of `kind` and diameter with the usual shape for it.
    pub fn new(number: u32, kind: ToolType, diameter: f64) -> CamTool {
        let d = diameter;
        let base =
            CamTool { number, kind, diameter: d, flute_length: (d * 2.5).max(3.0), stickout: (d * 4.0).clamp(15.0, 120.0), ..CamTool::default() };
        let t = match kind {
            ToolType::FlatMill => CamTool { flutes: if d < 6.0 { 2 } else { 3 }, ..base },
            ToolType::BallMill => CamTool { flutes: 2, corner_radius: d / 2.0, ..base },
            ToolType::BullMill => CamTool { flutes: 4, corner_radius: (d * 0.1).max(0.2), ..base },
            ToolType::FaceMill => CamTool {
                flutes: 5,
                flute_length: 6.0,
                stickout: 50.0,
                holder: "Face mill arbor".into(),
                holder_diameter: d * 0.6,
                holder_length: 40.0,
                ..base
            },
            ToolType::ChamferMill => CamTool { flutes: 4, tip_angle: 90.0, ..base },
            ToolType::Drill => CamTool { grade: Grade::Hss, flutes: 2, flute_length: d * 8.0, stickout: d * 10.0 + 10.0, tip_angle: 118.0, ..base },
            ToolType::SpotDrill => CamTool { grade: Grade::Hss, flutes: 2, tip_angle: 90.0, flute_length: d, stickout: 30.0, ..base },
            ToolType::Tap => CamTool {
                grade: Grade::Hss,
                flutes: 3,
                pitch: metric_pitch(d),
                flute_length: d * 2.0,
                stickout: d * 6.0 + 20.0,
                holder: "Tapping chuck".into(),
                ..base
            },
            ToolType::Turning => {
                CamTool { flutes: 1, corner_radius: d / 2.0, holder: "Turning holder".into(), holder_diameter: 25.0, holder_length: 100.0, ..base }
            }
            ToolType::Laser | ToolType::Plasma => {
                CamTool { flutes: 0, holder: "Cutting head".into(), holder_diameter: 30.0, holder_length: 80.0, ..base }
            }
        };
        CamTool { name: t.default_name(), ..t }
    }

    /// A name from the kind and size, as "D10 flat end mill" or "M8x1.25 tap".
    pub fn default_name(&self) -> String {
        match self.kind {
            ToolType::Tap => format!("M{}x{} tap", trim(self.diameter), trim(self.pitch)),
            ToolType::BullMill => format!("D{} R{} bull nose end mill", trim(self.diameter), trim(self.corner_radius)),
            ToolType::Turning => format!("R{} turning insert", trim(self.diameter / 2.0)),
            ToolType::Laser | ToolType::Plasma => format!("{} (kerf {})", self.kind.label(), trim(self.diameter)),
            k => format!("D{} {}", trim(self.diameter), k.label().to_lowercase()),
        }
    }

    /// Whether the numbers make a tool.
    pub fn check(&self) -> Result<(), String> {
        let ok = |v: f64, hi: f64| v.is_finite() && (0.0..=hi).contains(&v);
        if self.number == 0 || self.number > 999 {
            return Err("the tool number must be 1…999".into());
        }
        if !(ok(self.diameter, 1000.0) && self.diameter > 0.0) {
            return Err("the diameter must be more than 0".into());
        }
        for v in [self.corner_radius, self.flute_length, self.stickout, self.holder_diameter, self.holder_length, self.vc] {
            if !ok(v, 10_000.0) {
                return Err("a size is out of range".into());
            }
        }
        if !ok(self.tip_angle, 180.0) || !ok(self.pitch, 20.0) || !ok(self.fz, 10.0) || self.flutes > 100 {
            return Err("an angle, pitch, feed or flute count is out of range".into());
        }
        if self.kind == ToolType::Tap && self.pitch <= 0.0 {
            return Err("a tap needs its thread pitch".into());
        }
        if self.name.chars().count() > 80 || self.holder.chars().count() > 80 {
            return Err("a name is too long".into());
        }
        Ok(())
    }
}

/// The coarse ISO metric pitch of a thread (M3 0.5 … M24 3), else a tenth of the size.
pub fn metric_pitch(d: f64) -> f64 {
    const COARSE: [(f64, f64); 13] = [
        (2.0, 0.4),
        (2.5, 0.45),
        (3.0, 0.5),
        (4.0, 0.7),
        (5.0, 0.8),
        (6.0, 1.0),
        (8.0, 1.25),
        (10.0, 1.5),
        (12.0, 1.75),
        (14.0, 2.0),
        (16.0, 2.0),
        (20.0, 2.5),
        (24.0, 3.0),
    ];
    COARSE.iter().find(|(m, _)| (m - d).abs() < 0.05).map_or((d / 10.0 * 100.0).round() / 100.0, |(_, p)| *p)
}

/// The tap drill for a metric thread: the size less the pitch.
pub fn tap_drill(d: f64, pitch: f64) -> f64 {
    ((d - pitch) * 10.0).round() / 10.0
}

/// The machine the program is for.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CamMachine {
    pub name: String,
    /// The spindle's taper or collet (BT30, BT40, HSK63A, ER32, …).
    pub spindle: String,
    pub max_rpm: f64,
    /// The fastest cutting feed and the rapid rate (mm/min).
    pub max_feed: f64,
    pub rapid: f64,
    /// Travels in X, Y and Z (mm).
    pub travel: [f64; 3],
    /// Seconds a tool change takes (for the time estimate).
    pub tool_change: f64,
}

impl Default for CamMachine {
    fn default() -> Self {
        CamMachine {
            name: "3-axis mill (Fanuc)".into(),
            spindle: "BT40".into(),
            max_rpm: 8000.0,
            max_feed: 10_000.0,
            rapid: 24_000.0,
            travel: [800.0, 500.0, 500.0],
            tool_change: 6.0,
        }
    }
}

/// The spindles a machine can be given.
pub const SPINDLES: [&str; 9] = ["BT30", "BT40", "BT50", "CAT40", "HSK63A", "ISO30 router", "ER32 router", "Lathe turret", "Cutting head"];

impl CamMachine {
    pub fn check(&self) -> Result<(), String> {
        let ok = |v: f64| v.is_finite() && v > 0.0 && v < 1e7;
        if !(ok(self.max_rpm) && ok(self.max_feed) && ok(self.rapid) && self.travel.iter().all(|t| ok(*t))) {
            return Err("the machine's speeds and travels must be more than 0".into());
        }
        if !(0.0..=600.0).contains(&self.tool_change) || self.name.chars().count() > 80 || self.spindle.chars().count() > 40 {
            return Err("a machine setting is out of range".into());
        }
        Ok(())
    }
}

/// A starting library: common end mills, drills, spot drill, taps and cutting heads.
pub fn starter_library() -> Vec<CamTool> {
    let list: [(ToolType, f64); 15] = [
        (ToolType::FlatMill, 10.0),
        (ToolType::FlatMill, 6.0),
        (ToolType::FlatMill, 12.0),
        (ToolType::BallMill, 6.0),
        (ToolType::FaceMill, 50.0),
        (ToolType::SpotDrill, 10.0),
        (ToolType::Drill, 5.0),
        (ToolType::Drill, 6.8),
        (ToolType::Drill, 8.5),
        (ToolType::Drill, 10.0),
        (ToolType::Tap, 6.0),
        (ToolType::Tap, 8.0),
        (ToolType::Tap, 10.0),
        (ToolType::ChamferMill, 10.0),
        (ToolType::Turning, 0.8),
    ];
    list.iter().enumerate().map(|(i, (k, d))| CamTool::new(i as u32 + 1, *k, *d)).collect()
}

/// Spindle speed and feeds for a tool cutting a material on a machine.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Speeds {
    /// rpm
    pub rpm: f64,
    /// Cutting feed and plunge feed (mm/min); a tap's is its pitch a turn.
    pub feed: f64,
    pub plunge: f64,
    /// The cutting speed and feed per tooth used.
    pub vc: f64,
    pub fz: f64,
    /// Depth of cut a pass (mm), for mills.
    pub step_down: f64,
}

/// Cutting speed (m/min) for the tool on the material: the tool's own when set, else the tables.
fn table_vc(tool: &CamTool, m: Material) -> f64 {
    let idx = match m {
        Material::Aluminium => 0,
        Material::Steel => 1,
        Material::Stainless => 2,
        Material::Plastic | Material::Epoxy | Material::EpoxyBoard | Material::PuBoard | Material::Acrylic | Material::Pom | Material::Nylon | Material::Hdpe | Material::Pvc | Material::Abs | Material::Polycarbonate => 3,
        Material::Wood | Material::Softwood | Material::Hardwood | Material::Plywood | Material::Mdf | Material::Hdf | Material::Particleboard | Material::Bamboo => 4,
    };
    let row: [f64; 5] = match (tool.kind, tool.grade) {
        (ToolType::Tap, _) => [15.0, 8.0, 4.0, 10.0, 10.0],
        (ToolType::Drill | ToolType::SpotDrill, Grade::Hss) => [60.0, 25.0, 12.0, 40.0, 50.0],
        (ToolType::Drill | ToolType::SpotDrill, Grade::Carbide) => [150.0, 70.0, 45.0, 100.0, 120.0],
        (ToolType::Turning, _) => [300.0, 180.0, 120.0, 200.0, 150.0],
        (_, Grade::Hss) => [80.0, 30.0, 15.0, 60.0, 100.0],
        (_, Grade::Carbide) => [250.0, 100.0, 70.0, 200.0, 300.0],
    };
    row[idx]
}

/// Feed per tooth (mm) for each mm of the tool's diameter, by material.
fn table_fz(m: Material) -> f64 {
    match m {
        Material::Aluminium => 0.006,
        Material::Steel => 0.004,
        Material::Stainless => 0.003,
        Material::Plastic | Material::Epoxy | Material::EpoxyBoard | Material::PuBoard | Material::Acrylic | Material::Pom | Material::Nylon | Material::Hdpe | Material::Pvc | Material::Abs | Material::Polycarbonate => 0.008,
        Material::Wood | Material::Softwood | Material::Hardwood | Material::Plywood | Material::Mdf | Material::Hdf | Material::Particleboard | Material::Bamboo => 0.01,
    }
}

/// Speeds and feeds: rpm = Vc·1000 / (π·D) and feed = rpm × teeth × fz, both held under the
/// machine's limits; a drill feeds a turn's worth (fz is then per turn); a tap feeds its pitch a
/// turn; a lathe insert gives the surface speed (G96) and a feed per turn.
pub fn speeds(tool: &CamTool, m: Material, machine: &CamMachine) -> Speeds {
    let d = tool.diameter.max(0.1);
    let vc = if tool.vc > 0.0 { tool.vc } else { table_vc(tool, m) };
    let rpm = (vc * 1000.0 / (std::f64::consts::PI * d)).round().clamp(10.0, machine.max_rpm.max(10.0));
    let cap = |f: f64| f.round().clamp(1.0, machine.max_feed.max(1.0));
    match tool.kind {
        ToolType::Tap => {
            let feed = (rpm * tool.pitch * 100.0).round() / 100.0;
            Speeds { rpm, feed, plunge: feed, vc, fz: tool.pitch, step_down: 0.0 }
        }
        ToolType::Drill | ToolType::SpotDrill => {
            // Feed a turn: a share of the diameter.
            let k = match m {
                Material::Aluminium => 0.025,
                Material::Steel => 0.015,
                Material::Stainless => 0.012,
                Material::Plastic | Material::Epoxy | Material::EpoxyBoard | Material::PuBoard | Material::Acrylic | Material::Pom | Material::Nylon | Material::Hdpe | Material::Pvc | Material::Abs | Material::Polycarbonate => 0.02,
                Material::Wood | Material::Softwood | Material::Hardwood | Material::Plywood | Material::Mdf | Material::Hdf | Material::Particleboard | Material::Bamboo => 0.03,
            };
            let fz = if tool.fz > 0.0 { tool.fz } else { ((k * d.min(25.0)) * 1000.0).round() / 1000.0 };
            let feed = cap(rpm * fz);
            Speeds { rpm, feed, plunge: feed, vc, fz, step_down: 0.0 }
        }
        ToolType::Turning => {
            let f = if tool.fz > 0.0 { tool.fz } else { 0.25 };
            Speeds { rpm: vc, feed: f, plunge: (f * 0.4 * 100.0).round() / 100.0, vc, fz: f, step_down: 1.5 }
        }
        ToolType::Laser | ToolType::Plasma => Speeds { rpm: 0.0, feed: 0.0, plunge: 0.0, vc: 0.0, fz: 0.0, step_down: 0.0 },
        _ => {
            let fz = if tool.fz > 0.0 { tool.fz } else { table_fz(m) * d.min(25.0) };
            let feed = cap(rpm * f64::from(tool.flutes.max(1)) * fz);
            let ap = match m {
                Material::Aluminium => 0.5,
                Material::Steel => 0.25,
                Material::Stainless => 0.2,
                _ => 1.0,
            };
            let step = ((ap * d).min(tool.flute_length.max(0.1)) * 10.0).round() / 10.0;
            Speeds { rpm, feed, plunge: (feed / 3.0).round().max(1.0), vc, fz, step_down: step.max(0.1) }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn speeds_follow_the_cutting_speed_and_stay_under_the_machine() {
        let m = CamMachine::default();
        let em = CamTool::new(1, ToolType::FlatMill, 10.0);
        let s = speeds(&em, Material::Aluminium, &m);
        // 250 m/min on Ø10: 7958 rpm; 3 teeth × 0.06 mm.
        assert_eq!(s.rpm, 7958.0);
        assert!((s.feed - (7958.0 * 3.0 * 0.06f64).round()).abs() < 1.0, "{s:?}");
        // A small cutter would spin past the spindle's limit: held to it.
        let small = CamTool::new(2, ToolType::FlatMill, 2.0);
        assert_eq!(speeds(&small, Material::Aluminium, &m).rpm, 8000.0);
        // An M8 tap: pitch 1.25, feed = rpm × pitch.
        let tap = CamTool::new(3, ToolType::Tap, 8.0);
        assert_eq!(tap.pitch, 1.25);
        let s = speeds(&tap, Material::Steel, &m);
        assert!((s.feed - s.rpm * 1.25).abs() < 0.01);
        assert_eq!(tap_drill(8.0, 1.25), 6.8);
        // Given numbers win over the tables.
        let own = CamTool { vc: 100.0, fz: 0.05, ..em };
        let s = speeds(&own, Material::Steel, &m);
        assert_eq!(s.rpm, 3183.0);
        assert!(starter_library().iter().all(|t| t.check().is_ok()));
        assert!(CamTool { pitch: 0.0, ..tap }.check().is_err());
    }
}
