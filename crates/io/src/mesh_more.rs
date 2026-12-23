//! Mesh formats read next to STL, OBJ and 3MF, from their public descriptions: PLY (text and
//! binary, the Stanford polygon format), OFF and AMF (ISO/ASTM 52915, plain or zipped). PLY is
//! written too.

use std::io::Read;

use solidcraft_geom::Vec3;

use crate::threemf::MeshObject;
use crate::{IoError, Result};

/// Most vertices or faces read.
const MAX_ITEMS: usize = 50_000_000;
/// Most corners of one polygon.
const MAX_CORNERS: usize = 100_000;

fn bad(s: impl Into<String>) -> IoError {
    IoError::Invalid(s.into())
}

/// A polygon as a fan of triangles.
fn fan(poly: &[usize], points: usize, out: &mut Vec<[u32; 3]>) -> Result<()> {
    if poly.iter().any(|i| *i >= points) {
        return Err(bad("a face names a vertex that is not there"));
    }
    if let Some((a, rest)) = poly.split_first() {
        for w in rest.windows(2) {
            if let [b, c] = w {
                let t = [*a as u32, *b as u32, *c as u32];
                if t[0] != t[1] && t[1] != t[2] && t[0] != t[2] {
                    out.push(t);
                }
            }
        }
    }
    Ok(())
}

fn object(name: &str, positions: Vec<Vec3>, triangles: Vec<[u32; 3]>) -> Result<MeshObject> {
    if triangles.is_empty() {
        return Err(bad("the file has no faces"));
    }
    if positions.iter().any(|p| !(p.x.is_finite() && p.y.is_finite() && p.z.is_finite())) {
        return Err(bad("the file has a vertex without a position"));
    }
    Ok(MeshObject { name: name.to_string(), positions, triangles, ..Default::default() })
}

/// Object File Format: `OFF`, counts, vertices, faces.
pub(crate) fn read_off(bytes: &[u8], name: &str) -> Result<MeshObject> {
    let text = String::from_utf8_lossy(bytes);
    let mut lines = text.lines().map(|l| l.split('#').next().unwrap_or("").trim()).filter(|l| !l.is_empty());
    let head = lines.next().unwrap_or("");
    let rest = head.trim_start_matches(['C', 'N', 'S', 'T']);
    if !rest.starts_with("OFF") {
        return Err(bad("not an OFF file"));
    }
    let after = rest.trim_start_matches("OFF").trim();
    let counts = if after.is_empty() { lines.next().unwrap_or("") } else { after };
    let mut c = counts.split_whitespace().map(|x| x.parse::<usize>().ok().filter(|n| *n <= MAX_ITEMS));
    let (Some(Some(nv)), Some(Some(nf))) = (c.next(), c.next()) else { return Err(bad("OFF file without its counts")) };
    let mut positions = Vec::new();
    for _ in 0..nv {
        let l = lines.next().ok_or_else(|| bad("the OFF file ends too early"))?;
        let v: Vec<f64> = l.split_whitespace().take(3).filter_map(|x| x.parse().ok()).collect();
        let [x, y, z] = v.as_slice() else { return Err(bad("unreadable OFF vertex")) };
        positions.push(Vec3::new(*x, *y, *z));
    }
    let mut triangles = Vec::new();
    for _ in 0..nf {
        let l = lines.next().ok_or_else(|| bad("the OFF file ends too early"))?;
        let mut it = l.split_whitespace().map(|x| x.parse::<usize>().ok());
        let n = it.next().flatten().filter(|n| *n <= MAX_CORNERS).ok_or_else(|| bad("unreadable OFF face"))?;
        let poly: Vec<usize> = it.take(n).map_while(|x| x).collect();
        if poly.len() != n {
            return Err(bad("unreadable OFF face"));
        }
        fan(&poly, positions.len(), &mut triangles)?;
    }
    object(name, positions, triangles)
}

#[derive(Clone, Copy, PartialEq)]
enum Ty {
    I8,
    U8,
    I16,
    U16,
    I32,
    U32,
    F32,
    F64,
}

impl Ty {
    fn named(s: &str) -> Option<Ty> {
        Some(match s {
            "char" | "int8" => Ty::I8,
            "uchar" | "uint8" => Ty::U8,
            "short" | "int16" => Ty::I16,
            "ushort" | "uint16" => Ty::U16,
            "int" | "int32" => Ty::I32,
            "uint" | "uint32" => Ty::U32,
            "float" | "float32" => Ty::F32,
            "double" | "float64" => Ty::F64,
            _ => return None,
        })
    }
}

/// Values of a PLY body, in text or binary.
struct Body<'a> {
    b: &'a [u8],
    at: usize,
    text: bool,
    little: bool,
}

impl Body<'_> {
    fn take<const N: usize>(&mut self) -> Option<[u8; N]> {
        let mut s: [u8; N] = self.b.get(self.at..self.at + N)?.try_into().ok()?;
        self.at += N;
        if !self.little {
            s.reverse();
        }
        Some(s)
    }
    fn value(&mut self, t: Ty) -> Result<f64> {
        let short = || bad("the PLY file ends too early");
        if self.text {
            while self.b.get(self.at).is_some_and(u8::is_ascii_whitespace) {
                self.at += 1;
            }
            let from = self.at;
            while self.b.get(self.at).is_some_and(|c| !c.is_ascii_whitespace()) {
                self.at += 1;
            }
            let s = self.b.get(from..self.at).filter(|s| !s.is_empty()).ok_or_else(short)?;
            return std::str::from_utf8(s).ok().and_then(|s| s.parse().ok()).ok_or_else(|| bad("unreadable number in the PLY file"));
        }
        match t {
            Ty::I8 => self.take::<1>().map(|b| f64::from(i8::from_le_bytes(b))),
            Ty::U8 => self.take::<1>().map(|[b]| f64::from(b)),
            Ty::I16 => self.take().map(|b| f64::from(i16::from_le_bytes(b))),
            Ty::U16 => self.take().map(|b| f64::from(u16::from_le_bytes(b))),
            Ty::I32 => self.take().map(|b| f64::from(i32::from_le_bytes(b))),
            Ty::U32 => self.take().map(|b| f64::from(u32::from_le_bytes(b))),
            Ty::F32 => self.take().map(|b| f64::from(f32::from_le_bytes(b))),
            Ty::F64 => self.take().map(f64::from_le_bytes),
        }
        .ok_or_else(short)
    }
}

/// A property: its name, type and, for a list, the type of its count.
struct Prop {
    name: String,
    ty: Ty,
    list: Option<Ty>,
}

pub(crate) fn read_ply(bytes: &[u8], name: &str) -> Result<MeshObject> {
    const END: &[u8] = b"end_header";
    let head = bytes.get(..bytes.len().min(1 << 16)).unwrap_or(bytes);
    let end = head.windows(END.len()).position(|w| w == END).filter(|_| head.starts_with(b"ply")).ok_or_else(|| bad("not a PLY file"))?;
    let body = bytes.iter().skip(end).position(|c| *c == b'\n').map(|n| end + n + 1).ok_or_else(|| bad("PLY file without data"))?;
    let header = String::from_utf8_lossy(bytes.get(..end).unwrap_or(&[])).to_string();
    let (mut text, mut little) = (true, true);
    let mut elements: Vec<(String, usize, Vec<Prop>)> = Vec::new();
    for l in header.lines() {
        let w: Vec<&str> = l.split_whitespace().collect();
        match w.as_slice() {
            ["format", f, ..] => {
                text = *f == "ascii";
                little = *f != "binary_big_endian";
            }
            ["element", n, c] => {
                elements.push((n.to_string(), c.parse().ok().filter(|c| *c <= MAX_ITEMS).ok_or_else(|| bad("bad PLY count"))?, Vec::new()))
            }
            ["property", rest @ ..] => {
                let p = match rest {
                    ["list", c, t, n] => Ty::named(c).zip(Ty::named(t)).map(|(c, t)| Prop { name: n.to_string(), ty: t, list: Some(c) }),
                    [t, n] => Ty::named(t).map(|t| Prop { name: n.to_string(), ty: t, list: None }),
                    _ => None,
                };
                let p = p.ok_or_else(|| bad("PLY property of an unknown type"))?;
                elements.last_mut().ok_or_else(|| bad("bad PLY header"))?.2.push(p);
            }
            _ => {}
        }
    }
    let mut r = Body { b: bytes, at: body, text, little };
    let mut positions = Vec::new();
    let mut triangles = Vec::new();
    for (kind, count, props) in &elements {
        if props.is_empty() {
            continue;
        }
        for _ in 0..*count {
            let mut p = [f64::NAN; 3];
            for q in props {
                if let Some(c) = q.list {
                    let n = r.value(c)?;
                    if !(0.0..=MAX_CORNERS as f64).contains(&n) {
                        return Err(bad("bad PLY list"));
                    }
                    let mut poly = Vec::new();
                    for _ in 0..n as usize {
                        let x = r.value(q.ty)?;
                        poly.push(if x >= 0.0 { x as usize } else { usize::MAX });
                    }
                    if kind == "face" && matches!(q.name.as_str(), "vertex_indices" | "vertex_index") {
                        fan(&poly, positions.len(), &mut triangles)?;
                    }
                } else {
                    let x = r.value(q.ty)?;
                    if let Some(i) = ["x", "y", "z"].iter().position(|n| *n == q.name) {
                        p[i] = x;
                    }
                }
            }
            if kind == "vertex" {
                positions.push(Vec3::new(p[0], p[1], p[2]));
            }
        }
    }
    object(name, positions, triangles)
}

/// Binary PLY of several meshes as one.
pub(crate) fn write_ply(meshes: &[solidcraft_geom::Mesh]) -> Vec<u8> {
    let (nv, nf) = (meshes.iter().map(|m| m.positions.len()).sum::<usize>(), meshes.iter().map(|m| m.triangles.len()).sum::<usize>());
    let mut out = format!(
        "ply\nformat binary_little_endian 1.0\ncomment DraftNew, millimetres\nelement vertex {nv}\nproperty double x\nproperty double y\nproperty double z\nelement face {nf}\nproperty list uchar int vertex_indices\nend_header\n"
    )
    .into_bytes();
    for p in meshes.iter().flat_map(|m| &m.positions) {
        for x in [p.x, p.y, p.z] {
            out.extend(x.to_le_bytes());
        }
    }
    let mut base = 0u32;
    for m in meshes {
        for t in &m.triangles {
            out.push(3);
            for i in t {
                out.extend((i + base).to_le_bytes());
            }
        }
        base += m.positions.len() as u32;
    }
    out
}

/// AMF: objects of a vertex list and volumes of triangles; lengths in the file's unit.
pub(crate) fn read_amf(bytes: &[u8], name: &str) -> Result<Vec<MeshObject>> {
    use quick_xml::events::Event;
    let unzipped;
    let xml: &[u8] = if bytes.starts_with(b"PK") {
        let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).map_err(|e| bad(format!("AMF: {e}")))?;
        let f = zip.by_index(0).map_err(|e| bad(format!("AMF: {e}")))?;
        let mut v = Vec::new();
        f.take(crate::MAX_3MF_BYTES as u64).read_to_end(&mut v).map_err(|e| bad(format!("AMF: {e}")))?;
        unzipped = v;
        &unzipped
    } else {
        bytes
    };
    let mut r = quick_xml::Reader::from_reader(xml);
    let mut buf = Vec::new();
    let mut unit = 1.0;
    let mut out: Vec<MeshObject> = Vec::new();
    let (mut points, mut tris): (Vec<Vec3>, Vec<[u32; 3]>) = (Vec::new(), Vec::new());
    let (mut field, mut p, mut t) = (Vec::new(), [f64::NAN; 3], [usize::MAX; 3]);
    let mut seen = false;
    loop {
        match r.read_event_into(&mut buf).map_err(|e| bad(format!("AMF: {e}")))? {
            Event::Start(e) => {
                field = e.local_name().as_ref().to_vec();
                match field.as_slice() {
                    b"amf" => {
                        seen = true;
                        for a in e.attributes().flatten() {
                            if a.key.as_ref() == b"unit" {
                                unit = match a.value.as_ref() {
                                    b"inch" => 25.4,
                                    b"feet" | b"foot" => 304.8,
                                    b"meter" | b"metre" => 1000.0,
                                    b"micron" | b"micrometer" => 1e-3,
                                    _ => 1.0,
                                };
                            }
                        }
                    }
                    b"object" => (points, tris) = (Vec::new(), Vec::new()),
                    b"coordinates" => p = [f64::NAN; 3],
                    b"triangle" => t = [usize::MAX; 3],
                    _ => {}
                }
            }
            Event::Text(e) => {
                let s = String::from_utf8_lossy(e.as_ref()).trim().to_string();
                if !s.is_empty() {
                    if let Some(i) = [&b"x"[..], b"y", b"z"].iter().position(|n| *n == field.as_slice()) {
                        p[i] = s.parse::<f64>().map_err(|_| bad("unreadable AMF vertex"))? * unit;
                    }
                    if let Some(i) = [&b"v1"[..], b"v2", b"v3"].iter().position(|n| *n == field.as_slice()) {
                        t[i] = s.parse().map_err(|_| bad("unreadable AMF triangle"))?;
                    }
                }
            }
            Event::End(e) => {
                match e.local_name().as_ref() {
                    b"coordinates" => points.push(Vec3::new(p[0], p[1], p[2])),
                    b"triangle" => fan(&t, points.len(), &mut tris)?,
                    b"object" if !tris.is_empty() => {
                        let n = if out.is_empty() { name.to_string() } else { format!("{name} ({})", out.len() + 1) };
                        out.push(object(&n, std::mem::take(&mut points), std::mem::take(&mut tris))?);
                    }
                    _ => {}
                }
                field.clear();
            }
            Event::Eof => break,
            _ => {}
        }
        if points.len() > MAX_ITEMS || tris.len() > MAX_ITEMS {
            return Err(bad("AMF file too large"));
        }
        buf.clear();
    }
    if !seen || out.is_empty() {
        return Err(bad("the AMF file has no meshes"));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use crate::{Format, mesh_import_feature};

    const OFF: &str = "OFF\n# a tetrahedron\n4 4 6\n0 0 0\n10 0 0\n0 10 0\n0 0 10\n3 0 2 1\n3 0 1 3\n3 1 2 3\n3 2 0 3\n";

    fn volume(bytes: &[u8], file: &str) -> f64 {
        let f = mesh_import_feature(bytes, file).unwrap();
        let solidcraft_doc::FeatureKind::MeshImport { meshes, .. } = &f.kind else { panic!("not a mesh") };
        let p = |m: &solidcraft_doc::MeshData, i: u32| {
            let i = i as usize * 3;
            solidcraft_geom::Vec3::new(m.positions[i], m.positions[i + 1], m.positions[i + 2])
        };
        meshes.iter().flat_map(|m| m.triangles.chunks(3).map(move |t| p(m, t[0]).dot(p(m, t[1]).cross(p(m, t[2]))) / 6.0)).sum()
    }

    #[test]
    fn the_same_solid_in_each_format() {
        let v = 1000.0 / 6.0;
        assert!((volume(OFF.as_bytes(), "t.off") - v).abs() < 1e-9);
        let ply = "ply\nformat ascii 1.0\nelement vertex 4\nproperty float x\nproperty float y\nproperty float z\nproperty uchar red\nelement face 4\nproperty list uchar int vertex_indices\nend_header\n0 0 0 9\n10 0 0 9\n0 10 0 9\n0 0 10 9\n3 0 2 1\n3 0 1 3\n3 1 2 3\n3 2 0 3\n";
        assert!((volume(ply.as_bytes(), "t.PLY") - v).abs() < 1e-9);
        let mesh = solidcraft_geom::Mesh {
            positions: [[0., 0., 0.], [10., 0., 0.], [0., 10., 0.], [0., 0., 10.]].map(|p| solidcraft_geom::Vec3::new(p[0], p[1], p[2])).to_vec(),
            triangles: vec![[0, 2, 1], [0, 1, 3], [1, 2, 3], [2, 0, 3]],
            ..Default::default()
        };
        assert!((volume(&super::write_ply(&[mesh]), "t.ply") - v).abs() < 1e-9);
        let tri = |a, b, c| format!("<triangle><v1>{a}</v1><v2>{b}</v2><v3>{c}</v3></triangle>");
        let pt = |x, y, z| format!("<vertex><coordinates><x>{x}</x><y>{y}</y><z>{z}</z></coordinates></vertex>");
        let amf = format!(
            "<?xml version=\"1.0\"?><amf unit=\"meter\"><object id=\"0\"><mesh><vertices>{}{}{}{}</vertices><volume>{}{}{}{}</volume></mesh></object></amf>",
            pt("0", "0", "0"),
            pt("0.01", "0", "0"),
            pt("0", "0.01", "0"),
            pt("0", "0", "0.01"),
            tri(0, 2, 1),
            tri(0, 1, 3),
            tri(1, 2, 3),
            tri(2, 0, 3)
        );
        assert!((volume(amf.as_bytes(), "t.amf") - v).abs() < 1e-9);
        assert_eq!(Format::from_name("a.ply").unwrap(), Format::Ply);
    }

    #[test]
    fn broken_files_are_refused() {
        for (s, f) in [
            ("", "a.ply"),
            ("ply\nend_header\n", "a.ply"),
            ("OFF\n9 9 9\n", "a.off"),
            ("OFF\n1 1 0\n0 0 0\n3 0 1 2\n", "a.off"),
            ("<amf>", "a.amf"),
            ("", "a.amf"),
        ] {
            assert!(mesh_import_feature(s.as_bytes(), f).is_err(), "{f}: {s}");
        }
        for n in 0..OFF.len() {
            let _ = mesh_import_feature(&OFF.as_bytes()[..n], "a.off");
        }
    }
}
