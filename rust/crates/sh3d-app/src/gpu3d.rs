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
    key: [u64; 7],
    vertex_buffer: wgpu::Buffer,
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
    scene_key: [u64; 7],
    furniture_state: u64,
    target_size: [u32; 2],
    world_to_view: [u32; 16],
    camera: [u32; 3],
    drawing_mode: u8,
    clear_color: [u32; 4],
}

impl GpuRenderKey {
    fn new(frame: &Gpu3dFrame, target_size: [u32; 2], clear_color: Vec4) -> Self {
        Self {
            scene_key: frame.scene_key,
            furniture_state: frame.furniture_state.semantic_hash64(),
            target_size,
            world_to_view: frame.camera.world_to_view.to_cols_array().map(f32::to_bits),
            camera: [
                frame.camera.horizontal_field_of_view_radians.to_bits(),
                frame.camera.near_clip_cm.to_bits(),
                frame.camera.far_clip_cm.to_bits(),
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
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct CameraUniform {
    world_to_view: [[f32; 4]; 4],
    camera_world: [f32; 4],
    ambient: [f32; 4],
    projection: [f32; 4],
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
}

#[derive(Debug)]
struct AtlasImage {
    width: u32,
    height: u32,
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
                        view_dimension: wgpu::TextureViewDimension::D2,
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
            self.geometry = Some(self.upload_geometry(device, queue, frame)?);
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
        let prepared = prepare_geometry(&frame.scene, &lighting, device.limits())?;
        let atlas_texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("sh3d GPU 3D texture atlas"),
            size: wgpu::Extent3d {
                width: prepared.atlas.width,
                height: prepared.atlas.height,
                depth_or_array_layers: 1,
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
                depth_or_array_layers: 1,
            },
        );
        let atlas_view = atlas_texture.create_view(&wgpu::TextureViewDescriptor::default());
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
            key: frame.scene_key,
            vertex_buffer: create_buffer_init(
                device,
                "sh3d GPU 3D triangle vertices",
                &nonempty_slice(&prepared.vertices, GpuVertex::zeroed()),
                wgpu::BufferUsages::VERTEX,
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
    let atlas = build_atlas(&scene.textures, limits.max_texture_dimension_2d)?;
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
    let texture_alpha = scene
        .textures
        .iter()
        .map(|texture| {
            texture
                .rgba
                .chunks_exact(4)
                .any(|pixel| pixel[3] != u8::MAX)
        })
        .collect::<Vec<_>>();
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
            opacity_texture_index: None,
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
            });
        }
        let indices = [first, first + 1, first + 2];
        let transparent =
            triangle.color.w < 1.0 || texture_index.is_some_and(|index| texture_alpha[index]);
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

fn build_atlas(textures: &[RasterTexture], max_dimension: u32) -> Result<AtlasImage, String> {
    if textures.is_empty() {
        return Ok(AtlasImage {
            width: 1,
            height: 1,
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
    let mut order = (0..textures.len()).collect::<Vec<_>>();
    order.sort_by_key(|index| std::cmp::Reverse(textures[*index].height));
    let widest = textures
        .iter()
        .map(|texture| texture.width + 2)
        .max()
        .unwrap_or(1);
    let area = textures.iter().fold(0_u64, |sum, texture| {
        sum.saturating_add(u64::from(texture.width + 2) * u64::from(texture.height + 2))
    });
    let estimate = (area as f64).sqrt().ceil() as u32;
    let mut atlas_width = widest.max(estimate).next_power_of_two().min(max_dimension);
    loop {
        if let Some((height, locations)) = shelf_pack(textures, &order, atlas_width)
            && height <= max_dimension
        {
            let atlas_height = height.max(1).next_power_of_two();
            if atlas_height <= max_dimension {
                let mut rgba = vec![0_u8; atlas_width as usize * atlas_height as usize * 4];
                for (texture, location) in textures.iter().zip(&locations) {
                    copy_texture_with_wrap_padding(texture, *location, atlas_width, &mut rgba);
                }
                return Ok(AtlasImage {
                    width: atlas_width,
                    height: atlas_height,
                    rgba,
                    locations,
                });
            }
        }
        if atlas_width >= max_dimension {
            return Err("scene textures don't fit in one GPU atlas".to_owned());
        }
        atlas_width = atlas_width.saturating_mul(2).min(max_dimension);
    }
}

fn shelf_pack(
    textures: &[RasterTexture],
    order: &[usize],
    atlas_width: u32,
) -> Option<(u32, Vec<AtlasLocation>)> {
    let mut locations = vec![AtlasLocation::default(); textures.len()];
    let mut x = 0_u32;
    let mut y = 0_u32;
    let mut row_height = 0_u32;
    for index in order {
        let texture = &textures[*index];
        let width = texture.width + 2;
        let height = texture.height + 2;
        if width > atlas_width {
            return None;
        }
        if x > 0 && x + width > atlas_width {
            y = y.saturating_add(row_height);
            x = 0;
            row_height = 0;
        }
        locations[*index] = AtlasLocation {
            origin_x: x + 1,
            origin_y: y + 1,
            width: texture.width,
            height: texture.height,
        };
        x += width;
        row_height = row_height.max(height);
    }
    Some((y.saturating_add(row_height), locations))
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
    const ATTRIBUTES: [wgpu::VertexAttribute; 10] = wgpu::vertex_attr_array![
        0 => Float32x3,
        1 => Float32x3,
        2 => Float32x2,
        3 => Float32x4,
        4 => Float32x4,
        5 => Float32x4,
        6 => Float32x4,
        7 => Float32x4,
        8 => Float32x3,
        9 => Float32x4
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
    fn oversized_geometry_is_rejected_before_wgpu_buffer_creation() {
        let error =
            checked_buffer_size::<GpuVertex>(2_089_884, 256 * 1024 * 1024, "vertices").unwrap_err();
        assert!(error.contains("292583760"), "{error}");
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
    fn render_key_reuses_only_identical_3d_output() {
        let home = sh3d_core::Home::default();
        let mut frame = Gpu3dFrame {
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
