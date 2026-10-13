//! Compare a generated GLB before and after the catalog triangle reduction.
use sh3d_workshop::*;
fn main() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let args: Vec<_> = std::env::args_os().collect();
    let bytes = std::fs::read(&args[1])?;
    let output = std::path::Path::new(&args[2]);
    std::fs::create_dir_all(output)?;
    let original = decode_gltf(&bytes, &GltfLimits::default())?.asset;
    for mesh in &original.meshes {
        let mut indices = vec![0; mesh.indices.len()];
        let positions = mesh
            .positions
            .iter()
            .map(|p| p.to_array())
            .collect::<Vec<_>>();
        let target = 100_000 * mesh.triangle_count() / original.triangle_count();
        let count = meshopt_rs::simplify::simplify(
            &mut indices,
            &mesh.indices,
            &positions,
            target * 3,
            0.05,
        );
        println!(
            "before={}, seam-preserving={}, target={target}, used_sloppy={}",
            mesh.triangle_count(),
            count / 3,
            count > target * 3 + target * 3 / 10
        );
    }
    let mut reduced = original.clone();
    reduced.simplify_to_triangle_budget(100_000);
    let dim = AssetDimensions {
        width: 80.,
        depth: 66.,
        height: 270.,
    };
    for (label, asset) in [("original", &original), ("reduced", &reduced)] {
        render_preview(
            &asset.with_dimensions(dim),
            &PreviewOptions {
                width: 800,
                height: 900,
                yaw: 0.7,
                pitch: -0.08,
                background: [255; 4],
                ..Default::default()
            },
        )
        .save(output.join(format!("{label}.png")))?;
        let library = library::furniture_library(
            asset,
            &library::LibraryMetadata {
                name: "Display cabinet",
                category: "Workshop",
                creator: "",
                dimensions: dim,
                generator: "TRELLIS.2",
            },
            &bytes,
        )?;
        std::fs::write(output.join(format!("{label}.sh3f")), library)?;
    }
    Ok(())
}
