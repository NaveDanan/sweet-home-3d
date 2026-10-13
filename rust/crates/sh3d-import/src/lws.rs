//! LightWave Scene / classic LWOB projection derived from Java3D's
//! `com.sun.j3d.loaders.lw3d` package bundled with Sweet Home 3D r9047.
//!
//! The exact binary oracle is `SweetHome3D/lib/j3dutils.jar` (SHA-256
//! `B7ED0C0C17D70BEB486B50443281259CDA779F5B62A96FD16D465AC99B765515`).
//! Readable source was audited at java3d-utils commit
//! `0d39448522b11731a8d03e4a944c235478b14de0`, notably `Lw3dLoader`,
//! `LwsObject`, `LwsFrame`, `LwoParser`, `LwoSurface`, `LwoTexture`,
//! `ShapeHolder`, and `J3dLwoParser`; tests pin the bundled class constants.

use std::collections::BTreeMap;

use glam::{Mat3, Mat4, Vec2, Vec3};

use super::{
    ImportDiagnostics, ImportError, ImportOptions, ImportWarning, ImportedGeometry, ImportedGroup,
    ImportedModel, ImportedShape, LineMesh, LineVertex, Material, MeshVertex, ModelBounds,
    TextureResource, TriangleMesh, normalize_resource_name, resolve_resource_name,
};

pub(crate) const LWS_COMPATIBILITY_GAPS: &[&str] = &[
    "LightWave animation behaviors are reduced to their first motion key for static furniture",
    "only Java3D's classic FORM/LWOB object format is accepted; LWO2 isn't parsed",
    "object sequences and bones aren't represented",
    "LWS lights, cameras, fog, and backdrop are scene-only nodes and aren't projected into a furniture model",
    "point polygons are retained as one-vertex line strips because the shared geometry schema has no point primitive",
    "surface luminosity and LWS ObjDissolve are parsed but aren't mapped to shared emission radiance or per-instance dissolve",
    "CTEX decal and DTEX modulate modes share the downstream diffuse-map material slot",
    "only CTEX/DTEX image layers and TFLG axis, TIMG, TCTR, and TSIZ are retained; procedural, wrapping, and texture-color fields are ignored",
    "Java3D NormalGenerator crease clustering is approximated deterministically from incident triangle normals",
    "Java's Targa-only image decode is widened to the bounded downstream texture decoders",
    "LWS text is required to be UTF-8 / ASCII instead of Java's platform-default legacy charset",
    "each repeated object receives its declared pivot; Java's clone fast path accidentally omitted a later instance pivot",
];

#[derive(Clone, Debug)]
struct SceneObject {
    name: String,
    reference: Option<String>,
    parent: Option<usize>,
    local_transform: Mat4,
    pivot_transform: Mat4,
    dissolve: f32,
}

#[derive(Clone, Debug)]
struct RawLwo {
    positions: Vec<Vec3>,
    polygons: Vec<RawPolygon>,
    surface_names: Vec<String>,
    surfaces: BTreeMap<String, RawSurface>,
}

#[derive(Clone, Debug)]
struct RawPolygon {
    indices: Vec<usize>,
    surface: usize,
}

#[derive(Clone, Debug)]
struct RawSurface {
    name: String,
    color: [f32; 3],
    diffuse: f32,
    specular: f32,
    transparency: f32,
    luminosity: f32,
    gloss: i32,
    crease_angle: f32,
    textures: Vec<RawTexture>,
}

impl RawSurface {
    fn new(name: String) -> Self {
        Self {
            name,
            color: [1.0; 3],
            diffuse: 0.0,
            specular: 0.0,
            transparency: 0.0,
            luminosity: 0.0,
            gloss: 128,
            crease_angle: 0.0,
            textures: Vec::new(),
        }
    }
}

#[derive(Clone, Debug)]
struct RawTexture {
    kind: String,
    mapping: String,
    image: Option<String>,
    size: Vec3,
    center: Vec3,
    axis: u16,
}

impl RawTexture {
    fn new(kind: String, mapping: String) -> Self {
        Self {
            kind,
            mapping,
            image: None,
            size: Vec3::ONE,
            center: Vec3::ZERO,
            axis: 0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BatchKind {
    Points,
    Lines,
    Triangles,
    PolygonFans,
}

#[derive(Clone, Debug)]
struct PolygonBatch {
    surface: usize,
    kind: BatchKind,
    polygons: Vec<usize>,
}

pub(crate) fn parse_lws(
    bytes: &[u8],
    source_name: &str,
    options: &ImportOptions,
    mut read_resource: impl FnMut(&str) -> Option<Vec<u8>>,
) -> Result<ImportedModel, ImportError> {
    let text = std::str::from_utf8(bytes)
        .map_err(|_| ImportError::LwsFormat("scene isn't valid UTF-8 / ASCII".into()))?;
    let lines = checked_lines(text, options)?;
    validate_header(&lines)?;
    let objects = parse_scene_objects(&lines, options)?;
    let world_transforms = object_world_transforms(&objects)?;

    let mut lwo_cache = BTreeMap::<String, RawLwo>::new();
    let mut material_cache = BTreeMap::<(String, usize), String>::new();
    let mut materials = vec![Material::default()];
    let mut used_material_names = BTreeMap::<String, usize>::new();
    used_material_names.insert("default".into(), 1);
    let mut groups = Vec::new();
    let mut warnings = Vec::new();
    let mut positions_read = 0_usize;
    let mut source_primitives = 0_usize;
    let mut normals_read = 0_usize;
    let mut texture_coordinates_read = 0_usize;
    let mut projected_vertices = 0_usize;
    let mut group_names = BTreeMap::<String, usize>::new();

    for (object_index, object) in objects.iter().enumerate() {
        let Some(reference) = object.reference.as_deref() else {
            continue;
        };
        let (resolved_name, object_bytes) =
            load_resource(source_name, reference, &mut read_resource).ok_or_else(|| {
                ImportError::LwsFormat(format!(
                    "referenced LightWave object not found: {reference}"
                ))
            })?;
        if object_bytes.len() > options.limits.max_input_bytes {
            return Err(ImportError::Limit("LWOB input bytes"));
        }
        if !lwo_cache.contains_key(&resolved_name) {
            let parsed = parse_lwob(&object_bytes, options)?;
            lwo_cache.insert(resolved_name.clone(), parsed);
        }
        let lwo = lwo_cache
            .get(&resolved_name)
            .expect("just inserted or previously cached")
            .clone();
        positions_read = positions_read
            .checked_add(lwo.positions.len())
            .ok_or(ImportError::Limit("vertex count"))?;
        source_primitives = source_primitives
            .checked_add(lwo.polygons.len())
            .ok_or(ImportError::Limit("primitive count"))?;
        if positions_read > options.limits.max_vertices {
            return Err(ImportError::Limit("vertex count"));
        }
        if source_primitives > options.limits.max_primitives {
            return Err(ImportError::Limit("primitive count"));
        }

        if object.dissolve != 0.0 {
            warnings.push(ImportWarning {
                line: None,
                message: format!(
                    "object {:?} ObjDissolve {} is parsed but not applied, matching the static geometry boundary",
                    object.name, object.dissolve
                ),
            });
        }
        let mut surface_material_names = Vec::with_capacity(lwo.surface_names.len());
        let mut surface_textures = Vec::with_capacity(lwo.surface_names.len());
        for (surface_index, surface_name) in lwo.surface_names.iter().enumerate() {
            let surface = lwo.surfaces.get(surface_name).ok_or_else(|| {
                ImportError::LwsFormat(format!(
                    "LWOB surface {surface_name:?} is listed in SRFS but has no SURF chunk"
                ))
            })?;
            let cache_key = (resolved_name.clone(), surface_index);
            let material_name = if let Some(name) = material_cache.get(&cache_key) {
                name.clone()
            } else {
                if materials.len() >= options.limits.max_materials {
                    return Err(ImportError::Limit("material count"));
                }
                let name = unique_name(&surface.name, &mut used_material_names);
                let material =
                    make_material(surface, &resolved_name, &mut read_resource, &mut warnings);
                let mut material = material;
                material.name.clone_from(&name);
                materials.push(material);
                material_cache.insert(cache_key, name.clone());
                name
            };
            let material = materials
                .iter()
                .find(|material| material.name == material_name)
                .expect("cached material remains present");
            surface_textures.push(
                material
                    .diffuse_map
                    .as_ref()
                    .and_then(|_| first_handled_texture(surface)),
            );
            surface_material_names.push(material_name);
        }

        let group_name = unique_name(
            if object.name.is_empty() {
                reference
            } else {
                &object.name
            },
            &mut group_names,
        );
        let mut shapes = Vec::new();
        for (batch_index, batch) in polygon_batches(&lwo).into_iter().enumerate() {
            let material = surface_material_names
                .get(batch.surface)
                .cloned()
                .unwrap_or_else(|| "default".into());
            let texture = surface_textures.get(batch.surface).copied().flatten();
            let surface = lwo
                .surface_names
                .get(batch.surface)
                .and_then(|name| lwo.surfaces.get(name));
            let shape_name = if batch_index == 0 {
                group_name.clone()
            } else {
                format!("{group_name}_{batch_index}")
            };
            let geometry = match batch.kind {
                BatchKind::Triangles | BatchKind::PolygonFans => {
                    let mesh = build_triangles(
                        &lwo,
                        &batch,
                        world_transforms[object_index],
                        surface.map_or(0.0, |surface| surface.crease_angle),
                        texture,
                        options
                            .limits
                            .max_vertices
                            .saturating_sub(projected_vertices),
                    )?;
                    projected_vertices = projected_vertices
                        .checked_add(mesh.vertices.len())
                        .ok_or(ImportError::Limit("projected vertex count"))?;
                    normals_read = normals_read.saturating_add(mesh.vertices.len());
                    texture_coordinates_read = texture_coordinates_read.saturating_add(
                        mesh.vertices
                            .iter()
                            .filter(|vertex| vertex.texture_coordinate.is_some())
                            .count(),
                    );
                    if texture_coordinates_read > options.limits.max_texture_coordinates {
                        return Err(ImportError::Limit("texture coordinate count"));
                    }
                    ImportedGeometry::Triangles(mesh)
                }
                BatchKind::Lines | BatchKind::Points => {
                    let lines = build_lines(
                        &lwo,
                        &batch,
                        world_transforms[object_index],
                        options
                            .limits
                            .max_vertices
                            .saturating_sub(projected_vertices),
                    )?;
                    projected_vertices = projected_vertices
                        .checked_add(lines.strips.iter().map(Vec::len).sum::<usize>())
                        .ok_or(ImportError::Limit("projected vertex count"))?;
                    ImportedGeometry::Lines(lines)
                }
            };
            shapes.push(ImportedShape {
                name: shape_name,
                material,
                generated_texture_coordinates: texture.is_some(),
                geometry,
            });
        }
        groups.push(ImportedGroup {
            name: group_name,
            shapes,
        });
    }

    let bounds = calculate_bounds(&groups);
    Ok(ImportedModel {
        groups,
        materials,
        bounds,
        diagnostics: ImportDiagnostics {
            source_name: source_name.to_owned(),
            source_bytes: bytes.len() as u64,
            positions_read,
            texture_coordinates_read,
            normals_read,
            source_primitives,
            warnings,
            compatibility_gaps: LWS_COMPATIBILITY_GAPS,
        },
    })
}

fn checked_lines<'a>(text: &'a str, options: &ImportOptions) -> Result<Vec<&'a str>, ImportError> {
    let mut lines = Vec::new();
    for line in text.lines() {
        if line.len() > options.limits.max_logical_line_bytes {
            return Err(ImportError::Limit("LWS logical line bytes"));
        }
        let line = line.trim();
        if !line.is_empty() {
            lines.push(line);
        }
    }
    Ok(lines)
}

fn validate_header(lines: &[&str]) -> Result<(), ImportError> {
    let Some(first) = lines.first() else {
        return lws_error("empty scene");
    };
    if split_words(first).first().map(String::as_str) != Some("LWSC") {
        return lws_error("scene doesn't start with LWSC");
    }
    for field in ["FirstFrame", "LastFrame", "FramesPerSecond"] {
        let value = lines.iter().find_map(|line| {
            let words = split_words(line);
            (words.first().map(String::as_str) == Some(field)).then(|| words.get(1).cloned())
        });
        let Some(Some(value)) = value else {
            return lws_error(format!("missing {field}"));
        };
        parse_f32(&value, field)?;
    }
    Ok(())
}

fn parse_scene_objects(
    lines: &[&str],
    options: &ImportOptions,
) -> Result<Vec<SceneObject>, ImportError> {
    let mut objects = Vec::new();
    let mut keyframe_count = 0_usize;
    let mut line_index = 0_usize;
    while line_index < lines.len() {
        let words = split_words(lines[line_index]);
        let is_loaded = words.first().map(String::as_str) == Some("LoadObject");
        let is_null = words.first().map(String::as_str) == Some("AddNullObject");
        if !is_loaded && !is_null {
            line_index += 1;
            continue;
        }
        if objects.len() >= options.limits.max_keyframe_nodes {
            return Err(ImportError::Limit("LWS object count"));
        }
        let value = words
            .get(1)
            .ok_or_else(|| ImportError::LwsFormat("object declaration has no name".into()))?
            .clone();
        let reference = is_loaded.then_some(value.clone());
        let name = value;
        line_index += 1;
        let show = lines
            .get(line_index)
            .map(|line| split_words(line))
            .unwrap_or_default();
        if show.first().map(String::as_str) != Some("ShowObject") || show.len() < 3 {
            return lws_error("object isn't followed by ShowObject and two values");
        }
        line_index += 1;
        let motion = lines
            .get(line_index)
            .map(|line| split_words(line))
            .unwrap_or_default();
        if motion.first().map(String::as_str) != Some("ObjectMotion") {
            return lws_error("ShowObject isn't followed by ObjectMotion");
        }
        line_index += 1;

        let tokens = tokens_from(lines, line_index);
        let mut cursor = 0_usize;
        let channels = token_usize(&tokens, &mut cursor, "motion channel count")?;
        if channels != 9 {
            return lws_error(format!("motion has {channels} channels instead of 9"));
        }
        let frame_count = token_usize(&tokens, &mut cursor, "motion frame count")?;
        if frame_count == 0 {
            return lws_error("motion has no frames");
        }
        keyframe_count = keyframe_count
            .checked_add(frame_count)
            .ok_or(ImportError::Limit("LWS keyframe count"))?;
        if keyframe_count > options.limits.max_keyframe_nodes {
            return Err(ImportError::Limit("LWS keyframe count"));
        }
        let mut first_frame = None;
        for frame_index in 0..frame_count {
            let mut values = [0.0_f32; 14];
            for value in &mut values {
                *value = token_f32(&tokens, &mut cursor, "motion frame value")?;
            }
            if frame_index == 0 {
                first_frame = Some(values);
            }
        }
        let end_behavior = token_text(&tokens, &mut cursor, "EndBehavior")?;
        if end_behavior != "EndBehavior" {
            return lws_error(format!("expected EndBehavior, got {end_behavior:?}"));
        }
        let _repeat = token_f32(&tokens, &mut cursor, "EndBehavior value")?;
        let last_motion_line = tokens
            .get(cursor.saturating_sub(1))
            .map_or(line_index, |token| token.line);
        line_index = last_motion_line + 1;

        let mut parent = None;
        let mut pivot = Vec3::ZERO;
        let mut dissolve = 0.0_f32;
        let mut found_shadow = false;
        while line_index < lines.len() {
            let property = split_words(lines[line_index]);
            match property.first().map(String::as_str) {
                Some("ShadowOptions") => {
                    found_shadow = true;
                    line_index += 1;
                    break;
                }
                Some("ParentObject") if parent.is_none() => {
                    let one_based = word_usize(&property, 1, "ParentObject")?;
                    if one_based == 0 {
                        return lws_error("ParentObject is one-based and can't be zero");
                    }
                    parent = Some(one_based - 1);
                }
                Some("PivotPoint") => {
                    let x = word_f32(&property, 1, "PivotPoint x")?;
                    let y = word_f32(&property, 2, "PivotPoint y")?;
                    let z = word_f32(&property, 3, "PivotPoint z")?;
                    pivot = Vec3::new(-x, -y, z);
                }
                Some("ObjDissolve") => {
                    if let Some(value) = property.get(1)
                        && !value.eq_ignore_ascii_case("envelope")
                    {
                        dissolve = parse_f32(value, "ObjDissolve")?;
                    }
                }
                Some("LoadObject" | "AddNullObject") => {
                    return lws_error("object is missing ShadowOptions");
                }
                _ => {}
            }
            line_index += 1;
        }
        if !found_shadow {
            return lws_error("object is missing ShadowOptions");
        }
        let frame = first_frame.expect("nonzero frame count");
        objects.push(SceneObject {
            name,
            reference,
            parent,
            local_transform: frame_transform(frame),
            pivot_transform: Mat4::from_translation(pivot),
            dissolve,
        });
    }
    Ok(objects)
}

#[derive(Clone, Debug)]
struct SceneToken {
    value: String,
    line: usize,
}

fn tokens_from(lines: &[&str], first_line: usize) -> Vec<SceneToken> {
    lines
        .iter()
        .enumerate()
        .skip(first_line)
        .flat_map(|(line, text)| {
            split_words(text)
                .into_iter()
                .map(move |value| SceneToken { value, line })
        })
        .collect()
}

fn split_words(line: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut current = String::new();
    let mut quote = None;
    for character in line.chars() {
        if let Some(delimiter) = quote {
            if character == delimiter {
                quote = None;
            } else {
                current.push(character);
            }
        } else if matches!(character, '\'' | '"') {
            quote = Some(character);
        } else if character.is_whitespace() {
            if !current.is_empty() {
                words.push(std::mem::take(&mut current));
            }
        } else if !matches!(character, '(' | ')') {
            current.push(character);
        }
    }
    if !current.is_empty() {
        words.push(current);
    }
    words
}

fn token_text<'a>(
    tokens: &'a [SceneToken],
    cursor: &mut usize,
    field: &str,
) -> Result<&'a str, ImportError> {
    let token = tokens
        .get(*cursor)
        .ok_or_else(|| ImportError::LwsFormat(format!("missing {field}")))?;
    *cursor += 1;
    Ok(&token.value)
}

fn token_f32(tokens: &[SceneToken], cursor: &mut usize, field: &str) -> Result<f32, ImportError> {
    parse_f32(token_text(tokens, cursor, field)?, field)
}

fn token_usize(
    tokens: &[SceneToken],
    cursor: &mut usize,
    field: &str,
) -> Result<usize, ImportError> {
    token_text(tokens, cursor, field)?
        .parse()
        .map_err(|_| ImportError::LwsFormat(format!("invalid {field}")))
}

fn word_f32(words: &[String], index: usize, field: &str) -> Result<f32, ImportError> {
    parse_f32(
        words
            .get(index)
            .ok_or_else(|| ImportError::LwsFormat(format!("missing {field}")))?,
        field,
    )
}

fn word_usize(words: &[String], index: usize, field: &str) -> Result<usize, ImportError> {
    words
        .get(index)
        .ok_or_else(|| ImportError::LwsFormat(format!("missing {field}")))?
        .parse()
        .map_err(|_| ImportError::LwsFormat(format!("invalid {field}")))
}

fn parse_f32(value: &str, field: &str) -> Result<f32, ImportError> {
    let value: f32 = value
        .parse()
        .map_err(|_| ImportError::LwsFormat(format!("invalid {field}: {value:?}")))?;
    if value.is_finite() {
        Ok(value)
    } else {
        lws_error(format!("non-finite {field}"))
    }
}

fn frame_transform(frame: [f32; 14]) -> Mat4 {
    let translation = Mat4::from_translation(Vec3::new(frame[0], frame[1], -frame[2]));
    let heading = Mat4::from_rotation_y(-frame[3].to_radians());
    let pitch = Mat4::from_rotation_x(-frame[4].to_radians());
    let bank = Mat4::from_rotation_z(frame[5].to_radians());
    let scale = Mat4::from_scale(Vec3::new(frame[6], frame[7], frame[8]));
    translation * heading * pitch * bank * scale
}

fn object_world_transforms(objects: &[SceneObject]) -> Result<Vec<Mat4>, ImportError> {
    fn visit(
        index: usize,
        objects: &[SceneObject],
        states: &mut [u8],
        output: &mut [Mat4],
    ) -> Result<Mat4, ImportError> {
        match states[index] {
            2 => return Ok(output[index]),
            1 => return lws_error("cyclic ParentObject hierarchy"),
            _ => {}
        }
        states[index] = 1;
        let parent = if let Some(parent) = objects[index].parent {
            if parent >= objects.len() {
                return lws_error(format!(
                    "ParentObject {} is outside the {} object scene",
                    parent + 1,
                    objects.len()
                ));
            }
            visit(parent, objects, states, output)?
        } else {
            Mat4::IDENTITY
        };
        output[index] = parent * objects[index].local_transform * objects[index].pivot_transform;
        states[index] = 2;
        Ok(output[index])
    }

    let mut states = vec![0_u8; objects.len()];
    let mut output = vec![Mat4::IDENTITY; objects.len()];
    for index in 0..objects.len() {
        visit(index, objects, &mut states, &mut output)?;
    }
    Ok(output)
}

fn load_resource(
    base: &str,
    reference: &str,
    read_resource: &mut impl FnMut(&str) -> Option<Vec<u8>>,
) -> Option<(String, Vec<u8>)> {
    for candidate in resource_candidates(base, reference) {
        if let Some(bytes) = read_resource(&candidate) {
            return Some((candidate, bytes));
        }
    }
    None
}

fn resource_candidates(base: &str, reference: &str) -> Vec<String> {
    let replaced = reference.replace('\\', "/");
    let basename = replaced.rsplit('/').next().unwrap_or(&replaced);
    let mut candidates = Vec::new();
    if !replaced.starts_with('/') && !replaced.contains(':') {
        if let Ok(name) = resolve_resource_name(base, &replaced) {
            candidates.push(name);
        }
        if let Ok(name) = normalize_resource_name(&replaced)
            && !candidates.contains(&name)
        {
            candidates.push(name);
        }
    }
    if let Ok(name) = resolve_resource_name(base, basename)
        && !candidates.contains(&name)
    {
        candidates.push(name);
    }
    candidates
}

fn unique_name(name: &str, names: &mut BTreeMap<String, usize>) -> String {
    let base = if name.is_empty() { "unnamed" } else { name };
    let count = names.entry(base.to_owned()).or_insert(0);
    let result = if *count == 0 {
        base.to_owned()
    } else {
        format!("{base}_{}", *count)
    };
    *count += 1;
    result
}

fn lws_error<T>(message: impl Into<String>) -> Result<T, ImportError> {
    Err(ImportError::LwsFormat(message.into()))
}

fn parse_lwob(bytes: &[u8], options: &ImportOptions) -> Result<RawLwo, ImportError> {
    if bytes.len() < 12 || &bytes[..4] != b"FORM" {
        return lws_error("object isn't an IFF FORM");
    }
    let declared = usize::try_from(u32::from_be_bytes(
        bytes[4..8].try_into().expect("four bytes"),
    ))
    .map_err(|_| ImportError::Limit("LWOB FORM bytes"))?;
    let form_end = 8_usize
        .checked_add(declared)
        .ok_or(ImportError::Limit("LWOB FORM bytes"))?;
    if form_end > bytes.len() {
        return lws_error("LWOB FORM is shorter than declared");
    }
    match &bytes[8..12] {
        b"LWOB" => {}
        b"LWO2" => return lws_error("LWO2 isn't accepted by Java3D's classic LWOB parser"),
        kind => {
            return lws_error(format!(
                "IFF FORM type {:?} isn't LWOB",
                String::from_utf8_lossy(kind)
            ));
        }
    }

    let mut positions = None;
    let mut polygons = Vec::new();
    let mut surface_names = Vec::new();
    let mut surfaces = BTreeMap::new();
    let mut offset = 12_usize;
    let mut chunk_count = 1_usize;
    while offset < form_end {
        let header_end = offset
            .checked_add(8)
            .ok_or(ImportError::Limit("LWOB chunk offset"))?;
        if header_end > form_end {
            return lws_error("truncated LWOB chunk header");
        }
        chunk_count = chunk_count.saturating_add(1);
        if chunk_count > options.limits.max_binary_chunks {
            return Err(ImportError::Limit("LWOB chunk count"));
        }
        let id = &bytes[offset..offset + 4];
        let length = usize::try_from(u32::from_be_bytes(
            bytes[offset + 4..header_end]
                .try_into()
                .expect("four bytes"),
        ))
        .map_err(|_| ImportError::Limit("LWOB chunk bytes"))?;
        let payload_end = header_end
            .checked_add(length)
            .ok_or(ImportError::Limit("LWOB chunk bytes"))?;
        if payload_end > form_end {
            return lws_error(format!(
                "LWOB chunk {:?} is shorter than declared",
                String::from_utf8_lossy(id)
            ));
        }
        let payload = &bytes[header_end..payload_end];
        match id {
            b"PNTS" => {
                if positions.is_some() {
                    return lws_error(
                        "multiple PNTS chunks aren't supported by the Java-style projection",
                    );
                }
                positions = Some(parse_points(payload, options)?);
            }
            b"POLS" => polygons.extend(parse_polygons(payload, options)?),
            b"SRFS" => surface_names.extend(parse_surface_names(payload, options)?),
            b"SURF" => {
                let surface = parse_surface(payload, options, &mut chunk_count)?;
                surfaces.insert(surface.name.clone(), surface);
            }
            _ => {}
        }
        offset = payload_end
            .checked_add(length & 1)
            .ok_or(ImportError::Limit("LWOB chunk padding"))?;
        if offset > form_end {
            return lws_error("LWOB chunk padding exceeds FORM");
        }
    }

    let positions =
        positions.ok_or_else(|| ImportError::LwsFormat("LWOB has no PNTS chunk".into()))?;
    for polygon in &polygons {
        if polygon
            .indices
            .iter()
            .any(|index| *index >= positions.len())
        {
            return lws_error("LWOB polygon vertex index is out of bounds");
        }
        if polygon.surface >= surface_names.len() {
            return lws_error("LWOB polygon surface index is out of bounds");
        }
    }
    if surface_names.len() > options.limits.max_materials {
        return Err(ImportError::Limit("material count"));
    }
    Ok(RawLwo {
        positions,
        polygons,
        surface_names,
        surfaces,
    })
}

fn parse_points(bytes: &[u8], options: &ImportOptions) -> Result<Vec<Vec3>, ImportError> {
    if !bytes.len().is_multiple_of(12) {
        return lws_error("PNTS byte length isn't divisible by 12");
    }
    let count = bytes.len() / 12;
    if count > options.limits.max_vertices {
        return Err(ImportError::Limit("vertex count"));
    }
    let mut reader = BigEndianReader::new(bytes);
    let mut positions = Vec::with_capacity(count);
    for _ in 0..count {
        positions.push(Vec3::new(reader.f32()?, reader.f32()?, -reader.f32()?));
    }
    Ok(positions)
}

fn parse_polygons(bytes: &[u8], options: &ImportOptions) -> Result<Vec<RawPolygon>, ImportError> {
    let mut reader = BigEndianReader::new(bytes);
    let mut polygons = Vec::new();
    while !reader.is_empty() {
        if polygons.len() >= options.limits.max_primitives {
            return Err(ImportError::Limit("primitive count"));
        }
        let count = usize::from(reader.u16()?);
        if count == 0 {
            return lws_error("LWOB polygon has no vertices");
        }
        if count > options.limits.max_polygon_vertices {
            return Err(ImportError::Limit("polygon vertex count"));
        }
        let mut indices = Vec::with_capacity(count);
        for _ in 0..count {
            indices.push(usize::from(reader.u16()?));
        }
        let raw_surface = reader.i16()?;
        let surface_number = if raw_surface < 0 {
            let detail_count = usize::from(reader.u16()?);
            for _ in 0..detail_count {
                let detail_vertices = usize::from(reader.u16()?);
                reader.skip(
                    detail_vertices
                        .checked_mul(2)
                        .and_then(|bytes| bytes.checked_add(2))
                        .ok_or(ImportError::Limit("LWOB detail polygon bytes"))?,
                )?;
            }
            usize::from((!raw_surface) as u16).max(1)
        } else {
            usize::try_from(raw_surface).expect("nonnegative i16")
        };
        let surface = surface_number
            .checked_sub(1)
            .ok_or_else(|| ImportError::LwsFormat("LWOB surface index zero is invalid".into()))?;
        polygons.push(RawPolygon { indices, surface });
    }
    Ok(polygons)
}

fn parse_surface_names(bytes: &[u8], options: &ImportOptions) -> Result<Vec<String>, ImportError> {
    let mut reader = BigEndianReader::new(bytes);
    let mut names = Vec::new();
    while !reader.is_empty() {
        if names.len() >= options.limits.max_materials {
            return Err(ImportError::Limit("material count"));
        }
        names.push(reader.padded_string(options.limits.max_logical_line_bytes)?);
    }
    Ok(names)
}

fn parse_surface(
    bytes: &[u8],
    options: &ImportOptions,
    chunk_count: &mut usize,
) -> Result<RawSurface, ImportError> {
    let mut reader = BigEndianReader::new(bytes);
    let name = reader.padded_string(options.limits.max_logical_line_bytes)?;
    let mut surface = RawSurface::new(name);
    let mut current_texture = None;
    let mut got_luminosity_float = false;
    let mut got_diffuse_float = false;
    let mut got_transparency_float = false;
    let mut got_specular_float = false;
    while !reader.is_empty() {
        *chunk_count = chunk_count.saturating_add(1);
        if *chunk_count > options.limits.max_binary_chunks {
            return Err(ImportError::Limit("LWOB chunk count"));
        }
        let id = reader.take(4)?;
        let length = usize::from(reader.u16()?);
        let payload = reader.take(length)?;
        if length & 1 != 0 {
            reader.skip(1)?;
        }
        let mut field = BigEndianReader::new(payload);
        match id {
            b"COLR" => {
                if length != 4 {
                    return lws_error("COLR surface field isn't four bytes");
                }
                let rgb = field.take(3)?;
                surface.color = [
                    f32::from(rgb[0]) / 255.0,
                    f32::from(rgb[1]) / 255.0,
                    f32::from(rgb[2]) / 255.0,
                ];
                current_texture = None;
            }
            b"VLUM" => {
                surface.luminosity = field.f32()?;
                got_luminosity_float = true;
                current_texture = None;
            }
            b"LUMI" => {
                if !got_luminosity_float {
                    surface.luminosity = f32::from(field.i16()?) / 255.0;
                }
                current_texture = None;
            }
            b"VDIF" => {
                if length != 4 {
                    return lws_error("VDIF surface field isn't four bytes");
                }
                surface.diffuse = field.f32()?;
                got_diffuse_float = true;
                current_texture = None;
            }
            b"DIFF" => {
                if !got_diffuse_float {
                    surface.diffuse = f32::from(field.i16()?) / 255.0;
                }
                current_texture = None;
            }
            b"VTRN" => {
                surface.transparency = field.f32()?;
                got_transparency_float = true;
                current_texture = None;
            }
            b"TRAN" => {
                if !got_transparency_float {
                    surface.transparency = f32::from(field.i16()?) / 255.0;
                }
                current_texture = None;
            }
            b"VSPC" => {
                surface.specular = field.f32()?;
                got_specular_float = true;
                current_texture = None;
            }
            b"SPEC" => {
                if !got_specular_float {
                    surface.specular = if length == 4 {
                        field.i32()? as f32 / 255.0
                    } else {
                        f32::from(field.i16()?) / 255.0
                    };
                }
                current_texture = None;
            }
            b"GLOS" => {
                surface.gloss = if length == 4 {
                    field.i32()?
                } else {
                    i32::from(field.i16()?)
                };
                current_texture = None;
            }
            b"SMAN" => {
                surface.crease_angle = field.f32()?;
                current_texture = None;
            }
            b"CTEX" | b"DTEX" => {
                let mapping = field.padded_string(options.limits.max_logical_line_bytes)?;
                surface
                    .textures
                    .push(RawTexture::new(String::from_utf8_lossy(id).into(), mapping));
                current_texture = Some(surface.textures.len() - 1);
            }
            b"TFLG" => {
                if let Some(index) = current_texture {
                    surface.textures[index].axis = field.u16()? & 0x07;
                }
            }
            b"TIMG" => {
                if let Some(index) = current_texture {
                    surface.textures[index].image =
                        Some(field.padded_string(options.limits.max_logical_line_bytes)?);
                }
            }
            b"TCTR" => {
                if let Some(index) = current_texture {
                    surface.textures[index].center = field.vec3()?;
                }
            }
            b"TSIZ" => {
                if let Some(index) = current_texture {
                    surface.textures[index].size = field.vec3()?;
                }
            }
            _ => {
                if !id.starts_with(b"T") {
                    current_texture = None;
                }
            }
        }
    }
    Ok(surface)
}

struct BigEndianReader<'a> {
    bytes: &'a [u8],
    offset: usize,
}

impl<'a> BigEndianReader<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, offset: 0 }
    }

    fn is_empty(&self) -> bool {
        self.offset == self.bytes.len()
    }

    fn take(&mut self, count: usize) -> Result<&'a [u8], ImportError> {
        let end = self
            .offset
            .checked_add(count)
            .ok_or(ImportError::Limit("LWOB read offset"))?;
        if end > self.bytes.len() {
            return lws_error("unexpected end of LWOB data");
        }
        let result = &self.bytes[self.offset..end];
        self.offset = end;
        Ok(result)
    }

    fn skip(&mut self, count: usize) -> Result<(), ImportError> {
        self.take(count).map(|_| ())
    }

    fn u16(&mut self) -> Result<u16, ImportError> {
        Ok(u16::from_be_bytes(
            self.take(2)?.try_into().expect("two bytes"),
        ))
    }

    fn i16(&mut self) -> Result<i16, ImportError> {
        Ok(i16::from_be_bytes(
            self.take(2)?.try_into().expect("two bytes"),
        ))
    }

    fn u32(&mut self) -> Result<u32, ImportError> {
        Ok(u32::from_be_bytes(
            self.take(4)?.try_into().expect("four bytes"),
        ))
    }

    fn i32(&mut self) -> Result<i32, ImportError> {
        Ok(i32::from_be_bytes(
            self.take(4)?.try_into().expect("four bytes"),
        ))
    }

    fn f32(&mut self) -> Result<f32, ImportError> {
        let value = f32::from_bits(self.u32()?);
        if value.is_finite() {
            Ok(value)
        } else {
            lws_error("non-finite LWOB float")
        }
    }

    fn vec3(&mut self) -> Result<Vec3, ImportError> {
        Ok(Vec3::new(self.f32()?, self.f32()?, self.f32()?))
    }

    fn padded_string(&mut self, limit: usize) -> Result<String, ImportError> {
        let remaining = &self.bytes[self.offset..];
        let length = remaining
            .iter()
            .position(|byte| *byte == 0)
            .ok_or_else(|| ImportError::LwsFormat("unterminated LWOB string".into()))?;
        if length > limit {
            return Err(ImportError::Limit("LWOB string bytes"));
        }
        let consumed = length + 1;
        let bytes = self.take(consumed)?;
        if consumed & 1 != 0 {
            self.skip(1)?;
        }
        Ok(String::from_utf8_lossy(&bytes[..length]).into_owned())
    }
}

fn make_material(
    surface: &RawSurface,
    source_name: &str,
    read_resource: &mut impl FnMut(&str) -> Option<Vec<u8>>,
    warnings: &mut Vec<ImportWarning>,
) -> Material {
    if surface.luminosity != 0.0 {
        warnings.push(ImportWarning {
            line: None,
            message: format!(
                "surface {:?} luminosity {} is not mapped to shared emission radiance",
                surface.name, surface.luminosity
            ),
        });
    }
    let diffuse_map = first_handled_texture(surface).and_then(|texture| {
        let image = texture.image.as_deref()?;
        if image.to_ascii_lowercase().contains("none") {
            return None;
        }
        if let Some((name, bytes)) = load_resource(source_name, image, read_resource) {
            Some(texture_resource(name, &bytes))
        } else {
            warnings.push(ImportWarning {
                line: None,
                message: format!(
                    "surface {:?} texture resource wasn't found: {image}",
                    surface.name
                ),
            });
            None
        }
    });
    Material {
        name: surface.name.clone(),
        ambient: surface.color,
        diffuse: surface.color.map(|value| value * surface.diffuse),
        specular: surface.color.map(|value| value * surface.specular),
        shininess: (128.0 * surface.gloss as f32 / 1024.0).clamp(0.0, 128.0),
        roughness: (1.0 - (surface.gloss as f32 / 1024.0).sqrt()).clamp(0.0, 1.0),
        metallic: 0.0,
        optical_density: None,
        optical_surface_mode: None,
        sharpness: None,
        illumination_model: Some(2),
        lighting_enabled: true,
        opacity: (1.0 - surface.transparency).clamp(0.0, 1.0),
        diffuse_map,
        normal_map: None,
        roughness_map: None,
        metallic_map: None,
        occlusion_map: None,
        emissive_color_linear: None,
        emissive_map: None,
        opacity_map: None,
    }
}

fn first_handled_texture(surface: &RawSurface) -> Option<&RawTexture> {
    surface.textures.iter().find(|texture| {
        matches!(texture.kind.as_str(), "CTEX" | "DTEX")
            && texture
                .image
                .as_deref()
                .is_some_and(|image| !image.to_ascii_lowercase().contains("none"))
    })
}

fn texture_resource(name: String, bytes: &[u8]) -> TextureResource {
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    TextureResource {
        name,
        byte_len: bytes.len() as u64,
        content_hash: hash,
        bytes: bytes.to_vec(),
    }
}

fn polygon_batches(lwo: &RawLwo) -> Vec<PolygonBatch> {
    let mut batches = Vec::<PolygonBatch>::new();
    for (polygon_index, polygon) in lwo.polygons.iter().enumerate() {
        let kind = match polygon.indices.len() {
            1 => BatchKind::Points,
            2 => BatchKind::Lines,
            3 => BatchKind::Triangles,
            _ => BatchKind::PolygonFans,
        };
        if let Some(batch) = batches
            .iter_mut()
            .find(|batch| batch.surface == polygon.surface && batch.kind == kind)
        {
            batch.polygons.push(polygon_index);
        } else {
            batches.push(PolygonBatch {
                surface: polygon.surface,
                kind,
                polygons: vec![polygon_index],
            });
        }
    }
    batches
}

fn build_triangles(
    lwo: &RawLwo,
    batch: &PolygonBatch,
    transform: Mat4,
    crease_angle: f32,
    texture: Option<&RawTexture>,
    max_vertices: usize,
) -> Result<TriangleMesh, ImportError> {
    #[derive(Clone, Copy)]
    struct Triangle {
        indices: [usize; 3],
        normal: Vec3,
    }

    let mut triangles = Vec::new();
    for polygon_index in &batch.polygons {
        let polygon = &lwo.polygons[*polygon_index];
        let reversed: Vec<_> = polygon.indices.iter().rev().copied().collect();
        for index in 1..reversed.len() - 1 {
            if triangles.len() >= max_vertices / 3 {
                return Err(ImportError::Limit("projected vertex count"));
            }
            let indices = [reversed[0], reversed[index], reversed[index + 1]];
            let edge_a = lwo.positions[indices[1]] - lwo.positions[indices[0]];
            let edge_b = lwo.positions[indices[2]] - lwo.positions[indices[0]];
            let normal = edge_a.cross(edge_b).try_normalize().unwrap_or(Vec3::Z);
            triangles.push(Triangle { indices, normal });
        }
    }
    let vertex_count = triangles
        .len()
        .checked_mul(3)
        .ok_or(ImportError::Limit("triangle vertex count"))?;
    if vertex_count > u32::MAX as usize {
        return Err(ImportError::Limit("triangle vertex count"));
    }
    let smooth = crease_angle > 0.0;
    let crease_cosine = crease_angle.cos();
    let linear = Mat3::from_mat4(transform);
    let normal_matrix = if linear.determinant().abs() > f32::EPSILON {
        linear.inverse().transpose()
    } else {
        Mat3::IDENTITY
    };
    let mut vertices = Vec::with_capacity(vertex_count);
    for triangle in &triangles {
        for source_index in triangle.indices {
            let normal = if smooth {
                triangles
                    .iter()
                    .filter(|candidate| {
                        candidate.indices.contains(&source_index)
                            && triangle.normal.dot(candidate.normal) >= crease_cosine
                    })
                    .fold(Vec3::ZERO, |sum, candidate| sum + candidate.normal)
                    .try_normalize()
                    .unwrap_or(triangle.normal)
            } else {
                triangle.normal
            };
            let normal = normal_matrix
                .mul_vec3(normal)
                .try_normalize()
                .unwrap_or(Vec3::Z);
            vertices.push(MeshVertex {
                position: transform.transform_point3(lwo.positions[source_index]),
                normal,
                texture_coordinate: texture
                    .map(|texture| texture_uv(texture, lwo.positions[source_index])),
            });
        }
    }
    let indices = (0..u32::try_from(vertex_count).expect("checked above")).collect();
    Ok(TriangleMesh {
        vertices,
        indices,
        smooth,
        supplied_normals: false,
    })
}

fn build_lines(
    lwo: &RawLwo,
    batch: &PolygonBatch,
    transform: Mat4,
    max_vertices: usize,
) -> Result<LineMesh, ImportError> {
    let mut strips = Vec::with_capacity(batch.polygons.len());
    let mut vertex_count = 0_usize;
    for polygon_index in &batch.polygons {
        let polygon = &lwo.polygons[*polygon_index];
        vertex_count = vertex_count
            .checked_add(polygon.indices.len())
            .ok_or(ImportError::Limit("projected vertex count"))?;
        if vertex_count > max_vertices {
            return Err(ImportError::Limit("projected vertex count"));
        }
        strips.push(
            polygon
                .indices
                .iter()
                .rev()
                .map(|index| LineVertex {
                    position: transform.transform_point3(lwo.positions[*index]),
                    texture_coordinate: None,
                })
                .collect(),
        );
    }
    Ok(LineMesh { strips })
}

fn texture_uv(texture: &RawTexture, position: Vec3) -> Vec2 {
    if texture.mapping.starts_with("Cylindrical") {
        cylindrical_uv(texture, position)
    } else if texture.mapping.starts_with("Spherical") {
        spherical_uv(texture, position)
    } else if texture.mapping.starts_with("Planar") {
        planar_uv(texture, position)
    } else {
        Vec2::ZERO
    }
}

fn planar_uv(texture: &RawTexture, position: Vec3) -> Vec2 {
    let x = position.x - texture.center.x;
    let y = position.y - texture.center.y;
    let z = position.z + texture.center.z;
    match texture.axis {
        1 => Vec2::new(
            0.5 - safe_ratio(z, texture.size.z),
            0.5 + safe_ratio(y, texture.size.y),
        ),
        2 => Vec2::new(
            0.5 + safe_ratio(x, texture.size.x),
            0.5 - safe_ratio(z, texture.size.z),
        ),
        _ => Vec2::new(
            0.5 + safe_ratio(x, texture.size.x),
            0.5 + safe_ratio(y, texture.size.y),
        ),
    }
}

fn cylindrical_uv(texture: &RawTexture, position: Vec3) -> Vec2 {
    let x = position.x - texture.center.x;
    let y = position.y - texture.center.y;
    let z = -(position.z + texture.center.z);
    let (heading, height) = match texture.axis {
        1 => (
            xyz_to_heading(z, x, -y),
            safe_ratio(x, texture.size.x) + 0.5,
        ),
        2 => (
            xyz_to_heading(-x, y, z),
            safe_ratio(y, texture.size.y) + 0.5,
        ),
        _ => (
            xyz_to_heading(-x, z, -y),
            safe_ratio(z, texture.size.z) + 0.5,
        ),
    };
    Vec2::new(1.0 - heading / std::f32::consts::TAU, height)
}

fn spherical_uv(texture: &RawTexture, position: Vec3) -> Vec2 {
    let x = position.x - texture.center.x;
    let y = position.y - texture.center.y;
    let z = -(position.z + texture.center.z);
    let (heading, pitch) = match texture.axis {
        1 => (xyz_to_heading(z, x, -y), xyz_to_pitch(z, x, -y)),
        2 => (xyz_to_heading(-x, y, z), xyz_to_pitch(-x, y, z)),
        _ => (xyz_to_heading(-x, z, -y), xyz_to_pitch(-x, z, -y)),
    };
    Vec2::new(
        1.0 - heading / std::f32::consts::TAU,
        -(0.5 - pitch / std::f32::consts::PI),
    )
}

fn xyz_to_heading(x: f32, _y: f32, z: f32) -> f32 {
    if x == 0.0 && z == 0.0 {
        0.0
    } else if z == 0.0 {
        if x < 0.0 {
            std::f32::consts::FRAC_PI_2
        } else {
            -std::f32::consts::FRAC_PI_2
        }
    } else if z < 0.0 {
        -(x / z).atan() + std::f32::consts::PI
    } else {
        -(x / z).atan()
    }
}

fn xyz_to_pitch(x: f32, y: f32, z: f32) -> f32 {
    if x == 0.0 && z == 0.0 {
        if y < 0.0 {
            -std::f32::consts::FRAC_PI_2
        } else if y > 0.0 {
            std::f32::consts::FRAC_PI_2
        } else {
            0.0
        }
    } else {
        y.atan2(x.hypot(z))
    }
}

fn safe_ratio(value: f32, divisor: f32) -> f32 {
    if divisor.abs() > f32::EPSILON {
        value / divisor
    } else {
        0.0
    }
}

fn calculate_bounds(groups: &[ImportedGroup]) -> Option<ModelBounds> {
    let mut minimum = Vec3::splat(f32::INFINITY);
    let mut maximum = Vec3::splat(f32::NEG_INFINITY);
    let mut any = false;
    for position in groups
        .iter()
        .flat_map(|group| &group.shapes)
        .flat_map(|shape| match &shape.geometry {
            ImportedGeometry::Triangles(mesh) => mesh
                .vertices
                .iter()
                .map(|vertex| vertex.position)
                .collect::<Vec<_>>(),
            ImportedGeometry::Lines(lines) => lines
                .strips
                .iter()
                .flatten()
                .map(|vertex| vertex.position)
                .collect(),
        })
    {
        minimum = minimum.min(position);
        maximum = maximum.max(position);
        any = true;
    }
    any.then(|| {
        let size = maximum - minimum;
        ModelBounds {
            minimum,
            maximum,
            size,
            largest_dimension: size.max_element(),
        }
    })
}
