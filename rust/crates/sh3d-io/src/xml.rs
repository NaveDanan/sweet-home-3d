use crate::archive::referenced_content_locators;
use crate::asset_licence::{ASSET_LICENCE_MANIFEST_ENTRY, decode_and_validate_manifest};
use crate::java_serialization::{JavaStreamLimits, decode_java_stream};
use crate::legacy::{legacy_content_lookups, project_legacy_home};
use crate::recovery::{
    HomeReadOptions, HomeRecovery, UnrecoverableHomeError, collect_archive,
    validate_and_repair_content,
};
use crate::{
    AssetLicenceManifest, DRAWING_SET_JAVA_PROPERTY, DRAWING_SET_UNREADABLE_PROPERTY, Sh3dError,
    TERRAIN_JAVA_PROPERTY, TERRAIN_UNREADABLE_PROPERTY, decode_unreadable_element,
    encode_unreadable_element,
};
use glam::Vec2;
use quick_xml::events::{BytesStart, Event};
use quick_xml::reader::Reader;
use sh3d_core::{
    AspectRatio, BackgroundImage, Baseboard, Camera, CameraKind, CameraLens, Compass,
    ContentProperty, DimensionLine, DoorOrWindowData, DrawingMode, FurnitureKind, Home,
    HomeEnvironment, HomeMaterial, HomePieceOfFurniture, HomePrint, HomeTexture, Label, Level,
    LightData, LightSource, ObjectId, PaperOrientation, Polyline, PolylineArrowStyle,
    PolylineCapStyle, PolylineDashStyle, PolylineJoinStyle, PropertyValue, Room, Sash, Shelf,
    ShelfUnitData, TextAlignment, TextStyle, Transformation, Wall,
};
use std::collections::{BTreeMap, BTreeSet};
use std::io::{BufRead, Cursor, Read, Seek};

/// The physical representation from which [`HomeReadResult::home`] was decoded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HomeSource {
    StandaloneXml,
    Sh3dArchiveXml,
    Sh3dArchiveBinary,
}

/// A precise record of data that the current Rust domain model can't retain yet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CompatibilityIssue {
    MissingVersionDefaulted {
        version: u64,
    },
    NewerVersion {
        version: u64,
        supported: u64,
    },
    UnsupportedElement {
        path: String,
        element: String,
    },
    UnsupportedAttribute {
        path: String,
        element: String,
        attribute: String,
        value: String,
    },
    FurnitureSubtypeFlattened {
        path: String,
        subtype: String,
    },
    NestedFurnitureOmitted {
        path: String,
        descendants: usize,
    },
    GeneratedId {
        path: String,
        element: String,
        id: ObjectId,
    },
    UnresolvedLevelReference {
        path: String,
        element_id: ObjectId,
        level_id: ObjectId,
    },
    UnresolvedSelectedLevel {
        level_id: ObjectId,
    },
    UnresolvedWallReference {
        wall_id: ObjectId,
        attribute: String,
        referenced_wall_id: ObjectId,
    },
    UnsupportedHomeContentProperty {
        name: String,
    },
    MissingContentReference {
        path: String,
        element: String,
        attribute: String,
    },
    UnknownEnumValue {
        path: String,
        attribute: String,
        value: String,
    },
    LegacyJavaProjection {
        path: String,
        detail: String,
    },
    UnreadableEmbeddedData {
        path: String,
        element: String,
        detail: String,
    },
    NewerEmbeddedSchema {
        path: String,
        element: String,
        version: u32,
        supported: u32,
    },
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CompatibilityReport {
    pub issues: Vec<CompatibilityIssue>,
}

impl CompatibilityReport {
    pub fn is_lossless_for_current_model(&self) -> bool {
        self.issues.is_empty()
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct HomeReadResult {
    pub home: Home,
    pub source: HomeSource,
    pub compatibility: CompatibilityReport,
    pub recovery: HomeRecovery,
    /// Content-resolution calls made while decoding the representation.
    /// Repeated locators are retained because Java diagnoses distinct content
    /// objects independently even when they point at the same ZIP entry.
    pub content_lookups: Vec<String>,
    /// Exact provenance and licence evidence embedded with portable visual assets.
    pub asset_licence_manifest: Option<AssetLicenceManifest>,
}

/// Reads either a standalone Sweet Home 3D XML document or a ZIP-based `.sh3d`.
///
/// As in `DefaultHomeInputStream`, `Home.xml` wins when a ZIP also contains the
/// legacy Java-serialized `Home` entry. Archives without XML fall back to the
/// bounded Java object-stream decoder.
pub fn read_home<R: Read + Seek>(input: R) -> Result<HomeReadResult, Sh3dError> {
    read_home_with_options(input, &HomeReadOptions::default())
}

pub fn read_home_with_options<R: Read + Seek>(
    input: R,
    options: &HomeReadOptions<'_>,
) -> Result<HomeReadResult, Sh3dError> {
    match read_home_inner(input, options) {
        Err(error) => Err(error.normalize_interrupted()),
        result => result,
    }
}

fn read_home_inner<R: Read + Seek>(
    mut input: R,
    options: &HomeReadOptions<'_>,
) -> Result<HomeReadResult, Sh3dError> {
    let mut bytes = Vec::new();
    let mut buffer = [0_u8; 8192];
    loop {
        let size = input.read(&mut buffer)?;
        if size == 0 {
            break;
        }
        if bytes.len().saturating_add(size) > options.limits.max_archive_bytes {
            return Err(Sh3dError::InputTooLarge {
                limit: options.limits.max_archive_bytes,
            });
        }
        bytes.extend_from_slice(&buffer[..size]);
    }
    let is_zip = bytes.len() >= 4
        && matches!(
            bytes[..4],
            [b'P', b'K', 3, 4] | [b'P', b'K', 5, 6] | [b'P', b'K', 7, 8]
        );

    if is_zip {
        let archive = collect_archive(&bytes, options.limits)?;
        let asset_licence_manifest = archive
            .entry(ASSET_LICENCE_MANIFEST_ENTRY)
            .map(|bytes| decode_and_validate_manifest(bytes, |name| archive.entry(name)))
            .transpose()?;
        let mut result = if let Some(xml) = archive.entry("Home.xml") {
            let mut result = read_home_xml(Cursor::new(xml))?;
            result.source = HomeSource::Sh3dArchiveXml;
            result.content_lookups = referenced_content_locators(&result.home);
            result
        } else if let Some(binary) = archive.entry("Home") {
            let limits = JavaStreamLimits::default();
            if binary.len() > limits.max_input_bytes {
                return Err(Sh3dError::JavaSerialization(format!(
                    "Home entry has {} bytes, limit is {}",
                    binary.len(),
                    limits.max_input_bytes
                )));
            }
            let stream = decode_java_stream(binary, limits)?;
            let content_lookups = legacy_content_lookups(&stream)?;
            let (home, compatibility) = project_legacy_home(&stream)?;
            HomeReadResult {
                home,
                source: HomeSource::Sh3dArchiveBinary,
                compatibility,
                recovery: HomeRecovery::default(),
                content_lookups,
                asset_licence_manifest: None,
            }
        } else {
            return Err(UnrecoverableHomeError {
                archive_issues: archive.issues,
            }
            .into());
        };
        result.asset_licence_manifest = asset_licence_manifest;
        validate_and_repair_content(result, &archive, options.catalog_replacement)
    } else {
        read_home_xml(Cursor::new(bytes))
    }
}

/// Incrementally decodes a `Home.xml` stream into the model currently exposed
/// by `sh3d-core`.
pub fn read_home_xml<R: BufRead>(input: R) -> Result<HomeReadResult, Sh3dError> {
    XmlDecoder::new().decode(input)
}

#[derive(Debug, Default)]
struct ElementFrame {
    name: String,
    path: String,
    attrs: BTreeMap<String, String>,
    attributes_in_order: Vec<(String, String)>,
    properties: BTreeMap<String, PropertyValue>,
    points: Vec<Vec2>,
    text: String,
    label_text: Option<String>,
    text_styles: BTreeMap<String, TextStyle>,
    textures: BTreeMap<String, HomeTexture>,
    baseboards: BTreeMap<String, Baseboard>,
    background_image: Option<BackgroundImage>,
    cameras: Vec<Camera>,
    furniture: Vec<HomePieceOfFurniture>,
    sashes: Vec<Sash>,
    light_sources: Vec<LightSource>,
    light_source_material_names: Vec<String>,
    shelves: Vec<Shelf>,
    materials: Vec<HomeMaterial>,
    transformations: Vec<Transformation>,
    furniture_visible_properties: Vec<String>,
    printed_level_ids: Vec<ObjectId>,
}

struct XmlDecoder {
    frames: Vec<ElementFrame>,
    home: Option<Home>,
    report: CompatibilityReport,
    root_seen: bool,
    root_closed: bool,
}

impl XmlDecoder {
    fn new() -> Self {
        Self {
            frames: Vec::new(),
            home: None,
            report: CompatibilityReport::default(),
            root_seen: false,
            root_closed: false,
        }
    }

    fn decode<R: BufRead>(mut self, input: R) -> Result<HomeReadResult, Sh3dError> {
        let mut reader = Reader::from_reader(input);
        reader.config_mut().trim_text(false);
        let mut buffer = Vec::new();

        loop {
            match reader
                .read_event_into(&mut buffer)
                .map_err(|error| Sh3dError::Xml(error.to_string()))?
            {
                Event::Start(start) => {
                    let frame = self.frame_from_start(&start, reader.decoder())?;
                    self.start(frame)?;
                }
                Event::Empty(start) => {
                    let frame = self.frame_from_start(&start, reader.decoder())?;
                    self.start(frame)?;
                    let name = self
                        .frames
                        .last()
                        .expect("a just-started frame must exist")
                        .name
                        .clone();
                    self.end(&name)?;
                }
                Event::End(end) => {
                    let name = String::from_utf8_lossy(end.name().as_ref()).into_owned();
                    self.end(&name)?;
                }
                Event::Text(text) => {
                    if let Some(frame) = self.frames.last_mut() {
                        let decoded = text
                            .decode()
                            .map_err(|error| Sh3dError::Xml(error.to_string()))?;
                        let unescaped = quick_xml::escape::unescape(&decoded)
                            .map_err(|error| Sh3dError::Xml(error.to_string()))?;
                        frame.text.push_str(&unescaped);
                    }
                }
                Event::CData(text) => {
                    if let Some(frame) = self.frames.last_mut() {
                        frame.text.push_str(
                            &text
                                .decode()
                                .map_err(|error| Sh3dError::Xml(error.to_string()))?,
                        );
                    }
                }
                Event::GeneralRef(reference) => {
                    if let Some(frame) = self.frames.last_mut() {
                        let name = reference
                            .decode()
                            .map_err(|error| Sh3dError::Xml(error.to_string()))?;
                        let encoded = format!("&{name};");
                        let unescaped = quick_xml::escape::unescape(&encoded)
                            .map_err(|error| Sh3dError::Xml(error.to_string()))?;
                        frame.text.push_str(&unescaped);
                    }
                }
                Event::Eof => break,
                Event::Decl(_) | Event::PI(_) | Event::Comment(_) | Event::DocType(_) => {}
            }
            buffer.clear();
        }

        if !self.root_seen {
            return Err(Sh3dError::MissingRoot);
        }
        if !self.root_closed || !self.frames.is_empty() {
            return Err(Sh3dError::Xml("unclosed <home> root".to_owned()));
        }
        let mut home = self.home.take().ok_or(Sh3dError::MissingRoot)?;
        self.resolve_levels(&mut home);
        home.modified = false;
        Ok(HomeReadResult {
            home,
            source: HomeSource::StandaloneXml,
            compatibility: self.report,
            recovery: HomeRecovery::default(),
            content_lookups: Vec::new(),
            asset_licence_manifest: None,
        })
    }

    fn frame_from_start(
        &self,
        start: &BytesStart<'_>,
        decoder: quick_xml::encoding::Decoder,
    ) -> Result<ElementFrame, Sh3dError> {
        let name = String::from_utf8_lossy(start.name().as_ref()).into_owned();
        let mut attrs = BTreeMap::new();
        let mut attributes_in_order = Vec::new();
        for attribute in start.attributes().with_checks(true) {
            let attribute = attribute.map_err(|error| Sh3dError::Xml(error.to_string()))?;
            let key = String::from_utf8_lossy(attribute.key.as_ref()).into_owned();
            let value = attribute
                .decoded_and_normalized_value(quick_xml::XmlVersion::Implicit1_0, decoder)
                .map_err(|error| Sh3dError::Xml(error.to_string()))?
                .into_owned();
            attrs.insert(key.clone(), value.clone());
            attributes_in_order.push((key, value));
        }
        let path = if let Some(parent) = self.frames.last() {
            format!("{}/{}", parent.path, name)
        } else {
            format!("/{name}")
        };
        Ok(ElementFrame {
            name,
            path,
            attrs,
            attributes_in_order,
            ..ElementFrame::default()
        })
    }

    fn start(&mut self, frame: ElementFrame) -> Result<(), Sh3dError> {
        if self.frames.is_empty() {
            if self.root_seen {
                return Err(Sh3dError::Xml("multiple XML root elements".to_owned()));
            }
            if frame.name != "home" {
                return Err(Sh3dError::InvalidRoot(frame.name));
            }
            self.root_seen = true;
            self.home = Some(self.create_home(&frame)?);
        }

        self.report_unsupported(&frame);
        self.frames.push(frame);
        Ok(())
    }

    fn end(&mut self, end_name: &str) -> Result<(), Sh3dError> {
        let frame = self
            .frames
            .pop()
            .ok_or_else(|| Sh3dError::Xml(format!("unexpected closing </{end_name}>")))?;
        if frame.name != end_name {
            return Err(Sh3dError::Xml(format!(
                "closing </{end_name}> does not match <{}>",
                frame.name
            )));
        }
        let parent_name = self.frames.last().map(|parent| parent.name.clone());

        match frame.name.as_str() {
            "property" => self.finish_property(frame)?,
            "point" => self.finish_point(frame)?,
            "textStyle" => self.finish_text_style(frame)?,
            "texture" => self.finish_texture(frame)?,
            "baseboard" => self.finish_baseboard(frame)?,
            "backgroundImage" => self.finish_background_image(frame)?,
            "printedLevel" if parent_name.as_deref() == Some("print") => {
                let level_id = ObjectId::from(required(&frame, "level")?);
                if let Some(parent) = self.frames.last_mut() {
                    parent.printed_level_ids.push(level_id);
                }
            }
            "furnitureVisibleProperty" => self.finish_furniture_visible_property(frame)?,
            "sash" => self.finish_sash(frame)?,
            "lightSource" => self.finish_light_source(frame)?,
            "lightSourceMaterial" => self.finish_light_source_material(frame)?,
            "shelf" => self.finish_shelf(frame)?,
            "material" => self.finish_material(frame)?,
            "transformation" => self.finish_transformation(frame)?,
            "text" => {
                if let Some(parent) = self.frames.last_mut() {
                    parent.label_text = Some(frame.text);
                }
            }
            "environment" if parent_name.as_deref() == Some("home") => {
                let environment = self.create_environment(&frame)?;
                self.home_mut()?.environment = environment;
            }
            "site" if parent_name.as_deref() == Some("home") => {
                let site = sh3d_core::Site {
                    id: object_id_attr(&frame, "id").unwrap_or_else(|| ObjectId::generated("site")),
                    properties: frame.properties.clone(),
                    x: required_f32(&frame, "x")?,
                    y: required_f32(&frame, "y")?,
                    width: required_f32(&frame, "width")?,
                    depth: required_f32(&frame, "depth")?,
                    angle: optional_f32(&frame, "angle")?.unwrap_or(0.0),
                    visible: !is_false(frame.attrs.get("visible")),
                };
                if !site.is_valid() {
                    return Err(Sh3dError::Xml("Invalid Site dimensions".into()));
                }
                self.home_mut()?.site = Some(site);
            }
            "terrain" if parent_name.as_deref() == Some("home") => {
                self.finish_terrain(frame)?;
            }
            "drawingSet" if parent_name.as_deref() == Some("home") => {
                self.finish_drawing_set(frame)?;
            }
            "compass" if parent_name.as_deref() == Some("home") => {
                self.home_mut()?.compass = self.create_compass(&frame)?;
            }
            "print" if parent_name.as_deref() == Some("home") => {
                self.home_mut()?.print = Some(create_print(&frame)?);
            }
            "camera" | "observerCamera" => self.finish_camera(frame)?,
            "level" if parent_name.as_deref() == Some("home") => {
                let level = self.create_level(&frame)?;
                self.home_mut()?.levels.push(level);
            }
            "pieceOfFurniture" | "doorOrWindow" | "light" | "shelfUnit" | "furnitureGroup" => {
                let piece = self.create_piece(&frame, frame.name == "furnitureGroup")?;
                if parent_name.as_deref() == Some("furnitureGroup") {
                    if let Some(parent) = self.frames.last_mut() {
                        parent.furniture.push(piece);
                    }
                } else if parent_name.as_deref() == Some("home") {
                    self.home_mut()?.furniture.push(piece);
                }
            }
            "wall" if parent_name.as_deref() == Some("home") => {
                let wall = self.create_wall(&frame)?;
                self.home_mut()?.walls.push(wall);
            }
            "room" if parent_name.as_deref() == Some("home") => {
                let room = self.create_room(&frame)?;
                self.home_mut()?.rooms.push(room);
            }
            "polyline" if parent_name.as_deref() == Some("home") => {
                let polyline = self.create_polyline(&frame)?;
                self.home_mut()?.polylines.push(polyline);
            }
            "dimensionLine" if parent_name.as_deref() == Some("home") => {
                let line = self.create_dimension_line(&frame)?;
                self.home_mut()?.dimension_lines.push(line);
            }
            "label" if parent_name.as_deref() == Some("home") => {
                let label = self.create_label(&frame)?;
                self.home_mut()?.labels.push(label);
            }
            "home" => {
                self.finish_home(&frame)?;
                self.root_closed = true;
            }
            _ => {}
        }
        Ok(())
    }

    fn create_home(&mut self, frame: &ElementFrame) -> Result<Home, Sh3dError> {
        let wall_height = optional_f32(frame, "wallHeight")?.unwrap_or(250.0);
        let mut home = Home::new(wall_height);
        if let Some(version) = frame.attrs.get("version") {
            let parsed = version
                .parse::<u64>()
                .map_err(|_| invalid(frame, "version", version))?;
            if parsed == 0 {
                return Err(invalid(frame, "version", version));
            }
            home.version = parsed;
            if parsed > sh3d_core::CURRENT_HOME_VERSION {
                self.report.issues.push(CompatibilityIssue::NewerVersion {
                    version: parsed,
                    supported: sh3d_core::CURRENT_HOME_VERSION,
                });
            }
        } else {
            self.report
                .issues
                .push(CompatibilityIssue::MissingVersionDefaulted {
                    version: home.version,
                });
        }
        home.name = frame.attrs.get("name").cloned();
        home.base_plan_locked = is_true(frame.attrs.get("basePlanLocked"));
        home.active_camera = match frame.attrs.get("camera").map(String::as_str) {
            Some("observerCamera") => CameraKind::Observer,
            Some("topCamera") | None => CameraKind::Top,
            Some(value) => {
                self.report
                    .issues
                    .push(CompatibilityIssue::UnknownEnumValue {
                        path: frame.path.clone(),
                        attribute: "camera".to_owned(),
                        value: value.to_owned(),
                    });
                CameraKind::Top
            }
        };
        home.selected_level_id = object_id_attr(frame, "selectedLevel");
        home.furniture_sorted_property_name = frame.attrs.get("furnitureSortedProperty").cloned();
        home.furniture_descending_sorted = is_true(frame.attrs.get("furnitureDescendingSorted"));
        Ok(home)
    }

    fn finish_home(&mut self, frame: &ElementFrame) -> Result<(), Sh3dError> {
        let unsupported_content_properties = frame
            .properties
            .iter()
            .filter_map(|(name, value)| {
                matches!(value, PropertyValue::Content(_)).then_some(name.clone())
            })
            .collect::<Vec<_>>();
        {
            let home = self.home_mut()?;
            home.background_image = frame.background_image.clone();
            if !frame.furniture_visible_properties.is_empty() {
                home.furniture_visible_property_names = frame.furniture_visible_properties.clone();
            }
            for (name, value) in &frame.properties {
                match value {
                    PropertyValue::String(value) => {
                        if matches!(
                            name.as_str(),
                            TERRAIN_UNREADABLE_PROPERTY | DRAWING_SET_UNREADABLE_PROPERTY
                        ) && home.properties.contains_key(name)
                        {
                            continue;
                        }
                        home.properties.insert(name.clone(), value.clone());
                    }
                    PropertyValue::Content(_) => {}
                }
            }
        }
        for name in unsupported_content_properties {
            self.report
                .issues
                .push(CompatibilityIssue::UnsupportedHomeContentProperty { name });
        }
        let home = self
            .home
            .as_mut()
            .ok_or_else(|| Sh3dError::Xml("home child encountered before <home>".to_owned()))?;
        migrate_embedded_properties(home, &mut self.report);
        Ok(())
    }

    fn finish_terrain(&mut self, frame: ElementFrame) -> Result<(), Sh3dError> {
        self.report_newer_embedded_schema(&frame, sh3d_core::terrain::TERRAIN_SCHEMA_VERSION);
        match embedded_json::<sh3d_core::Terrain>(&frame) {
            Ok((terrain, _)) => {
                self.home_mut()?.terrain = Some(terrain);
            }
            Err(detail) => {
                self.report
                    .issues
                    .push(CompatibilityIssue::UnreadableEmbeddedData {
                        path: frame.path,
                        element: frame.name,
                        detail,
                    });
                let unreadable = encode_unreadable_element(&frame.attributes_in_order, &frame.text);
                self.home_mut()?
                    .properties
                    .insert(TERRAIN_UNREADABLE_PROPERTY.to_owned(), unreadable);
            }
        }
        Ok(())
    }

    fn finish_drawing_set(&mut self, frame: ElementFrame) -> Result<(), Sh3dError> {
        self.report_newer_embedded_schema(&frame, sh3d_core::drawing::DRAWING_SET_SCHEMA_VERSION);
        match embedded_json::<sh3d_core::DrawingSet>(&frame) {
            Ok((drawing_set, _)) => {
                self.home_mut()?.drawing_set = Some(drawing_set);
            }
            Err(detail) => {
                self.report
                    .issues
                    .push(CompatibilityIssue::UnreadableEmbeddedData {
                        path: frame.path,
                        element: frame.name,
                        detail,
                    });
                let unreadable = encode_unreadable_element(&frame.attributes_in_order, &frame.text);
                self.home_mut()?
                    .properties
                    .insert(DRAWING_SET_UNREADABLE_PROPERTY.to_owned(), unreadable);
            }
        }
        Ok(())
    }

    fn report_newer_embedded_schema(&mut self, frame: &ElementFrame, supported: u32) {
        if let Some(version) = frame
            .attrs
            .get("schemaVersion")
            .and_then(|version| version.parse::<u32>().ok())
            .filter(|version| *version > supported)
        {
            self.report
                .issues
                .push(CompatibilityIssue::NewerEmbeddedSchema {
                    path: frame.path.clone(),
                    element: frame.name.clone(),
                    version,
                    supported,
                });
        }
    }

    fn finish_property(&mut self, frame: ElementFrame) -> Result<(), Sh3dError> {
        let name = required(&frame, "name")?.to_owned();
        let value = required(&frame, "value")?.to_owned();
        let value = match frame.attrs.get("type").map(String::as_str) {
            Some("CONTENT") => PropertyValue::Content(ContentProperty(value)),
            Some("STRING") | None => PropertyValue::String(value),
            Some(other) => {
                self.report
                    .issues
                    .push(CompatibilityIssue::UnknownEnumValue {
                        path: frame.path,
                        attribute: "type".to_owned(),
                        value: other.to_owned(),
                    });
                PropertyValue::String(value)
            }
        };
        if let Some(parent) = self.frames.last_mut() {
            parent.properties.insert(name, value);
        }
        Ok(())
    }

    fn finish_furniture_visible_property(&mut self, frame: ElementFrame) -> Result<(), Sh3dError> {
        if let Some(parent) = self.frames.last_mut() {
            parent
                .furniture_visible_properties
                .push(required(&frame, "name")?.to_owned());
        }
        Ok(())
    }

    fn finish_point(&mut self, frame: ElementFrame) -> Result<(), Sh3dError> {
        let point = Vec2::new(required_f32(&frame, "x")?, required_f32(&frame, "y")?);
        if let Some(parent) = self.frames.last_mut() {
            parent.points.push(point);
        }
        Ok(())
    }

    fn finish_text_style(&mut self, frame: ElementFrame) -> Result<(), Sh3dError> {
        let alignment = self
            .enum_attribute(&frame, "alignment", |value| match value {
                "LEFT" => Some(TextAlignment::Left),
                "CENTER" => Some(TextAlignment::Center),
                "RIGHT" => Some(TextAlignment::Right),
                _ => None,
            })
            .unwrap_or_default();
        let style = TextStyle {
            font_name: frame.attrs.get("fontName").cloned(),
            font_size: required_f32(&frame, "fontSize")?,
            bold: is_true(frame.attrs.get("bold")),
            italic: is_true(frame.attrs.get("italic")),
            alignment,
        };
        if let Some(parent) = self.frames.last_mut() {
            let key = frame.attrs.get("attribute").cloned().unwrap_or_default();
            parent.text_styles.insert(key, style);
        }
        Ok(())
    }

    fn finish_texture(&mut self, frame: ElementFrame) -> Result<(), Sh3dError> {
        let image = if let Some(image) = frame.attrs.get("image") {
            ContentProperty(image.clone())
        } else {
            self.report
                .issues
                .push(CompatibilityIssue::MissingContentReference {
                    path: frame.path.clone(),
                    element: frame.name.clone(),
                    attribute: "image".to_owned(),
                });
            ContentProperty(String::new())
        };
        let texture = HomeTexture {
            catalog_id: frame.attrs.get("catalogId").cloned(),
            name: required(&frame, "name")?.to_owned(),
            creator: frame.attrs.get("creator").cloned(),
            image,
            width: required_f32(&frame, "width")?,
            height: required_f32(&frame, "height")?,
            x_offset: optional_f32(&frame, "xOffset")?.unwrap_or(0.0),
            y_offset: optional_f32(&frame, "yOffset")?.unwrap_or(0.0),
            angle: optional_f32(&frame, "angle")?.unwrap_or(0.0),
            scale: optional_f32(&frame, "scale")?.unwrap_or(1.0),
            fitting_area: is_true(frame.attrs.get("fittingArea")),
            left_to_right_oriented: !is_false(frame.attrs.get("leftToRightOriented")),
        };
        if let Some(parent) = self.frames.last_mut() {
            let key = frame.attrs.get("attribute").cloned().unwrap_or_default();
            parent.textures.insert(key, texture);
        }
        Ok(())
    }

    fn finish_baseboard(&mut self, frame: ElementFrame) -> Result<(), Sh3dError> {
        let baseboard = Baseboard {
            thickness: required_f32(&frame, "thickness")?,
            height: required_f32(&frame, "height")?,
            color: optional_color(&frame, "color")?,
            texture: frame.textures.get("").cloned(),
        };
        if let Some(parent) = self.frames.last_mut() {
            let key = required(&frame, "attribute")?.to_owned();
            parent.baseboards.insert(key, baseboard);
        }
        Ok(())
    }

    fn finish_background_image(&mut self, frame: ElementFrame) -> Result<(), Sh3dError> {
        let image = BackgroundImage {
            image: ContentProperty(required(&frame, "image")?.to_owned()),
            scale_distance: required_f32(&frame, "scaleDistance")?,
            scale_distance_x_start: required_f32(&frame, "scaleDistanceXStart")?,
            scale_distance_y_start: required_f32(&frame, "scaleDistanceYStart")?,
            scale_distance_x_end: required_f32(&frame, "scaleDistanceXEnd")?,
            scale_distance_y_end: required_f32(&frame, "scaleDistanceYEnd")?,
            x_origin: optional_f32(&frame, "xOrigin")?.unwrap_or(0.0),
            y_origin: optional_f32(&frame, "yOrigin")?.unwrap_or(0.0),
            visible: !is_false(frame.attrs.get("visible")),
        };
        if let Some(parent) = self.frames.last_mut() {
            parent.background_image = Some(image);
        }
        Ok(())
    }

    fn finish_sash(&mut self, frame: ElementFrame) -> Result<(), Sh3dError> {
        let sash = Sash {
            x_axis: required_f32(&frame, "xAxis")?,
            y_axis: required_f32(&frame, "yAxis")?,
            width: required_f32(&frame, "width")?,
            start_angle: required_f32(&frame, "startAngle")?,
            end_angle: required_f32(&frame, "endAngle")?,
        };
        if let Some(parent) = self.frames.last_mut() {
            parent.sashes.push(sash);
        }
        Ok(())
    }

    fn finish_light_source(&mut self, frame: ElementFrame) -> Result<(), Sh3dError> {
        let light_source = LightSource {
            x: required_f32(&frame, "x")?,
            y: required_f32(&frame, "y")?,
            z: required_f32(&frame, "z")?,
            color: optional_color(&frame, "color")?.ok_or_else(|| Sh3dError::MissingAttribute {
                element: frame.name.clone(),
                attribute: "color".to_owned(),
            })?,
            diameter: optional_f32(&frame, "diameter")?,
        };
        if let Some(parent) = self.frames.last_mut() {
            parent.light_sources.push(light_source);
        }
        Ok(())
    }

    fn finish_light_source_material(&mut self, frame: ElementFrame) -> Result<(), Sh3dError> {
        if let Some(parent) = self.frames.last_mut() {
            parent
                .light_source_material_names
                .push(required(&frame, "name")?.to_owned());
        }
        Ok(())
    }

    fn finish_shelf(&mut self, frame: ElementFrame) -> Result<(), Sh3dError> {
        let shelf = Shelf {
            elevation: optional_f32(&frame, "elevation")?,
            x_lower: optional_f32(&frame, "xLower")?,
            y_lower: optional_f32(&frame, "yLower")?,
            z_lower: optional_f32(&frame, "zLower")?,
            x_upper: optional_f32(&frame, "xUpper")?,
            y_upper: optional_f32(&frame, "yUpper")?,
            z_upper: optional_f32(&frame, "zUpper")?,
        };
        if let Some(parent) = self.frames.last_mut() {
            parent.shelves.push(shelf);
        }
        Ok(())
    }

    fn finish_material(&mut self, frame: ElementFrame) -> Result<(), Sh3dError> {
        let material = HomeMaterial {
            name: required(&frame, "name")?.to_owned(),
            key: frame.attrs.get("key").cloned(),
            color: optional_color(&frame, "color")?,
            texture: frame.textures.get("").cloned(),
            shininess: optional_f32(&frame, "shininess")?,
        };
        if let Some(parent) = self.frames.last_mut() {
            parent.materials.push(material);
        }
        Ok(())
    }

    fn finish_transformation(&mut self, frame: ElementFrame) -> Result<(), Sh3dError> {
        let values = required_f32_list(&frame, "matrix", 12)?;
        let matrix: [f32; 12] = values.try_into().expect("validated matrix length");
        let transformation = Transformation {
            name: required(&frame, "name")?.to_owned(),
            matrix,
        };
        if let Some(parent) = self.frames.last_mut() {
            parent.transformations.push(transformation);
        }
        Ok(())
    }

    fn enum_attribute<T>(
        &mut self,
        frame: &ElementFrame,
        attribute: &str,
        parse: impl FnOnce(&str) -> Option<T>,
    ) -> Option<T> {
        let value = frame.attrs.get(attribute)?;
        if let Some(value) = parse(value) {
            Some(value)
        } else {
            self.report
                .issues
                .push(CompatibilityIssue::UnknownEnumValue {
                    path: frame.path.clone(),
                    attribute: attribute.to_owned(),
                    value: value.clone(),
                });
            None
        }
    }

    fn create_environment(&mut self, frame: &ElementFrame) -> Result<HomeEnvironment, Sh3dError> {
        let mut environment = HomeEnvironment {
            properties: frame.properties.clone(),
            ..HomeEnvironment::default()
        };
        environment.observer_camera_elevation_adjusted =
            !is_false(frame.attrs.get("observerCameraElevationAdjusted"));
        if let Some(color) = optional_color(frame, "groundColor")? {
            environment.ground_color = color;
        }
        environment.ground_texture = frame.textures.get("groundTexture").cloned();
        environment.background_image_visible_on_ground_3d =
            is_true(frame.attrs.get("backgroundImageVisibleOnGround3D"));
        if let Some(color) = optional_color(frame, "skyColor")? {
            environment.sky_color = color;
        }
        environment.sky_texture = frame.textures.get("skyTexture").cloned();
        if let Some(color) = optional_color(frame, "lightColor")? {
            environment.light_color = color;
        }
        if let Some(color) = optional_color(frame, "ceillingLightColor")? {
            environment.ceiling_light_color = color;
        }
        if let Some(alpha) = optional_f32(frame, "wallsAlpha")? {
            environment.walls_alpha = alpha;
        }
        if let Some(mode) = self.enum_attribute(frame, "drawingMode", |value| match value {
            "FILL" => Some(DrawingMode::Fill),
            "OUTLINE" => Some(DrawingMode::Outline),
            "FILL_AND_OUTLINE" => Some(DrawingMode::FillAndOutline),
            _ => None,
        }) {
            environment.drawing_mode = mode;
        }
        environment.subpart_size_under_light =
            optional_f32(frame, "subpartSizeUnderLight")?.unwrap_or(0.0);
        environment.all_levels_visible = is_true(frame.attrs.get("allLevelsVisible"));
        environment.photo_width = optional_u32(frame, "photoWidth")?.unwrap_or(400);
        environment.photo_height = optional_u32(frame, "photoHeight")?.unwrap_or(300);
        if let Some(ratio) = self.enum_attribute(frame, "photoAspectRatio", parse_aspect_ratio) {
            environment.photo_aspect_ratio = ratio;
        }
        environment.photo_quality = optional_u32(frame, "photoQuality")?.unwrap_or(0);
        environment.video_width = optional_u32(frame, "videoWidth")?.unwrap_or(320);
        if let Some(ratio) = self.enum_attribute(frame, "videoAspectRatio", parse_aspect_ratio) {
            environment.video_aspect_ratio = ratio;
        }
        environment.video_quality = optional_u32(frame, "videoQuality")?.unwrap_or(0);
        environment.video_speed = optional_f32(frame, "videoSpeed")?.unwrap_or(2_400.0 / 3_600.0);
        environment.video_frame_rate = optional_u32(frame, "videoFrameRate")?.unwrap_or(25);
        environment.camera_path = frame.cameras.clone();
        Ok(environment)
    }

    fn create_compass(&self, frame: &ElementFrame) -> Result<Compass, Sh3dError> {
        Ok(Compass {
            id: object_id_attr(frame, "id")
                .unwrap_or_else(|| ObjectId::from("compass-homeCompass")),
            properties: frame.properties.clone(),
            x: required_f32(frame, "x")?,
            y: required_f32(frame, "y")?,
            diameter: required_f32(frame, "diameter")?,
            visible: !is_false(frame.attrs.get("visible")),
            north_direction: optional_f32(frame, "northDirection")?.unwrap_or(0.0),
            latitude: optional_f32(frame, "latitude")?.unwrap_or(0.0),
            longitude: optional_f32(frame, "longitude")?.unwrap_or(0.0),
            time_zone: frame.attrs.get("timeZone").cloned(),
        })
    }

    fn finish_camera(&mut self, frame: ElementFrame) -> Result<(), Sh3dError> {
        let target = frame.attrs.get("attribute").map(String::as_str);
        let kind = if frame.name == "observerCamera" {
            CameraKind::Observer
        } else {
            CameraKind::Top
        };
        let default_id = match target {
            Some("topCamera") => Camera::top().id,
            Some("observerCamera") => Camera::observer().id,
            _ => ObjectId::generated(if kind == CameraKind::Observer {
                "observerCamera"
            } else {
                "camera"
            }),
        };
        let camera = Camera {
            id: object_id_attr(&frame, "id").unwrap_or(default_id),
            properties: frame.properties.clone(),
            kind,
            x: required_f32(&frame, "x")?,
            y: required_f32(&frame, "y")?,
            z: required_f32(&frame, "z")?,
            yaw: required_f32(&frame, "yaw")?,
            pitch: required_f32(&frame, "pitch")?,
            field_of_view: required_f32(&frame, "fieldOfView")?,
            name: frame.attrs.get("name").cloned(),
            time: optional_i64(&frame, "time")?.unwrap_or(0),
            lens: self
                .enum_attribute(&frame, "lens", |value| match value {
                    "PINHOLE" => Some(CameraLens::Pinhole),
                    "NORMAL" => Some(CameraLens::Normal),
                    "FISHEYE" => Some(CameraLens::Fisheye),
                    "SPHERICAL" => Some(CameraLens::Spherical),
                    _ => None,
                })
                .unwrap_or_default(),
            renderer: frame.attrs.get("renderer").cloned(),
            fixed_size: is_true(frame.attrs.get("fixedSize")),
        };
        match target {
            Some("topCamera") => self.home_mut()?.top_camera = camera,
            Some("observerCamera") => self.home_mut()?.observer_camera = camera,
            Some("storedCamera") => self.home_mut()?.stored_cameras.push(camera),
            Some("cameraPath") => {
                if let Some(parent) = self.frames.last_mut() {
                    parent.cameras.push(camera);
                }
            }
            None => {}
            Some(value) => {
                self.report
                    .issues
                    .push(CompatibilityIssue::UnknownEnumValue {
                        path: frame.path,
                        attribute: "attribute".to_owned(),
                        value: value.to_owned(),
                    });
            }
        }
        Ok(())
    }

    fn create_level(&mut self, frame: &ElementFrame) -> Result<Level, Sh3dError> {
        Ok(Level {
            id: self.required_or_generated_id(frame, "level")?,
            properties: frame.properties.clone(),
            name: required(frame, "name")?.to_owned(),
            elevation: required_f32(frame, "elevation")?,
            floor_thickness: required_f32(frame, "floorThickness")?,
            height: required_f32(frame, "height")?,
            elevation_index: optional_i32(frame, "elevationIndex")?.unwrap_or(-1),
            background_image: frame.background_image.clone(),
            visible: !is_false(frame.attrs.get("visible")),
            viewable: !is_false(frame.attrs.get("viewable")),
        })
    }

    fn create_piece(
        &mut self,
        frame: &ElementFrame,
        is_group: bool,
    ) -> Result<HomePieceOfFurniture, Sh3dError> {
        let id = self.optional_or_generated_id(frame, &frame.name);
        let group_default = |name| optional_f32(frame, name).map(|value| value.unwrap_or(0.0));
        let scalar = |name| {
            if is_group {
                group_default(name)
            } else {
                required_f32(frame, name)
            }
        };
        let kind = match frame.name.as_str() {
            "doorOrWindow" => FurnitureKind::DoorOrWindow(DoorOrWindowData {
                wall_thickness: optional_f32(frame, "wallThickness")?.unwrap_or(1.0),
                wall_distance: optional_f32(frame, "wallDistance")?.unwrap_or(0.0),
                wall_width: optional_f32(frame, "wallWidth")?.unwrap_or(1.0),
                wall_left: optional_f32(frame, "wallLeft")?.unwrap_or(0.0),
                wall_height: optional_f32(frame, "wallHeight")?.unwrap_or(1.0),
                wall_top: optional_f32(frame, "wallTop")?.unwrap_or(0.0),
                wall_cut_out_on_both_sides: is_true(frame.attrs.get("wallCutOutOnBothSides")),
                width_depth_deformable: !is_false(frame.attrs.get("widthDepthDeformable")),
                cut_out_shape: frame.attrs.get("cutOutShape").cloned(),
                bound_to_wall: !is_false(frame.attrs.get("boundToWall")),
                sashes: frame.sashes.clone(),
            }),
            "light" => FurnitureKind::Light(LightData {
                power: optional_f32(frame, "power")?.unwrap_or(0.5),
                light_sources: frame.light_sources.clone(),
                light_source_material_names: frame.light_source_material_names.clone(),
            }),
            "shelfUnit" => FurnitureKind::ShelfUnit(ShelfUnitData {
                shelves: frame.shelves.clone(),
            }),
            "furnitureGroup" => FurnitureKind::Group,
            _ => FurnitureKind::Piece,
        };
        Ok(HomePieceOfFurniture {
            id,
            catalog_id: frame.attrs.get("catalogId").cloned(),
            name: required(frame, "name")?.to_owned(),
            description: frame.attrs.get("description").cloned(),
            information: frame.attrs.get("information").cloned(),
            license: frame.attrs.get("license").cloned(),
            creator: frame.attrs.get("creator").cloned(),
            x: scalar("x")?,
            y: scalar("y")?,
            elevation: optional_f32(frame, "elevation")?.unwrap_or(0.0),
            angle: optional_f32(frame, "angle")?.unwrap_or(0.0),
            pitch: optional_f32(frame, "pitch")?.unwrap_or(0.0),
            roll: optional_f32(frame, "roll")?.unwrap_or(0.0),
            width: scalar("width")?,
            depth: scalar("depth")?,
            height: scalar("height")?,
            movable: !is_false(frame.attrs.get("movable")),
            visible: !is_false(frame.attrs.get("visible")),
            model_mirrored: is_true(frame.attrs.get("modelMirrored")),
            name_visible: is_true(frame.attrs.get("nameVisible")),
            name_angle: optional_f32(frame, "nameAngle")?.unwrap_or(0.0),
            name_x_offset: optional_f32(frame, "nameXOffset")?.unwrap_or(0.0),
            name_y_offset: optional_f32(frame, "nameYOffset")?.unwrap_or(0.0),
            name_style: frame.text_styles.get("").cloned(),
            drop_on_top_elevation: optional_f32(frame, "dropOnTopElevation")?.unwrap_or(1.0),
            model: content_attr(frame, "model"),
            icon: content_attr(frame, "icon"),
            plan_icon: content_attr(frame, "planIcon"),
            model_rotation: optional_f32_array::<9>(frame, "modelRotation")?
                .unwrap_or([1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0]),
            model_centered_at_origin: optional_bool(frame, "modelCenteredAtOrigin")?,
            back_face_shown: is_true(frame.attrs.get("backFaceShown")),
            model_flags: optional_i32(frame, "modelFlags")?,
            model_size: optional_u64(frame, "modelSize")?,
            door_or_window: frame.name == "doorOrWindow"
                || is_true(frame.attrs.get("doorOrWindow")),
            resizable: !is_false(frame.attrs.get("resizable")),
            deformable: !is_false(frame.attrs.get("deformable")),
            texturable: !is_false(frame.attrs.get("texturable")),
            // HomeXMLExporter deliberately omits this attribute for doors and windows.
            // HomeDoorOrWindow inherits the catalog default of false; applying the DTD
            // default of true here changes the loaded model even though the XML is valid.
            horizontally_rotatable: frame.name != "doorOrWindow"
                && !is_false(frame.attrs.get("horizontallyRotatable")),
            width_in_plan: optional_f32(frame, "widthInPlan")?,
            depth_in_plan: optional_f32(frame, "depthInPlan")?,
            height_in_plan: optional_f32(frame, "heightInPlan")?,
            staircase_cut_out_shape: frame.attrs.get("staircaseCutOutShape").cloned(),
            color: optional_color(frame, "color")?,
            texture: frame.textures.get("").cloned(),
            materials: frame.materials.clone(),
            transformations: frame.transformations.clone(),
            shininess: optional_f32(frame, "shininess")?,
            price: frame.attrs.get("price").cloned(),
            value_added_tax_percentage: frame.attrs.get("valueAddedTaxPercentage").cloned(),
            currency: frame.attrs.get("currency").cloned(),
            kind,
            children: frame.furniture.clone(),
            level_id: object_id_attr(frame, "level"),
            properties: frame.properties.clone(),
        })
    }

    fn create_wall(&mut self, frame: &ElementFrame) -> Result<Wall, Sh3dError> {
        Ok(Wall {
            id: self.required_or_generated_id(frame, "wall")?,
            properties: frame.properties.clone(),
            x_start: required_f32(frame, "xStart")?,
            y_start: required_f32(frame, "yStart")?,
            x_end: required_f32(frame, "xEnd")?,
            y_end: required_f32(frame, "yEnd")?,
            thickness: required_f32(frame, "thickness")?,
            height: optional_f32(frame, "height")?,
            height_at_end: optional_f32(frame, "heightAtEnd")?,
            arc_extent: optional_f32(frame, "arcExtent")?,
            level_id: object_id_attr(frame, "level"),
            wall_at_start_id: object_id_attr(frame, "wallAtStart"),
            wall_at_end_id: object_id_attr(frame, "wallAtEnd"),
            left_side_color: optional_color(frame, "leftSideColor")?,
            left_side_texture: frame.textures.get("leftSideTexture").cloned(),
            left_side_shininess: optional_f32(frame, "leftSideShininess")?.unwrap_or(0.0),
            left_side_baseboard: frame.baseboards.get("leftSideBaseboard").cloned(),
            right_side_color: optional_color(frame, "rightSideColor")?,
            right_side_texture: frame.textures.get("rightSideTexture").cloned(),
            right_side_shininess: optional_f32(frame, "rightSideShininess")?.unwrap_or(0.0),
            right_side_baseboard: frame.baseboards.get("rightSideBaseboard").cloned(),
            symmetric: true,
            pattern: frame.attrs.get("pattern").cloned(),
            top_color: optional_color(frame, "topColor")?,
        })
    }

    fn create_room(&mut self, frame: &ElementFrame) -> Result<Room, Sh3dError> {
        if frame.points.is_empty() {
            return Err(Sh3dError::Xml(format!(
                "<room> at {} requires at least one <point>",
                frame.path
            )));
        }
        Ok(Room {
            id: self.optional_or_generated_id(frame, "room"),
            properties: frame.properties.clone(),
            points: frame.points.clone(),
            name: frame.attrs.get("name").cloned(),
            name_x_offset: optional_f32(frame, "nameXOffset")?.unwrap_or(0.0),
            name_y_offset: optional_f32(frame, "nameYOffset")?.unwrap_or(-40.0),
            name_style: frame.text_styles.get("nameStyle").cloned(),
            name_angle: optional_f32(frame, "nameAngle")?.unwrap_or(0.0),
            area_visible: is_true(frame.attrs.get("areaVisible")),
            area_x_offset: optional_f32(frame, "areaXOffset")?.unwrap_or(0.0),
            area_y_offset: optional_f32(frame, "areaYOffset")?.unwrap_or(0.0),
            area_style: frame.text_styles.get("areaStyle").cloned(),
            area_angle: optional_f32(frame, "areaAngle")?.unwrap_or(0.0),
            floor_visible: !is_false(frame.attrs.get("floorVisible")),
            floor_color: optional_color(frame, "floorColor")?,
            floor_texture: frame.textures.get("floorTexture").cloned(),
            floor_shininess: optional_f32(frame, "floorShininess")?.unwrap_or(0.0),
            ceiling_visible: !is_false(frame.attrs.get("ceilingVisible")),
            ceiling_color: optional_color(frame, "ceilingColor")?,
            ceiling_texture: frame.textures.get("ceilingTexture").cloned(),
            ceiling_shininess: optional_f32(frame, "ceilingShininess")?.unwrap_or(0.0),
            ceiling_flat: is_true(frame.attrs.get("ceilingFlat")),
            level_id: object_id_attr(frame, "level"),
        })
    }

    fn create_polyline(&mut self, frame: &ElementFrame) -> Result<Polyline, Sh3dError> {
        if frame.points.is_empty() {
            return Err(Sh3dError::Xml(format!(
                "<polyline> at {} requires at least one <point>",
                frame.path
            )));
        }
        let cap_style = self
            .enum_attribute(frame, "capStyle", |value| match value {
                "BUTT" => Some(PolylineCapStyle::Butt),
                "SQUARE" => Some(PolylineCapStyle::Square),
                "ROUND" => Some(PolylineCapStyle::Round),
                _ => None,
            })
            .unwrap_or_default();
        let join_style = self
            .enum_attribute(frame, "joinStyle", |value| match value {
                "BEVEL" => Some(PolylineJoinStyle::Bevel),
                "MITER" => Some(PolylineJoinStyle::Miter),
                "ROUND" => Some(PolylineJoinStyle::Round),
                "CURVED" => Some(PolylineJoinStyle::Curved),
                _ => None,
            })
            .unwrap_or_default();
        let dash_style = self
            .enum_attribute(frame, "dashStyle", |value| match value {
                "SOLID" => Some(PolylineDashStyle::Solid),
                "DOT" => Some(PolylineDashStyle::Dot),
                "DASH" => Some(PolylineDashStyle::Dash),
                "DASH_DOT" => Some(PolylineDashStyle::DashDot),
                "DASH_DOT_DOT" => Some(PolylineDashStyle::DashDotDot),
                "CUSTOMIZED" => Some(PolylineDashStyle::Customized),
                _ => None,
            })
            .unwrap_or_default();
        let start_arrow_style = self
            .enum_attribute(frame, "startArrowStyle", parse_arrow_style)
            .unwrap_or_default();
        let end_arrow_style = self
            .enum_attribute(frame, "endArrowStyle", parse_arrow_style)
            .unwrap_or_default();
        Ok(Polyline {
            id: self.optional_or_generated_id(frame, "polyline"),
            properties: frame.properties.clone(),
            points: frame.points.clone(),
            thickness: optional_f32(frame, "thickness")?.unwrap_or(1.0),
            cap_style,
            join_style,
            dash_style,
            dash_pattern: optional_f32_list(frame, "dashPattern")?,
            dash_offset: optional_f32(frame, "dashOffset")?.unwrap_or(0.0),
            start_arrow_style,
            end_arrow_style,
            closed_path: is_true(frame.attrs.get("closedPath")),
            color: optional_color(frame, "color")?.unwrap_or(0xFF00_0000),
            elevation: optional_f32(frame, "elevation")?,
            level_id: object_id_attr(frame, "level"),
        })
    }

    fn create_dimension_line(&mut self, frame: &ElementFrame) -> Result<DimensionLine, Sh3dError> {
        Ok(DimensionLine {
            id: self.optional_or_generated_id(frame, "dimensionLine"),
            properties: frame.properties.clone(),
            x_start: required_f32(frame, "xStart")?,
            y_start: required_f32(frame, "yStart")?,
            elevation_start: optional_f32(frame, "elevationStart")?.unwrap_or(0.0),
            x_end: required_f32(frame, "xEnd")?,
            y_end: required_f32(frame, "yEnd")?,
            elevation_end: optional_f32(frame, "elevationEnd")?.unwrap_or(0.0),
            offset: required_f32(frame, "offset")?,
            end_mark_size: optional_f32(frame, "endMarkSize")?.unwrap_or(10.0),
            pitch: optional_f32(frame, "pitch")?.unwrap_or(0.0),
            length_style: frame.text_styles.get("lengthStyle").cloned(),
            color: optional_color(frame, "color")?,
            visible_in_3d: is_true(frame.attrs.get("visibleIn3D")),
            level_id: object_id_attr(frame, "level"),
        })
    }

    fn create_label(&mut self, frame: &ElementFrame) -> Result<Label, Sh3dError> {
        Ok(Label {
            id: self.optional_or_generated_id(frame, "label"),
            properties: frame.properties.clone(),
            text: frame.label_text.clone().unwrap_or_default(),
            x: required_f32(frame, "x")?,
            y: required_f32(frame, "y")?,
            style: frame.text_styles.get("").cloned(),
            color: optional_color(frame, "color")?,
            outline_color: optional_color(frame, "outlineColor")?,
            angle: optional_f32(frame, "angle")?.unwrap_or(0.0),
            pitch: optional_f32(frame, "pitch")?,
            elevation: optional_f32(frame, "elevation")?.unwrap_or(0.0),
            level_id: object_id_attr(frame, "level"),
        })
    }

    fn required_or_generated_id(
        &mut self,
        frame: &ElementFrame,
        prefix: &str,
    ) -> Result<ObjectId, Sh3dError> {
        if let Some(id) = frame.attrs.get("id") {
            Ok(ObjectId::from(id.as_str()))
        } else {
            // Older malformed XML was accepted by some Java paths. Retain the
            // object, but make the identity repair visible to callers.
            Ok(self.generated_id(frame, prefix))
        }
    }

    fn optional_or_generated_id(&mut self, frame: &ElementFrame, prefix: &str) -> ObjectId {
        frame
            .attrs
            .get("id")
            .map(|id| ObjectId::from(id.as_str()))
            .unwrap_or_else(|| self.generated_id(frame, prefix))
    }

    fn generated_id(&mut self, frame: &ElementFrame, prefix: &str) -> ObjectId {
        let id = ObjectId::generated(prefix);
        self.report.issues.push(CompatibilityIssue::GeneratedId {
            path: frame.path.clone(),
            element: frame.name.clone(),
            id: id.clone(),
        });
        id
    }

    fn resolve_levels(&mut self, home: &mut Home) {
        let levels = home
            .levels
            .iter()
            .map(|level| level.id.clone())
            .collect::<BTreeSet<_>>();
        if let Some(selected) = home.selected_level_id.clone()
            && !levels.contains(&selected)
        {
            self.report
                .issues
                .push(CompatibilityIssue::UnresolvedSelectedLevel { level_id: selected });
            home.selected_level_id = None;
        }

        if let Some(print) = &mut home.print
            && let Some(printed_level_ids) = &mut print.printed_level_ids
        {
            printed_level_ids.retain(|level_id| levels.contains(level_id));
            if printed_level_ids.is_empty() {
                print.printed_level_ids = None;
            }
        }

        macro_rules! resolve {
            ($items:expr) => {
                for item in $items {
                    if let Some(level_id) = item.level_id.clone()
                        && !levels.contains(&level_id)
                    {
                        self.report
                            .issues
                            .push(CompatibilityIssue::UnresolvedLevelReference {
                                path: format!("/home/{}", item.id),
                                element_id: item.id.clone(),
                                level_id,
                            });
                        item.level_id = None;
                    }
                }
            };
        }
        resolve!(&mut home.furniture);
        resolve!(&mut home.walls);
        resolve!(&mut home.rooms);
        resolve!(&mut home.polylines);
        resolve!(&mut home.dimension_lines);
        resolve!(&mut home.labels);

        let wall_ids = home
            .walls
            .iter()
            .map(|wall| wall.id.clone())
            .collect::<BTreeSet<_>>();
        for wall in &mut home.walls {
            for (attribute, reference) in [
                ("wallAtStart", &mut wall.wall_at_start_id),
                ("wallAtEnd", &mut wall.wall_at_end_id),
            ] {
                if let Some(referenced_wall_id) = reference.clone()
                    && !wall_ids.contains(&referenced_wall_id)
                {
                    self.report
                        .issues
                        .push(CompatibilityIssue::UnresolvedWallReference {
                            wall_id: wall.id.clone(),
                            attribute: attribute.to_owned(),
                            referenced_wall_id,
                        });
                    *reference = None;
                }
            }
        }
    }

    fn report_unsupported(&mut self, frame: &ElementFrame) {
        let supported = supported_attributes(&frame.name);
        if supported.is_none() {
            self.report
                .issues
                .push(CompatibilityIssue::UnsupportedElement {
                    path: frame.path.clone(),
                    element: frame.name.clone(),
                });
        }
        let supported = supported.unwrap_or(&[]);
        for (attribute, value) in &frame.attrs {
            if !supported.contains(&attribute.as_str()) {
                self.report
                    .issues
                    .push(CompatibilityIssue::UnsupportedAttribute {
                        path: frame.path.clone(),
                        element: frame.name.clone(),
                        attribute: attribute.clone(),
                        value: value.clone(),
                    });
            }
        }
    }

    fn home_mut(&mut self) -> Result<&mut Home, Sh3dError> {
        self.home
            .as_mut()
            .ok_or_else(|| Sh3dError::Xml("home child encountered before <home>".to_owned()))
    }
}

fn supported_attributes(element: &str) -> Option<&'static [&'static str]> {
    Some(match element {
        "home" => &[
            "version",
            "name",
            "camera",
            "selectedLevel",
            "wallHeight",
            "basePlanLocked",
            "furnitureSortedProperty",
            "furnitureDescendingSorted",
        ],
        "property" => &["name", "value", "type"],
        "furnitureVisibleProperty" => &["name"],
        "environment" => &[
            "observerCameraElevationAdjusted",
            "groundColor",
            "backgroundImageVisibleOnGround3D",
            "skyColor",
            "lightColor",
            "ceillingLightColor",
            "wallsAlpha",
            "drawingMode",
            "subpartSizeUnderLight",
            "allLevelsVisible",
            "photoWidth",
            "photoHeight",
            "photoAspectRatio",
            "photoQuality",
            "videoWidth",
            "videoAspectRatio",
            "videoQuality",
            "videoSpeed",
            "videoFrameRate",
        ],
        "camera" | "observerCamera" => &[
            "id",
            "attribute",
            "name",
            "lens",
            "x",
            "y",
            "z",
            "yaw",
            "pitch",
            "time",
            "fieldOfView",
            "renderer",
            "fixedSize",
        ],
        "level" => &[
            "id",
            "name",
            "elevation",
            "floorThickness",
            "height",
            "elevationIndex",
            "visible",
            "viewable",
        ],
        "pieceOfFurniture" | "doorOrWindow" | "light" | "shelfUnit" | "furnitureGroup" => &[
            "id",
            "level",
            "catalogId",
            "name",
            "description",
            "information",
            "license",
            "creator",
            "x",
            "y",
            "elevation",
            "angle",
            "pitch",
            "roll",
            "width",
            "depth",
            "height",
            "dropOnTopElevation",
            "movable",
            "visible",
            "modelMirrored",
            "nameVisible",
            "nameAngle",
            "nameXOffset",
            "nameYOffset",
            "price",
            "model",
            "icon",
            "planIcon",
            "modelRotation",
            "modelCenteredAtOrigin",
            "backFaceShown",
            "modelFlags",
            "modelSize",
            "doorOrWindow",
            "resizable",
            "deformable",
            "texturable",
            "horizontallyRotatable",
            "widthInPlan",
            "depthInPlan",
            "heightInPlan",
            "staircaseCutOutShape",
            "color",
            "shininess",
            "valueAddedTaxPercentage",
            "currency",
            "wallThickness",
            "wallDistance",
            "wallWidth",
            "wallLeft",
            "wallHeight",
            "wallTop",
            "wallCutOutOnBothSides",
            "widthDepthDeformable",
            "cutOutShape",
            "boundToWall",
            "power",
        ],
        "sash" => &["xAxis", "yAxis", "width", "startAngle", "endAngle"],
        "lightSource" => &["x", "y", "z", "color", "diameter"],
        "lightSourceMaterial" => &["name"],
        "shelf" => &[
            "elevation",
            "xLower",
            "yLower",
            "zLower",
            "xUpper",
            "yUpper",
            "zUpper",
        ],
        "material" => &["name", "key", "color", "shininess"],
        "transformation" => &["name", "matrix"],
        "wall" => &[
            "id",
            "level",
            "xStart",
            "yStart",
            "xEnd",
            "yEnd",
            "height",
            "heightAtEnd",
            "thickness",
            "arcExtent",
            "wallAtStart",
            "wallAtEnd",
            "pattern",
            "topColor",
            "leftSideColor",
            "leftSideShininess",
            "rightSideColor",
            "rightSideShininess",
        ],
        "room" => &[
            "id",
            "level",
            "name",
            "nameAngle",
            "nameXOffset",
            "nameYOffset",
            "areaVisible",
            "areaAngle",
            "areaXOffset",
            "areaYOffset",
            "floorVisible",
            "floorColor",
            "floorShininess",
            "ceilingVisible",
            "ceilingColor",
            "ceilingShininess",
            "ceilingFlat",
        ],
        "point" => &["x", "y"],
        "polyline" => &[
            "id",
            "level",
            "thickness",
            "capStyle",
            "joinStyle",
            "dashStyle",
            "dashPattern",
            "dashOffset",
            "startArrowStyle",
            "endArrowStyle",
            "elevation",
            "color",
            "closedPath",
        ],
        "dimensionLine" => &[
            "id",
            "level",
            "xStart",
            "yStart",
            "elevationStart",
            "xEnd",
            "yEnd",
            "elevationEnd",
            "offset",
            "endMarkSize",
            "pitch",
            "angle",
            "color",
            "visibleIn3D",
        ],
        "label" => &[
            "id",
            "level",
            "x",
            "y",
            "angle",
            "elevation",
            "pitch",
            "color",
            "outlineColor",
        ],
        "textStyle" => &[
            "attribute",
            "fontName",
            "fontSize",
            "bold",
            "italic",
            "alignment",
        ],
        "texture" => &[
            "attribute",
            "catalogId",
            "name",
            "width",
            "height",
            "xOffset",
            "yOffset",
            "angle",
            "scale",
            "creator",
            "fittingArea",
            "leftToRightOriented",
            "image",
        ],
        "baseboard" => &["attribute", "thickness", "height", "color"],
        "backgroundImage" => &[
            "image",
            "scaleDistance",
            "scaleDistanceXStart",
            "scaleDistanceYStart",
            "scaleDistanceXEnd",
            "scaleDistanceYEnd",
            "xOrigin",
            "yOrigin",
            "visible",
        ],
        "print" => &[
            "headerFormat",
            "footerFormat",
            "furniturePrinted",
            "planPrinted",
            "view3DPrinted",
            "planScale",
            "paperWidth",
            "paperHeight",
            "paperTopMargin",
            "paperLeftMargin",
            "paperBottomMargin",
            "paperRightMargin",
            "paperOrientation",
        ],
        "printedLevel" => &["level"],
        "site" => &["id", "x", "y", "width", "depth", "angle", "visible"],
        "terrain" | "drawingSet" => &["id", "schemaVersion", "encoding"],
        "compass" => &[
            "id",
            "x",
            "y",
            "diameter",
            "northDirection",
            "longitude",
            "latitude",
            "timeZone",
            "visible",
        ],
        "text" => &[],
        _ => return None,
    })
}

fn embedded_json<T: serde::de::DeserializeOwned>(frame: &ElementFrame) -> Result<(T, u32), String> {
    match frame.attrs.get("encoding").map(String::as_str) {
        Some("json") => {}
        Some(encoding) => return Err(format!("unsupported encoding {encoding:?}")),
        None => return Err("missing encoding attribute".to_owned()),
    }
    let schema_version = frame
        .attrs
        .get("schemaVersion")
        .ok_or_else(|| "missing schemaVersion attribute".to_owned())?
        .parse::<u32>()
        .map_err(|_| "schemaVersion isn't an unsigned integer".to_owned())?;
    let value = serde_json::from_str(&frame.text)
        .map_err(|error| format!("invalid JSON payload: {error}"))?;
    Ok((value, schema_version))
}

pub(crate) fn migrate_embedded_properties(home: &mut Home, report: &mut CompatibilityReport) {
    if home.terrain.is_some() {
        home.properties.remove(TERRAIN_JAVA_PROPERTY);
    } else if let Some(payload) = home.properties.remove(TERRAIN_JAVA_PROPERTY) {
        if let Some(envelope) = decode_unreadable_element(&payload) {
            if let Some(version) = envelope
                .attributes
                .iter()
                .find_map(|(name, value)| (name == "schemaVersion").then_some(value))
                .and_then(|version| version.parse::<u32>().ok())
                .filter(|version| *version > sh3d_core::terrain::TERRAIN_SCHEMA_VERSION)
            {
                report.issues.push(CompatibilityIssue::NewerEmbeddedSchema {
                    path: format!("/home/property[@name='{TERRAIN_JAVA_PROPERTY}']"),
                    element: "terrain".to_owned(),
                    version,
                    supported: sh3d_core::terrain::TERRAIN_SCHEMA_VERSION,
                });
            }
            report
                .issues
                .push(CompatibilityIssue::UnreadableEmbeddedData {
                    path: format!("/home/property[@name='{TERRAIN_JAVA_PROPERTY}']"),
                    element: "terrain".to_owned(),
                    detail: "preserved unreadable element from Java carrier".to_owned(),
                });
            home.properties
                .insert(TERRAIN_UNREADABLE_PROPERTY.to_owned(), payload);
        } else {
            match serde_json::from_str::<sh3d_core::Terrain>(&payload) {
                Ok(terrain) => {
                    if terrain.schema_version > sh3d_core::terrain::TERRAIN_SCHEMA_VERSION {
                        report.issues.push(CompatibilityIssue::NewerEmbeddedSchema {
                            path: format!("/home/property[@name='{TERRAIN_JAVA_PROPERTY}']"),
                            element: "terrain".to_owned(),
                            version: terrain.schema_version,
                            supported: sh3d_core::terrain::TERRAIN_SCHEMA_VERSION,
                        });
                    }
                    home.terrain = Some(terrain);
                    home.properties.remove(TERRAIN_UNREADABLE_PROPERTY);
                }
                Err(error) => {
                    report
                        .issues
                        .push(CompatibilityIssue::UnreadableEmbeddedData {
                            path: format!("/home/property[@name='{TERRAIN_JAVA_PROPERTY}']"),
                            element: "terrain".to_owned(),
                            detail: format!("invalid JSON payload: {error}"),
                        });
                    home.properties
                        .insert(TERRAIN_UNREADABLE_PROPERTY.to_owned(), payload);
                }
            }
        }
    }

    if home.drawing_set.is_some() {
        home.properties.remove(DRAWING_SET_JAVA_PROPERTY);
    } else if let Some(payload) = home.properties.remove(DRAWING_SET_JAVA_PROPERTY) {
        if let Some(envelope) = decode_unreadable_element(&payload) {
            if let Some(version) = envelope
                .attributes
                .iter()
                .find_map(|(name, value)| (name == "schemaVersion").then_some(value))
                .and_then(|version| version.parse::<u32>().ok())
                .filter(|version| *version > sh3d_core::drawing::DRAWING_SET_SCHEMA_VERSION)
            {
                report.issues.push(CompatibilityIssue::NewerEmbeddedSchema {
                    path: format!("/home/property[@name='{DRAWING_SET_JAVA_PROPERTY}']"),
                    element: "drawingSet".to_owned(),
                    version,
                    supported: sh3d_core::drawing::DRAWING_SET_SCHEMA_VERSION,
                });
            }
            report
                .issues
                .push(CompatibilityIssue::UnreadableEmbeddedData {
                    path: format!("/home/property[@name='{DRAWING_SET_JAVA_PROPERTY}']"),
                    element: "drawingSet".to_owned(),
                    detail: "preserved unreadable element from Java carrier".to_owned(),
                });
            home.properties
                .insert(DRAWING_SET_UNREADABLE_PROPERTY.to_owned(), payload);
        } else {
            match serde_json::from_str::<sh3d_core::DrawingSet>(&payload) {
                Ok(drawing_set) => {
                    if drawing_set.schema_version > sh3d_core::drawing::DRAWING_SET_SCHEMA_VERSION {
                        report.issues.push(CompatibilityIssue::NewerEmbeddedSchema {
                            path: format!("/home/property[@name='{DRAWING_SET_JAVA_PROPERTY}']"),
                            element: "drawingSet".to_owned(),
                            version: drawing_set.schema_version,
                            supported: sh3d_core::drawing::DRAWING_SET_SCHEMA_VERSION,
                        });
                    }
                    home.drawing_set = Some(drawing_set);
                    home.properties.remove(DRAWING_SET_UNREADABLE_PROPERTY);
                }
                Err(error) => {
                    report
                        .issues
                        .push(CompatibilityIssue::UnreadableEmbeddedData {
                            path: format!("/home/property[@name='{DRAWING_SET_JAVA_PROPERTY}']"),
                            element: "drawingSet".to_owned(),
                            detail: format!("invalid JSON payload: {error}"),
                        });
                    home.properties
                        .insert(DRAWING_SET_UNREADABLE_PROPERTY.to_owned(), payload);
                }
            }
        }
    }
}

fn required<'a>(frame: &'a ElementFrame, attribute: &str) -> Result<&'a str, Sh3dError> {
    frame
        .attrs
        .get(attribute)
        .map(String::as_str)
        .ok_or_else(|| Sh3dError::MissingAttribute {
            element: frame.name.clone(),
            attribute: attribute.to_owned(),
        })
}

fn required_f32(frame: &ElementFrame, attribute: &str) -> Result<f32, Sh3dError> {
    let value = required(frame, attribute)?;
    value
        .parse::<f32>()
        .map_err(|_| invalid(frame, attribute, value))
}

fn create_print(frame: &ElementFrame) -> Result<HomePrint, Sh3dError> {
    let paper_orientation = match required(frame, "paperOrientation")? {
        "PORTRAIT" => PaperOrientation::Portrait,
        "LANDSCAPE" => PaperOrientation::Landscape,
        "REVERSE_LANDSCAPE" => PaperOrientation::ReverseLandscape,
        _ => PaperOrientation::Portrait,
    };
    Ok(HomePrint {
        paper_orientation,
        paper_width: required_f32(frame, "paperWidth")?,
        paper_height: required_f32(frame, "paperHeight")?,
        paper_top_margin: required_f32(frame, "paperTopMargin")?,
        paper_left_margin: required_f32(frame, "paperLeftMargin")?,
        paper_bottom_margin: required_f32(frame, "paperBottomMargin")?,
        paper_right_margin: required_f32(frame, "paperRightMargin")?,
        furniture_printed: optional_bool(frame, "furniturePrinted")?.unwrap_or(true),
        plan_printed: optional_bool(frame, "planPrinted")?.unwrap_or(true),
        printed_level_ids: (!frame.printed_level_ids.is_empty())
            .then(|| frame.printed_level_ids.clone()),
        view_3d_printed: optional_bool(frame, "view3DPrinted")?.unwrap_or(true),
        plan_scale: optional_f32(frame, "planScale")?,
        header_format: frame.attrs.get("headerFormat").cloned(),
        footer_format: frame.attrs.get("footerFormat").cloned(),
    })
}

fn optional_f32(frame: &ElementFrame, attribute: &str) -> Result<Option<f32>, Sh3dError> {
    frame
        .attrs
        .get(attribute)
        .map(|value| {
            value
                .parse::<f32>()
                .map_err(|_| invalid(frame, attribute, value))
        })
        .transpose()
}

fn optional_i32(frame: &ElementFrame, attribute: &str) -> Result<Option<i32>, Sh3dError> {
    frame
        .attrs
        .get(attribute)
        .map(|value| {
            value
                .parse::<i32>()
                .map_err(|_| invalid(frame, attribute, value))
        })
        .transpose()
}

fn optional_i64(frame: &ElementFrame, attribute: &str) -> Result<Option<i64>, Sh3dError> {
    frame
        .attrs
        .get(attribute)
        .map(|value| {
            value
                .parse::<i64>()
                .map_err(|_| invalid(frame, attribute, value))
        })
        .transpose()
}

fn optional_u64(frame: &ElementFrame, attribute: &str) -> Result<Option<u64>, Sh3dError> {
    frame
        .attrs
        .get(attribute)
        .map(|value| {
            value
                .parse::<u64>()
                .map_err(|_| invalid(frame, attribute, value))
        })
        .transpose()
}

fn optional_u32(frame: &ElementFrame, attribute: &str) -> Result<Option<u32>, Sh3dError> {
    frame
        .attrs
        .get(attribute)
        .map(|value| {
            value
                .parse::<u32>()
                .map_err(|_| invalid(frame, attribute, value))
        })
        .transpose()
}

fn optional_f32_list(frame: &ElementFrame, attribute: &str) -> Result<Option<Vec<f32>>, Sh3dError> {
    frame
        .attrs
        .get(attribute)
        .map(|value| {
            value
                .split_whitespace()
                .map(|item| {
                    item.parse::<f32>()
                        .map_err(|_| invalid(frame, attribute, value))
                })
                .collect()
        })
        .transpose()
}

fn required_f32_list(
    frame: &ElementFrame,
    attribute: &str,
    expected_len: usize,
) -> Result<Vec<f32>, Sh3dError> {
    let value = required(frame, attribute)?;
    let values = value
        .split_whitespace()
        .map(|item| {
            item.parse::<f32>()
                .map_err(|_| invalid(frame, attribute, value))
        })
        .collect::<Result<Vec<_>, _>>()?;
    if values.len() != expected_len {
        return Err(invalid(frame, attribute, value));
    }
    Ok(values)
}

fn optional_f32_array<const N: usize>(
    frame: &ElementFrame,
    attribute: &str,
) -> Result<Option<[f32; N]>, Sh3dError> {
    let Some(value) = frame.attrs.get(attribute) else {
        return Ok(None);
    };
    let values = required_f32_list(frame, attribute, N)?;
    values
        .try_into()
        .map(Some)
        .map_err(|_| invalid(frame, attribute, value))
}

fn optional_bool(frame: &ElementFrame, attribute: &str) -> Result<Option<bool>, Sh3dError> {
    match frame.attrs.get(attribute).map(String::as_str) {
        Some("true") => Ok(Some(true)),
        Some("false") => Ok(Some(false)),
        Some(value) => Err(invalid(frame, attribute, value)),
        None => Ok(None),
    }
}

fn optional_color(frame: &ElementFrame, attribute: &str) -> Result<Option<u32>, Sh3dError> {
    frame
        .attrs
        .get(attribute)
        .map(|value| {
            let digits = value
                .strip_prefix("0x")
                .or_else(|| value.strip_prefix("0X"))
                .unwrap_or(value);
            u32::from_str_radix(digits, 16).map_err(|_| invalid(frame, attribute, value))
        })
        .transpose()
}

fn object_id_attr(frame: &ElementFrame, attribute: &str) -> Option<ObjectId> {
    frame
        .attrs
        .get(attribute)
        .map(|value| ObjectId::from(value.as_str()))
}

fn content_attr(frame: &ElementFrame, attribute: &str) -> Option<ContentProperty> {
    frame
        .attrs
        .get(attribute)
        .map(|value| ContentProperty(value.clone()))
}

fn invalid(frame: &ElementFrame, attribute: &str, value: &str) -> Sh3dError {
    Sh3dError::InvalidAttribute {
        element: frame.name.clone(),
        attribute: attribute.to_owned(),
        value: value.to_owned(),
    }
}

fn is_true(value: Option<&String>) -> bool {
    value.is_some_and(|value| value == "true")
}

fn is_false(value: Option<&String>) -> bool {
    value.is_some_and(|value| value == "false")
}

fn parse_arrow_style(value: &str) -> Option<PolylineArrowStyle> {
    match value {
        "NONE" => Some(PolylineArrowStyle::None),
        "DELTA" => Some(PolylineArrowStyle::Delta),
        "OPEN" => Some(PolylineArrowStyle::Open),
        "DISC" => Some(PolylineArrowStyle::Disc),
        _ => None,
    }
}

fn parse_aspect_ratio(value: &str) -> Option<AspectRatio> {
    match value {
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::File;
    use std::io::Cursor;
    use std::path::PathBuf;

    fn repository_root() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../..")
    }

    #[test]
    fn standalone_xml_preserves_ids_order_properties_and_levels() {
        let xml = br#"<?xml version='1.0'?>
          <home version='7400' name='Parity' camera='observerCamera' selectedLevel='l1' wallHeight='270'>
            <property name='author' value='Rust'/>
            <environment groundColor='112233' skyColor='445566' lightColor='778899' wallsAlpha='.25' allLevelsVisible='true' drawingMode='FILL_AND_OUTLINE' photoWidth='800' videoFrameRate='30'>
              <camera attribute='cameraPath' name='Path 1' x='3' y='4' z='5' yaw='6' pitch='7' fieldOfView='8' lens='NORMAL' time='123'/>
              <texture attribute='groundTexture' name='Ground' width='100' height='100' image='0'/>
            </environment>
            <observerCamera attribute='observerCamera' x='1' y='2' z='3' yaw='4' pitch='5' fieldOfView='6' fixedSize='true'/>
            <camera attribute='topCamera' x='7' y='8' z='9' yaw='10' pitch='11' fieldOfView='12'/>
            <camera attribute='storedCamera' id='stored' name='Stored' x='1' y='1' z='1' yaw='0' pitch='0' fieldOfView='1'/>
            <level id='l1' name='Ground' elevation='0' floorThickness='12' height='270' elevationIndex='0'>
              <backgroundImage image='1' scaleDistance='10' scaleDistanceXStart='0' scaleDistanceYStart='0' scaleDistanceXEnd='10' scaleDistanceYEnd='0'/>
            </level>
            <pieceOfFurniture id='p1' level='l1' name='Chair' x='10' y='20' width='40' depth='50' height='90' color='FF00AA'>
              <property name='asset' value='3/model.obj' type='CONTENT'/>
            </pieceOfFurniture>
            <wall id='w1' level='l1' wallAtEnd='w2' xStart='0' yStart='0' xEnd='100' yEnd='0' thickness='10' leftSideColor='FF0000' rightSideShininess='.5'>
              <texture attribute='leftSideTexture' name='Wall' width='20' height='20' image='2'/>
              <baseboard attribute='rightSideBaseboard' thickness='1' height='8' color='00FF00'/>
            </wall>
            <wall id='w2' level='l1' wallAtStart='w1' xStart='100' yStart='0' xEnd='100' yEnd='100' thickness='10'/>
            <room id='r1' level='l1' name='Room' nameXOffset='2' areaVisible='true' floorColor='ABCDEF' ceilingFlat='true'>
              <textStyle attribute='nameStyle' fontName='Dialog' fontSize='12' bold='true'/>
              <texture attribute='floorTexture' name='Floor' width='30' height='40' image='3'/>
              <point x='0' y='0'/><point x='1' y='0'/><point x='1' y='1'/>
            </room>
            <polyline id='pl1' level='l1' thickness='2' capStyle='ROUND' joinStyle='CURVED' dashStyle='CUSTOMIZED' dashPattern='1 2 3' dashOffset='.25' startArrowStyle='DISC' elevation='4' color='010203' closedPath='true'><point x='2' y='3'/><point x='4' y='5'/></polyline>
            <dimensionLine id='d1' level='l1' xStart='0' yStart='0' elevationStart='1' xEnd='5' yEnd='5' elevationEnd='2' offset='7' endMarkSize='11' pitch='.4' color='112233' visibleIn3D='true'><textStyle attribute='lengthStyle' fontSize='10'/></dimensionLine>
            <label id='t1' level='l1' x='8' y='9' angle='1' elevation='2' pitch='.2' color='102030' outlineColor='405060'><textStyle fontSize='14' italic='true'/><text>A &amp; B</text></label>
          </home>"#;
        let result = read_home_xml(Cursor::new(xml)).unwrap();
        let home = result.home;
        assert_eq!(home.version, 7400);
        assert_eq!(home.name.as_deref(), Some("Parity"));
        assert_eq!(home.wall_height, 270.0);
        assert_eq!(home.active_camera, CameraKind::Observer);
        assert_eq!(home.selected_level_id, Some(ObjectId::from("l1")));
        assert_eq!(
            home.properties.get("author").map(String::as_str),
            Some("Rust")
        );
        assert_eq!(home.levels[0].id, "l1");
        assert_eq!(home.furniture[0].id, "p1");
        assert_eq!(home.furniture[0].level_id, Some(ObjectId::from("l1")));
        assert!(matches!(
            home.furniture[0].properties.get("asset"),
            Some(PropertyValue::Content(ContentProperty(value))) if value == "3/model.obj"
        ));
        assert_eq!(home.walls[0].id, "w1");
        assert_eq!(home.walls[0].wall_at_end_id, Some(ObjectId::from("w2")));
        assert_eq!(home.walls[1].wall_at_start_id, Some(ObjectId::from("w1")));
        assert!(home.walls[0].left_side_texture.is_some());
        assert_eq!(home.rooms[0].points.len(), 3);
        assert!(home.rooms[0].name_style.as_ref().unwrap().bold);
        assert_eq!(home.rooms[0].floor_color, Some(0xABCDEF));
        assert_eq!(
            home.polylines[0].points,
            [Vec2::new(2.0, 3.0), Vec2::new(4.0, 5.0)]
        );
        assert_eq!(home.dimension_lines[0].offset, 7.0);
        assert!(home.dimension_lines[0].visible_in_3d);
        assert_eq!(home.labels[0].text, "A & B");
        assert_eq!(home.labels[0].pitch, Some(0.2));
        assert_eq!(home.environment.ground_color, 0x112233);
        assert_eq!(home.environment.photo_width, 800);
        assert_eq!(home.environment.video_frame_rate, 30);
        assert_eq!(home.environment.camera_path.len(), 1);
        assert!(home.environment.ground_texture.is_some());
        assert_eq!(home.top_camera.x, 7.0);
        assert_eq!(home.observer_camera.x, 1.0);
        assert!(home.observer_camera.fixed_size);
        assert_eq!(home.stored_cameras.len(), 1);
        assert!(home.levels[0].background_image.is_some());
        assert!(result.compatibility.is_lossless_for_current_model());
    }

    #[test]
    fn invalid_root_and_version_are_rejected() {
        assert!(matches!(
            read_home_xml(Cursor::new(b"<catalog/>")),
            Err(Sh3dError::InvalidRoot(root)) if root == "catalog"
        ));
        assert!(matches!(
            read_home_xml(Cursor::new(b"<home version='seven'/>>")),
            Err(Sh3dError::InvalidAttribute { attribute, .. }) if attribute == "version"
        ));
    }

    #[test]
    fn unresolved_levels_are_cleared_and_reported() {
        let xml = b"<home version='7400'><pieceOfFurniture id='p' level='missing' name='P' x='0' y='0' width='1' depth='1' height='1'/></home>";
        let result = read_home_xml(Cursor::new(xml)).unwrap();
        assert_eq!(result.home.furniture[0].level_id, None);
        assert!(result.compatibility.issues.iter().any(|issue| matches!(
            issue,
            CompatibilityIssue::UnresolvedLevelReference { level_id, .. } if *level_id == "missing"
        )));
    }

    #[test]
    fn nested_groups_are_preserved_and_unresolved_wall_links_are_reported() {
        let xml = br#"<home version='7400'>
          <furnitureGroup id='g' name='Group' x='1' y='2' width='3' depth='4' height='5'>
            <pieceOfFurniture id='child' name='Child' x='0' y='0' width='1' depth='1' height='1'/>
          </furnitureGroup>
          <wall id='w' wallAtStart='other' xStart='0' yStart='0' xEnd='1' yEnd='1' thickness='1'/>
        </home>"#;
        let result = read_home_xml(Cursor::new(xml)).unwrap();
        assert_eq!(result.home.furniture.len(), 1);
        assert_eq!(result.home.furniture[0].id, "g");
        assert_eq!(result.home.furniture[0].children.len(), 1);
        assert_eq!(result.home.furniture[0].children[0].id, "child");
        assert!(result.compatibility.issues.iter().any(|issue| matches!(
            issue,
            CompatibilityIssue::UnresolvedWallReference { attribute, referenced_wall_id, .. }
              if attribute == "wallAtStart" && referenced_wall_id.as_str() == "other"
        )));
        assert_eq!(result.home.walls[0].wall_at_start_id, None);
    }

    #[test]
    fn reads_official_home_test_xml() {
        let path = repository_root().join(
            "sweethome3d-code-r9047-trunk/SweetHome3D/test/com/eteks/sweethome3d/junit/resources/homeTest.xml",
        );
        let result = read_home(File::open(path).unwrap()).unwrap();
        assert_eq!(result.source, HomeSource::StandaloneXml);
        assert_eq!(result.home.version, 6000);
        assert_eq!(result.home.furniture.len(), 2);
        assert_eq!(result.home.walls.len(), 4);
        assert_eq!(result.home.rooms.len(), 1);
        assert_eq!(result.home.dimension_lines.len(), 1);
        assert_eq!(result.home.labels.len(), 1);
    }

    #[test]
    fn reads_home1_java_oracle_xml_snapshot() {
        let archive_path = repository_root().join(
            "sweethome3d-code-r9047-trunk/SweetHome3D/test/com/eteks/sweethome3d/junit/resources/home1.sh3d",
        );
        let binary = read_home(File::open(archive_path).unwrap()).unwrap();
        assert_eq!(binary.source, HomeSource::Sh3dArchiveBinary);
        assert_eq!(binary.home.version, 7200);
        assert_eq!(binary.home.furniture.len(), 7);
        assert_eq!(binary.home.walls.len(), 7);
        assert_eq!(binary.home.rooms.len(), 2);
        assert_eq!(binary.home.polylines.len(), 1);
        assert_eq!(binary.home.dimension_lines.len(), 3);
        assert_eq!(binary.home.labels.len(), 1);
        assert!(binary.compatibility.is_lossless_for_current_model());

        // home1.sh3d predates dual Home/Home.xml archives. This snapshot was
        // exported from that exact file with tests/java/ExportHomeXml.java and
        // retains its original version instead of upgrading it on export.
        let snapshot = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/home1.xml");
        let result = read_home(File::open(snapshot).unwrap()).unwrap();
        assert_eq!(result.home.version, 7200);
        assert_eq!(result.home.furniture.len(), 7);
        assert_eq!(result.home.walls.len(), 7);
        assert_eq!(result.home.rooms.len(), 2);
    }

    #[test]
    fn reads_real_home_with_xml_priority_when_available() {
        let path = PathBuf::from(r"C:\Users\naved\OneDrive\Documents\our-new-home-v2.sh3d");
        if !path.exists() {
            return;
        }
        let result = read_home(File::open(&path).unwrap()).unwrap();
        assert_eq!(result.source, HomeSource::Sh3dArchiveXml);
        assert!(result.home.version >= 7400);
        assert!(!result.home.walls.is_empty());
        assert!(!result.home.furniture.is_empty());

        // The fixture is a user-edited home, so instead of pinning its counts,
        // check the decoded model against the elements in its Home.xml entry.
        let mut archive = zip::ZipArchive::new(File::open(&path).unwrap()).unwrap();
        let mut xml = String::new();
        archive
            .by_name("Home.xml")
            .unwrap()
            .read_to_string(&mut xml)
            .unwrap();
        let elements = |name: &str| xml.matches(&format!("<{name} ")).count();
        fn flattened(furniture: &[HomePieceOfFurniture]) -> Vec<&HomePieceOfFurniture> {
            furniture
                .iter()
                .flat_map(|piece| std::iter::once(piece).chain(flattened(&piece.children)))
                .collect()
        }
        let pieces = flattened(&result.home.furniture);
        assert_eq!(result.home.walls.len(), elements("wall"));
        assert_eq!(result.home.rooms.len(), elements("room"));
        assert_eq!(result.home.dimension_lines.len(), elements("dimensionLine"));
        assert_eq!(
            pieces
                .iter()
                .filter(|piece| matches!(&piece.kind, FurnitureKind::DoorOrWindow(_)))
                .count(),
            elements("doorOrWindow")
        );
        assert_eq!(
            pieces
                .iter()
                .filter_map(|piece| match &piece.kind {
                    FurnitureKind::DoorOrWindow(data) => Some(data.sashes.len()),
                    _ => None,
                })
                .sum::<usize>(),
            elements("sash")
        );
        assert_eq!(
            pieces
                .iter()
                .map(|piece| piece.transformations.len())
                .sum::<usize>(),
            elements("transformation")
        );
        assert!(result.compatibility.is_lossless_for_current_model());
    }
}
