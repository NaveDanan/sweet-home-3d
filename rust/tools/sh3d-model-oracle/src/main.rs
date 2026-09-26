use serde::Serialize;
use serde_json::Value;
use sh3d_core::{
    AspectRatio, Camera, CameraKind, CameraLens, DrawingMode, FurnitureKind, Home, HomeEnvironment,
    HomePieceOfFurniture, Level, Room, Wall,
};
use sh3d_io::{CompatibilityIssue, read_home};
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::path::PathBuf;

const SCHEMA: &str = "sweet-home-3d-java-oracle/v1";

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Document<'a> {
    schema: &'static str,
    source_kind: &'static str,
    home: HomeProjection<'a>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct HomeProjection<'a> {
    version: u64,
    name: &'a Option<String>,
    wall_height: f32,
    selected_level_id: Option<&'a str>,
    active_camera_id: &'a str,
    counts: Counts,
    top_camera: CameraProjection<'a>,
    observer_camera: CameraProjection<'a>,
    stored_cameras: Vec<CameraProjection<'a>>,
    environment: EnvironmentProjection<'a>,
    levels: Vec<LevelProjection<'a>>,
    top_level_furniture_ids: Vec<&'a str>,
    furniture: Vec<FurnitureProjection<'a>>,
    walls: Vec<WallProjection<'a>>,
    rooms: Vec<RoomProjection<'a>>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Counts {
    levels: usize,
    furniture_top_level: usize,
    furniture_recursive: usize,
    walls: usize,
    rooms: usize,
    polylines: usize,
    dimension_lines: usize,
    labels: usize,
    stored_cameras: usize,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct CameraProjection<'a> {
    id: &'a str,
    kind: &'static str,
    name: &'a Option<String>,
    x: f32,
    y: f32,
    z: f32,
    yaw: f32,
    pitch: f32,
    field_of_view: f32,
    lens: &'static str,
    renderer: &'a Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct EnvironmentProjection<'a> {
    id: &'a str,
    ground_color: i32,
    sky_color: i32,
    light_color: i32,
    ceiling_light_color: i32,
    walls_alpha: f32,
    observer_camera_elevation_adjusted: bool,
    background_image_visible_on_ground3_d: bool,
    all_levels_visible: bool,
    drawing_mode: &'static str,
    subpart_size_under_light: f32,
    photo_width: u32,
    photo_height: u32,
    photo_aspect_ratio: &'static str,
    photo_quality: u32,
    video_width: u32,
    video_height: u32,
    video_aspect_ratio: &'static str,
    video_quality: u32,
    video_speed: f32,
    video_frame_rate: u32,
    video_camera_path_ids: Vec<&'a str>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct LevelProjection<'a> {
    id: &'a str,
    name: &'a str,
    elevation: f32,
    elevation_index: i32,
    floor_thickness: f32,
    height: f32,
    visible: bool,
    viewable: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct FurnitureProjection<'a> {
    id: &'a str,
    kind: &'static str,
    parent_group_id: Option<&'a str>,
    level_id: Option<&'a str>,
    catalog_id: &'a Option<String>,
    name: &'a str,
    description: &'a Option<String>,
    creator: &'a Option<String>,
    license: &'a Option<String>,
    x: f32,
    y: f32,
    elevation: f32,
    angle: f32,
    pitch: f32,
    roll: f32,
    width: f32,
    depth: f32,
    height: f32,
    width_in_plan: f32,
    depth_in_plan: f32,
    height_in_plan: f32,
    drop_on_top_elevation: f32,
    movable: bool,
    door_or_window: bool,
    visible: bool,
    name_visible: bool,
    resizable: bool,
    deformable: bool,
    texturable: bool,
    horizontally_rotatable: bool,
    model_mirrored: bool,
    model_centered_at_origin: bool,
    back_face_shown: bool,
    model_flags: i32,
    color: Option<i32>,
    shininess: Option<f32>,
    price: &'a Option<String>,
    value_added_tax_percentage: &'a Option<String>,
    currency: &'a Option<String>,
    staircase_cut_out_shape: &'a Option<String>,
    child_ids: Vec<&'a str>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct WallProjection<'a> {
    id: &'a str,
    level_id: Option<&'a str>,
    x_start: f32,
    y_start: f32,
    x_end: f32,
    y_end: f32,
    thickness: f32,
    height: Option<f32>,
    height_at_end: Option<f32>,
    arc_extent: Option<f32>,
    wall_at_start_id: Option<&'a str>,
    wall_at_end_id: Option<&'a str>,
    left_side_color: Option<i32>,
    right_side_color: Option<i32>,
    top_color: Option<i32>,
    left_side_shininess: f32,
    right_side_shininess: f32,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct RoomProjection<'a> {
    id: &'a str,
    level_id: Option<&'a str>,
    name: &'a Option<String>,
    points: Vec<[f32; 2]>,
    name_x_offset: f32,
    name_y_offset: f32,
    name_angle: f32,
    area_visible: bool,
    area_x_offset: f32,
    area_y_offset: f32,
    area_angle: f32,
    floor_color: Option<i32>,
    floor_visible: bool,
    floor_shininess: f32,
    ceiling_color: Option<i32>,
    ceiling_visible: bool,
    ceiling_shininess: f32,
    ceiling_flat: bool,
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args_os().skip(1);
    let command = args.next().ok_or(usage())?;
    let path = args.next().map(PathBuf::from).ok_or(usage())?;
    if args.next().is_some() {
        return Err(usage().into());
    }

    let result = read_home(File::open(&path)?)?;
    let generated_ids: HashSet<&str> = result
        .compatibility
        .issues
        .iter()
        .filter_map(|issue| match issue {
            CompatibilityIssue::GeneratedId { id, .. } => Some(id.as_str()),
            _ => None,
        })
        .collect();
    let actual = serde_json::to_value(project(&result.home))?;

    match command.to_string_lossy().as_ref() {
        "dump" => println!("{}", serde_json::to_string(&actual)?),
        "compare" => {
            let expected_path = std::env::var_os("SH3D_JAVA_ORACLE_JSON")
                .map(PathBuf::from)
                .ok_or("SH3D_JAVA_ORACLE_JSON must name the Java oracle JSON file")?;
            let expected: Value = serde_json::from_reader(File::open(expected_path)?)?;
            let mut generated_id_mapping = HashMap::new();
            collect_generated_id_mappings(
                &expected,
                &actual,
                &generated_ids,
                &mut generated_id_mapping,
            );
            let mut differences = Vec::new();
            compare_values(
                "$",
                &expected,
                &actual,
                &generated_id_mapping,
                &mut differences,
            );
            if differences.is_empty() {
                println!("model-v1 parity: exact semantic match");
            } else {
                for difference in differences.iter().take(100) {
                    eprintln!("{difference}");
                }
                return Err(format!("{} model-v1 difference(s)", differences.len()).into());
            }
        }
        _ => return Err(usage().into()),
    }
    Ok(())
}

fn usage() -> &'static str {
    "usage: sh3d-model-oracle <dump|compare> <home.sh3d|home.sh3x|home.xml>"
}

fn project(home: &Home) -> Document<'_> {
    let mut furniture = Vec::new();
    project_furniture(&home.furniture, None, &mut furniture);
    let active_camera_id = match home.active_camera {
        CameraKind::Top => home.top_camera.id.as_str(),
        CameraKind::Observer => home.observer_camera.id.as_str(),
    };
    Document {
        schema: SCHEMA,
        source_kind: "file",
        home: HomeProjection {
            version: home.version,
            name: &home.name,
            wall_height: home.wall_height,
            selected_level_id: id(home.selected_level_id.as_ref()),
            active_camera_id,
            counts: Counts {
                levels: home.levels.len(),
                furniture_top_level: home.furniture.len(),
                furniture_recursive: furniture.len(),
                walls: home.walls.len(),
                rooms: home.rooms.len(),
                polylines: home.polylines.len(),
                dimension_lines: home.dimension_lines.len(),
                labels: home.labels.len(),
                stored_cameras: home.stored_cameras.len(),
            },
            top_camera: project_camera(&home.top_camera),
            observer_camera: project_camera(&home.observer_camera),
            stored_cameras: home.stored_cameras.iter().map(project_camera).collect(),
            environment: project_environment(&home.environment),
            levels: home.levels.iter().map(project_level).collect(),
            top_level_furniture_ids: home.furniture.iter().map(|p| p.id.as_str()).collect(),
            furniture,
            walls: home.walls.iter().map(project_wall).collect(),
            rooms: home.rooms.iter().map(project_room).collect(),
        },
    }
}

fn id(value: Option<&sh3d_core::ObjectId>) -> Option<&str> {
    value.map(sh3d_core::ObjectId::as_str)
}

fn project_camera(camera: &Camera) -> CameraProjection<'_> {
    CameraProjection {
        id: camera.id.as_str(),
        kind: match camera.kind {
            CameraKind::Top => "Camera",
            CameraKind::Observer => "ObserverCamera",
        },
        name: &camera.name,
        x: camera.x,
        y: camera.y,
        z: camera.z,
        yaw: camera.yaw,
        pitch: camera.pitch,
        field_of_view: camera.field_of_view,
        lens: lens_name(camera.lens),
        renderer: &camera.renderer,
    }
}

fn project_environment(environment: &HomeEnvironment) -> EnvironmentProjection<'_> {
    EnvironmentProjection {
        id: environment.id.as_str(),
        ground_color: environment.ground_color as i32,
        sky_color: environment.sky_color as i32,
        light_color: environment.light_color as i32,
        ceiling_light_color: environment.ceiling_light_color as i32,
        walls_alpha: environment.walls_alpha,
        observer_camera_elevation_adjusted: environment.observer_camera_elevation_adjusted,
        background_image_visible_on_ground3_d: environment.background_image_visible_on_ground_3d,
        all_levels_visible: environment.all_levels_visible,
        drawing_mode: drawing_mode_name(environment.drawing_mode),
        subpart_size_under_light: environment.subpart_size_under_light,
        photo_width: environment.photo_width,
        photo_height: environment.photo_height,
        photo_aspect_ratio: aspect_ratio_name(environment.photo_aspect_ratio),
        photo_quality: environment.photo_quality,
        video_width: environment.video_width,
        video_height: video_height(environment.video_width, environment.video_aspect_ratio),
        video_aspect_ratio: aspect_ratio_name(environment.video_aspect_ratio),
        video_quality: environment.video_quality,
        video_speed: environment.video_speed,
        video_frame_rate: environment.video_frame_rate,
        video_camera_path_ids: environment
            .camera_path
            .iter()
            .map(|camera| camera.id.as_str())
            .collect(),
    }
}

fn project_level(level: &Level) -> LevelProjection<'_> {
    LevelProjection {
        id: level.id.as_str(),
        name: &level.name,
        elevation: level.elevation,
        elevation_index: level.elevation_index,
        floor_thickness: level.floor_thickness,
        height: level.height,
        visible: level.visible,
        viewable: level.viewable,
    }
}

fn project_furniture<'a>(
    pieces: &'a [HomePieceOfFurniture],
    parent_group_id: Option<&'a str>,
    output: &mut Vec<FurnitureProjection<'a>>,
) {
    for piece in pieces {
        let is_group = matches!(piece.kind, FurnitureKind::Group);
        output.push(FurnitureProjection {
            id: piece.id.as_str(),
            kind: furniture_kind_name(&piece.kind),
            parent_group_id,
            level_id: id(piece.level_id.as_ref()),
            catalog_id: &piece.catalog_id,
            name: &piece.name,
            description: &piece.description,
            creator: &piece.creator,
            license: &piece.license,
            x: piece.x,
            y: piece.y,
            elevation: piece.elevation,
            angle: piece.angle,
            pitch: piece.pitch,
            roll: piece.roll,
            width: piece.width,
            depth: piece.depth,
            height: piece.height,
            width_in_plan: if is_group {
                piece.width
            } else {
                piece.width_in_plan.unwrap_or(piece.width)
            },
            depth_in_plan: if is_group {
                piece.depth
            } else {
                piece.depth_in_plan.unwrap_or(piece.depth)
            },
            height_in_plan: if is_group {
                piece.height
            } else {
                piece.height_in_plan.unwrap_or(piece.height)
            },
            drop_on_top_elevation: piece.drop_on_top_elevation,
            movable: piece.movable,
            door_or_window: piece.door_or_window,
            visible: piece.visible,
            name_visible: piece.name_visible,
            resizable: piece.resizable,
            deformable: piece.deformable,
            texturable: piece.texturable,
            horizontally_rotatable: piece.horizontally_rotatable,
            model_mirrored: piece.model_mirrored,
            model_centered_at_origin: if is_group {
                true
            } else {
                piece.model_centered_at_origin.unwrap_or_else(|| {
                    piece.model_rotation == [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0]
                })
            },
            back_face_shown: !is_group && piece.back_face_shown,
            model_flags: if is_group {
                0
            } else {
                piece
                    .model_flags
                    .unwrap_or(i32::from(piece.back_face_shown))
            },
            color: piece.color.map(|color| color as i32),
            shininess: piece.shininess,
            price: &piece.price,
            value_added_tax_percentage: &piece.value_added_tax_percentage,
            currency: &piece.currency,
            staircase_cut_out_shape: &piece.staircase_cut_out_shape,
            child_ids: piece
                .children
                .iter()
                .map(|child| child.id.as_str())
                .collect(),
        });
        if is_group {
            project_furniture(&piece.children, Some(piece.id.as_str()), output);
        }
    }
}

fn project_wall(wall: &Wall) -> WallProjection<'_> {
    WallProjection {
        id: wall.id.as_str(),
        level_id: id(wall.level_id.as_ref()),
        x_start: wall.x_start,
        y_start: wall.y_start,
        x_end: wall.x_end,
        y_end: wall.y_end,
        thickness: wall.thickness,
        height: wall.height,
        height_at_end: wall.height_at_end,
        arc_extent: wall.arc_extent,
        wall_at_start_id: id(wall.wall_at_start_id.as_ref()),
        wall_at_end_id: id(wall.wall_at_end_id.as_ref()),
        left_side_color: wall.left_side_color.map(|color| color as i32),
        right_side_color: wall.right_side_color.map(|color| color as i32),
        top_color: wall.top_color.map(|color| color as i32),
        left_side_shininess: wall.left_side_shininess,
        right_side_shininess: wall.right_side_shininess,
    }
}

fn project_room(room: &Room) -> RoomProjection<'_> {
    RoomProjection {
        id: room.id.as_str(),
        level_id: id(room.level_id.as_ref()),
        name: &room.name,
        points: room.points.iter().map(|point| [point.x, point.y]).collect(),
        name_x_offset: room.name_x_offset,
        name_y_offset: room.name_y_offset,
        name_angle: room.name_angle,
        area_visible: room.area_visible,
        area_x_offset: room.area_x_offset,
        area_y_offset: room.area_y_offset,
        area_angle: room.area_angle,
        floor_color: room.floor_color.map(|color| color as i32),
        floor_visible: room.floor_visible,
        floor_shininess: room.floor_shininess,
        ceiling_color: room.ceiling_color.map(|color| color as i32),
        ceiling_visible: room.ceiling_visible,
        ceiling_shininess: room.ceiling_shininess,
        ceiling_flat: room.ceiling_flat,
    }
}

fn furniture_kind_name(kind: &FurnitureKind) -> &'static str {
    match kind {
        FurnitureKind::Piece => "HomePieceOfFurniture",
        FurnitureKind::DoorOrWindow(_) => "HomeDoorOrWindow",
        FurnitureKind::Light(_) => "HomeLight",
        FurnitureKind::ShelfUnit(_) => "HomeShelfUnit",
        FurnitureKind::Group => "HomeFurnitureGroup",
    }
}

fn lens_name(lens: CameraLens) -> &'static str {
    match lens {
        CameraLens::Pinhole => "PINHOLE",
        CameraLens::Normal => "NORMAL",
        CameraLens::Fisheye => "FISHEYE",
        CameraLens::Spherical => "SPHERICAL",
    }
}

fn drawing_mode_name(mode: DrawingMode) -> &'static str {
    match mode {
        DrawingMode::Fill => "FILL",
        DrawingMode::Outline => "OUTLINE",
        DrawingMode::FillAndOutline => "FILL_AND_OUTLINE",
    }
}

fn aspect_ratio_name(ratio: AspectRatio) -> &'static str {
    match ratio {
        AspectRatio::FreeRatio => "FREE_RATIO",
        AspectRatio::View3dRatio => "VIEW_3D_RATIO",
        AspectRatio::Ratio4To3 => "RATIO_4_3",
        AspectRatio::Ratio3To2 => "RATIO_3_2",
        AspectRatio::Ratio16To9 => "RATIO_16_9",
        AspectRatio::Ratio2To1 => "RATIO_2_1",
        AspectRatio::Ratio24To10 => "RATIO_24_10",
        AspectRatio::SquareRatio => "SQUARE_RATIO",
    }
}

fn aspect_ratio_value(ratio: AspectRatio) -> Option<f32> {
    match ratio {
        AspectRatio::FreeRatio | AspectRatio::View3dRatio => None,
        AspectRatio::Ratio4To3 => Some(4.0 / 3.0),
        AspectRatio::Ratio3To2 => Some(1.5),
        AspectRatio::Ratio16To9 => Some(16.0 / 9.0),
        AspectRatio::Ratio2To1 => Some(2.0),
        AspectRatio::Ratio24To10 => Some(2.4),
        AspectRatio::SquareRatio => Some(1.0),
    }
}

fn video_height(width: u32, ratio: AspectRatio) -> u32 {
    let value = aspect_ratio_value(ratio).expect("Java rejects free video aspect ratios");
    ((width as f32 / value) + 0.5).floor() as u32
}

fn collect_generated_id_mappings<'a>(
    expected: &'a Value,
    actual: &'a Value,
    generated_ids: &HashSet<&str>,
    output: &mut HashMap<&'a str, &'a str>,
) {
    match (expected, actual) {
        (Value::Object(expected), Value::Object(actual)) => {
            if let (Some(expected_id), Some(actual_id)) = (
                expected.get("id").and_then(Value::as_str),
                actual.get("id").and_then(Value::as_str),
            ) && generated_ids.contains(actual_id)
            {
                output.insert(expected_id, actual_id);
            }
            for (name, expected_value) in expected {
                if let Some(actual_value) = actual.get(name) {
                    collect_generated_id_mappings(
                        expected_value,
                        actual_value,
                        generated_ids,
                        output,
                    );
                }
            }
        }
        (Value::Array(expected), Value::Array(actual)) => {
            for (expected_value, actual_value) in expected.iter().zip(actual.iter()) {
                collect_generated_id_mappings(expected_value, actual_value, generated_ids, output);
            }
        }
        _ => {}
    }
}

fn compare_values(
    path: &str,
    expected: &Value,
    actual: &Value,
    generated_id_mapping: &HashMap<&str, &str>,
    output: &mut Vec<String>,
) {
    match (expected, actual) {
        (Value::Object(expected), Value::Object(actual)) => {
            for (name, expected_value) in expected {
                let child_path = format!("{path}.{name}");
                if let Some(actual_value) = actual.get(name) {
                    compare_values(
                        &child_path,
                        expected_value,
                        actual_value,
                        generated_id_mapping,
                        output,
                    );
                } else {
                    output.push(format!("{child_path}: missing in Rust projection"));
                }
            }
            for name in actual.keys() {
                if !expected.contains_key(name) {
                    output.push(format!("{path}.{name}: unexpected Rust field"));
                }
            }
        }
        (Value::Array(expected), Value::Array(actual)) => {
            if expected.len() != actual.len() {
                output.push(format!(
                    "{path}: expected {} element(s), got {}",
                    expected.len(),
                    actual.len()
                ));
            }
            for (index, (expected_value, actual_value)) in
                expected.iter().zip(actual.iter()).enumerate()
            {
                compare_values(
                    &format!("{path}[{index}]"),
                    expected_value,
                    actual_value,
                    generated_id_mapping,
                    output,
                );
            }
        }
        (Value::Number(expected), Value::Number(actual)) => {
            let expected_f32 = expected.as_f64().map(|value| value as f32);
            let actual_f32 = actual.as_f64().map(|value| value as f32);
            let equal_as_f32 = expected_f32
                .zip(actual_f32)
                .is_some_and(|(left, right)| left.to_bits() == right.to_bits());
            if expected != actual && !equal_as_f32 {
                output.push(format!("{path}: expected {expected}, got {actual}"));
            }
        }
        (Value::String(expected), Value::String(actual))
            if generated_id_mapping.get(expected.as_str()) == Some(&actual.as_str()) => {}
        _ if expected == actual => {}
        _ => output.push(format!("{path}: expected {expected}, got {actual}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn generated_ids_are_canonicalized_but_explicit_values_are_not() {
        let expected = json!({
            "items": [{"id": "piece-java", "value": 1.0}],
            "selected": "piece-java",
            "explicit": "stable-java"
        });
        let actual = json!({
            "items": [{"id": "piece-rust", "value": 1}],
            "selected": "piece-rust",
            "explicit": "stable-rust"
        });
        let generated = HashSet::from(["piece-rust"]);
        let mut mapping = HashMap::new();
        collect_generated_id_mappings(&expected, &actual, &generated, &mut mapping);

        let mut differences = Vec::new();
        compare_values("$", &expected, &actual, &mapping, &mut differences);
        assert_eq!(
            differences,
            ["$.explicit: expected \"stable-java\", got \"stable-rust\""]
        );
    }

    #[test]
    fn float_comparison_uses_f32_bits() {
        let expected = json!(0.6666667);
        let actual = serde_json::to_value(2.0_f32 / 3.0).unwrap();
        let mut differences = Vec::new();
        compare_values(
            "$.ratio",
            &expected,
            &actual,
            &HashMap::new(),
            &mut differences,
        );
        assert!(differences.is_empty());
    }
}
