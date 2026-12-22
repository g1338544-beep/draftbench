//! The SIM panel run live: a switch for every conveyor, slide, gripper, robot and the feeder,
//! and a light for every sensor and end switch. The switches are worked by hand, or by a PLC
//! over Modbus TCP (in the desktop app: a browser can't open such a connection).

use egui::{Align2, Color32, FontId, Sense, vec2};
use solidcraft_engine::modbus::{Map, State};
use solidcraft_engine::sim_live::{Act, Live};

use super::{ROW, display, tr_label, ui_kit};
use crate::SolveApp;
use crate::theme::Tokens;

const GREEN: Color32 = Color32::from_rgb(46, 190, 90);

/// `coils read, registers read, coils written, registers written, unit`: what is left out or
/// can't be read stays as usual.
fn map_of(text: &str) -> Map {
    let d = Map::default();
    let mut given = text.split([',', ' ']).filter(|x| !x.is_empty()).map(str::parse::<u16>);
    let mut next = |usual: u16| given.next().and_then(Result::ok).unwrap_or(usual);
    let (out_bits, out_words, in_bits, in_words) = (next(d.out_bits), next(d.out_words), next(d.in_bits), next(d.in_words));
    Map { out_bits, out_words, in_bits, in_words, unit: u8::try_from(next(d.unit.into())).unwrap_or(d.unit) }
}

#[derive(Default)]
pub struct LiveUi {
    live: Option<Box<Live>>,
    paused: bool,
    /// Belts don't stop themselves at sensors when worked by hand.
    run_past: bool,
    /// Kept while the app runs, so the link is made again with one press.
    address: String,
    /// The first addresses, as typed (empty: the usual ones); see `map_of`.
    firsts: String,
    #[cfg(not(target_arch = "wasm32"))]
    link: Option<solidcraft_engine::modbus::Link>,
    state: State,
    rounds: u64,
}

impl LiveUi {
    pub fn on(&self) -> bool {
        self.live.is_some()
    }

    pub fn stop(&mut self) {
        self.live = None;
        self.unlink();
    }

    fn unlink(&mut self) {
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.link = None;
        }
        (self.state, self.rounds) = (State::default(), 0);
    }

    fn linked(&self) -> bool {
        #[cfg(not(target_arch = "wasm32"))]
        return self.link.is_some();
        #[cfg(target_arch = "wasm32")]
        false
    }
}

/// Starts running the design live.
pub fn open(app: &mut SolveApp) {
    super::rest(app);
    match Live::new(&app.session) {
        Ok(l) if l.outputs.is_empty() => app.set_status(tr_label("Nothing to switch yet: make a conveyor, a gripper or a robot first"), true),
        Ok(l) => {
            app.sim.saved = Some((app.session.pending_moves.clone(), app.session.visibility.clone()));
            app.sim.live.live = Some(Box::new(l));
            app.sim.live.paused = false;
            app.sim.for_doc = Some(app.session.doc.clone());
        }
        Err(e) => app.set_status(e.to_string(), true),
    }
}

/// A frame on: the PLC's signals in, the machines moved, the sensors out.
pub fn advance(app: &mut SolveApp, ctx: &egui::Context) {
    let Some(mut live) = app.sim.live.live.take() else { return };
    #[cfg(not(target_arch = "wasm32"))]
    if let Some(link) = &app.sim.live.link {
        let (signals, state, rounds) = link.exchange(live.signals());
        live.command(&signals);
        (app.sim.live.state, app.sim.live.rounds) = (state, rounds);
    }
    live.stop_at_sensors = !app.sim.live.run_past && !app.sim.live.linked();
    if !app.sim.live.paused {
        let dt = f64::from(ctx.input(|i| i.stable_dt).min(0.1));
        match live.tick(dt) {
            Ok(()) => {
                let base = app.sim.saved.as_ref().map(|x| x.0.clone()).unwrap_or_default();
                display(app, &live.s, base);
            }
            Err(e) => {
                app.set_status(e.to_string(), true);
                app.sim.live.paused = true;
            }
        }
    }
    app.sim.live.live = Some(live);
    ctx.request_repaint();
}

pub fn contents(app: &mut SolveApp, ui: &mut egui::Ui, size: egui::Vec2) {
    let t = Tokens::get();
    let map = map_of(&app.sim.live.firsts);
    let Some(mut live) = app.sim.live.live.take() else { return };
    let mut leave = false;
    let (outputs, inputs) = live.addresses(&map);
    ui.horizontal(|ui| {
        if ui_kit::compact_button(ui, "-", tr_label("Fold the panel"), true, false).clicked() {
            app.sim.folded = !app.sim.folded;
        }
        let back = ui_kit::button(ui, tr_label("Back to the steps"), ui_kit::Button::Small);
        crate::scenario::publish_target("sim:live:back", back.rect);
        leave = back.clicked();
        let run = ui_kit::primary_button(ui, if app.sim.live.paused { "Run" } else { "Pause" });
        if run.clicked() {
            app.sim.live.paused = !app.sim.live.paused;
        }
        if ui_kit::button(ui, tr_label("Signal list (CSV)"), ui_kit::Button::Small).clicked() {
            let mut text = String::from("\u{feff}direction,kind,address,name\r\n");
            for (way, list) in [("PLC to simulation", &outputs), ("simulation to PLC", &inputs)] {
                for (name, word, at) in list {
                    text.push_str(&format!("{way},{},{at},\"{}\"\r\n", if *word { "holding register" } else { "coil" }, name.replace('"', "'")));
                }
            }
            save(app, text);
        }
        if !app.sim.live.linked() {
            let mut stop = !app.sim.live.run_past;
            ui_kit::checkbox(ui, tr_label("Belts stop at sensors"), &mut stop);
            app.sim.live.run_past = !stop;
        }
        ui.label(egui::RichText::new("PLC").font(crate::fonts::semibold(t.font_label)).color(t.text));
        link_row(app, ui, &live, map);
    });
    if !app.sim.folded {
        ui.add_space(4.0);
        let linked = app.sim.live.linked();
        let height = (size.y - 34.0).max(40.0);
        let column = |ui: &mut egui::Ui, id: &str, width: f32, title: &str, body: &mut dyn FnMut(&mut egui::Ui)| {
            ui.allocate_ui(vec2(width, height), |ui| {
                ui.vertical(|ui| {
                    ui.label(egui::RichText::new(title).font(crate::fonts::semibold(t.font_label)).color(t.text));
                    egui::ScrollArea::vertical().id_salt(id.to_string()).auto_shrink([false, false]).show(ui, |ui| body(ui));
                });
            });
        };
        ui.horizontal_top(|ui| {
            let width = (size.x - 24.0) / 2.0;
            column(ui, "sim_live_out", width, tr_label("Switches: PLC → machine"), &mut |ui| {
                for (i, (name, word, at)) in outputs.iter().enumerate() {
                    let robot = live.outputs.get(i).and_then(|o| if let Act::Robot(k) = o.act { Some(k) } else { None });
                    let points = robot.map(|k| live.points(k)).unwrap_or_default();
                    let Some(o) = live.outputs.get_mut(i) else { continue };
                    ui.horizontal(|ui| {
                        address(ui, *word, *at);
                        if robot.is_some() {
                            let mut names = vec![tr_label("0: stays").to_string()];
                            names.extend(points.iter().enumerate().map(|(k, p)| format!("{}: {}", k + 1, super::say(&p.0))));
                            let refs: Vec<&str> = names.iter().map(String::as_str).collect();
                            let mut pick = usize::from(o.value).min(refs.len() - 1);
                            ui.label(signal(name));
                            ui.allocate_ui(vec2(260.0, t.control_height), |ui| ui_kit::dropdown(ui, &format!("sim_live_{i}"), &mut pick, &refs));
                            if !linked {
                                o.value = u16::try_from(pick).unwrap_or(0);
                            }
                        } else {
                            let mut on = o.value != 0;
                            let r = ui_kit::checkbox(ui, &signal(name), &mut on);
                            crate::scenario::publish_target(&format!("sim:live:{name}"), r.rect);
                            if !linked {
                                o.value = u16::from(on);
                            }
                        }
                    });
                }
            });
            column(ui, "sim_live_in", width, tr_label("Sensors: machine → PLC"), &mut |ui| {
                for ((name, word, at), i) in inputs.iter().zip(&live.inputs) {
                    ui.horizontal(|ui| {
                        address(ui, *word, *at);
                        if *word {
                            ui.label(egui::RichText::new(i.value.to_string()).font(crate::fonts::semibold(t.font_label)).color(t.accent));
                        } else {
                            let (r, _) = ui.allocate_exact_size(vec2(14.0, ROW), Sense::hover());
                            if i.value != 0 {
                                crate::scenario::publish_target(&format!("sim:live:on:{name}"), r);
                            }
                            ui.painter().circle_filled(r.center(), 5.5, if i.value != 0 { GREEN } else { t.border });
                        }
                        ui.label(signal(name));
                    });
                }
            });
        });
    }
    app.sim.live.live = Some(live);
    if leave {
        super::rest(app);
    }
}

/// `C 100` or `R 0`: a coil's or a register's address.
fn address(ui: &mut egui::Ui, word: bool, at: u32) {
    let t = Tokens::get();
    let (r, _) = ui.allocate_exact_size(vec2(52.0, ROW), Sense::hover());
    let text = format!("{} {at}", if word { "R" } else { "C" });
    ui.painter().text(r.left_center(), Align2::LEFT_CENTER, text, FontId::monospace(t.font_label), t.text_dim);
}

/// A signal's name in the UI's language: the machine's own name stays.
fn signal(name: &str) -> String {
    let whole = tr_label(name);
    if whole != name {
        return whole.to_string();
    }
    for tail in [" at point", " point", " holds", " back", " out"] {
        if let Some(head) = name.strip_suffix(tail) {
            return format!("{head} {}", tr_label(tail.trim_start()));
        }
    }
    name.to_string()
}

#[cfg(target_arch = "wasm32")]
fn link_row(_app: &mut SolveApp, ui: &mut egui::Ui, _live: &Live, _map: Map) {
    ui.label(egui::RichText::new(tr_label("Linking to a PLC works in the desktop app")).color(Tokens::get().text_dim));
}

#[cfg(not(target_arch = "wasm32"))]
fn link_row(app: &mut SolveApp, ui: &mut egui::Ui, live: &Live, map: Map) {
    let t = Tokens::get();
    let x = &mut app.sim.live;
    let linked = x.linked();
    let mut go = false;
    if !linked {
        ui.allocate_ui(vec2(170.0, t.control_height), |ui| go = ui_kit::hint_field(ui, &mut x.address, "192.168.0.10:502"));
        ui.allocate_ui(vec2(140.0, t.control_height), |ui| ui_kit::hint_field(ui, &mut x.firsts, "0, 0, 100, 100, 1")).response.on_hover_text(
            tr_label(
                "First addresses in the PLC, counted from 0: coils read, registers read, coils written, registers written; then the unit number",
            ),
        );
    }
    let press = ui_kit::button(ui, tr_label(if linked { "Disconnect" } else { "Connect" }), ui_kit::Button::Small);
    crate::scenario::publish_target("sim:live:connect", press.rect);
    if press.clicked() && linked {
        x.unlink();
        return;
    }
    if (go || press.clicked()) && !linked && !x.address.trim().is_empty() {
        let words = live.outputs.iter().filter(|o| o.is_word()).count();
        x.link = Some(solidcraft_engine::modbus::Link::open(x.address.clone(), map, live.outputs.len() - words, words));
        x.state = State::Connecting;
    }
    if x.linked() {
        let (text, colour) = match &x.state {
            State::Connecting => (tr_label("Connecting…").to_string(), t.text_dim),
            State::Connected => (format!("{}  {}  ({})", tr_label("Connected"), x.address, x.rounds), GREEN),
            State::Failed(e) => (format!("{}: {e}", tr_label("Not connected, trying again")), t.error),
        };
        ui.label(egui::RichText::new(text).color(colour));
    } else if let Some(e) = &live.trouble {
        ui.label(egui::RichText::new(e).color(t.error));
    }
}

fn save(app: &mut SolveApp, text: String) {
    crate::report_pdf::save_as(app, text.into_bytes(), "plc-signals.csv", "csv");
}
