use glam::Vec2;
use sh3d_core::{
    DimensionLine, Home, HomePieceOfFurniture, Label, Polyline, PolylineArrowStyle,
    PolylineCapStyle, PolylineDashStyle, PolylineJoinStyle, Room, Wall,
};
use sh3d_render::{
    AlignmentObjectKind, AngleFeedback, Color, CompassDisplay, LengthUnitSystem, ModelRect,
    PlanDisplayList, PlanDisplayOptions, PlanFeedback, PlanHandleKind, PlanHitTestIndex,
    PlanInteractionOptions, PlanItemKind, PlanLayer, PlanMeasurementFormat, PlanOverlayDisplayList,
    PlanTextHitRegion, PlanViewport, PrimitiveGeometry, PrimitiveSource, StyleRole,
};
use std::collections::BTreeMap;
use std::fs::File;
use std::path::Path;

fn viewport(scale: f32) -> PlanViewport {
    PlanViewport::new(
        ModelRect::new(Vec2::new(-200.0, -200.0), Vec2::new(400.0, 400.0)),
        scale,
    )
}

fn options(home: &Home) -> PlanDisplayOptions {
    PlanDisplayOptions {
        grid_visible: false,
        compass: CompassDisplay::from(&home.compass),
        ..PlanDisplayOptions::default()
    }
}

#[test]
fn distant_scene_resource_leaves_house_plan_and_hits_unchanged_but_remains_in_3d() {
    let mut home = Home::default();
    home.compass.visible = false;
    let mut chair = HomePieceOfFurniture::new("chair", "Chair", 40., 40., 90.);
    chair.x = 50.;
    chair.y = 50.;
    home.furniture.push(chair);
    let before = PlanDisplayList::from_home(&home, viewport(1.0), &options(&home));
    let mut bank = HomePieceOfFurniture::new("bank", "Bank", 80000., 46500., 1049.8);
    bank.set_plan_visible(false);
    home.furniture.push(bank);
    let display = PlanDisplayList::from_home(&home, viewport(1.0), &options(&home));
    assert_eq!(display, before);
    let index = PlanHitTestIndex::from_home(
        &home, viewport(1.0), &options(&home), &PlanInteractionOptions::default(),
    );
    assert_eq!(index.hits_at(Vec2::new(50., 50.)), vec![source(PlanItemKind::Furniture, "chair")]);
    assert!(index.hits_at(Vec2::new(150., 150.)).is_empty());
    let graph = sh3d_scene::SceneGraph::from_home(&home);
    assert!(graph.node_by_key("furniture:bank").unwrap().visibility.effective);
    home.furniture[1].set_plan_visible(true);
    assert_ne!(PlanDisplayList::from_home(&home, viewport(1.0), &options(&home)), before);
}

fn source(kind: PlanItemKind, id: &str) -> PrimitiveSource {
    PrimitiveSource {
        kind,
        id: id.into(),
    }
}

fn wall(id: &str, start: Vec2, end: Vec2, thickness: f32) -> Wall {
    Wall {
        id: id.into(),
        properties: BTreeMap::new(),
        x_start: start.x,
        y_start: start.y,
        x_end: end.x,
        y_end: end.y,
        thickness,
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

fn room(id: &str, min: Vec2, max: Vec2, ceiling_visible: bool) -> Room {
    Room {
        id: id.into(),
        properties: BTreeMap::new(),
        points: vec![min, Vec2::new(max.x, min.y), max, Vec2::new(min.x, max.y)],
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
        ceiling_visible,
        ceiling_color: None,
        ceiling_texture: None,
        ceiling_shininess: 0.0,
        ceiling_flat: false,
        level_id: None,
    }
}

fn polyline(id: &str, y: f32) -> Polyline {
    Polyline {
        id: id.into(),
        properties: BTreeMap::new(),
        points: vec![Vec2::new(0.0, y), Vec2::new(100.0, y)],
        thickness: 2.0,
        cap_style: PolylineCapStyle::Butt,
        join_style: PolylineJoinStyle::Miter,
        dash_style: PolylineDashStyle::Solid,
        dash_pattern: None,
        dash_offset: 0.0,
        start_arrow_style: PolylineArrowStyle::None,
        end_arrow_style: PolylineArrowStyle::None,
        closed_path: false,
        color: 0xFF00_0000,
        elevation: None,
        level_id: None,
    }
}

fn dimension(id: &str, length: f32, y: f32) -> DimensionLine {
    DimensionLine {
        id: id.into(),
        properties: BTreeMap::new(),
        x_start: 0.0,
        y_start: y,
        elevation_start: 0.0,
        x_end: length,
        y_end: y,
        elevation_end: 0.0,
        offset: 0.0,
        end_mark_size: 10.0,
        pitch: 0.0,
        length_style: None,
        color: None,
        visible_in_3d: false,
        level_id: None,
    }
}

fn label(id: &str, point: Vec2) -> Label {
    Label {
        id: id.into(),
        properties: BTreeMap::new(),
        text: id.to_owned(),
        x: point.x,
        y: point.y,
        style: None,
        color: None,
        outline_color: None,
        angle: 0.0,
        pitch: None,
        elevation: 0.0,
        level_id: None,
    }
}

fn text_bounds(source: PrimitiveSource, min: Vec2, max: Vec2) -> PlanTextHitRegion {
    PlanTextHitRegion {
        source,
        points_cm: vec![min, Vec2::new(max.x, min.y), max, Vec2::new(min.x, max.y)],
    }
}

#[test]
fn selection_passes_are_interleaved_in_java_order_and_repeatable() {
    let mut home = Home::default();
    home.compass.x = 200.0;
    home.compass.y = 200.0;
    home.rooms
        .push(room("room", Vec2::ZERO, Vec2::splat(100.0), true));
    home.walls.push(wall(
        "wall",
        Vec2::new(0.0, 20.0),
        Vec2::new(100.0, 20.0),
        10.0,
    ));
    let mut piece = HomePieceOfFurniture::new("piece", "Piece", 30.0, 20.0, 60.0);
    piece.x = 50.0;
    piece.y = 50.0;
    home.furniture.push(piece);
    home.polylines.push(polyline("polyline", 40.0));
    home.dimension_lines
        .push(dimension("dimension", 100.0, 60.0));
    home.labels.push(label("label", Vec2::new(80.0, 80.0)));
    home.set_selected_items(vec![
        "polyline".into(),
        "dimension".into(),
        "label".into(),
        home.compass.id.clone(),
        "room".into(),
        "wall".into(),
        "piece".into(),
    ]);
    let interaction = PlanInteractionOptions {
        text_hit_regions: vec![text_bounds(
            source(PlanItemKind::Label, "label"),
            Vec2::new(70.0, 75.0),
            Vec2::new(90.0, 85.0),
        )],
        ..PlanInteractionOptions::default()
    };
    let base = PlanDisplayList::from_home(&home, viewport(0.5), &options(&home));
    let overlay =
        PlanOverlayDisplayList::from_base_display_list(&home, &base, viewport(0.5), &interaction);
    let repeated =
        PlanOverlayDisplayList::from_base_display_list(&home, &base, viewport(0.5), &interaction);

    assert!(overlay.is_layer_ordered());
    assert!(overlay.handles().is_empty());
    assert_eq!(overlay.canonical_hash64(), repeated.canonical_hash64());
    let layers = overlay
        .primitives()
        .iter()
        .map(|primitive| primitive.layer)
        .collect::<Vec<_>>();
    for layer in [
        PlanLayer::PolylineSelection,
        PlanLayer::DimensionSelection,
        PlanLayer::LabelSelection,
        PlanLayer::CompassSelection,
        PlanLayer::RoomSelection,
        PlanLayer::WallSelection,
        PlanLayer::FurnitureSelection,
    ] {
        assert!(layers.contains(&layer), "missing {layer:?}");
    }
    assert!(layers.windows(2).all(|pair| pair[0] <= pair[1]));
    assert!(
        overlay
            .primitives()
            .iter()
            .any(|primitive| primitive.style.role == StyleRole::SelectionPoint)
    );
    let merged = overlay.merged_primitives(&base);
    assert!(merged.windows(2).all(|pair| pair[0].layer <= pair[1].layer));
    let polyline_outline = overlay
        .primitives()
        .iter()
        .find(|primitive| {
            primitive.layer == PlanLayer::PolylineSelection
                && primitive.style.role == StyleRole::SelectionOutline
        })
        .unwrap();
    assert_eq!(
        polyline_outline.style.stroke.as_ref().unwrap().width_cm,
        10.0
    );
}

#[test]
fn furniture_handle_anchors_are_model_exact_and_pixel_constant() {
    let mut home = Home::default();
    let mut piece = HomePieceOfFurniture::new("piece", "Piece", 40.0, 20.0, 60.0);
    piece.x = 50.0;
    piece.y = 60.0;
    piece.angle = std::f32::consts::FRAC_PI_2;
    let points = piece.points();
    home.furniture.push(piece);
    home.set_selected_items(vec!["piece".into()]);

    let large = PlanOverlayDisplayList::from_home(
        &home,
        viewport(0.5),
        &options(&home),
        &PlanInteractionOptions::default(),
    );
    let small = PlanOverlayDisplayList::from_home(
        &home,
        viewport(2.0),
        &options(&home),
        &PlanInteractionOptions::default(),
    );
    let rotate = large
        .handles()
        .iter()
        .find(|handle| handle.kind == PlanHandleKind::Rotate)
        .unwrap();
    let resize = large
        .handles()
        .iter()
        .find(|handle| handle.kind == PlanHandleKind::Resize)
        .unwrap();
    assert_eq!(rotate.position_cm, points[0]);
    assert_eq!(resize.position_cm, points[2]);
    assert_eq!(rotate.hit_radius_cm, 10.0);
    assert_eq!(small.handles()[0].hit_radius_cm, 2.5);
    assert!(
        large
            .handles_at(points[0] + Vec2::new(9.0, 0.0))
            .any(|handle| handle.kind == PlanHandleKind::Rotate)
    );
    assert!(
        !small
            .handles_at(points[0] + Vec2::new(9.0, 0.0))
            .any(|handle| handle.kind == PlanHandleKind::Rotate)
    );
}

#[test]
fn furniture_corners_draw_java_indicator_shapes() {
    fn polylines(overlay: &PlanOverlayDisplayList, role: StyleRole) -> Vec<Vec<Vec2>> {
        overlay
            .primitives()
            .iter()
            .filter(|primitive| primitive.style.role == role)
            .filter_map(|primitive| match &primitive.geometry {
                PrimitiveGeometry::Polyline { points_cm, .. } => Some(points_cm.clone()),
                _ => None,
            })
            .collect()
    }
    fn assert_near(actual: Vec2, expected: Vec2) {
        assert!(
            actual.distance(expected) < 1e-3,
            "{actual:?} != {expected:?}"
        );
    }

    let mut home = Home::default();
    let mut piece = HomePieceOfFurniture::new("piece", "Piece", 40.0, 20.0, 60.0);
    piece.x = 50.0;
    piece.y = 60.0;
    let points = piece.points();
    home.furniture.push(piece);
    home.set_selected_items(vec!["piece".into()]);
    // One pixel per centimeter, so indicator pixels map to model units.
    let overlay = PlanOverlayDisplayList::from_home(
        &home,
        viewport(1.0),
        &options(&home),
        &PlanInteractionOptions::default(),
    );

    // Rotation: point circle plus a round arrow from 45° to 225° at top left.
    assert!(overlay.primitives().iter().any(|primitive| {
        primitive.style.role == StyleRole::HandleRotation
            && primitive.geometry
                == PrimitiveGeometry::Circle {
                    center_cm: points[0],
                    radius_cm: 1.5,
                }
    }));
    let rotation = polylines(&overlay, StyleRole::HandleRotation);
    let arc = rotation.iter().max_by_key(|points| points.len()).unwrap();
    assert_near(arc[0], points[0] + Vec2::new(5.657, -5.657));
    assert_near(*arc.last().unwrap(), points[0] + Vec2::new(-5.657, 5.657));

    // Elevation: square point, then a one-arrow line placed up and right.
    let elevation = polylines(&overlay, StyleRole::HandleElevation);
    assert!(elevation.contains(&vec![
        points[1] + Vec2::new(6.5, -11.5),
        points[1] + Vec2::new(6.5, -1.5),
    ]));

    // Height: square point, then a two-arrow line placed down and left.
    let height = polylines(&overlay, StyleRole::HandleHeight);
    assert!(height.contains(&vec![
        points[3] + Vec2::new(-7.5, 1.5),
        points[3] + Vec2::new(-7.5, 13.5),
    ]));

    // Resize: bracket and diagonal arrow at bottom right.
    let resize = polylines(&overlay, StyleRole::HandleResize);
    assert!(resize.contains(&vec![
        points[2] + Vec2::new(3.5, 3.5),
        points[2] + Vec2::new(9.0, 9.0),
    ]));

    // Rotated pieces rotate indicator anchors but keep elevation upright.
    home.furniture[0].angle = std::f32::consts::FRAC_PI_2;
    let points = home.furniture[0].points();
    let overlay = PlanOverlayDisplayList::from_home(
        &home,
        viewport(1.0),
        &options(&home),
        &PlanInteractionOptions::default(),
    );
    let base = points[1] + Vec2::new(6.5, 6.5);
    let elevation = polylines(&overlay, StyleRole::HandleElevation);
    let line = elevation
        .iter()
        .find(|line| line.len() == 2 && (line[0].x - base.x).abs() < 1e-3)
        .unwrap();
    assert_near(line[0], base + Vec2::new(0.0, -5.0));
    assert_near(line[1], base + Vec2::new(0.0, 5.0));
}

#[test]
fn wall_handles_draw_java_resize_and_arc_extent_indicators() {
    let mut home = Home::default();
    home.walls
        .push(wall("wall", Vec2::ZERO, Vec2::new(100.0, 0.0), 10.0));
    home.set_selected_items(vec!["wall".into()]);
    let overlay = PlanOverlayDisplayList::from_home(
        &home,
        viewport(1.0),
        &options(&home),
        &PlanInteractionOptions::default(),
    );

    let resize_handles = overlay
        .handles()
        .iter()
        .filter(|handle| handle.kind == PlanHandleKind::Resize)
        .collect::<Vec<_>>();
    let arc_handle = overlay
        .handles()
        .iter()
        .find(|handle| handle.kind == PlanHandleKind::ArcExtent)
        .expect("selected wall should expose its curve handle");
    assert_eq!(resize_handles.len(), 2);
    assert_eq!(resize_handles[0].position_cm, Vec2::ZERO);
    assert_eq!(resize_handles[1].position_cm, Vec2::new(100.0, 0.0));
    assert_eq!(arc_handle.position_cm, Vec2::new(50.0, -5.0));
    assert!(
        overlay
            .handles_at(Vec2::new(100.0, 0.0))
            .any(|handle| handle.kind == PlanHandleKind::Resize)
    );
    assert!(
        overlay
            .handles_at(Vec2::new(50.0, -5.0))
            .any(|handle| handle.kind == PlanHandleKind::ArcExtent)
    );

    let polylines = |role| {
        overlay
            .primitives()
            .iter()
            .filter(|primitive| primitive.style.role == role)
            .filter_map(|primitive| match &primitive.geometry {
                PrimitiveGeometry::Polyline { points_cm, .. } => Some(points_cm.clone()),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    let resize = polylines(StyleRole::HandleResize);
    assert!(resize.contains(&vec![Vec2::new(105.0, -2.0), Vec2::new(105.0, 2.0),]));
    assert!(resize.contains(&vec![
        Vec2::new(108.7, -1.8),
        Vec2::new(112.0, 0.0),
        Vec2::new(108.7, 1.8),
    ]));
    let arc = polylines(StyleRole::HandleArcExtent);
    assert!(arc.iter().any(|path| {
        path.len() == 2
            && path[0].distance(Vec2::new(50.0, -11.0)) < 1e-3
            && path[1].distance(Vec2::new(50.0, -16.0)) < 1e-3
    }));
    assert!(arc.iter().any(|path| {
        path.len() == 3
            && path[0].distance(Vec2::new(51.8, -13.7)) < 1e-3
            && path[1].distance(Vec2::new(50.0, -17.0)) < 1e-3
            && path[2].distance(Vec2::new(48.2, -13.7)) < 1e-3
    }));
    assert!(!overlay.primitives().iter().any(|primitive| {
        matches!(
            primitive.style.role,
            StyleRole::HandleResize | StyleRole::HandleArcExtent
        ) && matches!(primitive.geometry, PrimitiveGeometry::Circle { .. })
    }));
}

#[test]
fn click_priority_text_regions_and_rectangle_order_follow_plan_controller() {
    let mut home = Home::default();
    home.compass.x = 50.0;
    home.compass.y = 50.0;
    home.compass.diameter = 100.0;
    home.rooms
        .push(room("room-a", Vec2::ZERO, Vec2::splat(100.0), false));
    home.rooms
        .push(room("room-b", Vec2::ZERO, Vec2::splat(100.0), true));
    home.walls.push(wall(
        "wall",
        Vec2::new(0.0, 50.0),
        Vec2::new(100.0, 50.0),
        10.0,
    ));
    let mut low = HomePieceOfFurniture::new("low", "Low", 30.0, 30.0, 30.0);
    low.x = 50.0;
    low.y = 50.0;
    let mut high = low.clone();
    high.id = "high".into();
    high.elevation = 80.0;
    home.furniture.extend([low, high]);
    home.polylines.push(polyline("polyline-a", 50.0));
    home.polylines.push(polyline("polyline-b", 50.0));
    home.dimension_lines
        .push(dimension("dimension", 100.0, 50.0));
    home.labels.push(label("label", Vec2::new(50.0, 50.0)));
    home.labels
        .push(label("outside-label", Vec2::new(-100.0, -100.0)));
    let interaction = PlanInteractionOptions {
        text_hit_regions: vec![text_bounds(
            source(PlanItemKind::Label, "outside-label"),
            Vec2::new(105.0, 105.0),
            Vec2::new(115.0, 115.0),
        )],
        ..PlanInteractionOptions::default()
    };
    let index = PlanHitTestIndex::from_home(&home, viewport(1.0), &options(&home), &interaction);
    let hits = index.hits_at(Vec2::new(50.0, 50.0));
    assert_eq!(hits[0], source(PlanItemKind::Label, "label"));
    assert_eq!(hits[1], source(PlanItemKind::DimensionLine, "dimension"));
    assert_eq!(hits[2], source(PlanItemKind::Polyline, "polyline-b"));
    assert_eq!(hits[3], source(PlanItemKind::Polyline, "polyline-a"));
    assert!(
        hits.iter()
            .position(|hit| hit.id.as_str() == "high")
            .unwrap()
            < hits
                .iter()
                .position(|hit| hit.id.as_str() == "low")
                .unwrap()
    );
    assert_eq!(
        index.first_at(Vec2::new(110.0, 110.0)),
        Some(source(PlanItemKind::Label, "outside-label"))
    );

    let rectangle = index.intersecting_rectangle(ModelRect::new(
        Vec2::new(-1.0, -1.0),
        Vec2::new(101.0, 101.0),
    ));
    let room_ids = rectangle
        .iter()
        .filter(|source| source.kind == PlanItemKind::Room)
        .map(|source| source.id.as_str())
        .collect::<Vec<_>>();
    let polyline_ids = rectangle
        .iter()
        .filter(|source| source.kind == PlanItemKind::Polyline)
        .map(|source| source.id.as_str())
        .collect::<Vec<_>>();
    assert_eq!(room_ids, ["room-a", "room-b"]);
    assert_eq!(polyline_ids, ["polyline-a", "polyline-b"]);

    let mut rooms_only = Home::default();
    rooms_only.compass.visible = false;
    rooms_only
        .rooms
        .push(room("ceiling", Vec2::ZERO, Vec2::splat(100.0), true));
    rooms_only
        .rooms
        .push(room("floor", Vec2::ZERO, Vec2::splat(100.0), false));
    let room_index = PlanHitTestIndex::from_home(
        &rooms_only,
        viewport(1.0),
        &options(&rooms_only),
        &PlanInteractionOptions::default(),
    );
    assert_eq!(
        room_index.first_at(Vec2::new(50.0, 50.0)),
        Some(source(PlanItemKind::Room, "ceiling"))
    );
}

#[test]
fn alignment_snap_angle_and_rectangle_feedback_use_java_pixel_metrics() {
    let mut home = Home::default();
    home.walls.push(wall(
        "wall",
        Vec2::new(50.0, 0.0),
        Vec2::new(50.0, 20.0),
        10.0,
    ));
    let mut feedback = PlanFeedback::java_snapped_point(
        &home,
        viewport(1.0),
        AlignmentObjectKind::Wall,
        None,
        Vec2::new(50.0, 100.0),
    );
    assert_eq!(feedback.alignment_guides.len(), 1);
    assert_eq!(feedback.alignment_guides[0].from_cm, Vec2::new(50.0, 125.0));
    assert_eq!(feedback.alignment_guides[0].to_cm, Vec2::new(50.0, -5.0));
    feedback.angle = Some(AngleFeedback {
        center_cm: Vec2::ZERO,
        first_cm: Vec2::X,
        second_cm: Vec2::Y,
    });
    feedback.selection_rectangle_cm = Some(ModelRect::new(Vec2::ZERO, Vec2::splat(20.0)));
    let overlay = PlanOverlayDisplayList::from_home(
        &home,
        viewport(1.0),
        &options(&home),
        &PlanInteractionOptions {
            feedback,
            ..PlanInteractionOptions::default()
        },
    );
    assert_eq!(
        overlay.primitives().last().unwrap().layer,
        PlanLayer::SelectionRectangle
    );
    let snap = overlay
        .primitives()
        .iter()
        .find(|primitive| primitive.style.role == StyleRole::SnapPointFeedback)
        .unwrap();
    assert_eq!(
        snap.geometry,
        PrimitiveGeometry::Circle {
            center_cm: Vec2::new(50.0, 100.0),
            radius_cm: 12.0
        }
    );
    assert_eq!(snap.style.fill, Some(Color::from_rgb(0x38_75D6)));
    assert_eq!(
        snap.style.stroke.as_ref().unwrap().color,
        Color::from_rgb(0x24_4C8B)
    );
    let guide = overlay
        .primitives()
        .iter()
        .find(|primitive| primitive.style.role == StyleRole::AlignmentFeedback)
        .unwrap();
    assert_eq!(
        guide.geometry,
        PrimitiveGeometry::Polyline {
            points_cm: vec![Vec2::new(50.0, 125.0), Vec2::new(50.0, -5.0)],
            closed: false,
        }
    );
    assert_eq!(
        guide.style.stroke.as_ref().unwrap().dash_pattern_cm,
        [20.0, 5.0, 5.0, 5.0]
    );
    assert_eq!(guide.style.stroke.as_ref().unwrap().dash_offset_cm, 4.0);
}

#[test]
fn wall_creation_alignment_includes_side_edges_and_prior_sequence_points() {
    let mut home = Home::default();
    home.walls.push(wall(
        "wall",
        Vec2::new(50.0, 0.0),
        Vec2::new(50.0, 20.0),
        10.0,
    ));
    let side = PlanFeedback::java_wall_creation_alignment(
        &home,
        viewport(1.0),
        &[],
        Vec2::new(55.0, 100.0),
    );
    assert_eq!(
        side.alignment_guides,
        [sh3d_render::AlignmentGuide {
            from_cm: Vec2::new(55.0, 125.0),
            to_cm: Vec2::new(55.0, -5.0),
        }]
    );

    let sequence = PlanFeedback::java_wall_creation_alignment(
        &Home::default(),
        viewport(1.0),
        &[Vec2::ZERO, Vec2::new(100.0, 0.0), Vec2::new(100.0, 100.0)],
        Vec2::new(0.0, 100.0),
    );
    assert_eq!(
        sequence.alignment_guides,
        [sh3d_render::AlignmentGuide {
            from_cm: Vec2::new(0.0, 125.0),
            to_cm: Vec2::new(0.0, -25.0),
        }]
    );
}

#[test]
fn grid_decision_scale_and_imperial_measurement_text_match_live_java_values() {
    assert_eq!(
        PlanMeasurementFormat::FeetAndInches.format_length_cm(112.7125),
        "3'8⅜\""
    );
    assert_eq!(
        PlanMeasurementFormat::FeetAndInches.format_area_cm2(62_245.0),
        "67 sq ft"
    );
    let mut home = Home::default();
    home.compass.visible = false;
    home.dimension_lines
        .push(dimension("dimension", 112.7125, 20.0));
    let display = PlanDisplayList::from_home(
        &home,
        PlanViewport::new(ModelRect::new(Vec2::ZERO, Vec2::new(120.0, 100.0)), 1.616),
        &PlanDisplayOptions {
            grid_visible: true,
            length_unit: LengthUnitSystem::Imperial,
            grid_decision_pixels_per_centimeter: Some(1.763),
            compass: CompassDisplay::from(&home.compass),
            ..PlanDisplayOptions::default()
        },
    );
    let dimension_text = display
        .primitives()
        .iter()
        .find_map(|primitive| match &primitive.geometry {
            PrimitiveGeometry::Text { value, .. }
                if primitive.style.role == StyleRole::DimensionText =>
            {
                Some(value)
            }
            _ => None,
        })
        .unwrap();
    assert_eq!(dimension_text, "3'8⅜\"");
    assert!(display.primitives().iter().any(|primitive| {
        primitive.style.role == StyleRole::GridMajor
            && matches!(
                primitive.geometry,
                PrimitiveGeometry::Line { from_cm, .. }
                    if (from_cm.x - 30.48).abs() < 0.001
            )
    }));
}

#[test]
fn source_formatters_cover_half_even_metric_and_fraction_rollover_edges() {
    assert_eq!(
        PlanMeasurementFormat::Centimeters.format_length_cm(1.25),
        "1.2"
    );
    assert_eq!(
        PlanMeasurementFormat::Centimeters.format_area_cm2(6_250.0),
        "0.62 m²"
    );
    assert_eq!(
        PlanMeasurementFormat::FeetAndInches.format_length_cm(30.32125),
        "1'"
    );
    assert_eq!(
        PlanMeasurementFormat::FeetAndInches.format_length_cm(0.15875),
        "0'0⅛\""
    );
    assert_eq!(
        PlanMeasurementFormat::FeetAndInches.format_length_cm(-0.15875),
        "-0'0⅛\""
    );
    assert_eq!(
        PlanMeasurementFormat::FeetAndInches.format_area_cm2(9_290_304.0),
        "10,000 sq ft"
    );
}

#[test]
fn fixed_text_layout_supplies_hit_regions_without_backend_feedback() {
    let mut home = Home::default();
    home.compass.visible = false;
    home.labels
        .push(label("derived-wide-label", Vec2::new(100.0, 100.0)));
    let base = PlanDisplayList::from_home(&home, viewport(0.5), &options(&home));
    let regions = PlanTextHitRegion::from_display_list(&base);
    assert_eq!(regions.len(), 1);
    assert_eq!(
        regions[0].source,
        source(PlanItemKind::Label, "derived-wide-label")
    );
    let top_center = (regions[0].points_cm[0] + regions[0].points_cm[1]) / 2.0;
    assert!(top_center.distance(Vec2::new(100.0, 100.0)) > 8.0);
    let index = PlanHitTestIndex::from_base_display_list(
        &home,
        &base,
        viewport(0.5),
        &PlanInteractionOptions::default(),
    );
    assert_eq!(
        index.first_at(top_center),
        Some(source(PlanItemKind::Label, "derived-wide-label"))
    );
}

#[test]
fn large_explicit_text_region_index_keeps_source_mapping_and_order() {
    let mut home = Home::default();
    home.compass.visible = false;
    let mut regions = Vec::new();
    for index in 0..512 {
        let id = format!("label-{index:03}");
        let x = index as f32 * 20.0;
        home.labels.push(label(&id, Vec2::new(x, 0.0)));
        regions.push(text_bounds(
            source(PlanItemKind::Label, &id),
            Vec2::new(x - 4.0, 96.0),
            Vec2::new(x + 4.0, 104.0),
        ));
    }
    let base = PlanDisplayList::from_home(&home, viewport(0.5), &options(&home));
    let interaction = PlanInteractionOptions {
        text_hit_regions: regions,
        ..PlanInteractionOptions::default()
    };

    let index = PlanHitTestIndex::from_base_display_list(&home, &base, viewport(0.5), &interaction);
    assert_eq!(
        index.hits_at(Vec2::new(257.0 * 20.0, 100.0)),
        vec![source(PlanItemKind::Label, "label-257")]
    );
}

#[test]
fn real_home_interaction_projection_is_read_only_and_repeatable() {
    let path = Path::new(r"C:\Users\naved\OneDrive\Documents\our-new-home-v2.sh3d");
    if !path.exists() {
        return;
    }
    let before = path.metadata().unwrap();
    let mut home = sh3d_io::read_home(File::open(path).unwrap()).unwrap().home;
    let display_options = options(&home);
    let base = PlanDisplayList::from_home(&home, viewport(0.5), &display_options);
    let selected = base
        .primitives()
        .iter()
        .find_map(|primitive| {
            primitive
                .source
                .as_ref()
                .filter(|source| source.kind == PlanItemKind::Furniture)
                .cloned()
        })
        .expect("real fixture should contain visible furniture");
    let piece = home
        .furniture
        .iter()
        .find(|piece| piece.id == selected.id)
        .unwrap()
        .clone();
    home.set_selected_items(vec![selected.id.clone()]);
    let interaction = PlanInteractionOptions::default();
    let first =
        PlanOverlayDisplayList::from_home(&home, viewport(0.5), &display_options, &interaction);
    let second =
        PlanOverlayDisplayList::from_home(&home, viewport(0.5), &display_options, &interaction);
    assert_eq!(first.canonical_hash64(), second.canonical_hash64());
    let hit_first =
        PlanHitTestIndex::from_home(&home, viewport(0.5), &display_options, &interaction);
    let hit_second =
        PlanHitTestIndex::from_home(&home, viewport(0.5), &display_options, &interaction);
    assert_eq!(hit_first.canonical_hash64(), hit_second.canonical_hash64());
    assert!(
        hit_first
            .hits_at(Vec2::new(piece.x, piece.y))
            .iter()
            .any(|source| source.id == piece.id)
    );
    let after = path.metadata().unwrap();
    assert_eq!(before.len(), after.len());
    assert_eq!(before.modified().unwrap(), after.modified().unwrap());
}
