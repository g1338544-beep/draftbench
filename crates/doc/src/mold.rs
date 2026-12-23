//! Molds and dies: the materials a part is moulded, cast or pressed from, the forces the machine
//! must hold (clamping, locking, blanking, bending, drawing, bolts), and checks of a part for a
//! mold (draft, undercuts, wall thickness, projected area). The fill of a mold is in
//! [`crate::mold_flow`].
//!
//! The numbers are the usual shop estimates from typical material data (generic values, not a
//! supplier's sheet); each result says how it was worked out so it can be checked by hand.

use serde::Serialize;

/// How a part is made in a mold.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Process {
    Injection,
    DieCasting,
}

/// A plastic or a casting alloy, with typical processing data.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct MoldMaterial {
    pub id: &'static str,
    pub name: &'static str,
    pub process: Process,
    /// Melt (or pouring) temperature, the mold's (die's), and the part's ejection temperature
    /// (for an alloy: its solidus) (°C).
    pub melt_c: f64,
    pub mold_c: f64,
    pub eject_c: f64,
    /// Where it stops flowing (plastics: the no-flow temperature; alloys: the liquidus) (°C).
    pub no_flow_c: f64,
    /// Density solid and molten (g/cm³).
    pub density: f64,
    pub density_melt: f64,
    /// Effective melt viscosity at moulding shear rates (Pa·s).
    pub viscosity: f64,
    /// Thermal diffusivity (mm²/s).
    pub diffusivity: f64,
    /// Linear shrinkage (%), what the mold is made larger by.
    pub shrink: f64,
    /// The pressure in the cavity the clamp must hold shut (MPa).
    pub cavity_mpa: f64,
    /// The longest flow for a wall's thickness (flow length / thickness) it fills.
    pub flow_ratio: f64,
    /// The wall thickness it is usually moulded at (mm, from, to).
    pub wall: (f64, f64),
    /// Die casting: the gate velocity (m/s), the solids at the end of filling (%), the units
    /// factor and the fill-time constant of the NADCA fill-time formula (s/mm).
    pub gate_velocity: f64,
    pub solids_pct: f64,
    pub z_factor: f64,
    pub k_fill: f64,
}

const fn plastic(
    id: &'static str,
    name: &'static str,
    t: (f64, f64, f64, f64),
    density: (f64, f64),
    viscosity: f64,
    diffusivity: f64,
    shrink: f64,
    cavity_mpa: f64,
    flow_ratio: f64,
    wall: (f64, f64),
) -> MoldMaterial {
    MoldMaterial {
        id,
        name,
        process: Process::Injection,
        melt_c: t.0,
        mold_c: t.1,
        eject_c: t.2,
        no_flow_c: t.3,
        density: density.0,
        density_melt: density.1,
        viscosity,
        diffusivity,
        shrink,
        cavity_mpa,
        flow_ratio,
        wall,
        gate_velocity: 0.0,
        solids_pct: 0.0,
        z_factor: 0.0,
        k_fill: 0.0,
    }
}

const fn alloy(
    id: &'static str,
    name: &'static str,
    t: (f64, f64, f64, f64),
    density: (f64, f64),
    shrink: f64,
    cavity_mpa: f64,
    wall: (f64, f64),
    fill: (f64, f64, f64, f64),
) -> MoldMaterial {
    MoldMaterial {
        id,
        name,
        process: Process::DieCasting,
        melt_c: t.0,
        mold_c: t.1,
        eject_c: t.2,
        no_flow_c: t.3,
        density: density.0,
        density_melt: density.1,
        viscosity: 0.003,
        diffusivity: 40.0,
        shrink,
        cavity_mpa,
        flow_ratio: 0.0,
        wall,
        gate_velocity: fill.0,
        solids_pct: fill.1,
        z_factor: fill.2,
        k_fill: fill.3,
    }
}

/// The materials, plastics first. Typical values (generic grades).
pub const MOLD_MATERIALS: &[MoldMaterial] = &[
    plastic("pp", "PP (polypropylene)", (230.0, 40.0, 93.0, 140.0), (0.90, 0.73), 150.0, 0.09, 1.6, 25.0, 250.0, (0.8, 3.8)),
    plastic("abs", "ABS", (240.0, 60.0, 88.0, 130.0), (1.04, 0.95), 250.0, 0.11, 0.5, 30.0, 190.0, (1.1, 3.6)),
    plastic("pc", "PC (polycarbonate)", (300.0, 85.0, 127.0, 180.0), (1.20, 1.07), 400.0, 0.13, 0.6, 50.0, 120.0, (1.0, 3.8)),
    plastic("pa66", "PA66 (nylon 66)", (285.0, 80.0, 150.0, 230.0), (1.14, 0.98), 120.0, 0.10, 1.5, 35.0, 200.0, (0.8, 3.0)),
    plastic("pa66_gf30", "PA66 GF30 (30% glass)", (290.0, 90.0, 200.0, 240.0), (1.37, 1.17), 200.0, 0.12, 0.5, 45.0, 140.0, (0.8, 3.0)),
    plastic("pom", "POM (acetal)", (205.0, 90.0, 140.0, 160.0), (1.41, 1.17), 200.0, 0.10, 2.0, 40.0, 150.0, (0.8, 3.0)),
    plastic("hdpe", "HDPE (polyethylene)", (220.0, 35.0, 80.0, 125.0), (0.95, 0.74), 150.0, 0.15, 2.5, 20.0, 250.0, (0.8, 3.0)),
    plastic("ps", "PS (polystyrene)", (220.0, 40.0, 80.0, 120.0), (1.05, 0.95), 150.0, 0.09, 0.5, 25.0, 220.0, (0.9, 3.8)),
    plastic("pmma", "PMMA (acrylic)", (240.0, 60.0, 85.0, 130.0), (1.18, 1.05), 500.0, 0.11, 0.5, 35.0, 130.0, (0.6, 3.8)),
    alloy("adc12", "ADC12 aluminium (Al-Si-Cu)", (660.0, 220.0, 515.0, 580.0), (2.70, 2.50), 0.6, 60.0, (1.0, 5.0), (40.0, 25.0, 3.8, 0.0346)),
    alloy("a380", "A380 aluminium", (660.0, 220.0, 540.0, 595.0), (2.71, 2.50), 0.6, 60.0, (1.0, 5.0), (40.0, 25.0, 3.8, 0.0346)),
    alloy("zamak3", "Zamak 3 zinc", (420.0, 180.0, 381.0, 387.0), (6.60, 6.20), 0.6, 25.0, (0.5, 3.0), (40.0, 25.0, 2.5, 0.0252)),
    alloy("az91d", "AZ91D magnesium", (670.0, 220.0, 470.0, 595.0), (1.81, 1.65), 0.7, 50.0, (1.0, 4.0), (60.0, 20.0, 2.5, 0.025)),
];

pub fn mold_material(id: &str) -> Option<&'static MoldMaterial> {
    MOLD_MATERIALS.iter().find(|m| m.id.eq_ignore_ascii_case(id.trim()))
}

/// A sheet a die presses: tensile and shear strength (MPa), the punch-to-die clearance (each
/// side, % of the thickness) and the blank holder's pressure for drawing (MPa).
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct SheetMaterial {
    pub id: &'static str,
    pub name: &'static str,
    pub uts: f64,
    pub shear: f64,
    pub clearance_pct: f64,
    pub holder_mpa: f64,
}

pub const SHEET_MATERIALS: &[SheetMaterial] = &[
    SheetMaterial { id: "spcc", name: "SPCC (cold rolled steel)", uts: 330.0, shear: 270.0, clearance_pct: 6.0, holder_mpa: 2.5 },
    SheetMaterial { id: "sphc", name: "SPHC (hot rolled steel)", uts: 340.0, shear: 280.0, clearance_pct: 6.0, holder_mpa: 2.5 },
    SheetMaterial { id: "secc", name: "SECC (electro-galvanised)", uts: 330.0, shear: 270.0, clearance_pct: 6.0, holder_mpa: 2.5 },
    SheetMaterial { id: "spfh590", name: "SPFH590 (high strength)", uts: 590.0, shear: 480.0, clearance_pct: 8.0, holder_mpa: 3.0 },
    SheetMaterial { id: "sus304", name: "SUS304 (stainless)", uts: 650.0, shear: 520.0, clearance_pct: 8.0, holder_mpa: 3.0 },
    SheetMaterial { id: "sus430", name: "SUS430 (stainless)", uts: 480.0, shear: 390.0, clearance_pct: 7.0, holder_mpa: 3.0 },
    SheetMaterial { id: "al1100", name: "A1100 aluminium", uts: 125.0, shear: 75.0, clearance_pct: 5.0, holder_mpa: 1.2 },
    SheetMaterial { id: "al5052", name: "A5052 aluminium", uts: 230.0, shear: 150.0, clearance_pct: 5.0, holder_mpa: 1.2 },
    SheetMaterial { id: "brass", name: "C2680 brass", uts: 360.0, shear: 280.0, clearance_pct: 5.0, holder_mpa: 2.0 },
    SheetMaterial { id: "copper", name: "C1100 copper", uts: 240.0, shear: 170.0, clearance_pct: 5.0, holder_mpa: 2.0 },
];

pub fn sheet_material(id: &str) -> Option<&'static SheetMaterial> {
    SHEET_MATERIALS.iter().find(|m| m.id.eq_ignore_ascii_case(id.trim()))
}

/// How far 90° springs back at an inside radius of one thickness (degrees), and the smallest
/// inside radius it is bent to without cracking (thicknesses): usual workshop figures.
pub fn bend_limits(m: &SheetMaterial) -> (f64, f64) {
    match m.id {
        "spfh590" => (2.5, 1.5),
        "sphc" => (0.8, 0.8),
        "sus304" => (2.0, 0.5),
        "sus430" => (1.5, 1.0),
        "al1100" => (0.8, 0.2),
        "al5052" => (1.8, 1.0),
        "brass" => (1.2, 0.5),
        "copper" => (0.7, 0.2),
        _ => (0.8, 0.4),
    }
}

/// Metric coarse bolts: size, nominal diameter (mm), tensile stress area (mm²).
pub const BOLTS: &[(&str, f64, f64)] = &[
    ("M4", 4.0, 8.78),
    ("M5", 5.0, 14.2),
    ("M6", 6.0, 20.1),
    ("M8", 8.0, 36.6),
    ("M10", 10.0, 58.0),
    ("M12", 12.0, 84.3),
    ("M16", 16.0, 157.0),
    ("M20", 20.0, 245.0),
    ("M24", 24.0, 353.0),
    ("M30", 30.0, 561.0),
];

/// Property classes and their yield (0.2 % proof) strength (MPa).
pub const BOLT_GRADES: &[(&str, f64)] = &[("8.8", 640.0), ("10.9", 940.0), ("12.9", 1100.0)];

/// Machine sizes (tonnes of clamping or pressing force) as builders list them.
pub const INJECTION_TONS: &[f64] =
    &[30.0, 50.0, 80.0, 100.0, 130.0, 160.0, 200.0, 250.0, 300.0, 350.0, 450.0, 550.0, 650.0, 850.0, 1000.0, 1300.0, 1600.0, 2000.0, 2500.0, 3000.0];
pub const DIE_CAST_TONS: &[f64] = &[80.0, 125.0, 160.0, 250.0, 350.0, 500.0, 650.0, 800.0, 1000.0, 1250.0, 1650.0, 2000.0, 2500.0, 3000.0, 4000.0];
pub const PRESS_TONS: &[f64] = &[25.0, 35.0, 45.0, 60.0, 80.0, 110.0, 150.0, 200.0, 250.0, 300.0, 400.0, 500.0, 600.0, 800.0, 1000.0, 1200.0];

/// Newtons in a tonne-force.
pub const N_PER_TONNE: f64 = 9806.65;

/// One number worked out: what it is, its value and unit, and how (the formula with the numbers).
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct CalcLine {
    pub label: String,
    pub value: f64,
    pub unit: String,
    pub how: String,
}

/// A calculation's results, the main one first, then notes (warnings start with "!").
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Calc {
    pub lines: Vec<CalcLine>,
    pub notes: Vec<String>,
}

impl Calc {
    fn add(&mut self, label: &str, value: f64, unit: &str, how: String) {
        self.lines.push(CalcLine { label: label.into(), value: round_to(value, 4), unit: unit.into(), how });
    }
    pub fn value(&self, label: &str) -> Option<f64> {
        self.lines.iter().find(|l| l.label == label).map(|l| l.value)
    }
}

fn round_to(v: f64, sig: i32) -> f64 {
    if v == 0.0 || !v.is_finite() {
        return if v.is_finite() { 0.0 } else { v };
    }
    let mag = v.abs().log10().floor() as i32;
    let f = 10f64.powi(sig - 1 - mag);
    (v * f).round() / f
}

fn n(v: f64) -> String {
    let r = round_to(v, 4);
    if (r - r.round()).abs() < 1e-9 { format!("{}", r.round() as i64) } else { format!("{r}") }
}

/// The smallest machine in `sizes` that gives `tons`; None past the biggest.
pub fn machine_size(sizes: &[f64], tons: f64) -> Option<f64> {
    sizes.iter().copied().find(|s| *s + 1e-9 >= tons)
}

fn need(ok: bool, what: &str) -> Result<(), String> {
    if ok { Ok(()) } else { Err(what.to_string()) }
}

fn finite_pos(v: f64, max: f64) -> bool {
    v.is_finite() && v > 0.0 && v <= max
}

/// A sensible fill time for an injection shot of `volume` cm³ (s).
pub fn injection_fill_time(volume_cm3: f64) -> f64 {
    (0.4 + 0.12 * volume_cm3.max(0.0).sqrt()).clamp(0.3, 6.0)
}

/// The cooling time of a wall `wall` mm thick down to its ejection temperature (s):
/// t = s² / (π² α) · ln(8/π² · (Tm − Tw) / (Te − Tw)).
pub fn cooling_time(m: &MoldMaterial, wall: f64) -> f64 {
    let ratio = 8.0 / (std::f64::consts::PI.powi(2)) * (m.melt_c - m.mold_c) / (m.eject_c - m.mold_c).max(1.0);
    (wall * wall / (std::f64::consts::PI.powi(2) * m.diffusivity.max(1e-6)) * ratio.max(1.0001).ln()).max(0.0)
}

/// The NADCA fill time of a die casting with walls `wall` mm thick (s):
/// t = k · (Ti − Tf + S·Z) / (Tf − Td) · T.
pub fn die_fill_time(m: &MoldMaterial, wall: f64) -> f64 {
    m.k_fill * (m.melt_c - m.no_flow_c + m.solids_pct * m.z_factor) / (m.no_flow_c - m.mold_c).max(1.0) * wall
}

/// Injection moulding: the clamping force for `area` cm² projected (one cavity) at the
/// material's cavity pressure, with the runners (`runner_pct` % more area) and a safety factor,
/// the machine that gives it, the shot, the cooling and cycle time.
pub fn injection(area_cm2: f64, volume_cm3: f64, wall: f64, m: &MoldMaterial, cavities: u32, runner_pct: f64, safety: f64) -> Result<Calc, String> {
    need(finite_pos(area_cm2, 1e6), "the projected area must be over 0 cm²")?;
    need(finite_pos(volume_cm3, 1e7), "the part's volume must be over 0 cm³")?;
    need(finite_pos(wall, 50.0), "the wall thickness must be 0 to 50 mm")?;
    need((1..=128).contains(&cavities), "1 to 128 cavities")?;
    need(runner_pct.is_finite() && (0.0..=200.0).contains(&runner_pct), "the runners add 0 to 200 % of the area")?;
    need(safety.is_finite() && (1.0..=3.0).contains(&safety), "the safety factor is 1 to 3")?;
    let mut c = Calc::default();
    let cav = f64::from(cavities);
    let a = area_cm2 * cav * (1.0 + runner_pct / 100.0);
    let kn = a * 100.0 * m.cavity_mpa / 1000.0;
    let tons = kn * 1000.0 / N_PER_TONNE * safety;
    c.add(
        "Clamping force",
        tons,
        "t",
        format!(
            "{} cm² × {} cavities × (1 + {} % runners) = {} cm²;  × {} MPa = {} kN;  × safety {} = {} t",
            n(area_cm2),
            cavities,
            n(runner_pct),
            n(a),
            n(m.cavity_mpa),
            n(kn),
            n(safety),
            n(tons)
        ),
    );
    match machine_size(INJECTION_TONS, tons) {
        Some(s) => c.add("Machine", s, "t", format!("the smallest common machine of {} t or more", n(tons))),
        None => c.notes.push(format!("! {} t is more than the largest usual machine: fewer cavities or a smaller part", n(tons))),
    }
    let shot = volume_cm3 * cav * (1.0 + runner_pct / 100.0) * m.density;
    c.add("Shot weight", shot, "g", format!("{} cm³ × {} cavities × (1 + {} %) × {} g/cm³", n(volume_cm3), cavities, n(runner_pct), n(m.density)));
    let fill = injection_fill_time(volume_cm3 * cav);
    c.add("Fill time", fill, "s", format!("about 0.4 + 0.12 × √(shot volume {} cm³)", n(volume_cm3 * cav)));
    let cool = cooling_time(m, wall);
    c.add(
        "Cooling time",
        cool,
        "s",
        format!(
            "s² / (π² α) × ln(8/π² × (Tm − Tw)/(Te − Tw)) = {}² / (π² × {}) × ln(8/π² × ({} − {})/({} − {}))",
            n(wall),
            n(m.diffusivity),
            n(m.melt_c),
            n(m.mold_c),
            n(m.eject_c),
            n(m.mold_c)
        ),
    );
    let cycle = fill + 0.6 * fill.max(1.0) + cool + 4.0;
    c.add("Cycle time", cycle, "s", format!("fill {} + pack {} + cooling {} + open, eject, close 4 s", n(fill), n(0.6 * fill.max(1.0)), n(cool)));
    c.add("Shrinkage", m.shrink, "%", format!("make the mold {} % larger (×{})", n(m.shrink), n(1.0 + m.shrink / 100.0)));
    if wall < m.wall.0 {
        c.notes.push(format!(
            "! {} mm is thinner than {} is usually moulded ({} to {} mm): it may not fill",
            n(wall),
            m.name,
            n(m.wall.0),
            n(m.wall.1)
        ));
    } else if wall > m.wall.1 {
        c.notes.push(format!(
            "! {} mm is thicker than usual for {} ({} to {} mm): sink marks, voids and a long cycle",
            n(wall),
            m.name,
            n(m.wall.0),
            n(m.wall.1)
        ));
    }
    Ok(c)
}

/// Die casting: the locking force for `area` cm² projected (with the overflows and runners,
/// `overflow_pct` % more) at the casting pressure, the machine, the shot, the fill time and the
/// gate's area for the alloy's gate velocity.
pub fn die_casting(
    area_cm2: f64,
    volume_cm3: f64,
    wall: f64,
    m: &MoldMaterial,
    cavities: u32,
    overflow_pct: f64,
    pressure_mpa: f64,
    safety: f64,
) -> Result<Calc, String> {
    need(finite_pos(area_cm2, 1e6), "the projected area must be over 0 cm²")?;
    need(finite_pos(volume_cm3, 1e7), "the part's volume must be over 0 cm³")?;
    need(finite_pos(wall, 50.0), "the wall thickness must be 0 to 50 mm")?;
    need((1..=32).contains(&cavities), "1 to 32 cavities")?;
    need(overflow_pct.is_finite() && (0.0..=200.0).contains(&overflow_pct), "the overflows and runners add 0 to 200 %")?;
    need(finite_pos(pressure_mpa, 300.0), "the casting pressure must be 0 to 300 MPa")?;
    need(safety.is_finite() && (1.0..=3.0).contains(&safety), "the safety factor is 1 to 3")?;
    let mut c = Calc::default();
    let cav = f64::from(cavities);
    let a = area_cm2 * cav * (1.0 + overflow_pct / 100.0);
    let kn = a * 100.0 * pressure_mpa / 1000.0;
    let tons = kn * 1000.0 / N_PER_TONNE * safety;
    c.add(
        "Locking force",
        tons,
        "t",
        format!(
            "{} cm² × {} cavities × (1 + {} % overflows, runners, biscuit) = {} cm²;  × {} MPa = {} kN;  × safety {} = {} t",
            n(area_cm2),
            cavities,
            n(overflow_pct),
            n(a),
            n(pressure_mpa),
            n(kn),
            n(safety),
            n(tons)
        ),
    );
    match machine_size(DIE_CAST_TONS, tons) {
        Some(s) => c.add("Machine", s, "t", format!("the smallest common machine of {} t or more", n(tons))),
        None => c.notes.push(format!("! {} t is more than the largest usual machine", n(tons))),
    }
    let shot_cm3 = volume_cm3 * cav * (1.0 + overflow_pct / 100.0);
    c.add(
        "Shot weight",
        shot_cm3 * m.density,
        "g",
        format!("{} cm³ × {} × (1 + {} %) × {} g/cm³", n(volume_cm3), cavities, n(overflow_pct), n(m.density)),
    );
    let fill = die_fill_time(m, wall);
    c.add(
        "Fill time",
        fill * 1000.0,
        "ms",
        format!(
            "k × (Ti − Tf + S·Z)/(Tf − Td) × T = {} × ({} − {} + {} × {})/({} − {}) × {} mm",
            n(m.k_fill),
            n(m.melt_c),
            n(m.no_flow_c),
            n(m.solids_pct),
            n(m.z_factor),
            n(m.no_flow_c),
            n(m.mold_c),
            n(wall)
        ),
    );
    // Through the gates goes each cavity's part and its overflows.
    let gate = volume_cm3 * (1.0 + overflow_pct / 100.0) * 1000.0 / (fill.max(1e-4) * m.gate_velocity * 1000.0);
    c.add(
        "Gate area (each cavity)",
        gate,
        "mm²",
        format!(
            "volume {} mm³ / (fill {} s × gate velocity {} m/s)",
            n(volume_cm3 * (1.0 + overflow_pct / 100.0) * 1000.0),
            n(fill),
            n(m.gate_velocity)
        ),
    );
    let gt = (wall * 0.6).clamp(0.6, 4.0);
    c.add("Gate thickness", gt, "mm", format!("about 0.6 × the wall {} mm", n(wall)));
    c.add("Gate width", gate / gt, "mm", format!("{} mm² / {} mm", n(gate), n(gt)));
    let plunger = (shot_cm3 * 1000.0 / 0.4 / 400.0 * 4.0 / std::f64::consts::PI).sqrt();
    c.add("Plunger diameter", plunger, "mm", "a shot sleeve 400 mm long, 40 % full".to_string());
    c.add("Shrinkage", m.shrink, "%", format!("make the die {} % larger", n(m.shrink)));
    if wall < m.wall.0 {
        c.notes.push(format!("! {} mm is thinner than {} is usually cast ({} to {} mm)", n(wall), m.name, n(m.wall.0), n(m.wall.1)));
    } else if wall > m.wall.1 {
        c.notes.push(format!("! {} mm is thick for die casting {}: porosity; core it out", n(wall), m.name));
    }
    Ok(c)
}

/// A press tonnage: `kn` with a safety factor, and the press that gives it.
fn press(c: &mut Calc, kn: f64, safety: f64, what: &str) {
    let tons = kn * 1000.0 / N_PER_TONNE * safety;
    c.add("Press force", tons, "t", format!("{what} {} kN × safety {} = {} t", n(kn), n(safety), n(tons)));
    match machine_size(PRESS_TONS, tons) {
        Some(s) => c.add("Press", s, "t", format!("the smallest common press of {} t or more", n(tons))),
        None => c.notes.push(format!("! {} t is more than the largest usual press", n(tons))),
    }
}

/// Blanking and piercing: the cutting force round `perimeter` mm of cut through `t` mm of
/// sheet, stripping, the press, and the punch-to-die clearance.
pub fn blanking(perimeter: f64, t: f64, m: &SheetMaterial, safety: f64) -> Result<Calc, String> {
    need(finite_pos(perimeter, 1e6), "the length cut must be over 0 mm")?;
    need(finite_pos(t, 50.0), "the sheet must be 0 to 50 mm thick")?;
    need(safety.is_finite() && (1.0..=3.0).contains(&safety), "the safety factor is 1 to 3")?;
    let mut c = Calc::default();
    let kn = perimeter * t * m.shear / 1000.0;
    c.add("Cutting force", kn, "kN", format!("L × t × τ = {} mm × {} mm × {} MPa", n(perimeter), n(t), n(m.shear)));
    let strip = 0.1 * kn;
    c.add("Stripping force", strip, "kN", "about 10 % of the cutting force".to_string());
    press(&mut c, kn + strip, safety, "cutting + stripping");
    let cl = m.clearance_pct / 100.0 * t;
    c.add("Clearance (each side)", cl, "mm", format!("{} % × {} mm: a blank's size is the die's, a hole's the punch's", n(m.clearance_pct), n(t)));
    Ok(c)
}

/// How a sheet is bent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Bend {
    V,
    U,
    Wipe,
}

/// Bending `length` mm of `t` mm sheet: V in a die `opening` wide (0: 8 t), U in a channel die,
/// or wiped down over an edge.
pub fn bending(length: f64, t: f64, m: &SheetMaterial, kind: Bend, opening: f64, safety: f64) -> Result<Calc, String> {
    need(finite_pos(length, 1e5), "the bend must be over 0 mm long")?;
    need(finite_pos(t, 50.0), "the sheet must be 0 to 50 mm thick")?;
    need(safety.is_finite() && (1.0..=3.0).contains(&safety), "the safety factor is 1 to 3")?;
    let mut c = Calc::default();
    let w = if opening.is_finite() && opening > t { opening } else { 8.0 * t };
    let v = 1.33 * length * t * t * m.uts / w / 1000.0;
    let (kn, how) = match kind {
        Bend::V => (v, format!("1.33 × L × t² × σb / W = 1.33 × {} × {}² × {} / {} mm", n(length), n(t), n(m.uts), n(w))),
        Bend::U => {
            // A channel bends two edges at once against a pad.
            let f = 0.4 * length * t * m.uts / 1000.0;
            (f * 1.3, format!("0.4 × L × t × σb = 0.4 × {} × {} × {} = {} kN, + 30 % for the pad", n(length), n(t), n(m.uts), n(f)))
        }
        Bend::Wipe => (v / 2.0 * 1.3, format!("half a V bend over the same opening {} mm, + 30 % for the pad holding the sheet", n(w))),
    };
    c.add("Bending force", kn, "kN", how);
    press(&mut c, kn, safety, "bending");
    if kind == Bend::V {
        c.add("Die opening", w, "mm", "8 × t unless given (6 to 12 t)".to_string());
        c.add("Smallest flange", 0.7 * w, "mm", "about 0.7 × the die opening".to_string());
    }
    Ok(c)
}

/// Drawing a round cup `d` mm across (the punch), `h` mm deep from `t` mm sheet: the blank,
/// the draw ratio and how many draws it takes, the drawing and blank holder forces, the press.
pub fn drawing(d: f64, h: f64, t: f64, m: &SheetMaterial, safety: f64) -> Result<Calc, String> {
    need(finite_pos(d, 5000.0), "the cup must be over 0 mm across")?;
    need(finite_pos(h, 5000.0), "the cup must be over 0 mm deep")?;
    need(finite_pos(t, 20.0) && t < d / 2.0, "the sheet must be over 0 mm thick and thinner than the cup's radius")?;
    need(safety.is_finite() && (1.0..=3.0).contains(&safety), "the safety factor is 1 to 3")?;
    let mut c = Calc::default();
    let blank = (d * d + 4.0 * d * h).sqrt();
    c.add("Blank diameter", blank, "mm", format!("√(d² + 4 d h) = √({}² + 4 × {} × {})", n(d), n(d), n(h)));
    let beta = blank / d;
    c.add("Draw ratio", beta, "", format!("D / d = {} / {}", n(blank), n(d)));
    // First draw to about 2.0, each one after about 1.25 more.
    let mut draws = 1u32;
    let mut di = blank / 2.0;
    while di > d + 1e-9 && draws < 12 {
        draws += 1;
        di /= 1.25;
    }
    c.add("Draws", f64::from(draws), "", "the first draw to D/2, each redraw 1.25 smaller".to_string());
    let d1 = d.max(blank / 2.0);
    let k = (blank / d1 - 0.7).clamp(0.3, 1.0);
    let kn = std::f64::consts::PI * d1 * t * m.uts * k / 1000.0;
    c.add("Drawing force", kn, "kN", format!("π × d × t × σb × (D/d − 0.7) = π × {} × {} × {} × {}", n(d1), n(t), n(m.uts), n(k)));
    let r_die = 6.0 * t;
    let ring = std::f64::consts::PI / 4.0 * (blank * blank - (d1 + 2.0 * r_die).powi(2)).max(0.0);
    let holder = ring * m.holder_mpa / 1000.0;
    c.add("Blank holder force", holder, "kN", format!("the ring under the holder {} mm² × {} MPa", n(ring), n(m.holder_mpa)));
    press(&mut c, kn + holder, safety, "drawing + blank holder");
    c.add("Clearance (each side)", 1.1 * t, "mm", "about 1.1 × t for drawing".to_string());
    if draws > 1 {
        c.notes.push(format!("! D/d {} is more than one draw takes (about 2): {} draws", n(beta), draws));
    }
    Ok(c)
}

/// A strip layout for a blank `w` mm across the strip and `l` mm along it (or turned, whichever
/// uses less sheet): the bridge between blanks, the edges, the pitch, the strip's width and how
/// much of it ends up in the parts.
pub fn strip(w: f64, l: f64, t: f64, blank_area: Option<f64>) -> Result<Calc, String> {
    need(finite_pos(w, 5000.0) && finite_pos(l, 5000.0), "the blank's sizes must be over 0 mm")?;
    need(finite_pos(t, 20.0), "the sheet must be over 0 mm thick")?;
    let mut c = Calc::default();
    let bridge = (1.25 * t).max(1.0);
    let edge = (1.5 * t).max(1.5);
    let area = blank_area.filter(|a| a.is_finite() && *a > 0.0).unwrap_or(w * l).min(w * l);
    let layout = |across: f64, along: f64| {
        let pitch = along + bridge;
        let width = across + 2.0 * edge;
        (pitch, width, area / (pitch * width) * 100.0)
    };
    let (a, b) = (layout(w, l), layout(l, w));
    let (turned, (pitch, width, used)) = if b.2 > a.2 + 1e-9 { (true, b) } else { (false, a) };
    c.add("Pitch", pitch, "mm", format!("the blank along the strip {} + bridge {}", n(if turned { w } else { l }), n(bridge)));
    c.add("Strip width", width, "mm", format!("the blank across {} + 2 × edge {}", n(if turned { l } else { w }), n(edge)));
    c.add("Material used", used, "%", format!("blank area {} mm² / (pitch × width)", n(area)));
    c.add("Bridge", bridge, "mm", "1.25 × t, at least 1 mm".to_string());
    c.add("Edge", edge, "mm", "1.5 × t, at least 1.5 mm".to_string());
    if turned {
        c.notes.push("the blank is turned 90° on the strip: it uses less sheet".to_string());
    }
    Ok(c)
}

/// A bolt: its preload and tightening torque (`k` the nut factor: 0.2 dry, 0.15 oiled), or the
/// clamping force a torque gives, and how many bolts hold a load.
pub fn bolt(size: &str, grade: &str, k: f64, torque_nm: Option<f64>, load_kn: Option<f64>) -> Result<Calc, String> {
    let (name, d, a) = BOLTS.iter().find(|b| b.0.eq_ignore_ascii_case(size.trim())).copied().ok_or("the bolt size is M4 to M30")?;
    let (gname, rp) = BOLT_GRADES.iter().find(|g| g.0 == grade.trim()).copied().ok_or("the grade is 8.8, 10.9 or 12.9")?;
    need(k.is_finite() && (0.05..=0.4).contains(&k), "the nut factor is 0.05 to 0.4")?;
    let mut c = Calc::default();
    let preload = 0.7 * rp * a / 1000.0;
    c.add("Preload", preload, "kN", format!("0.7 × Rp {} MPa ({gname}) × As {} mm² ({name})", n(rp), n(a)));
    let t = k * preload * 1000.0 * d / 1000.0;
    c.add("Tightening torque", t, "N·m", format!("K × F × d = {} × {} kN × {} mm", n(k), n(preload), n(d)));
    if let Some(tq) = torque_nm {
        need(finite_pos(tq, 1e5), "the torque must be over 0 N·m")?;
        let f = tq / (k * d / 1000.0) / 1000.0;
        c.add("Force from the torque", f, "kN", format!("T / (K × d) = {} N·m / ({} × {} mm)", n(tq), n(k), n(d)));
        if f > preload / 0.7 * 0.9 {
            c.notes.push(format!("! {} N·m stretches a {name} {gname} past 90 % of its yield", n(tq)));
        }
    }
    if let Some(load) = load_kn {
        need(finite_pos(load, 1e6), "the load must be over 0 kN")?;
        let count = (load / preload).ceil().max(1.0);
        c.add("Bolts needed", count, "", format!("{} kN / {} kN each, rounded up", n(load), n(preload)));
    }
    Ok(c)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_clamping_force_and_cooling_of_an_injection_part() {
        let abs = mold_material("abs").unwrap();
        // 100 cm² at 30 MPa: 300 kN, 30.6 t, × 1.2 = 36.7 t: a 50 t machine.
        let c = injection(100.0, 50.0, 2.0, abs, 1, 0.0, 1.2).unwrap();
        assert!((c.value("Clamping force").unwrap() - 36.71).abs() < 0.05, "{c:?}");
        assert_eq!(c.value("Machine"), Some(50.0));
        assert!((c.value("Shot weight").unwrap() - 52.0).abs() < 1e-6);
        // 2 mm of ABS cools in about 6 to 9 s.
        let t = c.value("Cooling time").unwrap();
        assert!((5.0..10.0).contains(&t), "{t}");
        // Thinner than ABS is moulded: a warning.
        assert!(injection(100.0, 50.0, 0.5, abs, 1, 0.0, 1.2).unwrap().notes.iter().any(|n| n.starts_with('!')));
        assert!(injection(f64::NAN, 50.0, 2.0, abs, 1, 0.0, 1.2).is_err());
        assert!(injection(100.0, 50.0, 2.0, abs, 0, 0.0, 1.2).is_err());
    }

    #[test]
    fn the_locking_force_and_gate_of_a_die_casting() {
        let al = mold_material("adc12").unwrap();
        // 200 cm² + 30 % at 60 MPa = 1560 kN = 159 t, × 1.2 = 191 t: a 250 t machine.
        let c = die_casting(200.0, 150.0, 3.0, al, 1, 30.0, 60.0, 1.2).unwrap();
        assert!((c.value("Locking force").unwrap() - 190.9).abs() < 0.5, "{c:?}");
        assert_eq!(c.value("Machine"), Some(250.0));
        // 3 mm of aluminium fills in about 50 ms.
        let ms = c.value("Fill time").unwrap();
        assert!((30.0..80.0).contains(&ms), "{ms}");
        assert!(c.value("Gate area (each cavity)").unwrap() > 10.0);
    }

    #[test]
    fn stamping_forces_by_hand_numbers() {
        let spcc = sheet_material("spcc").unwrap();
        // A Ø50 blank of 2 mm SPCC: π × 50 × 2 × 270 = 84.8 kN.
        let c = blanking(std::f64::consts::PI * 50.0, 2.0, spcc, 1.25).unwrap();
        assert!((c.value("Cutting force").unwrap() - 84.82).abs() < 0.05, "{c:?}");
        assert!((c.value("Clearance (each side)").unwrap() - 0.12).abs() < 1e-9);
        // V bend 100 long, 2 thick, opening 16: 1.33 × 100 × 4 × 330 / 16 = 10.97 kN.
        let b = bending(100.0, 2.0, spcc, Bend::V, 16.0, 1.0).unwrap();
        assert!((b.value("Bending force").unwrap() - 10.97).abs() < 0.01, "{b:?}");
        // A cup Ø50 × 30: blank √(2500 + 6000) = 92.2; two draws.
        let d = drawing(50.0, 30.0, 1.0, spcc, 1.2).unwrap();
        assert!((d.value("Blank diameter").unwrap() - 92.2).abs() < 0.1);
        assert_eq!(d.value("Draws"), Some(1.0));
        let deep = drawing(50.0, 60.0, 1.0, spcc, 1.2).unwrap();
        assert!(deep.value("Draws").unwrap() >= 2.0, "{deep:?}");
        // Strip: 40 across, 60 along, 1 thick: pitch 61.25, width 43 → turned is better? 60 across: 63 wide × 41.25 pitch.
        let s = strip(40.0, 60.0, 1.0, None).unwrap();
        assert!(s.value("Material used").unwrap() > 85.0, "{s:?}");
    }

    #[test]
    fn a_bolts_preload_and_torque() {
        // M10 10.9: 0.7 × 940 × 58 = 38.2 kN; × 0.2 × 10 mm = 76.3 N·m.
        let c = bolt("M10", "10.9", 0.2, Some(50.0), Some(100.0)).unwrap();
        assert!((c.value("Preload").unwrap() - 38.16).abs() < 0.01, "{c:?}");
        assert!((c.value("Tightening torque").unwrap() - 76.33).abs() < 0.01);
        assert!((c.value("Force from the torque").unwrap() - 25.0).abs() < 1e-9);
        assert_eq!(c.value("Bolts needed"), Some(3.0));
        assert!(bolt("M7", "8.8", 0.2, None, None).is_err());
        assert!(bolt("M10", "4.6", 0.2, None, None).is_err());
    }
}
