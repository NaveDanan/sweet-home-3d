//! Lossless CSV, XYZ, and ASCII DXF survey import.

use crate::issue::{IssueCode, TerrainIssue, sort_issues};
use sh3d_core::ObjectId;
use sh3d_core::terrain::{
    Breakline, Contour, ElevatedPoint, ImportSettings, LayerRole, LengthUnit,
    MAX_SURVEY_SOURCE_BYTES, PlanPath, PlanPoint, ReferenceKind, ReferenceLine, SurveyDatum,
    SurveyFormat, SurveyImportRecord, SurveyPoint, Terrain, TerrainSource,
};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

const MAX_ENTITY_COUNT: usize = 2_000_000;

#[derive(Debug, Clone, PartialEq)]
pub struct ImportStats {
    pub point_count: usize,
    pub contour_count: usize,
    pub breakline_count: usize,
    pub reference_count: usize,
    pub excluded_count: usize,
    /// Bounds in the units and coordinate system of the imported file.
    pub survey_min: [f64; 3],
    pub survey_max: [f64; 3],
    pub model_min: PlanPoint,
    pub model_max: PlanPoint,
    pub elevation_min_cm: f64,
    pub elevation_max_cm: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct LayerInfo {
    pub name: String,
    pub entity_counts: BTreeMap<String, usize>,
    pub suggested_role: LayerRole,
    pub role: LayerRole,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ImportPreview {
    pub record: SurveyImportRecord,
    pub source: TerrainSource,
    pub stats: ImportStats,
    pub layers: Vec<LayerInfo>,
    pub issues: Vec<TerrainIssue>,
}

/// Detects a survey format from the extension, then from a small content signature.
pub fn detect_format(file_name: &str, content: &str) -> SurveyFormat {
    let extension = file_name
        .rsplit_once('.')
        .map(|(_, extension)| extension.to_ascii_lowercase());
    match extension.as_deref() {
        Some("dxf") => return SurveyFormat::Dxf,
        Some("xyz") => return SurveyFormat::Xyz,
        Some("csv") => return SurveyFormat::Csv,
        _ => {}
    }

    let prefix = content
        .chars()
        .take(4096)
        .collect::<String>()
        .to_ascii_uppercase();
    if prefix.contains("SECTION") && (prefix.contains("ENTITIES") || prefix.contains("HEADER")) {
        SurveyFormat::Dxf
    } else if detect_delimiter(content).is_none() {
        SurveyFormat::Xyz
    } else {
        SurveyFormat::Csv
    }
}

/// Detects delimiters, an optional header, likely point columns, and DXF units.
pub fn detect_settings(format: SurveyFormat, content: &str) -> ImportSettings {
    let mut settings = ImportSettings::default();
    if format == SurveyFormat::Dxf {
        if let Some(unit) = detect_dxf_units(content) {
            settings.units = unit;
        }
        return settings;
    }

    settings.delimiter = detect_delimiter(content);
    let Some(first_line) = content.lines().find(|line| !is_skipped_line(line)) else {
        return settings;
    };
    let fields = split_fields(first_line, settings.delimiter);
    let mut recognized = 0;
    let mut x = None;
    let mut y = None;
    let mut z = None;
    let mut code = None;
    for (index, field) in fields.iter().enumerate() {
        match normalized_heading(field).as_str() {
            "x" | "e" | "east" | "easting" => {
                x = Some(index);
                recognized += 1;
            }
            "y" | "n" | "north" | "northing" => {
                y = Some(index);
                recognized += 1;
            }
            "z" | "h" | "height" | "elev" | "elevation" | "level" | "rl" => {
                z = Some(index);
                recognized += 1;
            }
            "code" | "codes" | "desc" | "description" | "name" => {
                code = Some(index);
                recognized += 1;
            }
            _ => {}
        }
    }
    settings.has_header = recognized >= 2
        || fields
            .iter()
            .take(3)
            .any(|field| parse_number(field, settings.delimiter).is_none());
    if settings.has_header {
        settings.x_column = x.unwrap_or(0);
        settings.y_column = y.unwrap_or(1);
        settings.z_column = z.unwrap_or(2);
        settings.code_column = code;
    }
    settings
}

pub fn preview(
    file_name: &str,
    content: &str,
    format: SurveyFormat,
    settings: &ImportSettings,
    datum: &SurveyDatum,
    target: Option<&Terrain>,
) -> Result<ImportPreview, TerrainIssue> {
    validate_input(content, datum)?;
    let mut ids = IdAllocator::new(target);
    let record = SurveyImportRecord {
        id: ids.allocate("imp"),
        file_name: file_name.to_owned(),
        format,
        settings: settings.clone(),
        content: content.to_owned(),
    };
    preview_record(record, datum, target, ids)
}

/// Rebuilds imported objects from the raw text and settings embedded in a record.
pub fn reimport(
    record: &SurveyImportRecord,
    datum: &SurveyDatum,
    target: Option<&Terrain>,
) -> Result<ImportPreview, TerrainIssue> {
    validate_input(&record.content, datum)?;
    let mut ids = IdAllocator::new(target);
    ids.reserve(&record.id);
    preview_record(record.clone(), datum, target, ids)
}

fn preview_record(
    record: SurveyImportRecord,
    datum: &SurveyDatum,
    _target: Option<&Terrain>,
    ids: IdAllocator,
) -> Result<ImportPreview, TerrainIssue> {
    let mut import_datum = datum.clone();
    // The file values and the datum origin are interpreted in the selected import unit.
    import_datum.survey_units = record.settings.units;
    match record.format {
        SurveyFormat::Csv | SurveyFormat::Xyz => parse_delimited(record, &import_datum, ids),
        SurveyFormat::Dxf => parse_dxf(record, &import_datum, ids),
    }
}

fn validate_input(content: &str, datum: &SurveyDatum) -> Result<(), TerrainIssue> {
    if content.len() > MAX_SURVEY_SOURCE_BYTES {
        return Err(TerrainIssue::error(
            IssueCode::ParseError,
            format!(
                "Survey source is {} bytes; the maximum is {} bytes",
                content.len(),
                MAX_SURVEY_SOURCE_BYTES
            ),
        ));
    }
    if !datum.is_valid() {
        return Err(TerrainIssue::error(
            IssueCode::NonFinite,
            "The survey datum contains a non-finite or invalid value",
        ));
    }
    Ok(())
}

fn parse_delimited(
    record: SurveyImportRecord,
    datum: &SurveyDatum,
    mut ids: IdAllocator,
) -> Result<ImportPreview, TerrainIssue> {
    let delimiter = record
        .settings
        .delimiter
        .or_else(|| detect_delimiter(&record.content));
    let mut source = TerrainSource::default();
    let mut issues = Vec::new();
    let mut bounds = Bounds::default();
    let mut excluded_count = 0;
    let mut entity_count = 0usize;
    let mut first_data_row = true;
    let mut seen = HashMap::<(u64, u64, u64), (ObjectId, usize)>::new();
    let mut observations = Vec::new();

    for (line_index, line) in record.content.lines().enumerate() {
        let line_number = line_index + 1;
        if is_skipped_line(line) {
            continue;
        }
        if record.settings.has_header && first_data_row {
            first_data_row = false;
            continue;
        }
        first_data_row = false;
        entity_count += 1;
        if entity_count > MAX_ENTITY_COUNT {
            return Err(TerrainIssue::error(
                IssueCode::ParseError,
                format!("Survey file exceeds the maximum of {MAX_ENTITY_COUNT} records"),
            ));
        }
        let fields = split_fields(line, delimiter);
        let required = record
            .settings
            .x_column
            .max(record.settings.y_column)
            .max(record.settings.z_column);
        if required >= fields.len() {
            let code = if record.settings.z_column >= fields.len() {
                IssueCode::MissingElevation
            } else {
                IssueCode::ParseError
            };
            issues.push(TerrainIssue::warning(
                code,
                format!("Line {line_number} does not contain all mapped coordinate columns"),
            ));
            continue;
        }
        let Some(mut x) = parse_number(fields[record.settings.x_column], delimiter) else {
            issues.push(TerrainIssue::warning(
                IssueCode::ParseError,
                format!("Line {line_number} has a missing or non-numeric X/easting value"),
            ));
            continue;
        };
        let Some(mut y) = parse_number(fields[record.settings.y_column], delimiter) else {
            issues.push(TerrainIssue::warning(
                IssueCode::ParseError,
                format!("Line {line_number} has a missing or non-numeric Y/northing value"),
            ));
            continue;
        };
        let Some(z) = parse_number(fields[record.settings.z_column], delimiter) else {
            issues.push(TerrainIssue::warning(
                IssueCode::MissingElevation,
                format!("Line {line_number} has a missing or non-numeric elevation"),
            ));
            continue;
        };
        if !x.is_finite() || !y.is_finite() || !z.is_finite() {
            issues.push(TerrainIssue::warning(
                IssueCode::NonFinite,
                format!("Line {line_number} contains a non-finite coordinate"),
            ));
            continue;
        }
        if record.settings.swap_xy {
            std::mem::swap(&mut x, &mut y);
        }
        let code = record
            .settings
            .code_column
            .and_then(|column| fields.get(column))
            .map(|value| value.trim().to_owned())
            .unwrap_or_default();
        if record
            .settings
            .excluded_codes
            .iter()
            .any(|excluded| excluded.eq_ignore_ascii_case(&code))
        {
            excluded_count += 1;
            continue;
        }

        let raw = [x, y, z];
        let model = datum.survey_to_model(x, y, z);
        if !model.is_finite() {
            issues.push(TerrainIssue::warning(
                IssueCode::NonFinite,
                format!("Line {line_number} transforms to a non-finite model coordinate"),
            ));
            continue;
        }
        let key = point_key(model);
        if let Some((original, original_line)) = seen.get(&key) {
            issues.push(
                TerrainIssue::warning(
                    IssueCode::DuplicatePoint,
                    format!(
                        "Line {line_number} duplicates the identical survey point on line {original_line}; only the first was imported"
                    ),
                )
                .with_objects([original.clone()])
                .at(model.plan()),
            );
            continue;
        }

        let id = ids.allocate("p");
        seen.insert(key, (id.clone(), line_number));
        bounds.add(raw, model);
        observations.push(Observation {
            point: model,
            object: id.clone(),
            line: Some(line_number),
        });
        source.points.push(SurveyPoint {
            id,
            position: model,
            code,
            enabled: true,
            source: Some(record.id.clone()),
        });
    }

    validate_observations(&source, &observations, &mut issues);
    finish_preview(record, source, bounds, excluded_count, Vec::new(), issues)
}

#[derive(Debug, Clone)]
struct DxfPair {
    code: i32,
    value: String,
    line: usize,
}

#[derive(Debug, Clone)]
enum RawEntity {
    Point {
        layer: String,
        point: [f64; 3],
        line: usize,
    },
    Polyline {
        entity_type: String,
        layer: String,
        points: Vec<[f64; 3]>,
        closed: bool,
        line: usize,
    },
    Face {
        layer: String,
        points: Vec<[f64; 3]>,
        line: usize,
    },
}

impl RawEntity {
    fn layer(&self) -> &str {
        match self {
            Self::Point { layer, .. } | Self::Polyline { layer, .. } | Self::Face { layer, .. } => {
                layer
            }
        }
    }
    fn is_point_like(&self) -> bool {
        matches!(self, Self::Point { .. } | Self::Face { .. })
    }
}

#[derive(Debug, Default)]
struct LayerAggregate {
    entity_counts: BTreeMap<String, usize>,
    has_points: bool,
    has_lines: bool,
}

#[derive(Debug, Default)]
struct UnsupportedSummary {
    count: usize,
    layers: BTreeSet<String>,
}

#[derive(Debug, Default)]
struct ParsedDxf {
    entities: Vec<RawEntity>,
    layers: BTreeMap<String, LayerAggregate>,
    unsupported: BTreeMap<String, UnsupportedSummary>,
    insunits: Option<LengthUnit>,
    issues: Vec<TerrainIssue>,
}

fn parse_dxf(
    record: SurveyImportRecord,
    datum: &SurveyDatum,
    mut ids: IdAllocator,
) -> Result<ImportPreview, TerrainIssue> {
    if record
        .content
        .trim_start_matches('\u{feff}')
        .starts_with("AutoCAD Binary DXF")
    {
        return Err(TerrainIssue::error(
            IssueCode::ParseError,
            "Binary DXF is not supported; save or export the drawing as ASCII DXF",
        ));
    }

    let mut parsed = parse_ascii_dxf(&record.content)?;
    if let Some(insunits) = parsed.insunits
        && insunits != record.settings.units
    {
        parsed.issues.push(TerrainIssue::warning(
            IssueCode::ParseError,
            format!(
                "DXF $INSUNITS suggests {}, but import settings specify {}; import settings were used",
                insunits.label(),
                record.settings.units.label()
            ),
        ));
    }
    for (entity_type, unsupported) in &parsed.unsupported {
        let layers = unsupported
            .layers
            .iter()
            .cloned()
            .collect::<Vec<_>>()
            .join(", ");
        parsed.issues.push(TerrainIssue::warning(
            IssueCode::UnsupportedEntity,
            format!(
                "Unsupported DXF entity {entity_type}: {} occurrence(s) on layer(s) {}",
                unsupported.count,
                if layers.is_empty() {
                    "<unknown>"
                } else {
                    &layers
                }
            ),
        ));
    }

    let layers = parsed
        .layers
        .iter()
        .map(|(name, aggregate)| {
            let suggested_role =
                suggested_layer_role(name, aggregate.has_points, aggregate.has_lines);
            let role = configured_layer_role(&record.settings, name).unwrap_or(suggested_role);
            LayerInfo {
                name: name.clone(),
                entity_counts: aggregate.entity_counts.clone(),
                suggested_role,
                role,
            }
        })
        .collect::<Vec<_>>();
    let roles = layers
        .iter()
        .map(|layer| (layer.name.clone(), layer.role))
        .collect::<BTreeMap<_, _>>();

    let mut source = TerrainSource::default();
    let mut bounds = Bounds::default();
    let mut excluded_count = 0;
    let mut issues = parsed.issues;
    let mut seen_points = HashMap::<(u64, u64, u64), (ObjectId, usize)>::new();
    let mut observations = Vec::new();

    for entity in parsed.entities {
        let role = roles.get(entity.layer()).copied().unwrap_or_else(|| {
            suggested_layer_role(
                entity.layer(),
                entity.is_point_like(),
                !entity.is_point_like(),
            )
        });
        if role == LayerRole::Ignore {
            excluded_count += 1;
            continue;
        }
        match entity {
            RawEntity::Point { layer, point, line } => {
                add_dxf_point(
                    point,
                    &layer,
                    line,
                    &record,
                    datum,
                    &mut ids,
                    &mut source,
                    &mut bounds,
                    &mut seen_points,
                    &mut observations,
                    &mut issues,
                );
            }
            RawEntity::Face {
                layer,
                points,
                line,
            } => {
                for point in points {
                    add_dxf_point(
                        point,
                        &layer,
                        line,
                        &record,
                        datum,
                        &mut ids,
                        &mut source,
                        &mut bounds,
                        &mut seen_points,
                        &mut observations,
                        &mut issues,
                    );
                }
            }
            RawEntity::Polyline {
                entity_type,
                layer,
                points,
                closed,
                line,
            } => {
                if points.len() < 2 {
                    issues.push(TerrainIssue::warning(
                        IssueCode::DegenerateGeometry,
                        format!(
                            "DXF {entity_type} on layer '{layer}' at line {line} has fewer than two usable vertices"
                        ),
                    ));
                    continue;
                }
                let model = points
                    .iter()
                    .map(|point| datum.survey_to_model(point[0], point[1], point[2]))
                    .collect::<Vec<_>>();
                if model.iter().any(|point| !point.is_finite()) {
                    issues.push(TerrainIssue::warning(
                        IssueCode::NonFinite,
                        format!(
                            "DXF {entity_type} on layer '{layer}' at line {line} transforms to a non-finite coordinate"
                        ),
                    ));
                    continue;
                }

                match role {
                    LayerRole::Points => {
                        for point in points {
                            add_dxf_point(
                                point,
                                &layer,
                                line,
                                &record,
                                datum,
                                &mut ids,
                                &mut source,
                                &mut bounds,
                                &mut seen_points,
                                &mut observations,
                                &mut issues,
                            );
                        }
                    }
                    LayerRole::Contours => {
                        let constant = points
                            .iter()
                            .skip(1)
                            .all(|point| nearly_equal(point[2], points[0][2]));
                        if constant {
                            let id = ids.allocate("c");
                            for (raw, transformed) in points.iter().zip(&model) {
                                bounds.add(*raw, *transformed);
                                observations.push(Observation {
                                    point: *transformed,
                                    object: id.clone(),
                                    line: Some(line),
                                });
                            }
                            source.contours.push(Contour {
                                id,
                                elevation: model[0].z,
                                path: PlanPath {
                                    points: model.iter().map(|point| point.plan()).collect(),
                                    closed,
                                    smooth: false,
                                },
                                enabled: true,
                                source: Some(record.id.clone()),
                            });
                        } else {
                            let id = ids.allocate("b");
                            issues.push(
                                TerrainIssue::warning(
                                    IssueCode::UnsupportedEntity,
                                    format!(
                                        "DXF {entity_type} on contour layer '{layer}' at line {line} has varying elevations; it was imported as a breakline"
                                    ),
                                )
                                .with_objects([id.clone()]),
                            );
                            add_breakline(
                                id,
                                &record,
                                &points,
                                model,
                                line,
                                &mut source,
                                &mut bounds,
                                &mut observations,
                            );
                        }
                    }
                    LayerRole::Breaklines => {
                        let id = ids.allocate("b");
                        add_breakline(
                            id,
                            &record,
                            &points,
                            model,
                            line,
                            &mut source,
                            &mut bounds,
                            &mut observations,
                        );
                    }
                    LayerRole::Reference | LayerRole::SurveyBoundary => {
                        let id = ids.allocate("r");
                        for (raw, transformed) in points.iter().zip(&model) {
                            bounds.add(*raw, *transformed);
                        }
                        source.reference_lines.push(ReferenceLine {
                            id,
                            kind: if role == LayerRole::SurveyBoundary {
                                ReferenceKind::SurveyBoundary
                            } else {
                                ReferenceKind::Linework
                            },
                            layer,
                            points: model,
                            closed,
                            source: Some(record.id.clone()),
                        });
                    }
                    LayerRole::Ignore => {}
                }
            }
        }
    }

    validate_observations(&source, &observations, &mut issues);
    finish_preview(record, source, bounds, excluded_count, layers, issues)
}

#[allow(clippy::too_many_arguments)]
fn add_dxf_point(
    raw: [f64; 3],
    layer: &str,
    line: usize,
    record: &SurveyImportRecord,
    datum: &SurveyDatum,
    ids: &mut IdAllocator,
    source: &mut TerrainSource,
    bounds: &mut Bounds,
    seen: &mut HashMap<(u64, u64, u64), (ObjectId, usize)>,
    observations: &mut Vec<Observation>,
    issues: &mut Vec<TerrainIssue>,
) {
    let model = datum.survey_to_model(raw[0], raw[1], raw[2]);
    if !model.is_finite() {
        issues.push(TerrainIssue::warning(
            IssueCode::NonFinite,
            format!("DXF point on layer '{layer}' at line {line} is non-finite"),
        ));
        return;
    }
    let key = point_key(model);
    if let Some((original, original_line)) = seen.get(&key) {
        issues.push(
            TerrainIssue::warning(
                IssueCode::DuplicatePoint,
                format!(
                    "DXF point at line {line} duplicates the point at line {original_line}; only the first was imported"
                ),
            )
            .with_objects([original.clone()])
            .at(model.plan()),
        );
        return;
    }
    let id = ids.allocate("p");
    seen.insert(key, (id.clone(), line));
    bounds.add(raw, model);
    observations.push(Observation {
        point: model,
        object: id.clone(),
        line: Some(line),
    });
    source.points.push(SurveyPoint {
        id,
        position: model,
        code: layer.to_owned(),
        enabled: true,
        source: Some(record.id.clone()),
    });
}

#[allow(clippy::too_many_arguments)]
fn add_breakline(
    id: ObjectId,
    record: &SurveyImportRecord,
    raw: &[[f64; 3]],
    model: Vec<ElevatedPoint>,
    line: usize,
    source: &mut TerrainSource,
    bounds: &mut Bounds,
    observations: &mut Vec<Observation>,
) {
    for (raw, transformed) in raw.iter().zip(&model) {
        bounds.add(*raw, *transformed);
        observations.push(Observation {
            point: *transformed,
            object: id.clone(),
            line: Some(line),
        });
    }
    source.breaklines.push(Breakline {
        id,
        points: model,
        enabled: true,
        source: Some(record.id.clone()),
    });
}

fn parse_ascii_dxf(content: &str) -> Result<ParsedDxf, TerrainIssue> {
    let mut parsed = ParsedDxf::default();
    let pairs = parse_dxf_pairs(content, &mut parsed.issues);
    let mut i = 0;
    let mut entity_count = 0usize;
    while i < pairs.len() {
        if pairs[i].code == 0
            && pairs[i].value.eq_ignore_ascii_case("SECTION")
            && pairs.get(i + 1).is_some_and(|pair| pair.code == 2)
        {
            let section_name = pairs[i + 1].value.to_ascii_uppercase();
            let start = i + 2;
            let end = pairs[start..]
                .iter()
                .position(|pair| pair.code == 0 && pair.value.eq_ignore_ascii_case("ENDSEC"))
                .map(|offset| start + offset)
                .unwrap_or(pairs.len());
            match section_name.as_str() {
                "HEADER" => parsed.insunits = dxf_units_from_pairs(&pairs[start..end]),
                "ENTITIES" => parse_entities(&pairs[start..end], &mut parsed, &mut entity_count)?,
                _ => {}
            }
            i = end.saturating_add(1);
        } else {
            i += 1;
        }
    }
    if !pairs.is_empty() && parsed.entities.is_empty() && parsed.unsupported.is_empty() {
        parsed.issues.push(TerrainIssue::warning(
            IssueCode::ParseError,
            "No supported entities were found in the DXF ENTITIES section",
        ));
    }
    Ok(parsed)
}

fn parse_dxf_pairs(content: &str, issues: &mut Vec<TerrainIssue>) -> Vec<DxfPair> {
    let lines = content.lines().collect::<Vec<_>>();
    let mut pairs = Vec::with_capacity(lines.len() / 2);
    let mut i = 0;
    while i + 1 < lines.len() {
        let line = i + 1;
        let code_text = if i == 0 {
            lines[i].trim_start_matches('\u{feff}').trim()
        } else {
            lines[i].trim()
        };
        match code_text.parse::<i32>() {
            Ok(code) => pairs.push(DxfPair {
                code,
                value: lines[i + 1].trim().to_owned(),
                line,
            }),
            Err(_) => issues.push(TerrainIssue::warning(
                IssueCode::ParseError,
                format!("DXF line {line} is not a valid group code"),
            )),
        }
        i += 2;
    }
    if i < lines.len() {
        issues.push(TerrainIssue::warning(
            IssueCode::ParseError,
            format!("DXF is truncated after line {}", i + 1),
        ));
    }
    pairs
}

fn parse_entities(
    pairs: &[DxfPair],
    parsed: &mut ParsedDxf,
    entity_count: &mut usize,
) -> Result<(), TerrainIssue> {
    let mut i = 0;
    while i < pairs.len() {
        if pairs[i].code != 0 {
            i += 1;
            continue;
        }
        count_entity(entity_count)?;
        let entity_type = pairs[i].value.to_ascii_uppercase();
        let start_line = pairs[i].line;
        let end = next_entity(pairs, i + 1);
        let data = &pairs[i + 1..end];
        if entity_type == "POLYLINE" {
            let layer = group_string(data, 8).unwrap_or_else(|| "0".to_owned());
            add_layer_count(parsed, &layer, "POLYLINE", false, true);
            let flags = group_i32(data, 70).unwrap_or(0);
            let default_elevation = match data.iter().find(|pair| pair.code == 30) {
                Some(pair) => parse_finite(pair, "POLYLINE", &mut parsed.issues).unwrap_or(0.0),
                None => 0.0,
            };
            let mut cursor = end;
            let mut vertices = Vec::new();
            while cursor < pairs.len() && pairs[cursor].code == 0 {
                let child_type = pairs[cursor].value.to_ascii_uppercase();
                if child_type == "SEQEND" {
                    count_entity(entity_count)?;
                    cursor = next_entity(pairs, cursor + 1);
                    break;
                }
                if child_type != "VERTEX" {
                    break;
                }
                count_entity(entity_count)?;
                let vertex_end = next_entity(pairs, cursor + 1);
                if let Some(point) = parse_xyz(
                    &pairs[cursor + 1..vertex_end],
                    default_elevation,
                    "POLYLINE vertex",
                    pairs[cursor].line,
                    &mut parsed.issues,
                ) {
                    vertices.push(point);
                }
                cursor = vertex_end;
            }
            if flags & (16 | 64) != 0 {
                add_unsupported(parsed, "POLYFACE/POLYGON_MESH", &layer);
            } else if !vertices.is_empty() {
                parsed.entities.push(RawEntity::Polyline {
                    entity_type,
                    layer,
                    points: vertices,
                    closed: flags & 1 != 0,
                    line: start_line,
                });
            }
            i = cursor.max(end);
            continue;
        }

        parse_simple_entity(&entity_type, data, start_line, parsed);
        i = end;
    }
    Ok(())
}

fn parse_simple_entity(entity_type: &str, data: &[DxfPair], line: usize, parsed: &mut ParsedDxf) {
    let layer = group_string(data, 8).unwrap_or_else(|| "0".to_owned());
    match entity_type {
        "POINT" => {
            add_layer_count(parsed, &layer, entity_type, true, false);
            if let Some(point) = parse_xyz(data, 0.0, entity_type, line, &mut parsed.issues) {
                parsed
                    .entities
                    .push(RawEntity::Point { layer, point, line });
            }
        }
        "LINE" => {
            add_layer_count(parsed, &layer, entity_type, false, true);
            let first = parse_xyz(data, 0.0, entity_type, line, &mut parsed.issues);
            let second = parse_indexed_xyz(data, 1, entity_type, line, &mut parsed.issues);
            if let (Some(first), Some(second)) = (first, second) {
                parsed.entities.push(RawEntity::Polyline {
                    entity_type: entity_type.to_owned(),
                    layer,
                    points: vec![first, second],
                    closed: false,
                    line,
                });
            }
        }
        "LWPOLYLINE" => {
            add_layer_count(parsed, &layer, entity_type, false, true);
            let elevation = match data.iter().find(|pair| pair.code == 38) {
                Some(pair) => {
                    let Some(value) = parse_finite(pair, entity_type, &mut parsed.issues) else {
                        return;
                    };
                    value
                }
                None => 0.0,
            };
            let flags = group_i32(data, 70).unwrap_or(0);
            let mut points = Vec::new();
            let mut index = 0;
            while index < data.len() {
                if data[index].code != 10 {
                    index += 1;
                    continue;
                }
                let x = parse_finite(&data[index], entity_type, &mut parsed.issues);
                let vertex_end = data[index + 1..]
                    .iter()
                    .position(|pair| pair.code == 10)
                    .map(|offset| index + 1 + offset)
                    .unwrap_or(data.len());
                let y_pair = data[index + 1..vertex_end]
                    .iter()
                    .find(|pair| pair.code == 20);
                let z_pair = data[index + 1..vertex_end]
                    .iter()
                    .find(|pair| pair.code == 30);
                let y = y_pair.and_then(|pair| parse_finite(pair, entity_type, &mut parsed.issues));
                let z = match z_pair {
                    Some(pair) => {
                        let Some(value) = parse_finite(pair, entity_type, &mut parsed.issues)
                        else {
                            index = vertex_end;
                            continue;
                        };
                        value
                    }
                    None => elevation,
                };
                if let (Some(x), Some(y)) = (x, y) {
                    points.push([x, y, z]);
                } else {
                    parsed.issues.push(TerrainIssue::warning(
                        IssueCode::ParseError,
                        format!(
                            "DXF {entity_type} vertex near line {} is missing X or Y",
                            data[index].line
                        ),
                    ));
                }
                index = vertex_end;
            }
            if !points.is_empty() {
                parsed.entities.push(RawEntity::Polyline {
                    entity_type: entity_type.to_owned(),
                    layer,
                    points,
                    closed: flags & 1 != 0,
                    line,
                });
            }
        }
        "3DFACE" => {
            add_layer_count(parsed, &layer, entity_type, true, false);
            let mut points = Vec::new();
            for vertex in 0..4 {
                if let Some(point) =
                    parse_indexed_xyz(data, vertex, entity_type, line, &mut parsed.issues)
                {
                    if points.last().copied() != Some(point) {
                        points.push(point);
                    }
                } else if vertex < 3 {
                    break;
                }
            }
            if points.len() >= 3 {
                parsed.entities.push(RawEntity::Face {
                    layer,
                    points,
                    line,
                });
            }
        }
        "VERTEX" | "SEQEND" => {
            add_unsupported(parsed, entity_type, &layer);
            add_layer_count(parsed, &layer, entity_type, false, true);
        }
        _ => {
            add_unsupported(parsed, entity_type, &layer);
            add_layer_count(parsed, &layer, entity_type, false, false);
        }
    }
}

fn parse_xyz(
    data: &[DxfPair],
    default_z: f64,
    entity_type: &str,
    line: usize,
    issues: &mut Vec<TerrainIssue>,
) -> Option<[f64; 3]> {
    let x = data.iter().find(|pair| pair.code == 10);
    let y = data.iter().find(|pair| pair.code == 20);
    let z = data.iter().find(|pair| pair.code == 30);
    let (Some(x), Some(y)) = (x, y) else {
        issues.push(TerrainIssue::warning(
            IssueCode::ParseError,
            format!("DXF {entity_type} at line {line} is missing X or Y"),
        ));
        return None;
    };
    Some([
        parse_finite(x, entity_type, issues)?,
        parse_finite(y, entity_type, issues)?,
        match z {
            Some(value) => parse_finite(value, entity_type, issues)?,
            None => default_z,
        },
    ])
}

fn parse_indexed_xyz(
    data: &[DxfPair],
    index: usize,
    entity_type: &str,
    line: usize,
    issues: &mut Vec<TerrainIssue>,
) -> Option<[f64; 3]> {
    let x_code = 10 + index as i32;
    let y_code = 20 + index as i32;
    let z_code = 30 + index as i32;
    let x = data.iter().find(|pair| pair.code == x_code);
    let y = data.iter().find(|pair| pair.code == y_code);
    let z = data.iter().find(|pair| pair.code == z_code);
    if x.is_none() && y.is_none() && z.is_none() {
        return None;
    }
    let (Some(x), Some(y)) = (x, y) else {
        issues.push(TerrainIssue::warning(
            IssueCode::ParseError,
            format!("DXF {entity_type} at line {line} has an incomplete vertex {index}"),
        ));
        return None;
    };
    let z = match z {
        Some(value) => parse_finite(value, entity_type, issues)?,
        None => 0.0,
    };
    Some([
        parse_finite(x, entity_type, issues)?,
        parse_finite(y, entity_type, issues)?,
        z,
    ])
}

fn parse_finite(pair: &DxfPair, entity_type: &str, issues: &mut Vec<TerrainIssue>) -> Option<f64> {
    match pair.value.parse::<f64>() {
        Ok(value) if value.is_finite() => Some(value),
        Ok(_) => {
            issues.push(TerrainIssue::warning(
                IssueCode::NonFinite,
                format!(
                    "DXF {entity_type} coordinate at line {} is non-finite",
                    pair.line + 1
                ),
            ));
            None
        }
        Err(_) => {
            issues.push(TerrainIssue::warning(
                IssueCode::ParseError,
                format!(
                    "DXF {entity_type} coordinate at line {} is not numeric",
                    pair.line + 1
                ),
            ));
            None
        }
    }
}

fn next_entity(pairs: &[DxfPair], start: usize) -> usize {
    pairs[start..]
        .iter()
        .position(|pair| pair.code == 0)
        .map(|offset| start + offset)
        .unwrap_or(pairs.len())
}

fn count_entity(count: &mut usize) -> Result<(), TerrainIssue> {
    *count += 1;
    if *count > MAX_ENTITY_COUNT {
        Err(TerrainIssue::error(
            IssueCode::ParseError,
            format!("DXF exceeds the maximum of {MAX_ENTITY_COUNT} entities"),
        ))
    } else {
        Ok(())
    }
}

fn add_layer_count(
    parsed: &mut ParsedDxf,
    layer: &str,
    entity_type: &str,
    point_like: bool,
    line_like: bool,
) {
    let aggregate = parsed.layers.entry(layer.to_owned()).or_default();
    *aggregate
        .entity_counts
        .entry(entity_type.to_owned())
        .or_default() += 1;
    aggregate.has_points |= point_like;
    aggregate.has_lines |= line_like;
}

fn add_unsupported(parsed: &mut ParsedDxf, entity_type: &str, layer: &str) {
    let summary = parsed
        .unsupported
        .entry(entity_type.to_owned())
        .or_default();
    summary.count += 1;
    summary.layers.insert(layer.to_owned());
}

fn group_string(data: &[DxfPair], code: i32) -> Option<String> {
    data.iter()
        .find(|pair| pair.code == code)
        .map(|pair| pair.value.clone())
}

fn group_i32(data: &[DxfPair], code: i32) -> Option<i32> {
    data.iter()
        .find(|pair| pair.code == code)
        .and_then(|pair| pair.value.parse().ok())
}

fn detect_dxf_units(content: &str) -> Option<LengthUnit> {
    let mut ignored = Vec::new();
    dxf_units_from_pairs(&parse_dxf_pairs(content, &mut ignored))
}

fn dxf_units_from_pairs(pairs: &[DxfPair]) -> Option<LengthUnit> {
    let index = pairs
        .iter()
        .position(|pair| pair.code == 9 && pair.value.eq_ignore_ascii_case("$INSUNITS"))?;
    let value = pairs[index + 1..]
        .iter()
        .take_while(|pair| pair.code != 9 && pair.code != 0)
        .find(|pair| pair.code == 70)?
        .value
        .parse::<i32>()
        .ok()?;
    match value {
        1 => Some(LengthUnit::Inch),
        2 => Some(LengthUnit::Foot),
        4 => Some(LengthUnit::Millimetre),
        5 => Some(LengthUnit::Centimetre),
        6 => Some(LengthUnit::Metre),
        21 => Some(LengthUnit::UsSurveyFoot),
        _ => None,
    }
}

fn configured_layer_role(settings: &ImportSettings, layer: &str) -> Option<LayerRole> {
    settings.layer_roles.get(layer).copied().or_else(|| {
        settings
            .layer_roles
            .iter()
            .find(|(name, _)| name.eq_ignore_ascii_case(layer))
            .map(|(_, role)| *role)
    })
}

fn suggested_layer_role(name: &str, has_points: bool, _has_lines: bool) -> LayerRole {
    let name = name.to_ascii_lowercase();
    if ["text", "anno", "dim", "roof", "wall", "build"]
        .iter()
        .any(|term| name.contains(term))
    {
        LayerRole::Ignore
    } else if ["contour", "topo", "cntr"]
        .iter()
        .any(|term| name.contains(term))
    {
        LayerRole::Contours
    } else if name.contains("break") {
        LayerRole::Breaklines
    } else if ["spot", "point", "survey", "level"]
        .iter()
        .any(|term| name.contains(term))
    {
        LayerRole::Points
    } else if ["boundary", "property", "lot"]
        .iter()
        .any(|term| name.contains(term))
    {
        LayerRole::SurveyBoundary
    } else if has_points {
        LayerRole::Points
    } else {
        LayerRole::Reference
    }
}

fn finish_preview(
    record: SurveyImportRecord,
    source: TerrainSource,
    bounds: Bounds,
    excluded_count: usize,
    layers: Vec<LayerInfo>,
    mut issues: Vec<TerrainIssue>,
) -> Result<ImportPreview, TerrainIssue> {
    sort_issues(&mut issues);
    let stats = bounds.finish(&source, excluded_count);
    Ok(ImportPreview {
        record,
        source,
        stats,
        layers,
        issues,
    })
}

#[derive(Debug, Clone)]
struct Observation {
    point: ElevatedPoint,
    object: ObjectId,
    line: Option<usize>,
}

fn validate_observations(
    source: &TerrainSource,
    observations: &[Observation],
    issues: &mut Vec<TerrainIssue>,
) {
    let mut by_position = HashMap::<(u64, u64), Vec<&Observation>>::new();
    for observation in observations {
        by_position
            .entry(plan_key(observation.point.plan()))
            .or_default()
            .push(observation);
    }
    for at_position in by_position.values() {
        let Some(first) = at_position.first() else {
            continue;
        };
        if at_position
            .iter()
            .skip(1)
            .any(|observation| !nearly_equal(observation.point.z, first.point.z))
        {
            let lines = at_position
                .iter()
                .filter_map(|observation| observation.line)
                .collect::<BTreeSet<_>>()
                .into_iter()
                .map(|line| line.to_string())
                .collect::<Vec<_>>()
                .join(", ");
            let suffix = if lines.is_empty() {
                String::new()
            } else {
                format!(" (source lines {lines})")
            };
            issues.push(
                TerrainIssue::error(
                    IssueCode::ConflictingElevation,
                    format!(
                        "The same plan position has different elevations{suffix}; both measurements were kept"
                    ),
                )
                .with_objects(at_position.iter().map(|observation| observation.object.clone()))
                .at(first.point.plan()),
            );
        }
    }

    let mut positions = Vec::new();
    positions.extend(source.points.iter().map(|point| point.position.plan()));
    for contour in &source.contours {
        positions.extend(contour.path.points.iter().copied());
    }
    for breakline in &source.breaklines {
        positions.extend(breakline.points.iter().map(|point| point.plan()));
    }
    positions.sort_by_key(|point| plan_key(*point));
    positions.dedup_by_key(|point| plan_key(*point));
    if positions.len() < 3 {
        issues.push(TerrainIssue::warning(
            IssueCode::InsufficientCoverage,
            format!(
                "Terrain import has only {} distinct ground position(s); at least three are needed",
                positions.len()
            ),
        ));
    } else if !has_area(&positions) {
        issues.push(TerrainIssue::warning(
            IssueCode::InsufficientCoverage,
            "Terrain import has zero plan area; add a non-collinear ground position",
        ));
    }
}

fn has_area(points: &[PlanPoint]) -> bool {
    let first = points[0];
    let second = points
        .iter()
        .copied()
        .skip(1)
        .find(|point| point.distance(first) > f64::EPSILON);
    let Some(second) = second else {
        return false;
    };
    points.iter().copied().skip(2).any(|point| {
        let cross =
            (second.x - first.x) * (point.y - first.y) - (second.y - first.y) * (point.x - first.x);
        cross.abs() > 1e-9
    })
}

#[derive(Debug)]
struct Bounds {
    raw_min: [f64; 3],
    raw_max: [f64; 3],
    model_min: PlanPoint,
    model_max: PlanPoint,
    elevation_min: f64,
    elevation_max: f64,
    count: usize,
}

impl Default for Bounds {
    fn default() -> Self {
        Self {
            raw_min: [f64::INFINITY; 3],
            raw_max: [f64::NEG_INFINITY; 3],
            model_min: PlanPoint::new(f64::INFINITY, f64::INFINITY),
            model_max: PlanPoint::new(f64::NEG_INFINITY, f64::NEG_INFINITY),
            elevation_min: f64::INFINITY,
            elevation_max: f64::NEG_INFINITY,
            count: 0,
        }
    }
}

impl Bounds {
    fn add(&mut self, raw: [f64; 3], model: ElevatedPoint) {
        for (axis, value) in raw.into_iter().enumerate() {
            self.raw_min[axis] = self.raw_min[axis].min(value);
            self.raw_max[axis] = self.raw_max[axis].max(value);
        }
        self.model_min.x = self.model_min.x.min(model.x);
        self.model_min.y = self.model_min.y.min(model.y);
        self.model_max.x = self.model_max.x.max(model.x);
        self.model_max.y = self.model_max.y.max(model.y);
        self.elevation_min = self.elevation_min.min(model.z);
        self.elevation_max = self.elevation_max.max(model.z);
        self.count += 1;
    }

    fn finish(self, source: &TerrainSource, excluded_count: usize) -> ImportStats {
        let empty = self.count == 0;
        ImportStats {
            point_count: source.points.len(),
            contour_count: source.contours.len(),
            breakline_count: source.breaklines.len(),
            reference_count: source.reference_lines.len(),
            excluded_count,
            survey_min: if empty { [0.0; 3] } else { self.raw_min },
            survey_max: if empty { [0.0; 3] } else { self.raw_max },
            model_min: if empty {
                PlanPoint::default()
            } else {
                self.model_min
            },
            model_max: if empty {
                PlanPoint::default()
            } else {
                self.model_max
            },
            elevation_min_cm: if empty { 0.0 } else { self.elevation_min },
            elevation_max_cm: if empty { 0.0 } else { self.elevation_max },
        }
    }
}

struct IdAllocator {
    used: HashSet<String>,
    next: HashMap<String, u64>,
}

impl IdAllocator {
    fn new(target: Option<&Terrain>) -> Self {
        let mut used = HashSet::new();
        if let Some(target) = target {
            used.extend(
                target
                    .existing
                    .points
                    .iter()
                    .map(|object| object.id.as_str().to_owned()),
            );
            used.extend(
                target
                    .existing
                    .contours
                    .iter()
                    .map(|object| object.id.as_str().to_owned()),
            );
            used.extend(
                target
                    .existing
                    .breaklines
                    .iter()
                    .map(|object| object.id.as_str().to_owned()),
            );
            used.extend(
                target
                    .existing
                    .regions
                    .iter()
                    .map(|object| object.id.as_str().to_owned()),
            );
            used.extend(
                target
                    .existing
                    .steps
                    .iter()
                    .map(|object| object.id.as_str().to_owned()),
            );
            used.extend(
                target
                    .existing
                    .reference_lines
                    .iter()
                    .map(|object| object.id.as_str().to_owned()),
            );
            used.extend(
                target
                    .imports
                    .iter()
                    .map(|object| object.id.as_str().to_owned()),
            );
        }
        Self {
            used,
            next: HashMap::new(),
        }
    }

    fn reserve(&mut self, id: &ObjectId) {
        self.used.insert(id.as_str().to_owned());
    }

    fn allocate(&mut self, prefix: &str) -> ObjectId {
        let number = self.next.entry(prefix.to_owned()).or_insert(1);
        loop {
            let candidate = format!("{prefix}{number}");
            *number += 1;
            if self.used.insert(candidate.clone()) {
                return ObjectId::explicit(candidate);
            }
        }
    }
}

fn detect_delimiter(content: &str) -> Option<char> {
    let line = content.lines().find(|line| !is_skipped_line(line))?;
    if line.contains(';') {
        // A semicolon-separated file may contain decimal commas.
        return Some(';');
    }
    let candidates = [
        (',', line.matches(',').count()),
        (';', line.matches(';').count()),
        ('\t', line.matches('\t').count()),
    ];
    candidates
        .into_iter()
        .filter(|(_, count)| *count > 0)
        .max_by_key(|(_, count)| *count)
        .map(|(delimiter, _)| delimiter)
}

fn is_skipped_line(line: &str) -> bool {
    let line = line.trim();
    line.is_empty() || line.starts_with('#') || line.starts_with("//")
}

fn split_fields(line: &str, delimiter: Option<char>) -> Vec<&str> {
    match delimiter {
        Some(delimiter) => line.split(delimiter).map(str::trim).collect(),
        None => line.split_whitespace().collect(),
    }
}

fn parse_number(value: &str, delimiter: Option<char>) -> Option<f64> {
    if delimiter == Some(';') && value.contains(',') {
        value.replace(',', ".").parse().ok()
    } else {
        value.trim().parse().ok()
    }
}

fn normalized_heading(value: &str) -> String {
    value
        .trim()
        .to_ascii_lowercase()
        .chars()
        .filter(|character| !matches!(character, ' ' | '_' | '-'))
        .collect()
}

fn normalized_bits(value: f64) -> u64 {
    if value == 0.0 {
        0.0f64.to_bits()
    } else {
        value.to_bits()
    }
}

fn plan_key(point: PlanPoint) -> (u64, u64) {
    (normalized_bits(point.x), normalized_bits(point.y))
}

fn point_key(point: ElevatedPoint) -> (u64, u64, u64) {
    (
        normalized_bits(point.x),
        normalized_bits(point.y),
        normalized_bits(point.z),
    )
}

fn nearly_equal(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-9
}

/// Simplifies an open or closed contour with the Douglas-Peucker algorithm.
///
/// Open endpoints are always retained. Closed paths are returned without a
/// repeated closing vertex.
pub fn simplify_contour(points: &[PlanPoint], closed: bool, tolerance_cm: f64) -> Vec<PlanPoint> {
    if points.len() <= 2 || !tolerance_cm.is_finite() || tolerance_cm <= 0.0 {
        return points.to_vec();
    }
    if !closed {
        return simplify_open(points, tolerance_cm);
    }

    let mut ring = points.to_vec();
    if ring.len() > 1 && ring.first() == ring.last() {
        ring.pop();
    }
    if ring.len() <= 3 {
        return ring;
    }
    let split = ring
        .iter()
        .enumerate()
        .skip(1)
        .max_by(|(_, a), (_, b)| {
            a.distance(ring[0])
                .partial_cmp(&b.distance(ring[0]))
                .unwrap_or(std::cmp::Ordering::Equal)
        })
        .map(|(index, _)| index)
        .unwrap_or(1);
    let first_arc = simplify_open(&ring[..=split], tolerance_cm);
    let mut second_input = ring[split..].to_vec();
    second_input.push(ring[0]);
    let second_arc = simplify_open(&second_input, tolerance_cm);
    let mut result = first_arc;
    result.extend(second_arc.into_iter().skip(1));
    if result.last() == result.first() {
        result.pop();
    }
    result
}

fn simplify_open(points: &[PlanPoint], tolerance: f64) -> Vec<PlanPoint> {
    if points.len() <= 2 {
        return points.to_vec();
    }
    let first = points[0];
    let last = points[points.len() - 1];
    let mut furthest = None;
    let mut max_distance = tolerance;
    for (index, point) in points.iter().enumerate().take(points.len() - 1).skip(1) {
        let distance = segment_distance(*point, first, last);
        if distance > max_distance {
            max_distance = distance;
            furthest = Some(index);
        }
    }
    let Some(index) = furthest else {
        return vec![first, last];
    };
    let mut left = simplify_open(&points[..=index], tolerance);
    let right = simplify_open(&points[index..], tolerance);
    left.extend(right.into_iter().skip(1));
    left
}

fn segment_distance(point: PlanPoint, start: PlanPoint, end: PlanPoint) -> f64 {
    let dx = end.x - start.x;
    let dy = end.y - start.y;
    let length_squared = dx * dx + dy * dy;
    if length_squared == 0.0 {
        return point.distance(start);
    }
    let t =
        (((point.x - start.x) * dx + (point.y - start.y) * dy) / length_squared).clamp(0.0, 1.0);
    point.distance(PlanPoint::new(start.x + t * dx, start.y + t * dy))
}
