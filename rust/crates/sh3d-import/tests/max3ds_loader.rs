//! Oracle assertions and deterministic synthetic chunks for r9047 `Max3DSLoader`.

use std::fs;
use std::io::{Cursor, Write};
use std::path::PathBuf;

use glam::{Mat4, Quat, Vec3};
use sh3d_import::{
    ImportError, ImportOptions, ImportedGeometry, ResourceMap, import_3ds_archive_bytes,
    import_3ds_bytes,
};
use zip::ZipWriter;
use zip::write::SimpleFileOptions;

fn source_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../..")
        .join("sweethome3d-code-r9047-trunk/SweetHome3D")
}

fn chunk(id: u16, payload: Vec<u8>) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(payload.len() + 6);
    bytes.extend_from_slice(&id.to_le_bytes());
    bytes.extend_from_slice(&u32::try_from(payload.len() + 6).unwrap().to_le_bytes());
    bytes.extend(payload);
    bytes
}

fn children(chunks: impl IntoIterator<Item = Vec<u8>>) -> Vec<u8> {
    chunks.into_iter().flatten().collect()
}

fn string(value: &str) -> Vec<u8> {
    let mut bytes = value.as_bytes().to_vec();
    bytes.push(0);
    bytes
}

fn floats(values: &[f32]) -> Vec<u8> {
    values
        .iter()
        .flat_map(|value| value.to_le_bytes())
        .collect()
}

fn percentage(value: i16) -> Vec<u8> {
    chunk(0x0030, value.to_le_bytes().to_vec())
}

fn track(value: &[f32]) -> Vec<u8> {
    let mut bytes = Vec::new();
    bytes.extend_from_slice(&0_u16.to_le_bytes());
    bytes.extend_from_slice(&0_u32.to_le_bytes());
    bytes.extend_from_slice(&0_u32.to_le_bytes());
    bytes.extend_from_slice(&1_i32.to_le_bytes());
    bytes.extend_from_slice(&0_i32.to_le_bytes());
    bytes.extend_from_slice(&0_u16.to_le_bytes());
    bytes.extend(floats(value));
    bytes
}

fn fixture() -> Vec<u8> {
    let material = chunk(
        0xafff,
        children([
            chunk(0xa000, string("paint")),
            chunk(0xa010, chunk(0x0012, vec![26, 51, 77])),
            chunk(0xa020, chunk(0x0011, vec![102, 128, 153])),
            chunk(0xa030, chunk(0x0013, floats(&[0.8, 0.6, 0.4]))),
            chunk(0xa040, percentage(50)),
            chunk(0xa050, percentage(25)),
            chunk(0xa081, Vec::new()),
            chunk(0xa200, chunk(0xa300, string("Brick.PNG"))),
        ]),
    );

    let points = {
        let mut payload = 4_u16.to_le_bytes().to_vec();
        payload.extend(floats(&[
            0.0, 0.0, 0.0, // shared origin
            1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0,
        ]));
        chunk(0x4110, payload)
    };
    let faces = {
        let mut payload = 2_u16.to_le_bytes().to_vec();
        for [a, b, c] in [[0_u16, 1, 2], [0, 3, 1]] {
            payload.extend_from_slice(&a.to_le_bytes());
            payload.extend_from_slice(&b.to_le_bytes());
            payload.extend_from_slice(&c.to_le_bytes());
            payload.extend_from_slice(&0_u16.to_le_bytes());
        }
        let mut material_group = string("paint");
        material_group.extend_from_slice(&1_u16.to_le_bytes());
        material_group.extend_from_slice(&0_u16.to_le_bytes());
        payload.extend(chunk(0x4130, material_group));
        let mut smoothing = 1_u32.to_le_bytes().to_vec();
        smoothing.extend_from_slice(&1_u32.to_le_bytes());
        payload.extend(chunk(0x4150, smoothing));
        chunk(0x4120, payload)
    };
    let texture_coordinates = {
        let mut payload = 4_u16.to_le_bytes().to_vec();
        payload.extend(floats(&[0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 1.0, 1.0]));
        chunk(0x4140, payload)
    };
    let matrix = chunk(
        0x4160,
        floats(&[
            1.0, 0.0, 0.0, // X axis
            0.0, 1.0, 0.0, // Y axis
            0.0, 0.0, 1.0, // Z axis
            1.0, 2.0, 3.0, // origin
        ]),
    );
    let mesh = chunk(
        0x4100,
        children([points, faces, texture_coordinates, matrix]),
    );
    let mut named = string("mesh");
    named.extend(mesh);
    let editor = chunk(
        0x3d3d,
        children([
            chunk(0x0100, floats(&[2.0])),
            material,
            chunk(0x4000, named),
        ]),
    );

    let node = {
        let mut hierarchy = string("mesh");
        hierarchy.extend_from_slice(&0_u16.to_le_bytes());
        hierarchy.extend_from_slice(&0_u16.to_le_bytes());
        hierarchy.extend_from_slice(&(-1_i16).to_le_bytes());
        chunk(
            0xb002,
            children([
                chunk(0xb030, 7_i16.to_le_bytes().to_vec()),
                chunk(0xb010, hierarchy),
                chunk(0xb013, floats(&[0.5, 0.0, 0.0])),
                chunk(0xb020, track(&[10.0, 20.0, 30.0])),
                chunk(0xb021, track(&[std::f32::consts::FRAC_PI_2, 0.0, 0.0, 1.0])),
                chunk(0xb022, track(&[2.0, 2.0, 2.0])),
            ]),
        )
    };
    chunk(0x4d4d, children([editor, chunk(0xb000, node)]))
}

#[test]
fn java_source_contract_is_pinned() {
    let source =
        fs::read_to_string(source_root().join("src/com/eteks/sweethome3d/j3d/Max3DSLoader.java"))
            .unwrap();
    for assertion in [
        "rotation.rotX(-Math.PI / 2);",
        "scale.setScale(this.masterScale);",
        "transform = parseMatrix(in);",
        "transform.invert();",
        "float halfAngle = -rotationAngle / 2;",
        "pivot.negate();",
        "normal.scale(weight / length);",
        "(face.getSmoothingGroup() & sharedIndexFace.getSmoothingGroup()) != 0",
        "appearanceMaterial.setShininess(shininess * 128 * 0.6f);",
        "file.equalsIgnoreCase(mapName)",
    ] {
        assert!(
            source.contains(assertion),
            "missing oracle assertion: {assertion}"
        );
    }
}

#[test]
fn synthetic_chunk_fixture_preserves_transform_smoothing_material_texture_and_names() {
    let bytes = fixture();
    let mut resources = ResourceMap::default();
    resources
        .insert("models/brick.png", b"texture".to_vec())
        .unwrap();
    let model = import_3ds_bytes(
        &bytes,
        "models/model.3ds",
        &resources,
        &ImportOptions::default(),
    )
    .unwrap();

    assert_eq!(model.triangle_count(), 2);
    assert_eq!(model.groups.len(), 1);
    assert_eq!(model.groups[0].name, "mesh");
    assert_eq!(model.groups[0].shapes.len(), 2);
    assert_eq!(model.groups[0].shapes[0].name, "mesh");
    assert_eq!(model.groups[0].shapes[0].material, "default");
    assert_eq!(model.groups[0].shapes[1].name, "mesh_1");
    assert_eq!(model.groups[0].shapes[1].material, "paint");

    let material = &model.materials[1];
    assert_eq!(material.ambient, [26.0 / 255.0, 51.0 / 255.0, 77.0 / 255.0]);
    assert_eq!(
        material.diffuse,
        [102.0 / 255.0, 128.0 / 255.0, 153.0 / 255.0]
    );
    assert_eq!(material.specular, [0.4, 0.3, 0.2]);
    assert_eq!(material.shininess, 38.4);
    assert_eq!(material.opacity, 0.75);
    assert_eq!(
        material.diffuse_map.as_ref().unwrap().name,
        "models/Brick.PNG"
    );
    assert_eq!(model.diagnostics.warnings.len(), 1);

    let ImportedGeometry::Triangles(default_mesh) = &model.groups[0].shapes[0].geometry else {
        panic!("expected triangles");
    };
    let ImportedGeometry::Triangles(painted_mesh) = &model.groups[0].shapes[1].geometry else {
        panic!("expected triangles");
    };
    assert!(
        default_mesh
            .vertices
            .iter()
            .all(|vertex| vertex.texture_coordinate.is_some())
    );
    assert!(
        default_mesh.vertices[0]
            .normal
            .dot(painted_mesh.vertices[0].normal)
            > 0.999_99,
        "shared smoothing bits must produce one angle-weighted normal"
    );
    let root =
        Mat4::from_rotation_x(-std::f32::consts::FRAC_PI_2) * Mat4::from_scale(Vec3::splat(2.0));
    let node = Mat4::from_translation(Vec3::new(10.0, 20.0, 30.0))
        * Mat4::from_quat(Quat::from_rotation_z(-std::f32::consts::FRAC_PI_2))
        * Mat4::from_scale(Vec3::splat(2.0))
        * Mat4::from_translation(Vec3::new(-0.5, 0.0, 0.0));
    let mesh_inverse = Mat4::from_translation(Vec3::new(-1.0, -2.0, -3.0));
    let expected = (root * node * mesh_inverse).transform_point3(Vec3::ZERO);
    assert!(
        default_mesh.vertices[0]
            .position
            .abs_diff_eq(expected, 0.000_01)
    );
    assert_eq!(model.canonical_hash(), 1_953_389_697_952_936_150);
}

#[test]
fn zip_selection_and_case_insensitive_texture_lookup_are_deterministic() {
    let model_bytes = fixture();
    let mut archive = ZipWriter::new(Cursor::new(Vec::new()));
    archive
        .start_file("Models/HOME.3DS", SimpleFileOptions::default())
        .unwrap();
    archive.write_all(&model_bytes).unwrap();
    archive
        .start_file("Models/brick.png", SimpleFileOptions::default())
        .unwrap();
    archive.write_all(b"texture").unwrap();
    let bytes = archive.finish().unwrap().into_inner();
    let first = import_3ds_archive_bytes(&bytes, None, &ImportOptions::default()).unwrap();
    let second =
        import_3ds_archive_bytes(&bytes, Some("models/home.3ds"), &ImportOptions::default())
            .unwrap();
    assert_eq!(first.canonical_hash(), second.canonical_hash());
    assert!(first.materials[1].diffuse_map.is_some());
}

#[test]
fn malformed_chunks_indices_and_limits_fail_without_panics() {
    let resources = ResourceMap::default();
    let error = import_3ds_bytes(
        &[0x4d, 0x4d, 5, 0, 0, 0],
        "bad.3ds",
        &resources,
        &ImportOptions::default(),
    )
    .unwrap_err();
    assert!(matches!(error, ImportError::Max3dsFormat(_)));

    let mut bad_index = fixture();
    let face_chunk = bad_index
        .windows(2)
        .position(|bytes| bytes == [0x20, 0x41])
        .expect("fixture FACE_ARRAY chunk");
    bad_index[face_chunk + 8..face_chunk + 10].copy_from_slice(&9_u16.to_le_bytes());
    let error = import_3ds_bytes(
        &bad_index,
        "indices.3ds",
        &resources,
        &ImportOptions::default(),
    )
    .unwrap_err();
    assert!(matches!(error, ImportError::Max3dsFormat(_)));

    let mut options = ImportOptions::default();
    options.limits.max_binary_chunks = 1;
    let error = import_3ds_bytes(&fixture(), "large.3ds", &resources, &options).unwrap_err();
    assert!(matches!(error, ImportError::Limit("3DS chunk count")));
}

#[test]
fn immutable_real_fixture_contains_no_named_3ds_archive_entry() {
    let path = PathBuf::from(r"C:\Users\naved\OneDrive\Documents\our-new-home-v2.sh3d");
    if !path.exists() {
        return;
    }
    let bytes = fs::read(path).unwrap();
    let error = import_3ds_archive_bytes(&bytes, None, &ImportOptions::default()).unwrap_err();
    assert!(matches!(error, ImportError::No3dsEntry));
}
