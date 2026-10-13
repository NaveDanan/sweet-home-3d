//! App-managed local Hunyuan3D runtime and model installation.
//!
//! End users shouldn't have to discover Python, server scripts, command-line
//! flags, or model-cache locations. The workshop downloads one known Windows
//! runtime, keeps its weights beside it, and exposes a single launch command to
//! the controller.

use sha2::{Digest, Sha256};
use std::ffi::OsString;
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::thread;

use crate::workshop_server::ServerLaunchSettings;

const RUNTIME_FOLDER: &str = "Hunyuan3D2_WinPortable";
const DOWNLOAD_FOLDER: &str = "downloads";
const SEVEN_ZIP_URL: &str = "https://github.com/ip7z/7zip/releases/download/26.02/7zr.exe";
const SEVEN_ZIP_SHA256: &str = "56b8cc9f4971cef253644fafe54063ed7fdca551d4dee0f8c6baa81b855acd72";
const ARCHIVE_PART_1_URL: &str = "https://github.com/YanWenKun/Hunyuan3D-2-WinPortable/releases/download/v4-cu129/Hunyuan3D2_WinPortable_cu129.7z.001";
const ARCHIVE_PART_2_URL: &str = "https://github.com/YanWenKun/Hunyuan3D-2-WinPortable/releases/download/v4-cu129/Hunyuan3D2_WinPortable_cu129.7z.002";
const ARCHIVE_PART_1_BYTES: u64 = 2_140_000_000;
const ARCHIVE_PART_2_BYTES: u64 = 1_347_303_397;
const U2NET_URL: &str = "https://github.com/danielgatis/rembg/releases/download/v0.0.0/u2net.onnx";

#[derive(Clone, Debug, PartialEq)]
pub enum RuntimeInstallState {
    CheckingFiles,
    Downloading(String),
    Extracting,
    DownloadingBackgroundModel,
    DownloadingShapeModel,
    VerifyingModels,
    Ready,
    Failed(String),
}

impl RuntimeInstallState {
    #[must_use]
    pub fn message(&self) -> String {
        match self {
            Self::CheckingFiles => "Checking the local inference filesâ€¦".to_owned(),
            Self::Downloading(item) => format!("Downloading {item}â€¦"),
            Self::Extracting => {
                "Download complete. Extracting the inference runtime (this may take several minutes)â€¦"
                    .to_owned()
            }
            Self::DownloadingBackgroundModel => {
                "Installing the background-removal modelâ€¦".to_owned()
            }
            Self::DownloadingShapeModel => {
                "Installing the Hunyuan3D shape model (final download)â€¦".to_owned()
            }
            Self::VerifyingModels => {
                "Download complete. Verifying the model files before launchâ€¦".to_owned()
            }
            Self::Ready => "Models verified. Starting local inferenceâ€¦".to_owned(),
            Self::Failed(error) => format!("Model installation failed: {error}"),
        }
    }

    #[must_use]
    pub fn is_finished(&self) -> bool {
        matches!(self, Self::Ready | Self::Failed(_))
    }
}

#[derive(Clone, Debug)]
pub struct WorkshopRuntime {
    root: PathBuf,
}

impl Default for WorkshopRuntime {
    fn default() -> Self {
        Self::discover()
    }
}

impl WorkshopRuntime {
    #[must_use]
    pub fn discover() -> Self {
        if let Some(root) =
            std::env::var_os("SH3D_WORKSHOP_RUNTIME").filter(|value| !value.is_empty())
        {
            return Self::at_root(root);
        }

        let executable = std::env::current_exe().ok();
        let current_directory = std::env::current_dir().ok();
        if let Some(root) =
            development_runtime_root(executable.as_deref(), current_directory.as_deref())
        {
            return Self::at_root(root);
        }

        let legacy_root = std::env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir)
            .join("Sweet Home 3D")
            .join("Furniture Workshop")
            .join(RUNTIME_FOLDER);
        if Self::at_root(&legacy_root).models_ready() {
            return Self::at_root(legacy_root);
        }

        Self::at_root(app_runtime_root(
            executable.as_deref(),
            current_directory.as_deref(),
            &std::env::temp_dir(),
        ))
    }

    #[must_use]
    pub fn at_root(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    #[must_use]
    pub fn root(&self) -> &Path {
        &self.root
    }

    #[must_use]
    pub fn install_parent(&self) -> PathBuf {
        self.root
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| self.root.clone())
    }

    #[must_use]
    pub fn runtime_ready(&self) -> bool {
        self.python().is_file() && self.api_server().is_file()
    }

    #[must_use]
    pub fn models_ready(&self) -> bool {
        self.runtime_ready()
            && self
                .model_directory()
                .join("hunyuan3d-dit-v2-mini-turbo/model.fp16.safetensors")
                .is_file()
            && self
                .model_directory()
                .join("hunyuan3d-dit-v2-mini-turbo/config.yaml")
                .is_file()
            && self
                .model_directory()
                .join("hunyuan3d-vae-v2-mini-turbo/model.fp16.safetensors")
                .is_file()
            && self
                .model_directory()
                .join("hunyuan3d-vae-v2-mini-turbo/config.yaml")
                .is_file()
    }

    #[must_use]
    pub fn python(&self) -> PathBuf {
        self.root.join("python_standalone").join("python.exe")
    }

    #[must_use]
    pub fn api_server(&self) -> PathBuf {
        self.root.join("Hunyuan3D-2").join("api_server.py")
    }

    #[must_use]
    pub fn model_cache(&self) -> PathBuf {
        self.root.join("HuggingFaceHub")
    }

    #[must_use]
    pub fn model_directory(&self) -> PathBuf {
        self.root.join("models").join("Hunyuan3D-2mini")
    }

    #[must_use]
    pub fn launch_settings(&self) -> ServerLaunchSettings {
        ServerLaunchSettings {
            program: self.python().to_string_lossy().into_owned(),
            arguments: format!(
                "-s api_server.py --host 127.0.0.1 --port 8081 --model_path \"{}\"",
                self.model_directory().display()
            ),
            working_directory: self.root.join("Hunyuan3D-2").to_string_lossy().into_owned(),
        }
    }

    #[must_use]
    pub fn launch_environment(&self) -> Vec<(OsString, OsString)> {
        let mut path = OsString::new();
        path.push(self.root.join("MinGit").join("cmd"));
        path.push(";");
        path.push(self.root.join("python_standalone").join("Scripts"));
        if let Some(existing) = std::env::var_os("PATH") {
            path.push(";");
            path.push(existing);
        }
        vec![
            ("PATH".into(), path),
            (
                "PYTHONPYCACHEPREFIX".into(),
                self.root.join("pycache").into_os_string(),
            ),
            ("HF_HUB_CACHE".into(), self.model_cache().into_os_string()),
            ("HY3DGEN_MODELS".into(), self.model_cache().into_os_string()),
            (
                "U2NET_HOME".into(),
                self.root.join("models").join("u2net").into_os_string(),
            ),
            ("PYTHONUTF8".into(), "1".into()),
            ("HF_HUB_OFFLINE".into(), "1".into()),
            ("HF_HUB_DISABLE_SYMLINKS_WARNING".into(), "1".into()),
        ]
    }

    /// Uses the bundled Pillow codec for AVIF profiles that aren't decoded
    /// reliably by the lightweight Rust fallback.
    pub fn decode_avif_path(&self, path: &Path) -> Result<Option<Vec<u8>>, String> {
        let bytes = std::fs::read(path)
            .map_err(|error| format!("can't read {}: {error}", path.display()))?;
        if !matches!(image::guess_format(&bytes), Ok(image::ImageFormat::Avif)) {
            return Ok(None);
        }
        if !self.runtime_ready() {
            return Ok(None);
        }
        let folder = tempfile::tempdir()
            .map_err(|error| format!("can't create an AVIF conversion folder: {error}"))?;
        let output = folder.path().join("decoded.png");
        let status = Command::new(self.python())
            .arg("-c")
            .arg(
                "from PIL import Image; import sys; Image.open(sys.argv[1]).convert('RGBA').save(sys.argv[2], format='PNG')",
            )
            .arg(path)
            .arg(&output)
            .env("PYTHONUTF8", "1")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map_err(|error| format!("can't start the local AVIF decoder: {error}"))?;
        if !status.success() {
            return Err(format!("the local AVIF decoder failed ({status})"));
        }
        std::fs::read(&output)
            .map(Some)
            .map_err(|error| format!("can't read the decoded AVIF image: {error}"))
    }
}

fn app_runtime_root(
    executable: Option<&Path>,
    current_directory: Option<&Path>,
    temp: &Path,
) -> PathBuf {
    executable
        .and_then(Path::parent)
        .or(current_directory)
        .unwrap_or(temp)
        .join(RUNTIME_FOLDER)
}

fn development_runtime_root(
    executable: Option<&Path>,
    current_directory: Option<&Path>,
) -> Option<PathBuf> {
    for start in [executable.and_then(Path::parent), current_directory]
        .into_iter()
        .flatten()
    {
        for workspace in start.ancestors().take(6) {
            if !workspace.join("rust").join("Cargo.toml").is_file() {
                continue;
            }
            let runtime = workspace.join("tmp").join("hunyuan-runtime");
            for candidate in [
                runtime.join("extracted").join(RUNTIME_FOLDER),
                runtime.join(RUNTIME_FOLDER),
                runtime,
            ] {
                if WorkshopRuntime::at_root(&candidate).models_ready() {
                    return Some(candidate);
                }
            }
        }
    }
    None
}

#[derive(Debug)]
pub struct RuntimeInstaller {
    state: Arc<Mutex<RuntimeInstallState>>,
    runtime: WorkshopRuntime,
    native_models: Option<PathBuf>,
    full_models: bool,
}

impl RuntimeInstaller {
    pub fn start_full_hunyuan(runtime: WorkshopRuntime) -> Self {
        let state = Arc::new(Mutex::new(RuntimeInstallState::CheckingFiles));
        let worker_state = Arc::clone(&state);
        let worker_runtime = runtime.clone();
        thread::Builder::new()
            .name("sh3d-full-hunyuan-installer".to_owned())
            .spawn(move || {
                let result = (|| -> Result<(), String> {
                    install_base(&worker_runtime, &worker_state)?;
                    for (name, contents) in [
                        (
                            "hunyuan-setup.ps1",
                            include_str!("../../../tools/workshop-runtime/hunyuan-setup.ps1"),
                        ),
                        (
                            "hunyuan_download.py",
                            include_str!("../../../tools/workshop-runtime/hunyuan_download.py"),
                        ),
                        (
                            "hunyuan-models.json",
                            include_str!("../../../tools/workshop-runtime/hunyuan-models.json"),
                        ),
                    ] {
                        std::fs::write(worker_runtime.root.join(name), contents)
                            .map_err(|e| e.to_string())?;
                    }
                    set_state(
                        &worker_state,
                        RuntimeInstallState::Downloading(
                            "full Hunyuan multiview and Paint, about 14.4 GB; see full-setup.log"
                                .to_owned(),
                        ),
                    );
                    let log = File::create(worker_runtime.root.join("full-setup.log"))
                        .map_err(|e| e.to_string())?;
                    let mut command = Command::new("powershell.exe");
                    command
                        .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"])
                        .arg(worker_runtime.root.join("hunyuan-setup.ps1"))
                        .arg("-Destination")
                        .arg(&worker_runtime.root)
                        .stdin(Stdio::null())
                        .stdout(log.try_clone().map_err(|e| e.to_string())?)
                        .stderr(log);
                    sh3d_workshop::native::hide_window(&mut command);
                    let status = command.status().map_err(|e| e.to_string())?;
                    if !status.success()
                        || !sh3d_workshop::hunyuan::HunyuanRuntime::at_root(&worker_runtime.root)
                            .ready()
                    {
                        return Err(format!(
                            "Full Hunyuan setup failed. See {}",
                            worker_runtime.root.join("full-setup.log").display()
                        ));
                    }
                    Ok(())
                })();
                set_state(
                    &worker_state,
                    match result {
                        Ok(()) => RuntimeInstallState::Ready,
                        Err(e) => RuntimeInstallState::Failed(e),
                    },
                );
            })
            .expect("full runtime installer thread");
        Self {
            state,
            runtime,
            native_models: None,
            full_models: true,
        }
    }

    pub fn start_trellis(runtime: sh3d_workshop::native::NativeRuntime) -> Self {
        let state = Arc::new(Mutex::new(RuntimeInstallState::CheckingFiles));
        let worker_state = Arc::clone(&state);
        let worker_runtime = runtime.clone();
        thread::Builder::new()
            .name("sh3d-trellis-installer".to_owned())
            .spawn(move || {
                let result = (|| -> Result<(), String> {
                    std::fs::create_dir_all(&worker_runtime.root).map_err(|e| e.to_string())?;
                    let script = worker_runtime.root.join("setup.ps1");
                    std::fs::write(
                        &script,
                        include_str!("../../../tools/workshop-runtime/setup.ps1"),
                    )
                    .map_err(|e| e.to_string())?;
                    std::fs::write(
                        worker_runtime.root.join("runtime.patch"),
                        include_str!("../../../tools/workshop-runtime/runtime.patch"),
                    )
                    .map_err(|e| e.to_string())?;
                    std::fs::write(
                        worker_runtime.root.join("models.json"),
                        include_str!("../../../tools/workshop-runtime/models.json"),
                    )
                    .map_err(|e| e.to_string())?;
                    set_state(
                        &worker_state,
                        RuntimeInstallState::Downloading(
                            "TRELLIS.2 4B FP16, about 16.5 GB; see setup.log for progress"
                                .to_owned(),
                        ),
                    );
                    let log = File::create(worker_runtime.root.join("setup.log"))
                        .map_err(|e| e.to_string())?;
                    let mut command = Command::new("powershell.exe");
                    command
                        .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"])
                        .arg(&script)
                        .arg("-Destination")
                        .arg(&worker_runtime.root)
                        .stdout(log.try_clone().map_err(|e| e.to_string())?)
                        .stderr(log)
                        .stdin(Stdio::null());
                    sh3d_workshop::native::hide_window(&mut command);
                    let status = command.status().map_err(|e| e.to_string())?;
                    if !status.success() || !worker_runtime.ready() {
                        return Err(format!(
                            "TRELLIS.2 setup failed. See {}",
                            worker_runtime.root.join("setup.log").display()
                        ));
                    }
                    Ok(())
                })();
                set_state(
                    &worker_state,
                    match result {
                        Ok(()) => RuntimeInstallState::Ready,
                        Err(error) => RuntimeInstallState::Failed(error),
                    },
                );
            })
            .expect("runtime installer thread");
        Self {
            state,
            native_models: Some(runtime.models()),
            full_models: false,
            runtime: WorkshopRuntime::at_root(runtime.root),
        }
    }

    pub fn start(runtime: WorkshopRuntime) -> Self {
        let state = Arc::new(Mutex::new(RuntimeInstallState::CheckingFiles));
        let worker_state = Arc::clone(&state);
        let worker_runtime = runtime.clone();
        thread::Builder::new()
            .name("sh3d-workshop-installer".to_owned())
            .spawn(move || {
                let result = install(&worker_runtime, &worker_state);
                set_state(
                    &worker_state,
                    match result {
                        Ok(()) => RuntimeInstallState::Ready,
                        Err(error) => RuntimeInstallState::Failed(error),
                    },
                );
            })
            .expect("the runtime installer thread must start");
        Self {
            state,
            runtime,
            native_models: None,
            full_models: false,
        }
    }

    #[must_use]
    pub fn state(&self) -> RuntimeInstallState {
        self.state.lock().map_or_else(
            |_| RuntimeInstallState::Failed("the installer stopped unexpectedly".to_owned()),
            |state| state.clone(),
        )
    }

    #[must_use]
    pub fn download_progress(&self) -> Option<f32> {
        if !matches!(self.state(), RuntimeInstallState::Downloading(_)) {
            return None;
        }
        let full_folder = self.runtime.root.join("models");
        let folder = self
            .native_models
            .as_ref()
            .or_else(|| (self.full_models && self.runtime.runtime_ready()).then_some(&full_folder));
        if let Some(folder) = folder {
            let manifest: serde_json::Value = serde_json::from_str(if self.full_models {
                include_str!("../../../tools/workshop-runtime/hunyuan-models.json")
            } else {
                include_str!("../../../tools/workshop-runtime/models.json")
            })
            .ok()?;
            let mut total = 0_u64;
            let mut downloaded = 0_u64;
            for file in manifest.as_array()? {
                let size = file.get("size")?.as_u64()?;
                total += size;
                let path = folder.join(file.get("name")?.as_str()?);
                let partial =
                    path.with_file_name(format!("{}.partial", path.file_name()?.to_string_lossy()));
                downloaded += path
                    .metadata()
                    .or_else(|_| partial.metadata())
                    .map_or(0, |m| m.len().min(size));
            }
            // Once files are present, compilation is indeterminate.
            return (downloaded < total).then_some(downloaded as f32 / total.max(1) as f32);
        }
        let downloads = self.runtime.install_parent().join(DOWNLOAD_FOLDER);
        let downloaded = [
            downloads.join("Hunyuan3D2_WinPortable_cu129.7z.001"),
            downloads.join("Hunyuan3D2_WinPortable_cu129.7z.002"),
        ]
        .iter()
        .filter_map(|path| path.metadata().ok())
        .map(|metadata| metadata.len())
        .sum::<u64>();
        Some(
            (downloaded as f64 / (ARCHIVE_PART_1_BYTES + ARCHIVE_PART_2_BYTES) as f64)
                .clamp(0.0, 1.0) as f32,
        )
    }
}

fn install(
    runtime: &WorkshopRuntime,
    state: &Arc<Mutex<RuntimeInstallState>>,
) -> Result<(), String> {
    install_base(runtime, state)?;
    set_state(state, RuntimeInstallState::DownloadingShapeModel);
    download_hunyuan_models(runtime)?;
    set_state(state, RuntimeInstallState::VerifyingModels);
    if !runtime.models_ready() {
        return Err("The Hunyuan mini model files are incomplete".to_owned());
    }
    Ok(())
}

fn install_base(
    runtime: &WorkshopRuntime,
    state: &Arc<Mutex<RuntimeInstallState>>,
) -> Result<(), String> {
    if !cfg!(windows) {
        return Err("automatic model installation is currently available on Windows".to_owned());
    }
    let parent = runtime.install_parent();
    let downloads = parent.join(DOWNLOAD_FOLDER);
    std::fs::create_dir_all(&downloads)
        .map_err(|error| format!("can't create {}: {error}", downloads.display()))?;
    if !runtime.runtime_ready() {
        let seven_zip = downloads.join("7zr.exe");
        download(SEVEN_ZIP_URL, &seven_zip, None)?;
        verify_sha256(&seven_zip, SEVEN_ZIP_SHA256)?;

        let part_1 = downloads.join("Hunyuan3D2_WinPortable_cu129.7z.001");
        let part_2 = downloads.join("Hunyuan3D2_WinPortable_cu129.7z.002");
        set_state(
            state,
            RuntimeInstallState::Downloading("the inference runtime (part 1 of 2)".to_owned()),
        );
        download(ARCHIVE_PART_1_URL, &part_1, Some(ARCHIVE_PART_1_BYTES))?;
        set_state(
            state,
            RuntimeInstallState::Downloading("the inference runtime (part 2 of 2)".to_owned()),
        );
        download(ARCHIVE_PART_2_URL, &part_2, Some(ARCHIVE_PART_2_BYTES))?;

        set_state(state, RuntimeInstallState::Extracting);
        let output_switch = format!("-o{}", parent.display());
        command_ok(
            Command::new(&seven_zip)
                .arg("x")
                .arg("-y")
                .arg(&part_1)
                .arg(output_switch),
            "extract the inference runtime",
        )?;
    }
    if !runtime.runtime_ready() {
        return Err("the runtime archive did not contain the expected server files".to_owned());
    }

    set_state(state, RuntimeInstallState::DownloadingBackgroundModel);
    let u2net = runtime.root.join("models").join("u2net").join("u2net.onnx");
    download(U2NET_URL, &u2net, None)?;
    Ok(())
}

fn download_hunyuan_models(runtime: &WorkshopRuntime) -> Result<(), String> {
    std::fs::create_dir_all(runtime.model_cache())
        .map_err(|error| format!("can't create the model cache: {error}"))?;
    let mut command = Command::new(runtime.python());
    command
        .current_dir(runtime.root())
        .arg("-m")
        .arg("huggingface_hub.commands.huggingface_cli")
        .arg("download")
        .arg("tencent/Hunyuan3D-2mini")
        .arg("--include")
        .arg("hunyuan3d-dit-v2-mini-turbo/*")
        .arg("hunyuan3d-vae-v2-mini-turbo/*")
        .arg("--exclude")
        .arg("*.ckpt")
        .arg("--local-dir")
        .arg(runtime.model_directory())
        .env("PYTHONUTF8", "1")
        .env("HF_HUB_CACHE", runtime.model_cache())
        .env("HY3DGEN_MODELS", runtime.model_cache())
        .env("HF_HUB_DISABLE_SYMLINKS_WARNING", "1");
    command_ok(&mut command, "download the Hunyuan3D model weights")
}

fn download(url: &str, destination: &Path, expected_size: Option<u64>) -> Result<(), String> {
    if expected_size.is_some_and(|size| destination.metadata().is_ok_and(|file| file.len() == size))
    {
        return Ok(());
    }
    if let Some(parent) = destination.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("can't create {}: {error}", parent.display()))?;
    }
    command_ok(
        Command::new("curl.exe")
            .arg("--location")
            .arg("--fail")
            .arg("--retry")
            .arg("8")
            .arg("--retry-delay")
            .arg("5")
            .arg("--continue-at")
            .arg("-")
            .arg("--output")
            .arg(destination)
            .arg(url),
        &format!("download {url}"),
    )?;
    if let Some(expected) = expected_size {
        let actual = destination
            .metadata()
            .map_err(|error| format!("can't inspect {}: {error}", destination.display()))?
            .len();
        if actual != expected {
            return Err(format!(
                "{} has {actual} bytes after download; expected {expected}",
                destination.display()
            ));
        }
    }
    Ok(())
}

fn verify_sha256(path: &Path, expected: &str) -> Result<(), String> {
    let mut file =
        File::open(path).map_err(|error| format!("can't verify {}: {error}", path.display()))?;
    let mut hash = Sha256::new();
    let mut buffer = [0_u8; 128 * 1024];
    loop {
        let read = file
            .read(&mut buffer)
            .map_err(|error| format!("can't verify {}: {error}", path.display()))?;
        if read == 0 {
            break;
        }
        hash.update(&buffer[..read]);
    }
    let actual = format!("{:x}", hash.finalize());
    if actual != expected {
        return Err(format!("{} failed its SHA-256 check", path.display()));
    }
    Ok(())
}

fn command_ok(command: &mut Command, description: &str) -> Result<(), String> {
    let status = command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map_err(|error| format!("can't {description}: {error}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("couldn't {description} ({status})"))
    }
}

fn set_state(state: &Arc<Mutex<RuntimeInstallState>>, value: RuntimeInstallState) {
    if let Ok(mut current) = state.lock() {
        *current = value;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_runtime_needs_both_server_files_and_both_model_weights() {
        let folder = tempfile::tempdir().expect("temp");
        let runtime = WorkshopRuntime::at_root(folder.path().join(RUNTIME_FOLDER));
        assert!(!runtime.runtime_ready());
        std::fs::create_dir_all(runtime.python().parent().unwrap()).expect("python folder");
        std::fs::write(runtime.python(), b"python").expect("python");
        std::fs::create_dir_all(runtime.api_server().parent().unwrap()).expect("server folder");
        std::fs::write(runtime.api_server(), b"server").expect("server");
        assert!(runtime.runtime_ready());
        assert!(!runtime.models_ready());

        for relative in [
            "hunyuan3d-dit-v2-mini-turbo/config.yaml",
            "hunyuan3d-dit-v2-mini-turbo/model.fp16.safetensors",
            "hunyuan3d-vae-v2-mini-turbo/config.yaml",
            "hunyuan3d-vae-v2-mini-turbo/model.fp16.safetensors",
        ] {
            let path = runtime.model_directory().join(relative);
            std::fs::create_dir_all(path.parent().unwrap()).expect("model folder");
            std::fs::write(path, b"weights").expect("model");
        }
        assert!(runtime.models_ready());
    }

    #[test]
    fn launch_configuration_is_internal_and_points_at_the_local_api() {
        let runtime = WorkshopRuntime::at_root(PathBuf::from("C:/Models/Hunyuan"));
        let launch = runtime.launch_settings();
        assert!(launch.program.ends_with("python_standalone\\python.exe"));
        assert!(launch.arguments.contains("api_server.py"));
        assert!(launch.arguments.contains("8081"));
        assert!(launch.working_directory.ends_with("Hunyuan3D-2"));
    }

    #[test]
    fn default_runtime_is_stored_beside_the_running_application() {
        let root = app_runtime_root(
            Some(Path::new("D:/SweetHome3D/bin/sh3d-app.exe")),
            Some(Path::new("D:/unrelated-working-directory")),
            Path::new("D:/temp"),
        );

        assert_eq!(
            root,
            PathBuf::from("D:/SweetHome3D/bin").join(RUNTIME_FOLDER)
        );
    }

    #[test]
    fn development_uses_an_existing_workspace_runtime() {
        let workspace = tempfile::tempdir().expect("workspace");
        let cargo_manifest = workspace.path().join("rust").join("Cargo.toml");
        std::fs::create_dir_all(cargo_manifest.parent().unwrap()).expect("rust folder");
        std::fs::write(cargo_manifest, b"[workspace]").expect("workspace manifest");
        let runtime_root = workspace
            .path()
            .join("tmp")
            .join("hunyuan-runtime")
            .join("extracted")
            .join(RUNTIME_FOLDER);
        let runtime = WorkshopRuntime::at_root(&runtime_root);
        for path in [runtime.python(), runtime.api_server()] {
            std::fs::create_dir_all(path.parent().unwrap()).expect("runtime folder");
            std::fs::write(path, b"installed").expect("runtime file");
        }
        for relative in [
            "hunyuan3d-dit-v2-mini-turbo/config.yaml",
            "hunyuan3d-dit-v2-mini-turbo/model.fp16.safetensors",
            "hunyuan3d-vae-v2-mini-turbo/config.yaml",
            "hunyuan3d-vae-v2-mini-turbo/model.fp16.safetensors",
        ] {
            let path = runtime.model_directory().join(relative);
            std::fs::create_dir_all(path.parent().unwrap()).expect("model folder");
            std::fs::write(path, b"weights").expect("model file");
        }

        let executable = workspace
            .path()
            .join("rust")
            .join("target")
            .join("debug")
            .join("sh3d-app.exe");
        assert_eq!(
            development_runtime_root(Some(&executable), None),
            Some(runtime_root)
        );
    }
}
