//! Decode custom finish maps once per material, sharing pixels across surfaces.
use crate::texture::{content_hash64, decode_texture};
use crate::{ModelContentResolver, SceneMaterialSlot, SceneSurfaceTextures, SurfaceTextureOptions};
use sh3d_core::{
    Home, HomeObject, HomePieceOfFurniture, ObjectId,
    finishes::{self, Finish, Surface},
};
use std::{
    collections::{BTreeMap, VecDeque},
    sync::{Mutex, OnceLock},
};

// Slider changes revisit the same downloaded maps. Keep decoded variants bounded;
// the content digest also invalidates entries when a file changes in place.
type MapCache = VecDeque<(String, crate::SceneModelTexture)>;
static MAP_CACHE: OnceLock<Mutex<MapCache>> = OnceLock::new();
const CACHE_BYTES: usize = 128 * 1024 * 1024;

fn cached_map(key: &str) -> Option<crate::SceneModelTexture> {
    MAP_CACHE
        .get_or_init(|| Mutex::new(VecDeque::new()))
        .lock()
        .ok()?
        .iter()
        .find(|(k, _)| k == key)
        .map(|(_, t)| t.clone())
}

fn retain_map(key: String, texture: &crate::SceneModelTexture) {
    if texture.rgba.len() > CACHE_BYTES {
        return;
    }
    let Ok(mut cache) = MAP_CACHE.get_or_init(|| Mutex::new(VecDeque::new())).lock() else {
        return;
    };
    if cache.iter().any(|(k, _)| *k == key) {
        return;
    }
    while cache.iter().map(|(_, t)| t.rgba.len()).sum::<usize>() + texture.rgba.len() > CACHE_BYTES
    {
        cache.pop_front();
    }
    cache.push_back((key, texture.clone()));
}
#[derive(Clone, Debug, PartialEq)]
pub struct SceneFinishBinding {
    pub source_id: ObjectId,
    pub slot: Option<SceneMaterialSlot>,
    pub finish: Finish,
    pub normal: Option<usize>,
    pub roughness: Option<usize>,
    pub metallic: Option<usize>,
    pub ao: Option<usize>,
    pub height: Option<usize>,
}
pub(crate) fn project(
    home: &Home,
    resolver: &impl ModelContentResolver,
    options: &SurfaceTextureOptions,
    result: &mut SceneSurfaceTextures,
) {
    let mut cache = BTreeMap::new();
    fn object(
        object: &impl HomeObject,
        surface: Surface,
        slot: Option<SceneMaterialSlot>,
        texture: Option<&sh3d_core::HomeTexture>,
        resolver: &impl ModelContentResolver,
        options: &SurfaceTextureOptions,
        result: &mut SceneSurfaceTextures,
        cache: &mut BTreeMap<String, Option<usize>>,
    ) {
        let Some((finish, maps)) = finishes::read(object, surface) else {
            return;
        };
        // Legacy paint tools and older apps can replace a HomeTexture while
        // preserving unknown custom properties. Do not apply stale detail maps.
        if texture.is_none_or(|texture| maps.get("base") != Some(&texture.image)) {
            return;
        }
        let mut indices = BTreeMap::new();
        for map in ["normal", "roughness", "metallic", "ao", "height"] {
            let Some(locator) = maps.get(map) else {
                continue;
            };
            let adjustment = match map {
                "normal" => finish.relief,
                "height" if finish.mesh_depth_cm == 0.0 => finish.relief,
                "height" => 1.0,
                "roughness" => finish.glossiness,
                _ => 0.0,
            };
            let key = format!("{}:{map}:{adjustment}:{}", locator.0, finish.normal_opengl);
            let index = *cache.entry(key.clone()).or_insert_with(|| {
                let decoded = resolver.resolve_texture(&locator.0).and_then(|bytes| {
                    let hash = content_hash64(&bytes);
                    let cache_key = format!("{key}:{hash}:{:?}", options.decode);
                    if let Some(texture) = cached_map(&cache_key) {
                        return Ok(texture);
                    }
                    let mut texture = decode_texture(&locator.0, &bytes, hash, &options.decode)?;
                    for pixel in texture.rgba.chunks_exact_mut(4) {
                        if map == "normal" && (finish.relief != 1.0 || !finish.normal_opengl) {
                            let x = (pixel[0] as f32 / 127.5 - 1.0) * finish.relief;
                            let y = (pixel[1] as f32 / 127.5 - 1.0)
                                * finish.relief
                                * if finish.normal_opengl { 1.0 } else { -1.0 };
                            let z = (pixel[2] as f32 / 127.5 - 1.0).max(0.01);
                            let n = glam::Vec3::new(x, y, z).normalize();
                            for i in 0..3 {
                                pixel[i] = ((n[i] + 1.0) * 127.5).round() as u8;
                            }
                        } else if map == "roughness" {
                            let rough = (pixel[0] as f32 / 255.0 + 0.5 - finish.glossiness)
                                .clamp(0.04, 1.0);
                            pixel[0] = (rough * 255.0).round() as u8;
                            pixel[1] = pixel[0];
                            pixel[2] = pixel[0];
                        } else if map == "height"
                            && finish.mesh_depth_cm == 0.0
                            && finish.relief != 1.0
                        {
                            // Parallax reads R around a 0.5 reference plane, so
                            // relief scales the depth about that plane.
                            let depth = (pixel[0] as f32 / 255.0 - 0.5) * finish.relief + 0.5;
                            pixel[0] = (depth.clamp(0.0, 1.0) * 255.0).round() as u8;
                            pixel[1] = pixel[0];
                            pixel[2] = pixel[0];
                        }
                    }
                    texture.key = key.clone();
                    texture.source_hash = content_hash64(&texture.rgba);
                    retain_map(cache_key, &texture);
                    Ok(texture)
                });
                match decoded {
                    Ok(texture) => {
                        let index = result.textures.len();
                        result.textures.push(texture);
                        Some(index)
                    }
                    Err(message) => {
                        result.issues.push(crate::SceneSurfaceTextureIssue {
                            mesh_key: object.id().to_string(),
                            locator: locator.0.clone(),
                            message,
                        });
                        None
                    }
                }
            });
            indices.insert(map, index);
        }
        result.finishes.push(SceneFinishBinding {
            source_id: object.id().clone(),
            slot,
            finish,
            normal: indices.get("normal").copied().flatten(),
            roughness: indices.get("roughness").copied().flatten(),
            metallic: indices.get("metallic").copied().flatten(),
            ao: indices.get("ao").copied().flatten(),
            height: indices.get("height").copied().flatten(),
        });
    }
    for w in &home.walls {
        object(
            w,
            Surface::WallLeft,
            Some(SceneMaterialSlot::WallLeft),
            w.left_side_texture.as_ref(),
            resolver,
            options,
            result,
            &mut cache,
        );
        object(
            w,
            Surface::WallRight,
            Some(SceneMaterialSlot::WallRight),
            w.right_side_texture.as_ref(),
            resolver,
            options,
            result,
            &mut cache,
        );
    }
    for r in &home.rooms {
        object(
            r,
            Surface::Floor,
            Some(SceneMaterialSlot::RoomFloor),
            r.floor_texture.as_ref(),
            resolver,
            options,
            result,
            &mut cache,
        );
        object(
            r,
            Surface::Ceiling,
            Some(SceneMaterialSlot::RoomCeiling),
            r.ceiling_texture.as_ref(),
            resolver,
            options,
            result,
            &mut cache,
        );
    }
    fn pieces(
        items: &[HomePieceOfFurniture],
        resolver: &impl ModelContentResolver,
        options: &SurfaceTextureOptions,
        result: &mut SceneSurfaceTextures,
        cache: &mut BTreeMap<String, Option<usize>>,
    ) {
        for p in items {
            object(
                p,
                Surface::Furniture,
                None,
                p.texture.as_ref(),
                resolver,
                options,
                result,
                cache,
            );
            pieces(&p.children, resolver, options, result, cache);
        }
    }
    pieces(&home.furniture, resolver, options, result, &mut cache);
}
