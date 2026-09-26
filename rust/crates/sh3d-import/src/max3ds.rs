//! Binary 3DS projection derived from r9047 `Max3DSLoader.java`.

use std::collections::BTreeMap;

use glam::{Mat4, Quat, Vec2, Vec3};

use super::{
    ImportDiagnostics, ImportError, ImportOptions, ImportWarning, ImportedGeometry, ImportedGroup,
    ImportedModel, ImportedShape, Material, MeshVertex, ModelBounds, TextureResource, TriangleMesh,
    resolve_resource_name,
};

pub(crate) const MAX3DS_COMPATIBILITY_GAPS: &[&str] = &[
    "lights, cameras, background, fog, viewport, mesh-color, and non-triangle editor chunks are ignored like Max3DSLoader scene output",
    "only the first keyframe of position, rotation, and scale tracks is retained, matching Max3DSLoader",
    "morph, color, FOV, roll, hotspot, falloff, and hide tracks aren't evaluated",
    "material secondary/opacity/bump/specular/reflection maps and UV map transforms aren't represented",
    "two-sided material culling is recorded only as a compatibility gap because the shared material schema has no per-slot cull mode",
    "material face batches use deterministic declaration order instead of Java identity-hash ordering",
    "duplicate material-name replacement doesn't reproduce Java's orphaned pre-redefinition appearance identity",
    "multiple keyframe instances are flattened and don't retain Java 3D shared-node identity",
];

const M3DMAGIC: u16 = 0x4d4d;
const MLIBMAGIC: u16 = 0x3daa;
const CMAGIC: u16 = 0xc23d;
const EDITOR_DATA: u16 = 0x3d3d;
const KEY_FRAMER_DATA: u16 = 0xb000;
const MASTER_SCALE: u16 = 0x0100;
const MATERIAL_ENTRY: u16 = 0xafff;
const MATERIAL_NAME: u16 = 0xa000;
const MATERIAL_AMBIENT: u16 = 0xa010;
const MATERIAL_DIFFUSE: u16 = 0xa020;
const MATERIAL_SPECULAR: u16 = 0xa030;
const MATERIAL_SHININESS: u16 = 0xa040;
const MATERIAL_TRANSPARENCY: u16 = 0xa050;
const MATERIAL_TWO_SIDED: u16 = 0xa081;
const MATERIAL_TEXMAP: u16 = 0xa200;
const MATERIAL_MAPNAME: u16 = 0xa300;
const COLOR_FLOAT: u16 = 0x0010;
const COLOR_24: u16 = 0x0011;
const LINEAR_COLOR_24: u16 = 0x0012;
const LINEAR_COLOR_FLOAT: u16 = 0x0013;
const PERCENTAGE_INT: u16 = 0x0030;
const PERCENTAGE_FLOAT: u16 = 0x0031;
const NAMED_OBJECT: u16 = 0x4000;
const TRIANGLE_MESH_OBJECT: u16 = 0x4100;
const POINT_ARRAY: u16 = 0x4110;
const FACE_ARRAY: u16 = 0x4120;
const MESH_MATERIAL_GROUP: u16 = 0x4130;
const TEXTURE_COORDINATES: u16 = 0x4140;
const SMOOTHING_GROUP: u16 = 0x4150;
const MESH_MATRIX: u16 = 0x4160;
const OBJECT_NODE_TAG: u16 = 0xb002;
const NODE_ID: u16 = 0xb030;
const NODE_HIERARCHY: u16 = 0xb010;
const PIVOT: u16 = 0xb013;
const POSITION_TRACK_TAG: u16 = 0xb020;
const ROTATION_TRACK_TAG: u16 = 0xb021;
const SCALE_TRACK_TAG: u16 = 0xb022;
const TRACK_KEY_USE_TENS: u16 = 0x01;
const TRACK_KEY_USE_CONT: u16 = 0x02;
const TRACK_KEY_USE_BIAS: u16 = 0x04;
const TRACK_KEY_USE_EASE_TO: u16 = 0x08;
const TRACK_KEY_USE_EASE_FROM: u16 = 0x10;

#[derive(Clone, Debug)]
struct RawMaterial {
    material: Material,
    two_sided: bool,
}

#[derive(Clone, Debug)]
struct RawFace {
    source_index: usize,
    vertices: [usize; 3],
    material: Option<usize>,
    smoothing: Option<u32>,
}

#[derive(Clone, Debug)]
struct RawMesh {
    name: String,
    vertices: Vec<Vec3>,
    texture_coordinates: Option<Vec<Vec2>>,
    faces: Vec<RawFace>,
    inverse_mesh_transform: Option<Mat4>,
}

#[derive(Clone, Debug)]
struct KeyNode {
    id: i16,
    parent: i16,
    mesh_name: Option<String>,
    transform: Mat4,
}

struct ParseContext {
    master_scale: f32,
    materials: Vec<RawMaterial>,
    material_lookup: BTreeMap<String, usize>,
    meshes: Vec<RawMesh>,
    nodes: Vec<KeyNode>,
    chunk_count: usize,
    warnings: Vec<ImportWarning>,
}

impl Default for ParseContext {
    fn default() -> Self {
        Self {
            master_scale: 1.0,
            materials: Vec::new(),
            material_lookup: BTreeMap::new(),
            meshes: Vec::new(),
            nodes: Vec::new(),
            chunk_count: 0,
            warnings: Vec::new(),
        }
    }
}

pub(crate) fn parse_max3ds(
    bytes: &[u8],
    source_name: &str,
    options: &ImportOptions,
    mut read_resource: impl FnMut(&str) -> Option<Vec<u8>>,
) -> Result<ImportedModel, ImportError> {
    if bytes.len() < 6 {
        return max3ds_error("file is shorter than a chunk header");
    }
    let mut context = ParseContext::default();
    let root = read_chunk(bytes, 0, &mut context, options)?;
    match root.id {
        M3DMAGIC | MLIBMAGIC | CMAGIC => {
            parse_root_chunks(
                root.payload,
                source_name,
                options,
                &mut read_resource,
                &mut context,
            )?;
        }
        EDITOR_DATA => {
            parse_editor(
                root.payload,
                source_name,
                options,
                &mut read_resource,
                &mut context,
            )?;
        }
        _ => return max3ds_error("bad 3DS magic number"),
    }

    if context.materials.iter().any(|material| material.two_sided) {
        context.warnings.push(ImportWarning {
            line: None,
            message: "3DS two-sided material parsed; per-material culling isn't represented".into(),
        });
    }
    let positions_read = context.meshes.iter().map(|mesh| mesh.vertices.len()).sum();
    let texture_coordinates_read = context
        .meshes
        .iter()
        .filter_map(|mesh| mesh.texture_coordinates.as_ref())
        .map(Vec::len)
        .sum();
    let source_primitives = context.meshes.iter().map(|mesh| mesh.faces.len()).sum();
    if positions_read > options.limits.max_vertices {
        return Err(ImportError::Limit("vertex count"));
    }
    if texture_coordinates_read > options.limits.max_texture_coordinates {
        return Err(ImportError::Limit("texture coordinate count"));
    }
    if source_primitives > options.limits.max_primitives {
        return Err(ImportError::Limit("primitive count"));
    }
    let (groups, generated_normals) = build_scene(&context, options)?;
    let bounds = calculate_bounds(&groups);
    let mut materials = vec![Material::default()];
    materials.extend(context.materials.iter().map(|raw| raw.material.clone()));
    Ok(ImportedModel {
        groups,
        materials,
        bounds,
        diagnostics: ImportDiagnostics {
            source_name: source_name.to_owned(),
            source_bytes: bytes.len() as u64,
            positions_read,
            texture_coordinates_read,
            normals_read: generated_normals,
            source_primitives,
            warnings: context.warnings.clone(),
            compatibility_gaps: MAX3DS_COMPATIBILITY_GAPS,
        },
    })
}

fn parse_root_chunks(
    data: &[u8],
    source_name: &str,
    options: &ImportOptions,
    read_resource: &mut impl FnMut(&str) -> Option<Vec<u8>>,
    context: &mut ParseContext,
) -> Result<(), ImportError> {
    for_each_chunk(data, context, options, |chunk, context| match chunk.id {
        EDITOR_DATA => parse_editor(chunk.payload, source_name, options, read_resource, context),
        KEY_FRAMER_DATA => parse_keyframer(chunk.payload, options, context),
        _ => Ok(()),
    })
}

fn parse_editor(
    data: &[u8],
    source_name: &str,
    options: &ImportOptions,
    read_resource: &mut impl FnMut(&str) -> Option<Vec<u8>>,
    context: &mut ParseContext,
) -> Result<(), ImportError> {
    for_each_chunk(data, context, options, |chunk, context| match chunk.id {
        MASTER_SCALE => {
            let mut input = BinaryReader::new(chunk.payload);
            context.master_scale = input.f32()?;
            if !context.master_scale.is_finite() {
                return max3ds_error("MASTER_SCALE isn't finite");
            }
            Ok(())
        }
        MATERIAL_ENTRY => {
            let material =
                parse_material(chunk.payload, source_name, options, read_resource, context)?;
            if context.materials.len() >= options.limits.max_materials {
                return Err(ImportError::Limit("material count"));
            }
            let index = context.materials.len();
            context
                .material_lookup
                .insert(material.material.name.clone(), index);
            context.materials.push(material);
            Ok(())
        }
        NAMED_OBJECT => parse_named_object(chunk.payload, options, context),
        _ => Ok(()),
    })
}

fn parse_named_object(
    data: &[u8],
    options: &ImportOptions,
    context: &mut ParseContext,
) -> Result<(), ImportError> {
    let mut input = BinaryReader::new(data);
    let name = input.string(options.limits.max_logical_line_bytes)?;
    let children = input.remaining();
    for_each_chunk(children, context, options, |chunk, context| {
        if chunk.id == TRIANGLE_MESH_OBJECT {
            let mesh = parse_mesh(chunk.payload, &name, options, context)?;
            context.meshes.push(mesh);
        }
        Ok(())
    })
}

fn parse_mesh(
    data: &[u8],
    name: &str,
    options: &ImportOptions,
    context: &mut ParseContext,
) -> Result<RawMesh, ImportError> {
    let mut vertices = Vec::new();
    let mut texture_coordinates = None;
    let mut faces = Vec::new();
    let mut inverse_mesh_transform = None;
    for_each_chunk(data, context, options, |chunk, context| {
        match chunk.id {
            POINT_ARRAY => {
                let mut input = BinaryReader::new(chunk.payload);
                let count = usize::from(input.u16()?);
                if count > options.limits.max_vertices {
                    return Err(ImportError::Limit("vertex count"));
                }
                vertices = (0..count)
                    .map(|_| input.vec3())
                    .collect::<Result<Vec<_>, _>>()?;
                input.require_end("POINT_ARRAY")?;
            }
            TEXTURE_COORDINATES => {
                let mut input = BinaryReader::new(chunk.payload);
                let count = usize::from(input.u16()?);
                if count > options.limits.max_texture_coordinates {
                    return Err(ImportError::Limit("texture coordinate count"));
                }
                let values = (0..count)
                    .map(|_| Ok(Vec2::new(input.f32()?, input.f32()?)))
                    .collect::<Result<Vec<_>, ImportError>>()?;
                input.require_end("TEXTURE_COORDINATES")?;
                texture_coordinates = Some(values);
            }
            FACE_ARRAY => {
                faces = parse_faces(chunk.payload, options, context)?;
            }
            MESH_MATRIX => {
                inverse_mesh_transform = parse_mesh_matrix(chunk.payload)?;
            }
            _ => {}
        }
        Ok(())
    })?;
    if faces.len() > options.limits.max_primitives {
        return Err(ImportError::Limit("primitive count"));
    }
    if !faces.is_empty() && vertices.is_empty() {
        return max3ds_error(format!("mesh {name:?} has faces but no vertices"));
    }
    for face in &faces {
        if face.vertices.iter().any(|index| *index >= vertices.len()) {
            return max3ds_error(format!("mesh {name:?} face index is out of range"));
        }
    }
    if let Some(texture_coordinates) = &texture_coordinates
        && !faces.is_empty()
        && texture_coordinates.len() < vertices.len()
    {
        return max3ds_error(format!(
            "mesh {name:?} has fewer texture coordinates than vertices"
        ));
    }
    Ok(RawMesh {
        name: name.to_owned(),
        vertices,
        texture_coordinates,
        faces,
        inverse_mesh_transform,
    })
}

fn parse_faces(
    data: &[u8],
    options: &ImportOptions,
    context: &mut ParseContext,
) -> Result<Vec<RawFace>, ImportError> {
    let mut input = BinaryReader::new(data);
    let count = usize::from(input.u16()?);
    if count > options.limits.max_primitives {
        return Err(ImportError::Limit("face count"));
    }
    let mut faces = Vec::with_capacity(count);
    for source_index in 0..count {
        faces.push(RawFace {
            source_index,
            vertices: [
                usize::from(input.u16()?),
                usize::from(input.u16()?),
                usize::from(input.u16()?),
            ],
            material: None,
            smoothing: None,
        });
        let _flags = input.u16()?;
    }
    let children = input.remaining();
    let material_lookup = context.material_lookup.clone();
    for_each_chunk(children, context, options, |chunk, _context| {
        match chunk.id {
            MESH_MATERIAL_GROUP => {
                let mut input = BinaryReader::new(chunk.payload);
                let name = input.string(options.limits.max_logical_line_bytes)?;
                let material = material_lookup.get(&name).copied();
                let indices = usize::from(input.u16()?);
                for _ in 0..indices {
                    let index = usize::from(input.u16()?);
                    if let Some(face) = faces.get_mut(index) {
                        face.material = material;
                    }
                }
                input.require_end("MESH_MATERIAL_GROUP")?;
            }
            SMOOTHING_GROUP => {
                let mut input = BinaryReader::new(chunk.payload);
                for face in &mut faces {
                    face.smoothing = Some(input.u32()?);
                }
                input.require_end("SMOOTHING_GROUP")?;
            }
            _ => {}
        }
        Ok(())
    })?;
    Ok(faces)
}

fn parse_mesh_matrix(data: &[u8]) -> Result<Option<Mat4>, ImportError> {
    let mut input = BinaryReader::new(data);
    let x = input.vec3()?;
    let y = input.vec3()?;
    let z = input.vec3()?;
    let origin = input.vec3()?;
    input.require_end("MESH_MATRIX")?;
    let matrix = Mat4::from_cols(
        x.extend(0.0),
        y.extend(0.0),
        z.extend(0.0),
        origin.extend(1.0),
    );
    Ok((matrix.determinant().abs() > f32::EPSILON).then(|| matrix.inverse()))
}

fn parse_material(
    data: &[u8],
    source_name: &str,
    options: &ImportOptions,
    read_resource: &mut impl FnMut(&str) -> Option<Vec<u8>>,
    context: &mut ParseContext,
) -> Result<RawMaterial, ImportError> {
    let mut name = None;
    let mut ambient = None;
    let mut diffuse = None;
    let mut specular = None;
    let mut shininess = None;
    let mut transparency = None;
    let mut texture = None;
    let mut two_sided = false;
    for_each_chunk(data, context, options, |chunk, context| {
        match chunk.id {
            MATERIAL_NAME => {
                name = Some(
                    BinaryReader::new(chunk.payload)
                        .string(options.limits.max_logical_line_bytes)?,
                );
            }
            MATERIAL_AMBIENT => ambient = Some(parse_color(chunk.payload, options, context)?),
            MATERIAL_DIFFUSE => diffuse = Some(parse_color(chunk.payload, options, context)?),
            MATERIAL_SPECULAR => specular = Some(parse_color(chunk.payload, options, context)?),
            MATERIAL_SHININESS => {
                shininess = Some(parse_percentage(chunk.payload, options, context)?)
            }
            MATERIAL_TRANSPARENCY => {
                transparency = Some(parse_percentage(chunk.payload, options, context)?)
            }
            MATERIAL_TWO_SIDED => two_sided = true,
            MATERIAL_TEXMAP => {
                texture =
                    parse_texture_map(chunk.payload, source_name, options, read_resource, context)?;
            }
            _ => {}
        }
        Ok(())
    })?;
    let name = name.unwrap_or_else(|| format!("material_{}", context.materials.len()));
    let mut material = Material::java3d_default(name);
    if let Some(ambient) = ambient {
        material.ambient = ambient;
    }
    if let Some(diffuse) = diffuse {
        material.diffuse = diffuse;
    }
    if let Some(value) = shininess {
        material.shininess = (value * 128.0 * 0.6).clamp(0.0, 128.0);
    }
    if let Some(specular) = specular {
        material.specular = if let Some(shininess) = shininess {
            specular.map(|value| value * shininess)
        } else {
            specular
        };
    }
    if let Some(transparency) = transparency
        && transparency > 0.0
    {
        material.opacity = 1.0 - transparency.min(1.0);
    }
    material.diffuse_map = texture;
    Ok(RawMaterial {
        material,
        two_sided,
    })
}

fn parse_color(
    data: &[u8],
    options: &ImportOptions,
    context: &mut ParseContext,
) -> Result<[f32; 3], ImportError> {
    let mut color = None;
    let mut linear = false;
    for_each_chunk(data, context, options, |chunk, _| {
        let mut input = BinaryReader::new(chunk.payload);
        match chunk.id {
            LINEAR_COLOR_24 => {
                linear = true;
                color = Some([
                    f32::from(input.u8()?) / 255.0,
                    f32::from(input.u8()?) / 255.0,
                    f32::from(input.u8()?) / 255.0,
                ]);
            }
            COLOR_24 if !linear => {
                color = Some([
                    f32::from(input.u8()?) / 255.0,
                    f32::from(input.u8()?) / 255.0,
                    f32::from(input.u8()?) / 255.0,
                ]);
            }
            LINEAR_COLOR_FLOAT => {
                linear = true;
                color = Some([input.f32()?, input.f32()?, input.f32()?]);
            }
            COLOR_FLOAT if !linear => {
                color = Some([input.f32()?, input.f32()?, input.f32()?]);
            }
            _ => {}
        }
        Ok(())
    })?;
    color.ok_or_else(|| ImportError::Max3dsFormat("expected color value".into()))
}

fn parse_percentage(
    data: &[u8],
    options: &ImportOptions,
    context: &mut ParseContext,
) -> Result<f32, ImportError> {
    let mut percentage = None;
    for_each_chunk(data, context, options, |chunk, _| {
        let mut input = BinaryReader::new(chunk.payload);
        match chunk.id {
            PERCENTAGE_INT => percentage = Some(f32::from(input.i16()?) / 100.0),
            PERCENTAGE_FLOAT => percentage = Some(input.f32()?),
            _ => {}
        }
        Ok(())
    })?;
    percentage.ok_or_else(|| ImportError::Max3dsFormat("expected percentage value".into()))
}

fn parse_texture_map(
    data: &[u8],
    source_name: &str,
    options: &ImportOptions,
    read_resource: &mut impl FnMut(&str) -> Option<Vec<u8>>,
    context: &mut ParseContext,
) -> Result<Option<TextureResource>, ImportError> {
    let mut map_name = None;
    for_each_chunk(data, context, options, |chunk, _| {
        if chunk.id == MATERIAL_MAPNAME {
            map_name = Some(
                BinaryReader::new(chunk.payload).string(options.limits.max_logical_line_bytes)?,
            );
        }
        Ok(())
    })?;
    let Some(map_name) = map_name else {
        return Ok(None);
    };
    let Ok(resolved) = resolve_resource_name(source_name, &map_name) else {
        return Ok(None);
    };
    let Some(bytes) = read_resource(&resolved) else {
        return Ok(None);
    };
    if bytes.len() > options.limits.max_input_bytes {
        return Err(ImportError::Limit("texture resource bytes"));
    }
    Ok(Some(texture_resource(resolved, &bytes)))
}

fn parse_keyframer(
    data: &[u8],
    options: &ImportOptions,
    context: &mut ParseContext,
) -> Result<(), ImportError> {
    for_each_chunk(data, context, options, |chunk, context| {
        if chunk.id == OBJECT_NODE_TAG {
            if context.nodes.len() >= options.limits.max_keyframe_nodes {
                return Err(ImportError::Limit("keyframe node count"));
            }
            let node = parse_object_node(chunk.payload, options, context)?;
            context.nodes.push(node);
        }
        Ok(())
    })
}

fn parse_object_node(
    data: &[u8],
    options: &ImportOptions,
    context: &mut ParseContext,
) -> Result<KeyNode, ImportError> {
    let mut id = -1_i16;
    let mut parent = -1_i16;
    let mut mesh_name = None;
    let mut pivot = None;
    let mut position = None;
    let mut rotation = None;
    let mut scale = None;
    for_each_chunk(data, context, options, |chunk, _| {
        let mut input = BinaryReader::new(chunk.payload);
        match chunk.id {
            NODE_ID => id = input.i16()?,
            NODE_HIERARCHY => {
                let name = input.string(options.limits.max_logical_line_bytes)?;
                let _flags1 = input.u16()?;
                let _flags2 = input.u16()?;
                parent = input.i16()?;
                if name != "$$$DUMMY" {
                    mesh_name = Some(name);
                }
            }
            PIVOT => pivot = Some(input.vec3()?),
            POSITION_TRACK_TAG => {
                parse_track_header(&mut input)?;
                position = Some(input.vec3()?);
            }
            ROTATION_TRACK_TAG => {
                parse_track_header(&mut input)?;
                rotation = Some((input.f32()?, input.vec3()?));
            }
            SCALE_TRACK_TAG => {
                parse_track_header(&mut input)?;
                scale = Some(input.vec3()?);
            }
            _ => {}
        }
        Ok(())
    })?;
    let mut transform = Mat4::IDENTITY;
    if let Some(position) = position {
        transform *= Mat4::from_translation(position);
    }
    if let Some((angle, axis)) = rotation
        && angle != 0.0
        && axis.length_squared() > 0.0
    {
        transform *= Mat4::from_quat(Quat::from_axis_angle(axis.normalize(), -angle));
    }
    if let Some(scale) = scale {
        transform *= Mat4::from_scale(scale);
    }
    if let Some(pivot) = pivot
        && mesh_name.is_some()
    {
        transform *= Mat4::from_translation(-pivot);
    }
    Ok(KeyNode {
        id,
        parent,
        mesh_name,
        transform,
    })
}

fn parse_track_header(input: &mut BinaryReader<'_>) -> Result<(), ImportError> {
    let _track_flags = input.u16()?;
    let _unknown1 = input.u32()?;
    let _unknown2 = input.u32()?;
    let _key_count = input.i32()?;
    let _frame_index = input.i32()?;
    let flags = input.u16()?;
    for flag in [
        TRACK_KEY_USE_TENS,
        TRACK_KEY_USE_CONT,
        TRACK_KEY_USE_BIAS,
        TRACK_KEY_USE_EASE_TO,
        TRACK_KEY_USE_EASE_FROM,
    ] {
        if flags & flag != 0 {
            let _value = input.f32()?;
        }
    }
    Ok(())
}

fn build_scene(
    context: &ParseContext,
    options: &ImportOptions,
) -> Result<(Vec<ImportedGroup>, usize), ImportError> {
    let root = Mat4::from_rotation_x(-std::f32::consts::FRAC_PI_2)
        * Mat4::from_scale(Vec3::splat(context.master_scale));
    let mut node_world = BTreeMap::<i16, Mat4>::new();
    let mut instances = BTreeMap::<String, Vec<Mat4>>::new();
    for node in &context.nodes {
        let parent = if node.parent == -1 {
            Mat4::IDENTITY
        } else {
            *node_world.get(&node.parent).ok_or_else(|| {
                ImportError::Max3dsFormat("inconsistent keyframe node hierarchy".into())
            })?
        };
        let world = parent * node.transform;
        node_world.insert(node.id, world);
        if let Some(mesh_name) = &node.mesh_name {
            instances.entry(mesh_name.clone()).or_default().push(world);
        }
    }

    let mut groups = Vec::new();
    let mut normal_count = 0_usize;
    for mesh in &context.meshes {
        if mesh.faces.is_empty() {
            continue;
        }
        let normals = generate_normals(mesh);
        normal_count = normal_count.saturating_add(normals.len() * 3);
        if normal_count > options.limits.max_normals {
            return Err(ImportError::Limit("generated normal count"));
        }
        let mesh_transform = mesh.inverse_mesh_transform.unwrap_or(Mat4::IDENTITY);
        if let Some(mesh_instances) = instances.get(&mesh.name) {
            for instance in mesh_instances {
                groups.push(build_mesh_group(
                    mesh,
                    &normals,
                    root * *instance * mesh_transform,
                    context,
                    options,
                )?);
            }
        } else {
            groups.push(build_mesh_group(
                mesh,
                &normals,
                root * mesh_transform,
                context,
                options,
            )?);
        }
    }
    Ok((groups, normal_count))
}

fn generate_normals(mesh: &RawMesh) -> Vec<[Vec3; 3]> {
    let mut defaults = Vec::<[Vec3; 3]>::with_capacity(mesh.faces.len());
    let mut shared = vec![Vec::<(usize, Vec3)>::new(); mesh.vertices.len()];
    for (face_index, face) in mesh.faces.iter().enumerate() {
        let mut face_normals = [Vec3::ZERO; 3];
        for (corner, face_normal) in face_normals.iter_mut().enumerate() {
            let vertex_index = face.vertices[corner];
            let current = mesh.vertices[vertex_index];
            let next = mesh.vertices[face.vertices[(corner + 1) % 3]];
            let previous = mesh.vertices[face.vertices[(corner + 2) % 3]];
            let vector1 = next - current;
            let vector2 = previous - current;
            let cross = vector1.cross(vector2);
            let length = cross.length();
            let normal = if length > 0.0 {
                cross * (length.atan2(vector1.dot(vector2)) / length)
            } else {
                Vec3::ZERO
            };
            *face_normal = normal;
            shared[vertex_index].push((face_index, normal));
        }
        defaults.push(face_normals);
    }
    let mut output = vec![[Vec3::ZERO; 3]; mesh.faces.len()];
    for (face_index, (face, output_normals)) in mesh.faces.iter().zip(output.iter_mut()).enumerate()
    {
        for (corner, output_normal) in output_normals.iter_mut().enumerate() {
            let vertex_index = face.vertices[corner];
            let default = defaults[face_index][corner];
            let mut normal = Vec3::ZERO;
            if let Some(group) = face.smoothing {
                let mut connected = group;
                for (shared_face_index, _) in &shared[vertex_index] {
                    if let Some(shared_group) = mesh.faces[*shared_face_index].smoothing
                        && group & shared_group != 0
                    {
                        connected |= shared_group;
                    }
                }
                for (shared_face_index, shared_normal) in &shared[vertex_index] {
                    if mesh.faces[*shared_face_index]
                        .smoothing
                        .is_some_and(|shared_group| connected & shared_group != 0)
                    {
                        normal += *shared_normal;
                    }
                }
            } else {
                for (shared_face_index, shared_normal) in &shared[vertex_index] {
                    if mesh.faces[*shared_face_index].smoothing.is_none()
                        && (*shared_face_index == face_index || shared_normal.dot(default) > 0.0)
                    {
                        normal += *shared_normal;
                    }
                }
            }
            *output_normal = if normal.length_squared() > 0.0 {
                normal.normalize()
            } else {
                default.normalize_or_zero()
            };
        }
    }
    output
}

fn build_mesh_group(
    mesh: &RawMesh,
    normals: &[[Vec3; 3]],
    transform: Mat4,
    context: &ParseContext,
    options: &ImportOptions,
) -> Result<ImportedGroup, ImportError> {
    let mut face_order: Vec<_> = (0..mesh.faces.len()).collect();
    face_order.sort_by_key(|index| {
        let face = &mesh.faces[*index];
        (
            face.material.map_or(0, |material| material + 1),
            face.source_index,
        )
    });
    let normal_transform = if transform.determinant().abs() > f32::EPSILON {
        transform.inverse().transpose()
    } else {
        Mat4::IDENTITY
    };
    let mut shapes = Vec::new();
    let mut start = 0_usize;
    while start < face_order.len() {
        let material_index = mesh.faces[face_order[start]].material;
        let mut end = start + 1;
        while end < face_order.len() && mesh.faces[face_order[end]].material == material_index {
            end += 1;
        }
        let vertex_count = (end - start).saturating_mul(3);
        if vertex_count > options.limits.max_vertices {
            return Err(ImportError::Limit("generated mesh vertices"));
        }
        let mut vertices = Vec::with_capacity(vertex_count);
        let mut indices = Vec::with_capacity(vertex_count);
        for face_index in &face_order[start..end] {
            let face = &mesh.faces[*face_index];
            for (corner, vertex_index) in face.vertices.iter().copied().enumerate() {
                let index = u32::try_from(vertices.len())
                    .map_err(|_| ImportError::Limit("generated mesh vertices"))?;
                vertices.push(MeshVertex {
                    position: transform.transform_point3(mesh.vertices[vertex_index]),
                    normal: normal_transform
                        .transform_vector3(normals[*face_index][corner])
                        .normalize_or_zero(),
                    texture_coordinate: mesh
                        .texture_coordinates
                        .as_ref()
                        .map(|coordinates| coordinates[vertex_index]),
                });
                indices.push(index);
            }
        }
        let material_name = material_index.map_or("default", |index| {
            context.materials[index].material.name.as_str()
        });
        shapes.push(ImportedShape {
            name: if start == 0 {
                mesh.name.clone()
            } else {
                format!("{}_{}", mesh.name, start)
            },
            material: material_name.to_owned(),
            generated_texture_coordinates: false,
            geometry: ImportedGeometry::Triangles(TriangleMesh {
                vertices,
                indices,
                smooth: true,
                supplied_normals: false,
            }),
        });
        start = end;
    }
    Ok(ImportedGroup {
        name: mesh.name.clone(),
        shapes,
    })
}

fn calculate_bounds(groups: &[ImportedGroup]) -> Option<ModelBounds> {
    let mut minimum = Vec3::splat(f32::INFINITY);
    let mut maximum = Vec3::splat(f32::NEG_INFINITY);
    let mut any = false;
    for vertex in groups
        .iter()
        .flat_map(|group| &group.shapes)
        .filter_map(|shape| match &shape.geometry {
            ImportedGeometry::Triangles(mesh) => Some(mesh.vertices.as_slice()),
            ImportedGeometry::Lines(_) => None,
        })
        .flatten()
    {
        minimum = minimum.min(vertex.position);
        maximum = maximum.max(vertex.position);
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

#[derive(Clone, Copy)]
struct Chunk<'a> {
    id: u16,
    payload: &'a [u8],
    total_len: usize,
}

fn read_chunk<'a>(
    data: &'a [u8],
    offset: usize,
    context: &mut ParseContext,
    options: &ImportOptions,
) -> Result<Chunk<'a>, ImportError> {
    let header_end = offset
        .checked_add(6)
        .ok_or(ImportError::Limit("chunk offset"))?;
    if header_end > data.len() {
        return max3ds_error("truncated chunk header");
    }
    let id = u16::from_le_bytes([data[offset], data[offset + 1]]);
    let length = u32::from_le_bytes([
        data[offset + 2],
        data[offset + 3],
        data[offset + 4],
        data[offset + 5],
    ]);
    let length = usize::try_from(length).map_err(|_| ImportError::Limit("chunk length"))?;
    if length < 6 {
        return max3ds_error(format!("chunk {id:#06x} length is less than 6"));
    }
    let end = offset
        .checked_add(length)
        .ok_or(ImportError::Limit("chunk length"))?;
    if end > data.len() {
        return max3ds_error(format!("chunk {id:#06x} is shorter than declared"));
    }
    context.chunk_count = context.chunk_count.saturating_add(1);
    if context.chunk_count > options.limits.max_binary_chunks {
        return Err(ImportError::Limit("3DS chunk count"));
    }
    Ok(Chunk {
        id,
        payload: &data[header_end..end],
        total_len: length,
    })
}

fn for_each_chunk(
    data: &[u8],
    context: &mut ParseContext,
    options: &ImportOptions,
    mut callback: impl FnMut(Chunk<'_>, &mut ParseContext) -> Result<(), ImportError>,
) -> Result<(), ImportError> {
    let mut offset = 0_usize;
    while offset < data.len() {
        let chunk = read_chunk(data, offset, context, options)?;
        callback(chunk, context)?;
        offset = offset
            .checked_add(chunk.total_len)
            .ok_or(ImportError::Limit("chunk offset"))?;
    }
    Ok(())
}

struct BinaryReader<'a> {
    data: &'a [u8],
    offset: usize,
}

impl<'a> BinaryReader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data, offset: 0 }
    }

    fn take(&mut self, count: usize) -> Result<&'a [u8], ImportError> {
        let end = self
            .offset
            .checked_add(count)
            .ok_or(ImportError::Limit("binary read offset"))?;
        if end > self.data.len() {
            return max3ds_error("unexpected end of chunk");
        }
        let bytes = &self.data[self.offset..end];
        self.offset = end;
        Ok(bytes)
    }

    fn u8(&mut self) -> Result<u8, ImportError> {
        Ok(self.take(1)?[0])
    }

    fn u16(&mut self) -> Result<u16, ImportError> {
        Ok(u16::from_le_bytes(
            self.take(2)?.try_into().expect("length checked"),
        ))
    }

    fn i16(&mut self) -> Result<i16, ImportError> {
        Ok(i16::from_le_bytes(
            self.take(2)?.try_into().expect("length checked"),
        ))
    }

    fn u32(&mut self) -> Result<u32, ImportError> {
        Ok(u32::from_le_bytes(
            self.take(4)?.try_into().expect("length checked"),
        ))
    }

    fn i32(&mut self) -> Result<i32, ImportError> {
        Ok(i32::from_le_bytes(
            self.take(4)?.try_into().expect("length checked"),
        ))
    }

    fn f32(&mut self) -> Result<f32, ImportError> {
        let value = f32::from_bits(self.u32()?);
        if !value.is_finite() {
            return max3ds_error("non-finite float isn't supported");
        }
        Ok(value)
    }

    fn vec3(&mut self) -> Result<Vec3, ImportError> {
        Ok(Vec3::new(self.f32()?, self.f32()?, self.f32()?))
    }

    fn string(&mut self, limit: usize) -> Result<String, ImportError> {
        let remainder = &self.data[self.offset..];
        let length = remainder
            .iter()
            .position(|byte| *byte == 0)
            .ok_or_else(|| ImportError::Max3dsFormat("unterminated string".into()))?;
        if length > limit {
            return Err(ImportError::Limit("3DS string bytes"));
        }
        let bytes = self.take(length + 1)?;
        Ok(bytes[..length]
            .iter()
            .map(|byte| char::from(*byte))
            .collect())
    }

    fn remaining(&mut self) -> &'a [u8] {
        let remaining = &self.data[self.offset..];
        self.offset = self.data.len();
        remaining
    }

    fn require_end(&self, chunk: &str) -> Result<(), ImportError> {
        if self.offset == self.data.len() {
            Ok(())
        } else {
            max3ds_error(format!("{chunk} contains trailing bytes"))
        }
    }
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

fn max3ds_error<T>(message: impl Into<String>) -> Result<T, ImportError> {
    Err(ImportError::Max3dsFormat(message.into()))
}
