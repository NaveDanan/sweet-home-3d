use std::{fs, path::PathBuf};

use glam::Vec2;
use sh3d_core::{
    Home, HomePieceOfFurniture, Level, ObjectId, Room, Site, Wall,
    drawing::{
        AnnotationKind, DrawingAnnotation, DrawingSet, DrawingView, DrawingViewKind,
        GroundSampling, PaperSize,
    },
    terrain::{
        ElevationRegion, GradePath, GradeSurface, GradingControl, GradingKind, PlanPath, PlanPoint,
        Profile, RetainingWall, Side, Terrain, WallCap,
    },
};
use sh3d_export::{
    DrawingSetPdfOptions, SheetSvgOptions, ViewSvgOptions, default_drawing_set,
    drawing_sheet_layout, export_drawing_set_pdf, export_sheet_svg, export_view_svg,
    export_view_svg_with_options, model_cm_to_paper_mm,
};
use sh3d_render::{
    LengthUnitSystem,
    drawing_view::{
        PrimitiveClass, ViewFill, ViewPrimitive, drawing_view_geometry,
        drawing_view_geometry_with_unit,
    },
};

const MM: f64 = 0.1;

fn rect(x0: f64, y0: f64, x1: f64, y1: f64) -> Vec<PlanPoint> {
    vec![
        PlanPoint::new(x0, y0),
        PlanPoint::new(x1, y0),
        PlanPoint::new(x1, y1),
        PlanPoint::new(x0, y1),
    ]
}

fn control(id: &str, kind: GradingKind) -> GradingControl {
    GradingControl {
        id: id.into(),
        name: String::new(),
        enabled: true,
        kind,
    }
}

fn wall(id: &str, a: (f32, f32), b: (f32, f32), level_id: &ObjectId) -> Wall {
    Wall {
        id: id.into(),
        properties: Default::default(),
        x_start: a.0,
        y_start: a.1,
        x_end: b.0,
        y_end: b.1,
        thickness: 20.0,
        height: Some(300.0),
        height_at_end: None,
        arc_extent: None,
        level_id: Some(level_id.clone()),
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

fn synthetic_home() -> Home {
    let mut home = Home::default();
    home.name = Some("Synthetic terrain drawing fixture".into());
    home.site = Some(Site {
        width: 3000.0,
        depth: 4000.0,
        x: 1500.0,
        y: 2000.0,
        ..Site::default()
    });
    home.levels.push(Level {
        id: "level-ground".into(),
        properties: Default::default(),
        name: "Ground".into(),
        elevation: 0.0,
        floor_thickness: 20.0,
        height: 300.0,
        elevation_index: 0,
        background_image: None,
        visible: true,
        viewable: true,
    });
    let level_id = home.levels[0].id.clone();
    home.walls = vec![
        wall("north-wall", (1300.0, 1850.0), (1700.0, 1850.0), &level_id),
        wall("east-wall", (1700.0, 1850.0), (1700.0, 2150.0), &level_id),
        wall("south-wall", (1700.0, 2150.0), (1300.0, 2150.0), &level_id),
        wall("west-wall", (1300.0, 2150.0), (1300.0, 1850.0), &level_id),
    ];
    home.rooms.push(Room {
        id: "room".into(),
        properties: Default::default(),
        points: vec![
            Vec2::new(1300.0, 1850.0),
            Vec2::new(1700.0, 1850.0),
            Vec2::new(1700.0, 2150.0),
            Vec2::new(1300.0, 2150.0),
        ],
        name: Some("House".into()),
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
        level_id: Some(level_id),
    });

    let mut terrain = Terrain::default();
    terrain.datum.vertical_datum = "Synthetic datum".into();
    terrain.datum.reference_elevation_cm = 10_300.0;
    terrain.existing.regions.push(ElevationRegion {
        id: "existing".into(),
        boundary: rect(0.0, 0.0, 3000.0, 4000.0),
        surface: GradeSurface::Flat { elevation: -150.0 },
        enabled: true,
    });
    terrain.grading.push(control(
        "limit",
        GradingKind::GradeLimit {
            boundary: rect(200.0, 200.0, 2800.0, 3800.0),
        },
    ));
    terrain.grading.push(control(
        "upper",
        GradingKind::Pad {
            boundary: rect(500.0, 500.0, 2500.0, 1960.0),
            surface: GradeSurface::Flat { elevation: 0.0 },
            excavate: false,
        },
    ));
    terrain.grading.push(control(
        "lower",
        GradingKind::Pad {
            boundary: rect(500.0, 2040.0, 2500.0, 3500.0),
            surface: GradeSurface::Flat { elevation: -300.0 },
            excavate: false,
        },
    ));
    terrain.grading.push(control(
        "retaining",
        GradingKind::RetainingWall(RetainingWall {
            path: PlanPath::polyline(vec![
                PlanPoint::new(600.0, 2000.0),
                PlanPoint::new(2400.0, 2000.0),
            ]),
            thickness: 30.0,
            retained_side: Side::Left,
            top: Profile::constant(20.0),
            base: Profile::constant(-340.0),
            high_ground: Profile::constant(0.0),
            low_ground: Profile::constant(-300.0),
            color: None,
            cap: Some(WallCap {
                width: 40.0,
                height: 5.0,
            }),
        }),
    ));
    terrain.grading.push(control(
        "drive",
        GradingKind::Path(GradePath {
            centerline: PlanPath::polyline(vec![
                PlanPoint::new(400.0, 3700.0),
                PlanPoint::new(2400.0, 3700.0),
            ]),
            profile: Profile::linear(-20.0, -320.0, 2000.0),
            width: 100.0,
            crossfall: 0.02,
            color: None,
        }),
    ));
    home.terrain = Some(terrain);
    home
}

fn section_view() -> DrawingView {
    DrawingView::new(
        "Section A",
        DrawingViewKind::Section {
            identifier: "A".into(),
            start: PlanPoint::new(1500.0, 1700.0),
            end: PlanPoint::new(1500.0, 2300.0),
            look: Side::Left,
            depth_cm: 1000.0,
        },
    )
}

fn box_home_with_south_window() -> Home {
    let mut home = Home::default();
    home.levels.push(Level {
        id: "level".into(),
        properties: Default::default(),
        name: "Ground".into(),
        elevation: 0.0,
        floor_thickness: 20.0,
        height: 300.0,
        elevation_index: 0,
        background_image: None,
        visible: true,
        viewable: true,
    });
    let level = home.levels[0].id.clone();
    home.walls = vec![
        wall("north", (0.0, 0.0), (1000.0, 0.0), &level),
        wall("east", (1000.0, 0.0), (1000.0, 1000.0), &level),
        wall("south", (1000.0, 1000.0), (0.0, 1000.0), &level),
        wall("west", (0.0, 1000.0), (0.0, 0.0), &level),
    ];
    let mut window = HomePieceOfFurniture::new("south-window", "Window", 200.0, 20.0, 120.0);
    window.x = 500.0;
    window.y = 1000.0;
    window.elevation = 90.0;
    window.door_or_window = true;
    window.level_id = Some(level);
    home.furniture.push(window);
    home
}

#[test]
fn default_south_elevation_looks_north_and_shows_south_window_width() {
    let home = box_home_with_south_window();
    let set = default_drawing_set(&home);
    let south = set
        .views
        .iter()
        .find(|view| view.name == "South elevation")
        .unwrap();
    let DrawingViewKind::Elevation { facing, .. } = &south.kind else {
        panic!("South elevation has the wrong kind");
    };
    assert!((*facing + std::f64::consts::FRAC_PI_2).abs() < 1.0e-9);

    let drawing = drawing_view_geometry(&home, south).unwrap();
    assert!(drawing.primitives.iter().any(|primitive| {
        let ViewPrimitive::Polyline {
            points_cm,
            fill: Some(ViewFill::WhiteMask),
            ..
        } = primitive
        else {
            return false;
        };
        let (min_x, max_x) = points_cm
            .iter()
            .map(|point| point[0])
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(min, max), x| {
                (min.min(x), max.max(x))
            });
        let (min_y, max_y) = points_cm
            .iter()
            .map(|point| point[1])
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(min, max), y| {
                (min.min(y), max.max(y))
            });
        (max_x - min_x - 200.0).abs() < 0.1 && (max_y - min_y - 120.0).abs() < 0.1
    }));
}

#[test]
fn paper_scale_and_a3_landscape_page_size_are_exact() {
    assert!((model_cm_to_paper_mm(1000.0, 100.0) - 100.0).abs() <= 0.2);
    assert!((model_cm_to_paper_mm(1000.0, 200.0) - 50.0).abs() <= 0.2);

    let home = synthetic_home();
    let view = section_view();
    let svg_100 = export_view_svg(&home, &view, 100.0);
    let svg_200 = export_view_svg(&home, &view, 200.0);
    assert!(svg_100.contains("width=\""));
    assert!(svg_200.contains("stroke-width="));

    let mut set = DrawingSet::default();
    set.views.push(view.clone());
    let mut defaults = default_drawing_set(&home);
    let mut sheet = defaults.sheets.remove(0);
    sheet.paper = PaperSize::A3;
    sheet.landscape = true;
    sheet.viewports[0].view_id = view.id.clone();
    set.sheets.push(sheet);
    let layout = drawing_sheet_layout(&set.sheets[0]).unwrap();
    assert_eq!(layout.size_mm, [420.0, 297.0]);
    assert_eq!(layout.viewports[0].frame_mm, [15.0, 15.0, 390.0, 235.0]);
    let pdf = export_drawing_set_pdf(&home, &set, None, &DrawingSetPdfOptions::default()).unwrap();
    let text = String::from_utf8_lossy(&pdf);
    assert!(text.contains("1190.551"));
    assert!(text.contains("841.889"));
}

#[test]
fn section_contains_building_slab_retaining_and_three_metre_ground_step() {
    let home = synthetic_home();
    let drawing = drawing_view_geometry(&home, &section_view()).unwrap();
    let all_points = drawing
        .primitives
        .iter()
        .filter_map(|primitive| match primitive {
            ViewPrimitive::Polyline { points_cm, .. } => Some(points_cm),
            _ => None,
        })
        .flatten()
        .copied()
        .collect::<Vec<_>>();
    assert!(all_points.iter().any(|point| (point[1] - 300.0).abs() < MM));
    assert!(all_points.iter().any(|point| (point[1] - -20.0).abs() < MM));
    assert!(all_points.iter().any(|point| (point[1] - 20.0).abs() < MM));
    assert!(
        all_points
            .iter()
            .any(|point| (point[1] - -340.0).abs() < MM)
    );
    assert!(all_points.iter().any(|point| (point[1] - 0.0).abs() < MM));
    assert!(
        all_points
            .iter()
            .any(|point| (point[1] - -300.0).abs() < MM)
    );
    assert!(drawing.primitives.iter().any(|primitive| matches!(
        primitive,
        ViewPrimitive::Polyline {
            class: PrimitiveClass::Cut,
            fill: Some(ViewFill::CutPoche),
            ..
        }
    )));
    assert!(drawing.primitives.iter().any(|primitive| matches!(
        primitive,
        ViewPrimitive::Text { text, .. } if text.contains("SECTION A")
    )));
}

#[test]
fn elevation_prints_declared_ground_sampling_note() {
    let mut home = synthetic_home();
    let view = DrawingView::new(
        "North elevation",
        DrawingViewKind::Elevation {
            facing: std::f64::consts::FRAC_PI_2,
            ground: GroundSampling::Trace {
                start: PlanPoint::new(0.0, 1750.0),
                end: PlanPoint::new(3000.0, 1750.0),
            },
            depth_cm: 2000.0,
        },
    );
    let mut set = DrawingSet::default();
    set.views.push(view.clone());
    set.annotations.push(DrawingAnnotation {
        id: "elevation-spot".into(),
        view_id: view.id.clone(),
        anchor: [-1500.0, -150.0],
        offset_mm: [2.0, 2.0],
        kind: AnnotationKind::SpotElevation {
            target: sh3d_core::terrain::TerrainTarget::Existing,
        },
    });
    home.drawing_set = Some(set);
    let drawing = drawing_view_geometry(&home, &view).unwrap();
    assert!(
        drawing
            .ground_sampling_note
            .as_deref()
            .is_some_and(|note| note.contains("declared trace"))
    );
    assert!(drawing.primitives.iter().any(|primitive| matches!(
        primitive,
        ViewPrimitive::Text { text, .. } if text.contains("Ground sampled on declared trace")
    )));
    assert!(drawing.primitives.iter().any(|primitive| matches!(
        primitive,
        ViewPrimitive::Text { text, .. } if text.contains("ABS 101.50 m")
    )));
}

#[test]
fn broken_annotation_is_visible_and_warned() {
    let mut home = synthetic_home();
    let view = section_view();
    let mut set = DrawingSet::default();
    set.views.push(view.clone());
    set.annotations.push(DrawingAnnotation {
        id: "annotation".into(),
        view_id: view.id.clone(),
        anchor: [100.0, 50.0],
        offset_mm: [4.0, -2.0],
        kind: AnnotationKind::LevelMarker {
            level_id: "deleted-level".into(),
        },
    });
    home.drawing_set = Some(set);
    let drawing = drawing_view_geometry(&home, &view).unwrap();
    assert_eq!(drawing.warnings.len(), 1);
    assert!(drawing.primitives.iter().any(|primitive| matches!(
        primitive,
        ViewPrimitive::Text {
            text,
            offset_mm,
            ..
        } if text == "?? missing Level" && *offset_mm == [4.0, -2.0]
    )));
}

#[test]
fn changing_terrain_source_changes_dependent_section() {
    let mut home = synthetic_home();
    let view = section_view();
    let existing_y = |drawing: &sh3d_render::drawing_view::ViewDrawing| {
        drawing
            .primitives
            .iter()
            .find_map(|primitive| match primitive {
                ViewPrimitive::Polyline {
                    points_cm,
                    class: PrimitiveClass::GroundExisting,
                    ..
                } => points_cm.first().map(|point| point[1]),
                _ => None,
            })
            .unwrap()
    };
    let before = drawing_view_geometry(&home, &view).unwrap();
    home.terrain.as_mut().unwrap().existing.regions[0].surface =
        GradeSurface::Flat { elevation: -125.0 };
    let after = drawing_view_geometry(&home, &view).unwrap();
    assert!((existing_y(&before) - -150.0).abs() < MM);
    assert!((existing_y(&after) - -125.0).abs() < MM);
}

#[test]
fn default_set_is_coordinated_and_selected_sheet_export_is_multipage() {
    let mut home = synthetic_home();
    let mut set = default_drawing_set(&home);
    assert!(
        set.views
            .iter()
            .filter(|view| matches!(view.kind, DrawingViewKind::Elevation { .. }))
            .count()
            >= 4
    );
    let sections = set
        .views
        .iter()
        .filter(|view| matches!(view.kind, DrawingViewKind::Section { .. }))
        .collect::<Vec<_>>();
    assert!(sections.len() >= 2);
    for view in sections {
        assert!(set.sheet_reference(&view.id).is_some());
    }

    assert!(
        set.views
            .iter()
            .any(|view| matches!(view.kind, DrawingViewKind::Profile { .. }))
    );
    assert!(
        set.views
            .iter()
            .any(|view| matches!(view.kind, DrawingViewKind::FurnitureSchedule))
    );
    assert!(
        set.views
            .iter()
            .any(|view| matches!(view.kind, DrawingViewKind::View3d))
    );

    let first_view = set.sheets[0].viewports[0].view_id.clone();
    set.annotations.push(DrawingAnnotation {
        id: "font-check".into(),
        view_id: first_view,
        anchor: [100.0, 100.0],
        offset_mm: [0.0, 0.0],
        kind: AnnotationKind::Note {
            text: "ASCII ± 90°".into(),
        },
    });
    home.drawing_set = Some(set.clone());
    let font_view = set.view(&set.sheets[0].viewports[0].view_id).unwrap();
    let font_drawing = drawing_view_geometry(&home, font_view).unwrap();
    assert!(font_drawing.primitives.iter().any(|primitive| matches!(
        primitive,
        ViewPrimitive::Text { text, .. } if text == "ASCII ± 90°"
    )));
    let filter = set
        .sheets
        .iter()
        .take(2)
        .map(|sheet| sheet.id.clone())
        .collect::<Vec<_>>();
    let bytes =
        export_drawing_set_pdf(&home, &set, Some(&filter), &DrawingSetPdfOptions::default())
            .unwrap();
    let output = sample_output_dir();
    fs::create_dir_all(&output).unwrap();
    fs::write(output.join("synthetic-drawing-set.pdf"), &bytes).unwrap();
    assert!(bytes.starts_with(b"%PDF"));
    let pdf = String::from_utf8_lossy(&bytes);
    assert_eq!(pdf.matches("/Type /Page\n").count(), 2);
    assert!(
        pdf.contains("B1203930B0"),
        "WinAnsi ± and degree sign must be retained in the hex string"
    );

    let site = set
        .views
        .iter()
        .find(|view| matches!(view.kind, DrawingViewKind::SitePlan))
        .unwrap();
    fs::write(
        output.join("synthetic-site-plan.svg"),
        export_view_svg(&home, site, 200.0),
    )
    .unwrap();
}

#[test]
fn drawing_set_raster_is_flate_compressed() {
    let home = Home::default();
    let view = DrawingView::new("3D", DrawingViewKind::View3d);
    let mut set = DrawingSet::default();
    set.views.push(view.clone());
    let mut defaults = default_drawing_set(&home);
    let mut sheet = defaults.sheets.remove(0);
    sheet.viewports[0].view_id = view.id.clone();
    set.sheets.push(sheet);
    let raw = vec![180; 400 * 300 * 3];
    let bytes = export_drawing_set_pdf(
        &home,
        &set,
        None,
        &DrawingSetPdfOptions {
            view_3d: Some(sh3d_export::PdfRasterPage::new(400, 300, raw.clone()).unwrap()),
            ..DrawingSetPdfOptions::default()
        },
    )
    .unwrap();
    assert!(String::from_utf8_lossy(&bytes).contains("/Filter /FlateDecode"));
    assert!(
        bytes.len() < raw.len() / 4,
        "{} vs {}",
        bytes.len(),
        raw.len()
    );
}

#[test]
fn whole_sheet_svg_uses_pdf_layout_and_clips_viewports() {
    let home = synthetic_home();
    let set = default_drawing_set(&home);
    let sheet = &set.sheets[0];
    let svg = export_sheet_svg(&home, &set, &sheet.id, &SheetSvgOptions::default()).unwrap();
    assert!(svg.contains("width=\"420mm\" height=\"297mm\""));
    assert!(svg.contains("<clipPath id=\"sheet-clip-0\""));
    assert!(svg.contains("x=\"15\" y=\"15\" width=\"390\" height=\"235\""));
    assert!(svg.contains("aria-label=\"North arrow\""));
    assert!(svg.contains("aria-label=\"Scale bar\""));
    assert!(svg.contains("aria-label=\"Ground legend\""));
    assert!(svg.contains("aria-label=\"Title block\""));
}

#[test]
fn individual_plan_svg_enforces_paper_text_minimum() {
    let home = synthetic_home();
    let set = default_drawing_set(&home);
    let site = set
        .views
        .iter()
        .find(|view| matches!(view.kind, DrawingViewKind::SitePlan))
        .unwrap();
    let scale = 200.0;
    let svg = export_view_svg(&home, site, scale);
    let sizes = svg
        .split("font-size=\"")
        .skip(1)
        .filter_map(|suffix| suffix.split('"').next()?.parse::<f64>().ok())
        .collect::<Vec<_>>();
    assert!(!sizes.is_empty());
    assert!(
        sizes
            .iter()
            .all(|size_cm| model_cm_to_paper_mm(*size_cm, scale) >= 2.2 - 1.0e-6),
        "{sizes:?}"
    );
}

#[test]
fn imperial_drawing_export_formats_elevations_and_title_units() {
    let home = synthetic_home();
    let set = default_drawing_set(&home);
    let bytes = export_drawing_set_pdf(
        &home,
        &set,
        None,
        &DrawingSetPdfOptions {
            drawing_unit: LengthUnitSystem::Imperial,
            ..DrawingSetPdfOptions::default()
        },
    )
    .unwrap();
    let pdf = String::from_utf8_lossy(&bytes);
    assert!(pdf.contains("UNITS ft"));

    let section = set
        .views
        .iter()
        .find(|view| matches!(view.kind, DrawingViewKind::Section { .. }))
        .unwrap();
    let drawing =
        drawing_view_geometry_with_unit(&home, section, LengthUnitSystem::Imperial).unwrap();
    assert!(drawing.primitives.iter().any(|primitive| matches!(
        primitive,
        ViewPrimitive::Text { text, .. }
            if text.contains("FFL") && text.contains("' ft")
    )));
    assert!(drawing.primitives.iter().any(|primitive| matches!(
        primitive,
        ViewPrimitive::Text { text, .. }
            if text.contains("RW TOP")
                && text.contains("ABS")
                && text.contains("ft")
    )));
    let svg = export_view_svg_with_options(
        &home,
        section,
        100.0,
        &ViewSvgOptions {
            unit: LengthUnitSystem::Imperial,
        },
    );
    assert!(svg.contains("ft"));
}

fn sample_output_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("target")
        .join("terrain-drawings")
}
