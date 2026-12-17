//! The setup sheet: A4 pages for the machine operator, made from the CAM operations. The
//! stock to saw and how it is held (a top view with G54's X0 Y0, a side view in the vise with Z0
//! and the grip), the tools with how far each stands out of its holder, the operations in order
//! with their speeds, feeds and times, and the notes for setting the machine up.

use std::fmt::Write as _;

use egui::pos2;
use serde_json::Value;
use solidcraft_engine::doc::cam_sim::{SimKind, read};
use solidcraft_engine::doc::cam_tools::CamTool;
use solidcraft_engine::doc::draft2d::Draft2d;

/// The language the sheet is written in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SheetLang {
    English,
    /// Thai, with the shop's English words (Tool, Holder, Stick-out, G54…) kept as they are said.
    #[default]
    Thai,
    /// English with the Thai beside it.
    Both,
}

impl SheetLang {
    pub fn label(self) -> &'static str {
        match self {
            SheetLang::English => "English",
            SheetLang::Thai => "ไทย",
            SheetLang::Both => "English + ไทย",
        }
    }

    /// The text in this language (both: English, then the Thai).
    fn t(self, en: &str, th: &str) -> String {
        match self {
            SheetLang::English => en.to_string(),
            SheetLang::Thai => th.to_string(),
            SheetLang::Both => format!("{en}  {th}"),
        }
    }
}

/// A page being written, in millimetres from the bottom left corner.
struct Page {
    c: String,
}

type Rgb = (f32, f32, f32);
const INK: Rgb = (0.12, 0.16, 0.22);
const GREY: Rgb = (0.42, 0.47, 0.54);
const BLUE: Rgb = (0.14, 0.43, 0.68);
const RED: Rgb = (0.82, 0.22, 0.2);
const GREEN: Rgb = (0.15, 0.55, 0.3);

impl Page {
    /// Text at (x, y) mm, `size` in points (the page is drawn in millimetres).
    fn text(&mut self, x: f64, y: f64, size: f64, s: &str, (r, g, b): Rgb) {
        let size = size * 25.4 / 72.0;
        if crate::drawing_workspace::pdf_has_thai(s) {
            if let Some((hex, _)) = crate::drawing_workspace::pdf_thai_run(s, size as f32) {
                let _ = writeln!(
                    self.c,
                    "BT {r:.3} {g:.3} {b:.3} rg /F2 {size:.3} Tf {} <{hex}> Tj ET",
                    crate::drawing_workspace::pdf_text_place(pos2(x as f32, y as f32), 0.0, 0.0)
                );
            }
            return;
        }
        let mut esc = String::new();
        for ch in s.chars() {
            let b = if (ch as u32) < 256 { ch as u32 as u8 } else { b'?' };
            match b {
                b'(' | b')' | b'\\' => {
                    esc.push('\\');
                    esc.push(b as char);
                }
                32..=126 => esc.push(b as char),
                _ => {
                    let _ = write!(esc, "\\{b:03o}");
                }
            }
        }
        let _ = writeln!(
            self.c,
            "BT {r:.3} {g:.3} {b:.3} rg /F1 {size:.3} Tf {} ({esc}) Tj ET",
            crate::drawing_workspace::pdf_text_place(pos2(x as f32, y as f32), 0.0, 0.0)
        );
    }

    fn line(&mut self, a: (f64, f64), b: (f64, f64), w: f64, (r, g, bl): Rgb) {
        let _ = writeln!(self.c, "{r:.3} {g:.3} {bl:.3} RG {w:.3} w {:.3} {:.3} m {:.3} {:.3} l S", a.0, a.1, b.0, b.1);
    }

    fn dashed(&mut self, a: (f64, f64), b: (f64, f64), w: f64, col: Rgb) {
        let _ = writeln!(self.c, "[1.5 1] 0 d");
        self.line(a, b, w, col);
        let _ = writeln!(self.c, "[] 0 d");
    }

    fn rect(&mut self, x: f64, y: f64, w: f64, h: f64, line: f64, stroke: Rgb, fill: Option<Rgb>) {
        let (r, g, b) = stroke;
        match fill {
            Some((fr, fg, fb)) => {
                let _ = writeln!(self.c, "{fr:.3} {fg:.3} {fb:.3} rg {r:.3} {g:.3} {b:.3} RG {line:.3} w {x:.3} {y:.3} {w:.3} {h:.3} re B");
            }
            None => {
                let _ = writeln!(self.c, "{r:.3} {g:.3} {b:.3} RG {line:.3} w {x:.3} {y:.3} {w:.3} {h:.3} re S");
            }
        }
    }

    fn fill(&mut self, x: f64, y: f64, w: f64, h: f64, (r, g, b): Rgb) {
        let _ = writeln!(self.c, "{r:.3} {g:.3} {b:.3} rg {x:.3} {y:.3} {w:.3} {h:.3} re f");
    }

    fn arrow(&mut self, a: (f64, f64), b: (f64, f64), col: Rgb) {
        self.line(a, b, 0.5, col);
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let l = (dx * dx + dy * dy).sqrt().max(1e-9);
        let (ux, uy) = (dx / l, dy / l);
        let (r, g, bl) = col;
        let p1 = (b.0 - ux * 2.4 - uy * 1.0, b.1 - uy * 2.4 + ux * 1.0);
        let p2 = (b.0 - ux * 2.4 + uy * 1.0, b.1 - uy * 2.4 - ux * 1.0);
        let _ = writeln!(self.c, "{r:.3} {g:.3} {bl:.3} rg {:.3} {:.3} m {:.3} {:.3} l {:.3} {:.3} l f", b.0, b.1, p1.0, p1.1, p2.0, p2.1);
    }

    /// A section heading with a rule under it.
    fn heading(&mut self, y: f64, lang: SheetLang, en: &str, th: &str) {
        self.fill(12.0, y - 1.6, 186.0, 6.2, (0.9, 0.94, 0.98));
        match lang {
            SheetLang::English => self.text(14.0, y, 9.5, en, BLUE),
            SheetLang::Thai => self.text(14.0, y, 9.5, &format!("{}  {th}", en.split_whitespace().next().unwrap_or("")), BLUE),
            SheetLang::Both => {
                self.text(14.0, y, 9.5, en, BLUE);
                self.text(14.0 + 2.1 * en.len() as f64 + 4.0, y, 9.0, th, BLUE);
            }
        }
    }
}

fn n(v: f64) -> String {
    let r = (v * 100.0).round() / 100.0;
    if (r - r.round()).abs() < 1e-9 { format!("{}", r.round() as i64) } else { format!("{r}") }
}

fn minutes(m: f64) -> String {
    let s = (m * 60.0).round() as i64;
    if s>=3600 { format!("{}h {:02}m {:02}s",s/3600,s/60%60,s%60) } else {format!("{}m {:02}s",s/60,s%60)}
}

/// An operation's name in Thai (the names Auto CAM gives; others as they are).
fn op_name_th(name: &str) -> String {
    let pairs = [
        ("3D rest waterline", "เดินรอบผนัง มีดเล็ก"),
        ("3D rest finish", "เก็บละเอียด มีดเล็ก"),
        ("3D rest rough", "กัดเก็บเศษ"),
        ("3D waterline", "เดินรอบผนัง"),
        ("3D finish", "เก็บละเอียด 3D"),
        ("3D rough", "กัดหยาบ 3D"),
        ("Face", "ปาดหน้า"),
        ("Spot", "เจาะนำศูนย์"),
        ("Drill", "เจาะรู"),
        ("Chamfer", "ลบคม"),
        ("Profile", "กัดรอบ"),
        ("Pocket", "กัดช่อง"),
    ];
    for (en, th) in pairs {
        if let Some(rest) = name.strip_prefix(en) {
            let rest = rest.replace(" mm", " มม.");
            return format!("{en}{rest} ({th})").chars().take(34).collect();
        }
    }
    name.chars().take(26).collect()
}

/// The minutes each operation takes, from the program read back (each operation's moves follow
/// its "(NAME - Tn Dd)" line).
fn op_minutes(code: &str, count: usize, page: &Draft2d) -> Vec<f64> {
    let sim = read(code, SimKind::Mill, &page.machine_or_default());
    let starts: Vec<usize> =
        code.lines().enumerate().filter(|(_, l)| l.starts_with('(') && l.contains(" - T") && l.contains(" D")).map(|(i, _)| i).collect();
    let mut out = vec![0.0; count];
    for s in &sim.segs {
        let k = starts.partition_point(|&l| l <= s.line);
        if k > 0
            && let Some(slot) = out.get_mut(k - 1)
        {
            *slot += s.t1 - s.t0;
        }
    }
    out
}

/// The setup sheet as a PDF, from the page's operations and what `cam.gcode` gave (`made`: its
/// gcode, stock, setup and minutes).
pub fn pdf(page: &Draft2d, made: &Value, name: &str, date: &str, lang: SheetLang) -> Result<Vec<u8>, String> {
    let ops: Vec<_> = page.cam.iter().filter(|o| o.enabled).cloned().collect();
    if ops.is_empty() {
        return Err("there are no operations: make the program first".into());
    }
    let code = made["gcode"].as_str().unwrap_or_default();
    let lib = page.tool_library();
    let material = page.material.unwrap_or_default();
    let mach = page.machine_or_default();
    let stops: Vec<&str> = made["checks"].as_array().into_iter().flatten()
        .filter(|c| c["severity"]=="stop").filter_map(|c|c["text"].as_str()).collect();
    let alarms = made["simulation_alarms"].as_u64().unwrap_or(0);
    let blocked = !stops.is_empty() || alarms>0;
    let total = made["minutes"].as_f64().unwrap_or(0.0);
    let times = op_minutes(code, ops.len(), page);
    let mut p = Page { c: String::new() };
    let mm = 72.0 / 25.4;
    let _ = writeln!(p.c, "{mm:.5} 0 0 {mm:.5} 0 0 cm 1 J 1 j");
    let mut pages = Vec::new();
    let mut flush = |p: &mut Page| {
        if blocked {
            p.fill(0.0,0.0,210.0,11.0,RED);
            p.text(12.0,4.0,9.0,"DRAFTNEW   /   SETUP SHEET      -      STOP      -      DO NOT RUN ON A MACHINE",(1.0,1.0,1.0));
        } else {
            p.text(12.0,6.0,6.5,&lang.t("Check the program in the simulator before cutting.", "ตรวจโปรแกรมในตัวจำลองก่อนกัดจริงทุกครั้ง"),GREY);
        }
        pages.push(crate::drawing_workspace::PdfPage { content: std::mem::take(&mut p.c), w: 210.0 * mm as f32, h: 297.0 * mm as f32, images: Vec::new() });
        let _ = writeln!(p.c, "{mm:.5} 0 0 {mm:.5} 0 0 cm 1 J 1 j");
        p.text(12.,284.,10.,&format!("DraftNew CAM  /  {name}  /  {}",pages.len()+1),BLUE);
    };
    // The heading.
    p.fill(0.0, 279.0, 210.0, 18.0, (0.08, 0.17, 0.33));
    match lang {
        SheetLang::English => p.text(12.0, 287.0, 15.0, "SETUP SHEET", (1.0, 1.0, 1.0)),
        SheetLang::Thai => p.text(12.0, 287.0, 15.0, "ใบเซ็ตงานหน้าเครื่อง", (1.0, 1.0, 1.0)),
        SheetLang::Both => {
            p.text(12.0, 287.0, 15.0, "SETUP SHEET", (1.0, 1.0, 1.0));
            p.text(66.0, 287.0, 13.0, "ใบเซ็ตงานหน้าเครื่อง", (1.0, 1.0, 1.0));
        }
    }
    p.text(12.0, 281.5, 8.5, &format!("{name}   O1000   {date}"), (0.8, 0.87, 0.97));
    p.text(140.0, 287.0, 8.5, &format!("{}: {}", lang.t("Machine", "เครื่อง"), mach.name), (1.0, 1.0, 1.0));
    p.text(140.0, 282.0, 8.5, &format!("{}  max {} rpm", mach.spindle, n(mach.max_rpm)), (0.8, 0.87, 0.97));
    let mut y = 271.0;
    p.text(12.0, y, 9.0, &format!("{}: {}", lang.t("Material", "วัสดุ"), material.label()), INK);
    p.text(62.0, y, 9.0, &format!("{}: {}", if lang == SheetLang::Thai { "ขั้นตอน" } else { "Operations" }, ops.len()), INK);
    p.text(
        100.0,
        y,
        9.0,
        &if lang == SheetLang::Thai {
            format!("โปรแกรม {} บรรทัด", code.lines().count())
        } else {
            format!("Program: {} lines", code.lines().count())
        },
        INK,
    );
    p.text(150.0, y, 9.0, &format!("{}: {}", if lang == SheetLang::Thai { "เวลากัด" } else { "Cycle time" }, minutes(total)), RED);
    // 1. The stock and how it is held.
    y -= 9.0;
    p.heading(y, lang, "1  STOCK AND HOLDING", "Stock และการจับงาน");
    y -= 7.0;
    let vise = made["fixture_vise"].as_bool().unwrap_or_else(|| made["setup"].as_array().into_iter().flatten()
        .filter_map(Value::as_str).any(|l| l.contains("vise")));
    let mut setup: Vec<String> =
        made["setup"].as_array().into_iter().flatten().filter_map(Value::as_str).filter(|l| !l.starts_with('!')).map(str::to_string).collect();
    if lang == SheetLang::Thai {
        // The same, written from the stock's numbers.
        let st = &made["stock"];
        let g = |v: &Value, i: usize| v.get(i).and_then(Value::as_f64).unwrap_or(0.0);
        let size = |v: &Value| [g(v, 0), g(v, 1), g(v, 2)];
        let s3 = size(&st["size"]);
        let (plo, phi, ph) = (
            (g(&st["part"]["lo"], 0), g(&st["part"]["lo"], 1)),
            (g(&st["part"]["hi"], 0), g(&st["part"]["hi"], 1)),
            st["part"]["height"].as_f64().unwrap_or(0.0),
        );
        let under = (-ph - st["bottom"].as_f64().unwrap_or(0.0)).max(0.0);

        setup = vec![
            format!(
                "Stock: {} × {} × {} มม. {} (ชิ้นงาน {} × {} × {})",
                n(s3[0]),
                n(s3[1]),
                n(s3[2]),
                material.label(),
                n(phi.0 - plo.0),
                n(phi.1 - plo.1),
                n(ph)
            ),
            if vise {
                format!("Setup 1: จับ Vise เนื้อเผื่อใต้ชิ้นงาน {} มม.  G54: X0 Y0 และ Z0 ตามรูป", n(under))
            } else {
                "Setup 1: วางบน Parallel ยึดด้วย Clamp  G54: X0 Y0 และ Z0 ตามรูป".to_string()
            },
            if ops.iter().all(|o|o.kind==solidcraft_engine::doc::cam2d::CamKind::Face) {
                "ปาดหน้าเท่านั้น ยังไม่มีขั้นตอนกัดด้านล่างในโปรแกรมนี้".into()
            } else {format!("Setup 2: พลิกงาน Face เนื้อใต้ {} มม. ออก (หรือเลื่อยออกแล้ว Face)", n(under))},
        ];
    }
    for l in &setup {
        let mut l = l.clone();
        if l.chars().count() > 118 {
            l = l.chars().take(117).collect::<String>() + "…";
        }
        p.text(14.0, y, 7.6, &l, INK);
        y -= 4.6;
    }
    // The views: from above (left) and from the front in the vise (right).
    let stock = &made["stock"];
    let get = |v: &Value, i: usize| v.get(i).and_then(Value::as_f64).unwrap_or(0.0);
    let (slo, shi) = ((get(&stock["lo"], 0), get(&stock["lo"], 1)), (get(&stock["hi"], 0), get(&stock["hi"], 1)));
    let (plo, phi) = ((get(&stock["part"]["lo"], 0), get(&stock["part"]["lo"], 1)), (get(&stock["part"]["hi"], 0), get(&stock["part"]["hi"], 1)));
    let (top, bottom, height) =
        (stock["top"].as_f64().unwrap_or(0.0), stock["bottom"].as_f64().unwrap_or(-10.0), stock["part"]["height"].as_f64().unwrap_or(10.0));
    // Where G54 is (in the drawing; the part's top at Z 0).
    let zero = [0, 1, 2].map(|k| made["zero"].get(k).and_then(Value::as_f64).filter(|v| v.is_finite()).unwrap_or(0.0));
    let box_top = y - 4.0;
    let (vw, vh) = (86.0, 62.0);
    if stock.is_object() && shi.0 > slo.0 && shi.1 > slo.1 {
        // From above.
        let (x0, y0) = (14.0, box_top - vh);
        p.rect(x0, y0, vw, vh, 0.3, (0.75, 0.8, 0.86), None);
        p.text(x0 + 2.0, box_top - 4.0, 7.5, &lang.t("TOP VIEW", "มองจากด้านบน"), GREY);
        let (w, d) = (shi.0 - slo.0, shi.1 - slo.1);
        // The origin may lie outside the stock: the view takes both in.
        let (lx, ly) = (slo.0.min(zero[0]), slo.1.min(zero[1]));
        let (hx, hy) = (shi.0.max(zero[0]), shi.1.max(zero[1]));
        let k = ((vw - 24.0) / (hx - lx)).min((vh - 22.0) / (hy - ly));
        let ox = x0 + 12.0 + ((vw - 24.0) - (hx - lx) * k) / 2.0 - lx * k;
        let oy = y0 + 8.0 + ((vh - 22.0) - (hy - ly) * k) / 2.0 - ly * k;
        let at = |q: (f64, f64)| (ox + q.0 * k, oy + q.1 * k);
        let a = at(slo);
        p.rect(a.0, a.1, w * k, d * k, 0.5, INK, Some((0.88, 0.9, 0.93)));
        let b = at(plo);
        p.rect(b.0, b.1, (phi.0 - plo.0) * k, (phi.1 - plo.1) * k, 0.5, BLUE, Some((0.82, 0.9, 0.98)));
        p.text(a.0, a.1 - 4.0, 7.0, &format!("{} × {} mm", n(w), n(d)), INK);
        let o = at((zero[0], zero[1]));
        p.arrow(o, (o.0 + 6.5, o.1), RED);
        p.arrow(o, (o.0, o.1 + 8.0), GREEN);
        p.text(o.0 + 7.0, o.1 - 1.0, 7.0, "X+", RED);
        p.text(o.0 - 1.5, o.1 + 9.5, 7.0, "Y+", GREEN);
        let _ = writeln!(
            p.c,
            "0.82 0.22 0.2 rg {:.3} {:.3} m {:.3} {:.3} l {:.3} {:.3} l {:.3} {:.3} l f",
            o.0 - 1.6,
            o.1,
            o.0,
            o.1 + 1.6,
            o.0 + 1.6,
            o.1,
            o.0,
            o.1 - 1.6
        );
        p.text(if o.0>x0+vw-19. {o.0-17.} else {o.0+2.}, o.1 + 2.0, 7.0, "G54 X0 Y0", RED);
        // From the front, in the vise.
        let x1 = x0 + vw + 10.0;
        p.rect(x1, y0, vw, vh, 0.3, (0.75, 0.8, 0.86), None);
        p.text(x1 + 2.0, box_top - 4.0, 7.5, &if vise {lang.t("FRONT VIEW IN THE VISE", "ด้านหน้า (ปากกา)")} else {lang.t("FRONT VIEW / CLAMPS NOT SHOWN", "ด้านหน้า (ไม่แสดงตำแหน่งแคลมป์)")}, GREY);
        let sh = top - bottom;
        let k2 = ((vw - 40.0) / w).min((vh - 32.0) / sh.max(0.001));
        let cx = x1 + vw / 2.0;
        let base = y0 + 8.0;
        let zb = |z: f64| base + 10.0 + (z - bottom) * k2;
        // The vise: its base and jaws, gripping the stock's lower part.
        let jaw_z = made["jaw_top"].as_f64().unwrap_or_else(||(-height - 3.0).max(bottom + 5.0).min(-height));
        let jaw_top = zb(jaw_z);
        p.rect(cx - w * k2 / 2.0 - 12.0, base, w * k2 + 24.0, 10.0, 0.4, INK, Some((0.36, 0.45, 0.62)));
        if vise {
        p.rect(cx - w * k2 / 2.0 - 12.0, base + 10.0, 12.0, jaw_top - base - 10.0, 0.4, INK, Some((0.36, 0.45, 0.62)));
        p.rect(cx + w * k2 / 2.0, base + 10.0, 12.0, jaw_top - base - 10.0, 0.4, INK, Some((0.36, 0.45, 0.62)));
        }
        p.rect(cx - w * k2 / 2.0, zb(bottom), w * k2, sh * k2, 0.5, INK, Some((0.88, 0.9, 0.93)));
        p.rect(cx - (phi.0 - plo.0) * k2 / 2.0, zb(-height), (phi.0 - plo.0) * k2, height * k2, 0.5, BLUE, Some((0.82, 0.9, 0.98)));
        // Z0 where it is set (the part's top unless chosen otherwise).
        let z0 = zb(zero[2]);
        p.dashed((x1 + 4.0, z0), (x1 + vw - 4.0, z0), 0.4, RED);
        p.text(x1 + vw - 20.0, z0 + 1.2, 7.0, "G54 Z0", RED);
        p.text(
            x1 + 3.0,
            zb(top) + 1.2,
            6.5,
            &if lang == SheetLang::Thai { format!("ปาดหน้า {} มม.", n(top)) } else { format!("face {} mm", n(top)) },
            GREY,
        );
        if vise {
        let held = jaw_z - bottom;
        p.text(
            x1 + 3.0,
            zb(top) + 5.0,
            6.5,
            &if lang == SheetLang::Thai { format!("จับลึก {} มม.", n(held)) } else { format!("grip {} mm", n(held)) },
            INK,
        );
        }
        p.text(
            cx - w * k2 / 2.0,
            base - 4.5,
            7.0,
            &if lang == SheetLang::Thai {
                format!("สต็อกสูง {} มม. ชิ้นงาน {} มม.", n(sh), n(height))
            } else {
                format!("stock height {} mm, part {} mm", n(sh), n(height))
            },
            INK,
        );
        y = y0 - 7.0;
    } else {
        y -= 4.0;
    }
    // 2. The tools.
    p.heading(y, lang, "2  TOOLS", "ตาราง Tool (ระยะยื่น Stick-out)");
    y -= 7.0;
    let cols = [14., 24., 66., 82., 94., 111., 129., 145., 163.];
    let heads = ["T", "Tool", "Dia", "Flutes", "Actual", "Min*", "Extra", "Flute len", "Holder"];
    for (x, h) in cols.iter().zip(heads) {
        p.text(*x, y, 7.6, h, GREY);
    }
    y -= 2.0;
    p.line((12.0, y), (198.0, y), 0.3, GREY);
    y -= 4.6;
    let mut used: Vec<u32> = Vec::new();
    for o in &ops {
        if !used.contains(&o.tool) {
            used.push(o.tool);
        }
    }
    for t in &used {
        if y < 31. {
            flush(&mut p);
            y = 274.;
            for (x,h) in cols.iter().zip(heads) {p.text(*x,y,7.6,h,GREY);}
            y -= 6.;
        }
        let tool: CamTool = lib.iter().find(|x| x.number == *t).cloned().unwrap_or_else(|| CamTool { number: *t, ..CamTool::default() });
        let name: String = if tool.name.is_empty() { tool.default_name() } else { tool.name.clone() };
        let name: String = name.chars().take(23).collect();
        let limit = made["holder_limits"].get(t.to_string()).and_then(|a| a[1].as_f64());
        let extra = limit.map(|v| ((v*100.).round()-(tool.stickout*100.).floor()).max(0.)/100.);
        let row = [
            format!("T{}", tool.number),
            name,
            format!("Ø{}", n(tool.diameter)),
            format!("{}", tool.flutes),
            format!("{:.2}", tool.stickout),
            limit.map_or_else(|| "-".into(), |v| format!("{v:.2}")),
            extra.map_or_else(|| "-".into(), |v| format!("{v:.2}")),
            format!("{} mm", n(tool.flute_length)),
            tool.holder.chars().take(19).collect(),
        ];
        for (k, (x, v)) in cols.iter().zip(row.iter()).enumerate() {
            p.text(*x, y, 7.6, v, if (4..=6).contains(&k) && extra.is_none_or(|e| e>0.) { RED } else { INK });
        }
        y -= 4.8;
    }
    if made["holder_limits"].is_object() {
        p.text(14.,y,7.4,&lang.t("* Estimated stick-out (mm) includes 3 mm clearance. Extra = shortfall. Verify the actual assembly.",
            "* ระยะยื่นขั้นต่ำโดยประมาณ (มม.) รวมระยะเผื่อ 3 มม. Extra คือระยะที่ขาด ต้องตรวจชุดจับจริงอีกครั้ง"),GREY);
        y -= 5.;
    }
    if y < 45. { flush(&mut p); y=274.; }
    // 3. The operations.
    y -= 3.0;
    p.heading(y, lang, "3  OPERATIONS", "ลำดับขั้นตอนการกัด");
    y -= 7.0;
    let cols = [14.0, 32.0, 82.0, 94.0, 110.0, 130.0, 166.0, 184.0];
    let heads = if lang == SheetLang::Thai {
        ["#  Prog", "ขั้นตอน", "Tool", "S rpm", "F mm/min", "ลึก / Step", "เผื่อ", "เวลา"]
    } else {
        ["#  Prog", "Operation", "Tool", "S rpm", "F mm/min", "Depth / step", "Leave", "Time"]
    };
    for (x, h) in cols.iter().zip(heads) {
        p.text(*x, y, 7.6, h, GREY);
    }
    y -= 2.0;
    p.line((12.0, y), (198.0, y), 0.3, GREY);
    y -= 4.6;
    use solidcraft_engine::doc::cam2d::CamKind as K;
    // The program number of each operation when sent one tool at a time (O1001, O1002, …).
    let mut prog = 1000u32;
    let mut last_tool = None;
    for (i, o) in ops.iter().enumerate() {
        if last_tool != Some(o.tool) {
            prog += 1;
            last_tool = Some(o.tool);
        }
        if y < 28. {
            flush(&mut p);
            y = 274.;
            for (x,h) in cols.iter().zip(heads) {p.text(*x,y,7.6,h,GREY);}
            y -= 6.;
        }
        let th = lang == SheetLang::Thai;
        let depth = match o.kind {
            K::Rough3d => format!("{} {}", n(o.step_down), if th { "ต่อชั้น" } else { "a level" }),
            K::Waterline3d => format!("{} {}", n(o.step_down), if th { "ต่อรอบ Z" } else { "in Z" }),
            K::Finish3d => format!("{} {}", n(o.stepover * o.diameter), if th { "ห่าง" } else { "apart" }),
            K::Face => format!("{} {}", if th { "ปาด" } else { "" }, n(o.depth)).trim().to_string() + if th { "" } else { " off" },
            K::Drill if o.peck > 0.0 => format!("{} {} {}", n(o.depth), "peck", n(o.peck)),
            _ => format!("{} / {}", n(o.depth), n(o.step_down.min(o.depth.max(0.0)))),
        };
        let row = [
            format!("{}  O{prog}", i + 1),
            if lang == SheetLang::Thai { op_name_th(&o.name) } else { o.name.chars().take(26).collect() },
            format!("T{}", o.tool),
            n(o.rpm),
            n(o.feed),
            depth,
            n(o.stock),
            times.get(i).map_or(String::new(), |m| minutes(*m)),
        ];
        for (x, v) in cols.iter().zip(row.iter()) {
            p.text(*x, y, 7.6, v, INK);
        }
        y -= 4.8;
    }
    p.line((12.0, y + 2.4), (198.0, y + 2.4), 0.3, GREY);
    p.text(150.0, y - 1.0, 8.5, &format!("{} {}", if lang == SheetLang::Thai { "รวม" } else { "Total" }, minutes(total)), RED);
    if y < 50. { flush(&mut p); y=274.; }
    // 4. Setting the machine up.
    y -= 8.0;
    if blocked {
        p.heading(y,lang,"4  SETUP AND CLEARANCE CHECKS","ขั้นตอนเซ็ตงานและตรวจระยะหลบ");
    } else {
        p.heading(y, lang, "4  AT THE MACHINE", "ขั้นตอนเซ็ตหน้าเครื่อง");
    }
    y -= 7.0;
    let total_s = minutes(total);
    let notes: Vec<String> = [
        ("1. Saw the stock to size; deburr it.", "1. ตัดวัสดุตามขนาด ลบคม".to_string()),
        if vise { ("2. Clamp it in the vise on parallels, the grip as shown; tap it down.", "2. จับปากกา (Vise) บน Parallel จับลึกตามรูป เคาะให้แนบ".to_string()) } else { ("2. Check the clamp locations, support and cutter clearance.", "2. ตรวจตำแหน่งแคลมป์ จุดรองรับ และระยะหลบเครื่องมือ".to_string()) },
        (
            "3. Check stick-out, flute length and holder clearance. Verify H against the tool number.",
            "3. ตรวจระยะยื่น ความยาวคมตัด ระยะหลบหัวจับ และค่า H ให้ตรงกับเบอร์มีด".to_string(),
        ),
        if zero[2].abs() < 1e-6 {
            (
                "4. G54: X0 Y0 as the top view shows (edge finder); Z0 on the part's top: touch the stock top, Z0 = that less the face allowance.",
                "4. ตั้ง G54: X0 Y0 ตามรูป Top view (Edge finder)  Z0 = ผิวบนชิ้นงาน (แตะผิวสต็อกแล้วลบระยะ Face)".to_string(),
            )
        } else if (zero[2] - top).abs() < 1e-6 {
            (
                "4. G54: X0 Y0 as the top view shows (edge finder); Z0 on the stock's top as sawn: touch it off.",
                "4. ตั้ง G54: X0 Y0 ตามรูป Top view (Edge finder)  Z0 = ผิวบนสต็อก (แตะผิวสต็อกได้เลย)".to_string(),
            )
        } else {
            (
                "4. G54: X0 Y0 as the top view shows (edge finder); Z0 as the front view shows.",
                "4. ตั้ง G54: X0 Y0 ตามรูป Top view (Edge finder)  Z0 ตามรูปด้านหน้า".to_string(),
            )
        },
        (
            "5. Dry run 25 mm above (G54 Z+25) or in single block for the first tool; then run.",
            format!("5. Dry run ลอยสูง 25 มม. (G54 Z+25) หรือ Single block กับ Tool ตัวแรก แล้วค่อยกัดจริง  Cycle time ราว {total_s}"),
        ),
        (
            "   Send the whole program (O1000), or one tool at a time (O1001, O1002, ... as in the table): change the tool between.",
            "   ส่งโปรแกรมรวม (O1000) หรือแยกทีละ Tool (O1001, O1002 ... ตามตาราง) เปลี่ยน Tool ระหว่างโปรแกรม".to_string(),
        ),
        ("6. Setup 2 (if any): turn the part over and face off what was gripped.", "6. Setup 2 (ถ้ามี): พลิกงาน Face ส่วนที่ใช้จับออก".to_string()),
    ]
    .into_iter()
    .flat_map(|(en, th)| match lang {
        SheetLang::English => vec![if en.starts_with("5.") { format!("{en}  Cycle time about {total_s}.") } else { en.to_string() }],
        SheetLang::Thai => vec![th],
        SheetLang::Both => vec![
            if en.starts_with("5.") { format!("{en}  Cycle time about {total_s}.") } else { en.to_string() },
            format!("   {}", th.trim_start_matches(|c: char| c.is_ascii_digit() || c == '.').trim()),
        ],
    })
    .collect();
    let count = if blocked { if lang==SheetLang::Both {8} else {4} } else {notes.len()};
    for l in notes.iter().take(count) {
        if y < 16. { flush(&mut p); y=274.; }
        p.text(14.,y,7.6,l,INK);
        y -= 4.6;
    }
    if blocked {
        if y < 33. { flush(&mut p); y=274.; }
        y -= 2.;
        p.text(14.,y,8.,&format!("STOP  |  {} preflight stops  |  {} recorded fixture / holder alerts (up to 200 motion alerts)",stops.len(),alarms),RED);
        for line in made["simulation_reason"].as_str().into_iter().chain(stops) {
            let mut rest = line;
            while !rest.is_empty() {
                if y < 20. { flush(&mut p); y=274.; }
                let end = rest.char_indices().nth(105).map_or(rest.len(), |(i,_)| i);
                y -= 4.6;
                p.text(14.,y,7.4,&rest[..end],RED);
                rest = &rest[end..];
            }
        }
    }
    flush(&mut p);
    Ok(crate::drawing_workspace::pdf_document(&pages))
}
