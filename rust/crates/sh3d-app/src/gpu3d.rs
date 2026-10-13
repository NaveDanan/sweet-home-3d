use bytemuck::{Pod, Zeroable};
use eframe::egui;
use egui_wgpu::{Callback, CallbackTrait, ScreenDescriptor};
use glam::{Mat4, Vec3, Vec4};
use sh3d_photo::{CancellationToken, PhotoDiagnostics, PhotoImage, PhotoProgress};
use sh3d_render::{
    RasterCamera, RasterCullFace, RasterLightingRig, RasterMaterialBinding, RasterScene,
    RasterTexture,
};
use sh3d_scene::{FurnitureSceneState, SceneDrawingMode, SceneGraph, SceneLightScope};
use sh3d_video::{
    HomeEncodedVideo, HomeVideoExportOptions, VideoError, VideoPath, VideoProgress,
    export_mjpeg_video_with_frame_renderer,
};
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
    time::Instant,
};
use wgpu::util::DeviceExt;

const OFFSCREEN_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
const DEFAULT_MSAA_SAMPLES: u32 = 4;
const GPU_BENCHMARK_WINDOW: usize = 240;

#[cfg(test)]
mod furniture_check;

#[cfg(test)]
mod wall_material_check;

#[derive(Clone)]
pub(crate) struct Gpu3dViewport {
    shared: Arc<Mutex<Shared>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Gpu3dStatus {
    Unavailable,
    Initializing,
    Ready,
    Failed(String),
}

#[derive(Clone)]
pub(crate) struct Gpu3dFrame {
    pub wall_view: sh3d_render::wall_view::WallViewState,
    pub furniture_models: Arc<sh3d_scene::SceneFurnitureModels>,
    pub base_furniture_placements: Arc<BTreeMap<sh3d_core::ObjectId, Mat4>>,
    pub base_furniture_models: Arc<sh3d_scene::SceneFurnitureModels>,
    pub scene_key: [u64; 7],
    pub scene: Arc<RasterScene>,
    pub graph: Arc<SceneGraph>,
    pub furniture_state: Arc<FurnitureSceneState>,
    pub camera: RasterCamera,
    pub drawing_mode: SceneDrawingMode,
    pub clear_color: Vec4,
    pub activity: &'static str,
}

struct Shared {
    target_format: Option<wgpu::TextureFormat>,
    video_context: Option<GpuVideoContext>,
    renderer: Option<GpuRenderer>,
    status: Gpu3dStatus,
    benchmark_enabled: bool,
    benchmark: GpuBenchmark,
}

impl Default for Gpu3dViewport {
    fn default() -> Self {
        Self {
            shared: Arc::new(Mutex::new(Shared {
                target_format: None,
                video_context: None,
                renderer: None,
                status: Gpu3dStatus::Unavailable,
                benchmark_enabled: std::env::var_os("SH3D_GPU3D_BENCH").is_some(),
                benchmark: GpuBenchmark::default(),
            })),
        }
    }
}

impl Gpu3dViewport {
    pub(crate) fn configure(&self, render_state: Option<&egui_wgpu::RenderState>) {
        if std::env::var_os("SH3D_REPRO_BULK_WALL_FINISH").is_some()
            && let Some(state) = render_state
        {
            state.device.set_device_lost_callback(|reason, message| {
                eprintln!("[DEBUG-wall-bulk] device_lost reason={reason:?} message={message}");
            });
        }
        let mut shared = self
            .shared
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if std::env::var_os("SH3D_DISABLE_GPU_3D").is_some() {
            shared.target_format = None;
            shared.video_context = None;
            shared.renderer = None;
            shared.status = Gpu3dStatus::Unavailable;
            return;
        }
        shared.target_format = render_state.map(|state| state.target_format);
        shared.video_context = render_state.map(|state| GpuVideoContext {
            adapter: state.adapter.clone(),
            device: state.device.clone(),
            queue: state.queue.clone(),
        });
        shared.renderer = None;
        shared.benchmark_enabled = std::env::var_os("SH3D_GPU3D_BENCH").is_some();
        shared.status = if shared.target_format.is_some() {
            Gpu3dStatus::Initializing
        } else {
            Gpu3dStatus::Unavailable
        };
        if std::env::var_os("SH3D_FRAME_PROFILE").is_some()
            && let Some(render_state) = render_state
        {
            eprintln!(
                "SH3D_GPU3D_SURFACE present_mode={:?} maximum_frame_latency={:?}",
                render_state.surface_config.present_mode,
                render_state.surface_config.desired_maximum_frame_latency,
            );
        }
    }

    pub(crate) fn status(&self) -> Gpu3dStatus {
        self.shared
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .status
            .clone()
    }

    pub(crate) fn video_context(&self) -> Option<GpuVideoContext> {
        self.shared
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .video_context
            .clone()
    }

    pub(crate) fn release_renderer(&self) {
        let mut shared = self
            .shared
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        shared.renderer = None;
        if shared.target_format.is_some() {
            shared.status = Gpu3dStatus::Initializing;
        }
    }

    pub(crate) fn paint_callback(
        &self,
        rect: egui::Rect,
        pixels_per_point: f32,
        frame: Gpu3dFrame,
    ) -> egui::PaintCallback {
        self.callback(rect, pixels_per_point, frame, true)
    }

    fn callback(
        &self,
        rect: egui::Rect,
        pixels_per_point: f32,
        frame: Gpu3dFrame,
        paint: bool,
    ) -> egui::PaintCallback {
        let width = (rect.width() * pixels_per_point).round().max(1.0) as u32;
        let height = (rect.height() * pixels_per_point).round().max(1.0) as u32;
        Callback::new_paint_callback(
            rect,
            Gpu3dCallback {
                shared: Arc::clone(&self.shared),
                frame,
                target_size: [width, height],
                paint,
            },
        )
    }
}

#[derive(Clone)]
pub(crate) struct GpuVideoContext {
    adapter: wgpu::Adapter,
    device: wgpu::Device,
    queue: wgpu::Queue,
}

impl GpuVideoContext {
    pub(crate) fn adapter_name(&self) -> String {
        self.adapter.get_info().name
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn export_mjpeg_video(
        &self,
        scene: Arc<RasterScene>,
        graph: Arc<SceneGraph>,
        scene_key: [u64; 7],
        clear_color: Vec4,
        path: &VideoPath,
        options: &HomeVideoExportOptions,
        cancellation: Option<&CancellationToken>,
        progress: impl FnMut(VideoProgress),
    ) -> Result<HomeEncodedVideo, VideoError> {
        let width = options.video.photo.width;
        let height = options.video.photo.height;
        let sample_count = self.sample_count(options.quality.java_level(), width, height);
        let mut renderer =
            GpuRenderer::new_with_sample_count(&self.device, OFFSCREEN_FORMAT, sample_count);
        let drawing_mode = graph.environment.drawing_mode;
        let encoded = export_mjpeg_video_with_frame_renderer(
            path,
            &options.video,
            cancellation,
            progress,
            |frame, frame_progress| {
                frame_progress(PhotoProgress {
                    completed_rows: 0,
                    total_rows: height,
                    fraction: 0.0,
                });
                let rgba = renderer.render_rgba(
                    &self.device,
                    &self.queue,
                    &Gpu3dFrame {
                        wall_view: Default::default(),
                        furniture_models: Arc::default(),
                        base_furniture_placements: Arc::default(),
                        base_furniture_models: Arc::default(),
                        scene_key,
                        scene: Arc::clone(&scene),
                        graph: Arc::clone(&graph),
                        furniture_state: Arc::new(FurnitureSceneState::default()),
                        camera: RasterCamera::from_home_camera(&frame.0),
                        drawing_mode,
                        clear_color,
                        activity: "video-export",
                    },
                    [width, height],
                )?;
                frame_progress(PhotoProgress {
                    completed_rows: height,
                    total_rows: height,
                    fraction: 1.0,
                });
                Ok(PhotoImage {
                    width,
                    height,
                    rgba,
                    diagnostics: PhotoDiagnostics::default(),
                })
            },
        )?;
        Ok(HomeEncodedVideo {
            encoded,
            sun_sky_hashes: Vec::new(),
        })
    }

    fn sample_count(&self, quality: u32, width: u32, height: u32) -> u32 {
        let pixels = u64::from(width) * u64::from(height);
        let requested = match (quality, pixels) {
            (2 | 3, 0..=8_400_000) => 4,
            _ => 1,
        };
        let flags = self
            .adapter
            .get_texture_format_features(OFFSCREEN_FORMAT)
            .flags;
        // Without TEXTURE_ADAPTER_SPECIFIC_FORMAT_FEATURES WebGPU guarantees
        // only 1x and 4x for RGBA8, even if adapter diagnostics list 2x/8x.
        [requested, 4, 1]
            .into_iter()
            .filter(|count| *count <= requested)
            .find(|count| flags.sample_count_supported(*count))
            .unwrap_or(1)
    }
}

struct Gpu3dCallback {
    shared: Arc<Mutex<Shared>>,
    frame: Gpu3dFrame,
    target_size: [u32; 2],
    paint: bool,
}

#[derive(Default)]
struct GpuBenchmark {
    previous_prepare: Option<Instant>,
    activity: Option<&'static str>,
    intervals_ms: Vec<f64>,
    prepare_ms: Vec<f64>,
    rendered_frames: u64,
    cached_frames: u64,
}

impl GpuBenchmark {
    fn record(
        &mut self,
        activity: &'static str,
        prepare_started: Instant,
        rendered: bool,
        enabled: bool,
    ) {
        if !enabled {
            self.previous_prepare = None;
            self.activity = None;
            self.intervals_ms.clear();
            self.prepare_ms.clear();
            self.rendered_frames = 0;
            self.cached_frames = 0;
            return;
        }
        if self.activity.is_some_and(|previous| previous != activity) {
            self.flush();
        }
        self.activity = Some(activity);
        if let Some(previous) = self.previous_prepare {
            self.intervals_ms
                .push(prepare_started.duration_since(previous).as_secs_f64() * 1_000.0);
        }
        self.prepare_ms
            .push(prepare_started.elapsed().as_secs_f64() * 1_000.0);
        if rendered {
            self.rendered_frames += 1;
        } else {
            self.cached_frames += 1;
        }
        self.previous_prepare = Some(prepare_started);
        if self.intervals_ms.len() >= GPU_BENCHMARK_WINDOW {
            self.flush();
        }
    }

    fn flush(&mut self) {
        if let Some(activity) = self.activity
            && self.intervals_ms.len() >= 8
        {
            eprintln!(
                "SH3D_GPU3D_BENCH activity={activity} rendered={} cached={} intervals_{} prepare_{}",
                self.rendered_frames,
                self.cached_frames,
                distribution(&self.intervals_ms),
                distribution(&self.prepare_ms),
            );
        }
        self.intervals_ms.clear();
        self.prepare_ms.clear();
        self.previous_prepare = None;
        self.rendered_frames = 0;
        self.cached_frames = 0;
    }
}

fn distribution(values: &[f64]) -> String {
    let mut sorted = values.to_vec();
    sorted.sort_by(f64::total_cmp);
    let percentile = |fraction: f64| {
        sorted[((sorted.len() as f64 * fraction).floor() as usize).min(sorted.len() - 1)]
    };
    format!(
        "n={} mean_ms={:.3} p95_ms={:.3} p99_ms={:.3} max_ms={:.3}",
        sorted.len(),
        sorted.iter().sum::<f64>() / sorted.len() as f64,
        percentile(0.95),
        percentile(0.99),
        sorted[sorted.len() - 1],
    )
}

impl CallbackTrait for Gpu3dCallback {
    fn prepare(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        _screen_descriptor: &ScreenDescriptor,
        encoder: &mut wgpu::CommandEncoder,
        _callback_resources: &mut egui_wgpu::CallbackResources,
    ) -> Vec<wgpu::CommandBuffer> {
        let prepare_started = Instant::now();
        let mut shared = self
            .shared
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(target_format) = shared.target_format else {
            return Vec::new();
        };
        if shared.renderer.is_none() {
            shared.renderer = Some(GpuRenderer::new(device, target_format));
        }
        let result = shared
            .renderer
            .as_mut()
            .expect("the GPU renderer was initialized")
            .prepare(
                device,
                queue,
                encoder,
                &self.frame,
                self.target_size,
                self.paint,
            );
        let rendered = match result {
            Ok(rendered) => {
                shared.status = Gpu3dStatus::Ready;
                rendered
            }
            Err(error) => {
                shared.renderer = None;
                shared.status = Gpu3dStatus::Failed(error);
                false
            }
        };
        let benchmark_enabled = shared.benchmark_enabled;
        shared.benchmark.record(
            self.frame.activity,
            prepare_started,
            rendered,
            benchmark_enabled,
        );
        Vec::new()
    }

    fn paint(
        &self,
        _info: egui::PaintCallbackInfo,
        render_pass: &mut wgpu::RenderPass<'static>,
        _callback_resources: &egui_wgpu::CallbackResources,
    ) {
        let shared = self
            .shared
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if self.paint
            && shared.status == Gpu3dStatus::Ready
            && let Some(renderer) = shared.renderer.as_ref()
        {
            renderer.paint(render_pass);
        }
    }
}

struct GpuRenderer {
    scene_layout: wgpu::BindGroupLayout,
    composite_layout: wgpu::BindGroupLayout,
    triangle_pipeline: wgpu::RenderPipeline,
    transparent_triangle_pipeline: wgpu::RenderPipeline,
    line_pipeline: wgpu::RenderPipeline,
    transparent_line_pipeline: wgpu::RenderPipeline,
    composite_pipeline: wgpu::RenderPipeline,
    camera_buffer: wgpu::Buffer,
    sampler: wgpu::Sampler,
    sample_count: u32,
    geometry: Option<GpuGeometry>,
    target: Option<RenderTarget>,
    last_render_key: Option<GpuRenderKey>,
}

struct GpuGeometry {
    view_objects: Vec<(String, u32)>,
    last_wall_view: Option<sh3d_render::wall_view::WallViewState>,
    scene: Arc<RasterScene>,
    furniture: Vec<GpuFurnitureRange>,
    lighting: RasterLightingRig,
    atlas_locations: Vec<AtlasLocation>,
    texture_alpha: Vec<bool>,
    key: [u64; 7],
    vertex_buffer: wgpu::Buffer,
    object_transform_buffer: wgpu::Buffer,
    background_index_buffer: wgpu::Buffer,
    background_index_count: u32,
    opaque_index_buffer: wgpu::Buffer,
    opaque_index_count: u32,
    transparent_index_buffer: wgpu::Buffer,
    transparent_triangles: Vec<TransparentTriangle>,
    transparent_triangle_order: Vec<usize>,
    transparent_triangle_depths: Vec<f32>,
    transparent_triangle_indices: Vec<u32>,
    line_vertex_buffer: wgpu::Buffer,
    opaque_line_index_buffer: wgpu::Buffer,
    opaque_line_index_count: u32,
    transparent_line_index_buffer: wgpu::Buffer,
    transparent_lines: Vec<TransparentLine>,
    transparent_line_order: Vec<usize>,
    transparent_line_depths: Vec<f32>,
    transparent_line_indices: Vec<u32>,
    last_transparency_view_bits: Option<[u32; 16]>,
    scene_bind_group: wgpu::BindGroup,
    atlas_size: [u32; 2],
    ambient_rgb: Vec3,
    directional_count: u32,
    point_count: u32,
    _atlas_texture: wgpu::Texture,
    _directional_buffer: wgpu::Buffer,
    _point_buffer: wgpu::Buffer,
}

struct GpuFurnitureRange {
    id: sh3d_core::ObjectId,
    object_index: u32,
    first_vertex: usize,
    vertices: Vec<GpuVertex>,
    base_placement: Mat4,
    placement: Mat4,
    instance: Option<sh3d_scene::SceneFurnitureModelInstance>,
    state_overridden: bool,
}

fn furniture_placement(frame: &Gpu3dFrame, id: &sh3d_core::ObjectId) -> Option<Mat4> {
    frame
        .furniture_models
        .instances
        .iter()
        .find(|instance| &instance.source_id == id)
        .map(|instance| instance.placement)
        .or_else(|| {
            frame
                .furniture_state
                .object(id)
                .map(|object| object.transform.matrix())
        })
}

fn furniture_ranges(frame: &Gpu3dFrame, vertices: &[GpuVertex]) -> Vec<GpuFurnitureRange> {
    let objects = frame
        .furniture_state
        .objects
        .iter()
        .map(|object| (sh3d_render::raster_group_id(&object.id), &object.id))
        .collect::<BTreeMap<_, _>>();
    frame
        .scene
        .triangle_groups
        .iter()
        .filter_map(|group| {
            let id = objects.get(&group.group)?;
            let placement = frame
                .base_furniture_placements
                .get(*id)
                .copied()
                .or_else(|| furniture_placement(frame, id))?;
            let first_vertex = (frame.scene.background_triangles.len() + group.first_triangle) * 3;
            Some(GpuFurnitureRange {
                id: (*id).clone(),
                object_index: 0,
                first_vertex,
                vertices: vertices[first_vertex..first_vertex + group.triangle_count * 3].to_vec(),
                base_placement: placement,
                placement,
                instance: frame
                    .base_furniture_models
                    .instances
                    .iter()
                    .find(|instance| &instance.source_id == *id)
                    .cloned(),
                state_overridden: false,
            })
        })
        .collect()
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct GpuObjectTransform {
    placement: [[f32; 4]; 4],
    normals: [[f32; 4]; 4],
    flags: [f32; 4],
}

impl GpuObjectTransform {
    fn new(delta: Mat4) -> Self {
        Self {
            placement: delta.to_cols_array_2d(),
            normals: delta.inverse().transpose().to_cols_array_2d(),
            flags: [f32::from(delta.determinant() < 0.0), 0.0, 0.0, 0.0],
        }
    }
}

fn same_furniture_appearance(
    before: &sh3d_scene::SceneFurnitureModelInstance,
    after: &sh3d_scene::SceneFurnitureModelInstance,
    size_dependent_uvs: bool,
) -> bool {
    before.normalization == after.normalization
        && before.cull_face == after.cull_face
        && before.back_face_shown == after.back_face_shown
        && before.color_override == after.color_override
        && before.shininess_override == after.shininess_override
        && before.material_overrides == after.material_overrides
        && (before.piece_size_cm == after.piece_size_cm || !size_dependent_uvs)
        && before.texture_override_mapping == after.texture_override_mapping
}

fn update_furniture_buffers(
    queue: &wgpu::Queue,
    geometry: &mut GpuGeometry,
    frame: &Gpu3dFrame,
) -> Result<(), String> {
    for range in &mut geometry.furniture {
        let Some(placement) = furniture_placement(frame, &range.id) else {
            continue;
        };
        let instance = frame
            .furniture_models
            .instances
            .iter()
            .find(|instance| instance.source_id == range.id);
        let appearance_changed =
            range
                .instance
                .as_ref()
                .zip(instance)
                .is_some_and(|(before, after)| {
                    !same_furniture_appearance(
                        before,
                        after,
                        frame
                            .furniture_models
                            .has_size_dependent_texture_coordinates(after),
                    )
                });
        if appearance_changed {
            let scene =
                RasterScene::furniture_instance_geometry(&frame.furniture_models, &range.id)
                    .ok_or("furniture State Update lost its model")?;
            let prepared = prepare_geometry_with_atlas(
                &scene,
                &geometry.lighting,
                wgpu::Limits::default(),
                AtlasImage {
                    width: geometry.atlas_size[0],
                    height: geometry.atlas_size[1],
                    layers: geometry._atlas_texture.depth_or_array_layers(),
                    rgba: Vec::new(),
                    locations: geometry.atlas_locations.clone(),
                },
                &geometry.texture_alpha,
                &geometry.scene.textures,
            )?;
            if prepared.vertices.len() != range.vertices.len() {
                return Err("furniture State Update unexpectedly changed topology".into());
            }
            range.vertices = prepared.vertices;
            for vertex in &mut range.vertices {
                vertex.object_index = range.object_index;
            }
            range.base_placement = placement;
            range.instance = instance.cloned();
            queue.write_buffer(
                &geometry.vertex_buffer,
                (range.first_vertex * std::mem::size_of::<GpuVertex>()) as u64,
                bytemuck::cast_slice(&range.vertices),
            );
        }
        if placement == range.placement && !appearance_changed {
            continue;
        }
        let delta = placement * range.base_placement.inverse();
        let mut transform = GpuObjectTransform::new(delta);
        transform.flags[1] = f32::from(frame.wall_view.hides(range.id.as_str()));
        queue.write_buffer(
            &geometry.object_transform_buffer,
            (range.object_index as usize * std::mem::size_of::<GpuObjectTransform>()) as u64,
            bytemuck::bytes_of(&transform),
        );
        // Transparent triangles must sort using the moved centers, even when
        // the camera stays still.
        for triangle in &mut geometry.transparent_triangles {
            let first = triangle.indices[0] as usize;
            if first >= range.first_vertex && first + 2 < range.first_vertex + range.vertices.len()
            {
                let first = first - range.first_vertex;
                let base_center = range.vertices[first..first + 3]
                    .iter()
                    .map(|vertex| Vec3::from_array(vertex.position))
                    .sum::<Vec3>()
                    / 3.0;
                triangle.center_world = delta.transform_point3(base_center);
            }
        }
        geometry.last_transparency_view_bits = None;
        range.placement = placement;
        range.state_overridden = true;
        if std::env::var_os("SH3D_FRAME_PROFILE").is_some() {
            eprintln!(
                "SH3D_GPU3D_STATE object={} transform_bytes={} vertex_bytes={}",
                range.id,
                std::mem::size_of::<GpuObjectTransform>(),
                if appearance_changed {
                    range.vertices.len() * std::mem::size_of::<GpuVertex>()
                } else {
                    0
                }
            );
        }
    }
    Ok(())
}

struct RenderTarget {
    size: [u32; 2],
    resolve_texture: wgpu::Texture,
    _msaa_texture: Option<wgpu::Texture>,
    _depth_texture: wgpu::Texture,
    color_view: wgpu::TextureView,
    resolve_view: wgpu::TextureView,
    depth_view: wgpu::TextureView,
    composite_bind_group: wgpu::BindGroup,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct GpuRenderKey {
    wall_view: u64,
    scene_key: [u64; 7],
    furniture_state: u64,
    target_size: [u32; 2],
    world_to_view: [u32; 16],
    camera: [u32; 5],
    drawing_mode: u8,
    clear_color: [u32; 4],
}

impl GpuRenderKey {
    fn new(frame: &Gpu3dFrame, target_size: [u32; 2], clear_color: Vec4) -> Self {
        Self {
            scene_key: frame.scene_key,
            wall_view: frame.wall_view.hash64(),
            furniture_state: frame.furniture_state.semantic_hash64(),
            target_size,
            world_to_view: frame.camera.world_to_view.to_cols_array().map(f32::to_bits),
            camera: [
                frame.camera.horizontal_field_of_view_radians.to_bits(),
                frame.camera.near_clip_cm.to_bits(),
                frame.camera.far_clip_cm.to_bits(),
                frame.camera.projection_offset[0].to_bits(),
                frame.camera.projection_offset[1].to_bits(),
            ],
            drawing_mode: match frame.drawing_mode {
                SceneDrawingMode::Fill => 0,
                SceneDrawingMode::Outline => 1,
                SceneDrawingMode::FillAndOutline => 2,
            },
            clear_color: clear_color.to_array().map(f32::to_bits),
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct GpuVertex {
    position: [f32; 3],
    normal: [f32; 3],
    texture_coordinate: [f32; 2],
    vertex_color: [f32; 4],
    base_color: [f32; 4],
    ambient_shininess: [f32; 4],
    specular_cull: [f32; 4],
    texture_rect: [f32; 4],
    barycentric: [f32; 3],
    flags: [f32; 4],
    object_index: u32,
    texture_layer: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct CameraUniform {
    world_to_view: [[f32; 4]; 4],
    camera_world: [f32; 4],
    ambient: [f32; 4],
    projection: [f32; 4],
    projection_offset: [f32; 4],
    atlas_size: [f32; 4],
    counts: [u32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct GpuDirectionalLight {
    color: [f32; 4],
    direction: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct GpuPointLight {
    color: [f32; 4],
    position: [f32; 4],
    attenuation: [f32; 4],
    scope_min: [f32; 4],
    scope_max: [f32; 4],
}

#[derive(Clone, Copy)]
struct TransparentTriangle {
    indices: [u32; 3],
    center_world: Vec3,
}

#[derive(Clone, Copy)]
struct TransparentLine {
    indices: [u32; 2],
    center_world: Vec3,
}

struct PreparedGeometry {
    vertices: Vec<GpuVertex>,
    background_indices: Vec<u32>,
    opaque_indices: Vec<u32>,
    transparent_triangles: Vec<TransparentTriangle>,
    line_vertices: Vec<GpuVertex>,
    opaque_line_indices: Vec<u32>,
    transparent_lines: Vec<TransparentLine>,
    atlas: AtlasImage,
    directional: Vec<GpuDirectionalLight>,
    points: Vec<GpuPointLight>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct AtlasLocation {
    origin_x: u32,
    origin_y: u32,
    width: u32,
    height: u32,
    layer: u32,
}

#[derive(Debug)]
struct AtlasImage {
    width: u32,
    height: u32,
    layers: u32,
    rgba: Vec<u8>,
    locations: Vec<AtlasLocation>,
}

impl GpuRenderer {
    fn new(device: &wgpu::Device, target_format: wgpu::TextureFormat) -> Self {
        Self::new_with_sample_count(device, target_format, requested_msaa_samples())
    }

    fn new_with_sample_count(
        device: &wgpu::Device,
        target_format: wgpu::TextureFormat,
        sample_count: u32,
    ) -> Self {
        let scene_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("sh3d GPU 3D scene layout"),
            entries: &[
                buffer_layout_entry(0, wgpu::ShaderStages::VERTEX_FRAGMENT, true),
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2Array,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                buffer_layout_entry(3, wgpu::ShaderStages::FRAGMENT, false),
                buffer_layout_entry(4, wgpu::ShaderStages::FRAGMENT, false),
                buffer_layout_entry(5, wgpu::ShaderStages::VERTEX, false),
            ],
        });
        let composite_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("sh3d GPU 3D composite layout"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("sh3d GPU 3D shader"),
            source: wgpu::ShaderSource::Wgsl(include_str!("gpu3d.wgsl").into()),
        });
        let scene_pipeline_layout =
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("sh3d GPU 3D pipeline layout"),
                bind_group_layouts: &[Some(&scene_layout)],
                immediate_size: 0,
            });
        let triangle_pipeline = create_scene_pipeline(
            device,
            &scene_pipeline_layout,
            &shader,
            wgpu::PrimitiveTopology::TriangleList,
            false,
            sample_count,
            "sh3d GPU 3D opaque triangles",
        );
        let transparent_triangle_pipeline = create_scene_pipeline(
            device,
            &scene_pipeline_layout,
            &shader,
            wgpu::PrimitiveTopology::TriangleList,
            true,
            sample_count,
            "sh3d GPU 3D transparent triangles",
        );
        let line_pipeline = create_scene_pipeline(
            device,
            &scene_pipeline_layout,
            &shader,
            wgpu::PrimitiveTopology::LineList,
            false,
            sample_count,
            "sh3d GPU 3D opaque lines",
        );
        let transparent_line_pipeline = create_scene_pipeline(
            device,
            &scene_pipeline_layout,
            &shader,
            wgpu::PrimitiveTopology::LineList,
            true,
            sample_count,
            "sh3d GPU 3D transparent lines",
        );
        let composite_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("sh3d GPU 3D composite shader"),
            source: wgpu::ShaderSource::Wgsl(
                r#"
struct VertexOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) texture_coordinate: vec2<f32>,
};
@group(0) @binding(0) var source_texture: texture_2d<f32>;
@group(0) @binding(1) var source_sampler: sampler;
@vertex
fn vs_main(@builtin(vertex_index) index: u32) -> VertexOutput {
    let positions = array<vec2<f32>, 3>(
        vec2<f32>(-1.0, -1.0),
        vec2<f32>(3.0, -1.0),
        vec2<f32>(-1.0, 3.0),
    );
    var output: VertexOutput;
    output.position = vec4<f32>(positions[index], 0.0, 1.0);
    output.texture_coordinate = vec2<f32>(
        (positions[index].x + 1.0) * 0.5,
        (1.0 - positions[index].y) * 0.5,
    );
    return output;
}
@fragment
fn fs_main(input: VertexOutput) -> @location(0) vec4<f32> {
    return textureSample(source_texture, source_sampler, input.texture_coordinate);
}
"#
                .into(),
            ),
        });
        let composite_pipeline_layout =
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("sh3d GPU 3D composite pipeline layout"),
                bind_group_layouts: &[Some(&composite_layout)],
                immediate_size: 0,
            });
        let composite_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("sh3d GPU 3D composite pipeline"),
            layout: Some(&composite_pipeline_layout),
            vertex: wgpu::VertexState {
                module: &composite_shader,
                entry_point: Some("vs_main"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                buffers: &[],
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                ..Default::default()
            },
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &composite_shader,
                entry_point: Some("fs_main"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: target_format,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        let camera_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("sh3d GPU 3D camera buffer"),
            size: std::mem::size_of::<CameraUniform>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("sh3d GPU 3D bilinear sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Nearest,
            ..Default::default()
        });
        Self {
            scene_layout,
            composite_layout,
            triangle_pipeline,
            transparent_triangle_pipeline,
            line_pipeline,
            transparent_line_pipeline,
            composite_pipeline,
            camera_buffer,
            sampler,
            sample_count,
            geometry: None,
            target: None,
            last_render_key: None,
        }
    }

    fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        frame: &Gpu3dFrame,
        target_size: [u32; 2],
        render: bool,
    ) -> Result<bool, String> {
        if self
            .geometry
            .as_ref()
            .is_none_or(|geometry| geometry.key != frame.scene_key)
        {
            if let Some(geometry) = self.geometry.as_mut()
                && Arc::ptr_eq(&geometry.scene, &frame.scene)
            {
                update_furniture_buffers(queue, geometry, frame)?;
                geometry.key = frame.scene_key;
            } else if let Some(geometry) = self.geometry.as_mut()
                && patch_geometry(queue, geometry, frame, device.limits())?
            {
                geometry.key = frame.scene_key;
            } else {
                self.geometry = Some(self.upload_geometry(device, queue, frame)?);
                update_furniture_buffers(queue, self.geometry.as_mut().unwrap(), frame)?;
            }
            self.last_render_key = None;
        }
        if self
            .target
            .as_ref()
            .is_none_or(|target| target.size != target_size)
        {
            self.target = Some(self.create_target(device, target_size));
            self.last_render_key = None;
        }
        if let Some(geometry) = self.geometry.as_mut() {
            if geometry.last_wall_view.as_ref() != Some(&frame.wall_view) {
                for (id, index) in &geometry.view_objects {
                    let hidden = f32::from(frame.wall_view.hides(id));
                    queue.write_buffer(
                        &geometry.object_transform_buffer,
                        u64::from(*index) * std::mem::size_of::<GpuObjectTransform>() as u64 + 132,
                        bytemuck::bytes_of(&hidden),
                    );
                }
                geometry.last_wall_view = Some(frame.wall_view.clone());
                self.last_render_key = None;
            }
        }
        if !render {
            return Ok(false);
        }
        let clear = frame
            .scene
            .clear_color_override
            .unwrap_or(frame.clear_color);
        let render_key = GpuRenderKey::new(frame, target_size, clear);
        if self.last_render_key == Some(render_key) {
            return Ok(false);
        }
        let geometry = self.geometry.as_mut().expect("geometry was uploaded");
        let target = self.target.as_ref().expect("render target was created");
        let camera_world = frame
            .camera
            .world_to_view
            .inverse()
            .transform_point3(Vec3::ZERO);
        let drawing_mode = match frame.drawing_mode {
            SceneDrawingMode::Fill => 0,
            SceneDrawingMode::Outline => 1,
            SceneDrawingMode::FillAndOutline => 2,
        };
        let uniform = CameraUniform {
            world_to_view: frame.camera.world_to_view.to_cols_array_2d(),
            camera_world: camera_world.extend(1.0).to_array(),
            ambient: geometry.ambient_rgb.extend(1.0).to_array(),
            projection: [
                (frame.camera.horizontal_field_of_view_radians * 0.5).tan(),
                target_size[0] as f32 / target_size[1] as f32,
                frame.camera.near_clip_cm,
                frame.camera.far_clip_cm,
            ],
            projection_offset: [frame.camera.projection_offset[0], frame.camera.projection_offset[1], 0.0, 0.0],
            atlas_size: [
                geometry.atlas_size[0] as f32,
                geometry.atlas_size[1] as f32,
                0.0,
                0.0,
            ],
            counts: [
                geometry.directional_count,
                geometry.point_count,
                drawing_mode,
                0,
            ],
        };
        queue.write_buffer(&self.camera_buffer, 0, bytemuck::bytes_of(&uniform));
        update_transparent_indices(queue, geometry, frame.camera.world_to_view);

        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("sh3d GPU 3D offscreen pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &target.color_view,
                resolve_target: (self.sample_count > 1).then_some(&target.resolve_view),
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color {
                        r: clear.x.clamp(0.0, 1.0) as f64,
                        g: clear.y.clamp(0.0, 1.0) as f64,
                        b: clear.z.clamp(0.0, 1.0) as f64,
                        a: clear.w.clamp(0.0, 1.0) as f64,
                    }),
                    store: wgpu::StoreOp::Store,
                },
                depth_slice: None,
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &target.depth_view,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(1.0),
                    store: wgpu::StoreOp::Discard,
                }),
                stencil_ops: None,
            }),
            occlusion_query_set: None,
            timestamp_writes: None,
            multiview_mask: None,
        });
        pass.set_bind_group(0, &geometry.scene_bind_group, &[]);
        pass.set_vertex_buffer(0, geometry.vertex_buffer.slice(..));
        if geometry.background_index_count > 0 {
            pass.set_pipeline(&self.transparent_triangle_pipeline);
            pass.set_index_buffer(
                geometry.background_index_buffer.slice(..),
                wgpu::IndexFormat::Uint32,
            );
            pass.draw_indexed(0..geometry.background_index_count, 0, 0..1);
        }
        if geometry.opaque_index_count > 0 {
            pass.set_pipeline(&self.triangle_pipeline);
            pass.set_index_buffer(
                geometry.opaque_index_buffer.slice(..),
                wgpu::IndexFormat::Uint32,
            );
            pass.draw_indexed(0..geometry.opaque_index_count, 0, 0..1);
        }
        if geometry.opaque_line_index_count > 0 {
            pass.set_pipeline(&self.line_pipeline);
            pass.set_vertex_buffer(0, geometry.line_vertex_buffer.slice(..));
            pass.set_index_buffer(
                geometry.opaque_line_index_buffer.slice(..),
                wgpu::IndexFormat::Uint32,
            );
            pass.draw_indexed(0..geometry.opaque_line_index_count, 0, 0..1);
        }
        if !geometry.transparent_triangles.is_empty() {
            pass.set_pipeline(&self.transparent_triangle_pipeline);
            pass.set_vertex_buffer(0, geometry.vertex_buffer.slice(..));
            pass.set_index_buffer(
                geometry.transparent_index_buffer.slice(..),
                wgpu::IndexFormat::Uint32,
            );
            pass.draw_indexed(
                0..(geometry.transparent_triangles.len() * 3) as u32,
                0,
                0..1,
            );
        }
        if !geometry.transparent_lines.is_empty() {
            pass.set_pipeline(&self.transparent_line_pipeline);
            pass.set_vertex_buffer(0, geometry.line_vertex_buffer.slice(..));
            pass.set_index_buffer(
                geometry.transparent_line_index_buffer.slice(..),
                wgpu::IndexFormat::Uint32,
            );
            pass.draw_indexed(0..(geometry.transparent_lines.len() * 2) as u32, 0, 0..1);
        }
        drop(pass);
        self.last_render_key = Some(render_key);
        Ok(true)
    }

    fn paint(&self, render_pass: &mut wgpu::RenderPass<'static>) {
        let Some(target) = self.target.as_ref() else {
            return;
        };
        render_pass.set_pipeline(&self.composite_pipeline);
        render_pass.set_bind_group(0, &target.composite_bind_group, &[]);
        render_pass.draw(0..3, 0..1);
    }

    fn render_rgba(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        frame: &Gpu3dFrame,
        target_size: [u32; 2],
    ) -> Result<Vec<u8>, VideoError> {
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("sh3d GPU video frame encoder"),
        });
        self.prepare(device, queue, &mut encoder, frame, target_size, true)
            .map_err(VideoError::Gpu)?;
        let target = self
            .target
            .as_ref()
            .ok_or_else(|| VideoError::Gpu("GPU video render target wasn't created".to_owned()))?;
        let unpadded_bytes_per_row = target_size[0]
            .checked_mul(4)
            .ok_or(VideoError::InvalidOptions)?;
        let alignment = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        let padded_bytes_per_row = unpadded_bytes_per_row.div_ceil(alignment) * alignment;
        let buffer_size = u64::from(padded_bytes_per_row)
            .checked_mul(u64::from(target_size[1]))
            .ok_or(VideoError::InvalidOptions)?;
        let readback = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("sh3d GPU video frame readback"),
            size: buffer_size,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: &target.resolve_texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &readback,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(padded_bytes_per_row),
                    rows_per_image: Some(target_size[1]),
                },
            },
            wgpu::Extent3d {
                width: target_size[0],
                height: target_size[1],
                depth_or_array_layers: 1,
            },
        );
        let submission = queue.submit(Some(encoder.finish()));
        let slice = readback.slice(..);
        let (sender, receiver) = std::sync::mpsc::sync_channel(1);
        slice.map_async(wgpu::MapMode::Read, move |result| {
            let _ = sender.send(result);
        });
        device
            .poll(wgpu::PollType::Wait {
                submission_index: Some(submission),
                timeout: None,
            })
            .map_err(|error| VideoError::Gpu(error.to_string()))?;
        receiver
            .recv()
            .map_err(|error| VideoError::Gpu(error.to_string()))?
            .map_err(|error| VideoError::Gpu(error.to_string()))?;
        let mapped = slice
            .get_mapped_range()
            .map_err(|error| VideoError::Gpu(error.to_string()))?;
        let row_bytes = unpadded_bytes_per_row as usize;
        let padded_row_bytes = padded_bytes_per_row as usize;
        let mut rgba = Vec::with_capacity(row_bytes * target_size[1] as usize);
        for row in mapped.chunks_exact(padded_row_bytes) {
            rgba.extend_from_slice(&row[..row_bytes]);
        }
        drop(mapped);
        readback.unmap();
        Ok(rgba)
    }

    fn upload_geometry(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        frame: &Gpu3dFrame,
    ) -> Result<GpuGeometry, String> {
        let lighting = RasterLightingRig::from_scene(&frame.graph);
        let mut prepared = prepare_geometry(&frame.scene, &lighting, device.limits())?;
        let mut furniture = furniture_ranges(frame, &prepared.vertices);
        for (index, range) in furniture.iter_mut().enumerate() {
            range.object_index = index as u32 + 1;
            for vertex in &mut range.vertices {
                vertex.object_index = range.object_index;
            }
            for vertex in &mut prepared.vertices
                [range.first_vertex..range.first_vertex + range.vertices.len()]
            {
                vertex.object_index = range.object_index;
            }
        }
        let mut view_objects = furniture
            .iter()
            .map(|range| (range.id.as_str().to_owned(), range.object_index))
            .collect::<Vec<_>>();
        let mut next_index = furniture.len() as u32 + 1;
        for node in frame.graph.nodes_depth_first() {
            let Some(id) = &node.source_id else {
                continue;
            };
            let (prefix, ceiling) = match &node.kind {
                sh3d_scene::SceneNodeKind::Wall(_) => ("architecture:wall:", None),
                sh3d_scene::SceneNodeKind::Room(room) => (
                    "architecture:room:",
                    Some(node.transform.translation_cm.y + room.ceiling_height_cm * 0.5),
                ),
                _ => continue,
            };
            let index = next_index;
            next_index += 1;
            view_objects.push((format!("{prefix}{id}"), index));
            let ceiling_index = if ceiling.is_some() {
                let value = next_index;
                next_index += 1;
                view_objects.push((format!("architecture:ceiling:{id}"), value));
                value
            } else {
                0
            };
            for group in frame
                .scene
                .triangle_groups
                .iter()
                .filter(|group| group.group == sh3d_render::raster_group_id(id))
            {
                for triangle_index in
                    group.first_triangle..group.first_triangle + group.triangle_count
                {
                    let is_ceiling = ceiling.is_some_and(|height| {
                        frame.scene.triangles[triangle_index]
                            .vertices
                            .iter()
                            .all(|v| v.position_world_cm.y > height)
                    });
                    let first = (frame.scene.background_triangles.len() + triangle_index) * 3;
                    for vertex in &mut prepared.vertices[first..first + 3] {
                        vertex.object_index = if is_ceiling { ceiling_index } else { index };
                    }
                }
            }
        }
        let traces = sh3d_render::wall_view::wall_trace_scene(&frame.graph, &frame.scene);
        let mut trace_geometry = prepare_geometry(&traces, &lighting, device.limits())?;
        for node in frame.graph.nodes_depth_first() {
            if !matches!(node.kind, sh3d_scene::SceneNodeKind::Wall(_)) {
                continue;
            }
            let Some(id) = &node.source_id else {
                continue;
            };
            let index = next_index;
            next_index += 1;
            view_objects.push((format!("architecture:wall-trace:{id}"), index));
            let group_id = sh3d_render::raster_group_id(&sh3d_render::wall_view::wall_trace_id(id));
            for group in traces
                .triangle_groups
                .iter()
                .filter(|group| group.group == group_id)
            {
                for vertex in &mut trace_geometry.vertices
                    [group.first_triangle * 3..(group.first_triangle + group.triangle_count) * 3]
                {
                    vertex.object_index = index;
                }
            }
        }
        let trace_offset = prepared.vertices.len() as u32;
        prepared.vertices.extend(trace_geometry.vertices);
        prepared.opaque_indices.extend(
            trace_geometry
                .opaque_indices
                .into_iter()
                .map(|i| i + trace_offset),
        );
        let object_transform_buffer = create_buffer_init(
            device,
            "sh3d furniture transforms",
            &vec![GpuObjectTransform::new(Mat4::IDENTITY); next_index as usize],
            wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
        );
        let atlas_texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("sh3d GPU 3D texture atlas"),
            size: wgpu::Extent3d {
                width: prepared.atlas.width,
                height: prepared.atlas.height,
                depth_or_array_layers: prepared.atlas.layers,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: OFFSCREEN_FORMAT,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &atlas_texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            &prepared.atlas.rgba,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(prepared.atlas.width * 4),
                rows_per_image: Some(prepared.atlas.height),
            },
            wgpu::Extent3d {
                width: prepared.atlas.width,
                height: prepared.atlas.height,
                depth_or_array_layers: prepared.atlas.layers,
            },
        );
        let atlas_view = atlas_texture.create_view(&wgpu::TextureViewDescriptor {
            dimension: Some(wgpu::TextureViewDimension::D2Array),
            ..Default::default()
        });
        let directional = nonempty_slice(
            &prepared.directional,
            GpuDirectionalLight {
                color: [0.0; 4],
                direction: [0.0; 4],
            },
        );
        let points = nonempty_slice(
            &prepared.points,
            GpuPointLight {
                color: [0.0; 4],
                position: [0.0; 4],
                attenuation: [0.0; 4],
                scope_min: [0.0; 4],
                scope_max: [0.0; 4],
            },
        );
        let directional_buffer = create_buffer_init(
            device,
            "sh3d GPU 3D directional lights",
            &directional,
            wgpu::BufferUsages::STORAGE,
        );
        let point_buffer = create_buffer_init(
            device,
            "sh3d GPU 3D point lights",
            &points,
            wgpu::BufferUsages::STORAGE,
        );
        let scene_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("sh3d GPU 3D scene bind group"),
            layout: &self.scene_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: self.camera_buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&atlas_view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: directional_buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: point_buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 5,
                    resource: object_transform_buffer.as_entire_binding(),
                },
            ],
        });
        let transparent_triangle_count = prepared.transparent_triangles.len();
        let transparent_line_count = prepared.transparent_lines.len();
        if std::env::var_os("SH3D_FRAME_PROFILE").is_some() {
            eprintln!(
                "SH3D_GPU3D_SCENE triangles={} transparent_triangles={} lines={} \
                 transparent_lines={} atlas={}x{} msaa={}",
                prepared.vertices.len() / 3,
                transparent_triangle_count,
                prepared.line_vertices.len() / 2,
                transparent_line_count,
                prepared.atlas.width,
                prepared.atlas.height,
                self.sample_count,
            );
        }
        let max_buffer_size = device.limits().max_buffer_size;
        checked_buffer_size::<GpuVertex>(
            prepared.vertices.len().max(1),
            max_buffer_size,
            "triangle vertices",
        )?;
        checked_buffer_size::<u32>(
            prepared.background_indices.len().max(1),
            max_buffer_size,
            "background indices",
        )?;
        checked_buffer_size::<u32>(
            prepared.opaque_indices.len().max(1),
            max_buffer_size,
            "opaque indices",
        )?;
        checked_buffer_size::<u32>(
            (prepared.transparent_triangles.len() * 3).max(1),
            max_buffer_size,
            "transparent indices",
        )?;
        checked_buffer_size::<GpuVertex>(
            prepared.line_vertices.len().max(1),
            max_buffer_size,
            "line vertices",
        )?;
        checked_buffer_size::<u32>(
            prepared.opaque_line_indices.len().max(1),
            max_buffer_size,
            "opaque line indices",
        )?;
        checked_buffer_size::<u32>(
            (prepared.transparent_lines.len() * 2).max(1),
            max_buffer_size,
            "transparent line indices",
        )?;
        Ok(GpuGeometry {
            view_objects,
            last_wall_view: None,
            scene: Arc::clone(&frame.scene),
            furniture,
            object_transform_buffer,
            lighting: lighting.clone(),
            atlas_locations: prepared.atlas.locations.clone(),
            texture_alpha: texture_alpha(&frame.scene),
            key: frame.scene_key,
            vertex_buffer: create_buffer_init(
                device,
                "sh3d GPU 3D triangle vertices",
                &nonempty_slice(&prepared.vertices, GpuVertex::zeroed()),
                wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            ),
            background_index_buffer: create_buffer_init(
                device,
                "sh3d GPU 3D background indices",
                &nonempty_slice(&prepared.background_indices, 0),
                wgpu::BufferUsages::INDEX,
            ),
            background_index_count: prepared.background_indices.len() as u32,
            opaque_index_buffer: create_buffer_init(
                device,
                "sh3d GPU 3D opaque indices",
                &nonempty_slice(&prepared.opaque_indices, 0),
                wgpu::BufferUsages::INDEX,
            ),
            opaque_index_count: prepared.opaque_indices.len() as u32,
            transparent_index_buffer: create_sized_buffer(
                device,
                "sh3d GPU 3D transparent indices",
                prepared.transparent_triangles.len() * 3 * std::mem::size_of::<u32>(),
                wgpu::BufferUsages::INDEX | wgpu::BufferUsages::COPY_DST,
            ),
            transparent_triangles: prepared.transparent_triangles,
            transparent_triangle_order: (0..transparent_triangle_count).collect(),
            transparent_triangle_depths: vec![0.0; transparent_triangle_count],
            transparent_triangle_indices: vec![0; transparent_triangle_count * 3],
            line_vertex_buffer: create_buffer_init(
                device,
                "sh3d GPU 3D line vertices",
                &nonempty_slice(&prepared.line_vertices, GpuVertex::zeroed()),
                wgpu::BufferUsages::VERTEX,
            ),
            opaque_line_index_buffer: create_buffer_init(
                device,
                "sh3d GPU 3D opaque line indices",
                &nonempty_slice(&prepared.opaque_line_indices, 0),
                wgpu::BufferUsages::INDEX,
            ),
            opaque_line_index_count: prepared.opaque_line_indices.len() as u32,
            transparent_line_index_buffer: create_sized_buffer(
                device,
                "sh3d GPU 3D transparent line indices",
                prepared.transparent_lines.len() * 2 * std::mem::size_of::<u32>(),
                wgpu::BufferUsages::INDEX | wgpu::BufferUsages::COPY_DST,
            ),
            transparent_lines: prepared.transparent_lines,
            transparent_line_order: (0..transparent_line_count).collect(),
            transparent_line_depths: vec![0.0; transparent_line_count],
            transparent_line_indices: vec![0; transparent_line_count * 2],
            last_transparency_view_bits: None,
            scene_bind_group,
            atlas_size: [prepared.atlas.width, prepared.atlas.height],
            ambient_rgb: lighting.ambient_rgb,
            directional_count: lighting.directional.len() as u32,
            point_count: lighting.points.len() as u32,
            _atlas_texture: atlas_texture,
            _directional_buffer: directional_buffer,
            _point_buffer: point_buffer,
        })
    }

    fn create_target(&self, device: &wgpu::Device, size: [u32; 2]) -> RenderTarget {
        let extent = wgpu::Extent3d {
            width: size[0],
            height: size[1],
            depth_or_array_layers: 1,
        };
        let resolve_texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("sh3d GPU 3D resolved color"),
            size: extent,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: OFFSCREEN_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let msaa_texture = (self.sample_count > 1).then(|| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some("sh3d GPU 3D multisampled color"),
                size: extent,
                mip_level_count: 1,
                sample_count: self.sample_count,
                dimension: wgpu::TextureDimension::D2,
                format: OFFSCREEN_FORMAT,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                view_formats: &[],
            })
        });
        let depth_texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("sh3d GPU 3D depth"),
            size: extent,
            mip_level_count: 1,
            sample_count: self.sample_count,
            dimension: wgpu::TextureDimension::D2,
            format: DEPTH_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });
        let resolve_view = resolve_texture.create_view(&wgpu::TextureViewDescriptor::default());
        let color_view = msaa_texture.as_ref().map_or_else(
            || resolve_texture.create_view(&wgpu::TextureViewDescriptor::default()),
            |texture| texture.create_view(&wgpu::TextureViewDescriptor::default()),
        );
        let depth_view = depth_texture.create_view(&wgpu::TextureViewDescriptor::default());
        let composite_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("sh3d GPU 3D composite bind group"),
            layout: &self.composite_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&resolve_view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
            ],
        });
        RenderTarget {
            size,
            resolve_texture,
            _msaa_texture: msaa_texture,
            _depth_texture: depth_texture,
            color_view,
            resolve_view,
            depth_view,
            composite_bind_group,
        }
    }
}

fn prepare_geometry(
    scene: &RasterScene,
    lighting: &RasterLightingRig,
    limits: wgpu::Limits,
) -> Result<PreparedGeometry, String> {
    let atlas = build_scene_atlas(scene, &limits)?;
    prepare_geometry_with_atlas(
        scene,
        lighting,
        limits,
        atlas,
        &texture_alpha(scene),
        &scene.textures,
    )
}

/// Reuse the atlas, index buffers and all unaffected vertex ranges for appearance
/// or geometry edits that retain the scene's triangle layout.
fn patch_geometry(
    queue: &wgpu::Queue,
    geometry: &mut GpuGeometry,
    frame: &Gpu3dFrame,
    limits: wgpu::Limits,
) -> Result<bool, String> {
    let before = &geometry.scene;
    let after = &frame.scene;
    if color_texture_indices(after).any(|index| {
        geometry
            .atlas_locations
            .get(index)
            .is_none_or(|location| location.width == 0)
    }) {
        // An appearance edit can start using a previously technical-only map.
        // Upload that image before applying its new UV binding.
        return Ok(false);
    }
    // Architecture changes also replace cached trace geometry and its view indices.
    // Furniture-only edits retain the existing fast transform path above.
    if before.triangle_groups != after.triangle_groups
        || before.triangle_groups.is_empty()
        || before.triangles.len() != after.triangles.len()
        || before.textures != after.textures
        || before.background_triangles != after.background_triangles
        || before.line_segments != after.line_segments
        || geometry.lighting != RasterLightingRig::from_scene(&frame.graph)
    {
        return Ok(false);
    }
    let mut patches = Vec::new();
    // Bindings emitted by the raster projection are ordered by triangle key.
    // An external producer may not follow that convention; use the general
    // upload path in that case rather than silently omitting its bindings.
    for scene in [before, after] {
        if !scene
            .texture_bindings
            .windows(2)
            .all(|p| p[0].triangle_key <= p[1].triangle_key)
            || !scene
                .material_bindings
                .windows(2)
                .all(|p| p[0].triangle_key <= p[1].triangle_key)
        {
            return Ok(false);
        }
    }
    let mut covered = 0;
    for group in &after.triangle_groups {
        if group.first_triangle != covered {
            return Ok(false);
        }
        covered += group.triangle_count;
        let old = &before.triangles[group.first_triangle..covered];
        let new = &after.triangles[group.first_triangle..covered];
        if new.is_empty() {
            continue;
        }
        if old.first().unwrap().key != new.first().unwrap().key
            || old.last().unwrap().key != new.last().unwrap().key
        {
            return Ok(false);
        }
        let first_key = new.first().unwrap().key;
        let last_key = new.last().unwrap().key;
        let texture_slice = |scene: &RasterScene| {
            let first = scene
                .texture_bindings
                .partition_point(|b| b.triangle_key < first_key);
            let end = scene
                .texture_bindings
                .partition_point(|b| b.triangle_key <= last_key);
            first..end
        };
        let material_slice = |scene: &RasterScene| {
            let first = scene
                .material_bindings
                .partition_point(|b| b.triangle_key < first_key);
            let end = scene
                .material_bindings
                .partition_point(|b| b.triangle_key <= last_key);
            first..end
        };
        let textures = &after.texture_bindings[texture_slice(after)];
        let materials = &after.material_bindings[material_slice(after)];
        let first_vertex = (after.background_triangles.len() + group.first_triangle) * 3;
        let overridden = geometry
            .furniture
            .iter()
            .any(|range| range.first_vertex == first_vertex && range.state_overridden);
        if !overridden
            && old == new
            && before.texture_bindings[texture_slice(before)] == *textures
            && before.material_bindings[material_slice(before)] == *materials
        {
            continue;
        }
        if !geometry
            .furniture
            .iter()
            .any(|range| range.first_vertex == first_vertex)
        {
            return Ok(false);
        }
        let subset = RasterScene {
            triangles: new.to_vec(),
            texture_bindings: textures.to_vec(),
            material_bindings: materials.to_vec(),
            ..RasterScene::default()
        };
        let mut prepared = prepare_geometry_with_atlas(
            &subset,
            &geometry.lighting,
            limits.clone(),
            AtlasImage {
                width: geometry.atlas_size[0],
                height: geometry.atlas_size[1],
                layers: geometry._atlas_texture.depth_or_array_layers(),
                rgba: Vec::new(),
                locations: geometry.atlas_locations.clone(),
            },
            &geometry.texture_alpha,
            &after.textures,
        )?;
        let end_vertex = first_vertex + prepared.vertices.len();
        let old_transparent = geometry
            .transparent_triangles
            .iter()
            .filter(|triangle| (first_vertex..end_vertex).contains(&(triangle.indices[0] as usize)))
            .map(|triangle| triangle.indices[0] - first_vertex as u32)
            .collect::<Vec<_>>();
        if old_transparent
            != prepared
                .transparent_triangles
                .iter()
                .map(|triangle| triangle.indices[0])
                .collect::<Vec<_>>()
        {
            return Ok(false);
        }
        if let Some(range) = geometry
            .furniture
            .iter()
            .find(|range| range.first_vertex == first_vertex)
        {
            for vertex in &mut prepared.vertices {
                vertex.object_index = range.object_index;
            }
        }
        patches.push((first_vertex, prepared));
    }
    if covered != after.triangles.len() {
        return Ok(false);
    }
    // Overridden ranges are included even when the two raster snapshots match:
    // an undo may restore the snapshot after intervening material/position edits.
    for (first_vertex, prepared) in &patches {
        queue.write_buffer(
            &geometry.vertex_buffer,
            (first_vertex * std::mem::size_of::<GpuVertex>()) as u64,
            bytemuck::cast_slice(&prepared.vertices),
        );
        for triangle in &prepared.transparent_triangles {
            let first = triangle.indices[0] + *first_vertex as u32;
            if let Some(old) = geometry
                .transparent_triangles
                .iter_mut()
                .find(|old| old.indices[0] == first)
            {
                old.center_world = triangle.center_world;
            }
        }
        for range in &mut geometry.furniture {
            if range.first_vertex == *first_vertex {
                range.vertices.clone_from(&prepared.vertices);
            }
        }
    }
    for range in &mut geometry.furniture {
        if let Some(placement) = furniture_placement(frame, &range.id) {
            range.base_placement = placement;
            range.placement = placement;
            range.instance = frame
                .furniture_models
                .instances
                .iter()
                .find(|instance| instance.source_id == range.id)
                .cloned();
            range.state_overridden = false;
        }
    }
    queue.write_buffer(
        &geometry.object_transform_buffer,
        0,
        bytemuck::cast_slice(&vec![
            GpuObjectTransform::new(Mat4::IDENTITY);
            geometry.furniture.len() + 1
        ]),
    );
    geometry.scene = Arc::clone(after);
    geometry.last_transparency_view_bits = None;
    geometry.last_wall_view = None;
    if std::env::var_os("SH3D_FRAME_PROFILE").is_some() {
        eprintln!(
            "SH3D_GPU3D_PATCH groups={} vertices={}",
            patches.len(),
            patches
                .iter()
                .map(|(_, prepared)| prepared.vertices.len())
                .sum::<usize>()
        );
    }
    Ok(true)
}

fn texture_alpha(scene: &RasterScene) -> Vec<bool> {
    scene
        .textures
        .iter()
        .map(|texture| {
            texture
                .rgba
                .chunks_exact(4)
                .any(|pixel| pixel[3] < sh3d_render::OPAQUE_TEXTURE_ALPHA)
        })
        .collect()
}

fn prepare_geometry_with_atlas(
    scene: &RasterScene,
    lighting: &RasterLightingRig,
    _limits: wgpu::Limits,
    atlas: AtlasImage,
    texture_alpha: &[bool],
    source_textures: &[RasterTexture],
) -> Result<PreparedGeometry, String> {
    let texture_bindings = scene
        .texture_bindings
        .iter()
        .map(|binding| (binding.triangle_key, binding))
        .collect::<BTreeMap<_, _>>();
    let materials = scene
        .material_bindings
        .iter()
        .map(|binding| (binding.triangle_key, binding))
        .collect::<BTreeMap<_, _>>();
    let mut vertices = Vec::with_capacity(
        scene
            .triangles
            .len()
            .saturating_add(scene.background_triangles.len())
            * 3,
    );
    let mut background_indices = Vec::with_capacity(scene.background_triangles.len() * 3);
    for triangle in &scene.background_triangles {
        let first = vertices.len() as u32;
        let texture_rect = texture_rect(triangle.texture_index, &atlas.locations);
        for (index, vertex) in triangle.vertices.iter().enumerate() {
            vertices.push(GpuVertex {
                position: vertex.direction_world.to_array(),
                normal: [0.0, 1.0, 0.0],
                texture_coordinate: vertex.texture_coordinate.to_array(),
                vertex_color: vertex.color.to_array(),
                base_color: triangle.color.to_array(),
                ambient_shininess: [0.0, 0.0, 0.0, 1.0],
                specular_cull: [0.0; 4],
                texture_rect,
                barycentric: barycentric(index),
                flags: [f32::from(triangle.texture_index.is_some()), 1.0, 0.0, 0.0],
                object_index: 0,
                texture_layer: texture_layer(triangle.texture_index, &atlas.locations),
            });
        }
        background_indices.extend([first, first + 1, first + 2]);
    }
    let mut opaque_indices = Vec::new();
    let mut transparent_triangles = Vec::new();
    for triangle in &scene.triangles {
        let first = vertices.len() as u32;
        let binding = texture_bindings.get(&triangle.key).copied();
        let material = materials.get(&triangle.key).copied();
        let texture_index = binding.map(|binding| binding.texture_index);
        let texture_rect = texture_rect(texture_index, &atlas.locations);
        let material = material.copied().unwrap_or(RasterMaterialBinding {
            base_color_encoding: Default::default(),
            optical_surface: None,
            triangle_key: triangle.key,
            ambient_rgb: triangle.color.truncate(),
            specular_rgb: Vec3::ZERO,
            shininess: 1.0,
            roughness: 1.0,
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
        });
        for (index, vertex) in triangle.vertices.iter().enumerate() {
            vertices.push(GpuVertex {
                position: vertex.position_world_cm.to_array(),
                normal: vertex.normal_world.to_array(),
                texture_coordinate: binding.map_or([0.0; 2], |binding| {
                    binding.texture_coordinates[index].to_array()
                }),
                vertex_color: [1.0; 4],
                base_color: triangle.color.to_array(),
                ambient_shininess: [
                    material.ambient_rgb.x,
                    material.ambient_rgb.y,
                    material.ambient_rgb.z,
                    material.shininess.max(1.0),
                ],
                specular_cull: [
                    material.specular_rgb.x,
                    material.specular_rgb.y,
                    material.specular_rgb.z,
                    cull_value(triangle.cull_face),
                ],
                texture_rect,
                barycentric: barycentric(index),
                flags: [f32::from(texture_index.is_some()), 0.0, 1.0, 0.0],
                object_index: 0,
                texture_layer: texture_layer(texture_index, &atlas.locations),
            });
        }
        let indices = [first, first + 1, first + 2];
        let transparent = triangle.color.w < 1.0
            || binding.is_some_and(|binding| {
                texture_alpha[binding.texture_index]
                    && !source_textures
                        .get(binding.texture_index)
                        .is_some_and(|texture| {
                            sh3d_render::texture_region_is_opaque(
                                texture,
                                binding.texture_coordinates,
                            )
                        })
            });
        if transparent {
            transparent_triangles.push(TransparentTriangle {
                indices,
                center_world: triangle
                    .vertices
                    .iter()
                    .fold(Vec3::ZERO, |sum, vertex| sum + vertex.position_world_cm)
                    / 3.0,
            });
        } else {
            opaque_indices.extend(indices);
        }
    }
    let mut line_vertices = Vec::with_capacity(scene.line_segments.len() * 2);
    let mut opaque_line_indices = Vec::new();
    let mut transparent_lines = Vec::new();
    for line in &scene.line_segments {
        let first = line_vertices.len() as u32;
        let texture_rect = texture_rect(line.texture_index, &atlas.locations);
        for vertex in &line.vertices {
            line_vertices.push(GpuVertex {
                position: vertex.position_world_cm.to_array(),
                normal: [0.0, 1.0, 0.0],
                texture_coordinate: vertex.texture_coordinate.to_array(),
                vertex_color: [1.0; 4],
                base_color: line.color.to_array(),
                ambient_shininess: [0.0, 0.0, 0.0, 1.0],
                specular_cull: [0.0; 4],
                texture_rect,
                barycentric: [0.0; 3],
                flags: [f32::from(line.texture_index.is_some()), 0.0, 0.0, 1.0],
                object_index: 0,
                texture_layer: texture_layer(line.texture_index, &atlas.locations),
            });
        }
        let indices = [first, first + 1];
        if line.color.w < 1.0 || line.texture_index.is_some_and(|index| texture_alpha[index]) {
            transparent_lines.push(TransparentLine {
                indices,
                center_world: (line.vertices[0].position_world_cm
                    + line.vertices[1].position_world_cm)
                    * 0.5,
            });
        } else {
            opaque_line_indices.extend(indices);
        }
    }
    let directional = lighting
        .directional
        .iter()
        .map(|light| GpuDirectionalLight {
            color: light.color_rgb.extend(1.0).to_array(),
            direction: light.direction_to_light_world.extend(0.0).to_array(),
        })
        .collect();
    let points = lighting
        .points
        .iter()
        .map(|light| {
            let (scope_min, scope_max) = match light.influencing_scope {
                SceneLightScope::Sphere {
                    center_world_cm,
                    radius_cm,
                } => (
                    center_world_cm.extend(0.0).to_array(),
                    [0.0, 0.0, 0.0, radius_cm],
                ),
                SceneLightScope::Box {
                    minimum_world_cm,
                    maximum_world_cm,
                } => (
                    minimum_world_cm.extend(1.0).to_array(),
                    maximum_world_cm.extend(0.0).to_array(),
                ),
            };
            GpuPointLight {
                color: light.color_rgb.extend(1.0).to_array(),
                position: light.position_world_cm.extend(1.0).to_array(),
                attenuation: light.attenuation.extend(0.0).to_array(),
                scope_min,
                scope_max,
            }
        })
        .collect();
    Ok(PreparedGeometry {
        vertices,
        background_indices,
        opaque_indices,
        transparent_triangles,
        line_vertices,
        opaque_line_indices,
        transparent_lines,
        atlas,
        directional,
        points,
    })
}

fn update_transparent_indices(queue: &wgpu::Queue, geometry: &mut GpuGeometry, view: Mat4) {
    let view_bits = view.to_cols_array().map(f32::to_bits);
    if geometry.last_transparency_view_bits == Some(view_bits) {
        return;
    }
    let incrementally_sort = geometry
        .last_transparency_view_bits
        .is_some_and(|previous| {
            previous
                .into_iter()
                .zip(view_bits)
                .all(|(left, right)| (f32::from_bits(left) - f32::from_bits(right)).abs() <= 0.05)
        });
    geometry.last_transparency_view_bits = Some(view_bits);

    for (depth, triangle) in geometry
        .transparent_triangle_depths
        .iter_mut()
        .zip(&geometry.transparent_triangles)
    {
        *depth = -view.transform_point3(triangle.center_world).z;
    }
    let incrementally_sort_triangles =
        incrementally_sort && geometry.transparent_triangle_order.len() <= 4_096;
    sort_transparency_order(
        &mut geometry.transparent_triangle_order,
        &geometry.transparent_triangle_depths,
        incrementally_sort_triangles,
    );
    if !geometry.transparent_triangle_order.is_empty() {
        for (destination, index) in geometry
            .transparent_triangle_indices
            .chunks_exact_mut(3)
            .zip(&geometry.transparent_triangle_order)
        {
            destination.copy_from_slice(&geometry.transparent_triangles[*index].indices);
        }
        queue.write_buffer(
            &geometry.transparent_index_buffer,
            0,
            bytemuck::cast_slice(&geometry.transparent_triangle_indices),
        );
    }
    for (depth, line) in geometry
        .transparent_line_depths
        .iter_mut()
        .zip(&geometry.transparent_lines)
    {
        *depth = -view.transform_point3(line.center_world).z;
    }
    let incrementally_sort_lines =
        incrementally_sort && geometry.transparent_line_order.len() <= 4_096;
    sort_transparency_order(
        &mut geometry.transparent_line_order,
        &geometry.transparent_line_depths,
        incrementally_sort_lines,
    );
    if !geometry.transparent_line_order.is_empty() {
        for (destination, index) in geometry
            .transparent_line_indices
            .chunks_exact_mut(2)
            .zip(&geometry.transparent_line_order)
        {
            destination.copy_from_slice(&geometry.transparent_lines[*index].indices);
        }
        queue.write_buffer(
            &geometry.transparent_line_index_buffer,
            0,
            bytemuck::cast_slice(&geometry.transparent_line_indices),
        );
    }
}

fn sort_transparency_order(order: &mut [usize], depths: &[f32], incrementally: bool) {
    if incrementally {
        stable_insertion_sort_by_depth(order, depths);
    } else {
        order.sort_unstable_by(|left, right| {
            depths[*left]
                .total_cmp(&depths[*right])
                .reverse()
                .then_with(|| left.cmp(right))
        });
    }
}

fn stable_insertion_sort_by_depth(order: &mut [usize], depths: &[f32]) {
    for index in 1..order.len() {
        let value = order[index];
        let mut destination = index;
        while destination > 0 && depth_precedes(value, order[destination - 1], depths) {
            order[destination] = order[destination - 1];
            destination -= 1;
        }
        order[destination] = value;
    }
}

fn depth_precedes(left: usize, right: usize, depths: &[f32]) -> bool {
    depths[left]
        .total_cmp(&depths[right])
        .reverse()
        .then_with(|| left.cmp(&right))
        .is_lt()
}

fn requested_msaa_samples() -> u32 {
    std::env::var("SH3D_GPU3D_MSAA")
        .ok()
        .and_then(|value| value.parse().ok())
        .filter(|samples| matches!(samples, 1 | 4))
        .unwrap_or(DEFAULT_MSAA_SAMPLES)
}

fn color_texture_indices(scene: &RasterScene) -> impl Iterator<Item = usize> + '_ {
    scene
        .texture_bindings
        .iter()
        .map(|binding| binding.texture_index)
        .chain(
            scene
                .line_segments
                .iter()
                .filter_map(|line| line.texture_index),
        )
        .chain(
            scene
                .background_triangles
                .iter()
                .filter_map(|triangle| triangle.texture_index),
        )
}

fn build_scene_atlas(scene: &RasterScene, limits: &wgpu::Limits) -> Result<AtlasImage, String> {
    // This shader samples color only. Normal and metallic/roughness maps stay
    // in the scene for Unreal and photo rendering, without using atlas space.
    let indices = color_texture_indices(scene).collect::<std::collections::BTreeSet<_>>();
    let textures = indices
        .iter()
        .map(|&index| {
            scene
                .textures
                .get(index)
                .ok_or_else(|| format!("missing color texture {index}"))
        })
        .collect::<Result<Vec<_>, _>>()?;
    let mut atlas = build_atlas_refs(
        &textures,
        limits.max_texture_dimension_2d,
        limits.max_texture_array_layers,
    )?;
    let mut locations = vec![AtlasLocation::default(); scene.textures.len()];
    for (index, location) in indices.into_iter().zip(&atlas.locations) {
        locations[index] = *location;
    }
    atlas.locations = locations;
    Ok(atlas)
}

#[cfg(test)]
fn build_atlas(textures: &[RasterTexture], max_dimension: u32) -> Result<AtlasImage, String> {
    build_atlas_refs(&textures.iter().collect::<Vec<_>>(), max_dimension, 256)
}

fn build_atlas_refs(
    textures: &[&RasterTexture],
    max_dimension: u32,
    max_layers: u32,
) -> Result<AtlasImage, String> {
    if max_dimension == 0 || max_layers == 0 {
        return Err("GPU has no texture array capacity".into());
    }
    if textures.is_empty() {
        return Ok(AtlasImage {
            width: 1,
            height: 1,
            layers: 1,
            rgba: vec![u8::MAX; 4],
            locations: Vec::new(),
        });
    }
    for (index, texture) in textures.iter().enumerate() {
        let expected = texture.width as usize * texture.height as usize * 4;
        if texture.width == 0 || texture.height == 0 || texture.rgba.len() != expected {
            return Err(format!(
                "texture {index} has invalid dimensions or RGBA storage"
            ));
        }
        if texture.width.saturating_add(2) > max_dimension
            || texture.height.saturating_add(2) > max_dimension
        {
            return Err(format!(
                "texture {index} exceeds the GPU texture-size limit"
            ));
        }
    }
    // Separate imports may carry identical pixels under different content keys.
    // Hash once, then compare bytes so a hash collision cannot alias materials.
    use std::hash::{Hash, Hasher};
    let mut unique: Vec<&RasterTexture> = Vec::new();
    let mut buckets: BTreeMap<(u32, u32, u64), Vec<usize>> = BTreeMap::new();
    let mut remap = Vec::with_capacity(textures.len());
    for texture in textures {
        let mut hash = std::collections::hash_map::DefaultHasher::new();
        texture.rgba.hash(&mut hash);
        let bucket = buckets
            .entry((texture.width, texture.height, hash.finish()))
            .or_default();
        let index = bucket
            .iter()
            .copied()
            .find(|&index| unique[index].rgba == texture.rgba)
            .unwrap_or_else(|| {
                let index = unique.len();
                unique.push(texture);
                bucket.push(index);
                index
            });
        remap.push(index);
    }
    let mut order = (0..unique.len()).collect::<Vec<_>>();
    order.sort_by_key(|&index| std::cmp::Reverse((unique[index].height, unique[index].width)));
    let widest = unique
        .iter()
        .map(|texture| texture.width + 2)
        .max()
        .unwrap_or(1);
    let area = unique.iter().fold(0_u64, |sum, texture| {
        sum.saturating_add(u64::from(texture.width + 2) * u64::from(texture.height + 2))
    });
    let estimate = (area as f64).sqrt().ceil() as u32;
    let mut widths = vec![
        widest,
        widest.max(estimate).min(max_dimension),
        max_dimension,
    ];
    let mut width = widest.next_power_of_two();
    while width < max_dimension {
        widths.push(width);
        width = width.saturating_mul(2);
    }
    widths.sort_unstable();
    widths.dedup();
    // Exact page extents avoid turning each padded 4096px map into an 8192px
    // allocation. Pick the smallest array; no source texture is resampled.
    let packed = widths
        .into_iter()
        .filter_map(|width| shelf_pack(&unique, &order, width, max_dimension, max_layers))
        .min_by_key(|(width, height, layers, _)| {
            (
                u64::from(*width) * u64::from(*height) * u64::from(*layers),
                *layers,
            )
        })
        .ok_or_else(|| format!("scene textures exceed the GPU's {max_layers} atlas pages"))?;
    let (width, height, layers, locations) = packed;
    let length = usize::try_from(u64::from(width) * u64::from(height) * u64::from(layers) * 4)
        .map_err(|_| "GPU texture array is too large for host memory")?;
    let mut rgba = Vec::new();
    rgba.try_reserve_exact(length)
        .map_err(|_| "not enough host memory to upload GPU texture pages")?;
    rgba.resize(length, 0_u8);
    let page_bytes = width as usize * height as usize * 4;
    for (texture, location) in unique.iter().zip(&locations) {
        let start = location.layer as usize * page_bytes;
        copy_texture_with_wrap_padding(
            texture,
            *location,
            width,
            &mut rgba[start..start + page_bytes],
        );
    }
    Ok(AtlasImage {
        width,
        height,
        layers,
        rgba,
        locations: remap.into_iter().map(|index| locations[index]).collect(),
    })
}

fn shelf_pack(
    textures: &[&RasterTexture],
    order: &[usize],
    atlas_width: u32,
    max_height: u32,
    max_layers: u32,
) -> Option<(u32, u32, u32, Vec<AtlasLocation>)> {
    let mut locations = vec![AtlasLocation::default(); textures.len()];
    let mut x = 0_u32;
    let mut y = 0_u32;
    let mut row_height = 0_u32;
    let mut layer = 0_u32;
    let mut used_width = 1_u32;
    let mut used_height = 1_u32;
    for index in order {
        let texture = &textures[*index];
        let width = texture.width + 2;
        let height = texture.height + 2;
        if width > atlas_width || height > max_height {
            return None;
        }
        if x > 0 && x + width > atlas_width {
            y = y.saturating_add(row_height);
            x = 0;
            row_height = 0;
        }
        if y.saturating_add(height) > max_height {
            layer += 1;
            if layer >= max_layers {
                return None;
            }
            x = 0;
            y = 0;
            row_height = 0;
        }
        locations[*index] = AtlasLocation {
            origin_x: x + 1,
            origin_y: y + 1,
            width: texture.width,
            height: texture.height,
            layer,
        };
        x += width;
        row_height = row_height.max(height);
        used_width = used_width.max(x);
        used_height = used_height.max(y + height);
    }
    Some((used_width, used_height, layer + 1, locations))
}

fn copy_texture_with_wrap_padding(
    texture: &RasterTexture,
    location: AtlasLocation,
    atlas_width: u32,
    atlas: &mut [u8],
) {
    for destination_y in 0..texture.height + 2 {
        let source_y = (destination_y + texture.height - 1) % texture.height;
        for destination_x in 0..texture.width + 2 {
            let source_x = (destination_x + texture.width - 1) % texture.width;
            let source = ((source_y * texture.width + source_x) * 4) as usize;
            let atlas_x = location.origin_x - 1 + destination_x;
            let atlas_y = location.origin_y - 1 + destination_y;
            let destination = ((atlas_y * atlas_width + atlas_x) * 4) as usize;
            atlas[destination..destination + 4].copy_from_slice(&texture.rgba[source..source + 4]);
        }
    }
}

fn texture_layer(texture_index: Option<usize>, locations: &[AtlasLocation]) -> u32 {
    texture_index.map_or(0, |index| locations[index].layer)
}

fn texture_rect(texture_index: Option<usize>, locations: &[AtlasLocation]) -> [f32; 4] {
    texture_index.map_or([0.0; 4], |index| {
        let location = locations[index];
        [
            location.origin_x as f32,
            location.origin_y as f32,
            location.width as f32,
            location.height as f32,
        ]
    })
}

fn barycentric(index: usize) -> [f32; 3] {
    match index {
        0 => [1.0, 0.0, 0.0],
        1 => [0.0, 1.0, 0.0],
        _ => [0.0, 0.0, 1.0],
    }
}

fn cull_value(cull_face: RasterCullFace) -> f32 {
    match cull_face {
        RasterCullFace::None => 0.0,
        RasterCullFace::Back => 1.0,
        RasterCullFace::Front => 2.0,
    }
}

fn buffer_layout_entry(
    binding: u32,
    visibility: wgpu::ShaderStages,
    uniform: bool,
) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility,
        ty: wgpu::BindingType::Buffer {
            ty: if uniform {
                wgpu::BufferBindingType::Uniform
            } else {
                wgpu::BufferBindingType::Storage { read_only: true }
            },
            has_dynamic_offset: false,
            min_binding_size: None,
        },
        count: None,
    }
}

fn create_scene_pipeline(
    device: &wgpu::Device,
    layout: &wgpu::PipelineLayout,
    shader: &wgpu::ShaderModule,
    topology: wgpu::PrimitiveTopology,
    transparent: bool,
    sample_count: u32,
    label: &'static str,
) -> wgpu::RenderPipeline {
    const ATTRIBUTES: [wgpu::VertexAttribute; 12] = wgpu::vertex_attr_array![
        0 => Float32x3,
        1 => Float32x3,
        2 => Float32x2,
        3 => Float32x4,
        4 => Float32x4,
        5 => Float32x4,
        6 => Float32x4,
        7 => Float32x4,
        8 => Float32x3,
        9 => Float32x4,
        10 => Uint32,
        11 => Uint32
    ];
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(label),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module: shader,
            entry_point: Some("vs_main"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            buffers: &[Some(wgpu::VertexBufferLayout {
                array_stride: std::mem::size_of::<GpuVertex>() as u64,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &ATTRIBUTES,
            })],
        },
        primitive: wgpu::PrimitiveState {
            topology,
            strip_index_format: None,
            front_face: wgpu::FrontFace::Ccw,
            cull_mode: None,
            unclipped_depth: false,
            polygon_mode: wgpu::PolygonMode::Fill,
            conservative: false,
        },
        depth_stencil: Some(wgpu::DepthStencilState {
            format: DEPTH_FORMAT,
            depth_write_enabled: Some(!transparent),
            depth_compare: Some(wgpu::CompareFunction::Less),
            stencil: wgpu::StencilState::default(),
            bias: wgpu::DepthBiasState::default(),
        }),
        multisample: wgpu::MultisampleState {
            count: sample_count,
            mask: !0,
            alpha_to_coverage_enabled: false,
        },
        fragment: Some(wgpu::FragmentState {
            module: shader,
            entry_point: Some("fs_main"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format: OFFSCREEN_FORMAT,
                blend: transparent.then_some(wgpu::BlendState::ALPHA_BLENDING),
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        multiview_mask: None,
        cache: None,
    })
}

fn create_buffer_init<T: Pod>(
    device: &wgpu::Device,
    label: &'static str,
    contents: &[T],
    usage: wgpu::BufferUsages,
) -> wgpu::Buffer {
    device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some(label),
        contents: bytemuck::cast_slice(contents),
        usage,
    })
}

fn create_sized_buffer(
    device: &wgpu::Device,
    label: &'static str,
    size: usize,
    usage: wgpu::BufferUsages,
) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some(label),
        size: size.max(std::mem::size_of::<u32>()) as u64,
        usage,
        mapped_at_creation: false,
    })
}

fn checked_buffer_size<T>(length: usize, limit: u64, label: &str) -> Result<u64, String> {
    let size = length
        .checked_mul(std::mem::size_of::<T>())
        .and_then(|size| u64::try_from(size).ok())
        .ok_or_else(|| format!("sh3d GPU 3D {label} buffer size overflow"))?;
    if size > limit {
        return Err(format!(
            "sh3d GPU 3D {label} buffer needs {size} bytes but this adapter supports {limit}"
        ));
    }
    Ok(size)
}

fn nonempty_slice<T: Copy>(values: &[T], fallback: T) -> Vec<T> {
    if values.is_empty() {
        vec![fallback]
    } else {
        values.to_vec()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn back_face_normals_invalidate_appearance_when_mirroring_preserves_cull_face() {
        struct PanelResolver;
        impl sh3d_scene::ModelContentResolver for PanelResolver {
            fn resolve_model(&self, _: &str) -> Result<sh3d_scene::ResolvedModelContent, String> {
                Ok(sh3d_scene::ResolvedModelContent::new(
                    "panel.obj", b"v 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3\n".to_vec(),
                    Default::default(), 42,
                ))
            }
        }
        let mut home = sh3d_core::Home::default();
        let mut piece = sh3d_core::HomePieceOfFurniture::new("panel", "Panel", 80., 40., 60.);
        piece.model = Some(sh3d_core::ContentProperty("panel.obj".into()));
        home.furniture.push(piece);
        let before = sh3d_scene::project_furniture_models(
            &home, &PanelResolver, &sh3d_scene::FurnitureModelOptions::default(),
        );
        home.furniture[0].model_mirrored = true;
        home.furniture[0].back_face_shown = true;
        let after = sh3d_scene::project_furniture_models(
            &home, &PanelResolver, &sh3d_scene::FurnitureModelOptions::default(),
        );
        assert_eq!(before.instances[0].cull_face, after.instances[0].cull_face);
        assert!(!same_furniture_appearance(&before.instances[0], &after.instances[0], false),
            "retained vertices cannot reuse normals from the opposite authored side");
    }

    #[test]
    fn oversized_geometry_is_rejected_before_wgpu_buffer_creation() {
        let error =
            checked_buffer_size::<GpuVertex>(2_089_884, 256 * 1024 * 1024, "vertices").unwrap_err();
        assert!(
            error.contains(&(2_089_884_u64 * std::mem::size_of::<GpuVertex>() as u64).to_string()),
            "{error}"
        );
        assert!(error.contains("268435456"), "{error}");
    }

    fn texture(width: u32, height: u32, rgba: Vec<u8>) -> RasterTexture {
        RasterTexture {
            key: "test".to_owned(),
            width,
            height,
            rgba,
        }
    }

    #[test]
    fn atlas_padding_wraps_opposite_edges() {
        let atlas = build_atlas(
            &[texture(
                2,
                2,
                vec![1, 0, 0, 255, 2, 0, 0, 255, 3, 0, 0, 255, 4, 0, 0, 255],
            )],
            64,
        )
        .unwrap();
        let location = atlas.locations[0];
        let pixel = |x: u32, y: u32| {
            let offset = ((y * atlas.width + x) * 4) as usize;
            atlas.rgba[offset]
        };
        assert_eq!(pixel(location.origin_x - 1, location.origin_y), 2);
        assert_eq!(pixel(location.origin_x + 2, location.origin_y), 1);
        assert_eq!(pixel(location.origin_x, location.origin_y - 1), 3);
        assert_eq!(pixel(location.origin_x, location.origin_y + 2), 1);
        assert_eq!(pixel(location.origin_x - 1, location.origin_y - 1), 4);
    }

    #[test]
    fn atlas_rejects_invalid_texture_storage() {
        let error = build_atlas(&[texture(2, 2, vec![0; 4])], 64).unwrap_err();
        assert!(error.contains("invalid dimensions"));
    }

    #[test]
    fn generated_pbr_maps_do_not_overflow_the_color_atlas() {
        let mut scene = RasterScene::default();
        // Scaled-down version of two 4096px maps with an 8192px device limit.
        scene.textures = vec![
            texture(4, 4, vec![255; 4 * 4 * 4]),
            texture(4, 4, vec![128; 4 * 4 * 4]),
        ];
        scene
            .texture_bindings
            .push(sh3d_render::RasterTextureBinding {
                triangle_key: 0,
                texture_index: 0,
                texture_coordinates: [glam::Vec2::ZERO; 3],
            });
        let lighting = RasterLightingRig {
            ambient_rgb: Vec3::ONE,
            directional: vec![],
            points: vec![],
        };
        let prepared = prepare_geometry(
            &scene,
            &lighting,
            wgpu::Limits {
                max_texture_dimension_2d: 8,
                ..Default::default()
            },
        )
        .unwrap_or_else(|e| panic!("unused metallic/roughness map forced CPU fallback: {e}"));
        assert_eq!(prepared.atlas.locations[0].width, 4);
        assert_eq!(
            prepared.atlas.locations.len(),
            2,
            "source texture indices remain stable"
        );
        assert_eq!(prepared.atlas.locations[1].width, 0);
    }

    #[test]
    fn multiple_furniture_color_maps_keep_gpu_rendering() {
        let mut scene = RasterScene::default();
        // Two separately imported 4K color maps, scaled to an 8px device limit.
        // Both fit individually; padding prevents them sharing a single image.
        scene.textures = vec![texture(4, 4, vec![255; 64]), texture(4, 4, vec![128; 64])];
        for texture_index in 0..2 {
            scene
                .texture_bindings
                .push(sh3d_render::RasterTextureBinding {
                    triangle_key: texture_index as u64,
                    texture_index,
                    texture_coordinates: [glam::Vec2::ZERO; 3],
                });
        }
        let lighting = RasterLightingRig {
            ambient_rgb: Vec3::ONE,
            directional: vec![],
            points: vec![],
        };
        let prepared = prepare_geometry(
            &scene,
            &lighting,
            wgpu::Limits {
                max_texture_dimension_2d: 8,
                ..Default::default()
            },
        )
        .unwrap_or_else(|e| panic!("multiple imported cabinets forced CPU fallback: {e}"));
        assert_eq!(prepared.atlas.layers, 2);
        assert_ne!(
            prepared.atlas.locations[0].layer,
            prepared.atlas.locations[1].layer
        );
        assert_eq!([prepared.atlas.width, prepared.atlas.height], [6, 6]);
        for location in prepared.atlas.locations {
            assert_eq!([location.width, location.height], [4, 4]);
        }
    }

    #[test]
    fn atlas_pages_share_identical_pixels_and_preserve_distinct_maps() {
        let textures = [
            texture(4, 4, vec![255; 64]),
            texture(4, 4, vec![128; 64]),
            texture(4, 4, vec![255; 64]),
        ];
        let refs = textures.iter().collect::<Vec<_>>();
        let atlas = build_atlas_refs(&refs, 8, 2).unwrap();
        assert_eq!(atlas.layers, 2);
        assert_eq!(atlas.locations[0], atlas.locations[2]);
        for (texture, location) in textures.iter().zip(&atlas.locations) {
            for y in 0..texture.height {
                for x in 0..texture.width {
                    let offset = (((location.layer * atlas.height + location.origin_y + y)
                        * atlas.width
                        + location.origin_x
                        + x)
                        * 4) as usize;
                    let original = ((y * texture.width + x) * 4) as usize;
                    assert_eq!(
                        &atlas.rgba[offset..offset + 4],
                        &texture.rgba[original..original + 4]
                    );
                }
            }
        }
        let error = build_atlas_refs(&refs, 8, 1).unwrap_err();
        assert!(error.contains("1 atlas pages"), "{error}");
    }

    #[test]
    fn shelf_pack_preserves_input_texture_mapping() {
        let textures = [
            texture(2, 8, vec![0; 2 * 8 * 4]),
            texture(7, 2, vec![0; 7 * 2 * 4]),
        ];
        let atlas = build_atlas(&textures, 64).unwrap();
        assert_eq!(atlas.locations[0].height, 8);
        assert_eq!(atlas.locations[1].width, 7);
    }

    #[test]
    fn viewport_without_wgpu_state_uses_cpu_fallback() {
        let viewport = Gpu3dViewport::default();
        assert_eq!(viewport.status(), Gpu3dStatus::Unavailable);
        viewport.configure(None);
        assert_eq!(viewport.status(), Gpu3dStatus::Unavailable);
    }

    #[test]
    fn benchmark_samples_are_flushed_at_a_bounded_window() {
        let mut benchmark = GpuBenchmark::default();
        for _ in 0..=GPU_BENCHMARK_WINDOW {
            benchmark.record("idle", Instant::now(), true, true);
        }
        assert!(benchmark.intervals_ms.is_empty());
        assert!(benchmark.prepare_ms.is_empty());
        assert!(benchmark.previous_prepare.is_none());
    }

    #[test]
    fn transparency_order_is_far_to_near_with_stable_key_ties() {
        let depths = [1.0, 3.0, 2.0, 3.0];
        let mut order = [0, 1, 2, 3];
        sort_transparency_order(&mut order, &depths, false);
        assert_eq!(order, [1, 3, 2, 0]);

        let depths = [1.1, 2.9, 2.1, 3.1];
        sort_transparency_order(&mut order, &depths, true);
        assert_eq!(order, [3, 1, 2, 0]);
    }

    #[test]
    fn wall_views_reuse_gpu_resources_and_restore_the_original_image() {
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
        use sh3d_render::wall_view::{WallViewMode, WallViewTopology};
        let project = std::env::var_os("SH3D_WALL_VIEW_CHECK_HOME");
        let mut home = if let Some(path) = &project {
            sh3d_io::read_home(std::fs::File::open(path).unwrap())
                .unwrap()
                .home
        } else {
            sh3d_io::read_home_xml(
                &br#"<home wallHeight='260'>
              <wall id='front' xStart='0' yStart='0' xEnd='400' yEnd='0' thickness='20'/>
              <wall id='right' xStart='400' yStart='0' xEnd='400' yEnd='300' thickness='20'/>
              <wall id='back' xStart='400' yStart='300' xEnd='0' yEnd='300' thickness='20'/>
              <wall id='left' xStart='0' yStart='300' xEnd='0' yEnd='0' thickness='20'/>
              <wall id='partition' xStart='200' yStart='0' xEnd='200' yEnd='300' thickness='10'/>
            </home>"#[..],
            )
            .unwrap()
            .home
        };
        home.environment.walls_alpha = 0.;
        let graph = Arc::new(SceneGraph::from_home(&home));
        let resolver = project
            .as_ref()
            .map(sh3d_scene::Sh3dArchiveModelResolver::new);
        let models = Arc::new(
            resolver
                .as_ref()
                .map(|resolver| {
                    sh3d_scene::project_furniture_models(&home, resolver, &Default::default())
                })
                .unwrap_or_default(),
        );
        let surfaces = resolver.as_ref().map(|resolver| {
            sh3d_scene::project_surface_textures(&home, &graph, resolver, &Default::default())
        });
        let scene = Arc::new(if let Some(surfaces) = surfaces {
            RasterScene::from_scene_with_surface_textures(&graph, &models, &surfaces)
        } else {
            RasterScene::from_scene(&graph, &models)
        });
        let state = Arc::new(FurnitureSceneState::project(
            &home, &graph, &models, None, false,
        ));
        let placements = Arc::new(
            models
                .instances
                .iter()
                .map(|instance| (instance.source_id.clone(), instance.placement))
                .collect(),
        );
        let topology = WallViewTopology::new(&graph);
        let minimum = home
            .walls
            .iter()
            .flat_map(|wall| {
                [
                    Vec3::new(wall.x_start, 0., wall.y_start),
                    Vec3::new(wall.x_end, 0., wall.y_end),
                ]
            })
            .fold(Vec3::splat(f32::INFINITY), Vec3::min);
        let maximum = home
            .walls
            .iter()
            .flat_map(|wall| {
                [
                    Vec3::new(wall.x_start, 260., wall.y_start),
                    Vec3::new(wall.x_end, 260., wall.y_end),
                ]
            })
            .fold(Vec3::splat(f32::NEG_INFINITY), Vec3::max);
        let center = (minimum + maximum) * 0.5;
        let radius = (maximum - minimum).length().max(500.);
        let eye = center + Vec3::new(0.65 * radius, 0.85 * radius, 0.76 * radius);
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
                glam::camera::rh::view::look_at_mat4(eye, center, Vec3::Y),
                0.9,
            ),
            drawing_mode: SceneDrawingMode::Fill,
            clear_color: Vec4::new(0.78, 0.86, 0.94, 1.),
            activity: "wall view test",
        };
        let instance = wgpu::Instance::default();
        let adapter =
            block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())).unwrap();
        let (device, queue) = block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            required_limits: adapter.limits(),
            ..Default::default()
        }))
        .unwrap();
        let mut renderer = GpuRenderer::new_with_sample_count(&device, OFFSCREEN_FORMAT, 1);
        let size = if project.is_some() {
            [1280, 960]
        } else {
            [128, 128]
        };
        let original = renderer.render_rgba(&device, &queue, &frame, size).unwrap();
        let vertex_buffer = renderer.geometry.as_ref().unwrap().vertex_buffer.clone();
        let atlas = renderer.geometry.as_ref().unwrap()._atlas_texture.clone();
        let transforms = renderer
            .geometry
            .as_ref()
            .unwrap()
            .object_transform_buffer
            .clone();
        let mut previous = original.clone();
        let output = std::env::var_os("SH3D_WALL_VIEW_CHECK_OUTPUT").map(std::path::PathBuf::from);
        if let Some(output) = &output {
            std::fs::create_dir_all(output).unwrap();
        }
        for mode in [
            WallViewMode::Full,
            WallViewMode::Down,
            WallViewMode::Cutaway,
            WallViewMode::Full,
        ] {
            frame.wall_view =
                topology.state(mode, home.selected_level_id.as_ref(), eye, &frame.wall_view);
            let started = Instant::now();
            let pixels = renderer.render_rgba(&device, &queue, &frame, size).unwrap();
            eprintln!(
                "WALL_VIEW {:?} render_readback_ms={:.3} triangles={}",
                mode,
                started.elapsed().as_secs_f64() * 1000.,
                frame.scene.triangles.len()
            );
            if mode == WallViewMode::Full {
                assert_eq!(pixels, original);
            } else {
                assert_ne!(pixels, previous);
            }
            assert_eq!(
                vertex_buffer,
                renderer.geometry.as_ref().unwrap().vertex_buffer
            );
            assert_eq!(atlas, renderer.geometry.as_ref().unwrap()._atlas_texture);
            assert_eq!(
                transforms,
                renderer.geometry.as_ref().unwrap().object_transform_buffer
            );
            if let Some(output) = &output {
                image::save_buffer(
                    output.join(format!("gpu-{}.png", mode.label().to_lowercase())),
                    &pixels,
                    size[0],
                    size[1],
                    image::ColorType::Rgba8,
                )
                .unwrap();
            }
            previous = pixels;
        }
        let started = Instant::now();
        for step in 0..72 {
            let angle = step as f32 * std::f32::consts::TAU / 72.;
            let eye = center + Vec3::new(angle.sin() * radius, 0.85 * radius, angle.cos() * radius);
            frame.camera.world_to_view = glam::camera::rh::view::look_at_mat4(eye, center, Vec3::Y);
            frame.wall_view = topology.state(
                WallViewMode::Cutaway,
                home.selected_level_id.as_ref(),
                eye,
                &frame.wall_view,
            );
            renderer.render_rgba(&device, &queue, &frame, size).unwrap();
            assert_eq!(
                vertex_buffer,
                renderer.geometry.as_ref().unwrap().vertex_buffer
            );
        }
        eprintln!(
            "WALL_VIEW orbit_72_frames_mean_render_readback_ms={:.3}",
            started.elapsed().as_secs_f64() * 1000. / 72.
        );
    }

    #[test]
    fn furniture_updates_match_fresh_gpu_output_and_keep_buffers() {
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
        let instance = wgpu::Instance::default();
        let adapter =
            block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())).unwrap();
        let (device, queue) =
            block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())).unwrap();
        let mut home = sh3d_core::Home::default();
        home.furniture.push(sh3d_core::HomePieceOfFurniture::new(
            "chair", "Chair", 1.0, 1.0, 1.0,
        ));
        let graph = Arc::new(SceneGraph::from_home(&home));
        let state = Arc::new(FurnitureSceneState::project(
            &home,
            &graph,
            &sh3d_scene::SceneFurnitureModels::default(),
            None,
            false,
        ));
        let base = state.objects[0].transform.matrix();
        let scene = Arc::new(RasterScene {
            triangles: vec![sh3d_render::RasterTriangle {
                key: 1,
                color: Vec4::ONE,
                cull_face: RasterCullFace::None,
                vertices: [
                    Vec3::new(-0.8, -0.5, -3.0),
                    Vec3::new(0.0, 0.8, -3.0),
                    Vec3::new(0.8, -0.5, -3.0),
                ]
                .map(|position_world_cm| sh3d_render::RasterVertex {
                    position_world_cm,
                    normal_world: Vec3::Z,
                }),
            }],
            triangle_groups: vec![sh3d_render::RasterTriangleGroup {
                group: sh3d_render::raster_group_id(&"chair".into()),
                first_triangle: 0,
                triangle_count: 1,
            }],
            ..RasterScene::default()
        });
        let mut frame = Gpu3dFrame {
            wall_view: Default::default(),
            furniture_models: Arc::default(),
            base_furniture_models: Arc::default(),
            base_furniture_placements: Arc::new(BTreeMap::from([("chair".into(), base)])),
            scene_key: [1; 7],
            scene,
            graph,
            furniture_state: state,
            camera: RasterCamera::new(Mat4::IDENTITY, 1.0),
            drawing_mode: SceneDrawingMode::Fill,
            clear_color: Vec4::new(0.1, 0.2, 0.3, 1.0),
            activity: "test",
        };
        let mut renderer = GpuRenderer::new_with_sample_count(&device, OFFSCREEN_FORMAT, 1);
        let initial = renderer
            .render_rgba(&device, &queue, &frame, [96, 96])
            .unwrap();
        let vertices = renderer.geometry.as_ref().unwrap().vertex_buffer.clone();
        let atlas = renderer.geometry.as_ref().unwrap()._atlas_texture.clone();
        frame.camera.projection_offset = [0.25, -0.25];
        let shifted = renderer.render_rgba(&device, &queue, &frame, [96, 96]).unwrap();
        let centroid = |rgba: &[u8]| {
            let mut count = 0_u32;
            let mut sum = [0.0_f32; 2];
            for (index, pixel) in rgba.chunks_exact(4).enumerate() {
                if u32::from(pixel[0]) + u32::from(pixel[1]) + u32::from(pixel[2]) > 500 {
                    count += 1;
                    sum[0] += (index % 96) as f32;
                    sum[1] += (index / 96) as f32;
                }
            }
            assert!(count > 100);
            (count, sum.map(|value| value / count as f32))
        };
        let (initial_count, initial_center) = centroid(&initial);
        let (shifted_count, shifted_center) = centroid(&shifted);
        assert_eq!(initial_count, shifted_count);
        for axis in 0..2 {
            assert!((shifted_center[axis] - initial_center[axis] + 12.0).abs() < 0.05);
        }
        assert_eq!(vertices, renderer.geometry.as_ref().unwrap().vertex_buffer);
        frame.camera.projection_offset = [0.0; 2];
        assert_eq!(initial, renderer.render_rgba(&device, &queue, &frame, [96, 96]).unwrap());
        Arc::make_mut(&mut frame.furniture_state).objects[0]
            .transform
            .translation_cm
            .x += 0.7;
        frame.scene_key[0] += 1;
        let moved = renderer
            .render_rgba(&device, &queue, &frame, [96, 96])
            .unwrap();
        assert_ne!(initial, moved);
        assert_eq!(vertices, renderer.geometry.as_ref().unwrap().vertex_buffer);
        assert_eq!(atlas, renderer.geometry.as_ref().unwrap()._atlas_texture);
        let mut complete = (*frame.scene).clone();
        for vertex in &mut complete.triangles[0].vertices {
            vertex.position_world_cm.x += 0.7;
        }
        complete.triangles[0].color = Vec4::new(0.8, 0.1, 0.2, 1.0);
        frame.scene = Arc::new(complete);
        frame.scene_key[0] += 1;
        frame.base_furniture_placements = Arc::new(BTreeMap::from([(
            "chair".into(),
            frame.furniture_state.objects[0].transform.matrix(),
        )]));
        let patched = renderer
            .render_rgba(&device, &queue, &frame, [96, 96])
            .unwrap();
        assert_eq!(vertices, renderer.geometry.as_ref().unwrap().vertex_buffer);
        assert_eq!(atlas, renderer.geometry.as_ref().unwrap()._atlas_texture);
        let mut fresh = GpuRenderer::new_with_sample_count(&device, OFFSCREEN_FORMAT, 1);
        assert_eq!(
            patched,
            fresh
                .render_rgba(&device, &queue, &frame, [96, 96])
                .unwrap()
        );

        struct TriangleResolver;
        impl sh3d_scene::ModelContentResolver for TriangleResolver {
            fn resolve_model(&self, _: &str) -> Result<sh3d_scene::ResolvedModelContent, String> {
                let bytes = b"v -1 -1 0\nv 0 1 0\nv 1 -1 0\nf 1 2 3\n".to_vec();
                Ok(sh3d_scene::ResolvedModelContent::new(
                    "triangle.obj",
                    bytes,
                    Default::default(),
                    42,
                ))
            }
        }
        home.furniture[0].model = Some(sh3d_core::ContentProperty("triangle.obj".into()));
        home.furniture[0].y = -3.0;
        let models = Arc::new(sh3d_scene::project_furniture_models(
            &home,
            &TriangleResolver,
            &sh3d_scene::FurnitureModelOptions::default(),
        ));
        frame.graph = Arc::new(SceneGraph::from_home(&home));
        frame.furniture_models = Arc::clone(&models);
        frame.base_furniture_models = Arc::clone(&models);
        frame.base_furniture_placements = Arc::new(BTreeMap::from([(
            "chair".into(),
            models.instances[0].placement,
        )]));
        frame.furniture_state = Arc::new(FurnitureSceneState::project(
            &home,
            &frame.graph,
            &models,
            None,
            false,
        ));
        frame.scene =
            Arc::new(RasterScene::furniture_instance_geometry(&models, &"chair".into()).unwrap());
        frame.scene_key[0] += 1;
        let mut retained = GpuRenderer::new_with_sample_count(&device, OFFSCREEN_FORMAT, 1);
        retained
            .render_rgba(&device, &queue, &frame, [96, 96])
            .unwrap();
        let vertices = retained.geometry.as_ref().unwrap().vertex_buffer.clone();
        let atlas = retained.geometry.as_ref().unwrap()._atlas_texture.clone();
        for step in 0..7 {
            match step {
                0 => home.furniture[0].color = Some(0xCC2244),
                1 => home.furniture[0].width *= 1.4,
                2 => home.furniture[0].model_mirrored = true,
                3 => home.furniture[0].shininess = Some(0.8),
                4 => {
                    home.furniture[0].color = None;
                    home.furniture[0].model_mirrored = false;
                }
                5 => home.furniture[0].materials.push(sh3d_core::HomeMaterial {
                    name: models.assets[0].materials[0].name.clone(),
                    key: None,
                    color: Some(0xff449922),
                    texture: None,
                    shininess: Some(0.25),
                }),
                _ => home.furniture[0].materials.clear(),
            }
            frame.furniture_models = Arc::new(frame.furniture_models.with_cached_state(&home));
            frame.scene_key[0] += 1;
            let actual = retained
                .render_rgba(&device, &queue, &frame, [96, 96])
                .unwrap();
            assert_eq!(
                vertices,
                retained.geometry.as_ref().unwrap().vertex_buffer,
                "step {step}"
            );
            assert_eq!(
                atlas,
                retained.geometry.as_ref().unwrap()._atlas_texture,
                "step {step}"
            );
            let mut expected = frame.clone();
            expected.scene = Arc::new(
                RasterScene::furniture_instance_geometry(&frame.furniture_models, &"chair".into())
                    .unwrap(),
            );
            expected.base_furniture_models = Arc::clone(&frame.furniture_models);
            expected.base_furniture_placements = Arc::new(BTreeMap::from([(
                "chair".into(),
                frame.furniture_models.instances[0].placement,
            )]));
            let mut fresh = GpuRenderer::new_with_sample_count(&device, OFFSCREEN_FORMAT, 1);
            assert_eq!(
                actual,
                fresh
                    .render_rgba(&device, &queue, &expected, [96, 96])
                    .unwrap(),
                "step {step}"
            );
        }
        // Returning to an earlier complete snapshot must also remove any
        // intermediate state-only material edits from the retained buffers.
        frame.furniture_models = Arc::clone(&models);
        frame.scene = Arc::new((*frame.scene).clone());
        frame.scene_key[0] += 1;
        let restored = retained
            .render_rgba(&device, &queue, &frame, [96, 96])
            .unwrap();
        let mut fresh = GpuRenderer::new_with_sample_count(&device, OFFSCREEN_FORMAT, 1);
        assert_eq!(
            restored,
            fresh
                .render_rgba(&device, &queue, &frame, [96, 96])
                .unwrap()
        );
        assert_eq!(vertices, retained.geometry.as_ref().unwrap().vertex_buffer);
        assert_eq!(atlas, retained.geometry.as_ref().unwrap()._atlas_texture);
    }

    #[test]
    fn render_key_reuses_only_identical_3d_output() {
        let home = sh3d_core::Home::default();
        let mut frame = Gpu3dFrame {
            wall_view: Default::default(),
            furniture_models: Arc::default(),
            base_furniture_placements: Arc::default(),
            base_furniture_models: Arc::default(),
            scene_key: [1, 2, 3, 4, 5, 6, 7],
            scene: Arc::new(RasterScene::default()),
            graph: Arc::new(SceneGraph::from_home(&home)),
            furniture_state: Arc::new(FurnitureSceneState::default()),
            camera: RasterCamera::new(Mat4::IDENTITY, 1.0),
            drawing_mode: SceneDrawingMode::Fill,
            clear_color: Vec4::ONE,
            activity: "idle",
        };
        let original = GpuRenderKey::new(&frame, [800, 600], frame.clear_color);
        frame.activity = "3d-hover";
        assert_eq!(
            original,
            GpuRenderKey::new(&frame, [800, 600], frame.clear_color)
        );

        frame.camera.world_to_view = Mat4::from_translation(Vec3::X);
        assert_ne!(
            original,
            GpuRenderKey::new(&frame, [800, 600], frame.clear_color)
        );
        assert_ne!(
            original,
            GpuRenderKey::new(&frame, [801, 600], frame.clear_color)
        );

        frame.camera.world_to_view = Mat4::IDENTITY;
        let mut state = FurnitureSceneState::default();
        state.interaction.hovered_leaf = Some("chair".into());
        frame.furniture_state = Arc::new(state);
        assert_ne!(
            original,
            GpuRenderKey::new(&frame, [800, 600], frame.clear_color),
            "shared furniture state must redraw without changing the geometry key"
        );
        assert_eq!(frame.scene_key, [1, 2, 3, 4, 5, 6, 7]);
    }
}
