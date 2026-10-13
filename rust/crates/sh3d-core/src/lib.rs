//! Domain model for the Sweet Home 3D parity port.
//!
//! Centimeters and radians are used exactly as in the Java model.

pub mod drawing;
pub mod sky;
mod camera_projection;
mod room_ceiling;
mod furniture_plan;
pub mod finishes;
mod site;
mod surroundings_vegetation;
mod surroundings_models;
pub mod terrain;
pub mod terrain_placement;
pub use drawing::DrawingSet;
pub use room_ceiling::ROOM_CEILING_HEIGHT_PROPERTY;
pub use furniture_plan::FURNITURE_PLAN_VISIBLE_PROPERTY;
pub use site::{SITE_ADVISORY_DISMISSED, Site};
pub use surroundings_vegetation::{
    BROADLEAF_TREE_SMALL_02_RESOURCE_KEY, SURROUNDINGS_VEGETATION_INSTANCES_PROPERTY,
    SurroundingsVegetationInstance, validate_surroundings_vegetation_instances,
};
pub use surroundings_models::{
    SURROUNDINGS_MODEL_INSTANCES_PROPERTY, SurroundingsModelInstance,
    validate_surroundings_model_instances,
};
pub use terrain::Terrain;

use glam::Vec2;
use serde::{Deserialize, Serialize};
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::rc::Rc;
use uuid::Uuid;

pub const CURRENT_HOME_VERSION: u64 = 7_400;
pub const DEFAULT_WALL_HEIGHT_CM: f32 = 250.0;
pub const ASSET_LICENCE_PLACEHOLDER_PREFIX: &str = "asset-licence-placeholder:";

#[must_use]
pub fn quarantined_asset_locator(asset_id: &str) -> String {
    format!("{ASSET_LICENCE_PLACEHOLDER_PREFIX}{asset_id}")
}

#[must_use]
pub fn is_quarantined_asset_locator(locator: &str) -> bool {
    locator.starts_with(ASSET_LICENCE_PLACEHOLDER_PREFIX)
}

/// Strongly typed equivalent of `HomeObject.id`.
///
/// It serializes as a plain string because that is how IDs appear in SH3D XML.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ObjectId(String);

impl ObjectId {
    pub fn explicit(id: impl Into<String>) -> Self {
        Self(id.into())
    }

    pub fn generated(prefix: &str) -> Self {
        Self(format!("{prefix}-{}", Uuid::new_v4()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    fn duplicate_prefix(&self) -> &str {
        let prefix_end = self
            .0
            .char_indices()
            .take_while(|(_, character)| character.to_ascii_lowercase().is_ascii_lowercase())
            .map(|(index, character)| index + character.len_utf8())
            .last()
            .unwrap_or(0);
        &self.0[..prefix_end]
    }
}

impl From<String> for ObjectId {
    fn from(value: String) -> Self {
        Self::explicit(value)
    }
}

impl From<&str> for ObjectId {
    fn from(value: &str) -> Self {
        Self::explicit(value)
    }
}

impl fmt::Display for ObjectId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl PartialEq<&str> for ObjectId {
    fn eq(&self, other: &&str) -> bool {
        self.0 == *other
    }
}

/// A serializable handle to content stored in, or referenced by, a home file.
/// The IO crate will later resolve this logical locator to an archive entry or URL.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ContentProperty(pub String);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "value", rename_all = "camelCase")]
pub enum PropertyValue {
    String(String),
    Content(ContentProperty),
}

impl From<String> for PropertyValue {
    fn from(value: String) -> Self {
        Self::String(value)
    }
}

impl From<&str> for PropertyValue {
    fn from(value: &str) -> Self {
        Self::String(value.to_owned())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PropertyChangeEvent {
    pub source_id: ObjectId,
    pub name: String,
    pub old_value: Option<PropertyValue>,
    pub new_value: Option<PropertyValue>,
}

/// Shared `HomeObject` behavior. Rust's `Clone` is the Java `clone()` operation:
/// it preserves identity. `duplicate()` is the explicit new-identity operation.
pub trait HomeObject: Clone {
    fn id(&self) -> &ObjectId;
    fn id_mut(&mut self) -> &mut ObjectId;
    fn properties(&self) -> &BTreeMap<String, PropertyValue>;
    fn properties_mut(&mut self) -> &mut BTreeMap<String, PropertyValue>;

    fn string_property(&self, name: &str) -> Option<&str> {
        match self.properties().get(name) {
            Some(PropertyValue::String(value)) => Some(value),
            _ => None,
        }
    }

    fn content_property(&self, name: &str) -> Option<&ContentProperty> {
        match self.properties().get(name) {
            Some(PropertyValue::Content(value)) => Some(value),
            _ => None,
        }
    }

    fn is_content_property(&self, name: &str) -> bool {
        self.content_property(name).is_some()
    }

    /// Sets or removes a custom property and returns the event Java would fire.
    /// Equal old/new values don't produce an event, matching PropertyChangeSupport.
    fn set_custom_property(
        &mut self,
        name: impl Into<String>,
        value: Option<PropertyValue>,
    ) -> Option<PropertyChangeEvent> {
        let name = name.into();
        let old_value = match value {
            Some(value) => self.properties_mut().insert(name.clone(), value.clone()),
            None => self.properties_mut().remove(&name),
        };
        let new_value = self.properties().get(&name).cloned();
        if old_value == new_value {
            None
        } else {
            Some(PropertyChangeEvent {
                source_id: self.id().clone(),
                name,
                old_value,
                new_value,
            })
        }
    }

    fn duplicate(&self) -> Self {
        let mut duplicate = self.clone();
        *duplicate.id_mut() = ObjectId::generated(self.id().duplicate_prefix());
        duplicate
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CollectionEventType {
    Add,
    Delete,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EventSource {
    Home,
    Named(String),
}

#[derive(Debug, Clone, PartialEq)]
pub struct CollectionEvent<T> {
    pub source: EventSource,
    pub item: T,
    /// `None` is the strongly typed equivalent of Java's unknown index `-1`.
    pub index: Option<usize>,
    pub event_type: CollectionEventType,
}

impl<T> CollectionEvent<T> {
    pub fn java_index(&self) -> isize {
        self.index.map_or(-1, |index| index as isize)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ListenerId(u64);

type CollectionCallback<T> = Rc<RefCell<dyn FnMut(&CollectionEvent<T>)>>;

/// Listener helper matching Java's copy-before-notify behavior.
pub struct CollectionChangeSupport<T> {
    source: EventSource,
    next_listener_id: RefCell<u64>,
    listeners: RefCell<Vec<(ListenerId, CollectionCallback<T>)>>,
}

impl<T> CollectionChangeSupport<T> {
    pub fn new(source: EventSource) -> Self {
        Self {
            source,
            next_listener_id: RefCell::new(0),
            listeners: RefCell::new(Vec::new()),
        }
    }

    pub fn add_listener(&self, listener: impl FnMut(&CollectionEvent<T>) + 'static) -> ListenerId {
        let mut next_id = self.next_listener_id.borrow_mut();
        let id = ListenerId(*next_id);
        *next_id += 1;
        self.listeners
            .borrow_mut()
            .push((id, Rc::new(RefCell::new(listener))));
        id
    }

    pub fn remove_listener(&self, id: ListenerId) -> bool {
        let mut listeners = self.listeners.borrow_mut();
        let old_len = listeners.len();
        listeners.retain(|(listener_id, _)| *listener_id != id);
        listeners.len() != old_len
    }

    pub fn fire(&self, item: T, index: Option<usize>, event_type: CollectionEventType) {
        let event = CollectionEvent {
            source: self.source.clone(),
            item,
            index,
            event_type,
        };
        let listeners = self.listeners.borrow().clone();
        for (_, listener) in listeners {
            listener.borrow_mut()(&event);
        }
    }
}

impl<T> Default for CollectionChangeSupport<T> {
    fn default() -> Self {
        Self::new(EventSource::Home)
    }
}

impl<T> Clone for CollectionChangeSupport<T> {
    fn clone(&self) -> Self {
        // Listener support is transient in Java and must not survive a model clone.
        Self::new(self.source.clone())
    }
}

impl<T> fmt::Debug for CollectionChangeSupport<T> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("CollectionChangeSupport")
            .field("source", &self.source)
            .field("listener_count", &self.listeners.borrow().len())
            .finish()
    }
}

impl<T> PartialEq for CollectionChangeSupport<T> {
    fn eq(&self, other: &Self) -> bool {
        self.source == other.source
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SelectionEvent<T> {
    pub source: EventSource,
    pub old_selected_items: Option<Vec<T>>,
    pub selected_items: Vec<T>,
}

type SelectionCallback<T> = Rc<RefCell<dyn FnMut(&SelectionEvent<T>)>>;

pub struct SelectionChangeSupport<T> {
    source: EventSource,
    next_listener_id: RefCell<u64>,
    listeners: RefCell<Vec<(ListenerId, SelectionCallback<T>)>>,
}

impl<T> SelectionChangeSupport<T> {
    pub fn new(source: EventSource) -> Self {
        Self {
            source,
            next_listener_id: RefCell::new(0),
            listeners: RefCell::new(Vec::new()),
        }
    }

    pub fn add_listener(&self, listener: impl FnMut(&SelectionEvent<T>) + 'static) -> ListenerId {
        let mut next_id = self.next_listener_id.borrow_mut();
        let id = ListenerId(*next_id);
        *next_id += 1;
        self.listeners
            .borrow_mut()
            .push((id, Rc::new(RefCell::new(listener))));
        id
    }

    pub fn remove_listener(&self, id: ListenerId) -> bool {
        let mut listeners = self.listeners.borrow_mut();
        let old_len = listeners.len();
        listeners.retain(|(listener_id, _)| *listener_id != id);
        listeners.len() != old_len
    }

    pub fn fire(&self, old_selected_items: Option<Vec<T>>, selected_items: Vec<T>) {
        let event = SelectionEvent {
            source: self.source.clone(),
            old_selected_items,
            selected_items,
        };
        let listeners = self.listeners.borrow().clone();
        for (_, listener) in listeners {
            listener.borrow_mut()(&event);
        }
    }
}

impl<T> Default for SelectionChangeSupport<T> {
    fn default() -> Self {
        Self::new(EventSource::Home)
    }
}

impl<T> Clone for SelectionChangeSupport<T> {
    fn clone(&self) -> Self {
        Self::new(self.source.clone())
    }
}

impl<T> fmt::Debug for SelectionChangeSupport<T> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("SelectionChangeSupport")
            .field("source", &self.source)
            .field("listener_count", &self.listeners.borrow().len())
            .finish()
    }
}

impl<T> PartialEq for SelectionChangeSupport<T> {
    fn eq(&self, other: &Self) -> bool {
        self.source == other.source
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CameraKind {
    Top,
    Observer,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum CameraLens {
    #[default]
    Pinhole,
    Normal,
    Fisheye,
    Spherical,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum TextAlignment {
    Left,
    #[default]
    Center,
    Right,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TextStyle {
    pub font_name: Option<String>,
    pub font_size: f32,
    pub bold: bool,
    pub italic: bool,
    pub alignment: TextAlignment,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HomeTexture {
    pub catalog_id: Option<String>,
    pub name: String,
    pub creator: Option<String>,
    pub image: ContentProperty,
    pub width: f32,
    pub height: f32,
    pub x_offset: f32,
    pub y_offset: f32,
    pub angle: f32,
    pub scale: f32,
    pub fitting_area: bool,
    pub left_to_right_oriented: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Baseboard {
    pub thickness: f32,
    pub height: f32,
    pub color: Option<u32>,
    pub texture: Option<HomeTexture>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BackgroundImage {
    pub image: ContentProperty,
    pub scale_distance: f32,
    pub scale_distance_x_start: f32,
    pub scale_distance_y_start: f32,
    pub scale_distance_x_end: f32,
    pub scale_distance_y_end: f32,
    pub x_origin: f32,
    pub y_origin: f32,
    pub visible: bool,
}

impl BackgroundImage {
    /// Physical plan units per image pixel, matching Java
    /// `BackgroundImage.getScale()`.
    pub fn scale(&self) -> f32 {
        Self::scale_for(
            self.scale_distance,
            self.scale_distance_x_start,
            self.scale_distance_y_start,
            self.scale_distance_x_end,
            self.scale_distance_y_end,
        )
    }

    pub fn scale_for(
        scale_distance: f32,
        x_start: f32,
        y_start: f32,
        x_end: f32,
        y_end: f32,
    ) -> f32 {
        scale_distance / (x_end - x_start).hypot(y_end - y_start)
    }
}

/// Page and component selection used by the print / PDF workflow.
///
/// Measurements are points (1/72 inch), matching `HomePrint` in the Java
/// model. `printed_level_ids == None` means all levels; an explicit vector
/// preserves the configured order introduced in file format version 7.2.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum PaperOrientation {
    #[default]
    Portrait,
    Landscape,
    ReverseLandscape,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HomePrint {
    pub paper_orientation: PaperOrientation,
    pub paper_width: f32,
    pub paper_height: f32,
    pub paper_top_margin: f32,
    pub paper_left_margin: f32,
    pub paper_bottom_margin: f32,
    pub paper_right_margin: f32,
    pub furniture_printed: bool,
    pub plan_printed: bool,
    pub printed_level_ids: Option<Vec<ObjectId>>,
    pub view_3d_printed: bool,
    pub plan_scale: Option<f32>,
    pub header_format: Option<String>,
    pub footer_format: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Compass {
    pub id: ObjectId,
    #[serde(default)]
    pub properties: BTreeMap<String, PropertyValue>,
    pub x: f32,
    pub y: f32,
    pub diameter: f32,
    pub visible: bool,
    pub north_direction: f32,
    pub latitude: f32,
    pub longitude: f32,
    /// `None` means use the platform default time zone, as Java does.
    pub time_zone: Option<String>,
}

impl Default for Compass {
    fn default() -> Self {
        Self {
            id: "compass-homeCompass".into(),
            properties: BTreeMap::new(),
            x: -100.0,
            y: 50.0,
            diameter: 100.0,
            visible: true,
            north_direction: 0.0,
            latitude: 0.0,
            longitude: 0.0,
            time_zone: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Transformation {
    pub name: String,
    /// Java stores a row-major 3×4 affine matrix.
    pub matrix: [f32; 12],
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HomeMaterial {
    pub name: String,
    pub key: Option<String>,
    pub color: Option<u32>,
    pub texture: Option<HomeTexture>,
    pub shininess: Option<f32>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Sash {
    pub x_axis: f32,
    pub y_axis: f32,
    pub width: f32,
    pub start_angle: f32,
    pub end_angle: f32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LightSource {
    pub x: f32,
    pub y: f32,
    pub z: f32,
    pub color: u32,
    pub diameter: Option<f32>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Shelf {
    pub elevation: Option<f32>,
    pub x_lower: Option<f32>,
    pub y_lower: Option<f32>,
    pub z_lower: Option<f32>,
    pub x_upper: Option<f32>,
    pub y_upper: Option<f32>,
    pub z_upper: Option<f32>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DoorOrWindowData {
    pub wall_thickness: f32,
    pub wall_distance: f32,
    pub wall_width: f32,
    pub wall_left: f32,
    pub wall_height: f32,
    pub wall_top: f32,
    pub wall_cut_out_on_both_sides: bool,
    pub width_depth_deformable: bool,
    pub cut_out_shape: Option<String>,
    pub bound_to_wall: bool,
    pub sashes: Vec<Sash>,
}

impl Default for DoorOrWindowData {
    fn default() -> Self {
        Self {
            wall_thickness: 1.0,
            wall_distance: 0.0,
            wall_width: 1.0,
            wall_left: 0.0,
            wall_height: 1.0,
            wall_top: 0.0,
            wall_cut_out_on_both_sides: false,
            width_depth_deformable: true,
            cut_out_shape: None,
            bound_to_wall: true,
            sashes: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LightData {
    pub power: f32,
    pub light_sources: Vec<LightSource>,
    pub light_source_material_names: Vec<String>,
}

impl Default for LightData {
    fn default() -> Self {
        Self {
            power: 0.5,
            light_sources: Vec::new(),
            light_source_material_names: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ShelfUnitData {
    pub shelves: Vec<Shelf>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", content = "data", rename_all = "camelCase")]
pub enum FurnitureKind {
    #[default]
    Piece,
    DoorOrWindow(DoorOrWindowData),
    Light(LightData),
    ShelfUnit(ShelfUnitData),
    Group,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum PolylineCapStyle {
    #[default]
    Butt,
    Square,
    Round,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum PolylineJoinStyle {
    Bevel,
    #[default]
    Miter,
    Round,
    Curved,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum PolylineDashStyle {
    #[default]
    Solid,
    Dot,
    Dash,
    DashDot,
    DashDotDot,
    Customized,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum PolylineArrowStyle {
    #[default]
    None,
    Delta,
    Open,
    Disc,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum DrawingMode {
    #[default]
    Fill,
    Outline,
    FillAndOutline,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum AspectRatio {
    FreeRatio,
    #[default]
    View3dRatio,
    Ratio4To3,
    Ratio3To2,
    Ratio16To9,
    Ratio2To1,
    Ratio24To10,
    SquareRatio,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Camera {
    pub id: ObjectId,
    #[serde(default)]
    pub properties: BTreeMap<String, PropertyValue>,
    pub kind: CameraKind,
    pub x: f32,
    pub y: f32,
    pub z: f32,
    pub yaw: f32,
    pub pitch: f32,
    pub field_of_view: f32,
    pub name: Option<String>,
    pub time: i64,
    pub lens: CameraLens,
    pub renderer: Option<String>,
    /// Meaningful only for observer cameras.
    pub fixed_size: bool,
}

impl Camera {
    pub fn top() -> Self {
        Self {
            id: "camera-homeTopCamera".into(),
            properties: BTreeMap::new(),
            kind: CameraKind::Top,
            x: 50.0,
            y: 1_050.0,
            z: 1_010.0,
            yaw: std::f32::consts::PI,
            pitch: std::f32::consts::FRAC_PI_4,
            field_of_view: std::f32::consts::PI * 63.0 / 180.0,
            name: None,
            time: 0,
            lens: CameraLens::Pinhole,
            renderer: None,
            fixed_size: false,
        }
    }

    pub fn observer() -> Self {
        Self {
            id: "observerCamera-homeObserverCamera".into(),
            properties: BTreeMap::new(),
            kind: CameraKind::Observer,
            x: 50.0,
            y: 50.0,
            z: 170.0,
            yaw: 7.0 * std::f32::consts::PI / 4.0,
            pitch: std::f32::consts::PI / 16.0,
            field_of_view: std::f32::consts::PI * 63.0 / 180.0,
            name: None,
            time: 0,
            lens: CameraLens::Pinhole,
            renderer: None,
            fixed_size: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Level {
    pub id: ObjectId,
    #[serde(default)]
    pub properties: BTreeMap<String, PropertyValue>,
    pub name: String,
    pub elevation: f32,
    pub floor_thickness: f32,
    pub height: f32,
    pub elevation_index: i32,
    pub background_image: Option<BackgroundImage>,
    pub visible: bool,
    pub viewable: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HomePieceOfFurniture {
    pub id: ObjectId,
    pub catalog_id: Option<String>,
    pub name: String,
    pub description: Option<String>,
    pub information: Option<String>,
    pub license: Option<String>,
    pub creator: Option<String>,
    pub x: f32,
    pub y: f32,
    pub elevation: f32,
    pub angle: f32,
    pub pitch: f32,
    pub roll: f32,
    pub width: f32,
    pub depth: f32,
    pub height: f32,
    pub movable: bool,
    pub visible: bool,
    pub model_mirrored: bool,
    pub name_visible: bool,
    pub name_angle: f32,
    pub name_x_offset: f32,
    pub name_y_offset: f32,
    pub name_style: Option<TextStyle>,
    pub drop_on_top_elevation: f32,
    pub model: Option<ContentProperty>,
    pub icon: Option<ContentProperty>,
    pub plan_icon: Option<ContentProperty>,
    pub model_rotation: [f32; 9],
    pub model_centered_at_origin: Option<bool>,
    pub back_face_shown: bool,
    pub model_flags: Option<i32>,
    pub model_size: Option<u64>,
    pub door_or_window: bool,
    pub resizable: bool,
    pub deformable: bool,
    pub texturable: bool,
    pub horizontally_rotatable: bool,
    pub width_in_plan: Option<f32>,
    pub depth_in_plan: Option<f32>,
    pub height_in_plan: Option<f32>,
    pub staircase_cut_out_shape: Option<String>,
    pub color: Option<u32>,
    pub texture: Option<HomeTexture>,
    pub materials: Vec<HomeMaterial>,
    pub transformations: Vec<Transformation>,
    pub shininess: Option<f32>,
    /// Decimal values are retained lexically until the exact BigDecimal layer lands.
    pub price: Option<String>,
    pub value_added_tax_percentage: Option<String>,
    pub currency: Option<String>,
    pub kind: FurnitureKind,
    pub children: Vec<HomePieceOfFurniture>,
    pub level_id: Option<ObjectId>,
    #[serde(default)]
    pub properties: BTreeMap<String, PropertyValue>,
}

impl HomePieceOfFurniture {
    pub fn new(
        id: impl Into<ObjectId>,
        name: impl Into<String>,
        width: f32,
        depth: f32,
        height: f32,
    ) -> Self {
        Self {
            id: id.into(),
            catalog_id: None,
            name: name.into(),
            description: None,
            information: None,
            license: None,
            creator: None,
            x: 0.0,
            y: 0.0,
            elevation: 0.0,
            angle: 0.0,
            pitch: 0.0,
            roll: 0.0,
            width,
            depth,
            height,
            movable: true,
            visible: true,
            model_mirrored: false,
            name_visible: false,
            name_angle: 0.0,
            name_x_offset: 0.0,
            name_y_offset: 0.0,
            name_style: None,
            drop_on_top_elevation: 1.0,
            model: None,
            icon: None,
            plan_icon: None,
            model_rotation: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0],
            model_centered_at_origin: None,
            back_face_shown: false,
            model_flags: None,
            model_size: None,
            door_or_window: false,
            resizable: true,
            deformable: true,
            texturable: true,
            horizontally_rotatable: true,
            width_in_plan: None,
            depth_in_plan: None,
            height_in_plan: None,
            staircase_cut_out_shape: None,
            color: None,
            texture: None,
            materials: Vec::new(),
            transformations: Vec::new(),
            shininess: None,
            price: None,
            value_added_tax_percentage: None,
            currency: None,
            kind: FurnitureKind::Piece,
            children: Vec::new(),
            level_id: None,
            properties: BTreeMap::new(),
        }
    }

    /// Corners in the same clockwise order used by the Java model.
    pub fn points(&self) -> [Vec2; 4] {
        let half_width = self.width_in_plan.unwrap_or(self.width) / 2.0;
        let half_depth = self.depth_in_plan.unwrap_or(self.depth) / 2.0;
        let (sin, cos) = self.angle.sin_cos();
        let rotate =
            |x: f32, y: f32| Vec2::new(self.x + x * cos - y * sin, self.y + x * sin + y * cos);
        [
            rotate(-half_width, -half_depth),
            rotate(half_width, -half_depth),
            rotate(half_width, half_depth),
            rotate(-half_width, half_depth),
        ]
    }
}

impl HomeObject for HomePieceOfFurniture {
    fn id(&self) -> &ObjectId {
        &self.id
    }

    fn id_mut(&mut self) -> &mut ObjectId {
        &mut self.id
    }

    fn properties(&self) -> &BTreeMap<String, PropertyValue> {
        &self.properties
    }

    fn properties_mut(&mut self) -> &mut BTreeMap<String, PropertyValue> {
        &mut self.properties
    }

    /// `HomeFurnitureGroup.duplicate()` recursively duplicates its children.
    /// This is essential for clipboard transfers: every paste must own a fresh
    /// identity graph, including the objects nested below a group.
    fn duplicate(&self) -> Self {
        let mut duplicate = self.clone();
        duplicate.id = ObjectId::generated(self.id.duplicate_prefix());
        duplicate.children = self.children.iter().map(HomeObject::duplicate).collect();
        duplicate
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Wall {
    pub id: ObjectId,
    #[serde(default)]
    pub properties: BTreeMap<String, PropertyValue>,
    pub x_start: f32,
    pub y_start: f32,
    pub x_end: f32,
    pub y_end: f32,
    pub thickness: f32,
    pub height: Option<f32>,
    pub height_at_end: Option<f32>,
    pub arc_extent: Option<f32>,
    pub level_id: Option<ObjectId>,
    pub wall_at_start_id: Option<ObjectId>,
    pub wall_at_end_id: Option<ObjectId>,
    pub left_side_color: Option<u32>,
    pub left_side_texture: Option<HomeTexture>,
    pub left_side_shininess: f32,
    pub left_side_baseboard: Option<Baseboard>,
    pub right_side_color: Option<u32>,
    pub right_side_texture: Option<HomeTexture>,
    pub right_side_shininess: f32,
    pub right_side_baseboard: Option<Baseboard>,
    pub symmetric: bool,
    pub pattern: Option<String>,
    pub top_color: Option<u32>,
}

impl Wall {
    pub fn arc_circle_center(&self) -> Vec2 {
        let Some(extent) = self.arc_extent else {
            return Vec2::new(
                (self.x_start + self.x_end) / 2.0,
                (self.y_start + self.y_end) / 2.0,
            );
        };
        let distance = Vec2::new(self.x_end - self.x_start, self.y_end - self.y_start).length();
        let center_angle = if extent.abs() > std::f32::consts::PI {
            -(std::f32::consts::PI + extent) / 2.0
        } else {
            (std::f32::consts::PI - extent) / 2.0
        };
        let center_distance = -(center_angle.tan() * distance / 2.0);
        let midpoint = Vec2::new(
            (self.x_start + self.x_end) / 2.0,
            (self.y_start + self.y_end) / 2.0,
        );
        let angle = (self.x_start - self.x_end).atan2(self.y_end - self.y_start);
        midpoint + Vec2::new(angle.cos(), angle.sin()) * center_distance
    }

    fn unjoined_points(&self) -> Vec<Vec2> {
        let delta = Vec2::new(self.x_end - self.x_start, self.y_end - self.y_start);
        if let Some(extent) = self.arc_extent.filter(|extent| extent.abs() > f32::EPSILON)
            && delta.length_squared() > 1.0e-10
        {
            return self.round_points(extent);
        }
        let angle = delta.y.atan2(delta.x);
        let (sin, cos) = angle.sin_cos();
        let dx = sin * self.thickness / 2.0;
        let dy = cos * self.thickness / 2.0;
        vec![
            Vec2::new(self.x_start + dx, self.y_start - dy),
            Vec2::new(self.x_end + dx, self.y_end - dy),
            Vec2::new(self.x_end - dx, self.y_end + dy),
            Vec2::new(self.x_start - dx, self.y_start + dy),
        ]
    }

    fn round_points(&self, extent: f32) -> Vec<Vec2> {
        let center = self.arc_circle_center();
        let start_angle = (center.y - self.y_start).atan2(center.x - self.x_start)
            + 2.0 * (self.y_start - self.y_end).atan2(self.x_end - self.x_start);
        let radius = center.distance(Vec2::new(self.x_start, self.y_start));
        let outer_radius = radius + self.thickness / 2.0;
        let inner_radius = (radius - self.thickness / 2.0).max(0.0);
        let outer_length = outer_radius * extent.abs();
        if outer_length <= f32::EPSILON {
            return Vec::new();
        }
        let mut angle_delta = extent / outer_length.sqrt();
        let mut step_count = (extent / angle_delta) as usize;
        let angles = if self.symmetric {
            if (extent - step_count as f32 * angle_delta).abs() > 1.0e-6 {
                step_count += 1;
                angle_delta = extent / step_count as f32;
            }
            (0..=step_count)
                .map(|index| start_angle + extent - index as f32 * angle_delta)
                .collect::<Vec<_>>()
        } else {
            let mut angles = Vec::with_capacity(step_count + 2);
            let mut angle = extent;
            while if angle_delta > 0.0 {
                angle >= angle_delta * 0.1
            } else {
                angle <= -angle_delta * 0.1
            } {
                angles.push(start_angle + angle);
                angle -= angle_delta;
            }
            angles.push(start_angle);
            angles
        };
        let mut first = Vec::with_capacity(angles.len());
        let mut second = Vec::with_capacity(angles.len());
        for angle in angles {
            let radial = Vec2::new(angle.cos(), -angle.sin());
            let inner = center + radial * inner_radius;
            let outer = center + radial * outer_radius;
            if angle_delta > 0.0 {
                first.push(outer);
                second.push(inner);
            } else {
                first.push(inner);
                second.push(outer);
            }
        }
        second.reverse();
        first.extend(second);
        first
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Room {
    pub id: ObjectId,
    #[serde(default)]
    pub properties: BTreeMap<String, PropertyValue>,
    pub points: Vec<Vec2>,
    pub name: Option<String>,
    pub name_x_offset: f32,
    pub name_y_offset: f32,
    pub name_style: Option<TextStyle>,
    pub name_angle: f32,
    pub area_visible: bool,
    pub area_x_offset: f32,
    pub area_y_offset: f32,
    pub area_style: Option<TextStyle>,
    pub area_angle: f32,
    pub floor_visible: bool,
    pub floor_color: Option<u32>,
    pub floor_texture: Option<HomeTexture>,
    pub floor_shininess: f32,
    pub ceiling_visible: bool,
    pub ceiling_color: Option<u32>,
    pub ceiling_texture: Option<HomeTexture>,
    pub ceiling_shininess: f32,
    pub ceiling_flat: bool,
    pub level_id: Option<ObjectId>,
}

impl Room {
    /// Java's double-accumulation shoelace branch used by singular room paths.
    pub fn signed_area(&self) -> f32 {
        if self.points.len() < 3 {
            return 0.0;
        }
        let mut area = 0.0_f64;
        for index in 1..self.points.len() {
            let point = self.points[index];
            let previous = self.points[index - 1];
            area += f64::from(point.x) * f64::from(previous.y);
            area -= f64::from(point.y) * f64::from(previous.x);
        }
        let first = self.points[0];
        let last = self.points[self.points.len() - 1];
        area += f64::from(first.x) * f64::from(last.y);
        area -= f64::from(first.y) * f64::from(last.x);
        (area as f32) / 2.0
    }

    pub fn area(&self) -> f32 {
        self.signed_area().abs()
    }

    pub fn perimeter(&self) -> f32 {
        if self.points.len() < 2 {
            return 0.0;
        }
        (0..self.points.len())
            .map(|index| self.points[index].distance(self.points[(index + 1) % self.points.len()]))
            .sum()
    }

    pub fn is_clockwise(&self) -> bool {
        self.signed_area() < 0.0
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Polyline {
    pub id: ObjectId,
    #[serde(default)]
    pub properties: BTreeMap<String, PropertyValue>,
    pub points: Vec<Vec2>,
    pub thickness: f32,
    pub cap_style: PolylineCapStyle,
    pub join_style: PolylineJoinStyle,
    pub dash_style: PolylineDashStyle,
    pub dash_pattern: Option<Vec<f32>>,
    pub dash_offset: f32,
    pub start_arrow_style: PolylineArrowStyle,
    pub end_arrow_style: PolylineArrowStyle,
    pub closed_path: bool,
    pub color: u32,
    pub elevation: Option<f32>,
    pub level_id: Option<ObjectId>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DimensionLine {
    pub id: ObjectId,
    #[serde(default)]
    pub properties: BTreeMap<String, PropertyValue>,
    pub x_start: f32,
    pub y_start: f32,
    pub elevation_start: f32,
    pub x_end: f32,
    pub y_end: f32,
    pub elevation_end: f32,
    pub offset: f32,
    pub end_mark_size: f32,
    pub pitch: f32,
    pub length_style: Option<TextStyle>,
    pub color: Option<u32>,
    pub visible_in_3d: bool,
    pub level_id: Option<ObjectId>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Label {
    pub id: ObjectId,
    #[serde(default)]
    pub properties: BTreeMap<String, PropertyValue>,
    pub text: String,
    pub x: f32,
    pub y: f32,
    pub style: Option<TextStyle>,
    pub color: Option<u32>,
    pub outline_color: Option<u32>,
    pub angle: f32,
    pub pitch: Option<f32>,
    pub elevation: f32,
    pub level_id: Option<ObjectId>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HomeEnvironment {
    pub id: ObjectId,
    #[serde(default)]
    pub properties: BTreeMap<String, PropertyValue>,
    pub observer_camera_elevation_adjusted: bool,
    pub ground_color: u32,
    pub ground_texture: Option<HomeTexture>,
    pub background_image_visible_on_ground_3d: bool,
    pub sky_color: u32,
    pub sky_texture: Option<HomeTexture>,
    pub light_color: u32,
    pub ceiling_light_color: u32,
    pub walls_alpha: f32,
    pub drawing_mode: DrawingMode,
    pub subpart_size_under_light: f32,
    pub all_levels_visible: bool,
    pub photo_width: u32,
    pub photo_height: u32,
    pub photo_aspect_ratio: AspectRatio,
    pub photo_quality: u32,
    pub video_width: u32,
    pub video_aspect_ratio: AspectRatio,
    pub video_quality: u32,
    pub video_speed: f32,
    pub video_frame_rate: u32,
    pub camera_path: Vec<Camera>,
}

impl Default for HomeEnvironment {
    fn default() -> Self {
        Self {
            id: "environment-homeEnvironment".into(),
            properties: BTreeMap::new(),
            observer_camera_elevation_adjusted: true,
            ground_color: 0xA8_A8_A8,
            ground_texture: None,
            background_image_visible_on_ground_3d: false,
            sky_color: 0xCC_E4_FC,
            sky_texture: None,
            light_color: 0xD0_D0_D0,
            ceiling_light_color: 0xD0_D0_D0,
            walls_alpha: 0.0,
            drawing_mode: DrawingMode::Fill,
            subpart_size_under_light: 0.0,
            all_levels_visible: false,
            photo_width: 400,
            photo_height: 300,
            photo_aspect_ratio: AspectRatio::View3dRatio,
            photo_quality: 0,
            video_width: 320,
            video_aspect_ratio: AspectRatio::Ratio4To3,
            video_quality: 0,
            video_speed: 2_400.0 / 3_600.0,
            video_frame_rate: 25,
            camera_path: Vec::new(),
        }
    }
}

/// Surroundings selection, persisted through environment properties so older
/// home readers can safely ignore it. Authored scenery keeps placed resources
/// without adding the renderer's procedural backdrop.
pub const SURROUNDINGS_PRESET_PROPERTY: &str = "sh3d.surroundings.preset";
pub const SURROUNDINGS_AREA_PROPERTY: &str = "sh3d.surroundings.clear-area-cm";

impl HomeEnvironment {
    pub fn surroundings_preset(&self) -> &str {
        match self.properties.get(SURROUNDINGS_PRESET_PROPERTY) {
            Some(PropertyValue::String(value)) if value == "subron" => "subron",
            Some(PropertyValue::String(value)) if value == "authored" => "authored",
            _ => "default",
        }
    }

    /// Centre X/Y and width/depth, in plan centimetres. This reserved area is
    /// independent of the future first-class Site Boundary feature.
    pub fn surroundings_clear_area(&self) -> [f32; 4] {
        if let Some(PropertyValue::String(value)) = self.properties.get(SURROUNDINGS_AREA_PROPERTY)
        {
            let values: Vec<f32> = value.split(',').filter_map(|v| v.parse().ok()).collect();
            if values.len() == 4
                && values.iter().all(|v| v.is_finite())
                && values[2] >= 4000.0
                && values[3] >= 4000.0
            {
                return [values[0], values[1], values[2], values[3]];
            }
        }
        [0.0, 0.0, 4000.0, 4000.0]
    }
}

macro_rules! impl_home_object {
    ($($object:ty),+ $(,)?) => {
        $(
            impl HomeObject for $object {
                fn id(&self) -> &ObjectId {
                    &self.id
                }

                fn id_mut(&mut self) -> &mut ObjectId {
                    &mut self.id
                }

                fn properties(&self) -> &BTreeMap<String, PropertyValue> {
                    &self.properties
                }

                fn properties_mut(&mut self) -> &mut BTreeMap<String, PropertyValue> {
                    &mut self.properties
                }
            }
        )+
    };
}

impl_home_object!(
    Camera,
    Compass,
    Level,
    Wall,
    Room,
    Polyline,
    DimensionLine,
    Label,
    HomeEnvironment,
    Site,
    Terrain,
);

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Home {
    #[serde(default)]
    pub site: Option<Site>,
    /// Authored terrain; suspended rather than removed while there is no Site.
    #[serde(default)]
    pub terrain: Option<Terrain>,
    #[serde(default)]
    pub drawing_set: Option<DrawingSet>,
    pub version: u64,
    pub name: Option<String>,
    pub wall_height: f32,
    pub modified: bool,
    pub base_plan_locked: bool,
    pub furniture: Vec<HomePieceOfFurniture>,
    pub levels: Vec<Level>,
    pub walls: Vec<Wall>,
    pub rooms: Vec<Room>,
    pub polylines: Vec<Polyline>,
    pub dimension_lines: Vec<DimensionLine>,
    pub labels: Vec<Label>,
    /// Compatibility membership mirror for the current UI shell.
    #[serde(skip)]
    pub selected_ids: BTreeSet<ObjectId>,
    /// Java preserves selection order and doesn't serialize selection.
    #[serde(skip)]
    selected_item_ids: Vec<ObjectId>,
    /// Transient Java selection mode: selected items span every level.
    #[serde(skip)]
    pub all_levels_selection: bool,
    pub selected_level_id: Option<ObjectId>,
    pub background_image: Option<BackgroundImage>,
    pub print: Option<HomePrint>,
    pub compass: Compass,
    pub top_camera: Camera,
    pub observer_camera: Camera,
    pub stored_cameras: Vec<Camera>,
    pub active_camera: CameraKind,
    pub furniture_sorted_property_name: Option<String>,
    pub furniture_visible_property_names: Vec<String>,
    pub furniture_descending_sorted: bool,
    pub environment: HomeEnvironment,
    pub properties: BTreeMap<String, String>,
    #[serde(skip)]
    furniture_change_support: CollectionChangeSupport<HomePieceOfFurniture>,
    #[serde(skip)]
    selection_change_support: SelectionChangeSupport<ObjectId>,
}

impl Default for Home {
    fn default() -> Self {
        Self::new(DEFAULT_WALL_HEIGHT_CM)
    }
}

impl Home {
    pub fn new(wall_height: f32) -> Self {
        Self {
            site: None,
            terrain: None,
            drawing_set: None,
            version: CURRENT_HOME_VERSION,
            name: None,
            wall_height,
            modified: false,
            base_plan_locked: false,
            furniture: Vec::new(),
            levels: Vec::new(),
            walls: Vec::new(),
            rooms: Vec::new(),
            polylines: Vec::new(),
            dimension_lines: Vec::new(),
            labels: Vec::new(),
            selected_ids: BTreeSet::new(),
            selected_item_ids: Vec::new(),
            all_levels_selection: false,
            selected_level_id: None,
            background_image: None,
            print: None,
            compass: Compass::default(),
            top_camera: Camera::top(),
            observer_camera: Camera::observer(),
            stored_cameras: Vec::new(),
            active_camera: CameraKind::Top,
            furniture_sorted_property_name: None,
            furniture_visible_property_names: ["NAME", "WIDTH", "DEPTH", "HEIGHT", "VISIBLE"]
                .into_iter()
                .map(str::to_owned)
                .collect(),
            furniture_descending_sorted: false,
            environment: HomeEnvironment::default(),
            properties: BTreeMap::new(),
            furniture_change_support: CollectionChangeSupport::default(),
            selection_change_support: SelectionChangeSupport::default(),
        }
    }

    /// Plan outline produced by Java `Wall.getPoints(false)`, including joined
    /// endpoint miters and the legacy curved-wall subdivision.
    pub fn wall_plan_points(&self, wall: &Wall) -> Vec<Vec2> {
        let mut points = wall.unjoined_points();
        if points.len() < 4 {
            return points;
        }
        let left_start = 0;
        let right_start = points.len() - 1;
        let left_end = points.len() / 2 - 1;
        let right_end = points.len() / 2;

        if let Some(joined) = wall
            .wall_at_start_id
            .as_ref()
            .and_then(|id| self.walls.iter().find(|candidate| &candidate.id == id))
        {
            let joined_points = joined.unjoined_points();
            if joined_points.len() >= 4 {
                let joined_left_start = 0;
                let joined_right_start = joined_points.len() - 1;
                let joined_left_end = joined_points.len() / 2 - 1;
                let joined_right_end = joined_points.len() / 2;
                let joined_at_end = joined.wall_at_end_id.as_ref() == Some(&wall.id)
                    && (joined.wall_at_start_id.as_ref() != Some(&wall.id)
                        || (joined.x_end == wall.x_start && joined.y_end == wall.y_start));
                let joined_at_start = joined.wall_at_start_id.as_ref() == Some(&wall.id)
                    && (joined.wall_at_end_id.as_ref() != Some(&wall.id)
                        || (joined.x_start == wall.x_start && joined.y_start == wall.y_start));
                let limit = 2.0 * wall.thickness.max(joined.thickness);
                if joined_at_end {
                    points[left_start] = limited_wall_intersection(
                        points[left_start],
                        points[left_start + 1],
                        joined_points[joined_left_end],
                        joined_points[joined_left_end - 1],
                        limit,
                    );
                    points[right_start] = limited_wall_intersection(
                        points[right_start],
                        points[right_start - 1],
                        joined_points[joined_right_end],
                        joined_points[joined_right_end + 1],
                        limit,
                    );
                } else if joined_at_start {
                    points[left_start] = limited_wall_intersection(
                        points[left_start],
                        points[left_start + 1],
                        joined_points[joined_right_start],
                        joined_points[joined_right_start - 1],
                        limit,
                    );
                    points[right_start] = limited_wall_intersection(
                        points[right_start],
                        points[right_start - 1],
                        joined_points[joined_left_start],
                        joined_points[joined_left_start + 1],
                        limit,
                    );
                }
            }
        }

        if let Some(joined) = wall
            .wall_at_end_id
            .as_ref()
            .and_then(|id| self.walls.iter().find(|candidate| &candidate.id == id))
        {
            let joined_points = joined.unjoined_points();
            if joined_points.len() >= 4 {
                let joined_left_start = 0;
                let joined_right_start = joined_points.len() - 1;
                let joined_left_end = joined_points.len() / 2 - 1;
                let joined_right_end = joined_points.len() / 2;
                let joined_at_start = joined.wall_at_start_id.as_ref() == Some(&wall.id)
                    && (joined.wall_at_end_id.as_ref() != Some(&wall.id)
                        || (joined.x_start == wall.x_end && joined.y_start == wall.y_end));
                let joined_at_end = joined.wall_at_end_id.as_ref() == Some(&wall.id)
                    && (joined.wall_at_start_id.as_ref() != Some(&wall.id)
                        || (joined.x_end == wall.x_end && joined.y_end == wall.y_end));
                let limit = 2.0 * wall.thickness.max(joined.thickness);
                if joined_at_start {
                    points[left_end] = limited_wall_intersection(
                        points[left_end],
                        points[left_end - 1],
                        joined_points[joined_left_start],
                        joined_points[joined_left_start + 1],
                        limit,
                    );
                    points[right_end] = limited_wall_intersection(
                        points[right_end],
                        points[right_end + 1],
                        joined_points[joined_right_start],
                        joined_points[joined_right_start - 1],
                        limit,
                    );
                } else if joined_at_end {
                    points[left_end] = limited_wall_intersection(
                        points[left_end],
                        points[left_end - 1],
                        joined_points[joined_right_end],
                        joined_points[joined_right_end + 1],
                        limit,
                    );
                    points[right_end] = limited_wall_intersection(
                        points[right_end],
                        points[right_end + 1],
                        joined_points[joined_left_end],
                        joined_points[joined_left_end - 1],
                        limit,
                    );
                }
            }
        }
        points
    }

    pub fn add_furniture_listener(
        &self,
        listener: impl FnMut(&CollectionEvent<HomePieceOfFurniture>) + 'static,
    ) -> ListenerId {
        self.furniture_change_support.add_listener(listener)
    }

    pub fn remove_furniture_listener(&self, listener: ListenerId) -> bool {
        self.furniture_change_support.remove_listener(listener)
    }

    pub fn add_selection_listener(
        &self,
        listener: impl FnMut(&SelectionEvent<ObjectId>) + 'static,
    ) -> ListenerId {
        self.selection_change_support.add_listener(listener)
    }

    pub fn remove_selection_listener(&self, listener: ListenerId) -> bool {
        self.selection_change_support.remove_listener(listener)
    }

    pub fn selected_item_ids(&self) -> &[ObjectId] {
        &self.selected_item_ids
    }

    /// Replaces selection even if it is equal to the previous list, as Java does.
    pub fn set_selected_items(&mut self, selected_items: Vec<ObjectId>) {
        let old_selected_items = std::mem::replace(&mut self.selected_item_ids, selected_items);
        self.selected_ids = self.selected_item_ids.iter().cloned().collect();
        self.selection_change_support
            .fire(Some(old_selected_items), self.selected_item_ids.clone());
    }

    pub fn deselect_item(&mut self, id: &ObjectId) {
        if let Some(index) = self
            .selected_item_ids
            .iter()
            .position(|selected_id| selected_id == id)
        {
            let mut selection = self.selected_item_ids.clone();
            selection.remove(index);
            self.set_selected_items(selection);
        }
    }

    /// Exact model-level insertion operation corresponding to
    /// `Home.addPieceOfFurniture(piece, index)`.
    pub fn add_piece_at(&mut self, mut piece: HomePieceOfFurniture, index: usize) {
        piece.level_id = self.selected_level_id.clone();
        self.furniture.insert(index, piece);
        self.furniture_change_support.fire(
            self.furniture[index].clone(),
            Some(index),
            CollectionEventType::Add,
        );
    }

    /// Removes a top-level furniture item and reports its pre-removal index.
    pub fn delete_piece(&mut self, id: &ObjectId) -> Option<HomePieceOfFurniture> {
        let index = self.furniture.iter().position(|piece| &piece.id == id)?;
        self.deselect_item(id);
        let mut piece = self.furniture.remove(index);
        piece.level_id = None;
        self.furniture_change_support
            .fire(piece.clone(), Some(index), CollectionEventType::Delete);
        Some(piece)
    }

    /// Compatibility convenience used by the initial UI shell. The Java model's
    /// exact primitive is [`Self::add_piece_at`]; controllers own modification and
    /// post-insert selection there.
    pub fn add_piece(&mut self, piece: HomePieceOfFurniture) {
        let id = piece.id.clone();
        let index = self.furniture.len();
        self.add_piece_at(piece, index);
        self.set_selected_items(vec![id]);
        self.modified = true;
    }

    pub fn delete_selected_furniture(&mut self) -> Vec<HomePieceOfFurniture> {
        let ids_to_remove = self
            .furniture
            .iter()
            .filter(|piece| self.selected_ids.contains(&piece.id))
            .map(|piece| piece.id.clone())
            .collect::<Vec<_>>();
        let removed = ids_to_remove
            .iter()
            .filter_map(|id| self.delete_piece(id))
            .collect::<Vec<_>>();
        if !removed.is_empty() {
            self.modified = true;
            self.selected_ids.clear();
            self.selected_item_ids.clear();
        }
        removed
    }

    pub fn sort_levels(&mut self) {
        self.levels.sort_by(|a, b| {
            a.elevation
                .total_cmp(&b.elevation)
                .then(a.elevation_index.cmp(&b.elevation_index))
        });
    }
}

fn limited_wall_intersection(
    point1: Vec2,
    point2: Vec2,
    point3: Vec2,
    point4: Vec2,
    limit: f32,
) -> Vec2 {
    let alpha1 = (point2.y - point1.y) / (point2.x - point1.x);
    let alpha2 = (point4.y - point3.y) / (point4.x - point3.x);
    if alpha1 == alpha2 {
        return point1;
    }
    let (mut x, mut y) = (point1.x, point1.y);
    if alpha1.abs() > 4_000.0 {
        if alpha2.abs() < 4_000.0 {
            x = point1.x;
            let beta2 = point4.y - alpha2 * point4.x;
            y = alpha2 * x + beta2;
        }
    } else if alpha2.abs() > 4_000.0 {
        if alpha1.abs() < 4_000.0 {
            x = point3.x;
            let beta1 = point2.y - alpha1 * point2.x;
            y = alpha1 * x + beta1;
        }
    } else {
        let same_signum = alpha1.signum() == alpha2.signum();
        let slope_ratio = if alpha1.abs() > alpha2.abs() {
            alpha1 / alpha2
        } else {
            alpha2 / alpha1
        };
        if (alpha1 - alpha2).abs() > 1.0e-5 && (!same_signum || slope_ratio > 1.004) {
            let beta1 = point2.y - alpha1 * point2.x;
            let beta2 = point4.y - alpha2 * point4.x;
            x = (beta2 - beta1) / (alpha1 - alpha2);
            y = alpha1 * x + beta1;
        }
    }
    let intersection = Vec2::new(x, y);
    if intersection.distance_squared(point1) < limit * limit {
        intersection
    } else {
        point1
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_close(a: f32, b: f32) {
        assert!((a - b).abs() < 0.0001, "{a} != {b}");
    }

    #[test]
    fn default_home_matches_java_invariants() {
        let home = Home::default();
        assert_eq!(home.version, 7_400);
        assert_eq!(home.wall_height, 250.0);
        assert!(home.furniture.is_empty());
        assert!(home.walls.is_empty());
        assert_eq!(home.top_camera.id, "camera-homeTopCamera");
        assert_eq!(home.top_camera.z, 1_010.0);
        assert_close(
            home.top_camera.field_of_view,
            std::f32::consts::PI * 63.0 / 180.0,
        );
        assert_eq!(home.observer_camera.id, "observerCamera-homeObserverCamera");
        assert_eq!(home.environment.id, "environment-homeEnvironment");
        assert_eq!(home.environment.sky_color, 0xCC_E4_FC);
        assert_eq!(home.environment.photo_width, 400);
        assert_eq!(home.environment.video_frame_rate, 25);
        assert_eq!(home.compass.id, "compass-homeCompass");
        assert!(home.print.is_none());
        assert_eq!(
            (home.compass.x, home.compass.y, home.compass.diameter),
            (-100.0, 50.0, 100.0)
        );
        assert_eq!(
            home.furniture_visible_property_names,
            ["NAME", "WIDTH", "DEPTH", "HEIGHT", "VISIBLE"]
        );
    }

    #[test]
    fn print_settings_preserve_all_levels_vs_ordered_subset() {
        let all_levels = HomePrint {
            paper_orientation: PaperOrientation::Portrait,
            paper_width: 595.0,
            paper_height: 842.0,
            paper_top_margin: 18.0,
            paper_left_margin: 18.0,
            paper_bottom_margin: 41.0,
            paper_right_margin: 18.0,
            furniture_printed: true,
            plan_printed: true,
            printed_level_ids: None,
            view_3d_printed: true,
            plan_scale: None,
            header_format: Some("My home".into()),
            footer_format: Some(String::new()),
        };
        let mut subset = all_levels.clone();
        subset.printed_level_ids = Some(vec!["level-2".into(), "level-1".into()]);

        assert_ne!(all_levels, subset);
        assert_eq!(
            subset.printed_level_ids.as_deref(),
            Some([ObjectId::from("level-2"), ObjectId::from("level-1")].as_slice())
        );
    }

    #[test]
    fn furniture_points_rotate_about_center() {
        let mut piece = HomePieceOfFurniture::new("sofa", "Sofa", 200.0, 100.0, 90.0);
        piece.x = 50.0;
        piece.y = 25.0;
        piece.angle = std::f32::consts::FRAC_PI_2;
        let points = piece.points();
        assert_close(points[0].x, 100.0);
        assert_close(points[0].y, -75.0);
        assert_close(points[2].x, 0.0);
        assert_close(points[2].y, 125.0);
    }

    #[test]
    fn furniture_points_use_transformed_plan_dimensions() {
        let mut piece = HomePieceOfFurniture::new("door", "Door", 20.0, 10.0, 200.0);
        piece.width_in_plan = Some(40.0);
        piece.depth_in_plan = Some(24.0);
        assert_eq!(
            piece.points(),
            [
                Vec2::new(-20.0, -12.0),
                Vec2::new(20.0, -12.0),
                Vec2::new(20.0, 12.0),
                Vec2::new(-20.0, 12.0),
            ]
        );
    }

    #[test]
    fn room_metrics_keep_java_point_order_semantics() {
        let room = Room {
            id: "room".into(),
            properties: BTreeMap::new(),
            points: vec![
                Vec2::new(0.0, 0.0),
                Vec2::new(0.0, 30.0),
                Vec2::new(40.0, 30.0),
                Vec2::new(40.0, 0.0),
            ],
            name: None,
            name_x_offset: 0.0,
            name_y_offset: 0.0,
            name_style: None,
            name_angle: 0.0,
            area_visible: true,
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
            ceiling_flat: true,
            level_id: None,
        };
        assert_close(room.signed_area(), 1_200.0);
        assert_close(room.area(), 1_200.0);
        assert_close(room.perimeter(), 140.0);
        assert!(!room.is_clockwise());
    }

    #[test]
    fn wall_plan_points_include_join_miters_and_curved_subdivision() {
        let wall = |id: &str, start: Vec2, end: Vec2| Wall {
            id: id.into(),
            properties: BTreeMap::new(),
            x_start: start.x,
            y_start: start.y,
            x_end: end.x,
            y_end: end.y,
            thickness: 10.0,
            height: Some(250.0),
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
        };
        let mut first = wall("first", Vec2::ZERO, Vec2::new(100.0, 0.0));
        let mut second = wall("second", Vec2::new(100.0, 0.0), Vec2::new(100.0, 100.0));
        first.wall_at_end_id = Some(second.id.clone());
        second.wall_at_start_id = Some(first.id.clone());
        let home = Home {
            walls: vec![first, second],
            ..Home::default()
        };
        let joined = home.wall_plan_points(&home.walls[0]);
        assert_eq!(joined.len(), 4);
        assert_close(joined[1].x, 105.0);
        assert_close(joined[1].y, -5.0);
        assert_close(joined[2].x, 95.0);
        assert_close(joined[2].y, 5.0);

        let mut curved = wall("curve", Vec2::ZERO, Vec2::new(200.0, 0.0));
        curved.arc_extent = Some(-0.7);
        let curved_home = Home {
            walls: vec![curved],
            ..Home::default()
        };
        let points = curved_home.wall_plan_points(&curved_home.walls[0]);
        assert!(points.len() > 8);
        assert_eq!(points, curved_home.wall_plan_points(&curved_home.walls[0]));
        let mut legacy_home = curved_home.clone();
        legacy_home.walls[0].symmetric = false;
        let legacy_points = legacy_home.wall_plan_points(&legacy_home.walls[0]);
        assert_ne!(points, legacy_points);
        assert_eq!(
            legacy_points,
            legacy_home.wall_plan_points(&legacy_home.walls[0])
        );
    }

    #[test]
    fn background_image_scale_matches_calibration_distance() {
        let image = BackgroundImage {
            image: ContentProperty("archive:plan.png".into()),
            scale_distance: 500.0,
            scale_distance_x_start: 10.0,
            scale_distance_y_start: 20.0,
            scale_distance_x_end: 310.0,
            scale_distance_y_end: 420.0,
            x_origin: 0.0,
            y_origin: 0.0,
            visible: true,
        };

        assert_close(image.scale(), 1.0);
    }

    #[test]
    fn adding_and_deleting_furniture_updates_selection_and_modified_state() {
        let mut home = Home::default();
        home.add_piece(HomePieceOfFurniture::new(
            "chair", "Chair", 45.0, 45.0, 90.0,
        ));
        assert!(home.modified);
        assert_eq!(home.selected_ids, BTreeSet::from([ObjectId::from("chair")]));
        assert_eq!(home.selected_item_ids(), &[ObjectId::from("chair")]);
        let removed = home.delete_selected_furniture();
        assert_eq!(removed.len(), 1);
        assert!(home.furniture.is_empty());
        assert!(home.selected_ids.is_empty());
    }

    #[test]
    fn levels_sort_by_elevation_then_index_like_java() {
        let mut home = Home {
            levels: vec![
                Level {
                    id: "b".into(),
                    properties: BTreeMap::new(),
                    name: "B".into(),
                    elevation: 0.0,
                    floor_thickness: 12.0,
                    height: 250.0,
                    elevation_index: 1,
                    background_image: None,
                    visible: true,
                    viewable: true,
                },
                Level {
                    id: "c".into(),
                    properties: BTreeMap::new(),
                    name: "C".into(),
                    elevation: 250.0,
                    floor_thickness: 12.0,
                    height: 250.0,
                    elevation_index: 0,
                    background_image: None,
                    visible: true,
                    viewable: true,
                },
                Level {
                    id: "a".into(),
                    properties: BTreeMap::new(),
                    name: "A".into(),
                    elevation: 0.0,
                    floor_thickness: 12.0,
                    height: 250.0,
                    elevation_index: 0,
                    background_image: None,
                    visible: true,
                    viewable: true,
                },
            ],
            ..Home::default()
        };
        home.sort_levels();
        assert_eq!(
            home.levels
                .iter()
                .map(|level| level.id.as_str())
                .collect::<Vec<_>>(),
            ["a", "b", "c"]
        );
    }

    #[test]
    fn clone_preserves_id_and_duplicate_generates_prefixed_uuid() {
        let piece = HomePieceOfFurniture::new("chair-legacy-id", "Chair", 45.0, 45.0, 90.0);
        let clone = piece.clone();
        let duplicate = piece.duplicate();

        assert_eq!(clone.id, piece.id);
        assert_ne!(duplicate.id, piece.id);
        let generated_uuid = duplicate
            .id
            .as_str()
            .strip_prefix("chair-")
            .expect("duplicate should keep the leading alphabetic ID prefix");
        assert!(Uuid::parse_str(generated_uuid).is_ok());
    }

    #[test]
    fn furniture_group_duplicate_refreshes_every_nested_identity() {
        let leaf = HomePieceOfFurniture::new("chair-child", "Chair", 45.0, 45.0, 90.0);
        let mut nested = HomePieceOfFurniture::new("group-nested", "Nested", 45.0, 45.0, 90.0);
        nested.kind = FurnitureKind::Group;
        nested.children.push(leaf);
        let mut root = HomePieceOfFurniture::new("group-root", "Root", 45.0, 45.0, 90.0);
        root.kind = FurnitureKind::Group;
        root.children.push(nested);

        let duplicate = root.duplicate();

        assert_ne!(duplicate.id, root.id);
        assert_ne!(duplicate.children[0].id, root.children[0].id);
        assert_ne!(
            duplicate.children[0].children[0].id,
            root.children[0].children[0].id
        );
        assert_eq!(duplicate.children[0].children[0].name, "Chair");
    }

    #[test]
    fn custom_properties_distinguish_strings_and_content() {
        let mut piece = HomePieceOfFurniture::new("desk", "Desk", 120.0, 60.0, 75.0);
        let string_event = piece
            .set_custom_property("vendorCode", Some(PropertyValue::from("A-42")))
            .expect("new property should fire an event");
        assert_eq!(string_event.source_id, ObjectId::from("desk"));
        assert_eq!(piece.string_property("vendorCode"), Some("A-42"));
        assert_eq!(piece.content_property("vendorCode"), None);

        let content = ContentProperty("archive:Textures/oak.png".into());
        piece.set_custom_property("surfaceMap", Some(PropertyValue::Content(content.clone())));
        assert_eq!(piece.content_property("surfaceMap"), Some(&content));
        assert!(piece.is_content_property("surfaceMap"));
        assert_eq!(piece.string_property("surfaceMap"), None);

        assert!(
            piece
                .set_custom_property("vendorCode", Some(PropertyValue::from("A-42")))
                .is_none()
        );
        let remove_event = piece
            .set_custom_property("vendorCode", None)
            .expect("removal should fire an event");
        assert_eq!(remove_event.old_value, Some(PropertyValue::from("A-42")));
        assert_eq!(remove_event.new_value, None);
    }

    #[test]
    fn quarantine_locator_uses_the_canonical_prefix() {
        assert_eq!(
            quarantined_asset_locator("chair"),
            "asset-licence-placeholder:chair"
        );
        assert!(is_quarantined_asset_locator(&quarantined_asset_locator(
            "chair"
        )));
    }

    #[test]
    fn furniture_events_report_exact_add_and_delete_indices_and_order() {
        let mut home = Home::default();
        let events = Rc::new(RefCell::new(Vec::new()));
        let listener_events = Rc::clone(&events);
        home.add_furniture_listener(move |event| {
            listener_events.borrow_mut().push((
                event.item.id.clone(),
                event.index,
                event.event_type,
            ));
        });

        home.add_piece_at(HomePieceOfFurniture::new("a", "A", 10.0, 10.0, 10.0), 0);
        home.add_piece_at(HomePieceOfFurniture::new("b", "B", 10.0, 10.0, 10.0), 0);
        home.delete_piece(&ObjectId::from("a"));

        assert_eq!(
            home.furniture
                .iter()
                .map(|piece| piece.id.as_str())
                .collect::<Vec<_>>(),
            ["b"]
        );
        assert_eq!(
            *events.borrow(),
            [
                (ObjectId::from("a"), Some(0), CollectionEventType::Add),
                (ObjectId::from("b"), Some(0), CollectionEventType::Add),
                (ObjectId::from("a"), Some(1), CollectionEventType::Delete),
            ]
        );
    }

    #[test]
    fn selection_events_preserve_order_and_old_selection() {
        let mut home = Home::default();
        let events = Rc::new(RefCell::new(Vec::new()));
        let listener_events = Rc::clone(&events);
        home.add_selection_listener(move |event| {
            listener_events.borrow_mut().push(event.clone());
        });

        home.set_selected_items(vec![ObjectId::from("b"), ObjectId::from("a")]);
        home.set_selected_items(vec![ObjectId::from("a")]);

        assert_eq!(home.selected_item_ids(), &[ObjectId::from("a")]);
        let events = events.borrow();
        assert_eq!(events.len(), 2);
        assert_eq!(events[0].old_selected_items, Some(Vec::new()));
        assert_eq!(
            events[0].selected_items,
            [ObjectId::from("b"), ObjectId::from("a")]
        );
        assert_eq!(
            events[1].old_selected_items,
            Some(vec![ObjectId::from("b"), ObjectId::from("a")])
        );
        assert_eq!(events[1].selected_items, [ObjectId::from("a")]);
    }

    #[test]
    fn collection_event_unknown_index_maps_to_java_minus_one() {
        let support = CollectionChangeSupport::new(EventSource::Named("group".into()));
        let java_indices = Rc::new(RefCell::new(Vec::new()));
        let listener_indices = Rc::clone(&java_indices);
        support.add_listener(move |event: &CollectionEvent<ObjectId>| {
            listener_indices.borrow_mut().push(event.java_index());
        });
        support.fire(ObjectId::from("nested"), None, CollectionEventType::Add);
        assert_eq!(*java_indices.borrow(), [-1]);
    }
}
