//! Authored terrain: survey sources, datum, and Proposed grading controls.
//!
//! Plan coordinates are model centimetres and elevations are model centimetres
//! relative to the building reference zero, both in `f64` so survey precision
//! survives. Evaluated surfaces, meshes, contours and analysis are derived by
//! `sh3d-terrain` and are never stored here.
use crate::{ObjectId, PropertyValue};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const TERRAIN_SCHEMA_VERSION: u32 = 1;
/// Upper bound for one embedded raw survey source.
pub const MAX_SURVEY_SOURCE_BYTES: usize = 32 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
#[serde(from = "[f64; 2]", into = "[f64; 2]")]
pub struct PlanPoint {
    pub x: f64,
    pub y: f64,
}

impl PlanPoint {
    pub const fn new(x: f64, y: f64) -> Self {
        Self { x, y }
    }
    pub fn is_finite(self) -> bool {
        self.x.is_finite() && self.y.is_finite()
    }
    pub fn distance(self, other: Self) -> f64 {
        (self.x - other.x).hypot(self.y - other.y)
    }
}

impl From<[f64; 2]> for PlanPoint {
    fn from([x, y]: [f64; 2]) -> Self {
        Self { x, y }
    }
}
impl From<PlanPoint> for [f64; 2] {
    fn from(p: PlanPoint) -> Self {
        [p.x, p.y]
    }
}

/// A plan position with a model elevation (cm relative to reference zero).
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
#[serde(from = "[f64; 3]", into = "[f64; 3]")]
pub struct ElevatedPoint {
    pub x: f64,
    pub y: f64,
    pub z: f64,
}

impl ElevatedPoint {
    pub const fn new(x: f64, y: f64, z: f64) -> Self {
        Self { x, y, z }
    }
    pub fn plan(self) -> PlanPoint {
        PlanPoint::new(self.x, self.y)
    }
    pub fn is_finite(self) -> bool {
        self.x.is_finite() && self.y.is_finite() && self.z.is_finite()
    }
}

impl From<[f64; 3]> for ElevatedPoint {
    fn from([x, y, z]: [f64; 3]) -> Self {
        Self { x, y, z }
    }
}
impl From<ElevatedPoint> for [f64; 3] {
    fn from(p: ElevatedPoint) -> Self {
        [p.x, p.y, p.z]
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum LengthUnit {
    Millimetre,
    #[default]
    Centimetre,
    Metre,
    Inch,
    Foot,
    UsSurveyFoot,
}

impl LengthUnit {
    pub const ALL: [Self; 6] = [
        Self::Millimetre,
        Self::Centimetre,
        Self::Metre,
        Self::Inch,
        Self::Foot,
        Self::UsSurveyFoot,
    ];
    pub fn centimetres(self) -> f64 {
        match self {
            Self::Millimetre => 0.1,
            Self::Centimetre => 1.0,
            Self::Metre => 100.0,
            Self::Inch => 2.54,
            Self::Foot => 30.48,
            Self::UsSurveyFoot => 120_000.0 / 3_937.0,
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Millimetre => "Millimetres",
            Self::Centimetre => "Centimetres",
            Self::Metre => "Metres",
            Self::Inch => "Inches",
            Self::Foot => "International feet",
            Self::UsSurveyFoot => "US survey feet",
        }
    }
}

/// How survey easting/northing axes map onto plan axes before rotation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum SurveyAxes {
    /// Easting is plan +X and northing is plan -Y (north is up on screen).
    #[default]
    EastingNorthing,
    /// Survey X/Y already follow plan X/Y.
    PlanXy,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Benchmark {
    pub label: String,
    pub position: PlanPoint,
    /// Absolute elevation in centimetres in the named vertical datum.
    pub absolute_elevation_cm: f64,
}

/// Reversible survey-to-model transform plus vertical datum metadata.
///
/// The transform never reprojects between coordinate systems; the coordinate
/// system name is preserved metadata only.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SurveyDatum {
    pub vertical_datum: String,
    pub coordinate_system: String,
    /// Absolute elevation (cm) of model elevation zero, the building reference zero.
    pub reference_elevation_cm: f64,
    pub benchmark: Option<Benchmark>,
    /// Easting/northing (survey units) that maps to `model_origin`.
    pub survey_origin: [f64; 2],
    pub survey_units: LengthUnit,
    pub axes: SurveyAxes,
    /// Counter-clockwise plan rotation applied after the axis mapping, radians.
    pub rotation: f64,
    pub model_origin: PlanPoint,
}

impl Default for SurveyDatum {
    fn default() -> Self {
        Self {
            vertical_datum: "Local datum".into(),
            coordinate_system: String::new(),
            reference_elevation_cm: 0.0,
            benchmark: None,
            survey_origin: [0.0, 0.0],
            survey_units: LengthUnit::Metre,
            axes: SurveyAxes::EastingNorthing,
            rotation: 0.0,
            model_origin: PlanPoint::default(),
        }
    }
}

impl SurveyDatum {
    pub fn is_valid(&self) -> bool {
        self.reference_elevation_cm.is_finite()
            && self.survey_origin.iter().all(|v| v.is_finite())
            && self.rotation.is_finite()
            && self.model_origin.is_finite()
            && self
                .benchmark
                .as_ref()
                .is_none_or(|b| b.position.is_finite() && b.absolute_elevation_cm.is_finite())
    }
    /// Survey easting/northing/height in `survey_units` to a model point.
    pub fn survey_to_model(&self, easting: f64, northing: f64, height: f64) -> ElevatedPoint {
        let scale = self.survey_units.centimetres();
        let de = (easting - self.survey_origin[0]) * scale;
        let dn = (northing - self.survey_origin[1]) * scale;
        let (u, v) = match self.axes {
            SurveyAxes::EastingNorthing => (de, -dn),
            SurveyAxes::PlanXy => (de, dn),
        };
        let (s, c) = self.rotation.sin_cos();
        ElevatedPoint::new(
            self.model_origin.x + u * c - v * s,
            self.model_origin.y + u * s + v * c,
            height * scale - self.reference_elevation_cm,
        )
    }
    /// Exact inverse of [`Self::survey_to_model`].
    pub fn model_to_survey(&self, point: ElevatedPoint) -> [f64; 3] {
        let scale = self.survey_units.centimetres();
        let dx = point.x - self.model_origin.x;
        let dy = point.y - self.model_origin.y;
        let (s, c) = self.rotation.sin_cos();
        let u = dx * c + dy * s;
        let v = -dx * s + dy * c;
        let (de, dn) = match self.axes {
            SurveyAxes::EastingNorthing => (u, -v),
            SurveyAxes::PlanXy => (u, v),
        };
        [
            self.survey_origin[0] + de / scale,
            self.survey_origin[1] + dn / scale,
            (point.z + self.reference_elevation_cm) / scale,
        ]
    }
    pub fn absolute_elevation_cm(&self, model_elevation_cm: f64) -> f64 {
        model_elevation_cm + self.reference_elevation_cm
    }
    pub fn model_elevation_cm(&self, absolute_elevation_cm: f64) -> f64 {
        absolute_elevation_cm - self.reference_elevation_cm
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(from = "[f64; 2]", into = "[f64; 2]")]
pub struct ProfileStation {
    /// Horizontal distance along the path, centimetres.
    pub station: f64,
    pub elevation: f64,
}

impl From<[f64; 2]> for ProfileStation {
    fn from([station, elevation]: [f64; 2]) -> Self {
        Self { station, elevation }
    }
}
impl From<ProfileStation> for [f64; 2] {
    fn from(p: ProfileStation) -> Self {
        [p.station, p.elevation]
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ProfileInterpolation {
    #[default]
    Linear,
    /// Monotone cubic (Fritsch-Carlson): smooth without overshooting stations.
    Smooth,
}

/// Elevation along a path's horizontal station distance.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Profile {
    pub stations: Vec<ProfileStation>,
    pub interpolation: ProfileInterpolation,
}

impl Profile {
    pub fn constant(elevation: f64) -> Self {
        Self {
            stations: vec![ProfileStation {
                station: 0.0,
                elevation,
            }],
            interpolation: ProfileInterpolation::Linear,
        }
    }
    pub fn linear(start: f64, end: f64, length: f64) -> Self {
        Self {
            stations: vec![
                ProfileStation {
                    station: 0.0,
                    elevation: start,
                },
                ProfileStation {
                    station: length,
                    elevation: end,
                },
            ],
            interpolation: ProfileInterpolation::Linear,
        }
    }
    pub fn is_valid(&self) -> bool {
        !self.stations.is_empty()
            && self
                .stations
                .iter()
                .all(|s| s.station.is_finite() && s.elevation.is_finite())
            && self
                .stations
                .windows(2)
                .all(|w| w[1].station > w[0].station)
    }
    pub fn min_max(&self) -> Option<(f64, f64)> {
        let mut it = self.stations.iter().map(|s| s.elevation);
        let first = it.next()?;
        Some(it.fold((first, first), |(lo, hi), z| (lo.min(z), hi.max(z))))
    }
    /// Station values outside the defined range clamp to the end stations.
    pub fn elevation_at(&self, station: f64) -> Option<f64> {
        let s = &self.stations;
        let first = s.first()?;
        let last = s.last()?;
        if s.len() == 1 || station <= first.station {
            return Some(first.elevation);
        }
        if station >= last.station {
            return Some(last.elevation);
        }
        let i = s
            .partition_point(|p| p.station <= station)
            .saturating_sub(1);
        let (a, b) = (s[i], s[i + 1]);
        let h = b.station - a.station;
        let t = (station - a.station) / h;
        match self.interpolation {
            ProfileInterpolation::Linear => Some(a.elevation + (b.elevation - a.elevation) * t),
            ProfileInterpolation::Smooth => {
                let (ma, mb) = (self.monotone_tangent(i), self.monotone_tangent(i + 1));
                let (t2, t3) = (t * t, t * t * t);
                Some(
                    (2.0 * t3 - 3.0 * t2 + 1.0) * a.elevation
                        + (t3 - 2.0 * t2 + t) * h * ma
                        + (-2.0 * t3 + 3.0 * t2) * b.elevation
                        + (t3 - t2) * h * mb,
                )
            }
        }
    }
    fn secant(&self, i: usize) -> f64 {
        let (a, b) = (self.stations[i], self.stations[i + 1]);
        (b.elevation - a.elevation) / (b.station - a.station)
    }
    fn monotone_tangent(&self, i: usize) -> f64 {
        let n = self.stations.len();
        if i == 0 {
            return self.secant(0);
        }
        if i == n - 1 {
            return self.secant(n - 2);
        }
        let (d0, d1) = (self.secant(i - 1), self.secant(i));
        if d0 * d1 <= 0.0 {
            return 0.0;
        }
        // Weighted harmonic mean keeps every interval monotone.
        let h0 = self.stations[i].station - self.stations[i - 1].station;
        let h1 = self.stations[i + 1].station - self.stations[i].station;
        let (w1, w2) = (2.0 * h1 + h0, h1 + 2.0 * h0);
        (w1 + w2) / (w1 / d0 + w2 / d1)
    }
}

/// A plan path through control points. `smooth` paths are a centripetal
/// Catmull-Rom curve through the points, approximated to the terrain's
/// geometry tolerance by `sh3d-terrain`.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct PlanPath {
    pub points: Vec<PlanPoint>,
    pub closed: bool,
    pub smooth: bool,
}

impl PlanPath {
    pub fn polyline(points: Vec<PlanPoint>) -> Self {
        Self {
            points,
            closed: false,
            smooth: false,
        }
    }
    pub fn is_finite(&self) -> bool {
        self.points.iter().all(|p| p.is_finite())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Side {
    /// Left of the path direction in plan (plan Y grows downward on screen).
    #[default]
    Left,
    Right,
}

impl Side {
    pub fn opposite(self) -> Self {
        match self {
            Self::Left => Self::Right,
            Self::Right => Self::Left,
        }
    }
}

/// A planar grade: the elevation falls by `grade` (rise/run) per centimetre
/// travelled in plan along `downhill_direction` from the anchor.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct PlaneGrade {
    pub anchor: PlanPoint,
    pub anchor_elevation: f64,
    /// Plan direction of steepest descent, radians.
    pub downhill_direction: f64,
    /// Rise over horizontal run; 0.15 is a 15 percent grade.
    pub grade: f64,
}

impl PlaneGrade {
    /// A plane through two plan points with known elevations, falling along the
    /// line between them; the horizontal run must be non-zero.
    pub fn from_points(start: ElevatedPoint, end: ElevatedPoint) -> Option<Self> {
        let run = start.plan().distance(end.plan());
        if !(run > 1e-9) {
            return None;
        }
        let (mut dx, mut dy) = (end.x - start.x, end.y - start.y);
        let mut grade = (start.z - end.z) / run;
        if grade < 0.0 {
            grade = -grade;
            dx = -dx;
            dy = -dy;
        }
        Some(Self {
            anchor: start.plan(),
            anchor_elevation: start.z,
            downhill_direction: dy.atan2(dx),
            grade,
        })
    }
    pub fn elevation_at(&self, p: PlanPoint) -> f64 {
        let (s, c) = self.downhill_direction.sin_cos();
        self.anchor_elevation - self.grade * ((p.x - self.anchor.x) * c + (p.y - self.anchor.y) * s)
    }
    pub fn is_valid(&self) -> bool {
        self.anchor.is_finite()
            && self.anchor_elevation.is_finite()
            && self.downhill_direction.is_finite()
            && self.grade.is_finite()
            && self.grade >= 0.0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum GradeSurface {
    Flat { elevation: f64 },
    Plane(PlaneGrade),
}

impl GradeSurface {
    pub fn elevation_at(&self, p: PlanPoint) -> f64 {
        match self {
            Self::Flat { elevation } => *elevation,
            Self::Plane(plane) => plane.elevation_at(p),
        }
    }
    pub fn is_valid(&self) -> bool {
        match self {
            Self::Flat { elevation } => elevation.is_finite(),
            Self::Plane(plane) => plane.is_valid(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SurveyPoint {
    pub id: ObjectId,
    pub position: ElevatedPoint,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub code: String,
    #[serde(default = "enabled", skip_serializing_if = "is_true")]
    pub enabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<ObjectId>,
}

/// A horizontal curve at one constant elevation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Contour {
    pub id: ObjectId,
    pub elevation: f64,
    pub path: PlanPath,
    #[serde(default = "enabled", skip_serializing_if = "is_true")]
    pub enabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<ObjectId>,
}

/// A variable-elevation line that constrains triangulation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Breakline {
    pub id: ObjectId,
    pub points: Vec<ElevatedPoint>,
    #[serde(default = "enabled", skip_serializing_if = "is_true")]
    pub enabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<ObjectId>,
}

/// A flat area or exact engineered plane authored as part of a terrain.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ElevationRegion {
    pub id: ObjectId,
    pub boundary: Vec<PlanPoint>,
    pub surface: GradeSurface,
    #[serde(default = "enabled", skip_serializing_if = "is_true")]
    pub enabled: bool,
}

/// A vertical ground discontinuity with distinct high and low sides.
///
/// It is represented as a narrow no-ground strip of `width` centimetres so
/// the two ground elevations never share a plan coordinate.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TerrainStep {
    pub path: PlanPath,
    pub high_side: Side,
    pub high: Profile,
    pub low: Profile,
    #[serde(default = "default_step_width")]
    pub width: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SourceStep {
    pub id: ObjectId,
    pub step: TerrainStep,
    #[serde(default = "enabled", skip_serializing_if = "is_true")]
    pub enabled: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ReferenceKind {
    /// Legal or surveyed boundary linework. Never changes the Site Boundary.
    SurveyBoundary,
    #[default]
    Linework,
}

/// Imported linework kept for reference only; it never shapes the ground.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ReferenceLine {
    pub id: ObjectId,
    pub kind: ReferenceKind,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub layer: String,
    pub points: Vec<ElevatedPoint>,
    #[serde(default)]
    pub closed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<ObjectId>,
}

/// An elevation point placed directly on the plan. Elevations are relative to
/// the sketch's reference point, which is always at zero.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SketchPoint {
    pub id: ObjectId,
    pub position: PlanPoint,
    /// Model centimetres above the reference point.
    pub elevation: f64,
    #[serde(default = "enabled", skip_serializing_if = "is_true")]
    pub enabled: bool,
}

/// Where a sketch link's ground profile bends between its two points.
///
/// Drawn as a dot on the hypotenuse of the run/rise triangle: the user drags it
/// left/right to move the bend along the run and up/down to change the ground
/// elevation there. A dot left on the hypotenuse keeps the slope straight.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct SketchBend {
    /// Fraction of the horizontal run from the start point, `0..1`.
    pub station: f64,
    /// Model centimetres above the reference point.
    pub elevation: f64,
}

impl SketchBend {
    pub const MIN_STATION: f64 = 0.02;
    pub const MAX_STATION: f64 = 0.98;
    pub fn clamped(self) -> Self {
        Self {
            station: self.station.clamp(Self::MIN_STATION, Self::MAX_STATION),
            elevation: self.elevation,
        }
    }
    pub fn is_finite(self) -> bool {
        self.station.is_finite() && self.elevation.is_finite()
    }
}

/// A ground profile between two sketch points.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SketchLink {
    pub id: ObjectId,
    pub start: ObjectId,
    pub end: ObjectId,
    /// `None` is a straight slope between the two points.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bend: Option<SketchBend>,
    #[serde(default = "enabled", skip_serializing_if = "is_true")]
    pub enabled: bool,
}

/// Terrain sketched directly on the plan as relative elevation points.
///
/// The first point placed becomes the reference at zero; every other point
/// stores its height difference to it. Links between points define the ground
/// profile along the straight plan line joining them.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ElevationSketch {
    pub points: Vec<SketchPoint>,
    pub links: Vec<SketchLink>,
    pub reference: Option<ObjectId>,
}

impl ElevationSketch {
    pub fn is_empty(&self) -> bool {
        self.points.is_empty()
    }
    pub fn point(&self, id: &ObjectId) -> Option<&SketchPoint> {
        self.points.iter().find(|p| &p.id == id)
    }
    pub fn point_mut(&mut self, id: &ObjectId) -> Option<&mut SketchPoint> {
        self.points.iter_mut().find(|p| &p.id == id)
    }
    pub fn link(&self, id: &ObjectId) -> Option<&SketchLink> {
        self.links.iter().find(|l| &l.id == id)
    }
    pub fn link_mut(&mut self, id: &ObjectId) -> Option<&mut SketchLink> {
        self.links.iter_mut().find(|l| &l.id == id)
    }
    pub fn reference_point(&self) -> Option<&SketchPoint> {
        let id = self.reference.as_ref()?;
        self.point(id)
    }
    fn next_id(&self, prefix: &str) -> ObjectId {
        let used = self
            .points
            .iter()
            .map(|p| &p.id)
            .chain(self.links.iter().map(|l| &l.id))
            .filter_map(|id| id.as_str().strip_prefix(prefix)?.parse::<u64>().ok())
            .max()
            .unwrap_or(0);
        ObjectId::explicit(format!("{prefix}{}", used + 1))
    }
    /// Adds a point. The first point becomes the reference at zero; later
    /// points are linked to the previously added point.
    pub fn add_point(&mut self, position: PlanPoint, elevation: f64) -> ObjectId {
        let id = self.next_id("sketch-point-");
        let previous = self.points.last().map(|p| p.id.clone());
        let is_first = self.points.is_empty();
        self.points.push(SketchPoint {
            id: id.clone(),
            position,
            elevation: if is_first { 0.0 } else { elevation },
            enabled: true,
        });
        if is_first {
            self.reference = Some(id.clone());
        } else if let Some(previous) = previous {
            self.add_link(previous, id.clone());
        }
        id
    }
    /// Links two distinct points when no link joins them yet.
    pub fn add_link(&mut self, start: ObjectId, end: ObjectId) -> Option<ObjectId> {
        if start == end || self.point(&start).is_none() || self.point(&end).is_none() {
            return None;
        }
        if let Some(existing) = self.link_between(&start, &end) {
            return Some(existing.id.clone());
        }
        let id = self.next_id("sketch-link-");
        self.links.push(SketchLink {
            id: id.clone(),
            start,
            end,
            bend: None,
            enabled: true,
        });
        Some(id)
    }
    pub fn link_between(&self, a: &ObjectId, b: &ObjectId) -> Option<&SketchLink> {
        self.links
            .iter()
            .find(|l| (&l.start == a && &l.end == b) || (&l.start == b && &l.end == a))
    }
    /// Removes a point and every link attached to it.
    pub fn remove_point(&mut self, id: &ObjectId) -> bool {
        let before = self.points.len();
        self.points.retain(|p| &p.id != id);
        if self.points.len() == before {
            return false;
        }
        self.links.retain(|l| &l.start != id && &l.end != id);
        if self.reference.as_ref() == Some(id) {
            let next = self.points.first().map(|p| p.id.clone());
            match next {
                Some(next) => {
                    self.set_reference(&next);
                }
                None => self.reference = None,
            }
        }
        true
    }
    pub fn remove_link(&mut self, id: &ObjectId) -> bool {
        let before = self.links.len();
        self.links.retain(|l| &l.id != id);
        self.links.len() != before
    }
    /// Makes `id` the zero reference, re-basing every stored elevation so the
    /// ground shape is unchanged.
    pub fn set_reference(&mut self, id: &ObjectId) -> bool {
        let Some(offset) = self.point(id).map(|p| p.elevation) else {
            return false;
        };
        for point in &mut self.points {
            point.elevation -= offset;
        }
        for link in &mut self.links {
            if let Some(bend) = &mut link.bend {
                bend.elevation -= offset;
            }
        }
        self.reference = Some(id.clone());
        true
    }
    /// Plan endpoints and the elevation profile along a link's horizontal run.
    pub fn link_profile(&self, link: &SketchLink) -> Option<(PlanPoint, PlanPoint, Profile)> {
        let start = self.point(&link.start)?;
        let end = self.point(&link.end)?;
        let run = start.position.distance(end.position);
        if !(run > 1e-6) {
            return None;
        }
        let profile = match link.bend {
            None => Profile::linear(start.elevation, end.elevation, run),
            Some(bend) => {
                let bend = bend.clamped();
                Profile {
                    stations: vec![
                        ProfileStation {
                            station: 0.0,
                            elevation: start.elevation,
                        },
                        ProfileStation {
                            station: bend.station * run,
                            elevation: bend.elevation,
                        },
                        ProfileStation {
                            station: run,
                            elevation: end.elevation,
                        },
                    ],
                    interpolation: ProfileInterpolation::Smooth,
                }
            }
        };
        Some((start.position, end.position, profile))
    }
    /// The bend a straight link would show: the midpoint of its hypotenuse.
    pub fn default_bend(&self, link: &SketchLink) -> Option<SketchBend> {
        let start = self.point(&link.start)?;
        let end = self.point(&link.end)?;
        Some(SketchBend {
            station: 0.5,
            elevation: (start.elevation + end.elevation) / 2.0,
        })
    }
    /// Points that are enabled and have finite coordinates.
    pub fn active_points(&self) -> impl Iterator<Item = &SketchPoint> {
        self.points
            .iter()
            .filter(|p| p.enabled && p.position.is_finite() && p.elevation.is_finite())
    }
    /// Links whose both endpoints are active.
    pub fn active_links(&self) -> impl Iterator<Item = &SketchLink> {
        self.links.iter().filter(move |l| {
            l.enabled
                && self.point(&l.start).is_some_and(|p| p.enabled)
                && self.point(&l.end).is_some_and(|p| p.enabled)
        })
    }
}

/// Existing terrain source data: the surveyed or explicitly authored baseline.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct TerrainSource {
    pub points: Vec<SurveyPoint>,
    pub contours: Vec<Contour>,
    pub breaklines: Vec<Breakline>,
    pub regions: Vec<ElevationRegion>,
    pub steps: Vec<SourceStep>,
    pub reference_lines: Vec<ReferenceLine>,
    /// Elevation points sketched on the plan.
    pub sketch: ElevationSketch,
    /// Computation extent. When absent the convex hull of the data is used.
    pub extent: Option<Vec<PlanPoint>>,
}

impl TerrainSource {
    pub fn is_empty(&self) -> bool {
        self.points.is_empty()
            && self.contours.is_empty()
            && self.breaklines.is_empty()
            && self.regions.is_empty()
            && self.steps.is_empty()
            && self.sketch.is_empty()
    }
    /// True when the sketch is the only ground-shaping data.
    pub fn is_sketch_only(&self) -> bool {
        !self.sketch.is_empty()
            && self.points.is_empty()
            && self.contours.is_empty()
            && self.breaklines.is_empty()
            && self.regions.is_empty()
            && self.steps.is_empty()
    }
}

/// Optional cap on top of a retaining wall, user-specified geometry only.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct WallCap {
    pub width: f64,
    pub height: f64,
}

/// A modeled retaining wall with its associated ground constraint.
///
/// Disabling or deleting it removes both the wall body and its ground step,
/// leaving the ground to the remaining controls. It never joins, encloses
/// rooms with, or cuts openings in ordinary home walls.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RetainingWall {
    pub path: PlanPath,
    pub thickness: f64,
    pub retained_side: Side,
    pub top: Profile,
    pub base: Profile,
    /// Ground on the retained (high) side.
    pub high_ground: Profile,
    /// Ground on the open (low) side.
    pub low_ground: Profile,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cap: Option<WallCap>,
}

/// A grade line or a driveway/path with a horizontal centerline, an
/// elevation profile along horizontal station distance, and crossfall.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GradePath {
    pub centerline: PlanPath,
    pub profile: Profile,
    /// Zero makes a breakline; a positive width grades a driveway or path.
    #[serde(default)]
    pub width: f64,
    /// Rise/run across the path; positive raises the left edge.
    #[serde(default)]
    pub crossfall: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum GradingKind {
    /// The closed region within which grading may modify ground.
    GradeLimit {
        boundary: Vec<PlanPoint>,
    },
    /// A flat or sloped pad or terrace. `excavate` hides ground inside the
    /// pad in 3D for a building footprint; it is display only.
    Pad {
        boundary: Vec<PlanPoint>,
        surface: GradeSurface,
        #[serde(default)]
        excavate: bool,
    },
    Contour {
        elevation: f64,
        path: PlanPath,
    },
    Path(GradePath),
    Step(TerrainStep),
    RetainingWall(RetainingWall),
}

impl GradingKind {
    pub fn label(&self) -> &'static str {
        match self {
            Self::GradeLimit { .. } => "Grade limit",
            Self::Pad { .. } => "Pad",
            Self::Contour { .. } => "Proposed contour",
            Self::Path(path) if path.width > 0.0 => "Driveway/path",
            Self::Path(_) => "Grade line",
            Self::Step(_) => "Terrain step",
            Self::RetainingWall(_) => "Retaining wall",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GradingControl {
    pub id: ObjectId,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    #[serde(default = "enabled", skip_serializing_if = "is_true")]
    pub enabled: bool,
    pub kind: GradingKind,
}

impl GradingControl {
    pub fn new(kind: GradingKind) -> Self {
        Self {
            id: ObjectId::generated("grading"),
            name: String::new(),
            enabled: true,
            kind,
        }
    }
    pub fn display_name(&self) -> String {
        if self.name.is_empty() {
            self.kind.label().to_owned()
        } else {
            self.name.clone()
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum SurveyFormat {
    #[default]
    Csv,
    Xyz,
    Dxf,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum LayerRole {
    Ignore,
    Points,
    Contours,
    Breaklines,
    Reference,
    SurveyBoundary,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ImportSettings {
    /// `None` detects comma, semicolon, tab or whitespace.
    pub delimiter: Option<char>,
    pub has_header: bool,
    pub x_column: usize,
    pub y_column: usize,
    pub z_column: usize,
    pub code_column: Option<usize>,
    pub units: LengthUnit,
    /// Survey files listing northing before easting.
    pub swap_xy: bool,
    pub layer_roles: BTreeMap<String, LayerRole>,
    /// Point codes excluded from ground data, such as roof or wall tops.
    pub excluded_codes: Vec<String>,
}

impl Default for ImportSettings {
    fn default() -> Self {
        Self {
            delimiter: None,
            has_header: false,
            x_column: 0,
            y_column: 1,
            z_column: 2,
            code_column: None,
            units: LengthUnit::Metre,
            swap_xy: false,
            layer_roles: BTreeMap::new(),
            excluded_codes: Vec::new(),
        }
    }
}

/// The lossless raw survey file and the settings used to import it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SurveyImportRecord {
    pub id: ObjectId,
    pub file_name: String,
    pub format: SurveyFormat,
    pub settings: ImportSettings,
    pub content: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum TerrainTarget {
    Existing,
    #[default]
    Proposed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum SlopeUnit {
    #[default]
    Percent,
    Degrees,
    /// Horizontal run per unit rise, shown as "1:n".
    RiseToRun,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum AnalysisOverlay {
    #[default]
    None,
    Slope,
    Elevation,
    Flow,
    CutFill,
}

/// Visibility and presentation settings. Changing them never moves ground.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TerrainDisplay {
    pub visible_3d: bool,
    pub show_survey: bool,
    pub show_existing_contours: bool,
    pub show_proposed_contours: bool,
    pub show_spot_elevations: bool,
    pub show_grade_arrows: bool,
    pub show_grade_limits: bool,
    pub show_retaining_walls: bool,
    pub show_paths: bool,
    pub show_no_data: bool,
    pub overlay: AnalysisOverlay,
    pub contour_interval_cm: f64,
    pub major_contour_every: u32,
    pub smooth_shading: bool,
    /// Maximum chord deviation used to approximate smooth paths.
    pub geometry_tolerance_cm: f64,
    pub slope_unit: SlopeUnit,
    pub active_target: TerrainTarget,
    pub auto_rebuild: bool,
    /// Optional isolated Site view. Elevation sketches keep Surroundings visible.
    pub hide_surroundings: bool,
    /// Close the terrain edge with a vertical cutaway skirt.
    pub edge_skirt: bool,
    pub skirt_base_cm: Option<f64>,
    pub slope_bands_percent: Vec<f64>,
    /// Elevation overlay band height; five equal bands when absent.
    pub elevation_band_interval_cm: Option<f64>,
    /// Extend ground-level walls down to the terrain with foundation walls.
    pub show_foundations: bool,
}

impl Default for TerrainDisplay {
    fn default() -> Self {
        Self {
            visible_3d: true,
            show_survey: true,
            show_existing_contours: true,
            show_proposed_contours: true,
            show_spot_elevations: true,
            show_grade_arrows: false,
            show_grade_limits: true,
            show_retaining_walls: true,
            show_paths: true,
            show_no_data: true,
            overlay: AnalysisOverlay::None,
            contour_interval_cm: 100.0,
            major_contour_every: 5,
            smooth_shading: true,
            geometry_tolerance_cm: 2.0,
            slope_unit: SlopeUnit::Percent,
            active_target: TerrainTarget::Proposed,
            auto_rebuild: true,
            hide_surroundings: false,
            edge_skirt: true,
            skirt_base_cm: None,
            slope_bands_percent: vec![5.0, 10.0, 15.0, 25.0, 50.0],
            elevation_band_interval_cm: None,
            show_foundations: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct TerrainAnalysisSettings {
    /// Cut/fill comparison region; the union of grade limits when absent.
    pub region: Option<Vec<PlanPoint>>,
}

/// The Terrain Model associated with a home's Site.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Terrain {
    pub id: ObjectId,
    pub schema_version: u32,
    pub enabled: bool,
    pub properties: BTreeMap<String, PropertyValue>,
    pub datum: SurveyDatum,
    pub existing: TerrainSource,
    pub grading: Vec<GradingControl>,
    pub imports: Vec<SurveyImportRecord>,
    pub display: TerrainDisplay,
    pub analysis: TerrainAnalysisSettings,
}

impl Default for Terrain {
    fn default() -> Self {
        Self {
            id: ObjectId::generated("terrain"),
            schema_version: TERRAIN_SCHEMA_VERSION,
            enabled: true,
            properties: BTreeMap::new(),
            datum: SurveyDatum::default(),
            existing: TerrainSource::default(),
            grading: Vec::new(),
            imports: Vec::new(),
            display: TerrainDisplay::default(),
            analysis: TerrainAnalysisSettings::default(),
        }
    }
}

impl Terrain {
    pub fn control(&self, id: &ObjectId) -> Option<&GradingControl> {
        self.grading.iter().find(|c| &c.id == id)
    }
    pub fn control_mut(&mut self, id: &ObjectId) -> Option<&mut GradingControl> {
        self.grading.iter_mut().find(|c| &c.id == id)
    }
    /// Retaining walls with their control identity, enabled or not.
    pub fn retaining_walls(&self) -> impl Iterator<Item = (&GradingControl, &RetainingWall)> {
        self.grading.iter().filter_map(|c| match &c.kind {
            GradingKind::RetainingWall(wall) => Some((c, wall)),
            _ => None,
        })
    }
    /// A short identifier unique among this terrain's survey objects.
    pub fn next_object_id(&self, prefix: &str) -> ObjectId {
        let used = self
            .existing
            .points
            .iter()
            .map(|p| &p.id)
            .chain(self.existing.contours.iter().map(|c| &c.id))
            .chain(self.existing.breaklines.iter().map(|c| &c.id))
            .chain(self.existing.regions.iter().map(|c| &c.id))
            .chain(self.existing.steps.iter().map(|c| &c.id))
            .chain(self.existing.reference_lines.iter().map(|c| &c.id))
            .chain(self.existing.sketch.points.iter().map(|c| &c.id))
            .chain(self.existing.sketch.links.iter().map(|c| &c.id))
            .chain(self.imports.iter().map(|c| &c.id))
            .filter_map(|id| id.as_str().strip_prefix(prefix)?.parse::<u64>().ok())
            .max()
            .unwrap_or(0);
        ObjectId::explicit(format!("{prefix}{}", used + 1))
    }
}

impl crate::Home {
    /// Terrain is suspended, not deleted, while the home has no Site.
    pub fn active_terrain(&self) -> Option<&Terrain> {
        self.terrain
            .as_ref()
            .filter(|t| t.enabled && self.site.as_ref().is_some_and(|s| s.is_valid()))
    }
    /// Active terrain shown in 3D presentations.
    pub fn presented_terrain(&self) -> Option<&Terrain> {
        self.active_terrain().filter(|t| t.display.visible_3d)
    }
}

fn enabled() -> bool {
    true
}
fn is_true(value: &bool) -> bool {
    *value
}
fn default_step_width() -> f64 {
    2.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn datum_maps_reference_zero_and_round_trips_large_survey_coordinates() {
        let datum = SurveyDatum {
            reference_elevation_cm: 10_600.0,
            survey_origin: [512_345.678, 4_123_456.789],
            survey_units: LengthUnit::Metre,
            rotation: 0.3,
            model_origin: PlanPoint::new(250.0, -125.0),
            ..SurveyDatum::default()
        };
        let p = datum.survey_to_model(512_355.678, 4_123_466.789, 103.0);
        assert!((p.z - -300.0).abs() < 1e-9);
        let back = datum.model_to_survey(p);
        assert!((back[0] - 512_355.678).abs() < 1e-7);
        assert!((back[1] - 4_123_466.789).abs() < 1e-7);
        assert!((back[2] - 103.0).abs() < 1e-9);
        // 10 m east and 10 m north: north is up on screen, i.e. plan -Y.
        let unrotated = SurveyDatum {
            rotation: 0.0,
            ..datum.clone()
        }
        .survey_to_model(512_355.678, 4_123_466.789, 103.0);
        assert!((unrotated.x - 1250.0).abs() < 1e-6);
        assert!((unrotated.y - -1125.0).abs() < 1e-6);
    }

    #[test]
    fn metres_and_centimetres_give_equivalent_geometry() {
        let metres = SurveyDatum {
            reference_elevation_cm: 10_600.0,
            ..SurveyDatum::default()
        };
        let centimetres = SurveyDatum {
            survey_units: LengthUnit::Centimetre,
            ..metres.clone()
        };
        let a = metres.survey_to_model(12.5, 7.25, 103.0);
        let b = centimetres.survey_to_model(1250.0, 725.0, 10_300.0);
        assert!((a.x - b.x).abs() < 1e-9 && (a.y - b.y).abs() < 1e-9 && (a.z - b.z).abs() < 1e-9);
        assert!((a.z - -300.0).abs() < 1e-9);
    }

    #[test]
    fn smooth_profile_honours_stations_without_overshoot() {
        let profile = Profile {
            stations: vec![
                ProfileStation {
                    station: 0.0,
                    elevation: 0.0,
                },
                ProfileStation {
                    station: 500.0,
                    elevation: -20.0,
                },
                ProfileStation {
                    station: 1000.0,
                    elevation: -280.0,
                },
                ProfileStation {
                    station: 1500.0,
                    elevation: -300.0,
                },
            ],
            interpolation: ProfileInterpolation::Smooth,
        };
        for s in &profile.stations {
            assert!((profile.elevation_at(s.station).unwrap() - s.elevation).abs() < 1e-9);
        }
        let mut previous = f64::INFINITY;
        for i in 0..=150 {
            let z = profile.elevation_at(i as f64 * 10.0).unwrap();
            assert!(z <= previous + 1e-9 && (-300.0..=0.0).contains(&z));
            previous = z;
        }
    }

    #[test]
    fn plane_from_points_reports_grade_on_horizontal_run() {
        let plane = PlaneGrade::from_points(
            ElevatedPoint::new(0.0, 0.0, 0.0),
            ElevatedPoint::new(0.0, 4000.0, -600.0),
        )
        .unwrap();
        assert!((plane.grade - 0.15).abs() < 1e-12);
        assert!((plane.elevation_at(PlanPoint::new(1500.0, 2000.0)) - -300.0).abs() < 1e-9);
        assert!(
            PlaneGrade::from_points(ElevatedPoint::default(), ElevatedPoint::new(0.0, 0.0, 5.0))
                .is_none()
        );
    }

    #[test]
    fn terrain_is_suspended_without_a_site_and_preserved() {
        let mut home = crate::Home::default();
        home.terrain = Some(Terrain::default());
        assert!(home.active_terrain().is_none());
        home.site = Some(crate::Site::default());
        assert!(home.active_terrain().is_some());
        home.site = None;
        assert!(home.terrain.is_some());
    }

    #[test]
    fn terrain_json_round_trips_with_defaults_for_missing_fields() {
        let mut terrain = Terrain::default();
        terrain.existing.points.push(SurveyPoint {
            id: "p1".into(),
            position: ElevatedPoint::new(1.0, 2.0, 3.0),
            code: String::new(),
            enabled: true,
            source: None,
        });
        let json = serde_json::to_string(&terrain).unwrap();
        assert!(json.contains("[1.0,2.0,3.0]"), "{json}");
        let back: Terrain = serde_json::from_str(&json).unwrap();
        assert_eq!(back, terrain);
        let minimal: Terrain = serde_json::from_str(r#"{"id":"t"}"#).unwrap();
        assert_eq!(minimal.display, TerrainDisplay::default());
        assert!(minimal.enabled);
    }

    #[test]
    fn sketch_first_point_is_the_zero_reference_and_later_points_auto_link() {
        let mut sketch = ElevationSketch::default();
        let a = sketch.add_point(PlanPoint::new(0.0, 0.0), 250.0);
        assert_eq!(sketch.point(&a).unwrap().elevation, 0.0);
        assert_eq!(sketch.reference, Some(a.clone()));
        let b = sketch.add_point(PlanPoint::new(1000.0, 0.0), 120.0);
        let c = sketch.add_point(PlanPoint::new(1000.0, 800.0), -40.0);
        assert_eq!(sketch.links.len(), 2);
        assert!(sketch.link_between(&a, &b).is_some());
        assert!(sketch.link_between(&b, &c).is_some());
        assert!(sketch.link_between(&a, &c).is_none());
        // Linking an already linked pair reuses the link.
        let existing = sketch.link_between(&a, &b).unwrap().id.clone();
        assert_eq!(sketch.add_link(b.clone(), a.clone()), Some(existing));
        assert!(sketch.add_link(a.clone(), a.clone()).is_none());
    }

    #[test]
    fn sketch_rebases_elevations_when_the_reference_changes() {
        let mut sketch = ElevationSketch::default();
        let a = sketch.add_point(PlanPoint::new(0.0, 0.0), 0.0);
        let b = sketch.add_point(PlanPoint::new(1000.0, 0.0), 120.0);
        let link = sketch.links[0].id.clone();
        sketch.link_mut(&link).unwrap().bend = Some(SketchBend {
            station: 0.5,
            elevation: 30.0,
        });
        assert!(sketch.set_reference(&b));
        assert_eq!(sketch.point(&b).unwrap().elevation, 0.0);
        assert_eq!(sketch.point(&a).unwrap().elevation, -120.0);
        assert_eq!(sketch.link(&link).unwrap().bend.unwrap().elevation, -90.0);
        assert!(!sketch.set_reference(&ObjectId::explicit("missing")));
    }

    #[test]
    fn sketch_link_profile_is_straight_without_a_bend_and_passes_through_the_bend() {
        let mut sketch = ElevationSketch::default();
        let a = sketch.add_point(PlanPoint::new(0.0, 0.0), 0.0);
        let _b = sketch.add_point(PlanPoint::new(600.0, 800.0), 100.0);
        let link = sketch.links[0].clone();
        let (start, _end, straight) = sketch.link_profile(&link).unwrap();
        assert_eq!(start, PlanPoint::new(0.0, 0.0));
        assert!((straight.elevation_at(500.0).unwrap() - 50.0).abs() < 1e-9);
        let bent = SketchLink {
            bend: Some(SketchBend {
                station: 0.25,
                elevation: 80.0,
            }),
            ..link.clone()
        };
        let (_, _, profile) = sketch.link_profile(&bent).unwrap();
        assert!((profile.elevation_at(250.0).unwrap() - 80.0).abs() < 1e-9);
        assert!(profile.elevation_at(125.0).unwrap() > 12.5);
        assert!((profile.elevation_at(1000.0).unwrap() - 100.0).abs() < 1e-9);
        // The default bend sits on the hypotenuse.
        let bend = sketch.default_bend(&link).unwrap();
        assert_eq!(
            bend,
            SketchBend {
                station: 0.5,
                elevation: 50.0
            }
        );
        // Coincident points have no profile.
        let dup = sketch.add_point(PlanPoint::new(0.0, 0.0), 10.0);
        let bad = SketchLink {
            id: "x".into(),
            start: a,
            end: dup,
            bend: None,
            enabled: true,
        };
        assert!(sketch.link_profile(&bad).is_none());
    }

    #[test]
    fn removing_a_sketch_point_drops_its_links_and_moves_the_reference() {
        let mut sketch = ElevationSketch::default();
        let a = sketch.add_point(PlanPoint::new(0.0, 0.0), 0.0);
        let b = sketch.add_point(PlanPoint::new(1000.0, 0.0), 120.0);
        let _c = sketch.add_point(PlanPoint::new(2000.0, 0.0), 200.0);
        assert!(sketch.remove_point(&a));
        assert_eq!(sketch.links.len(), 1);
        assert_eq!(sketch.reference, Some(b.clone()));
        assert_eq!(sketch.point(&b).unwrap().elevation, 0.0);
        assert!(!sketch.remove_point(&a));
        let mut terrain = Terrain::default();
        terrain.existing.sketch = sketch;
        assert!(!terrain.existing.is_empty());
        assert!(terrain.existing.is_sketch_only());
        let json = serde_json::to_string(&terrain).unwrap();
        let back: Terrain = serde_json::from_str(&json).unwrap();
        assert_eq!(back, terrain);
    }
}
