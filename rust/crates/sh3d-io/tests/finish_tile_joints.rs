use sh3d_core::{
    ContentProperty, HomeObject, PropertyValue,
    finishes::{self, Finish, Surface, SurfaceTarget, TileJointGrout, TileJoints},
};
use sh3d_io::{Sh3dContentMode, Sh3dWriteOptions, read_home, read_home_xml, write_sh3d};
use std::io::{Cursor, Read, Write};

#[test]
fn physical_floor_finish_and_all_map_bytes_survive_xml_and_java_portable_archives() {
    let directory = tempfile::tempdir().unwrap();
    let mut home=read_home_xml(Cursor::new(br#"<home version='7400'><room id='room'><point x='0' y='0'/><point x='300' y='0'/><point x='300' y='400'/><point x='0' y='400'/></room></home>"#)).unwrap().home;
    let finish = Finish {
        id: "physical-stone".into(),
        size_cm: [100., 200.],
        rotation_degrees: 37.,
        offset_cm: [30., -70.],
        tile_joints: Some(TileJoints {
            width_cm: 0.25,
            depth_cm: 0.02,
            bevel_cm: 0.05,
            pitch_cm: Some([80., 120.]),
            grout: Some(TileJointGrout {
                color_linear: [0.25, 0.23, 0.20],
                roughness: 0.65,
            }),
        }),
        ..Default::default()
    };
    let mut maps = finishes::FinishMaps::new();
    let mut sources = std::collections::BTreeMap::new();
    let mut original = std::collections::BTreeMap::new();
    for name in finishes::MAPS {
        let path = directory.path().join(format!("{name}.png"));
        // Content serialization must preserve bytes, independently of image
        // decoding. The shared render test separately decodes real PNG maps.
        let bytes = format!("authored {name} map: exact bytes\0\u{00ff}").into_bytes();
        std::fs::write(&path, &bytes).unwrap();
        let locator = path.to_string_lossy().into_owned();
        maps.insert(name.to_string(), ContentProperty(locator.clone()));
        sources.insert(locator.clone(), sh3d_content::ContentRef::file(&locator));
        original.insert(name.to_string(), bytes);
    }
    finishes::apply(
        &mut home,
        &[SurfaceTarget {
            id: "room".into(),
            surface: Surface::Floor,
        }],
        &finish,
        &maps,
    )
    .unwrap();
    home.environment.set_custom_property(
        "authored.environment.model",
        Some(PropertyValue::Content(maps["base"].clone())),
    );
    let bytes = write_sh3d(
        Cursor::new(Vec::new()),
        &home,
        &Sh3dWriteOptions {
            content: Sh3dContentMode::IncludeAllContent(sources),
            ..Default::default()
        },
    )
    .unwrap()
    .into_inner();
    let mut input = zip::ZipArchive::new(Cursor::new(&bytes)).unwrap();
    let mut fallback = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for index in 0..input.len() {
        let mut entry = input.by_index(index).unwrap();
        if entry.name() == "Home.xml" {
            continue;
        }
        let mut payload = Vec::new();
        entry.read_to_end(&mut payload).unwrap();
        fallback
            .start_file(entry.name(), zip::write::SimpleFileOptions::default())
            .unwrap();
        fallback.write_all(&payload).unwrap();
    }
    let binary = fallback.finish().unwrap().into_inner();
    for archive in [&bytes, &binary] {
        let restored = read_home(Cursor::new(archive)).unwrap().home;
        let (actual, embedded) = finishes::read(&restored.rooms[0], Surface::Floor).unwrap();
        assert_eq!(actual, finish);
        let texture = restored.rooms[0].floor_texture.as_ref().unwrap();
        assert_eq!([texture.width, texture.height], [100., 200.]);
        assert_eq!([texture.x_offset, texture.y_offset], [0.3, -0.35]);
        assert!((texture.angle - 37f32.to_radians()).abs() < 1e-6);
        assert_eq!(
            embedded.len(),
            finishes::MAPS.len(),
            "properties {:?}; binary-only {}",
            restored.rooms[0].properties,
            archive.len() == binary.len()
        );
        assert_eq!(texture.image, embedded["base"]);
        assert_eq!(
            restored
                .environment
                .content_property("authored.environment.model"),
            Some(&embedded["base"])
        );
        let mut zip = zip::ZipArchive::new(Cursor::new(archive)).unwrap();
        for (name, locator) in &embedded {
            assert_ne!(locator, &maps[name]);
            let mut payload = Vec::new();
            zip.by_name(&locator.0)
                .unwrap()
                .read_to_end(&mut payload)
                .unwrap();
            assert_eq!(payload, original[name]);
        }
    }
}

#[test]
fn portable_typed_property_still_rejects_an_unresolved_source() {
    let directory = tempfile::tempdir().unwrap();
    let missing = directory
        .path()
        .join("missing.png")
        .to_string_lossy()
        .into_owned();
    let mut home = sh3d_core::Home::default();
    home.environment.set_custom_property(
        "authored.environment.model",
        Some(PropertyValue::Content(ContentProperty(missing.clone()))),
    );
    let options = Sh3dWriteOptions {
        content: Sh3dContentMode::IncludeAllContent(std::collections::BTreeMap::from([(
            missing.clone(),
            sh3d_content::ContentRef::file(&missing),
        )])),
        ..Default::default()
    };
    assert!(write_sh3d(Cursor::new(Vec::new()), &home, &options).is_err());
}
