use std::path::PathBuf;

/// Every built-in furniture key recognized by
/// `DefaultFurnitureCatalog.PropertyKey` at source revision r9047.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PropertyKey {
    Id,
    Name,
    Description,
    Information,
    License,
    Tags,
    CreationDate,
    Grade,
    Category,
    Icon,
    IconDigest,
    PlanIcon,
    PlanIconDigest,
    Model,
    ModelSize,
    ModelDigest,
    MultiPartModel,
    Width,
    Depth,
    Height,
    Movable,
    DoorOrWindow,
    DoorOrWindowCutOutShape,
    DoorOrWindowWallThickness,
    DoorOrWindowWallDistance,
    DoorOrWindowWallCutOutOnBothSides,
    DoorOrWindowWidthDepthDeformable,
    DoorOrWindowSashXAxis,
    DoorOrWindowSashYAxis,
    DoorOrWindowSashWidth,
    DoorOrWindowSashStartAngle,
    DoorOrWindowSashEndAngle,
    LightSourceX,
    LightSourceY,
    LightSourceZ,
    LightSourceColor,
    LightSourceDiameter,
    LightSourceMaterialName,
    StaircaseCutOutShape,
    Elevation,
    DropOnTopElevation,
    ShelfElevations,
    ShelfBoxes,
    ModelRotation,
    ModelFlags,
    Creator,
    Resizable,
    Deformable,
    Texturable,
    HorizontallyRotatable,
    Price,
    ValueAddedTaxPercentage,
    Currency,
}

impl PropertyKey {
    pub const ALL: &[Self] = &[
        Self::Id,
        Self::Name,
        Self::Description,
        Self::Information,
        Self::License,
        Self::Tags,
        Self::CreationDate,
        Self::Grade,
        Self::Category,
        Self::Icon,
        Self::IconDigest,
        Self::PlanIcon,
        Self::PlanIconDigest,
        Self::Model,
        Self::ModelSize,
        Self::ModelDigest,
        Self::MultiPartModel,
        Self::Width,
        Self::Depth,
        Self::Height,
        Self::Movable,
        Self::DoorOrWindow,
        Self::DoorOrWindowCutOutShape,
        Self::DoorOrWindowWallThickness,
        Self::DoorOrWindowWallDistance,
        Self::DoorOrWindowWallCutOutOnBothSides,
        Self::DoorOrWindowWidthDepthDeformable,
        Self::DoorOrWindowSashXAxis,
        Self::DoorOrWindowSashYAxis,
        Self::DoorOrWindowSashWidth,
        Self::DoorOrWindowSashStartAngle,
        Self::DoorOrWindowSashEndAngle,
        Self::LightSourceX,
        Self::LightSourceY,
        Self::LightSourceZ,
        Self::LightSourceColor,
        Self::LightSourceDiameter,
        Self::LightSourceMaterialName,
        Self::StaircaseCutOutShape,
        Self::Elevation,
        Self::DropOnTopElevation,
        Self::ShelfElevations,
        Self::ShelfBoxes,
        Self::ModelRotation,
        Self::ModelFlags,
        Self::Creator,
        Self::Resizable,
        Self::Deformable,
        Self::Texturable,
        Self::HorizontallyRotatable,
        Self::Price,
        Self::ValueAddedTaxPercentage,
        Self::Currency,
    ];

    pub const fn prefix(self) -> &'static str {
        match self {
            Self::Id => "id",
            Self::Name => "name",
            Self::Description => "description",
            Self::Information => "information",
            Self::License => "license",
            Self::Tags => "tags",
            Self::CreationDate => "creationDate",
            Self::Grade => "grade",
            Self::Category => "category",
            Self::Icon => "icon",
            Self::IconDigest => "iconDigest",
            Self::PlanIcon => "planIcon",
            Self::PlanIconDigest => "planIconDigest",
            Self::Model => "model",
            Self::ModelSize => "modelSize",
            Self::ModelDigest => "modelDigest",
            Self::MultiPartModel => "multiPartModel",
            Self::Width => "width",
            Self::Depth => "depth",
            Self::Height => "height",
            Self::Movable => "movable",
            Self::DoorOrWindow => "doorOrWindow",
            Self::DoorOrWindowCutOutShape => "doorOrWindowCutOutShape",
            Self::DoorOrWindowWallThickness => "doorOrWindowWallThickness",
            Self::DoorOrWindowWallDistance => "doorOrWindowWallDistance",
            Self::DoorOrWindowWallCutOutOnBothSides => "doorOrWindowWallCutOutOnBothSides",
            Self::DoorOrWindowWidthDepthDeformable => "doorOrWindowWidthDepthDeformable",
            Self::DoorOrWindowSashXAxis => "doorOrWindowSashXAxis",
            Self::DoorOrWindowSashYAxis => "doorOrWindowSashYAxis",
            Self::DoorOrWindowSashWidth => "doorOrWindowSashWidth",
            Self::DoorOrWindowSashStartAngle => "doorOrWindowSashStartAngle",
            Self::DoorOrWindowSashEndAngle => "doorOrWindowSashEndAngle",
            Self::LightSourceX => "lightSourceX",
            Self::LightSourceY => "lightSourceY",
            Self::LightSourceZ => "lightSourceZ",
            Self::LightSourceColor => "lightSourceColor",
            Self::LightSourceDiameter => "lightSourceDiameter",
            Self::LightSourceMaterialName => "lightSourceMaterialName",
            Self::StaircaseCutOutShape => "staircaseCutOutShape",
            Self::Elevation => "elevation",
            Self::DropOnTopElevation => "dropOnTopElevation",
            Self::ShelfElevations => "shelfElevations",
            Self::ShelfBoxes => "shelfBoxes",
            Self::ModelRotation => "modelRotation",
            Self::ModelFlags => "modelFlags",
            Self::Creator => "creator",
            Self::Resizable => "resizable",
            Self::Deformable => "deformable",
            Self::Texturable => "texturable",
            Self::HorizontallyRotatable => "horizontallyRotatable",
            Self::Price => "price",
            Self::ValueAddedTaxPercentage => "valueAddedTaxPercentage",
            Self::Currency => "currency",
        }
    }

    pub fn from_prefix(prefix: &str) -> Option<Self> {
        Self::ALL
            .iter()
            .copied()
            .find(|candidate| candidate.prefix() == prefix)
    }

    pub fn indexed(self, index: usize) -> String {
        format!("{}#{index}", self.prefix())
    }
}

/// The physical location of content referenced by a catalog property.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CatalogContentLocator {
    /// A resource resolved against the Sweet Home 3D source tree.
    SourceFile(PathBuf),
    /// A resource stored in an external SH3F / SH3T ZIP or JAR file.
    ArchiveEntry {
        archive_path: PathBuf,
        entry: String,
    },
    /// An absolute URL used directly by the Java catalog loader.
    Url(String),
}

/// A catalog resource reference and its resolved physical location.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CatalogContent {
    /// Value stored in the Java properties bundle.
    pub resource: String,
    /// Path resolved against the injected Sweet Home 3D `src` root. Archive
    /// entries and external URL resources don't have a standalone local path.
    pub source_path: Option<PathBuf>,
    /// Typed content location. This avoids callers having to reconstruct Java
    /// `jar:` URLs or guess whether `resource` is local or remote.
    pub locator: CatalogContentLocator,
    /// Optional Base64 SHA-1 digest. Java ignores malformed digests, so the
    /// source representation is retained without making loading depend on it.
    pub digest_base64: Option<String>,
    /// Decoded digest bytes, or `None` when the optional source digest is
    /// malformed (the same failure policy as the Java loader).
    pub digest: Option<Vec<u8>>,
    /// Whether sibling files beside this model are required too.
    pub multi_part: bool,
}

/// The type declared for an external Sweet Home 3D library.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CatalogLibraryKind {
    Furniture,
    Textures,
    Language,
}

/// Metadata read from the unindexed properties in a plugin library bundle.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CatalogLibrary {
    pub location: PathBuf,
    pub kind: CatalogLibraryKind,
    pub id: Option<String>,
    pub name: Option<String>,
    pub description: Option<String>,
    pub version: Option<String>,
    pub license: Option<String>,
    pub provider: Option<String>,
}

/// Every texture key recognized by
/// `DefaultTexturesCatalog.PropertyKey` at source revision r9047.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TexturePropertyKey {
    Id,
    Name,
    Category,
    Image,
    ImageDigest,
    Width,
    Height,
    Creator,
}

impl TexturePropertyKey {
    pub const ALL: &[Self] = &[
        Self::Id,
        Self::Name,
        Self::Category,
        Self::Image,
        Self::ImageDigest,
        Self::Width,
        Self::Height,
        Self::Creator,
    ];

    pub const fn prefix(self) -> &'static str {
        match self {
            Self::Id => "id",
            Self::Name => "name",
            Self::Category => "category",
            Self::Image => "image",
            Self::ImageDigest => "imageDigest",
            Self::Width => "width",
            Self::Height => "height",
            Self::Creator => "creator",
        }
    }

    pub fn from_prefix(prefix: &str) -> Option<Self> {
        Self::ALL
            .iter()
            .copied()
            .find(|candidate| candidate.prefix() == prefix)
    }

    pub fn indexed(self, index: usize) -> String {
        format!("{}#{index}", self.prefix())
    }
}

/// A texture from an external SH3T library.
#[derive(Debug, Clone, PartialEq)]
pub struct CatalogTexture {
    pub index: usize,
    pub id: Option<String>,
    pub name: String,
    pub category: String,
    pub image: CatalogContent,
    pub width: f32,
    pub height: f32,
    pub creator: Option<String>,
}

/// A category view over an external texture catalog.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextureCategory {
    pub name: String,
    pub texture_positions: Vec<usize>,
}

/// Furniture projected from one or more external SH3F libraries.
#[derive(Debug, Clone, PartialEq)]
pub struct FurnitureLibraryCatalog {
    /// Java inserts every processed library at position zero.
    pub libraries: Vec<CatalogLibrary>,
    /// Items retain library processing order and one-based bundle indices.
    pub items: Vec<crate::CatalogItem>,
    pub categories: Vec<crate::CatalogCategory>,
    pub unsupported_property_prefixes: std::collections::BTreeSet<String>,
}

/// Textures projected from one or more external SH3T libraries.
#[derive(Debug, Clone, PartialEq)]
pub struct TextureLibraryCatalog {
    /// Java inserts every processed library at position zero.
    pub libraries: Vec<CatalogLibrary>,
    /// Textures retain library processing order and one-based bundle indices.
    pub textures: Vec<CatalogTexture>,
    pub categories: Vec<TextureCategory>,
    pub unsupported_property_prefixes: std::collections::BTreeSet<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CatalogDate {
    pub year: u16,
    pub month: u8,
    pub day: u8,
}

/// An exact Java `BigDecimal(String)` source representation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecimalValue(String);

impl DecimalValue {
    pub(crate) fn new_unchecked(value: String) -> Self {
        Self(value)
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ModelRotation(pub [[f32; 3]; 3]);

/// A named 3×4 affine matrix from the catalog-only mannequin preset data.
#[derive(Debug, Clone, PartialEq)]
pub struct ModelTransformation {
    pub name: String,
    pub matrix: [[f32; 4]; 3],
}

#[derive(Debug, Clone, PartialEq)]
pub struct ModelTransformationPreset {
    pub name: String,
    pub transformations: Vec<ModelTransformation>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ModelFlags(pub i32);

impl ModelFlags {
    pub const SHOW_BACK_FACE: i32 = 0x01;
    pub const HIDE_EDGE_COLOR_MATERIAL: i32 = 0x02;

    pub fn contains(self, flag: i32) -> bool {
        self.0 & flag == flag
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DoorOrWindowSash {
    pub x_axis_ratio: f32,
    pub y_axis_ratio: f32,
    pub width_ratio: f32,
    pub start_angle_radians: f32,
    pub end_angle_radians: f32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct DoorOrWindowProperties {
    pub cut_out_shape: Option<String>,
    pub wall_thickness_ratio: f32,
    pub wall_distance_ratio: f32,
    pub wall_cut_out_on_both_sides: bool,
    pub width_depth_deformable: bool,
    pub sashes: Vec<DoorOrWindowSash>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CatalogLightSource {
    pub x_ratio: f32,
    pub y_ratio: f32,
    pub z_ratio: f32,
    pub color: u32,
    pub diameter_ratio: Option<f32>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct LightProperties {
    pub sources: Vec<CatalogLightSource>,
    pub material_names: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ShelfBox {
    pub min_x_ratio: f32,
    pub min_y_ratio: f32,
    pub min_z_ratio: f32,
    pub max_x_ratio: f32,
    pub max_y_ratio: f32,
    pub max_z_ratio: f32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ShelfProperties {
    pub elevation_ratios: Vec<f32>,
    pub boxes: Vec<ShelfBox>,
}
