use crate::recovery_coordinator::{
    AppRecoveryCoordinator, AppRecoveryStatus, DESKTOP_RECOVERY_TICK, isolated_application_folder,
    recovery_write_options,
};
use sh3d_core::Home;
use sh3d_io::{Sh3dContentMode, Sh3dError, Sh3dWriteOptions, save_sh3d};
use sh3d_recovery::{
    ApplicationRecoveryPaths, AtomicXmlFirstRecoveryWriter, FsRecoveryLockProvider, RecoveryClock,
    RecoveryDependencies, RecoveryWriter, TickResult,
};
use std::collections::VecDeque;
use std::fs;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tempfile::TempDir;

#[derive(Default)]
struct ManualClock(AtomicU64);

impl ManualClock {
    fn set_seconds(&self, seconds: u64) {
        self.0.store(seconds * 1_000, Ordering::Release);
    }
}

impl RecoveryClock for ManualClock {
    fn now(&self) -> Duration {
        Duration::from_millis(self.0.load(Ordering::Acquire))
    }
}

fn dependencies(
    root: &TempDir,
    clock: Arc<ManualClock>,
    writer: Arc<dyn RecoveryWriter>,
) -> RecoveryDependencies {
    RecoveryDependencies {
        clock,
        paths: Arc::new(ApplicationRecoveryPaths::new(root.path())),
        locks: Arc::new(FsRecoveryLockProvider),
        writer,
    }
}

#[test]
fn startup_tick_save_clean_and_close_are_forwarded_without_java_state() {
    let temporary = TempDir::new().unwrap();
    let recovery_folder = temporary.path().join("recovery");
    fs::create_dir(&recovery_folder).unwrap();
    let startup_path = recovery_folder.join("startup.recovered");
    let mut startup_home = Home::new(250.0);
    startup_home.name = Some("original.sh3d".to_owned());
    save_sh3d(&startup_path, &startup_home, &Sh3dWriteOptions::default()).unwrap();
    fs::write(recovery_folder.join("broken.recovered"), b"broken").unwrap();

    let clock = Arc::new(ManualClock::default());
    let mut coordinator = AppRecoveryCoordinator::with_dependencies(
        DESKTOP_RECOVERY_TICK,
        dependencies(
            &temporary,
            Arc::clone(&clock),
            Arc::new(AtomicXmlFirstRecoveryWriter),
        ),
    )
    .unwrap();
    let startup = coordinator.take_startup_scan();
    assert_eq!(startup.recovered_homes.len(), 1);
    assert_eq!(
        startup.recovered_homes[0].home.name.as_deref(),
        Some("original.sh3d")
    );
    assert_eq!(startup.issues.len(), 1);
    assert!(recovery_folder.join("broken.unrecoverable").exists());
    assert!(coordinator.take_startup_scan().recovered_homes.is_empty());

    let mut home = Home::new(260.0);
    home.name = Some("working.sh3d".to_owned());
    home.modified = true;
    clock.set_seconds(29);
    assert_eq!(coordinator.tick(&home, None).unwrap(), TickResult::Waiting);
    clock.set_seconds(30);
    assert_eq!(
        coordinator.tick(&home, None).unwrap(),
        TickResult::Queued { dirty: 1, clean: 0 }
    );
    let saved_path = match coordinator.flush_statuses().unwrap().as_slice() {
        [AppRecoveryStatus::Saved { path }] => path.clone(),
        statuses => panic!("unexpected recovery statuses: {statuses:?}"),
    };
    assert!(saved_path.starts_with(&recovery_folder));
    assert!(saved_path.exists());

    coordinator.saved_or_clean().unwrap();
    assert!(matches!(
        coordinator.flush_statuses().unwrap().as_slice(),
        [AppRecoveryStatus::Removed { path }] if path == &saved_path
    ));
    assert!(!saved_path.exists());

    clock.set_seconds(61);
    coordinator.tick(&home, None).unwrap();
    let second_path = match coordinator.flush_statuses().unwrap().as_slice() {
        [AppRecoveryStatus::Saved { path }] => path.clone(),
        statuses => panic!("unexpected recovery statuses: {statuses:?}"),
    };
    coordinator.replace_home().unwrap();
    assert!(matches!(
        coordinator.flush_statuses().unwrap().as_slice(),
        [AppRecoveryStatus::Removed { path }] if path == &second_path
    ));
    assert!(!second_path.exists());

    clock.set_seconds(92);
    coordinator.tick(&home, None).unwrap();
    let third_path = match coordinator.flush_statuses().unwrap().as_slice() {
        [AppRecoveryStatus::Saved { path }] => path.clone(),
        statuses => panic!("unexpected recovery statuses: {statuses:?}"),
    };
    coordinator.close().unwrap();
    assert!(matches!(
        coordinator.flush_statuses().unwrap().as_slice(),
        [AppRecoveryStatus::Removed { path }] if path == &third_path
    ));
}

enum Failure {
    Interrupted,
    NotEnoughSpace,
}

struct FailingWriter(Mutex<VecDeque<Failure>>);

impl RecoveryWriter for FailingWriter {
    fn write(
        &self,
        path: &Path,
        _home: &Home,
        _options: &Sh3dWriteOptions,
    ) -> Result<(), Sh3dError> {
        match self.0.lock().unwrap().pop_front().unwrap() {
            Failure::Interrupted => Err(Sh3dError::Interrupted),
            Failure::NotEnoughSpace => Err(Sh3dError::NotEnoughSpace {
                path: path.to_owned(),
                missing_bytes: 123,
            }),
        }
    }
}

#[test]
fn worker_events_map_to_desktop_statuses() {
    let temporary = TempDir::new().unwrap();
    let clock = Arc::new(ManualClock::default());
    let writer = Arc::new(FailingWriter(Mutex::new(VecDeque::from([
        Failure::Interrupted,
        Failure::NotEnoughSpace,
    ]))));
    let mut coordinator = AppRecoveryCoordinator::with_dependencies(
        Duration::from_secs(1),
        dependencies(&temporary, Arc::clone(&clock), writer),
    )
    .unwrap();
    let mut home = Home::new(250.0);
    home.modified = true;

    clock.set_seconds(1);
    coordinator.tick(&home, None).unwrap();
    let interrupted = coordinator.flush_statuses().unwrap();
    assert!(matches!(
        interrupted.as_slice(),
        [AppRecoveryStatus::Interrupted { .. }]
    ));
    assert!(interrupted[0].message().contains("interrupted"));

    clock.set_seconds(32);
    coordinator.tick(&home, None).unwrap();
    let no_space = coordinator.flush_statuses().unwrap();
    assert!(matches!(
        no_space.as_slice(),
        [AppRecoveryStatus::NotEnoughSpace {
            missing_bytes: 123,
            ..
        }]
    ));
    assert!(no_space[0].message().contains("123 additional bytes"));
}

#[test]
fn defaults_are_rust_isolated_and_no_source_means_no_content_embedding() {
    let base = Path::new("configuration-root");
    assert_eq!(
        isolated_application_folder(base),
        base.join("eTeks")
            .join("Sweet Home 3D Rust")
            .join("application")
    );
    assert_eq!(DESKTOP_RECOVERY_TICK, Duration::from_secs(30));
    assert!(matches!(
        recovery_write_options(&Home::default(), None).content,
        Sh3dContentMode::IncludeNoContent
    ));
}
