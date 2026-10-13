use std::collections::BTreeMap;

use glam::{Vec2, Vec3};

use crate::{
    COMPATIBILITY_GAPS, ImportDiagnostics, ImportError, ImportOptions, ImportWarning,
    ImportedGeometry, ImportedGroup, ImportedModel, ImportedShape, LineMesh, LineVertex, Material,
    MeshVertex, ModelBounds, TextureResource, TriangleMesh, resolve_resource_name,
};

#[derive(Clone, Debug)]
struct Corner {
    position: usize,
    texture: Option<usize>,
    normal: Option<usize>,
}

#[derive(Clone, Debug)]
enum RawGeometry {
    Face {
        corners: Vec<Corner>,
        smooth: bool,
        material: String,
        line: usize,
    },
    Line {
        corners: Vec<Corner>,
        material: String,
    },
}

#[derive(Clone, Debug)]
struct RawGroup {
    name: String,
    geometries: Vec<RawGeometry>,
}

impl RawGeometry {
    fn material(&self) -> &str {
        match self {
            Self::Face { material, .. } | Self::Line { material, .. } => material,
        }
    }

    fn has_texture(&self) -> bool {
        match self {
            Self::Face { corners, .. } | Self::Line { corners, .. } => corners
                .first()
                .is_some_and(|corner| corner.texture.is_some()),
        }
    }

    fn has_normals(&self) -> bool {
        match self {
            Self::Face { corners, .. } => corners
                .first()
                .is_some_and(|corner| corner.normal.is_some()),
            Self::Line { .. } => false,
        }
    }

    fn smooth(&self) -> bool {
        matches!(self, Self::Face { smooth: true, .. })
    }

    fn same_class(&self, other: &Self) -> bool {
        matches!(
            (self, other),
            (Self::Face { .. }, Self::Face { .. }) | (Self::Line { .. }, Self::Line { .. })
        )
    }
}

pub(super) fn parse_obj<F>(
    bytes: &[u8],
    source_name: &str,
    options: &ImportOptions,
    mut resource: F,
) -> Result<ImportedModel, ImportError>
where
    F: FnMut(&str) -> Option<Vec<u8>>,
{
    let lines = logical_lines(bytes, options.limits.max_logical_line_bytes)?;
    let mut positions = Vec::new();
    let mut texture_coordinates = Vec::new();
    let mut normals = Vec::new();
    let mut groups = vec![RawGroup {
        name: "default".into(),
        geometries: Vec::new(),
    }];
    let mut group_lookup = BTreeMap::from([("default".to_owned(), 0_usize)]);
    let mut current_group = 0;
    let mut current_material = "default".to_owned();
    let mut current_smooth = false;
    let mut materials = vec![Material::default()];
    let mut material_lookup = BTreeMap::from([("default".to_owned(), 0_usize)]);
    let mut warnings = Vec::new();
    let mut primitive_count = 0_usize;

    for (line_number, line) in lines {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let (keyword, rest) = split_keyword(trimmed);
        match keyword {
            "v" => {
                let values = parse_vector_prefix(rest, line_number, 3, true)?;
                positions.push(Vec3::new(values[0], values[1], values[2]));
                ensure_limit(positions.len(), options.limits.max_vertices, "vertex count")?;
            }
            "vt" => {
                let values = parse_vector_prefix(rest, line_number, 2, true)?;
                texture_coordinates.push(Vec2::new(values[0], values[1]));
                ensure_limit(
                    texture_coordinates.len(),
                    options.limits.max_texture_coordinates,
                    "texture-coordinate count",
                )?;
            }
            "vn" => {
                let values = parse_float_values(rest, line_number)?;
                if values.len() != 3 {
                    return format_error(line_number, "normal requires x y z");
                }
                normals.push(Vec3::new(values[0], values[1], values[2]));
                ensure_limit(normals.len(), options.limits.max_normals, "normal count")?;
            }
            "f" => {
                let mut corners = parse_corners(
                    rest,
                    line_number,
                    positions.len(),
                    texture_coordinates.len(),
                    normals.len(),
                    true,
                )?;
                ensure_limit(
                    corners.len(),
                    options.limits.max_polygon_vertices,
                    "vertices in one polygon",
                )?;
                if corners.len() > 2 {
                    normalize_optional_indices(&mut corners);
                    groups[current_group].geometries.push(RawGeometry::Face {
                        corners,
                        smooth: current_smooth,
                        material: current_material.clone(),
                        line: line_number,
                    });
                    primitive_count += 1;
                }
                ensure_limit(
                    primitive_count,
                    options.limits.max_primitives,
                    "primitive count",
                )?;
            }
            "l" => {
                let mut corners = parse_corners(
                    rest,
                    line_number,
                    positions.len(),
                    texture_coordinates.len(),
                    normals.len(),
                    false,
                )?;
                if corners.len() > 1 {
                    normalize_optional_indices(&mut corners);
                    groups[current_group].geometries.push(RawGeometry::Line {
                        corners,
                        material: current_material.clone(),
                    });
                    primitive_count += 1;
                }
                ensure_limit(
                    primitive_count,
                    options.limits.max_primitives,
                    "primitive count",
                )?;
            }
            "g" | "o" => {
                let name = rest.split_whitespace().next().unwrap_or("default");
                current_group = if let Some(index) = group_lookup.get(name) {
                    *index
                } else {
                    let index = groups.len();
                    groups.push(RawGroup {
                        name: name.to_owned(),
                        geometries: Vec::new(),
                    });
                    group_lookup.insert(name.to_owned(), index);
                    index
                };
            }
            "s" => {
                let mut words = rest.split_whitespace();
                let value = words.next().ok_or_else(|| ImportError::Format {
                    line: line_number,
                    message: "expected smoothing group or off".into(),
                })?;
                if words.next().is_some() {
                    return format_error(line_number, "expected end of smoothing line");
                }
                // Java quirk: `s 0` is smooth; only exact `off` disables.
                current_smooth = value != "off";
            }
            "usemtl" => {
                if rest.trim().is_empty() {
                    return format_error(line_number, "expected material name");
                }
                current_material = rest.trim().to_owned();
            }
            "mtllib" => {
                if rest.trim().is_empty() {
                    return format_error(line_number, "expected material library");
                }
                let spec = rest.trim();
                let libraries: Vec<_> = spec.split(' ').filter(|word| !word.is_empty()).collect();
                let mut loaded = 0;
                for library in &libraries {
                    let resolved = resolve_resource_name(source_name, library)?;
                    if let Some(mtl) = resource(&resolved) {
                        ensure_limit(
                            mtl.len(),
                            options.limits.max_input_bytes,
                            "material library bytes",
                        )?;
                        parse_mtl(
                            &mtl,
                            source_name,
                            options,
                            &mut resource,
                            &mut materials,
                            &mut material_lookup,
                            &mut warnings,
                        )?;
                        loaded += 1;
                    }
                }
                if libraries.len() > 1 && loaded == 0 {
                    let resolved = resolve_resource_name(source_name, spec)?;
                    if let Some(mtl) = resource(&resolved) {
                        ensure_limit(
                            mtl.len(),
                            options.limits.max_input_bytes,
                            "material library bytes",
                        )?;
                        parse_mtl(
                            &mtl,
                            source_name,
                            options,
                            &mut resource,
                            &mut materials,
                            &mut material_lookup,
                            &mut warnings,
                        )?;
                        loaded += 1;
                    }
                }
                if loaded == 0 {
                    warnings.push(ImportWarning {
                        line: Some(line_number),
                        message: format!("material library not found: {spec}"),
                    });
                }
            }
            _ => {}
        }
    }

    // Java's OBJ loader supplies named materials even when an OBJ has no
    // mtllib. The built-in doors and windows use `white` and `flltgrey` this way.
    let default_materials = java3d_material_library();
    for name in groups
        .iter()
        .flat_map(|group| group.geometries.iter().map(RawGeometry::material))
    {
        if !material_lookup.contains_key(name) {
            let marker = format!("newmtl {name}\n");
            if let Some((_, tail)) = default_materials.split_once(&marker) {
                let body = tail.split("newmtl ").next().unwrap_or(tail);
                let source = format!("{marker}{body}");
                parse_mtl(
                    source.as_bytes(),
                    source_name,
                    options,
                    &mut resource,
                    &mut materials,
                    &mut material_lookup,
                    &mut warnings,
                )?;
            }
        }
    }
    let mut imported_groups = Vec::with_capacity(groups.len());
    for group in groups {
        let mut shapes = Vec::new();
        let mut start = 0;
        while start < group.geometries.len() {
            let first = &group.geometries[start];
            let resolved = resolved_material(first.material(), &material_lookup);
            let mut end = start + 1;
            while end < group.geometries.len() {
                let candidate = &group.geometries[end];
                if !first.same_class(candidate)
                    || resolved_material(candidate.material(), &material_lookup) != resolved
                    || first.smooth() != candidate.smooth()
                    || first.has_texture() != candidate.has_texture()
                    || first.has_normals() != candidate.has_normals()
                {
                    break;
                }
                end += 1;
            }
            let material = &materials[*material_lookup
                .get(resolved)
                .expect("resolved material exists")];
            let geometry = build_geometry(
                &group.geometries[start..end],
                &positions,
                &texture_coordinates,
                &normals,
            )?;
            let generated_texture_coordinates = !first.has_texture()
                && material.diffuse_map.is_some()
                && matches!(geometry, ImportedGeometry::Triangles(_));
            shapes.push(ImportedShape {
                name: if start == 0 {
                    group.name.clone()
                } else {
                    format!("{}_{}", group.name, start)
                },
                material: resolved.to_owned(),
                generated_texture_coordinates,
                geometry,
            });
            start = end;
        }
        imported_groups.push(ImportedGroup {
            name: group.name,
            shapes,
        });
    }
    let bounds = calculate_bounds(&imported_groups);
    Ok(ImportedModel {
        groups: imported_groups,
        materials,
        bounds,
        diagnostics: ImportDiagnostics {
            source_name: source_name.to_owned(),
            source_bytes: bytes.len() as u64,
            positions_read: positions.len(),
            texture_coordinates_read: texture_coordinates.len(),
            normals_read: normals.len(),
            source_primitives: primitive_count,
            warnings,
            compatibility_gaps: COMPATIBILITY_GAPS,
        },
    })
}

fn java3d_material_library() -> &'static str {
    static LIBRARY: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    LIBRARY.get_or_init(|| {
        const SOURCE: &[u8] = include_bytes!("../../../../sweethome3d-code-r9047-trunk/SweetHome3D/src/com/eteks/sweethome3d/j3d/OBJLoader.java");
        let source = String::from_utf8_lossy(SOURCE);
        let body = source.split_once("private static final String JAVA_3D_MATERIALS =").expect("Java material library").1;
        let body = &body[..body.find("\";").expect("end of material library") + 1];
        body.lines().filter_map(|line| {
            let line = line.trim().strip_prefix('"')?;
            let end = line.rfind('"')?;
            Some(line[..end].replace("\\n", "\n"))
        }).collect()
    })
}

#[cfg(test)]
#[test]
fn builtin_obj_material_names_resolve_without_an_mtl_file() {
    let source = b"v 0 0 0\nv 1 0 0\nv 0 1 0\nusemtl white\nf 1 2 3\nusemtl flltgrey\nf 3 2 1\n";
    let model = parse_obj(source, "window.obj", &ImportOptions::default(), |_| None).unwrap();
    let white = model
        .materials
        .iter()
        .find(|material| material.name == "white")
        .unwrap();
    assert_eq!(white.diffuse, [1.0; 3]);
    assert!(
        model
            .materials
            .iter()
            .any(|material| material.name == "flltgrey")
    );
    assert_eq!(model.groups[0].shapes[0].material, "white");
}

#[allow(clippy::too_many_arguments)]
fn parse_mtl<F>(
    bytes: &[u8],
    obj_source_name: &str,
    options: &ImportOptions,
    resource: &mut F,
    materials: &mut Vec<Material>,
    lookup: &mut BTreeMap<String, usize>,
    warnings: &mut Vec<ImportWarning>,
) -> Result<(), ImportError>
where
    F: FnMut(&str) -> Option<Vec<u8>>,
{
    let lines = logical_lines(bytes, options.limits.max_logical_line_bytes)?;
    let mut current = None;
    let mut optical_directives = BTreeMap::new();
    for (line_number, line) in lines {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let (keyword, rest) = split_keyword(trimmed);
        if keyword == "newmtl" {
            if rest.is_empty() {
                return format_error(line_number, "expected material name");
            }
            let name = rest.to_owned();
            let index = if let Some(index) = lookup.get(&name) {
                materials[*index] = Material::java3d_default(name.clone());
                *index
            } else {
                ensure_limit(
                    materials.len() + 1,
                    options.limits.max_materials,
                    "material count",
                )?;
                let index = materials.len();
                materials.push(Material::java3d_default(name.clone()));
                lookup.insert(name, index);
                index
            };
            current = Some(index);
            optical_directives.remove(&index);
            continue;
        }
        match keyword {
            "Ka" | "Kd" | "Ks" | "Ke" => {
                let values = parse_float_values(rest, line_number)?;
                if values.len() != 3 {
                    return format_error(line_number, "color requires r g b");
                }
                if keyword == "Ke" && values.iter().any(|value| *value < 0.0) {
                    return format_error(line_number, "emission requires nonnegative r g b");
                }
                if let Some(index) = current {
                    let color = [values[0], values[1], values[2]];
                    let material = &mut materials[index];
                    match keyword {
                        "Ka" => material.ambient = color,
                        "Kd" => material.diffuse = color,
                        "Ke" => {
                            material.emissive_color_linear =
                                Some(color.map(|value| if value == 0.0 { 0.0 } else { value }))
                        }
                        "Ks" if material.illumination_model.is_none_or(|value| value >= 2) => {
                            material.specular = color;
                        }
                        "Ks" => material.specular = [0.0; 3],
                        _ => unreachable!(),
                    }
                }
            }
            "Ns" => {
                let value = one_float(rest, line_number)?;
                if let Some(index) = current {
                    let material = &mut materials[index];
                    material.shininess =
                        if material.illumination_model.is_none_or(|value| value >= 2) {
                            value.clamp(1.0, 128.0)
                        } else {
                            1.0
                        };
                }
            }
            "Pr" | "Pm" => {
                let value = one_float(rest, line_number)?.clamp(0.0, 1.0);
                if let Some(index) = current {
                    if keyword == "Pr" {
                        materials[index].roughness = value;
                    } else {
                        materials[index].metallic = value;
                    }
                }
            }
            "Ni" => {
                let value = one_float(rest, line_number).map_err(|error| {
                    if let (Some(index), ImportError::Format { line, message }) = (current, &error)
                    {
                        ImportError::Format {
                            line: *line,
                            message: format!("material {:?}: Ni {message}", materials[index].name),
                        }
                    } else {
                        error
                    }
                })?;
                if let Some(index) = current {
                    materials[index].optical_density = Some(value);
                }
            }
            "sh3d_optics" => {
                let Some(index) = current else {
                    return format_error(
                        line_number,
                        "sh3d_optics requires a preceding material name",
                    );
                };
                materials[index].optical_surface_mode = Some(match rest {
                    "thin" => crate::OpticalSurfaceMode::Thin,
                    "solid" => crate::OpticalSurfaceMode::Solid,
                    _ => {
                        return format_error(
                            line_number,
                            &format!(
                                "material {:?}: sh3d_optics expects thin or solid",
                                materials[index].name
                            ),
                        );
                    }
                });
                optical_directives.insert(index, line_number);
            }
            "sharpness" => {
                let value = one_float(rest, line_number)?;
                if let Some(index) = current {
                    materials[index].sharpness = Some(value);
                }
            }
            "d" => {
                let words: Vec<_> = rest.split_whitespace().collect();
                if words.first() == Some(&"-halo") {
                    if words.len() != 2 {
                        return format_error(line_number, "d -halo requires one factor");
                    }
                    let _ = parse_float(words[1], line_number)?;
                } else {
                    let value = one_float(rest, line_number)?;
                    if let Some(index) = current {
                        materials[index].opacity = value.clamp(0.0, 1.0);
                    }
                }
            }
            // OBJLoader doesn't recognize Tr. Keep that behavior visible.
            "Tr" => warnings.push(ImportWarning {
                line: Some(line_number),
                message: "Tr ignored for Java OBJLoader compatibility; use d".into(),
            }),
            "illum" => {
                let value = one_integer(rest, line_number)?;
                if let Some(index) = current {
                    let material = &mut materials[index];
                    material.illumination_model = Some(value);
                    material.lighting_enabled = value >= 1;
                    if value <= 1 {
                        material.specular = [0.0; 3];
                        material.shininess = 1.0;
                    }
                }
            }
            "map_Kd" | "map_Bump" | "bump" | "map_Pr" | "map_Pm" | "map_AO" | "map_Ke"
            | "map_d" => {
                if rest.is_empty() {
                    return format_error(line_number, "expected image file name");
                }
                if let Some(index) = current {
                    let found = resolve_material_texture(
                        rest,
                        obj_source_name,
                        line_number,
                        options,
                        resource,
                    )?;
                    if found.is_none() {
                        warnings.push(ImportWarning {
                            line: Some(line_number),
                            message: format!("{keyword} texture not found or unreadable: {rest}"),
                        });
                    }
                    let material = &mut materials[index];
                    match keyword {
                        "map_Kd" => material.diffuse_map = found,
                        "map_Bump" | "bump" => material.normal_map = found,
                        "map_Pr" => material.roughness_map = found,
                        "map_Pm" => material.metallic_map = found,
                        "map_AO" => material.occlusion_map = found,
                        "map_Ke" => material.emissive_map = found,
                        "map_d" => material.opacity_map = found,
                        _ => unreachable!(),
                    }
                }
            }
            _ => {}
        }
    }
    // OBJ exporters write Ke0 even for ordinary materials. Preserve their old
    // default identities, but retain explicit zero when it disables map_Ke.
    for material in materials.iter_mut() {
        if material.emissive_color_linear == Some([0.0; 3]) && material.emissive_map.is_none() {
            material.emissive_color_linear = None;
        }
    }
    for (index, line) in optical_directives {
        let material = &materials[index];
        if !material
            .optical_density
            .is_some_and(|value| value.is_finite() && (1.0..=3.0).contains(&value))
        {
            return format_error(
                line,
                &format!(
                    "material {:?}: sh3d_optics requires finite Ni in [1,3]",
                    material.name
                ),
            );
        }
        if !(material.opacity > 0.0 && material.opacity < 0.999) {
            return format_error(
                line,
                &format!(
                    "material {:?}: sh3d_optics requires 0 < opacity < 0.999",
                    material.name
                ),
            );
        }
    }
    Ok(())
}

fn resolve_material_texture(
    rest: &str,
    obj_source_name: &str,
    _line_number: usize,
    options: &ImportOptions,
    resource: &mut impl FnMut(&str) -> Option<Vec<u8>>,
) -> Result<Option<TextureResource>, ImportError> {
    let mut candidates = Vec::new();
    if let Some(last) = rest.split(' ').rfind(|word| !word.is_empty()) {
        candidates.push(last);
    }
    if rest.contains(' ') {
        candidates.push(rest);
    }
    for candidate in candidates {
        let name = resolve_resource_name(obj_source_name, candidate)?;
        if let Some(bytes) = resource(&name) {
            ensure_limit(
                bytes.len(),
                options.limits.max_input_bytes,
                "texture resource bytes",
            )?;
            return Ok(Some(texture_resource(name, &bytes)));
        }
    }
    Ok(None)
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

fn build_geometry(
    geometries: &[RawGeometry],
    positions: &[Vec3],
    texture_coordinates: &[Vec2],
    normals: &[Vec3],
) -> Result<ImportedGeometry, ImportError> {
    match &geometries[0] {
        RawGeometry::Line { .. } => {
            let strips = geometries
                .iter()
                .map(|geometry| match geometry {
                    RawGeometry::Line { corners, .. } => corners
                        .iter()
                        .map(|corner| LineVertex {
                            position: positions[corner.position],
                            texture_coordinate: corner
                                .texture
                                .map(|index| texture_coordinates[index]),
                        })
                        .collect(),
                    RawGeometry::Face { .. } => unreachable!(),
                })
                .collect();
            Ok(ImportedGeometry::Lines(LineMesh { strips }))
        }
        RawGeometry::Face { smooth, .. } => {
            let supplied_normals = geometries[0].has_normals();
            let mut smooth_sums = BTreeMap::<usize, Vec3>::new();
            if *smooth && !supplied_normals {
                for geometry in geometries {
                    if let RawGeometry::Face { corners, .. } = geometry {
                        let face_normal = polygon_normal(corners, positions);
                        for corner in corners {
                            *smooth_sums.entry(corner.position).or_insert(Vec3::ZERO) +=
                                face_normal;
                        }
                    }
                }
            }
            let mut vertices = Vec::new();
            let mut indices = Vec::new();
            for geometry in geometries {
                let RawGeometry::Face { corners, line, .. } = geometry else {
                    unreachable!();
                };
                let triangle_indices =
                    triangulate(corners, positions).ok_or(ImportError::Triangulation(*line))?;
                let face_normal = polygon_normal(corners, positions).normalize_or_zero();
                for local_index in triangle_indices {
                    let corner = &corners[local_index];
                    let normal = if let Some(index) = corner.normal {
                        normals[index]
                    } else if *smooth {
                        smooth_sums
                            .get(&corner.position)
                            .copied()
                            .unwrap_or(face_normal)
                            .normalize_or_zero()
                    } else {
                        face_normal
                    };
                    let index = u32::try_from(vertices.len())
                        .map_err(|_| ImportError::Limit("generated mesh vertices"))?;
                    vertices.push(MeshVertex {
                        position: positions[corner.position],
                        normal,
                        texture_coordinate: corner.texture.map(|value| texture_coordinates[value]),
                    });
                    indices.push(index);
                }
            }
            Ok(ImportedGeometry::Triangles(TriangleMesh {
                vertices,
                indices,
                smooth: *smooth,
                supplied_normals,
            }))
        }
    }
}

fn triangulate(corners: &[Corner], positions: &[Vec3]) -> Option<Vec<usize>> {
    // Java 3D's GeometryInfo triangulator tolerates repeated consecutive
    // polygon coordinates (present in current bundled furniture models).
    let mut polygon = Vec::with_capacity(corners.len());
    for index in 0..corners.len() {
        if polygon.last().is_none_or(|previous: &usize| {
            positions[corners[*previous].position] != positions[corners[index].position]
        }) {
            polygon.push(index);
        }
    }
    if polygon.len() > 1
        && positions[corners[polygon[0]].position]
            == positions[corners[*polygon.last().expect("polygon isn't empty")].position]
    {
        polygon.pop();
    }
    if polygon.len() < 3 {
        return Some(Vec::new());
    }
    if polygon.len() == 3 {
        return Some(polygon);
    }
    let normal = polygon_normal(corners, positions).abs();
    let drop_axis = if normal.x >= normal.y && normal.x >= normal.z {
        0
    } else if normal.y >= normal.z {
        1
    } else {
        2
    };
    let mut projected = Vec::with_capacity(polygon.len() * 2);
    for index in &polygon {
        let value = positions[corners[*index].position];
        match drop_axis {
            0 => projected.extend([f64::from(value.y), f64::from(value.z)]),
            1 => projected.extend([f64::from(value.x), f64::from(value.z)]),
            _ => projected.extend([f64::from(value.x), f64::from(value.y)]),
        }
    }
    let mut triangles = earcutr::earcut(&projected, &[], 2).ok()?;
    for index in &mut triangles {
        *index = polygon[*index];
    }
    let intended = polygon_normal(corners, positions);
    for triangle in triangles.chunks_exact_mut(3) {
        let a = positions[corners[triangle[0]].position];
        let b = positions[corners[triangle[1]].position];
        let c = positions[corners[triangle[2]].position];
        if (b - a).cross(c - a).dot(intended) < 0.0 {
            triangle.swap(1, 2);
        }
    }
    Some(triangles)
}

fn polygon_normal(corners: &[Corner], positions: &[Vec3]) -> Vec3 {
    let mut normal = Vec3::ZERO;
    for (index, corner) in corners.iter().enumerate() {
        let current = positions[corner.position];
        let next = positions[corners[(index + 1) % corners.len()].position];
        normal.x += (current.y - next.y) * (current.z + next.z);
        normal.y += (current.z - next.z) * (current.x + next.x);
        normal.z += (current.x - next.x) * (current.y + next.y);
    }
    normal
}

fn calculate_bounds(groups: &[ImportedGroup]) -> Option<ModelBounds> {
    let mut minimum = Vec3::splat(f32::INFINITY);
    let mut maximum = Vec3::splat(f32::NEG_INFINITY);
    let mut any = false;
    for shape in groups.iter().flat_map(|group| &group.shapes) {
        match &shape.geometry {
            ImportedGeometry::Triangles(mesh) => {
                for vertex in &mesh.vertices {
                    minimum = minimum.min(vertex.position);
                    maximum = maximum.max(vertex.position);
                    any = true;
                }
            }
            ImportedGeometry::Lines(lines) => {
                for vertex in lines.strips.iter().flatten() {
                    minimum = minimum.min(vertex.position);
                    maximum = maximum.max(vertex.position);
                    any = true;
                }
            }
        }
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

fn parse_corners(
    rest: &str,
    line: usize,
    position_count: usize,
    texture_count: usize,
    normal_count: usize,
    face: bool,
) -> Result<Vec<Corner>, ImportError> {
    rest.split_whitespace()
        .map(|word| {
            let parts: Vec<_> = word.split('/').collect();
            let max_parts = if face { 3 } else { 2 };
            if parts.is_empty() || parts.len() > max_parts {
                return format_error(line, "invalid vertex reference");
            }
            if (parts.len() == 2 && parts[1].is_empty())
                || (parts.len() == 3 && parts[2].is_empty())
            {
                return format_error(line, "incomplete vertex reference after slash");
            }
            let position = obj_index(parts[0], position_count, line, "position")?;
            let texture = parts
                .get(1)
                .filter(|value| !value.is_empty())
                .map(|value| obj_index(value, texture_count, line, "texture coordinate"))
                .transpose()?;
            let normal = if face {
                parts
                    .get(2)
                    .filter(|value| !value.is_empty())
                    .map(|value| obj_index(value, normal_count, line, "normal"))
                    .transpose()?
            } else {
                None
            };
            Ok(Corner {
                position,
                texture,
                normal,
            })
        })
        .collect()
}

fn normalize_optional_indices(corners: &mut [Corner]) {
    let texture_count = corners
        .iter()
        .filter(|corner| corner.texture.is_some())
        .count();
    if texture_count != 0 && texture_count != corners.len() {
        for corner in &mut *corners {
            corner.texture = None;
        }
    }
    let normal_count = corners
        .iter()
        .filter(|corner| corner.normal.is_some())
        .count();
    if normal_count != 0 && normal_count != corners.len() {
        for corner in corners {
            corner.normal = None;
        }
    }
}

fn obj_index(
    value: &str,
    count: usize,
    line: usize,
    kind: &'static str,
) -> Result<usize, ImportError> {
    let parsed = value.parse::<i64>().map_err(|_| ImportError::Format {
        line,
        message: format!("found {value} instead of an integer"),
    })?;
    if parsed == 0 {
        return format_error(line, "OBJ indices are one-based and may not be zero");
    }
    let resolved = if parsed > 0 {
        parsed - 1
    } else {
        i64::try_from(count).unwrap_or(i64::MAX) + parsed
    };
    if resolved < 0 || usize::try_from(resolved).map_or(true, |index| index >= count) {
        return format_error(line, &format!("{kind} index {value} is out of range"));
    }
    Ok(resolved as usize)
}

fn logical_lines(bytes: &[u8], limit: usize) -> Result<Vec<(usize, String)>, ImportError> {
    // OBJLoader uses ISO-8859-1, whose byte-to-code-point mapping is deterministic.
    let text: String = bytes.iter().map(|byte| char::from(*byte)).collect();
    let mut result = Vec::new();
    let mut logical = String::new();
    let mut start_line = 1;
    for (offset, physical) in text.lines().enumerate() {
        let line_number = offset + 1;
        let physical = physical.strip_suffix('\r').unwrap_or(physical);
        let continued = physical.ends_with('\\');
        let part = physical.strip_suffix('\\').unwrap_or(physical);
        if logical.is_empty() {
            start_line = line_number;
        }
        logical.push_str(part);
        if logical.len() > limit {
            return Err(ImportError::Limit("logical line bytes"));
        }
        if continued {
            logical.push(' ');
        } else {
            result.push((start_line, std::mem::take(&mut logical)));
        }
    }
    if !logical.is_empty() {
        result.push((start_line, logical));
    }
    Ok(result)
}

fn split_keyword(line: &str) -> (&str, &str) {
    line.find(char::is_whitespace)
        .map_or((line, ""), |index| (&line[..index], line[index..].trim()))
}

fn parse_float_values(rest: &str, line: usize) -> Result<Vec<f32>, ImportError> {
    rest.split_whitespace()
        .map(|value| parse_float(value, line))
        .collect()
}

fn parse_vector_prefix(
    rest: &str,
    line: usize,
    required: usize,
    allow_ignored_extra: bool,
) -> Result<Vec<f32>, ImportError> {
    let words: Vec<_> = rest.split_whitespace().collect();
    let maximum = required + usize::from(allow_ignored_extra);
    if words.len() < required || words.len() > maximum {
        return format_error(line, "unexpected vector component count");
    }
    words[..required]
        .iter()
        .map(|value| parse_float(value, line))
        .collect()
}

fn parse_float(value: &str, line: usize) -> Result<f32, ImportError> {
    let value = value.parse::<f32>().map_err(|_| ImportError::Format {
        line,
        message: format!("found {value} instead of a number"),
    })?;
    if !value.is_finite() {
        return format_error(line, "non-finite numbers aren't supported");
    }
    Ok(value)
}

fn one_float(rest: &str, line: usize) -> Result<f32, ImportError> {
    let values = parse_float_values(rest, line)?;
    if values.len() != 1 {
        return format_error(line, "expected exactly one number");
    }
    Ok(values[0])
}

fn one_integer(rest: &str, line: usize) -> Result<i32, ImportError> {
    let mut words = rest.split_whitespace();
    let value = words.next().ok_or_else(|| ImportError::Format {
        line,
        message: "expected an integer".into(),
    })?;
    if words.next().is_some() {
        return format_error(line, "expected exactly one integer");
    }
    value.parse().map_err(|_| ImportError::Format {
        line,
        message: format!("found {value} instead of an integer"),
    })
}

fn resolved_material<'a>(name: &'a str, lookup: &BTreeMap<String, usize>) -> &'a str {
    if lookup.contains_key(name) {
        name
    } else {
        "default"
    }
}

fn ensure_limit(value: usize, limit: usize, name: &'static str) -> Result<(), ImportError> {
    if value > limit {
        Err(ImportError::Limit(name))
    } else {
        Ok(())
    }
}

fn format_error<T>(line: usize, message: &str) -> Result<T, ImportError> {
    Err(ImportError::Format {
        line,
        message: message.to_owned(),
    })
}
