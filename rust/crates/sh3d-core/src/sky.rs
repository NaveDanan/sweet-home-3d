//! Versioned sky authoring stored in environment properties for Java compatibility.
use crate::{Home, HomeEnvironment, PropertyValue};
use chrono::{LocalResult, TimeZone};
use serde::{Deserialize, Serialize};

pub const SKY_SETTINGS_PROPERTY: &str = "sh3d.sky.v1";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SkyWeather {
    Clear,
    #[default]
    Fair,
    Overcast,
    Haze,
    Storm,
}

impl SkyWeather {
    pub const ALL: [Self; 5] = [
        Self::Clear,
        Self::Fair,
        Self::Overcast,
        Self::Haze,
        Self::Storm,
    ];
    pub fn label(self) -> &'static str {
        match self {
            Self::Clear => "Clear sky",
            Self::Fair => "Fair weather",
            Self::Overcast => "Overcast",
            Self::Haze => "Hazy sky",
            Self::Storm => "Storm clouds",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SkySettings {
    pub enabled: bool,
    pub weather: SkyWeather,
    /// Fraction of cloud-covered sky; weather sets this when a preset is selected.
    pub cloud_coverage: f32,
    pub cloud_density: f32,
    pub cloud_base_km: f32,
    pub cloud_thickness_km: f32,
    pub wind_speed_mps: f32,
    /// Direction of travel clockwise from Home north, not meteorological origin.
    pub wind_direction_degrees: f32,
    pub haze: f32,
    /// Simulated solar seconds per elapsed second; zero locks the solar time.
    pub daylight_speed: f32,
    /// UTC; None follows the active camera's date and time.
    pub time_epoch_millis: Option<i64>,
}

impl Default for SkySettings {
    fn default() -> Self {
        Self {
            enabled: false,
            weather: SkyWeather::Fair,
            cloud_coverage: 0.42,
            cloud_density: 0.7,
            cloud_base_km: 1.4,
            cloud_thickness_km: 2.5,
            wind_speed_mps: 8.0,
            wind_direction_degrees: 75.0,
            haze: 0.2,
            daylight_speed: 0.0,
            time_epoch_millis: None,
        }
    }
}

impl SkySettings {
    pub fn select_weather(&mut self, weather: SkyWeather) {
        self.weather = weather;
        let (coverage, density, base, thickness, haze) = match weather {
            SkyWeather::Clear => (0.0, 0.3, 2.0, 1.0, 0.08),
            SkyWeather::Fair => (0.42, 0.7, 1.4, 2.5, 0.2),
            SkyWeather::Overcast => (0.96, 1.15, 0.8, 2.0, 0.45),
            SkyWeather::Haze => (0.18, 0.45, 2.0, 1.2, 0.85),
            SkyWeather::Storm => (0.99, 1.8, 0.65, 4.5, 0.6),
        };
        self.cloud_coverage = coverage;
        self.cloud_density = density;
        self.cloud_base_km = base;
        self.cloud_thickness_km = thickness;
        self.haze = haze;
    }

    pub fn validate(&self) -> Result<(), String> {
        for (name, value, min, max) in [
            ("Cloud coverage", self.cloud_coverage, 0.0, 1.0),
            ("Cloud density", self.cloud_density, 0.0, 2.0),
            ("Cloud base", self.cloud_base_km, 0.3, 8.0),
            ("Cloud thickness", self.cloud_thickness_km, 0.2, 8.0),
            ("Wind speed", self.wind_speed_mps, 0.0, 80.0),
            ("Wind direction", self.wind_direction_degrees, 0.0, 360.0),
            ("Haze", self.haze, 0.0, 1.0),
            ("Daylight speed", self.daylight_speed, 0.0, 3600.0),
        ] {
            if !value.is_finite() || !(min..=max).contains(&value) {
                return Err(format!("{name} must be between {min} and {max}"));
            }
        }
        if self
            .time_epoch_millis
            .is_some_and(|t| !(-2_208_988_800_000..=4_133_980_799_999).contains(&t))
        {
            return Err("Sky time must be within 1900 through 2100".into());
        }
        Ok(())
    }
}

impl HomeEnvironment {
    pub fn sky_settings(&self) -> Result<SkySettings, String> {
        let settings: SkySettings = match self.properties.get(SKY_SETTINGS_PROPERTY) {
            None => return Ok(SkySettings::default()),
            Some(PropertyValue::String(value)) => {
                serde_json::from_str(value).map_err(|e| e.to_string())?
            }
            _ => return Err("Sky settings must be JSON text".into()),
        };
        settings.validate()?;
        Ok(settings)
    }
    pub fn set_sky_settings(&mut self, settings: &SkySettings) -> Result<(), String> {
        settings.validate()?;
        let json = serde_json::to_string(settings).map_err(|e| e.to_string())?;
        self.properties
            .insert(SKY_SETTINGS_PROPERTY.into(), PropertyValue::String(json));
        Ok(())
    }
}

/// Complete renderer input. A scene owns location and solar clock, not house geometry.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SkySimulation {
    pub settings: SkySettings,
    pub latitude_degrees: f64,
    pub longitude_degrees: f64,
    pub north_degrees: f64,
    pub time_epoch_millis: i64,
}

impl SkySimulation {
    pub fn from_home(home: &Home) -> Option<Self> {
        let settings = home.environment.sky_settings().ok()?;
        if !settings.enabled {
            return None;
        }
        let camera = match home.active_camera {
            crate::CameraKind::Top => &home.top_camera,
            _ => &home.observer_camera,
        };
        let value = Self {
            time_epoch_millis: settings
                .time_epoch_millis
                .unwrap_or_else(|| camera_sky_utc(camera.time, home.compass.time_zone.as_deref())),
            settings,
            latitude_degrees: f64::from(home.compass.latitude.to_degrees()),
            longitude_degrees: f64::from(home.compass.longitude.to_degrees()),
            north_degrees: f64::from(home.compass.north_direction.to_degrees()),
        };
        value.validate().ok()?;
        Some(value)
    }
    pub fn validate(&self) -> Result<(), String> {
        self.settings.validate()?;
        if !self.settings.enabled {
            return Err("A published sky simulation must be enabled".into());
        }
        if !self.latitude_degrees.is_finite()
            || self.latitude_degrees.abs() > 90.0
            || !self.longitude_degrees.is_finite()
            || self.longitude_degrees.abs() > 180.0
            || !self.north_degrees.is_finite()
            || !(-2_208_988_800_000..=4_133_980_799_999).contains(&self.time_epoch_millis)
        {
            return Err("Sky location or time is invalid".into());
        }
        Ok(())
    }
}

/// Camera time contains local wall-clock fields in a UTC calendar, as in Java.
/// Explicit sky time is already UTC and does not pass through this conversion.
pub fn camera_sky_utc(wall_epoch_millis: i64, zone: Option<&str>) -> i64 {
    let Some(time) = chrono::DateTime::from_timestamp_millis(wall_epoch_millis) else {
        return wall_epoch_millis;
    };
    let Some(zone) = zone.and_then(|s| s.parse::<chrono_tz::Tz>().ok()) else {
        return wall_epoch_millis;
    };
    match zone.from_local_datetime(&time.naive_utc()) {
        LocalResult::Single(value) => value.timestamp_millis(),
        LocalResult::Ambiguous(first, second) => first.max(second).timestamp_millis(),
        // The lenient Java-calendar rule uses the post-transition offset in a gap.
        LocalResult::None => {
            let offset = zone.offset_from_utc_datetime(&time.naive_utc());
            use chrono::Offset;
            wall_epoch_millis - i64::from(offset.fix().local_minus_utc()) * 1000
        }
    }
}

/// Local calendar fields, encoded like camera time. Unknown zones fall back to UTC.
pub fn sky_local_time(utc_millis: i64, zone: Option<&str>) -> i64 {
    let Some(time) = chrono::DateTime::from_timestamp_millis(utc_millis) else { return utc_millis; };
    zone.and_then(|name| name.parse::<chrono_tz::Tz>().ok())
        .map(|zone| time.with_timezone(&zone).naive_local().and_utc().timestamp_millis())
        .unwrap_or(utc_millis)
}

#[derive(Clone, Copy, Debug)]
pub enum SkyTimePreset { Dawn, Day, Sunset, Night }

/// Solar elevation shared with the native sky's NOAA ephemeris, for time presets.
pub fn solar_elevation_sine(epoch_millis: i64, latitude: f64, longitude: f64) -> f64 {
    let seconds = epoch_millis as f64 / 1000.0;
    let t = (seconds / 86400.0 + 2440587.5 - 2451545.0) / 36525.0;
    let l = (280.46646 + t * (36000.76983 + t * 0.0003032)).rem_euclid(360.0).to_radians();
    let m = (357.52911 + t * (35999.05029 - 0.0001537 * t)).to_radians();
    let e = 0.016708634 - t * (0.000042037 + 0.0000001267 * t);
    let c = m.sin() * (1.914602 - t * (0.004817 + 0.000014 * t))
        + (2.0 * m).sin() * (0.019993 - 0.000101 * t) + (3.0 * m).sin() * 0.000289;
    let omega = (125.04 - 1934.136 * t).to_radians();
    let lambda = l + (c - 0.00569 - 0.00478 * omega.sin()).to_radians();
    let obliquity = (23.0 + (26.0 + (21.448 - t * (46.815 + t * (0.00059 - t * 0.001813))) / 60.0) / 60.0
        + 0.00256 * omega.cos()).to_radians();
    let declination = (obliquity.sin() * lambda.sin()).asin();
    let y = (obliquity * 0.5).tan().powi(2);
    let eq_minutes = 4.0 * (y * (2.0 * l).sin() - 2.0 * e * m.sin()
        + 4.0 * e * y * m.sin() * (2.0 * l).cos() - 0.5 * y * y * (4.0 * l).sin()
        - 1.25 * e * e * (2.0 * m).sin()).to_degrees();
    let hour = ((seconds / 60.0 + eq_minutes + 4.0 * longitude).rem_euclid(1440.0) / 4.0 - 180.0).to_radians();
    let lat = latitude.to_radians();
    lat.sin() * declination.sin() + lat.cos() * declination.cos() * hour.cos()
}

/// Dawn/sunset select a low, visible sun (3 degrees), accounting for season and location.
/// Polar dates without a crossing return None rather than inventing a sunset.
pub fn sky_preset_time(reference_millis: i64, latitude: f64, longitude: f64, preset: SkyTimePreset) -> Option<i64> {
    if !latitude.is_finite() || latitude.abs() > 90.0 || !longitude.is_finite() || longitude.abs() > 180.0 { return None; }
    let day = chrono::DateTime::from_timestamp_millis(reference_millis)?.date_naive()
        .and_hms_opt(0, 0, 0)?.and_utc().timestamp_millis();
    let approximate_noon = day + 43_200_000 - (longitude * 240_000.0) as i64;
    let noon = (-36..=36).map(|step| approximate_noon + step * 60_000)
        .max_by(|a, b| solar_elevation_sine(*a, latitude, longitude).total_cmp(&solar_elevation_sine(*b, latitude, longitude)))?;
    let (mut low, mut high, rising) = match preset {
        SkyTimePreset::Day => return Some(noon),
        SkyTimePreset::Night => return Some(noon + 43_200_000),
        SkyTimePreset::Dawn => (noon - 43_200_000, noon, true),
        SkyTimePreset::Sunset => (noon, noon + 43_200_000, false),
    };
    let target = 3.0_f64.to_radians().sin();
    let start = solar_elevation_sine(low, latitude, longitude) - target;
    let end = solar_elevation_sine(high, latitude, longitude) - target;
    if start * end > 0.0 { return None; }
    for _ in 0..25 {
        let middle = low + (high - low) / 2;
        if (solar_elevation_sine(middle, latitude, longitude) < target) == rising { low = middle; } else { high = middle; }
    }
    Some(low + (high - low) / 2)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn time_presets_follow_season_location_and_compass_zone() {
        let reference = chrono::NaiveDate::from_ymd_opt(2026, 7, 1).unwrap().and_hms_opt(10, 0, 0).unwrap().and_utc().timestamp_millis();
        let sunset = sky_preset_time(reference, 32.0, 35.0, SkyTimePreset::Sunset).unwrap();
        assert!((solar_elevation_sine(sunset, 32.0, 35.0).asin().to_degrees() - 3.0).abs() < 0.01);
        let day = sky_preset_time(reference, 32.0, 35.0, SkyTimePreset::Day).unwrap();
        let night = sky_preset_time(reference, 32.0, 35.0, SkyTimePreset::Night).unwrap();
        assert!(solar_elevation_sine(day, 32.0, 35.0) > 0.95);
        assert!(solar_elevation_sine(night, 32.0, 35.0) < -0.5);
        assert_eq!(camera_sky_utc(sky_local_time(sunset, Some("Asia/Jerusalem")), Some("Asia/Jerusalem")), sunset);
        assert!(sky_preset_time(reference, 85.0, 0.0, SkyTimePreset::Sunset).is_none());
    }
    #[test]
    fn sky_property_roundtrip_and_reject_before_mutation() {
        let mut environment = HomeEnvironment::default();
        assert!(!environment.sky_settings().unwrap().enabled);
        let mut settings = SkySettings {
            enabled: true,
            ..Default::default()
        };
        settings.select_weather(SkyWeather::Storm);
        environment.set_sky_settings(&settings).unwrap();
        assert_eq!(environment.sky_settings().unwrap(), settings);
        let before = environment.clone();
        settings.wind_speed_mps = f32::NAN;
        assert!(environment.set_sky_settings(&settings).is_err());
        assert_eq!(environment, before);
    }
    #[test]
    fn presets_are_bounded_and_camera_time_is_preserved() {
        let mut home = Home::default();
        assert_eq!(SkySimulation::from_home(&home), None);
        for weather in SkyWeather::ALL {
            let mut settings = SkySettings {
                enabled: true,
                ..Default::default()
            };
            settings.select_weather(weather);
            home.environment.set_sky_settings(&settings).unwrap();
            let sky = SkySimulation::from_home(&home).unwrap();
            assert_eq!(sky.time_epoch_millis, home.top_camera.time);
            assert!(sky.validate().is_ok());
        }
    }
    #[test]
    fn camera_wall_clock_uses_compass_zone_and_dst() {
        let wall = chrono::NaiveDate::from_ymd_opt(2026, 7, 1)
            .unwrap()
            .and_hms_opt(12, 0, 0)
            .unwrap()
            .and_utc()
            .timestamp_millis();
        assert_eq!(
            camera_sky_utc(wall, Some("Asia/Jerusalem")),
            wall - 3 * 3600 * 1000
        );
        assert_eq!(
            camera_sky_utc(wall, Some("Asia/Kolkata")),
            wall - 330 * 60 * 1000
        );
        assert_eq!(camera_sky_utc(wall, Some("unknown")), wall);
    }
}
