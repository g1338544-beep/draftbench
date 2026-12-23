use super::read::xt_import;
use super::write::xt_export_bodies;
use crate::{Body, BoolOp, ExportBody, StepHeader, boolean, box_solid, cylinder, fillet, measure, sphere, torus};
use solidcraft_geom::Vec3;

/// A frustum on `base` along Z, by revolving its outline.
fn cone(base: Vec3, _up: Vec3, r0: f64, r1: f64, h: f64) -> crate::Result<Body> {
    use solidcraft_geom::{Plane, Vec2};
    let plane = Plane { origin: base, x: Vec3::X, y: Vec3::Z };
    let mut pts = vec![Vec2::new(0.0, 0.0), Vec2::new(r0, 0.0), Vec2::new(r1, h), Vec2::new(0.0, h)];
    pts.dedup_by(|a, b| (a.x - b.x).abs() + (a.y - b.y).abs() < 1e-12);
    let segs = (0..pts.len()).map(|i| solidcraft_geom::Seg2::Line { a: pts[i], b: pts[(i + 1) % pts.len()] }).collect();
    let region = solidcraft_geom::Region2 { outer: solidcraft_geom::Loop2 { segs }, holes: vec![] };
    Ok(crate::revolve(&plane, &[region], Vec2::new(0.0, 0.0), Vec2::new(0.0, 1.0), std::f64::consts::TAU)?.remove(0))
}

fn rel(a: f64, b: f64) -> f64 {
    (a - b).abs() / b.abs().max(1e-9)
}

/// Export a body as text and as binary and read each back: same volume and area, its name and
/// colour.
fn round_trip(what: &str, b: &Body) {
    for binary in [false, true] {
        let body = ExportBody { name: "Bracket left 1".into(), body: b, color: Some([1.0, 0.5, 0.0]) };
        let file = xt_export_bodies(&[body], &StepHeader::default(), binary).unwrap();
        assert!(super::is_xt(&file));
        if !binary {
            assert!(file.split(|c| *c == b'\n').all(|l| l.len() <= 80), "{what}: a line over 80 characters");
            assert!(!String::from_utf8_lossy(&file).contains("=;"), "{what}: an empty header value");
        }
        let imp = xt_import(&file).unwrap();
        assert!(imp.warnings.is_empty(), "{what}: {:?}", imp.warnings);
        assert_eq!(imp.bodies.len(), 1, "{what}");
        let (m0, m1) = (measure(b).unwrap(), measure(&imp.bodies[0].body).unwrap());
        assert!(rel(m1.volume, m0.volume) < 1e-3, "{what}: volume {} vs {}", m1.volume, m0.volume);
        assert!(rel(m1.area, m0.area) < 1e-3, "{what}: area {} vs {}", m1.area, m0.area);
        assert!(imp.bodies[0].closed, "{what}");
        assert_eq!(imp.bodies[0].name, "Bracket left 1");
    }
}

#[test]
fn box_round_trips_through_xt() {
    round_trip("box", &box_solid(Vec3::ZERO, Vec3::new(10.0, 20.0, 30.0)).unwrap());
}
#[test]
fn cylinder_round_trips_through_xt() {
    round_trip("cylinder", &cylinder(Vec3::new(1.0, 2.0, 3.0), Vec3::new(0.0, 1.0, 1.0), 5.0, 12.0).unwrap());
}
#[test]
fn cones_round_trip_through_xt() {
    round_trip("frustum", &cone(Vec3::ZERO, Vec3::Z, 10.0, 4.0, 12.0).unwrap());
    round_trip("frustum up", &cone(Vec3::ZERO, Vec3::Z, 4.0, 10.0, 12.0).unwrap());
    round_trip("pointed", &cone(Vec3::ZERO, Vec3::Z, 5.0, 0.0, 12.0).unwrap());
}
#[test]
fn sphere_round_trips_through_xt() {
    round_trip("sphere", &sphere(Vec3::new(1.0, 2.0, 3.0), 10.0).unwrap());
}
#[test]
fn torus_round_trips_through_xt() {
    round_trip("torus", &torus(Vec3::ZERO, 20.0, 4.0).unwrap());
}

#[test]
fn features_round_trip_through_xt() {
    let plate = box_solid(Vec3::ZERO, Vec3::new(40.0, 30.0, 10.0)).unwrap();
    let pin = cylinder(Vec3::new(20.0, 15.0, -1.0), Vec3::Z, 5.0, 12.0).unwrap();
    round_trip("holed", &boolean(&plate, &pin, BoolOp::Cut).unwrap().unwrap());
    round_trip("filleted", &fillet(&plate, &[Vec3::new(20.0, 0.0, 10.0)], 3.0).unwrap());
    let sink = cone(Vec3::new(20.0, 15.0, 6.0), Vec3::Z, 2.0, 7.0, 5.0).unwrap();
    round_trip("countersunk", &boolean(&plate, &sink, BoolOp::Cut).unwrap().unwrap());
    let ball = sphere(Vec3::new(20.0, 15.0, 10.0), 6.0).unwrap();
    round_trip("dimple", &boolean(&plate, &ball, BoolOp::Cut).unwrap().unwrap());
    let hollow = boolean(&plate, &sphere(Vec3::new(20.0, 15.0, 5.0), 3.0).unwrap(), BoolOp::Cut).unwrap().unwrap();
    round_trip("hollow", &hollow);
    // Crossing pipes: edges that are neither lines nor circles.
    let a = cylinder(Vec3::ZERO, Vec3::Z, 8.0, 40.0).unwrap();
    let b = cylinder(Vec3::new(-20.0, 0.0, 20.0), Vec3::X, 5.0, 40.0).unwrap();
    round_trip("tee", &boolean(&a, &b, BoolOp::Union).unwrap().unwrap());
}

#[test]
fn several_bodies_keep_their_names() {
    let a = box_solid(Vec3::ZERO, Vec3::new(1.0, 2.0, 3.0)).unwrap();
    let b = cylinder(Vec3::new(10.0, 0.0, 0.0), Vec3::Z, 2.0, 5.0).unwrap();
    let list = [ExportBody { name: "Base".into(), body: &a, color: None }, ExportBody { name: "Pin".into(), body: &b, color: Some([0.0, 0.0, 1.0]) }];
    let imp = xt_import(&xt_export_bodies(&list, &StepHeader::default(), false).unwrap()).unwrap();
    let mut names: Vec<_> = imp.bodies.iter().map(|b| b.name.clone()).collect();
    names.sort();
    assert_eq!(names, ["Base", "Pin"]);
}

/// Newer files carry their schema as edits of the base one: a body with four fields more.
#[test]
fn schema_edits_are_followed() {
    let b = box_solid(Vec3::ZERO, Vec3::new(10.0, 20.0, 30.0)).unwrap();
    let style = super::write::Style { thirteen: true };
    let file = super::write::export(&[ExportBody { name: "B".into(), body: &b, color: None }], &StepHeader::default(), false, style).unwrap();
    let text = String::from_utf8(file).unwrap();
    let at = text.find("T51").unwrap();
    let data: String = text[at..].replace('\n', "");
    let nodes = super::parse(text.as_bytes()).unwrap().nodes;
    let mut out = String::from("T51 : TRANSMIT FILE created by modeller version 300000023 SCH_3000000_30000_13006255 0 ");
    let rest = data.split_once("SCH_1300000_130060 ").unwrap().1;
    // Declare each type where it is first used; the body's gains fields at its end.
    let mut seen = std::collections::HashSet::new();
    let stream = rest.as_bytes();
    let mut r = super::Rd { b: stream, at: 0, enc: super::Enc::Text };
    let base = super::base();
    loop {
        let from = r.at;
        let kind = r.short().unwrap() as u16;
        if kind == 1 {
            out.push_str("1 0 ");
            break;
        }
        let body_at = r.at;
        let def = &base[&kind];
        let var = if def.variable() { r.long().unwrap() as usize } else { 0 };
        r.positive().unwrap();
        let mut v = Vec::new();
        for f in &def.fields {
            for _ in 0..if f.count == 1 { var } else { f.count.max(1) } {
                r.value(f.ty, f.count == 0, &mut v).unwrap();
            }
        }
        out.push_str(&rest[from..body_at]);
        if seen.insert(kind) {
            if kind == 12 {
                out.push_str(&format!("25 {}A16 index_map_offset0 0 1 dA9 index_map82 0 Z", "C".repeat(23)));
            } else {
                out.push_str("255 ");
            }
        }
        out.push_str(&rest[body_at..r.at]);
        if kind == 12 {
            out.push_str("0 0 ");
        }
    }
    let again = super::parse(out.as_bytes()).unwrap();
    assert_eq!(again.nodes.len(), nodes.len());
    let imp = xt_import(out.as_bytes()).unwrap();
    assert!(rel(measure(&imp.bodies[0].body).unwrap().volume, 6000.0) < 1e-9);
}

/// Hostile files fail cleanly.
#[test]
fn hostile_xt_never_panics() {
    let b = cylinder(Vec3::ZERO, Vec3::Z, 5.0, 10.0).unwrap();
    for binary in [false, true] {
        let good = xt_export_bodies(&[ExportBody { name: "B".into(), body: &b, color: None }], &StepHeader::default(), binary).unwrap();
        for cut in (0..good.len()).step_by(97) {
            let _ = xt_import(&good[..cut]);
        }
        for k in (600..good.len()).step_by(41) {
            let mut bad = good.clone();
            bad[k] = if binary { 0xff } else { b'9' };
            let _ = xt_import(&bad);
        }
    }
    for s in ["", "T", "garbage", "PS\0\0", "B\0\0", "T51 : TRANSMIT", "T1 a5 SCH_12 "] {
        assert!(xt_import(s.as_bytes()).is_err());
    }
}

/// A cone whose axis the writer turned the other way still reads.
#[test]
fn a_cone_axis_the_other_way_round_reads() {
    let b = cone(Vec3::ZERO, Vec3::Z, 10.0, 4.0, 12.0).unwrap();
    let file = xt_export_bodies(&[ExportBody { name: "C".into(), body: &b, color: None }], &StepHeader::default(), false).unwrap();
    let mut f = super::parse(&file).unwrap();
    let list: Vec<u32> = f.nodes.iter().filter(|(_, n)| n.kind == 52).map(|(i, _)| *i).collect();
    assert_eq!(list.len(), 1);
    for i in list {
        let n = f.nodes.get_mut(&i).unwrap();
        // As written, the cone widens along its axis: this one narrows upwards.
        assert!(n.v("axis").unwrap()[2] < -0.999);
        let v = n.v("axis").unwrap().map(|x| -x);
        n.set("axis", &v);
    }
    let mut order: Vec<_> = f.nodes.into_iter().collect();
    order.sort_by_key(|n| n.0);
    let nodes: Vec<_> = order.into_iter().map(|n| n.1).collect();
    let imp = xt_import(&super::emit(&nodes, true, false)).unwrap();
    assert!(rel(measure(&imp.bodies[0].body).unwrap().volume, measure(&b).unwrap().volume) < 1e-3);
}

/// The attribute definitions as a Parasolid reader takes them (opened in NX): schema 12006 has
/// eight actions, then fourteen owner kinds, and no field names between them.
#[test]
fn attribute_definitions_follow_the_schema_written() {
    let b = box_solid(Vec3::ZERO, Vec3::new(10.0, 20.0, 30.0)).unwrap();
    let list = [ExportBody { name: "Base".into(), body: &b, color: Some([1.0, 0.0, 0.0]) }];
    let text = String::from_utf8(xt_export_bodies(&list, &StepHeader::default(), false).unwrap()).unwrap().replace('\n', "");
    assert!(text.contains("17 SCH_1200000_12006") && text.contains(" 8001 0 0 0 0 3 5 0 0 FFFFTFTFFFFFFF2 "));
    assert!(text.contains(" 8017 0 0 0 0 3 5 0 0 TTTTTTTTTTTTFF3 "));
}

/// Crossing pipes as another program needs them (NX showed one wall coming and going): walls
/// that are true cylinders, and edges within a hundredth of a micrometre of both walls.
#[test]
fn crossing_pipes_have_true_walls_and_edges_on_them() {
    let a = cylinder(Vec3::ZERO, Vec3::Z, 8.0, 40.0).unwrap();
    let b = cylinder(Vec3::new(-20.0, 0.0, 20.0), Vec3::X, 5.0, 40.0).unwrap();
    let tee = boolean(&a, &b, BoolOp::Union).unwrap().unwrap();
    let list = [ExportBody { name: "Tee".into(), body: &tee, color: None }];
    let file = super::parse(&xt_export_bodies(&list, &StepHeader::default(), false).unwrap()).unwrap();
    let count = |k: u16| file.nodes.values().filter(|n| n.kind == k).count();
    assert_eq!((count(124), count(50)), (0, 4), "no B-spline wall");
    assert!(count(51) >= 4 && count(31) >= 4 && count(134) > 0);
    let mut worst = 0.0_f64;
    for n in file.nodes.values().filter(|n| n.kind == 134) {
        let s = super::read::test_spline(&file, n.ptr("nurbs"));
        let (t0, t1) = s.range();
        for i in 0..=4000 {
            let p = s.at(t0 + (t1 - t0) * f64::from(i) / 4000.0).unwrap().map(|x| x * 1000.0);
            worst = worst.max((p[0].hypot(p[1]) - 8.0).abs()).max((p[1].hypot(p[2] - 20.0) - 5.0).abs());
        }
    }
    assert!(worst < 1e-5, "{worst} mm off");
}

/// The rest of a ball or a ring round a patch of it (how a file splits one in two faces) is drawn
/// whole, not as the patch a second time.
#[test]
fn a_ball_and_a_ring_read_back_are_drawn_whole() {
    let ball = sphere(Vec3::new(30.0, 40.0, 10.0), 10.0).unwrap();
    let ring = torus(Vec3::new(65.0, 40.0, 5.0), 15.0, 4.0).unwrap();
    for b in [&ball, &ring] {
        let l = [ExportBody { name: "B".into(), body: b, color: None }];
        let i = xt_import(&xt_export_bodies(&l, &StepHeader::default(), false).unwrap()).unwrap();
        let m = i.bodies[0].body.display_mesh_angular(0.05, 0.2).unwrap();
        let drawn: f64 = m.triangles.iter().filter_map(|t| m.tri(t)).map(|[a, b, c]| (b - a).cross(c - a).len() / 2.0).sum();
        assert!(rel(drawn, measure(b).unwrap().area) < 1e-2, "{drawn}");
    }
}

/// A file as version 19 writes it (SolidWorks saves those): index maps on the body, lists in their
/// newer order, and no field names anywhere.
#[test]
fn version_19_files_read() {
    let b = box_solid(Vec3::ZERO, Vec3::new(10.0, 20.0, 30.0)).unwrap();
    let file = xt_export_bodies(&[ExportBody { name: "B".into(), body: &b, color: None }], &StepHeader::default(), false).unwrap();
    let new = super::layout(super::Layout::Nineteen);
    let f = super::parse(&file).unwrap();
    let mut order: Vec<_> = f.nodes.into_iter().collect();
    order.sort_by_key(|n| n.0);
    let mut nodes: Vec<super::Node> = Vec::new();
    for (_, mut n) in order {
        if n.kind == 12 {
            n.vals.extend([0.0; 4]);
        }
        if n.kind == 80 {
            n.vals.insert(11, 0.0);
        }
        n.def = new[&n.kind].clone();
        nodes.push(n);
    }
    let text = String::from_utf8(super::emit(&nodes, false, true)).unwrap();
    let text = text.replace("modeller version 1300000", "modeller version 2800224").replace("SCH_1300000_13006", "SCH_1901000_19008");
    let i = xt_import(text.as_bytes()).unwrap();
    assert!(i.warnings.is_empty() && rel(measure(&i.bodies[0].body).unwrap().volume, 6000.0) < 1e-9);
}

/// Bodies in streams of their own make one part; the same body twice comes once.
#[test]
fn streams_of_one_part_are_put_together() {
    let a = box_solid(Vec3::ZERO, Vec3::new(1.0, 2.0, 3.0)).unwrap();
    let b = box_solid(Vec3::new(10.0, 0.0, 0.0), Vec3::new(14.0, 2.0, 3.0)).unwrap();
    let file = |b: &Body| xt_export_bodies(&[ExportBody { name: String::new(), body: b, color: None }], &StepHeader::default(), true).unwrap();
    let (x, y) = (file(&a), file(&b));
    let (step, warnings) = super::read::xt_streams_to_step(&[&x, &y, &x]).unwrap();
    assert!(warnings.is_empty());
    let mut v: Vec<f64> = crate::step_import(&step).unwrap().bodies.iter().map(|b| measure(&b.body).unwrap().volume).collect();
    v.sort_by(f64::total_cmp);
    assert!(v.len() == 2 && rel(v[0], 6.0) < 1e-9 && rel(v[1], 24.0) < 1e-9, "{v:?}");
}
