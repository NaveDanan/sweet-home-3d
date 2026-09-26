//! Built-in Sweet Home 3D furniture catalog loading.
//!
//! The loader follows `ResourceBundle` parent semantics: the base properties
//! file is loaded first, followed by a language overlay and a language-country
//! overlay. Items retain their one-based source index. Category views are
//! deterministic and sorted in the same English-name order used by the Java
//! catalog for the built-in `en_US` data.

mod external;
mod language_library;
mod mutations;
mod preferences;
mod schema;

pub use external::*;
pub use language_library::*;
pub use mutations::*;
pub use preferences::*;
pub use schema::*;

use java_properties::PropertiesIter;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fs::File;
use std::path::{Path, PathBuf};
use thiserror::Error;

const CATALOG_RELATIVE_DIR: &str = "com/eteks/sweethome3d/io";
const CATALOG_FAMILY: &str = "DefaultFurnitureCatalog";
const TEXTURES_CATALOG_FAMILY: &str = "DefaultTexturesCatalog";

/// A validated Java resource-bundle locale.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CatalogLocale {
    language: String,
    country: Option<String>,
}

impl CatalogLocale {
    /// Creates a locale from an ISO-like language and optional country code.
    pub fn new(
        language: impl Into<String>,
        country: Option<impl Into<String>>,
    ) -> Result<Self, CatalogError> {
        let language = language.into();
        let country = country.map(Into::into);
        if !is_locale_component(&language)
            || country
                .as_deref()
                .is_some_and(|value| !is_locale_component(value))
        {
            return Err(CatalogError::InvalidLocale { language, country });
        }
        Ok(Self { language, country })
    }

    /// Returns the US English locale used by the original application's US
    /// measurement catalog.
    pub fn en_us() -> Self {
        Self {
            language: "en".to_owned(),
            country: Some("US".to_owned()),
        }
    }
}

fn is_locale_component(value: &str) -> bool {
    !value.is_empty() && value.bytes().all(|byte| byte.is_ascii_alphabetic())
}

/// The catalog fields needed to create a built-in furniture item.
#[derive(Debug, Clone, PartialEq)]
pub struct CatalogItem {
    pub index: usize,
    pub id: Option<String>,
    pub name: String,
    pub category: String,
    pub description: Option<String>,
    pub information: Option<String>,
    pub tags: Vec<String>,
    pub creation_date: Option<CatalogDate>,
    pub grade: Option<f32>,
    pub width: f32,
    pub depth: f32,
    pub height: f32,
    pub elevation: f32,
    /// Java divides the source centimeter value by `height` while loading.
    pub drop_on_top_elevation_ratio: f32,
    pub movable: bool,
    pub door_or_window: bool,
    pub door_or_window_properties: Option<DoorOrWindowProperties>,
    pub light_properties: Option<LightProperties>,
    pub shelf_properties: Option<ShelfProperties>,
    pub staircase_cut_out_shape: Option<String>,
    pub icon: CatalogContent,
    pub plan_icon: Option<CatalogContent>,
    pub model: CatalogContent,
    pub model_size: Option<u64>,
    pub multi_part_model: bool,
    pub model_rotation: Option<ModelRotation>,
    pub model_transformation_presets: Vec<ModelTransformationPreset>,
    pub model_flags: ModelFlags,
    pub creator: Option<String>,
    pub license: Option<String>,
    /// Optional ARGB/RGB tint used by imported user furniture.
    pub color: Option<u32>,
    pub icon_yaw: f32,
    pub icon_pitch: f32,
    pub icon_scale: f32,
    pub proportional: bool,
    pub resizable: bool,
    pub deformable: bool,
    pub texturable: bool,
    pub horizontally_rotatable: bool,
    pub price: Option<DecimalValue>,
    pub value_added_tax_percentage: Option<DecimalValue>,
    pub currency: Option<String>,
}

/// A category view over [`BuiltInCatalog::items`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CatalogCategory {
    pub name: String,
    /// Positions in `BuiltInCatalog::items`, sorted by localized item name.
    pub item_positions: Vec<usize>,
}

/// Parsed catalog with source-order items and category-grouped views.
#[derive(Debug, Clone, PartialEq)]
pub struct BuiltInCatalog {
    pub items: Vec<CatalogItem>,
    pub categories: Vec<CatalogCategory>,
    /// Property prefixes present in this bundle but not modeled by this
    /// milestone. Values remain available in the source properties files.
    pub unsupported_property_prefixes: BTreeSet<String>,
}

impl BuiltInCatalog {
    pub fn item_by_source_index(&self, index: usize) -> Option<&CatalogItem> {
        self.items.iter().find(|item| item.index == index)
    }
}

/// Parsed `DefaultTexturesCatalog` with source-order textures and
/// category-grouped views.
#[derive(Debug, Clone, PartialEq)]
pub struct BuiltInTexturesCatalog {
    pub textures: Vec<CatalogTexture>,
    pub categories: Vec<TextureCategory>,
}

/// Failures include the exact bundle path, source item, and property key.
#[derive(Debug, Error)]
pub enum CatalogError {
    #[error("invalid catalog locale language={language:?}, country={country:?}")]
    InvalidLocale {
        language: String,
        country: Option<String>,
    },
    #[error("failed to access catalog properties {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("invalid Java properties in {path} at line {line:?}: {message}")]
    Properties {
        path: PathBuf,
        line: Option<usize>,
        message: String,
    },
    #[error("catalog item #{index} is missing mandatory property {key}")]
    MissingProperty { index: usize, key: String },
    #[error("catalog item #{index} property {key} has invalid f32 value {value:?}")]
    InvalidFloat {
        index: usize,
        key: String,
        value: String,
    },
    #[error("catalog item #{index} property {key} has invalid integer value {value:?}")]
    InvalidInteger {
        index: usize,
        key: String,
        value: String,
    },
    #[error("catalog item #{index} property {key} has invalid date {value:?}")]
    InvalidDate {
        index: usize,
        key: String,
        value: String,
    },
    #[error("catalog item #{index} property {key} has invalid decimal {value:?}")]
    InvalidDecimal {
        index: usize,
        key: String,
        value: String,
    },
    #[error("catalog item #{index} property {key} expected {expected} values but found {actual}")]
    InvalidValueCount {
        index: usize,
        key: String,
        expected: String,
        actual: usize,
    },
}

/// Loads `DefaultFurnitureCatalog.properties` and its requested locale
/// overlays from an injected Sweet Home 3D `src` directory.
pub fn load_builtin_catalog(
    source_root: impl AsRef<Path>,
    locale: &CatalogLocale,
) -> Result<BuiltInCatalog, CatalogError> {
    let source_root = source_root.as_ref();
    let properties = read_bundle_with_overlays(source_root, CATALOG_FAMILY, locale)?;
    build_catalog(source_root, &properties)
}

/// Loads `DefaultTexturesCatalog.properties` and its requested locale overlays
/// from an injected Sweet Home 3D `src` directory, mirroring Java
/// `DefaultTexturesCatalog`.
pub fn load_builtin_textures_catalog(
    source_root: impl AsRef<Path>,
    locale: &CatalogLocale,
) -> Result<BuiltInTexturesCatalog, CatalogError> {
    let source_root = source_root.as_ref();
    let properties = read_bundle_with_overlays(source_root, TEXTURES_CATALOG_FAMILY, locale)?;

    let mut textures = Vec::new();
    let mut identified = HashSet::new();
    let mut index = 1;
    loop {
        if optional(&properties, "ignored", index).is_some_and(java_boolean) {
            index += 1;
            continue;
        }
        if optional(&properties, TexturePropertyKey::Name.prefix(), index).is_none() {
            break;
        }
        let texture = parse_builtin_texture(source_root, &properties, index)?;
        if texture
            .id
            .as_ref()
            .is_none_or(|id| identified.insert(id.clone()))
        {
            textures.push(texture);
        }
        index += 1;
    }

    let categories = crate::external::group_texture_categories(&textures);
    Ok(BuiltInTexturesCatalog {
        textures,
        categories,
    })
}

fn parse_builtin_texture(
    source_root: &Path,
    properties: &HashMap<String, String>,
    index: usize,
) -> Result<CatalogTexture, CatalogError> {
    let name = required(properties, TexturePropertyKey::Name.prefix(), index)?.to_owned();
    let image_resource = required(properties, TexturePropertyKey::Image.prefix(), index)?;
    let width = required_f32(properties, TexturePropertyKey::Width.prefix(), index)?;
    let height = required_f32(properties, TexturePropertyKey::Height.prefix(), index)?;
    let category = required(properties, TexturePropertyKey::Category.prefix(), index)?.to_owned();
    let digest = optional(properties, TexturePropertyKey::ImageDigest.prefix(), index);

    Ok(CatalogTexture {
        index,
        id: optional_owned(properties, TexturePropertyKey::Id.prefix(), index),
        name,
        category,
        image: content(source_root, image_resource, digest, false),
        width,
        height,
        creator: optional_owned(properties, TexturePropertyKey::Creator.prefix(), index),
    })
}

fn read_bundle_with_overlays(
    source_root: &Path,
    family: &str,
    locale: &CatalogLocale,
) -> Result<HashMap<String, String>, CatalogError> {
    let properties_dir = source_root.join(CATALOG_RELATIVE_DIR);
    let mut properties =
        read_properties(&properties_dir.join(format!("{family}.properties")), true)?
            .expect("required base bundle");

    let language_path = properties_dir.join(format!("{family}_{}.properties", locale.language));
    if let Some(language) = read_properties(&language_path, false)? {
        properties.extend(language);
    }
    if let Some(country) = &locale.country {
        let country_path =
            properties_dir.join(format!("{family}_{}_{country}.properties", locale.language));
        if let Some(country) = read_properties(&country_path, false)? {
            properties.extend(country);
        }
    }
    Ok(properties)
}

fn read_properties(
    path: &Path,
    required: bool,
) -> Result<Option<HashMap<String, String>>, CatalogError> {
    let file = match File::open(path) {
        Ok(file) => file,
        Err(source) if !required && source.kind() == std::io::ErrorKind::NotFound => {
            return Ok(None);
        }
        Err(source) => {
            return Err(CatalogError::Io {
                path: path.to_owned(),
                source,
            });
        }
    };

    let mut properties = HashMap::new();
    let mut parser = PropertiesIter::new(file);
    parser
        .read_into(|key, value| {
            properties.insert(key, value);
        })
        .map_err(|error| CatalogError::Properties {
            path: path.to_owned(),
            line: error.line_number(),
            message: error.to_string(),
        })?;
    Ok(Some(properties))
}

fn build_catalog(
    source_root: &Path,
    properties: &HashMap<String, String>,
) -> Result<BuiltInCatalog, CatalogError> {
    let mut items = Vec::new();
    let mut identified = HashSet::new();
    let mut index = 1;
    loop {
        let ignored = optional(properties, "ignored", index).is_some_and(java_boolean);
        if ignored {
            index += 1;
            continue;
        }
        if optional(properties, "name", index).is_none() {
            break;
        }

        let item = parse_item(source_root, properties, index)?;
        if item
            .id
            .as_ref()
            .is_none_or(|id| identified.insert(id.clone()))
        {
            items.push(item);
        }
        index += 1;
    }

    let unsupported_property_prefixes = unsupported_prefixes(properties);
    let categories = group_categories(&items);
    Ok(BuiltInCatalog {
        items,
        categories,
        unsupported_property_prefixes,
    })
}

fn parse_item(
    source_root: &Path,
    properties: &HashMap<String, String>,
    index: usize,
) -> Result<CatalogItem, CatalogError> {
    // Preserve the legacy loader's observable mandatory-field order.
    let name = required(properties, PropertyKey::Name.prefix(), index)?.to_owned();
    let category = required(properties, PropertyKey::Category.prefix(), index)?.to_owned();
    let width = required_f32(properties, PropertyKey::Width.prefix(), index)?;
    let depth = required_f32(properties, PropertyKey::Depth.prefix(), index)?;
    let height = required_f32(properties, PropertyKey::Height.prefix(), index)?;
    let door_or_window = java_boolean(required(
        properties,
        PropertyKey::DoorOrWindow.prefix(),
        index,
    )?);
    let multi_part_model =
        optional(properties, PropertyKey::MultiPartModel.prefix(), index).is_some_and(java_boolean);

    let door_or_window_properties = door_or_window
        .then(|| parse_door_or_window(properties, index, width, depth))
        .transpose()?;
    let (light_properties, shelf_properties) = if door_or_window {
        (None, None)
    } else if let Some(light) = parse_light(properties, index, width, depth, height)? {
        (Some(light), None)
    } else {
        (None, parse_shelf(properties, index, width, depth, height)?)
    };

    Ok(CatalogItem {
        index,
        id: optional_owned(properties, PropertyKey::Id.prefix(), index),
        name,
        category,
        description: optional_owned(properties, PropertyKey::Description.prefix(), index),
        information: optional_owned(properties, PropertyKey::Information.prefix(), index),
        tags: optional(properties, PropertyKey::Tags.prefix(), index)
            .map(|tags| tags.split(',').map(str::trim).map(str::to_owned).collect())
            .unwrap_or_default(),
        creation_date: optional_date(properties, index)?,
        grade: optional_parsed_f32(properties, PropertyKey::Grade.prefix(), index)?,
        width,
        depth,
        height,
        elevation: optional_f32(properties, PropertyKey::Elevation.prefix(), index, 0.0)?,
        drop_on_top_elevation_ratio: optional_f32(
            properties,
            PropertyKey::DropOnTopElevation.prefix(),
            index,
            height,
        )? / height,
        movable: java_boolean(required(properties, PropertyKey::Movable.prefix(), index)?),
        door_or_window,
        door_or_window_properties,
        light_properties,
        shelf_properties,
        staircase_cut_out_shape: optional_owned(
            properties,
            PropertyKey::StaircaseCutOutShape.prefix(),
            index,
        ),
        icon: content(
            source_root,
            required(properties, PropertyKey::Icon.prefix(), index)?,
            optional(properties, PropertyKey::IconDigest.prefix(), index),
            false,
        ),
        plan_icon: optional(properties, PropertyKey::PlanIcon.prefix(), index).map(|value| {
            content(
                source_root,
                value,
                optional(properties, PropertyKey::PlanIconDigest.prefix(), index),
                false,
            )
        }),
        model: content(
            source_root,
            required(properties, PropertyKey::Model.prefix(), index)?,
            optional(properties, PropertyKey::ModelDigest.prefix(), index),
            multi_part_model,
        ),
        model_size: optional_u64(properties, PropertyKey::ModelSize.prefix(), index)?,
        multi_part_model,
        model_rotation: model_rotation(properties, index),
        model_transformation_presets: model_transformation_presets(properties, index),
        model_flags: ModelFlags(optional_i32(
            properties,
            PropertyKey::ModelFlags.prefix(),
            index,
            0,
        )?),
        creator: optional_owned(properties, PropertyKey::Creator.prefix(), index),
        license: optional_owned(properties, PropertyKey::License.prefix(), index),
        color: None,
        icon_yaw: 0.0,
        icon_pitch: -std::f32::consts::PI / 16.0,
        icon_scale: 1.0,
        proportional: true,
        resizable: optional(properties, PropertyKey::Resizable.prefix(), index)
            .is_none_or(java_boolean),
        deformable: optional(properties, PropertyKey::Deformable.prefix(), index)
            .is_none_or(java_boolean),
        texturable: optional(properties, PropertyKey::Texturable.prefix(), index)
            .is_none_or(java_boolean),
        horizontally_rotatable: optional(
            properties,
            PropertyKey::HorizontallyRotatable.prefix(),
            index,
        )
        .is_none_or(java_boolean),
        price: optional_decimal(properties, PropertyKey::Price.prefix(), index)?,
        value_added_tax_percentage: optional_decimal(
            properties,
            PropertyKey::ValueAddedTaxPercentage.prefix(),
            index,
        )?,
        currency: optional_owned(properties, PropertyKey::Currency.prefix(), index),
    })
}

fn parse_door_or_window(
    properties: &HashMap<String, String>,
    index: usize,
    width: f32,
    depth: f32,
) -> Result<DoorOrWindowProperties, CatalogError> {
    let x_values = optional(
        properties,
        PropertyKey::DoorOrWindowSashXAxis.prefix(),
        index,
    );
    let sashes = if let Some(x_values) = x_values {
        let x = parse_f32_values(x_values, PropertyKey::DoorOrWindowSashXAxis.prefix(), index)?;
        let y = required_f32_values(
            properties,
            PropertyKey::DoorOrWindowSashYAxis.prefix(),
            index,
            x.len(),
        )?;
        let sash_width = required_f32_values(
            properties,
            PropertyKey::DoorOrWindowSashWidth.prefix(),
            index,
            x.len(),
        )?;
        let start_angle = required_f32_values(
            properties,
            PropertyKey::DoorOrWindowSashStartAngle.prefix(),
            index,
            x.len(),
        )?;
        let end_angle = required_f32_values(
            properties,
            PropertyKey::DoorOrWindowSashEndAngle.prefix(),
            index,
            x.len(),
        )?;
        (0..x.len())
            .map(|position| DoorOrWindowSash {
                x_axis_ratio: x[position] / width,
                y_axis_ratio: y[position] / depth,
                width_ratio: sash_width[position] / width,
                start_angle_radians: start_angle[position].to_radians(),
                end_angle_radians: end_angle[position].to_radians(),
            })
            .collect()
    } else {
        Vec::new()
    };

    Ok(DoorOrWindowProperties {
        cut_out_shape: optional_owned(
            properties,
            PropertyKey::DoorOrWindowCutOutShape.prefix(),
            index,
        ),
        wall_thickness_ratio: optional_f32(
            properties,
            PropertyKey::DoorOrWindowWallThickness.prefix(),
            index,
            depth,
        )? / depth,
        wall_distance_ratio: optional_f32(
            properties,
            PropertyKey::DoorOrWindowWallDistance.prefix(),
            index,
            0.0,
        )? / depth,
        wall_cut_out_on_both_sides: optional(
            properties,
            PropertyKey::DoorOrWindowWallCutOutOnBothSides.prefix(),
            index,
        )
        .is_none_or(java_boolean),
        width_depth_deformable: optional(
            properties,
            PropertyKey::DoorOrWindowWidthDepthDeformable.prefix(),
            index,
        )
        .is_none_or(java_boolean),
        sashes,
    })
}

fn parse_light(
    properties: &HashMap<String, String>,
    index: usize,
    width: f32,
    depth: f32,
    height: f32,
) -> Result<Option<LightProperties>, CatalogError> {
    let x_property = optional(properties, PropertyKey::LightSourceX.prefix(), index);
    let material_property = optional(
        properties,
        PropertyKey::LightSourceMaterialName.prefix(),
        index,
    );
    if x_property.is_none() && material_property.is_none() {
        return Ok(None);
    }

    let sources = if let Some(x_property) = x_property {
        let x = parse_f32_values(x_property, PropertyKey::LightSourceX.prefix(), index)?;
        let y = required_f32_values(
            properties,
            PropertyKey::LightSourceY.prefix(),
            index,
            x.len(),
        )?;
        let z = required_f32_values(
            properties,
            PropertyKey::LightSourceZ.prefix(),
            index,
            x.len(),
        )?;
        let colors = required_values(
            properties,
            PropertyKey::LightSourceColor.prefix(),
            index,
            x.len(),
        )?;
        let diameters = optional(properties, PropertyKey::LightSourceDiameter.prefix(), index)
            .map(|values| {
                let values =
                    parse_f32_values(values, PropertyKey::LightSourceDiameter.prefix(), index)?;
                ensure_value_count(
                    index,
                    PropertyKey::LightSourceDiameter.prefix(),
                    x.len(),
                    values.len(),
                )?;
                Ok::<_, CatalogError>(values)
            })
            .transpose()?;
        (0..x.len())
            .map(|position| {
                Ok(CatalogLightSource {
                    x_ratio: x[position] / width,
                    y_ratio: y[position] / depth,
                    z_ratio: z[position] / height,
                    color: parse_color(colors[position], index)?,
                    diameter_ratio: diameters
                        .as_ref()
                        .map(|diameters| diameters[position] / width),
                })
            })
            .collect::<Result<Vec<_>, CatalogError>>()?
    } else {
        Vec::new()
    };

    Ok(Some(LightProperties {
        sources,
        material_names: material_property
            .map(|names| names.split_whitespace().map(str::to_owned).collect())
            .unwrap_or_default(),
    }))
}

fn parse_shelf(
    properties: &HashMap<String, String>,
    index: usize,
    width: f32,
    depth: f32,
    height: f32,
) -> Result<Option<ShelfProperties>, CatalogError> {
    let elevation_property = optional(properties, PropertyKey::ShelfElevations.prefix(), index);
    let boxes_property = optional(properties, PropertyKey::ShelfBoxes.prefix(), index);
    if elevation_property.is_none() && boxes_property.is_none() {
        return Ok(None);
    }
    let elevation_ratios = elevation_property
        .map(|values| {
            parse_f32_values(values, PropertyKey::ShelfElevations.prefix(), index)
                .map(|values| values.into_iter().map(|value| value / height).collect())
        })
        .transpose()?
        .unwrap_or_default();
    let boxes = if let Some(boxes_property) = boxes_property {
        let values = parse_f32_values(boxes_property, PropertyKey::ShelfBoxes.prefix(), index)?;
        if values.len() % 6 != 0 {
            return Err(CatalogError::InvalidValueCount {
                index,
                key: key(PropertyKey::ShelfBoxes.prefix(), index),
                expected: "a multiple of 6".to_owned(),
                actual: values.len(),
            });
        }
        values
            .chunks_exact(6)
            .map(|values| ShelfBox {
                min_x_ratio: values[0] / width,
                min_y_ratio: values[1] / depth,
                min_z_ratio: values[2] / height,
                max_x_ratio: values[3] / width,
                max_y_ratio: values[4] / depth,
                max_z_ratio: values[5] / height,
            })
            .collect()
    } else {
        Vec::new()
    };
    Ok(Some(ShelfProperties {
        elevation_ratios,
        boxes,
    }))
}

fn model_rotation(properties: &HashMap<String, String>, index: usize) -> Option<ModelRotation> {
    let values = optional(properties, PropertyKey::ModelRotation.prefix(), index)?;
    let values = values
        .split_whitespace()
        .map(str::parse::<f32>)
        .collect::<Result<Vec<_>, _>>()
        .ok()?;
    (values.len() == 9).then(|| {
        ModelRotation([
            [values[0], values[1], values[2]],
            [values[3], values[4], values[5]],
            [values[6], values[7], values[8]],
        ])
    })
}

fn model_transformation_presets(
    properties: &HashMap<String, String>,
    item_index: usize,
) -> Vec<ModelTransformationPreset> {
    let mut presets = Vec::new();
    let mut preset_index = 1;
    loop {
        let name_prefix = format!("modelPresetTransformationsName_{preset_index}");
        let Some(name) = optional(properties, &name_prefix, item_index) else {
            break;
        };
        let transformations_prefix = format!("modelPresetTransformations_{preset_index}");
        if let Some(value) = optional(properties, &transformations_prefix, item_index)
            && let Some(transformations) = parse_model_transformations(value)
        {
            presets.push(ModelTransformationPreset {
                name: name.to_owned(),
                transformations,
            });
        }
        preset_index += 1;
    }
    presets
}

fn parse_model_transformations(value: &str) -> Option<Vec<ModelTransformation>> {
    let values = value.split_whitespace().collect::<Vec<_>>();
    if values.is_empty() || values.len() % 13 != 0 {
        return None;
    }
    values
        .chunks_exact(13)
        .map(|values| {
            let numbers = values[1..]
                .iter()
                .map(|value| value.parse::<f32>())
                .collect::<Result<Vec<_>, _>>()
                .ok()?;
            Some(ModelTransformation {
                name: values[0].to_owned(),
                matrix: [
                    [numbers[0], numbers[1], numbers[2], numbers[3]],
                    [numbers[4], numbers[5], numbers[6], numbers[7]],
                    [numbers[8], numbers[9], numbers[10], numbers[11]],
                ],
            })
        })
        .collect()
}

fn required_f32_values(
    properties: &HashMap<String, String>,
    prefix: &str,
    index: usize,
    expected: usize,
) -> Result<Vec<f32>, CatalogError> {
    let values = parse_f32_values(required(properties, prefix, index)?, prefix, index)?;
    ensure_value_count(index, prefix, expected, values.len())?;
    Ok(values)
}

fn required_values<'a>(
    properties: &'a HashMap<String, String>,
    prefix: &str,
    index: usize,
    expected: usize,
) -> Result<Vec<&'a str>, CatalogError> {
    let values = required(properties, prefix, index)?
        .split_whitespace()
        .collect::<Vec<_>>();
    ensure_value_count(index, prefix, expected, values.len())?;
    Ok(values)
}

fn ensure_value_count(
    index: usize,
    prefix: &str,
    expected: usize,
    actual: usize,
) -> Result<(), CatalogError> {
    if expected == actual {
        Ok(())
    } else {
        Err(CatalogError::InvalidValueCount {
            index,
            key: key(prefix, index),
            expected: expected.to_string(),
            actual,
        })
    }
}

fn parse_f32_values(value: &str, prefix: &str, index: usize) -> Result<Vec<f32>, CatalogError> {
    value
        .split_whitespace()
        .map(|part| {
            part.parse().map_err(|_| CatalogError::InvalidFloat {
                index,
                key: key(prefix, index),
                value: part.to_owned(),
            })
        })
        .collect()
}

fn parse_color(value: &str, index: usize) -> Result<u32, CatalogError> {
    let parsed = if let Some(hex) = value.strip_prefix('#') {
        u32::from_str_radix(hex, 16)
    } else {
        value.parse()
    };
    parsed.map_err(|_| CatalogError::InvalidInteger {
        index,
        key: key(PropertyKey::LightSourceColor.prefix(), index),
        value: value.to_owned(),
    })
}

fn key(prefix: &str, index: usize) -> String {
    format!("{prefix}#{index}")
}

fn optional<'a>(
    properties: &'a HashMap<String, String>,
    prefix: &str,
    index: usize,
) -> Option<&'a str> {
    properties.get(&key(prefix, index)).map(String::as_str)
}

fn optional_owned(
    properties: &HashMap<String, String>,
    prefix: &str,
    index: usize,
) -> Option<String> {
    optional(properties, prefix, index).map(str::to_owned)
}

fn required<'a>(
    properties: &'a HashMap<String, String>,
    prefix: &str,
    index: usize,
) -> Result<&'a str, CatalogError> {
    optional(properties, prefix, index).ok_or_else(|| CatalogError::MissingProperty {
        index,
        key: key(prefix, index),
    })
}

fn required_f32(
    properties: &HashMap<String, String>,
    prefix: &str,
    index: usize,
) -> Result<f32, CatalogError> {
    let value = required(properties, prefix, index)?;
    value.parse().map_err(|_| CatalogError::InvalidFloat {
        index,
        key: key(prefix, index),
        value: value.to_owned(),
    })
}

fn optional_f32(
    properties: &HashMap<String, String>,
    prefix: &str,
    index: usize,
    default: f32,
) -> Result<f32, CatalogError> {
    optional(properties, prefix, index)
        .map(|value| {
            value.parse().map_err(|_| CatalogError::InvalidFloat {
                index,
                key: key(prefix, index),
                value: value.to_owned(),
            })
        })
        .unwrap_or(Ok(default))
}

fn optional_parsed_f32(
    properties: &HashMap<String, String>,
    prefix: &str,
    index: usize,
) -> Result<Option<f32>, CatalogError> {
    optional(properties, prefix, index)
        .map(|value| {
            value
                .parse()
                .map(Some)
                .map_err(|_| CatalogError::InvalidFloat {
                    index,
                    key: key(prefix, index),
                    value: value.to_owned(),
                })
        })
        .unwrap_or(Ok(None))
}

fn optional_i32(
    properties: &HashMap<String, String>,
    prefix: &str,
    index: usize,
    default: i32,
) -> Result<i32, CatalogError> {
    optional(properties, prefix, index)
        .map(|value| {
            value.parse().map_err(|_| CatalogError::InvalidInteger {
                index,
                key: key(prefix, index),
                value: value.to_owned(),
            })
        })
        .unwrap_or(Ok(default))
}

fn optional_date(
    properties: &HashMap<String, String>,
    index: usize,
) -> Result<Option<CatalogDate>, CatalogError> {
    let Some(value) = optional(properties, PropertyKey::CreationDate.prefix(), index) else {
        return Ok(None);
    };
    let parsed = (|| {
        let mut parts = value.split('-');
        let year = parts.next()?.parse::<u16>().ok()?;
        let month = parts.next()?.parse::<u8>().ok()?;
        let day = parts.next()?.parse::<u8>().ok()?;
        if parts.next().is_some() || value.len() != 10 {
            return None;
        }
        let leap =
            year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400));
        let max_day = match month {
            1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
            4 | 6 | 9 | 11 => 30,
            2 if leap => 29,
            2 => 28,
            _ => return None,
        };
        (day >= 1 && day <= max_day).then_some(CatalogDate { year, month, day })
    })();
    parsed.map(Some).ok_or_else(|| CatalogError::InvalidDate {
        index,
        key: key(PropertyKey::CreationDate.prefix(), index),
        value: value.to_owned(),
    })
}

fn optional_decimal(
    properties: &HashMap<String, String>,
    prefix: &str,
    index: usize,
) -> Result<Option<DecimalValue>, CatalogError> {
    let Some(value) = optional(properties, prefix, index) else {
        return Ok(None);
    };
    if is_java_decimal(value) {
        Ok(Some(DecimalValue::new_unchecked(value.to_owned())))
    } else {
        Err(CatalogError::InvalidDecimal {
            index,
            key: key(prefix, index),
            value: value.to_owned(),
        })
    }
}

fn is_java_decimal(value: &str) -> bool {
    let unsigned = value.strip_prefix(['+', '-']).unwrap_or(value);
    if unsigned.is_empty() {
        return false;
    }
    let (coefficient, exponent) = unsigned
        .find(['e', 'E'])
        .map_or((unsigned, None), |position| {
            (&unsigned[..position], Some(&unsigned[position + 1..]))
        });
    if unsigned.match_indices(['e', 'E']).nth(1).is_some() {
        return false;
    }
    let mut dot_count = 0;
    let mut digit_count = 0;
    for character in coefficient.bytes() {
        if character == b'.' {
            dot_count += 1;
        } else if character.is_ascii_digit() {
            digit_count += 1;
        } else {
            return false;
        }
    }
    if dot_count > 1 || digit_count == 0 {
        return false;
    }
    exponent.is_none_or(|exponent| {
        let exponent = exponent.strip_prefix(['+', '-']).unwrap_or(exponent);
        !exponent.is_empty() && exponent.bytes().all(|byte| byte.is_ascii_digit())
    })
}

fn optional_u64(
    properties: &HashMap<String, String>,
    prefix: &str,
    index: usize,
) -> Result<Option<u64>, CatalogError> {
    optional(properties, prefix, index)
        .map(|value| {
            value
                .parse()
                .map(Some)
                .map_err(|_| CatalogError::InvalidInteger {
                    index,
                    key: key(prefix, index),
                    value: value.to_owned(),
                })
        })
        .unwrap_or(Ok(None))
}

fn java_boolean(value: &str) -> bool {
    value.eq_ignore_ascii_case("true")
}

fn content(
    source_root: &Path,
    resource: &str,
    digest: Option<&str>,
    multi_part: bool,
) -> CatalogContent {
    let (source_path, locator) = if has_url_scheme(resource) {
        (None, CatalogContentLocator::Url(resource.to_owned()))
    } else {
        let path = source_root.join(resource.trim_start_matches(['/', '\\']));
        (Some(path.clone()), CatalogContentLocator::SourceFile(path))
    };
    let digest_base64 = digest
        .filter(|digest| !digest.is_empty())
        .map(str::to_owned);
    let digest = digest_base64.as_deref().and_then(decode_standard_base64);
    CatalogContent {
        resource: resource.to_owned(),
        source_path,
        locator,
        digest_base64,
        digest,
        multi_part,
    }
}

fn decode_standard_base64(value: &str) -> Option<Vec<u8>> {
    let encoded = value
        .bytes()
        .filter(|byte| !byte.is_ascii_whitespace())
        .collect::<Vec<_>>();
    if encoded.is_empty() || encoded.len() % 4 != 0 {
        return None;
    }
    let mut decoded = Vec::with_capacity(encoded.len() / 4 * 3);
    for (chunk_index, chunk) in encoded.chunks_exact(4).enumerate() {
        let final_chunk = chunk_index + 1 == encoded.len() / 4;
        let padding = chunk.iter().rev().take_while(|byte| **byte == b'=').count();
        if padding > 2 || (!final_chunk && padding != 0) {
            return None;
        }
        let mut sextets = [0_u8; 4];
        for (index, byte) in chunk.iter().copied().enumerate() {
            sextets[index] = match byte {
                b'A'..=b'Z' => byte - b'A',
                b'a'..=b'z' => byte - b'a' + 26,
                b'0'..=b'9' => byte - b'0' + 52,
                b'+' => 62,
                b'/' => 63,
                b'=' if padding > 0 && index >= 4 - padding => 0,
                _ => return None,
            };
        }
        decoded.push((sextets[0] << 2) | (sextets[1] >> 4));
        if padding < 2 {
            decoded.push((sextets[1] << 4) | (sextets[2] >> 2));
        }
        if padding == 0 {
            decoded.push((sextets[2] << 6) | sextets[3]);
        }
    }
    Some(decoded)
}

fn has_url_scheme(value: &str) -> bool {
    value.split_once(':').is_some_and(|(scheme, _)| {
        let mut bytes = scheme.bytes();
        bytes.next().is_some_and(|byte| byte.is_ascii_alphabetic())
            && bytes.all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'+' | b'-' | b'.'))
    })
}

fn group_categories(items: &[CatalogItem]) -> Vec<CatalogCategory> {
    let mut grouped: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for (position, item) in items.iter().enumerate() {
        grouped
            .entry(item.category.clone())
            .or_default()
            .push(position);
    }
    grouped
        .into_iter()
        .map(|(name, mut item_positions)| {
            item_positions.sort_by(|left, right| {
                items[*left]
                    .name
                    .to_ascii_lowercase()
                    .cmp(&items[*right].name.to_ascii_lowercase())
                    .then_with(|| items[*left].index.cmp(&items[*right].index))
            });
            CatalogCategory {
                name,
                item_positions,
            }
        })
        .collect()
}

fn unsupported_prefixes(properties: &HashMap<String, String>) -> BTreeSet<String> {
    properties
        .keys()
        .filter_map(|property_key| {
            let (prefix, suffix) = property_key.rsplit_once('#')?;
            let index = suffix.split_once(':').map_or(suffix, |(index, _)| index);
            index.trim().parse::<usize>().ok()?;
            (prefix != "ignored"
                && PropertyKey::from_prefix(prefix).is_none()
                && !is_model_transformation_preset_prefix(prefix))
            .then(|| prefix.to_owned())
        })
        .collect()
}

fn is_model_transformation_preset_prefix(prefix: &str) -> bool {
    [
        "modelPresetTransformationsName_",
        "modelPresetTransformations_",
    ]
    .iter()
    .any(|base| {
        prefix.strip_prefix(base).is_some_and(|suffix| {
            !suffix.is_empty() && suffix.bytes().all(|byte| byte.is_ascii_digit())
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn source_root() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../..")
            .join("sweethome3d-code-r9047-trunk/SweetHome3D/src")
    }

    fn mandatory_properties() -> HashMap<String, String> {
        [
            ("name#1", "Fixture"),
            ("category#1", "Fixtures"),
            ("icon#1", "/fixture.png"),
            ("model#1", "/fixture.obj"),
            ("width#1", "100"),
            ("depth#1", "20"),
            ("height#1", "80"),
            ("movable#1", "true"),
            ("doorOrWindow#1", "false"),
        ]
        .into_iter()
        .map(|(key, value)| (key.to_owned(), value.to_owned()))
        .collect()
    }

    #[test]
    fn loads_default_textures_catalog_from_java_sources() {
        let catalog =
            load_builtin_textures_catalog(source_root(), &CatalogLocale::en_us()).unwrap();
        assert_eq!(catalog.textures.len(), 26);
        assert_eq!(
            catalog
                .categories
                .iter()
                .map(|category| category.name.as_str())
                .collect::<Vec<_>>(),
            ["Floor", "Sky", "Wall"]
        );

        let wooden_floor = &catalog.textures[0];
        assert_eq!(wooden_floor.id.as_deref(), Some("eTeks#woodenFloor"));
        assert_eq!(wooden_floor.name, "Wooden floor");
        assert_eq!(wooden_floor.category, "Floor");
        assert_eq!(wooden_floor.width, 42.5);
        assert_eq!(wooden_floor.height, 42.5);
        assert_eq!(wooden_floor.creator.as_deref(), Some("eTeks"));

        let image = wooden_floor.image.source_path.as_ref().unwrap();
        assert!(image.ends_with("com/eteks/sweethome3d/io/resources/textures/woodenFloor.jpg"));
        assert!(image.is_file(), "{} must exist", image.display());

        // Every declared image resolves to a real file in the Java source tree.
        for texture in &catalog.textures {
            let path = texture.image.source_path.as_ref().unwrap();
            assert!(path.is_file(), "missing {}", path.display());
        }
    }

    #[test]
    fn loads_complete_en_us_builtin_catalog() {
        let catalog = load_builtin_catalog(source_root(), &CatalogLocale::en_us()).unwrap();
        assert_eq!(catalog.items.len(), 100);
        assert_eq!(catalog.categories.len(), 8);
        assert_eq!(
            catalog
                .categories
                .iter()
                .map(|category| category.name.as_str())
                .collect::<Vec<_>>(),
            [
                "Bathroom",
                "Bedroom",
                "Doors and windows",
                "Kitchen",
                "Lights",
                "Living room",
                "Miscellaneous",
                "Staircases",
            ]
        );
        assert!(
            catalog.unsupported_property_prefixes.is_empty(),
            "unexpected prefixes: {:?}",
            catalog.unsupported_property_prefixes
        );
    }

    #[test]
    fn applies_en_us_sofa_dimensions_as_f32() {
        let source_root = source_root();
        let catalog = load_builtin_catalog(&source_root, &CatalogLocale::en_us()).unwrap();
        let sofa = catalog.item_by_source_index(35).unwrap();
        assert_eq!(sofa.name, "Sofa");
        assert_eq!(sofa.width, 147.32_f32);
        assert_eq!(sofa.depth, 86.995_f32);
        assert_eq!(sofa.height, 86.995_f32);
        assert_eq!(
            sofa.icon.source_path.as_deref(),
            Some(
                source_root
                    .join("com/eteks/sweethome3d/io/resources/sofa.png")
                    .as_path()
            )
        );
        assert_eq!(sofa.id.as_deref(), Some("eTeks#sofa"));
        assert_eq!(sofa.category, "Living room");
    }

    #[test]
    fn java_properties_escapes_and_continuations_are_supported() {
        let bytes = b"name\\#1=Sof\\u0061\\\n  bed\nwidth#1=1\n";
        let mut parsed = HashMap::new();
        PropertiesIter::new(bytes.as_slice())
            .read_into(|key, value| {
                parsed.insert(key, value);
            })
            .unwrap();
        assert_eq!(parsed.get("name#1").map(String::as_str), Some("Sofabed"));
    }

    #[test]
    fn missing_mandatory_field_is_typed() {
        let mut properties = HashMap::new();
        properties.insert("name#1".to_owned(), "Broken".to_owned());
        let error = build_catalog(Path::new("src"), &properties).unwrap_err();
        assert!(matches!(
            error,
            CatalogError::MissingProperty { index: 1, ref key } if key == "category#1"
        ));
    }

    #[test]
    fn property_key_schema_matches_java_r9047_enum() {
        assert_eq!(PropertyKey::ALL.len(), 53);
        assert_eq!(
            PropertyKey::from_prefix("doorOrWindowSashXAxis"),
            Some(PropertyKey::DoorOrWindowSashXAxis)
        );
        assert_eq!(
            PropertyKey::ValueAddedTaxPercentage.indexed(7),
            "valueAddedTaxPercentage#7"
        );
        assert_eq!(PropertyKey::from_prefix("modelTransformation"), None);
    }

    #[test]
    fn built_in_door_sashes_and_wall_values_use_java_ratios_and_radians() {
        let catalog = load_builtin_catalog(source_root(), &CatalogLocale::en_us()).unwrap();
        let window = catalog.item_by_source_index(15).unwrap();
        let door = window.door_or_window_properties.as_ref().unwrap();
        assert_eq!(door.cut_out_shape.as_deref(), Some("M0,0 v1 h1 v-1 z"));
        assert!((door.wall_thickness_ratio - 25.0 / 34.29).abs() < 0.000_001);
        assert_eq!(door.wall_distance_ratio, 0.0);
        assert!(door.wall_cut_out_on_both_sides);
        assert!(door.width_depth_deformable);
        assert_eq!(door.sashes.len(), 2);
        assert!((door.sashes[0].x_axis_ratio - 2.0 / 132.08).abs() < 0.000_001);
        assert!((door.sashes[0].y_axis_ratio - 25.0 / 34.29).abs() < 0.000_001);
        assert!((door.sashes[0].width_ratio - 63.5 / 132.08).abs() < 0.000_001);
        assert_eq!(door.sashes[0].start_angle_radians, 0.0);
        assert!((door.sashes[0].end_angle_radians + std::f32::consts::FRAC_PI_2).abs() < 0.000_001);
        assert!((window.drop_on_top_elevation_ratio - -1.0 / 133.985).abs() < 0.000_001);
    }

    #[test]
    fn built_in_lights_shelves_and_rotation_match_authoritative_properties() {
        let catalog = load_builtin_catalog(source_root(), &CatalogLocale::en_us()).unwrap();

        let light = catalog
            .item_by_source_index(53)
            .unwrap()
            .light_properties
            .as_ref()
            .unwrap();
        assert_eq!(light.sources.len(), 1);
        assert_eq!(light.sources[0].x_ratio, 0.5);
        assert_eq!(light.sources[0].y_ratio, 0.5);
        assert_eq!(light.sources[0].z_ratio, 0.5);
        assert_eq!(light.sources[0].color, 0xBB_BB_BB);
        assert_eq!(light.sources[0].diameter_ratio, Some(1.0));

        let shelf = catalog
            .item_by_source_index(3)
            .unwrap()
            .shelf_properties
            .as_ref()
            .unwrap();
        assert_eq!(
            shelf.elevation_ratios,
            [11.2 / 49.53, 38.0 / 49.53, 50.0 / 49.53]
        );

        assert_eq!(
            catalog.item_by_source_index(9).unwrap().model_rotation,
            Some(ModelRotation([
                [0.0, 0.0, -1.0],
                [0.0, 1.0, 0.0],
                [1.0, 0.0, 0.0]
            ]))
        );

        let mannequin = catalog.item_by_source_index(87).unwrap();
        assert_eq!(mannequin.model_transformation_presets.len(), 13);
        assert_eq!(mannequin.model_transformation_presets[0].name, "Standing");
        assert_eq!(
            mannequin.model_transformation_presets[0].transformations[0].name,
            "sweethome3d_mannequin_left_hip"
        );
        assert_eq!(
            mannequin.model_transformation_presets[0].transformations[0].matrix[0],
            [1.0, 0.0, 0.0, 0.0]
        );
    }

    #[test]
    fn optional_metadata_digests_flags_money_and_defaults_are_typed() {
        let mut properties = mandatory_properties();
        for (key, value) in [
            ("creationDate#1", "2024-02-29"),
            ("grade#1", "4.75"),
            ("dropOnTopElevation#1", "40"),
            ("iconDigest#1", "AQIDBA=="),
            ("planIcon#1", "/fixture-plan.png"),
            ("planIconDigest#1", "BQYHCA=="),
            ("modelDigest#1", "CQoLDA=="),
            ("multiPartModel#1", "true"),
            ("modelSize#1", "12345"),
            ("modelRotation#1", "1 0 0 0 0 -1 0 1 0"),
            ("modelFlags#1", "3"),
            ("price#1", "0012.3400"),
            ("valueAddedTaxPercentage#1", "2.0E+1"),
            ("currency#1", "EUR"),
            ("resizable#1", "false"),
        ] {
            properties.insert(key.to_owned(), value.to_owned());
        }
        let item = parse_item(Path::new("src"), &properties, 1).unwrap();
        assert_eq!(
            item.creation_date,
            Some(CatalogDate {
                year: 2024,
                month: 2,
                day: 29
            })
        );
        assert_eq!(item.grade, Some(4.75));
        assert_eq!(item.drop_on_top_elevation_ratio, 0.5);
        assert_eq!(item.icon.digest_base64.as_deref(), Some("AQIDBA=="));
        assert_eq!(
            item.plan_icon.as_ref().unwrap().digest_base64.as_deref(),
            Some("BQYHCA==")
        );
        assert_eq!(item.icon.digest.as_deref(), Some([1, 2, 3, 4].as_slice()));
        assert_eq!(
            item.plan_icon.as_ref().unwrap().digest.as_deref(),
            Some([5, 6, 7, 8].as_slice())
        );
        assert_eq!(item.model.digest_base64.as_deref(), Some("CQoLDA=="));
        assert_eq!(
            item.model.digest.as_deref(),
            Some([9, 10, 11, 12].as_slice())
        );
        assert!(item.model.multi_part);
        assert_eq!(item.model_size, Some(12_345));
        assert_eq!(
            item.model_rotation,
            Some(ModelRotation([
                [1.0, 0.0, 0.0],
                [0.0, 0.0, -1.0],
                [0.0, 1.0, 0.0]
            ]))
        );
        assert!(item.model_flags.contains(ModelFlags::SHOW_BACK_FACE));
        assert!(
            item.model_flags
                .contains(ModelFlags::HIDE_EDGE_COLOR_MATERIAL)
        );
        assert_eq!(item.price.as_ref().unwrap().as_str(), "0012.3400");
        assert_eq!(
            item.value_added_tax_percentage.as_ref().unwrap().as_str(),
            "2.0E+1"
        );
        assert_eq!(item.currency.as_deref(), Some("EUR"));
        assert!(!item.resizable);
        assert!(item.deformable);
        assert!(item.texturable);
        assert!(item.horizontally_rotatable);
    }

    #[test]
    fn light_material_names_and_shelf_boxes_are_typed() {
        let mut light_properties = mandatory_properties();
        for (key, value) in [
            ("lightSourceX#1", "25 75"),
            ("lightSourceY#1", "5 15"),
            ("lightSourceZ#1", "20 60"),
            ("lightSourceColor#1", "#FFFFFF 16711680"),
            ("lightSourceDiameter#1", "10 20"),
            ("lightSourceMaterialName#1", "bulb glow"),
        ] {
            light_properties.insert(key.to_owned(), value.to_owned());
        }
        let light = parse_item(Path::new("src"), &light_properties, 1)
            .unwrap()
            .light_properties
            .unwrap();
        assert_eq!(light.material_names, ["bulb", "glow"]);
        assert_eq!(light.sources[1].x_ratio, 0.75);
        assert_eq!(light.sources[1].y_ratio, 0.75);
        assert_eq!(light.sources[1].z_ratio, 0.75);
        assert_eq!(light.sources[1].diameter_ratio, Some(0.2));

        let mut shelf_properties = mandatory_properties();
        shelf_properties.insert("shelfElevations#1".to_owned(), "20 80".to_owned());
        shelf_properties.insert(
            "shelfBoxes#1".to_owned(),
            "0 0 0 100 20 40  10 2 40 90 18 80".to_owned(),
        );
        let shelf = parse_item(Path::new("src"), &shelf_properties, 1)
            .unwrap()
            .shelf_properties
            .unwrap();
        assert_eq!(shelf.elevation_ratios, [0.25, 1.0]);
        assert_eq!(shelf.boxes.len(), 2);
        assert_eq!(shelf.boxes[0].max_x_ratio, 1.0);
        assert_eq!(shelf.boxes[0].max_y_ratio, 1.0);
        assert_eq!(shelf.boxes[0].max_z_ratio, 0.5);
        assert_eq!(shelf.boxes[1].min_x_ratio, 0.1);
    }

    #[test]
    fn invalid_parallel_lists_dates_and_decimals_report_the_property() {
        let mut properties = mandatory_properties();
        properties.insert("lightSourceX#1".to_owned(), "1 2".to_owned());
        properties.insert("lightSourceY#1".to_owned(), "1".to_owned());
        properties.insert("lightSourceZ#1".to_owned(), "1 2".to_owned());
        properties.insert("lightSourceColor#1".to_owned(), "1 2".to_owned());
        assert!(matches!(
            parse_item(Path::new("src"), &properties, 1),
            Err(CatalogError::InvalidValueCount { ref key, .. }) if key == "lightSourceY#1"
        ));

        let mut properties = mandatory_properties();
        properties.insert("creationDate#1".to_owned(), "2023-02-29".to_owned());
        assert!(matches!(
            parse_item(Path::new("src"), &properties, 1),
            Err(CatalogError::InvalidDate { .. })
        ));

        let mut properties = mandatory_properties();
        properties.insert("price#1".to_owned(), "12 dollars".to_owned());
        assert!(matches!(
            parse_item(Path::new("src"), &properties, 1),
            Err(CatalogError::InvalidDecimal { .. })
        ));

        let mut properties = mandatory_properties();
        properties.insert("iconDigest#1".to_owned(), "not-base64".to_owned());
        let item = parse_item(Path::new("src"), &properties, 1).unwrap();
        assert_eq!(item.icon.digest_base64.as_deref(), Some("not-base64"));
        assert_eq!(item.icon.digest, None);
    }
}
