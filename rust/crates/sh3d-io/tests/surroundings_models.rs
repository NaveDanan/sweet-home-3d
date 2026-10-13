use std::{
    fs::File,
    io::{Read, Write},
};

use sh3d_core::{
    ContentProperty, Home, SURROUNDINGS_MODEL_INSTANCES_PROPERTY, SurroundingsModelInstance,
};
use sh3d_io::{
    Sh3dContentMode, Sh3dWriteOptions, content_sources_from_archive, read_home, save_sh3d,
};
use zip::{ZipArchive, ZipWriter, write::SimpleFileOptions};

#[test]
fn authored_surroundings_content_roundtrips_with_mtl_textures_and_stable_placement_keys() {
    let directory = tempfile::tempdir().unwrap();
    let source_path = directory.path().join("source.sh3d");
    let files = [
        (
            "models/shore.obj",
            b"mtllib shore.mtl\nv 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3\n".as_slice(),
        ),
        (
            "models/shore.mtl",
            b"newmtl stone\nKd 1 1 1\nmap_Kd textures/stone.png\n".as_slice(),
        ),
        (
            "models/textures/stone.png",
            b"preserved original texture bytes".as_slice(),
        ),
    ];
    let mut archive = ZipWriter::new(File::create(&source_path).unwrap());
    for (name, bytes) in files {
        archive
            .start_file(name, SimpleFileOptions::default())
            .unwrap();
        archive.write_all(bytes).unwrap();
    }
    archive.finish().unwrap();
    let mut home = Home::default();
    let instance = SurroundingsModelInstance {
        id: "shore".into(),
        model: ContentProperty("models/shore.obj".into()),
        position_cm: [2100.0, 45000.0, -350.0],
        dimensions_cm: [20000.0, 8000.0, 450.0],
        yaw_radians: 0.3,
    };
    home.environment
        .set_surroundings_model_instances(&[instance.clone()])
        .unwrap();
    let placement_json = home.environment.properties[SURROUNDINGS_MODEL_INSTANCES_PROPERTY].clone();
    let output_path = directory.path().join("saved.sh3d");
    let options = Sh3dWriteOptions {
        content: Sh3dContentMode::IncludeAllContent(
            content_sources_from_archive(&home, &source_path).unwrap(),
        ),
        ..Sh3dWriteOptions::default()
    };
    save_sh3d(&output_path, &home, &options).unwrap();
    let reopened = read_home(File::open(&output_path).unwrap()).unwrap().home;
    assert!(reopened.furniture.is_empty());
    assert_eq!(
        reopened.environment.properties[SURROUNDINGS_MODEL_INSTANCES_PROPERTY],
        placement_json
    );
    let restored = reopened.environment.surroundings_model_instances().unwrap();
    assert_eq!(restored.len(), 1);
    assert_eq!(restored[0].position_cm, instance.position_cm);
    assert_eq!(restored[0].dimensions_cm, instance.dimensions_cm);
    assert_eq!(restored[0].yaw_radians, instance.yaw_radians);
    assert_eq!(restored[0].id, instance.id);
    assert_ne!(restored[0].model, instance.model);
    let mut archive = ZipArchive::new(File::open(&output_path).unwrap()).unwrap();
    let prefix = restored[0].model.0.rsplit_once('/').unwrap().0;
    for (original, bytes) in files {
        let suffix = original.strip_prefix("models/").unwrap();
        let mut restored_bytes = Vec::new();
        archive
            .by_name(&format!("{prefix}/{suffix}"))
            .unwrap()
            .read_to_end(&mut restored_bytes)
            .unwrap();
        assert_eq!(restored_bytes, bytes);
    }
}
