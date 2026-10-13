//! Full, trained Hunyuan3D 2mv geometry followed by full Paint 2.0.
//! Each stage exits before the next loads, keeping weights off the idle GPU.
use crate::{
    AssetGenerator, GeneratedAsset, GenerationError, GenerationProgress, GenerationRequest,
    GenerationStage, GltfLimits, SourceImage, ViewRole, decode_gltf,
};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

#[derive(Clone, Debug)]
pub struct HunyuanRuntime {
    pub root: PathBuf,
}

impl HunyuanRuntime {
    pub fn at_root(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }
    pub fn discover() -> Self {
        if let Some(root) = std::env::var_os("SH3D_WORKSHOP_RUNTIME").filter(|r| !r.is_empty()) {
            return Self::at_root(root);
        }
        for start in [
            std::env::current_dir().ok(),
            std::env::current_exe()
                .ok()
                .and_then(|p| p.parent().map(Path::to_path_buf)),
        ]
        .into_iter()
        .flatten()
        {
            for parent in start.ancestors().take(8) {
                if parent.join("rust/Cargo.toml").is_file() {
                    return Self::at_root(
                        parent.join("tmp/hunyuan-runtime/extracted/Hunyuan3D2_WinPortable"),
                    );
                }
            }
        }
        Self::at_root(
            std::env::current_exe()
                .ok()
                .and_then(|p| p.parent().map(Path::to_path_buf))
                .unwrap_or_else(std::env::temp_dir)
                .join("Hunyuan3D2_WinPortable"),
        )
    }
    pub fn python(&self) -> PathBuf {
        self.root.join("python_standalone/python.exe")
    }
    pub fn outputs(&self) -> PathBuf {
        self.root.join("outputs")
    }
    pub fn ready(&self) -> bool {
        self.python().is_file() && self.root.join("full-pipeline-v1.json").is_file()
            && ["models/Hunyuan3D-2mv/hunyuan3d-dit-v2-mv/model.fp16.safetensors",
                "models/Hunyuan3D-2/hunyuan3d-paint-v2-0/unet/diffusion_pytorch_model.safetensors",
                "models/Hunyuan3D-2/hunyuan3d-delight-v2-0/unet/diffusion_pytorch_model.safetensors"]
                .iter().all(|p| self.root.join(p).metadata().is_ok_and(|m| m.len() > 1024))
    }
}

pub struct FullHunyuan3d {
    runtime: HunyuanRuntime,
}

impl FullHunyuan3d {
    pub fn new(runtime: HunyuanRuntime) -> Self {
        Self { runtime }
    }

    fn prepare_job(&self, request: &GenerationRequest) -> Result<PathBuf, GenerationError> {
        request.validate()?;
        self.probe()?;
        let folder = self.runtime.outputs().join(format!(
            "{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        std::fs::create_dir_all(&folder).map_err(failure)?;
        std::fs::write(
            folder.join("worker.py"),
            include_str!("../../../tools/workshop-runtime/hunyuan_worker.py"),
        )
        .map_err(failure)?;
        std::fs::write(
            folder.join("paint.py"),
            include_str!("../../../tools/workshop-runtime/hunyuan_paint.py"),
        )
        .map_err(failure)?;
        for (index, photo) in request.images.iter().enumerate() {
            std::fs::write(
                folder.join(format!("view-{index}.png")),
                photo.inference_png()?,
            )
            .map_err(failure)?;
        }
        let seed = request.seed.unwrap_or_else(|| {
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos() as u64
                % u64::from(u32::MAX)
        });
        let config = serde_json::json!({"model":"tencent/Hunyuan3D-2mv", "paint":"hunyuan3d-paint-v2-0",
            "seed":seed, "quality":format!("{:?}",request.quality), "geometry_steps":request.geometry_steps,
            "texture_steps":request.texture_steps, "guidance":request.guidance, "texture_size":request.texture_size,
            "face_budget":request.face_budget, "remove_background":request.remove_background,
            "images":request.images.iter().enumerate().map(|(index, photo)| serde_json::json!({
                "path":format!("view-{index}.png"),"name":photo.name,"view":photo.view.key(),"crop":photo.crop})).collect::<Vec<_>>()});
        std::fs::write(
            folder.join("generation.json"),
            serde_json::to_vec_pretty(&config).map_err(failure)?,
        )
        .map_err(failure)?;
        Ok(folder)
    }

    fn stage(
        &self,
        stage: &str,
        folder: &Path,
        progress: &mut dyn FnMut(GenerationProgress),
        cancelled: &dyn Fn() -> bool,
    ) -> Result<(), GenerationError> {
        let mut command = Command::new(self.runtime.python());
        command
            .arg("-u")
            .arg(folder.join("worker.py"))
            .arg("--stage")
            .arg(stage)
            .arg("--runtime")
            .arg(&self.runtime.root)
            .arg("--job")
            .arg(folder)
            .env("HF_HUB_OFFLINE", "1")
            .env("TRANSFORMERS_OFFLINE", "1")
            .env("PYTHONUTF8", "1")
            .env("U2NET_HOME", self.runtime.root.join("models/u2net"));
        crate::local_job::run(
            command,
            &folder.join(format!("{stage}.log")),
            Duration::from_secs(3 * 3600),
            &mut |line| {
                if let Some(json) = line.strip_prefix("WORKSHOP ")
                    && let Ok(value) = serde_json::from_str::<serde_json::Value>(json)
                {
                    let stage = match value["stage"].as_str() {
                        Some("geometry") => GenerationStage::Geometry,
                        Some("texture") => GenerationStage::Texture,
                        Some("decoding") => GenerationStage::Decoding,
                        _ => GenerationStage::Preparing,
                    };
                    progress(GenerationProgress {
                        stage,
                        detail: value["detail"].as_str().map(str::to_owned),
                        step: value["step"].as_u64().map(|n| n as u32),
                        total: value["total"].as_u64().map(|n| n as u32),
                    });
                }
            },
            cancelled,
        )
    }

    pub fn prepare_images(
        &self,
        request: &GenerationRequest,
        progress: &mut dyn FnMut(GenerationProgress),
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Vec<SourceImage>, GenerationError> {
        let _gpu = crate::local_job::acquire_gpu()?;
        let folder = self.prepare_job(request)?;
        self.stage("prepare", &folder, progress, cancelled)?;
        request
            .images
            .iter()
            .enumerate()
            .map(|(i, source)| {
                let mut photo = SourceImage::new(
                    source.name.clone(),
                    std::fs::read(folder.join(format!("cutout-{i}.png"))).map_err(failure)?,
                );
                photo.view = source.view;
                Ok(photo)
            })
            .collect()
    }
}

fn failure(e: impl std::fmt::Display) -> GenerationError {
    GenerationError::Server(e.to_string())
}

pub fn validate_views(request: &GenerationRequest) -> Result<(), GenerationError> {
    if request.images.len() > 5 {
        return Err(GenerationError::InvalidRequest(
            "Use up to five photos for the full Hunyuan pipeline.".to_owned(),
        ));
    }
    let mut roles = Vec::new();
    for photo in &request.images {
        if photo.view != ViewRole::Reference {
            if roles.contains(&photo.view) {
                return Err(GenerationError::InvalidRequest(format!(
                    "Use one {} photo; label additional photos as appearance references.",
                    photo.view.label()
                )));
            }
            roles.push(photo.view);
        }
    }
    if request.images.len() > 1 && !roles.contains(&ViewRole::Front) {
        return Err(GenerationError::InvalidRequest("Label the front photo. Label side and back views when available; three-quarter photos can guide appearance.".to_owned()));
    }
    Ok(())
}

impl AssetGenerator for FullHunyuan3d {
    fn name(&self) -> String {
        "Hunyuan3D 2mv full FP16 + Paint 2.0 full".to_owned()
    }
    fn probe(&self) -> Result<String, GenerationError> {
        if !self.runtime.ready() {
            return Err(failure(
                "Install the full Hunyuan shape and paint models first.",
            ));
        }
        Ok(self.name())
    }
    fn generate(
        &self,
        request: &GenerationRequest,
        progress: &mut dyn FnMut(GenerationProgress),
        cancelled: &dyn Fn() -> bool,
    ) -> Result<GeneratedAsset, GenerationError> {
        request.validate()?;
        validate_views(request)?;
        if cancelled() {
            return Err(GenerationError::Cancelled);
        }
        let _gpu = crate::local_job::acquire_gpu()?;
        let folder = self.prepare_job(request)?;
        let started = Instant::now();
        self.stage("shape", &folder, progress, cancelled)?;
        self.stage("paint", &folder, progress, cancelled)?;
        let glb = std::fs::read(folder.join("model.glb")).map_err(failure)?;
        let decoded = decode_gltf(&glb, &GltfLimits::default())?;
        let mut asset = decoded.asset;
        if !asset.has_textured_geometry() {
            return Err(failure(
                "Paint produced no textures. The incomplete model remains in the job folder.",
            ));
        }
        asset.center_on_ground();
        Ok(GeneratedAsset {
            source_bytes: glb.len(),
            glb,
            asset,
            diagnostics: decoded.diagnostics,
            generator: decoded.generator,
            backend: self.name(),
            elapsed: started.elapsed(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn multiview_roles_are_explicit_and_never_overwrite_another_view() {
        let mut req = GenerationRequest::default();
        req.images.push(SourceImage::new("front", vec![]));
        assert!(validate_views(&req).is_ok());
        req.images.push(SourceImage::new("detail", vec![]));
        assert!(validate_views(&req).is_err());
        req.images[0].view = ViewRole::Front;
        assert!(validate_views(&req).is_ok());
        req.images[1].view = ViewRole::Front;
        assert!(validate_views(&req).is_err());
        req.images[1].view = ViewRole::Right;
        assert!(validate_views(&req).is_ok());
    }
}
