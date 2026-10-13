use std::collections::BTreeMap;
use std::fs::File;
use std::io::Write;
use std::path::Path;

use glam::Vec2;
use image::codecs::png::PngEncoder;
use image::{ExtendedColorType, ImageEncoder};
use sh3d_core::{
    ContentProperty, DoorOrWindowData, FurnitureKind, Home, HomePieceOfFurniture, HomeTexture,
    Room, Sash, Wall,
};
use sh3d_render::{
    FurniturePlanImageKind, ModelRect, PlanAssetCache, PlanAssetIssueKind, PlanAssetLimits,
    PlanContentSource, PlanDisplayList, PlanDisplayOptions, PlanLayer, PlanViewport, RasterRepeat,
    StyleRole,
};
use tempfile::TempDir;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

fn png(width: u32, height: u32, rgba: &[u8]) -> Vec<u8> {
    let mut bytes = Vec::new();
    PngEncoder::new(&mut bytes)
        .write_image(rgba, width, height, ExtendedColorType::Rgba8)
        .unwrap();
    bytes
}

fn archive(entries: &[(&str, &[u8])]) -> (TempDir, std::path::PathBuf) {
    let temp = TempDir::new().unwrap();
    let path = temp.path().join("assets.sh3d");
    let mut zip = ZipWriter::new(File::create(&path).unwrap());
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    for (name, bytes) in entries {
        zip.start_file(*name, options).unwrap();
        zip.write_all(bytes).unwrap();
    }
    zip.finish().unwrap();
    (temp, path)
}

fn texture(locator: &str, fitting_area: bool) -> HomeTexture {
    HomeTexture {
        catalog_id: None,
        name: "Synthetic".into(),
        creator: None,
        image: ContentProperty(locator.into()),
        width: 20.0,
        height: 10.0,
        x_offset: 0.25,
        y_offset: 0.5,
        angle: std::f32::consts::FRAC_PI_2,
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
            Vec2::new(0.0, 0.0),
            Vec2::new(100.0, 0.0),
            Vec2::new(100.0, 60.0),
            Vec2::new(0.0, 60.0),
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
        floor_color: None,
        floor_texture: Some(texture("1", false)),
        floor_shininess: 0.0,
        ceiling_visible: false,
        ceiling_color: None,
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
        x_start: -80.0,
        y_start: 100.0,
        x_end: 80.0,
        y_end: 100.0,
        thickness: 12.0,
        height: None,
        height_at_end: None,
        arc_extent: None,
        level_id: None,
        wall_at_start_id: None,
        wall_at_end_id: None,
        left_side_color: None,
        left_side_texture: None,
        left_side_shininess: 0.0,
        left_side_baseboard: None,
        right_side_color: None,
        right_side_texture: None,
        right_side_shininess: 0.0,
        right_side_baseboard: None,
        symmetric: true,
        pattern: None,
        top_color: None,
    }
}

fn display_options() -> PlanDisplayOptions {
    PlanDisplayOptions {
        grid_visible: false,
        compass: sh3d_render::CompassDisplay {
            visible: false,
            ..Default::default()
        },
        ..Default::default()
    }
}

fn viewport() -> PlanViewport {
    PlanViewport::new(
        ModelRect::new(Vec2::new(-200.0, -200.0), Vec2::new(300.0, 300.0)),
        1.0,
    )
}

#[test]
fn plan_icon_room_texture_group_and_door_passes_are_source_ordered() {
    let icon = png(
        2,
        2,
        &[
            32, 64, 96, 255, 64, 96, 128, 255, 96, 128, 160, 255, 128, 160, 192, 128,
        ],
    );
    let floor = png(1, 1, &[220, 140, 60, 255]);
    let (_temp, path) = archive(&[("0", &icon), ("1", &floor)]);

    let mut child = HomePieceOfFurniture::new("child", "Chair", 40.0, 20.0, 60.0);
    child.x = 50.0;
    child.y = 100.0;
    child.angle = std::f32::consts::FRAC_PI_4;
    child.model_mirrored = true;
    child.width_in_plan = Some(60.0);
    child.depth_in_plan = Some(30.0);
    child.plan_icon = Some(ContentProperty("0".into()));
    child.color = Some(0x80_40_20);
    let mut textured = child.clone();
    textured.id = "textured-child".into();
    textured.x = 120.0;
    textured.color = None;
    textured.texture = Some(texture("1", false));
    let mut group = HomePieceOfFurniture::new("group", "Group", 50.0, 30.0, 60.0);
    group.kind = FurnitureKind::Group;
    group.children.push(child.clone());
    group.children.push(textured.clone());

    let mut door_piece = HomePieceOfFurniture::new("door", "Door", 80.0, 20.0, 210.0);
    door_piece.x = 0.0;
    door_piece.y = 100.0;
    door_piece.movable = false;
    door_piece.door_or_window = true;
    door_piece.kind = FurnitureKind::DoorOrWindow(DoorOrWindowData {
        wall_thickness: 0.5,
        wall_distance: 0.25,
        wall_cut_out_on_both_sides: true,
        cut_out_shape: Some("M0,0 v1 h1 v-1 z".into()),
        sashes: vec![Sash {
            x_axis: 0.0,
            y_axis: 0.5,
            width: 0.75,
            start_angle: 0.0,
            end_angle: std::f32::consts::FRAC_PI_2,
        }],
        ..DoorOrWindowData::default()
    });

    let mut home = Home::default();
    home.rooms.push(room());
    home.walls.push(wall());
    home.furniture.push(group);
    home.furniture.push(door_piece);

    let mut cache = PlanAssetCache::new(PlanContentSource::sh3d_archive(&path));
    let first_assets = cache.resolve_for_home(&home);
    let second_assets = cache.resolve_for_home(&home);
    assert!(first_assets.issues.is_empty(), "{:?}", first_assets.issues);
    assert_eq!(
        first_assets.canonical_hash64(),
        second_assets.canonical_hash64()
    );
    let child_image = first_assets.furniture(&child.id).unwrap();
    assert_eq!(child_image.kind, FurniturePlanImageKind::PlanIcon);
    let textured_image = first_assets.furniture(&textured.id).unwrap();
    assert_eq!(&textured_image.image.rgba8[..3], &[220, 140, 60]);
    assert_eq!(textured_image.image.rgba8[3], 255);
    assert_eq!(cache.cache_len(), 4); // two raw images + color and texture variants

    let display = PlanDisplayList::from_home_with_assets(
        &home,
        viewport(),
        &display_options(),
        &first_assets,
    );
    let repeated = PlanDisplayList::from_home_with_assets(
        &home,
        viewport(),
        &display_options(),
        &first_assets,
    );
    assert_eq!(display.canonical_hash64(), repeated.canonical_hash64());

    let room = display
        .primitives()
        .iter()
        .find(|primitive| primitive.style.role == StyleRole::RoomFloorTexture)
        .unwrap();
    let room_fill = room.style.raster_fill.as_ref().unwrap();
    assert_eq!(room_fill.repeat, RasterRepeat::Repeat);
    assert_eq!(room_fill.opacity, 0.75);
    assert!((room_fill.x_axis_cm - Vec2::new(0.0, 40.0)).length() < 0.001);
    assert!((room_fill.y_axis_cm - Vec2::new(-20.0, 0.0)).length() < 0.001);

    let furniture = display
        .primitives()
        .iter()
        .find(|primitive| {
            primitive
                .source
                .as_ref()
                .is_some_and(|source| source.id == child.id)
                && primitive.style.role == StyleRole::FurniturePlanImage
        })
        .unwrap();
    let fill = furniture.style.raster_fill.as_ref().unwrap();
    assert!(fill.x_axis_cm.x < 0.0 && fill.x_axis_cm.y < 0.0);
    assert!((fill.x_axis_cm.length() - 60.0).abs() < 0.001);
    assert!((fill.y_axis_cm.length() - 30.0).abs() < 0.001);
    assert_eq!(fill.image.rgba8[7], 255);

    let door_roles = display
        .primitives()
        .iter()
        .filter(|primitive| {
            primitive
                .source
                .as_ref()
                .is_some_and(|source| source.id.as_str() == "door")
        })
        .map(|primitive| primitive.style.role)
        .collect::<Vec<_>>();
    assert_eq!(
        door_roles,
        [
            StyleRole::DoorWindowCutout,
            StyleRole::DoorWindowSash,
            StyleRole::Furniture,
            StyleRole::FurnitureOutline,
        ]
    );
    assert!(display.is_layer_ordered());
    assert!(
        display
            .primitives()
            .iter()
            .all(|primitive| primitive.layer <= PlanLayer::Labels)
    );
}

#[test]
fn catalog_jar_urls_resolve_icons_and_multipart_model_siblings() {
    let temp = TempDir::new().unwrap();
    let path = temp.path().join("catalog.sh3f");
    let icon = png(1, 1, &[12, 34, 56, 200]);
    let model =
        b"mtllib model.mtl\nv -1 0 -1\nv -1 0 1\nv 1 0 1\nv 1 0 -1\nusemtl top\nf 1 2 3 4\n";
    let material = b"newmtl top\nKd 0.2 0.7 0.4\n";
    let mut zip = ZipWriter::new(File::create(&path).unwrap());
    let options = SimpleFileOptions::default();
    for (name, bytes) in [
        ("icons/item.png", icon.as_slice()),
        ("models/item/model.obj", model.as_slice()),
        ("models/item/model.mtl", material.as_slice()),
    ] {
        zip.start_file(name, options).unwrap();
        zip.write_all(bytes).unwrap();
    }
    zip.finish().unwrap();
    let file_url = format!("file:///{}", path.to_string_lossy().replace('\\', "/"));

    let mut icon_piece = HomePieceOfFurniture::new("catalog-icon", "Icon", 20.0, 20.0, 20.0);
    icon_piece.icon = Some(ContentProperty(format!("jar:{file_url}!/icons/item.png")));
    let mut icon_cache = PlanAssetCache::new(PlanContentSource::standalone(temp.path()))
        .with_furniture_view(sh3d_render::FurniturePlanView::CatalogIcon);
    let icon_result = icon_cache.resolve_furniture(&icon_piece).unwrap().unwrap();
    assert_eq!(icon_result.kind, FurniturePlanImageKind::CatalogIcon);
    assert_eq!(&icon_result.image.rgba8[..], &[12, 34, 56, 200]);

    let mut model_piece = HomePieceOfFurniture::new("catalog-model", "Model", 40.0, 30.0, 20.0);
    model_piece.model = Some(ContentProperty(format!(
        "jar:{file_url}!/models/item/model.obj"
    )));
    let mut model_cache = PlanAssetCache::new(PlanContentSource::standalone(temp.path()));
    let model_result = model_cache
        .resolve_furniture(&model_piece)
        .unwrap()
        .unwrap();
    assert_eq!(model_result.kind, FurniturePlanImageKind::ModelTopView);
    assert!(
        model_result
            .image
            .rgba8
            .chunks_exact(4)
            .any(|pixel| pixel[3] > 0 && pixel[1] > pixel[0])
    );
}

#[test]
fn obj_model_is_a_deterministic_top_view_and_cache_limits_fail_closed() {
    let model = b"v -1 0 -1\nv -1 0 1\nv 1 0 1\nv 1 0 -1\nf 1 2 3 4\n";
    let oversized = vec![7_u8; 256];
    let (_temp, path) = archive(&[("2/model.obj", model), ("3", &oversized)]);

    let mut piece = HomePieceOfFurniture::new("model-piece", "Model", 80.0, 40.0, 30.0);
    piece.model = Some(ContentProperty("2/model.obj".into()));
    let mut cache = PlanAssetCache::new(PlanContentSource::sh3d_archive(&path));
    let first = cache.resolve_furniture(&piece).unwrap().unwrap();
    let second = cache.resolve_furniture(&piece).unwrap().unwrap();
    assert_eq!(first.kind, FurniturePlanImageKind::ModelTopView);
    assert_eq!(first.image.semantic_hash64, second.image.semantic_hash64);
    assert!(first.image.rgba8.chunks_exact(4).any(|pixel| pixel[3] > 0));

    let mut limited_home = Home::default();
    let mut limited_piece = HomePieceOfFurniture::new("limited", "Limited", 10.0, 10.0, 10.0);
    limited_piece.icon = Some(ContentProperty("3".into()));
    limited_home.furniture.push(limited_piece);
    let limits = PlanAssetLimits {
        image: sh3d_render::PlanImageLimits {
            max_encoded_bytes: 32,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut limited = PlanAssetCache::new(PlanContentSource::sh3d_archive(path))
        .with_furniture_view(sh3d_render::FurniturePlanView::CatalogIcon)
        .with_limits(limits);
    let assets = limited.resolve_for_home(&limited_home);
    assert_eq!(assets.issues.len(), 1);
    assert_eq!(assets.issues[0].kind, PlanAssetIssueKind::Limit);
}

#[test]
fn real_fixture_model_projection_is_read_only_and_repeatable() {
    let path = Path::new(r"C:\Users\naved\OneDrive\Documents\our-new-home-v2.sh3d");
    if !path.exists() {
        return;
    }
    let before = path.metadata().unwrap();
    let home = sh3d_io::read_home(File::open(path).unwrap()).unwrap().home;
    let piece = home
        .furniture
        .iter()
        .filter(|piece| piece.model.is_some() && piece.plan_icon.is_none() && !piece.door_or_window)
        .min_by_key(|piece| piece.model_size.unwrap_or(u64::MAX))
        .expect("real fixture should have model furniture");

    let mut first_cache = PlanAssetCache::new(PlanContentSource::sh3d_archive(path));
    let first = first_cache.resolve_furniture(piece).unwrap().unwrap();
    let mut second_cache = PlanAssetCache::new(PlanContentSource::sh3d_archive(path));
    let second = second_cache.resolve_furniture(piece).unwrap().unwrap();
    assert_eq!(first.kind, FurniturePlanImageKind::ModelTopView);
    assert_eq!(first.image.semantic_hash64, second.image.semantic_hash64);
    assert!(first.image.rgba8.chunks_exact(4).any(|pixel| pixel[3] != 0));

    let after = path.metadata().unwrap();
    assert_eq!(before.len(), after.len());
    assert_eq!(before.modified().unwrap(), after.modified().unwrap());
}
