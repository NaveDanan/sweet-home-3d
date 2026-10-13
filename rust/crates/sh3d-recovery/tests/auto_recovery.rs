use sh3d_core::drawing::{DrawingSet, DrawingView, DrawingViewKind};
use sh3d_core::terrain::{
    Contour, ElevatedPoint, GradeSurface, GradingControl, GradingKind, PlanPath, PlanPoint,
    Profile, RetainingWall, Side, SurveyFormat, SurveyImportRecord, SurveyPoint, Terrain,
};
use sh3d_core::{Home, Site};
use sh3d_io::{Sh3dError, Sh3dWriteOptions, read_home, save_sh3d};
use sh3d_recovery::{
    AtomicXmlFirstRecoveryWriter, AutoRecoveryManager, FsRecoveryLockProvider, RecoveryClock,
    RecoveryDependencies, RecoveryEvent, RecoveryFailureKind, RecoveryFileLock,
    RecoveryLockProvider, RecoveryPathProvider, RecoveryWriter, TickResult, delete_recovered_file,
};
use std::collections::{HashSet, VecDeque};
use std::fs::{self, File, FileTimes};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};
use tempfile::TempDir;

#[derive(Default)]
struct ManualClock(AtomicU64);

impl ManualClock {
    fn set_seconds(&self, seconds: u64) {
        self.0.store(
            Duration::from_secs(seconds).as_millis() as u64,
            Ordering::Release,
        );
    }
}

impl RecoveryClock for ManualClock {
    fn now(&self) -> Duration {
        Duration::from_millis(self.0.load(Ordering::Acquire))
    }
}

struct TestPaths {
    folder: PathBuf,
    tokens: Mutex<VecDeque<String>>,
}

impl TestPaths {
    fn new(folder: PathBuf, tokens: impl IntoIterator<Item = &'static str>) -> Self {
        Self {
            folder,
            tokens: Mutex::new(tokens.into_iter().map(str::to_owned).collect()),
        }
    }
}

impl RecoveryPathProvider for TestPaths {
    fn recovery_folder(&self) -> std::io::Result<PathBuf> {
        Ok(self.folder.clone())
    }

    fn unique_token(&self) -> String {
        self.tokens
            .lock()
            .unwrap()
            .pop_front()
            .unwrap_or_else(|| "fallback-token".to_owned())
    }
}

#[derive(Default)]
struct TestLocks {
    held: Arc<Mutex<HashSet<PathBuf>>>,
    inaccessible: Arc<Mutex<HashSet<PathBuf>>>,
}

impl TestLocks {
    fn held_paths(&self) -> HashSet<PathBuf> {
        self.held.lock().unwrap().clone()
    }

    fn make_inaccessible(&self, path: PathBuf) {
        self.inaccessible.lock().unwrap().insert(path);
    }
}

struct TestLockGuard {
    path: PathBuf,
    held: Arc<Mutex<HashSet<PathBuf>>>,
}

impl RecoveryFileLock for TestLockGuard {}

impl Drop for TestLockGuard {
    fn drop(&mut self) {
        self.held.lock().unwrap().remove(&self.path);
    }
}

impl RecoveryLockProvider for TestLocks {
    fn is_locked_or_inaccessible(&self, path: &Path) -> bool {
        self.inaccessible.lock().unwrap().contains(path) || self.held.lock().unwrap().contains(path)
    }

    fn lock_saved(&self, path: &Path) -> std::io::Result<Box<dyn RecoveryFileLock>> {
        let mut held = self.held.lock().unwrap();
        if !held.insert(path.to_owned()) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::WouldBlock,
                "already locked",
            ));
        }
        drop(held);
        Ok(Box::new(TestLockGuard {
            path: path.to_owned(),
            held: Arc::clone(&self.held),
        }))
    }
}

struct RecordingWriter {
    names: Arc<Mutex<Vec<Option<String>>>>,
    active: AtomicUsize,
    maximum_active: Arc<AtomicUsize>,
}

impl RecoveryWriter for RecordingWriter {
    fn write(&self, path: &Path, home: &Home, options: &Sh3dWriteOptions) -> Result<(), Sh3dError> {
        let active = self.active.fetch_add(1, Ordering::AcqRel) + 1;
        self.maximum_active.fetch_max(active, Ordering::AcqRel);
        self.names.lock().unwrap().push(home.name.clone());
        let result = save_sh3d(path, home, options);
        self.active.fetch_sub(1, Ordering::AcqRel);
        result
    }
}

fn dependencies(
    clock: Arc<ManualClock>,
    paths: Arc<TestPaths>,
    locks: Arc<TestLocks>,
    writer: Arc<dyn RecoveryWriter>,
) -> RecoveryDependencies {
    RecoveryDependencies {
        clock,
        paths,
        locks,
        writer,
    }
}

#[test]
fn timer_snapshots_only_dirty_homes_serially_and_deletes_clean_or_closed_homes() {
    let temporary = TempDir::new().unwrap();
    let folder = temporary.path().join("recovery");
    let clock = Arc::new(ManualClock::default());
    let paths = Arc::new(TestPaths::new(folder.clone(), ["collision", "second"]));
    let locks = Arc::new(TestLocks::default());
    let names = Arc::new(Mutex::new(Vec::new()));
    let maximum_active = Arc::new(AtomicUsize::new(0));
    let writer = Arc::new(RecordingWriter {
        names: Arc::clone(&names),
        active: AtomicUsize::new(0),
        maximum_active: Arc::clone(&maximum_active),
    });
    let (mut manager, startup) = AutoRecoveryManager::with_dependencies(
        Duration::from_secs(1),
        dependencies(
            Arc::clone(&clock),
            Arc::clone(&paths),
            Arc::clone(&locks),
            writer,
        ),
    )
    .unwrap();
    assert!(startup.recovered_homes.is_empty());

    fs::create_dir_all(&folder).unwrap();
    fs::write(folder.join("House.sh3d.recovered"), b"collision").unwrap();
    let dirty_id = manager.register_home();
    let clean_id = manager.register_home();
    let mut dirty = Home::new(250.0);
    dirty.name = Some(r"C:\plans\House.sh3d".to_owned());
    dirty.modified = true;
    let clean = Home::new(250.0);

    assert_eq!(
        manager
            .tick([
                (dirty_id, &dirty, Sh3dWriteOptions::default()),
                (clean_id, &clean, Sh3dWriteOptions::default()),
            ])
            .unwrap(),
        TickResult::Waiting
    );
    clock.set_seconds(1);
    assert_eq!(
        manager
            .tick([
                (dirty_id, &dirty, Sh3dWriteOptions::default()),
                (clean_id, &clean, Sh3dWriteOptions::default()),
            ])
            .unwrap(),
        TickResult::Queued { dirty: 1, clean: 1 }
    );
    let events = manager.flush().unwrap();
    let saved_path = events
        .iter()
        .find_map(|event| match event {
            RecoveryEvent::Saved { home_id, path } if *home_id == dirty_id => Some(path.clone()),
            _ => None,
        })
        .unwrap();
    assert_eq!(
        saved_path.file_name().unwrap(),
        "collision-House.sh3d.recovered"
    );
    assert_eq!(names.lock().unwrap().as_slice(), &[dirty.name.clone()]);
    assert_eq!(maximum_active.load(Ordering::Acquire), 1);
    assert!(locks.held_paths().contains(&saved_path));
    assert_eq!(
        read_home(File::open(&saved_path).unwrap())
            .unwrap()
            .home
            .name,
        dirty.name
    );

    // Java uses a strict `> 30000` comparison after the completed save.
    clock.set_seconds(31);
    assert_eq!(
        manager
            .tick([(dirty_id, &dirty, Sh3dWriteOptions::default())])
            .unwrap(),
        TickResult::Throttled
    );
    clock.set_seconds(32);
    dirty.modified = false;
    assert_eq!(
        manager
            .tick([(dirty_id, &dirty, Sh3dWriteOptions::default())])
            .unwrap(),
        TickResult::Queued { dirty: 0, clean: 1 }
    );
    assert!(manager.flush().unwrap().iter().any(|event| {
        matches!(event, RecoveryEvent::Deleted { home_id, path } if *home_id == dirty_id && path == &saved_path)
    }));
    assert!(!saved_path.exists());
    assert!(!locks.held_paths().contains(&saved_path));

    clock.set_seconds(64);
    dirty.modified = true;
    manager
        .tick([(dirty_id, &dirty, Sh3dWriteOptions::default())])
        .unwrap();
    let second_path = manager
        .flush()
        .unwrap()
        .into_iter()
        .find_map(|event| match event {
            RecoveryEvent::Saved { path, .. } => Some(path),
            _ => None,
        })
        .unwrap();
    manager.close_home(dirty_id).unwrap();
    assert!(manager.flush().unwrap().iter().any(|event| {
        matches!(event, RecoveryEvent::Deleted { home_id, path } if *home_id == dirty_id && path == &second_path)
    }));
    assert!(!second_path.exists());
}

enum ScriptedOutcome {
    Interrupted,
    NotEnoughSpace(u64),
    Recorder,
}

struct ScriptedWriter(Mutex<VecDeque<ScriptedOutcome>>);

impl RecoveryWriter for ScriptedWriter {
    fn write(
        &self,
        path: &Path,
        _home: &Home,
        _options: &Sh3dWriteOptions,
    ) -> Result<(), Sh3dError> {
        match self.0.lock().unwrap().pop_front().unwrap() {
            ScriptedOutcome::Interrupted => Err(Sh3dError::Interrupted),
            ScriptedOutcome::NotEnoughSpace(missing_bytes) => Err(Sh3dError::NotEnoughSpace {
                path: path.to_owned(),
                missing_bytes,
            }),
            ScriptedOutcome::Recorder => Err(Sh3dError::Io(std::io::Error::other("failed"))),
        }
    }
}

#[test]
fn interrupted_and_failed_recorder_operations_have_distinct_throttle_semantics() {
    let temporary = TempDir::new().unwrap();
    let clock = Arc::new(ManualClock::default());
    let paths = Arc::new(TestPaths::new(temporary.path().join("recovery"), ["home"]));
    let locks = Arc::new(TestLocks::default());
    let writer = Arc::new(ScriptedWriter(Mutex::new(VecDeque::from([
        ScriptedOutcome::Interrupted,
        ScriptedOutcome::NotEnoughSpace(42),
        ScriptedOutcome::Recorder,
    ]))));
    let (mut manager, _) = AutoRecoveryManager::with_dependencies(
        Duration::from_secs(1),
        dependencies(Arc::clone(&clock), paths, locks, writer),
    )
    .unwrap();
    let id = manager.register_home();
    let mut home = Home::new(250.0);
    home.modified = true;

    clock.set_seconds(1);
    manager
        .tick([(id, &home, Sh3dWriteOptions::default())])
        .unwrap();
    assert!(matches!(
        manager.flush().unwrap().as_slice(),
        [RecoveryEvent::Interrupted { home_id, .. }] if *home_id == id
    ));
    clock.set_seconds(2);
    assert_eq!(
        manager
            .tick([(id, &home, Sh3dWriteOptions::default())])
            .unwrap(),
        TickResult::Throttled
    );

    clock.set_seconds(32);
    manager
        .tick([(id, &home, Sh3dWriteOptions::default())])
        .unwrap();
    assert!(matches!(
        manager.flush().unwrap().as_slice(),
        [RecoveryEvent::Failed {
            home_id,
            kind: RecoveryFailureKind::NotEnoughSpace { missing_bytes: 42 },
            ..
        }] if *home_id == id
    ));
    // A recorder failure doesn't advance Java's last-auto-save timestamp.
    clock.set_seconds(33);
    manager
        .tick([(id, &home, Sh3dWriteOptions::default())])
        .unwrap();
    assert!(matches!(
        manager.flush().unwrap().as_slice(),
        [RecoveryEvent::Failed {
            home_id,
            kind: RecoveryFailureKind::Recorder,
            ..
        }] if *home_id == id
    ));
}

fn write_recovered(path: &Path, name: Option<String>, modified_seconds: u64) {
    let mut home = Home::new(250.0);
    home.name = name;
    save_sh3d(path, &home, &Sh3dWriteOptions::default()).unwrap();
    File::options()
        .write(true)
        .open(path)
        .unwrap()
        .set_times(
            FileTimes::new()
                .set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(modified_seconds)),
        )
        .unwrap();
}

#[test]
fn startup_scan_sorts_skips_locks_and_renames_unreadable_files() {
    let temporary = TempDir::new().unwrap();
    let folder = temporary.path().join("recovery");
    fs::create_dir(&folder).unwrap();
    let older = folder.join("older.recovered");
    let newer = folder.join("newer.recovered");
    let locked = folder.join("locked.recovered");
    let same_name = folder.join("same.recovered");
    let invalid = folder.join("bad.recovered");
    write_recovered(&older, Some("older.sh3d".to_owned()), 10);
    write_recovered(&newer, Some("newer.sh3d".to_owned()), 20);
    write_recovered(&locked, Some("locked.sh3d".to_owned()), 30);
    write_recovered(
        &same_name,
        Some(same_name.to_string_lossy().into_owned()),
        40,
    );
    fs::write(&invalid, b"not a home").unwrap();

    let clock = Arc::new(ManualClock::default());
    let paths = Arc::new(TestPaths::new(folder.clone(), []));
    let locks = Arc::new(TestLocks::default());
    locks.make_inaccessible(locked.clone());
    let (manager, startup) = AutoRecoveryManager::with_dependencies(
        Duration::ZERO,
        dependencies(clock, paths, locks, Arc::new(AtomicXmlFirstRecoveryWriter)),
    )
    .unwrap();
    assert_eq!(
        startup
            .recovered_homes
            .iter()
            .map(|recovered| recovered.recovery_path.file_name().unwrap())
            .collect::<Vec<_>>(),
        ["newer.recovered", "older.recovered"]
    );
    assert_eq!(startup.issues.len(), 1);
    assert_eq!(startup.issues[0].path, invalid);
    assert_eq!(
        startup.issues[0].unrecoverable_path.file_name().unwrap(),
        "bad.unrecoverable"
    );
    assert!(!invalid.exists());
    assert!(startup.issues[0].unrecoverable_path.exists());
    assert!(locked.exists());
    delete_recovered_file(&newer).unwrap();
    assert!(!newer.exists());
    drop(manager);
}

#[test]
fn production_file_lock_is_held_until_guard_drop() {
    let temporary = TempDir::new().unwrap();
    let path = temporary.path().join("locked.recovered");
    fs::write(&path, b"lock me").unwrap();
    let provider = FsRecoveryLockProvider;
    let guard = provider.lock_saved(&path).unwrap();
    assert!(provider.is_locked_or_inaccessible(&path));
    drop(guard);
    assert!(!provider.is_locked_or_inaccessible(&path));
}

#[test]
fn recovery_snapshot_round_trip_preserves_terrain_and_drawing_set() {
    let temporary = TempDir::new().unwrap();
    let clock = Arc::new(ManualClock::default());
    let paths = Arc::new(TestPaths::new(
        temporary.path().join("recovery"),
        ["terrain"],
    ));
    let locks = Arc::new(TestLocks::default());
    let (mut manager, _) = AutoRecoveryManager::with_dependencies(
        Duration::from_secs(1),
        dependencies(
            Arc::clone(&clock),
            paths,
            locks,
            Arc::new(AtomicXmlFirstRecoveryWriter),
        ),
    )
    .unwrap();
    let id = manager.register_home();
    let mut home = Home::default();
    home.modified = true;
    home.site = Some(Site::default());
    let mut terrain = Terrain::default();
    terrain.existing.points.push(SurveyPoint {
        id: "point-1".into(),
        position: ElevatedPoint::new(10.0, 20.0, 30.0),
        code: "BM<&\"".into(),
        enabled: true,
        source: None,
    });
    terrain.existing.contours.push(Contour {
        id: "contour-1".into(),
        elevation: 25.0,
        path: PlanPath::polyline(vec![
            PlanPoint::new(0.0, 0.0),
            PlanPoint::new(1000.0, 100.0),
        ]),
        enabled: true,
        source: None,
    });
    terrain.grading.push(GradingControl {
        id: "pad-1".into(),
        name: "Pad".into(),
        enabled: true,
        kind: GradingKind::Pad {
            boundary: vec![
                PlanPoint::new(0.0, 0.0),
                PlanPoint::new(500.0, 0.0),
                PlanPoint::new(500.0, 500.0),
            ],
            surface: GradeSurface::Flat { elevation: 40.0 },
            excavate: true,
        },
    });
    terrain.grading.push(GradingControl {
        id: "retaining-wall-1".into(),
        name: "Wall".into(),
        enabled: true,
        kind: GradingKind::RetainingWall(RetainingWall {
            path: PlanPath::polyline(vec![
                PlanPoint::new(0.0, 600.0),
                PlanPoint::new(1000.0, 600.0),
            ]),
            thickness: 20.0,
            retained_side: Side::Left,
            top: Profile::constant(120.0),
            base: Profile::constant(-20.0),
            high_ground: Profile::constant(80.0),
            low_ground: Profile::constant(10.0),
            color: Some(0xff80_6040),
            cap: None,
        }),
    });
    terrain.imports.push(SurveyImportRecord {
        id: "import-1".into(),
        file_name: "survey \"<&.csv".into(),
        format: SurveyFormat::Csv,
        settings: Default::default(),
        content: "code,x,y,z\n\"<&\",1,2,3\n\"quoted\",4,5,6\n".into(),
    });
    home.terrain = Some(terrain.clone());
    let mut drawings = DrawingSet::default();
    drawings.title_block.project = "Grading <&\n\"Issue\"".into();
    drawings
        .views
        .push(DrawingView::new("Site plan", DrawingViewKind::SitePlan));
    home.drawing_set = Some(drawings.clone());

    clock.set_seconds(1);
    manager
        .tick([(id, &home, Sh3dWriteOptions::default())])
        .unwrap();
    let recovery_path = manager
        .flush()
        .unwrap()
        .into_iter()
        .find_map(|event| match event {
            RecoveryEvent::Saved { path, .. } => Some(path),
            _ => None,
        })
        .unwrap();
    let recovered = read_home(File::open(recovery_path).unwrap()).unwrap().home;
    assert_eq!(recovered.terrain, Some(terrain));
    assert_eq!(recovered.drawing_set, Some(drawings));
}

#[test]
fn constants_and_rules_are_pinned_to_java_source() {
    let source = fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join(
        "../../../sweethome3d-code-r9047-trunk/SweetHome3D/src/com/eteks/sweethome3d/io/AutoRecoveryManager.java",
    ))
    .unwrap();
    for fragment in [
        "MINIMUM_DELAY_BETWEEN_AUTO_SAVE_OPERATIONS = 30000",
        "RECOVERED_FILE_EXTENSION = \".recovered\"",
        "UNRECOVERABLE_FILE_EXTENSION = \".unrecoverable\"",
        "Executors.newSingleThreadExecutor",
        "System.currentTimeMillis() - lastAutoSaveTime > MINIMUM_DELAY_BETWEEN_AUTO_SAVE_OPERATIONS",
        "if (autoSavedHome.isModified())",
        "UUID.randomUUID() + \"-\" + homeFile + RECOVERED_FILE_EXTENSION",
        "freeLockedFile(autoSavedHomeFile)",
    ] {
        assert!(source.contains(fragment), "missing Java rule {fragment:?}");
    }
}
