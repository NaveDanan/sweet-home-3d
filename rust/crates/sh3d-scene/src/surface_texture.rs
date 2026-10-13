//! Java-derived room and wall `HomeTexture` projection.

use std::collections::BTreeMap;

use glam::{Mat3, Vec2};
use sh3d_core::{Home, HomeTexture, ObjectId};

use crate::furniture_model::ModelContentResolver;
use crate::texture::{content_hash64, decode_texture};
use crate::{
    SceneGraph, SceneMaterialSlot, SceneMesh, SceneMeshPart, SceneModelTexture,
    TextureDecodeOptions,
};

pub const SURFACE_TEXTURE_COMPATIBILITY_GAPS: &[&str] = &[];

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SurfaceTextureOptions {
    pub decode: TextureDecodeOptions,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SceneTextureTransform {
    /// Homogeneous 2D texture transform matching Java `S * R * T`.
    pub matrix: Mat3,
}

impl SceneTextureTransform {
    #[must_use]
    pub fn transform(self, coordinate_cm: Vec2) -> Vec2 {
        self.matrix.transform_point2(coordinate_cm)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct SceneSurfaceTextureBinding {
    pub mesh_key: String,
    pub texture_index: usize,
    pub transform: SceneTextureTransform,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SceneSurfaceTextureIssue {
    pub mesh_key: String,
    pub locator: String,
    pub message: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SceneSurfaceTextures {
    pub finishes: Vec<crate::SceneFinishBinding>,
    pub textures: Vec<SceneModelTexture>,
    pub bindings: Vec<SceneSurfaceTextureBinding>,
    pub issues: Vec<SceneSurfaceTextureIssue>,
}

impl SceneSurfaceTextures {
    #[must_use]
    pub fn semantic_hash64(&self) -> u64 {
        let mut hash = SurfaceHash::default();
        // An absent Finish must keep the established v1 texture identity.
        // Retain the existing finish-aware prefix for nonempty bindings.
        if !self.finishes.is_empty() {
            hash.text(&format!("{:?}", self.finishes));
        }
        hash.text("SH3D-SURFACE-TEXTURES-v1");
        hash.usize(self.textures.len());
        for texture in &self.textures {
            hash.text(&texture.key);
            hash.text(&texture.source_name);
            hash.u64(texture.source_hash);
            hash.u32(texture.width);
            hash.u32(texture.height);
            hash.bytes(&texture.rgba);
            hash.byte(u8::from(texture.has_alpha));
        }
        hash.usize(self.bindings.len());
        for binding in &self.bindings {
            hash.text(&binding.mesh_key);
            hash.usize(binding.texture_index);
            for value in binding.transform.matrix.to_cols_array() {
                hash.u32(value.to_bits());
            }
        }
        hash.usize(self.issues.len());
        for issue in &self.issues {
            hash.text(&issue.mesh_key);
            hash.text(&issue.locator);
            hash.text(&issue.message);
        }
        hash.0
    }
}

/// Resolves and decodes textures referenced by room floor/ceiling and wall
/// side meshes. Geometry UVs remain in centimetres; each binding carries the
/// exact Java texture-attribute transform separately.
#[must_use]
pub fn project_surface_textures(
    home: &Home,
    graph: &SceneGraph,
    resolver: &impl ModelContentResolver,
    options: &SurfaceTextureOptions,
) -> SceneSurfaceTextures {
    let mut result = SceneSurfaceTextures::default();
    let mut cache = BTreeMap::<String, Result<usize, String>>::new();
    for mesh in graph.geometry.meshes() {
        let Some(texture) = texture_for_mesh(home, mesh) else {
            continue;
        };
        let locator = texture.image.0.as_str();
        if crate::is_quarantined_asset_locator(locator) {
            push_issue(
                &mut result,
                mesh,
                locator,
                "asset remains quarantined until its licence is accepted".to_owned(),
            );
            continue;
        }
        let texture_index = if let Some(cached) = cache.get(locator) {
            cached.clone()
        } else {
            let decoded = resolver
                .resolve_texture(locator)
                .and_then(|bytes| {
                    decode_texture(locator, &bytes, content_hash64(&bytes), &options.decode)
                })
                .map(|texture| {
                    let index = result.textures.len();
                    result.textures.push(texture);
                    index
                });
            cache.insert(locator.to_owned(), decoded.clone());
            decoded
        };
        let texture_index = match texture_index {
            Ok(index) => index,
            Err(message) => {
                push_issue(&mut result, mesh, locator, message);
                continue;
            }
        };
        match texture_transform(home, mesh, texture) {
            Ok(transform) => result.bindings.push(SceneSurfaceTextureBinding {
                mesh_key: mesh.key.clone(),
                texture_index,
                transform,
            }),
            Err(message) => push_issue(&mut result, mesh, locator, message),
        }
    }
    crate::finishes::project(home, resolver, options, &mut result);
    result
}

fn texture_for_mesh<'a>(home: &'a Home, mesh: &SceneMesh) -> Option<&'a HomeTexture> {
    match mesh.part {
        SceneMeshPart::RoomFloor | SceneMeshPart::RoomFloorBorder => {
            find_room(home, &mesh.source_id)?.floor_texture.as_ref()
        }
        SceneMeshPart::RoomCeiling | SceneMeshPart::RoomFloorBottom => {
            find_room(home, &mesh.source_id)?.ceiling_texture.as_ref()
        }
        SceneMeshPart::WallLeftSide => find_wall(home, &mesh.source_id)?.left_side_texture.as_ref(),
        SceneMeshPart::WallRightSide => find_wall(home, &mesh.source_id)?
            .right_side_texture
            .as_ref(),
        SceneMeshPart::WallOpeningReveal => match mesh.material.slot {
            SceneMaterialSlot::WallLeft => {
                find_wall(home, &mesh.source_id)?.left_side_texture.as_ref()
            }
            SceneMaterialSlot::WallRight => find_wall(home, &mesh.source_id)?
                .right_side_texture
                .as_ref(),
            _ => None,
        },
        SceneMeshPart::WallLeftBaseboard => {
            let wall = find_wall(home, &mesh.source_id)?;
            wall.left_side_baseboard.as_ref().and_then(|baseboard| {
                baseboard.texture.as_ref().or_else(|| {
                    (baseboard.color.is_none() && baseboard.texture.is_none())
                        .then_some(wall.left_side_texture.as_ref())
                        .flatten()
                })
            })
        }
        SceneMeshPart::WallRightBaseboard => {
            let wall = find_wall(home, &mesh.source_id)?;
            wall.right_side_baseboard.as_ref().and_then(|baseboard| {
                baseboard.texture.as_ref().or_else(|| {
                    (baseboard.color.is_none() && baseboard.texture.is_none())
                        .then_some(wall.right_side_texture.as_ref())
                        .flatten()
                })
            })
        }
        _ => None,
    }
}

fn texture_transform(
    home: &Home,
    mesh: &SceneMesh,
    texture: &HomeTexture,
) -> Result<SceneTextureTransform, String> {
    if texture.fitting_area
        && matches!(
            mesh.part,
            SceneMeshPart::RoomFloor
                | SceneMeshPart::RoomFloorBottom
                | SceneMeshPart::RoomFloorBorder
                | SceneMeshPart::RoomCeiling
        )
    {
        let room = find_room(home, &mesh.source_id)
            .ok_or_else(|| "room texture owner is absent".to_owned())?;
        let (minimum, maximum) = bounds(room.points.iter().copied())
            .ok_or_else(|| "room fitting area is empty".to_owned())?;
        let size = maximum - minimum;
        if !size.is_finite() || size.x <= 0.0 || size.y <= 0.0 {
            return scaled_transform(texture);
        }
        let floor = matches!(
            mesh.part,
            SceneMeshPart::RoomFloor | SceneMeshPart::RoomFloorBorder
        );
        let translation = Vec2::new(-minimum.x, if floor { minimum.y } else { -minimum.y });
        return Ok(SceneTextureTransform {
            matrix: Mat3::from_scale(size.recip()) * Mat3::from_translation(translation),
        });
    }
    scaled_transform(texture)
}

pub(crate) fn scaled_transform(texture: &HomeTexture) -> Result<SceneTextureTransform, String> {
    let width = if texture.width == -1.0 {
        100.0
    } else {
        texture.width
    };
    let height = if texture.height == -1.0 {
        100.0
    } else {
        texture.height
    };
    if !width.is_finite()
        || !height.is_finite()
        || width <= 0.0
        || height <= 0.0
        || !texture.scale.is_finite()
        || texture.scale <= 0.0
        || !texture.x_offset.is_finite()
        || !texture.y_offset.is_finite()
        || !texture.angle.is_finite()
    {
        return Err("HomeTexture transform contains invalid dimensions or values".into());
    }
    let translation = Vec2::new(
        -texture.x_offset * texture.scale * width,
        -texture.y_offset * texture.scale * height,
    );
    let scale = Vec2::new(
        1.0 / (texture.scale * width),
        1.0 / (texture.scale * height),
    );
    Ok(SceneTextureTransform {
        matrix: Mat3::from_scale(scale)
            * Mat3::from_rotation_z(texture.angle)
            * Mat3::from_translation(translation),
    })
}

pub(crate) fn unscaled_transform(texture: &HomeTexture) -> Result<SceneTextureTransform, String> {
    if !texture.scale.is_finite()
        || texture.scale <= 0.0
        || !texture.x_offset.is_finite()
        || !texture.y_offset.is_finite()
        || !texture.angle.is_finite()
    {
        return Err("HomeTexture transform contains invalid values".into());
    }
    let translation = Vec2::new(
        -texture.x_offset * texture.scale,
        -texture.y_offset * texture.scale,
    );
    Ok(SceneTextureTransform {
        matrix: Mat3::from_scale(Vec2::splat(1.0 / texture.scale))
            * Mat3::from_rotation_z(texture.angle)
            * Mat3::from_translation(translation),
    })
}

fn bounds(points: impl IntoIterator<Item = Vec2>) -> Option<(Vec2, Vec2)> {
    let mut minimum = Vec2::splat(f32::INFINITY);
    let mut maximum = Vec2::splat(f32::NEG_INFINITY);
    let mut any = false;
    for point in points {
        minimum = minimum.min(point);
        maximum = maximum.max(point);
        any = true;
    }
    any.then_some((minimum, maximum))
}

fn find_room<'a>(home: &'a Home, id: &ObjectId) -> Option<&'a sh3d_core::Room> {
    home.rooms.iter().find(|room| room.id == *id)
}

fn find_wall<'a>(home: &'a Home, id: &ObjectId) -> Option<&'a sh3d_core::Wall> {
    home.walls.iter().find(|wall| wall.id == *id)
}

fn push_issue(result: &mut SceneSurfaceTextures, mesh: &SceneMesh, locator: &str, message: String) {
    result.issues.push(SceneSurfaceTextureIssue {
        mesh_key: mesh.key.clone(),
        locator: locator.to_owned(),
        message,
    });
}

struct SurfaceHash(u64);

impl Default for SurfaceHash {
    fn default() -> Self {
        Self(0xcbf2_9ce4_8422_2325)
    }
}

impl SurfaceHash {
    fn bytes(&mut self, bytes: &[u8]) {
        for byte in bytes {
            self.0 ^= u64::from(*byte);
            self.0 = self.0.wrapping_mul(0x0000_0100_0000_01b3);
        }
    }

    fn byte(&mut self, value: u8) {
        self.bytes(&[value]);
    }

    fn u32(&mut self, value: u32) {
        self.bytes(&value.to_le_bytes());
    }

    fn u64(&mut self, value: u64) {
        self.bytes(&value.to_le_bytes());
    }

    fn usize(&mut self, value: usize) {
        self.u64(value as u64);
    }

    fn text(&mut self, value: &str) {
        self.usize(value.len());
        self.bytes(value.as_bytes());
    }
}
