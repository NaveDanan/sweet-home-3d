//! Exercise the installed runtime contract and a full generation outside egui.
use sh3d_workshop::*;
use std::path::PathBuf;
fn main() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let args: Vec<_> = std::env::args().collect();
    let single = args.get(1).is_some_and(|a| a == "single");
    let mut request = GenerationRequest {
        seed: Some(42),
        remove_background: false,
        ..GenerationRequest::default()
    };
    if args.iter().any(|a| a == "4k") {
        request.texture_size = 4096;
    }
    let backend = if single {
        BackendKind::NativeTrellis2
    } else {
        BackendKind::NativeHunyuan3d
    };
    let generator = backend.generator(BackendConfig::default());
    println!("Runtime capability check: {}", generator.probe()?);
    if args.iter().any(|a| a == "probe") {
        return Ok(());
    }
    let folder = PathBuf::from("tmp/workshop-comparison");
    let images = if single {
        vec![("three-quarter-preserved.png", ViewRole::Reference)]
    } else {
        vec![
            ("front-preserved.png", ViewRole::Front),
            ("three-quarter-preserved.png", ViewRole::Reference),
            ("right-preserved.png", ViewRole::Right),
        ]
    };
    for (name, role) in images {
        let name = if args.iter().any(|a| a == "prepare") {
            name.replace("-preserved", "")
        } else {
            name.to_owned()
        };
        let mut photo = SourceImage::new(&name, std::fs::read(folder.join(&name))?);
        photo.view = role;
        request.images.push(photo);
    }
    if args.iter().any(|a| a == "prepare") {
        let worker = hunyuan::FullHunyuan3d::new(hunyuan::HunyuanRuntime::discover());
        let cutouts =
            worker.prepare_images(&request, &mut |p| println!("{}", p.message()), &|| false)?;
        assert_eq!(cutouts.len(), request.images.len());
        for (i, photo) in cutouts.iter().enumerate() {
            assert_eq!(photo.view, request.images[i].view);
            std::fs::write(
                folder.join(format!("production-cutout-{i}.png")),
                &photo.bytes,
            )?;
        }
        println!(
            "Prepared {} reviewable cutouts with view labels retained",
            cutouts.len()
        );
        return Ok(());
    }
    if !single {
        request.geometry_steps = 50;
        request.texture_steps = 30;
        request.guidance = 5.0;
    }
    let start = std::time::Instant::now();
    let cancel = args.iter().any(|a| a == "cancel");
    let generated = generator.generate(&request, &mut |p| println!("{}", p.message()), &|| {
        cancel && start.elapsed().as_secs() >= 8
    });
    if cancel {
        assert!(matches!(generated, Err(GenerationError::Cancelled)));
        println!("Cancellation verified: worker exited and GPU lock released");
        let _lock = local_job::acquire_gpu()?;
        return Ok(());
    }
    let generated = generated?;
    let output = if single {
        "trellis-production.glb"
    } else {
        "hunyuan-production.glb"
    };
    std::fs::write(folder.join(output), generated.glb)?;
    println!(
        "Completed {} triangles, {} textures in {:?}",
        generated.asset.triangle_count(),
        generated.asset.textures.len(),
        generated.elapsed
    );
    Ok(())
}
