use std::collections::BTreeSet;

use sh3d_core::{Home, HomePieceOfFurniture, PropertyValue};

/// `HomePieceOfFurniture.SortableProperty` in source order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CsvColumn {
    CatalogId,
    Name,
    Description,
    Creator,
    License,
    Width,
    Height,
    Depth,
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
    Custom(String),
}

impl CsvColumn {
    pub fn from_java_name(value: &str) -> Option<Self> {
        Some(match value {
            "CATALOG_ID" => Self::CatalogId,
            "NAME" => Self::Name,
            "DESCRIPTION" => Self::Description,
            "CREATOR" => Self::Creator,
            "LICENSE" => Self::License,
            "WIDTH" => Self::Width,
            "HEIGHT" => Self::Height,
            "DEPTH" => Self::Depth,
            "X" => Self::X,
            "Y" => Self::Y,
            "ELEVATION" => Self::Elevation,
            "ANGLE" => Self::Angle,
            "LEVEL" => Self::Level,
            "MODEL_SIZE" => Self::ModelSize,
            "COLOR" => Self::Color,
            "TEXTURE" => Self::Texture,
            "MOVABLE" => Self::Movable,
            "DOOR_OR_WINDOW" => Self::DoorOrWindow,
            "VISIBLE" => Self::Visible,
            "PRICE" => Self::Price,
            "VALUE_ADDED_TAX_PERCENTAGE" => Self::ValueAddedTaxPercentage,
            "VALUE_ADDED_TAX" => Self::ValueAddedTax,
            "PRICE_VALUE_ADDED_TAX_INCLUDED" => Self::PriceValueAddedTaxIncluded,
            _ => return None,
        })
    }

    pub fn java_name(&self) -> &str {
        match self {
            Self::CatalogId => "CATALOG_ID",
            Self::Name => "NAME",
            Self::Description => "DESCRIPTION",
            Self::Creator => "CREATOR",
            Self::License => "LICENSE",
            Self::Width => "WIDTH",
            Self::Height => "HEIGHT",
            Self::Depth => "DEPTH",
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
            Self::Custom(name) => name,
        }
    }

    /// Whether the column holds a length rendered through `CsvLengthFormat`.
    pub fn is_length(&self) -> bool {
        matches!(
            self,
            Self::Width | Self::Height | Self::Depth | Self::X | Self::Y | Self::Elevation
        )
    }

    /// English header with the length unit appended to length columns, as the
    /// desktop furniture table shows it (for example `Width (cm)`).
    pub fn english_header_with_unit(&self, length_format: CsvLengthFormat) -> String {
        if self.is_length() {
            format!(
                "{} ({})",
                self.english_header(),
                length_format.unit_suffix()
            )
        } else {
            self.english_header().to_owned()
        }
    }

    pub fn english_header(&self) -> &str {
        match self {
            Self::CatalogId => "Reference",
            Self::Name => "Name",
            Self::Description => "Description",
            Self::Creator => "Creator",
            Self::License => "License",
            Self::Width => "Width",
            Self::Height => "Height",
            Self::Depth => "Depth",
            Self::X => "X",
            Self::Y => "Y",
            Self::Elevation => "Elevation",
            Self::Angle => "Angle",
            Self::Level => "Level",
            Self::ModelSize => "Model size (kB)",
            Self::Color => "Color",
            Self::Texture => "Texture",
            Self::Movable => "Movable",
            Self::DoorOrWindow => "Door/Window",
            Self::Visible => "Visible",
            Self::Price => "Price",
            Self::ValueAddedTaxPercentage => "VAT %",
            Self::ValueAddedTax => "VAT",
            Self::PriceValueAddedTaxIncluded => "Price incl. VAT",
            Self::Custom(name) => name,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CsvLengthFormat {
    /// Java centimeter formatter used for metric preferences.
    Centimeters,
    /// Java `INCH_DECIMALS`, forced for non-decimal-foot imperial preferences.
    DecimalInches,
    /// Java `FOOT_DECIMALS` preference.
    DecimalFeet,
    /// Java `MILLIMETER` preference: whole millimeters.
    Millimeters,
    /// Java `METER` preference: two to three fraction digits.
    Meters,
    /// Java `INCH` preference: feet and inches rounded to eighths.
    FeetAndInches,
    /// Java `INCH_FRACTION` preference: inches rounded to eighths.
    InchFractions,
}

impl CsvLengthFormat {
    /// Formats a centimeter length without unit, as table cells show it.
    pub fn format(self, value_cm: f32) -> String {
        format_length(value_cm, self)
    }

    /// Formats a centimeter length followed by its unit (`123.4 cm`); the
    /// foot/inch formats already carry their `'`/`"` marks.
    pub fn format_with_unit(self, value_cm: f32) -> String {
        let value = self.format(value_cm);
        match self {
            Self::FeetAndInches | Self::InchFractions => value,
            _ => format!("{value} {}", self.unit_suffix()),
        }
    }

    /// Short unit name shown next to length headers.
    pub const fn unit_suffix(self) -> &'static str {
        match self {
            Self::Centimeters => "cm",
            Self::DecimalInches => "in",
            Self::DecimalFeet => "ft",
            Self::Millimeters => "mm",
            Self::Meters => "m",
            Self::FeetAndInches | Self::InchFractions => "\"",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CsvOptions {
    pub columns: Vec<CsvColumn>,
    pub field_separator: char,
    pub line_separator: String,
    pub length_format: CsvLengthFormat,
    /// Matches the furniture table model: groups remain single rows unless the
    /// caller explicitly asks to flatten their children.
    pub flatten_groups: bool,
}

impl CsvOptions {
    pub fn from_home(home: &Home) -> Self {
        let columns = home
            .furniture_visible_property_names
            .iter()
            .filter_map(|name| CsvColumn::from_java_name(name))
            .collect::<Vec<_>>();
        Self {
            columns: if columns.is_empty() {
                vec![
                    CsvColumn::Name,
                    CsvColumn::Width,
                    CsvColumn::Depth,
                    CsvColumn::Height,
                    CsvColumn::Visible,
                ]
            } else {
                columns
            },
            field_separator: '\t',
            line_separator: if cfg!(windows) { "\r\n" } else { "\n" }.to_owned(),
            length_format: CsvLengthFormat::Centimeters,
            flatten_groups: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CsvReport {
    pub bytes: Vec<u8>,
    pub row_count: usize,
    pub unsupported_visible_properties: Vec<String>,
}

pub fn export_furniture_csv(home: &Home, options: &CsvOptions) -> CsvReport {
    let mut output = String::new();
    write_fields(
        &mut output,
        options.columns.iter().map(CsvColumn::english_header),
        options,
    );

    let rows = if options.flatten_groups {
        let mut rows = Vec::new();
        flatten(&home.furniture, &mut rows);
        rows
    } else {
        home.furniture.iter().collect()
    };
    for piece in &rows {
        let fields = options
            .columns
            .iter()
            .map(|column| furniture_field(home, piece, column, options.length_format))
            .collect::<Vec<_>>();
        write_fields(&mut output, fields.iter().map(String::as_str), options);
    }

    let represented = options
        .columns
        .iter()
        .map(CsvColumn::java_name)
        .collect::<BTreeSet<_>>();
    let unsupported_visible_properties = home
        .furniture_visible_property_names
        .iter()
        .filter(|name| {
            CsvColumn::from_java_name(name).is_none() && !represented.contains(name.as_str())
        })
        .cloned()
        .collect();
    CsvReport {
        bytes: output.into_bytes(),
        row_count: rows.len(),
        unsupported_visible_properties,
    }
}

fn flatten<'a>(pieces: &'a [HomePieceOfFurniture], output: &mut Vec<&'a HomePieceOfFurniture>) {
    for piece in pieces {
        output.push(piece);
        flatten(&piece.children, output);
    }
}

fn write_fields<'a>(
    output: &mut String,
    fields: impl IntoIterator<Item = &'a str>,
    options: &CsvOptions,
) {
    let mut first = true;
    for field in fields {
        if !first {
            output.push(options.field_separator);
        }
        first = false;
        // Deliberately unquoted: this is the observable Java table behavior.
        output.push_str(field);
    }
    output.push_str(&options.line_separator);
}

pub fn furniture_field(
    home: &Home,
    piece: &HomePieceOfFurniture,
    column: &CsvColumn,
    length_format: CsvLengthFormat,
) -> String {
    match column {
        CsvColumn::CatalogId => piece.catalog_id.clone().unwrap_or_default(),
        CsvColumn::Name => piece.name.clone(),
        CsvColumn::Description => piece.description.clone().unwrap_or_default(),
        CsvColumn::Creator => piece.creator.clone().unwrap_or_default(),
        CsvColumn::License => piece.license.clone().unwrap_or_default(),
        CsvColumn::Width => format_length(piece.width, length_format),
        CsvColumn::Height => format_length(piece.height, length_format),
        CsvColumn::Depth => format_length(piece.depth, length_format),
        CsvColumn::X => format_length(piece.x, length_format),
        CsvColumn::Y => format_length(piece.y, length_format),
        CsvColumn::Elevation => format_length(piece.elevation, length_format),
        CsvColumn::Angle => trim_decimal(f64::from(piece.angle.to_degrees()), 2),
        CsvColumn::Level => piece
            .level_id
            .as_ref()
            .and_then(|id| home.levels.iter().find(|level| &level.id == id))
            .map(|level| level.name.clone())
            .unwrap_or_default(),
        CsvColumn::ModelSize => piece
            .model_size
            .map(|size| trim_decimal(size as f64 / 1000.0, 1))
            .unwrap_or_default(),
        CsvColumn::Color => piece
            .color
            .map(|color| format!("#{:06x}", color & 0x00ff_ffff))
            .unwrap_or_default(),
        CsvColumn::Texture => piece
            .texture
            .as_ref()
            .map(|texture| texture.name.clone())
            .unwrap_or_default(),
        CsvColumn::Movable => piece.movable.to_string(),
        CsvColumn::DoorOrWindow => piece.door_or_window.to_string(),
        CsvColumn::Visible => piece.visible.to_string(),
        CsvColumn::Price => piece.price.clone().unwrap_or_default(),
        CsvColumn::ValueAddedTaxPercentage => {
            piece.value_added_tax_percentage.clone().unwrap_or_default()
        }
        CsvColumn::ValueAddedTax => decimal_product(
            piece.price.as_deref(),
            piece.value_added_tax_percentage.as_deref(),
            false,
        ),
        CsvColumn::PriceValueAddedTaxIncluded => decimal_product(
            piece.price.as_deref(),
            piece.value_added_tax_percentage.as_deref(),
            true,
        ),
        CsvColumn::Custom(name) => piece
            .properties
            .get(name)
            .map(|value| match value {
                PropertyValue::String(value) => value.clone(),
                PropertyValue::Content(value) => value.0.clone(),
            })
            .unwrap_or_default(),
    }
}

fn decimal_product(
    price: Option<&str>,
    tax_percentage: Option<&str>,
    include_price: bool,
) -> String {
    let Some(price) = price.and_then(|value| value.parse::<f64>().ok()) else {
        return String::new();
    };
    let Some(tax_percentage) = tax_percentage.and_then(|value| value.parse::<f64>().ok()) else {
        return String::new();
    };
    let tax = price * tax_percentage;
    trim_decimal(if include_price { price + tax } else { tax }, 2)
}

fn format_length(value_cm: f32, format: CsvLengthFormat) -> String {
    let (value, decimals) = match format {
        CsvLengthFormat::Centimeters => (value_cm, 1),
        CsvLengthFormat::DecimalInches => (value_cm / 2.54_f32, 3),
        CsvLengthFormat::DecimalFeet => (value_cm / 30.48_f32, 3),
        CsvLengthFormat::Millimeters => return trim_decimal(f64::from(value_cm) * 10.0, 0),
        CsvLengthFormat::Meters => return format_meters(f64::from(value_cm) / 100.0),
        CsvLengthFormat::FeetAndInches => return format_inch_eighths(value_cm, true),
        CsvLengthFormat::InchFractions => return format_inch_eighths(value_cm, false),
    };
    trim_decimal(f64::from(value), decimals)
}

/// Java's `#,##0.00#` meter pattern without grouping: 2 to 3 fraction digits.
fn format_meters(value: f64) -> String {
    let mut text = trim_decimal(value, 3);
    if !value.is_finite() {
        return text;
    }
    let fraction_digits = text
        .split_once('.')
        .map_or(0, |(_, fraction)| fraction.len());
    if fraction_digits == 0 {
        text.push('.');
    }
    for _ in fraction_digits..2 {
        text.push('0');
    }
    text
}

fn format_inch_eighths(value_cm: f32, foot_inch: bool) -> String {
    let eighths = (f64::from(value_cm) / 2.54 * 8.0).round() as i64;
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

fn trim_decimal(value: f64, decimals: usize) -> String {
    if !value.is_finite() {
        return value.to_string();
    }
    let mut value = format!("{value:.decimals$}");
    while value.ends_with('0') && value.contains('.') {
        value.pop();
    }
    if value.ends_with('.') {
        value.pop();
    }
    if value == "-0" { "0".to_owned() } else { value }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_home_matches_java_default_columns_and_line_shape() {
        let mut home = Home::default();
        let mut piece = HomePieceOfFurniture::new("piece", "Desk", 120.5, 60.0, 75.25);
        piece.visible = false;
        home.furniture.push(piece);
        let report = export_furniture_csv(&home, &CsvOptions::from_home(&home));
        assert_eq!(report.row_count, 1);
        let expected = format!(
            "Name\tWidth\tDepth\tHeight\tVisible{0}Desk\t120.5\t60\t75.2\tfalse{0}",
            if cfg!(windows) { "\r\n" } else { "\n" }
        );
        assert_eq!(report.bytes, expected.as_bytes());
    }

    #[test]
    fn source_columns_use_java_values_and_unquoted_tabs() {
        let mut home = Home::default();
        let mut piece = HomePieceOfFurniture::new("piece", "A\tB", 2.54, 30.48, 0.0);
        piece.catalog_id = Some("id".into());
        piece.color = Some(0xff12_ab34);
        piece
            .properties
            .insert("sku".into(), PropertyValue::String("42".into()));
        home.furniture.push(piece);
        let options = CsvOptions {
            columns: vec![
                CsvColumn::CatalogId,
                CsvColumn::Name,
                CsvColumn::Width,
                CsvColumn::Color,
                CsvColumn::Custom("sku".into()),
            ],
            length_format: CsvLengthFormat::DecimalInches,
            ..CsvOptions::from_home(&home)
        };
        let text = String::from_utf8(export_furniture_csv(&home, &options).bytes).unwrap();
        assert!(text.contains("id\tA\tB\t1\t#12ab34\t42"));
    }

    #[test]
    fn preference_length_formats_match_the_desktop_table() {
        let home = Home::default();
        let piece = HomePieceOfFurniture::new("piece", "Desk", 123.4, 30.48, 100.0);
        let width = |format| furniture_field(&home, &piece, &CsvColumn::Width, format);
        let depth = |format| furniture_field(&home, &piece, &CsvColumn::Depth, format);
        let height = |format| furniture_field(&home, &piece, &CsvColumn::Height, format);
        assert_eq!(width(CsvLengthFormat::Millimeters), "1234");
        assert_eq!(width(CsvLengthFormat::Centimeters), "123.4");
        assert_eq!(width(CsvLengthFormat::Meters), "1.234");
        assert_eq!(height(CsvLengthFormat::Meters), "1.00");
        assert_eq!(depth(CsvLengthFormat::FeetAndInches), "1'0\"");
        assert_eq!(width(CsvLengthFormat::FeetAndInches), "4'0⅝\"");
        assert_eq!(width(CsvLengthFormat::InchFractions), "48⅝\"");
        assert_eq!(depth(CsvLengthFormat::DecimalFeet), "1");
        assert_eq!(
            CsvColumn::Width.english_header_with_unit(CsvLengthFormat::Meters),
            "Width (m)"
        );
        assert_eq!(
            CsvColumn::Name.english_header_with_unit(CsvLengthFormat::Meters),
            "Name"
        );
        assert_eq!(
            CsvLengthFormat::Centimeters.format_with_unit(123.4),
            "123.4 cm"
        );
        assert_eq!(
            CsvLengthFormat::FeetAndInches.format_with_unit(30.48),
            "1'0\""
        );
    }
}
