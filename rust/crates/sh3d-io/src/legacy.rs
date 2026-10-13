use crate::java_serialization::{
    JavaAnnotation, JavaArray, JavaClassData, JavaNode, JavaStream, JavaValue,
};
use crate::{CompatibilityIssue, CompatibilityReport, Sh3dError};
use glam::Vec2;
use sh3d_core::{
    AspectRatio, Camera, CameraKind, CameraLens, Compass, ContentProperty, DimensionLine,
    DoorOrWindowData, DrawingMode, FurnitureKind, Home, HomeEnvironment, HomeMaterial,
    HomePieceOfFurniture, HomePrint, HomeTexture, Label, ObjectId, PaperOrientation, Polyline,
    PolylineArrowStyle, PolylineCapStyle, PolylineDashStyle, PolylineJoinStyle, PropertyValue,
    Room, Sash, TextAlignment, TextStyle, Wall,
};
use std::collections::BTreeMap;

pub(crate) fn project_legacy_home(
    stream: &JavaStream,
) -> Result<(Home, CompatibilityReport), Sh3dError> {
    let graph = Graph { stream };
    let root = graph.object_handle(&stream.root)?;
    graph.expect_class(root, "com.eteks.sweethome3d.model.Home")?;
    let wall_height = graph.float_field(root, "wallHeight", 250.0)?;
    let mut home = Home::new(wall_height);
    let mut report = CompatibilityReport::default();

    home.version = u64::try_from(graph.long_field(root, "version", home.version as i64)?)
        .map_err(|_| graph.error("negative Home.version"))?;
    home.name = graph.string_field(root, "name")?;
    home.base_plan_locked = graph.bool_field(root, "basePlanLocked", false)?;
    home.furniture_descending_sorted =
        graph.bool_field(root, "furnitureDescendingSorted", false)?;

    home.top_camera = graph.camera_field(root, "topCamera", CameraKind::Top)?;
    home.observer_camera = graph.camera_field(root, "observerCamera", CameraKind::Observer)?;
    let active = graph.optional_handle_field(root, "camera")?;
    let observer = graph.optional_handle_field(root, "observerCamera")?;
    home.active_camera = if active.is_some() && active == observer {
        CameraKind::Observer
    } else {
        CameraKind::Top
    };
    home.stored_cameras = graph
        .list_field(root, "storedCameras")?
        .iter()
        .map(|value| graph.camera(value, None))
        .collect::<Result<_, _>>()?;

    home.environment = graph.environment_field(root, "environment")?;
    // Home.readObject restores the backward-compatible environment mirrors.
    home.environment.ground_color = graph.int_field(root, "groundColor", 0xA8A8A8)? as u32;
    home.environment.sky_color = graph.int_field(root, "skyColor", 0xCCE4FC)? as u32;
    home.environment.light_color = graph.int_field(root, "lightColor", 0xD0D0D0)? as u32;
    home.environment.walls_alpha = graph.float_field(root, "wallsAlpha", 0.0)?;
    home.environment.ground_texture = graph
        .field(root, "groundTexture")?
        .map(|value| graph.texture(value))
        .transpose()?
        .flatten();
    if home.version <= 3400 {
        let color = home.environment.ground_color;
        home.environment.ground_color = ((((color >> 16) & 0xFF) * 3 / 4) << 16)
            | ((((color >> 8) & 0xFF) * 3 / 4) << 8)
            | ((color & 0xFF) * 3 / 4);
    }

    home.compass = graph.compass_field(root, "compass")?;
    home.print = match graph.field(root, "print")? {
        Some(JavaValue::Null) | None => None,
        Some(value) => Some(graph.print(value)?),
    };
    home.background_image = None;
    if graph
        .optional_handle_field(root, "backgroundImage")?
        .is_some()
    {
        report
            .issues
            .push(CompatibilityIssue::LegacyJavaProjection {
                path: "/home/backgroundImage".to_owned(),
                detail: "legacy BackgroundImage projection isn't implemented".to_owned(),
            });
    }

    home.levels = Vec::new();
    if !graph.list_field(root, "levels")?.is_empty() {
        report
            .issues
            .push(CompatibilityIssue::LegacyJavaProjection {
                path: "/home/levels".to_owned(),
                detail: "legacy Level projection isn't implemented".to_owned(),
            });
    }
    home.selected_level_id = graph.object_id_field(root, "selectedLevel")?;

    let furniture_field = if graph
        .optional_handle_field(root, "furnitureWithGroups")?
        .is_some()
    {
        "furnitureWithGroups"
    } else if graph
        .optional_handle_field(root, "furnitureWithDoorsAndWindows")?
        .is_some()
    {
        "furnitureWithDoorsAndWindows"
    } else {
        "furniture"
    };
    home.furniture = graph
        .list_field(root, furniture_field)?
        .iter()
        .enumerate()
        .map(|(index, value)| {
            graph
                .furniture(value, &mut report)
                .map_err(|error| graph.context(error, format!("furniture[{index}]")))
        })
        .collect::<Result<_, _>>()?;
    home.walls = graph
        .list_field(root, "walls")?
        .iter()
        .map(|value| graph.wall(value, wall_height))
        .collect::<Result<_, _>>()?;
    home.rooms = graph
        .list_field(root, "rooms")?
        .iter()
        .map(|value| graph.room(value))
        .collect::<Result<_, _>>()?;
    home.polylines = graph
        .list_field(root, "polylines")?
        .iter()
        .map(|value| graph.polyline(value))
        .collect::<Result<_, _>>()?;
    home.dimension_lines = graph
        .list_field(root, "dimensionLines")?
        .iter()
        .map(|value| graph.dimension_line(value))
        .collect::<Result<_, _>>()?;
    home.labels = graph
        .list_field(root, "labels")?
        .iter()
        .map(|value| graph.label(value))
        .collect::<Result<_, _>>()?;

    home.furniture_sorted_property_name = graph
        .string_field(root, "furnitureSortedPropertyName")?
        .or_else(|| {
            graph
                .field(root, "furnitureSortedProperty")
                .ok()
                .flatten()
                .and_then(|value| graph.enum_constant(value).ok().flatten())
                .map(str::to_owned)
        });
    home.furniture_visible_property_names = if let Some(value) =
        graph.field(root, "furnitureVisiblePropertyNames")?
        && !matches!(value, JavaValue::Null)
    {
        graph
            .list(value)?
            .iter()
            .filter_map(|value| graph.string(value).map(str::to_owned))
            .collect()
    } else {
        graph
            .list_field(root, "furnitureVisibleProperties")?
            .iter()
            .filter_map(|value| graph.enum_constant(value).ok().flatten().map(str::to_owned))
            .collect()
    };

    home.properties = graph.string_map_field(root, "properties", &mut report)?;
    for (name, value) in graph.value_map_field(root, "visualProperties")? {
        if let Some(value) = graph.scalar_to_string(&value)? {
            home.properties.insert(name, value);
        } else {
            report
                .issues
                .push(CompatibilityIssue::LegacyJavaProjection {
                    path: "/home/visualProperties".to_owned(),
                    detail: "non-scalar visual property couldn't be moved to string properties"
                        .to_owned(),
                });
        }
    }
    crate::xml::migrate_embedded_properties(&mut home, &mut report);
    home.modified = false;
    Ok((home, report))
}

pub(crate) fn legacy_content_lookups(stream: &JavaStream) -> Result<Vec<String>, Sh3dError> {
    let graph = Graph { stream };
    let mut lookups = Vec::new();
    for (handle, node) in stream.handles.iter().enumerate() {
        if matches!(node, JavaNode::Object { .. })
            && graph.is_instance_of(handle, "com.eteks.sweethome3d.tools.URLContent")?
            && let Some(content) = graph.temporary_content(&JavaValue::Handle(handle))?
        {
            lookups.push(content.0);
        }
    }
    Ok(lookups)
}

struct Graph<'a> {
    stream: &'a JavaStream,
}

impl Graph<'_> {
    fn object_handle(&self, value: &JavaValue) -> Result<usize, Sh3dError> {
        let JavaValue::Handle(handle) = value else {
            return Err(self.error("expected object handle"));
        };
        if !matches!(self.stream.node(*handle)?, JavaNode::Object { .. }) {
            return Err(self.error(format!("handle {handle} isn't an object")));
        }
        Ok(*handle)
    }

    fn optional_handle(&self, value: &JavaValue) -> Result<Option<usize>, Sh3dError> {
        match value {
            JavaValue::Null => Ok(None),
            JavaValue::Handle(handle) => Ok(Some(*handle)),
            _ => Err(self.error("expected nullable object handle")),
        }
    }

    fn optional_handle_field(&self, object: usize, name: &str) -> Result<Option<usize>, Sh3dError> {
        self.field(object, name)?
            .map(|value| self.optional_handle(value))
            .transpose()
            .map(Option::flatten)
    }

    fn object_data(&self, handle: usize) -> Result<(usize, &[JavaClassData]), Sh3dError> {
        match self.stream.node(handle)? {
            JavaNode::Object { class_desc, data } => Ok((*class_desc, data)),
            _ => Err(self.error(format!("handle {handle} isn't an object"))),
        }
    }

    fn class_name(&self, handle: usize) -> Result<&str, Sh3dError> {
        let (class_desc, _) = self.object_data(handle)?;
        Ok(&self.stream.class_desc(class_desc)?.name)
    }

    fn expect_class(&self, handle: usize, expected: &str) -> Result<(), Sh3dError> {
        let actual = self.class_name(handle)?;
        if actual == expected {
            Ok(())
        } else {
            Err(self.error(format!("expected {expected}, found {actual}")))
        }
    }

    fn is_instance_of(&self, handle: usize, expected: &str) -> Result<bool, Sh3dError> {
        let (mut descriptor, _) = self.object_data(handle)?;
        loop {
            let class = self.stream.class_desc(descriptor)?;
            if class.name == expected {
                return Ok(true);
            }
            let Some(super_descriptor) = class.super_desc else {
                return Ok(false);
            };
            descriptor = super_descriptor;
        }
    }

    fn field(&self, object: usize, name: &str) -> Result<Option<&JavaValue>, Sh3dError> {
        let (_, data) = self.object_data(object)?;
        Ok(data.iter().rev().find_map(|class| class.fields.get(name)))
    }

    fn required_field(&self, object: usize, name: &str) -> Result<&JavaValue, Sh3dError> {
        self.field(object, name)?.ok_or_else(|| {
            self.error(format!(
                "{} is missing field {name:?}",
                self.class_name(object).unwrap_or("object")
            ))
        })
    }

    fn class_data(&self, object: usize, class_name: &str) -> Result<&JavaClassData, Sh3dError> {
        let (_, data) = self.object_data(object)?;
        data.iter()
            .find(|class| {
                self.stream
                    .class_desc(class.class_desc)
                    .is_ok_and(|desc| desc.name == class_name)
            })
            .ok_or_else(|| self.error(format!("object has no {class_name} class data")))
    }

    fn bool_field(&self, object: usize, name: &str, default: bool) -> Result<bool, Sh3dError> {
        match self.field(object, name)? {
            Some(JavaValue::Boolean(value)) => Ok(*value),
            None => Ok(default),
            _ => Err(self.error(format!("field {name:?} isn't boolean"))),
        }
    }

    fn float_field(&self, object: usize, name: &str, default: f32) -> Result<f32, Sh3dError> {
        match self.field(object, name)? {
            Some(JavaValue::Float(value)) => Ok(*value),
            None => Ok(default),
            _ => Err(self.error(format!("field {name:?} isn't float"))),
        }
    }

    fn int_field(&self, object: usize, name: &str, default: i32) -> Result<i32, Sh3dError> {
        match self.field(object, name)? {
            Some(JavaValue::Int(value)) => Ok(*value),
            None => Ok(default),
            _ => Err(self.error(format!("field {name:?} isn't int"))),
        }
    }

    fn long_field(&self, object: usize, name: &str, default: i64) -> Result<i64, Sh3dError> {
        match self.field(object, name)? {
            Some(JavaValue::Long(value)) => Ok(*value),
            None => Ok(default),
            _ => Err(self.error(format!("field {name:?} isn't long"))),
        }
    }

    fn string(&self, value: &JavaValue) -> Option<&str> {
        self.stream.string(value)
    }

    fn string_field(&self, object: usize, name: &str) -> Result<Option<String>, Sh3dError> {
        match self.field(object, name)? {
            Some(JavaValue::Null) | None => Ok(None),
            Some(value) => self
                .string(value)
                .map(|value| Some(value.to_owned()))
                .ok_or_else(|| self.error(format!("field {name:?} isn't a string"))),
        }
    }

    fn object_id(&self, object: usize) -> Result<ObjectId, Sh3dError> {
        let class_name = self.class_name(object)?.to_owned();
        self.string_field(object, "id")?
            .map(ObjectId::from)
            .ok_or_else(|| self.error(format!("{class_name} has no ID")))
    }

    fn object_id_field(&self, object: usize, name: &str) -> Result<Option<ObjectId>, Sh3dError> {
        match self.optional_handle_field(object, name)? {
            Some(handle) => self.object_id(handle).map(Some),
            None => Ok(None),
        }
    }

    fn properties(&self, object: usize) -> Result<BTreeMap<String, PropertyValue>, Sh3dError> {
        let mut properties = BTreeMap::new();
        for (name, value) in self.value_map_field(object, "properties")? {
            if let Some(text) = self.string(&value) {
                properties.insert(name, PropertyValue::String(text.to_owned()));
            } else if let Some(handle) = self.optional_handle(&value)?
                && self.is_instance_of(handle, "com.eteks.sweethome3d.tools.URLContent")?
                && let Some(content) = self.content(&value)?
            {
                properties.insert(name, PropertyValue::Content(content));
            }
        }
        Ok(properties)
    }

    fn list_field(&self, object: usize, name: &str) -> Result<Vec<JavaValue>, Sh3dError> {
        match self.field(object, name)? {
            Some(JavaValue::Null) | None => Ok(Vec::new()),
            Some(value) => self.list(value),
        }
    }

    fn list(&self, value: &JavaValue) -> Result<Vec<JavaValue>, Sh3dError> {
        let object = self.object_handle(value)?;
        self.expect_class(object, "java.util.ArrayList")?;
        let size = usize::try_from(self.int_field(object, "size", 0)?)
            .map_err(|_| self.error("negative ArrayList size"))?;
        let data = self.class_data(object, "java.util.ArrayList")?;
        let values = data
            .annotations
            .iter()
            .filter_map(|annotation| match annotation {
                JavaAnnotation::Value(value) => Some(value.clone()),
                JavaAnnotation::Block(_) => None,
            })
            .collect::<Vec<_>>();
        if values.len() < size {
            return Err(self.error(format!(
                "ArrayList declares {size} elements but contains only {}",
                values.len()
            )));
        }
        Ok(values.into_iter().take(size).collect())
    }

    fn value_map_field(
        &self,
        object: usize,
        name: &str,
    ) -> Result<Vec<(String, JavaValue)>, Sh3dError> {
        let Some(value) = self.field(object, name)? else {
            return Ok(Vec::new());
        };
        if matches!(value, JavaValue::Null) {
            return Ok(Vec::new());
        }
        let map = self.object_handle(value)?;
        if self.class_name(map)? == "java.util.Collections$SingletonMap" {
            let key = self.string(self.required_field(map, "k")?)
                .ok_or_else(|| self.error("SingletonMap key isn't a string"))?;
            return Ok(vec![(key.to_owned(), self.required_field(map, "v")?.clone())]);
        }
        self.expect_class(map, "java.util.HashMap")?;
        let data = self.class_data(map, "java.util.HashMap")?;
        let values = data
            .annotations
            .iter()
            .filter_map(|annotation| match annotation {
                JavaAnnotation::Value(value) => Some(value.clone()),
                JavaAnnotation::Block(_) => None,
            })
            .collect::<Vec<_>>();
        if values.len() % 2 != 0 {
            return Err(self.error("HashMap custom data has an odd key/value count"));
        }
        values
            .chunks_exact(2)
            .map(|pair| {
                let key = self
                    .string(&pair[0])
                    .ok_or_else(|| self.error("HashMap key isn't a string"))?;
                Ok((key.to_owned(), pair[1].clone()))
            })
            .collect()
    }

    fn string_map_field(
        &self,
        object: usize,
        name: &str,
        report: &mut CompatibilityReport,
    ) -> Result<BTreeMap<String, String>, Sh3dError> {
        let mut result = BTreeMap::new();
        for (key, value) in self.value_map_field(object, name)? {
            if let Some(value) = self.string(&value) {
                result.insert(key, value.to_owned());
            } else {
                report
                    .issues
                    .push(CompatibilityIssue::LegacyJavaProjection {
                        path: format!("/{name}/{key}"),
                        detail: "non-string Java map value isn't representable".to_owned(),
                    });
            }
        }
        Ok(result)
    }

    fn enum_constant(&self, value: &JavaValue) -> Result<Option<&str>, Sh3dError> {
        let Some(handle) = self.optional_handle(value)? else {
            return Ok(None);
        };
        match self.stream.node(handle)? {
            JavaNode::Enum { constant, .. } => Ok(Some(constant)),
            _ => Err(self.error("value isn't an enum")),
        }
    }

    fn integer(&self, value: &JavaValue) -> Result<Option<i32>, Sh3dError> {
        let Some(handle) = self.optional_handle(value)? else {
            return Ok(None);
        };
        self.expect_class(handle, "java.lang.Integer")?;
        self.int_field(handle, "value", 0).map(Some)
    }

    fn long_object(&self, value: &JavaValue) -> Result<Option<i64>, Sh3dError> {
        let Some(handle) = self.optional_handle(value)? else {
            return Ok(None);
        };
        self.expect_class(handle, "java.lang.Long")?;
        self.long_field(handle, "value", 0).map(Some)
    }

    fn float_object(&self, value: &JavaValue) -> Result<Option<f32>, Sh3dError> {
        let Some(handle) = self.optional_handle(value)? else {
            return Ok(None);
        };
        self.expect_class(handle, "java.lang.Float")?;
        self.float_field(handle, "value", 0.0).map(Some)
    }

    fn scalar_to_string(&self, value: &JavaValue) -> Result<Option<String>, Sh3dError> {
        if let Some(value) = self.string(value) {
            return Ok(Some(value.to_owned()));
        }
        let Some(handle) = self.optional_handle(value)? else {
            return Ok(None);
        };
        match self.class_name(handle)? {
            "java.lang.Integer" => Ok(Some(self.int_field(handle, "value", 0)?.to_string())),
            "java.lang.Long" => Ok(Some(self.long_field(handle, "value", 0)?.to_string())),
            "java.lang.Float" => Ok(Some(self.float_field(handle, "value", 0.0)?.to_string())),
            _ => Ok(None),
        }
    }

    fn float_array(&self, value: &JavaValue) -> Result<Vec<f32>, Sh3dError> {
        let Some(handle) = self.optional_handle(value)? else {
            return Ok(Vec::new());
        };
        match self.stream.node(handle)? {
            JavaNode::Array {
                values: JavaArray::Float(values),
                ..
            } => Ok(values.clone()),
            _ => Err(self.error("value isn't a float array")),
        }
    }

    fn object_array(&self, value: &JavaValue) -> Result<Vec<JavaValue>, Sh3dError> {
        let Some(handle) = self.optional_handle(value)? else {
            return Ok(Vec::new());
        };
        match self.stream.node(handle)? {
            JavaNode::Array {
                values: JavaArray::Object(values),
                ..
            } => Ok(values.clone()),
            _ => Err(self.error("value isn't an object array")),
        }
    }

    fn points(&self, value: &JavaValue) -> Result<Vec<Vec2>, Sh3dError> {
        self.object_array(value)?
            .iter()
            .map(|point| {
                let point = self.float_array(point)?;
                if point.len() != 2 {
                    return Err(self.error("point array doesn't contain two floats"));
                }
                Ok(Vec2::new(point[0], point[1]))
            })
            .collect()
    }

    fn content(&self, value: &JavaValue) -> Result<Option<ContentProperty>, Sh3dError> {
        let Some(content) = self.optional_handle(value)? else {
            return Ok(None);
        };
        if !self.is_instance_of(content, "com.eteks.sweethome3d.tools.URLContent")? {
            return Err(self.error(format!(
                "unsupported content class {}",
                self.class_name(content)?
            )));
        }
        let url = self
            .optional_handle_field(content, "url")?
            .ok_or_else(|| self.error("URLContent has no URL"))?;
        self.expect_class(url, "java.net.URL")?;
        let file = self
            .string_field(url, "file")?
            .ok_or_else(|| self.error("serialized content URL has no file component"))?;
        let locator = file
            .split_once("!/")
            .map_or(file.as_str(), |(_, entry)| entry)
            .to_owned();
        Ok(Some(ContentProperty(locator)))
    }

    fn temporary_content(&self, value: &JavaValue) -> Result<Option<ContentProperty>, Sh3dError> {
        let Some(content) = self.optional_handle(value)? else {
            return Ok(None);
        };
        let url = self
            .optional_handle_field(content, "url")?
            .ok_or_else(|| self.error("URLContent has no URL"))?;
        self.expect_class(url, "java.net.URL")?;
        let protocol = self.string_field(url, "protocol")?;
        let file = self
            .string_field(url, "file")?
            .ok_or_else(|| self.error("serialized content URL has no file component"))?;
        const TEMPORARY_PREFIX: &str = "file:temp!/";
        if protocol.as_deref() == Some("jar") && file.starts_with(TEMPORARY_PREFIX) {
            Ok(Some(ContentProperty(
                file[TEMPORARY_PREFIX.len()..].to_owned(),
            )))
        } else {
            Ok(None)
        }
    }

    fn camera_field(
        &self,
        object: usize,
        field: &str,
        kind: CameraKind,
    ) -> Result<Camera, Sh3dError> {
        let value = self.required_field(object, field)?;
        self.camera(value, Some(kind))
    }

    fn camera(&self, value: &JavaValue, kind: Option<CameraKind>) -> Result<Camera, Sh3dError> {
        let object = self.object_handle(value)?;
        let actual_kind =
            if self.class_name(object)? == "com.eteks.sweethome3d.model.ObserverCamera" {
                CameraKind::Observer
            } else {
                CameraKind::Top
            };
        let kind = kind.unwrap_or(actual_kind);
        let lens = match self.string_field(object, "lensName")?.as_deref() {
            Some("NORMAL") => CameraLens::Normal,
            Some("FISHEYE") => CameraLens::Fisheye,
            Some("SPHERICAL") => CameraLens::Spherical,
            _ => CameraLens::Pinhole,
        };
        Ok(Camera {
            id: self.object_id(object)?,
            properties: self.properties(object)?,
            kind,
            x: self.float_field(object, "x", 0.0)?,
            y: self.float_field(object, "y", 0.0)?,
            z: self.float_field(object, "z", 0.0)?,
            yaw: self.float_field(object, "yaw", 0.0)?,
            pitch: self.float_field(object, "pitch", 0.0)?,
            field_of_view: self.float_field(object, "fieldOfView", 0.0)?,
            name: self.string_field(object, "name")?,
            time: self.long_field(object, "time", 0)?,
            lens,
            renderer: self.string_field(object, "renderer")?,
            fixed_size: self.bool_field(object, "fixedSize", false)?,
        })
    }

    fn environment_field(&self, object: usize, field: &str) -> Result<HomeEnvironment, Sh3dError> {
        let value = self.required_field(object, field)?;
        let environment = self.object_handle(value)?;
        self.expect_class(environment, "com.eteks.sweethome3d.model.HomeEnvironment")?;
        Ok(HomeEnvironment {
            id: self.object_id(environment)?,
            properties: self.properties(environment)?,
            observer_camera_elevation_adjusted: self.bool_field(
                environment,
                "observerCameraElevationAdjusted",
                true,
            )?,
            ground_color: self.int_field(environment, "groundColor", 0xA8A8A8)? as u32,
            ground_texture: self
                .field(environment, "groundTexture")?
                .map(|value| self.texture(value))
                .transpose()?
                .flatten(),
            background_image_visible_on_ground_3d: self.bool_field(
                environment,
                "backgroundImageVisibleOnGround3D",
                false,
            )?,
            sky_color: self.int_field(environment, "skyColor", 0xCCE4FC)? as u32,
            sky_texture: self
                .field(environment, "skyTexture")?
                .map(|value| self.texture(value))
                .transpose()?
                .flatten(),
            light_color: self.int_field(environment, "lightColor", 0xD0D0D0)? as u32,
            ceiling_light_color: self.int_field(environment, "ceilingLightColor", 0xD0D0D0)? as u32,
            walls_alpha: self.float_field(environment, "wallsAlpha", 0.0)?,
            drawing_mode: match self
                .field(environment, "drawingMode")?
                .and_then(|value| self.enum_constant(value).ok().flatten())
            {
                Some("OUTLINE") => DrawingMode::Outline,
                Some("FILL_AND_OUTLINE") => DrawingMode::FillAndOutline,
                _ => DrawingMode::Fill,
            },
            subpart_size_under_light: self.float_field(
                environment,
                "subpartSizeUnderLight",
                0.0,
            )?,
            all_levels_visible: self.bool_field(environment, "allLevelsVisible", false)?,
            photo_width: self.int_field(environment, "photoWidth", 400)? as u32,
            photo_height: self.int_field(environment, "photoHeight", 300)? as u32,
            photo_aspect_ratio: self
                .string_field(environment, "photoAspectRatioName")?
                .as_deref()
                .and_then(parse_aspect_ratio)
                .unwrap_or(AspectRatio::View3dRatio),
            photo_quality: self.int_field(environment, "photoQuality", 0)? as u32,
            video_width: self.int_field(environment, "videoWidth", 320)? as u32,
            video_aspect_ratio: self
                .string_field(environment, "videoAspectRatioName")?
                .as_deref()
                .and_then(parse_aspect_ratio)
                .unwrap_or(AspectRatio::Ratio4To3),
            video_quality: self.int_field(environment, "videoQuality", 0)? as u32,
            video_speed: self.float_field(environment, "videoSpeed", 2400.0 / 3600.0)?,
            video_frame_rate: self.int_field(environment, "videoFrameRate", 25)? as u32,
            camera_path: self
                .list_field(environment, "cameraPath")?
                .iter()
                .map(|value| self.camera(value, None))
                .collect::<Result<_, _>>()?,
        })
    }

    fn compass_field(&self, object: usize, field: &str) -> Result<Compass, Sh3dError> {
        let compass = self.object_handle(self.required_field(object, field)?)?;
        self.expect_class(compass, "com.eteks.sweethome3d.model.Compass")?;
        let time_zone = match self.optional_handle_field(compass, "timeZone")? {
            Some(zone) => self.string_field(zone, "ID")?,
            None => None,
        };
        Ok(Compass {
            id: self.object_id(compass)?,
            properties: self.properties(compass)?,
            x: self.float_field(compass, "x", -100.0)?,
            y: self.float_field(compass, "y", 50.0)?,
            diameter: self.float_field(compass, "diameter", 100.0)?,
            visible: self.bool_field(compass, "visible", false)?,
            north_direction: self.float_field(compass, "northDirection", 0.0)?,
            latitude: self.float_field(compass, "latitude", 0.0)?,
            longitude: self.float_field(compass, "longitude", 0.0)?,
            time_zone,
        })
    }

    fn print(&self, value: &JavaValue) -> Result<HomePrint, Sh3dError> {
        let object = self.object_handle(value)?;
        self.expect_class(object, "com.eteks.sweethome3d.model.HomePrint")?;
        let orientation = match self
            .required_field(object, "paperOrientation")
            .ok()
            .and_then(|value| self.enum_constant(value).ok().flatten())
        {
            Some("LANDSCAPE") => PaperOrientation::Landscape,
            Some("REVERSE_LANDSCAPE") => PaperOrientation::ReverseLandscape,
            _ => PaperOrientation::Portrait,
        };
        Ok(HomePrint {
            paper_orientation: orientation,
            paper_width: self.float_field(object, "paperWidth", 0.0)?,
            paper_height: self.float_field(object, "paperHeight", 0.0)?,
            paper_top_margin: self.float_field(object, "paperTopMargin", 0.0)?,
            paper_left_margin: self.float_field(object, "paperLeftMargin", 0.0)?,
            paper_bottom_margin: self.float_field(object, "paperBottomMargin", 0.0)?,
            paper_right_margin: self.float_field(object, "paperRightMargin", 0.0)?,
            furniture_printed: self.bool_field(object, "furniturePrinted", true)?,
            plan_printed: self.bool_field(object, "planPrinted", true)?,
            printed_level_ids: match self.field(object, "printedLevels")? {
                Some(JavaValue::Null) | None => None,
                Some(value) => Some(
                    self.list(value)?
                        .iter()
                        .map(|value| {
                            self.object_handle(value)
                                .and_then(|level| self.object_id(level))
                        })
                        .collect::<Result<_, _>>()?,
                ),
            },
            view_3d_printed: self.bool_field(object, "view3DPrinted", true)?,
            plan_scale: self
                .required_field(object, "planScale")
                .ok()
                .map(|value| self.float_object(value))
                .transpose()?
                .flatten(),
            header_format: self.string_field(object, "headerFormat")?,
            footer_format: self.string_field(object, "footerFormat")?,
        })
    }

    fn furniture(
        &self,
        value: &JavaValue,
        report: &mut CompatibilityReport,
    ) -> Result<HomePieceOfFurniture, Sh3dError> {
        let object = self.object_handle(value)?;
        let class = self.class_name(object)?;
        if !matches!(
            class,
            "com.eteks.sweethome3d.model.HomePieceOfFurniture"
                | "com.eteks.sweethome3d.model.HomeDoorOrWindow"
        ) {
            return Err(self.error(format!("unsupported legacy furniture class {class}")));
        }
        let name = self
            .string_field(object, "name")?
            .ok_or_else(|| self.error("furniture has no name"))?;
        let mut piece = HomePieceOfFurniture::new(
            self.object_id(object)?,
            name,
            self.float_field(object, "width", 0.0)?,
            self.float_field(object, "depth", 0.0)?,
            self.float_field(object, "height", 0.0)?,
        );
        piece.properties = self.properties(object)?;
        piece.catalog_id = self.string_field(object, "catalogId")?;
        piece.description = self.string_field(object, "description")?;
        piece.information = self.string_field(object, "information")?;
        piece.creator = self.string_field(object, "creator")?;
        piece.x = self.float_field(object, "x", 0.0)?;
        piece.y = self.float_field(object, "y", 0.0)?;
        piece.elevation = self.float_field(object, "elevation", 0.0)?;
        piece.angle = self
            .float_field(object, "angle", 0.0)?
            .rem_euclid(2.0 * std::f32::consts::PI);
        piece.pitch = self.float_field(object, "pitch", 0.0)?;
        piece.roll = self.float_field(object, "roll", 0.0)?;
        piece.movable = self.bool_field(object, "movable", false)?;
        piece.visible = self.bool_field(object, "visible", true)?;
        piece.model_mirrored = self.bool_field(object, "modelMirrored", false)?;
        piece.name_visible = self.bool_field(object, "nameVisible", false)?;
        piece.name_angle = self.float_field(object, "nameAngle", 0.0)?;
        piece.name_x_offset = self.float_field(object, "nameXOffset", 0.0)?;
        piece.name_y_offset = self.float_field(object, "nameYOffset", 0.0)?;
        piece.name_style = self
            .field(object, "nameStyle")?
            .map(|value| self.text_style(value))
            .transpose()?
            .flatten();
        piece.drop_on_top_elevation = self.float_field(object, "dropOnTopElevation", 1.0)?;
        piece.model = self
            .field(object, "model")?
            .map(|value| self.content(value))
            .transpose()?
            .flatten();
        piece.icon = self
            .field(object, "icon")?
            .map(|value| self.content(value))
            .transpose()?
            .flatten();
        piece.plan_icon = self
            .field(object, "planIcon")?
            .map(|value| self.content(value))
            .transpose()?
            .flatten();
        if let Some(rotation) = self.field(object, "modelRotation")? {
            let rows = self.object_array(rotation)?;
            if rows.len() == 3 {
                let flattened = rows
                    .iter()
                    .map(|row| self.float_array(row))
                    .collect::<Result<Vec<_>, _>>()?
                    .into_iter()
                    .flatten()
                    .collect::<Vec<_>>();
                if let Ok(rotation) = flattened.try_into() {
                    piece.model_rotation = rotation;
                }
            }
        }
        piece.model_centered_at_origin =
            Some(self.bool_field(object, "modelCenteredAtOrigin", true)?);
        piece.back_face_shown = self.bool_field(object, "backFaceShown", false)?;
        let flags = self.int_field(object, "modelFlags", 0)? | i32::from(piece.back_face_shown);
        piece.model_flags = Some(flags);
        piece.model_size = self
            .required_field(object, "modelSize")
            .ok()
            .map(|value| self.long_object(value))
            .transpose()?
            .flatten()
            .and_then(|value| u64::try_from(value).ok());
        piece.door_or_window = self.bool_field(object, "doorOrWindow", false)?;
        piece.resizable = self.bool_field(object, "resizable", true)?;
        piece.deformable = self.bool_field(object, "deformable", true)?;
        piece.texturable = self.bool_field(object, "texturable", true)?;
        piece.horizontally_rotatable = self.bool_field(object, "horizontallyRotatable", true)?;
        piece.width_in_plan = Some(self.float_field(object, "widthInPlan", piece.width)?);
        piece.depth_in_plan = Some(self.float_field(object, "depthInPlan", piece.depth)?);
        piece.height_in_plan = Some(self.float_field(object, "heightInPlan", piece.height)?);
        piece.staircase_cut_out_shape = self.string_field(object, "staircaseCutOutShape")?;
        piece.color = self
            .required_field(object, "color")
            .ok()
            .map(|value| self.integer(value))
            .transpose()?
            .flatten()
            .map(|value| value as u32);
        piece.texture = self
            .field(object, "texture")?
            .map(|value| self.texture(value))
            .transpose()?
            .flatten();
        piece.materials = self
            .required_field(object, "modelMaterials")
            .ok()
            .map(|value| self.object_array(value))
            .transpose()?
            .unwrap_or_default()
            .iter()
            .map(|value| self.material(value))
            .collect::<Result<_, _>>()?;
        piece.shininess = self
            .required_field(object, "shininess")
            .ok()
            .map(|value| self.float_object(value))
            .transpose()?
            .flatten();
        piece.currency = self.string_field(object, "currency")?;
        piece.level_id = self.object_id_field(object, "level")?;
        if self.optional_handle_field(object, "price")?.is_some()
            || self
                .optional_handle_field(object, "valueAddedTaxPercentage")?
                .is_some()
        {
            report
                .issues
                .push(CompatibilityIssue::LegacyJavaProjection {
                    path: format!("/home/furniture/{}", piece.id),
                    detail: "legacy BigDecimal price values aren't projected".to_owned(),
                });
        }

        if class == "com.eteks.sweethome3d.model.HomeDoorOrWindow" {
            let sashes = self
                .required_field(object, "sashes")
                .ok()
                .map(|value| self.object_array(value))
                .transpose()?
                .unwrap_or_default()
                .iter()
                .map(|value| self.sash(value))
                .collect::<Result<_, _>>()?;
            piece.kind = FurnitureKind::DoorOrWindow(DoorOrWindowData {
                wall_thickness: self.float_field(object, "wallThickness", 1.0)?,
                wall_distance: self.float_field(object, "wallDistance", 0.0)?,
                wall_width: self.float_field(object, "wallWidth", 1.0)?,
                wall_left: self.float_field(object, "wallLeft", 0.0)?,
                wall_height: self.float_field(object, "wallHeight", 1.0)?,
                wall_top: self.float_field(object, "wallTop", 0.0)?,
                wall_cut_out_on_both_sides: self.bool_field(
                    object,
                    "wallCutOutOnBothSides",
                    false,
                )?,
                width_depth_deformable: self.bool_field(object, "widthDepthDeformable", true)?,
                cut_out_shape: self.string_field(object, "cutOutShape")?,
                bound_to_wall: self.bool_field(object, "boundToWall", true)?,
                sashes,
            });
            piece.door_or_window = true;
            piece.horizontally_rotatable = false;
        }
        Ok(piece)
    }

    fn sash(&self, value: &JavaValue) -> Result<Sash, Sh3dError> {
        let object = self.object_handle(value)?;
        self.expect_class(object, "com.eteks.sweethome3d.model.Sash")?;
        Ok(Sash {
            x_axis: self.float_field(object, "xAxis", 0.0)?,
            y_axis: self.float_field(object, "yAxis", 0.0)?,
            width: self.float_field(object, "width", 0.0)?,
            start_angle: self.float_field(object, "startAngle", 0.0)?,
            end_angle: self.float_field(object, "endAngle", 0.0)?,
        })
    }

    fn texture(&self, value: &JavaValue) -> Result<Option<HomeTexture>, Sh3dError> {
        let Some(object) = self.optional_handle(value)? else {
            return Ok(None);
        };
        self.expect_class(object, "com.eteks.sweethome3d.model.HomeTexture")?;
        let image = self
            .required_field(object, "image")
            .ok()
            .map(|value| self.content(value))
            .transpose()?
            .flatten();
        let Some(image) = image else {
            return Ok(None);
        };
        Ok(Some(HomeTexture {
            catalog_id: self.string_field(object, "catalogId")?,
            name: self.string_field(object, "name")?.unwrap_or_default(),
            creator: self.string_field(object, "creator")?,
            image,
            width: self.float_field(object, "width", 0.0)?,
            height: self.float_field(object, "height", 0.0)?,
            x_offset: self.float_field(object, "xOffset", 0.0)?,
            y_offset: self.float_field(object, "yOffset", 0.0)?,
            angle: self.float_field(object, "angle", 0.0)?,
            scale: self.float_field(object, "scale", 1.0)?,
            fitting_area: self.bool_field(object, "fittingArea", false)?,
            left_to_right_oriented: self.bool_field(object, "leftToRightOriented", true)?,
        }))
    }

    fn material(&self, value: &JavaValue) -> Result<HomeMaterial, Sh3dError> {
        let object = self.object_handle(value)?;
        self.expect_class(object, "com.eteks.sweethome3d.model.HomeMaterial")?;
        Ok(HomeMaterial {
            name: self.string_field(object, "name")?.unwrap_or_default(),
            key: self.string_field(object, "key")?,
            color: self
                .required_field(object, "color")
                .ok()
                .map(|value| self.integer(value))
                .transpose()?
                .flatten()
                .map(|value| value as u32),
            texture: self
                .field(object, "texture")?
                .map(|value| self.texture(value))
                .transpose()?
                .flatten(),
            shininess: self
                .required_field(object, "shininess")
                .ok()
                .map(|value| self.float_object(value))
                .transpose()?
                .flatten(),
        })
    }

    fn wall(&self, value: &JavaValue, home_wall_height: f32) -> Result<Wall, Sh3dError> {
        let object = self.object_handle(value)?;
        self.expect_class(object, "com.eteks.sweethome3d.model.Wall")?;
        Ok(Wall {
            id: self.object_id(object)?,
            properties: self.properties(object)?,
            x_start: self.float_field(object, "xStart", 0.0)?,
            y_start: self.float_field(object, "yStart", 0.0)?,
            x_end: self.float_field(object, "xEnd", 0.0)?,
            y_end: self.float_field(object, "yEnd", 0.0)?,
            thickness: self.float_field(object, "thickness", 0.0)?,
            height: self
                .required_field(object, "height")
                .ok()
                .map(|value| self.float_object(value))
                .transpose()?
                .flatten()
                .or(Some(home_wall_height)),
            height_at_end: self
                .required_field(object, "heightAtEnd")
                .ok()
                .map(|value| self.float_object(value))
                .transpose()?
                .flatten(),
            arc_extent: self
                .required_field(object, "arcExtent")
                .ok()
                .map(|value| self.float_object(value))
                .transpose()?
                .flatten(),
            level_id: self.object_id_field(object, "level")?,
            wall_at_start_id: self.object_id_field(object, "wallAtStart")?,
            wall_at_end_id: self.object_id_field(object, "wallAtEnd")?,
            left_side_color: self
                .required_field(object, "leftSideColor")
                .ok()
                .map(|value| self.integer(value))
                .transpose()?
                .flatten()
                .map(|value| value as u32),
            left_side_texture: self
                .field(object, "leftSideTexture")?
                .map(|value| self.texture(value))
                .transpose()?
                .flatten(),
            left_side_shininess: self.float_field(object, "leftSideShininess", 0.0)?,
            left_side_baseboard: None,
            right_side_color: self
                .required_field(object, "rightSideColor")
                .ok()
                .map(|value| self.integer(value))
                .transpose()?
                .flatten()
                .map(|value| value as u32),
            right_side_texture: self
                .field(object, "rightSideTexture")?
                .map(|value| self.texture(value))
                .transpose()?
                .flatten(),
            right_side_shininess: self.float_field(object, "rightSideShininess", 0.0)?,
            right_side_baseboard: None,
            symmetric: self.bool_field(object, "symmetric", true)?,
            pattern: self.pattern_field(object, "pattern")?,
            top_color: self
                .required_field(object, "topColor")
                .ok()
                .map(|value| self.integer(value))
                .transpose()?
                .flatten()
                .map(|value| value as u32),
        })
    }

    fn pattern_field(&self, object: usize, name: &str) -> Result<Option<String>, Sh3dError> {
        let Some(pattern) = self.optional_handle_field(object, name)? else {
            return Ok(None);
        };
        self.string_field(pattern, "name")
    }

    fn room(&self, value: &JavaValue) -> Result<Room, Sh3dError> {
        let object = self.object_handle(value)?;
        self.expect_class(object, "com.eteks.sweethome3d.model.Room")?;
        Ok(Room {
            id: self.object_id(object)?,
            properties: self.properties(object)?,
            points: self.points(self.required_field(object, "points")?)?,
            name: self.string_field(object, "name")?,
            name_x_offset: self.float_field(object, "nameXOffset", 0.0)?,
            name_y_offset: self.float_field(object, "nameYOffset", -40.0)?,
            name_style: self
                .field(object, "nameStyle")?
                .map(|value| self.text_style(value))
                .transpose()?
                .flatten(),
            name_angle: self.float_field(object, "nameAngle", 0.0)?,
            area_visible: self.bool_field(object, "areaVisible", false)?,
            area_x_offset: self.float_field(object, "areaXOffset", 0.0)?,
            area_y_offset: self.float_field(object, "areaYOffset", 0.0)?,
            area_style: self
                .field(object, "areaStyle")?
                .map(|value| self.text_style(value))
                .transpose()?
                .flatten(),
            area_angle: self.float_field(object, "areaAngle", 0.0)?,
            floor_visible: self.bool_field(object, "floorVisible", true)?,
            floor_color: self
                .required_field(object, "floorColor")
                .ok()
                .map(|value| self.integer(value))
                .transpose()?
                .flatten()
                .map(|value| value as u32),
            floor_texture: self
                .field(object, "floorTexture")?
                .map(|value| self.texture(value))
                .transpose()?
                .flatten(),
            floor_shininess: self.float_field(object, "floorShininess", 0.0)?,
            ceiling_visible: self.bool_field(object, "ceilingVisible", true)?,
            ceiling_color: self
                .required_field(object, "ceilingColor")
                .ok()
                .map(|value| self.integer(value))
                .transpose()?
                .flatten()
                .map(|value| value as u32),
            ceiling_texture: self
                .field(object, "ceilingTexture")?
                .map(|value| self.texture(value))
                .transpose()?
                .flatten(),
            ceiling_shininess: self.float_field(object, "ceilingShininess", 0.0)?,
            ceiling_flat: self.bool_field(object, "ceilingFlat", false)?,
            level_id: self.object_id_field(object, "level")?,
        })
    }

    fn polyline(&self, value: &JavaValue) -> Result<Polyline, Sh3dError> {
        let object = self.object_handle(value)?;
        self.expect_class(object, "com.eteks.sweethome3d.model.Polyline")?;
        Ok(Polyline {
            id: self.object_id(object)?,
            properties: self.properties(object)?,
            points: self.points(self.required_field(object, "points")?)?,
            thickness: self.float_field(object, "thickness", 1.0)?,
            cap_style: match self.string_field(object, "capStyleName")?.as_deref() {
                Some("ROUND") => PolylineCapStyle::Round,
                Some("SQUARE") => PolylineCapStyle::Square,
                _ => PolylineCapStyle::Butt,
            },
            join_style: match self.string_field(object, "joinStyleName")?.as_deref() {
                Some("CURVED") => PolylineJoinStyle::Curved,
                Some("BEVEL") => PolylineJoinStyle::Bevel,
                _ => PolylineJoinStyle::Miter,
            },
            dash_style: match self.string_field(object, "dashStyleName")?.as_deref() {
                Some("DOT") => PolylineDashStyle::Dot,
                Some("DASH") => PolylineDashStyle::Dash,
                Some("DASH_DOT") => PolylineDashStyle::DashDot,
                Some("DASH_DOT_DOT") => PolylineDashStyle::DashDotDot,
                Some("CUSTOMIZED") => PolylineDashStyle::Customized,
                _ => PolylineDashStyle::Solid,
            },
            dash_pattern: self
                .required_field(object, "dashPattern")
                .ok()
                .map(|value| self.float_array(value))
                .transpose()?
                .filter(|values| !values.is_empty()),
            dash_offset: self.float_field(object, "dashOffset", 0.0)?,
            start_arrow_style: parse_arrow_style(
                self.string_field(object, "startArrowStyleName")?.as_deref(),
            ),
            end_arrow_style: parse_arrow_style(
                self.string_field(object, "endArrowStyleName")?.as_deref(),
            ),
            closed_path: self.bool_field(object, "closedPath", false)?,
            color: self.int_field(object, "color", 0)? as u32,
            elevation: self
                .required_field(object, "elevation")
                .ok()
                .map(|value| self.float_object(value))
                .transpose()?
                .flatten(),
            level_id: self.object_id_field(object, "level")?,
        })
    }

    fn dimension_line(&self, value: &JavaValue) -> Result<DimensionLine, Sh3dError> {
        let object = self.object_handle(value)?;
        self.expect_class(object, "com.eteks.sweethome3d.model.DimensionLine")?;
        Ok(DimensionLine {
            id: self.object_id(object)?,
            properties: self.properties(object)?,
            x_start: self.float_field(object, "xStart", 0.0)?,
            y_start: self.float_field(object, "yStart", 0.0)?,
            elevation_start: self.float_field(object, "elevationStart", 0.0)?,
            x_end: self.float_field(object, "xEnd", 0.0)?,
            y_end: self.float_field(object, "yEnd", 0.0)?,
            elevation_end: self.float_field(object, "elevationEnd", 0.0)?,
            offset: self.float_field(object, "offset", 0.0)?,
            end_mark_size: 10.0,
            pitch: self.float_field(object, "pitch", 0.0)?,
            length_style: self
                .field(object, "lengthStyle")?
                .map(|value| self.text_style(value))
                .transpose()?
                .flatten(),
            color: self
                .required_field(object, "color")
                .ok()
                .map(|value| self.integer(value))
                .transpose()?
                .flatten()
                .map(|value| value as u32),
            visible_in_3d: self.bool_field(object, "visibleIn3D", false)?,
            level_id: self.object_id_field(object, "level")?,
        })
    }

    fn label(&self, value: &JavaValue) -> Result<Label, Sh3dError> {
        let object = self.object_handle(value)?;
        self.expect_class(object, "com.eteks.sweethome3d.model.Label")?;
        Ok(Label {
            id: self.object_id(object)?,
            properties: self.properties(object)?,
            text: self.string_field(object, "text")?.unwrap_or_default(),
            x: self.float_field(object, "x", 0.0)?,
            y: self.float_field(object, "y", 0.0)?,
            style: self
                .field(object, "style")?
                .map(|value| self.text_style(value))
                .transpose()?
                .flatten(),
            color: self
                .required_field(object, "color")
                .ok()
                .map(|value| self.integer(value))
                .transpose()?
                .flatten()
                .map(|value| value as u32),
            outline_color: self
                .required_field(object, "outlineColor")
                .ok()
                .map(|value| self.integer(value))
                .transpose()?
                .flatten()
                .map(|value| value as u32),
            angle: self.float_field(object, "angle", 0.0)?,
            pitch: self
                .required_field(object, "pitch")
                .ok()
                .map(|value| self.float_object(value))
                .transpose()?
                .flatten(),
            elevation: self.float_field(object, "elevation", 0.0)?,
            level_id: self.object_id_field(object, "level")?,
        })
    }

    fn text_style(&self, value: &JavaValue) -> Result<Option<TextStyle>, Sh3dError> {
        let Some(object) = self.optional_handle(value)? else {
            return Ok(None);
        };
        self.expect_class(object, "com.eteks.sweethome3d.model.TextStyle")?;
        let alignment = match self
            .required_field(object, "alignment")
            .ok()
            .and_then(|value| self.enum_constant(value).ok().flatten())
        {
            Some("LEFT") => TextAlignment::Left,
            Some("RIGHT") => TextAlignment::Right,
            _ => TextAlignment::Center,
        };
        Ok(Some(TextStyle {
            font_name: self.string_field(object, "fontName")?,
            font_size: self.float_field(object, "fontSize", 0.0)?,
            bold: self.bool_field(object, "bold", false)?,
            italic: self.bool_field(object, "italic", false)?,
            alignment,
        }))
    }

    fn error(&self, message: impl Into<String>) -> Sh3dError {
        Sh3dError::JavaSerialization(message.into())
    }

    fn context(&self, error: Sh3dError, context: impl AsRef<str>) -> Sh3dError {
        match error {
            Sh3dError::JavaSerialization(message) => {
                self.error(format!("{}: {message}", context.as_ref()))
            }
            other => other,
        }
    }
}

fn parse_aspect_ratio(name: &str) -> Option<AspectRatio> {
    match name {
        "FREE_RATIO" => Some(AspectRatio::FreeRatio),
        "VIEW_3D_RATIO" => Some(AspectRatio::View3dRatio),
        "RATIO_4_3" => Some(AspectRatio::Ratio4To3),
        "RATIO_3_2" => Some(AspectRatio::Ratio3To2),
        "RATIO_16_9" => Some(AspectRatio::Ratio16To9),
        "RATIO_2_1" => Some(AspectRatio::Ratio2To1),
        "RATIO_24_10" => Some(AspectRatio::Ratio24To10),
        "SQUARE_RATIO" => Some(AspectRatio::SquareRatio),
        _ => None,
    }
}

fn parse_arrow_style(name: Option<&str>) -> PolylineArrowStyle {
    match name {
        Some("DELTA") => PolylineArrowStyle::Delta,
        Some("OPEN") => PolylineArrowStyle::Open,
        Some("DISC") => PolylineArrowStyle::Disc,
        _ => PolylineArrowStyle::None,
    }
}
