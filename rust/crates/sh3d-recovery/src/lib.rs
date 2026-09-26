//! Source-derived automatic recovery management for Sweet Home 3D homes.
//!
//! The manager mirrors Java `AutoRecoveryManager`'s timer throttle, FIFO save
//! worker, recovery naming, lock lifetime, startup scan, and deletion rules.
//! There are four intentional integration deviations:
//!
//! - The caller invokes [`AutoRecoveryManager::tick`] from its UI timer because
//!   Rust [`Home`] listeners make the live model deliberately single-threaded.
//! - A dirty clone is encoded as XML on the caller thread and reconstructed on
//!   the worker. This is the Send-safe snapshot boundary; the worker still uses
//!   `sh3d_io::save_sh3d`, including its atomic replace and verification.
//! - Recovered state is represented by [`RecoveredHome`] because `sh3d-core`
//!   doesn't currently expose Java's transient `Home.recovered` property.
//! - Worker errors are returned as events instead of being printed or silently
//!   swallowed. Interrupted recorder operations remain a distinct event.

use fs2::FileExt;
use sh3d_core::Home;
use sh3d_io::{Sh3dError, Sh3dWriteOptions, read_home, read_home_xml, save_sh3d, write_home_xml};
use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime};
use thiserror::Error;
use uuid::Uuid;

pub const MINIMUM_DELAY_BETWEEN_AUTO_SAVE_OPERATIONS: Duration = Duration::from_secs(30);
pub const RECOVERY_SUB_FOLDER: &str = "recovery";
pub const RECOVERED_FILE_EXTENSION: &str = ".recovered";
pub const UNRECOVERABLE_FILE_EXTENSION: &str = ".unrecoverable";

const NO_COMPLETION: u64 = 0;

/// Stable identity supplied to the serialized worker for one open home.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct RecoveryHomeId(u64);

/// Monotonic time source used by both timer gating and worker completion.
pub trait RecoveryClock: Send + Sync {
    fn now(&self) -> Duration;
}

/// Production monotonic clock.
pub struct SystemRecoveryClock {
    origin: Instant,
}

impl Default for SystemRecoveryClock {
    fn default() -> Self {
        Self {
            origin: Instant::now(),
        }
    }
}

impl RecoveryClock for SystemRecoveryClock {
    fn now(&self) -> Duration {
        self.origin.elapsed()
    }
}

/// Supplies the recovery folder and UUID-equivalent collision token.
pub trait RecoveryPathProvider: Send + Sync {
    fn recovery_folder(&self) -> std::io::Result<PathBuf>;
    fn unique_token(&self) -> String;
}

/// Uses `<application folder>/recovery`, matching Java file preferences.
#[derive(Debug, Clone)]
pub struct ApplicationRecoveryPaths {
    application_folder: PathBuf,
}

impl ApplicationRecoveryPaths {
    pub fn new(application_folder: impl Into<PathBuf>) -> Self {
        Self {
            application_folder: application_folder.into(),
        }
    }
}

impl RecoveryPathProvider for ApplicationRecoveryPaths {
    fn recovery_folder(&self) -> std::io::Result<PathBuf> {
        Ok(self.application_folder.join(RECOVERY_SUB_FOLDER))
    }

    fn unique_token(&self) -> String {
        Uuid::new_v4().to_string()
    }
}

/// Opaque lifetime guard for an exclusive recovery-file lock.
pub trait RecoveryFileLock: Send {}

/// File locking is injectable to make startup and worker races deterministic.
pub trait RecoveryLockProvider: Send + Sync {
    /// Java treats inaccessible files as locked and skips them at startup.
    fn is_locked_or_inaccessible(&self, path: &Path) -> bool;
    fn lock_saved(&self, path: &Path) -> std::io::Result<Box<dyn RecoveryFileLock>>;
}

/// Production cross-process exclusive locks backed by `fs2`.
#[derive(Debug, Default)]
pub struct FsRecoveryLockProvider;

struct FsRecoveryFileLock(File);

impl RecoveryFileLock for FsRecoveryFileLock {}

impl Drop for FsRecoveryFileLock {
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}

impl RecoveryLockProvider for FsRecoveryLockProvider {
    fn is_locked_or_inaccessible(&self, path: &Path) -> bool {
        let Ok(file) = OpenOptions::new().read(true).write(true).open(path) else {
            return true;
        };
        if file.try_lock_exclusive().is_err() {
            true
        } else {
            let _ = file.unlock();
            false
        }
    }

    fn lock_saved(&self, path: &Path) -> std::io::Result<Box<dyn RecoveryFileLock>> {
        let file = OpenOptions::new().read(true).write(true).open(path)?;
        file.lock_exclusive()?;
        Ok(Box::new(FsRecoveryFileLock(file)))
    }
}

/// Injectable recorder; the production implementation delegates to the
/// XML-first atomic `.sh3d` writer.
pub trait RecoveryWriter: Send + Sync {
    fn write(&self, path: &Path, home: &Home, options: &Sh3dWriteOptions) -> Result<(), Sh3dError>;
}

#[derive(Debug, Default)]
pub struct AtomicXmlFirstRecoveryWriter;

impl RecoveryWriter for AtomicXmlFirstRecoveryWriter {
    fn write(&self, path: &Path, home: &Home, options: &Sh3dWriteOptions) -> Result<(), Sh3dError> {
        save_sh3d(path, home, options)
    }
}

pub struct RecoveryDependencies {
    pub clock: Arc<dyn RecoveryClock>,
    pub paths: Arc<dyn RecoveryPathProvider>,
    pub locks: Arc<dyn RecoveryLockProvider>,
    pub writer: Arc<dyn RecoveryWriter>,
}

impl RecoveryDependencies {
    pub fn production(application_folder: impl Into<PathBuf>) -> Self {
        Self {
            clock: Arc::new(SystemRecoveryClock::default()),
            paths: Arc::new(ApplicationRecoveryPaths::new(application_folder)),
            locks: Arc::new(FsRecoveryLockProvider),
            writer: Arc::new(AtomicXmlFirstRecoveryWriter),
        }
    }
}

#[derive(Debug, Error)]
pub enum RecoveryError {
    #[error("recovery filesystem operation failed: {0}")]
    Io(#[from] std::io::Error),
    #[error("couldn't snapshot home for recovery: {0}")]
    Snapshot(String),
    #[error("automatic recovery worker has stopped")]
    WorkerStopped,
    #[error("automatic recovery worker panicked")]
    WorkerPanicked,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecoveryFailureKind {
    Recorder,
    NotEnoughSpace { missing_bytes: u64 },
    Lock,
    SnapshotDecode,
    Delete,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RecoveryEvent {
    Saved {
        home_id: RecoveryHomeId,
        path: PathBuf,
    },
    Deleted {
        home_id: RecoveryHomeId,
        path: PathBuf,
    },
    Interrupted {
        home_id: RecoveryHomeId,
        path: PathBuf,
    },
    Failed {
        home_id: RecoveryHomeId,
        path: Option<PathBuf>,
        kind: RecoveryFailureKind,
        message: String,
    },
}

#[derive(Debug)]
pub struct RecoveredHome {
    pub home: Home,
    pub recovery_path: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecoveryStartupIssue {
    pub path: PathBuf,
    pub unrecoverable_path: PathBuf,
    pub read_error: String,
    pub rename_error: Option<String>,
}

#[derive(Debug, Default)]
pub struct RecoveryStartup {
    pub recovered_homes: Vec<RecoveredHome>,
    pub issues: Vec<RecoveryStartupIssue>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TickResult {
    Disabled,
    Waiting,
    Throttled,
    Queued { dirty: usize, clean: usize },
}

struct SnapshotJob {
    home_id: RecoveryHomeId,
    xml: Vec<u8>,
    name: Option<String>,
    options: Sh3dWriteOptions,
}

enum WorkerCommand {
    Save(SnapshotJob),
    Delete {
        home_id: RecoveryHomeId,
        update_completion: bool,
    },
    Barrier(Sender<()>),
    Shutdown,
}

struct LockedRecoveryFile {
    _guard: Box<dyn RecoveryFileLock>,
}

/// Auto-save coordinator with a single FIFO background worker.
pub struct AutoRecoveryManager {
    commands: Sender<WorkerCommand>,
    events: Receiver<RecoveryEvent>,
    worker: Option<JoinHandle<()>>,
    clock: Arc<dyn RecoveryClock>,
    last_completion_ms: Arc<AtomicU64>,
    interval_ms: Option<u64>,
    next_tick_ms: Option<u64>,
    next_home_id: u64,
}

impl AutoRecoveryManager {
    pub fn new(
        application_folder: impl Into<PathBuf>,
        interval: Duration,
    ) -> Result<(Self, RecoveryStartup), RecoveryError> {
        Self::with_dependencies(
            interval,
            RecoveryDependencies::production(application_folder),
        )
    }

    pub fn with_dependencies(
        interval: Duration,
        dependencies: RecoveryDependencies,
    ) -> Result<(Self, RecoveryStartup), RecoveryError> {
        let startup = scan_recovered_homes(&*dependencies.paths, &*dependencies.locks)?;
        let now_ms = duration_millis(dependencies.clock.now());
        let interval_ms = nonzero_millis(interval);
        let next_tick_ms = interval_ms.map(|interval| now_ms.saturating_add(interval));
        let last_completion_ms = Arc::new(AtomicU64::new(NO_COMPLETION));
        let (command_sender, command_receiver) = mpsc::channel();
        let (event_sender, event_receiver) = mpsc::channel();
        let worker_last_completion = Arc::clone(&last_completion_ms);
        let worker_clock = Arc::clone(&dependencies.clock);
        let worker = thread::Builder::new()
            .name("sh3d-auto-recovery".to_owned())
            .spawn(move || {
                run_worker(
                    command_receiver,
                    event_sender,
                    dependencies.paths,
                    dependencies.locks,
                    dependencies.writer,
                    worker_clock,
                    worker_last_completion,
                );
            })?;
        Ok((
            Self {
                commands: command_sender,
                events: event_receiver,
                worker: Some(worker),
                clock: dependencies.clock,
                last_completion_ms,
                interval_ms,
                next_tick_ms,
                next_home_id: 0,
            },
            startup,
        ))
    }

    pub fn register_home(&mut self) -> RecoveryHomeId {
        let id = RecoveryHomeId(self.next_home_id);
        self.next_home_id = self.next_home_id.saturating_add(1);
        id
    }

    /// Restarts timer cadence exactly like a Java preference change.
    pub fn set_interval(&mut self, interval: Duration) {
        let now = duration_millis(self.clock.now());
        self.interval_ms = nonzero_millis(interval);
        self.next_tick_ms = self
            .interval_ms
            .map(|interval| now.saturating_add(interval));
    }

    /// Handles one due timer tick. Dirty homes alone are cloned and encoded;
    /// clean homes enqueue deletion without cloning.
    pub fn tick<'a, I>(&mut self, homes: I) -> Result<TickResult, RecoveryError>
    where
        I: IntoIterator<Item = (RecoveryHomeId, &'a Home, Sh3dWriteOptions)>,
    {
        let Some(interval) = self.interval_ms else {
            return Ok(TickResult::Disabled);
        };
        let now = duration_millis(self.clock.now());
        let Some(next_tick) = self.next_tick_ms else {
            return Ok(TickResult::Disabled);
        };
        if now < next_tick {
            return Ok(TickResult::Waiting);
        }
        let elapsed_ticks = now.saturating_sub(next_tick) / interval + 1;
        self.next_tick_ms = Some(next_tick.saturating_add(interval.saturating_mul(elapsed_ticks)));

        let last_completion = self.last_completion_ms.load(Ordering::Acquire);
        if last_completion != NO_COMPLETION
            && now.saturating_sub(last_completion - 1)
                <= duration_millis(MINIMUM_DELAY_BETWEEN_AUTO_SAVE_OPERATIONS)
        {
            return Ok(TickResult::Throttled);
        }

        let mut jobs = Vec::new();
        let mut dirty = 0;
        let mut clean = 0;
        for (home_id, home, options) in homes {
            if home.modified {
                let snapshot = home.clone();
                let name = snapshot.name.clone();
                let xml = write_home_xml(&snapshot)
                    .map_err(|error| RecoveryError::Snapshot(error.to_string()))?;
                jobs.push(WorkerCommand::Save(SnapshotJob {
                    home_id,
                    xml,
                    name,
                    options,
                }));
                dirty += 1;
            } else {
                jobs.push(WorkerCommand::Delete {
                    home_id,
                    update_completion: true,
                });
                clean += 1;
            }
        }
        for job in jobs {
            self.send(job)?;
        }
        Ok(TickResult::Queued { dirty, clean })
    }

    /// Removes a known snapshot as soon as the caller marks a home clean.
    pub fn mark_clean(&self, home_id: RecoveryHomeId) -> Result<(), RecoveryError> {
        self.send(WorkerCommand::Delete {
            home_id,
            update_completion: true,
        })
    }

    /// Releases the lock and removes a snapshot when a home closes.
    pub fn close_home(&self, home_id: RecoveryHomeId) -> Result<(), RecoveryError> {
        self.send(WorkerCommand::Delete {
            home_id,
            update_completion: false,
        })
    }

    /// Waits until all previously submitted work is complete and returns every
    /// event accumulated so far.
    pub fn flush(&self) -> Result<Vec<RecoveryEvent>, RecoveryError> {
        let (sender, receiver) = mpsc::channel();
        self.send(WorkerCommand::Barrier(sender))?;
        receiver.recv().map_err(|_| RecoveryError::WorkerStopped)?;
        Ok(self.events.try_iter().collect())
    }

    pub fn drain_events(&self) -> Vec<RecoveryEvent> {
        self.events.try_iter().collect()
    }

    fn send(&self, command: WorkerCommand) -> Result<(), RecoveryError> {
        self.commands
            .send(command)
            .map_err(|_| RecoveryError::WorkerStopped)
    }
}

impl Drop for AutoRecoveryManager {
    fn drop(&mut self) {
        let _ = self.commands.send(WorkerCommand::Shutdown);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

/// Deletes a startup recovery snapshot after the recovered home is accepted or
/// explicitly discarded by the caller.
pub fn delete_recovered_file(path: impl AsRef<Path>) -> std::io::Result<()> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    }
}

fn run_worker(
    commands: Receiver<WorkerCommand>,
    events: Sender<RecoveryEvent>,
    paths: Arc<dyn RecoveryPathProvider>,
    locks: Arc<dyn RecoveryLockProvider>,
    writer: Arc<dyn RecoveryWriter>,
    clock: Arc<dyn RecoveryClock>,
    last_completion_ms: Arc<AtomicU64>,
) {
    let mut auto_saved_files = HashMap::<RecoveryHomeId, PathBuf>::new();
    let mut locked_files = HashMap::<RecoveryHomeId, LockedRecoveryFile>::new();
    while let Ok(command) = commands.recv() {
        match command {
            WorkerCommand::Save(job) => save_snapshot(
                job,
                &*paths,
                &*locks,
                &*writer,
                &*clock,
                &last_completion_ms,
                &mut auto_saved_files,
                &mut locked_files,
                &events,
            ),
            WorkerCommand::Delete {
                home_id,
                update_completion,
            } => delete_snapshot(
                home_id,
                update_completion,
                &*clock,
                &last_completion_ms,
                &mut auto_saved_files,
                &mut locked_files,
                &events,
            ),
            WorkerCommand::Barrier(sender) => {
                let _ = sender.send(());
            }
            WorkerCommand::Shutdown => break,
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn save_snapshot(
    job: SnapshotJob,
    paths: &dyn RecoveryPathProvider,
    locks: &dyn RecoveryLockProvider,
    writer: &dyn RecoveryWriter,
    clock: &dyn RecoveryClock,
    last_completion_ms: &AtomicU64,
    auto_saved_files: &mut HashMap<RecoveryHomeId, PathBuf>,
    locked_files: &mut HashMap<RecoveryHomeId, LockedRecoveryFile>,
    events: &Sender<RecoveryEvent>,
) {
    let path = match auto_saved_files.get(&job.home_id) {
        Some(path) => path.clone(),
        None => match allocate_recovery_path(paths, job.name.as_deref()) {
            Ok(path) => {
                auto_saved_files.insert(job.home_id, path.clone());
                path
            }
            Err(error) => {
                let _ = events.send(RecoveryEvent::Failed {
                    home_id: job.home_id,
                    path: None,
                    kind: RecoveryFailureKind::Recorder,
                    message: error.to_string(),
                });
                return;
            }
        },
    };

    // Java releases the previous lock before replacing the file.
    locked_files.remove(&job.home_id);
    let home = match read_home_xml(Cursor::new(job.xml)) {
        Ok(result) => result.home,
        Err(error) => {
            let _ = events.send(RecoveryEvent::Failed {
                home_id: job.home_id,
                path: Some(path),
                kind: RecoveryFailureKind::SnapshotDecode,
                message: error.to_string(),
            });
            return;
        }
    };
    match writer.write(&path, &home, &job.options) {
        Ok(()) => match locks.lock_saved(&path) {
            Ok(guard) => {
                locked_files.insert(job.home_id, LockedRecoveryFile { _guard: guard });
                let _ = events.send(RecoveryEvent::Saved {
                    home_id: job.home_id,
                    path,
                });
                record_completion(clock, last_completion_ms);
            }
            Err(error) => {
                let _ = events.send(RecoveryEvent::Failed {
                    home_id: job.home_id,
                    path: Some(path),
                    kind: RecoveryFailureKind::Lock,
                    message: error.to_string(),
                });
            }
        },
        Err(Sh3dError::Interrupted) => {
            let _ = events.send(RecoveryEvent::Interrupted {
                home_id: job.home_id,
                path,
            });
            record_completion(clock, last_completion_ms);
        }
        Err(Sh3dError::NotEnoughSpace { missing_bytes, .. }) => {
            let _ = events.send(RecoveryEvent::Failed {
                home_id: job.home_id,
                path: Some(path),
                kind: RecoveryFailureKind::NotEnoughSpace { missing_bytes },
                message: "not enough disk space for automatic recovery snapshot".to_owned(),
            });
        }
        Err(error) => {
            let _ = events.send(RecoveryEvent::Failed {
                home_id: job.home_id,
                path: Some(path),
                kind: RecoveryFailureKind::Recorder,
                message: error.to_string(),
            });
        }
    }
}

fn delete_snapshot(
    home_id: RecoveryHomeId,
    update_completion: bool,
    clock: &dyn RecoveryClock,
    last_completion_ms: &AtomicU64,
    auto_saved_files: &mut HashMap<RecoveryHomeId, PathBuf>,
    locked_files: &mut HashMap<RecoveryHomeId, LockedRecoveryFile>,
    events: &Sender<RecoveryEvent>,
) {
    locked_files.remove(&home_id);
    if let Some(path) = auto_saved_files.remove(&home_id) {
        match delete_recovered_file(&path) {
            Ok(()) => {
                let _ = events.send(RecoveryEvent::Deleted { home_id, path });
            }
            Err(error) => {
                let _ = events.send(RecoveryEvent::Failed {
                    home_id,
                    path: Some(path),
                    kind: RecoveryFailureKind::Delete,
                    message: error.to_string(),
                });
            }
        }
    }
    if update_completion {
        record_completion(clock, last_completion_ms);
    }
}

fn allocate_recovery_path(
    paths: &dyn RecoveryPathProvider,
    home_name: Option<&str>,
) -> std::io::Result<PathBuf> {
    let folder = paths.recovery_folder()?;
    fs::create_dir_all(&folder)?;
    if let Some(home_name) = home_name {
        let file_name = Path::new(home_name)
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or(home_name);
        let preferred = folder.join(format!("{file_name}{RECOVERED_FILE_EXTENSION}"));
        if preferred.exists() {
            Ok(folder.join(format!(
                "{}-{file_name}{RECOVERED_FILE_EXTENSION}",
                paths.unique_token()
            )))
        } else {
            Ok(preferred)
        }
    } else {
        Ok(folder.join(format!(
            "{}{RECOVERED_FILE_EXTENSION}",
            paths.unique_token()
        )))
    }
}

fn scan_recovered_homes(
    paths: &dyn RecoveryPathProvider,
    locks: &dyn RecoveryLockProvider,
) -> Result<RecoveryStartup, RecoveryError> {
    let folder = paths.recovery_folder()?;
    let entries = match fs::read_dir(&folder) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(RecoveryStartup::default());
        }
        Err(error) => return Err(error.into()),
    };
    let mut files = entries
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| {
            path.is_file()
                && path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| name.ends_with(RECOVERED_FILE_EXTENSION))
        })
        .collect::<Vec<_>>();
    files.sort_by_key(|path| {
        std::cmp::Reverse(
            path.metadata()
                .and_then(|metadata| metadata.modified())
                .unwrap_or(SystemTime::UNIX_EPOCH),
        )
    });

    let mut startup = RecoveryStartup::default();
    for path in files {
        if locks.is_locked_or_inaccessible(&path) {
            continue;
        }
        match File::open(&path)
            .map_err(Sh3dError::from)
            .and_then(read_home)
        {
            Ok(result)
                if result
                    .home
                    .name
                    .as_deref()
                    .is_none_or(|name| Path::new(name) != path) =>
            {
                startup.recovered_homes.push(RecoveredHome {
                    home: result.home,
                    recovery_path: path,
                });
            }
            Ok(_) => {}
            Err(error) => {
                let unrecoverable_path = unrecoverable_path(&path);
                let rename_error = fs::rename(&path, &unrecoverable_path)
                    .err()
                    .map(|error| error.to_string());
                startup.issues.push(RecoveryStartupIssue {
                    path,
                    unrecoverable_path,
                    read_error: error.to_string(),
                    rename_error,
                });
            }
        }
    }
    Ok(startup)
}

fn unrecoverable_path(path: &Path) -> PathBuf {
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("");
    let stem = name.strip_suffix(RECOVERED_FILE_EXTENSION).unwrap_or(name);
    path.with_file_name(format!("{stem}{UNRECOVERABLE_FILE_EXTENSION}"))
}

fn record_completion(clock: &dyn RecoveryClock, last_completion_ms: &AtomicU64) {
    last_completion_ms.fetch_max(
        duration_millis(clock.now()).saturating_add(1),
        Ordering::Release,
    );
}

fn nonzero_millis(duration: Duration) -> Option<u64> {
    let millis = duration_millis(duration);
    (millis > 0).then_some(millis)
}

fn duration_millis(duration: Duration) -> u64 {
    u64::try_from(duration.as_millis()).unwrap_or(u64::MAX)
}
