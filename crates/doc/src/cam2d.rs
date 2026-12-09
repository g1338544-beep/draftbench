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
        }
    }
}

impl CamOp {
    /// Defaults that suit the kind of operation.
    pub fn new(kind: CamKind) -> CamOp {
        let base = CamOp { kind, ..CamOp::default() };
        match kind {
            CamKind::Profile => CamOp { name: "Profile".into(), ..base },
            CamKind::Pocket => CamOp { name: "Pocket".into(), side: Side::Inside, ..base },
            CamKind::Drill => CamOp { name: "Drill".into(), tool: 2, diameter: 8.0, depth: 10.0, feed: 120.0, rpm: 1200.0, ..base },
            CamKind::Cut => CamOp { name: "Laser cut".into(), tool: 1, diameter: 0.2, depth: 0.0, feed: 2000.0, coolant: false, ..base },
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
        if matches!(self.kind, CamKind::Profile | CamKind::Pocket) && self.step_down <= 0.0 {
            return Err("the step down must be more than 0".into());
        }
        if self.kind == CamKind::Pocket && !(0.05..=1.0).contains(&self.stepover) {
            return Err("the stepover must be between 0.05 and 1 (a share of the diameter)".into());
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
    fn contains(&self, p: Vec2) -> bool {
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
        CamKind::Drill => {
            let pts: Vec<Vec2> = outlines.iter().filter_map(|o| if let Outline::Circle(c, _) = o { Some(*c) } else { None }).collect();
            if pts.is_empty() {
                return Err("drilling takes circles: none is selected".into());
            }
            m.push(Move::Tool { tool: op.tool, rpm: op.rpm, coolant: op.coolant, name: op.name.clone() });
            m.push(Move::Drill { pts: order(pts), z: -op.depth, r: op.retract, peck: op.peck, f: op.feed });
        }
        CamKind::Profile => {
            if outlines.is_empty() {
                return Err("select closed shapes to profile".into());
            }
            m.push(Move::Tool { tool: op.tool, rpm: op.rpm, coolant: op.coolant, name: op.name.clone() });
            for o in &outlines {
                let Some(l) = around(o, op.side, r) else {
                    notes.push("a shape is too small for this tool and was left out".into());
                    continue;
                };
                // Climb milling: outside clockwise, inside counter-clockwise.
                let l = if op.side == Side::Outside { l.reversed() } else { l };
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
    for op in ops.iter().filter(|o| o.enabled) {
        let (moves, n) = op_moves(page, op).map_err(|e| format!("{}: {e}", op.name))?;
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
                        out.push_str(&format!("T{tool:02} M06\n"));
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
                Move::Drill { pts, z, r, peck, f } => {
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
pub fn stats(page: &Draft2d, ops: &[CamOp]) -> (f64, f64, f64) {
    let (mut cut, mut rapid, mut minutes) = (0.0, 0.0, 0.0);
    for op in ops.iter().filter(|o| o.enabled) {
        for (c, pts) in preview(page, op) {
            let len: f64 =
                pts.windows(2).map(|w| ((w[1][0] - w[0][0]).powi(2) + (w[1][1] - w[0][1]).powi(2) + (w[1][2] - w[0][2]).powi(2)).sqrt()).sum();
            if c {
                cut += len;
                minutes += len / op.feed.max(1.0);
            } else {
                rapid += len;
                minutes += len / 5000.0;
            }
        }
    }
    (cut, rapid, minutes)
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
