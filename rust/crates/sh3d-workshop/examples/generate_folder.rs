//! Generates one independent catalog-ready asset for every image in a folder.

use sh3d_workshop::{
    AssetGenerator, BackendConfig, BundleOptions, GenerationRequest, Hunyuan3dBackend,
    PreviewOptions, SourceImage, render_preview, write_bundle,
};
use std::path::{Path, PathBuf};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let input = PathBuf::from(
        std::env::args_os()
            .nth(1)
            .ok_or("usage: generate_folder <image-folder> <output-folder>")?,
    );
    let output = PathBuf::from(
        std::env::args_os()
            .nth(2)
            .ok_or("usage: generate_folder <image-folder> <output-folder>")?,
    );
    std::fs::create_dir_all(&output)?;
    let mut images = std::fs::read_dir(&input)?
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.is_file())
        .collect::<Vec<_>>();
    images.sort();

    let backend = Hunyuan3dBackend::new(BackendConfig::from_url("http://127.0.0.1:8081")?);
    for path in images {
        generate_one(&backend, &path, &output)?;
    }
    Ok(())
}

fn generate_one(
    backend: &Hunyuan3dBackend,
    path: &Path,
    output_root: &Path,
) -> Result<(), Box<dyn std::error::Error>> {
    let file_name = path
        .file_name()
        .ok_or("image has no file name")?
        .to_string_lossy()
        .into_owned();
    let source = SourceImage::new(&file_name, source_bytes(path)?).normalized_for_inference()?;
    let texture = source.projection_texture(2048)?;
    let request = GenerationRequest {
        images: vec![source.clone()],
        face_budget: 40_000,
        geometry_steps: 5,
        texture_steps: 0,
        ..GenerationRequest::default()
    };
    println!("Generating {file_name}");
    let generated = backend.generate(
        &request,
        &mut |progress| println!("  {}", progress.message()),
        &|| false,
    )?;
    let mut asset = generated.asset;
    let source_triangles = asset.triangle_count();
    asset.simplify_to_triangle_budget(request.face_budget as usize);
    asset.apply_front_projection_texture(texture);

    let stem = sanitize(
        path.file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .as_ref(),
    );
    let folder = output_root.join(&stem);
    std::fs::create_dir_all(&folder)?;
    std::fs::write(folder.join("source.png"), &source.bytes)?;
    render_preview(&asset, &PreviewOptions::default()).save(folder.join("preview.png"))?;

    let bundle = write_bundle(
        &asset,
        &BundleOptions {
            name: stem.clone(),
            header: format!("Generated from {file_name} with local Hunyuan3D"),
            include_normals: true,
        },
    )?;
    for (name, bytes) in &bundle.files {
        std::fs::write(folder.join(name), bytes)?;
    }
    std::fs::write(folder.join(format!("{stem}.zip")), bundle.to_zip()?)?;
    std::fs::write(
        folder.join("metadata.txt"),
        format!(
            "source={file_name}\nbackend={}\nsource_triangles={source_triangles}\ntriangles={}\nvertices={}\nmaterials={}\ntextures={}\n",
            generated.backend,
            asset.triangle_count(),
            asset.vertex_count(),
            asset.materials.len(),
            asset.textures.len(),
        ),
    )?;
    println!(
        "  wrote {} ({} triangles)",
        folder.display(),
        asset.triangle_count()
    );
    Ok(())
}

fn source_bytes(path: &Path) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    let bytes = std::fs::read(path)?;
    if !matches!(image::guess_format(&bytes), Ok(image::ImageFormat::Avif)) {
        return Ok(bytes);
    }
    let Some(python) = std::env::var_os("SH3D_WORKSHOP_PYTHON") else {
        return Ok(bytes);
    };
    let folder = tempfile::tempdir()?;
    let output = folder.path().join("decoded.png");
    let status = std::process::Command::new(python)
        .arg("-c")
        .arg(
            "from PIL import Image; import sys; Image.open(sys.argv[1]).convert('RGBA').save(sys.argv[2], format='PNG')",
        )
        .arg(path)
        .arg(&output)
        .status()?;
    if !status.success() {
        return Err(format!("Pillow AVIF conversion failed for {}", path.display()).into());
    }
    Ok(std::fs::read(output)?)
}

fn sanitize(name: &str) -> String {
    let value = name
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() || matches!(character, '-' | '_') {
                character
            } else {
                '-'
            }
        })
        .collect::<String>();
    value.trim_matches('-').to_owned()
}
