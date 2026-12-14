//! Machine design sums (owner: "work out beams and the loads pressing down, conveyor rollers,
//! how many kilograms it takes"): a beam's stress, deflection and the load it carries; a
//! conveyor roller's load; a belt or roller conveyor's pull, motor power and torque.
//!
//! Textbook formulas (beam tables, Σ forces); each line says how it was worked out.

use serde::Serialize;

use crate::mold::{Calc, CalcLine};

pub const G: f64 = 9.80665;

/// A material for frames and shafts: Young's modulus (MPa), yield (MPa), density (g/cm³).
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct Metal {
    pub id: &'static str,
    pub name: &'static str,
    pub e: f64,
    pub yield_mpa: f64,
    pub density: f64,
}

pub const METALS: &[Metal] = &[
    Metal { id: "ss400", name: "SS400 steel", e: 205_000.0, yield_mpa: 245.0, density: 7.85 },
    Metal { id: "s45c", name: "S45C steel", e: 205_000.0, yield_mpa: 345.0, density: 7.85 },
    Metal { id: "sus304", name: "SUS304 stainless", e: 193_000.0, yield_mpa: 205.0, density: 7.93 },
    Metal { id: "al6061", name: "A6061-T6 aluminium", e: 69_000.0, yield_mpa: 275.0, density: 2.70 },
    Metal { id: "al6063", name: "A6063-T5 aluminium (profiles)", e: 69_000.0, yield_mpa: 145.0, density: 2.70 },
];

pub fn metal(id: &str) -> Option<&'static Metal> {
    METALS.iter().find(|m| m.id.eq_ignore_ascii_case(id.trim()))
}

/// A beam's cross-section (mm).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Section {
    /// A flat bar or block `b` wide, `h` high (the load along h).
    Rect { b: f64, h: f64 },
    /// A round bar or shaft.
    Round { d: f64 },
    /// A round tube: outside diameter, wall.
    Tube { d: f64, t: f64 },
    /// A box section `b` wide, `h` high, wall `t`.
    Box { b: f64, h: f64, t: f64 },
    /// An I or H beam `h` high, flanges `b` wide and `tf` thick, web `tw`.
    I { h: f64, b: f64, tw: f64, tf: f64 },
}

impl Section {
    /// Second moment of area (mm⁴), the distance to the outermost fibre (mm), area (mm²).
    pub fn props(self) -> Result<(f64, f64, f64), String> {
        let ok = |v: f64| v.is_finite() && v > 0.0 && v < 1e5;
        let pi = std::f64::consts::PI;
        match self {
            Section::Rect { b, h } if ok(b) && ok(h) => Ok((b * h.powi(3) / 12.0, h / 2.0, b * h)),
            Section::Round { d } if ok(d) => Ok((pi * d.powi(4) / 64.0, d / 2.0, pi * d * d / 4.0)),
            Section::Tube { d, t } if ok(d) && ok(t) && 2.0 * t < d => {
                let di = d - 2.0 * t;
                Ok((pi * (d.powi(4) - di.powi(4)) / 64.0, d / 2.0, pi * (d * d - di * di) / 4.0))
            }
            Section::Box { b, h, t } if ok(b) && ok(h) && ok(t) && 2.0 * t < b.min(h) => {
                let (bi, hi) = (b - 2.0 * t, h - 2.0 * t);
                Ok(((b * h.powi(3) - bi * hi.powi(3)) / 12.0, h / 2.0, b * h - bi * hi))
            }
            Section::I { h, b, tw, tf } if ok(h) && ok(b) && ok(tw) && ok(tf) && 2.0 * tf < h && tw < b => {
                let hw = h - 2.0 * tf;
                Ok(((b * h.powi(3) - (b - tw) * hw.powi(3)) / 12.0, h / 2.0, 2.0 * b * tf + hw * tw))
            }
            _ => Err("the section's sizes must be over 0 (walls thinner than half the section)".into()),
        }
    }
}

/// How a beam is held and loaded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Support {
    /// On two supports, the load at the middle.
    SimplePoint,
    /// On two supports, the load spread along it.
    SimpleSpread,
    /// Held at one end (cantilever), the load at the free end.
    CantileverPoint,
    /// Held at one end, the load spread along it.
    CantileverSpread,
    /// Held fast at both ends, the load at the middle.
    FixedPoint,
    /// Held fast at both ends, the load spread.
    FixedSpread,
}

impl Support {
    /// (bending moment / (W L), deflection / (W L³ / E I)) for a total load W.
    fn factors(self) -> (f64, f64, &'static str, &'static str) {
        match self {
            Support::SimplePoint => (1.0 / 4.0, 1.0 / 48.0, "W L / 4", "W L³ / 48 E I"),
            Support::SimpleSpread => (1.0 / 8.0, 5.0 / 384.0, "W L / 8", "5 W L³ / 384 E I"),
            Support::CantileverPoint => (1.0, 1.0 / 3.0, "W L", "W L³ / 3 E I"),
            Support::CantileverSpread => (1.0 / 2.0, 1.0 / 8.0, "W L / 2", "W L³ / 8 E I"),
            Support::FixedPoint => (1.0 / 8.0, 1.0 / 192.0, "W L / 8", "W L³ / 192 E I"),
            Support::FixedSpread => (1.0 / 12.0, 1.0 / 384.0, "W L / 12", "W L³ / 384 E I"),
        }
    }
}

fn n(v: f64) -> String {
    let r = if v == 0.0 || !v.is_finite() {
        v
    } else {
        let mag = v.abs().log10().floor() as i32;
        let f = 10f64.powi(3 - mag);
        (v * f).round() / f
    };
    if (r - r.round()).abs() < 1e-9 { format!("{}", r.round() as i64) } else { format!("{r}") }
}

fn add(c: &mut Calc, label: &str, value: f64, unit: &str, how: String) {
    let v = if value.is_finite() && value != 0.0 {
        let mag = value.abs().log10().floor() as i32;
        let f = 10f64.powi(3 - mag);
        (value * f).round() / f
    } else {
        value
    };
    c.lines.push(CalcLine { label: label.into(), value: v, unit: unit.into(), how });
}

/// A beam `span` mm long carrying `load_kg` (plus its own weight when `own_weight`): the
/// stress, the safety on yield, the deflection, and the most it carries with a safety factor
/// `safety` on yield and a deflection of at most span / `limit`.
pub fn beam(
    section: Section,
    m: &Metal,
    span: f64,
    support: Support,
    load_kg: f64,
    own_weight: bool,
    safety: f64,
    limit: f64,
) -> Result<Calc, String> {
    let (i, c_out, area) = section.props()?;
    if !(span.is_finite() && span > 0.0 && span <= 1e5) {
        return Err("the span must be over 0 mm".into());
    }
    if !(load_kg.is_finite() && (0.0..=1e7).contains(&load_kg)) {
        return Err("the load must be 0 kg or more".into());
    }
    if !(safety.is_finite() && (1.0..=10.0).contains(&safety)) || !(limit.is_finite() && (50.0..=10_000.0).contains(&limit)) {
        return Err("the safety factor is 1 to 10, the deflection limit span/50 to span/10000".into());
    }
    let (km, kd, fm, fd) = support.factors();
    let mut c = Calc::default();
    add(&mut c, "Second moment of area I", i, "mm⁴", "of the section about its bending axis".into());
    let z = i / c_out;
    add(&mut c, "Section modulus Z", z, "mm³", format!("I / c = {} / {}", n(i), n(c_out)));
    let self_kg = area * span * m.density / 1e6;
    add(&mut c, "Beam's own weight", self_kg, "kg", format!("{} mm² × {} mm × {} g/cm³", n(area), n(span), n(m.density)));
    let w = load_kg * G;
    // The beam's own weight is spread: as a spread load of the same support.
    let spread = match support {
        Support::SimplePoint | Support::SimpleSpread => Support::SimpleSpread,
        Support::CantileverPoint | Support::CantileverSpread => Support::CantileverSpread,
        Support::FixedPoint | Support::FixedSpread => Support::FixedSpread,
    };
    let (ks, kds, ..) = spread.factors();
    let own = if own_weight { self_kg * G } else { 0.0 };
    let moment = km * w * span + ks * own * span;
    add(
        &mut c,
        "Bending moment",
        moment / 1000.0,
        "N·m",
        format!("{fm} with W = {} N, L = {} mm{}", n(w), n(span), if own_weight { " (+ its own weight)" } else { "" }),
    );
    let stress = moment / z;
    add(&mut c, "Bending stress", stress, "MPa", format!("M / Z = {} N·mm / {} mm³", n(moment), n(z)));
    let sf = if stress > 0.0 { m.yield_mpa / stress } else { f64::INFINITY };
    add(&mut c, "Safety on yield", sf.min(9999.0), "", format!("yield {} MPa / {} MPa", n(m.yield_mpa), n(stress)));
    let defl = (kd * w + kds * own) * span.powi(3) / (m.e * i);
    add(&mut c, "Deflection", defl, "mm", format!("{fd} = … with E {} MPa", n(m.e)));
    add(&mut c, "Deflection / span", if defl > 0.0 { span / defl } else { 0.0 }, "L/…", format!("L / δ; allowed L/{}", n(limit)));
    // The most it carries: stress to yield / safety and deflection to span / limit.
    let by_stress = ((m.yield_mpa / safety) * z - ks * own * span) / (km * span) / G;
    let by_defl = ((span / limit) * m.e * i / span.powi(3) - kds * own) / kd / G;
    let most = by_stress.min(by_defl).max(0.0);
    add(
        &mut c,
        "Load it carries",
        most,
        "kg",
        format!(
            "the smaller of {} kg (stress, safety {}) and {} kg (deflection L/{})",
            n(by_stress.max(0.0)),
            n(safety),
            n(by_defl.max(0.0)),
            n(limit)
        ),
    );
    if load_kg > most + 1e-9 {
        c.notes.push(format!("! {} kg is more than it carries ({} kg): a deeper section, a shorter span or more supports", n(load_kg), n(most)));
    }
    if by_defl < by_stress {
        c.notes.push("stiffness, not strength, limits it: a deeper section helps most (I grows as h³)".into());
    }
    Ok(c)
}

/// Deep-groove ball bearings: name, bore (mm), dynamic and static load rating (kN).
pub const BEARINGS: &[(&str, f64, f64, f64)] = &[
    ("6000", 10.0, 4.55, 1.96),
    ("6001", 12.0, 5.10, 2.39),
    ("6201", 12.0, 6.80, 3.05),
    ("6202", 15.0, 7.65, 3.75),
    ("6203", 17.0, 9.55, 4.80),
    ("6204", 20.0, 12.8, 6.65),
    ("6205", 25.0, 14.0, 7.85),
    ("6206", 30.0, 19.5, 11.3),
    ("6207", 35.0, 25.7, 15.3),
];

/// A conveyor roller: a tube `d`×`t` mm, `length` between its bearings, carrying goods `width`
/// mm wide across it (≤ length); its bearings; the rollers `pitch` apart, goods `item_len` long
/// weighing `item_kg`. What one roller carries and the most an item may weigh.
#[allow(clippy::too_many_arguments)]
pub fn roller(d: f64, t: f64, length: f64, m: &Metal, bearing: &str, pitch: f64, item_len: f64, item_kg: f64, rpm: f64) -> Result<Calc, String> {
    let (_, bore, cdyn, cstat) = BEARINGS.iter().find(|b| b.0 == bearing.trim()).copied().ok_or("the bearing is 6000 to 6207 (see the list)")?;
    if !(pitch.is_finite() && pitch > 0.0 && pitch < 5000.0) || !(item_len.is_finite() && item_len > 0.0 && item_len < 1e5) {
        return Err("the roller pitch and the item's length must be over 0 mm".into());
    }
    if !(item_kg.is_finite() && (0.0..=1e6).contains(&item_kg)) || !(rpm.is_finite() && (0.0..=5000.0).contains(&rpm)) {
        return Err("the item's weight must be 0 kg or more and the speed 0 to 5000 rpm".into());
    }
    let mut c = Calc::default();
    // The tube as a beam on its two bearings, the goods spread over it.
    let b = beam(Section::Tube { d, t }, m, length, Support::SimpleSpread, 0.0, true, 2.0, 1000.0)?;
    let tube_kg = b.value("Load it carries").unwrap_or(0.0);
    add(&mut c, "Roller (tube) carries", tube_kg, "kg", format!("Ø{}×{} tube over {} mm, safety 2, sag L/1000", n(d), n(t), n(length)));
    // Two bearings, static safety 2; dynamic for 20000 h at the speed.
    let static_kg = 2.0 * cstat * 1000.0 / 2.0 / G;
    add(&mut c, "Bearings carry (static)", static_kg, "kg", format!("2 × C0 {} kN / safety 2 ({bearing}, bore {} mm)", n(cstat), n(bore)));
    let dyn_kg = if rpm > 0.0 {
        // L10 (h) = (C/P)³ × 10⁶ / (60 n) = 20000 → P = C / (20000 × 60 n / 10⁶)^(1/3).
        let p = cdyn * 1000.0 / (20_000.0 * 60.0 * rpm / 1e6).cbrt();
        let kg = 2.0 * p / G;
        add(&mut c, "Bearings carry (20000 h)", kg, "kg", format!("2 × C {} kN / (20000 h × 60 × {} rpm / 10⁶)^⅓", n(cdyn), n(rpm)));
        kg
    } else {
        f64::INFINITY
    };
    let per_roller = tube_kg.min(static_kg).min(dyn_kg);
    add(&mut c, "One roller carries", per_roller, "kg", "the least of the tube and the bearings".into());
    let under = (item_len / pitch).floor().max(1.0);
    add(&mut c, "Rollers under an item", under, "", format!("{} mm / pitch {} mm", n(item_len), n(pitch)));
    // Goods are rarely flat: count on two thirds of the rollers under them taking the load.
    let most = per_roller * (under * 2.0 / 3.0).max(1.0);
    add(&mut c, "Heaviest item", most, "kg", format!("{} kg × ⅔ of {} rollers (goods are not flat)", n(per_roller), n(under)));
    if item_kg > 0.0 {
        let load = item_kg / (under * 2.0 / 3.0).max(1.0);
        add(&mut c, "Load on a roller", load, "kg", format!("{} kg / ⅔ of {} rollers", n(item_kg), n(under)));
        if load > per_roller {
            c.notes.push(format!("! {} kg on a roller is more than it carries ({} kg)", n(load), n(per_roller)));
        }
    }
    if under < 3.0 {
        c.notes.push(format!("! an item should rest on 3 rollers at least: a pitch of {} mm or less", n(item_len / 3.0)));
    }
    Ok(c)
}

/// A conveyor: `load_kg` on it (goods and the belt or chain), moving `speed` m/min up `incline`
/// degrees with friction `mu` (a belt sliding on a bed 0.3 to 0.5, on rollers 0.03 to 0.05),
/// driven by a pulley or sprocket `pulley` mm across with efficiency `eff`; a motor of `motor_rpm`.
pub fn conveyor(load_kg: f64, speed: f64, incline: f64, mu: f64, pulley: f64, eff: f64, motor_rpm: f64, safety: f64) -> Result<Calc, String> {
    let fin = |v: f64, lo: f64, hi: f64| v.is_finite() && v >= lo && v <= hi;
    if !fin(load_kg, 0.0, 1e6) || !fin(speed, 0.0, 1000.0) || !fin(incline, -45.0, 45.0) || !fin(mu, 0.0, 1.0) {
        return Err("the load (kg), the speed (m/min), the incline (±45°) and the friction (0 to 1) must be numbers".into());
    }
    if !fin(pulley, 10.0, 5000.0) || !fin(eff, 0.3, 1.0) || !fin(motor_rpm, 100.0, 10_000.0) || !fin(safety, 1.0, 5.0) {
        return Err("the pulley 10 to 5000 mm, efficiency 0.3 to 1, motor 100 to 10000 rpm, safety 1 to 5".into());
    }
    let mut c = Calc::default();
    let a = incline.to_radians();
    let f = load_kg * G * (mu * a.cos() + a.sin());
    add(
        &mut c,
        "Pull on the belt",
        f,
        "N",
        format!("m g (μ cos θ + sin θ) = {} kg × 9.81 × ({} × cos {}° + sin {}°)", n(load_kg), n(mu), n(incline), n(incline)),
    );
    let v = speed / 60.0;
    let p = f * v / eff * safety;
    add(&mut c, "Motor power", p / 1000.0, "kW", format!("F × v / η × safety = {} N × {} m/s / {} × {}", n(f), n(v), n(eff), n(safety)));
    let motors = [0.1, 0.2, 0.4, 0.75, 1.5, 2.2, 3.7, 5.5, 7.5, 11.0, 15.0, 18.5, 22.0, 30.0];
    if let Some(mk) = motors.iter().find(|k| **k * 1000.0 >= p) {
        add(&mut c, "Motor", *mk, "kW", "the next standard motor".into());
    }
    let torque = f * pulley / 2.0 / 1000.0 * safety;
    add(&mut c, "Torque at the pulley", torque, "N·m", format!("F × D/2 × safety = {} N × {} mm / 2", n(f), n(pulley)));
    let rpm = v * 60.0 / (std::f64::consts::PI * pulley / 1000.0);
    add(&mut c, "Pulley speed", rpm, "rpm", format!("v / (π D) = {} m/min / (π × {} mm)", n(speed), n(pulley)));
    if rpm > 0.0 {
        add(&mut c, "Gear ratio", motor_rpm / rpm, ": 1", format!("motor {} rpm / {} rpm", n(motor_rpm), n(rpm)));
    }
    if incline.abs() > 20.0 {
        c.notes.push("! over 20° goods slide back on a plain belt: cleats or a rough top belt".into());
    }
    Ok(c)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_beam_by_the_book() {
        let st = metal("ss400").unwrap();
        // A 50 × 100 rectangle (I = 4.1667e6), 1 m between supports, 1000 kg in the middle:
        // M = 9806.65 × 1000 / 4 = 2.45e6 N·mm; σ = M / (I / 50) = 29.4 MPa; δ = W L³/48EI = 0.239 mm.
        let c = beam(Section::Rect { b: 50.0, h: 100.0 }, st, 1000.0, Support::SimplePoint, 1000.0, false, 2.0, 500.0).unwrap();
        assert!((c.value("Bending stress").unwrap() - 29.42).abs() < 0.05, "{c:?}");
        assert!((c.value("Deflection").unwrap() - 0.2392).abs() < 0.001, "{c:?}");
        // It carries stress-wise 245/2 / 29.42 × 1000 = 4164 kg, deflection-wise 2 / 0.2392 × 1000 = 8361 kg.
        assert!((c.value("Load it carries").unwrap() - 4164.0).abs() < 5.0, "{c:?}");
        // A cantilever sags 16 times as much as the same beam on two supports.
        let k = beam(Section::Rect { b: 50.0, h: 100.0 }, st, 1000.0, Support::CantileverPoint, 1000.0, false, 2.0, 500.0).unwrap();
        assert!((k.value("Deflection").unwrap() / c.value("Deflection").unwrap() - 16.0).abs() < 0.01);
        // Hollow sections and their checks.
        assert!(Section::Tube { d: 50.0, t: 30.0 }.props().is_err());
        assert!(Section::I { h: 200.0, b: 100.0, tw: 5.5, tf: 8.0 }.props().unwrap().0 > 1.7e7);
    }

    #[test]
    fn a_roller_and_a_conveyor() {
        let st = metal("ss400").unwrap();
        let r = roller(50.0, 2.3, 500.0, st, "6204", 100.0, 600.0, 120.0, 60.0).unwrap();
        assert!(r.value("One roller carries").unwrap() > 50.0, "{r:?}");
        assert_eq!(r.value("Rollers under an item"), Some(6.0));
        assert!(roller(50.0, 2.3, 500.0, st, "9999", 100.0, 600.0, 1.0, 1.0).is_err());
        // 500 kg on rollers (μ 0.05), 20 m/min, flat: 245 N; × 0.333 m/s / 0.8 × 1.5 = 153 W.
        let c = conveyor(500.0, 20.0, 0.0, 0.05, 100.0, 0.8, 1450.0, 1.5).unwrap();
        assert!((c.value("Pull on the belt").unwrap() - 245.2).abs() < 0.5, "{c:?}");
        assert!((c.value("Motor power").unwrap() - 0.1532).abs() < 0.002, "{c:?}");
        assert_eq!(c.value("Motor"), Some(0.2));
        assert!(conveyor(f64::NAN, 1.0, 0.0, 0.1, 100.0, 0.8, 1450.0, 1.5).is_err());
    }
}
