//! Desktop coordination for the renderer-neutral OBJ / MTL backend.
//!
//! The source `HomePane` asks whether to export everything only after the
//! destination is chosen, and only when the selection contains something
//! other than cameras and dimension lines.  It also expands selected
//! furniture groups to their leaf pieces before invoking `OBJWriter`.

use std::{
    collections::BTreeSet,
    io::Cursor,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, TryRecvError},
    },
    thread,
};

use sh3d_core::{FurnitureKind, Home, HomePieceOfFurniture, ObjectId};
use sh3d_export::{ObjError, ObjOptions, export_scene_obj, write_obj_bundle};
use sh3d_io::{read_home_xml, write_home_xml};
use sh3d_scene::{
    FurnitureModelOptions, SceneFurnitureModels, SceneGraph, Sh3dArchiveModelResolver,
    project_furniture_models,
};
use thiserror::Error;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ObjExportScope {
    All,
    Selection(BTreeSet<ObjectId>),
}

impl ObjExportScope {
    fn selected_ids(&self) -> Option<BTreeSet<ObjectId>> {
        match self {
            Self::All => None,
            Self::Selection(ids) => Some(ids.clone()),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ObjExportSummary {
    pub(crate) destination: PathBuf,
    pub(crate) material_destination: PathBuf,
    pub(crate) object_count: usize,
    pub(crate) vertex_count: usize,
    pub(crate) triangle_count: usize,
    pub(crate) line_count: usize,
    pub(crate) texture_count: usize,
    pub(crate) warnings: Vec<String>,
}

#[derive(Debug, Error)]
pub(crate) enum DesktopObjError {
    #[error("OBJ destination must use the .obj extension")]
    InvalidExtension,
    #[error("OBJ and MTL destinations must differ from the source home")]
    SourceCollision,
    #[error("OBJ and MTL destinations must be distinct sibling files")]
    BundleCollision,
    #[error(transparent)]
    Export(#[from] ObjError),
}

#[derive(Debug)]
pub(crate) enum ObjExportEvent {
    Complete(ObjExportSummary),
    Cancelled,
    Failed(String),
}

pub(crate) struct ObjExportJob {
    destination: PathBuf,
    receiver: Receiver<ObjExportEvent>,
    cancellation: Arc<AtomicBool>,
}

impl ObjExportJob {
    #[must_use]
    pub(crate) fn destination(&self) -> &Path {
        &self.destination
    }

    pub(crate) fn cancel(&self) {
        self.cancellation.store(true, Ordering::Release);
    }

    #[must_use]
    pub(crate) fn cancellation_requested(&self) -> bool {
        self.cancellation.load(Ordering::Acquire)
    }

    pub(crate) fn try_recv(&self) -> Result<ObjExportEvent, TryRecvError> {
        self.receiver.try_recv()
    }
}

impl Drop for ObjExportJob {
    fn drop(&mut self) {
        self.cancel();
    }
}

struct ObjExportRequest {
    home: Home,
    cached_models: Option<SceneFurnitureModels>,
    source_path: Option<PathBuf>,
    destination: PathBuf,
    scope: ObjExportScope,
    header: String,
}

#[must_use]
pub(crate) fn suggested_obj_name(home: &Home, source_path: Option<&Path>) -> String {
    let source_name = source_path
        .and_then(Path::file_name)
        .or_else(|| home.name.as_deref().map(std::ffi::OsStr::new));
    let stem = source_name
        .and_then(|name| Path::new(name).file_stem())
        .and_then(|name| name.to_str())
        .filter(|name| !name.is_empty())
        .unwrap_or("Untitled");
    format!("{stem}.obj")
}

/// Mirrors `HomePane.showExportToOBJDialog`: a sole camera and a selection
/// containing only dimension lines don't offer the selection export branch.
#[must_use]
pub(crate) fn should_offer_selection_export(home: &Home) -> bool {
    let selected = home.selected_item_ids();
    if selected.is_empty() {
        return false;
    }
    let sole_camera = selected.len() == 1 && is_camera_id(home, &selected[0]);
    let dimension_count = selected
        .iter()
        .filter(|id| home.dimension_lines.iter().any(|line| &line.id == *id))
        .count();
    !sole_camera && dimension_count < selected.len()
}

/// Returns Java's export-selection ID set. Selected furniture groups are
/// replaced by every non-group descendant in depth-first furniture order.
#[must_use]
pub(crate) fn expanded_selection_ids(home: &Home) -> BTreeSet<ObjectId> {
    let mut ids = BTreeSet::new();
    for selected in home.selected_item_ids() {
        if let Some(piece) = find_furniture(&home.furniture, selected) {
            if matches!(piece.kind, FurnitureKind::Group) {
                collect_furniture_leaves(piece, &mut ids);
            } else {
                ids.insert(selected.clone());
            }
        } else {
            ids.insert(selected.clone());
        }
    }
    ids
}

pub(crate) fn start_obj_export(
    home: &Home,
    cached_models: Option<SceneFurnitureModels>,
    source_path: Option<PathBuf>,
    destination: PathBuf,
    scope: ObjExportScope,
    header: String,
) -> Result<ObjExportJob, String> {
    validate_obj_destination(&destination, source_path.as_deref())
        .map_err(|error| error.to_string())?;
    // Home owns non-Send UI listener supports. Java clones on the EDT before
    // starting its worker; XML round-tripping gives this worker the same
    // immutable snapshot without moving listeners across threads.
    let home_xml = write_home_xml(home).map_err(|error| error.to_string())?;
    let cancellation = Arc::new(AtomicBool::new(false));
    let worker_cancellation = Arc::clone(&cancellation);
    let worker_destination = destination.clone();
    let (sender, receiver) = mpsc::channel();
    thread::Builder::new()
        .name("sh3d-obj-export".to_owned())
        .spawn(move || {
            let event = match read_home_xml(Cursor::new(home_xml)) {
                Ok(decoded) => {
                    let request = ObjExportRequest {
                        home: decoded.home,
                        cached_models,
                        source_path,
                        destination: worker_destination,
                        scope,
                        header,
                    };
                    match run_obj_export(request, &worker_cancellation) {
                        Ok(Some(summary)) => ObjExportEvent::Complete(summary),
                        Ok(None) => ObjExportEvent::Cancelled,
                        Err(error) => ObjExportEvent::Failed(error.to_string()),
                    }
                }
                Err(error) => ObjExportEvent::Failed(format!(
                    "couldn't prepare the home snapshot for OBJ export: {error}"
                )),
            };
            let _ = sender.send(event);
        })
        .map_err(|error| error.to_string())?;
    Ok(ObjExportJob {
        destination,
        receiver,
        cancellation,
    })
}

fn run_obj_export(
    request: ObjExportRequest,
    cancellation: &AtomicBool,
) -> Result<Option<ObjExportSummary>, DesktopObjError> {
    validate_obj_destination(&request.destination, request.source_path.as_deref())?;
    if cancellation.load(Ordering::Acquire) {
        return Ok(None);
    }
    let resolver = match request.source_path.as_ref() {
        Some(source) => Sh3dArchiveModelResolver::new(source),
        // An unsaved home still references catalog libraries directly.
        None => Sh3dArchiveModelResolver::external(),
    };
    let models = request.cached_models.unwrap_or_else(|| {
        project_furniture_models(&request.home, &resolver, &FurnitureModelOptions::default())
    });
    if cancellation.load(Ordering::Acquire) {
        return Ok(None);
    }
    let material_destination = material_destination(&request.destination);
    let material_library_name = material_destination
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "home.mtl".to_owned());
    let graph = SceneGraph::from_home(&request.home);
    let environment =
        sh3d_scene::project_environment_3d(&request.home, &graph, &resolver, &Default::default());
    let report = export_scene_obj(
        &graph,
        &models,
        &environment,
        &ObjOptions {
            header: request.header,
            material_library_name,
            selected_ids: request.scope.selected_ids(),
        },
    )?;
    if cancellation.load(Ordering::Acquire) {
        return Ok(None);
    }
    write_obj_bundle(&request.destination, &report)?;
    let mut warnings = report.warnings;
    if report.object_count == 0 {
        warnings
            .push("the requested selection contains no currently supported 3D geometry".to_owned());
    }
    Ok(Some(ObjExportSummary {
        destination: request.destination,
        material_destination,
        object_count: report.object_count,
        vertex_count: report.vertex_count,
        triangle_count: report.triangle_count,
        line_count: report.line_count,
        texture_count: report.textures.len(),
        warnings,
    }))
}

fn validate_obj_destination(
    destination: &Path,
    source_path: Option<&Path>,
) -> Result<(), DesktopObjError> {
    let is_obj = destination
        .extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| extension.eq_ignore_ascii_case("obj"));
    if !is_obj {
        return Err(DesktopObjError::InvalidExtension);
    }
    let material = material_destination(destination);
    if paths_identical(destination, &material) {
        return Err(DesktopObjError::BundleCollision);
    }
    if let Some(source) = source_path
        && (paths_identical(destination, source) || paths_identical(&material, source))
    {
        return Err(DesktopObjError::SourceCollision);
    }
    Ok(())
}

fn material_destination(destination: &Path) -> PathBuf {
    destination.with_extension("mtl")
}

fn paths_identical(left: &Path, right: &Path) -> bool {
    let left = normalized_path(left);
    let right = normalized_path(right);
    #[cfg(windows)]
    {
        left.to_string_lossy()
            .eq_ignore_ascii_case(&right.to_string_lossy())
    }
    #[cfg(not(windows))]
    {
        left == right
    }
}

fn normalized_path(path: &Path) -> PathBuf {
    if let Ok(path) = std::fs::canonicalize(path) {
        return path;
    }
    let file_name = path.file_name();
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    let parent = std::fs::canonicalize(parent).unwrap_or_else(|_| {
        if parent.is_absolute() {
            parent.to_owned()
        } else {
            std::env::current_dir()
                .map(|current| current.join(parent))
                .unwrap_or_else(|_| parent.to_owned())
        }
    });
    file_name.map_or(parent.clone(), |name| parent.join(name))
}

fn is_camera_id(home: &Home, id: &ObjectId) -> bool {
    home.top_camera.id == *id
        || home.observer_camera.id == *id
        || home.stored_cameras.iter().any(|camera| camera.id == *id)
}

fn find_furniture<'a>(
    furniture: &'a [HomePieceOfFurniture],
    id: &ObjectId,
) -> Option<&'a HomePieceOfFurniture> {
    furniture.iter().find_map(|piece| {
        if piece.id == *id {
            Some(piece)
        } else {
            find_furniture(&piece.children, id)
        }
    })
}

fn collect_furniture_leaves(piece: &HomePieceOfFurniture, output: &mut BTreeSet<ObjectId>) {
    for child in &piece.children {
        if matches!(child.kind, FurnitureKind::Group) {
            collect_furniture_leaves(child, output);
        } else {
            output.insert(child.id.clone());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sh3d_core::{DimensionLine, FurnitureKind, Wall};
    use sh3d_io::read_home;
    use std::{fs::File, time::Duration};

    fn source_root() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..")
    }

    fn wall(id: &str) -> Wall {
        Wall {
            id: id.into(),
            properties: Default::default(),
            x_start: 0.0,
            y_start: 0.0,
            x_end: 200.0,
            y_end: 0.0,
            thickness: 7.5,
            height: Some(250.0),
            height_at_end: None,
            arc_extent: None,
            level_id: None,
            wall_at_start_id: None,
            wall_at_end_id: None,
            left_side_color: None,
            left_side_texture: None,
            left_side_shininess: 0.0,
            left_side_baseboard: None,
            right_side_color: None,
            right_side_texture: None,
            right_side_shininess: 0.0,
            right_side_baseboard: None,
            symmetric: false,
            pattern: None,
            top_color: None,
        }
    }

    #[test]
    fn chooser_offer_matches_camera_and_dimension_exclusions() {
        let mut home = Home::default();
        home.set_selected_items(vec![home.top_camera.id.clone()]);
        assert!(!should_offer_selection_export(&home));
        home.dimension_lines.push(DimensionLine {
            id: "dimension".into(),
            properties: Default::default(),
            x_start: 0.0,
            y_start: 0.0,
            x_end: 100.0,
            y_end: 0.0,
            offset: 20.0,
            end_mark_size: 10.0,
            color: None,
            pitch: 0.0,
            elevation_start: 0.0,
            elevation_end: 0.0,
            level_id: None,
            length_style: None,
            visible_in_3d: false,
        });
        home.set_selected_items(vec!["dimension".into()]);
        assert!(!should_offer_selection_export(&home));
        home.walls.push(wall("wall"));
        home.set_selected_items(vec!["dimension".into(), "wall".into()]);
        assert!(should_offer_selection_export(&home));
    }

    #[test]
    fn selected_groups_expand_to_non_group_descendants() {
        let mut group = HomePieceOfFurniture::new("group", "Group", 100.0, 100.0, 100.0);
        group.kind = FurnitureKind::Group;
        let chair = HomePieceOfFurniture::new("chair", "Chair", 40.0, 40.0, 80.0);
        let mut nested = HomePieceOfFurniture::new("nested", "Nested", 50.0, 50.0, 50.0);
        nested.kind = FurnitureKind::Group;
        nested.children.push(HomePieceOfFurniture::new(
            "table", "Table", 80.0, 60.0, 75.0,
        ));
        group.children = vec![chair, nested];
        let mut home = Home::default();
        home.furniture.push(group);
        home.set_selected_items(vec!["group".into()]);
        assert_eq!(
            expanded_selection_ids(&home),
            BTreeSet::from([ObjectId::from("chair"), ObjectId::from("table")])
        );
    }

    #[test]
    fn background_job_writes_obj_and_derived_sibling_mtl() {
        let temporary = tempfile::tempdir().unwrap();
        let destination = temporary.path().join("House.obj");
        let mut home = Home::default();
        home.walls.push(wall("wall"));
        let job = start_obj_export(
            &home,
            Some(SceneFurnitureModels::default()),
            None,
            destination.clone(),
            ObjExportScope::Selection(BTreeSet::from(["wall".into()])),
            "fixed test header".to_owned(),
        )
        .unwrap();
        let event = job.receiver.recv_timeout(Duration::from_secs(10)).unwrap();
        let ObjExportEvent::Complete(summary) = event else {
            panic!("unexpected OBJ event: {event:?}");
        };
        assert_eq!(summary.destination, destination);
        assert_eq!(
            summary.material_destination,
            temporary.path().join("House.mtl")
        );
        assert!(summary.object_count > 0);
        assert!(summary.vertex_count > 0);
        assert!(
            std::fs::read_to_string(&summary.destination)
                .unwrap()
                .contains("mtllib House.mtl")
        );
        assert!(summary.material_destination.is_file());
    }

    #[test]
    fn invalid_extension_and_precancel_never_write_a_bundle() {
        let temporary = tempfile::tempdir().unwrap();
        let invalid = temporary.path().join("House.sh3d");
        assert!(matches!(
            validate_obj_destination(&invalid, None),
            Err(DesktopObjError::InvalidExtension)
        ));
        let source_collision = temporary.path().join("source.obj");
        std::fs::write(&source_collision, b"source").unwrap();
        assert!(matches!(
            validate_obj_destination(&source_collision, Some(&source_collision)),
            Err(DesktopObjError::SourceCollision)
        ));
        let destination = temporary.path().join("cancelled.obj");
        let cancellation = AtomicBool::new(true);
        let outcome = run_obj_export(
            ObjExportRequest {
                home: Home::default(),
                cached_models: Some(SceneFurnitureModels::default()),
                source_path: None,
                destination: destination.clone(),
                scope: ObjExportScope::All,
                header: String::new(),
            },
            &cancellation,
        )
        .unwrap();
        assert!(outcome.is_none());
        assert!(!destination.exists());
        assert!(!destination.with_extension("mtl").exists());
    }

    #[test]
    fn java_obj_action_and_selection_rules_are_source_pinned() {
        let controller = std::fs::read_to_string(source_root().join(
            "sweethome3d-code-r9047-trunk/SweetHome3D/src/com/eteks/sweethome3d/viewcontroller/HomeController.java",
        ))
        .unwrap();
        assert!(
            controller.contains("homeView.setEnabled(HomeView.ActionType.EXPORT_TO_OBJ, true);")
        );
        let pane = std::fs::read_to_string(source_root().join(
            "sweethome3d-code-r9047-trunk/SweetHome3D/src/com/eteks/sweethome3d/swing/HomePane.java",
        ))
        .unwrap();
        assert!(pane.contains(
            "Home.getDimensionLinesSubList(selectedItems).size() < selectedItems.size()"
        ));
        assert!(pane.contains("if (selectable instanceof HomeFurnitureGroup)"));
        assert!(pane.contains(
            "for (HomePieceOfFurniture piece : ((HomeFurnitureGroup)selectable).getAllFurniture())"
        ));
        assert!(pane.contains("if (exportAllToOBJ)"));
        assert!(pane.contains("else if (home.isAllLevelsSelection())"));
        assert!(pane.contains("if (item instanceof HomePieceOfFurniture)"));
        assert!(pane.contains("else if (!(item instanceof DimensionLine))"));
    }

    #[test]
    fn immutable_real_fixture_exports_only_one_wall_to_temporary_files() {
        let source = Path::new(r"C:\Users\naved\OneDrive\Documents\our-new-home-v2.sh3d");
        if !source.is_file() {
            return;
        }
        let bytes_before = std::fs::read(source).unwrap();
        let original = read_home(File::open(source).unwrap()).unwrap().home;
        let wall_id = original.walls.first().unwrap().id.clone();
        let temporary = tempfile::tempdir().unwrap();
        let destination = temporary.path().join("fixture-one-wall.obj");
        let cancellation = AtomicBool::new(false);
        let summary = run_obj_export(
            ObjExportRequest {
                home: original.clone(),
                cached_models: Some(SceneFurnitureModels::default()),
                source_path: Some(source.to_owned()),
                destination: destination.clone(),
                scope: ObjExportScope::Selection(BTreeSet::from([wall_id])),
                header: "read-only fixture gate".to_owned(),
            },
            &cancellation,
        )
        .unwrap()
        .unwrap();
        assert!(summary.object_count > 0);
        assert!(std::fs::metadata(&destination).unwrap().len() < 5 * 1024 * 1024);
        assert!(summary.material_destination.is_file());
        assert_eq!(std::fs::read(source).unwrap(), bytes_before);
        assert_eq!(
            original,
            read_home(File::open(source).unwrap()).unwrap().home
        );
    }
}
