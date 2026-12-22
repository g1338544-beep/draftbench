//! Analysis reports (owner: "a report for the analyses"): an A4 PDF in the language of the UI
//! with what went in, the result drawn as a picture (the frame or the part from an isometric
//! view, coloured like the 3D view, with its colour key), the numbers, a pass or fail and the
//! notes. The pictures are drawn as lines and filled triangles, so they print sharp.

use std::fmt::Write as _;

use egui::{Color32, pos2};
use solidcraft_engine::geom::Vec3;

use crate::i18n::tr_label;

pub type Rgb = (f32, f32, f32);
const INK: Rgb = (0.12, 0.16, 0.22);
const GREY: Rgb = (0.42, 0.47, 0.54);
const BLUE: Rgb = (0.14, 0.43, 0.68);
const RED: Rgb = (0.80, 0.18, 0.16);
const GREEN: Rgb = (0.13, 0.52, 0.27);
const AMBER: Rgb = (0.80, 0.52, 0.05);

/// An egui colour as PDF fractions.
pub fn rgb(c: Color32) -> Rgb {
    (f32::from(c.r()) / 255.0, f32::from(c.g()) / 255.0, f32::from(c.b()) / 255.0)
}

/// What is drawn at a point of a picture.
#[derive(Clone, Debug)]
pub enum Mark {
    /// A foot held fixed (a green block under it).
    Fixed,
    /// A foot free to turn (a green triangle).
    Pinned,
    /// A load pressing down; its length 0 to 1 of the largest.
    Load(f64),
    /// A filled dot.
    Dot(Rgb, f64),
    /// A ring.
    Ring(Rgb, f64),
    /// A cross.
    Cross(Rgb),
    /// A dot with a word beside it.
    Label(Rgb, String),
}

/// A picture: coloured triangles (a part), thick coloured segments (a frame's members), thin
/// grey lines (the frame as drawn) and marks, seen from `eye` (towards the viewer).
#[derive(Clone, Debug)]
pub struct Scene {
    pub tris: Vec<([Vec3; 3], Rgb)>,
    pub segs: Vec<(Vec3, Vec3, Rgb)>,
    /// The members' width in the model (mm).
    pub seg_width: f64,
    pub ghost: Vec<(Vec3, Vec3)>,
    pub marks: Vec<(Vec3, Mark)>,
    pub eye: Vec3,
}

impl Default for Scene {
    fn default() -> Self {
        Scene { tris: Vec::new(), segs: Vec::new(), seg_width: 0.0, ghost: Vec::new(), marks: Vec::new(), eye: ISO }
    }
}

/// The isometric view: X to the lower right, Y to the upper right, Z up.
pub const ISO: Vec3 = Vec3::new(1.0, -1.0, 1.0);

/// A picture's colour key: a blue-to-red bar from `lo` to `hi`, or named swatches.
#[derive(Clone, Debug, Default)]
pub struct Key {
    pub title: String,
    pub lo: f64,
    pub hi: f64,
    pub unit: String,
    pub decimals: usize,
    /// High values blue (a wall: thin is the worry).
    pub reversed: bool,
    /// A line across the bar (the yield), with its words.
    pub mark: Option<(f64, String)>,
    pub swatches: Vec<(Rgb, String)>,
    /// Lines under the key (how much the bending is drawn larger…).
    pub foot: Vec<String>,
}

/// One row of a table: the words, the value, shown red when it is a worry.
pub type Row = (String, String, bool);

/// A report being written, a page at a time, in millimetres from the bottom left.
pub struct Report {
    title: String,
    subject: String,
    date: String,
    pages: Vec<(String, Vec<Image>)>,
    c: String,
    images: Vec<Image>,
    y: f64,
}

/// A picture drawn as pixels (a part of many triangles), with where it goes on the page (mm).
type Image = (crate::drawing_workspace::Picture, [f32; 4]);

/// More triangles than this facing the viewer are drawn as pixels (a smaller file).
const VECTOR_TRIANGLES: usize = 20_000;
/// Pixels per millimetre of a picture drawn as pixels.
const PIXELS_PER_MM: f64 = 4.5;

/// Where the content stops at the bottom of a page.
const BOTTOM: f64 = 18.0;

impl Report {
    pub fn new(title: &str, subject: &str, date: &str) -> Report {
        let mut r = Report {
            title: title.to_string(),
            subject: subject.to_string(),
            date: date.to_string(),
            pages: Vec::new(),
            c: String::new(),
            images: Vec::new(),
            y: 0.0,
        };
        r.start_page();
        r
    }

    fn start_page(&mut self) {
        self.c.clear();
        let mm = 72.0 / 25.4;
        let _ = writeln!(self.c, "{mm:.5} 0 0 {mm:.5} 0 0 cm 1 J 1 j");
        fill(&mut self.c, 0.0, 279.0, 210.0, 18.0, (0.08, 0.17, 0.33));
        let title = self.title.clone();
        text(&mut self.c, 12.0, 287.0, 15.0, &title, (1.0, 1.0, 1.0));
        let line = format!("{}   ·   {}", self.subject, self.date);
        text(&mut self.c, 12.0, 281.5, 8.5, &line, (0.8, 0.87, 0.97));
        text(&mut self.c, 168.0, 287.0, 8.5, "DraftNew", (1.0, 1.0, 1.0));
        self.y = 270.0;
    }

    /// Room for `h` mm, else a new page.
    fn need(&mut self, h: f64) {
        if self.y - h < BOTTOM {
            self.pages.push((std::mem::take(&mut self.c), std::mem::take(&mut self.images)));
            self.start_page();
        }
    }

    /// A section heading.
    pub fn heading(&mut self, words: &str) {
        self.need(16.0);
        self.y -= 2.0;
        fill(&mut self.c, 12.0, self.y - 1.8, 186.0, 6.4, (0.9, 0.94, 0.98));
        text(&mut self.c, 14.0, self.y, 10.0, words, BLUE);
        self.y -= 8.5;
    }

    /// A two-column table: the words on the left, the value on the right (wrapped).
    pub fn rows(&mut self, rows: &[Row]) {
        for (k, (label, value, warn)) in rows.iter().enumerate() {
            let lines = wrap(value, 9.0, 112.0);
            let h = 5.2 * lines.len().max(1) as f64;
            self.need(h + 1.0);
            if k % 2 == 1 {
                fill(&mut self.c, 12.0, self.y - h + 3.6, 186.0, h, (0.965, 0.97, 0.98));
            }
            text(&mut self.c, 14.0, self.y, 9.0, label, GREY);
            for (i, l) in lines.iter().enumerate() {
                text(&mut self.c, 84.0, self.y - 5.2 * i as f64, 9.0, l, if *warn { RED } else { INK });
            }
            self.y -= h;
        }
        self.y -= 2.0;
    }

    /// A calculator's lines: the words, the value with its unit, how it was worked out under it.
    pub fn worked(&mut self, lines: &[(String, String, String)]) {
        for (label, value, how) in lines {
            let hows = if how.is_empty() { Vec::new() } else { wrap(how, 7.5, 112.0) };
            let h = 5.4 + 3.9 * hows.len() as f64;
            self.need(h + 1.0);
            text(&mut self.c, 14.0, self.y, 9.0, label, GREY);
            text(&mut self.c, 84.0, self.y, 10.0, value, INK);
            for (i, l) in hows.iter().enumerate() {
                text(&mut self.c, 84.0, self.y - 4.4 - 3.9 * i as f64, 7.5, l, GREY);
            }
            self.y -= h + 1.2;
        }
        self.y -= 2.0;
    }

    /// The verdict in a coloured box: 0 passes, 1 a warning, 2 fails.
    pub fn verdict(&mut self, level: u8, words: &str) {
        let lines = wrap(words, 10.5, 170.0);
        let h = 6.0 + 5.8 * lines.len() as f64;
        self.need(h + 4.0);
        let (bg, ink) = match level {
            0 => ((0.88, 0.96, 0.9), GREEN),
            1 => ((1.0, 0.95, 0.84), AMBER),
            _ => ((0.99, 0.89, 0.88), RED),
        };
        fill(&mut self.c, 12.0, self.y - h + 4.5, 186.0, h, bg);
        fill(&mut self.c, 12.0, self.y - h + 4.5, 2.2, h, ink);
        for (i, l) in lines.iter().enumerate() {
            text(&mut self.c, 18.0, self.y - 1.0 - 5.8 * i as f64, 10.5, l, ink);
        }
        self.y -= h + 4.0;
    }

    /// Notes, each a bullet; a worry in red.
    pub fn notes(&mut self, notes: &[(String, bool)]) {
        for (n, warn) in notes {
            let lines = wrap(n, 9.0, 176.0);
            self.need(5.0 * lines.len() as f64 + 1.0);
            text(&mut self.c, 14.0, self.y, 9.0, "•", if *warn { RED } else { GREY });
            for l in &lines {
                text(&mut self.c, 18.0, self.y, 9.0, l, if *warn { RED } else { INK });
                self.y -= 5.0;
            }
            self.y -= 0.8;
        }
        self.y -= 2.0;
    }

    /// A picture `h` mm tall across the page, with its caption and colour key.
    pub fn picture(&mut self, scene: &Scene, h: f64, caption: &str, key: Option<&Key>) {
        self.need(h + 10.0);
        let top = self.y + 3.0;
        let (x0, y0, w) = (12.0, top - h, 186.0);
        let key_w = if key.is_some() { 40.0 } else { 0.0 };
        let mut drawn = String::new();
        let image = draw_scene(&mut drawn, scene, [x0 + 3.0, y0 + 3.0, w - key_w - 6.0, h - 6.0]);
        // A picture of pixels lies under everything on the page: the box is only outlined then.
        let inside = if image.is_some() { None } else { Some((0.985, 0.988, 0.992)) };
        if let Some(i) = image {
            self.images.push(i);
        }
        rect(&mut self.c, x0, y0, w, h, (0.82, 0.85, 0.89), inside);
        self.c.push_str(&drawn);
        if let Some(k) = key {
            draw_key(&mut self.c, k, [x0 + w - key_w, y0, key_w, h]);
        }
        self.y = y0 - 5.0;
        text(&mut self.c, x0, self.y, 8.5, caption, GREY);
        self.y -= 7.0;
    }

    /// The PDF, with the page numbers.
    pub fn finish(mut self) -> Vec<u8> {
        self.pages.push((std::mem::take(&mut self.c), std::mem::take(&mut self.images)));
        let n = self.pages.len();
        let mm = 72.0 / 25.4;
        let mut out = Vec::new();
        for (k, (mut c, images)) in self.pages.into_iter().enumerate() {
            line(&mut c, (12.0, 12.0), (198.0, 12.0), 0.2, (0.8, 0.83, 0.87));
            text(&mut c, 12.0, 8.0, 7.5, &self.subject, GREY);
            text(&mut c, 184.0, 8.0, 7.5, &format!("{} / {n}", k + 1), GREY);
            out.push(crate::drawing_workspace::PdfPage { content: c, w: 210.0 * mm as f32, h: 297.0 * mm as f32, images });
        }
        crate::drawing_workspace::pdf_document(&out)
    }
}

/// The letters neither face has (Greek, maths signs, small numbers above) as ones they have.
fn plain(s: &str) -> std::borrow::Cow<'_, str> {
    const SWAP: &[(char, &str)] = &[
        ('π', "pi"),
        ('θ', "theta"),
        ('σ', "sigma"),
        ('δ', "delta"),
        ('α', "alpha"),
        ('μ', "u"),
        ('τ', "tau"),
        ('η', "eta"),
        ('Σ', "sum"),
        ('Δ', "delta"),
        ('−', "-"),
        ('√', "sqrt"),
        ('→', "->"),
        ('≤', "<="),
        ('≥', ">="),
        ('≈', "~"),
        ('⅔', "2/3"),
        ('⅓', "1/3"),
        ('⁴', "^4"),
        ('⁶', "^6"),
        ('ᵀ', "T"),
    ];
    if !s.chars().any(|ch| SWAP.iter().any(|w| w.0 == ch)) {
        return std::borrow::Cow::Borrowed(s);
    }
    let mut out = String::with_capacity(s.len() + 8);
    for ch in s.chars() {
        match SWAP.iter().find(|w| w.0 == ch) {
            Some((_, to)) => out.push_str(to),
            None => out.push(ch),
        }
    }
    std::borrow::Cow::Owned(out)
}

/// Text at (x, y) mm, `size` in points; Thai in the embedded Thai face.
fn text(c: &mut String, x: f64, y: f64, size: f64, s: &str, (r, g, b): Rgb) {
    let s = &*plain(s);
    let size = size * 25.4 / 72.0;
    let at = crate::drawing_workspace::pdf_text_place(pos2(x as f32, y as f32), 0.0, 0.0);
    if crate::drawing_workspace::pdf_has_thai(s) {
        let s = s.replace('²', "2").replace('³', "3");
        if let Some((hex, _)) = crate::drawing_workspace::pdf_thai_run(&s, size as f32) {
            let _ = writeln!(c, "BT {r:.3} {g:.3} {b:.3} rg /F2 {size:.3} Tf {at} <{hex}> Tj ET");
        }
        return;
    }
    // ² and ³ are drawn as a small raised 2 and 3 (not every viewer's Helvetica has them).
    let mut body = String::new();
    let mut esc = String::new();
    let flush = |body: &mut String, esc: &mut String| {
        if !esc.is_empty() {
            let _ = write!(body, "({esc}) Tj ");
            esc.clear();
        }
    };
    for ch in s.chars() {
        if let Some(d) = match ch {
            '²' => Some('2'),
            '³' => Some('3'),
            _ => None,
        } {
            flush(&mut body, &mut esc);
            let _ = write!(body, "/F1 {:.3} Tf {:.3} Ts ({d}) Tj /F1 {size:.3} Tf 0 Ts ", size * 0.68, size * 0.38);
            continue;
        }
        let byte = match ch {
            '•' => 0x95,
            '·' => 0xB7,
            '°' => 0xB0,
            '×' => 0xD7,
            '±' => 0xB1,
            '…' => 0x85,
            '–' => 0x96,
            '—' => 0x97,
            _ if (ch as u32) < 256 => ch as u32 as u8,
            _ => b'?',
        };
        match byte {
            b'(' | b')' | b'\\' => {
                esc.push('\\');
                esc.push(byte as char);
            }
            32..=126 => esc.push(byte as char),
            _ => {
                let _ = write!(esc, "\\{byte:03o}");
            }
        }
    }
    flush(&mut body, &mut esc);
    let _ = writeln!(c, "BT {r:.3} {g:.3} {b:.3} rg /F1 {size:.3} Tf {at} {body}ET");
}

/// How wide a text is in mm at `size` points.
fn width(s: &str, size: f64) -> f64 {
    let mm = size * 25.4 / 72.0;
    if crate::drawing_workspace::pdf_has_thai(s) {
        crate::drawing_workspace::pdf_thai_run(s, mm as f32).map_or(s.chars().count() as f64 * mm * 0.5, |r| f64::from(r.1))
    } else {
        s.chars()
            .map(|c| {
                if c.is_ascii_uppercase() || c == 'm' || c == 'w' {
                    0.68
                } else if c == ' ' || c == '.' || c == ',' {
                    0.28
                } else {
                    0.52
                }
            })
            .sum::<f64>()
            * mm
    }
}

/// A text broken into lines no wider than `w` mm: at spaces, or anywhere in a long Thai run.
fn wrap(s: &str, size: f64, w: f64) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    for word in s.split(' ') {
        let tried = if cur.is_empty() { word.to_string() } else { format!("{cur} {word}") };
        if width(&tried, size) <= w {
            cur = tried;
            continue;
        }
        if !cur.is_empty() {
            out.push(std::mem::take(&mut cur));
        }
        // A word wider than the line on its own: cut it by letters (not before a Thai mark).
        let mut piece = String::new();
        for ch in word.chars() {
            let tried = format!("{piece}{ch}");
            if width(&tried, size) > w && !piece.is_empty() && !is_mark(ch) {
                out.push(std::mem::take(&mut piece));
            }
            piece.push(ch);
        }
        cur = piece;
        if out.len() > 60 {
            break;
        }
    }
    if !cur.is_empty() || out.is_empty() {
        out.push(cur);
    }
    out
}

fn is_mark(c: char) -> bool {
    matches!(u32::from(c), 0x0E31 | 0x0E33..=0x0E3A | 0x0E47..=0x0E4E)
}

fn fill(c: &mut String, x: f64, y: f64, w: f64, h: f64, (r, g, b): Rgb) {
    let _ = writeln!(c, "{r:.3} {g:.3} {b:.3} rg {x:.3} {y:.3} {w:.3} {h:.3} re f");
}

fn rect(c: &mut String, x: f64, y: f64, w: f64, h: f64, (r, g, b): Rgb, inside: Option<Rgb>) {
    match inside {
        Some((fr, fg, fb)) => {
            let _ = writeln!(c, "{fr:.3} {fg:.3} {fb:.3} rg {r:.3} {g:.3} {b:.3} RG 0.25 w {x:.3} {y:.3} {w:.3} {h:.3} re B");
        }
        None => {
            let _ = writeln!(c, "{r:.3} {g:.3} {b:.3} RG 0.25 w {x:.3} {y:.3} {w:.3} {h:.3} re S");
        }
    }
}

fn line(c: &mut String, a: (f64, f64), b: (f64, f64), w: f64, (r, g, bl): Rgb) {
    let _ = writeln!(c, "{r:.3} {g:.3} {bl:.3} RG {w:.3} w {:.3} {:.3} m {:.3} {:.3} l S", a.0, a.1, b.0, b.1);
}

fn polygon(c: &mut String, pts: &[(f64, f64)], (r, g, b): Rgb) {
    let Some(first) = pts.first() else { return };
    let _ = write!(c, "{r:.3} {g:.3} {b:.3} rg {:.3} {:.3} m", first.0, first.1);
    for p in pts.iter().skip(1) {
        let _ = write!(c, " {:.3} {:.3} l", p.0, p.1);
    }
    let _ = writeln!(c, " h f");
}

fn circle(c: &mut String, (x, y): (f64, f64), rad: f64, col: Rgb, filled: bool, w: f64) {
    let k = 0.5523 * rad;
    let path = format!(
        "{:.3} {:.3} m {:.3} {:.3} {:.3} {:.3} {:.3} {:.3} c {:.3} {:.3} {:.3} {:.3} {:.3} {:.3} c {:.3} {:.3} {:.3} {:.3} {:.3} {:.3} c {:.3} {:.3} {:.3} {:.3} {:.3} {:.3} c",
        x + rad,
        y,
        x + rad,
        y + k,
        x + k,
        y + rad,
        x,
        y + rad,
        x - k,
        y + rad,
        x - rad,
        y + k,
        x - rad,
        y,
        x - rad,
        y - k,
        x - k,
        y - rad,
        x,
        y - rad,
        x + k,
        y - rad,
        x + rad,
        y - k,
        x + rad,
        y
    );
    let (r, g, b) = col;
    if filled {
        let _ = writeln!(c, "{r:.3} {g:.3} {b:.3} rg {path} f");
    } else {
        let _ = writeln!(c, "{r:.3} {g:.3} {b:.3} RG {w:.3} w {path} S");
    }
}

/// The scene projected into `[x, y, w, h]` (mm on the page), far things first. A part of many
/// triangles comes back as a picture of pixels to lay under the page instead.
fn draw_scene(c: &mut String, s: &Scene, [bx, by, bw, bh]: [f64; 4]) -> Option<Image> {
    let e = s.eye.normalized()?;
    let right = Vec3::new(0.0, 0.0, 1.0).cross(e).normalized().or_else(|| Vec3::new(1.0, 0.0, 0.0).normalized())?;
    let up = e.cross(right);
    let flat = |p: Vec3| (p.dot(right), p.dot(up));
    // The picture's extent.
    let (mut lo, mut hi) = ((f64::INFINITY, f64::INFINITY), (f64::NEG_INFINITY, f64::NEG_INFINITY));
    let mut grow = |p: Vec3| {
        if p.is_finite() {
            let (u, v) = flat(p);
            lo = (lo.0.min(u), lo.1.min(v));
            hi = (hi.0.max(u), hi.1.max(v));
        }
    };
    for t in &s.tris {
        t.0.iter().for_each(|p| grow(*p));
    }
    for (a, b, _) in &s.segs {
        grow(*a);
        grow(*b);
    }
    for (a, b) in &s.ghost {
        grow(*a);
        grow(*b);
    }
    for (p, _) in &s.marks {
        grow(*p);
    }
    if !(lo.0.is_finite() && hi.0.is_finite()) {
        return None;
    }
    // Room round it for the marks (load arrows above, supports below).
    let (mx, my_top, my_bottom) = (8.0, 16.0, 9.0);
    let span = ((hi.0 - lo.0).max(1e-9), (hi.1 - lo.1).max(1e-9));
    let k = ((bw - 2.0 * mx) / span.0).min((bh - my_top - my_bottom) / span.1);
    if !(k.is_finite() && k > 0.0) {
        return None;
    }
    let cx = bx + bw / 2.0 - (lo.0 + hi.0) / 2.0 * k;
    let cy = by + my_bottom + (bh - my_top - my_bottom) / 2.0 - (lo.1 + hi.1) / 2.0 * k;
    let at = |p: Vec3| {
        let (u, v) = flat(p);
        (cx + u * k, cy + v * k)
    };
    let _ = writeln!(c, "q {bx:.3} {by:.3} {bw:.3} {bh:.3} re W n");
    for (a, b) in s.ghost.iter().take(20_000) {
        line(c, at(*a), at(*b), 0.2, (0.62, 0.66, 0.72));
    }
    // Triangles and segments together by depth.
    enum Item {
        Tri(usize, Rgb),
        Seg(usize),
    }
    let mut items: Vec<(f64, Item)> = Vec::new();
    for (i, (t, col)) in s.tris.iter().enumerate().take(400_000) {
        let n = (t[1] - t[0]).cross(t[2] - t[0]);
        let Some(n) = n.normalized() else { continue };
        let facing = n.dot(e);
        if facing < 0.0 {
            continue;
        }
        let shade = (0.62 + 0.38 * facing) as f32;
        let lit = (col.0 * shade, col.1 * shade, col.2 * shade);
        items.push(((t[0] + t[1] + t[2]).dot(e) / 3.0, Item::Tri(i, lit)));
    }
    for (i, (a, b, _)) in s.segs.iter().enumerate() {
        items.push(((*a + *b).dot(e) / 2.0, Item::Seg(i)));
    }
    items.sort_by(|a, b| a.0.total_cmp(&b.0));
    let faces = items.iter().filter(|i| matches!(i.1, Item::Tri(..))).count();
    let mut image = None;
    if faces > VECTOR_TRIANGLES {
        // Pixels with a depth buffer: the nearest triangle wins.
        let (pw, ph) = ((bw * PIXELS_PER_MM).round().max(1.0) as usize, (bh * PIXELS_PER_MM).round().max(1.0) as usize);
        let mut rgba = vec![0u8; pw * ph * 4];
        for px in rgba.chunks_exact_mut(4) {
            px.copy_from_slice(&[255, 255, 255, 0]);
        }
        let mut depth = vec![f64::NEG_INFINITY; pw * ph];
        let to_px = |p: Vec3| {
            let (x, y) = at(p);
            ((x - bx) * PIXELS_PER_MM, (by + bh - y) * PIXELS_PER_MM, p.dot(e))
        };
        for (_, it) in &items {
            let Item::Tri(i, (r, g, b)) = it else { continue };
            let Some((t, _)) = s.tris.get(*i) else { continue };
            let [a, b2, c2] = [to_px(t[0]), to_px(t[1]), to_px(t[2])];
            let area = (b2.0 - a.0) * (c2.1 - a.1) - (b2.1 - a.1) * (c2.0 - a.0);
            if area.abs() < 1e-12 {
                continue;
            }
            let (x0, x1) = (a.0.min(b2.0).min(c2.0).floor().max(0.0) as usize, a.0.max(b2.0).max(c2.0).ceil().min(pw as f64 - 1.0).max(0.0) as usize);
            let (y0, y1) = (a.1.min(b2.1).min(c2.1).floor().max(0.0) as usize, a.1.max(b2.1).max(c2.1).ceil().min(ph as f64 - 1.0).max(0.0) as usize);
            let col = [(r * 255.0) as u8, (g * 255.0) as u8, (b * 255.0) as u8, 255];
            for py in y0..=y1 {
                for qx in x0..=x1 {
                    let (x, y) = (qx as f64 + 0.5, py as f64 + 0.5);
                    let w0 = ((b2.0 - x) * (c2.1 - y) - (b2.1 - y) * (c2.0 - x)) / area;
                    let w1 = ((c2.0 - x) * (a.1 - y) - (c2.1 - y) * (a.0 - x)) / area;
                    let w2 = 1.0 - w0 - w1;
                    if w0 < -1e-6 || w1 < -1e-6 || w2 < -1e-6 {
                        continue;
                    }
                    let z = w0 * a.2 + w1 * b2.2 + w2 * c2.2;
                    let k = py * pw + qx;
                    if let Some(d) = depth.get_mut(k)
                        && z >= *d
                    {
                        *d = z;
                        if let Some(px) = rgba.get_mut(k * 4..k * 4 + 4) {
                            px.copy_from_slice(&col);
                        }
                    }
                }
            }
        }
        image = Some((std::sync::Arc::new((rgba, pw, ph)), [bx as f32, by as f32, bw as f32, bh as f32]));
        items.retain(|i| !matches!(i.1, Item::Tri(..)));
    }
    let thick = (s.seg_width * k).clamp(0.7, 4.5);
    // The members' dark edges first, all of them, then the colours: one smooth tube each.
    for (_, it) in &items {
        if let Item::Seg(i) = it
            && let Some((a, b, _)) = s.segs.get(*i)
        {
            line(c, at(*a), at(*b), thick + 0.45, (0.16, 0.18, 0.22));
        }
    }
    for (_, it) in &items {
        match it {
            Item::Tri(i, (r, g, b)) => {
                let Some((t, _)) = s.tris.get(*i) else { continue };
                let (p0, p1, p2) = (at(t[0]), at(t[1]), at(t[2]));
                // Stroked in its own colour too: no hairline gaps between the triangles.
                let _ = writeln!(
                    c,
                    "{r:.3} {g:.3} {b:.3} rg {r:.3} {g:.3} {b:.3} RG 0.12 w {:.2} {:.2} m {:.2} {:.2} l {:.2} {:.2} l h B",
                    p0.0, p0.1, p1.0, p1.1, p2.0, p2.1
                );
            }
            Item::Seg(i) => {
                let Some((a, b, col)) = s.segs.get(*i) else { continue };
                line(c, at(*a), at(*b), thick, *col);
            }
        }
    }
    let green = (0.16, 0.7, 0.32);
    let magenta = (0.82, 0.16, 0.78);
    for (p, m) in s.marks.iter().take(2000) {
        let (x, y) = at(*p);
        match m {
            Mark::Fixed => {
                let y = y - thick / 2.0 - 0.6;
                fill(c, x - 3.2, y - 1.6, 6.4, 1.6, green);
                for kx in 0..4 {
                    let x1 = x - 3.0 + 2.0 * f64::from(kx);
                    line(c, (x1, y - 1.6), (x1 - 1.2, y - 3.0), 0.25, green);
                }
            }
            Mark::Pinned => polygon(c, &[(x, y - thick / 2.0), (x - 2.6, y - thick / 2.0 - 4.0), (x + 2.6, y - thick / 2.0 - 4.0)], green),
            Mark::Load(f) => {
                let tip = (x, y + thick / 2.0 + 0.4);
                let l = 5.0 + 7.0 * f.clamp(0.0, 1.0);
                line(c, (tip.0, tip.1 + l), (tip.0, tip.1 + 1.8), 0.55, magenta);
                polygon(c, &[tip, (tip.0 - 1.1, tip.1 + 2.2), (tip.0 + 1.1, tip.1 + 2.2)], magenta);
            }
            Mark::Dot(col, rad) => circle(c, (x, y), *rad, *col, true, 0.0),
            Mark::Ring(col, rad) => {
                circle(c, (x, y), rad + 0.35, (1.0, 1.0, 1.0), false, 0.5);
                circle(c, (x, y), *rad, *col, false, 0.45);
            }
            Mark::Cross(col) => {
                line(c, (x - 1.2, y - 1.2), (x + 1.2, y + 1.2), 0.45, *col);
                line(c, (x - 1.2, y + 1.2), (x + 1.2, y - 1.2), 0.45, *col);
            }
            Mark::Label(col, words) => {
                circle(c, (x, y), 1.8, *col, true, 0.0);
                circle(c, (x, y), 1.8, (0.0, 0.0, 0.0), false, 0.3);
                text(c, x + 2.6, y + 1.6, 8.0, words, *col);
            }
        }
    }
    let _ = writeln!(c, "Q");
    image
}

/// The colour key in `[x, y, w, h]`.
fn draw_key(c: &mut String, k: &Key, [x, y, _w, h]: [f64; 4]) {
    let top = y + h - 6.0;
    text(c, x, top, 8.0, &k.title, INK);
    if !k.swatches.is_empty() {
        for (i, (col, words)) in k.swatches.iter().enumerate() {
            let yy = top - 7.0 - 6.0 * i as f64;
            fill(c, x, yy - 0.8, 4.0, 3.2, *col);
            text(c, x + 5.5, yy, 8.0, words, INK);
        }
        return;
    }
    let (bx, bw, bh) = (x, 5.0, (h - 30.0).clamp(20.0, 80.0));
    let by = top - 4.0 - bh;
    let steps = 48;
    for s in 0..steps {
        let f = s as f32 / steps as f32;
        let col = rgb(crate::mold_ui::ramp(if k.reversed { 1.0 - f } else { f }));
        fill(c, bx, by + bh * f64::from(f), bw, bh / f64::from(steps) + 0.05, col);
    }
    rect(c, bx, by, bw, bh, (0.4, 0.43, 0.48), None);
    let n = 6;
    for s in 0..=n {
        let f = f64::from(s) / f64::from(n);
        let v = k.lo + (k.hi - k.lo) * f;
        let yy = by + bh * f;
        line(c, (bx + bw, yy), (bx + bw + 1.0, yy), 0.2, INK);
        text(c, bx + bw + 1.8, yy - 1.0, 7.5, &format!("{v:.*}", k.decimals), INK);
    }
    let mut yy = by - 5.0;
    if let Some((v, words)) = &k.mark {
        if (k.hi - k.lo).abs() > 1e-12 && *v >= k.lo && *v <= k.hi {
            let my = by + bh * (v - k.lo) / (k.hi - k.lo);
            line(c, (bx - 1.5, my), (bx + bw + 1.0, my), 0.5, RED);
        }
        text(c, bx, yy, 7.5, words, RED);
        yy -= 4.5;
    }
    text(c, bx, yy, 7.5, &k.unit, GREY);
    yy -= 4.5;
    for f in &k.foot {
        text(c, bx, yy, 7.0, f, GREY);
        yy -= 4.0;
    }
}

/// Save a report: the user picks where.
pub fn save(app: &mut crate::SolveApp, bytes: Vec<u8>, name: &str) {
    save_as(app, bytes, name, "pdf");
}

/// The same for a file of another kind.
pub fn save_as(app: &mut crate::SolveApp, bytes: Vec<u8>, name: &str, extension: &str) {
    app.pick_save(name, &[extension], move |app, path| {
        let Some(path) = path else { return };
        match solidcraft_engine::io::vfs::write(&path, &bytes) {
            Ok(()) => app.set_status(format!("{} {path}", tr_label("Report saved to")), false),
            Err(e) => app.set_status(format!("{} {e}", tr_label("Could not save the report:")), true),
        }
    });
}

/// A file name made from the words (letters, digits, - and _ kept).
pub fn file_name(stem: &str, what: &str) -> String {
    let clean: String = format!("{stem}-{what}").chars().map(|c| if c.is_alphanumeric() || c == '-' || c == '_' { c } else { '-' }).collect();
    format!("{}.pdf", clean.trim_matches('-'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_report_has_pages_pictures_and_numbers() {
        let mut r = Report::new("Frame stress report", "Table", "2026-12-14");
        r.heading("What went in");
        r.rows(&[("Load".into(), "1000 kg".into(), false), ("Safety".into(), "0.9".into(), true)]);
        let mut s = Scene::default();
        s.segs.push((Vec3::new(0.0, 0.0, 0.0), Vec3::new(1000.0, 0.0, 0.0), (1.0, 0.0, 0.0)));
        s.tris.push(([Vec3::new(0.0, 0.0, 0.0), Vec3::new(10.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 10.0)], (0.0, 1.0, 0.0)));
        s.marks.push((Vec3::new(0.0, 0.0, 0.0), Mark::Fixed));
        let key = Key {
            title: "Stress".into(),
            lo: 0.0,
            hi: 50.0,
            unit: "MPa".into(),
            decimals: 1,
            mark: Some((40.0, "Yield 40".into())),
            ..Key::default()
        };
        for _ in 0..4 {
            r.picture(&s, 100.0, "Stress", Some(&key));
        }
        r.verdict(2, "It fails");
        r.notes(&[("A long note ".repeat(30), true)]);
        let pdf = r.finish();
        let t = String::from_utf8_lossy(&pdf);
        assert!(pdf.starts_with(b"%PDF"));
        assert!(t.contains("/Count 3") || t.contains("/Count 4"), "pictures spill onto new pages");
        assert!(t.contains("(1000 kg)") && t.contains("(Yield 40)") && t.contains("(1 / "));
        // Long words wrap; Thai is cut between letters, never before a mark.
        assert!(wrap(&"x".repeat(400), 9.0, 50.0).len() > 3);
        for l in wrap(&"ความเค้นสูงสุด".repeat(20), 9.0, 40.0) {
            assert!(!l.chars().next().is_some_and(is_mark));
        }
        assert_eq!(file_name("My part", "frame report"), "My-part-frame-report.pdf");
        // Letters the faces lack are spelled out, never a "?".
        let mut c = String::new();
        text(&mut c, 0.0, 0.0, 9.0, "δ = W L³ / 48 E I, I in mm⁴, π", INK);
        assert!(c.contains("delta") && c.contains("^4") && c.contains("pi") && !c.contains('?'), "{c}");
    }
}
