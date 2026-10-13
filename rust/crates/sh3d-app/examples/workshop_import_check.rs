//! Compare generated furniture with its imported SH3F through the actual scene pipeline.
use glam::{Vec2, Vec3, Vec4};
use sh3d_core::{ContentProperty, Home, HomePieceOfFurniture};
use sh3d_import::ResourceMap;
use sh3d_render::{
    RasterCamera, RasterCullFace, RasterLighting, RasterOptions, RasterScene, RasterTexture,
    RasterTextureBinding, RasterTriangle, RasterVertex, rasterize,
};
use sh3d_scene::{
    FurnitureModelOptions, ModelContentResolver, ResolvedModelContent, SceneGraph,
    project_furniture_models,
};
use sh3d_workshop::{AssetDimensions, GltfLimits, decode_gltf};
use std::{
    io::{Read, Write},
    path::PathBuf,
};

struct Resolver(ResolvedModelContent);
impl ModelContentResolver for Resolver {
    fn resolve_model(&self, _: &str) -> Result<ResolvedModelContent, String> {
        Ok(self.0.clone())
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = std::env::args_os().collect();
    let path = PathBuf::from(args.get(1).ok_or("SH3F path required")?);
    let output = PathBuf::from(args.get(2).ok_or("output folder required")?);
    std::fs::create_dir_all(&output)?;
    let catalog =
        sh3d_catalog::load_furniture_library(&path, &sh3d_catalog::CatalogLocale::en_us())?;
    let item = &catalog.items[0];
    let mut zip = zip::ZipArchive::new(std::fs::File::open(&path)?)?;
    let mut resources = ResourceMap::default();
    let mut original = Vec::new();
    let mut obj = Vec::new();
    for i in 0..zip.len() {
        let mut file = zip.by_index(i)?;
        let name = file.name().to_owned();
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes)?;
        if name == "source/model.glb" {
            original = bytes;
        } else if let Some(relative) = name.strip_prefix("furniture/") {
            if relative == "model.obj" {
                obj = bytes.clone();
            }
            resources.insert(relative, bytes)?;
        }
    }
    let resolver = Resolver(ResolvedModelContent::new("model.obj", obj, resources, 0));
    let mut home = Home::default();
    let mut piece =
        HomePieceOfFurniture::new("cabinet", "Cabinet", item.width, item.depth, item.height);
    piece.model = Some(ContentProperty("model.obj".into()));
    home.furniture.push(piece);
    let models = project_furniture_models(&home, &resolver, &FurnitureModelOptions::default());
    println!(
        "issues={:?}, texture_issues={:?}",
        models.issues, models.texture_issues
    );
    let graph = SceneGraph::from_home(&home);
    let actual = RasterScene::from_scene(&graph, &models);
    let mut source = decode_gltf(&original, &GltfLimits::default())?.asset;
    source.simplify_to_triangle_budget(100_000);
    source = source.with_dimensions(AssetDimensions {
        width: item.width,
        depth: item.depth,
        height: item.height,
    });
    let mut expected = RasterScene::default();
    for t in &source.textures {
        let image = image::load_from_memory(&t.bytes)?.into_rgba8();
        expected.textures.push(RasterTexture {
            key: t.name.clone(),
            width: image.width(),
            height: image.height(),
            rgba: image.into_raw(),
        });
    }
    for mesh in &source.meshes {
        let mat = mesh.material.and_then(|m| source.materials.get(m));
        for face in mesh.indices.chunks_exact(3) {
            let key = expected.triangles.len() as u64;
            let indices = [face[0] as usize, face[1] as usize, face[2] as usize];
            expected.triangles.push(RasterTriangle {
                key,
                vertices: indices.map(|i| RasterVertex {
                    position_world_cm: mesh.positions[i] * item.height,
                    normal_world: mesh.normals[i],
                }),
                color: Vec4::from_array(mat.map_or([1.; 4], |m| m.base_color())),
                cull_face: RasterCullFace::Back,
            });
            if let Some(index) = mat.and_then(|m| m.diffuse_texture) {
                expected.texture_bindings.push(RasterTextureBinding {
                    triangle_key: key,
                    texture_index: index,
                    texture_coordinates: indices.map(|i| {
                        Vec2::new(
                            mesh.texture_coordinates[i].x,
                            1.0 - mesh.texture_coordinates[i].y,
                        )
                    }),
                });
            }
        }
    }
    println!(
        "source triangles={} textures={:?}; imported triangles={} textures={:?} bindings={}",
        expected.triangles.len(),
        expected
            .textures
            .iter()
            .map(|t| (t.width, t.height))
            .collect::<Vec<_>>(),
        actual.triangles.len(),
        actual
            .textures
            .iter()
            .map(|t| (t.width, t.height))
            .collect::<Vec<_>>(),
        actual.texture_bindings.len()
    );
    let mut worst_error = 0.0_f64;
    for (label, yaw) in [("front", 0_f32), ("quarter", 0.7)] {
        let center = Vec3::new(0., item.height * 0.5, 0.);
        let eye = center + Vec3::new(yaw.sin() * 520., 0., yaw.cos() * 520.);
        let camera = RasterCamera::new(
            glam::camera::rh::view::look_at_mat4(eye, center, Vec3::Y),
            0.62,
        );
        let options = RasterOptions {
            width: 640,
            height: 800,
            clear_color: Vec4::ONE,
            lighting: RasterLighting {
                ambient: 1.,
                diffuse: 0.,
                direction_to_light_world: Vec3::Y,
            },
            ..Default::default()
        };
        let a = rasterize(&expected, &camera, &options)?;
        let b = rasterize(&actual, &camera, &options)?;
        for (variant, two_sided, lit, downsample) in [
            ("lit", false, true, false),
            ("two-sided", true, true, false),
            ("preview-atlas", true, true, true),
        ] {
            let mut scene = actual.clone();
            if two_sided {
                for t in &mut scene.triangles {
                    t.cull_face = RasterCullFace::None;
                }
            }
            if downsample {
                for t in &mut scene.textures {
                    let im = image::RgbaImage::from_raw(t.width, t.height, t.rgba.clone()).unwrap();
                    let im = image::DynamicImage::ImageRgba8(im)
                        .thumbnail(256, 256)
                        .into_rgba8();
                    t.width = im.width();
                    t.height = im.height();
                    t.rgba = im.into_raw();
                }
            }
            let mut opts = options.clone();
            if lit {
                opts.lighting = RasterLighting {
                    ambient: 0.25,
                    diffuse: 0.75,
                    direction_to_light_world: (eye - center).normalize(),
                };
            }
            let rendered = rasterize(&scene, &camera, &opts)?;
            image::save_buffer(
                output.join(format!("{label}-{variant}.png")),
                &rendered.rgba,
                rendered.width,
                rendered.height,
                image::ColorType::Rgba8,
            )?;
        }
        image::save_buffer(
            output.join(format!("{label}-source.png")),
            &a.rgba,
            a.width,
            a.height,
            image::ColorType::Rgba8,
        )?;
        image::save_buffer(
            output.join(format!("{label}-imported.png")),
            &b.rgba,
            b.width,
            b.height,
            image::ColorType::Rgba8,
        )?;
        let mut sum = 0_u64;
        let mut count = 0_u64;
        for (a, b) in a.rgba.chunks_exact(4).zip(b.rgba.chunks_exact(4)) {
            if a[..3] != [255; 3] || b[..3] != [255; 3] {
                for i in 0..3 {
                    sum += a[i].abs_diff(b[i]) as u64;
                    count += 1;
                }
            }
        }
        let error = sum as f64 / count.max(1) as f64;
        println!(
            "{label}: mean visible RGB error={error:.3}; imported diagnostics={:?}",
            b.diagnostics
        );
        worst_error = worst_error.max(error);
    }
    let snapshot = sh3d_unreal::write_scene_snapshot(&output, 1, [0; 7], &actual, &graph)?;
    println!("Unreal snapshot: {}", snapshot.display());
    let exported = sh3d_unreal::read_scene_snapshot(&snapshot)?;
    use sh3d_unreal::live_ipc::{
        CameraSequence, CameraStateUpdate, CameraSunState, CompleteScenePublication,
        ImmutablePayload, LiveCameraKind, ModelGeneration, PayloadKind, write_immutable_snapshot,
    };
    let mut payloads = vec![ImmutablePayload {
        logical_name: exported.geometry_file.clone(),
        kind: PayloadKind::GeometryBin,
        format_version: 1,
        bytes: std::fs::read(output.join(&exported.geometry_file))?.into(),
    }];
    for name in exported
        .groups
        .iter()
        .flat_map(|g| &g.sections)
        .flat_map(|s| s.material.texture_files())
        .collect::<std::collections::BTreeSet<_>>()
    {
        payloads.push(ImmutablePayload {
            logical_name: name.clone(),
            kind: PayloadKind::TexturePng,
            format_version: 1,
            bytes: std::fs::read(output.join(name))?.into(),
        });
    }
    let publication =
        CompleteScenePublication::new(ModelGeneration(1), exported.clone(), payloads)?;
    let reference = write_immutable_snapshot(&output, &publication)?;
    println!("Replay manifest: {}", reference.manifest_name);
    let camera = CameraStateUpdate {
        camera_sequence: CameraSequence(1),
        camera_kind: LiveCameraKind::Observer,
        position_cm: [0., 1000., item.height * 0.5],
        forward: [0., -1., 0.],
        up: [0., 0., 1.],
        horizontal_field_of_view_degrees: 35.52,
        projection_offset: [0.0; 2],
        time_epoch_millis: 1_790_680_000_000,
        sun: Some(CameraSunState {
            direction: [0.4, 0.3, 0.8660254],
            color_linear: [1., 0.95, 0.85],
            daylight: true,
        }),
    };
    std::fs::write(
        output.join("camera.json"),
        serde_json::to_vec_pretty(&camera)?,
    )?;
    let mut diagnostic_home = home.clone();
    diagnostic_home.furniture[0].model = Some(ContentProperty("furniture/model.obj".into()));
    diagnostic_home.active_camera = sh3d_core::CameraKind::Observer;
    diagnostic_home.observer_camera.x = 0.;
    diagnostic_home.observer_camera.y = 1000.;
    diagnostic_home.observer_camera.z = item.height * 0.5;
    diagnostic_home.observer_camera.yaw = std::f32::consts::PI;
    diagnostic_home.observer_camera.pitch = 0.;
    diagnostic_home.observer_camera.field_of_view = 0.62;
    let mut home_zip =
        zip::ZipWriter::new(std::fs::File::create(output.join("cabinet-check.sh3d"))?);
    let zip_options = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);
    home_zip.start_file("Home.xml", zip_options)?;
    home_zip.write_all(&sh3d_io::write_home_xml(&diagnostic_home)?)?;
    for name in resolver.0.resources.names() {
        home_zip.start_file(format!("furniture/{name}"), zip_options)?;
        home_zip.write_all(resolver.0.resources.get(name).unwrap())?;
    }
    home_zip.finish()?;
    let geometry = std::fs::read(output.join(&exported.geometry_file))?;
    let f32_at = |i| f32::from_le_bytes(geometry[i..i + 4].try_into().unwrap());
    let u32_at = |i| u32::from_le_bytes(geometry[i..i + 4].try_into().unwrap());
    let mut replay = RasterScene::default();
    for section in exported.groups.iter().flat_map(|g| &g.sections) {
        let texture = if let Some(path) = &section.material.texture_file {
            let im = image::open(output.join(path))?.into_rgba8();
            let index = replay.textures.len();
            replay.textures.push(RasterTexture {
                key: path.clone(),
                width: im.width(),
                height: im.height(),
                rgba: im.into_raw(),
            });
            Some(index)
        } else {
            None
        };
        for face in 0..section.index_count as usize / 3 {
            let offsets = [0, 1, 2].map(|corner| {
                section.vertex_byte_offset as usize
                    + 32 * u32_at(section.index_byte_offset as usize + (face * 3 + corner) * 4)
                        as usize
            });
            let key = replay.triangles.len() as u64;
            replay.triangles.push(RasterTriangle {
                key,
                color: Vec4::from_array(section.material.base_color_linear),
                cull_face: if section.material.two_sided {
                    RasterCullFace::None
                } else {
                    RasterCullFace::Back
                },
                vertices: offsets.map(|i| RasterVertex {
                    position_world_cm: Vec3::new(f32_at(i), f32_at(i + 8), f32_at(i + 4)),
                    normal_world: Vec3::new(f32_at(i + 12), f32_at(i + 20), f32_at(i + 16)),
                }),
            });
            if let Some(texture_index) = texture {
                replay.texture_bindings.push(RasterTextureBinding {
                    triangle_key: key,
                    texture_index,
                    texture_coordinates: offsets
                        .map(|i| Vec2::new(f32_at(i + 24), 1.0 - f32_at(i + 28))),
                });
            }
        }
    }
    let center = Vec3::new(0., item.height * 0.5, 0.);
    let camera = RasterCamera::new(
        glam::camera::rh::view::look_at_mat4(center + Vec3::Z * 520., center, Vec3::Y),
        0.62,
    );
    let opts = RasterOptions {
        width: 640,
        height: 800,
        clear_color: Vec4::ONE,
        lighting: RasterLighting {
            ambient: 0.25,
            diffuse: 0.75,
            direction_to_light_world: Vec3::Z,
        },
        ..Default::default()
    };
    let baseline = rasterize(&actual, &camera, &opts)?;
    let rendered = rasterize(&replay, &camera, &opts)?;
    image::save_buffer(
        output.join("unreal-uv-replay.png"),
        &rendered.rgba,
        rendered.width,
        rendered.height,
        image::ColorType::Rgba8,
    )?;
    let changed = baseline
        .rgba
        .chunks_exact(4)
        .zip(rendered.rgba.chunks_exact(4))
        .filter(|(a, b)| (0..3).any(|i| a[i].abs_diff(b[i]) > 8))
        .count();
    println!("Unreal texture replay: {changed} pixels changed >8/255");
    assert!(
        changed < 100,
        "Unreal mapped the atlas to different surfaces"
    );
    assert!(
        worst_error < 3.,
        "SH3F import changed visible texture/detail: {worst_error:.3}"
    );
    Ok(())
}
