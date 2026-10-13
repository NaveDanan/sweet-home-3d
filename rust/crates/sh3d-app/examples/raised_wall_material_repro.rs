//! Build a read-only-source reproduction for many raised wall finishes.
use sh3d_app::materials::CachedMaterial;
use sh3d_core::finishes::{self, Surface, SurfaceTarget};
use std::{fs::File, path::PathBuf};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args_os().skip(1);
    let source = PathBuf::from(args.next().ok_or("source Home required")?);
    let output = PathBuf::from(args.next().ok_or("fresh output Home required")?);
    let material_arg = args
        .next()
        .ok_or("cached material JSON or stored:<id> required")?;
    let wall_count = args
        .next()
        .map(|n| n.to_string_lossy().parse::<usize>())
        .transpose()?;
    let depth_cm = args
        .next()
        .map(|n| n.to_string_lossy().parse::<f32>())
        .transpose()?;
    if output.exists() || source == output {
        return Err("Use a fresh reproduction output, never the original Home".into());
    }
    let mut home = sh3d_io::read_home(File::open(&source)?)?.home;
    let mut sources = sh3d_io::content_sources_from_archive(&home, &source)?;
    let (mut finish, maps) = if let Some(id) = material_arg.to_string_lossy().strip_prefix("stored:") {
        home.walls
            .iter()
            .flat_map(|wall| {
                [Surface::WallLeft, Surface::WallRight]
                    .into_iter()
                    .filter_map(|side| finishes::read(wall, side))
            })
            .find(|(finish, _)| finish.id == id)
            .ok_or("Stored finish not found in the reported Home")?
    } else {
        let material: CachedMaterial =
            serde_json::from_reader(File::open(PathBuf::from(material_arg))?)?;
        if !material.valid() || !material.maps.contains_key("height") {
            return Err(
                "The actual cached material must have valid map bytes and a height map".into(),
            );
        }
        for path in material.maps.values() {
            sources.insert(path.clone(), sh3d_content::ContentRef::file(path));
        }
        (
            material.record.finish(&material.quality),
            material.content_maps(),
        )
    };
    if !maps.contains_key("height") {
        return Err("Raised finish requires a height map".into());
    }
    if let Some(depth_cm) = depth_cm {
        if !depth_cm.is_finite() || !(0.0..=10.0).contains(&depth_cm) {
            return Err("Diagnostic depth must be finite and within 0 to 10 cm".into());
        }
        finish.mesh_depth_cm = depth_cm;
    }
    let targets: Vec<_> = home
        .walls
        .iter()
        .take(wall_count.unwrap_or(home.walls.len()))
        .flat_map(|wall| {
            [Surface::WallLeft, Surface::WallRight].map(|surface| SurfaceTarget {
                id: wall.id.clone(),
                surface,
            })
        })
        .collect();
    finishes::apply(&mut home, &targets, &finish, &maps)?;
    home.name = Some("Raised wall material crash reproduction".into());
    sh3d_io::save_sh3d(
        &output,
        &home,
        &sh3d_io::Sh3dWriteOptions {
            content: sh3d_io::Sh3dContentMode::IncludeAllContent(sources),
            ..Default::default()
        },
    )?;
    println!(
        "{}",
        serde_json::json!({
            "source_read_only": source, "output": output, "wall_faces": targets.len(),
            "material": finish.name, "quality": finish.quality,
            "mesh_depth_cm": finish.mesh_depth_cm, "pattern_cm": finish.size_cm,
        })
    );
    Ok(())
}
