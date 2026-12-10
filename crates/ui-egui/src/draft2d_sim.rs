//! The CAM simulation on the 2D page: the program played back (the tool moving along it, the
//! line being run, its position, feed and speed), the stock cut as it goes seen from above (a
//! bar for a lathe), alarms for cuts into the part and rapids into material, and a 3D view of the
//! stock with the tool and its holder.

use egui::{Color32, Pos2, Rect, Stroke, pos2, vec2};
use serde_json::json;
use solidcraft_engine::doc::cam2d::{self, CamKind, Outline};
use solidcraft_engine::doc::cam_sim::{self, Bar, Cutter, Sim, SimKind, Stock};
use solidcraft_engine::doc::cam_tools::CamTool;
use solidcraft_engine::geom::Vec2;

use crate::SolveApp;

/// A running simulation.
pub struct SimState {
    pub sim: Sim,
    pub kind: SimKind,
    /// Where it is (minutes from the start), whether it plays, and how much faster than real time.
    pub time: f64,
    pub playing: bool,
    pub speed: f64,
    pub material: bool,
    pub view3d: bool,
    /// 3D view: turned round Z and tilted (degrees).
    pub yaw: f64,
    pub pitch: f64,
    /// 3D view: how close (1: the whole stock; more: closer, following the tool).
    pub zoom: f64,
    stock: Option<Stock>,
    bar: Option<Bar>,
    /// The fresh stock and bar, to start again from when going back.
    stock0: Option<Stock>,
    bar0: Option<Bar>,
    /// Moves cut into the stock so far (all before this index), and the time they were cut to.
    applied: usize,
    applied_time: f64,
    tools: Vec<CamTool>,
    diameters: Vec<(u32, f64)>,
    texture: Option<egui::TextureHandle>,
    dirty: bool,
    /// The part's outline for a lathe (drawn over the bar).
    profile: Vec<Vec2>,
}

pub fn active(app: &SolveApp) -> bool {
    app.draft2d.sim.is_some()
}

/// Start simulating the page's program; Err with why it cannot.
pub fn start(app: &mut SolveApp) -> Result<(), String> {
    let r = app.run("cam.gcode", json!({})).map_err(|e| e.to_string())?;
    let code = r["gcode"].as_str().unwrap_or_default().to_string();
    let page = app.session.doc.draft2d.clone();
    let ops: Vec<_> = page.cam.iter().filter(|o| o.enabled).cloned().collect();
    let kind = if ops.iter().any(|o| o.kind == CamKind::Turn) {
        SimKind::Lathe
    } else if ops.iter().all(|o| o.kind == CamKind::Cut) {
        SimKind::Beam
    } else {
        SimKind::Mill
    };
    let machine = page.machine_or_default();
    let sim = cam_sim::read(&code, kind, &machine);
    if sim.segs.is_empty() {
        return Err("the program has no moves".into());
    }
    let tools = page.tool_library();
    let diameters: Vec<(u32, f64)> = ops.iter().map(|o| (o.tool, o.diameter)).collect();
    let mut st = SimState {
        sim,
        kind,
        time: 0.0,
        playing: true,
        speed: 20.0,
        material: true,
        view3d: false,
        yaw: -35.0,
        zoom: 1.0,
        pitch: 55.0,
        stock: None,
        bar: None,
        stock0: None,
        bar0: None,
        applied: 0,
        applied_time: 0.0,
        tools,
        diameters,
        texture: None,
        dirty: true,
        profile: Vec::new(),
    };
    match kind {
        SimKind::Lathe => {
            let op = ops.iter().find(|o| o.kind == CamKind::Turn).cloned().unwrap_or_default();
            let (pts, bar_d) = cam2d::turn_outline(&page, &op).ok_or("the lathe profile cannot be read")?;
            let front = pts.first().map_or(0.0, |p| p.x);
            let back = pts.iter().map(|p| p.x).fold(front, f64::min);
            let mut bar = Bar::new(back - 10.0, front, bar_d / 2.0);
            // The finished radius at each step along the part.
            // The finished radius at each step: the least the profile has across the step (a
            // shoulder inside a step does not count as cut into).
            let radius_at = |x: f64| {
                let x = x.clamp(back, front);
                pts.windows(2).find_map(|w| {
                    let (a, b) = (w[0], w[1]);
                    ((a.x - x) * (b.x - x) <= 0.0 && (a.x - b.x).abs() > 1e-9).then(|| a.y + (b.y - a.y) * (x - a.x) / (b.x - a.x))
                })
            };
            let cell = bar.cell;
            for (i, k) in bar.keep.iter_mut().enumerate() {
                let x = back - 10.0 + i as f64 * cell;
                *k = match (radius_at(x), radius_at(x + cell)) {
                    (Some(a), Some(b)) => Some(a.min(b)),
                    (a, b) => a.or(b),
                };
            }
            st.bar0 = Some(bar.clone());
            st.bar = Some(bar);
            st.profile = pts;
        }
        _ => {
            // The stock: round every cut, a margin past the largest tool, as deep as the deepest cut.
            let cuts: Vec<&cam_sim::Seg> = st.sim.segs.iter().filter(|s| !s.rapid).collect();
            let rmax = st.diameters.iter().map(|d| d.1).fold(1.0, f64::max) / 2.0;
            let (mut lo, mut hi) = (Vec2::new(f64::INFINITY, f64::INFINITY), Vec2::new(f64::NEG_INFINITY, f64::NEG_INFINITY));
            for s in &cuts {
                for p in [s.a, s.b] {
                    lo = Vec2::new(lo.x.min(p[0]), lo.y.min(p[1]));
                    hi = Vec2::new(hi.x.max(p[0]), hi.y.max(p[1]));
                }
            }
            if !lo.is_finite() {
                return Err("the program cuts nothing".into());
            }
            let margin = rmax + 5.0;
            let deepest = cuts.iter().map(|s| s.a[2].min(s.b[2])).fold(0.0, f64::min);
            let thick = if kind == SimKind::Beam { 1.0 } else { (-deepest).max(1.0) };
            let mut stock = Stock::new(lo - Vec2::new(margin, margin), hi + Vec2::new(margin, margin), thick);
            // The part: inside an odd count of the profiled or cut outlines, not in a pocket or a hole drilled.
            let ids_of = |k: &[CamKind]| -> Vec<String> { ops.iter().filter(|o| k.contains(&o.kind)).flat_map(|o| o.ids.clone()).collect() };
            let (parts, _) = cam2d::outlines(&page, &ids_of(&[CamKind::Profile, CamKind::Cut]));
            let (pockets, _) = cam2d::outlines(&page, &ids_of(&[CamKind::Pocket, CamKind::Drill]));
            if !parts.is_empty() {
                let inside = move |p: Vec2| parts.iter().filter(|o| o.contains(p)).count() % 2 == 1 && !pockets.iter().any(|o: &Outline| o.contains(p));
                stock.set_keep(&inside);
            }
            st.stock0 = Some(stock.clone());
            st.stock = Some(stock);
        }
    }
    app.draft2d.sim = Some(st);
    app.draft2d.panel_open = true;
    Ok(())
}

impl SimState {
    fn cutter(&self, tool: u32) -> Cutter {
        let t = self.tools.iter().find(|t| t.number == tool);
        let d = self.diameters.iter().find(|d| d.0 == tool).map_or(t.map_or(6.0, |t| t.diameter), |d| d.1);
        let mut c = Cutter::of(t.filter(|t| (t.diameter - d).abs() < 1e-6), d);
        if self.kind == SimKind::Beam {
            // A beam goes right through; a kerf finer than a cell still marks its cells.
            let cell = self.stock.as_ref().map_or(0.5, |s| s.cell);
            c = Cutter { r: c.r.max(cell * 0.75), corner: 0.0, half_angle: 0.0 };
        }
        c
    }

    /// Cut the stock up to the current time (from the start again when going back).
    fn advance(&mut self) {
        if self.time < self.applied_time - 1e-12 {
            self.stock.clone_from(&self.stock0);
            self.bar.clone_from(&self.bar0);
            self.applied = 0;
            self.applied_time = 0.0;
        }
        let beam = self.kind == SimKind::Beam;
        let n = self.sim.segs.len();
        while self.applied < n {
            let Some(s) = self.sim.segs.get(self.applied).copied() else { break };
            if s.t0 > self.time {
                break;
            }
            let full = s.t1 <= self.time;
            let mut part = s;
            if !full {
                let f = ((self.time - s.t0) / (s.t1 - s.t0).max(1e-12)).clamp(0.0, 1.0);
                part.b = [s.a[0] + (s.b[0] - s.a[0]) * f, s.a[1] + (s.b[1] - s.a[1]) * f, s.a[2] + (s.b[2] - s.a[2]) * f];
            }
            if beam && !s.rapid {
                let bottom = self.stock.as_ref().map_or(-1.0, |st| st.bottom);
                part.a[2] = bottom - 0.01;
                part.b[2] = bottom - 0.01;
            }
            let c = self.cutter(s.tool);
            if let Some(st) = self.stock.as_mut() {
                st.apply(&part, &c);
            }
            if let Some(bar) = self.bar.as_mut() {
                bar.apply(&part);
            }
            self.dirty = true;
            if full {
                self.applied += 1;
            } else {
                break;
            }
        }
        self.applied_time = self.time;
    }

    /// The alarms found so far: (program line, what, where).
    pub fn alarms_now(&self) -> Vec<(usize, String, Vec2)> {
        self.alarms()
    }


    fn alarms(&self) -> Vec<(usize, String, Vec2)> {
        self.stock.as_ref().map(|s| s.alarms.clone()).or_else(|| self.bar.as_ref().map(|b| b.alarms.clone())).unwrap_or_default()
    }
}

/// Moves the simulation on by the frame's time and cuts the stock to it.
pub fn step(app: &mut SolveApp, ctx: &egui::Context) {
    let dt = ctx.input(|i| f64::from(i.stable_dt).min(0.1));
    let Some(st) = app.draft2d.sim.as_mut() else { return };
    if st.playing {
        st.time = (st.time + dt * st.speed / 60.0).min(st.sim.minutes);
        if st.time >= st.sim.minutes {
            st.playing = false;
        }
        ctx.request_repaint();
    }
    st.advance();
}

fn stock_colour(h: f32, bottom: f32) -> Color32 {
    if h >= -0.005 {
        return Color32::from_rgb(150, 160, 172);
    }
    if h <= bottom + 0.002 {
        return Color32::TRANSPARENT;
    }
    let f = (h / bottom).clamp(0.0, 1.0);
    let lerp = |a: f32, b: f32| (a + (b - a) * f) as u8;
    Color32::from_rgb(lerp(200.0, 30.0), lerp(225.0, 90.0), lerp(255.0, 170.0))
}

/// The stock (or the bar) under the drawing, the tool over it.
pub fn draw(app: &mut SolveApp, painter: &egui::Painter, to_screen: &dyn Fn(Vec2) -> Pos2, px_per_mm: f32) {
    let Some(st) = app.draft2d.sim.as_mut() else { return };
    let pos = st.sim.at(st.time);
    if st.material {
        if let Some(stock) = &st.stock {
            if st.dirty || st.texture.is_none() {
                let mut img = egui::ColorImage::new([stock.nx, stock.ny], vec![Color32::TRANSPARENT; stock.nx * stock.ny]);
                for j in 0..stock.ny {
                    for i in 0..stock.nx {
                        let k = j * stock.nx + i;
                        let h = stock.h.get(k).copied().unwrap_or(0.0);
                        // Row 0 of the picture is the top (largest Y).
                        let row = stock.ny - 1 - j;
                        if let Some(px) = img.pixels.get_mut(row * stock.nx + i) {
                            *px = stock_colour(h, stock.bottom as f32);
                        }
                    }
                }
                for a in &stock.alarms {
                    let (i, j) = (((a.2.x - stock.lo.x) / stock.cell) as i64, ((a.2.y - stock.lo.y) / stock.cell) as i64);
                    for dj in -3..=3 {
                        for di in -3..=3 {
                            let (ii, jj) = (i + di, j + dj);
                            if ii >= 0 && jj >= 0 && (ii as usize) < stock.nx && (jj as usize) < stock.ny {
                                let row = stock.ny - 1 - jj as usize;
                                if let Some(px) = img.pixels.get_mut(row * stock.nx + ii as usize) {
                                    *px = Color32::from_rgb(230, 40, 40);
                                }
                            }
                        }
                    }
                }
                let opts = egui::TextureOptions::NEAREST;
                match st.texture.as_mut() {
                    Some(t) => t.set(img, opts),
                    None => st.texture = Some(painter.ctx().load_texture("draft2d_stock", img, opts)),
                }
                st.dirty = false;
            }
            if let Some(t) = &st.texture {
                let hi = stock.lo + Vec2::new(stock.nx as f64 * stock.cell, stock.ny as f64 * stock.cell);
                let r = Rect::from_two_pos(to_screen(stock.lo), to_screen(hi));
                painter.image(t.id(), r, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
            }
        }
        if let Some(bar) = &st.bar {
            // The bar's top half as drawn, its lower half paler (a section through the axis).
            for (i, r) in bar.r.iter().enumerate() {
                let x0 = bar.x0 + i as f64 * bar.cell;
                let x1 = x0 + bar.cell;
                let top = Rect::from_two_pos(to_screen(Vec2::new(x0, 0.0)), to_screen(Vec2::new(x1, *r)));
                let low = Rect::from_two_pos(to_screen(Vec2::new(x0, 0.0)), to_screen(Vec2::new(x1, -*r)));
                painter.rect_filled(top.expand2(vec2(0.3, 0.0)), 0.0, Color32::from_rgb(150, 160, 172));
                painter.rect_filled(low.expand2(vec2(0.3, 0.0)), 0.0, Color32::from_rgb(95, 102, 112));
            }
            let pts: Vec<Pos2> = st.profile.iter().map(|p| to_screen(Vec2::new(p.x, -p.y))).collect();
            if pts.len() > 1 {
                painter.add(egui::Shape::line(pts, Stroke::new(1.0, Color32::from_rgb(80, 220, 120))));
            }
            for a in &bar.alarms {
                painter.circle_filled(to_screen(a.2), 5.0, Color32::from_rgb(230, 40, 40));
            }
        }
    }
    // The tool where it is now, with its holder's outline.
    if let Some((p, i)) = pos {
        let seg = st.sim.segs.get(i).copied();
        let tool = seg.map_or(0, |s| s.tool);
        let c = st.cutter(tool);
        let at = to_screen(Vec2::new(p[0], p[1]));
        let colour = if seg.is_some_and(|s| s.rapid) { Color32::from_rgb(255, 120, 120) } else { Color32::from_rgb(255, 190, 60) };
        if st.kind == SimKind::Lathe {
            // An insert's tip at the point, pointing at the work.
            let s = 14.0;
            painter.add(egui::Shape::convex_polygon(vec![at, at + vec2(s * 0.5, -s), at + vec2(s * 1.2, -s * 0.4)], colour, Stroke::new(1.0, Color32::BLACK)));
        } else {
            let r = (c.r as f32 * px_per_mm).max(3.0);
            painter.circle(at, r, colour.gamma_multiply(0.55), Stroke::new(1.5, colour));
            if let Some(t) = st.tools.iter().find(|t| t.number == tool) {
                let hr = (t.holder_diameter as f32 / 2.0 * px_per_mm).max(r + 2.0);
                painter.circle_stroke(at, hr, Stroke::new(1.0, Color32::from_gray(140)));
            }
        }
    }
}

fn time_text(minutes: f64) -> String {
    let s = (minutes * 60.0).round() as i64;
    format!("{}:{:02}", s / 60, s % 60)
}

/// The controls along the top of the page, the line being run and the alarms.
pub fn controls(app: &mut SolveApp, ui: &mut egui::Ui, canvas: Rect) {
    let Some(st) = app.draft2d.sim.as_mut() else { return };
    let h = 64.0 + 18.0 * st.alarms().len().min(3) as f32;
    let bar = Rect::from_min_size(canvas.min + vec2(8.0, 8.0), vec2((canvas.width() - 16.0).min(760.0), h));
    ui.painter().rect_filled(bar, 6.0, Color32::from_rgba_unmultiplied(18, 22, 28, 235));
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(bar.shrink(6.0)));
    let mut close = false;
    child.horizontal(|ui| {
        if ui.button("⏮").on_hover_text("Back to the start").clicked() {
            st.time = 0.0;
        }
        if ui.button(if st.playing { "⏸" } else { "▶" }).clicked() {
            if st.time >= st.sim.minutes {
                st.time = 0.0;
            }
            st.playing = !st.playing;
        }
        if ui.button("⏭").on_hover_text("To the next line").clicked() {
            let line = st.sim.at(st.time).and_then(|(_, i)| st.sim.segs.get(i)).map_or(0, |s| s.line);
            if let Some(n) = st.sim.segs.iter().find(|s| s.line > line) {
                st.time = n.t0 + 1e-9;
                st.playing = false;
            }
        }
        egui::ComboBox::from_id_salt("sim_speed").width(64.0).selected_text(format!("{}×", st.speed)).show_ui(ui, |ui| {
            for s in [1.0, 5.0, 20.0, 100.0, 500.0, 2000.0] {
                ui.selectable_value(&mut st.speed, s, format!("{s}×"));
            }
        });
        let total = st.sim.minutes.max(1e-9);
        let mut t = st.time;
        let w = (ui.available_width() - 260.0).max(80.0);
        ui.spacing_mut().slider_width = w;
        if ui.add(egui::Slider::new(&mut t, 0.0..=total).show_value(false)).changed() {
            st.time = t;
            st.playing = false;
        }
        ui.label(format!("{} / {}", time_text(st.time), time_text(total)));
        ui.checkbox(&mut st.material, "Material");
        ui.checkbox(&mut st.view3d, "3D");
        if ui.button("✕").on_hover_text("End the simulation").clicked() {
            close = true;
        }
    });
    if let Some((p, i)) = st.sim.at(st.time)
        && let Some(s) = st.sim.segs.get(i).copied()
    {
        let text = st.sim.lines.get(s.line).cloned().unwrap_or_default();
        let pos = if st.kind == SimKind::Lathe {
            format!("X{:.3} Z{:.3}", p[1] * 2.0, p[0])
        } else {
            format!("X{:.3} Y{:.3} Z{:.3}", p[0], p[1], p[2])
        };
        let feed = if s.rapid { "rapid".to_string() } else { format!("F{:.0}", s.feed) };
        child.horizontal(|ui| {
            ui.label(egui::RichText::new(format!("N{:<4} {}", s.line + 1, text)).monospace().color(Color32::from_rgb(255, 225, 120)));
            ui.label(egui::RichText::new(format!("   T{}  S{:.0}  {feed}  {pos}", s.tool, s.rpm)).monospace().color(Color32::from_gray(200)));
        });
    }
    let alarms = st.alarms();
    if alarms.is_empty() {
        child.label(egui::RichText::new("No alarms so far").small().color(Color32::from_rgb(120, 210, 140)));
    }
    let mut jump = None;
    for (line, what, _) in alarms.iter().take(3) {
        if child.link(egui::RichText::new(format!("⚠ line {}: {what}", line + 1)).color(Color32::from_rgb(255, 110, 110)).small()).clicked() {
            jump = Some(*line);
        }
    }
    if alarms.len() > 3 {
        child.label(egui::RichText::new(format!("… {} more", alarms.len() - 3)).small());
    }
    if let Some(l) = jump
        && let Some(s) = st.sim.segs.iter().find(|s| s.line == l)
    {
        st.time = s.t1;
        st.playing = false;
    }
    if close {
        app.draft2d.sim = None;
    }
}

/// A triangle to draw: corners and colour.
type Tri = ([[f64; 3]; 3], Color32);

const LIGHT: [f64; 3] = [0.35, -0.55, 0.76];

/// The colour of a face lit from above and in front.
fn shade(a: [f64; 3], b: [f64; 3], c: [f64; 3], base: [f32; 3]) -> Color32 {
    let u = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
    let v = [c[0] - a[0], c[1] - a[1], c[2] - a[2]];
    let n = [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]];
    let nl = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt().max(1e-12);
    let ll = (LIGHT[0] * LIGHT[0] + LIGHT[1] * LIGHT[1] + LIGHT[2] * LIGHT[2]).sqrt();
    let k = ((n[0] * LIGHT[0] + n[1] * LIGHT[1] + n[2] * LIGHT[2]) / (nl * ll)).abs() as f32 * 0.7 + 0.3;
    Color32::from_rgb((base[0] * k).min(255.0) as u8, (base[1] * k).min(255.0) as u8, (base[2] * k).min(255.0) as u8)
}

fn quad(out: &mut Vec<Tri>, a: [f64; 3], b: [f64; 3], c: [f64; 3], d: [f64; 3], base: [f32; 3]) {
    out.push(([a, b, c], shade(a, b, c, base)));
    out.push(([a, c, d], shade(a, c, d, base)));
}

/// A box from `lo` to `hi`.
fn cuboid(out: &mut Vec<Tri>, lo: [f64; 3], hi: [f64; 3], base: [f32; 3]) {
    let p = |x: usize, y: usize, z: usize| [if x == 0 { lo[0] } else { hi[0] }, if y == 0 { lo[1] } else { hi[1] }, if z == 0 { lo[2] } else { hi[2] }];
    for (a, b, c, d) in [
        (p(0, 0, 0), p(1, 0, 0), p(1, 1, 0), p(0, 1, 0)),
        (p(0, 0, 1), p(1, 0, 1), p(1, 1, 1), p(0, 1, 1)),
        (p(0, 0, 0), p(1, 0, 0), p(1, 0, 1), p(0, 0, 1)),
        (p(0, 1, 0), p(1, 1, 0), p(1, 1, 1), p(0, 1, 1)),
        (p(0, 0, 0), p(0, 1, 0), p(0, 1, 1), p(0, 0, 1)),
        (p(1, 0, 0), p(1, 1, 0), p(1, 1, 1), p(1, 0, 1)),
    ] {
        quad(out, a, b, c, d, base);
    }
}

/// A cylinder along `axis` (0 X, 2 Z) from `base`, `len` long; `stripes`: (count, turn, helix
/// angle) paints that many flutes darker, turned by `turn` radians.
fn cylinder(out: &mut Vec<Tri>, base: [f64; 3], axis: usize, r0: f64, r1: f64, len: f64, colour: [f32; 3], stripes: Option<(u32, f64, f64)>) {
    let n = 28;
    let rings = if stripes.is_some() { 8 } else { 1 };
    let point = |a: f64, t: f64| {
        let r = r0 + (r1 - r0) * t;
        let (c, s) = (a.cos() * r, a.sin() * r);
        if axis == 0 { [base[0] + len * t, base[1] + c, base[2] + s] } else { [base[0] + c, base[1] + s, base[2] + len * t] }
    };
    let tau = std::f64::consts::TAU;
    for ring in 0..rings {
        let (t0, t1) = (ring as f64 / rings as f64, (ring + 1) as f64 / rings as f64);
        for k in 0..n {
            let (a0, a1) = (tau * k as f64 / n as f64, tau * (k + 1) as f64 / n as f64);
            let mut col = colour;
            if let Some((flutes, turn, helix)) = stripes
                && flutes > 0
            {
                // Where this facet sits round the tool, twisted up the flute length.
                let twist = len * (t0 + t1) / 2.0 * helix.tan() / r0.max(0.1);
                let pitch = tau / f64::from(flutes);
                let at = ((a0 + a1) / 2.0 + turn + twist).rem_euclid(pitch) / pitch;
                if at < 0.38 {
                    col = [colour[0] * 0.45, colour[1] * 0.45, colour[2] * 0.5];
                }
            }
            quad(out, point(a0, t0), point(a1, t0), point(a1, t1), point(a0, t1), col);
        }
    }
    // The ends.
    let c0 = base;
    let c1 = if axis == 0 { [base[0] + len, base[1], base[2]] } else { [base[0], base[1], base[2] + len] };
    for k in 0..n {
        let (a0, a1) = (tau * k as f64 / n as f64, tau * (k + 1) as f64 / n as f64);
        let (p0, p1) = (point(a0, 0.0), point(a1, 0.0));
        out.push(([c0, p0, p1], shade(c0, p0, p1, colour)));
        let (q0, q1) = (point(a0, 1.0), point(a1, 1.0));
        out.push(([c1, q0, q1], shade(c1, q0, q1, colour)));
    }
}

/// A little pseudo-random number in [0, 1) from a seed.
fn hash(n: u64) -> f64 {
    let mut x = n.wrapping_mul(0x9E37_79B9_7F4A_7C15);
    x ^= x >> 29;
    x = x.wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x ^= x >> 32;
    (x % 10_000) as f64 / 10_000.0
}

/// The 3D view: the machine (table, column and head; a lathe's chuck and turret; a cutting
/// table's gantry), the stock as it is being cut, the tool turning in its holder, and chips
/// flying where it cuts, seen from the angles and closeness set on the controls.
pub fn draw_3d(app: &mut SolveApp, ui: &mut egui::Ui, rect: Rect) {
    let Some(st) = app.draft2d.sim.as_mut() else { return };
    if !st.view3d {
        return;
    }
    let wall = ui.input(|i| i.time);
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 0.0, Color32::from_rgb(30, 35, 43));
    // Turn, tilt and closeness on the right.
    for (k, (value, range, tip, log)) in
        [(&mut st.zoom, 1.0..=16.0, "Closer: follow the tool", true), (&mut st.yaw, -180.0..=180.0, "Turn", false), (&mut st.pitch, 5.0..=89.0, "Tilt", false)].into_iter().enumerate()
    {
        let r = Rect::from_min_size(pos2(rect.max.x - 150.0 + 48.0 * k as f32, rect.min.y + 96.0), vec2(40.0, (rect.height() - 120.0).max(60.0)));
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(r));
        child.spacing_mut().slider_width = (r.height() - 30.0).max(40.0);
        child.add(egui::Slider::new(value, range).vertical().logarithmic(log).show_value(false)).on_hover_text(tip);
    }
    let (yaw, pitch) = (st.yaw.to_radians(), st.pitch.to_radians());
    let view = |p: [f64; 3]| {
        let (s, c) = yaw.sin_cos();
        let (x, y) = (p[0] * c - p[1] * s, p[0] * s + p[1] * c);
        let (sp, cp) = pitch.sin_cos();
        (x, y * cp + p[2] * sp, -y * sp + p[2] * cp)
    };
    let pos = st.sim.at(st.time);
    let seg = pos.and_then(|(_, i)| st.sim.segs.get(i).copied());
    let tool_no = seg.map_or(0, |s| s.tool);
    let tool = st.tools.iter().find(|t| t.number == tool_no).cloned();
    let cutter = st.cutter(tool_no);
    let rpm = seg.map_or(0.0, |s| s.rpm);
    // Drawn in layers: the machine behind, then the stock, then the tool and head, then chips.
    let (mut back, mut work, mut front, mut chips): (Vec<Tri>, Vec<Tri>, Vec<Tri>, Vec<Tri>) = Default::default();
    let metal = [178.0f32, 188.0, 200.0];
    let cut = [120.0f32, 172.0, 236.0];
    let paint = [62.0f32, 120.0, 98.0];
    let iron = [92.0f32, 98.0, 108.0];
    let tool_col = [236.0f32, 186.0, 70.0];
    // What the view is fitted round.
    let (mut flo, mut fhi) = ((f64::INFINITY, f64::INFINITY), (f64::NEG_INFINITY, f64::NEG_INFINITY));
    let mut grow = |p: [f64; 3]| {
        let (x, y, _) = view(p);
        flo = (flo.0.min(x), flo.1.min(y));
        fhi = (fhi.0.max(x), fhi.1.max(y));
    };
    // The spin shown: the real speed is far too fast to see, so it turns once a second for
    // every 3000 rpm (the real speed is written on the controls).
    let turn = wall * std::f64::consts::TAU * (rpm / 3000.0);
    let cutting = seg.is_some_and(|s| !s.rapid);
    if let Some(stock) = &st.stock {
        let (x0, y0) = (stock.lo.x, stock.lo.y);
        let (x1, y1) = (x0 + stock.nx as f64 * stock.cell, y0 + stock.ny as f64 * stock.cell);
        let zb = stock.bottom;
        let (w, d) = (x1 - x0, y1 - y0);
        // The machine: a table under the stock with T-slots, a column behind, the head on it.
        let (tx0, tx1, ty0, ty1) = (x0 - 0.35 * w - 40.0, x1 + 0.35 * w + 40.0, y0 - 0.2 * d - 30.0, y1 + 0.2 * d + 30.0);
        let tz = zb - 35.0;
        if st.kind == SimKind::Beam {
            // A cutting table: slats under the sheet, rails and a gantry across.
            cuboid(&mut back, [tx0, ty0, tz - 60.0], [tx1, ty1, tz], iron);
            let slats = 14;
            for k in 0..=slats {
                let x = tx0 + (tx1 - tx0) * k as f64 / slats as f64;
                cuboid(&mut back, [x - 1.5, ty0, tz], [x + 1.5, ty1, zb], [70.0, 74.0, 80.0]);
            }
            for y in [ty0 - 25.0, ty1 + 5.0] {
                cuboid(&mut back, [tx0, y, tz], [tx1, y + 20.0, tz + 40.0], paint);
            }
            if let Some((p, _)) = pos {
                cuboid(&mut front, [p[0] - 30.0, ty0 - 25.0, 90.0], [p[0] + 30.0, ty1 + 25.0, 130.0], paint);
                cuboid(&mut front, [p[0] - 22.0, p[1] - 22.0, 20.0], [p[0] + 22.0, p[1] + 22.0, 90.0], [220.0, 225.0, 230.0]);
                cylinder(&mut front, [p[0], p[1], 2.0], 2, 3.0, 9.0, 18.0, [190.0, 150.0, 70.0], None);
                if cutting {
                    // The beam and sparks under the sheet.
                    for k in 0..18u64 {
                        let seed = (wall * 30.0) as u64 * 97 + k;
                        let (a, r, z) = (hash(seed) * std::f64::consts::TAU, 2.0 + hash(seed + 7) * 10.0, zb - 2.0 - hash(seed + 13) * 25.0);
                        let c = [p[0] + a.cos() * r, p[1] + a.sin() * r, z];
                        chips.push(([c, [c[0] + 1.2, c[1], c[2] - 2.5], [c[0], c[1] + 1.2, c[2] - 2.5]], Color32::from_rgb(255, 170 + (hash(seed + 3) * 80.0) as u8, 60)));
                    }
                }
            }
        } else {
            cuboid(&mut back, [tx0, ty0, tz - 60.0], [tx1, ty1, tz], iron);
            cuboid(&mut back, [tx0, ty0, tz], [tx1, ty1, tz + 1.0], [150.0, 156.0, 166.0]);
            let slots = 5;
            for k in 1..slots {
                let y = ty0 + (ty1 - ty0) * k as f64 / slots as f64;
                cuboid(&mut back, [tx0, y - 6.0, tz + 1.0], [tx1, y + 6.0, tz + 1.2], [40.0, 44.0, 50.0]);
            }
            // Clamps holding the block down on two sides.
            for (cx, sy) in [(x0 + 0.25 * w, y0 - 14.0), (x0 + 0.75 * w, y0 - 14.0), (x0 + 0.25 * w, y1 + 2.0), (x0 + 0.75 * w, y1 + 2.0)] {
                cuboid(&mut back, [cx - 12.0, sy, tz + 1.0], [cx + 12.0, sy + 12.0, 6.0], [60.0, 64.0, 72.0]);
            }
            // The column behind and the head on it, at the tool.
            let cy0 = ty1 + 40.0;
            // See-through, so the work under them stays in view.
            let mut column = Vec::new();
            cuboid(&mut column, [(tx0 + tx1) / 2.0 - 160.0, cy0, tz - 60.0], [(tx0 + tx1) / 2.0 + 160.0, cy0 + 220.0, 520.0], paint);
            back.extend(column.into_iter().map(|(t, c)| (t, c.gamma_multiply(0.55))));
            if let Some((p, _)) = pos {
                let stick = tool.as_ref().map_or(30.0, |t| t.stickout);
                let (hd, hl) = tool.as_ref().map_or((50.0, 60.0), |t| (t.holder_diameter, t.holder_length));
                // The tool, its flutes turning, and the holder with its taper and flange.
                let flutes = tool.as_ref().map_or(2, |t| t.flutes);
                let flute_len = tool.as_ref().map_or(stick, |t| t.flute_length.min(stick));
                cylinder(&mut front, [p[0], p[1], p[2]], 2, cutter.r, cutter.r, flute_len, tool_col, Some((flutes, turn, 30f64.to_radians())));
                cylinder(&mut front, [p[0], p[1], p[2] + flute_len], 2, cutter.r * 0.92, cutter.r * 0.92, stick - flute_len, [205.0, 208.0, 214.0], None);
                let hz = p[2] + stick;
                cylinder(&mut front, [p[0], p[1], hz], 2, cutter.r + 6.0, hd / 2.0, hl * 0.6, [120.0, 125.0, 135.0], None);
                cylinder(&mut front, [p[0], p[1], hz + hl * 0.6], 2, hd / 2.0 + 8.0, hd / 2.0 + 8.0, 14.0, [85.0, 90.0, 100.0], None);
                // The spindle nose and the head reaching from the column.
                let nz = hz + hl * 0.6 + 14.0;
                cylinder(&mut front, [p[0], p[1], nz], 2, hd / 2.0 + 18.0, hd / 2.0 + 18.0, 60.0, [215.0, 218.0, 224.0], None);
                if st.zoom < 3.0 {
                    let mut head = Vec::new();
                    cuboid(&mut head, [p[0] - 95.0, p[1] - 85.0, nz + 60.0], [p[0] + 95.0, cy0, nz + 300.0], paint);
                    front.extend(head.into_iter().map(|(t, c)| (t, c.gamma_multiply(0.45))));
                }
                if cutting && p[2] < 0.3 {
                    // Chips thrown off the cutting edges.
                    for k in 0..26u64 {
                        let seed = (wall * 24.0) as u64 * 131 + k;
                        let a = hash(seed) * std::f64::consts::TAU;
                        let r = cutter.r + 1.0 + hash(seed + 5) * (6.0 + cutter.r);
                        let z = p[2].max(-1.0) + hash(seed + 11) * 8.0;
                        let c = [p[0] + a.cos() * r, p[1] + a.sin() * r, z];
                        let s = 0.3 + hash(seed + 17) * 0.6;
                        let col = if hash(seed + 23) < 0.5 { Color32::from_rgb(220, 226, 236) } else { Color32::from_rgb(200, 160, 90) };
                        chips.push(([c, [c[0] + s, c[1] + s * 0.4, c[2] + s * 0.3], [c[0] - s * 0.3, c[1] + s, c[2] + s * 0.6]], col));
                    }
                }
            }
        }
        // The fit: the table (whole) or round the tool (close).
        for p in [[tx0, ty0, tz], [tx1, ty0, tz], [tx1, ty1, tz], [tx0, ty1, tz], [tx0, ty0, 60.0], [tx1, ty1, 60.0]] {
            grow(p);
        }
        // The stock: close up only the cells round the tool, as fine as they are; else at most
        // about 150 cells a side.
        let (mut i0, mut i1, mut j0, mut j1) = (0usize, stock.nx, 0usize, stock.ny);
        if st.zoom > 1.5
            && let Some((p, _)) = pos
        {
            let half = (tx1 - tx0).max(ty1 - ty0) / st.zoom * 0.7;
            let (ci, cj, hc) = (((p[0] - x0) / stock.cell) as i64, ((p[1] - y0) / stock.cell) as i64, (half / stock.cell) as i64);
            i0 = (ci - hc).clamp(0, stock.nx as i64) as usize;
            i1 = (ci + hc).clamp(0, stock.nx as i64) as usize;
            j0 = (cj - hc).clamp(0, stock.ny as i64) as usize;
            j1 = (cj + hc).clamp(0, stock.ny as i64) as usize;
        }
        let step = ((i1.saturating_sub(i0)).max(j1.saturating_sub(j0)) / 150).max(1);
        let (gx, gy) = ((i1.saturating_sub(i0)).div_ceil(step) + 1, (j1.saturating_sub(j0)).div_ceil(step) + 1);
        let cell_at = |gi: usize, gj: usize| ((i0 + gi * step).min(stock.nx - 1), (j0 + gj * step).min(stock.ny - 1));
        let at = |gi: usize, gj: usize| -> [f64; 3] {
            let (i, j) = cell_at(gi, gj);
            let h = f64::from(stock.h.get(j * stock.nx + i).copied().unwrap_or(0.0)).max(zb);
            [stock.lo.x + (i as f64 + 0.5) * stock.cell, stock.lo.y + (j as f64 + 0.5) * stock.cell, h]
        };
        for gj in 0..gy.saturating_sub(1) {
            for gi in 0..gx.saturating_sub(1) {
                let (a, b, c, dd) = (at(gi, gj), at(gi + 1, gj), at(gi + 1, gj + 1), at(gi, gj + 1));
                let lowest = a[2].min(b[2]).min(c[2]).min(dd[2]);
                if a[2].max(b[2]).max(c[2]).max(dd[2]) <= zb + 0.01 {
                    continue;
                }
                let base = if lowest < -0.01 {
                    let f = (lowest / zb).clamp(0.0, 1.0) as f32;
                    [cut[0] - 50.0 * f, cut[1] - 40.0 * f, cut[2] - 10.0 * f]
                } else {
                    metal
                };
                quad(&mut work, a, b, c, dd, base);
            }
        }
        if st.zoom <= 1.5 {
            for (a, b) in [([x0, y0], [x1, y0]), ([x1, y0], [x1, y1]), ([x1, y1], [x0, y1]), ([x0, y1], [x0, y0])] {
                quad(&mut work, [a[0], a[1], zb], [b[0], b[1], zb], [b[0], b[1], 0.0], [a[0], a[1], 0.0], metal);
            }
        }
    }
    if let Some(bar) = &st.bar {
        let r_max = bar.r.iter().copied().fold(1.0, f64::max);
        let x0 = bar.x0;
        let x1 = x0 + bar.r.len() as f64 * bar.cell;
        // The lathe: bed, headstock, the chuck and its jaws gripping the bar, the turret.
        let bed_z = -r_max * 2.2 - 40.0;
        cuboid(&mut back, [x0 - 160.0, -r_max * 2.5 - 60.0, bed_z - 50.0], [x1 + 140.0, r_max * 3.0 + 80.0, bed_z], iron);
        cuboid(&mut back, [x0 - 160.0, -r_max * 2.5 - 40.0, bed_z], [x0 - 60.0, r_max * 2.5 + 40.0, r_max * 2.5 + 40.0], paint);
        let spin = wall * std::f64::consts::TAU * (rpm / 3000.0);
        cylinder(&mut back, [x0 - 60.0, 0.0, 0.0], 0, r_max * 1.9 + 10.0, r_max * 1.9 + 10.0, 50.0, [120.0, 126.0, 136.0], Some((3, spin, 0.0)));
        for k in 0..3 {
            let a = spin + std::f64::consts::TAU * f64::from(k) / 3.0;
            let (c, s) = (a.cos(), a.sin());
            let mid = [x0 - 5.0, c * (r_max + 8.0), s * (r_max + 8.0)];
            cuboid(&mut back, [mid[0] - 15.0, mid[1] - 7.0, mid[2] - 7.0], [mid[0] + 15.0, mid[1] + 7.0, mid[2] + 7.0], [70.0, 74.0, 82.0]);
        }
        for p in [[x0 - 160.0, -r_max * 2.5 - 60.0, bed_z], [x1 + 140.0, r_max * 3.0 + 80.0, bed_z], [x0, 0.0, r_max * 2.5 + 40.0]] {
            grow(p);
        }
        // The bar turned round its axis, its surface streaked as it spins.
        let n_round = 40;
        let step = (bar.r.len() / 180).max(1);
        let idx: Vec<usize> = (0..bar.r.len()).step_by(step).chain(std::iter::once(bar.r.len() - 1)).collect();
        let ring = |x: f64, r: f64, k: usize| {
            let a = std::f64::consts::TAU * k as f64 / n_round as f64;
            [x, r * a.cos(), r * a.sin()]
        };
        for w in idx.windows(2) {
            let (i, j) = (w[0], w[1]);
            let (xa, xb) = (x0 + i as f64 * bar.cell, x0 + (j + 1) as f64 * bar.cell);
            let (ra, rb) = (bar.r.get(i).copied().unwrap_or(0.0), bar.r.get(j).copied().unwrap_or(0.0));
            for k in 0..n_round {
                let shine = if (k + (spin * 6.0) as usize).is_multiple_of(10) { 1.12 } else { 1.0 };
                let col = [metal[0] * shine, metal[1] * shine, metal[2] * shine];
                quad(&mut work, ring(xa, ra, k), ring(xb, rb, k), ring(xb, rb, k + 1), ring(xa, ra, k + 1), col);
                // Steps between radii as flat rings.
                if (ra - rb).abs() > 1e-6 {
                    quad(&mut work, ring(xb, ra, k), ring(xb, rb, k), ring(xb, rb, k + 1), ring(xb, ra, k + 1), col);
                }
            }
        }
        if let Some((p, _)) = pos {
            // The insert at the point, its holder and the turret above (on the radius side).
            let tip = [p[0], p[1], 0.0];
            let s = 8.0;
            front.push(([tip, [tip[0] + s * 0.4, tip[1] + s, -2.0], [tip[0] + s * 1.2, tip[1] + s * 0.4, -2.0]], Color32::from_rgb(240, 200, 80)));
            front.push(([tip, [tip[0] + s * 0.4, tip[1] + s, 2.0], [tip[0] + s * 1.2, tip[1] + s * 0.4, 2.0]], Color32::from_rgb(210, 170, 60)));
            cuboid(&mut front, [tip[0] + 2.0, tip[1] + 5.0, -10.0], [tip[0] + 22.0, tip[1] + 90.0, 10.0], [90.0, 95.0, 105.0]);
            cuboid(&mut front, [tip[0] - 40.0, tip[1] + 90.0, -60.0], [tip[0] + 80.0, tip[1] + 170.0, 60.0], paint);
            if cutting {
                for k in 0..22u64 {
                    let seed = (wall * 24.0) as u64 * 131 + k;
                    let a = hash(seed) * std::f64::consts::TAU;
                    let r = 2.0 + hash(seed + 5) * 14.0;
                    let c = [p[0] + 3.0 + a.cos() * r * 0.5, p[1] + 2.0 + hash(seed + 9) * 12.0, a.sin() * r];
                    let sz = 0.8 + hash(seed + 17) * 1.6;
                    chips.push(([c, [c[0] + sz, c[1] + sz * 0.5, c[2]], [c[0], c[1] + sz, c[2] + sz * 0.7]], Color32::from_rgb(120, 150, 210)));
                }
            }
        }
    }
    let total = back.len() + work.len() + front.len() + chips.len();
    if total == 0 || !flo.0.is_finite() {
        return;
    }
    // Scale to fit (fixed by the machine, so it does not jump), closer by the zoom, and close up
    // centred on the tool.
    let inner = rect.shrink2(vec2(90.0, 100.0));
    let base_scale = (f64::from(inner.width()) / (fhi.0 - flo.0).max(1e-6)).min(f64::from(inner.height()) / (fhi.1 - flo.1).max(1e-6));
    let scale = (base_scale * st.zoom) as f32;
    let mid = match pos {
        Some((p, _)) if st.zoom > 1.5 => {
            let (x, y, _) = view(p);
            (x, y)
        }
        _ => ((flo.0 + fhi.0) / 2.0, (flo.1 + fhi.1) / 2.0),
    };
    let to = |p: (f64, f64)| pos2(inner.center().x + ((p.0 - mid.0) as f32) * scale, inner.center().y + 40.0 - ((p.1 - mid.1) as f32) * scale);
    let mut mesh = egui::Mesh::default();
    let add = |list: &Vec<Tri>, mesh: &mut egui::Mesh| {
        let mut keyed: Vec<(f64, [(f64, f64); 3], Color32)> = list
            .iter()
            .map(|(t, c)| {
                let v = [view(t[0]), view(t[1]), view(t[2])];
                ((v[0].2 + v[1].2 + v[2].2) / 3.0, [(v[0].0, v[0].1), (v[1].0, v[1].1), (v[2].0, v[2].1)], *c)
            })
            .collect();
        keyed.sort_by(|a, b| a.0.total_cmp(&b.0));
        for (_, t, colour) in keyed.iter().take(400_000) {
            let b = mesh.vertices.len() as u32;
            for p in t {
                mesh.colored_vertex(to(*p), *colour);
            }
            mesh.add_triangle(b, b + 1, b + 2);
        }
    };
    add(&back, &mut mesh);
    add(&work, &mut mesh);
    add(&front, &mut mesh);
    add(&chips, &mut mesh);
    painter.add(egui::Shape::mesh(mesh));
    // What the spindle really does.
    if rpm > 0.0 {
        painter.text(
            pos2(rect.min.x + 14.0, rect.max.y - 14.0),
            egui::Align2::LEFT_BOTTOM,
            format!("Spindle {rpm:.0} rpm (shown slowed)   {}", if cutting { "cutting" } else { "rapid" }),
            egui::FontId::monospace(13.0),
            Color32::from_gray(210),
        );
    }
    ui.ctx().request_repaint();
}
