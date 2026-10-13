//! Camera sampling ported from `VideoPanel.getVideoFramesPath` at r9047.

use glam::{Mat4, Vec3};
use sh3d_core::{Camera, CameraLens, Home};
use sh3d_photo::{PhotoCamera, PhotoLens};
use thiserror::Error;

#[derive(Clone, Debug, PartialEq)]
pub struct VideoFrameCamera(pub Camera);

impl VideoFrameCamera {
    #[must_use]
    pub fn photo_camera(&self) -> PhotoCamera {
        let camera = &self.0;
        let pitch = if camera.lens == CameraLens::Spherical {
            0.0
        } else {
            camera.pitch
        };
        PhotoCamera {
            camera_to_world: Mat4::from_translation(Vec3::new(camera.x, camera.z, camera.y))
                * Mat4::from_rotation_y(-camera.yaw + std::f32::consts::PI)
                * Mat4::from_rotation_x(-pitch),
            horizontal_field_of_view_radians: camera.field_of_view,
            projection_offset: camera.projection_offset(),
            lens: match camera.lens {
                CameraLens::Pinhole => PhotoLens::Pinhole,
                CameraLens::Normal => PhotoLens::ThinLens,
                CameraLens::Fisheye => PhotoLens::Fisheye,
                CameraLens::Spherical => PhotoLens::Spherical,
            },
            focus_distance_cm: 250.0,
            lens_radius_cm: 1.0,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct VideoPath {
    pub frames: Vec<VideoFrameCamera>,
    pub frame_rate: u32,
}

impl VideoPath {
    pub fn from_home(home: &Home, max_frames: usize) -> Result<Self, VideoPathError> {
        interpolate_camera_path(
            &home.environment.camera_path,
            VideoPathOptions {
                speed_meters_per_second: home.environment.video_speed,
                frame_rate: home.environment.video_frame_rate,
                max_frames,
            },
        )
    }

    #[must_use]
    pub fn duration_seconds(&self) -> f64 {
        self.frames.len() as f64 / f64::from(self.frame_rate)
    }

    #[must_use]
    pub fn semantic_hash64(&self) -> u64 {
        let mut hash = 0xcbf2_9ce4_8422_2325_u64;
        hash_bytes(&mut hash, b"SH3D-VIDEO-PATH-v1");
        hash_bytes(&mut hash, &self.frame_rate.to_le_bytes());
        hash_bytes(&mut hash, &(self.frames.len() as u64).to_le_bytes());
        for frame in &self.frames {
            let camera = &frame.0;
            for value in [
                camera.x,
                camera.y,
                camera.z,
                camera.yaw,
                camera.pitch,
                camera.field_of_view,
            ] {
                hash_bytes(&mut hash, &value.to_bits().to_le_bytes());
            }
            hash_bytes(&mut hash, &camera.time.to_le_bytes());
            if camera.projection_offset() != [0.0; 2] {
                hash_bytes(&mut hash, b"projection-offset");
                for value in camera.projection_offset() {
                    hash_bytes(&mut hash, &value.to_bits().to_le_bytes());
                }
            }
            hash_bytes(
                &mut hash,
                &[match camera.lens {
                    CameraLens::Pinhole => 0,
                    CameraLens::Normal => 1,
                    CameraLens::Fisheye => 2,
                    CameraLens::Spherical => 3,
                }],
            );
        }
        hash
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VideoPathOptions {
    pub speed_meters_per_second: f32,
    pub frame_rate: u32,
    pub max_frames: usize,
}

impl Default for VideoPathOptions {
    fn default() -> Self {
        Self {
            speed_meters_per_second: 2_400.0 / 3_600.0,
            frame_rate: 25,
            max_frames: 1_000_000,
        }
    }
}

#[derive(Clone, Debug, Error, PartialEq, Eq)]
pub enum VideoPathError {
    #[error("camera path needs at least one camera")]
    Empty,
    #[error("video speed, frame rate, or camera data is invalid")]
    Invalid,
    #[error("camera path exceeds the configured frame limit")]
    FrameLimit,
}

pub fn interpolate_camera_path(
    cameras: &[Camera],
    options: VideoPathOptions,
) -> Result<VideoPath, VideoPathError> {
    let first = cameras.first().ok_or(VideoPathError::Empty)?;
    if !options.speed_meters_per_second.is_finite()
        || options.speed_meters_per_second <= 0.0
        || options.frame_rate == 0
        || options.frame_rate > 1_000
        || options.max_frames == 0
        || cameras.iter().any(|camera| !camera_is_finite(camera))
    {
        return Err(VideoPathError::Invalid);
    }
    let move_distance_per_frame =
        options.speed_meters_per_second * 100.0 / options.frame_rate as f32;
    let move_angle_per_frame =
        std::f32::consts::PI / 120.0 * 30.0 * options.speed_meters_per_second
            / options.frame_rate as f32;
    // The Java operands are integers before assignment to float.
    let elapsed_time_per_frame = ((345_600 / options.frame_rate) * 25) as f32;
    if elapsed_time_per_frame <= 0.0 {
        return Err(VideoPathError::Invalid);
    }

    let mut frames = Vec::with_capacity(cameras.len());
    frames.push(VideoFrameCamera(first.clone()));
    let mut previous = first;
    for target in &cameras[1..] {
        let distance = Vec3::new(
            target.x - previous.x,
            target.y - previous.y,
            target.z - previous.z,
        )
        .length();
        let previous_offset = previous.projection_offset();
        let target_offset = target.projection_offset();
        let frame_count = (distance / move_distance_per_frame)
            .max((target.yaw - previous.yaw).abs() / move_angle_per_frame)
            .max((target.pitch - previous.pitch).abs() / move_angle_per_frame)
            .max((target.field_of_view - previous.field_of_view).abs() / move_angle_per_frame)
            .max((target_offset[0] - previous_offset[0]).abs() / move_angle_per_frame)
            .max((target_offset[1] - previous_offset[1]).abs() / move_angle_per_frame)
            .max((target.time - previous.time).unsigned_abs() as f32 / elapsed_time_per_frame)
            as usize;
        if frames
            .len()
            .checked_add(frame_count)
            .is_none_or(|count| count > options.max_frames)
        {
            return Err(VideoPathError::FrameLimit);
        }
        if frame_count > 0 {
            let divisor = frame_count as f32;
            let delta_x = (target.x - previous.x) / divisor;
            let delta_y = (target.y - previous.y) / divisor;
            let delta_z = (target.z - previous.z) / divisor;
            let delta_yaw = (target.yaw - previous.yaw) / divisor;
            let delta_pitch = (target.pitch - previous.pitch) / divisor;
            let delta_fov = (target.field_of_view - previous.field_of_view) / divisor;
            let delta_time = java_round((target.time - previous.time) as f64 / frame_count as f64);
            for step in 1..=frame_count {
                let step_f32 = step as f32;
                let mut camera = target.clone();
                camera.x = previous.x + delta_x * step_f32;
                camera.y = previous.y + delta_y * step_f32;
                camera.z = previous.z + delta_z * step_f32;
                camera.yaw = previous.yaw + delta_yaw * step_f32;
                camera.pitch = previous.pitch + delta_pitch * step_f32;
                camera.field_of_view = previous.field_of_view + delta_fov * step_f32;
                camera.set_projection_offset(std::array::from_fn(|axis| {
                    previous_offset[axis]
                        + (target_offset[axis] - previous_offset[axis]) * step_f32 / divisor
                })).expect("camera projection offsets remain finite during interpolation");
                camera.time = previous.time + delta_time.saturating_mul(step as i64);
                camera.lens = CameraLens::Pinhole;
                frames.push(VideoFrameCamera(camera));
            }
        }
        previous = target;
    }
    Ok(VideoPath {
        frames,
        frame_rate: options.frame_rate,
    })
}

fn java_round(value: f64) -> i64 {
    (value + 0.5).floor() as i64
}

fn camera_is_finite(camera: &Camera) -> bool {
    [
        camera.x,
        camera.y,
        camera.z,
        camera.yaw,
        camera.pitch,
        camera.field_of_view,
    ]
    .into_iter()
    .all(f32::is_finite)
}

fn hash_bytes(hash: &mut u64, bytes: &[u8]) {
    for byte in bytes {
        *hash = (*hash ^ u64::from(*byte)).wrapping_mul(0x0000_0100_0000_01b3);
    }
}
