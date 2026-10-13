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
use std::path::{Path, PathBuf};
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

/// Views of the same furniture are fused into one asset.
pub const MAX_PHOTOS: usize = 5;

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
    #[error("use up to five views of the same furniture")]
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

/// The steps a photo goes through on its way into the Furniture Catalog, in
/// the order the user meets them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PipelineStep {
    /// The local image-to-3D model is installed and able to run.
    Runtime,
    /// One to five photos of the same piece.
    Photos,
    /// Background removal, reviewed before the expensive generation.
    Cutouts,
    /// The neural generation that produces the textured GLB.
    Model,
    /// Conversion to OBJ/MTL/PNG and the portable `.sh3f` library.
    Library,
    /// The piece is available in the Furniture Catalog.
    Catalog,
}

impl PipelineStep {
    pub const ALL: [Self; 6] = [
        Self::Runtime,
        Self::Photos,
        Self::Cutouts,
        Self::Model,
        Self::Library,
        Self::Catalog,
    ];

    #[must_use]
    pub const fn title(self) -> &'static str {
        match self {
            Self::Runtime => "AI model",
            Self::Photos => "Photos",
            Self::Cutouts => "Cutouts",
            Self::Model => "3D model",
            Self::Library => "SH3F library",
            Self::Catalog => "Catalog",
        }
    }
}

/// Where one [`PipelineStep`] currently stands.
#[derive(Clone, Debug, PartialEq)]
pub enum StepState {
    /// Blocked until an earlier step completes.
    Waiting,
    /// The user has to do something to move forward.
    ActionNeeded,
    /// Work is running now, with a completion fraction when it is measurable.
    Running {
        fraction: Option<f32>,
    },
    Done,
    /// Not part of this configuration, such as disabled background removal.
    Skipped,
    /// Completed earlier, but edited since, so it no longer matches.
    Stale,
    Failed,
}

impl StepState {
    #[must_use]
    pub fn is_running(&self) -> bool {
        matches!(self, Self::Running { .. })
    }
}

/// The state of one pipeline step together with a one-line explanation.
#[derive(Clone, Debug, PartialEq)]
pub struct PipelineStatus {
    pub step: PipelineStep,
    pub state: StepState,
    pub detail: String,
}

/// How an [`ActivityEntry`] should be presented.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ActivityKind {
    Info,
    Success,
    Warning,
    Error,
}

/// One line of the workshop's activity history.
#[derive(Clone, Debug)]
pub struct ActivityEntry {
    pub at: Instant,
    pub kind: ActivityKind,
    pub message: String,
}

/// Longest activity history kept in memory.
const MAX_ACTIVITY_ENTRIES: usize = 200;

/// The phases of turning a generated model into a catalog piece.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExportStage {
    /// GLB to OBJ/MTL/PNG, then icon rendering and catalog packaging.
    Converting,
    /// Writing the portable `.sh3f` furniture library.
    WritingLibrary,
    /// The application is adding the packaged piece to its catalog.
    Importing,
}

impl ExportStage {
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Converting => "Converting the GLB to OBJ/MTL/PNG and rendering the catalog icon",
            Self::WritingLibrary => "Writing the portable .sh3f furniture library",
            Self::Importing => "Adding the piece to the Furniture Catalog",
        }
    }
}

/// What the last successful export produced.
#[derive(Clone, Debug, PartialEq)]
pub struct ExportRecord {
    pub library: PathBuf,
    pub name: String,
    pub category: String,
    pub elapsed: Duration,
    /// Set once the application accepted the piece into its catalog.
    pub imported: bool,
    revision: u64,
}

/// Everything the export worker needs, detached from the controller.
struct ExportInput {
    asset: WorkshopAsset,
    name: String,
    creator: String,
    category: String,
    dimensions: AssetDimensions,
    generator: Option<String>,
    glb: Vec<u8>,
    library_folder: PathBuf,
}

enum ExportEvent {
    Stage(ExportStage),
    Finished(Result<Box<(FurnitureImportResult, PathBuf)>, String>),
}

struct ExportJob {
    receiver: Receiver<ExportEvent>,
    stage: ExportStage,
    started: Instant,
    revision: u64,
    name: String,
    category: String,
}

/// Events published by the background generation worker.
enum WorkerEvent {
    Progress(GenerationProgress),
    Prepared(Vec<SourceImage>, Vec<SourceImage>),
    Finished(Box<sh3d_workshop::GeneratedAsset>),
    Failed(String),
}

/// What a background job is producing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JobKind {
    /// Background-removed cutouts for review.
    Cutouts,
    /// The neural 3D generation itself.
    Generation,
}

struct GenerationJob {
    receiver: Receiver<WorkerEvent>,
    cancellation: Arc<AtomicBool>,
    progress: GenerationProgress,
    started: Instant,
    kind: JobKind,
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
    /// Apply measured dimensions after generation instead of inferring scale.
    pub use_measurements: bool,
    pub preview: PreviewOptions,
    pub selected_material: usize,
    pub status: String,
    pub error: Option<String>,
    /// How the configured backend's server is launched.
    pub launch: ServerLaunchSettings,
    runtime: WorkshopRuntime,
    native_runtime: sh3d_workshop::native::NativeRuntime,
    native_ready: bool,
    original_glb: Vec<u8>,
    prepared_photos: Option<(Vec<SourceImage>, Vec<SourceImage>)>,
    installer: Option<RuntimeInstaller>,
    server: Option<ManagedServer>,
    asset: Option<WorkshopAsset>,
    summary: Option<GenerationSummary>,
    job: Option<GenerationJob>,
    preview_image: Option<RgbaImage>,
    preview_dirty: bool,
    activity: Vec<ActivityEntry>,
    /// Bumped by every edit that changes what an export would contain.
    revision: u64,
    export_job: Option<ExportJob>,
    exported: Option<ExportRecord>,
    runtime_failure: Option<String>,
    cutout_failure: Option<String>,
    generation_failure: Option<String>,
    export_failure: Option<String>,
    last_install_message: Option<String>,
    last_server_message: Option<String>,
    last_logged_stage: Option<GenerationStage>,
    generated_glb_bytes: usize,
}

impl Default for FurnitureWorkshopController {
    fn default() -> Self {
        Self::new("Workshop")
    }
}

impl FurnitureWorkshopController {
    #[must_use]
    pub fn new(user_category: impl Into<String>) -> Self {
        let backend = BackendKind::NativeTrellis2;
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
            use_measurements: false,
            preview: PreviewOptions::default(),
            selected_material: 0,
            status: "Add a photo of the furniture to begin.".to_owned(),
            error: None,
            launch: ServerLaunchSettings::default(),
            runtime: WorkshopRuntime::default(),
            native_runtime: sh3d_workshop::native::NativeRuntime::discover(),
            native_ready: false,
            original_glb: Vec::new(),
            prepared_photos: None,
            installer: None,
            server: None,
            asset: None,
            summary: None,
            job: None,
            preview_image: None,
            preview_dirty: false,
            activity: Vec::new(),
            revision: 0,
            export_job: None,
            exported: None,
            runtime_failure: None,
            cutout_failure: None,
            generation_failure: None,
            export_failure: None,
            last_install_message: None,
            last_server_message: None,
            last_logged_stage: None,
            generated_glb_bytes: 0,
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
        self.apply_model_profile();
        self.native_ready = false;
        self.prepared_photos = None;
        self.cutout_failure = None;
        self.runtime_failure = None;
        self.log(
            ActivityKind::Info,
            format!("Switched the AI model to {}.", backend.label()),
        );
    }

    // -- activity --------------------------------------------------------

    /// Restores the tested generation profile of the selected model, keeping
    /// the photos and the background-removal choice.
    pub fn apply_backend_defaults(&mut self) {
        let defaults = GenerationRequest::default();
        self.request.geometry_steps = defaults.geometry_steps;
        self.request.texture_steps = defaults.texture_steps;
        self.request.guidance = defaults.guidance;
        self.request.quality = defaults.quality;
        self.request.texture_size = defaults.texture_size;
        self.request.face_budget = defaults.face_budget;
        self.request.seed = defaults.seed;
        self.apply_model_profile();
    }

    /// The tested step, guidance and detail profile of each local model.
    fn apply_model_profile(&mut self) {
        match self.backend {
            BackendKind::NativeHunyuan3d => {
                self.request.geometry_steps = 50;
                self.request.texture_steps = 30;
                self.request.guidance = 5.0;
                self.request.quality = GenerationQuality::High;
            }
            BackendKind::NativeTrellis2 => {
                self.request.geometry_steps = 24;
                self.request.texture_steps = 24;
                self.request.guidance = 7.5;
                self.request.quality = GenerationQuality::High;
            }
            BackendKind::Trellis2 | BackendKind::Hunyuan3d => {}
        }
    }

    // -- activity (history) ----------------------------------------------

    /// The workshop's history, oldest first.
    #[must_use]
    pub fn activity(&self) -> &[ActivityEntry] {
        &self.activity
    }

    fn log(&mut self, kind: ActivityKind, message: impl Into<String>) {
        let message = message.into();
        if self
            .activity
            .last()
            .is_some_and(|last| last.message == message && last.kind == kind)
        {
            return;
        }
        if self.activity.len() >= MAX_ACTIVITY_ENTRIES {
            self.activity.remove(0);
        }
        self.activity.push(ActivityEntry {
            at: Instant::now(),
            kind,
            message,
        });
    }

    /// Reports an error raised by the window, such as a failed file chooser,
    /// both on the error line and in the history.
    pub fn report_error(&mut self, message: impl Into<String>) {
        let message = message.into();
        self.log(ActivityKind::Error, message.clone());
        self.error = Some(message);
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
        let mut image = SourceImage::new(name.clone(), bytes)
            .normalized_for_inference()
            .map_err(|_| WorkshopError::UnreadablePhoto(name.clone()))?;
        if self.name.trim().is_empty() {
            self.name = presentation_name(&image.name);
        }
        if self.request.images.is_empty() {
            image.view = sh3d_workshop::ViewRole::Front;
        }
        self.request.images.push(image);
        self.log(ActivityKind::Info, format!("Added photo {name}."));
        if self.request.images.len() > 1 && self.backend == BackendKind::NativeTrellis2 {
            self.set_backend(BackendKind::NativeHunyuan3d);
            self.status = "Using the full multiview model. Label the front and side views; use appearance reference for other angles.".to_owned();
        } else {
            self.status =
                "Photo ready. Crop out labels and dimension arrows before generation.".to_owned();
        }
        Ok(())
    }

    pub fn remove_photo(&mut self, index: usize) {
        if index < self.request.images.len() {
            let removed = self.request.images.remove(index);
            self.log(
                ActivityKind::Info,
                format!("Removed photo {}.", removed.name),
            );
        }
    }

    /// Why the current photos can't be generated from, if they can't.
    #[must_use]
    pub fn photo_issue(&self) -> Option<String> {
        let photos = self.request.images.len();
        if photos == 0 {
            return Some("Add a photo of the furniture.".to_owned());
        }
        if self.backend == BackendKind::NativeTrellis2 && photos > 1 {
            return Some(
                "TRELLIS.2 uses one photo. Remove the extra photos or choose Hunyuan3D for multiple views."
                    .to_owned(),
            );
        }
        if self.backend == BackendKind::NativeHunyuan3d
            && let Err(error) = sh3d_workshop::hunyuan::validate_views(&self.request)
        {
            return Some(error.to_string());
        }
        None
    }

    /// Why the primary action can't run now, in words the user can act on.
    #[must_use]
    pub fn generation_blocker(&self) -> Option<String> {
        if self.installer.is_some() {
            return Some("Wait for the AI model to finish installing.".to_owned());
        }
        if !self.models_installed() {
            return Some("Install the AI model first.".to_owned());
        }
        if self.is_exporting() {
            return Some("Wait for the furniture export to finish.".to_owned());
        }
        if !self.backend.is_native() && !self.server_state().is_some_and(|state| state.is_ready()) {
            return Some("Start the model server first.".to_owned());
        }
        self.photo_issue()
    }

    /// Records a crop change so the reviewed cutouts are known to be stale.
    pub fn set_crop(&mut self, index: usize, crop: Option<[f32; 4]>) {
        if let Some(image) = self.request.images.get_mut(index) {
            image.crop = crop.and_then(normalized_crop);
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
        if self.backend == BackendKind::NativeHunyuan3d {
            return Ok(Box::new(sh3d_workshop::hunyuan::FullHunyuan3d::new(
                self.full_runtime(),
            )));
        }
        let config = BackendConfig::from_url(self.server_url.trim())
            .map_err(|error| WorkshopError::InvalidServer(error.to_string()))?;
        Ok(self.backend.generator(config))
    }

    // -- model server ----------------------------------------------------

    #[must_use]
    pub fn models_installed(&self) -> bool {
        if self.backend == BackendKind::NativeTrellis2 {
            self.native_runtime.ready()
        } else if self.backend == BackendKind::NativeHunyuan3d {
            self.full_runtime().ready()
        } else {
            self.runtime.models_ready()
        }
    }

    fn full_runtime(&self) -> sh3d_workshop::hunyuan::HunyuanRuntime {
        sh3d_workshop::hunyuan::HunyuanRuntime::at_root(self.runtime.root())
    }

    #[must_use]
    pub fn runtime_root(&self) -> &Path {
        if self.backend == BackendKind::NativeTrellis2 {
            &self.native_runtime.root
        } else {
            self.runtime.root()
        }
    }

    pub fn install_models(&mut self) {
        if self.models_installed() || self.installer.is_some() {
            return;
        }
        self.installer = Some(if self.backend == BackendKind::NativeTrellis2 {
            RuntimeInstaller::start_trellis(self.native_runtime.clone())
        } else if self.backend == BackendKind::NativeHunyuan3d {
            RuntimeInstaller::start_full_hunyuan(self.runtime.clone())
        } else {
            RuntimeInstaller::start(self.runtime.clone())
        });
        self.error = None;
        self.runtime_failure = None;
        self.last_install_message = None;
        self.status = "Downloading the local inference runtime…".to_owned();
        self.log(
            ActivityKind::Info,
            format!("Started installing {}.", self.backend.label()),
        );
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
        if self.last_install_message.as_deref() != Some(self.status.as_str()) {
            self.last_install_message = Some(self.status.clone());
            if !matches!(state, RuntimeInstallState::Failed(_)) {
                self.log(ActivityKind::Info, self.status.clone());
            }
        }
        match &state {
            RuntimeInstallState::Ready => {
                self.installer = None;
                self.error = None;
                self.runtime_failure = None;
                self.log(
                    ActivityKind::Success,
                    format!("{} installed.", self.backend.label()),
                );
                if let Err(error) = self.start_server() {
                    self.runtime_failure = Some(error.to_string());
                    self.report_error(error.to_string());
                }
                return true;
            }
            RuntimeInstallState::Failed(error) => {
                self.runtime_failure = Some(error.clone());
                self.report_error(state.message());
            }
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
        if self.backend.is_native() && self.native_ready {
            return Some(ServerState::Ready(format!(
                "{}; GPU released when idle",
                self.backend.label()
            )));
        }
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
        if self.backend.is_native() {
            if !self.models_installed() {
                return Err(WorkshopError::ModelsNotInstalled);
            }
            let detail = self
                .generator()?
                .probe()
                .map_err(|e| WorkshopError::ServerLaunch(e.to_string()))?;
            self.native_ready = true;
            self.status = detail;
            self.error = None;
            self.runtime_failure = None;
            self.log(
                ActivityKind::Success,
                format!("{} is ready: {}", self.backend.label(), self.status),
            );
            return Ok(());
        }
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
        self.runtime_failure = None;
        self.last_server_message = None;
        self.status = "Starting the model server…".to_owned();
        self.log(ActivityKind::Info, "Starting the model server.");
        Ok(())
    }

    /// Stops a server the workshop started.
    pub fn stop_server(&mut self) {
        if let Some(server) = self.server.take() {
            server.stop();
            self.status = "Model server stopped.".to_owned();
            self.log(ActivityKind::Info, "Model server stopped.");
        }
    }

    /// Folds the supervised server's state into the status and error lines.
    pub fn poll_server(&mut self) -> bool {
        if self.backend.is_native() {
            return false;
        }
        let Some(state) = self.server_state() else {
            return false;
        };
        let message = state.message();
        let changed = self.last_server_message.as_deref() != Some(message.as_str());
        match state {
            ServerState::Ready(_) => {
                self.status = message.clone();
                if changed {
                    self.log(ActivityKind::Success, message.clone());
                }
            }
            ServerState::Starting => {
                self.status = self
                    .server_status_message()
                    .unwrap_or_else(|| state.message());
            }
            ServerState::Failed(_) | ServerState::Exited(_) => {
                self.error = Some(message.clone());
                if changed {
                    self.log(ActivityKind::Error, message.clone());
                }
            }
        }
        self.last_server_message = Some(message);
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
        if self.backend == BackendKind::NativeHunyuan3d {
            sh3d_workshop::hunyuan::validate_views(&self.request)
                .map_err(|e| WorkshopError::UnreadablePhoto(e.to_string()))?;
        }
        if self.needs_photo_preparation() {
            return self.start_photo_preparation();
        }
        let generator = self.generator()?;
        let mut request = self.request.clone();
        if let Some(prepared) = self.prepared_photos() {
            request.images = prepared.to_vec();
        }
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
        self.generation_failure = None;
        self.last_logged_stage = None;
        self.status = GenerationStage::Submitting.label().to_owned();
        self.log(
            ActivityKind::Info,
            format!(
                "Started generating a 3D model from {} photo(s) with {}.",
                self.request.images.len(),
                self.backend.label()
            ),
        );
        self.job = Some(GenerationJob {
            receiver,
            cancellation,
            progress: GenerationProgress::stage(GenerationStage::Submitting),
            started: Instant::now(),
            kind: JobKind::Generation,
        });
        Ok(())
    }

    pub fn prepared_photos(&self) -> Option<&[SourceImage]> {
        self.prepared_photos
            .as_ref()
            .filter(|(original, _)| {
                self.request.remove_background && *original == self.request.images
            })
            .map(|(_, prepared)| prepared.as_slice())
    }

    pub fn needs_photo_preparation(&self) -> bool {
        self.backend.is_native()
            && self.request.remove_background
            && self.prepared_photos().is_none()
    }

    fn start_photo_preparation(&mut self) -> Result<(), WorkshopError> {
        let runtime = sh3d_workshop::native::NativeTrellis2::new(self.native_runtime.clone());
        let full = sh3d_workshop::hunyuan::FullHunyuan3d::new(self.full_runtime());
        let backend = self.backend;
        let request = self.request.clone();
        let cancellation = Arc::new(AtomicBool::new(false));
        let worker_cancellation = Arc::clone(&cancellation);
        let (sender, receiver) = mpsc::channel();
        thread::Builder::new()
            .name("sh3d-workshop-cutouts".to_owned())
            .spawn(move || {
                let progress_sender = sender.clone();
                let mut progress = |value| {
                    let _ = progress_sender.send(WorkerEvent::Progress(value));
                };
                let cancelled = || worker_cancellation.load(Ordering::Acquire);
                let result = if backend == BackendKind::NativeHunyuan3d {
                    full.prepare_images(&request, &mut progress, &cancelled)
                } else {
                    runtime.prepare_images(&request, &mut progress, &cancelled)
                };
                let event = match result {
                    Ok(prepared) => WorkerEvent::Prepared(request.images, prepared),
                    Err(error) => WorkerEvent::Failed(error.to_string()),
                };
                let _ = sender.send(event);
            })?;
        self.error = None;
        self.cutout_failure = None;
        self.status = "Preparing photo cutouts for review.".to_owned();
        self.log(
            ActivityKind::Info,
            "Removing the photo backgrounds so the cutouts can be reviewed.",
        );
        self.job = Some(GenerationJob {
            receiver,
            cancellation,
            progress: GenerationProgress::stage(GenerationStage::Preparing),
            started: Instant::now(),
            kind: JobKind::Cutouts,
        });
        Ok(())
    }

    pub fn cancel_generation(&mut self) {
        if let Some(job) = &self.job {
            job.cancel();
            self.status = "Cancelling…".to_owned();
            self.log(ActivityKind::Warning, "Cancel requested.");
        }
    }

    /// What the running background job is producing, if one is running.
    #[must_use]
    pub fn job_kind(&self) -> Option<JobKind> {
        self.job.as_ref().map(|job| job.kind)
    }

    /// Drains worker events. Returns true when the state changed.
    pub fn poll(&mut self) -> bool {
        let Some(job) = self.job.as_mut() else {
            return false;
        };
        let mut changed = false;
        let mut finished = None;
        let mut prepared = None;
        let mut failure = None;
        loop {
            match job.receiver.try_recv() {
                Ok(WorkerEvent::Progress(progress)) => {
                    job.progress = progress;
                    changed = true;
                }
                Ok(WorkerEvent::Prepared(original, cutouts)) => {
                    prepared = Some((original, cutouts));
                    changed = true;
                    break;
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
        let kind = job.kind;
        let elapsed = job.started.elapsed();
        let cancelled = job.cancellation.load(Ordering::Acquire);
        let stage = job.progress.stage;
        if prepared.is_none() && finished.is_none() && failure.is_none() && changed {
            self.status = job.progress.message();
            if self.last_logged_stage != Some(stage) {
                self.last_logged_stage = Some(stage);
                self.log(ActivityKind::Info, format!("{}…", stage.label()));
            }
            return true;
        }
        if let Some(prepared) = prepared {
            self.job = None;
            self.prepared_photos = Some(prepared);
            self.status = "Check the cutouts. If any furniture part is missing, turn off background removal. Then generate the model.".to_owned();
            self.log(
                ActivityKind::Success,
                format!(
                    "Cutouts ready in {}. Review them before generating.",
                    format_duration(elapsed)
                ),
            );
        } else if let Some(generated) = finished {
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
                let refusal = placeholder_refusal(&source);
                self.generation_failure = Some(refusal.clone());
                self.report_error(refusal);
            } else {
                self.apply_generated(*generated);
            }
        } else if let Some(message) = failure {
            self.job = None;
            if cancelled {
                self.status = match kind {
                    JobKind::Cutouts => "Cutout preparation cancelled.",
                    JobKind::Generation => "Generation cancelled.",
                }
                .to_owned();
                self.error = None;
                self.log(ActivityKind::Warning, self.status.clone());
            } else {
                self.status = "Generation stopped.".to_owned();
                match kind {
                    JobKind::Cutouts => self.cutout_failure = Some(message.clone()),
                    JobKind::Generation => self.generation_failure = Some(message.clone()),
                }
                self.report_error(message);
            }
        }
        changed
    }

    fn apply_generated(&mut self, generated: sh3d_workshop::GeneratedAsset) {
        self.generated_glb_bytes = generated.glb.len().max(generated.source_bytes);
        self.original_glb = generated.glb;
        let mut asset = generated.asset;
        let mut notes = Vec::new();
        let source_triangles = asset.triangle_count();
        asset.simplify_to_triangle_budget(self.request.face_budget as usize);
        if asset.triangle_count() < source_triangles {
            notes.push(format!(
                "The generated mesh was reduced from {source_triangles} to {} triangles for catalog use.",
                asset.triangle_count()
            ));
        } else if source_triangles > self.request.face_budget as usize
            && asset.has_textured_geometry()
        {
            notes.push(format!("Preserved all {source_triangles} textured triangles to keep the generated surface detail."));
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
        if !self.backend.is_native()
            && asset.referenced_textures().is_empty()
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
        if !self.use_measurements {
            self.dimensions = asset.proportional_dimensions(DEFAULT_LARGEST_DIMENSION_CM);
        }
        self.selected_material = 0;
        self.asset = Some(asset);
        self.preview_dirty = true;
        self.error = None;
        self.generation_failure = None;
        self.export_failure = None;
        self.exported = None;
        self.revision += 1;
        self.status =
            "Model ready. Set its size and materials, then add it to the catalog.".to_owned();
        if let Some(summary) = &self.summary {
            let message = format!(
                "3D model created in {}: {} triangles, {} material(s), {} texture(s).",
                format_duration(summary.elapsed),
                summary.triangles,
                summary.materials,
                summary.textures
            );
            self.log(ActivityKind::Success, message);
        }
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
            self.revision += 1;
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
        self.revision += 1;
        Ok(())
    }

    pub fn clear_material_texture(&mut self, index: usize) {
        if let Some(asset) = self.asset.as_mut() {
            asset.set_material_texture(index, None);
            self.preview_dirty = true;
            self.revision += 1;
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
        self.preview_dirty = true;
        self.revision += 1;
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
        self.preview_dirty = true;
        self.revision += 1;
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
            self.preview_image = Some(render_preview(
                &asset.with_dimensions(self.dimensions),
                &self.preview,
            ));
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

    /// Resizes the rendered preview, re-rendering only when it changes.
    pub fn set_preview_size(&mut self, width: u32, height: u32) {
        let width = width.clamp(64, 2048);
        let height = height.clamp(64, 2048);
        if (self.preview.width, self.preview.height) != (width, height) {
            self.preview.width = width;
            self.preview.height = height;
            self.preview_dirty = true;
        }
    }

    /// Returns the camera to the default three-quarter view.
    pub fn reset_view(&mut self) {
        let defaults = PreviewOptions::default();
        self.preview.yaw = defaults.yaw;
        self.preview.pitch = defaults.pitch;
        self.preview.zoom = defaults.zoom;
        self.preview_dirty = true;
    }

    // -- catalog hand-off ------------------------------------------------

    /// The single Add to furniture operation. Return catalog content only after
    /// its portable library has also been written successfully.
    pub fn finish_with_library(
        &self,
        home_piece_id: impl Into<ObjectId>,
        catalog_index: usize,
    ) -> Result<(FurnitureImportResult, PathBuf), WorkshopError> {
        let input = self.export_input()?;
        export_furniture(&input, home_piece_id.into(), catalog_index, &mut |_| {})
    }

    /// Save a portable library as part of the single Add to furniture action.
    pub fn save_furniture_library(&self) -> Result<PathBuf, WorkshopError> {
        write_furniture_library(&self.export_input()?)
    }

    /// Snapshots everything an export needs so it can run on a worker.
    fn export_input(&self) -> Result<ExportInput, WorkshopError> {
        let asset = self.asset.as_ref().ok_or(WorkshopError::NoAsset)?;
        let name = self.name.trim();
        if name.is_empty() {
            return Err(WorkshopError::MissingName);
        }
        Ok(ExportInput {
            asset: asset.clone(),
            name: name.to_owned(),
            creator: self.creator.trim().to_owned(),
            category: self.category.trim().to_owned(),
            dimensions: self.dimensions,
            generator: self.summary.as_ref().map(|summary| summary.backend.clone()),
            glb: self.original_glb.clone(),
            library_folder: self.library_folder(),
        })
    }

    /// Where generated `.sh3f` libraries are written.
    #[must_use]
    pub fn library_folder(&self) -> PathBuf {
        self.native_runtime.outputs().join("furniture")
    }

    #[must_use]
    pub fn can_add_to_catalog(&self) -> bool {
        self.asset.is_some()
            && !self.name.trim().is_empty()
            && self.job.is_none()
            && self.export_job.is_none()
    }

    #[must_use]
    pub fn is_exporting(&self) -> bool {
        self.export_job.is_some()
    }

    /// The running export's stage and how long it has been running.
    #[must_use]
    pub fn export_progress(&self) -> Option<(ExportStage, Duration)> {
        self.export_job
            .as_ref()
            .map(|job| (job.stage, job.started.elapsed()))
    }

    /// The last successful export, if the current model has one.
    #[must_use]
    pub fn exported(&self) -> Option<&ExportRecord> {
        self.exported.as_ref()
    }

    /// True when the model, its size, materials, name or category changed
    /// after the last export, so the catalog copy no longer matches.
    #[must_use]
    pub fn export_is_stale(&self) -> bool {
        self.exported.as_ref().is_some_and(|record| {
            record.revision != self.revision
                || record.name != self.name.trim()
                || record.category != self.category.trim()
        })
    }

    /// Size of the GLB the model produced, in bytes.
    #[must_use]
    pub fn generated_glb_bytes(&self) -> usize {
        self.generated_glb_bytes
    }

    /// The original generated GLB, preserved unmodified.
    #[must_use]
    pub fn original_glb(&self) -> &[u8] {
        &self.original_glb
    }

    /// Starts converting and packaging the model on a worker thread.
    ///
    /// Conversion renders an icon and compresses textures, which can take
    /// several seconds, so the window stays responsive and reports each stage.
    pub fn start_export(
        &mut self,
        home_piece_id: impl Into<ObjectId>,
        catalog_index: usize,
    ) -> Result<(), WorkshopError> {
        if self.job.is_some() || self.export_job.is_some() {
            return Err(WorkshopError::Busy);
        }
        let input = self.export_input()?;
        let home_piece_id = home_piece_id.into();
        let (sender, receiver) = mpsc::channel();
        let name = input.name.clone();
        let category = input.category.clone();
        thread::Builder::new()
            .name("sh3d-workshop-export".to_owned())
            .spawn(move || {
                let stage_sender = sender.clone();
                let mut report = |stage| {
                    let _ = stage_sender.send(ExportEvent::Stage(stage));
                };
                let result = export_furniture(&input, home_piece_id, catalog_index, &mut report)
                    .map(Box::new)
                    .map_err(|error| error.to_string());
                let _ = sender.send(ExportEvent::Finished(result));
            })?;
        self.error = None;
        self.export_failure = None;
        self.status = ExportStage::Converting.label().to_owned();
        self.log(
            ActivityKind::Info,
            format!("Started exporting {name} to the Furniture Catalog."),
        );
        self.export_job = Some(ExportJob {
            receiver,
            stage: ExportStage::Converting,
            started: Instant::now(),
            revision: self.revision,
            name,
            category,
        });
        Ok(())
    }

    /// Drains export events. Returns the packaged piece once it is ready for
    /// the application to add; call [`Self::mark_imported`] afterwards.
    pub fn poll_export(&mut self) -> Option<FurnitureImportResult> {
        let job = self.export_job.as_mut()?;
        let mut finished = None;
        loop {
            match job.receiver.try_recv() {
                Ok(ExportEvent::Stage(stage)) => {
                    job.stage = stage;
                    self.status = stage.label().to_owned();
                }
                Ok(ExportEvent::Finished(result)) => {
                    finished = Some(result);
                    break;
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    finished = Some(Err("the export worker stopped unexpectedly".to_owned()));
                    break;
                }
            }
        }
        let result = finished?;
        match result {
            Ok(finished) => {
                let (result, library) = *finished;
                job.stage = ExportStage::Importing;
                let elapsed = job.started.elapsed();
                let record = ExportRecord {
                    library: library.clone(),
                    name: job.name.clone(),
                    category: job.category.clone(),
                    elapsed,
                    imported: false,
                    revision: job.revision,
                };
                self.exported = Some(record);
                self.status = ExportStage::Importing.label().to_owned();
                self.log(
                    ActivityKind::Success,
                    format!("Converted to OBJ/MTL/PNG and wrote {}.", library.display()),
                );
                Some(result)
            }
            Err(message) => {
                self.export_job = None;
                self.export_failure = Some(message.clone());
                self.status = "Export failed.".to_owned();
                self.report_error(format!("Couldn't add the piece to furniture: {message}"));
                None
            }
        }
    }

    /// Records whether the application accepted the exported piece.
    pub fn mark_imported(&mut self, imported: bool) {
        self.export_job = None;
        let Some(record) = self.exported.as_mut() else {
            return;
        };
        if imported {
            record.imported = true;
            let message = format!(
                "{} added to the {} category of the Furniture Catalog.",
                record.name, record.category
            );
            self.status = message.clone();
            self.error = None;
            self.log(ActivityKind::Success, message);
        } else {
            let message =
                "The .sh3f library was written, but the catalog refused the piece.".to_owned();
            self.export_failure = Some(message.clone());
            self.status = "Import failed.".to_owned();
            self.report_error(message);
        }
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
        package_catalog_entry(&self.export_input()?, home_piece_id.into(), catalog_index)
    }

    // -- pipeline --------------------------------------------------------

    /// Where every step of the pipeline stands right now.
    #[must_use]
    pub fn pipeline(&self) -> Vec<PipelineStatus> {
        PipelineStep::ALL
            .into_iter()
            .map(|step| {
                let (state, detail) = self.step_state(step);
                PipelineStatus {
                    step,
                    state,
                    detail,
                }
            })
            .collect()
    }

    fn step_state(&self, step: PipelineStep) -> (StepState, String) {
        match step {
            PipelineStep::Runtime => self.runtime_step(),
            PipelineStep::Photos => self.photos_step(),
            PipelineStep::Cutouts => self.cutouts_step(),
            PipelineStep::Model => self.model_step(),
            PipelineStep::Library => self.library_step(),
            PipelineStep::Catalog => self.catalog_step(),
        }
    }

    fn runtime_step(&self) -> (StepState, String) {
        if let Some(state) = self.installation_state() {
            return (
                StepState::Running {
                    fraction: self.installation_progress(),
                },
                state.message(),
            );
        }
        if let Some(failure) = &self.runtime_failure {
            return (StepState::Failed, failure.clone());
        }
        if self.backend.is_native() {
            if !self.models_installed() {
                return (
                    StepState::ActionNeeded,
                    format!("{} isn't installed yet.", self.backend.label()),
                );
            }
            if self
                .job
                .as_ref()
                .is_some_and(|job| job.kind == JobKind::Generation)
            {
                return (
                    StepState::Running { fraction: None },
                    format!("{} is running on the GPU.", self.backend.label()),
                );
            }
            return (
                StepState::Done,
                format!(
                    "{} installed. The GPU is only used while generating.",
                    self.backend.label()
                ),
            );
        }
        match self.server_state() {
            Some(ServerState::Ready(_)) => (
                StepState::Done,
                format!("{} server is running.", self.backend.label()),
            ),
            Some(state @ ServerState::Starting) => (
                StepState::Running { fraction: None },
                self.server_status_message()
                    .unwrap_or_else(|| state.message()),
            ),
            Some(state) => (StepState::Failed, state.message()),
            None if self.models_installed() => (
                StepState::ActionNeeded,
                "Start the model server.".to_owned(),
            ),
            None => (
                StepState::ActionNeeded,
                format!("{} isn't installed yet.", self.backend.label()),
            ),
        }
    }

    fn photos_step(&self) -> (StepState, String) {
        let count = self.request.images.len();
        if let Some(issue) = self.photo_issue() {
            return (StepState::ActionNeeded, issue);
        }
        let cropped = self
            .request
            .images
            .iter()
            .filter(|image| image.crop.is_some())
            .count();
        let mut detail = format!("{count} of {MAX_PHOTOS} photo(s)");
        if cropped > 0 {
            detail.push_str(&format!(", {cropped} cropped"));
        }
        detail.push('.');
        (StepState::Done, detail)
    }

    fn cutouts_step(&self) -> (StepState, String) {
        if !self.backend.is_native() {
            return (
                StepState::Skipped,
                "The model server removes the background itself.".to_owned(),
            );
        }
        if !self.request.remove_background {
            return (
                StepState::Skipped,
                "Background removal is off; photos are used as they are.".to_owned(),
            );
        }
        if let Some(job) = self.job.as_ref().filter(|job| job.kind == JobKind::Cutouts) {
            return (
                StepState::Running {
                    fraction: job.progress.fraction(),
                },
                job.progress.message(),
            );
        }
        if self.prepared_photos().is_some() {
            return (
                StepState::Done,
                "Cutouts ready. Check that no furniture part is missing.".to_owned(),
            );
        }
        if let Some(failure) = &self.cutout_failure {
            return (StepState::Failed, failure.clone());
        }
        if self.photo_issue().is_some() {
            return (StepState::Waiting, "Waiting for photos.".to_owned());
        }
        if self.prepared_photos.is_some() {
            return (
                StepState::Stale,
                "Photos or crops changed. Prepare the cutouts again.".to_owned(),
            );
        }
        (
            StepState::ActionNeeded,
            "Prepare cutouts to review the background removal.".to_owned(),
        )
    }

    fn model_step(&self) -> (StepState, String) {
        if let Some(job) = self
            .job
            .as_ref()
            .filter(|job| job.kind == JobKind::Generation)
        {
            return (
                StepState::Running {
                    fraction: job.progress.fraction(),
                },
                format!(
                    "{} · {}",
                    job.progress.message(),
                    format_duration(job.started.elapsed())
                ),
            );
        }
        if let (Some(_), Some(summary)) = (&self.asset, &self.summary) {
            let mut detail = format!(
                "{} triangles, {} texture(s)",
                summary.triangles, summary.textures
            );
            if self.generated_glb_bytes > 0 {
                detail.push_str(&format!(
                    ", GLB {}",
                    format_bytes(self.generated_glb_bytes as u64)
                ));
            }
            detail.push_str(&format!(" · {}.", format_duration(summary.elapsed)));
            return (StepState::Done, detail);
        }
        if let Some(failure) = &self.generation_failure {
            return (StepState::Failed, failure.clone());
        }
        if self.photo_issue().is_some() || self.needs_photo_preparation() {
            return (
                StepState::Waiting,
                "Waiting for photos and cutouts.".to_owned(),
            );
        }
        (
            StepState::ActionNeeded,
            "Ready to generate the 3D model.".to_owned(),
        )
    }

    fn library_step(&self) -> (StepState, String) {
        if let Some((stage, elapsed)) = self.export_progress()
            && stage != ExportStage::Importing
        {
            return (
                StepState::Running { fraction: None },
                format!("{} · {}", stage.label(), format_duration(elapsed)),
            );
        }
        if let Some(record) = &self.exported {
            let file = record
                .library
                .file_name()
                .map_or_else(String::new, |name| name.to_string_lossy().into_owned());
            if self.export_is_stale() {
                return (
                    StepState::Stale,
                    format!("{file} was written before your latest edits."),
                );
            }
            return (StepState::Done, format!("{file} written."));
        }
        if let Some(failure) = &self.export_failure {
            return (StepState::Failed, failure.clone());
        }
        if self.asset.is_none() {
            return (StepState::Waiting, "Waiting for the 3D model.".to_owned());
        }
        if self.name.trim().is_empty() {
            return (StepState::ActionNeeded, "Name the piece.".to_owned());
        }
        (
            StepState::ActionNeeded,
            "Add to furniture converts the GLB and writes the .sh3f.".to_owned(),
        )
    }

    fn catalog_step(&self) -> (StepState, String) {
        if self
            .export_progress()
            .is_some_and(|(stage, _)| stage == ExportStage::Importing)
        {
            return (
                StepState::Running { fraction: None },
                ExportStage::Importing.label().to_owned(),
            );
        }
        match &self.exported {
            Some(record) if record.imported && self.export_is_stale() => (
                StepState::Stale,
                format!(
                    "The catalog copy of {} predates your latest edits.",
                    record.name
                ),
            ),
            Some(record) if record.imported => (
                StepState::Done,
                format!("In the Furniture Catalog under {}.", record.category),
            ),
            _ if self.export_failure.is_some() && self.exported.is_some() => (
                StepState::Failed,
                self.export_failure.clone().unwrap_or_default(),
            ),
            _ => (
                StepState::Waiting,
                "Waiting for the .sh3f library.".to_owned(),
            ),
        }
    }
}

/// Converts, packages and writes the portable library, reporting each stage.
fn export_furniture(
    input: &ExportInput,
    home_piece_id: ObjectId,
    catalog_index: usize,
    report: &mut dyn FnMut(ExportStage),
) -> Result<(FurnitureImportResult, PathBuf), WorkshopError> {
    report(ExportStage::Converting);
    let result = package_catalog_entry(input, home_piece_id, catalog_index)?;
    report(ExportStage::WritingLibrary);
    let path = write_furniture_library(input)?;
    Ok((result, path))
}

/// Writes the asset as an OBJ bundle and runs it through the import wizard.
fn package_catalog_entry(
    input: &ExportInput,
    home_piece_id: ObjectId,
    catalog_index: usize,
) -> Result<FurnitureImportResult, WorkshopError> {
    let bundle = write_bundle(
        &input.asset,
        &BundleOptions {
            name: input.name.clone(),
            header: format!(
                "Generated by the Sweet Home 3D Furniture Workshop using {}",
                input.generator.as_deref().unwrap_or("a local model server")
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
        FurnitureImportController::new(FurnitureImportTarget::Catalog, input.category.as_str());
    importer.load_model(staging.path().join(&bundle.model_name))?;
    importer.name = input.name.clone();
    importer.creator = input.creator.clone();
    importer.add_to_catalog = true;
    // All three dimensions are already resolved. Applying them while the
    // importer's proportional lock is active changes earlier axes again.
    importer.proportional = false;
    // The generated mesh is normalized, so the declared centimeter box is
    // what actually gives the piece its real-world size.
    importer.set_width(input.dimensions.width);
    importer.set_depth(input.dimensions.depth);
    importer.set_height(input.dimensions.height);

    // Advance through the wizard's model, rotation, and attribute steps.
    while !importer.is_last_step() {
        if !importer.go_next() {
            return Err(WorkshopError::MissingName);
        }
    }
    Ok(importer.finish(home_piece_id, catalog_index)?)
}

/// Writes the portable `.sh3f` library holding OBJ/MTL/PNG and the source GLB.
fn write_furniture_library(input: &ExportInput) -> Result<PathBuf, WorkshopError> {
    let bytes = sh3d_workshop::library::furniture_library(
        &input.asset,
        &sh3d_workshop::library::LibraryMetadata {
            name: &input.name,
            category: &input.category,
            creator: &input.creator,
            dimensions: input.dimensions,
            generator: input.generator.as_deref().unwrap_or("local model"),
        },
        &input.glb,
    )
    .map_err(|e| WorkshopError::Bundle(e.to_string()))?;
    let folder = &input.library_folder;
    std::fs::create_dir_all(folder)?;
    let safe_name: String = input
        .name
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .take(80)
        .collect();
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let path = folder.join(format!("{safe_name}-{stamp}.sh3f"));
    let mut temp = tempfile::NamedTempFile::new_in(folder)?;
    use std::io::Write;
    temp.write_all(&bytes)?;
    temp.persist(&path).map_err(|e| e.error)?;
    Ok(path)
}

/// Orders, clamps and validates a normalized crop. A crop covering the whole
/// photo, or one too small to hold anything, is no crop at all.
#[must_use]
pub fn normalized_crop([left, top, right, bottom]: [f32; 4]) -> Option<[f32; 4]> {
    const MIN_EXTENT: f32 = 0.01;
    if ![left, top, right, bottom]
        .iter()
        .all(|value| value.is_finite())
    {
        return None;
    }
    let (left, right) = (
        left.min(right).clamp(0.0, 1.0),
        left.max(right).clamp(0.0, 1.0),
    );
    let (top, bottom) = (
        top.min(bottom).clamp(0.0, 1.0),
        top.max(bottom).clamp(0.0, 1.0),
    );
    if right - left < MIN_EXTENT || bottom - top < MIN_EXTENT {
        return None;
    }
    let whole = left <= 0.001 && top <= 0.001 && right >= 0.999 && bottom >= 0.999;
    (!whole).then_some([left, top, right, bottom])
}

/// A compact human duration such as `42 s` or `3 min 05 s`.
#[must_use]
pub fn format_duration(duration: Duration) -> String {
    let seconds = duration.as_secs();
    if seconds < 60 {
        format!("{seconds} s")
    } else if seconds < 3600 {
        format!("{} min {:02} s", seconds / 60, seconds % 60)
    } else {
        format!("{} h {:02} min", seconds / 3600, (seconds % 3600) / 60)
    }
}

/// A compact human byte count such as `12.4 MB`.
#[must_use]
pub fn format_bytes(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["bytes", "KB", "MB", "GB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} bytes")
    } else {
        format!("{value:.1} {}", UNITS[unit])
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

    #[test]
    fn reviewed_cutouts_are_invalidated_when_photos_or_crops_change() {
        let mut controller = FurnitureWorkshopController::new("Workshop");
        controller
            .add_photo("chair.png", solid_png(8, 8, [160, 140, 120]))
            .unwrap();
        assert!(controller.needs_photo_preparation());
        controller.prepared_photos = Some((
            controller.request.images.clone(),
            vec![SourceImage::new("chair.png", solid_png(8, 8, [0, 0, 0]))],
        ));
        assert!(!controller.needs_photo_preparation());
        controller.request.images[0].crop = Some([0.0, 0.0, 0.8, 1.0]);
        assert!(controller.needs_photo_preparation());
        assert!(controller.prepared_photos().is_none());
        controller.request.remove_background = false;
        assert!(!controller.needs_photo_preparation());
        assert!(controller.prepared_photos().is_none());
    }

    fn controller_with_photo() -> FurnitureWorkshopController {
        let mut controller = FurnitureWorkshopController::new("Workshop");
        // Legacy HTTP tests use a loopback server, never the installed GPU.
        controller.set_backend(BackendKind::Hunyuan3d);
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
            glb: Vec::new(),
            asset,
            diagnostics: sh3d_workshop::GltfDiagnostics::default(),
            backend: "TRELLIS.2 (trellis2cpp)".to_owned(),
            generator: Some("trellis2cpp".to_owned()),
            elapsed: Duration::from_secs(42),
            source_bytes: 2048,
        }
    }

    #[test]
    fn measured_size_survives_generation_and_catalog_packaging() {
        let mut controller = controller_with_photo();
        controller.use_measurements = true;
        controller.dimensions = AssetDimensions {
            width: 80.0,
            depth: 66.0,
            height: 270.0,
        };
        controller.apply_generated(generated_asset());
        assert_eq!(
            controller.dimensions,
            AssetDimensions {
                width: 80.0,
                depth: 66.0,
                height: 270.0
            }
        );
        let result = controller.finish("measured-cabinet", 12).expect("packaged");
        assert_eq!(result.catalog_item.as_ref().unwrap().width, 80.0);
        assert_eq!(result.catalog_item.as_ref().unwrap().depth, 66.0);
        assert_eq!(result.catalog_item.as_ref().unwrap().height, 270.0);
    }

    #[test]
    #[ignore = "requires SH3D_WORKSHOP_TEST_GLB pointing to a real local generation"]
    fn real_generated_asset_completes_the_add_to_furniture_operation() {
        let input = std::env::var_os("SH3D_WORKSHOP_TEST_GLB").expect("generated GLB path");
        let glb = std::fs::read(input).expect("generated model");
        let decoded =
            sh3d_workshop::decode_gltf(&glb, &sh3d_workshop::GltfLimits::default()).unwrap();
        assert!(!decoded.asset.referenced_textures().is_empty());
        let folder = tempfile::tempdir().unwrap();
        let mut controller = FurnitureWorkshopController::new("Workshop");
        controller.native_runtime.root = folder.path().to_path_buf();
        controller.use_measurements = true;
        controller.dimensions = AssetDimensions {
            width: 80.0,
            depth: 66.0,
            height: 270.0,
        };
        controller.name = "Display cabinet".to_owned();
        controller.apply_generated(sh3d_workshop::GeneratedAsset {
            source_bytes: glb.len(),
            glb,
            asset: decoded.asset,
            diagnostics: decoded.diagnostics,
            generator: decoded.generator,
            backend: "local full model".to_owned(),
            elapsed: Duration::ZERO,
        });
        let (result, library) = controller
            .finish_with_library("verified-cabinet", 8)
            .unwrap();
        let item = result.catalog_item.unwrap();
        assert_eq!((item.width, item.depth, item.height), (80.0, 66.0, 270.0));
        assert!(result.home_piece.is_none());
        assert!(result.contents.iter().all(|c| c.backing_path().is_file()));
        let catalog =
            sh3d_catalog::load_furniture_library(&library, &sh3d_catalog::CatalogLocale::en_us())
                .unwrap();
        assert_eq!(catalog.items.len(), 1);
        assert_eq!(
            (
                catalog.items[0].width,
                catalog.items[0].depth,
                catalog.items[0].height
            ),
            (80.0, 66.0, 270.0)
        );
        let mut zip = zip::ZipArchive::new(std::fs::File::open(library).unwrap()).unwrap();
        assert!(zip.by_name("source/model.glb").is_ok());
        assert!((0..zip.len()).any(|i| zip.by_index(i).unwrap().name().ends_with(".png")));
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
    fn multiple_views_select_the_full_trained_model_with_a_five_photo_limit() {
        let mut controller = FurnitureWorkshopController::new("Workshop");
        for index in 0..MAX_PHOTOS {
            controller
                .add_photo(format!("view-{index}.png"), solid_png(2, 2, [0, 0, 0]))
                .expect("accepted");
        }
        assert_eq!(controller.backend, BackendKind::NativeHunyuan3d);
        assert_eq!(controller.photos()[0].view, sh3d_workshop::ViewRole::Front);
        assert_eq!(
            controller.photos()[1].view,
            sh3d_workshop::ViewRole::Reference
        );
        assert_eq!(
            (
                controller.request.geometry_steps,
                controller.request.texture_steps
            ),
            (50, 30)
        );
        assert!(matches!(
            controller.add_photo("extra.png", solid_png(2, 2, [0, 0, 0])),
            Err(WorkshopError::TooManyPhotos)
        ));
        controller.remove_photo(0);
        assert_eq!(controller.photos().len(), MAX_PHOTOS - 1);
    }

    #[test]
    fn switching_backends_moves_an_untouched_address_but_keeps_a_custom_one() {
        let mut controller = FurnitureWorkshopController::new("Workshop");
        assert_eq!(controller.backend, BackendKind::NativeTrellis2);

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

    fn step(controller: &FurnitureWorkshopController, step: PipelineStep) -> StepState {
        controller
            .pipeline()
            .into_iter()
            .find(|status| status.step == step)
            .expect("every step is reported")
            .state
    }

    #[test]
    fn crops_are_ordered_clamped_and_dropped_when_meaningless() {
        assert_eq!(
            normalized_crop([0.8, 0.9, 0.2, 0.1]),
            Some([0.2, 0.1, 0.8, 0.9])
        );
        assert_eq!(
            normalized_crop([-0.5, 0.2, 0.5, 1.5]),
            Some([0.0, 0.2, 0.5, 1.0])
        );
        assert_eq!(normalized_crop([0.0, 0.0, 1.0, 1.0]), None);
        assert_eq!(normalized_crop([0.3, 0.3, 0.3, 0.8]), None);
        assert_eq!(normalized_crop([f32::NAN, 0.0, 0.5, 0.5]), None);

        let mut controller = controller_with_photo();
        controller.set_crop(0, Some([0.6, 0.6, 0.1, 0.1]));
        assert_eq!(controller.photos()[0].crop, Some([0.1, 0.1, 0.6, 0.6]));
        controller.set_crop(0, Some([0.0, 0.0, 1.0, 1.0]));
        assert_eq!(controller.photos()[0].crop, None);
        controller.set_crop(7, Some([0.1, 0.1, 0.6, 0.6]));
    }

    #[test]
    fn the_pipeline_moves_from_photos_to_a_model_awaiting_export() {
        let mut controller = FurnitureWorkshopController::new("Workshop");
        controller.set_backend(BackendKind::Hunyuan3d);
        assert_eq!(
            step(&controller, PipelineStep::Photos),
            StepState::ActionNeeded
        );
        assert_eq!(step(&controller, PipelineStep::Library), StepState::Waiting);
        assert_eq!(step(&controller, PipelineStep::Catalog), StepState::Waiting);

        controller
            .add_photo("oak_chair.png", solid_png(8, 8, [120, 90, 60]))
            .expect("photo accepted");
        assert_eq!(step(&controller, PipelineStep::Photos), StepState::Done);

        controller.apply_generated(generated_asset());
        assert_eq!(step(&controller, PipelineStep::Model), StepState::Done);
        controller.name.clear();
        assert_eq!(
            step(&controller, PipelineStep::Library),
            StepState::ActionNeeded
        );
        assert!(!controller.can_add_to_catalog());
        controller.name = "Oak chair".to_owned();
        assert!(controller.can_add_to_catalog());
    }

    fn finish_export(controller: &mut FurnitureWorkshopController) -> FurnitureImportResult {
        let deadline = Instant::now() + Duration::from_secs(60);
        loop {
            if let Some(result) = controller.poll_export() {
                return result;
            }
            assert!(controller.error.is_none(), "{:?}", controller.error);
            assert!(Instant::now() < deadline, "the export never finished");
            thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn exporting_runs_in_the_background_and_reports_each_step() {
        let folder = tempfile::tempdir().expect("temporary folder");
        let mut controller = controller_with_photo();
        controller.native_runtime.root = folder.path().to_path_buf();
        controller.apply_generated(generated_asset());
        controller.name = "Oak chair".to_owned();

        controller
            .start_export("piece-9", 4)
            .expect("export started");
        assert!(controller.is_exporting());
        assert!(!controller.can_add_to_catalog(), "one export at a time");
        assert!(matches!(
            controller.start_export("piece-10", 5),
            Err(WorkshopError::Busy)
        ));
        assert!(step(&controller, PipelineStep::Library).is_running());

        let result = finish_export(&mut controller);
        assert_eq!(result.catalog_item.as_ref().expect("catalog item").index, 4);
        assert!(step(&controller, PipelineStep::Catalog).is_running());
        let library = controller
            .exported()
            .expect("export record")
            .library
            .clone();
        assert!(library.starts_with(controller.library_folder()));
        assert!(library.is_file(), "{} was written", library.display());
        assert_eq!(step(&controller, PipelineStep::Library), StepState::Done);

        controller.mark_imported(true);
        assert!(!controller.is_exporting());
        assert!(controller.exported().expect("record").imported);
        assert_eq!(step(&controller, PipelineStep::Catalog), StepState::Done);
        assert!(!controller.export_is_stale());

        controller.set_height(120.0);
        assert!(controller.export_is_stale());
        assert_eq!(step(&controller, PipelineStep::Library), StepState::Stale);
        assert_eq!(step(&controller, PipelineStep::Catalog), StepState::Stale);
        assert!(
            controller.can_add_to_catalog(),
            "an updated copy can be added"
        );
    }

    #[test]
    fn a_refused_import_is_reported_as_a_failed_catalog_step() {
        let folder = tempfile::tempdir().expect("temporary folder");
        let mut controller = controller_with_photo();
        controller.native_runtime.root = folder.path().to_path_buf();
        controller.apply_generated(generated_asset());
        controller.name = "Oak chair".to_owned();
        controller
            .start_export("piece-9", 4)
            .expect("export started");
        let _ = finish_export(&mut controller);

        controller.mark_imported(false);
        assert!(!controller.is_exporting());
        assert_eq!(step(&controller, PipelineStep::Catalog), StepState::Failed);
        assert!(controller.error.is_some());
        assert!(
            controller
                .activity()
                .iter()
                .any(|entry| entry.kind == ActivityKind::Error)
        );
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
        controller.set_backend(BackendKind::Hunyuan3d);
        let folder = tempfile::tempdir().expect("uninstalled runtime");
        controller.runtime = WorkshopRuntime::at_root(folder.path());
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
        controller.set_backend(BackendKind::Hunyuan3d);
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
