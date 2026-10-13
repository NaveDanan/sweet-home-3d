use sh3d_core::{PropertyValue, ROOM_CEILING_HEIGHT_PROPERTY};
use sh3d_io::{read_home_xml, write_home_xml};
use std::io::Cursor;

#[test]
fn room_ceiling_finish_round_trips_and_invalid_input_is_atomic() {
    let xml = br#"<home version='7400'><room id='bedroom'><point x='0' y='0'/><point x='100' y='0'/><point x='100' y='100'/><point x='0' y='100'/></room></home>"#;
    let mut home = read_home_xml(Cursor::new(xml)).unwrap().home;
    let room = &mut home.rooms[0];
    room.properties.insert("owner".into(), "keep".into());
    assert_eq!(room.ceiling_height_override_cm(), None);
    assert_eq!(room.set_ceiling_height_override_cm(Some(307.5)), Ok(true));
    assert_eq!(room.set_ceiling_height_override_cm(Some(307.5)), Ok(false));
    let before = room.clone();
    for invalid in [0.0, -1.0, f32::NAN, f32::INFINITY] {
        assert!(room.set_ceiling_height_override_cm(Some(invalid)).is_err());
        assert_eq!(room, &before);
    }
    let bytes = write_home_xml(&home).unwrap();
    let mut reopened = read_home_xml(Cursor::new(bytes)).unwrap().home;
    assert_eq!(reopened.rooms[0].ceiling_height_override_cm(), Some(307.5));
    assert_eq!(
        reopened.rooms[0].properties["owner"],
        PropertyValue::String("keep".into())
    );
    reopened.rooms[0]
        .set_ceiling_height_override_cm(None)
        .unwrap();
    assert!(
        !reopened.rooms[0]
            .properties
            .contains_key(ROOM_CEILING_HEIGHT_PROPERTY)
    );
    let restored = String::from_utf8(write_home_xml(&reopened).unwrap()).unwrap();
    assert!(!restored.contains(ROOM_CEILING_HEIGHT_PROPERTY));
}
