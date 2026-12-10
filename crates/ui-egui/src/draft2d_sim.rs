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

/// The 3D view: the stock (a height map, or the bar turned round its axis) shaded, the tool and
/// its holder, seen from the angles set on the controls.
pub fn draw_3d(app: &mut SolveApp, ui: &mut egui::Ui, rect: Rect) {
    let Some(st) = app.draft2d.sim.as_mut() else { return };
    if !st.view3d {
        return;
    }
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 0.0, Color32::from_rgb(28, 33, 40));
    // Turn and tilt sliders on the right.
    let side = Rect::from_min_size(pos2(rect.max.x - 52.0, rect.min.y + 90.0), vec2(44.0, (rect.height() - 110.0).max(60.0)));
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(side));
    child.spacing_mut().slider_width = (side.height() / 2.0 - 30.0).max(40.0);
    child.add(egui::Slider::new(&mut st.yaw, -180.0..=180.0).vertical().show_value(false)).on_hover_text("Turn");
    child.add(egui::Slider::new(&mut st.pitch, 5.0..=89.0).vertical().show_value(false)).on_hover_text("Tilt");
    let (yaw, pitch) = (st.yaw.to_radians(), st.pitch.to_radians());
    // World to view: turn round Z, then tilt; x right, y up on the screen, d the depth (towards the eye).
    let view = |p: [f64; 3]| {
        let (s, c) = yaw.sin_cos();
        let (x, y) = (p[0] * c - p[1] * s, p[0] * s + p[1] * c);
        let (sp, cp) = pitch.sin_cos();
        let sy = y * cp + p[2] * sp;
        let d = -y * sp + p[2] * cp;
        (x, sy, d)
    };
    // Triangles: corners and colour.
    let mut tris: Vec<([[f64; 3]; 3], Color32)> = Vec::new();
    let light = [0.4f64, -0.5, 0.75];
    let ln = (light[0] * light[0] + light[1] * light[1] + light[2] * light[2]).sqrt();
    let shade = |a: [f64; 3], b: [f64; 3], c: [f64; 3], base: [f32; 3]| {
        let u = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
        let v = [c[0] - a[0], c[1] - a[1], c[2] - a[2]];
        let n = [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]];
        let nl = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt().max(1e-12);
        let k = ((n[0] * light[0] + n[1] * light[1] + n[2] * light[2]) / (nl * ln)).abs() as f32 * 0.75 + 0.25;
        Color32::from_rgb((base[0] * k) as u8, (base[1] * k) as u8, (base[2] * k) as u8)
    };
    let metal = [175.0f32, 185.0, 198.0];
    let cut = [120.0f32, 170.0, 235.0];
    let pos = st.sim.at(st.time);
    if let Some(stock) = &st.stock {
        // At most about 140 cells a side.
        let step = (stock.nx.max(stock.ny) / 140).max(1);
        let (gx, gy) = (stock.nx.div_ceil(step), stock.ny.div_ceil(step));
        let hgt = |gi: usize, gj: usize| -> f64 {
            let (i, j) = ((gi * step).min(stock.nx - 1), (gj * step).min(stock.ny - 1));
            f64::from(stock.h.get(j * stock.nx + i).copied().unwrap_or(0.0)).max(stock.bottom)
        };
        let at = |gi: usize, gj: usize| -> [f64; 3] {
            let x = stock.lo.x + (gi * step) as f64 * stock.cell;
            let y = stock.lo.y + (gj * step) as f64 * stock.cell;
            [x, y, hgt(gi, gj)]
        };
        for gj in 0..gy.saturating_sub(1) {
            for gi in 0..gx.saturating_sub(1) {
                let (a, b, c, d) = (at(gi, gj), at(gi + 1, gj), at(gi + 1, gj + 1), at(gi, gj + 1));
                let lowest = a[2].min(b[2]).min(c[2]).min(d[2]);
                let through = a[2].max(b[2]).max(c[2]).max(d[2]) <= stock.bottom + 0.01;
                if through {
                    continue;
                }
                let base = if lowest < -0.01 { cut } else { metal };
                tris.push(([a, b, c], shade(a, b, c, base)));
                tris.push(([a, c, d], shade(a, c, d, base)));
            }
        }
        // The block's sides.
        let (x0, y0) = (stock.lo.x, stock.lo.y);
        let (x1, y1) = (x0 + stock.nx as f64 * stock.cell, y0 + stock.ny as f64 * stock.cell);
        let zb = stock.bottom;
        for (a, b) in [([x0, y0], [x1, y0]), ([x1, y0], [x1, y1]), ([x1, y1], [x0, y1]), ([x0, y1], [x0, y0])] {
            let (p, q, r, s) = ([a[0], a[1], zb], [b[0], b[1], zb], [b[0], b[1], 0.0], [a[0], a[1], 0.0]);
            tris.push(([p, q, r], shade(p, q, r, metal)));
            tris.push(([p, r, s], shade(p, r, s, metal)));
        }
    }
    if let Some(bar) = &st.bar {
        // The bar turned round its axis (the page's X), in 36 steps round.
        let n_round = 36;
        let step = (bar.r.len() / 160).max(1);
        let ring = |x: f64, r: f64, k: usize| {
            let a = std::f64::consts::TAU * k as f64 / n_round as f64;
            [x, r * a.cos(), r * a.sin()]
        };
        let idx: Vec<usize> = (0..bar.r.len()).step_by(step).collect();
        for w in idx.windows(2) {
            let (i, j) = (w[0], w[1]);
            let (xa, xb) = (bar.x0 + i as f64 * bar.cell, bar.x0 + j as f64 * bar.cell);
            let (ra, rb) = (bar.r.get(i).copied().unwrap_or(0.0), bar.r.get(j).copied().unwrap_or(0.0));
            for k in 0..n_round {
                let (a, b, c, d) = (ring(xa, ra, k), ring(xb, rb, k), ring(xb, rb, k + 1), ring(xa, ra, k + 1));
                tris.push(([a, b, c], shade(a, b, c, metal)));
                tris.push(([a, c, d], shade(a, c, d, metal)));
            }
        }
    }
    // The tool (a cylinder of its diameter and length out of the holder) and the holder above it.
    if let Some((p, i)) = pos {
        let tool = st.sim.segs.get(i).map_or(0, |s| s.tool);
        let t = st.tools.iter().find(|t| t.number == tool).cloned();
        let c = st.cutter(tool);
        let cyl = |tris: &mut Vec<([[f64; 3]; 3], Color32)>, base: [f64; 3], r: f64, h: f64, colour: [f32; 3]| {
            let n = 20;
            for k in 0..n {
                let (a0, a1) = (std::f64::consts::TAU * k as f64 / n as f64, std::f64::consts::TAU * (k + 1) as f64 / n as f64);
                let q = |a: f64, z: f64| [base[0] + r * a.cos(), base[1] + r * a.sin(), base[2] + z];
                let (p0, p1, p2, p3) = (q(a0, 0.0), q(a1, 0.0), q(a1, h), q(a0, h));
                tris.push(([p0, p1, p2], shade(p0, p1, p2, colour)));
                tris.push(([p0, p2, p3], shade(p0, p2, p3, colour)));
            }
        };
        if st.kind == SimKind::Lathe {
            let tip = [p[0], p[1], 0.0];
            let s = 6.0;
            let (a, b, cc) = (tip, [tip[0] + s * 0.5, tip[1] + s, 0.0], [tip[0] + s * 1.2, tip[1] + s * 0.4, 0.0]);
            tris.push(([a, b, cc], Color32::from_rgb(255, 190, 60)));
        } else {
            let stick = t.as_ref().map_or(30.0, |t| t.stickout);
            cyl(&mut tris, [p[0], p[1], p[2]], c.r, stick, [255.0, 190.0, 60.0]);
            if let Some(t) = &t {
                cyl(&mut tris, [p[0], p[1], p[2] + stick], t.holder_diameter / 2.0, t.holder_length, [110.0, 115.0, 125.0]);
            }
        }
    }
    if tris.is_empty() {
        return;
    }
    // Fit to the view and draw back to front.
    let mut lo = (f64::INFINITY, f64::INFINITY);
    let mut hi = (f64::NEG_INFINITY, f64::NEG_INFINITY);
    let mut keyed: Vec<(f64, [(f64, f64); 3], Color32)> = Vec::with_capacity(tris.len());
    for (t, colour) in &tris {
        let v = [view(t[0]), view(t[1]), view(t[2])];
        for (x, y, _) in v {
            lo = (lo.0.min(x), lo.1.min(y));
            hi = (hi.0.max(x), hi.1.max(y));
        }
        keyed.push(((v[0].2 + v[1].2 + v[2].2) / 3.0, [(v[0].0, v[0].1), (v[1].0, v[1].1), (v[2].0, v[2].1)], *colour));
    }
    keyed.sort_by(|a, b| a.0.total_cmp(&b.0));
    let inner = rect.shrink2(vec2(70.0, 100.0));
    let scale = ((f64::from(inner.width()) / (hi.0 - lo.0).max(1e-6)).min(f64::from(inner.height()) / (hi.1 - lo.1).max(1e-6))) as f32;
    let mid = ((lo.0 + hi.0) / 2.0, (lo.1 + hi.1) / 2.0);
    let to = |p: (f64, f64)| pos2(inner.center().x + ((p.0 - mid.0) as f32) * scale, inner.center().y - ((p.1 - mid.1) as f32) * scale);
    let mut mesh = egui::Mesh::default();
    for (_, t, colour) in keyed.iter().take(400_000) {
        let base = mesh.vertices.len() as u32;
        for p in t {
            mesh.colored_vertex(to(*p), *colour);
        }
        mesh.add_triangle(base, base + 1, base + 2);
    }
    painter.add(egui::Shape::mesh(mesh));
}
