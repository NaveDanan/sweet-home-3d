use eframe::egui::{self, Color32, Pos2, Stroke};
use sh3d_render::{ModelRect, PlanDisplayList, PlanDisplayOptions, PlanViewport, PrimitiveGeometry};
fn main() {
    let home = sh3d_io::read_home(std::fs::File::open(std::env::args().nth(1).unwrap()).unwrap()).unwrap().home;
    let display = PlanDisplayList::from_home(&home, PlanViewport::new(ModelRect::new(glam::Vec2::new(-500.0,-500.0),glam::Vec2::new(1500.0,3000.0)),1.0), &PlanDisplayOptions { grid_visible:false, ..Default::default() });
    let ctx = egui::Context::default();
    let mut failures = 0;
    for p in display.primitives() {
        let mut shapes = vec![];
        let points = match &p.geometry {
            PrimitiveGeometry::Polygon {points_cm} => {
                let points: Vec<_> = points_cm.iter().map(|p|Pos2::new(p.x,p.y)).collect();
                if p.style.fill.is_some() {
                    let xy:Vec<_> = points.iter().flat_map(|p|[p.x as f64,p.y as f64]).collect();
                    let _ = xy;
                    shapes.push(sh3d_app::plan_paint::polygon_fill(&points,Color32::GRAY));
                }
                if p.style.stroke.is_some() { shapes.push(sh3d_app::plan_paint::outline(points.clone(),true,Stroke::new(1.0,Color32::BLACK))); }
                points
            }
            PrimitiveGeometry::Polyline {points_cm,closed} => {
                let points:Vec<_>=points_cm.iter().map(|p|Pos2::new(p.x,p.y)).collect();
                shapes.push(sh3d_app::plan_paint::outline(points.clone(),*closed,Stroke::new(1.0,Color32::BLACK))); points
            }
            _=>continue
        };
        let bounds = egui::Rect::from_points(&points).expand(4.0);
        let output = ctx.run_ui(egui::RawInput::default(), |ui| { let painter=ui.ctx().layer_painter(egui::LayerId::background()); for shape in shapes.clone() {painter.add(shape);} });
        let meshes=ctx.tessellate(output.shapes,1.0);
        let invalid:Vec<_>=meshes.iter().filter_map(|p|match &p.primitive {egui::epaint::Primitive::Mesh(m)=>Some(m),_=>None}).flat_map(|m|&m.vertices).filter(|v|!v.pos.is_finite() || !bounds.contains(v.pos)).collect();
        if !invalid.is_empty() {failures+=1;println!("{:?} {:?}: {} escaped vertices, first {:?}, bounds {:?}",p.style.role,p.source,invalid.len(),invalid[0].pos,bounds);}
    }
    assert_eq!(failures,0,"plan paint generates phantom geometry");
}
