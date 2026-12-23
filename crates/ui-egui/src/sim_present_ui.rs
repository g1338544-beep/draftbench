//! A simulation shown to a customer (owner: "so the customer understands"): the machine at work
//! fills the window, the camera on what moves, each step in words, the numbers at the end; and the
//! same drawn frame by frame into an MP4 film. Everything is a function of one clock, so the film
//! runs evenly however long a frame takes to draw.

use egui::FontId;
use solidcraft_engine::geom::{Aabb3, Vec3};
use solidcraft_engine::io::video::Film;
use solidcraft_engine::render::Camera;

use super::*;

/// Seconds of the title and of the closing numbers.
const TITLE: f64 = 2.6;
const CLOSING: f64 = 4.0;
/// Pictures a second in the film.
const FPS: u32 = 25;
const PACES: [f64; 4] = [0.5, 1.0, 1.5, 2.0];
const HEIGHTS: [usize; 2] = [1080, 720];
const INK: Color32 = Color32::WHITE;
const SHADE: Color32 = Color32::from_rgb(16, 22, 34);
const MARK: Color32 = Color32::from_rgb(255, 176, 32);

#[derive(Clone, Copy, PartialEq)]
enum Look {
    Follow,
    Still,
    Round,
}

const LOOKS: [(Look, &str); 3] =
    [(Look::Follow, "Follows the work"), (Look::Still, "Stands still"), (Look::Round, "Goes slowly round")];

struct Options {
    title: String,
    under: String,
    look: usize,
    words: bool,
    counters: bool,
    pace: usize,
    height: usize,
}

/// A step told: its words, its time (study steps) and where to look.
struct Shot {
    name: String,
    from: f64,
    to: f64,
    focus: Option<Aabb3>,
}

struct Run {
    shots: Vec<Shot>,
    /// What is written, each from its study step on.
    words: Vec<(f64, String)>,
    rate: f64,
    steps: f64,
    per_hour: f64,
    whole: Aabb3,
    /// The corners of every solid's own box.
    points: Vec<Vec3>,
    /// Seconds since the title came up.
    clock: f64,
    paused: bool,
    /// The place looked at, how far the camera has come to it (0 to 1), and where it left from.
    at: Aabb3,
    glide: f64,
    left: (Vec3, f64),
    film: Option<Filming>,
    /// The camera and full-window state before.
    camera: Camera,
    was_full: bool,
}

/// The film being made: a picture asked for (its token), then taken in, then the clock goes on.
struct Filming {
    film: Option<Film>,
    size: (usize, usize),
    asked: Option<u64>,
    count: u64,
    /// The window settles before the first picture.
    settle: u8,
}

struct Token(u64);

#[derive(Default)]
pub(crate) struct Present {
    options: Option<Options>,
    window: bool,
    run: Option<Run>,
    /// A finished film, until it is saved or dropped.
    ready: Option<(Vec<u8>, f64)>,
}

impl Present {
    fn pace(&self) -> f64 {
        self.options.as_ref().and_then(|o| PACES.get(o.pace)).copied().unwrap_or(1.0)
    }
}

/// The steps' words, long enough on screen to be read: steps over in a blink share a line.
fn words_of(shots: &[Shot], a_second: f64) -> Vec<(f64, String)> {
    let mut out: Vec<(f64, f64, Vec<&str>)> = Vec::new();
    for k in shots {
        match out.last_mut().filter(|x| x.1 - x.0 < 1.4 * a_second && x.2.len() < 3) {
            Some(x) => {
                x.1 = k.to;
                if x.2.last() != Some(&k.name.as_str()) {
                    x.2.push(&k.name);
                }
            }
            None => out.push((k.from, k.to, vec![&k.name])),
        }
    }
    out.into_iter().map(|(from, _, names)| (from, names.join("  →  "))).collect()
}

pub(crate) fn active(app: &SolveApp) -> bool {
    app.sim.present.run.is_some()
}

/// Opens the window that asks how to show it.
pub(super) fn ask(app: &mut SolveApp) {
    let Some(m) = current(app) else {
        app.set_status(tr_label("No simulation yet: open an example to see how it works, or make your own."), true);
        return;
    };
    let title = say(&m.name);
    let x = &mut app.sim.present;
    match x.options.as_mut() {
        Some(o) if !o.title.is_empty() => {}
        Some(o) => o.title = title,
        None => {
            x.options = Some(Options { title, under: String::new(), look: 0, words: true, counters: true, pace: 1, height: 0 });
        }
    }
    x.window = true;
}

/// The finished film written to `path` (the control channel's `ui.film`): its bytes and seconds.
pub(crate) fn write_film(app: &mut SolveApp, path: &str) -> Result<(usize, f64), String> {
    let (bytes, seconds) = app.sim.present.ready.take().ok_or("there is no finished film: make one with Present to Customer")?;
    let made = solidcraft_engine::io::vfs::write(path, &bytes).map(|()| (bytes.len(), seconds)).map_err(|e| e.to_string());
    if made.is_err() {
        app.sim.present.ready = Some((bytes, seconds));
    }
    made
}

pub(super) fn window(app: &mut SolveApp, ctx: &egui::Context) {
    if let Some((bytes, seconds)) = &app.sim.present.ready {
        let text = crate::i18n::format(
            "sim.film_ready",
            &[("seconds", &format!("{seconds:.0}")), ("size", &format!("{:.1}", bytes.len() as f64 / 1e6))],
        );
        let mut save = false;
        let closed = ui_kit::Window::new(egui::Id::new("sc_sim_film"), "play", tr_label("The video is ready")).cards(2.4).show_body(ctx, |ui| {
            ui_kit::text(ui, &text, ui_kit::Text::Note("sim_film_note"));
            ui.add_space(6.0);
            let press = ui_kit::wide_primary_button(ui, tr_label("Save video (MP4)"));
            crate::scenario::publish_target("sim:film:save", press.rect);
            save = press.clicked();
        });
        if save && let Some((bytes, seconds)) = app.sim.present.ready.take() {
            let name = app.sim.present.options.as_ref().map_or("film", |o| o.title.as_str());
            let name: String = name.chars().map(|c| if "/\\:*?\"<>|".contains(c) || c.is_control() { '-' } else { c }).collect();
            app.pick_save(&format!("{}.mp4", name.trim()), &["mp4"], move |app, path| {
                let saved = path.map(|mut path| {
                    if !path.to_ascii_lowercase().ends_with(".mp4") {
                        path.push_str(".mp4");
                    }
                    solidcraft_engine::io::vfs::write(&path, &bytes).map(|()| path)
                });
                match saved {
                    Some(Ok(path)) => app.set_status(crate::i18n::format("ui.saved_to", &[("path", &path)]), false),
                    // Not saved: still there to save.
                    other => {
                        if let Some(Err(e)) = other {
                            app.set_status(e.to_string(), true);
                        }
                        app.sim.present.ready = Some((bytes, seconds));
                    }
                }
            });
        } else if closed {
            app.sim.present.ready = None;
        }
        return;
    }
    if !app.sim.present.window {
        return;
    }
    let Some(mut o) = app.sim.present.options.take() else { return };
    let (mut play, mut film) = (false, false);
    let closed = ui_kit::Window::new(egui::Id::new("sc_sim_present"), "play", tr_label("Present to Customer")).cards(2.8).show_body(ctx, |ui| {
        ui_kit::text_row(ui, tr_label("Title"), &mut o.title, "");
        ui_kit::text_row(ui, tr_label("Under it"), &mut o.under, tr_label("company, customer, date"));
        choice_row(ui, tr_label("Camera"), "sim_present_look", &mut o.look, &LOOKS.map(|x| tr_label(x.1)));
        choice_row(ui, tr_label("Speed"), "sim_present_pace", &mut o.pace, &["0.5×", "1×", "1.5×", "2×"]);
        choice_row(ui, tr_label("Video size"), "sim_present_size", &mut o.height, &["1080p", "720p"]);
        ui.horizontal(|ui| {
            ui_kit::checkbox(ui, tr_label("A text for each step"), &mut o.words);
            ui_kit::checkbox(ui, tr_label("Counters and time"), &mut o.counters);
        });
        ui.add_space(6.0);
        let press = ui_kit::wide_primary_button(ui, tr_label("Show it"));
        crate::scenario::publish_target("sim:present:show", press.rect);
        play = press.clicked();
        ui.add_space(4.0);
        let press = ui_kit::button(ui, tr_label("Make the video (MP4)"), ui_kit::Button::Normal);
        crate::scenario::publish_target("sim:present:film", press.rect);
        film = press.clicked();
        ui_kit::text(ui, tr_label("The video takes longer to make than to play. Keep the program in front; Esc stops early and keeps what is made."), ui_kit::Text::Note("sim_present_note"));
    });
    app.sim.present.options = Some(o);
    app.sim.present.window = !closed;
    if play || film {
        begin(app, ctx, film);
    }
}

fn begin(app: &mut SolveApp, ctx: &egui::Context, film: bool) {
    let Some(id) = current(app).map(|m| m.id) else { return };
    // The panel's own quick recording ends where this begins.
    super::stop_video(app);
    super::rest(app);
    app.sim.mover = None;
    let told = match app.session.scratch().execute("sim.present", &json!({"study": id})) {
        Ok(v) => v,
        Err(e) => {
            app.set_status(e.to_string(), true);
            return;
        }
    };
    let point = |v: &Value| solidcraft_engine::params::vec3(v);
    let shots = told["shots"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|k| Shot {
            name: say(k["name"].as_str().unwrap_or("")),
            from: k["from"].as_f64().unwrap_or(0.0),
            to: k["to"].as_f64().unwrap_or(0.0),
            focus: point(&k["focus"][0]).zip(point(&k["focus"][1])).map(|(min, max)| Aabb3 { min, max }),
        })
        .collect::<Vec<_>>();
    let mut whole = shots.iter().filter_map(|k| k.focus).fold(Aabb3::EMPTY, |a, b| a.union(&b));
    let mut points: Vec<Vec3> = shots.iter().filter_map(|k| k.focus).flat_map(|f| [f.center()]).collect();
    for b in app.session.world_state().bodies.iter().filter(|b| app.session.body_visible(&b.name)) {
        let b = b.mesh().bounds();
        whole = whole.union(&b);
        if !b.is_empty() && points.len() < 20_000 {
            points.extend(corners(&b));
        }
    }
    if whole.is_empty() {
        app.set_status(tr_label("There is nothing to show: every solid is hidden"), true);
        return;
    }
    let was_full = ctx.input(|i| i.viewport().fullscreen.unwrap_or(false));
    app.sim.study = Some(id);
    app.sim.laps = 0;
    app.sim.present.window = false;
    app.session.selection.clear();
    app.cancel_view_animation();
    app.sim.present.run = Some(Run {
        words: words_of(&shots, told["rate"].as_f64().unwrap_or(24.0).max(0.1) * app.sim.present.pace()),
        shots,
        rate: told["rate"].as_f64().unwrap_or(24.0).max(0.1),
        steps: told["steps"].as_f64().unwrap_or(1.0),
        per_hour: told["parts_per_hour"].as_f64().unwrap_or(0.0),
        whole,
        points,
        clock: 0.0,
        paused: false,
        at: whole,
        glide: 1.0,
        left: (app.cam.target, app.cam.distance),
        film: film.then(|| Filming { film: None, size: (0, 0), asked: None, count: 0, settle: 20 }),
        camera: app.cam,
        was_full,
    });
    // A browser gives its whole window only to a press of its own (F11).
    if !cfg!(target_arch = "wasm32") && !was_full {
        ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(true));
    }
}

fn end(app: &mut SolveApp, ctx: &egui::Context) {
    let Some(run) = app.sim.present.run.take() else { return };
    if let Some(film) = run.film.and_then(|f| f.film).filter(|f| !f.is_empty()) {
        let seconds = film.len() as f64 / f64::from(FPS);
        app.sim.present.ready = Some((film.finish(), seconds));
    }
    if !run.was_full && !cfg!(target_arch = "wasm32") {
        ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(false));
    }
    app.sim.step = 0.0;
    super::rest(app);
    app.cam = run.camera;
    app.viewport.layout = None;
    ctx.request_repaint();
}

/// The picture made `w` × `h`: each new dot is the mean of what it covers.
fn resized(rgba: &[u8], from: (usize, usize), to: (usize, usize)) -> Vec<u8> {
    let ((sw, sh), (w, h)) = (from, to);
    if from == to || w == 0 || h == 0 || sw == 0 || sh == 0 {
        return rgba.to_vec();
    }
    // Along the rows, then down the columns: (first dot, weights) for each new dot.
    let spans = |s: usize, d: usize| -> Vec<(usize, Vec<f32>)> {
        let k = s as f32 / d as f32;
        (0..d)
            .map(|i| {
                let (a, b) = (i as f32 * k, ((i + 1) as f32 * k).max(i as f32 * k + 1e-3));
                let first = (a as usize).min(s - 1);
                let last = (b.ceil() as usize).clamp(first + 1, s);
                let mut w: Vec<f32> = (first..last).map(|j| ((j + 1) as f32).min(b) - (j as f32).max(a)).map(|x| x.max(0.0)).collect();
                let sum: f32 = w.iter().sum::<f32>().max(1e-6);
                w.iter_mut().for_each(|x| *x /= sum);
                (first, w)
            })
            .collect()
    };
    let (across, down) = (spans(sw, w), spans(sh, h));
    let mut out = vec![255u8; w * h * 4];
    let mut rows: BTreeMap<usize, Vec<f32>> = BTreeMap::new();
    for (y, (top, weights)) in down.iter().enumerate() {
        rows.retain(|r, _| r >= top);
        let mut sum = vec![0f32; w * 3];
        for (j, wy) in weights.iter().enumerate() {
            let row = rows.entry(top + j).or_insert_with(|| {
                let line = rgba.get((top + j) * sw * 4..(top + j + 1) * sw * 4).unwrap_or_default();
                let mut r = vec![0f32; w * 3];
                for (x, (first, wx)) in across.iter().enumerate() {
                    for (i, k) in wx.iter().enumerate() {
                        let Some(p) = line.get((first + i) * 4..(first + i) * 4 + 3) else { continue };
                        for c in 0..3 {
                            r[x * 3 + c] += f32::from(p[c]) * k;
                        }
                    }
                }
                r
            });
            for (a, b) in sum.iter_mut().zip(row.iter()) {
                *a += b * wy;
            }
        }
        for x in 0..w {
            for c in 0..3 {
                out[(y * w + x) * 4 + c] = (sum[x * 3 + c] + 0.5) as u8;
            }
        }
    }
    out
}

/// Takes in the picture asked for. True when one came, so the clock may go on.
fn take_picture(run: &mut Run, ctx: &egui::Context, height: usize) -> bool {
    let Some(f) = run.film.as_mut() else { return false };
    let Some(asked) = f.asked else { return false };
    let image = ctx.input(|i| {
        i.raw.events.iter().find_map(|e| match e {
            egui::Event::Screenshot { user_data, image, .. } => {
                user_data.data.as_ref().and_then(|d| d.downcast_ref::<Token>()).filter(|t| t.0 == asked).map(|_| image.clone())
            }
            _ => None,
        })
    });
    let Some(image) = image else { return false };
    f.asked = None;
    let from = (image.width(), image.height());
    if f.film.is_none() {
        // The window's shape, no taller than asked for.
        let k = (height as f64 / from.1.max(1) as f64).min(1.0);
        f.size = (((from.0 as f64 * k).round() as usize) & !1, ((from.1 as f64 * k).round() as usize) & !1);
        f.film = Film::new(f.size.0, f.size.1, FPS, 4);
    }
    let picture = resized(image.as_raw(), from, f.size);
    f.film.as_mut().is_some_and(|x| x.add(&picture, f.size.0))
}

/// How long all of it lasts.
fn length(run: &Run, pace: f64) -> f64 {
    TITLE + run.steps / run.rate / pace + CLOSING
}

/// Where the camera should look: at what moves now and in the next moments, never closer than
/// lets the machine round it be seen. A place that still shows it is kept, so the picture rests.
fn goal(run: &Run, step: f64, look: Look, end: f64) -> Aabb3 {
    if look != Look::Follow || run.clock < TITLE - 0.6 || run.clock > end - CLOSING - 0.4 {
        return run.whole;
    }
    let near = |seconds: f64| {
        let ahead = step + seconds * run.rate;
        run.shots.iter().filter(|k| k.to > step && k.from < ahead).filter_map(|k| k.focus).fold(Aabb3::EMPTY, |a, b| a.union(&b))
    };
    let framed = |b: Aabb3| {
        let (size, c) = (run.whole.max - run.whole.min, b.center());
        let half = (b.max - b.min) * 0.65;
        let half = Vec3::new(half.x.max(size.x * 0.2), half.y.max(size.y * 0.2), half.z.max(size.z * 0.2));
        let b = Aabb3 { min: c - half, max: c + half };
        if b.diagonal() >= run.whole.diagonal() { run.whole } else { b }
    };
    let (now, soon) = (near(0.8), near(4.0));
    if soon.is_empty() {
        return run.at;
    }
    let want = framed(soon);
    let within = |a: &Aabb3, b: &Aabb3| [a.min - b.min, b.max - a.max].iter().all(|d| d.x >= -1e-6 && d.y >= -1e-6 && d.z >= -1e-6);
    let shown = run.at == run.whole || now.is_empty() || within(&now, &run.at);
    let far = run.at.diagonal() > want.diagonal() * 1.5;
    if shown && !far { run.at } else { want }
}

/// Seconds the camera takes from one place to the next.
const GLIDE: f64 = 1.5;

/// The camera's target and distance that show `at` in the picture, over the words and as large as
/// the machine itself (not the box round it) allows.
fn framed(cam: &Camera, run: &Run, at: &Aabb3, rect: Rect) -> Option<(Vec3, f64)> {
    let (r, u, b) = cam.basis();
    let mid = run.whole.center();
    let span = |points: &mut dyn Iterator<Item = Vec3>| {
        points.fold([f64::INFINITY, f64::NEG_INFINITY, f64::INFINITY, f64::NEG_INFINITY, 0.0], |a, p| {
            let d = p - mid;
            let (x, y) = (d.dot(r), d.dot(u));
            [a[0].min(x), a[1].max(x), a[2].min(y), a[3].max(y), f64::max(a[4], d.dot(b))]
        })
    };
    let mut s = span(&mut run.points.iter().copied());
    if *at != run.whole {
        let n = span(&mut corners(at).into_iter());
        s = [s[0].max(n[0]), s[1].min(n[1]), s[2].max(n[2]), s[3].min(n[3]), n[4]];
    }
    let (hx, hy) = ((s[1] - s[0]) / 2.0, (s[3] - s[2]) / 2.0);
    let one = cam.half_height() / cam.distance;
    if !(hx >= 0.0 && hy >= 0.0 && hx + hy > 1e-6 && hx + hy < 1e9 && one > 0.0) || rect.height() < 1.0 {
        return None;
    }
    // The words and the bar take the bottom sixth, the counters a little of the top.
    let half = (hy / 0.76).max(hx / (0.9 * f64::from(rect.width() / rect.height())));
    let near = if cam.fov > 0.0 { s[4] } else { 0.0 };
    let target = mid + r * ((s[0] + s[1]) / 2.0) + u * ((s[2] + s[3]) / 2.0 - 0.08 * half);
    Some((target, half / one + near))
}

fn corners(b: &Aabb3) -> [Vec3; 8] {
    std::array::from_fn(|i| {
        let pick = |k: usize, lo: f64, hi: f64| if i >> k & 1 == 0 { lo } else { hi };
        Vec3::new(pick(0, b.min.x, b.max.x), pick(1, b.min.y, b.max.y), pick(2, b.min.z, b.max.z))
    })
}

fn camera(app: &mut SolveApp, run: &mut Run, step: f64, look: Look, dt: f64, end: f64, rect: Rect) {
    if look == Look::Round && !run.paused {
        app.cam.yaw += dt * 8f64.to_radians();
    }
    app.cam.fov = if app.perspective_view() { 0.6 } else { 0.0 };
    let b = goal(run, step, look, end);
    if b != run.at && run.glide >= 1.0 {
        (run.at, run.glide, run.left) = (b, 0.0, (app.cam.target, app.cam.distance));
    }
    let Some((target, distance)) = framed(&app.cam, run, &run.at, rect) else { return };
    run.glide = (run.glide + dt / GLIDE).min(1.0);
    let k = solidcraft_engine::render::ease_in_out(run.glide);
    app.cam.target = run.left.0 + (target - run.left.0) * k;
    app.cam.distance = run.left.1.max(1e-9) * (distance / run.left.1.max(1e-9)).max(1e-9).powf(k);
}

pub(crate) fn show(app: &mut SolveApp, ui: &mut egui::Ui) {
    let ctx = ui.ctx().clone();
    let Some(mut run) = app.sim.present.run.take() else { return };
    let (look, pace, words, counters, height, title, under) = match &app.sim.present.options {
        Some(o) => (
            LOOKS.get(o.look).map_or(Look::Follow, |x| x.0),
            PACES.get(o.pace).copied().unwrap_or(1.0),
            o.words,
            o.counters,
            HEIGHTS.get(o.height).copied().unwrap_or(1080),
            o.title.clone(),
            o.under.clone(),
        ),
        None => (Look::Follow, 1.0, true, true, 1080, String::new(), String::new()),
    };
    let end_at = length(&run, pace);
    let mut leave = ctx.input(|i| i.key_pressed(egui::Key::Escape)) || current(app).is_none();
    // The clock: by the pictures taken when filming, else by the time gone.
    let mut dt = 0.0;
    if run.film.is_some() {
        if take_picture(&mut run, &ctx, height) {
            dt = 1.0 / f64::from(FPS);
            run.clock += dt;
        }
        let full = run.film.as_ref().and_then(|f| f.film.as_ref()).is_some_and(|f| f.len() >= solidcraft_engine::io::video::MAX_FRAMES);
        leave |= run.clock >= end_at || full;
    } else {
        let gone = f64::from(ctx.input(|i| i.stable_dt).min(0.1));
        dt = gone;
        if !run.paused {
            run.clock = (run.clock + gone).min(end_at);
        }
        keys(&ctx, &mut run, pace);
    }
    let step = ((run.clock - TITLE).max(0.0) * run.rate * pace).min(run.steps);
    app.sim.step = step;
    app.session.selection.clear();
    super::pose(app);
    // Nothing of the program lies over the view.
    app.shell.cards.clear();
    app.shell.panels.clear();
    (app.shell.browser, app.shell.history, app.sim.panel) = (None, None, None);
    let rect = ui.max_rect();
    app.shell.content = Some(rect);
    camera(app, &mut run, step, look, dt, end_at, rect);
    let filming = run.film.is_some();
    // Kept while drawing: the viewport asks whether it is shown to a customer.
    app.sim.present.run = Some(run);
    let mut view = ui.new_child(egui::UiBuilder::new().max_rect(rect).id_salt("present_view"));
    if filming {
        view.visuals_mut().disabled_alpha = 1.0;
        view.disable();
    }
    crate::viewport::show(app, &mut view);
    let Some(mut run) = app.sim.present.run.take() else { return };
    let p = ui.painter_at(rect);
    let u = (rect.height() / 40.0).clamp(9.0, 60.0);
    if run.clock < TITLE + 0.4 {
        titles(&p, rect, u, &title, &under, run.clock);
    } else if run.clock > end_at - CLOSING {
        closing(&p, rect, u, &title, &run, (run.clock - (end_at - CLOSING)) as f32);
    } else {
        if words {
            caption(&p, rect, u, &run, step);
        }
        if counters && let Some(m) = current(app) {
            let mut rows = vec![(tr_label("Time").to_string(), format!("{:.1} s", step / run.rate))];
            rows.extend(super::counted(app, m, step, 0).into_iter().map(|(n, k)| (n, k.to_string())));
            numbers(&p, rect, u, &rows);
        }
        if counters {
            super::work::legend(app, &p, pos2(rect.left() + u * 1.2, rect.bottom() - u * 1.2), u * 0.62);
        }
    }
    // How far it is.
    let done = (run.clock / end_at).clamp(0.0, 1.0) as f32;
    p.rect_filled(Rect::from_min_size(pos2(rect.left(), rect.bottom() - u * 0.2), vec2(rect.width() * done, u * 0.2)), 0.0, MARK);
    if let Some(f) = run.film.as_mut() {
        if f.settle > 0 {
            f.settle -= 1;
        } else if f.asked.is_none() && !leave {
            f.count += 1;
            f.asked = Some(f.count);
            ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(egui::UserData::new(Token(f.count))));
        }
        ctx.request_repaint();
    } else {
        leave |= controls(&ctx, &mut run, rect, end_at);
        if !run.paused && run.clock < end_at {
            ctx.request_repaint();
        }
    }
    app.sim.present.run = Some(run);
    if leave {
        end(app, &ctx);
    }
}

/// To another step's start: `by` −1 the one before, 1 the next.
fn jump(run: &mut Run, by: i32, pace: f64) {
    let at = |k: &Shot| TITLE + k.from / run.rate / pace;
    let now = run.clock;
    let to = if by < 0 {
        run.shots.iter().map(at).filter(|t| *t < now - 0.6).fold(0.0, f64::max)
    } else {
        run.shots.iter().map(at).filter(|t| *t > now + 0.05).fold(length(run, pace) - CLOSING, f64::min)
    };
    run.clock = to;
}

fn keys(ctx: &egui::Context, run: &mut Run, pace: f64) {
    let (space, back, on) = ctx.input(|i| (i.key_pressed(egui::Key::Space), i.key_pressed(egui::Key::ArrowLeft), i.key_pressed(egui::Key::ArrowRight)));
    if space {
        run.paused = !run.paused;
    }
    if back {
        jump(run, -1, pace);
    }
    if on {
        jump(run, 1, pace);
    }
}

/// The buttons at the top, while the pointer moves. True to leave.
fn controls(ctx: &egui::Context, run: &mut Run, rect: Rect, end_at: f64) -> bool {
    let idle = ctx.input(|i| i.pointer.time_since_last_movement());
    let over = ctx.input(|i| i.pointer.latest_pos()).is_some_and(|p| p.y < rect.top() + 60.0);
    let done = run.clock >= end_at;
    if idle > 2.5 && !over && !run.paused && !done {
        return false;
    }
    let pace = run.steps / run.rate / (end_at - TITLE - CLOSING).max(1e-6);
    let t = Tokens::get();
    let mut leave = false;
    let host = Container::new(ctx, Surface::Palette);
    host.area(egui::Id::new("sc_sim_present_bar")).order(egui::Order::Foreground).fixed_pos(rect.min + vec2(12.0, 12.0)).constrain(false).show(ctx, |ui| {
        host.frame(ctx, t.panel, crate::frame::Side::Left).inner_margin(6.0).show(ui, |ui| {
            ui.horizontal(|ui| {
                if ui_kit::compact_button(ui, "◀", tr_label("Step before"), true, false).clicked() {
                    jump(run, -1, pace);
                }
                let label = if done { "Again" } else if run.paused { "▶" } else { "⏸" };
                if ui_kit::primary_button(ui, label).clicked() {
                    if done {
                        (run.clock, run.paused) = (0.0, false);
                    } else {
                        run.paused = !run.paused;
                    }
                }
                if ui_kit::compact_button(ui, "▶|", tr_label("Step after"), true, false).clicked() {
                    jump(run, 1, pace);
                }
                let close = ui_kit::button(ui, tr_label("Close (Esc)"), ui_kit::Button::Small);
                crate::scenario::publish_target("sim:present:close", close.rect);
                leave = close.clicked();
            });
        });
    });
    ctx.request_repaint_after(std::time::Duration::from_millis(200));
    leave
}

/// Text centred on `at` in a dark plate, wrapped to `width`.
fn plate(p: &egui::Painter, at: egui::Pos2, lines: &[(&str, FontId, Color32)], width: f32, pad: f32, alpha: f32) -> Rect {
    let made: Vec<_> = lines
        .iter()
        .filter(|l| !l.0.is_empty())
        .map(|(text, font, ink)| {
            let mut job = egui::text::LayoutJob::simple((*text).to_string(), font.clone(), ink.gamma_multiply(alpha), width);
            job.halign = egui::Align::Center;
            p.layout_job(job)
        })
        .collect();
    let gap = pad * 0.35;
    let size = made.iter().fold(vec2(0.0, -gap), |s, g| vec2(s.x.max(g.rect.width()), s.y + g.rect.height() + gap));
    let r = Rect::from_center_size(at, size + vec2(pad * 2.2, pad * 1.3));
    p.rect_filled(r, pad * 0.5, SHADE.gamma_multiply(0.84 * alpha));
    let mut y = r.top() + pad * 0.65;
    for g in made {
        let h = g.rect.height();
        p.galley(pos2(at.x, y), g, INK);
        y += h + gap;
    }
    r
}

fn titles(p: &egui::Painter, rect: Rect, u: f32, title: &str, under: &str, clock: f64) {
    let alpha = ((clock / 0.5).min((TITLE + 0.4 - clock) / 0.5).clamp(0.0, 1.0)) as f32;
    let lines = [(title, crate::fonts::bold(u * 2.4), INK), (under, crate::fonts::semibold(u * 1.2), MARK)];
    plate(p, pos2(rect.center().x, rect.bottom() - u * 7.0), &lines, rect.width() * 0.8, u * 1.6, alpha);
}

fn caption(p: &egui::Painter, rect: Rect, u: f32, run: &Run, step: f64) {
    let Some((i, (from, words))) = run.words.iter().enumerate().rfind(|(_, k)| step >= k.0 - 1e-6) else { return };
    let fresh = ((step - from) / run.rate / 0.2).clamp(0.6, 1.0) as f32;
    let text = format!("{}/{}   {words}", i + 1, run.words.len());
    plate(p, pos2(rect.center().x, rect.bottom() - u * 3.0), &[(&text, crate::fonts::semibold(u * 1.35), INK)], rect.width() * 0.8, u * 0.9, fresh);
}

/// Rows of a name and its number in the top right corner.
fn numbers(p: &egui::Painter, rect: Rect, u: f32, rows: &[(String, String)]) {
    let font = crate::fonts::semibold(u * 0.85);
    let made: Vec<_> = rows
        .iter()
        .take(8)
        .map(|(a, b)| (p.layout_no_wrap(a.clone(), font.clone(), INK), p.layout_no_wrap(b.clone(), font.clone(), MARK)))
        .collect();
    // Wide enough for the numbers to come, so it stands still.
    let width = made.iter().map(|(a, b)| a.rect.width() + b.rect.width().max(u * 3.2)).fold(u * 6.0, f32::max) + u * 1.2;
    let line = u * 1.35;
    let r = Rect::from_min_size(pos2(rect.right() - width - u * 1.8, rect.top() + u * 0.8), vec2(width + u, line * made.len() as f32 + u * 0.7));
    p.rect_filled(r, u * 0.4, SHADE.gamma_multiply(0.8));
    for (i, (a, b)) in made.into_iter().enumerate() {
        let y = r.top() + u * 0.35 + line * i as f32;
        p.galley(pos2(r.left() + u * 0.5, y), a, INK);
        p.galley(pos2(r.right() - u * 0.5 - b.rect.width(), y), b, MARK);
    }
}

/// The numbers that count, at the end.
fn closing(p: &egui::Painter, rect: Rect, u: f32, title: &str, run: &Run, since: f32) {
    let alpha = (since / 0.5).clamp(0.0, 1.0);
    let cards = [
        (tr_label("Cycle time"), format!("{:.1} s", run.steps / run.rate)),
        (tr_label("Parts per hour"), format!("{:.0}", run.per_hour)),
        (tr_label("Parts in 8 hours"), format!("{:.0}", run.per_hour * 8.0)),
    ];
    let (w, h, gap) = ((rect.width() * 0.26).min(u * 13.0), u * 7.0, u);
    plate(p, pos2(rect.center().x, rect.top() + u * 3.4), &[(title, crate::fonts::bold(u * 1.8), INK)], rect.width() * 0.8, u * 1.1, alpha);
    let left = rect.center().x - (w * 3.0 + gap * 2.0) / 2.0;
    for (i, (name, value)) in cards.iter().enumerate() {
        let r = Rect::from_min_size(pos2(left + (w + gap) * i as f32, rect.bottom() - h - u * 1.6), vec2(w, h));
        p.rect_filled(r, u * 0.5, SHADE.gamma_multiply(0.88 * alpha));
        p.text(r.center() - vec2(0.0, u * 0.9), Align2::CENTER_CENTER, value, crate::fonts::bold(u * 2.9), MARK.gamma_multiply(alpha));
        p.text(r.center() + vec2(0.0, u * 2.1), Align2::CENTER_CENTER, *name, crate::fonts::semibold(u * 1.05), INK.gamma_multiply(alpha));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Steps of a fifth of a second can't be read one by one.
    #[test]
    fn short_steps_share_their_words() {
        let shot = |name: &str, from: f64, to: f64| Shot { name: name.into(), from, to, focus: None };
        let list = [shot("Down", 0.0, 10.0), shot("Grip", 10.0, 14.0), shot("Up", 14.0, 30.0), shot("Travel", 30.0, 90.0), shot("Open", 90.0, 94.0)];
        let w = words_of(&list, 20.0);
        assert_eq!(w, [(0.0, "Down  →  Grip  →  Up".to_string()), (30.0, "Travel".to_string()), (90.0, "Open".to_string())]);
    }

    #[test]
    fn a_picture_is_made_smaller_evenly() {
        let (w, h) = (9, 7);
        let rgba: Vec<u8> = (0..w * h).flat_map(|i| if i % w < 3 { [200, 100, 0, 255] } else { [0, 40, 80, 255] }).collect();
        let small = resized(&rgba, (w, h), (3, 4));
        assert_eq!(small.len(), 3 * 4 * 4);
        assert_eq!(&small[..3], &[200, 100, 0]);
        assert_eq!(&small[4..7], &[0, 40, 80]);
        assert_eq!(resized(&rgba, (w, h), (w, h)), rgba);
        // A picture cut short is no crash.
        assert_eq!(resized(&rgba[..20], (w, h), (4, 4)).len(), 64);
    }
}
