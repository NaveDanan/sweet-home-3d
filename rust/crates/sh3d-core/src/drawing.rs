//! Saved drawing views and sheet composition for coordinated drawing sets.
//!
//! Views are definitions only; their linework is regenerated from the Home
//! Model whenever a drawing is previewed or exported.
use crate::ObjectId;
use crate::terrain::{PlanPoint, Side, TerrainTarget};
use serde::{Deserialize, Serialize};

pub const DRAWING_SET_SCHEMA_VERSION: u32 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum PaperSize {
    A4,
    A3,
    A2,
    A1,
    Letter,
    Custom { width_mm: f64, height_mm: f64 },
}

impl PaperSize {
    pub const STANDARD: [Self; 5] = [Self::A4, Self::A3, Self::A2, Self::A1, Self::Letter];
    /// Portrait width and height in millimetres.
    pub fn portrait_mm(self) -> (f64, f64) {
        match self {
            Self::A4 => (210.0, 297.0),
            Self::A3 => (297.0, 420.0),
            Self::A2 => (420.0, 594.0),
            Self::A1 => (594.0, 841.0),
            Self::Letter => (215.9, 279.4),
            Self::Custom {
                width_mm,
                height_mm,
            } => (width_mm.min(height_mm), width_mm.max(height_mm)),
        }
    }
    pub fn label(self) -> String {
        match self {
            Self::A4 => "A4".into(),
            Self::A3 => "A3".into(),
            Self::A2 => "A2".into(),
            Self::A1 => "A1".into(),
            Self::Letter => "Letter".into(),
            Self::Custom {
                width_mm,
                height_mm,
            } => format!("{width_mm:.0} x {height_mm:.0} mm"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum HiddenLineStyle {
    #[default]
    Suppress,
    Dashed,
}

/// Where an elevation's ground line is measured. Persisted and printed on
/// the drawing so the profile is never an unexplained silhouette.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum GroundSampling {
    /// A trace parallel to the picture plane, `offset_cm` in front of the
    /// building's nearest face.
    FacadeOffset { offset_cm: f64 },
    /// An explicit straight trace in plan.
    Trace { start: PlanPoint, end: PlanPoint },
}

impl Default for GroundSampling {
    fn default() -> Self {
        Self::FacadeOffset { offset_cm: 100.0 }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum DrawingViewKind {
    /// The traditional floor plan for one Level, or the whole home.
    FloorPlan {
        level_id: Option<ObjectId>,
    },
    SitePlan,
    /// Orthographic elevation. `facing` is the plan direction the viewer
    /// looks along, radians; 0 looks toward plan +X.
    Elevation {
        facing: f64,
        #[serde(default)]
        ground: GroundSampling,
        #[serde(default = "default_view_depth")]
        depth_cm: f64,
    },
    /// A vertical cut along a straight plan line, looking to `look` side.
    Section {
        identifier: String,
        start: PlanPoint,
        end: PlanPoint,
        look: Side,
        #[serde(default = "default_view_depth")]
        depth_cm: f64,
    },
    /// Station/elevation profile of a grade path or retaining wall control.
    Profile {
        control_id: ObjectId,
    },
    FurnitureSchedule,
    View3d,
}

impl DrawingViewKind {
    pub fn label(&self) -> &'static str {
        match self {
            Self::FloorPlan { .. } => "Floor plan",
            Self::SitePlan => "Site/grading plan",
            Self::Elevation { .. } => "Building elevation",
            Self::Section { .. } => "Site/building section",
            Self::Profile { .. } => "Profile",
            Self::FurnitureSchedule => "Furniture schedule",
            Self::View3d => "3D view",
        }
    }
}

/// Per-view visibility. Toggling these never changes grading or elevations.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DrawingLayers {
    pub building: bool,
    pub existing_ground: bool,
    pub proposed_ground: bool,
    pub existing_contours: bool,
    pub proposed_contours: bool,
    pub spot_elevations: bool,
    pub grade_arrows: bool,
    pub grade_limits: bool,
    pub retaining_walls: bool,
    pub paths: bool,
    pub survey: bool,
    pub annotations: bool,
    pub dimensions: bool,
    pub cut_fill: bool,
    pub hidden_lines: HiddenLineStyle,
}

impl Default for DrawingLayers {
    fn default() -> Self {
        Self {
            building: true,
            existing_ground: true,
            proposed_ground: true,
            existing_contours: true,
            proposed_contours: true,
            spot_elevations: true,
            grade_arrows: true,
            grade_limits: true,
            retaining_walls: true,
            paths: true,
            survey: false,
            annotations: true,
            dimensions: true,
            cut_fill: false,
            hidden_lines: HiddenLineStyle::Suppress,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DrawingView {
    pub id: ObjectId,
    pub name: String,
    pub kind: DrawingViewKind,
    #[serde(default)]
    pub layers: DrawingLayers,
}

impl DrawingView {
    pub fn new(name: impl Into<String>, kind: DrawingViewKind) -> Self {
        Self {
            id: ObjectId::generated("view"),
            name: name.into(),
            kind,
            layers: DrawingLayers::default(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum AnnotationKind {
    Note {
        text: String,
    },
    /// A derived elevation callout, recomputed from the chosen surface.
    SpotElevation {
        target: TerrainTarget,
    },
    /// A derived Level marker; flagged when the Level no longer exists.
    LevelMarker {
        level_id: ObjectId,
    },
    /// A derived label for a grading control; flagged when it is deleted.
    ControlLabel {
        control_id: ObjectId,
    },
}

/// An annotation anchored in view coordinates: plan centimetres for plan
/// views, or (horizontal distance, elevation) centimetres for sections,
/// elevations and profiles. `offset_mm` is the persisted manual label offset.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DrawingAnnotation {
    pub id: ObjectId,
    pub view_id: ObjectId,
    pub anchor: [f64; 2],
    #[serde(default)]
    pub offset_mm: [f64; 2],
    pub kind: AnnotationKind,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SheetViewport {
    pub id: ObjectId,
    pub view_id: ObjectId,
    /// Scale denominator: 100 means 1:100.
    pub scale: f64,
    /// Top-left of the viewport frame from the sheet's top-left, millimetres.
    pub position_mm: [f64; 2],
    pub size_mm: [f64; 2],
    /// View coordinates (cm) shown at the viewport centre; fitted when absent.
    #[serde(default)]
    pub center: Option<[f64; 2]>,
    #[serde(default = "yes")]
    pub show_title: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DrawingSheet {
    pub id: ObjectId,
    pub number: String,
    pub title: String,
    pub paper: PaperSize,
    #[serde(default = "yes")]
    pub landscape: bool,
    #[serde(default = "default_margin")]
    pub margin_mm: f64,
    #[serde(default)]
    pub revision: String,
    #[serde(default)]
    pub date: String,
    #[serde(default)]
    pub viewports: Vec<SheetViewport>,
    #[serde(default = "yes")]
    pub included: bool,
}

impl DrawingSheet {
    /// Sheet width and height in millimetres after orientation.
    pub fn size_mm(&self) -> (f64, f64) {
        let (w, h) = self.paper.portrait_mm();
        if self.landscape { (h, w) } else { (w, h) }
    }
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct TitleBlock {
    pub project: String,
    pub author: String,
    pub client: String,
    pub notes: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DrawingSet {
    pub id: ObjectId,
    pub schema_version: u32,
    pub title_block: TitleBlock,
    pub views: Vec<DrawingView>,
    pub sheets: Vec<DrawingSheet>,
    pub annotations: Vec<DrawingAnnotation>,
}

impl Default for DrawingSet {
    fn default() -> Self {
        Self {
            id: ObjectId::generated("drawings"),
            schema_version: DRAWING_SET_SCHEMA_VERSION,
            title_block: TitleBlock::default(),
            views: Vec::new(),
            sheets: Vec::new(),
            annotations: Vec::new(),
        }
    }
}

impl DrawingSet {
    pub fn view(&self, id: &ObjectId) -> Option<&DrawingView> {
        self.views.iter().find(|v| &v.id == id)
    }
    /// Viewports referring to views that no longer exist.
    pub fn broken_viewports(&self) -> Vec<(&DrawingSheet, &SheetViewport)> {
        self.sheets
            .iter()
            .flat_map(|s| s.viewports.iter().map(move |v| (s, v)))
            .filter(|(_, v)| self.view(&v.view_id).is_none())
            .collect()
    }
    /// The sheet number and viewport that show a section, for callouts.
    pub fn sheet_reference(&self, view_id: &ObjectId) -> Option<(String, usize)> {
        self.sheets.iter().filter(|s| s.included).find_map(|s| {
            s.viewports
                .iter()
                .position(|v| &v.view_id == view_id)
                .map(|i| (s.number.clone(), i + 1))
        })
    }
}

fn yes() -> bool {
    true
}
fn default_margin() -> f64 {
    10.0
}
fn default_view_depth() -> f64 {
    3000.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sheet_orientation_and_references() {
        let mut set = DrawingSet::default();
        let view = DrawingView::new(
            "Section A",
            DrawingViewKind::Section {
                identifier: "A".into(),
                start: PlanPoint::new(0.0, 0.0),
                end: PlanPoint::new(1000.0, 0.0),
                look: Side::Left,
                depth_cm: 2000.0,
            },
        );
        set.sheets.push(DrawingSheet {
            id: "s1".into(),
            number: "A-201".into(),
            title: "Sections".into(),
            paper: PaperSize::A3,
            landscape: true,
            margin_mm: 10.0,
            revision: String::new(),
            date: String::new(),
            viewports: vec![SheetViewport {
                id: "vp1".into(),
                view_id: view.id.clone(),
                scale: 100.0,
                position_mm: [10.0, 10.0],
                size_mm: [200.0, 120.0],
                center: None,
                show_title: true,
            }],
            included: true,
        });
        assert_eq!(set.broken_viewports().len(), 1);
        set.views.push(view.clone());
        assert!(set.broken_viewports().is_empty());
        assert_eq!(set.sheet_reference(&view.id), Some(("A-201".into(), 1)));
        assert_eq!(set.sheets[0].size_mm(), (420.0, 297.0));
        let json = serde_json::to_string(&set).unwrap();
        assert_eq!(serde_json::from_str::<DrawingSet>(&json).unwrap(), set);
    }
}
