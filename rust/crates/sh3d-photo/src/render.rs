use std::sync::atomic::{AtomicBool, Ordering as AtomicOrdering};

use glam::{Vec2, Vec3, Vec4};
use thiserror::Error;

use crate::scene::{
    PhotoCamera, PhotoCullFace, PhotoLens, PhotoLight, PhotoMaterial, PhotoScene, PhotoTexture,
    PhotoTriangle,
};
use crate::sunsky::PhotoSunSky;

const RAY_EPSILON_CM: f32 = 0.001;
const BVH_LEAF_TRIANGLES: usize = 8;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PhotoQuality {
    #[default]
    Low,
    High,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PhotoRenderOptions {
    pub width: u32,
    pub height: u32,
    pub quality: PhotoQuality,
    pub samples_per_pixel: u32,
    pub shadow_samples: u32,
    pub max_reflection_depth: u32,
    pub max_transmission_depth: u32,
    pub max_width: u32,
    pub max_height: u32,
    pub max_pixels: usize,
    pub max_triangles: usize,
    pub max_lights: usize,
    pub max_texture_bytes: usize,
    pub max_total_samples: u64,
}

impl PhotoRenderOptions {
    #[must_use]
    pub fn for_quality(quality: PhotoQuality) -> Self {
        match quality {
            // PhotoRenderer.properties lowQuality aa.min/max = 0/0.
            PhotoQuality::Low => Self {
                quality,
                samples_per_pixel: 1,
                shadow_samples: 1,
                ..Self::default_limits()
            },
            // highQuality max AA level 2 reaches a 4x4 pixel grid. Sunflow is
            // adaptive; this deterministic foundation evaluates the full grid.
            PhotoQuality::High => Self {
                quality,
                samples_per_pixel: 16,
                shadow_samples: 4,
                ..Self::default_limits()
            },
        }
    }

    fn default_limits() -> Self {
        Self {
            width: 640,
            height: 480,
            quality: PhotoQuality::Low,
            samples_per_pixel: 1,
            shadow_samples: 1,
            // PhotoRenderer configures Sunflow reflection depth 4 and
            // refraction depth 16.
            max_reflection_depth: 4,
            max_transmission_depth: 16,
            max_width: 8_192,
            max_height: 8_192,
            max_pixels: 33_554_432,
            max_triangles: 2_000_000,
            max_lights: 65_536,
            max_texture_bytes: 512 * 1024 * 1024,
            max_total_samples: 134_217_728,
        }
    }
}

impl Default for PhotoRenderOptions {
    fn default() -> Self {
        Self::for_quality(PhotoQuality::Low)
    }
}

#[derive(Debug, Default)]
pub struct CancellationToken(AtomicBool);

impl CancellationToken {
    pub fn cancel(&self) {
        self.0.store(true, AtomicOrdering::Release);
    }

    #[must_use]
    pub fn is_cancelled(&self) -> bool {
        self.0.load(AtomicOrdering::Acquire)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PhotoProgress {
    pub completed_rows: u32,
    pub total_rows: u32,
    pub fraction: f32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PhotoDiagnostics {
    pub primary_rays: u64,
    pub secondary_rays: u64,
    pub shadow_rays: u64,
    pub triangle_tests: u64,
    pub hits: u64,
    pub bvh_nodes: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PhotoImage {
    pub width: u32,
    pub height: u32,
    /// Top-to-bottom row-major straight-alpha sRGB RGBA8.
    pub rgba: Vec<u8>,
    pub diagnostics: PhotoDiagnostics,
}

impl PhotoImage {
    #[must_use]
    pub fn semantic_hash64(&self) -> u64 {
        self.rgba.iter().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
            (hash ^ u64::from(*byte)).wrapping_mul(0x0000_0100_0000_01b3)
        })
    }
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum PhotoError {
    #[error("photo dimensions and sampling options must be nonzero")]
    InvalidOptions,
    #[error("photo render limit exceeded: {0}")]
    Limit(&'static str),
    #[error("photo scene or camera contains invalid data")]
    InvalidScene,
    #[error("photo rendering was cancelled")]
    Cancelled,
}

/// Renders scanlines in deterministic top-to-bottom order. `progress` is
/// called after every completed row and is never called from another thread.
pub fn render(
    scene: &PhotoScene,
    camera: &PhotoCamera,
    options: &PhotoRenderOptions,
    cancellation: Option<&CancellationToken>,
    progress: impl FnMut(PhotoProgress),
) -> Result<PhotoImage, PhotoError> {
    render_internal(scene, camera, options, None, cancellation, progress)
}

/// Renders with the Java camera-time and compass-derived Sunflow sunsky model.
/// Existing [`render`] callers retain the original static scene lighting.
pub fn render_with_sun_sky(
    scene: &PhotoScene,
    camera: &PhotoCamera,
    sun_sky: &PhotoSunSky,
    options: &PhotoRenderOptions,
    cancellation: Option<&CancellationToken>,
    progress: impl FnMut(PhotoProgress),
) -> Result<PhotoImage, PhotoError> {
    render_internal(
        scene,
        camera,
        options,
        Some(sun_sky),
        cancellation,
        progress,
    )
}

fn render_internal(
    scene: &PhotoScene,
    camera: &PhotoCamera,
    options: &PhotoRenderOptions,
    sun_sky: Option<&PhotoSunSky>,
    cancellation: Option<&CancellationToken>,
    mut progress: impl FnMut(PhotoProgress),
) -> Result<PhotoImage, PhotoError> {
    validate(scene, camera, options)?;
    if let Some(sun_sky) = sun_sky {
        validate_sun_sky(sun_sky, options)?;
    }
    if cancellation.is_some_and(CancellationToken::is_cancelled) {
        return Err(PhotoError::Cancelled);
    }
    let bvh = Bvh::build(&scene.triangles);
    let pixel_count = options.width as usize * options.height as usize;
    let mut rgba = Vec::with_capacity(pixel_count * 4);
    let mut diagnostics = PhotoDiagnostics {
        bvh_nodes: bvh.node_count(),
        ..PhotoDiagnostics::default()
    };
    for y in 0..options.height {
        if cancellation.is_some_and(CancellationToken::is_cancelled) {
            return Err(PhotoError::Cancelled);
        }
        for x in 0..options.width {
            if cancellation.is_some_and(CancellationToken::is_cancelled) {
                return Err(PhotoError::Cancelled);
            }
            let mut accumulated = Vec4::ZERO;
            let mut accumulated_weight = 0.0;
            for sample in 0..options.samples_per_pixel {
                let offset = pixel_sample(sample, options.samples_per_pixel);
                let Some(ray) = camera_ray(camera, options, x, y, offset, sample) else {
                    continue;
                };
                diagnostics.primary_rays += 1;
                let weight = pixel_filter_weight(offset, options.quality);
                accumulated +=
                    trace(scene, &bvh, ray, 0, 0, options, sun_sky, &mut diagnostics) * weight;
                accumulated_weight += weight;
            }
            let color = if accumulated_weight > 0.0 {
                accumulated / accumulated_weight
            } else {
                Vec4::ZERO
            };
            rgba.extend(linear_rgba_to_bytes(color));
        }
        let completed_rows = y + 1;
        progress(PhotoProgress {
            completed_rows,
            total_rows: options.height,
            fraction: completed_rows as f32 / options.height as f32,
        });
    }
    Ok(PhotoImage {
        width: options.width,
        height: options.height,
        rgba,
        diagnostics,
    })
}

#[derive(Clone, Copy)]
struct Ray {
    origin: Vec3,
    direction: Vec3,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PhotoCameraRay {
    pub origin_world_cm: Vec3,
    pub direction_world: Vec3,
}

/// Evaluates the bundled Sunflow lens equations at bottom-up image coordinates.
/// This is exposed for zero-tolerance Java oracle fixtures.
#[must_use]
pub fn sunflow_camera_ray(
    camera: &PhotoCamera,
    image_width: u32,
    image_height: u32,
    image_x: f32,
    image_y: f32,
    lens_sample: Vec2,
) -> Option<PhotoCameraRay> {
    if image_width == 0
        || image_height == 0
        || !image_x.is_finite()
        || !image_y.is_finite()
        || !lens_sample.is_finite()
        || !camera.projection_offset.iter().all(|value| value.is_finite())
    {
        return None;
    }
    let ray = sunflow_camera_ray_internal(
        camera,
        image_width as f32,
        image_height as f32,
        image_x,
        image_y,
        lens_sample,
    )?;
    Some(PhotoCameraRay {
        origin_world_cm: ray.origin,
        direction_world: ray.direction,
    })
}

#[derive(Clone, Copy)]
struct Hit {
    triangle_index: usize,
    distance: f32,
    barycentric: Vec3,
}

#[allow(clippy::too_many_arguments)]
fn trace(
    scene: &PhotoScene,
    bvh: &Bvh,
    ray: Ray,
    reflection_depth: u32,
    transmission_depth: u32,
    options: &PhotoRenderOptions,
    sun_sky: Option<&PhotoSunSky>,
    diagnostics: &mut PhotoDiagnostics,
) -> Vec4 {
    let Some(hit) = bvh.intersect(scene, ray, RAY_EPSILON_CM, f32::INFINITY, diagnostics) else {
        return background(scene, sun_sky, ray.direction);
    };
    diagnostics.hits += 1;
    let triangle = &scene.triangles[hit.triangle_index];
    let material = &scene.materials[triangle.material_index];
    let point = ray.origin + ray.direction * hit.distance;
    let mut normal = interpolate3(
        triangle.vertices.map(|vertex| vertex.normal_world),
        hit.barycentric,
    )
    .normalize_or_zero();
    let entering = normal.dot(ray.direction) < 0.0;
    if !entering {
        normal = -normal;
    }
    let uv = interpolate2(
        triangle.vertices.map(|vertex| vertex.texture_coordinate),
        hit.barycentric,
    );
    let texel = material.texture_index.map_or(Vec4::ONE, |index| {
        sample_texture(&scene.textures[index], uv)
    });
    let diffuse = material.diffuse_rgb * texel.truncate();
    let opacity = (material.opacity * texel.w).clamp(0.0, 1.0);

    if let Some(refraction_index) = material.refraction_index {
        return trace_glass(
            scene,
            bvh,
            ray,
            point,
            normal,
            entering,
            hit.distance,
            material,
            refraction_index,
            reflection_depth,
            transmission_depth,
            options,
            sun_sky,
            diagnostics,
        );
    }

    let mut local = if material.lighting_enabled {
        material.ambient_rgb * texel.truncate() * scene.ambient_rgb
    } else {
        diffuse
    };
    if material.lighting_enabled {
        for (light_index, light) in scene.lights.iter().enumerate() {
            local += shade_light(
                scene,
                bvh,
                ray,
                point,
                normal,
                diffuse,
                material,
                *light,
                light_index,
                options,
                diagnostics,
            );
        }
        if let Some(sun_sky) = sun_sky {
            local += shade_sun_sky(
                scene,
                bvh,
                ray,
                point,
                normal,
                diffuse,
                material,
                sun_sky,
                options,
                diagnostics,
            );
        }
    }
    local = local.max(Vec3::ZERO);

    if material.reflection > 0.0 && reflection_depth < options.max_reflection_depth {
        diagnostics.secondary_rays += 1;
        let reflected = Ray {
            origin: point + normal * RAY_EPSILON_CM,
            direction: ray.direction.reflect(normal).normalize_or_zero(),
        };
        let reflection = trace(
            scene,
            bvh,
            reflected,
            reflection_depth + 1,
            transmission_depth,
            options,
            sun_sky,
            diagnostics,
        )
        .truncate();
        local = local.lerp(reflection, material.reflection.clamp(0.0, 1.0));
    }

    if opacity < 1.0 && transmission_depth < options.max_transmission_depth {
        diagnostics.secondary_rays += 1;
        let transmitted = trace(
            scene,
            bvh,
            Ray {
                origin: point + ray.direction * RAY_EPSILON_CM,
                direction: ray.direction,
            },
            reflection_depth,
            transmission_depth + 1,
            options,
            sun_sky,
            diagnostics,
        );
        let foreground = local.extend(opacity);
        return source_over(foreground, transmitted);
    }
    local.extend(1.0)
}

#[allow(clippy::too_many_arguments)]
fn trace_glass(
    scene: &PhotoScene,
    bvh: &Bvh,
    ray: Ray,
    point: Vec3,
    normal: Vec3,
    entering: bool,
    distance: f32,
    material: &PhotoMaterial,
    refraction_index: f32,
    reflection_depth: u32,
    transmission_depth: u32,
    options: &PhotoRenderOptions,
    sun_sky: Option<&PhotoSunSky>,
    diagnostics: &mut PhotoDiagnostics,
) -> Vec4 {
    let eta_incident = if entering { 1.0 } else { refraction_index };
    let eta_transmitted = if entering { refraction_index } else { 1.0 };
    let eta_ratio = eta_incident / eta_transmitted;
    let cos_incident = (-ray.direction.dot(normal)).clamp(0.0, 1.0);
    let sin_transmitted_squared = eta_ratio * eta_ratio * (1.0 - cos_incident * cos_incident);
    let mut reflected_rgb = Vec3::ZERO;
    if reflection_depth < options.max_reflection_depth {
        diagnostics.secondary_rays += 1;
        let direction = ray.direction.reflect(normal).normalize_or_zero();
        reflected_rgb = trace(
            scene,
            bvh,
            Ray {
                origin: point + direction * RAY_EPSILON_CM,
                direction,
            },
            reflection_depth + 1,
            transmission_depth,
            options,
            sun_sky,
            diagnostics,
        )
        .truncate();
    }
    if sin_transmitted_squared >= 1.0 || transmission_depth >= options.max_transmission_depth {
        return reflected_rgb.extend(1.0);
    }
    let cos_transmitted = (1.0 - sin_transmitted_squared).sqrt();
    let direction = (ray.direction * eta_ratio
        + normal * (eta_ratio * cos_incident - cos_transmitted))
        .normalize_or_zero();
    diagnostics.secondary_rays += 1;
    let mut transmitted_rgb = trace(
        scene,
        bvh,
        Ray {
            origin: point + direction * RAY_EPSILON_CM,
            direction,
        },
        reflection_depth,
        transmission_depth + 1,
        options,
        sun_sky,
        diagnostics,
    )
    .truncate();
    if !entering {
        transmitted_rgb *= (-material.absorption_rgb * distance.max(0.0)).exp();
    }
    transmitted_rgb *= material.diffuse_rgb;
    let parallel = (eta_transmitted * cos_incident - eta_incident * cos_transmitted)
        / (eta_transmitted * cos_incident + eta_incident * cos_transmitted).max(1.0e-6);
    let perpendicular = (eta_incident * cos_incident - eta_transmitted * cos_transmitted)
        / (eta_incident * cos_incident + eta_transmitted * cos_transmitted).max(1.0e-6);
    let fresnel = ((parallel * parallel + perpendicular * perpendicular) * 0.5).clamp(0.0, 1.0);
    reflected_rgb
        .lerp(transmitted_rgb, 1.0 - fresnel)
        .extend(1.0)
}

#[allow(clippy::too_many_arguments)]
fn shade_light(
    scene: &PhotoScene,
    bvh: &Bvh,
    ray: Ray,
    point: Vec3,
    normal: Vec3,
    diffuse: Vec3,
    material: &PhotoMaterial,
    light: PhotoLight,
    light_index: usize,
    options: &PhotoRenderOptions,
    diagnostics: &mut PhotoDiagnostics,
) -> Vec3 {
    let sample_count = match light {
        PhotoLight::Directional { .. } => 1,
        PhotoLight::Sphere { .. } => options.shadow_samples,
    };
    let mut sum = Vec3::ZERO;
    for sample in 0..sample_count {
        let (direction, radiance, maximum_distance) = match light {
            PhotoLight::Directional {
                color_rgb,
                direction_to_light_world,
            } => (direction_to_light_world, color_rgb, f32::INFINITY),
            PhotoLight::Sphere {
                radiance_rgb,
                center_world_cm,
                radius_cm,
            } => {
                let light_point = center_world_cm
                    + sphere_sample(sample, sample_count, light_index as u32) * radius_cm;
                let vector = light_point - point;
                let distance_squared = vector.length_squared().max(1.0);
                let distance = distance_squared.sqrt();
                (
                    vector / distance,
                    radiance_rgb * (10_000.0 / distance_squared),
                    (distance - RAY_EPSILON_CM).max(RAY_EPSILON_CM),
                )
            }
        };
        let n_dot_l = normal.dot(direction).max(0.0);
        if n_dot_l <= 0.0 {
            continue;
        }
        diagnostics.shadow_rays += 1;
        let visibility = shadow_transmittance(
            scene,
            bvh,
            Ray {
                origin: point + normal * RAY_EPSILON_CM,
                direction,
            },
            maximum_distance,
            options.max_transmission_depth,
            diagnostics,
        );
        if visibility <= 0.0 {
            continue;
        }
        let halfway = (direction - ray.direction).normalize_or_zero();
        let specular =
            material.specular_rgb * normal.dot(halfway).max(0.0).powf(material.shininess);
        sum += (diffuse * n_dot_l + specular) * radiance * visibility;
    }
    sum / sample_count as f32
}

#[allow(clippy::too_many_arguments)]
fn shade_sun_sky(
    scene: &PhotoScene,
    bvh: &Bvh,
    ray: Ray,
    point: Vec3,
    normal: Vec3,
    diffuse: Vec3,
    material: &PhotoMaterial,
    sun_sky: &PhotoSunSky,
    options: &PhotoRenderOptions,
    diagnostics: &mut PhotoDiagnostics,
) -> Vec3 {
    if !sun_sky.daylight {
        return Vec3::ZERO;
    }
    let mut sum = Vec3::ZERO;
    if sun_sky.atmospheric_sky {
        sum += shade_infinite_sample(
            scene,
            bvh,
            ray,
            point,
            normal,
            diffuse,
            material,
            sun_sky.sun_direction_world,
            sun_sky.sun_color_rgb,
            options.max_transmission_depth,
            diagnostics,
        );
    }

    // PhotoRenderer models its extra Sun as a 10,000 cm sphere one million
    // centimetres away with four samples. `PhotoSunSky` stores its integrated
    // irradiance, so each deterministic disk sample receives one quarter.
    const SUPPLEMENTAL_SAMPLES: u32 = 4;
    let (sun_tangent, sun_bitangent) = perpendicular_basis(sun_sky.sun_direction_world);
    for sample in 0..SUPPLEMENTAL_SAMPLES {
        let disk = concentric_disk_sample(sample, SUPPLEMENTAL_SAMPLES);
        let direction = (sun_sky.sun_direction_world
            + (sun_tangent * disk.x + sun_bitangent * disk.y) * 0.01)
            .normalize_or_zero();
        sum += shade_infinite_sample(
            scene,
            bvh,
            ray,
            point,
            normal,
            diffuse,
            material,
            direction,
            sun_sky.supplemental_sun_irradiance_rgb / SUPPLEMENTAL_SAMPLES as f32,
            options.max_transmission_depth,
            diagnostics,
        );
    }

    if sun_sky.atmospheric_sky && sun_sky.sky_samples > 0 {
        let (tangent, bitangent) = perpendicular_basis(normal);
        for sample in 0..sun_sky.sky_samples {
            let local = cosine_hemisphere_sample(sample, sun_sky.sky_samples);
            let direction =
                (tangent * local.x + bitangent * local.y + normal * local.z).normalize_or_zero();
            let radiance = sun_sky.sky_radiance_world(direction);
            if radiance.max_element() <= 0.0 {
                continue;
            }
            diagnostics.shadow_rays += 1;
            let visibility = shadow_transmittance(
                scene,
                bvh,
                Ray {
                    origin: point + normal * RAY_EPSILON_CM,
                    direction,
                },
                f32::INFINITY,
                options.max_transmission_depth,
                diagnostics,
            );
            if visibility <= 0.0 {
                continue;
            }
            // Cosine-weighted sampling cancels the Lambert cosine/PDF pair.
            let halfway = (direction - ray.direction).normalize_or_zero();
            let specular =
                material.specular_rgb * normal.dot(halfway).max(0.0).powf(material.shininess);
            sum += (diffuse + specular) * radiance * visibility / sun_sky.sky_samples as f32;
        }
    }
    sum
}

#[allow(clippy::too_many_arguments)]
fn shade_infinite_sample(
    scene: &PhotoScene,
    bvh: &Bvh,
    ray: Ray,
    point: Vec3,
    normal: Vec3,
    diffuse: Vec3,
    material: &PhotoMaterial,
    direction: Vec3,
    irradiance: Vec3,
    max_transmission_depth: u32,
    diagnostics: &mut PhotoDiagnostics,
) -> Vec3 {
    let n_dot_l = normal.dot(direction).max(0.0);
    if n_dot_l <= 0.0 || irradiance.max_element() <= 0.0 {
        return Vec3::ZERO;
    }
    diagnostics.shadow_rays += 1;
    let visibility = shadow_transmittance(
        scene,
        bvh,
        Ray {
            origin: point + normal * RAY_EPSILON_CM,
            direction,
        },
        f32::INFINITY,
        max_transmission_depth,
        diagnostics,
    );
    if visibility <= 0.0 {
        return Vec3::ZERO;
    }
    let halfway = (direction - ray.direction).normalize_or_zero();
    let specular = material.specular_rgb * normal.dot(halfway).max(0.0).powf(material.shininess);
    (diffuse * n_dot_l + specular) * irradiance * visibility
}

fn perpendicular_basis(normal: Vec3) -> (Vec3, Vec3) {
    let tangent = if normal.y.abs() < 0.999 {
        Vec3::Y.cross(normal)
    } else {
        Vec3::X.cross(normal)
    }
    .normalize_or_zero();
    (tangent, normal.cross(tangent).normalize_or_zero())
}

fn cosine_hemisphere_sample(sample: u32, sample_count: u32) -> Vec3 {
    let radius = ((sample as f32 + 0.5) / sample_count as f32).sqrt();
    let angle = std::f32::consts::TAU * radical_inverse(sample);
    Vec3::new(
        radius * angle.cos(),
        radius * angle.sin(),
        (1.0 - radius * radius).sqrt(),
    )
}

fn concentric_disk_sample(sample: u32, sample_count: u32) -> Vec2 {
    let radius = ((sample as f32 + 0.5) / sample_count as f32).sqrt();
    let angle = std::f32::consts::TAU * radical_inverse(sample);
    Vec2::new(radius * angle.cos(), radius * angle.sin())
}

fn shadow_transmittance(
    scene: &PhotoScene,
    bvh: &Bvh,
    mut ray: Ray,
    mut maximum_distance: f32,
    max_depth: u32,
    diagnostics: &mut PhotoDiagnostics,
) -> f32 {
    let mut transmission = 1.0;
    for _ in 0..=max_depth {
        let Some(hit) = bvh.intersect(scene, ray, RAY_EPSILON_CM, maximum_distance, diagnostics)
        else {
            break;
        };
        let triangle = &scene.triangles[hit.triangle_index];
        let material = &scene.materials[triangle.material_index];
        let uv = interpolate2(
            triangle.vertices.map(|vertex| vertex.texture_coordinate),
            hit.barycentric,
        );
        let texture_alpha = material
            .texture_index
            .map_or(1.0, |index| sample_texture(&scene.textures[index], uv).w);
        transmission *= 1.0 - material.opacity * texture_alpha;
        if transmission <= 0.001 {
            return 0.0;
        }
        let advance = hit.distance + RAY_EPSILON_CM;
        ray.origin += ray.direction * advance;
        if maximum_distance.is_finite() {
            maximum_distance -= advance;
            if maximum_distance <= RAY_EPSILON_CM {
                break;
            }
        }
    }
    transmission
}

fn background(scene: &PhotoScene, sun_sky: Option<&PhotoSunSky>, direction: Vec3) -> Vec4 {
    if let Some(sun_sky) = sun_sky
        && sun_sky.atmospheric_sky
    {
        return sun_sky.sky_radiance_world(direction).extend(1.0);
    }
    if let Some(texture_index) = scene.sky_texture_index {
        let direction = direction.normalize_or_zero();
        let u = direction.z.atan2(direction.x) / std::f32::consts::TAU - scene.sky_texture_x_offset;
        let v = direction.y.asin().abs() / std::f32::consts::FRAC_PI_2;
        let texel = sample_texture(&scene.textures[texture_index], Vec2::new(u, v));
        return source_over(texel, scene.sky_color_rgb.extend(1.0));
    }
    scene.sky_color_rgb.extend(1.0)
}

fn camera_ray(
    camera: &PhotoCamera,
    options: &PhotoRenderOptions,
    x: u32,
    y: u32,
    sample_offset: Vec2,
    sample: u32,
) -> Option<Ray> {
    let width = options.width as f32;
    let height = options.height as f32;
    let sample_x = x as f32 + sample_offset.x;
    // BucketRenderer converts top-down image rows to Sunflow's bottom-up
    // camera coordinate before invoking CameraLens.getRay.
    let sample_y = height - (y as f32 + sample_offset.y);
    sunflow_camera_ray_internal(
        camera,
        width,
        height,
        sample_x,
        sample_y,
        sample_2d_hash(x, y, sample),
    )
}

fn sunflow_camera_ray_internal(
    camera: &PhotoCamera,
    width: f32,
    height: f32,
    sample_x: f32,
    sample_y: f32,
    lens_sample: Vec2,
) -> Option<Ray> {
    let aspect = width / height;
    let tangent = (camera.horizontal_field_of_view_radians * 0.5).tan();
    let direction_camera = match camera.lens {
        PhotoLens::Pinhole | PhotoLens::ThinLens => {
            let au = tangent
                * if camera.lens == PhotoLens::ThinLens {
                    camera.focus_distance_cm
                } else {
                    1.0
                };
            let av = au / aspect;
            let du = -au + 2.0 * au * sample_x / (width - 1.0).max(1.0)
                + au * camera.projection_offset[0];
            let dv = -av + 2.0 * av * sample_y / (height - 1.0).max(1.0)
                + av * camera.projection_offset[1];
            let z = if camera.lens == PhotoLens::ThinLens {
                -camera.focus_distance_cm
            } else {
                -1.0
            };
            Vec3::new(du, dv, z)
        }
        PhotoLens::Fisheye => {
            let cx = 2.0 * sample_x / width - 1.0;
            let cy = 2.0 * sample_y / height - 1.0;
            let radius_squared = cx * cx + cy * cy;
            if radius_squared > 1.0 {
                return None;
            }
            Vec3::new(cx, cy, -(1.0 - radius_squared).sqrt())
        }
        PhotoLens::Spherical => {
            let theta = std::f32::consts::TAU * sample_x / width + std::f32::consts::FRAC_PI_2;
            let phi = std::f32::consts::PI * (height - 1.0 - sample_y) / height;
            Vec3::new(theta.cos() * phi.sin(), phi.cos(), theta.sin() * phi.sin())
        }
    };
    let mut origin_camera = Vec3::ZERO;
    let mut final_direction_camera = direction_camera;
    if camera.lens == PhotoLens::ThinLens && camera.lens_radius_cm > 0.0 {
        let lens = concentric_disk(lens_sample) * camera.lens_radius_cm;
        origin_camera = Vec3::new(lens.x, lens.y, 0.0);
        final_direction_camera = direction_camera - origin_camera;
    }
    Some(Ray {
        origin: camera.camera_to_world.transform_point3(origin_camera),
        direction: camera
            .camera_to_world
            .transform_vector3(final_direction_camera)
            .normalize_or_zero(),
    })
}

fn pixel_sample(sample: u32, count: u32) -> Vec2 {
    if count == 1 {
        return Vec2::splat(0.5);
    }
    let side = (count as f32).sqrt() as u32;
    if side * side == count {
        return Vec2::new((sample % side) as f32 + 0.5, (sample / side) as f32 + 0.5) / side as f32;
    }
    Vec2::new(
        (sample as f32 + 0.5) / count as f32,
        radical_inverse(sample) + 0.5 / count as f32,
    )
    .fract()
}

fn pixel_filter_weight(offset: Vec2, quality: PhotoQuality) -> f32 {
    match quality {
        PhotoQuality::Low => 1.0,
        PhotoQuality::High => {
            blackman_harris_1d((offset.x - 0.5) * 0.5) * blackman_harris_1d((offset.y - 0.5) * 0.5)
        }
    }
}

fn blackman_harris_1d(mut value: f32) -> f32 {
    if !(-1.0..=1.0).contains(&value) {
        return 0.0;
    }
    value = (value + 1.0) * 0.5;
    let angle = std::f32::consts::TAU * value;
    0.35875 - 0.48829 * angle.cos() + 0.14128 * (2.0 * angle).cos() - 0.01168 * (3.0 * angle).cos()
}

fn sphere_sample(sample: u32, count: u32, scramble: u32) -> Vec3 {
    if count == 1 {
        return Vec3::ZERO;
    }
    let u = (sample as f32 + 0.5) / count as f32;
    let v = (radical_inverse(sample ^ scramble) + hash_unit(scramble)).fract();
    let z = 1.0 - 2.0 * u;
    let radius = (1.0 - z * z).max(0.0).sqrt();
    let phi = std::f32::consts::TAU * v;
    Vec3::new(radius * phi.cos(), z, radius * phi.sin())
}

fn sample_2d_hash(x: u32, y: u32, sample: u32) -> Vec2 {
    let seed = x
        .wrapping_mul(0x9e37_79b9)
        .wrapping_add(y.rotate_left(16))
        .wrapping_add(sample.wrapping_mul(0x85eb_ca6b));
    Vec2::new(hash_unit(seed), hash_unit(seed ^ 0xc2b2_ae35))
}

fn hash_unit(mut value: u32) -> f32 {
    value ^= value >> 16;
    value = value.wrapping_mul(0x7feb_352d);
    value ^= value >> 15;
    value = value.wrapping_mul(0x846c_a68b);
    value ^= value >> 16;
    value as f32 / u32::MAX as f32
}

fn radical_inverse(value: u32) -> f32 {
    value.reverse_bits() as f32 * 2.328_306_4e-10
}

fn concentric_disk(sample: Vec2) -> Vec2 {
    let offset = sample * 2.0 - Vec2::ONE;
    if offset == Vec2::ZERO {
        return Vec2::ZERO;
    }
    let (radius, theta) = if offset.x.abs() > offset.y.abs() {
        (
            offset.x,
            std::f32::consts::FRAC_PI_4 * (offset.y / offset.x),
        )
    } else {
        (
            offset.y,
            std::f32::consts::FRAC_PI_2 - std::f32::consts::FRAC_PI_4 * (offset.x / offset.y),
        )
    };
    Vec2::new(theta.cos(), theta.sin()) * radius
}

fn sample_texture(texture: &PhotoTexture, coordinate: Vec2) -> Vec4 {
    let x = coordinate.x.rem_euclid(1.0) * texture.width as f32 - 0.5;
    let y = (1.0 - coordinate.y.rem_euclid(1.0)) * texture.height as f32 - 0.5;
    let x0 = x.floor() as i64;
    let y0 = y.floor() as i64;
    let x_fraction = x - x.floor();
    let y_fraction = y - y.floor();
    let top = texel(texture, x0, y0).lerp(texel(texture, x0 + 1, y0), x_fraction);
    let bottom = texel(texture, x0, y0 + 1).lerp(texel(texture, x0 + 1, y0 + 1), x_fraction);
    top.lerp(bottom, y_fraction)
}

fn texel(texture: &PhotoTexture, x: i64, y: i64) -> Vec4 {
    let x = x.rem_euclid(i64::from(texture.width)) as usize;
    let y = y.rem_euclid(i64::from(texture.height)) as usize;
    let offset = (y * texture.width as usize + x) * 4;
    Vec4::new(
        srgb_to_linear(f32::from(texture.rgba[offset]) / 255.0),
        srgb_to_linear(f32::from(texture.rgba[offset + 1]) / 255.0),
        srgb_to_linear(f32::from(texture.rgba[offset + 2]) / 255.0),
        f32::from(texture.rgba[offset + 3]) / 255.0,
    )
}

fn source_over(source: Vec4, destination: Vec4) -> Vec4 {
    let alpha = source.w + destination.w * (1.0 - source.w);
    if alpha <= 0.0 {
        return Vec4::ZERO;
    }
    ((source.truncate() * source.w + destination.truncate() * destination.w * (1.0 - source.w))
        / alpha)
        .extend(alpha)
}

fn interpolate3(values: [Vec3; 3], weights: Vec3) -> Vec3 {
    values[0] * weights.x + values[1] * weights.y + values[2] * weights.z
}

fn interpolate2(values: [Vec2; 3], weights: Vec3) -> Vec2 {
    values[0] * weights.x + values[1] * weights.y + values[2] * weights.z
}

fn linear_rgba_to_bytes(color: Vec4) -> [u8; 4] {
    [
        linear_byte(color.x),
        linear_byte(color.y),
        linear_byte(color.z),
        (color.w.clamp(0.0, 1.0) * 255.0 + 0.5) as u8,
    ]
}

fn linear_byte(value: f32) -> u8 {
    (linear_to_srgb(value.clamp(0.0, 1.0)) * 255.0 + 0.5) as u8
}

fn srgb_to_linear(value: f32) -> f32 {
    if value <= 0.040_45 {
        value / 12.92
    } else {
        ((value + 0.055) / 1.055).powf(2.4)
    }
}

fn linear_to_srgb(value: f32) -> f32 {
    if value <= 0.003_130_8 {
        value * 12.92
    } else {
        1.055 * value.powf(1.0 / 2.4) - 0.055
    }
}

fn validate(
    scene: &PhotoScene,
    camera: &PhotoCamera,
    options: &PhotoRenderOptions,
) -> Result<(), PhotoError> {
    if options.width == 0
        || options.height == 0
        || options.samples_per_pixel == 0
        || options.shadow_samples == 0
    {
        return Err(PhotoError::InvalidOptions);
    }
    if options.width > options.max_width {
        return Err(PhotoError::Limit("width"));
    }
    if options.height > options.max_height {
        return Err(PhotoError::Limit("height"));
    }
    let pixels = options.width as usize * options.height as usize;
    if pixels > options.max_pixels {
        return Err(PhotoError::Limit("pixels"));
    }
    if pixels as u64 * u64::from(options.samples_per_pixel) > options.max_total_samples {
        return Err(PhotoError::Limit("total samples"));
    }
    if scene.triangles.len() > options.max_triangles {
        return Err(PhotoError::Limit("triangles"));
    }
    if scene.lights.len() > options.max_lights {
        return Err(PhotoError::Limit("lights"));
    }
    let texture_bytes = scene
        .textures
        .iter()
        .try_fold(0_usize, |sum, texture| sum.checked_add(texture.rgba.len()));
    if texture_bytes.is_none_or(|bytes| bytes > options.max_texture_bytes) {
        return Err(PhotoError::Limit("texture bytes"));
    }
    if !camera.camera_to_world.is_finite()
        || !camera.projection_offset.iter().all(|value| value.is_finite())
        || !camera.horizontal_field_of_view_radians.is_finite()
        || !(0.0..std::f32::consts::PI).contains(&camera.horizontal_field_of_view_radians)
        || !camera.focus_distance_cm.is_finite()
        || camera.focus_distance_cm <= 0.0
        || !camera.lens_radius_cm.is_finite()
        || camera.lens_radius_cm < 0.0
    {
        return Err(PhotoError::InvalidScene);
    }
    for texture in &scene.textures {
        let expected = (texture.width as usize)
            .checked_mul(texture.height as usize)
            .and_then(|pixels| pixels.checked_mul(4));
        if texture.width == 0 || texture.height == 0 || Some(texture.rgba.len()) != expected {
            return Err(PhotoError::InvalidScene);
        }
    }
    for triangle in &scene.triangles {
        if triangle.material_index >= scene.materials.len()
            || triangle.vertices.iter().any(|vertex| {
                !vertex.position_world_cm.is_finite()
                    || !vertex.normal_world.is_finite()
                    || !vertex.texture_coordinate.is_finite()
            })
        {
            return Err(PhotoError::InvalidScene);
        }
    }
    for material in &scene.materials {
        if !material.diffuse_rgb.is_finite()
            || !material.ambient_rgb.is_finite()
            || !material.specular_rgb.is_finite()
            || !material.shininess.is_finite()
            || !material.opacity.is_finite()
            || !material.reflection.is_finite()
            || material
                .refraction_index
                .is_some_and(|eta| !eta.is_finite() || eta <= 1.0)
            || !material.absorption_rgb.is_finite()
            || material.absorption_rgb.min_element() < 0.0
            || material
                .texture_index
                .is_some_and(|index| index >= scene.textures.len())
        {
            return Err(PhotoError::InvalidScene);
        }
    }
    if !scene.ambient_rgb.is_finite() || !scene.sky_color_rgb.is_finite() {
        return Err(PhotoError::InvalidScene);
    }
    Ok(())
}

fn validate_sun_sky(sun_sky: &PhotoSunSky, options: &PhotoRenderOptions) -> Result<(), PhotoError> {
    if !sun_sky.sun_direction_world.is_finite()
        || sun_sky.sun_direction_world.length_squared() <= f32::EPSILON
        || !sun_sky.sun_elevation_radians.is_finite()
        || !sun_sky.sun_azimuth_radians.is_finite()
        || !sun_sky.east_direction_world.is_finite()
        || !sun_sky.sun_color_rgb.is_finite()
        || !sun_sky.supplemental_sun_irradiance_rgb.is_finite()
        || !sun_sky.turbidity.is_finite()
        || sun_sky.turbidity <= 0.0
    {
        return Err(PhotoError::InvalidScene);
    }
    if sun_sky.sky_samples > 4_096 {
        return Err(PhotoError::Limit("sunsky samples"));
    }
    let sunsky_samples = if sun_sky.daylight {
        u64::from(sun_sky.sky_samples) + 4 + u64::from(sun_sky.atmospheric_sky)
    } else {
        0
    };
    let pixels = u64::from(options.width) * u64::from(options.height);
    let total = pixels
        .checked_mul(u64::from(options.samples_per_pixel))
        .and_then(|samples| samples.checked_mul(1 + sunsky_samples));
    if total.is_none_or(|samples| samples > options.max_total_samples) {
        return Err(PhotoError::Limit("total samples"));
    }
    Ok(())
}

#[derive(Clone, Copy)]
struct Bounds {
    minimum: Vec3,
    maximum: Vec3,
}

impl Bounds {
    fn empty() -> Self {
        Self {
            minimum: Vec3::splat(f32::INFINITY),
            maximum: Vec3::splat(f32::NEG_INFINITY),
        }
    }

    fn triangle(triangle: &PhotoTriangle) -> Self {
        triangle
            .vertices
            .iter()
            .fold(Self::empty(), |mut bounds, vertex| {
                bounds.minimum = bounds.minimum.min(vertex.position_world_cm);
                bounds.maximum = bounds.maximum.max(vertex.position_world_cm);
                bounds
            })
    }

    fn union(self, other: Self) -> Self {
        Self {
            minimum: self.minimum.min(other.minimum),
            maximum: self.maximum.max(other.maximum),
        }
    }

    fn centroid(self) -> Vec3 {
        (self.minimum + self.maximum) * 0.5
    }

    fn intersects(self, ray: Ray, mut minimum: f32, mut maximum: f32) -> bool {
        for axis in 0..3 {
            if ray.direction[axis].abs() <= f32::EPSILON {
                if ray.origin[axis] < self.minimum[axis] || ray.origin[axis] > self.maximum[axis] {
                    return false;
                }
                continue;
            }
            let inverse = 1.0 / ray.direction[axis];
            let mut near = (self.minimum[axis] - ray.origin[axis]) * inverse;
            let mut far = (self.maximum[axis] - ray.origin[axis]) * inverse;
            if inverse < 0.0 {
                std::mem::swap(&mut near, &mut far);
            }
            minimum = minimum.max(near);
            maximum = maximum.min(far);
            if maximum < minimum {
                return false;
            }
        }
        true
    }
}

enum BvhNode {
    Leaf {
        bounds: Bounds,
        triangles: Vec<usize>,
    },
    Branch {
        bounds: Bounds,
        left: Box<BvhNode>,
        right: Box<BvhNode>,
    },
}

struct Bvh {
    root: Option<BvhNode>,
}

impl Bvh {
    fn build(triangles: &[PhotoTriangle]) -> Self {
        let indices = (0..triangles.len()).collect::<Vec<_>>();
        Self {
            root: (!indices.is_empty()).then(|| BvhNode::build(triangles, indices)),
        }
    }

    fn node_count(&self) -> usize {
        self.root.as_ref().map_or(0, BvhNode::node_count)
    }

    fn intersect(
        &self,
        scene: &PhotoScene,
        ray: Ray,
        minimum: f32,
        maximum: f32,
        diagnostics: &mut PhotoDiagnostics,
    ) -> Option<Hit> {
        self.root
            .as_ref()?
            .intersect(scene, ray, minimum, maximum, None, diagnostics)
    }
}

impl BvhNode {
    fn build(triangles: &[PhotoTriangle], mut indices: Vec<usize>) -> Self {
        let bounds = indices.iter().fold(Bounds::empty(), |bounds, index| {
            bounds.union(Bounds::triangle(&triangles[*index]))
        });
        if indices.len() <= BVH_LEAF_TRIANGLES {
            return Self::Leaf {
                bounds,
                triangles: indices,
            };
        }
        let size = bounds.maximum - bounds.minimum;
        let axis = if size.x >= size.y && size.x >= size.z {
            0
        } else if size.y >= size.z {
            1
        } else {
            2
        };
        indices.sort_by(|left, right| {
            Bounds::triangle(&triangles[*left]).centroid()[axis]
                .total_cmp(&Bounds::triangle(&triangles[*right]).centroid()[axis])
                .then_with(|| triangles[*left].key.cmp(&triangles[*right].key))
        });
        let right = indices.split_off(indices.len() / 2);
        Self::Branch {
            bounds,
            left: Box::new(Self::build(triangles, indices)),
            right: Box::new(Self::build(triangles, right)),
        }
    }

    fn node_count(&self) -> usize {
        match self {
            Self::Leaf { .. } => 1,
            Self::Branch { left, right, .. } => 1 + left.node_count() + right.node_count(),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn intersect(
        &self,
        scene: &PhotoScene,
        ray: Ray,
        minimum: f32,
        maximum: f32,
        mut nearest: Option<Hit>,
        diagnostics: &mut PhotoDiagnostics,
    ) -> Option<Hit> {
        let bounds = match self {
            Self::Leaf { bounds, .. } | Self::Branch { bounds, .. } => *bounds,
        };
        let nearest_distance = nearest.map_or(maximum, |hit| hit.distance.min(maximum));
        if !bounds.intersects(ray, minimum, nearest_distance) {
            return nearest;
        }
        match self {
            Self::Leaf { triangles, .. } => {
                for triangle_index in triangles {
                    diagnostics.triangle_tests += 1;
                    if let Some(hit) = intersect_triangle(
                        &scene.triangles[*triangle_index],
                        *triangle_index,
                        ray,
                        minimum,
                        nearest.map_or(maximum, |hit| hit.distance.min(maximum)),
                    ) && nearest.is_none_or(|current| {
                        hit.distance < current.distance
                            || hit.distance == current.distance
                                && scene.triangles[hit.triangle_index].key
                                    < scene.triangles[current.triangle_index].key
                    }) {
                        nearest = Some(hit);
                    }
                }
                nearest
            }
            Self::Branch { left, right, .. } => {
                nearest = left.intersect(scene, ray, minimum, maximum, nearest, diagnostics);
                right.intersect(scene, ray, minimum, maximum, nearest, diagnostics)
            }
        }
    }
}

fn intersect_triangle(
    triangle: &PhotoTriangle,
    triangle_index: usize,
    ray: Ray,
    minimum: f32,
    maximum: f32,
) -> Option<Hit> {
    let edge1 = triangle.vertices[1].position_world_cm - triangle.vertices[0].position_world_cm;
    let edge2 = triangle.vertices[2].position_world_cm - triangle.vertices[0].position_world_cm;
    let geometric_normal = edge1.cross(edge2);
    let front_facing = geometric_normal.dot(ray.direction) < 0.0;
    if triangle.cull_face == PhotoCullFace::Back && !front_facing
        || triangle.cull_face == PhotoCullFace::Front && front_facing
    {
        return None;
    }
    let cross = ray.direction.cross(edge2);
    let determinant = edge1.dot(cross);
    if determinant.abs() <= 1.0e-8 {
        return None;
    }
    let inverse = 1.0 / determinant;
    let offset = ray.origin - triangle.vertices[0].position_world_cm;
    let u = offset.dot(cross) * inverse;
    if !(0.0..=1.0).contains(&u) {
        return None;
    }
    let cross_offset = offset.cross(edge1);
    let v = ray.direction.dot(cross_offset) * inverse;
    if v < 0.0 || u + v > 1.0 {
        return None;
    }
    let distance = edge2.dot(cross_offset) * inverse;
    (distance >= minimum && distance <= maximum).then_some(Hit {
        triangle_index,
        distance,
        barycentric: Vec3::new(1.0 - u - v, u, v),
    })
}
