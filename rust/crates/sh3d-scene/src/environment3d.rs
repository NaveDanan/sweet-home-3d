//! Bounded Java-derived ground and sky projection.
//!
//! The source oracle is `Ground3D` and `HomeComponent3D` at r9047. Ground
//! coordinates use the Java 3D X/Y/Z convention while sky vertices are unit
//! world directions for a camera-centred background pass.

use std::collections::{BTreeMap, BTreeSet};

use geo::{BooleanOps, BoundingRect, Contains, Coord, LineString, MultiPolygon, Point, Polygon};
use glam::{Vec2, Vec3};
use sh3d_core::terrain::{ElevatedPoint, GradingKind, PlanPoint, Terrain};
use sh3d_core::{BackgroundImage, FurnitureKind, Home, HomePieceOfFurniture, Level, ObjectId};
use sh3d_terrain::TerrainMesh;

use crate::furniture_model::ModelContentResolver;
use crate::mesh::{furniture_plan_points, staircase_cutout_polygons, wall_plan_polygon};
use crate::surface_texture::scaled_transform;
use crate::terrain3d::{TerrainSurfaceState, resolve_terrain_surface};
use crate::texture::{content_hash64, decode_texture};
use crate::{SceneGraph, SceneModelTexture, TextureDecodeOptions};

const JAVA_GROUND_ORIGIN_CM: f32 = -5_000_000.0;
const JAVA_GROUND_MAX_CM: f32 = 5_000_000.0;
const JAVA_GROUND_Y_CM: f32 = -0.2;
const JAVA_BACKGROUND_IMAGE_Y_CM: f32 = -0.1;
const JAVA_SKY_DIVISIONS: usize = 48;

pub const ENVIRONMENT_3D_COMPATIBILITY_GAPS: &[&str] = &[];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Environment3dOptions {
    pub texture_decode: TextureDecodeOptions,
    /// Ground3D expands its detailed central area by 5,000 cm around removed
    /// geometry. Keeping that margin bounds CPU raster work deterministically.
    pub ground_margin_cm: u32,
}

impl Default for Environment3dOptions {
    fn default() -> Self {
        Self {
            texture_decode: TextureDecodeOptions::default(),
            ground_margin_cm: 5_000,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum SceneEnvironmentMeshKind {
    Ground,
    BackgroundImageGround,
    HorizonGround,
    Sky,
    BelowGroundSky,
    Surroundings,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SceneEnvironmentVertex {
    /// Ground uses absolute Java coordinates. Sky uses a unit world direction.
    pub position_or_direction: Vec3,
    pub normal: Vec3,
    pub texture_coordinate: Vec2,
    /// Java background geometry may carry unlit per-vertex colors.
    pub color_rgb: Option<Vec3>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SceneEnvironmentMaterial {
    pub roughness: f32,
    pub metallic: f32,
    pub normal_texture_index: Option<usize>,
    pub two_sided: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SceneEnvironmentMesh {
    pub key: String,
    pub kind: SceneEnvironmentMeshKind,
    pub vertices: Vec<SceneEnvironmentVertex>,
    pub indices: Vec<u32>,
    pub color_rgb: Vec3,
    pub texture_index: Option<usize>,
    pub material: Option<SceneEnvironmentMaterial>,
    /// Java `Background` geometry follows camera translation but retains world
    /// orientation. The raster backend handles it before ordinary geometry.
    pub camera_centered: bool,
    pub lighting_enabled: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SceneEnvironmentIssue {
    pub key: String,
    pub locator: String,
    pub message: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SceneEnvironment3d {
    pub meshes: Vec<SceneEnvironmentMesh>,
    /// Immutable scenery is shared separately from home-dependent ground and sky.
    pub surroundings: std::sync::Arc<Vec<SceneEnvironmentMesh>>,
    /// Texture indices on Surroundings meshes address this shared immutable set.
    pub surroundings_textures: std::sync::Arc<Vec<SceneModelTexture>>,
    pub textures: Vec<SceneModelTexture>,
    pub issues: Vec<SceneEnvironmentIssue>,
}

impl SceneEnvironment3d {
    /// Reproject Site ground after a terrain edit using the already decoded
    /// textures and sky. Furniture, wall materials and archive assets are not
    /// involved in this update. Returns None if an asset must be resolved first.
    pub fn with_updated_terrain(&self, home: &Home) -> Option<Self> {
        let home = home.on_site_home();
        let site = home.site.as_ref()?;
        let mut result = self.clone();
        let ground_texture = match &home.environment.ground_texture {
            Some(texture) => Some((
                self.textures
                    .iter()
                    .position(|t| t.source_name == texture.image.0)?,
                scaled_transform(texture).ok()?,
            )),
            None => None,
        };
        let terrain = home
            .presented_terrain()
            .map(|terrain| project_terrain(terrain, &home, ground_texture));
        let replaces_ground = terrain.as_ref().is_some_and(|t| !t.coverage.0.is_empty());
        let hide_surroundings = terrain.as_ref().is_some_and(|t| t.surface_projected)
            && home
                .presented_terrain()
                .is_some_and(|t| t.display.hide_surroundings);
        let background =
            if !replaces_ground && home.environment.background_image_visible_on_ground_3d {
                match selected_ground_background(&home) {
                    Some(background) => {
                        let index = self
                            .textures
                            .iter()
                            .position(|t| t.source_name == background.image.0)?;
                        Some(background_image_mesh(
                            background,
                            &self.textures[index],
                            index,
                        )?)
                    }
                    None => None,
                }
            } else {
                None
            };
        result.meshes.retain(|m| {
            !matches!(
                m.kind,
                SceneEnvironmentMeshKind::Ground | SceneEnvironmentMeshKind::BackgroundImageGround
            )
        });
        result.issues.retain(|i| !i.key.starts_with("terrain:"));
        let mut ground = ground_meshes(
            &home,
            Environment3dOptions::default().ground_margin_cm as f32,
            ground_texture,
            background.as_ref().and_then(mesh_plan_rectangle),
            terrain.as_ref().map(|t| &t.coverage),
            replaces_ground,
        );
        if let Some(background) = background {
            ground.push(background);
        }
        if let Some(terrain) = terrain {
            ground.extend(terrain.meshes);
            result.issues.extend(terrain.issues);
        }
        for mesh in &mut ground {
            crate::surroundings::clip_to_site(mesh, site);
            mesh.key = format!("site:{}", mesh.key);
        }
        result.meshes.extend(ground);
        result.surroundings = if hide_surroundings {
            Default::default()
        } else {
            crate::surroundings::project_surroundings(&home)
        };
        result.surroundings_textures = if result.surroundings.is_empty() {
            Default::default()
        } else {
            crate::surroundings::surroundings_textures()
        };
        Some(result)
    }

    #[must_use]
    pub fn semantic_hash64(&self) -> u64 {
        let mut hash = EnvironmentHash::default();
        hash.text("SH3D-ENVIRONMENT-3D-v2");
        hash.usize(self.meshes.len() + self.surroundings.len());
        for mesh in self.meshes.iter().chain(self.surroundings.iter()) {
            hash.text(&mesh.key);
            hash.byte(mesh.kind as u8);
            hash.usize(mesh.vertices.len());
            for vertex in &mesh.vertices {
                for value in vertex
                    .position_or_direction
                    .to_array()
                    .into_iter()
                    .chain(vertex.normal.to_array())
                    .chain(vertex.texture_coordinate.to_array())
                {
                    hash.u32(value.to_bits());
                }
                hash.byte(u8::from(vertex.color_rgb.is_some()));
                if let Some(color) = vertex.color_rgb {
                    for value in color.to_array() {
                        hash.u32(value.to_bits());
                    }
                }
            }
            hash.usize(mesh.indices.len());
            for index in &mesh.indices {
                hash.u32(*index);
            }
            for value in mesh.color_rgb.to_array() {
                hash.u32(value.to_bits());
            }
            hash.option_usize(mesh.texture_index);
            hash.byte(u8::from(mesh.material.is_some()));
            if let Some(material) = &mesh.material {
                hash.u32(material.roughness.to_bits());
                hash.u32(material.metallic.to_bits());
                hash.option_usize(material.normal_texture_index);
                hash.byte(u8::from(material.two_sided));
            }
            hash.byte(u8::from(mesh.camera_centered));
            hash.byte(u8::from(mesh.lighting_enabled));
        }
        hash.usize(self.textures.len() + self.surroundings_textures.len());
        for texture in self
            .textures
            .iter()
            .chain(self.surroundings_textures.iter())
        {
            hash.text(&texture.key);
            hash.text(&texture.source_name);
            hash.u64(texture.source_hash);
            hash.u32(texture.width);
            hash.u32(texture.height);
            hash.bytes(&texture.rgba);
            hash.byte(u8::from(texture.has_alpha));
        }
        hash.usize(self.issues.len());
        for issue in &self.issues {
            hash.text(&issue.key);
            hash.text(&issue.locator);
            hash.text(&issue.message);
        }
        hash.0
    }
}

/// Resolves environment textures and projects evaluated terrain (when
/// presented), legacy `Ground3D` excavation elsewhere, and camera-centred
/// background geometry.
#[must_use]
pub fn project_environment_3d(
    home: &Home,
    graph: &SceneGraph,
    resolver: &impl ModelContentResolver,
    options: &Environment3dOptions,
) -> SceneEnvironment3d {
    let filtered;
    let home = if home.site.is_some() {
        filtered = home.on_site_home();
        &filtered
    } else {
        home
    };
    let mut result = SceneEnvironment3d::default();
    if let Err(message) = home.environment.surroundings_vegetation_instances() {
        result.issues.push(SceneEnvironmentIssue {
            key: "surroundings:vegetation".into(),
            locator: sh3d_core::SURROUNDINGS_VEGETATION_INSTANCES_PROPERTY.into(),
            message,
        });
    }
    if let Err(message) = crate::authored_surroundings::pieces(home) {
        result.issues.push(SceneEnvironmentIssue {
            key: "surroundings:models".into(),
            locator: sh3d_core::SURROUNDINGS_MODEL_INSTANCES_PROPERTY.into(),
            message,
        });
    }
    let mut cache = BTreeMap::<String, Result<usize, String>>::new();
    let ground_texture = home
        .environment
        .ground_texture
        .as_ref()
        .and_then(|texture| match scaled_transform(texture) {
            Ok(transform) => resolve_texture(
                &mut result,
                &mut cache,
                &texture.image.0,
                "ground",
                resolver,
                options,
            )
            .map(|index| (index, transform)),
            Err(message) => {
                result.issues.push(SceneEnvironmentIssue {
                    key: "ground".into(),
                    locator: texture.image.0.clone(),
                    message,
                });
                None
            }
        });
    let terrain = home
        .presented_terrain()
        .map(|terrain| project_terrain(terrain, home, ground_texture));
    let terrain_replaces_ground = terrain
        .as_ref()
        .is_some_and(|terrain| !terrain.coverage.0.is_empty());
    let terrain_surface_projected = terrain
        .as_ref()
        .is_some_and(|terrain| terrain.surface_projected);
    let hide_surroundings = terrain_surface_projected
        && home
            .presented_terrain()
            .is_some_and(|terrain| terrain.display.hide_surroundings);
    if let Some(terrain) = &terrain {
        result.issues.extend(terrain.issues.iter().cloned());
    }
    let background_mesh = if terrain_replaces_ground {
        if home.environment.background_image_visible_on_ground_3d
            && selected_ground_background(home).is_some()
        {
            result.issues.push(SceneEnvironmentIssue {
                key: "terrain:background-image".into(),
                locator: "background-image-ground".into(),
                message: "the calibrated ground image is omitted while terrain is shown; no flat overlay is left beneath the terrain".into(),
            });
        }
        None
    } else if home.environment.background_image_visible_on_ground_3d {
        selected_ground_background(home).and_then(|background| {
            let locator = background.image.0.as_str();
            let texture_index = resolve_texture(
                &mut result,
                &mut cache,
                locator,
                "background-image-ground",
                resolver,
                options,
            )?;
            match background_image_mesh(background, &result.textures[texture_index], texture_index)
            {
                Some(mesh) => Some(mesh),
                None => {
                    result.issues.push(SceneEnvironmentIssue {
                        key: "background-image-ground".into(),
                        locator: locator.into(),
                        message: "background image scale calibration is invalid".into(),
                    });
                    None
                }
            }
        })
    } else {
        None
    };
    let background_rectangle = background_mesh.as_ref().and_then(mesh_plan_rectangle);
    result.meshes.extend(ground_meshes(
        home,
        options.ground_margin_cm as f32,
        ground_texture,
        background_rectangle,
        terrain.as_ref().map(|terrain| &terrain.coverage),
        terrain_replaces_ground,
    ));
    if let Some(mesh) = background_mesh {
        result.meshes.push(mesh);
    }
    if let Some(terrain) = terrain {
        result.meshes.extend(terrain.meshes);
    }

    if home.site.is_some() {
        // A Site owns only its bounded ground, not a horizon-sized ground plane.
    } else if graph.camera.transform.translation_cm.y >= 0.0 {
        result
            .meshes
            .push(horizon_ground_mesh(home, ground_texture));
    } else {
        result.meshes.push(bottom_sky_mesh(JAVA_SKY_DIVISIONS));
    }

    let sky_texture = home.environment.sky_texture.as_ref().and_then(|texture| {
        if !texture.x_offset.is_finite() {
            result.issues.push(SceneEnvironmentIssue {
                key: "sky".into(),
                locator: texture.image.0.clone(),
                message: "sky HomeTexture x offset isn't finite".into(),
            });
            return None;
        }
        resolve_texture(
            &mut result,
            &mut cache,
            &texture.image.0,
            "sky",
            resolver,
            options,
        )
    });
    result
        .meshes
        .push(sky_mesh(home, sky_texture, JAVA_SKY_DIVISIONS));
    // A fitted preset also reserves ground before the user defines a Site.
    // Publish that ground with the retained architecture so the live viewport
    // does not show an empty sky-colored opening underneath the home.
    let reserved_site = (home.site.is_none() && home.environment.surroundings_preset() == "subron")
        .then(|| {
            let [x, y, width, depth] = home.environment.surroundings_clear_area();
            sh3d_core::Site {
                x,
                y,
                width,
                depth,
                ..Default::default()
            }
        });
    if let Some(site) = home.site.as_ref().or(reserved_site.as_ref()) {
        for mesh in &mut result.meshes {
            if matches!(
                mesh.kind,
                SceneEnvironmentMeshKind::Ground | SceneEnvironmentMeshKind::BackgroundImageGround
            ) {
                crate::surroundings::clip_to_site(mesh, site);
                mesh.key = format!("site:{}", mesh.key);
            }
        }
    }
    if !hide_surroundings {
        result.surroundings = crate::surroundings::project_surroundings(home);
    }
    if !result.surroundings.is_empty() {
        result.surroundings_textures = crate::surroundings::surroundings_textures();
    }
    result
}

struct TerrainProjection {
    meshes: Vec<SceneEnvironmentMesh>,
    coverage: MultiPolygon<f64>,
    issues: Vec<SceneEnvironmentIssue>,
    surface_projected: bool,
}

fn project_terrain(
    terrain: &Terrain,
    home: &Home,
    texture: Option<(usize, crate::SceneTextureTransform)>,
) -> TerrainProjection {
    let resolution = resolve_terrain_surface(terrain);
    let mut issues = resolution
        .current
        .issues
        .iter()
        .map(|issue| SceneEnvironmentIssue {
            key: format!("terrain:{:?}", issue.code).to_ascii_lowercase(),
            locator: terrain.id.to_string(),
            message: issue.message.clone(),
        })
        .collect::<Vec<_>>();
    let Some(choice) = resolution.selected else {
        issues.push(SceneEnvironmentIssue {
            key: "terrain:fallback-flat".into(),
            locator: terrain.id.to_string(),
            message: "terrain has no valid Proposed or Existing surface; flat Site ground is shown"
                .into(),
        });
        return TerrainProjection {
            meshes: Vec::new(),
            coverage: MultiPolygon(Vec::new()),
            issues,
            surface_projected: false,
        };
    };
    let fallback_message = match choice.state {
        TerrainSurfaceState::LastValidProposed => {
            Some("the current Proposed terrain is invalid; the last valid Proposed result is shown")
        }
        TerrainSurfaceState::FallbackExisting => {
            Some("the Proposed terrain is unavailable; the Existing surface is shown")
        }
        TerrainSurfaceState::CurrentExisting | TerrainSurfaceState::CurrentProposed => None,
    };
    if let Some(message) = fallback_message {
        issues.push(SceneEnvironmentIssue {
            key: "terrain:fallback".into(),
            locator: terrain.id.to_string(),
            message: message.into(),
        });
    }

    let coverage = terrain_mesh_coverage(choice.surface.mesh());
    let display_mesh = terrain_display_mesh(
        choice.surface.mesh(),
        &choice.evaluation.excavations,
        home.site.as_ref(),
    );
    let mut meshes = Vec::new();
    if let Some(mesh) =
        terrain_ground_mesh(&display_mesh, terrain.display.smooth_shading, home, texture)
    {
        meshes.push(mesh);
    }
    meshes.extend(choice.evaluation.paths.iter().filter_map(|path| {
        let color = terrain
            .grading
            .iter()
            .find(|control| control.id == path.id)
            .and_then(|control| match &control.kind {
                GradingKind::Path(path) => path.color,
                _ => None,
            });
        terrain_path_mesh(path, color)
    }));
    if terrain.display.edge_skirt
        && let Some(mesh) = terrain_skirt_mesh(
            &display_mesh,
            terrain,
            choice.surface.elevation_range().map(|range| range.0),
            home,
            texture,
        )
    {
        meshes.push(mesh);
    }
    meshes.extend(
        choice
            .evaluation
            .retaining_walls
            .iter()
            .filter_map(retaining_wall_mesh),
    );
    if terrain.display.show_foundations {
        meshes.extend(foundation_meshes(home, &choice.surface));
    }
    TerrainProjection {
        meshes,
        coverage,
        issues,
        surface_projected: true,
    }
}

fn terrain_mesh_coverage(mesh: &TerrainMesh) -> MultiPolygon<f64> {
    struct Outer {
        ring: LineString<f64>,
        area: f64,
        holes: Vec<LineString<f64>>,
    }

    let mut outers = Vec::<Outer>::new();
    let mut holes = Vec::<LineString<f64>>::new();
    for indices in terrain_boundary_rings(mesh) {
        let points = indices
            .iter()
            .map(|index| mesh.vertices[*index as usize].plan())
            .collect::<Vec<_>>();
        let area = ring_signed_area(&points);
        if area.abs() <= 1e-9 {
            continue;
        }
        let mut coordinates = points
            .iter()
            .map(|point| Coord {
                x: point.x,
                y: point.y,
            })
            .collect::<Vec<_>>();
        coordinates.push(coordinates[0]);
        let ring = LineString::new(coordinates);
        if area > 0.0 {
            outers.push(Outer {
                ring,
                area,
                holes: Vec::new(),
            });
        } else {
            holes.push(ring);
        }
    }
    for hole in holes {
        let Some(coordinate) = hole.0.first() else {
            continue;
        };
        let probe = Point::new(coordinate.x, coordinate.y);
        if let Some(owner) = outers
            .iter_mut()
            .filter(|outer| Polygon::new(outer.ring.clone(), Vec::new()).contains(&probe))
            .min_by(|left, right| left.area.total_cmp(&right.area))
        {
            owner.holes.push(hole);
        }
    }
    MultiPolygon(
        outers
            .into_iter()
            .map(|outer| Polygon::new(outer.ring, outer.holes))
            .collect(),
    )
}

fn terrain_boundary_rings(mesh: &TerrainMesh) -> Vec<Vec<u32>> {
    let mut edges = mesh
        .boundary_edges()
        .into_iter()
        .map(|edge| (edge[0], edge[1]))
        .collect::<BTreeSet<_>>();
    let mut rings = Vec::new();
    while let Some(&(start, mut current)) = edges.iter().next() {
        edges.remove(&(start, current));
        let mut ring = vec![start];
        let mut closed = current == start;
        while !closed {
            ring.push(current);
            let next = edges
                .range((current, 0)..=(current, u32::MAX))
                .next()
                .copied();
            let Some(edge) = next else {
                break;
            };
            edges.remove(&edge);
            current = edge.1;
            closed = current == start;
        }
        if closed && ring.len() >= 3 {
            rings.push(ring);
        }
    }
    rings
}

fn ring_signed_area(points: &[PlanPoint]) -> f64 {
    (0..points.len())
        .map(|index| {
            let next = (index + 1) % points.len();
            points[index].x * points[next].y - points[next].x * points[index].y
        })
        .sum::<f64>()
        * 0.5
}

fn terrain_display_mesh(
    mesh: &TerrainMesh,
    excavations: &[Vec<PlanPoint>],
    site: Option<&sh3d_core::Site>,
) -> TerrainMesh {
    let excavation_area = excavations
        .iter()
        .fold(MultiPolygon(Vec::new()), |area, ring| {
            let Some(polygon) = terrain_plan_polygon(ring) else {
                return area;
            };
            if area.0.is_empty() {
                MultiPolygon(vec![polygon])
            } else {
                area.union(&MultiPolygon(vec![polygon]))
            }
        });
    let clip_area = site
        .and_then(|site| plan_polygon(&site.corners()))
        .map(|polygon| MultiPolygon(vec![polygon]));
    let needs_site_clip = site.is_some_and(|site| {
        mesh.vertices
            .iter()
            .any(|point| !site.contains(Vec2::new(point.x as f32, point.y as f32)))
    });
    if excavation_area.0.is_empty() && !needs_site_clip {
        return mesh.clone();
    }

    let mut triangles = Vec::new();
    for index in 0..mesh.triangles.len() {
        let source = mesh.triangle(index);
        let mut remaining = MultiPolygon(vec![elevated_triangle_polygon(&source)]);
        if needs_site_clip && let Some(clip_area) = &clip_area {
            remaining = remaining.intersection(clip_area);
        }
        if !excavation_area.0.is_empty() {
            remaining = remaining.difference(&excavation_area);
        }
        for polygon in &remaining.0 {
            append_elevated_polygon_triangles(polygon, &source, &mut triangles);
        }
    }
    TerrainMesh::welded(triangles)
}

fn elevated_triangle_polygon(triangle: &[ElevatedPoint; 3]) -> Polygon<f64> {
    Polygon::new(
        LineString::new(
            triangle
                .iter()
                .map(|point| Coord {
                    x: point.x,
                    y: point.y,
                })
                .chain(std::iter::once(Coord {
                    x: triangle[0].x,
                    y: triangle[0].y,
                }))
                .collect(),
        ),
        Vec::new(),
    )
}

fn terrain_plan_polygon(points: &[PlanPoint]) -> Option<Polygon<f64>> {
    if points.len() < 3 {
        return None;
    }
    let mut coordinates = points
        .iter()
        .map(|point| Coord {
            x: point.x,
            y: point.y,
        })
        .collect::<Vec<_>>();
    if coordinates.first() != coordinates.last() {
        coordinates.push(coordinates[0]);
    }
    Some(Polygon::new(LineString::new(coordinates), Vec::new()))
}

fn append_elevated_polygon_triangles(
    polygon: &Polygon<f64>,
    source: &[ElevatedPoint; 3],
    output: &mut Vec<[ElevatedPoint; 3]>,
) {
    let mut points = Vec::<PlanPoint>::new();
    let mut holes = Vec::new();
    for (ring_index, ring) in std::iter::once(polygon.exterior())
        .chain(polygon.interiors())
        .enumerate()
    {
        if ring_index > 0 {
            holes.push(points.len());
        }
        let end = ring
            .0
            .len()
            .saturating_sub(usize::from(ring.0.first() == ring.0.last()));
        points.extend(
            ring.0[..end]
                .iter()
                .map(|coordinate| PlanPoint::new(coordinate.x, coordinate.y)),
        );
    }
    let coordinates = points
        .iter()
        .flat_map(|point| [point.x, point.y])
        .collect::<Vec<_>>();
    let Ok(indices) = earcutr::earcut(&coordinates, &holes, 2) else {
        return;
    };
    for triangle in indices.chunks_exact(3) {
        output.push([triangle[0], triangle[1], triangle[2]].map(|index| {
            let point = points[index];
            ElevatedPoint::new(point.x, point.y, terrain_triangle_elevation(source, point))
        }));
    }
}

fn terrain_triangle_elevation(triangle: &[ElevatedPoint; 3], point: PlanPoint) -> f64 {
    let denominator = (triangle[1].y - triangle[2].y) * (triangle[0].x - triangle[2].x)
        + (triangle[2].x - triangle[1].x) * (triangle[0].y - triangle[2].y);
    if denominator.abs() <= f64::EPSILON {
        return triangle[0].z;
    }
    let first = ((triangle[1].y - triangle[2].y) * (point.x - triangle[2].x)
        + (triangle[2].x - triangle[1].x) * (point.y - triangle[2].y))
        / denominator;
    let second = ((triangle[2].y - triangle[0].y) * (point.x - triangle[2].x)
        + (triangle[0].x - triangle[2].x) * (point.y - triangle[2].y))
        / denominator;
    first * triangle[0].z + second * triangle[1].z + (1.0 - first - second) * triangle[2].z
}

fn terrain_ground_mesh(
    mesh: &TerrainMesh,
    smooth: bool,
    home: &Home,
    texture: Option<(usize, crate::SceneTextureTransform)>,
) -> Option<SceneEnvironmentMesh> {
    if mesh.triangles.is_empty() {
        return None;
    }
    let (vertices, indices) = if smooth {
        let positions = mesh
            .vertices
            .iter()
            .map(terrain_scene_position)
            .collect::<Vec<_>>();
        let mut normals = vec![Vec3::ZERO; positions.len()];
        let mut indices = Vec::with_capacity(mesh.triangles.len() * 3);
        for triangle in &mesh.triangles {
            let wound = [triangle[0], triangle[2], triangle[1]];
            let normal = triangle_cross(wound.map(|index| positions[index as usize]));
            for index in wound {
                normals[index as usize] += normal;
            }
            indices.extend(wound);
        }
        let vertices = mesh
            .vertices
            .iter()
            .zip(positions)
            .zip(normals)
            .map(|((point, position), normal)| SceneEnvironmentVertex {
                position_or_direction: position,
                normal: normal.normalize_or_zero(),
                texture_coordinate: ground_uv(Vec2::new(point.x as f32, point.y as f32), texture),
                color_rgb: None,
            })
            .collect();
        (vertices, indices)
    } else {
        let mut vertices = Vec::with_capacity(mesh.triangles.len() * 3);
        let mut indices = Vec::with_capacity(mesh.triangles.len() * 3);
        for triangle in &mesh.triangles {
            let points = [
                mesh.vertices[triangle[0] as usize],
                mesh.vertices[triangle[2] as usize],
                mesh.vertices[triangle[1] as usize],
            ];
            let positions = points.map(|point| terrain_scene_position(&point));
            let normal = triangle_cross(positions).normalize_or_zero();
            for (point, position) in points.into_iter().zip(positions) {
                indices.push(vertices.len() as u32);
                vertices.push(SceneEnvironmentVertex {
                    position_or_direction: position,
                    normal,
                    texture_coordinate: ground_uv(
                        Vec2::new(point.x as f32, point.y as f32),
                        texture,
                    ),
                    color_rgb: None,
                });
            }
        }
        (vertices, indices)
    };
    Some(SceneEnvironmentMesh {
        key: "terrain:ground".into(),
        kind: SceneEnvironmentMeshKind::Ground,
        vertices,
        indices,
        color_rgb: texture.map_or_else(|| packed_rgb(home.environment.ground_color), |_| Vec3::ONE),
        texture_index: texture.map(|(index, _)| index),
        material: None,
        camera_centered: false,
        lighting_enabled: true,
    })
}

fn terrain_skirt_mesh(
    mesh: &TerrainMesh,
    terrain: &Terrain,
    surface_minimum: Option<f64>,
    home: &Home,
    texture: Option<(usize, crate::SceneTextureTransform)>,
) -> Option<SceneEnvironmentMesh> {
    let minimum = surface_minimum?;
    let base = terrain.display.skirt_base_cm.unwrap_or(minimum - 100.0) as f32;
    let mut vertices = Vec::new();
    let mut indices = Vec::new();
    for edge in mesh.boundary_edges() {
        let first = mesh.vertices[edge[0] as usize];
        let second = mesh.vertices[edge[1] as usize];
        let start = Vec3::new(first.x as f32, first.z as f32, first.y as f32);
        let end = Vec3::new(second.x as f32, second.z as f32, second.y as f32);
        if Vec2::new(end.x - start.x, end.z - start.z).length_squared() <= f32::EPSILON {
            continue;
        }
        let normal = Vec3::new(end.z - start.z, 0.0, start.x - end.x).normalize_or_zero();
        let offset = vertices.len() as u32;
        vertices.extend([
            SceneEnvironmentVertex {
                position_or_direction: Vec3::new(start.x, base, start.z),
                normal,
                texture_coordinate: ground_side_uv(start.x, base, texture),
                color_rgb: None,
            },
            SceneEnvironmentVertex {
                position_or_direction: Vec3::new(end.x, base, end.z),
                normal,
                texture_coordinate: ground_side_uv(end.x, base, texture),
                color_rgb: None,
            },
            SceneEnvironmentVertex {
                position_or_direction: end,
                normal,
                texture_coordinate: ground_side_uv(end.x, end.y, texture),
                color_rgb: None,
            },
            SceneEnvironmentVertex {
                position_or_direction: start,
                normal,
                texture_coordinate: ground_side_uv(start.x, start.y, texture),
                color_rgb: None,
            },
        ]);
        indices.extend([
            offset,
            offset + 2,
            offset + 1,
            offset,
            offset + 3,
            offset + 2,
        ]);
    }
    (!indices.is_empty()).then(|| SceneEnvironmentMesh {
        key: "terrain:skirt".into(),
        kind: SceneEnvironmentMeshKind::Ground,
        vertices,
        indices,
        color_rgb: texture.map_or_else(|| packed_rgb(home.environment.ground_color), |_| Vec3::ONE),
        texture_index: texture.map(|(index, _)| index),
        material: None,
        camera_centered: false,
        lighting_enabled: true,
    })
}

fn terrain_path_mesh(
    path: &sh3d_terrain::PathGeometry,
    color: Option<u32>,
) -> Option<SceneEnvironmentMesh> {
    const OVERLAY_OFFSET_CM: f32 = 0.5;
    let mut vertices = Vec::new();
    let mut indices = Vec::new();
    for index in 0..path.strip.left.len().saturating_sub(1) {
        let points = [
            ElevatedPoint::new(
                path.strip.left[index].x,
                path.strip.left[index].y,
                path.left_z[index],
            ),
            ElevatedPoint::new(
                path.strip.right[index].x,
                path.strip.right[index].y,
                path.right_z[index],
            ),
            ElevatedPoint::new(
                path.strip.right[index + 1].x,
                path.strip.right[index + 1].y,
                path.right_z[index + 1],
            ),
            ElevatedPoint::new(
                path.strip.left[index + 1].x,
                path.strip.left[index + 1].y,
                path.left_z[index + 1],
            ),
        ];
        let positions =
            points.map(|point| terrain_scene_position(&point) + Vec3::Y * OVERLAY_OFFSET_CM);
        for mut triangle in [[0, 2, 1], [0, 3, 2]] {
            let mut triangle_positions = triangle.map(|corner| positions[corner]);
            if triangle_cross(triangle_positions).y < 0.0 {
                triangle.swap(1, 2);
                triangle_positions = triangle.map(|corner| positions[corner]);
            }
            let normal = triangle_cross(triangle_positions).normalize_or_zero();
            if normal.length_squared() <= f32::EPSILON {
                continue;
            }
            for corner in triangle {
                indices.push(vertices.len() as u32);
                vertices.push(SceneEnvironmentVertex {
                    position_or_direction: positions[corner],
                    normal,
                    texture_coordinate: Vec2::new(points[corner].x as f32, points[corner].y as f32),
                    color_rgb: None,
                });
            }
        }
    }
    (!indices.is_empty()).then(|| SceneEnvironmentMesh {
        key: format!("terrain:path:{}", path.id),
        kind: SceneEnvironmentMeshKind::Ground,
        vertices,
        indices,
        color_rgb: packed_rgb(color.unwrap_or(0xFF_6E6A64)),
        texture_index: None,
        material: Some(SceneEnvironmentMaterial {
            roughness: 0.9,
            metallic: 0.0,
            normal_texture_index: None,
            two_sided: false,
        }),
        camera_centered: false,
        lighting_enabled: true,
    })
}

fn retaining_wall_mesh(wall: &sh3d_terrain::RetainingWallGeometry) -> Option<SceneEnvironmentMesh> {
    let mut vertices = Vec::with_capacity(wall.body.len() * 3);
    let mut indices = Vec::with_capacity(wall.body.len() * 3);
    for triangle in &wall.body {
        let points = [triangle[0], triangle[2], triangle[1]];
        let positions = points.map(|point| terrain_scene_position(&point));
        let normal = triangle_cross(positions).normalize_or_zero();
        for position in positions {
            indices.push(vertices.len() as u32);
            vertices.push(SceneEnvironmentVertex {
                position_or_direction: position,
                normal,
                texture_coordinate: Vec2::new(position.x, position.y),
                color_rgb: None,
            });
        }
    }
    (!indices.is_empty()).then(|| SceneEnvironmentMesh {
        key: format!("terrain:wall:{}", wall.id),
        kind: SceneEnvironmentMeshKind::Ground,
        vertices,
        indices,
        color_rgb: packed_rgb(wall.color.unwrap_or(0xFF_8B8982)),
        texture_index: None,
        material: Some(SceneEnvironmentMaterial {
            roughness: 0.9,
            metallic: 0.0,
            normal_texture_index: None,
            two_sided: false,
        }),
        camera_centered: false,
        lighting_enabled: true,
    })
}

fn terrain_scene_position(point: &ElevatedPoint) -> Vec3 {
    Vec3::new(point.x as f32, point.z as f32, point.y as f32)
}

/// Ground gap below which a wall needs no foundation.
const FOUNDATION_GAP_CM: f64 = 0.5;
/// How far foundations are buried below the lowest ground they meet.
const FOUNDATION_EMBED_CM: f64 = 30.0;
/// Spacing of the ground samples taken along each wall edge.
const FOUNDATION_SAMPLE_CM: f32 = 25.0;
const FOUNDATION_COLOR: u32 = 0xFF_9A9A94;

/// Walls of the lowest building level stand on their level's floor, however
/// the ground falls away beneath them. Foundation walls extend each footprint
/// straight down to below the lowest ground it meets so the house stays level
/// when the terrain changes.
pub(crate) fn foundation_meshes(
    home: &Home,
    surface: &sh3d_terrain::Surface,
) -> Vec<SceneEnvironmentMesh> {
    let off_site = home.off_site_ids();
    let lowest_level = home
        .levels
        .iter()
        .filter(|level| level.viewable)
        .map(|level| level.elevation)
        .fold(None, |lowest: Option<f32>, elevation| {
            Some(lowest.map_or(elevation, |lowest| lowest.min(elevation)))
        });
    home.walls
        .iter()
        .filter(|wall| !off_site.contains(&wall.id))
        .filter(|wall| {
            sh3d_core::terrain_placement::TerrainPlacement::read(&wall.properties).mode
                != sh3d_core::terrain_placement::TerrainPlacementMode::FollowTerrain
        })
        .filter(|wall| match &wall.level_id {
            None => true,
            Some(id) => home
                .levels
                .iter()
                .find(|level| &level.id == id)
                .is_some_and(|level| level.viewable && Some(level.elevation) == lowest_level),
        })
        .filter_map(|wall| {
            let outline = wall_plan_polygon(home, wall);
            let (bottom, _, _) = crate::mesh::wall_elevations(home, wall);
            let placement = sh3d_core::terrain_placement::TerrainPlacement::read(&wall.properties);
            foundation_mesh(
                &wall.id,
                &outline,
                f64::from(bottom + placement.offset_cm),
                surface,
            )
        })
        .collect()
}

fn foundation_mesh(
    id: &ObjectId,
    outline: &[Vec2],
    bottom: f64,
    surface: &sh3d_terrain::Surface,
) -> Option<SceneEnvironmentMesh> {
    if outline.len() < 3 {
        return None;
    }
    let mut lowest_ground = f64::INFINITY;
    let mut sampled = false;
    for index in 0..outline.len() {
        let (a, b) = (outline[index], outline[(index + 1) % outline.len()]);
        let steps = ((a.distance(b) / FOUNDATION_SAMPLE_CM).ceil() as usize).max(1);
        for step in 0..steps {
            let point = a.lerp(b, step as f32 / steps as f32);
            if let Some(ground) =
                surface.sample(PlanPoint::new(f64::from(point.x), f64::from(point.y)))
            {
                lowest_ground = lowest_ground.min(ground);
                sampled = true;
            }
        }
    }
    if !sampled || lowest_ground > bottom - FOUNDATION_GAP_CM {
        return None;
    }
    let base = lowest_ground - FOUNDATION_EMBED_CM;
    let mut vertices = Vec::new();
    let mut indices = Vec::new();
    let mut push_quad = |corners: [Vec3; 4]| {
        let normal = triangle_cross([corners[0], corners[1], corners[2]]).normalize_or_zero();
        let start = vertices.len() as u32;
        for position in corners {
            vertices.push(SceneEnvironmentVertex {
                position_or_direction: position,
                normal,
                texture_coordinate: Vec2::new(position.x + position.z, position.y),
                color_rgb: None,
            });
        }
        indices.extend([start, start + 1, start + 2, start, start + 2, start + 3]);
    };
    // Outline winding decides which way the side faces point outward.
    let signed_area = outline
        .iter()
        .zip(outline.iter().cycle().skip(1))
        .map(|(a, b)| f64::from(a.x) * f64::from(b.y) - f64::from(b.x) * f64::from(a.y))
        .sum::<f64>();
    let (bottom_y, base_y) = (bottom as f32, base as f32);
    for index in 0..outline.len() {
        let (a, b) = (outline[index], outline[(index + 1) % outline.len()]);
        let (top_a, top_b) = (Vec3::new(a.x, bottom_y, a.y), Vec3::new(b.x, bottom_y, b.y));
        let (base_a, base_b) = (Vec3::new(a.x, base_y, a.y), Vec3::new(b.x, base_y, b.y));
        if signed_area > 0.0 {
            push_quad([top_a, base_a, base_b, top_b]);
        } else {
            push_quad([top_a, top_b, base_b, base_a]);
        }
    }
    // Bottom cap, facing down.
    let coordinates = outline
        .iter()
        .flat_map(|point| [f64::from(point.x), f64::from(point.y)])
        .collect::<Vec<_>>();
    if let Ok(cap) = earcutr::earcut(&coordinates, &[], 2) {
        for triangle in cap.chunks_exact(3) {
            let mut positions = [triangle[0], triangle[1], triangle[2]]
                .map(|index| Vec3::new(outline[index].x, base_y, outline[index].y));
            if triangle_cross(positions).y > 0.0 {
                positions.swap(1, 2);
            }
            let normal = triangle_cross(positions).normalize_or_zero();
            let start = vertices.len() as u32;
            for position in positions {
                vertices.push(SceneEnvironmentVertex {
                    position_or_direction: position,
                    normal,
                    texture_coordinate: Vec2::new(position.x, position.z),
                    color_rgb: None,
                });
            }
            indices.extend([start, start + 1, start + 2]);
        }
    }
    (!indices.is_empty()).then(|| SceneEnvironmentMesh {
        key: format!("terrain:foundation:{id}"),
        kind: SceneEnvironmentMeshKind::Ground,
        vertices,
        indices,
        color_rgb: packed_rgb(FOUNDATION_COLOR),
        texture_index: None,
        material: Some(SceneEnvironmentMaterial {
            roughness: 0.95,
            metallic: 0.0,
            normal_texture_index: None,
            two_sided: false,
        }),
        camera_centered: false,
        lighting_enabled: true,
    })
}

fn triangle_cross(points: [Vec3; 3]) -> Vec3 {
    (points[1] - points[0]).cross(points[2] - points[0])
}

fn resolve_texture(
    result: &mut SceneEnvironment3d,
    cache: &mut BTreeMap<String, Result<usize, String>>,
    locator: &str,
    key: &str,
    resolver: &impl ModelContentResolver,
    options: &Environment3dOptions,
) -> Option<usize> {
    if crate::is_quarantined_asset_locator(locator) {
        result.issues.push(SceneEnvironmentIssue {
            key: key.into(),
            locator: locator.into(),
            message: "asset remains quarantined until its licence is accepted".to_owned(),
        });
        return None;
    }
    let resolved = cache.entry(locator.to_owned()).or_insert_with(|| {
        let bytes = resolver.resolve_texture(locator)?;
        let source_hash = content_hash64(&bytes);
        let texture = decode_texture(locator, &bytes, source_hash, &options.texture_decode)?;
        let index = result.textures.len();
        result.textures.push(texture);
        Ok(index)
    });
    match resolved {
        Ok(index) => Some(*index),
        Err(message) => {
            result.issues.push(SceneEnvironmentIssue {
                key: key.into(),
                locator: locator.into(),
                message: message.clone(),
            });
            None
        }
    }
}

#[derive(Clone)]
struct UndergroundAreas {
    level_id: ObjectId,
    elevation: f32,
    elevation_index: i32,
    underground: MultiPolygon<f64>,
    rooms: MultiPolygon<f64>,
    walls: MultiPolygon<f64>,
    sides: MultiPolygon<f64>,
    upper: MultiPolygon<f64>,
}

fn ground_meshes(
    home: &Home,
    margin: f32,
    texture: Option<(usize, crate::SceneTextureTransform)>,
    background_rectangle: Option<(Vec2, Vec2)>,
    terrain_coverage: Option<&MultiPolygon<f64>>,
    terrain_replaces_ground: bool,
) -> Vec<SceneEnvironmentMesh> {
    let mut removed = MultiPolygon(Vec::new());
    if let Some((minimum, maximum)) = background_rectangle {
        union_area(&mut removed, rectangle_polygon(minimum, maximum));
    }
    if let Some(coverage) = terrain_coverage {
        removed = removed.union(coverage);
    }
    // Valid terrain owns its whole evaluated coverage, including display
    // excavation holes. Flat ground remains only in no-data areas, and the
    // legacy basement shelves/side walls stay disabled so excavate pads are
    // the single source of terrain cutouts.
    let mut levels = Vec::<UndergroundAreas>::new();
    let mut level_indices = BTreeMap::<ObjectId, usize>::new();
    for room in home.rooms.iter().filter(|_| !terrain_replaces_ground) {
        let level = room
            .level_id
            .as_ref()
            .and_then(|id| home.levels.iter().find(|level| &level.id == id));
        if !room.floor_visible || level.is_some_and(|level| !level.viewable) {
            continue;
        }
        let Some(room_polygon) = plan_polygon(&room.points) else {
            continue;
        };
        if level.is_none()
            || level.is_some_and(|level| level.elevation <= 0.0 && level.visible && level.viewable)
        {
            union_area(&mut removed, room_polygon.clone());
        }
        if let Some(level) = level.filter(|level| level.elevation < 0.0) {
            let index = underground_level_index(&mut levels, &mut level_indices, level);
            union_area(&mut levels[index].underground, room_polygon.clone());
            if level.visible {
                union_area(&mut levels[index].rooms, room_polygon);
            }
        }
    }
    if !terrain_replaces_ground {
        add_underground_furniture(home, &home.furniture, &mut levels, &mut level_indices);
    }
    for wall in home.walls.iter().filter(|_| !terrain_replaces_ground) {
        let Some(level) = wall
            .level_id
            .as_ref()
            .and_then(|id| home.levels.iter().find(|level| &level.id == id))
            .filter(|level| level.viewable && level.elevation < 0.0)
        else {
            continue;
        };
        let Some(polygon) = plan_polygon(&wall_plan_polygon(home, wall)) else {
            continue;
        };
        let index = underground_level_index(&mut levels, &mut level_indices, level);
        union_area(&mut levels[index].walls, polygon);
    }
    for level in &mut levels {
        let closed = level
            .walls
            .0
            .iter()
            .map(|polygon| Polygon::new(polygon.exterior().clone(), Vec::new()))
            .collect::<Vec<_>>();
        for polygon in closed {
            union_area(&mut level.underground, polygon);
        }
    }
    levels.sort_by(|left, right| {
        right
            .elevation
            .total_cmp(&left.elevation)
            .then_with(|| left.elevation_index.cmp(&right.elevation_index))
            .then_with(|| left.level_id.as_str().cmp(right.level_id.as_str()))
    });
    for index in 0..levels.len() {
        let area_at_start = levels[index].underground.clone();
        let mut area = area_at_start.clone();
        levels[index].sides = area_at_start.clone();
        let lower_exteriors = levels
            .iter()
            .filter(|other| other.elevation < levels[index].elevation)
            .flat_map(|other| {
                other
                    .underground
                    .0
                    .iter()
                    .map(|polygon| Polygon::new(polygon.exterior().clone(), Vec::new()))
            })
            .collect::<Vec<_>>();
        for polygon in lower_exteriors {
            area = area.difference(&MultiPolygon(vec![polygon.clone()]));
            union_area(&mut levels[index].sides, polygon);
        }
        for polygon in &area.0 {
            union_area(
                &mut removed,
                Polygon::new(polygon.exterior().clone(), Vec::new()),
            );
            for interior in polygon.interiors() {
                let covered = MultiPolygon(vec![Polygon::new(interior.clone(), Vec::new())])
                    .difference(&area_at_start);
                levels[index].upper = levels[index].upper.union(&covered);
            }
        }
        levels[index].underground = area;
    }
    for level in &mut levels {
        level.underground = level.underground.difference(&level.rooms);
    }

    let full_ground = MultiPolygon(vec![rectangle_polygon(
        Vec2::splat(JAVA_GROUND_ORIGIN_CM),
        Vec2::splat(JAVA_GROUND_MAX_CM),
    )]);
    let detailed_bounds = if let Some(site) = &home.site {
        plan_polygon(&site.corners()).unwrap()
    } else if let Some(bounds) = removed.bounding_rect() {
        let margin = f64::from(margin.max(1.0));
        let minimum = Vec2::new(
            (bounds.min().x - margin).max(f64::from(JAVA_GROUND_ORIGIN_CM)) as f32,
            (bounds.min().y - margin).max(f64::from(JAVA_GROUND_ORIGIN_CM)) as f32,
        );
        let maximum = Vec2::new(
            (bounds.max().x + margin).min(f64::from(JAVA_GROUND_MAX_CM)) as f32,
            (bounds.max().y + margin).min(f64::from(JAVA_GROUND_MAX_CM)) as f32,
        );
        rectangle_polygon(minimum, maximum)
    } else {
        rectangle_polygon(Vec2::splat(-margin.max(1.0)), Vec2::splat(margin.max(1.0)))
    };
    let detailed = MultiPolygon(vec![detailed_bounds]);
    let outside = full_ground.difference(&detailed);
    let ground = detailed.difference(&removed);
    let mut meshes = Vec::new();
    if !terrain_replaces_ground {
        if let Some(mesh) =
            horizontal_ground_mesh("environment:ground:outside", &outside, 0.0, home, texture)
        {
            meshes.push(mesh);
        }
    }
    if let Some(mesh) =
        horizontal_ground_mesh("environment:ground:level:0", &ground, 0.0, home, texture)
    {
        meshes.push(mesh);
    }
    let mut previous_elevation = 0.0;
    for level in levels {
        if let Some(mesh) = horizontal_ground_mesh(
            &format!("environment:ground:level:{}", level.level_id),
            &level.underground,
            level.elevation,
            home,
            texture,
        ) {
            meshes.push(mesh);
        }
        if previous_elevation > level.elevation {
            if let Some(mesh) = ground_side_mesh(
                &format!("environment:ground:sides:{}", level.level_id),
                &level.sides,
                level.elevation,
                previous_elevation,
                home,
                texture,
            ) {
                meshes.push(mesh);
            }
            if let Some(mesh) = horizontal_ground_mesh(
                &format!("environment:ground:upper:{}", level.level_id),
                &level.upper,
                previous_elevation,
                home,
                texture,
            ) {
                meshes.push(mesh);
            }
        }
        previous_elevation = level.elevation;
    }
    meshes
}

fn underground_level_index(
    levels: &mut Vec<UndergroundAreas>,
    indices: &mut BTreeMap<ObjectId, usize>,
    level: &Level,
) -> usize {
    if let Some(index) = indices.get(&level.id) {
        return *index;
    }
    let index = levels.len();
    levels.push(UndergroundAreas {
        level_id: level.id.clone(),
        elevation: level.elevation,
        elevation_index: level.elevation_index,
        underground: MultiPolygon(Vec::new()),
        rooms: MultiPolygon(Vec::new()),
        walls: MultiPolygon(Vec::new()),
        sides: MultiPolygon(Vec::new()),
        upper: MultiPolygon(Vec::new()),
    });
    indices.insert(level.id.clone(), index);
    index
}

fn add_underground_furniture(
    home: &Home,
    furniture: &[HomePieceOfFurniture],
    levels: &mut Vec<UndergroundAreas>,
    indices: &mut BTreeMap<ObjectId, usize>,
) {
    for piece in furniture {
        let Some(level) = piece
            .level_id
            .as_ref()
            .and_then(|id| home.levels.iter().find(|level| &level.id == id))
        else {
            continue;
        };
        let ground_elevation = level.elevation + piece.elevation;
        if !piece.visible || !level.viewable || level.elevation >= 0.0 || ground_elevation >= 0.0 {
            continue;
        }
        if matches!(piece.kind, FurnitureKind::Group) {
            add_underground_furniture(home, &piece.children, levels, indices);
            continue;
        }
        let area = piece
            .staircase_cut_out_shape
            .as_deref()
            .and_then(|shape| staircase_cutout_polygons(piece, shape))
            .or_else(|| {
                plan_polygon(&furniture_plan_points(piece))
                    .map(|polygon| MultiPolygon(vec![polygon]))
            });
        if let Some(area) = area {
            let index = underground_level_index(levels, indices, level);
            levels[index].underground = levels[index].underground.union(&area);
        }
    }
}

fn plan_polygon(points: &[Vec2]) -> Option<Polygon<f64>> {
    if points.len() < 3 {
        return None;
    }
    let mut coordinates = points
        .iter()
        .map(|point| Coord {
            x: f64::from(point.x),
            y: f64::from(point.y),
        })
        .collect::<Vec<_>>();
    if coordinates.first() != coordinates.last() {
        coordinates.push(coordinates[0]);
    }
    Some(Polygon::new(LineString::new(coordinates), Vec::new()))
}

fn rectangle_polygon(minimum: Vec2, maximum: Vec2) -> Polygon<f64> {
    plan_polygon(&[
        minimum,
        Vec2::new(minimum.x, maximum.y),
        maximum,
        Vec2::new(maximum.x, minimum.y),
    ])
    .expect("a rectangle has four points")
}

fn union_area(area: &mut MultiPolygon<f64>, polygon: Polygon<f64>) {
    *area = area.union(&MultiPolygon(vec![polygon]));
}

fn ground_uv(point: Vec2, texture: Option<(usize, crate::SceneTextureTransform)>) -> Vec2 {
    let source = Vec2::new(
        point.x - JAVA_GROUND_ORIGIN_CM,
        JAVA_GROUND_ORIGIN_CM - point.y,
    );
    texture.map_or(Vec2::ZERO, |(_, transform)| transform.transform(source))
}

fn ground_side_uv(
    horizontal: f32,
    elevation: f32,
    texture: Option<(usize, crate::SceneTextureTransform)>,
) -> Vec2 {
    texture.map_or(Vec2::ZERO, |(_, transform)| {
        transform.transform(Vec2::new(horizontal, elevation))
    })
}

fn horizontal_ground_mesh(
    key: &str,
    area: &MultiPolygon<f64>,
    elevation: f32,
    home: &Home,
    texture: Option<(usize, crate::SceneTextureTransform)>,
) -> Option<SceneEnvironmentMesh> {
    let mut vertices = Vec::new();
    let mut indices = Vec::new();
    for polygon in &area.0 {
        let mut points = Vec::<Vec2>::new();
        let mut holes = Vec::new();
        for (ring_index, ring) in std::iter::once(polygon.exterior())
            .chain(polygon.interiors())
            .enumerate()
        {
            if ring_index > 0 {
                holes.push(points.len());
            }
            let mut ring_points = ring
                .0
                .iter()
                .map(|coordinate| Vec2::new(coordinate.x as f32, coordinate.y as f32))
                .collect::<Vec<_>>();
            if ring_points.first() == ring_points.last() {
                ring_points.pop();
            }
            points.extend(ring_points);
        }
        let coordinates = points
            .iter()
            .flat_map(|point| [f64::from(point.x), f64::from(point.y)])
            .collect::<Vec<_>>();
        let Ok(raw_indices) = earcutr::earcut(&coordinates, &holes, 2) else {
            continue;
        };
        let offset = vertices.len() as u32;
        vertices.extend(points.iter().map(|point| SceneEnvironmentVertex {
            position_or_direction: Vec3::new(point.x, elevation + JAVA_GROUND_Y_CM, point.y),
            normal: Vec3::Y,
            texture_coordinate: ground_uv(*point, texture),
            color_rgb: None,
        }));
        for triangle in raw_indices.chunks_exact(3) {
            let a = points[triangle[0]];
            let b = points[triangle[1]];
            let c = points[triangle[2]];
            if (b - a).perp_dot(c - a) > 0.0 {
                indices.extend([
                    offset + triangle[0] as u32,
                    offset + triangle[2] as u32,
                    offset + triangle[1] as u32,
                ]);
            } else {
                indices.extend([
                    offset + triangle[0] as u32,
                    offset + triangle[1] as u32,
                    offset + triangle[2] as u32,
                ]);
            }
        }
    }
    (!indices.is_empty()).then(|| SceneEnvironmentMesh {
        key: key.into(),
        kind: SceneEnvironmentMeshKind::Ground,
        vertices,
        indices,
        color_rgb: texture.map_or_else(|| packed_rgb(home.environment.ground_color), |_| Vec3::ONE),
        texture_index: texture.map(|(index, _)| index),
        camera_centered: false,
        material: None,
        lighting_enabled: true,
    })
}

fn ground_side_mesh(
    key: &str,
    area: &MultiPolygon<f64>,
    bottom: f32,
    top: f32,
    home: &Home,
    texture: Option<(usize, crate::SceneTextureTransform)>,
) -> Option<SceneEnvironmentMesh> {
    let mut vertices = Vec::new();
    let mut indices = Vec::new();
    for polygon in &area.0 {
        for ring in std::iter::once(polygon.exterior()).chain(polygon.interiors()) {
            let points = ring
                .0
                .iter()
                .map(|coordinate| Vec2::new(coordinate.x as f32, coordinate.y as f32))
                .collect::<Vec<_>>();
            for pair in points.windows(2) {
                let start = pair[0];
                let end = pair[1];
                if start.distance_squared(end) <= f32::EPSILON {
                    continue;
                }
                let edge = end - start;
                let distance = edge.length();
                let normal = Vec3::new(edge.y, 0.0, -edge.x).normalize_or_zero();
                let offset = vertices.len() as u32;
                vertices.extend([
                    SceneEnvironmentVertex {
                        position_or_direction: Vec3::new(
                            start.x,
                            bottom + JAVA_GROUND_Y_CM,
                            start.y,
                        ),
                        normal,
                        texture_coordinate: ground_side_uv(start.x, bottom, texture),
                        color_rgb: None,
                    },
                    SceneEnvironmentVertex {
                        position_or_direction: Vec3::new(end.x, bottom + JAVA_GROUND_Y_CM, end.y),
                        normal,
                        texture_coordinate: ground_side_uv(start.x - distance, bottom, texture),
                        color_rgb: None,
                    },
                    SceneEnvironmentVertex {
                        position_or_direction: Vec3::new(end.x, top + JAVA_GROUND_Y_CM, end.y),
                        normal,
                        texture_coordinate: ground_side_uv(start.x - distance, top, texture),
                        color_rgb: None,
                    },
                    SceneEnvironmentVertex {
                        position_or_direction: Vec3::new(start.x, top + JAVA_GROUND_Y_CM, start.y),
                        normal,
                        texture_coordinate: ground_side_uv(start.x, top, texture),
                        color_rgb: None,
                    },
                ]);
                indices.extend([
                    offset,
                    offset + 1,
                    offset + 2,
                    offset,
                    offset + 2,
                    offset + 3,
                ]);
            }
        }
    }
    (!indices.is_empty()).then(|| SceneEnvironmentMesh {
        key: key.into(),
        kind: SceneEnvironmentMeshKind::Ground,
        vertices,
        indices,
        color_rgb: texture.map_or_else(|| packed_rgb(home.environment.ground_color), |_| Vec3::ONE),
        texture_index: texture.map(|(index, _)| index),
        camera_centered: false,
        material: None,
        lighting_enabled: true,
    })
}

fn mesh_plan_rectangle(mesh: &SceneEnvironmentMesh) -> Option<(Vec2, Vec2)> {
    let mut minimum = Vec2::splat(f32::INFINITY);
    let mut maximum = Vec2::splat(f32::NEG_INFINITY);
    for vertex in &mesh.vertices {
        let point = Vec2::new(
            vertex.position_or_direction.x,
            vertex.position_or_direction.z,
        );
        minimum = minimum.min(point);
        maximum = maximum.max(point);
    }
    (minimum.is_finite() && maximum.is_finite()).then_some((minimum, maximum))
}

fn horizon_ground_mesh(
    home: &Home,
    texture: Option<(usize, crate::SceneTextureTransform)>,
) -> SceneEnvironmentMesh {
    let points = [
        Vec3::new(-1.0, -0.01, -1.0),
        Vec3::new(-1.0, -0.01, 1.0),
        Vec3::new(1.0, -0.01, 1.0),
        Vec3::new(1.0, -0.01, -1.0),
        Vec3::new(-1.0, -0.1, -1.0),
        Vec3::new(-1.0, -0.1, 1.0),
        Vec3::new(1.0, -0.1, 1.0),
        Vec3::new(1.0, -0.1, -1.0),
    ];
    SceneEnvironmentMesh {
        key: "environment:horizon-ground".into(),
        kind: SceneEnvironmentMeshKind::HorizonGround,
        vertices: points
            .into_iter()
            .map(|point| SceneEnvironmentVertex {
                position_or_direction: point,
                normal: Vec3::Y,
                texture_coordinate: Vec2::new(point.x * 1.0e5, point.z * 1.0e5),
                color_rgb: None,
            })
            .collect(),
        indices: vec![0, 1, 2, 0, 2, 3, 4, 5, 6, 4, 6, 7],
        color_rgb: texture.map_or_else(|| packed_rgb(home.environment.ground_color), |_| Vec3::ONE),
        texture_index: texture.map(|(index, _)| index),
        camera_centered: true,
        material: None,
        lighting_enabled: true,
    }
}

fn bottom_sky_mesh(divisions: usize) -> SceneEnvironmentMesh {
    let bands = divisions / 4;
    let mut vertices = Vec::with_capacity(divisions * divisions);
    let mut indices = Vec::with_capacity(divisions * bands * 6);
    for index in 0..divisions {
        let alpha = index as f32 * std::f32::consts::TAU / divisions as f32;
        let next_alpha = (index + 1) as f32 * std::f32::consts::TAU / divisions as f32;
        for band in 0..bands {
            let beta = band as f32 * std::f32::consts::TAU / divisions as f32;
            let next_beta = -((band + 1) as f32) * std::f32::consts::TAU / divisions as f32;
            let y = if band == 0 { -0.01 } else { -beta.sin() };
            let next_y = next_beta.sin();
            let directions = [
                (
                    Vec3::new(alpha.cos() * beta.cos(), y, alpha.sin() * beta.cos()),
                    y,
                ),
                (
                    Vec3::new(
                        alpha.cos() * next_beta.cos(),
                        next_y,
                        alpha.sin() * next_beta.cos(),
                    ),
                    next_y,
                ),
                (
                    Vec3::new(
                        next_alpha.cos() * next_beta.cos(),
                        next_y,
                        next_alpha.sin() * next_beta.cos(),
                    ),
                    next_y,
                ),
                (
                    Vec3::new(
                        next_alpha.cos() * beta.cos(),
                        y,
                        next_alpha.sin() * beta.cos(),
                    ),
                    y,
                ),
            ];
            let offset = vertices.len() as u32;
            vertices.extend(directions.into_iter().map(|(direction, vertex_y)| {
                SceneEnvironmentVertex {
                    position_or_direction: direction,
                    normal: -direction.normalize_or_zero(),
                    texture_coordinate: Vec2::ZERO,
                    color_rgb: Some(Vec3::splat(0.9 + vertex_y * 0.5)),
                }
            }));
            indices.extend([
                offset,
                offset + 1,
                offset + 2,
                offset,
                offset + 2,
                offset + 3,
            ]);
        }
    }
    SceneEnvironmentMesh {
        key: "environment:below-ground-sky".into(),
        kind: SceneEnvironmentMeshKind::BelowGroundSky,
        vertices,
        indices,
        color_rgb: Vec3::ONE,
        texture_index: None,
        camera_centered: true,
        material: None,
        lighting_enabled: false,
    }
}

fn sky_mesh(home: &Home, texture_index: Option<usize>, divisions: usize) -> SceneEnvironmentMesh {
    let bands = divisions / 4;
    let mut vertices = Vec::with_capacity(divisions * bands * 4);
    let mut indices = Vec::with_capacity(divisions * bands * 6);
    let x_offset = home
        .environment
        .sky_texture
        .as_ref()
        .map_or(0.0, |texture| texture.x_offset);
    for i in 0..divisions {
        let alpha = i as f32 * std::f32::consts::TAU / divisions as f32;
        let next_alpha = (i + 1) as f32 * std::f32::consts::TAU / divisions as f32;
        for j in 0..bands {
            let beta = j as f32 * std::f32::consts::TAU / divisions as f32;
            let next_beta = (j + 1) as f32 * std::f32::consts::TAU / divisions as f32;
            let y = if j == 0 { -0.01 } else { beta.sin() };
            let directions = [
                Vec3::new(alpha.cos() * beta.cos(), y, alpha.sin() * beta.cos()),
                Vec3::new(
                    next_alpha.cos() * beta.cos(),
                    y,
                    next_alpha.sin() * beta.cos(),
                ),
                Vec3::new(
                    next_alpha.cos() * next_beta.cos(),
                    next_beta.sin(),
                    next_alpha.sin() * next_beta.cos(),
                ),
                Vec3::new(
                    alpha.cos() * next_beta.cos(),
                    next_beta.sin(),
                    alpha.sin() * next_beta.cos(),
                ),
            ];
            let u0 = i as f32 / divisions as f32 - x_offset;
            let u1 = (i + 1) as f32 / divisions as f32 - x_offset;
            let v0 = j as f32 / bands as f32;
            let v1 = (j + 1) as f32 / bands as f32;
            let coordinates = [
                Vec2::new(u0, v0),
                Vec2::new(u1, v0),
                Vec2::new(u1, v1),
                Vec2::new(u0, v1),
            ];
            let base = vertices.len() as u32;
            vertices.extend(directions.into_iter().zip(coordinates).map(
                |(direction, texture_coordinate)| SceneEnvironmentVertex {
                    position_or_direction: direction,
                    normal: -direction.normalize_or_zero(),
                    texture_coordinate,
                    color_rgb: None,
                },
            ));
            indices.extend([base, base + 1, base + 2, base, base + 2, base + 3]);
        }
    }
    SceneEnvironmentMesh {
        key: "environment:sky".into(),
        kind: SceneEnvironmentMeshKind::Sky,
        vertices,
        indices,
        color_rgb: texture_index
            .map_or_else(|| packed_rgb(home.environment.sky_color), |_| Vec3::ONE),
        texture_index,
        camera_centered: true,
        material: None,
        lighting_enabled: false,
    }
}

fn selected_ground_background(home: &Home) -> Option<&BackgroundImage> {
    if home.levels.is_empty() {
        return home.background_image.as_ref().filter(|image| image.visible);
    }
    home.levels.iter().rev().find_map(|level| {
        (level.elevation == 0.0 && level.visible && level.viewable)
            .then(|| {
                level
                    .background_image
                    .as_ref()
                    .filter(|image| image.visible)
            })
            .flatten()
    })
}

fn background_image_mesh(
    background: &BackgroundImage,
    texture: &SceneModelTexture,
    texture_index: usize,
) -> Option<SceneEnvironmentMesh> {
    let calibration_distance = Vec2::new(
        background.scale_distance_x_end - background.scale_distance_x_start,
        background.scale_distance_y_end - background.scale_distance_y_start,
    )
    .length();
    let scale = background.scale_distance / calibration_distance;
    if !scale.is_finite() || scale <= 0.0 {
        return None;
    }
    let width = scale * texture.width as f32;
    let height = scale * texture.height as f32;
    let minimum = Vec2::new(-background.x_origin, -background.y_origin);
    let maximum = minimum + Vec2::new(width, height);
    let vertices = vec![
        environment_vertex(minimum.x, minimum.y, Vec2::new(0.0, 1.0)),
        environment_vertex(minimum.x, maximum.y, Vec2::new(0.0, 0.0)),
        environment_vertex(maximum.x, maximum.y, Vec2::new(1.0, 0.0)),
        environment_vertex(maximum.x, minimum.y, Vec2::new(1.0, 1.0)),
    ];
    Some(SceneEnvironmentMesh {
        key: "environment:background-image-ground".into(),
        kind: SceneEnvironmentMeshKind::BackgroundImageGround,
        vertices,
        indices: vec![0, 1, 2, 0, 2, 3],
        color_rgb: Vec3::ONE,
        texture_index: Some(texture_index),
        camera_centered: false,
        material: None,
        lighting_enabled: true,
    })
}

fn environment_vertex(x: f32, z: f32, texture_coordinate: Vec2) -> SceneEnvironmentVertex {
    SceneEnvironmentVertex {
        position_or_direction: Vec3::new(x, JAVA_BACKGROUND_IMAGE_Y_CM, z),
        normal: Vec3::Y,
        texture_coordinate,
        color_rgb: None,
    }
}

fn packed_rgb(color: u32) -> Vec3 {
    Vec3::new(
        ((color >> 16) & 0xff) as f32 / 255.0,
        ((color >> 8) & 0xff) as f32 / 255.0,
        (color & 0xff) as f32 / 255.0,
    )
}

struct EnvironmentHash(u64);

impl Default for EnvironmentHash {
    fn default() -> Self {
        Self(0xcbf2_9ce4_8422_2325)
    }
}

impl EnvironmentHash {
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

    fn option_usize(&mut self, value: Option<usize>) {
        self.byte(u8::from(value.is_some()));
        if let Some(value) = value {
            self.usize(value);
        }
    }

    fn text(&mut self, value: &str) {
        self.usize(value.len());
        self.bytes(value.as_bytes());
    }
}
