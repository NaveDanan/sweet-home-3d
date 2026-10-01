use glam::Vec2;
use sh3d_render::{ModelRect, PlanDisplayList, PlanDisplayOptions, PlanViewport, PrimitiveGeometry};
fn main() {
    let path = std::env::args().nth(1).unwrap();
    let home = sh3d_io::read_home(std::fs::File::open(path).unwrap()).unwrap().home;
    let display = PlanDisplayList::from_home(&home, PlanViewport::new(ModelRect::new(Vec2::new(-500.0,-500.0),Vec2::new(1500.0,3000.0)),1.0), &PlanDisplayOptions { grid_visible:false, ..Default::default() });
    for p in display.primitives() {
        match &p.geometry {
            PrimitiveGeometry::Polygon { points_cm } | PrimitiveGeometry::Polyline {points_cm, ..} => println!("{:?} {:?} {:?}",p.style.role,p.source,points_cm),
            _=>{}
        }
    }
}
