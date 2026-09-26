//! COLLADA 1.4 projection derived from r9047 `DAELoader.java`.

use std::collections::{BTreeMap, BTreeSet};
use std::io::Cursor;

use glam::{Mat4, Quat, Vec2, Vec3};
use quick_xml::events::{BytesStart, Event};
use quick_xml::{Reader, XmlVersion};

use super::{
    ImportDiagnostics, ImportError, ImportOptions, ImportedGeometry, ImportedGroup, ImportedModel,
    ImportedShape, LineMesh, LineVertex, Material, MeshVertex, ModelBounds, TextureResource,
    TriangleMesh, resolve_resource_name,
};

pub(crate) const DAE_COMPATIBILITY_GAPS: &[&str] = &[
    "COLLADA 1.5, embedded <data> images, GLSL/CG effects, and external scene references aren't supported",
    "skin controllers retain their source mesh like DAELoader but skinning, morphing, and animations aren't evaluated",
    "the Java 3D node graph is flattened; named deformable-node transforms and shared-node identity aren't retained",
    "generated normals are face normals rather than Java 3D NormalGenerator's exact 90-degree crease sharing",
    "effect emission and vendor double-sided culling are approximated by the shared importer material schema",
    "only the first texture-coordinate set is retained, matching DAELoader's documented UVSET0 behavior",
    "absolute/network image URLs aren't fetched; archive and directory relative images are resolved",
];

#[derive(Clone, Debug, Default)]
struct Element {
    name: String,
    attributes: BTreeMap<String, String>,
    text: String,
    children: Vec<Element>,
}

impl Element {
    fn attr(&self, name: &str) -> Option<&str> {
        self.attributes.get(name).map(String::as_str)
    }

    fn child(&self, name: &str) -> Option<&Self> {
        self.children.iter().find(|child| child.name == name)
    }

    fn children_named<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a Self> {
        self.children.iter().filter(move |child| child.name == name)
    }

    fn descendants<'a>(&'a self, name: &'a str, output: &mut Vec<&'a Self>) {
        for child in &self.children {
            if child.name == name {
                output.push(child);
            }
            child.descendants(name, output);
        }
    }
}

#[derive(Clone, Debug)]
struct Source {
    values: Vec<f32>,
    stride: usize,
}

#[derive(Clone, Debug)]
struct Input {
    semantic: String,
    source: String,
    offset: usize,
}

#[derive(Clone, Debug)]
struct Corner {
    position: Vec3,
    normal: Option<Vec3>,
    uv: Option<Vec2>,
}

#[derive(Clone, Debug)]
enum PrimitiveGeometry {
    Triangles(Vec<[Corner; 3]>),
    Lines(Vec<Vec<Corner>>),
}

#[derive(Clone, Debug)]
struct GeometryPart {
    material_symbol: Option<String>,
    geometry: PrimitiveGeometry,
    supplied_normals: bool,
}

#[derive(Clone, Debug)]
struct GeometryDefinition {
    id: String,
    parts: Vec<GeometryPart>,
}

#[derive(Clone, Debug)]
struct Effect {
    material: Material,
    image: Option<String>,
}

#[derive(Default)]
struct ParseStats {
    positions: usize,
    normals: usize,
    texture_coordinates: usize,
    primitives: usize,
}

pub(crate) fn parse_dae(
    bytes: &[u8],
    source_name: &str,
    options: &ImportOptions,
    mut read_resource: impl FnMut(&str) -> Option<Vec<u8>>,
) -> Result<ImportedModel, ImportError> {
    let root = parse_xml(bytes, options)?;
    if root.name != "COLLADA" {
        return dae_error("expected COLLADA root element");
    }
    let version = root.attr("version").unwrap_or("");
    if !version.starts_with("1.4") {
        return dae_error(format!("version {version} isn't supported; expected 1.4.x"));
    }
    let asset = root.child("asset");
    let meter_scale = asset
        .and_then(|asset| asset.child("unit"))
        .and_then(|unit| unit.attr("meter"))
        .map(parse_f32)
        .transpose()?
        .unwrap_or(1.0);
    if meter_scale <= 0.0 {
        return dae_error("asset unit meter must be positive");
    }
    let up_axis = asset
        .and_then(|asset| asset.child("up_axis"))
        .map_or("Y_UP", |axis| axis.text.trim());
    let reverse_transparency = asset
        .and_then(|asset| {
            let mut tools = Vec::new();
            asset.descendants("authoring_tool", &mut tools);
            tools.first().map(|tool| tool.text.trim())
        })
        .is_some_and(old_sketchup);

    let images = read_images(&root)?;
    let effects = read_effects(&root, reverse_transparency)?;
    let (mut materials, material_lookup) = read_materials(
        &root,
        &effects,
        &images,
        source_name,
        options,
        &mut read_resource,
    )?;
    if materials.is_empty() {
        materials.push(Material::default());
    }
    let mut stats = ParseStats::default();
    let geometry_defs = read_geometries(&root, options, &mut stats)?;
    let geometries: BTreeMap<_, _> = geometry_defs
        .iter()
        .map(|geometry| (geometry.id.as_str(), geometry))
        .collect();
    let controllers = read_controllers(&root);
    let nodes = read_nodes(&root);
    let visual_scenes = read_visual_scenes(&root);
    let selected_scene = root
        .child("scene")
        .and_then(|scene| scene.child("instance_visual_scene"))
        .and_then(|instance| instance.attr("url"))
        .and_then(anchor);
    let mut groups = Vec::new();
    let mut recursion = BTreeSet::new();
    if let Some(scene) = selected_scene.and_then(|id| visual_scenes.get(id)) {
        for node in scene.children_named("node") {
            instantiate_node(
                node,
                Mat4::IDENTITY,
                &nodes,
                &geometries,
                &controllers,
                &material_lookup,
                &mut groups,
                &mut recursion,
                options,
            )?;
        }
    }
    apply_java_root_transform(&mut groups, meter_scale, up_axis);
    let bounds = calculate_bounds(&groups);
    Ok(ImportedModel {
        groups,
        materials,
        bounds,
        diagnostics: ImportDiagnostics {
            source_name: source_name.to_owned(),
            source_bytes: bytes.len() as u64,
            positions_read: stats.positions,
            texture_coordinates_read: stats.texture_coordinates,
            normals_read: stats.normals,
            source_primitives: stats.primitives,
            warnings: Vec::new(),
            compatibility_gaps: DAE_COMPATIBILITY_GAPS,
        },
    })
}

fn parse_xml(bytes: &[u8], options: &ImportOptions) -> Result<Element, ImportError> {
    let mut reader = Reader::from_reader(Cursor::new(bytes));
    reader.config_mut().trim_text(false);
    let mut buffer = Vec::new();
    let mut stack = Vec::<Element>::new();
    let mut root = None;
    let mut count = 0_usize;
    loop {
        match reader
            .read_event_into(&mut buffer)
            .map_err(|error| ImportError::DaeFormat(error.to_string()))?
        {
            Event::Start(start) => {
                push_element(&mut stack, &start, reader.decoder(), &mut count, options)?;
            }
            Event::Empty(start) => {
                push_element(&mut stack, &start, reader.decoder(), &mut count, options)?;
                close_element(&mut stack, &mut root)?;
            }
            Event::End(_) => close_element(&mut stack, &mut root)?,
            Event::Text(text) => {
                if let Some(element) = stack.last_mut() {
                    let decoded = text
                        .decode()
                        .map_err(|error| ImportError::DaeFormat(error.to_string()))?;
                    let unescaped = quick_xml::escape::unescape(&decoded)
                        .map_err(|error| ImportError::DaeFormat(error.to_string()))?;
                    element.text.push_str(&unescaped);
                }
            }
            Event::CData(text) => {
                if let Some(element) = stack.last_mut() {
                    element.text.push_str(
                        &text
                            .decode()
                            .map_err(|error| ImportError::DaeFormat(error.to_string()))?,
                    );
                }
            }
            Event::Eof => break,
            Event::GeneralRef(reference) => {
                if let Some(element) = stack.last_mut() {
                    let name = reference
                        .decode()
                        .map_err(|error| ImportError::DaeFormat(error.to_string()))?;
                    element.text.push('&');
                    element.text.push_str(&name);
                    element.text.push(';');
                }
            }
            Event::Decl(_) | Event::PI(_) | Event::Comment(_) | Event::DocType(_) => {}
        }
        buffer.clear();
    }
    if !stack.is_empty() {
        return dae_error("unclosed XML element");
    }
    root.ok_or_else(|| ImportError::DaeFormat("empty XML document".into()))
}

fn push_element(
    stack: &mut Vec<Element>,
    start: &BytesStart<'_>,
    decoder: quick_xml::encoding::Decoder,
    count: &mut usize,
    options: &ImportOptions,
) -> Result<(), ImportError> {
    *count = count.saturating_add(1);
    if *count > options.limits.max_xml_elements {
        return Err(ImportError::Limit("DAE XML element count"));
    }
    let mut attributes = BTreeMap::new();
    for attribute in start.attributes() {
        let attribute = attribute.map_err(|error| ImportError::DaeFormat(error.to_string()))?;
        attributes.insert(
            local_name(attribute.key.as_ref()),
            attribute
                .decoded_and_normalized_value(XmlVersion::Implicit1_0, decoder)
                .map_err(|error| ImportError::DaeFormat(error.to_string()))?
                .into_owned(),
        );
    }
    stack.push(Element {
        name: local_name(start.name().as_ref()),
        attributes,
        text: String::new(),
        children: Vec::new(),
    });
    Ok(())
}

fn close_element(stack: &mut Vec<Element>, root: &mut Option<Element>) -> Result<(), ImportError> {
    let element = stack
        .pop()
        .ok_or_else(|| ImportError::DaeFormat("unexpected closing element".into()))?;
    if let Some(parent) = stack.last_mut() {
        parent.children.push(element);
    } else if root.replace(element).is_some() {
        return dae_error("multiple XML root elements");
    }
    Ok(())
}

fn local_name(bytes: &[u8]) -> String {
    let bytes = bytes
        .iter()
        .rposition(|byte| *byte == b':')
        .map_or(bytes, |index| &bytes[index + 1..]);
    String::from_utf8_lossy(bytes).into_owned()
}

fn read_images(root: &Element) -> Result<BTreeMap<String, String>, ImportError> {
    let mut result = BTreeMap::new();
    let mut images = Vec::new();
    root.descendants("image", &mut images);
    for image in images {
        if image.child("data").is_some() {
            return dae_error("<data> images aren't supported by DAELoader");
        }
        if let (Some(id), Some(init)) = (image.attr("id"), image.child("init_from")) {
            result.insert(id.to_owned(), init.text.trim().to_owned());
        }
    }
    Ok(result)
}

fn read_effects(
    root: &Element,
    reverse_transparency: bool,
) -> Result<BTreeMap<String, Effect>, ImportError> {
    let mut result = BTreeMap::new();
    let mut effects = Vec::new();
    root.descendants("effect", &mut effects);
    for effect in effects {
        let (Some(id), Some(common)) = (effect.attr("id"), effect.child("profile_COMMON")) else {
            continue;
        };
        let mut surfaces = BTreeMap::new();
        let mut samplers = BTreeMap::new();
        for parameter in common.children_named("newparam") {
            let Some(sid) = parameter.attr("sid") else {
                continue;
            };
            if let Some(init) = parameter
                .child("surface")
                .and_then(|value| value.child("init_from"))
            {
                surfaces.insert(sid.to_owned(), init.text.trim().to_owned());
            }
            if let Some(source) = parameter
                .child("sampler2D")
                .and_then(|value| value.child("source"))
            {
                samplers.insert(sid.to_owned(), source.text.trim().to_owned());
            }
        }
        let shader = common.child("technique").and_then(|technique| {
            technique.children.iter().find(|child| {
                matches!(
                    child.name.as_str(),
                    "phong" | "blinn" | "lambert" | "constant"
                )
            })
        });
        let mut material = Material::java3d_default(id.to_owned());
        let mut image = None;
        if let Some(shader) = shader {
            let constant = shader.name == "constant";
            material.lighting_enabled = !constant;
            material.illumination_model = Some(if constant { 0 } else { 2 });
            if shader.name == "lambert" {
                material.specular = [0.0; 3];
                material.shininess = 1.0;
            }
            if let Some(color) = effect_color(shader, "ambient")? {
                material.ambient = color;
            }
            if let Some(color) = effect_color(shader, "diffuse")? {
                material.diffuse = color;
            }
            if let Some(color) = effect_color(shader, "specular")? {
                material.specular = color;
            }
            if constant && let Some(color) = effect_color(shader, "emission")? {
                material.ambient = color;
                material.diffuse = color;
            }
            if let Some(value) = effect_float(shader, "shininess")? {
                material.shininess = value.clamp(1.0, 128.0);
            }
            if let Some(texture) = shader
                .child("diffuse")
                .and_then(|value| value.child("texture"))
                .and_then(|value| value.attr("texture"))
            {
                image = samplers
                    .get(texture)
                    .and_then(|surface| surfaces.get(surface))
                    .cloned();
            }
            if let Some(color) = effect_color4(shader, "transparent")? {
                let factor = effect_float(shader, "transparency")?.unwrap_or(1.0);
                let opaque = shader
                    .child("transparent")
                    .and_then(|value| value.attr("opaque"))
                    .unwrap_or("A_ONE");
                let transparent = if opaque == "RGB_ZERO" {
                    (color[0] * 0.212_671 + color[1] * 0.715_160 + color[2] * 0.072_169) * factor
                } else {
                    let value = 1.0 - color[3] * factor;
                    if reverse_transparency {
                        1.0 - value
                    } else {
                        value
                    }
                };
                material.opacity = (1.0 - transparent).clamp(0.0, 1.0);
            }
        }
        result.insert(id.to_owned(), Effect { material, image });
    }
    Ok(result)
}

fn read_materials(
    root: &Element,
    effects: &BTreeMap<String, Effect>,
    images: &BTreeMap<String, String>,
    source_name: &str,
    options: &ImportOptions,
    read_resource: &mut impl FnMut(&str) -> Option<Vec<u8>>,
) -> Result<(Vec<Material>, BTreeMap<String, String>), ImportError> {
    let mut materials = vec![Material::default()];
    let mut lookup = BTreeMap::new();
    let mut elements = Vec::new();
    root.descendants("material", &mut elements);
    for element in elements {
        let Some(id) = element.attr("id") else {
            continue;
        };
        if materials.len() >= options.limits.max_materials {
            return Err(ImportError::Limit("material count"));
        }
        let name = element.attr("name").unwrap_or(id).to_owned();
        let effect_id = element
            .child("instance_effect")
            .and_then(|value| value.attr("url"))
            .and_then(anchor);
        let mut material = effect_id.and_then(|value| effects.get(value)).map_or_else(
            || Material::java3d_default(name.clone()),
            |effect| effect.material.clone(),
        );
        material.name.clone_from(&name);
        if let Some(uri) = effect_id
            .and_then(|value| effects.get(value))
            .and_then(|effect| effect.image.as_deref())
            .and_then(|image| images.get(image))
        {
            if uri.starts_with("data:") {
                return dae_error("embedded <data> image resources aren't supported");
            }
            if let Ok(relative) = percent_decode(uri)
                && let Ok(resolved) = resolve_resource_name(source_name, &relative)
                && let Some(bytes) = read_resource(&resolved)
            {
                if bytes.len() > options.limits.max_input_bytes {
                    return Err(ImportError::Limit("texture resource bytes"));
                }
                material.diffuse_map = Some(texture_resource(resolved, &bytes));
            }
        }
        lookup.insert(id.to_owned(), name);
        materials.push(material);
    }
    Ok((materials, lookup))
}

fn read_geometries(
    root: &Element,
    options: &ImportOptions,
    stats: &mut ParseStats,
) -> Result<Vec<GeometryDefinition>, ImportError> {
    let mut output = Vec::new();
    let mut elements = Vec::new();
    root.descendants("geometry", &mut elements);
    for element in elements {
        let (Some(id), Some(mesh)) = (element.attr("id"), element.child("mesh")) else {
            continue;
        };
        let mut sources = BTreeMap::new();
        for source in mesh.children_named("source") {
            let (Some(id), Some(array)) = (source.attr("id"), source.child("float_array")) else {
                continue;
            };
            let values = parse_floats(&array.text)?;
            let stride = source
                .child("technique_common")
                .and_then(|common| common.child("accessor"))
                .and_then(|accessor| accessor.attr("stride"))
                .map(parse_usize)
                .transpose()?
                .unwrap_or(1);
            if stride == 0 {
                return dae_error("source accessor stride must be positive");
            }
            sources.insert(id.to_owned(), Source { values, stride });
        }
        let mut vertices = BTreeMap::<String, Vec<Input>>::new();
        for vertex in mesh.children_named("vertices") {
            if let Some(id) = vertex.attr("id") {
                vertices.insert(id.to_owned(), read_inputs(vertex)?);
            }
        }
        let mut parts = Vec::new();
        for primitive in &mesh.children {
            if !matches!(
                primitive.name.as_str(),
                "triangles"
                    | "trifans"
                    | "tristrips"
                    | "polylist"
                    | "polygons"
                    | "lines"
                    | "linestrips"
            ) {
                continue;
            }
            let inputs = read_inputs(primitive)?;
            if let Some(part) =
                read_primitive(primitive, &inputs, &vertices, &sources, options, stats)?
            {
                parts.push(part);
            }
            if stats.positions > options.limits.max_vertices {
                return Err(ImportError::Limit("vertex references"));
            }
            if stats.normals > options.limits.max_normals {
                return Err(ImportError::Limit("normal references"));
            }
            if stats.texture_coordinates > options.limits.max_texture_coordinates {
                return Err(ImportError::Limit("texture coordinate references"));
            }
        }
        output.push(GeometryDefinition {
            id: id.to_owned(),
            parts,
        });
    }
    Ok(output)
}

fn read_inputs(element: &Element) -> Result<Vec<Input>, ImportError> {
    element
        .children_named("input")
        .map(|input| {
            Ok(Input {
                semantic: input.attr("semantic").unwrap_or("").to_owned(),
                source: input
                    .attr("source")
                    .and_then(anchor)
                    .unwrap_or("")
                    .to_owned(),
                offset: input
                    .attr("offset")
                    .map(parse_usize)
                    .transpose()?
                    .unwrap_or(0),
            })
        })
        .collect()
}

fn read_primitive(
    element: &Element,
    inputs: &[Input],
    vertices: &BTreeMap<String, Vec<Input>>,
    sources: &BTreeMap<String, Source>,
    options: &ImportOptions,
    stats: &mut ParseStats,
) -> Result<Option<GeometryPart>, ImportError> {
    let width = inputs
        .iter()
        .map(|input| input.offset + 1)
        .max()
        .unwrap_or(0);
    if width == 0 {
        return Ok(None);
    }
    let mut sequences = Vec::<Vec<Corner>>::new();
    let mut contour_triangles = Vec::<[Corner; 3]>::new();
    if element.name == "polylist" {
        let counts = element
            .child("vcount")
            .map(|value| parse_usizes(&value.text))
            .transpose()?
            .unwrap_or_default();
        let indices = element
            .child("p")
            .map(|value| parse_usizes(&value.text))
            .transpose()?
            .unwrap_or_default();
        let mut offset = 0_usize;
        for count in counts {
            if count > options.limits.max_polygon_vertices {
                return Err(ImportError::Limit("polygon vertex count"));
            }
            let end = offset
                .checked_add(count.saturating_mul(width))
                .ok_or(ImportError::Limit("primitive indices"))?;
            if end > indices.len() {
                return dae_error("polylist vcount exceeds index array");
            }
            sequences.push(read_corners(
                &indices[offset..end],
                inputs,
                vertices,
                sources,
                width,
                stats,
            )?);
            offset = end;
        }
        if offset != indices.len() {
            return dae_error("polylist has trailing indices");
        }
    } else if element.name == "polygons" {
        for polygon in element.children_named("p") {
            sequences.push(read_corners(
                &parse_usizes(&polygon.text)?,
                inputs,
                vertices,
                sources,
                width,
                stats,
            )?);
        }
        for polygon in element.children_named("ph") {
            if let Some(outer) = polygon.child("p") {
                let outer = read_corners(
                    &parse_usizes(&outer.text)?,
                    inputs,
                    vertices,
                    sources,
                    width,
                    stats,
                )?;
                let holes = polygon
                    .children_named("h")
                    .map(|hole| {
                        read_corners(
                            &parse_usizes(&hole.text)?,
                            inputs,
                            vertices,
                            sources,
                            width,
                            stats,
                        )
                    })
                    .collect::<Result<Vec<_>, _>>()?;
                contour_triangles.extend(triangulate_contours(&outer, &holes)?);
            }
        }
    } else {
        for indices in element.children_named("p") {
            sequences.push(read_corners(
                &parse_usizes(&indices.text)?,
                inputs,
                vertices,
                sources,
                width,
                stats,
            )?);
        }
    }
    let supplied_normals = sequences
        .iter()
        .flatten()
        .next()
        .is_some_and(|corner| corner.normal.is_some());
    let geometry = if matches!(element.name.as_str(), "lines" | "linestrips") {
        let mut strips = Vec::new();
        for sequence in sequences {
            if element.name == "lines" {
                strips.extend(sequence.chunks_exact(2).map(<[Corner]>::to_vec));
            } else if !sequence.is_empty() {
                strips.push(sequence);
            }
        }
        stats.primitives = stats.primitives.saturating_add(strips.len());
        PrimitiveGeometry::Lines(strips)
    } else {
        let mut triangles = contour_triangles;
        for sequence in sequences {
            if sequence.len() > options.limits.max_polygon_vertices {
                return Err(ImportError::Limit("polygon vertex count"));
            }
            match element.name.as_str() {
                "triangles" => {
                    for triangle in sequence.chunks_exact(3) {
                        triangles.push([
                            triangle[0].clone(),
                            triangle[1].clone(),
                            triangle[2].clone(),
                        ]);
                    }
                }
                "trifans" => {
                    for index in 1..sequence.len().saturating_sub(1) {
                        triangles.push([
                            sequence[0].clone(),
                            sequence[index].clone(),
                            sequence[index + 1].clone(),
                        ]);
                    }
                }
                "tristrips" => {
                    for index in 0..sequence.len().saturating_sub(2) {
                        let mut triangle = [
                            sequence[index].clone(),
                            sequence[index + 1].clone(),
                            sequence[index + 2].clone(),
                        ];
                        if index % 2 == 1 {
                            triangle.swap(0, 1);
                        }
                        triangles.push(triangle);
                    }
                }
                _ => triangles.extend(triangulate_polygon(&sequence)?),
            }
        }
        stats.primitives = stats.primitives.saturating_add(triangles.len());
        if stats.primitives > options.limits.max_primitives {
            return Err(ImportError::Limit("primitive count"));
        }
        PrimitiveGeometry::Triangles(triangles)
    };
    Ok(Some(GeometryPart {
        material_symbol: element.attr("material").map(str::to_owned),
        geometry,
        supplied_normals,
    }))
}

fn read_corners(
    indices: &[usize],
    inputs: &[Input],
    vertices: &BTreeMap<String, Vec<Input>>,
    sources: &BTreeMap<String, Source>,
    width: usize,
    stats: &mut ParseStats,
) -> Result<Vec<Corner>, ImportError> {
    if !indices.len().is_multiple_of(width) {
        return dae_error("primitive index array doesn't match input stride");
    }
    indices
        .chunks_exact(width)
        .map(|tuple| {
            let mut position = None;
            let mut normal = None;
            let mut uv = None;
            for input in inputs {
                let index = tuple[input.offset];
                if input.semantic == "VERTEX" {
                    if let Some(vertex_inputs) = vertices.get(&input.source) {
                        for input in vertex_inputs {
                            assign_semantic(
                                input,
                                index,
                                sources,
                                &mut position,
                                &mut normal,
                                &mut uv,
                                stats,
                            )?;
                        }
                    }
                } else {
                    assign_semantic(
                        input,
                        index,
                        sources,
                        &mut position,
                        &mut normal,
                        &mut uv,
                        stats,
                    )?;
                }
            }
            Ok(Corner {
                position: position.ok_or_else(|| {
                    ImportError::DaeFormat("primitive is missing POSITION input".into())
                })?,
                normal,
                uv,
            })
        })
        .collect()
}

#[allow(clippy::too_many_arguments)]
fn assign_semantic(
    input: &Input,
    index: usize,
    sources: &BTreeMap<String, Source>,
    position: &mut Option<Vec3>,
    normal: &mut Option<Vec3>,
    uv: &mut Option<Vec2>,
    stats: &mut ParseStats,
) -> Result<(), ImportError> {
    let Some(source) = sources.get(&input.source) else {
        return Ok(());
    };
    let start = index
        .checked_mul(source.stride)
        .ok_or(ImportError::Limit("source index"))?;
    match input.semantic.as_str() {
        "POSITION" => {
            *position = Some(read_vec3(source, start)?);
            stats.positions += 1;
        }
        "NORMAL" => {
            *normal = Some(read_vec3(source, start)?);
            stats.normals += 1;
        }
        "TEXCOORD" if uv.is_none() => {
            *uv = Some(read_vec2(source, start)?);
            stats.texture_coordinates += 1;
        }
        _ => {}
    }
    Ok(())
}

fn read_vec3(source: &Source, start: usize) -> Result<Vec3, ImportError> {
    if source.stride < 3 || start + 2 >= source.values.len() {
        return dae_error("source vector index is out of range");
    }
    Ok(Vec3::new(
        source.values[start],
        source.values[start + 1],
        source.values[start + 2],
    ))
}

fn read_vec2(source: &Source, start: usize) -> Result<Vec2, ImportError> {
    if source.stride < 2 || start + 1 >= source.values.len() {
        return dae_error("source UV index is out of range");
    }
    Ok(Vec2::new(source.values[start], source.values[start + 1]))
}

fn triangulate_polygon(corners: &[Corner]) -> Result<Vec<[Corner; 3]>, ImportError> {
    if corners.len() < 3 {
        return Ok(Vec::new());
    }
    if corners.len() == 3 {
        return Ok(vec![[
            corners[0].clone(),
            corners[1].clone(),
            corners[2].clone(),
        ]]);
    }
    let normal = polygon_normal(corners).abs();
    let drop_axis = if normal.x >= normal.y && normal.x >= normal.z {
        0
    } else if normal.y >= normal.z {
        1
    } else {
        2
    };
    let mut projected = Vec::with_capacity(corners.len() * 2);
    for corner in corners {
        match drop_axis {
            0 => projected.extend([f64::from(corner.position.y), f64::from(corner.position.z)]),
            1 => projected.extend([f64::from(corner.position.x), f64::from(corner.position.z)]),
            _ => projected.extend([f64::from(corner.position.x), f64::from(corner.position.y)]),
        }
    }
    let indices = earcutr::earcut(&projected, &[], 2).map_err(|error| {
        ImportError::DaeFormat(format!("polygon triangulation failed: {error}"))
    })?;
    let intended = polygon_normal(corners);
    Ok(indices
        .chunks_exact(3)
        .map(|index| {
            orient_triangle(
                [
                    corners[index[0]].clone(),
                    corners[index[1]].clone(),
                    corners[index[2]].clone(),
                ],
                intended,
            )
        })
        .collect())
}

fn triangulate_contours(
    outer: &[Corner],
    holes: &[Vec<Corner>],
) -> Result<Vec<[Corner; 3]>, ImportError> {
    if holes.is_empty() {
        return triangulate_polygon(outer);
    }
    if outer.len() < 3 {
        return Ok(Vec::new());
    }
    let intended = polygon_normal(outer);
    let normal = intended.abs();
    let drop_axis = if normal.x >= normal.y && normal.x >= normal.z {
        0
    } else if normal.y >= normal.z {
        1
    } else {
        2
    };
    let total = outer.len() + holes.iter().map(Vec::len).sum::<usize>();
    let mut corners = Vec::with_capacity(total);
    corners.extend_from_slice(outer);
    let mut hole_starts = Vec::with_capacity(holes.len());
    for hole in holes {
        hole_starts.push(corners.len());
        corners.extend_from_slice(hole);
    }
    let mut projected = Vec::with_capacity(total * 2);
    for corner in &corners {
        match drop_axis {
            0 => projected.extend([f64::from(corner.position.y), f64::from(corner.position.z)]),
            1 => projected.extend([f64::from(corner.position.x), f64::from(corner.position.z)]),
            _ => projected.extend([f64::from(corner.position.x), f64::from(corner.position.y)]),
        }
    }
    let indices = earcutr::earcut(&projected, &hole_starts, 2).map_err(|error| {
        ImportError::DaeFormat(format!("polygon contour triangulation failed: {error}"))
    })?;
    Ok(indices
        .chunks_exact(3)
        .map(|index| {
            orient_triangle(
                [
                    corners[index[0]].clone(),
                    corners[index[1]].clone(),
                    corners[index[2]].clone(),
                ],
                intended,
            )
        })
        .collect())
}

fn orient_triangle(mut triangle: [Corner; 3], intended: Vec3) -> [Corner; 3] {
    let actual = (triangle[1].position - triangle[0].position)
        .cross(triangle[2].position - triangle[0].position);
    if actual.dot(intended) < 0.0 {
        triangle.swap(1, 2);
    }
    triangle
}

fn polygon_normal(corners: &[Corner]) -> Vec3 {
    let mut normal = Vec3::ZERO;
    for (index, corner) in corners.iter().enumerate() {
        let current = corner.position;
        let next = corners[(index + 1) % corners.len()].position;
        normal.x += (current.y - next.y) * (current.z + next.z);
        normal.y += (current.z - next.z) * (current.x + next.x);
        normal.z += (current.x - next.x) * (current.y + next.y);
    }
    normal
}

fn parse_usizes(text: &str) -> Result<Vec<usize>, ImportError> {
    text.split_whitespace().map(parse_usize).collect()
}

fn parse_usize(value: &str) -> Result<usize, ImportError> {
    value
        .parse()
        .map_err(|_| ImportError::DaeFormat(format!("{value:?} isn't a nonnegative integer")))
}

fn read_controllers(root: &Element) -> BTreeMap<String, String> {
    let mut result = BTreeMap::new();
    let mut controllers = Vec::new();
    root.descendants("controller", &mut controllers);
    for controller in controllers {
        if let (Some(id), Some(source)) = (
            controller.attr("id"),
            controller
                .child("skin")
                .and_then(|skin| skin.attr("source"))
                .and_then(anchor),
        ) {
            result.insert(id.to_owned(), source.to_owned());
        }
    }
    result
}

fn read_nodes(root: &Element) -> BTreeMap<String, Element> {
    let mut result = BTreeMap::new();
    let mut nodes = Vec::new();
    root.descendants("node", &mut nodes);
    for node in nodes {
        if let Some(id) = node.attr("id") {
            result.entry(id.to_owned()).or_insert_with(|| node.clone());
        }
    }
    result
}

fn read_visual_scenes(root: &Element) -> BTreeMap<String, Element> {
    let mut result = BTreeMap::new();
    let mut scenes = Vec::new();
    root.descendants("visual_scene", &mut scenes);
    for scene in scenes {
        if let Some(id) = scene.attr("id") {
            result.insert(id.to_owned(), scene.clone());
        }
    }
    result
}

#[allow(clippy::too_many_arguments)]
fn instantiate_node(
    node: &Element,
    parent_transform: Mat4,
    nodes: &BTreeMap<String, Element>,
    geometries: &BTreeMap<&str, &GeometryDefinition>,
    controllers: &BTreeMap<String, String>,
    materials: &BTreeMap<String, String>,
    groups: &mut Vec<ImportedGroup>,
    recursion: &mut BTreeSet<String>,
    options: &ImportOptions,
) -> Result<(), ImportError> {
    let world = parent_transform * node_transform(node)?;
    let node_name = node
        .attr("name")
        .or_else(|| node.attr("id"))
        .unwrap_or("node");
    for child in &node.children {
        match child.name.as_str() {
            "instance_geometry" | "instance_controller" => {
                let Some(reference) = child.attr("url").and_then(anchor) else {
                    continue;
                };
                let geometry_id = if child.name == "instance_controller" {
                    controllers.get(reference).map_or(reference, String::as_str)
                } else {
                    reference
                };
                if let Some(geometry) = geometries.get(geometry_id) {
                    instantiate_geometry(
                        geometry,
                        child.attr("name").unwrap_or(node_name),
                        world,
                        &material_bindings(child, materials),
                        groups,
                        options,
                    )?;
                }
            }
            "instance_node" => {
                if let Some(reference) = child.attr("url").and_then(anchor) {
                    if !recursion.insert(reference.to_owned()) {
                        return dae_error("cyclic instance_node graph");
                    }
                    if let Some(instance) = nodes.get(reference) {
                        instantiate_node(
                            instance,
                            world,
                            nodes,
                            geometries,
                            controllers,
                            materials,
                            groups,
                            recursion,
                            options,
                        )?;
                    }
                    recursion.remove(reference);
                }
            }
            "node" => instantiate_node(
                child,
                world,
                nodes,
                geometries,
                controllers,
                materials,
                groups,
                recursion,
                options,
            )?,
            _ => {}
        }
    }
    Ok(())
}

fn node_transform(node: &Element) -> Result<Mat4, ImportError> {
    let mut transform = Mat4::IDENTITY;
    for child in &node.children {
        let multiplier = match child.name.as_str() {
            "matrix" => {
                let values = parse_floats(&child.text)?;
                if values.len() != 16 {
                    return dae_error("matrix must contain 16 numbers");
                }
                // `Transform3D(float[])` consumes row-major values; Collada
                // exporters used by Sweet Home 3D's oracle fixture follow it.
                Mat4::from_cols_array(&values.try_into().expect("matrix length checked"))
                    .transpose()
            }
            "translate" => {
                let values = parse_floats(&child.text)?;
                if values.len() != 3 {
                    return dae_error("translate must contain 3 numbers");
                }
                Mat4::from_translation(Vec3::new(values[0], values[1], values[2]))
            }
            "scale" => {
                let values = parse_floats(&child.text)?;
                if values.len() != 3 {
                    return dae_error("scale must contain 3 numbers");
                }
                Mat4::from_scale(Vec3::new(values[0], values[1], values[2]))
            }
            "rotate" => {
                let values = parse_floats(&child.text)?;
                if values.len() != 4 {
                    return dae_error("rotate must contain 4 numbers");
                }
                let axis = Vec3::new(values[0], values[1], values[2]).normalize_or_zero();
                Mat4::from_quat(Quat::from_axis_angle(axis, values[3].to_radians()))
            }
            _ => continue,
        };
        transform *= multiplier;
    }
    Ok(transform)
}

fn material_bindings(
    instance: &Element,
    materials: &BTreeMap<String, String>,
) -> BTreeMap<String, String> {
    let mut result = BTreeMap::new();
    let mut bindings = Vec::new();
    instance.descendants("instance_material", &mut bindings);
    for binding in bindings {
        if let (Some(symbol), Some(target)) = (
            binding.attr("symbol"),
            binding.attr("target").and_then(anchor),
        ) && let Some(name) = materials.get(target)
        {
            result.insert(symbol.to_owned(), name.clone());
        }
    }
    result
}

fn instantiate_geometry(
    geometry: &GeometryDefinition,
    group_name: &str,
    transform: Mat4,
    bindings: &BTreeMap<String, String>,
    groups: &mut Vec<ImportedGroup>,
    options: &ImportOptions,
) -> Result<(), ImportError> {
    let fallback = bindings
        .values()
        .next()
        .cloned()
        .unwrap_or_else(|| "default".into());
    let normal_transform = if transform.determinant().abs() > f32::EPSILON {
        transform.inverse().transpose()
    } else {
        Mat4::IDENTITY
    };
    let mut shapes = Vec::new();
    for (part_index, part) in geometry.parts.iter().enumerate() {
        let material = part
            .material_symbol
            .as_ref()
            .and_then(|symbol| bindings.get(symbol))
            .cloned()
            .unwrap_or_else(|| fallback.clone());
        let imported = match &part.geometry {
            PrimitiveGeometry::Triangles(triangles) => {
                let count = triangles.len().saturating_mul(3);
                if count > options.limits.max_vertices {
                    return Err(ImportError::Limit("generated mesh vertices"));
                }
                let mut vertices = Vec::with_capacity(count);
                let mut indices = Vec::with_capacity(count);
                for triangle in triangles {
                    let face_normal = (triangle[1].position - triangle[0].position)
                        .cross(triangle[2].position - triangle[0].position)
                        .normalize_or_zero();
                    for corner in triangle {
                        let index = u32::try_from(vertices.len())
                            .map_err(|_| ImportError::Limit("generated mesh vertices"))?;
                        vertices.push(MeshVertex {
                            position: transform.transform_point3(corner.position),
                            normal: normal_transform
                                .transform_vector3(corner.normal.unwrap_or(face_normal))
                                .normalize_or_zero(),
                            texture_coordinate: corner.uv,
                        });
                        indices.push(index);
                    }
                }
                ImportedGeometry::Triangles(TriangleMesh {
                    vertices,
                    indices,
                    smooth: !part.supplied_normals,
                    supplied_normals: part.supplied_normals,
                })
            }
            PrimitiveGeometry::Lines(strips) => ImportedGeometry::Lines(LineMesh {
                strips: strips
                    .iter()
                    .map(|strip| {
                        strip
                            .iter()
                            .map(|corner| LineVertex {
                                position: transform.transform_point3(corner.position),
                                texture_coordinate: corner.uv,
                            })
                            .collect()
                    })
                    .collect(),
            }),
        };
        shapes.push(ImportedShape {
            name: if part_index == 0 {
                group_name.to_owned()
            } else {
                format!("{group_name}_{part_index}")
            },
            material,
            generated_texture_coordinates: false,
            geometry: imported,
        });
    }
    if !shapes.is_empty() {
        groups.push(ImportedGroup {
            name: group_name.to_owned(),
            shapes,
        });
    }
    Ok(())
}

fn apply_java_root_transform(groups: &mut [ImportedGroup], meter_scale: f32, up_axis: &str) {
    let Some(bounds) = calculate_bounds(groups) else {
        return;
    };
    let center = (bounds.minimum + bounds.maximum) * 0.5;
    let axis = match up_axis {
        "Z_UP" => Mat4::from_rotation_x(-std::f32::consts::FRAC_PI_2),
        "X_UP" => Mat4::from_rotation_z(std::f32::consts::FRAC_PI_2),
        _ => Mat4::IDENTITY,
    };
    let transform = axis * Mat4::from_scale(Vec3::splat(meter_scale * 100.0));
    for shape in groups.iter_mut().flat_map(|group| &mut group.shapes) {
        match &mut shape.geometry {
            ImportedGeometry::Triangles(mesh) => {
                for vertex in &mut mesh.vertices {
                    vertex.position = transform.transform_point3(vertex.position - center);
                    vertex.normal = axis.transform_vector3(vertex.normal).normalize_or_zero();
                }
            }
            ImportedGeometry::Lines(lines) => {
                for vertex in lines.strips.iter_mut().flatten() {
                    vertex.position = transform.transform_point3(vertex.position - center);
                }
            }
        }
    }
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

fn effect_color(shader: &Element, channel: &str) -> Result<Option<[f32; 3]>, ImportError> {
    Ok(effect_color4(shader, channel)?.map(|value| [value[0], value[1], value[2]]))
}

fn effect_color4(shader: &Element, channel: &str) -> Result<Option<[f32; 4]>, ImportError> {
    let Some(color) = shader.child(channel).and_then(|value| value.child("color")) else {
        return Ok(None);
    };
    let values = parse_floats(&color.text)?;
    if values.len() < 4 {
        return dae_error(format!("{channel} color must contain 4 numbers"));
    }
    Ok(Some([values[0], values[1], values[2], values[3]]))
}

fn effect_float(shader: &Element, channel: &str) -> Result<Option<f32>, ImportError> {
    shader
        .child(channel)
        .and_then(|value| value.child("float"))
        .map(|value| parse_f32(value.text.trim()))
        .transpose()
}

fn parse_floats(text: &str) -> Result<Vec<f32>, ImportError> {
    text.split_whitespace().map(parse_f32).collect()
}

fn parse_f32(value: &str) -> Result<f32, ImportError> {
    let value = value
        .parse::<f32>()
        .map_err(|_| ImportError::DaeFormat(format!("{value:?} isn't a number")))?;
    if !value.is_finite() {
        return dae_error("non-finite numbers aren't supported");
    }
    Ok(value)
}

fn anchor(value: &str) -> Option<&str> {
    value.strip_prefix('#')
}

fn old_sketchup(tool: &str) -> bool {
    let Some(version) = tool.strip_prefix("Google SketchUp") else {
        return false;
    };
    let mut parts = version.trim().split('.');
    let Ok(major) = parts.next().unwrap_or("").parse::<u32>() else {
        return false;
    };
    major < 7 || (major == 7 && parts.next().is_none_or(|minor| minor < "1"))
}

fn percent_decode(value: &str) -> Result<String, ImportError> {
    if value.contains("://") || value.starts_with('/') {
        return Err(ImportError::InvalidResourceName(value.into()));
    }
    let bytes = value.as_bytes();
    let mut output = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' {
            if index + 2 >= bytes.len() {
                return dae_error("invalid percent escape in image URI");
            }
            let digits = std::str::from_utf8(&bytes[index + 1..index + 3])
                .map_err(|_| ImportError::DaeFormat("invalid image URI".into()))?;
            output.push(
                u8::from_str_radix(digits, 16)
                    .map_err(|_| ImportError::DaeFormat("invalid image URI escape".into()))?,
            );
            index += 3;
        } else {
            output.push(bytes[index]);
            index += 1;
        }
    }
    String::from_utf8(output).map_err(|_| ImportError::DaeFormat("image URI isn't UTF-8".into()))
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

fn dae_error<T>(message: impl Into<String>) -> Result<T, ImportError> {
    Err(ImportError::DaeFormat(message.into()))
}
