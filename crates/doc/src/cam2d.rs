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
            // Depth of cut a side, finish allowance, surface speed (m/min), feeds (mm/rev).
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
        CamKind::Drill => {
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
}

impl Material {
    pub const ALL: [Material; 5] = [Material::Aluminium, Material::Steel, Material::Stainless, Material::Plastic, Material::Wood];

    pub fn label(self) -> &'static str {
        match self {
            Material::Aluminium => "Aluminium",
            Material::Steel => "Mild steel",
            Material::Stainless => "Stainless steel",
            Material::Plastic => "Plastic",
            Material::Wood => "Wood / MDF",
        }
    }

    fn metal(self) -> bool {
        matches!(self, Material::Aluminium | Material::Steel | Material::Stainless)
    }
}

/// Drill sizes a shop has (mm): a circle this size (within 0.05) is drilled, not milled.
const DRILLS: [f64; 22] = [2.0, 2.5, 3.0, 3.3, 3.5, 4.0, 4.2, 4.5, 5.0, 5.5, 6.0, 6.5, 6.8, 7.0, 8.0, 8.5, 9.0, 10.0, 10.2, 10.5, 11.0, 12.0];
/// End mills to choose from, largest first.
const END_MILLS: [f64; 8] = [12.0, 10.0, 8.0, 6.0, 5.0, 4.0, 3.0, 2.0];

fn r1(v: f64) -> f64 {
    (v * 10.0).round() / 10.0
}

/// A whole program from the page in one go: every closed shape on a layer that is shown (but not
/// the DIM, TEXT, CENTER or HIDDEN layers) is a part or a hole of one. For a mill, round holes of
/// a drill size are drilled (one tool per size) and everything else is milled round with the
/// largest end mill that fits the smallest hole, holes inside, parts outside; for a laser or
/// plasma, all of it is cut, holes first. Speeds and feeds come from the material and thickness.
/// Returns the operations and a line for each, to show the person what was decided.
pub fn auto(page: &Draft2d, machine: Machine, material: Material, thickness: f64) -> Result<(Vec<CamOp>, Vec<String>), String> {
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
                    Material::Plastic => 2500.0,
                    Material::Wood => 1800.0,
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
                Material::Plastic => (200.0, 0.008, 1.0, 2.0),
                Material::Wood => (300.0, 0.01, 1.0, 2.0),
            };
            // Drill: cutting speed (m/min) and feed per turn per mm of diameter, HSS-Co drill.
            let (vd, fd) = match material {
                Material::Aluminium => (60.0, 0.025),
                Material::Steel => (25.0, 0.015),
                Material::Stainless => (12.0, 0.012),
                Material::Plastic => (40.0, 0.02),
                Material::Wood => (50.0, 0.03),
            };
            let rpm = |v: f64, d: f64| (v * 1000.0 / (std::f64::consts::PI * d)).round().clamp(100.0, 18_000.0);
            // Each operation with what to tell the person about it; tools are numbered at the end,
            // in the order they are used.
            let mut mill: Option<(CamOp, String)> = None;
            let (mill_outlines, _) = outlines(page, &mill_ids);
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
                let op = CamOp {
                    name: format!("Profile D{} end mill", trim(d)),
                    ids: mill_ids,
                    diameter: d,
                    depth: r1(thickness + 0.5),
                    step_down: r1((ap * d).min(thickness + 0.5)).max(0.1),
                    rpm: n,
                    feed,
                    plunge: (feed / 3.0).round(),
                    coolant: metal,
                    ..CamOp::new(CamKind::Profile)
                };
                let line = format!(
                    "end mill Ø{}: {} shape(s) milled, holes inside then parts outside, S{n} F{feed}, {} mm a pass",
                    trim(d),
                    mill_outlines.len(),
                    trim(op.step_down)
                );
                mill = Some((op, line));
            }
            let mut drill_ops = Vec::new();
            for (d, hole_ids) in drills {
                let depth = r1(thickness + 0.3 * d + 0.5);
                let n = rpm(vd, d);
                let feed = (n * fd * d).round().clamp(10.0, 5_000.0);
                let peck = if depth > 3.0 * d { r1(d) } else { 0.0 };
                let line = format!(
                    "drill Ø{}: {} hole(s), through {depth} mm, S{n} F{feed}{}",
                    trim(d),
                    hole_ids.len(),
                    if peck > 0.0 { format!(", peck {peck}") } else { String::new() }
                );
                drill_ops.push((
                    CamOp {
                        name: format!("Drill Ø{}", trim(d)),
                        ids: hole_ids,
                        diameter: d,
                        depth,
                        rpm: n,
                        feed,
                        peck,
                        coolant: metal,
                        ..CamOp::new(CamKind::Drill)
                    },
                    line,
                ));
            }
            // Holes are drilled before the part is milled free.
            drill_ops.extend(mill);
            let mut ops = Vec::new();
            for (k, (mut op, line)) in drill_ops.into_iter().enumerate() {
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
        Material::Plastic => (200.0, 2.0, 0.2, 0.1),
        Material::Wood => (150.0, 2.0, 0.3, 0.15),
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
    let start = ends.iter().copied().filter(|q| lone(*q)).max_by(|a, b| a.x.total_cmp(&b.x)).ok_or("the profile is closed: draw only the outline to turn, not a closed shape")?;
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
    out.push_str(&format!("%\nO{:04} ({})\n(MADE BY DRAFTNEW - CHECK BEFORE CUTTING)\n(LATHE: X IS DIAMETER, Z0 AT PAGE X0)\nG21 G18 G40 G99\nG28 U0. W0.\n", program.min(9999), title));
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
        out.push_str(&format!("({} - T{tool:02}{tool:02})\n", op.name.to_uppercase().chars().filter(|c| c.is_ascii() && *c != '(' && *c != ')').collect::<String>()));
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
