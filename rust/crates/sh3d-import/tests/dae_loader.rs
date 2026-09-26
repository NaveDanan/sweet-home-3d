//! Oracle fixtures: r9047 `DAELoader.java` and its bundled `test.dae`.

use std::fs;
use std::io::{Cursor, Write};
use std::path::PathBuf;

use glam::Vec3;
use sh3d_import::{
    ImportError, ImportOptions, ResourceMap, import_dae_archive_bytes, import_dae_bytes,
    import_dae_path,
};
use zip::ZipWriter;
use zip::write::SimpleFileOptions;

fn source_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../..")
        .join("sweethome3d-code-r9047-trunk/SweetHome3D")
}

#[test]
fn java_source_contract_is_pinned() {
    let source =
        fs::read_to_string(source_root().join("src/com/eteks/sweethome3d/j3d/DAELoader.java"))
            .unwrap();
    for assertion in [
        "if (!version.startsWith(\"1.4\"))",
        "this.meterScale * 100",
        "axisTransform.rotX(-Math.PI / 2)",
        "axisTransform.rotZ(Math.PI / 2)",
        "transformGroup.getTransform(transform);",
        "transform.mul(transformMultiplier);",
        "new NormalGenerator(Math.PI / 2).generateNormals(geometryInfo);",
        "All texture coordinates are considered to belong to the same set",
    ] {
        assert!(
            source.contains(assertion),
            "missing oracle assertion: {assertion}"
        );
    }
}

#[test]
fn official_java_dae_fixture_has_stable_centered_centimeter_geometry() {
    let path = source_root().join("test/com/eteks/sweethome3d/junit/resources/test.dae");
    let model = import_dae_path(path, &ImportOptions::default()).unwrap();
    assert_eq!(model.triangle_count(), 16);
    assert_eq!(model.groups.len(), 2);
    assert_eq!(model.groups[0].name, "SketchUp");
    assert_eq!(model.groups[1].name, "image_0");
    assert_eq!(model.materials[1].name, "material_0");
    let bounds = model.bounds.unwrap();
    assert!(bounds.minimum.abs_diff_eq(-bounds.maximum, 0.000_1));
    assert!(
        bounds
            .size
            .abs_diff_eq(Vec3::new(133.170, 70.150, 163.660), 0.02)
    );
    assert_eq!(model.canonical_hash(), 10_369_470_532_031_837_574);
}

#[test]
fn transforms_material_uv_and_zip_relative_texture_are_preserved() {
    let dae = br##"<?xml version="1.0"?>
<COLLADA version="1.4.1"><asset><unit meter="0.01"/><up_axis>Z_UP</up_axis></asset>
<library_images><image id="img"><init_from>textures/a%23b.png</init_from></image></library_images>
<library_effects><effect id="fx"><profile_COMMON>
<newparam sid="surface"><surface type="2D"><init_from>img</init_from></surface></newparam>
<newparam sid="sampler"><sampler2D><source>surface</source></sampler2D></newparam>
<technique><phong><ambient><color>.1 .2 .3 1</color></ambient><diffuse><texture texture="sampler"/></diffuse>
<specular><color>.7 .8 .9 1</color></specular><shininess><float>42</float></shininess>
<transparent opaque="A_ONE"><color>1 1 1 .5</color></transparent><transparency><float>.5</float></transparency>
</phong></technique></profile_COMMON></effect></library_effects>
<library_materials><material id="mat" name="paint"><instance_effect url="#fx"/></material></library_materials>
<library_geometries><geometry id="geo"><mesh>
<source id="pos"><float_array>0 0 0  2 0 0  2 1 0  0 1 0</float_array><technique_common><accessor stride="3"/></technique_common></source>
<source id="uv"><float_array>0 0  1 0  1 1  0 1</float_array><technique_common><accessor stride="2"/></technique_common></source>
<vertices id="verts"><input semantic="POSITION" source="#pos"/></vertices>
<polylist material="slot"><input semantic="VERTEX" source="#verts" offset="0"/><input semantic="TEXCOORD" source="#uv" offset="1"/>
<vcount>4</vcount><p>0 0 1 1 2 2 3 3</p></polylist></mesh></geometry></library_geometries>
<library_visual_scenes><visual_scene id="scene"><node name="named"><translate>5 0 0</translate><scale>2 3 1</scale>
<instance_geometry url="#geo"><bind_material><technique_common><instance_material symbol="slot" target="#mat"/></technique_common></bind_material></instance_geometry>
</node></visual_scene></library_visual_scenes><scene><instance_visual_scene url="#scene"/></scene></COLLADA>"##;
    let mut archive = ZipWriter::new(Cursor::new(Vec::new()));
    archive
        .start_file("models/model.dae", SimpleFileOptions::default())
        .unwrap();
    archive.write_all(dae).unwrap();
    archive
        .start_file("models/textures/a#b.png", SimpleFileOptions::default())
        .unwrap();
    archive.write_all(b"fake-image").unwrap();
    let bytes = archive.finish().unwrap().into_inner();
    let model = import_dae_archive_bytes(&bytes, None, &ImportOptions::default()).unwrap();
    assert_eq!(model.triangle_count(), 2);
    assert_eq!(model.groups[0].name, "named");
    assert_eq!(model.groups[0].shapes[0].material, "paint");
    assert!(
        model.groups[0].shapes[0]
            .geometry
            .clone()
            .triangles_have_uvs()
    );
    let material = &model.materials[1];
    assert_eq!(material.ambient, [0.1, 0.2, 0.3]);
    assert_eq!(material.specular, [0.7, 0.8, 0.9]);
    assert_eq!(material.shininess, 42.0);
    assert_eq!(material.opacity, 0.25);
    assert_eq!(
        material.diffuse_map.as_ref().unwrap().name,
        "models/textures/a#b.png"
    );
    assert!(
        model
            .bounds
            .unwrap()
            .size
            .abs_diff_eq(Vec3::new(4.0, 0.0, 3.0), 0.000_01)
    );
    assert_eq!(model.canonical_hash(), 10_913_639_373_552_576_728);
}

#[test]
fn polygons_with_holes_follow_geometry_info_contour_semantics() {
    let dae = br##"<COLLADA version="1.4.1">
<library_geometries><geometry id="g"><mesh>
<source id="p"><float_array>0 0 0 4 0 0 4 4 0 0 4 0 1 1 0 3 1 0 3 3 0 1 3 0</float_array>
<technique_common><accessor stride="3"/></technique_common></source>
<vertices id="v"><input semantic="POSITION" source="#p"/></vertices>
<polygons><input semantic="VERTEX" source="#v"/><ph><p>0 1 2 3</p><h>4 7 6 5</h></ph></polygons>
</mesh></geometry></library_geometries>
<library_visual_scenes><visual_scene id="s"><node name="ring"><instance_geometry url="#g"/></node></visual_scene></library_visual_scenes>
<scene><instance_visual_scene url="#s"/></scene></COLLADA>"##;
    let model = import_dae_bytes(
        dae,
        "ring.dae",
        &ResourceMap::default(),
        &ImportOptions::default(),
    )
    .unwrap();
    assert_eq!(model.triangle_count(), 8);
    let sh3d_import::ImportedGeometry::Triangles(mesh) = &model.groups[0].shapes[0].geometry else {
        panic!("expected triangles");
    };
    let area: f32 = mesh
        .vertices
        .chunks_exact(3)
        .map(|triangle| {
            (triangle[1].position - triangle[0].position)
                .cross(triangle[2].position - triangle[0].position)
                .length()
                * 0.5
        })
        .sum();
    assert!((area - 120_000.0).abs() < 0.1, "area was {area}");
}

trait GeometryTestExt {
    fn triangles_have_uvs(&self) -> bool;
}

impl GeometryTestExt for sh3d_import::ImportedGeometry {
    fn triangles_have_uvs(&self) -> bool {
        match self {
            Self::Triangles(mesh) => mesh
                .vertices
                .iter()
                .all(|vertex| vertex.texture_coordinate.is_some()),
            Self::Lines(_) => false,
        }
    }
}

#[test]
fn malformed_version_indices_and_xml_limits_are_bounded() {
    let resources = ResourceMap::default();
    let error = import_dae_bytes(
        br#"<COLLADA version="1.5.0"/>"#,
        "bad.dae",
        &resources,
        &ImportOptions::default(),
    )
    .unwrap_err();
    assert!(matches!(error, ImportError::DaeFormat(_)));

    let invalid_index = br##"<COLLADA version="1.4.1">
<library_geometries><geometry id="g"><mesh><source id="p"><float_array>0 0 0 1 0 0 0 1 0</float_array>
<technique_common><accessor stride="3"/></technique_common></source><vertices id="v"><input semantic="POSITION" source="#p"/></vertices>
<triangles><input semantic="VERTEX" source="#v"/><p>0 1 9</p></triangles></mesh></geometry></library_geometries>
<library_visual_scenes><visual_scene id="s"><node><instance_geometry url="#g"/></node></visual_scene></library_visual_scenes>
<scene><instance_visual_scene url="#s"/></scene></COLLADA>"##;
    let error = import_dae_bytes(
        invalid_index,
        "indices.dae",
        &resources,
        &ImportOptions::default(),
    )
    .unwrap_err();
    assert!(matches!(error, ImportError::DaeFormat(_)));

    let mut options = ImportOptions::default();
    options.limits.max_xml_elements = 1;
    let error = import_dae_bytes(
        br#"<COLLADA version="1.4.1"><asset/></COLLADA>"#,
        "large.dae",
        &resources,
        &options,
    )
    .unwrap_err();
    assert!(matches!(error, ImportError::Limit("DAE XML element count")));
}

#[test]
fn immutable_real_fixture_contains_no_dae_model_to_gate() {
    let path = PathBuf::from(r"C:\Users\naved\OneDrive\Documents\our-new-home-v2.sh3d");
    if !path.exists() {
        return;
    }
    let bytes = fs::read(path).unwrap();
    let error = import_dae_archive_bytes(&bytes, None, &ImportOptions::default()).unwrap_err();
    assert!(matches!(error, ImportError::NoDaeEntry));
}
