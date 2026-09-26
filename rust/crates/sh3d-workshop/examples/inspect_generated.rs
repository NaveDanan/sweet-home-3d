//! Small developer utility for validating a model returned by a local server.

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path = std::env::args_os()
        .nth(1)
        .ok_or("usage: inspect_generated <model.glb>")?;
    let bytes = std::fs::read(&path)?;
    let mut decoded = sh3d_workshop::decode_gltf(&bytes, &sh3d_workshop::GltfLimits::default())?;
    println!(
        "meshes={} vertices={} triangles={} materials={} textures={}",
        decoded.asset.meshes.len(),
        decoded.asset.vertex_count(),
        decoded.asset.triangle_count(),
        decoded.asset.materials.len(),
        decoded.asset.textures.len()
    );
    println!("diagnostics={:?}", decoded.diagnostics);
    decoded.asset.simplify_to_triangle_budget(40_000);
    println!(
        "simplified vertices={} triangles={}",
        decoded.asset.vertex_count(),
        decoded.asset.triangle_count()
    );
    Ok(())
}
