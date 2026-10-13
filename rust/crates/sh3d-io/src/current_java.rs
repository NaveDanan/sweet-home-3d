//! Current Rust-model to Java Object Serialization graph projection.
//!
//! This is intentionally separate from the legacy reader and builds the
//! identity-preserving binary `Home` graph used in dual-entry archives.

use crate::java_serialization::{
    JavaAnnotation, JavaClassData, JavaClassDesc, JavaFieldDesc, JavaNode, JavaStream,
    JavaStreamLimits, JavaValue, SC_ENUM, SC_SERIALIZABLE, SC_WRITE_METHOD, encode_java_stream,
};
use crate::{
    DRAWING_SET_JAVA_PROPERTY, DRAWING_SET_UNREADABLE_PROPERTY, Sh3dError, TERRAIN_JAVA_PROPERTY,
    TERRAIN_UNREADABLE_PROPERTY,
};
use sh3d_core::{
    AspectRatio, BackgroundImage, Baseboard, CURRENT_HOME_VERSION, Camera, CameraKind, CameraLens,
    Compass, ContentProperty, DimensionLine, DrawingMode, FurnitureKind, Home, HomeEnvironment,
    HomeMaterial, HomePieceOfFurniture, HomePrint, HomeTexture, Label, Level, LightSource,
    PaperOrientation, Polyline, PolylineArrowStyle, PolylineCapStyle, PolylineDashStyle,
    PolylineJoinStyle, PropertyValue, Room, Shelf, TextAlignment, TextStyle, Transformation, Wall,
};
use std::collections::{BTreeMap, HashMap};

const HOME_PRINT_DESC: usize = 0;
const PAPER_ORIENTATION_DESC: usize = 1;
const ENUM_DESC: usize = 2;
const FLOAT_DESC: usize = 3;
const NUMBER_DESC: usize = 4;
const LEVEL_DESC: usize = 5;
const HOME_OBJECT_DESC: usize = 6;
const CAMERA_DESC: usize = 7;
const OBSERVER_CAMERA_DESC: usize = 8;
const HOME_ENVIRONMENT_DESC: usize = 9;
const DRAWING_MODE_DESC: usize = 10;
const ARRAY_LIST_DESC: usize = 11;
const HASH_MAP_DESC: usize = 12;
const SINGLETON_MAP_DESC: usize = 13;
const HOME_DESC: usize = 14;
const COMPASS_DESC: usize = 15;
const TIME_ZONE_DESC: usize = 16;
const SIMPLE_TIME_ZONE_DESC: usize = 17;
const BACKGROUND_IMAGE_DESC: usize = 18;
const HOME_PIECE_DESC: usize = 19;
const HOME_DOOR_OR_WINDOW_DESC: usize = 20;
const HOME_LIGHT_DESC: usize = 21;
const HOME_SHELF_UNIT_DESC: usize = 22;
const HOME_FURNITURE_GROUP_DESC: usize = 23;
const WALL_DESC: usize = 24;
const ROOM_DESC: usize = 25;
const POLYLINE_DESC: usize = 26;
const DIMENSION_LINE_DESC: usize = 27;
const LABEL_DESC: usize = 28;
const HOME_TEXTURE_DESC: usize = 29;
const BASEBOARD_DESC: usize = 30;
const TEXT_STYLE_DESC: usize = 31;
const TEXT_ALIGNMENT_DESC: usize = 32;
const HOME_MATERIAL_DESC: usize = 33;
const TRANSFORMATION_DESC: usize = 34;
const SASH_DESC: usize = 35;
const LIGHT_SOURCE_DESC: usize = 36;
const BOX_BOUNDS_DESC: usize = 37;
const PATTERN_TEXTURE_DESC: usize = 38;
const URL_CONTENT_DESC: usize = 39;
const URL_DESC: usize = 40;
const INTEGER_DESC: usize = 41;
const LONG_DESC: usize = 42;
const BIG_DECIMAL_DESC: usize = 43;
const BIG_INTEGER_DESC: usize = 44;
const FLOAT_ARRAY_DESC: usize = 45;
const FLOAT_2D_ARRAY_DESC: usize = 46;
const BYTE_ARRAY_DESC: usize = 47;
const STRING_ARRAY_DESC: usize = 48;
const HOME_MATERIAL_ARRAY_DESC: usize = 49;
const TRANSFORMATION_ARRAY_DESC: usize = 50;
const SASH_ARRAY_DESC: usize = 51;
const LIGHT_SOURCE_ARRAY_DESC: usize = 52;
const BOX_BOUNDS_ARRAY_DESC: usize = 53;
const INT_ARRAY_DESC: usize = 54;

/// Encodes a complete current `Home` graph as a Java Object Serialization
/// stream readable by the original Sweet Home 3D model classes.
pub(crate) fn write_home_java_object(
    home: &Home,
    saved_content_names: Option<&HashMap<String, String>>,
) -> Result<Vec<u8>, Sh3dError> {
    let mut projector = HomeJavaProjector::new(saved_content_names);
    let root = projector.push_home(home)?;
    encode_java_stream(
        &JavaStream {
            root: JavaValue::Handle(root),
            handles: projector.handles,
        },
        JavaStreamLimits::default(),
    )
}

struct HomeJavaProjector<'a> {
    handles: Vec<JavaNode>,
    saved_content_names: Option<&'a HashMap<String, String>>,
    content_handles: HashMap<String, usize>,
    level_handles: HashMap<String, usize>,
    wall_handles: HashMap<String, usize>,
}

impl<'a> HomeJavaProjector<'a> {
    fn new(saved_content_names: Option<&'a HashMap<String, String>>) -> Self {
        Self {
            handles: descriptor_nodes(),
            saved_content_names,
            content_handles: HashMap::new(),
            level_handles: HashMap::new(),
            wall_handles: HashMap::new(),
        }
    }

    fn push_home(&mut self, home: &Home) -> Result<usize, Sh3dError> {
        let mut level_values = Vec::with_capacity(home.levels.len());
        for level in &home.levels {
            let handle = self.push_level(level)?;
            self.level_handles
                .insert(level.id.as_str().to_owned(), handle);
            level_values.push(JavaValue::Handle(handle));
        }
        let levels = self.push_array_list(level_values)?;

        let top_camera = self.push_camera(&home.top_camera)?;
        let observer_camera = self.push_camera(&home.observer_camera)?;
        let active_camera = match home.active_camera {
            CameraKind::Top => top_camera,
            CameraKind::Observer => observer_camera,
        };
        let stored_cameras = self.push_cameras(&home.stored_cameras)?;

        let ground_texture = self.optional_texture(home.environment.ground_texture.as_ref())?;
        let sky_texture = self.optional_texture(home.environment.sky_texture.as_ref())?;
        let environment =
            self.push_environment(&home.environment, ground_texture.clone(), sky_texture)?;
        let compass = self.push_compass(&home.compass)?;
        let background_image = self.optional_background_image(home.background_image.as_ref())?;
        let print = self.optional_print(home.print.as_ref())?;

        let mut furniture_values = Vec::with_capacity(home.furniture.len());
        for piece in &home.furniture {
            furniture_values.push(JavaValue::Handle(self.push_piece(piece)?));
        }
        let furniture = self.push_array_list(furniture_values)?;

        for wall in &home.walls {
            let handle = self.reserve();
            self.wall_handles
                .insert(wall.id.as_str().to_owned(), handle);
        }
        for wall in &home.walls {
            self.fill_wall(wall)?;
        }
        let walls = self.push_array_list(
            home.walls
                .iter()
                .map(|wall| {
                    JavaValue::Handle(
                        *self
                            .wall_handles
                            .get(wall.id.as_str())
                            .expect("reserved wall handle"),
                    )
                })
                .collect(),
        )?;

        let rooms = self.push_rooms(&home.rooms)?;
        let polylines = self.push_polylines(&home.polylines)?;
        let dimension_lines = self.push_dimension_lines(&home.dimension_lines)?;
        let labels = self.push_labels(&home.labels)?;
        let selected_level = self.level_value(home.selected_level_id.as_ref())?;
        let furniture_visible_property_names = self.push_string_list(
            home.furniture_visible_property_names
                .iter()
                .map(String::as_str),
        )?;
        let properties = self.push_home_properties(home)?;
        let visual_properties = self.push_hash_map(Vec::new(), false)?;
        let name = self.string(home.name.as_deref());
        let furniture_sorted_property_name =
            self.string(home.furniture_sorted_property_name.as_deref());

        let root = self.reserve();
        self.handles[root] = JavaNode::Object {
            class_desc: HOME_DESC,
            data: vec![JavaClassData {
                class_desc: HOME_DESC,
                fields: BTreeMap::from([
                    (
                        "basePlanLocked".to_owned(),
                        JavaValue::Boolean(home.base_plan_locked),
                    ),
                    (
                        "furnitureDescendingSorted".to_owned(),
                        JavaValue::Boolean(home.furniture_descending_sorted),
                    ),
                    (
                        "groundColor".to_owned(),
                        JavaValue::Int(home.environment.ground_color as i32),
                    ),
                    (
                        "lightColor".to_owned(),
                        JavaValue::Int(home.environment.light_color as i32),
                    ),
                    (
                        "skyColor".to_owned(),
                        JavaValue::Int(home.environment.sky_color as i32),
                    ),
                    (
                        "version".to_owned(),
                        JavaValue::Long(CURRENT_HOME_VERSION as i64),
                    ),
                    ("wallHeight".to_owned(), JavaValue::Float(home.wall_height)),
                    (
                        "wallsAlpha".to_owned(),
                        JavaValue::Float(home.environment.walls_alpha),
                    ),
                    ("backgroundImage".to_owned(), background_image),
                    ("camera".to_owned(), JavaValue::Handle(active_camera)),
                    ("compass".to_owned(), JavaValue::Handle(compass)),
                    (
                        "dimensionLines".to_owned(),
                        JavaValue::Handle(dimension_lines),
                    ),
                    ("environment".to_owned(), JavaValue::Handle(environment)),
                    ("furniture".to_owned(), JavaValue::Handle(furniture)),
                    ("furnitureSortedProperty".to_owned(), JavaValue::Null),
                    (
                        "furnitureSortedPropertyName".to_owned(),
                        furniture_sorted_property_name,
                    ),
                    ("furnitureVisibleProperties".to_owned(), JavaValue::Null),
                    (
                        "furnitureVisiblePropertyNames".to_owned(),
                        JavaValue::Handle(furniture_visible_property_names),
                    ),
                    (
                        "furnitureWithDoorsAndWindows".to_owned(),
                        JavaValue::Handle(furniture),
                    ),
                    (
                        "furnitureWithGroups".to_owned(),
                        JavaValue::Handle(furniture),
                    ),
                    ("groundTexture".to_owned(), ground_texture),
                    ("labels".to_owned(), JavaValue::Handle(labels)),
                    ("levels".to_owned(), JavaValue::Handle(levels)),
                    ("name".to_owned(), name),
                    (
                        "observerCamera".to_owned(),
                        JavaValue::Handle(observer_camera),
                    ),
                    ("polylines".to_owned(), JavaValue::Handle(polylines)),
                    ("print".to_owned(), print),
                    ("properties".to_owned(), JavaValue::Handle(properties)),
                    ("rooms".to_owned(), JavaValue::Handle(rooms)),
                    ("selectedLevel".to_owned(), selected_level),
                    (
                        "storedCameras".to_owned(),
                        JavaValue::Handle(stored_cameras),
                    ),
                    ("topCamera".to_owned(), JavaValue::Handle(top_camera)),
                    (
                        "visualProperties".to_owned(),
                        JavaValue::Handle(visual_properties),
                    ),
                    ("walls".to_owned(), JavaValue::Handle(walls)),
                ]),
                annotations: Vec::new(),
            }],
        };
        Ok(root)
    }

    fn reserve(&mut self) -> usize {
        let handle = self.handles.len();
        self.handles.push(JavaNode::Pending);
        handle
    }

    fn string(&mut self, value: Option<&str>) -> JavaValue {
        string_value(&mut self.handles, value)
    }

    fn push_array_list(&mut self, values: Vec<JavaValue>) -> Result<usize, Sh3dError> {
        push_array_list(&mut self.handles, values)
    }

    fn push_string_list<'b>(
        &mut self,
        values: impl IntoIterator<Item = &'b str>,
    ) -> Result<usize, Sh3dError> {
        let values = values
            .into_iter()
            .map(|value| self.string(Some(value)))
            .collect();
        self.push_array_list(values)
    }

    fn level_value(&self, id: Option<&sh3d_core::ObjectId>) -> Result<JavaValue, Sh3dError> {
        match id {
            Some(id) => self
                .level_handles
                .get(id.as_str())
                .copied()
                .map(JavaValue::Handle)
                .ok_or_else(|| {
                    Sh3dError::JavaSerialization(format!(
                        "current model references missing level {:?}",
                        id.as_str()
                    ))
                }),
            None => Ok(JavaValue::Null),
        }
    }

    fn push_home_object_data(
        &mut self,
        id: &str,
        properties: &BTreeMap<String, PropertyValue>,
    ) -> Result<JavaClassData, Sh3dError> {
        let id = self.string(Some(id));
        let properties = self.push_object_properties(properties)?;
        Ok(JavaClassData {
            class_desc: HOME_OBJECT_DESC,
            fields: BTreeMap::from([("id".to_owned(), id), ("properties".to_owned(), properties)]),
            annotations: Vec::new(),
        })
    }

    fn push_level(&mut self, level: &Level) -> Result<usize, Sh3dError> {
        let home_object = self.push_home_object_data(level.id.as_str(), &level.properties)?;
        let background_image = self.optional_background_image(level.background_image.as_ref())?;
        let name = self.string(Some(&level.name));
        let handle = self.reserve();
        self.handles[handle] = JavaNode::Object {
            class_desc: LEVEL_DESC,
            data: vec![
                home_object,
                JavaClassData {
                    class_desc: LEVEL_DESC,
                    fields: BTreeMap::from([
                        ("elevation".to_owned(), JavaValue::Float(level.elevation)),
                        (
                            "elevationIndex".to_owned(),
                            JavaValue::Int(level.elevation_index),
                        ),
                        (
                            "floorThickness".to_owned(),
                            JavaValue::Float(level.floor_thickness),
                        ),
                        ("height".to_owned(), JavaValue::Float(level.height)),
                        ("viewable".to_owned(), JavaValue::Boolean(level.viewable)),
                        ("visible".to_owned(), JavaValue::Boolean(level.visible)),
                        ("backgroundImage".to_owned(), background_image),
                        ("name".to_owned(), name),
                    ]),
                    annotations: Vec::new(),
                },
            ],
        };
        Ok(handle)
    }

    fn push_cameras(&mut self, cameras: &[Camera]) -> Result<usize, Sh3dError> {
        let mut values = Vec::with_capacity(cameras.len());
        for camera in cameras {
            values.push(JavaValue::Handle(self.push_camera(camera)?));
        }
        self.push_array_list(values)
    }

    fn push_camera(&mut self, camera: &Camera) -> Result<usize, Sh3dError> {
        let home_object = self.push_home_object_data(camera.id.as_str(), &camera.properties)?;
        let lens_name = match camera.lens {
            CameraLens::Pinhole => JavaValue::Null,
            CameraLens::Normal => self.string(Some("NORMAL")),
            CameraLens::Fisheye => self.string(Some("FISHEYE")),
            CameraLens::Spherical => self.string(Some("SPHERICAL")),
        };
        let name = self.string(camera.name.as_deref());
        let renderer = self.string(camera.renderer.as_deref());
        let class_desc = match camera.kind {
            CameraKind::Top => CAMERA_DESC,
            CameraKind::Observer => OBSERVER_CAMERA_DESC,
        };
        let mut data = vec![
            home_object,
            JavaClassData {
                class_desc: CAMERA_DESC,
                fields: BTreeMap::from([
                    (
                        "fieldOfView".to_owned(),
                        JavaValue::Float(camera.field_of_view),
                    ),
                    ("pitch".to_owned(), JavaValue::Float(camera.pitch)),
                    ("time".to_owned(), JavaValue::Long(camera.time)),
                    ("x".to_owned(), JavaValue::Float(camera.x)),
                    ("y".to_owned(), JavaValue::Float(camera.y)),
                    ("yaw".to_owned(), JavaValue::Float(camera.yaw)),
                    ("z".to_owned(), JavaValue::Float(camera.z)),
                    ("lensName".to_owned(), lens_name),
                    ("name".to_owned(), name),
                    ("renderer".to_owned(), renderer),
                ]),
                annotations: Vec::new(),
            },
        ];
        if camera.kind == CameraKind::Observer {
            data.push(JavaClassData {
                class_desc: OBSERVER_CAMERA_DESC,
                fields: BTreeMap::from([(
                    "fixedSize".to_owned(),
                    JavaValue::Boolean(camera.fixed_size),
                )]),
                annotations: Vec::new(),
            });
        }
        let handle = self.reserve();
        self.handles[handle] = JavaNode::Object { class_desc, data };
        Ok(handle)
    }

    fn push_environment(
        &mut self,
        environment: &HomeEnvironment,
        ground_texture: JavaValue,
        sky_texture: JavaValue,
    ) -> Result<usize, Sh3dError> {
        let home_object =
            self.push_home_object_data(environment.id.as_str(), &environment.properties)?;
        let drawing_mode = self.handles.len();
        self.handles.push(JavaNode::Enum {
            class_desc: DRAWING_MODE_DESC,
            constant: match environment.drawing_mode {
                DrawingMode::Fill => "FILL",
                DrawingMode::Outline => "OUTLINE",
                DrawingMode::FillAndOutline => "FILL_AND_OUTLINE",
            }
            .to_owned(),
        });
        let photo_aspect_ratio_name = if environment.photo_aspect_ratio == AspectRatio::View3dRatio
        {
            JavaValue::Null
        } else {
            self.string(Some(aspect_ratio_name(environment.photo_aspect_ratio)))
        };
        let video_aspect_ratio_name = if environment.video_aspect_ratio == AspectRatio::Ratio4To3 {
            JavaValue::Null
        } else {
            self.string(Some(aspect_ratio_name(environment.video_aspect_ratio)))
        };
        let camera_path = self.push_cameras(&environment.camera_path)?;
        let handle = self.reserve();
        self.handles[handle] = JavaNode::Object {
            class_desc: HOME_ENVIRONMENT_DESC,
            data: vec![
                home_object,
                JavaClassData {
                    class_desc: HOME_ENVIRONMENT_DESC,
                    fields: BTreeMap::from([
                        (
                            "allLevelsVisible".to_owned(),
                            JavaValue::Boolean(environment.all_levels_visible),
                        ),
                        (
                            "backgroundImageVisibleOnGround3D".to_owned(),
                            JavaValue::Boolean(environment.background_image_visible_on_ground_3d),
                        ),
                        (
                            "ceilingLightColor".to_owned(),
                            JavaValue::Int(environment.ceiling_light_color as i32),
                        ),
                        (
                            "groundColor".to_owned(),
                            JavaValue::Int(environment.ground_color as i32),
                        ),
                        (
                            "lightColor".to_owned(),
                            JavaValue::Int(environment.light_color as i32),
                        ),
                        (
                            "observerCameraElevationAdjusted".to_owned(),
                            JavaValue::Boolean(environment.observer_camera_elevation_adjusted),
                        ),
                        (
                            "photoHeight".to_owned(),
                            JavaValue::Int(java_int(environment.photo_height, "photoHeight")?),
                        ),
                        (
                            "photoQuality".to_owned(),
                            JavaValue::Int(java_int(environment.photo_quality, "photoQuality")?),
                        ),
                        (
                            "photoWidth".to_owned(),
                            JavaValue::Int(java_int(environment.photo_width, "photoWidth")?),
                        ),
                        (
                            "skyColor".to_owned(),
                            JavaValue::Int(environment.sky_color as i32),
                        ),
                        (
                            "subpartSizeUnderLight".to_owned(),
                            JavaValue::Float(environment.subpart_size_under_light),
                        ),
                        (
                            "videoFrameRate".to_owned(),
                            JavaValue::Int(java_int(
                                environment.video_frame_rate,
                                "videoFrameRate",
                            )?),
                        ),
                        (
                            "videoQuality".to_owned(),
                            JavaValue::Int(java_int(environment.video_quality, "videoQuality")?),
                        ),
                        (
                            "videoSpeed".to_owned(),
                            JavaValue::Float(environment.video_speed),
                        ),
                        (
                            "videoWidth".to_owned(),
                            JavaValue::Int(java_int(environment.video_width, "videoWidth")?),
                        ),
                        (
                            "wallsAlpha".to_owned(),
                            JavaValue::Float(environment.walls_alpha),
                        ),
                        ("cameraPath".to_owned(), JavaValue::Handle(camera_path)),
                        ("drawingMode".to_owned(), JavaValue::Handle(drawing_mode)),
                        ("groundTexture".to_owned(), ground_texture),
                        ("photoAspectRatioName".to_owned(), photo_aspect_ratio_name),
                        ("skyTexture".to_owned(), sky_texture),
                        ("videoAspectRatioName".to_owned(), video_aspect_ratio_name),
                    ]),
                    annotations: Vec::new(),
                },
            ],
        };
        Ok(handle)
    }

    fn push_compass(&mut self, compass: &Compass) -> Result<usize, Sh3dError> {
        let home_object = self.push_home_object_data(compass.id.as_str(), &compass.properties)?;
        let time_zone = match compass.time_zone.as_deref() {
            Some(id) => JavaValue::Handle(self.push_time_zone(id)?),
            None => JavaValue::Null,
        };
        let handle = self.reserve();
        self.handles[handle] = JavaNode::Object {
            class_desc: COMPASS_DESC,
            data: vec![
                home_object,
                JavaClassData {
                    class_desc: COMPASS_DESC,
                    fields: BTreeMap::from([
                        ("diameter".to_owned(), JavaValue::Float(compass.diameter)),
                        ("latitude".to_owned(), JavaValue::Float(compass.latitude)),
                        ("longitude".to_owned(), JavaValue::Float(compass.longitude)),
                        (
                            "northDirection".to_owned(),
                            JavaValue::Float(compass.north_direction),
                        ),
                        ("visible".to_owned(), JavaValue::Boolean(compass.visible)),
                        ("x".to_owned(), JavaValue::Float(compass.x)),
                        ("y".to_owned(), JavaValue::Float(compass.y)),
                        ("timeZone".to_owned(), time_zone),
                    ]),
                    annotations: Vec::new(),
                },
            ],
        };
        Ok(handle)
    }

    fn push_time_zone(&mut self, id: &str) -> Result<usize, Sh3dError> {
        let id = self.string(Some(id));
        let month_lengths = self.push_byte_array(&[31, 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31]);
        let times = self.push_int_array(&[0, 0]);
        let handle = self.reserve();
        self.handles[handle] = JavaNode::Object {
            class_desc: SIMPLE_TIME_ZONE_DESC,
            data: vec![
                JavaClassData {
                    class_desc: TIME_ZONE_DESC,
                    fields: BTreeMap::from([("ID".to_owned(), id)]),
                    annotations: Vec::new(),
                },
                JavaClassData {
                    class_desc: SIMPLE_TIME_ZONE_DESC,
                    fields: BTreeMap::from([
                        ("dstSavings".to_owned(), JavaValue::Int(3_600_000)),
                        ("endDay".to_owned(), JavaValue::Int(0)),
                        ("endDayOfWeek".to_owned(), JavaValue::Int(0)),
                        ("endMode".to_owned(), JavaValue::Int(0)),
                        ("endMonth".to_owned(), JavaValue::Int(0)),
                        ("endTime".to_owned(), JavaValue::Int(0)),
                        ("endTimeMode".to_owned(), JavaValue::Int(0)),
                        ("rawOffset".to_owned(), JavaValue::Int(0)),
                        ("serialVersionOnStream".to_owned(), JavaValue::Int(2)),
                        ("startDay".to_owned(), JavaValue::Int(0)),
                        ("startDayOfWeek".to_owned(), JavaValue::Int(0)),
                        ("startMode".to_owned(), JavaValue::Int(0)),
                        ("startMonth".to_owned(), JavaValue::Int(0)),
                        ("startTime".to_owned(), JavaValue::Int(0)),
                        ("startTimeMode".to_owned(), JavaValue::Int(0)),
                        ("startYear".to_owned(), JavaValue::Int(0)),
                        ("useDaylight".to_owned(), JavaValue::Boolean(false)),
                        ("monthLength".to_owned(), JavaValue::Handle(month_lengths)),
                    ]),
                    annotations: vec![
                        JavaAnnotation::Block(vec![0, 0, 0, 6, 0, 0, 0, 0, 0, 0]),
                        JavaAnnotation::Value(JavaValue::Handle(times)),
                    ],
                },
            ],
        };
        Ok(handle)
    }

    fn optional_background_image(
        &mut self,
        image: Option<&BackgroundImage>,
    ) -> Result<JavaValue, Sh3dError> {
        let Some(image) = image else {
            return Ok(JavaValue::Null);
        };
        let content = self.push_content(&image.image)?;
        let handle = self.reserve();
        self.handles[handle] = JavaNode::Object {
            class_desc: BACKGROUND_IMAGE_DESC,
            data: vec![JavaClassData {
                class_desc: BACKGROUND_IMAGE_DESC,
                fields: BTreeMap::from([
                    ("invisible".to_owned(), JavaValue::Boolean(!image.visible)),
                    (
                        "scaleDistance".to_owned(),
                        JavaValue::Float(image.scale_distance),
                    ),
                    (
                        "scaleDistanceXEnd".to_owned(),
                        JavaValue::Float(image.scale_distance_x_end),
                    ),
                    (
                        "scaleDistanceXStart".to_owned(),
                        JavaValue::Float(image.scale_distance_x_start),
                    ),
                    (
                        "scaleDistanceYEnd".to_owned(),
                        JavaValue::Float(image.scale_distance_y_end),
                    ),
                    (
                        "scaleDistanceYStart".to_owned(),
                        JavaValue::Float(image.scale_distance_y_start),
                    ),
                    ("xOrigin".to_owned(), JavaValue::Float(image.x_origin)),
                    ("yOrigin".to_owned(), JavaValue::Float(image.y_origin)),
                    ("image".to_owned(), content),
                ]),
                annotations: Vec::new(),
            }],
        };
        Ok(JavaValue::Handle(handle))
    }

    fn optional_print(&mut self, print: Option<&HomePrint>) -> Result<JavaValue, Sh3dError> {
        let Some(print) = print else {
            return Ok(JavaValue::Null);
        };
        let orientation = self.handles.len();
        self.handles.push(JavaNode::Enum {
            class_desc: PAPER_ORIENTATION_DESC,
            constant: match print.paper_orientation {
                PaperOrientation::Portrait => "PORTRAIT",
                PaperOrientation::Landscape => "LANDSCAPE",
                PaperOrientation::ReverseLandscape => "REVERSE_LANDSCAPE",
            }
            .to_owned(),
        });
        let footer = self.string(print.footer_format.as_deref());
        let header = self.string(print.header_format.as_deref());
        let plan_scale = self.optional_float(print.plan_scale);
        let printed_levels = match &print.printed_level_ids {
            Some(ids) => {
                let mut values = Vec::with_capacity(ids.len());
                for id in ids {
                    values.push(self.level_value(Some(id))?);
                }
                JavaValue::Handle(self.push_array_list(values)?)
            }
            None => JavaValue::Null,
        };
        let handle = self.reserve();
        self.handles[handle] = JavaNode::Object {
            class_desc: HOME_PRINT_DESC,
            data: vec![JavaClassData {
                class_desc: HOME_PRINT_DESC,
                fields: BTreeMap::from([
                    (
                        "furniturePrinted".to_owned(),
                        JavaValue::Boolean(print.furniture_printed),
                    ),
                    (
                        "paperBottomMargin".to_owned(),
                        JavaValue::Float(print.paper_bottom_margin),
                    ),
                    (
                        "paperHeight".to_owned(),
                        JavaValue::Float(print.paper_height),
                    ),
                    (
                        "paperLeftMargin".to_owned(),
                        JavaValue::Float(print.paper_left_margin),
                    ),
                    (
                        "paperRightMargin".to_owned(),
                        JavaValue::Float(print.paper_right_margin),
                    ),
                    (
                        "paperTopMargin".to_owned(),
                        JavaValue::Float(print.paper_top_margin),
                    ),
                    ("paperWidth".to_owned(), JavaValue::Float(print.paper_width)),
                    (
                        "planPrinted".to_owned(),
                        JavaValue::Boolean(print.plan_printed),
                    ),
                    (
                        "view3DPrinted".to_owned(),
                        JavaValue::Boolean(print.view_3d_printed),
                    ),
                    ("footerFormat".to_owned(), footer),
                    ("headerFormat".to_owned(), header),
                    (
                        "paperOrientation".to_owned(),
                        JavaValue::Handle(orientation),
                    ),
                    ("planScale".to_owned(), plan_scale),
                    ("printedLevels".to_owned(), printed_levels),
                ]),
                annotations: Vec::new(),
            }],
        };
        Ok(JavaValue::Handle(handle))
    }

    fn push_piece(&mut self, piece: &HomePieceOfFurniture) -> Result<usize, Sh3dError> {
        let home_object = self.push_home_object_data(piece.id.as_str(), &piece.properties)?;
        let catalog_id = self.string(piece.catalog_id.as_deref());
        let color = self.optional_integer(piece.color);
        let creator = self.string(piece.creator.as_deref());
        let currency = self.string(piece.currency.as_deref());
        let description = self.string(piece.description.as_deref());
        let icon = self.optional_content(piece.icon.as_ref())?;
        let information = self.string(piece.information.as_deref());
        let level = self.level_value(piece.level_id.as_ref())?;
        let license = self.string(piece.license.as_deref());
        let model = self.optional_content(piece.model.as_ref())?;
        let model_materials = self.push_material_array(&piece.materials)?;
        let model_rotation = self.push_matrix(&piece.model_rotation)?;
        let model_size = self.optional_long(piece.model_size)?;
        let model_transformations = self.push_transformation_array(&piece.transformations)?;
        let name = self.string(Some(&piece.name));
        let name_style = self.optional_text_style(piece.name_style.as_ref())?;
        let plan_icon = self.optional_content(piece.plan_icon.as_ref())?;
        let price = self.optional_big_decimal(piece.price.as_deref())?;
        let shininess = self.optional_float(piece.shininess);
        let staircase_cut_out_shape = self.string(piece.staircase_cut_out_shape.as_deref());
        let texture = self.optional_texture(piece.texture.as_ref())?;
        let value_added_tax_percentage =
            self.optional_big_decimal(piece.value_added_tax_percentage.as_deref())?;
        let class_desc = match piece.kind {
            FurnitureKind::Piece => HOME_PIECE_DESC,
            FurnitureKind::DoorOrWindow(_) => HOME_DOOR_OR_WINDOW_DESC,
            FurnitureKind::Light(_) => HOME_LIGHT_DESC,
            FurnitureKind::ShelfUnit(_) => HOME_SHELF_UNIT_DESC,
            FurnitureKind::Group => HOME_FURNITURE_GROUP_DESC,
        };
        let mut data = vec![
            home_object,
            JavaClassData {
                class_desc: HOME_PIECE_DESC,
                fields: BTreeMap::from([
                    ("angle".to_owned(), JavaValue::Float(piece.angle)),
                    (
                        "backFaceShown".to_owned(),
                        JavaValue::Boolean(piece.back_face_shown),
                    ),
                    (
                        "deformable".to_owned(),
                        JavaValue::Boolean(piece.deformable),
                    ),
                    ("depth".to_owned(), JavaValue::Float(piece.depth)),
                    (
                        "depthInPlan".to_owned(),
                        JavaValue::Float(piece.depth_in_plan.unwrap_or(piece.depth)),
                    ),
                    (
                        "doorOrWindow".to_owned(),
                        JavaValue::Boolean(
                            piece.door_or_window
                                || matches!(piece.kind, FurnitureKind::DoorOrWindow(_)),
                        ),
                    ),
                    (
                        "dropOnTopElevation".to_owned(),
                        JavaValue::Float(piece.drop_on_top_elevation),
                    ),
                    ("elevation".to_owned(), JavaValue::Float(piece.elevation)),
                    ("height".to_owned(), JavaValue::Float(piece.height)),
                    (
                        "heightInPlan".to_owned(),
                        JavaValue::Float(piece.height_in_plan.unwrap_or(piece.height)),
                    ),
                    (
                        "horizontallyRotatable".to_owned(),
                        JavaValue::Boolean(piece.horizontally_rotatable),
                    ),
                    (
                        "modelCenteredAtOrigin".to_owned(),
                        JavaValue::Boolean(piece.model_centered_at_origin.unwrap_or(true)),
                    ),
                    (
                        "modelFlags".to_owned(),
                        JavaValue::Int(
                            piece
                                .model_flags
                                .unwrap_or_else(|| i32::from(piece.back_face_shown)),
                        ),
                    ),
                    (
                        "modelMirrored".to_owned(),
                        JavaValue::Boolean(piece.model_mirrored),
                    ),
                    ("movable".to_owned(), JavaValue::Boolean(piece.movable)),
                    ("nameAngle".to_owned(), JavaValue::Float(piece.name_angle)),
                    (
                        "nameVisible".to_owned(),
                        JavaValue::Boolean(piece.name_visible),
                    ),
                    (
                        "nameXOffset".to_owned(),
                        JavaValue::Float(piece.name_x_offset),
                    ),
                    (
                        "nameYOffset".to_owned(),
                        JavaValue::Float(piece.name_y_offset),
                    ),
                    ("pitch".to_owned(), JavaValue::Float(piece.pitch)),
                    ("resizable".to_owned(), JavaValue::Boolean(piece.resizable)),
                    ("roll".to_owned(), JavaValue::Float(piece.roll)),
                    (
                        "texturable".to_owned(),
                        JavaValue::Boolean(piece.texturable),
                    ),
                    ("visible".to_owned(), JavaValue::Boolean(piece.visible)),
                    ("width".to_owned(), JavaValue::Float(piece.width)),
                    (
                        "widthInPlan".to_owned(),
                        JavaValue::Float(piece.width_in_plan.unwrap_or(piece.width)),
                    ),
                    ("x".to_owned(), JavaValue::Float(piece.x)),
                    ("y".to_owned(), JavaValue::Float(piece.y)),
                    ("catalogId".to_owned(), catalog_id),
                    ("color".to_owned(), color),
                    ("creator".to_owned(), creator),
                    ("currency".to_owned(), currency.clone()),
                    ("description".to_owned(), description),
                    ("icon".to_owned(), icon),
                    ("information".to_owned(), information),
                    ("level".to_owned(), level),
                    ("license".to_owned(), license),
                    ("model".to_owned(), model),
                    (
                        "modelMaterials".to_owned(),
                        JavaValue::Handle(model_materials),
                    ),
                    (
                        "modelRotation".to_owned(),
                        JavaValue::Handle(model_rotation),
                    ),
                    ("modelSize".to_owned(), model_size),
                    (
                        "modelTransformations".to_owned(),
                        JavaValue::Handle(model_transformations),
                    ),
                    ("name".to_owned(), name),
                    ("nameStyle".to_owned(), name_style),
                    ("planIcon".to_owned(), plan_icon),
                    ("price".to_owned(), price),
                    ("shininess".to_owned(), shininess),
                    ("staircaseCutOutShape".to_owned(), staircase_cut_out_shape),
                    ("texture".to_owned(), texture),
                    (
                        "valueAddedTaxPercentage".to_owned(),
                        value_added_tax_percentage,
                    ),
                ]),
                annotations: Vec::new(),
            },
        ];
        match &piece.kind {
            FurnitureKind::Piece => {}
            FurnitureKind::DoorOrWindow(door) => {
                let cut_out_shape = self.string(door.cut_out_shape.as_deref());
                let sashes = self.push_sash_array(&door.sashes)?;
                data.push(JavaClassData {
                    class_desc: HOME_DOOR_OR_WINDOW_DESC,
                    fields: BTreeMap::from([
                        (
                            "boundToWall".to_owned(),
                            JavaValue::Boolean(door.bound_to_wall),
                        ),
                        (
                            "wallCutOutOnBothSides".to_owned(),
                            JavaValue::Boolean(door.wall_cut_out_on_both_sides),
                        ),
                        (
                            "wallDistance".to_owned(),
                            JavaValue::Float(door.wall_distance),
                        ),
                        ("wallHeight".to_owned(), JavaValue::Float(door.wall_height)),
                        ("wallLeft".to_owned(), JavaValue::Float(door.wall_left)),
                        (
                            "wallThickness".to_owned(),
                            JavaValue::Float(door.wall_thickness),
                        ),
                        ("wallTop".to_owned(), JavaValue::Float(door.wall_top)),
                        ("wallWidth".to_owned(), JavaValue::Float(door.wall_width)),
                        (
                            "widthDepthDeformable".to_owned(),
                            JavaValue::Boolean(door.width_depth_deformable),
                        ),
                        ("cutOutShape".to_owned(), cut_out_shape),
                        ("sashes".to_owned(), JavaValue::Handle(sashes)),
                    ]),
                    annotations: Vec::new(),
                });
            }
            FurnitureKind::Light(light) => {
                let material_names = self.push_string_array(
                    light.light_source_material_names.iter().map(String::as_str),
                );
                let light_sources = self.push_light_source_array(&light.light_sources)?;
                data.push(JavaClassData {
                    class_desc: HOME_LIGHT_DESC,
                    fields: BTreeMap::from([
                        ("power".to_owned(), JavaValue::Float(light.power)),
                        (
                            "lightSourceMaterialNames".to_owned(),
                            JavaValue::Handle(material_names),
                        ),
                        ("lightSources".to_owned(), JavaValue::Handle(light_sources)),
                    ]),
                    annotations: Vec::new(),
                });
            }
            FurnitureKind::ShelfUnit(shelf_unit) => {
                let elevations = shelf_unit
                    .shelves
                    .iter()
                    .filter_map(|shelf| shelf.elevation)
                    .collect::<Vec<_>>();
                let boxes = shelf_unit
                    .shelves
                    .iter()
                    .filter(|shelf| shelf_has_box(shelf))
                    .collect::<Vec<_>>();
                let shelf_elevations = self.push_float_array(&elevations);
                let shelf_boxes = self.push_box_bounds_array(&boxes)?;
                data.push(JavaClassData {
                    class_desc: HOME_SHELF_UNIT_DESC,
                    fields: BTreeMap::from([
                        ("shelfBoxes".to_owned(), JavaValue::Handle(shelf_boxes)),
                        (
                            "shelfElevations".to_owned(),
                            JavaValue::Handle(shelf_elevations),
                        ),
                    ]),
                    annotations: Vec::new(),
                });
            }
            FurnitureKind::Group => {
                let mut children = Vec::with_capacity(piece.children.len());
                for child in &piece.children {
                    children.push(JavaValue::Handle(self.push_piece(child)?));
                }
                let children = self.push_array_list(children)?;
                data.push(JavaClassData {
                    class_desc: HOME_FURNITURE_GROUP_DESC,
                    fields: BTreeMap::from([
                        (
                            "deformable".to_owned(),
                            JavaValue::Boolean(piece.deformable),
                        ),
                        (
                            "doorOrWindow".to_owned(),
                            JavaValue::Boolean(piece.door_or_window),
                        ),
                        (
                            "dropOnTopElevation".to_owned(),
                            JavaValue::Float(piece.drop_on_top_elevation),
                        ),
                        ("fixedDepth".to_owned(), JavaValue::Float(piece.depth)),
                        ("fixedHeight".to_owned(), JavaValue::Float(piece.height)),
                        ("fixedWidth".to_owned(), JavaValue::Float(piece.width)),
                        ("resizable".to_owned(), JavaValue::Boolean(piece.resizable)),
                        (
                            "texturable".to_owned(),
                            JavaValue::Boolean(piece.texturable),
                        ),
                        ("currency".to_owned(), currency),
                        ("furniture".to_owned(), JavaValue::Handle(children)),
                    ]),
                    annotations: Vec::new(),
                });
            }
        }
        let handle = self.reserve();
        self.handles[handle] = JavaNode::Object { class_desc, data };
        Ok(handle)
    }

    fn fill_wall(&mut self, wall: &Wall) -> Result<(), Sh3dError> {
        let handle = *self
            .wall_handles
            .get(wall.id.as_str())
            .expect("reserved wall handle");
        let home_object = self.push_home_object_data(wall.id.as_str(), &wall.properties)?;
        let arc_extent = self.optional_float(wall.arc_extent);
        let height = self.optional_float(wall.height);
        let height_at_end = self.optional_float(wall.height_at_end);
        let left_side_baseboard = self.optional_baseboard(wall.left_side_baseboard.as_ref())?;
        let left_side_color = self.optional_integer(wall.left_side_color);
        let left_side_texture = self.optional_texture(wall.left_side_texture.as_ref())?;
        let level = self.level_value(wall.level_id.as_ref())?;
        let pattern = self.optional_pattern(wall.pattern.as_deref());
        let right_side_baseboard = self.optional_baseboard(wall.right_side_baseboard.as_ref())?;
        let right_side_color = self.optional_integer(wall.right_side_color);
        let right_side_texture = self.optional_texture(wall.right_side_texture.as_ref())?;
        let top_color = self.optional_integer(wall.top_color);
        let wall_at_end = self.wall_value(wall.wall_at_end_id.as_ref())?;
        let wall_at_start = self.wall_value(wall.wall_at_start_id.as_ref())?;
        self.handles[handle] = JavaNode::Object {
            class_desc: WALL_DESC,
            data: vec![
                home_object,
                JavaClassData {
                    class_desc: WALL_DESC,
                    fields: BTreeMap::from([
                        (
                            "leftSideShininess".to_owned(),
                            JavaValue::Float(wall.left_side_shininess),
                        ),
                        (
                            "rightSideShininess".to_owned(),
                            JavaValue::Float(wall.right_side_shininess),
                        ),
                        ("symmetric".to_owned(), JavaValue::Boolean(wall.symmetric)),
                        ("thickness".to_owned(), JavaValue::Float(wall.thickness)),
                        ("xEnd".to_owned(), JavaValue::Float(wall.x_end)),
                        ("xStart".to_owned(), JavaValue::Float(wall.x_start)),
                        ("yEnd".to_owned(), JavaValue::Float(wall.y_end)),
                        ("yStart".to_owned(), JavaValue::Float(wall.y_start)),
                        ("arcExtent".to_owned(), arc_extent),
                        ("height".to_owned(), height),
                        ("heightAtEnd".to_owned(), height_at_end),
                        ("leftSideBaseboard".to_owned(), left_side_baseboard),
                        ("leftSideColor".to_owned(), left_side_color),
                        ("leftSideTexture".to_owned(), left_side_texture),
                        ("level".to_owned(), level),
                        ("pattern".to_owned(), pattern),
                        ("rightSideBaseboard".to_owned(), right_side_baseboard),
                        ("rightSideColor".to_owned(), right_side_color),
                        ("rightSideTexture".to_owned(), right_side_texture),
                        ("topColor".to_owned(), top_color),
                        ("wallAtEnd".to_owned(), wall_at_end),
                        ("wallAtStart".to_owned(), wall_at_start),
                    ]),
                    annotations: Vec::new(),
                },
            ],
        };
        Ok(())
    }

    fn wall_value(&self, id: Option<&sh3d_core::ObjectId>) -> Result<JavaValue, Sh3dError> {
        match id {
            Some(id) => self
                .wall_handles
                .get(id.as_str())
                .copied()
                .map(JavaValue::Handle)
                .ok_or_else(|| {
                    Sh3dError::JavaSerialization(format!(
                        "current model references missing wall {:?}",
                        id.as_str()
                    ))
                }),
            None => Ok(JavaValue::Null),
        }
    }

    fn push_rooms(&mut self, rooms: &[Room]) -> Result<usize, Sh3dError> {
        let mut values = Vec::with_capacity(rooms.len());
        for room in rooms {
            let home_object = self.push_home_object_data(room.id.as_str(), &room.properties)?;
            let area_style = self.optional_text_style(room.area_style.as_ref())?;
            let ceiling_color = self.optional_integer(room.ceiling_color);
            let ceiling_texture = self.optional_texture(room.ceiling_texture.as_ref())?;
            let floor_color = self.optional_integer(room.floor_color);
            let floor_texture = self.optional_texture(room.floor_texture.as_ref())?;
            let level = self.level_value(room.level_id.as_ref())?;
            let name = self.string(room.name.as_deref());
            let name_style = self.optional_text_style(room.name_style.as_ref())?;
            let points = self.push_points(&room.points)?;
            let handle = self.reserve();
            self.handles[handle] = JavaNode::Object {
                class_desc: ROOM_DESC,
                data: vec![
                    home_object,
                    JavaClassData {
                        class_desc: ROOM_DESC,
                        fields: BTreeMap::from([
                            ("areaAngle".to_owned(), JavaValue::Float(room.area_angle)),
                            (
                                "areaVisible".to_owned(),
                                JavaValue::Boolean(room.area_visible),
                            ),
                            (
                                "areaXOffset".to_owned(),
                                JavaValue::Float(room.area_x_offset),
                            ),
                            (
                                "areaYOffset".to_owned(),
                                JavaValue::Float(room.area_y_offset),
                            ),
                            (
                                "ceilingFlat".to_owned(),
                                JavaValue::Boolean(room.ceiling_flat),
                            ),
                            (
                                "ceilingShininess".to_owned(),
                                JavaValue::Float(room.ceiling_shininess),
                            ),
                            (
                                "ceilingVisible".to_owned(),
                                JavaValue::Boolean(room.ceiling_visible),
                            ),
                            (
                                "floorShininess".to_owned(),
                                JavaValue::Float(room.floor_shininess),
                            ),
                            (
                                "floorVisible".to_owned(),
                                JavaValue::Boolean(room.floor_visible),
                            ),
                            ("nameAngle".to_owned(), JavaValue::Float(room.name_angle)),
                            (
                                "nameXOffset".to_owned(),
                                JavaValue::Float(room.name_x_offset),
                            ),
                            (
                                "nameYOffset".to_owned(),
                                JavaValue::Float(room.name_y_offset),
                            ),
                            ("areaStyle".to_owned(), area_style),
                            ("ceilingColor".to_owned(), ceiling_color),
                            ("ceilingTexture".to_owned(), ceiling_texture),
                            ("floorColor".to_owned(), floor_color),
                            ("floorTexture".to_owned(), floor_texture),
                            ("level".to_owned(), level),
                            ("name".to_owned(), name),
                            ("nameStyle".to_owned(), name_style),
                            ("points".to_owned(), JavaValue::Handle(points)),
                        ]),
                        annotations: Vec::new(),
                    },
                ],
            };
            values.push(JavaValue::Handle(handle));
        }
        self.push_array_list(values)
    }

    fn push_polylines(&mut self, polylines: &[Polyline]) -> Result<usize, Sh3dError> {
        let mut values = Vec::with_capacity(polylines.len());
        for polyline in polylines {
            let home_object =
                self.push_home_object_data(polyline.id.as_str(), &polyline.properties)?;
            let cap_style_name = self.string(Some(match polyline.cap_style {
                PolylineCapStyle::Butt => "BUTT",
                PolylineCapStyle::Square => "SQUARE",
                PolylineCapStyle::Round => "ROUND",
            }));
            let dash_pattern = match &polyline.dash_pattern {
                Some(pattern) => JavaValue::Handle(self.push_float_array(pattern)),
                None => JavaValue::Null,
            };
            let dash_style_name = self.string(Some(match polyline.dash_style {
                PolylineDashStyle::Solid => "SOLID",
                PolylineDashStyle::Dot => "DOT",
                PolylineDashStyle::Dash => "DASH",
                PolylineDashStyle::DashDot => "DASH_DOT",
                PolylineDashStyle::DashDotDot => "DASH_DOT_DOT",
                PolylineDashStyle::Customized => "CUSTOMIZED",
            }));
            let elevation = self.optional_float(polyline.elevation);
            let end_arrow_style_name = self.string(Some(match polyline.end_arrow_style {
                PolylineArrowStyle::None => "NONE",
                PolylineArrowStyle::Delta => "DELTA",
                PolylineArrowStyle::Open => "OPEN",
                PolylineArrowStyle::Disc => "DISC",
            }));
            let join_style_name = self.string(Some(match polyline.join_style {
                PolylineJoinStyle::Bevel => "BEVEL",
                PolylineJoinStyle::Miter => "MITER",
                PolylineJoinStyle::Round => "ROUND",
                PolylineJoinStyle::Curved => "CURVED",
            }));
            let level = self.level_value(polyline.level_id.as_ref())?;
            let points = self.push_points(&polyline.points)?;
            let start_arrow_style_name = self.string(Some(match polyline.start_arrow_style {
                PolylineArrowStyle::None => "NONE",
                PolylineArrowStyle::Delta => "DELTA",
                PolylineArrowStyle::Open => "OPEN",
                PolylineArrowStyle::Disc => "DISC",
            }));
            let handle = self.reserve();
            self.handles[handle] = JavaNode::Object {
                class_desc: POLYLINE_DESC,
                data: vec![
                    home_object,
                    JavaClassData {
                        class_desc: POLYLINE_DESC,
                        fields: BTreeMap::from([
                            (
                                "closedPath".to_owned(),
                                JavaValue::Boolean(polyline.closed_path),
                            ),
                            ("color".to_owned(), JavaValue::Int(polyline.color as i32)),
                            (
                                "dashOffset".to_owned(),
                                JavaValue::Float(polyline.dash_offset),
                            ),
                            ("thickness".to_owned(), JavaValue::Float(polyline.thickness)),
                            ("capStyleName".to_owned(), cap_style_name),
                            ("dashPattern".to_owned(), dash_pattern),
                            ("dashStyleName".to_owned(), dash_style_name),
                            ("elevation".to_owned(), elevation),
                            ("endArrowStyleName".to_owned(), end_arrow_style_name),
                            ("joinStyleName".to_owned(), join_style_name),
                            ("level".to_owned(), level),
                            ("points".to_owned(), JavaValue::Handle(points)),
                            ("startArrowStyleName".to_owned(), start_arrow_style_name),
                        ]),
                        annotations: Vec::new(),
                    },
                ],
            };
            values.push(JavaValue::Handle(handle));
        }
        self.push_array_list(values)
    }

    fn push_dimension_lines(&mut self, lines: &[DimensionLine]) -> Result<usize, Sh3dError> {
        let mut values = Vec::with_capacity(lines.len());
        for line in lines {
            let home_object = self.push_home_object_data(line.id.as_str(), &line.properties)?;
            let color = self.optional_integer(line.color);
            let length_style = self.optional_text_style(line.length_style.as_ref())?;
            let level = self.level_value(line.level_id.as_ref())?;
            let handle = self.reserve();
            self.handles[handle] = JavaNode::Object {
                class_desc: DIMENSION_LINE_DESC,
                data: vec![
                    home_object,
                    JavaClassData {
                        class_desc: DIMENSION_LINE_DESC,
                        fields: BTreeMap::from([
                            (
                                "elevationEnd".to_owned(),
                                JavaValue::Float(line.elevation_end),
                            ),
                            (
                                "elevationStart".to_owned(),
                                JavaValue::Float(line.elevation_start),
                            ),
                            (
                                "endMarkSize".to_owned(),
                                JavaValue::Float(line.end_mark_size),
                            ),
                            ("offset".to_owned(), JavaValue::Float(line.offset)),
                            ("pitch".to_owned(), JavaValue::Float(line.pitch)),
                            (
                                "visibleIn3D".to_owned(),
                                JavaValue::Boolean(line.visible_in_3d),
                            ),
                            ("xEnd".to_owned(), JavaValue::Float(line.x_end)),
                            ("xStart".to_owned(), JavaValue::Float(line.x_start)),
                            ("yEnd".to_owned(), JavaValue::Float(line.y_end)),
                            ("yStart".to_owned(), JavaValue::Float(line.y_start)),
                            ("color".to_owned(), color),
                            ("lengthStyle".to_owned(), length_style),
                            ("level".to_owned(), level),
                        ]),
                        annotations: Vec::new(),
                    },
                ],
            };
            values.push(JavaValue::Handle(handle));
        }
        self.push_array_list(values)
    }

    fn push_labels(&mut self, labels: &[Label]) -> Result<usize, Sh3dError> {
        let mut values = Vec::with_capacity(labels.len());
        for label in labels {
            let home_object = self.push_home_object_data(label.id.as_str(), &label.properties)?;
            let color = self.optional_integer(label.color);
            let level = self.level_value(label.level_id.as_ref())?;
            let outline_color = self.optional_integer(label.outline_color);
            let pitch = self.optional_float(label.pitch);
            let style = self.optional_text_style(label.style.as_ref())?;
            let text = self.string(Some(&label.text));
            let handle = self.reserve();
            self.handles[handle] = JavaNode::Object {
                class_desc: LABEL_DESC,
                data: vec![
                    home_object,
                    JavaClassData {
                        class_desc: LABEL_DESC,
                        fields: BTreeMap::from([
                            ("angle".to_owned(), JavaValue::Float(label.angle)),
                            ("elevation".to_owned(), JavaValue::Float(label.elevation)),
                            ("x".to_owned(), JavaValue::Float(label.x)),
                            ("y".to_owned(), JavaValue::Float(label.y)),
                            ("color".to_owned(), color),
                            ("level".to_owned(), level),
                            ("outlineColor".to_owned(), outline_color),
                            ("pitch".to_owned(), pitch),
                            ("style".to_owned(), style),
                            ("text".to_owned(), text),
                        ]),
                        annotations: Vec::new(),
                    },
                ],
            };
            values.push(JavaValue::Handle(handle));
        }
        self.push_array_list(values)
    }

    fn optional_texture(&mut self, texture: Option<&HomeTexture>) -> Result<JavaValue, Sh3dError> {
        let Some(texture) = texture else {
            return Ok(JavaValue::Null);
        };
        let catalog_id = self.string(texture.catalog_id.as_deref());
        let creator = self.string(texture.creator.as_deref());
        let image = self.push_content(&texture.image)?;
        let name = self.string(Some(&texture.name));
        let handle = self.reserve();
        self.handles[handle] = JavaNode::Object {
            class_desc: HOME_TEXTURE_DESC,
            data: vec![JavaClassData {
                class_desc: HOME_TEXTURE_DESC,
                fields: BTreeMap::from([
                    ("angle".to_owned(), JavaValue::Float(texture.angle)),
                    (
                        "fittingArea".to_owned(),
                        JavaValue::Boolean(texture.fitting_area),
                    ),
                    ("height".to_owned(), JavaValue::Float(texture.height)),
                    (
                        "leftToRightOriented".to_owned(),
                        JavaValue::Boolean(texture.left_to_right_oriented),
                    ),
                    ("scale".to_owned(), JavaValue::Float(texture.scale)),
                    ("width".to_owned(), JavaValue::Float(texture.width)),
                    ("xOffset".to_owned(), JavaValue::Float(texture.x_offset)),
                    ("yOffset".to_owned(), JavaValue::Float(texture.y_offset)),
                    ("catalogId".to_owned(), catalog_id),
                    ("creator".to_owned(), creator),
                    ("image".to_owned(), image),
                    ("name".to_owned(), name),
                ]),
                annotations: Vec::new(),
            }],
        };
        Ok(JavaValue::Handle(handle))
    }

    fn optional_baseboard(
        &mut self,
        baseboard: Option<&Baseboard>,
    ) -> Result<JavaValue, Sh3dError> {
        let Some(baseboard) = baseboard else {
            return Ok(JavaValue::Null);
        };
        let color = self.optional_integer(baseboard.color);
        let texture = self.optional_texture(baseboard.texture.as_ref())?;
        let handle = self.reserve();
        self.handles[handle] = JavaNode::Object {
            class_desc: BASEBOARD_DESC,
            data: vec![JavaClassData {
                class_desc: BASEBOARD_DESC,
                fields: BTreeMap::from([
                    ("height".to_owned(), JavaValue::Float(baseboard.height)),
                    (
                        "thickness".to_owned(),
                        JavaValue::Float(baseboard.thickness),
                    ),
                    ("color".to_owned(), color),
                    ("texture".to_owned(), texture),
                ]),
                annotations: Vec::new(),
            }],
        };
        Ok(JavaValue::Handle(handle))
    }

    fn optional_text_style(&mut self, style: Option<&TextStyle>) -> Result<JavaValue, Sh3dError> {
        let Some(style) = style else {
            return Ok(JavaValue::Null);
        };
        let alignment = self.handles.len();
        self.handles.push(JavaNode::Enum {
            class_desc: TEXT_ALIGNMENT_DESC,
            constant: match style.alignment {
                TextAlignment::Left => "LEFT",
                TextAlignment::Center => "CENTER",
                TextAlignment::Right => "RIGHT",
            }
            .to_owned(),
        });
        let font_name = self.string(style.font_name.as_deref());
        let handle = self.reserve();
        self.handles[handle] = JavaNode::Object {
            class_desc: TEXT_STYLE_DESC,
            data: vec![JavaClassData {
                class_desc: TEXT_STYLE_DESC,
                fields: BTreeMap::from([
                    ("bold".to_owned(), JavaValue::Boolean(style.bold)),
                    ("fontSize".to_owned(), JavaValue::Float(style.font_size)),
                    ("italic".to_owned(), JavaValue::Boolean(style.italic)),
                    ("alignment".to_owned(), JavaValue::Handle(alignment)),
                    ("fontName".to_owned(), font_name),
                ]),
                annotations: Vec::new(),
            }],
        };
        Ok(JavaValue::Handle(handle))
    }

    fn push_material_array(&mut self, materials: &[HomeMaterial]) -> Result<usize, Sh3dError> {
        let mut values = Vec::with_capacity(materials.len());
        for material in materials {
            let color = self.optional_integer(material.color);
            let key = self.string(material.key.as_deref());
            let name = self.string(Some(&material.name));
            let shininess = self.optional_float(material.shininess);
            let texture = self.optional_texture(material.texture.as_ref())?;
            let handle = self.reserve();
            self.handles[handle] = JavaNode::Object {
                class_desc: HOME_MATERIAL_DESC,
                data: vec![JavaClassData {
                    class_desc: HOME_MATERIAL_DESC,
                    fields: BTreeMap::from([
                        ("color".to_owned(), color),
                        ("key".to_owned(), key),
                        ("name".to_owned(), name),
                        ("shininess".to_owned(), shininess),
                        ("texture".to_owned(), texture),
                    ]),
                    annotations: Vec::new(),
                }],
            };
            values.push(JavaValue::Handle(handle));
        }
        Ok(self.push_object_array(HOME_MATERIAL_ARRAY_DESC, values))
    }

    fn push_transformation_array(
        &mut self,
        transformations: &[Transformation],
    ) -> Result<usize, Sh3dError> {
        let mut values = Vec::with_capacity(transformations.len());
        for transformation in transformations {
            let matrix = self.push_matrix(&transformation.matrix)?;
            let name = self.string(Some(&transformation.name));
            let handle = self.reserve();
            self.handles[handle] = JavaNode::Object {
                class_desc: TRANSFORMATION_DESC,
                data: vec![JavaClassData {
                    class_desc: TRANSFORMATION_DESC,
                    fields: BTreeMap::from([
                        ("matrix".to_owned(), JavaValue::Handle(matrix)),
                        ("name".to_owned(), name),
                    ]),
                    annotations: Vec::new(),
                }],
            };
            values.push(JavaValue::Handle(handle));
        }
        Ok(self.push_object_array(TRANSFORMATION_ARRAY_DESC, values))
    }

    fn push_sash_array(&mut self, sashes: &[sh3d_core::Sash]) -> Result<usize, Sh3dError> {
        let mut values = Vec::with_capacity(sashes.len());
        for sash in sashes {
            let handle = self.reserve();
            self.handles[handle] = JavaNode::Object {
                class_desc: SASH_DESC,
                data: vec![JavaClassData {
                    class_desc: SASH_DESC,
                    fields: BTreeMap::from([
                        ("endAngle".to_owned(), JavaValue::Float(sash.end_angle)),
                        ("startAngle".to_owned(), JavaValue::Float(sash.start_angle)),
                        ("width".to_owned(), JavaValue::Float(sash.width)),
                        ("xAxis".to_owned(), JavaValue::Float(sash.x_axis)),
                        ("yAxis".to_owned(), JavaValue::Float(sash.y_axis)),
                    ]),
                    annotations: Vec::new(),
                }],
            };
            values.push(JavaValue::Handle(handle));
        }
        Ok(self.push_object_array(SASH_ARRAY_DESC, values))
    }

    fn push_light_source_array(&mut self, sources: &[LightSource]) -> Result<usize, Sh3dError> {
        let mut values = Vec::with_capacity(sources.len());
        for source in sources {
            let diameter = self.optional_float(source.diameter);
            let handle = self.reserve();
            self.handles[handle] = JavaNode::Object {
                class_desc: LIGHT_SOURCE_DESC,
                data: vec![JavaClassData {
                    class_desc: LIGHT_SOURCE_DESC,
                    fields: BTreeMap::from([
                        ("color".to_owned(), JavaValue::Int(source.color as i32)),
                        ("x".to_owned(), JavaValue::Float(source.x)),
                        ("y".to_owned(), JavaValue::Float(source.y)),
                        ("z".to_owned(), JavaValue::Float(source.z)),
                        ("diameter".to_owned(), diameter),
                    ]),
                    annotations: Vec::new(),
                }],
            };
            values.push(JavaValue::Handle(handle));
        }
        Ok(self.push_object_array(LIGHT_SOURCE_ARRAY_DESC, values))
    }

    fn push_box_bounds_array(&mut self, shelves: &[&Shelf]) -> Result<usize, Sh3dError> {
        let mut values = Vec::with_capacity(shelves.len());
        for shelf in shelves {
            let handle = self.reserve();
            self.handles[handle] = JavaNode::Object {
                class_desc: BOX_BOUNDS_DESC,
                data: vec![JavaClassData {
                    class_desc: BOX_BOUNDS_DESC,
                    fields: BTreeMap::from([
                        (
                            "xLower".to_owned(),
                            JavaValue::Float(shelf.x_lower.expect("complete shelf box")),
                        ),
                        (
                            "xUpper".to_owned(),
                            JavaValue::Float(shelf.x_upper.expect("complete shelf box")),
                        ),
                        (
                            "yLower".to_owned(),
                            JavaValue::Float(shelf.y_lower.expect("complete shelf box")),
                        ),
                        (
                            "yUpper".to_owned(),
                            JavaValue::Float(shelf.y_upper.expect("complete shelf box")),
                        ),
                        (
                            "zLower".to_owned(),
                            JavaValue::Float(shelf.z_lower.expect("complete shelf box")),
                        ),
                        (
                            "zUpper".to_owned(),
                            JavaValue::Float(shelf.z_upper.expect("complete shelf box")),
                        ),
                    ]),
                    annotations: Vec::new(),
                }],
            };
            values.push(JavaValue::Handle(handle));
        }
        Ok(self.push_object_array(BOX_BOUNDS_ARRAY_DESC, values))
    }

    fn optional_pattern(&mut self, pattern: Option<&str>) -> JavaValue {
        let Some(pattern) = pattern else {
            return JavaValue::Null;
        };
        let name = self.string(Some(pattern));
        let handle = self.reserve();
        self.handles[handle] = JavaNode::Object {
            class_desc: PATTERN_TEXTURE_DESC,
            data: vec![JavaClassData {
                class_desc: PATTERN_TEXTURE_DESC,
                fields: BTreeMap::from([("name".to_owned(), name)]),
                annotations: Vec::new(),
            }],
        };
        JavaValue::Handle(handle)
    }

    fn optional_content(
        &mut self,
        content: Option<&ContentProperty>,
    ) -> Result<JavaValue, Sh3dError> {
        content.map_or(Ok(JavaValue::Null), |content| self.push_content(content))
    }

    fn push_content(&mut self, content: &ContentProperty) -> Result<JavaValue, Sh3dError> {
        let saved_name = self
            .saved_content_names
            .and_then(|names| names.get(&content.0))
            .map_or(content.0.as_str(), String::as_str);
        let url_text = if self
            .saved_content_names
            .is_some_and(|names| names.contains_key(&content.0))
            || !has_url_scheme(saved_name)
        {
            format!("jar:file:temp!/{saved_name}")
        } else {
            saved_name.to_owned()
        };
        if let Some(handle) = self.content_handles.get(&url_text).copied() {
            return Ok(JavaValue::Handle(handle));
        }
        let url = self.push_url(&url_text)?;
        let handle = self.reserve();
        self.handles[handle] = JavaNode::Object {
            class_desc: URL_CONTENT_DESC,
            data: vec![JavaClassData {
                class_desc: URL_CONTENT_DESC,
                fields: BTreeMap::from([("url".to_owned(), JavaValue::Handle(url))]),
                annotations: Vec::new(),
            }],
        };
        self.content_handles.insert(url_text, handle);
        Ok(JavaValue::Handle(handle))
    }

    fn push_url(&mut self, value: &str) -> Result<usize, Sh3dError> {
        let (protocol_value, remainder) = value.split_once(':').ok_or_else(|| {
            Sh3dError::JavaSerialization(format!("content locator {value:?} isn't a valid URL"))
        })?;
        let (authority_value, host_value, port, file_value) =
            if let Some(authority_and_path) = remainder.strip_prefix("//") {
                let (authority, path) = authority_and_path
                    .split_once('/')
                    .map_or((authority_and_path, ""), |(authority, _path)| {
                        (authority, &authority_and_path[authority.len()..])
                    });
                let (host, port) = split_host_port(authority);
                (Some(authority), host, port, path)
            } else {
                (None, "", -1, remainder)
            };
        let protocol = self.string(Some(protocol_value));
        let authority = self.string(authority_value);
        let file = self.string(Some(file_value));
        let host = self.string(Some(host_value));
        let reference = JavaValue::Null;
        let handle = self.reserve();
        self.handles[handle] = JavaNode::Object {
            class_desc: URL_DESC,
            data: vec![JavaClassData {
                class_desc: URL_DESC,
                fields: BTreeMap::from([
                    ("hashCode".to_owned(), JavaValue::Int(-1)),
                    ("port".to_owned(), JavaValue::Int(port)),
                    ("authority".to_owned(), authority),
                    ("file".to_owned(), file),
                    ("host".to_owned(), host),
                    ("protocol".to_owned(), protocol),
                    ("ref".to_owned(), reference),
                ]),
                annotations: Vec::new(),
            }],
        };
        Ok(handle)
    }

    fn push_object_properties(
        &mut self,
        properties: &BTreeMap<String, PropertyValue>,
    ) -> Result<JavaValue, Sh3dError> {
        if properties.is_empty() {
            return Ok(JavaValue::Null);
        }
        let mut entries = Vec::with_capacity(properties.len());
        for (name, value) in properties {
            let value = match value {
                PropertyValue::String(value) => self.string(Some(value)),
                PropertyValue::Content(content) => self.push_content(content)?,
            };
            entries.push((name.clone(), value));
        }
        let handle = self.push_hash_map(entries, true)?;
        Ok(JavaValue::Handle(handle))
    }

    fn push_home_properties(&mut self, home: &Home) -> Result<usize, Sh3dError> {
        let mut properties = home.properties.clone();
        let unreadable_terrain = properties.remove(TERRAIN_UNREADABLE_PROPERTY);
        let unreadable_drawing_set = properties.remove(DRAWING_SET_UNREADABLE_PROPERTY);
        if let Some(terrain) = &home.terrain {
            properties.insert(
                TERRAIN_JAVA_PROPERTY.to_owned(),
                serde_json::to_string(terrain).map_err(|error| {
                    Sh3dError::JavaSerialization(format!(
                        "couldn't serialize terrain compatibility property: {error}"
                    ))
                })?,
            );
        } else if let Some(payload) = unreadable_terrain {
            properties.insert(TERRAIN_JAVA_PROPERTY.to_owned(), payload);
        }
        if let Some(drawing_set) = &home.drawing_set {
            properties.insert(
                DRAWING_SET_JAVA_PROPERTY.to_owned(),
                serde_json::to_string(drawing_set).map_err(|error| {
                    Sh3dError::JavaSerialization(format!(
                        "couldn't serialize drawing-set compatibility property: {error}"
                    ))
                })?,
            );
        } else if let Some(payload) = unreadable_drawing_set {
            properties.insert(DRAWING_SET_JAVA_PROPERTY.to_owned(), payload);
        }
        let entries = properties
            .iter()
            .map(|(name, value)| (name.clone(), self.string(Some(value))))
            .collect();
        self.push_hash_map(entries, false)
    }

    fn push_hash_map(
        &mut self,
        mut entries: Vec<(String, JavaValue)>,
        singleton: bool,
    ) -> Result<usize, Sh3dError> {
        if singleton && entries.len() == 1 {
            let (name, value) = entries.pop().expect("single map entry");
            let key = self.string(Some(&name));
            let handle = self.reserve();
            self.handles[handle] = JavaNode::Object {
                class_desc: SINGLETON_MAP_DESC,
                data: vec![JavaClassData {
                    class_desc: SINGLETON_MAP_DESC,
                    fields: BTreeMap::from([("k".to_owned(), key), ("v".to_owned(), value)]),
                    annotations: Vec::new(),
                }],
            };
            return Ok(handle);
        }
        let (capacity, threshold) = java_hash_map_capacity(entries.len())?;
        entries.sort_by(|(left, _), (right, _)| {
            java_string_bucket(left, capacity)
                .cmp(&java_string_bucket(right, capacity))
                .then_with(|| java_string_cmp(left, right))
        });
        let mut annotations = Vec::with_capacity(entries.len() * 2 + 1);
        let mut header = Vec::with_capacity(8);
        header.extend_from_slice(&capacity.to_be_bytes());
        header.extend_from_slice(&(entries.len() as i32).to_be_bytes());
        annotations.push(JavaAnnotation::Block(header));
        for (name, value) in entries {
            annotations.push(JavaAnnotation::Value(self.string(Some(&name))));
            annotations.push(JavaAnnotation::Value(value));
        }
        let handle = self.reserve();
        self.handles[handle] = JavaNode::Object {
            class_desc: HASH_MAP_DESC,
            data: vec![JavaClassData {
                class_desc: HASH_MAP_DESC,
                fields: BTreeMap::from([
                    ("loadFactor".to_owned(), JavaValue::Float(0.75)),
                    ("threshold".to_owned(), JavaValue::Int(threshold)),
                ]),
                annotations,
            }],
        };
        Ok(handle)
    }

    fn optional_integer(&mut self, value: Option<u32>) -> JavaValue {
        let Some(value) = value else {
            return JavaValue::Null;
        };
        let handle = self.reserve();
        self.handles[handle] = JavaNode::Object {
            class_desc: INTEGER_DESC,
            data: vec![
                JavaClassData {
                    class_desc: NUMBER_DESC,
                    fields: BTreeMap::new(),
                    annotations: Vec::new(),
                },
                JavaClassData {
                    class_desc: INTEGER_DESC,
                    fields: BTreeMap::from([("value".to_owned(), JavaValue::Int(value as i32))]),
                    annotations: Vec::new(),
                },
            ],
        };
        JavaValue::Handle(handle)
    }

    fn optional_float(&mut self, value: Option<f32>) -> JavaValue {
        let Some(value) = value else {
            return JavaValue::Null;
        };
        let handle = self.reserve();
        self.handles[handle] = JavaNode::Object {
            class_desc: FLOAT_DESC,
            data: vec![
                JavaClassData {
                    class_desc: NUMBER_DESC,
                    fields: BTreeMap::new(),
                    annotations: Vec::new(),
                },
                JavaClassData {
                    class_desc: FLOAT_DESC,
                    fields: BTreeMap::from([("value".to_owned(), JavaValue::Float(value))]),
                    annotations: Vec::new(),
                },
            ],
        };
        JavaValue::Handle(handle)
    }

    fn optional_long(&mut self, value: Option<u64>) -> Result<JavaValue, Sh3dError> {
        let Some(value) = value else {
            return Ok(JavaValue::Null);
        };
        let value = i64::try_from(value).map_err(|_| {
            Sh3dError::JavaSerialization(format!(
                "current modelSize value {value} doesn't fit Java long"
            ))
        })?;
        let handle = self.reserve();
        self.handles[handle] = JavaNode::Object {
            class_desc: LONG_DESC,
            data: vec![
                JavaClassData {
                    class_desc: NUMBER_DESC,
                    fields: BTreeMap::new(),
                    annotations: Vec::new(),
                },
                JavaClassData {
                    class_desc: LONG_DESC,
                    fields: BTreeMap::from([("value".to_owned(), JavaValue::Long(value))]),
                    annotations: Vec::new(),
                },
            ],
        };
        Ok(JavaValue::Handle(handle))
    }

    fn optional_big_decimal(&mut self, value: Option<&str>) -> Result<JavaValue, Sh3dError> {
        let Some(value) = value else {
            return Ok(JavaValue::Null);
        };
        let decimal = parse_decimal(value)?;
        let magnitude = self.push_byte_array(
            &decimal
                .magnitude
                .iter()
                .map(|byte| *byte as i8)
                .collect::<Vec<_>>(),
        );
        let integer = self.reserve();
        self.handles[integer] = JavaNode::Object {
            class_desc: BIG_INTEGER_DESC,
            data: vec![
                JavaClassData {
                    class_desc: NUMBER_DESC,
                    fields: BTreeMap::new(),
                    annotations: Vec::new(),
                },
                JavaClassData {
                    class_desc: BIG_INTEGER_DESC,
                    fields: BTreeMap::from([
                        ("bitCount".to_owned(), JavaValue::Int(-1)),
                        ("bitLength".to_owned(), JavaValue::Int(-1)),
                        ("firstNonzeroByteNum".to_owned(), JavaValue::Int(-2)),
                        ("lowestSetBit".to_owned(), JavaValue::Int(-2)),
                        ("signum".to_owned(), JavaValue::Int(decimal.signum)),
                        ("magnitude".to_owned(), JavaValue::Handle(magnitude)),
                    ]),
                    annotations: Vec::new(),
                },
            ],
        };
        let handle = self.reserve();
        self.handles[handle] = JavaNode::Object {
            class_desc: BIG_DECIMAL_DESC,
            data: vec![
                JavaClassData {
                    class_desc: NUMBER_DESC,
                    fields: BTreeMap::new(),
                    annotations: Vec::new(),
                },
                JavaClassData {
                    class_desc: BIG_DECIMAL_DESC,
                    fields: BTreeMap::from([
                        ("scale".to_owned(), JavaValue::Int(decimal.scale)),
                        ("intVal".to_owned(), JavaValue::Handle(integer)),
                    ]),
                    annotations: Vec::new(),
                },
            ],
        };
        Ok(JavaValue::Handle(handle))
    }

    fn push_points(&mut self, points: &[glam::Vec2]) -> Result<usize, Sh3dError> {
        let values = points
            .iter()
            .map(|point| JavaValue::Handle(self.push_float_array(&[point.x, point.y])))
            .collect();
        Ok(self.push_object_array(FLOAT_2D_ARRAY_DESC, values))
    }

    fn push_matrix<const N: usize>(&mut self, matrix: &[f32; N]) -> Result<usize, Sh3dError> {
        let columns = if N == 12 { 4 } else { 3 };
        if !N.is_multiple_of(columns) {
            return Err(Sh3dError::JavaSerialization(format!(
                "matrix with {N} values has an unsupported shape"
            )));
        }
        let values = matrix
            .chunks(columns)
            .map(|row| JavaValue::Handle(self.push_float_array(row)))
            .collect();
        Ok(self.push_object_array(FLOAT_2D_ARRAY_DESC, values))
    }

    fn push_float_array(&mut self, values: &[f32]) -> usize {
        let handle = self.reserve();
        self.handles[handle] = JavaNode::Array {
            class_desc: FLOAT_ARRAY_DESC,
            values: crate::java_serialization::JavaArray::Float(values.to_vec()),
        };
        handle
    }

    fn push_byte_array(&mut self, values: &[i8]) -> usize {
        let handle = self.reserve();
        self.handles[handle] = JavaNode::Array {
            class_desc: BYTE_ARRAY_DESC,
            values: crate::java_serialization::JavaArray::Byte(values.to_vec()),
        };
        handle
    }

    fn push_int_array(&mut self, values: &[i32]) -> usize {
        let handle = self.reserve();
        self.handles[handle] = JavaNode::Array {
            class_desc: INT_ARRAY_DESC,
            values: crate::java_serialization::JavaArray::Int(values.to_vec()),
        };
        handle
    }

    fn push_string_array<'b>(&mut self, values: impl IntoIterator<Item = &'b str>) -> usize {
        let values = values
            .into_iter()
            .map(|value| self.string(Some(value)))
            .collect();
        self.push_object_array(STRING_ARRAY_DESC, values)
    }

    fn push_object_array(&mut self, class_desc: usize, values: Vec<JavaValue>) -> usize {
        let handle = self.reserve();
        self.handles[handle] = JavaNode::Array {
            class_desc,
            values: crate::java_serialization::JavaArray::Object(values),
        };
        handle
    }
}

struct ParsedDecimal {
    signum: i32,
    scale: i32,
    magnitude: Vec<u8>,
}

fn parse_decimal(value: &str) -> Result<ParsedDecimal, Sh3dError> {
    let (negative, unsigned) = value
        .strip_prefix('-')
        .map_or((false, value), |value| (true, value));
    let unsigned = unsigned.strip_prefix('+').unwrap_or(unsigned);
    let (coefficient, exponent) = unsigned
        .split_once(['e', 'E'])
        .map_or(Ok((unsigned, 0_i32)), |(coefficient, exponent)| {
            exponent
                .parse::<i32>()
                .map(|exponent| (coefficient, exponent))
        })
        .map_err(|_| Sh3dError::JavaSerialization(format!("invalid BigDecimal value {value:?}")))?;
    let (whole, fraction) = coefficient
        .split_once('.')
        .map_or((coefficient, ""), |parts| parts);
    if (whole.is_empty() && fraction.is_empty())
        || !whole
            .bytes()
            .chain(fraction.bytes())
            .all(|byte| byte.is_ascii_digit())
    {
        return Err(Sh3dError::JavaSerialization(format!(
            "invalid BigDecimal value {value:?}"
        )));
    }
    let scale = i32::try_from(fraction.len())
        .ok()
        .and_then(|fraction| fraction.checked_sub(exponent))
        .ok_or_else(|| {
            Sh3dError::JavaSerialization(format!("BigDecimal scale overflow for {value:?}"))
        })?;
    let digits = whole.bytes().chain(fraction.bytes());
    let mut magnitude = Vec::<u8>::new();
    for digit in digits {
        multiply_add_decimal(&mut magnitude, digit - b'0');
    }
    while magnitude.first() == Some(&0) {
        magnitude.remove(0);
    }
    let signum = if magnitude.is_empty() {
        0
    } else if negative {
        -1
    } else {
        1
    };
    Ok(ParsedDecimal {
        signum,
        scale,
        magnitude,
    })
}

fn multiply_add_decimal(bytes: &mut Vec<u8>, digit: u8) {
    let mut carry = u16::from(digit);
    for byte in bytes.iter_mut().rev() {
        let value = u16::from(*byte) * 10 + carry;
        *byte = value as u8;
        carry = value >> 8;
    }
    if carry != 0 {
        bytes.insert(0, carry as u8);
    } else if bytes.is_empty() && digit != 0 {
        bytes.push(digit);
    }
}

fn shelf_has_box(shelf: &Shelf) -> bool {
    shelf.x_lower.is_some()
        && shelf.y_lower.is_some()
        && shelf.z_lower.is_some()
        && shelf.x_upper.is_some()
        && shelf.y_upper.is_some()
        && shelf.z_upper.is_some()
}

fn has_url_scheme(value: &str) -> bool {
    value.split_once(':').is_some_and(|(scheme, _)| {
        !scheme.is_empty()
            && scheme
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'+' | b'-' | b'.'))
    })
}

fn split_host_port(authority: &str) -> (&str, i32) {
    authority
        .rsplit_once(':')
        .and_then(|(host, port)| port.parse::<i32>().ok().map(|port| (host, port)))
        .unwrap_or((authority, -1))
}

fn java_string_cmp(left: &str, right: &str) -> std::cmp::Ordering {
    left.encode_utf16().cmp(right.encode_utf16())
}

/// Encodes a current `HomePrint` as a standalone Java-serialized model object.
///
/// Printed level references belong to the containing Home identity graph and
/// are therefore rejected until the complete current `Home` graph projector is
/// wired. `None` (Java's “all levels”) is fully supported.
pub fn write_home_print_java_object(value: &HomePrint) -> Result<Vec<u8>, Sh3dError> {
    if value.printed_level_ids.is_some() {
        return Err(Sh3dError::JavaSerialization(
            "current HomePrint Java writer requires the containing Home graph for printedLevels"
                .to_owned(),
        ));
    }
    let mut handles = descriptor_nodes();
    let orientation = handles.len();
    handles.push(JavaNode::Enum {
        class_desc: PAPER_ORIENTATION_DESC,
        constant: match value.paper_orientation {
            PaperOrientation::Portrait => "PORTRAIT",
            PaperOrientation::Landscape => "LANDSCAPE",
            PaperOrientation::ReverseLandscape => "REVERSE_LANDSCAPE",
        }
        .to_owned(),
    });
    let footer = string_value(&mut handles, value.footer_format.as_deref());
    let header = string_value(&mut handles, value.header_format.as_deref());
    let plan_scale = match value.plan_scale {
        Some(value) => {
            let handle = handles.len();
            handles.push(JavaNode::Object {
                class_desc: FLOAT_DESC,
                data: vec![
                    JavaClassData {
                        class_desc: NUMBER_DESC,
                        fields: BTreeMap::new(),
                        annotations: Vec::new(),
                    },
                    JavaClassData {
                        class_desc: FLOAT_DESC,
                        fields: BTreeMap::from([("value".to_owned(), JavaValue::Float(value))]),
                        annotations: Vec::new(),
                    },
                ],
            });
            JavaValue::Handle(handle)
        }
        None => JavaValue::Null,
    };
    let root = handles.len();
    handles.push(JavaNode::Object {
        class_desc: HOME_PRINT_DESC,
        data: vec![JavaClassData {
            class_desc: HOME_PRINT_DESC,
            fields: BTreeMap::from([
                (
                    "furniturePrinted".to_owned(),
                    JavaValue::Boolean(value.furniture_printed),
                ),
                (
                    "paperBottomMargin".to_owned(),
                    JavaValue::Float(value.paper_bottom_margin),
                ),
                (
                    "paperHeight".to_owned(),
                    JavaValue::Float(value.paper_height),
                ),
                (
                    "paperLeftMargin".to_owned(),
                    JavaValue::Float(value.paper_left_margin),
                ),
                (
                    "paperRightMargin".to_owned(),
                    JavaValue::Float(value.paper_right_margin),
                ),
                (
                    "paperTopMargin".to_owned(),
                    JavaValue::Float(value.paper_top_margin),
                ),
                ("paperWidth".to_owned(), JavaValue::Float(value.paper_width)),
                (
                    "planPrinted".to_owned(),
                    JavaValue::Boolean(value.plan_printed),
                ),
                (
                    "view3DPrinted".to_owned(),
                    JavaValue::Boolean(value.view_3d_printed),
                ),
                ("footerFormat".to_owned(), footer),
                ("headerFormat".to_owned(), header),
                (
                    "paperOrientation".to_owned(),
                    JavaValue::Handle(orientation),
                ),
                ("planScale".to_owned(), plan_scale),
                ("printedLevels".to_owned(), JavaValue::Null),
            ]),
            annotations: Vec::new(),
        }],
    });
    encode_java_stream(
        &JavaStream {
            root: JavaValue::Handle(root),
            handles,
        },
        JavaStreamLimits::default(),
    )
}

/// Encodes a current `Level` as a standalone Java-serialized model object.
///
/// Background images and content-valued custom properties contain additional
/// object graphs that aren't yet projected by the current writer. Refusing
/// those values is intentional: a binary compatibility entry must never
/// silently discard content that the XML entry preserves.
pub fn write_level_java_object(value: &Level) -> Result<Vec<u8>, Sh3dError> {
    if value.background_image.is_some() {
        return Err(Sh3dError::JavaSerialization(
            "current Level Java writer doesn't yet project BackgroundImage".to_owned(),
        ));
    }
    let mut handles = descriptor_nodes();
    let home_object_data =
        home_object_class_data(&mut handles, value.id.as_str(), &value.properties)?;
    let name = string_value(&mut handles, Some(&value.name));
    let root = handles.len();
    handles.push(JavaNode::Object {
        class_desc: LEVEL_DESC,
        data: vec![
            home_object_data,
            JavaClassData {
                class_desc: LEVEL_DESC,
                fields: BTreeMap::from([
                    ("elevation".to_owned(), JavaValue::Float(value.elevation)),
                    (
                        "elevationIndex".to_owned(),
                        JavaValue::Int(value.elevation_index),
                    ),
                    (
                        "floorThickness".to_owned(),
                        JavaValue::Float(value.floor_thickness),
                    ),
                    ("height".to_owned(), JavaValue::Float(value.height)),
                    ("viewable".to_owned(), JavaValue::Boolean(value.viewable)),
                    ("visible".to_owned(), JavaValue::Boolean(value.visible)),
                    ("backgroundImage".to_owned(), JavaValue::Null),
                    ("name".to_owned(), name),
                ]),
                annotations: Vec::new(),
            },
        ],
    });
    encode_java_stream(
        &JavaStream {
            root: JavaValue::Handle(root),
            handles,
        },
        JavaStreamLimits::default(),
    )
}

/// Encodes a current `Camera` or `ObserverCamera` as a standalone
/// Java-serialized model object.
pub fn write_camera_java_object(value: &Camera) -> Result<Vec<u8>, Sh3dError> {
    let mut handles = descriptor_nodes();
    let root = push_camera_node(&mut handles, value)?;
    encode_java_stream(
        &JavaStream {
            root: JavaValue::Handle(root),
            handles,
        },
        JavaStreamLimits::default(),
    )
}

fn push_camera_node(handles: &mut Vec<JavaNode>, value: &Camera) -> Result<usize, Sh3dError> {
    let home_object_data = home_object_class_data(handles, value.id.as_str(), &value.properties)?;
    let lens_name = match value.lens {
        CameraLens::Pinhole => JavaValue::Null,
        CameraLens::Normal => string_value(handles, Some("NORMAL")),
        CameraLens::Fisheye => string_value(handles, Some("FISHEYE")),
        CameraLens::Spherical => string_value(handles, Some("SPHERICAL")),
    };
    let name = string_value(handles, value.name.as_deref());
    let renderer = string_value(handles, value.renderer.as_deref());
    let class_desc = match value.kind {
        CameraKind::Top => CAMERA_DESC,
        CameraKind::Observer => OBSERVER_CAMERA_DESC,
    };
    let mut data = vec![
        home_object_data,
        JavaClassData {
            class_desc: CAMERA_DESC,
            fields: BTreeMap::from([
                (
                    "fieldOfView".to_owned(),
                    JavaValue::Float(value.field_of_view),
                ),
                ("pitch".to_owned(), JavaValue::Float(value.pitch)),
                ("time".to_owned(), JavaValue::Long(value.time)),
                ("x".to_owned(), JavaValue::Float(value.x)),
                ("y".to_owned(), JavaValue::Float(value.y)),
                ("yaw".to_owned(), JavaValue::Float(value.yaw)),
                ("z".to_owned(), JavaValue::Float(value.z)),
                ("lensName".to_owned(), lens_name),
                ("name".to_owned(), name),
                ("renderer".to_owned(), renderer),
            ]),
            annotations: Vec::new(),
        },
    ];
    if value.kind == CameraKind::Observer {
        data.push(JavaClassData {
            class_desc: OBSERVER_CAMERA_DESC,
            fields: BTreeMap::from([(
                "fixedSize".to_owned(),
                JavaValue::Boolean(value.fixed_size),
            )]),
            annotations: Vec::new(),
        });
    }
    let root = handles.len();
    handles.push(JavaNode::Object { class_desc, data });
    Ok(root)
}

/// Encodes a current `HomeEnvironment` as a standalone Java-serialized model
/// object.
///
/// Texture graphs are refused until content identity is wired into the
/// containing Home projector. Camera paths are emitted as identity-preserving
/// Java `ArrayList` graphs.
pub fn write_home_environment_java_object(value: &HomeEnvironment) -> Result<Vec<u8>, Sh3dError> {
    if value.ground_texture.is_some() || value.sky_texture.is_some() {
        return Err(Sh3dError::JavaSerialization(
            "current HomeEnvironment Java writer doesn't yet project HomeTexture".to_owned(),
        ));
    }
    let mut handles = descriptor_nodes();
    let home_object_data =
        home_object_class_data(&mut handles, value.id.as_str(), &value.properties)?;
    let drawing_mode = handles.len();
    handles.push(JavaNode::Enum {
        class_desc: DRAWING_MODE_DESC,
        constant: match value.drawing_mode {
            DrawingMode::Fill => "FILL",
            DrawingMode::Outline => "OUTLINE",
            DrawingMode::FillAndOutline => "FILL_AND_OUTLINE",
        }
        .to_owned(),
    });
    let photo_aspect_ratio_name = if value.photo_aspect_ratio == AspectRatio::View3dRatio {
        JavaValue::Null
    } else {
        let name = aspect_ratio_name(value.photo_aspect_ratio);
        string_value(&mut handles, Some(name))
    };
    let video_aspect_ratio_name = if value.video_aspect_ratio == AspectRatio::Ratio4To3 {
        JavaValue::Null
    } else {
        let name = aspect_ratio_name(value.video_aspect_ratio);
        string_value(&mut handles, Some(name))
    };
    let mut camera_values = Vec::with_capacity(value.camera_path.len());
    for camera in &value.camera_path {
        camera_values.push(JavaValue::Handle(push_camera_node(&mut handles, camera)?));
    }
    let camera_path = push_array_list(&mut handles, camera_values)?;
    let root = handles.len();
    handles.push(JavaNode::Object {
        class_desc: HOME_ENVIRONMENT_DESC,
        data: vec![
            home_object_data,
            JavaClassData {
                class_desc: HOME_ENVIRONMENT_DESC,
                fields: BTreeMap::from([
                    (
                        "allLevelsVisible".to_owned(),
                        JavaValue::Boolean(value.all_levels_visible),
                    ),
                    (
                        "backgroundImageVisibleOnGround3D".to_owned(),
                        JavaValue::Boolean(value.background_image_visible_on_ground_3d),
                    ),
                    (
                        "ceilingLightColor".to_owned(),
                        JavaValue::Int(value.ceiling_light_color as i32),
                    ),
                    (
                        "groundColor".to_owned(),
                        JavaValue::Int(value.ground_color as i32),
                    ),
                    (
                        "lightColor".to_owned(),
                        JavaValue::Int(value.light_color as i32),
                    ),
                    (
                        "observerCameraElevationAdjusted".to_owned(),
                        JavaValue::Boolean(value.observer_camera_elevation_adjusted),
                    ),
                    (
                        "photoHeight".to_owned(),
                        JavaValue::Int(java_int(value.photo_height, "photoHeight")?),
                    ),
                    (
                        "photoQuality".to_owned(),
                        JavaValue::Int(java_int(value.photo_quality, "photoQuality")?),
                    ),
                    (
                        "photoWidth".to_owned(),
                        JavaValue::Int(java_int(value.photo_width, "photoWidth")?),
                    ),
                    (
                        "skyColor".to_owned(),
                        JavaValue::Int(value.sky_color as i32),
                    ),
                    (
                        "subpartSizeUnderLight".to_owned(),
                        JavaValue::Float(value.subpart_size_under_light),
                    ),
                    (
                        "videoFrameRate".to_owned(),
                        JavaValue::Int(java_int(value.video_frame_rate, "videoFrameRate")?),
                    ),
                    (
                        "videoQuality".to_owned(),
                        JavaValue::Int(java_int(value.video_quality, "videoQuality")?),
                    ),
                    ("videoSpeed".to_owned(), JavaValue::Float(value.video_speed)),
                    (
                        "videoWidth".to_owned(),
                        JavaValue::Int(java_int(value.video_width, "videoWidth")?),
                    ),
                    ("wallsAlpha".to_owned(), JavaValue::Float(value.walls_alpha)),
                    ("cameraPath".to_owned(), JavaValue::Handle(camera_path)),
                    ("drawingMode".to_owned(), JavaValue::Handle(drawing_mode)),
                    ("groundTexture".to_owned(), JavaValue::Null),
                    ("photoAspectRatioName".to_owned(), photo_aspect_ratio_name),
                    ("skyTexture".to_owned(), JavaValue::Null),
                    ("videoAspectRatioName".to_owned(), video_aspect_ratio_name),
                ]),
                annotations: Vec::new(),
            },
        ],
    });
    encode_java_stream(
        &JavaStream {
            root: JavaValue::Handle(root),
            handles,
        },
        JavaStreamLimits::default(),
    )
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

fn java_int(value: u32, field_name: &str) -> Result<i32, Sh3dError> {
    i32::try_from(value).map_err(|_| {
        Sh3dError::JavaSerialization(format!(
            "current {field_name} value {value} doesn't fit Java int"
        ))
    })
}

fn push_array_list(
    handles: &mut Vec<JavaNode>,
    values: Vec<JavaValue>,
) -> Result<usize, Sh3dError> {
    let size = i32::try_from(values.len()).map_err(|_| {
        Sh3dError::JavaSerialization(format!(
            "current ArrayList length {} doesn't fit Java int",
            values.len()
        ))
    })?;
    let mut annotations = Vec::with_capacity(values.len() + 1);
    annotations.push(JavaAnnotation::Block(size.to_be_bytes().to_vec()));
    annotations.extend(values.into_iter().map(JavaAnnotation::Value));
    let handle = handles.len();
    handles.push(JavaNode::Object {
        class_desc: ARRAY_LIST_DESC,
        data: vec![JavaClassData {
            class_desc: ARRAY_LIST_DESC,
            fields: BTreeMap::from([("size".to_owned(), JavaValue::Int(size))]),
            annotations,
        }],
    });
    Ok(handle)
}

fn home_object_class_data(
    handles: &mut Vec<JavaNode>,
    id: &str,
    properties: &BTreeMap<String, PropertyValue>,
) -> Result<JavaClassData, Sh3dError> {
    let id = string_value(handles, Some(id));
    let properties = push_properties_map(handles, properties)?;
    Ok(JavaClassData {
        class_desc: HOME_OBJECT_DESC,
        fields: BTreeMap::from([("id".to_owned(), id), ("properties".to_owned(), properties)]),
        annotations: Vec::new(),
    })
}

fn push_properties_map(
    handles: &mut Vec<JavaNode>,
    properties: &BTreeMap<String, PropertyValue>,
) -> Result<JavaValue, Sh3dError> {
    if properties.is_empty() {
        return Ok(JavaValue::Null);
    }
    let mut entries = Vec::with_capacity(properties.len());
    for (name, value) in properties {
        let PropertyValue::String(value) = value else {
            return Err(Sh3dError::JavaSerialization(format!(
                "current HomeObject Java writer doesn't yet project content property {name:?}"
            )));
        };
        entries.push((name.as_str(), value.as_str()));
    }
    if let [(name, value)] = entries.as_slice() {
        let key = string_value(handles, Some(name));
        let value = string_value(handles, Some(value));
        let handle = handles.len();
        handles.push(JavaNode::Object {
            class_desc: SINGLETON_MAP_DESC,
            data: vec![JavaClassData {
                class_desc: SINGLETON_MAP_DESC,
                fields: BTreeMap::from([("k".to_owned(), key), ("v".to_owned(), value)]),
                annotations: Vec::new(),
            }],
        });
        return Ok(JavaValue::Handle(handle));
    }

    let (capacity, threshold) = java_hash_map_capacity(entries.len())?;
    entries.sort_by_key(|(name, _)| java_string_bucket(name, capacity));
    let mut annotations = Vec::with_capacity(entries.len() * 2 + 1);
    let mut header = Vec::with_capacity(8);
    header.extend_from_slice(&capacity.to_be_bytes());
    header.extend_from_slice(&(entries.len() as i32).to_be_bytes());
    annotations.push(JavaAnnotation::Block(header));
    for (name, value) in entries {
        annotations.push(JavaAnnotation::Value(string_value(handles, Some(name))));
        annotations.push(JavaAnnotation::Value(string_value(handles, Some(value))));
    }
    let handle = handles.len();
    handles.push(JavaNode::Object {
        class_desc: HASH_MAP_DESC,
        data: vec![JavaClassData {
            class_desc: HASH_MAP_DESC,
            fields: BTreeMap::from([
                ("loadFactor".to_owned(), JavaValue::Float(0.75)),
                ("threshold".to_owned(), JavaValue::Int(threshold)),
            ]),
            annotations,
        }],
    });
    Ok(JavaValue::Handle(handle))
}

fn java_hash_map_capacity(size: usize) -> Result<(i32, i32), Sh3dError> {
    let size = i32::try_from(size).map_err(|_| {
        Sh3dError::JavaSerialization("current properties count doesn't fit Java int".to_owned())
    })?;
    let mut capacity = 2_i32;
    let mut threshold = 1_i32;
    while size > threshold {
        capacity = capacity.checked_mul(2).ok_or_else(|| {
            Sh3dError::JavaSerialization("current HashMap capacity overflow".to_owned())
        })?;
        if capacity > 1 << 30 {
            return Err(Sh3dError::JavaSerialization(
                "current HashMap capacity exceeds Java maximum".to_owned(),
            ));
        }
        threshold = capacity - capacity / 4;
    }
    Ok((capacity, threshold))
}

fn java_string_bucket(value: &str, capacity: i32) -> i32 {
    let mut hash = 0_i32;
    for code_unit in value.encode_utf16() {
        hash = hash.wrapping_mul(31).wrapping_add(i32::from(code_unit));
    }
    let spread = (hash as u32) ^ ((hash as u32) >> 16);
    ((capacity - 1) as u32 & spread) as i32
}

fn string_value(handles: &mut Vec<JavaNode>, value: Option<&str>) -> JavaValue {
    match value {
        Some(value) => {
            let handle = handles.len();
            handles.push(JavaNode::String(value.to_owned()));
            JavaValue::Handle(handle)
        }
        None => JavaValue::Null,
    }
}

fn descriptor_nodes() -> Vec<JavaNode> {
    vec![
        JavaNode::ClassDesc(JavaClassDesc {
            name: "com.eteks.sweethome3d.model.HomePrint".to_owned(),
            serial_version_uid: -2_868_070_768_300_325_498,
            flags: SC_SERIALIZABLE,
            fields: vec![
                field(b'Z', "furniturePrinted", None),
                field(b'F', "paperBottomMargin", None),
                field(b'F', "paperHeight", None),
                field(b'F', "paperLeftMargin", None),
                field(b'F', "paperRightMargin", None),
                field(b'F', "paperTopMargin", None),
                field(b'F', "paperWidth", None),
                field(b'Z', "planPrinted", None),
                field(b'Z', "view3DPrinted", None),
                field(b'L', "footerFormat", Some("Ljava/lang/String;")),
                field(b'L', "headerFormat", Some("Ljava/lang/String;")),
                field(
                    b'L',
                    "paperOrientation",
                    Some("Lcom/eteks/sweethome3d/model/HomePrint$PaperOrientation;"),
                ),
                field(b'L', "planScale", Some("Ljava/lang/Float;")),
                field(b'L', "printedLevels", Some("Ljava/util/List;")),
            ],
            annotations: Vec::new(),
            super_desc: None,
        }),
        JavaNode::ClassDesc(JavaClassDesc {
            name: "com.eteks.sweethome3d.model.HomePrint$PaperOrientation".to_owned(),
            serial_version_uid: 0,
            flags: SC_SERIALIZABLE | SC_ENUM,
            fields: Vec::new(),
            annotations: Vec::new(),
            super_desc: Some(ENUM_DESC),
        }),
        JavaNode::ClassDesc(JavaClassDesc {
            name: "java.lang.Enum".to_owned(),
            serial_version_uid: 0,
            flags: SC_SERIALIZABLE | SC_ENUM,
            fields: Vec::new(),
            annotations: Vec::new(),
            super_desc: None,
        }),
        JavaNode::ClassDesc(JavaClassDesc {
            name: "java.lang.Float".to_owned(),
            serial_version_uid: -2_671_257_302_660_747_028,
            flags: SC_SERIALIZABLE,
            fields: vec![field(b'F', "value", None)],
            annotations: Vec::new(),
            super_desc: Some(NUMBER_DESC),
        }),
        JavaNode::ClassDesc(JavaClassDesc {
            name: "java.lang.Number".to_owned(),
            serial_version_uid: -8_742_448_824_652_078_965,
            flags: SC_SERIALIZABLE,
            fields: Vec::new(),
            annotations: Vec::new(),
            super_desc: None,
        }),
        JavaNode::ClassDesc(JavaClassDesc {
            name: "com.eteks.sweethome3d.model.Level".to_owned(),
            serial_version_uid: 1,
            flags: SC_SERIALIZABLE,
            fields: vec![
                field(b'F', "elevation", None),
                field(b'I', "elevationIndex", None),
                field(b'F', "floorThickness", None),
                field(b'F', "height", None),
                field(b'Z', "viewable", None),
                field(b'Z', "visible", None),
                field(
                    b'L',
                    "backgroundImage",
                    Some("Lcom/eteks/sweethome3d/model/BackgroundImage;"),
                ),
                field(b'L', "name", Some("Ljava/lang/String;")),
            ],
            annotations: Vec::new(),
            super_desc: Some(HOME_OBJECT_DESC),
        }),
        JavaNode::ClassDesc(JavaClassDesc {
            name: "com.eteks.sweethome3d.model.HomeObject".to_owned(),
            serial_version_uid: 1,
            flags: SC_SERIALIZABLE,
            fields: vec![
                field(b'L', "id", Some("Ljava/lang/String;")),
                field(b'L', "properties", Some("Ljava/util/Map;")),
            ],
            annotations: Vec::new(),
            super_desc: None,
        }),
        JavaNode::ClassDesc(JavaClassDesc {
            name: "com.eteks.sweethome3d.model.Camera".to_owned(),
            serial_version_uid: 1,
            flags: SC_SERIALIZABLE,
            fields: vec![
                field(b'F', "fieldOfView", None),
                field(b'F', "pitch", None),
                field(b'J', "time", None),
                field(b'F', "x", None),
                field(b'F', "y", None),
                field(b'F', "yaw", None),
                field(b'F', "z", None),
                field(b'L', "lensName", Some("Ljava/lang/String;")),
                field(b'L', "name", Some("Ljava/lang/String;")),
                field(b'L', "renderer", Some("Ljava/lang/String;")),
            ],
            annotations: Vec::new(),
            super_desc: Some(HOME_OBJECT_DESC),
        }),
        JavaNode::ClassDesc(JavaClassDesc {
            name: "com.eteks.sweethome3d.model.ObserverCamera".to_owned(),
            serial_version_uid: 1,
            flags: SC_SERIALIZABLE,
            fields: vec![field(b'Z', "fixedSize", None)],
            annotations: Vec::new(),
            super_desc: Some(CAMERA_DESC),
        }),
        JavaNode::ClassDesc(JavaClassDesc {
            name: "com.eteks.sweethome3d.model.HomeEnvironment".to_owned(),
            serial_version_uid: 1,
            flags: SC_SERIALIZABLE,
            fields: vec![
                field(b'Z', "allLevelsVisible", None),
                field(b'Z', "backgroundImageVisibleOnGround3D", None),
                field(b'I', "ceilingLightColor", None),
                field(b'I', "groundColor", None),
                field(b'I', "lightColor", None),
                field(b'Z', "observerCameraElevationAdjusted", None),
                field(b'I', "photoHeight", None),
                field(b'I', "photoQuality", None),
                field(b'I', "photoWidth", None),
                field(b'I', "skyColor", None),
                field(b'F', "subpartSizeUnderLight", None),
                field(b'I', "videoFrameRate", None),
                field(b'I', "videoQuality", None),
                field(b'F', "videoSpeed", None),
                field(b'I', "videoWidth", None),
                field(b'F', "wallsAlpha", None),
                field(b'L', "cameraPath", Some("Ljava/util/List;")),
                field(
                    b'L',
                    "drawingMode",
                    Some("Lcom/eteks/sweethome3d/model/HomeEnvironment$DrawingMode;"),
                ),
                field(
                    b'L',
                    "groundTexture",
                    Some("Lcom/eteks/sweethome3d/model/HomeTexture;"),
                ),
                field(b'L', "photoAspectRatioName", Some("Ljava/lang/String;")),
                field(
                    b'L',
                    "skyTexture",
                    Some("Lcom/eteks/sweethome3d/model/HomeTexture;"),
                ),
                field(b'L', "videoAspectRatioName", Some("Ljava/lang/String;")),
            ],
            annotations: Vec::new(),
            super_desc: Some(HOME_OBJECT_DESC),
        }),
        JavaNode::ClassDesc(JavaClassDesc {
            name: "com.eteks.sweethome3d.model.HomeEnvironment$DrawingMode".to_owned(),
            serial_version_uid: 0,
            flags: SC_SERIALIZABLE | SC_ENUM,
            fields: Vec::new(),
            annotations: Vec::new(),
            super_desc: Some(ENUM_DESC),
        }),
        JavaNode::ClassDesc(JavaClassDesc {
            name: "java.util.ArrayList".to_owned(),
            serial_version_uid: 8_683_452_581_122_892_189,
            flags: SC_SERIALIZABLE | SC_WRITE_METHOD,
            fields: vec![field(b'I', "size", None)],
            annotations: Vec::new(),
            super_desc: None,
        }),
        JavaNode::ClassDesc(JavaClassDesc {
            name: "java.util.HashMap".to_owned(),
            serial_version_uid: 362_498_820_763_181_265,
            flags: SC_SERIALIZABLE | SC_WRITE_METHOD,
            fields: vec![
                field(b'F', "loadFactor", None),
                field(b'I', "threshold", None),
            ],
            annotations: Vec::new(),
            super_desc: None,
        }),
        JavaNode::ClassDesc(JavaClassDesc {
            name: "java.util.Collections$SingletonMap".to_owned(),
            serial_version_uid: -6_979_724_477_215_052_911,
            flags: SC_SERIALIZABLE,
            fields: vec![
                field(b'L', "k", Some("Ljava/lang/Object;")),
                field(b'L', "v", Some("Ljava/lang/Object;")),
            ],
            annotations: Vec::new(),
            super_desc: None,
        }),
        class_descriptor(
            "com.eteks.sweethome3d.model.Home",
            1,
            SC_SERIALIZABLE | SC_WRITE_METHOD,
            vec![
                field(b'Z', "basePlanLocked", None),
                field(b'Z', "furnitureDescendingSorted", None),
                field(b'I', "groundColor", None),
                field(b'I', "lightColor", None),
                field(b'I', "skyColor", None),
                field(b'J', "version", None),
                field(b'F', "wallHeight", None),
                field(b'F', "wallsAlpha", None),
                field(
                    b'L',
                    "backgroundImage",
                    Some("Lcom/eteks/sweethome3d/model/BackgroundImage;"),
                ),
                field(b'L', "camera", Some("Lcom/eteks/sweethome3d/model/Camera;")),
                field(
                    b'L',
                    "compass",
                    Some("Lcom/eteks/sweethome3d/model/Compass;"),
                ),
                field(b'L', "dimensionLines", Some("Ljava/util/List;")),
                field(
                    b'L',
                    "environment",
                    Some("Lcom/eteks/sweethome3d/model/HomeEnvironment;"),
                ),
                field(b'L', "furniture", Some("Ljava/util/List;")),
                field(
                    b'L',
                    "furnitureSortedProperty",
                    Some("Lcom/eteks/sweethome3d/model/HomePieceOfFurniture$SortableProperty;"),
                ),
                field(
                    b'L',
                    "furnitureSortedPropertyName",
                    Some("Ljava/lang/String;"),
                ),
                field(b'L', "furnitureVisibleProperties", Some("Ljava/util/List;")),
                field(
                    b'L',
                    "furnitureVisiblePropertyNames",
                    Some("Ljava/util/List;"),
                ),
                field(
                    b'L',
                    "furnitureWithDoorsAndWindows",
                    Some("Ljava/util/List;"),
                ),
                field(b'L', "furnitureWithGroups", Some("Ljava/util/List;")),
                field(
                    b'L',
                    "groundTexture",
                    Some("Lcom/eteks/sweethome3d/model/HomeTexture;"),
                ),
                field(b'L', "labels", Some("Ljava/util/List;")),
                field(b'L', "levels", Some("Ljava/util/List;")),
                field(b'L', "name", Some("Ljava/lang/String;")),
                field(
                    b'L',
                    "observerCamera",
                    Some("Lcom/eteks/sweethome3d/model/ObserverCamera;"),
                ),
                field(b'L', "polylines", Some("Ljava/util/List;")),
                field(
                    b'L',
                    "print",
                    Some("Lcom/eteks/sweethome3d/model/HomePrint;"),
                ),
                field(b'L', "properties", Some("Ljava/util/Map;")),
                field(b'L', "rooms", Some("Ljava/util/List;")),
                field(
                    b'L',
                    "selectedLevel",
                    Some("Lcom/eteks/sweethome3d/model/Level;"),
                ),
                field(b'L', "storedCameras", Some("Ljava/util/List;")),
                field(
                    b'L',
                    "topCamera",
                    Some("Lcom/eteks/sweethome3d/model/Camera;"),
                ),
                field(b'L', "visualProperties", Some("Ljava/util/Map;")),
                field(b'L', "walls", Some("Ljava/util/List;")),
            ],
            None,
        ),
        class_descriptor(
            "com.eteks.sweethome3d.model.Compass",
            1,
            SC_SERIALIZABLE,
            vec![
                field(b'F', "diameter", None),
                field(b'F', "latitude", None),
                field(b'F', "longitude", None),
                field(b'F', "northDirection", None),
                field(b'Z', "visible", None),
                field(b'F', "x", None),
                field(b'F', "y", None),
                field(b'L', "timeZone", Some("Ljava/util/TimeZone;")),
            ],
            Some(HOME_OBJECT_DESC),
        ),
        class_descriptor(
            "java.util.TimeZone",
            3_581_463_369_166_924_961,
            SC_SERIALIZABLE,
            vec![field(b'L', "ID", Some("Ljava/lang/String;"))],
            None,
        ),
        class_descriptor(
            "java.util.SimpleTimeZone",
            -403_250_971_215_465_050,
            SC_SERIALIZABLE | SC_WRITE_METHOD,
            vec![
                field(b'I', "dstSavings", None),
                field(b'I', "endDay", None),
                field(b'I', "endDayOfWeek", None),
                field(b'I', "endMode", None),
                field(b'I', "endMonth", None),
                field(b'I', "endTime", None),
                field(b'I', "endTimeMode", None),
                field(b'I', "rawOffset", None),
                field(b'I', "serialVersionOnStream", None),
                field(b'I', "startDay", None),
                field(b'I', "startDayOfWeek", None),
                field(b'I', "startMode", None),
                field(b'I', "startMonth", None),
                field(b'I', "startTime", None),
                field(b'I', "startTimeMode", None),
                field(b'I', "startYear", None),
                field(b'Z', "useDaylight", None),
                field(b'[', "monthLength", Some("[B")),
            ],
            Some(TIME_ZONE_DESC),
        ),
        class_descriptor(
            "com.eteks.sweethome3d.model.BackgroundImage",
            1,
            SC_SERIALIZABLE,
            vec![
                field(b'Z', "invisible", None),
                field(b'F', "scaleDistance", None),
                field(b'F', "scaleDistanceXEnd", None),
                field(b'F', "scaleDistanceXStart", None),
                field(b'F', "scaleDistanceYEnd", None),
                field(b'F', "scaleDistanceYStart", None),
                field(b'F', "xOrigin", None),
                field(b'F', "yOrigin", None),
                field(b'L', "image", Some("Lcom/eteks/sweethome3d/model/Content;")),
            ],
            None,
        ),
        class_descriptor(
            "com.eteks.sweethome3d.model.HomePieceOfFurniture",
            1,
            SC_SERIALIZABLE,
            vec![
                field(b'F', "angle", None),
                field(b'Z', "backFaceShown", None),
                field(b'Z', "deformable", None),
                field(b'F', "depth", None),
                field(b'F', "depthInPlan", None),
                field(b'Z', "doorOrWindow", None),
                field(b'F', "dropOnTopElevation", None),
                field(b'F', "elevation", None),
                field(b'F', "height", None),
                field(b'F', "heightInPlan", None),
                field(b'Z', "horizontallyRotatable", None),
                field(b'Z', "modelCenteredAtOrigin", None),
                field(b'I', "modelFlags", None),
                field(b'Z', "modelMirrored", None),
                field(b'Z', "movable", None),
                field(b'F', "nameAngle", None),
                field(b'Z', "nameVisible", None),
                field(b'F', "nameXOffset", None),
                field(b'F', "nameYOffset", None),
                field(b'F', "pitch", None),
                field(b'Z', "resizable", None),
                field(b'F', "roll", None),
                field(b'Z', "texturable", None),
                field(b'Z', "visible", None),
                field(b'F', "width", None),
                field(b'F', "widthInPlan", None),
                field(b'F', "x", None),
                field(b'F', "y", None),
                field(b'L', "catalogId", Some("Ljava/lang/String;")),
                field(b'L', "color", Some("Ljava/lang/Integer;")),
                field(b'L', "creator", Some("Ljava/lang/String;")),
                field(b'L', "currency", Some("Ljava/lang/String;")),
                field(b'L', "description", Some("Ljava/lang/String;")),
                field(b'L', "icon", Some("Lcom/eteks/sweethome3d/model/Content;")),
                field(b'L', "information", Some("Ljava/lang/String;")),
                field(b'L', "level", Some("Lcom/eteks/sweethome3d/model/Level;")),
                field(b'L', "license", Some("Ljava/lang/String;")),
                field(b'L', "model", Some("Lcom/eteks/sweethome3d/model/Content;")),
                field(
                    b'[',
                    "modelMaterials",
                    Some("[Lcom/eteks/sweethome3d/model/HomeMaterial;"),
                ),
                field(b'[', "modelRotation", Some("[[F")),
                field(b'L', "modelSize", Some("Ljava/lang/Long;")),
                field(
                    b'[',
                    "modelTransformations",
                    Some("[Lcom/eteks/sweethome3d/model/Transformation;"),
                ),
                field(b'L', "name", Some("Ljava/lang/String;")),
                field(
                    b'L',
                    "nameStyle",
                    Some("Lcom/eteks/sweethome3d/model/TextStyle;"),
                ),
                field(
                    b'L',
                    "planIcon",
                    Some("Lcom/eteks/sweethome3d/model/Content;"),
                ),
                field(b'L', "price", Some("Ljava/math/BigDecimal;")),
                field(b'L', "shininess", Some("Ljava/lang/Float;")),
                field(b'L', "staircaseCutOutShape", Some("Ljava/lang/String;")),
                field(
                    b'L',
                    "texture",
                    Some("Lcom/eteks/sweethome3d/model/HomeTexture;"),
                ),
                field(
                    b'L',
                    "valueAddedTaxPercentage",
                    Some("Ljava/math/BigDecimal;"),
                ),
            ],
            Some(HOME_OBJECT_DESC),
        ),
        class_descriptor(
            "com.eteks.sweethome3d.model.HomeDoorOrWindow",
            1,
            SC_SERIALIZABLE,
            vec![
                field(b'Z', "boundToWall", None),
                field(b'Z', "wallCutOutOnBothSides", None),
                field(b'F', "wallDistance", None),
                field(b'F', "wallHeight", None),
                field(b'F', "wallLeft", None),
                field(b'F', "wallThickness", None),
                field(b'F', "wallTop", None),
                field(b'F', "wallWidth", None),
                field(b'Z', "widthDepthDeformable", None),
                field(b'L', "cutOutShape", Some("Ljava/lang/String;")),
                field(b'[', "sashes", Some("[Lcom/eteks/sweethome3d/model/Sash;")),
            ],
            Some(HOME_PIECE_DESC),
        ),
        class_descriptor(
            "com.eteks.sweethome3d.model.HomeLight",
            1,
            SC_SERIALIZABLE,
            vec![
                field(b'F', "power", None),
                field(
                    b'[',
                    "lightSourceMaterialNames",
                    Some("[Ljava/lang/String;"),
                ),
                field(
                    b'[',
                    "lightSources",
                    Some("[Lcom/eteks/sweethome3d/model/LightSource;"),
                ),
            ],
            Some(HOME_PIECE_DESC),
        ),
        class_descriptor(
            "com.eteks.sweethome3d.model.HomeShelfUnit",
            1,
            SC_SERIALIZABLE,
            vec![
                field(
                    b'[',
                    "shelfBoxes",
                    Some("[Lcom/eteks/sweethome3d/model/BoxBounds;"),
                ),
                field(b'[', "shelfElevations", Some("[F")),
            ],
            Some(HOME_PIECE_DESC),
        ),
        class_descriptor(
            "com.eteks.sweethome3d.model.HomeFurnitureGroup",
            1,
            SC_SERIALIZABLE,
            vec![
                field(b'Z', "deformable", None),
                field(b'Z', "doorOrWindow", None),
                field(b'F', "dropOnTopElevation", None),
                field(b'F', "fixedDepth", None),
                field(b'F', "fixedHeight", None),
                field(b'F', "fixedWidth", None),
                field(b'Z', "resizable", None),
                field(b'Z', "texturable", None),
                field(b'L', "currency", Some("Ljava/lang/String;")),
                field(b'L', "furniture", Some("Ljava/util/List;")),
            ],
            Some(HOME_PIECE_DESC),
        ),
        class_descriptor(
            "com.eteks.sweethome3d.model.Wall",
            1,
            SC_SERIALIZABLE,
            vec![
                field(b'F', "leftSideShininess", None),
                field(b'F', "rightSideShininess", None),
                field(b'Z', "symmetric", None),
                field(b'F', "thickness", None),
                field(b'F', "xEnd", None),
                field(b'F', "xStart", None),
                field(b'F', "yEnd", None),
                field(b'F', "yStart", None),
                field(b'L', "arcExtent", Some("Ljava/lang/Float;")),
                field(b'L', "height", Some("Ljava/lang/Float;")),
                field(b'L', "heightAtEnd", Some("Ljava/lang/Float;")),
                field(
                    b'L',
                    "leftSideBaseboard",
                    Some("Lcom/eteks/sweethome3d/model/Baseboard;"),
                ),
                field(b'L', "leftSideColor", Some("Ljava/lang/Integer;")),
                field(
                    b'L',
                    "leftSideTexture",
                    Some("Lcom/eteks/sweethome3d/model/HomeTexture;"),
                ),
                field(b'L', "level", Some("Lcom/eteks/sweethome3d/model/Level;")),
                field(
                    b'L',
                    "pattern",
                    Some("Lcom/eteks/sweethome3d/model/TextureImage;"),
                ),
                field(
                    b'L',
                    "rightSideBaseboard",
                    Some("Lcom/eteks/sweethome3d/model/Baseboard;"),
                ),
                field(b'L', "rightSideColor", Some("Ljava/lang/Integer;")),
                field(
                    b'L',
                    "rightSideTexture",
                    Some("Lcom/eteks/sweethome3d/model/HomeTexture;"),
                ),
                field(b'L', "topColor", Some("Ljava/lang/Integer;")),
                field(
                    b'L',
                    "wallAtEnd",
                    Some("Lcom/eteks/sweethome3d/model/Wall;"),
                ),
                field(
                    b'L',
                    "wallAtStart",
                    Some("Lcom/eteks/sweethome3d/model/Wall;"),
                ),
            ],
            Some(HOME_OBJECT_DESC),
        ),
        class_descriptor(
            "com.eteks.sweethome3d.model.Room",
            1,
            SC_SERIALIZABLE,
            vec![
                field(b'F', "areaAngle", None),
                field(b'Z', "areaVisible", None),
                field(b'F', "areaXOffset", None),
                field(b'F', "areaYOffset", None),
                field(b'Z', "ceilingFlat", None),
                field(b'F', "ceilingShininess", None),
                field(b'Z', "ceilingVisible", None),
                field(b'F', "floorShininess", None),
                field(b'Z', "floorVisible", None),
                field(b'F', "nameAngle", None),
                field(b'F', "nameXOffset", None),
                field(b'F', "nameYOffset", None),
                field(
                    b'L',
                    "areaStyle",
                    Some("Lcom/eteks/sweethome3d/model/TextStyle;"),
                ),
                field(b'L', "ceilingColor", Some("Ljava/lang/Integer;")),
                field(
                    b'L',
                    "ceilingTexture",
                    Some("Lcom/eteks/sweethome3d/model/HomeTexture;"),
                ),
                field(b'L', "floorColor", Some("Ljava/lang/Integer;")),
                field(
                    b'L',
                    "floorTexture",
                    Some("Lcom/eteks/sweethome3d/model/HomeTexture;"),
                ),
                field(b'L', "level", Some("Lcom/eteks/sweethome3d/model/Level;")),
                field(b'L', "name", Some("Ljava/lang/String;")),
                field(
                    b'L',
                    "nameStyle",
                    Some("Lcom/eteks/sweethome3d/model/TextStyle;"),
                ),
                field(b'[', "points", Some("[[F")),
            ],
            Some(HOME_OBJECT_DESC),
        ),
        class_descriptor(
            "com.eteks.sweethome3d.model.Polyline",
            1,
            SC_SERIALIZABLE,
            vec![
                field(b'Z', "closedPath", None),
                field(b'I', "color", None),
                field(b'F', "dashOffset", None),
                field(b'F', "thickness", None),
                field(b'L', "capStyleName", Some("Ljava/lang/String;")),
                field(b'[', "dashPattern", Some("[F")),
                field(b'L', "dashStyleName", Some("Ljava/lang/String;")),
                field(b'L', "elevation", Some("Ljava/lang/Float;")),
                field(b'L', "endArrowStyleName", Some("Ljava/lang/String;")),
                field(b'L', "joinStyleName", Some("Ljava/lang/String;")),
                field(b'L', "level", Some("Lcom/eteks/sweethome3d/model/Level;")),
                field(b'[', "points", Some("[[F")),
                field(b'L', "startArrowStyleName", Some("Ljava/lang/String;")),
            ],
            Some(HOME_OBJECT_DESC),
        ),
        class_descriptor(
            "com.eteks.sweethome3d.model.DimensionLine",
            1,
            SC_SERIALIZABLE,
            vec![
                field(b'F', "elevationEnd", None),
                field(b'F', "elevationStart", None),
                field(b'F', "endMarkSize", None),
                field(b'F', "offset", None),
                field(b'F', "pitch", None),
                field(b'Z', "visibleIn3D", None),
                field(b'F', "xEnd", None),
                field(b'F', "xStart", None),
                field(b'F', "yEnd", None),
                field(b'F', "yStart", None),
                field(b'L', "color", Some("Ljava/lang/Integer;")),
                field(
                    b'L',
                    "lengthStyle",
                    Some("Lcom/eteks/sweethome3d/model/TextStyle;"),
                ),
                field(b'L', "level", Some("Lcom/eteks/sweethome3d/model/Level;")),
            ],
            Some(HOME_OBJECT_DESC),
        ),
        class_descriptor(
            "com.eteks.sweethome3d.model.Label",
            1,
            SC_SERIALIZABLE,
            vec![
                field(b'F', "angle", None),
                field(b'F', "elevation", None),
                field(b'F', "x", None),
                field(b'F', "y", None),
                field(b'L', "color", Some("Ljava/lang/Integer;")),
                field(b'L', "level", Some("Lcom/eteks/sweethome3d/model/Level;")),
                field(b'L', "outlineColor", Some("Ljava/lang/Integer;")),
                field(b'L', "pitch", Some("Ljava/lang/Float;")),
                field(
                    b'L',
                    "style",
                    Some("Lcom/eteks/sweethome3d/model/TextStyle;"),
                ),
                field(b'L', "text", Some("Ljava/lang/String;")),
            ],
            Some(HOME_OBJECT_DESC),
        ),
        class_descriptor(
            "com.eteks.sweethome3d.model.HomeTexture",
            1,
            SC_SERIALIZABLE,
            vec![
                field(b'F', "angle", None),
                field(b'Z', "fittingArea", None),
                field(b'F', "height", None),
                field(b'Z', "leftToRightOriented", None),
                field(b'F', "scale", None),
                field(b'F', "width", None),
                field(b'F', "xOffset", None),
                field(b'F', "yOffset", None),
                field(b'L', "catalogId", Some("Ljava/lang/String;")),
                field(b'L', "creator", Some("Ljava/lang/String;")),
                field(b'L', "image", Some("Lcom/eteks/sweethome3d/model/Content;")),
                field(b'L', "name", Some("Ljava/lang/String;")),
            ],
            None,
        ),
        class_descriptor(
            "com.eteks.sweethome3d.model.Baseboard",
            1,
            SC_SERIALIZABLE,
            vec![
                field(b'F', "height", None),
                field(b'F', "thickness", None),
                field(b'L', "color", Some("Ljava/lang/Integer;")),
                field(
                    b'L',
                    "texture",
                    Some("Lcom/eteks/sweethome3d/model/HomeTexture;"),
                ),
            ],
            None,
        ),
        class_descriptor(
            "com.eteks.sweethome3d.model.TextStyle",
            1,
            SC_SERIALIZABLE,
            vec![
                field(b'Z', "bold", None),
                field(b'F', "fontSize", None),
                field(b'Z', "italic", None),
                field(
                    b'L',
                    "alignment",
                    Some("Lcom/eteks/sweethome3d/model/TextStyle$Alignment;"),
                ),
                field(b'L', "fontName", Some("Ljava/lang/String;")),
            ],
            None,
        ),
        class_descriptor(
            "com.eteks.sweethome3d.model.TextStyle$Alignment",
            0,
            SC_SERIALIZABLE | SC_ENUM,
            Vec::new(),
            Some(ENUM_DESC),
        ),
        class_descriptor(
            "com.eteks.sweethome3d.model.HomeMaterial",
            1,
            SC_SERIALIZABLE,
            vec![
                field(b'L', "color", Some("Ljava/lang/Integer;")),
                field(b'L', "key", Some("Ljava/lang/String;")),
                field(b'L', "name", Some("Ljava/lang/String;")),
                field(b'L', "shininess", Some("Ljava/lang/Float;")),
                field(
                    b'L',
                    "texture",
                    Some("Lcom/eteks/sweethome3d/model/HomeTexture;"),
                ),
            ],
            None,
        ),
        class_descriptor(
            "com.eteks.sweethome3d.model.Transformation",
            1,
            SC_SERIALIZABLE,
            vec![
                field(b'[', "matrix", Some("[[F")),
                field(b'L', "name", Some("Ljava/lang/String;")),
            ],
            None,
        ),
        class_descriptor(
            "com.eteks.sweethome3d.model.Sash",
            1,
            SC_SERIALIZABLE,
            vec![
                field(b'F', "endAngle", None),
                field(b'F', "startAngle", None),
                field(b'F', "width", None),
                field(b'F', "xAxis", None),
                field(b'F', "yAxis", None),
            ],
            None,
        ),
        class_descriptor(
            "com.eteks.sweethome3d.model.LightSource",
            1,
            SC_SERIALIZABLE,
            vec![
                field(b'I', "color", None),
                field(b'F', "x", None),
                field(b'F', "y", None),
                field(b'F', "z", None),
                field(b'L', "diameter", Some("Ljava/lang/Float;")),
            ],
            None,
        ),
        class_descriptor(
            "com.eteks.sweethome3d.model.BoxBounds",
            1,
            SC_SERIALIZABLE,
            vec![
                field(b'F', "xLower", None),
                field(b'F', "xUpper", None),
                field(b'F', "yLower", None),
                field(b'F', "yUpper", None),
                field(b'F', "zLower", None),
                field(b'F', "zUpper", None),
            ],
            None,
        ),
        class_descriptor(
            "com.eteks.sweethome3d.io.DefaultPatternTexture",
            1,
            SC_SERIALIZABLE,
            vec![field(b'L', "name", Some("Ljava/lang/String;"))],
            None,
        ),
        class_descriptor(
            "com.eteks.sweethome3d.tools.URLContent",
            1,
            SC_SERIALIZABLE,
            vec![field(b'L', "url", Some("Ljava/net/URL;"))],
            None,
        ),
        class_descriptor(
            "java.net.URL",
            -7_627_629_688_361_524_110,
            SC_SERIALIZABLE | SC_WRITE_METHOD,
            vec![
                field(b'I', "hashCode", None),
                field(b'I', "port", None),
                field(b'L', "authority", Some("Ljava/lang/String;")),
                field(b'L', "file", Some("Ljava/lang/String;")),
                field(b'L', "host", Some("Ljava/lang/String;")),
                field(b'L', "protocol", Some("Ljava/lang/String;")),
                field(b'L', "ref", Some("Ljava/lang/String;")),
            ],
            None,
        ),
        class_descriptor(
            "java.lang.Integer",
            1_360_826_667_806_852_920,
            SC_SERIALIZABLE,
            vec![field(b'I', "value", None)],
            Some(NUMBER_DESC),
        ),
        class_descriptor(
            "java.lang.Long",
            4_290_774_380_558_885_855,
            SC_SERIALIZABLE,
            vec![field(b'J', "value", None)],
            Some(NUMBER_DESC),
        ),
        class_descriptor(
            "java.math.BigDecimal",
            6_108_874_887_143_696_463,
            SC_SERIALIZABLE | SC_WRITE_METHOD,
            vec![
                field(b'I', "scale", None),
                field(b'L', "intVal", Some("Ljava/math/BigInteger;")),
            ],
            Some(NUMBER_DESC),
        ),
        class_descriptor(
            "java.math.BigInteger",
            -8_287_574_255_936_472_291,
            SC_SERIALIZABLE | SC_WRITE_METHOD,
            vec![
                field(b'I', "bitCount", None),
                field(b'I', "bitLength", None),
                field(b'I', "firstNonzeroByteNum", None),
                field(b'I', "lowestSetBit", None),
                field(b'I', "signum", None),
                field(b'[', "magnitude", Some("[B")),
            ],
            Some(NUMBER_DESC),
        ),
        array_descriptor("[F", 836_686_056_779_680_834),
        array_descriptor("[[F", 8_622_859_563_961_293_174),
        array_descriptor("[B", -5_984_413_125_824_719_648),
        array_descriptor("[Ljava.lang.String;", -5_921_575_005_990_323_385),
        array_descriptor(
            "[Lcom.eteks.sweethome3d.model.HomeMaterial;",
            -6_218_517_460_711_520_993,
        ),
        array_descriptor(
            "[Lcom.eteks.sweethome3d.model.Transformation;",
            -7_989_880_300_592_638_901,
        ),
        array_descriptor(
            "[Lcom.eteks.sweethome3d.model.Sash;",
            -7_992_773_140_523_171_577,
        ),
        array_descriptor(
            "[Lcom.eteks.sweethome3d.model.LightSource;",
            4_714_715_480_800_420_198,
        ),
        array_descriptor(
            "[Lcom.eteks.sweethome3d.model.BoxBounds;",
            4_251_512_026_641_109_550,
        ),
        array_descriptor("[I", 5_600_894_804_908_749_477),
    ]
}

fn class_descriptor(
    name: &str,
    serial_version_uid: i64,
    flags: u8,
    fields: Vec<JavaFieldDesc>,
    super_desc: Option<usize>,
) -> JavaNode {
    JavaNode::ClassDesc(JavaClassDesc {
        name: name.to_owned(),
        serial_version_uid,
        flags,
        fields,
        annotations: Vec::new(),
        super_desc,
    })
}

fn array_descriptor(name: &str, serial_version_uid: i64) -> JavaNode {
    class_descriptor(name, serial_version_uid, SC_SERIALIZABLE, Vec::new(), None)
}

fn field(type_code: u8, name: &str, class_name: Option<&str>) -> JavaFieldDesc {
    JavaFieldDesc {
        type_code,
        name: name.to_owned(),
        class_name: class_name.map(str::to_owned),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::java_serialization::decode_java_stream;
    use sh3d_core::ContentProperty;
    use std::path::Path;
    use std::process::Command;

    fn properties_map(
        stream: &JavaStream,
        root: usize,
    ) -> Option<(&JavaClassDesc, &JavaClassData)> {
        let JavaNode::Object { data, .. } = stream.node(root).unwrap() else {
            panic!("root isn't an object");
        };
        let home_object_data = data
            .iter()
            .find(|data| {
                stream.class_desc(data.class_desc).unwrap().name
                    == "com.eteks.sweethome3d.model.HomeObject"
            })
            .unwrap();
        let JavaValue::Handle(map) = home_object_data.fields["properties"] else {
            return None;
        };
        let JavaNode::Object { class_desc, data } = stream.node(map).unwrap() else {
            panic!("properties isn't an object");
        };
        Some((stream.class_desc(*class_desc).unwrap(), &data[0]))
    }

    fn hash_map_property_names<'a>(
        stream: &'a JavaStream,
        data: &'a JavaClassData,
    ) -> Vec<&'a str> {
        let values = data
            .annotations
            .iter()
            .filter_map(|annotation| match annotation {
                JavaAnnotation::Value(value) => Some(value),
                JavaAnnotation::Block(_) => None,
            })
            .collect::<Vec<_>>();
        values
            .chunks_exact(2)
            .map(|entry| stream.string(entry[0]).unwrap())
            .collect()
    }

    #[test]
    fn current_home_print_is_built_from_scratch_and_java_reads_every_field() {
        let print = HomePrint {
            paper_orientation: PaperOrientation::ReverseLandscape,
            paper_width: 612.0,
            paper_height: 792.0,
            paper_top_margin: 36.0,
            paper_left_margin: 37.0,
            paper_bottom_margin: 38.0,
            paper_right_margin: 39.0,
            furniture_printed: true,
            plan_printed: false,
            printed_level_ids: None,
            view_3d_printed: true,
            plan_scale: Some(0.02),
            header_format: Some("Header &name".to_owned()),
            footer_format: Some("Footer &pageNumber/&pageCount".to_owned()),
        };
        let bytes = write_home_print_java_object(&print).unwrap();
        let decoded = decode_java_stream(&bytes, JavaStreamLimits::default()).unwrap();
        let JavaValue::Handle(root) = decoded.root else {
            panic!("root isn't a handle");
        };
        let JavaNode::Object { class_desc, .. } = decoded.node(root).unwrap() else {
            panic!("root isn't an object");
        };
        assert_eq!(
            decoded.class_desc(*class_desc).unwrap().name,
            "com.eteks.sweethome3d.model.HomePrint"
        );

        let workspace = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
        let java = workspace.join(".tools/jdk8u502-b07/bin/java.exe");
        let javac = workspace.join(".tools/jdk8u502-b07/bin/javac.exe");
        let jar =
            workspace.join("sweethome3d-code-r9047-trunk/SweetHome3D/install/SweetHome3D-7.5.jar");
        if !java.exists() || !javac.exists() || !jar.exists() {
            return;
        }
        let directory = tempfile::tempdir().unwrap();
        let input = directory.path().join("HomePrint");
        std::fs::write(&input, bytes).unwrap();
        let oracle =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/java/OpenSerializedHomePrint.java");
        let compile = Command::new(javac)
            .arg("-cp")
            .arg(&jar)
            .arg("-d")
            .arg(directory.path())
            .arg(oracle)
            .output()
            .unwrap();
        assert!(
            compile.status.success(),
            "javac failed: {}",
            String::from_utf8_lossy(&compile.stderr)
        );
        let class_path = format!("{};{}", jar.display(), directory.path().display());
        let opened = Command::new(java)
            .arg("-Dfile.encoding=UTF-8")
            .arg("-cp")
            .arg(class_path)
            .arg("sh3d.io.tests.OpenSerializedHomePrint")
            .arg(input)
            .output()
            .unwrap();
        assert!(
            opened.status.success(),
            "Java failed: {}",
            String::from_utf8_lossy(&opened.stderr)
        );
        assert_eq!(
            String::from_utf8_lossy(&opened.stdout).trim(),
            "REVERSE_LANDSCAPE|612.0|792.0|36.0|37.0|38.0|39.0|true|false|true|0.02|Header &name|Footer &pageNumber/&pageCount|null"
        );
    }

    #[test]
    fn printed_levels_require_containing_home_identity_graph() {
        let mut print = HomePrint {
            paper_orientation: PaperOrientation::Portrait,
            paper_width: 612.0,
            paper_height: 792.0,
            paper_top_margin: 36.0,
            paper_left_margin: 36.0,
            paper_bottom_margin: 36.0,
            paper_right_margin: 36.0,
            furniture_printed: true,
            plan_printed: true,
            printed_level_ids: None,
            view_3d_printed: true,
            plan_scale: None,
            header_format: None,
            footer_format: None,
        };
        print.printed_level_ids = Some(Vec::new());
        assert!(write_home_print_java_object(&print).is_err());
    }

    #[test]
    fn current_level_is_built_from_scratch_and_java_reads_every_field() {
        let level = Level {
            id: "level-rust-oracle".into(),
            properties: BTreeMap::from([("owner".to_owned(), "Rust".into())]),
            name: "Mezzanine \u{1F3E0}".to_owned(),
            elevation: 275.5,
            floor_thickness: 18.25,
            height: 240.75,
            elevation_index: 3,
            background_image: None,
            visible: false,
            viewable: true,
        };
        let bytes = write_level_java_object(&level).unwrap();
        let decoded = decode_java_stream(&bytes, JavaStreamLimits::default()).unwrap();
        let JavaValue::Handle(root) = decoded.root else {
            panic!("root isn't a handle");
        };
        let JavaNode::Object { class_desc, .. } = decoded.node(root).unwrap() else {
            panic!("root isn't an object");
        };
        assert_eq!(
            decoded.class_desc(*class_desc).unwrap().name,
            "com.eteks.sweethome3d.model.Level"
        );
        let (properties_desc, properties_data) = properties_map(&decoded, root).unwrap();
        assert_eq!(properties_desc.name, "java.util.Collections$SingletonMap");
        assert_eq!(decoded.string(&properties_data.fields["k"]), Some("owner"));
        assert_eq!(decoded.string(&properties_data.fields["v"]), Some("Rust"));

        let workspace = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
        let java = workspace.join(".tools/jdk8u502-b07/bin/java.exe");
        let javac = workspace.join(".tools/jdk8u502-b07/bin/javac.exe");
        let jar =
            workspace.join("sweethome3d-code-r9047-trunk/SweetHome3D/install/SweetHome3D-7.5.jar");
        if !java.exists() || !javac.exists() || !jar.exists() {
            return;
        }
        let directory = tempfile::tempdir().unwrap();
        let input = directory.path().join("Level");
        std::fs::write(&input, bytes).unwrap();
        let oracle =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/java/OpenSerializedLevel.java");
        let compile = Command::new(javac)
            .arg("-cp")
            .arg(&jar)
            .arg("-d")
            .arg(directory.path())
            .arg(oracle)
            .output()
            .unwrap();
        assert!(
            compile.status.success(),
            "javac failed: {}",
            String::from_utf8_lossy(&compile.stderr)
        );
        let class_path = format!("{};{}", jar.display(), directory.path().display());
        let opened = Command::new(java)
            .arg("-Dfile.encoding=UTF-8")
            .arg("-cp")
            .arg(class_path)
            .arg("sh3d.io.tests.OpenSerializedLevel")
            .arg(input)
            .output()
            .unwrap();
        assert!(
            opened.status.success(),
            "Java failed: {}",
            String::from_utf8_lossy(&opened.stderr)
        );
        assert_eq!(
            String::from_utf8_lossy(&opened.stdout).trim(),
            "level-rust-oracle|Mezzanine 🏠|275.5|3|18.25|240.75|true|false|null|1|Rust"
        );
    }

    #[test]
    fn current_level_rejects_content_properties() {
        let mut level = Level {
            id: "level-gaps".into(),
            properties: BTreeMap::new(),
            name: "Level".to_owned(),
            elevation: 0.0,
            floor_thickness: 12.0,
            height: 250.0,
            elevation_index: 0,
            background_image: None,
            visible: true,
            viewable: true,
        };
        level.properties.insert(
            "blueprint".to_owned(),
            PropertyValue::Content(ContentProperty("0/plan.png".to_owned())),
        );
        assert!(matches!(
            write_level_java_object(&level),
            Err(Sh3dError::JavaSerialization(message))
                if message.contains("content property \"blueprint\"")
        ));
    }

    #[test]
    fn current_cameras_are_built_from_scratch_and_java_reads_every_field() {
        let top = Camera {
            id: "camera-rust-top".into(),
            properties: BTreeMap::from([
                ("alpha".to_owned(), "first".into()),
                ("omega".to_owned(), "last".into()),
            ]),
            kind: CameraKind::Top,
            x: 10.25,
            y: -20.5,
            z: 300.75,
            yaw: 1.25,
            pitch: -0.5,
            field_of_view: 0.75,
            name: None,
            time: 1_725_000_000_123,
            lens: CameraLens::Pinhole,
            renderer: None,
            fixed_size: true,
        };
        let observer = Camera {
            id: "observerCamera-rust-visit".into(),
            properties: BTreeMap::new(),
            kind: CameraKind::Observer,
            x: -11.5,
            y: 22.25,
            z: 173.0,
            yaw: -2.0,
            pitch: 0.125,
            field_of_view: 1.0,
            name: Some("Visit \u{1F4F7}".to_owned()),
            time: -123_456_789,
            lens: CameraLens::Fisheye,
            renderer: Some("SunFlow".to_owned()),
            fixed_size: true,
        };
        let top_bytes = write_camera_java_object(&top).unwrap();
        let observer_bytes = write_camera_java_object(&observer).unwrap();
        for (bytes, expected_class) in [
            (&top_bytes, "com.eteks.sweethome3d.model.Camera"),
            (
                &observer_bytes,
                "com.eteks.sweethome3d.model.ObserverCamera",
            ),
        ] {
            let decoded = decode_java_stream(bytes, JavaStreamLimits::default()).unwrap();
            let JavaValue::Handle(root) = decoded.root else {
                panic!("root isn't a handle");
            };
            let JavaNode::Object { class_desc, .. } = decoded.node(root).unwrap() else {
                panic!("root isn't an object");
            };
            assert_eq!(
                decoded.class_desc(*class_desc).unwrap().name,
                expected_class
            );
            if expected_class == "com.eteks.sweethome3d.model.Camera" {
                let (properties_desc, properties_data) = properties_map(&decoded, root).unwrap();
                assert_eq!(properties_desc.name, "java.util.HashMap");
                assert_eq!(
                    hash_map_property_names(&decoded, properties_data),
                    ["omega", "alpha"]
                );
                assert_eq!(
                    properties_data
                        .annotations
                        .iter()
                        .find_map(|annotation| match annotation {
                            JavaAnnotation::Block(bytes) => Some(bytes.as_slice()),
                            JavaAnnotation::Value(_) => None,
                        }),
                    Some([0, 0, 0, 4, 0, 0, 0, 2].as_slice())
                );
            } else {
                assert!(properties_map(&decoded, root).is_none());
            }
        }

        let workspace = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
        let java = workspace.join(".tools/jdk8u502-b07/bin/java.exe");
        let javac = workspace.join(".tools/jdk8u502-b07/bin/javac.exe");
        let jar =
            workspace.join("sweethome3d-code-r9047-trunk/SweetHome3D/install/SweetHome3D-7.5.jar");
        if !java.exists() || !javac.exists() || !jar.exists() {
            return;
        }
        let directory = tempfile::tempdir().unwrap();
        let top_input = directory.path().join("TopCamera");
        let observer_input = directory.path().join("ObserverCamera");
        std::fs::write(&top_input, top_bytes).unwrap();
        std::fs::write(&observer_input, observer_bytes).unwrap();
        let oracle =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/java/OpenSerializedCamera.java");
        let compile = Command::new(javac)
            .arg("-cp")
            .arg(&jar)
            .arg("-d")
            .arg(directory.path())
            .arg(oracle)
            .output()
            .unwrap();
        assert!(
            compile.status.success(),
            "javac failed: {}",
            String::from_utf8_lossy(&compile.stderr)
        );
        let class_path = format!("{};{}", jar.display(), directory.path().display());
        let open = |input: &Path| {
            Command::new(&java)
                .arg("-Dfile.encoding=UTF-8")
                .arg("-cp")
                .arg(&class_path)
                .arg("sh3d.io.tests.OpenSerializedCamera")
                .arg(input)
                .output()
                .unwrap()
        };
        let opened_top = open(&top_input);
        assert!(
            opened_top.status.success(),
            "Java top camera failed: {}",
            String::from_utf8_lossy(&opened_top.stderr)
        );
        assert_eq!(
            String::from_utf8_lossy(&opened_top.stdout).trim(),
            "Camera|camera-rust-top|null|10.25|-20.5|300.75|1.25|-0.5|0.75|1725000000123|PINHOLE|null|not-observer|2|first:last"
        );
        let opened_observer = open(&observer_input);
        assert!(
            opened_observer.status.success(),
            "Java observer camera failed: {}",
            String::from_utf8_lossy(&opened_observer.stderr)
        );
        assert_eq!(
            String::from_utf8_lossy(&opened_observer.stdout).trim(),
            "ObserverCamera|observerCamera-rust-visit|Visit 📷|-11.5|22.25|173.0|-2.0|0.125|1.0|-123456789|FISHEYE|SunFlow|true|0|null:null"
        );
    }

    #[test]
    fn current_camera_rejects_content_properties() {
        let mut camera = Camera::top();
        camera.properties.insert(
            "preview".to_owned(),
            PropertyValue::Content(ContentProperty("1/preview.png".to_owned())),
        );
        assert!(matches!(
            write_camera_java_object(&camera),
            Err(Sh3dError::JavaSerialization(message))
                if message.contains("content property \"preview\"")
        ));
    }

    #[test]
    fn current_environment_is_built_from_scratch_and_java_reads_every_field() {
        let mut path_camera = Camera::observer();
        path_camera.lens = CameraLens::Spherical;
        path_camera.name = Some("Path start".to_owned());
        let environment = HomeEnvironment {
            id: "environment-rust-oracle".into(),
            properties: BTreeMap::from([
                ("alpha".to_owned(), "first".into()),
                ("middle".to_owned(), "center".into()),
                ("omega".to_owned(), "last".into()),
            ]),
            observer_camera_elevation_adjusted: false,
            ground_color: 0xFF11_2233,
            ground_texture: None,
            background_image_visible_on_ground_3d: true,
            sky_color: 0x7F44_5566,
            sky_texture: None,
            light_color: 0x0012_3456,
            ceiling_light_color: 0x00AB_CDEF,
            walls_alpha: 0.375,
            drawing_mode: DrawingMode::FillAndOutline,
            subpart_size_under_light: 12.5,
            all_levels_visible: true,
            photo_width: 1920,
            photo_height: 1080,
            photo_aspect_ratio: AspectRatio::Ratio16To9,
            photo_quality: 3,
            video_width: 1280,
            video_aspect_ratio: AspectRatio::Ratio2To1,
            video_quality: 2,
            video_speed: 1.25,
            video_frame_rate: 30,
            camera_path: vec![path_camera],
        };
        let bytes = write_home_environment_java_object(&environment).unwrap();
        let decoded = decode_java_stream(&bytes, JavaStreamLimits::default()).unwrap();
        let JavaValue::Handle(root) = decoded.root else {
            panic!("root isn't a handle");
        };
        let JavaNode::Object { class_desc, .. } = decoded.node(root).unwrap() else {
            panic!("root isn't an object");
        };
        assert_eq!(
            decoded.class_desc(*class_desc).unwrap().name,
            "com.eteks.sweethome3d.model.HomeEnvironment"
        );
        let (properties_desc, properties_data) = properties_map(&decoded, root).unwrap();
        assert_eq!(properties_desc.name, "java.util.HashMap");
        assert_eq!(
            hash_map_property_names(&decoded, properties_data),
            ["omega", "alpha", "middle"]
        );
        assert_eq!(
            properties_data
                .annotations
                .iter()
                .find_map(|annotation| match annotation {
                    JavaAnnotation::Block(bytes) => Some(bytes.as_slice()),
                    JavaAnnotation::Value(_) => None,
                }),
            Some([0, 0, 0, 4, 0, 0, 0, 3].as_slice())
        );
        assert_eq!(
            bytes,
            write_home_environment_java_object(&environment).unwrap()
        );

        let workspace = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
        let java = workspace.join(".tools/jdk8u502-b07/bin/java.exe");
        let javac = workspace.join(".tools/jdk8u502-b07/bin/javac.exe");
        let jar =
            workspace.join("sweethome3d-code-r9047-trunk/SweetHome3D/install/SweetHome3D-7.5.jar");
        if !java.exists() || !javac.exists() || !jar.exists() {
            return;
        }
        let directory = tempfile::tempdir().unwrap();
        let input = directory.path().join("HomeEnvironment");
        std::fs::write(&input, bytes).unwrap();
        let oracle = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/java/OpenSerializedHomeEnvironment.java");
        let compile = Command::new(javac)
            .arg("-cp")
            .arg(&jar)
            .arg("-d")
            .arg(directory.path())
            .arg(oracle)
            .output()
            .unwrap();
        assert!(
            compile.status.success(),
            "javac failed: {}",
            String::from_utf8_lossy(&compile.stderr)
        );
        let class_path = format!("{};{}", jar.display(), directory.path().display());
        let opened = Command::new(java)
            .arg("-Dfile.encoding=UTF-8")
            .arg("-cp")
            .arg(class_path)
            .arg("sh3d.io.tests.OpenSerializedHomeEnvironment")
            .arg(input)
            .output()
            .unwrap();
        assert!(
            opened.status.success(),
            "Java failed: {}",
            String::from_utf8_lossy(&opened.stderr)
        );
        assert_eq!(
            String::from_utf8_lossy(&opened.stdout).trim(),
            "environment-rust-oracle|false|ff112233|null|true|7f445566|null|123456|abcdef|0.375|FILL_AND_OUTLINE|12.5|true|1920x1080|RATIO_16_9|3|1280|RATIO_2_1|2|1.25|30|1|ObserverCamera:SPHERICAL|3|first:center:last"
        );
    }

    #[test]
    fn current_environment_rejects_content_properties_and_out_of_range_fields() {
        let mut environment = HomeEnvironment::default();
        environment.properties.insert(
            "skyAsset".to_owned(),
            PropertyValue::Content(ContentProperty("2/sky.png".to_owned())),
        );
        assert!(matches!(
            write_home_environment_java_object(&environment),
            Err(Sh3dError::JavaSerialization(message))
                if message.contains("content property \"skyAsset\"")
        ));
        environment.properties.clear();
        environment.photo_width = u32::MAX;
        assert!(write_home_environment_java_object(&environment).is_err());
    }
}
