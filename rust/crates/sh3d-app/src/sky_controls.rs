//! Weather controls shared by the native Modify 3D view dialog.
use eframe::egui;
use sh3d_core::sky::{SkySettings, SkyWeather, SkyTimePreset, camera_sky_utc, sky_local_time, sky_preset_time};

#[derive(Debug, Clone)]
pub struct SkyTimeContext {
    epoch_millis: i64,
    latitude: f64,
    longitude: f64,
    zone: Option<String>,
}

impl SkyTimeContext {
    pub fn from_home(home: &sh3d_core::Home) -> Self {
        let camera = match home.active_camera {
            sh3d_core::CameraKind::Top => &home.top_camera,
            _ => &home.observer_camera,
        };
        Self {
            epoch_millis: camera_sky_utc(camera.time, home.compass.time_zone.as_deref()),
            latitude: f64::from(home.compass.latitude.to_degrees()),
            longitude: f64::from(home.compass.longitude.to_degrees()),
            zone: home.compass.time_zone.clone(),
        }
    }
}

pub fn time_text(settings: &SkySettings) -> String {
    settings
        .time_epoch_millis
        .and_then(chrono::DateTime::from_timestamp_millis)
        .map(|date| date.format("%Y-%m-%d %H:%M").to_string())
        .unwrap_or_default()
}

pub fn validate_time(settings: &SkySettings, text: &str) -> Result<(), String> {
    if settings.enabled && settings.time_epoch_millis.is_some() {
        chrono::NaiveDateTime::parse_from_str(text, "%Y-%m-%d %H:%M")
            .map_err(|_| "Use YYYY-MM-DD HH:MM for the sky's UTC time".to_owned())?;
    }
    Ok(())
}

pub fn show(ui: &mut egui::Ui, settings: &mut SkySettings, time_input: &mut String, context: &SkyTimeContext) {
    ui.checkbox(&mut settings.enabled, "Realistic sky and daylight");
    if !settings.enabled {
        return;
    }
    egui::ScrollArea::vertical().id_salt("sky_options_scroll").max_height(280.0).show(ui, |ui| {
    ui.label("Sun follows the compass location and north direction. Wind moves the clouds.");
    let epoch = settings.time_epoch_millis.unwrap_or(context.epoch_millis);
    let local_epoch = sky_local_time(epoch, context.zone.as_deref());
    if let Some(local) = chrono::DateTime::from_timestamp_millis(local_epoch) {
        ui.horizontal(|ui| {
            ui.label("Time of day");
            let mut minutes = local_epoch.rem_euclid(86_400_000) as f64 / 60_000.0;
            if ui.add(egui::Slider::new(&mut minutes, 0.0..=1439.0).step_by(1.0)
                .custom_formatter(|value, _| format!("{:02}:{:02}", value as u32 / 60, value as u32 % 60))).changed() {
                let wall_time = local_epoch.div_euclid(86_400_000) * 86_400_000 + minutes.round() as i64 * 60_000;
                settings.time_epoch_millis = Some(camera_sky_utc(wall_time, context.zone.as_deref()));
                settings.daylight_speed = 0.0;
                *time_input = time_text(settings);
            }
        });
        ui.small(format!("{} · {}", local.format("%Y-%m-%d"), context.zone.as_deref().unwrap_or("UTC")));
    }
    ui.horizontal(|ui| {
        for (label, preset) in [("Dawn", SkyTimePreset::Dawn), ("Day", SkyTimePreset::Day),
            ("Sunset", SkyTimePreset::Sunset), ("Night", SkyTimePreset::Night)] {
            let time = sky_preset_time(epoch, context.latitude, context.longitude, preset);
            let response = ui.add_enabled(time.is_some(), egui::Button::new(label));
            if time.is_none() { response.clone().on_hover_text("The sun does not cross this elevation at this location and date."); }
            if response.clicked() {
                settings.time_epoch_millis = time;
                settings.daylight_speed = 0.0;
                *time_input = time_text(settings);
            }
        }
    });
    ui.small("Choose a time, then OK to see it in the 3D view. Sunset follows the location and season.");
    let mut camera_time = settings.time_epoch_millis.is_none();
    if ui.checkbox(&mut camera_time, "Use active camera date and time").changed() {
        settings.time_epoch_millis = (!camera_time).then_some(context.epoch_millis);
        *time_input = time_text(settings);
    }
    ui.horizontal(|ui| {
        ui.label("Weather");
        let mut selected = settings.weather;
        egui::ComboBox::from_id_salt("sky_weather").selected_text(selected.label()).show_ui(ui, |ui| {
            for weather in SkyWeather::ALL { ui.selectable_value(&mut selected, weather, weather.label()); }
        });
        if selected != settings.weather { settings.select_weather(selected); }
    });
    egui::Grid::new("sky_parameters").num_columns(2).spacing([14.0, 4.0]).show(ui, |ui| {
        for (label, value, range, suffix) in [
            ("Cloud cover", &mut settings.cloud_coverage, 0.0..=1.0, ""),
            ("Cloud density", &mut settings.cloud_density, 0.0..=2.0, ""),
            ("Cloud base", &mut settings.cloud_base_km, 0.3..=8.0, " km"),
            ("Cloud depth", &mut settings.cloud_thickness_km, 0.2..=8.0, " km"),
            ("Wind speed", &mut settings.wind_speed_mps, 0.0..=80.0, " m/s"),
            ("Wind direction", &mut settings.wind_direction_degrees, 0.0..=360.0, "°"),
            ("Haze", &mut settings.haze, 0.0..=1.0, ""),
            ("Daylight rate", &mut settings.daylight_speed, 0.0..=3600.0, " s/s"),
        ] {
            ui.label(label); ui.add(egui::Slider::new(value, range).suffix(suffix)); ui.end_row();
        }
    });
    ui.small("Daylight rate 0 holds the sun still. Cloud wind continues. Wind direction is the direction of travel from north.");
    if let Some(epoch) = &mut settings.time_epoch_millis {
        ui.collapsing("Exact date and time (UTC)", |ui| {
            ui.horizontal(|ui| {
                ui.label("UTC");
                if ui.text_edit_singleline(time_input).changed() {
                    if let Ok(date) = chrono::NaiveDateTime::parse_from_str(time_input, "%Y-%m-%d %H:%M") {
                        *epoch = date.and_utc().timestamp_millis();
                    }
                }
            });
            if chrono::NaiveDateTime::parse_from_str(time_input, "%Y-%m-%d %H:%M").is_err() {
                ui.colored_label(egui::Color32::from_rgb(220, 110, 70), "Use YYYY-MM-DD HH:MM, for example 2026-10-12 09:00 UTC");
            }
        });
    } else { ui.small("Using the active camera's date and time."); }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn invalid_time_draft_cannot_apply_the_previous_valid_time() {
        let settings = SkySettings {
            enabled: true,
            time_epoch_millis: Some(1774008000000),
            ..Default::default()
        };
        assert!(validate_time(&settings, "2026-03-").is_err());
        assert!(validate_time(&settings, "2026-03-20 12:00").is_ok());
        assert_eq!(time_text(&settings), "2026-03-20 12:00");
        let mut home = sh3d_core::Home::default();
        home.environment.set_sky_settings(&settings).unwrap();
        let mut dialog = crate::plan_property_dialog::Home3DAttributesDialogState::from_home(&home);
        dialog.sky_time_text = "2026-03-".into();
        assert!(dialog.has_changes());
        assert!(dialog.build_modification().is_err());
    }
}
