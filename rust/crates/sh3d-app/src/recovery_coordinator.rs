//! Desktop-facing adapter for `sh3d-recovery`.
//!
//! This module deliberately knows nothing about egui. The app forwards its
//! current home lifecycle here and translates [`AppRecoveryStatus`] into its
//! existing status line. The default root belongs only to the Rust port and
//! never reads Java `FileUserPreferences`.

use sh3d_core::Home;
use sh3d_io::{Sh3dCompression, Sh3dContentMode, Sh3dWriteOptions, content_sources_from_archive};
use sh3d_recovery::{
    AutoRecoveryManager, RecoveryDependencies, RecoveryError, RecoveryEvent, RecoveryFailureKind,
    RecoveryHomeId, RecoveryStartup, TickResult,
};
use std::path::{Path, PathBuf};
use std::time::Duration;
use thiserror::Error;

pub const USER_DATA_ROOT_ENV: &str = "SH3D_USER_DATA_ROOT";
pub const DESKTOP_RECOVERY_TICK: Duration = Duration::from_secs(30);

#[derive(Debug, Error)]
pub enum AppRecoveryError {
    #[error("no Rust user-data root is available; set {USER_DATA_ROOT_ENV}")]
    UserDataRootUnavailable,
    #[error(transparent)]
    Recovery(#[from] RecoveryError),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AppRecoveryStatus {
    Saved {
        path: PathBuf,
    },
    Removed {
        path: PathBuf,
    },
    Interrupted {
        path: PathBuf,
    },
    NotEnoughSpace {
        path: Option<PathBuf>,
        missing_bytes: u64,
    },
    Failed {
        path: Option<PathBuf>,
        message: String,
    },
}

impl AppRecoveryStatus {
    pub fn message(&self) -> String {
        match self {
            Self::Saved { path } => format!("Recovery snapshot saved to {}", path.display()),
            Self::Removed { path } => format!("Recovery snapshot removed from {}", path.display()),
            Self::Interrupted { path } => {
                format!("Recovery snapshot interrupted for {}", path.display())
            }
            Self::NotEnoughSpace {
                path,
                missing_bytes,
            } => format!(
                "Not enough space for recovery snapshot{}; {missing_bytes} additional bytes required",
                path.as_ref()
                    .map(|path| format!(" {}", path.display()))
                    .unwrap_or_default()
            ),
            Self::Failed { path, message } => format!(
                "Recovery operation failed{}: {message}",
                path.as_ref()
                    .map(|path| format!(" for {}", path.display()))
                    .unwrap_or_default()
            ),
        }
    }
}

/// Owns the recovery identity of the desktop app's current home.
pub struct AppRecoveryCoordinator {
    manager: AutoRecoveryManager,
    current_home_id: RecoveryHomeId,
    startup: RecoveryStartup,
}

impl AppRecoveryCoordinator {
    /// Uses the Rust-only application folder and a 30-second desktop timer.
    pub fn new() -> Result<Self, AppRecoveryError> {
        let application_folder = rust_application_folder()?;
        let (manager, startup) =
            AutoRecoveryManager::new(application_folder, DESKTOP_RECOVERY_TICK)?;
        Ok(Self::from_manager(manager, startup))
    }

    /// Dependency-injected constructor for deterministic app tests.
    pub fn with_dependencies(
        interval: Duration,
        dependencies: RecoveryDependencies,
    ) -> Result<Self, AppRecoveryError> {
        let (manager, startup) = AutoRecoveryManager::with_dependencies(interval, dependencies)?;
        Ok(Self::from_manager(manager, startup))
    }

    fn from_manager(mut manager: AutoRecoveryManager, startup: RecoveryStartup) -> Self {
        let current_home_id = manager.register_home();
        Self {
            manager,
            current_home_id,
            startup,
        }
    }

    /// Returns startup recovery candidates and unreadable-file diagnostics once.
    pub fn take_startup_scan(&mut self) -> RecoveryStartup {
        std::mem::take(&mut self.startup)
    }

    pub fn set_interval(&mut self, interval: Duration) {
        self.manager.set_interval(interval);
    }

    /// Forwards one desktop timer tick. Existing archive content is referenced
    /// read-only and embedded with the same temporary-content policy as Save.
    pub fn tick(
        &mut self,
        home: &Home,
        current_path: Option<&Path>,
    ) -> Result<TickResult, AppRecoveryError> {
        let options = recovery_write_options(home, current_path);
        Ok(self.manager.tick([(self.current_home_id, home, options)])?)
    }

    /// Call after a successful user save or whenever the current home becomes clean.
    pub fn saved_or_clean(&self) -> Result<(), AppRecoveryError> {
        Ok(self.manager.mark_clean(self.current_home_id)?)
    }

    /// Call when the current home is closing.
    pub fn close(&self) -> Result<(), AppRecoveryError> {
        Ok(self.manager.close_home(self.current_home_id)?)
    }

    /// Cleans up the previous home and assigns a fresh recovery identity to the
    /// newly opened or newly created home.
    pub fn replace_home(&mut self) -> Result<(), AppRecoveryError> {
        self.close()?;
        self.current_home_id = self.manager.register_home();
        Ok(())
    }

    /// Waits for queued work and maps worker events into desktop status values.
    pub fn flush_statuses(&self) -> Result<Vec<AppRecoveryStatus>, AppRecoveryError> {
        Ok(self.manager.flush()?.into_iter().map(map_event).collect())
    }

    pub fn poll_statuses(&self) -> Vec<AppRecoveryStatus> {
        self.manager
            .drain_events()
            .into_iter()
            .map(map_event)
            .collect()
    }
}

pub fn recovery_write_options(home: &Home, current_path: Option<&Path>) -> Sh3dWriteOptions {
    let content = current_path
        .and_then(|source| content_sources_from_archive(home, source).ok())
        .filter(|sources| !sources.is_empty())
        .map(Sh3dContentMode::IncludeTemporaryContent)
        .unwrap_or(Sh3dContentMode::IncludeNoContent);
    Sh3dWriteOptions {
        compression: Sh3dCompression::Deflated(0),
        content,
    }
}

/// Returns the application folder whose `recovery` child is owned by Rust.
pub fn rust_application_folder() -> Result<PathBuf, AppRecoveryError> {
    if let Some(root) = std::env::var_os(USER_DATA_ROOT_ENV) {
        return Ok(PathBuf::from(root).join("application"));
    }
    let base = platform_config_home().ok_or(AppRecoveryError::UserDataRootUnavailable)?;
    Ok(isolated_application_folder(&base))
}

pub fn isolated_application_folder(platform_config_root: &Path) -> PathBuf {
    platform_config_root
        .join("eTeks")
        .join("Sweet Home 3D Rust")
        .join("application")
}

fn platform_config_home() -> Option<PathBuf> {
    #[cfg(target_os = "windows")]
    {
        std::env::var_os("APPDATA").map(PathBuf::from)
    }
    #[cfg(target_os = "macos")]
    {
        std::env::var_os("HOME")
            .map(PathBuf::from)
            .map(|home| home.join("Library").join("Application Support"))
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .or_else(|| {
                std::env::var_os("HOME")
                    .map(PathBuf::from)
                    .map(|home| home.join(".config"))
            })
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos", unix)))]
    {
        None
    }
}

fn map_event(event: RecoveryEvent) -> AppRecoveryStatus {
    match event {
        RecoveryEvent::Saved { path, .. } => AppRecoveryStatus::Saved { path },
        RecoveryEvent::Deleted { path, .. } => AppRecoveryStatus::Removed { path },
        RecoveryEvent::Interrupted { path, .. } => AppRecoveryStatus::Interrupted { path },
        RecoveryEvent::Failed {
            path,
            kind: RecoveryFailureKind::NotEnoughSpace { missing_bytes },
            ..
        } => AppRecoveryStatus::NotEnoughSpace {
            path,
            missing_bytes,
        },
        RecoveryEvent::Failed {
            path,
            kind: _,
            message,
            ..
        } => AppRecoveryStatus::Failed { path, message },
    }
}
