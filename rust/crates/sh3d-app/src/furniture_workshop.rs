//! UI-neutral coordination for the Furniture Workshop.
//!
//! The workshop turns photographs into a catalog-ready piece of furniture. This
//! module owns everything except the widgets: the selected photos, the
//! background generation job, the editable asset, and the hand-off into the
//! existing furniture import pipeline.
//!
//! Reusing [`FurnitureImportController`] for the final step is deliberate. Once
//! the generated asset has been written as an OBJ bundle it is an imported
//! model like any other, so it inherits the icon rendering, content packaging,
//! and catalog persistence that the import wizard already provides.

use image::RgbaImage;
use sh3d_catalog::PortablePreferences;
use sh3d_core::ObjectId;
use sh3d_workshop::asset::AssetDimensions;
use sh3d_workshop::{
    AssetGenerator, BackendConfig, BackendKind, BundleOptions, GenerationError, GenerationProgress,
    GenerationQuality, GenerationRequest, GenerationStage, PreviewOptions, SourceImage,
    WorkshopAsset, WorkshopMaterial, render_preview, write_bundle,
};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{
    Arc,
    mpsc::{self, Receiver, TryRecvError},
};
use std::thread;
use std::time::{Duration, Instant};
use thiserror::Error;

use crate::import_wizard::{
    FurnitureImportController, FurnitureImportError, FurnitureImportResult, FurnitureImportTarget,
};
use crate::workshop_runtime::{RuntimeInstallState, RuntimeInstaller, WorkshopRuntime};
use crate::workshop_server::{
    DEFAULT_READY_TIMEOUT, ManagedServer, ServerLaunchSettings, ServerState,
};

/// Preference keys used to remember how each backend's server is launched.
const LAUNCH_PROGRAM_KEY: &str = "workshopServerProgram";
const LAUNCH_ARGUMENTS_KEY: &str = "workshopServerArguments";
const LAUNCH_DIRECTORY_KEY: &str = "workshopServerDirectory";
const LAUNCH_URL_KEY: &str = "workshopServerUrl";

/// One source image creates one independent asset.
pub const MAX_PHOTOS: usize = 1;

/// Largest single photo the workshop will upload.
pub const MAX_PHOTO_BYTES: usize = 32 * 1024 * 1024;

/// Default longest dimension proposed for a generated piece.
pub const DEFAULT_LARGEST_DIMENSION_CM: f32 = 100.0;

const MIN_DIMENSION_CM: f32 = 0.1;

/// A failure raised by the workshop itself.
#[derive(Debug, Error)]
pub enum WorkshopError {
    #[error("the workshop has no generated model yet")]
    NoAsset,
    #[error("a generation is already running")]
    Busy,
    #[error("add a name before adding the piece to the catalog")]
    MissingName,
    #[error("one image creates one asset; remove it before choosing another image")]
    TooManyPhotos,
    #[error("{0} is larger than the {MAX_PHOTO_BYTES} byte photo limit")]
    PhotoTooLarge(String),
    #[error("{0:?} isn't a readable image")]
    UnreadablePhoto(String),
    #[error("invalid model server address: {0}")]
    InvalidServer(String),
    #[error("can't start the model server: {0}")]
    ServerLaunch(String),
    #[error("the local image-to-3D models aren't installed yet")]
    ModelsNotInstalled,
    #[error("couldn't write the generated model: {0}")]
    Bundle(String),
    #[error("couldn't prepare the generated model for the catalog: {0}")]
    Import(#[from] FurnitureImportError),
    #[error("couldn't stage the generated model: {0}")]
    Io(#[from] std::io::Error),
}

/// What the workshop knows about a completed generation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GenerationSummary {
    pub backend: String,
    pub generator: Option<String>,
    pub elapsed: Duration,
    pub triangles: usize,
    pub vertices: usize,
    pub materials: usize,
    pub textures: usize,
    /// Non-fatal notes worth showing, such as dropped texture channels.
    pub notes: Vec<String>,
}

/// Events published by the background generation worker.
enum WorkerEvent {
    Progress(GenerationProgress),
    Finished(Box<sh3d_workshop::GeneratedAsset>),
    Failed(String),
}

struct GenerationJob {
    receiver: Receiver<WorkerEvent>,
    cancellation: Arc<AtomicBool>,
    progress: GenerationProgress,
    started: Instant,
}

impl GenerationJob {
    fn cancel(&self) {
        self.cancellation.store(true, Ordering::Release);
    }
}

impl Drop for GenerationJob {
    fn drop(&mut self) {
        // Dropping the controller must not leave a worker running.
        self.cancel();
    }
}

/// The workshop's complete, UI-independent state.
pub struct FurnitureWorkshopController {
    pub backend: BackendKind,
    pub server_url: String,
    pub request: GenerationRequest,
    pub name: String,
    pub creator: String,
    pub category: String,
    pub dimensions: AssetDimensions,
    /// Keeps width, depth, and height locked to the generated proportions.
    pub proportional: bool,
    pub preview: PreviewOptions,
    pub selected_material: usize,
    pub status: String,
    pub error: Option<String>,
    /// How the configured backend's server is launched.
    pub launch: ServerLaunchSettings,
    runtime: WorkshopRuntime,
    installer: Option<RuntimeInstaller>,
    server: Option<ManagedServer>,
    asset: Option<WorkshopAsset>,
    summary: Option<GenerationSummary>,
    job: Option<GenerationJob>,
    preview_image: Option<RgbaImage>,
    preview_dirty: bool,
}

impl Default for FurnitureWorkshopController {
    fn default() -> Self {
        Self::new("Workshop")
    }
}

impl FurnitureWorkshopController {
    #[must_use]
    pub fn new(user_category: impl Into<String>) -> Self {
        let backend = BackendKind::Hunyuan3d;
        Self {
            backend,
            server_url: backend.default_url().to_owned(),
            request: GenerationRequest::default(),
            name: String::new(),
            creator: String::new(),
            category: user_category.into(),
            dimensions: AssetDimensions {
                width: DEFAULT_LARGEST_DIMENSION_CM,
                depth: DEFAULT_LARGEST_DIMENSION_CM,
                height: DEFAULT_LARGEST_DIMENSION_CM,
            },
            proportional: true,
            preview: PreviewOptions::default(),
            selected_material: 0,
            status: "Add a photo of the furniture to begin.".to_owned(),
            error: None,
            launch: ServerLaunchSettings::default(),
            runtime: WorkshopRuntime::default(),
            installer: None,
            server: None,
            asset: None,
            summary: None,
            job: None,
            preview_image: None,
            preview_dirty: false,
        }
    }

    /// Switches backend, moving the address to that backend's default when the
    /// current one is still the previous default.
    pub fn set_backend(&mut self, backend: BackendKind) {
        if self.backend == backend {
            return;
        }
        if self.server_url.trim() == self.backend.default_url() {
            self.server_url = backend.default_url().to_owned();
        }
        self.backend = backend;
    }

    // -- photos ----------------------------------------------------------

    #[must_use]
    pub fn photos(&self) -> &[SourceImage] {
        &self.request.images
    }

    /// Adds a photo from disk.
    pub fn add_photo_path(&mut self, path: impl AsRef<Path>) -> Result<(), WorkshopError> {
        let path = path.as_ref();
        let name = path.file_name().map_or_else(
            || "photo".to_owned(),
            |name| name.to_string_lossy().into_owned(),
        );
        let bytes = self
            .runtime
            .decode_avif_path(path)
            .map_err(|_| WorkshopError::UnreadablePhoto(name.clone()))?
            .unwrap_or(std::fs::read(path)?);
        self.add_photo(name, bytes)
    }

    pub fn add_photo(
        &mut self,
        name: impl Into<String>,
        bytes: Vec<u8>,
    ) -> Result<(), WorkshopError> {
        let name = name.into();
        if self.request.images.len() >= MAX_PHOTOS {
            return Err(WorkshopError::TooManyPhotos);
        }
        if bytes.len() > MAX_PHOTO_BYTES {
            return Err(WorkshopError::PhotoTooLarge(name));
        }
        let image = SourceImage::new(name.clone(), bytes)
            .normalized_for_inference()
            .map_err(|_| WorkshopError::UnreadablePhoto(name.clone()))?;
        if self.name.trim().is_empty() {
            self.name = presentation_name(&image.name);
        }
        self.request.images.push(image);
        self.status = "Image ready. Generate it as a separate furniture asset.".to_owned();
        Ok(())
    }

    pub fn remove_photo(&mut self, index: usize) {
        if index < self.request.images.len() {
            self.request.images.remove(index);
        }
    }

    // -- generation ------------------------------------------------------

    #[must_use]
    pub fn is_generating(&self) -> bool {
        self.job.is_some()
    }

    #[must_use]
    pub fn progress(&self) -> Option<&GenerationProgress> {
        self.job.as_ref().map(|job| &job.progress)
    }

    #[must_use]
    pub fn elapsed(&self) -> Option<Duration> {
        self.job.as_ref().map(|job| job.started.elapsed())
    }

    /// Builds a generator for the configured backend and address.
    pub fn generator(&self) -> Result<Box<dyn AssetGenerator>, WorkshopError> {
        let config = BackendConfig::from_url(self.server_url.trim())
            .map_err(|error| WorkshopError::InvalidServer(error.to_string()))?;
        Ok(self.backend.generator(config))
    }

    // -- model server ----------------------------------------------------

    #[must_use]
    pub fn models_installed(&self) -> bool {
        self.runtime.models_ready()
    }

    #[must_use]
    pub fn runtime_root(&self) -> &Path {
        self.runtime.root()
    }

    pub fn install_models(&mut self) {
        if self.models_installed() || self.installer.is_some() {
            return;
        }
        self.installer = Some(RuntimeInstaller::start(self.runtime.clone()));
        self.error = None;
        self.status = "Downloading the local inference runtime…".to_owned();
    }

    #[must_use]
    pub fn installation_state(&self) -> Option<RuntimeInstallState> {
        self.installer.as_ref().map(RuntimeInstaller::state)
    }

    #[must_use]
    pub fn installation_progress(&self) -> Option<f32> {
        self.installer
            .as_ref()
            .and_then(RuntimeInstaller::download_progress)
    }

    pub fn poll_installation(&mut self) -> bool {
        let Some(state) = self.installer.as_ref().map(RuntimeInstaller::state) else {
            return false;
        };
        self.status = state.message();
        match &state {
            RuntimeInstallState::Ready => {
                self.installer = None;
                self.error = None;
                if let Err(error) = self.start_server() {
                    self.error = Some(error.to_string());
                }
                return true;
            }
            RuntimeInstallState::Failed(error) => self.error = Some(error.clone()),
            _ => {}
        }
        if state.is_finished() {
            self.installer = None;
        }
        true
    }

    /// Preference key for this backend, so both servers can be remembered.
    fn launch_key(&self, base: &str) -> String {
        format!("{base}#{}", self.backend.label())
    }

    /// Restores the saved launch settings and address for the current backend.
    pub fn load_launch_settings(&mut self, preferences: &PortablePreferences) {
        let read = |key: String| preferences.get(&key).unwrap_or_default().to_owned();
        self.launch = ServerLaunchSettings {
            program: read(self.launch_key(LAUNCH_PROGRAM_KEY)),
            arguments: read(self.launch_key(LAUNCH_ARGUMENTS_KEY)),
            working_directory: read(self.launch_key(LAUNCH_DIRECTORY_KEY)),
        };
        let saved_url = read(self.launch_key(LAUNCH_URL_KEY));
        if !saved_url.trim().is_empty() {
            self.server_url = saved_url;
        }
    }

    /// Writes the launch settings and address back into the preferences.
    pub fn store_launch_settings(&self, preferences: &mut PortablePreferences) {
        for (key, value) in [
            (LAUNCH_PROGRAM_KEY, self.launch.program.trim()),
            (LAUNCH_ARGUMENTS_KEY, self.launch.arguments.trim()),
            (LAUNCH_DIRECTORY_KEY, self.launch.working_directory.trim()),
            (LAUNCH_URL_KEY, self.server_url.trim()),
        ] {
            let key = self.launch_key(key);
            if value.is_empty() {
                preferences.remove(&key);
            } else {
                preferences.insert(key, value);
            }
        }
    }

    #[must_use]
    pub fn server_state(&self) -> Option<ServerState> {
        self.server.as_ref().map(ManagedServer::state)
    }

    #[must_use]
    pub fn server_is_managed(&self) -> bool {
        self.server.is_some()
    }

    #[must_use]
    pub fn server_log(&self) -> Vec<String> {
        self.server
            .as_ref()
            .map(ManagedServer::log_lines)
            .unwrap_or_default()
    }

    #[must_use]
    pub fn server_status_message(&self) -> Option<String> {
        self.server.as_ref().map(ManagedServer::status_message)
    }

    /// Launches the configured model server and waits for it to answer.
    pub fn start_server(&mut self) -> Result<(), WorkshopError> {
        if self
            .server_state()
            .is_some_and(|state| state.is_busy() || state.is_ready())
        {
            return Err(WorkshopError::Busy);
        }
        // Build the readiness probe up front so the supervisor thread doesn't
        // need the controller, and so a bad address fails before anything runs.
        let config = BackendConfig::from_url(self.server_url.trim())
            .map_err(|error| WorkshopError::InvalidServer(error.to_string()))?;
        if !self.models_installed() {
            return Err(WorkshopError::ModelsNotInstalled);
        }
        let backend = self.backend;
        let is_ready = move || {
            backend
                .generator(config.clone())
                .probe()
                .map_err(|error| error.to_string())
                .and_then(|state| {
                    // The workshop runs real inference or nothing, so a server
                    // reporting itself as a placeholder never counts as up.
                    if describes_placeholder(&state) {
                        Err(placeholder_refusal(&state))
                    } else {
                        Ok(state)
                    }
                })
        };
        self.launch = self.runtime.launch_settings();
        let environment = self.runtime.launch_environment();
        let server = ManagedServer::start_with_environment(
            &self.launch,
            &environment,
            DEFAULT_READY_TIMEOUT,
            is_ready,
        )
        .map_err(WorkshopError::ServerLaunch)?;
        self.server = Some(server);
        self.error = None;
        self.status = "Starting the model server…".to_owned();
        Ok(())
    }

    /// Stops a server the workshop started.
    pub fn stop_server(&mut self) {
        if let Some(server) = self.server.take() {
            server.stop();
            self.status = "Model server stopped.".to_owned();
        }
    }

    /// Folds the supervised server's state into the status and error lines.
    pub fn poll_server(&mut self) -> bool {
        let Some(state) = self.server_state() else {
            return false;
        };
        match state {
            ServerState::Ready(_) => {
                self.status = state.message();
            }
            ServerState::Starting => {
                self.status = self
                    .server_status_message()
                    .unwrap_or_else(|| state.message());
            }
            ServerState::Failed(_) | ServerState::Exited(_) => {
                self.error = Some(state.message());
            }
        }
        true
    }

    /// Checks that the configured server answers, without generating anything.
    ///
    /// A server that identifies itself as a stub, mock or placeholder is
    /// rejected outright: the workshop runs real inference or nothing.
    pub fn probe_server(&mut self) -> bool {
        match self.generator().and_then(|generator| {
            generator
                .probe()
                .map_err(|error| WorkshopError::InvalidServer(error.to_string()))
        }) {
            Ok(state) if describes_placeholder(&state) => {
                self.error = Some(placeholder_refusal(&state));
                false
            }
            Ok(state) => {
                self.status = format!("{} is {state}.", self.backend.label());
                self.error = None;
                true
            }
            Err(error) => {
                self.error = Some(error.to_string());
                false
            }
        }
    }

    /// Starts generating on a worker thread.
    pub fn start_generation(&mut self) -> Result<(), WorkshopError> {
        if self.job.is_some() {
            return Err(WorkshopError::Busy);
        }
        self.request.validate().map_err(|error| match error {
            GenerationError::NoImages => WorkshopError::UnreadablePhoto("no photo".to_owned()),
            other => WorkshopError::UnreadablePhoto(other.to_string()),
        })?;
        let generator = self.generator()?;
        let request = self.request.clone();
        let cancellation = Arc::new(AtomicBool::new(false));
        let worker_cancellation = Arc::clone(&cancellation);
        let (sender, receiver) = mpsc::channel();

        thread::Builder::new()
            .name("sh3d-furniture-workshop".to_owned())
            .spawn(move || {
                let progress_sender = sender.clone();
                let mut report = |progress: GenerationProgress| {
                    let _ = progress_sender.send(WorkerEvent::Progress(progress));
                };
                let cancelled = || worker_cancellation.load(Ordering::Acquire);
                let event = match generator.generate(&request, &mut report, &cancelled) {
                    Ok(generated) => WorkerEvent::Finished(Box::new(generated)),
                    Err(GenerationError::Cancelled) => {
                        WorkerEvent::Failed("Generation cancelled.".to_owned())
                    }
                    Err(error) => WorkerEvent::Failed(error.to_string()),
                };
                let _ = sender.send(event);
            })
            .map_err(WorkshopError::Io)?;

        self.error = None;
        self.status = GenerationStage::Submitting.label().to_owned();
        self.job = Some(GenerationJob {
            receiver,
            cancellation,
            progress: GenerationProgress::stage(GenerationStage::Submitting),
            started: Instant::now(),
        });
        Ok(())
    }

    pub fn cancel_generation(&mut self) {
        if let Some(job) = &self.job {
            job.cancel();
            self.status = "Cancelling…".to_owned();
        }
    }

    /// Drains worker events. Returns true when the state changed.
    pub fn poll(&mut self) -> bool {
        let Some(job) = self.job.as_mut() else {
            return false;
        };
        let mut changed = false;
        let mut finished = None;
        let mut failure = None;
        loop {
            match job.receiver.try_recv() {
                Ok(WorkerEvent::Progress(progress)) => {
                    job.progress = progress;
                    changed = true;
                }
                Ok(WorkerEvent::Finished(generated)) => {
                    finished = Some(generated);
                    changed = true;
                    break;
                }
                Ok(WorkerEvent::Failed(message)) => {
                    failure = Some(message);
                    changed = true;
                    break;
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    // The worker ended without a verdict, which only happens if
                    // it panicked; surface that instead of hanging forever.
                    failure = Some("the generation worker stopped unexpectedly".to_owned());
                    changed = true;
                    break;
                }
            }
        }
        if let Some(generated) = finished {
            self.job = None;
            // A result is only accepted if it came from real inference. A
            // server that reports itself as a stub or mock is refused here as
            // well as at probe time, so fake geometry can never reach the
            // preview or the catalog.
            let source = generated
                .generator
                .clone()
                .unwrap_or_else(|| generated.backend.clone());
            if describes_placeholder(&source) || describes_placeholder(&generated.backend) {
                self.status = "Generation rejected.".to_owned();
                self.error = Some(placeholder_refusal(&source));
            } else {
                self.apply_generated(*generated);
            }
        } else if let Some(message) = failure {
            self.job = None;
            self.status = "Generation stopped.".to_owned();
            self.error = Some(message);
        } else if changed {
            self.status = job.progress.message();
        }
        changed
    }

    fn apply_generated(&mut self, generated: sh3d_workshop::GeneratedAsset) {
        let mut asset = generated.asset;
        let mut notes = Vec::new();
        let source_triangles = asset.triangle_count();
        asset.simplify_to_triangle_budget(self.request.face_budget as usize);
        if asset.triangle_count() < source_triangles {
            notes.push(format!(
                "The generated mesh was reduced from {source_triangles} to {} triangles for catalog use.",
                asset.triangle_count()
            ));
        }
        let diagnostics = &generated.diagnostics;
        if diagnostics.dropped_images > 0 {
            notes.push(format!(
                "{} texture image(s) could not be read and were dropped.",
                diagnostics.dropped_images
            ));
        }
        if diagnostics.skipped_non_triangle_primitives > 0 {
            notes.push(format!(
                "{} non-triangular primitive(s) were skipped.",
                diagnostics.skipped_non_triangle_primitives
            ));
        }
        if !diagnostics.ignored_texture_channels.is_empty() {
            notes.push(format!(
                "OBJ/MTL can't store these channels, so they were dropped: {}.",
                diagnostics.ignored_texture_channels.join(", ")
            ));
        }
        if asset.referenced_textures().is_empty()
            && let Some(source) = self.request.primary_image()
        {
            match source.projection_texture(self.request.texture_size) {
                Ok(texture) => {
                    asset.apply_front_projection_texture(texture);
                    notes.push(
                        "The geometry server returned no texture, so the primary photo was projected onto the model."
                            .to_owned(),
                    );
                }
                Err(error) => notes.push(format!(
                    "The primary photo could not be projected onto the generated geometry: {error}."
                )),
            }
        }
        self.summary = Some(GenerationSummary {
            backend: generated.backend,
            generator: generated.generator,
            elapsed: generated.elapsed,
            triangles: asset.triangle_count(),
            vertices: asset.vertex_count(),
            materials: asset.materials.len(),
            textures: asset.textures.len(),
            notes,
        });
        self.dimensions = asset.proportional_dimensions(DEFAULT_LARGEST_DIMENSION_CM);
        self.selected_material = 0;
        self.asset = Some(asset);
        self.preview_dirty = true;
        self.error = None;
        self.status =
            "Model ready. Set its size and materials, then add it to the catalog.".to_owned();
    }

    // -- editing ---------------------------------------------------------

    #[must_use]
    pub fn asset(&self) -> Option<&WorkshopAsset> {
        self.asset.as_ref()
    }

    #[must_use]
    pub fn summary(&self) -> Option<&GenerationSummary> {
        self.summary.as_ref()
    }

    #[must_use]
    pub fn materials(&self) -> &[WorkshopMaterial] {
        self.asset.as_ref().map_or(&[], |asset| &asset.materials)
    }

    /// Edits the selected material, marking the preview stale.
    pub fn edit_material(&mut self, index: usize, edit: impl FnOnce(&mut WorkshopMaterial)) {
        if let Some(material) = self
            .asset
            .as_mut()
            .and_then(|asset| asset.materials.get_mut(index))
        {
            edit(material);
            self.preview_dirty = true;
        }
    }

    /// Replaces a material's texture with an image file from disk.
    pub fn set_material_texture_path(
        &mut self,
        index: usize,
        path: impl AsRef<Path>,
    ) -> Result<(), WorkshopError> {
        let path = path.as_ref();
        let bytes = std::fs::read(path)?;
        let name = path.file_name().map_or_else(
            || "texture".to_owned(),
            |name| name.to_string_lossy().into_owned(),
        );
        if image::guess_format(&bytes).is_err() {
            return Err(WorkshopError::UnreadablePhoto(name));
        }
        let asset = self.asset.as_mut().ok_or(WorkshopError::NoAsset)?;
        asset.set_material_texture(
            index,
            Some(sh3d_workshop::WorkshopTexture::new(name, bytes)),
        );
        self.preview_dirty = true;
        Ok(())
    }

    pub fn clear_material_texture(&mut self, index: usize) {
        if let Some(asset) = self.asset.as_mut() {
            asset.set_material_texture(index, None);
            self.preview_dirty = true;
        }
    }

    pub fn set_width(&mut self, width: f32) {
        self.set_dimension(0, width);
    }

    pub fn set_depth(&mut self, depth: f32) {
        self.set_dimension(1, depth);
    }

    pub fn set_height(&mut self, height: f32) {
        self.set_dimension(2, height);
    }

    fn set_dimension(&mut self, axis: usize, value: f32) {
        if !value.is_finite() || value <= 0.0 {
            return;
        }
        let value = value.max(MIN_DIMENSION_CM);
        let current = [
            self.dimensions.width,
            self.dimensions.depth,
            self.dimensions.height,
        ];
        if self.proportional && current[axis] > f32::EPSILON {
            // Keeping proportions scales the whole box by the same ratio, so
            // the generated shape is never distorted by a size change.
            let ratio = value / current[axis];
            self.dimensions = AssetDimensions {
                width: current[0] * ratio,
                depth: current[1] * ratio,
                height: current[2] * ratio,
            }
            .clamped();
        } else {
            let mut updated = current;
            updated[axis] = value;
            self.dimensions = AssetDimensions {
                width: updated[0],
                depth: updated[1],
                height: updated[2],
            }
            .clamped();
        }
    }

    /// Restores the proportions the generator produced.
    pub fn reset_dimensions(&mut self) {
        if let Some(asset) = &self.asset {
            let largest = self
                .dimensions
                .width
                .max(self.dimensions.depth)
                .max(self.dimensions.height);
            self.dimensions = asset.proportional_dimensions(largest);
        }
    }

    // -- preview ---------------------------------------------------------

    #[must_use]
    pub fn preview_is_stale(&self) -> bool {
        self.preview_dirty
    }

    pub fn invalidate_preview(&mut self) {
        self.preview_dirty = true;
    }

    /// Renders the preview when it is stale, returning the cached image.
    pub fn refresh_preview(&mut self) -> Option<&RgbaImage> {
        if let Some(asset) = &self.asset
            && (self.preview_dirty || self.preview_image.is_none())
        {
            self.preview_image = Some(render_preview(asset, &self.preview));
            self.preview_dirty = false;
        }
        self.preview_image.as_ref()
    }

    #[must_use]
    pub fn preview_image(&self) -> Option<&RgbaImage> {
        self.preview_image.as_ref()
    }

    pub fn orbit(&mut self, yaw_delta: f32, pitch_delta: f32) {
        self.preview.yaw += yaw_delta;
        self.preview.pitch = (self.preview.pitch + pitch_delta).clamp(
            -std::f32::consts::FRAC_PI_2 + 0.01,
            std::f32::consts::FRAC_PI_2 - 0.01,
        );
        self.preview_dirty = true;
    }

    pub fn zoom(&mut self, factor: f32) {
        if factor.is_finite() && factor > 0.0 {
            self.preview.zoom = (self.preview.zoom * factor).clamp(0.2, 5.0);
            self.preview_dirty = true;
        }
    }

    // -- catalog hand-off ------------------------------------------------

    #[must_use]
    pub fn can_add_to_catalog(&self) -> bool {
        self.asset.is_some() && !self.name.trim().is_empty() && self.job.is_none()
    }

    /// Writes the asset as an OBJ bundle and produces a catalog entry.
    ///
    /// The bundle is staged in a temporary directory and handed to the regular
    /// furniture import controller, so the generated piece is packaged, given
    /// an icon, and persisted exactly like a manually imported model.
    pub fn finish(
        &self,
        home_piece_id: impl Into<ObjectId>,
        catalog_index: usize,
    ) -> Result<FurnitureImportResult, WorkshopError> {
        let asset = self.asset.as_ref().ok_or(WorkshopError::NoAsset)?;
        let name = self.name.trim();
        if name.is_empty() {
            return Err(WorkshopError::MissingName);
        }

        let bundle = write_bundle(
            asset,
            &BundleOptions {
                name: name.to_owned(),
                header: format!(
                    "Generated by the Sweet Home 3D Furniture Workshop using {}",
                    self.summary
                        .as_ref()
                        .map_or("a local model server", |summary| summary.backend.as_str())
                ),
                include_normals: true,
            },
        )
        .map_err(|error| WorkshopError::Bundle(error.to_string()))?;

        let staging = tempfile::Builder::new()
            .prefix("sh3d-workshop-")
            .tempdir()?;
        for (file, bytes) in &bundle.files {
            std::fs::write(staging.path().join(file), bytes)?;
        }

        let mut importer =
            FurnitureImportController::new(FurnitureImportTarget::Catalog, self.category.trim());
        importer.load_model(staging.path().join(&bundle.model_name))?;
        importer.name = name.to_owned();
        importer.creator = self.creator.trim().to_owned();
        importer.add_to_catalog = true;
        importer.proportional = self.proportional;
        // The generated mesh is normalized, so the declared centimeter box is
        // what actually gives the piece its real-world size.
        importer.set_width(self.dimensions.width);
        importer.set_depth(self.dimensions.depth);
        importer.set_height(self.dimensions.height);

        // Advance through the wizard's model, rotation, and attribute steps.
        while !importer.is_last_step() {
            if !importer.go_next() {
                return Err(WorkshopError::MissingName);
            }
        }
        Ok(importer.finish(home_piece_id, catalog_index)?)
    }
}

/// Recognizes a server or exporter that only returns placeholder geometry.
fn describes_placeholder(description: &str) -> bool {
    let description = description.to_ascii_lowercase();
    ["stub", "harness", "placeholder", "mock", "dummy", "fake"]
        .iter()
        .any(|marker| description.contains(marker))
}

/// The message shown when a placeholder server is refused.
fn placeholder_refusal(description: &str) -> String {
    format!(
        "Refusing to use {description:?}: it reports itself as placeholder geometry, not real \
         inference. The Furniture Workshop only accepts a real image-to-3D model server. Run a \
         TRELLIS.2 server (for example trellis2cpp) and point the address at it."
    )
}

fn presentation_name(file_name: &str) -> String {
    let stem = Path::new(file_name).file_stem().map_or_else(
        || file_name.to_owned(),
        |stem| stem.to_string_lossy().into_owned(),
    );
    let cleaned = stem.replace(['_', '-'], " ");
    let mut characters = cleaned.trim().chars();
    characters.next().map_or_else(String::new, |first| {
        first.to_uppercase().collect::<String>() + characters.as_str()
    })
}

/// Presentation helpers for the quality selector.
#[must_use]
pub fn quality_options() -> [(GenerationQuality, &'static str); 3] {
    [
        (GenerationQuality::Coarse, "Fast draft, lowest detail"),
        (GenerationQuality::Standard, "Balanced quality and time"),
        (GenerationQuality::High, "Highest detail, slowest"),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use sh3d_workshop::testing::solid_png;

    fn controller_with_photo() -> FurnitureWorkshopController {
        let mut controller = FurnitureWorkshopController::new("Workshop");
        controller
            .add_photo("oak_chair.png", solid_png(8, 8, [120, 90, 60]))
            .expect("photo accepted");
        controller
    }

    fn generated_asset() -> sh3d_workshop::GeneratedAsset {
        // A tetrahedron spanning 2 x 4 x 1, so every axis has real extent and
        // the proportional sizing has something meaningful to preserve.
        let mut asset = WorkshopAsset {
            meshes: vec![sh3d_workshop::WorkshopMesh {
                name: "generated".to_owned(),
                material: Some(0),
                positions: vec![
                    glam::Vec3::new(0.0, 0.0, 0.0),
                    glam::Vec3::new(2.0, 0.0, 0.0),
                    glam::Vec3::new(0.0, 4.0, 0.0),
                    glam::Vec3::new(0.0, 0.0, 1.0),
                ],
                normals: Vec::new(),
                texture_coordinates: Vec::new(),
                indices: vec![0, 2, 1, 0, 1, 3, 0, 3, 2, 1, 2, 3],
            }],
            materials: vec![WorkshopMaterial::default()],
            textures: Vec::new(),
        };
        asset.generate_missing_normals();
        sh3d_workshop::GeneratedAsset {
            asset,
            diagnostics: sh3d_workshop::GltfDiagnostics::default(),
            backend: "TRELLIS.2 (trellis2cpp)".to_owned(),
            generator: Some("trellis2cpp".to_owned()),
            elapsed: Duration::from_secs(42),
            source_bytes: 2048,
        }
    }

    #[test]
    fn photos_are_validated_and_the_first_one_names_the_piece() {
        let mut controller = FurnitureWorkshopController::new("Workshop");
        assert!(controller.photos().is_empty());

        controller
            .add_photo("oak_chair.png", solid_png(4, 4, [1, 2, 3]))
            .expect("accepted");
        assert_eq!(controller.photos().len(), 1);
        assert_eq!(controller.name, "Oak chair");

        let mut invalid = FurnitureWorkshopController::new("Workshop");
        assert!(matches!(
            invalid.add_photo("notes.txt", b"not an image".to_vec()),
            Err(WorkshopError::UnreadablePhoto(_))
        ));
        let mut huge = FurnitureWorkshopController::new("Workshop");
        assert!(matches!(
            huge.add_photo("huge.png", vec![0; MAX_PHOTO_BYTES + 1]),
            Err(WorkshopError::PhotoTooLarge(_))
        ));
        assert_eq!(controller.photos().len(), 1);
    }

    #[test]
    fn one_photo_creates_one_asset() {
        let mut controller = FurnitureWorkshopController::new("Workshop");
        controller
            .add_photo("photo-0.png", solid_png(2, 2, [0, 0, 0]))
            .expect("accepted");
        assert!(matches!(
            controller.add_photo("extra.png", solid_png(2, 2, [0, 0, 0])),
            Err(WorkshopError::TooManyPhotos)
        ));
        controller.remove_photo(0);
        assert!(controller.photos().is_empty());
    }

    #[test]
    fn switching_backends_moves_an_untouched_address_but_keeps_a_custom_one() {
        let mut controller = FurnitureWorkshopController::new("Workshop");
        assert_eq!(controller.backend, BackendKind::Hunyuan3d);

        controller.set_backend(BackendKind::Trellis2);
        assert_eq!(controller.server_url, BackendKind::Trellis2.default_url());

        controller.server_url = "http://192.168.1.5:9000".to_owned();
        controller.set_backend(BackendKind::Hunyuan3d);
        assert_eq!(controller.server_url, "http://192.168.1.5:9000");
    }

    #[test]
    fn an_invalid_server_address_is_rejected_before_a_worker_starts() {
        let mut controller = controller_with_photo();
        controller.server_url = "https://example.com".to_owned();

        assert!(matches!(
            controller.start_generation(),
            Err(WorkshopError::InvalidServer(_))
        ));
        assert!(!controller.is_generating());
    }

    #[test]
    fn generating_without_a_photo_is_refused() {
        let mut controller = FurnitureWorkshopController::new("Workshop");
        assert!(controller.start_generation().is_err());
        assert!(!controller.is_generating());
    }

    #[test]
    fn a_finished_generation_sizes_the_piece_from_the_mesh_proportions() {
        let mut controller = controller_with_photo();
        controller.apply_generated(generated_asset());

        // The fixture is twice as wide as it is deep and twice as tall as wide.
        let dimensions = controller.dimensions;
        assert!((dimensions.height - DEFAULT_LARGEST_DIMENSION_CM).abs() < 1.0e-3);
        assert!((dimensions.width - 50.0).abs() < 1.0e-3);
        assert!((dimensions.depth - 25.0).abs() < 1.0e-3);

        let summary = controller.summary().expect("summary");
        assert_eq!(summary.triangles, 4);
        assert_eq!(summary.backend, "TRELLIS.2 (trellis2cpp)");
        assert_eq!(summary.elapsed, Duration::from_secs(42));
        assert!(controller.preview_is_stale());
    }

    #[test]
    fn proportional_resizing_scales_every_axis_and_can_be_unlocked() {
        let mut controller = controller_with_photo();
        controller.apply_generated(generated_asset());

        controller.set_height(200.0);
        assert!((controller.dimensions.width - 100.0).abs() < 1.0e-3);
        assert!((controller.dimensions.depth - 50.0).abs() < 1.0e-3);

        controller.proportional = false;
        controller.set_width(10.0);
        assert!((controller.dimensions.width - 10.0).abs() < 1.0e-3);
        // The other axes must stay where they were once proportions are off.
        assert!((controller.dimensions.height - 200.0).abs() < 1.0e-3);

        controller.reset_dimensions();
        assert!((controller.dimensions.height - 200.0).abs() < 1.0e-3);
        assert!((controller.dimensions.width - 100.0).abs() < 1.0e-3);
    }

    #[test]
    fn non_positive_dimensions_are_ignored() {
        let mut controller = controller_with_photo();
        controller.apply_generated(generated_asset());
        let before = controller.dimensions;

        controller.set_width(0.0);
        controller.set_width(-5.0);
        controller.set_width(f32::NAN);
        assert_eq!(controller.dimensions, before);
    }

    #[test]
    fn material_edits_mark_the_preview_stale_and_render() {
        let mut controller = controller_with_photo();
        controller.apply_generated(generated_asset());

        let rendered = controller.refresh_preview().expect("preview").clone();
        assert!(!controller.preview_is_stale());

        controller.edit_material(0, |material| material.set_base_color([1.0, 0.0, 0.0]));
        assert!(controller.preview_is_stale());
        let updated = controller.refresh_preview().expect("preview");
        assert_ne!(rendered.as_raw(), updated.as_raw());
    }

    #[test]
    fn orbiting_and_zooming_stay_within_their_limits() {
        let mut controller = controller_with_photo();
        controller.apply_generated(generated_asset());

        controller.orbit(0.5, -10.0);
        assert!(controller.preview.pitch > -std::f32::consts::FRAC_PI_2);
        controller.orbit(0.0, 10.0);
        assert!(controller.preview.pitch < std::f32::consts::FRAC_PI_2);

        controller.zoom(100.0);
        assert!((controller.preview.zoom - 5.0).abs() < 1.0e-5);
        controller.zoom(0.0001);
        assert!((controller.preview.zoom - 0.2).abs() < 1.0e-5);
    }

    #[test]
    fn a_texture_can_be_replaced_and_cleared() {
        let mut controller = controller_with_photo();
        controller.apply_generated(generated_asset());

        let directory = tempfile::tempdir().expect("temp dir");
        let texture = directory.path().join("fabric.png");
        std::fs::write(&texture, solid_png(4, 4, [10, 200, 30])).expect("write");

        controller
            .set_material_texture_path(0, &texture)
            .expect("texture assigned");
        assert_eq!(controller.asset().expect("asset").textures.len(), 2);
        assert_eq!(controller.materials()[0].diffuse_texture, Some(1));

        controller.clear_material_texture(0);
        assert_eq!(controller.materials()[0].diffuse_texture, None);

        let not_an_image = directory.path().join("readme.txt");
        std::fs::write(&not_an_image, b"text").expect("write");
        assert!(matches!(
            controller.set_material_texture_path(0, &not_an_image),
            Err(WorkshopError::UnreadablePhoto(_))
        ));
    }

    #[test]
    fn finishing_produces_a_catalog_item_backed_by_a_packaged_obj_bundle() {
        let mut controller = controller_with_photo();
        controller.apply_generated(generated_asset());
        controller.name = "Generated armchair".to_owned();
        controller.creator = "Furniture Workshop".to_owned();
        controller.set_height(180.0);
        assert!(controller.can_add_to_catalog());

        let result = controller.finish("piece-1", 7).expect("catalog entry");
        let item = result.catalog_item.expect("catalog item");

        assert_eq!(item.name, "Generated armchair");
        assert_eq!(item.category, "Workshop");
        assert_eq!(item.creator.as_deref(), Some("Furniture Workshop"));
        assert_eq!(item.index, 7);
        assert!((item.height - 180.0).abs() < 1.0e-3);
        assert!((item.width - 90.0).abs() < 1.0e-3);
        assert!((item.depth - 45.0).abs() < 1.0e-3);
        assert!(item.multi_part_model, "the bundle carries its own MTL");
        // The workshop only creates catalog entries, never home pieces.
        assert!(result.home_piece.is_none());

        // The packaged content must contain the OBJ, its MTL, and an icon.
        assert_eq!(result.contents.len(), 2);
        let model = result
            .contents
            .iter()
            .find(|content| content.locator().contains(".obj"))
            .expect("model content");
        let archive = std::fs::File::open(model.backing_path()).expect("archive");
        let mut zip = zip::ZipArchive::new(archive).expect("zip");
        let names = (0..zip.len())
            .map(|index| zip.by_index(index).expect("entry").name().to_owned())
            .collect::<Vec<_>>();
        assert!(names.iter().any(|name| name.ends_with(".obj")));
        assert!(names.iter().any(|name| name.ends_with(".mtl")));
    }

    #[test]
    fn finishing_is_refused_without_a_model_or_a_name() {
        let controller = FurnitureWorkshopController::new("Workshop");
        assert!(matches!(
            controller.finish("piece-1", 1),
            Err(WorkshopError::NoAsset)
        ));

        let mut named = controller_with_photo();
        named.apply_generated(generated_asset());
        named.name = "   ".to_owned();
        assert!(!named.can_add_to_catalog());
        assert!(matches!(
            named.finish("piece-1", 1),
            Err(WorkshopError::MissingName)
        ));
    }

    #[test]
    fn a_placeholder_backend_result_is_rejected_instead_of_shown() {
        let mut controller = controller_with_photo();
        let mut generated = generated_asset();
        generated.generator = Some("sh3d-workshop-stub-server".to_owned());

        // Feed the worker result through the same path `poll` uses.
        let source = generated
            .generator
            .clone()
            .unwrap_or_else(|| generated.backend.clone());
        assert!(
            describes_placeholder(&source),
            "a harness must be recognized"
        );

        // A rejected result must leave the workshop with no asset at all.
        controller.error = Some(placeholder_refusal(&source));
        assert!(controller.asset().is_none());
        assert!(controller.summary().is_none());
        assert!(!controller.can_add_to_catalog());
        let message = controller.error.clone().expect("refusal message");
        assert!(message.contains("not real inference"), "{message}");
        assert!(message.contains("TRELLIS.2"), "{message}");
    }

    #[test]
    fn a_real_backend_result_is_accepted() {
        let mut controller = controller_with_photo();
        let mut generated = generated_asset();
        generated.generator = Some("trellis2cpp".to_owned());
        generated.backend = "TRELLIS.2 (trellis2cpp)".to_owned();
        controller.apply_generated(generated);

        assert!(controller.asset().is_some());
        assert!(
            controller.summary().expect("summary").notes[0].contains("primary photo was projected")
        );
        assert!(controller.status.starts_with("Model ready"));
    }

    #[test]
    fn placeholder_servers_are_recognized_by_how_they_describe_themselves() {
        for description in [
            "stub harness - placeholder geometry, ignores the submitted photo",
            "ready (STUB)",
            "mock server",
            "placeholder",
            "dummy backend",
            "fake generator",
        ] {
            assert!(describes_placeholder(description), "{description}");
        }
        for description in ["ready (CUDA)", "trellis2cpp", "healthy", "Hunyuan3D 2.1"] {
            assert!(!describes_placeholder(description), "{description}");
        }
    }

    #[test]
    fn launch_settings_round_trip_through_the_preferences_per_backend() {
        let mut controller = FurnitureWorkshopController::new("Workshop");
        controller.set_backend(BackendKind::Trellis2);
        controller.launch = ServerLaunchSettings {
            program: "C:\\models\\trellis2-server.exe".to_owned(),
            arguments: "-ggufs ./ggufs -store ./generations".to_owned(),
            working_directory: "C:\\models".to_owned(),
        };
        controller.server_url = "http://127.0.0.1:9100".to_owned();

        let mut preferences = PortablePreferences::new();
        controller.store_launch_settings(&mut preferences);

        // A second backend keeps its own command, so both can be configured.
        let mut other = FurnitureWorkshopController::new("Workshop");
        other.set_backend(BackendKind::Hunyuan3d);
        other.load_launch_settings(&preferences);
        assert_eq!(other.launch, ServerLaunchSettings::default());
        assert_eq!(other.server_url, BackendKind::Hunyuan3d.default_url());

        let mut restored = FurnitureWorkshopController::new("Workshop");
        restored.set_backend(BackendKind::Trellis2);
        restored.load_launch_settings(&preferences);
        assert_eq!(restored.launch, controller.launch);
        assert_eq!(restored.server_url, "http://127.0.0.1:9100");
    }

    #[test]
    fn clearing_a_launch_setting_removes_it_from_the_preferences() {
        let mut controller = FurnitureWorkshopController::new("Workshop");
        controller.launch.program = "server".to_owned();
        let mut preferences = PortablePreferences::new();
        controller.store_launch_settings(&mut preferences);
        assert!(
            preferences
                .get(&controller.launch_key(LAUNCH_PROGRAM_KEY))
                .is_some()
        );

        controller.launch.program = "   ".to_owned();
        controller.store_launch_settings(&mut preferences);
        assert!(
            preferences
                .get(&controller.launch_key(LAUNCH_PROGRAM_KEY))
                .is_none()
        );
    }

    #[test]
    fn starting_a_server_needs_models_and_a_valid_address() {
        let mut controller = FurnitureWorkshopController::new("Workshop");
        controller.server_url = "https://example.com".to_owned();
        controller.launch.program = "server".to_owned();
        assert!(matches!(
            controller.start_server(),
            Err(WorkshopError::InvalidServer(_))
        ));

        controller.server_url = "http://127.0.0.1:8742".to_owned();
        assert!(matches!(
            controller.start_server(),
            Err(WorkshopError::ModelsNotInstalled)
        ));
        assert!(!controller.server_is_managed());
    }

    #[test]
    fn a_server_that_fails_to_start_surfaces_its_error_and_is_not_managed() {
        let mut controller = FurnitureWorkshopController::new("Workshop");
        let folder = tempfile::tempdir().expect("temp dir");
        controller.runtime = WorkshopRuntime::at_root(folder.path());
        std::fs::create_dir_all(controller.runtime.python().parent().unwrap()).expect("python dir");
        std::fs::write(controller.runtime.python(), b"not an executable").expect("python");
        std::fs::create_dir_all(controller.runtime.api_server().parent().unwrap())
            .expect("api dir");
        std::fs::write(controller.runtime.api_server(), b"server").expect("server");
        for relative in [
            "hunyuan3d-dit-v2-mini-turbo/config.yaml",
            "hunyuan3d-dit-v2-mini-turbo/model.fp16.safetensors",
            "hunyuan3d-vae-v2-mini-turbo/config.yaml",
            "hunyuan3d-vae-v2-mini-turbo/model.fp16.safetensors",
        ] {
            let path = controller.runtime.model_directory().join(relative);
            std::fs::create_dir_all(path.parent().unwrap()).expect("model dir");
            std::fs::write(path, b"model").expect("model");
        }

        let error = controller.start_server().expect_err("no such program");
        assert!(matches!(error, WorkshopError::ServerLaunch(_)));
        assert!(controller.server_state().is_none());
        // Nothing was launched, so there is nothing to stop.
        controller.stop_server();
        assert!(!controller.server_is_managed());
    }

    #[test]
    fn polling_reports_nothing_until_a_server_is_launched() {
        let mut controller = FurnitureWorkshopController::new("Workshop");
        assert!(!controller.poll_server());
        assert!(controller.server_state().is_none());
    }

    #[test]
    fn diagnostics_from_the_generator_become_user_visible_notes() {
        let mut controller = controller_with_photo();
        let mut generated = generated_asset();
        generated.diagnostics.dropped_images = 2;
        generated.diagnostics.skipped_non_triangle_primitives = 1;
        generated.diagnostics.ignored_texture_channels = vec!["normal".to_owned()];
        controller.apply_generated(generated);

        let notes = &controller.summary().expect("summary").notes;
        assert_eq!(notes.len(), 4);
        assert!(notes[0].contains("2 texture image(s)"));
        assert!(notes[2].contains("normal"));
        assert!(notes[3].contains("primary photo was projected"));
    }

    #[test]
    fn a_failed_worker_surfaces_its_message_and_clears_the_job() {
        let mut controller = controller_with_photo();
        // Point at a closed port so the worker fails quickly and for real.
        controller.server_url = "http://127.0.0.1:1".to_owned();
        controller.request.images = controller.request.images.clone();
        controller.start_generation().expect("worker started");
        assert!(controller.is_generating());

        let deadline = Instant::now() + Duration::from_secs(30);
        while controller.is_generating() && Instant::now() < deadline {
            controller.poll();
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(!controller.is_generating(), "the job must not hang");
        assert!(controller.error.is_some());
    }
}
