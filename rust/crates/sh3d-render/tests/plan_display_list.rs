use glam::Vec2;
use sh3d_core::{
    DimensionLine, Home, HomePieceOfFurniture, Label, Polyline, PolylineArrowStyle,
    PolylineCapStyle, PolylineDashStyle, PolylineJoinStyle, Room, TextAlignment,
    TextStyle as ModelTextStyle, Wall,
};
use sh3d_render::{
    Color, CompassDisplay, GridSpec, ImageInterpolation, LengthUnitSystem, LineCap, LineJoin,
    ModelRect, PlanDisplayList, PlanDisplayOptions, PlanFontLineMetrics, PlanFontMetricsProvider,
    PlanFontRequest, PlanLayer, PlanViewport, PrimitiveGeometry, RasterRepeat, StyleRole,
};
use std::collections::BTreeMap;

fn viewport() -> PlanViewport {
    PlanViewport::new(ModelRect::new(Vec2::ZERO, Vec2::new(400.0, 300.0)), 0.5)
}

#[test]
fn plan_text_uses_preference_font_and_preserves_explicit_model_font() {
    let mut home = Home::default();
    home.compass.visible = false;
    for (id, font_name) in [("default-font", None), ("custom-font", Some("Mono"))] {
        home.labels.push(Label {
            id: id.into(),
            properties: BTreeMap::new(),
            text: id.to_owned(),
            x: 100.0,
            y: 100.0,
            angle: 0.0,
            elevation: 0.0,
            pitch: None,
            color: None,
            outline_color: None,
            level_id: None,
            style: font_name.map(|name| ModelTextStyle {
                font_name: Some(name.to_owned()),
                font_size: 18.0,
                bold: false,
                italic: false,
                alignment: TextAlignment::Center,
            }),
        });
    }
    let display = PlanDisplayList::from_home(
        &home,
        viewport(),
        &PlanDisplayOptions {
            grid_visible: false,
            default_font_name: Some("Arial".to_owned()),
            ..Default::default()
        },
    );
    let fonts = display
        .primitives()
        .iter()
        .filter_map(|primitive| {
            primitive
                .style
                .text
                .as_ref()
                .map(|text| text.font_name.as_deref())
        })
        .collect::<Vec<_>>();
    assert_eq!(fonts, vec![Some("Arial"), Some("Mono")]);
}

#[test]
fn plan_measurements_follow_all_preference_units() {
    use sh3d_render::PlanMeasurementFormat as Format;
    for (unit, expected) in [
        (Format::Millimeters, "1,234"),
        (Format::Centimeters, "123.4"),
        (Format::Meters, "1.234"),
        (Format::FeetAndInches, "4'0⅝\""),
        (Format::InchFractions, "48⅝\""),
        (Format::DecimalInches, "48.583"),
        (Format::DecimalFeet, "4.049"),
    ] {
        assert_eq!(unit.format_length_cm(123.4), expected);
    }
    assert_eq!(Format::Meters.format_length_cm(100.0), "1.00");
}

#[test]
fn new_level_shows_only_adjacent_structure_as_unselectable_underlay() {
    let mut home = Home::default();
    home.levels = [0.0, 262.0]
        .into_iter()
        .enumerate()
        .map(|(index, elevation)| sh3d_core::Level {
            id: format!("level-{index}").into(),
            properties: BTreeMap::new(),
            name: format!("Level {index}"),
            elevation,
            floor_thickness: 12.0,
            height: 250.0,
            elevation_index: 0,
            background_image: None,
            visible: true,
            viewable: true,
        })
        .collect();
    home.selected_level_id = Some(home.levels[1].id.clone());
    let mut lower_wall = wall("lower-wall", Vec2::ZERO, Vec2::new(100.0, 0.0), 10.0);
    lower_wall.level_id = Some(home.levels[0].id.clone());
    home.walls.push(lower_wall);
    let mut piece = HomePieceOfFurniture::new("chair", "Chair", 40.0, 40.0, 90.0);
    piece.level_id = Some(home.levels[0].id.clone());
    home.furniture.push(piece);
    let options = PlanDisplayOptions {
        other_levels_opacity: Some(0.1),
        ..options_without_background()
    };
    let display = PlanDisplayList::from_home(&home, viewport(), &options);
    assert!(
        display
            .primitives()
            .iter()
            .any(|primitive| primitive.style.role == StyleRole::Wall && primitive.source.is_none()),
        "Java leaves an adjacent-floor wall underlay after Add Level"
    );
    assert!(
        display
            .primitives()
            .iter()
            .all(|primitive| primitive.source.is_none())
    );
    let with_compass = PlanDisplayList::from_home(
        &home,
        viewport(),
        &PlanDisplayOptions {
            compass: CompassDisplay::default(),
            ..options.clone()
        },
    );
    assert!(
        with_compass
            .primitives()
            .windows(2)
            .all(|pair| pair[0].layer <= pair[1].layer)
    );
    home.furniture[0].height = 262.0;
    home.furniture[0].staircase_cut_out_shape = Some("M0,0 v1 h1 v-1 z".into());
    let stairs = PlanDisplayList::from_home(&home, viewport(), &options);
    assert!(
        stairs.primitives().iter().any(|primitive| primitive
            .source
            .as_ref()
            .is_some_and(|source| source.id == "chair")),
        "stairs that end exactly at the new floor are visible in Java"
    );
    home.levels[0].viewable = false;
    assert!(
        PlanDisplayList::from_home(&home, viewport(), &options)
            .primitives()
            .is_empty()
    );
}

fn options_without_background() -> PlanDisplayOptions {
    PlanDisplayOptions {
        grid_visible: false,
        compass: CompassDisplay {
            visible: false,
            ..CompassDisplay::default()
        },
        ..PlanDisplayOptions::default()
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

fn room(id: &str) -> Room {
    Room {
        id: id.into(),
        properties: BTreeMap::new(),
        points: vec![
            Vec2::new(0.0, 0.0),
            Vec2::new(100.0, 0.0),
            Vec2::new(100.0, 50.0),
            Vec2::new(0.0, 50.0),
        ],
        name: None,
        name_x_offset: 0.0,
        name_y_offset: -40.0,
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
        ceiling_visible: true,
        ceiling_color: None,
        ceiling_texture: None,
        ceiling_shininess: 0.0,
        ceiling_flat: false,
        level_id: None,
    }
}

#[test]
fn room_creation_feedback_uses_live_room_fill_outline_and_area_style() {
    let mut preview_room = room("room-creation-preview");
    preview_room.area_visible = true;
    let selection_color = Color::from_rgb(0x38_75D6);

    let display = PlanDisplayList::from_room_creation_feedback(
        &preview_room,
        viewport(),
        &options_without_background(),
        selection_color,
    );
    let room_shape = &display.primitives()[0];
    assert_eq!(room_shape.layer, PlanLayer::Rooms);
    assert_eq!(room_shape.style.fill, Some(Color(0xC080_8080)));
    assert_eq!(room_shape.style.stroke, None);

    let area = &display.primitives()[1];
    assert_eq!(area.layer, PlanLayer::RoomText);
    let PrimitiveGeometry::Text { value, .. } = &area.geometry else {
        panic!("room area should be text");
    };
    assert_eq!(value, "0.5 m²");
    assert_eq!(area.style.text.as_ref().unwrap().size_cm, 24.0);

    let outline = &display.primitives()[2];
    assert_eq!(outline.layer, PlanLayer::RoomSelection);
    assert_eq!(outline.style.fill, None);
    assert_eq!(
        outline.style.stroke.as_ref().unwrap().color,
        selection_color
    );
    assert_eq!(outline.style.stroke.as_ref().unwrap().width_cm, 3.0);
    assert_eq!(outline.geometry, room_shape.geometry);
}

fn polyline(id: &str) -> Polyline {
    Polyline {
        id: id.into(),
        properties: BTreeMap::new(),
        points: vec![
            Vec2::new(10.0, 10.0),
            Vec2::new(20.0, 15.0),
            Vec2::new(30.0, 10.0),
        ],
        thickness: 2.5,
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

fn dimension_line(id: &str) -> DimensionLine {
    DimensionLine {
        id: id.into(),
        properties: BTreeMap::new(),
        x_start: 0.0,
        y_start: 0.0,
        elevation_start: 0.0,
        x_end: 100.0,
        y_end: 0.0,
        elevation_end: 0.0,
        offset: 20.0,
        end_mark_size: 10.0,
        pitch: 0.0,
        length_style: None,
        color: None,
        visible_in_3d: false,
        level_id: None,
    }
}

#[test]
fn dimension_line_only_projection_matches_full_home_projection() {
    let lines = vec![dimension_line("feedback")];
    let mut home = Home::default();
    home.compass.visible = false;
    home.dimension_lines = lines.clone();
    let options = options_without_background();

    assert_eq!(
        PlanDisplayList::from_dimension_lines(&lines, viewport(), &options),
        PlanDisplayList::from_home(&home, viewport(), &options)
    );
}

fn label(id: &str) -> Label {
    Label {
        id: id.into(),
        properties: BTreeMap::new(),
        text: "Label".to_owned(),
        x: 25.0,
        y: 25.0,
        style: None,
        color: None,
        outline_color: None,
        angle: 0.0,
        pitch: None,
        elevation: 0.0,
        level_id: None,
    }
}

fn assert_vec2_close(actual: Vec2, expected: Vec2) {
    assert!(
        actual.distance(expected) < 0.0001,
        "{actual:?} != {expected:?}"
    );
}

#[test]
fn display_list_uses_java_base_layer_order() {
    let mut home = Home::default();
    let mut named_room = room("room");
    named_room.name = Some("Living room".to_owned());
    home.rooms.push(named_room);
    home.walls.push(wall(
        "wall",
        Vec2::new(0.0, 0.0),
        Vec2::new(100.0, 0.0),
        10.0,
    ));
    let mut piece = HomePieceOfFurniture::new("chair", "Chair", 40.0, 40.0, 90.0);
    piece.x = 50.0;
    piece.y = 50.0;
    home.furniture.push(piece);
    home.polylines.push(polyline("line"));
    home.dimension_lines.push(dimension_line("dimension"));
    home.labels.push(label("label"));

    let display = PlanDisplayList::from_home(
        &home,
        viewport(),
        &PlanDisplayOptions {
            show_furniture_names: true,
            ..PlanDisplayOptions::default()
        },
    );
    assert!(display.is_layer_ordered());
    let layers = display
        .primitives()
        .iter()
        .map(|primitive| primitive.layer)
        .collect::<Vec<_>>();
    for expected in [
        PlanLayer::Grid,
        PlanLayer::Compass,
        PlanLayer::Rooms,
        PlanLayer::Walls,
        PlanLayer::Furniture,
        PlanLayer::Polylines,
        PlanLayer::DimensionLines,
        PlanLayer::RoomText,
        PlanLayer::FurnitureText,
        PlanLayer::Labels,
    ] {
        assert!(layers.contains(&expected), "missing layer {expected:?}");
    }
}

#[test]
fn straight_wall_polygon_preserves_java_corner_order_and_thickness() {
    let mut home = Home::default();
    home.walls.push(wall(
        "wall",
        Vec2::new(0.0, 0.0),
        Vec2::new(100.0, 0.0),
        20.0,
    ));
    let display = PlanDisplayList::from_home(&home, viewport(), &options_without_background());
    let PrimitiveGeometry::Polygon { points_cm } = &display.primitives()[0].geometry else {
        panic!("wall should be a polygon")
    };
    let expected = [
        Vec2::new(0.0, -10.0),
        Vec2::new(100.0, -10.0),
        Vec2::new(100.0, 10.0),
        Vec2::new(0.0, 10.0),
    ];
    for (actual, expected) in points_cm.iter().zip(expected) {
        assert_vec2_close(*actual, expected);
    }
    assert!((points_cm[0].distance(points_cm[3]) - 20.0).abs() < 0.0001);
}

#[test]
fn walls_are_filled_with_a_screen_anchored_pattern_tile() {
    let mut home = Home::default();
    home.walls
        .push(wall("wall", Vec2::ZERO, Vec2::new(100.0, 0.0), 20.0));
    let display = PlanDisplayList::from_home(&home, viewport(), &options_without_background());
    let primitive = &display.primitives()[0];
    assert_eq!(primitive.style.role, StyleRole::Wall);
    assert_eq!(primitive.style.fill, Some(Color::WALL));
    assert!(
        primitive.style.stroke.is_none(),
        "outline comes from the wall area union"
    );
    let fill = primitive
        .style
        .raster_fill
        .as_ref()
        .expect("Java paints walls with a TexturePaint");
    assert_eq!(fill.image.content_key, "sh3d:wall-pattern/hatchUp");
    assert_eq!(fill.repeat, RasterRepeat::Repeat);
    assert_eq!(fill.interpolation, ImageInterpolation::Nearest);
    assert_eq!(fill.tint, Some(Color::BLACK));
    assert_eq!(fill.origin_cm, Vec2::ZERO);
    // 10 pixels at 0.5 px/cm is a 20 cm tile.
    assert_vec2_close(fill.x_axis_cm, Vec2::new(20.0, 0.0));
    assert_vec2_close(fill.y_axis_cm, Vec2::new(0.0, 20.0));
    assert_eq!(
        fill.tinted_rgba8()
            .chunks_exact(4)
            .filter(|pixel| pixel[3] == 255)
            .count(),
        10
    );
    assert!(
        fill.tinted_rgba8()
            .chunks_exact(4)
            .all(|pixel| pixel[..3] == [0, 0, 0])
    );

    home.walls[0].pattern = Some("crossHatch".to_owned());
    let display = PlanDisplayList::from_home(&home, viewport(), &options_without_background());
    let fill = display.primitives()[0].style.raster_fill.as_ref().unwrap();
    assert_eq!(fill.image.content_key, "sh3d:wall-pattern/crossHatch");

    home.walls[0].pattern = Some("not-a-catalog-pattern".to_owned());
    let options = PlanDisplayOptions {
        wall_pattern: "hatchDown".to_owned(),
        ..options_without_background()
    };
    let display = PlanDisplayList::from_home(&home, viewport(), &options);
    let fill = display.primitives()[0].style.raster_fill.as_ref().unwrap();
    assert_eq!(
        fill.image.content_key, "sh3d:wall-pattern/hatchDown",
        "preferences pattern is the fallback"
    );
}

#[test]
fn joined_walls_share_one_outline_without_a_seam() {
    let mut home = Home::default();
    let mut first = wall("first", Vec2::ZERO, Vec2::new(100.0, 0.0), 10.0);
    let mut second = wall(
        "second",
        Vec2::new(100.0, 0.0),
        Vec2::new(100.0, 100.0),
        10.0,
    );
    first.wall_at_end_id = Some(second.id.clone());
    second.wall_at_start_id = Some(first.id.clone());
    home.walls.push(first);
    home.walls.push(second);
    let display = PlanDisplayList::from_home(&home, viewport(), &options_without_background());
    let walls = display
        .primitives()
        .iter()
        .filter(|primitive| primitive.layer == PlanLayer::Walls)
        .collect::<Vec<_>>();
    let polygons = walls
        .iter()
        .filter(|primitive| matches!(primitive.geometry, PrimitiveGeometry::Polygon { .. }))
        .collect::<Vec<_>>();
    assert_eq!(polygons.len(), 2);
    assert!(polygons.iter().all(|primitive| primitive.source.is_some()));
    let outlines = walls
        .iter()
        .filter(|primitive| {
            matches!(
                primitive.geometry,
                PrimitiveGeometry::Polyline { closed: true, .. }
            )
        })
        .collect::<Vec<_>>();
    assert_eq!(
        outlines.len(),
        1,
        "one Area outline for walls sharing a pattern"
    );
    assert!(outlines[0].source.is_none());
    let stroke = outlines[0].style.stroke.as_ref().unwrap();
    assert_eq!(stroke.color, Color::BLACK);
    let PrimitiveGeometry::Polyline { points_cm, .. } = &outlines[0].geometry else {
        unreachable!()
    };
    // The L-shaped union is a hexagon: the interior join edge is gone.
    assert_eq!(points_cm.len(), 6, "{points_cm:?}");
    assert!(
        polygons
            .iter()
            .all(|primitive| primitive.style.stroke.is_none())
    );
    assert!(display.is_layer_ordered());

    home.walls[1].pattern = Some("crossHatch".to_owned());
    let display = PlanDisplayList::from_home(&home, viewport(), &options_without_background());
    let outlines = display
        .primitives()
        .iter()
        .filter(|primitive| {
            primitive.layer == PlanLayer::Walls
                && matches!(primitive.geometry, PrimitiveGeometry::Polyline { .. })
        })
        .count();
    assert_eq!(
        outlines, 2,
        "different patterns keep their own Area, like Java's per-pattern map"
    );
}

#[test]
fn closed_wall_loop_outlines_both_the_outer_and_inner_contour() {
    let mut home = Home::default();
    let corners = [
        Vec2::ZERO,
        Vec2::new(200.0, 0.0),
        Vec2::new(200.0, 200.0),
        Vec2::new(0.0, 200.0),
    ];
    for index in 0..4 {
        home.walls.push(wall(
            &format!("wall-{index}"),
            corners[index],
            corners[(index + 1) % 4],
            10.0,
        ));
    }
    for index in 0..4 {
        home.walls[index].wall_at_end_id = Some(format!("wall-{}", (index + 1) % 4).into());
        home.walls[index].wall_at_start_id = Some(format!("wall-{}", (index + 3) % 4).into());
    }
    let display = PlanDisplayList::from_home(&home, viewport(), &options_without_background());
    let outlines = display
        .primitives()
        .iter()
        .filter(|primitive| {
            primitive.layer == PlanLayer::Walls
                && matches!(primitive.geometry, PrimitiveGeometry::Polyline { .. })
        })
        .count();
    assert_eq!(
        outlines, 2,
        "a room ring has an outer and an inner boundary"
    );
}

#[test]
fn pending_walls_preview_paints_only_joined_patterned_walls() {
    let mut first = wall("first", Vec2::ZERO, Vec2::new(100.0, 0.0), 10.0);
    let mut second = wall(
        "second",
        Vec2::new(100.0, 0.0),
        Vec2::new(100.0, 100.0),
        10.0,
    );
    first.wall_at_end_id = Some(second.id.clone());
    second.wall_at_start_id = Some(first.id.clone());
    let display =
        PlanDisplayList::from_walls(&[first, second], viewport(), &PlanDisplayOptions::default());
    assert!(display.background_image().is_none());
    assert!(
        display
            .primitives()
            .iter()
            .all(|primitive| primitive.layer == PlanLayer::Walls)
    );
    assert_eq!(
        display
            .primitives()
            .iter()
            .filter(|primitive| primitive.style.raster_fill.is_some())
            .count(),
        2
    );
    assert_eq!(
        display
            .primitives()
            .iter()
            .filter(|primitive| matches!(primitive.geometry, PrimitiveGeometry::Polyline { .. }))
            .count(),
        1
    );
}

#[test]
fn furniture_footprint_uses_rotated_core_geometry() {
    let mut home = Home::default();
    let mut piece = HomePieceOfFurniture::new("sofa", "Sofa", 200.0, 100.0, 90.0);
    piece.x = 50.0;
    piece.y = 25.0;
    piece.angle = std::f32::consts::FRAC_PI_2;
    let expected = piece.points();
    home.furniture.push(piece);
    let display = PlanDisplayList::from_home(&home, viewport(), &options_without_background());
    let PrimitiveGeometry::Polygon { points_cm } = &display.primitives()[0].geometry else {
        panic!("furniture should be a polygon")
    };
    assert_eq!(points_cm.as_slice(), expected.as_slice());
}

#[test]
fn rooms_and_polylines_keep_source_point_order_and_shape_kind() {
    let mut home = Home::default();
    let expected_room = room("room");
    let expected_polyline = polyline("line");
    home.rooms.push(expected_room.clone());
    home.polylines.push(expected_polyline.clone());
    let display = PlanDisplayList::from_home(&home, viewport(), &options_without_background());
    assert_eq!(display.primitives().len(), 2);
    assert_eq!(
        display.primitives()[0].geometry,
        PrimitiveGeometry::Polygon {
            points_cm: expected_room.points
        }
    );
    assert_eq!(
        display.primitives()[1].geometry,
        PrimitiveGeometry::Polyline {
            points_cm: expected_polyline.points,
            closed: false
        }
    );
}

#[test]
fn construction_serialization_and_hash_are_repeatable() {
    let mut home = Home::default();
    home.rooms.push(room("room"));
    home.walls.push(wall(
        "wall",
        Vec2::new(10.0, 20.0),
        Vec2::new(120.0, 80.0),
        12.0,
    ));
    home.polylines.push(polyline("polyline"));
    let options = PlanDisplayOptions::default();
    let first = PlanDisplayList::from_home(&home, viewport(), &options);
    let second = PlanDisplayList::from_home(&home, viewport(), &options);
    assert_eq!(first, second);
    assert_eq!(first.canonical_bytes(), second.canonical_bytes());
    assert_eq!(first.canonical_hash64(), second.canonical_hash64());
    assert_ne!(first.canonical_hash64(), 0);
}

#[test]
fn furniture_is_stably_sorted_by_ground_elevation() {
    let mut home = Home::default();
    for (id, elevation) in [("high", 20.0), ("low-a", 0.0), ("low-b", 0.0)] {
        let mut piece = HomePieceOfFurniture::new(id, id, 10.0, 10.0, 10.0);
        piece.elevation = elevation;
        home.furniture.push(piece);
    }
    let display = PlanDisplayList::from_home(&home, viewport(), &options_without_background());
    let ids = display
        .primitives()
        .iter()
        .map(|primitive| primitive.source.as_ref().unwrap().id.as_str())
        .collect::<Vec<_>>();
    assert_eq!(ids, ["low-a", "low-b", "high"]);
}

#[test]
fn large_furniture_sort_preserves_elevation_and_source_order() {
    let mut home = Home::default();
    let mut expected = Vec::new();
    for index in 0..512 {
        let elevation = ((index * 37) % 23) as f32 - 11.0;
        let id = format!("piece-{index:03}");
        let mut piece = HomePieceOfFurniture::new(id.as_str(), id.as_str(), 10.0, 10.0, 10.0);
        piece.elevation = elevation;
        home.furniture.push(piece);
        expected.push((elevation, index, id));
    }
    expected.sort_by(
        |(left_elevation, left_index, _), (right_elevation, right_index, _)| {
            left_elevation
                .total_cmp(right_elevation)
                .then(left_index.cmp(right_index))
        },
    );

    let display = PlanDisplayList::from_home(&home, viewport(), &options_without_background());
    let ids = display
        .primitives()
        .iter()
        .map(|primitive| primitive.source.as_ref().unwrap().id.as_str())
        .collect::<Vec<_>>();
    assert_eq!(
        ids,
        expected
            .iter()
            .map(|(_, _, id)| id.as_str())
            .collect::<Vec<_>>()
    );
}

#[test]
fn metric_grid_uses_java_scale_thresholds_and_minor_then_major_passes() {
    let spec = GridSpec::for_scale(0.5, LengthUnitSystem::Metric);
    assert_eq!(spec.minor_step_cm, 20.0);
    assert_eq!(spec.major_step_cm, 100.0);

    let home = Home::default();
    let display = PlanDisplayList::from_home(
        &home,
        PlanViewport::new(ModelRect::new(Vec2::ZERO, Vec2::new(101.0, 101.0)), 0.5),
        &PlanDisplayOptions {
            compass: CompassDisplay {
                visible: false,
                ..CompassDisplay::default()
            },
            ..PlanDisplayOptions::default()
        },
    );
    let roles = display
        .primitives()
        .iter()
        .map(|primitive| primitive.style.role)
        .collect::<Vec<_>>();
    let first_major = roles
        .iter()
        .position(|role| *role == StyleRole::GridMajor)
        .unwrap();
    assert!(
        roles[..first_major]
            .iter()
            .all(|role| *role == StyleRole::GridMinor)
    );
    assert!(
        roles[first_major..]
            .iter()
            .all(|role| *role == StyleRole::GridMajor)
    );
}

#[test]
fn grid_lines_cover_a_viewport_panned_far_from_the_plan_origin() {
    let bounds = ModelRect::new(
        Vec2::new(1_000_003.0, 2_000_007.0),
        Vec2::new(1_001_603.0, 2_000_907.0),
    );
    let display = PlanDisplayList::from_grid(
        PlanViewport::new(bounds, 0.5),
        &PlanDisplayOptions::default(),
    );
    let spec = GridSpec::for_scale(0.5, LengthUnitSystem::Metric);
    let mut vertical = Vec::new();
    let mut horizontal = Vec::new();
    for primitive in display.primitives() {
        let PrimitiveGeometry::Line { from_cm, to_cm } = &primitive.geometry else {
            panic!("grid primitive should be a line");
        };
        if from_cm.x == to_cm.x {
            assert_eq!(from_cm.y, bounds.min.y);
            assert_eq!(to_cm.y, bounds.max.y);
            vertical.push(from_cm.x);
        } else {
            assert_eq!(from_cm.x, bounds.min.x);
            assert_eq!(to_cm.x, bounds.max.x);
            horizontal.push(from_cm.y);
        }
    }
    assert!(
        vertical
            .iter()
            .any(|x| *x < bounds.min.x + spec.minor_step_cm)
    );
    assert!(
        vertical
            .iter()
            .any(|x| *x >= bounds.max.x - spec.minor_step_cm)
    );
    assert!(
        horizontal
            .iter()
            .any(|y| *y < bounds.min.y + spec.minor_step_cm)
    );
    assert!(
        horizontal
            .iter()
            .any(|y| *y >= bounds.max.y - spec.minor_step_cm)
    );
}

#[test]
fn visible_grid_line_count_stays_bounded_at_java_zoom_extremes() {
    for decision_scale in [0.01, 10.0] {
        let layout_scale = decision_scale * 11.0 / 12.0;
        let visible_size_cm = Vec2::new(1_920.0, 1_080.0) / layout_scale;
        let min = Vec2::new(1_000_000.0, 2_000_000.0);
        let display = PlanDisplayList::from_grid(
            PlanViewport::new(ModelRect::new(min, min + visible_size_cm), layout_scale),
            &PlanDisplayOptions {
                grid_decision_pixels_per_centimeter: Some(decision_scale),
                ..PlanDisplayOptions::default()
            },
        );
        let line_count = display.primitives().len();
        assert!(
            (100..500).contains(&line_count),
            "scale {decision_scale} emitted {line_count} lines"
        );
    }
}

#[test]
fn imperial_grid_matches_java_canonical_spacing_color_and_strokes() {
    let decision_scale = 3.0;
    let layout_scale = decision_scale * 11.0 / 12.0;
    let spec = GridSpec::for_scale(decision_scale, LengthUnitSystem::Imperial);
    assert_eq!(spec.minor_step_cm, 5.08);
    assert_eq!(spec.major_step_cm, 30.48);
    assert!((spec.minor_step_cm * layout_scale - 14.0).abs() < 0.05);
    assert!((spec.major_step_cm * layout_scale - 84.0).abs() < 0.2);

    let display = PlanDisplayList::from_grid(
        PlanViewport::new(
            ModelRect::new(Vec2::ZERO, Vec2::new(100.0, 100.0)),
            layout_scale,
        ),
        &PlanDisplayOptions {
            length_unit: LengthUnitSystem::Imperial,
            grid_decision_pixels_per_centimeter: Some(decision_scale),
            ..PlanDisplayOptions::default()
        },
    );
    let minor = display
        .primitives()
        .iter()
        .find(|primitive| primitive.style.role == StyleRole::GridMinor)
        .unwrap()
        .style
        .stroke
        .as_ref()
        .unwrap();
    let major = display
        .primitives()
        .iter()
        .find(|primitive| primitive.style.role == StyleRole::GridMajor)
        .unwrap()
        .style
        .stroke
        .as_ref()
        .unwrap();
    assert_eq!(minor.color, Color::GRID);
    assert_eq!(major.color, Color::GRID);
    assert_eq!(minor.cap, LineCap::Butt);
    assert_eq!(major.cap, LineCap::Butt);
    assert_eq!(major.join, LineJoin::Bevel);
    assert!((minor.width_cm * layout_scale - 0.5 * 11.0 / 12.0).abs() < 0.0001);
    assert!((major.width_cm * layout_scale - 1.5 * 11.0 / 12.0).abs() < 0.0001);
}

#[test]
fn grid_visibility_and_java_converged_spacing_hide_the_expected_passes() {
    let viewport = PlanViewport::new(
        ModelRect::new(Vec2::ZERO, Vec2::new(100.0, 100.0)),
        0.000001,
    );
    let hidden = PlanDisplayList::from_grid(
        viewport,
        &PlanDisplayOptions {
            grid_visible: false,
            ..PlanDisplayOptions::default()
        },
    );
    assert!(hidden.primitives().is_empty());

    let converged = PlanDisplayList::from_grid(viewport, &PlanDisplayOptions::default());
    assert!(!converged.primitives().is_empty());
    assert!(
        converged
            .primitives()
            .iter()
            .all(|primitive| primitive.style.role == StyleRole::GridMinor)
    );
}

#[test]
#[ignore = "manual visible-grid hot-path measurement"]
fn visible_grid_generation_benchmark() {
    let decision_scale = 0.01;
    let layout_scale = decision_scale * 11.0 / 12.0;
    let min = Vec2::new(1_000_000.0, 2_000_000.0);
    let viewport = PlanViewport::new(
        ModelRect::new(min, min + Vec2::new(1_920.0, 1_080.0) / layout_scale),
        layout_scale,
    );
    let options = PlanDisplayOptions {
        grid_decision_pixels_per_centimeter: Some(decision_scale),
        ..PlanDisplayOptions::default()
    };
    let start = std::time::Instant::now();
    for _ in 0..2_000 {
        std::hint::black_box(PlanDisplayList::from_grid(viewport, &options));
    }
    eprintln!("visible grid build: {:?}", start.elapsed() / 2_000);
}

#[test]
fn reciprocal_wall_ids_create_java_miter_intersections() {
    let mut home = Home::default();
    let mut horizontal = wall(
        "horizontal",
        Vec2::new(0.0, 0.0),
        Vec2::new(100.0, 0.0),
        20.0,
    );
    let mut vertical = wall(
        "vertical",
        Vec2::new(100.0, 0.0),
        Vec2::new(100.0, 100.0),
        20.0,
    );
    horizontal.wall_at_end_id = Some(vertical.id.clone());
    vertical.wall_at_start_id = Some(horizontal.id.clone());
    home.walls.extend([horizontal, vertical]);

    let display = PlanDisplayList::from_home(&home, viewport(), &options_without_background());
    let PrimitiveGeometry::Polygon { points_cm } = &display.primitives()[0].geometry else {
        panic!("wall should be a polygon")
    };
    assert_vec2_close(points_cm[1], Vec2::new(110.0, -10.0));
    assert_vec2_close(points_cm[2], Vec2::new(90.0, 10.0));
}

#[test]
fn arc_wall_keeps_endpoint_cross_sections_and_java_point_order() {
    let mut home = Home::default();
    let mut arc = wall("arc", Vec2::new(0.0, 0.0), Vec2::new(100.0, 100.0), 20.0);
    arc.arc_extent = Some(std::f32::consts::FRAC_PI_2);
    home.walls.push(arc);

    let display = PlanDisplayList::from_home(&home, viewport(), &options_without_background());
    let PrimitiveGeometry::Polygon { points_cm } = &display.primitives()[0].geometry else {
        panic!("arc wall should be a polygon")
    };
    assert!(points_cm.len() > 4);
    let left_end = points_cm.len() / 2 - 1;
    let right_end = points_cm.len() / 2;
    assert!((points_cm[0].distance(points_cm[points_cm.len() - 1]) - 20.0).abs() < 0.001);
    assert!((points_cm[left_end].distance(points_cm[right_end]) - 20.0).abs() < 0.001);
    assert_vec2_close(
        (points_cm[0] + points_cm[points_cm.len() - 1]) / 2.0,
        Vec2::ZERO,
    );
    assert_vec2_close(
        (points_cm[left_end] + points_cm[right_end]) / 2.0,
        Vec2::new(100.0, 100.0),
    );
}

#[test]
fn room_text_uses_bounds_center_offsets_angles_and_model_styles() {
    let mut home = Home::default();
    let mut styled_room = room("styled-room");
    styled_room.points = vec![Vec2::ZERO, Vec2::new(100.0, 0.0), Vec2::new(0.0, 20.0)];
    styled_room.name = Some("  Studio  ".to_owned());
    styled_room.name_x_offset = 5.0;
    styled_room.name_y_offset = -3.0;
    styled_room.name_angle = 0.25;
    styled_room.name_style = Some(ModelTextStyle {
        font_name: Some("Serif".to_owned()),
        font_size: 17.0,
        bold: true,
        italic: true,
        alignment: TextAlignment::Left,
    });
    styled_room.area_visible = true;
    styled_room.area_x_offset = -4.0;
    styled_room.area_y_offset = 8.0;
    styled_room.area_angle = -0.5;
    home.rooms.push(styled_room);

    let display = PlanDisplayList::from_home(&home, viewport(), &options_without_background());
    let texts = display
        .primitives()
        .iter()
        .filter(|primitive| primitive.layer == PlanLayer::RoomText)
        .collect::<Vec<_>>();
    assert_eq!(texts.len(), 2);
    let PrimitiveGeometry::Text {
        position_cm,
        angle_radians,
        value,
    } = &texts[0].geometry
    else {
        panic!("room name should be text")
    };
    assert_vec2_close(*position_cm, Vec2::new(55.0, 7.0));
    assert_eq!(*angle_radians, 0.25);
    assert_eq!(value, "Studio");
    let style = texts[0].style.text.as_ref().unwrap();
    assert_eq!(style.font_name.as_deref(), Some("Serif"));
    assert_eq!(style.size_cm, 17.0);
    assert!(style.bold && style.italic);
    assert_eq!(style.align, sh3d_render::TextAlign::Left);

    let PrimitiveGeometry::Text {
        position_cm,
        angle_radians,
        ..
    } = &texts[1].geometry
    else {
        panic!("room area should be text")
    };
    assert_vec2_close(*position_cm, Vec2::new(46.0, 18.0));
    assert_eq!(*angle_radians, -0.5);
}

#[test]
fn polyline_carries_java_stroke_dash_color_and_arrow_geometry() {
    let mut home = Home::default();
    let mut line = polyline("styled-line");
    line.thickness = 4.0;
    line.cap_style = PolylineCapStyle::Square;
    line.join_style = PolylineJoinStyle::Bevel;
    line.dash_style = PolylineDashStyle::DashDot;
    line.dash_offset = 0.25;
    line.color = 0x0012_3456;
    line.start_arrow_style = PolylineArrowStyle::Delta;
    line.end_arrow_style = PolylineArrowStyle::Disc;
    home.polylines.push(line);

    let display = PlanDisplayList::from_home(&home, viewport(), &options_without_background());
    assert_eq!(display.primitives().len(), 3);
    let stroke = display.primitives()[0].style.stroke.as_ref().unwrap();
    assert_eq!(stroke.color, Color::from_rgb(0x0012_3456));
    assert_eq!(stroke.cap, LineCap::Square);
    assert_eq!(stroke.join, LineJoin::Bevel);
    assert_eq!(stroke.dash_pattern_cm, [32.0, 8.0, 8.0, 8.0]);
    assert_eq!(stroke.dash_offset_cm, 14.0);
    assert_eq!(display.primitives()[1].style.role, StyleRole::PolylineArrow);
    assert!(matches!(
        display.primitives()[1].geometry,
        PrimitiveGeometry::Polygon { .. }
    ));
    assert!(matches!(
        display.primitives()[2].geometry,
        PrimitiveGeometry::Circle { .. }
    ));
}

#[test]
fn curved_polyline_samples_java_cubic_controls_deterministically() {
    let mut home = Home::default();
    let mut line = polyline("curve");
    line.join_style = PolylineJoinStyle::Curved;
    let expected_start = line.points[0];
    let expected_end = *line.points.last().unwrap();
    home.polylines.push(line);

    let display = PlanDisplayList::from_home(&home, viewport(), &options_without_background());
    let PrimitiveGeometry::Polyline { points_cm, .. } = &display.primitives()[0].geometry else {
        panic!("curve should be a sampled polyline")
    };
    assert_eq!(points_cm.len(), 33);
    assert_eq!(points_cm[0], expected_start);
    assert_eq!(*points_cm.last().unwrap(), expected_end);
    assert_eq!(
        display.primitives()[0].style.stroke.as_ref().unwrap().join,
        LineJoin::Round
    );
}

#[test]
fn horizontal_dimension_uses_end_mark_size_color_elevations_and_text_style() {
    let mut home = Home::default();
    let mut line = dimension_line("dimension");
    line.end_mark_size = 20.0;
    line.color = Some(0x0000_80FF);
    line.length_style = Some(ModelTextStyle {
        font_name: Some("Mono".to_owned()),
        font_size: 13.0,
        bold: true,
        italic: false,
        alignment: TextAlignment::Right,
    });
    home.dimension_lines.push(line);

    let display = PlanDisplayList::from_home(&home, viewport(), &options_without_background());
    assert_eq!(display.primitives().len(), 8);
    assert_eq!(
        display
            .primitives()
            .iter()
            .filter(|primitive| matches!(primitive.geometry, PrimitiveGeometry::Line { .. }))
            .count(),
        7
    );
    let color = Color::from_rgb(0x0000_80FF);
    assert_eq!(
        display.primitives()[0].style.stroke.as_ref().unwrap().color,
        color
    );
    let PrimitiveGeometry::Line { from_cm, to_cm } = display.primitives()[3].geometry else {
        panic!("first end mark should be a line")
    };
    assert_vec2_close(from_cm, Vec2::new(-10.0, 30.0));
    assert_vec2_close(to_cm, Vec2::new(10.0, 10.0));
    let text = display.primitives()[7].style.text.as_ref().unwrap();
    assert_eq!(text.color, color);
    assert_eq!(text.size_cm, 13.0);
    assert_eq!(text.font_name.as_deref(), Some("Mono"));
    assert!(text.bold);
    assert_eq!(text.align, sh3d_render::TextAlign::Left);
}

#[test]
fn dimension_text_uses_java_left_baseline_centering_and_offset_side() {
    let mut home = Home::default();
    home.dimension_lines.push(dimension_line("positive"));
    let mut negative = dimension_line("negative");
    negative.y_start = 100.0;
    negative.y_end = 100.0;
    negative.offset = -20.0;
    home.dimension_lines.push(negative);

    let display = PlanDisplayList::from_home(&home, viewport(), &options_without_background());
    let texts = display
        .primitives()
        .iter()
        .filter(|primitive| primitive.style.role == StyleRole::DimensionText)
        .collect::<Vec<_>>();
    let PrimitiveGeometry::Text { position_cm, .. } = texts[0].geometry else {
        panic!("dimension label should be text")
    };
    // Tahoma 18 gives "100" a 30 cm width. Java starts the left baseline at
    // (100 - 30) / 2 and uses ascent + 1 above a positive-offset line.
    assert_vec2_close(position_cm, Vec2::new(35.0, 39.0));
    let PrimitiveGeometry::Text { position_cm, .. } = texts[1].geometry else {
        panic!("dimension label should be text")
    };
    // Negative offsets use -descent - 1 from the measured line.
    assert_vec2_close(position_cm, Vec2::new(35.0, 75.0));
}

#[derive(Debug)]
struct MonospaceOracle;

impl PlanFontMetricsProvider for MonospaceOracle {
    fn line_metrics(&self, _request: &PlanFontRequest) -> PlanFontLineMetrics {
        PlanFontLineMetrics {
            ascent: 7.0,
            descent: 2.0,
            leading: 1.0,
        }
    }

    fn string_width(&self, _request: &PlanFontRequest, text: &str) -> f32 {
        text.chars().count() as f32 * 3.0
    }
}

#[test]
fn additive_metrics_provider_controls_room_furniture_and_label_layout() {
    let mut home = Home::default();
    let mut named_room = room("room-text");
    named_room.name = Some("Wide\nN".to_owned());
    home.rooms.push(named_room);
    let mut piece = HomePieceOfFurniture::new("piece-text", "Desk", 40.0, 20.0, 70.0);
    piece.name_visible = true;
    home.furniture.push(piece);
    let mut outlined = label("label-text");
    outlined.outline_color = Some(0x0012_3456);
    home.labels.push(outlined);

    let display = PlanDisplayList::from_home_with_text_metrics(
        &home,
        viewport(),
        &options_without_background(),
        &MonospaceOracle,
    );
    let room = display
        .primitives()
        .iter()
        .find(|primitive| primitive.style.role == StyleRole::RoomName)
        .unwrap()
        .style
        .text
        .as_ref()
        .unwrap();
    assert_eq!(room.layout.lines[0].width, 12.0);
    assert_eq!(room.layout.lines[0].baseline, Vec2::new(-6.0, -10.0));
    assert_eq!(room.layout.lines[1].baseline, Vec2::new(-1.5, 0.0));
    let furniture = display
        .primitives()
        .iter()
        .find(|primitive| primitive.style.role == StyleRole::FurnitureName)
        .unwrap()
        .style
        .text
        .as_ref()
        .unwrap();
    assert_eq!(furniture.layout.lines[0].width, 12.0);
    let label = display
        .primitives()
        .iter()
        .find(|primitive| primitive.style.role == StyleRole::Label)
        .unwrap()
        .style
        .text
        .as_ref()
        .unwrap();
    assert!((label.layout.outline_stroke_width - 0.9).abs() < 0.0001);
    assert!((label.layout.outline_font_size.expect("outline font") - 17.1).abs() < 0.0001);
}

#[test]
fn elevation_dimension_uses_3d_length_and_pitch_for_plan_geometry() {
    let mut home = Home::default();
    let mut line = dimension_line("elevation-dimension");
    line.x_end = 0.0;
    line.y_end = 0.0;
    line.elevation_end = 100.0;
    line.pitch = std::f32::consts::FRAC_PI_2;
    line.end_mark_size = 12.0;
    home.dimension_lines.push(line);

    let display = PlanDisplayList::from_home(&home, viewport(), &options_without_background());
    assert_eq!(display.primitives().len(), 3);
    let PrimitiveGeometry::Circle {
        center_cm,
        radius_cm,
    } = display.primitives()[0].geometry
    else {
        panic!("vertical dimension mark should be a circle")
    };
    assert_vec2_close(center_cm, Vec2::new(-20.0, 0.0));
    assert_eq!(radius_cm, 6.0);
    assert!(
        display
            .primitives()
            .iter()
            .all(|primitive| !matches!(primitive.geometry, PrimitiveGeometry::Text { .. }))
    );
}

#[test]
fn compass_and_label_preserve_model_values_and_label_metadata() {
    let mut home = Home::default();
    home.compass.x = 32.0;
    home.compass.y = 48.0;
    home.compass.diameter = 64.0;
    home.compass.north_direction = 0.75;
    home.compass.visible = true;
    let mut styled_label = label("styled-label");
    styled_label.color = Some(0x00AA_4400);
    styled_label.outline_color = Some(0x0000_1122);
    styled_label.pitch = Some(0.4);
    styled_label.style = Some(ModelTextStyle {
        font_name: None,
        font_size: 22.0,
        bold: false,
        italic: true,
        alignment: TextAlignment::Center,
    });
    home.labels.push(styled_label);
    let compass = CompassDisplay::from(&home.compass);

    let display = PlanDisplayList::from_home(
        &home,
        viewport(),
        &PlanDisplayOptions {
            grid_visible: false,
            compass,
            ..PlanDisplayOptions::default()
        },
    );
    let PrimitiveGeometry::Circle {
        center_cm,
        radius_cm,
    } = display.primitives()[0].geometry
    else {
        panic!("compass should begin with its circle")
    };
    assert_eq!(center_cm, Vec2::new(32.0, 48.0));
    assert_eq!(radius_cm, 32.0);
    assert!(display.primitives().iter().all(|primitive| {
        primitive.style.role != StyleRole::Compass
            || !matches!(primitive.geometry, PrimitiveGeometry::Text { .. })
    }));
    assert!(display.primitives().iter().any(|primitive| {
        primitive.style.role == StyleRole::Compass
            && matches!(
                &primitive.geometry,
                PrimitiveGeometry::Polyline {
                    points_cm,
                    closed: false
                } if points_cm.len() == 4
            )
    }));
    let label = display.primitives().last().unwrap();
    let text = label.style.text.as_ref().unwrap();
    assert_eq!(text.color, Color::from_rgb(0x00AA_4400));
    assert_eq!(text.outline_color, Some(Color::from_rgb(0x0000_1122)));
    assert_eq!(text.pitch_radians, Some(0.4));
    assert_eq!(text.size_cm, 22.0);
    assert!(text.italic);
}

#[test]
fn furniture_footprint_prefers_model_plan_dimensions() {
    let mut home = Home::default();
    let mut piece = HomePieceOfFurniture::new("tilted", "Tilted", 200.0, 100.0, 90.0);
    piece.width_in_plan = Some(80.0);
    piece.depth_in_plan = Some(40.0);
    piece.x = 10.0;
    piece.y = 20.0;
    home.furniture.push(piece);

    let display = PlanDisplayList::from_home(&home, viewport(), &options_without_background());
    let PrimitiveGeometry::Polygon { points_cm } = &display.primitives()[0].geometry else {
        panic!("furniture should be a polygon")
    };
    assert_eq!(
        points_cm,
        &[
            Vec2::new(-30.0, 0.0),
            Vec2::new(50.0, 0.0),
            Vec2::new(50.0, 40.0),
            Vec2::new(-30.0, 40.0),
        ]
    );
}
