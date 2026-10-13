//! Model-derived linework for plans, elevations, sections and profiles.
//!
//! Technical views use a compact primitive list rather than overloading
//! `PlanDisplayList`: text sizes and line weights are paper-space values, and
//! cut/ground/hatch semantics need to survive into both PDF and SVG. Plan
//! views retain their `PlanDisplayList` so traditional plan painting and the
//! terrain plan overlays share their existing paint order.

use std::cmp::Ordering;

use glam::Vec2;
use sh3d_core::{
    Home, HomePieceOfFurniture, Level, ObjectId, Wall,
    drawing::{AnnotationKind, DrawingView, DrawingViewKind, GroundSampling, HiddenLineStyle},
    terrain::{PlanPoint, Profile, Side, SlopeUnit, TerrainTarget},
};
use sh3d_terrain::{
    PathGeometry, RetainingWallGeometry, TerrainEvaluation, evaluate_cached, format_grade,
};

use crate::{
    CompassDisplay, LengthUnitSystem, ModelRect, PlanDisplayList, PlanDisplayOptions, PlanViewport,
    elevation_format::{elevation_unit_suffix, format_elevation},
};

const EPSILON: f64 = 1.0e-7;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PrimitiveClass {
    Cut,
    Visible,
    Hidden,
    Background,
    GroundExisting,
    GroundProposed,
    Dimension,
    Annotation,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ViewFill {
    CutPoche,
    EarthHatch,
    WhiteMask,
}

#[derive(Debug, Clone, PartialEq)]
pub enum ViewPrimitive {
    Polyline {
        points_cm: Vec<[f64; 2]>,
        closed: bool,
        class: PrimitiveClass,
        fill: Option<ViewFill>,
    },
    Text {
        position_cm: [f64; 2],
        text: String,
        size_mm: f64,
        offset_mm: [f64; 2],
        class: PrimitiveClass,
    },
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ViewBounds {
    pub min: [f64; 2],
    pub max: [f64; 2],
}

impl ViewBounds {
    pub fn width(self) -> f64 {
        self.max[0] - self.min[0]
    }

    pub fn height(self) -> f64 {
        self.max[1] - self.min[1]
    }

    fn from_points(points: impl IntoIterator<Item = [f64; 2]>) -> Option<Self> {
        let mut min = [f64::INFINITY; 2];
        let mut max = [f64::NEG_INFINITY; 2];
        let mut found = false;
        for point in points {
            if !point.iter().all(|value| value.is_finite()) {
                continue;
            }
            min[0] = min[0].min(point[0]);
            min[1] = min[1].min(point[1]);
            max[0] = max[0].max(point[0]);
            max[1] = max[1].max(point[1]);
            found = true;
        }
        found.then_some(Self { min, max })
    }

    fn padded(self, amount: f64) -> Self {
        Self {
            min: [self.min[0] - amount, self.min[1] - amount],
            max: [self.max[0] + amount, self.max[1] + amount],
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ViewDrawing {
    pub title: String,
    pub primitives: Vec<ViewPrimitive>,
    pub bounds: ViewBounds,
    pub warnings: Vec<String>,
    pub ground_sampling_note: Option<String>,
    /// Present only for FloorPlan and SitePlan. Technical primitives remain
    /// separate because their weights and text are defined in paper units.
    pub plan: Option<PlanDisplayList>,
}

struct ElevationFace {
    depth: f64,
    host_wall_id: Option<ObjectId>,
    polygon: Vec<[f64; 2]>,
}

struct ProjectedOpening {
    host_wall_id: ObjectId,
    polygon: Vec<[f64; 2]>,
    occluded: bool,
}

impl ViewDrawing {
    fn new(title: String) -> Self {
        Self {
            title,
            primitives: Vec::new(),
            bounds: ViewBounds {
                min: [0.0, 0.0],
                max: [1.0, 1.0],
            },
            warnings: Vec::new(),
            ground_sampling_note: None,
            plan: None,
        }
    }

    fn polyline(
        &mut self,
        points_cm: Vec<[f64; 2]>,
        closed: bool,
        class: PrimitiveClass,
        fill: Option<ViewFill>,
    ) {
        if points_cm.len() >= 2 {
            self.primitives.push(ViewPrimitive::Polyline {
                points_cm,
                closed,
                class,
                fill,
            });
        }
    }

    fn text(
        &mut self,
        position_cm: [f64; 2],
        text: impl Into<String>,
        size_mm: f64,
        offset_mm: [f64; 2],
    ) {
        self.primitives.push(ViewPrimitive::Text {
            position_cm,
            text: text.into(),
            size_mm,
            offset_mm,
            class: PrimitiveClass::Annotation,
        });
    }

    fn recompute_bounds(&mut self) {
        let points = self
            .primitives
            .iter()
            .flat_map(|primitive| match primitive {
                ViewPrimitive::Polyline { points_cm, .. } => points_cm.clone(),
                ViewPrimitive::Text { position_cm, .. } => vec![*position_cm],
            });
        if let Some(mut bounds) = ViewBounds::from_points(points) {
            if self.plan.is_some() {
                bounds.min[0] = bounds.min[0].min(self.bounds.min[0]);
                bounds.min[1] = bounds.min[1].min(self.bounds.min[1]);
                bounds.max[0] = bounds.max[0].max(self.bounds.max[0]);
                bounds.max[1] = bounds.max[1].max(self.bounds.max[1]);
            }
            self.bounds = bounds.padded(20.0);
        }
    }
}

/// Regenerates a saved view from the current Home Model.
///
/// Coordinates are centimetres. Sections/elevations/profiles use horizontal
/// distance or station as X and model elevation as Y. Text sizes and persisted
/// annotation offsets remain paper millimetres.
pub fn drawing_view_geometry(home: &Home, view: &DrawingView) -> Result<ViewDrawing, String> {
    drawing_view_geometry_with_unit(home, view, LengthUnitSystem::Metric)
}

pub fn drawing_view_geometry_with_unit(
    home: &Home,
    view: &DrawingView,
    unit: LengthUnitSystem,
) -> Result<ViewDrawing, String> {
    let terrain = terrain_evaluation(home, &view.kind)?;
    let mut drawing = match &view.kind {
        DrawingViewKind::FloorPlan { level_id } => {
            plan_view(home, view, level_id.as_ref(), false, terrain.as_deref())
        }
        DrawingViewKind::SitePlan => plan_view(home, view, None, true, terrain.as_deref()),
        DrawingViewKind::Section {
            identifier,
            start,
            end,
            look,
            depth_cm,
        } => section_view(
            home,
            view,
            identifier,
            *start,
            *end,
            *look,
            *depth_cm,
            terrain.as_deref(),
            unit,
        )?,
        DrawingViewKind::Elevation {
            facing,
            ground,
            depth_cm,
        } => elevation_view(
            home,
            view,
            *facing,
            *ground,
            *depth_cm,
            terrain.as_deref(),
            unit,
        )?,
        DrawingViewKind::Profile { control_id } => {
            profile_view(home, view, control_id, terrain.as_deref(), unit)?
        }
        DrawingViewKind::FurnitureSchedule | DrawingViewKind::View3d => {
            let mut drawing = ViewDrawing::new(view.name.clone());
            drawing.text(
                [0.0, 0.0],
                match view.kind {
                    DrawingViewKind::FurnitureSchedule => {
                        "Furniture schedule is composed by the PDF exporter"
                    }
                    _ => "3D presentation is supplied as a raster at export time",
                },
                3.0,
                [0.0, 0.0],
            );
            drawing
        }
    };
    apply_annotations(home, view, terrain.as_deref(), &mut drawing, unit);
    drawing.recompute_bounds();
    Ok(drawing)
}

fn terrain_evaluation(
    home: &Home,
    kind: &DrawingViewKind,
) -> Result<Option<std::sync::Arc<TerrainEvaluation>>, String> {
    let needs_terrain = matches!(
        kind,
        DrawingViewKind::SitePlan
            | DrawingViewKind::Section { .. }
            | DrawingViewKind::Elevation { .. }
            | DrawingViewKind::Profile { .. }
    );
    if !needs_terrain {
        return Ok(None);
    }
    let Some(terrain) = home.active_terrain() else {
        if matches!(kind, DrawingViewKind::Profile { .. }) {
            return Err(
                "Profile view requires an enabled terrain and a valid Site; enable both and rebuild"
                    .into(),
            );
        }
        return Ok(None);
    };
    let evaluation = evaluate_cached(terrain);
    if evaluation.has_errors() {
        let details = evaluation
            .issues
            .iter()
            .filter(|issue| issue.is_error())
            .map(|issue| issue.message.as_str())
            .collect::<Vec<_>>()
            .join("; ");
        return Err(format!(
            "Terrain evaluation is invalid; fix the grading/survey errors before exporting: {details}"
        ));
    }
    Ok(Some(evaluation))
}

fn plan_view(
    home: &Home,
    view: &DrawingView,
    level_id: Option<&ObjectId>,
    site: bool,
    evaluation: Option<&TerrainEvaluation>,
) -> ViewDrawing {
    let mut model = home.clone();
    if site {
        model.selected_level_id = model.levels.first().map(|level| level.id.clone());
        model.furniture.clear();
        model.rooms.clear();
        for wall in &mut model.walls {
            wall.level_id = None;
        }
        if let Some(terrain) = &mut model.terrain {
            terrain.display.show_existing_contours = view.layers.existing_contours;
            terrain.display.show_proposed_contours = view.layers.proposed_contours;
            terrain.display.show_spot_elevations = view.layers.spot_elevations;
            terrain.display.show_grade_arrows = view.layers.grade_arrows;
            terrain.display.show_grade_limits = view.layers.grade_limits;
            terrain.display.show_retaining_walls = view.layers.retaining_walls;
            terrain.display.show_paths = view.layers.paths;
            terrain.display.show_survey = view.layers.survey;
        }
    } else {
        model.selected_level_id = level_id.cloned();
        model.terrain = None;
    }
    if !view.layers.building {
        model.walls.clear();
        model.rooms.clear();
    }
    if !view.layers.dimensions {
        model.dimension_lines.clear();
    }
    if !view.layers.annotations {
        model.labels.clear();
    }
    let bounds = plan_bounds(&model, evaluation);
    let model_rect = ModelRect::new(
        Vec2::new(bounds.min[0] as f32, bounds.min[1] as f32),
        Vec2::new(bounds.max[0] as f32, bounds.max[1] as f32),
    );
    let list = PlanDisplayList::from_home(
        &model,
        PlanViewport::new(model_rect, 1.0),
        &PlanDisplayOptions {
            grid_visible: false,
            other_levels_opacity: None,
            compass: CompassDisplay {
                visible: site,
                ..CompassDisplay::from(&home.compass)
            },
            ..PlanDisplayOptions::default()
        },
    );
    let mut drawing = ViewDrawing::new(view.name.clone());
    drawing.bounds = bounds;
    drawing.plan = Some(list);
    drawing
}

fn plan_bounds(home: &Home, evaluation: Option<&TerrainEvaluation>) -> ViewBounds {
    let mut points = Vec::new();
    for wall in &home.walls {
        points.extend(
            home.wall_plan_points(wall)
                .into_iter()
                .map(|point| [f64::from(point.x), f64::from(point.y)]),
        );
    }
    for room in &home.rooms {
        points.extend(
            room.points
                .iter()
                .map(|point| [f64::from(point.x), f64::from(point.y)]),
        );
    }
    if let Some(site) = &home.site {
        points.extend(
            site.corners()
                .into_iter()
                .map(|point| [f64::from(point.x), f64::from(point.y)]),
        );
    }
    if let Some(evaluation) = evaluation {
        for surface in [&evaluation.existing, &evaluation.proposed]
            .into_iter()
            .flatten()
        {
            if let Some((min, max)) = surface.bounds() {
                points.extend([[min.x, min.y], [max.x, max.y]]);
            }
        }
    }
    ViewBounds::from_points(points)
        .unwrap_or(ViewBounds {
            min: [-100.0, -100.0],
            max: [100.0, 100.0],
        })
        .padded(50.0)
}

#[allow(clippy::too_many_arguments)]
fn section_view(
    home: &Home,
    view: &DrawingView,
    identifier: &str,
    start: PlanPoint,
    end: PlanPoint,
    look: Side,
    depth_cm: f64,
    evaluation: Option<&TerrainEvaluation>,
    unit: LengthUnitSystem,
) -> Result<ViewDrawing, String> {
    let Some(basis) = LineBasis::new(start, end) else {
        return Err("Section cut line must have two distinct points".into());
    };
    let mut drawing = ViewDrawing::new(view.name.clone());
    let mut cut_intervals = Vec::new();
    let mut building_interior_intervals = Vec::new();
    let mut projected = Vec::new();
    for wall in &home.walls {
        if !view.layers.building {
            break;
        }
        let polygon = wall_polygon(home, wall);
        let intervals = line_polygon_intervals(start, end, &polygon);
        let (bottom, top_start, top_end) = wall_vertical_extents(home, wall);
        if intervals.is_empty() {
            let center = PlanPoint::new(
                f64::from(wall.x_start + wall.x_end) * 0.5,
                f64::from(wall.y_start + wall.y_end) * 0.5,
            );
            let signed_depth = basis.signed_depth(center) * look_sign(look);
            if signed_depth >= -EPSILON && signed_depth <= depth_cm {
                let x0 = basis.station(PlanPoint::new(
                    f64::from(wall.x_start),
                    f64::from(wall.y_start),
                ));
                let x1 =
                    basis.station(PlanPoint::new(f64::from(wall.x_end), f64::from(wall.y_end)));
                projected.push((
                    signed_depth,
                    vec![[x0, bottom], [x1, bottom], [x1, top_end], [x0, top_start]],
                ));
            }
            continue;
        }
        for (x0, x1) in intervals {
            cut_intervals.push((x0, x1));
            let cut_point = basis.point_at((x0 + x1) * 0.5);
            let wall_start = PlanPoint::new(f64::from(wall.x_start), f64::from(wall.y_start));
            let wall_vector = PlanPoint::new(
                f64::from(wall.x_end - wall.x_start),
                f64::from(wall.y_end - wall.y_start),
            );
            let wall_length_squared = dot(wall_vector, wall_vector);
            let wall_t = if wall_length_squared <= EPSILON {
                0.0
            } else {
                (dot(
                    PlanPoint::new(cut_point.x - wall_start.x, cut_point.y - wall_start.y),
                    wall_vector,
                ) / wall_length_squared)
                    .clamp(0.0, 1.0)
            };
            let top = top_start + (top_end - top_start) * wall_t;
            drawing.polyline(
                vec![[x0, bottom], [x1, bottom], [x1, top], [x0, top]],
                true,
                PrimitiveClass::Cut,
                Some(ViewFill::CutPoche),
            );
        }
    }

    let cut_wall_primitives = std::mem::take(&mut drawing.primitives);
    projected.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(Ordering::Equal));
    for (_, polygon) in projected {
        drawing.polyline(
            polygon,
            true,
            PrimitiveClass::Visible,
            Some(ViewFill::WhiteMask),
        );
    }

    for opening in door_windows(&home.furniture) {
        if !view.layers.building {
            break;
        }
        let polygon = opening
            .points()
            .into_iter()
            .map(|point| PlanPoint::new(f64::from(point.x), f64::from(point.y)))
            .collect::<Vec<_>>();
        if !line_polygon_intervals(start, end, &polygon).is_empty() {
            continue;
        }
        let center = PlanPoint::new(f64::from(opening.x), f64::from(opening.y));
        let signed_depth = basis.signed_depth(center) * look_sign(look);
        if signed_depth < -EPSILON || signed_depth > depth_cm {
            continue;
        }
        let (x0, x1) = polygon
            .iter()
            .map(|point| basis.station(*point))
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(min, max), x| {
                (min.min(x), max.max(x))
            });
        let level_z = level_for(home, opening.level_id.as_ref())
            .map_or(0.0, |level| f64::from(level.elevation));
        let sill = level_z + f64::from(opening.elevation);
        let head = sill + f64::from(opening.height_in_plan.unwrap_or(opening.height));
        drawing.polyline(
            vec![[x0, sill], [x1, sill], [x1, head], [x0, head]],
            true,
            PrimitiveClass::Visible,
            Some(ViewFill::WhiteMask),
        );
    }
    drawing.primitives.extend(cut_wall_primitives);

    for room in &home.rooms {
        if !view.layers.building {
            break;
        }
        let polygon = room
            .points
            .iter()
            .map(|point| PlanPoint::new(f64::from(point.x), f64::from(point.y)))
            .collect::<Vec<_>>();
        let intervals = line_polygon_intervals(start, end, &polygon);
        building_interior_intervals.extend(intervals.iter().copied());
        if !room.floor_visible {
            continue;
        }
        let Some(level) = level_for(home, room.level_id.as_ref()) else {
            continue;
        };
        for (x0, x1) in intervals {
            let top = f64::from(level.elevation);
            let bottom = top - f64::from(level.floor_thickness);
            drawing.polyline(
                vec![[x0, bottom], [x1, bottom], [x1, top], [x0, top]],
                true,
                PrimitiveClass::Cut,
                Some(ViewFill::CutPoche),
            );
        }
    }

    for opening in door_windows(&home.furniture) {
        if !view.layers.building {
            break;
        }
        let polygon = opening
            .points()
            .into_iter()
            .map(|point| PlanPoint::new(f64::from(point.x), f64::from(point.y)))
            .collect::<Vec<_>>();
        let level_z = level_for(home, opening.level_id.as_ref())
            .map_or(0.0, |level| f64::from(level.elevation));
        let sill = level_z + f64::from(opening.elevation);
        let head = sill + f64::from(opening.height_in_plan.unwrap_or(opening.height));
        for (x0, x1) in line_polygon_intervals(start, end, &polygon) {
            drawing.polyline(
                vec![[x0, sill], [x1, sill], [x1, head], [x0, head]],
                true,
                PrimitiveClass::Visible,
                Some(ViewFill::WhiteMask),
            );
        }
    }

    let building_marker_x = cut_intervals
        .iter()
        .chain(&building_interior_intervals)
        .map(|(start, _)| *start)
        .reduce(f64::min)
        .unwrap_or(0.0)
        - 80.0;
    if let Some(evaluation) = evaluation {
        if view.layers.retaining_walls {
            let datum_reference_cm = home
                .active_terrain()
                .map_or(0.0, |terrain| terrain.datum.reference_elevation_cm);
            for wall in &evaluation.retaining_walls {
                draw_retaining_cut(
                    &mut drawing,
                    wall,
                    start,
                    end,
                    &basis,
                    &mut cut_intervals,
                    datum_reference_cm,
                    unit,
                );
            }
        }
        let mut ground_gaps = cut_intervals.clone();
        ground_gaps.extend(building_interior_intervals.iter().copied());
        for excavation in &evaluation.excavations {
            ground_gaps.extend(line_polygon_intervals(start, end, excavation));
        }
        let ground_gaps = merge_intervals(ground_gaps);
        let base = terrain_base(evaluation, home);
        if view.layers.existing_ground {
            if let Some(surface) = &evaluation.existing {
                for run in surface.section(start, end) {
                    let points = clip_profile(&run.points, &ground_gaps);
                    for points in points {
                        drawing.polyline(points, false, PrimitiveClass::GroundExisting, None);
                    }
                }
            }
        }
        if view.layers.proposed_ground {
            if let Some(surface) = &evaluation.proposed {
                for run in surface.section(start, end) {
                    for points in clip_profile(&run.points, &ground_gaps) {
                        drawing.polyline(
                            points.clone(),
                            false,
                            PrimitiveClass::GroundProposed,
                            None,
                        );
                        if points.len() >= 2 {
                            let mut earth = points;
                            let last_x = earth.last().map_or(0.0, |point| point[0]);
                            let first_x = earth.first().map_or(0.0, |point| point[0]);
                            earth.push([last_x, base]);
                            earth.push([first_x, base]);
                            drawing.polyline(
                                earth,
                                true,
                                PrimitiveClass::Background,
                                Some(ViewFill::EarthHatch),
                            );
                        }
                    }
                }
            }
        }
    }

    if view.layers.building && view.layers.hidden_lines == HiddenLineStyle::Dashed {
        for wall in &home.walls {
            let center = PlanPoint::new(
                f64::from(wall.x_start + wall.x_end) * 0.5,
                f64::from(wall.y_start + wall.y_end) * 0.5,
            );
            let signed_depth = basis.signed_depth(center) * look_sign(look);
            if signed_depth > 0.0 && signed_depth <= depth_cm {
                let bottom = wall_vertical_extents(home, wall).0;
                drawing.polyline(
                    vec![
                        [
                            basis.station(PlanPoint::new(
                                f64::from(wall.x_start),
                                f64::from(wall.y_start),
                            )),
                            bottom,
                        ],
                        [
                            basis.station(PlanPoint::new(
                                f64::from(wall.x_end),
                                f64::from(wall.y_end),
                            )),
                            bottom,
                        ],
                    ],
                    false,
                    PrimitiveClass::Hidden,
                    None,
                );
            }
        }
    }

    if view.layers.dimensions {
        add_level_markers(home, evaluation, &mut drawing, building_marker_x, unit);
    }
    drawing.text(
        [basis.length * 0.5, drawing_top(home, evaluation) + 60.0],
        section_title(identifier, &view.name),
        4.0,
        [0.0, 0.0],
    );
    Ok(drawing)
}

fn elevation_view(
    home: &Home,
    view: &DrawingView,
    facing: f64,
    ground: GroundSampling,
    depth_cm: f64,
    evaluation: Option<&TerrainEvaluation>,
    unit: LengthUnitSystem,
) -> Result<ViewDrawing, String> {
    if !facing.is_finite() || !depth_cm.is_finite() || depth_cm <= 0.0 {
        return Err(
            "Elevation direction and depth must be finite, with depth greater than zero".into(),
        );
    }
    let direction = PlanPoint::new(facing.cos(), facing.sin());
    let horizontal = PlanPoint::new(-direction.y, direction.x);
    let project_x = |point: PlanPoint| dot(point, horizontal);
    let project_depth = |point: PlanPoint| dot(point, direction);
    let building_points = home
        .walls
        .iter()
        .flat_map(|wall| wall_polygon(home, wall))
        .collect::<Vec<_>>();
    let nearest_depth = building_points
        .iter()
        .map(|point| project_depth(*point))
        .reduce(f64::min)
        .unwrap_or(0.0);
    let mut faces = Vec::new();
    for wall in &home.walls {
        if !view.layers.building {
            break;
        }
        let start = PlanPoint::new(f64::from(wall.x_start), f64::from(wall.y_start));
        let end = PlanPoint::new(f64::from(wall.x_end), f64::from(wall.y_end));
        let depth = (project_depth(start) + project_depth(end)) * 0.5;
        if depth + EPSILON < nearest_depth || depth > nearest_depth + depth_cm {
            continue;
        }
        let (bottom, top_start, top_end) = wall_vertical_extents(home, wall);
        faces.push(ElevationFace {
            depth,
            host_wall_id: Some(wall.id.clone()),
            polygon: vec![
                [project_x(start), bottom],
                [project_x(end), bottom],
                [project_x(end), top_end],
                [project_x(start), top_start],
            ],
        });
    }
    if let Some(evaluation) = evaluation
        && view.layers.retaining_walls
    {
        for wall in &evaluation.retaining_walls {
            let vertices = wall.body.iter().flatten().collect::<Vec<_>>();
            let depth = vertices
                .iter()
                .map(|point| project_depth(point.plan()))
                .sum::<f64>()
                / vertices.len().max(1) as f64;
            if depth + EPSILON < nearest_depth || depth > nearest_depth + depth_cm {
                continue;
            }
            let polygon = convex_hull_2d(
                vertices
                    .iter()
                    .map(|point| [project_x(point.plan()), point.z])
                    .collect(),
            );
            if polygon.len() >= 3 {
                faces.push(ElevationFace {
                    depth,
                    host_wall_id: None,
                    polygon,
                });
            }
        }
    }
    faces.sort_by(|a, b| b.depth.partial_cmp(&a.depth).unwrap_or(Ordering::Equal));

    let mut drawing = ViewDrawing::new(view.name.clone());
    let openings = door_windows(&home.furniture)
        .into_iter()
        .filter_map(|opening| {
            let host = opening_host_wall(home, opening)?;
            let center = PlanPoint::new(f64::from(opening.x), f64::from(opening.y));
            let depth = project_depth(center);
            if depth + EPSILON < nearest_depth || depth > nearest_depth + depth_cm {
                return None;
            }
            let points = opening.points();
            let (x0, x1) = points
                .iter()
                .map(|point| project_x(PlanPoint::new(f64::from(point.x), f64::from(point.y))))
                .fold((f64::INFINITY, f64::NEG_INFINITY), |(min, max), x| {
                    (min.min(x), max.max(x))
                });
            let level_z = level_for(home, opening.level_id.as_ref())
                .map_or(0.0, |level| f64::from(level.elevation));
            let sill = level_z + f64::from(opening.elevation);
            let head = sill + f64::from(opening.height_in_plan.unwrap_or(opening.height));
            let polygon = vec![[x0, sill], [x1, sill], [x1, head], [x0, head]];
            let center_2d = [(x0 + x1) * 0.5, (sill + head) * 0.5];
            let occluded = faces.iter().any(|face| {
                face.host_wall_id.as_ref() != Some(&host.id)
                    && face.depth < depth - EPSILON
                    && point_in_view_polygon(center_2d, &face.polygon)
            });
            Some(ProjectedOpening {
                host_wall_id: host.id.clone(),
                polygon,
                occluded,
            })
        })
        .collect::<Vec<_>>();
    for face in &faces {
        drawing.polyline(
            face.polygon.clone(),
            true,
            PrimitiveClass::Visible,
            Some(ViewFill::WhiteMask),
        );
        if let Some(host_wall_id) = &face.host_wall_id {
            for opening in openings
                .iter()
                .filter(|opening| &opening.host_wall_id == host_wall_id)
            {
                if opening.occluded {
                    continue;
                } else {
                    drawing.polyline(
                        opening.polygon.clone(),
                        true,
                        PrimitiveClass::Visible,
                        Some(ViewFill::WhiteMask),
                    );
                }
            }
        }
    }
    if view.layers.hidden_lines == HiddenLineStyle::Dashed {
        for opening in openings.iter().filter(|opening| opening.occluded) {
            drawing.polyline(opening.polygon.clone(), true, PrimitiveClass::Hidden, None);
        }
    }

    if let Some(evaluation) = evaluation {
        let (trace_start, trace_end, note) = elevation_ground_trace(
            home,
            evaluation,
            horizontal,
            direction,
            nearest_depth,
            ground,
        );
        drawing.ground_sampling_note = Some(note.clone());
        drawing.text(
            [project_x(trace_start), terrain_base(evaluation, home)],
            note,
            2.5,
            [0.0, -4.0],
        );
        let ground_gaps = ground_profile_gaps(home, evaluation, trace_start, trace_end);
        let trace_length = trace_start.distance(trace_end);
        let mut ground_lines = Vec::new();
        for (target, class, visible) in [
            (
                TerrainTarget::Existing,
                PrimitiveClass::GroundExisting,
                view.layers.existing_ground,
            ),
            (
                TerrainTarget::Proposed,
                PrimitiveClass::GroundProposed,
                view.layers.proposed_ground,
            ),
        ] {
            if !visible {
                continue;
            }
            if let Some(surface) = evaluation.surface(target) {
                for run in surface.section(trace_start, trace_end) {
                    for points in clip_profile(&run.points, &ground_gaps) {
                        let points: Vec<[f64; 2]> = points
                            .iter()
                            .map(|point| {
                                let t = point[0] / trace_length;
                                let plan = lerp(trace_start, trace_end, t);
                                [project_x(plan), point[1]]
                            })
                            .collect();
                        ground_lines.push((target, class, points));
                    }
                }
            }
        }
        let hatch_target = if view.layers.proposed_ground && evaluation.proposed.is_some() {
            TerrainTarget::Proposed
        } else {
            TerrainTarget::Existing
        };
        let base = terrain_base(evaluation, home);
        for (_, _, points) in ground_lines
            .iter()
            .filter(|(target, _, _)| *target == hatch_target)
        {
            if points.len() >= 2 {
                let mut earth = points.clone();
                let first_x = earth.first().map_or(0.0, |point| point[0]);
                let last_x = earth.last().map_or(0.0, |point| point[0]);
                earth.push([last_x, base]);
                earth.push([first_x, base]);
                drawing.polyline(
                    earth,
                    true,
                    PrimitiveClass::Background,
                    Some(ViewFill::EarthHatch),
                );
            }
        }
        for (_, class, points) in ground_lines {
            drawing.polyline(points, false, class, None);
        }
    }
    if view.layers.building && view.layers.hidden_lines == HiddenLineStyle::Dashed {
        for wall in &home.walls {
            let start = PlanPoint::new(f64::from(wall.x_start), f64::from(wall.y_start));
            let end = PlanPoint::new(f64::from(wall.x_end), f64::from(wall.y_end));
            let bottom = wall_vertical_extents(home, wall).0;
            drawing.polyline(
                vec![[project_x(start), bottom], [project_x(end), bottom]],
                false,
                PrimitiveClass::Hidden,
                None,
            );
        }
    }
    let marker_x = building_points
        .iter()
        .map(|point| project_x(*point))
        .reduce(f64::min)
        .unwrap_or(0.0)
        - 80.0;
    if view.layers.dimensions {
        add_level_markers(home, evaluation, &mut drawing, marker_x, unit);
    }
    drawing.text(
        [marker_x + 80.0, drawing_top(home, evaluation) + 60.0],
        format!("{} — furniture omitted", view.name),
        4.0,
        [0.0, 0.0],
    );
    Ok(drawing)
}

fn profile_view(
    home: &Home,
    view: &DrawingView,
    control_id: &ObjectId,
    evaluation: Option<&TerrainEvaluation>,
    unit: LengthUnitSystem,
) -> Result<ViewDrawing, String> {
    let Some(evaluation) = evaluation else {
        return Err("Profile view requires evaluated terrain".into());
    };
    let terrain = home
        .active_terrain()
        .ok_or_else(|| "Profile view requires an enabled terrain and valid Site".to_owned())?;
    let mut drawing = ViewDrawing::new(view.name.clone());
    if let Some(path) = evaluation.paths.iter().find(|path| &path.id == control_id) {
        let authored_profile = terrain.control(control_id).and_then(|control| {
            if let sh3d_core::terrain::GradingKind::Path(path) = &control.kind {
                Some(&path.profile)
            } else {
                None
            }
        });
        if view.layers.proposed_ground {
            draw_path_profile(
                &mut drawing,
                path,
                authored_profile,
                terrain.display.slope_unit,
                terrain.datum.reference_elevation_cm,
                unit,
            );
        }
        if view.layers.existing_ground
            && let Some(existing) = &evaluation.existing
        {
            let gaps = polyline_ground_gaps(
                home,
                evaluation,
                &path.strip.centerline,
                &path.strip.stations,
            );
            for run in existing.profile_along(&path.strip.centerline) {
                for points in clip_profile(&run.points, &gaps) {
                    drawing.polyline(points, false, PrimitiveClass::GroundExisting, None);
                }
            }
        }
    } else if let Some(wall) = evaluation
        .retaining_walls
        .iter()
        .find(|wall| &wall.id == control_id)
    {
        if view.layers.proposed_ground {
            drawing.polyline(
                wall.strip
                    .stations
                    .iter()
                    .zip(&wall.top)
                    .map(|(station, z)| [*station, *z])
                    .collect(),
                false,
                PrimitiveClass::GroundProposed,
                None,
            );
            drawing.polyline(
                wall.strip
                    .stations
                    .iter()
                    .zip(&wall.base)
                    .map(|(station, z)| [*station, *z])
                    .collect(),
                false,
                PrimitiveClass::Visible,
                None,
            );
        }
        if view.layers.existing_ground
            && let Some(existing) = &evaluation.existing
        {
            let gaps = polyline_ground_gaps(
                home,
                evaluation,
                &wall.strip.centerline,
                &wall.strip.stations,
            );
            for run in existing.profile_along(&wall.strip.centerline) {
                for points in clip_profile(&run.points, &gaps) {
                    drawing.polyline(points, false, PrimitiveClass::GroundExisting, None);
                }
            }
        }
    } else {
        return Err(format!(
            "Profile control {} no longer exists; choose a GradePath or RetainingWall",
            control_id.as_str()
        ));
    }
    let length = drawing
        .primitives
        .iter()
        .filter_map(|primitive| match primitive {
            ViewPrimitive::Polyline { points_cm, .. } => {
                points_cm.iter().map(|point| point[0]).reduce(f64::max)
            }
            _ => None,
        })
        .reduce(f64::max)
        .unwrap_or(0.0);
    let bottom = terrain_base(evaluation, home);
    if view.layers.dimensions {
        let spacing = profile_tick_spacing_cm(length);
        let mut station = 0.0;
        while station <= length + EPSILON {
            drawing.polyline(
                vec![[station, bottom], [station, bottom + 20.0]],
                false,
                PrimitiveClass::Dimension,
                None,
            );
            drawing.text(
                [station, bottom],
                format_chainage_cm(station),
                2.2,
                [0.0, -3.0],
            );
            station += spacing;
        }
    }
    drawing.text(
        [length * 0.5, drawing_top(home, Some(evaluation)) + 50.0],
        format!(
            "{} — station/elevation, vertical exaggeration 1:1",
            view.name
        ),
        3.5,
        [0.0, 0.0],
    );
    Ok(drawing)
}

fn draw_path_profile(
    drawing: &mut ViewDrawing,
    path: &PathGeometry,
    authored_profile: Option<&Profile>,
    slope_unit: SlopeUnit,
    datum_reference_cm: f64,
    unit: LengthUnitSystem,
) {
    let proposed = path
        .strip
        .stations
        .iter()
        .zip(&path.center_z)
        .map(|(station, z)| [*station, *z])
        .collect::<Vec<_>>();
    drawing.polyline(
        proposed.clone(),
        false,
        PrimitiveClass::GroundProposed,
        None,
    );
    let fallback;
    let profile = if let Some(profile) = authored_profile {
        profile
    } else {
        fallback = Profile {
            stations: path
                .strip
                .stations
                .iter()
                .zip(&path.center_z)
                .map(|(station, elevation)| sh3d_core::terrain::ProfileStation {
                    station: *station,
                    elevation: *elevation,
                })
                .collect(),
            interpolation: Default::default(),
        };
        &fallback
    };
    let mut occupied = Vec::new();
    for interval in profile.stations.windows(2) {
        let run = interval[1].station - interval[0].station;
        if run <= EPSILON {
            continue;
        }
        let station = (interval[0].station + interval[1].station) * 0.5;
        let elevation = profile
            .elevation_at(station)
            .unwrap_or((interval[0].elevation + interval[1].elevation) * 0.5);
        let text = format_grade(
            Some((interval[1].elevation - interval[0].elevation) / run),
            slope_unit,
        );
        if let Some(offset_mm) =
            collision_avoiding_label_offset(station, elevation, &text, &mut occupied)
        {
            drawing.text([station, elevation], text, 2.5, offset_mm);
        }
    }
    for (index, point) in [proposed.first(), proposed.last()]
        .into_iter()
        .flatten()
        .enumerate()
    {
        drawing.text(
            *point,
            format!(
                "EL {} / {} {}",
                format_elevation(point[1], unit, true),
                format_elevation(datum_reference_cm + point[1], unit, false),
                elevation_unit_suffix(unit)
            ),
            2.5,
            if index == 0 { [-30.0, 3.0] } else { [3.0, 3.0] },
        );
    }
}

fn profile_tick_spacing_cm(length: f64) -> f64 {
    if length <= 10_000.0 {
        500.0
    } else if length <= 50_000.0 {
        1_000.0
    } else {
        5_000.0
    }
}

fn format_chainage_cm(station_cm: f64) -> String {
    let total_metres = (station_cm / 100.0).round().max(0.0) as u64;
    format!("{}+{:03}", total_metres / 1000, total_metres % 1000)
}

fn collision_avoiding_label_offset(
    x: f64,
    y: f64,
    text: &str,
    occupied: &mut Vec<[f64; 4]>,
) -> Option<[f64; 2]> {
    let width = text.chars().count() as f64 * 16.0;
    let height = 35.0;
    for (lane, offset_mm) in [(0.0, 3.0), (55.0, 7.0), (-55.0, -3.0)] {
        let bounds = [
            x - width * 0.5,
            y + lane - height * 0.5,
            x + width * 0.5,
            y + lane + height * 0.5,
        ];
        if occupied.iter().all(|other| {
            bounds[2] <= other[0]
                || bounds[0] >= other[2]
                || bounds[3] <= other[1]
                || bounds[1] >= other[3]
        }) {
            occupied.push(bounds);
            return Some([0.0, offset_mm]);
        }
    }
    None
}

fn draw_retaining_cut(
    drawing: &mut ViewDrawing,
    wall: &RetainingWallGeometry,
    start: PlanPoint,
    end: PlanPoint,
    basis: &LineBasis,
    cut_intervals: &mut Vec<(f64, f64)>,
    datum_reference_cm: f64,
    unit: LengthUnitSystem,
) {
    let footprint = wall.strip.footprint();
    for (x0, x1) in line_polygon_intervals(start, end, &footprint) {
        let cut_point = basis.point_at((x0 + x1) * 0.5);
        let station =
            nearest_polyline_station(&wall.strip.centerline, &wall.strip.stations, cut_point);
        let top = interpolate_station(&wall.strip.stations, &wall.top, station).unwrap_or(0.0);
        let base = interpolate_station(&wall.strip.stations, &wall.base, station).unwrap_or(0.0);
        drawing.polyline(
            vec![[x0, base], [x1, base], [x1, top], [x0, top]],
            true,
            PrimitiveClass::Cut,
            Some(ViewFill::CutPoche),
        );
        drawing.text(
            [(x0 + x1) * 0.5, top],
            format!(
                "RW TOP {} / ABS {} {} | BASE {} / ABS {} {}",
                format_elevation(top, unit, true),
                format_elevation(datum_reference_cm + top, unit, false),
                elevation_unit_suffix(unit),
                format_elevation(base, unit, true),
                format_elevation(datum_reference_cm + base, unit, false),
                elevation_unit_suffix(unit)
            ),
            2.2,
            [0.0, 3.0],
        );
        cut_intervals.push((x0, x1));
    }
}

fn elevation_ground_trace(
    home: &Home,
    evaluation: &TerrainEvaluation,
    horizontal: PlanPoint,
    direction: PlanPoint,
    nearest_depth: f64,
    ground: GroundSampling,
) -> (PlanPoint, PlanPoint, String) {
    match ground {
        GroundSampling::Trace { start, end } => (
            start,
            end,
            format!(
                "Ground sampled on declared trace ({:.2},{:.2})–({:.2},{:.2}) m",
                start.x / 100.0,
                start.y / 100.0,
                end.x / 100.0,
                end.y / 100.0
            ),
        ),
        GroundSampling::FacadeOffset { offset_cm } => {
            let mut range = home
                .walls
                .iter()
                .flat_map(|wall| wall_polygon(home, wall))
                .map(|point| dot(point, horizontal))
                .fold((f64::INFINITY, f64::NEG_INFINITY), |(min, max), x| {
                    (min.min(x), max.max(x))
                });
            for surface in [&evaluation.existing, &evaluation.proposed]
                .into_iter()
                .flatten()
            {
                if let Some((min, max)) = surface.bounds() {
                    for point in [
                        min,
                        PlanPoint::new(max.x, min.y),
                        max,
                        PlanPoint::new(min.x, max.y),
                    ] {
                        let x = dot(point, horizontal);
                        range.0 = range.0.min(x);
                        range.1 = range.1.max(x);
                    }
                }
            }
            if !range.0.is_finite() {
                range = (-500.0, 500.0);
            }
            let depth = nearest_depth - offset_cm;
            let point = |x: f64| {
                PlanPoint::new(
                    horizontal.x * x + direction.x * depth,
                    horizontal.y * x + direction.y * depth,
                )
            };
            (
                point(range.0),
                point(range.1),
                format!(
                    "Ground sampled {:.2} m in front of nearest facade",
                    offset_cm / 100.0
                ),
            )
        }
    }
}

fn add_level_markers(
    home: &Home,
    evaluation: Option<&TerrainEvaluation>,
    drawing: &mut ViewDrawing,
    x: f64,
    unit: LengthUnitSystem,
) {
    let datum = home
        .active_terrain()
        .map_or(0.0, |terrain| terrain.datum.reference_elevation_cm);
    for level in &home.levels {
        let z = f64::from(level.elevation);
        drawing.polyline(
            vec![[x, z], [x + 50.0, z]],
            false,
            PrimitiveClass::Dimension,
            None,
        );
        drawing.text(
            [x - 350.0, z],
            format!(
                "{} FFL {} / ABS {} {}",
                level.name,
                format_elevation(z, unit, true),
                format_elevation(datum + z, unit, false),
                elevation_unit_suffix(unit)
            ),
            2.5,
            [0.0, 1.0],
        );
    }
    if home.levels.is_empty() && evaluation.is_none() {
        drawing.text([x, 0.0], "FFL ±0.00", 2.5, [0.0, 0.0]);
    }
}

fn apply_annotations(
    home: &Home,
    view: &DrawingView,
    evaluation: Option<&TerrainEvaluation>,
    drawing: &mut ViewDrawing,
    unit: LengthUnitSystem,
) {
    if !view.layers.annotations {
        return;
    }
    let Some(set) = &home.drawing_set else {
        return;
    };
    for annotation in set
        .annotations
        .iter()
        .filter(|item| item.view_id == view.id)
    {
        let (text, warning) = match &annotation.kind {
            AnnotationKind::Note { text } => (text.clone(), None),
            AnnotationKind::SpotElevation { target } => {
                let sampled =
                    annotation_plan_anchor(home, &view.kind, annotation.anchor, evaluation)
                        .and_then(|point| evaluation?.surface(*target)?.sample(point));
                match sampled {
                    Some(z) => {
                        let absolute = home
                            .active_terrain()
                            .map_or(z, |terrain| terrain.datum.absolute_elevation_cm(z));
                        (
                            format!(
                                "EL {} / ABS {} {}",
                                format_elevation(z, unit, true),
                                format_elevation(absolute, unit, false),
                                elevation_unit_suffix(unit)
                            ),
                            None,
                        )
                    }
                    None => (
                        "?? missing terrain elevation".into(),
                        Some(format!(
                            "annotation {} has no current terrain sample",
                            annotation.id
                        )),
                    ),
                }
            }
            AnnotationKind::LevelMarker { level_id } => match level_for(home, Some(level_id)) {
                Some(level) => (
                    format!(
                        "{} FFL {} {}",
                        level.name,
                        format_elevation(f64::from(level.elevation), unit, true),
                        elevation_unit_suffix(unit)
                    ),
                    None,
                ),
                None => (
                    "?? missing Level".into(),
                    Some(format!(
                        "annotation {} references deleted Level {}",
                        annotation.id, level_id
                    )),
                ),
            },
            AnnotationKind::ControlLabel { control_id } => {
                match home
                    .active_terrain()
                    .and_then(|terrain| terrain.control(control_id))
                {
                    Some(control) => (control.display_name(), None),
                    None => (
                        "?? missing Control".into(),
                        Some(format!(
                            "annotation {} references deleted grading control {}",
                            annotation.id, control_id
                        )),
                    ),
                }
            }
        };
        if let Some(warning) = warning {
            drawing.warnings.push(warning);
        }
        drawing.text(annotation.anchor, text, 2.5, annotation.offset_mm);
    }
}

fn annotation_plan_anchor(
    home: &Home,
    kind: &DrawingViewKind,
    anchor: [f64; 2],
    evaluation: Option<&TerrainEvaluation>,
) -> Option<PlanPoint> {
    match kind {
        DrawingViewKind::FloorPlan { .. } | DrawingViewKind::SitePlan => {
            Some(PlanPoint::new(anchor[0], anchor[1]))
        }
        DrawingViewKind::Section { start, end, .. } => {
            let basis = LineBasis::new(*start, *end)?;
            Some(basis.point_at(anchor[0]))
        }
        DrawingViewKind::Elevation { facing, ground, .. } => {
            let evaluation = evaluation?;
            let direction = PlanPoint::new(facing.cos(), facing.sin());
            let horizontal = PlanPoint::new(-direction.y, direction.x);
            let nearest_depth = home
                .walls
                .iter()
                .flat_map(|wall| wall_polygon(home, wall))
                .map(|point| dot(point, direction))
                .reduce(f64::min)
                .unwrap_or(0.0);
            let (start, end, _) = elevation_ground_trace(
                home,
                evaluation,
                horizontal,
                direction,
                nearest_depth,
                *ground,
            );
            let x0 = dot(start, horizontal);
            let x1 = dot(end, horizontal);
            let t = if (x1 - x0).abs() <= EPSILON {
                0.0
            } else {
                (anchor[0] - x0) / (x1 - x0)
            };
            Some(lerp(start, end, t))
        }
        DrawingViewKind::Profile { control_id } => {
            let evaluation = evaluation?;
            if let Some(path) = evaluation.paths.iter().find(|path| &path.id == control_id) {
                point_at_station(&path.strip.centerline, &path.strip.stations, anchor[0])
            } else {
                let wall = evaluation
                    .retaining_walls
                    .iter()
                    .find(|wall| &wall.id == control_id)?;
                point_at_station(&wall.strip.centerline, &wall.strip.stations, anchor[0])
            }
        }
        _ => None,
    }
}

fn wall_vertical_extents(home: &Home, wall: &Wall) -> (f64, f64, f64) {
    let level = level_for(home, wall.level_id.as_ref());
    let bottom = level.map_or(0.0, |level| f64::from(level.elevation));
    let default_height = level.map_or(f64::from(home.wall_height), |level| f64::from(level.height));
    let start_height = wall.height.map_or(default_height, f64::from);
    let end_height = wall.height_at_end.map_or(start_height, f64::from);
    (bottom, bottom + start_height, bottom + end_height)
}

fn wall_polygon(home: &Home, wall: &Wall) -> Vec<PlanPoint> {
    home.wall_plan_points(wall)
        .into_iter()
        .map(|point| PlanPoint::new(f64::from(point.x), f64::from(point.y)))
        .collect()
}

fn opening_host_wall<'a>(home: &'a Home, opening: &HomePieceOfFurniture) -> Option<&'a Wall> {
    let center = PlanPoint::new(f64::from(opening.x), f64::from(opening.y));
    home.walls
        .iter()
        .filter(|wall| {
            wall.level_id.is_none()
                || opening.level_id.is_none()
                || wall.level_id == opening.level_id
        })
        .filter_map(|wall| {
            let polygon = wall_polygon(home, wall);
            let distance = if point_in_polygon(center, &polygon) {
                0.0
            } else {
                polygon
                    .iter()
                    .copied()
                    .zip(polygon.iter().copied().cycle().skip(1))
                    .take(polygon.len())
                    .map(|(start, end)| point_segment_distance(center, start, end))
                    .reduce(f64::min)
                    .unwrap_or(f64::INFINITY)
            };
            let reach = f64::from(opening.depth_in_plan.unwrap_or(opening.depth)) * 0.5 + 2.0;
            (distance <= reach).then_some((distance, wall))
        })
        .min_by(|left, right| left.0.partial_cmp(&right.0).unwrap_or(Ordering::Equal))
        .map(|(_, wall)| wall)
}

fn point_segment_distance(point: PlanPoint, start: PlanPoint, end: PlanPoint) -> f64 {
    let segment = PlanPoint::new(end.x - start.x, end.y - start.y);
    let length_squared = dot(segment, segment);
    if length_squared <= EPSILON {
        return point.distance(start);
    }
    let relative = PlanPoint::new(point.x - start.x, point.y - start.y);
    let t = (dot(relative, segment) / length_squared).clamp(0.0, 1.0);
    point.distance(lerp(start, end, t))
}

fn point_in_view_polygon(point: [f64; 2], polygon: &[[f64; 2]]) -> bool {
    let mut inside = false;
    for index in 0..polygon.len() {
        let a = polygon[index];
        let b = polygon[(index + 1) % polygon.len()];
        if ((a[1] > point[1]) != (b[1] > point[1]))
            && point[0] < (b[0] - a[0]) * (point[1] - a[1]) / (b[1] - a[1]) + a[0]
        {
            inside = !inside;
        }
    }
    inside
}

fn convex_hull_2d(mut points: Vec<[f64; 2]>) -> Vec<[f64; 2]> {
    points.sort_by(|left, right| {
        left[0]
            .partial_cmp(&right[0])
            .unwrap_or(Ordering::Equal)
            .then_with(|| left[1].partial_cmp(&right[1]).unwrap_or(Ordering::Equal))
    });
    points.dedup_by(|left, right| {
        (left[0] - right[0]).abs() < EPSILON && (left[1] - right[1]).abs() < EPSILON
    });
    if points.len() <= 2 {
        return points;
    }
    let turn = |a: [f64; 2], b: [f64; 2], c: [f64; 2]| {
        (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])
    };
    let mut lower = Vec::new();
    for point in &points {
        while lower.len() >= 2
            && turn(lower[lower.len() - 2], lower[lower.len() - 1], *point) <= EPSILON
        {
            lower.pop();
        }
        lower.push(*point);
    }
    let mut upper = Vec::new();
    for point in points.iter().rev() {
        while upper.len() >= 2
            && turn(upper[upper.len() - 2], upper[upper.len() - 1], *point) <= EPSILON
        {
            upper.pop();
        }
        upper.push(*point);
    }
    lower.pop();
    upper.pop();
    lower.extend(upper);
    lower
}

fn level_for<'a>(home: &'a Home, id: Option<&ObjectId>) -> Option<&'a Level> {
    id.and_then(|id| home.levels.iter().find(|level| &level.id == id))
        .or_else(|| (id.is_none() && home.levels.len() == 1).then(|| &home.levels[0]))
}

fn door_windows(pieces: &[HomePieceOfFurniture]) -> Vec<&HomePieceOfFurniture> {
    fn collect<'a>(pieces: &'a [HomePieceOfFurniture], result: &mut Vec<&'a HomePieceOfFurniture>) {
        for piece in pieces {
            if piece.door_or_window && piece.visible {
                result.push(piece);
            }
            collect(&piece.children, result);
        }
    }
    let mut result = Vec::new();
    collect(pieces, &mut result);
    result
}

fn line_polygon_intervals(
    start: PlanPoint,
    end: PlanPoint,
    polygon: &[PlanPoint],
) -> Vec<(f64, f64)> {
    let length = start.distance(end);
    if polygon.len() < 3 || length <= EPSILON {
        return Vec::new();
    }
    let direction = PlanPoint::new(end.x - start.x, end.y - start.y);
    let mut parameters = vec![0.0, 1.0];
    for index in 0..polygon.len() {
        let a = polygon[index];
        let b = polygon[(index + 1) % polygon.len()];
        let edge = PlanPoint::new(b.x - a.x, b.y - a.y);
        let denominator = cross(direction, edge);
        if denominator.abs() <= EPSILON {
            continue;
        }
        let relative = PlanPoint::new(a.x - start.x, a.y - start.y);
        let t = cross(relative, edge) / denominator;
        let u = cross(relative, direction) / denominator;
        if (-EPSILON..=1.0 + EPSILON).contains(&t) && (-EPSILON..=1.0 + EPSILON).contains(&u) {
            parameters.push(t.clamp(0.0, 1.0));
        }
    }
    parameters.sort_by(|a, b| a.partial_cmp(b).unwrap_or(Ordering::Equal));
    parameters.dedup_by(|a, b| (*a - *b).abs() < EPSILON);
    parameters
        .windows(2)
        .filter_map(|window| {
            let mid = (window[0] + window[1]) * 0.5;
            point_in_polygon(lerp(start, end, mid), polygon)
                .then_some((window[0] * length, window[1] * length))
        })
        .collect()
}

fn ground_profile_gaps(
    home: &Home,
    evaluation: &TerrainEvaluation,
    start: PlanPoint,
    end: PlanPoint,
) -> Vec<(f64, f64)> {
    let mut gaps = evaluation
        .excavations
        .iter()
        .flat_map(|polygon| line_polygon_intervals(start, end, polygon))
        .collect::<Vec<_>>();
    for room in &home.rooms {
        let polygon = room
            .points
            .iter()
            .map(|point| PlanPoint::new(f64::from(point.x), f64::from(point.y)))
            .collect::<Vec<_>>();
        gaps.extend(line_polygon_intervals(start, end, &polygon));
    }
    merge_intervals(gaps)
}

fn polyline_ground_gaps(
    home: &Home,
    evaluation: &TerrainEvaluation,
    points: &[PlanPoint],
    stations: &[f64],
) -> Vec<(f64, f64)> {
    let room_polygons = home
        .rooms
        .iter()
        .map(|room| {
            room.points
                .iter()
                .map(|point| PlanPoint::new(f64::from(point.x), f64::from(point.y)))
                .collect::<Vec<_>>()
        })
        .collect::<Vec<_>>();
    let mut gaps = Vec::new();
    for (index, segment) in points.windows(2).enumerate() {
        let base = stations.get(index).copied().unwrap_or(0.0);
        for polygon in evaluation.excavations.iter().chain(&room_polygons) {
            gaps.extend(
                line_polygon_intervals(segment[0], segment[1], polygon)
                    .into_iter()
                    .map(|(start, end)| (base + start, base + end)),
            );
        }
    }
    merge_intervals(gaps)
}

fn point_in_polygon(point: PlanPoint, polygon: &[PlanPoint]) -> bool {
    let mut inside = false;
    for index in 0..polygon.len() {
        let a = polygon[index];
        let b = polygon[(index + 1) % polygon.len()];
        if ((a.y > point.y) != (b.y > point.y))
            && point.x < (b.x - a.x) * (point.y - a.y) / (b.y - a.y) + a.x
        {
            inside = !inside;
        }
    }
    inside
}

fn clip_profile(points: &[[f64; 2]], gaps: &[(f64, f64)]) -> Vec<Vec<[f64; 2]>> {
    if points.len() < 2 || gaps.is_empty() {
        return (points.len() >= 2)
            .then(|| points.to_vec())
            .into_iter()
            .collect();
    }
    let mut runs = Vec::new();
    for segment in points.windows(2) {
        let (a, b) = (segment[0], segment[1]);
        let mut cuts = vec![a[0], b[0]];
        for (start, end) in gaps {
            if *start > a[0].min(b[0]) && *start < a[0].max(b[0]) {
                cuts.push(*start);
            }
            if *end > a[0].min(b[0]) && *end < a[0].max(b[0]) {
                cuts.push(*end);
            }
        }
        cuts.sort_by(|x, y| x.partial_cmp(y).unwrap_or(Ordering::Equal));
        for pair in cuts.windows(2) {
            let mid = (pair[0] + pair[1]) * 0.5;
            if gaps.iter().any(|(start, end)| mid >= *start && mid <= *end) {
                continue;
            }
            let interpolate = |x: f64| {
                let t = if (b[0] - a[0]).abs() <= EPSILON {
                    0.0
                } else {
                    (x - a[0]) / (b[0] - a[0])
                };
                [x, a[1] + (b[1] - a[1]) * t]
            };
            runs.push(vec![interpolate(pair[0]), interpolate(pair[1])]);
        }
    }
    merge_profile_runs(runs)
}

fn merge_intervals(mut intervals: Vec<(f64, f64)>) -> Vec<(f64, f64)> {
    intervals.retain(|(start, end)| start.is_finite() && end.is_finite() && end > start);
    intervals.sort_by(|left, right| left.0.partial_cmp(&right.0).unwrap_or(Ordering::Equal));
    let mut merged: Vec<(f64, f64)> = Vec::new();
    for (start, end) in intervals {
        if let Some(last) = merged.last_mut()
            && start <= last.1 + EPSILON
        {
            last.1 = last.1.max(end);
        } else {
            merged.push((start, end));
        }
    }
    merged
}

fn merge_profile_runs(runs: Vec<Vec<[f64; 2]>>) -> Vec<Vec<[f64; 2]>> {
    let mut merged: Vec<Vec<[f64; 2]>> = Vec::new();
    for run in runs {
        if let Some(last) = merged.last_mut()
            && last.last().zip(run.first()).is_some_and(|(a, b)| {
                (a[0] - b[0]).abs() < EPSILON && (a[1] - b[1]).abs() < EPSILON
            })
        {
            last.extend(run.into_iter().skip(1));
        } else {
            merged.push(run);
        }
    }
    merged
}

fn section_title(identifier: &str, name: &str) -> String {
    let canonical = format!("Section {identifier}");
    let trimmed = name.trim();
    let remainder = trimmed
        .get(..canonical.len())
        .filter(|prefix| prefix.eq_ignore_ascii_case(&canonical))
        .map_or(trimmed, |_| &trimmed[canonical.len()..])
        .trim_start_matches(|character: char| {
            character.is_whitespace() || matches!(character, '—' | '-' | ':' | '–')
        });
    if remainder.is_empty() {
        format!("SECTION {identifier}")
    } else {
        format!("SECTION {identifier} — {remainder}")
    }
}

fn nearest_polyline_station(points: &[PlanPoint], stations: &[f64], query: PlanPoint) -> f64 {
    let mut best = (f64::INFINITY, 0.0);
    for (index, segment) in points.windows(2).enumerate() {
        let vector = PlanPoint::new(segment[1].x - segment[0].x, segment[1].y - segment[0].y);
        let length_squared = dot(vector, vector);
        let t = if length_squared <= EPSILON {
            0.0
        } else {
            (dot(
                PlanPoint::new(query.x - segment[0].x, query.y - segment[0].y),
                vector,
            ) / length_squared)
                .clamp(0.0, 1.0)
        };
        let point = lerp(segment[0], segment[1], t);
        let distance = query.distance(point);
        if distance < best.0 {
            best = (
                distance,
                stations.get(index).copied().unwrap_or(0.0) + segment[0].distance(segment[1]) * t,
            );
        }
    }
    best.1
}

fn interpolate_station(stations: &[f64], values: &[f64], station: f64) -> Option<f64> {
    let first = *values.first()?;
    if station <= *stations.first()? {
        return Some(first);
    }
    for index in 0..stations.len().saturating_sub(1) {
        if station <= stations[index + 1] {
            let t = (station - stations[index]) / (stations[index + 1] - stations[index]);
            return Some(values[index] + (values[index + 1] - values[index]) * t);
        }
    }
    values.last().copied()
}

fn point_at_station(points: &[PlanPoint], stations: &[f64], station: f64) -> Option<PlanPoint> {
    let first = *points.first()?;
    if station <= *stations.first()? {
        return Some(first);
    }
    for index in 0..stations.len().saturating_sub(1) {
        if station <= stations[index + 1] {
            let t = (station - stations[index]) / (stations[index + 1] - stations[index]);
            return Some(lerp(points[index], points[index + 1], t));
        }
    }
    points.last().copied()
}

fn terrain_base(evaluation: &TerrainEvaluation, home: &Home) -> f64 {
    let terrain_min = [&evaluation.existing, &evaluation.proposed]
        .into_iter()
        .flatten()
        .filter_map(|surface| surface.elevation_range().map(|range| range.0))
        .reduce(f64::min);
    let level_min = home
        .levels
        .iter()
        .map(|level| f64::from(level.elevation - level.floor_thickness))
        .reduce(f64::min);
    terrain_min
        .into_iter()
        .chain(level_min)
        .reduce(f64::min)
        .unwrap_or(-100.0)
        - 100.0
}

fn drawing_top(home: &Home, evaluation: Option<&TerrainEvaluation>) -> f64 {
    let wall_top = home
        .walls
        .iter()
        .flat_map(|wall| {
            let (_, start, end) = wall_vertical_extents(home, wall);
            [start, end]
        })
        .reduce(f64::max);
    let terrain_top = evaluation
        .into_iter()
        .flat_map(|evaluation| [&evaluation.existing, &evaluation.proposed])
        .flatten()
        .filter_map(|surface| surface.elevation_range().map(|range| range.1))
        .reduce(f64::max);
    wall_top
        .into_iter()
        .chain(terrain_top)
        .reduce(f64::max)
        .unwrap_or(300.0)
}

fn look_sign(side: Side) -> f64 {
    match side {
        Side::Left => 1.0,
        Side::Right => -1.0,
    }
}

fn dot(a: PlanPoint, b: PlanPoint) -> f64 {
    a.x * b.x + a.y * b.y
}

fn cross(a: PlanPoint, b: PlanPoint) -> f64 {
    a.x * b.y - a.y * b.x
}

fn lerp(a: PlanPoint, b: PlanPoint, t: f64) -> PlanPoint {
    PlanPoint::new(a.x + (b.x - a.x) * t, a.y + (b.y - a.y) * t)
}

#[derive(Debug, Clone, Copy)]
struct LineBasis {
    start: PlanPoint,
    unit: PlanPoint,
    normal: PlanPoint,
    length: f64,
}

impl LineBasis {
    fn new(start: PlanPoint, end: PlanPoint) -> Option<Self> {
        let length = start.distance(end);
        (length > EPSILON).then(|| {
            let unit = PlanPoint::new((end.x - start.x) / length, (end.y - start.y) / length);
            Self {
                start,
                unit,
                normal: PlanPoint::new(-unit.y, unit.x),
                length,
            }
        })
    }

    fn station(self, point: PlanPoint) -> f64 {
        dot(
            PlanPoint::new(point.x - self.start.x, point.y - self.start.y),
            self.unit,
        )
    }

    fn signed_depth(self, point: PlanPoint) -> f64 {
        dot(
            PlanPoint::new(point.x - self.start.x, point.y - self.start.y),
            self.normal,
        )
    }

    fn point_at(self, station: f64) -> PlanPoint {
        PlanPoint::new(
            self.start.x + self.unit.x * station,
            self.start.y + self.unit.y * station,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sh3d_core::{
        Level, Room, Site,
        terrain::{
            ElevationRegion, GradePath, GradeSurface, GradingControl, GradingKind, PlanPath,
            Profile, ProfileStation, Terrain,
        },
    };

    fn rectangle(x0: f64, y0: f64, x1: f64, y1: f64) -> Vec<PlanPoint> {
        vec![
            PlanPoint::new(x0, y0),
            PlanPoint::new(x1, y0),
            PlanPoint::new(x1, y1),
            PlanPoint::new(x0, y1),
        ]
    }

    fn flat_terrain() -> Terrain {
        let mut terrain = Terrain::default();
        terrain.existing.regions.push(ElevationRegion {
            id: "existing".into(),
            boundary: rectangle(0.0, 0.0, 1000.0, 1000.0),
            surface: GradeSurface::Flat { elevation: 0.0 },
            enabled: true,
        });
        terrain
    }

    fn wall(id: &str, start: (f32, f32), end: (f32, f32), level_id: ObjectId) -> Wall {
        Wall {
            id: id.into(),
            properties: Default::default(),
            x_start: start.0,
            y_start: start.1,
            x_end: end.0,
            y_end: end.1,
            thickness: 20.0,
            height: Some(300.0),
            height_at_end: None,
            arc_extent: None,
            level_id: Some(level_id),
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
            symmetric: true,
            pattern: None,
            top_color: None,
        }
    }

    fn level() -> Level {
        Level {
            id: "level".into(),
            properties: Default::default(),
            name: "Ground".into(),
            elevation: 100.0,
            floor_thickness: 20.0,
            height: 300.0,
            elevation_index: 0,
            background_image: None,
            visible: true,
            viewable: true,
        }
    }

    #[test]
    fn section_cut_is_analytic_and_tracks_level_elevation() {
        let mut home = Home::default();
        home.levels.push(level());
        home.walls.push(wall(
            "wall",
            (500.0, -100.0),
            (500.0, 100.0),
            home.levels[0].id.clone(),
        ));
        home.walls[0].height_at_end = Some(100.0);
        home.rooms.push(Room {
            id: "room".into(),
            properties: Default::default(),
            points: vec![
                Vec2::new(400.0, -100.0),
                Vec2::new(600.0, -100.0),
                Vec2::new(600.0, 100.0),
                Vec2::new(400.0, 100.0),
            ],
            name: None,
            name_x_offset: 0.0,
            name_y_offset: 0.0,
            name_style: None,
            name_angle: 0.0,
            area_visible: false,
            area_x_offset: 0.0,
            area_y_offset: 0.0,
            area_style: None,
            area_angle: 0.0,
            floor_visible: true,
            floor_color: None,
            floor_texture: None,
            floor_shininess: 0.0,
            ceiling_visible: false,
            ceiling_color: None,
            ceiling_texture: None,
            ceiling_shininess: 0.0,
            ceiling_flat: true,
            level_id: Some(home.levels[0].id.clone()),
        });
        let view = DrawingView::new(
            "Section A",
            DrawingViewKind::Section {
                identifier: "A".into(),
                start: PlanPoint::new(0.0, 0.0),
                end: PlanPoint::new(1000.0, 0.0),
                look: Side::Left,
                depth_cm: 1000.0,
            },
        );
        let first = drawing_view_geometry(&home, &view).unwrap();
        assert!(first.primitives.iter().any(|primitive| matches!(
            primitive,
            ViewPrimitive::Polyline {
                class: PrimitiveClass::Cut,
                points_cm,
                ..
            } if points_cm.iter().any(|point| (point[1] - 300.0).abs() < 0.001)
        )));
        home.levels[0].elevation = 150.0;
        let changed = drawing_view_geometry(&home, &view).unwrap();
        assert!(changed.primitives.iter().any(|primitive| matches!(
            primitive,
            ViewPrimitive::Polyline {
                class: PrimitiveClass::Cut,
                points_cm,
                ..
            } if points_cm.iter().any(|point| (point[1] - 350.0).abs() < 0.001)
        )));
    }

    #[test]
    fn hidden_lines_are_only_emitted_when_requested() {
        let mut home = Home::default();
        home.levels.push(level());
        home.walls.push(wall(
            "wall",
            (100.0, 100.0),
            (900.0, 100.0),
            home.levels[0].id.clone(),
        ));
        let mut view = DrawingView::new(
            "Elevation",
            DrawingViewKind::Elevation {
                facing: std::f64::consts::FRAC_PI_2,
                ground: GroundSampling::default(),
                depth_cm: 1000.0,
            },
        );
        let suppressed = drawing_view_geometry(&home, &view).unwrap();
        assert!(!suppressed.primitives.iter().any(|primitive| matches!(
            primitive,
            ViewPrimitive::Polyline {
                class: PrimitiveClass::Hidden,
                ..
            }
        )));
        view.layers.hidden_lines = HiddenLineStyle::Dashed;
        let dashed = drawing_view_geometry(&home, &view).unwrap();
        assert!(dashed.primitives.iter().any(|primitive| matches!(
            primitive,
            ViewPrimitive::Polyline {
                class: PrimitiveClass::Hidden,
                ..
            }
        )));

        view.layers.building = false;
        let building_hidden = drawing_view_geometry(&home, &view).unwrap();
        assert!(!building_hidden.primitives.iter().any(|primitive| matches!(
            primitive,
            ViewPrimitive::Polyline {
                class: PrimitiveClass::Visible | PrimitiveClass::Hidden | PrimitiveClass::Cut,
                ..
            }
        )));
    }

    #[test]
    fn section_ground_and_hatch_skip_excavations_and_room_interiors() {
        let mut home = Home::default();
        home.site = Some(Site {
            x: 500.0,
            y: 500.0,
            width: 1000.0,
            depth: 1000.0,
            ..Site::default()
        });
        let mut level = level();
        level.elevation = 0.0;
        home.levels.push(level);
        home.rooms.push(Room {
            id: "room".into(),
            properties: Default::default(),
            points: vec![
                Vec2::new(550.0, 350.0),
                Vec2::new(750.0, 350.0),
                Vec2::new(750.0, 650.0),
                Vec2::new(550.0, 650.0),
            ],
            name: None,
            name_x_offset: 0.0,
            name_y_offset: 0.0,
            name_style: None,
            name_angle: 0.0,
            area_visible: false,
            area_x_offset: 0.0,
            area_y_offset: 0.0,
            area_style: None,
            area_angle: 0.0,
            floor_visible: true,
            floor_color: None,
            floor_texture: None,
            floor_shininess: 0.0,
            ceiling_visible: false,
            ceiling_color: None,
            ceiling_texture: None,
            ceiling_shininess: 0.0,
            ceiling_flat: true,
            level_id: Some(home.levels[0].id.clone()),
        });
        let mut terrain = flat_terrain();
        terrain.grading.push(GradingControl {
            id: "limit".into(),
            name: String::new(),
            enabled: true,
            kind: GradingKind::GradeLimit {
                boundary: rectangle(100.0, 100.0, 900.0, 900.0),
            },
        });
        terrain.grading.push(GradingControl {
            id: "excavation".into(),
            name: String::new(),
            enabled: true,
            kind: GradingKind::Pad {
                boundary: rectangle(250.0, 350.0, 450.0, 650.0),
                surface: GradeSurface::Flat { elevation: 0.0 },
                excavate: true,
            },
        });
        home.terrain = Some(terrain);
        let view = DrawingView::new(
            "Section A — Longitudinal",
            DrawingViewKind::Section {
                identifier: "A".into(),
                start: PlanPoint::new(0.0, 500.0),
                end: PlanPoint::new(1000.0, 500.0),
                look: Side::Left,
                depth_cm: 1000.0,
            },
        );
        let drawing = drawing_view_geometry(&home, &view).unwrap();
        for primitive in &drawing.primitives {
            let ViewPrimitive::Polyline {
                points_cm,
                class,
                fill,
                ..
            } = primitive
            else {
                continue;
            };
            if matches!(
                class,
                PrimitiveClass::GroundExisting | PrimitiveClass::GroundProposed
            ) || *fill == Some(ViewFill::EarthHatch)
            {
                for gap in [(250.0, 450.0), (550.0, 750.0)] {
                    assert!(
                        !points_cm.windows(2).any(|segment| {
                            let lo = segment[0][0].min(segment[1][0]);
                            let hi = segment[0][0].max(segment[1][0]);
                            lo < gap.1 - 0.01 && hi > gap.0 + 0.01
                        }),
                        "{class:?} crosses {gap:?}: {points_cm:?}"
                    );
                }
            }
        }
        assert!(drawing.primitives.iter().any(|primitive| matches!(
            primitive,
            ViewPrimitive::Text { text, .. } if text == "SECTION A — Longitudinal"
        )));

        let elevation = DrawingView::new(
            "Elevation",
            DrawingViewKind::Elevation {
                facing: std::f64::consts::FRAC_PI_2,
                ground: GroundSampling::Trace {
                    start: PlanPoint::new(0.0, 500.0),
                    end: PlanPoint::new(1000.0, 500.0),
                },
                depth_cm: 1000.0,
            },
        );
        let drawing = drawing_view_geometry(&home, &elevation).unwrap();
        for primitive in &drawing.primitives {
            let ViewPrimitive::Polyline {
                points_cm, class, ..
            } = primitive
            else {
                continue;
            };
            if matches!(
                class,
                PrimitiveClass::GroundExisting | PrimitiveClass::GroundProposed
            ) {
                for gap in [(-450.0, -250.0), (-750.0, -550.0)] {
                    assert!(
                        !points_cm.windows(2).any(|segment| {
                            let lo = segment[0][0].min(segment[1][0]);
                            let hi = segment[0][0].max(segment[1][0]);
                            lo < gap.1 - 0.01 && hi > gap.0 + 0.01
                        }),
                        "{class:?} elevation crosses {gap:?}: {points_cm:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn profile_grade_labels_follow_authored_profile_intervals() {
        let path = GradePath {
            centerline: PlanPath {
                points: vec![
                    PlanPoint::new(100.0, 700.0),
                    PlanPoint::new(500.0, 500.0),
                    PlanPoint::new(900.0, 700.0),
                ],
                closed: false,
                smooth: true,
            },
            profile: Profile {
                stations: vec![
                    ProfileStation {
                        station: 0.0,
                        elevation: 0.0,
                    },
                    ProfileStation {
                        station: 450.0,
                        elevation: -45.0,
                    },
                    ProfileStation {
                        station: 900.0,
                        elevation: -90.0,
                    },
                ],
                interpolation: Default::default(),
            },
            width: 50.0,
            crossfall: 0.0,
            color: None,
        };
        let geometry = PathGeometry::new("drive".into(), &path, 2.0).unwrap();
        let mut drawing = ViewDrawing::new("Driveway profile".into());
        draw_path_profile(
            &mut drawing,
            &geometry,
            Some(&path.profile),
            SlopeUnit::Percent,
            10_600.0,
            LengthUnitSystem::Metric,
        );
        let grade_labels = drawing
            .primitives
            .iter()
            .filter(|primitive| {
                matches!(
                    primitive,
                    ViewPrimitive::Text { text, .. } if text.contains(" %")
                )
            })
            .count();
        assert_eq!(grade_labels, 2);
        assert!(drawing.primitives.iter().any(|primitive| matches!(
            primitive,
            ViewPrimitive::Text { text, .. } if text == "EL ±0.00 / 106.00 m"
        )));
        assert_eq!(format_chainage_cm(500.0), "0+005");
        assert_eq!(format_chainage_cm(123_400.0), "1+234");
    }

    #[test]
    fn far_wall_opening_is_suppressed_by_nearer_facade() {
        let mut home = Home::default();
        let mut level = level();
        level.elevation = 0.0;
        home.levels.push(level);
        let level_id = home.levels[0].id.clone();
        home.walls = vec![
            wall("north", (0.0, 0.0), (1000.0, 0.0), level_id.clone()),
            wall("east", (1000.0, 0.0), (1000.0, 1000.0), level_id.clone()),
            wall("south", (1000.0, 1000.0), (0.0, 1000.0), level_id.clone()),
            wall("west", (0.0, 1000.0), (0.0, 0.0), level_id.clone()),
        ];
        let mut far_window =
            HomePieceOfFurniture::new("far-window", "Far window", 200.0, 20.0, 120.0);
        far_window.x = 500.0;
        far_window.y = 1000.0;
        far_window.elevation = 90.0;
        far_window.door_or_window = true;
        far_window.level_id = Some(level_id);
        home.furniture.push(far_window);
        let mut view = DrawingView::new(
            "North elevation",
            DrawingViewKind::Elevation {
                facing: std::f64::consts::FRAC_PI_2,
                ground: GroundSampling::default(),
                depth_cm: 2000.0,
            },
        );
        let drawing = drawing_view_geometry(&home, &view).unwrap();
        assert!(!drawing.primitives.iter().any(|primitive| {
            let ViewPrimitive::Polyline {
                points_cm,
                fill: Some(ViewFill::WhiteMask),
                ..
            } = primitive
            else {
                return false;
            };
            let width = points_cm
                .iter()
                .map(|point| point[0])
                .fold((f64::INFINITY, f64::NEG_INFINITY), |(min, max), x| {
                    (min.min(x), max.max(x))
                });
            let height = points_cm
                .iter()
                .map(|point| point[1])
                .fold((f64::INFINITY, f64::NEG_INFINITY), |(min, max), y| {
                    (min.min(y), max.max(y))
                });
            (width.1 - width.0 - 200.0).abs() < 0.1 && (height.1 - height.0 - 120.0).abs() < 0.1
        }));
        view.layers.hidden_lines = HiddenLineStyle::Dashed;
        let drawing = drawing_view_geometry(&home, &view).unwrap();
        assert!(drawing.primitives.iter().any(|primitive| matches!(
            primitive,
            ViewPrimitive::Polyline {
            class: PrimitiveClass::Hidden,
            points_cm,
            ..
            } if {
            let min = points_cm.iter().map(|point| point[0]).reduce(f64::min).unwrap();
            let max = points_cm.iter().map(|point| point[0]).reduce(f64::max).unwrap();
            (max - min - 200.0).abs() < 0.1
            }
        )));
    }

    #[test]
    fn front_ground_masks_buried_building_in_elevation() {
        let mut home = Home::default();
        home.site = Some(Site {
            x: 500.0,
            y: 500.0,
            width: 1000.0,
            depth: 1000.0,
            ..Site::default()
        });
        let mut level = level();
        level.elevation = 0.0;
        home.levels.push(level);
        home.walls.push(wall(
            "facade",
            (0.0, 500.0),
            (1000.0, 500.0),
            home.levels[0].id.clone(),
        ));
        let mut terrain = Terrain::default();
        terrain.existing.regions.push(ElevationRegion {
            id: "ground".into(),
            boundary: rectangle(0.0, 0.0, 1000.0, 1000.0),
            surface: GradeSurface::Flat { elevation: 100.0 },
            enabled: true,
        });
        home.terrain = Some(terrain);
        let view = DrawingView::new(
            "North elevation",
            DrawingViewKind::Elevation {
                facing: std::f64::consts::FRAC_PI_2,
                ground: GroundSampling::Trace {
                    start: PlanPoint::new(0.0, 400.0),
                    end: PlanPoint::new(1000.0, 400.0),
                },
                depth_cm: 1000.0,
            },
        );
        let drawing = drawing_view_geometry(&home, &view).unwrap();
        let visible = drawing
            .primitives
            .iter()
            .position(|primitive| {
                matches!(
                    primitive,
                    ViewPrimitive::Polyline {
                        class: PrimitiveClass::Visible,
                        ..
                    }
                )
            })
            .unwrap();
        let hatch = drawing
            .primitives
            .iter()
            .position(|primitive| {
                matches!(
                    primitive,
                    ViewPrimitive::Polyline {
                        fill: Some(ViewFill::EarthHatch),
                        points_cm,
                        ..
                    } if points_cm.iter().any(|point| (point[1] - 100.0).abs() < 0.01)
                )
            })
            .expect("front ground should create an opaque earth mask");
        assert!(hatch > visible, "earth mask must paint over buried facade");
    }
}
