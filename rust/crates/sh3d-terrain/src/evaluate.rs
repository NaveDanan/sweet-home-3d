//! Evaluates the authored Terrain into Existing and Proposed surfaces.
use std::sync::Arc;

use geo::MultiPolygon;
use sh3d_core::ObjectId;
use sh3d_core::terrain::{
    ElevatedPoint, GradeSurface, GradingControl, GradingKind, PlanPoint, Profile,
    ProfileInterpolation, SketchPoint, SurveyDatum, Terrain, TerrainSource, TerrainStep,
    TerrainTarget,
};

use crate::issue::{IssueCode, TerrainIssue, sort_issues};
use crate::polygon;
use crate::surface::{Surface, TerrainMesh};
use crate::tin::{HardRegion, TinBuilder, VertexKind, clip_mesh};
use crate::wall::{PathGeometry, RetainingWallGeometry, Strip, elevate};

/// A complete, deterministic evaluation of one Terrain state.
#[derive(Debug, Clone)]
pub struct TerrainEvaluation {
    /// Identifies the inputs that shaped this geometry (not display flags).
    pub source_hash: u64,
    pub existing: Option<Arc<Surface>>,
    pub proposed: Option<Arc<Surface>>,
    pub issues: Vec<TerrainIssue>,
    /// Rings (exteriors and holes) of the union of enabled grade limits.
    pub disturbed: Vec<Vec<PlanPoint>>,
    pub retaining_walls: Vec<RetainingWallGeometry>,
    pub paths: Vec<PathGeometry>,
    /// Display-only ground cutouts of pads marked `excavate`.
    pub excavations: Vec<Vec<PlanPoint>>,
}

impl TerrainEvaluation {
    pub fn surface(&self, target: TerrainTarget) -> Option<&Arc<Surface>> {
        match target {
            TerrainTarget::Existing => self.existing.as_ref(),
            TerrainTarget::Proposed => self.proposed.as_ref(),
        }
    }
    pub fn has_errors(&self) -> bool {
        self.issues.iter().any(TerrainIssue::is_error)
    }
}

struct HashWriter(u64);

impl std::io::Write for HashWriter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        for b in buf {
            self.0 = (self.0 ^ u64::from(*b)).wrapping_mul(0x0100_0000_01b3);
        }
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Stable FNV-1a hash of the geometry-shaping inputs (not display flags).
///
/// Memoized by value: repeated calls for an unchanged terrain cost an
/// equality comparison rather than a re-serialization, so per-frame callers
/// (request keys, plan display lists) stay cheap for large surveys.
pub fn source_hash(terrain: &Terrain) -> u64 {
    if let Some(hash) = HASH_MEMO.lock().ok().and_then(|memo| {
        memo.iter()
            .find(|(k, _)| k.matches(terrain))
            .map(|(_, h)| *h)
    }) {
        return hash;
    }
    let mut writer = HashWriter(0xcbf2_9ce4_8422_2325);
    let _ = serde_json::to_writer(
        &mut writer,
        &(
            &terrain.datum,
            &terrain.existing,
            &terrain.grading,
            terrain.display.geometry_tolerance_cm,
        ),
    );
    let hash = writer.0;
    if let Ok(mut memo) = HASH_MEMO.lock() {
        memo.insert(0, (GeometryInputs::of(terrain), hash));
        memo.truncate(4);
    }
    hash
}

/// The authored inputs that shape terrain geometry, compared by value.
struct GeometryInputs {
    datum: SurveyDatum,
    existing: TerrainSource,
    grading: Vec<GradingControl>,
    tolerance_bits: u64,
}

impl GeometryInputs {
    fn of(terrain: &Terrain) -> Self {
        Self {
            datum: terrain.datum.clone(),
            existing: terrain.existing.clone(),
            grading: terrain.grading.clone(),
            tolerance_bits: terrain.display.geometry_tolerance_cm.to_bits(),
        }
    }
    fn matches(&self, terrain: &Terrain) -> bool {
        self.tolerance_bits == terrain.display.geometry_tolerance_cm.to_bits()
            && self.datum == terrain.datum
            && self.grading == terrain.grading
            && self.existing == terrain.existing
    }
}

static HASH_MEMO: std::sync::Mutex<Vec<(GeometryInputs, u64)>> = std::sync::Mutex::new(Vec::new());

struct CacheEntry {
    hash: u64,
    evaluation: Arc<TerrainEvaluation>,
}

static CACHE: std::sync::Mutex<Vec<CacheEntry>> = std::sync::Mutex::new(Vec::new());
/// One entry per terrain id; sized so that concurrent evaluations of other
/// terrains (as in parallel tests) do not evict a terrain's last valid result.
const LAST_VALID_CAPACITY: usize = 16;
static LAST_VALID: std::sync::Mutex<Vec<(ObjectId, Arc<TerrainEvaluation>)>> =
    std::sync::Mutex::new(Vec::new());

/// Shared memoized evaluation so the plan, 3D projection and exports reuse
/// one result per terrain state.
pub fn evaluate_cached(terrain: &Terrain) -> Arc<TerrainEvaluation> {
    evaluate_cached_cancellable(terrain, &|| false)
        .expect("evaluation without cancellation completes")
}

/// The evaluation if it is already cached, without computing it.
pub fn cached_evaluation(terrain: &Terrain) -> Option<Arc<TerrainEvaluation>> {
    let hash = source_hash(terrain);
    CACHE
        .lock()
        .ok()?
        .iter()
        .find(|e| e.hash == hash)
        .map(|e| Arc::clone(&e.evaluation))
}

/// Like [`evaluate_cached`], but abandons the computation (returning `None`
/// and caching nothing) once `is_cancelled` reports a superseded request.
pub fn evaluate_cached_cancellable(
    terrain: &Terrain,
    is_cancelled: &dyn Fn() -> bool,
) -> Option<Arc<TerrainEvaluation>> {
    if let Some(hit) = cached_evaluation(terrain) {
        return Some(hit);
    }
    let hash = source_hash(terrain);
    let evaluation = Arc::new(evaluate_cancellable(terrain, is_cancelled)?);
    if let Ok(mut cache) = CACHE.lock() {
        cache.retain(|e| e.hash != hash);
        cache.insert(
            0,
            CacheEntry {
                hash,
                evaluation: Arc::clone(&evaluation),
            },
        );
        cache.truncate(6);
    }
    if evaluation.proposed.is_some() {
        if let Ok(mut last) = LAST_VALID.lock() {
            last.retain(|(id, _)| id != &terrain.id);
            last.insert(0, (terrain.id.clone(), Arc::clone(&evaluation)));
            last.truncate(LAST_VALID_CAPACITY);
        }
    }
    Some(evaluation)
}

/// The most recent evaluation of this terrain whose Proposed surface was
/// valid, for presenting a stale-but-valid result while edits have errors.
pub fn last_valid_evaluation(terrain: &Terrain) -> Option<Arc<TerrainEvaluation>> {
    LAST_VALID
        .lock()
        .ok()?
        .iter()
        .find(|(id, _)| id == &terrain.id)
        .map(|(_, e)| Arc::clone(e))
}

/// The cut/fill comparison region: the authored analysis region, or else the
/// enabled grade limits (outside them Proposed equals Existing).
pub fn analysis_region(terrain: &Terrain) -> Vec<Vec<PlanPoint>> {
    if let Some(region) = &terrain.analysis.region {
        return vec![region.clone()];
    }
    terrain
        .grading
        .iter()
        .filter(|c| c.enabled)
        .filter_map(|c| match &c.kind {
            GradingKind::GradeLimit { boundary } => Some(boundary.clone()),
            _ => None,
        })
        .collect()
}

pub fn evaluate(terrain: &Terrain) -> TerrainEvaluation {
    evaluate_cancellable(terrain, &|| false).expect("evaluation without cancellation completes")
}

/// Returns `None` when `is_cancelled` reports a superseded request.
pub fn evaluate_cancellable(
    terrain: &Terrain,
    is_cancelled: &dyn Fn() -> bool,
) -> Option<TerrainEvaluation> {
    let tolerance = terrain.display.geometry_tolerance_cm.max(0.01);
    let mut issues = Vec::new();
    let mut controls: Vec<_> = terrain.grading.iter().filter(|c| c.enabled).collect();
    controls.sort_by(|a, b| a.id.cmp(&b.id));

    let retaining_walls: Vec<_> = controls
        .iter()
        .filter_map(|c| match &c.kind {
            GradingKind::RetainingWall(w) => Some((c, w)),
            _ => None,
        })
        .filter_map(|(c, w)| {
            let geometry = RetainingWallGeometry::new(c.id.clone(), w, tolerance);
            if geometry.is_none() {
                issues.push(
                    TerrainIssue::error(
                        IssueCode::DegenerateGeometry,
                        "A retaining wall needs a path of two points and a positive thickness.",
                    )
                    .with_objects([c.id.clone()]),
                );
            }
            geometry
        })
        .collect();
    let paths: Vec<_> = controls
        .iter()
        .filter_map(|c| match &c.kind {
            GradingKind::Path(p) => PathGeometry::new(c.id.clone(), p, tolerance),
            _ => None,
        })
        .collect();
    let excavations = controls
        .iter()
        .filter_map(|c| match &c.kind {
            GradingKind::Pad {
                boundary,
                excavate: true,
                ..
            } => Some(boundary.clone()),
            _ => None,
        })
        .collect();

    let existing = match build_existing(&terrain.existing, tolerance) {
        Ok((surface, warnings)) => {
            issues.extend(warnings);
            Some(Arc::new(surface))
        }
        Err(errors) => {
            issues.extend(errors);
            None
        }
    };
    if is_cancelled() {
        return None;
    }
    let mut disturbed = Vec::new();
    let proposed = match &existing {
        None => {
            if controls
                .iter()
                .any(|c| !matches!(c.kind, GradingKind::GradeLimit { .. }))
            {
                issues.push(TerrainIssue::error(
                    IssueCode::IncompatibleConstraints,
                    "Proposed terrain can't be built until the Existing terrain is valid.",
                ));
            }
            None
        }
        Some(existing) => {
            match build_proposed(&controls, existing, tolerance, &mut disturbed, is_cancelled) {
                Ok(Some((surface, warnings))) => {
                    issues.extend(warnings);
                    Some(Arc::new(surface))
                }
                Ok(None) => Some(Arc::clone(existing)),
                Err(errors) => {
                    issues.extend(errors);
                    None
                }
            }
        }
    };
    if is_cancelled() {
        return None;
    }
    sort_issues(&mut issues);
    Some(TerrainEvaluation {
        source_hash: source_hash(terrain),
        existing,
        proposed,
        issues,
        disturbed,
        retaining_walls,
        paths,
        excavations,
    })
}

fn ring_issue(owner: &ObjectId, what: &str, ring: &[PlanPoint]) -> Option<TerrainIssue> {
    polygon::ring_problem(ring).map(|(problem, at)| {
        let code = if problem.contains("crosses") {
            IssueCode::SelfIntersection
        } else {
            IssueCode::DegenerateGeometry
        };
        let issue = TerrainIssue::error(code, format!("The {what} boundary {problem}."))
            .with_objects([owner.clone()]);
        match at {
            Some(p) => issue.at(p),
            None => issue,
        }
    })
}

fn add_surface_ring(
    builder: &mut TinBuilder,
    owner: &ObjectId,
    ring: &[PlanPoint],
    surface: GradeSurface,
) {
    let pts: Vec<ElevatedPoint> = ring
        .iter()
        .map(|p| ElevatedPoint::new(p.x, p.y, surface.elevation_at(*p)))
        .collect();
    builder.add_polyline(&pts, true, owner);
    builder.add_hard_region(HardRegion {
        ring: ring.to_vec(),
        owner: owner.clone(),
        elevation: Box::new(move |p| surface.elevation_at(p)),
    });
}

/// Adds a no-ground strip with distinct high and low ground edges.
fn add_step(
    builder: &mut TinBuilder,
    owner: &ObjectId,
    step: &TerrainStep,
    tolerance: f64,
    issues: &mut Vec<TerrainIssue>,
) -> Option<Strip> {
    if !step.high.is_valid() || !step.low.is_valid() || !(step.width > 0.0) {
        issues.push(
            TerrainIssue::error(
                IssueCode::DegenerateGeometry,
                "A terrain step needs valid high and low profiles and a positive width.",
            )
            .with_objects([owner.clone()]),
        );
        return None;
    }
    let Some(strip) = Strip::new(&step.path, step.width, tolerance, &[&step.high, &step.low])
    else {
        issues.push(
            TerrainIssue::error(
                IssueCode::DegenerateGeometry,
                "A terrain step needs a path with at least two points.",
            )
            .with_objects([owner.clone()]),
        );
        return None;
    };
    add_strip(
        builder,
        owner,
        &strip,
        step.high_side,
        &strip.elevations(&step.high),
        &strip.elevations(&step.low),
        issues,
    );
    Some(strip)
}

fn add_strip(
    builder: &mut TinBuilder,
    owner: &ObjectId,
    strip: &Strip,
    high_side: sh3d_core::terrain::Side,
    high: &[f64],
    low: &[f64],
    issues: &mut Vec<TerrainIssue>,
) {
    if let Some(i) = high.iter().zip(low).position(|(h, l)| h < l) {
        issues.push(
            TerrainIssue::warning(
                IssueCode::IncompatibleConstraints,
                "The high side of a step is lower than its low side here.",
            )
            .with_objects([owner.clone()])
            .at(strip.centerline[i]),
        );
    }
    let high_edge = elevate(strip.side(high_side), high);
    let low_edge = elevate(strip.side(high_side.opposite()), low);
    builder.add_polyline(&high_edge, false, owner);
    builder.add_polyline(&low_edge, false, owner);
    builder.add_polyline(&[high_edge[0], low_edge[0]], false, owner);
    let (high_end, low_end) = (high_edge[high_edge.len() - 1], low_edge[low_edge.len() - 1]);
    builder.add_polyline(&[high_end, low_end], false, owner);
    builder.add_hole(strip.footprint());
}

/// Chord length used to sample bent sketch links in plan.
const SKETCH_SAMPLE_CM: f64 = 25.0;

/// Points along a straight plan line between `a` and `b` carrying the
/// profile's elevation at their horizontal station.
pub fn sample_sketch_link(a: PlanPoint, b: PlanPoint, profile: &Profile) -> Vec<ElevatedPoint> {
    let run = a.distance(b);
    let straight =
        profile.interpolation == ProfileInterpolation::Linear && profile.stations.len() <= 2;
    let segments = if straight {
        1
    } else {
        ((run / SKETCH_SAMPLE_CM).ceil() as usize).clamp(8, 64)
    };
    let mut stations: Vec<f64> = (0..=segments).map(|i| i as f64 / segments as f64).collect();
    if run > 0.0 {
        stations.extend(
            profile
                .stations
                .iter()
                .map(|p| (p.station / run).clamp(0.0, 1.0)),
        );
    }
    stations.sort_by(f64::total_cmp);
    stations.dedup_by(|a, b| (*a - *b).abs() < 1e-9);
    stations
        .into_iter()
        .map(|t| {
            let z = profile.elevation_at(t * run).unwrap_or(0.0);
            ElevatedPoint::new(a.x + (b.x - a.x) * t, a.y + (b.y - a.y) * t, z)
        })
        .collect()
}

/// Adds sketched elevation points and links. When the sketch is the only
/// ground data it is extended to cover the computation extent and the ring to
/// clip the result with is returned.
fn add_sketch(
    builder: &mut TinBuilder,
    src: &TerrainSource,
    issues: &mut Vec<TerrainIssue>,
) -> Option<Vec<PlanPoint>> {
    let sketch = &src.sketch;
    let points: Vec<&SketchPoint> = sketch.active_points().collect();
    for p in &points {
        builder.add_point(p.position, p.elevation, &p.id, VertexKind::Survey);
    }
    let mut spine_samples: Vec<ElevatedPoint> = points
        .iter()
        .map(|p| ElevatedPoint::new(p.position.x, p.position.y, p.elevation))
        .collect();
    for link in sketch.active_links() {
        let Some((a, b, profile)) = sketch.link_profile(link) else {
            issues.push(
                TerrainIssue::warning(
                    IssueCode::DegenerateGeometry,
                    "An elevation link between coincident points was ignored.",
                )
                .with_objects([link.id.clone()]),
            );
            continue;
        };
        let samples = sample_sketch_link(a, b, &profile);
        builder.add_polyline(&samples, false, &link.id);
        spine_samples.extend(samples.iter().skip(1).take(samples.len().saturating_sub(2)));
    }
    if !src.is_sketch_only() || points.is_empty() {
        return None;
    }
    let ring = match &src.extent {
        Some(ring) if polygon::ring_problem(ring).is_none() => ring.clone(),
        Some(_) => return None,
        None => {
            let (lo, hi) = crate::surface::bounds(&spine_samples)?;
            let margin = (hi.x - lo.x).max(hi.y - lo.y).max(500.0);
            vec![
                PlanPoint::new(lo.x - margin, lo.y - margin),
                PlanPoint::new(hi.x + margin, lo.y - margin),
                PlanPoint::new(hi.x + margin, hi.y + margin),
                PlanPoint::new(lo.x - margin, hi.y + margin),
            ]
        }
    };
    let owner = ObjectId::explicit("sketch-extent");
    let cover = cover_ring(&ring);
    // Extension guides are inferred ground outside the sketch. They must not
    // cross or overrule the user's points, links, or curve controls inside it.
    let (lo, hi) = crate::surface::bounds(&spine_samples)?;
    let protected = vec![
        PlanPoint::new(lo.x - 1.0, lo.y - 1.0),
        PlanPoint::new(hi.x + 1.0, lo.y - 1.0),
        PlanPoint::new(hi.x + 1.0, hi.y + 1.0),
        PlanPoint::new(lo.x - 1.0, hi.y + 1.0),
    ];
    let (min_height, max_height) = spine_samples
        .iter()
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), p| {
            (lo.min(p.z), hi.max(p.z))
        });
    match SketchFit::of(&points) {
        SketchFit::Plane {
            origin,
            slope_x,
            slope_y,
        } => {
            let elevation =
                |p: PlanPoint| origin.z + slope_x * (p.x - origin.x) + slope_y * (p.y - origin.y);
            let mut corners = Vec::new();
            for i in 0..cover.len() {
                let a = cover[i];
                let b = cover[(i + 1) % cover.len()];
                let za = elevation(a);
                let zb = elevation(b);
                let mut stations = vec![0.0];
                if (zb - za).abs() > 1e-9 {
                    for height in [min_height, max_height] {
                        let t = (height - za) / (zb - za);
                        if t > 0.0 && t < 1.0 {
                            stations.push(t);
                        }
                    }
                }
                stations.sort_by(f64::total_cmp);
                stations.dedup();
                for t in stations {
                    let p = PlanPoint::new(a.x + t * (b.x - a.x), a.y + t * (b.y - a.y));
                    corners.push(ElevatedPoint::new(
                        p.x,
                        p.y,
                        elevation(p).clamp(min_height, max_height),
                    ));
                }
            }
            add_sketch_extension(builder, &corners, true, &protected, &owner);
            // Keep the fitted grade where it is supported by authored heights,
            // then meet level ground at either end. These cross-site constraints
            // prevent the boundary triangles from flattening the actual slope.
            for height in [min_height, max_height] {
                let mut crossings = Vec::new();
                for i in 0..cover.len() {
                    let a = cover[i];
                    let b = cover[(i + 1) % cover.len()];
                    let za = origin.z + slope_x * (a.x - origin.x) + slope_y * (a.y - origin.y);
                    let zb = origin.z + slope_x * (b.x - origin.x) + slope_y * (b.y - origin.y);
                    if (zb - za).abs() > 1e-9 {
                        let t = (height - za) / (zb - za);
                        if (0.0..=1.0).contains(&t) {
                            crossings.push(ElevatedPoint::new(
                                a.x + t * (b.x - a.x),
                                a.y + t * (b.y - a.y),
                                height,
                            ));
                        }
                    }
                }
                if crossings.len() >= 2 {
                    add_sketch_extension(builder, &crossings[..2], false, &protected, &owner);
                }
            }
        }
        SketchFit::Line { origin, direction } => {
            // Extrude the spine profile perpendicular to the line so the
            // ground is level across the slope. Beyond the endpoints it stays
            // at their heights, even for a very short or nearly aligned sketch.
            let normal = PlanPoint::new(-direction.y, direction.x);
            let reach = cover.iter().map(|p| p.distance(origin)).fold(0.0, f64::max) + 100.0;
            let station =
                |p: PlanPoint| (p.x - origin.x) * direction.x + (p.y - origin.y) * direction.y;
            let mut spine: Vec<(f64, PlanPoint, f64)> = spine_samples
                .iter()
                .map(|p| (station(p.plan()), p.plan(), p.z))
                .collect();
            spine.sort_by(|a, b| a.0.total_cmp(&b.0));
            spine.dedup_by(|a, b| (a.0 - b.0).abs() < 1e-6);
            let (first, last) = (spine[0], spine[spine.len() - 1]);
            let before = (
                first.0 - reach,
                PlanPoint::new(
                    first.1.x - direction.x * reach,
                    first.1.y - direction.y * reach,
                ),
                first.2,
            );
            let after = (
                last.0 + reach,
                PlanPoint::new(
                    last.1.x + direction.x * reach,
                    last.1.y + direction.y * reach,
                ),
                last.2,
            );
            spine.insert(0, before);
            spine.push(after);
            let mut left = Vec::with_capacity(spine.len());
            let mut right = Vec::with_capacity(spine.len());
            for (_, center, z) in &spine {
                let l = ElevatedPoint::new(
                    center.x + normal.x * reach,
                    center.y + normal.y * reach,
                    *z,
                );
                let r = ElevatedPoint::new(
                    center.x - normal.x * reach,
                    center.y - normal.y * reach,
                    *z,
                );
                add_sketch_extension(
                    builder,
                    &[l, ElevatedPoint::new(center.x, center.y, *z), r],
                    false,
                    &protected,
                    &owner,
                );
                left.push(l);
                right.push(r);
            }
            add_sketch_extension(builder, &left, false, &protected, &owner);
            add_sketch_extension(builder, &right, false, &protected, &owner);
        }
    }
    Some(ring)
}

fn add_sketch_extension(
    builder: &mut TinBuilder,
    points: &[ElevatedPoint],
    closed: bool,
    protected: &[PlanPoint],
    owner: &ObjectId,
) {
    let count = if closed {
        points.len()
    } else {
        points.len().saturating_sub(1)
    };
    for index in 0..count {
        let a = points[index];
        let b = points[(index + 1) % points.len()];
        let mut cuts = vec![0.0, 1.0];
        for edge in 0..protected.len() {
            if let Some((t, _)) = polygon::segment_intersection(
                a.plan(),
                b.plan(),
                protected[edge],
                protected[(edge + 1) % protected.len()],
            ) {
                cuts.push(t.clamp(0.0, 1.0));
            }
        }
        cuts.sort_by(f64::total_cmp);
        cuts.dedup_by(|a, b| (*a - *b).abs() < 1e-9);
        let at = |t: f64| {
            ElevatedPoint::new(
                a.x + t * (b.x - a.x),
                a.y + t * (b.y - a.y),
                a.z + t * (b.z - a.z),
            )
        };
        for pair in cuts.windows(2) {
            if !polygon::contains(protected, at((pair[0] + pair[1]) * 0.5).plan()) {
                builder.add_polyline(&[at(pair[0]), at(pair[1])], false, owner);
            }
        }
    }
}

/// The extent's bounding box grown a little so clipping leaves clean edges.
fn cover_ring(ring: &[PlanPoint]) -> Vec<PlanPoint> {
    let (lo, hi) = ring.iter().fold(
        (
            PlanPoint::new(f64::INFINITY, f64::INFINITY),
            PlanPoint::new(f64::NEG_INFINITY, f64::NEG_INFINITY),
        ),
        |(lo, hi), p| {
            (
                PlanPoint::new(lo.x.min(p.x), lo.y.min(p.y)),
                PlanPoint::new(hi.x.max(p.x), hi.y.max(p.y)),
            )
        },
    );
    let margin = (hi.x - lo.x).max(hi.y - lo.y) * 0.01 + 50.0;
    vec![
        PlanPoint::new(lo.x - margin, lo.y - margin),
        PlanPoint::new(hi.x + margin, lo.y - margin),
        PlanPoint::new(hi.x + margin, hi.y + margin),
        PlanPoint::new(lo.x - margin, hi.y + margin),
    ]
}

/// How sketched points extend to ground beyond the points themselves.
enum SketchFit {
    /// Least-squares plane through three or more non-collinear points.
    Plane {
        origin: ElevatedPoint,
        slope_x: f64,
        slope_y: f64,
    },
    /// A narrow sequence of points defines a longitudinal profile, rather than
    /// an ill-conditioned plane with an enormous transverse grade.
    Line {
        origin: PlanPoint,
        direction: PlanPoint,
    },
}

impl SketchFit {
    fn of(points: &[&SketchPoint]) -> Self {
        let n = points.len() as f64;
        let cx = points.iter().map(|p| p.position.x).sum::<f64>() / n;
        let cy = points.iter().map(|p| p.position.y).sum::<f64>() / n;
        let cz = points.iter().map(|p| p.elevation).sum::<f64>() / n;
        let (mut sxx, mut sxy, mut syy, mut sxz, mut syz) = (0.0, 0.0, 0.0, 0.0, 0.0);
        for p in points {
            let (dx, dy, dz) = (p.position.x - cx, p.position.y - cy, p.elevation - cz);
            sxx += dx * dx;
            sxy += dx * dy;
            syy += dy * dy;
            sxz += dx * dz;
            syz += dy * dz;
        }
        let det = sxx * syy - sxy * sxy;
        // Collinear points have no spread perpendicular to their line.
        let spread = sxx + syy;
        // Mouse-placed points rarely lie exactly on a line. A transverse spread
        // below 5% of the run does not supply a reliable cross-site plane.
        if spread > 0.0 && det > 0.0025 * spread * spread {
            return Self::Plane {
                origin: ElevatedPoint::new(cx, cy, cz),
                slope_x: (sxz * syy - syz * sxy) / det,
                slope_y: (syz * sxx - sxz * sxy) / det,
            };
        }
        let origin = PlanPoint::new(cx, cy);
        if spread <= 1e-12 {
            return Self::Line {
                origin,
                direction: PlanPoint::new(1.0, 0.0),
            };
        }
        // Principal axis of the plan spread.
        let direction = if sxx >= syy {
            let len = (sxx * sxx + sxy * sxy).sqrt();
            PlanPoint::new(sxx / len, sxy / len)
        } else {
            let len = (sxy * sxy + syy * syy).sqrt();
            PlanPoint::new(sxy / len, syy / len)
        };
        Self::Line { origin, direction }
    }
}

fn build_existing(
    src: &TerrainSource,
    tolerance: f64,
) -> Result<(Surface, Vec<TerrainIssue>), Vec<TerrainIssue>> {
    let mut builder = TinBuilder::default();
    let mut issues = Vec::new();
    for p in src.points.iter().filter(|p| p.enabled) {
        builder.add_point(p.position.plan(), p.position.z, &p.id, VertexKind::Survey);
    }
    for c in src.contours.iter().filter(|c| c.enabled) {
        let pts = crate::path::approximate(&c.path, tolerance);
        if pts.len() < 2 || !c.elevation.is_finite() {
            issues.push(
                TerrainIssue::warning(
                    IssueCode::DegenerateGeometry,
                    "A contour with fewer than two distinct points was ignored.",
                )
                .with_objects([c.id.clone()]),
            );
            continue;
        }
        let pts: Vec<_> = pts
            .iter()
            .map(|p| ElevatedPoint::new(p.x, p.y, c.elevation))
            .collect();
        builder.add_polyline(&pts, c.path.closed && pts.len() > 2, &c.id);
    }
    for line in src.breaklines.iter().filter(|l| l.enabled) {
        if line.points.len() < 2 {
            issues.push(
                TerrainIssue::warning(
                    IssueCode::DegenerateGeometry,
                    "A breakline with fewer than two points was ignored.",
                )
                .with_objects([line.id.clone()]),
            );
            continue;
        }
        builder.add_polyline(&line.points, false, &line.id);
    }
    for region in src.regions.iter().filter(|r| r.enabled) {
        if let Some(issue) = ring_issue(&region.id, "elevation region", &region.boundary) {
            issues.push(issue);
            continue;
        }
        add_surface_ring(&mut builder, &region.id, &region.boundary, region.surface);
    }
    for step in src.steps.iter().filter(|s| s.enabled) {
        add_step(&mut builder, &step.id, &step.step, tolerance, &mut issues);
    }
    let sketch_ring = add_sketch(&mut builder, src, &mut issues);
    let extent = match &src.extent {
        Some(ring) => {
            if let Some(issue) = ring_issue(
                &ObjectId::explicit("terrain-extent"),
                "terrain extent",
                ring,
            ) {
                issues.push(issue);
                None
            } else {
                Some(MultiPolygon(vec![polygon::to_geo(ring)]))
            }
        }
        None => sketch_ring.map(|ring| MultiPolygon(vec![polygon::to_geo(&ring)])),
    };
    if issues.iter().any(TerrainIssue::is_error) {
        builder.issues.extend(issues);
        return Err(builder.issues);
    }
    if src.is_empty() {
        return Err(vec![TerrainIssue::error(
            IssueCode::InsufficientCoverage,
            "The terrain has no survey data yet. Import survey points, add contours or place elevation points.",
        )]);
    }
    let (mut mesh, mut warnings) = builder.build(None).map_err(|mut e| {
        e.extend(issues.clone());
        e
    })?;
    if let Some(extent) = extent {
        mesh = TerrainMesh::welded(clip_mesh(&mesh, &extent, true));
        if mesh.triangles.is_empty() {
            return Err(vec![TerrainIssue::error(
                IssueCode::InsufficientCoverage,
                "No survey data lies inside the terrain extent.",
            )]);
        }
    }
    warnings.extend(issues);
    Ok((Surface::from_mesh(mesh), warnings))
}

/// `Ok(None)` means there is nothing to grade: Proposed equals Existing.
fn build_proposed(
    controls: &[&sh3d_core::terrain::GradingControl],
    existing: &Surface,
    tolerance: f64,
    disturbed: &mut Vec<Vec<PlanPoint>>,
    is_cancelled: &dyn Fn() -> bool,
) -> Result<Option<(Surface, Vec<TerrainIssue>)>, Vec<TerrainIssue>> {
    let mut issues = Vec::new();
    let mut limits = Vec::new();
    let mut limit_ids = Vec::new();
    for c in controls {
        if let GradingKind::GradeLimit { boundary } = &c.kind {
            match ring_issue(&c.id, "grade limit", boundary) {
                Some(issue) => issues.push(issue),
                None => {
                    limits.push(boundary.clone());
                    limit_ids.push(c.id.clone());
                }
            }
        }
    }
    let modifiers: Vec<_> = controls
        .iter()
        .filter(|c| !matches!(c.kind, GradingKind::GradeLimit { .. }))
        .collect();
    if modifiers.is_empty() {
        let region = polygon::union_all(&limits);
        *disturbed = polygon::all_rings(&region);
        return if issues.is_empty() {
            Ok(None)
        } else {
            Err(issues)
        };
    }
    if limits.is_empty() {
        for c in &modifiers {
            issues.push(
                TerrainIssue::error(
                    IssueCode::OutsideGradeLimit,
                    format!("{} isn't inside a grade limit. Add a grade limit around the area it may regrade.", c.display_name()),
                )
                .with_objects([c.id.clone()]),
            );
        }
        return Err(issues);
    }
    let region = polygon::union_all(&limits);
    *disturbed = polygon::all_rings(&region);
    let mut builder = TinBuilder::default();

    // Tie each Grade Limit boundary to Existing terrain, including every point
    // where it crosses an Existing triangle edge so both sides match exactly.
    let boundary_owner = limit_ids[0].clone();
    for ring in polygon::all_rings(&region) {
        let mut tied = Vec::new();
        for i in 0..ring.len() {
            let (a, c) = (ring[i], ring[(i + 1) % ring.len()]);
            let mut cuts = vec![0.0];
            let lo = PlanPoint::new(a.x.min(c.x), a.y.min(c.y));
            let hi = PlanPoint::new(a.x.max(c.x), a.y.max(c.y));
            for t in existing.triangles_in(lo, hi) {
                let tri = existing.mesh().triangle(t);
                for k in 0..3 {
                    if let Some((s, _)) =
                        polygon::segment_intersection(a, c, tri[k].plan(), tri[(k + 1) % 3].plan())
                    {
                        if s > 1e-9 && s < 1.0 - 1e-9 {
                            cuts.push(s);
                        }
                    }
                }
            }
            cuts.sort_by(f64::total_cmp);
            cuts.dedup_by(|x, y| (*x - *y).abs() * a.distance(c) < 1e-4);
            for s in cuts {
                let p = polygon::lerp(a, c, s);
                match existing.sample(p) {
                    Some(z) => tied.push(ElevatedPoint::new(p.x, p.y, z)),
                    None => {
                        issues.push(
                            TerrainIssue::error(
                                IssueCode::OutsideCoverage,
                                "A grade limit extends beyond the surveyed Existing terrain. Keep it inside the survey coverage.",
                            )
                            .with_objects(limit_ids.iter().cloned())
                            .at(p),
                        );
                        return Err(issues);
                    }
                }
            }
        }
        builder.add_polyline(&tied, true, &boundary_owner);
    }
    if is_cancelled() {
        return Err(Vec::new());
    }

    for control in &modifiers {
        let outside = |p: &PlanPoint| !polygon::multi_contains(&region, *p);
        let check = |points: &[PlanPoint], issues: &mut Vec<TerrainIssue>| {
            if let Some(p) = points.iter().find(|p| outside(p)) {
                issues.push(
                    TerrainIssue::error(
                        IssueCode::OutsideGradeLimit,
                        format!("{} extends outside the grade limits. Enlarge a grade limit or move it.", control.display_name()),
                    )
                    .with_objects([control.id.clone()])
                    .at(*p),
                );
                false
            } else {
                true
            }
        };
        match &control.kind {
            GradingKind::GradeLimit { .. } => {}
            GradingKind::Pad {
                boundary, surface, ..
            } => {
                if let Some(issue) = ring_issue(&control.id, "pad", boundary) {
                    issues.push(issue);
                } else if !surface.is_valid() {
                    issues.push(
                        TerrainIssue::error(IssueCode::NonFinite, "The pad elevation isn't valid.")
                            .with_objects([control.id.clone()]),
                    );
                } else if check(boundary, &mut issues) {
                    add_surface_ring(&mut builder, &control.id, boundary, *surface);
                }
            }
            GradingKind::Contour { elevation, path } => {
                let pts = crate::path::approximate(path, tolerance);
                if pts.len() >= 2 && check(&pts, &mut issues) {
                    let pts: Vec<_> = pts
                        .iter()
                        .map(|p| ElevatedPoint::new(p.x, p.y, *elevation))
                        .collect();
                    builder.add_polyline(&pts, path.closed && pts.len() > 2, &control.id);
                }
            }
            GradingKind::Path(grade_path) => {
                if !grade_path.profile.is_valid() {
                    issues.push(
                        TerrainIssue::error(
                            IssueCode::DegenerateGeometry,
                            "The path profile needs increasing stations with elevations.",
                        )
                        .with_objects([control.id.clone()]),
                    );
                    continue;
                }
                let Some(geometry) = PathGeometry::new(control.id.clone(), grade_path, tolerance)
                else {
                    issues.push(TerrainIssue::error(IssueCode::DegenerateGeometry, "A path needs at least two distinct points; zero-length paths have no grade.").with_objects([control.id.clone()]));
                    continue;
                };
                if geometry.width > 0.0 {
                    if check(&geometry.strip.left, &mut issues)
                        && check(&geometry.strip.right, &mut issues)
                    {
                        let left = elevate(&geometry.strip.left, &geometry.left_z);
                        let right = elevate(&geometry.strip.right, &geometry.right_z);
                        let center = elevate(&geometry.strip.centerline, &geometry.center_z);
                        builder.add_polyline(&left, false, &control.id);
                        builder.add_polyline(&right, false, &control.id);
                        builder.add_polyline(&center, false, &control.id);
                        for i in [0, left.len() - 1] {
                            builder.add_polyline(
                                &[left[i], center[i], right[i]],
                                false,
                                &control.id,
                            );
                        }
                    }
                } else if check(&geometry.strip.centerline, &mut issues) {
                    builder.add_polyline(
                        &elevate(&geometry.strip.centerline, &geometry.center_z),
                        false,
                        &control.id,
                    );
                }
            }
            GradingKind::Step(step) => {
                if let Some(strip) = Strip::new(&step.path, step.width.max(0.01), tolerance, &[]) {
                    if !(check(&strip.left, &mut issues) && check(&strip.right, &mut issues)) {
                        continue;
                    }
                }
                add_step(&mut builder, &control.id, step, tolerance, &mut issues);
            }
            GradingKind::RetainingWall(wall) => {
                if !(wall.high_ground.is_valid()
                    && wall.low_ground.is_valid()
                    && wall.top.is_valid()
                    && wall.base.is_valid())
                {
                    issues.push(
                        TerrainIssue::error(
                            IssueCode::DegenerateGeometry,
                            "A retaining wall needs valid top, base and ground profiles.",
                        )
                        .with_objects([control.id.clone()]),
                    );
                    continue;
                }
                let Some(strip) = Strip::new(
                    &wall.path,
                    wall.thickness,
                    tolerance,
                    &[&wall.top, &wall.base, &wall.high_ground, &wall.low_ground],
                ) else {
                    continue;
                };
                if !(wall.thickness > 0.0)
                    || !(check(&strip.left, &mut issues) && check(&strip.right, &mut issues))
                {
                    continue;
                }
                let high = strip.elevations(&wall.high_ground);
                let low = strip.elevations(&wall.low_ground);
                let top = strip.elevations(&wall.top);
                if let Some(i) = high.iter().zip(&top).position(|(h, t)| h > &(t + 0.1)) {
                    issues.push(
                        TerrainIssue::warning(
                            IssueCode::IncompatibleConstraints,
                            "Retained ground is higher than the wall top here.",
                        )
                        .with_objects([control.id.clone()])
                        .at(strip.centerline[i]),
                    );
                }
                add_strip(
                    &mut builder,
                    &control.id,
                    &strip,
                    wall.retained_side,
                    &high,
                    &low,
                    &mut issues,
                );
            }
        }
    }
    if issues.iter().any(TerrainIssue::is_error) {
        builder.issues.extend(issues);
        return Err(builder.issues);
    }
    if is_cancelled() {
        return Err(Vec::new());
    }
    let (inside, mut warnings) = builder.build(Some(&region))?;
    let mut triangles = clip_mesh(existing.mesh(), &region, false);
    triangles.extend((0..inside.triangles.len()).map(|i| inside.triangle(i)));
    warnings.extend(issues);
    Ok(Some((
        Surface::from_mesh(TerrainMesh::welded(triangles)),
        warnings,
    )))
}
