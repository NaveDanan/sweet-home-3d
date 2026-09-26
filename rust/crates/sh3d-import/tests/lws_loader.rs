//! Exact bundled-Java3D assertions and deterministic LWSC/LWOB fixtures.

use std::fs;
use std::io::{Cursor, Read, Write};
use std::path::PathBuf;

use glam::{Mat4, Vec3};
use sh3d_import::{
    ImportError, ImportOptions, ImportedGeometry, ResourceMap, import_lws_archive_bytes,
    import_lws_bytes,
};
use zip::ZipWriter;
use zip::read::ZipArchive;
use zip::write::SimpleFileOptions;

fn source_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../..")
}

fn padded_string(value: &str) -> Vec<u8> {
    let mut bytes = value.as_bytes().to_vec();
    bytes.push(0);
    if bytes.len() & 1 != 0 {
        bytes.push(0);
    }
    bytes
}

fn subchunk(id: &[u8; 4], payload: Vec<u8>) -> Vec<u8> {
    let mut bytes = Vec::new();
    bytes.extend_from_slice(id);
    bytes.extend_from_slice(&u16::try_from(payload.len()).unwrap().to_be_bytes());
    bytes.extend(payload);
    if bytes.len() & 1 != 0 {
        bytes.push(0);
    }
    bytes
}

fn chunk(id: &[u8; 4], payload: Vec<u8>) -> Vec<u8> {
    let mut bytes = Vec::new();
    bytes.extend_from_slice(id);
    bytes.extend_from_slice(&u32::try_from(payload.len()).unwrap().to_be_bytes());
    bytes.extend(payload);
    if bytes.len() & 1 != 0 {
        bytes.push(0);
    }
    bytes
}

fn be_floats(values: &[f32]) -> Vec<u8> {
    values
        .iter()
        .flat_map(|value| value.to_be_bytes())
        .collect()
}

fn lwob_fixture() -> Vec<u8> {
    let points = chunk(
        b"PNTS",
        be_floats(&[
            0.0, 0.0, 0.0, // origin
            2.0, 0.0, 0.0, 2.0, 2.0, 0.0, 0.0, 2.0, 0.0,
        ]),
    );
    let polygons = {
        let mut bytes = 4_u16.to_be_bytes().to_vec();
        for index in [0_u16, 1, 2, 3] {
            bytes.extend_from_slice(&index.to_be_bytes());
        }
        bytes.extend_from_slice(&1_i16.to_be_bytes());
        bytes.extend_from_slice(&2_u16.to_be_bytes());
        bytes.extend_from_slice(&0_u16.to_be_bytes());
        bytes.extend_from_slice(&1_u16.to_be_bytes());
        bytes.extend_from_slice(&1_i16.to_be_bytes());
        chunk(b"POLS", bytes)
    };
    let surfaces = chunk(b"SRFS", padded_string("Paint"));
    let surface = {
        let mut bytes = padded_string("Paint");
        bytes.extend(subchunk(b"COLR", vec![102, 153, 204, 0]));
        bytes.extend(subchunk(b"VDIF", 0.75_f32.to_be_bytes().to_vec()));
        bytes.extend(subchunk(b"VSPC", 0.5_f32.to_be_bytes().to_vec()));
        bytes.extend(subchunk(b"VTRN", 0.25_f32.to_be_bytes().to_vec()));
        bytes.extend(subchunk(b"GLOS", 256_i16.to_be_bytes().to_vec()));
        bytes.extend(subchunk(
            b"SMAN",
            std::f32::consts::PI.to_be_bytes().to_vec(),
        ));
        bytes.extend(subchunk(b"DTEX", padded_string("Planar Image Map")));
        bytes.extend(subchunk(b"TFLG", 3_u16.to_be_bytes().to_vec()));
        bytes.extend(subchunk(b"TIMG", padded_string("brick.tga")));
        bytes.extend(subchunk(b"TSIZ", be_floats(&[2.0, 2.0, 2.0])));
        bytes.extend(subchunk(b"TCTR", be_floats(&[0.0, 0.0, 0.0])));
        chunk(b"SURF", bytes)
    };
    let body: Vec<u8> = [points, polygons, surfaces, surface]
        .into_iter()
        .flatten()
        .collect();
    let mut form = b"LWOB".to_vec();
    form.extend(body);
    let mut bytes = b"FORM".to_vec();
    bytes.extend_from_slice(&u32::try_from(form.len()).unwrap().to_be_bytes());
    bytes.extend(form);
    bytes
}

fn lws_fixture() -> Vec<u8> {
    br#"LWSC
1
FirstFrame 1
LastFrame 30
FrameStep 1
FramesPerSecond 30
AddNullObject Root
ShowObject 1 1
ObjectMotion (unnamed)
9
1
10 20 30 0 0 0 1 1 1 1 1 0 0 0
EndBehavior 1
PivotPoint 1 2 3
ShadowOptions 7
LoadObject objects\cube.lwo
ShowObject 1 1
ObjectMotion (unnamed)
9
2
1 2 3 90 0 0 2 1 1 1 1 0 0 0
100 200 300 0 0 0 1 1 1 30 1 0 0 0
EndBehavior 1
ParentObject 1
ShadowOptions 7
"#
    .to_vec()
}

fn resources() -> ResourceMap {
    let mut resources = ResourceMap::default();
    resources
        .insert("models/objects/cube.lwo", lwob_fixture())
        .unwrap();
    resources
        .insert("models/objects/brick.tga", b"texture".to_vec())
        .unwrap();
    resources
}

fn class_bytes(jar: &PathBuf, name: &str) -> Vec<u8> {
    let mut archive = ZipArchive::new(fs::File::open(jar).unwrap()).unwrap();
    let mut entry = archive.by_name(name).unwrap();
    let mut bytes = Vec::new();
    entry.read_to_end(&mut bytes).unwrap();
    bytes
}

fn contains_ascii(bytes: &[u8], value: &str) -> bool {
    bytes
        .windows(value.len())
        .any(|candidate| candidate == value.as_bytes())
}

#[test]
fn exact_r9047_java3d_binary_contract_is_pinned() {
    let sweet_home = source_root().join("sweethome3d-code-r9047-trunk/SweetHome3D");
    let manager =
        fs::read(sweet_home.join("src/com/eteks/sweethome3d/j3d/ModelManager.java")).unwrap();
    assert!(contains_ascii(&manager, "new Lw3dLoader()"));
    assert!(contains_ascii(
        &manager,
        "com.sun.j3d.loaders.lw3d.Lw3dLoader"
    ));
    let jar = sweet_home.join("lib/j3dutils.jar");
    let loader = class_bytes(&jar, "com/sun/j3d/loaders/lw3d/Lw3dLoader.class");
    for keyword in [
        "LWSC",
        "FirstFrame",
        "LastFrame",
        "FramesPerSecond",
        "LoadObject",
    ] {
        assert!(contains_ascii(&loader, keyword), "missing {keyword}");
    }
    let lwo = class_bytes(&jar, "com/sun/j3d/loaders/lw3d/LwoParser.class");
    for keyword in ["FORM", "LWOB", "PNTS", "POLS", "SRFS", "SURF"] {
        assert!(contains_ascii(&lwo, keyword), "missing {keyword}");
    }
    let geometry = class_bytes(&jar, "com/sun/j3d/loaders/lw3d/J3dLwoParser.class");
    for keyword in ["Planar", "Cylindrical", "Spherical", "DTEX", "CTEX"] {
        assert!(contains_ascii(&geometry, keyword), "missing {keyword}");
    }
}

#[test]
fn synthetic_scene_preserves_parent_pivot_first_frame_material_uv_and_lines() {
    let model = import_lws_bytes(
        &lws_fixture(),
        "models/scene.lws",
        &resources(),
        &ImportOptions::default(),
    )
    .unwrap();
    assert_eq!(model.groups.len(), 1);
    assert_eq!(model.groups[0].name, "objects\\cube.lwo");
    assert_eq!(model.groups[0].shapes.len(), 2);
    assert_eq!(model.triangle_count(), 2);
    assert_eq!(model.materials.len(), 2);
    let paint = &model.materials[1];
    assert_eq!(paint.ambient, [0.4, 0.6, 0.8]);
    assert_eq!(paint.diffuse, [0.3, 0.450_000_02, 0.6]);
    assert_eq!(paint.specular, [0.2, 0.3, 0.4]);
    assert_eq!(paint.shininess, 32.0);
    assert_eq!(paint.opacity, 0.75);
    assert_eq!(
        paint.diffuse_map.as_ref().unwrap().name,
        "models/objects/brick.tga"
    );
    let ImportedGeometry::Triangles(mesh) = &model.groups[0].shapes[0].geometry else {
        panic!("triangle batch expected");
    };
    assert!(mesh.smooth);
    assert!(
        mesh.vertices
            .iter()
            .all(|vertex| vertex.texture_coordinate.is_some())
    );
    let parent = Mat4::from_translation(Vec3::new(10.0, 20.0, -30.0))
        * Mat4::from_translation(Vec3::new(-1.0, -2.0, 3.0));
    let child = Mat4::from_translation(Vec3::new(1.0, 2.0, -3.0))
        * Mat4::from_rotation_y(-std::f32::consts::FRAC_PI_2)
        * Mat4::from_scale(Vec3::new(2.0, 1.0, 1.0));
    let expected = (parent * child).transform_point3(Vec3::new(0.0, 2.0, 0.0));
    assert!(mesh.vertices[0].position.abs_diff_eq(expected, 0.000_01));
    assert!(matches!(
        model.groups[0].shapes[1].geometry,
        ImportedGeometry::Lines(_)
    ));
    assert_eq!(model.canonical_hash(), 2_181_702_766_719_274_515);
}

#[test]
fn archive_selection_and_case_insensitive_multipart_resources_are_deterministic() {
    let mut archive = ZipWriter::new(Cursor::new(Vec::new()));
    archive
        .start_file("Models/Scene.LWS", SimpleFileOptions::default())
        .unwrap();
    archive.write_all(&lws_fixture()).unwrap();
    archive
        .start_file("Models/Objects/CUBE.LWO", SimpleFileOptions::default())
        .unwrap();
    archive.write_all(&lwob_fixture()).unwrap();
    archive
        .start_file("Models/Objects/BRICK.TGA", SimpleFileOptions::default())
        .unwrap();
    archive.write_all(b"texture").unwrap();
    let bytes = archive.finish().unwrap().into_inner();
    let first = import_lws_archive_bytes(&bytes, None, &ImportOptions::default()).unwrap();
    let selected =
        import_lws_archive_bytes(&bytes, Some("models/scene.lws"), &ImportOptions::default())
            .unwrap();
    assert_eq!(first.canonical_hash(), selected.canonical_hash());
    assert!(first.materials[1].diffuse_map.is_some());
}

#[test]
fn malformed_scene_object_and_limits_fail_without_panics() {
    let error = import_lws_bytes(
        b"not a scene",
        "bad.lws",
        &ResourceMap::default(),
        &ImportOptions::default(),
    )
    .unwrap_err();
    assert!(matches!(error, ImportError::LwsFormat(_)));

    let missing = {
        let mut map = ResourceMap::default();
        map.insert("models/objects/not-cube.lwo", lwob_fixture())
            .unwrap();
        map
    };
    let error = import_lws_bytes(
        &lws_fixture(),
        "models/scene.lws",
        &missing,
        &ImportOptions::default(),
    )
    .unwrap_err();
    assert!(matches!(error, ImportError::LwsFormat(_)));

    let mut lwo2 = lwob_fixture();
    lwo2[8..12].copy_from_slice(b"LWO2");
    let mut map = ResourceMap::default();
    map.insert("models/objects/cube.lwo", lwo2).unwrap();
    let error = import_lws_bytes(
        &lws_fixture(),
        "models/scene.lws",
        &map,
        &ImportOptions::default(),
    )
    .unwrap_err();
    assert!(matches!(error, ImportError::LwsFormat(_)));

    let mut options = ImportOptions::default();
    options.limits.max_binary_chunks = 1;
    let error =
        import_lws_bytes(&lws_fixture(), "models/scene.lws", &resources(), &options).unwrap_err();
    assert!(matches!(error, ImportError::Limit("LWOB chunk count")));

    let mut options = ImportOptions::default();
    options.limits.max_logical_line_bytes = 8;
    let error =
        import_lws_bytes(&lws_fixture(), "models/scene.lws", &resources(), &options).unwrap_err();
    assert!(matches!(
        error,
        ImportError::Limit("LWS logical line bytes")
    ));

    let mut options = ImportOptions::default();
    options.limits.max_vertices = 4;
    let error =
        import_lws_bytes(&lws_fixture(), "models/scene.lws", &resources(), &options).unwrap_err();
    assert!(matches!(
        error,
        ImportError::Limit("projected vertex count")
    ));
}

#[test]
fn immutable_real_fixture_inventory_contains_no_lightwave_model() {
    let path = PathBuf::from(r"C:\Users\naved\OneDrive\Documents\our-new-home-v2.sh3d");
    if !path.exists() {
        return;
    }
    let metadata = fs::metadata(&path).unwrap();
    let before = (metadata.len(), metadata.modified().unwrap());
    let bytes = fs::read(&path).unwrap();
    let mut archive = ZipArchive::new(Cursor::new(&bytes)).unwrap();
    let mut lightwave_entries = Vec::new();
    for index in 0..archive.len() {
        let mut entry = archive.by_index(index).unwrap();
        let lower = entry.name().to_ascii_lowercase();
        let mut prefix = [0_u8; 12];
        let read = entry.read(&mut prefix).unwrap();
        let magic = read >= 4 && &prefix[..4] == b"LWSC"
            || read >= 12 && &prefix[..4] == b"FORM" && matches!(&prefix[8..12], b"LWOB" | b"LWO2");
        if lower.ends_with(".lws") || lower.ends_with(".lwo") || magic {
            lightwave_entries.push(entry.name().to_owned());
        }
    }
    assert!(lightwave_entries.is_empty(), "{lightwave_entries:?}");
    let error = import_lws_archive_bytes(&bytes, None, &ImportOptions::default()).unwrap_err();
    assert!(matches!(error, ImportError::NoLwsEntry));
    let metadata = fs::metadata(&path).unwrap();
    assert_eq!((metadata.len(), metadata.modified().unwrap()), before);
}
