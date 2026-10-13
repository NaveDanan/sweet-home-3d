use std::io::Cursor;
use sh3d_core::{Home, PropertyValue};
use sh3d_io::{read_home_xml, write_home_xml};

#[test]
fn camera_projection_round_trips_current_and_stored_xml_without_new_schema() {
    let mut home = Home::default();
    home.observer_camera.set_projection_offset([0.125, -0.25]).unwrap();
    home.observer_camera.properties.insert("owner".into(), "keep".into());
    let mut stored = home.observer_camera.clone();
    stored.id = "observerCamera-shifted".into();
    stored.set_projection_offset([-0.375, 0.5]).unwrap();
    home.stored_cameras.push(stored);
    let bytes = write_home_xml(&home).unwrap();
    let reopened = read_home_xml(Cursor::new(bytes)).unwrap().home;
    assert_eq!(reopened.observer_camera.projection_offset(), [0.125, -0.25]);
    assert_eq!(reopened.stored_cameras[0].projection_offset(), [-0.375, 0.5]);
    assert_eq!(reopened.observer_camera.properties["owner"], PropertyValue::String("keep".into()));
    home.observer_camera.set_projection_offset([0.0; 2]).unwrap();
    home.stored_cameras.clear();
    let centered = String::from_utf8(write_home_xml(&home).unwrap()).unwrap();
    assert!(!centered.contains("projection-offset"));
}
