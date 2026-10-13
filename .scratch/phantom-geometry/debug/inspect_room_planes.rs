use sh3d_scene::{SceneGraph, SceneFurnitureModels, SceneMeshPart};
use sh3d_render::{RasterScene, RasterCamera, RasterOptions, rasterize};
fn main() {
    let path=std::env::args().nth(1).unwrap();
    let mut archive=zip::ZipArchive::new(std::fs::File::open(path).unwrap()).unwrap();
    let mut xml=Vec::new();
    std::io::Read::read_to_end(&mut archive.by_name("Home.xml").unwrap(),&mut xml).unwrap();
    let home=sh3d_io::read_home_xml(&xml[..]).unwrap().home;
    println!("camera {:?} {:?} walls_alpha {}",home.active_camera, home.top_camera,home.environment.walls_alpha);
    let graph=SceneGraph::from_home(&home);
    let scene=RasterScene::from_scene(&graph,&SceneFurnitureModels::default());
    for mesh in graph.geometry.meshes().filter(|mesh|mesh.part==SceneMeshPart::RoomCeiling) {
        println!("{} {:?} bounds {:?}",mesh.key,mesh.part,mesh.vertices.iter().map(|v|v.position_cm).fold((glam::Vec3::splat(f32::INFINITY),glam::Vec3::splat(f32::NEG_INFINITY)),|(lo,hi),p|(lo.min(p),hi.max(p))));
    }
    std::fs::create_dir_all("tmp/phantom-geometry").unwrap();
    for (name,camera) in [("top",&home.top_camera),("observer",&home.observer_camera)] {
        let result=rasterize(&scene,&RasterCamera::from_home_camera(camera),&RasterOptions{width:1100,height:600,..Default::default()}).unwrap();
        image::save_buffer(format!("tmp/phantom-geometry/rooms-{name}.png"),&result.rgba,1100,600,image::ColorType::Rgba8).unwrap();
    }
}
