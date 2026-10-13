//! Opt-in reproduction of raised-wall edits followed by the UI staging upload.
//! Uses a read-only portable Home copy and the same device for both renderers.
use super::*;
use sh3d_core::finishes::{self, Surface, SurfaceTarget};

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
#[ignore = "requires SH3D_WALL_MATERIAL_CHECK_HOME and a graphics adapter"]
fn raised_wall_edits_keep_the_shared_ui_queue_writable() {
    let path = std::path::PathBuf::from(
        std::env::var_os("SH3D_WALL_MATERIAL_CHECK_HOME").expect("portable reproduction Home"),
    );
    let mut home = sh3d_io::read_home(std::fs::File::open(&path).unwrap())
        .unwrap()
        .home;
    let (mut finish, maps) = finishes::read(&home.walls[0], Surface::WallLeft)
        .expect("reproduction must contain the actual raised finish");
    assert!(finish.mesh_depth_cm > 0. && maps.contains_key("height"));
    let targets: Vec<_> = home
        .walls
        .iter()
        .flat_map(|wall| {
            [Surface::WallLeft, Surface::WallRight].map(|surface| SurfaceTarget {
                id: wall.id.clone(),
                surface,
            })
        })
        .collect();
    let resolver = sh3d_scene::Sh3dArchiveModelResolver::new(&path);
    let models = Arc::new(sh3d_scene::project_furniture_models(
        &home,
        &resolver,
        &Default::default(),
    ));
    let placements = Arc::new(
        models
            .instances
            .iter()
            .map(|instance| (instance.source_id.clone(), instance.placement))
            .collect(),
    );
    let instance = wgpu::Instance::default();
    let adapter =
        block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())).unwrap();
    let (device, queue) = block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        required_limits: wgpu::Limits {
            max_buffer_size: adapter.limits().max_buffer_size,
            max_texture_dimension_2d: 8192,
            ..Default::default()
        },
        ..Default::default()
    }))
    .unwrap();
    let lost = Arc::new(Mutex::new(Vec::new()));
    let lost_callback = Arc::clone(&lost);
    device.set_device_lost_callback(move |reason, message| {
        lost_callback
            .lock()
            .unwrap()
            .push(format!("{reason:?}: {message}"));
    });
    let mut renderer = GpuRenderer::new_with_sample_count(&device, OFFSCREEN_FORMAT, 4);
    let mut ui_renderer = egui_wgpu::Renderer::new(&device, OFFSCREEN_FORMAT, Default::default());
    let mut mesh = egui::epaint::Mesh::default();
    mesh.vertices = vec![
        egui::epaint::Vertex {
            pos: egui::pos2(1., 1.),
            uv: egui::pos2(0., 0.),
            color: egui::Color32::WHITE,
        };
        30_085
    ];
    mesh.indices = (0..90_255).map(|index| index % 30_085).collect();
    let paint = [egui::ClippedPrimitive {
        clip_rect: egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1564., 806.)),
        primitive: egui::epaint::Primitive::Mesh(mesh),
    }];
    let screen = ScreenDescriptor {
        size_in_pixels: [1564, 806],
        pixels_per_point: 1.,
    };
    let repeats = std::env::var("SH3D_WALL_MATERIAL_CHECK_REPEATS")
        .ok()
        .and_then(|n| n.parse::<usize>().ok())
        .unwrap_or(8);
    for step in 0..repeats {
        finish.mesh_depth_cm = [0.1, 2., 10., 0.][step % 4];
        finishes::apply(&mut home, &targets, &finish, &maps).unwrap();
        let graph = Arc::new(SceneGraph::from_home(&home));
        let surfaces =
            sh3d_scene::project_surface_textures(&home, &graph, &resolver, &Default::default());
        assert!(surfaces.issues.is_empty(), "{:?}", surfaces.issues);
        let scene = Arc::new(RasterScene::from_scene_with_surface_textures(
            &graph, &models, &surfaces,
        ));
        let state = Arc::new(FurnitureSceneState::project(
            &home, &graph, &models, None, false,
        ));
        let frame = Gpu3dFrame {
            wall_view: Default::default(),
            furniture_models: Arc::clone(&models),
            base_furniture_models: Arc::clone(&models),
            base_furniture_placements: Arc::clone(&placements),
            furniture_state: state,
            scene_key: [step as u64 + 1; 7],
            scene,
            graph,
            camera: RasterCamera::new(
                glam::camera::rh::view::look_at_mat4(
                    Vec3::new(2500., 2500., 2500.),
                    Vec3::new(500., 130., 500.),
                    Vec3::Y,
                ),
                0.9,
            ),
            drawing_mode: SceneDrawingMode::Fill,
            clear_color: Vec4::ONE,
            activity: "raised wall reproduction",
        };
        let mut encoder = device.create_command_encoder(&Default::default());
        // eframe uploads its UI first, then prepares the 3D callback on this queue.
        let buffers = ui_renderer.update_buffers(&device, &queue, &mut encoder, &paint, &screen);
        renderer
            .prepare(
                &device,
                &queue,
                &mut encoder,
                &frame,
                screen.size_in_pixels,
                true,
            )
            .unwrap();
        queue.submit(buffers.into_iter().chain(Some(encoder.finish())));
        device.poll(wgpu::PollType::Poll).unwrap();
        assert!(
            lost.lock().unwrap().is_empty(),
            "{:?}",
            *lost.lock().unwrap()
        );
        eprintln!(
            "WALL_MATERIAL_CHECK step={step} depth_cm={} faces={} triangles={} UI_indices=90255",
            finish.mesh_depth_cm,
            targets.len(),
            frame.scene.triangles.len()
        );
    }
    device
        .poll(wgpu::PollType::Wait {
            submission_index: None,
            timeout: None,
        })
        .unwrap();
    // Catch a delayed loss on the exact staging operation that panicked in the app.
    let mut encoder = device.create_command_encoder(&Default::default());
    let buffers = ui_renderer.update_buffers(&device, &queue, &mut encoder, &paint, &screen);
    queue.submit(buffers.into_iter().chain(Some(encoder.finish())));
    device
        .poll(wgpu::PollType::Wait {
            submission_index: None,
            timeout: None,
        })
        .unwrap();
    assert!(
        lost.lock().unwrap().is_empty(),
        "{:?}",
        *lost.lock().unwrap()
    );
}
