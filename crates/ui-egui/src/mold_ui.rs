//! The MOLD tab's window (owner: "mold design like NX: stamping dies, plastic molds, die casting;
//! a flow analysis; press, pull and torque worked out; beams and conveyor rollers, how many kg;
//! the easiest to use"): one window with four pages, each a few choices and one button:
//! check the part, make the core and cavity, fill the mold, and the calculators. The check and
//! the fill colour the part in the 3D view ([`overlay`]).
//!
//! The UI only reads and runs commands (`mold.check`, `mold.core_cavity`, `mold.flow`,
//! `mold.calc`, `calc.machine`); the numbers are worked out in the engine.

use egui::{Color32, Pos2, Rect, Stroke, pos2, vec2};
use serde_json::{Value, json};
use solidcraft_engine::cmd::mold::{MoldShow, MoldView};
use solidcraft_engine::doc::mech_calc::{BEARINGS, METALS};
use solidcraft_engine::doc::mold::{BOLT_GRADES, BOLTS, MOLD_MATERIALS, Process, SHEET_MATERIALS};

use crate::i18n::tr_label;
use crate::selection::SelectionExt as _;
use crate::ui_kit::{choice_row, hint_row};
use crate::viewport::Proj;
use crate::{SolveApp, ui_kit};

/// The calculators: label, command, kind.
pub const CALCS: &[(&str, &str, &str)] = &[
    ("Injection clamping force", "mold.calc", "injection"),
    ("Die casting locking force", "mold.calc", "die_casting"),
    ("Blanking / piercing force", "mold.calc", "blanking"),
    ("Bending force", "mold.calc", "bending"),
    ("Deep drawing", "mold.calc", "drawing"),
    ("Strip layout", "mold.calc", "strip"),
    ("Bolt torque", "mold.calc", "bolt"),
    ("Beam load", "calc.machine", "beam"),
    ("Conveyor roller", "calc.machine", "roller"),
    ("Conveyor drive", "calc.machine", "conveyor"),
];

/// Each calculator's number fields: key, label, default.
fn fields(kind: &str) -> &'static [(&'static str, &'static str, &'static str)] {
    match kind {
        "injection" => &[
            ("area", "Projected area (cm²)", "100"),
            ("volume", "Part volume (cm³)", "50"),
            ("wall", "Wall thickness (mm)", "2"),
            ("cavities", "Cavities", "1"),
            ("runners", "Runners (% more area)", "10"),
            ("safety", "Safety factor", "1.2"),
        ],
        "die_casting" => &[
            ("area", "Projected area (cm²)", "200"),
            ("volume", "Part volume (cm³)", "150"),
            ("wall", "Wall thickness (mm)", "3"),
            ("cavities", "Cavities", "1"),
            ("overflow", "Overflows, runners, biscuit (%)", "30"),
            ("pressure", "Casting pressure (MPa)", ""),
            ("safety", "Safety factor", "1.2"),
        ],
        "blanking" => {
            &[("length", "Length cut, all punches (mm)", "200"), ("thickness", "Sheet thickness (mm)", "1.6"), ("safety", "Safety factor", "1.25")]
        }
        "bending" => &[
            ("length", "Bend length (mm)", "100"),
            ("thickness", "Sheet thickness (mm)", "2"),
            ("opening", "V die opening (mm)", ""),
            ("safety", "Safety factor", "1.2"),
        ],
        "drawing" => &[
            ("diameter", "Cup diameter (mm)", "50"),
            ("depth", "Cup depth (mm)", "30"),
            ("thickness", "Sheet thickness (mm)", "1"),
            ("safety", "Safety factor", "1.2"),
        ],
        "strip" => &[
            ("width", "Blank across the strip (mm)", "40"),
            ("length", "Blank along the strip (mm)", "60"),
            ("thickness", "Sheet thickness (mm)", "1"),
            ("area", "Blank area (mm²)", ""),
        ],
        "bolt" => &[("k", "Nut factor (0.2 dry, 0.15 oiled)", "0.2"), ("torque", "Torque applied (N·m)", ""), ("load", "Load to hold (kN)", "")],
        "beam" => &[
            ("span", "Span (mm)", "1000"),
            ("load", "Load (kg)", "100"),
            ("safety", "Safety factor", "2"),
            ("limit", "Deflection limit (span / …)", "500"),
        ],
        "roller" => &[
            ("d", "Tube diameter (mm)", "50"),
            ("t", "Tube wall (mm)", "2.3"),
            ("length", "Length between bearings (mm)", "500"),
            ("pitch", "Roller pitch (mm)", "100"),
            ("item_length", "Item length (mm)", "600"),
            ("item_kg", "Item weight (kg)", "50"),
            ("rpm", "Roller speed (rpm)", "60"),
        ],
        "conveyor" => &[
            ("load", "Load on the conveyor (kg)", "300"),
            ("speed", "Speed (m/min)", "15"),
            ("incline", "Incline (°)", "0"),
            ("mu", "Friction (0.05 rollers, 0.3–0.5 belt on bed)", "0.05"),
            ("pulley", "Drive pulley diameter (mm)", "100"),
            ("efficiency", "Efficiency", "0.8"),
            ("motor_rpm", "Motor speed (rpm)", "1450"),
            ("safety", "Safety factor", "1.5"),
        ],
        _ => &[],
    }
}

/// The beam sections and their size fields.
const SECTIONS: &[(&str, &str, &[(&str, &str, &str)])] = &[
    ("Box tube", "box", &[("b", "Width (mm)", "50"), ("h", "Height (mm)", "50"), ("t", "Wall (mm)", "2.3")]),
    ("Flat bar / plate", "rect", &[("b", "Width (mm)", "50"), ("h", "Height (mm)", "10")]),
    ("Round bar / shaft", "round", &[("d", "Diameter (mm)", "30")]),
    ("Round tube", "tube", &[("d", "Outside diameter (mm)", "48.6"), ("t", "Wall (mm)", "2.3")]),
    ("I / H beam", "i", &[("h", "Height (mm)", "100"), ("b", "Flange width (mm)", "50"), ("tw", "Web (mm)", "5"), ("tf", "Flange (mm)", "7")]),
];

const SUPPORTS: &[(&str, &str)] = &[
    ("Two supports, load at the middle", "simple_point"),
    ("Two supports, load spread", "simple_spread"),
    ("Cantilever, load at the end", "cantilever_point"),
    ("Cantilever, load spread", "cantilever_spread"),
    ("Both ends fixed, load at the middle", "fixed_point"),
    ("Both ends fixed, load spread", "fixed_spread"),
];

const PULLS: &[(&str, [f64; 3])] = &[
    ("+Z (up)", [0.0, 0.0, 1.0]),
    ("−Z", [0.0, 0.0, -1.0]),
    ("+X", [1.0, 0.0, 0.0]),
    ("−X", [-1.0, 0.0, 0.0]),
    ("+Y", [0.0, 1.0, 0.0]),
    ("−Y", [0.0, -1.0, 0.0]),
];

/// How the 3D view shows a mold check or fill.
#[derive(Clone, Debug)]
pub struct MoldShowOptions {
    /// 0 when it fills, 1 pressure, 2 wall thickness.
    pub channel: usize,
    /// How far the fill has come (0 to 1).
    pub progress: f32,
    pub playing: bool,
    pub welds: bool,
    pub air: bool,
    pub frozen: bool,
}

impl Default for MoldShowOptions {
    fn default() -> Self {
        MoldShowOptions { channel: 0, progress: 1.0, playing: false, welds: true, air: true, frozen: true }
    }
}

/// The window's choices.
pub struct MoldWindow {
    pub page: usize,
    pub pull: usize,
    pub draft: String,
    pub material: usize,
    pub shrink: String,
    pub parting: String,
    pub margin: String,
    pub process: usize,
    pub gate_auto: usize,
    pub gate: [String; 3],
    pub fill_time: String,
    pub detail: usize,
    pub result: Option<Value>,
    pub error: Option<String>,
    pub calc: usize,
    pub values: std::collections::HashMap<String, String>,
    pub sheet: usize,
    pub bend: usize,
    pub bolt: usize,
    pub grade: usize,
    pub section: usize,
    pub support: usize,
    pub metal: usize,
    pub bearing: usize,
    /// The footer's action button was pressed: the page runs its command.
    pub go: bool,
    /// What the page shows as typed and chosen (words, value), for the report.
    pub inputs: Vec<(String, String)>,
    /// The inputs of the result shown.
    pub ran: Vec<(String, String)>,
}

impl MoldWindow {
    pub fn new(page: usize) -> MoldWindow {
        MoldWindow {
            page,
            pull: 0,
            draft: "1".into(),
            material: 1,
            shrink: String::new(),
            parting: String::new(),
            margin: String::new(),
            process: 0,
            gate_auto: 0,
            gate: [String::new(), String::new(), String::new()],
            fill_time: String::new(),
            detail: 1,
            result: None,
            error: None,
            calc: 0,
            values: std::collections::HashMap::new(),
            sheet: 0,
            bend: 0,
            bolt: 4,
            grade: 1,
            section: 0,
            support: 0,
            metal: 0,
            bearing: 5,
            go: false,
            inputs: Vec::new(),
            ran: Vec::new(),
        }
    }

    /// The window a ribbon command opens.
    pub fn for_command(id: &str) -> Option<MoldWindow> {
        let calc = |kind: &str| {
            let mut w = MoldWindow::new(3);
            w.calc = CALCS.iter().position(|c| c.2 == kind).unwrap_or(0);
            if kind == "die_casting" {
                w.material = MOLD_MATERIALS.iter().position(|m| m.process == Process::DieCasting).unwrap_or(0);
            }
            w
        };
        Some(match id {
            "mold.check" => MoldWindow::new(0),
            "mold.core_cavity" => MoldWindow::new(1),
            "mold.flow" => MoldWindow::new(2),
            "mold.ribbon.die_flow" => {
                let mut w = MoldWindow::new(2);
                w.process = 1;
                w.material = MOLD_MATERIALS.iter().position(|m| m.process == Process::DieCasting).unwrap_or(0);
                w
            }
            "mold.calc" | "mold.ribbon.injection" => calc("injection"),
            "mold.ribbon.die_force" => calc("die_casting"),
            "mold.ribbon.blanking" => calc("blanking"),
            "mold.ribbon.bending" => calc("bending"),
            "mold.ribbon.drawing" => calc("drawing"),
            "mold.ribbon.strip" => calc("strip"),
            "mold.ribbon.bolt" => calc("bolt"),
            "calc.machine" | "mold.ribbon.beam" => calc("beam"),
            "mold.ribbon.roller" => calc("roller"),
            "mold.ribbon.conveyor" => calc("conveyor"),
            _ => return None,
        })
    }

    fn value(&mut self, key: &str, default: &str) -> &mut String {
        self.values.entry(key.to_string()).or_insert_with(|| default.to_string())
    }
}

/// A number typed ("12", "12.5 mm"); None when empty.
fn number(t: &str) -> Result<Option<f64>, String> {
    let t = t.trim();
    if t.is_empty() {
        return Ok(None);
    }
    let end = t.find(|c: char| !(c.is_ascii_digit() || c == '.' || c == '-' || c == '+' || c == 'e' || c == 'E')).unwrap_or(t.len());
    t.get(..end).and_then(|n| n.parse::<f64>().ok()).filter(|v| v.is_finite()).map(Some).ok_or_else(|| format!("{} `{t}`", tr_label("Not a number:")))
}

/// The body the window works on: the one picked, else the first shown.
fn body(app: &SolveApp) -> Option<String> {
    if let Some(b) = app.session.selection.body_names().into_iter().next() {
        return Some(b);
    }
    let st = app.session.world_state();
    st.bodies.iter().find(|b| app.session.body_visible(&b.name)).map(|b| b.name.clone())
}

/// Thai for the engine's messages (the numbers stay as they are).
pub fn say(text: &str) -> String {
    if crate::i18n::language() != "th" {
        return text.to_string();
    }
    const PHRASES: &[(&str, &str)] = &[
        ("undercuts:", "มี undercut:"),
        ("no half of the mold releases (red): a slide or a lifter, or change the part", "ไม่มีฝั่งไหนถอดออกได้ (สีแดง): ต้องใช้สไลด์หรือลิฟเตอร์ หรือแก้ชิ้นงาน"),
        ("of walls have less than", "ของผนังมีมุมถอดน้อยกว่า"),
        ("draft (yellow): add draft (1° to 2°, more for texture)", "(สีเหลือง): เพิ่มมุมถอด 1°–2° (ผิวลายต้องมากกว่านี้)"),
        ("walls as thin as", "ผนังบางสุด"),
        ("thinner than", "บางกว่าที่"),
        ("is usually moulded", "ฉีดได้ปกติ"),
        ("walls up to", "ผนังหนาถึง"),
        ("thick: sink marks and a long cycle; core them out", "หนาเกิน: เกิดยุบตัว (sink) และรอบฉีดนาน ควรคว้านเนื้อออก"),
        ("the wall changes a lot: keep it even (thick spots sink, warp)", "ความหนาผนังต่างกันมาก: ควรทำให้สม่ำเสมอ (จุดหนาจะยุบและบิดงอ)"),
        ("the part moulds in a two-plate mold as it is", "ชิ้นงานนี้ทำแม่พิมพ์ 2 เพลตได้เลย"),
        ("of the part is not joined to the gate (a separate piece?)", "ของชิ้นงานไม่ต่อถึงเกต (เป็นชิ้นแยก?)"),
        ("the die fills in about", "แม่พิมพ์เติมเต็มในเวลาประมาณ"),
        ("vents and overflows at the last places to fill", "ทำ vent และ overflow ที่จุดที่เต็มสุดท้าย"),
        (
            "to fill: more than most machines give (140 to 180 MPa): a short shot; thicker walls, more gates or a hotter melt",
            "ในการเติมเต็ม: เกินกว่าเครื่องส่วนใหญ่ให้ได้ (140–180 MPa) เสี่ยงฉีดไม่เต็ม: เพิ่มความหนาผนัง เพิ่มเกต หรือเพิ่มอุณหภูมิ",
        ),
        ("to fill: high; consider a second gate or thicker walls", "ในการเติมเต็ม: สูง ควรเพิ่มเกตที่ 2 หรือเพิ่มความหนาผนัง"),
        ("the flow is", "ระยะไหลเป็น"),
        ("times the wall", "เท่าของความหนา"),
        ("more than", "มากกว่าที่"),
        ("flows", "ไหลได้"),
        ("add a gate", "เพิ่มเกต"),
        ("thin walls may freeze before they fill", "ผนังบางอาจแข็งตัวก่อนเติมเต็ม"),
        ("places marked", "จุดที่ทำเครื่องหมาย"),
        ("thicken them or fill faster", "เพิ่มความหนาหรือฉีดให้เร็วขึ้น"),
        ("weld lines at", "รอยประสาน (weld line)"),
        ("places: keep them off loaded or seen faces (move the gate)", "จุด: อย่าให้อยู่บนผิวที่รับแรงหรือผิวโชว์ (ย้ายเกต)"),
        ("air caught at", "อากาศค้าง"),
        ("places: vent them and put overflows there", "จุด: ทำ vent และ overflow ที่จุดนั้น"),
        ("places: vent them", "จุด: ทำ vent ระบายอากาศ"),
        ("is thinner than", "บางกว่าที่"),
        ("is thicker than usual for", "หนากว่าปกติสำหรับ"),
        ("sink marks, voids and a long cycle", "เกิดยุบ โพรงอากาศ และรอบฉีดนาน"),
        ("is more than the largest usual machine", "เกินขนาดเครื่องที่ใหญ่ที่สุดที่ใช้ทั่วไป"),
        ("is more than the largest usual press", "เกินขนาดเครื่องปั๊มที่ใหญ่ที่สุดที่ใช้ทั่วไป"),
        ("fewer cavities or a smaller part", "ลดจำนวน cavity หรือชิ้นงานเล็กลง"),
        ("is thick for die casting", "หนาเกินไปสำหรับไดคาสติ้ง"),
        ("porosity; core it out", "เกิดรูพรุน ควรคว้านเนื้อออก"),
        ("is more than one draw takes (about 2)", "เกินกว่าดึงครั้งเดียวได้ (ประมาณ 2)"),
        ("draws", "ครั้ง"),
        ("the blank is turned 90° on the strip: it uses less sheet", "หมุนชิ้นงาน 90° บนแถบ ใช้วัสดุน้อยกว่า"),
        ("stretches a", "ทำให้น็อต"),
        ("past 90 % of its yield", "ยืดเกิน 90% ของจุดคราก"),
        ("is more than it carries", "มากกว่าที่รับได้"),
        ("a deeper section, a shorter span or more supports", "ใช้หน้าตัดสูงขึ้น ช่วงสั้นลง หรือเพิ่มจุดรองรับ"),
        (
            "stiffness, not strength, limits it: a deeper section helps most (I grows as h³)",
            "ตัวจำกัดคือการแอ่นตัว ไม่ใช่ความแข็งแรง: เพิ่มความสูงหน้าตัดได้ผลที่สุด (I เพิ่มตาม h³)",
        ),
        ("on a roller is more than it carries", "ต่อลูกกลิ้ง มากกว่าที่รับได้"),
        ("an item should rest on 3 rollers at least: a pitch of", "ชิ้นงานควรวางบนลูกกลิ้งอย่างน้อย 3 ลูก: ระยะห่างลูกกลิ้ง"),
        ("mm or less", "มม. หรือน้อยกว่า"),
        ("over 20° goods slide back on a plain belt: cleats or a rough top belt", "ชันเกิน 20° ของจะไหลกลับบนสายพานเรียบ: ใช้สายพานมีบั้ง (cleat) หรือผิวหยาบ"),
    ];
    let mut out = text.to_string();
    for (en, th) in PHRASES {
        out = out.replace(en, th);
    }
    out
}

/// A result line: its label, the number and unit large; how it was worked out under it.
fn lines(ui: &mut egui::Ui, r: &Value) {
    for l in r["lines"].as_array().into_iter().flatten().take(40) {
        let v = l["value"].as_f64().unwrap_or(0.0);
        let shown = if (v - v.round()).abs() < 1e-9 { format!("{}", v.round() as i64) } else { format!("{v}") };
        ui_kit::text(
            ui,
            &format!("{}   {shown} {}", tr_label(l["label"].as_str().unwrap_or("")), l["unit"].as_str().unwrap_or("")),
            ui_kit::Text::Report("mold_line", false),
        );
        ui_kit::text(ui, l["how"].as_str().unwrap_or(""), ui_kit::Text::Note("mold_how"));
    }
    notes(ui, &r["notes"]);
}

fn notes(ui: &mut egui::Ui, v: &Value) {
    for n in v.as_array().into_iter().flatten().filter_map(Value::as_str).take(20) {
        let warn = n.starts_with('!');
        ui_kit::text(ui, &say(n.trim_start_matches("! ")), ui_kit::Text::Report("mold_note", warn));
    }
}

/// Open from the ribbon (ui.start); the commands themselves never open it.
pub fn show(app: &mut SolveApp, ctx: &egui::Context) {
    let Some(mut w) = app.mold.take() else { return };
    let viewport = crate::agent_chat::tool_space(app, crate::shell::content_rect(app, app.viewport.rect.unwrap_or_else(|| ctx.content_rect())));
    if !viewport.is_finite() || !viewport.is_positive() {
        app.mold = Some(w);
        return;
    }
    let side = crate::frame::Side::Right;
    let top = crate::shell::panel_top(app, viewport, viewport.bottom(), side);
    let docked = egui::pos2(side.anchor_x(viewport), top);
    let title = tr_label("Mold & Die");
    let moved = crate::frame::dock_offset(ctx, "mold_window");
    let drag_bounds = crate::shell::tool_drag_rect(app, viewport);
    let anchor = crate::frame::offset_anchor(docked, moved, drag_bounds, side);
    let panel =
        ui_kit::Panel::new(title, egui::Id::new("sc_mold_window"), anchor, drag_bounds, side, ui_kit::Panel::feature_frame(ctx, app.ui.layout, side));
    let mut close = false;
    panel.window(ctx).show(ctx, |ui| {
        let (closed, action) = panel.feature(
            ui,
            ui_kit::FeatureOptions {
                icon: solidcraft_engine::find_command("mold.check").map_or("", |c| c.icon),
                title,
                drag_key: "mold_window",
                moved,
                docked,
                apply_label: [
                    Some(tr_label("Check the part")),
                    Some(tr_label("Make the core and cavity")),
                    Some(tr_label("Run the fill analysis")),
                    None,
                ][w.page.min(3)],
            },
            false,
            true,
            |ui| {
                let before = w.page;
                choice_row(ui, "Step", "mold_page", &mut w.page, &["1 Check the part", "2 Core & cavity", "3 Fill analysis", "4 Calculator"]);
                if w.page != before {
                    w.result = None;
                    w.error = None;
                }
                w.inputs.clear();
                egui::ScrollArea::vertical().max_height(ui.ctx().content_rect().height() * 0.7).show(ui, |ui| match w.page {
                    0 => check_page(app, ui, &mut w),
                    1 => core_page(app, ui, &mut w),
                    2 => fill_page(app, ui, &mut w),
                    _ => calc_page(app, ui, &mut w),
                });
                ui_kit::ComputeStatus { text: None, busy: false, applying: false }
            },
        );
        if action == ui_kit::Action::Apply {
            w.go = true;
            ctx.request_repaint();
        }
        close = closed || matches!(action, ui_kit::Action::Ok | ui_kit::Action::Cancel);
    });
    if app.mold_show.playing {
        let fill = app.session.mold_view.as_ref().map_or(1.0, |v| if let MoldShow::Fill { fill_time, .. } = &v.what { *fill_time } else { 1.0 });
        // About five seconds to play the fill through, whatever it really takes.
        let _ = fill;
        app.mold_show.progress = (app.mold_show.progress + ctx.input(|i| i.stable_dt).min(0.1) / 5.0).min(1.0);
        if app.mold_show.progress >= 1.0 {
            app.mold_show.playing = false;
        }
        ctx.request_repaint();
    }
    if !close {
        app.mold = Some(w);
    }
}

fn body_row(app: &SolveApp, ui: &mut egui::Ui) -> Option<String> {
    let b = body(app);
    ui_kit::text(
        ui,
        &format!("{}  {}", tr_label("Part:"), b.as_deref().map_or_else(|| tr_label("(none: show or pick a body)").to_string(), str::to_string)),
        ui_kit::Text::Report("mold_body", b.is_none()),
    );
    b
}

fn plastics_and_alloys(process: Option<Process>) -> Vec<(usize, &'static str)> {
    MOLD_MATERIALS.iter().enumerate().filter(|(_, m)| process.is_none_or(|p| m.process == p)).map(|(i, m)| (i, m.name)).collect()
}

/// A material dropdown over some of the materials (by their index in the full list).
fn material_row(ui: &mut egui::Ui, w: &mut MoldWindow, process: Option<Process>) {
    let list = plastics_and_alloys(process);
    let mut at = list.iter().position(|(i, _)| *i == w.material).unwrap_or(0);
    let names: Vec<&str> = list.iter().map(|l| l.1).collect();
    choice_row(ui, "Material", "mold_material", &mut at, &names);
    if let Some((i, name)) = list.get(at) {
        w.material = *i;
        inp(w, "Material", name);
    }
}

/// An input as the report shows it (the words translated, the value as typed or chosen).
fn inp(w: &mut MoldWindow, label: &str, value: &str) {
    let v = if value.trim().is_empty() { tr_label("auto") } else { tr_label(value) };
    w.inputs.push((tr_label(label).to_string(), v.to_string()));
}

fn run(app: &mut SolveApp, w: &mut MoldWindow, id: &str, p: Value) {
    match app.run(id, p) {
        Ok(r) => {
            w.result = Some(r);
            w.error = None;
            w.ran = w.inputs.clone();
        }
        Err(e) => {
            w.result = None;
            w.error = Some(e.to_string());
        }
    }
}

fn check_page(app: &mut SolveApp, ui: &mut egui::Ui, w: &mut MoldWindow) {
    ui_kit::text(
        ui,
        tr_label(
            "Checks the part for a mold: which half moulds each face, undercuts, draft, wall thickness, the projected area and where to part it.",
        ),
        ui_kit::Text::Hint("mold_hint"),
    );
    let b = body_row(app, ui);
    inp(w, "Part", b.as_deref().unwrap_or(""));
    let names: Vec<&str> = PULLS.iter().map(|p| p.0).collect();
    choice_row(ui, "Mold opens along", "mold_pull", &mut w.pull, &names);
    inp(w, "Mold opens along", names.get(w.pull).copied().unwrap_or(""));
    hint_row(ui, "Least draft (°)", &mut w.draft, "1");
    let d = if w.draft.trim().is_empty() { "1".to_string() } else { w.draft.clone() };
    inp(w, "Least draft (°)", &d);
    material_row(ui, w, None);
    if (std::mem::take(&mut w.go) || ui.add_enabled(b.is_some(), egui::Button::new(tr_label("Check the part"))).clicked())
        && let Some(b) = b
    {
        let draft = number(&w.draft).ok().flatten().unwrap_or(1.0);
        let m = MOLD_MATERIALS.get(w.material).map_or("abs", |m| m.id);
        let pull = PULLS.get(w.pull).map_or([0.0, 0.0, 1.0], |p| p.1);
        run(app, w, "mold.check", json!({"body": b, "pull": pull, "draft": draft, "material": m}));
    }
    legend_check(ui);
    if let Some(r) = w.result.clone() {
        let f = |k: &str| r[k].as_f64().unwrap_or(0.0);
        let row = |ui: &mut egui::Ui, label: &str, v: String| {
            ui_kit::text(ui, &format!("{}   {v}", tr_label(label)), ui_kit::Text::Report("mold_line", false))
        };
        row(ui, "Projected area", format!("{:.1} cm²", f("projected_area_cm2")));
        row(ui, "Volume", format!("{:.2} cm³", f("volume_cm3")));
        row(ui, "Weight", format!("{:.1} g", f("mass_g")));
        row(
            ui,
            "Wall thickness (thinnest / mean / thickest)",
            format!(
                "{:.2} / {:.2} / {:.2} mm",
                r["wall"]["thinnest"].as_f64().unwrap_or(0.0),
                r["wall"]["mean"].as_f64().unwrap_or(0.0),
                r["wall"]["thickest"].as_f64().unwrap_or(0.0)
            ),
        );
        let a = &r["side_areas"];
        row(ui, "Cavity side / core side", format!("{:.0} / {:.0} mm²", a["cavity"].as_f64().unwrap_or(0.0), a["core"].as_f64().unwrap_or(0.0)));
        row(ui, "No draft / undercut", format!("{:.0} / {:.0} mm²", a["no_draft"].as_f64().unwrap_or(0.0), a["undercut"].as_f64().unwrap_or(0.0)));
        row(ui, "Parting height", format!("{:.2} mm", f("parting")));
        notes(ui, &r["findings"]);
        report_button(app, ui, w);
        ui.horizontal(|ui| {
            if ui.button(tr_label("Use for the core and cavity")).clicked() {
                w.parting = format!("{:.2}", f("parting"));
                w.page = 1;
                w.result = None;
            }
            if ui.button(tr_label("Take for the calculator")).clicked() {
                w.values.insert("area".into(), format!("{:.2}", f("projected_area_cm2")));
                w.values.insert("volume".into(), format!("{:.2}", f("volume_cm3")));
                w.values.insert("wall".into(), format!("{:.2}", r["wall"]["mean"].as_f64().unwrap_or(2.0)));
                w.page = 3;
                w.result = None;
            }
        });
    }
    error(ui, w);
    clear_row(app, ui);
}

fn error(ui: &mut egui::Ui, w: &MoldWindow) {
    if let Some(e) = &w.error {
        ui_kit::text(ui, e, ui_kit::Text::Error("mold_error"));
    }
}

fn clear_row(app: &mut SolveApp, ui: &mut egui::Ui) {
    if app.session.mold_view.is_some() && ui.button(tr_label("Clear the colours")).clicked() {
        let _ = app.run("mold.clear", json!({}));
    }
}

fn legend_check(ui: &mut egui::Ui) {
    ui.horizontal_wrapped(|ui| {
        for (c, label) in
            [(SIDE_COLOURS[0], "Cavity side"), (SIDE_COLOURS[1], "Core side"), (SIDE_COLOURS[2], "No draft"), (SIDE_COLOURS[3], "Undercut")]
        {
            let (r, _) = ui.allocate_exact_size(vec2(12.0, 12.0), egui::Sense::hover());
            ui.painter().rect_filled(r, 2.0, c);
            ui.label(tr_label(label));
        }
    });
}

fn core_page(app: &mut SolveApp, ui: &mut egui::Ui, w: &mut MoldWindow) {
    ui_kit::text(
        ui,
        tr_label(
            "Makes the mold block round the part (larger by the shrinkage), cuts the part out of it and splits it at the parting height: the core below, the cavity above. The mold opens along +Z.",
        ),
        ui_kit::Text::Hint("mold_hint"),
    );
    let b = body_row(app, ui);
    inp(w, "Part", b.as_deref().unwrap_or(""));
    material_row(ui, w, None);
    let shrink = MOLD_MATERIALS.get(w.material).map_or(0.5, |m| m.shrink);
    hint_row(ui, "Shrinkage (%)", &mut w.shrink, &format!("{shrink}"));
    let sh = if w.shrink.trim().is_empty() { format!("{shrink}") } else { w.shrink.clone() };
    inp(w, "Shrinkage (%)", &sh);
    hint_row(ui, "Parting height Z (mm)", &mut w.parting, tr_label("where it is widest"));
    let (pa, ma) = (w.parting.clone(), w.margin.clone());
    inp(w, "Parting height Z (mm)", &pa);
    hint_row(ui, "Block round the part (mm)", &mut w.margin, tr_label("auto"));
    inp(w, "Block round the part (mm)", &ma);
    if (std::mem::take(&mut w.go) || ui.add_enabled(b.is_some(), egui::Button::new(tr_label("Make the core and cavity"))).clicked())
        && let Some(b) = b
    {
        let mut p = json!({"body": b, "material": MOLD_MATERIALS.get(w.material).map_or("abs", |m| m.id)});
        let mut bad = None;
        for (k, v) in [("shrink", &w.shrink), ("parting", &w.parting), ("margin", &w.margin)] {
            match number(v) {
                Ok(Some(x)) => p[k] = json!(x),
                Ok(None) => {}
                Err(e) => bad = Some(e),
            }
        }
        match bad {
            Some(e) => w.error = Some(e),
            None => run(app, w, "mold.core_cavity", p),
        }
    }
    if let Some(r) = &w.result {
        let size: Vec<String> = r["block"].as_array().into_iter().flatten().filter_map(Value::as_f64).map(|v| format!("{v:.0}")).collect();
        ui_kit::text(
            ui,
            &format!(
                "{} {}  ·  {} {}  ·  {} {} mm",
                tr_label("Core:"),
                r["core"].as_str().unwrap_or(""),
                tr_label("Cavity:"),
                r["cavity"].as_str().unwrap_or(""),
                tr_label("Block"),
                size.join(" × ")
            ),
            ui_kit::Text::Report("mold_line", false),
        );
        ui_kit::text(
            ui,
            tr_label("Hide the part and the cavity to see the core (Browser). Undo takes it all back in one step."),
            ui_kit::Text::Note("mold_how"),
        );
        report_button(app, ui, w);
    }
    error(ui, w);
}

fn fill_page(app: &mut SolveApp, ui: &mut egui::Ui, w: &mut MoldWindow) {
    ui_kit::text(
        ui,
        tr_label(
            "Fills the mold from the gate: the order it fills in, the pressure it takes, weld lines, air traps and walls that freeze first. An estimate to compare gates and walls, not a full mold-filling simulation.",
        ),
        ui_kit::Text::Hint("mold_hint"),
    );
    let b = body_row(app, ui);
    inp(w, "Part", b.as_deref().unwrap_or(""));
    let before = w.process;
    choice_row(ui, "Process", "mold_process", &mut w.process, &["Plastic injection", "Die casting"]);
    inp(w, "Process", if w.process == 1 { "Die casting" } else { "Plastic injection" });
    let process = if w.process == 1 { Process::DieCasting } else { Process::Injection };
    if w.process != before || MOLD_MATERIALS.get(w.material).is_none_or(|m| m.process != process) {
        w.material = MOLD_MATERIALS.iter().position(|m| m.process == process).unwrap_or(0);
    }
    material_row(ui, w, Some(process));
    choice_row(ui, "Gate", "mold_gate", &mut w.gate_auto, &["Auto (suggested)", "At a point"]);
    if w.gate_auto == 1 {
        for (k, label) in ["Gate X (mm)", "Gate Y (mm)", "Gate Z (mm)"].iter().enumerate() {
            if let Some(v) = w.gate.get_mut(k) {
                hint_row(ui, label, v, "0");
            }
        }
    }
    let gate = if w.gate_auto == 1 { format!("X{} Y{} Z{}", w.gate[0], w.gate[1], w.gate[2]) } else { "Auto (suggested)".to_string() };
    inp(w, "Gate", &gate);
    hint_row(ui, "Fill time (s)", &mut w.fill_time, tr_label("auto"));
    let ft = w.fill_time.clone();
    inp(w, "Fill time (s)", &ft);
    const DETAILS: [&str; 3] = ["Fast", "Normal", "Fine (slow)"];
    choice_row(ui, "Detail", "mold_detail", &mut w.detail, &DETAILS);
    inp(w, "Detail", DETAILS[w.detail.min(2)]);
    if (std::mem::take(&mut w.go) || ui.add_enabled(b.is_some(), egui::Button::new(tr_label("Run the fill analysis"))).clicked())
        && let Some(b) = b
    {
        let mut p = json!({"body": b, "material": MOLD_MATERIALS.get(w.material).map_or("abs", |m| m.id), "detail": DETAIL[w.detail.min(2)]});
        let mut bad = None;
        if w.gate_auto == 1 {
            let g: Vec<Result<Option<f64>, String>> = w.gate.iter().map(|v| number(v)).collect();
            match g.as_slice() {
                [Ok(x), Ok(y), Ok(z)] => p["gate"] = json!([x.unwrap_or(0.0), y.unwrap_or(0.0), z.unwrap_or(0.0)]),
                _ => bad = Some(tr_label("The gate must be three numbers").to_string()),
            }
        }
        match number(&w.fill_time) {
            Ok(Some(t)) => p["fill_time"] = json!(t),
            Ok(None) => {}
            Err(e) => bad = Some(e),
        }
        match bad {
            Some(e) => w.error = Some(e),
            None => {
                run(app, w, "mold.flow", p);
                app.mold_show.progress = 0.0;
                app.mold_show.playing = w.result.is_some();
            }
        }
    }
    if let Some(r) = w.result.clone() {
        let die = r["process"] == "die_casting";
        let t = r["fill_time"].as_f64().unwrap_or(0.0);
        let line = |ui: &mut egui::Ui, label: &str, v: String| {
            ui_kit::text(ui, &format!("{}   {v}", tr_label(label)), ui_kit::Text::Report("mold_line", false))
        };
        line(ui, "Fill time", if die { format!("{:.0} ms", t * 1000.0) } else { format!("{t:.2} s") });
        line(
            ui,
            if die { "Casting pressure" } else { "Pressure to fill (at the gate)" },
            format!("{:.0} MPa", r["pressure"].as_f64().unwrap_or(0.0)),
        );
        line(ui, "Longest flow", format!("{:.0} mm", r["flow_length"].as_f64().unwrap_or(0.0)));
        if let Some(g) = r["gate"].as_array() {
            let g: Vec<String> = g.iter().filter_map(Value::as_f64).map(|v| format!("{v:.1}")).collect();
            line(
                ui,
                "Gate at",
                format!(
                    "X{} Y{} Z{}",
                    g.first().cloned().unwrap_or_default(),
                    g.get(1).cloned().unwrap_or_default(),
                    g.get(2).cloned().unwrap_or_default()
                ),
            );
        }
        notes(ui, &r["notes"]);
        ui_kit::text(
            ui,
            &format!("{} {:.2} mm", tr_label("Worked out on cubes of"), r["detail_mm"].as_f64().unwrap_or(0.0)),
            ui_kit::Text::Note("mold_how"),
        );
        report_button(app, ui, w);
    }
    if matches!(app.session.mold_view.as_deref(), Some(MoldView { what: MoldShow::Fill { .. }, .. })) {
        let o = &mut app.mold_show;
        choice_row(ui, "Show", "mold_channel", &mut o.channel, &["When it fills", "Pressure", "Wall thickness"]);
        ui.horizontal(|ui| {
            if ui.button(if o.playing { tr_label("Pause") } else { tr_label("Play the fill") }).clicked() {
                if o.progress >= 1.0 {
                    o.progress = 0.0;
                }
                o.playing = !o.playing;
            }
            ui.add(egui::Slider::new(&mut o.progress, 0.0..=1.0).show_value(false));
            ui.label(format!("{:.0} %", o.progress * 100.0));
        });
        ui.horizontal_wrapped(|ui| {
            ui.checkbox(&mut o.welds, tr_label("Weld lines"));
            ui.checkbox(&mut o.air, tr_label("Air traps"));
            ui.checkbox(&mut o.frozen, tr_label("Freezes first"));
        });
    }
    error(ui, w);
    clear_row(app, ui);
}

fn calc_page(app: &mut SolveApp, ui: &mut egui::Ui, w: &mut MoldWindow) {
    let names: Vec<&str> = CALCS.iter().map(|c| c.0).collect();
    choice_row(ui, "Calculate", "mold_calc", &mut w.calc, &names);
    let (calc_name, cmd, kind) = CALCS.get(w.calc).copied().unwrap_or(CALCS[0]);
    inp(w, "Calculate", calc_name);
    let mut p = json!({"kind": kind});
    // The choices of each kind.
    match kind {
        "injection" => {
            material_row(ui, w, Some(Process::Injection));
            p["material"] = json!(MOLD_MATERIALS.get(w.material).map_or("abs", |m| m.id));
        }
        "die_casting" => {
            if MOLD_MATERIALS.get(w.material).is_none_or(|m| m.process != Process::DieCasting) {
                w.material = MOLD_MATERIALS.iter().position(|m| m.process == Process::DieCasting).unwrap_or(0);
            }
            material_row(ui, w, Some(Process::DieCasting));
            p["material"] = json!(MOLD_MATERIALS.get(w.material).map_or("adc12", |m| m.id));
        }
        "blanking" | "bending" | "drawing" => {
            let names: Vec<&str> = SHEET_MATERIALS.iter().map(|m| m.name).collect();
            choice_row(ui, "Sheet", "mold_sheet", &mut w.sheet, &names);
            p["sheet"] = json!(SHEET_MATERIALS.get(w.sheet).map_or("spcc", |m| m.id));
            inp(w, "Sheet", names.get(w.sheet).copied().unwrap_or(""));
            if kind == "bending" {
                const BEND_NAMES: [&str; 3] = ["V bend", "U bend (channel)", "Wipe (edge) bend"];
                choice_row(ui, "Bend", "mold_bend", &mut w.bend, &BEND_NAMES);
                p["bend"] = json!(BENDS[w.bend.min(2)]);
                inp(w, "Bend", BEND_NAMES[w.bend.min(2)]);
            }
        }
        "bolt" => {
            let names: Vec<&str> = BOLTS.iter().map(|b| b.0).collect();
            choice_row(ui, "Bolt size", "mold_bolt", &mut w.bolt, &names);
            let grades: Vec<&str> = BOLT_GRADES.iter().map(|g| g.0).collect();
            choice_row(ui, "Grade", "mold_grade", &mut w.grade, &grades);
            p["size"] = json!(BOLTS.get(w.bolt).map_or("M10", |b| b.0));
            p["grade"] = json!(BOLT_GRADES.get(w.grade).map_or("10.9", |g| g.0));
            inp(w, "Bolt size", BOLTS.get(w.bolt).map_or("M10", |b| b.0));
            inp(w, "Grade", BOLT_GRADES.get(w.grade).map_or("10.9", |g| g.0));
        }
        "beam" => {
            let names: Vec<&str> = SECTIONS.iter().map(|s| s.0).collect();
            choice_row(ui, "Section", "mold_section", &mut w.section, &names);
            let (section_name, id, dims) = SECTIONS.get(w.section).copied().unwrap_or(SECTIONS[0]);
            p["section"] = json!(id);
            inp(w, "Section", section_name);
            for (k, label, default) in dims {
                let key = format!("{id}_{k}");
                let v = w.value(&key, default);
                hint_row(ui, label, v, default);
                let shown = if v.trim().is_empty() { default.to_string() } else { v.clone() };
                let v = v.clone();
                inp(w, label, &shown);
                match number(&v) {
                    Ok(Some(x)) => p[*k] = json!(x),
                    Ok(None) => p[*k] = json!(default.parse::<f64>().unwrap_or(0.0)),
                    Err(e) => w.error = Some(e),
                }
            }
            let names: Vec<&str> = SUPPORTS.iter().map(|s| s.0).collect();
            choice_row(ui, "Held and loaded", "mold_support", &mut w.support, &names);
            p["support"] = json!(SUPPORTS.get(w.support).map_or("simple_point", |s| s.1));
            inp(w, "Held and loaded", SUPPORTS.get(w.support).map_or("", |s| s.0));
            let metals: Vec<&str> = METALS.iter().map(|m| m.name).collect();
            choice_row(ui, "Material", "mold_metal", &mut w.metal, &metals);
            p["material"] = json!(METALS.get(w.metal).map_or("ss400", |m| m.id));
            inp(w, "Material", METALS.get(w.metal).map_or("", |m| m.name));
        }
        "roller" => {
            let metals: Vec<&str> = METALS.iter().map(|m| m.name).collect();
            choice_row(ui, "Material", "mold_metal", &mut w.metal, &metals);
            p["material"] = json!(METALS.get(w.metal).map_or("ss400", |m| m.id));
            inp(w, "Material", METALS.get(w.metal).map_or("", |m| m.name));
            let names: Vec<&str> = BEARINGS.iter().map(|b| b.0).collect();
            choice_row(ui, "Bearings", "mold_bearing", &mut w.bearing, &names);
            p["bearing"] = json!(BEARINGS.get(w.bearing).map_or("6204", |b| b.0));
            inp(w, "Bearings", BEARINGS.get(w.bearing).map_or("6204", |b| b.0));
        }
        _ => {}
    }
    w.error = None;
    for (k, label, default) in fields(kind) {
        let key = format!("{kind}_{k}");
        let v = w.value(&key, default).clone();
        // The area, volume and wall the check found carry over.
        let mut text = w
            .values
            .get(*k)
            .filter(|_| matches!(*k, "area" | "volume" | "wall") && matches!(kind, "injection" | "die_casting"))
            .cloned()
            .unwrap_or(v);
        hint_row(ui, label, &mut text, if default.is_empty() { tr_label("auto") } else { default });
        if matches!(*k, "area" | "volume" | "wall") && matches!(kind, "injection" | "die_casting") {
            w.values.insert((*k).to_string(), text.clone());
        }
        w.values.insert(key, text.clone());
        inp(w, label, &text);
        match number(&text) {
            Ok(Some(x)) => p[*k] = json!(x),
            Ok(None) => {}
            Err(e) => w.error = Some(e),
        }
    }
    if matches!(kind, "injection" | "die_casting")
        && let Some(b) = body(app)
        && ui.button(tr_label("Area, volume and wall from the part")).clicked()
        && let Ok(r) = app.run("mold.check", json!({"body": b}))
    {
        w.values.insert("area".into(), format!("{:.2}", r["projected_area_cm2"].as_f64().unwrap_or(0.0)));
        w.values.insert("volume".into(), format!("{:.2}", r["volume_cm3"].as_f64().unwrap_or(0.0)));
        w.values.insert("wall".into(), format!("{:.2}", r["wall"]["mean"].as_f64().unwrap_or(2.0)));
    }
    if w.error.is_none() {
        match app.session.execute(cmd, &p) {
            Ok(r) => {
                lines(ui, &r);
                w.result = Some(r);
                w.ran = w.inputs.clone();
                report_button(app, ui, w);
            }
            Err(e) => {
                ui_kit::text(ui, &say(&e.to_string()), ui_kit::Text::Error("mold_error"));
            }
        }
    }
    error(ui, w);
}

/// The "Save the report (PDF)" button under a result.
fn report_button(app: &mut SolveApp, ui: &mut egui::Ui, w: &mut MoldWindow) {
    if ui.button(tr_label("Save the report (PDF)")).clicked() {
        match report(app, w, &crate::draft2d_ui::chrono_free_date()) {
            Ok((bytes, what)) => {
                let name = crate::report_pdf::file_name(&app.session.doc.name, what);
                crate::report_pdf::save(app, bytes, &name);
            }
            Err(e) => w.error = Some(e),
        }
    }
}

/// A number as the window shows it.
fn shown(v: f64) -> String {
    if (v - v.round()).abs() < 1e-9 { format!("{}", v.round() as i64) } else { format!("{v}") }
}

/// The engine's notes for a report: in the UI's language, a "!" one a worry.
fn report_notes(v: &Value) -> Vec<(String, bool)> {
    v.as_array().into_iter().flatten().filter_map(Value::as_str).take(40).map(|n| (say(n.trim_start_matches("! ")), n.starts_with('!'))).collect()
}

/// The part as a report picture from `eye`, each triangle coloured by `colour(k)`.
fn part_scene(view: &MoldView, eye: solidcraft_engine::geom::Vec3, colour: &dyn Fn(usize) -> crate::report_pdf::Rgb) -> crate::report_pdf::Scene {
    let mut s = crate::report_pdf::Scene { eye, ..Default::default() };
    for (k, t) in view.tris.iter().enumerate().take(2_000_000) {
        s.tris.push((*t, colour(k)));
    }
    s
}

/// The page's result as a PDF report (and a word for the file's name).
fn report(app: &SolveApp, w: &MoldWindow, date: &str) -> Result<(Vec<u8>, &'static str), String> {
    use crate::report_pdf::{ISO, Key, Mark, Report, rgb};
    use solidcraft_engine::geom::Vec3;
    let Some(r) = w.result.as_ref() else { return Err(tr_label("Run it first").to_string()) };
    let subject = if app.session.doc.name.is_empty() { tr_label("Mold & Die").to_string() } else { app.session.doc.name.clone() };
    let f = |k: &str| r[k].as_f64().unwrap_or(0.0);
    let row = |label: &str, v: String| (tr_label(label).to_string(), v, false);
    let inputs: Vec<(String, String, bool)> = w.ran.iter().map(|(a, b)| (a.clone(), b.clone(), false)).collect();
    let view = app.session.mold_view.as_deref();
    match w.page {
        0 => {
            let mut rep = Report::new(tr_label("Mold check report"), &subject, date);
            rep.heading(tr_label("What went in"));
            rep.rows(&inputs);
            let a = &r["side_areas"];
            let undercut = a["undercut"].as_f64().unwrap_or(0.0);
            let notes = report_notes(&r["findings"]);
            let level = if undercut > 1e-6 {
                2
            } else if notes.iter().any(|n| n.1) {
                1
            } else {
                0
            };
            rep.heading(tr_label("Result"));
            rep.verdict(
                level,
                tr_label(match level {
                    0 => "PASS: the part moulds in a two-plate mold as it is",
                    1 => "CAUTION: it moulds, but see the notes",
                    _ => "UNDERCUTS: the part needs a slide, a lifter or a change",
                }),
            );
            if let Some(v) = view
                && let MoldShow::Check { sides } = &v.what
            {
                let colour = |k: usize| rgb(sides.get(k).and_then(|s| SIDE_COLOURS.get(*s as usize)).copied().unwrap_or(Color32::GRAY));
                let key = Key {
                    title: tr_label("Sides").to_string(),
                    swatches: [(0, "Cavity side"), (1, "Core side"), (2, "No draft"), (3, "Undercut")]
                        .iter()
                        .map(|(i, l)| (rgb(SIDE_COLOURS[*i]), tr_label(l).to_string()))
                        .collect(),
                    ..Key::default()
                };
                rep.picture(&part_scene(v, ISO, &colour), 92.0, tr_label("Seen from above (the cavity side)"), Some(&key));
                rep.picture(&part_scene(v, Vec3::new(1.0, -1.0, -1.0), &colour), 92.0, tr_label("Seen from below (the core side)"), Some(&key));
            }
            rep.rows(&[
                row("Projected area", format!("{:.1} cm²", f("projected_area_cm2"))),
                row("Volume", format!("{:.2} cm³", f("volume_cm3"))),
                row("Weight", format!("{:.1} g", f("mass_g"))),
                row(
                    "Wall thickness (thinnest / mean / thickest)",
                    format!(
                        "{:.2} / {:.2} / {:.2} mm",
                        r["wall"]["thinnest"].as_f64().unwrap_or(0.0),
                        r["wall"]["mean"].as_f64().unwrap_or(0.0),
                        r["wall"]["thickest"].as_f64().unwrap_or(0.0)
                    ),
                ),
                row("Cavity side / core side", format!("{:.0} / {:.0} mm²", a["cavity"].as_f64().unwrap_or(0.0), a["core"].as_f64().unwrap_or(0.0))),
                (
                    tr_label("No draft / undercut").to_string(),
                    format!("{:.0} / {undercut:.0} mm²", a["no_draft"].as_f64().unwrap_or(0.0)),
                    undercut > 1e-6,
                ),
                row("Parting height", format!("{:.2} mm", f("parting"))),
            ]);
            rep.heading(tr_label("Notes"));
            rep.notes(&notes);
            Ok((rep.finish(), "mold-check-report"))
        }
        1 => {
            let mut rep = Report::new(tr_label("Core and cavity report"), &subject, date);
            rep.heading(tr_label("What went in"));
            rep.rows(&inputs);
            let size: Vec<String> = r["block"].as_array().into_iter().flatten().filter_map(Value::as_f64).map(|v| format!("{v:.0}")).collect();
            rep.heading(tr_label("Result"));
            rep.rows(&[
                row("Core:", r["core"].as_str().unwrap_or("").to_string()),
                row("Cavity:", r["cavity"].as_str().unwrap_or("").to_string()),
                row("Block", format!("{} mm", size.join(" × "))),
            ]);
            rep.notes(&[(tr_label("The block is the part's size grown by the shrinkage; the core is below the parting height, the cavity above. The mold opens along +Z.").to_string(), false)]);
            Ok((rep.finish(), "core-cavity-report"))
        }
        2 => {
            let die = r["process"] == "die_casting";
            let mut rep = Report::new(tr_label(if die { "Die casting fill report" } else { "Injection fill report" }), &subject, date);
            rep.heading(tr_label("What went in"));
            rep.rows(&inputs);
            let notes = report_notes(&r["notes"]);
            let level = u8::from(notes.iter().any(|n| n.1));
            rep.heading(tr_label("Result"));
            rep.verdict(level, tr_label(if level == 0 { "PASS: no problems found in the estimate" } else { "CAUTION: see the notes" }));
            let t = f("fill_time");
            let mut rows = vec![
                row("Fill time", if die { format!("{:.0} ms", t * 1000.0) } else { format!("{t:.2} s") }),
                row(if die { "Casting pressure" } else { "Pressure to fill (at the gate)" }, format!("{:.0} MPa", f("pressure"))),
                row("Longest flow", format!("{:.0} mm", f("flow_length"))),
            ];
            if let Some(g) = r["gate"].as_array() {
                let g: Vec<String> = g.iter().filter_map(Value::as_f64).map(|v| format!("{v:.1}")).collect();
                rows.push(row(
                    "Gate at",
                    format!(
                        "X{} Y{} Z{}",
                        g.first().cloned().unwrap_or_default(),
                        g.get(1).cloned().unwrap_or_default(),
                        g.get(2).cloned().unwrap_or_default()
                    ),
                ));
            }
            rows.push(row("Worked out on cubes of", format!("{:.2} mm", f("detail_mm"))));
            rep.rows(&rows);
            if let Some(v) = view
                && let MoldShow::Fill { time, pressure, wall, fill_time, gate, last, welds, air, frozen, die, .. } = &v.what
            {
                let mean = |a: &[[f32; 3]], k: usize| a.get(k).map_or(f32::NAN, |c| (c[0] + c[1] + c[2]) / 3.0);
                let range = |a: &[[f32; 3]]| {
                    let lo = a.iter().flatten().copied().filter(|v| v.is_finite()).fold(f32::INFINITY, f32::min);
                    let hi = a.iter().flatten().copied().filter(|v| v.is_finite()).fold(f32::NEG_INFINITY, f32::max);
                    if lo.is_finite() && hi.is_finite() { (lo, hi.max(lo + 1e-6)) } else { (0.0, 1.0) }
                };
                let grey = (0.47, 0.47, 0.47);
                let paint = |a: &[[f32; 3]], lo: f32, hi: f32, reversed: bool| -> Vec<crate::report_pdf::Rgb> {
                    (0..v.tris.len())
                        .map(|k| {
                            let m = mean(a, k);
                            if m.is_finite() {
                                let f = (m - lo) / (hi - lo);
                                rgb(ramp(if reversed { 1.0 - f } else { f }))
                            } else {
                                grey
                            }
                        })
                        .collect()
                };
                let by = |cols: Vec<crate::report_pdf::Rgb>| move |k: usize| cols.get(k).copied().unwrap_or(grey);
                let marked = |mut s: crate::report_pdf::Scene| {
                    for q in welds.iter().take(400) {
                        s.marks.push((*q, Mark::Dot((0.59, 0.16, 0.78), 0.8)));
                    }
                    for q in air.iter().take(60) {
                        s.marks.push((*q, Mark::Ring((0.86, 0.12, 0.12), 1.6)));
                    }
                    if !*die {
                        for q in frozen.iter().take(200) {
                            s.marks.push((*q, Mark::Cross((0.1, 0.75, 0.95))));
                        }
                    }
                    s.marks.push((*last, Mark::Label((1.0, 0.0, 0.78), tr_label("Fills last").to_string())));
                    s.marks.push((*gate, Mark::Label((1.0, 0.55, 0.0), tr_label("Gate").to_string())));
                    s
                };
                let ms = *fill_time < 0.2;
                let key = Key {
                    title: tr_label("When it fills").to_string(),
                    lo: 0.0,
                    hi: if ms { fill_time * 1000.0 } else { *fill_time },
                    unit: if ms { "ms".into() } else { "s".into() },
                    decimals: if ms { 0 } else { 2 },
                    foot: vec![tr_label("Purple dots: weld lines").to_string(), tr_label("Red rings: air traps").to_string()],
                    ..Key::default()
                };
                rep.picture(
                    &marked(part_scene(v, ISO, &by(paint(time, 0.0, (*fill_time as f32).max(1e-9), false)))),
                    100.0,
                    tr_label("The order it fills in, from the gate"),
                    Some(&key),
                );
                let (plo, phi) = range(pressure);
                let key =
                    Key { title: tr_label("Pressure").to_string(), lo: 0.0, hi: f64::from(phi), unit: "MPa".into(), decimals: 1, ..Key::default() };
                rep.picture(
                    &part_scene(v, ISO, &by(paint(pressure, plo.min(0.0), phi, false))),
                    92.0,
                    tr_label("The pressure at the end of the fill"),
                    Some(&key),
                );
                let (wlo, whi) = range(wall);
                let key = Key {
                    title: tr_label("Wall thickness").to_string(),
                    lo: f64::from(wlo),
                    hi: f64::from(whi),
                    unit: "mm".into(),
                    decimals: 2,
                    reversed: true,
                    ..Key::default()
                };
                rep.picture(&part_scene(v, ISO, &by(paint(wall, wlo, whi, true))), 92.0, tr_label("Wall thickness: thin walls red"), Some(&key));
            }
            rep.heading(tr_label("Notes"));
            let mut notes = notes;
            notes.push((tr_label("An estimate to compare gates and walls, not a full mold-filling simulation.").to_string(), false));
            rep.notes(&notes);
            Ok((rep.finish(), "fill-report"))
        }
        _ => {
            let (name, _, _) = CALCS.get(w.calc).copied().unwrap_or(CALCS[0]);
            let mut rep = Report::new(tr_label(name), &subject, date);
            rep.heading(tr_label("What went in"));
            rep.rows(&inputs);
            rep.heading(tr_label("Result"));
            let lines: Vec<(String, String, String)> = r["lines"]
                .as_array()
                .into_iter()
                .flatten()
                .take(60)
                .map(|l| {
                    (
                        tr_label(l["label"].as_str().unwrap_or("")).to_string(),
                        format!("{} {}", shown(l["value"].as_f64().unwrap_or(0.0)), l["unit"].as_str().unwrap_or("")),
                        l["how"].as_str().unwrap_or("").to_string(),
                    )
                })
                .collect();
            rep.worked(&lines);
            let notes = report_notes(&r["notes"]);
            if notes.iter().any(|n| n.1) {
                rep.verdict(1, tr_label("CAUTION: see the notes"));
            }
            if !notes.is_empty() {
                rep.heading(tr_label("Notes"));
                rep.notes(&notes);
            }
            Ok((rep.finish(), "calculation"))
        }
    }
}

const DETAIL: [usize; 3] = [150_000, 400_000, 1_000_000];
const BENDS: [&str; 3] = ["v", "u", "wipe"];

/// The colours of the sides: cavity, core, no draft, undercut.
pub const SIDE_COLOURS: [Color32; 4] =
    [Color32::from_rgb(70, 185, 95), Color32::from_rgb(70, 140, 230), Color32::from_rgb(240, 200, 40), Color32::from_rgb(225, 60, 50)];

/// Blue (low) through green and yellow to red (high).
pub fn ramp(t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let stops = [
        (0.0, [40.0, 70.0, 220.0]),
        (0.33, [40.0, 200.0, 220.0]),
        (0.55, [70.0, 200.0, 80.0]),
        (0.78, [240.0, 210.0, 40.0]),
        (1.0, [225.0, 50.0, 40.0]),
    ];
    for k in 1..stops.len() {
        let (t0, c0) = stops[k - 1];
        let (t1, c1) = stops[k];
        if t <= t1 {
            let f = (t - t0) / (t1 - t0);
            return Color32::from_rgb((c0[0] + (c1[0] - c0[0]) * f) as u8, (c0[1] + (c1[1] - c0[1]) * f) as u8, (c0[2] + (c1[2] - c0[2]) * f) as u8);
        }
    }
    Color32::from_rgb(225, 50, 40)
}

/// The part coloured over the model in the 3D view: a check by side, a fill by when it fills
/// (up to the fill shown so far), its pressure or wall; the gate, weld lines, air traps.
pub fn overlay(app: &SolveApp, painter: &egui::Painter, proj: &Proj) {
    let Some(view) = app.session.mold_view.clone() else { return };
    if !app.session.body_visible(&view.body) {
        return;
    }
    let o = &app.mold_show;
    // Each triangle's colour, or None (not filled yet: left as the model shows it).
    let (lo, hi, title): (f32, f32, &str) = match &view.what {
        MoldShow::Check { .. } => (0.0, 1.0, ""),
        MoldShow::Fill { time, pressure, wall, fill_time, .. } => match o.channel {
            1 => (0.0, pressure.iter().flatten().copied().filter(|v| v.is_finite()).fold(0.0, f32::max).max(1e-6), "MPa"),
            2 => {
                let lo = wall.iter().flatten().copied().filter(|v| v.is_finite()).fold(f32::INFINITY, f32::min);
                let hi = wall.iter().flatten().copied().filter(|v| v.is_finite()).fold(0.0, f32::max);
                (if lo.is_finite() { lo } else { 0.0 }, hi.max(1e-6), "mm")
            }
            _ => {
                let _ = time;
                (0.0, *fill_time as f32, if *fill_time < 0.2 { "ms" } else { "s" })
            }
        },
    };
    // Each corner's colour: a check by side; a fill by its value where the melt has come to,
    // pale grey ahead of the front.
    let unfilled = Color32::from_rgb(205, 210, 218);
    let colours = |k: usize| -> [Color32; 3] {
        match &view.what {
            MoldShow::Check { sides } => [sides.get(k).and_then(|s| SIDE_COLOURS.get(*s as usize)).copied().unwrap_or(unfilled); 3],
            MoldShow::Fill { time, pressure, wall, fill_time, .. } => {
                let cut = f64::from(o.progress) * fill_time + 1e-9;
                let tk = time.get(k).copied().unwrap_or([f32::NAN; 3]);
                let vk = match o.channel {
                    1 => pressure.get(k).copied(),
                    2 => wall.get(k).copied(),
                    _ => Some(tk),
                }
                .unwrap_or([f32::NAN; 3]);
                [0, 1, 2].map(|i| {
                    let (t, v) = (tk[i], vk[i]);
                    if !t.is_finite() || !v.is_finite() {
                        Color32::from_gray(120)
                    } else if f64::from(t) > cut {
                        unfilled
                    } else {
                        let f = (v - lo) / (hi - lo).max(1e-6);
                        ramp(if o.channel == 2 { 1.0 - f } else { f })
                    }
                })
            }
        }
    };
    // Facing the camera, far ones first.
    let mut tris: Vec<(f64, [Pos2; 3], [Color32; 3])> = Vec::new();
    for (k, t) in view.tris.iter().enumerate().take(800_000) {
        let centre = (t[0] + t[1] + t[2]) * (1.0 / 3.0);
        let (Some(a), Some(b), Some(cc), Some(sc)) = (proj.to_screen(t[0]), proj.to_screen(t[1]), proj.to_screen(t[2]), proj.to_screen(centre))
        else {
            continue;
        };
        let (origin, dir) = proj.ray(sc);
        let n = view.normals.get(k).copied().unwrap_or_default();
        if n.dot(dir) > 0.0 {
            continue;
        }
        // Lit a little so the shape reads.
        let shade = (0.6 + 0.4 * (-n.dot(dir)).clamp(0.0, 1.0)) as f32;
        let lit =
            |c: Color32| Color32::from_rgb((f32::from(c.r()) * shade) as u8, (f32::from(c.g()) * shade) as u8, (f32::from(c.b()) * shade) as u8);
        tris.push(((centre - origin).dot(dir), [a, b, cc], colours(k).map(lit)));
    }
    tris.sort_by(|a, b| b.0.total_cmp(&a.0));
    let mut mesh = egui::Mesh::default();
    for (_, pts, cols) in &tris {
        let i = mesh.vertices.len() as u32;
        for (p, c) in pts.iter().zip(cols) {
            mesh.vertices.push(egui::epaint::Vertex { pos: *p, uv: egui::epaint::WHITE_UV, color: *c });
        }
        mesh.indices.extend([i, i + 1, i + 2]);
        if mesh.vertices.len() > 60_000 {
            painter.add(egui::Shape::mesh(std::mem::take(&mut mesh)));
        }
    }
    if !mesh.vertices.is_empty() {
        painter.add(egui::Shape::mesh(mesh));
    }
    if let MoldShow::Fill { gate, last, welds, air, frozen, die, .. } = &view.what {
        let marks = |pts: &[solidcraft_engine::geom::Vec3], f: &dyn Fn(Pos2)| {
            for q in pts.iter().take(400) {
                if let Some(s) = proj.to_screen(*q) {
                    f(s);
                }
            }
        };
        if o.welds {
            marks(welds, &|s| {
                painter.circle_filled(s, 3.0, Color32::from_rgb(150, 40, 200));
            });
        }
        if o.air {
            marks(air, &|s| {
                painter.circle_stroke(s, 6.0, Stroke::new(2.0, Color32::WHITE));
                painter.circle_stroke(s, 4.0, Stroke::new(1.5, Color32::from_rgb(220, 30, 30)));
            });
        }
        if o.frozen && !*die {
            marks(frozen, &|s| {
                painter.line_segment([s + vec2(-4.0, -4.0), s + vec2(4.0, 4.0)], Stroke::new(2.0, Color32::from_rgb(40, 220, 255)));
                painter.line_segment([s + vec2(-4.0, 4.0), s + vec2(4.0, -4.0)], Stroke::new(2.0, Color32::from_rgb(40, 220, 255)));
            });
        }
        if let Some(s) = proj.to_screen(*gate) {
            painter.circle_filled(s, 8.0, Color32::from_rgb(255, 140, 0));
            painter.circle_stroke(s, 8.0, Stroke::new(2.0, Color32::BLACK));
            painter.text(
                s + vec2(11.0, -11.0),
                egui::Align2::LEFT_BOTTOM,
                tr_label("Gate"),
                egui::FontId::proportional(13.0),
                Color32::from_rgb(255, 140, 0),
            );
        }
        if o.progress >= 1.0
            && let Some(s) = proj.to_screen(*last)
        {
            painter.circle_stroke(s, 9.0, Stroke::new(2.5, Color32::from_rgb(255, 0, 200)));
            painter.text(
                s + vec2(12.0, 12.0),
                egui::Align2::LEFT_TOP,
                tr_label("Fills last"),
                egui::FontId::proportional(13.0),
                Color32::from_rgb(255, 0, 200),
            );
        }
        // The colour key.
        let r = Rect::from_min_size(pos2(proj.rect.left() + 16.0, proj.rect.bottom() - 150.0), vec2(16.0, 120.0));
        for k in 0..24 {
            let f0 = k as f32 / 24.0;
            let band = Rect::from_min_max(pos2(r.left(), r.bottom() - r.height() * (f0 + 1.0 / 24.0)), pos2(r.right(), r.bottom() - r.height() * f0));
            painter.rect_filled(band, 0.0, ramp(if o.channel == 2 { 1.0 - f0 } else { f0 }));
        }
        let fmt = |v: f32| if title == "ms" { format!("{:.0} ms", v * 1000.0) } else { format!("{v:.2} {title}") };
        let ink = Color32::from_gray(235);
        painter.text(r.right_top() + vec2(6.0, 0.0), egui::Align2::LEFT_TOP, fmt(hi), egui::FontId::proportional(12.0), ink);
        painter.text(r.right_bottom() + vec2(6.0, 0.0), egui::Align2::LEFT_BOTTOM, fmt(lo), egui::FontId::proportional(12.0), ink);
        let name = [tr_label("When it fills"), tr_label("Pressure"), tr_label("Wall thickness")][o.channel.min(2)];
        painter.text(r.left_top() + vec2(0.0, -6.0), egui::Align2::LEFT_BOTTOM, name, egui::FontId::proportional(13.0), ink);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Owner: a box part checked, filled and the forces worked out from the MOLD window.
    #[test]
    fn the_mold_window_checks_fills_and_calculates() {
        let mut app = SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
        app.run("solid.box", json!({"length": 100, "width": 60, "height": 3})).unwrap();
        for id in [
            "mold.check",
            "mold.core_cavity",
            "mold.flow",
            "mold.ribbon.die_flow",
            "mold.calc",
            "mold.ribbon.bolt",
            "calc.machine",
            "mold.ribbon.conveyor",
        ] {
            assert!(MoldWindow::for_command(id).is_some(), "{id}");
        }
        assert_eq!(MoldWindow::for_command("mold.ribbon.die_flow").map(|w| w.process), Some(1));
        let mut w = MoldWindow::new(0);
        run(&mut app, &mut w, "mold.check", json!({"body": "Body1"}));
        assert!(w.result.is_some() && app.session.mold_view.is_some());
        run(&mut app, &mut w, "mold.flow", json!({"body": "Body1", "material": "pp", "detail": 50000}));
        assert!(w.result.as_ref().is_some_and(|r| r["fill_time"].as_f64().unwrap_or(0.0) > 0.0));
        // Every calculator gives numbers with its defaults.
        for (_, cmd, kind) in CALCS {
            let mut p = json!({"kind": kind});
            for (k, _, d) in fields(kind) {
                if let Ok(Some(x)) = number(d) {
                    p[*k] = json!(x);
                }
            }
            if *kind == "beam" {
                p["section"] = json!("box");
                for (k, v) in [("b", 50), ("h", 50), ("t", 2)] {
                    p[k] = json!(v);
                }
            }
            let r = app.session.execute(cmd, &p).unwrap_or_else(|e| panic!("{kind}: {e}"));
            assert!(!r["lines"].as_array().unwrap().is_empty(), "{kind}");
        }
        assert_eq!(number("12.5 mm"), Ok(Some(12.5)));
        // The reports: the check, the fill and a calculator, each a PDF with its numbers.
        let mut w = MoldWindow::new(0);
        w.inputs = vec![("Part".into(), "Body1".into())];
        run(&mut app, &mut w, "mold.check", json!({"body": "Body1"}));
        let (pdf, _) = report(&app, &w, "2026-12-14").unwrap();
        let t = String::from_utf8_lossy(&pdf);
        assert!(t.contains("(Mold check report)") && t.contains("(Body1)") && t.contains("(Cavity side)"), "check report");
        let mut w = MoldWindow::new(2);
        run(&mut app, &mut w, "mold.flow", json!({"body": "Body1", "material": "pp", "detail": 50000}));
        let (pdf, _) = report(&app, &w, "2026-12-14").unwrap();
        let t = String::from_utf8_lossy(&pdf);
        assert!(t.contains("(Injection fill report)") && t.contains("(Gate)") && t.contains("(When it fills)"), "fill report");
        let mut w = MoldWindow::new(3);
        w.result = Some(app.run("mold.calc", json!({"kind": "bolt", "size": "M10", "grade": "10.9"})).unwrap());
        let (pdf, _) = report(&app, &w, "2026-12-14").unwrap();
        assert!(String::from_utf8_lossy(&pdf).contains("(Injection clamping force)"), "the calculator's name heads its report");
        assert!(number("abc").is_err());
        assert_eq!(number(""), Ok(None));
    }
}
