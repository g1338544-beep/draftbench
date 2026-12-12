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
    /// Draw the machine's spindle head over the holder (off to see the part from above).
    pub head: bool,
    /// 3D view: turned round Z and tilted (degrees).
    pub yaw: f64,
    pub pitch: f64,
    /// 3D view: how close (1: the whole stock; more: closer, following the tool).
    pub zoom: f64,
    pub(crate) stock: Option<Stock>,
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
    /// The 3D view's picture.
    tex3d: Option<egui::TextureHandle>,
    /// How the stock is held, and the moves that would hit it (start time, line, what, where).
    pub fixture: Option<cam_sim::Fixture>,
    fx_alarms: Vec<(f64, usize, String, Vec2)>,
    dirty: bool,
    /// The part's outline for a lathe (drawn over the bar).
    profile: Vec<Vec2>,
}

/// How the stock is held on a mill.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Hold {
    /// A vise, or clamps when a profile is cut right through.
    #[default]
    Auto,
    Vise,
    Clamps,
}

pub fn active(app: &SolveApp) -> bool {
    app.draft2d.sim.is_some()
}

/// Start simulating the page's program; Err with why it cannot.
pub fn start(app: &mut SolveApp) -> Result<(), String> {
    let hold = if app.draft2d.cam_hold == Hold::Clamps { "clamps" } else { "vise" };
    let r = app.run("cam.gcode", json!({"hold": hold})).map_err(|e| e.to_string())?;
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
        head: true,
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
        tex3d: None,
        fixture: None,
        fx_alarms: Vec::new(),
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
            // Room round the cuts for the clamps to hold it clear of the tool.
            let margin = if kind == SimKind::Beam { rmax + 5.0 } else { rmax * 2.0 + 25.0 };
            let deepest = cuts.iter().map(|s| s.a[2].min(s.b[2])).fold(0.0, f64::min);
            // A profile cut through goes half a millimetre past the stock (into the air between
            // the parallels); else the stock is as deep as the deepest cut.
            let through = ops.iter().filter(|o| o.kind == CamKind::Profile).map(|o| o.depth).fold(0.0, f64::max);
            let thick = if kind == SimKind::Beam {
                1.0
            } else if ops.iter().any(|o| o.kind.is_3d()) {
                // A 3D part keeps 5 mm of stock under it to hold by.
                -deepest + 5.0
            } else if through > 0.6 {
                through - 0.5
            } else {
                (-deepest).max(1.0)
            };
            // The stock as set up (the part with its allowances), else round the cuts.
            let set = |k: &str, i: usize| r["stock"][k][i].as_f64();
            let mut stock = match (set("lo", 0), set("lo", 1), set("hi", 0), set("hi", 1), r["stock"]["bottom"].as_f64()) {
                (Some(x0), Some(y0), Some(x1), Some(y1), Some(b)) if kind == SimKind::Mill => Stock::new(Vec2::new(x0, y0), Vec2::new(x1, y1), -b),
                _ => Stock::new(lo - Vec2::new(margin, margin), hi + Vec2::new(margin, margin), thick),
            };
            // The part: inside an odd count of the profiled or cut outlines, not in a pocket or a hole drilled.
            let ids_of = |k: &[CamKind]| -> Vec<String> { ops.iter().filter(|o| k.contains(&o.kind)).flat_map(|o| o.ids.clone()).collect() };
            let (parts, _) = cam2d::outlines(&page, &ids_of(&[CamKind::Profile, CamKind::Cut]));
            let (pockets, _) = cam2d::outlines(&page, &ids_of(&[CamKind::Pocket, CamKind::Drill]));
            if !parts.is_empty() {
                let inside = move |p: Vec2| parts.iter().filter(|o| o.contains(p)).count() % 2 == 1 && !pockets.iter().any(|o: &Outline| o.contains(p));
                stock.set_keep(&inside);
            }
            if kind == SimKind::Mill {
                let (slo, shi) = (stock.lo, stock.lo + Vec2::new(stock.nx as f64 * stock.cell, stock.ny as f64 * stock.cell));
                let radius = |t: u32| st.cutter(t).r;
                // A vise unless asked for clamps (or, left to itself, when a profile is cut right
                // through: then the part must be held from above).
                let vise = match app.draft2d.cam_hold {
                    Hold::Vise => true,
                    Hold::Clamps => false,
                    // Left to itself: a vise when material is left under the part to hold by.
                    Hold::Auto => through <= 0.6 || r["stock"]["part"]["height"].as_f64().zip(r["stock"]["bottom"].as_f64()).is_some_and(|(h, b)| -h - b >= 3.0),
                };
                let fx = if vise {
                    cam_sim::Fixture::in_vise(&st.sim.segs, &radius, slo, shi, stock.bottom)
                } else {
                    cam_sim::Fixture::place(&st.sim.segs, &radius, slo, shi, stock.bottom)
                };
                let tool = |t: u32| {
                    let c = st.cutter(t);
                    let lib = st.tools.iter().find(|x| x.number == t);
                    (c.r, lib.map_or(40.0, |x| x.stickout), lib.map_or(25.0, |x| x.holder_diameter / 2.0))
                };
                st.fx_alarms = fx.check(&st.sim.segs, &tool, (slo, shi));
                st.fixture = Some(fx);
            }
            // A top to be faced stands that much above Z0.
            let top = r["stock"]["top"].as_f64().unwrap_or_else(|| ops.iter().filter(|o| o.kind == CamKind::Face).map(|o| o.depth).fold(0.0, f64::max));
            if top > 0.0 {
                stock.raise(top);
            }
            st.stock0 = Some(stock.clone());
            st.stock = Some(stock);
        }
    }
    if kind == SimKind::Lathe {
        // From in front, the chuck to the left.
        st.yaw = 12.0;
        st.pitch = 22.0;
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
        let mut v = self.stock.as_ref().map(|s| s.alarms.clone()).or_else(|| self.bar.as_ref().map(|b| b.alarms.clone())).unwrap_or_default();
        // Hits on the setup, once the program has got that far.
        v.extend(self.fx_alarms.iter().filter(|a| a.0 <= self.time + 1e-12).map(|a| (a.1, a.2.clone(), a.3)));
        v.sort_by_key(|a| a.0);
        v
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
    // The clamps and parallels, seen from above.
    if let Some(fx) = &st.fixture {
        for (lo, hi, what) in fx.boxes().into_iter().filter(|b| b.2 != "vise body") {
            let r = Rect::from_two_pos(to_screen(Vec2::new(lo[0], lo[1])), to_screen(Vec2::new(hi[0], hi[1])));
            let (fill, line) = if what == "parallel" {
                (Color32::from_rgba_unmultiplied(120, 130, 140, 30), Color32::from_gray(120))
            } else {
                (Color32::from_rgba_unmultiplied(60, 64, 72, 200), Color32::from_gray(170))
            };
            painter.rect(r, 1.0, fill, Stroke::new(1.0, line), egui::StrokeKind::Middle);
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
        if st.view3d {
            ui.checkbox(&mut st.head, "Head").on_hover_text("The machine's spindle head: off to see the part from above");
        }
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

fn hash(n: u64) -> f32 {
    let mut x = n.wrapping_mul(0x9E37_79B9_7F4A_7C15);
    x ^= x >> 29;
    x = x.wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x ^= x >> 32;
    (x % 10_000) as f32 / 10_000.0
}

/// The 3D view: the machine, the stock as it is being cut and the tool in its holder, drawn with
/// depth and light (see `sim_render`), from the angles and closeness on the controls.
pub fn draw_3d(app: &mut SolveApp, ui: &mut egui::Ui, rect: Rect) {
    use crate::sim_render::{self as sr, CutterLook, mats};
    use solidcraft_engine::doc::cam_tools::ToolType;
    let Some(st) = app.draft2d.sim.as_mut() else { return };
    if !st.view3d {
        return;
    }
    let wall = ui.input(|i| i.time);
    let pos = st.sim.at(st.time);
    let seg = pos.and_then(|(_, i)| st.sim.segs.get(i).copied());
    let tool_no = seg.map_or(0, |s| s.tool);
    let tool = st.tools.iter().find(|t| t.number == tool_no).cloned();
    let cutter = st.cutter(tool_no);
    let rpm = seg.map_or(0.0, |s| s.rpm);
    let cutting = seg.is_some_and(|s| !s.rapid);
    // Shown turning slower than it does (once a second for each 3000 rpm), or it would only flicker.
    let turn = (wall * std::f64::consts::TAU * (rpm / 3000.0)).rem_euclid(std::f64::consts::TAU) as f32;
    let mut sc = sr::Scene::default();
    // What the camera looks at, and how big the scene is.
    let mut centre = [0.0f32; 3];
    let mut size = 200.0f32;
    let p3 = pos.map(|(p, _)| [p[0] as f32, p[1] as f32, p[2] as f32]);
    if let Some(stock) = &st.stock {
        let (x0, y0) = (stock.lo.x as f32, stock.lo.y as f32);
        let (x1, y1) = (x0 + (stock.nx as f64 * stock.cell) as f32, y0 + (stock.ny as f64 * stock.cell) as f32);
        let zb = stock.bottom as f32;
        let (w, d) = (x1 - x0, y1 - y0);
        size = w.max(d).max(60.0);
        centre = [(x0 + x1) / 2.0, (y0 + y1) / 2.0, zb / 2.0];
        let (tx0, tx1, ty0, ty1) = (x0 - 0.3 * w - 60.0, x1 + 0.3 * w + 60.0, y0 - 0.25 * d - 50.0, y1 + 0.25 * d + 50.0);
        let beam = st.kind == SimKind::Beam;
        if beam {
            // A cutting table: slats under the sheet, side rails, the gantry and the head.
            sc.cuboid([tx0, ty0, zb - 120.0], [tx1, ty1, zb - 60.0], mats::PAINT_DARK);
            let n = ((tx1 - tx0) / 25.0) as usize;
            for k in 0..=n.min(200) {
                let x = tx0 + 25.0 * k as f32;
                sc.cuboid([x - 1.0, ty0, zb - 60.0], [x + 1.0, ty1, zb - 0.2], mats::IRON);
            }
            for y in [ty0 - 40.0, ty1 + 10.0] {
                sc.cuboid([tx0, y, zb - 120.0], [tx1, y + 30.0, zb + 40.0], mats::PAINT);
            }
            if let Some(p) = p3 {
                sc.cuboid([p[0] - 40.0, ty0 - 40.0, 140.0], [p[0] + 40.0, ty1 + 40.0, 210.0], mats::PAINT);
                sc.cuboid([p[0] - 45.0, ty0 - 40.0, 140.0], [p[0] + 45.0, ty1 + 40.0, 146.0], mats::ACCENT);
                sc.revolve([p[0], p[1], 3.0], [0.0, 0.0, 1.0], &[(2.0, 0.0), (8.0, 14.0), (14.0, 24.0), (22.0, 30.0), (22.0, 140.0)], 32, mats::STEEL, None, None);
                if cutting {
                    for k in 0..40u64 {
                        let seed = (wall * 30.0) as u64 * 97 + k;
                        let a = hash(seed) * std::f32::consts::TAU;
                        let r = 1.0 + hash(seed + 7) * 14.0;
                        let c = [p[0] + a.cos() * r, p[1] + a.sin() * r, zb - 1.0 - hash(seed + 13) * 40.0];
                        sc.glow_tri(c, [c[0] + 0.8, c[1], c[2] - 3.0], [c[0], c[1] + 0.8, c[2] - 3.0], mats::HOT);
                    }
                    sc.glow_tri([p[0] - 0.8, p[1], 3.0], [p[0] + 0.8, p[1], 3.0], [p[0], p[1], zb], mats::HOT);
                }
            }
        } else {
            // The table a parallel's height under the stock, the parallels, the clamps where
            // they were put clear of the moves.
            let tt = st.fixture.as_ref().map_or(zb, |f| f.table_top() as f32);
            sr::table(&mut sc, [tx0, ty0, tt - 120.0], [tx1, ty1, tt], 63.0);
            if let Some(fx) = &st.fixture {
                let pb = zb - cam_sim::PARALLEL_H as f32;
                for y in &fx.parallels {
                    let y = *y as f32;
                    sc.cuboid([x0 - 5.0, y - 6.0, pb], [x1 + 5.0, y + 6.0, zb], mats::STEEL);
                }
                if let Some(v) = &fx.vise {
                    sr::vise(&mut sc, v.xc as f32, v.width as f32, v.y0 as f32, v.y1 as f32, v.jaw_top as f32, pb, tt);
                }
                for (cx, edge, dir) in &fx.clamps {
                    sr::clamp(&mut sc, [*cx as f32, *edge as f32, tt], 0.0, *dir as f32);
                }
            }
            // The column behind the table.
            let cy0 = ty1 + 140.0;
            sc.cuboid([centre[0] - 220.0, cy0, tt - 120.0], [centre[0] + 220.0, cy0 + 260.0, 700.0], mats::PAINT);
            sc.cuboid([centre[0] - 221.0, cy0 - 1.0, 300.0], [centre[0] + 221.0, cy0 + 10.0, 330.0], mats::ACCENT);
            if let Some(p) = p3 {
                let t = tool.as_ref();
                let stick = t.map_or(30.0, |t| t.stickout) as f32;
                let look = match t.map(|t| t.kind) {
                    Some(ToolType::BallMill) => CutterLook::Ball,
                    Some(ToolType::BullMill) => CutterLook::Bull,
                    Some(ToolType::Drill) => CutterLook::Drill,
                    Some(ToolType::SpotDrill) => CutterLook::Spot,
                    Some(ToolType::Tap) => CutterLook::Tap,
                    Some(ToolType::ChamferMill) => CutterLook::Chamfer,
                    Some(ToolType::FaceMill) => CutterLook::FaceMill,
                    _ => CutterLook::EndMill,
                };
                let d = (cutter.r * 2.0) as f32;
                sr::cutter(
                    &mut sc,
                    p,
                    look,
                    d,
                    cutter.corner as f32,
                    t.map_or(3, |t| t.flutes),
                    t.map_or(stick, |t| t.flute_length as f32),
                    stick,
                    t.map_or(1.0, |t| t.pitch as f32),
                    turn,
                );
                let (hd, hl) = t.map_or((50.0, 60.0), |t| (t.holder_diameter as f32, t.holder_length as f32));
                let top = sr::holder(&mut sc, [p[0], p[1], p[2] + stick], d, hd, hl, turn);
                if st.head && st.zoom < 4.0 {
                    sr::spindle_head(&mut sc, [p[0], p[1], p[2] + stick + top - 40.0], hd, cy0);
                }
                if cutting && p[2] < 0.3 {
                    // Chips: little curls thrown off the edges.
                    for k in 0..36u64 {
                        let seed = (wall * 24.0) as u64 * 131 + k;
                        let a = hash(seed) * std::f32::consts::TAU;
                        let r = d / 2.0 + 1.0 + hash(seed + 5) * (8.0 + d);
                        let z = p[2].max(-1.0) + hash(seed + 11) * 10.0;
                        let c = [p[0] + a.cos() * r, p[1] + a.sin() * r, z];
                        let s = 0.4 + hash(seed + 17) * 0.8;
                        sc.flat(c, [c[0] + s, c[1] + s * 0.4, c[2] + s * 0.3], [c[0] - s * 0.3, c[1] + s, c[2] + s * 0.7], mats::CHIP);
                        sc.flat(c, [c[0] - s * 0.3, c[1] + s, c[2] + s * 0.7], [c[0] - s, c[1] + s * 0.2, c[2] + s * 0.2], mats::CHIP);
                    }
                }
            }
        }
        // The stock: close up only the cells round the tool, as fine as they are; else at most
        // about 180 cells a side.
        let (mut i0, mut i1, mut j0, mut j1) = (0usize, stock.nx, 0usize, stock.ny);
        if st.zoom > 1.5
            && let Some(p) = p3
        {
            let half = size / st.zoom as f32 * 0.9;
            let (ci, cj, hc) = (((p[0] - x0) / stock.cell as f32) as i64, ((p[1] - y0) / stock.cell as f32) as i64, (half / stock.cell as f32) as i64);
            i0 = (ci - hc).clamp(0, stock.nx as i64) as usize;
            i1 = (ci + hc).clamp(0, stock.nx as i64) as usize;
            j0 = (cj - hc).clamp(0, stock.ny as i64) as usize;
            j1 = (cj + hc).clamp(0, stock.ny as i64) as usize;
        }
        let floor_z = st.fixture.as_ref().map_or(zb, |f| f.table_top() as f32);
        let step = (i1.saturating_sub(i0).max(j1.saturating_sub(j0)) / 180).max(1);
        let cols: Vec<usize> = (i0..i1).step_by(step).chain(std::iter::once(i1.saturating_sub(1))).collect();
        let rows: Vec<usize> = (j0..j1).step_by(step).chain(std::iter::once(j1.saturating_sub(1))).collect();
        let mut pts = Vec::with_capacity(rows.len() * cols.len());
        let mut ms = Vec::with_capacity(rows.len() * cols.len());
        for j in &rows {
            for i in &cols {
                let h = stock.h.get(j * stock.nx + i).copied().unwrap_or(0.0).max(stock.bottom as f32);
                // Cut right through: the surface drops to what is under the stock.
                let floor = if h <= zb + 0.01 { floor_z } else { h };
                pts.push([x0 + (*i as f32 + 0.5) * stock.cell as f32, y0 + (*j as f32 + 0.5) * stock.cell as f32, floor]);
                ms.push(if h <= zb + 0.01 {
                    if beam { mats::IRON } else { mats::TABLE }
                } else if h < -0.01 {
                    // Machined faces, a shade darker the deeper they are.
                    let f = 1.0 - 0.25 * (h / zb).clamp(0.0, 1.0);
                    sr::Mat { col: [mats::CUT.col[0] * f, mats::CUT.col[1] * f, mats::CUT.col[2] * f], ..mats::CUT }
                } else {
                    mats::STOCK
                });
            }
        }
        sc.grid(&pts, &ms, rows.len(), cols.len(), false);
        if st.zoom <= 1.5 {
            // The block's sides, following its edge.
            let edge = |a: usize, b: usize| (pts[a], pts[b]);
            let (nr, nc) = (rows.len(), cols.len());
            let mut sides = Vec::new();
            for c in 0..nc - 1 {
                sides.push(edge(c, c + 1));
                sides.push(edge((nr - 1) * nc + c + 1, (nr - 1) * nc + c));
            }
            for r in 0..nr - 1 {
                sides.push(edge((r + 1) * nc, r * nc));
                sides.push(edge(r * nc + nc - 1, (r + 1) * nc + nc - 1));
            }
            for (a, b) in sides {
                if a[2].max(b[2]) > zb + 0.01 {
                    sc.quad([a[0], a[1], zb], [b[0], b[1], zb], b, a, mats::STOCK);
                }
            }
        }
    }
    if let Some(bar) = &st.bar {
        let x0 = bar.x0 as f32;
        let x1 = x0 + (bar.r.len() as f64 * bar.cell) as f32;
        let r_bar = bar.r.iter().copied().fold(1.0, f64::max) as f32;
        size = (x1 - x0).max(r_bar * 4.0) * 0.75 + 40.0;
        centre = [(x0 + x1) / 2.0 - 20.0, r_bar * 0.5, 0.0];
        // The bed, headstock and chuck.
        let bed_z = -r_bar * 2.5 - 90.0;
        sc.cuboid([x0 - 260.0, -r_bar * 3.0 - 120.0, bed_z - 80.0], [x1 + 220.0, r_bar * 3.0 + 260.0, bed_z], mats::PAINT_DARK);
        sc.cuboid([x0 - 260.0, -r_bar * 3.0 - 100.0, bed_z], [x0 - 130.0, r_bar * 3.0 + 100.0, r_bar * 3.0 + 120.0], mats::PAINT);
        sc.cuboid([x0 - 262.0, -r_bar * 3.0 - 102.0, r_bar * 1.5], [x0 - 128.0, r_bar * 3.0 + 102.0, r_bar * 1.5 + 14.0], mats::ACCENT);
        let spin = (wall * std::f64::consts::TAU * (rpm / 3000.0)).rem_euclid(std::f64::consts::TAU) as f32;
        sr::chuck(&mut sc, x0 - 10.0, r_bar * 1.9 + 45.0, r_bar.min(bar.r.first().copied().unwrap_or(10.0) as f32), spin);
        // The bar as it is now, turned round its axis.
        let step = (bar.r.len() / 220).max(1);
        let mut prof: Vec<(f32, f32)> = Vec::new();
        let mut last = -1.0f32;
        for (i, r) in bar.r.iter().enumerate().step_by(step) {
            let r = *r as f32;
            let x = (i as f64 * bar.cell) as f32;
            if (r - last).abs() > 1e-3 && last >= 0.0 {
                prof.push((last, x));
            }
            prof.push((r, x));
            last = r;
        }
        prof.push((last.max(0.0), x1 - x0));
        let streak = move |t: f32, _h: f32| if ((t + spin) * 9.0).sin() > 0.97 { mats::CUT } else { mats::STEEL };
        sc.revolve([x0 - 10.0, 0.0, 0.0], [1.0, 0.0, 0.0], &prof.iter().map(|(r, x)| (*r, x + 10.0)).collect::<Vec<_>>(), 56, mats::STEEL, None, Some(&streak));
        if let Some(p) = p3 {
            sr::turning_tool(&mut sc, [p[0], p[1], 0.0]);
            if cutting {
                for k in 0..30u64 {
                    let seed = (wall * 24.0) as u64 * 131 + k;
                    let a = hash(seed) * std::f32::consts::TAU;
                    let r = 2.0 + hash(seed + 5) * 18.0;
                    let c = [p[0] + 3.0 + a.cos() * r * 0.4, p[1] + 3.0 + hash(seed + 9) * 16.0, a.sin() * r];
                    let s = 0.6 + hash(seed + 17) * 1.4;
                    sc.flat(c, [c[0] + s, c[1] + s * 0.5, c[2]], [c[0], c[1] + s, c[2] + s * 0.7], sr::Mat::new(0.45, 0.50, 0.70, 0.9, 60.0));
                }
            }
        }
    }
    if sc.tri.is_empty() {
        return;
    }
    // The camera: round the work, or close round the tool.
    let (yaw, pitch) = (st.yaw.to_radians() as f32, st.pitch.to_radians() as f32);
    let target = match p3 {
        Some(p) if st.zoom > 1.5 => p,
        _ => centre,
    };
    let dist = size * 2.1 / st.zoom as f32 + 40.0;
    let dir = [pitch.cos() * yaw.sin(), -pitch.cos() * yaw.cos(), pitch.sin()];
    let cam = sr::Camera { eye: [target[0] + dir[0] * dist, target[1] + dir[1] * dist, target[2] + dir[2] * dist], target, fov: 38f32.to_radians() };
    let ppp = ui.ctx().pixels_per_point();
    let (w, h) = (((rect.width() * ppp) as usize).clamp(16, 1400), ((rect.height() * ppp) as usize).clamp(16, 900));
    // Sharper (four samples a pixel) when standing still.
    let ss = if st.playing { 1 } else { 2 };
    let img = sr::render(&sc, &cam, w, h, ss);
    let opts = egui::TextureOptions::LINEAR;
    match st.tex3d.as_mut() {
        Some(t) => t.set(img, opts),
        None => st.tex3d = Some(ui.ctx().load_texture("draft2d_sim_3d", img, opts)),
    }
    let painter = ui.painter_at(rect);
    if let Some(t) = &st.tex3d {
        painter.image(t.id(), rect, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
    }
    // Closeness, turn and tilt on the right.
    for (k, (value, range, tip, log)) in
        [(&mut st.zoom, 1.0..=4.0, "Closer: follow the tool", true), (&mut st.yaw, -180.0..=180.0, "Turn", false), (&mut st.pitch, 5.0..=89.0, "Tilt", false)].into_iter().enumerate()
    {
        let r = Rect::from_min_size(pos2(rect.max.x - 150.0 + 48.0 * k as f32, rect.min.y + 96.0), vec2(40.0, (rect.height() - 120.0).max(60.0)));
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(r));
        child.spacing_mut().slider_width = (r.height() - 30.0).max(40.0);
        child.add(egui::Slider::new(value, range).vertical().logarithmic(log).show_value(false)).on_hover_text(tip);
    }
    if rpm > 0.0 {
        painter.text(
            pos2(rect.min.x + 14.0, rect.max.y - 14.0),
            egui::Align2::LEFT_BOTTOM,
            format!("Spindle {rpm:.0} rpm (shown slowed)   {}", if cutting { "cutting" } else { "rapid" }),
            egui::FontId::monospace(13.0),
            Color32::from_gray(225),
        );
    }
    if st.playing {
        ui.ctx().request_repaint();
    } else {
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(250));
    }
}
