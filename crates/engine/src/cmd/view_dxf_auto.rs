//! One-button detail drawing of a part (owner: "detail it like our examples"): the part is turned
//! so its main face shows the holes with its longest side across, the other views are chosen for
//! the kind of part (a plate gets its edge view, a shaft its end view, a block three views and an
//! iso view), placed in third-angle projection with room for their dimensions, and the paper and
//! the scale are the smallest that hold it. The sheet is the company frame when one is given, with
//! the owner's chained dimensions and hole notes.

use serde_json::{Value, json};
use solidcraft_geom::Vec3;
use solidcraft_render::{Camera, StandardView};

use super::super::CommandSpec;
use super::frame;
use super::sheet::{SCALES, build, export, paper};
use crate::params::{bad, str_};
use crate::{Result, Session};

pub(super) const CMD: &str = "drawing.auto_detail";

pub(super) const SPEC: CommandSpec = CommandSpec::new(CMD, "Auto Detail Drawing", run).icon("export").noundo().params(
    "body?: name (default: every visible body); frame_dxf?: {path | dxf, area?: [x0, y0, x1, y1] in the frame's mm, fields?: {NAME: text}} (company sheet form; `{TITLE}`, `{DWG}`, `{MATL}`, `{QTY}`, `{SCALE}`, `{WEIGHT}` filled); title?, number?, material?, qty?, weight?: text; paper?: auto|A4|A3|A2|A1|A0 (default auto: the smallest that fits); scale?: number; path?: .dxf file (else returns dxf text). Views, scale, paper, chained dimensions and hole notes chosen automatically; returns the kind of part, the views, paper and scale.",
);

/// Papers tried, smallest first, and the smallest scale accepted on each before a larger paper.
const PAPERS: [(&str, f64); 5] = [("A4", 1.0), ("A3", 1.0), ("A2", 0.5), ("A1", 0.2), ("A0", 0.0)];

/// A standard view turned by quarter turns: its sheet right and up directions in the world.
fn axes(view: StandardView, quarter: u64) -> (Vec3, Vec3) {
    let (yaw, pitch) = view.angles();
    let (r, u, _) = Camera { target: Vec3::ZERO, yaw, pitch, roll: 0.0, fov: 0.0, distance: 1.0e6, ..Camera::default() }.basis();
    // The sheet turns a view's drawing counter-clockwise: (x, y) becomes (-y, x).
    match quarter % 4 {
        1 => (u * -1.0, r),
        2 => (r * -1.0, u * -1.0),
        3 => (u, r * -1.0),
        _ => (r, u),
    }
}

/// The toward-the-viewer direction of a standard view.
fn back(view: StandardView) -> Vec3 {
    let (yaw, pitch) = view.angles();
    Camera { target: Vec3::ZERO, yaw, pitch, roll: 0.0, fov: 0.0, distance: 1.0e6, ..Camera::default() }.basis().2
}

const PLAIN: [StandardView; 6] =
    [StandardView::Front, StandardView::Top, StandardView::Right, StandardView::Back, StandardView::Bottom, StandardView::Left];

/// The standard view and quarter turn whose sheet right and up are closest to the ones wanted.
fn best(right: Vec3, up: Vec3) -> (StandardView, u64) {
    let mut found = (StandardView::Front, 0, f64::MIN);
    for v in PLAIN {
        for q in 0..4 {
            let (r, u) = axes(v, q);
            let score = r.dot(right) + u.dot(up);
            if score > found.2 + 1e-9 {
                found = (v, q, score);
            }
        }
    }
    (found.0, found.1)
}

fn view_name(v: StandardView) -> &'static str {
    match v {
        StandardView::Front => "front",
        StandardView::Back => "back",
        StandardView::Top => "top",
        StandardView::Bottom => "bottom",
        StandardView::Right => "right",
        StandardView::Left => "left",
        StandardView::Iso => "iso",
    }
}

/// The kind of part, read off its size along the world axes.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Kind {
    Plate,
    Round,
    Block,
}

/// The world axis directions sorted thin, middle, long, and the kind of part.
fn classify(ext: [f64; 3]) -> ([usize; 3], Kind) {
    let mut idx = [0usize, 1, 2];
    idx.sort_by(|a, b| ext[*a].total_cmp(&ext[*b]));
    let [t, m, l] = idx;
    let (et, em, el) = (ext[t], ext[m], ext[l]);
    let kind = if em > 0.0 && (em - et) / em < 0.03 && el > 1.4 * em {
        Kind::Round
    } else if et <= 0.35 * em {
        Kind::Plate
    } else {
        Kind::Block
    };
    ([t, m, l], kind)
}

fn unit(i: usize) -> Vec3 {
    match i {
        0 => Vec3::new(1.0, 0.0, 0.0),
        1 => Vec3::new(0.0, 1.0, 0.0),
        _ => Vec3::new(0.0, 0.0, 1.0),
    }
}

fn run(s: &mut Session, p: &Value) -> Result<Value> {
    // Only the part asked for is drawn; the visibility is put back whatever happens.
    let saved = s.visibility.clone();
    if let Some(name) = str_(p, "body") {
        let names: Vec<String> = s.world_state().bodies.iter().map(|b| b.name.clone()).collect();
        if !names.iter().any(|n| n == name) {
            return Err(bad(CMD, format!("no body named `{name}`")));
        }
        s.visibility.hidden_bodies = names.into_iter().filter(|n| n != name).collect();
        s.visibility.hidden_occurrences.clear();
        s.revision += 1;
    }
    let out = detail(s, p);
    s.visibility = saved;
    s.revision += 1;
    out
}

/// The boxes of the given placements at 1:1: (w, h, cx, cy) each, in model mm.
fn boxes(s: &mut Session, p: &Value, list: &[Value]) -> Result<Vec<[f64; 4]>> {
    let mut q = json!({"placements": list, "scale": 1.0, "size": [5000.0, 5000.0], "dimensions": false, "block_on": false, "frame_on": false});
    if let Some(t) = p.get("tolerance") {
        q["tolerance"] = t.clone();
    }
    let b = build(s, &q)?;
    let mut out = vec![[0.0; 4]; list.len()];
    for bx in b.summary.get("boxes").and_then(Value::as_array).into_iter().flatten() {
        let i = bx.get("index").and_then(Value::as_u64).unwrap_or(u64::MAX) as usize;
        let n = |k: &str| bx.get(k).and_then(Value::as_f64).filter(|v| v.is_finite()).unwrap_or(0.0);
        if let Some(slot) = out.get_mut(i) {
            *slot = [n("w"), n("h"), n("cx"), n("cy")];
        }
    }
    Ok(out)
}

fn detail(s: &mut Session, p: &Value) -> Result<Value> {
    // The part's size along X, Y and Z from its front and top views.
    let probe = boxes(s, p, &[json!({"view": "front"}), json!({"view": "top"})])?;
    let (Some(f), Some(t)) = (probe.first(), probe.get(1)) else { return Err(bad(CMD, "nothing to draw")) };
    let ext = [f[0], t[1], f[1]];
    if ext.iter().any(|e| !(e.is_finite() && *e > 1e-6)) {
        return Err(bad(CMD, "nothing visible to draw"));
    }
    let ([ti, mi, li], kind) = classify(ext);
    // The main view looks along the thin side with the long side across.
    let main_back = unit(ti);
    let main_right = unit(li);
    let main_up = main_back.cross(main_right);
    let (mv, mq) = best(main_right, main_up);
    let (r_m, u_m) = axes(mv, mq);
    let b_m = back(mv);
    let _ = mi;
    // Third angle: the view below shows the bottom edge, the one on the right the right side.
    let below = best(r_m, b_m);
    let right = best(b_m * -1.0, u_m);
    let left = best(b_m, u_m);
    let mut list = vec![json!({"view": view_name(mv), "rot": mq, "hidden": "dashed", "center": true})];
    let mut roles = vec!["main"];
    match kind {
        Kind::Plate => {
            list.push(json!({"view": view_name(below.0), "rot": below.1, "hidden": "dashed", "center": true}));
            roles.push("below");
        }
        Kind::Round => {
            list.push(json!({"view": view_name(left.0), "rot": left.1, "hidden": "dashed", "center": true}));
            roles.push("left");
        }
        Kind::Block => {
            list.push(json!({"view": view_name(below.0), "rot": below.1, "hidden": "dashed", "center": true}));
            roles.push("below");
            list.push(json!({"view": view_name(right.0), "rot": right.1, "hidden": "dashed", "center": true}));
            roles.push("right");
            list.push(json!({"view": "iso", "hidden": "omit"}));
            roles.push("iso");
        }
    }
    let sizes = boxes(s, p, &list)?;
    let size = |i: usize| sizes.get(i).copied().unwrap_or([0.0; 4]);
    // Paper, scale and text height.
    let wanted_paper = str_(p, "paper").unwrap_or("auto").to_ascii_uppercase();
    let fixed_scale = p.get("scale").and_then(Value::as_f64).filter(|k| k.is_finite() && *k > 0.0);
    let company = frame::load(p).map_err(|e| bad(CMD, e))?;
    let mut chosen: Option<(String, f64, f64, Vec<(f64, f64)>, (f64, f64))> = None;
    for (name, min_scale) in PAPERS {
        if wanted_paper != "AUTO" && wanted_paper != name {
            continue;
        }
        let Some((pw, ph)) = paper(name) else { continue };
        let th = if pw < 500.0 { 2.5 } else { 3.5 };
        let area = match &company {
            Some(fr) => frame::area(p, fr, (pw, ph)),
            None => [10.0, 46.0, pw - 10.0, ph - 10.0],
        };
        let (aw, ah) = (area[2] - area[0], area[3] - area[1]);
        let candidates: Vec<f64> = match fixed_scale {
            Some(k) => vec![k],
            None => SCALES.iter().copied().filter(|k| *k <= 5.0).collect(),
        };
        for k in candidates {
            let Some((pos, span)) = layout(&roles, &size, k, th) else { continue };
            if span.0 <= aw * 0.92 && span.1 <= ah * 0.92 {
                let accept = fixed_scale.is_some() || k >= min_scale || wanted_paper != "AUTO";
                if accept {
                    // Centre the drawing in the free area.
                    let (ox, oy) = ((area[0] + area[2]) / 2.0, (area[1] + area[3]) / 2.0);
                    let placed: Vec<(f64, f64)> = pos.iter().map(|(x, y)| (ox + x, oy + y)).collect();
                    chosen = Some((name.to_string(), k, th, placed, (pw, ph)));
                }
                break;
            }
        }
        if chosen.is_some() {
            break;
        }
    }
    let Some((paper_name, k, th, placed, (pw, ph))) = chosen else {
        return Err(bad(CMD, "the part does not fit any paper at a standard scale; give scale or paper"));
    };
    let placements: Vec<Value> = list
        .iter()
        .zip(&placed)
        .map(|(it, (x, y))| {
            let mut it = it.clone();
            it["x"] = json!(x);
            it["y"] = json!(y);
            it["scale"] = json!(k);
            it
        })
        .collect();
    let mut q = p.clone();
    if let Some(o) = q.as_object_mut() {
        for key in ["body", "paper", "scale"] {
            o.remove(key);
        }
        o.insert("placements".into(), json!(placements));
        o.insert("size".into(), json!([pw, ph]));
        o.insert("auto_dims".into(), json!(true));
        o.insert("dimensions".into(), json!(false));
        o.insert("projection".into(), json!("third"));
        o.insert("dim_text_height".into(), json!(th));
        o.insert("text_height".into(), json!(th));
        let mut block = p.get("block").cloned().unwrap_or_else(|| json!({}));
        for key in ["number", "material", "qty", "weight"] {
            if let Some(v) = p.get(key) {
                block[key] = v.clone();
            }
        }
        o.insert("block".into(), block);
    }
    let mut result = export(s, &q)?;
    result["placements"] = json!(placements);
    result["size"] = json!([pw, ph]);
    result["kind"] = json!(format!("{kind:?}").to_lowercase());
    result["paper"] = json!(paper_name);
    result["scale_used"] = json!(k);
    result["views"] = json!(list.iter().map(|v| v["view"].clone()).collect::<Vec<_>>());
    Ok(result)
}

/// Where each view's centre goes (sheet mm from the drawing's middle) at scale `k`, and the width
/// and height the drawing takes with its dimensions; `None` when a view has no size.
fn layout(roles: &[&str], size: &dyn Fn(usize) -> [f64; 4], k: f64, th: f64) -> Option<(Vec<(f64, f64)>, (f64, f64))> {
    let row = (th * 2.2).max(6.0);
    let gap = (th * 2.4).max(7.0);
    // Room for two rows of chained sizes, and below a view for its hole notes.
    let dims = gap + 2.0 * row + th;
    let notes = gap + 2.0 * row + th;
    let [mw, mh, mcx, mcy] = size(0);
    if !(mw > 0.0 && mh > 0.0) {
        return None;
    }
    let (mw, mh) = (mw * k, mh * k);
    let mut pos = vec![(0.0, 0.0); roles.len()];
    // Boxes (x0, y0, x1, y1) with their dimension room, to measure the whole drawing.
    let mut spans: Vec<[f64; 4]> = vec![[-mw / 2.0 - dims, -mh / 2.0 - notes, mw / 2.0 + th * 3.0, mh / 2.0 + dims]];
    for (i, role) in roles.iter().enumerate().skip(1) {
        let [w, h, cx, cy] = size(i);
        let (w, h) = (w * k, h * k);
        match *role {
            "below" => {
                // Lined up with the main view along its width.
                let x = (cx - mcx) * k;
                let y = -mh / 2.0 - notes - th * 2.0 - h / 2.0;
                pos[i] = (x, y);
                spans.push([x - w / 2.0 - dims, y - h / 2.0 - notes, x + w / 2.0 + dims, y + h / 2.0]);
            }
            "right" => {
                let x = mw / 2.0 + dims + th * 2.0 + w / 2.0;
                let y = (cy - mcy) * k;
                pos[i] = (x, y);
                spans.push([x - w / 2.0 - dims, y - h / 2.0 - notes, x + w / 2.0 + dims, y + h / 2.0 + dims]);
            }
            "left" => {
                let x = -mw / 2.0 - dims - th * 2.0 - w / 2.0;
                let y = (cy - mcy) * k;
                pos[i] = (x, y);
                spans.push([x - w / 2.0 - th, y - h / 2.0 - notes, x + w / 2.0, y + h / 2.0 + th]);
            }
            _ => {
                // The iso view up to the right of everything else.
                let x1 = spans.iter().map(|s| s[2]).fold(f64::MIN, f64::max);
                let x = x1 + th * 3.0 + w / 2.0;
                let y = mh / 2.0 - h / 2.0;
                pos[i] = (x, y);
                spans.push([x - w / 2.0, y - h / 2.0, x + w / 2.0, y + h / 2.0]);
            }
        }
    }
    let x0 = spans.iter().map(|s| s[0]).fold(f64::MAX, f64::min);
    let x1 = spans.iter().map(|s| s[2]).fold(f64::MIN, f64::max);
    let y0 = spans.iter().map(|s| s[1]).fold(f64::MAX, f64::min);
    let y1 = spans.iter().map(|s| s[3]).fold(f64::MIN, f64::max);
    // Centre the whole drawing on (0, 0).
    let (dx, dy) = ((x0 + x1) / 2.0, (y0 + y1) / 2.0);
    Some((pos.into_iter().map(|(x, y)| (x - dx, y - dy)).collect(), (x1 - x0, y1 - y0)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parts_are_sorted_into_plates_shafts_and_blocks() {
        assert_eq!(classify([240.0, 15.0, 116.0]).1, Kind::Plate);
        assert_eq!(classify([240.0, 15.0, 116.0]).0, [1, 2, 0]);
        assert_eq!(classify([25.0, 25.0, 344.0]).1, Kind::Round);
        assert_eq!(classify([54.4, 32.7, 22.0]).1, Kind::Block);
    }

    #[test]
    fn the_main_view_looks_along_the_thin_side_with_the_long_side_across() {
        // A plate thin along X, long along Y: seen from the side, Y across.
        let (v, q) = best(unit(1), unit(0).cross(unit(1)));
        let (r, u) = axes(v, q);
        assert!(r.dot(unit(1)) > 0.99 && u.dot(unit(2)).abs() > 0.99, "{v:?} {q}");
        // The view below shares the main view's width direction.
        let (bv, bq) = best(r, back(v));
        assert!(axes(bv, bq).0.dot(r) > 0.99);
    }

    #[test]
    fn the_layout_keeps_room_for_dimensions_and_never_panics() {
        let size = |i: usize| if i == 0 { [100.0, 60.0, 0.0, 0.0] } else { [100.0, 10.0, 0.0, 0.0] };
        let (pos, span) = layout(&["main", "below"], &size, 1.0, 2.5).unwrap();
        assert!(pos[1].1 < pos[0].1 - 35.0);
        assert!(span.0 > 100.0 && span.1 > 70.0);
        let none = |_: usize| [f64::NAN, 0.0, 0.0, 0.0];
        assert!(layout(&["main"], &none, 1.0, 2.5).is_none());
    }
}
