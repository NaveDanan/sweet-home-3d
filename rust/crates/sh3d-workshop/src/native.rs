//! Local, cancellable TRELLIS.2 execution. Each generation owns its process;
//! model stages release GPU allocations before the next stage is loaded.

use crate::SourceImage;
use crate::{
    AssetGenerator, GeneratedAsset, GenerationError, GenerationProgress, GenerationQuality,
    GenerationRequest, GenerationStage, GltfLimits, decode_gltf,
};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub const MODEL_FILES: [&str; 10] = [
    "birefnet.gguf",
    "dinov3.gguf",
    "ss_flow.gguf",
    "ss_dec.gguf",
    "shape_flow_512.gguf",
    "shape_flow_1024.gguf",
    "shape_dec.gguf",
    "tex_flow_512.gguf",
    "tex_flow_1024.gguf",
    "tex_dec.gguf",
];

#[derive(Clone, Debug)]
pub struct NativeRuntime {
    pub root: PathBuf,
}

impl NativeRuntime {
    pub fn discover() -> Self {
        if let Some(root) = std::env::var_os("SH3D_TRELLIS_RUNTIME") {
            return Self { root: root.into() };
        }
        for start in [std::env::current_dir().ok(), std::env::current_exe().ok()]
            .into_iter()
            .flatten()
        {
            for parent in start.ancestors().take(7) {
                if parent.join("rust/Cargo.toml").is_file() {
                    return Self {
                        root: parent.join("tmp/trellis-runtime"),
                    };
                }
            }
        }
        Self {
            root: std::env::current_exe()
                .ok()
                .and_then(|p| p.parent().map(Path::to_path_buf))
                .unwrap_or_else(std::env::temp_dir)
                .join("FurnitureWorkshopRuntime"),
        }
    }

    pub fn program(&self) -> PathBuf {
        self.root.join("runtime/trellis-cli.exe")
    }
    pub fn models(&self) -> PathBuf {
        self.root.join("models")
    }
    pub fn outputs(&self) -> PathBuf {
        self.root.join("outputs")
    }
    pub fn ready(&self) -> bool {
        self.program().is_file()
            && self.root.join("workshop-runtime-v1.json").is_file()
            && MODEL_FILES.iter().all(|name| {
                self.models()
                    .join(name)
                    .metadata()
                    .is_ok_and(|m| m.len() > 1024)
            })
    }
}

#[derive(Clone, Debug)]
pub struct NativeTrellis2 {
    runtime: NativeRuntime,
}

impl NativeTrellis2 {
    pub fn new(runtime: NativeRuntime) -> Self {
        Self { runtime }
    }

    /// Run matting separately so the user can inspect lost pale/glass parts.
    pub fn prepare_images(
        &self,
        request: &GenerationRequest,
        progress: &mut dyn FnMut(GenerationProgress),
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Vec<SourceImage>, GenerationError> {
        request.validate()?;
        self.probe()?;
        let _gpu = crate::local_job::acquire_gpu()?;
        let folder = self.runtime.outputs().join(format!(
            "cutouts-{}-{}",
            std::process::id(),
            random_seed()
        ));
        std::fs::create_dir_all(&folder).map_err(failure)?;
        let mut prepared = Vec::new();
        for (index, source) in request.images.iter().enumerate() {
            if cancelled() {
                return Err(GenerationError::Cancelled);
            }
            progress(GenerationProgress {
                stage: GenerationStage::Preparing,
                step: Some(index as u32),
                total: Some(request.images.len() as u32),
                detail: Some(source.name.clone()),
            });
            let input = folder.join(format!("view-{index}.png"));
            std::fs::write(&input, source.inference_png()?).map_err(failure)?;
            let log =
                std::fs::File::create(folder.join(format!("view-{index}.log"))).map_err(failure)?;
            let mut command = Command::new(self.runtime.program());
            command
                .arg("--image")
                .arg(input)
                .arg("--models")
                .arg(self.runtime.models())
                .arg("--output")
                .arg(folder.join(format!("view-{index}.glb")))
                .args(["--bg-only", "--require-gpu"])
                .stdin(Stdio::null())
                .stdout(log.try_clone().map_err(failure)?)
                .stderr(log);
            hide_window(&mut command);
            let mut child = command.spawn().map_err(failure)?;
            let started = Instant::now();
            loop {
                if cancelled() || started.elapsed() > Duration::from_secs(600) {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(if cancelled() {
                        GenerationError::Cancelled
                    } else {
                        GenerationError::TimedOut(started.elapsed())
                    });
                }
                match child.try_wait() {
                    Ok(Some(status)) if status.success() => break,
                    Ok(Some(status)) => {
                        return Err(failure(format!(
                            "Background removal stopped ({status}). See {}",
                            folder.display()
                        )));
                    }
                    Err(error) => {
                        let _ = child.kill();
                        let _ = child.wait();
                        return Err(failure(error));
                    }
                    Ok(None) => std::thread::sleep(Duration::from_millis(100)),
                }
            }
            let mut cutout = image::open(folder.join(format!("view-{index}_cutout.png")))
                .map_err(failure)?
                .to_rgba8();
            // Native --dump-bg contains premultiplied RGB. PNG inputs use
            // straight alpha; undo the multiplication before feeding it back.
            for pixel in cutout.pixels_mut() {
                if pixel[3] > 0 {
                    for channel in 0..3 {
                        pixel[channel] =
                            (u32::from(pixel[channel]) * 255 / u32::from(pixel[3])).min(255) as u8;
                    }
                }
            }
            let mut encoded = std::io::Cursor::new(Vec::new());
            cutout
                .write_to(&mut encoded, image::ImageFormat::Png)
                .map_err(failure)?;
            let mut photo = SourceImage::new(source.name.clone(), encoded.into_inner());
            photo.view = source.view;
            prepared.push(photo);
        }
        Ok(prepared)
    }

    fn command(&self, request: &GenerationRequest, folder: &Path) -> Command {
        let mut command = Command::new(self.runtime.program());
        command
            .arg("--image")
            .arg(folder.join("view-0.png"))
            .arg("--output")
            .arg(folder.join("model.glb"))
            .arg("--models")
            .arg(self.runtime.models())
            .args(["--require-gpu", "--webp", "off", "--dump-bg", "--fa-f32"])
            .arg("--res")
            .arg(match request.quality {
                GenerationQuality::Coarse => "512",
                GenerationQuality::Standard => "1024",
                GenerationQuality::High => "1536",
            })
            .arg("--atlas")
            .arg(request.texture_size.to_string())
            .arg("--steps")
            .arg(request.geometry_steps.to_string())
            .arg("--texture-steps")
            .arg(request.texture_steps.to_string())
            .arg("--gss")
            .arg(request.guidance.to_string())
            .arg("--gsh")
            .arg(request.guidance.to_string())
            .arg("--seed")
            .arg(request.seed.unwrap_or_else(random_seed).to_string())
            .arg("--max-tokens")
            .arg("49152");
        // Auto mode honors inspected alpha cutouts; forcing BiRefNet would
        // discard the user's accepted matte and segment the object again.
        command.current_dir(folder);
        // Shelves, handles and display objects may be disconnected components.
        command.env("TRELLIS_RETOPO_KEEP_COMPONENTS", "1");
        hide_window(&mut command);
        command
    }
}

pub fn hide_window(command: &mut Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000);
    }
}

fn random_seed() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos() as u64
        % u64::from(u32::MAX)
}

fn failure(error: impl std::fmt::Display) -> GenerationError {
    GenerationError::Server(error.to_string())
}

fn inference_progress(line: &str, stage: &mut GenerationStage) -> Option<GenerationProgress> {
    let step = if line.starts_with("[1/") {
        Some((GenerationStage::Preparing, "Preparing the main view"))
    } else if line.starts_with("[2/") {
        Some((GenerationStage::Preparing, "Reading the photos"))
    } else if line.starts_with("[3/") {
        Some((GenerationStage::Geometry, "Building the overall shape"))
    } else if line.starts_with("[4/") {
        Some((GenerationStage::Geometry, "Refining the shape"))
    } else if line.starts_with("[5/") {
        Some((GenerationStage::Geometry, "Building the surface"))
    } else if line.starts_with("[6/") {
        Some((GenerationStage::Texture, "Generating color and materials"))
    } else if line.starts_with("[7/") {
        Some((
            GenerationStage::Decoding,
            "Baking textures and packaging the model",
        ))
    } else {
        None
    };
    if let Some((next, detail)) = step {
        *stage = next;
        return Some(GenerationProgress {
            stage: next,
            detail: Some(detail.to_owned()),
            ..GenerationProgress::default()
        });
    }
    if line.contains("[flow]") {
        for token in line.split_whitespace() {
            if let Some((done, total)) = token.split_once('/')
                && let (Ok(done), Ok(total)) = (done.parse(), total.parse())
            {
                return Some(GenerationProgress {
                    stage: *stage,
                    step: Some(done),
                    total: Some(total),
                    detail: None,
                });
            }
        }
    }
    None
}

impl AssetGenerator for NativeTrellis2 {
    fn name(&self) -> String {
        "TRELLIS.2 4B FP16, trellis.cpp 0.8.1".to_owned()
    }

    fn probe(&self) -> Result<String, GenerationError> {
        if !self.runtime.ready() {
            return Err(failure("Install the Furniture Workshop runtime first."));
        }
        let mut command = Command::new(self.runtime.program());
        command.arg("--help");
        hide_window(&mut command);
        let output = command.output().map_err(failure)?;
        let help = format!(
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        if !output.status.success() || !help.contains("--texture-steps N") {
            return Err(failure(
                "The installed runtime lacks the workshop texture controls. Run setup again.",
            ));
        }
        Ok("TRELLIS.2 4B FP16, ready; GPU released between generations".to_owned())
    }

    fn generate(
        &self,
        request: &GenerationRequest,
        progress: &mut dyn FnMut(GenerationProgress),
        cancelled: &dyn Fn() -> bool,
    ) -> Result<GeneratedAsset, GenerationError> {
        request.validate()?;
        if cancelled() {
            return Err(GenerationError::Cancelled);
        }
        if request.images.len() != 1 {
            return Err(GenerationError::InvalidRequest("TRELLIS.2 uses one image. Select Hunyuan3D 2mv for several views of the same furniture.".to_owned()));
        }
        self.probe()?;
        let started = Instant::now();
        let _gpu = crate::local_job::acquire_gpu()?;
        let folder = self.runtime.outputs().join(format!(
            "{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        std::fs::create_dir_all(&folder).map_err(failure)?;
        let mut effective = request.clone();
        effective.seed = Some(request.seed.unwrap_or_else(random_seed));
        for (index, source) in request.images.iter().enumerate() {
            let bytes = source.inference_png()?;
            let path = folder.join(format!("view-{index}.png"));
            if request.remove_background {
                std::fs::write(path, bytes).map_err(failure)?;
            } else {
                let decoded = image::load_from_memory(&bytes).map_err(failure)?.to_rgba8();
                let mut padded = image::RgbaImage::new(decoded.width() + 2, decoded.height() + 2);
                image::imageops::replace(&mut padded, &decoded, 1, 1);
                padded.save(path).map_err(failure)?;
            }
        }
        let metadata = serde_json::json!({"model":"microsoft/TRELLIS.2-4B", "precision":"F16",
            "runtime":"trellis.cpp v0.8.1 + texture controls and opacity export", "seed":effective.seed,
            "quality":format!("{:?}", request.quality), "geometry_steps":request.geometry_steps,
            "texture_steps":request.texture_steps,"guidance":request.guidance,
            "texture_size":request.texture_size,"face_budget":request.face_budget,
            "views": request.images.iter().map(|i| serde_json::json!({"name":i.name,"crop":i.crop})).collect::<Vec<_>>()});
        std::fs::write(
            folder.join("generation.json"),
            serde_json::to_vec_pretty(&metadata).map_err(failure)?,
        )
        .map_err(failure)?;
        // Create the log before spawning so an I/O failure cannot orphan inference.
        let mut log = std::fs::File::create(folder.join("inference.log")).map_err(failure)?;
        let mut child = self
            .command(&effective, &folder)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(failure)?;
        let (sender, receiver) = mpsc::channel();
        for pipe in [
            child
                .stdout
                .take()
                .map(|p| Box::new(p) as Box<dyn std::io::Read + Send>),
            child
                .stderr
                .take()
                .map(|p| Box::new(p) as Box<dyn std::io::Read + Send>),
        ]
        .into_iter()
        .flatten()
        {
            let sender = sender.clone();
            std::thread::spawn(move || {
                for line in BufReader::new(pipe).lines().map_while(Result::ok) {
                    if sender.send(line).is_err() {
                        break;
                    }
                }
            });
        }
        drop(sender);
        let mut last_lines = std::collections::VecDeque::new();
        let mut stage = GenerationStage::Geometry;
        let status = loop {
            if cancelled() || started.elapsed() > Duration::from_secs(3 * 60 * 60) {
                let _ = child.kill();
                let _ = child.wait();
                return Err(if cancelled() {
                    GenerationError::Cancelled
                } else {
                    GenerationError::TimedOut(started.elapsed())
                });
            }
            while let Ok(line) = receiver.try_recv() {
                let _ = writeln!(log, "{line}");
                if last_lines.len() == 12 {
                    last_lines.pop_front();
                }
                last_lines.push_back(line.clone());
                if let Some(value) = inference_progress(&line, &mut stage) {
                    progress(value);
                }
            }
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) => {}
                Err(error) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(failure(error));
                }
            }
            std::thread::sleep(Duration::from_millis(100));
        };
        for line in receiver {
            let _ = writeln!(log, "{line}");
            if last_lines.len() == 12 {
                last_lines.pop_front();
            }
            last_lines.push_back(line);
        }
        if !status.success() {
            return Err(failure(format!(
                "TRELLIS.2 stopped ({status}). Log: {}\n{}",
                folder.join("inference.log").display(),
                last_lines.into_iter().collect::<Vec<_>>().join("\n")
            )));
        }
        progress(GenerationProgress::stage(GenerationStage::Decoding));
        let glb = std::fs::read(folder.join("model.glb")).map_err(failure)?;
        let decoded = decode_gltf(&glb, &GltfLimits::default())?;
        let mut asset = decoded.asset;
        if !asset.has_textured_geometry() {
            return Err(failure(
                "The model has no generated textures. The incomplete result was saved for diagnosis.",
            ));
        }
        asset.center_on_ground();
        Ok(GeneratedAsset {
            source_bytes: glb.len(),
            glb,
            asset,
            diagnostics: decoded.diagnostics,
            backend: self.name(),
            generator: decoded.generator,
            elapsed: started.elapsed(),
        })
    }
}
