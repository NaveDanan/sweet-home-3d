//! Opt-in check using the user's generated library through the real GPU renderer.
use super::*;
use std::io::{Read, Write};

fn block_on<F: std::future::Future>(future: F) -> F::Output {
    struct WakeThread(std::thread::Thread);
    impl std::task::Wake for WakeThread {
        fn wake(self: Arc<Self>) {
            self.0.unpark();
        }
    }
    let waker = std::task::Waker::from(Arc::new(WakeThread(std::thread::current())));
    let mut context = std::task::Context::from_waker(&waker);
    let mut future = std::pin::pin!(future);
    loop {
        match future.as_mut().poll(&mut context) {
            std::task::Poll::Ready(value) => return value,
            std::task::Poll::Pending => std::thread::park(),
        }
    }
}

#[test]
#[ignore = "requires a local SH3F and graphics adapter"]
fn imported_furniture_keeps_gpu_rendering_and_texture_detail() {
    let paths = std::env::var_os("SH3D_CHECK_LIBRARIES")
        .map(|paths| std::env::split_paths(&paths).collect::<Vec<_>>())
        .unwrap_or_else(|| {
            vec![std::path::PathBuf::from(
                std::env::var_os("SH3D_CHECK_LIBRARY").expect("SH3D_CHECK_LIBRARY"),
            )]
        });
    let output =
        std::path::PathBuf::from(std::env::var_os("SH3D_CHECK_OUTPUT").expect("SH3D_CHECK_OUTPUT"));
    std::fs::create_dir_all(&output).unwrap();
    struct Resolver(BTreeMap<String, sh3d_scene::ResolvedModelContent>);
    impl sh3d_scene::ModelContentResolver for Resolver {
        fn resolve_model(&self, name: &str) -> Result<sh3d_scene::ResolvedModelContent, String> {
            self.0
                .get(name)
                .cloned()
                .ok_or_else(|| format!("missing model {name}"))
        }
    }
    let mut resolver = Resolver(BTreeMap::new());
    let mut home = sh3d_core::Home::default();
    for (index, path) in paths.iter().enumerate() {
        let catalog =
            sh3d_catalog::load_furniture_library(&path, &sh3d_catalog::CatalogLocale::en_us())
                .unwrap();
        let item = &catalog.items[0];
        let mut archive = zip::ZipArchive::new(std::fs::File::open(path).unwrap()).unwrap();
        let mut resources = sh3d_import::ResourceMap::default();
        let mut obj = Vec::new();
        for i in 0..archive.len() {
            let mut entry = archive.by_index(i).unwrap();
            if let Some(name) = entry.name().strip_prefix("furniture/").map(str::to_owned) {
                let mut bytes = Vec::new();
                entry.read_to_end(&mut bytes).unwrap();
                if name == "model.obj" {
                    obj = bytes.clone();
                }
                resources.insert(name, bytes).unwrap();
            }
        }
        let key = format!("cabinet-{index}");
        resolver.0.insert(
            key.clone(),
            sh3d_scene::ResolvedModelContent::new("model.obj", obj, resources, 0),
        );
        let mut piece = sh3d_core::HomePieceOfFurniture::new(
            key.clone(),
            item.name.clone(),
            item.width,
            item.depth,
            item.height,
        );
        piece.model = Some(sh3d_core::ContentProperty(key));
        piece.x = (index as f32 - (paths.len() - 1) as f32 * 0.5) * 115.;
        home.furniture.push(piece);
    }
    let models = Arc::new(sh3d_scene::project_furniture_models(
        &home,
        &resolver,
        &Default::default(),
    ));
    assert!(models.issues.is_empty() && models.texture_issues.is_empty());
    let graph = Arc::new(SceneGraph::from_home(&home));
    let scene = Arc::new(RasterScene::from_scene(&graph, &models));
    let placements = Arc::new(
        models
            .instances
            .iter()
            .map(|i| (i.source_id.clone(), i.placement))
            .collect(),
    );
    let state = Arc::new(FurnitureSceneState::project(
        &home, &graph, &models, None, false,
    ));
    let center = Vec3::new(0., home.furniture[0].height * 0.5, 0.);
    let distance = if paths.len() > 1 { 700. } else { 520. };
    let size = if paths.len() > 1 {
        [1200, 1000]
    } else {
        [640, 800]
    };
    let mut frame = Gpu3dFrame {
        wall_view: Default::default(),
        furniture_models: Arc::clone(&models),
        base_furniture_models: models,
        base_furniture_placements: placements,
        furniture_state: state,
        scene,
        graph,
        scene_key: [1; 7],
        camera: RasterCamera::new(
            glam::camera::rh::view::look_at_mat4(center + Vec3::Z * 520., center, Vec3::Y),
            0.62,
        ),
        drawing_mode: SceneDrawingMode::Fill,
        clear_color: Vec4::ONE,
        activity: "furniture import check",
    };
    let instance = wgpu::Instance::default();
    let adapter =
        block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())).unwrap();
    let (device, queue) =
        block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())).unwrap();
    let mut renderer = GpuRenderer::new_with_sample_count(&device, OFFSCREEN_FORMAT, 1);
    for (label, yaw) in [("front", 0_f32), ("quarter", 0.7)] {
        let eye = center + Vec3::new(yaw.sin() * distance, 0., yaw.cos() * distance);
        frame.camera.world_to_view = glam::camera::rh::view::look_at_mat4(eye, center, Vec3::Y);
        let pixels = renderer
            .render_rgba(&device, &queue, &frame, size)
            .expect("generated furniture must remain on the GPU");
        image::save_buffer(
            output.join(format!("{label}-gpu.png")),
            &pixels,
            size[0],
            size[1],
            image::ColorType::Rgba8,
        )
        .unwrap();
    }
    let extent = renderer.geometry.as_ref().unwrap()._atlas_texture.size();
    println!(
        "GPU rendered {} cabinets / {} triangles, atlas {:?}, {} pages, {:.2} MiB",
        paths.len(),
        frame.scene.triangles.len(),
        renderer.geometry.as_ref().unwrap().atlas_size,
        renderer
            .geometry
            .as_ref()
            .unwrap()
            ._atlas_texture
            .depth_or_array_layers(),
        f64::from(extent.width)
            * f64::from(extent.height)
            * f64::from(extent.depth_or_array_layers)
            * 4.
            / 1048576.
    );
    // A self-contained reproduction the desktop app can open without the test resolver.
    home.active_camera = sh3d_core::CameraKind::Observer;
    home.observer_camera.x = 0.;
    home.observer_camera.y = 1000.;
    home.observer_camera.z = center.y;
    home.observer_camera.yaw = std::f32::consts::PI;
    home.observer_camera.pitch = 0.;
    home.observer_camera.field_of_view = 0.62;
    let mut archive =
        zip::ZipWriter::new(std::fs::File::create(output.join("cabinets-check.sh3d")).unwrap());
    let options = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);
    for (piece, (key, content)) in home.furniture.iter_mut().zip(&resolver.0) {
        piece.model = Some(sh3d_core::ContentProperty(format!("{key}/model.obj")));
        for name in content.resources.names() {
            archive
                .start_file(format!("{key}/{name}"), options)
                .unwrap();
            archive
                .write_all(content.resources.get(name).unwrap())
                .unwrap();
        }
    }
    archive.start_file("Home.xml", options).unwrap();
    archive
        .write_all(&sh3d_io::write_home_xml(&home).unwrap())
        .unwrap();
    archive.finish().unwrap();
}

#[test]
fn gpu_samples_each_texture_page_in_the_same_frame() {
    let instance = wgpu::Instance::default();
    let adapter =
        block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())).unwrap();
    let (device, queue) = block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        required_limits: wgpu::Limits {
            max_texture_dimension_2d: 64,
            ..Default::default()
        },
        ..Default::default()
    }))
    .unwrap();
    let mut scene = RasterScene::default();
    for (index, color) in [[220, 10, 10, 255], [10, 220, 10, 255]]
        .into_iter()
        .enumerate()
    {
        scene.textures.push(sh3d_render::RasterTexture {
            key: format!("page-{index}"),
            width: 32,
            height: 32,
            rgba: color.repeat(32 * 32),
        });
        let x = if index == 0 { -0.8 } else { 0.8 };
        scene.triangles.push(sh3d_render::RasterTriangle {
            key: index as u64,
            color: Vec4::ONE,
            cull_face: RasterCullFace::None,
            vertices: [
                Vec3::new(x - 0.6, -0.7, -3.),
                Vec3::new(x, 0.7, -3.),
                Vec3::new(x + 0.6, -0.7, -3.),
            ]
            .map(|position_world_cm| sh3d_render::RasterVertex {
                position_world_cm,
                normal_world: Vec3::Z,
            }),
        });
        scene
            .texture_bindings
            .push(sh3d_render::RasterTextureBinding {
                triangle_key: index as u64,
                texture_index: index,
                texture_coordinates: [glam::Vec2::splat(0.5); 3],
            });
    }
    let mut frame = Gpu3dFrame {
        wall_view: Default::default(),
        furniture_models: Arc::default(),
        base_furniture_models: Arc::default(),
        base_furniture_placements: Arc::default(),
        furniture_state: Arc::default(),
        scene: Arc::new(scene),
        graph: Arc::new(SceneGraph::from_home(&sh3d_core::Home::default())),
        scene_key: [1; 7],
        camera: RasterCamera::new(Mat4::IDENTITY, 1.),
        drawing_mode: SceneDrawingMode::Fill,
        clear_color: Vec4::ZERO,
        activity: "texture page regression",
    };
    let mut renderer = GpuRenderer::new_with_sample_count(&device, OFFSCREEN_FORMAT, 1);
    let pixels = renderer
        .render_rgba(&device, &queue, &frame, [64, 64])
        .unwrap();
    assert_eq!(
        renderer
            .geometry
            .as_ref()
            .unwrap()
            ._atlas_texture
            .depth_or_array_layers(),
        2
    );
    let red = (32 * 64 + 16) * 4;
    let green = (32 * 64 + 48) * 4;
    assert!(
        pixels[red] > 2 * pixels[red + 1] && pixels[red] > 40,
        "first page must be red"
    );
    assert!(
        pixels[green + 1] > 2 * pixels[green] && pixels[green + 1] > 40,
        "second page must be green"
    );
    // Selecting another material must still select its page after a geometry refresh.
    Arc::make_mut(&mut frame.scene).texture_bindings.swap(0, 1);
    Arc::make_mut(&mut frame.scene).texture_bindings[0].triangle_key = 0;
    Arc::make_mut(&mut frame.scene).texture_bindings[1].triangle_key = 1;
    frame.scene_key[0] += 1;
    let swapped = renderer
        .render_rgba(&device, &queue, &frame, [64, 64])
        .unwrap();
    assert!(
        swapped[red + 1] > 2 * swapped[red],
        "material update must select the second page"
    );
    assert!(
        swapped[green] > 2 * swapped[green + 1],
        "material update must select the first page"
    );
}
