//! Machine design sums (owner: "work out beams and the loads pressing down, conveyor rollers,
//! how many kilograms it takes"): `calc.machine` for a beam, a conveyor roller, a conveyor's
//! drive. The formulas are in `solidcraft_doc::mech_calc`.

use serde_json::{Value, json};
use solidcraft_doc::mech_calc::{self as mc, Section, Support};

use super::CommandSpec;
use crate::params::{bad, bool_, str_};
use crate::{Result, Session};

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new("calc.machine", "Beam Load", calc).at("MOLD", "MACHINE").icon("mold_beam").noundo().params(
        "kind: beam | roller | conveyor, and its numbers: \
         beam: section (rect: b, h | round: d | tube: d, t | box: b, h, t | i: h, b, tw, tf; mm), material? (ss400, s45c, sus304, al6061, al6063), span (mm), support? (simple_point | simple_spread | cantilever_point | cantilever_spread | fixed_point | fixed_spread), load? (kg), own_weight? (true), safety? (2), limit? (500: deflection at most span/500); \
         roller: d, t (the tube, mm), length (between bearings), material?, bearing? (6204), pitch (mm between rollers), item_length (mm), item_kg?, rpm?; \
         conveyor: load (kg on it), speed (m/min), incline? (°), mu? (0.05 on rollers, 0.3–0.5 a belt on a bed), pulley (mm), efficiency? (0.8), motor_rpm? (1450), safety? (1.5) \
         → lines [{label, value, unit, how}], notes",
    ),
];

fn opt(p: &Value, k: &str, cmd: &str) -> Result<Option<f64>> {
    match p.get(k) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v.as_f64().filter(|x| x.is_finite() && x.abs() < 1e9).map(Some).ok_or_else(|| bad(cmd, format!("`{k}` must be a number"))),
    }
}

fn need(p: &Value, k: &str, cmd: &str) -> Result<f64> {
    opt(p, k, cmd)?.ok_or_else(|| bad(cmd, format!("`{k}` must be a number")))
}

fn metal(p: &Value, cmd: &str) -> Result<&'static mc::Metal> {
    let id = str_(p, "material").unwrap_or("ss400");
    mc::metal(id).ok_or_else(|| bad(cmd, format!("unknown material `{id}` (ss400, s45c, sus304, al6061, al6063)")))
}

fn calc(_s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "calc.machine";
    let kind = str_(p, "kind").unwrap_or("");
    let r = match kind {
        "beam" => {
            let section = match str_(p, "section").unwrap_or("rect") {
                "rect" => Section::Rect { b: need(p, "b", cmd)?, h: need(p, "h", cmd)? },
                "round" => Section::Round { d: need(p, "d", cmd)? },
                "tube" => Section::Tube { d: need(p, "d", cmd)?, t: need(p, "t", cmd)? },
                "box" => Section::Box { b: need(p, "b", cmd)?, h: need(p, "h", cmd)?, t: need(p, "t", cmd)? },
                "i" | "h" => Section::I { h: need(p, "h", cmd)?, b: need(p, "b", cmd)?, tw: need(p, "tw", cmd)?, tf: need(p, "tf", cmd)? },
                _ => return Err(bad(cmd, "`section` is rect, round, tube, box or i")),
            };
            let support = match str_(p, "support").unwrap_or("simple_point") {
                "simple_point" => Support::SimplePoint,
                "simple_spread" => Support::SimpleSpread,
                "cantilever_point" => Support::CantileverPoint,
                "cantilever_spread" => Support::CantileverSpread,
                "fixed_point" => Support::FixedPoint,
                "fixed_spread" => Support::FixedSpread,
                _ => {
                    return Err(bad(
                        cmd,
                        "`support` is simple_point, simple_spread, cantilever_point, cantilever_spread, fixed_point or fixed_spread",
                    ));
                }
            };
            mc::beam(
                section,
                metal(p, cmd)?,
                need(p, "span", cmd)?,
                support,
                opt(p, "load", cmd)?.unwrap_or(0.0),
                bool_(p, "own_weight").unwrap_or(true),
                opt(p, "safety", cmd)?.unwrap_or(2.0),
                opt(p, "limit", cmd)?.unwrap_or(500.0),
            )
        }
        "roller" => mc::roller(
            need(p, "d", cmd)?,
            need(p, "t", cmd)?,
            need(p, "length", cmd)?,
            metal(p, cmd)?,
            str_(p, "bearing").unwrap_or("6204"),
            need(p, "pitch", cmd)?,
            need(p, "item_length", cmd)?,
            opt(p, "item_kg", cmd)?.unwrap_or(0.0),
            opt(p, "rpm", cmd)?.unwrap_or(0.0),
        ),
        "conveyor" => mc::conveyor(
            need(p, "load", cmd)?,
            need(p, "speed", cmd)?,
            opt(p, "incline", cmd)?.unwrap_or(0.0),
            opt(p, "mu", cmd)?.unwrap_or(0.05),
            need(p, "pulley", cmd)?,
            opt(p, "efficiency", cmd)?.unwrap_or(0.8),
            opt(p, "motor_rpm", cmd)?.unwrap_or(1450.0),
            opt(p, "safety", cmd)?.unwrap_or(1.5),
        ),
        _ => return Err(bad(cmd, "`kind` is beam, roller or conveyor")),
    };
    let c = r.map_err(|e| bad(cmd, e))?;
    Ok(json!({"kind": kind, "lines": c.lines, "notes": c.notes}))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use crate::Session;

    #[test]
    fn a_beam_a_roller_and_a_conveyor_worked_out() {
        let mut s = Session::default();
        let r = s
            .execute(
                "calc.machine",
                &json!({"kind": "beam", "section": "box", "b": 50, "h": 50, "t": 2.3, "span": 1000, "load": 50, "support": "simple_spread"}),
            )
            .unwrap();
        let carries = r["lines"].as_array().unwrap().iter().find(|l| l["label"] == "Load it carries").unwrap()["value"].as_f64().unwrap();
        assert!(carries > 100.0 && carries < 2000.0, "{r}");
        assert!(
            s.execute("calc.machine", &json!({"kind": "roller", "d": 50, "t": 2.3, "length": 500, "pitch": 100, "item_length": 600, "item_kg": 80}))
                .is_ok()
        );
        assert!(s.execute("calc.machine", &json!({"kind": "conveyor", "load": 300, "speed": 15, "pulley": 120})).is_ok());
        for bad in [
            json!({"kind": "beam", "section": "rect", "b": -1, "h": 5, "span": 100}),
            json!({"kind": "beam", "section": "rect", "b": 10, "h": 5, "span": 100, "load": "lots"}),
            json!({"kind": "beam", "section": "star", "span": 100}),
            json!({"kind": "roller", "d": 50, "t": 2, "length": 500, "pitch": 0, "item_length": 600}),
            json!({"kind": "nope"}),
        ] {
            assert!(s.execute("calc.machine", &bad).is_err(), "{bad}");
        }
    }
}
