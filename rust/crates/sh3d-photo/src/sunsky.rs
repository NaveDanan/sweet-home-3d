//! Solar position and Preetham sky model ported from Sweet Home 3D r9047's
//! `Compass`, `AbstractPhotoRenderer`, and bundled Sunflow `SunSkyLight`.

use chrono::{Datelike, LocalResult, TimeZone, Timelike, Utc};
use chrono_tz::{OffsetComponents, Tz};
use glam::Vec3;
use sh3d_core::{Camera, CameraKind, Home};
use thiserror::Error;

const TURBIDITY: f32 = 6.0;
const DAYLIGHT_ELEVATION_LIMIT: f32 = -0.075;
const SUN_DISTANCE_CM: f32 = 1_000_000.0;
const SUN_RADIUS_CM: f32 = 10_000.0;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PhotoTimeZoneResolution {
    Iana(String),
    /// Core uses `None` for Java's platform-default zone. A deterministic
    /// renderer can't infer the saving machine's zone, so UTC is used.
    UtcFallbackMissing,
    /// Java's `TimeZone.getTimeZone` silently falls back to GMT for an unknown ID.
    UtcFallbackUnknown(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct PhotoSunSky {
    pub sun_direction_world: Vec3,
    pub sun_elevation_radians: f32,
    pub sun_azimuth_radians: f32,
    pub east_direction_world: Vec3,
    pub sun_color_rgb: Vec3,
    /// Irradiance of the additional distant sphere used by `PhotoRenderer`.
    pub supplemental_sun_irradiance_rgb: Vec3,
    pub turbidity: f32,
    pub daylight: bool,
    pub atmospheric_sky: bool,
    pub sky_samples: u32,
    pub time_zone_resolution: PhotoTimeZoneResolution,
    model: PreethamSky,
}

impl PhotoSunSky {
    /// Reproduces the Java renderer's camera-time conversion, Compass solar
    /// position, observer/aerial sunsky selection, turbidity 6, 12 sky samples,
    /// and supplemental Sun power selection.
    pub fn from_home_camera(home: &Home, camera: &Camera) -> Result<Self, PhotoSunSkyError> {
        if !home.compass.latitude.is_finite()
            || !home.compass.longitude.is_finite()
            || !home.compass.north_direction.is_finite()
        {
            return Err(PhotoSunSkyError::Invalid);
        }
        let local = local_camera_time(camera.time, home.compass.time_zone.as_deref())?;
        let (elevation, azimuth) = solar_position(
            local.year,
            local.month,
            local.day,
            local.hour,
            local.minute,
            local.second,
            local.raw_offset_hours,
            local.dst_offset_hours,
            home.compass.latitude,
            home.compass.longitude,
        );
        let world_azimuth = azimuth + home.compass.north_direction - std::f32::consts::FRAC_PI_2;
        let sun_direction_world = Vec3::new(
            world_azimuth.cos() * elevation.cos(),
            elevation.sin(),
            world_azimuth.sin() * elevation.cos(),
        )
        .normalize_or_zero();
        if !sun_direction_world.is_finite() || sun_direction_world == Vec3::ZERO {
            return Err(PhotoSunSkyError::Invalid);
        }
        let east_direction_world = Vec3::new(
            home.compass.north_direction.sin(),
            0.0,
            home.compass.north_direction.cos(),
        );
        let model = PreethamSky::new(sun_direction_world, east_direction_world, TURBIDITY);
        let daylight = sun_direction_world.y > DAYLIGHT_ELEVATION_LIMIT;
        let observer = home.active_camera == CameraKind::Observer;
        let atmospheric_sky = home.environment.sky_texture.is_none() || !observer;
        let sun_color_rgb = if daylight {
            model.radiance_world(sun_direction_world).max(Vec3::ZERO)
        } else {
            Vec3::ZERO
        };
        let sun_power = if observer { 40.0 } else { 10.0 };
        let home_light = packed_rgb_bytes(home.environment.light_color);
        let sun_solid_angle = std::f32::consts::PI
            * (SUN_RADIUS_CM / SUN_DISTANCE_CM)
            * (SUN_RADIUS_CM / SUN_DISTANCE_CM);
        let supplemental_sun_irradiance_rgb =
            home_light * sun_power * sun_color_rgb.sqrt() * sun_solid_angle;
        Ok(Self {
            sun_direction_world,
            sun_elevation_radians: elevation,
            sun_azimuth_radians: azimuth,
            east_direction_world,
            sun_color_rgb,
            supplemental_sun_irradiance_rgb,
            turbidity: TURBIDITY,
            daylight,
            atmospheric_sky,
            sky_samples: if observer { 0 } else { 12 },
            time_zone_resolution: local.resolution,
            model,
        })
    }

    #[must_use]
    pub fn sky_radiance_world(&self, direction_world: Vec3) -> Vec3 {
        if self.daylight && self.atmospheric_sky {
            self.model.radiance_world(direction_world).max(Vec3::ZERO)
        } else {
            Vec3::ZERO
        }
    }

    #[must_use]
    pub fn semantic_hash64(&self) -> u64 {
        let mut hash = 0xcbf2_9ce4_8422_2325_u64;
        hash_bytes(&mut hash, b"SH3D-PHOTO-SUNSKY-v1");
        for value in self
            .sun_direction_world
            .to_array()
            .into_iter()
            .chain([self.sun_elevation_radians, self.sun_azimuth_radians])
            .chain(self.east_direction_world.to_array())
            .chain(self.sun_color_rgb.to_array())
            .chain(self.supplemental_sun_irradiance_rgb.to_array())
            .chain([self.turbidity])
        {
            hash_bytes(&mut hash, &value.to_bits().to_le_bytes());
        }
        hash_bytes(
            &mut hash,
            &[u8::from(self.daylight), u8::from(self.atmospheric_sky)],
        );
        hash_bytes(&mut hash, &self.sky_samples.to_le_bytes());
        match &self.time_zone_resolution {
            PhotoTimeZoneResolution::Iana(zone) => {
                hash_bytes(&mut hash, &[0]);
                hash_text(&mut hash, zone);
            }
            PhotoTimeZoneResolution::UtcFallbackMissing => hash_bytes(&mut hash, &[1]),
            PhotoTimeZoneResolution::UtcFallbackUnknown(zone) => {
                hash_bytes(&mut hash, &[2]);
                hash_text(&mut hash, zone);
            }
        }
        hash
    }
}

#[derive(Clone, Debug, Error, PartialEq, Eq)]
pub enum PhotoSunSkyError {
    #[error("camera time or compass solar data is invalid")]
    Invalid,
}

struct LocalCameraTime {
    year: i32,
    month: u32,
    day: u32,
    hour: u32,
    minute: u32,
    second: u32,
    raw_offset_hours: i32,
    dst_offset_hours: i32,
    resolution: PhotoTimeZoneResolution,
}

fn local_camera_time(
    camera_time_millis: i64,
    time_zone: Option<&str>,
) -> Result<LocalCameraTime, PhotoSunSkyError> {
    // Camera time stores the intended wall-clock fields in a UTC calendar.
    let wall_time = chrono::DateTime::<Utc>::from_timestamp_millis(camera_time_millis)
        .ok_or(PhotoSunSkyError::Invalid)?
        .naive_utc();
    let (offset, resolution) = match time_zone {
        Some(zone) => match zone.parse::<Tz>() {
            Ok(time_zone) => {
                let zoned = match time_zone.from_local_datetime(&wall_time) {
                    LocalResult::Single(value) => value,
                    // GregorianCalendar resolves an overlap to standard time,
                    // which is the later absolute instant.
                    LocalResult::Ambiguous(first, second) => first.max(second),
                    // Java Calendar is lenient in a DST gap. Using the offset at
                    // the corresponding UTC fields deterministically selects the
                    // post-transition side for the bundled IANA rules.
                    LocalResult::None => time_zone.from_utc_datetime(&wall_time),
                };
                (
                    Some(*zoned.offset()),
                    PhotoTimeZoneResolution::Iana(zone.into()),
                )
            }
            Err(_) => (
                None,
                PhotoTimeZoneResolution::UtcFallbackUnknown(zone.into()),
            ),
        },
        None => (None, PhotoTimeZoneResolution::UtcFallbackMissing),
    };
    let (raw_offset_hours, dst_offset_hours) = offset.map_or((0, 0), |offset| {
        // Java performs integer division separately for raw and DST offsets.
        (
            (offset.base_utc_offset().num_seconds() / 3_600) as i32,
            (offset.dst_offset().num_seconds() / 3_600) as i32,
        )
    });
    Ok(LocalCameraTime {
        year: wall_time.year(),
        month: wall_time.month(),
        day: wall_time.day(),
        hour: wall_time.hour(),
        minute: wall_time.minute(),
        second: wall_time.second(),
        raw_offset_hours,
        dst_offset_hours,
        resolution,
    })
}

#[allow(clippy::too_many_arguments)]
fn solar_position(
    mut year: i32,
    mut month: u32,
    day: u32,
    hour: u32,
    minute: u32,
    second: u32,
    raw_offset_hours: i32,
    dst_offset_hours: i32,
    latitude: f32,
    longitude: f32,
) -> (f32, f32) {
    let day_part = f64::from(day)
        + f64::from(hour) / 24.0
        + f64::from(minute) / 1_440.0
        + f64::from(second) / 86_400.0;
    if month == 1 || month == 2 {
        year -= 1;
        month += 12;
    }
    let a = year / 100;
    let b = 2 - a + a / 4;
    let mut julian_day = (365.25 * (f64::from(year) + 4_716.0)).trunc()
        + (30.6001 * f64::from(month + 1)).trunc()
        + day_part
        + f64::from(b)
        - 1_524.5;
    julian_day -= f64::from(raw_offset_hours + dst_offset_hours) / 24.0;
    julian_day -= 2_451_545.0;

    let centuries = julian_day / 36_525.0;
    let sidereal_hours =
        (24_110.548_41 + 8_640_184.812_866 * centuries + 0.093_104 * centuries.powi(2)
            - 0.000_006_2 * centuries.powi(3))
            / 3_600.0;
    let sidereal_time = (sidereal_hours / 24.0 - (sidereal_hours / 24.0).trunc()) * 24.0;
    let angle_h = 360.0 * sidereal_time / 23.9344;
    let angle_t = (f64::from(hour) - f64::from(raw_offset_hours + dst_offset_hours) - 12.0
        + f64::from(minute) / 60.0
        + f64::from(second) / 3_600.0)
        * 360.0
        / 23.9344;
    let angle = angle_h + angle_t;

    let g = 357.529 + 0.985_600_28 * julian_day;
    let q = 280.459 + 0.985_647_36 * julian_day;
    let l = q + 1.915 * g.to_radians().sin() + 0.020 * (2.0 * g).to_radians().sin();
    let e = 23.439 - 0.000_000_36 * julian_day;
    let l_radians = l.to_radians();
    let mut right_ascension = (e.to_radians().cos() * l_radians.sin() / l_radians.cos())
        .atan()
        .to_degrees()
        / 15.0;
    if l_radians.cos() < 0.0 {
        right_ascension += 12.0;
    }
    if l_radians.cos() > 0.0 && l_radians.sin() < 0.0 {
        right_ascension += 24.0;
    }
    let declination = (e.to_radians().sin() * l_radians.sin()).asin();
    let latitude = f64::from(latitude);
    let hour_angle =
        (angle - right_ascension * 15.0 + f64::from(longitude).to_degrees()).to_radians();
    let elevation = (declination.sin() * latitude.sin()
        - declination.cos() * latitude.cos() * hour_angle.cos())
    .asin();
    let mut azimuth = ((declination.sin() - latitude.sin() * elevation.sin())
        / (latitude.cos() * elevation.cos()))
    .acos();
    let sin_azimuth = declination.cos() * hour_angle.sin() / elevation.cos();
    if sin_azimuth < 0.0 {
        azimuth = std::f64::consts::TAU - azimuth;
    }
    (elevation as f32, azimuth as f32)
}

#[derive(Clone, Debug, PartialEq)]
struct PreethamSky {
    sun_direction_local: Vec3,
    basis_u_world: Vec3,
    basis_v_world: Vec3,
    sun_theta: f64,
    zenith_y_luminance: f64,
    zenith_x: f64,
    zenith_y: f64,
    perez_y_luminance: [f64; 5],
    perez_x: [f64; 5],
    perez_y: [f64; 5],
}

impl PreethamSky {
    fn new(sun_direction_world: Vec3, east_direction_world: Vec3, turbidity: f32) -> Self {
        let basis_w_world = Vec3::Y;
        let basis_u_world = east_direction_world
            .cross(basis_w_world)
            .normalize_or_zero();
        let basis_v_world = basis_w_world.cross(basis_u_world).normalize_or_zero();
        let sun_direction_local = Vec3::new(
            sun_direction_world.dot(basis_u_world),
            sun_direction_world.dot(basis_v_world),
            sun_direction_world.dot(basis_w_world),
        )
        .normalize_or_zero();
        let sun_theta = f64::from(sun_direction_local.z.clamp(-1.0, 1.0)).acos();
        let theta2 = sun_theta * sun_theta;
        let theta3 = sun_theta * theta2;
        let turbidity = f64::from(turbidity);
        let turbidity2 = turbidity * turbidity;
        let chi = (4.0 / 9.0 - turbidity / 120.0) * (std::f64::consts::PI - 2.0 * sun_theta);
        let zenith_y_luminance =
            ((4.0453 * turbidity - 4.9710) * chi.tan() - 0.2155 * turbidity + 2.4192) * 1_000.0;
        let zenith_x = (0.00165 * theta3 - 0.00374 * theta2 + 0.00208 * sun_theta) * turbidity2
            + (-0.02902 * theta3 + 0.06377 * theta2 - 0.03202 * sun_theta + 0.00394) * turbidity
            + 0.11693 * theta3
            - 0.21196 * theta2
            + 0.06052 * sun_theta
            + 0.25885;
        let zenith_y = (0.00275 * theta3 - 0.00610 * theta2 + 0.00316 * sun_theta) * turbidity2
            + (-0.04212 * theta3 + 0.08970 * theta2 - 0.04153 * sun_theta + 0.00515) * turbidity
            + 0.15346 * theta3
            - 0.26756 * theta2
            + 0.06669 * sun_theta
            + 0.26688;
        Self {
            sun_direction_local,
            basis_u_world,
            basis_v_world,
            sun_theta,
            zenith_y_luminance,
            zenith_x,
            zenith_y,
            perez_y_luminance: [
                0.17872 * turbidity - 1.46303,
                -0.35540 * turbidity + 0.42749,
                -0.02266 * turbidity + 5.32505,
                0.12064 * turbidity - 2.57705,
                -0.06696 * turbidity + 0.37027,
            ],
            perez_x: [
                -0.01925 * turbidity - 0.25922,
                -0.06651 * turbidity + 0.00081,
                -0.00041 * turbidity + 0.21247,
                -0.06409 * turbidity - 0.89887,
                -0.00325 * turbidity + 0.04517,
            ],
            perez_y: [
                -0.01669 * turbidity - 0.26078,
                -0.09495 * turbidity + 0.00921,
                -0.00792 * turbidity + 0.21023,
                -0.04405 * turbidity - 1.65369,
                -0.01092 * turbidity + 0.05291,
            ],
        }
    }

    fn radiance_world(&self, direction_world: Vec3) -> Vec3 {
        let mut direction = Vec3::new(
            direction_world.dot(self.basis_u_world),
            direction_world.dot(self.basis_v_world),
            direction_world.y,
        );
        if direction.z < 0.0 {
            return Vec3::ZERO;
        }
        direction.z = direction.z.max(0.001);
        direction = direction.normalize_or_zero();
        let theta = f64::from(direction.z.clamp(-1.0, 1.0)).acos();
        let gamma = f64::from(direction.dot(self.sun_direction_local).clamp(-1.0, 1.0)).acos();
        let x = self.perez(self.perez_x, theta, gamma, self.zenith_x);
        let y = self.perez(self.perez_y, theta, gamma, self.zenith_y);
        let luminance = self.perez(
            self.perez_y_luminance,
            theta,
            gamma,
            self.zenith_y_luminance,
        ) * 1.0e-4;
        if !x.is_finite() || !y.is_finite() || !luminance.is_finite() || y.abs() < 1.0e-12 {
            return Vec3::ZERO;
        }
        let xyz = Vec3::new(
            (x * luminance / y) as f32,
            luminance as f32,
            ((1.0 - x - y) * luminance / y) as f32,
        );
        constrain_rgb(xyz_to_linear_srgb(xyz))
    }

    fn perez(&self, coefficients: [f64; 5], theta: f64, gamma: f64, zenith: f64) -> f64 {
        let denominator = (1.0 + coefficients[0] * coefficients[1].exp())
            * (1.0
                + coefficients[2] * (coefficients[3] * self.sun_theta).exp()
                + coefficients[4] * self.sun_theta.cos().powi(2));
        let numerator = (1.0 + coefficients[0] * (coefficients[1] / theta.cos()).exp())
            * (1.0
                + coefficients[2] * (coefficients[3] * gamma).exp()
                + coefficients[4] * gamma.cos().powi(2));
        zenith * numerator / denominator
    }
}

fn xyz_to_linear_srgb(xyz: Vec3) -> Vec3 {
    Vec3::new(
        3.240_479 * xyz.x - 1.537_15 * xyz.y - 0.498_535 * xyz.z,
        -0.969_256 * xyz.x + 1.875_991 * xyz.y + 0.041_556 * xyz.z,
        0.055_648 * xyz.x - 0.204_043 * xyz.y + 1.057_311 * xyz.z,
    )
}

fn constrain_rgb(rgb: Vec3) -> Vec3 {
    rgb + Vec3::splat(-rgb.min_element().min(0.0))
}

fn packed_rgb_bytes(color: u32) -> Vec3 {
    Vec3::new(
        ((color >> 16) & 0xff) as f32,
        ((color >> 8) & 0xff) as f32,
        (color & 0xff) as f32,
    )
}

fn hash_text(hash: &mut u64, text: &str) {
    hash_bytes(hash, &(text.len() as u64).to_le_bytes());
    hash_bytes(hash, text.as_bytes());
}

fn hash_bytes(hash: &mut u64, bytes: &[u8]) {
    for byte in bytes {
        *hash = (*hash ^ u64::from(*byte)).wrapping_mul(0x0000_0100_0000_01b3);
    }
}
