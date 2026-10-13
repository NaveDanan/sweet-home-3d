//! Convert a locally downloaded neutral model into a portable furniture library.
//! Run with: cargo run -p sh3d-app --example convert_fab_library -- input.zip output.sh3f

use sh3d_app::fab_import::FabFurnitureImportWorkflow;
use sh3d_app::fab_library::write_furniture_library;
use sh3d_app::import_wizard::FurnitureImportTarget;
use std::path::PathBuf;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut arguments = std::env::args_os().skip(1);
    let input = PathBuf::from(
        arguments
            .next()
            .ok_or("provide a downloaded GLB, glTF or ZIP")?,
    );
    let output = PathBuf::from(
        arguments
            .next()
            .ok_or("provide the destination .sh3f path")?,
    );
    if output.exists() {
        return Err("destination already exists; choose a new path".into());
    }
    let workflow = FabFurnitureImportWorkflow::default();
    let prepared = if input
        .extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("zip"))
    {
        let archive = workflow.open_downloaded_archive(&input)?;
        if !archive.is_unambiguous() {
            return Err("archive contains multiple models; select a model in the app".into());
        }
        archive.prepare(0, FurnitureImportTarget::Catalog, "Fab furniture")?
    } else {
        workflow.prepare_selected_asset(&input, FurnitureImportTarget::Catalog, "Fab furniture")?
    };
    let pieces = prepared.library_entries().iter().collect::<Vec<_>>();
    for part in &pieces {
        let piece = &part.furniture;
        println!(
            "{}: {:.2} × {:.2} × {:.2} cm; {} surface textures",
            piece.name,
            piece.width,
            piece.depth,
            piece.height,
            part.catalog_textures.len()
        );
    }
    write_furniture_library(&output, &pieces)?;
    println!("Saved {} entries to {}", pieces.len(), output.display());
    Ok(())
}
