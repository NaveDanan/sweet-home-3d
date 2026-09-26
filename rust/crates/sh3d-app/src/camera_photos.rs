//! Bounded sequential batch renderer for stored points of view.

use image::{ExtendedColorType, ImageEncoder, codecs::png::PngEncoder};
use sh3d_command::Home3DCameraController;
use sh3d_core::{CameraKind, Home, ObjectId};
use sh3d_photo::{
    CancellationToken, PhotoCamera, PhotoError, PhotoRenderOptions, PhotoScene, PhotoSunSky,
    render_with_sun_sky,
};
use sh3d_scene::{SceneEnvironment3d, SceneFurnitureModels, SceneGraph, SceneSurfaceTextures};
use std::{
    fs,
    io::Cursor,
    path::{Path, PathBuf},
};

#[derive(Debug, thiserror::Error)]
pub enum CameraPhotosError {
    #[error("stored camera {0} is no longer available")]
    MissingCamera(ObjectId),
    #[error("couldn't recall stored camera: {0}")]
    Recall(#[from] sh3d_command::CameraControllerError),
    #[error("couldn't project the photo sun and sky: {0}")]
    SunSky(#[from] sh3d_photo::PhotoSunSkyError),
    #[error("couldn't render a stored-camera photo: {0}")]
    Render(#[from] PhotoError),
    #[error("couldn't encode a stored-camera photo: {0}")]
    Encode(#[from] image::ImageError),
    #[error("couldn't write {path}: {source}")]
    Write {
        path: PathBuf,
        source: std::io::Error,
    },
}

pub struct CameraPhotosRequest<'a> {
    pub home: &'a Home,
    pub camera_ids: &'a [ObjectId],
    pub furniture: &'a SceneFurnitureModels,
    pub surfaces: &'a SceneSurfaceTextures,
    pub environment: &'a SceneEnvironment3d,
    pub options: &'a PhotoRenderOptions,
    pub directory: &'a Path,
}

pub fn render_stored_camera_photos(
    request: CameraPhotosRequest<'_>,
    cancellation: &CancellationToken,
    mut progress: impl FnMut(f32),
) -> Result<Vec<PathBuf>, CameraPhotosError> {
    let mut snapshot = request.home.clone();
    let controller = Home3DCameraController::default();
    let total = request.camera_ids.len().max(1) as f32;
    let mut paths = Vec::with_capacity(request.camera_ids.len());
    for (index, camera_id) in request.camera_ids.iter().enumerate() {
        let camera_name = snapshot
            .stored_cameras
            .iter()
            .find(|camera| &camera.id == camera_id)
            .and_then(|camera| camera.name.clone())
            .ok_or_else(|| CameraPhotosError::MissingCamera(camera_id.clone()))?;
        controller.go_to_stored_camera(&mut snapshot, camera_id)?;
        let graph = SceneGraph::from_home(&snapshot);
        let scene = PhotoScene::from_projections(
            &graph,
            request.furniture,
            request.surfaces,
            request.environment,
        );
        let camera = PhotoCamera::from_scene(&graph);
        let home_camera = match snapshot.active_camera {
            CameraKind::Top => &snapshot.top_camera,
            CameraKind::Observer => &snapshot.observer_camera,
        };
        let sun_sky = PhotoSunSky::from_home_camera(&snapshot, home_camera)?;
        let image = render_with_sun_sky(
            &scene,
            &camera,
            &sun_sky,
            request.options,
            Some(cancellation),
            |update| progress((index as f32 + update.fraction) / total),
        )?;
        let path = unique_photo_path(request.directory, &camera_name, &paths);
        let mut encoded = Cursor::new(Vec::new());
        PngEncoder::new(&mut encoded).write_image(
            &image.rgba,
            image.width,
            image.height,
            ExtendedColorType::Rgba8,
        )?;
        fs::write(&path, encoded.into_inner()).map_err(|source| CameraPhotosError::Write {
            path: path.clone(),
            source,
        })?;
        paths.push(path);
        progress((index + 1) as f32 / total);
    }
    Ok(paths)
}

fn unique_photo_path(directory: &Path, name: &str, existing: &[PathBuf]) -> PathBuf {
    let stem = safe_file_stem(name);
    for suffix in 1_usize.. {
        let file_name = if suffix == 1 {
            format!("{stem}.png")
        } else {
            format!("{stem}-{suffix}.png")
        };
        let candidate = directory.join(file_name);
        if !candidate.exists() && !existing.contains(&candidate) {
            return candidate;
        }
    }
    unreachable!("the numeric photo suffix space is unbounded")
}

fn safe_file_stem(name: &str) -> String {
    let stem = name
        .trim()
        .chars()
        .map(|character| {
            if character.is_control()
                || matches!(
                    character,
                    '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*'
                )
            {
                '_'
            } else {
                character
            }
        })
        .collect::<String>();
    if stem.trim_matches([' ', '.']).is_empty() {
        "Point of view".to_owned()
    } else {
        stem.trim_matches([' ', '.']).to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sh3d_core::Camera;

    fn stored_camera(id: &str, name: &str, x: f32) -> Camera {
        let mut camera = Camera::top();
        camera.id = id.into();
        camera.name = Some(name.to_owned());
        camera.x = x;
        camera
    }

    #[test]
    fn renders_selected_cameras_in_order_with_safe_unique_names() {
        let mut home = Home::default();
        home.stored_cameras = vec![
            stored_camera("one", "Kitchen: view", 50.0),
            stored_camera("two", "Kitchen: view", 75.0),
        ];
        let options = PhotoRenderOptions {
            width: 10,
            height: 10,
            ..PhotoRenderOptions::default()
        };
        let directory = tempfile::tempdir().unwrap();
        let mut progress = Vec::new();
        let paths = render_stored_camera_photos(
            CameraPhotosRequest {
                home: &home,
                camera_ids: &[ObjectId::from("one"), ObjectId::from("two")],
                furniture: &SceneFurnitureModels::default(),
                surfaces: &SceneSurfaceTextures::default(),
                environment: &SceneEnvironment3d::default(),
                options: &options,
                directory: directory.path(),
            },
            &CancellationToken::default(),
            |value| progress.push(value),
        )
        .unwrap();
        assert_eq!(
            paths
                .iter()
                .map(|path| path.file_name().unwrap().to_string_lossy().into_owned())
                .collect::<Vec<_>>(),
            ["Kitchen_ view.png", "Kitchen_ view-2.png"]
        );
        assert!(
            paths
                .iter()
                .all(|path| fs::read(path).unwrap().starts_with(b"\x89PNG"))
        );
        assert_eq!(progress.last().copied(), Some(1.0));
        assert!(!home.modified);
    }

    #[test]
    fn missing_camera_is_reported_before_writing() {
        let directory = tempfile::tempdir().unwrap();
        let error = render_stored_camera_photos(
            CameraPhotosRequest {
                home: &Home::default(),
                camera_ids: &[ObjectId::from("missing")],
                furniture: &SceneFurnitureModels::default(),
                surfaces: &SceneSurfaceTextures::default(),
                environment: &SceneEnvironment3d::default(),
                options: &PhotoRenderOptions {
                    width: 10,
                    height: 10,
                    ..PhotoRenderOptions::default()
                },
                directory: directory.path(),
            },
            &CancellationToken::default(),
            |_| {},
        )
        .unwrap_err();
        assert!(matches!(error, CameraPhotosError::MissingCamera(_)));
        assert_eq!(fs::read_dir(directory.path()).unwrap().count(), 0);
    }
}
