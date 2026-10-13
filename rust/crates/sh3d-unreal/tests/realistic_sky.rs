use sh3d_core::{
    Home,
    sky::{SkySettings, SkyWeather},
};
use sh3d_scene::SceneGraph;
use sh3d_unreal::{UnrealEnvironment, project_live_environment};

#[test]
fn weather_and_location_publish_without_geometry_change() {
    let mut home = Home::default();
    let before = project_live_environment(&SceneGraph::from_home(&home));
    let mut sky = SkySettings {
        enabled: true,
        time_epoch_millis: Some(1774008000000),
        ..Default::default()
    };
    sky.select_weather(SkyWeather::Overcast);
    home.environment.set_sky_settings(&sky).unwrap();
    let after = project_live_environment(&SceneGraph::from_home(&home));
    assert!(!before.requires_geometry_publication(&after));
    assert_eq!(after.realistic_sky.as_ref().unwrap().settings, sky);
    assert_eq!(
        after.realistic_sky.as_ref().unwrap().time_epoch_millis,
        1774008000000
    );
    let json = serde_json::to_vec(&after).unwrap();
    let restored: UnrealEnvironment = serde_json::from_slice(&json).unwrap();
    assert_eq!(after, restored);
    let mut old = serde_json::to_value(before).unwrap();
    old.as_object_mut().unwrap().remove("realistic_sky");
    assert!(
        serde_json::from_value::<UnrealEnvironment>(old)
            .unwrap()
            .realistic_sky
            .is_none()
    );
}
