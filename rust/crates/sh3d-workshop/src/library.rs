//! Portable furniture libraries, including the original generated PBR GLB.
use crate::{
    AssetDimensions, BundleOptions, PreviewOptions, WorkshopAsset, render_preview, write_bundle,
};
use std::io::{Cursor, Write};

pub struct LibraryMetadata<'a> {
    pub name: &'a str,
    pub category: &'a str,
    pub creator: &'a str,
    pub dimensions: AssetDimensions,
    pub generator: &'a str,
}

pub fn furniture_library(
    asset: &WorkshopAsset,
    meta: &LibraryMetadata<'_>,
    original_glb: &[u8],
) -> Result<Vec<u8>, Box<dyn std::error::Error + Send + Sync>> {
    if meta.name.trim().is_empty() {
        return Err("Furniture needs a name".into());
    }
    if ![
        meta.dimensions.width,
        meta.dimensions.depth,
        meta.dimensions.height,
    ]
    .iter()
    .all(|v| v.is_finite() && *v > 0.0)
    {
        return Err("Furniture dimensions must be positive".into());
    }
    asset.validate(&crate::AssetLimits::default())?;
    let bundle = write_bundle(
        asset,
        &BundleOptions {
            name: "model".to_owned(),
            header: meta.generator.to_owned(),
            include_normals: true,
        },
    )?;
    let mut bytes = Cursor::new(Vec::new());
    {
        let mut zip = zip::ZipWriter::new(&mut bytes);
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        for (name, data) in &bundle.files {
            zip.start_file(format!("furniture/{name}"), options)?;
            zip.write_all(data)?;
        }
        let mut icon = Cursor::new(Vec::new());
        render_preview(
            &asset.with_dimensions(meta.dimensions),
            &PreviewOptions::default(),
        )
        .write_to(&mut icon, image::ImageFormat::Png)?;
        zip.start_file("furniture/icon.png", options)?;
        zip.write_all(icon.get_ref())?;
        if !original_glb.is_empty() {
            zip.start_file("source/model.glb", options)?;
            zip.write_all(original_glb)?;
        }
        let mut properties = String::new();
        for (key, value) in [
            ("name", meta.name.to_owned()),
            ("name#1", meta.name.to_owned()),
            ("category#1", meta.category.to_owned()),
            ("creator#1", meta.creator.to_owned()),
            (
                "description#1",
                format!("Generated with {}", meta.generator),
            ),
            ("model#1", format!("/furniture/{}", bundle.model_name)),
            ("icon#1", "/furniture/icon.png".to_owned()),
            ("width#1", meta.dimensions.width.to_string()),
            ("depth#1", meta.dimensions.depth.to_string()),
            ("height#1", meta.dimensions.height.to_string()),
            ("movable#1", "true".to_owned()),
            ("doorOrWindow#1", "false".to_owned()),
        ] {
            property(&mut properties, key, &value);
        }
        zip.start_file("PluginFurnitureCatalog.properties", options)?;
        zip.write_all(properties.as_bytes())?;
        zip.start_file("source/generation.json", options)?;
        zip.write_all(&serde_json::to_vec_pretty(&serde_json::json!({
            "generator":meta.generator, "name":meta.name,
            "width_cm":meta.dimensions.width,"depth_cm":meta.dimensions.depth,"height_cm":meta.dimensions.height,
            "original_glb":!original_glb.is_empty()
        }))?)?;
        zip.finish()?;
    }
    Ok(bytes.into_inner())
}

fn property(output: &mut String, key: &str, value: &str) {
    output.push_str(key);
    output.push('=');
    for c in value.encode_utf16() {
        match c {
            10 => output.push_str("\\n"),
            13 => output.push_str("\\r"),
            9 => output.push_str("\\t"),
            92 => output.push_str("\\\\"),
            32 => output.push_str("\\ "),
            33..=126 => output.push(char::from_u32(u32::from(c)).unwrap()),
            _ => output.push_str(&format!("\\u{c:04x}")),
        }
    }
    output.push('\n');
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;

    #[test]
    fn library_loads_with_exact_dimensions_unicode_names_and_embedded_textures() {
        let glb = crate::testing::TriangleGlb::default()
            .with_texture(crate::testing::solid_png(4, 4, [180, 90, 30]))
            .build();
        let asset = crate::decode_gltf(&glb, &crate::GltfLimits::default())
            .unwrap()
            .asset;
        let bytes = furniture_library(
            &asset,
            &LibraryMetadata {
                name: "ארון vitrine",
                category: "Workshop",
                creator: "Test",
                dimensions: AssetDimensions {
                    width: 80.0,
                    depth: 66.0,
                    height: 270.0,
                },
                generator: "test",
            },
            &glb,
        )
        .unwrap();
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("cabinet.sh3f");
        std::fs::write(&path, &bytes).unwrap();
        let catalog =
            sh3d_catalog::load_furniture_library(&path, &sh3d_catalog::CatalogLocale::en_us())
                .unwrap();
        assert_eq!(catalog.items.len(), 1);
        let piece = &catalog.items[0];
        assert_eq!(piece.name, "ארון vitrine");
        assert_eq!(
            (piece.width, piece.depth, piece.height),
            (80.0, 66.0, 270.0)
        );
        let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
        let mut preserved = Vec::new();
        zip.by_name("source/model.glb")
            .unwrap()
            .read_to_end(&mut preserved)
            .unwrap();
        assert_eq!(preserved, glb);
        let mut model_archive = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for i in 0..zip.len() {
            let mut file = zip.by_index(i).unwrap();
            if let Some(name) = file.name().strip_prefix("furniture/") {
                model_archive
                    .start_file(name, zip::write::SimpleFileOptions::default())
                    .unwrap();
                std::io::copy(&mut file, &mut model_archive).unwrap();
            }
        }
        let archive = model_archive.finish().unwrap().into_inner();
        let imported = sh3d_import::import_obj_archive_bytes(
            &archive,
            None,
            &sh3d_import::ImportOptions::default(),
        )
        .unwrap();
        assert!(imported.materials.iter().any(|m| m.diffuse_map.is_some()));
        assert_eq!(imported.triangle_count(), asset.triangle_count());
    }
}
