//! Deterministic, renderer-neutral projection of a Sweet Home 3D model into a
//! typed 3D scene graph.
//!
//! Coordinates follow Java 3D: X is plan X, Y is elevation, and Z is plan Y.
//! The in-scope object order mirrors `HomeComponent3D.createHomeTree`: rooms,
//! walls, recursively expanded furniture, then the scene lights created by
//! `HomeComponent3D.createLights`.
//!
//! Room and wall geometry follows the deterministic polygon construction used
//! by `Room3D` and `Wall3D`. OBJ furniture loading and normalization is exposed
//! through [`project_furniture_models`]. Point-light influence bounds and room
//! overlap/staircase booleans are retained in renderer-neutral form; exact
//! ground excavation and curved-wall opening cuts remain backend milestones.

mod authored_surroundings;
mod environment3d;
mod surroundings;
mod terrain3d;
mod terrain_placement;
pub use surroundings::{fit_surroundings_around_home, project_surroundings, surroundings_textures};
mod deformation;
mod furniture_model;
pub use deformation::{ModelJointHierarchy, model_joint_chain, model_joint_transform};
mod finishes;
mod furniture_state;
mod mesh;
mod surface_texture;
pub use finishes::SceneFinishBinding;
mod texture;

pub use sh3d_core::{ASSET_LICENCE_PLACEHOLDER_PREFIX, is_quarantined_asset_locator};
pub use sh3d_import::{OpticalSurface, OpticalSurfaceMode};

pub use environment3d::{
    ENVIRONMENT_3D_COMPATIBILITY_GAPS, Environment3dOptions, SceneEnvironment3d,
    SceneEnvironmentIssue, SceneEnvironmentMaterial, SceneEnvironmentMesh,
    SceneEnvironmentMeshKind, SceneEnvironmentVertex, project_environment_3d,
};
pub use furniture_model::{
    FURNITURE_MODEL_COMPATIBILITY_GAPS, FurnitureModelOptions, ModelContentResolver, ModelCullFace,
    ModelPrimitive, ResolvedModelContent, SceneFurnitureModelInstance, SceneFurnitureModels,
    SceneModelAsset, SceneModelBounds, SceneModelIssue, SceneModelIssueKind, SceneModelMaterial,
    SceneModelMaterialOverride, SceneModelMeshPart, SceneModelTextureMapping, SceneModelVertex,
    Sh3dArchiveModelResolver, project_furniture_models, project_furniture_models_reusing,
};
pub use furniture_state::{
    FurnitureGroupState, FurnitureInteractionState, FurnitureObjectState, FurnitureSceneState,
};

pub use mesh::{
    SceneGeometry, SceneLevelGeometry, SceneMaterial, SceneMaterialSlot, SceneMesh, SceneMeshPart,
    SceneVertex, SceneWallOpening, project_model_opening_meshes,
};
pub use surface_texture::{
    SURFACE_TEXTURE_COMPATIBILITY_GAPS, SceneSurfaceTextureBinding, SceneSurfaceTextureIssue,
    SceneSurfaceTextures, SceneTextureTransform, SurfaceTextureOptions, project_surface_textures,
};
pub use texture::{SceneModelTexture, SceneTextureIssue, TextureDecodeOptions};

use glam::{Mat4, Vec2, Vec3};
use sh3d_core::{
    Camera, CameraKind, CameraLens, DrawingMode, FurnitureKind, Home, HomePieceOfFurniture, Level,
    LightData, ObjectId, Room, Wall,
};

const DEFAULT_FIELD_OF_VIEW_RADIANS: f32 = std::f32::consts::PI * 63.0 / 180.0;
const LEVEL_ELEVATION_SHIFT_CM: f32 = 0.1;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SceneTransform {
    pub translation_cm: Vec3,
    /// Rotation about Java 3D's vertical Y axis.
    pub yaw_y_radians: f32,
    /// Rotation about X, applied after scale and before roll.
    pub pitch_x_radians: f32,
    /// Rotation about Z, applied after pitch and before yaw.
    pub roll_z_radians: f32,
    pub scale: Vec3,
}

impl SceneTransform {
    pub const IDENTITY: Self = Self {
        translation_cm: Vec3::ZERO,
        yaw_y_radians: 0.0,
        pitch_x_radians: 0.0,
        roll_z_radians: 0.0,
        scale: Vec3::ONE,
    };

    /// `T * Ry(yaw) * Rz(roll) * Rx(pitch) * S`, matching the furniture
    /// placement order in Java `ModelManager`.
    pub fn matrix(self) -> Mat4 {
        Mat4::from_translation(self.translation_cm)
            * Mat4::from_rotation_y(self.yaw_y_radians)
            * Mat4::from_rotation_z(self.roll_z_radians)
            * Mat4::from_rotation_x(self.pitch_x_radians)
            * Mat4::from_scale(self.scale)
    }
}

impl Default for SceneTransform {
    fn default() -> Self {
        Self::IDENTITY
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SceneVisibility {
    pub object_visible: bool,
    pub ancestors_visible: bool,
    pub level_visible: bool,
    pub level_viewable: bool,
    pub effective: bool,
}

impl SceneVisibility {
    fn new(
        object_visible: bool,
        ancestors_visible: bool,
        level_visible: bool,
        level_viewable: bool,
    ) -> Self {
        Self {
            object_visible,
            ancestors_visible,
            level_visible,
            level_viewable,
            effective: object_visible && ancestors_visible && level_visible && level_viewable,
        }
    }

    fn always() -> Self {
        Self::new(true, true, true, true)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct SceneNode {
    /// Stable semantic key; it never depends on an allocation address.
    pub key: String,
    pub source_id: Option<ObjectId>,
    pub transform: SceneTransform,
    pub visibility: SceneVisibility,
    pub kind: SceneNodeKind,
    pub children: Vec<SceneNode>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum SceneNodeKind {
    Root,
    Level(SceneLevel),
    Wall(SceneWall),
    Room(SceneRoom),
    Furniture(SceneFurniture),
    FurnitureGroup(SceneFurnitureGroup),
    Light(SceneLight),
    Label(sh3d_core::Label),
}

#[derive(Debug, Clone, PartialEq)]
pub struct SceneLevel {
    pub name: String,
    pub elevation_cm: f32,
    pub floor_thickness_cm: f32,
    pub height_cm: f32,
    pub elevation_index: i32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SceneWall {
    pub level_id: Option<ObjectId>,
    pub start_cm: Vec2,
    pub end_cm: Vec2,
    pub thickness_cm: f32,
    /// Local heights measured from the node's translated wall bottom.
    pub height_at_start_cm: f32,
    pub height_at_end_cm: f32,
    pub arc_extent_radians: Option<f32>,
    pub wall_at_start_id: Option<ObjectId>,
    pub wall_at_end_id: Option<ObjectId>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SceneRoom {
    pub level_id: Option<ObjectId>,
    pub points_cm: Vec<Vec2>,
    pub floor_visible: bool,
    pub ceiling_visible: bool,
    /// Floor underside relative to the room elevation.
    pub floor_bottom_cm: f32,
    /// Nominal ceiling elevation relative to the room elevation.
    pub ceiling_height_cm: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum SceneFurnitureClass {
    Piece,
    DoorOrWindow,
    Light,
    ShelfUnit,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SceneFurniture {
    pub level_id: Option<ObjectId>,
    pub name: String,
    pub class: SceneFurnitureClass,
    /// Width, height, depth in Java 3D axis order.
    pub size_cm: Vec3,
    /// Width, height, depth of the rotated plan bounds in Java 3D axis order.
    pub size_in_plan_cm: Vec3,
    pub model_locator: Option<String>,
    pub model_rotation: [f32; 9],
    pub model_mirrored: bool,
    pub model_flags: Option<i32>,
    pub back_face_shown: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SceneFurnitureGroup {
    pub level_id: Option<ObjectId>,
    pub name: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum SceneLightKind {
    Directional,
    Ambient,
    Point,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SceneLight {
    pub kind: SceneLightKind,
    pub owner_id: Option<ObjectId>,
    /// Java supplies RGB components directly to `Color3f`.
    pub color_rgb: Vec3,
    pub direction: Option<Vec3>,
    pub attenuation: Option<Vec3>,
    pub diameter_cm: Option<f32>,
    pub influencing_scope: SceneLightScope,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SceneLightScope {
    Sphere {
        center_world_cm: Vec3,
        radius_cm: f32,
    },
    Box {
        minimum_world_cm: Vec3,
        maximum_world_cm: Vec3,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum SceneCameraKind {
    Top,
    Observer,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum SceneCameraLens {
    Pinhole,
    Normal,
    Fisheye,
    Spherical,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SceneCamera {
    pub id: ObjectId,
    pub kind: SceneCameraKind,
    pub transform: SceneTransform,
    pub field_of_view_radians: f32,
    /// Off-center perspective in clip units, with the same sign as Unreal.
    pub projection_offset: [f32; 2],
    pub lens: SceneCameraLens,
    pub fixed_size: bool,
    pub time_epoch_millis: i64,
}

impl SceneCamera {
    #[must_use]
    pub fn from_home(home: &Home) -> Self {
        project_camera(active_camera(home))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum SceneDrawingMode {
    Fill,
    Outline,
    FillAndOutline,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SceneEnvironment {
    pub realistic_sky: Option<sh3d_core::sky::SkySimulation>,
    pub surroundings_preset: String,
    /// Explicit shipped-resource placements in Home X/Y/elevation centimetres.
    pub surroundings_vegetation_instances: Vec<sh3d_core::SurroundingsVegetationInstance>,
    pub site_boundary: Option<[f32; 5]>,
    pub terrain_hash: Option<u64>,
    pub terrain_hide_surroundings: bool,
    pub ground_color: u32,
    pub ground_texture_locator: Option<String>,
    pub background_image_visible_on_ground_3d: bool,
    pub sky_color: u32,
    pub sky_texture_locator: Option<String>,
    pub light_color: u32,
    pub ceiling_light_color: u32,
    pub walls_alpha: f32,
    pub drawing_mode: SceneDrawingMode,
    pub subpart_size_under_light_cm: f32,
    pub all_levels_visible: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SceneGraph {
    /// Level metadata is retained separately because Java 3D places home
    /// objects directly below the home root rather than below level groups.
    pub levels: Vec<SceneNode>,
    pub root: SceneNode,
    /// Renderer-neutral, global Java-coordinate meshes grouped by level.
    pub geometry: SceneGeometry,
    pub camera: SceneCamera,
    pub environment: SceneEnvironment,
}

impl SceneGraph {
    /// Furniture State Updates retain architecture meshes and their openings.
    /// Callers must use `from_home` when walls, openings, levels or the site change.
    pub fn with_furniture_state(&self, home: &Home) -> Self {
        let mut graph = self.clone();
        let off_site = home.off_site_ids();
        graph.root.children.retain(|node| {
            !matches!(
                node.kind,
                SceneNodeKind::Furniture(_) | SceneNodeKind::FurnitureGroup(_)
            )
        });
        graph.root.children.extend(
            home.furniture
                .iter()
                .filter(|piece| !off_site.contains(&piece.id))
                .map(|piece| project_furniture(home, piece, true)),
        );
        graph.root.children.extend(
            authored_surroundings::pieces(home)
                .unwrap_or_default()
                .iter()
                .map(|piece| project_furniture(home, piece, true)),
        );
        graph
    }

    pub fn from_home(home: &Home) -> Self {
        let off_site = home.off_site_ids();
        let levels = home.levels.iter().map(project_level).collect();
        let environment = project_environment(home);
        let mut children =
            Vec::with_capacity(home.rooms.len() + home.walls.len() + home.furniture.len() + 5);

        // In-scope order from HomeComponent3D.createHomeTree.
        children.extend(
            home.rooms
                .iter()
                .filter(|room| !off_site.contains(&room.id))
                .map(|room| project_room(home, room)),
        );
        children.extend(
            home.walls
                .iter()
                .filter(|wall| !off_site.contains(&wall.id))
                .map(|wall| project_wall(home, wall)),
        );
        children.extend(
            home.furniture
                .iter()
                .filter(|piece| !off_site.contains(&piece.id))
                .map(|piece| project_furniture(home, piece, true)),
        );
        children.extend(
            authored_surroundings::pieces(home)
                .unwrap_or_default()
                .iter()
                .map(|piece| project_furniture(home, piece, true)),
        );
        children.extend(project_default_lights(home));
        children.extend(
            home.labels
                .iter()
                .filter(|label| !off_site.contains(&label.id))
                .map(|label| {
                    let elevation = resolve_level(home, label.level_id.as_ref())
                        .map_or(0.0, |level| level.elevation);
                    SceneNode {
                        key: format!("label:{}", label.id),
                        source_id: Some(label.id.clone()),
                        transform: SceneTransform {
                            translation_cm: Vec3::new(
                                label.x,
                                elevation
                                    + label.elevation
                                    + if label.pitch == Some(0.0) && label.elevation < 0.1 {
                                        0.1
                                    } else {
                                        0.0
                                    },
                                label.y,
                            ),
                            yaw_y_radians: -label.angle,
                            pitch_x_radians: label.pitch.unwrap_or(0.0),
                            ..SceneTransform::IDENTITY
                        },
                        visibility: visibility_at_level(
                            home,
                            label.level_id.as_ref(),
                            label.pitch.is_some() && label.style.is_some(),
                            true,
                        ),
                        kind: SceneNodeKind::Label(label.clone()),
                        children: Vec::new(),
                    }
                }),
        );

        Self {
            levels,
            root: SceneNode {
                key: "home-root".to_owned(),
                source_id: None,
                transform: SceneTransform::IDENTITY,
                visibility: SceneVisibility::always(),
                kind: SceneNodeKind::Root,
                children,
            },
            geometry: SceneGeometry::from_home(home),
            camera: SceneCamera::from_home(home),
            environment,
        }
    }

    /// Levels followed by a depth-first walk of the home root.
    pub fn nodes_depth_first(&self) -> Vec<&SceneNode> {
        let mut nodes = Vec::new();
        nodes.extend(self.levels.iter());
        collect_nodes(&self.root, &mut nodes);
        nodes
    }

    pub fn node_by_key(&self, key: &str) -> Option<&SceneNode> {
        self.nodes_depth_first()
            .into_iter()
            .find(|node| node.key == key)
    }

    pub fn canonical_bytes(&self) -> Vec<u8> {
        let mut writer = CanonicalWriter::default();
        writer.bytes.extend_from_slice(b"SH3D-SCENE\0\x03");
        writer.u32(self.levels.len() as u32);
        for level in &self.levels {
            writer.node(level);
        }
        writer.node(&self.root);
        writer.geometry(&self.geometry);
        writer.camera(&self.camera);
        writer.environment(&self.environment);
        writer.bytes
    }

    /// Stable FNV-1a semantic hash, suitable for cache keys and golden tests.
    pub fn semantic_hash64(&self) -> u64 {
        crate::texture::content_hash64(&self.canonical_bytes())
    }
}

fn collect_nodes<'a>(node: &'a SceneNode, output: &mut Vec<&'a SceneNode>) {
    output.push(node);
    for child in &node.children {
        collect_nodes(child, output);
    }
}

fn active_camera(home: &Home) -> &Camera {
    match home.active_camera {
        CameraKind::Top => &home.top_camera,
        CameraKind::Observer => &home.observer_camera,
    }
}

fn project_camera(camera: &Camera) -> SceneCamera {
    SceneCamera {
        id: camera.id.clone(),
        kind: match camera.kind {
            CameraKind::Top => SceneCameraKind::Top,
            CameraKind::Observer => SceneCameraKind::Observer,
        },
        transform: SceneTransform {
            translation_cm: Vec3::new(camera.x, camera.z, camera.y),
            yaw_y_radians: -camera.yaw + std::f32::consts::PI,
            pitch_x_radians: -camera.pitch,
            roll_z_radians: 0.0,
            scale: Vec3::ONE,
        },
        field_of_view_radians: if camera.field_of_view == 0.0 {
            DEFAULT_FIELD_OF_VIEW_RADIANS
        } else {
            camera.field_of_view
        },
        lens: match camera.lens {
            CameraLens::Pinhole => SceneCameraLens::Pinhole,
            CameraLens::Normal => SceneCameraLens::Normal,
            CameraLens::Fisheye => SceneCameraLens::Fisheye,
            CameraLens::Spherical => SceneCameraLens::Spherical,
        },
        fixed_size: camera.fixed_size,
        projection_offset: camera.projection_offset(),
        time_epoch_millis: camera.time,
    }
}

fn project_environment(home: &Home) -> SceneEnvironment {
    let environment = &home.environment;
    let terrain_state = presented_terrain_state(home);
    SceneEnvironment {
        realistic_sky: sh3d_core::sky::SkySimulation::from_home(home),
        surroundings_preset: environment.surroundings_preset().to_owned(),
        // Invalid metadata is diagnosed by project_environment_3d; no invalid
        // transform enters any renderer through the graph projection.
        surroundings_vegetation_instances: environment
            .surroundings_vegetation_instances()
            .unwrap_or_default(),
        site_boundary: home
            .site
            .as_ref()
            .map(|s| [s.x, s.y, s.width, s.depth, s.angle]),
        terrain_hash: terrain_state.map(|state| state.0),
        terrain_hide_surroundings: terrain_state.is_some_and(|state| state.1),
        ground_color: environment.ground_color,
        ground_texture_locator: environment
            .ground_texture
            .as_ref()
            .map(|texture| texture.image.0.clone()),
        background_image_visible_on_ground_3d: environment.background_image_visible_on_ground_3d,
        sky_color: environment.sky_color,
        sky_texture_locator: environment
            .sky_texture
            .as_ref()
            .map(|texture| texture.image.0.clone()),
        light_color: environment.light_color,
        ceiling_light_color: environment.ceiling_light_color,
        walls_alpha: environment.walls_alpha,
        drawing_mode: match environment.drawing_mode {
            DrawingMode::Fill => SceneDrawingMode::Fill,
            DrawingMode::Outline => SceneDrawingMode::Outline,
            DrawingMode::FillAndOutline => SceneDrawingMode::FillAndOutline,
        },
        subpart_size_under_light_cm: environment.subpart_size_under_light,
        all_levels_visible: environment.all_levels_visible,
    }
}

/// Stable identity of the terrain that currently participates in 3D output.
pub fn presented_terrain_hash(home: &Home) -> Option<u64> {
    presented_terrain_state(home).map(|state| state.0)
}

fn presented_terrain_state(home: &Home) -> Option<(u64, bool)> {
    let terrain = home.presented_terrain()?;
    let resolution = crate::terrain3d::resolve_terrain_surface(terrain);
    let source_hash = resolution.current.source_hash;
    let selected = resolution.selected?;
    let mut writer = CanonicalWriter::default();
    writer.string("SH3D-TERRAIN-3D-v1");
    writer.u64(source_hash);
    writer.bool(terrain.display.visible_3d);
    writer.bool(terrain.display.smooth_shading);
    writer.u8(match terrain.display.active_target {
        sh3d_core::terrain::TerrainTarget::Existing => 0,
        sh3d_core::terrain::TerrainTarget::Proposed => 1,
    });
    writer.bool(terrain.display.hide_surroundings);
    writer.bool(terrain.display.edge_skirt);
    writer.optional_f64(terrain.display.skirt_base_cm);
    writer.bool(terrain.display.show_foundations);
    writer.u8(selected.state as u8);
    Some((
        crate::texture::content_hash64(&writer.bytes),
        terrain.display.hide_surroundings,
    ))
}

fn project_level(level: &Level) -> SceneNode {
    SceneNode {
        key: format!("level:{}", level.id),
        source_id: Some(level.id.clone()),
        transform: SceneTransform {
            translation_cm: Vec3::new(0.0, level.elevation, 0.0),
            ..SceneTransform::IDENTITY
        },
        visibility: SceneVisibility::new(true, true, level.visible, level.viewable),
        kind: SceneNodeKind::Level(SceneLevel {
            name: level.name.clone(),
            elevation_cm: level.elevation,
            floor_thickness_cm: level.floor_thickness,
            height_cm: level.height,
            elevation_index: level.elevation_index,
        }),
        children: Vec::new(),
    }
}

fn project_room(home: &Home, room: &Room) -> SceneNode {
    let level = resolve_level(home, room.level_id.as_ref());
    let elevation = level.map_or(0.0, |level| level.elevation);
    SceneNode {
        key: format!("room:{}", room.id),
        source_id: Some(room.id.clone()),
        transform: SceneTransform {
            translation_cm: Vec3::new(0.0, elevation, 0.0),
            ..SceneTransform::IDENTITY
        },
        visibility: visibility_at_level(home, room.level_id.as_ref(), true, true),
        kind: SceneNodeKind::Room(SceneRoom {
            level_id: room.level_id.clone(),
            points_cm: room.points.clone(),
            floor_visible: room.floor_visible,
            ceiling_visible: room.ceiling_visible,
            floor_bottom_cm: level.map_or(0.0, |level| -level.floor_thickness),
            ceiling_height_cm: room
                .ceiling_height_override_cm()
                .unwrap_or_else(|| level.map_or(home.wall_height, |level| level.height)),
        }),
        children: Vec::new(),
    }
}

fn project_wall(home: &Home, wall: &Wall) -> SceneNode {
    let (bottom, top_start, top_end) = wall_elevations(home, wall);
    SceneNode {
        key: format!("wall:{}", wall.id),
        source_id: Some(wall.id.clone()),
        transform: SceneTransform {
            translation_cm: Vec3::new(0.0, bottom, 0.0),
            ..SceneTransform::IDENTITY
        },
        visibility: visibility_at_level(home, wall.level_id.as_ref(), true, true),
        kind: SceneNodeKind::Wall(SceneWall {
            level_id: wall.level_id.clone(),
            start_cm: Vec2::new(wall.x_start, wall.y_start),
            end_cm: Vec2::new(wall.x_end, wall.y_end),
            thickness_cm: wall.thickness,
            height_at_start_cm: top_start - bottom,
            height_at_end_cm: top_end - bottom,
            arc_extent_radians: wall.arc_extent,
            wall_at_start_id: wall.wall_at_start_id.clone(),
            wall_at_end_id: wall.wall_at_end_id.clone(),
        }),
        children: Vec::new(),
    }
}

fn wall_elevations(home: &Home, wall: &Wall) -> (f32, f32, f32) {
    let start_height = wall.height.unwrap_or(home.wall_height);
    let end_height = wall.height_at_end.unwrap_or(start_height);
    let Some(level) = resolve_level(home, wall.level_id.as_ref()) else {
        return (0.0, start_height, end_height);
    };
    let floor_thickness = if home
        .levels
        .first()
        .is_some_and(|first| first.elevation == level.elevation)
    {
        0.0
    } else {
        level.floor_thickness
    };
    let bottom = level.elevation
        - if floor_thickness > 0.0 {
            floor_thickness - LEVEL_ELEVATION_SHIFT_CM
        } else {
            floor_thickness
        };
    let top_shift = if home.levels.last().is_some_and(|last| last.id != level.id) {
        LEVEL_ELEVATION_SHIFT_CM
    } else {
        0.0
    };
    (
        bottom,
        level.elevation + start_height + top_shift,
        level.elevation + end_height + top_shift,
    )
}

fn project_furniture(
    home: &Home,
    piece: &HomePieceOfFurniture,
    ancestors_visible: bool,
) -> SceneNode {
    let visibility = visibility_at_level(
        home,
        piece.level_id.as_ref(),
        piece.visible,
        ancestors_visible,
    );
    if matches!(piece.kind, FurnitureKind::Group) {
        let child_ancestors_visible = visibility.effective;
        return SceneNode {
            key: format!("furniture-group:{}", piece.id),
            source_id: Some(piece.id.clone()),
            // Java flattens group children whose coordinates are already in home
            // space; retain a structural identity node for deterministic traversal.
            transform: SceneTransform::IDENTITY,
            visibility,
            kind: SceneNodeKind::FurnitureGroup(SceneFurnitureGroup {
                level_id: piece.level_id.clone(),
                name: piece.name.clone(),
            }),
            children: piece
                .children
                .iter()
                .map(|child| project_furniture(home, child, child_ancestors_visible))
                .collect(),
        };
    }

    let height_in_plan = piece.height_in_plan.unwrap_or(piece.height);
    let level_elevation =
        resolve_level(home, piece.level_id.as_ref()).map_or(0.0, |level| level.elevation);
    let mut children = Vec::new();
    if let FurnitureKind::Light(light) = &piece.kind {
        children.extend(project_furniture_lights(home, piece, light, visibility));
    }
    SceneNode {
        key: format!("furniture:{}", piece.id),
        source_id: Some(piece.id.clone()),
        transform: SceneTransform {
            translation_cm: Vec3::new(
                piece.x,
                level_elevation + piece.elevation + height_in_plan / 2.0,
                piece.y,
            ),
            yaw_y_radians: -piece.angle,
            pitch_x_radians: -piece.pitch,
            roll_z_radians: -piece.roll,
            scale: Vec3::new(
                if piece.model_mirrored {
                    -piece.width
                } else {
                    piece.width
                },
                piece.height,
                piece.depth,
            ),
        },
        visibility,
        kind: SceneNodeKind::Furniture(SceneFurniture {
            level_id: piece.level_id.clone(),
            name: piece.name.clone(),
            class: furniture_class(&piece.kind),
            size_cm: Vec3::new(piece.width, piece.height, piece.depth),
            size_in_plan_cm: Vec3::new(
                piece.width_in_plan.unwrap_or(piece.width),
                height_in_plan,
                piece.depth_in_plan.unwrap_or(piece.depth),
            ),
            model_locator: piece.model.as_ref().map(|model| model.0.clone()),
            model_rotation: piece.model_rotation,
            model_mirrored: piece.model_mirrored,
            model_flags: piece.model_flags,
            back_face_shown: piece.back_face_shown,
        }),
        children,
    }
}

fn furniture_class(kind: &FurnitureKind) -> SceneFurnitureClass {
    match kind {
        FurnitureKind::Piece => SceneFurnitureClass::Piece,
        FurnitureKind::DoorOrWindow(_) => SceneFurnitureClass::DoorOrWindow,
        FurnitureKind::Light(_) => SceneFurnitureClass::Light,
        FurnitureKind::ShelfUnit(_) => SceneFurnitureClass::ShelfUnit,
        FurnitureKind::Group => unreachable!("groups are projected structurally"),
    }
}

fn project_furniture_lights(
    home: &Home,
    piece: &HomePieceOfFurniture,
    light: &LightData,
    furniture_visibility: SceneVisibility,
) -> Vec<SceneNode> {
    let (sin, cos) = piece.angle.sin_cos();
    let level_elevation =
        resolve_level(home, piece.level_id.as_ref()).map_or(0.0, |level| level.elevation);
    let influencing_scope = furniture_light_scope(home, piece);
    light
        .light_sources
        .iter()
        .enumerate()
        .map(|(index, source)| {
            let local_x = -piece.width / 2.0 + source.x * piece.width;
            let local_z = piece.depth / 2.0 - source.y * piece.depth;
            let position = Vec3::new(
                piece.x + local_x * cos - local_z * sin,
                level_elevation + piece.elevation + source.z * piece.height,
                piece.y + local_x * sin + local_z * cos,
            );
            let ambient = if light.power > 0.0 {
                rgb(home.environment.light_color) / 12.047_059
            } else {
                Vec3::ZERO
            };
            let color = rgb(source.color) * light.power + ambient;
            let enabled = home.environment.subpart_size_under_light > 0.0;
            let visibility = SceneVisibility::new(
                enabled,
                furniture_visibility.effective,
                furniture_visibility.level_visible,
                furniture_visibility.level_viewable,
            );
            SceneNode {
                key: format!("furniture-light:{}:{index}", piece.id),
                source_id: Some(piece.id.clone()),
                transform: SceneTransform {
                    translation_cm: position,
                    ..SceneTransform::IDENTITY
                },
                visibility,
                kind: SceneNodeKind::Light(SceneLight {
                    kind: SceneLightKind::Point,
                    owner_id: Some(piece.id.clone()),
                    color_rgb: color,
                    direction: None,
                    attenuation: Some(Vec3::new(0.25, 0.0, 0.000_002_5)),
                    // Home LightSource diameters are ratios of the owning
                    // furniture width, not world-centimetre values.
                    diameter_cm: source.diameter.map(|ratio| ratio * piece.width),
                    influencing_scope,
                }),
                children: Vec::new(),
            }
        })
        .collect()
}

fn project_default_lights(home: &Home) -> Vec<SceneNode> {
    let environment_color = rgb(home.environment.light_color);
    let directional = [
        (Vec3::ONE, Vec3::new(1.5, -0.8, -1.0)),
        (Vec3::ONE, Vec3::new(-1.5, -0.8, -1.0)),
        (Vec3::ONE, Vec3::new(0.0, -0.8, 1.0)),
        (Vec3::splat(0.7), Vec3::new(0.0, 1.0, 0.0)),
    ];
    let mut lights = directional
        .into_iter()
        .enumerate()
        .map(|(index, (base_color, direction))| SceneNode {
            key: format!("scene-light:directional:{index}"),
            source_id: Some(home.environment.id.clone()),
            transform: SceneTransform::IDENTITY,
            visibility: SceneVisibility::always(),
            kind: SceneNodeKind::Light(SceneLight {
                kind: SceneLightKind::Directional,
                owner_id: Some(home.environment.id.clone()),
                color_rgb: environment_color * base_color,
                direction: Some(direction),
                attenuation: None,
                diameter_cm: None,
                influencing_scope: SceneLightScope::Sphere {
                    center_world_cm: Vec3::ZERO,
                    radius_cm: 1.0e7,
                },
            }),
            children: Vec::new(),
        })
        .collect::<Vec<_>>();
    lights.push(SceneNode {
        key: "scene-light:ambient".to_owned(),
        source_id: Some(home.environment.id.clone()),
        transform: SceneTransform::IDENTITY,
        visibility: SceneVisibility::always(),
        kind: SceneNodeKind::Light(SceneLight {
            kind: SceneLightKind::Ambient,
            owner_id: Some(home.environment.id.clone()),
            color_rgb: Vec3::splat(0.2),
            direction: None,
            attenuation: None,
            diameter_cm: None,
            influencing_scope: SceneLightScope::Sphere {
                center_world_cm: Vec3::ZERO,
                radius_cm: 1.0e7,
            },
        }),
        children: Vec::new(),
    });
    lights
}

fn furniture_light_scope(home: &Home, piece: &HomePieceOfFurniture) -> SceneLightScope {
    const DEFAULT_RADIUS_CM: f32 = 1.0e7;
    const BOUNDS_EPSILON_CM: f32 = 0.1;

    for room in &home.rooms {
        if room.level_id != piece.level_id
            || !point_in_polygon(Vec2::new(piece.x, piece.y), &room.points)
        {
            continue;
        }
        let Some((minimum, maximum)) = point_bounds(&room.points) else {
            continue;
        };
        let (minimum_elevation, maximum_elevation) = resolve_level(home, room.level_id.as_ref())
            .map_or((0.0, DEFAULT_RADIUS_CM), |level| {
                (level.elevation, level.elevation + level.height)
            });
        return SceneLightScope::Box {
            minimum_world_cm: Vec3::new(
                minimum.x - BOUNDS_EPSILON_CM,
                minimum_elevation - BOUNDS_EPSILON_CM,
                minimum.y - BOUNDS_EPSILON_CM,
            ),
            maximum_world_cm: Vec3::new(
                maximum.x + BOUNDS_EPSILON_CM,
                maximum_elevation + BOUNDS_EPSILON_CM,
                maximum.y + BOUNDS_EPSILON_CM,
            ),
        };
    }
    SceneLightScope::Sphere {
        center_world_cm: Vec3::ZERO,
        radius_cm: DEFAULT_RADIUS_CM,
    }
}

fn point_bounds(points: &[Vec2]) -> Option<(Vec2, Vec2)> {
    let mut minimum = Vec2::splat(f32::INFINITY);
    let mut maximum = Vec2::splat(f32::NEG_INFINITY);
    let mut any = false;
    for point in points.iter().copied().filter(|point| point.is_finite()) {
        minimum = minimum.min(point);
        maximum = maximum.max(point);
        any = true;
    }
    any.then_some((minimum, maximum))
}

fn point_in_polygon(point: Vec2, polygon: &[Vec2]) -> bool {
    if polygon.len() < 3 {
        return false;
    }
    let mut inside = false;
    let mut previous = polygon[polygon.len() - 1];
    for current in polygon.iter().copied() {
        let crosses = (current.y > point.y) != (previous.y > point.y)
            && point.x
                < (previous.x - current.x) * (point.y - current.y) / (previous.y - current.y)
                    + current.x;
        inside ^= crosses;
        previous = current;
    }
    inside
}

fn rgb(color: u32) -> Vec3 {
    Vec3::new(
        ((color >> 16) & 0xFF) as f32 / 255.0,
        ((color >> 8) & 0xFF) as f32 / 255.0,
        (color & 0xFF) as f32 / 255.0,
    )
}

fn resolve_level<'a>(home: &'a Home, id: Option<&ObjectId>) -> Option<&'a Level> {
    id.and_then(|id| home.levels.iter().find(|level| level.id == *id))
}

fn visibility_at_level(
    home: &Home,
    level_id: Option<&ObjectId>,
    object_visible: bool,
    ancestors_visible: bool,
) -> SceneVisibility {
    match level_id {
        None => SceneVisibility::new(object_visible, ancestors_visible, true, true),
        Some(level_id) => match resolve_level(home, Some(level_id)) {
            Some(level) => SceneVisibility::new(
                object_visible,
                ancestors_visible,
                level.visible,
                level.viewable,
            ),
            None => SceneVisibility::new(object_visible, ancestors_visible, false, false),
        },
    }
}

#[derive(Default)]
struct CanonicalWriter {
    bytes: Vec<u8>,
}

impl CanonicalWriter {
    fn u8(&mut self, value: u8) {
        self.bytes.push(value);
    }

    fn bool(&mut self, value: bool) {
        self.u8(value.into());
    }

    fn u32(&mut self, value: u32) {
        self.bytes.extend_from_slice(&value.to_le_bytes());
    }

    fn u64(&mut self, value: u64) {
        self.bytes.extend_from_slice(&value.to_le_bytes());
    }

    fn i32(&mut self, value: i32) {
        self.bytes.extend_from_slice(&value.to_le_bytes());
    }

    fn i64(&mut self, value: i64) {
        self.bytes.extend_from_slice(&value.to_le_bytes());
    }

    fn f32(&mut self, value: f32) {
        let bits = if value == 0.0 {
            0
        } else if value.is_nan() {
            f32::NAN.to_bits()
        } else {
            value.to_bits()
        };
        self.u32(bits);
    }

    fn f64(&mut self, value: f64) {
        let bits = if value == 0.0 {
            0
        } else if value.is_nan() {
            f64::NAN.to_bits()
        } else {
            value.to_bits()
        };
        self.u64(bits);
    }

    fn string(&mut self, value: &str) {
        self.u32(value.len() as u32);
        self.bytes.extend_from_slice(value.as_bytes());
    }

    fn optional_string(&mut self, value: Option<&str>) {
        match value {
            Some(value) => {
                self.u8(1);
                self.string(value);
            }
            None => self.u8(0),
        }
    }

    fn object_id(&mut self, value: &ObjectId) {
        self.string(value.as_str());
    }

    fn optional_object_id(&mut self, value: Option<&ObjectId>) {
        match value {
            Some(value) => {
                self.u8(1);
                self.object_id(value);
            }
            None => self.u8(0),
        }
    }

    fn optional_f32(&mut self, value: Option<f32>) {
        match value {
            Some(value) => {
                self.u8(1);
                self.f32(value);
            }
            None => self.u8(0),
        }
    }

    fn optional_f64(&mut self, value: Option<f64>) {
        match value {
            Some(value) => {
                self.u8(1);
                self.f64(value);
            }
            None => self.u8(0),
        }
    }

    fn vec2(&mut self, value: Vec2) {
        self.f32(value.x);
        self.f32(value.y);
    }

    fn vec3(&mut self, value: Vec3) {
        self.f32(value.x);
        self.f32(value.y);
        self.f32(value.z);
    }

    fn transform(&mut self, transform: SceneTransform) {
        self.vec3(transform.translation_cm);
        self.f32(transform.yaw_y_radians);
        self.f32(transform.pitch_x_radians);
        self.f32(transform.roll_z_radians);
        self.vec3(transform.scale);
    }

    fn visibility(&mut self, visibility: SceneVisibility) {
        self.bool(visibility.object_visible);
        self.bool(visibility.ancestors_visible);
        self.bool(visibility.level_visible);
        self.bool(visibility.level_viewable);
        self.bool(visibility.effective);
    }

    fn node(&mut self, node: &SceneNode) {
        self.string(&node.key);
        self.optional_object_id(node.source_id.as_ref());
        self.transform(node.transform);
        self.visibility(node.visibility);
        match &node.kind {
            SceneNodeKind::Label(label) => {
                self.u8(7);
                self.optional_object_id(label.level_id.as_ref());
                self.string(&label.text);
                self.optional_f32(label.pitch);
                for color in [label.color, label.outline_color] {
                    self.bool(color.is_some());
                    if let Some(color) = color {
                        self.u32(color);
                    }
                }
                self.bool(label.style.is_some());
                if let Some(style) = &label.style {
                    self.optional_string(style.font_name.as_deref());
                    self.f32(style.font_size);
                    self.bool(style.bold);
                    self.bool(style.italic);
                    self.u8(match style.alignment {
                        sh3d_core::TextAlignment::Left => 0,
                        sh3d_core::TextAlignment::Center => 1,
                        sh3d_core::TextAlignment::Right => 2,
                    });
                }
            }
            SceneNodeKind::Root => self.u8(0),
            SceneNodeKind::Level(level) => {
                self.u8(1);
                self.string(&level.name);
                self.f32(level.elevation_cm);
                self.f32(level.floor_thickness_cm);
                self.f32(level.height_cm);
                self.i32(level.elevation_index);
            }
            SceneNodeKind::Wall(wall) => {
                self.u8(2);
                self.optional_object_id(wall.level_id.as_ref());
                self.vec2(wall.start_cm);
                self.vec2(wall.end_cm);
                self.f32(wall.thickness_cm);
                self.f32(wall.height_at_start_cm);
                self.f32(wall.height_at_end_cm);
                self.optional_f32(wall.arc_extent_radians);
                self.optional_object_id(wall.wall_at_start_id.as_ref());
                self.optional_object_id(wall.wall_at_end_id.as_ref());
            }
            SceneNodeKind::Room(room) => {
                self.u8(3);
                self.optional_object_id(room.level_id.as_ref());
                self.u32(room.points_cm.len() as u32);
                for point in &room.points_cm {
                    self.vec2(*point);
                }
                self.bool(room.floor_visible);
                self.bool(room.ceiling_visible);
                self.f32(room.floor_bottom_cm);
                self.f32(room.ceiling_height_cm);
            }
            SceneNodeKind::Furniture(furniture) => {
                self.u8(4);
                self.optional_object_id(furniture.level_id.as_ref());
                self.string(&furniture.name);
                self.u8(furniture.class as u8);
                self.vec3(furniture.size_cm);
                self.vec3(furniture.size_in_plan_cm);
                self.optional_string(furniture.model_locator.as_deref());
                for value in furniture.model_rotation {
                    self.f32(value);
                }
                self.bool(furniture.model_mirrored);
                match furniture.model_flags {
                    Some(flags) => {
                        self.u8(1);
                        self.i32(flags);
                    }
                    None => self.u8(0),
                }
                self.bool(furniture.back_face_shown);
            }
            SceneNodeKind::FurnitureGroup(group) => {
                self.u8(5);
                self.optional_object_id(group.level_id.as_ref());
                self.string(&group.name);
            }
            SceneNodeKind::Light(light) => {
                self.u8(6);
                self.u8(light.kind as u8);
                self.optional_object_id(light.owner_id.as_ref());
                self.vec3(light.color_rgb);
                match light.direction {
                    Some(direction) => {
                        self.u8(1);
                        self.vec3(direction);
                    }
                    None => self.u8(0),
                }
                match light.attenuation {
                    Some(attenuation) => {
                        self.u8(1);
                        self.vec3(attenuation);
                    }
                    None => self.u8(0),
                }
                self.optional_f32(light.diameter_cm);
                match light.influencing_scope {
                    SceneLightScope::Sphere {
                        center_world_cm,
                        radius_cm,
                    } => {
                        self.u8(0);
                        self.vec3(center_world_cm);
                        self.f32(radius_cm);
                    }
                    SceneLightScope::Box {
                        minimum_world_cm,
                        maximum_world_cm,
                    } => {
                        self.u8(1);
                        self.vec3(minimum_world_cm);
                        self.vec3(maximum_world_cm);
                    }
                }
            }
        }
        self.u32(node.children.len() as u32);
        for child in &node.children {
            self.node(child);
        }
    }

    fn camera(&mut self, camera: &SceneCamera) {
        self.object_id(&camera.id);
        self.u8(camera.kind as u8);
        self.transform(camera.transform);
        self.f32(camera.field_of_view_radians);
        self.u8(camera.lens as u8);
        self.bool(camera.fixed_size);
        self.i64(camera.time_epoch_millis);
        if camera.projection_offset != [0.0; 2] {
            self.u8(0x50);
            self.f32(camera.projection_offset[0]);
            self.f32(camera.projection_offset[1]);
        }
    }

    fn geometry(&mut self, geometry: &SceneGeometry) {
        self.u32(geometry.levels.len() as u32);
        for level in &geometry.levels {
            self.optional_object_id(level.level_id.as_ref());
            self.f32(level.elevation_cm);
            self.u32(level.meshes.len() as u32);
            for mesh in &level.meshes {
                self.string(&mesh.key);
                self.object_id(&mesh.source_id);
                self.optional_object_id(mesh.level_id.as_ref());
                self.u8(mesh.part as u8);
                self.u8(mesh.material.slot as u8);
                match mesh.material.color {
                    Some(color) => {
                        self.u8(1);
                        self.u32(color);
                    }
                    None => self.u8(0),
                }
                self.optional_string(mesh.material.texture_locator.as_deref());
                self.f32(mesh.material.shininess);
                self.u32(mesh.vertices.len() as u32);
                for vertex in &mesh.vertices {
                    self.vec3(vertex.position_cm);
                    self.vec3(vertex.normal);
                    self.vec2(vertex.texture_uv_cm);
                }
                self.u32(mesh.indices.len() as u32);
                for index in &mesh.indices {
                    self.u32(*index);
                }
            }
            self.u32(level.wall_openings.len() as u32);
            for opening in &level.wall_openings {
                self.string(&opening.key);
                self.object_id(&opening.wall_id);
                self.object_id(&opening.furniture_id);
                self.optional_object_id(opening.level_id.as_ref());
                self.f32(opening.start_distance_cm);
                self.f32(opening.end_distance_cm);
                self.f32(opening.bottom_elevation_cm);
                self.f32(opening.top_elevation_cm);
                self.bool(opening.wall_cut_out_on_both_sides);
                self.f32(opening.wall_thickness_ratio);
                self.f32(opening.wall_distance_ratio);
                self.f32(opening.wall_width_ratio);
                self.f32(opening.wall_left_ratio);
                self.f32(opening.wall_height_ratio);
                self.f32(opening.wall_top_ratio);
                self.optional_string(opening.cut_out_shape.as_deref());
                self.u32(opening.footprint_cm.len() as u32);
                for point in &opening.footprint_cm {
                    self.vec2(*point);
                }
                self.vec2(opening.piece_center_cm);
                self.f32(opening.piece_width_cm);
                self.f32(opening.piece_bottom_elevation_cm);
                self.f32(opening.piece_height_cm);
                self.f32(opening.piece_angle_radians);
                self.bool(opening.piece_mirrored);
                for path in [
                    &opening.left_side_path_cm,
                    &opening.right_side_path_cm,
                    &opening.center_path_cm,
                ] {
                    self.u32(path.len() as u32);
                    for point in path {
                        self.vec2(*point);
                    }
                }
                for material in [&opening.left_material, &opening.right_material] {
                    self.u8(material.slot as u8);
                    match material.color {
                        Some(color) => {
                            self.u8(1);
                            self.u32(color);
                        }
                        None => self.u8(0),
                    }
                    self.optional_string(material.texture_locator.as_deref());
                    self.f32(material.shininess);
                }
                self.bool(opening.cut_applied_to_mesh);
            }
        }
    }

    fn environment(&mut self, environment: &SceneEnvironment) {
        if !environment.surroundings_vegetation_instances.is_empty() {
            self.string("surroundings_vegetation_instances.v1");
            self.u64(environment.surroundings_vegetation_instances.len() as u64);
            for instance in &environment.surroundings_vegetation_instances {
                self.string(&instance.id);
                self.string(&instance.resource_key);
                for value in instance.position_cm {
                    self.f32(value);
                }
                self.f32(instance.yaw_radians);
                self.f32(instance.scale);
            }
        }
        if environment.surroundings_preset != "default" {
            self.string(&environment.surroundings_preset);
        }
        if let Some(boundary) = environment.site_boundary {
            self.string("site");
            for value in boundary {
                self.f32(value);
            }
        }
        if let Some(terrain_hash) = environment.terrain_hash {
            self.string("terrain");
            self.u64(terrain_hash);
            self.bool(environment.terrain_hide_surroundings);
        }
        self.u32(environment.ground_color);
        self.optional_string(environment.ground_texture_locator.as_deref());
        self.bool(environment.background_image_visible_on_ground_3d);
        self.u32(environment.sky_color);
        self.optional_string(environment.sky_texture_locator.as_deref());
        self.u32(environment.light_color);
        self.u32(environment.ceiling_light_color);
        self.f32(environment.walls_alpha);
        self.u8(environment.drawing_mode as u8);
        self.f32(environment.subpart_size_under_light_cm);
        self.bool(environment.all_levels_visible);
    }
}
