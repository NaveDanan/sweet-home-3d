//! Synthetic sloped-site example for the terrain feature. This is invented
//! data for demonstration and testing, not a surveyed real property.
//!
//! The 30 m x 40 m Site falls from the road in the north (plan y = 0) to the
//! south: gently, then steeply under the house, then gently again. The house
//! has a main Level at +106.00 m and a walk-out lower Level at +103.00 m.
use std::f64::consts::PI;

use glam::Vec2;
use sh3d_core::terrain::{
    Benchmark, Breakline, ElevatedPoint, GradePath, GradeSurface, GradingControl, GradingKind,
    ImportSettings, LayerRole, LengthUnit, PlanPath, PlanPoint, PlaneGrade, Profile, RetainingWall,
    Side, SurveyAxes, SurveyDatum, SurveyFormat, Terrain, WallCap,
};
use sh3d_core::{
    DoorOrWindowData, FurnitureKind, Home, HomePieceOfFurniture, Level, ObjectId, Site,
};

pub const EXAMPLE_NAME: &str = "Synthetic sloped site example (not a surveyed property)";
/// Absolute elevation of the building reference zero (main Level floor).
pub const REFERENCE_ELEVATION_CM: f64 = 10_600.0;
const EASTING0: f64 = 512_000.0;
const NORTHING0: f64 = 4_180_000.0;

/// Absolute natural ground elevation in metres at plan metres `(x, y)`.
pub fn natural_ground_m(x: f64, y: f64) -> f64 {
    let base = if y <= 10.0 {
        107.0 - 0.1 * y
    } else if y <= 20.0 {
        106.0 - 0.3 * (y - 10.0)
    } else {
        103.0 - 0.12 * (y - 20.0)
    };
    base + 0.3 * (2.0 * PI * (x - 15.0) / 30.0).cos() - 0.3
}

fn datum() -> SurveyDatum {
    SurveyDatum {
        vertical_datum: "Synthetic local datum".into(),
        coordinate_system: "Synthetic grid (no projection)".into(),
        reference_elevation_cm: REFERENCE_ELEVATION_CM,
        benchmark: Some(Benchmark {
            label: "BM1 (synthetic)".into(),
            position: PlanPoint::new(0.0, 0.0),
            absolute_elevation_cm: natural_ground_m(0.0, 0.0) * 100.0,
        }),
        survey_origin: [EASTING0, NORTHING0],
        survey_units: LengthUnit::Metre,
        axes: SurveyAxes::EastingNorthing,
        rotation: 0.0,
        model_origin: PlanPoint::new(0.0, 0.0),
    }
}

/// Survey points every 2.5 m over the upper 30 m, plus two roof spot heights
/// coded `ROOF` that must be excluded from ground data.
pub fn survey_csv() -> String {
    let mut csv = String::from("Point,Easting,Northing,Elevation,Code\n");
    let mut n = 0;
    for j in 0..=12 {
        for i in 0..=12 {
            let (x, y) = (i as f64 * 2.5, j as f64 * 2.5);
            n += 1;
            csv.push_str(&format!(
                "{n},{:.3},{:.3},{:.3},GROUND\n",
                EASTING0 + x,
                NORTHING0 - y,
                natural_ground_m(x, y)
            ));
        }
    }
    for (x, y) in [(26.0, 3.0), (27.0, 3.0)] {
        n += 1;
        csv.push_str(&format!(
            "{n},{:.3},{:.3},110.500,ROOF\n",
            EASTING0 + x,
            NORTHING0 - y
        ));
    }
    csv
}

/// Constant-elevation contours for the lower, curved natural area as an
/// ASCII DXF on a contour layer, plus the survey boundary on its own layer.
pub fn contours_dxf() -> String {
    let mut dxf = String::from("0\nSECTION\n2\nENTITIES\n");
    for level in [101.0, 100.8, 100.6] {
        let mut vertices = Vec::new();
        for k in 0..=6 {
            let x = k as f64 * 5.0;
            let ridge = 0.3 * (2.0 * PI * (x - 15.0) / 30.0).cos() - 0.3;
            let y = 20.0 + (103.0 + ridge - level) / 0.12;
            if y > 30.5 && y < 39.9 {
                vertices.push((x, y));
            }
        }
        dxf.push_str(&format!(
            "0\nLWPOLYLINE\n8\nTOPO-CONTOURS\n90\n{}\n70\n0\n38\n{level:.3}\n",
            vertices.len()
        ));
        for (x, y) in vertices {
            dxf.push_str(&format!(
                "10\n{:.3}\n20\n{:.3}\n",
                EASTING0 + x,
                NORTHING0 - y
            ));
        }
    }
    dxf.push_str("0\nLWPOLYLINE\n8\nPROPERTY-BOUNDARY\n90\n4\n70\n1\n38\n0.0\n");
    for (x, y) in [(0.0, 0.0), (30.0, 0.0), (30.0, 40.0), (0.0, 40.0)] {
        dxf.push_str(&format!(
            "10\n{:.3}\n20\n{:.3}\n",
            EASTING0 + x,
            NORTHING0 - y
        ));
    }
    dxf.push_str("0\nTEXT\n8\nANNOTATION\n10\n512010.0\n20\n4179990.0\n40\n0.5\n1\nSynthetic example\n0\nENDSEC\n0\nEOF\n");
    dxf
}

fn rect(x0: f64, y0: f64, x1: f64, y1: f64) -> Vec<PlanPoint> {
    vec![
        PlanPoint::new(x0, y0),
        PlanPoint::new(x1, y0),
        PlanPoint::new(x1, y1),
        PlanPoint::new(x0, y1),
    ]
}

fn control(id: &str, name: &str, kind: GradingKind) -> GradingControl {
    GradingControl {
        id: id.into(),
        name: name.into(),
        enabled: true,
        kind,
    }
}

/// The example terrain, imported through the public survey import path.
pub fn example_terrain() -> Terrain {
    let mut terrain = Terrain {
        id: "terrain-example".into(),
        datum: datum(),
        ..Terrain::default()
    };
    terrain.display.contour_interval_cm = 50.0;
    terrain.display.major_contour_every = 2;
    let csv_settings = ImportSettings {
        delimiter: Some(','),
        has_header: true,
        x_column: 1,
        y_column: 2,
        z_column: 3,
        code_column: Some(4),
        units: LengthUnit::Metre,
        excluded_codes: vec!["ROOF".into()],
        ..ImportSettings::default()
    };
    let points = sh3d_terrain::import::preview(
        "synthetic-survey.csv",
        &survey_csv(),
        SurveyFormat::Csv,
        &csv_settings,
        &terrain.datum,
        Some(&terrain),
    )
    .expect("synthetic CSV imports");
    terrain.imports.push(points.record);
    terrain.existing.points.extend(points.source.points);

    let mut dxf_settings = ImportSettings {
        units: LengthUnit::Metre,
        ..ImportSettings::default()
    };
    dxf_settings
        .layer_roles
        .insert("TOPO-CONTOURS".into(), LayerRole::Contours);
    dxf_settings
        .layer_roles
        .insert("PROPERTY-BOUNDARY".into(), LayerRole::SurveyBoundary);
    dxf_settings
        .layer_roles
        .insert("ANNOTATION".into(), LayerRole::Ignore);
    let lines = sh3d_terrain::import::preview(
        "synthetic-contours.dxf",
        &contours_dxf(),
        SurveyFormat::Dxf,
        &dxf_settings,
        &terrain.datum,
        Some(&terrain),
    )
    .expect("synthetic DXF imports");
    terrain.imports.push(lines.record);
    terrain.existing.extent = Some(rect(0.0, 0.0, 3000.0, 4000.0));
    // Imported contour vertices become editable control points of curves.
    terrain
        .existing
        .contours
        .extend(lines.source.contours.into_iter().map(|mut c| {
            c.path.smooth = true;
            c
        }));
    terrain
        .existing
        .reference_lines
        .extend(lines.source.reference_lines);

    let model = |m: f64| m * 100.0 - REFERENCE_ELEVATION_CM;
    terrain.existing.breaklines.push(Breakline {
        id: "south-boundary".into(),
        points: vec![
            ElevatedPoint::new(0.0, 4000.0, model(natural_ground_m(0.0, 40.0))),
            ElevatedPoint::new(3000.0, 4000.0, model(natural_ground_m(30.0, 40.0))),
        ],
        enabled: true,
        source: None,
    });
    let drive_start = PlanPoint::new(350.0, 250.0);
    let drive_start_z = model(natural_ground_m(3.5, 2.5));
    let drive_line = PlanPath {
        points: vec![
            drive_start,
            PlanPoint::new(650.0, 520.0),
            PlanPoint::new(1000.0, 600.0),
        ],
        closed: false,
        smooth: true,
    };
    let drive_length =
        sh3d_terrain::path::length(&sh3d_terrain::path::approximate(&drive_line, 1.0));
    let main_limit = rect(700.0, 650.0, 2400.0, 3400.0);
    terrain.grading = vec![
        control(
            "g01-limit-house",
            "House and garden grade limit",
            GradingKind::GradeLimit {
                boundary: main_limit,
            },
        ),
        control(
            "g02-limit-drive",
            "Driveway grade limit",
            GradingKind::GradeLimit {
                boundary: rect(150.0, 100.0, 1300.0, 1000.0),
            },
        ),
        control(
            "g03-building-pad",
            "Building pad (follows the walk-out)",
            GradingKind::Pad {
                boundary: rect(1000.0, 1000.0, 2000.0, 2000.0),
                surface: GradeSurface::Plane(
                    PlaneGrade::from_points(
                        ElevatedPoint::new(1500.0, 1000.0, 0.0),
                        ElevatedPoint::new(1500.0, 2000.0, -300.0),
                    )
                    .expect("non-zero run"),
                ),
                excavate: true,
            },
        ),
        control(
            "g04-entry-court",
            "Entry court +106.00",
            GradingKind::Pad {
                boundary: rect(1000.0, 800.0, 2000.0, 990.0),
                surface: GradeSurface::Flat { elevation: 0.0 },
                excavate: false,
            },
        ),
        control(
            "g05-terrace",
            "Terrace +102.80",
            GradingKind::Pad {
                boundary: rect(1000.0, 2010.0, 2000.0, 2600.0),
                surface: GradeSurface::Flat { elevation: -320.0 },
                excavate: false,
            },
        ),
        control(
            "g06-terrace-wall",
            "Terrace retaining wall",
            GradingKind::RetainingWall(RetainingWall {
                path: PlanPath::polyline(vec![
                    PlanPoint::new(900.0, 2620.0),
                    PlanPoint::new(2100.0, 2620.0),
                ]),
                thickness: 30.0,
                retained_side: Side::Left,
                top: Profile::constant(-300.0),
                base: Profile::constant(-520.0),
                high_ground: Profile::constant(-320.0),
                low_ground: Profile::constant(-470.0),
                color: Some(0x9A_96_8C),
                cap: Some(WallCap {
                    width: 36.0,
                    height: 5.0,
                }),
            }),
        ),
        control(
            "g07-lawn-slope",
            "Lawn, engineered 5 % slope",
            GradingKind::Pad {
                boundary: rect(900.0, 2635.0, 2100.0, 3150.0),
                surface: GradeSurface::Plane(PlaneGrade {
                    anchor: PlanPoint::new(1500.0, 2635.0),
                    anchor_elevation: -470.0,
                    downhill_direction: PI / 2.0,
                    grade: 0.05,
                }),
                excavate: false,
            },
        ),
        control(
            "g08-driveway",
            "Driveway",
            GradingKind::Path(GradePath {
                centerline: drive_line,
                profile: Profile::linear(drive_start_z, 0.0, drive_length),
                width: 350.0,
                crossfall: 0.02,
                color: Some(0x6E_6A_64),
            }),
        ),
    ];
    terrain
}

fn level(id: &str, name: &str, elevation: f32, height: f32, index: i32) -> Level {
    Level {
        id: id.into(),
        properties: Default::default(),
        name: name.into(),
        elevation,
        floor_thickness: 20.0,
        height,
        elevation_index: index,
        background_image: None,
        visible: true,
        viewable: true,
    }
}

#[allow(clippy::too_many_arguments)]
fn opening(
    id: &str,
    name: &str,
    width: f32,
    depth: f32,
    height: f32,
    x: f32,
    y: f32,
    elevation: f32,
    level: &str,
) -> HomePieceOfFurniture {
    let mut piece = super::piece(id, name, width, depth, height, x, y, 0.0, 0xF0_EE_E8);
    piece.elevation = elevation;
    piece.door_or_window = true;
    piece.kind = FurnitureKind::DoorOrWindow(DoorOrWindowData::default());
    piece.movable = false;
    piece.level_id = Some(level.into());
    piece
}

/// The complete example home: Site, terrain, two Levels and furniture.
pub fn sloped_site_home() -> Home {
    let mut home = Home::new(280.0);
    home.name = Some(EXAMPLE_NAME.to_owned());
    home.environment.ground_color = 0x6F_8A_4E;
    home.site = Some(Site {
        id: "site-example".into(),
        x: 1500.0,
        y: 2000.0,
        width: 3000.0,
        depth: 4000.0,
        ..Site::default()
    });
    home.levels = vec![
        level("level-lower", "Lower Level", -300.0, 300.0, 0),
        level("level-main", "Main Level", 0.0, 280.0, 1),
    ];
    home.selected_level_id = Some(ObjectId::from("level-main"));
    let mut walls = Vec::new();
    for (level_id, inset, thickness, height) in [
        ("level-lower", 12.5, 25.0, 300.0),
        ("level-main", 10.0, 20.0, 280.0),
    ] {
        let (a, b) = (1000.0 + inset, 2000.0 - inset);
        for (k, (x0, y0, x1, y1)) in [(a, a, b, a), (b, a, b, b), (b, b, a, b), (a, b, a, a)]
            .into_iter()
            .enumerate()
        {
            let mut wall = super::wall(&format!("{level_id}-wall-{k}"), x0, y0, x1, y1, thickness);
            wall.level_id = Some(level_id.into());
            wall.height = Some(height);
            walls.push(wall);
        }
    }
    home.walls = walls;
    let mut lower_room = super::room(
        "room-family",
        &[
            (1025.0, 1025.0),
            (1975.0, 1025.0),
            (1975.0, 1975.0),
            (1025.0, 1975.0),
        ],
        0xB9_A6_88,
    );
    lower_room.level_id = Some("level-lower".into());
    lower_room.name = Some("Family room".into());
    let mut main_room = super::room(
        "room-living",
        &[
            (1020.0, 1020.0),
            (1980.0, 1020.0),
            (1980.0, 1980.0),
            (1020.0, 1980.0),
        ],
        0xC9_B7_98,
    );
    main_room.level_id = Some("level-main".into());
    main_room.name = Some("Living".into());
    home.rooms = vec![lower_room, main_room];
    let mut sofa = super::piece(
        "sofa-lower",
        "Sofa",
        210.0,
        90.0,
        82.0,
        1500.0,
        1450.0,
        0.0,
        0x5B_6D_7A,
    );
    sofa.level_id = Some("level-lower".into());
    let mut table = super::piece(
        "table-main",
        "Dining table",
        180.0,
        90.0,
        76.0,
        1500.0,
        1500.0,
        0.0,
        0x79_5A_3A,
    );
    table.level_id = Some("level-main".into());
    home.furniture = vec![
        sofa,
        table,
        opening(
            "walkout-door",
            "Walk-out door",
            90.0,
            25.0,
            210.0,
            1500.0,
            1987.5,
            0.0,
            "level-lower",
        ),
        opening(
            "lower-window",
            "Lower window",
            120.0,
            25.0,
            120.0,
            1200.0,
            1987.5,
            90.0,
            "level-lower",
        ),
        opening(
            "main-window-w",
            "Main window",
            140.0,
            20.0,
            140.0,
            1300.0,
            1990.0,
            90.0,
            "level-main",
        ),
        opening(
            "main-window-e",
            "Main window",
            140.0,
            20.0,
            140.0,
            1700.0,
            1990.0,
            90.0,
            "level-main",
        ),
        opening(
            "entry-door",
            "Entry door",
            100.0,
            20.0,
            215.0,
            1500.0,
            1010.0,
            0.0,
            "level-main",
        ),
    ];
    home.terrain = Some(example_terrain());
    home
}

/// Plan points of the example house footprint (for tests).
pub fn footprint() -> [Vec2; 4] {
    [
        Vec2::new(1000.0, 1000.0),
        Vec2::new(2000.0, 1000.0),
        Vec2::new(2000.0, 2000.0),
        Vec2::new(1000.0, 2000.0),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use sh3d_core::terrain::TerrainTarget;

    #[test]
    fn example_terrain_evaluates_without_errors_and_meets_the_walkout() {
        let home = sloped_site_home();
        let terrain = home.active_terrain().expect("terrain active with a Site");
        assert_eq!(
            terrain.existing.points.len(),
            169,
            "ROOF points are excluded"
        );
        assert_eq!(terrain.existing.contours.len(), 3);
        let e = sh3d_terrain::evaluate(terrain);
        assert!(!e.has_errors(), "{:#?}", e.issues);
        let proposed = e.surface(TerrainTarget::Proposed).unwrap();
        let abs = |z: f64| z + REFERENCE_ELEVATION_CM;
        // Terrace at +102.80 and lawn below the 1.5 m retaining wall.
        assert!(
            (abs(proposed.sample(PlanPoint::new(1500.0, 2300.0)).unwrap()) - 10_280.0).abs() < 0.1
        );
        assert!(
            (abs(proposed.sample(PlanPoint::new(1500.0, 2640.0)).unwrap()) - 10_130.0).abs() < 0.5
        );
        // Walk-out: ground at the lower door is at the lower floor (+103.00).
        assert!(
            (abs(proposed.sample(PlanPoint::new(1500.0, 2000.0)).unwrap()) - 10_300.0).abs() < 0.1
        );
        // Outside the grade limits Proposed equals Existing.
        let existing = e.surface(TerrainTarget::Existing).unwrap();
        let far = PlanPoint::new(2800.0, 300.0);
        assert!((existing.sample(far).unwrap() - proposed.sample(far).unwrap()).abs() < 1e-6);
        assert!(
            (abs(existing.sample(far).unwrap()) / 100.0 - natural_ground_m(28.0, 3.0)).abs() < 0.05
        );
    }
}
