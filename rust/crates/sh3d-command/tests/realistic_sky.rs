use sh3d_command::{EditValue, Home3DAttributesController, Home3DAttributesModification};
use sh3d_core::{
    Home,
    sky::{SkySettings, SkyWeather},
};
use sh3d_undo::ContextUndoHistory;

#[test]
fn sky_edit_undo_redo_preserves_home_geometry() {
    let mut home = Home::default();
    let original = home.environment.clone();
    let mut history = ContextUndoHistory::new();
    let mut sky = SkySettings {
        enabled: true,
        ..Default::default()
    };
    sky.select_weather(SkyWeather::Storm);
    Home3DAttributesController::modify(
        &mut home,
        &mut history,
        &Home3DAttributesModification {
            realistic_sky: EditValue::Set(sky.clone()),
            ..Default::default()
        },
    );
    assert_eq!(home.environment.sky_settings().unwrap(), sky);
    history.undo(&mut home).unwrap();
    assert_eq!(home.environment, original);
    history.redo(&mut home).unwrap();
    assert_eq!(home.environment.sky_settings().unwrap(), sky);
    assert!(home.walls.is_empty() && home.furniture.is_empty());
}
