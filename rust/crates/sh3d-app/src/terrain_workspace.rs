//! Egui-free coordination helpers for the desktop terrain workspace.

use sh3d_catalog::PreferenceLengthUnit;
use sh3d_core::ObjectId;
use sh3d_core::Site;
use sh3d_core::terrain::{
    ElevationSketch, GradePath, GradeSurface, GradingControl, GradingKind, ImportSettings,
    PlanPath, PlanPoint, PlaneGrade, Profile, RetainingWall, Side, SketchBend, SketchLink,
    SurveyDatum, SurveyFormat, Terrain, TerrainStep, WallCap,
};
use sh3d_render::{PrimitiveSource, move_terrain_plan_handle, translate_terrain_plan_object};
use sh3d_terrain::import::{ImportPreview, detect_format, detect_settings, preview};
use sh3d_terrain::{TerrainEvaluation, evaluate_cached, evaluate_cached_cancellable, source_hash};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::Instant;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DefaultGradingControlKind {
    GradeLimit,
    FlatPad,
    SlopedPad,
    Contour,
    GradeLine,
    Path,
    Step,
    RetainingWall,
}

impl DefaultGradingControlKind {
    pub const ALL: [(Self, &'static str); 8] = [
        (Self::GradeLimit, "Grade limit"),
        (Self::FlatPad, "Flat pad"),
        (Self::SlopedPad, "Sloped pad"),
        (Self::Contour, "Proposed contour"),
        (Self::GradeLine, "Grade line"),
        (Self::Path, "Driveway / path"),
        (Self::Step, "Terrain step"),
        (Self::RetainingWall, "Retaining wall"),
    ];
}

/// Adds a sensible control at `center`. If the modifier isn't wholly inside
/// an enabled grade limit, an enclosing limit with a 3 m margin is added first.
/// The caller can commit the returned Terrain once so both additions share one
/// undo entry.
pub fn add_default_control_with_limit(
    terrain: &mut Terrain,
    kind: DefaultGradingControlKind,
    center: PlanPoint,
    elevation: f64,
) -> GradingControl {
    let square = |half: f64| {
        vec![
            PlanPoint::new(center.x - half, center.y - half),
            PlanPoint::new(center.x + half, center.y - half),
            PlanPoint::new(center.x + half, center.y + half),
            PlanPoint::new(center.x - half, center.y + half),
        ]
    };
    let line = || {
        PlanPath::polyline(vec![
            PlanPoint::new(center.x - 300.0, center.y),
            PlanPoint::new(center.x + 300.0, center.y),
        ])
    };
    let control = GradingControl::new(match kind {
        DefaultGradingControlKind::GradeLimit => GradingKind::GradeLimit {
            boundary: square(500.0),
        },
        DefaultGradingControlKind::FlatPad => GradingKind::Pad {
            boundary: square(250.0),
            surface: GradeSurface::Flat { elevation },
            excavate: false,
        },
        DefaultGradingControlKind::SlopedPad => GradingKind::Pad {
            boundary: square(250.0),
            surface: GradeSurface::Plane(PlaneGrade {
                anchor: center,
                anchor_elevation: elevation,
                downhill_direction: 0.0,
                grade: 0.02,
            }),
            excavate: false,
        },
        DefaultGradingControlKind::Contour => GradingKind::Contour {
            elevation,
            path: line(),
        },
        DefaultGradingControlKind::GradeLine => GradingKind::Path(GradePath {
            centerline: line(),
            profile: Profile::constant(elevation),
            width: 0.0,
            crossfall: 0.0,
            color: None,
        }),
        DefaultGradingControlKind::Path => GradingKind::Path(GradePath {
            centerline: line(),
            profile: Profile::linear(elevation, elevation - 12.0, 600.0),
            width: 300.0,
            crossfall: 0.02,
            color: None,
        }),
        DefaultGradingControlKind::Step => GradingKind::Step(TerrainStep {
            path: line(),
            high_side: Side::Left,
            high: Profile::constant(elevation + 50.0),
            low: Profile::constant(elevation),
            width: 10.0,
        }),
        DefaultGradingControlKind::RetainingWall => GradingKind::RetainingWall(RetainingWall {
            path: line(),
            thickness: 20.0,
            retained_side: Side::Left,
            top: Profile::constant(elevation + 120.0),
            base: Profile::constant(elevation - 30.0),
            high_ground: Profile::constant(elevation + 80.0),
            low_ground: Profile::constant(elevation),
            color: Some(0xFF8A_8178),
            cap: Some(WallCap {
                width: 25.0,
                height: 5.0,
            }),
        }),
    });
    if kind != DefaultGradingControlKind::GradeLimit
        && !control_inside_grade_limit(terrain, &control)
    {
        let (min, max) = control_bounds(&control).unwrap_or((center, center));
        terrain.grading.push(GradingControl {
            id: sh3d_core::ObjectId::generated("grade-limit"),
            name: "Automatic grade limit".into(),
            enabled: true,
            kind: GradingKind::GradeLimit {
                boundary: vec![
                    PlanPoint::new(min.x - 300.0, min.y - 300.0),
                    PlanPoint::new(max.x + 300.0, min.y - 300.0),
                    PlanPoint::new(max.x + 300.0, max.y + 300.0),
                    PlanPoint::new(min.x - 300.0, max.y + 300.0),
                ],
            },
        });
    }
    terrain.grading.push(control.clone());
    control
}

pub fn control_inside_grade_limit(terrain: &Terrain, control: &GradingControl) -> bool {
    let points = control_points(control);
    !points.is_empty()
        && terrain.grading.iter().any(|candidate| {
            candidate.enabled
                && matches!(
                    &candidate.kind,
                    GradingKind::GradeLimit { boundary }
                        if points
                            .iter()
                            .all(|point| sh3d_terrain::polygon::contains(boundary, *point))
                )
        })
}

fn control_bounds(control: &GradingControl) -> Option<(PlanPoint, PlanPoint)> {
    let points = control_points(control);
    let first = *points.first()?;
    Some(
        points
            .iter()
            .copied()
            .fold((first, first), |(min, max), point| {
                (
                    PlanPoint::new(min.x.min(point.x), min.y.min(point.y)),
                    PlanPoint::new(max.x.max(point.x), max.y.max(point.y)),
                )
            }),
    )
}

fn control_points(control: &GradingControl) -> Vec<PlanPoint> {
    match &control.kind {
        GradingKind::GradeLimit { boundary } | GradingKind::Pad { boundary, .. } => {
            boundary.clone()
        }
        GradingKind::Contour { path, .. } => path.points.clone(),
        GradingKind::Path(path) => path.centerline.points.clone(),
        GradingKind::Step(step) => step.path.points.clone(),
        GradingKind::RetainingWall(wall) => wall.path.points.clone(),
    }
}

/// Model centimetres represented by one configured display unit and its label.
pub fn display_length_unit(unit: PreferenceLengthUnit) -> (f64, &'static str) {
    match unit {
        PreferenceLengthUnit::Millimeter => (0.1, "mm"),
        PreferenceLengthUnit::Centimeter => (1.0, "cm"),
        PreferenceLengthUnit::Meter => (100.0, "m"),
        PreferenceLengthUnit::FootDecimals => (30.48, "ft"),
        _ => (2.54, "in"),
    }
}

pub fn detect_survey_settings(file_name: &str, content: &str) -> (SurveyFormat, ImportSettings) {
    let format = detect_format(file_name, content);
    (format, detect_settings(format, content))
}

pub fn preview_detected_survey(
    file_name: &str,
    content: &str,
    datum: &SurveyDatum,
    target: Option<&Terrain>,
) -> Result<ImportPreview, sh3d_terrain::TerrainIssue> {
    let (format, settings) = detect_survey_settings(file_name, content);
    preview(file_name, content, format, &settings, datum, target)
}

struct EvaluationRequest {
    generation: u64,
    hash: u64,
    terrain: Terrain,
}

struct EvaluationResult {
    generation: u64,
    hash: u64,
    terrain: Terrain,
    evaluation: Arc<TerrainEvaluation>,
}

/// One background terrain worker. Requests are coalesced before evaluation,
/// and [`Self::poll`] publishes only the latest generation matching the model.
pub struct BackgroundTerrainEvaluator {
    sender: Sender<EvaluationRequest>,
    receiver: Receiver<EvaluationResult>,
    latest_generation: Arc<AtomicU64>,
    latest_requested_hash: Option<u64>,
    accepted: Option<Arc<TerrainEvaluation>>,
    accepted_terrain: Option<Terrain>,
    pending: bool,
    inline_changed: bool,
}

impl Default for BackgroundTerrainEvaluator {
    fn default() -> Self {
        Self::new(None)
    }
}

impl BackgroundTerrainEvaluator {
    fn new(started_sender: Option<Sender<(u64, u64)>>) -> Self {
        let (request_sender, request_receiver) = mpsc::channel::<EvaluationRequest>();
        let (result_sender, result_receiver) = mpsc::channel::<EvaluationResult>();
        let latest_generation = Arc::new(AtomicU64::new(0));
        let worker_generation = Arc::clone(&latest_generation);
        thread::Builder::new()
            .name("terrain-evaluator".into())
            .spawn(move || {
                while let Ok(mut request) = request_receiver.recv() {
                    while let Ok(newer) = request_receiver.try_recv() {
                        request = newer;
                    }
                    if let Some(sender) = &started_sender {
                        let _ = sender.send((request.generation, request.hash));
                    }
                    let started = Instant::now();
                    let evaluation = evaluate_cached_cancellable(&request.terrain, &|| {
                        worker_generation.load(Ordering::Acquire) != request.generation
                    });
                    let elapsed_ms = started.elapsed().as_secs_f64() * 1_000.0;
                    let Some(evaluation) = evaluation else {
                        eprintln!(
                            "[terrain] cancelled source {:016x} after {:.1} ms",
                            request.hash, elapsed_ms
                        );
                        continue;
                    };
                    if worker_generation.load(Ordering::Acquire) != request.generation {
                        continue;
                    }
                    eprintln!(
                        "[terrain] evaluated source {:016x} in {:.1} ms",
                        request.hash, elapsed_ms
                    );
                    if result_sender
                        .send(EvaluationResult {
                            generation: request.generation,
                            hash: request.hash,
                            terrain: request.terrain,
                            evaluation,
                        })
                        .is_err()
                    {
                        break;
                    }
                }
            })
            .expect("terrain evaluation worker should start");
        Self {
            sender: request_sender,
            receiver: result_receiver,
            latest_generation,
            latest_requested_hash: None,
            accepted: None,
            accepted_terrain: None,
            pending: false,
            inline_changed: false,
        }
    }
    pub fn request(&mut self, terrain: &Terrain, force: bool) {
        let hash = source_hash(terrain);
        if !force && self.latest_requested_hash == Some(hash) {
            return;
        }
        let generation = self.latest_generation.fetch_add(1, Ordering::AcqRel) + 1;
        self.latest_requested_hash = Some(hash);
        // Small elevation sketches evaluate in a few milliseconds. Accept them
        // in the input frame, without a worker/poll delay. Surveys and grading
        // retain the cancellable background path.
        if terrain.existing.is_sketch_only()
            && terrain.grading.is_empty()
            && terrain.existing.sketch.points.len() <= 16
            && terrain.existing.sketch.links.len() <= 16
        {
            self.accepted = Some(evaluate_cached(terrain));
            self.accepted_terrain = Some(terrain.clone());
            self.pending = false;
            self.inline_changed = true;
            return;
        }
        self.pending = true;
        let _ = self.sender.send(EvaluationRequest {
            generation,
            hash,
            terrain: terrain.clone(),
        });
    }

    pub fn poll(&mut self, current_hash: Option<u64>) -> bool {
        let mut changed = std::mem::take(&mut self.inline_changed);
        while let Ok(result) = self.receiver.try_recv() {
            if evaluation_result_is_current(
                result.hash,
                current_hash,
                result.generation,
                self.latest_generation.load(Ordering::Acquire),
            ) {
                self.accepted = Some(result.evaluation);
                self.accepted_terrain = Some(result.terrain);
                self.pending = false;
                changed = true;
            }
        }
        changed
    }

    pub fn current(&self, terrain: &Terrain) -> Option<Arc<TerrainEvaluation>> {
        self.accepted
            .as_ref()
            .filter(|evaluation| evaluation.source_hash == source_hash(terrain))
            .cloned()
    }

    pub fn is_pending(&self) -> bool {
        self.pending
    }

    pub fn has_accepted(&self) -> bool {
        self.accepted.is_some()
    }

    pub fn accepted_terrain(&self) -> Option<&Terrain> {
        self.accepted_terrain.as_ref()
    }
}

fn evaluation_result_is_current(
    result_hash: u64,
    current_hash: Option<u64>,
    result_generation: u64,
    latest_generation: u64,
) -> bool {
    current_hash == Some(result_hash) && result_generation == latest_generation
}

#[derive(Debug, Clone, PartialEq)]
pub enum TerrainDragOperation {
    MoveHandle {
        source: PrimitiveSource,
        index: usize,
    },
    TranslateObject {
        source: PrimitiveSource,
        press: PlanPoint,
    },
}

pub fn preview_terrain_drag(
    before: &Terrain,
    operation: &TerrainDragOperation,
    position: PlanPoint,
) -> Option<Terrain> {
    match operation {
        TerrainDragOperation::MoveHandle { source, index } => {
            move_terrain_plan_handle(before, source, *index, position)
        }
        TerrainDragOperation::TranslateObject { source, press } => translate_terrain_plan_object(
            before,
            source,
            position.x - press.x,
            position.y - press.y,
        ),
    }
}

/// Short display name of a sketch point: `P1`, `P2`, … in placement order.
pub fn sketch_point_label(sketch: &ElevationSketch, id: &ObjectId) -> String {
    sketch
        .points
        .iter()
        .position(|point| &point.id == id)
        .map_or_else(|| id.to_string(), |index| format!("P{}", index + 1))
}

/// Places an elevation point on the plan. The first point becomes the zero
/// reference and each later point is linked to the previous one. While the
/// terrain is defined by the sketch alone, its extent follows the Site so the
/// sketched ground covers the whole lot.
pub fn place_sketch_point(
    terrain: &mut Terrain,
    site: Option<&Site>,
    position: PlanPoint,
    elevation: f64,
) -> ObjectId {
    let id = terrain.existing.sketch.add_point(position, elevation);
    sync_sketch_extent(terrain, site);
    id
}

pub fn sync_sketch_extent(terrain: &mut Terrain, site: Option<&Site>) {
    if let Some(site) = site
        && terrain.existing.is_sketch_only()
    {
        terrain.existing.extent = Some(
            site.corners()
                .iter()
                .map(|corner| PlanPoint::new(f64::from(corner.x), f64::from(corner.y)))
                .collect(),
        );
    }
}

/// The run/rise triangle shown in the elevation link profile editor.
///
/// Stations run left to right from the link's start point to its end point.
/// Elevations are relative to the sketch reference; the view adds headroom so
/// a flat link still has a visible height.
#[derive(Debug, Clone, PartialEq)]
pub struct LinkProfileView {
    pub run_cm: f64,
    pub start_elevation: f64,
    pub end_elevation: f64,
    pub bend: Option<SketchBend>,
    pub profile: Profile,
}

impl LinkProfileView {
    pub const CURVE_SAMPLES: usize = 48;

    pub fn new(sketch: &ElevationSketch, link: &SketchLink) -> Option<Self> {
        let (start, end, profile) = sketch.link_profile(link)?;
        let start_point = sketch.point(&link.start)?;
        let end_point = sketch.point(&link.end)?;
        Some(Self {
            run_cm: start.distance(end),
            start_elevation: start_point.elevation,
            end_elevation: end_point.elevation,
            bend: link.bend,
            profile,
        })
    }

    pub fn rise_cm(&self) -> f64 {
        self.end_elevation - self.start_elevation
    }

    /// Average grade as a rise/run ratio, `None` for a zero run.
    pub fn grade(&self) -> Option<f64> {
        (self.run_cm > 1e-6).then(|| self.rise_cm() / self.run_cm)
    }

    /// Lowest and highest elevation shown, padded so the triangle never collapses.
    pub fn elevation_range(&self) -> (f64, f64) {
        let mut low = self.start_elevation.min(self.end_elevation);
        let mut high = self.start_elevation.max(self.end_elevation);
        if let Some(bend) = self.bend {
            low = low.min(bend.elevation);
            high = high.max(bend.elevation);
        }
        let span = (high - low).max(self.run_cm * 0.25).max(50.0);
        let padding = span * 0.2;
        let center = (low + high) * 0.5;
        (center - span * 0.5 - padding, center + span * 0.5 + padding)
    }

    /// Maps a station fraction and elevation to unit coordinates: `u` runs
    /// left to right, `v` bottom to top.
    pub fn to_unit(&self, station: f64, elevation: f64) -> (f64, f64) {
        let (low, high) = self.elevation_range();
        (station, (elevation - low) / (high - low))
    }

    /// Inverse of [`Self::to_unit`], clamped to a legal bend.
    pub fn bend_from_unit(&self, u: f64, v: f64) -> SketchBend {
        let (low, high) = self.elevation_range();
        SketchBend {
            station: u,
            elevation: low + v.clamp(0.0, 1.0) * (high - low),
        }
        .clamped()
    }

    /// Ground profile sampled along the run as `(station, elevation)` pairs.
    pub fn curve(&self) -> Vec<(f64, f64)> {
        (0..=Self::CURVE_SAMPLES)
            .filter_map(|index| {
                let station = index as f64 / Self::CURVE_SAMPLES as f64;
                let elevation = self.profile.elevation_at(station * self.run_cm)?;
                Some((station, elevation))
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sh3d_command::TerrainController;
    use sh3d_core::Home;
    use sh3d_core::terrain::{ElevatedPoint, SurveyPoint};
    use sh3d_render::PlanItemKind;
    use sh3d_terrain::cached_evaluation;
    use sh3d_undo::ContextUndoHistory;
    use std::time::Duration;

    #[test]
    fn small_sketch_preview_is_ready_in_the_input_frame() {
        let mut terrain = Terrain::default();
        terrain
            .existing
            .sketch
            .add_point(PlanPoint::new(0.0, 0.0), 0.0);
        terrain
            .existing
            .sketch
            .add_point(PlanPoint::new(1000.0, 0.0), -300.0);
        let mut evaluator = BackgroundTerrainEvaluator::default();
        evaluator.request(&terrain, false);
        assert!(!evaluator.is_pending());
        assert!(evaluator.current(&terrain).is_some());
        assert!(evaluator.poll(Some(source_hash(&terrain))));
        assert!(!evaluator.poll(Some(source_hash(&terrain))));
        terrain.existing.sketch.points[1].elevation = -100.0;
        evaluator.request(&terrain, false);
        let current = evaluator.current(&terrain).unwrap();
        assert!(
            (current
                .existing
                .as_ref()
                .unwrap()
                .sample(PlanPoint::new(1000.0, 0.0))
                .unwrap()
                + 100.0)
                .abs()
                < 0.1
        );
    }

    #[test]
    fn terrain_default_modifier_and_automatic_grade_limit_commit_together() {
        let mut home = Home::default();
        let mut terrain = Terrain::default();
        let control = add_default_control_with_limit(
            &mut terrain,
            DefaultGradingControlKind::FlatPad,
            PlanPoint::new(100.0, 200.0),
            35.0,
        );
        let mut history = ContextUndoHistory::new();

        TerrainController::apply(&mut home, &mut history, Some(terrain), "Add Flat Pad").unwrap();

        let terrain = home.terrain.as_ref().unwrap();
        assert_eq!(history.past_len(), 1);
        assert_eq!(terrain.grading.len(), 2);
        assert!(matches!(
            terrain.grading[0].kind,
            GradingKind::GradeLimit { .. }
        ));
        assert_eq!(terrain.grading[1].id, control.id);
        assert!(control_inside_grade_limit(terrain, &control));
    }

    #[test]
    fn terrain_configured_unit_conversion_uses_model_centimetres() {
        assert_eq!(display_length_unit(PreferenceLengthUnit::Millimeter).0, 0.1);
        assert_eq!(display_length_unit(PreferenceLengthUnit::Meter).0, 100.0);
        assert_eq!(
            display_length_unit(PreferenceLengthUnit::FootDecimals).0,
            30.48
        );
    }

    #[test]
    fn terrain_detected_import_settings_survive_record_round_trip() {
        let content = "easting,northing,elevation,code\n10,20,106.5,GROUND\n";
        let datum = SurveyDatum {
            reference_elevation_cm: 10_600.0,
            ..SurveyDatum::default()
        };
        let (format, settings) = detect_survey_settings("survey.csv", content);
        let imported = preview_detected_survey("survey.csv", content, &datum, None).unwrap();

        assert_eq!(format, SurveyFormat::Csv);
        assert_eq!(imported.record.settings, settings);
        assert_eq!(imported.record.content, content);
        assert!((imported.source.points[0].position.z - 50.0).abs() < 0.1);
    }

    #[test]
    fn terrain_stale_background_evaluation_is_rejected() {
        assert!(!evaluation_result_is_current(10, Some(11), 4, 4));
        assert!(!evaluation_result_is_current(10, Some(10), 3, 4));
        assert!(evaluation_result_is_current(10, Some(10), 4, 4));
    }

    #[test]
    fn terrain_superseded_evaluation_is_cancelled_and_newest_publishes() {
        let (started_sender, started_receiver) = mpsc::channel();
        let mut worker = BackgroundTerrainEvaluator::new(Some(started_sender));
        let mut older = Terrain::default();
        older.existing.points = (0..20_000)
            .map(|index| {
                let x = (index % 200) as f64 * 100.0;
                let y = (index / 200) as f64 * 100.0;
                SurveyPoint {
                    id: format!("cancel-{index}").into(),
                    position: ElevatedPoint::new(x, y, (x + y) * 0.001),
                    code: String::new(),
                    enabled: true,
                    source: None,
                }
            })
            .collect();
        let mut latest = older.clone();
        latest.existing.points.clear();
        latest.display.geometry_tolerance_cm = 3.0;
        assert!(cached_evaluation(&older).is_none());

        let latest_hash = source_hash(&latest);
        worker.request(&older, true);
        let (_, started_hash) = started_receiver
            .recv_timeout(Duration::from_secs(2))
            .expect("the superseded evaluation should start");
        assert_eq!(started_hash, source_hash(&older));
        worker.request(&latest, true);

        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline && !worker.poll(Some(latest_hash)) {
            thread::sleep(Duration::from_millis(5));
        }

        assert!(worker.current(&latest).is_some());
        assert!(
            cached_evaluation(&older).is_none(),
            "a cancelled evaluation must not populate the global cache"
        );
        assert_eq!(
            worker
                .accepted_terrain()
                .unwrap()
                .display
                .geometry_tolerance_cm,
            3.0
        );
        assert!(!worker.is_pending());
    }

    #[test]
    fn terrain_drag_commit_is_single_undo_and_cancel_restores_original() {
        let mut terrain = Terrain::default();
        terrain.grading.push(GradingControl {
            id: "limit".into(),
            name: "Limit".into(),
            enabled: true,
            kind: GradingKind::GradeLimit {
                boundary: vec![
                    PlanPoint::new(0.0, 0.0),
                    PlanPoint::new(100.0, 0.0),
                    PlanPoint::new(100.0, 100.0),
                    PlanPoint::new(0.0, 100.0),
                ],
            },
        });
        let source = PrimitiveSource {
            kind: PlanItemKind::TerrainControl,
            id: "limit".into(),
        };
        let operation = TerrainDragOperation::MoveHandle { source, index: 0 };
        let mut home = Home::default();
        home.terrain = Some(terrain);
        let mut history = ContextUndoHistory::new();
        let before = home.terrain.clone();
        for position in [
            PlanPoint::new(-5.0, -5.0),
            PlanPoint::new(-10.0, -10.0),
            PlanPoint::new(-20.0, -20.0),
        ] {
            home.terrain = preview_terrain_drag(before.as_ref().unwrap(), &operation, position);
        }

        TerrainController::commit_gesture(&mut home, &mut history, before, "Move Terrain").unwrap();
        assert_eq!(history.past_len(), 1);
        let committed = home.terrain.clone();

        home.terrain = preview_terrain_drag(
            committed.as_ref().unwrap(),
            &operation,
            PlanPoint::new(-40.0, -40.0),
        );
        TerrainController::cancel_gesture(&mut home, committed.clone());

        assert_eq!(home.terrain, committed);
        assert_eq!(history.past_len(), 1);
    }

    #[test]
    fn placing_sketch_points_links_them_and_follows_the_site() {
        let site = Site {
            x: 0.0,
            y: 0.0,
            width: 2000.0,
            depth: 1000.0,
            ..Site::default()
        };
        let mut terrain = Terrain::default();
        let first = place_sketch_point(
            &mut terrain,
            Some(&site),
            PlanPoint::new(-500.0, 0.0),
            120.0,
        );
        let second =
            place_sketch_point(&mut terrain, Some(&site), PlanPoint::new(500.0, 0.0), 80.0);

        let sketch = &terrain.existing.sketch;
        assert_eq!(sketch.reference.as_ref(), Some(&first));
        assert_eq!(
            sketch.point(&first).unwrap().elevation,
            0.0,
            "first point is the zero reference"
        );
        assert_eq!(sketch.point(&second).unwrap().elevation, 80.0);
        assert!(sketch.link_between(&first, &second).is_some());
        assert_eq!(sketch_point_label(sketch, &second), "P2");
        let extent = terrain
            .existing
            .extent
            .as_ref()
            .expect("extent follows the site");
        assert_eq!(extent.len(), 4);
        assert!(
            extent
                .iter()
                .any(|p| (p.x + 1000.0).abs() < 1e-3 && (p.y + 500.0).abs() < 1e-3)
        );

        // Survey data makes the extent the user's business again.
        terrain.existing.points.push(SurveyPoint {
            id: "survey".into(),
            position: ElevatedPoint::new(0.0, 0.0, 0.0),
            code: String::new(),
            enabled: true,
            source: None,
        });
        terrain.existing.extent = None;
        sync_sketch_extent(&mut terrain, Some(&site));
        assert!(terrain.existing.extent.is_none());
    }

    #[test]
    fn link_profile_view_maps_bends_between_unit_and_model_space() {
        let mut sketch = ElevationSketch::default();
        let a = sketch.add_point(PlanPoint::new(0.0, 0.0), 0.0);
        let b = sketch.add_point(PlanPoint::new(400.0, 0.0), 100.0);
        let link = sketch.link_between(&a, &b).unwrap().clone();
        let view = LinkProfileView::new(&sketch, &link).unwrap();
        assert_eq!(view.run_cm, 400.0);
        assert_eq!(view.rise_cm(), 100.0);
        assert_eq!(view.grade(), Some(0.25));
        let (low, high) = view.elevation_range();
        assert!(
            low < 0.0 && high > 100.0,
            "range pads both ends: {low}..{high}"
        );

        let (u, v) = view.to_unit(0.5, 50.0);
        let round_trip = view.bend_from_unit(u, v);
        assert!((round_trip.station - 0.5).abs() < 1e-9);
        assert!((round_trip.elevation - 50.0).abs() < 1e-9);
        let clamped = view.bend_from_unit(1.5, 2.0);
        assert_eq!(clamped.station, SketchBend::MAX_STATION);
        assert!((clamped.elevation - high).abs() < 1e-9);

        let straight = view.curve();
        assert_eq!(straight.len(), LinkProfileView::CURVE_SAMPLES + 1);
        assert!((straight[LinkProfileView::CURVE_SAMPLES / 2].1 - 50.0).abs() < 1e-9);

        sketch.link_mut(&link.id).unwrap().bend = Some(SketchBend {
            station: 0.5,
            elevation: 90.0,
        });
        let bent = LinkProfileView::new(&sketch, sketch.link(&link.id).unwrap()).unwrap();
        let curve = bent.curve();
        assert!((curve[LinkProfileView::CURVE_SAMPLES / 2].1 - 90.0).abs() < 1e-6);
        assert!(
            curve.windows(2).all(|w| w[1].1 >= w[0].1 - 1e-9),
            "monotone climb through the bend"
        );
    }

    #[test]
    fn flat_links_still_get_a_visible_profile_height() {
        let mut sketch = ElevationSketch::default();
        let a = sketch.add_point(PlanPoint::new(0.0, 0.0), 0.0);
        let b = sketch.add_point(PlanPoint::new(100.0, 0.0), 0.0);
        let link = sketch.link_between(&a, &b).unwrap();
        let view = LinkProfileView::new(&sketch, link).unwrap();
        let (low, high) = view.elevation_range();
        assert!(high - low >= 50.0);
        assert_eq!(view.grade(), Some(0.0));
    }
}
