//! Editable reconstruction of the villa shown in `rust/docs/design-demo.pdf`.
//!
//! Dimensioned plan measurements are in centimeters. Wall heights, upper-floor
//! registration, camera lenses and furniture shapes are inferred where the PDF
//! supplies no model data. This fixture is separate from the user's home and is
//! not a claim of image parity. Stable furniture IDs permit real visual assets
//! to replace these initial placeholders without changing the plan.

use std::{collections::BTreeMap, f32::consts::{FRAC_PI_2, PI}, path::Path};

use sh3d_core::{Camera, CameraKind, DoorOrWindowData, FurnitureKind, Home, Level, Site};
use sh3d_io::{Sh3dError, Sh3dWriteOptions, save_sh3d};
use serde::Deserialize;

pub const REFERENCE_NAME: &str = "Design demo villa, editable reference reconstruction";
pub const SITE_WIDTH_CM: f32 = 1_627.8;
pub const SITE_DEPTH_CM: f32 = 2_727.5;
pub const THIRD_FLOOR_WIDTH_CM: f32 = 895.0;
pub const THIRD_FLOOR_DEPTH_CM: f32 = 1_671.4;
pub const FLOOR_HEIGHT_CM: f32 = 330.0;
/// Intended local wall-clock fields, as required by the production sunsky model.
/// 2026-06-21 15:30 in the inferred Singapore reference location.
pub const REFERENCE_DAYTIME_MILLIS: i64 = 1_782_055_800_000;
pub const FIRST_LEVEL: &str = "design-demo-level-first";
pub const SECOND_LEVEL: &str = "design-demo-level-second";
pub const THIRD_LEVEL: &str = "design-demo-level-third";
const THIRD_ORIGIN: [f32; 2] = [353.9, 319.3];
const OAK: u32 = 0xC9_B9_A2;
const STONE: u32 = 0xDD_D7_CC;
const MARBLE: u32 = 0xEF_E7_DC;
const CLOTH: u32 = 0xF1_EA_E0;
const BRASS: u32 = 0xA5_8A_59;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiningOption {
    ExistingVoid,
    EnlargedVoid,
}

impl DiningOption {
    pub const fn number(self) -> u8 {
        match self {
            Self::ExistingVoid => 1,
            Self::EnlargedVoid => 2,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DesignDemoOptions {
    pub dining_option: DiningOption,
}

impl Default for DesignDemoOptions {
    fn default() -> Self {
        Self {
            dining_option: DiningOption::EnlargedVoid,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ReferenceCamera {
    pub page: u32,
    pub title: &'static str,
    pub room_id: &'static str,
    pub level_id: &'static str,
    pub dining_option: Option<DiningOption>,
    pub target_cm: [f32; 3],
    pub image_size: [u32; 2],
    pub camera: Camera,
}

/// Builds the plan in the ordinary Home Model; no renderer-only geometry is used.
#[must_use]
pub fn reference_home(options: DesignDemoOptions) -> Home {
    let mut home = Home::new(FLOOR_HEIGHT_CM);
    home.name = Some(REFERENCE_NAME.into());
    home.properties.insert(
        "design-demo.source".into(),
        "rust/docs/design-demo.pdf".into(),
    );
    home.properties.insert(
        "design-demo.geometry-status".into(),
        "Dimensioned plans with inferred heights and asset placeholders; not image parity".into(),
    );
    home.properties.insert(
        "design-demo.dining-option".into(),
        options.dining_option.number().to_string(),
    );
    home.site = Some(Site {
        id: "design-demo-site".into(),
        properties: BTreeMap::new(),
        x: SITE_WIDTH_CM / 2.0,
        y: SITE_DEPTH_CM / 2.0,
        width: SITE_WIDTH_CM,
        depth: SITE_DEPTH_CM,
        angle: 0.0,
        visible: true,
    });
    home.levels = [
        (FIRST_LEVEL, "First floor", 0.0, 0),
        (SECOND_LEVEL, "Second floor", FLOOR_HEIGHT_CM, 1),
        (THIRD_LEVEL, "Third floor", 2.0 * FLOOR_HEIGHT_CM, 2),
    ]
    .into_iter()
    .map(|(id, name, elevation, elevation_index)| Level {
        id: id.into(),
        properties: BTreeMap::from([(
            "design-demo.height-source".into(),
            "inferred, no elevation drawings in PDF".into(),
        )]),
        name: name.into(),
        elevation,
        floor_thickness: 20.0,
        height: FLOOR_HEIGHT_CM,
        elevation_index,
        background_image: None,
        visible: true,
        viewable: true,
    })
    .collect();
    home.selected_level_id = Some(FIRST_LEVEL.into());
    home.environment.ground_color = 0x6F_80_57;
    home.environment.sky_color = 0xDA_E6_EE;
    home.environment.light_color = 0xFF_F2_DC;
    home.environment.subpart_size_under_light = 30.0;
    home.compass.latitude = 1.3521_f32.to_radians();
    home.compass.longitude = 103.8198_f32.to_radians();
    home.compass.time_zone = Some("Asia/Singapore".into());
    home.compass.north_direction = 0.0;
    home.compass.properties.insert(
        "design-demo.solar-source".into(),
        "inferred Singapore, afternoon west sunlight; PDF supplies no location or compass".into(),
    );
    first_floor(&mut home, options);
    second_floor(&mut home, options);
    third_floor(&mut home);
    furnish_first_floor(&mut home, options);
    furnish_third_floor(&mut home);
    furnish_front_terrace(&mut home);
    furnish_surroundings(&mut home);
    home.stored_cameras = reference_cameras().into_iter().map(|r| r.camera).collect();
    home.observer_camera = home
        .stored_cameras
        .iter()
        .find(|c| c.id == "design-demo-camera-page-15")
        .expect("page 15 camera exists")
        .clone();
    home.active_camera = CameraKind::Observer;
    home
}

/// Writes a portable archive with the normal production Home Model writer.
pub fn write_home(path: impl AsRef<Path>, options: DesignDemoOptions) -> Result<(), Sh3dError> {
    use std::{collections::BTreeSet, fs, io::Write, path::PathBuf};
    let home = reference_home(options);
    let instances = home.environment.surroundings_model_instances().map_err(Sh3dError::Xml)?;
    let asset_root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../assets/design-demo").canonicalize()?;
    // Collect this fixture's OBJ siblings and referenced map files only. A ZIP
    // Home scope includes nested texture directories and remains portable.
    let mut pending = instances.iter().map(|instance| PathBuf::from(&instance.model.0)).collect::<Vec<_>>();
    let mut files = BTreeSet::new();
    while let Some(relative) = pending.pop() {
        if !files.insert(relative.clone()) { continue; }
        let source = asset_root.join(&relative).canonicalize()?;
        if !source.starts_with(&asset_root) {
            return Err(Sh3dError::Xml("reference model dependency leaves its asset directory".into()));
        }
        let extension = relative.extension().and_then(|value| value.to_str()).unwrap_or("");
        if extension == "obj" || extension == "mtl" {
            for line in fs::read_to_string(&source)?.lines() {
                let tokens = line.split_whitespace().collect::<Vec<_>>();
                if tokens.len() > 1 && (tokens[0] == "mtllib" || tokens[0].starts_with("map_") || tokens[0] == "bump") {
                    pending.push(relative.parent().unwrap().join(tokens.last().unwrap()));
                }
            }
        }
    }
    let staging = tempfile::tempdir()?;
    let bundle = staging.path().join("reference-surroundings.zip");
    let mut zip = zip::ZipWriter::new(fs::File::create(&bundle)?);
    for relative in files {
        zip.start_file(relative.to_string_lossy().replace('\\', "/"), zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored))?;
        zip.write_all(&fs::read(asset_root.join(relative))?)?;
    }
    zip.finish()?;
    let sources = instances.iter().map(|instance| (
        instance.model.0.clone(), sh3d_content::ContentRef::home_entry(&bundle, &instance.model.0),
    )).collect();
    save_sh3d(path, &home, &Sh3dWriteOptions {
        content: sh3d_io::Sh3dContentMode::IncludeAllContent(sources), ..Default::default()
    })
}

fn rect(
    home: &mut Home,
    id: &str,
    level: &str,
    b: [f32; 4],
    color: u32,
    floor: bool,
    ceiling: bool,
) {
    let mut room = super::room(
        id,
        &[(b[0], b[1]), (b[2], b[1]), (b[2], b[3]), (b[0], b[3])],
        color,
    );
    room.level_id = Some(level.into());
    room.floor_visible = floor;
    room.ceiling_visible = ceiling;
    room.properties.insert(
        "design-demo.source-plan".into(),
        if level == THIRD_LEVEL {
            "PDF page 4"
        } else {
            "PDF pages 2 and 3"
        }
        .into(),
    );
    home.rooms.push(room);
}

fn wall(home: &mut Home, id: &str, level: &str, line: [f32; 4], thickness: f32) {
    let mut wall = super::wall(id, line[0], line[1], line[2], line[3], thickness);
    wall.level_id = Some(level.into());
    wall.height = Some(FLOOR_HEIGHT_CM);
    wall.left_side_color = Some(OAK);
    wall.right_side_color = Some(OAK);
    home.walls.push(wall);
}

fn outline(home: &mut Home, id: &str, level: &str, b: [f32; 4]) {
    for (side, line) in [
        ("north", [b[0], b[1], b[2], b[1]]),
        ("east", [b[2], b[1], b[2], b[3]]),
        ("south", [b[2], b[3], b[0], b[3]]),
        ("west", [b[0], b[3], b[0], b[1]]),
    ] {
        wall(home, &format!("{id}-{side}"), level, line, 15.0);
    }
}

fn opening(
    home: &mut Home,
    id: &str,
    level: &str,
    xy: [f32; 2],
    size: [f32; 3],
    angle: f32,
    elevation: f32,
) {
    let mut piece = super::piece(
        id, id, size[0], size[1], size[2], xy[0], xy[1], angle, 0x29_29_28,
    );
    piece.level_id = Some(level.into());
    piece.elevation = elevation;
    piece.kind = FurnitureKind::DoorOrWindow(DoorOrWindowData {
        wall_cut_out_on_both_sides: true,
        ..DoorOrWindowData::default()
    });
    piece.door_or_window = true;
    piece.movable = false;
    piece
        .properties
        .insert("design-demo.asset-role".into(), "framed-opening".into());
    home.furniture.push(piece);
}

fn first_floor(home: &mut Home, options: DesignDemoOptions) {
    rect(
        home,
        "design-demo-living",
        FIRST_LEVEL,
        [0.0, 375.0, 619.9, 990.0],
        STONE,
        true,
        true,
    );
    rect(
        home,
        "design-demo-lounge",
        FIRST_LEVEL,
        [619.9, 375.0, 1_140.0, 815.0],
        STONE,
        true,
        true,
    );
    rect(
        home,
        "design-demo-dining",
        FIRST_LEVEL,
        [0.0, 990.0, 870.0, 1_540.0],
        STONE,
        true,
        false,
    );
    rect(
        home,
        "design-demo-foyer",
        FIRST_LEVEL,
        [353.9, 1_540.0, 870.0, 1_990.7],
        STONE,
        true,
        true,
    );
    rect(
        home,
        "design-demo-kitchen",
        FIRST_LEVEL,
        [870.0, 1_195.0, 1_275.2, 1_540.0],
        STONE,
        true,
        true,
    );
    rect(
        home,
        "design-demo-first-stair-hall",
        FIRST_LEVEL,
        [870.0, 815.0, 1_275.2, 1_195.0],
        STONE,
        true,
        false,
    );
    rect(
        home,
        "design-demo-first-powder",
        FIRST_LEVEL,
        [353.9, 1_540.0, 619.9, 1_730.0],
        STONE,
        false,
        false,
    );
    rect(
        home,
        "design-demo-nanny",
        FIRST_LEVEL,
        [870.0, 1_540.0, 1_090.3, 1_750.0],
        STONE,
        true,
        true,
    );
    rect(
        home,
        "design-demo-service-bath",
        FIRST_LEVEL,
        [870.0, 1_750.0, 1_090.3, 1_990.7],
        STONE,
        true,
        true,
    );
    rect(
        home,
        "design-demo-service-hall",
        FIRST_LEVEL,
        [1_090.3, 1_540.0, 1_275.2, 1_990.7],
        STONE,
        true,
        true,
    );
    rect(
        home,
        "design-demo-barbecue",
        FIRST_LEVEL,
        [0.0, 0.0, 619.9, 360.0],
        OAK,
        true,
        // The authored canopy owns the roof; an additional330cm room ceiling
        // would close the photographed gap above the low end wall.
        false,
    );
    rect(
        home,
        "design-demo-back-garden",
        FIRST_LEVEL,
        [619.9, 0.0, 1_277.8, 360.0],
        0x63_79_45,
        true,
        false,
    );
    rect(
        home,
        "design-demo-pool-side-deck",
        FIRST_LEVEL,
        [1_277.8, 0.0, 1_327.8, 650.0],
        OAK,
        true,
        false,
    );
    rect(
        home,
        "design-demo-pool-front-deck",
        FIRST_LEVEL,
        [1_277.8, 650.0, 1_627.8, 815.1],
        OAK,
        true,
        false,
    );
    rect(
        home,
        "design-demo-side-garden",
        FIRST_LEVEL,
        [1_275.2, 815.1, 1_627.8, 1_555.4],
        0x63_79_45,
        true,
        false,
    );
    rect(
        home,
        "design-demo-entry-courtyard",
        FIRST_LEVEL,
        [0.0, 1_555.4, 353.9, 1_990.7],
        STONE,
        true,
        false,
    );
    rect(
        home,
        "design-demo-service-courtyard",
        FIRST_LEVEL,
        [1_275.2, 1_555.4, 1_627.8, 1_990.7],
        STONE,
        true,
        false,
    );
    rect(
        home,
        "design-demo-car-porch",
        FIRST_LEVEL,
        [353.9, 1_990.7, 1_627.8, SITE_DEPTH_CM],
        STONE,
        true,
        false,
    );
    if options.dining_option == DiningOption::ExistingVoid {
        rect(
            home,
            "design-demo-dining-west-low-ceiling",
            FIRST_LEVEL,
            [0.0, 990.0, 353.9, 1_540.0],
            STONE,
            false,
            true,
        );
    }
    for (id, line) in [
        // Printed courtyard depth360cm plus15cm wall: the room starts375,
        // but its wall center is367.5. Keep both facade openings on it.
        ("first-back", [0.0, 367.5, 1_140.0, 367.5]),
        ("first-living-west", [0.0, 375.0, 0.0, 990.0]),
        ("first-dining-west", [0.0, 990.0, 0.0, 1_540.0]),
        // The remaining south-east 250cm is the open foyer passage, not a window.
        ("first-dining-south", [0.0, 1_540.0, 619.9, 1_540.0]),
        ("first-dining-north-panel", [405.0, 990.0, 685.0, 990.0]),
        ("first-east-upper", [1_140.0, 375.0, 1_140.0, 815.0]),
        ("first-east-step", [1_140.0, 815.0, 1_275.2, 815.0]),
        ("first-east", [1_275.2, 815.0, 1_275.2, 1_990.7]),
        ("first-front", [353.9, 1_990.7, 1_275.2, 1_990.7]),
        ("first-foyer-west", [353.9, 1_540.0, 353.9, 1_990.7]),
        // The plan's broad kitchen/dining entrance must remain open for view 16.
        ("first-kitchen-west", [870.0, 1_540.0, 870.0, 1_990.7]),
        ("first-kitchen-north", [870.0, 1_195.0, 1_275.2, 1_195.0]),
        ("first-kitchen-south", [870.0, 1_540.0, 1_275.2, 1_540.0]),
        (
            "first-service-divider",
            [1_090.3, 1_540.0, 1_090.3, 1_990.7],
        ),
        ("first-nanny-south", [870.0, 1_750.0, 1_090.3, 1_750.0]),
        ("first-powder-east", [619.9, 1_540.0, 619.9, 1_730.0]),
        ("first-powder-south", [353.9, 1_730.0, 619.9, 1_730.0]),
        ("bbq-north", [0.0, 0.0, 619.9, 0.0]),
        ("bbq-west", [0.0, 0.0, 0.0, 360.0]),
    ] {
        wall(home, &format!("design-demo-{id}"), FIRST_LEVEL, line, 15.0);
        if id == "bbq-west" {
            let end_wall = home.walls.last_mut().expect("just added courtyard end wall");
            end_wall.height = Some(220.0);
            end_wall.left_side_color = Some(0x68_69_67);
            end_wall.right_side_color = Some(0x68_69_67);
            end_wall.properties.insert("design-demo.geometry-source".into(),
                "PDF31 low end wall inferred220cm; actual wall remains editable and casts shadows".into());
        } else if id == "bbq-north" {
            let boundary = home.walls.last_mut().expect("just added courtyard boundary");
            boundary.left_side_color = Some(0x27_27_27);
            boundary.right_side_color = Some(0x27_27_27);
            boundary.properties.insert("design-demo.geometry-source".into(),
                "PDF31–33 dark courtyard boundary; 330cm structural height retained, inner rib finish removable".into());
        }
    }
    opening(
        home,
        "design-demo-living-garden-glazing",
        FIRST_LEVEL,
        [300.0, 367.5],
        [560.0, 15.0, 290.0],
        0.0,
        0.0,
    );
    // PDF31–33's printed chain619.9 +54.8cm pier +365.3cm opening.
    // Width includes the frame, and leaves the pier intact for every view.
    opening(
        home,
        "design-demo-lounge-garden-glazing",
        FIRST_LEVEL,
        [857.35, 367.5],
        [365.3, 15.0, 290.0],
        0.0,
        0.0,
    );
    opening(
        home,
        "design-demo-living-west-glazing",
        FIRST_LEVEL,
        [0.0, 680.0],
        [560.0, 15.0, 290.0],
        FRAC_PI_2,
        0.0,
    );
    opening(
        home,
        "design-demo-dining-west-glazing",
        FIRST_LEVEL,
        [0.0, 1_265.0],
        [490.0, 15.0, 310.0],
        FRAC_PI_2,
        0.0,
    );
    opening(
        home,
        "design-demo-dining-south-courtyard-glazing",
        FIRST_LEVEL,
        [175.0, 1_540.0],
        [325.0, 15.0, 310.0],
        0.0,
        0.0,
    );
    opening(
        home,
        "design-demo-foyer-entry-door",
        FIRST_LEVEL,
        [750.0, 1_990.7],
        [160.0, 15.0, 280.0],
        0.0,
        0.0,
    );
    opening(
        home,
        "design-demo-lounge-pool-glazing",
        FIRST_LEVEL,
        [1_140.0, 585.0],
        [390.0, 15.0, 290.0],
        FRAC_PI_2,
        0.0,
    );
}

fn second_floor(home: &mut Home, options: DesignDemoOptions) {
    let void_west = if options.dining_option == DiningOption::ExistingVoid {
        353.9
    } else {
        0.0
    };
    let void_east = if options.dining_option == DiningOption::ExistingVoid {
        713.4
    } else {
        870.0
    };
    rect(
        home,
        "design-demo-dining-high-ceiling",
        SECOND_LEVEL,
        [void_west, 990.0, void_east, 1_540.0],
        STONE,
        false,
        true,
    );
    rect(
        home,
        "design-demo-second-junior",
        SECOND_LEVEL,
        [353.9, 375.0, 805.4, 825.0],
        STONE,
        true,
        true,
    );
    rect(
        home,
        "design-demo-second-junior-bath",
        SECOND_LEVEL,
        [805.4, 375.0, 1_248.9, 650.0],
        STONE,
        true,
        true,
    );
    rect(
        home,
        "design-demo-second-dressing",
        SECOND_LEVEL,
        [805.4, 650.0, 1_248.9, 825.0],
        STONE,
        true,
        true,
    );
    rect(
        home,
        "design-demo-second-stair-hall",
        SECOND_LEVEL,
        [713.4, 825.0, 1_248.9, 990.0],
        STONE,
        true,
        true,
    );
    rect(
        home,
        "design-demo-second-family-hall",
        SECOND_LEVEL,
        [void_east, 990.0, 1_248.9, 1_540.0],
        STONE,
        true,
        true,
    );
    rect(
        home,
        "design-demo-second-bedroom-four",
        SECOND_LEVEL,
        [353.9, 1_540.0, 848.9, 1_990.7],
        STONE,
        true,
        true,
    );
    rect(
        home,
        "design-demo-second-bedroom-five",
        SECOND_LEVEL,
        [848.9, 1_540.0, 1_248.9, 1_990.7],
        STONE,
        true,
        true,
    );
    rect(
        home,
        "design-demo-second-roof",
        SECOND_LEVEL,
        [353.9, 825.0, 713.4, 990.0],
        STONE,
        true,
        false,
    );
    if options.dining_option == DiningOption::ExistingVoid {
        outline(
            home,
            "design-demo-second-shell",
            SECOND_LEVEL,
            [353.9, 375.0, 1_248.9, 1_990.7],
        );
    } else {
        for (id, line) in [
            ("north", [353.9, 375.0, 1_248.9, 375.0]),
            ("east", [1_248.9, 375.0, 1_248.9, 1_990.7]),
            ("south", [1_248.9, 1_990.7, 353.9, 1_990.7]),
            ("west-rear", [353.9, 375.0, 353.9, 990.0]),
            ("west-front", [353.9, 1_540.0, 353.9, 1_990.7]),
            ("dining-west", [0.0, 990.0, 0.0, 1_540.0]),
            ("dining-south", [0.0, 1_540.0, 870.0, 1_540.0]),
            ("dining-north", [0.0, 990.0, 685.0, 990.0]),
        ] {
            wall(
                home,
                &format!("design-demo-second-{id}"),
                SECOND_LEVEL,
                line,
                15.0,
            );
        }
        opening(
            home,
            "design-demo-dining-upper-glazing",
            SECOND_LEVEL,
            [0.0, 1_265.0],
            [490.0, 15.0, 290.0],
            FRAC_PI_2,
            0.0,
        );
    }
    wall(
        home,
        "design-demo-second-void-east",
        SECOND_LEVEL,
        [void_east, 990.0, void_east, 1_540.0],
        15.0,
    );
    wall(
        home,
        "design-demo-second-front-divider",
        SECOND_LEVEL,
        [848.9, 1_540.0, 848.9, 1_990.7],
        10.0,
    );
}

fn third_rect(home: &mut Home, id: &str, bounds: [f32; 4], color: u32, ceiling: bool) {
    rect(
        home,
        id,
        THIRD_LEVEL,
        [
            bounds[0] + THIRD_ORIGIN[0],
            bounds[1] + THIRD_ORIGIN[1],
            bounds[2] + THIRD_ORIGIN[0],
            bounds[3] + THIRD_ORIGIN[1],
        ],
        color,
        true,
        ceiling,
    );
}

fn third_floor(home: &mut Home) {
    third_rect(
        home,
        "design-demo-her-closet",
        [0.0, 75.0, 440.0, 493.7],
        OAK,
        true,
    );
    third_rect(
        home,
        "design-demo-primary-bath",
        [450.0, 70.4, 895.0, 493.7],
        MARBLE,
        true,
    );
    third_rect(
        home,
        "design-demo-third-hall",
        [140.0, 493.7, 515.9, 761.4],
        OAK,
        true,
    );
    third_rect(
        home,
        "design-demo-his-closet",
        [0.0, 761.4, 390.0, 1_001.4],
        OAK,
        true,
    );
    third_rect(
        home,
        "design-demo-primary-bedroom",
        [0.0, 1_021.4, 495.9, 1_485.4],
        OAK,
        true,
    );
    // The photographed white band is about27.5cm above the280cm timber.
    // This finish height is inferred; structural levels and walls stay330cm.
    home.rooms.last_mut().expect("new bedroom room")
        .set_ceiling_height_override_cm(Some(307.5))
        .expect("positive inferred ceiling height");
    third_rect(
        home,
        "design-demo-study",
        [515.9, 894.6, 895.0, 1_485.4],
        OAK,
        true,
    );
    third_rect(
        home,
        "design-demo-third-stair-hall",
        [515.9, 493.7, 895.0, 894.6],
        OAK,
        false,
    );
    third_rect(
        home,
        "design-demo-third-front-terrace",
        [0.0, 1_485.4, 895.0, 1_671.4],
        OAK,
        false,
    );
    third_rect(
        home,
        "design-demo-third-side-terrace",
        [-340.0, 761.4, 0.0, 1_201.4],
        OAK,
        false,
    );
    for (id, line) in [
        ("north", [0.0, 75.0, 440.0, 75.0]),
        ("bath-north", [450.0, 70.4, 895.0, 70.4]),
        ("east", [895.0, 70.4, 895.0, 1_485.4]),
        ("south", [0.0, 1_485.4, 895.0, 1_485.4]),
        ("west", [0.0, 75.0, 0.0, 1_485.4]),
        ("closet-bath-divider", [445.0, 75.0, 445.0, 493.7]),
        ("closet-south", [0.0, 493.7, 445.0, 493.7]),
        ("bath-south", [445.0, 493.7, 895.0, 493.7]),
        ("his-closet-north", [0.0, 761.4, 390.0, 761.4]),
        ("his-closet-south", [0.0, 1_011.4, 495.9, 1_011.4]),
        ("bed-study-divider", [505.9, 894.6, 505.9, 1_485.4]),
        ("study-north", [515.9, 894.6, 895.0, 894.6]),
        ("bath-screen", [725.0, 100.0, 725.0, 493.7]),
        ("bath-wc-divider", [725.0, 340.0, 895.0, 340.0]),
    ] {
        wall(
            home,
            &format!("design-demo-third-{id}"),
            THIRD_LEVEL,
            [
                line[0] + THIRD_ORIGIN[0],
                line[1] + THIRD_ORIGIN[1],
                line[2] + THIRD_ORIGIN[0],
                line[3] + THIRD_ORIGIN[1],
            ],
            if matches!(id, "his-closet-south" | "bed-study-divider") {
                20.0 // The third-floor plan labels both dividers 200 mm.
            } else {
                10.0
            },
        );
    }
    for (id, xy, width, angle, height) in [
        (
            "primary-bedroom-balcony",
            [245.0, 1_485.4],
            450.0,
            0.0,
            280.0,
        ),
        ("study-balcony", [705.0, 1_485.4], 335.0, 0.0, 280.0),
        ("her-closet-window", [220.0, 75.0], 390.0, 0.0, 280.0),
        (
            "his-closet-terrace-door",
            [0.0, 875.0],
            190.0,
            FRAC_PI_2,
            280.0,
        ),
        // Register the solid wall ends, not the sliding leaf drawn to the
        // west. Position and nominal width are inferred from the plan raster.
        ("bedroom-door", [249.0, 1_011.4], 130.0, 0.0, 270.0),
        ("study-door", [505.9, 980.0], 140.0, FRAC_PI_2, 270.0),
        ("her-closet-door", [220.0, 493.7], 130.0, 0.0, 270.0),
        (
            "her-closet-bath-door",
            [445.0, 320.0],
            100.0,
            FRAC_PI_2,
            270.0,
        ),
        ("bath-window", [590.0, 70.4], 220.0, 0.0, 180.0),
    ] {
        opening(
            home,
            &format!("design-demo-{id}"),
            THIRD_LEVEL,
            [xy[0] + THIRD_ORIGIN[0], xy[1] + THIRD_ORIGIN[1]],
            [width, 12.0, height],
            angle,
            if id == "bath-window" { 80.0 } else { 0.0 },
        );
        if id == "bedroom-door" {
            let door = home.furniture.last_mut().expect("new bedroom opening");
            door.depth = 24.0;
            door.properties.insert(
                "design-demo.asset-role".into(),
                "linen-flush-sliding-door".into(),
            );
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn asset(
    home: &mut Home,
    id: &str,
    role: &str,
    level: &str,
    xy: [f32; 2],
    size: [f32; 3],
    angle: f32,
    elevation: f32,
    color: u32,
) {
    let mut piece = super::piece(
        id, role, size[0], size[1], size[2], xy[0], xy[1], angle, color,
    );
    piece.level_id = Some(level.into());
    piece.elevation = elevation;
    piece.description = Some(
        "Initial plan placeholder. Replace with a matching visual asset for image comparison."
            .into(),
    );
    piece
        .properties
        .insert("design-demo.asset-role".into(), role.into());
    piece.properties.insert(
        "design-demo.geometry-source".into(),
        "dimensioned footprint where labelled; otherwise inferred from plan and rendered view"
            .into(),
    );
    // This resource supplies the 3D roof. Its opaque top view would cover
    // every courtyard counter and seat in the ordinary elevation paint order.
    // Retain the model and its placement while omitting only its plan artwork.
    if role == "slatted-timber-canopy" {
        piece.set_plan_visible(false);
    }
    home.furniture.push(piece);
}

#[derive(Deserialize)]
struct LandscapePlan {
    model_instances: Vec<LandscapeModel>,
    surroundings_vegetation_instances: Vec<sh3d_core::SurroundingsVegetationInstance>,
    hedge_instances: Vec<LandscapeHedge>,
}

#[derive(Deserialize)]
struct LandscapeModel {
    id: String,
    relative_model: String,
    home_position_xy_cm: [f32; 2],
    home_elevation_cm: f32,
    home_dimensions_cm: LandscapeDimensions,
    angle_radians: f32,
}

#[derive(Deserialize)]
struct LandscapeDimensions {
    width: f32,
    depth: f32,
    height: f32,
}

#[derive(Deserialize)]
struct LandscapeHedge {
    id: String,
    position_cm: [f32; 3],
    dimensions_cm: [f32; 3],
    yaw_radians: f32,
}

#[derive(Deserialize)]
struct TerracePlan {
    model_instances: Vec<LandscapeModel>,
    planter: LandscapeModel,
}

fn furnish_front_terrace(home: &mut Home) {
    let plan: TerracePlan = serde_json::from_str(include_str!(
        "../../../assets/design-demo/terrace-plan-source16.json"
    )).expect("validated reference terrace placement");
    for model in plan.model_instances.into_iter().filter(|model| model.id.starts_with("reference_terrace_guard_"))
        .chain(std::iter::once(plan.planter)) {
        let size = model.home_dimensions_cm;
        asset(home, &format!("design-demo-{}", model.id), &model.id,
            THIRD_LEVEL, model.home_position_xy_cm,
            [size.width, size.depth, size.height], model.angle_radians,
            model.home_elevation_cm, STONE);
    }
}

fn furnish_surroundings(home: &mut Home) {
    apply_landscape_plan_json(home, include_str!(
        "../../../assets/design-demo/landscape-plan-source17.json"
    )).expect("validated reference landscape placement");
}

/// Apply a separately reviewed reference landscape without changing the Site,
/// room polygons, furniture or cameras. The production fixture retains Source17.
pub fn apply_landscape_plan_json(home: &mut Home, source: &str) -> Result<(), Sh3dError> {
    let plan: LandscapePlan = serde_json::from_str(source)
        .map_err(|error| Sh3dError::Xml(error.to_string()))?;
    let mut environment = home.environment.clone();
    // The reference's dense exterior canopy is immediately outside west
    // dining glazing. The PDF does not survey the neighbouring garden, so
    // positions and species remain inferred and separate from measured rooms.
    environment.properties.insert(
        sh3d_core::SURROUNDINGS_PRESET_PROPERTY.into(), "authored".into(),
    );
    // Reconstructed shoreline and forest placement are inferred from the
    // exterior renderings. They never alter the measured Site or room polygons.
    environment.set_surroundings_vegetation_instances(&plan.surroundings_vegetation_instances)
        .map_err(Sh3dError::Xml)?;
    let mut models = Vec::new();
    for model in plan.model_instances {
        let size = model.home_dimensions_cm;
        models.push(sh3d_core::SurroundingsModelInstance {
            id: format!("design-demo-{}", model.id),
            model: sh3d_core::ContentProperty(format!("models/{}", model.relative_model)),
            position_cm: [model.home_position_xy_cm[0], model.home_position_xy_cm[1], model.home_elevation_cm],
            dimensions_cm: [size.width, size.depth, size.height],
            yaw_radians: model.angle_radians,
        });
    }
    // The shipped instancer currently supports the broadleaf resource only.
    // These reusable lance-leaf shrubs use the ordinary portable model path.
    for hedge in plan.hedge_instances {
        models.push(sh3d_core::SurroundingsModelInstance {
            id: hedge.id,
            model: sh3d_core::ContentProperty("models/foliage_shrub.obj".into()),
            position_cm: hedge.position_cm,
            dimensions_cm: hedge.dimensions_cm,
            yaw_radians: hedge.yaw_radians,
        });
    }
    environment.set_surroundings_model_instances(&models).map_err(Sh3dError::Xml)?;
    home.environment = environment;
    Ok(())
}

fn furnish_first_floor(home: &mut Home, options: DesignDemoOptions) {
    for (id, role, xy, size, angle, elevation, color) in [
        (
            "dining-island",
            "marble-waterfall-island",
            [545.0, 1_285.0],
            [280.0, 130.0, 92.0],
            0.0,
            0.0,
            MARBLE,
        ),
        (
            "dining-sink",
            "island-sink",
            [460.0, 1_285.0],
            [60.0, 45.0, 12.0],
            0.0,
            80.0,
            BRASS,
        ),
        (
            "dining-table",
            "round-marble-dining-table",
            [185.0, 1_285.0],
            [180.0, 180.0, 75.0],
            0.0,
            0.0,
            MARBLE,
        ),
        (
            "dining-storage",
            "oak-marble-display-wall",
            [486.9, 1_510.0],
            [266.0, 60.0, 300.0],
            std::f32::consts::PI,
            0.0,
            OAK,
        ),
        (
            "dining-wine-screen",
            "bronze-glass-wine-display",
            [255.0, 1_000.0],
            [300.0, 35.0, 310.0],
            std::f32::consts::PI,
            0.0,
            BRASS,
        ),
        (
            "dining-wall-panelling",
            "oak-wall-panelling",
            [545.0, 1_000.0],
            [280.0, 10.0, 620.0],
            0.0,
            0.0,
            OAK,
        ),
        (
            "dining-wall-panelling-south-upper",
            "oak-upper-wall-panelling",
            [486.9, 1_498.6],
            [266.0, 10.0, 360.0],
            std::f32::consts::PI,
            300.0,
            OAK,
        ),
        (
            "dining-louver-sconce-left",
            "louver-wall-sconce",
            [620.0, 1_510.0],
            [65.0, 25.0, 280.0],
            -FRAC_PI_2,
            0.0,
            OAK,
        ),
        (
            "dining-louver-sconce-right",
            "louver-wall-sconce",
            [672.5, 1_010.0],
            [65.0, 25.0, 280.0],
            -FRAC_PI_2,
            0.0,
            OAK,
        ),
        (
            "dining-curtain-north",
            "sheer-pleated-curtain",
            [20.0, 1_025.0],
            [120.0, 30.0, 620.0],
            FRAC_PI_2,
            0.0,
            CLOTH,
        ),
        (
            "dining-curtain-south",
            "sheer-pleated-curtain",
            [20.0, 1_510.0],
            [120.0, 30.0, 620.0],
            FRAC_PI_2,
            0.0,
            CLOTH,
        ),
        (
            "dining-chain-chandelier",
            "loop-chain-chandelier",
            [545.0, 1_285.0],
            [190.0, 190.0, 460.0],
            0.0,
            200.0,
            BRASS,
        ),
        (
            "dining-crystal-chandelier",
            "round-crystal-chandelier",
            [185.0, 1_285.0],
            [135.0, 135.0, 100.0],
            0.0,
            210.0,
            BRASS,
        ),
        (
            "living-rug",
            "ivory-black-pattern-rug",
            [300.0, 690.0],
            [540.0, 500.0, 1.0],
            0.0,
            0.0,
            CLOTH,
        ),
        (
            "living-sofa",
            "curved-cream-sectional-sofa",
            [210.0, 565.0],
            [390.0, 210.0, 85.0],
            0.0,
            0.0,
            CLOTH,
        ),
        (
            "living-armchair",
            "cream-lounge-chair",
            [500.0, 575.0],
            [90.0, 95.0, 95.0],
            0.4,
            0.0,
            CLOTH,
        ),
        (
            "living-coffee-table",
            "low-marble-coffee-table",
            [280.0, 720.0],
            [120.0, 95.0, 35.0],
            0.0,
            0.0,
            MARBLE,
        ),
        (
            "living-ottoman",
            "oval-cream-ottoman",
            [290.0, 870.0],
            [150.0, 75.0, 38.0],
            0.0,
            0.0,
            CLOTH,
        ),
        (
            "living-media-wall",
            "marble-media-wall-fireplace",
            [610.0, 670.0],
            [480.0, 20.0, 290.0],
            FRAC_PI_2,
            0.0,
            MARBLE,
        ),
        (
            "living-chandelier",
            "black-arc-crystal-chandelier",
            [300.0, 650.0],
            [180.0, 120.0, 90.0],
            0.0,
            225.0,
            BRASS,
        ),
        (
            "lounge-chaise",
            "cream-chaise-longue",
            [800.0, 690.0],
            [240.0, 105.0, 90.0],
            0.0,
            0.0,
            CLOTH,
        ),
        (
            "lounge-table",
            "games-table",
            [930.0, 545.0],
            [135.0, 135.0, 75.0],
            0.0,
            0.0,
            OAK,
        ),
        (
            "lounge-display",
            "illuminated-display-cabinet",
            [1_100.0, 700.0],
            [240.0, 40.0, 280.0],
            FRAC_PI_2,
            0.0,
            OAK,
        ),
        (
            "foyer-feature",
            "veined-marble-wall-panel",
            [570.0, 1_760.0],
            [240.0, 12.0, 280.0],
            0.0,
            0.0,
            MARBLE,
        ),
        (
            "foyer-console",
            "oak-foyer-console",
            [500.0, 1_925.0],
            [260.0, 60.0, 95.0],
            0.0,
            0.0,
            OAK,
        ),
        (
            "kitchen-counter",
            "kitchen-base-cabinets",
            [1_070.0, 1_230.0],
            [380.0, 60.0, 90.0],
            0.0,
            0.0,
            OAK,
        ),
        (
            "bbq-island",
            "white-marble-barbecue-island",
            [260.0, 235.0],
            [270.0, 90.0, 100.0],
            0.0,
            0.0,
            MARBLE,
        ),
        (
            "bbq-grill",
            "stainless-barbecue-grill",
            [340.0, 60.0],
            [180.0, 65.0, 110.0],
            0.0,
            0.0,
            0xA9_AC_AE,
        ),
        (
            "bbq-wood-ceiling",
            "slatted-timber-canopy",
            [309.95, 180.0],
            [619.9, 360.0, 29.2],
            0.0,
            300.8,
            OAK,
        ),
        (
            "bbq-north-rib-finish",
            "courtyard-north-wall",
            [309.95, 9.0],
            [619.9, 2.0, 302.12256],
            0.0,
            0.0,
            0x27_27_27,
        ),
        (
            "pool-water",
            "pool-water-surface",
            [1_477.8, 325.0],
            [300.0, 650.0, 12.0],
            0.0,
            -12.0,
            0x34_91_B3,
        ),
        (
            "pool-lounger-one",
            "pool-chaise-longue",
            [1_420.0, 735.0],
            [75.0, 200.0, 45.0],
            FRAC_PI_2,
            0.0,
            CLOTH,
        ),
        (
            "pool-lounger-two",
            "pool-chaise-longue",
            [1_530.0, 735.0],
            [75.0, 200.0, 45.0],
            FRAC_PI_2,
            0.0,
            CLOTH,
        ),
        (
            "pool-umbrella",
            "cantilever-pool-umbrella",
            [1_470.0, 770.0],
            [280.0, 280.0, 260.0],
            0.0,
            0.0,
            CLOTH,
        ),
    ] {
        asset(
            home,
            &format!("design-demo-{id}"),
            role,
            FIRST_LEVEL,
            xy,
            size,
            angle,
            elevation,
            color,
        );
    }
    for i in 0..6 {
        let angle = i as f32 * std::f32::consts::TAU / 6.0;
        asset(
            home,
            &format!("design-demo-dining-chair-{i}"),
            "cream-sculptural-dining-chair",
            FIRST_LEVEL,
            [185.0 + angle.sin() * 125.0, 1_285.0 + angle.cos() * 125.0],
            [62.0, 60.0, 82.0],
            std::f32::consts::PI - angle,
            0.0,
            CLOTH,
        );
    }
    for i in 0..3 {
        asset(
            home,
            &format!("design-demo-island-stool-{i}"),
            "tan-leather-island-stool",
            FIRST_LEVEL,
            [445.0 + i as f32 * 90.0, 1_170.0],
            [55.0, 55.0, 100.0],
            0.0,
            0.0,
            0xB4_97_70,
        );
    }
    if options.dining_option == DiningOption::EnlargedVoid {
        home.furniture
            .iter_mut()
            .find(|p| p.id == "design-demo-dining-crystal-chandelier")
            .expect("crystal chandelier placeholder exists")
            .visible = false;
    }
}

fn furnish_third_floor(home: &mut Home) {
    for (id, role, xy, size, angle, elevation, color) in [
        (
            "primary-rug",
            "warm-ivory-bedroom-rug",
            [230.5, 1_253.0],
            [309.0, 374.0, 1.0],
            0.0,
            0.0,
            CLOTH,
        ),
        (
            "primary-bed",
            "cream-upholstered-king-bed",
            [119.5, 1_253.0],
            [220.0, 201.0, 95.0],
            -FRAC_PI_2,
            0.0,
            CLOTH,
        ),
        (
            "primary-bench",
            "tufted-bed-bench",
            [264.5, 1_253.0],
            [205.0, 45.0, 45.0],
            -FRAC_PI_2,
            0.0,
            CLOTH,
        ),
        (
            "primary-headboard",
            "cream-woven-headboard-panels",
            [11.0, 1_253.0],
            [400.0, 12.0, 280.0],
            -FRAC_PI_2,
            0.0,
            CLOTH,
        ),
        // Thin finish skins continue the timber onto both sidewalls. Their
        // inferred runs preserve the printed room walls and the curtain meshes.
        (
            "primary-oak-return-north",
            "oak-bedroom-return-north",
            [30.2, 1_037.975],
            [50.2, 29.95, 280.0],
            0.0,
            0.0,
            OAK,
        ),
        (
            "primary-oak-return-south",
            "oak-bedroom-return-south",
            [22.8, 1_466.725],
            [35.4, 27.35, 280.0],
            0.0,
            0.0,
            OAK,
        ),
        (
            "primary-nightstand-one",
            "oak-bedside-cabinet",
            [60.0, 1_095.0],
            [75.0, 55.0, 54.0],
            -FRAC_PI_2,
            0.0,
            OAK,
        ),
        (
            "primary-nightstand-two",
            "oak-bedside-cabinet",
            [60.0, 1_410.0],
            [75.0, 55.0, 54.0],
            -FRAC_PI_2,
            0.0,
            OAK,
        ),
        (
            "primary-bedside-lamp-north",
            "opal-bedside-table-lamp",
            [59.0, 1_104.9],
            [28.0, 28.0, 30.0],
            -FRAC_PI_2,
            54.0,
            CLOTH,
        ),
        (
            "primary-bedside-flowers-north",
            "bedside-flower-arrangement",
            [61.2112, 1_069.7323],
            [89.6733, 51.8860, 104.1000],
            -FRAC_PI_2,
            28.0,
            CLOTH,
        ),
        (
            "primary-padded-wing-north",
            "padded-bedside-wing",
            [26.0, 1_098.0],
            [90.0, 16.2, 110.0],
            -FRAC_PI_2,
            0.0,
            CLOTH,
        ),
        (
            "primary-padded-wing-south",
            "padded-bedside-wing",
            [26.0, 1_408.0],
            [90.0, 16.2, 110.0],
            -FRAC_PI_2,
            0.0,
            CLOTH,
        ),
        (
            "primary-reading-sconce-north",
            "pivoting-bedside-reading-sconce",
            [21.0, 1_135.0],
            [7.0, 8.21, 38.0],
            -FRAC_PI_2,
            116.0,
            BRASS,
        ),
        (
            "primary-reading-sconce-south",
            "pivoting-bedside-reading-sconce",
            [21.0, 1_371.0],
            [7.0, 8.21, 38.0],
            -FRAC_PI_2,
            116.0,
            BRASS,
        ),
        (
            "primary-north-linen-wall",
            "linen-bedroom-wall-and-beam",
            [247.95, 1_023.4],
            [495.9, 4.0, 330.0],
            0.0,
            0.0,
            CLOTH,
        ),
        (
            "primary-pendant-pair-south",
            "slim-bedside-pendant-pair",
            [62.0, 1_414.0],
            [29.0, 5.0, 223.25],
            -FRAC_PI_2,
            85.0,
            BRASS,
        ),
        (
            "primary-curtain-tan-west",
            "tan-pleated-curtain",
            [45.0, 1_470.0],
            [80.0, 9.12, 280.0],
            PI,
            0.0,
            CLOTH,
        ),
        (
            "primary-curtain-sheer-west",
            "bedroom-white-sheer-curtain",
            [87.0, 1_479.0],
            [55.0, 9.12, 280.0],
            PI,
            0.0,
            CLOTH,
        ),
        (
            "primary-curtain-tan-east",
            "tan-pleated-curtain",
            [450.0, 1_470.0],
            [80.0, 9.12, 280.0],
            PI,
            0.0,
            CLOTH,
        ),
        (
            "primary-curtain-sheer-east",
            "bedroom-white-sheer-curtain",
            [408.0, 1_479.0],
            [55.0, 9.12, 280.0],
            PI,
            0.0,
            CLOTH,
        ),
        (
            "primary-media-wall",
            "bedroom-marble-media-wall",
            [485.0, 1_255.0],
            [320.0, 15.0, 270.0],
            FRAC_PI_2,
            0.0,
            MARBLE,
        ),
        (
            "study-rug",
            "gray-woven-study-rug",
            [720.0, 1_220.0],
            [320.0, 470.0, 1.0],
            0.0,
            0.0,
            0xCC_C7_BB,
        ),
        (
            "study-desk",
            "rounded-marble-office-desk",
            [702.0, 1_240.5],
            [230.0, 76.0, 75.0],
            FRAC_PI_2,
            0.0,
            MARBLE,
        ),
        (
            "study-chair",
            "cream-office-chair",
            [800.0, 1_235.0],
            [65.0, 65.0, 110.0],
            FRAC_PI_2,
            0.0,
            CLOTH,
        ),
        (
            "study-armchair",
            "cream-study-lounge-chair",
            [785.0, 985.0],
            [85.0, 95.0, 105.0],
            -0.8,
            0.0,
            CLOTH,
        ),
        (
            "study-bookcase",
            "bronze-oak-marble-bookcase",
            // Inset the plan-registered footprint within its +/-5cm trace
            // uncertainty to clear the actual 10cm East/South wall solids.
            [866.6, 1_302.15],
            [356.5, 46.6, 285.0],
            FRAC_PI_2,
            0.0,
            OAK,
        ),
        (
            "her-closet-island",
            "rounded-ivory-wardrobe-island",
            [220.0, 285.0],
            [90.0, 180.0, 92.0],
            0.0,
            0.0,
            CLOTH,
        ),
        (
            "her-closet-west",
            "ivory-textured-wardrobe",
            [30.0, 275.0],
            [370.0, 60.0, 285.0],
            FRAC_PI_2,
            0.0,
            CLOTH,
        ),
        (
            "her-closet-east-one",
            "bronze-glass-wardrobe",
            [410.0, 175.0],
            [150.0, 60.0, 285.0],
            FRAC_PI_2,
            0.0,
            BRASS,
        ),
        (
            "her-closet-east-two",
            "bronze-glass-wardrobe",
            [410.0, 420.0],
            [125.0, 60.0, 285.0],
            FRAC_PI_2,
            0.0,
            BRASS,
        ),
        (
            "her-vanity",
            "ivory-closet-dressing-table",
            [95.0, 445.0],
            [130.0, 45.0, 80.0],
            0.0,
            0.0,
            CLOTH,
        ),
        (
            "his-wardrobe-north",
            "bronze-glass-wardrobe",
            [160.0, 790.0],
            [290.0, 60.0, 285.0],
            0.0,
            0.0,
            BRASS,
        ),
        (
            "his-wardrobe-south",
            "bronze-glass-wardrobe",
            [160.0, 975.0],
            [290.0, 60.0, 285.0],
            0.0,
            0.0,
            BRASS,
        ),
        (
            "bath-tub",
            "freestanding-oval-bathtub",
            [580.0, 160.0],
            [180.0, 95.0, 65.0],
            0.0,
            0.0,
            CLOTH,
        ),
        (
            "bath-vanity",
            "floating-double-marble-vanity",
            [695.0, 300.0],
            [230.0, 55.0, 65.0],
            FRAC_PI_2,
            25.0,
            MARBLE,
        ),
        (
            "bath-mirror",
            "lit-bronze-framed-vanity-mirror",
            [725.0, 300.0],
            [230.0, 6.0, 140.0],
            FRAC_PI_2,
            110.0,
            BRASS,
        ),
        (
            "bath-toilet",
            "wall-mounted-toilet",
            [815.0, 285.0],
            [50.0, 70.0, 45.0],
            FRAC_PI_2,
            0.0,
            CLOTH,
        ),
        (
            "bath-shower",
            "clear-glass-shower-screen",
            [815.0, 370.0],
            [150.0, 5.0, 280.0],
            0.0,
            0.0,
            0xBF_D2_D3,
        ),
    ] {
        asset(
            home,
            &format!("design-demo-{id}"),
            role,
            THIRD_LEVEL,
            [xy[0] + THIRD_ORIGIN[0], xy[1] + THIRD_ORIGIN[1]],
            size,
            angle,
            elevation,
            color,
        );
    }
}

#[derive(Clone, Copy)]
struct CameraSpec {
    page: u32,
    title: &'static str,
    room: &'static str,
    pos: [f32; 3],
    target: [f32; 3],
    size: [u32; 2],
    third: bool,
    option: Option<DiningOption>,
}

/// Every main reference rendering, including the portrait compositions.
/// Positions are estimated from the red plan cones; lens and eye height are inferred.
#[must_use]
pub fn reference_cameras() -> Vec<ReferenceCamera> {
    use DiningOption::{EnlargedVoid as E, ExistingVoid as V};
    let specs = [
        (
            7,
            "Foyer option 1",
            "foyer",
            [700., 1940., 160.],
            [680., 1580., 150.],
            [3840, 3840],
            false,
            Some(V),
        ),
        (
            8,
            "Dining option 1 view 1",
            "foyer",
            [850., 1671., 160.],
            [530., 1266., 145.],
            [3840, 2160],
            false,
            Some(V),
        ),
        (
            9,
            "Dining option 1 view 2",
            "foyer",
            [850., 1671., 160.],
            [530., 1266., 245.],
            [2160, 3840],
            false,
            Some(V),
        ),
        (
            10,
            "Dining option 1 view 3 light",
            "kitchen",
            [962., 1276., 160.],
            [350., 1276., 160.],
            [3840, 2160],
            false,
            Some(V),
        ),
        (
            11,
            "Dining option 1 view 3 dark",
            "kitchen",
            [962., 1276., 160.],
            [350., 1276., 160.],
            [3840, 2160],
            false,
            Some(V),
        ),
        (
            12,
            "Dining option 1 view 4",
            "dining",
            [832., 1043., 160.],
            [409., 1310., 140.],
            [3840, 2880],
            false,
            Some(V),
        ),
        (
            13,
            "Dining option 1 view 5",
            "dining",
            [179., 1040., 160.],
            [153., 1440., 140.],
            [2560, 1920],
            false,
            Some(V),
        ),
        (
            14,
            "Foyer option 2",
            "foyer",
            [700., 1940., 160.],
            [680., 1580., 150.],
            [3840, 3840],
            false,
            Some(E),
        ),
        (
            15,
            "Dining option 2 view 1",
            "foyer",
            [850., 1590., 160.],
            [632.04, 1254.60, 160.],
            [3840, 2160],
            false,
            Some(E),
        ),
        (
            16,
            "Dining option 2 view 2",
            "kitchen",
            [962., 1320., 160.],
            [567.77, 1252.30, 160.],
            [3840, 2160],
            false,
            Some(E),
        ),
        (
            17,
            "Dining option 2 view 3",
            "dining",
            [832., 1043., 160.],
            [409., 1310., 180.],
            [3840, 2880],
            false,
            Some(E),
        ),
        (
            18,
            "Dining option 2 view 4",
            "dining",
            [832., 1043., 160.],
            [409., 1310., 260.],
            [2582, 3840],
            false,
            Some(E),
        ),
        (
            19,
            "Dining view 5, heading says option 1",
            "dining",
            [434., 1035., 160.],
            [431., 1450., 160.],
            [3840, 2160],
            false,
            Some(E),
        ),
        (
            20,
            "Dining view 6, heading says option 1",
            "dining",
            [281., 1495., 160.],
            [281., 1095., 160.],
            [3840, 2160],
            false,
            Some(E),
        ),
        (
            21,
            "Dining option 2 view 7",
            "dining",
            [179., 1040., 160.],
            [153., 1440., 175.],
            [2880, 3840],
            false,
            Some(E),
        ),
        (
            22,
            "Dining option 2 view 8",
            "dining",
            [42., 1014., 160.],
            [453., 1298., 240.],
            [2160, 3840],
            false,
            Some(E),
        ),
        (
            25,
            "Living view 1",
            "living",
            [280., 960., 155.],
            [280., 550., 140.],
            [2560, 1440],
            false,
            None,
        ),
        (
            26,
            "Living view 2",
            "living",
            [550., 930., 155.],
            [230., 580., 140.],
            [2560, 1440],
            false,
            None,
        ),
        (
            27,
            "Living view 3",
            "living",
            [550., 450., 155.],
            [260., 790., 135.],
            [2560, 1440],
            false,
            None,
        ),
        (
            28,
            "Living view 4",
            "living",
            [150., 430., 155.],
            [570., 800., 145.],
            [2560, 1440],
            false,
            None,
        ),
        (
            29,
            "Living view 5",
            "living",
            [90., 550., 155.],
            [630., 760., 150.],
            [3840, 2160],
            false,
            None,
        ),
        (
            30,
            "Living view 6, camera in lounge",
            "lounge",
            [1090., 500., 155.],
            [250., 600., 140.],
            [2560, 1440],
            false,
            None,
        ),
        (
            31,
            "Courtyard view 1",
            "back-garden",
            [1_260., 163., 169.],
            [422., 163., 169.],
            [3840, 2160],
            false,
            None,
        ),
        (
            32,
            "Courtyard view 2",
            "barbecue",
            [580., 305., 160.],
            [275., 155., 140.],
            [2560, 1920],
            false,
            None,
        ),
        (
            33,
            "Courtyard view 3",
            "pool-front-deck",
            [1500., 700., 160.],
            [300., 230., 130.],
            [3840, 2160],
            false,
            None,
        ),
        (
            34,
            "Courtyard view 4",
            "pool-front-deck",
            [1466.18, -83.86, 160.],
            [1466.18, 700., 140.],
            [3840, 2161],
            false,
            None,
        ),
        (
            35,
            "Courtyard view 5",
            "pool-side-deck",
            [1295., 45., 160.],
            [1480., 590., 100.],
            [3840, 2160],
            false,
            None,
        ),
        (
            36,
            "Courtyard view 6",
            "pool-front-deck",
            [1490., 800., 160.],
            [1420., 660., 100.],
            [3840, 2160],
            false,
            None,
        ),
        (
            38,
            "Primary bedroom view 1",
            "primary-bedroom",
            [470., 1060., 155.],
            [180., 1253., 115.],
            [6168, 3470],
            true,
            None,
        ),
        (
            39,
            "Primary bedroom view 2",
            "primary-bedroom",
            [461.3347, 1259.4536, 103.8502],
            [161.3347, 1259.4536, 103.8502],
            [6050, 3403],
            true,
            None,
        ),
        (
            40,
            "Primary bedroom view 3",
            "primary-bedroom",
            [435., 1450., 155.],
            [170., 1253., 115.],
            [6112, 3438],
            true,
            None,
        ),
        (
            41,
            "Primary bedroom view 4",
            "primary-bedroom",
            [241.1, 1470., 155.],
            [241.1, 1200., 140.],
            [6121, 3443],
            true,
            None,
        ),
        (
            42,
            "Primary bedroom view 5",
            "primary-bedroom",
            [415., 1075., 190.],
            [200., 1253., 75.],
            [5243, 3932],
            true,
            None,
        ),
        (
            43,
            "Study view 1",
            "study",
            [535., 1235., 155.],
            [775., 1235., 130.],
            [6159, 3464],
            true,
            None,
        ),
        (
            44,
            "Study view 2",
            "study",
            [550., 930., 155.],
            [740., 1260., 125.],
            [5447, 4085],
            true,
            None,
        ),
        (
            45,
            "Study view 3",
            "study",
            [860., 960., 155.],
            [630., 1330., 135.],
            [6057, 3407],
            true,
            None,
        ),
        (
            46,
            "His walk-in closet view 1",
            "his-closet",
            [365., 880., 155.],
            [20., 880., 140.],
            [2531, 4500],
            true,
            None,
        ),
        (
            47,
            "His walk-in closet view 2",
            "his-closet",
            [260., 970., 155.],
            [80., 810., 135.],
            [2531, 4500],
            true,
            None,
        ),
        (
            49,
            "Her walk-in closet view 3",
            "her-closet",
            [220., 470., 155.],
            [220., 160., 135.],
            [6139, 3453],
            true,
            None,
        ),
        (
            50,
            "Her walk-in closet view 4",
            "her-closet",
            [385., 460., 155.],
            [180., 220., 130.],
            [6139, 3453],
            true,
            None,
        ),
        (
            51,
            "Her walk-in closet view 5",
            "her-closet",
            [220., 100., 155.],
            [180., 430., 140.],
            [6139, 3453],
            true,
            None,
        ),
        (
            52,
            "Her walk-in closet view 6",
            "her-closet",
            [45., 200., 155.],
            [230., 310., 135.],
            [6139, 3453],
            true,
            None,
        ),
        (
            53,
            "Her walk-in closet view 7",
            "her-closet",
            [50., 160., 155.],
            [320., 380., 135.],
            [2531, 4500],
            true,
            None,
        ),
        (
            54,
            "Her walk-in closet view 8",
            "her-closet",
            [50., 360., 155.],
            [350., 360., 135.],
            [2531, 4500],
            true,
            None,
        ),
        (
            56,
            "Bathroom view 1",
            "primary-bath",
            [470., 300., 155.],
            [725., 300., 140.],
            [6151, 3460],
            true,
            None,
        ),
        (
            57,
            "Bathroom view 2",
            "primary-bath",
            [650., 465., 155.],
            [590., 145., 110.],
            [6151, 3460],
            true,
            None,
        ),
        (
            58,
            "Bathroom view 3",
            "primary-bath",
            [490., 440., 155.],
            [675., 250., 135.],
            [6080, 3420],
            true,
            None,
        ),
        (
            59,
            "Bathroom view 4",
            "primary-bath",
            [700., 465., 155.],
            [700., 220., 145.],
            [2531, 4500],
            true,
            None,
        ),
    ];
    specs
        .into_iter()
        .map(|(page, title, room, pos, target, size, third, option)| {
            camera_from_spec(CameraSpec {
                page,
                title,
                room,
                pos,
                target,
                size,
                third,
                option,
            })
        })
        .collect()
}

fn camera_from_spec(spec: CameraSpec) -> ReferenceCamera {
    let offset = if spec.third {
        [THIRD_ORIGIN[0], THIRD_ORIGIN[1], 2.0 * FLOOR_HEIGHT_CM]
    } else {
        [0.0; 3]
    };
    let pos = std::array::from_fn::<_, 3, _>(|i| spec.pos[i] + offset[i]);
    let target = std::array::from_fn::<_, 3, _>(|i| spec.target[i] + offset[i]);
    let delta = [target[0] - pos[0], target[1] - pos[1], target[2] - pos[2]];
    let mut camera = Camera::observer();
    camera.id = format!("design-demo-camera-page-{:02}", spec.page).into();
    camera.name = Some(format!("PDF page {:02}: {}", spec.page, spec.title));
    camera.x = pos[0];
    camera.y = pos[1];
    camera.z = pos[2];
    camera.yaw = (-delta[0]).atan2(delta[1]);
    camera.pitch = (-delta[2]).atan2(delta[0].hypot(delta[1]));
    camera.field_of_view = match spec.page {
        8 => 61.2_f32,
        15 => 69.219,
        10 | 11 => 97.5,
        16 => 87.170,
        31 => 70.0,
        39 => 88.9712,
        12 | 13 | 17 | 19 | 20 => 98.0,
        // Portrait crops do not encode a lens. Keep their vertical coverage
        // comparable to the landscape views while narrowing horizontal FOV.
        18 | 21 | 22 => 60.0,
        _ => 63.0,
    }
    .to_radians();
    if spec.page == 39 {
        camera
            .set_projection_offset([0.003376, 0.075952])
            .expect("finite calibrated bedroom camera shift");
    }
    camera.time = REFERENCE_DAYTIME_MILLIS;
    camera
        .properties
        .insert("design-demo.pdf-page".into(), spec.page.to_string().into());
    camera.properties.insert(
        "design-demo.camera-status".into(),
        match spec.page {
            13 | 19 | 20 | 21 => "cone apex adjusted into dining to avoid virtual through-divider/window view; lens and eye height inferred",
            8 | 9 => "plan cone near foyer/nanny boundary, shifted 23cm west into foyer; lens and eye height inferred",
            15 | 16 => "clear physical camera calibrated against dining openings; lens and eye height inferred; visual matching remains incomplete",
            31 => "clear yard physical calibration candidate1260/163/169;70degree lens and220cm end wall inferred from photo fascia; illustrative plan cone differs; visual matching incomplete",
            34 => "paired plan cone is north of the Site boundary; bounded surroundings observer looking south; lens and eye height inferred",
            41 => "south balcony cone adjusted inside glazing, looking north; lens and eye height inferred",
            39 => "inside-room physical bench candidate; level camera and lens shift calibrated against PDF landmarks; inferred lens and eye height; visual matching remains incomplete",
            _ => "position inferred from plan cone; lens and eye height inferred",
        }.into(),
    );
    let room_id = match spec.room {
        "foyer" => "design-demo-foyer",
        "dining" => "design-demo-dining",
        "kitchen" => "design-demo-kitchen",
        "living" => "design-demo-living",
        "lounge" => "design-demo-lounge",
        "barbecue" => "design-demo-barbecue",
        "back-garden" => "design-demo-back-garden",
        "pool-front-deck" => "design-demo-pool-front-deck",
        "pool-side-deck" => "design-demo-pool-side-deck",
        "primary-bedroom" => "design-demo-primary-bedroom",
        "study" => "design-demo-study",
        "his-closet" => "design-demo-his-closet",
        "her-closet" => "design-demo-her-closet",
        "primary-bath" => "design-demo-primary-bath",
        _ => unreachable!(),
    };
    let level_id = if spec.third { THIRD_LEVEL } else { FIRST_LEVEL };
    camera
        .properties
        .insert("design-demo.camera-room".into(), room_id.into());
    camera
        .properties
        .insert("design-demo.level".into(), level_id.into());
    ReferenceCamera {
        page: spec.page,
        title: spec.title,
        room_id,
        level_id,
        dining_option: spec.option,
        target_cm: target,
        image_size: spec.size,
        camera,
    }
}

/// Stable machine-readable map used by reference comparison tools.
#[must_use]
pub fn camera_reference_map_json() -> String {
    let rows: Vec<_> = reference_cameras().into_iter().map(|r| serde_json::json!({
        "page": r.page, "camera_id": r.camera.id, "title": r.title,
        "room_id": r.room_id, "level_id": r.level_id,
        "dining_option": r.dining_option.map(DiningOption::number),
        "position_cm": [r.camera.x, r.camera.y, r.camera.z],
        "target_cm": r.target_cm, "image_size": r.image_size,
        "field_of_view_degrees": r.camera.field_of_view.to_degrees(),
        "projection_offset": r.camera.projection_offset(),
        "time_epoch_millis": r.camera.time,
        "calibration": r.camera.properties.get("design-demo.camera-status").and_then(|value| match value {
            sh3d_core::PropertyValue::String(text) => Some(text.as_str()),
            _ => None,
        }),
    })).collect();
    serde_json::to_string_pretty(&serde_json::json!({
        "source": "rust/docs/design-demo.pdf", "cameras": rows,
    })).expect("finite reference camera map") + "\n"
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::Vec2;

    fn contains(points: &[Vec2], p: Vec2) -> bool {
        let mut inside = false;
        for i in 0..points.len() {
            let a = points[i];
            let b = points[(i + 1) % points.len()];
            if (a.y > p.y) != (b.y > p.y) && p.x < (b.x - a.x) * (p.y - a.y) / (b.y - a.y) + a.x {
                inside = !inside;
            }
        }
        inside
    }

    #[test]
    fn dimensioned_plan_and_island_keep_physical_scale() {
        let home = reference_home(DesignDemoOptions::default());
        assert_eq!(home.site.as_ref().unwrap().width, 1_627.8);
        let island = home
            .furniture
            .iter()
            .find(|p| p.id == "design-demo-dining-island")
            .unwrap();
        assert_eq!((island.width, island.depth), (280.0, 130.0));
        let study = home
            .rooms
            .iter()
            .find(|r| r.id == "design-demo-study")
            .unwrap();
        assert!(((study.points[1].x - study.points[0].x) - 379.1).abs() < 0.01);
        assert!(
            home.levels
                .iter()
                .enumerate()
                .all(|(i, l)| l.elevation == i as f32 * FLOOR_HEIGHT_CM)
        );
    }

    #[test]
    fn reference_cameras_use_daylight_entering_west_glazing() {
        let home = reference_home(DesignDemoOptions::default());
        for camera in &home.stored_cameras {
            let sky = sh3d_photo::PhotoSunSky::from_home_camera(&home, camera).unwrap();
            assert!(sky.daylight, "{} must be a daytime reference", camera.id);
            assert!(sky.sun_color_rgb.min_element() > 0.0);
            assert!(
                sky.sun_direction_world.x < -0.4,
                "west sun: {:?}",
                sky.sun_direction_world
            );
            assert!(
                sky.sun_direction_world.y > 0.2,
                "sun above horizon: {:?}",
                sky.sun_direction_world
            );
        }
        let sky = sh3d_photo::PhotoSunSky::from_home_camera(&home, &home.observer_camera).unwrap();
        println!(
            "Reference afternoon sun direction={:?}, elevation={}deg, daylight={}",
            sky.sun_direction_world,
            sky.sun_elevation_radians.to_degrees(),
            sky.daylight
        );
    }

    #[test]
    fn enlarged_dining_architecture_keeps_foyer_and_kitchen_sightlines_open() {
        let home = reference_home(DesignDemoOptions::default());
        let south = home
            .walls
            .iter()
            .find(|w| w.id == "design-demo-first-dining-south")
            .unwrap();
        assert_eq!((south.x_start, south.x_end), (0.0, 619.9));
        let kitchen = home
            .walls
            .iter()
            .find(|w| w.id == "design-demo-first-kitchen-west")
            .unwrap();
        assert_eq!(kitchen.y_start, 1540.0);
        assert!(!home.furniture.iter().any(
            |p| p.id == "design-demo-kitchen-entry" || p.id == "design-demo-dining-foyer-door"
        ));
        let storage = home
            .furniture
            .iter()
            .find(|p| p.id == "design-demo-dining-storage")
            .unwrap();
        assert!((storage.width - 266.0).abs() < 0.01);
        assert!(storage.y - storage.depth / 2.0 > 1400.0);
        // The authored OBJ front is local +y. The south display faces north,
        // and its narrow return faces east into the kitchen/dining passage.
        let front = |angle: f32| Vec2::new(-angle.sin(), angle.cos());
        assert!(front(storage.angle).dot(Vec2::NEG_Y) > 0.999);
        let south_return = home
            .furniture
            .iter()
            .find(|p| p.id == "design-demo-dining-louver-sconce-left")
            .unwrap();
        assert!(front(south_return.angle).dot(Vec2::X) > 0.999);
        let north_sconce = home
            .furniture
            .iter()
            .find(|p| p.id == "design-demo-dining-louver-sconce-right")
            .unwrap();
        assert!(front(north_sconce.angle).dot(Vec2::X) > 0.999);
        assert!((north_sconce.x + north_sconce.depth / 2.0 - 685.0).abs() < 0.01);
        let north_panel = home
            .furniture
            .iter()
            .find(|p| p.id == "design-demo-dining-wall-panelling")
            .unwrap();
        assert!((north_panel.x - north_panel.width / 2.0 - 405.0).abs() < 0.01);
        assert!((north_panel.x + north_panel.width / 2.0 - 685.0).abs() < 0.01);
        let north_wall = home
            .walls
            .iter()
            .find(|w| w.id == "design-demo-first-dining-north-panel")
            .unwrap();
        assert_eq!((north_wall.x_start, north_wall.x_end), (405.0, 685.0));
        for (id, expected_front) in [
            ("design-demo-dining-wall-panelling", Vec2::Y),
            ("design-demo-dining-wall-panelling-south-upper", Vec2::NEG_Y),
        ] {
            let panel = home.furniture.iter().find(|p| p.id == id).unwrap();
            assert!(front(panel.angle).dot(expected_front) > 0.999);
        }
        let table_center = Vec2::new(185.0, 1285.0);
        for chair in home
            .furniture
            .iter()
            .filter(|p| p.id.as_str().starts_with("design-demo-dining-chair-"))
        {
            let inward = (table_center - Vec2::new(chair.x, chair.y)).normalize();
            assert!(front(chair.angle).dot(inward) > 0.999);
        }
        let wine = home
            .furniture
            .iter()
            .find(|p| p.id == "design-demo-dining-wine-screen")
            .unwrap();
        assert!(wine.x + wine.width / 2.0 <= 405.0 && wine.y < 1050.0);
        let upper_north = home.walls.iter()
            .find(|w| w.id == "design-demo-second-dining-north").unwrap();
        assert_eq!((upper_north.x_start, upper_north.x_end), (0.0, 685.0));
        for id in ["design-demo-primary-bed", "design-demo-primary-headboard",
            "design-demo-primary-nightstand-one", "design-demo-primary-nightstand-two"] {
            let piece = home.furniture.iter().find(|p| p.id == id).unwrap();
            assert!(front(piece.angle).dot(Vec2::X) > 0.999,
                "The west-wall bedroom furnishings must face east: {id}");
        }
        let page16 = home
            .stored_cameras
            .iter()
            .find(|c| c.id == "design-demo-camera-page-16")
            .unwrap();
        assert!(page16.x > 870.0 && (page16.y - 1320.0).abs() < 1.0);
        assert!(page16.yaw > FRAC_PI_2 && page16.yaw < FRAC_PI_2 + 0.2);
        assert!((page16.field_of_view.to_degrees() - 87.170).abs() < 0.001);
        for opening in home.furniture.iter().filter(|p| p.door_or_window) {
            let FurnitureKind::DoorOrWindow(data) = &opening.kind else {
                panic!("opening kind");
            };
            assert!(data.wall_cut_out_on_both_sides);
        }
    }

    #[test]
    fn dining_void_has_no_intermediate_floor_and_options_change_its_extent() {
        for dining_option in [DiningOption::ExistingVoid, DiningOption::EnlargedVoid] {
            let home = reference_home(DesignDemoOptions { dining_option });
            let void = home
                .rooms
                .iter()
                .find(|r| r.id == "design-demo-dining-high-ceiling")
                .unwrap();
            assert!(!void.floor_visible && void.ceiling_visible);
            let middle = (void.points[0] + void.points[2]) / 2.0;
            assert!(
                !home
                    .rooms
                    .iter()
                    .filter(|r| r.level_id.as_ref().is_some_and(|l| l == &SECOND_LEVEL)
                        && r.floor_visible)
                    .any(|r| contains(&r.points, middle))
            );
            let expected_width = if dining_option == DiningOption::ExistingVoid {
                359.5
            } else {
                870.0
            };
            assert!(((void.points[1].x - void.points[0].x) - expected_width).abs() < 0.01);
            let dining = home
                .rooms
                .iter()
                .find(|r| r.id == "design-demo-dining")
                .unwrap();
            assert!(!dining.ceiling_visible);
        }
    }

    #[test]
    fn reference_cameras_remain_in_plan_rooms_or_the_page34_north_observer_envelope() {
        let home = reference_home(DesignDemoOptions::default());
        let cameras = reference_cameras();
        assert_eq!(cameras.len(), 48);
        for reference in cameras {
            let room = home
                .rooms
                .iter()
                .find(|r| r.id == reference.room_id)
                .unwrap();
            if reference.page == 34 {
                // The original PDF cone apex is 83.86cm beyond the north
                // Site boundary. This one measured exception does not invent
                // a terrace Room or relax the other 47 room checks.
                assert!((1327.8..=1627.8).contains(&reference.camera.x));
                assert!((-150.0..=0.0).contains(&reference.camera.y));
                assert!((155.0..=170.0).contains(&reference.camera.z));
                assert!(reference.target_cm[1] > reference.camera.y);
            } else {
                assert!(
                    contains(&room.points, Vec2::new(reference.camera.x, reference.camera.y)),
                    "page {} camera must be inside {}", reference.page, reference.room_id
                );
            }
            assert_eq!(room.level_id.as_ref().unwrap().as_str(), reference.level_id);
            let dx = reference.target_cm[0] - reference.camera.x;
            let dy = reference.target_cm[1] - reference.camera.y;
            let direction = Vec2::new(-reference.camera.yaw.sin(), reference.camera.yaw.cos());
            assert!(direction.dot(Vec2::new(dx, dy).normalize()) > 0.9999);
        }
    }

    #[test]
    fn all_room_polygons_are_finite_non_degenerate_and_have_a_level() {
        let home = reference_home(DesignDemoOptions::default());
        for room in &home.rooms {
            assert!(room.points.len() >= 4);
            assert!(room.points.iter().all(|p| p.is_finite()));
            assert!(
                home.levels
                    .iter()
                    .any(|l| Some(&l.id) == room.level_id.as_ref())
            );
            let area = room
                .points
                .iter()
                .enumerate()
                .map(|(i, a)| a.perp_dot(room.points[(i + 1) % room.points.len()]))
                .sum::<f32>()
                .abs()
                / 2.0;
            assert!(area > 1.0, "room {} has no area", room.id);
        }
    }

    #[test]
    fn plan_canopy_and_rugs_leave_the_furnished_rooms_visible() {
        use sh3d_render::{ModelRect, PlanDisplayList, PlanDisplayOptions, PlanItemKind,
            PlanViewport, PrimitiveGeometry};

        let mut home = reference_home(DesignDemoOptions::default());
        let canopy = home.furniture.iter()
            .find(|piece| piece.id == "design-demo-bbq-wood-ceiling").unwrap();
        assert!(canopy.visible, "The courtyard roof must remain in the 3D scene");
        assert!(!canopy.plan_visible(), "An opaque roof must not cover the courtyard plan");
        let viewport = PlanViewport::new(
            ModelRect::new(Vec2::ZERO, Vec2::new(SITE_WIDTH_CM, SITE_DEPTH_CM)), 0.5);
        let options = PlanDisplayOptions { grid_visible: false, ..Default::default() };
        let top_furniture = |display: &PlanDisplayList, point: Vec2| {
            display.primitives().iter().rev().find_map(|primitive| {
                let source = primitive.source.as_ref()?;
                if source.kind != PlanItemKind::Furniture { return None; }
                let PrimitiveGeometry::Polygon { points_cm } = &primitive.geometry else {
                    return None;
                };
                contains(points_cm, point).then(|| source.id.clone())
            })
        };
        let first = PlanDisplayList::from_home(&home, viewport, &options);
        assert!(!first.primitives().iter().any(|primitive| primitive.source.as_ref()
            .is_some_and(|source| source.id == "design-demo-bbq-wood-ceiling")));
        assert_eq!(top_furniture(&first, Vec2::new(260.0, 235.0)),
            Some("design-demo-bbq-island".into()));
        assert_eq!(top_furniture(&first, Vec2::new(280.0, 720.0)),
            Some("design-demo-living-coffee-table".into()));

        home.selected_level_id = Some(THIRD_LEVEL.into());
        let third = PlanDisplayList::from_home(&home, viewport, &options);
        assert_eq!(top_furniture(&third,
            Vec2::new(119.5 + THIRD_ORIGIN[0], 1_253.0 + THIRD_ORIGIN[1])),
            Some("design-demo-primary-bed".into()));
        assert_eq!(top_furniture(&third,
            Vec2::new(702.0 + THIRD_ORIGIN[0], 1_240.5 + THIRD_ORIGIN[1])),
            Some("design-demo-study-desk".into()));
    }

    #[test]
    fn plan_layering_correction_preserves_every_3d_node_and_architecture_mesh() {
        use sh3d_scene::SceneGraph;

        let home = reference_home(DesignDemoOptions::default());
        let mut previous = home.clone();
        previous.furniture.iter_mut()
            .find(|piece| piece.id == "design-demo-bbq-wood-ceiling").unwrap()
            .set_plan_visible(true);
        // Recreate the former authoring order: each rug followed the objects
        // it overlaps. This is an actual plan paint difference, not a height edit.
        for (rug, following) in [
            ("design-demo-living-rug", "design-demo-living-media-wall"),
            ("design-demo-primary-rug", "design-demo-primary-headboard"),
            ("design-demo-study-rug", "design-demo-her-closet-island"),
        ] {
            let index = previous.furniture.iter().position(|piece| piece.id == rug).unwrap();
            let piece = previous.furniture.remove(index);
            let index = previous.furniture.iter().position(|piece| piece.id == following).unwrap();
            previous.furniture.insert(index, piece);
        }
        let after = SceneGraph::from_home(&home);
        let before = SceneGraph::from_home(&previous);
        let nodes = |graph: &SceneGraph| graph.nodes_depth_first().into_iter().map(|node| {
            let mut node = node.clone();
            node.children.clear(); // Traversal order changes; each resource does not.
            (node.key.clone(), node)
        }).collect::<BTreeMap<_, _>>();
        assert_eq!(nodes(&before), nodes(&after));
        assert_eq!(before.geometry, after.geometry);
        assert_eq!(before.camera, after.camera);
        assert_eq!(before.environment, after.environment);
        assert_eq!(previous.stored_cameras, home.stored_cameras);
    }

    #[test]
    fn portable_reference_round_trips_all_levels_and_named_cameras() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("design-demo.sh3d");
        write_home(&path, DesignDemoOptions::default()).unwrap();
        let reopened = sh3d_io::read_home(std::fs::File::open(path).unwrap())
            .unwrap()
            .home;
        assert_eq!(reopened.levels.len(), 3);
        assert_eq!(reopened.stored_cameras.len(), 48);
        let trees = reopened.environment.surroundings_vegetation_instances().unwrap();
        assert_eq!(trees.len(), 151);
        assert!(trees.iter().any(|tree| tree.id == "design-demo-west-tree-0"));
        let scenery = reopened.environment.surroundings_model_instances().unwrap();
        assert_eq!(scenery.len(), 19);
        let water = scenery.iter().find(|piece| piece.id == "design-demo-reference_south_water").unwrap();
        assert_eq!(water.position_cm[2] + water.dimensions_cm[2], -100.0);
        assert!(!reopened.furniture.iter().any(|piece| piece.id == "design-demo-reference_south_water"));
        assert!(
            reopened
                .furniture
                .iter()
                .any(|p| p.id == "design-demo-dining-island")
        );
        let canopy = reopened.furniture.iter()
            .find(|piece| piece.id == "design-demo-bbq-wood-ceiling").unwrap();
        assert!(canopy.visible && !canopy.plan_visible());
    }
}
