//! End-to-end pipeline checks for the Furniture Workshop.
//!
//! These tests follow one asset the whole way: a generated GLB is decoded,
//! edited the way the workshop window edits it, written as an OBJ bundle, and
//! then read back with the application's own model importer. That last step is
//! the one that matters — a bundle the importer can't read would fail only
//! later, when the piece reached the catalog.

use sh3d_import::{ImportOptions, import_obj_archive_bytes};
use sh3d_workshop::testing::{TriangleGlb, solid_png};
use sh3d_workshop::{
    BundleOptions, GltfLimits, PreviewOptions, SourceImage, decode_gltf, render_preview,
    write_bundle,
};

/// Decodes the fixture the way a backend would after downloading it.
fn decoded_asset(glb: &[u8]) -> sh3d_workshop::WorkshopAsset {
    let mut asset = decode_gltf(glb, &GltfLimits::default())
        .expect("the generated container decodes")
        .asset;
    asset.center_on_ground();
    asset
}

#[test]
fn a_generated_asset_survives_the_round_trip_into_the_model_importer() {
    let glb = TriangleGlb::default()
        .with_material([0.6, 0.4, 0.2, 1.0], 0.0, 0.5)
        .with_texture(solid_png(8, 8, [200, 120, 40]))
        .build();
    let asset = decoded_asset(&glb);
    assert_eq!(asset.materials.len(), 1);
    assert_eq!(
        asset.textures.len(),
        1,
        "the embedded atlas is carried over"
    );
    assert_eq!(asset.materials[0].diffuse_texture, Some(0));

    let bundle = write_bundle(
        &asset,
        &BundleOptions {
            name: "generated armchair".to_owned(),
            ..BundleOptions::default()
        },
    )
    .expect("the bundle is written");
    assert_eq!(bundle.model_name, "generated-armchair.obj");

    // Read the packaged bundle back with the importer the catalog uses.
    let archive = bundle.to_zip().expect("the bundle packages");
    let imported = import_obj_archive_bytes(
        &archive,
        Some(&bundle.model_name),
        &ImportOptions::default(),
    )
    .expect("the application's importer reads the bundle");

    let bounds = imported.bounds.expect("the imported model has geometry");
    assert!(bounds.size.x > 0.0 && bounds.size.y > 0.0);
    // The importer prepends its own default material, so find ours by name.
    let material = imported
        .materials
        .iter()
        .find(|material| material.name == "surface")
        .expect("the written material is present");
    // The MTL and its texture must resolve from inside the same archive.
    assert!(
        material.diffuse_map.is_some(),
        "the texture referenced by map_Kd must resolve"
    );
    assert!((material.diffuse[0] - asset.materials[0].diffuse[0]).abs() < 1.0e-3);
}

#[test]
fn material_edits_reach_the_written_material_library() {
    let mut asset = decoded_asset(&TriangleGlb::default().build());

    // Mirror what the window's material editor does.
    asset.materials[0].set_base_color([0.1, 0.2, 0.8]);
    asset.materials[0].set_physical(1.0, 0.15);
    asset.materials[0].opacity = 0.5;

    let bundle = write_bundle(&asset, &BundleOptions::default()).expect("bundle");
    let archive = bundle.to_zip().expect("zip");
    let imported = import_obj_archive_bytes(
        &archive,
        Some(&bundle.model_name),
        &ImportOptions::default(),
    )
    .expect("import");

    let material = imported
        .materials
        .iter()
        .find(|material| material.name == "surface")
        .expect("the edited material is present");
    // A fully metallic surface carries its colour in the specular channel, and
    // that projection has to survive all the way into the imported material.
    assert!(
        (material.specular[2] - 0.8).abs() < 1.0e-2,
        "specular was {:?}",
        material.specular
    );
    assert!((material.opacity - 0.5).abs() < 1.0e-3);
    assert!(material.shininess > 1.0);
    assert!((material.roughness - 0.15).abs() < 1.0e-3);
    assert!((material.metallic - 1.0).abs() < 1.0e-3);
}

#[test]
fn an_untextured_asset_still_produces_an_importable_bundle() {
    let asset = decoded_asset(&TriangleGlb::default().build());
    assert!(asset.textures.is_empty());

    let bundle = write_bundle(&asset, &BundleOptions::default()).expect("bundle");
    assert!(
        !bundle.files.keys().any(|name| name.ends_with(".png")),
        "no texture files are written when none are used"
    );

    let archive = bundle.to_zip().expect("zip");
    let imported = import_obj_archive_bytes(
        &archive,
        Some(&bundle.model_name),
        &ImportOptions::default(),
    )
    .expect("import");
    assert!(imported.bounds.is_some());
    let material = imported
        .materials
        .iter()
        .find(|material| material.name == "surface")
        .expect("the written material is present");
    assert!(material.diffuse_map.is_none());
}

#[test]
fn the_preview_and_the_written_bundle_describe_the_same_asset() {
    let asset = decoded_asset(
        &TriangleGlb::default()
            .with_texture(solid_png(4, 4, [30, 200, 90]))
            .build(),
    );

    // The preview must render something for an asset that is about to be
    // written, otherwise the window would show an empty frame for a valid piece.
    let preview = render_preview(&asset, &PreviewOptions::default());
    assert!(
        preview.pixels().any(|pixel| pixel[3] > 0),
        "the preview draws the generated geometry"
    );

    let bundle = write_bundle(&asset, &BundleOptions::default()).expect("bundle");
    let obj = String::from_utf8(bundle.files[&bundle.model_name].clone()).expect("utf-8");
    let vertices = obj.lines().filter(|line| line.starts_with("v ")).count();
    assert_eq!(vertices, asset.vertex_count());
}

#[test]
fn a_generated_piece_rests_on_the_ground_plane_at_its_footprint_centre() {
    // Whatever origin the generator used, the catalog expects the model to sit
    // on Y = 0 so its elevation is meaningful.
    let asset = decoded_asset(
        &TriangleGlb::default()
            .with_translation([12.0, 34.0, -56.0])
            .build(),
    );
    let bounds = asset.bounds().expect("bounds");

    assert!(bounds.minimum.y.abs() < 1.0e-5);
    assert!(bounds.center().x.abs() < 1.0e-5);
    assert!(bounds.center().z.abs() < 1.0e-5);
}

#[test]
fn workshop_test_photos_all_decode_and_normalize_to_png() {
    let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../testing-workshop");
    let mut tested = 0;
    for entry in std::fs::read_dir(&folder).expect("testing-workshop folder") {
        let path = entry.expect("photo entry").path();
        if !path.is_file() {
            continue;
        }
        let source = SourceImage::new(
            path.file_name().unwrap().to_string_lossy(),
            std::fs::read(&path).expect("photo bytes"),
        );
        let normalized = source
            .normalized_for_inference()
            .unwrap_or_else(|error| panic!("{} must decode: {error}", path.display()));
        assert_eq!(normalized.media_type(), "image/png", "{}", path.display());
        assert!(normalized.is_decodable(), "{}", path.display());
        tested += 1;
    }
    assert_eq!(tested, 4, "the full workshop fixture set is covered");
}
