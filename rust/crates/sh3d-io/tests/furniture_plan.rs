use sh3d_core::{Home, HomePieceOfFurniture, FURNITURE_PLAN_VISIBLE_PROPERTY};
use sh3d_io::{read_home_xml, write_home_xml};
use std::io::Cursor;

#[test]
fn scene_resource_plan_visibility_round_trips_without_changing_3d_visibility() {
    let mut home = Home::default();
    let mut bank = HomePieceOfFurniture::new("bank", "Reservoir bank", 80000., 46500., 1049.8);
    bank.set_plan_visible(false);
    home.furniture.push(bank);
    let xml = write_home_xml(&home).unwrap();
    let mut reopened = read_home_xml(Cursor::new(xml)).unwrap().home;
    assert!(!reopened.furniture[0].plan_visible());
    assert!(reopened.furniture[0].visible);
    reopened.furniture[0].set_plan_visible(true);
    let restored = String::from_utf8(write_home_xml(&reopened).unwrap()).unwrap();
    assert!(!restored.contains(FURNITURE_PLAN_VISIBLE_PROPERTY));
}
