//! Deterministic fixtures shared by the workshop's unit and integration tests.
//!
//! Generated assets normally arrive from a GPU inference server, so the test
//! suite builds its own glTF containers instead. Keeping the builders here lets
//! the decoder, the bundle writer, and the generator tests exercise the exact
//! same bytes without reaching for a network or a fixture file.

#![doc(hidden)]

use serde_json::{Value, json};

/// The `.bin` file an unpacked fixture writes beside its document.
pub const EXTERNAL_BUFFER_NAME: &str = "scene.bin";
/// The percent-encoded image reference an unpacked fixture records, whose
/// space exercises the decoding a real exporter's URIs need.
const EXTERNAL_TEXTURE_URI_NAME: &str = "wood%20surface.png";
/// The path that reference resolves to once decoded.
pub const EXTERNAL_TEXTURE_PATH: &str = "textures/wood surface.png";

/// Wraps a glTF JSON document and an optional BIN chunk in a GLB container.
#[must_use]
pub fn glb_container(json: &[u8], binary: Option<&[u8]>) -> Vec<u8> {
    fn padded(bytes: &[u8], padding: u8) -> Vec<u8> {
        let mut padded = bytes.to_vec();
        while !padded.len().is_multiple_of(4) {
            padded.push(padding);
        }
        padded
    }

    let json = padded(json, b' ');
    let binary = binary.map(|bytes| padded(bytes, 0));
    let mut total = 12 + 8 + json.len();
    if let Some(binary) = &binary {
        total += 8 + binary.len();
    }

    let mut glb = Vec::with_capacity(total);
    glb.extend_from_slice(&0x4654_6C67_u32.to_le_bytes());
    glb.extend_from_slice(&2_u32.to_le_bytes());
    glb.extend_from_slice(&(total as u32).to_le_bytes());
    glb.extend_from_slice(&(json.len() as u32).to_le_bytes());
    glb.extend_from_slice(&0x4E4F_534A_u32.to_le_bytes());
    glb.extend_from_slice(&json);
    if let Some(binary) = binary {
        glb.extend_from_slice(&(binary.len() as u32).to_le_bytes());
        glb.extend_from_slice(&0x004E_4942_u32.to_le_bytes());
        glb.extend_from_slice(&binary);
    }
    glb
}

/// Builds a single-triangle glTF document with configurable defects.
#[derive(Clone, Debug)]
pub struct TriangleGlb {
    translation: Option<[f32; 3]>,
    scale: Option<[f32; 3]>,
    base_color: [f32; 4],
    metallic: f32,
    roughness: f32,
    mode: Option<u32>,
    overlong_accessor: bool,
    external_buffer: bool,
    external_files: bool,
    node_cycle: bool,
    texture: Option<Vec<u8>>,
    texture_coordinates: bool,
}

impl Default for TriangleGlb {
    fn default() -> Self {
        Self {
            translation: None,
            scale: None,
            base_color: [1.0, 1.0, 1.0, 1.0],
            metallic: 0.0,
            roughness: 1.0,
            mode: None,
            overlong_accessor: false,
            external_buffer: false,
            external_files: false,
            node_cycle: false,
            texture: None,
            texture_coordinates: false,
        }
    }
}

impl TriangleGlb {
    #[must_use]
    pub fn with_texture_coordinates(mut self) -> Self {
        self.texture_coordinates = true;
        self
    }
    #[must_use]
    pub fn with_translation(mut self, translation: [f32; 3]) -> Self {
        self.translation = Some(translation);
        self
    }

    #[must_use]
    pub fn with_scale(mut self, scale: [f32; 3]) -> Self {
        self.scale = Some(scale);
        self
    }

    #[must_use]
    pub fn with_material(mut self, base_color: [f32; 4], metallic: f32, roughness: f32) -> Self {
        self.base_color = base_color;
        self.metallic = metallic;
        self.roughness = roughness;
        self
    }

    #[must_use]
    pub fn with_mode(mut self, mode: u32) -> Self {
        self.mode = Some(mode);
        self
    }

    #[must_use]
    pub fn with_overlong_accessor(mut self) -> Self {
        self.overlong_accessor = true;
        self
    }

    #[must_use]
    pub fn with_external_buffer(mut self) -> Self {
        self.external_buffer = true;
        self
    }

    #[must_use]
    pub fn with_node_cycle(mut self) -> Self {
        self.node_cycle = true;
        self
    }

    /// Embeds a PNG image as the material's base color texture.
    #[must_use]
    pub fn with_texture(mut self, png: Vec<u8>) -> Self {
        self.texture = Some(png);
        self
    }

    fn binary(&self) -> Vec<u8> {
        let positions: [[f32; 3]; 3] = [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]];
        let normals: [[f32; 3]; 3] = [[0.0, 0.0, 1.0]; 3];
        let indices: [u16; 3] = [0, 1, 2];

        let mut binary = Vec::new();
        for vertex in positions {
            for component in vertex {
                binary.extend_from_slice(&component.to_le_bytes());
            }
        }
        for vertex in normals {
            for component in vertex {
                binary.extend_from_slice(&component.to_le_bytes());
            }
        }
        for index in indices {
            binary.extend_from_slice(&index.to_le_bytes());
        }
        while binary.len() % 4 != 0 {
            binary.push(0);
        }
        if self.texture_coordinates {
            for uv in [[0.0_f32, 0.0], [1.0, 0.0], [0.0, 1.0]] {
                for value in uv {
                    binary.extend_from_slice(&value.to_le_bytes());
                }
            }
        }
        if let Some(texture) = &self.texture {
            binary.extend_from_slice(texture);
            while binary.len() % 4 != 0 {
                binary.push(0);
            }
        }
        binary
    }

    /// The buffer bytes an unpacked document keeps in its `.bin` file, which
    /// exclude the texture because that becomes a file of its own.
    fn external_binary(&self) -> Vec<u8> {
        let mut fixture = self.clone();
        fixture.texture = None;
        fixture.binary()
    }

    fn document(&self, buffer_uri: Option<String>) -> Value {
        let mut buffer_views = vec![
            json!({ "buffer": 0, "byteOffset": 0, "byteLength": 36 }),
            json!({ "buffer": 0, "byteOffset": 36, "byteLength": 36 }),
            json!({ "buffer": 0, "byteOffset": 72, "byteLength": 6 }),
        ];
        if self.texture_coordinates {
            buffer_views.push(json!({"buffer":0, "byteOffset":80, "byteLength":24}));
        }
        let mut nodes = vec![{
            let mut node = json!({ "mesh": 0 });
            if let Some(translation) = self.translation {
                node["translation"] = json!(translation);
            }
            if let Some(scale) = self.scale {
                node["scale"] = json!(scale);
            }
            if self.node_cycle {
                node["children"] = json!([1]);
            }
            node
        }];
        if self.node_cycle {
            // A child that points back at its parent must not loop forever.
            nodes.push(json!({ "children": [0] }));
        }

        let mut physical = json!({
            "baseColorFactor": self.base_color,
            "metallicFactor": self.metallic,
            "roughnessFactor": self.roughness,
        });
        let mut images = Vec::new();
        let mut textures = Vec::new();
        if let Some(texture) = &self.texture {
            if self.external_files {
                // An unpacked exporter writes the image beside the document and
                // percent-encodes the space in its name.
                images.push(json!({
                    "uri": format!("textures/{EXTERNAL_TEXTURE_URI_NAME}"),
                    "mimeType": "image/png",
                }));
            } else {
                let view = buffer_views.len();
                buffer_views.push(json!({
                    "buffer": 0,
                    "byteOffset": if self.texture_coordinates { 104 } else { 80 },
                    "byteLength": texture.len(),
                }));
                images
                    .push(json!({ "bufferView": view, "mimeType": "image/png", "name": "albedo" }));
            }
            textures.push(json!({ "source": 0 }));
            physical["baseColorTexture"] = json!({ "index": 0 });
        }

        let position_count = if self.overlong_accessor { 4096 } else { 3 };
        let mut primitive = json!({
            "attributes": { "POSITION": 0, "NORMAL": 1 },
            "indices": 2,
            "material": 0,
        });
        if let Some(mode) = self.mode {
            primitive["mode"] = json!(mode);
        }
        if self.texture_coordinates {
            primitive["attributes"]["TEXCOORD_0"] = json!(3);
        }

        let mut buffer = json!({ "byteLength": self.binary().len() });
        if self.external_buffer {
            buffer["uri"] = json!("external.bin");
        } else if self.external_files {
            buffer["byteLength"] = json!(self.external_binary().len());
            buffer["uri"] = json!(EXTERNAL_BUFFER_NAME);
        } else if let Some(uri) = buffer_uri {
            buffer["uri"] = json!(uri);
        }

        let mut document = json!({
            "asset": { "version": "2.0", "generator": "sh3d-workshop-test" },
            "scene": 0,
            "scenes": [{ "nodes": [0] }],
            "nodes": nodes,
            "meshes": [{ "name": "triangle", "primitives": [primitive] }],
            "materials": [{ "name": "surface", "pbrMetallicRoughness": physical }],
            "images": images,
            "textures": textures,
            "accessors": [
                { "bufferView": 0, "componentType": 5126, "count": position_count, "type": "VEC3" },
                { "bufferView": 1, "componentType": 5126, "count": 3, "type": "VEC3" },
                { "bufferView": 2, "componentType": 5123, "count": 3, "type": "SCALAR" },
            ],
            "bufferViews": buffer_views,
            "buffers": [buffer],
        });
        if self.texture_coordinates {
            document["accessors"].as_array_mut().unwrap().push(json!({
                "bufferView":3, "componentType":5126, "count":3, "type":"VEC2"
            }));
        }
        document
    }

    /// Serializes the fixture as a GLB container.
    #[must_use]
    pub fn build(&self) -> Vec<u8> {
        let json = serde_json::to_vec(&self.document(None)).expect("fixture serializes");
        glb_container(&json, Some(&self.binary()))
    }

    /// Serializes the fixture as a plain JSON document with a data URI buffer.
    #[must_use]
    pub fn build_json_with_data_uri(&self) -> String {
        use base64::Engine;
        let encoded = base64::engine::general_purpose::STANDARD.encode(self.binary());
        let uri = format!("data:application/octet-stream;base64,{encoded}");
        serde_json::to_string(&self.document(Some(uri))).expect("fixture serializes")
    }

    /// Serializes the fixture the way an exporter unpacks it: a `.gltf`
    /// document beside the `.bin` buffer and texture files it points at.
    #[must_use]
    pub fn build_unpacked(&self) -> UnpackedGltf {
        let mut fixture = self.clone();
        fixture.external_files = true;
        let document = serde_json::to_string(&fixture.document(None)).expect("fixture serializes");
        let mut files = vec![(EXTERNAL_BUFFER_NAME.to_owned(), fixture.external_binary())];
        if let Some(texture) = &fixture.texture {
            files.push((EXTERNAL_TEXTURE_PATH.to_owned(), texture.clone()));
        }
        UnpackedGltf { document, files }
    }
}

/// A `.gltf` document together with the sibling files it references.
#[derive(Clone, Debug)]
pub struct UnpackedGltf {
    pub document: String,
    /// Relative path to bytes, as the files would sit inside an archive.
    pub files: Vec<(String, Vec<u8>)>,
}

impl UnpackedGltf {
    /// Resolves a relative path the way an unpacked directory would.
    #[must_use]
    pub fn resolve(&self, path: &str) -> Option<Vec<u8>> {
        self.files
            .iter()
            .find(|(name, _)| name == path)
            .map(|(_, bytes)| bytes.clone())
    }
}

/// Encodes a solid-color PNG usable as a texture fixture.
#[must_use]
pub fn solid_png(width: u32, height: u32, color: [u8; 3]) -> Vec<u8> {
    use image::{ImageEncoder, codecs::png::PngEncoder};

    let pixels = (0..width * height).flat_map(|_| color).collect::<Vec<_>>();
    let mut encoded = Vec::new();
    PngEncoder::new(&mut encoded)
        .write_image(&pixels, width, height, image::ExtendedColorType::Rgb8)
        .expect("fixture encodes");
    encoded
}
