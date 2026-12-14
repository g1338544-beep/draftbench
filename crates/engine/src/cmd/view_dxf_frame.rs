//! A company drawing frame read from a DXF file (owner: "use our own sheet form"): the border, the
//! title block and its fixed words drawn as the sheet, scaled to the sheet. Words in braces are
//! fields filled from the sheet's own values or the ones given: `{TITLE}`, `{DWG}`, `{MATL}`,
//! `{QTY}`, `{SCALE}`, `{WEIGHT}`, `{DATE}` or any other name in `fields`.

use serde_json::Value;
use solidcraft_geom::Vec2;
use solidcraft_io::{DxfEntity, DxfShape, Geom2};

/// Most frame entities drawn (a title block is a few hundred).
const MAX_ITEMS: usize = 20_000;
/// The largest frame file read.
const MAX_BYTES: usize = 8 << 20;

/// The frame as read: its entities in its own millimetres and their bounds.
pub(super) struct Frame {
    pub items: Vec<Geom2>,
    pub lo: Vec2,
    pub hi: Vec2,
}

/// Read the frame named by `frame_dxf` (`{path}` or `{dxf: text}`), if the sheet has one.
pub(super) fn load(p: &Value) -> Result<Option<Frame>, String> {
    let Some(f) = p.get("frame_dxf") else { return Ok(None) };
    let text = if let Some(t) = f.get("dxf").and_then(Value::as_str) {
        t.to_string()
    } else if let Some(path) = f.get("path").and_then(Value::as_str).or_else(|| f.as_str()) {
        let bytes = solidcraft_io::vfs::read(path, MAX_BYTES).map_err(|e| format!("frame_dxf: cannot read {path}: {e}"))?;
        String::from_utf8_lossy(&bytes).into_owned()
    } else {
        return Err("frame_dxf needs a path or dxf text".into());
    };
    let items: Vec<Geom2> = solidcraft_io::read_dxf(&text).map_err(|e| format!("frame_dxf: {e}"))?.into_iter().take(MAX_ITEMS).collect();
    let (mut lo, mut hi) = (Vec2::new(f64::MAX, f64::MAX), Vec2::new(f64::MIN, f64::MIN));
    let mut grow = |q: Vec2| {
        if q.is_finite() {
            lo = Vec2::new(lo.x.min(q.x), lo.y.min(q.y));
            hi = Vec2::new(hi.x.max(q.x), hi.y.max(q.y));
        }
    };
    for g in &items {
        match g {
            Geom2::Line(a, b) => {
                grow(*a);
                grow(*b);
            }
            Geom2::Circle(c, r) => {
                grow(Vec2::new(c.x - r, c.y - r));
                grow(Vec2::new(c.x + r, c.y + r));
            }
            Geom2::Arc { a, b, .. } => {
                grow(*a);
                grow(*b);
            }
            _ => {}
        }
    }
    if !(hi.x - lo.x > 1.0 && hi.y - lo.y > 1.0) {
        return Err("frame_dxf has no border lines".into());
    }
    Ok(Some(Frame { items, lo, hi }))
}

/// The drawing area left free by the frame, in sheet mm: `frame_dxf.area: [x0, y0, x1, y1]` in the
/// frame's own millimetres, else the frame with a tenth cut off the bottom for the title block.
pub(super) fn area(p: &Value, fr: &Frame, sheet: (f64, f64)) -> [f64; 4] {
    let (k, o) = fit(fr, sheet);
    let given: Option<[f64; 4]> = p.get("frame_dxf").and_then(|f| f.get("area")).and_then(Value::as_array).and_then(|a| {
        let n: Vec<f64> = a.iter().filter_map(Value::as_f64).collect();
        match n[..] {
            [x0, y0, x1, y1] if n.iter().all(|v| v.is_finite()) && x1 > x0 && y1 > y0 => Some([x0, y0, x1, y1]),
            _ => None,
        }
    });
    let [x0, y0, x1, y1] = given.unwrap_or([fr.lo.x, fr.lo.y + (fr.hi.y - fr.lo.y) * 0.1, fr.hi.x, fr.hi.y]);
    [o.x + (x0 - fr.lo.x) * k, o.y + (y0 - fr.lo.y) * k, o.x + (x1 - fr.lo.x) * k, o.y + (y1 - fr.lo.y) * k]
}

/// The frame's scale and lower left corner on the sheet: as large as fits, centred.
fn fit(fr: &Frame, (w, h): (f64, f64)) -> (f64, Vec2) {
    let (fw, fh) = (fr.hi.x - fr.lo.x, fr.hi.y - fr.lo.y);
    let k = (w / fw).min(h / fh);
    (k, Vec2::new((w - fw * k) / 2.0, (h - fh * k) / 2.0))
}

/// The frame's lines, arcs and words on the sheet, fields filled.
pub(super) fn entities(fr: &Frame, sheet: (f64, f64), fill: &dyn Fn(&str) -> Option<String>) -> Vec<DxfEntity> {
    let (k, o) = fit(fr, sheet);
    let at = |q: Vec2| Vec2::new(o.x + (q.x - fr.lo.x) * k, o.y + (q.y - fr.lo.y) * k);
    let mut out = Vec::new();
    let push = |layer: &str, shape: DxfShape, out: &mut Vec<DxfEntity>| out.push(DxfEntity { layer: layer.into(), shape });
    for g in &fr.items {
        match g {
            Geom2::Line(a, b) => push("SHEET", DxfShape::Line(at(*a), at(*b)), &mut out),
            Geom2::Circle(c, r) => push("SHEET", DxfShape::Circle { c: at(*c), r: r * k }, &mut out),
            Geom2::Arc { c, a, b } => {
                let r = (*a - *c).len();
                let a0 = (a.y - c.y).atan2(a.x - c.x).to_degrees();
                let a1 = (b.y - c.y).atan2(b.x - c.x).to_degrees();
                push("SHEET", DxfShape::Arc { c: at(*c), r: r * k, a0, a1 }, &mut out);
            }
            Geom2::Text { text, at: q, height, angle } => {
                let body = fill_fields(text, fill);
                if body.trim().is_empty() {
                    continue;
                }
                push("TEXT", DxfShape::Text { at: at(*q), height: height * k, angle_deg: angle.to_degrees(), text: body }, &mut out);
            }
            _ => {}
        }
    }
    out
}

/// `{NAME}` replaced by its value; an unknown field is left blank.
fn fill_fields(text: &str, fill: &dyn Fn(&str) -> Option<String>) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(i) = rest.find('{') {
        let (head, tail) = rest.split_at(i);
        out.push_str(head);
        match tail.find('}') {
            Some(j) if j > 1 && j < 40 => {
                let key = tail.get(1..j).unwrap_or("");
                out.push_str(&fill(key).unwrap_or_default());
                rest = tail.get(j + 1..).unwrap_or("");
            }
            _ => {
                out.push_str(tail);
                rest = "";
            }
        }
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const FRAME: &str = "0\nSECTION\n2\nENTITIES\n0\nLINE\n8\n0\n10\n0\n20\n0\n11\n400\n21\n0\n0\nLINE\n8\n0\n10\n400\n20\n0\n11\n400\n21\n280\n0\nTEXT\n8\n0\n10\n350\n20\n10\n40\n4\n1\n{TITLE} - {DWG}\n0\nENDSEC\n0\nEOF\n";

    #[test]
    fn a_frame_is_scaled_to_the_sheet_and_its_fields_filled() {
        let p = serde_json::json!({"frame_dxf": {"dxf": FRAME}});
        let fr = load(&p).unwrap().unwrap();
        let fill = |k: &str| match k {
            "TITLE" => Some("PLATE".to_string()),
            "DWG" => Some("A-01".to_string()),
            _ => None,
        };
        let e = entities(&fr, (800.0, 560.0), &fill);
        let words: Vec<String> = e.iter().filter_map(|e| if let DxfShape::Text { text, .. } = &e.shape { Some(text.clone()) } else { None }).collect();
        assert_eq!(words, vec!["PLATE - A-01".to_string()]);
        // 400 x 280 fits 800 x 560 twice over.
        let longest = e.iter().filter_map(|e| if let DxfShape::Line(a, b) = e.shape { Some((b - a).len()) } else { None }).fold(0.0_f64, f64::max);
        assert!((longest - 800.0).abs() < 1e-6, "{longest}");
        let a = area(&p, &fr, (800.0, 560.0));
        assert!(a[0] >= 0.0 && a[2] <= 800.0 + 1e-9 && a[1] > 0.0);
    }

    #[test]
    fn a_missing_or_empty_frame_is_an_error_not_a_panic() {
        assert!(load(&serde_json::json!({"frame_dxf": {"path": "/no/such/frame.dxf"}})).is_err());
        assert!(load(&serde_json::json!({"frame_dxf": {"dxf": "0\nEOF\n"}})).is_err());
        assert!(load(&serde_json::json!({})).unwrap().is_none());
        assert_eq!(fill_fields("{A}{", &|_| None), "{");
    }
}
