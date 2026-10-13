use sh3d_core::{
    Home,
    sky::{SkySettings, SkyWeather},
};
use sh3d_io::{Sh3dWriteOptions, read_home, save_sh3d};
use std::fs::File;

#[test]
fn weather_wind_and_solar_time_survive_sh3d_save_and_reopen() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("sky.sh3d");
    let mut home = Home::default();
    let mut settings = SkySettings {
        enabled: true,
        wind_speed_mps: 12.5,
        time_epoch_millis: Some(1774008000000),
        daylight_speed: 60.0,
        ..Default::default()
    };
    settings.select_weather(SkyWeather::Storm);
    home.environment.set_sky_settings(&settings).unwrap();
    save_sh3d(&path, &home, &Sh3dWriteOptions::default()).unwrap();
    let reopened = read_home(File::open(path).unwrap()).unwrap().home;
    assert_eq!(reopened.environment.sky_settings().unwrap(), settings);
}
