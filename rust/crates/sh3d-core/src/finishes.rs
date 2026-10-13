//! PBR finishes stored as Java-compatible custom properties and HomeTextures.
use crate::{
    ContentProperty, Home, HomeObject, HomePieceOfFurniture, HomeTexture, ObjectId, PropertyValue,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const PREFIX: &str = "com.sweethome3d.rust.finish.v1";
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Surface {
    WallLeft,
    WallRight,
    Floor,
    Ceiling,
    Furniture,
}
impl Surface {
    pub fn key(self) -> &'static str {
        match self {
            Self::WallLeft => "left",
            Self::WallRight => "right",
            Self::Floor => "floor",
            Self::Ceiling => "ceiling",
            Self::Furniture => "furniture",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::WallLeft => "Wall left face",
            Self::WallRight => "Wall right face",
            Self::Floor => "Floor",
            Self::Ceiling => "Ceiling",
            Self::Furniture => "Furniture",
        }
    }
}
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct SurfaceTarget {
    pub id: ObjectId,
    pub surface: Surface,
}

/// Physical, straight tile joints in the Finish's existing texture layout.
/// Dimensions are centimetres; either zero width or zero depth disables geometry.
#[derive(Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TileJoints {
    pub width_cm: f32,
    pub depth_cm: f32,
    /// Chamfer width inside each tile edge, separate from the grout gap.
    pub bevel_cm: f32,
    /// Optional physical slab pitch, independent of the texture's scan size.
    /// The existing texture rotation and physical offset orient this grid.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pitch_cm: Option<[f32; 2]>,
    /// Optional opaque grout on the recessed bottom. Bevels retain the tile finish.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub grout: Option<TileJointGrout>,
}

/// Authored linear reflectance and roughness, independent of the stone maps.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct TileJointGrout {
    pub color_linear: [f32; 3],
    pub roughness: f32,
}

// Keep the exact active-joint identity of projects without a grout override.
impl std::fmt::Debug for TileJoints {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut debug = f.debug_struct("TileJoints");
        debug
            .field("width_cm", &self.width_cm)
            .field("depth_cm", &self.depth_cm)
            .field("bevel_cm", &self.bevel_cm);
        if let Some(pitch) = &self.pitch_cm {
            debug.field("pitch_cm", pitch);
        }
        if let Some(grout) = &self.grout {
            debug.field("grout", grout);
        }
        debug.finish()
    }
}

impl TileJoints {
    #[must_use]
    pub fn enabled(self) -> bool {
        self.width_cm > 0.0 && self.depth_cm > 0.0
    }
}

fn disabled_tile_joints(value: &Option<TileJoints>) -> bool {
    value.is_none_or(|joints| !joints.enabled())
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Finish {
    pub id: String,
    pub name: String,
    pub category: String,
    pub source: String,
    pub source_url: String,
    pub license: String,
    pub dimensions_cm: Option<[f32; 2]>,
    pub size_cm: [f32; 2],
    pub rotation_degrees: f32,
    pub offset_cm: [f32; 2],
    pub tint: [f32; 3],
    pub glossiness: f32,
    pub relief: f32,
    /// Physical coating thickness generated from the height map, in centimetres.
    /// Zero preserves the geometry of projects saved before mesh depth existed.
    pub mesh_depth_cm: f32,
    pub metallic: f32,
    /// All stored normal maps use OpenGL +Y. Renderers adapt at their boundary.
    pub normal_opengl: bool,
    pub quality: String,
    /// Optional physical floor joints. Layout uses size, rotation and offset above.
    #[serde(skip_serializing_if = "disabled_tile_joints")]
    pub tile_joints: Option<TileJoints>,
}

// Surface texture identities historically include this Debug representation.
// Keep the exact pre-joint representation whenever joint geometry is disabled.
impl std::fmt::Debug for Finish {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut debug = f.debug_struct("Finish");
        debug
            .field("id", &self.id)
            .field("name", &self.name)
            .field("category", &self.category)
            .field("source", &self.source)
            .field("source_url", &self.source_url)
            .field("license", &self.license)
            .field("dimensions_cm", &self.dimensions_cm)
            .field("size_cm", &self.size_cm)
            .field("rotation_degrees", &self.rotation_degrees)
            .field("offset_cm", &self.offset_cm)
            .field("tint", &self.tint)
            .field("glossiness", &self.glossiness)
            .field("relief", &self.relief)
            .field("mesh_depth_cm", &self.mesh_depth_cm)
            .field("metallic", &self.metallic)
            .field("normal_opengl", &self.normal_opengl)
            .field("quality", &self.quality);
        if !disabled_tile_joints(&self.tile_joints) {
            debug.field("tile_joints", &self.tile_joints);
        }
        debug.finish()
    }
}
impl Default for Finish {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            category: String::new(),
            source: String::new(),
            source_url: String::new(),
            license: "CC0-1.0".into(),
            dimensions_cm: None,
            size_cm: [100.0; 2],
            rotation_degrees: 0.0,
            offset_cm: [0.0; 2],
            tint: [1.0; 3],
            glossiness: 0.5,
            relief: 1.0,
            mesh_depth_cm: 0.0,
            metallic: 0.0,
            normal_opengl: true,
            quality: "1k".into(),
            tile_joints: None,
        }
    }
}
impl Finish {
    pub fn validate(&self) -> Result<(), String> {
        if self
            .size_cm
            .iter()
            .any(|v| !v.is_finite() || *v < 0.1 || *v > 100000.0)
            || !self.rotation_degrees.is_finite()
            || self.offset_cm.iter().any(|v| !v.is_finite())
            || self
                .tint
                .iter()
                .any(|v| !v.is_finite() || !(0.0..=1.0).contains(v))
            || !self.glossiness.is_finite()
            || !(0.0..=1.0).contains(&self.glossiness)
            || !self.relief.is_finite()
            || !(0.0..=3.0).contains(&self.relief)
            || !self.mesh_depth_cm.is_finite()
            || !(0.0..=10.0).contains(&self.mesh_depth_cm)
            || !self.metallic.is_finite()
            || !(0.0..=1.0).contains(&self.metallic)
        {
            return Err("Invalid material dimensions or adjustments".into());
        }
        if let Some(joints) = self.tile_joints {
            if [joints.width_cm, joints.depth_cm, joints.bevel_cm]
                .iter()
                .any(|v| !v.is_finite() || *v < 0.0 || *v > 10.0)
            {
                return Err("Invalid tile joint dimensions".into());
            }
            if joints.pitch_cm.is_some_and(|pitch| {
                pitch.iter().any(|v| !v.is_finite() || *v < 0.1 || *v > 100000.0)
            }) {
                return Err("Invalid tile slab pitch".into());
            }
            if joints.grout.is_some_and(|grout| {
                grout
                    .color_linear
                    .iter()
                    .any(|v| !v.is_finite() || !(0.0..=1.0).contains(v))
                    || !grout.roughness.is_finite()
                    || !(0.0..=1.0).contains(&grout.roughness)
            }) {
                return Err("Invalid tile grout reflectance or roughness".into());
            }
            if joints.enabled()
                && (joints.width_cm + 2.0 * joints.bevel_cm >= {
                    let pitch = joints.pitch_cm.unwrap_or(self.size_cm);
                    pitch[0].min(pitch[1])
                }
                    || self.mesh_depth_cm > 0.0)
            {
                return Err("Tile joints need a remaining tile face and cannot combine with a height-map coating".into());
            }
        }
        Ok(())
    }
    pub fn texture(&self, image: ContentProperty) -> HomeTexture {
        HomeTexture {
            catalog_id: Some(self.id.clone()),
            name: self.name.clone(),
            creator: Some(self.source.clone()),
            image,
            width: self.size_cm[0],
            height: self.size_cm[1],
            x_offset: self.offset_cm[0] / self.size_cm[0],
            y_offset: self.offset_cm[1] / self.size_cm[1],
            angle: self.rotation_degrees.to_radians(),
            scale: 1.0,
            fitting_area: false,
            left_to_right_oriented: true,
        }
    }
}
pub type FinishMaps = BTreeMap<String, ContentProperty>;
pub const MAPS: &[&str] = &["base", "normal", "roughness", "metallic", "ao", "height"];
pub fn read(object: &impl HomeObject, surface: Surface) -> Option<(Finish, FinishMaps)> {
    let key = format!("{PREFIX}.{}", surface.key());
    let finish = serde_json::from_str::<Finish>(object.string_property(&key)?).ok()?;
    finish.validate().ok()?;
    let maps = MAPS
        .iter()
        .filter_map(|map| {
            object
                .content_property(&format!("{key}.{map}"))
                .map(|value| (map.to_string(), value.clone()))
        })
        .collect();
    Some((finish, maps))
}
pub fn write(object: &mut impl HomeObject, surface: Surface, finish: &Finish, maps: &FinishMaps) {
    let key = format!("{PREFIX}.{}", surface.key());
    object.set_custom_property(
        &key,
        Some(PropertyValue::String(
            serde_json::to_string(finish).expect("validated finish"),
        )),
    );
    for map in MAPS {
        object.set_custom_property(
            format!("{key}.{map}"),
            maps.get(*map).cloned().map(PropertyValue::Content),
        );
    }
}
/// Removes a stored finish so a plain color or texture paint no longer renders
/// with stale PBR maps. A no-op when the surface carries no finish.
pub fn clear(object: &mut impl HomeObject, surface: Surface) {
    let key = format!("{PREFIX}.{}", surface.key());
    if object.string_property(&key).is_none()
        && MAPS
            .iter()
            .all(|map| object.content_property(&format!("{key}.{map}")).is_none())
    {
        return;
    }
    object.set_custom_property(&key, None);
    for map in MAPS {
        object.set_custom_property(format!("{key}.{map}"), None);
    }
}
pub fn furniture_mut<'a>(
    pieces: &'a mut [HomePieceOfFurniture],
    id: &ObjectId,
) -> Option<&'a mut HomePieceOfFurniture> {
    for piece in pieces {
        if &piece.id == id {
            return Some(piece);
        }
        if let Some(found) = furniture_mut(&mut piece.children, id) {
            return Some(found);
        }
    }
    None
}
pub fn apply(
    home: &mut Home,
    targets: &[SurfaceTarget],
    finish: &Finish,
    maps: &FinishMaps,
) -> Result<(), String> {
    finish.validate()?;
    let base = maps.get("base").ok_or("Material needs a base color map")?;
    // Validate every target before mutating so multi-surface changes are atomic.
    let available = targets_for_home(home, false);
    if targets.iter().any(|t| !available.contains(t)) {
        return Err("Selected surface no longer exists".into());
    }
    for t in targets {
        let texture = Some(finish.texture(base.clone()));
        match t.surface {
            Surface::WallLeft | Surface::WallRight => {
                let w = home.walls.iter_mut().find(|w| w.id == t.id).unwrap();
                write(w, t.surface, finish, maps);
                if t.surface == Surface::WallLeft {
                    w.left_side_texture = texture;
                    w.left_side_color = None;
                    w.left_side_shininess = finish.glossiness;
                } else {
                    w.right_side_texture = texture;
                    w.right_side_color = None;
                    w.right_side_shininess = finish.glossiness;
                }
            }
            Surface::Floor | Surface::Ceiling => {
                let r = home.rooms.iter_mut().find(|r| r.id == t.id).unwrap();
                write(r, t.surface, finish, maps);
                if t.surface == Surface::Floor {
                    r.floor_texture = texture;
                    r.floor_color = None;
                    r.floor_shininess = finish.glossiness;
                } else {
                    r.ceiling_texture = texture;
                    r.ceiling_color = None;
                    r.ceiling_shininess = finish.glossiness;
                }
            }
            Surface::Furniture => {
                let p = furniture_mut(&mut home.furniture, &t.id).unwrap();
                write(p, t.surface, finish, maps);
                p.texture = texture;
                p.color = None;
                p.shininess = Some(finish.glossiness);
                p.materials.clear();
            }
        }
    }
    Ok(())
}
pub fn targets_for_home(home: &Home, selected_only: bool) -> Vec<SurfaceTarget> {
    let mut targets = Vec::new();
    let selected = |id: &ObjectId| !selected_only || home.selected_ids.contains(id);
    for w in &home.walls {
        if selected(&w.id) {
            for surface in [Surface::WallLeft, Surface::WallRight] {
                targets.push(SurfaceTarget {
                    id: w.id.clone(),
                    surface,
                });
            }
        }
    }
    for r in &home.rooms {
        if selected(&r.id) {
            for surface in [Surface::Floor, Surface::Ceiling] {
                targets.push(SurfaceTarget {
                    id: r.id.clone(),
                    surface,
                });
            }
        }
    }
    fn pieces(
        home: &Home,
        items: &[HomePieceOfFurniture],
        selected_only: bool,
        parent_selected: bool,
        out: &mut Vec<SurfaceTarget>,
    ) {
        for p in items {
            let chosen = parent_selected || !selected_only || home.selected_ids.contains(&p.id);
            if p.children.is_empty() {
                if chosen {
                    out.push(SurfaceTarget {
                        id: p.id.clone(),
                        surface: Surface::Furniture,
                    });
                }
            } else {
                pieces(home, &p.children, selected_only, chosen, out);
            }
        }
    }
    pieces(home, &home.furniture, selected_only, false, &mut targets);
    targets
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn older_finish_metadata_keeps_original_geometry() {
        let finish: Finish = serde_json::from_str(r#"{"id":"brick","relief":2.0}"#).unwrap();
        assert_eq!(finish.mesh_depth_cm, 0.0);
        assert_eq!(finish.relief, 2.0);
        finish.validate().unwrap();
    }

    #[test]
    fn physical_depth_is_persistent_and_bounded() {
        let mut finish = Finish {
            mesh_depth_cm: 1.5,
            ..Default::default()
        };
        let saved = serde_json::to_string(&finish).unwrap();
        assert_eq!(serde_json::from_str::<Finish>(&saved).unwrap(), finish);
        for invalid in [-1.0, 10.01, f32::NAN, f32::INFINITY] {
            finish.mesh_depth_cm = invalid;
            assert!(finish.validate().is_err());
        }
    }

    #[test]
    fn tile_joint_metadata_roundtrips_without_changing_the_texture_layout() {
        let finish: Finish = serde_json::from_str(
            r#"{"size_cm":[100,200],"offset_cm":[30,-70],"tile_joints":{"width_cm":0.25,"depth_cm":0.02,"bevel_cm":0.05}}"#,
        ).unwrap();
        finish.validate().unwrap();
        let saved = serde_json::to_value(&finish).unwrap();
        assert_eq!(saved["tile_joints"]["width_cm"], 0.25);
        assert!(saved["tile_joints"].get("grout").is_none());
        assert!(saved["tile_joints"].get("pitch_cm").is_none());
        assert_eq!(
            format!("{:?}", finish.tile_joints.unwrap()),
            "TileJoints { width_cm: 0.25, depth_cm: 0.02, bevel_cm: 0.05 }"
        );
        assert!((saved["tile_joints"]["depth_cm"].as_f64().unwrap() - 0.02).abs() < 1e-8);
        let texture = finish.texture(ContentProperty("tile.png".into()));
        assert_eq!([texture.width, texture.height], [100., 200.]);
        assert_eq!([texture.x_offset, texture.y_offset], [0.3, -0.35]);
        assert_eq!(serde_json::from_value::<Finish>(saved).unwrap(), finish);
    }

    #[test]
    fn slab_pitch_is_independent_bounded_and_does_not_change_scan_dimensions() {
        let mut finish: Finish = serde_json::from_str(
            r#"{"size_cm":[250,250],"offset_cm":[30,-70],"tile_joints":{"width_cm":3.5,"depth_cm":0.5,"bevel_cm":0.15,"pitch_cm":[105.5,200]}}"#,
        ).unwrap();
        finish.validate().unwrap();
        assert_eq!(finish.tile_joints.unwrap().pitch_cm, Some([105.5, 200.]));
        let saved = serde_json::to_string(&finish).unwrap();
        assert_eq!(serde_json::from_str::<Finish>(&saved).unwrap(), finish);
        let texture = finish.texture(ContentProperty("raw-concrete.png".into()));
        assert_eq!([texture.width, texture.height], [250., 250.]);
        assert_eq!([texture.x_offset, texture.y_offset], [0.12, -0.28]);
        for invalid in [-1., 0., 0.09, 100001., f32::NAN, f32::INFINITY] {
            for axis in 0..2 {
                let mut changed = finish.clone();
                changed.tile_joints.as_mut().unwrap().pitch_cm.as_mut().unwrap()[axis] = invalid;
                assert!(changed.validate().is_err());
            }
        }
        finish.tile_joints.as_mut().unwrap().pitch_cm = Some([3.8, 200.]);
        assert!(finish.validate().is_err(), "a slab face must remain beyond its gap and bevel");
    }

    #[test]
    fn grout_material_is_optional_linear_persistent_and_bounded() {
        let mut finish: Finish = serde_json::from_str(
            r#"{"tile_joints":{"width_cm":0.25,"depth_cm":0.02,"bevel_cm":0.05,"grout":{"color_linear":[0.25,0.23,0.2],"roughness":0.65}}}"#
        ).unwrap();
        finish.validate().unwrap();
        assert_eq!(
            serde_json::from_str::<Finish>(&serde_json::to_string(&finish).unwrap()).unwrap(),
            finish
        );
        for bad in [-0.01, 1.01, f32::NAN, f32::INFINITY] {
            for field in 0..4 {
                let mut changed = finish.clone();
                let grout = changed
                    .tile_joints
                    .as_mut()
                    .unwrap()
                    .grout
                    .as_mut()
                    .unwrap();
                if field < 3 {
                    grout.color_linear[field] = bad;
                } else {
                    grout.roughness = bad;
                }
                assert!(changed.validate().is_err());
            }
        }
        finish.tile_joints.as_mut().unwrap().width_cm = 0.0;
        assert_eq!(format!("{finish:?}"), format!("{:?}", Finish::default()));
        assert!(
            serde_json::to_value(&finish)
                .unwrap()
                .get("tile_joints")
                .is_none()
        );
    }

    #[test]
    fn tile_joint_metadata_rejects_negative_or_overlapping_profiles() {
        for value in [
            r#"{"tile_joints":{"width_cm":-0.25,"depth_cm":0.02,"bevel_cm":0.05}}"#,
            r#"{"tile_joints":{"width_cm":0.25,"depth_cm":-0.02,"bevel_cm":0.05}}"#,
            r#"{"size_cm":[1,1],"tile_joints":{"width_cm":0.8,"depth_cm":0.02,"bevel_cm":0.2}}"#,
            r#"{"mesh_depth_cm":1,"tile_joints":{"width_cm":0.25,"depth_cm":0.02,"bevel_cm":0.05}}"#,
        ] {
            let finish: Finish = serde_json::from_str(value).unwrap();
            assert!(finish.validate().is_err(), "{value}");
        }
        for value in [f32::NAN, f32::INFINITY, -1.0, 10.01] {
            for field in 0..3 {
                let mut joints = TileJoints {
                    pitch_cm: None,
                    width_cm: 0.25,
                    depth_cm: 0.02,
                    bevel_cm: 0.05,
                    grout: None,
                };
                match field {
                    0 => joints.width_cm = value,
                    1 => joints.depth_cm = value,
                    _ => joints.bevel_cm = value,
                }
                assert!(
                    Finish {
                        tile_joints: Some(joints),
                        ..Default::default()
                    }
                    .validate()
                    .is_err()
                );
            }
        }
    }

    #[test]
    fn default_finish_keeps_the_legacy_debug_and_json_identity() {
        let finish = Finish::default();
        assert_eq!(
            format!("{finish:?}"),
            concat!(
                "Finish { id: \"\", name: \"\", category: \"\", source: \"\", source_url: \"\", ",
                "license: \"CC0-1.0\", dimensions_cm: None, size_cm: [100.0, 100.0], ",
                "rotation_degrees: 0.0, offset_cm: [0.0, 0.0], tint: [1.0, 1.0, 1.0], ",
                "glossiness: 0.5, relief: 1.0, mesh_depth_cm: 0.0, metallic: 0.0, ",
                "normal_opengl: true, quality: \"1k\" }"
            )
        );
        assert!(
            serde_json::to_value(&finish)
                .unwrap()
                .get("tile_joints")
                .is_none()
        );
        let disabled: Finish = serde_json::from_str(
            r#"{"tile_joints":{"width_cm":0,"depth_cm":0.02,"bevel_cm":0.05}}"#,
        )
        .unwrap();
        assert_eq!(format!("{disabled:?}"), format!("{finish:?}"));
        assert_eq!(
            serde_json::to_value(disabled).unwrap(),
            serde_json::to_value(finish).unwrap()
        );
    }
}
