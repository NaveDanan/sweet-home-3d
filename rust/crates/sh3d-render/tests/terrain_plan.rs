use std::collections::BTreeMap;
use std::time::Instant;

use glam::Vec2;
use sh3d_core::drawing::{
    DrawingSet, DrawingSheet, DrawingView, DrawingViewKind, PaperSize, SheetViewport,
};
use sh3d_core::terrain::{
    AnalysisOverlay, ElevatedPoint, ElevationRegion, GradeSurface, GradingControl, GradingKind,
    PlanPoint, PlaneGrade, Side, SurveyPoint, Terrain,
};
use sh3d_core::{Home, ObjectId, Site, Wall};
use sh3d_render::{
    LengthUnitSystem, ModelRect, PlanDisplayList, PlanDisplayOptions, PlanHitTestIndex,
    PlanInteractionOptions, PlanItemKind, PlanViewport, PrimitiveGeometry, PrimitiveSource,
    StyleRole, editable_terrain_plan_handles, move_terrain_plan_handle, terrain_legend_items,
};
use sh3d_terrain::{evaluate_cached, source_hash};

fn rect(x0: f64, y0: f64, x1: f64, y1: f64) -> Vec<PlanPoint> {
    vec![
        PlanPoint::new(x0, y0),
        PlanPoint::new(x1, y0),
        PlanPoint::new(x1, y1),
        PlanPoint::new(x0, y1),
    ]
}

fn slope_terrain() -> Terrain {
    let mut terrain = Terrain::default();
    terrain.id = "terrain-plan".into();
    terrain.datum.reference_elevation_cm = 10_600.0;
    terrain.display.major_contour_every = 1;
    terrain.display.show_proposed_contours = false;
    let plane = PlaneGrade::from_points(
        ElevatedPoint::new(0.0, 0.0, 0.0),
        ElevatedPoint::new(0.0, 4000.0, -600.0),
    )
    .unwrap();
    terrain.existing.regions.push(ElevationRegion {
        id: "slope".into(),
        boundary: rect(0.0, 0.0, 3000.0, 4000.0),
        surface: GradeSurface::Plane(plane),
        enabled: true,
    });
    terrain
}

fn terrain_home(terrain: Terrain) -> Home {
    let mut home = Home::default();
    home.compass.visible = false;
    home.site = Some(Site {
        x: 1500.0,
        y: 2000.0,
        width: 3000.0,
        depth: 4000.0,
        ..Site::default()
    });
    home.terrain = Some(terrain);
    home
}

fn viewport() -> PlanViewport {
    PlanViewport::new(
        ModelRect::new(Vec2::new(-200.0, -200.0), Vec2::new(4200.0, 4200.0)),
        0.2,
    )
}

fn options() -> PlanDisplayOptions {
    PlanDisplayOptions {
        grid_visible: false,
        ..PlanDisplayOptions::default()
    }
}

fn source(kind: PlanItemKind, id: &str) -> PrimitiveSource {
    PrimitiveSource {
        kind,
        id: id.into(),
    }
}

#[test]
fn no_active_terrain_leaves_the_display_list_unchanged() {
    let mut baseline = Home::default();
    baseline.compass.visible = false;
    let mut suspended = baseline.clone();
    suspended.terrain = Some(slope_terrain());

    let baseline = PlanDisplayList::from_home(&baseline, viewport(), &options());
    let suspended = PlanDisplayList::from_home(&suspended, viewport(), &options());
    assert_eq!(suspended.primitives().len(), baseline.primitives().len());
    assert_eq!(suspended.canonical_hash64(), baseline.canonical_hash64());
}

#[test]
fn exact_slope_contours_have_model_positions_and_absolute_labels() {
    let home = terrain_home(slope_terrain());
    let display = PlanDisplayList::from_home(&home, viewport(), &options());

    let contour = display.primitives().iter().find(|primitive| {
        primitive.style.role == StyleRole::TerrainExistingContour
            && matches!(
                &primitive.geometry,
                PrimitiveGeometry::Polyline { points_cm, .. }
                    if points_cm.len() >= 2
                        && points_cm.iter().all(|point| (point.y - 2000.0).abs() <= 0.1)
            )
    });
    assert!(
        contour.is_some(),
        "the +103.00 m contour should be at plan y=2000 cm"
    );
    assert!(display.primitives().iter().any(|primitive| {
        matches!(&primitive.geometry, PrimitiveGeometry::Text { value, position_cm, .. }
            if value == "103.00" && (position_cm.y - 2000.0).abs() <= 0.1)
    }));
}

#[test]
fn imperial_plan_formats_absolute_contours_in_survey_feet() {
    let home = terrain_home(slope_terrain());
    let mut imperial = options();
    imperial.length_unit = LengthUnitSystem::Imperial;
    let display = PlanDisplayList::from_home(&home, viewport(), &imperial);

    assert!(display.primitives().iter().any(|primitive| {
        matches!(&primitive.geometry, PrimitiveGeometry::Text { value, position_cm, .. }
            if value == "337.93'" && (position_cm.y - 2000.0).abs() <= 0.1)
    }));
}

#[test]
fn configured_elevation_interval_drives_overlay_and_unit_aware_legend() {
    let mut terrain = slope_terrain();
    terrain.display.overlay = AnalysisOverlay::Elevation;
    terrain.display.elevation_band_interval_cm = Some(200.0);
    let legend = terrain_legend_items(&terrain, LengthUnitSystem::Metric);
    assert_eq!(
        legend
            .iter()
            .map(|item| item.label.as_str())
            .collect::<Vec<_>>(),
        ["100.00–102.00 m", "102.00–104.00 m", "104.00–106.00 m"]
    );
    assert_eq!(
        terrain_legend_items(&terrain, LengthUnitSystem::Imperial)[0].label,
        "328.08'–334.65'"
    );

    let display = PlanDisplayList::from_home(&terrain_home(terrain), viewport(), &options());
    let mut overlay_colors = Vec::new();
    for color in display
        .primitives()
        .iter()
        .filter(|primitive| primitive.style.role == StyleRole::TerrainAnalysis)
        .filter_map(|primitive| primitive.style.fill)
    {
        if !overlay_colors.contains(&color) {
            overlay_colors.push(color);
        }
    }
    assert!(overlay_colors.len() >= 2);
    assert!(
        overlay_colors
            .iter()
            .all(|color| legend.iter().any(|item| item.color == *color))
    );
}

#[test]
fn display_flags_remove_only_their_layer() {
    let mut terrain = slope_terrain();
    terrain.display.show_proposed_contours = true;
    let original_hash = source_hash(&terrain);
    let original_evaluation = evaluate_cached(&terrain);
    let home = terrain_home(terrain.clone());
    let visible = PlanDisplayList::from_home(&home, viewport(), &options());
    let proposed_before = visible
        .primitives()
        .iter()
        .filter(|primitive| primitive.style.role == StyleRole::TerrainProposedContour)
        .count();
    assert!(proposed_before > 0);

    let mut hidden_terrain = terrain.clone();
    hidden_terrain.display.show_existing_contours = false;
    let hidden = PlanDisplayList::from_home(
        &terrain_home(hidden_terrain.clone()),
        viewport(),
        &options(),
    );
    assert_eq!(source_hash(&hidden_terrain), original_hash);
    assert_eq!(hidden_terrain.existing, terrain.existing);
    assert_eq!(
        evaluate_cached(&hidden_terrain).source_hash,
        original_evaluation.source_hash
    );
    assert!(
        !hidden
            .primitives()
            .iter()
            .any(|primitive| primitive.style.role == StyleRole::TerrainExistingContour)
    );
    assert_eq!(
        hidden
            .primitives()
            .iter()
            .filter(|primitive| primitive.style.role == StyleRole::TerrainProposedContour)
            .count(),
        proposed_before
    );
}

fn pad_home() -> Home {
    let mut terrain = slope_terrain();
    terrain.display.show_existing_contours = false;
    terrain.display.show_survey = true;
    terrain.display.show_spot_elevations = true;
    terrain.display.show_grade_limits = false;
    terrain.existing.points.push(SurveyPoint {
        id: "survey-1".into(),
        position: ElevatedPoint::new(2500.0, 500.0, -75.0),
        code: String::new(),
        enabled: true,
        source: None,
    });
    terrain.grading.push(GradingControl {
        id: "limit".into(),
        name: String::new(),
        enabled: true,
        kind: GradingKind::GradeLimit {
            boundary: rect(400.0, 400.0, 1600.0, 1600.0),
        },
    });
    terrain.grading.push(GradingControl {
        id: "pad".into(),
        name: String::new(),
        enabled: true,
        kind: GradingKind::Pad {
            boundary: rect(500.0, 500.0, 1500.0, 1500.0),
            surface: GradeSurface::Flat { elevation: -120.0 },
            excavate: false,
        },
    });
    terrain_home(terrain)
}

#[test]
fn terrain_hit_testing_is_typed_visible_and_below_home_items() {
    let mut home = pad_home();
    let index = PlanHitTestIndex::from_home(
        &home,
        viewport(),
        &options(),
        &PlanInteractionOptions::default(),
    );
    assert_eq!(
        index.first_at(Vec2::new(500.0, 900.0)),
        Some(source(PlanItemKind::TerrainControl, "pad"))
    );
    assert_eq!(
        index.first_at(Vec2::new(2501.0, 501.0)),
        Some(source(PlanItemKind::TerrainSurveyPoint, "survey-1"))
    );

    home.walls.push(wall("wall", 500.0, 900.0, 1500.0, 900.0));
    let overlapped = PlanHitTestIndex::from_home(
        &home,
        viewport(),
        &options(),
        &PlanInteractionOptions::default(),
    );
    assert_eq!(
        overlapped.first_at(Vec2::new(500.0, 900.0)),
        Some(source(PlanItemKind::Wall, "wall"))
    );

    home.terrain.as_mut().unwrap().display.show_survey = false;
    home.terrain.as_mut().unwrap().display.show_spot_elevations = false;
    let hidden = PlanHitTestIndex::from_home(
        &home,
        viewport(),
        &options(),
        &PlanInteractionOptions::default(),
    );
    assert!(
        !hidden
            .hits_at(Vec2::new(2500.0, 500.0))
            .contains(&source(PlanItemKind::TerrainSurveyPoint, "survey-1"))
    );
}

#[test]
fn moving_a_pad_vertex_returns_a_changed_terrain_clone() {
    let home = pad_home();
    let terrain = home.terrain.as_ref().unwrap();
    let pad = source(PlanItemKind::TerrainControl, "pad");
    let handles = editable_terrain_plan_handles(Some(terrain), None, &pad);
    assert_eq!(handles.len(), 4);
    let moved = move_terrain_plan_handle(terrain, &pad, 2, PlanPoint::new(1700.0, 1800.0)).unwrap();
    let GradingKind::Pad { boundary, .. } = &moved.control(&"pad".into()).unwrap().kind else {
        panic!("pad changed kind");
    };
    assert_eq!(boundary[2], PlanPoint::new(1700.0, 1800.0));
    let GradingKind::Pad {
        boundary: original, ..
    } = &terrain.control(&"pad".into()).unwrap().kind
    else {
        unreachable!()
    };
    assert_eq!(original[2], PlanPoint::new(1500.0, 1500.0));
}

#[test]
fn section_marker_contains_identifier_and_sheet_reference() {
    let mut home = Home::default();
    home.compass.visible = false;
    let mut drawings = DrawingSet::default();
    let view = DrawingView::new(
        "Section A",
        DrawingViewKind::Section {
            identifier: "A".into(),
            start: PlanPoint::new(100.0, -1000.0),
            end: PlanPoint::new(100.0, 5000.0),
            look: Side::Left,
            depth_cm: 2000.0,
        },
    );
    drawings.sheets.push(DrawingSheet {
        id: "sheet".into(),
        number: "A-201".into(),
        title: "Sections".into(),
        paper: PaperSize::A3,
        landscape: true,
        margin_mm: 10.0,
        revision: String::new(),
        date: String::new(),
        viewports: vec![SheetViewport {
            id: "viewport".into(),
            view_id: view.id.clone(),
            scale: 100.0,
            position_mm: [10.0, 10.0],
            size_mm: [200.0, 100.0],
            center: None,
            show_title: true,
        }],
        included: true,
    });
    drawings.views.push(view.clone());
    home.drawing_set = Some(drawings);

    let display = PlanDisplayList::from_home(&home, viewport(), &options());
    let labels = display
        .primitives()
        .iter()
        .filter_map(|primitive| {
            (primitive.source.as_ref()
                == Some(&PrimitiveSource {
                    kind: PlanItemKind::SectionMarker,
                    id: view.id.clone(),
                }))
            .then_some(&primitive.geometry)
        })
        .filter_map(|geometry| match geometry {
            PrimitiveGeometry::Text {
                position_cm, value, ..
            } if value == "A / A-201" => Some(*position_cm),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(labels.len(), 2);
    assert!(labels.iter().all(|position| {
        (-200.0..=4200.0).contains(&position.x) && (-200.0..=4200.0).contains(&position.y)
    }));
}

#[test]
fn ten_thousand_survey_points_remain_practical() {
    let mut terrain = Terrain::default();
    terrain.display.show_existing_contours = false;
    terrain.display.show_proposed_contours = false;
    terrain.display.show_spot_elevations = false;
    terrain.display.show_no_data = false;
    for y in 0..100 {
        for x in 0..100 {
            terrain.existing.points.push(SurveyPoint {
                id: ObjectId::explicit(format!("p-{x}-{y}")),
                position: ElevatedPoint::new(
                    x as f64 * 30.0,
                    y as f64 * 30.0,
                    (x + y) as f64 * 0.1,
                ),
                code: String::new(),
                enabled: true,
                source: None,
            });
        }
    }
    let home = terrain_home(terrain);
    let started = Instant::now();
    let display = PlanDisplayList::from_home(&home, viewport(), &options());
    let elapsed = started.elapsed();
    eprintln!(
        "10k survey terrain plan: {:?}, {} primitives",
        elapsed,
        display.primitives().len()
    );
    assert!(display.primitives().len() >= 20_000);
    assert!(elapsed.as_secs_f32() < 30.0, "10k plan took {elapsed:?}");
}

fn wall(id: &str, x0: f32, y0: f32, x1: f32, y1: f32) -> Wall {
    Wall {
        id: id.into(),
        properties: BTreeMap::new(),
        x_start: x0,
        y_start: y0,
        x_end: x1,
        y_end: y1,
        thickness: 20.0,
        height: None,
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
        symmetric: true,
        pattern: None,
        top_color: None,
    }
}
