//! A drawing sheet as DXF: the standard views of the visible bodies laid out on a paper size, at
//! a standard scale, with the overall sizes dimensioned and a title block. Opens in AutoCAD and
//! other DXF readers. Sections are not part of this first slice.

use serde_json::{Value, json};
use solidcraft_geom::{Vec2, Vec3};
use solidcraft_io::{DxfEntity, DxfLayer, DxfLinetype, DxfShape};
use solidcraft_render::{Camera, StandardView};

use super::super::CommandSpec;
use super::{autodim, detail, frame, meshes, progress, projection, sketch};
use crate::params::{bad, str_};
use crate::{Result, Session};

pub(super) const CMD: &str = "file.export_drawing_dxf";

pub(super) const SPEC: CommandSpec = CommandSpec::new(CMD, "Export Drawing Sheet as DXF", export).icon("export").noundo().params(
    "paper?: A0|A1|A2|A3|A4 (default A3); orientation?: landscape|portrait (default landscape); views?: [front, top, right, left, bottom, back, iso] (default front, top, right); projection?: first|third (default first angle, the ISO layout); scale?: number (model-to-paper factor, 0.5 = 1:2; default: the largest standard scale that fits); hidden?: omit|dashed (default dashed); dimensions?: bool (default true: overall sizes); auto_dims?: bool (detail dimensions: overall sizes, hole positions from a corner and one diameter note per hole size, stacked outside each view; returned as auto_dims); title?: text; tolerance?: 0.001..2 mm (curve chord tolerance, default 0.15; smaller is smoother and slower); colors?: {visible, hidden, dim, sheet, text}: AutoCAD colour numbers 1-255 for each layer (defaults 7, 8, 3, 7, 7); path?: .dxf file (else returns dxf text). Visible placed bodies projected as orthographic views on one sheet, in mm, with border and title block.",
);

const MARGIN: f64 = 10.0;
const TITLE_H: f64 = 36.0;
const TEXT_H: f64 = 3.5;
/// The standard scales, model to paper, largest first.
pub(super) const SCALES: [f64; 17] = [50.0, 20.0, 10.0, 5.0, 2.0, 1.0, 0.5, 0.2, 0.1, 0.05, 0.02, 0.01, 0.005, 0.002, 0.001, 0.0005, 0.0002];

/// Paper sizes in mm (landscape: long side first).
pub(super) fn paper(name: &str) -> Option<(f64, f64)> {
    Some(match name.to_ascii_uppercase().as_str() {
        "A0" => (1189.0, 841.0),
        "A1" => (841.0, 594.0),
        "A2" => (594.0, 420.0),
        "A3" => (420.0, 297.0),
        "A4" => (297.0, 210.0),
        _ => return None,
    })
}

/// `size: [length, height]` in mm: a sheet of any size (100…5000), instead of `paper`.
fn custom_size(p: &Value) -> Result<Option<(f64, f64)>> {
    let Some(v) = p.get("size") else { return Ok(None) };
    let ok = |x: &Value| x.as_f64().filter(|n| n.is_finite() && (100.0..=5000.0).contains(n));
    match v.as_array().map(Vec::as_slice) {
        Some([w, h]) => match (ok(w), ok(h)) {
            (Some(w), Some(h)) => Ok(Some((w, h))),
            _ => Err(bad(CMD, "size must be [length, height] between 100 and 5000 mm")),
        },
        _ => Err(bad(CMD, "size must be [length, height] between 100 and 5000 mm")),
    }
}

/// The grid cell of a view around the front view (column right, row up).
fn cell(view: StandardView, first_angle: bool) -> (i32, i32) {
    let s = if first_angle { -1 } else { 1 };
    match view {
        StandardView::Front => (0, 0),
        StandardView::Top => (0, s),
        StandardView::Bottom => (0, -s),
        StandardView::Right => (s, 0),
        StandardView::Left => (-s, 0),
        StandardView::Back => (2 * s, 0),
        StandardView::Iso => (-2 * s, 1),
    }
}

struct Placed {
    view: StandardView,
    lines: Vec<(Vec2, Vec2, bool)>,
    lo: Vec2,
    hi: Vec2,
}

fn ratio_label(scale: f64) -> String {
    if scale >= 1.0 { format!("{}:1", trim(scale)) } else { format!("1:{}", trim(1.0 / scale)) }
}

fn trim(v: f64) -> String {
    if (v - v.round()).abs() < 1e-9 { format!("{}", v.round() as i64) } else { format!("{v:.2}") }
}

fn text(layer: &str, at: Vec2, height: f64, t: String, entities: &mut Vec<DxfEntity>) {
    entities.push(DxfEntity { layer: layer.into(), shape: DxfShape::Text { at, height, angle_deg: 0.0, text: t } });
}

fn line(layer: &str, a: Vec2, b: Vec2, entities: &mut Vec<DxfEntity>) {
    entities.push(DxfEntity { layer: layer.into(), shape: DxfShape::Line(a, b) });
}

/// A heavy stroke (the cutting line's ends, the section arrows): three parallel lines, a little over a third of a millimetre wide.
fn heavy(a: Vec2, b: Vec2, entities: &mut Vec<DxfEntity>) {
    let n = (b.x - a.x).hypot(b.y - a.y);
    if !(n.is_finite() && n > 1e-9) {
        return;
    }
    let d = Vec2::new((b.x - a.x) / n, (b.y - a.y) / n);
    for k in -1..=1 {
        let o = f64::from(k) * 0.12;
        line("VISIBLE", Vec2::new(a.x - d.y * o, a.y + d.x * o), Vec2::new(b.x - d.y * o, b.y + d.x * o), entities);
    }
}

/// A section arrow at the end of a cutting line: a heavy stem, a solid head and the letter beside the tail.
fn section_arrow(end: Vec2, sight: Vec2, letter: char, th: f64, (ox, oy): (f64, f64), entities: &mut Vec<DxfEntity>) {
    // The head touches the end of the cutting line and points the way the section looks; the stem
    // runs back from it, and the letter stands beyond the tail.
    let tail = Vec2::new(end.x - sight.x * 14.0, end.y - sight.y * 14.0);
    heavy(tail, end, entities);
    let base = Vec2::new(end.x - sight.x * 5.0, end.y - sight.y * 5.0);
    let side = |w: f64| Vec2::new(base.x - sight.y * w, base.y + sight.x * w);
    for k in 0..=8 {
        let w = -1.8 + 0.45 * f64::from(k);
        line("VISIBLE", end, side(w), entities);
    }
    line("VISIBLE", side(-1.8), side(1.8), entities);
    text(
        "TEXT",
        Vec2::new(tail.x - sight.x * (th * 1.6) - th * 0.6 + ox, tail.y - sight.y * (th * 1.6) - th * 0.7 + oy),
        th * 1.5,
        letter.to_string(),
        entities,
    );
}

fn rect(layer: &str, lo: Vec2, hi: Vec2, entities: &mut Vec<DxfEntity>) {
    let points = vec![lo, Vec2::new(hi.x, lo.y), hi, Vec2::new(lo.x, hi.y), lo];
    entities.push(DxfEntity { layer: layer.into(), shape: DxfShape::Polyline { points } });
}

/// Views placed by hand: `placements: [{view, x, y, scale?, hidden?: dashed|omit, dims?}]`,
/// x and y the view's centre on the sheet in mm. Without a scale a view gets the largest standard
/// scale that fits a quarter of the free area.
#[allow(clippy::too_many_arguments)]
fn manual(
    p: &Value,
    scene: &meshes::Scene,
    parts: &[sketch::Part],
    key: Key,
    list: &[Value],
    sheet: (f64, f64),
    first_angle: bool,
    title: String,
    path: Option<String>,
) -> Result<Built> {
    // A view without a scale of its own takes the scale of the first view that has one (a projected
    // view follows its parent), so the drawing never shows TOP 1:1 beside RIGHT 1:2.
    if p.get("scale").is_none() {
        let plain = |it: &Value| it.get("detail").is_none() && it.get("scale_from").is_none();
        let given =
            list.iter().take(12).filter(|it| plain(it)).find_map(|it| it.get("scale").and_then(Value::as_f64).filter(|k| k.is_finite() && *k > 0.0));
        if let Some(k) = given
            && list.iter().take(12).any(|it| plain(it) && it.get("scale").and_then(Value::as_f64).is_none())
        {
            let filled: Vec<Value> = list
                .iter()
                .map(|it| {
                    let mut it = it.clone();
                    if plain(&it)
                        && it.get("scale").and_then(Value::as_f64).is_none()
                        && let Some(o) = it.as_object_mut()
                    {
                        o.insert("scale".into(), json!(k));
                    }
                    it
                })
                .collect();
            return manual_once(p, scene, parts, key, &filled, sheet, first_angle, title, path);
        }
    }
    let built = manual_once(p, scene, parts, key, list, sheet, first_angle, title.clone(), path.clone())?;
    // Views with no scale of their own all get the same one: the smallest each would have chosen, so
    // the drawing doesn't show one view at 1:1 beside another at 1:2.
    if p.get("scale").is_some() {
        return Ok(built);
    }
    let own = |i: usize| {
        list.get(i)
            .is_some_and(|it| it.get("scale").and_then(Value::as_f64).is_none() && it.get("scale_from").is_none() && it.get("detail").is_none())
    };
    let chosen: Vec<f64> = built
        .summary
        .get("boxes")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter(|b| b.get("index").and_then(Value::as_u64).is_some_and(|i| own(i as usize)))
                .filter_map(|b| b.get("scale").and_then(Value::as_f64))
                .collect()
        })
        .unwrap_or_default();
    // Every view follows the first one's scale.
    let lo = chosen.first().copied().unwrap_or(f64::INFINITY);
    let hi = chosen.iter().copied().fold(0.0_f64, f64::max);
    let lo_all = chosen.iter().copied().fold(f64::INFINITY, f64::min);
    if chosen.len() > 1 && lo.is_finite() && lo > 0.0 && hi - lo_all > 1e-12 {
        let mut common = p.clone();
        if let Some(o) = common.as_object_mut() {
            o.insert("scale".into(), json!(lo));
        }
        return manual_once(&common, scene, parts, key, list, sheet, first_angle, title, path);
    }
    Ok(built)
}

#[allow(clippy::too_many_arguments)]
fn manual_once(
    p: &Value,
    scene: &meshes::Scene,
    parts: &[sketch::Part],
    key: Key,
    list: &[Value],
    sheet: (f64, f64),
    first_angle: bool,
    title: String,
    path: Option<String>,
) -> Result<Built> {
    let (sheet_w, sheet_h) = sheet;
    let th = text_height(p);
    let mut any_centre = false;
    let default_dims = p.get("dimensions").and_then(Value::as_bool).unwrap_or(false);
    let mut entities: Vec<DxfEntity> = Vec::new();
    let mut boxes = Vec::new();
    let mut names = Vec::new();
    let mut any_dashed = false;
    let want_table = p.get("hole_table").and_then(Value::as_bool).unwrap_or(false);
    let mut table: Option<Vec<(Vec2, f64)>> = None;
    let mut scales: std::collections::BTreeMap<usize, f64> = std::collections::BTreeMap::new();
    let mut infos: std::collections::BTreeMap<usize, ViewInfo> = std::collections::BTreeMap::new();
    // Views a cutting line can be drawn on, and the sections to draw: (angles, x, y, centre, scale, lo, hi) and (axis, position, angles, letter).
    let mut frames: Vec<((f64, f64), f64, f64, Vec2, f64, Vec2, Vec2)> = Vec::new();
    let mut cuts: Vec<(usize, f64, (f64, f64), char, Option<([f64; 4], (f64, f64))>, [f64; 4])> = Vec::new();
    // Stepped cutting lines: the points, the angles of the view they were drawn on, the section's angles and its letter.
    let mut cut_paths: Vec<(Vec<Vec2>, (f64, f64), (f64, f64), char, [f64; 4])> = Vec::new();
    let mut centre_used = false;
    // Detail views: (circle u, v, radius, the view's angles, letter) so the circle and letter are drawn on the view it comes from.
    let mut details: Vec<([f64; 3], (f64, f64), char)> = Vec::new();
    let unit = |v: Vec2| {
        let n = (v.x * v.x + v.y * v.y).sqrt();
        if n > 1e-9 { Some(Vec2::new(v.x / n, v.y / n)) } else { None }
    };
    // The parts' real axes when the sheet is built from a design (owner: no centre line that is
    // not one), else read off the views.
    let real_axes = ROUND_AXES.with(|r| r.borrow().clone());
    let measured = real_axes.is_some();
    // Each axis with its cylinders' radii (none when read off the views).
    let (axes, radii): (Vec<(Vec3, Vec3)>, Vec<Vec<f64>>) = match real_axes {
        Some(list) => list.into_iter().map(|(a, b, r)| ((a, b), r)).unzip(),
        None => hole_axes(scene, parts, key).into_iter().map(|a| (a, Vec::new())).unzip(),
    };
    // The scale of the first plain view: a section drawn at the same scale needs no ratio in its title.
    let mut ref_scale: Option<f64> = None;
    for (index, item) in list.iter().take(12).enumerate() {
        let name = item.get("view").and_then(Value::as_str).ok_or_else(|| bad(CMD, "each placement needs a view"))?;
        let view = StandardView::parse(name).ok_or_else(|| bad(CMD, format!("unknown view `{name}`")))?;
        // A view taken from the model's own camera (what the 3D window shows): its angles.
        let custom = match (item.get("yaw").and_then(Value::as_f64), item.get("pitch").and_then(Value::as_f64)) {
            (Some(y), Some(p)) if y.is_finite() && p.is_finite() => Some((y, p)),
            _ => None,
        };
        let dashed = match item.get("hidden").and_then(Value::as_str).unwrap_or("omit") {
            "dashed" => true,
            "omit" => false,
            _ => return Err(bad(CMD, "hidden must be omit or dashed")),
        };
        // A section view: the outline where a plane cuts the bodies, hatched, instead of the
        // projected edges. `at` blank means the middle of the bodies along the axis.
        // A cutting line drawn by the user on the Top view: x1, y1, x2, y2 in model mm. The section looks at the
        // vertical plane through it, reading along the line.
        // The sheet-wide switch and a click on this section's arrow both turn it round; both together turn it back.
        let flip = p.get("section_flip").and_then(Value::as_bool).unwrap_or(false) != item.get("flip").and_then(Value::as_bool).unwrap_or(false);
        let section_line: Option<[f64; 4]> = item.get("section").and_then(|sec| sec.get("line")).and_then(Value::as_array).and_then(|a| {
            let n: Vec<f64> = a.iter().filter_map(Value::as_f64).collect();
            match n[..] {
                // Reversing the line turns the arrows, and the way the section looks, the other way round.
                [x1, y1, x2, y2] if n.iter().all(|v| v.is_finite() && v.abs() < 1e5) && ((x2 - x1).powi(2) + (y2 - y1).powi(2)).sqrt() > 1e-6 => {
                    // However it was drawn, a line starts as read left to right (or, nearly upright, bottom to
                    // top), so the first cut always looks the usual way; turning it round is the user's choice.
                    let drawn_back = if (x2 - x1).abs() >= (y2 - y1).abs() { x2 < x1 } else { y2 < y1 };
                    let (x1, y1, x2, y2) = if drawn_back { (x2, y2, x1, y1) } else { (x1, y1, x2, y2) };
                    Some(if flip { [x2, y2, x1, y1] } else { [x1, y1, x2, y2] })
                }
                _ => None,
            }
        });
        // A stepped cutting line: a chain of points (x, y, x, y, ...) in model mm on the same view. Its pieces that run
        // along the longest piece cut the part; the jogs between them add no width, as on a drawing sheet.
        let section_path: Option<Vec<Vec2>> = item.get("section").and_then(|sec| sec.get("path")).and_then(Value::as_array).and_then(|a| {
            let n: Vec<f64> = a.iter().filter_map(Value::as_f64).collect();
            if n.len() < 6 || n.len() % 2 != 0 || n.len() > 48 || n.iter().any(|v| !v.is_finite() || v.abs() > 1e5) {
                return None;
            }
            let mut pts: Vec<Vec2> = n.chunks_exact(2).filter_map(|c| if let [x, y] = c { Some(Vec2::new(*x, *y)) } else { None }).collect();
            // Read the usual way whichever end it was drawn from (see the straight line above).
            if let (Some(f), Some(l)) = (pts.first().copied(), pts.last().copied()) {
                let drawn_back = if (l.x - f.x).abs() >= (l.y - f.y).abs() { l.x < f.x } else { l.y < f.y };
                if drawn_back {
                    pts.reverse();
                }
            }
            if flip {
                pts.reverse();
            }
            Some(pts)
        });
        // The line is drawn on the view named by the item (u, v along that view's right and up): the cut plane
        // holds the line and the view's depth; the section looks along `back` = line direction x view's back.
        let src_cam =
            Camera { target: Vec3::ZERO, yaw: view.angles().0, pitch: view.angles().1, roll: 0.0, fov: 0.0, distance: 1.0e6, ..Camera::default() };
        let src_point = |q: Vec2| -> Vec3 {
            let (r, u, _) = src_cam.basis();
            Vec3::new(r.x * q.x + u.x * q.y, r.y * q.x + u.y * q.y, r.z * q.x + u.z * q.y)
        };
        let plane_of = |[x1, y1, x2, y2]: [f64; 4]| {
            let src = Camera {
                target: Vec3::ZERO,
                yaw: view.angles().0,
                pitch: view.angles().1,
                roll: 0.0,
                fov: 0.0,
                distance: 1.0e6,
                ..Camera::default()
            };
            let (r, u, b) = src.basis();
            let d3 =
                Vec3::new(r.x * (x2 - x1) + u.x * (y2 - y1), r.y * (x2 - x1) + u.y * (y2 - y1), r.z * (x2 - x1) + u.z * (y2 - y1)).normalized()?;
            let back = d3.cross(b).normalized()?;
            let p0 = Vec3::new(r.x * x1 + u.x * y1, r.y * x1 + u.y * y1, r.z * x1 + u.z * y1);
            let pitch = back.z.clamp(-1.0, 1.0).asin();
            let yaw = if back.z.abs() > 0.9999 { (-d3.y).atan2(d3.x) } else { (-back.x).atan2(-back.y) };
            Some((back, back.dot(p0), (yaw, pitch)))
        };
        let path_plane = section_path.as_ref().and_then(|pts| {
            let mut best: Option<(f64, [f64; 4])> = None;
            for w in pts.windows(2) {
                if let [a, b] = w {
                    let l = (b.x - a.x).hypot(b.y - a.y);
                    if best.is_none_or(|(bl, _)| l > bl) {
                        best = Some((l, [a.x, a.y, b.x, b.y]));
                    }
                }
            }
            best.and_then(|(_, l)| plane_of(l))
        });
        let line_plane = section_line.and_then(plane_of).or(path_plane);
        let custom = match line_plane {
            Some((_, _, angles)) => Some(angles),
            None => custom,
        };
        // A section on a plane of an axis (no drawn line) turns round by looking from the other side: the
        // opposite direction of sight, with the arrows on the cutting line pointing the other way.
        let custom = if flip && line_plane.is_none() && item.get("section").is_some() {
            let (yaw, pitch) = custom.unwrap_or_else(|| view.angles());
            Some((yaw + std::f64::consts::PI, -pitch))
        } else {
            custom
        };
        let section: Option<(usize, Option<f64>)> = if section_line.is_some() || section_path.is_some() {
            Some((3, None))
        } else {
            item.get("section").and_then(|sec| {
                let axis = match sec.get("axis").and_then(Value::as_str)? {
                    "x" => 0,
                    "y" => 1,
                    "z" => 2,
                    _ => return None,
                };
                Some((axis, sec.get("at").and_then(Value::as_f64).filter(|v| v.is_finite())))
            })
        };
        let mut section_at = 0.0;
        let mut cut_count = usize::MAX;
        let mut section_closing: Vec<(Vec2, Vec2)> = Vec::new();
        // A stepped section's pieces (from, to along the view's width, plane offset), for its centre lines.
        let mut step_pieces: Vec<(f64, f64, f64)> = Vec::new();
        let all = if let Some((axis, at)) = section {
            section_at = at.unwrap_or_else(|| middle(scene, axis));
            let cut = match (&section_path, line_plane) {
                (Some(pts), Some((normal, _, angles))) => {
                    let pts3: Vec<Vec3> = pts.iter().map(|q| src_point(*q)).collect();
                    let (cut, closing) = stepped_cut(scene, &pts3, normal, angles);
                    step_pieces = stepped_pieces(&pts3, normal, angles);
                    section_closing = closing;
                    cut
                }
                (_, Some((normal, offset, angles))) => cut_plane(scene, angles, normal, offset),
                _ => cut_outline(scene, custom.unwrap_or_else(|| view.angles()), axis, section_at),
            };
            if cut.is_empty() {
                return Err(bad(CMD, "the section plane does not cut any visible body"));
            }
            let (mut lo, mut hi) = (Vec2::new(f64::MAX, f64::MAX), Vec2::new(f64::MIN, f64::MIN));
            for (a, b) in &cut {
                for q in [a, b] {
                    lo = Vec2::new(lo.x.min(q.x), lo.y.min(q.y));
                    hi = Vec2::new(hi.x.max(q.x), hi.y.max(q.y));
                }
            }
            let behind = match line_plane {
                Some((normal, _, angles)) if section_path.is_some() => {
                    // What each piece of the stepped cut shows beyond its own plane, kept to that piece's stretch.
                    let pts3: Vec<Vec3> = section_path.iter().flatten().map(|q| src_point(*q)).collect();
                    let mut far: Vec<(Vec2, Vec2)> = Vec::new();
                    for (lo, hi, offset) in stepped_pieces(&pts3, normal, angles).into_iter().take(12) {
                        let piece = clip_x(&cut_plane(scene, angles, normal, offset), lo, hi);
                        far.extend(clip_x(&behind_edges(scene, angles, normal, offset, &piece), lo, hi));
                    }
                    far
                }
                Some((normal, offset, angles)) => behind_edges(scene, angles, normal, offset, &cut),
                None => {
                    let normal = match axis {
                        0 => Vec3::new(1.0, 0.0, 0.0),
                        1 => Vec3::new(0.0, 1.0, 0.0),
                        _ => Vec3::new(0.0, 0.0, 1.0),
                    };
                    behind_edges(scene, custom.unwrap_or_else(|| view.angles()), normal, section_at, &cut)
                }
            };
            cut_count = cut.len();
            let mut lines: Vec<(Vec2, Vec2, bool)> = cut.into_iter().map(|(a, b)| (a, b, false)).collect();
            lines.extend(behind.into_iter().map(|(a, b)| (a, b, false)));
            std::rc::Rc::new(Projected { lines, lo, hi })
        } else if item.get("exploded").is_some_and(|v| !v.is_null() && *v != Value::Bool(false))
            && let Some((sc, pa, k)) = EXPLODED.with(|e| e.borrow().clone())
        {
            view_lines(&sc, &pa, view, custom, k)?
        } else {
            view_lines(scene, parts, view, custom, key)?
        };
        // A detail view: the part of this view inside a circle (u, v, radius in the view's own mm), drawn larger.
        let detail: Option<[f64; 3]> = if section.is_some() {
            None
        } else {
            item.get("detail").and_then(Value::as_array).and_then(|a| {
                let n: Vec<f64> = a.iter().filter_map(Value::as_f64).collect();
                match n[..] {
                    [u, v, r] if [u, v, r].iter().all(|x| x.is_finite() && x.abs() < 1e5) && r > 1e-6 => Some([u, v, r]),
                    _ => None,
                }
            })
        };
        let all = match detail {
            Some([u, v, r]) => std::rc::Rc::new(Projected {
                lines: clip_disk(&all.lines, Vec2::new(u, v), r),
                lo: Vec2::new(u - r, v - r),
                hi: Vec2::new(u + r, v + r),
            }),
            None => all,
        };
        if all.lo.x > all.hi.x {
            continue;
        }
        // A side view beside the top view is turned by quarter turns so its depth runs the same way.
        let quarter = item.get("rot").and_then(Value::as_u64).map_or(0, |n| (n % 4) as usize);
        let all = if quarter == 0 { all } else { turn(&all, quarter) };
        // A section cut along a slanted line is turned by that slant (degrees, counter-clockwise).
        let spin = match item.get("rot_deg").and_then(Value::as_f64).filter(|d| d.is_finite()) {
            Some(d) => d % 360.0,
            // Cut along any line: the view is projected along the cut, so the cutting line's direction in
            // the section (where it runs in the cut plane) lies along the line's direction on the sheet.
            None => match (
                section_line.or_else(|| {
                    // A stepped line turns by its longest piece, the one its plane was taken from.
                    let pts = section_path.as_ref()?;
                    pts.windows(2)
                        .filter_map(|w| if let [a, b] = w { Some([a.x, a.y, b.x, b.y]) } else { None })
                        .max_by(|u, v| (u[2] - u[0]).hypot(u[3] - u[1]).total_cmp(&(v[2] - v[0]).hypot(v[3] - v[1])))
                }),
                line_plane,
            ) {
                (Some([x1, y1, x2, y2]), Some((_, _, ang))) if quarter == 0 => {
                    let basis = |a: (f64, f64)| {
                        Camera { target: Vec3::ZERO, yaw: a.0, pitch: a.1, roll: 0.0, fov: 0.0, distance: 1.0e6, ..Camera::default() }.basis()
                    };
                    let (r, u, _) = basis(view.angles());
                    let (rs, us, _) = basis(ang);
                    let d3 = Vec3::new(r.x * (x2 - x1) + u.x * (y2 - y1), r.y * (x2 - x1) + u.y * (y2 - y1), r.z * (x2 - x1) + u.z * (y2 - y1));
                    let img = (d3.dot(rs), d3.dot(us));
                    if img.0.hypot(img.1) < 1e-9 || (x2 - x1).hypot(y2 - y1) < 1e-9 {
                        0.0
                    } else {
                        let deg = ((y2 - y1).atan2(x2 - x1) - img.1.atan2(img.0)).to_degrees() % 360.0;
                        // A line within a few degrees of an axis is that axis: no stray tilt.
                        let nearest = (deg / 90.0).round() * 90.0;
                        let deg = if (deg - nearest).abs() <= 8.0 { nearest } else { deg };
                        if deg.abs() < 0.05 { 0.0 } else { deg }
                    }
                }
                _ => 0.0,
            },
        };
        let all = if spin == 0.0 { all } else { turn_by(&all, spin.to_radians()) };
        // The stepped section's closing edges (for the hatch) turn with the view, or the hatch breaks apart.
        if !section_closing.is_empty() && (quarter % 4 != 0 || spin != 0.0) {
            let (sn, cs) = spin.to_radians().sin_cos();
            let turned = |q: Vec2| {
                let q = match quarter % 4 {
                    1 => Vec2::new(-q.y, q.x),
                    2 => Vec2::new(-q.x, -q.y),
                    3 => Vec2::new(q.y, -q.x),
                    _ => q,
                };
                Vec2::new(q.x * cs - q.y * sn, q.x * sn + q.y * cs)
            };
            section_closing = section_closing.iter().map(|(a, b)| (turned(*a), turned(*b))).collect();
        }
        let (w, h) = (all.hi.x - all.lo.x, all.hi.y - all.lo.y);
        // A view projected from another keeps that view's scale unless it has its own.
        let inherited = item.get("scale_from").and_then(Value::as_u64).and_then(|i| scales.get(&(i as usize)).copied());
        let scale = match item.get("scale").and_then(Value::as_f64) {
            Some(k) if k.is_finite() && (1e-4..=1e3).contains(&k) => k,
            Some(_) => return Err(bad(CMD, "scale must be 0.0001…1000")),
            None if inherited.is_some() => inherited.unwrap_or(1.0),
            None if p.get("scale").and_then(Value::as_f64).is_some_and(|k| k.is_finite() && (1e-4..=1e3).contains(&k)) => {
                p.get("scale").and_then(Value::as_f64).unwrap_or(1.0)
            }
            None => {
                let (aw, ah) = ((sheet_w - 2.0 * MARGIN - 44.0) / 2.0, (sheet_h - 2.0 * MARGIN - TITLE_H - 44.0) / 2.0);
                let fit = (aw / w.max(1e-9)).min(ah / h.max(1e-9));
                SCALES.iter().copied().find(|k| *k <= fit).unwrap_or(0.0002)
            }
        };
        let num = |k: &str, d: f64| item.get(k).and_then(Value::as_f64).filter(|v| v.is_finite() && v.abs() < 1e5).unwrap_or(d);
        let (x, y) = (num("x", sheet_w / 2.0), num("y", sheet_h / 2.0 + TITLE_H / 2.0));
        let c = Vec2::new((all.lo.x + all.hi.x) / 2.0, (all.lo.y + all.hi.y) / 2.0);
        let to_sheet = |q: Vec2| Vec2::new(x + (q.x - c.x) * scale, y + (q.y - c.y) * scale);
        // A hole's rim arrives as many short chords: draw each round loop as one circle, which
        // keeps it smooth at any zoom and gives it a centre to snap to.
        let (seen, hid) = if section.is_none() {
            (
                loops(all.lines.iter().filter(|l| !l.2).map(|l| (l.0, l.1)).collect()),
                if dashed { loops(all.lines.iter().filter(|l| l.2).map(|l| (l.0, l.1)).collect()) } else { Vec::new() },
            )
        } else {
            (Vec::new(), Vec::new())
        };
        let on_loop = |set: &[(Vec2, f64)], a: Vec2, b: Vec2| {
            set.iter().any(|(c, r)| {
                let tol = 1e-2 * r + 1e-9;
                (a.dist(*c) - r).abs() <= tol && (b.dist(*c) - r).abs() <= tol && a.dist(b) <= 0.8 * r
            })
        };
        for (a, b, hidden) in all.lines.iter() {
            if *hidden && !dashed {
                continue;
            }
            if on_loop(if *hidden { hid.as_slice() } else { seen.as_slice() }, *a, *b) {
                continue;
            }
            any_dashed |= *hidden;
            line(if *hidden { "HIDDEN" } else { "VISIBLE" }, to_sheet(*a), to_sheet(*b), &mut entities);
        }
        for (set, layer) in [(&seen, "VISIBLE"), (&hid, "HIDDEN")] {
            for (c, r) in set.iter().filter(|(c, r)| c.is_finite() && r.is_finite() && *r > 1e-6) {
                any_dashed |= layer == "HIDDEN";
                entities.push(DxfEntity { layer: layer.into(), shape: DxfShape::Circle { c: to_sheet(*c), r: *r * scale } });
            }
        }
        let angles = custom.unwrap_or_else(|| view.angles());
        let auto_letter =
            char::from(b'A' + list.iter().take(index).filter(|it| it.get("section").is_some() || it.get("detail").is_some()).count().min(25) as u8);
        // The user's own letter (one letter or digit) replaces the automatic one.
        let letter = item
            .get("letter")
            .and_then(Value::as_str)
            .and_then(|t| t.trim().chars().next())
            .filter(|c| c.is_ascii_alphanumeric())
            .map_or(auto_letter, |c| c.to_ascii_uppercase());
        // Where the user dragged the section letters to: their shift from the automatic spot, per end (mm).
        let letter_off: [f64; 4] = {
            let v: Vec<f64> = item
                .get("letter_off")
                .and_then(Value::as_array)
                .map(|a| a.iter().filter_map(Value::as_f64).filter(|v| v.is_finite()).collect())
                .unwrap_or_default();
            let g = |i: usize| v.get(i).copied().unwrap_or(0.0).clamp(-500.0, 500.0);
            [g(0), g(1), g(2), g(3)]
        };
        match section {
            None => {
                if let Some(d) = detail {
                    details.push((d, view.angles(), letter));
                }
                frames.push((angles, x, y, c, scale, all.lo, all.hi));
            }
            Some(_) if section_path.is_some() => {
                if let Some(pts) = &section_path {
                    cut_paths.push((pts.clone(), view.angles(), angles, letter, letter_off));
                }
            }
            Some((axis, _)) => cuts.push((axis, section_at, angles, letter, section_line.map(|l| (l, view.angles())), letter_off)),
        }
        if section.is_some() {
            let mut segments: Vec<(Vec2, Vec2)> = all.lines.iter().take(cut_count).map(|(a, b, _)| (to_sheet(*a), to_sheet(*b))).collect();
            segments.extend(section_closing.iter().map(|(a, b)| (to_sheet(*a), to_sheet(*b))));
            hatch(&segments, 3.0, &mut entities);
        }
        // A straight section shows the axes of the holes that lie in its cutting plane (the bore, holes cut
        // through their middle) as centre lines, turned with the view like the rest of its drawing.
        if let Some((sec_axis, _)) = section
            && !axes.is_empty()
            && (section_path.is_none() || !step_pieces.is_empty())
        {
            let (n, off, ang) = match line_plane {
                Some((n, o, a)) => (n, o, a),
                None => {
                    let n = match sec_axis {
                        0 => Vec3::new(1.0, 0.0, 0.0),
                        1 => Vec3::new(0.0, 1.0, 0.0),
                        _ => Vec3::new(0.0, 0.0, 1.0),
                    };
                    (n, section_at, custom.unwrap_or_else(|| view.angles()))
                }
            };
            let cam = Camera { target: Vec3::ZERO, yaw: ang.0, pitch: ang.1, roll: 0.0, fov: 0.0, distance: 1.0e6, ..Camera::default() };
            let (rv, uv, _) = cam.basis();
            let (sn, cs) = spin.to_radians().sin_cos();
            let turned = |q: Vec2| {
                let q = match quarter % 4 {
                    1 => Vec2::new(-q.y, q.x),
                    2 => Vec2::new(-q.x, -q.y),
                    3 => Vec2::new(q.y, -q.x),
                    _ => q,
                };
                Vec2::new(q.x * cs - q.y * sn, q.x * sn + q.y * cs)
            };
            for (p0, p1) in axes.iter().take(200) {
                // A straight cut has one plane; a stepped one has a plane per piece, and an axis belongs to the
                // piece whose plane holds it and whose stretch it lies in.
                let in_plane = |o: f64| (n.dot(*p0) - o).abs() <= 0.05 && (n.dot(*p1) - o).abs() <= 0.05;
                let wanted = if step_pieces.is_empty() {
                    in_plane(off)
                } else {
                    step_pieces.iter().any(|(lo, hi, o)| in_plane(*o) && p0.dot(rv) >= *lo - 0.05 && p0.dot(rv) <= *hi + 0.05)
                };
                if !wanted {
                    continue;
                }
                let (mut q0, mut q1) = (Vec2::new(p0.dot(rv), p0.dot(uv)), Vec2::new(p1.dot(rv), p1.dot(uv)));
                // An upright axis runs the length of its hole as the cut itself shows it: between the two walls
                // standing either side of it.
                if !measured
                    && (q0.x - q1.x).abs() < 1e-6
                    && let Some((lo, hi)) = wall_span(&all.lines, q0.x)
                {
                    (q0, q1) = (Vec2::new(q0.x, lo), Vec2::new(q0.x, hi));
                }
                let a = to_sheet(turned(q0));
                let b = to_sheet(turned(q1));
                let d = Vec2::new(b.x - a.x, b.y - a.y);
                let len = (d.x * d.x + d.y * d.y).sqrt();
                if len.is_finite() && len > 1.0 {
                    let over = (len * 0.15).clamp(1.5, 3.0);
                    let u = Vec2::new(d.x / len * over, d.y / len * over);
                    line("CENTER", Vec2::new(a.x - u.x, a.y - u.y), Vec2::new(b.x + u.x, b.y + u.y), &mut entities);
                    any_centre = true;
                }
            }
        }
        // A section cut along a drawn line: the axis of every hole the line cuts (the bore, holes cut through
        // the middle or off to one side) is a centre line across the view, as on a folded drawing.
        if let (Some([x1, y1, x2, y2]), Some((_, _, ang)), None) = (section_line, line_plane, section_path.as_ref())
            && (x2 - x1).hypot(y2 - y1) > 1e-9
            && let Ok(base) = view_lines(scene, parts, view, None, key)
        {
            let basis = |a: (f64, f64)| {
                Camera { target: Vec3::ZERO, yaw: a.0, pitch: a.1, roll: 0.0, fov: 0.0, distance: 1.0e6, ..Camera::default() }.basis()
            };
            let (r, u, _) = basis(view.angles());
            let (rs, _, _) = basis(ang);
            let len = (x2 - x1).hypot(y2 - y1);
            let (sn, cs) = spin.to_radians().sin_cos();
            let turned = |q: Vec2| {
                let q = match quarter % 4 {
                    1 => Vec2::new(-q.y, q.x),
                    2 => Vec2::new(-q.x, -q.y),
                    3 => Vec2::new(q.y, -q.x),
                    _ => q,
                };
                Vec2::new(q.x * cs - q.y * sn, q.x * sn + q.y * cs)
            };
            let dir = turned(Vec2::new(0.0, 1.0));
            let mut done: Vec<f64> = Vec::new();
            for (c, rad) in circles(&base.lines, false).iter().take(200) {
                let off = ((x2 - x1) * (c.y - y1) - (y2 - y1) * (c.x - x1)).abs() / len;
                if !rad.is_finite() || *rad < 0.5 || off > *rad + 0.3 {
                    continue;
                }
                let p3 = Vec3::new(r.x * c.x + u.x * c.y, r.y * c.x + u.y * c.y, r.z * c.x + u.z * c.y);
                let xi = p3.dot(rs);
                if !xi.is_finite() || done.iter().any(|d| (d - xi).abs() < 0.05) {
                    continue;
                }
                done.push(xi);
                // The line runs the hole's own length: the extent of its two walls in the cut, not the
                // whole view.
                let seg = match vertical_span(&all.lines, xi, *rad) {
                    Some((lo, hi)) => Some((turned(Vec2::new(xi, lo)), turned(Vec2::new(xi, hi)))),
                    None => clip_line(turned(Vec2::new(xi, 0.0)), dir, all.lo, all.hi),
                };
                if let Some((a, b)) = seg {
                    let (a, b) = (to_sheet(a), to_sheet(b));
                    let d = Vec2::new(b.x - a.x, b.y - a.y);
                    let l = (d.x * d.x + d.y * d.y).sqrt();
                    if l.is_finite() && l > 1.0 {
                        let over = (l * 0.15).clamp(1.5, 3.0);
                        let e = Vec2::new(d.x / l * over, d.y / l * over);
                        line("CENTER", Vec2::new(a.x - e.x, a.y - e.y), Vec2::new(b.x + e.x, b.y + e.y), &mut entities);
                        any_centre = true;
                    }
                }
            }
        }
        let centres_on =
            section.is_none() && detail.is_none() && quarter == 0 && spin == 0.0 && item.get("center").and_then(Value::as_bool).unwrap_or(true);
        if centres_on && view != StandardView::Iso {
            let here = circles(&all.lines, true);
            // Hole axes carry over to the view projected from this one (and back): a circle in one
            // view is a pair of parallel lines in the aligned view, with the centre line between.
            let link = item
                .get("align")
                .and_then(Value::as_array)
                .and_then(|a| Some((a.first()?.as_u64()? as usize, a.get(1)?.as_bool()?)))
                // Views placed one by one still share their hole axes when their projections share an axis.
                .or_else(|| if custom.is_some() { None } else { infos.iter().find_map(|(i, info)| shared_axis(view, info.view).map(|h| (*i, h))) });
            if let Some((pi, horizontal)) = link
                && axes.is_empty()
                && let Some(par) = infos.get(&pi)
            {
                for (c, r) in &par.circles {
                    if let Some((lo, hi)) = axis_span(&all.lines, *c, *r, horizontal) {
                        axis_line(
                            Vec2::new(lo, c.y),
                            Vec2::new(hi, c.y),
                            Vec2::new(c.x, lo),
                            Vec2::new(c.x, hi),
                            horizontal,
                            &to_sheet,
                            &mut entities,
                        );
                        any_centre = true;
                    }
                }
                let parent_sheet = |q: Vec2| Vec2::new(par.x + (q.x - par.c.x) * par.scale, par.y + (q.y - par.c.y) * par.scale);
                for (c, r) in &here {
                    if let Some((lo, hi)) = axis_span(&par.lines.lines, *c, *r, horizontal) {
                        axis_line(
                            Vec2::new(lo, c.y),
                            Vec2::new(hi, c.y),
                            Vec2::new(c.x, lo),
                            Vec2::new(c.x, hi),
                            horizontal,
                            &parent_sheet,
                            &mut entities,
                        );
                        any_centre = true;
                    }
                }
            }
            infos.insert(index, ViewInfo { lines: all.clone(), circles: here, x, y, c, scale, view });
        }
        // Every projected view: each hole's axis, wherever it shows as a line, is drawn as a centre line.
        // A view turned by quarter turns or by an angle shows them turned with it.
        if section.is_none() && detail.is_none() && item.get("center").and_then(Value::as_bool).unwrap_or(true) && !axes.is_empty() {
            let cam = Camera { target: Vec3::ZERO, yaw: angles.0, pitch: angles.1, roll: 0.0, fov: 0.0, distance: 1.0e6, ..Camera::default() };
            let (rv, uv, _) = cam.basis();
            let (sn, cs) = spin.to_radians().sin_cos();
            let turned = |q: Vec2| {
                let q = match quarter % 4 {
                    1 => Vec2::new(-q.y, q.x),
                    2 => Vec2::new(-q.x, -q.y),
                    3 => Vec2::new(q.y, -q.x),
                    _ => q,
                };
                Vec2::new(q.x * cs - q.y * sn, q.x * sn + q.y * cs)
            };
            for (k, (p0, p1)) in axes.iter().enumerate() {
                let (q0, q1) = (Vec2::new(p0.dot(rv), p0.dot(uv)), Vec2::new(p1.dot(rv), p1.dot(uv)));
                // A part's axis only where the part shows (owner: no centre line of something hidden
                // when hidden lines are not drawn): an outline line of one of its cylinders beside it.
                if let Some(rs) = radii.get(k)
                    && !rs.is_empty()
                    && !shows_beside(&all.lines, q0, q1, rs, dashed)
                {
                    continue;
                }
                let a = to_sheet(turned(q0));
                let b = to_sheet(turned(q1));
                let d = Vec2::new(b.x - a.x, b.y - a.y);
                let len = (d.x * d.x + d.y * d.y).sqrt();
                if len.is_finite() && len > 1.0 {
                    let over = (len * 0.15).clamp(1.5, 3.0);
                    let u = Vec2::new(d.x / len * over, d.y / len * over);
                    line("CENTER", Vec2::new(a.x - u.x, a.y - u.y), Vec2::new(b.x + u.x, b.y + u.y), &mut entities);
                    any_centre = true;
                }
            }
        }
        if section.is_none() && detail.is_none() && item.get("center").and_then(Value::as_bool).unwrap_or(true) {
            let mode = str_(p, "centre_mode").unwrap_or("lines");
            let found = circles(&all.lines, dashed);
            for (c, r) in &found {
                let (cs, rs) = (to_sheet(*c), *r * scale);
                if rs < 0.4 {
                    continue;
                }
                // lines: a full cross through the circle; marks: a small cross at its centre.
                let extra = p.get("centre_extra").and_then(Value::as_f64).filter(|v| v.is_finite()).unwrap_or(3.0).clamp(0.0, 50.0);
                // A small cross grows by whatever the length is set above its default of 3 mm.
                // A line never reaches further past its circle than a quarter of the circle (3 to 12 mm): a long setting
                // keeps the small holes and the big rim in proportion.
                let past = extra.min((rs * 0.25).clamp(3.0, 12.0));
                let reach = if mode == "marks" { (rs * 0.5).clamp(1.5, 4.0) + (extra - 3.0).max(0.0).min(past) } else { rs + past };
                line("CENTER", Vec2::new(cs.x - reach, cs.y), Vec2::new(cs.x + reach, cs.y), &mut entities);
                line("CENTER", Vec2::new(cs.x, cs.y - reach), Vec2::new(cs.x, cs.y + reach), &mut entities);
                any_centre = true;
            }
            if p.get("bolt_circle").and_then(Value::as_bool).unwrap_or(false) {
                for (c, big) in bolt_circles(&found) {
                    entities.push(DxfEntity { layer: "CENTER".into(), shape: DxfShape::Circle { c: to_sheet(c), r: big * scale } });
                    any_centre = true;
                }
            }
        }
        // The first plain orthographic view with holes gets tags and a coordinate table; the
        // origin is the view's lower-left corner.
        if want_table && table.is_none() && section.is_none() && view != StandardView::Iso {
            let mut found = circles(&all.lines, false);
            found.retain(|(_, r)| r.is_finite() && *r > 1e-6);
            if !found.is_empty() {
                found.sort_by(|a, b| a.1.total_cmp(&b.1).then(a.0.y.total_cmp(&b.0.y)).then(a.0.x.total_cmp(&b.0.x)));
                found.truncate(40);
                for (i, (c, r)) in found.iter().enumerate() {
                    let at = to_sheet(*c);
                    text("TEXT", Vec2::new(at.x + r * scale + 1.0, at.y + r * scale + 1.0), th * 0.8, format!("H{}", i + 1), &mut entities);
                }
                table = Some(found.into_iter().map(|(c, r)| (Vec2::new(c.x - all.lo.x, c.y - all.lo.y), r)).collect());
            }
        }
        let dims = item.get("dims").and_then(Value::as_bool).unwrap_or(default_dims) && view != StandardView::Iso;
        let (lo, hi) = (to_sheet(all.lo), to_sheet(all.hi));
        if dims {
            let off = 10.0;
            let yy = lo.y - off;
            line("DIM", Vec2::new(lo.x, lo.y - 2.0), Vec2::new(lo.x, yy - 2.0), &mut entities);
            line("DIM", Vec2::new(hi.x, lo.y - 2.0), Vec2::new(hi.x, yy - 2.0), &mut entities);
            line("DIM", Vec2::new(lo.x, yy), Vec2::new(hi.x, yy), &mut entities);
            text("DIM", Vec2::new((lo.x + hi.x) / 2.0, yy + 1.2), th, trim_mm(w), &mut entities);
            let xx = lo.x - off;
            line("DIM", Vec2::new(lo.x - 2.0, lo.y), Vec2::new(xx - 2.0, lo.y), &mut entities);
            line("DIM", Vec2::new(lo.x - 2.0, hi.y), Vec2::new(xx - 2.0, hi.y), &mut entities);
            line("DIM", Vec2::new(xx, lo.y), Vec2::new(xx, hi.y), &mut entities);
            entities.push(DxfEntity {
                layer: "DIM".into(),
                shape: DxfShape::Text { at: Vec2::new(xx - 1.2, (lo.y + hi.y) / 2.0), height: th, angle_deg: 90.0, text: trim_mm(h) },
            });
        }
        let same = ref_scale.is_some_and(|r| (r - scale).abs() <= 1e-9 * r.abs().max(1e-9));
        let ratio = if same { String::new() } else { format!("  {}", ratio_label(scale)) };
        let caption = match section {
            Some((axis, _)) if axis > 2 => format!("SECTION {letter}-{letter}{ratio}"),
            Some((axis, _)) => {
                format!("SECTION {letter}-{letter} ({}={}){ratio}", ["X", "Y", "Z"].get(axis).copied().unwrap_or("?"), trim_mm(section_at))
            }
            None if detail.is_some() => format!("DETAIL {letter}  {}", ratio_label(scale)),
            None => format!("{}  {}", if custom.is_some() { "Model view" } else { view_name(view) }, ratio_label(scale)),
        };
        if section.is_none() && detail.is_none() && ref_scale.is_none() {
            ref_scale = Some(scale);
        }
        // The user's own caption replaces it; an empty one hides it.
        let caption = match item.get("label").and_then(Value::as_str) {
            Some(t) => t.chars().take(80).collect::<String>(),
            None => caption,
        };
        if !caption.trim().is_empty() {
            // The caption can be dragged off its place: `cap` is its move in mm.
            let cap: Vec<f64> = item
                .get("cap")
                .and_then(Value::as_array)
                .map(|a| a.iter().filter_map(Value::as_f64).filter(|v| v.is_finite()).collect())
                .unwrap_or_default();
            let (cdx, cdy) = (cap.first().copied().unwrap_or(0.0).clamp(-2000.0, 2000.0), cap.get(1).copied().unwrap_or(0.0).clamp(-2000.0, 2000.0));
            text("TEXT", Vec2::new(x + cdx, lo.y - if dims { 18.0 } else { 8.0 } + cdy), th, caption, &mut entities);
        }
        scales.insert(index, scale);
        boxes.push(json!({"index": index, "view": name, "x": x, "y": y, "w": w * scale, "h": h * scale, "scale": scale, "cx": c.x, "cy": c.y}));
        names.push(view_name(view).to_string());
    }
    // Each detail's circle and letter on the views it was taken from.
    for ([u, v, r], from, letter) in &details {
        for (angles, x, y, c, scale, _, _) in &frames {
            if (angles.0 - from.0).abs() > 1e-6 || (angles.1 - from.1).abs() > 1e-6 {
                continue;
            }
            let at = Vec2::new(x + (u - c.x) * scale, y + (v - c.y) * scale);
            let rs = r * scale;
            if !(rs.is_finite() && rs > 0.3) {
                continue;
            }
            entities.push(DxfEntity { layer: "DIM".into(), shape: DxfShape::Circle { c: at, r: rs } });
            let off = rs * std::f64::consts::FRAC_1_SQRT_2 + 1.5;
            text("TEXT", Vec2::new(at.x + off, at.y + off), th, letter.to_string(), &mut entities);
        }
    }
    // The cutting line of each section on the views it crosses: a chain line with arrows toward the
    // direction of sight, and the section's letter at both ends.
    for (axis, at, sec_angles, letter, sec_line, loff) in &cuts {
        let sec_cam =
            Camera { target: Vec3::ZERO, yaw: sec_angles.0, pitch: sec_angles.1, roll: 0.0, fov: 0.0, distance: 1.0e6, ..Camera::default() };
        let (_, _, back) = sec_cam.basis();
        let e = match axis {
            0 => Vec3::new(1.0, 0.0, 0.0),
            1 => Vec3::new(0.0, 1.0, 0.0),
            _ => Vec3::new(0.0, 0.0, 1.0),
        };
        // A section's cutting line is drawn on one view (owner: not on every view it crosses): the
        // plan (top or bottom) view when the plane shows edge-on there, else the first one it does.
        let mut order: Vec<&_> = frames.iter().collect();
        order.sort_by_key(|f| if (f.0.1.abs() - std::f64::consts::FRAC_PI_2).abs() < 1e-3 { 0 } else { 1 });
        let mut drawn = false;
        for (angles, x, y, c, scale, lo, hi) in order {
            if drawn && sec_line.is_none() {
                break;
            }
            let cam = Camera { target: Vec3::ZERO, yaw: angles.0, pitch: angles.1, roll: 0.0, fov: 0.0, distance: 1.0e6, ..Camera::default() };
            let (right, up, _) = cam.basis();
            let (sx, sy) = (e.dot(right), e.dot(up));
            let (vx, vy) = (back.dot(right), back.dot(up));
            let to_sheet = |q: Vec2| Vec2::new(x + (q.x - c.x) * scale, y + (q.y - c.y) * scale);
            // `along`: the direction the line runs in the view, `sight`: where the arrows point.
            let (p1, p2, sight) = if let Some(([x1, y1, x2, y2], from)) = sec_line {
                // A drawn cutting line shows on the views it was drawn on (same direction of sight), at the same spot.
                if (angles.0 - from.0).abs() > 1e-6 || (angles.1 - from.1).abs() > 1e-6 {
                    continue;
                }
                let Some(s) = unit(Vec2::new(-vx, -vy)) else { continue };
                (Vec2::new(*x1, *y1), Vec2::new(*x2, *y2), s)
            } else if sx.abs() > 0.99 {
                let u = at * sx;
                (Vec2::new(u, lo.y), Vec2::new(u, hi.y), Vec2::new(-vx.signum(), 0.0))
            } else if sy.abs() > 0.99 {
                let v = at * sy;
                (Vec2::new(lo.x, v), Vec2::new(hi.x, v), Vec2::new(0.0, -vy.signum()))
            } else {
                continue;
            };
            if sight.x == 0.0 && sight.y == 0.0 || !(sight.x.is_finite() && sight.y.is_finite()) {
                continue;
            }
            let (a, b) = (to_sheet(p1), to_sheet(p2));
            let Some(dir) = unit(Vec2::new(b.x - a.x, b.y - a.y)) else { continue };
            let (a, b) = (Vec2::new(a.x - dir.x * 2.5, a.y - dir.y * 2.5), Vec2::new(b.x + dir.x * 2.5, b.y + dir.y * 2.5));
            line("CENTER", a, b, &mut entities);
            centre_used = true;
            drawn = true;
            // Heavy ends, as on a drawing sheet: the cutting line's ends are drawn thick.
            let stub = (((b.x - a.x).hypot(b.y - a.y)) * 0.25).clamp(3.0, 12.0);
            heavy(a, Vec2::new(a.x + dir.x * stub, a.y + dir.y * stub), &mut entities);
            heavy(b, Vec2::new(b.x - dir.x * stub, b.y - dir.y * stub), &mut entities);
            for (k, end) in [a, b].into_iter().enumerate() {
                let off = (loff.get(2 * k).copied().unwrap_or(0.0), loff.get(2 * k + 1).copied().unwrap_or(0.0));
                section_arrow(end, sight, *letter, th, off, &mut entities);
            }
        }
    }
    // A stepped cutting line: chain line along every piece, heavy at the ends and the bends, arrows and letters at the ends.
    for (pts, from, sec_angles, letter, loff) in &cut_paths {
        let sec_cam =
            Camera { target: Vec3::ZERO, yaw: sec_angles.0, pitch: sec_angles.1, roll: 0.0, fov: 0.0, distance: 1.0e6, ..Camera::default() };
        let (_, _, back) = sec_cam.basis();
        for (angles, x, y, c, scale, _, _) in &frames {
            if (angles.0 - from.0).abs() > 1e-6 || (angles.1 - from.1).abs() > 1e-6 {
                continue;
            }
            let cam = Camera { target: Vec3::ZERO, yaw: angles.0, pitch: angles.1, roll: 0.0, fov: 0.0, distance: 1.0e6, ..Camera::default() };
            let (right, up, _) = cam.basis();
            let Some(sight) = unit(Vec2::new(-back.dot(right), -back.dot(up))) else { continue };
            let sheet_pts: Vec<Vec2> = pts.iter().map(|q| Vec2::new(x + (q.x - c.x) * scale, y + (q.y - c.y) * scale)).collect();
            let n = sheet_pts.len();
            for (i, w) in sheet_pts.windows(2).enumerate() {
                let (Some(a), Some(b)) = (w.first(), w.get(1)) else { continue };
                let Some(dir) = unit(Vec2::new(b.x - a.x, b.y - a.y)) else { continue };
                let len = (b.x - a.x).hypot(b.y - a.y);
                let (mut a2, mut b2) = (*a, *b);
                if i == 0 {
                    a2 = Vec2::new(a.x - dir.x * 6.0, a.y - dir.y * 6.0);
                }
                if i + 2 == n {
                    b2 = Vec2::new(b.x + dir.x * 6.0, b.y + dir.y * 6.0);
                }
                line("CENTER", a2, b2, &mut entities);
                let stub = (len * 0.4).min(8.0);
                heavy(a2, Vec2::new(a.x + dir.x * stub, a.y + dir.y * stub), &mut entities);
                heavy(b2, Vec2::new(b.x - dir.x * stub, b.y - dir.y * stub), &mut entities);
            }
            centre_used = true;
            for (k, end) in [(0usize, sheet_pts.first()), (1, sheet_pts.last())] {
                let (Some(end), Some(other)) = (end, if k == 0 { sheet_pts.get(1) } else { sheet_pts.get(n.saturating_sub(2)) }) else { continue };
                let Some(dir) = unit(Vec2::new(end.x - other.x, end.y - other.y)) else { continue };
                let end = Vec2::new(end.x + dir.x * 6.0, end.y + dir.y * 6.0);
                let off = (loff.get(2 * k).copied().unwrap_or(0.0), loff.get(2 * k + 1).copied().unwrap_or(0.0));
                section_arrow(end, sight, *letter, th, off, &mut entities);
            }
        }
    }
    if let Some(rows) = &table {
        let row_h = th * 1.9;
        let cols = [14.0, 20.0, 20.0, 20.0];
        let width: f64 = cols.iter().sum();
        let x0 = sheet_w - MARGIN - width - 2.0;
        let top = sheet_h - MARGIN - 4.0;
        let bottom = top - row_h * (rows.len() as f64 + 1.0);
        rect("DIM", Vec2::new(x0, bottom), Vec2::new(x0 + width, top), &mut entities);
        let mut x = x0;
        for w in &cols[..3] {
            x += w;
            line("DIM", Vec2::new(x, bottom), Vec2::new(x, top), &mut entities);
        }
        let mut cells = vec![["HOLE".to_string(), "X".into(), "Y".into(), "DIA".into()]];
        cells.extend(rows.iter().enumerate().map(|(i, (c, r))| [format!("H{}", i + 1), trim_mm(c.x), trim_mm(c.y), trim_mm(2.0 * r)]));
        for (k, row) in cells.iter().enumerate() {
            let y = top - row_h * (k as f64 + 1.0);
            line("DIM", Vec2::new(x0, y), Vec2::new(x0 + width, y), &mut entities);
            let mut x = x0;
            for (w, t) in cols.iter().zip(row) {
                text("TEXT", Vec2::new(x + 1.5, y + row_h * 0.3), th * 0.8, t.clone(), &mut entities);
                x += w;
            }
        }
    }
    // Decimal places of the measured values (0..=4); absent = as many as needed, up to one.
    // The values' height and the arrows' length, each its own (default: the text height and 3 mm).
    let dim_th = p.get("dim_text_height").and_then(Value::as_f64).filter(|h| (1.0..=15.0).contains(h)).unwrap_or(th);
    let arrow = p.get("dim_arrow").and_then(Value::as_f64).filter(|a| (0.5..=12.0).contains(a)).unwrap_or(3.0);
    let decimals = p.get("dim_decimals").and_then(Value::as_u64).filter(|n| *n <= 4).map(|n| n as usize);
    if let Some(list) = p.get("dimension_items").and_then(Value::as_array) {
        for d in list.iter().take(600) {
            add_dimension(&mut entities, d, &boxes, dim_th, arrow, decimals);
        }
    }
    // Automatic dimensions (`auto_dims: true`): overall sizes, hole positions and diameters of every plain view.
    let made = if p.get("auto_dims").and_then(Value::as_bool).unwrap_or(false) {
        let views: Vec<autodim::AutoView> = infos
            .values()
            .map(|i| autodim::AutoView { view: i.view, lines: &i.lines.lines, circles: &i.circles, x: i.x, y: i.y, c: i.c, scale: i.scale })
            .collect();
        let made = autodim::items(&views, dim_th);
        for d in &made {
            add_dimension(&mut entities, d, &boxes, dim_th, arrow, decimals);
        }
        made
    } else {
        Vec::new()
    };
    AUTO_DIMS.with(|a| *a.borrow_mut() = made);
    // Ordinate dimensions: numbers measured from one datum point, on short leaders (no arrows).
    if let Some(o) = p.get("ordinate") {
        add_ordinates(&mut entities, o, &boxes, dim_th, decimals);
    }
    let entities = projection::connect(entities);
    finish(p, sheet, entities, title, "as shown".into(), first_angle, any_dashed, any_centre || centre_used, names, path, boxes)
}

/// Whether two standard views show one world axis the same way, and how: `Some(false)` when
/// they share the horizontal coordinate (front with top or bottom), `Some(true)` when they share
/// the vertical one (front with right). A hole's axis then lines up between them whatever their
/// place on the sheet.
fn shared_axis(a: StandardView, b: StandardView) -> Option<bool> {
    use StandardView::{Bottom, Front, Right, Top};
    match (a, b) {
        (Front, Top) | (Top, Front) | (Front, Bottom) | (Bottom, Front) => Some(false),
        (Front, Right) | (Right, Front) => Some(true),
        _ => None,
    }
}

/// What a placed view offers the views aligned with it.
struct ViewInfo {
    view: StandardView,
    lines: std::rc::Rc<Projected>,
    circles: Vec<(Vec2, f64)>,
    x: f64,
    y: f64,
    c: Vec2,
    scale: f64,
}

/// Where a hole of centre `c` and radius `r` seen end-on in an aligned view shows in `lines` as two
/// parallel lines `r` either side of its axis: the extent of those lines along the axis.
fn axis_span(lines: &[(Vec2, Vec2, bool)], c: Vec2, r: f64, horizontal: bool) -> Option<(f64, f64)> {
    let tol = (0.02 * r).max(0.05);
    let shared = if horizontal { c.y } else { c.x };
    let (mut lo, mut hi) = (f64::MAX, f64::MIN);
    let (mut near, mut far) = (false, false);
    for (a, b, _) in lines {
        let (pa, pb, sa, sb) = if horizontal { (a.x, b.x, a.y, b.y) } else { (a.y, b.y, a.x, b.x) };
        if (sa - sb).abs() > 1e-6 + 1e-3 * (pa - pb).abs() {
            continue;
        }
        let off = sa - shared;
        if (off + r).abs() <= tol {
            near = true;
        } else if (off - r).abs() <= tol {
            far = true;
        } else {
            continue;
        }
        lo = lo.min(pa.min(pb));
        hi = hi.max(pa.max(pb));
    }
    (near && far && hi > lo).then_some((lo, hi))
}

/// Hole axes in model space (start, end), from the circles seen in the Top, Front and Right views and the
/// lines the same holes make in the other views.
fn hole_axes(scene: &meshes::Scene, parts: &[sketch::Part], key: Key) -> Vec<(Vec3, Vec3)> {
    let (Ok(top), Ok(front), Ok(right)) = (
        view_lines(scene, parts, StandardView::Top, None, key),
        view_lines(scene, parts, StandardView::Front, None, key),
        view_lines(scene, parts, StandardView::Right, None, key),
    ) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    // Holes along Z: circles in the Top view; their length shows as two vertical lines in the Front or Right view.
    for (c, r) in circles(&top.lines, true).into_iter().take(40) {
        if let Some((z0, z1)) = vertical_span(&front.lines, c.x, r).or_else(|| vertical_span(&right.lines, c.y, r)) {
            out.push((Vec3::new(c.x, c.y, z0), Vec3::new(c.x, c.y, z1)));
        }
    }
    // Holes along Y: circles in the Front view (x, z); their length shows in the Top view.
    for (c, r) in circles(&front.lines, true).into_iter().take(40) {
        if let Some((y0, y1)) = vertical_span(&top.lines, c.x, r) {
            out.push((Vec3::new(c.x, y0, c.y), Vec3::new(c.x, y1, c.y)));
        }
    }
    // Holes along X: circles in the Right view (y, z); their length shows in the Top view.
    for (c, r) in circles(&right.lines, true).into_iter().take(40) {
        if let Some((x0, x1)) = axis_span(&top.lines, Vec2::new(0.0, c.x), r, true) {
            out.push((Vec3::new(x0, c.x, c.y), Vec3::new(x1, c.x, c.y)));
        }
    }
    out.truncate(120);
    out
}

/// Whether a line of the view runs along the axis `q0`–`q1` at one of the radii `rs` from it,
/// overlapping it: the cylinder's outline, so the part shows there (hidden lines count only when
/// the view draws them).
fn shows_beside(lines: &[(Vec2, Vec2, bool)], q0: Vec2, q1: Vec2, rs: &[f64], dashed: bool) -> bool {
    let d = Vec2::new(q1.x - q0.x, q1.y - q0.y);
    let len = (d.x * d.x + d.y * d.y).sqrt();
    if !(len > 1e-9) {
        return true;
    }
    let u = Vec2::new(d.x / len, d.y / len);
    let tol = rs.iter().cloned().fold(0.0_f64, f64::max).mul_add(0.03, 0.05);
    // The outline must run along a good part of the axis (30 %): the short pieces of other parts'
    // round edges that happen to lie in line with it do not count.
    let side = |r: f64| {
        let covered: f64 = lines
            .iter()
            .filter(|(_, _, hidden)| dashed || !*hidden)
            .filter_map(|(a, b, _)| {
                let e = Vec2::new(b.x - a.x, b.y - a.y);
                let el = (e.x * e.x + e.y * e.y).sqrt();
                if el < 1e-6 || (e.x * u.y - e.y * u.x).abs() > 0.02 * el {
                    return None;
                }
                let off = (a.x - q0.x) * u.y - (a.y - q0.y) * u.x;
                let (t0, t1) = ((a.x - q0.x) * u.x + (a.y - q0.y) * u.y, (b.x - q0.x) * u.x + (b.y - q0.y) * u.y);
                ((off - r).abs() <= tol).then(|| (t0.max(t1).min(len) - t0.min(t1).max(0.0)).max(0.0))
            })
            .sum();
        covered >= 0.3 * len
    };
    // Both outline lines of one cylinder: a stray line in line with one side is not the part.
    rs.iter().any(|r| side(*r) && side(-*r))
}

/// Vertical lines at `u - r` and `u + r` (a hole's two sides seen from the side): their extent along the vertical.
fn vertical_span(lines: &[(Vec2, Vec2, bool)], u: f64, r: f64) -> Option<(f64, f64)> {
    let tol = (0.02 * r).max(0.05);
    // Each side of the hole has its own extent; the hole is where both sides are present, so a stray
    // line on one side (another feature in line with it) cannot stretch the axis past the hole.
    let (mut near, mut far) = ((f64::MAX, f64::MIN), (f64::MAX, f64::MIN));
    for (a, b, _) in lines {
        if (a.x - b.x).abs() > 1e-6 + 1e-3 * (a.y - b.y).abs() {
            continue;
        }
        let off = a.x - u;
        let side = if (off + r).abs() <= tol {
            &mut near
        } else if (off - r).abs() <= tol {
            &mut far
        } else {
            continue;
        };
        side.0 = side.0.min(a.y.min(b.y));
        side.1 = side.1.max(a.y.max(b.y));
    }
    let (lo, hi) = (near.0.max(far.0), near.1.min(far.1));
    (near.0 <= near.1 && far.0 <= far.1 && hi > lo).then_some((lo, hi))
}

/// The extent along the vertical of the hole an upright axis at `u` runs through, read off the outline: the
/// nearest pair of vertical walls at equal distances either side of it.
fn wall_span(lines: &[(Vec2, Vec2, bool)], u: f64) -> Option<(f64, f64)> {
    let mut offsets: Vec<f64> =
        lines.iter().filter(|(a, b, _)| (a.x - b.x).abs() <= 1e-6 + 1e-3 * (a.y - b.y).abs() && a.x < u - 0.05).map(|(a, _, _)| u - a.x).collect();
    offsets.sort_by(|p, q| p.total_cmp(q));
    offsets.dedup_by(|p, q| (*p - *q).abs() < 1e-4);
    offsets.into_iter().take(200).find_map(|r| vertical_span(lines, u, r))
}

/// A centre line through an axis, a little longer than the hole at both ends.
fn axis_line(h1: Vec2, h2: Vec2, v1: Vec2, v2: Vec2, horizontal: bool, to_sheet: &dyn Fn(Vec2) -> Vec2, entities: &mut Vec<DxfEntity>) {
    let (a, b) = if horizontal { (to_sheet(h1), to_sheet(h2)) } else { (to_sheet(v1), to_sheet(v2)) };
    let (a, b) =
        if horizontal { (Vec2::new(a.x - 3.0, a.y), Vec2::new(b.x + 3.0, b.y)) } else { (Vec2::new(a.x, a.y - 3.0), Vec2::new(b.x, b.y + 3.0)) };
    line("CENTER", a, b, entities);
}

/// The middle of the visible bodies along a world axis.
fn middle(scene: &meshes::Scene, axis: usize) -> f64 {
    let mut b = solidcraft_geom::Aabb3::EMPTY;
    for placed in &scene.placements {
        if let Some(mesh) = scene.meshes.get(placed.mesh) {
            b = b.union(&meshes::transformed_bounds(mesh, &placed.transform));
        }
    }
    if b.is_empty() {
        return 0.0;
    }
    let (lo, hi) = ([b.min.x, b.min.y, b.min.z], [b.max.x, b.max.y, b.max.z]);
    (lo.get(axis).copied().unwrap_or(0.0) + hi.get(axis).copied().unwrap_or(0.0)) / 2.0
}

/// Where the plane `axis = at` cuts the bodies, projected with `view`: loose segments.
fn cut_outline(scene: &meshes::Scene, angles: (f64, f64), axis: usize, at: f64) -> Vec<(Vec2, Vec2)> {
    let normal = match axis {
        0 => Vec3::new(1.0, 0.0, 0.0),
        1 => Vec3::new(0.0, 1.0, 0.0),
        _ => Vec3::new(0.0, 0.0, 1.0),
    };
    cut_plane(scene, angles, normal, at)
}

/// Where the plane `normal · p = offset` cuts the bodies, projected with `view`: loose segments.
fn cut_plane(scene: &meshes::Scene, (yaw, pitch): (f64, f64), normal: Vec3, offset: f64) -> Vec<(Vec2, Vec2)> {
    let cam = Camera { target: Vec3::ZERO, yaw, pitch, roll: 0.0, fov: 0.0, distance: 1.0e6, ..Camera::default() };
    let (right, up, _) = cam.basis();
    let along = |v: Vec3| v.dot(normal);
    // Nudged by a hair so no mesh vertex lies exactly on the plane (hole centres, seams): that keeps every crossing clean.
    let at = offset + 1.37e-4;
    let mut out = Vec::new();
    for placed in &scene.placements {
        let Some(mesh) = scene.meshes.get(placed.mesh) else { continue };
        for t in &mesh.triangles {
            if out.len() > 400_000 {
                return out;
            }
            let Some(tri) = mesh.tri(t) else { continue };
            let p = tri.map(|v| solidcraft_doc::apply_point(&placed.transform, v));
            let d = p.map(|v| along(v) - at);
            let mut hits: Vec<Vec3> = Vec::with_capacity(2);
            for (i, j) in [(0, 1), (1, 2), (2, 0)] {
                if (d[i] > 0.0) != (d[j] > 0.0) {
                    let k = d[i] / (d[i] - d[j]);
                    hits.push(p[i] + (p[j] - p[i]) * k);
                }
            }
            if let [a, b] = hits[..]
                && (a - b).len() > 1e-9
            {
                out.push((Vec2::new(a.dot(right), a.dot(up)), Vec2::new(b.dot(right), b.dot(up))));
            }
        }
    }
    out
}

/// A stepped cut: the plane `normal` through each piece of the path that runs along the section's width, clipped to that
/// piece's stretch and laid side by side. Also the closing edges where one piece meets the next (for the hatch only).
/// The pieces of a stepped path that run along the section's width: (from, to along the view's right, plane offset).
fn stepped_pieces(pts: &[Vec3], normal: Vec3, angles: (f64, f64)) -> Vec<(f64, f64, f64)> {
    let cam = Camera { target: Vec3::ZERO, yaw: angles.0, pitch: angles.1, roll: 0.0, fov: 0.0, distance: 1.0e6, ..Camera::default() };
    let (right, _, _) = cam.basis();
    let mut ranges: Vec<(f64, f64, f64)> = Vec::new();
    for w in pts.windows(2) {
        let (Some(a), Some(b)) = (w.first(), w.get(1)) else { continue };
        let Some(dn) = (*b - *a).normalized() else { continue };
        if dn.dot(right).abs() < 0.99 {
            continue;
        }
        let (ta, tb) = (a.dot(right), b.dot(right));
        ranges.push((ta.min(tb), ta.max(tb), normal.dot(*a)));
    }
    ranges
}

/// The parts of the segments lying between the vertical lines `x = lo` and `x = hi`.
fn clip_x(segs: &[(Vec2, Vec2)], lo: f64, hi: f64) -> Vec<(Vec2, Vec2)> {
    let mut out = Vec::new();
    for (a, b) in segs {
        let dx = b.x - a.x;
        let (t0, t1) = if dx.abs() < 1e-12 {
            if a.x >= lo && a.x <= hi { (0.0, 1.0) } else { continue }
        } else {
            let (mut ta, mut tb) = ((lo - a.x) / dx, (hi - a.x) / dx);
            if ta > tb {
                std::mem::swap(&mut ta, &mut tb);
            }
            (ta.max(0.0), tb.min(1.0))
        };
        if t0 >= t1 {
            continue;
        }
        let at = |t: f64| Vec2::new(a.x + dx * t, a.y + (b.y - a.y) * t);
        out.push((at(t0), at(t1)));
    }
    out
}

fn stepped_cut(scene: &meshes::Scene, pts: &[Vec3], normal: Vec3, angles: (f64, f64)) -> (Vec<(Vec2, Vec2)>, Vec<(Vec2, Vec2)>) {
    let ranges = stepped_pieces(pts, normal, angles);
    let (mut cut, mut closing) = (Vec::new(), Vec::new());
    for (lo, hi, offset) in ranges.into_iter().take(12) {
        let segs = cut_plane(scene, angles, normal, offset);
        cut.extend(clip_x(&segs, lo, hi));
        for x in [lo, hi] {
            let xs = x + 1.3e-5;
            let mut ys: Vec<f64> = segs
                .iter()
                .filter(|(a, b)| (a.x > xs) != (b.x > xs))
                .map(|(a, b)| a.y + (xs - a.x) / (b.x - a.x) * (b.y - a.y))
                .filter(|y| y.is_finite())
                .collect();
            ys.sort_by(|p, q| p.partial_cmp(q).unwrap_or(std::cmp::Ordering::Equal));
            for pair in ys.chunks_exact(2) {
                if let [y0, y1] = pair {
                    closing.push((Vec2::new(x, *y0), Vec2::new(x, *y1)));
                }
            }
        }
    }
    (cut, closing)
}

/// Edges of the bodies that lie behind the cutting plane (on the far side from the viewer), projected like the cut
/// and left out where the cut material covers them: what a section view shows beyond its hatched faces.
fn behind_edges(scene: &meshes::Scene, (yaw, pitch): (f64, f64), normal: Vec3, offset: f64, cut: &[(Vec2, Vec2)]) -> Vec<(Vec2, Vec2)> {
    let cam = Camera { target: Vec3::ZERO, yaw, pitch, roll: 0.0, fov: 0.0, distance: 1.0e6, ..Camera::default() };
    let (right, up, back) = cam.basis();
    // The viewer sits on the `back` side of the plane; the far side is where `back` reads less than at the plane.
    let at_plane = back.dot(normal * offset);
    let inside = |q: Vec2| -> bool {
        let mut odd = false;
        for (a, b) in cut {
            if (a.y > q.y) != (b.y > q.y) {
                let x = a.x + (q.y - a.y) / (b.y - a.y) * (b.x - a.x);
                if x > q.x {
                    odd = !odd;
                }
            }
        }
        odd
    };
    let mut out = Vec::new();
    for placed in &scene.placements {
        let Some(mesh) = scene.meshes.get(placed.mesh) else { continue };
        for (i, edge) in mesh.edges.iter().enumerate() {
            // Seams of one smooth surface (a bore split in two, a cylinder's seam line) and tangent joins are
            // not edges of the part: `visibility` was taken from the mesh before its seam flags were dropped.
            if !placed.visibility.get(i).copied().unwrap_or(true) {
                continue;
            }
            for w in edge.windows(2) {
                if out.len() > 100_000 {
                    return out;
                }
                let (Some(a), Some(b)) = (w.first(), w.get(1)) else { continue };
                let a = solidcraft_doc::apply_point(&placed.transform, *a);
                let b = solidcraft_doc::apply_point(&placed.transform, *b);
                let (da, db) = (back.dot(a) - at_plane, back.dot(b) - at_plane);
                if da > 1e-6 && db > 1e-6 {
                    continue;
                }
                // Keep the part on the far side.
                let (a, b) = match (da > 1e-6, db > 1e-6) {
                    (true, false) => (a + (b - a) * ((da - 1e-6) / (da - db)), b),
                    (false, true) => (a, a + (b - a) * ((-da + 1e-6) / (db - da))),
                    _ => (a, b),
                };
                if !(a.is_finite() && b.is_finite()) {
                    continue;
                }
                let (pa, pb) = (Vec2::new(a.dot(right), a.dot(up)), Vec2::new(b.dot(right), b.dot(up)));
                if (pa.x - pb.x).hypot(pa.y - pb.y) < 1e-6 || inside(Vec2::new((pa.x + pb.x) / 2.0, (pa.y + pb.y) / 2.0 + 1e-4)) {
                    continue;
                }
                out.push((pa, pb));
            }
        }
    }
    // A line that spans the section from one smooth stretch of the outline to another (a circular edge where two
    // bore faces of one radius meet, seen edge-on across the hole) is no edge of the part: where the outline runs
    // straight through both of its ends, nothing changes there and the line is left out. A step or corner keeps it.
    if out.len().saturating_mul(cut.len()) <= 40_000_000 {
        let tol = 0.02;
        let smooth = |p: Vec2, along: Vec2| -> bool {
            // A wall the line crosses: an outline running along the line itself (the bottom of the part under a
            // rim circle seen edge-on) is not one, and the line stays.
            let across_wall = |d: Vec2| (d.x * along.y - d.y * along.x).abs() > 0.2 * d.len() * along.len().max(1e-12);
            let mut dirs: Vec<Vec2> = Vec::new();
            for (a, b) in cut {
                let (da, db) = (a.dist(p), b.dist(p));
                if da <= tol && db > tol {
                    dirs.push(Vec2::new(b.x - a.x, b.y - a.y));
                } else if db <= tol && da > tol {
                    dirs.push(Vec2::new(a.x - b.x, a.y - b.y));
                } else if da > tol && db > tol {
                    // Through the inside of a longer segment.
                    let (d, l2) = (Vec2::new(b.x - a.x, b.y - a.y), (b.x - a.x).powi(2) + (b.y - a.y).powi(2));
                    if l2 > 1e-12 {
                        let t = ((p.x - a.x) * d.x + (p.y - a.y) * d.y) / l2;
                        let q = Vec2::new(a.x + d.x * t, a.y + d.y * t);
                        if t > 0.0 && t < 1.0 && q.dist(p) <= tol {
                            return across_wall(d);
                        }
                    }
                }
            }
            // Every outline piece leaving the point runs along one line, with pieces going both ways (a wall
            // split into several pieces at the point still counts as one straight wall).
            match dirs.first() {
                Some(d1) if d1.len() > 1e-9 && dirs.len() <= 8 => {
                    let l1 = d1.len();
                    let (mut fwd, mut back) = (false, false);
                    for d2 in &dirs {
                        let l2 = d2.len();
                        if !(l2 > 1e-9) || (d1.x * d2.y - d1.y * d2.x).abs() > 1e-3 * l1 * l2 {
                            return false;
                        }
                        if d1.x * d2.x + d1.y * d2.y > 0.0 {
                            fwd = true;
                        } else {
                            back = true;
                        }
                    }
                    fwd && back && across_wall(*d1)
                }
                _ => false,
            }
        };
        // The end of a seam drawn from a circle's polyline sits near the wall, not exactly on it: look at the
        // nearest point of the outline within a little over half a millimetre.
        let smooth_near = |p: Vec2, along: Vec2| -> bool {
            let mut best: Option<(f64, Vec2)> = None;
            for (a, b) in cut {
                let (d, l2) = (Vec2::new(b.x - a.x, b.y - a.y), (b.x - a.x).powi(2) + (b.y - a.y).powi(2));
                let t = if l2 > 1e-12 { (((p.x - a.x) * d.x + (p.y - a.y) * d.y) / l2).clamp(0.0, 1.0) } else { 0.0 };
                let q = Vec2::new(a.x + d.x * t, a.y + d.y * t);
                let dist = q.dist(p);
                if dist <= 0.6 && best.is_none_or(|(bd, _)| dist < bd) {
                    best = Some((dist, q));
                }
            }
            best.is_some_and(|(_, q)| smooth(q, along))
        };
        out.retain(|(a, b)| {
            let along = Vec2::new(b.x - a.x, b.y - a.y);
            !(smooth_near(*a, along) && smooth_near(*b, along))
        });
        // A level piece lying in the hole of the section (between two walls) at a height where both walls run
        // straight through is either a seam across the bore or something hidden behind the far wall of the bore:
        // either way nothing is seen there. A corner (a rim of the bore) keeps its line.
        let in_void_between_straight_walls = |a: Vec2, b: Vec2| -> bool {
            if (a.y - b.y).abs() > 1e-6 {
                return false;
            }
            let (c, m) = (a.y, (a.x + b.x) / 2.0);
            let yy = c + 1e-4;
            let mut xs: Vec<f64> = cut
                .iter()
                .filter(|(p, q)| (p.y > yy) != (q.y > yy))
                .map(|(p, q)| p.x + (yy - p.y) / (q.y - p.y) * (q.x - p.x))
                .filter(|x| x.is_finite())
                .collect();
            xs.sort_by(|p, q| p.total_cmp(q));
            xs.windows(2).enumerate().any(|(k, w)| match (w.first(), w.get(1)) {
                (Some(&xl), Some(&xr)) => {
                    k % 2 == 1 && xl < m && m < xr && smooth(Vec2::new(xl, c), Vec2::new(1.0, 0.0)) && smooth(Vec2::new(xr, c), Vec2::new(1.0, 0.0))
                }
                _ => false,
            })
        };
        out.retain(|(a, b)| !in_void_between_straight_walls(*a, *b));
        // A circular seam seen edge-on arrives as many short pieces end to end: where such a run, taken whole,
        // starts and ends on the smooth outline (a bore wall either side), all of it is left out.
        for horizontal in [true, false] {
            let along = |q: Vec2| if horizontal { q.x } else { q.y };
            let across = |q: Vec2| if horizontal { q.y } else { q.x };
            let level = |a: Vec2, b: Vec2| (across(a) - across(b)).abs() < 1e-6;
            let mut levels: Vec<f64> = out.iter().filter(|(a, b)| level(*a, *b)).map(|(a, _)| (across(*a) * 1e4).round() / 1e4).collect();
            levels.sort_by(|p, q| p.total_cmp(q));
            levels.dedup();
            for c in levels.into_iter().take(400) {
                let on = |a: Vec2, b: Vec2| level(a, b) && (across(a) - c).abs() < 2e-4;
                let mut ends: Vec<Vec2> = out.iter().filter(|(a, b)| on(*a, *b)).flat_map(|(a, b)| [*a, *b]).collect();
                if ends.len() < 4 {
                    continue;
                }
                ends.sort_by(|p, q| along(*p).total_cmp(&along(*q)));
                if let (Some(lo), Some(hi)) = (ends.first(), ends.last())
                    && smooth_near(*lo, if horizontal { Vec2::new(1.0, 0.0) } else { Vec2::new(0.0, 1.0) })
                    && smooth_near(*hi, if horizontal { Vec2::new(1.0, 0.0) } else { Vec2::new(0.0, 1.0) })
                {
                    out.retain(|(a, b)| !on(*a, *b));
                }
            }
        }
    }
    out
}

/// 45° section lines inside the closed outline given as loose segments (even-odd rule).
fn hatch(segments: &[(Vec2, Vec2)], spacing: f64, entities: &mut Vec<DxfEntity>) {
    let (mut lo, mut hi) = (f64::MAX, f64::MIN);
    for (a, b) in segments {
        for q in [a, b] {
            lo = lo.min(q.x + q.y);
            hi = hi.max(q.x + q.y);
        }
    }
    if !(lo < hi) || spacing <= 0.0 {
        return;
    }
    let mut made = 0usize;
    let mut c = lo + spacing / 2.0 + 1.9e-4;
    while c < hi && made < 3000 {
        let mut hits: Vec<(f64, Vec2)> = Vec::new();
        for (a, b) in segments {
            let (fa, fb) = (a.x + a.y - c, b.x + b.y - c);
            if (fa < 0.0) != (fb < 0.0) {
                let k = fa / (fa - fb);
                let q = Vec2::new(a.x + (b.x - a.x) * k, a.y + (b.y - a.y) * k);
                hits.push((q.x - q.y, q));
            }
        }
        hits.sort_by(|x, y| x.0.partial_cmp(&y.0).unwrap_or(std::cmp::Ordering::Equal));
        for pair in hits.chunks_exact(2) {
            if let [a, b] = pair {
                line("DIM", a.1, b.1, entities);
                made += 1;
            }
        }
        c += spacing;
    }
}

pub(super) struct Built {
    sheet: (f64, f64),
    layers: Vec<DxfLayer>,
    entities: Vec<DxfEntity>,
    pub(super) summary: Value,
    path: Option<String>,
}

pub(super) fn build(s: &mut Session, p: &Value) -> Result<Built> {
    let (sheet_w, sheet_h) = match custom_size(p)? {
        Some(size) => size,
        None => {
            let (pw, ph) = paper(str_(p, "paper").unwrap_or("A3")).ok_or_else(|| bad(CMD, "paper must be A0, A1, A2, A3 or A4"))?;
            match str_(p, "orientation").unwrap_or("landscape") {
                "landscape" => (pw, ph),
                "portrait" => (ph, pw),
                _ => return Err(bad(CMD, "orientation must be landscape or portrait")),
            }
        }
    };
    let first_angle = match str_(p, "projection").unwrap_or("first") {
        "first" => true,
        "third" => false,
        _ => return Err(bad(CMD, "projection must be first or third")),
    };
    let dashed = match p.get("hidden") {
        None => true,
        Some(Value::String(v)) if v == "omit" => false,
        Some(Value::String(v)) if v == "dashed" => true,
        _ => return Err(bad(CMD, "hidden must be omit or dashed")),
    };
    let dimensions = p.get("dimensions").and_then(Value::as_bool).unwrap_or(true);
    let names: Vec<String> = match p.get("views") {
        None => vec!["front".into(), "top".into(), "right".into()],
        Some(Value::Array(a)) => a.iter().take(8).filter_map(|v| v.as_str().map(str::to_string)).collect(),
        _ => return Err(bad(CMD, "views must be a list of view names")),
    };
    let mut views: Vec<StandardView> = Vec::new();
    for n in &names {
        let v = StandardView::parse(n).ok_or_else(|| bad(CMD, format!("unknown view `{n}`")))?;
        if !views.contains(&v) {
            views.push(v);
        }
    }
    if views.is_empty() || views.len() > 7 {
        return Err(bad(CMD, "give 1…7 different views"));
    }
    let wanted_scale = match p.get("scale") {
        None => None,
        Some(v) => Some(v.as_f64().filter(|k| k.is_finite() && (1e-4..=1e3).contains(k)).ok_or_else(|| bad(CMD, "scale must be 0.0001…1000"))?),
    };
    let title = str_(p, "title").unwrap_or("").chars().take(80).collect::<String>();
    let path = match p.get("path") {
        None => None,
        Some(_) => Some(str_(p, "path").filter(|v| !v.trim().is_empty() && v.len() < 4096).ok_or_else(|| bad(CMD, "invalid path"))?),
    };
    if let Some(path) = path {
        solidcraft_io::vfs::check(path).map_err(|e| crate::EngineError::Other(e.to_string()))?;
    }
    if !sketch::exportable(s) {
        return Err(bad(CMD, "no visible bodies or sketches to export"));
    }
    // Coarser than the single-view export: a sheet holds several views, and in the browser every
    // one is computed on the page's own thread.
    let tolerance = match p.get("tolerance") {
        None => 0.15,
        Some(v) => v.as_f64().filter(|t| (0.001..=2.0).contains(t)).ok_or_else(|| bad(CMD, "tolerance must be 0.001..2 mm"))?,
    };
    // A frozen sheet (re-laid-out after a move, not updated) keeps the model it was last computed from.
    let frozen = p.get("freeze").and_then(Value::as_bool).unwrap_or(false);
    let key = match frozen.then(|| CACHE.with(|c| c.borrow().key)).flatten() {
        Some(kept) => kept,
        None => cache_key(s, tolerance),
    };
    let (scene, parts) = scene_and_parts(s, tolerance, key)?;

    if let Some(list) = p.get("placements").and_then(Value::as_array) {
        let wanted = list.iter().take(12).find_map(|it| it.get("exploded").filter(|v| !v.is_null() && **v != Value::Bool(false)));
        let alt = match wanted {
            Some(which) => Some(exploded_scene(s, which, tolerance)?),
            None => None,
        };
        EXPLODED.with(|e| *e.borrow_mut() = alt);
        ROUND_AXES.with(|r| *r.borrow_mut() = Some(round_axes(s)));
        let built = manual(p, &scene, &parts, key, list, (sheet_w, sheet_h), first_angle, title, path.map(str::to_string));
        EXPLODED.with(|e| *e.borrow_mut() = None);
        ROUND_AXES.with(|r| *r.borrow_mut() = None);
        return built;
    }

    // Project each view with its own orthographic camera (each is kept until the model changes,
    // so a view computed once, e.g. by `warm`, costs nothing the next time).
    let mut placed: Vec<Placed> = Vec::new();
    for view in &views {
        let all = view_lines(&scene, &parts, *view, None, key)?;
        if all.lo.x > all.hi.x {
            continue; // nothing visible from this side
        }
        let lines: Vec<(Vec2, Vec2, bool)> = all.lines.iter().copied().filter(|l| !l.2 || dashed).collect();
        placed.push(Placed { view: *view, lines, lo: all.lo, hi: all.hi });
    }
    if placed.is_empty() {
        return Err(bad(CMD, "nothing to draw in these views"));
    }

    // The grid: each column as wide, each row as tall, as its largest view.
    let gap_model = {
        let big = placed.iter().map(|v| (v.hi.x - v.lo.x).max(v.hi.y - v.lo.y)).fold(1.0_f64, f64::max);
        big * 0.18
    };
    let cells: Vec<(i32, i32)> = placed.iter().map(|v| cell(v.view, first_angle)).collect();
    let (cmin, cmax) = (cells.iter().map(|c| c.0).min().unwrap_or(0), cells.iter().map(|c| c.0).max().unwrap_or(0));
    let (rmin, rmax) = (cells.iter().map(|c| c.1).min().unwrap_or(0), cells.iter().map(|c| c.1).max().unwrap_or(0));
    let col_w = |c: i32| placed.iter().zip(&cells).filter(|(_, k)| k.0 == c).map(|(v, _)| v.hi.x - v.lo.x).fold(0.0_f64, f64::max);
    let row_h = |r: i32| placed.iter().zip(&cells).filter(|(_, k)| k.1 == r).map(|(v, _)| v.hi.y - v.lo.y).fold(0.0_f64, f64::max);
    let total_w: f64 = (cmin..=cmax).map(col_w).sum::<f64>() + gap_model * f64::from(cmax - cmin);
    let total_h: f64 = (rmin..=rmax).map(row_h).sum::<f64>() + gap_model * f64::from(rmax - rmin);

    // Room for the dimensions (about 22 mm each side) inside the border and above the title block.
    let avail_w = sheet_w - 2.0 * MARGIN - 44.0;
    let avail_h = sheet_h - 2.0 * MARGIN - TITLE_H - 44.0;
    if avail_w <= 10.0 || avail_h <= 10.0 || total_w <= 0.0 || total_h <= 0.0 {
        return Err(bad(CMD, "the views do not fit this paper"));
    }
    let fit = (avail_w / total_w).min(avail_h / total_h);
    let scale = match wanted_scale {
        Some(k) => k,
        None => SCALES.iter().copied().find(|k| *k <= fit).ok_or_else(|| bad(CMD, "the model is too large for this paper"))?,
    };
    if total_w * scale > avail_w + 1e-6 || total_h * scale > avail_h + 1e-6 {
        return Err(bad(CMD, format!("scale {} does not fit on this paper; use {} or smaller", ratio_label(scale), ratio_label(fit))));
    }

    // Column and row origins (model units, from the left / bottom of the arrangement).
    let mut col_x = std::collections::BTreeMap::new();
    let mut x = 0.0;
    for c in cmin..=cmax {
        col_x.insert(c, x);
        x += col_w(c) + gap_model;
    }
    let mut row_y = std::collections::BTreeMap::new();
    let mut y = 0.0;
    for r in rmin..=rmax {
        row_y.insert(r, y);
        y += row_h(r) + gap_model;
    }
    // Centre the arrangement in the free area of the sheet.
    let free_lo = Vec2::new(MARGIN + 22.0, MARGIN + TITLE_H + 22.0);
    let origin = Vec2::new(free_lo.x + (avail_w - total_w * scale) / 2.0, free_lo.y + (avail_h - total_h * scale) / 2.0);

    let mut entities: Vec<DxfEntity> = Vec::new();
    for (v, c) in placed.iter().zip(&cells) {
        let (w, h) = (v.hi.x - v.lo.x, v.hi.y - v.lo.y);
        // The view sits centred in its cell.
        let cx = col_x.get(&c.0).copied().unwrap_or(0.0) + (col_w(c.0) - w) / 2.0;
        let cy = row_y.get(&c.1).copied().unwrap_or(0.0) + (row_h(c.1) - h) / 2.0;
        let to_sheet = |q: Vec2| Vec2::new(origin.x + (cx + (q.x - v.lo.x)) * scale, origin.y + (cy + (q.y - v.lo.y)) * scale);
        for (a, b, hidden) in &v.lines {
            line(if *hidden { "HIDDEN" } else { "VISIBLE" }, to_sheet(*a), to_sheet(*b), &mut entities);
        }
        if dimensions && v.view != StandardView::Iso {
            let (lo, hi) = (to_sheet(v.lo), to_sheet(v.hi));
            let off = 10.0;
            // Width: below the view.
            let y = lo.y - off;
            line("DIM", Vec2::new(lo.x, lo.y - 2.0), Vec2::new(lo.x, y - 2.0), &mut entities);
            line("DIM", Vec2::new(hi.x, lo.y - 2.0), Vec2::new(hi.x, y - 2.0), &mut entities);
            line("DIM", Vec2::new(lo.x, y), Vec2::new(hi.x, y), &mut entities);
            text("DIM", Vec2::new((lo.x + hi.x) / 2.0, y + 1.2), TEXT_H, trim_mm(w), &mut entities);
            // Height: left of the view.
            let x = lo.x - off;
            line("DIM", Vec2::new(lo.x - 2.0, lo.y), Vec2::new(x - 2.0, lo.y), &mut entities);
            line("DIM", Vec2::new(lo.x - 2.0, hi.y), Vec2::new(x - 2.0, hi.y), &mut entities);
            line("DIM", Vec2::new(x, lo.y), Vec2::new(x, hi.y), &mut entities);
            entities.push(DxfEntity {
                layer: "DIM".into(),
                shape: DxfShape::Text { at: Vec2::new(x - 1.2, (lo.y + hi.y) / 2.0), height: TEXT_H, angle_deg: 90.0, text: trim_mm(h) },
            });
        }
        text(
            "TEXT",
            Vec2::new(origin.x + (cx + w / 2.0) * scale, origin.y + cy * scale - 18.0),
            TEXT_H,
            format!("{}", view_name(v.view)),
            &mut entities,
        );
    }
    let mut entities = projection::connect(entities);

    finish(
        p,
        (sheet_w, sheet_h),
        entities,
        title,
        ratio_label(scale),
        first_angle,
        dashed,
        false,
        placed.iter().map(|v| view_name(v.view).to_string()).collect(),
        path.map(str::to_string),
        Vec::new(),
    )
}

#[allow(clippy::too_many_arguments)]
fn finish(
    p: &Value,
    sheet: (f64, f64),
    mut entities: Vec<DxfEntity>,
    title: String,
    scale_text: String,
    first_angle: bool,
    dashed: bool,
    centre: bool,
    names: Vec<String>,
    path: Option<String>,
    boxes: Vec<Value>,
) -> Result<Built> {
    let (sheet_w, sheet_h) = sheet;
    let th = text_height(p);
    // Border and title block.
    let margin = p.get("margin").and_then(Value::as_f64).filter(|v| v.is_finite() && (2.0..=40.0).contains(v)).unwrap_or(MARGIN);
    let on = |k: &str| p.get(k).and_then(Value::as_bool).unwrap_or(true);
    // A company frame from a DXF file takes the place of the border and the title block.
    let company = frame::load(p).map_err(|e| bad(CMD, e))?;
    if on("frame_on") && company.is_none() {
        rect("SHEET", Vec2::new(margin, margin), Vec2::new(sheet_w - margin, sheet_h - margin), &mut entities);
    }
    // The title block: its height and the two column dividers can be changed; it can be left out.
    let bh = p.get("block_h").and_then(Value::as_f64).filter(|v| v.is_finite() && (18.0..=90.0).contains(v)).unwrap_or(TITLE_H);
    let c1 = p.get("col1").and_then(Value::as_f64).filter(|v| v.is_finite() && (0.15..=0.6).contains(v)).unwrap_or(0.4);
    let c2 = p.get("col2").and_then(Value::as_f64).filter(|v| v.is_finite() && *v > c1 + 0.1 && *v <= 0.9).unwrap_or(0.7);
    let wanted = p.get("block_w").and_then(Value::as_f64).filter(|v| v.is_finite() && *v >= 60.0).unwrap_or(190.0);
    // The Detail title block is sized from the paper: about 45 % of its width.
    let template = p.get("block_template").and_then(Value::as_str) == Some("detail");
    // "free": the Detail block was turned into free lines and texts; none of the fixed frame is drawn.
    let free_block = p.get("block_template").and_then(Value::as_str) == Some("free");
    let block_w =
        if template { (0.45 * sheet_w).clamp(130.0, (sheet_w - 2.0 * margin).max(60.0)) } else { wanted.min(sheet_w - 2.0 * margin).max(10.0) };
    let (bx0, by0) = (sheet_w - margin - block_w, margin);
    // Dividers (fractions of the width) and the number of body rows under the title row.
    let mut divs: Vec<f64> = match p.get("cols").and_then(Value::as_array) {
        Some(a) => a.iter().filter_map(Value::as_f64).filter(|v| v.is_finite() && (0.05..=0.95).contains(v)).take(5).collect(),
        None => vec![c1, c2],
    };
    divs.sort_by(f64::total_cmp);
    let nrows = p.get("body_rows").and_then(Value::as_u64).filter(|n| (1..=5).contains(n)).unwrap_or(2) as usize;
    let row = bh / (nrows as f64 + 1.0);
    let right = sheet_w - margin;
    let block_on = on("block_on") && company.is_none();
    let mut block_entities: Vec<DxfEntity> = Vec::new();
    {
        let entities = &mut block_entities;
        if template {
            let k = block_w / detail::WIDTH;
            for l in detail::LINES {
                line("SHEET", Vec2::new(bx0 + l[0] * k, by0 + l[1] * k), Vec2::new(bx0 + l[2] * k, by0 + l[3] * k), entities);
            }
        } else if !free_block {
            rect("SHEET", Vec2::new(bx0, by0), Vec2::new(right, by0 + bh), entities);
            for j in 1..=nrows {
                line("SHEET", Vec2::new(bx0, by0 + row * j as f64), Vec2::new(right, by0 + row * j as f64), entities);
            }
            for f in &divs {
                line("SHEET", Vec2::new(bx0 + block_w * f, by0), Vec2::new(bx0 + block_w * f, by0 + row * nrows as f64), entities);
            }
        }
        // Lines the user drew freely: from (u1, v1) to (u2, v2) mm from the block's lower left corner.
        if let Some(list) = p.get("free_lines").and_then(Value::as_array) {
            for l in list.iter().take(600) {
                let n: Vec<f64> = l.as_array().map(|a| a.iter().filter_map(Value::as_f64).collect()).unwrap_or_default();
                if let [u1, v1, u2, v2] = n[..]
                    && [u1, v1, u2, v2].iter().all(|v| v.is_finite() && v.abs() < 1e5)
                {
                    line("SHEET", Vec2::new(bx0 + u1, by0 + v1), Vec2::new(bx0 + u2, by0 + v2), entities);
                }
            }
        }
    }
    if block_on {
        entities.append(&mut block_entities);
    }
    let field = |key: &str| -> String { p.get("block").and_then(|b| b.get(key)).and_then(Value::as_str).unwrap_or("").chars().take(60).collect() };
    let cap = |label: &str, value: String| if value.is_empty() { String::new() } else { format!("{label} {value}") };
    // Cells the user typed over: title, company, number, date, scale, drawn by, paper.
    let cells = p.get("block_cells").and_then(Value::as_array);
    // A cell may start with `{dx;dy;k}`: the text moved by dx, dy mm and scaled by k.
    let cell = |i: usize, default: String| -> (String, f64, f64, f64, u8) {
        let raw: String = cells.and_then(|c| c.get(i)).and_then(Value::as_str).unwrap_or("").chars().take(100).collect();
        let (style, body) = match raw.strip_prefix('{').and_then(|r| r.split_once('}')) {
            Some((st, rest)) => (st.to_string(), rest.to_string()),
            None => (String::new(), raw.clone()),
        };
        let n: Vec<f64> = style.split(';').filter_map(|v| v.trim().parse::<f64>().ok()).filter(|v| v.is_finite()).collect();
        let dx = n.first().copied().unwrap_or(0.0).clamp(-300.0, 300.0);
        let dy = n.get(1).copied().unwrap_or(0.0).clamp(-300.0, 300.0);
        let k = n.get(2).copied().unwrap_or(1.0).clamp(0.2, 8.0);
        let font = n.get(3).copied().filter(|f| (0.0..=4.0).contains(f)).map_or(0, |f| f as u8);
        let body = body.trim();
        (
            if body == "\u{200b}" {
                String::new()
            } else if body.is_empty() {
                default
            } else {
                body.chars().take(80).collect()
            },
            dx,
            dy,
            k,
            font,
        )
    };
    let put = |x: f64, y: f64, h: f64, (t, dx, dy, k, font): (String, f64, f64, f64, u8), entities: &mut Vec<DxfEntity>| {
        // The font travels as a marker in front of the text; the sheet reads it, the DXF drops it.
        if t.is_empty() {
            return;
        }
        let t = if font > 0 { format!("\u{1}{font}{t}") } else { t };
        text("TEXT", Vec2::new(x + dx, y + dy), h * k, t, entities);
    };
    let text_from = entities.len();
    put(
        bx0 + block_w / 2.0,
        by0 + nrows as f64 * row + row * 0.3,
        th * 1.4,
        cell(0, if title.is_empty() { "Untitled".into() } else { title }),
        &mut entities,
    );
    let ncols = divs.len() + 1;
    let number = cap(
        "No.",
        [field("number"), cap("Sh", field("sheet")), cap("Rev", field("revision"))]
            .iter()
            .filter(|x| !x.is_empty())
            .cloned()
            .collect::<Vec<_>>()
            .join("  "),
    );
    let paper_text = format!("{} {} - mm", paper_label(p, (sheet_w, sheet_h)), if first_angle { "1st angle" } else { "3rd angle" });
    for rr in 0..nrows {
        for col in 0..ncols {
            let idx = 1 + rr * ncols + col;
            let lo = if col == 0 { 0.0 } else { divs.get(col - 1).copied().unwrap_or(1.0) };
            let hi = divs.get(col).copied().unwrap_or(1.0);
            let default = match idx {
                1 => field("company"),
                2 => number.clone(),
                3 => cap("Date", field("date")),
                4 => cap("Scale", scale_text.clone()),
                5 => cap("By", field("author")),
                6 => paper_text.clone(),
                _ => String::new(),
            };
            let from_bottom = (nrows - 1 - rr) as f64;
            put(bx0 + block_w * (lo + hi) / 2.0, by0 + row * from_bottom + row * 0.3, th, cell(idx, default), &mut entities);
        }
    }
    if !block_on || template || free_block {
        entities.truncate(text_from);
    }
    if block_on && template {
        let k = block_w / detail::WIDTH;
        for (x, y, h, words, fill) in detail::TEXTS {
            let body = match *fill {
                1 => scale_text.clone(),
                2 => field("number"),
                3 => field("qty"),
                4 => field("sheet"),
                5 => str_(p, "title").unwrap_or("").chars().take(40).collect(),
                6 => field("material"),
                0 => (*words).to_string(),
                _ => String::new(),
            };
            put(bx0 + x * k, by0 + y * k, h * k, (body, 0.0, 0.0, 1.0, 0), &mut entities);
        }
        // Boxes whose words the user types: finishing, heat treatment and the company in the top left.
        for (x, y, key) in [(1139.7, 118.3, "finishing"), (772.1, 16.2, "heat"), (677.0, 224.8, "company")] {
            put(bx0 + x * k, by0 + y * k, 21.3 * k, (field(key), 0.0, 0.0, 1.0, 0), &mut entities);
        }
    }
    if let Some(fr) = &company {
        let fill = |key: &str| -> Option<String> {
            let given = p.get("frame_dxf").and_then(|f| f.get("fields")).and_then(|f| f.get(key)).and_then(Value::as_str);
            if let Some(g) = given {
                return Some(g.chars().take(80).collect());
            }
            let v = match key {
                "TITLE" => str_(p, "title").unwrap_or("").chars().take(60).collect(),
                "DWG" => field("number"),
                "MATL" => field("material"),
                "QTY" => field("qty"),
                "SCALE" => scale_text.clone(),
                "WEIGHT" => field("weight"),
                "DATE" => field("date"),
                other => field(&other.to_ascii_lowercase()),
            };
            Some(v)
        };
        entities.extend(frame::entities(fr, sheet, &fill));
    }
    // Texts the user put anywhere on the sheet: x, y, size factor, font, the words and the turn in degrees.
    if let Some(list) = p.get("free_texts").and_then(Value::as_array) {
        for t in list.iter().take(400) {
            let num = |k: &str| t.get(k).and_then(Value::as_f64).filter(|v| v.is_finite() && v.abs() < 1e5);
            let (Some(x), Some(y)) = (num("x"), num("y")) else { continue };
            let k = num("k").unwrap_or(1.0).clamp(0.2, 8.0);
            let font = t.get("font").and_then(Value::as_u64).filter(|f| *f <= 4).unwrap_or(0);
            let body: String = t.get("text").and_then(Value::as_str).unwrap_or("").chars().take(120).collect();
            if body.trim().is_empty() {
                continue;
            }
            let body = if font > 0 { format!("\u{1}{font}{body}") } else { body };
            let rot = num("rot").unwrap_or(0.0).rem_euclid(360.0);
            entities
                .push(DxfEntity { layer: "TEXT".into(), shape: DxfShape::Text { at: Vec2::new(x, y), height: th * k, angle_deg: rot, text: body } });
        }
    }
    // Symbols from the palette (surface finish, welding, tolerance frames, mechanical): x, y, size factor, turn in degrees, id and words.
    if let Some(list) = p.get("symbols").and_then(Value::as_array) {
        for t in list.iter().take(400) {
            let num = |k: &str| t.get(k).and_then(Value::as_f64).filter(|v| v.is_finite() && v.abs() < 1e5);
            let (Some(x), Some(y)) = (num("x"), num("y")) else { continue };
            let k = num("k").unwrap_or(1.0).clamp(0.2, 8.0);
            let rot = num("rot").unwrap_or(0.0);
            let id = t.get("id").and_then(Value::as_str).unwrap_or("");
            let words: String = t.get("text").and_then(Value::as_str).unwrap_or("").chars().take(60).collect();
            entities.extend(crate::cmd::drawing_symbols::entities(id, &words, Vec2::new(x, y), k, rot));
        }
    }
    // Centre lines the user erased: those touching one of the frames (x0, y0, x1, y1) go; a fifth
    // number of 1 means one exact line (its two ends) and nothing else.
    if let Some(cuts) = p.get("centre_cut").and_then(Value::as_array) {
        // The fifth number: 0 centre lines only, 1 one exact centre line, 2 every line and circle the frame touches.
        let frames: Vec<([f64; 4], u8)> = cuts
            .iter()
            .take(400)
            .filter_map(|c| {
                let n: Vec<f64> = c.as_array()?.iter().filter_map(Value::as_f64).collect();
                if n.len() >= 4 && n.iter().all(|v| v.is_finite() && v.abs() < 1e5) {
                    let kind = match n.get(4) {
                        Some(f) if *f > 1.5 => 2,
                        Some(f) if *f > 0.5 => 1,
                        _ => 0,
                    };
                    Some(([n[0], n[1], n[2], n[3]], kind))
                } else {
                    None
                }
            })
            .collect();
        entities.retain(|e| match (&e.shape, e.layer.as_str()) {
            (DxfShape::Line(a, b), "CENTER") => !frames.iter().any(|(r, kind)| {
                if *kind == 1 {
                    let near = |p: Vec2, x: f64, y: f64| (p.x - x).abs() < 0.05 && (p.y - y).abs() < 0.05;
                    (near(*a, r[0], r[1]) && near(*b, r[2], r[3])) || (near(*a, r[2], r[3]) && near(*b, r[0], r[1]))
                } else {
                    touches(*a, *b, *r)
                }
            }),
            (DxfShape::Line(a, b), "VISIBLE" | "HIDDEN") => !frames.iter().any(|(r, kind)| *kind == 2 && touches(*a, *b, *r)),
            (DxfShape::Circle { c, r: rad }, "VISIBLE" | "HIDDEN") => !frames.iter().any(|(r, kind)| {
                *kind == 2 && {
                    let (nx, ny) = (c.x.clamp(r[0], r[2]), c.y.clamp(r[1], r[3]));
                    let near = ((nx - c.x).powi(2) + (ny - c.y).powi(2)).sqrt();
                    let far = [(r[0], r[1]), (r[0], r[3]), (r[2], r[1]), (r[2], r[3])]
                        .iter()
                        .map(|(x, y)| ((x - c.x).powi(2) + (y - c.y).powi(2)).sqrt())
                        .fold(0.0_f64, f64::max);
                    near <= *rad && *rad <= far
                }
            }),
            _ => true,
        });
    }
    // Centre marks the user placed by hand: x, y and how far each arm reaches (mm on the sheet).
    let mut centre = centre;
    if let Some(list) = p.get("clines").and_then(Value::as_array) {
        for m in list.iter().take(400) {
            let n: Vec<f64> = m.as_array().map(|a| a.iter().filter_map(Value::as_f64).collect()).unwrap_or_default();
            if let [x1, y1, x2, y2] = n[..]
                && [x1, y1, x2, y2].iter().all(|v| v.is_finite() && v.abs() < 1e5)
            {
                line("CENTER", Vec2::new(x1, y1), Vec2::new(x2, y2), &mut entities);
                centre = true;
            }
        }
    }
    // Lines drawn by hand (the Line tool): visible lines on the sheet.
    if let Some(list) = p.get("vlines").and_then(Value::as_array) {
        for m in list.iter().take(400) {
            let n: Vec<f64> = m.as_array().map(|a| a.iter().filter_map(Value::as_f64).collect()).unwrap_or_default();
            if let [x1, y1, x2, y2] = n[..]
                && [x1, y1, x2, y2].iter().all(|v| v.is_finite() && v.abs() < 1e5)
            {
                line("VISIBLE", Vec2::new(x1, y1), Vec2::new(x2, y2), &mut entities);
            }
        }
    }
    // Circles and arcs drawn by hand: centre x, y, radius, from and to angle (degrees; 0 to 360 is a circle).
    if let Some(list) = p.get("vcurves").and_then(Value::as_array) {
        for m in list.iter().take(400) {
            let n: Vec<f64> = m.as_array().map(|a| a.iter().filter_map(Value::as_f64).collect()).unwrap_or_default();
            if let [x, y, r, a0, a1] = n[..]
                && [x, y, r, a0, a1].iter().all(|v| v.is_finite() && v.abs() < 1e5)
                && r > 0.05
            {
                let shape = if (a1 - a0).abs() >= 359.99 {
                    DxfShape::Circle { c: Vec2::new(x, y), r }
                } else {
                    DxfShape::Arc { c: Vec2::new(x, y), r, a0, a1 }
                };
                entities.push(DxfEntity { layer: "VISIBLE".into(), shape });
            }
        }
    }
    if let Some(list) = p.get("ccircles").and_then(Value::as_array) {
        for m in list.iter().take(200) {
            let n: Vec<f64> = m.as_array().map(|a| a.iter().filter_map(Value::as_f64).collect()).unwrap_or_default();
            if let [x, y, r] = n[..]
                && [x, y, r].iter().all(|v| v.is_finite() && v.abs() < 1e5)
                && r > 0.05
            {
                entities.push(DxfEntity { layer: "CENTER".into(), shape: DxfShape::Circle { c: Vec2::new(x, y), r } });
                centre = true;
            }
        }
    }
    if let Some(marks) = p.get("marks").and_then(Value::as_array) {
        for m in marks.iter().take(400) {
            let n: Vec<f64> = m.as_array().map(|a| a.iter().filter_map(Value::as_f64).collect()).unwrap_or_default();
            if let [x, y, r] = n[..]
                && [x, y, r].iter().all(|v| v.is_finite() && v.abs() < 1e5)
                && r > 0.1
            {
                line("CENTER", Vec2::new(x - r, y), Vec2::new(x + r, y), &mut entities);
                line("CENTER", Vec2::new(x, y - r), Vec2::new(x, y + r), &mut entities);
                centre = true;
            }
        }
    }
    // The parts list (BOM) over the title block: header at the bottom, items counted upward.
    if let Some(rows) = p.get("bom").and_then(Value::as_array).filter(|r| !r.is_empty()) {
        let edges = [0.0, 0.10, 0.56, 0.68, 1.0];
        // Row height (mm): `bom_row` 4…12 (default 7); a compact list writes its text smaller to fit.
        let rh = p.get("bom_row").and_then(Value::as_f64).filter(|h| (4.0..=12.0).contains(h)).unwrap_or(7.0);
        let th = th.min(rh * 0.5);
        let n = rows.len().min(40);
        let y0 = by0 + if block_on { bh } else { 0.0 };
        let top = y0 + rh * (n as f64 + 1.0);
        rect("SHEET", Vec2::new(bx0, y0), Vec2::new(right, top), &mut entities);
        for r in 1..=n {
            line("SHEET", Vec2::new(bx0, y0 + rh * r as f64), Vec2::new(right, y0 + rh * r as f64), &mut entities);
        }
        for e in &edges[1..4] {
            line("SHEET", Vec2::new(bx0 + block_w * e, y0), Vec2::new(bx0 + block_w * e, top), &mut entities);
        }
        let mut cell_text = |row: usize, col: usize, t: &str, entities: &mut Vec<DxfEntity>| {
            let (c0, c1) = (edges[col], edges[col + 1]);
            let room = ((c1 - c0) * block_w / (th * 0.62)).floor().max(1.0) as usize;
            let t: String = t.chars().take(room).collect();
            text("TEXT", Vec2::new(bx0 + block_w * (c0 + c1) / 2.0, y0 + rh * row as f64 + rh * 0.3), th, t, entities);
        };
        for (c, h) in ["ITEM", "DESCRIPTION", "QTY", "MATERIAL"].iter().enumerate() {
            cell_text(0, c, h, &mut entities);
        }
        for (i, row) in rows.iter().take(n).enumerate() {
            let cells = row.as_array();
            for c in 0..4 {
                let t = cells.and_then(|a| a.get(c)).and_then(Value::as_str).unwrap_or("");
                cell_text(i + 1, c, t, &mut entities);
            }
        }
    }
    // The notes (up to three lines split by `|`, 80 characters each), ending 3 mm short of the
    // title block, so a long line runs left into free paper and never into the block.
    let notes: String = p.get("block").and_then(|b| b.get("note")).and_then(Value::as_str).unwrap_or("").chars().take(300).collect();
    for (k, n) in notes.split('|').map(str::trim).filter(|n| !n.is_empty()).take(3).enumerate() {
        let n: String = n.chars().take(80).collect();
        let half = th * 0.3 * n.chars().count() as f64;
        text("TEXT", Vec2::new(bx0 - 3.0 - half, by0 + 4.0 + 5.0 * k as f64), th, n, &mut entities);
    }

    // Layer colours: AutoCAD colour numbers 1…255 (1 red, 2 yellow, 3 green, 4 cyan, 5 blue,
    // 6 magenta, 7 white/black, 8 dark grey), by layer name in lower case.
    let colour = |key: &str, default: i16| -> Result<i16> {
        match p.get("colors").and_then(|c| c.get(key)) {
            None => Ok(default),
            Some(v) => v.as_i64().filter(|n| (1..=255).contains(n)).map(|n| n as i16).ok_or_else(|| bad(CMD, format!("colors.{key} must be 1…255"))),
        }
    };
    let mut layers = vec![
        DxfLayer::new("VISIBLE", colour("visible", 7)?),
        DxfLayer::new("DIM", colour("dim", 3)?),
        DxfLayer::new("SHEET", colour("sheet", 7)?),
        DxfLayer::new("TEXT", colour("text", 7)?),
    ];
    if dashed {
        let linetype = if str_(p, "hidden_style") == Some("dashed") { DxfLinetype::Dashed } else { DxfLinetype::Hidden };
        layers.push(DxfLayer { linetype, ..DxfLayer::new("HIDDEN", colour("hidden", 8)?) });
    }
    if centre {
        layers.push(DxfLayer { linetype: DxfLinetype::Center, ..DxfLayer::new("CENTER", colour("center", 1)?) });
    }
    let summary = json!({"paper": paper_label(p, (sheet_w, sheet_h)), "scale": scale_text, "views": names, "units": "mm", "boxes": boxes});
    Ok(Built { sheet: (sheet_w, sheet_h), layers, entities, summary, path })
}

/// The Show lines switches (`layers_off`: visible, hidden, centre, dimensions, text) leave those
/// lines out of the exported file, as they leave them off the sheet on screen. The on-screen
/// preview keeps every entity so the lines can be switched back on.
fn apply_layers_off(p: &Value, entities: &mut Vec<DxfEntity>) {
    let off: Vec<bool> =
        p.get("layers_off").and_then(Value::as_array).map(|a| a.iter().take(5).map(|v| v.as_bool().unwrap_or(false)).collect()).unwrap_or_default();
    if !off.iter().any(|o| *o) {
        return;
    }
    let hidden = |i: usize| off.get(i).copied().unwrap_or(false);
    entities.retain(|e| match e.layer.as_str() {
        "VISIBLE" => !hidden(0),
        "HIDDEN" => !hidden(1),
        "CENTER" => !hidden(2),
        "DIM" => !hidden(3),
        "TEXT" => !hidden(4),
        _ => true,
    });
}

pub(super) fn export(s: &mut Session, p: &Value) -> Result<Value> {
    let mut b = build(s, p)?;
    apply_layers_off(p, &mut b.entities);
    let dxf = solidcraft_io::write_dxf_r12(&b.layers, &b.entities);
    let mut result = b.summary;
    let made = AUTO_DIMS.with(|a| std::mem::take(&mut *a.borrow_mut()));
    if !made.is_empty() {
        result["auto_dims"] = json!(made);
    }
    if let Some(path) = b.path {
        solidcraft_io::vfs::check(&path).map_err(|e| crate::EngineError::Other(e.to_string()))?;
        solidcraft_io::write_atomic(std::path::Path::new(&path), dxf.as_bytes(), false).map_err(|e| crate::EngineError::Other(e.to_string()))?;
        result["path"] = json!(path);
    } else {
        result["dxf"] = json!(dxf);
    }
    Ok(result)
}

pub(super) const PREVIEW: &str = "drawing.sheet";

pub(super) const PREVIEW_SPEC: CommandSpec = CommandSpec::new(PREVIEW, "Drawing Sheet", preview).noundo().params(
    "paper?: A0..A4, orientation?, projection?, views?, scale?, title?, hidden?, dimensions?, auto_dims?, tolerance? (as file.export_drawing_dxf, without path); warm?: scene|<view> computes and keeps one stage → width, height, summary, items, auto_dims (the dimensions auto_dims made)",
);

/// The sheet as plain JSON entities in millimetres, for the Drawing workspace to paint.
fn preview(s: &mut Session, p: &Value) -> Result<Value> {
    if p.get("warm").is_some() {
        return warm(s, p);
    }
    let b = build(s, p)?;
    let pt = |v: Vec2| json!([v.x, v.y]);
    let mut items = Vec::with_capacity(b.entities.len());
    for e in b.entities.iter().take(200_000) {
        let l = e.layer.to_lowercase();
        items.push(match &e.shape {
            DxfShape::Line(a, c) => json!({"layer": l, "line": [pt(*a), pt(*c)]}),
            DxfShape::Polyline { points } => json!({"layer": l, "poly": points.iter().map(|q| pt(*q)).collect::<Vec<_>>()}),
            DxfShape::Circle { c, r } => json!({"layer": l, "circle": [pt(*c), r]}),
            DxfShape::Arc { c, r, a0, a1 } => json!({"layer": l, "arc": [pt(*c), r, a0, a1]}),
            DxfShape::Text { at, height, text, angle_deg } => {
                let (font, shown) = match text.strip_prefix('\u{1}') {
                    Some(rest) => match rest.chars().next().and_then(|c| c.to_digit(10)) {
                        Some(f) => (f, rest.get(1..).unwrap_or("")),
                        None => (0, rest),
                    },
                    None => (0, text.as_str()),
                };
                json!({"layer": l, "text": shown, "at": pt(*at), "h": height, "angle": angle_deg, "font": font})
            }
            _ => continue, // ellipses and splines are written to the DXF; the preview skips them
        });
    }
    let made = AUTO_DIMS.with(|a| std::mem::take(&mut *a.borrow_mut()));
    Ok(json!({"width": b.sheet.0, "height": b.sheet.1, "summary": b.summary, "items": items, "auto_dims": made}))
}

type Key = (u64, usize, u64, u64);

/// Does the segment `a`–`b` touch the rectangle `r` (x0, y0, x1, y1)?
fn touches(a: Vec2, b: Vec2, r: [f64; 4]) -> bool {
    let (mut t0, mut t1) = (0.0_f64, 1.0_f64);
    let (dx, dy) = (b.x - a.x, b.y - a.y);
    for (p, q) in [(-dx, a.x - r[0]), (dx, r[2] - a.x), (-dy, a.y - r[1]), (dy, r[3] - a.y)] {
        if p.abs() < 1e-12 {
            if q < 0.0 {
                return false;
            }
        } else {
            let t = q / p;
            if p < 0.0 {
                t0 = t0.max(t);
            } else {
                t1 = t1.min(t);
            }
            if t0 > t1 {
                return false;
            }
        }
    }
    true
}

/// The part of the line through `q` along `d` that lies inside the box `lo`..`hi`.
fn clip_line(q: Vec2, d: Vec2, lo: Vec2, hi: Vec2) -> Option<(Vec2, Vec2)> {
    let (mut t0, mut t1) = (f64::NEG_INFINITY, f64::INFINITY);
    for (p, v, a, b) in [(q.x, d.x, lo.x, hi.x), (q.y, d.y, lo.y, hi.y)] {
        if v.abs() < 1e-12 {
            if p < a - 1e-9 || p > b + 1e-9 {
                return None;
            }
        } else {
            let (u0, u1) = ((a - p) / v, (b - p) / v);
            t0 = t0.max(u0.min(u1));
            t1 = t1.min(u0.max(u1));
        }
    }
    (t0.is_finite() && t1.is_finite() && t1 > t0).then(|| (Vec2::new(q.x + d.x * t0, q.y + d.y * t0), Vec2::new(q.x + d.x * t1, q.y + d.y * t1)))
}

fn turn_by(all: &Projected, angle: f64) -> std::rc::Rc<Projected> {
    let (sn, cs) = angle.sin_cos();
    let rot = |q: Vec2| Vec2::new(q.x * cs - q.y * sn, q.x * sn + q.y * cs);
    let corners = [all.lo, all.hi, Vec2::new(all.lo.x, all.hi.y), Vec2::new(all.hi.x, all.lo.y)].map(rot);
    let (mut lo, mut hi) = (Vec2::new(f64::MAX, f64::MAX), Vec2::new(f64::MIN, f64::MIN));
    for q in corners {
        lo = Vec2::new(lo.x.min(q.x), lo.y.min(q.y));
        hi = Vec2::new(hi.x.max(q.x), hi.y.max(q.y));
    }
    std::rc::Rc::new(Projected { lines: all.lines.iter().map(|(a, b, hidden)| (rot(*a), rot(*b), *hidden)).collect(), lo, hi })
}

fn turn(all: &Projected, quarter: usize) -> std::rc::Rc<Projected> {
    let rot = |q: Vec2| match quarter % 4 {
        1 => Vec2::new(-q.y, q.x),
        2 => Vec2::new(-q.x, -q.y),
        3 => Vec2::new(q.y, -q.x),
        _ => q,
    };
    let corners = [all.lo, all.hi, Vec2::new(all.lo.x, all.hi.y), Vec2::new(all.hi.x, all.lo.y)].map(rot);
    let (mut lo, mut hi) = (Vec2::new(f64::MAX, f64::MAX), Vec2::new(f64::MIN, f64::MIN));
    for q in corners {
        lo = Vec2::new(lo.x.min(q.x), lo.y.min(q.y));
        hi = Vec2::new(hi.x.max(q.x), hi.y.max(q.y));
    }
    std::rc::Rc::new(Projected { lines: all.lines.iter().map(|(a, b, hidden)| (rot(*a), rot(*b), *hidden)).collect(), lo, hi })
}

struct Projected {
    lines: Vec<(Vec2, Vec2, bool)>,
    lo: Vec2,
    hi: Vec2,
}

#[derive(Default)]
struct Cache {
    key: Option<Key>,
    scene: Option<std::rc::Rc<meshes::Scene>>,
    parts: Option<std::rc::Rc<Vec<sketch::Part>>>,
    views: std::collections::BTreeMap<String, std::rc::Rc<Projected>>,
}

thread_local! {
    static CACHE: std::cell::RefCell<Cache> = std::cell::RefCell::new(Cache::default());
    /// The model with its parts apart (the design's exploded view), for placements marked
    /// `exploded`, while a sheet is being built.
    /// The visible bodies' round-face axes while a sheet is built (see [`round_axes`]).
    static ROUND_AXES: std::cell::RefCell<Option<Vec<(Vec3, Vec3, Vec<f64>)>>> = const { std::cell::RefCell::new(None) };
    /// The dimensions `auto_dims` made while the last sheet was built, handed back with the result
    /// so the Drawing workspace can keep them as its own (movable) dimensions.
    static AUTO_DIMS: std::cell::RefCell<Vec<Value>> = const { std::cell::RefCell::new(Vec::new()) };
    static EXPLODED: std::cell::RefCell<Option<(std::rc::Rc<meshes::Scene>, std::rc::Rc<Vec<sketch::Part>>, Key)>> = const { std::cell::RefCell::new(None) };
}

/// The model as the design's exploded view `which` (an id or name; any other value: the first)
/// places its parts, for the placements that ask for it.
fn exploded_scene(s: &Session, which: &Value, tolerance: f64) -> Result<(std::rc::Rc<meshes::Scene>, std::rc::Rc<Vec<sketch::Part>>, Key)> {
    let views = &s.doc.assembly.exploded;
    let key = match which {
        Value::Number(n) => Some(n.to_string()),
        Value::String(x) => Some(x.clone()),
        _ => None,
    };
    let v = match key {
        Some(k) => views.iter().find(|e| e.id.to_string() == k || e.name == k),
        None => views.first(),
    }
    .ok_or_else(|| bad(CMD, "the design has no exploded view: make one (Exploded View) first"))?;
    let mut t = s.scratch();
    t.pending_moves.clear();
    for (o, d) in &v.moves {
        let Some(occ) = t.doc.occurrences.iter().find(|x| x.id == *o) else { continue };
        let mut m = occ.transform;
        if let Some(r) = m.get_mut(3) {
            r[0] += d.x;
            r[1] += d.y;
            r[2] += d.z;
        }
        t.pending_moves.insert(*o, m);
    }
    let key = cache_key(&t, tolerance);
    let scene = std::rc::Rc::new(meshes::prepare(&t, tolerance)?);
    let parts = std::rc::Rc::new(sketch::parts(&t, tolerance).map_err(|e| bad(CMD, e))?);
    Ok((scene, parts, key))
}

/// The axes of the visible bodies' cylinders and cones, each body's own (owner: a centre line is a
/// real axis of a part; holes in line in different parts are not joined into one long line).
fn round_axes(s: &Session) -> Vec<(Vec3, Vec3, Vec<f64>)> {
    let world = s.world_state();
    let mut out = Vec::new();
    for b in world.bodies.iter().filter(|b| s.body_visible(&b.name)).take(5000) {
        if let Ok(axes) = solidcraft_kernel::round_axes(&b.body) {
            out.extend(axes);
        }
        if out.len() > 4000 {
            break;
        }
    }
    out
}

fn cache_key(s: &Session, tolerance: f64) -> Key {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    s.visibility.hidden_bodies.hash(&mut h);
    s.visibility.hidden_occurrences.hash(&mut h);
    (s.revision, std::sync::Arc::as_ptr(&s.world_state()) as usize, h.finish(), tolerance.to_bits())
}

fn scene_and_parts(s: &Session, tolerance: f64, key: Key) -> Result<(std::rc::Rc<meshes::Scene>, std::rc::Rc<Vec<sketch::Part>>)> {
    let cached = CACHE.with(|c| {
        let c = c.borrow();
        (c.key == Some(key)).then(|| c.scene.clone().zip(c.parts.clone())).flatten()
    });
    if let Some(found) = cached {
        return Ok(found);
    }
    progress::Stage::new("dxf_meshes", 1).check().map_err(|e| bad(CMD, e))?;
    let scene = std::rc::Rc::new(meshes::prepare(s, tolerance)?);
    let parts = std::rc::Rc::new(sketch::parts(s, tolerance).map_err(|e| bad(CMD, e))?);
    CACHE.with(|c| {
        *c.borrow_mut() = Cache { key: Some(key), scene: Some(scene.clone()), parts: Some(parts.clone()), views: Default::default() };
    });
    Ok((scene, parts))
}

/// The key a view is kept under: its name, or its angles for a view taken from the model's camera.
fn view_key(view: StandardView, custom: Option<(f64, f64)>) -> String {
    match custom {
        Some((yaw, pitch)) => format!("custom:{yaw:.5}:{pitch:.5}"),
        None => view_name(view).to_string(),
    }
}

fn view_lines(
    scene: &meshes::Scene,
    parts: &[sketch::Part],
    view: StandardView,
    custom: Option<(f64, f64)>,
    key: Key,
) -> Result<std::rc::Rc<Projected>> {
    let name = view_key(view, custom);
    if let Some(found) = CACHE.with(|c| {
        let c = c.borrow();
        if c.key == Some(key) { c.views.get(&name).cloned() } else { None }
    }) {
        return Ok(found);
    }
    let (yaw, pitch) = custom.unwrap_or_else(|| view.angles());
    let cam = Camera { target: Vec3::ZERO, yaw, pitch, roll: 0.0, fov: 0.0, distance: 1.0e6, ..Camera::default() };
    let drawing = projection::drawing(scene, parts, &cam).map_err(|e| bad(CMD, e))?;
    let mut lines: Vec<(Vec2, Vec2, bool)> = Vec::new();
    let (mut lo, mut hi) = (Vec2::new(f64::MAX, f64::MAX), Vec2::new(f64::MIN, f64::MIN));
    for l in drawing.lines {
        if !(l.a.is_finite() && l.b.is_finite()) {
            continue;
        }
        if !l.hidden {
            for q in [l.a, l.b] {
                lo = Vec2::new(lo.x.min(q.x), lo.y.min(q.y));
                hi = Vec2::new(hi.x.max(q.x), hi.y.max(q.y));
            }
        }
        lines.push((l.a, l.b, l.hidden));
    }
    let done = std::rc::Rc::new(Projected { lines, lo, hi });
    CACHE.with(|c| {
        let mut c = c.borrow_mut();
        if c.key == Some(key) {
            c.views.insert(name, done.clone());
        }
    });
    Ok(done)
}

/// Compute one stage ("scene", or a view name) and keep it, so the page can spread a sheet's
/// work over several frames instead of freezing for all of it.
fn warm(s: &mut Session, p: &Value) -> Result<Value> {
    if !sketch::exportable(s) {
        return Err(bad(PREVIEW, "no visible bodies or sketches to draw: create a solid in Design first"));
    }
    let tolerance = p.get("tolerance").and_then(Value::as_f64).filter(|t| (0.001..=2.0).contains(t)).unwrap_or(0.15);
    let frozen = p.get("freeze").and_then(Value::as_bool).unwrap_or(false);
    let key = match frozen.then(|| CACHE.with(|c| c.borrow().key)).flatten() {
        Some(kept) => kept,
        None => cache_key(s, tolerance),
    };
    let (scene, parts) = scene_and_parts(s, tolerance, key)?;
    let stage = str_(p, "warm").unwrap_or("scene");
    if let Some(angles) = stage.strip_prefix("custom:") {
        let mut it = angles.split(':').filter_map(|v| v.parse::<f64>().ok().filter(|x| x.is_finite()));
        let (Some(yaw), Some(pitch)) = (it.next(), it.next()) else { return Err(bad(PREVIEW, "bad model view")) };
        view_lines(&scene, &parts, StandardView::Iso, Some((yaw, pitch)), key)?;
    } else if stage != "scene" {
        let view = StandardView::parse(stage).ok_or_else(|| bad(PREVIEW, format!("unknown view `{stage}`")))?;
        view_lines(&scene, &parts, view, None, key)?;
    }
    Ok(json!({"warmed": stage}))
}

fn paper_label(p: &Value, size: (f64, f64)) -> String {
    if p.get("size").is_some() { format!("{}x{}", trim_mm(size.0), trim_mm(size.1)) } else { str_(p, "paper").unwrap_or("A3").to_ascii_uppercase() }
}

/// Text height on the sheet in mm (the template's text size): 2…10, default 3.5.
fn text_height(p: &Value) -> f64 {
    p.get("text_height").and_then(Value::as_f64).filter(|h| (2.0..=10.0).contains(h)).unwrap_or(TEXT_H)
}

/// The parts of the segments inside the disc of centre `c` and radius `r`.
fn clip_disk(lines: &[(Vec2, Vec2, bool)], c: Vec2, r: f64) -> Vec<(Vec2, Vec2, bool)> {
    let mut out = Vec::new();
    for (a, b, hidden) in lines.iter().take(400_000) {
        let (dx, dy) = (b.x - a.x, b.y - a.y);
        let (fx, fy) = (a.x - c.x, a.y - c.y);
        let qa = dx * dx + dy * dy;
        if !(qa > 1e-18) {
            continue;
        }
        let qb = 2.0 * (fx * dx + fy * dy);
        let qc = fx * fx + fy * fy - r * r;
        let disc = qb * qb - 4.0 * qa * qc;
        if disc < 0.0 {
            continue;
        }
        let root = disc.sqrt();
        let (t0, t1) = (((-qb - root) / (2.0 * qa)).max(0.0), ((-qb + root) / (2.0 * qa)).min(1.0));
        if t1 - t0 > 1e-9 {
            out.push((Vec2::new(a.x + dx * t0, a.y + dy * t0), Vec2::new(a.x + dx * t1, a.y + dy * t1), *hidden));
        }
    }
    out
}

/// The circles a view's edges draw: closed loops of equal chords whose corners lie on one circle,
/// as (centre, radius) in model units. Hidden loops count only when `hidden` is drawn, and not
/// where a visible circle already sits on them.
fn circles(lines: &[(Vec2, Vec2, bool)], hidden: bool) -> Vec<(Vec2, f64)> {
    let mut found = loops(lines.iter().filter(|l| !l.2).map(|l| (l.0, l.1)).collect());
    if hidden {
        for (c, r) in loops(lines.iter().filter(|l| l.2).map(|l| (l.0, l.1)).collect()) {
            if !found.iter().any(|(fc, fr)| fc.dist(c) <= 0.02 * fr.max(r) && (fr - r).abs() <= 0.02 * fr.max(r)) {
                found.push((c, r));
            }
        }
    }
    found
}

/// Circles of one radius whose centres lie on a common circle (three or more): its centre and radius.
fn bolt_circles(found: &[(Vec2, f64)]) -> Vec<(Vec2, f64)> {
    let mut used = vec![false; found.len()];
    let mut out = Vec::new();
    for i in 0..found.len() {
        if used.get(i).copied().unwrap_or(true) {
            continue;
        }
        let Some(&(_, ri)) = found.get(i) else { continue };
        let group: Vec<usize> = (0..found.len())
            .filter(|j| !used.get(*j).copied().unwrap_or(true) && found.get(*j).is_some_and(|(_, r)| (r - ri).abs() <= 0.02 * ri))
            .collect();
        if group.len() < 3 {
            continue;
        }
        let centres: Vec<Vec2> = group.iter().filter_map(|j| found.get(*j).map(|(c, _)| *c)).collect();
        let n = centres.len() as f64;
        let c = Vec2::new(centres.iter().map(|p| p.x).sum::<f64>() / n, centres.iter().map(|p| p.y).sum::<f64>() / n);
        let big = centres.iter().map(|p| p.dist(c)).sum::<f64>() / n;
        if big > 2.0 * ri && centres.iter().all(|p| (p.dist(c) - big).abs() <= 0.03 * big) {
            out.push((c, big));
            for j in group {
                if let Some(u) = used.get_mut(j) {
                    *u = true;
                }
            }
        }
    }
    out
}

fn loops(edges: Vec<(Vec2, Vec2)>) -> Vec<(Vec2, f64)> {
    use std::collections::{BTreeMap, BTreeSet};
    let extent = edges.iter().flat_map(|(a, b)| [a, b]).fold(1.0_f64, |s, p| s.max(p.x.abs()).max(p.y.abs()));
    // Corners shared by neighbouring chords (and by a rim seen twice, top and bottom) differ by
    // rounding noise: merge anything closer than about a hundred-thousandth of the view.
    let eps = extent * 1e-5;
    let key = |p: Vec2| [(p.x / eps).round() as i64, (p.y / eps).round() as i64];
    let mut ids: BTreeMap<[i64; 2], usize> = BTreeMap::new();
    let mut pts: Vec<Vec2> = Vec::new();
    let mut parent: Vec<usize> = Vec::new();
    let mut unique: BTreeSet<(usize, usize)> = BTreeSet::new();
    let mut id = |p: Vec2, pts: &mut Vec<Vec2>, parent: &mut Vec<usize>| -> usize {
        *ids.entry(key(p)).or_insert_with(|| {
            pts.push(p);
            parent.push(pts.len() - 1);
            pts.len() - 1
        })
    };
    fn root(parent: &mut [usize], mut i: usize) -> usize {
        while parent.get(i).copied().unwrap_or(i) != i {
            let up = parent.get(i).copied().unwrap_or(i);
            let grand = parent.get(up).copied().unwrap_or(up);
            if let Some(slot) = parent.get_mut(i) {
                *slot = grand;
            }
            i = grand;
        }
        i
    }
    for (a, b) in &edges {
        let (ia, ib) = (id(*a, &mut pts, &mut parent), id(*b, &mut pts, &mut parent));
        if ia == ib {
            continue;
        }
        unique.insert((ia.min(ib), ia.max(ib)));
        let (ra, rb) = (root(&mut parent, ia), root(&mut parent, ib));
        if let Some(slot) = parent.get_mut(ra) {
            *slot = rb;
        }
    }
    let mut degree = vec![0usize; pts.len()];
    for (a, b) in &unique {
        for v in [a, b] {
            if let Some(d) = degree.get_mut(*v) {
                *d += 1;
            }
        }
    }
    let mut groups: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for i in 0..pts.len() {
        let r = root(&mut parent, i);
        groups.entry(r).or_default().push(i);
    }
    let mut out = Vec::new();
    for members in groups.values() {
        let n = members.len();
        // A rim seen twice (top and bottom, tessellated differently) leaves corners of degree 3 or 4: still a
        // closed ring, so only open chains (a corner with fewer than two edges) are refused.
        if n < 6 || members.iter().any(|v| degree.get(*v).is_none_or(|d| *d < 2)) {
            continue;
        }
        let points: Vec<Vec2> = members.iter().filter_map(|v| pts.get(*v).copied()).collect();
        let nf = points.len() as f64;
        let m = Vec2::new(points.iter().map(|p| p.x).sum::<f64>() / nf, points.iter().map(|p| p.y).sum::<f64>() / nf);
        // Least-squares circle (corners need not be evenly spaced): solve in coordinates about the mean.
        let (mut suu, mut svv, mut suv, mut suuu, mut svvv, mut suvv, mut svuu) = (0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0);
        for p in &points {
            let (u, v) = (p.x - m.x, p.y - m.y);
            suu += u * u;
            svv += v * v;
            suv += u * v;
            suuu += u * u * u;
            svvv += v * v * v;
            suvv += u * v * v;
            svuu += v * u * u;
        }
        let det = suu * svv - suv * suv;
        if det.abs() < 1e-18 {
            continue;
        }
        let (b1, b2) = (0.5 * (suuu + suvv), 0.5 * (svvv + svuu));
        let c = Vec2::new(m.x + (b1 * svv - b2 * suv) / det, m.y + (suu * b2 - suv * b1) / det);
        let r = points.iter().map(|p| p.dist(c)).sum::<f64>() / nf;
        if !(r > 1e-6) || !r.is_finite() || points.iter().any(|p| (p.dist(c) - r).abs() > 0.02 * r) {
            continue;
        }
        let lens: Vec<f64> = unique.iter().filter(|(a, _)| members.contains(a)).filter_map(|(a, b)| Some(pts.get(*a)?.dist(*pts.get(*b)?))).collect();
        let mean = lens.iter().sum::<f64>() / lens.len().max(1) as f64;
        let simple = members.iter().all(|v| degree.get(*v) == Some(&2));
        if simple && lens.iter().any(|l| (l - mean).abs() > 0.5 * mean) {
            continue;
        }
        out.push((c, r));
    }
    out
}

/// One placed dimension: `{kind: horizontal|vertical|aligned, a: [x, y], b: [x, y], at, text?}`, the
/// points and `at` in sheet mm (`at` is the dimension line's y for horizontal, its x for vertical,
/// its distance from the points' line for aligned). The value is measured on the sheet and divided
/// by the scale of the view the dimension sits on (the placed box it is in or near).
fn add_dimension(entities: &mut Vec<DxfEntity>, d: &Value, boxes: &[Value], th: f64, arrow: f64, decimals: Option<usize>) {
    // A dimension may have its own decimal places (0..=4).
    let decimals = d.get("decimals").and_then(Value::as_i64).filter(|n| (0..=4).contains(n)).map(|n| n as usize).or(decimals);
    let pt = |k: &str| -> Option<Vec2> {
        let a = d.get(k)?.as_array()?;
        let (x, y) = (a.first()?.as_f64()?, a.get(1)?.as_f64()?);
        (x.is_finite() && y.is_finite() && x.abs() < 1e5 && y.abs() < 1e5).then(|| Vec2::new(x, y))
    };
    let (Some(a), Some(b)) = (pt("a"), pt("b")) else { return };
    let Some(at) = d.get("at").and_then(Value::as_f64).filter(|v| v.is_finite() && v.abs() < 1e5) else { return };
    let kind = d.get("kind").and_then(Value::as_str).unwrap_or("aligned");
    let unit = |v: Vec2| {
        let n = (v.x * v.x + v.y * v.y).sqrt();
        if n > 1e-9 { Some(Vec2::new(v.x / n, v.y / n)) } else { None }
    };
    if kind == "balloon" {
        // A numbered circle at `b`, its leader running to the part at `a`.
        let radius = (th * 1.6).max(4.0);
        let Some(dir) = unit(Vec2::new(a.x - b.x, a.y - b.y)) else { return };
        line("DIM", Vec2::new(b.x + dir.x * radius, b.y + dir.y * radius), a, entities);
        entities.push(DxfEntity { layer: "DIM".into(), shape: DxfShape::Circle { c: b, r: radius } });
        entities.push(DxfEntity { layer: "DIM".into(), shape: DxfShape::Circle { c: a, r: 0.5 } });
        let label: String =
            d.get("text").and_then(Value::as_str).map(str::trim).filter(|t| !t.is_empty()).map_or("?".into(), |t| t.chars().take(6).collect());
        text("DIM", Vec2::new(b.x, b.y - th * 0.35), th, label, entities);
        return;
    }
    if kind == "note" {
        // An arrow on the spot at `a`, a leader to the text at `b` (left aligned from there).
        let Some(dir) = unit(Vec2::new(a.x - b.x, a.y - b.y)) else { return };
        line("DIM", b, a, entities);
        let side = Vec2::new(-dir.y, dir.x);
        for k in [-1.0, 1.0] {
            let back = Vec2::new(a.x - dir.x * arrow + side.x * arrow * 0.3 * k, a.y - dir.y * arrow + side.y * arrow * 0.3 * k);
            line("DIM", a, back, entities);
        }
        let label: String =
            d.get("text").and_then(Value::as_str).map(str::trim).filter(|t| !t.is_empty()).map_or("NOTE".into(), |t| t.chars().take(40).collect());
        // A level shoulder under the text, on the side away from the spot, so the leader ends where the note is read.
        let half = th * 0.3 * label.chars().count() as f64;
        let side_x = if b.x >= a.x { 1.0 } else { -1.0 };
        let end = Vec2::new(b.x + side_x * (2.0 * half + 2.0), b.y);
        line("DIM", b, end, entities);
        text("DIM", Vec2::new(b.x + side_x * (half + 1.0), b.y + th * 0.25 + 0.8), th, label, entities);
        return;
    }
    if kind == "diameter" || kind == "radius" {
        // A leader through the rim point out to the value; arrowheads on the circle.
        let Some(dir) = unit(Vec2::new(b.x - a.x, b.y - a.y)) else { return };
        let r = ((b.x - a.x).powi(2) + (b.y - a.y).powi(2)).sqrt();
        let out_len = at.max(r + 3.0);
        let out = Vec2::new(a.x + dir.x * out_len, a.y + dir.y * out_len);
        let far = Vec2::new(a.x - dir.x * r, a.y - dir.y * r);
        let start = if kind == "diameter" { far } else { a };
        line("DIM", start, out, entities);
        let side = Vec2::new(-dir.y, dir.x);
        let mut arrow = |tip: Vec2, sign: f64| {
            for k in [-1.0, 1.0] {
                let back =
                    Vec2::new(tip.x + dir.x * arrow * sign + side.x * arrow * 0.3 * k, tip.y + dir.y * arrow * sign + side.y * arrow * 0.3 * k);
                line("DIM", tip, back, entities);
            }
        };
        arrow(b, 1.0);
        if kind == "diameter" {
            arrow(far, -1.0);
        }
        let scale = boxes
            .iter()
            .filter_map(|bx| {
                let g = |k: &str| bx.get(k).and_then(Value::as_f64);
                let (x, y, w, h, k) = (g("x")?, g("y")?, g("w")?, g("h")?, g("scale")?);
                ((a.x - x).abs() <= w / 2.0 + 15.0 && (a.y - y).abs() <= h / 2.0 + 15.0 && k > 0.0).then_some(k)
            })
            .next()
            .unwrap_or(1.0);
        let measured = if kind == "diameter" { 2.0 * r / scale } else { r / scale };
        let text_value: String = match d.get("text").and_then(Value::as_str).map(str::trim) {
            Some(t) if !t.is_empty() => t.replace("<>", &dim_value(measured, decimals)).chars().take(40).collect(),
            _ => format!("{}{}", if kind == "diameter" { "%%c" } else { "R" }, dim_value(measured, decimals)),
        };
        let reach = 1.5 + th * 0.3 * text_value.chars().count() as f64;
        // Where the value sits: 1 over a line carrying on along the leader, 2 on a level shoulder, else past its end.
        let (centre, angle_deg) = match d.get("style").and_then(Value::as_i64) {
            Some(1) => {
                let along = if dir.x >= 0.0 { dir } else { Vec2::new(-dir.x, -dir.y) };
                let tail = Vec2::new(out.x + dir.x * 2.0 * reach, out.y + dir.y * 2.0 * reach);
                line("DIM", out, tail, entities);
                let up = Vec2::new(-along.y, along.x);
                (Vec2::new(out.x + dir.x * reach + up.x * th * 0.8, out.y + dir.y * reach + up.y * th * 0.8), along.y.atan2(along.x).to_degrees())
            }
            Some(2) => {
                let sgn = if dir.x < 0.0 { -1.0 } else { 1.0 };
                line("DIM", out, Vec2::new(out.x + sgn * 2.0 * reach, out.y), entities);
                (Vec2::new(out.x + sgn * reach, out.y + th * 0.8), 0.0)
            }
            _ => (Vec2::new(out.x + dir.x * reach, out.y + dir.y * reach), 0.0),
        };
        entities.push(DxfEntity { layer: "DIM".into(), shape: DxfShape::Text { at: centre, height: th, angle_deg, text: text_value } });
        return;
    }
    let (p1, p2) = match kind {
        "horizontal" => (Vec2::new(a.x, at), Vec2::new(b.x, at)),
        "vertical" => (Vec2::new(at, a.y), Vec2::new(at, b.y)),
        _ => {
            let Some(u) = unit(Vec2::new(b.x - a.x, b.y - a.y)) else { return };
            let n = Vec2::new(-u.y, u.x);
            (Vec2::new(a.x + n.x * at, a.y + n.y * at), Vec2::new(b.x + n.x * at, b.y + n.y * at))
        }
    };
    let Some(dir) = unit(Vec2::new(p2.x - p1.x, p2.y - p1.y)) else { return };
    // The scale of the view this sits on.
    let mid = Vec2::new((a.x + b.x) / 2.0, (a.y + b.y) / 2.0);
    let scale = boxes
        .iter()
        .filter_map(|bx| {
            let g = |k: &str| bx.get(k).and_then(Value::as_f64);
            let (x, y, w, h, k) = (g("x")?, g("y")?, g("w")?, g("h")?, g("scale")?);
            let pad = 15.0;
            ((mid.x - x).abs() <= w / 2.0 + pad && (mid.y - y).abs() <= h / 2.0 + pad && k > 0.0).then_some(k)
        })
        .next()
        .unwrap_or(1.0);
    let measured = match kind {
        "horizontal" => (b.x - a.x).abs(),
        "vertical" => (b.y - a.y).abs(),
        _ => ((b.x - a.x).powi(2) + (b.y - a.y).powi(2)).sqrt(),
    } / scale;
    let text_value = match d.get("text").and_then(Value::as_str).map(str::trim) {
        Some(t) if !t.is_empty() => t.replace("<>", &dim_value(measured, decimals)).chars().take(40).collect(),
        _ => dim_value(measured, decimals),
    };
    // Extension lines from each point past the dimension line, with a small gap at the point.
    for (from, to) in [(a, p1), (b, p2)] {
        if let Some(e) = unit(Vec2::new(to.x - from.x, to.y - from.y)) {
            let start = Vec2::new(from.x + e.x * 1.5, from.y + e.y * 1.5);
            let end = Vec2::new(to.x + e.x * 2.0, to.y + e.y * 2.0);
            if (end.x - start.x) * e.x + (end.y - start.y) * e.y > 0.0 {
                line("DIM", start, end, entities);
            }
        }
    }
    line("DIM", p1, p2, entities);
    // Arrowheads pointing at the extension lines. Too close together for two heads between the lines
    // (they would run into each other), they go outside, pointing in, on a short extension of the line.
    let side = Vec2::new(-dir.y, dir.x);
    let tight = (p2.x - p1.x).hypot(p2.y - p1.y) < 2.2 * arrow;
    let (s1, s2) = if tight { (-1.0, 1.0) } else { (1.0, -1.0) };
    for (tip, sign) in [(p1, s1), (p2, s2)] {
        for k in [-1.0, 1.0] {
            let back = Vec2::new(tip.x + dir.x * arrow * sign + side.x * arrow * 0.3 * k, tip.y + dir.y * arrow * sign + side.y * arrow * 0.3 * k);
            line("DIM", tip, back, entities);
        }
        if tight {
            let tail = Vec2::new(tip.x + dir.x * (arrow + 2.0) * sign, tip.y + dir.y * (arrow + 2.0) * sign);
            line("DIM", tip, tail, entities);
        }
    }
    // The value above the line (rotated along it, kept readable).
    let mut angle = dir.y.atan2(dir.x).to_degrees();
    let mut up = Vec2::new(-dir.y, dir.x);
    if angle > 90.0 + 1e-6 || angle <= -90.0 + 1e-6 {
        angle += 180.0;
        up = Vec2::new(-up.x, -up.y);
    }
    let slide = d.get("slide").and_then(Value::as_f64).filter(|v| v.is_finite()).unwrap_or(0.0).clamp(-5000.0, 5000.0);
    let centre = Vec2::new((p1.x + p2.x) / 2.0 + dir.x * slide + up.x * 1.2, (p1.y + p2.y) / 2.0 + dir.y * slide + up.y * 1.2);
    entities.push(DxfEntity {
        layer: "DIM".into(),
        shape: DxfShape::Text { at: centre, height: th, angle_deg: angle.rem_euclid(360.0), text: text_value },
    });
}

/// Ordinate dimensions: `{"o": [x, y], "items": [{"p": [x, y], "axis": "x"|"y", "at": level}]}`. An item
/// with axis x measures the distance from the datum along the sheet's horizontal, its leader runs up
/// to `at` (a y level); axis y measures along the vertical, its leader runs left to `at` (an x level).
/// The datum's own 0 is written on the first level of each axis.
fn add_ordinates(entities: &mut Vec<DxfEntity>, o: &Value, boxes: &[Value], th: f64, decimals: Option<usize>) {
    let pt = |v: &Value| -> Option<Vec2> {
        let a = v.as_array()?;
        let (x, y) = (a.first()?.as_f64()?, a.get(1)?.as_f64()?);
        (x.is_finite() && y.is_finite() && x.abs() < 1e5 && y.abs() < 1e5).then(|| Vec2::new(x, y))
    };
    let Some(origin) = o.get("o").and_then(pt) else { return };
    let Some(items) = o.get("items").and_then(Value::as_array) else { return };
    let scale_at = |q: Vec2| -> f64 {
        boxes
            .iter()
            .filter_map(|bx| {
                let g = |k: &str| bx.get(k).and_then(Value::as_f64);
                let (x, y, w, h, k) = (g("x")?, g("y")?, g("w")?, g("h")?, g("scale")?);
                let pad = 15.0;
                ((q.x - x).abs() <= w / 2.0 + pad && (q.y - y).abs() <= h / 2.0 + pad && k > 0.0).then_some(k)
            })
            .next()
            .unwrap_or(1.0)
    };
    let mut zero_done = [false, false];
    // One leader and its number: `from` the feature, to the level, the value in model mm.
    let one = |entities: &mut Vec<DxfEntity>, from: Vec2, horizontal_value: bool, level: f64, value: f64, ang: f64, jog: f64| {
        let shown = if value.abs() < 0.05 { 0.0 } else { value };
        // Distances, not coordinates: no sign, whichever side of the datum the point lies.
        let words = dim_value(shown.abs(), decimals);
        let len = words.chars().count() as f64 * 0.62 * th;
        // The leader may lean off square by `ang` degrees, so neighbouring numbers can be eased apart.
        let lean = ang.clamp(-75.0, 75.0).to_radians().tan();
        // A leader may also run square for `jog` mm first and bend there, as a jogged leader does.
        let toward = if horizontal_value { level - from.y } else { level - from.x };
        let run = jog.clamp(0.0, toward.abs() * 0.95) * if toward < 0.0 { -1.0 } else { 1.0 };
        if horizontal_value {
            // A leader up (or down) to the level; the number turned along it.
            let dir = if level >= from.y { 1.0 } else { -1.0 };
            let bend = Vec2::new(from.x, from.y + run);
            let end = Vec2::new(bend.x + (level - bend.y) * lean, level);
            let along = Vec2::new(end.x - bend.x, end.y - bend.y);
            let unit = Vec2::new(along.x, along.y).normalized().unwrap_or(Vec2::new(0.0, dir));
            let start = if run.abs() > 1e-9 { from } else { Vec2::new(from.x + unit.x * 1.5, from.y + unit.y * 1.5) };
            if run.abs() > 1e-9 {
                line("DIM", start, bend, entities);
                line("DIM", bend, end, entities);
            } else {
                line("DIM", start, end, entities);
            }
            let side = Vec2::new(-unit.y, unit.x);
            let centre = Vec2::new(end.x + unit.x * (len / 2.0 + 0.8), end.y + unit.y * (len / 2.0 + 0.8));
            let off = th * 0.35;
            let centre = Vec2::new(centre.x - side.x * off, centre.y - side.y * off);
            let angle = unit.y.atan2(unit.x).to_degrees().rem_euclid(360.0);
            entities.push(DxfEntity { layer: "DIM".into(), shape: DxfShape::Text { at: centre, height: th, angle_deg: angle, text: words } });
        } else {
            let dir = if level >= from.x { 1.0 } else { -1.0 };
            let bend = Vec2::new(from.x + run, from.y);
            let end = Vec2::new(level, bend.y + (level - bend.x) * lean);
            let along = Vec2::new(end.x - bend.x, end.y - bend.y);
            let unit = along.normalized().unwrap_or(Vec2::new(dir, 0.0));
            let start = if run.abs() > 1e-9 { from } else { Vec2::new(from.x + unit.x * 1.5, from.y + unit.y * 1.5) };
            if run.abs() > 1e-9 {
                line("DIM", start, bend, entities);
                line("DIM", bend, end, entities);
            } else {
                line("DIM", start, end, entities);
            }
            // The text stays readable left to right, turned only by the lean.
            let tilt = lean.atan().to_degrees() * dir;
            let centre = Vec2::new(end.x + unit.x * (len / 2.0 + 0.8), end.y + unit.y * (len / 2.0 + 0.8) - th * 0.35);
            entities.push(DxfEntity {
                layer: "DIM".into(),
                shape: DxfShape::Text { at: centre, height: th, angle_deg: tilt.rem_euclid(360.0), text: words },
            });
        }
    };
    for it in items.iter().take(600) {
        let Some(q) = it.get("p").and_then(pt) else { continue };
        let Some(level) = it.get("at").and_then(Value::as_f64).filter(|v| v.is_finite() && v.abs() < 1e5) else { continue };
        let scale = scale_at(q);
        let along_x = it.get("axis").and_then(Value::as_str) != Some("y");
        let value = if along_x { (q.x - origin.x) / scale } else { (q.y - origin.y) / scale };
        let ang = it.get("ang").and_then(Value::as_f64).filter(|a| a.is_finite()).unwrap_or(0.0);
        let jog = it.get("jog").and_then(Value::as_f64).filter(|a| a.is_finite()).unwrap_or(0.0).clamp(0.0, 1e4);
        one(entities, q, along_x, level, value, ang, jog);
        let slot = usize::from(!along_x);
        if let Some(done) = zero_done.get_mut(slot)
            && !*done
        {
            *done = true;
            one(entities, origin, along_x, level, 0.0, 0.0, 0.0);
        }
    }
}

fn view_name(v: StandardView) -> &'static str {
    match v {
        StandardView::Front => "FRONT",
        StandardView::Back => "BACK",
        StandardView::Top => "TOP",
        StandardView::Bottom => "BOTTOM",
        StandardView::Left => "LEFT",
        StandardView::Right => "RIGHT",
        StandardView::Iso => "ISO",
    }
}

/// A measured value: a fixed number of decimal places when one is chosen, else as `trim_mm`.
fn dim_value(v: f64, decimals: Option<usize>) -> String {
    match decimals {
        Some(n) if v.is_finite() => format!("{v:.n$}"),
        _ => trim_mm(v),
    }
}

fn trim_mm(v: f64) -> String {
    let r = (v * 10.0).round() / 10.0;
    if (r - r.round()).abs() < 1e-9 { format!("{}", r.round() as i64) } else { format!("{r:.1}") }
}

#[cfg(test)]
mod dimension_arrow_tests {
    use super::*;

    /// The leftmost x of the dimension's lines for a horizontal dimension from x = 0 to `to`.
    fn leftmost(to: f64) -> f64 {
        let mut entities = Vec::new();
        let d = json!({"kind": "horizontal", "a": [0.0, 0.0], "b": [to, 0.0], "at": -10.0});
        add_dimension(&mut entities, &d, &[], 3.5, 3.0, None);
        entities.iter().filter_map(|e| if let DxfShape::Line(a, b) = &e.shape { Some(a.x.min(b.x)) } else { None }).fold(f64::MAX, f64::min)
    }

    #[test]
    fn a_narrow_dimension_puts_its_arrows_outside_and_a_wide_one_keeps_them_inside() {
        assert!(leftmost(5.0) < -4.0, "two 3 mm arrows do not fit in 5 mm: they go outside");
        assert!(leftmost(40.0) > -1e-9, "plenty of room: the arrows stay between the extension lines");
    }
}

#[cfg(test)]
mod ordinate_tests {
    use super::*;

    #[test]
    fn ordinates_read_from_the_datum_and_the_datum_gets_its_zero() {
        let mut entities = Vec::new();
        let o = json!({"o": [10.0, 10.0], "items": [{"p": [40.0, 30.0], "axis": "x", "at": 60.0}, {"p": [40.0, 30.0], "axis": "y", "at": 0.0}]});
        add_ordinates(&mut entities, &o, &[], 3.5, None);
        let words: Vec<String> =
            entities.iter().filter_map(|e| if let DxfShape::Text { text, .. } = &e.shape { Some(text.clone()) } else { None }).collect();
        assert_eq!(words, ["30", "0", "20", "0"], "x then its zero, y then its zero");
    }

    #[test]
    fn a_leader_can_lean_and_its_number_follows_the_end() {
        let mut entities = Vec::new();
        let o = json!({"o": [0.0, 0.0], "items": [{"p": [10.0, 10.0], "axis": "x", "at": 30.0, "ang": 45.0}]});
        add_ordinates(&mut entities, &o, &[], 3.5, None);
        let ends: Vec<Vec2> = entities.iter().filter_map(|e| if let DxfShape::Line(_, b) = &e.shape { Some(*b) } else { None }).collect();
        assert!(ends.iter().any(|e| (e.x - 30.0).abs() < 1e-6 && (e.y - 30.0).abs() < 1e-6), "{ends:?}");
    }

    #[test]
    fn a_leader_with_a_jog_runs_square_then_bends_to_its_end() {
        let mut entities = Vec::new();
        let o = json!({"o": [0.0, 0.0], "items": [{"p": [10.0, 10.0], "axis": "x", "at": 40.0, "ang": 45.0, "jog": 10.0}]});
        add_ordinates(&mut entities, &o, &[], 3.5, None);
        let lines: Vec<(Vec2, Vec2)> =
            entities.iter().filter_map(|e| if let DxfShape::Line(a, b) = &e.shape { Some((*a, *b)) } else { None }).collect();
        // Square from the point (10, 10) up to the bend (10, 20), then 45 degrees to the level 40: x = 10 + 20.
        assert!(
            lines
                .iter()
                .any(|(a, b)| (a.x - 10.0).abs() < 1e-6 && (a.y - 10.0).abs() < 1e-6 && (b.x - 10.0).abs() < 1e-6 && (b.y - 20.0).abs() < 1e-6),
            "{lines:?}"
        );
        assert!(lines.iter().any(|(a, b)| (a.y - 20.0).abs() < 1e-6 && (b.x - 30.0).abs() < 1e-6 && (b.y - 40.0).abs() < 1e-6), "{lines:?}");
    }

    #[test]
    fn a_point_left_of_the_datum_reads_without_a_sign() {
        let mut entities = Vec::new();
        let o = json!({"o": [10.0, 10.0], "items": [{"p": [4.0, 30.0], "axis": "x", "at": 60.0}]});
        add_ordinates(&mut entities, &o, &[], 3.5, None);
        assert!(entities.iter().any(|e| matches!(&e.shape, DxfShape::Text { text, .. } if text == "6")));
        assert!(!entities.iter().any(|e| matches!(&e.shape, DxfShape::Text { text, .. } if text.contains('-'))));
    }
}
