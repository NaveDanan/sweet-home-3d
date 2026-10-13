//! Terrain and drawing-marker projection into the shared plan display list.

use std::f32::consts::{FRAC_PI_2, PI};
use std::sync::{Arc, Mutex, OnceLock};

use glam::Vec2;
use sh3d_core::drawing::{DrawingSet, DrawingViewKind};
use sh3d_core::terrain::{
    AnalysisOverlay, GradeSurface, GradingKind, PlanPoint, Side, SketchBend, Terrain, TerrainTarget,
};
use sh3d_core::{Home, ObjectId};
use sh3d_terrain::{
    ContourLine, Surface, TerrainEvaluation, evaluate_cached, format_grade, last_valid_evaluation,
};

use crate::elevation_format::format_elevation;
use crate::{
    Color, DrawPrimitive, DrawStyle, LengthUnitSystem, LineCap, LineJoin, ModelRect,
    PlanDisplayList, PlanFontMetricsProvider, PlanItemKind, PlanLayer, PrimitiveGeometry,
    PrimitiveSource, StrokeStyle, StyleRole,
};

const EXISTING_CONTOUR: Color = Color(0xFF88_8C8F);
const PROPOSED_CONTOUR: Color = Color(0xFF8A_5A32);
const SURVEY_COLOR: Color = Color(0xFF5D_7682);
const SKETCH_COLOR: Color = Color(0xFF2B_7A4B);
const GRADE_COLOR: Color = Color(0xFF9A_6D30);
const ISSUE_COLOR: Color = Color(0xFFCC_2424);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TerrainLegendItem {
    pub label: String,
    pub color: Color,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TerrainPlanHandleKind {
    Vertex,
    PathControlPoint,
    SurveyPoint,
    SketchPoint,
    /// Slides a sketch link's bend along the link in plan.
    SketchBend,
    SectionStart,
    SectionEnd,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TerrainPlanHandle {
    pub source: PrimitiveSource,
    pub index: usize,
    pub position: PlanPoint,
    pub kind: TerrainPlanHandleKind,
}

struct ContourCacheEntry {
    source_hash: u64,
    interval_bits: u64,
    target: TerrainTarget,
    contours: Arc<Vec<ContourLine>>,
}

static CONTOUR_CACHE: OnceLock<Mutex<Vec<ContourCacheEntry>>> = OnceLock::new();

/// Legend rows for the active terrain analysis overlay.
pub fn terrain_legend_items(terrain: &Terrain, unit: LengthUnitSystem) -> Vec<TerrainLegendItem> {
    match terrain.display.overlay {
        AnalysisOverlay::None => Vec::new(),
        AnalysisOverlay::Slope => {
            let mut previous = 0.0;
            let mut rows = terrain
                .display
                .slope_bands_percent
                .iter()
                .copied()
                .enumerate()
                .map(|(index, limit)| {
                    let item = TerrainLegendItem {
                        label: format!("{previous:g$}–{limit:g$}%", g = 3),
                        color: slope_color(index),
                    };
                    previous = limit;
                    item
                })
                .collect::<Vec<_>>();
            rows.push(TerrainLegendItem {
                label: format!(">{previous:.0}%"),
                color: slope_color(rows.len()),
            });
            rows
        }
        AnalysisOverlay::Elevation => {
            let evaluation = evaluate_cached(terrain);
            presented_surface(terrain, &evaluation, terrain.display.active_target)
                .map(|surface| {
                    let bands = elevation_bands(terrain, &surface);
                    let count = bands.len();
                    bands
                        .into_iter()
                        .enumerate()
                        .map(|(index, (a, b))| {
                            let a = format_elevation(
                                a + terrain.datum.reference_elevation_cm,
                                unit,
                                false,
                            );
                            let b = format_elevation(
                                b + terrain.datum.reference_elevation_cm,
                                unit,
                                false,
                            );
                            TerrainLegendItem {
                                label: match unit {
                                    LengthUnitSystem::Metric => format!("{a}–{b} m"),
                                    LengthUnitSystem::Imperial => format!("{a}–{b}"),
                                },
                                color: elevation_color(index, count),
                            }
                        })
                        .collect()
                })
                .unwrap_or_default()
        }
        AnalysisOverlay::CutFill => vec![
            TerrainLegendItem {
                label: "Cut".into(),
                color: Color(0x708E_3B2F),
            },
            TerrainLegendItem {
                label: "Fill".into(),
                color: Color(0x7040_71A8),
            },
        ],
        AnalysisOverlay::Flow => vec![
            TerrainLegendItem {
                label: "Downhill".into(),
                color: Color(0xFF31_648B),
            },
            TerrainLegendItem {
                label: "Flat".into(),
                color: Color(0xFF72_7880),
            },
        ],
    }
}

impl PlanDisplayList {
    pub(crate) fn push_terrain_plan(
        &mut self,
        home: &Home,
        unit: LengthUnitSystem,
        pixel_cm: f32,
        metrics: &dyn PlanFontMetricsProvider,
    ) {
        if let Some(terrain) = home.active_terrain() {
            let evaluation = evaluate_cached(terrain);
            self.push_analysis(terrain, &evaluation);
            self.push_no_data(home, terrain, &evaluation, pixel_cm);
            self.push_contours(terrain, &evaluation, unit, pixel_cm, metrics);
            self.push_survey(terrain, unit, pixel_cm, metrics);
            self.push_sketch(terrain, unit, pixel_cm, metrics);
            self.push_grading(terrain, &evaluation, unit, pixel_cm, metrics);
            if terrain.display.show_grade_arrows || terrain.display.overlay == AnalysisOverlay::Flow
            {
                self.push_grade_arrows(terrain, &evaluation, pixel_cm, metrics);
            }
            self.push_terrain_issues(terrain, &evaluation, pixel_cm);
        }
    }

    fn push_analysis(&mut self, terrain: &Terrain, evaluation: &TerrainEvaluation) {
        let target = terrain.display.active_target;
        let Some(surface) = presented_surface(terrain, evaluation, target) else {
            return;
        };
        match terrain.display.overlay {
            AnalysisOverlay::None | AnalysisOverlay::Flow => {}
            AnalysisOverlay::Slope => {
                for triangle_index in 0..surface.mesh().triangles.len() {
                    let triangle = surface.mesh().triangle(triangle_index);
                    let center = PlanPoint::new(
                        (triangle[0].x + triangle[1].x + triangle[2].x) / 3.0,
                        (triangle[0].y + triangle[1].y + triangle[2].y) / 3.0,
                    );
                    let Some(slope) = surface.slope(center) else {
                        continue;
                    };
                    let percent = slope.grade.abs() * 100.0;
                    let band = terrain
                        .display
                        .slope_bands_percent
                        .partition_point(|limit| percent >= *limit);
                    self.push_triangle(triangle, slope_color(band));
                }
            }
            AnalysisOverlay::Elevation => {
                let bands = elevation_bands(terrain, &surface);
                if bands.is_empty() {
                    return;
                }
                let count = bands.len();
                for triangle_index in 0..surface.mesh().triangles.len() {
                    let triangle = surface.mesh().triangle(triangle_index);
                    let z = (triangle[0].z + triangle[1].z + triangle[2].z) / 3.0;
                    let band = bands
                        .partition_point(|(_, upper)| z >= *upper)
                        .min(count - 1);
                    self.push_triangle(triangle, elevation_color(band, count));
                }
            }
            AnalysisOverlay::CutFill => {
                let Some(existing) =
                    presented_surface(terrain, evaluation, TerrainTarget::Existing)
                else {
                    return;
                };
                let Some(proposed) =
                    presented_surface(terrain, evaluation, TerrainTarget::Proposed)
                else {
                    return;
                };
                for triangle_index in 0..proposed.mesh().triangles.len() {
                    let triangle = proposed.mesh().triangle(triangle_index);
                    let center = PlanPoint::new(
                        (triangle[0].x + triangle[1].x + triangle[2].x) / 3.0,
                        (triangle[0].y + triangle[1].y + triangle[2].y) / 3.0,
                    );
                    let Some(existing_z) = existing.sample(center) else {
                        continue;
                    };
                    let proposed_z = (triangle[0].z + triangle[1].z + triangle[2].z) / 3.0;
                    let difference = proposed_z - existing_z;
                    if difference.abs() > 0.1 {
                        self.push_triangle(
                            triangle,
                            if difference > 0.0 {
                                Color(0x7040_71A8)
                            } else {
                                Color(0x708E_3B2F)
                            },
                        );
                    }
                }
            }
        }
    }

    fn push_triangle(&mut self, triangle: [sh3d_core::terrain::ElevatedPoint; 3], color: Color) {
        self.push(DrawPrimitive {
            layer: PlanLayer::TerrainAnalysis,
            source: None,
            style: shape_style(StyleRole::TerrainAnalysis, Some(color), None),
            geometry: PrimitiveGeometry::Polygon {
                points_cm: triangle
                    .into_iter()
                    .map(|point| plan_vec(point.plan()))
                    .collect(),
            },
        });
    }

    fn push_no_data(
        &mut self,
        home: &Home,
        terrain: &Terrain,
        evaluation: &TerrainEvaluation,
        pixel_cm: f32,
    ) {
        if !terrain.display.show_no_data {
            return;
        }
        let Some(site) = &home.site else {
            return;
        };
        let surface = presented_surface(terrain, evaluation, terrain.display.active_target);
        let step = (18.0 * pixel_cm).max(80.0);
        let hatch_half = step * 0.32;
        let mut y = -site.depth * 0.5 + step * 0.5;
        while y < site.depth * 0.5 {
            let mut x = -site.width * 0.5 + step * 0.5;
            while x < site.width * 0.5 {
                let center = site.world_point(Vec2::new(x, y));
                let point = PlanPoint::new(center.x as f64, center.y as f64);
                if surface
                    .as_ref()
                    .is_none_or(|surface| surface.sample(point).is_none())
                {
                    let from = site.world_point(Vec2::new(x - hatch_half, y + hatch_half));
                    let to = site.world_point(Vec2::new(x + hatch_half, y - hatch_half));
                    self.push(DrawPrimitive {
                        layer: PlanLayer::TerrainAnalysis,
                        source: None,
                        style: shape_style(
                            StyleRole::TerrainNoData,
                            None,
                            Some(stroke(Color(0x607E_858A), pixel_cm * 0.7, &[])),
                        ),
                        geometry: PrimitiveGeometry::Line {
                            from_cm: from,
                            to_cm: to,
                        },
                    });
                }
                x += step;
            }
            y += step;
        }
    }

    fn push_contours(
        &mut self,
        terrain: &Terrain,
        evaluation: &TerrainEvaluation,
        unit: LengthUnitSystem,
        pixel_cm: f32,
        metrics: &dyn PlanFontMetricsProvider,
    ) {
        let interval = terrain.display.contour_interval_cm;
        if !(interval > 0.0) {
            return;
        }
        let mut labels = Vec::new();
        for (target, visible, color, role, dashed) in [
            (
                TerrainTarget::Existing,
                terrain.display.show_existing_contours,
                EXISTING_CONTOUR,
                StyleRole::TerrainExistingContour,
                true,
            ),
            (
                TerrainTarget::Proposed,
                terrain.display.show_proposed_contours,
                PROPOSED_CONTOUR,
                StyleRole::TerrainProposedContour,
                false,
            ),
        ] {
            if !visible {
                continue;
            }
            let Some(surface) = presented_surface(terrain, evaluation, target) else {
                continue;
            };
            let contours = cached_contours(evaluation.source_hash, target, interval, &surface);
            for contour in contours.iter() {
                if contour.points.len() < 2 {
                    continue;
                }
                let major = contour_is_major(
                    contour.elevation,
                    interval,
                    terrain.display.major_contour_every,
                );
                let width = pixel_cm * if major { 1.25 } else { 0.65 };
                let dash = if dashed {
                    vec![6.0 * pixel_cm, 4.0 * pixel_cm]
                } else {
                    Vec::new()
                };
                self.push(DrawPrimitive {
                    layer: PlanLayer::TerrainContours,
                    source: None,
                    style: shape_style(role, None, Some(stroke(color, width, &dash))),
                    geometry: PrimitiveGeometry::Polyline {
                        points_cm: contour.points.iter().copied().map(plan_vec).collect(),
                        closed: contour.closed,
                    },
                });
                if major {
                    labels.push((contour.clone(), color));
                }
            }
        }
        let mut label_boxes = Vec::new();
        for (contour, color) in labels {
            self.push_contour_labels(
                terrain,
                &contour,
                color,
                unit,
                pixel_cm,
                metrics,
                &mut label_boxes,
            );
        }
    }

    fn push_contour_labels(
        &mut self,
        terrain: &Terrain,
        contour: &ContourLine,
        color: Color,
        unit: LengthUnitSystem,
        pixel_cm: f32,
        metrics: &dyn PlanFontMetricsProvider,
        occupied: &mut Vec<(Vec2, Vec2)>,
    ) {
        let length = polyline_length(&contour.points, contour.closed);
        if length <= 0.0 {
            return;
        }
        let stations = if length < 3000.0 {
            vec![length * 0.5]
        } else {
            (0..)
                .map(|index| 1500.0 + index as f64 * 3000.0)
                .take_while(|station| *station < length)
                .collect()
        };
        let value = format_elevation(
            contour.elevation + terrain.datum.reference_elevation_cm,
            unit,
            false,
        );
        let size = (11.0 * pixel_cm).max(12.0);
        for station in stations {
            let Some((point, mut angle)) =
                point_and_angle_at(&contour.points, contour.closed, station)
            else {
                continue;
            };
            if angle > FRAC_PI_2 {
                angle -= PI;
            } else if angle < -FRAC_PI_2 {
                angle += PI;
            }
            let half = Vec2::new(value.len() as f32 * size * 0.3 + size * 0.4, size * 0.65);
            let (sin, cos) = angle.sin_cos();
            let extent = Vec2::new(
                cos.abs() * half.x + sin.abs() * half.y,
                sin.abs() * half.x + cos.abs() * half.y,
            );
            let bounds = (point - extent, point + extent);
            if occupied.iter().any(|other| boxes_intersect(bounds, *other)) {
                continue;
            }
            occupied.push(bounds);
            self.push_text(
                PlanLayer::TerrainObjects,
                PrimitiveSource {
                    kind: PlanItemKind::TerrainControl,
                    id: terrain.id.clone(),
                },
                StyleRole::TerrainSpotElevation,
                point,
                angle,
                value.clone(),
                None,
                size,
                color,
                Some(Color(0xBFFF_FFFF)),
                None,
                metrics,
            );
            self.clear_last_primitive_source();
        }
    }

    fn push_survey(
        &mut self,
        terrain: &Terrain,
        unit: LengthUnitSystem,
        pixel_cm: f32,
        metrics: &dyn PlanFontMetricsProvider,
    ) {
        if terrain.display.show_survey {
            for point in terrain.existing.points.iter().filter(|point| point.enabled) {
                let source = item_source(PlanItemKind::TerrainSurveyPoint, &point.id);
                let center = plan_vec(point.position.plan());
                let radius = (2.5 * pixel_cm).max(2.0);
                for delta in [Vec2::new(radius, 0.0), Vec2::new(0.0, radius)] {
                    self.push(DrawPrimitive {
                        layer: PlanLayer::TerrainObjects,
                        source: Some(source.clone()),
                        style: shape_style(
                            StyleRole::TerrainSurvey,
                            None,
                            Some(stroke(SURVEY_COLOR, pixel_cm, &[])),
                        ),
                        geometry: PrimitiveGeometry::Line {
                            from_cm: center - delta,
                            to_cm: center + delta,
                        },
                    });
                }
            }
            for contour in terrain.existing.contours.iter().filter(|item| item.enabled) {
                self.push_survey_path(
                    &contour.path,
                    item_source(PlanItemKind::TerrainSurveyContour, &contour.id),
                    terrain.display.geometry_tolerance_cm,
                    pixel_cm,
                );
            }
            for breakline in terrain
                .existing
                .breaklines
                .iter()
                .filter(|item| item.enabled)
            {
                self.push_survey_polyline(
                    breakline.points.iter().map(|point| point.plan()).collect(),
                    false,
                    item_source(PlanItemKind::TerrainSurveyBreakline, &breakline.id),
                    pixel_cm,
                );
            }
            for region in terrain.existing.regions.iter().filter(|item| item.enabled) {
                self.push_survey_polyline(
                    region.boundary.clone(),
                    true,
                    item_source(PlanItemKind::TerrainSurveyRegion, &region.id),
                    pixel_cm,
                );
            }
            for step in terrain.existing.steps.iter().filter(|item| item.enabled) {
                self.push_survey_path(
                    &step.step.path,
                    item_source(PlanItemKind::TerrainSurveyStep, &step.id),
                    terrain.display.geometry_tolerance_cm,
                    pixel_cm,
                );
            }
            for line in &terrain.existing.reference_lines {
                self.push_survey_polyline(
                    line.points.iter().map(|point| point.plan()).collect(),
                    line.closed,
                    item_source(PlanItemKind::TerrainReferenceLine, &line.id),
                    pixel_cm,
                );
            }
        }
        if terrain.display.show_spot_elevations {
            for point in terrain.existing.points.iter().filter(|point| point.enabled) {
                let source = item_source(PlanItemKind::TerrainSurveyPoint, &point.id);
                let center = plan_vec(point.position.plan());
                self.push(DrawPrimitive {
                    layer: PlanLayer::TerrainObjects,
                    source: Some(source.clone()),
                    style: shape_style(
                        StyleRole::TerrainSpotElevation,
                        None,
                        Some(stroke(SURVEY_COLOR, pixel_cm * 0.5, &[])),
                    ),
                    geometry: PrimitiveGeometry::Circle {
                        center_cm: center,
                        radius_cm: (2.0 * pixel_cm).max(1.0),
                    },
                });
                let elevation = format_elevation(
                    point.position.z + terrain.datum.reference_elevation_cm,
                    unit,
                    false,
                );
                self.push_text(
                    PlanLayer::TerrainObjects,
                    source,
                    StyleRole::TerrainSpotElevation,
                    center + Vec2::new(5.0 * pixel_cm, -4.0 * pixel_cm),
                    0.0,
                    elevation,
                    None,
                    (10.0 * pixel_cm).max(10.0),
                    SURVEY_COLOR,
                    None,
                    None,
                    metrics,
                );
            }
        }
    }

    fn push_sketch(
        &mut self,
        terrain: &Terrain,
        unit: LengthUnitSystem,
        pixel_cm: f32,
        metrics: &dyn PlanFontMetricsProvider,
    ) {
        let sketch = &terrain.existing.sketch;
        if sketch.is_empty() {
            return;
        }
        let text_size = (10.0 * pixel_cm).max(10.0);
        for link in sketch.links.iter().filter(|link| link.enabled) {
            let Some((start, end, _profile)) = sketch.link_profile(link) else {
                continue;
            };
            let (Some(a), Some(b)) = (sketch.point(&link.start), sketch.point(&link.end)) else {
                continue;
            };
            if !(a.enabled && b.enabled) {
                continue;
            }
            let source = item_source(PlanItemKind::TerrainSketchLink, &link.id);
            let (from, to) = (plan_vec(start), plan_vec(end));
            self.push(DrawPrimitive {
                layer: PlanLayer::TerrainObjects,
                source: Some(source.clone()),
                style: shape_style(
                    StyleRole::TerrainSurvey,
                    None,
                    Some(stroke(SKETCH_COLOR, pixel_cm * 1.2, &[])),
                ),
                geometry: PrimitiveGeometry::Polyline {
                    points_cm: vec![from, to],
                    closed: false,
                },
            });
            let run = start.distance(end);
            let rise = b.elevation - a.elevation;
            let grade = if run > 0.0 {
                Some(rise.abs() / run)
            } else {
                None
            };
            let label = format!(
                "Δ {} {} · {}{}",
                format_elevation(rise, unit, true),
                crate::elevation_format::elevation_unit_suffix(unit),
                format_grade(grade, terrain.display.slope_unit),
                if link.bend.is_some() { " ⌒" } else { "" }
            );
            let direction = to - from;
            let mut angle = direction.y.atan2(direction.x);
            if angle > FRAC_PI_2 || angle < -FRAC_PI_2 {
                angle += PI;
            }
            let normal = Vec2::new(-direction.y, direction.x).normalize_or_zero();
            let midpoint = from + direction * 0.5 - normal * (6.0 * pixel_cm);
            self.push_text(
                PlanLayer::TerrainObjects,
                source.clone(),
                StyleRole::TerrainSpotElevation,
                midpoint,
                angle,
                label,
                None,
                text_size,
                SKETCH_COLOR,
                Some(Color(0xBFFF_FFFF)),
                None,
                metrics,
            );
            if let Some(bend) = link.bend {
                let bend = bend.clamped();
                let center = from + direction * bend.station as f32;
                self.push(DrawPrimitive {
                    layer: PlanLayer::TerrainObjects,
                    source: Some(source.clone()),
                    style: shape_style(
                        StyleRole::TerrainSurvey,
                        Some(Color(0xFFFF_FFFF)),
                        Some(stroke(SKETCH_COLOR, pixel_cm, &[])),
                    ),
                    geometry: PrimitiveGeometry::Circle {
                        center_cm: center,
                        radius_cm: (3.0 * pixel_cm).max(1.5),
                    },
                });
            }
        }
        for point in sketch.points.iter().filter(|point| point.enabled) {
            let source = item_source(PlanItemKind::TerrainSketchPoint, &point.id);
            let center = plan_vec(point.position);
            let is_reference = sketch.reference.as_ref() == Some(&point.id);
            self.push(DrawPrimitive {
                layer: PlanLayer::TerrainObjects,
                source: Some(source.clone()),
                style: shape_style(
                    StyleRole::TerrainSurvey,
                    Some(SKETCH_COLOR),
                    Some(stroke(Color(0xFFFF_FFFF), pixel_cm * 0.8, &[])),
                ),
                geometry: PrimitiveGeometry::Circle {
                    center_cm: center,
                    radius_cm: (3.5 * pixel_cm).max(1.5),
                },
            });
            if is_reference {
                self.push(DrawPrimitive {
                    layer: PlanLayer::TerrainObjects,
                    source: Some(source.clone()),
                    style: shape_style(
                        StyleRole::TerrainSurvey,
                        None,
                        Some(stroke(SKETCH_COLOR, pixel_cm * 0.8, &[])),
                    ),
                    geometry: PrimitiveGeometry::Circle {
                        center_cm: center,
                        radius_cm: (6.5 * pixel_cm).max(3.0),
                    },
                });
            }
            let label = if is_reference {
                format!(
                    "0 {} (ref)",
                    crate::elevation_format::elevation_unit_suffix(unit)
                )
            } else {
                format!(
                    "{} {}",
                    format_elevation(point.elevation, unit, true),
                    crate::elevation_format::elevation_unit_suffix(unit)
                )
            };
            self.push_text(
                PlanLayer::TerrainObjects,
                source,
                StyleRole::TerrainSpotElevation,
                center + Vec2::new(7.0 * pixel_cm, -5.0 * pixel_cm),
                0.0,
                label,
                None,
                text_size,
                SKETCH_COLOR,
                Some(Color(0xBFFF_FFFF)),
                None,
                metrics,
            );
        }
    }

    fn push_survey_path(
        &mut self,
        path: &sh3d_core::terrain::PlanPath,
        source: PrimitiveSource,
        tolerance: f64,
        pixel_cm: f32,
    ) {
        self.push_survey_polyline(
            sh3d_terrain::path::approximate(path, tolerance),
            path.closed,
            source,
            pixel_cm,
        );
    }

    fn push_survey_polyline(
        &mut self,
        points: Vec<PlanPoint>,
        closed: bool,
        source: PrimitiveSource,
        pixel_cm: f32,
    ) {
        if points.len() < 2 {
            return;
        }
        self.push(DrawPrimitive {
            layer: PlanLayer::TerrainObjects,
            source: Some(source),
            style: shape_style(
                StyleRole::TerrainSurvey,
                None,
                Some(stroke(
                    SURVEY_COLOR,
                    pixel_cm * 0.8,
                    &[3.0 * pixel_cm, 2.0 * pixel_cm],
                )),
            ),
            geometry: PrimitiveGeometry::Polyline {
                points_cm: points.into_iter().map(plan_vec).collect(),
                closed,
            },
        });
    }

    fn push_grading(
        &mut self,
        terrain: &Terrain,
        evaluation: &TerrainEvaluation,
        unit: LengthUnitSystem,
        pixel_cm: f32,
        metrics: &dyn PlanFontMetricsProvider,
    ) {
        for control in terrain.grading.iter().filter(|control| control.enabled) {
            let source = item_source(PlanItemKind::TerrainControl, &control.id);
            match &control.kind {
                GradingKind::GradeLimit { boundary } if terrain.display.show_grade_limits => {
                    self.push_outline(
                        boundary,
                        source,
                        StyleRole::TerrainGradeLimit,
                        GRADE_COLOR,
                        pixel_cm,
                        &[8.0 * pixel_cm, 3.0 * pixel_cm, pixel_cm, 3.0 * pixel_cm],
                    );
                }
                GradingKind::Pad {
                    boundary, surface, ..
                } => {
                    self.push_outline(
                        boundary,
                        source.clone(),
                        StyleRole::TerrainPad,
                        PROPOSED_CONTOUR,
                        pixel_cm * 1.2,
                        &[],
                    );
                    if let Some(center) = polygon_center(boundary) {
                        let elevation = surface.elevation_at(center);
                        let absolute = format_elevation(
                            elevation + terrain.datum.reference_elevation_cm,
                            unit,
                            false,
                        );
                        self.push_text(
                            PlanLayer::TerrainObjects,
                            source.clone(),
                            StyleRole::TerrainPad,
                            plan_vec(center),
                            0.0,
                            absolute,
                            None,
                            (11.0 * pixel_cm).max(11.0),
                            PROPOSED_CONTOUR,
                            None,
                            None,
                            metrics,
                        );
                        if let GradeSurface::Plane(plane) = surface {
                            self.push_direction_arrow(
                                PlanLayer::TerrainObjects,
                                plan_vec(center),
                                plane.downhill_direction as f32,
                                (18.0 * pixel_cm).max(35.0),
                                Some(source.clone()),
                                StyleRole::TerrainGradeArrow,
                                PROPOSED_CONTOUR,
                                pixel_cm,
                            );
                            self.push_text(
                                PlanLayer::TerrainObjects,
                                source,
                                StyleRole::TerrainGradeArrow,
                                plan_vec(center)
                                    + Vec2::from_angle(plane.downhill_direction as f32)
                                        * (24.0 * pixel_cm).max(45.0),
                                0.0,
                                format_grade(Some(plane.grade), terrain.display.slope_unit),
                                None,
                                (10.0 * pixel_cm).max(10.0),
                                PROPOSED_CONTOUR,
                                None,
                                None,
                                metrics,
                            );
                        }
                    }
                }
                GradingKind::Contour { path, .. } if terrain.display.show_proposed_contours => {
                    let points = sh3d_terrain::path::approximate(
                        path,
                        terrain.display.geometry_tolerance_cm,
                    );
                    self.push_control_path(
                        points,
                        path.closed,
                        source,
                        StyleRole::TerrainProposedContour,
                        PROPOSED_CONTOUR,
                        pixel_cm,
                        &[],
                    );
                }
                GradingKind::Step(step) if terrain.display.show_paths => {
                    let points = sh3d_terrain::path::approximate(
                        &step.path,
                        terrain.display.geometry_tolerance_cm,
                    );
                    self.push_control_path(
                        points,
                        step.path.closed,
                        source,
                        StyleRole::TerrainPath,
                        GRADE_COLOR,
                        pixel_cm,
                        &[5.0 * pixel_cm, 2.0 * pixel_cm],
                    );
                }
                _ => {}
            }
        }
        if terrain.display.show_retaining_walls {
            for wall in &evaluation.retaining_walls {
                let source = item_source(PlanItemKind::TerrainControl, &wall.id);
                let footprint = wall.strip.footprint();
                self.push(DrawPrimitive {
                    layer: PlanLayer::TerrainObjects,
                    source: Some(source.clone()),
                    style: shape_style(
                        StyleRole::TerrainRetainingWall,
                        Some(Color(0x406E_6258)),
                        Some(stroke(Color(0xFF5A_4D43), pixel_cm * 1.5, &[])),
                    ),
                    geometry: PrimitiveGeometry::Polygon {
                        points_cm: footprint.into_iter().map(plan_vec).collect(),
                    },
                });
                for index in [0, wall.strip.centerline.len().saturating_sub(1)] {
                    let Some(point) = wall.strip.centerline.get(index) else {
                        continue;
                    };
                    let Some(top) = wall.top.get(index) else {
                        continue;
                    };
                    let Some(base) = wall.base.get(index) else {
                        continue;
                    };
                    self.push_text(
                        PlanLayer::TerrainObjects,
                        source.clone(),
                        StyleRole::TerrainRetainingWall,
                        plan_vec(*point) + Vec2::new(4.0 * pixel_cm, -5.0 * pixel_cm),
                        0.0,
                        format!(
                            "TW {} / BW {}",
                            format_elevation(
                                top + terrain.datum.reference_elevation_cm,
                                unit,
                                false,
                            ),
                            format_elevation(
                                base + terrain.datum.reference_elevation_cm,
                                unit,
                                false,
                            )
                        ),
                        None,
                        (10.0 * pixel_cm).max(10.0),
                        Color(0xFF5A_4D43),
                        None,
                        None,
                        metrics,
                    );
                }
            }
        }
        if terrain.display.show_paths {
            for path in &evaluation.paths {
                let source = item_source(PlanItemKind::TerrainControl, &path.id);
                for edge in [&path.strip.left, &path.strip.right] {
                    self.push_control_path(
                        edge.clone(),
                        false,
                        source.clone(),
                        StyleRole::TerrainPath,
                        GRADE_COLOR,
                        pixel_cm,
                        &[],
                    );
                }
                self.push_control_path(
                    path.strip.centerline.clone(),
                    false,
                    source.clone(),
                    StyleRole::TerrainPath,
                    GRADE_COLOR,
                    pixel_cm * 0.8,
                    &[6.0 * pixel_cm, 3.0 * pixel_cm],
                );
                if let Some((point, angle)) =
                    point_and_angle_at(&path.strip.centerline, false, path.strip.length() * 0.5)
                {
                    self.push_text(
                        PlanLayer::TerrainObjects,
                        source,
                        StyleRole::TerrainPath,
                        point,
                        upright_angle(angle),
                        format_grade(path.average_grade(), terrain.display.slope_unit),
                        None,
                        (10.0 * pixel_cm).max(10.0),
                        GRADE_COLOR,
                        None,
                        None,
                        metrics,
                    );
                }
            }
        }
    }

    fn push_outline(
        &mut self,
        points: &[PlanPoint],
        source: PrimitiveSource,
        role: StyleRole,
        color: Color,
        width: f32,
        dash: &[f32],
    ) {
        self.push_control_path(points.to_vec(), true, source, role, color, width, dash);
    }

    #[allow(clippy::too_many_arguments)]
    fn push_control_path(
        &mut self,
        points: Vec<PlanPoint>,
        closed: bool,
        source: PrimitiveSource,
        role: StyleRole,
        color: Color,
        width: f32,
        dash: &[f32],
    ) {
        if points.len() < 2 {
            return;
        }
        self.push(DrawPrimitive {
            layer: PlanLayer::TerrainObjects,
            source: Some(source),
            style: shape_style(role, None, Some(stroke(color, width, dash))),
            geometry: PrimitiveGeometry::Polyline {
                points_cm: points.into_iter().map(plan_vec).collect(),
                closed,
            },
        });
    }

    fn push_grade_arrows(
        &mut self,
        terrain: &Terrain,
        evaluation: &TerrainEvaluation,
        pixel_cm: f32,
        metrics: &dyn PlanFontMetricsProvider,
    ) {
        let Some(surface) = presented_surface(terrain, evaluation, terrain.display.active_target)
        else {
            return;
        };
        let spacing = f64::from((70.0 * pixel_cm).max(500.0));
        for arrow in surface.flow_arrows(spacing) {
            let center = plan_vec(arrow.position);
            if arrow.slope.flat {
                self.push(DrawPrimitive {
                    layer: PlanLayer::TerrainMarkers,
                    source: None,
                    style: shape_style(
                        StyleRole::TerrainGradeArrow,
                        None,
                        Some(stroke(Color(0xFF72_7880), pixel_cm, &[])),
                    ),
                    geometry: PrimitiveGeometry::Circle {
                        center_cm: center,
                        radius_cm: (3.0 * pixel_cm).max(3.0),
                    },
                });
                self.push_text(
                    PlanLayer::TerrainMarkers,
                    PrimitiveSource {
                        kind: PlanItemKind::TerrainControl,
                        id: terrain.id.clone(),
                    },
                    StyleRole::TerrainGradeArrow,
                    center + Vec2::new(5.0 * pixel_cm, 0.0),
                    0.0,
                    "flat".into(),
                    None,
                    (8.0 * pixel_cm).max(8.0),
                    Color(0xFF72_7880),
                    None,
                    None,
                    metrics,
                );
                self.clear_last_primitive_source();
            } else {
                self.push_direction_arrow(
                    PlanLayer::TerrainMarkers,
                    center,
                    arrow.slope.downhill as f32,
                    (13.0 * pixel_cm).max(25.0),
                    None,
                    StyleRole::TerrainGradeArrow,
                    Color(0xFF31_648B),
                    pixel_cm,
                );
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn push_direction_arrow(
        &mut self,
        layer: PlanLayer,
        center: Vec2,
        angle: f32,
        length: f32,
        source: Option<PrimitiveSource>,
        role: StyleRole,
        color: Color,
        pixel_cm: f32,
    ) {
        let direction = Vec2::from_angle(angle);
        let start = center - direction * length * 0.5;
        let end = center + direction * length * 0.5;
        let left = end - direction * length * 0.28 + direction.perp() * length * 0.18;
        let right = end - direction * length * 0.28 - direction.perp() * length * 0.18;
        for (from, to) in [(start, end), (left, end), (right, end)] {
            self.push(DrawPrimitive {
                layer,
                source: source.clone(),
                style: shape_style(role, None, Some(stroke(color, pixel_cm, &[]))),
                geometry: PrimitiveGeometry::Line {
                    from_cm: from,
                    to_cm: to,
                },
            });
        }
    }

    fn push_terrain_issues(
        &mut self,
        _terrain: &Terrain,
        evaluation: &TerrainEvaluation,
        pixel_cm: f32,
    ) {
        if !evaluation.has_errors() {
            return;
        }
        let radius = (5.0 * pixel_cm).max(5.0);
        for issue in &evaluation.issues {
            let Some(location) = issue.location else {
                continue;
            };
            let center = plan_vec(location);
            for direction in [Vec2::new(radius, radius), Vec2::new(radius, -radius)] {
                self.push(DrawPrimitive {
                    layer: PlanLayer::TerrainMarkers,
                    source: None,
                    style: shape_style(
                        StyleRole::TerrainIssue,
                        None,
                        Some(stroke(ISSUE_COLOR, 1.5 * pixel_cm, &[])),
                    ),
                    geometry: PrimitiveGeometry::Line {
                        from_cm: center - direction,
                        to_cm: center + direction,
                    },
                });
            }
        }
    }

    pub(crate) fn push_section_markers(
        &mut self,
        drawings: &DrawingSet,
        bounds: ModelRect,
        pixel_cm: f32,
        metrics: &dyn PlanFontMetricsProvider,
    ) {
        for view in &drawings.views {
            let DrawingViewKind::Section {
                identifier,
                start,
                end,
                look,
                ..
            } = &view.kind
            else {
                continue;
            };
            let source = item_source(PlanItemKind::SectionMarker, &view.id);
            let Some((start, end)) = clip_line_to_rect(plan_vec(*start), plan_vec(*end), bounds)
            else {
                continue;
            };
            self.push(DrawPrimitive {
                layer: PlanLayer::SectionMarkers,
                source: Some(source.clone()),
                style: shape_style(
                    StyleRole::SectionMarker,
                    None,
                    Some(stroke(Color::BLACK, 1.2 * pixel_cm, &[])),
                ),
                geometry: PrimitiveGeometry::Line {
                    from_cm: start,
                    to_cm: end,
                },
            });
            let radius = (7.0 * pixel_cm).max(7.0);
            let reference = drawings.sheet_reference(&view.id).map_or_else(
                || identifier.clone(),
                |(sheet, _)| format!("{identifier} / {sheet}"),
            );
            for point in [start, end] {
                self.push(DrawPrimitive {
                    layer: PlanLayer::SectionMarkers,
                    source: Some(source.clone()),
                    style: shape_style(
                        StyleRole::SectionMarker,
                        Some(Color(0xEFFF_FFFF)),
                        Some(stroke(Color::BLACK, pixel_cm, &[])),
                    ),
                    geometry: PrimitiveGeometry::Circle {
                        center_cm: point,
                        radius_cm: radius,
                    },
                });
                self.push_text(
                    PlanLayer::SectionMarkers,
                    source.clone(),
                    StyleRole::SectionMarker,
                    point,
                    0.0,
                    reference.clone(),
                    None,
                    (9.0 * pixel_cm).max(9.0),
                    Color::BLACK,
                    None,
                    None,
                    metrics,
                );
            }
            let delta = end - start;
            if delta.length_squared() > 1e-6 {
                let tangent = delta.normalize();
                let look_direction = match look {
                    Side::Left => -tangent.perp(),
                    Side::Right => tangent.perp(),
                };
                for t in [0.3, 0.7] {
                    self.push_direction_arrow(
                        PlanLayer::SectionMarkers,
                        start.lerp(end, t),
                        look_direction.y.atan2(look_direction.x),
                        (12.0 * pixel_cm).max(20.0),
                        Some(source.clone()),
                        StyleRole::SectionMarker,
                        Color::BLACK,
                        pixel_cm,
                    );
                }
            }
        }
    }
}

/// Editable vertices for a terrain control, survey object, or section marker.
pub fn editable_terrain_plan_handles(
    terrain: Option<&Terrain>,
    drawings: Option<&DrawingSet>,
    source: &PrimitiveSource,
) -> Vec<TerrainPlanHandle> {
    if source.kind == PlanItemKind::SectionMarker {
        let Some(drawings) = drawings else {
            return Vec::new();
        };
        let Some(view) = drawings.view(&source.id) else {
            return Vec::new();
        };
        let DrawingViewKind::Section { start, end, .. } = view.kind else {
            return Vec::new();
        };
        return [
            (0, start, TerrainPlanHandleKind::SectionStart),
            (1, end, TerrainPlanHandleKind::SectionEnd),
        ]
        .into_iter()
        .map(|(index, position, kind)| TerrainPlanHandle {
            source: source.clone(),
            index,
            position,
            kind,
        })
        .collect();
    }
    let Some(terrain) = terrain else {
        return Vec::new();
    };
    terrain_handle_points(terrain, source)
        .into_iter()
        .enumerate()
        .map(|(index, (position, kind))| TerrainPlanHandle {
            source: source.clone(),
            index,
            position,
            kind,
        })
        .collect()
}

/// Returns a cloned terrain with one displayed handle moved.
pub fn move_terrain_plan_handle(
    terrain: &Terrain,
    source: &PrimitiveSource,
    index: usize,
    position: PlanPoint,
) -> Option<Terrain> {
    if !position.is_finite() {
        return None;
    }
    let mut result = terrain.clone();
    set_terrain_handle_position(&mut result, source, index, position).then_some(result)
}

/// Returns a cloned terrain with the selected authored object translated.
pub fn translate_terrain_plan_object(
    terrain: &Terrain,
    source: &PrimitiveSource,
    dx: f64,
    dy: f64,
) -> Option<Terrain> {
    if !dx.is_finite() || !dy.is_finite() {
        return None;
    }
    if source.kind == PlanItemKind::TerrainSketchLink {
        let mut result = terrain.clone();
        let link = result.existing.sketch.link(&source.id)?.clone();
        for id in [&link.start, &link.end] {
            let point = result.existing.sketch.point_mut(id)?;
            point.position.x += dx;
            point.position.y += dy;
        }
        return Some(result);
    }
    let points = terrain_handle_points(terrain, source);
    if points.is_empty() {
        return None;
    }
    let mut result = terrain.clone();
    for (index, (point, _)) in points.into_iter().enumerate() {
        if !set_terrain_handle_position(
            &mut result,
            source,
            index,
            PlanPoint::new(point.x + dx, point.y + dy),
        ) {
            return None;
        }
    }
    if source.kind == PlanItemKind::TerrainControl
        && let Some(control) = result.control_mut(&source.id)
        && let GradingKind::Pad {
            surface: GradeSurface::Plane(plane),
            ..
        } = &mut control.kind
    {
        plane.anchor.x += dx;
        plane.anchor.y += dy;
    }
    Some(result)
}

/// Returns a cloned drawing set with one section endpoint moved.
pub fn move_section_marker_handle(
    drawings: &DrawingSet,
    view_id: &ObjectId,
    endpoint: usize,
    position: PlanPoint,
) -> Option<DrawingSet> {
    if !position.is_finite() {
        return None;
    }
    let mut result = drawings.clone();
    let view = result.views.iter_mut().find(|view| &view.id == view_id)?;
    let DrawingViewKind::Section { start, end, .. } = &mut view.kind else {
        return None;
    };
    match endpoint {
        0 => *start = position,
        1 => *end = position,
        _ => return None,
    }
    Some(result)
}

/// Returns a cloned drawing set with a section cut line translated.
pub fn translate_section_marker(
    drawings: &DrawingSet,
    view_id: &ObjectId,
    dx: f64,
    dy: f64,
) -> Option<DrawingSet> {
    if !dx.is_finite() || !dy.is_finite() {
        return None;
    }
    let mut result = drawings.clone();
    let view = result.views.iter_mut().find(|view| &view.id == view_id)?;
    let DrawingViewKind::Section { start, end, .. } = &mut view.kind else {
        return None;
    };
    for point in [start, end] {
        point.x += dx;
        point.y += dy;
    }
    Some(result)
}

fn terrain_handle_points(
    terrain: &Terrain,
    source: &PrimitiveSource,
) -> Vec<(PlanPoint, TerrainPlanHandleKind)> {
    let path = |points: &[PlanPoint], kind| {
        points
            .iter()
            .copied()
            .map(|point| (point, kind))
            .collect::<Vec<_>>()
    };
    match source.kind {
        PlanItemKind::TerrainControl => {
            let Some(control) = terrain.control(&source.id) else {
                return Vec::new();
            };
            match &control.kind {
                GradingKind::GradeLimit { boundary } | GradingKind::Pad { boundary, .. } => {
                    path(boundary, TerrainPlanHandleKind::Vertex)
                }
                GradingKind::Contour { path: value, .. } => {
                    path(&value.points, TerrainPlanHandleKind::PathControlPoint)
                }
                GradingKind::Path(value) => path(
                    &value.centerline.points,
                    TerrainPlanHandleKind::PathControlPoint,
                ),
                GradingKind::Step(value) => {
                    path(&value.path.points, TerrainPlanHandleKind::PathControlPoint)
                }
                GradingKind::RetainingWall(value) => {
                    path(&value.path.points, TerrainPlanHandleKind::PathControlPoint)
                }
            }
        }
        PlanItemKind::TerrainSurveyPoint => terrain
            .existing
            .points
            .iter()
            .find(|point| point.id == source.id)
            .map(|point| vec![(point.position.plan(), TerrainPlanHandleKind::SurveyPoint)])
            .unwrap_or_default(),
        PlanItemKind::TerrainSurveyContour => terrain
            .existing
            .contours
            .iter()
            .find(|item| item.id == source.id)
            .map(|item| path(&item.path.points, TerrainPlanHandleKind::PathControlPoint))
            .unwrap_or_default(),
        PlanItemKind::TerrainSurveyBreakline => terrain
            .existing
            .breaklines
            .iter()
            .find(|item| item.id == source.id)
            .map(|item| {
                item.points
                    .iter()
                    .map(|point| (point.plan(), TerrainPlanHandleKind::PathControlPoint))
                    .collect()
            })
            .unwrap_or_default(),
        PlanItemKind::TerrainSurveyRegion => terrain
            .existing
            .regions
            .iter()
            .find(|item| item.id == source.id)
            .map(|item| path(&item.boundary, TerrainPlanHandleKind::Vertex))
            .unwrap_or_default(),
        PlanItemKind::TerrainSurveyStep => terrain
            .existing
            .steps
            .iter()
            .find(|item| item.id == source.id)
            .map(|item| {
                path(
                    &item.step.path.points,
                    TerrainPlanHandleKind::PathControlPoint,
                )
            })
            .unwrap_or_default(),
        PlanItemKind::TerrainReferenceLine => terrain
            .existing
            .reference_lines
            .iter()
            .find(|item| item.id == source.id)
            .map(|item| {
                item.points
                    .iter()
                    .map(|point| (point.plan(), TerrainPlanHandleKind::PathControlPoint))
                    .collect()
            })
            .unwrap_or_default(),
        PlanItemKind::TerrainSketchPoint => terrain
            .existing
            .sketch
            .point(&source.id)
            .map(|point| vec![(point.position, TerrainPlanHandleKind::SketchPoint)])
            .unwrap_or_default(),
        PlanItemKind::TerrainSketchLink => {
            let sketch = &terrain.existing.sketch;
            let Some(link) = sketch.link(&source.id) else {
                return Vec::new();
            };
            let Some((start, end, _)) = sketch.link_profile(link) else {
                return Vec::new();
            };
            let station = link.bend.map(|bend| bend.clamped().station).unwrap_or(0.5);
            vec![(
                PlanPoint::new(
                    start.x + (end.x - start.x) * station,
                    start.y + (end.y - start.y) * station,
                ),
                TerrainPlanHandleKind::SketchBend,
            )]
        }
        _ => Vec::new(),
    }
}

fn set_terrain_handle_position(
    terrain: &mut Terrain,
    source: &PrimitiveSource,
    index: usize,
    position: PlanPoint,
) -> bool {
    match source.kind {
        PlanItemKind::TerrainControl => {
            let Some(control) = terrain.control_mut(&source.id) else {
                return false;
            };
            let point = match &mut control.kind {
                GradingKind::GradeLimit { boundary } | GradingKind::Pad { boundary, .. } => {
                    boundary.get_mut(index)
                }
                GradingKind::Contour { path, .. } => path.points.get_mut(index),
                GradingKind::Path(path) => path.centerline.points.get_mut(index),
                GradingKind::Step(step) => step.path.points.get_mut(index),
                GradingKind::RetainingWall(wall) => wall.path.points.get_mut(index),
            };
            point.map(|point| *point = position).is_some()
        }
        PlanItemKind::TerrainSurveyPoint => {
            let Some(point) = terrain
                .existing
                .points
                .iter_mut()
                .find(|point| point.id == source.id)
            else {
                return false;
            };
            if index != 0 {
                return false;
            }
            point.position.x = position.x;
            point.position.y = position.y;
            true
        }
        PlanItemKind::TerrainSurveyContour => terrain
            .existing
            .contours
            .iter_mut()
            .find(|item| item.id == source.id)
            .and_then(|item| item.path.points.get_mut(index))
            .map(|point| *point = position)
            .is_some(),
        PlanItemKind::TerrainSurveyBreakline => {
            let Some(point) = terrain
                .existing
                .breaklines
                .iter_mut()
                .find(|item| item.id == source.id)
                .and_then(|item| item.points.get_mut(index))
            else {
                return false;
            };
            point.x = position.x;
            point.y = position.y;
            true
        }
        PlanItemKind::TerrainSurveyRegion => terrain
            .existing
            .regions
            .iter_mut()
            .find(|item| item.id == source.id)
            .and_then(|item| item.boundary.get_mut(index))
            .map(|point| *point = position)
            .is_some(),
        PlanItemKind::TerrainSurveyStep => terrain
            .existing
            .steps
            .iter_mut()
            .find(|item| item.id == source.id)
            .and_then(|item| item.step.path.points.get_mut(index))
            .map(|point| *point = position)
            .is_some(),
        PlanItemKind::TerrainReferenceLine => {
            let Some(point) = terrain
                .existing
                .reference_lines
                .iter_mut()
                .find(|item| item.id == source.id)
                .and_then(|item| item.points.get_mut(index))
            else {
                return false;
            };
            point.x = position.x;
            point.y = position.y;
            true
        }
        PlanItemKind::TerrainSketchPoint => {
            if index != 0 {
                return false;
            }
            terrain
                .existing
                .sketch
                .point_mut(&source.id)
                .map(|point| point.position = position)
                .is_some()
        }
        PlanItemKind::TerrainSketchLink => {
            if index != 0 {
                return false;
            }
            let sketch = &mut terrain.existing.sketch;
            let Some(link) = sketch.link(&source.id).cloned() else {
                return false;
            };
            let Some((start, end, _)) = sketch.link_profile(&link) else {
                return false;
            };
            let Some(default) = sketch.default_bend(&link) else {
                return false;
            };
            let (dx, dy) = (end.x - start.x, end.y - start.y);
            let length_squared = dx * dx + dy * dy;
            let station =
                ((position.x - start.x) * dx + (position.y - start.y) * dy) / length_squared;
            let bend = link.bend.unwrap_or(default);
            sketch
                .link_mut(&source.id)
                .map(|link| {
                    link.bend = Some(
                        SketchBend {
                            station,
                            elevation: bend.elevation,
                        }
                        .clamped(),
                    )
                })
                .is_some()
        }
        _ => false,
    }
}

fn presented_surface(
    terrain: &Terrain,
    evaluation: &TerrainEvaluation,
    target: TerrainTarget,
) -> Option<Arc<Surface>> {
    if let Some(surface) = evaluation.surface(target) {
        return Some(Arc::clone(surface));
    }
    if target == TerrainTarget::Proposed
        && let Some(last) = last_valid_evaluation(terrain)
        && let Some(surface) = &last.proposed
    {
        return Some(Arc::clone(surface));
    }
    evaluation.existing.as_ref().map(Arc::clone)
}

fn cached_contours(
    source_hash: u64,
    target: TerrainTarget,
    interval: f64,
    surface: &Surface,
) -> Arc<Vec<ContourLine>> {
    let interval_bits = interval.to_bits();
    let cache = CONTOUR_CACHE.get_or_init(|| Mutex::new(Vec::new()));
    if let Ok(entries) = cache.lock()
        && let Some(hit) = entries.iter().find(|entry| {
            entry.source_hash == source_hash
                && entry.interval_bits == interval_bits
                && entry.target == target
        })
    {
        return Arc::clone(&hit.contours);
    }
    let contours = Arc::new(surface.contours(interval));
    if let Ok(mut entries) = cache.lock() {
        entries.retain(|entry| {
            !(entry.source_hash == source_hash
                && entry.interval_bits == interval_bits
                && entry.target == target)
        });
        entries.insert(
            0,
            ContourCacheEntry {
                source_hash,
                interval_bits,
                target,
                contours: Arc::clone(&contours),
            },
        );
        entries.truncate(12);
    }
    contours
}

fn item_source(kind: PlanItemKind, id: &ObjectId) -> PrimitiveSource {
    PrimitiveSource {
        kind,
        id: id.clone(),
    }
}

fn shape_style(role: StyleRole, fill: Option<Color>, stroke: Option<StrokeStyle>) -> DrawStyle {
    DrawStyle {
        role,
        fill,
        raster_fill: None,
        stroke,
        text: None,
    }
}

fn stroke(color: Color, width_cm: f32, dash: &[f32]) -> StrokeStyle {
    StrokeStyle {
        color,
        width_cm,
        cap: LineCap::Round,
        join: LineJoin::Round,
        dash_pattern_cm: dash.to_vec(),
        dash_offset_cm: 0.0,
    }
}

fn plan_vec(point: PlanPoint) -> Vec2 {
    Vec2::new(point.x as f32, point.y as f32)
}

fn clip_line_to_rect(start: Vec2, end: Vec2, bounds: ModelRect) -> Option<(Vec2, Vec2)> {
    let delta = end - start;
    let mut low = 0.0_f32;
    let mut high = 1.0_f32;
    for (origin, direction, minimum, maximum) in [
        (start.x, delta.x, bounds.min.x, bounds.max.x),
        (start.y, delta.y, bounds.min.y, bounds.max.y),
    ] {
        if direction.abs() <= f32::EPSILON {
            if origin < minimum || origin > maximum {
                return None;
            }
            continue;
        }
        let first = (minimum - origin) / direction;
        let second = (maximum - origin) / direction;
        let enter = first.min(second);
        let leave = first.max(second);
        low = low.max(enter);
        high = high.min(leave);
        if low > high {
            return None;
        }
    }
    Some((start + delta * low, start + delta * high))
}

fn contour_is_major(elevation: f64, interval: f64, every: u32) -> bool {
    every <= 1 || ((elevation / interval).round() as i64).rem_euclid(i64::from(every)) == 0
}

fn polyline_length(points: &[PlanPoint], closed: bool) -> f64 {
    let open = points
        .windows(2)
        .map(|points| points[0].distance(points[1]))
        .sum::<f64>();
    if closed && points.len() > 2 {
        open + points[points.len() - 1].distance(points[0])
    } else {
        open
    }
}

fn point_and_angle_at(points: &[PlanPoint], closed: bool, station: f64) -> Option<(Vec2, f32)> {
    let segment_count = points.len().saturating_sub(1) + usize::from(closed && points.len() > 2);
    let mut walked = 0.0;
    for index in 0..segment_count {
        let a = points[index];
        let b = points[(index + 1) % points.len()];
        let length = a.distance(b);
        if station <= walked + length || index + 1 == segment_count {
            let t = if length > 0.0 {
                ((station - walked) / length).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let point = Vec2::new(
                (a.x + (b.x - a.x) * t) as f32,
                (a.y + (b.y - a.y) * t) as f32,
            );
            return Some((point, (b.y - a.y).atan2(b.x - a.x) as f32));
        }
        walked += length;
    }
    None
}

fn upright_angle(mut angle: f32) -> f32 {
    if angle > FRAC_PI_2 {
        angle -= PI;
    } else if angle < -FRAC_PI_2 {
        angle += PI;
    }
    angle
}

fn boxes_intersect(a: (Vec2, Vec2), b: (Vec2, Vec2)) -> bool {
    a.0.x <= b.1.x && a.1.x >= b.0.x && a.0.y <= b.1.y && a.1.y >= b.0.y
}

fn polygon_center(points: &[PlanPoint]) -> Option<PlanPoint> {
    if points.is_empty() {
        return None;
    }
    Some(PlanPoint::new(
        points.iter().map(|point| point.x).sum::<f64>() / points.len() as f64,
        points.iter().map(|point| point.y).sum::<f64>() / points.len() as f64,
    ))
}

fn elevation_bands(terrain: &Terrain, surface: &Surface) -> Vec<(f64, f64)> {
    let Some((lo, hi)) = surface.elevation_range() else {
        return Vec::new();
    };
    if let Some(interval) = terrain
        .display
        .elevation_band_interval_cm
        .filter(|interval| interval.is_finite() && *interval > 0.0)
    {
        let reference = terrain.datum.reference_elevation_cm;
        let start_absolute = ((lo + reference) / interval).floor() * interval;
        let mut end_absolute = ((hi + reference) / interval).ceil() * interval;
        if end_absolute <= start_absolute {
            end_absolute = start_absolute + interval;
        }
        let count =
            (((end_absolute - start_absolute) / interval).round() as usize).clamp(1, 10_000);
        return (0..count)
            .map(|index| {
                let lower = start_absolute + index as f64 * interval - reference;
                (lower, lower + interval)
            })
            .collect();
    }
    if hi <= lo {
        return vec![(lo, hi)];
    }
    (0..5)
        .map(|index| {
            (
                lo + (hi - lo) * index as f64 / 5.0,
                lo + (hi - lo) * (index + 1) as f64 / 5.0,
            )
        })
        .collect()
}

fn slope_color(index: usize) -> Color {
    const COLORS: [Color; 6] = [
        Color(0x504A_AA72),
        Color(0x507E_B65B),
        Color(0x50C6_C451),
        Color(0x50E2_A64A),
        Color(0x50D4_6E43),
        Color(0x50A9_3B4C),
    ];
    COLORS[index.min(COLORS.len() - 1)]
}

fn elevation_color(index: usize, count: usize) -> Color {
    const COLORS: [Color; 5] = [
        Color(0x5043_78B1),
        Color(0x505C_A9B5),
        Color(0x507E_BC74),
        Color(0x50D2_B55B),
        Color(0x50B7_694C),
    ];
    if count <= 1 {
        return COLORS[0];
    }
    let position = index.min(count - 1) as f32 * (COLORS.len() - 1) as f32 / (count - 1) as f32;
    let lower = position.floor() as usize;
    let upper = position.ceil() as usize;
    let amount = position - lower as f32;
    if lower == upper {
        return COLORS[lower];
    }
    let channel = |shift| {
        let a = ((COLORS[lower].0 >> shift) & 0xFF_u32) as f32;
        let b = ((COLORS[upper].0 >> shift) & 0xFF_u32) as f32;
        (a + (b - a) * amount).round() as u32
    };
    Color((channel(24) << 24) | (channel(16) << 16) | (channel(8) << 8) | channel(0))
}
