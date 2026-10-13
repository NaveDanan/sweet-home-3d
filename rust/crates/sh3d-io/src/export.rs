use crate::{
    DRAWING_SET_JAVA_PROPERTY, DRAWING_SET_UNREADABLE_PROPERTY, Sh3dError, TERRAIN_JAVA_PROPERTY,
    TERRAIN_UNREADABLE_PROPERTY, decode_unreadable_element,
};
use sh3d_core::{
    AspectRatio, BackgroundImage, Baseboard, CURRENT_HOME_VERSION, Camera, CameraKind, CameraLens,
    Compass, ContentProperty, DimensionLine, DrawingMode, FurnitureKind, Home, HomeEnvironment,
    HomeMaterial, HomeObject, HomePieceOfFurniture, HomePrint, HomeTexture, Label, LightSource,
    ObjectId, PaperOrientation, Polyline, PolylineArrowStyle, PolylineCapStyle, PolylineDashStyle,
    PolylineJoinStyle, PropertyValue, Room, Shelf, TextAlignment, TextStyle, Transformation, Wall,
};
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};

/// Writes the current Sweet Home 3D standalone `Home.xml` representation.
///
/// This intentionally doesn't create a `.sh3d` ZIP container or embed content.
/// Content locators already stored in the model are emitted unchanged.
pub fn write_home_xml(home: &Home) -> Result<Vec<u8>, Sh3dError> {
    write_home_xml_with_content_names(home, None)
}

pub(crate) fn write_home_xml_with_content_names(
    home: &Home,
    saved_content_names: Option<&HashMap<String, String>>,
) -> Result<Vec<u8>, Sh3dError> {
    let mut exporter = HomeXmlExporter::new(home, saved_content_names);
    exporter.write_home(home)?;
    Ok(exporter.writer.finish().into_bytes())
}

struct XmlWriter {
    output: String,
    elements: Vec<&'static str>,
    empty_element: bool,
    element_with_text: bool,
}

impl XmlWriter {
    fn new() -> Self {
        Self {
            output: "<?xml version='1.0'?>\n".to_owned(),
            elements: Vec::new(),
            empty_element: false,
            element_with_text: false,
        }
    }

    fn finish(self) -> String {
        debug_assert!(self.elements.is_empty());
        self.output
    }

    fn start(&mut self, element: &'static str) {
        if !self.elements.is_empty() {
            if self.empty_element {
                self.output.push('>');
            }
            self.indent();
        }
        self.output.push('<');
        self.output.push_str(element);
        self.elements.push(element);
        self.empty_element = true;
        self.element_with_text = false;
    }

    fn end(&mut self) {
        let element = self.elements.pop().expect("balanced XML elements");
        if self.empty_element {
            self.output.push_str("/>");
        } else {
            if !self.element_with_text {
                self.indent();
            }
            self.output.push_str("</");
            self.output.push_str(element);
            self.output.push('>');
        }
        self.empty_element = false;
        self.element_with_text = false;
    }

    fn indent(&mut self) {
        self.output.push('\n');
        for _ in 0..self.elements.len() {
            self.output.push_str("  ");
        }
    }

    fn attribute(&mut self, name: &str, value: &str) {
        self.output.push(' ');
        self.output.push_str(name);
        self.output.push_str("='");
        self.output.push_str(&escape_xml(value));
        self.output.push('\'');
    }

    fn optional_attribute(&mut self, name: &str, value: Option<&str>) {
        if let Some(value) = value {
            self.attribute(name, value);
        }
    }

    fn default_attribute(&mut self, name: &str, value: &str, default: &str) {
        if value != default {
            self.attribute(name, value);
        }
    }

    fn i32_attribute(&mut self, name: &str, value: i32) {
        self.attribute(name, &value.to_string());
    }

    fn i32_default_attribute(&mut self, name: &str, value: i32, default: i32) {
        if value != default {
            self.i32_attribute(name, value);
        }
    }

    fn i64_attribute(&mut self, name: &str, value: i64) {
        self.attribute(name, &value.to_string());
    }

    fn u32_attribute(&mut self, name: &str, value: u32) {
        self.attribute(name, &value.to_string());
    }

    fn u64_attribute(&mut self, name: &str, value: u64) {
        self.attribute(name, &value.to_string());
    }

    fn optional_u64_attribute(&mut self, name: &str, value: Option<u64>) {
        if let Some(value) = value {
            self.u64_attribute(name, value);
        }
    }

    fn float_attribute(&mut self, name: &str, value: f32) {
        self.attribute(name, &java_float_to_string(value));
    }

    fn optional_float_attribute(&mut self, name: &str, value: Option<f32>) {
        if let Some(value) = value {
            self.float_attribute(name, value);
        }
    }

    fn float_default_attribute(&mut self, name: &str, value: f32, default: f32) {
        if value != default {
            self.float_attribute(name, value);
        }
    }

    fn bool_default_attribute(&mut self, name: &str, value: bool, default: bool) {
        if value != default {
            self.attribute(name, if value { "true" } else { "false" });
        }
    }

    fn optional_color_attribute(&mut self, name: &str, value: Option<u32>) {
        if let Some(value) = value {
            self.attribute(name, &format!("{value:08X}"));
        }
    }

    fn color_attribute(&mut self, name: &str, value: u32) {
        self.optional_color_attribute(name, Some(value));
    }

    fn text(&mut self, text: &str) {
        if self.empty_element {
            self.output.push('>');
            self.empty_element = false;
            self.element_with_text = true;
        }
        self.output.push_str(&escape_xml(text));
    }
}

fn escape_xml(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('\'', "&apos;")
        .replace('"', "&quot;")
        .replace('\n', "&#10;")
}

/// Matches `Float.toString`'s notation thresholds while using Rust's shortest
/// round-tripping f32 digit sequence.
fn java_float_to_string(value: f32) -> String {
    if value.is_nan() {
        return "NaN".to_owned();
    }
    if value == f32::INFINITY {
        return "Infinity".to_owned();
    }
    if value == f32::NEG_INFINITY {
        return "-Infinity".to_owned();
    }

    let rust = format!("{value:?}");
    let (negative, unsigned) = rust
        .strip_prefix('-')
        .map_or((false, rust.as_str()), |value| (true, value));
    let (mantissa, explicit_exponent) = unsigned
        .split_once(['e', 'E'])
        .map_or((unsigned, 0), |(mantissa, exponent)| {
            (mantissa, exponent.parse::<i32>().unwrap_or_default())
        });
    let dot = mantissa.find('.').unwrap_or(mantissa.len());
    let mut digits = mantissa.replace('.', "");
    let mut decimal_position = dot as i32 + explicit_exponent;
    while digits.len() > 1 && digits.starts_with('0') {
        digits.remove(0);
        decimal_position -= 1;
    }
    while digits.len() > 1 && digits.ends_with('0') {
        digits.pop();
    }
    let exponent = decimal_position - 1;

    let mut result = if (-3..=6).contains(&exponent) {
        if decimal_position <= 0 {
            format!("0.{}{}", "0".repeat((-decimal_position) as usize), digits)
        } else if decimal_position as usize >= digits.len() {
            format!(
                "{}{}.0",
                digits,
                "0".repeat(decimal_position as usize - digits.len())
            )
        } else {
            let split = decimal_position as usize;
            format!("{}.{}", &digits[..split], &digits[split..])
        }
    } else {
        let fraction = if digits.len() == 1 { "0" } else { &digits[1..] };
        format!("{}.{}E{exponent}", &digits[..1], fraction)
    };
    if negative {
        result.insert(0, '-');
    }
    result
}

fn compact_float(value: f32) -> String {
    if value.abs() < 1E-6 {
        "0".to_owned()
    } else if (value - 1.0).abs() < 1E-6 {
        "1".to_owned()
    } else if (value + 1.0).abs() < 1E-6 {
        "-1".to_owned()
    } else {
        java_float_to_string(value)
    }
}

struct HomeXmlExporter<'a> {
    writer: XmlWriter,
    level_ids: HashSet<ObjectId>,
    wall_ids: HashSet<ObjectId>,
    saved_content_names: Option<&'a HashMap<String, String>>,
}

impl<'a> HomeXmlExporter<'a> {
    fn new(home: &Home, saved_content_names: Option<&'a HashMap<String, String>>) -> Self {
        Self {
            writer: XmlWriter::new(),
            level_ids: home.levels.iter().map(|level| level.id.clone()).collect(),
            wall_ids: home.walls.iter().map(|wall| wall.id.clone()).collect(),
            saved_content_names,
        }
    }

    fn write_home(&mut self, home: &Home) -> Result<(), Sh3dError> {
        let terrain_json = home
            .terrain
            .as_ref()
            .map(serde_json::to_string)
            .transpose()
            .map_err(|error| Sh3dError::Xml(format!("couldn't serialize terrain: {error}")))?;
        let drawing_set_json = home
            .drawing_set
            .as_ref()
            .map(serde_json::to_string)
            .transpose()
            .map_err(|error| Sh3dError::Xml(format!("couldn't serialize drawing set: {error}")))?;
        self.writer.start("home");
        self.writer
            .attribute("version", &CURRENT_HOME_VERSION.to_string());
        self.writer.optional_attribute("name", home.name.as_deref());
        self.writer.attribute(
            "camera",
            if home.active_camera == CameraKind::Observer {
                "observerCamera"
            } else {
                "topCamera"
            },
        );
        if let Some(level) = home
            .selected_level_id
            .as_ref()
            .filter(|level| self.level_ids.contains(*level))
        {
            self.writer.attribute("selectedLevel", level.as_str());
        }
        self.writer.float_attribute("wallHeight", home.wall_height);
        self.writer
            .bool_default_attribute("basePlanLocked", home.base_plan_locked, false);
        self.writer.optional_attribute(
            "furnitureSortedProperty",
            home.furniture_sorted_property_name.as_deref(),
        );
        self.writer.bool_default_attribute(
            "furnitureDescendingSorted",
            home.furniture_descending_sorted,
            false,
        );

        let mut properties = home.properties.iter().collect::<Vec<_>>();
        properties.sort_by(|(left, _), (right, _)| java_string_cmp(left, right));
        for (name, value) in properties {
            if matches!(
                name.as_str(),
                TERRAIN_UNREADABLE_PROPERTY | DRAWING_SET_UNREADABLE_PROPERTY
            ) || home.terrain.is_some() && name == TERRAIN_JAVA_PROPERTY
                || home.drawing_set.is_some() && name == DRAWING_SET_JAVA_PROPERTY
            {
                continue;
            }
            self.write_property(name, value, false);
        }
        for property in &home.furniture_visible_property_names {
            self.writer.start("furnitureVisibleProperty");
            self.writer.attribute("name", property);
            self.writer.end();
        }
        self.write_environment(&home.environment);
        if let Some(background_image) = &home.background_image {
            self.write_background_image(background_image);
        }
        if let Some(print) = &home.print {
            self.write_print(print);
        }
        if let Some(site) = &home.site {
            self.writer.start("site");
            self.writer.attribute("id", site.id.as_str());
            for (key, value) in [
                ("x", site.x),
                ("y", site.y),
                ("width", site.width),
                ("depth", site.depth),
                ("angle", site.angle),
            ] {
                self.writer.float_attribute(key, value);
            }
            self.writer
                .bool_default_attribute("visible", site.visible, true);
            self.write_properties(site);
            self.writer.end();
        }
        if let (Some(payload), Some(terrain)) = (terrain_json.as_deref(), home.terrain.as_ref()) {
            self.writer.start("terrain");
            self.writer.attribute("id", terrain.id.as_str());
            self.writer
                .u32_attribute("schemaVersion", terrain.schema_version);
            self.writer.attribute("encoding", "json");
            self.writer.text(payload);
            self.writer.end();
        } else if let Some(unreadable) = home.properties.get(TERRAIN_UNREADABLE_PROPERTY) {
            self.write_unreadable_element(
                "terrain",
                unreadable,
                "unreadable-terrain",
                sh3d_core::terrain::TERRAIN_SCHEMA_VERSION,
            );
        }
        if let (Some(payload), Some(drawing_set)) =
            (drawing_set_json.as_deref(), home.drawing_set.as_ref())
        {
            self.writer.start("drawingSet");
            self.writer.attribute("id", drawing_set.id.as_str());
            self.writer
                .u32_attribute("schemaVersion", drawing_set.schema_version);
            self.writer.attribute("encoding", "json");
            self.writer.text(payload);
            self.writer.end();
        } else if let Some(unreadable) = home.properties.get(DRAWING_SET_UNREADABLE_PROPERTY) {
            self.write_unreadable_element(
                "drawingSet",
                unreadable,
                "unreadable-drawing-set",
                sh3d_core::drawing::DRAWING_SET_SCHEMA_VERSION,
            );
        }
        self.write_compass(&home.compass);
        self.write_camera(&home.observer_camera, "observerCamera");
        self.write_camera(&home.top_camera, "topCamera");
        for camera in &home.stored_cameras {
            self.write_camera(camera, "storedCamera");
        }
        for level in &home.levels {
            self.write_level(level);
        }
        for piece in &home.furniture {
            self.write_piece(piece);
        }
        for wall in &home.walls {
            self.write_wall(wall);
        }
        for room in &home.rooms {
            self.write_room(room);
        }
        for polyline in &home.polylines {
            self.write_polyline(polyline);
        }
        for dimension_line in &home.dimension_lines {
            self.write_dimension_line(dimension_line);
        }
        for label in &home.labels {
            self.write_label(label);
        }
        self.writer.end();
        Ok(())
    }

    fn write_unreadable_element(
        &mut self,
        element: &'static str,
        unreadable: &str,
        fallback_id: &str,
        fallback_schema_version: u32,
    ) {
        self.writer.start(element);
        if let Some(envelope) = decode_unreadable_element(unreadable) {
            for (name, value) in envelope.attributes {
                self.writer.attribute(&name, &value);
            }
            self.writer.text(&envelope.text);
        } else {
            // Plain text is the pre-envelope representation and remains readable.
            self.writer.attribute("id", fallback_id);
            self.writer
                .u32_attribute("schemaVersion", fallback_schema_version);
            self.writer.attribute("encoding", "json");
            self.writer.text(unreadable);
        }
        self.writer.end();
    }

    fn write_environment(&mut self, environment: &HomeEnvironment) {
        self.writer.start("environment");
        self.writer
            .color_attribute("groundColor", environment.ground_color);
        self.writer.bool_default_attribute(
            "backgroundImageVisibleOnGround3D",
            environment.background_image_visible_on_ground_3d,
            false,
        );
        self.writer
            .color_attribute("skyColor", environment.sky_color);
        self.writer
            .color_attribute("lightColor", environment.light_color);
        self.writer
            .float_default_attribute("wallsAlpha", environment.walls_alpha, 0.0);
        self.writer.bool_default_attribute(
            "allLevelsVisible",
            environment.all_levels_visible,
            false,
        );
        self.writer.bool_default_attribute(
            "observerCameraElevationAdjusted",
            environment.observer_camera_elevation_adjusted,
            true,
        );
        self.writer
            .color_attribute("ceillingLightColor", environment.ceiling_light_color);
        self.writer.default_attribute(
            "drawingMode",
            drawing_mode_name(environment.drawing_mode),
            "FILL",
        );
        self.writer.float_default_attribute(
            "subpartSizeUnderLight",
            environment.subpart_size_under_light,
            0.0,
        );
        self.writer
            .u32_attribute("photoWidth", environment.photo_width);
        self.writer
            .u32_attribute("photoHeight", environment.photo_height);
        self.writer.attribute(
            "photoAspectRatio",
            aspect_ratio_name(environment.photo_aspect_ratio),
        );
        self.writer
            .u32_attribute("photoQuality", environment.photo_quality);
        self.writer
            .u32_attribute("videoWidth", environment.video_width);
        self.writer.attribute(
            "videoAspectRatio",
            aspect_ratio_name(environment.video_aspect_ratio),
        );
        self.writer
            .u32_attribute("videoQuality", environment.video_quality);
        self.writer.float_default_attribute(
            "videoSpeed",
            environment.video_speed,
            2_400.0 / 3_600.0,
        );
        self.writer
            .u32_attribute("videoFrameRate", environment.video_frame_rate);

        self.write_properties(environment);
        for camera in &environment.camera_path {
            self.write_camera(camera, "cameraPath");
        }
        if let Some(texture) = &environment.ground_texture {
            self.write_texture(texture, Some("groundTexture"));
        }
        if let Some(texture) = &environment.sky_texture {
            self.write_texture(texture, Some("skyTexture"));
        }
        self.writer.end();
    }

    fn write_background_image(&mut self, background: &BackgroundImage) {
        self.writer.start("backgroundImage");
        self.write_content_attribute("image", Some(&background.image));
        self.writer
            .float_attribute("scaleDistance", background.scale_distance);
        self.writer
            .float_attribute("scaleDistanceXStart", background.scale_distance_x_start);
        self.writer
            .float_attribute("scaleDistanceYStart", background.scale_distance_y_start);
        self.writer
            .float_attribute("scaleDistanceXEnd", background.scale_distance_x_end);
        self.writer
            .float_attribute("scaleDistanceYEnd", background.scale_distance_y_end);
        self.writer
            .float_default_attribute("xOrigin", background.x_origin, 0.0);
        self.writer
            .float_default_attribute("yOrigin", background.y_origin, 0.0);
        self.writer
            .bool_default_attribute("visible", background.visible, true);
        self.writer.end();
    }

    fn write_print(&mut self, print: &HomePrint) {
        self.writer.start("print");
        self.writer
            .optional_attribute("headerFormat", print.header_format.as_deref());
        self.writer
            .optional_attribute("footerFormat", print.footer_format.as_deref());
        self.writer
            .bool_default_attribute("furniturePrinted", print.furniture_printed, true);
        self.writer
            .bool_default_attribute("planPrinted", print.plan_printed, true);
        self.writer
            .bool_default_attribute("view3DPrinted", print.view_3d_printed, true);
        self.writer
            .optional_float_attribute("planScale", print.plan_scale);
        self.writer.float_attribute("paperWidth", print.paper_width);
        self.writer
            .float_attribute("paperHeight", print.paper_height);
        self.writer
            .float_attribute("paperTopMargin", print.paper_top_margin);
        self.writer
            .float_attribute("paperLeftMargin", print.paper_left_margin);
        self.writer
            .float_attribute("paperBottomMargin", print.paper_bottom_margin);
        self.writer
            .float_attribute("paperRightMargin", print.paper_right_margin);
        self.writer.attribute(
            "paperOrientation",
            paper_orientation_name(print.paper_orientation),
        );

        if let Some(level_ids) = &print.printed_level_ids {
            for level_id in level_ids
                .iter()
                .filter(|level_id| self.level_ids.contains(*level_id))
            {
                self.writer.start("printedLevel");
                self.writer.attribute("level", level_id.as_str());
                self.writer.end();
            }
        }
        self.writer.end();
    }

    fn write_compass(&mut self, compass: &Compass) {
        self.writer.start("compass");
        self.writer.float_attribute("x", compass.x);
        self.writer.float_attribute("y", compass.y);
        self.writer.float_attribute("diameter", compass.diameter);
        self.writer
            .float_attribute("northDirection", compass.north_direction);
        self.writer.float_attribute("longitude", compass.longitude);
        self.writer.float_attribute("latitude", compass.latitude);
        self.writer
            .optional_attribute("timeZone", compass.time_zone.as_deref());
        self.writer
            .bool_default_attribute("visible", compass.visible, true);
        self.write_properties(compass);
        self.writer.end();
    }

    fn write_camera(&mut self, camera: &Camera, attribute: &'static str) {
        let tag = if camera.kind == CameraKind::Observer {
            "observerCamera"
        } else {
            "camera"
        };
        self.writer.start(tag);
        self.writer.attribute("attribute", attribute);
        if !matches!(attribute, "observerCamera" | "topCamera") {
            self.writer.attribute("id", camera.id.as_str());
        }
        self.writer
            .optional_attribute("name", camera.name.as_deref());
        self.writer.attribute("lens", camera_lens_name(camera.lens));
        self.writer.float_attribute("x", camera.x);
        self.writer.float_attribute("y", camera.y);
        self.writer.float_attribute("z", camera.z);
        self.writer.float_attribute("yaw", camera.yaw);
        self.writer.float_attribute("pitch", camera.pitch);
        self.writer
            .float_attribute("fieldOfView", camera.field_of_view);
        self.writer.i64_attribute("time", camera.time);
        if camera.kind == CameraKind::Observer {
            self.writer
                .bool_default_attribute("fixedSize", camera.fixed_size, false);
        }
        self.writer
            .optional_attribute("renderer", camera.renderer.as_deref());
        self.write_properties(camera);
        self.writer.end();
    }

    fn write_level(&mut self, level: &sh3d_core::Level) {
        self.writer.start("level");
        self.writer.attribute("id", level.id.as_str());
        self.writer.attribute("name", &level.name);
        self.writer.float_attribute("elevation", level.elevation);
        self.writer
            .float_attribute("floorThickness", level.floor_thickness);
        self.writer.float_attribute("height", level.height);
        self.writer
            .i32_attribute("elevationIndex", level.elevation_index);
        self.writer
            .bool_default_attribute("visible", level.visible, true);
        self.writer
            .bool_default_attribute("viewable", level.viewable, true);
        self.write_properties(level);
        if let Some(background) = &level.background_image {
            self.write_background_image(background);
        }
        self.writer.end();
    }

    fn write_piece(&mut self, piece: &HomePieceOfFurniture) {
        let tag = match piece.kind {
            FurnitureKind::DoorOrWindow(_) => "doorOrWindow",
            FurnitureKind::Light(_) => "light",
            FurnitureKind::ShelfUnit(_) => "shelfUnit",
            FurnitureKind::Group => "furnitureGroup",
            FurnitureKind::Piece => "pieceOfFurniture",
        };
        self.writer.start(tag);
        self.writer.attribute("id", piece.id.as_str());
        self.write_level_reference(piece.level_id.as_ref());
        self.writer
            .optional_attribute("catalogId", piece.catalog_id.as_deref());
        self.writer.attribute("name", &piece.name);
        self.writer
            .optional_attribute("creator", piece.creator.as_deref());
        self.write_content_attribute("model", piece.model.as_ref());
        self.write_content_attribute("icon", piece.icon.as_ref());
        self.write_content_attribute("planIcon", piece.plan_icon.as_ref());
        self.writer.float_attribute("x", piece.x);
        self.writer.float_attribute("y", piece.y);
        self.writer
            .float_default_attribute("elevation", piece.elevation, 0.0);
        self.writer
            .float_default_attribute("angle", piece.angle, 0.0);
        self.writer
            .float_default_attribute("pitch", piece.pitch, 0.0);
        self.writer.float_default_attribute("roll", piece.roll, 0.0);
        self.writer.float_attribute("width", piece.width);
        self.writer.float_default_attribute(
            "widthInPlan",
            piece.width_in_plan.unwrap_or(piece.width),
            piece.width,
        );
        self.writer.float_attribute("depth", piece.depth);
        self.writer.float_default_attribute(
            "depthInPlan",
            piece.depth_in_plan.unwrap_or(piece.depth),
            piece.depth,
        );
        self.writer.float_attribute("height", piece.height);
        self.writer.float_default_attribute(
            "heightInPlan",
            piece.height_in_plan.unwrap_or(piece.height),
            piece.height,
        );
        let model_flags = piece
            .model_flags
            .unwrap_or_else(|| i32::from(piece.back_face_shown));
        self.writer
            .i32_default_attribute("modelFlags", model_flags, 0);
        self.writer
            .bool_default_attribute("modelMirrored", piece.model_mirrored, false);
        self.writer
            .bool_default_attribute("visible", piece.visible, true);
        self.writer.optional_color_attribute("color", piece.color);
        self.writer
            .optional_float_attribute("shininess", piece.shininess);
        let rotation = piece
            .model_rotation
            .iter()
            .map(|&value| compact_float(value))
            .collect::<Vec<_>>()
            .join(" ");
        self.writer
            .default_attribute("modelRotation", &rotation, "1 0 0 0 1 0 0 0 1");
        self.writer.bool_default_attribute(
            "modelCenteredAtOrigin",
            piece.model_centered_at_origin.unwrap_or(true),
            true,
        );
        self.writer
            .optional_u64_attribute("modelSize", piece.model_size);
        self.writer
            .optional_attribute("description", piece.description.as_deref());
        self.writer
            .optional_attribute("information", piece.information.as_deref());
        self.writer
            .optional_attribute("license", piece.license.as_deref());
        self.writer
            .bool_default_attribute("movable", piece.movable, true);
        if !matches!(piece.kind, FurnitureKind::Group) {
            if !matches!(piece.kind, FurnitureKind::DoorOrWindow(_)) {
                self.writer
                    .bool_default_attribute("doorOrWindow", piece.door_or_window, false);
                self.writer.bool_default_attribute(
                    "horizontallyRotatable",
                    piece.horizontally_rotatable,
                    true,
                );
            }
            self.writer
                .bool_default_attribute("resizable", piece.resizable, true);
            self.writer
                .bool_default_attribute("deformable", piece.deformable, true);
            self.writer
                .bool_default_attribute("texturable", piece.texturable, true);
        }
        if matches!(piece.kind, FurnitureKind::Group) {
            if !piece.children.iter().any(|child| child.price.is_some()) {
                self.writer
                    .optional_attribute("price", piece.price.as_deref());
            }
        } else {
            self.writer
                .optional_attribute("price", piece.price.as_deref());
            self.writer.optional_attribute(
                "valueAddedTaxPercentage",
                piece.value_added_tax_percentage.as_deref(),
            );
            self.writer
                .optional_attribute("currency", piece.currency.as_deref());
        }
        self.writer.optional_attribute(
            "staircaseCutOutShape",
            piece.staircase_cut_out_shape.as_deref(),
        );
        self.writer
            .float_default_attribute("dropOnTopElevation", piece.drop_on_top_elevation, 1.0);
        self.writer
            .bool_default_attribute("nameVisible", piece.name_visible, false);
        self.writer
            .float_default_attribute("nameAngle", piece.name_angle, 0.0);
        self.writer
            .float_default_attribute("nameXOffset", piece.name_x_offset, 0.0);
        self.writer
            .float_default_attribute("nameYOffset", piece.name_y_offset, 0.0);
        match &piece.kind {
            FurnitureKind::DoorOrWindow(door) => {
                self.writer
                    .float_default_attribute("wallThickness", door.wall_thickness, 1.0);
                self.writer
                    .float_default_attribute("wallDistance", door.wall_distance, 0.0);
                self.writer
                    .float_default_attribute("wallWidth", door.wall_width, 1.0);
                self.writer
                    .float_default_attribute("wallLeft", door.wall_left, 0.0);
                self.writer
                    .float_default_attribute("wallHeight", door.wall_height, 1.0);
                self.writer
                    .float_default_attribute("wallTop", door.wall_top, 0.0);
                self.writer
                    .optional_attribute("cutOutShape", door.cut_out_shape.as_deref());
                self.writer.bool_default_attribute(
                    "wallCutOutOnBothSides",
                    door.wall_cut_out_on_both_sides,
                    false,
                );
                self.writer.bool_default_attribute(
                    "widthDepthDeformable",
                    door.width_depth_deformable,
                    true,
                );
                self.writer
                    .bool_default_attribute("boundToWall", door.bound_to_wall, true);
            }
            FurnitureKind::Light(light) => {
                self.writer.float_attribute("power", light.power);
            }
            _ => {}
        }

        match &piece.kind {
            FurnitureKind::Group => {
                for child in &piece.children {
                    self.write_piece(child);
                }
            }
            FurnitureKind::Light(light) => {
                for source in &light.light_sources {
                    self.write_light_source(source);
                }
                for name in &light.light_source_material_names {
                    self.writer.start("lightSourceMaterial");
                    self.writer.attribute("name", name);
                    self.writer.end();
                }
            }
            FurnitureKind::DoorOrWindow(door) => {
                for sash in &door.sashes {
                    self.writer.start("sash");
                    self.writer.float_attribute("xAxis", sash.x_axis);
                    self.writer.float_attribute("yAxis", sash.y_axis);
                    self.writer.float_attribute("width", sash.width);
                    self.writer.float_attribute("startAngle", sash.start_angle);
                    self.writer.float_attribute("endAngle", sash.end_angle);
                    self.writer.end();
                }
            }
            FurnitureKind::ShelfUnit(shelf_unit) => {
                for shelf in shelf_unit
                    .shelves
                    .iter()
                    .filter(|shelf| shelf.elevation.is_some())
                {
                    self.write_shelf_elevation(shelf);
                }
                for shelf in shelf_unit
                    .shelves
                    .iter()
                    .filter(|shelf| shelf.elevation.is_none())
                {
                    self.write_shelf_box(shelf);
                }
            }
            FurnitureKind::Piece => {}
        }

        self.write_properties(piece);
        if let Some(style) = &piece.name_style {
            self.write_text_style(style, Some("nameStyle"));
        }
        if let Some(texture) = &piece.texture {
            self.write_texture(texture, None);
        }
        for material in &piece.materials {
            self.write_material(material);
        }
        for transformation in &piece.transformations {
            self.write_transformation(transformation);
        }
        self.writer.end();
    }

    fn write_light_source(&mut self, source: &LightSource) {
        self.writer.start("lightSource");
        self.writer.float_attribute("x", source.x);
        self.writer.float_attribute("y", source.y);
        self.writer.float_attribute("z", source.z);
        self.writer.color_attribute("color", source.color);
        self.writer
            .optional_float_attribute("diameter", source.diameter);
        self.writer.end();
    }

    fn write_shelf_elevation(&mut self, shelf: &Shelf) {
        self.writer.start("shelf");
        self.writer
            .optional_float_attribute("elevation", shelf.elevation);
        self.writer.end();
    }

    fn write_shelf_box(&mut self, shelf: &Shelf) {
        self.writer.start("shelf");
        self.writer
            .optional_float_attribute("xLower", shelf.x_lower);
        self.writer
            .optional_float_attribute("yLower", shelf.y_lower);
        self.writer
            .optional_float_attribute("zLower", shelf.z_lower);
        self.writer
            .optional_float_attribute("xUpper", shelf.x_upper);
        self.writer
            .optional_float_attribute("yUpper", shelf.y_upper);
        self.writer
            .optional_float_attribute("zUpper", shelf.z_upper);
        self.writer.end();
    }

    fn write_material(&mut self, material: &HomeMaterial) {
        self.writer.start("material");
        self.writer.attribute("name", &material.name);
        self.writer
            .optional_attribute("key", material.key.as_deref());
        self.writer
            .optional_color_attribute("color", material.color);
        self.writer
            .optional_float_attribute("shininess", material.shininess);
        if let Some(texture) = &material.texture {
            self.write_texture(texture, None);
        }
        self.writer.end();
    }

    fn write_transformation(&mut self, transformation: &Transformation) {
        self.writer.start("transformation");
        self.writer.attribute("name", &transformation.name);
        let matrix = transformation
            .matrix
            .iter()
            .map(|&value| compact_float(value))
            .collect::<Vec<_>>()
            .join(" ");
        self.writer.attribute("matrix", &matrix);
        self.writer.end();
    }

    fn write_wall(&mut self, wall: &Wall) {
        self.writer.start("wall");
        self.writer.attribute("id", wall.id.as_str());
        self.write_level_reference(wall.level_id.as_ref());
        if let Some(id) = wall
            .wall_at_start_id
            .as_ref()
            .filter(|id| self.wall_ids.contains(*id))
        {
            self.writer.attribute("wallAtStart", id.as_str());
        }
        if let Some(id) = wall
            .wall_at_end_id
            .as_ref()
            .filter(|id| self.wall_ids.contains(*id))
        {
            self.writer.attribute("wallAtEnd", id.as_str());
        }
        self.writer.float_attribute("xStart", wall.x_start);
        self.writer.float_attribute("yStart", wall.y_start);
        self.writer.float_attribute("xEnd", wall.x_end);
        self.writer.float_attribute("yEnd", wall.y_end);
        self.writer.optional_float_attribute("height", wall.height);
        self.writer
            .optional_float_attribute("heightAtEnd", wall.height_at_end);
        self.writer.float_attribute("thickness", wall.thickness);
        self.writer
            .optional_float_attribute("arcExtent", wall.arc_extent);
        self.writer
            .optional_attribute("pattern", wall.pattern.as_deref());
        self.writer
            .optional_color_attribute("topColor", wall.top_color);
        self.writer
            .optional_color_attribute("leftSideColor", wall.left_side_color);
        self.writer
            .float_default_attribute("leftSideShininess", wall.left_side_shininess, 0.0);
        self.writer
            .optional_color_attribute("rightSideColor", wall.right_side_color);
        self.writer
            .float_default_attribute("rightSideShininess", wall.right_side_shininess, 0.0);
        self.write_properties(wall);
        if let Some(texture) = &wall.left_side_texture {
            self.write_texture(texture, Some("leftSideTexture"));
        }
        if let Some(texture) = &wall.right_side_texture {
            self.write_texture(texture, Some("rightSideTexture"));
        }
        if let Some(baseboard) = &wall.left_side_baseboard {
            self.write_baseboard(baseboard, "leftSideBaseboard");
        }
        if let Some(baseboard) = &wall.right_side_baseboard {
            self.write_baseboard(baseboard, "rightSideBaseboard");
        }
        self.writer.end();
    }

    fn write_room(&mut self, room: &Room) {
        self.writer.start("room");
        self.writer.attribute("id", room.id.as_str());
        self.write_level_reference(room.level_id.as_ref());
        self.writer.optional_attribute("name", room.name.as_deref());
        self.writer
            .float_default_attribute("nameAngle", room.name_angle, 0.0);
        self.writer
            .float_default_attribute("nameXOffset", room.name_x_offset, 0.0);
        self.writer
            .float_default_attribute("nameYOffset", room.name_y_offset, -40.0);
        self.writer
            .bool_default_attribute("areaVisible", room.area_visible, false);
        self.writer
            .float_default_attribute("areaAngle", room.area_angle, 0.0);
        self.writer
            .float_default_attribute("areaXOffset", room.area_x_offset, 0.0);
        self.writer
            .float_default_attribute("areaYOffset", room.area_y_offset, 0.0);
        self.writer
            .bool_default_attribute("floorVisible", room.floor_visible, true);
        self.writer
            .optional_color_attribute("floorColor", room.floor_color);
        self.writer
            .float_default_attribute("floorShininess", room.floor_shininess, 0.0);
        self.writer
            .bool_default_attribute("ceilingVisible", room.ceiling_visible, true);
        self.writer
            .optional_color_attribute("ceilingColor", room.ceiling_color);
        self.writer
            .float_default_attribute("ceilingShininess", room.ceiling_shininess, 0.0);
        self.writer
            .bool_default_attribute("ceilingFlat", room.ceiling_flat, false);
        self.write_properties(room);
        if let Some(style) = &room.name_style {
            self.write_text_style(style, Some("nameStyle"));
        }
        if let Some(style) = &room.area_style {
            self.write_text_style(style, Some("areaStyle"));
        }
        if let Some(texture) = &room.floor_texture {
            self.write_texture(texture, Some("floorTexture"));
        }
        if let Some(texture) = &room.ceiling_texture {
            self.write_texture(texture, Some("ceilingTexture"));
        }
        for point in &room.points {
            self.write_point(point.x, point.y);
        }
        self.writer.end();
    }

    fn write_polyline(&mut self, polyline: &Polyline) {
        self.writer.start("polyline");
        self.writer.attribute("id", polyline.id.as_str());
        self.write_level_reference(polyline.level_id.as_ref());
        self.writer
            .float_default_attribute("thickness", polyline.thickness, 1.0);
        self.writer.default_attribute(
            "capStyle",
            polyline_cap_style_name(polyline.cap_style),
            "BUTT",
        );
        self.writer.default_attribute(
            "joinStyle",
            polyline_join_style_name(polyline.join_style),
            "MITER",
        );
        self.writer.default_attribute(
            "dashStyle",
            polyline_dash_style_name(polyline.dash_style),
            "SOLID",
        );
        if polyline.dash_style == PolylineDashStyle::Customized
            && let Some(pattern) = &polyline.dash_pattern
            && !pattern.is_empty()
        {
            let pattern = pattern
                .iter()
                .map(|&part| compact_float(part))
                .collect::<Vec<_>>()
                .join(" ");
            self.writer.attribute("dashPattern", &pattern);
        }
        self.writer
            .float_default_attribute("dashOffset", polyline.dash_offset, 0.0);
        self.writer.default_attribute(
            "startArrowStyle",
            polyline_arrow_style_name(polyline.start_arrow_style),
            "NONE",
        );
        self.writer.default_attribute(
            "endArrowStyle",
            polyline_arrow_style_name(polyline.end_arrow_style),
            "NONE",
        );
        self.writer
            .optional_float_attribute("elevation", polyline.elevation);
        self.writer.color_attribute("color", polyline.color);
        self.writer
            .bool_default_attribute("closedPath", polyline.closed_path, false);
        self.write_properties(polyline);
        for point in &polyline.points {
            self.write_point(point.x, point.y);
        }
        self.writer.end();
    }

    fn write_dimension_line(&mut self, line: &DimensionLine) {
        self.writer.start("dimensionLine");
        self.writer.attribute("id", line.id.as_str());
        self.write_level_reference(line.level_id.as_ref());
        self.writer.float_attribute("xStart", line.x_start);
        self.writer.float_attribute("yStart", line.y_start);
        self.writer
            .float_default_attribute("elevationStart", line.elevation_start, 0.0);
        self.writer.float_attribute("xEnd", line.x_end);
        self.writer.float_attribute("yEnd", line.y_end);
        self.writer
            .float_default_attribute("elevationEnd", line.elevation_end, 0.0);
        self.writer.float_attribute("offset", line.offset);
        self.writer
            .float_default_attribute("endMarkSize", line.end_mark_size, 10.0);
        self.writer
            .float_default_attribute("pitch", line.pitch, 0.0);
        self.writer.optional_color_attribute("color", line.color);
        self.writer
            .bool_default_attribute("visibleIn3D", line.visible_in_3d, false);
        self.write_properties(line);
        if let Some(style) = &line.length_style {
            self.write_text_style(style, Some("lengthStyle"));
        }
        self.writer.end();
    }

    fn write_label(&mut self, label: &Label) {
        self.writer.start("label");
        self.writer.attribute("id", label.id.as_str());
        self.write_level_reference(label.level_id.as_ref());
        self.writer.float_attribute("x", label.x);
        self.writer.float_attribute("y", label.y);
        self.writer
            .float_default_attribute("angle", label.angle, 0.0);
        self.writer
            .float_default_attribute("elevation", label.elevation, 0.0);
        self.writer.optional_float_attribute("pitch", label.pitch);
        self.writer.optional_color_attribute("color", label.color);
        self.writer
            .optional_color_attribute("outlineColor", label.outline_color);
        self.write_properties(label);
        if let Some(style) = &label.style {
            self.write_text_style(style, None);
        }
        self.writer.start("text");
        self.writer.text(&label.text);
        self.writer.end();
        self.writer.end();
    }

    fn write_text_style(&mut self, style: &TextStyle, attribute: Option<&str>) {
        self.writer.start("textStyle");
        self.writer.optional_attribute("attribute", attribute);
        self.writer
            .optional_attribute("fontName", style.font_name.as_deref());
        self.writer.float_attribute("fontSize", style.font_size);
        self.writer
            .bool_default_attribute("bold", style.bold, false);
        self.writer
            .bool_default_attribute("italic", style.italic, false);
        self.writer
            .default_attribute("alignment", text_alignment_name(style.alignment), "CENTER");
        self.writer.end();
    }

    fn write_baseboard(&mut self, baseboard: &Baseboard, attribute: &'static str) {
        self.writer.start("baseboard");
        self.writer.attribute("attribute", attribute);
        self.writer
            .float_attribute("thickness", baseboard.thickness);
        self.writer.float_attribute("height", baseboard.height);
        self.writer
            .optional_color_attribute("color", baseboard.color);
        if let Some(texture) = &baseboard.texture {
            self.write_texture(texture, None);
        }
        self.writer.end();
    }

    fn write_texture(&mut self, texture: &HomeTexture, attribute: Option<&str>) {
        self.writer.start("texture");
        self.writer.optional_attribute("attribute", attribute);
        self.writer.attribute("name", &texture.name);
        self.writer
            .optional_attribute("creator", texture.creator.as_deref());
        self.writer
            .optional_attribute("catalogId", texture.catalog_id.as_deref());
        self.writer.float_attribute("width", texture.width);
        self.writer.float_attribute("height", texture.height);
        self.writer
            .float_default_attribute("xOffset", texture.x_offset, 0.0);
        self.writer
            .float_default_attribute("yOffset", texture.y_offset, 0.0);
        self.writer
            .float_default_attribute("angle", texture.angle, 0.0);
        self.writer
            .float_default_attribute("scale", texture.scale, 1.0);
        self.writer
            .bool_default_attribute("fittingArea", texture.fitting_area, false);
        self.writer.bool_default_attribute(
            "leftToRightOriented",
            texture.left_to_right_oriented,
            true,
        );
        self.write_content_attribute("image", Some(&texture.image));
        self.writer.end();
    }

    fn write_properties(&mut self, object: &impl HomeObject) {
        let mut properties = object.properties().iter().collect::<Vec<_>>();
        properties.sort_by(|(left, _), (right, _)| java_string_cmp(left, right));
        for (name, value) in properties {
            match value {
                PropertyValue::String(value) => self.write_property(name, value, false),
                PropertyValue::Content(ContentProperty(value)) => {
                    let exported = self.content_name(value).to_owned();
                    self.write_property(name, &exported, true);
                }
            }
        }
    }

    fn write_property(&mut self, name: &str, value: &str, content: bool) {
        self.writer.start("property");
        self.writer.attribute("name", name);
        self.writer.attribute("value", value);
        if content {
            self.writer.attribute("type", "CONTENT");
        }
        self.writer.end();
    }

    fn write_content_attribute(&mut self, name: &str, content: Option<&ContentProperty>) {
        if let Some(content) = content {
            let exported = self.content_name(&content.0).to_owned();
            self.writer.attribute(name, &exported);
        }
    }

    fn content_name<'b>(&'b self, locator: &'b str) -> &'b str {
        self.saved_content_names
            .and_then(|names| names.get(locator))
            .map_or(locator, String::as_str)
    }

    fn write_level_reference(&mut self, level: Option<&ObjectId>) {
        if let Some(level) = level.filter(|level| self.level_ids.contains(*level)) {
            self.writer.attribute("level", level.as_str());
        }
    }

    fn write_point(&mut self, x: f32, y: f32) {
        self.writer.start("point");
        self.writer.float_attribute("x", x);
        self.writer.float_attribute("y", y);
        self.writer.end();
    }
}

fn java_string_cmp(left: &str, right: &str) -> Ordering {
    left.encode_utf16().cmp(right.encode_utf16())
}

fn camera_lens_name(value: CameraLens) -> &'static str {
    match value {
        CameraLens::Pinhole => "PINHOLE",
        CameraLens::Normal => "NORMAL",
        CameraLens::Fisheye => "FISHEYE",
        CameraLens::Spherical => "SPHERICAL",
    }
}

fn text_alignment_name(value: TextAlignment) -> &'static str {
    match value {
        TextAlignment::Left => "LEFT",
        TextAlignment::Center => "CENTER",
        TextAlignment::Right => "RIGHT",
    }
}

fn drawing_mode_name(value: DrawingMode) -> &'static str {
    match value {
        DrawingMode::Fill => "FILL",
        DrawingMode::Outline => "OUTLINE",
        DrawingMode::FillAndOutline => "FILL_AND_OUTLINE",
    }
}

fn aspect_ratio_name(value: AspectRatio) -> &'static str {
    match value {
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

fn polyline_cap_style_name(value: PolylineCapStyle) -> &'static str {
    match value {
        PolylineCapStyle::Butt => "BUTT",
        PolylineCapStyle::Square => "SQUARE",
        PolylineCapStyle::Round => "ROUND",
    }
}

fn polyline_join_style_name(value: PolylineJoinStyle) -> &'static str {
    match value {
        PolylineJoinStyle::Bevel => "BEVEL",
        PolylineJoinStyle::Miter => "MITER",
        PolylineJoinStyle::Round => "ROUND",
        PolylineJoinStyle::Curved => "CURVED",
    }
}

fn polyline_dash_style_name(value: PolylineDashStyle) -> &'static str {
    match value {
        PolylineDashStyle::Solid => "SOLID",
        PolylineDashStyle::Dot => "DOT",
        PolylineDashStyle::Dash => "DASH",
        PolylineDashStyle::DashDot => "DASH_DOT",
        PolylineDashStyle::DashDotDot => "DASH_DOT_DOT",
        PolylineDashStyle::Customized => "CUSTOMIZED",
    }
}

fn polyline_arrow_style_name(value: PolylineArrowStyle) -> &'static str {
    match value {
        PolylineArrowStyle::None => "NONE",
        PolylineArrowStyle::Delta => "DELTA",
        PolylineArrowStyle::Open => "OPEN",
        PolylineArrowStyle::Disc => "DISC",
    }
}

fn paper_orientation_name(value: PaperOrientation) -> &'static str {
    match value {
        PaperOrientation::Portrait => "PORTRAIT",
        PaperOrientation::Landscape => "LANDSCAPE",
        PaperOrientation::ReverseLandscape => "REVERSE_LANDSCAPE",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{read_home, read_home_xml};
    use std::fs::File;
    use std::io::Read;
    use std::path::{Path, PathBuf};
    use zip::ZipArchive;

    fn repository_root() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..")
    }

    #[test]
    fn xml_writer_matches_java_escaping_indentation_and_float_notation() {
        let mut writer = XmlWriter::new();
        writer.start("root");
        writer.attribute("value", "<&'\"\n");
        writer.start("number");
        writer.float_attribute("plain", 1.0);
        writer.float_attribute("large", 10_000_000.0);
        writer.float_attribute("small", 0.0001);
        writer.end();
        writer.start("text");
        writer.text("a\nb&c");
        writer.end();
        writer.end();
        assert_eq!(
            writer.finish(),
            "<?xml version='1.0'?>\n<root value='&lt;&amp;&apos;&quot;&#10;'>\n  <number plain='1.0' large='1.0E7' small='1.0E-4'/>\n  <text>a&#10;b&amp;c</text>\n</root>"
        );
        assert_eq!(compact_float(0.000_000_5), "0");
        assert_eq!(compact_float(0.999_999_5), "1");
        assert_eq!(compact_float(-1.000_000_5), "-1");
    }

    #[test]
    fn properties_use_java_utf16_sort_order() {
        let mut home = Home::new(250.0);
        home.properties
            .insert("\u{e000}".to_owned(), "bmp".to_owned());
        home.properties
            .insert("\u{10000}".to_owned(), "supplementary".to_owned());

        let xml = String::from_utf8(write_home_xml(&home).unwrap()).unwrap();
        let supplementary = xml.find("name='\u{10000}'").unwrap();
        let bmp = xml.find("name='\u{e000}'").unwrap();
        assert!(supplementary < bmp, "Java compares UTF-16 code units");
    }

    #[test]
    fn print_and_printed_levels_roundtrip_in_java_order() {
        let xml = br#"<home version='7400'>
          <print headerFormat='Header' footerFormat='' furniturePrinted='false' planScale='0.5' paperWidth='595.0' paperHeight='842.0' paperTopMargin='18.0' paperLeftMargin='19.0' paperBottomMargin='20.0' paperRightMargin='21.0' paperOrientation='REVERSE_LANDSCAPE'>
            <printedLevel level='second'/>
            <printedLevel level='missing'/>
            <printedLevel level='first'/>
          </print>
          <level id='first' name='First' elevation='0' floorThickness='10' height='250'/>
          <level id='second' name='Second' elevation='250' floorThickness='10' height='250'/>
        </home>"#;
        let first = read_home_xml(xml.as_slice()).unwrap();
        let print = first.home.print.as_ref().unwrap();
        assert_eq!(
            print.printed_level_ids.as_deref(),
            Some([ObjectId::from("second"), ObjectId::from("first")].as_slice())
        );
        assert!(!print.furniture_printed);
        assert!(print.plan_printed);
        assert!(print.view_3d_printed);
        assert_eq!(print.paper_orientation, PaperOrientation::ReverseLandscape);

        let output = write_home_xml(&first.home).unwrap();
        let output = String::from_utf8(output).unwrap();
        assert!(output.contains(
            "<print headerFormat='Header' footerFormat='' furniturePrinted='false' planScale='0.5' paperWidth='595.0' paperHeight='842.0' paperTopMargin='18.0' paperLeftMargin='19.0' paperBottomMargin='20.0' paperRightMargin='21.0' paperOrientation='REVERSE_LANDSCAPE'>\n    <printedLevel level='second'/>\n    <printedLevel level='first'/>\n  </print>"
        ));
        let second = read_home_xml(output.as_bytes()).unwrap();
        assert_eq!(second.home, first.home);
    }

    #[test]
    fn official_standalone_xml_roundtrips_through_current_exporter() {
        let path = repository_root().join(
            "sweethome3d-code-r9047-trunk/SweetHome3D/test/com/eteks/sweethome3d/junit/resources/homeTest.xml",
        );
        let input = std::fs::read(path).unwrap();
        let first = read_home_xml(input.as_slice()).unwrap();
        let output = write_home_xml(&first.home).unwrap();
        let second = read_home_xml(output.as_slice()).unwrap();
        let mut expected = first.home;
        expected.version = CURRENT_HOME_VERSION;
        assert_eq!(second.home, expected);
        assert!(second.compatibility.is_lossless_for_current_model());
    }

    #[test]
    fn user_current_fixture_is_java_canonical_when_available() {
        let path = Path::new(r"C:\Users\naved\OneDrive\Documents\our-new-home-v2.sh3d");
        if !path.exists() {
            return;
        }
        let first = read_home(File::open(path).unwrap()).unwrap();
        assert!(first.compatibility.is_lossless_for_current_model());
        let output = write_home_xml(&first.home).unwrap();
        let second = read_home_xml(output.as_slice()).unwrap();
        assert_eq!(second.home, first.home);
        assert!(second.compatibility.is_lossless_for_current_model());

        let mut archive = ZipArchive::new(File::open(path).unwrap()).unwrap();
        let mut java_xml = Vec::new();
        archive
            .by_name("Home.xml")
            .unwrap()
            .read_to_end(&mut java_xml)
            .unwrap();
        assert_eq!(output, java_xml);
    }
}
