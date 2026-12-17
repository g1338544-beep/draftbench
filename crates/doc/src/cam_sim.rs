//! Simulation of a CAM program on the 2D page: the program's own G-code read back as moves in
//! time (so what is shown is what the machine is sent), the stock cut by the tool as it goes (a
//! height map seen from above for a mill, laser or plasma; the bar's radius along its length for
//! a lathe), and warnings for a cut into the part or a rapid move into material.
//!
//! Page coordinates throughout: a mill's X, Y, Z; a lathe's Z along the page's X and its radius
//! (half the program's X) along the page's Y.

use solidcraft_geom::Vec2;

use crate::cam_tools::{CamMachine, CamTool, ToolType};

/// What kind of machine reads the program.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SimKind {
    Mill,
    /// Laser or plasma: it cuts only with the beam on.
    Beam,
    Lathe,
}

/// One straight move of the program.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Seg {
    pub a: [f64; 3],
    pub b: [f64; 3],
    pub rapid: bool,
    /// The program line (from 0) the move belongs to.
    pub line: usize,
    pub tool: u32,
    pub rpm: f64,
    /// mm/min
    pub feed: f64,
    /// When it starts and ends (minutes from the program's start).
    pub t0: f64,
    pub t1: f64,
}

/// A program read back as moves.
#[derive(Clone, Debug, Default)]
pub struct Sim {
    pub segs: Vec<Seg>,
    pub lines: Vec<String>,
    pub minutes: f64,
    /// Lines the reader did not understand (number, text).
    pub unread: Vec<(usize, String)>,
    /// Never certify a partial program.
    pub truncated: bool,
}

/// Most moves read from one program.
const MAX_SEGS: usize = if cfg!(target_arch = "wasm32") { 600_000 } else { 2_000_000 };

/// The words of a line: letter and number, comments left out.
fn words(line: &str) -> Vec<(char, f64)> {
    let mut out = Vec::new();
    let mut depth = 0;
    let mut clean = String::new();
    for c in line.chars() {
        match c {
            '(' => depth += 1,
            ')' => depth = (depth - 1).max(0),
            _ if depth == 0 => clean.push(c),
            _ => {}
        }
    }
    let cs: Vec<char> = clean.chars().filter(|c| !c.is_whitespace()).collect();
    let mut i = 0;
    while i < cs.len() {
        let c = cs[i].to_ascii_uppercase();
        if c.is_ascii_alphabetic() {
            let mut j = i + 1;
            while j < cs.len() && (cs[j].is_ascii_digit() || cs[j] == '.' || cs[j] == '-' || cs[j] == '+') {
                j += 1;
            }
            let s: String = cs[i + 1..j].iter().collect();
            if let Ok(v) = s.parse::<f64>() {
                out.push((c, v));
            }
            i = j;
        } else {
            i += 1;
        }
    }
    out
}

fn get(w: &[(char, f64)], k: char) -> Option<f64> {
    w.iter().find(|(c, _)| *c == k).map(|(_, v)| *v)
}

fn has_g(w: &[(char, f64)], g: f64) -> bool {
    w.iter().any(|(c, v)| *c == 'G' && (v - g).abs() < 1e-9)
}

fn dist(a: [f64; 3], b: [f64; 3]) -> f64 {
    ((b[0] - a[0]).powi(2) + (b[1] - a[1]).powi(2) + (b[2] - a[2]).powi(2)).sqrt()
}

/// Builds the moves, timing each by its feed (a rapid by the machine's rapid rate).
struct Builder<'a> {
    sim: Sim,
    machine: &'a CamMachine,
    pos: [f64; 3],
    tool: u32,
    rpm: f64,
    t: f64,
}

impl Builder<'_> {
    fn go(&mut self, to: [f64; 3], rapid: bool, feed: f64, line: usize) {
        if self.sim.segs.len() >= MAX_SEGS || !to.iter().all(|v| v.is_finite()) {
            self.sim.truncated = true;
            return;
        }
        let len = dist(self.pos, to);
        if len < 1e-9 {
            return;
        }
        let f = if rapid { self.machine.rapid.max(1.0) } else { feed.clamp(1.0, self.machine.max_feed.max(1.0)) };
        let t1 = self.t + len / f;
        self.sim.segs.push(Seg { a: self.pos, b: to, rapid, line, tool: self.tool, rpm: self.rpm, feed: f, t0: self.t, t1 });
        self.t = t1;
        self.pos = to;
    }

    fn wait(&mut self, minutes: f64) {
        self.t += minutes.max(0.0);
    }

    /// An arc in the page's XY plane from the position to `to` round `c`, as short moves.
    fn arc(&mut self, to: [f64; 3], c: Vec2, cw: bool, feed: f64, line: usize) {
        let a = Vec2::new(self.pos[0], self.pos[1]);
        let b = Vec2::new(to[0], to[1]);
        let r = c.dist(a);
        let (t0, t1) = ((a - c).angle(), (b - c).angle());
        let tau = std::f64::consts::TAU;
        let mut sweep = if cw { (t0 - t1).rem_euclid(tau) } else { (t1 - t0).rem_euclid(tau) };
        if sweep < 1e-9 {
            sweep = tau;
        }
        let n = ((sweep * r / 0.5).ceil() as usize).clamp(4, 720);
        let z0 = self.pos[2];
        for k in 1..=n {
            let f = k as f64 / n as f64;
            let ang = if cw { t0 - sweep * f } else { t0 + sweep * f };
            let p = c + Vec2::from_angle(ang) * r;
            let q = if k == n { to } else { [p.x, p.y, z0 + (to[2] - z0) * f] };
            self.go(q, false, feed, line);
        }
    }
}

/// The centre of an arc from `a` to `b` of radius `r` (the short way), clockwise or not.
fn arc_centre(a: Vec2, b: Vec2, r: f64, cw: bool) -> Option<Vec2> {
    let m = a.lerp(b, 0.5);
    let half = a.dist(b) / 2.0;
    if half < 1e-12 || r.abs() < half - 1e-6 {
        return None;
    }
    let h = (r * r - half * half).max(0.0).sqrt();
    let n = (b - a).normalized()?.perp();
    // Clockwise the short way: the centre is on the right of a → b.
    let c = if cw == (r > 0.0) { m - n * h } else { m + n * h };
    Some(c)
}

/// Reads a program the 2D page made (Fanuc style) back as moves.
pub fn read(code: &str, kind: SimKind, machine: &CamMachine) -> Sim {
    let limit = if kind == SimKind::Lathe { 200_000 } else { MAX_SEGS };
    let mut input = code.lines();
    let lines: Vec<String> = input.by_ref().take(limit).map(str::to_string).collect();
    let truncated = input.next().is_some();
    let mut b = Builder { sim: Sim { lines, truncated, ..Sim::default() }, machine, pos: [0.0, 0.0, 50.0], tool: 0, rpm: 0.0, t: 0.0 };
    if !truncated {
        match kind {
            SimKind::Lathe => {
                let parsed: Vec<_> = b.sim.lines.iter().map(|l| words(l)).collect();
                read_lathe(&mut b, &parsed);
            }
            _ => read_mill(&mut b, kind == SimKind::Beam),
        }
    }
    b.sim.minutes = b.t;
    b.sim
}

fn read_mill(b: &mut Builder, beam_machine: bool) {
    let mut motion = 0;
    let mut feed = 100.0;
    let mut cycle: Option<(f64, f64, f64, f64, bool)> = None; // z, r, q, f, tapping
    let mut beam = false;
    let mut incremental = false;
    for n in 0..b.sim.lines.len() {
        if b.sim.truncated {
            break;
        }
        let w = &words(&b.sim.lines[n]);
        if w.is_empty() {
            continue;
        }
        if has_g(w, 90.0) {
            incremental = false;
        }
        if has_g(w, 91.0) {
            incremental = true;
        }
        if let Some(t) = get(w, 'T') {
            b.tool = t as u32;
        }
        if let Some(s) = get(w, 'S') {
            b.rpm = s;
        }
        if let Some(f) = get(w, 'F') {
            feed = f;
        }
        for (c, v) in w {
            if *c == 'M' {
                match *v as i64 {
                    3 if beam_machine => beam = true,
                    5 if beam_machine => beam = false,
                    _ => {}
                }
            }
        }
        if has_g(w, 4.0) {
            b.wait(get(w, 'P').unwrap_or(0.0) / 1000.0 / 60.0);
            continue;
        }
        if has_g(w, 28.0) {
            // Home: Z up first, then X and Y when they are named.
            let mut to = b.pos;
            if get(w, 'Z').is_some() {
                to[2] = 50.0;
            }
            b.go(to, true, feed, n);
            if get(w, 'X').is_some() || get(w, 'Y').is_some() {
                b.go([0.0, 0.0, b.pos[2]], true, feed, n);
            }
            continue;
        }
        if has_g(w, 80.0) {
            cycle = None;
        }
        let tapping = has_g(w, 84.0);
        if has_g(w, 81.0) || has_g(w, 83.0) || tapping {
            let z = get(w, 'Z').unwrap_or(b.pos[2]);
            let r = get(w, 'R').unwrap_or(2.0);
            cycle = Some((z, r, get(w, 'Q').unwrap_or(0.0), feed, tapping));
        }
        for g in [0.0, 1.0, 2.0, 3.0] {
            if has_g(w, g) {
                motion = g as i32;
                cycle = if g <= 1.0 && !has_g(w, 81.0) && !has_g(w, 83.0) && !tapping { None } else { cycle };
            }
        }
        let (x, y, z) = (get(w, 'X'), get(w, 'Y'), get(w, 'Z'));
        if x.is_none() && y.is_none() && z.is_none() {
            continue;
        }
        if incremental {
            continue; // only the G91 G28 lines use it here
        }
        if let Some((cz, r, q, f, tap)) = cycle
            && (x.is_some() || y.is_some())
        {
            // A drilling cycle at this X, Y: to it, down to R, cut to Z (in pecks), back up.
            let start_z = b.pos[2];
            let to = [x.unwrap_or(b.pos[0]), y.unwrap_or(b.pos[1]), start_z];
            b.go(to, true, f, n);
            b.go([to[0], to[1], r], true, f, n);
            if q > 0.0 && !tap {
                let mut depth = r;
                while depth > cz + 1e-9 {
                    let next = (depth - q).max(cz);
                    b.go([to[0], to[1], next], false, f, n);
                    b.go([to[0], to[1], r], true, f, n);
                    depth = next;
                    if depth > cz + 1e-9 {
                        b.go([to[0], to[1], depth + 0.5], true, f, n);
                    }
                }
            } else {
                b.go([to[0], to[1], cz], false, f, n);
                // A tap comes back out at its feed.
                b.go([to[0], to[1], r], !tap, f, n);
            }
            b.go([to[0], to[1], start_z], true, f, n);
            continue;
        }
        let to = [x.unwrap_or(b.pos[0]), y.unwrap_or(b.pos[1]), z.unwrap_or(b.pos[2])];
        let cutting = !beam_machine || beam;
        match motion {
            0 => b.go(to, true, feed, n),
            1 => b.go(to, !cutting, feed, n),
            2 | 3 => {
                let (ci, cj) = (get(w, 'I'), get(w, 'J'));
                let c = if ci.is_some() || cj.is_some() {
                    Some(Vec2::new(b.pos[0] + ci.unwrap_or(0.0), b.pos[1] + cj.unwrap_or(0.0)))
                } else {
                    get(w, 'R').and_then(|r| arc_centre(Vec2::new(b.pos[0], b.pos[1]), Vec2::new(to[0], to[1]), r, motion == 2))
                };
                match c {
                    Some(c) if cutting => b.arc(to, c, motion == 2, feed, n),
                    // An arc with the beam off is drawn as a move only.
                    Some(_) => b.go(to, true, feed, n),
                    None => {
                        b.sim.unread.push((n, b.sim.lines.get(n).cloned().unwrap_or_default()));
                        b.go(to, false, feed, n);
                    }
                }
            }
            _ => {}
        }
    }
}

/// A lathe point (the program's X is a diameter) on the page.
fn lp(x: f64, z: f64) -> [f64; 3] {
    [z, x / 2.0, 0.0]
}

fn read_lathe(b: &mut Builder, parsed: &[Vec<(char, f64)>]) {
    // Block numbers to lines, for G71 and G70.
    let label = |n: f64| parsed.iter().position(|w| get(w, 'N').is_some_and(|v| (v - n).abs() < 1e-9));
    let mut motion = 0;
    let mut feed_rev = 0.2;
    let mut vc = 0.0;
    let mut limit = b.machine.max_rpm;
    let mut depth = 1.5;
    let mut retract = 0.5;
    // The program's X and Z.
    let (mut x, mut z) = (200.0, 50.0);
    b.pos = lp(x, z);
    let mut skip_to: Option<usize> = None;
    let mut n = 0;
    while let Some(w) = parsed.get(n) {
        if let Some(stop) = skip_to {
            if n <= stop {
                n += 1;
                continue;
            }
            skip_to = None;
        }
        if let Some(t) = get(w, 'T') {
            b.tool = (t as u32) / 100;
        }
        if has_g(w, 50.0) {
            limit = get(w, 'S').unwrap_or(limit);
        } else if has_g(w, 96.0) {
            vc = get(w, 'S').unwrap_or(vc);
        }
        if let Some(f) = get(w, 'F') {
            feed_rev = f;
        }
        // Feed a minute at this diameter: the surface speed's rpm, held under the limit.
        let per_min = |x: f64, f: f64| {
            let rpm = if vc > 0.0 { (vc * 1000.0 / (std::f64::consts::PI * x.abs().max(1.0))).min(limit.max(1.0)) } else { limit };
            (f * rpm).max(1.0)
        };
        if has_g(w, 28.0) {
            x = 250.0;
            z = 80.0;
            b.go(lp(x, z), true, 1.0, n);
            n += 1;
            continue;
        }
        if has_g(w, 71.0) {
            if get(w, 'P').is_none() {
                depth = get(w, 'U').unwrap_or(depth).max(0.05);
                retract = get(w, 'R').unwrap_or(retract);
            } else {
                // Roughing: passes a depth apart from where the tool stands down to the profile
                // (with its allowance), each from the start Z to where the profile is met.
                let (p, q) = (get(w, 'P').unwrap_or(0.0), get(w, 'Q').unwrap_or(0.0));
                let (Some(pi), Some(qi)) = (label(p), label(q)) else {
                    b.sim.unread.push((n, b.sim.lines.get(n).cloned().unwrap_or_default()));
                    n += 1;
                    continue;
                };
                let (ux, wz) = (get(w, 'U').unwrap_or(0.0), get(w, 'W').unwrap_or(0.0));
                let prof = profile(parsed, pi, qi, x, z);
                let (x0, z0) = (x, z);
                let pts: Vec<(f64, f64)> = prof.iter().map(|(px, pz)| (px + ux, pz + wz)).collect();
                let min_x = pts.iter().map(|p| p.0).fold(f64::INFINITY, f64::min);
                let mut level = x0 - 2.0 * depth;
                let mut count = 0;
                while level > min_x + 1e-6 && count < 500 {
                    // Where the profile (allowance on) reaches this diameter.
                    let stop = pts.windows(2).find_map(|s| {
                        let ((xa, za), (xb, zb)) = (s[0], s[1]);
                        ((xa - level) * (xb - level) <= 0.0 && (xa - xb).abs() > 1e-12).then(|| za + (zb - za) * (level - xa) / (xb - xa))
                    });
                    let end_z = stop.unwrap_or_else(|| pts.last().map_or(z0, |p| p.1));
                    b.go(lp(level, z0), false, per_min(level, feed_rev), n);
                    b.go(lp(level, end_z), false, per_min(level, feed_rev), n);
                    b.go(lp(level + 2.0 * retract, end_z + retract), true, 1.0, n);
                    b.go(lp(level + 2.0 * retract, z0), true, 1.0, n);
                    level -= 2.0 * depth;
                    count += 1;
                }
                b.go(lp(x0, z0), true, 1.0, n);
                x = x0;
                z = z0;
                skip_to = Some(qi);
            }
            n += 1;
            continue;
        }
        if has_g(w, 70.0) {
            let (p, q) = (get(w, 'P').unwrap_or(0.0), get(w, 'Q').unwrap_or(0.0));
            if let (Some(pi), Some(qi)) = (label(p), label(q)) {
                let (x0, z0) = (x, z);
                let mut fr = feed_rev;
                let mut m = 0;
                for (k, wl) in parsed.iter().enumerate().take(qi + 1).skip(pi) {
                    if let Some(f) = get(wl, 'F') {
                        fr = f;
                    }
                    for g in [0.0, 1.0, 2.0, 3.0] {
                        if has_g(wl, g) {
                            m = g as i32;
                        }
                    }
                    let (nx, nz) = (get(wl, 'X').unwrap_or(x), get(wl, 'Z').unwrap_or(z));
                    if (nx - x).abs() < 1e-12 && (nz - z).abs() < 1e-12 {
                        continue;
                    }
                    b.rpm = if vc > 0.0 { (vc * 1000.0 / (std::f64::consts::PI * nx.abs().max(1.0))).min(limit).round() } else { limit };
                    lathe_move(b, m, wl, (x, z), (nx, nz), per_min(nx, fr), k);
                    x = nx;
                    z = nz;
                }
                b.go(lp(x0.max(x), z), true, 1.0, n);
                b.go(lp(x0.max(x), z0), true, 1.0, n);
                x = x0.max(x);
                z = z0;
            }
            n += 1;
            continue;
        }
        for g in [0.0, 1.0, 2.0, 3.0] {
            if has_g(w, g) {
                motion = g as i32;
            }
        }
        let (nx, nz) = (get(w, 'X').unwrap_or(x), get(w, 'Z').unwrap_or(z));
        if (get(w, 'X').is_some() || get(w, 'Z').is_some()) && !has_g(w, 50.0) && !has_g(w, 96.0) {
            b.rpm = if vc > 0.0 { (vc * 1000.0 / (std::f64::consts::PI * nx.abs().max(1.0))).min(limit).round() } else { limit };
            lathe_move(b, motion, w, (x, z), (nx, nz), per_min(nx, feed_rev), n);
            x = nx;
            z = nz;
        }
        n += 1;
    }
}

/// The profile blocks from line `pi` to `qi` as (X, Z) points, from the point (x, z).
fn profile(parsed: &[Vec<(char, f64)>], pi: usize, qi: usize, x: f64, z: f64) -> Vec<(f64, f64)> {
    let (mut x, mut z) = (x, z);
    let mut pts = Vec::new();
    for w in parsed.iter().take(qi + 1).skip(pi) {
        x = get(w, 'X').unwrap_or(x);
        z = get(w, 'Z').unwrap_or(z);
        pts.push((x, z));
    }
    pts
}

/// One lathe move: G00, G01, or an arc G02/G03 with R (in the page's view, X up, Z right).
fn lathe_move(b: &mut Builder, motion: i32, w: &[(char, f64)], from: (f64, f64), to: (f64, f64), feed: f64, line: usize) {
    let target = lp(to.0, to.1);
    match motion {
        0 => b.go(target, true, feed, line),
        2 | 3 => {
            let (a, e) = (Vec2::new(from.1, from.0 / 2.0), Vec2::new(to.1, to.0 / 2.0));
            match get(w, 'R').and_then(|r| arc_centre(a, e, r, motion == 2)) {
                Some(c) => b.arc(target, c, motion == 2, feed, line),
                None => b.go(target, false, feed, line),
            }
        }
        _ => b.go(target, false, feed, line),
    }
}

impl Sim {
    /// The tool's place at time `t` (minutes) and the move it is on.
    pub fn at(&self, t: f64) -> Option<([f64; 3], usize)> {
        if self.segs.is_empty() {
            return None;
        }
        let i = self.segs.partition_point(|s| s.t1 < t).min(self.segs.len() - 1);
        let s = self.segs.get(i)?;
        let span = (s.t1 - s.t0).max(1e-12);
        let f = ((t - s.t0) / span).clamp(0.0, 1.0);
        Some(([s.a[0] + (s.b[0] - s.a[0]) * f, s.a[1] + (s.b[1] - s.a[1]) * f, s.a[2] + (s.b[2] - s.a[2]) * f], i))
    }
}

/// The cutting shape of a tool: its radius, the radius of its corner (a ball's is its radius) and
/// the half angle of a pointed one (drills), seen from the side.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cutter {
    pub r: f64,
    pub corner: f64,
    pub half_angle: f64,
}

impl Cutter {
    pub fn of(tool: Option<&CamTool>, diameter: f64) -> Cutter {
        let r = tool.map_or(diameter, |t| t.diameter).max(0.01) / 2.0;
        match tool.map(|t| t.kind) {
            Some(ToolType::BallMill) => Cutter { r, corner: r, half_angle: 0.0 },
            Some(ToolType::BullMill) => Cutter { r, corner: tool.map_or(0.0, |t| t.corner_radius).min(r), half_angle: 0.0 },
            Some(ToolType::Drill | ToolType::SpotDrill | ToolType::ChamferMill) => {
                Cutter { r, corner: 0.0, half_angle: (tool.map_or(118.0, |t| t.tip_angle) / 2.0).to_radians() }
            }
            _ => Cutter { r, corner: 0.0, half_angle: 0.0 },
        }
    }

    /// How far above its tip the cutter's bottom is at `d` from its axis (None: outside it).
    pub fn lift(&self, d: f64) -> Option<f64> {
        if d > self.r {
            return None;
        }
        if self.half_angle > 1e-6 {
            return Some(d / self.half_angle.tan());
        }
        let flat = self.r - self.corner;
        if d <= flat || self.corner <= 1e-9 {
            return Some(0.0);
        }
        let e = d - flat;
        Some(self.corner - (self.corner * self.corner - e * e).max(0.0).sqrt())
    }
}

/// The stock seen from above: the height of its top in each cell (0 the top, `bottom` the
/// underside; at or below it the cell is cut through).
#[derive(Clone, Debug)]
pub struct Stock {
    pub lo: Vec2,
    pub cell: f64,
    pub nx: usize,
    pub ny: usize,
    pub bottom: f64,
    /// The top of the raw stock (above Z0 when the top is to be faced).
    pub top: f64,
    pub h: Vec<f32>,
    /// The tool that last cut each cell (0: not cut), for showing the faces by tool.
    pub by: Vec<u32>,
    /// Cells the tool may not go below the top in (the part), else empty.
    pub keep: Vec<bool>,
    /// Problems found: (program line, what, where).
    pub alarms: Vec<(usize, String, Vec2)>,
}

/// Most cells of a stock.
const MAX_CELLS: usize = 360_000;

impl Stock {
    /// A block from `lo` to `hi`, `thickness` deep, in square cells (as fine as the size allows).
    pub fn new(lo: Vec2, hi: Vec2, thickness: f64) -> Stock {
        let (w, h) = ((hi.x - lo.x).max(1.0), (hi.y - lo.y).max(1.0));
        let cell = ((w * h / MAX_CELLS as f64).sqrt()).max(0.05);
        let nx = ((w / cell).ceil() as usize).max(1);
        let ny = ((h / cell).ceil() as usize).max(1);
        Stock {
            lo,
            cell,
            nx,
            ny,
            bottom: -thickness.abs().max(0.1),
            top: 0.0,
            h: vec![0.0; nx * ny],
            by: vec![0; nx * ny],
            keep: Vec::new(),
            alarms: Vec::new(),
        }
    }

    pub fn centre(&self, i: usize, j: usize) -> Vec2 {
        Vec2::new(self.lo.x + (i as f64 + 0.5) * self.cell, self.lo.y + (j as f64 + 0.5) * self.cell)
    }

    /// Marks the part: `inside(p)` is true where the tool may not cut into the top.
    /// Raw stock standing `top` mm above Z0, to be faced down.
    pub fn raise(&mut self, top: f64) {
        let top = if top.is_finite() { top.clamp(0.0, 50.0) } else { 0.0 };
        self.top = top;
        self.h.iter_mut().for_each(|h| *h = top as f32);
    }

    pub fn set_keep(&mut self, inside: &dyn Fn(Vec2) -> bool) {
        self.keep = (0..self.ny).flat_map(|j| (0..self.nx).map(move |i| (i, j))).map(|(i, j)| inside(self.centre(i, j))).collect();
    }

    /// The tool along a move: a cut lowers the cells under it; a rapid that would cut raises an alarm.
    pub fn apply(&mut self, s: &Seg, c: &Cutter) {
        // Long moves in pieces, so each looks only at the cells near it.
        let len = ((s.b[0] - s.a[0]).powi(2) + (s.b[1] - s.a[1]).powi(2)).sqrt();
        let pieces = ((len / (4.0 * c.r).max(2.0)).ceil() as usize).clamp(1, 100_000);
        for k in 0..pieces {
            let f0 = k as f64 / pieces as f64;
            let f1 = (k + 1) as f64 / pieces as f64;
            let at = |f: f64| [s.a[0] + (s.b[0] - s.a[0]) * f, s.a[1] + (s.b[1] - s.a[1]) * f, s.a[2] + (s.b[2] - s.a[2]) * f];
            self.sweep(at(f0), at(f1), s, c);
        }
    }

    fn sweep(&mut self, a: [f64; 3], b: [f64; 3], s: &Seg, c: &Cutter) {
        if a[2].min(b[2]) > self.top {
            return;
        }
        let (pa, pb) = (Vec2::new(a[0], a[1]), Vec2::new(b[0], b[1]));
        let r = c.r;
        let i0 = (((pa.x.min(pb.x) - r - self.lo.x) / self.cell).floor().max(0.0)) as usize;
        let i1 = ((((pa.x.max(pb.x) + r - self.lo.x) / self.cell).ceil()).max(0.0) as usize).min(self.nx);
        let j0 = (((pa.y.min(pb.y) - r - self.lo.y) / self.cell).floor().max(0.0)) as usize;
        let j1 = ((((pa.y.max(pb.y) + r - self.lo.y) / self.cell).ceil()).max(0.0) as usize).min(self.ny);
        let ab = pb - pa;
        let l2 = ab.dot(ab);
        let mut alarm: Option<(String, Vec2)> = None;
        for j in j0..j1 {
            for i in i0..i1 {
                let k = j * self.nx + i;
                let Some(cur) = self.h.get(k).copied() else { continue };
                // Every cutter lift is non-negative. A previously cleared cell cannot change.
                if a[2].min(b[2]) as f32 >= cur - 0.01 || f64::from(cur) <= self.bottom + 0.005 {
                    continue;
                }
                let p = self.centre(i, j);
                let t = if l2 > 1e-18 { ((p - pa).dot(ab) / l2).clamp(0.0, 1.0) } else { 0.0 };
                let q = pa + ab * t;
                let Some(nearest) = c.lift(p.dist(q)) else { continue };
                // At constant Z the nearest XY point is the exact minimum for all supported cutters.
                let zmin = if a[2] == b[2] {
                    a[2] + nearest
                } else {
                    // The lowest the cutter's bottom gets over this cell while it passes: the tip's
                    // height plus its shape's lift at the cell, along the stretch of the move the
                    // cell is under the cutter (a plunge goes all the way down where it is).
                    let dt = if l2 > 1e-18 { r / l2.sqrt() } else { 1.0 };
                    let (ta, tb) = ((t - dt).max(0.0), (t + dt).min(1.0));
                    let mut zmin = f64::INFINITY;
                    for k in 0..=8 {
                        let u = ta + (tb - ta) * f64::from(k) / 8.0;
                        let at = pa + ab * u;
                        if let Some(lift) = c.lift(p.dist(at)) {
                            zmin = zmin.min(a[2] + (b[2] - a[2]) * u + lift);
                        }
                    }
                    zmin
                };
                if !zmin.is_finite() {
                    continue;
                }
                let z = zmin as f32;
                // A cell cut right through is air: nothing to hit there.
                if z < cur - 0.01 && f64::from(cur) > self.bottom + 0.005 {
                    if s.rapid {
                        alarm.get_or_insert_with(|| ("rapid move into the material".into(), p));
                        continue;
                    }
                    if self.keep.get(k).copied().unwrap_or(false) && z < -0.02 {
                        alarm.get_or_insert_with(|| ("cut into the part".into(), p));
                    }
                    if let Some(h) = self.h.get_mut(k) {
                        *h = z.max(self.bottom as f32 - 0.001);
                    }
                    if let Some(by) = self.by.get_mut(k) {
                        *by = s.tool.max(1);
                    }
                }
            }
        }
        if let Some((what, at)) = alarm
            && self.alarms.len() < 200
            && !self.alarms.iter().any(|x| x.0 == s.line && x.1 == what)
        {
            self.alarms.push((s.line, what, at));
        }
    }
}

/// A lathe bar: its radius at each step along its length (page X).
#[derive(Clone, Debug)]
pub struct Bar {
    pub x0: f64,
    pub cell: f64,
    pub r: Vec<f64>,
    pub alarms: Vec<(usize, String, Vec2)>,
    /// The finished radius the part must keep, at each step (None: no part there).
    pub keep: Vec<Option<f64>>,
}

impl Bar {
    pub fn new(x0: f64, x1: f64, radius: f64) -> Bar {
        let n = 2000usize;
        let cell = ((x1 - x0).max(1.0)) / n as f64;
        Bar { x0, cell, r: vec![radius; n], alarms: Vec::new(), keep: vec![None; n] }
    }

    /// The tool's nose along a move: the bar is turned down to it.
    pub fn apply(&mut self, s: &Seg) {
        let steps = ((((s.b[0] - s.a[0]).abs()) / self.cell * 2.0).ceil() as usize).clamp(1, 100_000);
        for k in 0..=steps {
            let f = k as f64 / steps as f64;
            let x = s.a[0] + (s.b[0] - s.a[0]) * f;
            let y = (s.a[1] + (s.b[1] - s.a[1]) * f).max(0.0);
            let i = ((x - self.x0) / self.cell).floor();
            if i < 0.0 || i as usize >= self.r.len() {
                continue;
            }
            let i = i as usize;
            let Some(cur) = self.r.get(i).copied() else { continue };
            if y < cur - 1e-6 {
                if s.rapid {
                    if self.alarms.len() < 200 && !self.alarms.iter().any(|a| a.0 == s.line) {
                        self.alarms.push((s.line, "rapid move into the material".into(), Vec2::new(x, y)));
                    }
                    continue;
                }
                if let Some(Some(min)) = self.keep.get(i)
                    && y < min - 0.02
                    && self.alarms.len() < 200
                    && !self.alarms.iter().any(|a| a.0 == s.line)
                {
                    self.alarms.push((s.line, "cut into the part".into(), Vec2::new(x, y)));
                }
                if let Some(r) = self.r.get_mut(i) {
                    *r = y;
                }
            }
        }
    }
}

/// How the stock is held on a mill: on two parallels, clamped down at its edges by strap
/// clamps (strap, stud in a T-slot and nut, step block under the heel), the parallels on the
/// table; or in a vise.
#[derive(Clone, Debug, PartialEq)]
pub struct Fixture {
    /// The strap clamps.
    pub clamps: Vec<Clamp>,
    /// Parallels under the stock: the Y of each one's middle (12 wide, the length of the stock).
    pub parallels: Vec<f64>,
    /// The stock: X and Y from and to, its top.
    pub x0: f64,
    pub x1: f64,
    pub y0: f64,
    pub y1: f64,
    pub top: f64,
    /// The stock's underside; the table is a parallel's height below it (and a vise's base).
    pub bottom: f64,
    /// The middle of one of the table's T-slots (they run along X, [`SLOT_PITCH`] apart): the
    /// stock is set square on the table, its middle over a slot.
    pub slot_y: f64,
    /// Held in a vise instead of by clamps.
    pub vise: Option<Vise>,
}

/// A strap clamp as it stands: its nose on the stock at `nose`, the strap out along `dir` (a
/// unit vector, away from the stock) over the stud (`stud` from the nose, in a T-slot) to the
/// step block under its heel (`heel` from the nose).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Clamp {
    pub nose: Vec2,
    pub dir: Vec2,
    pub stud: f64,
    pub heel: f64,
}

impl Clamp {
    pub fn stud_at(&self) -> Vec2 {
        self.nose + self.dir * self.stud
    }
    pub fn heel_at(&self) -> Vec2 {
        self.nose + self.dir * self.heel
    }
}

/// A side of the stock (seen from above, X to the right, Y away from the operator).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Side {
    /// Towards the operator (−Y).
    #[default]
    Front,
    Back,
    Left,
    Right,
}

impl Side {
    pub const ALL: [Side; 4] = [Side::Front, Side::Back, Side::Left, Side::Right];
    pub fn label(self) -> &'static str {
        match self {
            Side::Front => "Front",
            Side::Back => "Back",
            Side::Left => "Left",
            Side::Right => "Right",
        }
    }
}

/// Where a clamp is put: on which side of the stock, how far along that side (mm from its left
/// or front end), turned how far from square to the side (degrees, anticlockwise; up to 60 either
/// way, as 45 to hold a corner).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ClampSpec {
    pub side: Side,
    pub along: f64,
    pub angle: f64,
}

/// The T-slots' pitch, how far a strap's nose reaches onto the stock, how close to the stock a
/// stud can stand (its nut and washer clear of the edge) and a strap's half width.
pub const SLOT_PITCH: f64 = 63.0;
pub const CLAMP_NOSE: f64 = 12.0;
const STUD_GAP: f64 = 16.0;
const STRAP_HW: f64 = 11.0;

/// A machine vise across the stock: its jaws on the two long sides (at `y0` and `y1`), `width`
/// along X round `xc`, their tops at `jaw_top`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Vise {
    pub xc: f64,
    pub width: f64,
    pub y0: f64,
    pub y1: f64,
    pub jaw_top: f64,
}

/// A vise's jaw thickness and the height of its base under the parallels.
pub const JAW_T: f64 = 25.0;
pub const VISE_BASE: f64 = 70.0;

/// A parallel's height and half width.
pub const PARALLEL_H: f64 = 25.0;
const PARALLEL_W: f64 = 6.0;

/// The shortest distance from the segment a–b to the rectangle lo–hi (0 when they touch), in X, Y.
fn seg_rect(a: Vec2, b: Vec2, lo: Vec2, hi: Vec2) -> f64 {
    let inside = |p: Vec2| p.x >= lo.x && p.x <= hi.x && p.y >= lo.y && p.y <= hi.y;
    if inside(a) || inside(b) {
        return 0.0;
    }
    let corners = [lo, Vec2::new(hi.x, lo.y), hi, Vec2::new(lo.x, hi.y)];
    let seg_pt = |p: Vec2, a: Vec2, b: Vec2| {
        let ab = b - a;
        let l2 = ab.dot(ab);
        let t = if l2 > 1e-18 { ((p - a).dot(ab) / l2).clamp(0.0, 1.0) } else { 0.0 };
        p.dist(a + ab * t)
    };
    let cross_ = |p: Vec2, q: Vec2, r: Vec2, s: Vec2| {
        let d = |a: Vec2, b: Vec2, c: Vec2| (b - a).cross(c - a);
        (d(p, q, r) > 0.0) != (d(p, q, s) > 0.0) && (d(r, s, p) > 0.0) != (d(r, s, q) > 0.0)
    };
    let mut best = f64::INFINITY;
    for k in 0..4 {
        let (c, e) = (corners[k], corners[(k + 1) % 4]);
        if cross_(a, b, c, e) {
            return 0.0;
        }
        best = best.min(seg_pt(c, a, b)).min(seg_pt(a, c, e)).min(seg_pt(b, c, e));
    }
    best
}

impl Fixture {
    /// The table's top.
    pub fn table_top(&self) -> f64 {
        self.bottom - PARALLEL_H - if self.vise.is_some() { VISE_BASE } else { 0.0 }
    }

    /// Conservative vertical projection. XY and Z extrema need not occur
    /// simultaneously. This bound is never a certificate of machine clearance.
    pub fn projection_limits(&self, segs:&[Seg], tool:&dyn Fn(u32)->(f64,f64,f64))
        -> std::collections::BTreeMap<u32,(f64,f64,usize,&'static str)> {
        let mut limits=std::collections::BTreeMap::new();
        let mut areas=self.boxes();
        areas.insert(0,([self.x0,self.y0,self.bottom],[self.x1,self.y1,self.top],"raw stock"));
        let mut cache=std::collections::BTreeMap::new();
        for s in segs {
            let (_,stick,r)=*cache.entry(s.tool).or_insert_with(||tool(s.tool));
            let row=limits.entry(s.tool).or_insert((stick,0_f64,s.line,"table"));
            if !r.is_finite() || r<=0. || !stick.is_finite() || stick<=0. || !s.a.iter().chain(s.b.iter()).all(|v|v.is_finite()) {
                *row=(stick,f64::INFINITY,s.line,"unknown assembly");continue;
            }
            let z=s.a[2].min(s.b[2]);
            let (a,b)=(Vec2::new(s.a[0],s.a[1]),Vec2::new(s.b[0],s.b[1]));
            let table=self.table_top()+3.-z;
            if table>row.1 {*row=(stick,table,s.line,"table");}
            for (lo,hi,label) in &areas {
                let required=hi[2]+3.-z;
                if required>row.1 && seg_rect(a,b,Vec2::new(lo[0],lo[1]),Vec2::new(hi[0],hi[1]))<=r+3.+1e-6 {
                    *row=(stick,required,s.line,*label);
                }
            }
        }
        for row in limits.values_mut(){row.1=(row.1*100.).ceil()/100.;}
        limits
    }

    /// The parts of the setup as boxes (low and high corners) with what they are.
    pub fn boxes(&self) -> Vec<([f64; 3], [f64; 3], &'static str)> {
        let mut out = Vec::new();
        let tt = self.table_top();
        let top = self.top;
        for c in &self.clamps {
            // The strap in short pieces along it (it may lie at an angle).
            let n = ((c.heel + 16.0) / 8.0).ceil().clamp(1.0, 60.0) as usize;
            for k in 0..=n {
                let p = c.nose + c.dir * (-4.0 + (c.heel + 16.0) * k as f64 / n as f64);
                out.push(([p.x - STRAP_HW, p.y - STRAP_HW, top + 0.5], [p.x + STRAP_HW, p.y + STRAP_HW, top + 10.5], "clamp"));
            }
            let s = c.stud_at();
            out.push(([s.x - 9.0, s.y - 9.0, tt], [s.x + 9.0, s.y + 9.0, top + 28.0], "clamp stud and nut"));
            let h = c.heel_at();
            out.push(([h.x - 12.0, h.y - 12.0, tt], [h.x + 12.0, h.y + 12.0, top + 0.5], "clamp block"));
        }
        let pb = self.bottom - PARALLEL_H;
        for y in &self.parallels {
            out.push(([self.x0, y - PARALLEL_W, pb], [self.x1, y + PARALLEL_W, self.bottom], "parallel"));
        }
        if let Some(v) = &self.vise {
            let (xa, xb) = (v.xc - v.width / 2.0, v.xc + v.width / 2.0);
            out.push(([xa, v.y0 - JAW_T, pb], [xb, v.y0, v.jaw_top], "vise jaw"));
            out.push(([xa, v.y1, pb], [xb, v.y1 + JAW_T, v.jaw_top], "vise jaw"));
            out.push(([xa - 10.0, v.y0 - JAW_T - 20.0, tt], [xb + 10.0, v.y1 + JAW_T + 120.0, pb], "vise body"));
        }
        out
    }

    /// The stock held in a vise: the jaws on its long sides, low enough that the deepest cut
    /// near them clears them by 3 mm (holding at least 6 mm of the stock), on parallels clear
    /// of what is cut through.
    pub fn in_vise(segs: &[Seg], radius: &dyn Fn(u32) -> f64, lo: Vec2, hi: Vec2, bottom: f64, top: f64) -> Fixture {
        let mut f = Fixture::bare(lo, hi, bottom, top);
        f.parallels = Fixture::parallels_for(segs, radius, lo, hi, bottom);
        let near = |s: &&Seg| {
            let r = radius(s.tool) + 15.0;
            [s.a[1], s.b[1]].iter().any(|y| *y < lo.y + r || *y > hi.y - r)
        };
        let deepest = segs.iter().filter(|s| !s.rapid).filter(near).map(|s| s.a[2].min(s.b[2])).fold(0.0, f64::min);
        let jaw_top = (deepest - 3.0).max(bottom + 5.0).min(-1.0);
        let width = (hi.x - lo.x).min(200.0);
        f.vise = Some(Vise { xc: (lo.x + hi.x) / 2.0, width, y0: lo.y, y1: hi.y, jaw_top });
        f
    }

    /// Parallels under the stock, clear of what is cut through it.
    fn parallels_for(segs: &[Seg], radius: &dyn Fn(u32) -> f64, lo: Vec2, hi: Vec2, bottom: f64) -> Vec<f64> {
        let mut out = Vec::new();
        let through: Vec<&Seg> = segs.iter().filter(|s| !s.rapid && s.a[2].min(s.b[2]) < bottom + 1e-6).collect();
        let h = hi.y - lo.y;
        for (from, to) in [(lo.y + 10.0, lo.y + h / 2.0), (lo.y + h / 2.0, hi.y - 10.0)] {
            let mut best: Option<(f64, f64)> = None;
            let mut y = from;
            while y <= to + 1e-9 {
                let mut c = f64::INFINITY;
                for s in &through {
                    let (a, b) = (Vec2::new(s.a[0], s.a[1]), Vec2::new(s.b[0], s.b[1]));
                    c = c.min(seg_rect(a, b, Vec2::new(lo.x, y - PARALLEL_W), Vec2::new(hi.x, y + PARALLEL_W)) - radius(s.tool));
                }
                let score = c.min(10.0) - (y - (from + to) / 2.0).abs() * 0.001;
                if best.is_none_or(|b| score > b.1) {
                    best = Some((y, score));
                }
                y += 2.0;
            }
            if let Some((y, _)) = best {
                out.push(y);
            }
        }
        out
    }

    /// The stock on the table with nothing holding it yet.
    pub fn bare(lo: Vec2, hi: Vec2, bottom: f64, top: f64) -> Fixture {
        Fixture {
            clamps: Vec::new(),
            parallels: Vec::new(),
            x0: lo.x,
            x1: hi.x,
            y0: lo.y,
            y1: hi.y,
            top,
            bottom,
            slot_y: (lo.y + hi.y) / 2.0,
            vise: None,
        }
    }

    /// The length of a side of the stock.
    pub fn side_len(&self, side: Side) -> f64 {
        match side {
            Side::Front | Side::Back => self.x1 - self.x0,
            Side::Left | Side::Right => self.y1 - self.y0,
        }
    }

    /// The clamp a spec puts on the stock, its stud in a T-slot: a strap square to a slot runs
    /// out to the first slot clear of the edge; one along a slot (on the left or right side)
    /// lies over a slot, its place along the side moved onto the nearest one. None when no slot
    /// can be reached (a strap at most 150 to its stud).
    pub fn clamp_from(&self, spec: ClampSpec) -> Option<Clamp> {
        let (start, along, out) = match spec.side {
            Side::Front => (Vec2::new(self.x0, self.y0), Vec2::X, Vec2::new(0.0, -1.0)),
            Side::Back => (Vec2::new(self.x0, self.y1), Vec2::X, Vec2::Y),
            Side::Left => (Vec2::new(self.x0, self.y0), Vec2::Y, Vec2::new(-1.0, 0.0)),
            Side::Right => (Vec2::new(self.x1, self.y0), Vec2::Y, Vec2::X),
        };
        let len = self.side_len(spec.side);
        if !(len > 2.0 * STRAP_HW) || !spec.along.is_finite() || !spec.angle.is_finite() {
            return None;
        }
        let a = spec.angle.clamp(-60.0, 60.0).to_radians();
        let mut dir = Vec2::new(out.x * a.cos() - out.y * a.sin(), out.x * a.sin() + out.y * a.cos());
        let mut at = spec.along.clamp(STRAP_HW, len - STRAP_HW);
        let slot = |k: f64| self.slot_y + k * SLOT_PITCH;
        // How far along the strap it takes to clear the edge by the stud's gap.
        let out_dot = dir.dot(out).max(0.3);
        let min_t = (CLAMP_NOSE + STUD_GAP) / out_dot;
        let stud = if dir.y.abs() < 0.05 {
            // Along a slot: the strap lies over the nearest slot that crosses this side.
            dir = out;
            let y = start.y + at;
            let k = ((y - self.slot_y) / SLOT_PITCH).round();
            let ys = [k, k - 1.0, k + 1.0]
                .into_iter()
                .map(slot)
                .filter(|y| *y >= self.y0 + STRAP_HW && *y <= self.y1 - STRAP_HW)
                .min_by(|a, b| (a - y).abs().total_cmp(&(b - y).abs()))?;
            at = ys - start.y;
            min_t
        } else {
            let nose_y = (start + along * at - out * CLAMP_NOSE).y;
            // The first slot at least `min_t` out along the strap.
            let y_min = nose_y + dir.y * min_t;
            let k = if dir.y > 0.0 { ((y_min - self.slot_y) / SLOT_PITCH).ceil() } else { ((y_min - self.slot_y) / SLOT_PITCH).floor() };
            (slot(k) - nose_y) / dir.y
        };
        if !(min_t - 1e-6..=150.0).contains(&stud) {
            return None;
        }
        let nose = start + along * at - out * CLAMP_NOSE;
        // The heel as far past the stud as the stud is from the nose (the stud nearer the work).
        Some(Clamp { nose, dir, stud, heel: stud + stud.max(35.0) })
    }

    /// The setup with these clamps put by hand (each moved onto a slot as it must be; one that
    /// cannot reach a slot is left out), on parallels clear of what is cut through.
    pub fn with_clamps(segs: &[Seg], radius: &dyn Fn(u32) -> f64, lo: Vec2, hi: Vec2, bottom: f64, top: f64, specs: &[ClampSpec]) -> Fixture {
        let mut f = Fixture::bare(lo, hi, bottom, top);
        f.clamps = specs.iter().filter_map(|c| f.clamp_from(*c)).take(16).collect();
        f.parallels = Fixture::parallels_for(segs, radius, lo, hi, bottom);
        f
    }

    /// A setup for stock from `lo` to `hi` (`bottom` deep, its top at `top`) that keeps clear of
    /// the moves: two clamps on each long side where no move comes near, square to the side, their
    /// studs in the slots, and parallels where nothing is cut through. With `specs` the clamps
    /// chosen (see [`Fixture::auto_specs`]).
    pub fn place(segs: &[Seg], radius: &dyn Fn(u32) -> f64, lo: Vec2, hi: Vec2, bottom: f64, top: f64) -> Fixture {
        let mut f = Fixture::bare(lo, hi, bottom, top);
        let specs = f.auto_specs(segs, radius);
        f.clamps = specs.iter().filter_map(|c| f.clamp_from(*c)).collect();
        f.parallels = Fixture::parallels_for(segs, radius, lo, hi, bottom);
        f
    }

    /// Cutter-only compatibility entry point. The interactive simulator also supplies the holder.
    pub fn auto_specs(&self, segs: &[Seg], radius: &dyn Fn(u32) -> f64) -> Vec<ClampSpec> {
        self.auto_specs_with_tool(segs, &|t| (radius(t), 0.0, 0.0))
    }

    /// Return a complete opposing set or no recommendation. Test the installed
    /// geometry after slot snapping, including rapids and the end of long programs.
    pub fn auto_specs_with_tool(&self, segs: &[Seg], tool: &dyn Fn(u32) -> (f64, f64, f64)) -> Vec<ClampSpec> {
        let mut tools = std::collections::HashMap::new();
        let mut low = Vec::new();
        for s in segs {
            let z = s.a[2].min(s.b[2]);
            if z > self.top + 28.0 {
                continue;
            }
            let (r, stick, holder) = *tools.entry(s.tool).or_insert_with(|| tool(s.tool));
            if !r.is_finite() || r <= 0.0 || !stick.is_finite() || stick < 0.0 || !holder.is_finite() || holder < 0.0 {
                return Vec::new();
            }
            low.push((s, z, r, stick, holder));
        }
        let clearance = |boxes: &[([f64; 3], [f64; 3], &str)]| {
            let mut best = 15.0_f64;
            // Square straps: the union of their overlapping pieces is a rectangle.
            let mut bounds: Vec<([f64; 3], [f64; 3])> = Vec::new();
            for &(lo, hi, name) in boxes {
                if name == "clamp"
                    && let Some((a, b)) = bounds.first_mut()
                {
                    for k in 0..2 {
                        a[k] = a[k].min(lo[k]);
                        b[k] = b[k].max(hi[k]);
                    }
                    continue;
                }
                bounds.push((lo, hi));
            }
            for &(s, z, r, stick, holder) in &low {
                let a = Vec2::new(s.a[0], s.a[1]);
                let b = Vec2::new(s.b[0], s.b[1]);
                for &(lo, hi) in &bounds {
                    if z > hi[2] {
                        continue;
                    }
                    let reach = if z + stick <= hi[2] { r.max(holder) } else { r };
                    let pad = reach + best;
                    if a.x.max(b.x) < lo[0] - pad || a.x.min(b.x) > hi[0] + pad || a.y.max(b.y) < lo[1] - pad || a.y.min(b.y) > hi[1] + pad {
                        continue;
                    }
                    let gap = seg_rect(a, b, Vec2::new(lo[0], lo[1]), Vec2::new(hi[0], hi[1])) - reach;
                    if gap <= 1e-6 {
                        return None;
                    }
                    best = best.min(gap);
                }
            }
            Some(best)
        };
        let mut pairs = [[Side::Front, Side::Back], [Side::Left, Side::Right]];
        if self.y1 - self.y0 > self.x1 - self.x0 {
            pairs.reverse();
        }
        'pair: for sides in pairs {
            let mut out = Vec::new();
            let mut occupied: Vec<Clamp> = Vec::new();
            for side in sides {
                let len = self.side_len(side);
                if !len.is_finite() || len < 48.0 {
                    continue 'pair;
                }
                let mut candidates = Vec::new();
                let mut seen = Vec::new();
                for i in 0..=60 {
                    let x = STRAP_HW + (len - 2.0 * STRAP_HW) * i as f64 / 60.0;
                    let spec = ClampSpec { side, along: x, angle: 0.0 };
                    let Some(c) = self.clamp_from(spec) else { continue };
                    if seen.contains(&c) {
                        continue;
                    }
                    seen.push(c);
                    if occupied.iter().any(|other| other.nose.dist(c.nose) <= 24.0) {
                        continue;
                    }
                    let one = Fixture { clamps: vec![c], parallels: Vec::new(), vise: None, ..self.clone() };
                    if let Some(gap) = clearance(&one.boxes()) {
                        let at = match side {
                            Side::Front | Side::Back => c.nose.x - self.x0,
                            Side::Left | Side::Right => c.nose.y - self.y0,
                        };
                        candidates.push((ClampSpec { along: at, ..spec }, c, gap));
                    }
                }
                let mut best = None;
                let mut score = f64::NEG_INFINITY;
                for &(a, ca, ga) in &candidates {
                    for &(b, cb, gb) in &candidates {
                        if a.along >= len / 2.0 || b.along <= len / 2.0 || b.along - a.along <= 24.0 {
                            continue;
                        }
                        let penalty = (a.along - len * 0.25).abs() + (b.along - len * 0.75).abs();
                        let rank = ga.min(gb) - penalty * 0.001;
                        if rank > score {
                            score = rank;
                            best = Some(([a, b], [ca, cb]));
                        }
                    }
                }
                let Some((specs, clamps)) = best else { continue 'pair };
                out.extend(specs);
                occupied.extend(clamps);
            }
            return out;
        }
        Vec::new()
    }

    /// Every move that would hit the setup: the tool (`r`, `stick` out of its holder) or its
    /// holder (`hr`) against a clamp or a parallel, the tool into the table, the holder below the
    /// stock's top. (start time, program line, what, where)
    pub fn check(&self, segs: &[Seg], tool: &dyn Fn(u32) -> (f64, f64, f64), stock: (Vec2, Vec2)) -> Vec<(f64, usize, String, Vec2)> {
        let boxes = self.boxes();
        let mut out: Vec<(f64, usize, String, Vec2)> = Vec::new();
        let mut push = |s: &Seg, what: String, at: Vec2| {
            if out.len() < 200 && !out.iter().any(|o| o.1 == s.line && o.2 == what) {
                out.push((s.t0, s.line, what, at));
            }
        };
        let tt = self.table_top();
        for s in segs {
            let (r, stick, hr) = tool(s.tool);
            let (a, b) = (Vec2::new(s.a[0], s.a[1]), Vec2::new(s.b[0], s.b[1]));
            let zmin = s.a[2].min(s.b[2]);
            let low = if s.a[2] <= s.b[2] { a } else { b };
            if ![r,stick,hr].iter().all(|x| x.is_finite() && *x > 0.0) {
                push(s,"Unknown tool or holder geometry".into(),low);
                continue;
            }
            if zmin > self.top.max(tt)+3. && boxes.iter().all(|(_,hi,_)| zmin > hi[2]+3.) {
                continue;
            }
            for (blo, bhi, what) in &boxes {
                let d = seg_rect(a, b, Vec2::new(blo[0], blo[1]), Vec2::new(bhi[0], bhi[1]));
                if zmin <= bhi[2] && d <= r + 1e-6 {
                    push(s, format!("tool hits the {what}"), low);
                }
                if zmin + stick <= bhi[2] && d <= hr + 1e-6 {
                    push(s, format!("holder hits the {what}"), low);
                } else if zmin+stick < bhi[2]+3. && d <= hr+3.+1e-6 {
                    push(s,format!("T{} holder clearance under 3 mm: {what}",s.tool),low);
                }
            }
            if zmin <= tt {
                push(s, "tool cuts into the table".into(), low);
            }
            // Conservative swept cylinder against the raw blank. A cleared pocket can
            // produce a warning here. This is not proof of physical contact.
            if zmin + stick < self.top + 3. && seg_rect(a,b,stock.0,stock.1) <= hr + 3. + 1e-6 {
                push(s, format!("holder below 3 mm stock allowance T{}",s.tool), low);
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guard_crossing_tangent_and_raised_stock() {
        let lo=Vec2::new(0.,0.);
        let hi=Vec2::new(10.,10.);
        let f=Fixture::bare(lo,hi,-20.,3.);
        let code="T01 M06\nG00 X-20. Y-5. Z10.\nG01 Z-7. F100\nG01 X30. F200\n";
        let sim=read(code,SimKind::Mill,&machine());
        let segs=&sim.segs[sim.segs.len()-1..];
        assert!(f.check(segs,&|_|(1.,10.,5.),(lo,hi)).iter().any(|x|x.2.contains("stock allowance")));
        assert!(f.check(segs,&|_|(1.,13.,5.),(lo,hi)).is_empty());
        assert!(f.check(segs,&|_|(1.,10.,1.),(lo,hi)).is_empty());
        let limits=f.projection_limits(segs,&|_|(1.,10.,5.));
        assert_eq!(limits[&1].1,13.);
        assert_eq!(limits[&1].3,"raw stock");
        let mut moves=vec![segs[0];250];
        moves[249].tool=2; moves[249].b[2]=-9.001; moves[249].rapid=true;
        assert_eq!(f.projection_limits(&moves,&|_|(1.,10.,5.))[&2].1,15.01);
        assert!(!f.check(segs,&|_|(1.,f64::NAN,5.),(lo,hi)).is_empty());
    }

    #[test]
    fn mill_reads_past_old_line_limit() {
        let code = "G01 X1 F100\nG01 X2 F100\n".repeat(100_000) + "G01 X83 F100\nM30\n%";
        let sim = read(&code, SimKind::Mill, &machine());
        assert!(!sim.truncated);
        assert_eq!(sim.segs.last().unwrap().b[0], 83.0);
        assert_eq!(sim.lines.last().unwrap(), "%");
    }

    #[test]
    fn no_auto_clamps_when_only_the_holder_hits_on_the_last_move() {
        let f = Fixture::bare(Vec2::ZERO, Vec2::new(180.0, 140.0), -12.0, 0.0);
        let mut s = read("T01 M06\nG00 X90. Y70. Z50.\n", SimKind::Mill, &machine()).segs[0];
        s.a = [90.0, 70.0, 20.0];
        s.b = s.a;
        let mut moves = vec![s; 200_000];
        assert_eq!(f.auto_specs_with_tool(&moves, &|_| (2.0, 35.0, 12.0)).len(), 4);
        s.a[2] = -30.0;
        s.b = s.a;
        moves.push(s);
        assert!(f.auto_specs_with_tool(&moves, &|_| (2.0, 35.0, 200.0)).is_empty());
    }

    #[test]
    fn blocked_front_edge_uses_opposing_sides_or_declines() {
        let f = Fixture::bare(Vec2::ZERO, Vec2::new(220.0, 180.0), -12.0, 0.0);
        let mut s = read("T01 M06\nG00 X90. Y70. Z50.\n", SimKind::Mill, &machine()).segs[0];
        s.a = [0.0, 0.0, 1.0];
        s.b = [220.0, 0.0, 1.0];
        let specs = f.auto_specs(&[s], &|_| 3.0);
        assert_eq!(specs.len(), 4);
        assert!(specs.iter().all(|c| matches!(c.side, Side::Left | Side::Right)));
        assert!(f.auto_specs(&[s], &|_| 300.0).is_empty());
    }

    fn machine() -> CamMachine {
        CamMachine::default()
    }

    #[test]
    fn a_mill_program_reads_back_as_timed_moves() {
        let code = "%\nO1000\nG21 G17 G40 G49 G80 G90\nG91 G28 Z0.\nG90\nT01 M06\nG54\nS3000 M03\nG43 H01 Z10.\nG00 X0. Y-5.\nG00 Z2.\nG01 Z-2. F200\nG01 X100. F600\nG03 X105. Y0. I0. J5.\nG00 Z10.\nG98 G81 X20. Y20. Z-10. R2. F100\nX40. Y20.\nG80\nM30\n%\n";
        let sim = read(code, SimKind::Mill, &machine());
        assert!(sim.unread.is_empty(), "{:?}", sim.unread);
        // The arc ends where it should, the drilling goes down to Z-10 at both holes.
        assert!(sim.segs.iter().any(|s| (s.b[0] - 105.0).abs() < 1e-9 && s.b[1].abs() < 1e-9));
        let bottoms = sim.segs.iter().filter(|s| !s.rapid && (s.b[2] + 10.0).abs() < 1e-9).count();
        assert_eq!(bottoms, 2);
        // 100 mm at 600 mm/min is 10 s of the time.
        assert!(sim.minutes > 100.0 / 600.0);
        let (p, i) = sim.at(sim.minutes / 2.0).unwrap();
        assert!(p.iter().all(|v| v.is_finite()) && i < sim.segs.len());
        // The stock is cut where the tool went, not elsewhere.
        let mut st = Stock::new(Vec2::new(-10.0, -20.0), Vec2::new(120.0, 30.0), 10.0);
        let c = Cutter { r: 5.0, corner: 0.0, half_angle: 0.0 };
        for s in &sim.segs {
            st.apply(s, &c);
        }
        let h = |x: f64, y: f64| st.h[((y - st.lo.y) / st.cell) as usize * st.nx + ((x - st.lo.x) / st.cell) as usize];
        assert!((h(50.0, -5.0) + 2.0).abs() < 0.05);
        assert_eq!(h(50.0, 15.0), 0.0);
        assert!(h(20.0, 20.0) <= -9.9);
        assert!(st.alarms.is_empty(), "{:?}", st.alarms);
        // Marking the part makes the profile's cut (at Y-5, radius 5) touch it: no alarm there,
        // but a part over the drilled hole is cut into.
        let mut st2 = Stock::new(Vec2::new(-10.0, -20.0), Vec2::new(120.0, 30.0), 10.0);
        st2.set_keep(&|p| p.dist(Vec2::new(20.0, 20.0)) < 10.0);
        for s in &sim.segs {
            st2.apply(s, &c);
        }
        assert!(st2.alarms.iter().any(|a| a.1 == "cut into the part"), "{:?}", st2.alarms);
    }

    #[test]
    fn a_rapid_through_material_is_an_alarm() {
        let code = "T01 M06\nS1000 M03\nG00 X0. Y0. Z5.\nG01 Z-3. F100\nG00 X50.\n";
        let sim = read(code, SimKind::Mill, &machine());
        let mut st = Stock::new(Vec2::new(-10.0, -10.0), Vec2::new(60.0, 10.0), 5.0);
        let c = Cutter { r: 3.0, corner: 0.0, half_angle: 0.0 };
        for s in &sim.segs {
            st.apply(s, &c);
        }
        assert_eq!(st.alarms.first().map(|a| (a.0, a.1.as_str())), Some((4, "rapid move into the material")));
    }

    #[test]
    fn a_lathe_program_turns_the_bar_to_its_profile() {
        let code = "G21 G18 G40 G99\nG28 U0. W0.\nT0101\nG50 S2500\nG96 S180 M03\nG00 X34. Z2.\nG71 U1.5 R0.5\nG71 P100 Q200 U0.4 W0.1 F0.25\nN100 G00 X16.\nG01 Z0. F0.1\nG01 X20. Z-2.\nG01 Z-30.\nG01 X30.\nG01 Z-60.\nN200 G01 X34.\nG70 P100 Q200\nG00 X60. Z2.\nM30\n";
        let sim = read(code, SimKind::Lathe, &machine());
        assert!(sim.unread.is_empty(), "{:?}", sim.unread);
        let mut bar = Bar::new(-70.0, 0.0, 16.0);
        for s in &sim.segs {
            bar.apply(s);
        }
        let r = |x: f64| bar.r[((x - bar.x0) / bar.cell) as usize];
        assert!((r(-15.0) - 10.0).abs() < 0.05, "{}", r(-15.0));
        assert!((r(-45.0) - 15.0).abs() < 0.05, "{}", r(-45.0));
        // Roughing passes are there: several cuts at Z0 going down.
        assert!(sim.segs.iter().filter(|s| !s.rapid && (s.a[0] - 2.0).abs() < 1e-9).count() >= 3);
        assert!(bar.alarms.is_empty(), "{:?}", bar.alarms);
    }

    #[test]
    fn a_clamp_put_by_hand_stands_in_a_slot_at_any_angle_on_the_stock_top() {
        // Stock 120 × 80, 30 deep, its top 1 over Z0 (the face to come off).
        let (lo, hi) = (Vec2::new(0.0, 0.0), Vec2::new(120.0, 80.0));
        let f = Fixture::with_clamps(&[], &|_| 5.0, lo, hi, -29.0, 1.0, &[]);
        let on_slot = |p: Vec2| {
            let k = (p.y - f.slot_y) / SLOT_PITCH;
            (k - k.round()).abs() < 1e-9
        };
        // Square to the front, and turned 45 to hold a corner: the stud in a slot, out past the edge.
        for angle in [0.0, 45.0, -45.0, 30.0] {
            let c = f.clamp_from(ClampSpec { side: Side::Front, along: 15.0, angle }).unwrap();
            assert!(on_slot(c.stud_at()) && c.stud_at().y < -15.0, "{angle}: {c:?}");
            assert!((c.dir.angle().to_degrees() - (-90.0 + angle)).abs() < 1e-6, "{angle}: {c:?}");
            assert!(c.nose.y > 0.0 && c.heel > c.stud);
        }
        // On the left side the strap lies along a slot: it is moved onto the nearest one.
        let c = f.clamp_from(ClampSpec { side: Side::Left, along: 10.0, angle: 0.0 }).unwrap();
        assert!(on_slot(c.nose) && (c.dir.x + 1.0).abs() < 1e-9, "{c:?}");
        // The strap stands on the stock's top, not into it.
        let f = Fixture { clamps: vec![c], ..f };
        let strap = f.boxes().into_iter().find(|b| b.2 == "clamp").unwrap();
        assert!((strap.0[2] - 1.5).abs() < 1e-9, "{strap:?}");
        // Nonsense is refused, not a panic.
        assert!(f.clamp_from(ClampSpec { side: Side::Back, along: f64::NAN, angle: 0.0 }).is_none());
    }

    #[test]
    fn the_setup_keeps_clear_of_the_moves_and_catches_a_bad_one() {
        // A profile round a 100 × 60 plate (tool Ø10, the path 5 out), 12.5 deep through 12 mm stock.
        let mut code = String::from("T01 M06\nS3000 M03\nG00 X-5. Y-5. Z10.\nG01 Z-12.5 F300\n");
        code.push_str("G01 X105. F600\nG01 Y65.\nG01 X-5.\nG01 Y-5.\nG00 Z10.\n");
        let sim = read(&code, SimKind::Mill, &machine());
        let (lo, hi) = (Vec2::new(-40.0, -40.0), Vec2::new(140.0, 100.0));
        let f = Fixture::place(&sim.segs, &|_| 5.0, lo, hi, -12.0, 0.0);
        assert_eq!((f.clamps.len(), f.parallels.len()), (4, 2));
        // Every stud stands in a slot, clear of the stock, the nose on the stock.
        for c in &f.clamps {
            let s = c.stud_at();
            let k = (s.y - f.slot_y) / SLOT_PITCH;
            assert!((k - k.round()).abs() < 1e-9, "{c:?}");
            assert!(s.y < lo.y - 15.0 || s.y > hi.y + 15.0, "{c:?}");
            assert!(c.nose.y > lo.y && c.nose.y < hi.y, "{c:?}");
        }
        let alarms = f.check(&sim.segs, &|_| (5.0, 40.0, 25.0), (lo, hi));
        assert!(alarms.is_empty(), "{alarms:?} {f:?}");
        // The path 0.5 below the stock is over the table's top by the parallels' height.
        assert!(f.table_top() < -12.5);
        // A clamp put on the path is hit; a tool that runs into the table is caught.
        let near = f.clamp_from(ClampSpec { side: Side::Front, along: 90.0, angle: 0.0 }).unwrap();
        let bad = Fixture { clamps: vec![near], parallels: vec![], ..f.clone() };
        let mut code2 = code.clone();
        code2.push_str("G00 X50. Y-30.\nG01 Z-50. F100\n");
        let sim2 = read(&code2, SimKind::Mill, &machine());
        let a2 = bad.check(&sim2.segs, &|_| (5.0, 40.0, 25.0), (lo, hi));
        assert!(a2.iter().any(|a| a.2 == "tool hits the clamp"), "{a2:?}");
        assert!(a2.iter().any(|a| a.2 == "tool cuts into the table"), "{a2:?}");
        // In a vise the jaws sit low enough for the cut near them; a cut through near a jaw hits it.
        let v = Fixture::in_vise(&sim.segs, &|_| 5.0, lo, hi, -12.0, 0.0);
        let jaw = v.vise.map_or(0.0, |j| j.jaw_top);
        // Nothing is cut near the jaws here: they come up to 3 mm under the top.
        assert!((jaw + 3.0).abs() < 1e-9, "{jaw}");
        assert!(v.check(&sim.segs, &|_| (5.0, 40.0, 25.0), (lo, hi)).is_empty());
        let close = Fixture::in_vise(&sim.segs, &|_| 5.0, Vec2::new(-40.0, -8.0), Vec2::new(140.0, 68.0), -12.0, 0.0);
        let a4 = close.check(&sim.segs, &|_| (5.0, 40.0, 25.0), (lo, hi));
        assert!(a4.iter().any(|a| a.2 == "tool hits the vise jaw"), "{a4:?}");
        // A short tool down a deep cut: its holder goes below the top.
        let a3 = f.check(&sim.segs, &|_| (5.0, 8.0, 25.0), (lo, hi));
        assert!(a3.iter().any(|a| a.2.starts_with("holder below")), "{a3:?}");
    }

    #[test]
    fn cutters_lift_as_their_shape() {
        let ball = Cutter { r: 5.0, corner: 5.0, half_angle: 0.0 };
        assert_eq!(ball.lift(0.0), Some(0.0));
        assert!((ball.lift(5.0).unwrap() - 5.0).abs() < 1e-9);
        let drill = Cutter { r: 4.0, corner: 0.0, half_angle: 59f64.to_radians() };
        assert!((drill.lift(4.0).unwrap() - 4.0 / 59f64.to_radians().tan()).abs() < 1e-9);
        assert_eq!(drill.lift(4.1), None);
    }
}
