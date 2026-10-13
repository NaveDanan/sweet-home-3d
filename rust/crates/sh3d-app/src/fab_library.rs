//! Packages converted Fab objects as a regular, portable SH3F library.

use crate::fab_import::{FabImportError, PreparedFabFurniture};
use std::fs::File;
use std::io::{Cursor, Read, Write};
use std::path::Path;
use zip::{ZipArchive, ZipWriter, write::SimpleFileOptions};

/// Restores the source record when a converted library is installed or reopened.
pub fn library_asset_provenance(
    item: &sh3d_catalog::CatalogItem,
) -> Option<sh3d_io::AssetProvenance> {
    let sh3d_catalog::CatalogContentLocator::ArchiveEntry {
        archive_path,
        entry,
    } = &item.model.locator
    else {
        return None;
    };
    let parent = entry.rsplit_once('/').map_or("", |(parent, _)| parent);
    let name = if parent.is_empty() {
        "asset-provenance.json".to_owned()
    } else {
        format!("{parent}/asset-provenance.json")
    };
    let mut archive = ZipArchive::new(File::open(archive_path).ok()?).ok()?;
    let file = archive.by_name(&name).ok()?;
    if file.size() > 256 * 1024 {
        return None;
    }
    let mut bytes = Vec::new();
    file.take(256 * 1024 + 1).read_to_end(&mut bytes).ok()?;
    if bytes.len() > 256 * 1024 {
        return None;
    }
    serde_json::from_slice(&bytes).ok()
}

/// Each selected object gets its own model, icon, centimeter dimensions and
/// named MTL surfaces. PBR maps remain beside the model, including maps that
/// are intentionally not exposed as decorating textures.
pub fn write_furniture_library(
    path: &Path,
    pieces: &[&PreparedFabFurniture],
) -> Result<(), FabImportError> {
    if pieces.is_empty() {
        return Err(FabImportError::UnsupportedContent("no selected furniture"));
    }
    let mut temporary = tempfile::NamedTempFile::new_in(path.parent().unwrap_or(Path::new(".")))?;
    {
        let mut output = ZipWriter::new(temporary.as_file_mut());
        let options =
            SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
        let mut properties = String::from("name=Converted Fab furniture\n");
        for (offset, prepared) in pieces.iter().enumerate() {
            let index = offset + 1;
            let piece = &prepared.furniture;
            let prefix = format!("piece-{index}");
            let model_path = piece
                .model_path()
                .ok_or(FabImportError::UnsupportedContent("no model"))?;
            let mut model = ZipArchive::new(File::open(model_path)?)
                .map_err(|source| FabImportError::Archive { source })?;
            let mut model_entry = None;
            for entry in 0..model.len() {
                let mut file = model
                    .by_index(entry)
                    .map_err(|source| FabImportError::Archive { source })?;
                if file.is_dir() {
                    continue;
                }
                let name = file.name().to_owned();
                if name.ends_with(".obj") {
                    model_entry = Some(name.clone());
                }
                let mut bytes = Vec::new();
                file.read_to_end(&mut bytes)?;
                output
                    .start_file(format!("{prefix}/{name}"), options)
                    .map_err(|source| FabImportError::Archive { source })?;
                output.write_all(&bytes)?;
            }
            let model_entry =
                model_entry.ok_or(FabImportError::UnsupportedContent("no converted OBJ"))?;
            let mut icon = Cursor::new(Vec::new());
            piece
                .preview_image()
                .ok_or(FabImportError::UnsupportedContent("no preview"))?
                .write_to(&mut icon, image::ImageFormat::Png)?;
            output
                .start_file(format!("{prefix}/icon.png"), options)
                .map_err(|source| FabImportError::Archive { source })?;
            output.write_all(icon.get_ref())?;
            let digest = prepared
                .visual_asset_content_digest
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect::<String>();
            for (key, value) in [
                ("id", format!("fab-{digest}")),
                ("name", piece.name.clone()),
                ("category", piece.category.clone()),
                ("creator", piece.creator.clone()),
                ("icon", format!("/{prefix}/icon.png")),
                ("model", format!("/{prefix}/{model_entry}")),
                ("width", piece.width.to_string()),
                ("depth", piece.depth.to_string()),
                ("height", piece.height.to_string()),
                ("elevation", piece.elevation.to_string()),
                ("movable", "true".into()),
                ("doorOrWindow", "false".into()),
                ("resizable", "true".into()),
                ("deformable", "true".into()),
                ("texturable", "true".into()),
                ("multiPartModel", "true".into()),
            ] {
                property(&mut properties, &format!("{key}#{index}"), &value);
            }
            if let Some(url) = &prepared.provenance.source_url {
                property(&mut properties, &format!("information#{index}"), url);
            }
            if let Some(licence) = &prepared.provenance.licence {
                property(&mut properties, &format!("license#{index}"), &licence.label);
            }
            output
                .start_file(format!("{prefix}/asset-provenance.json"), options)
                .map_err(|source| FabImportError::Archive { source })?;
            output.write_all(
                &serde_json::to_vec_pretty(&prepared.provenance)
                    .expect("provenance is serializable"),
            )?;
        }
        output
            .start_file("PluginFurnitureCatalog.properties", options)
            .map_err(|source| FabImportError::Archive { source })?;
        output.write_all(properties.as_bytes())?;
        output
            .finish()
            .map_err(|source| FabImportError::Archive { source })?;
    }
    temporary.persist(path).map_err(|error| error.error)?;
    Ok(())
}

fn property(output: &mut String, key: &str, value: &str) {
    output.push_str(key);
    output.push('=');
    // Java properties use Latin-1 with UTF-16 escapes, including surrogate
    // pairs for supplementary characters in marketplace titles.
    for character in value.encode_utf16() {
        match character {
            10 => output.push_str("\\n"),
            13 => output.push_str("\\r"),
            9 => output.push_str("\\t"),
            92 => output.push_str("\\\\"),
            32 => output.push_str("\\ "),
            33..=126 => output.push(char::from_u32(u32::from(character)).unwrap()),
            _ => output.push_str(&format!("\\u{character:04x}")),
        }
    }
    output.push('\n');
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fab_import::FabFurnitureImportWorkflow;
    use crate::import_wizard::FurnitureImportTarget;
    use sh3d_workshop::testing::{TriangleGlb, solid_png};

    #[test]
    fn four_source_objects_become_four_textured_library_entries() {
        let directory = tempfile::tempdir().unwrap();
        let mut document: serde_json::Value = serde_json::from_str(
            &TriangleGlb::default()
                .with_material([1.0; 4], 1.0, 1.0)
                .with_texture_coordinates()
                .with_texture(solid_png(4, 4, [40, 200, 60]))
                .build_json_with_data_uri(),
        )
        .unwrap();
        let mut nodes = vec![
            serde_json::json!({"name":"Exporter", "children":[1]}),
            serde_json::json!({"name":"Scene", "children":[2,5,8,11]}),
        ];
        for i in 0..4 {
            let first = nodes.len();
            nodes.push(serde_json::json!({"name":format!("Furniture {}", i + 1),
                "translation":[i as f32 * 2.0, 0.0, 0.0], "children":[first+1,first+2]}));
            nodes.push(serde_json::json!({"mesh":0}));
            nodes.push(serde_json::json!({"mesh":0,"translation":[0.0,0.0,0.5]}));
        }
        document["nodes"] = serde_json::json!(nodes);
        let source = directory.path().join("set.gltf");
        std::fs::write(&source, serde_json::to_vec(&document).unwrap()).unwrap();
        let provenance = sh3d_io::AssetProvenance {
            source_url: Some("https://www.fab.com/listings/test-furniture".into()),
            source_metadata: std::collections::BTreeMap::from([(
                "creator".into(),
                "Test Artist".into(),
            )]),
            licence: Some(sh3d_io::AssetLicenceIdentity {
                label: "Creative Commons Attribution".into(),
                version: Some("4.0".into()),
                url: Some("https://creativecommons.org/licenses/by/4.0/".into()),
            }),
            ..Default::default()
        };
        std::fs::write(
            source.with_extension("gltf.asset-provenance.json"),
            serde_json::to_vec(&provenance).unwrap(),
        )
        .unwrap();
        let prepared = FabFurnitureImportWorkflow::default()
            .prepare_selected_asset(&source, FurnitureImportTarget::Home, "Fab furniture")
            .unwrap();
        assert_eq!(
            prepared.library_parts.len(),
            4,
            "material meshes stay inside their source objects"
        );
        let library = directory.path().join("set.sh3f");
        write_furniture_library(
            &library,
            &prepared.library_entries().iter().collect::<Vec<_>>(),
        )
        .unwrap();
        let catalog =
            sh3d_catalog::load_furniture_library(&library, &sh3d_catalog::CatalogLocale::en_us())
                .unwrap();
        assert_eq!(catalog.items.len(), 4);
        for (i, item) in catalog.items.iter().enumerate() {
            assert_eq!(item.name, format!("Furniture {}", i + 1));
            assert_eq!(item.creator.as_deref(), Some("Test Artist"));
            assert_eq!(library_asset_provenance(item), Some(provenance.clone()));
            let content = crate::import_wizard::catalog_content_entries(&item.model).unwrap();
            assert!(
                content
                    .iter()
                    .all(|entry| entry.locator.starts_with("jar:file:"))
            );
            let selected = content.iter().find(|entry| entry.selected).unwrap();
            let sh3d_catalog::CatalogContentLocator::ArchiveEntry {
                archive_path,
                entry,
            } = &item.model.locator
            else {
                panic!("expected an archive model");
            };
            assert_eq!(
                selected.locator,
                sh3d_content::jar_entry_url(archive_path, entry).unwrap()
            );
            assert!((item.width - 100.0).abs() < 0.01);
            assert!((item.depth - 50.0).abs() < 0.01);
            assert!((item.height - 100.0).abs() < 0.01);
            assert!(item.resizable && item.deformable && item.texturable && item.movable);
            let prefix = format!("piece-{}", i + 1);
            let mut zip = ZipArchive::new(File::open(&library).unwrap()).unwrap();
            let mut mtl = String::new();
            let name = zip
                .file_names()
                .find(|name| name.starts_with(&prefix) && name.ends_with(".mtl"))
                .unwrap()
                .to_owned();
            zip.by_name(&name)
                .unwrap()
                .read_to_string(&mut mtl)
                .unwrap();
            assert!(mtl.contains("Kd 1 1 1") && mtl.contains("map_Kd ") && mtl.contains("Pm 1"));
            let preview = prepared.library_parts[i].furniture.preview_image().unwrap();
            assert!(
                preview
                    .pixels()
                    .any(|p| p[3] == 255 && p[1] > 90 && p[1] > p[0])
            );
        }
    }
}
