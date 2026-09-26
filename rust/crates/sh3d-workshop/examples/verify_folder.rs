//! Verifies that every generated ZIP reimports through Sweet Home 3D's OBJ loader.

use sh3d_import::{ImportOptions, import_obj_archive_bytes};
use std::path::PathBuf;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let root = PathBuf::from(
        std::env::args_os()
            .nth(1)
            .ok_or("usage: verify_folder <generated-assets-folder>")?,
    );
    let mut verified = 0;
    for folder in std::fs::read_dir(&root)? {
        let folder = folder?.path();
        if !folder.is_dir() {
            continue;
        }
        let zip = std::fs::read_dir(&folder)?
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .find(|path| path.extension().is_some_and(|extension| extension == "zip"))
            .ok_or_else(|| format!("{} has no ZIP bundle", folder.display()))?;
        let imported =
            import_obj_archive_bytes(&std::fs::read(&zip)?, None, &ImportOptions::default())?;
        let bounds = imported.bounds.ok_or("imported asset has no bounds")?;
        if imported.triangle_count() == 0
            || imported
                .materials
                .iter()
                .all(|material| material.diffuse_map.is_none())
        {
            return Err(format!("{} did not import as textured geometry", zip.display()).into());
        }
        println!(
            "{}: triangles={} materials={} size=({:.3}, {:.3}, {:.3}) hash={:016x}",
            zip.display(),
            imported.triangle_count(),
            imported.materials.len(),
            bounds.size.x,
            bounds.size.y,
            bounds.size.z,
            imported.canonical_hash(),
        );
        verified += 1;
    }
    if verified != 4 {
        return Err(format!("expected 4 independent assets, verified {verified}").into());
    }
    Ok(())
}
