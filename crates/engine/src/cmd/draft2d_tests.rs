use serde_json::{Value, json};

use crate::Session;
use solidcraft_doc::draft2d::{self, Shape};
use solidcraft_geom::Vec2;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    match s.execute(id, &p) {
        Ok(v) => v,
        Err(e) => panic!("{id} {p}: {e}"),
    }
}

fn ids(v: &Value) -> Vec<String> {
    v["ids"].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect()).unwrap_or_default()
}

#[test]
fn drawing_editing_and_undo_on_the_2d_page() {
    let mut s = Session::default();
    let r = run(
        &mut s,
        "draft2d.add",
        json!({"shapes": [{"kind": "rectangle", "p0": [0, 0], "p1": [100, 50]}, {"kind": "line", "a": [50, -20], "b": [50, 80]}]}),
    );
    let [rect, cross] = <[String; 2]>::try_from(ids(&r)).unwrap_or_default();
    let undo = s.undo.len();
    // Trim the line's top end off at the rectangle.
    let t = run(&mut s, "draft2d.trim", json!({"id": cross, "at": [50, 70]}));
    assert_eq!(t["added"].as_array().map(Vec::len), Some(1), "{t}");
    let e = s.doc.draft2d.entity(&cross).unwrap().shape.clone();
    assert!(matches!(e, solidcraft_doc::draft2d::Shape::Line { b, .. } if (b.y - 50.0).abs() < 1e-9), "{e:?}");
    assert_eq!(s.undo.len(), undo + 1, "one undo step");
    // Offset the rectangle outwards, copy it along, and change its layer.
    let o = run(&mut s, "draft2d.offset", json!({"id": rect, "distance": 5, "side": [-10, 25]}));
    let off = o["id"].as_str().unwrap().to_string();
    let st = run(&mut s, "draft2d.state", json!({}));
    let e: Vec<f64> = st["extents"].as_array().unwrap().iter().flat_map(|p| p.as_array().unwrap().iter().map(|x| x.as_f64().unwrap())).collect();
    for (got, want) in e.iter().zip([-5.0, -20.0, 105.0, 55.0]) {
        assert!((got - want).abs() < 1e-9, "{e:?}");
    }
    let c = run(&mut s, "draft2d.transform", json!({"ids": [off], "move": [200, 0], "copy": true, "count": 2}));
    assert_eq!(ids(&c).len(), 2);
    run(&mut s, "draft2d.layer", json!({"name": "CUT", "color": 1, "current": true}));
    run(&mut s, "draft2d.set", json!({"ids": [rect], "layer": "CUT"}));
    assert_eq!(s.doc.draft2d.entity(&rect).unwrap().layer, "CUT");
    // A locked layer cannot be erased from.
    run(&mut s, "draft2d.layer", json!({"name": "CUT", "locked": true}));
    assert_eq!(run(&mut s, "draft2d.delete", json!({"ids": [rect]}))["removed"], 0);
    // The page is saved with the design.
    let again = solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap();
    assert_eq!(again.draft2d, s.doc.draft2d);
    run(&mut s, "edit.undo", json!({}));
    assert!(!s.doc.draft2d.layer("CUT").unwrap().locked);
    // Bad input is an error, not a panic.
    for (cmd, p) in [
        ("draft2d.add", json!({"shape": {"kind": "circle", "c": [0, 0], "r": -1}})),
        ("draft2d.add", json!({"shape": {"kind": "arc3", "p0": [0, 0], "p1": [1, 1], "p2": [2, 2]}})),
        ("draft2d.trim", json!({"id": "nope", "at": [0, 0]})),
        ("draft2d.offset", json!({"id": rect, "distance": "x", "side": [0, 0]})),
        ("draft2d.layer", json!({"name": "0", "delete": true})),
        ("draft2d.transform", json!({"ids": [rect]})),
    ] {
        assert!(s.execute(cmd, &p).is_err(), "{cmd} {p}");
    }
}

#[test]
fn fillet_extend_and_three_point_arcs() {
    let mut s = Session::default();
    let r = run(&mut s, "draft2d.add", json!({"shapes": [{"kind": "line", "a": [0, 0], "b": [40, 0]}, {"kind": "line", "a": [0, 0], "b": [0, 30]}]}));
    let [a, b] = <[String; 2]>::try_from(ids(&r)).unwrap_or_default();
    let f = run(&mut s, "draft2d.fillet", json!({"a": a, "b": b, "at_a": [30, 0], "at_b": [0, 20], "radius": 10}));
    assert!(f["arc"].is_string(), "{f}");
    let r = run(
        &mut s,
        "draft2d.add",
        json!({"shapes": [{"kind": "line", "a": [100, 0], "b": [110, 0]}, {"kind": "line", "a": [150, -10], "b": [150, 10]}]}),
    );
    let [short, _] = <[String; 2]>::try_from(ids(&r)).unwrap_or_default();
    run(&mut s, "draft2d.extend", json!({"id": short, "at": [109, 0]}));
    assert!(matches!(s.doc.draft2d.entity(&short).unwrap().shape, solidcraft_doc::draft2d::Shape::Line { b, .. } if (b.x - 150.0).abs() < 1e-6));
    let arc =
        super::arc3(solidcraft_geom::Vec2::new(10.0, 0.0), solidcraft_geom::Vec2::new(0.0, 10.0), solidcraft_geom::Vec2::new(-10.0, 0.0)).unwrap();
    let solidcraft_doc::draft2d::Shape::Arc { c, r, start, end } = arc else { panic!() };
    assert!(c.len() < 1e-9 && (r - 10.0).abs() < 1e-9 && start.abs() < 1e-9 && (end - 180.0).abs() < 1e-9, "{start} {end}");
}

#[test]
fn the_2d_page_goes_to_dxf_and_comes_back() {
    let dir = std::env::temp_dir().join(format!("solidcraft-draft2d-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("page.dxf").to_string_lossy().into_owned();
    let mut s = Session::default();
    run(
        &mut s,
        "draft2d.add",
        json!({"shapes": [
            {"kind": "rectangle", "p0": [0, 0], "p1": [80, 40]},
            {"kind": "circle", "c": [40, 20], "r": 10},
            {"kind": "arc", "c": [0, 0], "r": 5, "start": 0, "end": 90},
            {"kind": "text", "at": [0, -10], "height": 3.5, "text": "PLATE"},
            {"kind": "dim", "dim": "horizontal", "a": [0, 40], "b": [80, 40], "at": [40, 50]}
        ]}),
    );
    let r = run(&mut s, "draft2d.export_dxf", json!({"path": path}));
    assert!(r["entities"].as_u64().unwrap() >= 5, "{r}");
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.contains("PLATE") && text.contains("\nCIRCLE"), "the file holds the circle and the text");
    let mut t = Session::default();
    let got = run(&mut t, "draft2d.import_dxf", json!({"path": path}));
    let kinds: Vec<&str> = t
        .doc
        .draft2d
        .entities
        .iter()
        .map(|e| match e.shape {
            solidcraft_doc::draft2d::Shape::Circle { .. } => "circle",
            solidcraft_doc::draft2d::Shape::Arc { .. } => "arc",
            solidcraft_doc::draft2d::Shape::Text { .. } => "text",
            _ => "line",
        })
        .collect();
    assert!(kinds.contains(&"circle") && kinds.contains(&"arc") && kinds.contains(&"text"), "{kinds:?} {got}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn arrays_copy_in_rows_and_round_a_centre() {
    let mut s = Session::default();
    let c = ids(&run(&mut s, "draft2d.add", json!({"shape": {"kind": "circle", "c": [0, 0], "r": 2}})));
    let r = run(&mut s, "draft2d.array", json!({"ids": c, "rows": 2, "cols": 3, "row_spacing": 10, "col_spacing": 20}));
    assert_eq!(ids(&r).len(), 5);
    let page = &s.doc.draft2d;
    let far = page
        .entities
        .iter()
        .filter_map(|e| if let Shape::Circle { c, .. } = e.shape { Some(c) } else { None })
        .fold(Vec2::ZERO, |a, b| if b.len() > a.len() { b } else { a });
    assert!((far - Vec2::new(40.0, 10.0)).len() < 1e-9, "{far:?}");
    // Six round a centre, a full turn: 60° apart.
    let l = ids(&run(&mut s, "draft2d.add", json!({"shape": {"kind": "line", "a": [100, 0], "b": [110, 0]}})));
    let r = run(&mut s, "draft2d.array", json!({"ids": l, "polar": {"center": [0, 0], "count": 6}}));
    let first = s.doc.draft2d.entity(&ids(&r)[0]).unwrap().shape.clone();
    let Shape::Line { a, .. } = first else { panic!() };
    assert!((a - Vec2::from_angle(60f64.to_radians()) * 100.0).len() < 1e-9, "{a:?}");
    assert!(s.execute("draft2d.array", &json!({"ids": l, "rows": 1, "cols": 1})).is_err());
    // One undo step takes the whole array back.
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.draft2d.entities.len(), 7);
}

#[test]
fn a_hatch_fills_the_area_round_the_point_and_leaves_islands_clear() {
    let mut s = Session::default();
    run(&mut s, "draft2d.add", json!({"shapes": [{"kind": "rectangle", "p0": [0, 0], "p1": [100, 60]}, {"kind": "circle", "c": [50, 30], "r": 10}]}));
    let h = ids(&run(&mut s, "draft2d.hatch", json!({"points": [[10, 10]], "pattern": "ansi31", "scale": 2})));
    let Shape::Hatch { loops, pattern, .. } = s.doc.draft2d.entity(&h[0]).unwrap().shape.clone() else { panic!() };
    assert_eq!((loops.len(), pattern.as_str()), (2, "ANSI31"), "the rectangle and the hole");
    let shape = s.doc.draft2d.entity(&h[0]).unwrap().shape.clone();
    let lines = draft2d::hatch_lines(&shape, None);
    assert!(!lines.is_empty());
    // No hatch line passes through the middle of the hole.
    assert!(lines.iter().all(|(a, b)| a.lerp(*b, 0.5).dist(Vec2::new(50.0, 30.0)) > 9.9), "a line crosses the hole");
    let (area, _) = draft2d::area(&shape).unwrap();
    assert!((area - (6000.0 - std::f64::consts::PI * 100.0)).abs() < 5.0, "{area}");
    // Inside the hole the circle is the boundary; outside everything there is none.
    let h2 = ids(&run(&mut s, "draft2d.hatch", json!({"at": [50, 30], "pattern": "SOLID"})));
    let Shape::Hatch { loops, .. } = s.doc.draft2d.entity(&h2[0]).unwrap().shape.clone() else { panic!() };
    assert_eq!(loops.len(), 1);
    assert!(s.execute("draft2d.hatch", &json!({"at": [500, 500]})).is_err());
    // It goes to DXF as lines.
    let (_, ents) = crate::cmd::draft2d::to_dxf(&s.doc.draft2d);
    assert!(ents.len() > 10);
}

#[test]
fn the_3d_model_comes_onto_the_page_as_lines_circles_and_arcs() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 100, "width": 60, "height": 10}));
    let r = run(&mut s, "draft2d.from_model", json!({"view": "top"}));
    assert_eq!(r["lines"], 4, "{r}");
    let (lo, hi) = s.doc.draft2d.extents().unwrap();
    // The box from the corner at the origin, 100 along X, 60 along Y, flat on the page as it sits.
    assert!((hi.x - lo.x - 100.0).abs() < 0.05 && (hi.y - lo.y - 60.0).abs() < 0.05, "{lo:?} {hi:?}");
    let front = run(&mut s, "draft2d.from_model", json!({"view": "front", "at": [0, -50]}));
    assert_eq!(front["lines"], 4, "{front}");
    assert!(s.execute("draft2d.from_model", &json!({"view": "sideways"})).is_err());
    // A round part: its outline from above is a circle, ready for CAM.
    let mut s2 = Session::default();
    run(&mut s2, "solid.cylinder", json!({"diameter": 40, "height": 10}));
    let r = run(&mut s2, "draft2d.from_model", json!({}));
    let shapes: Vec<_> = s2.doc.draft2d.entities.iter().map(|e| e.shape.clone()).collect();
    assert_eq!(r["circles"], 1, "{r} {shapes:?}");
    let Some(Shape::Circle { r: rad, .. }) = s2.doc.draft2d.entities.first().map(|e| e.shape.clone()) else { panic!() };
    assert!((rad - 20.0).abs() < 0.05, "{rad}");
    // One undo step takes it back.
    run(&mut s2, "edit.undo", json!({}));
    assert!(s2.doc.draft2d.entities.is_empty());
}
