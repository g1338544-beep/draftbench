//! The CAM simulation on the 2D page: the program played back (the tool moving along it, the
//! line being run, its position, feed and speed), the stock cut as it goes seen from above (a
//! bar for a lathe), alarms for cuts into the part and rapids into material, and a 3D view of the
//! stock with the tool and its holder.

use egui::{Color32, Pos2, Rect, Stroke, pos2, vec2};
use serde_json::{Value, json};
use solidcraft_engine::doc::cam_sim::{self, Bar, Cutter, Sim, SimKind, Stock};
use solidcraft_engine::doc::cam_tools::CamTool;
use solidcraft_engine::doc::cam2d::{self, CamKind, Outline};
use solidcraft_engine::geom::Vec2;

use crate::SolveApp;
use crate::i18n::tr_label;

type PickLoop=Vec<[f64;3]>;
fn typed_depth(s:&str)->Option<f64>{
    let s=s.trim();
    if s.is_empty() || !s.bytes().all(|v|v.is_ascii_digit()||matches!(v,b'.'|b',')){return None;}
    s.replace(',',".").parse::<f64>().ok().filter(|v|v.is_finite()&&*v>0.&&*v<=1000.)
}

impl Pick3{
    fn face_at(&self,eye:[f32;3],dir:[f32;3])->Option<(usize,u32)>{
        let sub=|a:[f32;3],b:[f32;3]|[a[0]-b[0],a[1]-b[1],a[2]-b[2]];
        let mut near=f32::INFINITY;
        let mut found=None;
        for (i,t) in self.tris.iter().enumerate(){
            let a=sub(t[1],t[0]);let b=sub(t[2],t[0]);
            let h=sr_cross(dir,b);let det=sr_dot(a,h);
            if det.abs()<1e-9{continue;}
            let delta=sub(eye,t[0]);let u=sr_dot(delta,h)/det;
            if !(-1e-5..=1.00001).contains(&u){continue;}
            let cross=sr_cross(delta,a);let v=sr_dot(dir,cross)/det;
            if v< -1e-5 || u+v>1.00001{continue;}
            let distance=sr_dot(b,cross)/det;
            if distance>0. && distance<near{near=distance;found=self.faces[i];}
        }
        found
    }
    // Only boundary edges of the selected B-rep face survive. Internal tessellation
    // edges appear twice and cannot become milling boundaries.
    fn outline(&self,face:(usize,u32),edge:bool)->Result<Vec<PickLoop>,&'static str>{
        use std::collections::{BTreeMap,BTreeSet};
        let key=|p:[f32;3]|p.map(|v|(v as f64*100000.).round() as i64);
        let mut boundary=BTreeSet::new();
        for (t,id) in self.tris.iter().zip(&self.faces){
            if *id!=Some(face){continue;}
            let [a,b,c]=*t;
            let nz=(b[0]-a[0])*(c[1]-a[1])-(c[0]-a[0])*(b[1]-a[1]);
            if !edge && nz< -1e-7{return Err("Face not accessible from +Z. Reorient the part.");}
            for k in 0..3{
                let (a,b)=(key(t[k]),key(t[(k+1)%3]));
                if a==b{continue;}
                let e=(a.min(b),a.max(b));
                if !boundary.insert(e){boundary.remove(&e);}
            }
        }
        let mut graph=BTreeMap::<_,Vec<_>>::new();
        for (a,b) in boundary {graph.entry(a).or_default().push(b);graph.entry(b).or_default().push(a);}
        if graph.is_empty() || graph.values().any(|v|v.len()!=2){return Err("No unambiguous closed loop.");}
        let mut loops=vec![];
        while let Some(&start)=graph.keys().next(){
            let (mut prev,mut cur)=(start,start);
            let mut poly=vec![];
            loop{
                let side=graph.remove(&cur).ok_or("Broken edge chain")?;
                poly.push(cur.map(|v|v as f64/100000.));
                let next=if side[0]==prev{side[1]}else{side[0]};
                if next==start{break;}
                prev=cur;cur=next;
            }
            let area=poly.iter().zip(poly.iter().cycle().skip(1)).map(|(a,b)|a[0]*b[1]-a[1]*b[0]).sum::<f64>().abs();
            if poly.len()<3 || area<0.0001 || poly.len()>10000{return Err("No usable XY region. Reorient or choose another face.");}
            loops.push((area,poly));
        }
        loops.sort_by(|a,b|b.0.total_cmp(&a.0));
        let outer=cam2d::Outline::Polygon(loops[0].1.iter().map(|p|Vec2::new(p[0],p[1])).collect());
        if !edge && loops.iter().skip(1).any(|(_,poly)|poly.iter().any(|p|!outer.contains(Vec2::new(p[0],p[1])))){
            return Err("Overlapping or disconnected projections. Select an edge loop.");
        }
        Ok(loops.into_iter().map(|(_,p)|p).collect())
    }
}

struct PathView {
    moves: Vec<([f64;3],[f64;3],bool,u32)>,
    index: usize,

}
pub(crate) fn selected_hold(app:&SolveApp)->&'static str{
    match app.draft2d.cam_hold {
        Hold::Clamps => return "clamps",
        Hold::Vise => return "vise",
        Hold::Auto => {}
    }
    let page = &app.session.doc.draft2d;
    let stock = page.stock_or_default();
    let model = page.cam.iter().any(|o| o.enabled && (o.kind.is_3d() || (o.kind==CamKind::Face && o.ids.is_empty())));
    let through = page.cam.iter().any(|o| o.enabled && o.kind==CamKind::Profile && o.depth>0.6);
    if !model && !through { return "vise"; }
    if !stock.fixed && stock.bottom>=3. { return "vise"; }
    let fresh;
    let surface = if model {
        if let Some(map) = app.draft2d.sim.as_ref().and_then(|s|s.part.as_ref()) {
            Some(map)
        } else {
            fresh = solidcraft_engine::cmd::cam2d::surface_map(&app.session);
            fresh.as_ref()
        }
    } else { None };
    if cam2d::part_box(page,&page.cam,surface).is_some_and(|part| -part.height-stock.around(&part).bottom>=3.) {
        "vise"
    } else { "clamps" }
}
fn path_view(app:&mut SolveApp,only:Option<usize>)->Result<PathView,String>{
    let hold=selected_hold(app);
    let mut preview=app.session.scratch();
    if let Some(i)=only{
        let ops=&mut std::sync::Arc::make_mut(&mut preview.doc).draft2d.cam;
        if i>=ops.len(){return Err("Operation missing".into());}
        for (k,o) in ops.iter_mut().enumerate(){o.enabled=k==i;}
    }
    let r=preview.execute("cam.gcode",&json!({"hold":hold})).map_err(|e|e.to_string())?;
    let code=r["gcode"].as_str().ok_or("Missing path")?;
    let sim=cam_sim::read(code,SimKind::Mill,&app.session.doc.draft2d.machine_or_default());
    if sim.truncated{return Err("Incomplete preview".into());}
    let mut zero=[0.;3];
    for (i,z) in zero.iter_mut().enumerate(){*z=r["zero"][i].as_f64().filter(|v|v.is_finite()).ok_or("Missing origin")?;}
    let world=|a:[f64;3]| [0,1,2].map(|i|a[i]+zero[i]);
    let moves:Vec<_>=sim.segs.iter().map(|q|(world(q.a),world(q.b),q.rapid,q.tool)).collect();
    let index=moves.iter().position(|q|!q.2 && ((q.1[0]-q.0[0]).abs()+(q.1[1]-q.0[1]).abs()>0.01)).or_else(||moves.iter().rposition(|q|!q.2)).ok_or("No feed moves")?;
    Ok(PathView{moves,index})
}
pub struct Pick3 {
    strategy:usize, cycle:usize, q:f64, paths:bool, tool:bool, rapids:bool,
    path:Option<PathView>,mill:Option<u32>,inside:String,
    faces:Vec<Option<(usize,u32)>>,
    loops:Vec<Vec<PickLoop>>,
    pub(crate) pane:usize, stock_view:bool, rough:Option<u32>,drill:Option<u32>,walls:bool,compare_angles:bool,rest:bool,reselect:Option<usize>,
    mode:u8,
    input:String,
    tris: Vec<[[f32;3];3]>,
    holes: Vec<([f64;3],f64,bool)>,
    area: bool,
    depth:f64,
    spacing:f64,
    message:String,
}

// Fit only closed, round, vertical-wall rims at the top plane. Candidates
// must still be selected by the operator. Never derive depth from a rim.
fn rims(tris:&[[[f32;3];3]])->Vec<([f64;3],f64,bool)> {
    use std::collections::{BTreeMap,BTreeSet};
    let mut graph=BTreeMap::<(i64,i64),BTreeSet<(i64,i64)>>::new();
    let key=|p:[f32;3]|((p[0] as f64*10000.).round() as i64,(p[1] as f64*10000.).round() as i64);
    for tri in tris {
        for k in 0..3 {
            let (a,b,c)=(tri[k],tri[(k+1)%3],tri[(k+2)%3]);
            if a[2].abs()>0.001 || b[2].abs()>0.001 || c[2]>=-0.001 {continue;}
            let (x,y)=(b[0]-a[0],b[1]-a[1]);
            if ((c[0]-a[0])*y-(c[1]-a[1])*x).abs()>0.001*x.hypot(y){continue;}
            let (u,v)=(key(a),key(b));
            if u!=v {graph.entry(u).or_default().insert(v);graph.entry(v).or_default().insert(u);}
        }
    }
    let mut out=vec![];
    while let Some(&seed)=graph.keys().next(){
        let mut stack=vec![seed];let mut pts=vec![];let mut closed=true;
        while let Some(p)=stack.pop(){
            if let Some(edges)=graph.remove(&p){
                closed &= edges.len()==2;stack.extend(edges);
                pts.push(Vec2::new(p.0 as f64/10000.,p.1 as f64/10000.));
            }
        }
        if !closed||pts.len()<10{continue;}
        let a=pts[0];
        let Some(&b)=pts.iter().max_by(|x,y|a.dist(**x).total_cmp(&a.dist(**y))) else{continue;};
        let u=b-a;
        let Some(&c)=pts.iter().max_by(|x,y|u.cross(**x-a).abs().total_cmp(&u.cross(**y-a).abs()))else{continue;};
        let v=c-a;let det=2.*u.cross(v);
        if det.abs()<1e-8{continue;}
        let center=a+Vec2::new(u.dot(u)*v.y-v.dot(v)*u.y,v.dot(v)*u.x-u.dot(u)*v.x)*(1./det);
        let r=center.dist(a);
        if r<0.05||pts.iter().any(|p|(center.dist(*p)-r).abs()>0.002){continue;}
        out.push(([center.x,center.y,0.],(r*200.).round()/100.,false));
    }
    out
}

pub fn start_manual3(app:&mut SolveApp)->Result<(),String>{
    if let Some(mat)=app.session.doc.draft2d.material{app.draft2d.cam_material=mat;}
    let mut tris=Vec::new();
    let mut faces=Vec::new();
    let mut top=f64::NEG_INFINITY;
    for (body,b) in app.session.world_state().bodies.iter().filter(|b|app.session.body_visible(&b.name)).enumerate(){
        let mesh=b.body.display_mesh(0.02).map_err(|_|"Cannot mesh visible body")?;
        for (i,face) in mesh.triangles.iter().enumerate(){
            faces.push(mesh.tri_face.get(i).map(|id|(body,*id)));
            let mut t=[[0_f32;3];3];
            for (i,&idx) in face.iter().enumerate(){
                let p=mesh.positions.get(idx as usize).ok_or("Bad triangle")?;
                top=top.max(p.z);t[i]=[p.x as f32,p.y as f32,p.z as f32];
            }
            if tris.len()>=1_000_000{return Err("Model too large for interactive picking".into());}
            tris.push(t);
        }
    }
    if tris.is_empty(){return Err("Open a solid first".into());}
    for t in &mut tris{for p in t{p[2]-=top as f32;}}
    let mut holes=rims(&tris);
    let full:Vec<_>=tris.iter().map(|t|t.map(|v|v.map(f64::from))).collect();
    let map=solidcraft_engine::doc::cam3d::SurfaceMap::from_triangles(&full,0.25).ok_or("Invalid top projection")?;
    drop(full);
    setup_map(app,map)?;
    let st=app.draft2d.sim.as_mut().ok_or("No view")?;
    if let Some(m)=&st.part {
        holes.retain(|(p,_,_)|{
            let i=((p[0]-m.lo.x)/m.cell).round() as usize;
            let j=((p[1]-m.lo.y)/m.cell).round() as usize;
            i<m.nx&&j<m.ny&&m.z[j*m.nx+i].is_none_or(|h|h< -0.01)
        });
    }
    st.yaw=14.;st.pitch=62.;st.zoom=1.5;
    st.manual=Some(Pick3{pane:0,stock_view:false,rough:None,drill:None,walls:true,compare_angles:true,rest:false,reselect:None,strategy:0,cycle:0,q:1.,paths:true,tool:true,rapids:true,path:None,mill:None,inside:String::new(),tris,holes,faces,loops:vec![],mode:0,input:String::new(),area:false,depth:0.,spacing:0.3,message:String::new()});
    Ok(())
}

fn workbar(app:&mut SolveApp,ui:&mut egui::Ui,bar:Rect){
    use solidcraft_engine::doc::cam_tools::ToolType;
    let Some(st)=app.draft2d.sim.as_mut()else{return;};
    let Some(m)=st.manual.as_mut()else{return;};
    let mut pane=m.pane;
    let Some(map)=st.part.as_ref()else{return;};
    let part=cam2d::PartBox{lo:map.lo,hi:map.lo+map.size,height:-map.floor};
    let raw=app.session.doc.draft2d.stock_or_default();
    let b=raw.around(&part);
    let size=b.size();
    let ok=size[0]+1e-6>=map.size.x && size[1]+1e-6>=map.size.y && b.bottom<=map.floor+1e-6;
    let old_hold=app.draft2d.cam_hold;
    let old_tools=app.session.doc.draft2d.tools.clone();
    let mut auto=None;
    ui.painter().rect_filled(bar,6.,Color32::from_rgb(22,36,56));
    let mut line=ui.new_child(egui::UiBuilder::new().max_rect(bar.shrink(6.)));
    line.horizontal(|ui|{
        ui.visuals_mut().override_text_color=Some(Color32::WHITE);
        ui.visuals_mut().widgets.inactive.weak_bg_fill=Color32::from_rgb(46,71,98);
        ui.visuals_mut().selection.bg_fill=Color32::from_rgb(0,119,134);
        for (i,label) in [(1,"Stock"),(2,"Tools"),(3,"Auto CAM 3D"),(0,"Manual"),(4,"Operations")]{
            if ui.add_sized([if i==3{116.}else{86.},27.],egui::Button::selectable(pane==i,tr_label(label))).clicked(){
                pane=if pane==i{0}else{i};
                if pane==2{app.draft2d.cam_lib_open=true;}
            }
        }
        ui.checkbox(&mut m.stock_view,tr_label("Blank"));
        ui.colored_label(if ok{Color32::LIGHT_GREEN}else{Color32::LIGHT_RED},format!("Stock {:.2} × {:.2} × {:.2} mm",size[0],size[1],size[2]));
        ui.label(format!("{} selected",if m.area{m.loops.len()}else{m.holes.iter().filter(|h|h.2).count()}));
    });
    let mut show=true;
    let mut pick_tool=None;
    let mut set_rough=m.rough;
    let mut set_ball=m.mill;
    let mut set_drill=m.drill;
    let mut compare_angles=m.compare_angles;
    let mut rest=m.rest;
    let mut walls=m.walls;
    let mut modify=None;
    let mut remove=None;
    let mut toggle=None;
    let mut up=None;
    let mut apply_stock=None;
    let old_material=app.session.doc.draft2d.material;
    let mut chosen_material=app.draft2d.cam_material;
    let mut show_tool=None;
    let tool_list=app.session.doc.draft2d.tool_library();
    let mut stock=raw.clone();
    let mut notice=String::new();
    let region_count=m.loops.len();
    let mut next_edit=m.reselect;
    if pane!=0{
        let title=match pane{1=>"Stock & workholding",2=>"Tool setup",3=>"Auto CAM 3D",_=>"Operation manager"};
        egui::Window::new(tr_label(title)).id(egui::Id::new(("cam_workbar",pane))).open(&mut show)
        .default_pos(bar.left_bottom()+vec2(8.,12.)).default_width(420.).max_height((ui.ctx().content_rect().height()-bar.bottom()-40.).max(230.)).vscroll(true).show(ui.ctx(),|ui|{
            if let Some(family)=chosen_material.preview_family(){
                ui.label(format!("{} • {} family preview only",chosen_material.label(),family));
                ui.small(tr_label("Verify RPM and feeds. Existing operations keep their settings."));
            }
            if pane==1{
                ui.strong(format!("Part   {:.2} × {:.2} × {:.2} mm",part.hi.x-part.lo.x,part.hi.y-part.lo.y,part.height));
                ui.horizontal(|ui|{
                    ui.label(tr_label("Material"));
                    egui::ComboBox::from_id_salt("stock_material").width(224.).height(330.).selected_text(chosen_material.label()).show_ui(ui,|ui|{
                        for mat in cam2d::Material::ALL{
                            if matches!(mat,cam2d::Material::Epoxy|cam2d::Material::Wood|cam2d::Material::Plastic){ui.separator();}
                            ui.selectable_value(&mut chosen_material,mat,mat.label());
                        }
                    });
                });
                ui.horizontal(|ui|{
                    ui.selectable_value(&mut app.draft2d.cam_hold,Hold::Auto,tr_label("Auto grip"));
                    ui.selectable_value(&mut app.draft2d.cam_hold,Hold::Vise,tr_label("Vise"));
                    ui.selectable_value(&mut app.draft2d.cam_hold,Hold::Clamps,tr_label("Clamps"));
                });
                ui.separator();
                ui.horizontal(|ui|{
                    ui.selectable_value(&mut stock.fixed,false,tr_label("Part + allowance"));
                    if ui.selectable_value(&mut stock.fixed,true,tr_label("Fixed size")).clicked() && !raw.fixed{stock.size=size;}
                });
                let field=|ui:&mut egui::Ui,label:&str,x:&mut f64,lo:f64,hi:f64|{
                    ui.horizontal(|ui|{ui.add_sized([150.,22.],egui::Label::new(tr_label(label)));ui.add(egui::DragValue::new(x).speed(0.1).range(lo..=hi).suffix(" mm"));});
                };
                if stock.fixed{
                    for (v,label) in stock.size.iter_mut().zip(["Length X","Width Y","Height Z"]){field(ui,label,v,1.,5000.);}
                }else{
                    field(ui,"Per side (X / Y)",&mut stock.side,0.,100.);
                    field(ui,"Below / grip",&mut stock.bottom,0.,200.);
                    field(ui,"Round up",&mut stock.round,0.,100.);
                }
                field(ui,"Top / facing",&mut stock.top,0.,50.);
                if stock!=raw{
                    let mut val=json!({"fixed":stock.fixed,"side":stock.side,"top":stock.top,"bottom":stock.bottom,"round":stock.round});
                    if stock.fixed{val["size"]=json!(stock.size);}
                    apply_stock=Some(val);
                }
                let extra=[(size[0]-part.hi.x+part.lo.x)/2.,(size[1]-part.hi.y+part.lo.y)/2.,-b.bottom-part.height];
                ui.label(format!("Actual per side X {:.2}    Y {:.2}    Below {:.2} mm",extra[0],extra[1],extra[2]));
                if !ok{ui.colored_label(Color32::RED,tr_label("Stock too small. Check all axes and top allowance."));}
                ui.small(tr_label("Check actual blank, saw variation, facing and jaw engagement. No automatic grip approval."));
            }
            if pane==2 || pane==3{
                for (label,slot,kind) in [("Rough",&mut set_rough,ToolType::FlatMill),("Finish",&mut set_ball,ToolType::BallMill),("Drill",&mut set_drill,ToolType::Drill)]{
                    ui.horizontal(|ui|{
                        ui.add_sized([65.,22.],egui::Label::new(tr_label(label)));
                        let now=slot.and_then(|n|tool_list.iter().find(|t|t.number==n)).map_or(tr_label("Auto match").to_string(),|t|format!("T{}   Ø{}   L{}",t.number,t.diameter,t.stickout));
                        egui::ComboBox::from_id_salt(label).selected_text(now).width(192.).show_ui(ui,|ui|{
                            ui.selectable_value(slot,None,tr_label("Auto match"));
                            for t in tool_list.iter().filter(|t|t.kind==kind){
                                if ui.selectable_value(slot,Some(t.number),format!("T{}   Ø{}   L{}",t.number,t.diameter,t.stickout)).clicked(){pick_tool=Some(t.number);}
                            }
                        });
                        if let Some(n)=*slot && ui.button(tr_label("Inspect")).clicked(){pick_tool=Some(n);show_tool=Some(2);}
                    });
                }
                if let Some(n)=pick_tool{app.draft2d.cam_tool_sel=Some(n);app.draft2d.cam_lib_open=true;}
                if pane==2{
                    if let Some(t)=tool_list.iter().find(|t|Some(t.number)==app.draft2d.cam_tool_sel){
                        ui.horizontal(|ui|{assembly_picture(ui,t);ui.vertical(|ui|{
                            ui.strong(format!("T{}   {}",t.number,t.kind.label()));
                            ui.label(format!("Ø{}   /   R{}",t.diameter,t.corner_radius));
                            ui.label(format!("Flute {}   Stick-out {} mm",t.flute_length,t.stickout));
                            ui.label(format!("Holder Ø{} × {}",t.holder_diameter,t.holder_length));
                        });});
                    }
                    crate::draft2d_ui::library_ui(app,ui);
                }else{
                    ui.separator();
                    ui.label(tr_label("Auto plans milling. Select holes in Manual for drilling."));
                    ui.checkbox(&mut compare_angles,tr_label("Compare X / Y / 45 / 135 deg (estimate)"));
                    ui.checkbox(&mut walls,tr_label("Waterline walls"));
                    let allow_rest=!cfg!(target_arch="wasm32") || (part.hi.x-part.lo.x)*(part.hi.y-part.lo.y)<5000.;
                    if !allow_rest{rest=false;}
                    ui.add_enabled(allow_rest,egui::Checkbox::new(&mut rest,"Rest machining (extra calculation)"));
                    if !allow_rest{ui.small(tr_label("Large web model: use desktop for rest machining."));}
                    ui.add(egui::DragValue::new(&mut app.draft2d.finish_spacing).range(0.02..=5.).speed(0.01).prefix("Finish spacing  ").suffix(" mm"));
                    if !ok {ui.colored_label(Color32::RED,tr_label("Stock too small"));}
                    let exists=!app.session.doc.draft2d.cam.is_empty();
                    if ui.add_enabled(ok,egui::Button::new(tr_label(if exists{"Append Auto plan"}else{"Generate Auto plan"}))).clicked(){auto=Some(exists);}
                    if exists && ui.add_enabled(ok,egui::Button::new(tr_label("Replace existing plan"))).clicked(){auto=Some(false);}
                    ui.small(tr_label("Plan first. Review operations, then Check & simulate 3D."));
                }
            }
            if pane==4{
                ui.label(tr_label("Reselect replaces boundaries only. Tools and feeds stay unchanged."));
                for (i,op) in app.session.doc.draft2d.cam.iter().enumerate(){
                    ui.horizontal_wrapped(|ui|{
                        let mut en=op.enabled;
                        if ui.checkbox(&mut en,format!("{}   T{}  {}",i+1,op.tool,op.name)).changed(){toggle=Some((i,en));}
                        if op.kind.is_3d() && ui.small_button(tr_label("Reselect")).clicked(){next_edit=Some(i);modify=Some((op.kind,op.tool,op.spiral,op.angle));}
                        if i>0 && ui.small_button(tr_label("Up")).clicked(){up=Some(i);}
                        if ui.small_button(tr_label("Remove")).clicked(){remove=Some(i);}
                    });
                }
                ui.label(format!("Selected regions: {region_count}"));
            }
        });
    }
    if let Some(val)=apply_stock && let Err(e)=app.run("cam.stock",val){notice=e;}
    if let Some((index,enabled))=toggle && let Err(e)=app.run("cam.edit",json!({"index":index,"enabled":enabled})){notice=e;}
    if let Some(index)=remove && let Err(e)=app.run("cam.remove",json!({"index":index})){notice=e;}
    if let Some(index)=up && let Err(e)=app.run("cam.edit",json!({"index":index,"move_to":index-1})){notice=e;}
    let invalid=chosen_material!=app.draft2d.cam_material || old_material!=app.session.doc.draft2d.material || raw!=app.session.doc.draft2d.stock_or_default() || old_tools!=app.session.doc.draft2d.tools || old_hold!=app.draft2d.cam_hold || remove.is_some() || toggle.is_some() || up.is_some();
    if pane==2 && let Some(mat)=app.session.doc.draft2d.material && Some(mat)!=old_material{chosen_material=mat;}
    if pane==1 && app.draft2d.cam_material!=chosen_material && let Err(e)=app.run("cam.machine",json!({"material":chosen_material})){notice=e;chosen_material=app.draft2d.cam_material;}
    app.draft2d.cam_material=chosen_material;
    if let Some(append)=auto{
        let mut params=json!({"compare_angles":compare_angles,"material":chosen_material,"stepover":app.draft2d.finish_spacing,"rest":rest,"waterline":walls,"include_holes":false,"append_plan":append});
        if let Some(n)=set_ball{params["finish_tool"]=json!(n);}
        if let Some(n)=set_rough{params["rough_tool"]=json!(n);}
        match app.run("cam.auto3d",params){
            Ok(_)=>{pane=4;notice="Plan ready. Review before simulation.".into();}
            Err(e)=>notice=e
        }
    }
    let invalid=invalid || auto.is_some();
    if invalid{
        app.draft2d.cam_code=None;app.draft2d.cam_paths=None;app.draft2d.cam_checks.clear();app.draft2d.cam_setup.clear();
    }
    if let Some(st)=app.draft2d.sim.as_mut() && let Some(m)=st.manual.as_mut(){
        if invalid{m.path=None;next_edit=None;st.tools=app.session.doc.draft2d.tool_library();}
        m.rough=set_rough;m.mill=set_ball;m.drill=set_drill;m.rest=rest;m.walls=walls;m.compare_angles=compare_angles;
        m.reselect=next_edit;
        if let Some((kind,n,spiral,angle))=modify{
            m.area=true;m.mode=1;m.loops.clear();st.picked.clear();
            m.strategy=match kind{CamKind::Waterline3d=>5,CamKind::Rough3d=>if spiral{8}else{6},_=>if spiral{4}else if angle==90.{1}else{0}};
            if kind==CamKind::Rough3d{m.rough=Some(n);}else{m.mill=Some(n);}
            show=false;
            notice="Click new faces or closed edges, then Apply area.".into();
        }
        if !notice.is_empty(){m.message=notice;}
        m.pane=if show{show_tool.unwrap_or(pane)}else{0};
    }
}

fn pick_controls(app:&mut SolveApp,ui:&mut egui::Ui,panel:Rect){
    let Some(st)=app.draft2d.sim.as_mut()else{return;};
    let Some(m)=st.manual.as_mut()else{return;};
    let mut action=0;
    let mut single=None;
    let ops=&app.session.doc.draft2d.cam;
    let mut child=ui.new_child(egui::UiBuilder::new().max_rect(panel));
    egui::Frame::new().fill(Color32::from_rgb(22,36,56)).inner_margin(14.).corner_radius(8.).show(&mut child,|ui|{
        ui.set_min_width((panel.width()-28.).max(100.));
        ui.visuals_mut().selection.bg_fill=Color32::from_rgb(0,112,122);
        ui.visuals_mut().extreme_bg_color=Color32::from_rgb(43,67,94);
        ui.visuals_mut().widgets.active.weak_bg_fill=Color32::from_rgb(0,112,122);
        ui.visuals_mut().override_text_color=Some(Color32::WHITE);
        ui.visuals_mut().widgets.inactive.weak_bg_fill=Color32::from_rgb(48,72,98);
        ui.visuals_mut().widgets.hovered.weak_bg_fill=Color32::from_rgb(23,118,143);
        ui.spacing_mut().item_spacing.y=5.;
        egui::ScrollArea::vertical().max_height((panel.height()-30.).max(100.)).show(ui,|ui|{
        ui.set_min_width((panel.width()-46.).max(100.));
        ui.heading(tr_label("CAM   /   3D"));
        if let Some(i)=m.reselect{
            ui.horizontal(|ui|{ui.label(format!("Reselect OP {}",i+1));if ui.small_button(tr_label("Cancel")).clicked(){m.reselect=None;m.loops.clear();}});
        }
        ui.horizontal(|ui|{
            if ui.selectable_value(&mut m.area,false,tr_label("Drill holes")).clicked(){st.picked.clear();}
            ui.selectable_value(&mut m.area,true,tr_label("Local mill"));
        });
        if m.area{
            let old=m.mode;
            ui.horizontal(|ui|{
                ui.selectable_value(&mut m.mode,0,tr_label("Box"));
                ui.selectable_value(&mut m.mode,1,tr_label("Face"));
                ui.selectable_value(&mut m.mode,2,tr_label("Edge loop"));
            });
            if old!=m.mode {st.picked.clear();if old==0 || m.mode==0{m.loops.clear();}m.message.clear();}
        }else{m.loops.clear();}
        st.picking=m.area && m.mode==0;
        let count=m.holes.iter().filter(|x|x.2).count();
        if m.area{
            if m.mode==0{ui.label(format!("Pick opposite corners on the part  {}/2",st.picked.len()));}
            else if m.loops.is_empty(){ui.label(if m.mode==1{"Click faces • click again to remove"}else{"Click an edge of a closed loop"});}
            else{ui.label(format!("{} regions   /   {} exclusions",m.loops.len(),m.loops.iter().map(|r|r.len()-1).sum::<usize>()));}
            let names=["Linear X","Linear Y","Diagonal 45°","Diagonal 135°","Spiral in","Waterline Z","Rough X","Rough Y","Rough spiral"];
            ui.horizontal(|ui|{
                egui::ComboBox::from_id_salt("mill_style").width(130.).selected_text(tr_label(names[m.strategy])).show_ui(ui,|ui|{
                    for (i,name) in names.iter().enumerate(){ui.selectable_value(&mut m.strategy,i,tr_label(name));}
                });
                if m.strategy<6{ui.label(tr_label(if m.strategy==5{"Z step"}else{"Step"}));ui.add(egui::DragValue::new(&mut m.spacing).range(0.02..=5.).speed(0.01).suffix(" mm"));}else{ui.label(tr_label("Auto flat mill"));}});
        }else{
            ui.label(format!("Click rings on top   •   {} of {} selected",count,m.holes.len()));
            ui.horizontal(|ui|{
                ui.label(tr_label("Depth from top"));
                ui.add(egui::TextEdit::singleline(&mut m.input).hint_text("e.g. 4.25").desired_width(90.).char_limit(16));
                ui.label(tr_label("mm"));
            });
            ui.horizontal(|ui|{for x in [2.,4.,6.,8.]{if ui.selectable_label(typed_depth(&m.input)==Some(x),format!("{x} mm")).clicked(){m.input=x.to_string();}}});
            m.depth=typed_depth(&m.input).unwrap_or(0.);
            if m.depth==0. && !m.input.is_empty(){ui.colored_label(Color32::LIGHT_RED,tr_label("Enter a depth above 0 up to 1000 mm"));}
        }
        if !m.area{ui.horizontal(|ui|{
            ui.selectable_value(&mut m.cycle,0,"G81");
            ui.selectable_value(&mut m.cycle,1,"G83");
            ui.selectable_value(&mut m.cycle,2,tr_label("Spot"));
            if m.cycle==1{ui.label("Q");ui.add(egui::DragValue::new(&mut m.q).range(0.05..=100.).speed(0.05).suffix(" mm"));}
        });}
        if m.area && m.strategy<6{
            ui.horizontal(|ui|{
                egui::ComboBox::from_id_salt("finish_mill").width(118.).selected_text(m.mill.map_or(tr_label("Auto ball").into(),|n|format!("T{n} Ball"))).show_ui(ui,|ui|{
                    ui.selectable_value(&mut m.mill,None,tr_label("Auto ball"));
                    for t in st.tools.iter().filter(|t|t.kind==solidcraft_engine::doc::cam_tools::ToolType::BallMill){
                        ui.selectable_value(&mut m.mill,Some(t.number),format!("T{} Ball R{}",t.number,t.diameter/2.));
                    }
                });
                ui.label(tr_label("Inside R"));
                ui.add(egui::TextEdit::singleline(&mut m.inside).desired_width(46.).hint_text("mm"));
            });
            if let Some(t)=st.tools.iter().filter(|t|t.kind==solidcraft_engine::doc::cam_tools::ToolType::BallMill&&m.mill.is_none_or(|n|n==t.number)).min_by(|a,b|(a.diameter-6.).abs().total_cmp(&(b.diameter-6.).abs())){
                let r=t.diameter/2.;
                if typed_depth(&m.inside).is_some_and(|x|x<r){ui.colored_label(Color32::GOLD,format!("Ball R{r}: stock will remain in corner"));}
            }
        }
        if ui.add_enabled(if m.area{if m.mode==0{st.picked.len()==2}else{!m.loops.is_empty()}}else{count>0&&m.depth>0.},egui::Button::new(tr_label(if m.reselect.is_some(){"Apply area"}else if m.area{"Add local milling"}else if m.cycle==2{"Add spot drilling"}else{"Add selected drilling"})).min_size(vec2(200.,30.))).clicked(){action=1;}
        if !m.loops.is_empty() && ui.small_button(tr_label("Undo last region")).clicked(){m.loops.pop();}
        if ui.small_button(tr_label("Clear selection")).clicked(){st.picked.clear();m.loops.clear();for h in &mut m.holes{h.2=false;}}
        ui.separator();ui.colored_label(Color32::LIGHT_BLUE,tr_label("Operations   /   append"));
        let top=app.session.doc.draft2d.stock_or_default().top;
        if ui.button(format!("Face only   /   Top {top:.2} mm")).on_hover_text(tr_label("Face entire stock to Z0. Disable other operations without deleting them.")).clicked(){action=4;}
        ui.small(tr_label("Click a row for its path + tool"));
        for (i,op) in ops.iter().enumerate().filter(|(_,o)|o.enabled){
            if ui.small_button(format!("{}   T{}   {}",i+1,op.tool,op.name)).clicked(){single=Some(i);action=5;}
        }
        if ui.add_enabled(ops.iter().any(|o|o.enabled),egui::Button::new(tr_label("Preview enabled paths"))).clicked(){action=5;}
        if ui.add_enabled(ops.iter().any(|o|o.enabled),egui::Button::new(tr_label("Check & simulate 3D")).min_size(vec2(200.,32.))).clicked(){action=2;}
        ui.colored_label(Color32::from_rgb(255,191,98),tr_label("Verify setup before machining"));
        ui.horizontal(|ui|{
                ui.checkbox(&mut m.paths,tr_label("Paths"));
                ui.checkbox(&mut m.rapids,tr_label("Rapids"));
                ui.checkbox(&mut m.tool,tr_label("Tool"));
            });
        if let Some(v)=&mut m.path{
            ui.horizontal(|ui|{
                ui.add(egui::Slider::new(&mut v.index,0..=v.moves.len()-1).text("Move"));
            });
            let (_,b,rapid,t)=v.moves[v.index];
            ui.label(format!("T{t}   {}   Z {:.2} mm",if rapid{"Rapid"}else{"Feed"},b[2]));
        }
        ui.label(&m.message);
        if ui.button(tr_label("Close")).clicked(){action=3;}
        });
    });
    if action==3{app.draft2d.sim=None;return;}
    if matches!(action,1|2) && let Some(map)=st.part.as_ref(){
        let part=cam2d::PartBox{lo:map.lo,hi:map.lo+map.size,height:-map.floor};
        let b=app.session.doc.draft2d.stock_or_default().around(&part);
        if b.size()[0]+1e-6<map.size.x || b.size()[1]+1e-6<map.size.y || b.bottom>map.floor+1e-6{
            m.message="Stock too small. Check Stock dimensions.".into();return;
        }
    }
    if matches!(action,4|5){
        let result=if action==4{
            app.run("cam.face_only",json!({})).map(|_|())
        }else{Ok(())};
        if action==4 && result.is_ok(){app.draft2d.cam_code=None;app.draft2d.cam_paths=None;app.draft2d.cam_checks.clear();app.draft2d.cam_setup.clear();}
        let view=result.and_then(|_|path_view(app,single));
        let page=&app.session.doc.draft2d;
        if let Some(st)=app.draft2d.sim.as_mut() && let Some(m)=st.manual.as_mut(){
            st.tools=page.tool_library();
            st.diameters=page.cam.iter().map(|o|(o.tool,o.diameter)).collect();
            m.path=None;
            if action==4{m.reselect=None;}
            match view{
                Ok(v)=>{m.path=Some(v);m.paths=true;m.tool=true;m.message=if action==4{"Facing only. Other operations disabled."}else if single.is_some(){"One operation preview. Simulation runs all enabled rows."}else{"All enabled paths."}.into();}
                Err(e)=>m.message=e
            }
        }
        return;
    }
    if action==2{
        match start(app){
            Ok(())=>{if let Some(st)=app.draft2d.sim.as_mut(){st.view3d=true;st.playing=false;st.head=false;st.lines=true;st.show_cutter=true;st.pitch=60.;st.yaw=14.;st.zoom=1.4;}}
            Err(e)=>if let Some(m)=app.draft2d.sim.as_mut().and_then(|s|s.manual.as_mut()){m.message=e;}
        }
        return;
    }
    if action!=1{return;}
    let shapes=if m.area && m.mode!=0{
        m.loops.iter().flatten().map(|poly|json!({"kind":"polyline","closed":true,"pts":poly.iter().map(|p|[p[0],p[1]]).collect::<Vec<_>>()})).collect()
    }else if m.area{
        let (a,b)=(st.picked[0],st.picked[1]);
        if (a[0]-b[0]).abs()<0.01||(a[1]-b[1]).abs()<0.01{m.message="Pick a non-empty area".into();return;}
        vec![json!({"kind":"rectangle","p0":[a[0],a[1]],"p1":[b[0],b[1]]})]
    }else{m.holes.iter().filter(|h|h.2).map(|(p,d,_)|json!({"kind":"circle","c":[p[0],p[1]],"r":d/2.})).collect()};
    let mut params=json!({"kind":if m.area{match m.strategy{5=>"waterline3d",6.. =>"rough3d",_=>"finish3d"}}else if m.cycle==2{"spot"}else{"drill"},"only":false,"depth":m.depth,"stepover":m.spacing,"material":app.draft2d.cam_material});
    if !m.area && m.cycle==1{params["peck"]=json!(m.q);}
    if m.area{
        params["spiral"]=json!(matches!(m.strategy,4|8));
        params["angle"]=json!([0,90,45,135,0,0,0,90,0][m.strategy]);
    }
    if m.area && m.strategy<6{
        if let Some(n)=m.mill{params["mill_number"]=json!(n);}
        if !m.inside.trim().is_empty(){
            let Some(r)=typed_depth(&m.inside)else{m.message="Check inside radius".into();return;};
            params["inside_r"]=json!(r);
        }
    }
    if m.area && m.mode!=0{params["regions"]=json!(m.loops.iter().map(Vec::len).collect::<Vec<_>>());}
    if m.area && m.strategy>=6 && let Some(n)=m.rough{params["mill_number"]=json!(n);}
    if !m.area && m.cycle!=2 && let Some(n)=m.drill{params["drill_number"]=json!(n);}
    if let Some(i)=m.reselect{params["reselect"]=json!(i);}
    params["shapes"]=json!(shapes);params["face_region"]=json!(m.area&&m.mode==1);
    let result=crate::draft2d_ui::apply_selected3(app,params);
    let preview=result.as_ref().ok().filter(|_|app.draft2d.sim.as_ref().and_then(|s|s.part.as_ref()).is_none_or(|m|m.nx.saturating_mul(m.ny)<=100000)).map(|_|path_view(app,if app.session.doc.draft2d.cam.len()>3{app.session.doc.draft2d.cam.len().checked_sub(1)}else{None}));
    let page=&app.session.doc.draft2d;
    if let Some(st)=app.draft2d.sim.as_mut()&&let Some(m)=st.manual.as_mut(){
        match result{Ok(_)=>{st.tools=page.tool_library();
        st.diameters=page.cam.iter().filter(|o|o.enabled).map(|o|(o.tool,o.diameter)).collect();
        m.path=None;
        match preview {
            Some(Ok(v))=>{m.path=Some(v);m.message="Cyan: feed   /   Red: rapid".into();}
            Some(Err(e))=>m.message=format!("Added, preview unavailable: {e}"),
            None=>m.message="Plan updated. Check & simulate to build all paths.".into()
        }m.reselect=None;st.picked.clear();m.loops.clear();for h in &mut m.holes{h.2=false;}}
        Err(e)=>m.message=e}
    }
}

/// A running simulation.
pub struct SimState {
    pub sim: Sim,
    operation_heads: Vec<(usize,String)>,
    program_label: String,
    pub kind: SimKind,
    /// Where it is (minutes from the start), whether it plays, and how much faster than real time.
    pub time: f64,
    pub playing: bool,
    pub speed: f64,
    pub material: bool,
    pub view3d: bool,
    /// Draw the machine's spindle head over the holder (off to see the part from above).
    pub head: bool,
    pub show_cutter:bool, pub hd:bool,
    /// The machine (table, column, head) and the vise or clamps: off to see only the tool and the work.
    pub show_machine: bool,
    pub show_holding: bool,
    /// 3D view: turned round Z and tilted (degrees).
    pub yaw: f64,
    pub pitch: f64,
    /// 3D view: how close (1: the whole stock; more: closer, following the tool).
    pub zoom: f64,
    /// Path preview, before anything moves: every tool path drawn in its tool's colour for a
    /// check (the safety look before the program runs); Run ends it.
    pub preview: bool,
    /// In the preview: only this tool's paths (an operation clicked on the control's screen);
    /// none: all of them.
    pub preview_tool: Option<u32>,
    /// Tool path lines over the 3D view while it plays (off to see the part clear).
    pub lines: bool,
    /// How the cut faces are coloured.
    pub colouring: Colouring,
    /// The operation being changed on the 3D view (index into the page's operations), its
    /// settings as they are being changed, and the area picked on the model for it.
    pub edit_op: Option<usize>,
    pub draft: Option<EditDraft>,
    /// Where the card for changing an operation was last drawn (the view is not turned from it).
    pub edit_card: Option<Rect>,
    pub picking: bool,
    pub picked: Vec<[f64; 3]>,
    /// The camera of the last 3D picture: eye, target, field of view, aspect, where it is drawn.
    pub(crate) view_cam: Option<([f32; 3], [f32; 3], f32, f32, Rect)>,
    /// Only the setup shown (no program yet).
    pub setup_only: bool,
    pub manual: Option<Pick3>,
    /// Where the program's zero (G54) is in the drawing (the moves are shown in the drawing's
    /// place; the position read out from G54).
    pub zero: [f64; 3],
    /// How deep a layer is in the colouring by layer (mm): the roughing step down.
    layer_step: f64,
    /// The part's height seen from above (3D programs), to compare the stock with.
    part: Option<solidcraft_engine::doc::cam3d::SurfaceMap>,
    /// The tools in the order the program uses them (their colours in the preview).
    tool_order: Vec<u32>,
    pub(crate) stock: Option<Stock>,
    bar: Option<Bar>,
    /// The fresh stock and bar, to start again from when going back.
    stock0: Option<Stock>,
    bar0: Option<Bar>,
    /// Moves cut into the stock so far (all before this index), and the time they were cut to.
    applied: usize,
    applied_time: f64,
    /// The stock is cut up to `applied_time` already.
    settled: bool,
    tools: Vec<CamTool>,
    diameters: Vec<(u32, f64)>,
    texture: Option<egui::TextureHandle>,
    /// The 3D view's picture.
    tex3d: Option<egui::TextureHandle>,
    /// What the picture was made from (a fingerprint), its camera and size: drawn again only
    /// when something in it changed (owner: "CAM on the web hangs, very jerky").
    last3d: Option<(u64, crate::sim_render::Camera, usize, usize, f32)>,
    /// The machine and stock last built for the 3D view (a fingerprint, the scene, its centre and size).
    scene3d: Option<(u64, std::sync::Arc<crate::sim_render::Scene>, [f32; 3], f32)>,
    /// How the stock is held, and the moves that would hit it (start time, line, what, where).
    pub fixture: Option<cam_sim::Fixture>,
    /// Orbit while playing, for visual inspection only.
    pub orbit: bool,
    pub risk_reached: bool,
    reach: std::collections::BTreeMap<u32,f64>,
    pub limits: std::collections::BTreeMap<u32,(f64,f64,usize,&'static str)>,
    preflight_stops: Vec<String>,
    fx_alarms: Vec<(f64, usize, String, Vec2)>,
    dirty: bool,
    /// The part's outline for a lathe (drawn over the bar).
    profile: Vec<Vec2>,
}

fn assembly_picture(ui:&mut egui::Ui,t:&CamTool){
    use crate::sim_render::{self as sr,CutterLook};
    use solidcraft_engine::doc::cam_tools::ToolType;
    let id=ui.id().with("assembly_image");
    let cached=ui.ctx().data_mut(|d|d.get_temp::<(CamTool,egui::TextureHandle)>(id));
    let tex=if let Some((old,tex))=cached && old==*t{tex}else{
        let mut sc=sr::Scene::default();
        let look=match t.kind{ToolType::BallMill=>CutterLook::Ball,ToolType::BullMill=>CutterLook::Bull,ToolType::Drill=>CutterLook::Drill,ToolType::SpotDrill=>CutterLook::Spot,ToolType::Tap=>CutterLook::Tap,ToolType::FaceMill=>CutterLook::FaceMill,ToolType::ChamferMill=>CutterLook::Chamfer,_=>CutterLook::EndMill};
        let d=t.diameter as f32;
        let stick=t.stickout as f32;
        sr::cutter(&mut sc,[0.;3],look,d,t.corner_radius as f32,t.flutes,t.flute_length as f32,stick,t.pitch as f32,0.);
        let h=sr::holder(&mut sc,[0.,0.,stick],d,t.holder_diameter as f32,t.holder_length as f32,0.)+stick+24.;
        let z=h/2.;
        let cam=sr::Camera{eye:[0.,-h.max(t.holder_diameter as f32+16.).max(d)*1.75,z+0.16*h],target:[0.,0.,z],fov:0.68};
        let tex=ui.ctx().load_texture("tool assembly",sr::render(&sc,&cam,240,240,1),egui::TextureOptions::LINEAR);
        ui.ctx().data_mut(|data|data.insert_temp(id,(t.clone(),tex.clone())));
        tex
    };
    ui.image((tex.id(),vec2(124.,124.)));
}

/// An operation's settings being changed on the 3D view, applied together.
#[derive(Clone, Debug, PartialEq)]
pub struct EditDraft {
    tab:usize, assembly:Option<CamTool>, coolant:bool,depth:f64,peck:f64,retract:f64,safe:f64,angle:f64,
    pub tool: u32,
    pub rpm: f64,
    pub feed: f64,
    pub plunge: f64,
    /// Sideways step (mm) and step down (mm), material left (mm).
    pub stepover_mm: f64,
    pub spiral: bool,
    pub step_down: f64,
    pub stock: f64,
}

/// How the machined faces are coloured while it plays.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Colouring {
    /// Bright metal where cut, darker the deeper.
    #[default]
    Plain,
    /// Each face in the colour of the tool that cut it last.
    ByTool,
    /// Each layer of depth (a roughing step down) in its own colour.
    ByLayer,
    /// Against the part: on size green, material left pale to dark blue, cut into the part red.
    Compare,
}

/// How the stock is held on a mill.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Hold {
    /// A vise, or clamps when a profile is cut right through.
    #[default]
    Auto,
    Vise,
    Clamps,
}

pub fn active(app: &SolveApp) -> bool {
    app.draft2d.sim.is_some()
}

/// Start simulating the page's program; Err with why it cannot.
pub fn start(app: &mut SolveApp) -> Result<(), String> {
    let hold=selected_hold(app);
    let r = app.run("cam.gcode", json!({"hold": hold})).map_err(|e| e.to_string())?;
    start_generated(app, &r)
}

/// Reuse the exact checked program, including its workholding origin.
pub fn start_generated(app: &mut SolveApp, r: &Value) -> Result<(), String> {
    let code = r["gcode"].as_str().filter(|v| !v.trim().is_empty()).ok_or("No program to simulate")?;
    let ops: Vec<_> = app.session.doc.draft2d.cam.iter().filter(|o| o.enabled).cloned().collect();
    start_with(app, code, r, ops)
}

/// How far the stock's top stands over Z0: as set up, else the deepest facing.
fn stock_top(r: &Value, ops: &[cam2d::CamOp]) -> f64 {
    r["stock"]["top"].as_f64().unwrap_or_else(|| ops.iter().filter(|o| o.kind == CamKind::Face).map(|o| o.depth).fold(0.0, f64::max))
}

impl SimState {
    /// Minimum on a 0.01 mm grid for the CURRENT simulated path. Not a tool rating.
    pub fn preview_lengths(&self, number:u32) -> Option<(f64,f64)> {
        let depth = *self.reach.get(&number)?;
        let holder = self.limits.get(&number)?.1;
        if !depth.is_finite() || !holder.is_finite() { return None; }
        let projection = holder.max(((depth+3.)*100.).ceil()/100.);
        // The preflight uses a strict comparison for cutting length.
        let flute = ((depth*100.).floor()+1.)/100.;
        Some((projection,flute))
    }

    fn fixture_tool(&self, number: u32) -> (f64, f64, f64) {
        let c = self.cutter(number);
        let lib = self.tools.iter().find(|x| x.number == number);
        (c.r, lib.map_or(0.0, |x| x.stickout), lib.map_or(0.0, |x| x.holder_diameter / 2.0))
    }

    fn auto_fixture(&self, lo: Vec2, hi: Vec2, bottom: f64, top: f64) -> cam_sim::Fixture {
        let f = cam_sim::Fixture::bare(lo, hi, bottom, top);
        let specs = f.auto_specs_with_tool(&self.sim.segs, &|t| self.fixture_tool(t));
        cam_sim::Fixture::with_clamps(&self.sim.segs, &|t| self.cutter(t).r, lo, hi, bottom, top, &specs)
    }

    /// The setup the stock is held in, and every move that would hit it.
    pub(crate) fn set_fixture(&mut self, fx: cam_sim::Fixture) {
        let (lo, hi) = (Vec2::new(fx.x0, fx.y0), Vec2::new(fx.x1, fx.y1));
        self.risk_reached=false;
        self.limits=fx.projection_limits(&self.sim.segs,&|t| self.fixture_tool(t));
        self.fx_alarms = fx.check(&self.sim.segs, &|t| self.fixture_tool(t), (lo, hi));
        if fx.vise.is_none() && fx.clamps.is_empty() {
            self.fx_alarms.insert(0, (0.0, 0, "No clamps fitted - check setup".into(), lo));
        }
        self.fixture = Some(fx);
        self.dirty = true;
    }

    /// The clamps put again: by hand (`specs`) or left to the setup (None). A vise stays.
    pub(crate) fn refit_clamps(&mut self, specs: Option<&[cam_sim::ClampSpec]>) {
        let Some(old) = self.fixture.clone().filter(|f| f.vise.is_none()) else { return };
        let (lo, hi) = (Vec2::new(old.x0, old.y0), Vec2::new(old.x1, old.y1));
        let radius = |t: u32| self.cutter(t).r;
        let fx = match specs {
            Some(specs) => cam_sim::Fixture::with_clamps(&self.sim.segs, &radius, lo, hi, old.bottom, old.top, specs),
            None => self.auto_fixture(lo, hi, old.bottom, old.top),
        };
        self.set_fixture(fx);
    }

    /// How many moves hit the setup.
    pub(crate) fn fixture_alarm_count(&self) -> usize {
        self.fx_alarms.len()
    }

    /// Where the clamps are now, as they would be put by hand.
    pub(crate) fn clamp_specs(&self) -> Vec<cam_sim::ClampSpec> {
        let Some(f) = self.fixture.as_ref() else { return Vec::new() };
        f.auto_specs_with_tool(&self.sim.segs, &|t| self.fixture_tool(t))
    }
}

/// The setup before any program: the stock round the 3D model with its allowances, held as
/// chosen (vise or clamps), on the machine in 3D, the tool parked above it.
pub fn start_setup(app: &mut SolveApp) -> Result<(), String> {
    let map = solidcraft_engine::cmd::cam2d::surface_map(&app.session).ok_or("show the 3D model first: the setup is made round it")?;
    setup_map(app,map)
}
fn setup_map(app:&mut SolveApp,map:solidcraft_engine::doc::cam3d::SurfaceMap)->Result<(),String>{
    let part = cam2d::PartBox { lo: map.lo, hi: map.lo + map.size, height: -map.floor };
    let stock = app.session.doc.draft2d.stock_or_default();
    let b = stock.around(&part);
    let vise = match app.draft2d.cam_hold {
        Hold::Vise => true,
        Hold::Clamps => false,
        Hold::Auto => -part.height - b.bottom >= 3.0,
    };
    let zero = stock.zero_point(&b, &part, vise);
    let r = json!({"stock": {"lo": [b.lo.x, b.lo.y], "hi": [b.hi.x, b.hi.y], "top": b.top, "bottom": b.bottom, "part": {"lo": [part.lo.x, part.lo.y], "hi": [part.hi.x, part.hi.y], "height": part.height}}, "zero": zero});
    let (cx, cy) = ((b.lo.x + b.hi.x) / 2.0, (b.lo.y + b.hi.y) / 2.0);
    let code = cam2d::shift_program(&format!("%\nO0001 (SETUP)\nG21 G90 G54\nG00 X{cx:.3} Y{cy:.3} Z260.\nG00 Z250.\nM30\n%\n"), zero);
    let ops = vec![cam2d::CamOp { tool: 0, ..cam2d::CamOp::new(CamKind::Rough3d) }];
    start_with(app, &code, &r, ops)?;
    if let Some(st) = app.draft2d.sim.as_mut() {
        st.playing = false;
        st.view3d = true;
        st.head = false;
        st.lines = false;
        st.setup_only = true;st.part=Some(map);
        // The spindle parked high over the stock, out of the way.
        st.time = st.sim.minutes;
    }
    Ok(())
}

/// Re-evaluate this exact program without replacing or advancing the user's simulation.
pub fn attach_clearance(app: &SolveApp, made: &mut Value) -> Result<(), String> {
    let ops: Vec<_> = app.session.doc.draft2d.cam.iter().filter(|o| o.enabled).cloned().collect();
    if ops.iter().all(|o| matches!(o.kind, CamKind::Turn | CamKind::Cut)) { return Ok(()); }
    let code = made["gcode"].as_str().filter(|c| !c.trim().is_empty()).ok_or("Empty program")?;
    let st = build_sim(app, code, made, ops, false)?;
    let fx = st.fixture.as_ref().ok_or("Missing fixture for clearance check")?;
    made["fixture_vise"] = json!(fx.vise.is_some());
    made["jaw_top"] = json!(fx.vise.as_ref().map(|v|v.jaw_top));
    made["holder_limits"] = json!(st.limits);
    made["simulation_alarms"] = json!(st.fx_alarms.len());
    if let Some((_,line,why,_)) = st.fx_alarms.first() {
        made["simulation_reason"] = json!(format!("L{}  {why}",line+1));
    }
    Ok(())
}

fn start_with(app: &mut SolveApp, code: &str, r: &Value, ops: Vec<cam2d::CamOp>) -> Result<(), String> {
    let st = build_sim(app, code, r, ops, true)?;
    app.draft2d.sim = Some(st);
    app.draft2d.panel_open = true;
    Ok(())
}

fn build_sim(app: &SolveApp, code: &str, r: &Value, ops: Vec<cam2d::CamOp>, load_part: bool) -> Result<SimState, String> {
    let page = app.session.doc.draft2d.clone();
    let kind = if ops.iter().any(|o| o.kind == CamKind::Turn) {
        SimKind::Lathe
    } else if ops.iter().all(|o| o.kind == CamKind::Cut) {
        SimKind::Beam
    } else {
        SimKind::Mill
    };
    let machine = page.machine_or_default();
    let mut sim = cam_sim::read(code, kind, &machine);
    if sim.truncated {
        return Err("Incomplete CAM program: split operations before simulating".into());
    }
    // The program is written from its zero: its moves put back in the drawing's place.
    let zero = [0, 1, 2].map(|k| r["zero"].get(k).and_then(Value::as_f64).filter(|v| v.is_finite()).unwrap_or(0.0));
    if kind != SimKind::Lathe {
        for q in &mut sim.segs {
            for (k, z) in zero.iter().enumerate() {
                q.a[k] += z;
                q.b[k] += z;
            }
        }
    }
    if sim.segs.is_empty() {
        return Err("the program has no moves".into());
    }
    let tools = page.tool_library();
    let diameters: Vec<(u32, f64)> = ops.iter().map(|o| (o.tool, o.diameter)).collect();
    let heads: Vec<(usize, String)> = sim
        .lines
        .iter()
        .enumerate()
        .filter(|(_, l)| l.starts_with('(') && l.contains(" - T") && l.contains(" D"))
        .map(|(i, l)| (i, l.trim_start_matches('(').trim_end_matches(')').to_string()))
        .take(12)
        .collect();
    let program_label = sim.lines.iter().take(20).map(|l|l.trim())
        .find(|l|l.starts_with('O') && l.as_bytes().get(1).is_some_and(u8::is_ascii_digit))
        .and_then(|l|l.split_whitespace().next()).map_or_else(||"PROGRAM".to_string(),|o|format!("PROGRAM  {o}"));
    let mut reach = std::collections::BTreeMap::new();
    if kind == SimKind::Mill {
        let top = stock_top(r,&ops);
        for seg in &sim.segs {
            let d = reach.entry(seg.tool).or_insert(0_f64);
            *d = d.max(top - seg.a[2].min(seg.b[2]).min(0.));
        }
    }
    let mut st = SimState {
        reach,
        operation_heads:heads,
        program_label,
        sim,
        kind,
        time: 0.0,
        playing: true,
        speed: 20.0,
        material: true,
        view3d: false,
        head: true,show_cutter:true,hd:false,show_machine:true,show_holding:true,
        yaw: -35.0,
        zoom: 1.0,
        preview: false,
        preview_tool: None,
        lines: true,
        colouring: if kind==SimKind::Mill {Colouring::ByLayer}else{Colouring::Plain},
        edit_op: None,
        draft: None,
        edit_card: None,
        picking: false,
        picked: Vec::new(),
        view_cam: None,
        setup_only: false,manual:None,
        zero: if kind == SimKind::Lathe { [0.0; 3] } else { zero },
        layer_step: ops
            .iter()
            .filter(|o| o.kind == CamKind::Rough3d || o.kind == CamKind::Pocket || o.kind == CamKind::Profile)
            .map(|o| o.step_down)
            .fold(0.0, f64::max)
            .clamp(0.0, 50.0),
        part: None,
        tool_order: Vec::new(),
        pitch: 55.0,
        stock: None,
        bar: None,
        stock0: None,
        bar0: None,
        applied: 0,
        applied_time: 0.0,
        settled: false,
        tools,
        diameters,
        texture: None,
        tex3d: None,
        last3d: None,
        scene3d: None,
        fixture: None,
        orbit:false,risk_reached:false,limits:Default::default(),
        preflight_stops: r["checks"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|c| c["severity"].as_str().is_some_and(|s| s.eq_ignore_ascii_case("stop")))
            .filter_map(|c| c["text"].as_str().map(str::to_owned))
            .collect(),
        fx_alarms: Vec::new(),
        dirty: true,
        profile: Vec::new(),
    };
    match kind {
        SimKind::Lathe => {
            let op = ops.iter().find(|o| o.kind == CamKind::Turn).cloned().unwrap_or_default();
            let (pts, bar_d) = cam2d::turn_outline(&page, &op).ok_or("the lathe profile cannot be read")?;
            let front = pts.first().map_or(0.0, |p| p.x);
            let back = pts.iter().map(|p| p.x).fold(front, f64::min);
            let mut bar = Bar::new(back - 10.0, front, bar_d / 2.0);
            // The finished radius at each step along the part.
            // The finished radius at each step: the least the profile has across the step (a
            // shoulder inside a step does not count as cut into).
            let radius_at = |x: f64| {
                let x = x.clamp(back, front);
                pts.windows(2).find_map(|w| {
                    let (a, b) = (w[0], w[1]);
                    ((a.x - x) * (b.x - x) <= 0.0 && (a.x - b.x).abs() > 1e-9).then(|| a.y + (b.y - a.y) * (x - a.x) / (b.x - a.x))
                })
            };
            let cell = bar.cell;
            for (i, k) in bar.keep.iter_mut().enumerate() {
                let x = back - 10.0 + i as f64 * cell;
                *k = match (radius_at(x), radius_at(x + cell)) {
                    (Some(a), Some(b)) => Some(a.min(b)),
                    (a, b) => a.or(b),
                };
            }
            st.bar0 = Some(bar.clone());
            st.bar = Some(bar);
            st.profile = pts;
        }
        _ => {
            // The stock: round every cut, a margin past the largest tool, as deep as the deepest cut.
            let cuts: Vec<&cam_sim::Seg> = st.sim.segs.iter().filter(|s| !s.rapid).collect();
            let rmax = st.diameters.iter().map(|d| d.1).fold(1.0, f64::max) / 2.0;
            let (mut lo, mut hi) = (Vec2::new(f64::INFINITY, f64::INFINITY), Vec2::new(f64::NEG_INFINITY, f64::NEG_INFINITY));
            for s in &cuts {
                for p in [s.a, s.b] {
                    lo = Vec2::new(lo.x.min(p[0]), lo.y.min(p[1]));
                    hi = Vec2::new(hi.x.max(p[0]), hi.y.max(p[1]));
                }
            }
            if !lo.is_finite() {
                if r["stock"]["lo"].is_null() {
                    return Err("the program cuts nothing".into());
                }
                // The setup alone (no cuts yet): the stock as set up stands for them.
                (lo, hi) = (Vec2::ZERO, Vec2::ZERO);
            }
            // Room round the cuts for the clamps to hold it clear of the tool.
            let margin = if kind == SimKind::Beam { rmax + 5.0 } else { rmax * 2.0 + 25.0 };
            let deepest = cuts.iter().map(|s| s.a[2].min(s.b[2])).fold(0.0, f64::min);
            // A profile cut through goes half a millimetre past the stock (into the air between
            // the parallels); else the stock is as deep as the deepest cut.
            let through = ops.iter().filter(|o| o.kind == CamKind::Profile).map(|o| o.depth).fold(0.0, f64::max);
            let thick = if kind == SimKind::Beam {
                1.0
            } else if ops.iter().any(|o| o.kind.is_3d()) {
                // A 3D part keeps 5 mm of stock under it to hold by.
                -deepest + 5.0
            } else if through > 0.6 {
                through - 0.5
            } else {
                (-deepest).max(1.0)
            };
            // The stock as set up (the part with its allowances), else round the cuts.
            let set = |k: &str, i: usize| r["stock"][k][i].as_f64();
            let mut stock = match (set("lo", 0), set("lo", 1), set("hi", 0), set("hi", 1), r["stock"]["bottom"].as_f64()) {
                (Some(x0), Some(y0), Some(x1), Some(y1), Some(b)) if kind == SimKind::Mill => Stock::new(Vec2::new(x0, y0), Vec2::new(x1, y1), -b),
                _ => Stock::new(lo - Vec2::new(margin, margin), hi + Vec2::new(margin, margin), thick),
            };
            // The part: inside an odd count of the profiled or cut outlines, not in a pocket or a hole drilled.
            let ids_of = |k: &[CamKind]| -> Vec<String> { ops.iter().filter(|o| k.contains(&o.kind)).flat_map(|o| o.ids.clone()).collect() };
            let (parts, _) = cam2d::outlines(&page, &ids_of(&[CamKind::Profile, CamKind::Cut]));
            let (pockets, _) = cam2d::outlines(&page, &ids_of(&[CamKind::Pocket, CamKind::Drill]));
            if !parts.is_empty() {
                let inside =
                    move |p: Vec2| parts.iter().filter(|o| o.contains(p)).count() % 2 == 1 && !pockets.iter().any(|o: &Outline| o.contains(p));
                stock.set_keep(&inside);
            }
            if kind == SimKind::Mill {
                let (slo, shi) = (stock.lo, stock.lo + Vec2::new(stock.nx as f64 * stock.cell, stock.ny as f64 * stock.cell));
                let radius = |t: u32| st.cutter(t).r;
                // A vise unless asked for clamps (or, left to itself, when a profile is cut right
                // through: then the part must be held from above).
                let vise = match app.draft2d.cam_hold {
                    Hold::Vise => true,
                    Hold::Clamps => false,
                    // Left to itself: a vise when material is left under the part to hold by.
                    Hold::Auto => {
                        (!ops.iter().any(|o| o.kind.is_3d() || (o.kind==CamKind::Face && o.ids.is_empty())) && through <= 0.6) || r["stock"]["part"]["height"].as_f64().zip(r["stock"]["bottom"].as_f64()).is_some_and(|(h, b)| -h - b >= 3.0)
                    }
                };
                // The clamps stand on the stock's top (above Z0 by what is to be faced).
                let top = stock_top(r, &ops).max(0.0);
                let fx = if vise {
                    cam_sim::Fixture::in_vise(&st.sim.segs, &radius, slo, shi, stock.bottom, top)
                } else if let Some(specs) = &app.draft2d.cam_clamps {
                    cam_sim::Fixture::with_clamps(&st.sim.segs, &radius, slo, shi, stock.bottom, top, specs)
                } else {
                    st.auto_fixture(slo, shi, stock.bottom, top)
                };
                st.set_fixture(fx);
            }
            // A top to be faced stands that much above Z0.
            let top = stock_top(r, &ops);
            if top > 0.0 {
                stock.raise(top);
            }
            st.stock0 = Some(stock.clone());
            st.stock = Some(stock);
        }
    }
    if kind == SimKind::Lathe {
        // From in front, the chuck to the left.
        st.yaw = 12.0;
        st.pitch = 22.0;
    }
    if load_part && ops.iter().any(|o| o.kind.is_3d() && o.tool!=0) {
        st.part = solidcraft_engine::cmd::cam2d::surface_map(&app.session);
    }
    for seg in &st.sim.segs {
        if !st.tool_order.contains(&seg.tool) {
            st.tool_order.push(seg.tool);
        }
    }
    Ok(st)
}

impl SimState {
    fn cutter(&self, tool: u32) -> Cutter {
        let t = self.tools.iter().find(|t| t.number == tool);
        let d = self.diameters.iter().find(|d| d.0 == tool).map_or(t.map_or(6.0, |t| t.diameter), |d| d.1);
        let mut c = Cutter::of(t.filter(|t| (t.diameter - d).abs() < 1e-6), d);
        if self.kind == SimKind::Beam {
            // A beam goes right through; a kerf finer than a cell still marks its cells.
            let cell = self.stock.as_ref().map_or(0.5, |s| s.cell);
            c = Cutter { r: c.r.max(cell * 0.75), corner: 0.0, half_angle: 0.0 };
        }
        c
    }

    /// The point of the part (or, with none, of Z0) under a point of the 3D picture.
    fn ray_hit(&self, at: Pos2) -> Option<[f64; 3]> {
        let (eye, target, fov, aspect, rect) = self.view_cam?;
        let fwd = sr_norm([target[0] - eye[0], target[1] - eye[1], target[2] - eye[2]]);
        let right = sr_norm(sr_cross(fwd, [0.0, 0.0, 1.0]));
        let up = sr_cross(right, fwd);
        let f = 1.0 / (fov / 2.0).tan();
        let nx = ((at.x - rect.min.x) / rect.width() - 0.5) * 2.0;
        let ny = (0.5 - (at.y - rect.min.y) / rect.height()) * 2.0;
        let (dx, dy) = (nx * aspect / f, ny / f);
        let dir = sr_norm([right[0] * dx + up[0] * dy + fwd[0], right[1] * dx + up[1] * dy + fwd[1], right[2] * dx + up[2] * dy + fwd[2]]);
        let e = [f64::from(eye[0]), f64::from(eye[1]), f64::from(eye[2])];
        let d = [f64::from(dir[0]), f64::from(dir[1]), f64::from(dir[2])];
        let height = |x: f64, y: f64| -> Option<f64> {
            let m = self.part.as_ref()?;
            let (i, j) = (((x - m.lo.x) / m.cell).round(), ((y - m.lo.y) / m.cell).round());
            if i < 0.0 || j < 0.0 || i >= m.nx as f64 || j >= m.ny as f64 {
                return None;
            }
            m.z.get(j as usize * m.nx + i as usize).copied().flatten().map(f64::from)
        };
        // Along the ray in half-millimetre steps until it is under the part's top there.
        let mut prev = 0.0;
        for k in 1..8000 {
            let t = f64::from(k) * 0.5;
            let p = [e[0] + d[0] * t, e[1] + d[1] * t, e[2] + d[2] * t];
            let under = match height(p[0], p[1]) {
                Some(z) => p[2] <= z,
                None => self.part.is_none() && p[2] <= 0.0,
            };
            if under {
                // Back to where it crossed.
                let (mut a, mut b) = (prev, t);
                for _ in 0..20 {
                    let m = (a + b) / 2.0;
                    let q = [e[0] + d[0] * m, e[1] + d[1] * m, e[2] + d[2] * m];
                    let below = height(q[0], q[1]).map_or(q[2] <= 0.0, |z| q[2] <= z);
                    if below {
                        b = m;
                    } else {
                        a = m;
                    }
                }
                return Some([e[0] + d[0] * b, e[1] + d[1] * b, e[2] + d[2] * b]);
            }
            if p[2] < -2000.0 {
                break;
            }
            prev = t;
        }
        None
    }

    /// Cut the stock up to the current time (from the start again when going back).
    fn advance(&mut self) {
        // Keep preview navigation independent of machining readiness.
        self.risk_reached=!self.setup_only && self.fx_alarms.first().is_some_and(|risk|self.time>=risk.0);
        if self.time < self.applied_time - 1e-12 {
            self.stock.clone_from(&self.stock0);
            self.bar.clone_from(&self.bar0);
            self.applied = 0;
            self.applied_time = 0.0;
            self.settled = false;
        }
        // Nothing moved since the last frame: the stock is as it was (a move part way done was
        // cut again every frame, and the stock's picture made again with it).
        if self.settled && self.time == self.applied_time {
            return;
        }
        self.settled = true;
        let beam = self.kind == SimKind::Beam;
        let n = self.sim.segs.len();
        while self.applied < n {
            let Some(s) = self.sim.segs.get(self.applied).copied() else { break };
            if s.t0 > self.time {
                break;
            }
            let full = s.t1 <= self.time;
            let mut part = s;
            if !full {
                let f = ((self.time - s.t0) / (s.t1 - s.t0).max(1e-12)).clamp(0.0, 1.0);
                part.b = [s.a[0] + (s.b[0] - s.a[0]) * f, s.a[1] + (s.b[1] - s.a[1]) * f, s.a[2] + (s.b[2] - s.a[2]) * f];
            }
            if beam && !s.rapid {
                let bottom = self.stock.as_ref().map_or(-1.0, |st| st.bottom);
                part.a[2] = bottom - 0.01;
                part.b[2] = bottom - 0.01;
            }
            let c = self.cutter(s.tool);
            if let Some(st) = self.stock.as_mut() {
                st.apply(&part, &c);
            }
            if let Some(bar) = self.bar.as_mut() {
                bar.apply(&part);
            }
            self.dirty = true;
            if full {
                self.applied += 1;
            } else {
                break;
            }
        }
        self.applied_time = self.time;
    }

    /// The alarms found so far: (program line, what, where).
    pub fn alarms_now(&self) -> Vec<(usize, String, Vec2)> {
        self.alarms()
    }

    fn alarms(&self) -> Vec<(usize, String, Vec2)> {
        let mut v = self.stock.as_ref().map(|s| s.alarms.clone()).or_else(|| self.bar.as_ref().map(|b| b.alarms.clone())).unwrap_or_default();
        // Hits on the setup, once the program has got that far.
        v.extend(self.fx_alarms.iter().filter(|a| a.0 <= self.time + 1e-12).map(|a| (a.1, a.2.clone(), a.3)));
        v.extend(self.preflight_stops.iter().map(|text| (0, text.clone(), Vec2::ZERO)));
        v.sort_by_key(|a| a.0);
        v
    }
}

/// Moves the simulation on by the frame's time and cuts the stock to it.
pub fn step(app: &mut SolveApp, ctx: &egui::Context) {
    let dt = ctx.input(|i| f64::from(i.stable_dt).min(0.1));
    let Some(st) = app.draft2d.sim.as_mut() else { return };
    if st.playing {
        if st.orbit && st.view3d {
            st.yaw=(st.yaw+dt*12.).rem_euclid(360.);
            st.pitch=41.+19.*(st.yaw.to_radians()*2.).sin();
        }
        st.time=(st.time + dt * st.speed / 60.0).min(st.sim.minutes);
        if st.time >= st.sim.minutes {
            st.playing = false;
        }
        ctx.request_repaint();
    }
    st.advance();
}

fn stock_colour(h: f32, bottom: f32) -> Color32 {
    if h >= -0.005 {
        return Color32::from_rgb(150, 160, 172);
    }
    if h <= bottom + 0.002 {
        return Color32::TRANSPARENT;
    }
    let f = (h / bottom).clamp(0.0, 1.0);
    let lerp = |a: f32, b: f32| (a + (b - a) * f) as u8;
    Color32::from_rgb(lerp(200.0, 30.0), lerp(225.0, 90.0), lerp(255.0, 170.0))
}

/// The stock (or the bar) under the drawing, the tool over it.
pub fn draw(app: &mut SolveApp, painter: &egui::Painter, to_screen: &dyn Fn(Vec2) -> Pos2, px_per_mm: f32) {
    let Some(st) = app.draft2d.sim.as_mut() else { return };
    let pos = st.sim.at(st.time);
    if st.material {
        if let Some(stock) = &st.stock {
            if st.dirty || st.texture.is_none() {
                let mut img = egui::ColorImage::new([stock.nx, stock.ny], vec![Color32::TRANSPARENT; stock.nx * stock.ny]);
                for j in 0..stock.ny {
                    for i in 0..stock.nx {
                        let k = j * stock.nx + i;
                        let h = stock.h.get(k).copied().unwrap_or(0.0);
                        // Row 0 of the picture is the top (largest Y).
                        let row = stock.ny - 1 - j;
                        if let Some(px) = img.pixels.get_mut(row * stock.nx + i) {
                            *px = stock_colour(h, stock.bottom as f32);
                        }
                    }
                }
                for a in &stock.alarms {
                    let (i, j) = (((a.2.x - stock.lo.x) / stock.cell) as i64, ((a.2.y - stock.lo.y) / stock.cell) as i64);
                    for dj in -3..=3 {
                        for di in -3..=3 {
                            let (ii, jj) = (i + di, j + dj);
                            if ii >= 0 && jj >= 0 && (ii as usize) < stock.nx && (jj as usize) < stock.ny {
                                let row = stock.ny - 1 - jj as usize;
                                if let Some(px) = img.pixels.get_mut(row * stock.nx + ii as usize) {
                                    *px = Color32::from_rgb(230, 40, 40);
                                }
                            }
                        }
                    }
                }
                let opts = egui::TextureOptions::NEAREST;
                match st.texture.as_mut() {
                    Some(t) => t.set(img, opts),
                    None => st.texture = Some(painter.ctx().load_texture("draft2d_stock", img, opts)),
                }
                st.dirty = false;
            }
            if let Some(t) = &st.texture {
                let hi = stock.lo + Vec2::new(stock.nx as f64 * stock.cell, stock.ny as f64 * stock.cell);
                let r = Rect::from_two_pos(to_screen(stock.lo), to_screen(hi));
                painter.image(t.id(), r, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
            }
        }
        if let Some(bar) = &st.bar {
            // The bar's top half as drawn, its lower half paler (a section through the axis).
            for (i, r) in bar.r.iter().enumerate() {
                let x0 = bar.x0 + i as f64 * bar.cell;
                let x1 = x0 + bar.cell;
                let top = Rect::from_two_pos(to_screen(Vec2::new(x0, 0.0)), to_screen(Vec2::new(x1, *r)));
                let low = Rect::from_two_pos(to_screen(Vec2::new(x0, 0.0)), to_screen(Vec2::new(x1, -*r)));
                painter.rect_filled(top.expand2(vec2(0.3, 0.0)), 0.0, Color32::from_rgb(150, 160, 172));
                painter.rect_filled(low.expand2(vec2(0.3, 0.0)), 0.0, Color32::from_rgb(95, 102, 112));
            }
            let pts: Vec<Pos2> = st.profile.iter().map(|p| to_screen(Vec2::new(p.x, -p.y))).collect();
            if pts.len() > 1 {
                painter.add(egui::Shape::line(pts, Stroke::new(1.0, Color32::from_rgb(80, 220, 120))));
            }
            for a in &bar.alarms {
                painter.circle_filled(to_screen(a.2), 5.0, Color32::from_rgb(230, 40, 40));
            }
        }
    }
    // The clamps and parallels, seen from above.
    if let Some(fx) = &st.fixture {
        for (lo, hi, what) in fx.boxes().into_iter().filter(|b| b.2 != "vise body") {
            let r = Rect::from_two_pos(to_screen(Vec2::new(lo[0], lo[1])), to_screen(Vec2::new(hi[0], hi[1])));
            let (fill, line) = if what == "parallel" {
                (Color32::from_rgba_unmultiplied(120, 130, 140, 30), Color32::from_gray(120))
            } else {
                (Color32::from_rgba_unmultiplied(60, 64, 72, 200), Color32::from_gray(170))
            };
            painter.rect(r, 1.0, fill, Stroke::new(1.0, line), egui::StrokeKind::Middle);
        }
    }
    // The tool where it is now, with its holder's outline.
    if let Some((p, i)) = pos {
        let seg = st.sim.segs.get(i).copied();
        let tool = seg.map_or(0, |s| s.tool);
        let c = st.cutter(tool);
        let at = to_screen(Vec2::new(p[0], p[1]));
        let colour = if seg.is_some_and(|s| s.rapid) { Color32::from_rgb(255, 120, 120) } else { Color32::from_rgb(255, 190, 60) };
        if st.kind == SimKind::Lathe {
            // An insert's tip at the point, pointing at the work.
            let s = 14.0;
            painter.add(egui::Shape::convex_polygon(
                vec![at, at + vec2(s * 0.5, -s), at + vec2(s * 1.2, -s * 0.4)],
                colour,
                Stroke::new(1.0, Color32::BLACK),
            ));
        } else {
            let r = (c.r as f32 * px_per_mm).max(3.0);
            painter.circle(at, r, colour.gamma_multiply(0.55), Stroke::new(1.5, colour));
            if let Some(t) = st.tools.iter().find(|t| t.number == tool) {
                let hr = (t.holder_diameter as f32 / 2.0 * px_per_mm).max(r + 2.0);
                painter.circle_stroke(at, hr, Stroke::new(1.0, Color32::from_gray(140)));
            }
        }
    }
}

fn time_text(minutes: f64) -> String {
    let s = (minutes * 60.0).round() as i64;
    format!("{}:{:02}", s / 60, s % 60)
}

/// Where the simulation's parts go in the part of the page that shows (`vis`): the controls
/// along the top, the control's screen (program, position, state) down the right, the view in
/// between.
pub fn layout(vis: Rect) -> (Rect, Rect, Rect) {
    let bar = Rect::from_min_size(vis.min + vec2(8.0, 8.0), vec2((vis.width() - 16.0).max(200.0), 40.0));
    let w = (vis.width() * 0.3).clamp(250.0, 340.0);
    let panel = Rect::from_min_max(pos2(vis.max.x - w - 8.0, bar.max.y + 8.0), pos2(vis.max.x - 8.0, vis.max.y - 8.0));
    let view = Rect::from_min_max(pos2(vis.min.x, bar.max.y + 4.0), pos2(panel.min.x - 6.0, vis.max.y));
    (bar, panel, view)
}

/// The motion mode in force at a line (G00, G01, G02, G03 or a drilling cycle), read back
/// through the program.
fn modal(lines: &[String], at: usize) -> String {
    if lines.is_empty() {
        return "G00".into();
    }
    for l in lines[..=at.min(lines.len().saturating_sub(1))].iter().rev().take(2000) {
        let code = l.split('(').next().unwrap_or("");
        let mut found = None;
        for w in code.split_whitespace() {
            if let Some(n) = w.strip_prefix('G').and_then(|n| n.parse::<u32>().ok())
                && matches!(n, 0 | 1 | 2 | 3 | 33 | 70 | 71 | 73 | 74 | 76 | 80 | 81 | 82 | 83 | 84 | 85)
            {
                found = Some(n);
            }
        }
        if let Some(n) = found {
            return format!("G{n:02}");
        }
    }
    "G00".into()
}

/// The controls along the top of the page, and the machine control's screen on the right: the
/// program running (the line being run lit, a click on a line goes there), the position, the
/// distance to go, the tool, speed, feed and mode, how far through, and the alarms.
pub fn controls(app: &mut SolveApp, ui: &mut egui::Ui, vis: Rect) {
    let Some(st) = app.draft2d.sim.as_mut() else { return };
    let (bar, panel, _) = layout(vis);
    if st.manual.is_some(){workbar(app,ui,bar);pick_controls(app,ui,panel);return;}
    ui.painter().rect_filled(bar, 6.0, Color32::from_rgba_unmultiplied(18, 22, 28, 235));
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(bar.shrink2(vec2(8.0, 6.0))));
    let mut close = false;
    let mut inspect=None;
    child.horizontal_centered(|ui| {
        // Light text on dark buttons, whatever the theme (the bar is always dark).
        let v = ui.visuals_mut();
        v.override_text_color = Some(Color32::from_gray(232));
        for (w, g) in [(&mut v.widgets.inactive, 52u8), (&mut v.widgets.hovered, 72), (&mut v.widgets.active, 90), (&mut v.widgets.open, 72)] {
            w.bg_fill = Color32::from_gray(g);
            w.weak_bg_fill = Color32::from_gray(g);
            w.bg_stroke = Stroke::new(1.0, Color32::from_gray(g + 30));
            w.fg_stroke = Stroke::new(1.0, Color32::from_gray(232));
        }
        v.extreme_bg_color = Color32::from_gray(40);
        v.selection.bg_fill = Color32::from_rgb(60, 140, 90);
        if st.risk_reached && st.kind==SimKind::Mill && st.view3d
            && let Some((_,line,reason,_))=st.fx_alarms.first()
            && let Some(seg)=st.sim.segs.iter().find(|q|q.line==*line)
            && ui.button(format!("Review T{}",seg.tool)).on_hover_text(format!("L{}: {reason}. Open tool setup and recalculate.",line+1)).clicked(){
            inspect=Some(seg.tool);
            close=true;
        }
        if ui.button(tr_label("|< Start")).on_hover_text(tr_label("Back to the start")).clicked() {
            st.time = 0.0; st.risk_reached=false;
            st.playing = false;
        }
        if ui.button(tr_label("< Line")).on_hover_text(tr_label("Back one line")).clicked() {
            let i = st.sim.at(st.time).map_or(0, |(_, i)| i);
            let line = st.sim.segs.get(i).map_or(0, |s| s.line);
            if let Some(n) = st.sim.segs.iter().rev().find(|s| s.line < line) {
                st.time = n.t0 + 1e-9;
            }
            st.playing = false;
        }
        if ui.button(tr_label(if st.playing { "|| Hold" } else { "> Run" })).on_hover_text(tr_label("Simulation only")).clicked() {
            if st.time >= st.sim.minutes {
                st.time = 0.0;
            }
            st.playing = !st.playing;
            st.preview = false;
        }
        if ui.button(tr_label("Line >")).on_hover_text(tr_label("Single block: the next line")).clicked() {
            let line = st.sim.at(st.time).and_then(|(_, i)| st.sim.segs.get(i)).map_or(0, |s| s.line);
            if let Some(n) = st.sim.segs.iter().find(|s| s.line > line) {
                st.time = n.t0 + 1e-9;
            }
            st.playing = false;
        }
        egui::ComboBox::from_id_salt("sim_speed").width(64.0).selected_text(format!("{}×", st.speed)).show_ui(ui, |ui| {
            for s in [1.0, 5.0, 20.0, 100.0, 500.0, 2000.0] {
                ui.selectable_value(&mut st.speed, s, format!("{s}×"));
            }
        });
        let total = st.sim.minutes.max(1e-9);
        let mut t = st.time;
        let w = (ui.available_width() - 820.0).max(60.0);
        ui.spacing_mut().slider_width = w;
        if ui.add(egui::Slider::new(&mut t, 0.0..=total).show_value(false)).changed() {
            st.time = t;
            st.playing = false;
        }
        ui.label(format!("{} / {}", time_text(st.time), time_text(total)));
        ui.checkbox(&mut st.preview, tr_label("Paths")).on_hover_text(tr_label("Every tool path in its tool's colour, to check before it runs"));
        ui.checkbox(&mut st.lines, tr_label("Lines")).on_hover_text(tr_label("The tool path lines while it plays: off to see the part clear"));
        egui::ComboBox::from_id_salt("sim_colouring")
            .width(78.0)
            .selected_text(tr_label(match st.colouring {
                Colouring::Plain => "Metal",
                Colouring::ByTool => "By tool",
                Colouring::ByLayer => "By layer",
                Colouring::Compare => "Compare",
            }))
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut st.colouring, Colouring::Plain, tr_label("Metal")).on_hover_text(tr_label("Cut faces bright, darker the deeper"));
                ui.selectable_value(&mut st.colouring, Colouring::ByTool, tr_label("By tool")).on_hover_text(tr_label("Each face in the colour of the tool that cut it"));
                ui.selectable_value(&mut st.colouring, Colouring::ByLayer, tr_label("By layer"))
                    .on_hover_text(tr_label("Each layer of depth (a roughing step down) in its own colour"));
                if st.part.is_some() {
                    ui.selectable_value(&mut st.colouring, Colouring::Compare, tr_label("Compare"))
                        .on_hover_text(tr_label("Against the part: green on size, blue material left, red cut into the part"));
                }
            });
        if st.colouring==Colouring::ByLayer {
            if st.layer_step<=0. {st.layer_step=2.;}
            ui.add(egui::DragValue::new(&mut st.layer_step).range(0.01..=100.).speed(0.05).suffix(" mm")).on_hover_text(tr_label("Depth per colour band. Display only."));
        }
        ui.checkbox(&mut st.material, tr_label("Stock"));
        ui.checkbox(&mut st.view3d, "3D");
        if st.view3d {
            ui.checkbox(&mut st.hd,tr_label("HD")).on_hover_text(tr_label("Full resolution during playback. Uses more CPU."));
            ui.checkbox(&mut st.orbit,tr_label("Orbit"));
            ui.checkbox(&mut st.show_cutter,tr_label("Tool"));
            ui.checkbox(&mut st.head, tr_label("Head")).on_hover_text(tr_label("The machine's spindle head: off to see the part from above"));
            ui.checkbox(&mut st.show_machine, tr_label("Show the machine"))
                .on_hover_text(tr_label("The table and the column: off to see only the tool and the work"));
            ui.checkbox(&mut st.show_holding, tr_label("Vise / clamps")).on_hover_text(tr_label("The vise, clamps and parallels: off to see the work clear"));
        }
        if ui.button(if st.kind==SimKind::Mill && st.view3d && !st.setup_only{"CAM 3D"}else{tr_label("Close")}).on_hover_text(tr_label("End the simulation")).clicked() {
            close = true;
        }
    });
    // Only the setup: no program to show yet.
    if st.setup_only {
        if close {
            app.draft2d.sim = None;
        }
        return;
    }
    // The control's screen.
    let navy = Color32::from_rgb(14, 30, 70);
    let strip = Color32::from_rgb(38, 72, 150);
    let ink = Color32::from_rgb(222, 236, 255);
    let dim = Color32::from_rgb(130, 152, 196);
    let p = ui.painter_at(panel);
    p.rect_filled(panel, 6.0, navy);
    p.rect_stroke(panel, 6.0, Stroke::new(1.5, Color32::from_rgb(90, 120, 190)), egui::StrokeKind::Inside);
    let mono = |size: f32| egui::FontId::monospace(size);
    let x0 = panel.min.x + 10.0;
    let mut y = panel.min.y + 6.0;
    let pos = st.sim.at(st.time);
    let seg = pos.and_then(|(_, i)| st.sim.segs.get(i).copied());
    let cur = seg.map_or(0, |s| s.line);
    let n_lines = st.sim.lines.len().max(1);
    // Header: the program, the line, the operation.
    let head = Rect::from_min_size(pos2(panel.min.x, y - 6.0), vec2(panel.width(), 22.0));
    p.rect_filled(head, egui::CornerRadius { nw: 6, ne: 6, sw: 0, se: 0 }, strip);
    p.text(pos2(x0, y + 5.0), egui::Align2::LEFT_CENTER, &st.program_label, mono(12.0), Color32::WHITE);
    p.text(pos2(panel.max.x - 10.0, y + 5.0), egui::Align2::RIGHT_CENTER, format!("N{:05}", cur + 1), mono(12.0), Color32::from_rgb(255, 225, 120));
    y += 20.0;
    // The operations: the one running lit, a click goes to the start of one.
    let mut jump = None;
    let heads = &st.operation_heads;
    let now = heads.iter().rposition(|(l, _)| *l <= cur);
    for (k, (line, text)) in heads.iter().enumerate() {
        let r = Rect::from_min_size(pos2(panel.min.x + 4.0, y + k as f32 * 15.0), vec2(panel.width() - 8.0, 14.0));
        let on = Some(k) == now;
        if on {
            p.rect_filled(r, 2.0, Color32::from_rgb(40, 110, 70));
        }
        let tool = text.split(" - T").nth(1).and_then(|r| r.split_whitespace().next()).and_then(|n| n.parse::<u32>().ok()).unwrap_or(0);
        p.rect_filled(Rect::from_min_size(pos2(r.max.x - 12.0, r.min.y + 3.0), vec2(8.0, 8.0)), 2.0, tool_colour(&st.tool_order, tool));
        let mut t = format!("{} {}", if on { "▶" } else { " " }, text);
        if t.chars().count() > 42 {
            t = t.chars().take(41).collect::<String>() + "…";
        }
        p.text(
            pos2(r.min.x + 4.0, r.center().y),
            egui::Align2::LEFT_CENTER,
            t,
            mono(11.0),
            if on { Color32::WHITE } else { Color32::from_rgb(130, 230, 160) },
        );
        if ui.interact(r, ui.id().with(("nc_op", k)), egui::Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
            if st.preview {
                st.preview_tool = Some(tool);
            } else {
                jump = Some(*line);
            }
            // And it opens for changing on the 3D view.
            st.playing=false;st.edit_op = Some(k);
            st.draft = None;
            st.picked.clear();
            st.picking = false;
        }
    }
    if st.preview {
        let r = Rect::from_min_size(pos2(panel.min.x + 4.0, y + heads.len() as f32 * 15.0), vec2(panel.width() - 8.0, 14.0));
        let all = st.preview_tool.is_none();
        if all {
            p.rect_filled(r, 2.0, Color32::from_rgb(40, 110, 70));
        }
        p.text(
            pos2(r.min.x + 4.0, r.center().y),
            egui::Align2::LEFT_CENTER,
            "  ALL TOOL PATHS",
            mono(11.0),
            if all { Color32::WHITE } else { Color32::from_rgb(130, 230, 160) },
        );
        if ui.interact(r, ui.id().with("nc_op_all"), egui::Sense::click()).clicked() {
            st.preview_tool = None;
        }
        y += 15.0;
    }
    y += heads.len().max(1) as f32 * 15.0 + 4.0;
    // The program, the line being run lit, a third of the way down.
    let state_h = 236.0;
    let list = Rect::from_min_max(pos2(panel.min.x + 4.0, y), pos2(panel.max.x - 4.0, (panel.max.y - state_h).max(y + 60.0)));
    p.rect_filled(list, 2.0, Color32::from_rgb(8, 20, 50));
    let row = 15.0;
    let rows = ((list.height() - 4.0) / row).floor().max(1.0) as usize;
    let first = cur.saturating_sub(rows / 3).min(n_lines.saturating_sub(rows));
    for k in 0..rows {
        let li = first + k;
        let Some(text) = st.sim.lines.get(li) else { break };
        let r = Rect::from_min_size(pos2(list.min.x, list.min.y + 2.0 + k as f32 * row), vec2(list.width(), row));
        let lit = li == cur;
        if lit {
            p.rect_filled(r, 2.0, Color32::from_rgb(255, 214, 80));
        }
        let colour = if lit {
            Color32::from_rgb(10, 20, 40)
        } else if text.trim_start().starts_with('(') {
            Color32::from_rgb(110, 210, 140)
        } else if li < cur {
            dim
        } else {
            ink
        };
        let mut t = format!("{:>5} {}", li + 1, text);
        let max_chars = ((r.width() - 10.0) / 6.9).max(8.0) as usize;
        if t.chars().count() > max_chars {
            t = t.chars().take(max_chars.saturating_sub(1)).collect::<String>() + "…";
        }
        p.text(pos2(r.min.x + 4.0, r.center().y), egui::Align2::LEFT_CENTER, t, mono(11.5), colour);
        if ui.interact(r, ui.id().with(("nc_line", li)), egui::Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
            jump = Some(li);
        }
    }
    // The position, the distance to go and the state.
    let mut y = list.max.y + 8.0;
    let lathe = st.kind == SimKind::Lathe;
    let (here, to) = match (pos, seg) {
        (Some((q, _)), Some(s)) => ([q[0] - st.zero[0], q[1] - st.zero[1], q[2] - st.zero[2]], [s.b[0] - q[0], s.b[1] - q[1], s.b[2] - q[2]]),
        _ => ([0.0; 3], [0.0; 3]),
    };
    let axes: Vec<(&str, f64, f64)> = if lathe {
        vec![("X", here[1] * 2.0, to[1] * 2.0), ("Z", here[0], to[0])]
    } else {
        vec![("X", here[0], to[0]), ("Y", here[1], to[1]), ("Z", here[2], to[2])]
    };
    p.text(pos2(x0, y), egui::Align2::LEFT_TOP, "ABSOLUTE", mono(10.5), dim);
    p.text(pos2(panel.max.x - 10.0, y), egui::Align2::RIGHT_TOP, "DIST TO GO", mono(10.5), dim);
    y += 14.0;
    for (name, v, d) in &axes {
        p.text(pos2(x0, y), egui::Align2::LEFT_TOP, format!("{name}{v:>10.3}"), mono(19.0), Color32::WHITE);
        p.text(pos2(panel.max.x - 10.0, y + 4.0), egui::Align2::RIGHT_TOP, format!("{d:>9.3}"), mono(13.0), Color32::from_rgb(160, 200, 255));
        y += 24.0;
    }
    y += 4.0;
    p.line_segment([pos2(x0, y), pos2(panel.max.x - 10.0, y)], Stroke::new(1.0, Color32::from_rgb(60, 90, 160)));
    y += 6.0;
    let (tool, rpm, feed, rapid) = seg.map_or((0, 0.0, 0.0, true), |s| (s.tool, s.rpm, s.feed, s.rapid));
    let mode = if rapid { "G00".to_string() } else { modal(&st.sim.lines, cur) };
    let cells =
        [("T", format!("{tool:02}")), ("S", format!("{rpm:.0}")), ("F", if rapid { "RAPID".into() } else { format!("{feed:.0}") }), ("MODE", mode)];
    let cw = (panel.width() - 20.0) / 4.0;
    for (k, (name, v)) in cells.iter().enumerate() {
        let cx = x0 + k as f32 * cw;
        p.text(pos2(cx, y), egui::Align2::LEFT_TOP, *name, mono(10.0), dim);
        let c = if *name == "F" && rapid { Color32::from_rgb(255, 120, 120) } else { Color32::from_rgb(255, 225, 120) };
        p.text(pos2(cx, y + 12.0), egui::Align2::LEFT_TOP, v, mono(14.0), c);
    }
    y += 34.0;
    // How far through.
    let total = st.sim.minutes.max(1e-9);
    let frac = (st.time / total).clamp(0.0, 1.0) as f32;
    let track = Rect::from_min_size(pos2(x0, y), vec2(panel.width() - 20.0, 8.0));
    p.rect_filled(track, 4.0, Color32::from_rgb(30, 50, 100));
    p.rect_filled(Rect::from_min_size(track.min, vec2(track.width() * frac, 8.0)), 4.0, Color32::from_rgb(80, 210, 130));
    y += 12.0;
    p.text(
        pos2(x0, y),
        egui::Align2::LEFT_TOP,
        format!("RUN {}  /  {}   {:.0}%   LINE {}/{}", time_text(st.time), time_text(total), frac * 100.0, cur + 1, n_lines),
        mono(10.5),
        ink,
    );
    y += 16.0;
    // Only two alarm rows fit in the panel. Keep alarms_now() complete for inspection.
    let n = st.fx_alarms.partition_point(|a| a.0 <= st.time + 1e-12);
    let cuts = st.stock.as_ref().map(|s| &s.alarms).or_else(|| st.bar.as_ref().map(|b| &b.alarms));
    let alarms: Vec<_> = st.fx_alarms[..n].iter().rev().map(|a| (a.1, a.2.clone(), a.3))
        .chain(cuts.into_iter().flat_map(|v| v.iter().rev().cloned()))
        .chain(st.preflight_stops.iter().map(|text| (0, text.clone(), Vec2::ZERO))).take(2).collect();
    if st.risk_reached || !st.preflight_stops.is_empty() || !st.fx_alarms.is_empty() {
        let label=if st.risk_reached {"ALARM  |  Check clearance"}else{"Check setup  |  Review risks"};
        p.text(pos2(panel.left()-14.,panel.top()+12.),egui::Align2::RIGHT_TOP,label,mono(15.),Color32::from_rgb(255,120,100));
    }
    if alarms.is_empty() {
        p.text(pos2(x0, y), egui::Align2::LEFT_TOP, "NO ALARM", mono(11.0), Color32::from_rgb(120, 220, 150));
    }
    for (k, (line, what, _)) in alarms.iter().take(2).enumerate() {
        let r = Rect::from_min_size(pos2(x0, y + k as f32 * 15.0), vec2(panel.width() - 20.0, 14.0));
        let mut t = if *line == 0 { format!("CHECK: {what}") } else { format!("ALARM N{}: {what}", line + 1) };
        if t.chars().count() > 40 {
            t = t.chars().take(39).collect::<String>() + "…";
        }
        p.text(r.left_center(), egui::Align2::LEFT_CENTER, t, mono(10.5), Color32::from_rgb(255, 110, 110));
        if ui.interact(r, ui.id().with(("nc_alarm", k)), egui::Sense::click()).clicked() {
            jump = Some(*line);
        }
    }
    if let Some(l) = jump
        && let Some(s) = st.sim.segs.iter().find(|s| s.line >= l)
    {
        st.time = s.t0 + 1e-9;
        st.playing = false;
    }
    // The operation picked on the control's screen, to change on the spot: its tool, speeds,
    // steps and the area it cuts (picked on the model), applied and the program made again.
    let mut apply: Option<(usize, Value, Option<Vec<[f64; 2]>>, bool)> = None;
    if let Some(k) = st.edit_op
        && st.view3d
    {
        let page = &app.session.doc.draft2d;
        let enabled: Vec<usize> = page.cam.iter().enumerate().filter(|(_, o)| o.enabled).map(|(i, _)| i).collect();
        if let Some(&index) = enabled.get(k)
            && let Some(op) = page.cam.get(index)
        {
            let lib = page.tool_library();
            let length_hint = st.preview_lengths(op.tool);
            let draft = st.draft.get_or_insert_with(||EditDraft {
                tab:1,assembly:lib.iter().find(|t|t.number==op.tool).cloned(),coolant:op.coolant,depth:op.depth,peck:op.peck,retract:op.retract,safe:op.safe_z,angle:op.angle,
                tool: op.tool,
                rpm: op.rpm,
                feed: op.feed,
                plunge: op.plunge,
                spiral: op.spiral,
                stepover_mm: op.stepover * op.diameter,
                step_down: op.step_down,
                stock: op.stock,
            });
            let (_, _, view) = layout(vis);
            let r = Rect::from_min_size(view.min + vec2(10.0, 46.0), vec2(548.0, 486.0));
            st.edit_card = Some(r);
            let mut close_edit=false;
            egui::Area::new(egui::Id::new("cam3d-operation-editor")).fixed_pos(r.min).order(egui::Order::Foreground).movable(false).default_size(r.size()).show(ui.ctx(),|ui|{
            ui.set_min_size(r.size());
            let r=Rect::from_min_size(ui.min_rect().min,r.size());
            ui.painter().rect_filled(r, 8.0, Color32::from_rgba_unmultiplied(20, 26, 36, 238));
            ui.painter().rect_stroke(r, 8.0, Stroke::new(1.0, Color32::from_rgb(90, 120, 190)), egui::StrokeKind::Inside);
            let mut child = ui.new_child(egui::UiBuilder::new().max_rect(r.shrink(10.0)));
            let v = child.visuals_mut();
            v.override_text_color = Some(Color32::from_gray(232));
            for (w, g) in [(&mut v.widgets.inactive, 52u8), (&mut v.widgets.hovered, 72), (&mut v.widgets.active, 90), (&mut v.widgets.open, 72)] {
                w.bg_fill = Color32::from_gray(g);
                w.weak_bg_fill = Color32::from_gray(g);
                w.fg_stroke = Stroke::new(1.0, Color32::from_gray(232));
            }
            v.extreme_bg_color = Color32::from_gray(40);

            child.horizontal(|ui|{
                ui.heading(tr_label("Operation setup"));
                ui.colored_label(Color32::LIGHT_BLUE,format!("OP {:02}    {}",index+1,op.name));
                if ui.button(tr_label("Close")).clicked(){close_edit=true;}
            });
            child.separator();
            let is3d=op.kind.is_3d();
            child.horizontal_top(|ui|{
              ui.allocate_ui_with_layout(vec2(148.,296.),egui::Layout::top_down(egui::Align::Min),|ui|{
                ui.visuals_mut().selection.bg_fill=Color32::from_rgb(0,116,129);
                for (i,n) in ["Geometry","Tool","Levels","Technology","Data","Coolant","Holder"].iter().enumerate(){
                    if ui.add_sized([142.,21.],egui::Button::selectable(draft.tab==i,tr_label(n))).clicked(){draft.tab=i;}
                }
                if let Some(t)=&draft.assembly{assembly_picture(ui,t);}
              });
              ui.separator();
              ui.vertical(|ui|{
                ui.set_width(350.);
                ui.horizontal(|ui|{ui.strong(tr_label("Tool"));
                let now = lib.iter().find(|t| t.number == draft.tool).map_or(format!("T{}", draft.tool), |t| format!("T{} {}", t.number, t.name));
                egui::ComboBox::from_id_salt("sim_edit_tool").width(140.0).selected_text(now).show_ui(ui, |ui| {
                    for t in lib.iter().filter(|t|match op.kind{
                         CamKind::Drill=>t.kind==solidcraft_engine::doc::cam_tools::ToolType::Drill && (t.diameter-op.diameter).abs()<1e-5,
                         CamKind::Finish3d|CamKind::Waterline3d=>t.kind==solidcraft_engine::doc::cam_tools::ToolType::BallMill,
                         CamKind::Rough3d|CamKind::Pocket|CamKind::Profile=>t.kind.mills(),
                         _=>t.kind==lib.iter().find(|old|old.number==op.tool).map_or(t.kind,|old|old.kind)
                       }) {
                        ui.selectable_value(&mut draft.tool, t.number, format!("T{} {}", t.number, t.name));
                    }
                });

                });
                if draft.assembly.as_ref().map(|t|t.number)!=Some(draft.tool){
                    draft.assembly=lib.iter().find(|t|t.number==draft.tool).cloned();
                }
                ui.separator();
                let Some(t)=draft.assembly.as_mut()else{ui.label(tr_label("Select a tool from the library"));return;};
                let mut field=|ui:&mut egui::Ui,label:&str,x:&mut f64,min:f64,max:f64|{
                    ui.horizontal(|ui|{ui.add_sized([148.,21.],egui::Label::new(tr_label(label)));ui.add(egui::DragValue::new(x).range(min..=max).speed(0.05));});
                };
                match draft.tab{
                    0=>{ui.label(format!("Boundary count   {}     Exclusions   {}",op.ids.len(),op.avoid.len()));ui.label(tr_label("Select the area below for 3D operations."));}
                    1=>{
                        use solidcraft_engine::doc::cam_tools::ToolType;
                        ui.label(format!("T{}     {}     /     mm",t.number,t.kind.label()));
                        if matches!(t.kind,ToolType::BallMill|ToolType::FlatMill|ToolType::BullMill){
                            field(ui,"Diameter",&mut t.diameter,0.01,1000.);
                            if t.kind==ToolType::BallMill{t.corner_radius=t.diameter/2.;}
                        }else{ui.label(format!("Diameter    {} mm",t.diameter));}
                        if t.kind==ToolType::BullMill{field(ui,"Corner radius",&mut t.corner_radius,0.,t.diameter/2.);}
                        else{ui.label(format!("Corner radius    {} mm",t.corner_radius));}
                        field(ui,"Cutting length",&mut t.flute_length,0.01,10000.);
                        field(ui,"Outside holder",&mut t.stickout,0.01,10000.);
                        ui.label(format!("{} flutes    /    {}",t.flutes,t.holder));
                        if t.number==op.tool && is3d && let Some((out,cut))=length_hint {
                            ui.small(format!("Current path (mm)   Outside ≥ {out:.2}   Cutting ≥ {cut:.2}"));
                            if ui.button(tr_label("Fit lengths for simulation")).on_hover_text(tr_label("Estimate only. Apply and make again to recheck. Verify real tool dimensions separately.")).clicked() {
                                t.flute_length=t.flute_length.max(cut);
                                t.stickout=t.stickout.max(out).max(t.flute_length);
                            }
                        }
                    }
                    2=>{
                        if !is3d{field(ui,"Depth (mm)",&mut draft.depth,0.01,1000.);}
                        field(ui,"Safe Z (mm)",&mut draft.safe,0.1,10000.);
                        field(ui,"Retract (mm)",&mut draft.retract,0.01,1000.);
                    }
                    3=>{
                        if matches!(op.kind,CamKind::Rough3d|CamKind::Finish3d){
                            ui.horizontal(|ui|{ui.selectable_value(&mut draft.spiral,false,tr_label("Linear"));ui.selectable_value(&mut draft.spiral,true,tr_label("Spiral"));});
                            field(ui,"Angle (deg)",&mut draft.angle,-180.,180.);
                        }
                        if op.kind==CamKind::Drill{field(ui,"Peck Q (0 = G81)",&mut draft.peck,0.,100.);}
                        if t.kind.mills(){
                            field(ui,"Stepover (mm)",&mut draft.stepover_mm,0.02,100.);
                            if op.kind!=CamKind::Finish3d{field(ui,"Step down (mm)",&mut draft.step_down,0.02,100.);}
                            field(ui,"Leave (mm)",&mut draft.stock,0.,10.);
                        }
                    }
                    4=>{
                        field(ui,"Spindle (rpm)",&mut draft.rpm,0.,60000.);
                        field(ui,"Feed (mm/min)",&mut draft.feed,1.,60000.);
                        field(ui,"Plunge (mm/min)",&mut draft.plunge,0.,60000.);
                    }
                    5=>{ui.checkbox(&mut draft.coolant,tr_label("Coolant on during operation"));}
                    _=>{
                        ui.strong(&t.holder);
                        field(ui,"Holder diameter",&mut t.holder_diameter,0.1,10000.);
                        field(ui,"Holder length",&mut t.holder_length,0.1,10000.);
                        field(ui,"Stick-out",&mut t.stickout,0.01,10000.);
                        ui.colored_label(Color32::GOLD,tr_label("Holder check active"));
                    }
                }
                ui.separator();
                if lib.iter().find(|o|o.number==t.number)!=Some(&*t){ui.colored_label(Color32::GOLD,tr_label("New tool number on apply. Check actual tool."));}
                if t.stickout<t.flute_length{ui.colored_label(Color32::LIGHT_RED,tr_label("Check grip: flute length exceeds stick-out."));}
                ui.small(tr_label("Preview only   •   Check feeds and reach after changes"));
              });
            });
            if is3d && draft.tab==0 {
                child.separator();
                child.label(if op.ids.is_empty() {
                    "Area: the whole part".to_string()
                } else {
                    format!("Area: inside {} picked outline(s)", op.ids.len())
                });
                child.horizontal_wrapped(|ui| {
                    if ui
                        .selectable_label(st.picking, "Pick area on 3D")
                        .on_hover_text(tr_label("Click round the area to cut on the model, then Apply"))
                        .clicked()
                    {
                        st.picking = !st.picking;
                    }
                    if !st.picked.is_empty() && ui.small_button(format!("Undo point ({})", st.picked.len())).clicked() {
                        st.picked.pop();
                    }
                    if (!op.ids.is_empty() || !st.picked.is_empty()) && ui.small_button(tr_label("Whole part")).clicked() {
                        st.picked.clear();
                        apply = Some((index, json!({"index": index, "ids": []}), None, false));
                    }
                });
            }
            child.horizontal(|ui| {
                if ui.button(tr_label("Apply and make again")).clicked() {
                    let tool = draft.assembly.as_ref();
                    let dia = tool.map_or(op.diameter, |t| t.diameter);
                    let mut p = json!({
                        "index": index, "assembly": tool,"coolant":draft.coolant,"safe_z":draft.safe,"retract":draft.retract,"angle":draft.angle,"rpm": draft.rpm, "feed": draft.feed, "plunge": draft.plunge,
                        "stepover": (draft.stepover_mm / dia.max(0.01)).clamp(0.01, 1.0), "stock": draft.stock,
                    });
                    if matches!(op.kind, CamKind::Rough3d | CamKind::Finish3d) {
                        p["spiral"] = json!(draft.spiral);
                    }
                    if !is3d{p["depth"]=json!(draft.depth);}
                    if op.kind==CamKind::Drill{p["peck"]=json!(draft.peck);}
                    if op.kind != CamKind::Finish3d {
                        p["step_down"] = json!(draft.step_down);
                    }
                    let area = (st.picked.len() >= 3).then(|| st.picked.iter().map(|q| [q[0], q[1]]).collect());
                    apply = Some((index, p, area, true));
                }
            });
            });
            if close_edit {
                st.edit_op = None;
                st.draft = None;
                st.picking = false;
                st.picked.clear();
            }
        }
    }
    if close && st.kind==SimKind::Mill && st.view3d && !app.session.model.state().bodies.is_empty(){
        if let Err(e)=start_manual3(app){app.set_status(e,true);}
        else if let Some(n)=inspect && let Some(m)=app.draft2d.sim.as_mut().and_then(|s|s.manual.as_mut()){
            app.draft2d.cam_tool_sel=Some(n);
            app.draft2d.cam_lib_open=true;
            m.pane=2;
            m.message=format!("Review actual T{n} assembly and workholding. Check & simulate again.");
        }
        return;
    }
    if close {
        app.draft2d.sim = None;
        return;
    }
    if let Some((index, p, area, keep)) = apply {
        apply_edit(app, index, p, area, keep);
    }
}

/// An operation changed on the 3D view: its settings (`p`, as for cam.edit), the area picked on
/// the model as its boundary, then the program made again and the simulation set as it was
/// looked at (still showing the paths with `keep`).
pub(crate) fn apply_edit(app: &mut SolveApp, index: usize, p: Value, area: Option<Vec<[f64; 2]>>, keep: bool) {
    if let Some(pts) = area
        && let Ok(r) = app.run("draft2d.add", json!({"shapes": [{"kind": "polyline", "pts": pts, "closed": true}]}))
        && let Some(id) = r["ids"].get(0).and_then(Value::as_str)
    {
        let _ = app.run("cam.edit", json!({"index": index, "ids": [id]}));
    }
    if let Err(e) = app.run("cam.edit", p) {
        app.set_status(format!("CAM: {e}"), true);
    }
    remake(app, keep);
}

/// The program made again (after a change), the simulation as it was looked at; the setup
/// alone shown again when there is no program yet.
pub(crate) fn remake(app: &mut SolveApp, keep: bool) {
    if app.draft2d.sim.as_ref().is_some_and(|s| s.setup_only) {
        let view = app.draft2d.sim.as_ref().map(|s| (s.yaw, s.pitch, s.zoom));
        if let Err(e) = start_setup(app) {
            app.set_status(format!("SETUP: {e}"), true);
        }
        if let (Some(s), Some(v)) = (app.draft2d.sim.as_mut(), view) {
            (s.yaw, s.pitch, s.zoom) = v;
        }
        return;
    }
    let (yaw, pitch, zoom, colouring, preview, preview_tool, lines, head, edit) = match app.draft2d.sim.as_ref() {
        Some(s) => (s.yaw, s.pitch, s.zoom, s.colouring, s.preview, s.preview_tool, s.lines, s.head, s.edit_op),
        None => return,
    };
    match start(app) {
        Ok(()) => {
            if let Some(s) = app.draft2d.sim.as_mut() {
                s.view3d = true;
                s.playing = false;
                (s.yaw, s.pitch, s.zoom, s.colouring, s.lines, s.head) = (yaw, pitch, zoom, colouring, lines, head);
                s.preview = preview || keep;
                s.preview_tool = preview_tool;
                s.edit_op = edit;
            }
            app.set_status("CAM: the program made again", false);
        }
        Err(e) => app.set_status(format!("CAM: {e}"), true),
    }
}

/// The colour of a machined cell: by the tool that cut it, or against the part (`left`: the stock
/// over the part there, mm; None where there is no part under it).
fn face_colour(mode: Colouring, order: &[u32], by: u32, left: Option<f32>) -> Option<Color32> {
    match mode {
        Colouring::Plain | Colouring::ByLayer => None,
        Colouring::ByTool if by > 0 => Some(tool_colour(order, by)),
        Colouring::ByTool => None,
        Colouring::Compare => left.map(|d| {
            // The usual convention: green in tolerance, blues for material left (paler when
            // little), red where it cut into the part.
            if d < -0.05 {
                Color32::from_rgb(230, 50, 50)
            } else if d <= 0.08 {
                Color32::from_rgb(70, 200, 110)
            } else if d <= 0.6 {
                Color32::from_rgb(110, 180, 255)
            } else {
                Color32::from_rgb(40, 90, 220)
            }
        }),
    }
}

/// How far the stock at (x, y), `h` high, stands off the part (mm): over the part's highest point
/// round it (material left, positive) or under its lowest (cut into it, negative); 0 between
/// them, where a cell of the stock straddles a wall or a slope. None where there is no part.
fn part_gap(m: &solidcraft_engine::doc::cam3d::SurfaceMap, x: f64, y: f64, cell: f64, h: f32) -> Option<f32> {
    let n = ((cell.max(m.cell) / m.cell).ceil() as i64).clamp(1, 8);
    let (ci, cj) = (((x - m.lo.x) / m.cell).round() as i64, ((y - m.lo.y) / m.cell).round() as i64);
    let (mut lo, mut hi) = (f32::INFINITY, f32::NEG_INFINITY);
    let mut any_empty = false;
    for dj in -n..=n {
        for di in -n..=n {
            let (a, b) = (ci + di, cj + dj);
            if a < 0 || b < 0 || a >= m.nx as i64 || b >= m.ny as i64 {
                any_empty = true;
                continue;
            }
            match m.z.get(b as usize * m.nx + a as usize).copied().flatten() {
                Some(z) => {
                    lo = lo.min(z);
                    hi = hi.max(z);
                }
                None => any_empty = true,
            }
        }
    }
    if !hi.is_finite() {
        return None;
    }
    // By the part's edge the stock may go down past it (round the outside).
    if any_empty {
        lo = f32::NEG_INFINITY;
    }
    Some(if h > hi {
        h - hi
    } else if h < lo {
        h - lo
    } else {
        0.0
    })
}

/// The colour of a cut face `h` deep (below Z0) by its layer, `step` mm a layer.
fn layer_colour(h: f32, step: f64) -> Option<Color32> {
    const LAYERS: [Color32; 8] = [
        Color32::from_rgb(90, 200, 255),
        Color32::from_rgb(110, 230, 140),
        Color32::from_rgb(255, 220, 90),
        Color32::from_rgb(255, 150, 70),
        Color32::from_rgb(240, 100, 150),
        Color32::from_rgb(170, 120, 255),
        Color32::from_rgb(80, 150, 240),
        Color32::from_rgb(200, 240, 90),
    ];
    if h >= -0.0001 || step <= 0.0 {
        return None;
    }
    let k = ((f64::from(-h) - 1e-6) / step).floor().max(0.0) as usize;
    let c=LAYERS[k % LAYERS.len()];
    let fade=[1.0,0.79,0.93,0.70][k/LAYERS.len()%4];
    Some(Color32::from_rgb((f64::from(c.r())*fade) as u8,(f64::from(c.g())*fade) as u8,(f64::from(c.b())*fade) as u8))
}

/// The colour of a tool's paths in the preview (by its turn in the program).
fn tool_colour(order: &[u32], tool: u32) -> Color32 {
    const COLOURS: [Color32; 8] = [
        Color32::from_rgb(80, 200, 255),
        Color32::from_rgb(255, 170, 60),
        Color32::from_rgb(230, 100, 255),
        Color32::from_rgb(255, 235, 90),
        Color32::from_rgb(90, 230, 120),
        Color32::from_rgb(140, 140, 255),
        Color32::from_rgb(255, 120, 170),
        Color32::from_rgb(180, 255, 90),
    ];
    let k = order.iter().position(|t| *t == tool).unwrap_or(0);
    COLOURS[k % COLOURS.len()]
}

fn sr_dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn sr_cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

fn sr_norm(a: [f32; 3]) -> [f32; 3] {
    let l = sr_dot(a, a).sqrt().max(1e-9);
    [a[0] / l, a[1] / l, a[2] / l]
}

fn hash(n: u64) -> f32 {
    let mut x = n.wrapping_mul(0x9E37_79B9_7F4A_7C15);
    x ^= x >> 29;
    x = x.wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x ^= x >> 32;
    (x % 10_000) as f32 / 10_000.0
}

/// The 3D view: the machine, the stock as it is being cut and the tool in its holder, drawn with
/// depth and light (see `sim_render`), from the angles and closeness on the controls.
pub fn draw_3d(app: &mut SolveApp, ui: &mut egui::Ui, rect: Rect) {
    use crate::sim_render::{self as sr, CutterLook, mats};
    use solidcraft_engine::doc::cam_tools::ToolType;
    let Some(st) = app.draft2d.sim.as_mut() else { return };
    if !st.view3d {
        return;
    }
    let wall = ui.input(|i| i.time);
    let pos = st.sim.at(st.time);
    let seg = pos.and_then(|(_, i)| st.sim.segs.get(i).copied());
    let ghost=st.manual.as_ref().filter(|m|m.tool).and_then(|m|m.path.as_ref()).map(|v|v.moves[v.index]);
    let tool_no = ghost.map_or_else(||seg.map_or(0, |s| s.tool),|q|q.3);
    let tool = st.tools.iter().find(|t| t.number == tool_no).cloned();
    let cutter = st.cutter(tool_no);
    let rpm = seg.map_or(0.0, |s| s.rpm);
    let cutting = seg.is_some_and(|s| !s.rapid);
    // Shown turning slower than it does (once a second for each 3000 rpm), or it would only flicker.
    let turn = (wall * std::f64::consts::TAU * (rpm / 3000.0)).rem_euclid(std::f64::consts::TAU) as f32;
    // The picture is made again only when what it shows changed.
    let interacting = ui.input(|i| i.pointer.any_down()) && ui.rect_contains_pointer(rect);
    // A camera orbit should use the interactive mesh, including keyboard navigation.
    let moving = ui.ctx().data_mut(|data| {
        let key = ui.id().with("cam_view_motion");
        let value = (st.yaw, st.pitch, st.zoom);
        let last = data.get_temp::<(f64, f64, f64)>(key);
        data.insert_temp(key, value);
        last.is_some_and(|v| v != value)
    });
    if moving { ui.ctx().request_repaint(); }
    let quality: u8 = if st.hd { 3 } else if st.playing || interacting || moving {
        0
    } else if cfg!(target_arch = "wasm32") {
        1
    } else {
        2
    };
    let sig = {
        use std::hash::{Hash, Hasher};
        let mut hs = std::collections::hash_map::DefaultHasher::new();
        for v in [
            st.time,
            st.yaw,
            st.pitch,
            st.zoom,
            st.layer_step,
            f64::from(rect.width()),
            f64::from(rect.height()),
            f64::from(ui.ctx().pixels_per_point()),
        ] {
            v.to_bits().hash(&mut hs);
        }
        (st.applied, quality, st.preview, st.preview_tool, st.show_cutter, st.head, st.setup_only, st.colouring as u8, st.kind as u8).hash(&mut hs);
        (st.show_machine, st.show_holding).hash(&mut hs);
        format!("{:?}", st.fixture).hash(&mut hs);
        ghost.map(|q|(q.1.map(f64::to_bits),q.3)).hash(&mut hs);
        if st.playing {
            // The spindle turns during playback.
            ((wall * 30.0) as i64).hash(&mut hs);
        }
        hs.finish()
    };
    let p3 = pos.map(|(p, _)| [p[0] as f32, p[1] as f32, p[2] as f32]);
    let cached = st.last3d.filter(|c| c.0 == sig && st.tex3d.is_some()).map(|c| (c.1, c.2, c.3, c.4));
    let (cam, w, h, size) = if let Some(c) = cached {
        c
    } else {
        // The machine and the stock: built again only when they changed, not when the view turns.
        let scene_sig = {
            use std::hash::{Hash, Hasher};
            let mut hs = std::collections::hash_map::DefaultHasher::new();
            for v in [st.time, st.zoom, st.layer_step] {
                v.to_bits().hash(&mut hs);
            }
            (st.applied, quality, st.preview, st.preview_tool, st.show_cutter, st.head, st.setup_only, st.colouring as u8, st.kind as u8).hash(&mut hs);
        (st.show_machine, st.show_holding).hash(&mut hs);
            format!("{:?}", st.fixture).hash(&mut hs);
        ghost.map(|q|(q.1.map(f64::to_bits),q.3)).hash(&mut hs);
            if st.playing {
                ((wall * 30.0) as i64).hash(&mut hs);
            }
            hs.finish()
        };
        let (sc, centre, size) = match st.scene3d.as_ref().filter(|c| c.0 == scene_sig) {
            Some(c) => (c.1.clone(), c.2, c.3),
            None => {
                let mut sc = sr::Scene::default();
                // What the camera looks at, and how big the scene is.
                let mut centre = [0.0f32; 3];
                let mut size = 200.0f32;
                if let (Some(man),Some(map))=(&st.manual,&st.part){
                    centre=[(map.lo.x+map.size.x*0.5) as f32,(map.lo.y+map.size.y*0.5) as f32,map.floor as f32*0.5];
                    size=map.size.x.max(map.size.y) as f32;
                    for t in &man.tris{sc.flat(t[0],t[1],t[2],mats::STOCK);}
                    if let Some(q)=ghost{
                        let p=q.1.map(|v|v as f32);
                            let t = tool.as_ref();
                            let stick = t.map_or(30.0, |t| t.stickout) as f32;
                            let look = match t.map(|t| t.kind) {
                                Some(ToolType::BallMill) => CutterLook::Ball,
                                Some(ToolType::BullMill) => CutterLook::Bull,
                                Some(ToolType::Drill) => CutterLook::Drill,
                                Some(ToolType::SpotDrill) => CutterLook::Spot,
                                Some(ToolType::Tap) => CutterLook::Tap,
                                Some(ToolType::ChamferMill) => CutterLook::Chamfer,
                                Some(ToolType::FaceMill) => CutterLook::FaceMill,
                                _ => CutterLook::EndMill,
                            };
                            let d = (cutter.r * 2.0) as f32;
                            sr::cutter(
                                &mut sc,
                                p,
                                look,
                                d,
                                cutter.corner as f32,
                                t.map_or(3, |t| t.flutes),
                                t.map_or(stick, |t| t.flute_length as f32),
                                stick,
                                t.map_or(1.0, |t| t.pitch as f32),
                                0.,
                            );
                    }
                }else if let Some(stock) = &st.stock {
                    let (x0, y0) = (stock.lo.x as f32, stock.lo.y as f32);
                    let (x1, y1) = (x0 + (stock.nx as f64 * stock.cell) as f32, y0 + (stock.ny as f64 * stock.cell) as f32);
                    let zb = stock.bottom as f32;
                    let (w, d) = (x1 - x0, y1 - y0);
                    size = w.max(d).max(60.0);
                    centre = [(x0 + x1) / 2.0, (y0 + y1) / 2.0, zb / 2.0];
                    let (tx0, tx1, ty0, ty1) = (x0 - 0.3 * w - 60.0, x1 + 0.3 * w + 60.0, y0 - 0.25 * d - 50.0, y1 + 0.25 * d + 50.0);
                    let beam = st.kind == SimKind::Beam;
                    if beam {
                        // A cutting table: slats under the sheet, side rails, the gantry and the head.
                        sc.cuboid([tx0, ty0, zb - 120.0], [tx1, ty1, zb - 60.0], mats::PAINT_DARK);
                        let n = ((tx1 - tx0) / 25.0) as usize;
                        for k in 0..=n.min(200) {
                            let x = tx0 + 25.0 * k as f32;
                            sc.cuboid([x - 1.0, ty0, zb - 60.0], [x + 1.0, ty1, zb - 0.2], mats::IRON);
                        }
                        for y in [ty0 - 40.0, ty1 + 10.0] {
                            sc.cuboid([tx0, y, zb - 120.0], [tx1, y + 30.0, zb + 40.0], mats::PAINT);
                        }
                        if let Some(p) = p3 {
                            sc.cuboid([p[0] - 40.0, ty0 - 40.0, 140.0], [p[0] + 40.0, ty1 + 40.0, 210.0], mats::PAINT);
                            sc.cuboid([p[0] - 45.0, ty0 - 40.0, 140.0], [p[0] + 45.0, ty1 + 40.0, 146.0], mats::ACCENT);
                            sc.revolve(
                                [p[0], p[1], 3.0],
                                [0.0, 0.0, 1.0],
                                &[(2.0, 0.0), (8.0, 14.0), (14.0, 24.0), (22.0, 30.0), (22.0, 140.0)],
                                32,
                                mats::STEEL,
                                None,
                                None,
                            );
                            if cutting {
                                for k in 0..40u64 {
                                    let seed = (wall * 30.0) as u64 * 97 + k;
                                    let a = hash(seed) * std::f32::consts::TAU;
                                    let r = 1.0 + hash(seed + 7) * 14.0;
                                    let c = [p[0] + a.cos() * r, p[1] + a.sin() * r, zb - 1.0 - hash(seed + 13) * 40.0];
                                    sc.glow_tri(c, [c[0] + 0.8, c[1], c[2] - 3.0], [c[0], c[1] + 0.8, c[2] - 3.0], mats::HOT);
                                }
                                sc.glow_tri([p[0] - 0.8, p[1], 3.0], [p[0] + 0.8, p[1], 3.0], [p[0], p[1], zb], mats::HOT);
                            }
                        }
                    } else {
                        // The table a parallel's height under the stock, the parallels, the clamps where
                        // they were put clear of the moves.
                        let tt = st.fixture.as_ref().map_or(zb, |f| f.table_top() as f32);
                        let slot_y = st.fixture.as_ref().map_or(centre[1], |f| f.slot_y as f32);
                        if st.show_machine {
                            sr::table(&mut sc, [tx0, ty0, tt - 120.0], [tx1, ty1, tt], cam_sim::SLOT_PITCH as f32, slot_y);
                        }
                        if let Some(fx) = st.fixture.as_ref().filter(|_| st.show_holding) {
                            let pb = zb - cam_sim::PARALLEL_H as f32;
                            for y in &fx.parallels {
                                let y = *y as f32;
                                sc.cuboid([x0 - 5.0, y - 6.0, pb], [x1 + 5.0, y + 6.0, zb], mats::STEEL);
                            }
                            if let Some(v) = &fx.vise {
                                sr::vise(&mut sc, v.xc as f32, v.width as f32, v.y0 as f32, v.y1 as f32, v.jaw_top as f32, pb, tt);
                            }
                            for c in &fx.clamps {
                                sr::clamp(&mut sc, c, fx.top as f32, tt);
                            }
                        }
                        // The column behind the table.
                        let cy0 = ty1 + 140.0;
                        if st.show_machine {
                            sc.cuboid([centre[0] - 220.0, cy0, tt - 120.0], [centre[0] + 220.0, cy0 + 260.0, 700.0], mats::PAINT);
                            sc.cuboid([centre[0] - 221.0, cy0 - 1.0, 300.0], [centre[0] + 221.0, cy0 + 10.0, 330.0], mats::ACCENT);
                        }
                        // (No tool in the path preview: nothing moves yet, and the paths show clear.)
                        if let Some(p) = p3.filter(|_| st.show_cutter) {
                            let t = tool.as_ref();
                            let stick = t.map_or(30.0, |t| t.stickout) as f32;
                            let look = match t.map(|t| t.kind) {
                                Some(ToolType::BallMill) => CutterLook::Ball,
                                Some(ToolType::BullMill) => CutterLook::Bull,
                                Some(ToolType::Drill) => CutterLook::Drill,
                                Some(ToolType::SpotDrill) => CutterLook::Spot,
                                Some(ToolType::Tap) => CutterLook::Tap,
                                Some(ToolType::ChamferMill) => CutterLook::Chamfer,
                                Some(ToolType::FaceMill) => CutterLook::FaceMill,
                                _ => CutterLook::EndMill,
                            };
                            let d = (cutter.r * 2.0) as f32;
                            sr::cutter(
                                &mut sc,
                                p,
                                look,
                                d,
                                cutter.corner as f32,
                                t.map_or(3, |t| t.flutes),
                                t.map_or(stick, |t| t.flute_length as f32),
                                stick,
                                t.map_or(1.0, |t| t.pitch as f32),
                                turn,
                            );
                            let (hd, hl) = t.map_or((50.0, 60.0), |t| (t.holder_diameter as f32, t.holder_length as f32));
                            let top = sr::holder(&mut sc, [p[0], p[1], p[2] + stick], d, hd, hl, turn);
                            if st.head && st.show_machine && st.zoom < 4.0 {
                                sr::spindle_head(&mut sc, [p[0], p[1], p[2] + stick + top - 40.0], hd, cy0);
                            }
                        }
                    }
                    // The stock: close up only the cells round the tool, as fine as they are; else at most
                    // about 180 cells a side.
                    let (mut i0, mut i1, mut j0, mut j1) = (0usize, stock.nx, 0usize, stock.ny);
                    if st.zoom > 1.5
                        && let Some(p) = p3
                    {
                        let half = size / st.zoom as f32 * 0.9;
                        let (ci, cj, hc) =
                            (((p[0] - x0) / stock.cell as f32) as i64, ((p[1] - y0) / stock.cell as f32) as i64, (half / stock.cell as f32) as i64);
                        i0 = (ci - hc).clamp(0, stock.nx as i64) as usize;
                        i1 = (ci + hc).clamp(0, stock.nx as i64) as usize;
                        j0 = (cj - hc).clamp(0, stock.ny as i64) as usize;
                        j1 = (cj + hc).clamp(0, stock.ny as i64) as usize;
                    }
                    let floor_z = st.fixture.as_ref().map_or(zb, |f| f.table_top() as f32);
                    // Decimate the visible mesh only. Stock cuts and alarms retain all cells.
                    let pixels = if quality==3{860}else if quality==0{if cfg!(target_arch="wasm32"){250}else{315}}else if quality==1{480}else{620};
                    let step = i1.saturating_sub(i0).max(j1.saturating_sub(j0)).div_ceil(pixels).max(1);
                    let cols: Vec<usize> = (i0..i1).step_by(step).chain(std::iter::once(i1.saturating_sub(1))).collect();
                    let rows: Vec<usize> = (j0..j1).step_by(step).chain(std::iter::once(j1.saturating_sub(1))).collect();
                    let mut pts = Vec::with_capacity(rows.len() * cols.len());
                    let mut ms = Vec::with_capacity(rows.len() * cols.len());
                    for j in &rows {
                        for i in &cols {
                            let h = stock.h.get(j * stock.nx + i).copied().unwrap_or(0.0).max(stock.bottom as f32);
                            // Cut right through: the surface drops to what is under the stock.
                            let floor = if h <= zb + 0.01 { floor_z } else { h };
                            pts.push([x0 + (*i as f32 + 0.5) * stock.cell as f32, y0 + (*j as f32 + 0.5) * stock.cell as f32, floor]);
                            ms.push(if h <= zb + 0.01 {
                                if beam { mats::IRON } else { mats::TABLE }
                            } else if let Some(c) = if st.colouring == Colouring::ByLayer {
                                layer_colour(h, if st.layer_step > 0.0 { st.layer_step } else { 2.0 })
                            } else {
                                None
                            }
                            .or_else(|| {
                                face_colour(
                                    st.colouring,
                                    &st.tool_order,
                                    stock.by.get(j * stock.nx + i).copied().unwrap_or(0),
                                    st.part.as_ref().filter(|_| st.colouring == Colouring::Compare).and_then(|m| {
                                        part_gap(
                                            m,
                                            f64::from(x0) + (*i as f64 + 0.5) * stock.cell,
                                            f64::from(y0) + (*j as f64 + 0.5) * stock.cell,
                                            stock.cell,
                                            h,
                                        )
                                    }),
                                )
                            }) {
                                sr::Mat { col: [f32::from(c.r()) / 255.0, f32::from(c.g()) / 255.0, f32::from(c.b()) / 255.0], ..mats::CUT }
                            } else if h < -0.01 {
                                // Machined faces, a shade darker the deeper they are.
                                let f = 1.0 - 0.25 * (h / zb).clamp(0.0, 1.0);
                                sr::Mat { col: [mats::CUT.col[0] * f, mats::CUT.col[1] * f, mats::CUT.col[2] * f], ..mats::CUT }
                            } else {
                                mats::STOCK
                            });
                        }
                    }
                    sc.grid(&pts, &ms, rows.len(), cols.len(), false);
                    if st.zoom <= 1.5 {
                        // The block's sides, following its edge.
                        let edge = |a: usize, b: usize| (pts[a], pts[b]);
                        let (nr, nc) = (rows.len(), cols.len());
                        let mut sides = Vec::new();
                        for c in 0..nc - 1 {
                            sides.push(edge(c, c + 1));
                            sides.push(edge((nr - 1) * nc + c + 1, (nr - 1) * nc + c));
                        }
                        for r in 0..nr - 1 {
                            sides.push(edge((r + 1) * nc, r * nc));
                            sides.push(edge(r * nc + nc - 1, (r + 1) * nc + nc - 1));
                        }
                        for (a, b) in sides {
                            if a[2].max(b[2]) > zb + 0.01 {
                                sc.quad([a[0], a[1], zb], [b[0], b[1], zb], b, a, mats::STOCK);
                            }
                        }
                    }
                }
                if let Some(bar) = &st.bar {
                    let x0 = bar.x0 as f32;
                    let x1 = x0 + (bar.r.len() as f64 * bar.cell) as f32;
                    let r_bar = bar.r.iter().copied().fold(1.0, f64::max) as f32;
                    size = (x1 - x0).max(r_bar * 4.0) * 0.75 + 40.0;
                    centre = [(x0 + x1) / 2.0 - 20.0, r_bar * 0.5, 0.0];
                    // The bed, headstock and chuck.
                    let bed_z = -r_bar * 2.5 - 90.0;
                    sc.cuboid([x0 - 260.0, -r_bar * 3.0 - 120.0, bed_z - 80.0], [x1 + 220.0, r_bar * 3.0 + 260.0, bed_z], mats::PAINT_DARK);
                    sc.cuboid([x0 - 260.0, -r_bar * 3.0 - 100.0, bed_z], [x0 - 130.0, r_bar * 3.0 + 100.0, r_bar * 3.0 + 120.0], mats::PAINT);
                    sc.cuboid([x0 - 262.0, -r_bar * 3.0 - 102.0, r_bar * 1.5], [x0 - 128.0, r_bar * 3.0 + 102.0, r_bar * 1.5 + 14.0], mats::ACCENT);
                    let spin = (wall * std::f64::consts::TAU * (rpm / 3000.0)).rem_euclid(std::f64::consts::TAU) as f32;
                    sr::chuck(&mut sc, x0 - 10.0, r_bar * 1.9 + 45.0, r_bar.min(bar.r.first().copied().unwrap_or(10.0) as f32), spin);
                    // The bar as it is now, turned round its axis.
                    let step = (bar.r.len() / 220).max(1);
                    let mut prof: Vec<(f32, f32)> = Vec::new();
                    let mut last = -1.0f32;
                    for (i, r) in bar.r.iter().enumerate().step_by(step) {
                        let r = *r as f32;
                        let x = (i as f64 * bar.cell) as f32;
                        if (r - last).abs() > 1e-3 && last >= 0.0 {
                            prof.push((last, x));
                        }
                        prof.push((r, x));
                        last = r;
                    }
                    prof.push((last.max(0.0), x1 - x0));
                    let streak = move |t: f32, _h: f32| if ((t + spin) * 9.0).sin() > 0.97 { mats::CUT } else { mats::STEEL };
                    sc.revolve(
                        [x0 - 10.0, 0.0, 0.0],
                        [1.0, 0.0, 0.0],
                        &prof.iter().map(|(r, x)| (*r, x + 10.0)).collect::<Vec<_>>(),
                        56,
                        mats::STEEL,
                        None,
                        Some(&streak),
                    );
                    if let Some(p) = p3 {
                        sr::turning_tool(&mut sc, [p[0], p[1], 0.0]);
                        if cutting {
                            for k in 0..30u64 {
                                let seed = (wall * 24.0) as u64 * 131 + k;
                                let a = hash(seed) * std::f32::consts::TAU;
                                let r = 2.0 + hash(seed + 5) * 18.0;
                                let c = [p[0] + 3.0 + a.cos() * r * 0.4, p[1] + 3.0 + hash(seed + 9) * 16.0, a.sin() * r];
                                let s = 0.6 + hash(seed + 17) * 1.4;
                                sc.flat(
                                    c,
                                    [c[0] + s, c[1] + s * 0.5, c[2]],
                                    [c[0], c[1] + s, c[2] + s * 0.7],
                                    sr::Mat::new(0.45, 0.50, 0.70, 0.9, 60.0),
                                );
                            }
                        }
                    }
                }
                let sc = std::sync::Arc::new(sc);
                st.scene3d = Some((scene_sig, sc.clone(), centre, size));
                (sc, centre, size)
            }
        };
        if sc.tri.is_empty() {
            return;
        }
        // The camera: round the work, or close round the tool.
        let (yaw, pitch) = (st.yaw.to_radians() as f32, st.pitch.to_radians() as f32);
        let target = match p3 {
            Some(p) if st.manual.is_none() && st.zoom > 1.5 => p,
            _ => centre,
        };
        let dist = size * 2.1 / st.zoom as f32 + 40.0;
        let dir = [pitch.cos() * yaw.sin(), -pitch.cos() * yaw.cos(), pitch.sin()];
        let cam =
            sr::Camera { eye: [target[0] + dir[0] * dist, target[1] + dir[1] * dist, target[2] + dir[2] * dist], target, fov: 38f32.to_radians() };
        let ppp = ui.ctx().pixels_per_point();
        // Use one scale factor for both axes, including on high-DPI displays.
        let max_width=match quality{0=>if cfg!(target_arch="wasm32"){960.}else{1280.},3=>1920.,_=>1600.};
        let factor=ppp.min(max_width/rect.width().max(1.)).min(1080./rect.height().max(1.));
        let (w,h)=((rect.width()*factor).round().max(16.) as usize,(rect.height()*factor).round().max(16.) as usize);
        let ss=if quality==2 && w*h<=1200000{2}else{1};
        let img = sr::render_with(&sc, &cam, w, h, ss, quality < 2);
        let opts = egui::TextureOptions::LINEAR;
        match st.tex3d.as_mut() {
            Some(t) => t.set(img, opts),
            None => st.tex3d = Some(ui.ctx().load_texture("draft2d_sim_3d", img, opts)),
        }
        st.last3d = Some((sig, cam, w, h, size));
        (cam, w, h, size)
    };
    st.view_cam = Some((cam.eye, cam.target, cam.fov, w as f32 / h as f32, rect));
    let painter = ui.painter_at(rect);
    if let Some(t) = &st.tex3d {
        painter.image(t.id(), rect, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
    }
    // The tool path over the picture, as the camera sees it: the operation being run (cut so far
    // in green, rapids in red, what is still to come faint), and the work's X Y Z at G54.
    {
        let fwd = sr_norm([cam.target[0] - cam.eye[0], cam.target[1] - cam.eye[1], cam.target[2] - cam.eye[2]]);
        let right = sr_norm(sr_cross(fwd, [0.0, 0.0, 1.0]));
        let up = sr_cross(right, fwd);
        let f = 1.0 / (cam.fov / 2.0).tan();
        let aspect = w as f32 / h as f32;
        let to_screen = |q: [f64; 3]| -> Option<Pos2> {
            let d = [q[0] as f32 - cam.eye[0], q[1] as f32 - cam.eye[1], q[2] as f32 - cam.eye[2]];
            let c = [sr_dot(d, right), sr_dot(d, up), sr_dot(d, fwd)];
            if c[2] < 1.0 {
                return None;
            }
            let nx = (c[0] * f / aspect / c[2]) * 0.5 + 0.5;
            let ny = 0.5 - (c[1] * f / c[2]) * 0.5;
            Some(pos2(rect.min.x + nx * rect.width(), rect.min.y + ny * rect.height()))
        };
        // The path preview: every move of the program, each tool in its colour, rapids dashed red.
        if let Some(man)=&st.manual{
            if let Some(v)=man.path.as_ref().filter(|_|man.paths){
                let stride=v.moves.len().div_ceil(24000).max(1);
                for (a,b,rapid,_) in v.moves.iter().step_by(stride){
                    if let (Some(x),Some(y))=(to_screen(*a),to_screen(*b)){
                        if *rapid && !man.rapids{continue;}
                        if *rapid{painter.extend(egui::Shape::dashed_line(&[x,y],Stroke::new(1.6,Color32::from_rgb(255,82,72)),6.,4.));}
                        else{painter.line_segment([x,y],Stroke::new(1.15,Color32::from_rgba_unmultiplied(0,219,255,175)));}
                    }
                }
                if let Some(pt)=to_screen(v.moves[v.index].1){painter.circle_stroke(pt,7.,Stroke::new(2.,Color32::GOLD));}
            }
            if man.stock_view||man.pane==1{
                if let Some(map)=&st.part{
                    let part=cam2d::PartBox{lo:map.lo,hi:map.lo+map.size,height:-map.floor};
                    let b=app.session.doc.draft2d.stock_or_default().around(&part);
                    let corner=|i:usize|[if i&1==0{b.lo.x}else{b.hi.x},if i&2==0{b.lo.y}else{b.hi.y},if i&4==0{b.bottom}else{b.top}];
                    for i in 0..8{for bit in [1,2,4]{if i&bit==0 && let (Some(a),Some(z))=(to_screen(corner(i)),to_screen(corner(i|bit))){painter.line_segment([a,z],Stroke::new(1.5,Color32::LIGHT_GREEN));}}}
                }
            }
            if let Some(mouse)=ui.ctx().pointer_hover_pos().filter(|p|rect.contains(*p)&&man.pane==0){
                ui.ctx().set_cursor_icon(egui::CursorIcon::Crosshair);
                painter.arrow(mouse+vec2(-25.,-28.),vec2(23.,26.),Stroke::new(2.5,Color32::GOLD));
                painter.circle_stroke(mouse,6.,Stroke::new(1.5,Color32::WHITE));
            }
            for (r,region) in man.loops.iter().enumerate(){
              if let Some(pt)=region.first().and_then(|l|l.first()).and_then(|x|to_screen(*x)){
                painter.arrow(pt+vec2(28.,-32.),vec2(-28.,32.),Stroke::new(2.5,Color32::GOLD));
                painter.text(pt+vec2(32.,-38.),egui::Align2::CENTER_CENTER,format!("{}",r+1),egui::FontId::proportional(17.),Color32::WHITE);
              }
              for (i,poly) in region.iter().enumerate(){
                let pts:Vec<_>=poly.iter().filter_map(|p|to_screen(*p)).collect();
                if pts.len()==poly.len(){painter.add(egui::Shape::closed_line(pts,Stroke::new(3.,if i==0{Color32::GOLD}else{Color32::LIGHT_RED})));}
            }
            }
            for (p,d,on) in man.holes.iter().filter(|_|!man.area){
                let col=if *on{Color32::from_rgb(255,185,36)}else{Color32::from_rgb(44,230,255)};
                let pts:Vec<_>=(0..=48).filter_map(|k|{let t=k as f64*std::f64::consts::TAU/48.;to_screen([p[0]+d*0.5*t.cos(),p[1]+d*0.5*t.sin(),0.])}).collect();
                painter.add(egui::Shape::line(pts,Stroke::new(2.5,col)));
                if let Some(at)=to_screen(*p){
                    painter.circle_filled(at,if *on{6.}else{3.},col);
                    painter.text(at+vec2(0.,-32.),egui::Align2::CENTER_BOTTOM,format!("Ø{d}"),egui::FontId::proportional(14.),col);
                }
            }
            if st.picked.len()==2{
                let (a,b)=(st.picked[0],st.picked[1]);
                let pts:Vec<_>=[a,[a[0],b[1],0.],b,[b[0],a[1],0.],a].into_iter().filter_map(to_screen).collect();
                painter.add(egui::Shape::line(pts,Stroke::new(3.,Color32::GOLD)));
            }
            painter.text(rect.left_top()+vec2(15.,18.),egui::Align2::LEFT_TOP,"3D   /   Drag to rotate   •   Click to select",egui::FontId::proportional(17.),Color32::WHITE);
        }else if st.setup_only {
            let msg = match st.fixture.as_ref().map(|f| f.vise.is_some()) {
                Some(true) => "SETUP  -  the stock in the vise (fixed jaw at the back, handle to the front);  then  Auto CAM 3D",
                Some(false) => "SETUP  -  the stock on the table under strap clamps;  then  Auto CAM 3D",
                None => "SETUP  -  the stock;  then  Auto CAM 3D",
            };
            let at = pos2(rect.center().x, rect.min.y + 22.0);
            let galley = painter.layout_no_wrap(msg.to_string(), egui::FontId::proportional(15.0), Color32::from_rgb(255, 230, 120));
            let r = Rect::from_center_size(at, galley.size() + vec2(24.0, 12.0));
            painter.rect_filled(r, 6.0, Color32::from_rgba_unmultiplied(20, 24, 30, 220));
            painter.galley(r.min + vec2(12.0, 6.0), galley, Color32::WHITE);
        }
        if st.preview && !st.setup_only {
            let all = st.sim.segs.len();
            // Every move (thinned only for a very long program), faint where passes lie close,
            // so the part shows through them.
            let stride = all.div_ceil(if cfg!(target_arch = "wasm32") { 40_000 } else { 250_000 }).max(1);
            let mut run: Vec<Pos2> = Vec::new();
            let mut colour = Color32::WHITE;
            for s in st.sim.segs.iter().step_by(stride) {
                if stride > 1 && !s.rapid {
                    if st.preview_tool.is_none_or(|t| t==s.tool)
                        && let (Some(a),Some(b)) = (to_screen(s.a),to_screen(s.b)) {
                        let c = tool_colour(&st.tool_order,s.tool).gamma_multiply(if st.preview_tool.is_some() {0.9} else {0.4});
                        painter.line_segment([a,b],Stroke::new(0.9,c));
                    }
                    continue;
                }
                if s.rapid {
                    if run.len() > 1 {
                        painter.add(egui::Shape::line(std::mem::take(&mut run), Stroke::new(0.9, colour)));
                    }
                    run.clear();
                    if st.preview_tool.is_some_and(|t| t != s.tool) {
                        continue;
                    }
                    if let (Some(a), Some(b)) = (to_screen(s.a), to_screen(s.b)) {
                        painter.extend(egui::Shape::dashed_line(
                            &[a, b],
                            Stroke::new(0.8, Color32::from_rgba_unmultiplied(255, 80, 80, 140)),
                            4.0,
                            4.0,
                        ));
                    }
                    continue;
                }
                if st.preview_tool.is_some_and(|t| t != s.tool) {
                    if run.len() > 1 {
                        painter.add(egui::Shape::line(std::mem::take(&mut run), Stroke::new(0.9, colour)));
                    }
                    run.clear();
                    continue;
                }
                let c = tool_colour(&st.tool_order, s.tool).gamma_multiply(if st.preview_tool.is_some() { 0.9 } else { 0.4 });
                if c != colour && run.len() > 1 {
                    painter.add(egui::Shape::line(std::mem::take(&mut run), Stroke::new(0.9, colour)));
                    run.clear();
                }
                colour = c;
                if run.is_empty()
                    && let Some(a) = to_screen(s.a)
                {
                    run.push(a);
                }
                if let Some(b) = to_screen(s.b) {
                    run.push(b);
                }
            }
            if run.len() > 1 {
                painter.add(egui::Shape::line(run, Stroke::new(0.9, colour)));
            }
            let msg = match st.preview_tool {
                Some(t) => format!("PATH PREVIEW  T{t}  -  click another operation on the right, or ALL;  then press  > Run"),
                None => "PATH PREVIEW  -  all tool paths; click an operation on the right to see its own;  then press  > Run".to_string(),
            };
            let at = pos2(rect.center().x, rect.min.y + 22.0);
            let galley = painter.layout_no_wrap(msg, egui::FontId::proportional(15.0), Color32::from_rgb(255, 230, 120));
            let r = Rect::from_center_size(at, galley.size() + vec2(24.0, 12.0));
            painter.rect_filled(r, 6.0, Color32::from_rgba_unmultiplied(20, 24, 30, 220));
            painter.galley(r.min + vec2(12.0, 6.0), galley, Color32::WHITE);
        }
        // The whole program faint (the cuts only), so the other operations show where they go.
        if !st.preview && st.lines {
            let all = st.sim.segs.len();
            let stride = all.div_ceil(if st.playing { 5_000 } else { 20_000 }).max(1);
            let faint = Stroke::new(0.8, Color32::from_rgba_unmultiplied(150, 190, 255, 38));
            let mut run: Vec<Pos2> = Vec::new();
            for s in st.sim.segs.iter().step_by(stride) {
                // Separate sampled segments so missing passes never look like cuts.
                if stride > 1 {
                    if !s.rapid && let (Some(a), Some(b)) = (to_screen(s.a), to_screen(s.b)) {
                        painter.line_segment([a,b], faint);
                    }
                    continue;
                }
                if s.rapid {
                    if run.len() > 1 {
                        painter.add(egui::Shape::line(std::mem::take(&mut run), faint));
                    }
                    run.clear();
                    continue;
                }
                if run.is_empty()
                    && let Some(a) = to_screen(s.a)
                {
                    run.push(a);
                }
                if let Some(b) = to_screen(s.b) {
                    run.push(b);
                }
            }
            if run.len() > 1 {
                painter.add(egui::Shape::line(run, faint));
            }
        }
        if let Some((_, i)) = pos.filter(|_| !st.preview && st.lines) {
            let tool_now = st.sim.segs.get(i).map_or(0, |s| s.tool);
            let mut i0 = i;
            while i0 > 0 && st.sim.segs.get(i0 - 1).is_some_and(|s| s.tool == tool_now) {
                i0 -= 1;
            }
            let mut i1 = i;
            while st.sim.segs.get(i1 + 1).is_some_and(|s| s.tool == tool_now) {
                i1 += 1;
            }
            let step = ((i1 - i0 + 1) / 12_000).max(1);
            // 0: done cutting, 1: done rapid, 2: to come.
            let class = |k: usize, s: &cam_sim::Seg| {
                if k > i {
                    2
                } else if s.rapid {
                    1
                } else {
                    0
                }
            };
            let stroke = |c: u8| match c {
                0 => Stroke::new(1.0, Color32::from_rgba_unmultiplied(70, 230, 120, 150)),
                1 => Stroke::new(1.0, Color32::from_rgb(255, 80, 90)),
                _ => Stroke::new(1.0, Color32::from_rgba_unmultiplied(120, 200, 255, 70)),
            };
            let mut run: Vec<Pos2> = Vec::new();
            let mut run_class = 255u8;
            let mut k = i0;
            while k <= i1 {
                let Some(s) = st.sim.segs.get(k) else { break };
                let c = class(k, s);
                // The segment being cut ends at the tool.
                let b = if k == i { pos.map_or(s.b, |(q, _)| q) } else { s.b };
                if c != run_class {
                    if run.len() > 1 {
                        painter.add(egui::Shape::line(std::mem::take(&mut run), stroke(run_class)));
                    }
                    run.clear();
                    if let Some(a) = to_screen(s.a) {
                        run.push(a);
                    }
                    run_class = c;
                }
                match to_screen(b) {
                    Some(q) => run.push(q),
                    None => {
                        if run.len() > 1 {
                            painter.add(egui::Shape::line(std::mem::take(&mut run), stroke(run_class)));
                        }
                        run.clear();
                    }
                }
                k += if s.rapid || k == i || k + step > i1 { 1 } else { step };
            }
            if run.len() > 1 {
                painter.add(egui::Shape::line(run, stroke(run_class)));
            }
        }
        // The area being picked on the model: its corners and edges, closed.
        if !st.picked.is_empty() && (st.manual.is_none() || st.picked.len()==1) {
            let pts: Vec<Pos2> = st.picked.iter().filter_map(|q| to_screen(*q)).collect();
            if pts.len() > 1 {
                let mut ring = pts.clone();
                if pts.len() > 2 {
                    ring.push(pts[0]);
                }
                painter.add(egui::Shape::line(ring, Stroke::new(2.5, Color32::from_rgb(255, 220, 60))));
            }
            for q in &pts {
                painter.circle(*q, 5.0, Color32::from_rgb(255, 220, 60), Stroke::new(1.5, Color32::BLACK));
            }
        }
        // The work's axes at the program's zero (G54 X0 Y0 Z0).
        let len = (size * 0.18) as f64;
        let z0 = st.zero;
        if let Some(o) = to_screen(z0) {
            painter.circle(o, 4.0, Color32::from_rgb(230, 60, 60), Stroke::new(1.5, Color32::WHITE));
            painter.text(o + egui::vec2(-8.0, 10.0), egui::Align2::RIGHT_TOP, "G54", egui::FontId::monospace(12.0), Color32::from_rgb(255, 120, 120));
            for (d, c, n) in [
                ([z0[0] + len, z0[1], z0[2]], Color32::from_rgb(255, 80, 80), "X"),
                ([z0[0], z0[1] + len, z0[2]], Color32::from_rgb(90, 230, 110), "Y"),
                ([z0[0], z0[1], z0[2] + len], Color32::from_rgb(90, 150, 255), "Z"),
            ] {
                if let Some(e) = to_screen(d) {
                    painter.arrow(o, e - o, Stroke::new(2.0, c));
                    painter.text(e + (e - o).normalized() * 9.0, egui::Align2::CENTER_CENTER, n, egui::FontId::monospace(12.0), c);
                }
            }
        }
    }
    // Dragged round with the mouse; closer or further with the slider on the right.
    // Not over the card for changing an operation: its number fields are dragged, not the view.
    let over_card = st.edit_op.is_some() && st.edit_card.zip(ui.ctx().pointer_latest_pos()).is_some_and(|(c, p)| c.contains(p));
    let sense = if over_card { egui::Sense::hover() } else { egui::Sense::click_and_drag() };
    let drag = ui.interact(rect, ui.id().with("sim3d_orbit"), sense);
    if drag.clicked() && let Some(mouse)=drag.interact_pointer_pos() && let Some(man)=st.manual.as_mut() && (!man.area || man.mode!=0){
        let (eye,target,fov,aspect,viewport)=st.view_cam.unwrap_or(([0.;3],[0.;3],0.,1.,rect));
        let fwd=sr_norm([target[0]-eye[0],target[1]-eye[1],target[2]-eye[2]]);let right=sr_norm(sr_cross(fwd,[0.,0.,1.]));let up=sr_cross(right,fwd);
        let r=(mouse-viewport.center())*2.;
        let dir=std::array::from_fn::<_,3,_>(|i|fwd[i]+(fov/2.).tan()*(right[i]*r.x*aspect/viewport.width()-up[i]*r.y/viewport.height()));
        if man.area{
            let project=|p:[f64;3]|{
                let q=std::array::from_fn::<_,3,_>(|i|p[i] as f32-eye[i]);
                let factor=viewport.height()*0.5/(sr_dot(q,fwd)*(fov/2.).tan());
                viewport.center()+vec2(sr_dot(q,right),-sr_dot(q,up))*factor
            };
            let picked=(||->Result<Vec<PickLoop>,&str>{
                let face=man.face_at(eye,dir).ok_or("Click inside the model near the edge.")?;
                let loops=man.outline(face,man.mode==2)?;
                if man.mode==1{return Ok(loops);}
                let mut best=10_f32;
                let mut pick=None;
                for poly in loops{
                    let mut dist=f32::INFINITY;
                    for (a,b) in poly.iter().zip(poly.iter().cycle().skip(1)){
                        let start=project(*a);let v=project(*b)-start;
                        let t=((mouse-start).dot(v)/v.length_sq().max(1e-10)).clamp(0.,1.);
                        dist=dist.min(mouse.distance(start+v*t));
                    }
                    if dist<best {best=dist;pick=Some(poly);}
                }
                Ok(vec![pick.ok_or("Click closer to a closed edge.")?])
            })();
            match picked{Ok(loops)=>{if let Some(i)=man.loops.iter().position(|l|*l==loops){man.loops.remove(i);}else{man.loops.push(loops);}
                man.message="Click again to remove. Red = excluded.".into();},Err(e)=>man.message=e.into()}
        }else if dir[2]< -0.001{
            let q=Vec2::new((eye[0]-eye[2]*dir[0]/dir[2]) as f64,(eye[1]-eye[2]*dir[1]/dir[2]) as f64);
            if let Some(h)=man.holes.iter_mut().filter(|(p,d,_)|q.dist(Vec2::new(p[0],p[1]))<=*d*0.6).min_by(|a,b|a.1.total_cmp(&b.1)){h.2=!h.2;}
        }
    }
    if st.picking
        && drag.clicked()
        && let Some(p) = drag.interact_pointer_pos()
        && let Some(hit) = st.ray_hit(p)
        && st.picked.len() < 200
    {
        if st.manual.is_some() && st.picked.len()>=2{st.picked.clear();}
        st.picked.push(hit);
    }
    if drag.dragged() {
        let d = drag.drag_delta();
        st.yaw = (st.yaw - f64::from(d.x) * 0.4).rem_euclid(360.0);
        if st.yaw > 180.0 {
            st.yaw -= 360.0;
        }
        st.pitch = (st.pitch + f64::from(d.y) * 0.3).clamp(5.0, 89.0);
    }
    // The mouse wheel brings it closer or further, like the model's view.
    if drag.hovered() {
        let wheel = ui.input(|i| i.smooth_scroll_delta.y);
        if wheel.abs() > 0.01 && wheel.is_finite() {
            st.zoom = (st.zoom * (f64::from(wheel) * 0.004).exp()).clamp(0.25, 12.0);
        }
    }
    // Closeness, turn and tilt on the right.
    for (k, (value, range, tip, log)) in [
        (&mut st.zoom, 0.25..=12.0, "Closer: follow the tool", true),
        (&mut st.yaw, -180.0..=180.0, "Turn", false),
        (&mut st.pitch, 5.0..=89.0, "Tilt", false),
    ]
    .into_iter()
    .enumerate()
    {
        let r =
            Rect::from_min_size(pos2(rect.max.x - 120.0 + 36.0 * k as f32, rect.min.y + 16.0), vec2(30.0, (rect.height() * 0.4).clamp(60.0, 180.0)));
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(r));
        child.spacing_mut().slider_width = (r.height() - 30.0).max(40.0);
        child.add(egui::Slider::new(value, range).vertical().logarithmic(log).show_value(false)).on_hover_text(tip);
    }
    if !st.setup_only && st.kind==SimKind::Mill {
        let mut rows=vec!["HOLDER CHECK   |   mm   •   Verify before use".to_owned()];
        for (n,(actual,limit,line,object)) in &st.limits {
            if !limit.is_finite() { rows.push(format!("T{n}  UNKNOWN ASSEMBLY"));continue; }
            let bound=*limit;
            let extra=((bound*100.).round()-(actual*100.).floor()).max(0.)/100.;
            rows.push(format!("T{n}  L {actual:.2}  min {bound:.2}  +{extra:.2}  line {}  {object}",line+1));
        }
        rows.push("+3 mm included | Check machine clearance".to_owned());
        if let Some(risk)=st.fx_alarms.first() {
            if risk.2.starts_with("holder below"){
                rows.push("Raw stock envelope. Contact not confirmed.".into());
            }
            rows.push(format!("{} L{}  {}",if st.risk_reached{"RISK"}else{"FIRST"},risk.1+1,risk.2));
        }
        let base=rect.min+vec2(if st.edit_op.is_some() && rect.width()>780.{310.}else{10.},10.);
        let w=(rect.width()-20.).clamp(100.,442.);
        let area=Rect::from_min_size(base,vec2(w,rows.len() as f32*17.+14.));
        painter.rect_filled(area,5.,Color32::from_rgba_unmultiplied(16,23,34,240));
        let pane=painter.with_clip_rect(area.intersect(rect));
        for (j,row) in rows.iter().enumerate(){
            pane.text(base+vec2(9.,6.+17.*j as f32),egui::Align2::LEFT_TOP,row,egui::FontId::monospace(12.),if j==0||j+1==rows.len(){Color32::from_rgb(255,116,96)}else{Color32::WHITE});
        }
    }
    if st.manual.is_some(){return;}
    // The key of the colours.
    let key: Vec<(Color32, String)> = match st.colouring {
        Colouring::Plain => Vec::new(),
        Colouring::ByTool => st.tool_order.iter().map(|t| (tool_colour(&st.tool_order, *t), format!("T{t}"))).collect(),
        Colouring::ByLayer => {
            let step = if st.layer_step > 0.0 { st.layer_step } else { 2.0 };
            let deepest = st.stock.as_ref().map_or(10.0, |s| -s.bottom);
            let n = ((deepest / step).ceil() as usize).max(1);
            let current=pos.map_or(0,|(p,_)|((-p[2]-1e-6)/step).floor().max(0.) as usize);
            let first=current.saturating_sub(3).min(n.saturating_sub(8));
            (first..n.min(first+8))
                .filter_map(|k| {
                    layer_colour(-(step * k as f64 + step * 0.5) as f32, step)
                        .map(|c| (c, format!("Z-{:.2}", step * (k + 1) as f64)))
                })
                .collect()
        }
        Colouring::Compare => vec![
            (Color32::from_rgb(70, 200, 110), "on size".into()),
            (Color32::from_rgb(110, 180, 255), "up to 0.6 left".into()),
            (Color32::from_rgb(40, 90, 220), "more left".into()),
            (Color32::from_rgb(230, 50, 50), "into the part".into()),
        ],
    };
    let mut kx = rect.min.x + 14.0;
    for (c, name) in &key {
        let y = rect.max.y - 34.0;
        painter.rect_filled(Rect::from_min_size(pos2(kx, y - 5.0), vec2(10.0, 10.0)), 2.0, *c);
        let g = painter.layout_no_wrap(name.clone(), egui::FontId::monospace(12.0), Color32::from_gray(230));
        let w = g.size().x;
        painter.galley(pos2(kx + 14.0, y - g.size().y / 2.0), g, Color32::from_gray(230));
        kx += w + 30.0;
    }
    if rpm > 0.0 {
        painter.text(
            pos2(rect.min.x + 14.0, rect.max.y - 14.0),
            egui::Align2::LEFT_BOTTOM,
            format!("Spindle {rpm:.0} rpm (shown slowed)   {}", if cutting { "cutting" } else { "rapid" }),
            egui::FontId::monospace(13.0),
            Color32::from_gray(225),
        );
    }
    if st.playing {
        ui.ctx().request_repaint();
    } else {
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(250));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_control_screen_reads_the_mode_back_through_the_program() {
        let lines: Vec<String> =
            ["%", "O1000", "(3D ROUGH - T3 D12)", "G00 X0 Y0", "G01 Z-1 F200", "X10", "(DRILL - T16 D8)", "G81 Z-20 R2 F100", "X20"]
                .iter()
                .map(|s| s.to_string())
                .collect();
        assert_eq!(modal(&lines, 5), "G01");
        assert_eq!(modal(&lines, 3), "G00");
        assert_eq!(modal(&lines, 8), "G81");
        assert_eq!(modal(&[], 0), "G00");
        // The parts of the screen stay inside what shows and apart.
        let (bar, panel, view) = layout(Rect::from_min_size(pos2(0.0, 100.0), vec2(1200.0, 600.0)));
        assert!(bar.max.y < panel.min.y && view.max.x < panel.min.x && panel.max.x <= 1200.0);
    }

    #[test]
    fn the_stock_is_compared_with_the_part_by_its_heights_round_each_cell() {
        // A part 20 × 20 with its top at Z0 and a step down to Z-5 for X over 10.
        let mut tris = Vec::new();
        for (x0, x1, z) in [(0.0, 10.0, 0.0), (10.0, 20.0, -5.0)] {
            tris.push([[x0, 0.0, z], [x1, 0.0, z], [x1, 20.0, z]]);
            tris.push([[x0, 0.0, z], [x1, 20.0, z], [x0, 20.0, z]]);
        }
        let m = solidcraft_engine::doc::cam3d::SurfaceMap::from_triangles(&tris, 0.25).unwrap();
        assert_eq!(part_gap(&m, 5.0, 10.0, 0.3, 0.0), Some(0.0));
        assert!((part_gap(&m, 5.0, 10.0, 0.3, 0.4).unwrap() - 0.4).abs() < 1e-4);
        assert!((part_gap(&m, 5.0, 10.0, 0.3, -0.5).unwrap() + 0.5).abs() < 1e-4);
        // On the step's wall either height is on size.
        assert_eq!(part_gap(&m, 10.0, 10.0, 0.3, -2.0), Some(0.0));
        // Off the part: nothing to compare.
        assert_eq!(part_gap(&m, 40.0, 10.0, 0.3, -9.0), None);
        let order = [3, 7];
        assert_eq!(face_colour(Colouring::ByTool, &order, 7, None), Some(tool_colour(&order, 7)));
        assert_eq!(face_colour(Colouring::Compare, &order, 7, Some(-0.2)), Some(Color32::from_rgb(230, 50, 50)));
        assert_eq!(face_colour(Colouring::Compare, &order, 7, Some(0.0)), Some(Color32::from_rgb(70, 200, 110)));
        assert_eq!(face_colour(Colouring::Plain, &order, 7, Some(0.0)), None);
    }

    /// A part with a curved top and a dish, programmed with one press and played to the end:
    /// compared with the part, nowhere is it cut into (the passes go up a wall before going on,
    /// the waterline keeps off it).
    #[test]
    fn the_whole_program_on_a_curved_part_cuts_nowhere_into_it() {
        let mut app = crate::SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
        for (id, p) in [
            ("solid.box", r#"{"length": 120, "width": 80, "height": 35}"#),
            ("solid.cylinder", r#"{"diameter": 300, "height": 140, "base": [-10, 40, -115], "axis": "X", "operation": "intersect"}"#),
            ("solid.sphere", r#"{"diameter": 60, "center": [40, 40, 55], "operation": "cut"}"#),
        ] {
            app.run(id, serde_json::from_str(p).unwrap()).unwrap();
        }
        crate::draft2d_ui::enter_cam(&mut app).unwrap();
        crate::draft2d_ui::ribbon(&mut app, "draft2d.ribbon.cam_3d");
        let st = app.draft2d.sim.as_mut().unwrap();
        st.time = st.sim.minutes;
        st.advance();
        let (stock, m) = (st.stock.as_ref().unwrap(), st.part.as_ref().unwrap());
        let mut into = Vec::new();
        let mut on_size = 0;
        for j in 0..stock.ny {
            for i in 0..stock.nx {
                let h = stock.h[j * stock.nx + i];
                let c = stock.centre(i, j);
                match part_gap(m, c.x, c.y, stock.cell, h) {
                    Some(g) if g < -0.05 => into.push((c.x, c.y, h, g, stock.by[j * stock.nx + i])),
                    Some(g) if g <= 0.08 => on_size += 1,
                    _ => {}
                }
            }
        }
        assert!(into.is_empty(), "{} cells cut into the part, e.g. {:?}", into.len(), &into[..into.len().min(5)]);
        // And most of the part's top is finished to size.
        assert!(on_size > stock.nx * stock.ny / 2, "{on_size}");
    }

    /// An operation changed on the 3D view: new speeds and an area picked on the model; the
    /// program is made again with the simulation as it was, the area its boundary.
    #[test]
    fn an_operation_is_changed_and_given_an_area_picked_on_the_3d_view() {
        let mut app = crate::SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
        app.run("solid.box", json!({"length": 60, "width": 40, "height": 20})).unwrap();
        app.run("solid.sphere", json!({"diameter": 30, "center": [30, 20, 25], "operation": "cut"})).unwrap();
        crate::draft2d_ui::enter_cam(&mut app).unwrap();
        crate::draft2d_ui::ribbon(&mut app, "draft2d.ribbon.cam_3d");
        // A point picked: straight down (nearly) on the middle of the dish finds its bottom.
        let st = app.draft2d.sim.as_mut().unwrap();
        st.view_cam = Some(([30.0, 19.0, 200.0], [30.0, 20.0, 0.0], 0.6, 1.0, Rect::from_min_size(Pos2::ZERO, vec2(400.0, 400.0))));
        let hit = st.ray_hit(pos2(200.0, 200.0)).unwrap();
        assert!((hit[0] - 30.0).abs() < 1.0 && (hit[1] - 20.0).abs() < 1.0 && (hit[2] + 10.0).abs() < 1.0, "{hit:?}");
        let index = app.session.doc.draft2d.cam.iter().position(|o| o.kind == CamKind::Finish3d).unwrap();
        st.edit_op = Some(index);
        let area = vec![[18.0, 8.0], [42.0, 8.0], [42.0, 32.0], [18.0, 32.0]];
        apply_edit(&mut app, index, json!({"index": index, "rpm": 5000, "feed": 700}), Some(area), true);
        let op = &app.session.doc.draft2d.cam[index];
        assert_eq!((op.rpm, op.feed, op.ids.len()), (5000.0, 700.0, 1));
        let st = app.draft2d.sim.as_ref().expect("the simulation again");
        assert!(st.preview && st.view3d && !st.playing && st.edit_op == Some(index));
        // Its passes keep inside the area picked.
        let g = app.run("cam.gcode", json!({})).unwrap();
        let code = g["gcode"].as_str().unwrap();
        let from = code.find("(3D FINISH").unwrap();
        let xs: Vec<f64> = code[from..]
            .lines()
            .take_while(|l| !l.starts_with("M09") && !l.starts_with("M05"))
            .filter(|l| l.starts_with("G01") || l.starts_with('X'))
            .filter_map(|l| l.split_whitespace().find(|w| w.starts_with('X')).and_then(|w| w[1..].parse().ok()))
            .collect();
        assert!(!xs.is_empty() && xs.iter().all(|x| (17.0..=43.0).contains(x)), "{xs:?}");
    }

    /// A drag on the card for changing an operation is the card's (its number fields), not a turn of
    /// the view under it; off the card it turns the view.
    #[test]
    fn a_drag_on_the_operation_card_does_not_turn_the_view() {
        let mut app = crate::SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
        app.run("solid.box", json!({"length": 60, "width": 40, "height": 20})).unwrap();
        app.run("solid.sphere", json!({"diameter": 30, "center": [30, 20, 25], "operation": "cut"})).unwrap();
        crate::draft2d_ui::enter_cam(&mut app).unwrap();
        crate::draft2d_ui::ribbon(&mut app, "draft2d.ribbon.cam_3d");
        let ctx = egui::Context::default();
        crate::fonts::setup_bundled_fonts(&ctx);
        let mut n = 0u32;
        let mut frame = |app: &mut crate::SolveApp, ev: Vec<egui::Event>| {
            n += 1;
            let mut raw = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1568.0, 820.0))),
                time: Some(f64::from(n) / 12.0),
                focused: true,
                events: ev,
                ..Default::default()
            };
            app.raw_input_hook(&mut raw);
            let mut out = ctx.run_ui(raw, |ui| {
                app.logic(ui.ctx());
                app.ui(ui);
            });
            out.textures_delta.clear();
        };
        let st = app.draft2d.sim.as_mut().expect("the simulation");
        st.view3d = true;
        st.edit_op = app.session.doc.draft2d.cam.iter().position(|o| o.kind == CamKind::Finish3d);
        frame(&mut app, vec![]);
        frame(&mut app, vec![]);
        let card = app.draft2d.sim.as_ref().and_then(|s| s.edit_card).expect("the card is drawn");
        let mut drag = |app: &mut crate::SolveApp, from: Pos2| -> f64 {
            let yaw = app.draft2d.sim.as_ref().map_or(0.0, |s| s.yaw);
            let press = |down| egui::Event::PointerButton {
                pos: from,
                button: egui::PointerButton::Primary,
                pressed: down,
                modifiers: egui::Modifiers::NONE,
            };
            frame(app, vec![egui::Event::PointerMoved(from)]);
            frame(app, vec![press(true)]);
            for k in 1..=10 {
                frame(app, vec![egui::Event::PointerMoved(from + vec2(k as f32 * -6.0, 0.0))]);
            }
            frame(
                app,
                vec![egui::Event::PointerButton {
                    pos: from + vec2(-60.0, 0.0),
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: egui::Modifiers::NONE,
                }],
            );
            app.draft2d.sim.as_ref().map_or(0.0, |s| s.yaw) - yaw
        };
        assert_eq!(drag(&mut app, card.center() + vec2(0.0, -60.0)), 0.0, "the view stays put under the card");
        // The spindle speed is dragged down.
        let rpm = app.draft2d.sim.as_ref().and_then(|s| s.draft.as_ref()).map_or(0.0, |d| d.rpm);
        let _ = drag(&mut app, card.min + vec2(150.0, 63.0));
        let now = app.draft2d.sim.as_ref().and_then(|s| s.draft.as_ref()).map_or(0.0, |d| d.rpm);
        assert!(now != rpm, "the speed changes when dragged");
        assert!(drag(&mut app, card.right_center() + vec2(250.0, 0.0)).abs() > 1.0, "off the card the view turns");
    }

    /// Clamps put by hand: on the stock's top (not sunk into it), their studs in the table's
    /// slots, turned 45 to hold a corner; kept as put when the program is made.
    #[test]
    fn clamps_put_by_hand_stand_on_the_stock_in_the_slots_and_stay_put() {
        use solidcraft_engine::doc::cam_sim::{ClampSpec, SLOT_PITCH, Side};
        let mut app = crate::SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
        crate::draft2d_ui::enter_cam(&mut app).unwrap();
        app.run("solid.box", json!({"length": 100, "width": 60, "height": 20})).unwrap();
        app.draft2d.cam_hold = Hold::Clamps;
        start_setup(&mut app).unwrap();
        let f = app.draft2d.sim.as_ref().and_then(|s| s.fixture.clone()).unwrap();
        // The stock's top stands 1 over Z0 (to be faced): the straps stand on it.
        assert!(f.top > 0.5, "{f:?}");
        let straps: Vec<_> = f.boxes().into_iter().filter(|b| b.2 == "clamp").collect();
        assert!(!straps.is_empty() && straps.iter().all(|b| b.0[2] >= f.top), "{straps:?}");
        let on_slot = |y: f64| ((y - f.slot_y) / SLOT_PITCH - ((y - f.slot_y) / SLOT_PITCH).round()).abs() < 1e-9;
        assert!(f.clamps.iter().all(|c| on_slot(c.stud_at().y)), "{:?}", f.clamps);
        // By hand: one turned 45 on the front, one on the left lying along a slot.
        let specs = vec![ClampSpec { side: Side::Front, along: 10.0, angle: 45.0 }, ClampSpec { side: Side::Left, along: 20.0, angle: 0.0 }];
        app.draft2d.cam_clamps = Some(specs.clone());
        app.draft2d.sim.as_mut().unwrap().refit_clamps(Some(&specs));
        let f = app.draft2d.sim.as_ref().and_then(|s| s.fixture.clone()).unwrap();
        assert_eq!(f.clamps.len(), 2);
        assert!((f.clamps[0].dir.angle().to_degrees() + 45.0).abs() < 1e-6, "{:?}", f.clamps[0]);
        assert!(f.clamps.iter().all(|c| on_slot(c.stud_at().y)), "{:?}", f.clamps);
        // The program made: the clamps are where they were put.
        app.run("cam.auto3d", json!({})).unwrap();
        let g = app.run("cam.gcode", json!({})).unwrap();
        let ops = app.session.doc.draft2d.cam.clone();
        start_with(&mut app, g["gcode"].as_str().unwrap(), &g, ops).unwrap();
        let after = app.draft2d.sim.as_ref().and_then(|s| s.fixture.clone()).unwrap();
        assert_eq!(after.clamps.len(), 2);
        assert!((after.clamps[0].dir.angle().to_degrees() + 45.0).abs() < 1e-6);
    }

    /// The program written from a zero chosen on the stock: the same moves in the same place on
    /// the machine, the position read out from that zero, the setup showing it.
    #[test]
    fn a_zero_chosen_on_the_stock_moves_the_program_not_the_cuts() {
        let mut app = crate::SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
        crate::draft2d_ui::enter_cam(&mut app).unwrap();
        app.run("solid.box", json!({"length": 60, "width": 40, "height": 20})).unwrap();
        app.run("cam.auto3d", json!({})).unwrap();
        start(&mut app).unwrap();
        // The cutting moves (going home is the machine's own place, not the work's).
        let before: Vec<[f64; 3]> = app.draft2d.sim.as_ref().unwrap().sim.segs.iter().filter(|q| !q.rapid).map(|q| q.b).collect();
        let code0 = app.draft2d.sim.as_ref().unwrap().sim.lines.join("\n");
        app.run("cam.stock", json!({"zero_xy": "stock_front_left", "zero_z": "stock_top"})).unwrap();
        remake(&mut app, true);
        let st = app.draft2d.sim.as_ref().unwrap();
        let f = st.fixture.as_ref().unwrap();
        assert_eq!(st.zero, [f.x0, f.y0, f.top], "the zero at the stock's front left corner, on its top");
        let after: Vec<[f64; 3]> = st.sim.segs.iter().filter(|q| !q.rapid).map(|q| q.b).collect();
        assert_eq!(before.len(), after.len());
        assert!(before.iter().zip(&after).all(|(a, b)| (0..3).all(|k| (a[k] - b[k]).abs() < 2e-3)), "the cuts stay where they were");
        assert_ne!(code0, st.sim.lines.join("\n"), "the program's numbers are from the new zero");
        // The setup alone shows it too.
        start_setup(&mut app).unwrap();
        let st = app.draft2d.sim.as_ref().unwrap();
        assert!(st.zero[0] < 0.0 && st.zero[2] > 0.0, "{:?}", st.zero);
    }

    /// Before any program: the stock round the model, held as chosen, shown on the machine.
    #[test]
    fn the_setup_shows_before_any_program_held_as_chosen() {
        let mut app = crate::SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
        crate::draft2d_ui::enter_cam(&mut app).unwrap();
        assert!(start_setup(&mut app).is_err(), "no model: nothing to set up");
        app.run("solid.box", json!({"length": 80, "width": 50, "height": 20})).unwrap();
        app.draft2d.cam_hold = Hold::Vise;
        start_setup(&mut app).unwrap();
        let st = app.draft2d.sim.as_ref().unwrap();
        assert!(st.setup_only && st.view3d && !st.playing);
        assert!(st.fixture.as_ref().is_some_and(|f| f.vise.is_some()));
        // The stock: the part and its allowances (2.5 a side, rounded up to the mm).
        let stock = st.stock.as_ref().unwrap();
        let w = stock.nx as f64 * stock.cell;
        assert!((w - 85.0).abs() < 1.0, "{w}");
        app.draft2d.cam_hold = Hold::Clamps;
        start_setup(&mut app).unwrap();
        let st = app.draft2d.sim.as_ref().unwrap();
        assert!(st.fixture.as_ref().is_some_and(|f| f.vise.is_none() && !f.clamps.is_empty()));
        assert!(app.session.doc.draft2d.cam.is_empty(), "the setup makes no program");
    }
}
