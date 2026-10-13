use std::fs;
use std::path::Path;

use glam::{Mat4, Vec2, Vec3};
use sh3d_io::read_home;
use sh3d_photo::{
    CancellationToken, PhotoCamera, PhotoCullFace, PhotoError, PhotoLens, PhotoLight,
    PhotoMaterial, PhotoQuality, PhotoRenderOptions, PhotoScene, PhotoTexture, PhotoTriangle,
    PhotoVertex, render,
};
use sh3d_scene::{
    Environment3dOptions, FurnitureModelOptions, ModelContentResolver, ResolvedModelContent,
    SceneFurnitureModels, SceneGraph, SceneSurfaceTextures, Sh3dArchiveModelResolver,
    SurfaceTextureOptions, project_environment_3d, project_furniture_models,
    project_surface_textures,
};

fn camera(lens: PhotoLens) -> PhotoCamera {
    PhotoCamera {
        camera_to_world: Mat4::IDENTITY,
        horizontal_field_of_view_radians: std::f32::consts::FRAC_PI_2,
        projection_offset: [0.0; 2],
        lens,
        focus_distance_cm: 250.0,
        lens_radius_cm: 1.0,
    }
}

fn options(width: u32, height: u32) -> PhotoRenderOptions {
    PhotoRenderOptions {
        width,
        height,
        samples_per_pixel: 1,
        shadow_samples: 1,
        ..PhotoRenderOptions::default()
    }
}

fn material(key: &str, color: Vec3) -> PhotoMaterial {
    PhotoMaterial {
        key: key.into(),
        diffuse_rgb: color,
        ambient_rgb: Vec3::ONE,
        specular_rgb: Vec3::ZERO,
        shininess: 1.0,
        opacity: 1.0,
        reflection: 0.0,
        refraction_index: None,
        absorption_rgb: Vec3::ZERO,
        texture_index: None,
        lighting_enabled: false,
    }
}

fn triangle(key: u64, depth: f32, material_index: usize) -> PhotoTriangle {
    PhotoTriangle {
        key,
        vertices: [
            vertex(Vec3::new(-depth, -depth, -depth), Vec3::Z),
            vertex(Vec3::new(depth, -depth, -depth), Vec3::Z),
            vertex(Vec3::new(0.0, depth, -depth), Vec3::Z),
        ],
        material_index,
        cull_face: PhotoCullFace::Back,
    }
}

fn vertex(position_world_cm: Vec3, normal_world: Vec3) -> PhotoVertex {
    PhotoVertex {
        position_world_cm,
        normal_world,
        texture_coordinate: Vec2::ZERO,
    }
}

fn center(image: &sh3d_photo::PhotoImage) -> [u8; 4] {
    let offset = ((image.height / 2 * image.width + image.width / 2) * 4) as usize;
    image.rgba[offset..offset + 4].try_into().unwrap()
}

fn pixel(image: &sh3d_photo::PhotoImage, x: u32, y: u32) -> [u8; 4] {
    let offset = ((y * image.width + x) * 4) as usize;
    image.rgba[offset..offset + 4].try_into().unwrap()
}

#[test]
fn bvh_occlusion_is_order_independent() {
    let far = triangle(10, 10.0, 0);
    let near = triangle(20, 5.0, 1);
    let mut scene = PhotoScene {
        triangles: vec![far, near],
        materials: vec![material("red", Vec3::X), material("green", Vec3::Y)],
        sky_color_rgb: Vec3::ZERO,
        ..PhotoScene::default()
    };
    let first = render(
        &scene,
        &camera(PhotoLens::Pinhole),
        &options(24, 24),
        None,
        |_| {},
    )
    .unwrap();
    scene.triangles = vec![near, far];
    let second = render(
        &scene,
        &camera(PhotoLens::Pinhole),
        &options(24, 24),
        None,
        |_| {},
    )
    .unwrap();
    assert_eq!(first.rgba, second.rgba);
    assert_eq!(center(&first), [0, 255, 0, 255]);
    assert_eq!(first.semantic_hash64(), 17_672_890_414_552_988_192);
    assert!(first.diagnostics.bvh_nodes > 0);
}

#[test]
fn alpha_transmission_and_mirror_reflection_are_recursive() {
    let mut transparent = material("half-red", Vec3::X);
    transparent.opacity = 0.5;
    let mut scene = PhotoScene {
        triangles: vec![triangle(1, 5.0, 0), triangle(2, 10.0, 1)],
        materials: vec![transparent, material("blue", Vec3::Z)],
        sky_color_rgb: Vec3::ZERO,
        ..PhotoScene::default()
    };
    let image = render(
        &scene,
        &camera(PhotoLens::Pinhole),
        &options(16, 16),
        None,
        |_| {},
    )
    .unwrap();
    assert_eq!(center(&image), [188, 0, 188, 255]);
    assert!(image.diagnostics.secondary_rays > 0);

    let mut mirror = material("mirror", Vec3::X);
    mirror.reflection = 1.0;
    scene.triangles = vec![triangle(1, 5.0, 0)];
    scene.materials = vec![mirror];
    scene.sky_color_rgb = Vec3::Z;
    let reflected = render(
        &scene,
        &camera(PhotoLens::Pinhole),
        &options(16, 16),
        None,
        |_| {},
    )
    .unwrap();
    assert_eq!(center(&reflected), [0, 0, 255, 255]);
}

#[test]
fn untextured_transparency_uses_sunflow_glass_eta_refraction() {
    let mut glass = material("glass", Vec3::ONE);
    glass.refraction_index = Some(1.55);
    let front = triangle(1, 5.0, 0);
    let mut back = triangle(2, 6.0, 0);
    back.vertices.swap(1, 2);
    for vertex in &mut back.vertices {
        vertex.normal_world = Vec3::NEG_Z;
    }
    back.cull_face = PhotoCullFace::None;
    let scene = PhotoScene {
        triangles: vec![front, back, triangle(3, 10.0, 1)],
        materials: vec![glass, material("green", Vec3::Y)],
        sky_color_rgb: Vec3::X,
        ..PhotoScene::default()
    };
    let image = render(
        &scene,
        &camera(PhotoLens::Pinhole),
        &options(16, 16),
        None,
        |_| {},
    )
    .unwrap();
    let color = pixel(&image, 7, 8);
    assert!(color[1] > 220 && color[0] < 100, "{color:?}");
    assert!(image.diagnostics.secondary_rays >= 4);
}

#[test]
fn opaque_authored_back_faces_remain_face_forward_shaded_with_mirroring() {
    struct PanelResolver;
    impl ModelContentResolver for PanelResolver {
        fn resolve_model(&self, _: &str) -> Result<ResolvedModelContent, String> {
            Ok(ResolvedModelContent::new(
                "panel.obj",
                b"v -1 -1 0\nv 1 -1 0\nv 1 1 0\nv -1 1 0\nvn 0 0 1\nf 1//1 2//1 3//1\nf 1//1 3//1 4//1\n".to_vec(),
                Default::default(), 101,
            ))
        }
    }
    for mirrored in [false, true] {
        for back_face in [false, true] {
            let mut home = sh3d_core::Home::default();
            let mut piece = sh3d_core::HomePieceOfFurniture::new("panel", "Panel", 80., 1., 80.);
            piece.model = Some(sh3d_core::ContentProperty("panel.obj".into()));
            piece.model_mirrored = mirrored;
            piece.model_flags = Some(i32::from(back_face));
            home.furniture.push(piece);
            let models = project_furniture_models(&home, &PanelResolver, &FurnitureModelOptions::default());
            let mut scene = PhotoScene::from_projections(
                &SceneGraph::from_home(&home), &models, &SceneSurfaceTextures::default(),
                &sh3d_scene::SceneEnvironment3d::default(),
            );
            let normal = if back_face { Vec3::NEG_Z } else { Vec3::Z };
            let center_point = scene.triangles.iter().flat_map(|triangle| triangle.vertices)
                .map(|vertex| vertex.position_world_cm).sum::<Vec3>() / 6.;
            scene.ambient_rgb = Vec3::ZERO;
            scene.sky_color_rgb = Vec3::ZERO;
            scene.lights = vec![PhotoLight::Directional { color_rgb: Vec3::ONE, direction_to_light_world: normal }];
            for material in &mut scene.materials {
                material.specular_rgb = Vec3::ZERO;
                material.reflection = 0.;
                material.refraction_index = None;
            }
            for side in [1., -1.] {
                let mut selected_camera = camera(PhotoLens::Pinhole);
                selected_camera.camera_to_world = glam::camera::rh::view::look_at_mat4(
                    center_point + normal * (100. * side), center_point, Vec3::Y,
                ).inverse();
                let image = render(&scene, &selected_camera, &options(16, 16), None, |_| {}).unwrap();
                if side > 0. {
                    assert!(center(&image)[..3].iter().map(|channel| u32::from(*channel)).sum::<u32>() > 150,
                        "photo face-forward shading remains lit: mirrored={mirrored}, back={back_face}");
                } else {
                    assert_eq!(center(&image), [0, 0, 0, 255], "photo still culls the opposite side");
                }
            }
        }
    }
}

#[test]
fn diffuse_texture_and_java_shininess_feed_offline_shading() {
    let mut textured = material("texture", Vec3::ONE);
    textured.texture_index = Some(0);
    let scene = PhotoScene {
        triangles: vec![triangle(1, 5.0, 0)],
        materials: vec![textured],
        textures: vec![PhotoTexture {
            key: "half-red".into(),
            width: 1,
            height: 1,
            rgba: vec![128, 0, 0, 255],
        }],
        sky_color_rgb: Vec3::ZERO,
        ..PhotoScene::default()
    };
    let image = render(
        &scene,
        &camera(PhotoLens::Pinhole),
        &options(15, 15),
        None,
        |_| {},
    )
    .unwrap();
    assert_eq!(center(&image), [128, 0, 0, 255]);

    let mut shiny = material("shiny", Vec3::ZERO);
    shiny.lighting_enabled = true;
    shiny.ambient_rgb = Vec3::ZERO;
    shiny.specular_rgb = Vec3::ONE;
    shiny.shininess = 128.0;
    let specular_scene = PhotoScene {
        triangles: vec![triangle(1, 5.0, 0)],
        materials: vec![shiny],
        lights: vec![PhotoLight::Directional {
            color_rgb: Vec3::ONE,
            direction_to_light_world: Vec3::Z,
        }],
        sky_color_rgb: Vec3::ZERO,
        ..PhotoScene::default()
    };
    let specular = render(
        &specular_scene,
        &camera(PhotoLens::Pinhole),
        &options(16, 16),
        None,
        |_| {},
    )
    .unwrap();
    assert_eq!(pixel(&specular, 7, 8), [255, 255, 255, 255]);
}

#[test]
fn directional_hard_shadow_uses_visibility_rays() {
    let mut receiver_material = material("receiver", Vec3::ONE);
    receiver_material.ambient_rgb = Vec3::ZERO;
    receiver_material.lighting_enabled = true;
    let receiver = PhotoTriangle {
        vertices: triangle(1, 5.0, 0).vertices.map(|vertex| PhotoVertex {
            normal_world: Vec3::X,
            ..vertex
        }),
        ..triangle(1, 5.0, 0)
    };
    let mut scene = PhotoScene {
        triangles: vec![receiver],
        materials: vec![receiver_material, material("blocker", Vec3::ZERO)],
        lights: vec![PhotoLight::Directional {
            color_rgb: Vec3::ONE,
            direction_to_light_world: Vec3::X,
        }],
        sky_color_rgb: Vec3::ZERO,
        ..PhotoScene::default()
    };
    let lit = render(
        &scene,
        &camera(PhotoLens::Pinhole),
        &options(16, 16),
        None,
        |_| {},
    )
    .unwrap();
    assert_eq!(pixel(&lit, 6, 8), [255, 255, 255, 255]);

    scene.triangles.extend(vertical_blocker(2, 1));
    let shadowed = render(
        &scene,
        &camera(PhotoLens::Pinhole),
        &options(16, 16),
        None,
        |_| {},
    )
    .unwrap();
    assert_eq!(pixel(&shadowed, 6, 8), [0, 0, 0, 255]);
    assert!(shadowed.diagnostics.shadow_rays > 0);
}

#[test]
fn quality_lenses_limits_cancellation_and_progress_are_bounded() {
    let high = PhotoRenderOptions::for_quality(PhotoQuality::High);
    assert_eq!(high.samples_per_pixel, 16);
    assert_eq!(high.shadow_samples, 4);
    assert_eq!(high.max_reflection_depth, 4);
    assert_eq!(high.max_transmission_depth, 16);

    let scene = PhotoScene {
        sky_color_rgb: Vec3::new(0.25, 0.5, 1.0),
        ..PhotoScene::default()
    };
    for lens in [
        PhotoLens::Pinhole,
        PhotoLens::ThinLens,
        PhotoLens::Fisheye,
        PhotoLens::Spherical,
    ] {
        let image = render(&scene, &camera(lens), &options(8, 6), None, |_| {}).unwrap();
        assert_eq!((image.width, image.height), (8, 6));
    }

    let mut rows = Vec::new();
    render(
        &scene,
        &camera(PhotoLens::Pinhole),
        &options(8, 6),
        None,
        |progress| {
            rows.push(progress.completed_rows);
        },
    )
    .unwrap();
    assert_eq!(rows, [1, 2, 3, 4, 5, 6]);

    let cancellation = CancellationToken::default();
    cancellation.cancel();
    assert_eq!(
        render(
            &scene,
            &camera(PhotoLens::Pinhole),
            &options(8, 6),
            Some(&cancellation),
            |_| {}
        ),
        Err(PhotoError::Cancelled)
    );

    let mut constrained = options(8, 6);
    constrained.max_total_samples = 47;
    assert_eq!(
        render(
            &scene,
            &camera(PhotoLens::Pinhole),
            &constrained,
            None,
            |_| {}
        ),
        Err(PhotoError::Limit("total samples"))
    );
}

#[test]
fn r9047_sunflow_source_constants_are_kept_as_the_oracle() {
    let repository = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let renderer = fs::read_to_string(repository.join(
        "sweethome3d-code-r9047-trunk/SweetHome3D/src/com/eteks/sweethome3d/j3d/PhotoRenderer.java",
    ))
    .unwrap();
    let properties = fs::read_to_string(repository.join(
        "sweethome3d-code-r9047-trunk/SweetHome3D/src/com/eteks/sweethome3d/j3d/PhotoRenderer.properties",
    ))
    .unwrap();
    for source_fragment in [
        "shininess / 512f",
        "depths.reflection\", 4",
        "depths.refraction\", 16",
        "this.sunflow.camera(CAMERA_NAME, \"fisheye\")",
        "this.sunflow.camera(CAMERA_NAME, \"spherical\")",
        "this.sunflow.camera(CAMERA_NAME, \"thinlens\")",
        "this.sunflow.parameter(\"samples\", 4)",
        "this.sunflow.parameter(\"eta\", 1.55f)",
        "this.sunflow.shader(appearanceName, \"glass\")",
    ] {
        assert!(renderer.contains(source_fragment), "{source_fragment}");
    }
    assert!(properties.contains("lowQuality.antiAliasing.max=0"));
    assert!(properties.contains("highQuality.antiAliasing.max=2"));
    assert!(properties.contains("highQuality.filter=blackman-harris"));
}

#[test]
fn semantic_projection_uses_scene_materials_lights_and_environment() {
    let home = sh3d_core::Home::default();
    let graph = SceneGraph::from_home(&home);
    let environment = project_environment_3d(
        &home,
        &graph,
        &MissingResolver,
        &Environment3dOptions::default(),
    );
    let scene = PhotoScene::from_projections(
        &graph,
        &SceneFurnitureModels::default(),
        &SceneSurfaceTextures::default(),
        &environment,
    );
    assert_eq!(scene.lights.len(), 4);
    assert_eq!(scene.ambient_rgb, Vec3::splat(0.2));
    assert_eq!(scene.triangles.len(), 10);
    assert_eq!(scene.semantic_hash64(), 17_411_963_879_927_694_527);
}

#[test]
fn immutable_real_home_projects_and_renders_read_only() {
    let path = Path::new(r"C:\Users\naved\OneDrive\Documents\our-new-home-v2.sh3d");
    if !path.exists() {
        return;
    }
    let before = fs::metadata(path).unwrap().len();
    let loaded = read_home(fs::File::open(path).unwrap()).unwrap();
    let graph = SceneGraph::from_home(&loaded.home);
    let resolver = Sh3dArchiveModelResolver::new(path);
    let furniture =
        project_furniture_models(&loaded.home, &resolver, &FurnitureModelOptions::default());
    let surfaces = project_surface_textures(
        &loaded.home,
        &graph,
        &resolver,
        &SurfaceTextureOptions::default(),
    );
    let environment = project_environment_3d(
        &loaded.home,
        &graph,
        &resolver,
        &Environment3dOptions::default(),
    );
    let scene = PhotoScene::from_projections(&graph, &furniture, &surfaces, &environment);
    assert!(scene.triangles.len() > 10_000);
    // The fixture is a user-edited home, so pin repeatability rather than
    // absolute hashes that change whenever the home is saved again.
    let repeated_scene = PhotoScene::from_projections(&graph, &furniture, &surfaces, &environment);
    assert_eq!(scene.semantic_hash64(), repeated_scene.semantic_hash64());
    let render_once = || {
        render(
            &scene,
            &PhotoCamera::from_scene(&graph),
            &options(32, 24),
            None,
            |_| {},
        )
        .unwrap()
    };
    let image = render_once();
    assert_eq!(image.semantic_hash64(), render_once().semantic_hash64());
    assert!(image.diagnostics.hits > 0);
    assert_eq!(fs::metadata(path).unwrap().len(), before);
}

fn vertical_blocker(first_key: u64, material_index: usize) -> [PhotoTriangle; 2] {
    let vertices = [
        vertex(Vec3::new(0.5, -10.0, -10.0), Vec3::NEG_X),
        vertex(Vec3::new(0.5, 10.0, -10.0), Vec3::NEG_X),
        vertex(Vec3::new(0.5, 10.0, 0.0), Vec3::NEG_X),
        vertex(Vec3::new(0.5, -10.0, 0.0), Vec3::NEG_X),
    ];
    [
        PhotoTriangle {
            key: first_key,
            vertices: [vertices[0], vertices[1], vertices[2]],
            material_index,
            cull_face: PhotoCullFace::None,
        },
        PhotoTriangle {
            key: first_key + 1,
            vertices: [vertices[0], vertices[2], vertices[3]],
            material_index,
            cull_face: PhotoCullFace::None,
        },
    ]
}

struct MissingResolver;

impl ModelContentResolver for MissingResolver {
    fn resolve_model(&self, locator: &str) -> Result<ResolvedModelContent, String> {
        Err(format!("missing {locator}"))
    }
}
