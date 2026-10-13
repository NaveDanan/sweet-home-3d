use std::collections::BTreeMap;
use std::fs;
use std::io::Cursor;
use std::path::Path;

use glam::{Mat4, Vec2, Vec3, Vec4};
use image::{DynamicImage, ImageFormat, RgbaImage};
use rayon::ThreadPoolBuilder;
use sh3d_core::{
    ContentProperty, DoorOrWindowData, FurnitureKind, Home, HomeMaterial, HomePieceOfFurniture,
    HomeTexture, LightData, LightSource, Room, Wall,
};
use sh3d_import::ResourceMap;
use sh3d_io::read_home;
use sh3d_render::{
    RasterCamera, RasterCullFace, RasterDirectionalLight, RasterError, RasterJavaPreviewFeatures,
    RasterLighting, RasterLightingRig, RasterLineSegment, RasterLineVertex, RasterMaterialBinding,
    RasterOptions, RasterParallelism, RasterPointLight, RasterScene, RasterTexture,
    RasterTextureBinding, RasterTriangle, RasterVertex, rasterize,
};
use sh3d_scene::{
    Environment3dOptions, FurnitureModelOptions, ModelContentResolver, ResolvedModelContent,
    SceneEnvironmentMeshKind, SceneFurnitureModels, SceneGraph, SceneLightScope, SceneModelTexture,
    SceneSurfaceTextureBinding, SceneSurfaceTextures, SceneTextureTransform,
    Sh3dArchiveModelResolver, SurfaceTextureOptions, project_environment_3d,
    project_furniture_models, project_model_opening_meshes, project_surface_textures,
};

struct MissingResolver;

impl ModelContentResolver for MissingResolver {
    fn resolve_model(&self, locator: &str) -> Result<ResolvedModelContent, String> {
        Err(format!("missing {locator}"))
    }
}

struct FurnitureTextureResolver {
    obj: Vec<u8>,
    texture: Vec<u8>,
}

impl ModelContentResolver for FurnitureTextureResolver {
    fn resolve_model(&self, locator: &str) -> Result<ResolvedModelContent, String> {
        let bytes = match locator {
            "model" => self.obj.clone(),
            "texture" => self.texture.clone(),
            _ => return Err(format!("missing {locator}")),
        };
        Ok(ResolvedModelContent::new(
            locator,
            bytes.clone(),
            ResourceMap::default(),
            bytes.len() as u64,
        ))
    }
}

fn triangle(key: u64, depth: f32, color: Vec4) -> RasterTriangle {
    RasterTriangle {
        key,
        vertices: [
            vertex(Vec3::new(-depth, -depth, -depth)),
            vertex(Vec3::new(depth, -depth, -depth)),
            vertex(Vec3::new(0.0, depth, -depth)),
        ],
        color,
        cull_face: RasterCullFace::Back,
    }
}

fn vertex(position_world_cm: Vec3) -> RasterVertex {
    RasterVertex {
        position_world_cm,
        normal_world: Vec3::Z,
    }
}

fn options(width: u32, height: u32) -> RasterOptions {
    RasterOptions {
        width,
        height,
        clear_color: Vec4::new(0.0, 0.0, 0.0, 1.0),
        lighting: RasterLighting {
            ambient: 1.0,
            diffuse: 0.0,
            direction_to_light_world: Vec3::Z,
        },
        ..RasterOptions::default()
    }
}

#[test]
fn camera_projection_translates_actual_pixels_without_changing_shape() {
    let scene = RasterScene {
        triangles: vec![band_parallelism_triangle(1, 10.0, [(-2.0, -2.0), (2.0, -2.0), (0.0, 2.0)], Vec4::ONE)],
        ..RasterScene::default()
    };
    let mut camera = RasterCamera::new(Mat4::IDENTITY, std::f32::consts::FRAC_PI_2);
    let centered = rasterize(&scene, &camera, &options(200, 100)).unwrap();
    camera.projection_offset = [0.25, -0.4];
    let shifted = rasterize(&scene, &camera, &options(200, 100)).unwrap();
    let centroid = |pixels: &[u8]| {
        let mut sum = Vec2::ZERO;
        let mut count = 0;
        for (index, pixel) in pixels.chunks_exact(4).enumerate() {
            if pixel[0] > 200 {
                sum += Vec2::new((index % 200) as f32, (index / 200) as f32);
                count += 1;
            }
        }
        (sum / count as f32, count)
    };
    let (before, before_count) = centroid(&centered.rgba);
    let (after, after_count) = centroid(&shifted.rgba);
    assert_eq!(before_count, after_count);
    assert!((after - before - Vec2::new(-25.0, -20.0)).length() < 0.01);
}

const SYNTHETIC_TRANSPARENT_LAYERS: usize = 18;

fn band_parallelism_triangle(
    key: u64,
    depth: f32,
    points: [(f32, f32); 3],
    color: Vec4,
) -> RasterTriangle {
    RasterTriangle {
        key,
        vertices: points.map(|(x, y)| vertex(Vec3::new(x, y, -depth))),
        color,
        cull_face: RasterCullFace::None,
    }
}

fn band_parallelism_scene() -> RasterScene {
    let whole_frame = [(-96.0, -96.0), (96.0, -96.0), (0.0, 96.0)];
    let straddling = [(-24.0, -18.0), (24.0, -18.0), (0.0, 22.0)];
    let mut triangles = vec![
        band_parallelism_triangle(500, 50.0, whole_frame, Vec4::new(0.0, 0.0, 0.8, 1.0)),
        band_parallelism_triangle(400, 30.0, whole_frame, Vec4::new(0.0, 0.7, 0.0, 1.0)),
        band_parallelism_triangle(300, 20.0, straddling, Vec4::new(0.8, 0.0, 0.0, 1.0)),
        band_parallelism_triangle(200, 20.0, straddling, Vec4::new(0.8, 0.8, 0.0, 1.0)),
    ];
    for index in 0..SYNTHETIC_TRANSPARENT_LAYERS {
        let color = match index % 3 {
            0 => Vec4::new(1.0, 0.1, 0.1, 0.2 + (index % 4) as f32 * 0.1),
            1 => Vec4::new(0.1, 1.0, 0.1, 0.2 + (index % 4) as f32 * 0.1),
            _ => Vec4::new(0.1, 0.1, 1.0, 0.2 + (index % 4) as f32 * 0.1),
        };
        triangles.push(band_parallelism_triangle(
            1_000 + ((index * 7) % SYNTHETIC_TRANSPARENT_LAYERS) as u64,
            10.0 + (index % 5) as f32,
            if index % 2 == 0 {
                whole_frame
            } else {
                straddling
            },
            color,
        ));
    }
    RasterScene {
        triangles,
        ..RasterScene::default()
    }
}

fn assert_raster_thread_count_independent(
    scene: &RasterScene,
    camera: &RasterCamera,
    render_options: &RasterOptions,
) -> Result<sh3d_render::RasterImage, RasterError> {
    let serial = rasterize(
        scene,
        camera,
        &render_options
            .clone()
            .with_parallelism(RasterParallelism::Serial),
    );
    for thread_count in [1, 2, 3, 4] {
        let pool = ThreadPoolBuilder::new()
            .num_threads(thread_count)
            .build()
            .unwrap();
        let parallel_options = render_options
            .clone()
            .with_parallelism(RasterParallelism::Parallel);
        let parallel = pool.install(|| rasterize(scene, camera, &parallel_options));
        assert_eq!(
            parallel, serial,
            "serial and {thread_count}-thread raster results differ"
        );
    }
    serial
}

fn center(image: &sh3d_render::RasterImage) -> [u8; 4] {
    let pixel = ((image.height / 2 * image.width + image.width / 2) * 4) as usize;
    image.rgba[pixel..pixel + 4].try_into().unwrap()
}

fn pixel(image: &sh3d_render::RasterImage, x: u32, y: u32) -> [u8; 4] {
    let offset = ((y * image.width + x) * 4) as usize;
    image.rgba[offset..offset + 4].try_into().unwrap()
}

fn bytes_contain(source: &[u8], needle: &[u8]) -> bool {
    source.windows(needle.len()).any(|window| window == needle)
}

fn hash_bytes(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ u64::from(*byte)).wrapping_mul(0x0000_0100_0000_01b3)
    })
}

fn png_rgba(width: u32, height: u32, rgba: &[u8]) -> Vec<u8> {
    let image = RgbaImage::from_raw(width, height, rgba.to_vec()).unwrap();
    let mut output = Cursor::new(Vec::new());
    DynamicImage::ImageRgba8(image)
        .write_to(&mut output, ImageFormat::Png)
        .unwrap();
    output.into_inner()
}

#[test]
fn interaction_resolution_scaling_is_explicit_and_bounded() {
    let full = options(641, 481);
    let reduced = full.clone().with_resolution_scale(0.5).unwrap();
    assert_eq!((full.width, full.height), (641, 481));
    assert_eq!((reduced.width, reduced.height), (321, 241));
    assert_eq!(
        full.clone().with_resolution_scale(0.0),
        Err(RasterError::InvalidResolutionScale)
    );
    assert_eq!(
        full.with_resolution_scale(f32::NAN),
        Err(RasterError::InvalidResolutionScale)
    );
}

#[test]
fn java_lighting_rig_is_source_derived_and_brightens_upward_faces() {
    let graph = SceneGraph::from_home(&Home::default());
    let rig = RasterLightingRig::from_scene(&graph);
    assert_eq!(rig.ambient_rgb, Vec3::splat(0.2));
    assert_eq!(rig.directional.len(), 4);
    assert!(rig.points.is_empty());
    assert_eq!(
        rig.directional[0].direction_to_light_world,
        -Vec3::new(1.5, -0.8, -1.0).normalize()
    );
    assert_eq!(
        rig.directional[3].color_rgb,
        Vec3::splat(0.7 * 208.0 / 255.0)
    );

    let mut upward = triangle(1, 5.0, Vec4::splat(0.5));
    for vertex in &mut upward.vertices {
        vertex.normal_world = Vec3::Y;
    }
    upward.color.w = 1.0;
    let scene = RasterScene {
        triangles: vec![upward],
        ..RasterScene::default()
    };
    let camera = RasterCamera::new(Mat4::IDENTITY, std::f32::consts::FRAC_PI_2);
    let mut legacy_options = options(16, 16);
    legacy_options.lighting.ambient = 0.2;
    let legacy = rasterize(&scene, &camera, &legacy_options).unwrap();
    let lit = rasterize(
        &scene,
        &camera,
        &options(16, 16).with_java_scene_lighting(&graph),
    )
    .unwrap();
    assert!(center(&lit)[0] > center(&legacy)[0]);
    assert_eq!(center(&lit), [128, 128, 128, 255]);
}

#[test]
fn java_point_attenuation_and_material_highlight_are_opt_in() {
    let mut surface = triangle(1, 5.0, Vec4::new(0.125, 0.125, 0.125, 1.0));
    let scene = RasterScene {
        triangles: vec![surface.clone()],
        material_bindings: vec![RasterMaterialBinding {
            base_color_encoding: Default::default(),
            optical_surface: None,
            triangle_key: 1,
            ambient_rgb: Vec3::ZERO,
            specular_rgb: Vec3::ONE,
            shininess: 64.0,
            roughness: 1.0 - (64.0_f32 / 128.0).sqrt(),
            metallic: 0.0,
            normal_texture_index: None,
            roughness_texture_index: None,
            metallic_texture_index: None,
            occlusion_texture_index: None,
            emissive_texture_index: None,
            emissive_color_linear: None,
            opacity_texture_index: None,
            height_texture_index: None,
            thin_translucent: false,
        }],
        ..RasterScene::default()
    };
    let rig = RasterLightingRig {
        ambient_rgb: Vec3::ZERO,
        directional: Vec::new(),
        points: vec![RasterPointLight {
            color_rgb: Vec3::splat(0.25),
            position_world_cm: Vec3::ZERO,
            attenuation: Vec3::new(0.25, 0.0, 0.000_002_5),
            influencing_scope: SceneLightScope::Sphere {
                center_world_cm: Vec3::ZERO,
                radius_cm: 1.0e7,
            },
        }],
    };
    let camera = RasterCamera::new(Mat4::IDENTITY, std::f32::consts::FRAC_PI_2);
    let mut legacy = options(16, 16);
    legacy.lighting_rig = Some(rig.clone());
    assert_eq!(
        center(&rasterize(&scene, &camera, &legacy).unwrap()),
        [0, 0, 0, 255]
    );

    let mut enhanced = legacy
        .clone()
        .with_java_preview_features(RasterJavaPreviewFeatures {
            point_lights: true,
            specular_highlights: false,
            visibility_shadows: false,
        });
    let point_lit = rasterize(&scene, &camera, &enhanced).unwrap();
    assert!(center(&point_lit)[0] >= 31);
    assert_eq!(point_lit.diagnostics.point_lights, 1);

    surface.color = Vec4::new(0.02, 0.02, 0.02, 1.0);
    let highlight_scene = RasterScene {
        triangles: vec![surface],
        ..scene
    };
    enhanced.java_preview_features.specular_highlights = true;
    let highlighted = rasterize(&highlight_scene, &camera, &enhanced).unwrap();
    assert!(center(&highlighted)[0] > center(&point_lit)[0]);
}

#[test]
fn point_light_bounding_leaf_scope_rejects_fragments_outside_room_box() {
    let make_triangle = |key, x| RasterTriangle {
        key,
        vertices: [
            vertex(Vec3::new(x - 1.0, -1.0, -5.0)),
            vertex(Vec3::new(x + 1.0, -1.0, -5.0)),
            vertex(Vec3::new(x, 1.0, -5.0)),
        ],
        color: Vec4::new(0.5, 0.5, 0.5, 1.0),
        cull_face: RasterCullFace::None,
    };
    let scene = RasterScene {
        triangles: vec![make_triangle(1, -2.0), make_triangle(2, 2.0)],
        ..RasterScene::default()
    };
    let mut render_options =
        options(64, 32).with_java_preview_features(RasterJavaPreviewFeatures {
            point_lights: true,
            specular_highlights: false,
            visibility_shadows: false,
        });
    render_options.lighting_rig = Some(RasterLightingRig {
        ambient_rgb: Vec3::ZERO,
        directional: Vec::new(),
        points: vec![RasterPointLight {
            color_rgb: Vec3::ONE,
            position_world_cm: Vec3::ZERO,
            attenuation: Vec3::new(1.0, 0.0, 0.0),
            influencing_scope: SceneLightScope::Box {
                minimum_world_cm: Vec3::new(-10.0, -10.0, -10.0),
                maximum_world_cm: Vec3::new(0.0, 10.0, 0.0),
            },
        }],
    });
    let image = rasterize(
        &scene,
        &RasterCamera::new(Mat4::IDENTITY, std::f32::consts::FRAC_PI_2),
        &render_options,
    )
    .unwrap();
    assert!(pixel(&image, 19, 16)[0] > 0);
    assert_eq!(pixel(&image, 45, 16), [0, 0, 0, 255]);
}

#[test]
fn obj_line_segments_are_depth_tested_and_rasterized() {
    let scene = RasterScene {
        line_segments: vec![RasterLineSegment {
            key: 7,
            vertices: [
                RasterLineVertex {
                    position_world_cm: Vec3::new(-4.0, 0.0, -5.0),
                    texture_coordinate: glam::Vec2::ZERO,
                },
                RasterLineVertex {
                    position_world_cm: Vec3::new(4.0, 0.0, -5.0),
                    texture_coordinate: glam::Vec2::X,
                },
            ],
            color: Vec4::new(1.0, 0.0, 0.0, 1.0),
            texture_index: None,
        }],
        ..RasterScene::default()
    };
    let image = rasterize(
        &scene,
        &RasterCamera::new(Mat4::IDENTITY, std::f32::consts::FRAC_PI_2),
        &options(32, 16),
    )
    .unwrap();
    assert_eq!(pixel(&image, 16, 8), [255, 0, 0, 255]);
    assert!(image.diagnostics.shaded_fragments >= 20);
}

#[test]
fn imported_obj_line_strip_reaches_raster_scene_without_omission() {
    let resolver = FurnitureTextureResolver {
        obj: b"v -1 0 0\nv 0 1 0\nv 1 0 0\nl 1 2 3\n".to_vec(),
        texture: Vec::new(),
    };
    let mut home = Home::default();
    let mut piece = HomePieceOfFurniture::new("line", "Line", 10.0, 10.0, 10.0);
    piece.model = Some(ContentProperty("model".into()));
    home.furniture.push(piece);
    let graph = SceneGraph::from_home(&home);
    let models = project_furniture_models(&home, &resolver, &FurnitureModelOptions::default());
    let scene = RasterScene::from_scene(&graph, &models);
    assert_eq!(scene.line_segments.len(), 2);
    assert_eq!(scene.omitted_line_parts, 0);
}

#[test]
fn named_window_pane_gets_java_default_half_transparency() {
    let resolver = FurnitureTextureResolver {
        obj: b"g sweethome3d_window_pane_fixed\nv 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3\n".to_vec(),
        texture: Vec::new(),
    };
    let mut home = Home::default();
    let mut piece = HomePieceOfFurniture::new("window", "Window", 100.0, 20.0, 100.0);
    piece.model = Some(ContentProperty("model".into()));
    home.furniture.push(piece);

    let graph = SceneGraph::from_home(&home);
    let models = project_furniture_models(&home, &resolver, &FurnitureModelOptions::default());
    assert!(models.issues.is_empty(), "{:?}", models.issues);
    assert!(
        models.assets[0].parts[0]
            .shape_name
            .starts_with("sweethome3d_window_pane")
    );
    let scene = RasterScene::from_scene(&graph, &models);

    assert_eq!(scene.triangles.len(), 1);
    assert_eq!(scene.triangles[0].color.w, 0.5);
    assert!(scene.material_bindings[0].thin_translucent);
}

#[test]
fn window_pane_accepts_individual_material_edits_but_not_whole_piece_paint() {
    let resolver = FurnitureTextureResolver {
        obj: b"g sweethome3d_window_pane_fixed\nusemtl white\nv 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3\n"
            .to_vec(),
        texture: png_rgba(1, 1, &[150, 90, 30, 255]),
    };
    let mut home = Home::default();
    let mut piece = HomePieceOfFurniture::new("window", "Window", 100.0, 20.0, 100.0);
    piece.model = Some(ContentProperty("model".into()));
    piece.materials.push(HomeMaterial {
        name: "white".into(),
        key: None,
        color: None,
        shininess: None,
        texture: Some(HomeTexture {
            catalog_id: None,
            name: "Wood".into(),
            creator: None,
            image: ContentProperty("texture".into()),
            width: 100.0,
            height: 100.0,
            x_offset: 0.0,
            y_offset: 0.0,
            angle: 0.0,
            scale: 1.0,
            fitting_area: false,
            left_to_right_oriented: true,
        }),
    });
    home.furniture.push(piece);
    let project = |home: &Home| {
        RasterScene::from_scene(
            &SceneGraph::from_home(home),
            &project_furniture_models(home, &resolver, &FurnitureModelOptions::default()),
        )
    };
    let textured = project(&home);
    assert_eq!(textured.texture_bindings.len(), 1);
    assert_eq!(textured.triangles[0].color.w, 0.5);
    home.furniture[0].materials[0].color = Some(0xffff0000);
    let colored = project(&home);
    assert!(colored.texture_bindings.is_empty());
    assert_eq!(colored.triangles[0].color, Vec4::new(1.0, 0.0, 0.0, 0.5));
    home.furniture[0].color = Some(0x00ff00);
    let whole_piece = project(&home);
    assert!(whole_piece.texture_bindings.is_empty());
    assert_ne!(
        whole_piece.triangles[0].color,
        Vec4::new(0.0, 1.0, 0.0, 0.5)
    );
    home.furniture[0].materials[0].color = Some(0);
    assert!(project(&home).triangles.is_empty());
}

#[test]
fn every_home_object_owns_its_own_incremental_group() {
    let resolver = FurnitureTextureResolver {
        obj: b"v 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3\n".to_vec(),
        texture: Vec::new(),
    };
    let mut home = Home::default();
    home.walls.push(Wall {
        id: "wall".into(),
        properties: BTreeMap::new(),
        x_start: 0.0,
        y_start: 0.0,
        x_end: 400.0,
        y_end: 0.0,
        thickness: 10.0,
        height: Some(250.0),
        height_at_end: None,
        arc_extent: None,
        level_id: None,
        wall_at_start_id: None,
        wall_at_end_id: None,
        left_side_color: Some(0xAA_BB_CC),
        left_side_texture: None,
        left_side_shininess: 0.0,
        left_side_baseboard: None,
        right_side_color: Some(0xAA_BB_CC),
        right_side_texture: None,
        right_side_shininess: 0.0,
        right_side_baseboard: None,
        symmetric: true,
        pattern: None,
        top_color: None,
    });
    let mut chair = HomePieceOfFurniture::new("chair", "Chair", 100.0, 50.0, 60.0);
    chair.model = Some(ContentProperty("model".into()));
    home.furniture.push(chair);
    let mut table = HomePieceOfFurniture::new("table", "Table", 250.0, 50.0, 60.0);
    table.model = Some(ContentProperty("model".into()));
    home.furniture.push(table);

    let scene_of = |home: &Home| {
        let graph = SceneGraph::from_home(home);
        let models = project_furniture_models(home, &resolver, &FurnitureModelOptions::default());
        RasterScene::from_scene(&graph, &models)
    };
    let before = scene_of(&home);
    let group_triangles = |scene: &RasterScene, group: u64| {
        scene
            .triangle_groups
            .iter()
            .filter(|run| run.group == group)
            .flat_map(|run| {
                &scene.triangles[run.first_triangle..run.first_triangle + run.triangle_count]
            })
            .map(|triangle| triangle.vertices.map(|vertex| vertex.position_world_cm))
            .collect::<Vec<_>>()
    };

    let wall_group = sh3d_render::raster_group_id(&"wall".into());
    let chair_group = sh3d_render::raster_group_id(&"chair".into());
    let table_group = sh3d_render::raster_group_id(&"table".into());
    for group in [wall_group, chair_group, table_group] {
        assert!(
            !group_triangles(&before, group).is_empty(),
            "every visible object must publish geometry of its own"
        );
    }
    assert_eq!(
        before
            .triangle_groups
            .iter()
            .map(|run| run.triangle_count)
            .sum::<usize>(),
        before.triangles.len(),
        "every triangle must belong to exactly one object"
    );

    // Moving one piece of furniture may only change that piece's geometry: this
    // is what lets the Unreal bridge republish one object instead of the home.
    home.furniture[0].x += 35.0;
    let after = scene_of(&home);
    assert_ne!(
        group_triangles(&before, chair_group),
        group_triangles(&after, chair_group)
    );
    assert_eq!(
        group_triangles(&before, table_group),
        group_triangles(&after, table_group)
    );
    assert_eq!(
        group_triangles(&before, wall_group),
        group_triangles(&after, wall_group)
    );
}

#[test]
fn furniture_visual_asset_geometry_is_local_and_stable_across_placement_changes() {
    let resolver = FurnitureTextureResolver {
        obj: b"v 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3\n".to_vec(),
        texture: Vec::new(),
    };
    let mut home = Home::default();
    let mut chair = HomePieceOfFurniture::new("chair", "Chair", 100.0, 50.0, 60.0);
    chair.model = Some(ContentProperty("model".into()));
    home.furniture.push(chair);

    let before_models =
        project_furniture_models(&home, &resolver, &FurnitureModelOptions::default());
    let before = RasterScene::from_furniture_instance_local(&before_models, &home.furniture[0].id)
        .expect("resolved furniture has local geometry");

    home.furniture[0].x += 35.0;
    home.furniture[0].angle += 0.5;
    let after_models =
        project_furniture_models(&home, &resolver, &FurnitureModelOptions::default());
    let after = RasterScene::from_furniture_instance_local(&after_models, &home.furniture[0].id)
        .expect("moved furniture keeps local geometry");

    assert_eq!(before.triangles, after.triangles);
    assert_eq!(before.texture_bindings, after.texture_bindings);
    assert_eq!(before.material_bindings, after.material_bindings);
    assert_eq!(before.textures, after.textures);
    assert_eq!(before.triangle_groups, after.triangle_groups);
}

#[test]
fn authored_back_faces_and_mirrors_select_the_lit_visible_side() {
    let resolver = FurnitureTextureResolver {
        obj: b"v -1 -1 0\nv 1 -1 0\nv 1 1 0\nv -1 1 0\nvn 0 0 1\nf 1//1 2//1 3//1\nf 1//1 3//1 4//1\n".to_vec(),
        texture: Vec::new(),
    };
    for mirrored in [false, true] {
        for (legacy_back, flags, back_face) in [
            (false, None, false), (true, None, true),
            (false, Some(1), true), (true, Some(0), false),
        ] {
            let mut home = Home::default();
            let mut piece = HomePieceOfFurniture::new("panel", "Panel", 80., 1., 80.);
            piece.model = Some(ContentProperty("model".into()));
            piece.model_mirrored = mirrored;
            piece.back_face_shown = legacy_back;
            piece.model_flags = flags;
            home.furniture.push(piece);
            let models = project_furniture_models(&home, &resolver, &FurnitureModelOptions::default());
            let scene = RasterScene::furniture_instance_geometry(&models, &"panel".into()).unwrap();
            let expected_normal = if back_face { Vec3::NEG_Z } else { Vec3::Z };
            let center = scene.triangles.iter().flat_map(|triangle| triangle.vertices)
                .map(|vertex| vertex.position_world_cm).sum::<Vec3>() / 6.;
            let mut render_options = options(32, 32);
            render_options.lighting = RasterLighting {
                ambient: 0., diffuse: 1., direction_to_light_world: expected_normal,
            };
            for side in [1., -1.] {
                let view = glam::camera::rh::view::look_at_mat4(center + expected_normal * (100. * side), center, Vec3::Y);
                let image = rasterize(&scene, &RasterCamera::new(view, std::f32::consts::FRAC_PI_3), &render_options).unwrap();
                let center_pixel = &image.rgba[(16 * 32 + 16) * 4..(16 * 32 + 16) * 4 + 4];
                if side > 0. {
                    assert!(center_pixel[..3].iter().map(|channel| u32::from(*channel)).sum::<u32>() > 150,
                        "authored side must face the light: mirrored={mirrored}, legacy={legacy_back}, flags={flags:?}, pixel={center_pixel:?}");
                } else {
                    assert_eq!(center_pixel, &[0, 0, 0, 255], "opposite side remains culled");
                }
            }
        }
    }
}

#[test]
fn model_front_silhouette_refills_straight_and_curved_wall_cutouts() {
    let resolver = FurnitureTextureResolver {
        obj: b"v -0.5 -0.5 0\nv 0.5 -0.5 0\nv 0.5 0 0\nv -0.5 0 0\nv 0 0.5 0\nf 1 2 3 4\nf 4 3 5\n"
            .to_vec(),
        texture: Vec::new(),
    };
    let mut home = Home::default();
    home.walls.push(Wall {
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
        left_side_color: Some(0xAA_BB_CC),
        left_side_texture: None,
        left_side_shininess: 0.0,
        left_side_baseboard: None,
        right_side_color: Some(0xAA_BB_CC),
        right_side_texture: None,
        right_side_shininess: 0.0,
        right_side_baseboard: None,
        symmetric: true,
        pattern: None,
        top_color: None,
    });
    let mut door = HomePieceOfFurniture::new("model-door", "Model door", 30.0, 20.0, 200.0);
    door.x = 50.0;
    door.model = Some(ContentProperty("model".into()));
    door.kind = FurnitureKind::DoorOrWindow(DoorOrWindowData {
        cut_out_shape: None,
        ..DoorOrWindowData::default()
    });
    home.furniture.push(door);
    let graph = SceneGraph::from_home(&home);
    let models = project_furniture_models(&home, &resolver, &FurnitureModelOptions::default());
    let patches = project_model_opening_meshes(&graph, &models);
    assert_eq!(patches.len(), 2);
    assert!(patches.iter().all(|mesh| !mesh.indices.is_empty()));
    let patch_area = |meshes: &[sh3d_scene::SceneMesh]| {
        meshes
            .iter()
            .flat_map(|mesh| {
                mesh.indices.chunks_exact(3).map(|triangle| {
                    let points = [triangle[0], triangle[1], triangle[2]]
                        .map(|index| mesh.vertices[index as usize].position_cm);
                    (points[1] - points[0])
                        .cross(points[2] - points[0])
                        .length()
                        * 0.5
                })
            })
            .sum::<f32>()
    };
    let single_patch_area = patch_area(&patches);

    let without_model_patch = RasterScene::from_scene(&graph, &SceneFurnitureModels::default());
    let with_model_patch = RasterScene::from_scene(&graph, &models);
    let model_triangle_count = models.assets[0]
        .parts
        .iter()
        .map(|part| part.indices.len() / 3)
        .sum::<usize>();
    assert!(
        with_model_patch.triangles.len()
            > without_model_patch.triangles.len() + model_triangle_count
    );

    let mut overlap = home.furniture[0].clone();
    overlap.id = "model-door-overlap".into();
    overlap.x = 58.0;
    home.furniture.push(overlap);
    let overlapping_graph = SceneGraph::from_home(&home);
    let overlapping_models =
        project_furniture_models(&home, &resolver, &FurnitureModelOptions::default());
    let overlapping_patches = project_model_opening_meshes(&overlapping_graph, &overlapping_models);
    assert_eq!(overlapping_patches.len(), 4);
    assert!(patch_area(&overlapping_patches) < single_patch_area * 2.0);
    home.furniture.pop();

    let mut explicit_overlap = home.furniture[0].clone();
    explicit_overlap.id = "explicit-door-overlap".into();
    explicit_overlap.x = 58.0;
    if let FurnitureKind::DoorOrWindow(data) = &mut explicit_overlap.kind {
        data.cut_out_shape = Some("M0,0 H1 V1 H0 z".into());
    }
    home.furniture.push(explicit_overlap);
    let mixed_graph = SceneGraph::from_home(&home);
    let mixed_models =
        project_furniture_models(&home, &resolver, &FurnitureModelOptions::default());
    let mixed_patches = project_model_opening_meshes(&mixed_graph, &mixed_models);
    assert_eq!(mixed_patches.len(), 2);
    assert!(patch_area(&mixed_patches) < single_patch_area);
    home.furniture.pop();

    home.walls[0].arc_extent = Some(std::f32::consts::PI);
    home.furniture[0].y = -50.0;
    let curved_graph = SceneGraph::from_home(&home);
    let curved_models =
        project_furniture_models(&home, &resolver, &FurnitureModelOptions::default());
    let curved_patches = project_model_opening_meshes(&curved_graph, &curved_models);
    assert_eq!(curved_patches.len(), 2);
    assert!(curved_patches.iter().all(|patch| {
        patch.vertices.iter().all(|vertex| {
            vertex.position_cm.is_finite()
                && vertex.normal.is_finite()
                && vertex.texture_uv_cm.is_finite()
        })
    }));
    let curved_xz = curved_patches[0]
        .vertices
        .iter()
        .map(|vertex| Vec2::new(vertex.position_cm.x, vertex.position_cm.z))
        .collect::<Vec<_>>();
    assert!(curved_xz.windows(3).any(|points| {
        (points[1] - points[0])
            .perp_dot(points[2] - points[1])
            .abs()
            > 0.01
    }));
}

#[test]
fn furniture_home_texture_uses_java_object_linear_coordinates_and_scaled_transform() {
    let resolver = FurnitureTextureResolver {
        obj: b"v 0 0 0\nv 1 0 0\nv 0 1 0\nvt .2 .3\nvt .4 .5\nvt .6 .7\nf 1/1 2/2 3/3\n".to_vec(),
        texture: png_rgba(1, 1, &[255, 255, 255, 255]),
    };
    let mut home = Home::default();
    let mut piece = HomePieceOfFurniture::new("textured", "Textured", 100.0, 20.0, 50.0);
    piece.model = Some(ContentProperty("model".into()));
    piece.texture = Some(HomeTexture {
        catalog_id: None,
        name: "Texture".into(),
        creator: None,
        image: ContentProperty("texture".into()),
        width: 100.0,
        height: 50.0,
        x_offset: 0.0,
        y_offset: 0.0,
        angle: 0.0,
        scale: 1.0,
        fitting_area: false,
        left_to_right_oriented: true,
    });
    home.furniture.push(piece);
    let graph = SceneGraph::from_home(&home);
    let models = project_furniture_models(&home, &resolver, &FurnitureModelOptions::default());
    let scene = RasterScene::from_scene(&graph, &models);
    assert_eq!(scene.texture_bindings.len(), 1);
    let coordinates = scene.texture_bindings[0].texture_coordinates;
    assert!((coordinates[0] - glam::Vec2::ZERO).length() < 1.0e-5);
    assert!((coordinates[1] - glam::Vec2::X).length() < 1.0e-5);
    assert!((coordinates[2] - glam::Vec2::Y).length() < 1.0e-5);
}

#[test]
fn scene_projection_carries_java_point_and_surface_material_channels() {
    let mut home = Home::default();
    home.environment.light_color = 0;
    home.environment.subpart_size_under_light = 10.0;
    let mut lamp = HomePieceOfFurniture::new("preview-lamp", "Lamp", 100.0, 40.0, 80.0);
    lamp.x = 10.0;
    lamp.y = 20.0;
    lamp.elevation = 5.0;
    lamp.kind = FurnitureKind::Light(LightData {
        power: 0.5,
        light_sources: vec![LightSource {
            x: 0.5,
            y: 0.5,
            z: 0.5,
            color: 0xff_00_00,
            diameter: None,
        }],
        light_source_material_names: Vec::new(),
    });
    home.furniture.push(lamp);
    let mut room = surface_room();
    room.floor_shininess = 0.5;
    home.rooms.push(room);
    let graph = SceneGraph::from_home(&home);
    let rig = RasterLightingRig::from_scene(&graph);
    assert_eq!(rig.points.len(), 1);
    assert_eq!(rig.points[0].color_rgb, Vec3::new(0.5, 0.0, 0.0));
    assert_eq!(rig.points[0].position_world_cm, Vec3::new(10.0, 45.0, 20.0));
    assert_eq!(rig.points[0].attenuation, Vec3::new(0.25, 0.0, 0.000_002_5));

    let scene = RasterScene::from_scene(&graph, &SceneFurnitureModels::default());
    let material = scene.material_bindings.first().unwrap();
    assert_eq!(material.ambient_rgb, Vec3::ONE);
    assert_eq!(material.specular_rgb, Vec3::splat(0.5));
    assert_eq!(material.shininess, 64.0);
}

#[test]
fn visibility_shadow_is_bounded_and_triangle_order_independent() {
    let mut receiver = triangle(10, 10.0, Vec4::ONE);
    for vertex in &mut receiver.vertices {
        vertex.normal_world = Vec3::X;
    }
    let blocker = RasterTriangle {
        key: 20,
        vertices: [
            vertex(Vec3::new(2.0, -2.0, -12.0)),
            vertex(Vec3::new(2.0, 2.0, -12.0)),
            vertex(Vec3::new(2.0, 0.0, -8.0)),
        ],
        color: Vec4::new(0.1, 0.1, 0.1, 1.0),
        cull_face: RasterCullFace::None,
    };
    let scene = RasterScene {
        triangles: vec![receiver, blocker],
        ..RasterScene::default()
    };
    let rig = RasterLightingRig {
        ambient_rgb: Vec3::splat(0.1),
        directional: vec![RasterDirectionalLight {
            color_rgb: Vec3::ONE,
            direction_to_light_world: Vec3::X,
        }],
        points: Vec::new(),
    };
    let camera = RasterCamera::new(Mat4::IDENTITY, std::f32::consts::FRAC_PI_2);
    let mut render_options =
        options(32, 32).with_java_preview_features(RasterJavaPreviewFeatures {
            point_lights: false,
            specular_highlights: false,
            visibility_shadows: true,
        });
    render_options.lighting_rig = Some(rig);
    let first = rasterize(&scene, &camera, &render_options).unwrap();
    let mut reversed = scene.clone();
    reversed.triangles.reverse();
    let second = rasterize(&reversed, &camera, &render_options).unwrap();
    assert_eq!(first.rgba, second.rgba);
    assert!(center(&first)[0] <= 26, "{:?}", center(&first));
    assert!(first.diagnostics.shadow_rays > 0);
    assert!(first.diagnostics.shadow_triangle_tests > 0);
    assert!(first.diagnostics.shadow_bvh_nodes > 0);

    let mut transparent_blocker = scene.clone();
    transparent_blocker.triangles[1].color.w = 0.5;
    let transmitted = rasterize(&transparent_blocker, &camera, &render_options).unwrap();
    assert!(center(&transmitted)[0] > center(&first)[0]);

    let mut bvh_limited = render_options.clone();
    bvh_limited.limits.max_shadow_bvh_nodes = 0;
    assert_eq!(
        rasterize(&scene, &camera, &bvh_limited),
        Err(RasterError::Limit("shadow BVH node count"))
    );
    render_options.limits.max_shadow_rays = 0;
    assert_eq!(
        rasterize(&scene, &camera, &render_options),
        Err(RasterError::Limit("shadow ray count"))
    );
}

#[test]
fn r9047_preview_light_material_and_floor_shadow_sources_are_pinned() {
    let source_root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../sweethome3d-code-r9047-trunk/SweetHome3D/src/com/eteks/sweethome3d");
    let furniture = fs::read(source_root.join("j3d/HomePieceOfFurniture3D.java")).unwrap();
    assert!(bytes_contain(
        &furniture,
        b"new Point3f(0.25f, 0, 0.0000025f)"
    ));
    assert!(bytes_contain(
        &furniture,
        b"lightColor.getRed()   / 255f * power"
    ));
    assert!(bytes_contain(&furniture, b"pointLight.setPosition("));
    let object = fs::read(source_root.join("j3d/Object3DBranch.java")).unwrap();
    assert!(bytes_contain(
        &object,
        b"new Color3f(shininess, shininess, shininess), Math.max(1, shininess * 128)"
    ));
    let component = fs::read(source_root.join("swing/HomeComponent3D.java")).unwrap();
    assert!(bytes_contain(&component, b"piece.getElevation() == 0"));
    assert!(bytes_contain(&component, b"getElevation() + 0.49f"));
    assert!(bytes_contain(
        &component,
        b"TransparencyAttributes.NICEST, 0.7f"
    ));
    assert!(bytes_contain(
        &component,
        b"view.setProjectionPolicy(this.projection == Projection.PERSPECTIVE"
    ));
    assert!(bytes_contain(
        &component,
        b"view.setFieldOfView(fieldOfView)"
    ));
    assert!(
        !bytes_contain(&component, b"camera.getLens()"),
        "the Java3D preview deliberately ignores photo lens selection"
    );

    let texture_manager = fs::read(source_root.join("j3d/TextureManager.java")).unwrap();
    assert!(bytes_contain(
        &texture_manager,
        b"new TextureLoader(image).getTexture()"
    ));
    assert!(bytes_contain(
        &texture_manager,
        b"texture.setMinFilter(Texture.NICEST)"
    ));
    assert!(bytes_contain(
        &texture_manager,
        b"texture.setMagFilter(Texture.NICEST)"
    ));
    let object_branch = fs::read(source_root.join("j3d/Object3DBranch.java")).unwrap();
    assert!(bytes_contain(
        &object_branch,
        b"transform.setScale(new Vector3d(textureScale / textureWidth, textureScale / textureHeight, textureScale))"
    ));
    assert!(bytes_contain(&object_branch, b"transform.mul(rotation)"));
}

#[test]
fn java_sky_is_camera_centered_and_ground_fills_lower_view() {
    let home = Home::default();
    let graph = SceneGraph::from_home(&home);
    let environment = project_environment_3d(
        &home,
        &graph,
        &MissingResolver,
        &Environment3dOptions::default(),
    );
    let scene = RasterScene::from_scene_with_environment(
        &graph,
        &SceneFurnitureModels::default(),
        &environment,
    );
    let camera = RasterCamera::new(
        glam::camera::rh::view::look_at_mat4(
            Vec3::new(0.0, 100.0, 500.0),
            Vec3::new(0.0, 100.0, 0.0),
            Vec3::Y,
        ),
        std::f32::consts::FRAC_PI_2,
    );
    let image = rasterize(
        &scene,
        &camera,
        &options(64, 48).with_java_scene_lighting(&graph),
    )
    .unwrap();
    assert_eq!(pixel(&image, 32, 2), [204, 228, 252, 255]);
    assert_eq!(pixel(&image, 32, 45), [168, 168, 168, 255]);
    assert!(image.diagnostics.emitted_triangles > 0);

    let mut alpha_environment = environment;
    alpha_environment.textures.push(SceneModelTexture {
        key: "half-red-sky".into(),
        source_name: "half-red-sky".into(),
        source_hash: 1,
        width: 1,
        height: 1,
        rgba: vec![255, 0, 0, 128],
        has_alpha: true,
    });
    let sky = alpha_environment
        .meshes
        .iter_mut()
        .find(|mesh| mesh.kind == SceneEnvironmentMeshKind::Sky)
        .unwrap();
    sky.texture_index = Some(0);
    sky.color_rgb = Vec3::ONE;
    let alpha_scene = RasterScene::from_scene_with_environment(
        &graph,
        &SceneFurnitureModels::default(),
        &alpha_environment,
    );
    let alpha_image = rasterize(
        &alpha_scene,
        &camera,
        &options(64, 48).with_java_scene_lighting(&graph),
    )
    .unwrap();
    assert_eq!(pixel(&alpha_image, 32, 2), [230, 114, 126, 255]);
    assert!(alpha_image.diagnostics.transparent_fragments > 0);
}

#[test]
fn below_ground_java_background_interpolates_vertex_grayscale() {
    let mut home = Home::default();
    home.top_camera.z = -10.0;
    let graph = SceneGraph::from_home(&home);
    let environment = project_environment_3d(
        &home,
        &graph,
        &MissingResolver,
        &Environment3dOptions::default(),
    );
    let scene = RasterScene::from_scene_with_environment(
        &graph,
        &SceneFurnitureModels::default(),
        &environment,
    );
    assert!(scene.background_triangles.iter().any(|triangle| {
        triangle
            .vertices
            .iter()
            .any(|vertex| vertex.color.x <= 0.4 + f32::EPSILON)
    }));
    let camera = RasterCamera::new(
        glam::camera::rh::view::look_at_mat4(
            Vec3::new(0.0, -10.0, 500.0),
            Vec3::new(0.0, -10.0, 0.0),
            Vec3::Y,
        ),
        std::f32::consts::FRAC_PI_2,
    );
    let image = rasterize(&scene, &camera, &options(64, 48)).unwrap();
    let horizon = pixel(&image, 32, 25);
    let nadir = pixel(&image, 32, 47);
    assert_eq!(horizon[0], horizon[1]);
    assert_eq!(horizon[1], horizon[2]);
    assert_eq!(nadir[0], nadir[1]);
    assert_eq!(nadir[1], nadir[2]);
    assert!(nadir[0] < horizon[0], "{nadir:?} >= {horizon:?}");
}

#[test]
fn opaque_z_buffer_is_order_independent() {
    let far = triangle(10, 10.0, Vec4::new(1.0, 0.0, 0.0, 1.0));
    let near = triangle(20, 5.0, Vec4::new(0.0, 1.0, 0.0, 1.0));
    let camera = RasterCamera::new(Mat4::IDENTITY, std::f32::consts::FRAC_PI_2);
    let first = rasterize(
        &RasterScene {
            triangles: vec![far.clone(), near.clone()],
            omitted_line_parts: 0,
            ..RasterScene::default()
        },
        &camera,
        &options(32, 32),
    )
    .unwrap();
    let second = rasterize(
        &RasterScene {
            triangles: vec![near, far],
            omitted_line_parts: 0,
            ..RasterScene::default()
        },
        &camera,
        &options(32, 32),
    )
    .unwrap();
    assert_eq!(first.rgba, second.rgba);
    assert_eq!(center(&first), [0, 255, 0, 255]);
    assert_eq!(first.semantic_hash64(), 15_221_851_708_348_460_837);
}

#[test]
fn triangle_crossing_java_near_plane_is_clipped_before_projection() {
    let triangle = RasterTriangle {
        key: 1,
        vertices: [
            vertex(Vec3::new(-1.0, -1.0, -1.0)),
            vertex(Vec3::new(4.0, -3.0, -10.0)),
            vertex(Vec3::new(0.0, 4.0, -10.0)),
        ],
        color: Vec4::ONE,
        cull_face: RasterCullFace::None,
    };
    let image = rasterize(
        &RasterScene {
            triangles: vec![triangle],
            omitted_line_parts: 0,
            ..RasterScene::default()
        },
        &RasterCamera::new(Mat4::IDENTITY, std::f32::consts::FRAC_PI_2),
        &options(64, 64),
    )
    .unwrap();
    assert_eq!(image.diagnostics.near_clipped_triangles, 1);
    assert_eq!(image.diagnostics.emitted_triangles, 2);
    let white_pixels = image
        .rgba
        .chunks_exact(4)
        .filter(|pixel| pixel[..3] == [255, 255, 255])
        .count();
    assert!(white_pixels > 0);
    assert!(white_pixels < (64 * 64) as usize);
}

#[test]
fn transparent_walls_are_depth_sorted_and_order_independent() {
    let opaque = triangle(30, 10.0, Vec4::new(0.0, 0.0, 1.0, 1.0));
    let far_wall = triangle(20, 7.0, Vec4::new(1.0, 0.0, 0.0, 0.5));
    let near_wall = triangle(10, 5.0, Vec4::new(0.0, 1.0, 0.0, 0.5));
    let camera = RasterCamera::new(Mat4::IDENTITY, std::f32::consts::FRAC_PI_2);
    let first = rasterize(
        &RasterScene {
            triangles: vec![opaque.clone(), far_wall.clone(), near_wall.clone()],
            omitted_line_parts: 0,
            ..RasterScene::default()
        },
        &camera,
        &options(24, 24),
    )
    .unwrap();
    let second = rasterize(
        &RasterScene {
            triangles: vec![near_wall, opaque, far_wall],
            omitted_line_parts: 0,
            ..RasterScene::default()
        },
        &camera,
        &options(24, 24),
    )
    .unwrap();
    assert_eq!(first.rgba, second.rgba);
    assert_eq!(center(&first), [64, 128, 64, 255]);
    assert!(first.diagnostics.transparent_fragments > 0);
}

#[test]
fn front_back_and_none_culling_are_explicit() {
    let mut front = triangle(1, 5.0, Vec4::ONE);
    let camera = RasterCamera::new(Mat4::IDENTITY, std::f32::consts::FRAC_PI_2);
    let front_image = rasterize(
        &RasterScene {
            triangles: vec![front.clone()],
            omitted_line_parts: 0,
            ..RasterScene::default()
        },
        &camera,
        &options(16, 16),
    )
    .unwrap();
    assert_eq!(center(&front_image), [255; 4]);

    front.cull_face = RasterCullFace::Front;
    let culled = rasterize(
        &RasterScene {
            triangles: vec![front],
            omitted_line_parts: 0,
            ..RasterScene::default()
        },
        &camera,
        &options(16, 16),
    )
    .unwrap();
    assert_eq!(center(&culled), [0, 0, 0, 255]);
}

#[test]
fn allocation_limits_fail_closed() {
    let scene = RasterScene {
        triangles: vec![triangle(1, 5.0, Vec4::ONE)],
        omitted_line_parts: 0,
        ..RasterScene::default()
    };
    let camera = RasterCamera::new(Mat4::IDENTITY, std::f32::consts::FRAC_PI_2);
    let mut constrained = options(16, 16);
    constrained.limits.max_pixels = 255;
    assert_eq!(
        rasterize(&scene, &camera, &constrained),
        Err(RasterError::Limit("pixel count"))
    );

    constrained.limits.max_pixels = 256;
    constrained.limits.max_triangles = 0;
    assert_eq!(
        rasterize(&scene, &camera, &constrained),
        Err(RasterError::Limit("triangle count"))
    );
}

#[test]
fn texture_uvs_are_perspective_correct() {
    let textured = RasterTriangle {
        key: 41,
        vertices: [
            vertex(Vec3::new(-4.0, -4.0, -5.0)),
            vertex(Vec3::new(8.0, -8.0, -10.0)),
            vertex(Vec3::new(0.0, 8.0, -10.0)),
        ],
        color: Vec4::ONE,
        cull_face: RasterCullFace::None,
    };
    let scene = RasterScene {
        triangles: vec![textured],
        textures: vec![RasterTexture {
            key: "red-blue".into(),
            width: 2,
            height: 1,
            rgba: vec![255, 0, 0, 255, 0, 0, 255, 255],
        }],
        texture_bindings: vec![RasterTextureBinding {
            triangle_key: 41,
            texture_index: 0,
            texture_coordinates: [
                glam::Vec2::new(0.0, 0.5),
                glam::Vec2::new(1.0, 0.5),
                glam::Vec2::new(0.5, 0.5),
            ],
        }],
        ..RasterScene::default()
    };
    let image = rasterize(
        &scene,
        &RasterCamera::new(Mat4::IDENTITY, std::f32::consts::FRAC_PI_2),
        &options(64, 64),
    )
    .unwrap();
    let center = center(&image);
    assert!(center[0] > center[2], "{center:?}");
    assert_eq!(image.diagnostics.textured_fragments, 1_352);
}

#[test]
fn texture_alpha_is_tested_composited_and_order_independent() {
    let opaque = triangle(10, 10.0, Vec4::new(0.0, 1.0, 0.0, 1.0));
    let textured = triangle(20, 5.0, Vec4::ONE);
    let binding = RasterTextureBinding {
        triangle_key: 20,
        texture_index: 0,
        texture_coordinates: [glam::Vec2::ZERO; 3],
    };
    let texture = RasterTexture {
        key: "half-blue".into(),
        width: 1,
        height: 1,
        rgba: vec![0, 0, 255, 127],
    };
    let first = RasterScene {
        triangles: vec![opaque.clone(), textured.clone()],
        textures: vec![texture.clone()],
        texture_bindings: vec![binding],
        ..RasterScene::default()
    };
    let second = RasterScene {
        triangles: vec![textured, opaque],
        textures: vec![texture],
        texture_bindings: vec![binding],
        ..RasterScene::default()
    };
    let camera = RasterCamera::new(Mat4::IDENTITY, std::f32::consts::FRAC_PI_2);
    let image = rasterize(&first, &camera, &options(24, 24)).unwrap();
    let reversed = rasterize(&second, &camera, &options(24, 24)).unwrap();
    assert_eq!(image.rgba, reversed.rgba);
    assert_eq!(center(&image), [0, 128, 127, 255]);

    let mut alpha_test = options(24, 24);
    alpha_test.alpha_test_threshold = 0.5;
    let tested = rasterize(&first, &camera, &alpha_test).unwrap();
    assert_eq!(center(&tested), [0, 255, 0, 255]);
    assert!(tested.diagnostics.alpha_tested_fragments > 0);
}

#[test]
fn projected_room_surface_texture_reaches_raster_uv_sampling() {
    let mut home = Home::default();
    home.rooms.push(surface_room());
    let graph = SceneGraph::from_home(&home);
    let floor_key = graph
        .geometry
        .meshes()
        .find(|mesh| mesh.source_id.as_str() == "surface-room")
        .unwrap()
        .key
        .clone();
    let surfaces = SceneSurfaceTextures {
        finishes: Vec::new(),
        textures: vec![SceneModelTexture {
            key: "surface-checker".into(),
            source_name: "surface-checker".into(),
            source_hash: 1,
            width: 2,
            height: 1,
            rgba: vec![255, 0, 0, 255, 0, 0, 255, 255],
            has_alpha: false,
        }],
        bindings: vec![SceneSurfaceTextureBinding {
            mesh_key: floor_key,
            texture_index: 0,
            transform: SceneTextureTransform {
                matrix: glam::Mat3::from_scale(glam::Vec2::new(1.0 / 200.0, -1.0 / 100.0)),
            },
        }],
        issues: Vec::new(),
    };
    let textured = RasterScene::from_scene_with_surface_textures(
        &graph,
        &SceneFurnitureModels::default(),
        &surfaces,
    );
    let color_only = RasterScene::from_scene(&graph, &SceneFurnitureModels::default());
    let camera = RasterCamera::new(
        glam::camera::rh::view::look_at_mat4(
            Vec3::new(100.0, 300.0, 50.0),
            Vec3::new(100.0, 0.0, 50.0),
            Vec3::NEG_Z,
        ),
        std::f32::consts::FRAC_PI_2,
    );
    let textured_image = rasterize(&textured, &camera, &options(64, 64)).unwrap();
    let color_image = rasterize(&color_only, &camera, &options(64, 64)).unwrap();
    assert!(textured_image.diagnostics.textured_fragments > 0);
    assert_ne!(textured_image.rgba, color_image.rgba);
}

#[test]
fn immutable_real_obj_renders_repeatably_without_painter_needles() {
    let path = Path::new(r"C:\Users\naved\OneDrive\Documents\our-new-home-v2.sh3d");
    if !path.exists() {
        return;
    }
    let before = fs::metadata(path).unwrap().len();
    let loaded = read_home(fs::File::open(path).unwrap()).unwrap();
    let piece = first_obj_leaf(&loaded.home.furniture)
        .expect("supplied fixture should contain an OBJ model")
        .clone();
    let mut home = Home::default();
    home.levels = loaded.home.levels;
    home.furniture.push(piece);
    let resolver = Sh3dArchiveModelResolver::new(path);
    let models = project_furniture_models(&home, &resolver, &FurnitureModelOptions::default());
    assert!(models.issues.is_empty(), "{:?}", models.issues);
    let graph = SceneGraph::from_home(&home);
    let scene = RasterScene::from_scene(&graph, &models);
    assert!(scene.triangles.len() > 10_000);
    let bounds = models.instances[0].world_bounds;
    let center = bounds.center();
    let distance = bounds.size().max_element().max(1.0) * 1.75;
    let camera = RasterCamera::new(
        Mat4::from_translation(-(center + Vec3::Z * distance)),
        std::f32::consts::FRAC_PI_3,
    );
    let first = rasterize(&scene, &camera, &options(128, 96)).unwrap();
    let mut reversed = scene.clone();
    reversed.triangles.reverse();
    let second = rasterize(&reversed, &camera, &options(128, 96)).unwrap();
    assert_eq!(first.rgba, second.rgba);
    assert!(
        first
            .rgba
            .chunks_exact(4)
            .any(|pixel| pixel != [0, 0, 0, 255])
    );
    assert_eq!(fs::metadata(path).unwrap().len(), before);
}

#[test]
fn immutable_real_multipart_texture_resolves_and_rasterizes() {
    let path = Path::new(r"C:\Users\naved\OneDrive\Documents\our-new-home-v2.sh3d");
    if !path.exists() {
        return;
    }
    let before = fs::metadata(path).unwrap().len();
    let loaded = read_home(fs::File::open(path).unwrap()).unwrap();
    let piece = obj_leaf_with_locator_prefix(&loaded.home.furniture, "dryer_machine/")
        .expect("supplied fixture should contain its textured dryer")
        .clone();
    let mut home = Home::default();
    home.levels = loaded.home.levels;
    home.furniture.push(piece);
    let models = project_furniture_models(
        &home,
        &Sh3dArchiveModelResolver::new(path),
        &FurnitureModelOptions::default(),
    );
    assert!(models.issues.is_empty(), "{:?}", models.issues);
    assert!(
        models.texture_issues.is_empty(),
        "{:?}",
        models.texture_issues
    );
    assert_eq!(models.textures.len(), 1);
    let graph = SceneGraph::from_home(&home);
    let scene = RasterScene::from_scene(&graph, &models);
    assert!(!scene.texture_bindings.is_empty());
    let bounds = models.instances[0].world_bounds;
    let center = bounds.center();
    let distance = bounds.size().max_element().max(1.0) * 1.75;
    let camera = RasterCamera::new(
        Mat4::from_translation(-(center + Vec3::Z * distance)),
        std::f32::consts::FRAC_PI_3,
    );
    let first = rasterize(&scene, &camera, &options(128, 96)).unwrap();
    let mut reversed = scene.clone();
    reversed.triangles.reverse();
    let second = rasterize(&reversed, &camera, &options(128, 96)).unwrap();
    assert_eq!(first.rgba, second.rgba);
    assert!(first.diagnostics.textured_fragments > 0);
    assert_eq!(fs::metadata(path).unwrap().len(), before);
}

#[test]
fn immutable_real_room_and_wall_textures_reach_raster() {
    let path = Path::new(r"C:\Users\naved\OneDrive\Documents\our-new-home-v2.sh3d");
    if !path.exists() {
        return;
    }
    let before = fs::metadata(path).unwrap().len();
    let loaded = read_home(fs::File::open(path).unwrap()).unwrap();
    let graph = SceneGraph::from_home(&loaded.home);
    let resolver = Sh3dArchiveModelResolver::new(path);
    let surfaces = project_surface_textures(
        &loaded.home,
        &graph,
        &resolver,
        &SurfaceTextureOptions::default(),
    );
    assert!(surfaces.issues.is_empty(), "{:?}", surfaces.issues);
    let scene = RasterScene::from_scene_with_surface_textures(
        &graph,
        &SceneFurnitureModels::default(),
        &surfaces,
    );
    let camera = RasterCamera::from_scene_camera(&graph.camera);
    let first = rasterize(&scene, &camera, &options(128, 96)).unwrap();
    let mut reversed = scene.clone();
    reversed.triangles.reverse();
    let second = rasterize(&reversed, &camera, &options(128, 96)).unwrap();
    assert_eq!(first.rgba, second.rgba);
    assert!(first.diagnostics.textured_fragments > 0);
    assert_eq!(fs::metadata(path).unwrap().len(), before);
}

#[test]
fn synthetic_band_parallelism_is_byte_and_diagnostic_deterministic() {
    let scene = band_parallelism_scene();
    let camera = RasterCamera::new(Mat4::IDENTITY, std::f32::consts::FRAC_PI_2);
    for height in [7, 31, 37, 65] {
        let render_options = options(67, height);
        let serial =
            assert_raster_thread_count_independent(&scene, &camera, &render_options).unwrap();
        assert!(serial.diagnostics.shaded_fragments > 0);
        assert!(serial.diagnostics.transparent_fragments > 0);
        for y in [0, height / 2, height - 1] {
            assert_ne!(pixel(&serial, serial.width / 2, y), [0, 0, 0, 255]);
        }

        let mut reversed = scene.clone();
        reversed.triangles.reverse();
        let reversed_serial =
            assert_raster_thread_count_independent(&reversed, &camera, &render_options).unwrap();
        assert_eq!(serial.rgba, reversed_serial.rgba);
        assert_eq!(serial.diagnostics, reversed_serial.diagnostics);
    }
}

#[test]
fn synthetic_band_parallelism_limits_are_thread_count_independent() {
    let scene = band_parallelism_scene();
    let camera = RasterCamera::new(Mat4::IDENTITY, std::f32::consts::FRAC_PI_2);
    let mut exact = options(67, 37);
    let baseline = assert_raster_thread_count_independent(&scene, &camera, &exact).unwrap();
    let pixel_count = (exact.width * exact.height) as usize;
    let transparent_fragments = baseline.diagnostics.transparent_fragments;
    assert!(transparent_fragments > SYNTHETIC_TRANSPARENT_LAYERS);

    exact.limits.max_pixels = pixel_count;
    exact.limits.max_triangles = scene.triangles.len();
    exact.limits.max_transparent_fragments = transparent_fragments;
    exact.limits.max_transparent_fragments_per_pixel = SYNTHETIC_TRANSPARENT_LAYERS;
    assert_raster_thread_count_independent(&scene, &camera, &exact).unwrap();

    let mut over_pixel_limit = exact.clone();
    over_pixel_limit.limits.max_pixels = pixel_count - 1;
    assert_eq!(
        assert_raster_thread_count_independent(&scene, &camera, &over_pixel_limit),
        Err(RasterError::Limit("pixel count"))
    );

    let mut over_triangle_limit = exact.clone();
    over_triangle_limit.limits.max_triangles = scene.triangles.len() - 1;
    assert_eq!(
        assert_raster_thread_count_independent(&scene, &camera, &over_triangle_limit),
        Err(RasterError::Limit("triangle count"))
    );

    let mut over_transparent_limit = exact.clone();
    over_transparent_limit.limits.max_transparent_fragments = transparent_fragments - 1;
    assert_eq!(
        assert_raster_thread_count_independent(&scene, &camera, &over_transparent_limit),
        Err(RasterError::Limit("transparent fragment count"))
    );

    let mut over_per_pixel_limit = exact;
    over_per_pixel_limit
        .limits
        .max_transparent_fragments_per_pixel = SYNTHETIC_TRANSPARENT_LAYERS - 1;
    assert_eq!(
        assert_raster_thread_count_independent(&scene, &camera, &over_per_pixel_limit),
        Err(RasterError::Limit("transparent fragments per pixel"))
    );
}

#[test]
fn parallel_and_serial_real_environment_are_byte_identical() {
    let path = Path::new(r"C:\Users\naved\OneDrive\Documents\our-new-home-v2.sh3d");
    if !path.exists() {
        return;
    }
    let before = fs::metadata(path).unwrap().len();
    let loaded = read_home(fs::File::open(path).unwrap()).unwrap();
    let graph = SceneGraph::from_home(&loaded.home);
    let environment = project_environment_3d(
        &loaded.home,
        &graph,
        &Sh3dArchiveModelResolver::new(path),
        &Environment3dOptions::default(),
    );
    assert!(environment.issues.is_empty(), "{:?}", environment.issues);
    let scene = RasterScene::from_scene_with_environment(
        &graph,
        &SceneFurnitureModels::default(),
        &environment,
    );
    let camera = RasterCamera::from_scene_camera(&graph.camera);
    let render_options = options(128, 96).with_java_scene_lighting(&graph);
    let first = rasterize(&scene, &camera, &render_options).unwrap();
    let serial = rasterize(
        &scene,
        &camera,
        &render_options
            .clone()
            .with_parallelism(RasterParallelism::Serial),
    )
    .unwrap();
    let mut reversed = scene.clone();
    reversed.triangles.reverse();
    reversed.background_triangles.reverse();
    let second = rasterize(&reversed, &camera, &render_options).unwrap();
    assert_eq!(first.rgba, serial.rgba);
    assert_eq!(first.diagnostics, serial.diagnostics);
    assert_eq!(first.rgba, second.rgba);
    // The fixture is a user-edited home, so pin repeatability rather than an
    // absolute hash that changes whenever the home is saved again.
    let reloaded = read_home(fs::File::open(path).unwrap()).unwrap();
    let reloaded_graph = SceneGraph::from_home(&reloaded.home);
    let reloaded_environment = project_environment_3d(
        &reloaded.home,
        &reloaded_graph,
        &Sh3dArchiveModelResolver::new(path),
        &Environment3dOptions::default(),
    );
    let reloaded_scene = RasterScene::from_scene_with_environment(
        &reloaded_graph,
        &SceneFurnitureModels::default(),
        &reloaded_environment,
    );
    let third = rasterize(&reloaded_scene, &camera, &render_options).unwrap();
    assert_eq!(first.semantic_hash64(), third.semantic_hash64());
    assert!(first.diagnostics.shaded_fragments > 0);
    assert_eq!(fs::metadata(path).unwrap().len(), before);
}

#[test]
fn immutable_real_preview_point_specular_and_shadow_gate_is_repeatable() {
    let path = Path::new(r"C:\Users\naved\OneDrive\Documents\our-new-home-v2.sh3d");
    if !path.exists() {
        return;
    }
    let before_bytes = fs::read(path).unwrap();
    let before_hash = hash_bytes(&before_bytes);
    let mut loaded = read_home(std::io::Cursor::new(&before_bytes)).unwrap();
    // The fixture stores Java's point-light preview switch disabled. Enable it
    // only on the decoded in-memory copy so its real lamp sources exercise the
    // additive renderer without mutating the archive.
    loaded.home.environment.subpart_size_under_light = 10.0;
    let graph = SceneGraph::from_home(&loaded.home);
    let environment = project_environment_3d(
        &loaded.home,
        &graph,
        &Sh3dArchiveModelResolver::new(path),
        &Environment3dOptions::default(),
    );
    assert!(environment.issues.is_empty(), "{:?}", environment.issues);
    let scene = RasterScene::from_scene_with_environment(
        &graph,
        &SceneFurnitureModels::default(),
        &environment,
    );
    let camera = RasterCamera::from_scene_camera(&graph.camera);
    let render_options = options(64, 48).with_java_preview_lighting(&graph);
    let first = rasterize(&scene, &camera, &render_options).unwrap();
    let mut reversed = scene.clone();
    reversed.triangles.reverse();
    reversed.background_triangles.reverse();
    let second = rasterize(&reversed, &camera, &render_options).unwrap();
    assert_eq!(first.rgba, second.rgba);
    // The fixture is a user-edited home, so pin repeatability rather than an
    // absolute hash that changes whenever the home is saved again.
    let third = rasterize(&scene, &camera, &render_options).unwrap();
    assert_eq!(first.semantic_hash64(), third.semantic_hash64());
    // The number of real lamp sources follows the user's home; point-light
    // shading itself is pinned by the source-pinned synthetic test.
    assert!(first.diagnostics.shadow_bvh_nodes > 0);
    assert!(first.diagnostics.shadow_rays > 0);
    assert_eq!(hash_bytes(&fs::read(path).unwrap()), before_hash);
}

fn first_obj_leaf(furniture: &[HomePieceOfFurniture]) -> Option<&HomePieceOfFurniture> {
    for piece in furniture {
        if matches!(piece.kind, FurnitureKind::Group) {
            if let Some(found) = first_obj_leaf(&piece.children) {
                return Some(found);
            }
        } else if piece
            .model
            .as_ref()
            .is_some_and(|model| model.0.to_ascii_lowercase().ends_with(".obj"))
        {
            return Some(piece);
        }
    }
    None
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

fn surface_room() -> Room {
    Room {
        id: "surface-room".into(),
        properties: BTreeMap::new(),
        points: vec![
            glam::Vec2::ZERO,
            glam::Vec2::new(200.0, 0.0),
            glam::Vec2::new(200.0, 100.0),
            glam::Vec2::new(0.0, 100.0),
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
        ceiling_visible: false,
        ceiling_color: None,
        ceiling_texture: None,
        ceiling_shininess: 0.0,
        ceiling_flat: false,
        level_id: None,
    }
}
