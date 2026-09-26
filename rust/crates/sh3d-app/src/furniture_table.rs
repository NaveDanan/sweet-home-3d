use sh3d_catalog::PreferenceLengthUnit;
use sh3d_command::ActionId;
use sh3d_core::{FurnitureKind, Home, HomePieceOfFurniture, ObjectId, PropertyValue};
use std::cmp::Ordering;
use std::collections::BTreeSet;
use std::hash::{Hash, Hasher};

pub const COLUMN_WIDTHS_VISUAL_PROPERTY: &str = "com.eteks.sweethome3d.SweetHome3D.ColumnWidths";
pub const EXPANDED_GROUPS_VISUAL_PROPERTY: &str =
    "com.eteks.sweethome3d.SweetHome3D.ExpandedGroups";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FurnitureProperty {
    CatalogId,
    Name,
    Description,
    Creator,
    License,
    Width,
    Depth,
    Height,
    X,
    Y,
    Elevation,
    Angle,
    Level,
    ModelSize,
    Color,
    Texture,
    Movable,
    DoorOrWindow,
    Visible,
    Price,
    ValueAddedTaxPercentage,
    ValueAddedTax,
    PriceValueAddedTaxIncluded,
}

impl FurnitureProperty {
    pub const ALL: [Self; 23] = [
        Self::CatalogId,
        Self::Name,
        Self::Description,
        Self::Creator,
        Self::License,
        Self::Width,
        Self::Depth,
        Self::Height,
        Self::X,
        Self::Y,
        Self::Elevation,
        Self::Angle,
        Self::Level,
        Self::ModelSize,
        Self::Color,
        Self::Texture,
        Self::Movable,
        Self::DoorOrWindow,
        Self::Visible,
        Self::Price,
        Self::ValueAddedTaxPercentage,
        Self::ValueAddedTax,
        Self::PriceValueAddedTaxIncluded,
    ];

    pub const fn java_name(self) -> &'static str {
        match self {
            Self::CatalogId => "CATALOG_ID",
            Self::Name => "NAME",
            Self::Description => "DESCRIPTION",
            Self::Creator => "CREATOR",
            Self::License => "LICENSE",
            Self::Width => "WIDTH",
            Self::Depth => "DEPTH",
            Self::Height => "HEIGHT",
            Self::X => "X",
            Self::Y => "Y",
            Self::Elevation => "ELEVATION",
            Self::Angle => "ANGLE",
            Self::Level => "LEVEL",
            Self::ModelSize => "MODEL_SIZE",
            Self::Color => "COLOR",
            Self::Texture => "TEXTURE",
            Self::Movable => "MOVABLE",
            Self::DoorOrWindow => "DOOR_OR_WINDOW",
            Self::Visible => "VISIBLE",
            Self::Price => "PRICE",
            Self::ValueAddedTaxPercentage => "VALUE_ADDED_TAX_PERCENTAGE",
            Self::ValueAddedTax => "VALUE_ADDED_TAX",
            Self::PriceValueAddedTaxIncluded => "PRICE_VALUE_ADDED_TAX_INCLUDED",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::CatalogId => "Reference",
            Self::Name => "Name",
            Self::Description => "Description",
            Self::Creator => "Creator",
            Self::License => "License",
            Self::Width => "Width",
            Self::Depth => "Depth",
            Self::Height => "Height",
            Self::X => "Abscissa",
            Self::Y => "Ordinate",
            Self::Elevation => "Elevation",
            Self::Angle => "Angle",
            Self::Level => "Level",
            Self::ModelSize => "Model size",
            Self::Color => "Color",
            Self::Texture => "Texture",
            Self::Movable => "Movable",
            Self::DoorOrWindow => "Door/Window",
            Self::Visible => "Visible",
            Self::Price => "Price",
            Self::ValueAddedTaxPercentage => "VAT %",
            Self::ValueAddedTax => "VAT",
            Self::PriceValueAddedTaxIncluded => "Price VAT included",
        }
    }

    pub const fn default_width(self) -> f32 {
        match self {
            Self::CatalogId | Self::Name => 120.0,
            Self::Description | Self::Creator => 80.0,
            Self::License | Self::Level => 70.0,
            // Wide enough for the unit-suffixed header (`Width (mm)`).
            Self::Width | Self::Depth | Self::Height | Self::X | Self::Y | Self::Elevation => 64.0,
            Self::ModelSize => 50.0,
            Self::Angle => 35.0,
            Self::Color | Self::Texture => 30.0,
            Self::Movable | Self::DoorOrWindow | Self::Visible => 20.0,
            Self::Price
            | Self::ValueAddedTaxPercentage
            | Self::ValueAddedTax
            | Self::PriceValueAddedTaxIncluded => 70.0,
        }
    }

    pub fn from_java_name(name: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|property| property.java_name() == name)
    }
}

pub fn sort_action_property(id: ActionId) -> Option<FurnitureProperty> {
    Some(match id {
        ActionId::SORT_HOME_FURNITURE_BY_CATALOG_ID => FurnitureProperty::CatalogId,
        ActionId::SORT_HOME_FURNITURE_BY_NAME => FurnitureProperty::Name,
        ActionId::SORT_HOME_FURNITURE_BY_DESCRIPTION => FurnitureProperty::Description,
        ActionId::SORT_HOME_FURNITURE_BY_CREATOR => FurnitureProperty::Creator,
        ActionId::SORT_HOME_FURNITURE_BY_LICENSE => FurnitureProperty::License,
        ActionId::SORT_HOME_FURNITURE_BY_WIDTH => FurnitureProperty::Width,
        ActionId::SORT_HOME_FURNITURE_BY_DEPTH => FurnitureProperty::Depth,
        ActionId::SORT_HOME_FURNITURE_BY_HEIGHT => FurnitureProperty::Height,
        ActionId::SORT_HOME_FURNITURE_BY_X => FurnitureProperty::X,
        ActionId::SORT_HOME_FURNITURE_BY_Y => FurnitureProperty::Y,
        ActionId::SORT_HOME_FURNITURE_BY_ELEVATION => FurnitureProperty::Elevation,
        ActionId::SORT_HOME_FURNITURE_BY_ANGLE => FurnitureProperty::Angle,
        ActionId::SORT_HOME_FURNITURE_BY_LEVEL => FurnitureProperty::Level,
        ActionId::SORT_HOME_FURNITURE_BY_MODEL_SIZE => FurnitureProperty::ModelSize,
        ActionId::SORT_HOME_FURNITURE_BY_COLOR => FurnitureProperty::Color,
        ActionId::SORT_HOME_FURNITURE_BY_TEXTURE => FurnitureProperty::Texture,
        ActionId::SORT_HOME_FURNITURE_BY_MOVABILITY => FurnitureProperty::Movable,
        ActionId::SORT_HOME_FURNITURE_BY_TYPE => FurnitureProperty::DoorOrWindow,
        ActionId::SORT_HOME_FURNITURE_BY_VISIBILITY => FurnitureProperty::Visible,
        ActionId::SORT_HOME_FURNITURE_BY_PRICE => FurnitureProperty::Price,
        ActionId::SORT_HOME_FURNITURE_BY_VALUE_ADDED_TAX_PERCENTAGE => {
            FurnitureProperty::ValueAddedTaxPercentage
        }
        ActionId::SORT_HOME_FURNITURE_BY_VALUE_ADDED_TAX => FurnitureProperty::ValueAddedTax,
        ActionId::SORT_HOME_FURNITURE_BY_PRICE_VALUE_ADDED_TAX_INCLUDED => {
            FurnitureProperty::PriceValueAddedTaxIncluded
        }
        _ => return None,
    })
}

pub fn display_action_property(id: ActionId) -> Option<FurnitureProperty> {
    Some(match id {
        ActionId::DISPLAY_HOME_FURNITURE_CATALOG_ID => FurnitureProperty::CatalogId,
        ActionId::DISPLAY_HOME_FURNITURE_NAME => FurnitureProperty::Name,
        ActionId::DISPLAY_HOME_FURNITURE_DESCRIPTION => FurnitureProperty::Description,
        ActionId::DISPLAY_HOME_FURNITURE_CREATOR => FurnitureProperty::Creator,
        ActionId::DISPLAY_HOME_FURNITURE_LICENSE => FurnitureProperty::License,
        ActionId::DISPLAY_HOME_FURNITURE_WIDTH => FurnitureProperty::Width,
        ActionId::DISPLAY_HOME_FURNITURE_DEPTH => FurnitureProperty::Depth,
        ActionId::DISPLAY_HOME_FURNITURE_HEIGHT => FurnitureProperty::Height,
        ActionId::DISPLAY_HOME_FURNITURE_X => FurnitureProperty::X,
        ActionId::DISPLAY_HOME_FURNITURE_Y => FurnitureProperty::Y,
        ActionId::DISPLAY_HOME_FURNITURE_ELEVATION => FurnitureProperty::Elevation,
        ActionId::DISPLAY_HOME_FURNITURE_ANGLE => FurnitureProperty::Angle,
        ActionId::DISPLAY_HOME_FURNITURE_LEVEL => FurnitureProperty::Level,
        ActionId::DISPLAY_HOME_FURNITURE_MODEL_SIZE => FurnitureProperty::ModelSize,
        ActionId::DISPLAY_HOME_FURNITURE_COLOR => FurnitureProperty::Color,
        ActionId::DISPLAY_HOME_FURNITURE_TEXTURE => FurnitureProperty::Texture,
        ActionId::DISPLAY_HOME_FURNITURE_MOVABLE => FurnitureProperty::Movable,
        ActionId::DISPLAY_HOME_FURNITURE_DOOR_OR_WINDOW => FurnitureProperty::DoorOrWindow,
        ActionId::DISPLAY_HOME_FURNITURE_VISIBLE => FurnitureProperty::Visible,
        ActionId::DISPLAY_HOME_FURNITURE_PRICE => FurnitureProperty::Price,
        ActionId::DISPLAY_HOME_FURNITURE_VALUE_ADDED_TAX_PERCENTAGE => {
            FurnitureProperty::ValueAddedTaxPercentage
        }
        ActionId::DISPLAY_HOME_FURNITURE_VALUE_ADDED_TAX => FurnitureProperty::ValueAddedTax,
        ActionId::DISPLAY_HOME_FURNITURE_PRICE_VALUE_ADDED_TAX_INCLUDED => {
            FurnitureProperty::PriceValueAddedTaxIncluded
        }
        _ => return None,
    })
}

pub fn sort_action(property: FurnitureProperty) -> ActionId {
    match property {
        FurnitureProperty::CatalogId => ActionId::SORT_HOME_FURNITURE_BY_CATALOG_ID,
        FurnitureProperty::Name => ActionId::SORT_HOME_FURNITURE_BY_NAME,
        FurnitureProperty::Description => ActionId::SORT_HOME_FURNITURE_BY_DESCRIPTION,
        FurnitureProperty::Creator => ActionId::SORT_HOME_FURNITURE_BY_CREATOR,
        FurnitureProperty::License => ActionId::SORT_HOME_FURNITURE_BY_LICENSE,
        FurnitureProperty::Width => ActionId::SORT_HOME_FURNITURE_BY_WIDTH,
        FurnitureProperty::Depth => ActionId::SORT_HOME_FURNITURE_BY_DEPTH,
        FurnitureProperty::Height => ActionId::SORT_HOME_FURNITURE_BY_HEIGHT,
        FurnitureProperty::X => ActionId::SORT_HOME_FURNITURE_BY_X,
        FurnitureProperty::Y => ActionId::SORT_HOME_FURNITURE_BY_Y,
        FurnitureProperty::Elevation => ActionId::SORT_HOME_FURNITURE_BY_ELEVATION,
        FurnitureProperty::Angle => ActionId::SORT_HOME_FURNITURE_BY_ANGLE,
        FurnitureProperty::Level => ActionId::SORT_HOME_FURNITURE_BY_LEVEL,
        FurnitureProperty::ModelSize => ActionId::SORT_HOME_FURNITURE_BY_MODEL_SIZE,
        FurnitureProperty::Color => ActionId::SORT_HOME_FURNITURE_BY_COLOR,
        FurnitureProperty::Texture => ActionId::SORT_HOME_FURNITURE_BY_TEXTURE,
        FurnitureProperty::Movable => ActionId::SORT_HOME_FURNITURE_BY_MOVABILITY,
        FurnitureProperty::DoorOrWindow => ActionId::SORT_HOME_FURNITURE_BY_TYPE,
        FurnitureProperty::Visible => ActionId::SORT_HOME_FURNITURE_BY_VISIBILITY,
        FurnitureProperty::Price => ActionId::SORT_HOME_FURNITURE_BY_PRICE,
        FurnitureProperty::ValueAddedTaxPercentage => {
            ActionId::SORT_HOME_FURNITURE_BY_VALUE_ADDED_TAX_PERCENTAGE
        }
        FurnitureProperty::ValueAddedTax => ActionId::SORT_HOME_FURNITURE_BY_VALUE_ADDED_TAX,
        FurnitureProperty::PriceValueAddedTaxIncluded => {
            ActionId::SORT_HOME_FURNITURE_BY_PRICE_VALUE_ADDED_TAX_INCLUDED
        }
    }
}

pub fn display_action(property: FurnitureProperty) -> ActionId {
    match property {
        FurnitureProperty::CatalogId => ActionId::DISPLAY_HOME_FURNITURE_CATALOG_ID,
        FurnitureProperty::Name => ActionId::DISPLAY_HOME_FURNITURE_NAME,
        FurnitureProperty::Description => ActionId::DISPLAY_HOME_FURNITURE_DESCRIPTION,
        FurnitureProperty::Creator => ActionId::DISPLAY_HOME_FURNITURE_CREATOR,
        FurnitureProperty::License => ActionId::DISPLAY_HOME_FURNITURE_LICENSE,
        FurnitureProperty::Width => ActionId::DISPLAY_HOME_FURNITURE_WIDTH,
        FurnitureProperty::Depth => ActionId::DISPLAY_HOME_FURNITURE_DEPTH,
        FurnitureProperty::Height => ActionId::DISPLAY_HOME_FURNITURE_HEIGHT,
        FurnitureProperty::X => ActionId::DISPLAY_HOME_FURNITURE_X,
        FurnitureProperty::Y => ActionId::DISPLAY_HOME_FURNITURE_Y,
        FurnitureProperty::Elevation => ActionId::DISPLAY_HOME_FURNITURE_ELEVATION,
        FurnitureProperty::Angle => ActionId::DISPLAY_HOME_FURNITURE_ANGLE,
        FurnitureProperty::Level => ActionId::DISPLAY_HOME_FURNITURE_LEVEL,
        FurnitureProperty::ModelSize => ActionId::DISPLAY_HOME_FURNITURE_MODEL_SIZE,
        FurnitureProperty::Color => ActionId::DISPLAY_HOME_FURNITURE_COLOR,
        FurnitureProperty::Texture => ActionId::DISPLAY_HOME_FURNITURE_TEXTURE,
        FurnitureProperty::Movable => ActionId::DISPLAY_HOME_FURNITURE_MOVABLE,
        FurnitureProperty::DoorOrWindow => ActionId::DISPLAY_HOME_FURNITURE_DOOR_OR_WINDOW,
        FurnitureProperty::Visible => ActionId::DISPLAY_HOME_FURNITURE_VISIBLE,
        FurnitureProperty::Price => ActionId::DISPLAY_HOME_FURNITURE_PRICE,
        FurnitureProperty::ValueAddedTaxPercentage => {
            ActionId::DISPLAY_HOME_FURNITURE_VALUE_ADDED_TAX_PERCENTAGE
        }
        FurnitureProperty::ValueAddedTax => ActionId::DISPLAY_HOME_FURNITURE_VALUE_ADDED_TAX,
        FurnitureProperty::PriceValueAddedTaxIncluded => {
            ActionId::DISPLAY_HOME_FURNITURE_PRICE_VALUE_ADDED_TAX_INCLUDED
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FurnitureRow {
    pub id: ObjectId,
    pub depth: usize,
    pub ancestor_group_ids: Vec<ObjectId>,
    pub group: bool,
}

pub fn visible_properties(home: &Home) -> Vec<FurnitureProperty> {
    let mut properties = home
        .furniture_visible_property_names
        .iter()
        .filter_map(|name| FurnitureProperty::from_java_name(name))
        .collect::<Vec<_>>();
    if properties.is_empty() {
        properties.push(FurnitureProperty::Name);
    }
    properties
}

pub fn column_widths(home: &Home, properties: &[FurnitureProperty], _available: f32) -> Vec<f32> {
    if let Some(widths) = home
        .properties
        .get(COLUMN_WIDTHS_VISUAL_PROPERTY)
        .and_then(|value| parse_widths(value, properties.len()))
    {
        return widths;
    }
    properties
        .iter()
        .map(|property| property.default_width())
        .collect()
}

fn parse_widths(value: &str, count: usize) -> Option<Vec<f32>> {
    let widths = value
        .split(',')
        .map(|width| width.parse::<f32>().ok())
        .collect::<Option<Vec<_>>>()?;
    (widths.len() == count
        && widths
            .iter()
            .all(|width| width.is_finite() && *width >= 8.0))
    .then_some(widths)
}

pub fn rows(home: &Home, expanded_groups: &BTreeSet<ObjectId>) -> Vec<FurnitureRow> {
    let mut rows = Vec::new();
    append_rows(home, &home.furniture, expanded_groups, 0, &[], &mut rows);
    rows
}

pub fn row_order_signature(home: &Home) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    home.furniture_sorted_property_name.hash(&mut hasher);
    home.furniture_descending_sorted.hash(&mut hasher);
    for level in &home.levels {
        level.id.hash(&mut hasher);
        level.name.hash(&mut hasher);
        level.viewable.hash(&mut hasher);
        level.elevation.to_bits().hash(&mut hasher);
        level.elevation_index.hash(&mut hasher);
    }
    hash_piece_order(
        &home.furniture,
        home.furniture_sorted_property_name.as_deref(),
        &mut hasher,
    );
    hasher.finish()
}

fn hash_piece_order(
    furniture: &[HomePieceOfFurniture],
    property_name: Option<&str>,
    hasher: &mut impl Hasher,
) {
    for piece in furniture {
        piece.id.hash(hasher);
        piece.level_id.hash(hasher);
        matches!(piece.kind, FurnitureKind::Group).hash(hasher);
        if let Some(property_name) = property_name {
            hash_sorted_value(piece, property_name, hasher);
        }
        hash_piece_order(&piece.children, property_name, hasher);
    }
}

fn hash_sorted_value(piece: &HomePieceOfFurniture, property_name: &str, hasher: &mut impl Hasher) {
    let Some(property) = FurnitureProperty::from_java_name(property_name) else {
        additional_property_value(piece, property_name).hash(hasher);
        return;
    };
    match property {
        FurnitureProperty::CatalogId => piece.catalog_id.hash(hasher),
        FurnitureProperty::Name => piece.name.hash(hasher),
        FurnitureProperty::Description => piece.description.hash(hasher),
        FurnitureProperty::Creator => piece.creator.hash(hasher),
        FurnitureProperty::License => piece.license.hash(hasher),
        FurnitureProperty::Width => piece.width.to_bits().hash(hasher),
        FurnitureProperty::Depth => piece.depth.to_bits().hash(hasher),
        FurnitureProperty::Height => piece.height.to_bits().hash(hasher),
        FurnitureProperty::X => piece.x.to_bits().hash(hasher),
        FurnitureProperty::Y => piece.y.to_bits().hash(hasher),
        FurnitureProperty::Elevation => piece.elevation.to_bits().hash(hasher),
        FurnitureProperty::Angle => piece.angle.to_bits().hash(hasher),
        FurnitureProperty::Level => piece.level_id.hash(hasher),
        FurnitureProperty::ModelSize => comparable_model_size(piece).hash(hasher),
        FurnitureProperty::Color => piece.color.hash(hasher),
        FurnitureProperty::Texture => piece
            .texture
            .as_ref()
            .map(|texture| texture.name.as_str())
            .hash(hasher),
        FurnitureProperty::Movable => piece.movable.hash(hasher),
        FurnitureProperty::DoorOrWindow => piece.door_or_window.hash(hasher),
        FurnitureProperty::Visible => piece.visible.hash(hasher),
        FurnitureProperty::Price => piece.price.hash(hasher),
        FurnitureProperty::ValueAddedTaxPercentage => piece.value_added_tax_percentage.hash(hasher),
        FurnitureProperty::ValueAddedTax | FurnitureProperty::PriceValueAddedTaxIncluded => {
            piece.price.hash(hasher);
            piece.value_added_tax_percentage.hash(hasher);
        }
    }
}

fn append_rows(
    home: &Home,
    furniture: &[HomePieceOfFurniture],
    expanded_groups: &BTreeSet<ObjectId>,
    depth: usize,
    ancestors: &[ObjectId],
    rows: &mut Vec<FurnitureRow>,
) {
    let mut sorted = furniture
        .iter()
        .filter(|piece| piece_level_viewable(home, piece))
        .collect::<Vec<_>>();
    if let Some(property_name) = home.furniture_sorted_property_name.as_deref() {
        sorted.sort_by(|left, right| {
            let order = compare_piece(home, left, right, property_name);
            if home.furniture_descending_sorted {
                order.reverse()
            } else {
                order
            }
        });
    }
    for piece in sorted {
        let group = matches!(piece.kind, FurnitureKind::Group);
        rows.push(FurnitureRow {
            id: piece.id.clone(),
            depth,
            ancestor_group_ids: ancestors.to_vec(),
            group,
        });
        if group && expanded_groups.contains(&piece.id) {
            let mut child_ancestors = ancestors.to_vec();
            child_ancestors.push(piece.id.clone());
            append_rows(
                home,
                &piece.children,
                expanded_groups,
                depth + 1,
                &child_ancestors,
                rows,
            );
        }
    }
}

pub fn restored_expanded_groups(home: &Home) -> BTreeSet<ObjectId> {
    if !home
        .furniture_visible_property_names
        .iter()
        .any(|name| name == FurnitureProperty::Name.java_name())
    {
        return BTreeSet::new();
    }
    let requested = home
        .properties
        .get(EXPANDED_GROUPS_VISUAL_PROPERTY)
        .map(|value| {
            value
                .split(',')
                .filter_map(|row| row.parse::<usize>().ok())
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let mut expanded = BTreeSet::new();
    for index in requested {
        let current = rows(home, &expanded);
        if let Some(row) = current.get(index)
            && row.group
        {
            expanded.insert(row.id.clone());
        }
    }
    expanded
}

pub fn expand_paths_to_selection(home: &Home, expanded: &mut BTreeSet<ObjectId>) {
    let selected = home
        .selected_item_ids()
        .iter()
        .cloned()
        .collect::<BTreeSet<_>>();
    expand_selected_paths(&home.furniture, &selected, &mut Vec::new(), expanded);
}

fn expand_selected_paths(
    furniture: &[HomePieceOfFurniture],
    selected: &BTreeSet<ObjectId>,
    ancestors: &mut Vec<ObjectId>,
    expanded: &mut BTreeSet<ObjectId>,
) {
    for piece in furniture {
        if selected.contains(&piece.id) {
            expanded.extend(ancestors.iter().cloned());
        }
        if matches!(piece.kind, FurnitureKind::Group) {
            ancestors.push(piece.id.clone());
            expand_selected_paths(&piece.children, selected, ancestors, expanded);
            ancestors.pop();
        }
    }
}

pub fn expanded_rows_property(home: &Home, expanded: &BTreeSet<ObjectId>) -> String {
    rows(home, expanded)
        .iter()
        .enumerate()
        .filter(|(_, row)| row.group && expanded.contains(&row.id))
        .map(|(index, _)| index.to_string())
        .collect::<Vec<_>>()
        .join(",")
}

pub fn find_piece<'a>(
    furniture: &'a [HomePieceOfFurniture],
    id: &ObjectId,
) -> Option<&'a HomePieceOfFurniture> {
    for piece in furniture {
        if &piece.id == id {
            return Some(piece);
        }
        if let Some(found) = find_piece(&piece.children, id) {
            return Some(found);
        }
    }
    None
}

pub fn cell_text(
    home: &Home,
    piece: &HomePieceOfFurniture,
    property: FurnitureProperty,
    unit: PreferenceLengthUnit,
) -> String {
    match property {
        FurnitureProperty::CatalogId => piece.catalog_id.clone().unwrap_or_default(),
        FurnitureProperty::Name => piece.name.clone(),
        FurnitureProperty::Description => piece.description.clone().unwrap_or_default(),
        FurnitureProperty::Creator => piece.creator.clone().unwrap_or_default(),
        FurnitureProperty::License => piece.license.clone().unwrap_or_default(),
        FurnitureProperty::Width => format_length(unit, piece.width),
        FurnitureProperty::Depth => format_length(unit, piece.depth),
        FurnitureProperty::Height => format_length(unit, piece.height),
        FurnitureProperty::X => format_length(unit, piece.x),
        FurnitureProperty::Y => format_length(unit, piece.y),
        FurnitureProperty::Elevation => format_length(unit, piece.elevation),
        FurnitureProperty::Angle => format!("{:.0}°", piece.angle.to_degrees()),
        FurnitureProperty::Level => piece
            .level_id
            .as_ref()
            .and_then(|id| home.levels.iter().find(|level| &level.id == id))
            .map(|level| level.name.clone())
            .unwrap_or_default(),
        FurnitureProperty::ModelSize => comparable_model_size(piece)
            .map(format_model_size)
            .unwrap_or_default(),
        FurnitureProperty::Color => piece
            .color
            .map(|color| format!("#{:06x}", color & 0x00ff_ffff))
            .unwrap_or_default(),
        FurnitureProperty::Texture => piece
            .texture
            .as_ref()
            .map(|texture| texture.name.clone())
            .unwrap_or_default(),
        FurnitureProperty::Movable => piece.movable.to_string(),
        FurnitureProperty::DoorOrWindow => piece.door_or_window.to_string(),
        FurnitureProperty::Visible => piece.visible.to_string(),
        FurnitureProperty::Price => piece.price.clone().unwrap_or_default(),
        FurnitureProperty::ValueAddedTaxPercentage => piece
            .value_added_tax_percentage
            .as_deref()
            .and_then(parse_decimal)
            .map(|value| format!("{:.2}%", value * 100.0))
            .unwrap_or_default(),
        FurnitureProperty::ValueAddedTax => value_added_tax(piece)
            .map(format_decimal)
            .unwrap_or_default(),
        FurnitureProperty::PriceValueAddedTaxIncluded => price_tax_included(piece)
            .map(format_decimal)
            .unwrap_or_default(),
    }
}

pub fn is_boolean_property(property: FurnitureProperty) -> bool {
    matches!(
        property,
        FurnitureProperty::Movable | FurnitureProperty::DoorOrWindow | FurnitureProperty::Visible
    )
}

pub fn boolean_value(piece: &HomePieceOfFurniture, property: FurnitureProperty) -> bool {
    match property {
        FurnitureProperty::Movable => piece.movable,
        FurnitureProperty::DoorOrWindow => piece.door_or_window,
        FurnitureProperty::Visible => piece.visible,
        _ => false,
    }
}

/// Formats a centimeter value with the home's preferred length unit, mirroring
/// Java's `FurnitureTable` cells, which render every length through
/// `preferences.getLengthUnit().getFormat()` (no unit suffix) rather than a
/// fixed system. Metric units keep the same minimum/maximum fraction digits
/// Java's `DecimalFormat` patterns use, and both inch variants fall through to
/// the foot/inch fraction rendering.
pub fn format_length(unit: PreferenceLengthUnit, centimeters: f32) -> String {
    let value = f64::from(centimeters);
    let (scaled, min_fraction, max_fraction) = match unit {
        PreferenceLengthUnit::Millimeter => (value * 10.0, 0, 0),
        PreferenceLengthUnit::Centimeter => (value, 0, 1),
        PreferenceLengthUnit::Meter => (value / 100.0, 2, 3),
        PreferenceLengthUnit::InchDecimals => (value / 2.54, 0, 3),
        PreferenceLengthUnit::FootDecimals => (value / 30.48, 0, 3),
        PreferenceLengthUnit::Inch | PreferenceLengthUnit::InchFraction => {
            return format_inch_length(centimeters, unit == PreferenceLengthUnit::Inch);
        }
    };
    format_fixed(scaled, min_fraction, max_fraction)
}

/// The short suffix shown next to length column headers, matching the unit
/// names Java appends through `LengthUnit#getName()`.
pub fn unit_suffix(unit: PreferenceLengthUnit) -> &'static str {
    match unit {
        PreferenceLengthUnit::Millimeter => "mm",
        PreferenceLengthUnit::Centimeter => "cm",
        PreferenceLengthUnit::Meter => "m",
        PreferenceLengthUnit::Inch | PreferenceLengthUnit::InchFraction => "\"",
        PreferenceLengthUnit::InchDecimals => "in",
        PreferenceLengthUnit::FootDecimals => "ft",
    }
}

fn format_fixed(value: f64, min_fraction: usize, max_fraction: usize) -> String {
    let mut text = format!("{value:.max_fraction$}");
    if max_fraction > min_fraction {
        while text.contains('.')
            && text.ends_with('0')
            && text
                .split('.')
                .nth(1)
                .is_some_and(|fraction| fraction.len() > min_fraction)
        {
            text.pop();
        }
        if text.ends_with('.') {
            text.pop();
        }
    }
    if text.starts_with('-') && text[1..].chars().all(|digit| digit == '0' || digit == '.') {
        text.remove(0);
    }
    text
}

fn format_inch_length(centimeters: f32, foot_inch: bool) -> String {
    let eighths = (f64::from(centimeters) / 2.54 * 8.0).round() as i64;
    let sign = if eighths < 0 { "-" } else { "" };
    let eighths = eighths.abs();
    let fraction = ["", "⅛", "¼", "⅜", "½", "⅝", "¾", "⅞"][(eighths % 8) as usize];
    if foot_inch {
        let feet = eighths / 96;
        let inches = (eighths % 96) / 8;
        if feet > 0 {
            format!("{sign}{feet}'{inches}{fraction}\"")
        } else {
            format!("{sign}{inches}{fraction}\"")
        }
    } else {
        format!("{sign}{}{fraction}\"", eighths / 8)
    }
}

fn piece_level_viewable(home: &Home, piece: &HomePieceOfFurniture) -> bool {
    piece.level_id.as_ref().is_none_or(|id| {
        home.levels
            .iter()
            .find(|level| &level.id == id)
            .is_none_or(|level| level.viewable)
    })
}

fn compare_piece(
    home: &Home,
    left: &HomePieceOfFurniture,
    right: &HomePieceOfFurniture,
    property_name: &str,
) -> Ordering {
    let Some(property) = FurnitureProperty::from_java_name(property_name) else {
        return compare_additional_property(left, right, property_name);
    };
    match property {
        FurnitureProperty::CatalogId => {
            compare_optional_text(left.catalog_id.as_deref(), right.catalog_id.as_deref())
        }
        FurnitureProperty::Name => compare_text(&left.name, &right.name),
        FurnitureProperty::Description => {
            compare_optional_text(left.description.as_deref(), right.description.as_deref())
        }
        FurnitureProperty::Creator => {
            compare_optional_text(left.creator.as_deref(), right.creator.as_deref())
        }
        FurnitureProperty::License => {
            compare_optional_text(left.license.as_deref(), right.license.as_deref())
        }
        FurnitureProperty::Width => left.width.total_cmp(&right.width),
        FurnitureProperty::Depth => left.depth.total_cmp(&right.depth),
        FurnitureProperty::Height => left.height.total_cmp(&right.height),
        FurnitureProperty::X => left.x.total_cmp(&right.x),
        FurnitureProperty::Y => left.y.total_cmp(&right.y),
        FurnitureProperty::Elevation => left.elevation.total_cmp(&right.elevation),
        FurnitureProperty::Angle => left.angle.total_cmp(&right.angle),
        FurnitureProperty::Level => compare_levels(home, left, right),
        FurnitureProperty::ModelSize => {
            comparable_model_size(left).cmp(&comparable_model_size(right))
        }
        FurnitureProperty::Color => left
            .color
            .map(|color| color as i32)
            .cmp(&right.color.map(|color| color as i32)),
        FurnitureProperty::Texture => compare_optional_text(
            left.texture.as_ref().map(|texture| texture.name.as_str()),
            right.texture.as_ref().map(|texture| texture.name.as_str()),
        ),
        FurnitureProperty::Movable => compare_java_boolean(left.movable, right.movable),
        FurnitureProperty::DoorOrWindow => {
            compare_java_boolean(left.door_or_window, right.door_or_window)
        }
        FurnitureProperty::Visible => compare_java_boolean(left.visible, right.visible),
        FurnitureProperty::Price => {
            compare_optional_decimal(left.price.as_deref(), right.price.as_deref())
        }
        FurnitureProperty::ValueAddedTaxPercentage => compare_optional_decimal(
            left.value_added_tax_percentage.as_deref(),
            right.value_added_tax_percentage.as_deref(),
        ),
        FurnitureProperty::ValueAddedTax => {
            compare_optional_number(value_added_tax(left), value_added_tax(right))
        }
        FurnitureProperty::PriceValueAddedTaxIncluded => {
            compare_optional_number(price_tax_included(left), price_tax_included(right))
        }
    }
}

fn compare_additional_property(
    left: &HomePieceOfFurniture,
    right: &HomePieceOfFurniture,
    property_name: &str,
) -> Ordering {
    let left_value = additional_property_value(left, property_name);
    let right_value = additional_property_value(right, property_name);
    match (left_value, right_value) {
        (None, None) => compare_text(&left.name, &right.name),
        (None, Some(_)) => Ordering::Less,
        (Some(_), None) => Ordering::Greater,
        (Some(left_value), Some(right_value)) => {
            let order = match (parse_decimal(left_value), parse_decimal(right_value)) {
                (Some(left), Some(right)) => left.total_cmp(&right),
                _ => compare_text(left_value, right_value),
            };
            order.then_with(|| compare_text(&left.name, &right.name))
        }
    }
}

fn additional_property_value<'a>(
    piece: &'a HomePieceOfFurniture,
    property_name: &str,
) -> Option<&'a str> {
    piece
        .properties
        .get(property_name)
        .map(|value| match value {
            PropertyValue::String(value) => value.as_str(),
            PropertyValue::Content(_) => piece.name.as_str(),
        })
}

fn compare_text(left: &str, right: &str) -> Ordering {
    left.to_lowercase()
        .cmp(&right.to_lowercase())
        .then_with(|| left.cmp(right))
}

fn compare_optional_text(left: Option<&str>, right: Option<&str>) -> Ordering {
    match (left, right) {
        (None, None) => Ordering::Equal,
        (None, Some(_)) => Ordering::Less,
        (Some(_), None) => Ordering::Greater,
        (Some(left), Some(right)) => compare_text(left, right),
    }
}

fn compare_java_boolean(left: bool, right: bool) -> Ordering {
    match (left, right) {
        (true, false) => Ordering::Less,
        (false, true) => Ordering::Greater,
        _ => Ordering::Equal,
    }
}

fn compare_optional_decimal(left: Option<&str>, right: Option<&str>) -> Ordering {
    compare_optional_number(left.and_then(parse_decimal), right.and_then(parse_decimal))
}

fn compare_optional_number(left: Option<f64>, right: Option<f64>) -> Ordering {
    match (left, right) {
        (None, None) => Ordering::Equal,
        (None, Some(_)) => Ordering::Less,
        (Some(_), None) => Ordering::Greater,
        (Some(left), Some(right)) => left.total_cmp(&right),
    }
}

fn compare_levels(
    home: &Home,
    left: &HomePieceOfFurniture,
    right: &HomePieceOfFurniture,
) -> Ordering {
    let level = |piece: &HomePieceOfFurniture| {
        piece
            .level_id
            .as_ref()
            .and_then(|id| home.levels.iter().find(|level| &level.id == id))
    };
    match (level(left), level(right)) {
        (None, None) => Ordering::Equal,
        (None, Some(_)) => Ordering::Less,
        (Some(_), None) => Ordering::Greater,
        (Some(left), Some(right)) => left
            .elevation
            .total_cmp(&right.elevation)
            .then_with(|| left.elevation_index.cmp(&right.elevation_index)),
    }
}

fn comparable_model_size(piece: &HomePieceOfFurniture) -> Option<u64> {
    if matches!(piece.kind, FurnitureKind::Group) {
        piece
            .children
            .iter()
            .filter_map(comparable_model_size)
            .max()
    } else {
        piece.model_size
    }
}

fn parse_decimal(value: &str) -> Option<f64> {
    value.parse::<f64>().ok().filter(|value| value.is_finite())
}

fn value_added_tax(piece: &HomePieceOfFurniture) -> Option<f64> {
    Some(
        parse_decimal(piece.price.as_deref()?)?
            * parse_decimal(piece.value_added_tax_percentage.as_deref()?)?,
    )
}

fn price_tax_included(piece: &HomePieceOfFurniture) -> Option<f64> {
    let price = parse_decimal(piece.price.as_deref()?)?;
    Some(price + value_added_tax(piece).unwrap_or(0.0))
}

/// Summed prices of every top-level piece, matching the totals row Java's
/// `FurnitureTable` appends when the price columns are visible. Groups already
/// carry the sum of their children, so only the outermost pieces are added.
pub fn price_totals(home: &Home) -> PriceTotals {
    let mut totals = PriceTotals::default();
    for piece in &home.furniture {
        if let Some(price) = piece.price.as_deref().and_then(parse_decimal) {
            totals.price += price;
        }
        if let Some(tax) = value_added_tax(piece) {
            totals.value_added_tax += tax;
        }
        if let Some(total) = price_tax_included(piece) {
            totals.price_value_added_tax_included += total;
        }
    }
    totals
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct PriceTotals {
    pub price: f64,
    pub value_added_tax: f64,
    pub price_value_added_tax_included: f64,
}

fn format_decimal(value: f64) -> String {
    let value = format!("{value:.2}");
    value.trim_end_matches('0').trim_end_matches('.').to_owned()
}

fn format_model_size(bytes: u64) -> String {
    if bytes >= 1024 * 1024 {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
    } else if bytes >= 1024 {
        format!("{:.1} KB", bytes as f64 / 1024.0)
    } else {
        format!("{bytes} B")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sh3d_core::{ContentProperty, HomeTexture, Level};
    use std::path::Path;

    fn piece(id: &str, name: &str, width: f32) -> HomePieceOfFurniture {
        HomePieceOfFurniture::new(id, name, width, 10.0, 10.0)
    }

    #[test]
    fn supported_property_order_matches_java_toggle_order() {
        assert_eq!(
            FurnitureProperty::ALL.map(FurnitureProperty::java_name),
            [
                "CATALOG_ID",
                "NAME",
                "DESCRIPTION",
                "CREATOR",
                "LICENSE",
                "WIDTH",
                "DEPTH",
                "HEIGHT",
                "X",
                "Y",
                "ELEVATION",
                "ANGLE",
                "LEVEL",
                "MODEL_SIZE",
                "COLOR",
                "TEXTURE",
                "MOVABLE",
                "DOOR_OR_WINDOW",
                "VISIBLE",
                "PRICE",
                "VALUE_ADDED_TAX_PERCENTAGE",
                "VALUE_ADDED_TAX",
                "PRICE_VALUE_ADDED_TAX_INCLUDED",
            ]
        );
    }

    #[test]
    fn every_supported_property_round_trips_actions_and_sorts_both_directions() {
        let mut home = Home::default();
        home.levels = vec![
            Level {
                id: "ground".into(),
                properties: Default::default(),
                name: "Ground".into(),
                elevation: 0.0,
                floor_thickness: 12.0,
                height: 250.0,
                elevation_index: 0,
                background_image: None,
                visible: true,
                viewable: true,
            },
            Level {
                id: "upper".into(),
                properties: Default::default(),
                name: "Upper".into(),
                elevation: 250.0,
                floor_thickness: 12.0,
                height: 250.0,
                elevation_index: 0,
                background_image: None,
                visible: true,
                viewable: true,
            },
        ];
        let texture = |name: &str| HomeTexture {
            catalog_id: None,
            name: name.into(),
            creator: None,
            image: ContentProperty(format!("texture:{name}")),
            width: 10.0,
            height: 10.0,
            x_offset: 0.0,
            y_offset: 0.0,
            angle: 0.0,
            scale: 1.0,
            fitting_area: false,
            left_to_right_oriented: true,
        };
        let mut first = piece("first", "Alpha", 10.0);
        first.catalog_id = Some("A".into());
        first.description = Some("Alpha description".into());
        first.creator = Some("Alpha creator".into());
        first.license = Some("A".into());
        first.depth = 10.0;
        first.height = 10.0;
        first.x = 10.0;
        first.y = 10.0;
        first.elevation = 10.0;
        first.angle = 0.1;
        first.level_id = Some("ground".into());
        first.model_size = Some(10);
        first.color = Some(1);
        first.texture = Some(texture("Alpha texture"));
        first.movable = true;
        first.door_or_window = true;
        first.visible = true;
        first.price = Some("10".into());
        first.value_added_tax_percentage = Some("0.1".into());

        let mut second = piece("second", "Beta", 20.0);
        second.catalog_id = Some("B".into());
        second.description = Some("Beta description".into());
        second.creator = Some("Beta creator".into());
        second.license = Some("B".into());
        second.depth = 20.0;
        second.height = 20.0;
        second.x = 20.0;
        second.y = 20.0;
        second.elevation = 20.0;
        second.angle = 0.2;
        second.level_id = Some("upper".into());
        second.model_size = Some(20);
        second.color = Some(2);
        second.texture = Some(texture("Beta texture"));
        second.movable = false;
        second.door_or_window = false;
        second.visible = false;
        second.price = Some("20".into());
        second.value_added_tax_percentage = Some("0.2".into());
        home.furniture = vec![second, first];

        for property in FurnitureProperty::ALL {
            assert_eq!(sort_action_property(sort_action(property)), Some(property));
            assert_eq!(
                display_action_property(display_action(property)),
                Some(property)
            );
            home.furniture_sorted_property_name = Some(property.java_name().into());
            home.furniture_descending_sorted = false;
            assert_eq!(
                rows(&home, &BTreeSet::new())
                    .into_iter()
                    .map(|row| row.id)
                    .collect::<Vec<_>>(),
                ["first", "second"],
                "ascending {}",
                property.java_name()
            );
            home.furniture_descending_sorted = true;
            assert_eq!(
                rows(&home, &BTreeSet::new())
                    .into_iter()
                    .map(|row| row.id)
                    .collect::<Vec<_>>(),
                ["second", "first"],
                "descending {}",
                property.java_name()
            );
        }
    }

    #[test]
    fn sorting_is_stable_and_descending_does_not_reverse_equal_items() {
        let mut home = Home::default();
        home.furniture = vec![
            piece("first", "Same", 20.0),
            piece("second", "Same", 10.0),
            piece("third", "Same", 10.0),
        ];
        home.furniture_sorted_property_name = Some("WIDTH".into());
        assert_eq!(
            rows(&home, &BTreeSet::new())
                .into_iter()
                .map(|row| row.id)
                .collect::<Vec<_>>(),
            ["second", "third", "first"]
        );
        home.furniture_descending_sorted = true;
        assert_eq!(
            rows(&home, &BTreeSet::new())
                .into_iter()
                .map(|row| row.id)
                .collect::<Vec<_>>(),
            ["first", "second", "third"]
        );
    }

    #[test]
    fn boolean_level_group_model_size_and_tax_comparators_follow_java() {
        let mut home = Home::default();
        home.levels = vec![
            Level {
                id: "upper".into(),
                properties: Default::default(),
                name: "Upper".into(),
                elevation: 250.0,
                floor_thickness: 12.0,
                height: 250.0,
                elevation_index: 0,
                background_image: None,
                visible: true,
                viewable: true,
            },
            Level {
                id: "ground".into(),
                properties: Default::default(),
                name: "Ground".into(),
                elevation: 0.0,
                floor_thickness: 12.0,
                height: 250.0,
                elevation_index: 0,
                background_image: None,
                visible: true,
                viewable: true,
            },
        ];
        let mut first = piece("first", "First", 10.0);
        first.visible = false;
        first.level_id = Some("upper".into());
        first.price = Some("100.00".into());
        first.value_added_tax_percentage = Some("0.2".into());
        first.model_size = Some(10);
        let mut child = piece("child", "Child", 10.0);
        child.model_size = Some(50);
        let mut group = piece("group", "Group", 10.0);
        group.kind = FurnitureKind::Group;
        group.children.push(child);
        group.level_id = Some("ground".into());
        group.price = Some("50".into());
        group.value_added_tax_percentage = Some("0.1".into());
        home.furniture = vec![first, group];

        for (property, expected) in [
            (
                "VISIBLE",
                vec![ObjectId::from("group"), ObjectId::from("first")],
            ),
            (
                "LEVEL",
                vec![ObjectId::from("group"), ObjectId::from("first")],
            ),
            (
                "MODEL_SIZE",
                vec![ObjectId::from("first"), ObjectId::from("group")],
            ),
            (
                "PRICE_VALUE_ADDED_TAX_INCLUDED",
                vec![ObjectId::from("group"), ObjectId::from("first")],
            ),
        ] {
            home.furniture_sorted_property_name = Some(property.into());
            assert_eq!(
                rows(&home, &BTreeSet::new())
                    .into_iter()
                    .map(|row| row.id)
                    .collect::<Vec<_>>(),
                expected,
                "{property}"
            );
        }
    }

    #[test]
    fn width_and_expanded_row_properties_round_trip_java_format() {
        let mut home = Home::default();
        let mut group = piece("group", "Group", 10.0);
        group.kind = FurnitureKind::Group;
        group.children.push(piece("child", "Child", 10.0));
        home.furniture.push(group);
        home.properties
            .insert(COLUMN_WIDTHS_VISUAL_PROPERTY.into(), "100,40".into());
        assert_eq!(
            column_widths(
                &home,
                &[FurnitureProperty::Name, FurnitureProperty::Visible],
                200.0
            ),
            [100.0, 40.0]
        );
        let expanded = BTreeSet::from([ObjectId::from("group")]);
        let value = expanded_rows_property(&home, &expanded);
        assert_eq!(value, "0");
        home.properties
            .insert(EXPANDED_GROUPS_VISUAL_PROPERTY.into(), value);
        assert_eq!(restored_expanded_groups(&home), expanded);
        home.furniture_visible_property_names = vec!["WIDTH".into()];
        assert!(restored_expanded_groups(&home).is_empty());
    }

    #[test]
    fn source_oracle_pins_sorting_columns_and_table_persistence() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
        let controller = std::fs::read_to_string(root.join(
            "sweethome3d-code-r9047-trunk/SweetHome3D/src/com/eteks/sweethome3d/viewcontroller/FurnitureController.java",
        ))
        .unwrap();
        for fragment in [
            "public void sortFurniture(String furniturePropertyName)",
            "public void toggleFurnitureVisibleProperty(String furniturePropertyName)",
            "HomePieceOfFurniture.SortableProperty.PRICE_VALUE_ADDED_TAX_INCLUDED.name()",
        ] {
            assert!(controller.contains(fragment), "missing {fragment}");
        }
        let table = std::fs::read_to_string(root.join(
            "sweethome3d-code-r9047-trunk/SweetHome3D/src/com/eteks/sweethome3d/swing/FurnitureTable.java",
        ))
        .unwrap();
        for fragment in [
            "com.eteks.sweethome3d.SweetHome3D.ColumnWidths",
            "com.eteks.sweethome3d.SweetHome3D.ExpandedGroups",
            "Collections.sort(filteredAndSortedFurniture, furnitureComparator)",
        ] {
            assert!(table.contains(fragment), "missing {fragment}");
        }
    }
}
