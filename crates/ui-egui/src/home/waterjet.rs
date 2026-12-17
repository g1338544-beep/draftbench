//! Native, editable waterjet study. Millimetres, centred bed, Z up.
//! The drawing omits mount and drive geometry. This is a layout, not a fabrication release.
use solidcraft_engine::{
    Session,
    doc::{self, Dir, DocError, Document, Expr, Extent, FeatureKind, Operation, PlaneRef, ProfileSel, SketchId, appearance::Look},
    geom::{Vec2, Vec3},
    sketch::Sketch,
};

type Point = [f64; 3];
const X: Point = [1., 0., 0.];
const Y: Point = [0., 1., 0.];
const Z: Point = [0., 0., 1.];
const BLUE: u32 = 0x23629b;
const GOLD: u32 = 0xffbe26;
const STEEL: u32 = 0xabbccc;
const DARK: u32 = 0x273440;
const ORANGE: u32 = 0xe76a2b;
const BRASS: u32 = 0xdeae58;
const SIDES: [f64; 2] = [-1., 1.];
const POSTS: [f64; 4] = [-2350., -800., 800., 2350.];

struct Assembly {
    doc: Document,
    component: u64,
    shifts: [&'static str; 3],
    last_body: String,
}

fn mm(x: f64) -> Expr {
    Expr::new(x.to_string())
}

impl Assembly {
    fn group(&mut self, name: &str, shifts: [&'static str; 3]) -> doc::Result<()> {
        self.component = self.doc.add_component(Some(name), 0)?;
        self.shifts = shifts;
        self.last_body.clear();
        Ok(())
    }

    fn point(&self, p: Point) -> [Expr; 3] {
        std::array::from_fn(|i| {
            let shift = self.shifts[i];
            if shift.is_empty() { mm(p[i]) } else { Expr::new(format!("{} mm + {shift}", p[i])) }
        })
    }

    // New bodies get unique, persistent labels. A bore or tube core only cuts the named
    // preceding body, even when a neighbouring member touches its end face.
    fn feature(&mut self, label: &str, color: u32, kind: FeatureKind) -> doc::Result<u64> {
        let name = format!("{:03} {label}", self.doc.features.len() + 1);
        let sketch = matches!(kind, FeatureKind::Sketch { .. });
        let id = self.doc.add_feature(kind, Some(&name))?;
        let f = self.doc.features.last_mut().ok_or_else(|| DocError::Invalid(name.clone()))?;
        f.component = self.component;
        if !sketch {
            if color == 0 {
                f.participants.push(self.last_body.clone());
            } else {
                self.last_body.clone_from(&name);
                f.body_names.push(name.clone());
                let [_, r, g, b] = color.to_be_bytes();
                self.doc.appearances.bodies.insert(name, Look::custom([r, g, b], 1.));
            }
        }
        Ok(id)
    }

    // Centre in XY, bottom in Z.
    fn block(&mut self, label: &str, color: u32, [x,y,z]: Point, [l,w,h]: Point) -> doc::Result<()> {
        let corner = self.point([x-l/2.,y-w/2.,z]);
        let operation = if color == 0 { Operation::Cut } else { Operation::NewBody };
        self.feature(label, color, FeatureKind::Box { corner, length:mm(l), width:mm(w), height:mm(h), operation })?;
        Ok(())
    }

    fn tube(&mut self, name: &str, color: u32, mut p: Point, mut size: Point, axis: usize, wall: f64) -> doc::Result<()> {
        self.block(name, color, p, size)?;
        for (i,d) in size.iter_mut().enumerate() {
            if i != axis { *d -= wall*2.; }
        }
        if axis != 2 { p[2] += wall; }
        self.block("Hollow section", 0, p, size)
    }

    fn round(&mut self, label: &str, color: u32, p: Point, r: f64, h: f64, axis: Point) -> doc::Result<()> {
        let operation = if color == 0 { Operation::Cut } else { Operation::NewBody };
        self.feature(label, color, FeatureKind::Cylinder {
            base:self.point(p), axis:Dir(Vec3::from(axis)), radius:mm(r), height:mm(h), operation,
        })?;
        Ok(())
    }

    fn plate(&mut self, label: &str, color: u32, p: Point, axes: [Point; 2], outline: &[[f64;2]], thickness: f64) -> doc::Result<()> {
        let mut sketch = Sketch::new();
        let mut ids = Vec::with_capacity(outline.len());
        for &[x,y] in outline {
            let i = sketch.add_point(Vec2::new(x,y), None).map_err(|e| DocError::Invalid(e.to_string()))?;
            sketch.points[i].fixed = true;
            ids.push(i);
        }
        for i in 0..outline.len() {
            sketch.add_line_pts(ids[i],ids[(i+1)%ids.len()],None).map_err(|e| DocError::Invalid(e.to_string()))?;
        }
        let plane = PlaneRef::Placed { origin:self.point(p), x_dir:axes[0].into(), y_dir:axes[1].into() };
        let id = self.feature("Profile", 0, FeatureKind::Sketch { plane, sketch })?;
        let extent = Extent {
            distance:mm(thickness), convention:Default::default(), direction:Default::default(),
            distance2:None, start_offset:None, through_all:false, taper:None, to:None, to_offset:None, from:None,
        };
        self.feature(label, color, FeatureKind::Extrude {
            sketch:SketchId(id), profiles:ProfileSel::All, extent, operation:Operation::NewBody, targets:vec![], thin:None,
        })?;
        Ok(())
    }

    fn base(&mut self) -> doc::Result<()> {
        self.group("01 Base S355JR", [""; 3])?;
        for s in SIDES {
            let y = s*1350.;
            self.tube("Side RHS 200x100x8",BLUE,[0.,y,700.],[4800.,100.,200.],0,8.)?;
            self.tube("End RHS 200x100x8",BLUE,[2350.*s,0.,700.],[100.,2600.,200.],1,8.)?;
            self.tube("Stringer",BLUE,[0.,y,255.],[4800.,100.,125.],0,6.)?;
            for x in POSTS {
                self.tube("Post",BLUE,[x,y,380.],[100.,100.,320.],2,6.)?;
                self.tube("Post stub",BLUE,[x,y,218.],[100.,100.,37.],2,6.)?;
            }
        }
        for x in [-2350.,-1410.,-470.,470.,1410.,2350.] {
            self.tube("Cross RHS 150x100x6",BLUE,[x,0.,255.],[100.,2600.,150.],1,6.)?;
        }
        self.group("02 Leveling feet M30", ["";3])?;
        let hex: Vec<_> = (0..6).map(|i| {
            let a = f64::from(i)*std::f64::consts::PI/3.;
            [27.*a.cos(),27.*a.sin()]
        }).collect();
        for y in [-1350.,1350.] {
            for x in POSTS {
                self.round("Foot plate",BRASS,[x,y,0.],82.,20.,Z)?;
                self.round("Socket",DARK,[x,y,20.],43.,18.,Z)?;
                self.round("M30 stud",STEEL,[x,y,38.],15.,180.,Z)?;
                for (z,h) in [(133.,27.),(172.,26.)] {
                    self.plate("Lock nut",STEEL,[x,y,z],[X,Y],&hex,h)?;
                    self.round("Bore",0,[x,y,z],15.,h,Z)?;
                }
                self.tube("Collar",BLUE,[x,y,172.],[100.,100.,46.],2,8.)?;
                self.block("Flange",BLUE,[x,y,160.],[210.,200.,12.])?;
                self.round("Clearance",0,[x,y,160.],16.,12.,Z)?;
                for d in SIDES {
                    self.plate("Stiffener",BLUE,[x+d*50.,y+5.,172.],[X,Z],&[[0.,0.],[d*48.,0.],[0.,80.]],10.)?;
                    for q in SIDES { self.round("Anchor",STEEL,[x+d*80.,y+q*73.,172.],11.,12.,Z)?; }
                }
            }
        }
        Ok(())
    }

    fn table(&mut self) -> doc::Result<()> {
        self.group("03 Tank support SS304", [""; 3])?;
        for s in SIDES {
            self.tube("Bearer", STEEL, [0.,s*1240.,735.], [4160.,80.,80.], 0, 5.)?;
            for x in [-1900.,-630.,630.,1900.] {
                self.block("Shelf", ORANGE, [x,s*1240.,719.], [140.,120.,16.])?;
                self.block("Cleat", ORANGE, [x,s*1290.,595.], [140.,20.,124.])?;
                self.block("Backing", BLUE, [x,s*1350.,595.], [140.,100.,105.])?;
                self.plate("Rib", ORANGE, [x-6.,s*1280.,719.], [Y,Z], &[[0.,0.],[-s*94.,0.],[0.,-108.]], 12.)?;
                for u in SIDES {
                    self.round("Bolt", STEEL, [x+u*46.,s*1280.,677.], 12.,10.,[0.,-s,0.])?;
                }
            }
        }
        for j in 0..12 {
            let x = -2040. + f64::from(j)*4080./11.;
            self.tube("SHS 80x80x5", 0xdce6ef, [x,0.,735.], [80.,2400.,80.], 1,5.)?;
        }
        self.group("04 Longitudinal guides", [""; 3])?;
        for y in [-1350.,1350.] {
            for (z,l,w,h,c) in [(900.,4800.,100.,12.,DARK),(912.,4760.,66.,11.,STEEL),
                                  (923.,4760.,40.,14.,DARK),(937.,4760.,58.,16.,0xdce6ef)] {
                self.block("Guide",c,[0.,y,z],[l,w,h])?;
            }
            for j in 0..24 {
                self.round("Rail socket", DARK, [-2300.+200.*f64::from(j),y,953.],7.,2.,Z)?;
            }
            for x in [-2390.,2390.] { self.block("Stop",DARK,[x,y,912.],[20.,92.,72.])?; }
        }
        Ok(())
    }

    fn gantry(&mut self) -> doc::Result<()> {
        self.group("05 Uprights", ["bridgeX","",""])?;
        for y in [-1350.,1350.] {
            for x in [-170.,170.] {
                self.block("Runner",STEEL,[x,y,955.],[155.,96.,29.])?;
                for q in SIDES { self.block("Lip",DARK,[x,y+q*44.,927.],[155.,8.,28.])?; }
            }
            self.block("Sole",GOLD,[0.,y,984.],[550.,200.,24.])?;
            self.tube("Tower",GOLD,[0.,y,1008.],[200.,160.,800.],2,16.)?;
            self.block("Crown",BRASS,[0.,y,1808.],[240.,200.,16.])?;
            for q in SIDES {
                self.plate("Gusset", GOLD, [q*100.,y+8.,1008.], [X,Z],
                           &[[0.,0.],[q*154.,0.],[q*154.,28.],[0.,250.]], 16.)?;
                for u in SIDES { self.round("Bolt",DARK,[q*227.,y+u*67.,1008.],15.,14.,Z)?; }
            }
        }
        self.group("06 Bridge", ["bridgeX","",""])?;
        self.tube("Beam 200x200x8",GOLD,[0.,0.,1824.],[200.,2750.,200.],1,8.)?;
        for z in [1858.,1988.] {
            self.block("Seat",BRASS,[106.,0.,z-19.],[12.,2700.,38.])?;
            self.block("Transverse guide",STEEL,[121.,0.,z-13.],[18.,2700.,26.])?;
            for j in 0..17 {
                // Two millimetres of shoe clearance leave the shoe's running surface clear at every Y.
                self.round("Guide fastener",DARK,[130.,-1280.+160.*f64::from(j),z],5.,2.,X)?;
            }
        }
        for s in SIDES {
            self.block("End cap",BRASS,[0.,s*1380.,1824.],[200.,10.,200.])?;
            for x in [-70.,70.] {
                for z in [1854.,1994.] { self.round("Screw",STEEL,[x,s*1385.,z],9.,9.,[0.,s,0.])?; }
            }
        }
        Ok(())
    }

    fn head(&mut self) -> doc::Result<()> {
        self.group("07 Carriage", ["bridgeX","headY",""])?;
        for z in [1858.,1988.] {
            for q in SIDES { self.block("Guide shoe",DARK,[150.,q*83.,z-31.],[36.,106.,62.])?; }
        }
        self.block("Saddle",ORANGE,[183.,0.,1740.],[30.,310.,340.])?;
        self.block("Drive",ORANGE,[84.,0.,2080.],[228.,225.,98.])?;
        self.block("Cover",DARK,[84.,0.,2178.],[228.,225.,12.])?;
        self.block("Drive face",BLUE,[204.,0.,2092.],[12.,166.,66.])?;
        for q in SIDES {
            self.block("Z guide",STEEL,[216.,q*90.,1150.],[36.,40.,930.])?;
            self.block("Slide",DARK,[244.,q*90.,1240.],[20.,46.,555.])?;
            for z in [1780.,1900.,2038.] { self.round("Bolt",STEEL,[198.,q*133.,z],10.,10.,X)?; }
        }
        self.block("Housing",ORANGE,[220.,0.,1150.],[44.,132.,930.])?;
        self.block("Head plate",ORANGE,[268.,0.,1110.],[28.,250.,710.])?;
        for z in [1120.,1325.] {
            self.block("Clamp",ORANGE,[358.,0.,z],[152.,140.,38.])?;
            self.round("Clamp bore",0,[370.,0.,z],41.,38.,Z)?;
            for q in SIDES { self.round("Clamp screw",DARK,[434.,q*51.,z+19.],9.,10.,X)?; }
        }
        self.group("08 Cutting head", ["bridgeX","headY",""])?;
        for (z,r,h,c) in [
            (852.,9.,57.,DARK),(909.,17.,38.,STEEL),(947.,25.,36.,BRASS),(983.,36.,37.,DARK),
            (1020.,44.,100.,0xdce6ef),(1120.,41.,38.,STEEL),(1158.,46.,167.,STEEL),(1325.,41.,38.,STEEL),
            (1363.,53.,28.,DARK),(1391.,44.,26.,BRASS),(1417.,30.,40.,STEEL),(1457.,18.,37.,DARK),
            (1494.,14.,18.,BRASS),(1512.,10.,145.,STEEL),
        ] {
            self.round("Nozzle",c,[370.,0.,z],r,h,Z)?;
        }
        self.block("Elbow",STEEL,[370.,0.,1657.],[28.,28.,22.])?;
        self.round("Feed line",STEEL,[282.,0.,1668.],10.,74.,X)
    }

    fn chain(&mut self) -> doc::Result<()> {
        self.group("09 Cable carrier", ["bridgeX","",""])?;
        for y in [-1180.,-700.,-220.,260.] {
            self.block("Carrier support",DARK,[-107.,y,2024.],[186.,66.,12.])?;
        }
        self.block("Trough",DARK,[-150.,-440.,2036.],[96.,1880.,2.])?;
        self.shifts[1] = "headY";
        self.block("Adapter",DARK,[-150.,0.,2190.],[80.,90.,16.])?;
        self.block("Lug",DARK,[-90.,0.,2178.],[120.,90.,12.])?;
        // Schematic links. The return bend advances half of the head displacement,
        // preserving the combined length of the upper and lower runs.
        for (z,count,span) in [(2038.,37,"1612 mm - headY / 2"),(2206.,30,"1112 mm + headY / 2")] {
            for j in 0..count {
                let mut corner = self.point([-187.5,0.,z]);
                corner[1] = Expr::new(format!("-1112 mm + headY / 2 + ({span}) * {j} / {count}"));
                self.feature("Link", if j%2==0 { DARK } else { 0x151e2b }, FeatureKind::Box {
                    corner, length:mm(75.), width:Expr::new(format!("({span}) / {count} - 1 mm")),
                    height:mm(44.), operation:Operation::NewBody,
                })?;
                if z == 2206. && j % 2 == 0 {
                    let mut base = self.point([-112.5,0.,2228.]);
                    base[1] = Expr::new(format!("-1112 mm + headY / 2 + ({span}) * (2 * {j} + 1) / (2 * {count})"));
                    self.feature("Link pin", STEEL, FeatureKind::Cylinder {
                        base, axis:Dir(X.into()), radius:mm(6.), height:mm(3.), operation:Operation::NewBody,
                    })?;
                }
            }
        }
        self.shifts[1] = "headY / 2";
        for i in 0..8 {
            let point = |r: f64, j: i32| {
                let a = f64::from(j)*std::f64::consts::PI/8.;
                [-r*a.sin(),-r*a.cos()]
            };
            let ring = [point(62.,i),point(106.,i),point(106.,i+1),point(62.,i+1)];
            self.plate("Return bend", if i%2==0 { DARK } else { 0x151e2b }, [-187.5,-1112.,2144.], [Y,Z], &ring, 75.)?;
        }
        Ok(())
    }
}

pub(super) fn build(full: bool) -> doc::Result<Session> {
    let name = if full { "WJM-3520-HD" } else { "WJM-3520-HD Base" };
    let mut a = Assembly { doc:Document::new(name), component:0, shifts:["";3], last_body:String::new() };
    a.base()?;
    if full {
        a.doc.change_param("bridgeX","-300 mm",Some("mm"),Some("Bridge centre X from bed centre"))?;
        a.doc.change_param("headY","260 mm",Some("mm"),Some("Carriage Y from bed centre"))?;
        a.table()?;
        a.gantry()?;
        a.head()?;
        a.chain()?;
    }
    let session = Session::new(a.doc);
    if let Some((param, error)) = session.model.param_errors.iter().next() {
        return Err(DocError::Invalid(format!("{param}: {error}")));
    }
    if let Some((r,e)) = session.model.results.iter().find_map(|r| r.error.as_ref().map(|e| (r,e))) {
        return Err(DocError::Invalid(format!("{}: {e}",r.name)));
    }
    Ok(session)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn editable_waterjet_round_trip() -> Result<(), Box<dyn std::error::Error>> {
        let base = build(false)?;
        assert_eq!(base.model.state().bodies.len(), 132);
        assert_eq!(base.doc.components.len(), 2);
        let full = build(true)?;
        assert_eq!(full.doc.components.len(), 9);
        let bytes = solidcraft_engine::io::write_design_container(&full.doc)?;
        let mut reopened = Session::new(solidcraft_engine::io::read_design(&bytes)?);
        let center = |s: &Session, suffix: &str| {
            s.model.state().bodies.iter().find(|b| b.name.ends_with(suffix)).map(|b| b.body.outline_bounds().center())
        };
        assert_eq!(reopened.model.state().bodies.len(), 472);
        let foot = center(&reopened, "Foot plate").ok_or("foot missing")?;
        let tip = center(&reopened, "Nozzle").ok_or("nozzle missing")?;
        let bend = center(&reopened, "Return bend").ok_or("bend missing")?;
        reopened.doc_mut().change_param("bridgeX", "520 mm", None, None)?;
        reopened.doc_mut().change_param("headY", "-480 mm", None, None)?;
        reopened.refresh();
        assert_eq!(reopened.model.state().bodies.len(), 472);
        assert!(reopened.model.param_errors.is_empty());
        assert!(reopened.model.results.iter().all(|r| r.error.is_none()));
        assert_eq!(center(&reopened, "Foot plate"), Some(foot));
        let travel = center(&reopened, "Nozzle").ok_or("nozzle missing")? - tip;
        assert!((travel.x - 820.).abs() < 1e-6 && (travel.y + 740.).abs() < 1e-6);
        let delta = center(&reopened, "Return bend").ok_or("bend missing")? - bend;
        assert!((delta.x - 820.).abs() < 1e-6 && (delta.y + 370.).abs() < 1e-6);
        Ok(())
    }
}
