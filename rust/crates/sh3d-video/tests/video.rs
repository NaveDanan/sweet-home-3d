use std::fs;
use std::path::Path;

use glam::{Vec3, Vec4};
use sh3d_core::{
    Camera, CameraKind, CameraLens, ContentProperty, FurnitureKind, Home, HomePieceOfFurniture,
};
use sh3d_import::ResourceMap;
use sh3d_io::read_home;
use sh3d_photo::{
    CancellationToken, PhotoQuality, PhotoRenderOptions, PhotoScene, PhotoSunSky, render,
};
use sh3d_render::RasterScene;
use sh3d_scene::{
    FurnitureModelOptions, ModelContentResolver, ResolvedModelContent, SceneEnvironment3d,
    SceneFurnitureModels, SceneGraph, SceneSurfaceTextures, project_furniture_models,
};
use sh3d_video::{
    HomeVideoExportOptions, JavaJpegWriteOptions, JdkImageIoConfig, JdkImageIoEncoder, MjpegFrame,
    MovieError, QuickTimeMode, QuickTimeOptions, VideoError, VideoExportOptions, VideoFrameCamera,
    VideoLightingMode, VideoPath, VideoPathError, VideoPathOptions, VideoQuality, VideoRenderPath,
    export_home_mjpeg_video, export_mjpeg_video, export_projected_home_mjpeg_video,
    interpolate_camera_path, mux_mjpeg_mov,
};

#[test]
fn interpolation_matches_videopanel_floor_counts_and_direct_angles() {
    let mut first = Camera::observer();
    first.x = 0.0;
    first.y = 0.0;
    first.z = 0.0;
    first.yaw = 0.0;
    first.pitch = 0.0;
    first.field_of_view = 1.0;
    first.time = 0;
    first.lens = CameraLens::Normal;
    let mut target = first.clone();
    target.x = 10.0;
    target.yaw = 0.05;
    target.pitch = -0.02;
    target.field_of_view = 1.02;
    target.time = 1_000_000;
    let path = interpolate_camera_path(
        &[first, target],
        VideoPathOptions {
            speed_meters_per_second: 1.0,
            frame_rate: 25,
            max_frames: 100,
        },
    )
    .unwrap();
    // max(10/4, .05/(PI/100), 1_000_000/345_600) truncates to 2.
    assert_eq!(path.frames.len(), 3);
    assert_eq!(path.frames[0].0.lens, CameraLens::Normal);
    assert_eq!(path.frames[1].0.x, 5.0);
    assert_eq!(path.frames[1].0.yaw, 0.025);
    assert_eq!(path.frames[1].0.time, 500_000);
    assert_eq!(path.frames[1].0.lens, CameraLens::Pinhole);
    assert_eq!(path.frames[2].0.x, 10.0);
    assert_eq!(path.duration_seconds(), 3.0 / 25.0);
    assert_eq!(path.semantic_hash64(), 1_573_266_917_968_597_717);
}

#[test]
fn a_shift_only_camera_path_interpolates_and_changes_render_identity() {
    let first = Camera::observer();
    let mut target = first.clone();
    target.set_projection_offset([0.125, -0.25]).unwrap();
    let options = VideoPathOptions {
        speed_meters_per_second: 1.0,
        frame_rate: 25,
        max_frames: 100,
    };
    let shifted = interpolate_camera_path(&[first.clone(), target.clone()], options).unwrap();
    assert!(shifted.frames.len() > 2);
    assert_eq!(shifted.frames[0].0.projection_offset(), [0.0; 2]);
    assert_eq!(shifted.frames.last().unwrap().photo_camera().projection_offset, target.projection_offset());
    for frames in shifted.frames.windows(2) {
        assert!(frames[1].0.projection_offset()[0] > frames[0].0.projection_offset()[0]);
        assert!(frames[1].0.projection_offset()[1] < frames[0].0.projection_offset()[1]);
        assert_eq!(frames[1].0.x, first.x);
        assert_eq!(frames[1].0.yaw, first.yaw);
    }
    let centered = interpolate_camera_path(&[first.clone(), first], options).unwrap();
    assert_ne!(shifted.semantic_hash64(), centered.semantic_hash64());
}

#[test]
fn subframe_segments_are_skipped_and_limits_fail_closed() {
    let mut first = Camera::observer();
    first.x = 0.0;
    first.y = 0.0;
    first.z = 0.0;
    first.yaw = 0.0;
    first.pitch = 0.0;
    first.time = 0;
    let mut tiny = first.clone();
    tiny.x = 1.0;
    let options = VideoPathOptions {
        speed_meters_per_second: 1.0,
        frame_rate: 25,
        max_frames: 10,
    };
    let path = interpolate_camera_path(&[first.clone(), tiny], options).unwrap();
    assert_eq!(path.frames.len(), 1);
    assert_eq!(
        interpolate_camera_path(&[], options),
        Err(VideoPathError::Empty)
    );
    let mut far = first.clone();
    far.x = 1_000.0;
    assert_eq!(
        interpolate_camera_path(
            &[first, far],
            VideoPathOptions {
                max_frames: 2,
                ..options
            }
        ),
        Err(VideoPathError::FrameLimit)
    );
}

#[test]
fn quicktime_mjpeg_atoms_are_self_contained_and_deterministic() {
    let frames = vec![
        MjpegFrame {
            jpeg: vec![0xff, 0xd8, 1, 2, 3, 0xff, 0xd9],
        },
        MjpegFrame {
            jpeg: vec![0xff, 0xd8, 4, 5, 0xff, 0xd9],
        },
    ];
    let movie = mux_mjpeg_mov(320, 240, 25, &frames, &QuickTimeOptions::default()).unwrap();
    assert_eq!(movie.frame_count, 2);
    assert_eq!(&movie.bytes[4..8], b"ftyp");
    assert!(movie.bytes.windows(4).any(|window| window == b"mdat"));
    assert!(movie.bytes.windows(4).any(|window| window == b"moov"));
    assert!(movie.bytes.windows(4).any(|window| window == b"jpeg"));
    assert!(movie.bytes.windows(4).any(|window| window == b"stco"));
    assert!(movie.bytes.windows(4).any(|window| window == b"stss"));
    assert_eq!(movie.semantic_hash64(), 15_866_631_763_792_388_234);

    let invalid = mux_mjpeg_mov(
        320,
        240,
        25,
        &[MjpegFrame { jpeg: vec![1, 2] }],
        &QuickTimeOptions::default(),
    );
    assert_eq!(invalid, Err(MovieError::InvalidJpeg { index: 0 }));

    let limited = mux_mjpeg_mov(
        320,
        240,
        25,
        &frames,
        &QuickTimeOptions {
            max_movie_bytes: 16,
            ..QuickTimeOptions::default()
        },
    );
    assert_eq!(limited, Err(MovieError::Limit("movie bytes")));
}

#[test]
fn jmf_mode_is_byte_identical_to_generated_java_oracle() {
    let oracle = include_bytes!("fixtures/jmf-two-frame.mov");
    let frames = [
        MjpegFrame {
            jpeg: oracle[606..1239].to_vec(),
        },
        MjpegFrame {
            jpeg: oracle[1239..1872].to_vec(),
        },
    ];
    let movie = mux_mjpeg_mov(
        2,
        2,
        25,
        &frames,
        &QuickTimeOptions {
            mode: QuickTimeMode::JavaMediaFramework,
            ..QuickTimeOptions::default()
        },
    )
    .unwrap();
    assert_eq!(movie.bytes, oracle);
    assert_eq!(movie.semantic_hash64(), 0x7279_96c0_22d0_c1f3);
    assert_eq!(&movie.bytes[4..8], b"moov");
    assert!(!movie.bytes.windows(4).any(|window| window == b"ftyp"));
    assert!(!movie.bytes.windows(4).any(|window| window == b"stss"));
    assert!(!movie.bytes.windows(4).any(|window| window == b"soun"));
    assert!(movie.bytes.windows(8).any(|window| window == b"mhlrvide"));
    assert!(movie.bytes.windows(8).any(|window| window == b"dhlralis"));
}

#[test]
fn jmf_variable_sizes_use_explicit_stsz_entries_and_legacy_timing() {
    let frames = [
        MjpegFrame {
            jpeg: vec![0xff, 0xd8, 1, 0xff, 0xd9],
        },
        MjpegFrame {
            jpeg: vec![0xff, 0xd8, 2, 3, 0xff, 0xd9],
        },
    ];
    let movie = mux_mjpeg_mov(
        320,
        240,
        30,
        &frames,
        &QuickTimeOptions {
            mode: QuickTimeMode::JavaMediaFramework,
            ..QuickTimeOptions::default()
        },
    )
    .unwrap();
    let stsz = atom_payload(&movie.bytes, b"stsz").unwrap();
    assert_eq!(u32::from_be_bytes(stsz[4..8].try_into().unwrap()), 0);
    assert_eq!(u32::from_be_bytes(stsz[8..12].try_into().unwrap()), 2);
    assert_eq!(u32::from_be_bytes(stsz[12..16].try_into().unwrap()), 5);
    assert_eq!(u32::from_be_bytes(stsz[16..20].try_into().unwrap()), 6);
    let stts = atom_payload(&movie.bytes, b"stts").unwrap();
    assert_eq!(u32::from_be_bytes(stts[8..12].try_into().unwrap()), 2);
    assert_eq!(u32::from_be_bytes(stts[12..16].try_into().unwrap()), 2_000);
}

#[test]
fn java_video_sources_and_mov_fixture_have_guarded_hashes() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../sweethome3d-code-r9047-trunk/SweetHome3D");
    for (relative, size, expected_hash) in [
        (
            "src/com/eteks/sweethome3d/swing/VideoPanel.java",
            87_249,
            0x5f55_64fe_7265_d229,
        ),
        (
            "src/com/eteks/sweethome3d/swing/JPEGImagesToVideo.java",
            7_857,
            0xabd4_b38b_3552_e3fb,
        ),
    ] {
        let bytes = fs::read(root.join(relative)).unwrap();
        assert_eq!(bytes.len(), size, "{relative}");
        assert_eq!(fnv64(&bytes), expected_hash, "{relative}");
    }
    let oracle = include_bytes!("fixtures/jmf-two-frame.mov");
    assert_eq!(fnv64(oracle), 0x7279_96c0_22d0_c1f3);
}

#[test]
fn photo_frames_encode_as_readable_jpeg_and_progress_to_a_mov() {
    let mut first = Camera::observer();
    first.x = 0.0;
    first.y = 0.0;
    first.z = 0.0;
    first.yaw = 0.0;
    first.pitch = 0.0;
    first.field_of_view = std::f32::consts::FRAC_PI_2;
    let mut second = first.clone();
    second.yaw = 0.1;
    let path = VideoPath {
        frames: vec![VideoFrameCamera(first), VideoFrameCamera(second)],
        frame_rate: 25,
    };
    let scene = PhotoScene {
        sky_color_rgb: Vec3::new(0.25, 0.5, 1.0),
        ..PhotoScene::default()
    };
    let options = VideoExportOptions {
        photo: PhotoRenderOptions {
            width: 16,
            height: 12,
            ..PhotoRenderOptions::default()
        },
        jpeg_quality: 90,
        quicktime: QuickTimeOptions::default(),
        ..VideoExportOptions::default()
    };
    let mut progress = Vec::new();
    let encoded =
        export_mjpeg_video(&scene, &path, &options, None, |value| progress.push(value)).unwrap();
    assert_eq!(encoded.frame_hashes.len(), 2);
    assert_eq!(encoded.movie.frame_count, 2);
    assert_eq!(progress.last().unwrap().fraction, 1.0);
    assert_eq!(progress.last().unwrap().completed_frames, 2);
    let samples = movie_samples(&encoded.movie.bytes);
    assert_eq!(samples.len(), 2);
    for sample in samples {
        let decoded = image::load_from_memory(sample).unwrap();
        assert_eq!((decoded.width(), decoded.height()), (16, 12));
    }

    assert_eq!(
        encoded.frame_hashes,
        [12_045_979_663_469_988_036, 12_045_979_663_469_988_036]
    );
    assert_eq!(encoded.movie.semantic_hash64(), 8_781_408_779_250_987_164);

    let cancellation = CancellationToken::default();
    cancellation.cancel();
    assert_eq!(
        export_mjpeg_video(&scene, &path, &options, Some(&cancellation), |_| {}),
        Err(VideoError::Cancelled)
    );
}

#[test]
fn jmf_video_export_automatically_uses_exact_java_imageio_frames() {
    let camera = Camera::observer();
    let path = VideoPath {
        frames: vec![VideoFrameCamera(camera)],
        frame_rate: 25,
    };
    let scene = PhotoScene {
        sky_color_rgb: Vec3::new(0.25, 0.5, 1.0),
        ..PhotoScene::default()
    };
    let options = VideoExportOptions {
        photo: PhotoRenderOptions {
            width: 8,
            height: 6,
            ..PhotoRenderOptions::default()
        },
        quicktime: QuickTimeOptions {
            mode: QuickTimeMode::JavaMediaFramework,
            ..QuickTimeOptions::default()
        },
        ..VideoExportOptions::default()
    };
    let photo = render(
        &scene,
        &path.frames[0].photo_camera(),
        &options.photo,
        None,
        |_| {},
    )
    .unwrap();
    let repository = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let encoder = JdkImageIoEncoder::launch(&JdkImageIoConfig::bundled(repository)).unwrap();
    let expected = encoder
        .encode_rgba(
            photo.width,
            photo.height,
            &photo.rgba,
            &JavaJpegWriteOptions::default(),
        )
        .unwrap();
    let encoded = export_mjpeg_video(&scene, &path, &options, None, |_| {}).unwrap();
    let mdat = atoms(&encoded.movie.bytes, 0, encoded.movie.bytes.len())
        .into_iter()
        .find(|atom| atom.kind == *b"mdat")
        .unwrap();
    assert_eq!(
        &encoded.movie.bytes[mdat.payload_start..mdat.end],
        expected.as_slice()
    );
    assert_eq!(encoded.frame_hashes, [fnv64(&expected)]);
}

#[test]
fn home_export_rebuilds_sunsky_per_frame_and_legacy_mode_preserves_bytes() {
    let mut home = Home::default();
    home.active_camera = CameraKind::Observer;
    home.compass.latitude = 51.4779_f32.to_radians();
    home.compass.longitude = 0.0;
    home.compass.time_zone = Some("UTC".into());
    let mut noon = home.observer_camera.clone();
    noon.time = 1_718_971_200_000;
    noon.yaw = 0.0;
    let mut midnight = noon.clone();
    midnight.time = 1_718_928_000_000;
    let path = VideoPath {
        frames: vec![VideoFrameCamera(noon), VideoFrameCamera(midnight)],
        frame_rate: 25,
    };
    let scene = PhotoScene {
        sky_color_rgb: Vec3::new(0.25, 0.5, 1.0),
        ..PhotoScene::default()
    };
    let video = VideoExportOptions {
        photo: PhotoRenderOptions {
            width: 16,
            height: 12,
            ..PhotoRenderOptions::default()
        },
        ..VideoExportOptions::default()
    };
    let legacy = export_mjpeg_video(&scene, &path, &video, None, |_| {}).unwrap();
    let compatible = export_home_mjpeg_video(
        &scene,
        &home,
        &path,
        &HomeVideoExportOptions {
            video: video.clone(),
            lighting: VideoLightingMode::LegacyStatic,
            quality: VideoQuality::PhotoLow,
        },
        None,
        |_| {},
    )
    .unwrap();
    assert_eq!(compatible.encoded, legacy);
    assert!(compatible.sun_sky_hashes.is_empty());

    let mut progress = Vec::new();
    let dynamic = export_home_mjpeg_video(
        &scene,
        &home,
        &path,
        &HomeVideoExportOptions {
            video,
            lighting: VideoLightingMode::CameraTimeSunSky,
            quality: VideoQuality::PhotoLow,
        },
        None,
        |value| progress.push(value),
    )
    .unwrap();
    let expected_light_hashes = path
        .frames
        .iter()
        .map(|frame| {
            PhotoSunSky::from_home_camera(&home, &frame.0)
                .unwrap()
                .semantic_hash64()
        })
        .collect::<Vec<_>>();
    assert_eq!(dynamic.sun_sky_hashes, expected_light_hashes);
    assert_ne!(dynamic.sun_sky_hashes[0], dynamic.sun_sky_hashes[1]);
    assert_ne!(
        dynamic.encoded.frame_hashes[0],
        dynamic.encoded.frame_hashes[1]
    );
    assert_eq!(
        dynamic.sun_sky_hashes,
        [363_890_800_026_183_791, 17_887_937_961_935_015_673]
    );
    assert_eq!(
        dynamic.encoded.frame_hashes,
        [7_483_802_996_147_984_047, 3_436_955_983_827_075_926]
    );
    assert_eq!(
        dynamic.encoded.movie.semantic_hash64(),
        8_139_639_633_135_581_873
    );
    assert_eq!(progress.last().unwrap().fraction, 1.0);
}

#[test]
fn four_java_quality_levels_select_the_expected_render_paths() {
    assert_eq!(
        VideoQuality::Fast.render_path(),
        VideoRenderPath::Raster {
            floor_furniture_shadows: false
        }
    );
    assert_eq!(
        VideoQuality::FastWithFloorShadows.render_path(),
        VideoRenderPath::Raster {
            floor_furniture_shadows: true
        }
    );
    assert_eq!(
        VideoQuality::PhotoLow.render_path(),
        VideoRenderPath::Photo(PhotoQuality::Low)
    );
    assert_eq!(
        VideoQuality::PhotoHigh.render_path(),
        VideoRenderPath::Photo(PhotoQuality::High)
    );
}

#[test]
fn floor_shadow_selection_matches_java_furniture_rules() {
    let mut home = Home::default();
    let mut included = HomePieceOfFurniture::new("included", "Included", 10.0, 8.0, 10.0);
    included.x = 0.0;
    let mut elevated = included.clone();
    elevated.id = "elevated".into();
    elevated.x = 100.0;
    elevated.elevation = 1.0;
    let mut door = included.clone();
    door.id = "door".into();
    door.x = 200.0;
    door.door_or_window = true;
    let mut light = included.clone();
    light.id = "light".into();
    light.x = 300.0;
    light.kind = FurnitureKind::Light(Default::default());
    let mut invisible = included.clone();
    invisible.id = "invisible".into();
    invisible.x = 400.0;
    invisible.visible = false;
    home.furniture = vec![included, elevated, door, light, invisible];

    let mut scene = RasterScene::default();
    assert!(scene.add_floor_furniture_shadows(&home, &SceneFurnitureModels::default()) > 0);
    assert!(scene.triangles.iter().all(|triangle| {
        triangle.vertices.iter().all(|vertex| {
            (-5.0..=5.0).contains(&vertex.position_world_cm.x) && vertex.position_world_cm.y == 0.49
        })
    }));
}

#[test]
fn raster_video_qualities_are_deterministic_and_floor_shadows_are_the_only_scene_delta() {
    let (home, graph, furniture, surfaces, environment, path) = projected_video_fixture();
    let base = RasterScene::from_scene_with_surface_textures_and_environment(
        &graph,
        &furniture,
        &surfaces,
        &environment,
    );
    let mut shadowed = base.clone();
    let added = shadowed.add_floor_furniture_shadows(&home, &furniture);
    assert!(added > 0);
    assert_eq!(&shadowed.triangles[..base.triangles.len()], &base.triangles);
    assert_eq!(shadowed.line_segments, base.line_segments);
    assert_eq!(shadowed.background_triangles, base.background_triangles);
    assert_eq!(shadowed.clear_color_override, base.clear_color_override);
    assert_eq!(shadowed.textures, base.textures);
    assert_eq!(shadowed.texture_bindings, base.texture_bindings);
    assert_eq!(shadowed.material_bindings, base.material_bindings);
    assert!(
        shadowed.triangles[base.triangles.len()..]
            .iter()
            .all(|triangle| triangle.color == Vec4::new(0.0, 0.0, 0.0, 0.3)
                && triangle
                    .vertices
                    .iter()
                    .all(|vertex| vertex.position_world_cm.y == 0.49))
    );

    let export = |quality| {
        let mut options = HomeVideoExportOptions {
            quality,
            ..HomeVideoExportOptions::default()
        };
        options.video.photo.width = 24;
        options.video.photo.height = 16;
        export_projected_home_mjpeg_video(
            &home,
            &graph,
            &furniture,
            &surfaces,
            &environment,
            &path,
            &options,
            None,
            |_| {},
        )
        .unwrap()
    };
    let fast_first = export(VideoQuality::Fast);
    let fast_second = export(VideoQuality::Fast);
    let shadow_first = export(VideoQuality::FastWithFloorShadows);
    let shadow_second = export(VideoQuality::FastWithFloorShadows);
    assert_eq!(fast_first, fast_second);
    assert_eq!(shadow_first, shadow_second);
    assert_ne!(
        fast_first.encoded.frame_hashes,
        shadow_first.encoded.frame_hashes
    );
    for movie in [
        &fast_first.encoded.movie.bytes,
        &shadow_first.encoded.movie.bytes,
    ] {
        let decoded = image::load_from_memory(movie_samples(movie)[0]).unwrap();
        assert_eq!((decoded.width(), decoded.height()), (24, 16));
    }
}

#[test]
fn projected_photo_qualities_preserve_the_existing_photo_bytes() {
    let (home, graph, furniture, surfaces, environment, path) = projected_video_fixture();
    let scene = PhotoScene::from_projections(&graph, &furniture, &surfaces, &environment);
    for (video_quality, photo_quality) in [
        (VideoQuality::PhotoLow, PhotoQuality::Low),
        (VideoQuality::PhotoHigh, PhotoQuality::High),
    ] {
        let mut options = HomeVideoExportOptions {
            quality: video_quality,
            ..HomeVideoExportOptions::default()
        };
        options.video.photo = PhotoRenderOptions::for_quality(photo_quality);
        options.video.photo.width = 8;
        options.video.photo.height = 6;
        let expected =
            export_home_mjpeg_video(&scene, &home, &path, &options, None, |_| {}).unwrap();
        let actual = export_projected_home_mjpeg_video(
            &home,
            &graph,
            &furniture,
            &surfaces,
            &environment,
            &path,
            &options,
            None,
            |_| {},
        )
        .unwrap();
        assert_eq!(actual, expected);
    }
}

#[test]
fn r9047_videopanel_and_jmf_source_fragments_are_the_oracle() {
    let repository = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let source = fs::read_to_string(repository.join(
        "sweethome3d-code-r9047-trunk/SweetHome3D/src/com/eteks/sweethome3d/swing/VideoPanel.java",
    ))
    .unwrap();
    for fragment in [
        "speed * 100f / frameRate",
        "Math.PI / 120 * 30 * speed / frameRate",
        "345600 / frameRate * 25",
        "(int)Math.max(moveCount",
        "pathCamera.setLens(Camera.Lens.PINHOLE)",
        "if (quality >= 2)",
        "quality == 2\n                ? AbstractPhotoRenderer.Quality.LOW\n                : AbstractPhotoRenderer.Quality.HIGH",
        "frameGenerator = new Image3DGenerator",
        "quality == 1",
        "getOffScreenImage(\n            2 * this.image.getWidth(), 2 * this.image.getHeight())",
        "Image.SCALE_SMOOTH",
        "ImageIO.write(frame, \"JPEG\", outputStream)",
        "Buffer.FLAG_KEY_FRAME",
    ] {
        assert!(source.contains(fragment), "{fragment}");
    }
    let photo_renderer = fs::read_to_string(repository.join(
        "sweethome3d-code-r9047-trunk/SweetHome3D/src/com/eteks/sweethome3d/j3d/PhotoRenderer.java",
    ))
    .unwrap();
    assert!(photo_renderer.contains(
        "getSunDirection(compass, Camera.convertTimeToTimeZone(camera.getTime(), compass.getTimeZone()))"
    ));
}

#[test]
fn immutable_real_project_camera_path_is_read_only_and_repeatable() {
    let path = Path::new(r"C:\Users\naved\OneDrive\Documents\our-new-home-v2.sh3d");
    if !path.exists() {
        return;
    }
    let before = fs::metadata(path).unwrap().len();
    let loaded = read_home(fs::File::open(path).unwrap()).unwrap();
    let first = VideoPath::from_home(&loaded.home, 1_000_000);
    let second = VideoPath::from_home(&loaded.home, 1_000_000);
    assert_eq!(first, second);
    match first {
        Ok(path) => {
            assert!(!path.frames.is_empty());
            assert_eq!(path.semantic_hash64(), 7_479_548_335_092_228_299);
        }
        Err(VideoPathError::Empty) => {
            assert!(loaded.home.environment.camera_path.is_empty());
        }
        Err(error) => panic!("real path failed: {error}"),
    }
    assert_eq!(fs::metadata(path).unwrap().len(), before);
}

#[test]
fn immutable_real_project_frames_have_repeatable_sunsky_and_jpeg_hashes() {
    let fixture = Path::new(r"C:\Users\naved\OneDrive\Documents\our-new-home-v2.sh3d");
    if !fixture.exists() {
        return;
    }
    let before = fs::metadata(fixture).unwrap().len();
    let loaded = read_home(fs::File::open(fixture).unwrap()).unwrap();
    let source_path = VideoPath::from_home(&loaded.home, 1_000_000).unwrap();
    let selected = VideoPath {
        frames: vec![
            source_path.frames[0].clone(),
            source_path.frames[source_path.frames.len() - 1].clone(),
        ],
        frame_rate: source_path.frame_rate,
    };
    let export = || {
        export_home_mjpeg_video(
            &PhotoScene::default(),
            &loaded.home,
            &selected,
            &HomeVideoExportOptions {
                video: VideoExportOptions {
                    photo: PhotoRenderOptions {
                        width: 8,
                        height: 6,
                        ..PhotoRenderOptions::default()
                    },
                    ..VideoExportOptions::default()
                },
                lighting: VideoLightingMode::CameraTimeSunSky,
                quality: VideoQuality::PhotoLow,
            },
            None,
            |_| {},
        )
        .unwrap()
    };
    let result = export();
    // The fixture is a user-edited home whose camera path and time change, so
    // pin repeatability rather than absolute sun/sky, frame and movie hashes.
    let repeated = export();
    assert_eq!(result.sun_sky_hashes.len(), 2);
    assert_eq!(result.sun_sky_hashes, repeated.sun_sky_hashes);
    assert_eq!(result.encoded.frame_hashes.len(), 2);
    assert_eq!(result.encoded.frame_hashes, repeated.encoded.frame_hashes);
    assert_eq!(
        result.encoded.movie.semantic_hash64(),
        repeated.encoded.movie.semantic_hash64()
    );
    assert_eq!(fs::metadata(fixture).unwrap().len(), before);
}

struct InlineModelResolver;

impl ModelContentResolver for InlineModelResolver {
    fn resolve_model(&self, locator: &str) -> Result<ResolvedModelContent, String> {
        let bytes = b"\
v -0.03 0 -0.03\n\
v 0.03 0 -0.03\n\
v 0 0 0.03\n\
v -0.5 1 -0.5\n\
v 0.5 1 -0.5\n\
v 0.5 1 0.5\n\
v -0.5 1 0.5\n\
f 1 2 3\n\
f 4 5 6 7\n"
            .to_vec();
        Ok(ResolvedModelContent::new(
            locator,
            bytes.clone(),
            ResourceMap::default(),
            bytes.len() as u64,
        ))
    }
}

fn projected_video_fixture() -> (
    Home,
    SceneGraph,
    SceneFurnitureModels,
    SceneSurfaceTextures,
    SceneEnvironment3d,
    VideoPath,
) {
    let mut home = Home::default();
    home.active_camera = CameraKind::Observer;
    let mut camera = Camera::observer();
    camera.x = 0.0;
    camera.y = -180.0;
    camera.z = 90.0;
    camera.yaw = 0.0;
    camera.pitch = 0.35;
    camera.field_of_view = 1.0;
    home.observer_camera = camera.clone();
    let mut piece = HomePieceOfFurniture::new("cube", "Cube", 80.0, 80.0, 60.0);
    piece.model = Some(ContentProperty("cube.obj".to_owned()));
    home.furniture.push(piece);
    let graph = SceneGraph::from_home(&home);
    let furniture = project_furniture_models(
        &home,
        &InlineModelResolver,
        &FurnitureModelOptions::default(),
    );
    assert!(furniture.issues.is_empty(), "{:?}", furniture.issues);
    let path = VideoPath {
        frames: vec![VideoFrameCamera(camera)],
        frame_rate: 25,
    };
    (
        home,
        graph,
        furniture,
        SceneSurfaceTextures::default(),
        SceneEnvironment3d::default(),
        path,
    )
}

fn movie_samples(movie: &[u8]) -> Vec<&[u8]> {
    let top_level = atoms(movie, 0, movie.len());
    let mdat = top_level.iter().find(|atom| atom.kind == *b"mdat").unwrap();
    let moov = top_level.iter().find(|atom| atom.kind == *b"moov").unwrap();
    let stbl = descend(movie, *moov, &[*b"trak", *b"mdia", *b"minf", *b"stbl"]);
    let sample_sizes = full_atom_u32_table(movie, stbl, *b"stsz", 4);
    let chunk_offsets = full_atom_u32_table(movie, stbl, *b"stco", 0);
    assert_eq!(sample_sizes.len(), chunk_offsets.len());
    chunk_offsets
        .into_iter()
        .zip(sample_sizes)
        .map(|(offset, size)| {
            let start = offset as usize;
            let end = start + size as usize;
            assert!(start >= mdat.payload_start && end <= mdat.end);
            &movie[start..end]
        })
        .collect()
}

#[derive(Clone, Copy)]
struct Atom {
    kind: [u8; 4],
    payload_start: usize,
    end: usize,
}

fn atoms(bytes: &[u8], start: usize, end: usize) -> Vec<Atom> {
    let mut output = Vec::new();
    let mut cursor = start;
    while cursor < end {
        let size = read_u32(bytes, cursor) as usize;
        assert!(size >= 8 && cursor + size <= end);
        output.push(Atom {
            kind: bytes[cursor + 4..cursor + 8].try_into().unwrap(),
            payload_start: cursor + 8,
            end: cursor + size,
        });
        cursor += size;
    }
    assert_eq!(cursor, end);
    output
}

fn descend(bytes: &[u8], mut parent: Atom, path: &[[u8; 4]]) -> Atom {
    for kind in path {
        parent = atoms(bytes, parent.payload_start, parent.end)
            .into_iter()
            .find(|atom| atom.kind == *kind)
            .unwrap();
    }
    parent
}

fn full_atom_u32_table(bytes: &[u8], parent: Atom, kind: [u8; 4], skip: usize) -> Vec<u32> {
    let atom = atoms(bytes, parent.payload_start, parent.end)
        .into_iter()
        .find(|atom| atom.kind == kind)
        .unwrap();
    let start = atom.payload_start + 4 + skip;
    let count = read_u32(bytes, start) as usize;
    (0..count)
        .map(|index| read_u32(bytes, start + 4 + index * 4))
        .collect()
}

fn read_u32(bytes: &[u8], offset: usize) -> u32 {
    u32::from_be_bytes(bytes[offset..offset + 4].try_into().unwrap())
}

fn atom_payload<'a>(bytes: &'a [u8], kind: &[u8; 4]) -> Option<&'a [u8]> {
    let moov = atoms(bytes, 0, bytes.len())
        .into_iter()
        .find(|atom| atom.kind == *b"moov")?;
    let stbl = descend(bytes, moov, &[*b"trak", *b"mdia", *b"minf", *b"stbl"]);
    let atom = atoms(bytes, stbl.payload_start, stbl.end)
        .into_iter()
        .find(|atom| atom.kind == *kind)?;
    Some(&bytes[atom.payload_start..atom.end])
}

fn fnv64(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ u64::from(*byte)).wrapping_mul(0x0000_0100_0000_01b3)
    })
}
