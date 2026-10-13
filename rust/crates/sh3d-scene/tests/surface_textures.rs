use std::collections::BTreeMap;
use std::fs;
use std::io::Cursor;
use std::path::Path;

use glam::Vec2;
use image::{DynamicImage, ImageFormat, RgbaImage};
use sh3d_core::{Baseboard, ContentProperty, Home, HomeTexture, Level, Room, Wall};
use sh3d_import::ResourceMap;
use sh3d_io::read_home;
use sh3d_scene::{
    ModelContentResolver, ResolvedModelContent, SceneGraph, SceneMeshPart,
    Sh3dArchiveModelResolver, SurfaceTextureOptions, project_surface_textures,
};

#[derive(Default)]
struct MemoryResolver(BTreeMap<String, ResolvedModelContent>);

impl ModelContentResolver for MemoryResolver {
    fn resolve_model(&self, locator: &str) -> Result<ResolvedModelContent, String> {
        self.0
            .get(locator)
            .cloned()
            .ok_or_else(|| format!("missing {locator}"))
    }
}

struct RejectDecodeResolver;

impl ModelContentResolver for RejectDecodeResolver {
    fn resolve_model(&self, locator: &str) -> Result<ResolvedModelContent, String> {
        panic!("quarantined texture {locator:?} reached the decoder")
    }
}

#[test]
fn upstairs_floor_finish_does_not_texture_the_slab_ceiling() {
    let bytes = png_rgba(1, 1, &[210, 190, 160, 255]);
    let resolver = MemoryResolver(BTreeMap::from([(
        "texture".into(),
        ResolvedModelContent::new("texture.png", bytes.clone(), ResourceMap::default(), bytes.len() as u64),
    )]));
    let mut home = Home::default();
    home.levels.extend([("ground", 0.0), ("upper", 300.0)].map(|(id, elevation)| Level {
        id: id.into(), properties: BTreeMap::new(), name: id.to_owned(), elevation,
        floor_thickness: 20.0, height: 300.0, elevation_index: 0,
        background_image: None, visible: true, viewable: true,
    }));
    let mut upper = room();
    upper.level_id = Some("upper".into());
    upper.floor_texture = Some(texture(false));
    home.rooms.push(upper);
    let graph = SceneGraph::from_home(&home);
    let bottom = graph.geometry.meshes().find(|mesh| mesh.part == SceneMeshPart::RoomFloorBottom).unwrap();
    let projected = project_surface_textures(&home, &graph, &resolver, &SurfaceTextureOptions::default());
    assert!(projected.issues.is_empty(), "{:?}", projected.issues);
    assert!(!projected.bindings.iter().any(|binding| binding.mesh_key == bottom.key));
    assert!(projected.bindings.iter().any(|binding| binding.mesh_key == "room-mesh:room:0"));
}

#[test]
fn quarantined_surface_texture_is_not_resolved_or_decoded() {
    let mut home = Home::default();
    let mut room = room();
    room.floor_texture = Some(HomeTexture {
        image: ContentProperty("asset-licence-placeholder:floor".to_owned()),
        ..texture(false)
    });
    home.rooms.push(room);
    let graph = SceneGraph::from_home(&home);

    let projected = project_surface_textures(
        &home,
        &graph,
        &RejectDecodeResolver,
        &SurfaceTextureOptions::default(),
    );

    assert!(projected.textures.is_empty());
    assert!(projected.bindings.is_empty());
    assert!(
        projected
            .issues
            .iter()
            .all(|issue| issue.message.contains("quarantined"))
    );
}

#[test]
fn room_and_wall_transforms_match_java_texture_attributes() {
    let bytes = png_rgba(2, 1, &[255, 0, 0, 255, 0, 0, 255, 128]);
    let resolver = MemoryResolver(BTreeMap::from([(
        "texture".into(),
        ResolvedModelContent::new(
            "texture.png",
            bytes.clone(),
            ResourceMap::default(),
            bytes.len() as u64,
        ),
    )]));
    let mut home = Home::default();
    let mut room = room();
    room.floor_texture = Some(texture(true));
    let mut ceiling_texture = texture(false);
    ceiling_texture.angle = std::f32::consts::FRAC_PI_2;
    room.ceiling_texture = Some(ceiling_texture);
    home.rooms.push(room);
    let mut wall = wall();
    wall.left_side_texture = Some(texture(false));
    wall.right_side_texture = Some(texture(false));
    home.walls.push(wall);
    let graph = SceneGraph::from_home(&home);

    let projected =
        project_surface_textures(&home, &graph, &resolver, &SurfaceTextureOptions::default());
    assert!(projected.issues.is_empty(), "{:?}", projected.issues);
    assert_eq!(projected.textures.len(), 1);
    assert_eq!(projected.bindings.len(), 4);
    let floor = binding(&projected, "room-mesh:room:0");
    assert_vec2(
        floor.transform.transform(Vec2::new(10.0, -20.0)),
        Vec2::ZERO,
    );
    assert_vec2(
        floor.transform.transform(Vec2::new(210.0, -120.0)),
        Vec2::new(1.0, -1.0),
    );
    let ceiling = binding(&projected, "room-mesh:room:3");
    assert_vec2(
        ceiling.transform.transform(Vec2::new(10.0, 20.0)),
        Vec2::new(0.15, -0.4),
    );

    let left_mesh = graph
        .geometry
        .meshes()
        .find(|mesh| mesh.part == SceneMeshPart::WallLeftSide)
        .unwrap();
    assert!(
        left_mesh
            .vertices
            .iter()
            .any(|vertex| vertex.texture_uv_cm.x < 0.0),
        "left-to-right wall orientation is encoded before S*R*T"
    );
    assert_eq!(projected.semantic_hash64(), 2_871_423_732_113_297_715);
}

#[test]
fn physical_finish_changes_invalidate_surface_identity_and_removal_restores_it() {
    let mut projected = sh3d_scene::SceneSurfaceTextures::default();
    let inherited_identity = projected.semantic_hash64();
    projected.finishes.push(sh3d_scene::SceneFinishBinding {
        source_id: "room".into(),
        slot: Some(sh3d_scene::SceneMaterialSlot::RoomFloor),
        finish: sh3d_core::finishes::Finish::default(),
        normal: None,
        roughness: None,
        metallic: None,
        ao: None,
        height: None,
    });
    let coated_identity = projected.semantic_hash64();
    assert_ne!(coated_identity, inherited_identity);
    projected.finishes[0].finish.glossiness = 0.9;
    assert_ne!(projected.semantic_hash64(), coated_identity);
    let gloss_identity = projected.semantic_hash64();
    projected.finishes[0].finish.relief = 1.7;
    assert_ne!(projected.semantic_hash64(), gloss_identity);
    projected.finishes.clear();
    assert_eq!(projected.semantic_hash64(), inherited_identity);
}

#[test]
fn supplied_real_surface_textures_resolve_without_mutating_archive() {
    let path = Path::new(r"C:\Users\naved\OneDrive\Documents\our-new-home-v2.sh3d");
    if !path.exists() {
        return;
    }

    let before = fs::metadata(path).unwrap().len();
    let loaded = read_home(fs::File::open(path).unwrap()).unwrap();
    let graph = SceneGraph::from_home(&loaded.home);
    let resolver = Sh3dArchiveModelResolver::new(path);
    let first = project_surface_textures(
        &loaded.home,
        &graph,
        &resolver,
        &SurfaceTextureOptions::default(),
    );
    let second = project_surface_textures(
        &loaded.home,
        &graph,
        &resolver,
        &SurfaceTextureOptions::default(),
    );
    assert!(first.issues.is_empty(), "{:?}", first.issues);
    assert!(first.textures.len() >= 3);
    assert!(first.bindings.len() > 20);
    assert_eq!(first.semantic_hash64(), second.semantic_hash64());
    assert_eq!(fs::metadata(path).unwrap().len(), before);
}

#[test]
fn baseboard_texture_binding_uses_own_or_inherited_wall_home_texture() {
    let bytes = png_rgba(1, 1, &[20, 40, 60, 255]);
    let resolver = MemoryResolver(BTreeMap::from([(
        "texture".into(),
        ResolvedModelContent::new(
            "texture.png",
            bytes.clone(),
            ResourceMap::default(),
            bytes.len() as u64,
        ),
    )]));
    let mut home = Home::default();
    let mut wall = wall();
    wall.left_side_texture = Some(texture(false));
    wall.left_side_baseboard = Some(Baseboard {
        thickness: 2.0,
        height: 8.0,
        color: None,
        texture: None,
    });
    wall.right_side_baseboard = Some(Baseboard {
        thickness: 2.0,
        height: 8.0,
        color: None,
        texture: Some(texture(false)),
    });
    home.walls.push(wall);
    let graph = SceneGraph::from_home(&home);
    let projected =
        project_surface_textures(&home, &graph, &resolver, &SurfaceTextureOptions::default());
    assert!(projected.issues.is_empty(), "{:?}", projected.issues);
    assert!(
        projected
            .bindings
            .iter()
            .any(|binding| binding.mesh_key == "wall-baseboard-mesh:wall:left")
    );
    assert!(
        projected
            .bindings
            .iter()
            .any(|binding| binding.mesh_key == "wall-baseboard-mesh:wall:right")
    );
}

fn texture(fitting_area: bool) -> HomeTexture {
    HomeTexture {
        catalog_id: None,
        name: "Test".into(),
        creator: None,
        image: ContentProperty("texture".into()),
        width: 100.0,
        height: 50.0,
        x_offset: 0.25,
        y_offset: 0.5,
        angle: 0.0,
        scale: 2.0,
        fitting_area,
        left_to_right_oriented: true,
    }
}

fn room() -> Room {
    Room {
        id: "room".into(),
        properties: BTreeMap::new(),
        points: vec![
            Vec2::new(10.0, 20.0),
            Vec2::new(210.0, 20.0),
            Vec2::new(210.0, 120.0),
            Vec2::new(10.0, 120.0),
        ],
        name: None,
        name_x_offset: 0.0,
        name_y_offset: 0.0,
        name_style: None,
        name_angle: 0.0,
        area_visible: false,
        area_x_offset: 0.0,
        area_y_offset: 0.0,
        area_style: None,
        area_angle: 0.0,
        floor_visible: true,
        floor_color: Some(0xff_ff_ff),
        floor_texture: None,
        floor_shininess: 0.0,
        ceiling_visible: true,
        ceiling_color: Some(0xff_ff_ff),
        ceiling_texture: None,
        ceiling_shininess: 0.0,
        ceiling_flat: false,
        level_id: None,
    }
}

fn wall() -> Wall {
    Wall {
        id: "wall".into(),
        properties: BTreeMap::new(),
        x_start: 0.0,
        y_start: 0.0,
        x_end: 100.0,
        y_end: 0.0,
        thickness: 10.0,
        height: Some(250.0),
        height_at_end: None,
        arc_extent: None,
        level_id: None,
        wall_at_start_id: None,
        wall_at_end_id: None,
        left_side_color: Some(0xff_ff_ff),
        left_side_texture: None,
        left_side_shininess: 0.0,
        left_side_baseboard: None,
        right_side_color: Some(0xff_ff_ff),
        right_side_texture: None,
        right_side_shininess: 0.0,
        right_side_baseboard: None,
        symmetric: true,
        pattern: None,
        top_color: None,
    }
}

fn binding<'a>(
    textures: &'a sh3d_scene::SceneSurfaceTextures,
    key: &str,
) -> &'a sh3d_scene::SceneSurfaceTextureBinding {
    textures
        .bindings
        .iter()
        .find(|binding| binding.mesh_key == key)
        .unwrap()
}

fn assert_vec2(actual: Vec2, expected: Vec2) {
    assert!(
        (actual - expected).length() < 1.0e-5,
        "{actual:?} != {expected:?}"
    );
}

fn png_rgba(width: u32, height: u32, rgba: &[u8]) -> Vec<u8> {
    let image = RgbaImage::from_raw(width, height, rgba.to_vec()).unwrap();
    let mut output = Cursor::new(Vec::new());
    DynamicImage::ImageRgba8(image)
        .write_to(&mut output, ImageFormat::Png)
        .unwrap();
    output.into_inner()
}
