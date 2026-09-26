use sh3d_core::{Home, Site};
#[test]
fn site_xml_round_trip_and_absence_are_lossless() {
    for site in [
        None,
        Some(Site {
            x: 123.0,
            y: -456.0,
            width: 1524.0,
            depth: 2890.0,
            angle: 0.47,
            visible: false,
            ..Site::default()
        }),
    ] {
        let mut home = Home::default();
        home.site = site.clone();
        home.properties
            .insert(sh3d_core::SITE_ADVISORY_DISMISSED.into(), "true".into());
        let bytes = sh3d_io::write_home_xml(&home).unwrap();
        let loaded = sh3d_io::read_home_xml(std::io::Cursor::new(bytes)).unwrap();
        assert_eq!(loaded.home.site, site);
        assert_eq!(loaded.home.properties, home.properties);
        assert!(
            loaded.compatibility.issues.is_empty(),
            "{:?}",
            loaded.compatibility
        );
    }
}
