//! Automatic dimensions for a detail drawing (owner: "detail like a draughtsman does"). From each
//! plain view's own lines and holes, the dimensions a shop needs to make a simple part: the
//! overall sizes, every hole's position measured from one corner (baseline dimensions stacked
//! outside the view, nothing written over the part) and one diameter note per hole size
//! ("4-Ø9"). A view lined up with an earlier one does not repeat the size they share.

use serde_json::{Value, json};
use solidcraft_geom::Vec2;
use solidcraft_render::StandardView;

/// One placed view as the sheet drew it: its lines (`true` = hidden) and holes in the view's own
/// millimetres, and where it sits on the sheet.
pub(super) struct AutoView<'a> {
    pub view: StandardView,
    pub lines: &'a [(Vec2, Vec2, bool)],
    pub circles: &'a [(Vec2, f64)],
    /// Sheet position of the view's centre `c`, and its scale (sheet mm per model mm).
    pub x: f64,
    pub y: f64,
    pub c: Vec2,
    pub scale: f64,
}

/// The most positions dimensioned along one direction of one view; more holes than this are left
/// to an ordinate or a hole table.
const MAX_ROWS: usize = 8;

/// Whether two views share their horizontal (`Some(false)`) or vertical (`Some(true)`) size.
fn shared(a: StandardView, b: StandardView) -> Option<bool> {
    use StandardView::{Back, Bottom, Front, Left, Right, Top};
    match (a, b) {
        (Front | Back, Top | Bottom) | (Top | Bottom, Front | Back) => Some(false),
        (Front | Back, Right | Left) | (Right | Left, Front | Back) => Some(true),
        _ => None,
    }
}

/// Distinct values (model mm) a little apart, in order.
fn distinct(mut v: Vec<f64>, tol: f64) -> Vec<f64> {
    v.retain(|x| x.is_finite());
    v.sort_by(f64::total_cmp);
    let mut out: Vec<f64> = Vec::new();
    for x in v {
        if out.last().is_none_or(|l| (x - l).abs() > tol) {
            out.push(x);
        }
    }
    out
}

/// A hole drilled for a thread is called by its thread (owner: a Ø5 hole is an M6 tap).
const TAPS: [(f64, &str); 9] =
    [(2.5, "M3"), (3.3, "M4"), (4.2, "M5"), (5.0, "M6"), (6.8, "M8"), (8.5, "M10"), (10.2, "M12"), (12.0, "M14"), (14.0, "M16")];

/// The note for `n` holes of diameter `d`: "4-M6" for a tap drill, else "4-Ø9" (owner's examples).
fn hole_note(n: usize, d: f64) -> String {
    let size = match TAPS.iter().find(|(t, _)| (t - d).abs() < 0.01) {
        Some((_, m)) => (*m).to_string(),
        None => format!("%%c{}", number(d)),
    };
    if n > 1 { format!("{n}-{size}") } else { size }
}

/// A size as written on a drawing: no trailing zeros.
fn number(v: f64) -> String {
    let t = format!("{:.2}", (v * 100.0).round() / 100.0);
    t.trim_end_matches('0').trim_end_matches('.').to_string()
}

/// The dimension items (the same JSON as `dimension_items`) for the views, in sheet mm, drawn the
/// owner's way: sizes chained along the top and down the left side with the overall size outside
/// them, a plate's edge view only its thickness ("t15"), and one short note per hole size below the
/// view ("4-M6"). `th` is the text height; rows are spaced so their values never touch.
pub(super) fn items(views: &[AutoView], th: f64) -> Vec<Value> {
    let mut out = Vec::new();
    let row = (th * 2.2).max(6.0);
    let gap = (th * 2.4).max(7.0);
    let mut done: Vec<StandardView> = Vec::new();
    for v in views.iter().take(6) {
        if v.view == StandardView::Iso || !(v.scale.is_finite() && v.scale > 0.0) {
            continue;
        }
        let vis: Vec<&(Vec2, Vec2, bool)> = v.lines.iter().filter(|l| !l.2 && l.0.is_finite() && l.1.is_finite()).take(200_000).collect();
        if vis.is_empty() {
            continue;
        }
        let (mut lo, mut hi) = (Vec2::new(f64::MAX, f64::MAX), Vec2::new(f64::MIN, f64::MIN));
        for (a, b, _) in &vis {
            for q in [a, b] {
                lo = Vec2::new(lo.x.min(q.x), lo.y.min(q.y));
                hi = Vec2::new(hi.x.max(q.x), hi.y.max(q.y));
            }
        }
        if !(hi.x > lo.x && hi.y > lo.y) {
            continue;
        }
        let sheet = |q: Vec2| Vec2::new(v.x + (q.x - v.c.x) * v.scale, v.y + (q.y - v.c.y) * v.scale);
        let pt = |q: Vec2| json!([q.x, q.y]);
        let skip_w = done.iter().any(|d| shared(v.view, *d) == Some(false));
        let skip_h = done.iter().any(|d| shared(v.view, *d) == Some(true));
        done.push(v.view);
        let (w, h) = (hi.x - lo.x, hi.y - lo.y);
        let holes: Vec<(Vec2, f64)> = v
            .circles
            .iter()
            .filter(|(c, r)| {
                c.is_finite() && r.is_finite() && *r > 0.4 && *r < 0.49 * w.max(h) && c.x > lo.x && c.x < hi.x && c.y > lo.y && c.y < hi.y
            })
            .take(400)
            .copied()
            .collect();
        let (s_lo, s_hi) = (sheet(lo), sheet(hi));
        // A plate seen edge on: only its thickness, as "t15" beside it.
        let thin = w.min(h) <= 0.3 * w.max(h);
        if thin && holes.is_empty() {
            if h <= w {
                out.push(json!({"kind": "vertical", "a": pt(Vec2::new(s_hi.x, s_lo.y)), "b": pt(s_hi), "at": s_hi.x + gap * 0.8, "text": "t<>"}));
            } else {
                out.push(json!({"kind": "horizontal", "a": pt(Vec2::new(s_lo.x, s_hi.y)), "b": pt(s_hi), "at": s_hi.y + gap * 0.8, "text": "t<>"}));
            }
            continue;
        }
        // Along the top: edge, each hole column, edge; the overall size outside the chain.
        let xs = distinct(holes.iter().map(|(c, _)| c.x).collect(), 0.05 / v.scale.max(1e-9));
        let ys = distinct(holes.iter().map(|(c, _)| c.y).collect(), 0.05 / v.scale.max(1e-9));
        let chain_x = xs.len() <= MAX_ROWS && !xs.is_empty();
        let mut level = 0.0;
        if chain_x {
            let mut stops: Vec<Vec2> = vec![Vec2::new(lo.x, hi.y)];
            for x in &xs {
                if let Some((c, _)) = holes.iter().filter(|(c, _)| (c.x - x).abs() < 1e-6).max_by(|a, b| a.0.y.total_cmp(&b.0.y)) {
                    stops.push(*c);
                }
            }
            stops.push(hi);
            for p in stops.windows(2) {
                if let [a, b] = p {
                    out.push(json!({"kind": "horizontal", "a": pt(sheet(*a)), "b": pt(sheet(*b)), "at": s_hi.y + gap}));
                }
            }
            level = 1.0;
        }
        if !skip_w || chain_x {
            out.push(json!({"kind": "horizontal", "a": pt(Vec2::new(s_lo.x, s_hi.y)), "b": pt(s_hi), "at": s_hi.y + gap + level * row}));
        }
        // Down the left side: the same for the hole rows.
        let chain_y = ys.len() <= MAX_ROWS && !ys.is_empty();
        let mut level = 0.0;
        if chain_y {
            let mut stops: Vec<Vec2> = vec![lo];
            for y in &ys {
                if let Some((c, _)) = holes.iter().filter(|(c, _)| (c.y - y).abs() < 1e-6).min_by(|a, b| a.0.x.total_cmp(&b.0.x)) {
                    stops.push(*c);
                }
            }
            stops.push(Vec2::new(lo.x, hi.y));
            for p in stops.windows(2) {
                if let [a, b] = p {
                    out.push(json!({"kind": "vertical", "a": pt(sheet(*a)), "b": pt(sheet(*b)), "at": s_lo.x - gap}));
                }
            }
            level = 1.0;
        }
        if !skip_h || chain_y {
            out.push(json!({"kind": "vertical", "a": pt(s_lo), "b": pt(Vec2::new(s_lo.x, s_hi.y)), "at": s_lo.x - gap - level * row}));
        }
        // One note per hole size, from the hole nearest the bottom edge, short and below the view.
        let mut sizes: Vec<(f64, Vec<Vec2>)> = Vec::new();
        for (c, r) in &holes {
            match sizes.iter_mut().find(|(sr, _)| (sr - r).abs() <= 0.02) {
                Some((_, list)) => list.push(*c),
                None => sizes.push((*r, vec![*c])),
            }
        }
        sizes.sort_by(|a, b| {
            let ax = a.1.iter().map(|c| c.x).fold(f64::MAX, f64::min);
            let bx = b.1.iter().map(|c| c.x).fold(f64::MAX, f64::min);
            ax.total_cmp(&bx)
        });
        let mut used: Vec<(f64, f64, f64)> = Vec::new();
        for (r, list) in sizes.iter().take(12) {
            let Some(c) = list.iter().min_by(|a, b| (a.y - a.x * 1e-3).total_cmp(&(b.y - b.x * 1e-3))) else { continue };
            let cs = sheet(*c);
            let rs = r * v.scale;
            let right = cs.x >= (s_lo.x + s_hi.x) / 2.0;
            let sx = if right { 1.0 } else { -1.0 };
            let note = hole_note(list.len(), 2.0 * r);
            let width = 0.6 * th * note.replace("%%c", "Ø").chars().count() as f64 + 2.0;
            // The first free level below the view where this note's words don't meet another's.
            let mut k = 0.0;
            let x_at = |k: f64| cs.x + sx * ((cs.y - (s_lo.y - gap * 0.9 - k * row)) * 0.45 + th);
            loop {
                let xb = x_at(k);
                let (a0, a1) = if right { (xb, xb + width) } else { (xb - width, xb) };
                if k > 10.0 || !used.iter().any(|(lv, u0, u1)| (*lv - k).abs() < 0.5 && a0 < *u1 + th && a1 > *u0 - th) {
                    used.push((k, a0, a1));
                    break;
                }
                k += 1.0;
            }
            let b = Vec2::new(x_at(k), s_lo.y - gap * 0.9 - k * row);
            let d = Vec2::new(b.x - cs.x, b.y - cs.y);
            let n = (d.x * d.x + d.y * d.y).sqrt().max(1e-9);
            let rim = Vec2::new(cs.x + d.x / n * rs, cs.y + d.y / n * rs);
            out.push(json!({"kind": "note", "a": pt(rim), "b": pt(b), "at": 0.0, "text": note}));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plate() -> Vec<(Vec2, Vec2, bool)> {
        let p = |x: f64, y: f64| Vec2::new(x, y);
        vec![(p(0.0, 0.0), p(100.0, 0.0), false), (p(100.0, 0.0), p(100.0, 60.0), false), (p(100.0, 60.0), p(0.0, 60.0), false), (p(0.0, 60.0), p(0.0, 0.0), false)]
    }

    #[test]
    fn a_plate_gets_chained_sizes_outside_the_view_and_hole_notes() {
        let lines = plate();
        let holes = vec![(Vec2::new(20.0, 15.0), 4.5), (Vec2::new(80.0, 15.0), 4.5), (Vec2::new(50.0, 40.0), 2.5)];
        let v = AutoView { view: StandardView::Front, lines: &lines, circles: &holes, x: 150.0, y: 150.0, c: Vec2::new(50.0, 30.0), scale: 1.0 };
        let d = items(&[v], 3.5);
        let kind = |k: &str| d.iter().filter(|i| i["kind"] == k).count();
        // Across: 20, 30, 30, 20 and the overall 100; down: 15, 25, 20 and the overall 60.
        assert_eq!(kind("horizontal"), 5);
        assert_eq!(kind("vertical"), 4);
        // Two hole sizes: the Ø5 is an M6 tap drill.
        assert!(d.iter().any(|i| i["text"] == "2-%%c9"), "{d:?}");
        assert!(d.iter().any(|i| i["text"] == "M6"), "{d:?}");
        // The view spans x 100..200, y 120..180: dimensions stay above or left of it, notes below.
        for i in &d {
            let at = i["at"].as_f64().unwrap_or(0.0);
            match i["kind"].as_str() {
                Some("horizontal") => assert!(at > 180.0, "{i}"),
                Some("vertical") => assert!(at < 100.0, "{i}"),
                _ => assert!(i["b"][1].as_f64().unwrap_or(999.0) < 120.0, "{i}"),
            }
        }
    }

    #[test]
    fn a_plate_seen_edge_on_gets_only_its_thickness() {
        let p = |x: f64, y: f64| Vec2::new(x, y);
        let lines = vec![(p(0.0, 0.0), p(200.0, 0.0), false), (p(200.0, 0.0), p(200.0, 15.0), false), (p(200.0, 15.0), p(0.0, 15.0), false), (p(0.0, 15.0), p(0.0, 0.0), false)];
        let v = AutoView { view: StandardView::Top, lines: &lines, circles: &[], x: 150.0, y: 50.0, c: Vec2::new(100.0, 7.5), scale: 1.0 };
        let d = items(&[v], 3.5);
        assert_eq!(d.len(), 1);
        assert_eq!(d[0]["text"], "t<>");
    }

    #[test]
    fn a_view_lined_up_with_the_front_does_not_repeat_the_shared_size() {
        let lines = plate();
        let a = AutoView { view: StandardView::Front, lines: &lines, circles: &[], x: 100.0, y: 100.0, c: Vec2::new(50.0, 30.0), scale: 1.0 };
        let b = AutoView { view: StandardView::Right, lines: &lines, circles: &[], x: 250.0, y: 100.0, c: Vec2::new(50.0, 30.0), scale: 1.0 };
        let d = items(&[a, b], 3.5);
        assert_eq!(d.iter().filter(|i| i["kind"] == "vertical").count(), 1);
        assert_eq!(d.iter().filter(|i| i["kind"] == "horizontal").count(), 2);
    }

    #[test]
    fn hostile_views_give_nothing_and_never_panic() {
        let bad = vec![(Vec2::new(f64::NAN, 0.0), Vec2::new(1.0, f64::INFINITY), false)];
        let v = AutoView { view: StandardView::Front, lines: &bad, circles: &[(Vec2::new(0.0, 0.0), f64::NAN)], x: 0.0, y: 0.0, c: Vec2::new(0.0, 0.0), scale: 0.0 };
        assert!(items(&[v], 3.5).is_empty());
    }
}
