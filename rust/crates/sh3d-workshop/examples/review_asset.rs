//! Render cardinal views, export a measured SH3F and verify its OBJ bundle.
use sh3d_workshop::*;
use std::path::PathBuf;
fn main() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let args: Vec<_> = std::env::args_os().collect();
    let path = PathBuf::from(
        args.get(1)
            .ok_or("usage: review_asset model.glb output-folder [width depth height]")?,
    );
    let folder = PathBuf::from(args.get(2).ok_or("output folder required")?);
    std::fs::create_dir_all(&folder)?;
    let glb = std::fs::read(path)?;
    let mut decoded = decode_gltf(&glb, &GltfLimits::default())?;
    println!(
        "Source: {} triangles, {} textures, {:?}",
        decoded.asset.triangle_count(),
        decoded.asset.textures.len(),
        decoded.diagnostics
    );
    decoded.asset.simplify_to_triangle_budget(100_000);
    decoded.asset.center_on_ground();
    let asset = decoded.asset;
    let dim = |i: usize, fallback: f32| {
        args.get(i)
            .and_then(|s| s.to_str())
            .and_then(|s| s.parse().ok())
            .unwrap_or(fallback)
    };
    let dimensions = AssetDimensions {
        width: dim(3, 80.0),
        depth: dim(4, 66.0),
        height: dim(5, 270.0),
    };
    let name = args
        .get(6)
        .and_then(|name| name.to_str())
        .unwrap_or("Display cabinet");
    let measured = asset.with_dimensions(dimensions);
    let mut contact = image::RgbaImage::new(1280, 960);
    for (index, (label, yaw)) in [
        ("front", 0.0),
        ("right", 90.0_f32),
        ("back", 180.0),
        ("three-quarter", 40.0),
    ]
    .into_iter()
    .enumerate()
    {
        let frame = render_preview(
            &measured,
            &PreviewOptions {
                width: 640,
                height: 480,
                yaw: yaw.to_radians(),
                pitch: -0.08,
                background: [245, 245, 245, 255],
                ..PreviewOptions::default()
            },
        );
        frame.save(folder.join(format!("{label}.png")))?;
        image::imageops::replace(
            &mut contact,
            &frame,
            (index % 2) as i64 * 640,
            (index / 2) as i64 * 480,
        );
    }
    contact.save(folder.join("comparison.png"))?;
    let library = library::furniture_library(
        &asset,
        &library::LibraryMetadata {
            name,
            category: "Workshop",
            creator: "",
            dimensions,
            generator: decoded.generator.as_deref().unwrap_or("local model"),
        },
        &glb,
    )?;
    std::fs::write(folder.join("display-cabinet.sh3f"), &library)?;
    let bundle = write_bundle(&asset, &BundleOptions::default())?;
    let imported = sh3d_import::import_obj_archive_bytes(
        &bundle.to_zip()?,
        None,
        &sh3d_import::ImportOptions::default(),
    )?;
    assert!(imported.triangle_count() > 0);
    assert!(imported.materials.iter().any(|m| m.diffuse_map.is_some()));
    println!(
        "Verified: {} triangles, {} textures, SH3F {} bytes, dimensions {:?}",
        imported.triangle_count(),
        asset.textures.len(),
        library.len(),
        dimensions
    );
    Ok(())
}
