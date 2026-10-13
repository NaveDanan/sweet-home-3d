//! Oracle fixtures: OBJLoader.java, OBJMaterial.java and the bundled r9047 models.

use std::fs;
use std::io::{Cursor, Write};
use std::path::PathBuf;

use glam::Vec3;
use sh3d_import::{
    ImportError, ImportOptions, ImportedGeometry, ResourceMap, import_obj_archive_bytes,
    import_obj_bytes, import_obj_path,
};
use zip::ZipWriter;
use zip::write::SimpleFileOptions;

fn source_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../..")
        .join("sweethome3d-code-r9047-trunk/SweetHome3D")
}

#[test]
fn official_java_objloader_fixture_has_expected_geometry_and_bounds() {
    // The Java ModelManagerTest loads this exact Art of Illusion fixture and checks
    // that OBJLoader produces a nonempty scene. It contains 24 explicit-normal faces.
    let path = source_root().join("test/com/eteks/sweethome3d/junit/resources/test.obj");
    let model = import_obj_path(path, &ImportOptions::default()).unwrap();

    assert_eq!(model.triangle_count(), 24);
    assert_eq!(model.diagnostics.positions_read, 14);
    assert_eq!(model.diagnostics.normals_read, 25);
    assert_eq!(model.diagnostics.source_primitives, 24);
    let bounds = model.bounds.unwrap();
    assert_eq!(bounds.minimum, Vec3::new(-1.5, -4.5, -3.0));
    assert_eq!(bounds.maximum, Vec3::new(-0.5, -1.5, -1.0));
    assert_eq!(bounds.size, Vec3::new(1.0, 3.0, 2.0));
    assert!(model.groups.iter().any(|group| group.name == "Cube_1"));

    assert_eq!(model.canonical_hash(), 6_112_605_585_480_285_220);
}

#[test]
fn bundled_texturable_box_loads_mtl_and_java_style_groups() {
    let path = source_root()
        .join("src/com/eteks/sweethome3d/io/resources/texturableBox/texturableBox.obj");
    let model = import_obj_path(path, &ImportOptions::default()).unwrap();

    assert_eq!(model.triangle_count(), 12);
    assert_eq!(model.materials.len(), 7);
    assert_eq!(model.bounds.unwrap().size, Vec3::ONE);
    for name in ["bottom", "top", "left", "right", "back", "front"] {
        let group = model
            .groups
            .iter()
            .find(|group| group.name == name)
            .unwrap();
        assert_eq!(group.shapes.len(), 1);
        assert_eq!(group.shapes[0].material, name);
    }
    assert_eq!(model.canonical_hash(), 6_182_547_457_357_027_071);
}

#[test]
fn negative_indices_lines_batching_and_java_s_zero_quirk() {
    let obj = br#"
v 0 0 0
v 1 0 0
v 1 1 0
v 0 1 0
vt 0 0
vt 1 0
vt 1 1
vt 0 1
g repeated ignored-name
s 0
usemtl missing one
f -4/-4 -3/-3 -2/-2 -1/-1
l 1/1 2/2 3/3
o repeated
s off
f 1 2 3
"#;
    let model = import_obj_bytes(
        obj,
        "model.obj",
        &ResourceMap::default(),
        &ImportOptions::default(),
    )
    .unwrap();
    let group = model
        .groups
        .iter()
        .find(|group| group.name == "repeated")
        .unwrap();
    assert_eq!(group.shapes.len(), 3);
    assert_eq!(group.shapes[0].name, "repeated");
    assert_eq!(group.shapes[1].name, "repeated_1");
    assert_eq!(group.shapes[2].name, "repeated_2");
    assert!(matches!(
        &group.shapes[0].geometry,
        ImportedGeometry::Triangles(mesh) if mesh.smooth
    ));
    assert!(matches!(
        &group.shapes[1].geometry,
        ImportedGeometry::Lines(lines) if lines.strips[0].len() == 3
    ));
    assert_eq!(group.shapes[0].material, "default");
    assert_eq!(model.triangle_count(), 3);
}

#[test]
fn mtl_semantics_and_zip_relative_resources_are_deterministic() {
    let obj =
        b"mtllib finish.mtl\ng part\nusemtl shiny glass\nv 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3\n";
    let mtl = b"newmtl shiny glass\nKa .1 .2 .3\nKd .4 .5 .6\nKs .7 .8 .9\nNs 250\nNi 1.45\nsharpness 12\nd .25\nillum 2\nmap_Kd -s 1 1 1 texture.bin\nmap_Bump normal.bin\nmap_Pr roughness.bin\nmap_Pm metallic.bin\nmap_AO occlusion.bin\nmap_Ke emissive.bin\nmap_d opacity.bin\n";
    let mut archive = ZipWriter::new(Cursor::new(Vec::new()));
    archive
        .start_file("models/home.obj", SimpleFileOptions::default())
        .unwrap();
    archive.write_all(obj).unwrap();
    archive
        .start_file("models/finish.mtl", SimpleFileOptions::default())
        .unwrap();
    archive.write_all(mtl).unwrap();
    archive
        .start_file("models/texture.bin", SimpleFileOptions::default())
        .unwrap();
    archive.write_all(b"texture bytes").unwrap();
    for name in [
        "normal.bin",
        "roughness.bin",
        "metallic.bin",
        "occlusion.bin",
        "emissive.bin",
        "opacity.bin",
    ] {
        archive
            .start_file(format!("models/{name}"), SimpleFileOptions::default())
            .unwrap();
        archive.write_all(name.as_bytes()).unwrap();
    }
    let bytes = archive.finish().unwrap().into_inner();

    let first = import_obj_archive_bytes(&bytes, None, &ImportOptions::default()).unwrap();
    let second =
        import_obj_archive_bytes(&bytes, Some("models/home.obj"), &ImportOptions::default())
            .unwrap();
    assert_eq!(first.canonical_hash(), second.canonical_hash());
    let material = first
        .materials
        .iter()
        .find(|material| material.name == "shiny glass")
        .unwrap();
    assert_eq!(material.ambient, [0.1, 0.2, 0.3]);
    assert_eq!(material.diffuse, [0.4, 0.5, 0.6]);
    assert_eq!(material.specular, [0.7, 0.8, 0.9]);
    assert_eq!(material.shininess, 128.0);
    assert_eq!(material.optical_density, Some(1.45));
    assert_eq!(material.sharpness, Some(12.0));
    assert_eq!(material.opacity, 0.25);
    assert_eq!(
        material.diffuse_map.as_ref().unwrap().name,
        "models/texture.bin"
    );
    for (map, name) in [
        (&material.normal_map, "normal.bin"),
        (&material.roughness_map, "roughness.bin"),
        (&material.metallic_map, "metallic.bin"),
        (&material.occlusion_map, "occlusion.bin"),
        (&material.emissive_map, "emissive.bin"),
        (&material.opacity_map, "opacity.bin"),
    ] {
        assert_eq!(map.as_ref().unwrap().name, format!("models/{name}"));
    }
    assert!(first.groups[1].shapes[0].generated_texture_coordinates);
}

#[test]
fn authored_hdr_emission_preserves_rgb_and_only_zero_without_a_map_is_canonical() {
    let obj = b"mtllib emission.mtl\nv 0 0 0\nv 1 0 0\nv 0 1 0\nusemtl lamp\nf 1 2 3\n";
    let load = |mtl: &str| {
        let mut resources = ResourceMap::default();
        resources
            .insert("emission.mtl", mtl.as_bytes().to_vec())
            .unwrap();
        resources
            .insert("emission.png", b"bounded emission image bytes".to_vec())
            .unwrap();
        import_obj_bytes(obj, "lamp.obj", &resources, &ImportOptions::default()).unwrap()
    };
    let ordinary = load("newmtl lamp\nKd .8 .7 .6\n");
    let zero = load("newmtl lamp\nKd .8 .7 .6\nKe -0 0 0\n");
    assert_eq!(ordinary.canonical_hash(), zero.canonical_hash());
    assert_eq!(zero.materials.last().unwrap().emissive_color_linear, None);
    let warm = load("newmtl lamp\nKe 4 2.92 1.64\nmap_Ke emission.png\n");
    assert_eq!(
        warm.materials.last().unwrap().emissive_color_linear,
        Some([4., 2.92, 1.64])
    );
    assert!(warm.materials.last().unwrap().emissive_map.is_some());
    let stronger = load("newmtl lamp\nKe 8 5.84 3.28\nmap_Ke emission.png\n");
    assert_ne!(warm.canonical_hash(), stronger.canonical_hash());
    let map_only = load("newmtl lamp\nmap_Ke emission.png\n");
    assert_eq!(
        map_only.materials.last().unwrap().emissive_color_linear,
        None
    );
    let mapped_zero = load("newmtl lamp\nmap_Ke emission.png\nKe 0 0 0\n");
    assert_eq!(
        mapped_zero.materials.last().unwrap().emissive_color_linear,
        Some([0.; 3])
    );
    assert_ne!(map_only.canonical_hash(), mapped_zero.canonical_hash());
    let constant = load("newmtl lamp\nKe 4 2.92 1.64\n");
    assert_eq!(
        constant.materials.last().unwrap().emissive_color_linear,
        Some([4., 2.92, 1.64])
    );
    assert!(constant.materials.last().unwrap().emissive_map.is_none());
}

#[test]
fn malformed_authored_emission_is_rejected_before_projection() {
    let obj = b"mtllib emission.mtl\nv 0 0 0\nv 1 0 0\nv 0 1 0\nusemtl lamp\nf 1 2 3\n";
    for value in [
        "-1 0 0", "0 -0.1 0", "0 0 -4", "NaN 0 0", "inf 0 0", "1e40 0 0", "1 2", "1 2 3 4",
    ] {
        let mut resources = ResourceMap::default();
        resources
            .insert(
                "emission.mtl",
                format!("newmtl lamp\nKe {value}\n").into_bytes(),
            )
            .unwrap();
        assert!(
            matches!(
                import_obj_bytes(obj, "lamp.obj", &resources, &ImportOptions::default()),
                Err(ImportError::Format { .. })
            ),
            "{value}"
        );
    }
}

#[test]
fn malformed_indices_and_limits_fail_without_panics() {
    let resources = ResourceMap::default();
    let error = import_obj_bytes(
        b"v 0 0 0\nf 0 1 1\n",
        "bad.obj",
        &resources,
        &ImportOptions::default(),
    )
    .unwrap_err();
    assert!(matches!(error, ImportError::Format { line: 2, .. }));

    let error = import_obj_bytes(
        b"v 0 0 0\nv 1 0 0\nv 0 1 0\nf 1/ 2 3\n",
        "bad.obj",
        &resources,
        &ImportOptions::default(),
    )
    .unwrap_err();
    assert!(matches!(error, ImportError::Format { line: 4, .. }));

    let mut options = ImportOptions::default();
    options.limits.max_vertices = 1;
    let error =
        import_obj_bytes(b"v 0 0 0\nv 1 0 0\n", "large.obj", &resources, &options).unwrap_err();
    assert!(matches!(error, ImportError::Limit("vertex count")));

    let mut options = ImportOptions::default();
    options.limits.max_logical_line_bytes = 8;
    let error =
        import_obj_bytes(b"v 123456789 0 0\n", "line.obj", &resources, &options).unwrap_err();
    assert!(matches!(error, ImportError::Limit("logical line bytes")));
}

#[test]
fn optional_vertex_components_follow_objloader_skip_behavior() {
    // OBJLoader consumes but does not parse the optional fourth v / third vt token.
    let model = import_obj_bytes(
        b"v 0 0 0 ignored\nv 1 0 0 ignored\nv 0 1 0 ignored\nvt 0 0 ignored\nvt 1 0 ignored\nvt 0 1 ignored\nf 1/1 2/2 3/3\n",
        "quirk.obj",
        &ResourceMap::default(),
        &ImportOptions::default(),
    )
    .unwrap();
    assert_eq!(model.triangle_count(), 1);
}

#[test]
fn resources_reject_escape_paths_and_kmz_without_obj_is_explicitly_unsupported() {
    let mut resources = ResourceMap::default();
    assert!(resources.insert("../outside.mtl", Vec::new()).is_err());

    let mut archive = ZipWriter::new(Cursor::new(Vec::new()));
    archive
        .start_file("doc.kml", SimpleFileOptions::default())
        .unwrap();
    archive.write_all(b"<kml/>").unwrap();
    archive
        .start_file("models/model.dae", SimpleFileOptions::default())
        .unwrap();
    archive.write_all(b"<COLLADA/>").unwrap();
    let bytes = archive.finish().unwrap().into_inner();
    let error = import_obj_archive_bytes(&bytes, None, &ImportOptions::default()).unwrap_err();
    assert!(matches!(error, ImportError::NoObjEntry));
}

#[test]
fn archive_entry_count_is_limited_before_extraction() {
    let mut archive = ZipWriter::new(Cursor::new(Vec::new()));
    archive
        .start_file("first.obj", SimpleFileOptions::default())
        .unwrap();
    archive.write_all(b"v 0 0 0\n").unwrap();
    archive
        .start_file("second.mtl", SimpleFileOptions::default())
        .unwrap();
    archive.write_all(b"newmtl x\n").unwrap();
    let bytes = archive.finish().unwrap().into_inner();
    let mut options = ImportOptions::default();
    options.limits.max_archive_entries = 1;
    let error = import_obj_archive_bytes(&bytes, None, &options).unwrap_err();
    assert!(matches!(error, ImportError::Limit("archive entry count")));
}

#[test]
fn official_fixture_is_stable_when_read_as_bytes() {
    let path = source_root().join("test/com/eteks/sweethome3d/junit/resources/test.obj");
    let bytes = fs::read(path).unwrap();
    let model = import_obj_bytes(
        &bytes,
        "test.obj",
        &ResourceMap::default(),
        &ImportOptions::default(),
    )
    .unwrap();
    assert_eq!(model.triangle_count(), 24);
}

#[test]
fn authored_optics_requires_explicit_valid_intent_ior_and_fractional_alpha() {
    use sh3d_import::OpticalSurfaceMode;
    let obj = b"mtllib optic.mtl\nv 0 0 0\nv 1 0 0\nv 0 1 0\nusemtl prism\nf 1 2 3\n";
    let load = |mtl: &str| {
        let mut resources = ResourceMap::default();
        resources
            .insert("optic.mtl", mtl.as_bytes().to_vec())
            .unwrap();
        import_obj_bytes(obj, "optic.obj", &resources, &ImportOptions::default())
    };
    let legacy = load("newmtl prism\nNi 1.5\nd .24\nillum 9\n").unwrap();
    assert_eq!(legacy.materials[1].optical_surface_mode, None);
    assert_eq!(legacy.materials[1].optical_density, Some(1.5));
    for (token, mode) in [
        ("thin", OpticalSurfaceMode::Thin),
        ("solid", OpticalSurfaceMode::Solid),
    ] {
        let explicit = load(&format!(
            "newmtl prism\nsh3d_optics {token}\nNi 1.5\nd .24\nillum 9\n"
        ))
        .unwrap();
        assert_eq!(explicit.materials[1].optical_surface_mode, Some(mode));
        assert_ne!(explicit.canonical_hash(), legacy.canonical_hash());
        assert_eq!(explicit.groups, legacy.groups);
    }
    for body in [
        "sh3d_optics unknown\nNi 1.5\nd .24",
        "sh3d_optics solid\nd .24",
        "sh3d_optics thin\nNi .99\nd .24",
        "sh3d_optics solid\nNi 3.01\nd .24",
        "sh3d_optics solid\nNi NaN\nd .24",
        "sh3d_optics solid\nNi inf\nd .24",
        "sh3d_optics solid\nNi 1e99\nd .24",
        "sh3d_optics solid\nNi 1.5\nd 0",
        "sh3d_optics thin\nNi 1.5\nd .999",
        "sh3d_optics solid\nNi 1.5\nd 1",
    ] {
        let error = load(&format!("newmtl prism\n{body}\n")).unwrap_err();
        assert!(
            matches!(&error, ImportError::Format { line, message } if *line >= 2 && message.contains("prism")),
            "{error}"
        );
    }
    for value in [1.0, 3.0] {
        let model = load(&format!(
            "newmtl prism\nNi {value}\nd .24\nsh3d_optics solid\n"
        ))
        .unwrap();
        assert_eq!(model.materials[1].optical_density, Some(value));
    }
}
