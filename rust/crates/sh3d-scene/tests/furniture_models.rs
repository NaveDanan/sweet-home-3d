use std::collections::BTreeMap;
use std::fs;
use std::io::Cursor;
use std::path::{Path, PathBuf};

use glam::Vec3;
use image::{DynamicImage, ImageFormat, RgbaImage};
use sh3d_core::{
    ContentProperty, FurnitureKind, Home, HomePieceOfFurniture, HomeTexture, Level, ObjectId,
    Transformation,
};
use sh3d_import::ResourceMap;
use sh3d_io::read_home;
use sh3d_scene::{
    FurnitureModelOptions, ModelContentResolver, ModelCullFace, ResolvedModelContent,
    Sh3dArchiveModelResolver, project_furniture_models,
};

fn repository_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../..")
}

fn java_fixture(name: &str) -> PathBuf {
    repository_root().join(format!(
        "sweethome3d-code-r9047-trunk/SweetHome3D/test/com/eteks/sweethome3d/junit/resources/{name}"
    ))
}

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

#[test]
fn optical_intent_preserves_legacy_glass_without_reclassifying_generic_alpha() {
    let cases = [
        ("optical", 0.5, 4, true),
        ("refractive", 0.5, 6, true),
        ("transparent", 0.5, 7, true),
        ("ray_transmission", 0.5, 9, true),
        ("clear_GLASS", 0.5, 1, true),
        ("optical_crystal", 0.72, 3, true),
        ("verre_clair", 0.5, 1, true),
        ("vitre_window", 0.5, 3, true),
        ("sheer_curtain", 0.5, 1, false),
        ("cotton_cloth", 0.5, 3, false),
        ("pool_water", 0.72, 3, false),
        ("leaf_alpha", 1., 1, false),
        ("opaque_glass", 1., 4, false),
        ("almost_opaque_glass", 0.999, 7, false),
        ("invisible_glass", 0., 7, false),
    ];
    let mut obj = String::from("mtllib optical.mtl\nv 0 0 0\nv 1 0 0\nv 0 1 0\n");
    let mut mtl = String::new();
    for (name, opacity, illumination, _) in cases {
        obj.push_str(&format!("g {name}\nusemtl {name}\nf 1 2 3\n"));
        mtl.push_str(&format!(
            "newmtl {name}\nKd 1 1 1\nd {opacity}\nillum {illumination}\n"
        ));
    }
    let size = (obj.len() + mtl.len()) as u64;
    let mut resources = ResourceMap::default();
    resources.insert("optical.mtl", mtl.into_bytes()).unwrap();
    let resolver = MemoryResolver(BTreeMap::from([(
        "optical".into(),
        ResolvedModelContent::new("optical.obj", obj.into_bytes(), resources, size),
    )]));
    let mut home = Home::default();
    let mut piece = HomePieceOfFurniture::new("optical", "Optical fixture", 10., 10., 10.);
    piece.model = Some(ContentProperty("optical".into()));
    home.furniture.push(piece);
    let models = project_furniture_models(&home, &resolver, &FurnitureModelOptions::default());
    assert!(models.issues.is_empty(), "{:?}", models.issues);
    for (name, _, _, expected) in cases {
        let material = models.assets[0]
            .materials
            .iter()
            .find(|material| material.name == name)
            .unwrap();
        assert_eq!(material.thin_translucent, expected, "{name}");
    }
}

struct RejectDecodeResolver;

impl ModelContentResolver for RejectDecodeResolver {
    fn resolve_model(&self, locator: &str) -> Result<ResolvedModelContent, String> {
        panic!("quarantined model {locator:?} reached the decoder")
    }
}

#[test]
fn context_edits_reuse_decoded_models_through_transform_delete_and_undo() {
    let resolver = MemoryResolver(BTreeMap::from([("box".into(), box_content())]));
    let options = FurnitureModelOptions::default();
    let mut home = Home::default();
    let mut piece = HomePieceOfFurniture::new("chair", "Chair", 50.0, 60.0, 80.0);
    piece.model = Some(ContentProperty("box".into()));
    home.furniture.push(piece);
    let original = project_furniture_models(&home, &resolver, &options);
    home.furniture[0].x = 200.0;
    home.furniture[0].angle = 0.7;
    home.furniture[0].model_mirrored = true;
    home.furniture[0].color = Some(0x123456);
    let edited = sh3d_scene::project_furniture_models_reusing(
        &home,
        &RejectDecodeResolver,
        &options,
        Some(&original),
    );
    let fresh = project_furniture_models(&home, &resolver, &options);
    assert_eq!(edited, fresh);
    home.furniture.clear();
    let deleted = sh3d_scene::project_furniture_models_reusing(
        &home,
        &RejectDecodeResolver,
        &options,
        Some(&edited),
    );
    assert!(deleted.instances.is_empty());
    let mut restored = HomePieceOfFurniture::new("chair", "Chair", 50.0, 60.0, 80.0);
    restored.model = Some(ContentProperty("box".into()));
    home.furniture.push(restored);
    let undo = sh3d_scene::project_furniture_models_reusing(
        &home,
        &RejectDecodeResolver,
        &options,
        Some(&deleted),
    );
    assert_eq!(
        undo, original,
        "undo must restore dimensions, materials, transform, and content size without decoding"
    );
}

#[test]
fn quarantined_furniture_is_not_resolved_or_decoded() {
    let mut home = Home::default();
    let mut piece = HomePieceOfFurniture::new("chair", "Chair", 10.0, 10.0, 10.0);
    piece.model = Some(ContentProperty(
        "asset-licence-placeholder:chair".to_owned(),
    ));
    home.furniture.push(piece);

    let models = project_furniture_models(
        &home,
        &RejectDecodeResolver,
        &FurnitureModelOptions::default(),
    );

    assert!(models.assets.is_empty());
    assert!(models.instances.is_empty());
    assert_eq!(models.issues.len(), 1);
    assert!(models.issues[0].message.contains("quarantined"));
}

fn box_content() -> ResolvedModelContent {
    let directory = repository_root().join(
        "sweethome3d-code-r9047-trunk/SweetHome3D/src/com/eteks/sweethome3d/io/resources/texturableBox",
    );
    let obj = fs::read(directory.join("texturableBox.obj")).unwrap();
    let mtl = fs::read(directory.join("texturableBox.mtl")).unwrap();
    let logical_size = (obj.len() + mtl.len()) as u64;
    let mut resources = ResourceMap::default();
    resources.insert("texturableBox.mtl", mtl).unwrap();
    ResolvedModelContent::new("texturableBox.obj", obj, resources, logical_size)
}

fn three_ds_chunk(id: u16, payload: Vec<u8>) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(payload.len() + 6);
    bytes.extend_from_slice(&id.to_le_bytes());
    bytes.extend_from_slice(&u32::try_from(payload.len() + 6).unwrap().to_le_bytes());
    bytes.extend(payload);
    bytes
}

fn numeric_three_ds_content() -> Vec<u8> {
    let mut points = 3_u16.to_le_bytes().to_vec();
    for value in [0.0_f32, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0] {
        points.extend_from_slice(&value.to_le_bytes());
    }
    let mut faces = 1_u16.to_le_bytes().to_vec();
    for value in [0_u16, 1, 2, 0] {
        faces.extend_from_slice(&value.to_le_bytes());
    }
    let mesh = three_ds_chunk(
        0x4100,
        [
            three_ds_chunk(0x4110, points),
            three_ds_chunk(0x4120, faces),
        ]
        .concat(),
    );
    let mut named = b"numeric-mesh\0".to_vec();
    named.extend(mesh);
    three_ds_chunk(
        0x4d4d,
        three_ds_chunk(0x3d3d, three_ds_chunk(0x4000, named)),
    )
}

fn lwob_chunk(id: &[u8; 4], payload: Vec<u8>) -> Vec<u8> {
    let mut bytes = Vec::new();
    bytes.extend_from_slice(id);
    bytes.extend_from_slice(&u32::try_from(payload.len()).unwrap().to_be_bytes());
    bytes.extend(payload);
    if bytes.len() & 1 != 0 {
        bytes.push(0);
    }
    bytes
}

fn lwob_subchunk(id: &[u8; 4], payload: Vec<u8>) -> Vec<u8> {
    let mut bytes = Vec::new();
    bytes.extend_from_slice(id);
    bytes.extend_from_slice(&u16::try_from(payload.len()).unwrap().to_be_bytes());
    bytes.extend(payload);
    if bytes.len() & 1 != 0 {
        bytes.push(0);
    }
    bytes
}

fn lwob_string(value: &str) -> Vec<u8> {
    let mut bytes = value.as_bytes().to_vec();
    bytes.push(0);
    if bytes.len() & 1 != 0 {
        bytes.push(0);
    }
    bytes
}

fn numeric_lwob_content() -> Vec<u8> {
    let points = lwob_chunk(
        b"PNTS",
        [0.0_f32, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0]
            .into_iter()
            .flat_map(f32::to_be_bytes)
            .collect(),
    );
    let mut polygon = 3_u16.to_be_bytes().to_vec();
    for index in [0_u16, 1, 2] {
        polygon.extend_from_slice(&index.to_be_bytes());
    }
    polygon.extend_from_slice(&1_i16.to_be_bytes());
    let surfaces = lwob_chunk(b"SRFS", lwob_string("numeric-paint"));
    let mut surface = lwob_string("numeric-paint");
    surface.extend(lwob_subchunk(b"COLR", vec![255, 128, 64, 0]));
    surface.extend(lwob_subchunk(b"VDIF", 1.0_f32.to_be_bytes().to_vec()));
    let body: Vec<u8> = [
        points,
        lwob_chunk(b"POLS", polygon),
        surfaces,
        lwob_chunk(b"SURF", surface),
    ]
    .into_iter()
    .flatten()
    .collect();
    let mut form = b"LWOB".to_vec();
    form.extend(body);
    let mut bytes = b"FORM".to_vec();
    bytes.extend_from_slice(&u32::try_from(form.len()).unwrap().to_be_bytes());
    bytes.extend(form);
    bytes
}

fn numeric_lws_content() -> Vec<u8> {
    b"LWSC\n1\nFirstFrame 1\nLastFrame 1\nFramesPerSecond 30\nLoadObject cube.lwo\nShowObject 1 1\nObjectMotion (unnamed)\n9\n1\n2 3 4 0 0 0 1 1 1 1 1 0 0 0\nEndBehavior 1\nShadowOptions 7\n".to_vec()
}

fn level() -> Level {
    Level {
        id: ObjectId::from("upper"),
        properties: BTreeMap::new(),
        name: "Upper".into(),
        elevation: 250.0,
        floor_thickness: 20.0,
        height: 240.0,
        elevation_index: 1,
        background_image: None,
        visible: true,
        viewable: true,
    }
}

#[test]
fn bundled_box_preserves_material_slots_and_deduplicates_instances() {
    let content = box_content();
    let logical_size = content.logical_size;
    let resolver = MemoryResolver(BTreeMap::from([("box".into(), content)]));
    let mut home = Home::default();
    home.levels.push(level());

    let mut first = HomePieceOfFurniture::new("first", "Box", 20.0, 60.0, 40.0);
    first.model = Some(ContentProperty("box".into()));
    first.model_size = Some(logical_size);
    first.level_id = Some(ObjectId::from("upper"));
    first.x = 10.0;
    first.y = 20.0;
    first.elevation = 3.0;
    first.model_mirrored = true;
    let mut second = first.clone();
    second.id = ObjectId::from("second");
    second.x = 100.0;
    home.furniture.extend([first, second]);

    let models = project_furniture_models(&home, &resolver, &FurnitureModelOptions::default());
    assert!(models.issues.is_empty());
    assert_eq!(models.assets.len(), 1);
    assert_eq!(models.instances.len(), 2);
    assert_eq!(models.assets[0].materials.len(), 7);
    assert_eq!(models.assets[0].parts.len(), 6);
    let slot_names: Vec<_> = models.assets[0]
        .parts
        .iter()
        .map(|part| models.assets[0].materials[part.material_slot].name.as_str())
        .collect();
    assert_eq!(
        slot_names,
        ["bottom", "top", "left", "right", "back", "front"]
    );
    let instance = &models.instances[0];
    assert_eq!(instance.cull_face, ModelCullFace::Front);
    assert_eq!(instance.world_bounds.size(), Vec3::new(20.0, 40.0, 60.0));
    assert_eq!(instance.world_bounds.center(), Vec3::new(10.0, 273.0, 20.0));
    assert_eq!(instance.model_size_matches, Some(true));
    assert_eq!(models.semantic_hash64(), 8_397_795_837_902_839_615);
}

#[test]
fn mtl_and_furniture_override_textures_are_decoded_and_indexed() {
    let obj = b"mtllib material.mtl\nv -1 -1 0\nv 1 -1 0\nv 0 1 0\nvt 0 0\nvt 1 0\nvt 0.5 1\nusemtl paint\nf 1/1 2/2 3/3\n";
    let mtl = b"newmtl paint\nKd 0.5 0.5 0.5\nmap_Kd checker.png\n";
    let checker = png_rgba(2, 1, &[255, 0, 0, 255, 0, 0, 255, 128]);
    let override_image = png_rgba(1, 1, &[0, 255, 0, 255]);
    let mut resources = ResourceMap::default();
    resources.insert("material.mtl", mtl.to_vec()).unwrap();
    resources.insert("checker.png", checker.clone()).unwrap();
    let model = ResolvedModelContent::new(
        "painted.obj",
        obj.to_vec(),
        resources,
        (obj.len() + mtl.len() + checker.len()) as u64,
    );
    let texture = ResolvedModelContent::new(
        "override.png",
        override_image.clone(),
        ResourceMap::default(),
        override_image.len() as u64,
    );
    let resolver = MemoryResolver(BTreeMap::from([
        ("model".into(), model),
        ("77".into(), texture),
    ]));
    let mut home = Home::default();
    let mut default_piece = HomePieceOfFurniture::new("default", "Default", 1.0, 1.0, 1.0);
    default_piece.model = Some(ContentProperty("model".into()));
    let mut overridden = default_piece.clone();
    overridden.id = ObjectId::from("overridden");
    overridden.texture = Some(HomeTexture {
        catalog_id: None,
        name: "Override".into(),
        creator: None,
        image: ContentProperty("77".into()),
        width: 100.0,
        height: 50.0,
        x_offset: 0.25,
        y_offset: 0.5,
        angle: 0.0,
        scale: 2.0,
        fitting_area: false,
        left_to_right_oriented: false,
    });
    home.furniture.extend([default_piece, overridden]);

    let models = project_furniture_models(&home, &resolver, &FurnitureModelOptions::default());
    assert!(models.issues.is_empty(), "{:?}", models.issues);
    assert!(
        models.texture_issues.is_empty(),
        "{:?}",
        models.texture_issues
    );
    assert_eq!(models.textures.len(), 2);
    assert_eq!(models.textures[0].rgba, [255, 0, 0, 255, 0, 0, 255, 128]);
    assert!(models.textures[0].has_alpha);
    assert_eq!(models.assets[0].materials[1].diffuse_texture_index, Some(0));
    assert_eq!(models.instances[0].texture_override_index, None);
    assert_eq!(models.instances[1].texture_override_index, Some(1));
    let mapping = models.instances[1].texture_override_mapping.unwrap();
    assert_eq!(mapping.texture_index, 1);
    assert_eq!(
        mapping
            .scaled_transform
            .transform(glam::Vec2::new(50.0, 25.0)),
        glam::Vec2::new(0.0, -0.25)
    );
    assert_eq!(
        mapping.unscaled_transform.transform(glam::Vec2::splat(0.5)),
        glam::Vec2::new(0.0, -0.25)
    );
    assert!(!mapping.left_to_right_oriented);
}

#[test]
fn texture_decode_limits_preserve_material_color_fallback() {
    let obj = b"mtllib paint.mtl\nv 0 0 0\nv 1 0 0\nv 0 1 0\nvt 0 0\nvt 1 0\nvt 0 1\nusemtl paint\nf 1/1 2/2 3/3\n";
    let mtl = b"newmtl paint\nKd 0.25 0.5 0.75\nmap_Kd large.png\n";
    let texture = png_rgba(2, 1, &[255; 8]);
    let mut resources = ResourceMap::default();
    resources.insert("paint.mtl", mtl.to_vec()).unwrap();
    resources.insert("large.png", texture).unwrap();
    let resolver = MemoryResolver(BTreeMap::from([(
        "model".into(),
        ResolvedModelContent::new("model.obj", obj.to_vec(), resources, 1),
    )]));
    let mut home = Home::default();
    let mut piece = HomePieceOfFurniture::new("piece", "Piece", 1.0, 1.0, 1.0);
    piece.model = Some(ContentProperty("model".into()));
    home.furniture.push(piece);
    let mut options = FurnitureModelOptions::default();
    options.texture_decode.max_pixels = 1;

    let models = project_furniture_models(&home, &resolver, &options);
    assert!(models.issues.is_empty());
    assert!(models.textures.is_empty());
    assert_eq!(models.texture_issues.len(), 1);
    assert!(models.texture_issues[0].message.contains("pixel limit"));
    let paint = models.assets[0]
        .materials
        .iter()
        .find(|material| material.name == "paint")
        .unwrap();
    assert_eq!(paint.diffuse, [0.25, 0.5, 0.75]);
    assert_eq!(paint.diffuse_texture_index, None);
}

#[test]
fn model_rotation_and_centered_at_origin_follow_model_manager_order() {
    let obj = b"v 0 0 0\nv 2 0 0\nv 0 1 0\nv 0 0 1\nf 1 3 2\nf 1 2 4\nf 2 3 4\nf 3 1 4\n";
    let content = ResolvedModelContent::new(
        "tetra.obj",
        obj.to_vec(),
        ResourceMap::default(),
        obj.len() as u64,
    );
    let resolver = MemoryResolver(BTreeMap::from([("tetra".into(), content)]));
    let mut home = Home::default();
    let mut centered = HomePieceOfFurniture::new("centered", "Tetra", 100.0, 100.0, 100.0);
    centered.model = Some(ContentProperty("tetra".into()));
    let (sin, cos) = std::f32::consts::FRAC_PI_4.sin_cos();
    centered.model_rotation = [cos, -sin, 0.0, sin, cos, 0.0, 0.0, 0.0, 1.0];
    centered.model_centered_at_origin = Some(true);
    let mut origin_preserved = centered.clone();
    origin_preserved.id = ObjectId::from("origin-preserved");
    origin_preserved.x = 200.0;
    origin_preserved.model_centered_at_origin = Some(false);
    home.furniture.extend([centered, origin_preserved]);

    let models = project_furniture_models(&home, &resolver, &FurnitureModelOptions::default());
    assert!(models.issues.is_empty());
    assert_eq!(models.assets.len(), 1);
    let centered_bounds = models.instances[0].world_bounds;
    assert!((centered_bounds.center().x - 0.0).abs() < 0.0001);
    assert!((centered_bounds.center().y - 50.0).abs() < 0.0001);
    assert!((centered_bounds.center().z - 0.0).abs() < 0.0001);
    let preserved_bounds = models.instances[1].world_bounds;
    assert!((preserved_bounds.center().x - 200.0).abs() < 0.0001);
    assert!(
        (preserved_bounds.center().y - 50.0).abs() > 1.0,
        "non-symmetric rotated bounds must retain their original-center offset"
    );
}

#[test]
fn named_hinge_transformation_is_applied_before_model_normalization() {
    let obj = b"\
g frame
v -1 -1 -0.05
v 1 -1 -0.05
v 0 1 0.05
f 1 2 3
g sweethome3d_opening_on_hinge_1_door
v 0 -1 -0.05
v 1 -1 -0.05
v 1 1 0.05
f 4 5 6
";
    let content = ResolvedModelContent::new(
        "hinged.obj",
        obj.to_vec(),
        ResourceMap::default(),
        obj.len() as u64,
    );
    let resolver = MemoryResolver(BTreeMap::from([("door".into(), content)]));
    let mut home = Home::default();
    let mut door = HomePieceOfFurniture::new("door", "Door", 100.0, 100.0, 200.0);
    door.model = Some(ContentProperty("door".into()));
    door.transformations.push(Transformation {
        name: "sweethome3d_hinge_1".into(),
        matrix: [0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 0.0, 0.0, -1.0, 0.0, 0.0, 0.0],
    });
    home.furniture.push(door);

    let models = project_furniture_models(&home, &resolver, &FurnitureModelOptions::default());
    assert!(models.issues.is_empty(), "{:?}", models.issues);
    assert_eq!(models.assets.len(), 2);
    assert_eq!(models.instances[0].asset_index, 1);

    let raw = &models.assets[0];
    let transformed = &models.assets[1];
    let raw_frame = raw
        .parts
        .iter()
        .find(|part| part.group_name == "frame")
        .unwrap();
    let transformed_frame = transformed
        .parts
        .iter()
        .find(|part| part.group_name == "frame")
        .unwrap();
    assert_eq!(raw_frame.vertices, transformed_frame.vertices);

    let raw_leaf = raw
        .parts
        .iter()
        .find(|part| part.group_name.contains("opening_on_hinge"))
        .unwrap();
    let transformed_leaf = transformed
        .parts
        .iter()
        .find(|part| part.group_name.contains("opening_on_hinge"))
        .unwrap();
    assert_ne!(raw_leaf.vertices, transformed_leaf.vertices);
    assert!((raw.bounds.size().z - 0.1).abs() < 1e-5);
    assert!((transformed.bounds.size().z - 1.05).abs() < 1e-5);
}

#[test]
fn horizontal_rotation_uses_rotated_bounds_height_and_recenters() {
    let resolver = MemoryResolver(BTreeMap::from([("box".into(), box_content())]));
    let mut home = Home::default();
    home.levels.push(level());
    let mut piece = HomePieceOfFurniture::new("pitched", "Box", 20.0, 60.0, 40.0);
    piece.model = Some(ContentProperty("box".into()));
    piece.level_id = Some(ObjectId::from("upper"));
    piece.elevation = 3.0;
    piece.pitch = std::f32::consts::FRAC_PI_2;
    home.furniture.push(piece);

    let models = project_furniture_models(&home, &resolver, &FurnitureModelOptions::default());
    let bounds = models.instances[0].world_bounds;
    assert!((bounds.size().x - 20.0).abs() < 0.0001);
    assert!((bounds.size().y - 60.0).abs() < 0.0001);
    assert!((bounds.size().z - 40.0).abs() < 0.0001);
    assert!((bounds.minimum.y - 253.0).abs() < 0.0001);
    assert!((bounds.maximum.y - 313.0).abs() < 0.0001);
}

#[test]
fn official_holes_archive_resolves_numeric_multipart_model() {
    let archive = java_fixture("holes.sh3d");
    let resolver = Sh3dArchiveModelResolver::new(&archive);
    let mut home = Home::default();
    let mut piece = HomePieceOfFurniture::new("box", "Invisible box", 100.0, 100.0, 100.0);
    piece.model = Some(ContentProperty("1/box_invisible.obj".into()));
    piece.model_size = Some(1_102);
    home.furniture.push(piece);

    let models = project_furniture_models(&home, &resolver, &FurnitureModelOptions::default());
    assert!(models.issues.is_empty(), "{:?}", models.issues);
    assert_eq!(models.assets.len(), 1);
    assert_eq!(models.instances[0].resolved_model_size, 1_102);
    assert_eq!(models.instances[0].model_size_matches, Some(true));
    assert!(!models.assets[0].parts.is_empty());
}

#[test]
fn catalog_library_and_loose_file_locators_resolve_without_a_home_archive() {
    // A piece dropped from an SH3F library keeps pointing at that library until
    // the home is saved, so the resolver has to follow `jar:` and absolute-path
    // locators instead of only numeric entries of an already-saved `.sh3d`.
    let source = repository_root().join(
        "sweethome3d-code-r9047-trunk/SweetHome3D/src/com/eteks/sweethome3d/io/resources/texturableBox",
    );
    let directory = std::env::temp_dir().join(format!(
        "sh3d-scene-external-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir_all(&directory).unwrap();
    let library = directory.join("library.sh3f");
    let mut archive = zip::ZipWriter::new(fs::File::create(&library).unwrap());
    let options: zip::write::FileOptions<'_, ()> =
        zip::write::FileOptions::default().compression_method(zip::CompressionMethod::Stored);
    for name in ["texturableBox.obj", "texturableBox.mtl"] {
        archive
            .start_file(format!("1/box/{name}"), options)
            .unwrap();
        std::io::Write::write_all(&mut archive, &fs::read(source.join(name)).unwrap()).unwrap();
        fs::copy(source.join(name), directory.join(name)).unwrap();
    }
    archive.finish().unwrap();

    let jar = sh3d_content::jar_entry_url(
        fs::canonicalize(&library).unwrap(),
        "1/box/texturableBox.obj",
    )
    .unwrap();
    let loose = directory
        .join("texturableBox.obj")
        .to_string_lossy()
        .into_owned();

    let mut home = Home::default();
    for (index, locator) in [jar, loose].into_iter().enumerate() {
        let mut piece =
            HomePieceOfFurniture::new(format!("box-{index}"), "Box", 100.0, 100.0, 100.0);
        piece.model = Some(ContentProperty(locator));
        home.furniture.push(piece);
    }

    let models = project_furniture_models(
        &home,
        &Sh3dArchiveModelResolver::external(),
        &FurnitureModelOptions::default(),
    );
    assert!(models.issues.is_empty(), "{:?}", models.issues);
    assert_eq!(models.assets.len(), 2);
    assert_eq!(models.instances.len(), 2);
    // The `.mtl` sibling has to come along, otherwise the box loses its slots.
    assert!(models.assets.iter().all(|asset| !asset.parts.is_empty()));
    assert!(
        models
            .assets
            .iter()
            .all(|asset| !asset.materials.is_empty())
    );

    // Without an archive a bare numeric entry can't be resolved, and that has to
    // stay a per-piece issue rather than a panic.
    let mut unsaved = Home::default();
    let mut piece = HomePieceOfFurniture::new("numeric", "Box", 100.0, 100.0, 100.0);
    piece.model = Some(ContentProperty("1/box_invisible.obj".into()));
    unsaved.furniture.push(piece);
    let models = project_furniture_models(
        &unsaved,
        &Sh3dArchiveModelResolver::external(),
        &FurnitureModelOptions::default(),
    );
    assert_eq!(models.issues.len(), 1);
    assert!(models.assets.is_empty());

    fs::remove_dir_all(directory).unwrap();
}

#[test]
fn collada_java_loader_path_is_integrated_for_numeric_content() {
    let bytes = fs::read(java_fixture("test.dae")).unwrap();
    let content = ResolvedModelContent::new(
        "0",
        bytes.clone(),
        ResourceMap::default(),
        bytes.len() as u64,
    );
    let resolver = MemoryResolver(BTreeMap::from([("0".into(), content)]));
    let mut home = Home::default();
    let mut piece = HomePieceOfFurniture::new("dae", "DAE", 1.0, 1.0, 1.0);
    piece.model = Some(ContentProperty("0".into()));
    home.furniture.push(piece);
    let models = project_furniture_models(&home, &resolver, &FurnitureModelOptions::default());
    assert!(models.issues.is_empty(), "{:?}", models.issues);
    assert_eq!(models.assets.len(), 1);
    assert_eq!(models.assets[0].parts.len(), 2);
    assert_eq!(models.assets[0].parts[0].group_name, "SketchUp");
    assert_eq!(models.assets[0].parts[1].group_name, "image_0");
}

#[test]
fn max3ds_java_loader_path_is_integrated_for_numeric_content() {
    let bytes = numeric_three_ds_content();
    let content = ResolvedModelContent::new(
        "1",
        bytes.clone(),
        ResourceMap::default(),
        bytes.len() as u64,
    );
    let resolver = MemoryResolver(BTreeMap::from([("1".into(), content)]));
    let mut home = Home::default();
    let mut piece = HomePieceOfFurniture::new("3ds", "3DS", 10.0, 10.0, 10.0);
    piece.model = Some(ContentProperty("1".into()));
    home.furniture.push(piece);

    let models = project_furniture_models(&home, &resolver, &FurnitureModelOptions::default());
    assert!(models.issues.is_empty(), "{:?}", models.issues);
    assert_eq!(models.assets.len(), 1);
    assert_eq!(models.assets[0].parts.len(), 1);
    assert_eq!(models.assets[0].parts[0].group_name, "numeric-mesh");
}

#[test]
fn lightwave_java_loader_path_is_integrated_for_numeric_content() {
    let bytes = numeric_lws_content();
    let mut resources = ResourceMap::default();
    resources
        .insert("cube.lwo", numeric_lwob_content())
        .unwrap();
    let content = ResolvedModelContent::new("8", bytes.clone(), resources, bytes.len() as u64);
    let resolver = MemoryResolver(BTreeMap::from([("8".into(), content)]));
    let mut home = Home::default();
    let mut piece = HomePieceOfFurniture::new("lws", "LWS", 10.0, 10.0, 10.0);
    piece.model = Some(ContentProperty("8".into()));
    home.furniture.push(piece);

    let models = project_furniture_models(&home, &resolver, &FurnitureModelOptions::default());
    assert!(models.issues.is_empty(), "{:?}", models.issues);
    assert_eq!(models.assets.len(), 1);
    assert_eq!(models.assets[0].parts.len(), 1);
    assert_eq!(models.assets[0].parts[0].group_name, "cube.lwo");
    assert_eq!(models.assets[0].materials[1].name, "numeric-paint");
    assert_eq!(models.assets[0].parts[0].vertices.len(), 3);
}

#[test]
fn supplied_real_home_fixture_resolves_one_obj_without_mutating_archive() {
    let path = Path::new(r"C:\Users\naved\OneDrive\Documents\our-new-home-v2.sh3d");
    if !path.exists() {
        return;
    }
    let before = fs::metadata(path).unwrap().len();
    let loaded = read_home(fs::File::open(path).unwrap()).unwrap();
    let piece = obj_leaf_with_locator_prefix(&loaded.home.furniture, "dryer_machine/")
        .expect("the supplied home should retain its textured dryer OBJ")
        .clone();
    let mut selected = Home::default();
    selected.levels = loaded.home.levels;
    selected.furniture.push(piece);
    let resolver = Sh3dArchiveModelResolver::new(path);
    let models = project_furniture_models(&selected, &resolver, &FurnitureModelOptions::default());
    assert!(models.issues.is_empty(), "{:?}", models.issues);
    assert_eq!(models.assets.len(), 1);
    assert_eq!(models.instances.len(), 1);
    assert!(!models.assets[0].parts.is_empty());
    assert!(
        models.texture_issues.is_empty(),
        "{:?}",
        models.texture_issues
    );
    assert_eq!(models.textures.len(), 1);
    assert!(models.textures[0].width > 1 && models.textures[0].height > 1);
    assert!(
        models.assets[0]
            .materials
            .iter()
            .any(|material| material.diffuse_texture_index == Some(0))
    );
    assert_eq!(fs::metadata(path).unwrap().len(), before);
}

#[test]
fn supplied_real_home_applies_saved_door_opening_transformations() {
    let path = Path::new(r"C:\Users\naved\OneDrive\Documents\our-new-home-v2.sh3d");
    if !path.exists() {
        return;
    }
    let loaded = read_home(fs::File::open(path).unwrap()).unwrap();
    let piece = obj_leaf_with_locator_prefix(&loaded.home.furniture, "door/")
        .expect("the supplied home should contain its transformed Scopia door")
        .clone();
    assert!(!piece.transformations.is_empty());
    let mut selected = Home::default();
    selected.levels = loaded.home.levels;
    selected.furniture.push(piece);

    let models = project_furniture_models(
        &selected,
        &Sh3dArchiveModelResolver::new(path),
        &FurnitureModelOptions::default(),
    );
    assert!(models.issues.is_empty(), "{:?}", models.issues);
    assert_eq!(models.assets.len(), 2);
    assert_eq!(models.instances[0].asset_index, 1);
    let raw_leaf = models.assets[0]
        .parts
        .iter()
        .find(|part| part.group_name.contains("opening_on_hinge"))
        .unwrap();
    let transformed_leaf = models.assets[1]
        .parts
        .iter()
        .find(|part| part.group_name.contains("opening_on_hinge"))
        .unwrap();
    assert_ne!(raw_leaf.vertices, transformed_leaf.vertices);
}

fn obj_leaf_with_locator_prefix<'a>(
    furniture: &'a [HomePieceOfFurniture],
    prefix: &str,
) -> Option<&'a HomePieceOfFurniture> {
    for piece in furniture {
        if matches!(piece.kind, FurnitureKind::Group) {
            if let Some(found) = obj_leaf_with_locator_prefix(&piece.children, prefix) {
                return Some(found);
            }
        } else if piece.model.as_ref().is_some_and(|model| {
            // Java renumbers archive entry folders on every save, so match the
            // path below the numeric entry folder.
            model
                .0
                .split_once('/')
                .is_some_and(|(_, below_entry)| below_entry.starts_with(prefix))
        }) {
            return Some(piece);
        }
    }
    None
}

fn png_rgba(width: u32, height: u32, rgba: &[u8]) -> Vec<u8> {
    let image = RgbaImage::from_raw(width, height, rgba.to_vec()).unwrap();
    let mut output = Cursor::new(Vec::new());
    DynamicImage::ImageRgba8(image)
        .write_to(&mut output, ImageFormat::Png)
        .unwrap();
    output.into_inner()
}
