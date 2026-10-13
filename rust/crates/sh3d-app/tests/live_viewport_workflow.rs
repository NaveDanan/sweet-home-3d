use glam::{Mat4, Quat, Vec2, Vec3};
use sh3d_app::live_viewport::{LiveViewportFrame, LiveViewportStatus, LiveViewportWorkflow};
use sh3d_command::{TopCameraController, wheel_zoom_delta};
use sh3d_core::{
    DoorOrWindowData, DrawingMode, FurnitureKind, Home, HomePieceOfFurniture, LightData,
    LightSource, ObjectId, Room, ShelfUnitData, Wall,
};
use sh3d_photo::PhotoSunSky;
use sh3d_platform::WindowRect;
use sh3d_render::{
    RasterCullFace, RasterScene, RasterTexture, RasterTextureBinding, RasterTriangle, RasterVertex,
    raster_group_id,
};
use sh3d_scene::{
    FurnitureSceneState, ModelCullFace, ModelPrimitive, SceneCamera, SceneCameraKind,
    SceneFurnitureModelInstance, SceneFurnitureModels, SceneGraph, SceneLightScope,
    SceneModelAsset, SceneModelBounds, SceneModelMaterial, SceneModelMeshPart, SceneModelVertex,
    SceneNode, SceneNodeKind,
};
use sh3d_unreal::live_ipc::{
    CameraFeedback, CameraSequence, EnvironmentResource, LiveCameraKind, MaterialBinding,
    SceneInteractionState, SceneObject, SceneObjectGroup, SceneObjectStateBatch,
    SceneObjectStateUpdate, TextureVisualAsset, ViewportQuality, VisualAsset,
};
use sh3d_unreal_smoke_viewer::{FakePeerEvent, FakeUnrealPeer};
use std::{collections::BTreeSet, sync::Arc, time::Duration};

fn architecture_wall(id: &str, x_start: f32, y_start: f32, x_end: f32, y_end: f32) -> Wall {
    Wall {
        id: id.into(),
        properties: Default::default(),
        x_start,
        y_start,
        x_end,
        y_end,
        thickness: 10.0,
        height: Some(250.0),
        height_at_end: None,
        arc_extent: None,
        level_id: None,
        wall_at_start_id: None,
        wall_at_end_id: None,
        left_side_color: Some(0xaaaaaa),
        left_side_texture: None,
        left_side_shininess: 0.0,
        left_side_baseboard: None,
        right_side_color: Some(0xaaaaaa),
        right_side_texture: None,
        right_side_shininess: 0.0,
        right_side_baseboard: None,
        symmetric: true,
        pattern: None,
        top_color: Some(0xaaaaaa),
    }
}

fn architecture_room(id: &str, points: Vec<Vec2>) -> Room {
    Room {
        id: id.into(),
        properties: Default::default(),
        points,
        name: None,
        name_x_offset: 0.0,
        name_y_offset: 0.0,
        name_style: None,
        name_angle: 0.0,
        area_visible: false,
        area_x_offset: 0.0,
        area_y_offset: 0.0,
        area_style: None,
        area_angle: 0.0,
        floor_visible: true,
        floor_color: Some(0xbbbbbb),
        floor_texture: None,
        floor_shininess: 0.0,
        ceiling_visible: true,
        ceiling_color: Some(0xcccccc),
        ceiling_texture: None,
        ceiling_shininess: 0.0,
        ceiling_flat: false,
        level_id: None,
    }
}

fn architecture_home() -> Home {
    let mut home = Home::default();
    home.walls
        .push(architecture_wall("wall-a", 0.0, 0.0, 100.0, 0.0));
    home.walls
        .push(architecture_wall("wall-b", 200.0, 0.0, 300.0, 0.0));
    home.rooms.push(architecture_room(
        "room-a",
        vec![
            Vec2::new(0.0, 20.0),
            Vec2::new(100.0, 20.0),
            Vec2::new(100.0, 100.0),
            Vec2::new(0.0, 100.0),
        ],
    ));
    home
}

fn architecture_home_with_opening() -> Home {
    let mut home = architecture_home();
    let mut opening = HomePieceOfFurniture::new("door-a", "Door", 30.0, 20.0, 200.0);
    opening.x = 50.0;
    opening.y = 0.0;
    opening.door_or_window = true;
    opening.kind = FurnitureKind::DoorOrWindow(DoorOrWindowData::default());
    home.furniture.push(opening);
    home
}

fn set_architecture_color(frame: &mut LiveViewportFrame, source_id: &str, color: [f32; 4]) {
    let group_id = raster_group_id(&ObjectId::from(source_id));
    let scene = Arc::make_mut(&mut frame.scene);
    for group in &scene.triangle_groups {
        if group.group != group_id {
            continue;
        }
        for triangle in
            &mut scene.triangles[group.first_triangle..group.first_triangle + group.triangle_count]
        {
            triangle.color = color.into();
        }
    }
}

fn set_one_architecture_appearance_color(
    frame: &mut LiveViewportFrame,
    source_id: &str,
    color: [f32; 4],
) {
    let group_id = raster_group_id(&ObjectId::from(source_id));
    let scene = Arc::make_mut(&mut frame.scene);
    let triangle_keys = scene
        .triangle_groups
        .iter()
        .filter(|group| group.group == group_id)
        .flat_map(|group| {
            scene.triangles[group.first_triangle..group.first_triangle + group.triangle_count]
                .iter()
                .map(|triangle| triangle.key)
        })
        .collect::<BTreeSet<_>>();
    let appearance_slot = scene
        .appearance_slot_bindings
        .iter()
        .find(|binding| triangle_keys.contains(&binding.triangle_key))
        .map(|binding| binding.appearance_slot)
        .expect("the architecture object has an appearance slot");
    let changed_triangle_keys = scene
        .appearance_slot_bindings
        .iter()
        .filter(|binding| {
            binding.appearance_slot == appearance_slot
                && triangle_keys.contains(&binding.triangle_key)
        })
        .map(|binding| binding.triangle_key)
        .collect::<BTreeSet<_>>();
    for triangle in &mut scene.triangles {
        if changed_triangle_keys.contains(&triangle.key) {
            triangle.color = color.into();
        }
    }
}

fn push_test_texture(frame: &mut LiveViewportFrame, key: &str, rgba: [u8; 4]) -> usize {
    let scene = Arc::make_mut(&mut frame.scene);
    let index = scene.textures.len();
    scene.textures.push(RasterTexture {
        key: key.to_owned(),
        width: 1,
        height: 1,
        rgba: rgba.to_vec(),
    });
    index
}

fn bind_architecture_texture(frame: &mut LiveViewportFrame, source_id: &str, texture_index: usize) {
    let group_id = raster_group_id(&ObjectId::from(source_id));
    let scene = Arc::make_mut(&mut frame.scene);
    let triangle_keys = scene
        .triangle_groups
        .iter()
        .filter(|group| group.group == group_id)
        .flat_map(|group| {
            scene.triangles[group.first_triangle..group.first_triangle + group.triangle_count]
                .iter()
                .map(|triangle| triangle.key)
        })
        .collect::<Vec<_>>();
    scene
        .texture_bindings
        .extend(
            triangle_keys
                .into_iter()
                .map(|triangle_key| RasterTextureBinding {
                    triangle_key,
                    texture_index,
                    texture_coordinates: [Vec2::ZERO, Vec2::X, Vec2::Y],
                }),
        );
}

fn set_furniture_opacity(frame: &mut LiveViewportFrame, opacity: f32) {
    let models = Arc::make_mut(&mut frame.furniture_models);
    Arc::make_mut(&mut models.assets)[0].materials[0].opacity = opacity;
    frame.scene = Arc::new(RasterScene::from_scene(&frame.graph, models));
}

fn representative_viewport_frame(home: &Home, generation: u64) -> LiveViewportFrame {
    let graph = Arc::new(SceneGraph::from_home(home));
    let mut scene = RasterScene::from_scene(&graph, &SceneFurnitureModels::default());
    if scene.triangles.is_empty() {
        scene.triangles.push(RasterTriangle {
            vertices: [
                RasterVertex {
                    position_world_cm: Vec3::ZERO,
                    normal_world: Vec3::Z,
                },
                RasterVertex {
                    position_world_cm: Vec3::X * 100.0,
                    normal_world: Vec3::Z,
                },
                RasterVertex {
                    position_world_cm: Vec3::Y * 100.0,
                    normal_world: Vec3::Z,
                },
            ],
            color: [0.8, 0.7, 0.6, 1.0].into(),
            key: generation,
            cull_face: RasterCullFace::Back,
        });
    }
    let furniture_models = Arc::new(SceneFurnitureModels::default());
    let furniture_state = Arc::new(FurnitureSceneState::project(
        home,
        &graph,
        &furniture_models,
        None,
        true,
    ));
    LiveViewportFrame {
        wall_view: Default::default(),
        scene_key: [generation; 7],
        scene: Arc::new(scene),
        graph,
        furniture_models,
        furniture_state,
        camera: SceneCamera::from_home(home),
        sun_sky: None,
        screen_bounds: WindowRect::new(0.0, 0.0, 640.0, 480.0),
        scale_factor: 1.0,
        visible: true,
        popup_bounds: Vec::new(),
    }
}

fn nested_furniture_home() -> Home {
    let chair = HomePieceOfFurniture::new("chair", "Chair", 40.0, 40.0, 80.0);
    let mut door = HomePieceOfFurniture::new("door", "Door", 90.0, 20.0, 210.0);
    door.kind = FurnitureKind::DoorOrWindow(DoorOrWindowData::default());
    let mut lamp = HomePieceOfFurniture::new("lamp", "Lamp", 30.0, 30.0, 120.0);
    lamp.kind = FurnitureKind::Light(LightData::default());
    let mut shelf = HomePieceOfFurniture::new("shelf", "Shelf", 100.0, 40.0, 180.0);
    shelf.kind = FurnitureKind::ShelfUnit(ShelfUnitData::default());
    let mut nested = HomePieceOfFurniture::new("nested", "Nested", 1.0, 1.0, 1.0);
    nested.kind = FurnitureKind::Group;
    nested.children.extend([door, lamp, shelf]);
    let mut outer = HomePieceOfFurniture::new("outer", "Outer", 1.0, 1.0, 1.0);
    outer.kind = FurnitureKind::Group;
    outer.children.extend([chair, nested]);
    let mut home = Home::default();
    home.furniture.push(outer);
    home
}

fn lamp_home(light_sources: Vec<LightSource>) -> Home {
    let mut lamp = HomePieceOfFurniture::new("lamp-1", "Lamp", 100.0, 40.0, 120.0);
    lamp.x = 150.0;
    lamp.y = 80.0;
    lamp.elevation = 30.0;
    lamp.kind = FurnitureKind::Light(LightData {
        power: 0.75,
        light_sources,
        light_source_material_names: Vec::new(),
    });
    let mut home = Home::default();
    home.environment.subpart_size_under_light = 100.0;
    home.furniture.push(lamp);
    home
}

fn test_light_source() -> LightSource {
    LightSource {
        x: 0.25,
        y: 0.5,
        z: 0.75,
        color: 0x40_80_C0,
        diameter: Some(0.25),
    }
}

fn set_light_box_scope(frame: &mut LiveViewportFrame, minimum: Vec3, maximum: Vec3) {
    fn visit(node: &mut SceneNode, minimum: Vec3, maximum: Vec3) -> bool {
        if node.key == "furniture-light:lamp-1:0" {
            let SceneNodeKind::Light(light) = &mut node.kind else {
                panic!("the stable light ID names a Light");
            };
            light.influencing_scope = SceneLightScope::Box {
                minimum_world_cm: minimum,
                maximum_world_cm: maximum,
            };
            return true;
        }
        node.children
            .iter_mut()
            .any(|child| visit(child, minimum, maximum))
    }

    let graph = Arc::make_mut(&mut frame.graph);
    assert!(visit(&mut graph.root, minimum, maximum));
}

fn furniture_frame(home: &Home, generation: u64, hovered: Option<&ObjectId>) -> LiveViewportFrame {
    let graph = Arc::new(SceneGraph::from_home(home));
    let projected_without_models = FurnitureSceneState::project(
        home,
        &graph,
        &SceneFurnitureModels::default(),
        hovered,
        true,
    );
    let mut models = one_chair_models(Vec3::ZERO, 0.0);
    let template = models.instances.remove(0);
    models.instances = projected_without_models
        .objects
        .iter()
        .enumerate()
        .map(|(index, object)| {
            let mut instance = template.clone();
            instance.source_id = object.id.clone();
            instance.placement = object.transform.matrix();
            instance.model_to_world = instance.placement;
            instance.world_bounds = SceneModelBounds {
                minimum: object.transform.translation_cm,
                maximum: object.transform.translation_cm + Vec3::splat(100.0 + index as f32),
            };
            instance
        })
        .collect();
    let furniture_models = Arc::new(models);
    let furniture_state = Arc::new(FurnitureSceneState::project(
        home,
        &graph,
        &furniture_models,
        hovered,
        true,
    ));
    let mut scene = RasterScene::from_scene(&graph, &furniture_models);
    scene.triangles.push(RasterTriangle {
        vertices: [
            RasterVertex {
                position_world_cm: Vec3::new(-200.0, 0.0, -200.0),
                normal_world: Vec3::Y,
            },
            RasterVertex {
                position_world_cm: Vec3::new(200.0, 0.0, -200.0),
                normal_world: Vec3::Y,
            },
            RasterVertex {
                position_world_cm: Vec3::new(0.0, 0.0, 200.0),
                normal_world: Vec3::Y,
            },
        ],
        color: [0.5, 0.5, 0.5, 1.0].into(),
        key: 0xA11C,
        cull_face: RasterCullFace::Back,
    });
    LiveViewportFrame {
        wall_view: Default::default(),
        scene_key: [generation; 7],
        scene: Arc::new(scene),
        graph,
        furniture_models,
        furniture_state,
        camera: SceneCamera::from_home(home),
        sun_sky: None,
        screen_bounds: WindowRect::new(0.0, 0.0, 640.0, 480.0),
        scale_factor: 1.0,
        visible: true,
        popup_bounds: Vec::new(),
    }
}

fn one_chair_models(translation: Vec3, yaw_radians: f32) -> SceneFurnitureModels {
    let bounds = SceneModelBounds {
        minimum: Vec3::ZERO,
        maximum: Vec3::ONE,
    };
    let asset = SceneModelAsset {
        key: "chair-asset".to_owned(),
        locator: "test://chair.obj".to_owned(),
        import_hash: 0xCAFE,
        bounds,
        materials: vec![SceneModelMaterial {
            optical_surface: None,
            name: "chair".to_owned(),
            ambient: [0.2; 3],
            diffuse: [0.7, 0.4, 0.2],
            specular: [0.1; 3],
            shininess: 16.0,
            roughness: 0.65,
            metallic: 0.0,
            opacity: 1.0,
            illumination_model: Some(2),
            thin_translucent: false,
            diffuse_texture: None,
            diffuse_texture_index: None,
            normal_texture_index: None,
            roughness_texture_index: None,
            metallic_texture_index: None,
            occlusion_texture_index: None,
            emissive_texture_index: None,
            emissive_color_linear: None,
            opacity_texture_index: None,
        }],
        parts: vec![SceneModelMeshPart {
            group_name: "chair".to_owned(),
            shape_name: "seat".to_owned(),
            material_slot: 0,
            primitive: ModelPrimitive::Triangles,
            vertices: vec![
                SceneModelVertex {
                    position: Vec3::ZERO,
                    normal: Some(Vec3::Z),
                    texture_coordinate: None,
                },
                SceneModelVertex {
                    position: Vec3::X,
                    normal: Some(Vec3::Z),
                    texture_coordinate: None,
                },
                SceneModelVertex {
                    position: Vec3::Y,
                    normal: Some(Vec3::Z),
                    texture_coordinate: None,
                },
            ],
            indices: vec![0, 1, 2],
            strip_lengths: Vec::new(),
            generated_texture_coordinates: false,
        }],
    };
    let placement = Mat4::from_scale_rotation_translation(
        Vec3::splat(100.0),
        Quat::from_rotation_y(yaw_radians),
        translation,
    );
    SceneFurnitureModels {
        assets: vec![asset].into(),
        instances: vec![SceneFurnitureModelInstance {
            source_id: ObjectId::from("chair-1"),
            locator: "test://chair.obj".to_owned(),
            asset_index: 0,
            normalization: Mat4::IDENTITY,
            placement,
            model_to_world: placement,
            world_bounds: SceneModelBounds {
                minimum: translation,
                maximum: translation + Vec3::splat(100.0),
            },
            cull_face: ModelCullFace::Back,
            mirrored: false,
            back_face_shown: false,
            model_flags: None,
            color_override: None,
            texture_override: None,
            texture_override_index: None,
            texture_override_mapping: None,
            piece_size_cm: Vec3::splat(100.0),
            shininess_override: None,
            material_overrides: Vec::new(),
            declared_model_size: None,
            resolved_model_size: 128,
            model_size_matches: None,
        }],
        ..SceneFurnitureModels::default()
    }
}

fn drive_until(
    stage: &str,
    workflow: &mut LiveViewportWorkflow,
    frame: &LiveViewportFrame,
    timeout: Duration,
    mut done: impl FnMut(&LiveViewportStatus) -> bool,
) -> LiveViewportStatus {
    let deadline = std::time::Instant::now() + timeout;
    loop {
        let status = workflow.update(frame.clone());
        if done(&status) {
            return status;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "Live 3D Viewport did not reach {stage}: {status:?}"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn complete_scene_reaches_the_live_viewport_after_protocol_negotiation() {
    let fake = FakeUnrealPeer::new();
    let mut workflow =
        LiveViewportWorkflow::with_live_peer(fake.adapter(), fake.take_live_scene_config());
    let home = Home::default();
    let first = representative_viewport_frame(&home, 1);

    drive_until(
        "live Complete Scene delivery",
        &mut workflow,
        &first,
        Duration::from_secs(5),
        |_| {
            let events = fake.events();
            events
                .iter()
                .any(|event| matches!(event, FakePeerEvent::ProtocolNegotiated { version: 1 }))
                && events.iter().any(|event| {
                    matches!(
                        event,
                        FakePeerEvent::CompleteSceneReceived {
                            model_generation: 1
                        }
                    )
                })
                && events.iter().any(|event| {
                    matches!(
                        event,
                        FakePeerEvent::MappedPayloadConsumed {
                            byte_length,
                            ..
                        } if *byte_length > 0
                    )
                })
        },
    );
    let pending = workflow.runtime_decision();
    assert_eq!(pending.desired_generation.0, 1);
    assert!(!pending.converged);
    assert!(
        pending
            .lagging
            .contains(&sh3d_unreal::live_runtime::LiveResource::Camera)
    );
    assert!(!pending.lagging.is_empty());

    fake.publish_health(true);
    fake.acknowledge_latest();
    let converged = drive_until(
        "live Model Generation acknowledgement",
        &mut workflow,
        &first,
        Duration::from_secs(5),
        LiveViewportStatus::is_converged,
    );
    assert!(converged.is_healthy());
    assert!(workflow.runtime_decision().lagging.is_empty());
}

#[test]
fn wall_view_toggles_are_viewport_state_without_geometry_or_model_generations() {
    let fake = FakeUnrealPeer::new();
    let mut workflow =
        LiveViewportWorkflow::with_live_peer(fake.adapter(), fake.take_live_scene_config());
    let mut frame = representative_viewport_frame(&architecture_home(), 1);
    drive_until(
        "wall view geometry",
        &mut workflow,
        &frame,
        Duration::from_secs(5),
        |_| local_scene_events(&fake).len() == 1,
    );
    fake.publish_health(true);
    fake.acknowledge_latest();
    drive_until(
        "wall view ready",
        &mut workflow,
        &frame,
        Duration::from_secs(5),
        LiveViewportStatus::is_converged,
    );
    let mappings = mapped_payload_count(&fake);
    let rebuilds = fake.renderer_diagnostics().full_scene_rebuilds;
    for walls in [vec!["wall-a", "wall-b"], vec!["wall-a"], vec![]] {
        let prior_events = fake.events().len();
        frame.wall_view.cut_walls = walls.into_iter().map(str::to_owned).collect();
        drive_until(
            "camera-only wall mode",
            &mut workflow,
            &frame,
            Duration::from_secs(5),
            |_| {
                fake.events().into_iter().skip(prior_events).any(|event| {
                    matches!(event,
                FakePeerEvent::ViewportStateReceived { model_generation:1,update }
                    if update.cut_walls == frame.wall_view.cut_walls)
                })
            },
        );
        assert_eq!(mapped_payload_count(&fake), mappings);
        assert_eq!(fake.renderer_diagnostics().full_scene_rebuilds, rebuilds);
        assert_eq!(local_scene_events(&fake).len(), 1);
        assert!(
            !fake
                .events()
                .iter()
                .any(|event| matches!(event, FakePeerEvent::GeometryUpdateReceived { .. }))
        );
    }
}

#[test]
fn complete_scene_snapshot_reference_matches_the_finalized_file() {
    let fake = FakeUnrealPeer::new();
    let mut workflow =
        LiveViewportWorkflow::with_live_peer(fake.adapter(), fake.take_live_scene_config());
    let home = Home::default();
    let frame = representative_viewport_frame(&home, 1);
    drive_until(
        "the immutable Complete Scene snapshot verification",
        &mut workflow,
        &frame,
        Duration::from_secs(5),
        |_| {
            fake.events().iter().any(|event| {
                matches!(
                    event,
                    FakePeerEvent::SnapshotReferenceVerified {
                        model_generation: 1,
                        ..
                    }
                )
            })
        },
    );

    let (manifest_length, referenced_sha256, actual_sha256) = fake
        .events()
        .into_iter()
        .find_map(|event| match event {
            FakePeerEvent::SnapshotReferenceVerified {
                model_generation: 1,
                manifest_length,
                referenced_sha256,
                actual_sha256,
            } => Some((manifest_length, referenced_sha256, actual_sha256)),
            _ => None,
        })
        .expect("the fake verified the immutable snapshot before applying Complete Scene");
    assert!(manifest_length > 0);
    assert_eq!(referenced_sha256, actual_sha256);
    assert!(
        !fake
            .events()
            .iter()
            .any(|event| matches!(event, FakePeerEvent::Failed))
    );
}

#[test]
fn renderer_ready_without_a_live_publication_or_stable_lights_is_rejected() {
    let fake = FakeUnrealPeer::new();
    let mut workflow =
        LiveViewportWorkflow::with_live_peer(fake.adapter(), fake.take_live_scene_config());
    let home = Home::default();
    let frame = representative_viewport_frame(&home, 1);
    drive_until(
        "the initial Complete Scene",
        &mut workflow,
        &frame,
        Duration::from_secs(5),
        |_| complete_scene_count(&fake, 1) == 1,
    );

    fake.publish_inconsistent_renderer_ready(5);
    let expected_rejection =
        "live scene rejected: Complete Scene declared five lights but applied zero stable lights";
    let status = drive_until(
        "the inconsistent renderer-ready report",
        &mut workflow,
        &frame,
        Duration::from_secs(5),
        |status| matches!(status, LiveViewportStatus::Failed(error) if error == expected_rejection),
    );
    assert!(fake.events().iter().any(|event| matches!(
        event,
        FakePeerEvent::InconsistentRendererReadyPublished {
            scene_message_light_count: 5
        }
    )));
    assert!(matches!(
        status,
        LiveViewportStatus::Failed(ref error) if error == expected_rejection
    ));
    assert!(!status.is_healthy());
    assert!(!status.is_converged());
}

#[test]
fn renderer_ready_with_a_live_publication_but_zero_stable_lights_is_masked() {
    let fake = FakeUnrealPeer::new();
    let mut workflow =
        LiveViewportWorkflow::with_live_peer(fake.adapter(), fake.take_live_scene_config());
    let home = Home::default();
    let frame = representative_viewport_frame(&home, 1);
    drive_until(
        "the initial Complete Scene",
        &mut workflow,
        &frame,
        Duration::from_secs(5),
        |_| complete_scene_count(&fake, 1) == 1,
    );

    fake.publish_incomplete_live_health();
    let status = drive_until(
        "the incomplete live renderer status",
        &mut workflow,
        &frame,
        Duration::from_secs(5),
        |status| {
            matches!(
                status,
                LiveViewportStatus::Running {
                    renderer: Some(renderer),
                    ..
                } if renderer.message == "live publication is missing stable lights"
            )
        },
    );
    let LiveViewportStatus::Running {
        renderer: Some(renderer),
        ..
    } = &status
    else {
        panic!("the incomplete live registry remains a running, unhealthy renderer");
    };
    assert!(!renderer.ready);
    assert_eq!(renderer.stable_light_count, 0);
    assert!(renderer.active_live_publication_generation().is_some());
    assert!(renderer.last_live_rejection.is_empty());
    assert!(!status.is_healthy());
    assert!(!status.is_converged());
}

#[test]
fn close_zoom_reaches_both_fallback_projection_and_unreal_camera_channel() {
    let fake = FakeUnrealPeer::new();
    let mut workflow =
        LiveViewportWorkflow::with_live_peer(fake.adapter(), fake.take_live_scene_config());
    let mut home = Home::default();
    let mut piece = HomePieceOfFurniture::new("p", "P", 4_000.0, 3_000.0, 250.0);
    piece.x = 150.0;
    piece.y = 100.0;
    home.furniture.push(piece);
    home.top_camera.x = 150.0;
    home.top_camera.y = -900.0;
    home.top_camera.z = 125.0;
    home.top_camera.yaw = 0.0;
    home.top_camera.pitch = 0.0;
    let mut frame = representative_viewport_frame(&home, 1);
    drive_until(
        "the live camera channel",
        &mut workflow,
        &frame,
        Duration::from_secs(5),
        |_| !camera_state_events(&fake).is_empty(),
    );

    let controller = TopCameraController::default();
    for _ in 0..1_000 {
        controller.move_camera(&mut home, wheel_zoom_delta(-1.0, false));
    }
    assert!((controller.distance_to_view_center(&home) - 20.0).abs() < 0.01);
    frame.camera = SceneCamera::from_home(&home);

    // WGPU and the CPU fallback consume this same projection. The orbit
    // center remains in front of the camera and beyond its near clip plane.
    let fallback_camera = sh3d_render::RasterCamera::from_scene_camera(&frame.camera);
    let view_center = fallback_camera
        .world_to_view
        .transform_point3(Vec3::new(150.0, 125.0, 100.0));
    assert!((view_center.z + 20.0).abs() < 0.01);
    assert!(-view_center.z > fallback_camera.near_clip_cm);
    assert!(fallback_camera.world_to_view.is_finite());

    drive_until(
        "the close camera position in Unreal",
        &mut workflow,
        &frame,
        Duration::from_secs(5),
        |_| {
            camera_state_events(&fake)
                .last()
                .is_some_and(|(_, camera)| camera.position_cm == [150.0, 80.0, 125.0])
        },
    );
}

#[test]
fn host_camera_delivery_keeps_up_with_sixty_hz_navigation() {
    let fake = FakeUnrealPeer::new();
    let mut workflow =
        LiveViewportWorkflow::with_live_peer(fake.adapter(), fake.take_live_scene_config());
    let mut frame = representative_viewport_frame(&Home::default(), 1);
    drive_until(
        "the live camera channel",
        &mut workflow,
        &frame,
        Duration::from_secs(5),
        |_| !camera_state_events(&fake).is_empty(),
    );
    let before = camera_state_events(&fake).len();
    for step in 1..=60 {
        frame.camera.transform.translation_cm.x = step as f32;
        workflow.update(frame.clone());
        std::thread::sleep(Duration::from_micros(16_667));
    }
    let delivered = camera_state_events(&fake).len() - before;
    assert!(
        delivered >= 55,
        "60 host camera frames delivered only {delivered} updates; navigation must not be capped at 20 Hz"
    );
}

#[test]
fn host_camera_state_is_coalesced_ordered_and_geometry_free() {
    let fake = FakeUnrealPeer::with_protocol_paused();
    let mut workflow =
        LiveViewportWorkflow::with_live_peer(fake.adapter(), fake.take_live_scene_config());
    let home = Home::default();
    let initial = representative_viewport_frame(&home, 1);

    drive_until(
        "the paused live peer",
        &mut workflow,
        &initial,
        Duration::from_secs(5),
        |_| {
            fake.events()
                .iter()
                .any(|event| matches!(event, FakePeerEvent::Started { .. }))
        },
    );

    let mut superseded = initial.clone();
    superseded.camera.transform.translation_cm = Vec3::new(10.0, 20.0, 30.0);
    workflow.update(superseded);

    let mut newest = initial.clone();
    newest.camera.kind = SceneCameraKind::Observer;
    newest.camera.transform.translation_cm = Vec3::new(11.0, 22.0, 33.0);
    newest.camera.transform.yaw_y_radians = 0.0;
    newest.camera.transform.pitch_x_radians = 0.0;
    newest.camera.transform.roll_z_radians = 0.0;
    newest.camera.field_of_view_radians = 70.0_f32.to_radians();
    newest.camera.time_epoch_millis = 1_725_000_123_456;
    newest.sun_sky = PhotoSunSky::from_home_camera(&home, &home.observer_camera).ok();
    workflow.update(newest.clone());

    fake.resume_protocol();
    drive_until(
        "the newest coalesced camera State Update",
        &mut workflow,
        &newest,
        Duration::from_secs(5),
        |_| {
            camera_state_events(&fake)
                .last()
                .is_some_and(|(_, camera)| camera.camera_sequence.0 == 3)
                && complete_scene_count(&fake, 1) == 1
        },
    );

    let first_camera_events = camera_state_events(&fake);
    let (model_generation, first_camera) = first_camera_events.last().unwrap();
    assert_eq!(*model_generation, 1);
    assert_eq!(first_camera.camera_sequence.0, 3);
    assert_eq!(first_camera.position_cm, [11.0, 33.0, 22.0]);
    assert_eq!(first_camera.forward, [0.0, -1.0, 0.0]);
    assert_eq!(first_camera.up, [0.0, 0.0, 1.0]);
    assert_eq!(first_camera.horizontal_field_of_view_degrees, 70.0);
    assert_eq!(first_camera.time_epoch_millis, 1_725_000_123_456);
    let expected_sun = newest.sun_sky.as_ref().unwrap();
    let received_sun = first_camera.sun.as_ref().unwrap();
    assert_eq!(
        received_sun.direction,
        [
            expected_sun.sun_direction_world.x,
            expected_sun.sun_direction_world.z,
            expected_sun.sun_direction_world.y,
        ]
    );
    assert_eq!(
        received_sun.color_linear,
        expected_sun.sun_color_rgb.to_array()
    );
    assert_eq!(received_sun.daylight, expected_sun.daylight);

    let mapped_payloads = mapped_payload_count(&fake);
    let diagnostics_before = fake.renderer_diagnostics();
    let mut later = newest.clone();
    later.camera.transform.translation_cm = Vec3::new(44.0, 55.0, 66.0);
    drive_until(
        "the next ordered camera State Update",
        &mut workflow,
        &later,
        Duration::from_secs(5),
        |_| {
            camera_state_events(&fake)
                .last()
                .is_some_and(|(_, camera)| camera.camera_sequence.0 == 4)
        },
    );
    let camera_events = camera_state_events(&fake);
    let later_camera = &camera_events.last().unwrap().1;
    assert_eq!(later_camera.camera_sequence.0, 4);
    assert_eq!(later_camera.position_cm, [44.0, 66.0, 55.0]);
    assert_eq!(mapped_payload_count(&fake), mapped_payloads);
    assert_eq!(complete_scene_count(&fake, 1), 1);
    let diagnostics_after = fake.renderer_diagnostics();
    assert_eq!(
        diagnostics_after.light_resource_creates,
        diagnostics_before.light_resource_creates
    );
    assert_eq!(
        diagnostics_after.light_resource_updates,
        diagnostics_before.light_resource_updates
    );
    assert_eq!(
        diagnostics_after.environment_resource_updates,
        diagnostics_before.environment_resource_updates
    );
    assert_eq!(
        diagnostics_after.static_environment_rebuilds,
        diagnostics_before.static_environment_rebuilds
    );
    assert!(!fake.events().iter().any(|event| matches!(
        event,
        FakePeerEvent::LightStateUpdateReceived { .. }
            | FakePeerEvent::EnvironmentStateUpdateReceived { .. }
    )));
}

#[test]
fn embedded_camera_feedback_is_rejected_but_diagnostic_feedback_is_explicit() {
    let home = Home::default();
    let frame = representative_viewport_frame(&home, 1);
    let feedback = CameraFeedback {
        feedback_sequence: CameraSequence(1),
        source_camera_sequence: CameraSequence(1),
        camera_kind: LiveCameraKind::Observer,
        position_cm: [101.0, 303.0, 202.0],
        forward: [0.0, -1.0, 0.0],
        up: [0.0, 0.0, 1.0],
        horizontal_field_of_view_degrees: 64.0,
    };

    let embedded_fake = FakeUnrealPeer::new();
    let mut embedded = LiveViewportWorkflow::with_live_peer(
        embedded_fake.adapter(),
        embedded_fake.take_live_scene_config(),
    );
    drive_until(
        "the embedded camera State Update",
        &mut embedded,
        &frame,
        Duration::from_secs(5),
        |_| !camera_state_events(&embedded_fake).is_empty(),
    );
    embedded_fake.publish_camera_feedback(feedback.clone());
    drive_until(
        "the rejected embedded camera feedback",
        &mut embedded,
        &frame,
        Duration::from_secs(5),
        |_| camera_feedback_publish_count(&embedded_fake) == 1,
    );
    for _ in 0..3 {
        embedded.update(frame.clone());
    }
    assert!(embedded.take_camera_feedback().is_none());

    let diagnostic_fake = FakeUnrealPeer::new();
    let mut diagnostic = LiveViewportWorkflow::with_live_peer(
        diagnostic_fake.adapter(),
        diagnostic_fake.take_diagnostic_live_scene_config(),
    );
    drive_until(
        "the diagnostic camera State Update",
        &mut diagnostic,
        &frame,
        Duration::from_secs(5),
        |_| !camera_state_events(&diagnostic_fake).is_empty(),
    );
    diagnostic_fake.publish_camera_feedback(feedback);
    let received = drive_until_camera_feedback(&mut diagnostic, &frame, Duration::from_secs(5));
    assert_eq!(received.sequence, 1);
    assert_eq!(received.source_sequence, 1);
    assert_eq!(received.position_cm, [101.0, 303.0, 202.0]);
    assert_eq!(received.horizontal_field_of_view_degrees, 64.0);
}

#[test]
fn one_light_is_created_without_rebuilding_scene_resources() {
    let fake = FakeUnrealPeer::new();
    let mut workflow =
        LiveViewportWorkflow::with_live_peer(fake.adapter(), fake.take_live_scene_config());
    let initial_home = lamp_home(Vec::new());
    let initial = furniture_frame(&initial_home, 1, None);
    drive_until(
        "the initial light registry",
        &mut workflow,
        &initial,
        Duration::from_secs(5),
        |_| local_scene_events(&fake).len() == 1,
    );
    fake.publish_health(true);
    fake.acknowledge_latest();
    drive_until(
        "the usable initial light registry",
        &mut workflow,
        &initial,
        Duration::from_secs(5),
        LiveViewportStatus::is_converged,
    );
    let diagnostics_before = fake.renderer_diagnostics();
    let mappings_before = mapped_payload_count(&fake);

    let changed_home = lamp_home(vec![test_light_source()]);
    let changed = furniture_frame(&changed_home, 2, None);
    drive_until(
        "the created light State Update",
        &mut workflow,
        &changed,
        Duration::from_secs(5),
        |_| {
            fake.events().iter().any(|event| {
                matches!(
                    event,
                    FakePeerEvent::LightStateUpdateReceived {
                        model_generation: 2,
                        ..
                    }
                )
            })
        },
    );
    let (upserted_lights, deleted_light_ids, retained_light_ids) = fake
        .events()
        .into_iter()
        .find_map(|event| match event {
            FakePeerEvent::LightStateUpdateReceived {
                model_generation: 2,
                upserted_lights,
                deleted_light_ids,
                retained_light_ids,
            } => Some((upserted_lights, deleted_light_ids, retained_light_ids)),
            _ => None,
        })
        .expect("the created light was observed");
    assert_eq!(upserted_lights.len(), 1);
    assert_eq!(upserted_lights[0].light_id, "furniture-light:lamp-1:0");
    assert!(upserted_lights[0].visible);
    assert!(upserted_lights[0].intensity > 0.0);
    assert!(deleted_light_ids.is_empty());
    assert_eq!(retained_light_ids.len(), 5);
    assert_eq!(mapped_payload_count(&fake), mappings_before);
    let diagnostics_after = fake.renderer_diagnostics();
    assert_eq!(
        diagnostics_after.light_resource_creates,
        diagnostics_before.light_resource_creates + 1
    );
    assert_eq!(
        diagnostics_after.light_resource_updates,
        diagnostics_before.light_resource_updates
    );
    assert_eq!(
        diagnostics_after.light_resource_deletes,
        diagnostics_before.light_resource_deletes
    );
    assert_eq!(
        diagnostics_after.static_mesh_resource_builds,
        diagnostics_before.static_mesh_resource_builds
    );
    assert_eq!(
        diagnostics_after.ray_tracing_geometry_builds,
        diagnostics_before.ray_tracing_geometry_builds
    );
    assert_eq!(
        diagnostics_after.texture_resource_builds,
        diagnostics_before.texture_resource_builds
    );
    assert_eq!(
        diagnostics_after.material_instance_updates,
        diagnostics_before.material_instance_updates
    );
    assert_eq!(
        diagnostics_after.static_environment_rebuilds,
        diagnostics_before.static_environment_rebuilds
    );
    assert_eq!(
        diagnostics_after.full_scene_rebuilds,
        diagnostics_before.full_scene_rebuilds
    );
    assert_eq!(complete_scene_count(&fake, 2), 0);
    assert!(!fake.events().iter().any(|event| matches!(
        event,
        FakePeerEvent::GeometryUpdateReceived { .. }
            | FakePeerEvent::MaterialStateUpdateReceived { .. }
    )));
}

#[test]
fn one_light_parameter_change_updates_only_that_light() {
    let fake = FakeUnrealPeer::new();
    let mut workflow =
        LiveViewportWorkflow::with_live_peer(fake.adapter(), fake.take_live_scene_config());
    let initial_home = lamp_home(vec![test_light_source()]);
    let initial = furniture_frame(&initial_home, 1, None);
    drive_until(
        "the initial parameterized light",
        &mut workflow,
        &initial,
        Duration::from_secs(5),
        |_| local_scene_events(&fake).len() == 1,
    );
    fake.publish_health(true);
    fake.acknowledge_latest();
    drive_until(
        "the usable parameterized light",
        &mut workflow,
        &initial,
        Duration::from_secs(5),
        LiveViewportStatus::is_converged,
    );
    let diagnostics_before = fake.renderer_diagnostics();
    let mappings_before = mapped_payload_count(&fake);

    let mut source = test_light_source();
    source.x = 0.75;
    source.z = 0.25;
    source.color = 0xFF_80_40;
    source.diameter = Some(0.4);
    let mut changed_home = lamp_home(vec![source]);
    let FurnitureKind::Light(light) = &mut changed_home.furniture[0].kind else {
        panic!("the test lamp remains a light");
    };
    light.power = 0.25;
    let changed = furniture_frame(&changed_home, 2, None);
    drive_until(
        "the parameter-only light State Update",
        &mut workflow,
        &changed,
        Duration::from_secs(5),
        |_| {
            fake.events().iter().any(|event| {
                matches!(
                    event,
                    FakePeerEvent::LightStateUpdateReceived {
                        model_generation: 2,
                        ..
                    }
                )
            })
        },
    );
    let (upserted_lights, deleted_light_ids, retained_light_ids) = fake
        .events()
        .into_iter()
        .find_map(|event| match event {
            FakePeerEvent::LightStateUpdateReceived {
                model_generation: 2,
                upserted_lights,
                deleted_light_ids,
                retained_light_ids,
            } => Some((upserted_lights, deleted_light_ids, retained_light_ids)),
            _ => None,
        })
        .expect("the changed light was observed");
    assert_eq!(upserted_lights.len(), 1);
    assert_eq!(upserted_lights[0].light_id, "furniture-light:lamp-1:0");
    assert_eq!(upserted_lights[0].position_cm, Some([175.0, 80.0, 60.0]));
    assert_eq!(upserted_lights[0].source_radius_cm, Some(20.0));
    assert!(deleted_light_ids.is_empty());
    assert_eq!(retained_light_ids.len(), 5);
    assert_eq!(mapped_payload_count(&fake), mappings_before);
    let diagnostics_after = fake.renderer_diagnostics();
    assert_eq!(
        diagnostics_after.light_resource_updates,
        diagnostics_before.light_resource_updates + 1
    );
    assert_eq!(
        diagnostics_after.static_mesh_resource_builds,
        diagnostics_before.static_mesh_resource_builds
    );
    assert_eq!(
        diagnostics_after.material_instance_updates,
        diagnostics_before.material_instance_updates
    );
    assert_eq!(complete_scene_count(&fake, 2), 0);
    assert!(!fake.events().iter().any(|event| matches!(
        event,
        FakePeerEvent::GeometryUpdateReceived { .. }
            | FakePeerEvent::MaterialStateUpdateReceived { .. }
    )));
}

#[test]
fn box_scope_resize_updates_only_the_stable_light_range() {
    let fake = FakeUnrealPeer::new();
    let mut workflow =
        LiveViewportWorkflow::with_live_peer(fake.adapter(), fake.take_live_scene_config());
    let home = lamp_home(vec![test_light_source()]);
    let mut initial = furniture_frame(&home, 1, None);
    set_light_box_scope(&mut initial, Vec3::ZERO, Vec3::new(200.0, 240.0, 100.0));
    drive_until(
        "the initial box-scoped light",
        &mut workflow,
        &initial,
        Duration::from_secs(5),
        |_| local_scene_events(&fake).len() == 1,
    );
    let initial_light = fake
        .lights()
        .into_iter()
        .find(|light| light.light_id == "furniture-light:lamp-1:0")
        .expect("the box-scoped light is visible to the fake peer");
    assert_eq!(initial_light.source_radius_cm, Some(12.5));
    let initial_range = initial_light
        .attenuation_radius_cm
        .expect("the box scope resolves an attenuation range");
    fake.publish_health(true);
    fake.acknowledge_latest();
    drive_until(
        "the usable box-scoped light",
        &mut workflow,
        &initial,
        Duration::from_secs(5),
        LiveViewportStatus::is_converged,
    );
    let diagnostics_before = fake.renderer_diagnostics();
    let mappings_before = mapped_payload_count(&fake);

    let mut resized = initial.clone();
    resized.scene_key = [2; 7];
    set_light_box_scope(&mut resized, Vec3::ZERO, Vec3::new(400.0, 240.0, 100.0));
    drive_until(
        "the resized box-scope light State Update",
        &mut workflow,
        &resized,
        Duration::from_secs(5),
        |_| {
            fake.events().iter().any(|event| {
                matches!(
                    event,
                    FakePeerEvent::LightStateUpdateReceived {
                        model_generation: 2,
                        ..
                    }
                )
            })
        },
    );
    let (upserted_lights, deleted_light_ids, retained_light_ids) = fake
        .events()
        .into_iter()
        .find_map(|event| match event {
            FakePeerEvent::LightStateUpdateReceived {
                model_generation: 2,
                upserted_lights,
                deleted_light_ids,
                retained_light_ids,
            } => Some((upserted_lights, deleted_light_ids, retained_light_ids)),
            _ => None,
        })
        .expect("the resized light range was observed");
    assert_eq!(upserted_lights.len(), 1);
    assert_eq!(upserted_lights[0].light_id, initial_light.light_id);
    assert_eq!(upserted_lights[0].source_radius_cm, Some(12.5));
    assert!(upserted_lights[0].attenuation_radius_cm.unwrap() > initial_range);
    assert!(deleted_light_ids.is_empty());
    assert_eq!(retained_light_ids.len(), 5);
    assert_eq!(mapped_payload_count(&fake), mappings_before);
    assert_eq!(complete_scene_count(&fake, 2), 0);
    assert!(!fake.events().iter().any(|event| matches!(
        event,
        FakePeerEvent::GeometryUpdateReceived {
            model_generation: 2,
            ..
        } | FakePeerEvent::MaterialStateUpdateReceived {
            model_generation: 2,
            ..
        }
    )));
    let diagnostics_after = fake.renderer_diagnostics();
    assert_eq!(
        diagnostics_after.light_resource_updates,
        diagnostics_before.light_resource_updates + 1
    );
    assert_eq!(
        diagnostics_after.static_mesh_resource_builds,
        diagnostics_before.static_mesh_resource_builds
    );
    assert_eq!(
        diagnostics_after.material_instance_updates,
        diagnostics_before.material_instance_updates
    );
    fake.acknowledge_latest();
    drive_until(
        "the converged resized box-scoped light",
        &mut workflow,
        &resized,
        Duration::from_secs(5),
        LiveViewportStatus::is_converged,
    );
    let applied = fake
        .lights()
        .into_iter()
        .find(|light| light.light_id == initial_light.light_id)
        .expect("the fake peer retained the resized light");
    assert_eq!(
        applied.attenuation_radius_cm,
        upserted_lights[0].attenuation_radius_cm
    );
}

#[test]
fn one_light_visibility_change_follows_object_state_without_rebuilds() {
    let fake = FakeUnrealPeer::new();
    let mut workflow =
        LiveViewportWorkflow::with_live_peer(fake.adapter(), fake.take_live_scene_config());
    let initial_home = lamp_home(vec![test_light_source()]);
    let initial = furniture_frame(&initial_home, 1, None);
    drive_until(
        "the initially visible light",
        &mut workflow,
        &initial,
        Duration::from_secs(5),
        |_| local_scene_events(&fake).len() == 1,
    );
    fake.publish_health(true);
    fake.acknowledge_latest();
    drive_until(
        "the usable visible light",
        &mut workflow,
        &initial,
        Duration::from_secs(5),
        LiveViewportStatus::is_converged,
    );
    let diagnostics_before = fake.renderer_diagnostics();

    let mut hidden_home = lamp_home(vec![test_light_source()]);
    hidden_home.furniture[0].visible = false;
    let hidden = furniture_frame(&hidden_home, 2, None);
    drive_until(
        "the lamp visibility object State Update",
        &mut workflow,
        &hidden,
        Duration::from_secs(5),
        |_| {
            fake.events().iter().any(|event| {
                matches!(
                    event,
                    FakePeerEvent::SceneObjectStateBatchReceived {
                        model_generation: 2,
                        ..
                    }
                )
            })
        },
    );
    fake.acknowledge_latest();
    drive_until(
        "the hidden light State Update",
        &mut workflow,
        &hidden,
        Duration::from_secs(5),
        |_| {
            fake.events().iter().any(|event| {
                matches!(
                    event,
                    FakePeerEvent::LightStateUpdateReceived {
                        model_generation: 3,
                        ..
                    }
                )
            })
        },
    );
    let hidden_light = fake
        .events()
        .into_iter()
        .find_map(|event| match event {
            FakePeerEvent::LightStateUpdateReceived {
                model_generation: 3,
                upserted_lights,
                retained_light_ids,
                deleted_light_ids,
            } => Some((upserted_lights, retained_light_ids, deleted_light_ids)),
            _ => None,
        })
        .expect("the hidden light was observed");
    assert_eq!(hidden_light.0.len(), 1);
    assert_eq!(hidden_light.0[0].light_id, "furniture-light:lamp-1:0");
    assert!(!hidden_light.0[0].visible);
    assert_eq!(hidden_light.1.len(), 5);
    assert!(hidden_light.2.is_empty());
    let diagnostics_after = fake.renderer_diagnostics();
    assert_eq!(
        diagnostics_after.light_resource_updates,
        diagnostics_before.light_resource_updates + 1
    );
    assert_eq!(
        diagnostics_after.static_mesh_resource_builds,
        diagnostics_before.static_mesh_resource_builds
    );
    assert_eq!(
        diagnostics_after.material_instance_updates,
        diagnostics_before.material_instance_updates
    );
    assert_eq!(complete_scene_count(&fake, 2), 0);
    assert_eq!(complete_scene_count(&fake, 3), 0);
    assert!(!fake.events().iter().any(|event| matches!(
        event,
        FakePeerEvent::GeometryUpdateReceived { .. }
            | FakePeerEvent::MaterialStateUpdateReceived { .. }
    )));
}

#[test]
fn one_light_is_deleted_without_rebuilding_the_retained_light_set() {
    let fake = FakeUnrealPeer::new();
    let mut workflow =
        LiveViewportWorkflow::with_live_peer(fake.adapter(), fake.take_live_scene_config());
    let initial_home = lamp_home(vec![test_light_source()]);
    let initial = furniture_frame(&initial_home, 1, None);
    drive_until(
        "the initial deletable light",
        &mut workflow,
        &initial,
        Duration::from_secs(5),
        |_| local_scene_events(&fake).len() == 1,
    );
    fake.publish_health(true);
    fake.acknowledge_latest();
    drive_until(
        "the usable deletable light",
        &mut workflow,
        &initial,
        Duration::from_secs(5),
        LiveViewportStatus::is_converged,
    );
    let diagnostics_before = fake.renderer_diagnostics();

    let removed_home = lamp_home(Vec::new());
    let removed = furniture_frame(&removed_home, 2, None);
    drive_until(
        "the deleted light State Update",
        &mut workflow,
        &removed,
        Duration::from_secs(5),
        |_| {
            fake.events().iter().any(|event| {
                matches!(
                    event,
                    FakePeerEvent::LightStateUpdateReceived {
                        model_generation: 2,
                        ..
                    }
                )
            })
        },
    );
    let (upserted_lights, deleted_light_ids, retained_light_ids) = fake
        .events()
        .into_iter()
        .find_map(|event| match event {
            FakePeerEvent::LightStateUpdateReceived {
                model_generation: 2,
                upserted_lights,
                deleted_light_ids,
                retained_light_ids,
            } => Some((upserted_lights, deleted_light_ids, retained_light_ids)),
            _ => None,
        })
        .expect("the deleted light was observed");
    assert!(upserted_lights.is_empty());
    assert_eq!(deleted_light_ids, ["furniture-light:lamp-1:0"]);
    assert_eq!(retained_light_ids.len(), 5);
    let diagnostics_after = fake.renderer_diagnostics();
    assert_eq!(
        diagnostics_after.light_resource_deletes,
        diagnostics_before.light_resource_deletes + 1
    );
    assert_eq!(
        diagnostics_after.static_mesh_resource_builds,
        diagnostics_before.static_mesh_resource_builds
    );
    assert_eq!(
        diagnostics_after.material_instance_updates,
        diagnostics_before.material_instance_updates
    );
    assert_eq!(complete_scene_count(&fake, 2), 0);
    assert!(!fake.events().iter().any(|event| matches!(
        event,
        FakePeerEvent::GeometryUpdateReceived { .. }
            | FakePeerEvent::MaterialStateUpdateReceived { .. }
    )));
}

#[test]
fn one_environment_setting_updates_only_its_visible_resource() {
    let fake = FakeUnrealPeer::new();
    let mut workflow =
        LiveViewportWorkflow::with_live_peer(fake.adapter(), fake.take_live_scene_config());
    let initial_home = architecture_home();
    let initial = representative_viewport_frame(&initial_home, 1);
    drive_until(
        "the initial environment",
        &mut workflow,
        &initial,
        Duration::from_secs(5),
        |_| local_scene_events(&fake).len() == 1,
    );
    fake.publish_health(true);
    fake.acknowledge_latest();
    drive_until(
        "the usable initial environment",
        &mut workflow,
        &initial,
        Duration::from_secs(5),
        LiveViewportStatus::is_converged,
    );
    let diagnostics_before = fake.renderer_diagnostics();
    let mappings_before = mapped_payload_count(&fake);

    let mut changed_home = architecture_home();
    changed_home.environment.sky_color = 0x10_20_30;
    let changed = representative_viewport_frame(&changed_home, 2);
    drive_until(
        "the sky environment State Update",
        &mut workflow,
        &changed,
        Duration::from_secs(5),
        |_| {
            fake.events().iter().any(|event| {
                matches!(
                    event,
                    FakePeerEvent::EnvironmentStateUpdateReceived {
                        model_generation: 2,
                        ..
                    }
                )
            })
        },
    );
    let (environment, changed_resources, retained_resources) = fake
        .events()
        .into_iter()
        .find_map(|event| match event {
            FakePeerEvent::EnvironmentStateUpdateReceived {
                model_generation: 2,
                environment,
                changed_resources,
                retained_resources,
            } => Some((environment, changed_resources, retained_resources)),
            _ => None,
        })
        .expect("the changed environment was observed");
    assert_eq!(
        environment.sky_color_linear,
        [16.0 / 255.0, 32.0 / 255.0, 48.0 / 255.0]
    );
    assert_eq!(changed_resources, [EnvironmentResource::Sky]);
    assert_eq!(retained_resources.len(), 4);
    assert_eq!(mapped_payload_count(&fake), mappings_before);
    let diagnostics_after = fake.renderer_diagnostics();
    assert_eq!(
        diagnostics_after.environment_resource_updates,
        diagnostics_before.environment_resource_updates + 1
    );
    assert_eq!(
        diagnostics_after.static_environment_rebuilds,
        diagnostics_before.static_environment_rebuilds
    );
    assert_eq!(
        diagnostics_after.static_mesh_resource_builds,
        diagnostics_before.static_mesh_resource_builds
    );
    assert_eq!(
        diagnostics_after.material_instance_updates,
        diagnostics_before.material_instance_updates
    );
    assert_eq!(complete_scene_count(&fake, 2), 0);
    assert!(!fake.events().iter().any(|event| matches!(
        event,
        FakePeerEvent::GeometryUpdateReceived { .. }
            | FakePeerEvent::MaterialStateUpdateReceived { .. }
            | FakePeerEvent::LightStateUpdateReceived { .. }
    )));
}

#[test]
fn walls_alpha_and_drawing_mode_are_environment_state_not_material_or_geometry() {
    let fake = FakeUnrealPeer::new();
    let mut workflow =
        LiveViewportWorkflow::with_live_peer(fake.adapter(), fake.take_live_scene_config());
    let initial_home = architecture_home();
    let initial = representative_viewport_frame(&initial_home, 1);
    drive_until(
        "the initial wall environment",
        &mut workflow,
        &initial,
        Duration::from_secs(5),
        |_| local_scene_events(&fake).len() == 1,
    );
    fake.publish_health(true);
    fake.acknowledge_latest();
    drive_until(
        "the usable wall environment",
        &mut workflow,
        &initial,
        Duration::from_secs(5),
        LiveViewportStatus::is_converged,
    );
    let mappings_before = mapped_payload_count(&fake);

    let mut transparent_home = architecture_home();
    transparent_home.environment.walls_alpha = 0.35;
    let transparent = representative_viewport_frame(&transparent_home, 2);
    drive_until(
        "the walls-alpha environment State Update",
        &mut workflow,
        &transparent,
        Duration::from_secs(5),
        |_| {
            fake.events().iter().any(|event| {
                matches!(
                    event,
                    FakePeerEvent::EnvironmentStateUpdateReceived {
                        model_generation: 2,
                        changed_resources,
                        ..
                    } if changed_resources == &[EnvironmentResource::Walls]
                )
            })
        },
    );
    let walls_resources = fake
        .events()
        .into_iter()
        .find_map(|event| match event {
            FakePeerEvent::EnvironmentStateUpdateReceived {
                model_generation: 2,
                changed_resources,
                retained_resources,
                ..
            } => Some((changed_resources, retained_resources)),
            _ => None,
        })
        .expect("the walls-alpha resource diagnostics were observed");
    assert_eq!(walls_resources.0, [EnvironmentResource::Walls]);
    assert_eq!(
        walls_resources.1,
        [
            EnvironmentResource::Ground,
            EnvironmentResource::Sky,
            EnvironmentResource::AmbientLighting,
            EnvironmentResource::DrawingMode,
        ]
    );
    assert_eq!(fake.environment().unwrap().walls_alpha, 0.35);
    assert_eq!(mapped_payload_count(&fake), mappings_before);
    assert_eq!(complete_scene_count(&fake, 2), 0);
    assert!(!fake.events().iter().any(|event| matches!(
        event,
        FakePeerEvent::GeometryUpdateReceived {
            model_generation: 2,
            ..
        } | FakePeerEvent::MaterialStateUpdateReceived {
            model_generation: 2,
            ..
        }
    )));
    fake.acknowledge_latest();
    drive_until(
        "the converged walls-alpha environment",
        &mut workflow,
        &transparent,
        Duration::from_secs(5),
        LiveViewportStatus::is_converged,
    );

    let mut outline_home = transparent_home;
    outline_home.environment.drawing_mode = DrawingMode::Outline;
    let outline = representative_viewport_frame(&outline_home, 3);
    drive_until(
        "the drawing-mode environment State Update",
        &mut workflow,
        &outline,
        Duration::from_secs(5),
        |_| {
            fake.events().iter().any(|event| {
                matches!(
                    event,
                    FakePeerEvent::EnvironmentStateUpdateReceived {
                        model_generation: 3,
                        changed_resources,
                        ..
                    } if changed_resources == &[EnvironmentResource::DrawingMode]
                )
            })
        },
    );
    let drawing_resources = fake
        .events()
        .into_iter()
        .find_map(|event| match event {
            FakePeerEvent::EnvironmentStateUpdateReceived {
                model_generation: 3,
                changed_resources,
                retained_resources,
                ..
            } => Some((changed_resources, retained_resources)),
            _ => None,
        })
        .expect("the drawing-mode resource diagnostics were observed");
    assert_eq!(drawing_resources.0, [EnvironmentResource::DrawingMode]);
    assert_eq!(
        drawing_resources.1,
        [
            EnvironmentResource::Ground,
            EnvironmentResource::Sky,
            EnvironmentResource::AmbientLighting,
            EnvironmentResource::Walls,
        ]
    );
    assert_eq!(fake.environment().unwrap().drawing_mode, "outline");
    assert_eq!(mapped_payload_count(&fake), mappings_before);
    assert_eq!(complete_scene_count(&fake, 3), 0);
    assert!(!fake.events().iter().any(|event| matches!(
        event,
        FakePeerEvent::GeometryUpdateReceived {
            model_generation: 3,
            ..
        } | FakePeerEvent::MaterialStateUpdateReceived {
            model_generation: 3,
            ..
        }
    )));
    fake.acknowledge_latest();
    drive_until(
        "the converged drawing-mode environment",
        &mut workflow,
        &outline,
        Duration::from_secs(5),
        LiveViewportStatus::is_converged,
    );
}

#[test]
fn parameter_only_material_change_has_no_geometry_or_mapping() {
    let fake = FakeUnrealPeer::new();
    let mut workflow =
        LiveViewportWorkflow::with_live_peer(fake.adapter(), fake.take_live_scene_config());
    let home = architecture_home();
    let initial = representative_viewport_frame(&home, 1);
    drive_until(
        "the initial wall material",
        &mut workflow,
        &initial,
        Duration::from_secs(5),
        |_| local_scene_events(&fake).len() == 1,
    );
    fake.publish_health(true);
    fake.acknowledge_latest();
    drive_until(
        "the usable wall material",
        &mut workflow,
        &initial,
        Duration::from_secs(5),
        LiveViewportStatus::is_converged,
    );
    let mapped_before = mapped_payload_count(&fake);
    let diagnostics_before = fake.renderer_diagnostics();

    let mut changed = representative_viewport_frame(&home, 2);
    set_architecture_color(&mut changed, "wall-a", [0.2, 0.4, 0.8, 1.0]);
    drive_until(
        "the wall Material State Update",
        &mut workflow,
        &changed,
        Duration::from_secs(5),
        |_| {
            fake.events().iter().any(|event| {
                matches!(
                    event,
                    FakePeerEvent::MaterialStateUpdateReceived {
                        model_generation: 2,
                        ..
                    }
                )
            })
        },
    );
    let changed_ids = fake
        .events()
        .into_iter()
        .find_map(|event| match event {
            FakePeerEvent::MaterialStateUpdateReceived {
                model_generation: 2,
                changed_scene_object_ids,
                ..
            } => Some(changed_scene_object_ids),
            _ => None,
        })
        .expect("the Material State Update was observed");
    assert_eq!(changed_ids, ["architecture:wall:wall-a"]);
    assert_eq!(mapped_payload_count(&fake), mapped_before);
    let diagnostics_after = fake.renderer_diagnostics();
    assert_eq!(
        diagnostics_after.static_mesh_resource_builds,
        diagnostics_before.static_mesh_resource_builds
    );
    assert_eq!(
        diagnostics_after.ray_tracing_geometry_builds,
        diagnostics_before.ray_tracing_geometry_builds
    );
    assert_eq!(
        diagnostics_after.texture_resource_builds,
        diagnostics_before.texture_resource_builds
    );
    assert_eq!(
        diagnostics_after.runtime_shader_compiles,
        diagnostics_before.runtime_shader_compiles
    );
    assert_eq!(
        diagnostics_after.full_scene_rebuilds,
        diagnostics_before.full_scene_rebuilds
    );
    assert!(
        diagnostics_after.material_instance_updates > diagnostics_before.material_instance_updates
    );
    assert!(
        !fake
            .events()
            .iter()
            .any(|event| matches!(event, FakePeerEvent::GeometryUpdateReceived { .. }))
    );
    assert_eq!(complete_scene_count(&fake, 2), 0);

    fake.acknowledge_latest();
    drive_until(
        "the usable Material State Update",
        &mut workflow,
        &changed,
        Duration::from_secs(5),
        LiveViewportStatus::is_converged,
    );
    fake.forget_generation();
    drive_until(
        "the recovered material snapshot",
        &mut workflow,
        &changed,
        Duration::from_secs(5),
        |_| {
            local_snapshot_events(&fake)
                .iter()
                .any(|snapshot| snapshot.model_generation == 2)
        },
    );
    let recovered = local_snapshot_events(&fake)
        .into_iter()
        .find(|snapshot| snapshot.model_generation == 2)
        .expect("the material snapshot was recovered");
    assert!(recovered.texture_assets.is_empty());
    // The edited Home paint retains its sRGB provenance; the recovered native
    // material must contain physical linear RGB, with opacity unchanged.
    assert!(recovered.material_bindings.iter().any(|binding| {
        binding.scene_object_id == "architecture:wall:wall-a"
            && binding.state.base_color_linear.iter()
                .zip([0.033104766, 0.13286832, 0.60382736, 1.0])
                .all(|(actual, expected)| (actual - expected).abs() < 1e-6)
    }));
}

#[test]
fn one_material_slot_changes_without_reordering_a_two_section_visual_asset() {
    let fake = FakeUnrealPeer::new();
    let mut workflow =
        LiveViewportWorkflow::with_live_peer(fake.adapter(), fake.take_live_scene_config());
    let home = architecture_home();
    let initial = representative_viewport_frame(&home, 1);
    drive_until(
        "the initial two-section wall material",
        &mut workflow,
        &initial,
        Duration::from_secs(5),
        |_| local_scene_events(&fake).len() == 1,
    );
    let local = local_scene_events(&fake).remove(0);
    let wall = local
        .scene_objects
        .iter()
        .find(|object| object.scene_object_id == "architecture:wall:wall-a")
        .expect("the wall Scene Object is local");
    let asset = local
        .visual_assets
        .iter()
        .find(|asset| asset.visual_asset_id == wall.visual_asset_id)
        .expect("the wall Visual Asset exists");
    assert!(asset.sections.len() >= 2);
    let initial_binding_ids = local
        .material_bindings
        .iter()
        .filter(|binding| binding.scene_object_id == wall.scene_object_id)
        .map(|binding| binding.material_binding_id)
        .collect::<Vec<_>>();
    assert_eq!(initial_binding_ids.len(), asset.sections.len());
    fake.publish_health(true);
    fake.acknowledge_latest();
    drive_until(
        "the usable two-section material",
        &mut workflow,
        &initial,
        Duration::from_secs(5),
        LiveViewportStatus::is_converged,
    );

    let mut changed = representative_viewport_frame(&home, 2);
    set_one_architecture_appearance_color(&mut changed, "wall-a", [0.15, 0.25, 0.35, 1.0]);
    drive_until(
        "one material-slot State Update",
        &mut workflow,
        &changed,
        Duration::from_secs(5),
        |_| {
            fake.events().iter().any(|event| {
                matches!(
                    event,
                    FakePeerEvent::MaterialStateUpdateReceived {
                        model_generation: 2,
                        ..
                    }
                )
            })
        },
    );
    let changed_bindings = fake
        .events()
        .into_iter()
        .find_map(|event| match event {
            FakePeerEvent::MaterialStateUpdateReceived {
                model_generation: 2,
                changed_material_bindings,
                ..
            } => Some(changed_material_bindings),
            _ => None,
        })
        .expect("the changed material slot was observed");
    assert_eq!(changed_bindings.len(), 1);
    assert_eq!(
        changed_bindings[0].scene_object_id,
        "architecture:wall:wall-a"
    );
    assert!(initial_binding_ids.contains(&changed_bindings[0].material_binding_id));
    assert!(
        !fake
            .events()
            .iter()
            .any(|event| matches!(event, FakePeerEvent::GeometryUpdateReceived { .. }))
    );
}

#[test]
fn cached_texture_content_is_referenced_without_a_new_mapping() {
    let fake = FakeUnrealPeer::new();
    let mut workflow =
        LiveViewportWorkflow::with_live_peer(fake.adapter(), fake.take_live_scene_config());
    let home = architecture_home();
    let mut initial = representative_viewport_frame(&home, 1);
    let original = push_test_texture(&mut initial, "original-wall", [180, 60, 20, 255]);
    bind_architecture_texture(&mut initial, "wall-a", original);
    let cached = push_test_texture(&mut initial, "cached-wall", [20, 80, 160, 255]);
    bind_architecture_texture(&mut initial, "wall-b", cached);
    drive_until(
        "the initially cached texture",
        &mut workflow,
        &initial,
        Duration::from_secs(5),
        |_| local_scene_events(&fake).len() == 1,
    );
    assert_eq!(local_scene_events(&fake).remove(0).texture_assets.len(), 2);
    fake.publish_health(true);
    fake.acknowledge_latest();
    drive_until(
        "the usable cached texture",
        &mut workflow,
        &initial,
        Duration::from_secs(5),
        LiveViewportStatus::is_converged,
    );
    let mapped_before = mapped_payload_count(&fake);
    let texture_assets_before = fake.texture_asset_ids();
    assert_eq!(texture_assets_before.len(), 2);

    let mut changed = representative_viewport_frame(&home, 2);
    let retained = push_test_texture(&mut changed, "cached-wall", [20, 80, 160, 255]);
    bind_architecture_texture(&mut changed, "wall-b", retained);
    let same_content = push_test_texture(&mut changed, "same-content-new-key", [20, 80, 160, 255]);
    bind_architecture_texture(&mut changed, "wall-a", same_content);
    drive_until(
        "the cached-texture Material State Update",
        &mut workflow,
        &changed,
        Duration::from_secs(5),
        |_| {
            fake.events().iter().any(|event| {
                matches!(
                    event,
                    FakePeerEvent::MaterialStateUpdateReceived {
                        model_generation: 2,
                        ..
                    }
                )
            })
        },
    );
    assert_eq!(mapped_payload_count(&fake), mapped_before);
    assert_eq!(fake.texture_asset_ids(), texture_assets_before);
    assert_eq!(complete_scene_count(&fake, 2), 0);
    assert!(
        !fake
            .events()
            .iter()
            .any(|event| matches!(event, FakePeerEvent::GeometryUpdateReceived { .. }))
    );

    fake.acknowledge_latest();
    drive_until(
        "the usable cached-texture reference",
        &mut workflow,
        &changed,
        Duration::from_secs(5),
        LiveViewportStatus::is_converged,
    );
    let mut restored = representative_viewport_frame(&home, 3);
    let original = push_test_texture(&mut restored, "original-wall", [180, 60, 20, 255]);
    bind_architecture_texture(&mut restored, "wall-a", original);
    let retained = push_test_texture(&mut restored, "cached-wall", [20, 80, 160, 255]);
    bind_architecture_texture(&mut restored, "wall-b", retained);
    drive_until(
        "the retained original texture Material State Update",
        &mut workflow,
        &restored,
        Duration::from_secs(5),
        |_| {
            fake.events().iter().any(|event| {
                matches!(
                    event,
                    FakePeerEvent::MaterialStateUpdateReceived {
                        model_generation: 3,
                        ..
                    }
                )
            })
        },
    );
    assert_eq!(mapped_payload_count(&fake), mapped_before);
    assert_eq!(fake.texture_asset_ids(), texture_assets_before);
    assert_eq!(complete_scene_count(&fake, 3), 0);
}

#[test]
fn first_new_texture_uses_one_mapping_and_only_its_scene_object_geometry_update() {
    let fake = FakeUnrealPeer::new();
    let mut workflow =
        LiveViewportWorkflow::with_live_peer(fake.adapter(), fake.take_live_scene_config());
    let home = architecture_home();
    let mut initial = representative_viewport_frame(&home, 1);
    let original = push_test_texture(&mut initial, "original-wall", [20, 80, 160, 255]);
    bind_architecture_texture(&mut initial, "wall-a", original);
    drive_until(
        "the initial untextured wall",
        &mut workflow,
        &initial,
        Duration::from_secs(5),
        |_| local_scene_events(&fake).len() == 1,
    );
    fake.publish_health(true);
    fake.acknowledge_latest();
    drive_until(
        "the usable untextured wall",
        &mut workflow,
        &initial,
        Duration::from_secs(5),
        LiveViewportStatus::is_converged,
    );
    let mapped_before = mapped_payload_count(&fake);
    assert_eq!(fake.texture_asset_ids().len(), 1);

    let mut changed = representative_viewport_frame(&home, 2);
    let texture = push_test_texture(&mut changed, "new-wall", [180, 60, 20, 255]);
    bind_architecture_texture(&mut changed, "wall-a", texture);
    drive_until(
        "the new-texture Geometry Update",
        &mut workflow,
        &changed,
        Duration::from_secs(5),
        |_| {
            fake.events().iter().any(|event| {
                matches!(
                    event,
                    FakePeerEvent::GeometryUpdateReceived {
                        model_generation: 2,
                        ..
                    }
                )
            })
        },
    );
    let (update, retained) = fake
        .events()
        .into_iter()
        .find_map(|event| match event {
            FakePeerEvent::GeometryUpdateReceived {
                model_generation: 2,
                update,
                retained_scene_object_ids,
            } => Some((update, retained_scene_object_ids)),
            _ => None,
        })
        .expect("the new-texture Geometry Update was observed");
    assert_eq!(
        update
            .upserted_scene_objects
            .iter()
            .map(|object| object.scene_object_id.as_str())
            .collect::<Vec<_>>(),
        ["architecture:wall:wall-a"]
    );
    assert_eq!(
        retained,
        [
            "architecture:ceiling:room-a".to_owned(),
            "architecture:room:room-a".to_owned(),
            "architecture:wall-trace:wall-a".to_owned(),
            "architecture:wall-trace:wall-b".to_owned(),
            "architecture:wall:wall-b".to_owned(),
        ]
    );
    assert_eq!(mapped_payload_count(&fake), mapped_before + 1);
    assert_eq!(fake.texture_asset_ids().len(), 2);
    assert_eq!(complete_scene_count(&fake, 2), 0);
}

#[test]
fn shader_family_change_uses_geometry_latency_for_only_the_using_object() {
    let fake = FakeUnrealPeer::new();
    let mut workflow =
        LiveViewportWorkflow::with_live_peer(fake.adapter(), fake.take_live_scene_config());
    let home = architecture_home();
    let initial = representative_viewport_frame(&home, 1);
    drive_until(
        "the initial opaque wall",
        &mut workflow,
        &initial,
        Duration::from_secs(5),
        |_| local_scene_events(&fake).len() == 1,
    );
    fake.publish_health(true);
    fake.acknowledge_latest();
    drive_until(
        "the usable opaque wall",
        &mut workflow,
        &initial,
        Duration::from_secs(5),
        LiveViewportStatus::is_converged,
    );
    let mapped_before = mapped_payload_count(&fake);

    let mut changed = representative_viewport_frame(&home, 2);
    set_architecture_color(&mut changed, "wall-a", [0.2, 0.4, 0.8, 0.5]);
    drive_until(
        "the translucent-family Geometry Update",
        &mut workflow,
        &changed,
        Duration::from_secs(5),
        |_| {
            fake.events().iter().any(|event| {
                matches!(
                    event,
                    FakePeerEvent::GeometryUpdateReceived {
                        model_generation: 2,
                        ..
                    }
                )
            })
        },
    );
    let (update, retained) = fake
        .events()
        .into_iter()
        .find_map(|event| match event {
            FakePeerEvent::GeometryUpdateReceived {
                model_generation: 2,
                update,
                retained_scene_object_ids,
            } => Some((update, retained_scene_object_ids)),
            _ => None,
        })
        .expect("the shader-family Geometry Update was observed");
    assert_eq!(
        update
            .upserted_scene_objects
            .iter()
            .map(|object| object.scene_object_id.as_str())
            .collect::<Vec<_>>(),
        ["architecture:wall:wall-a"]
    );
    assert_eq!(
        retained,
        [
            "architecture:ceiling:room-a".to_owned(),
            "architecture:room:room-a".to_owned(),
            "architecture:wall-trace:wall-a".to_owned(),
            "architecture:wall-trace:wall-b".to_owned(),
            "architecture:wall:wall-b".to_owned(),
        ]
    );
    assert_eq!(mapped_payload_count(&fake), mapped_before);
    assert_eq!(complete_scene_count(&fake, 2), 0);
}

#[test]
fn furniture_shader_family_change_does_not_fall_back_to_complete_scene() {
    let fake = FakeUnrealPeer::new();
    let mut workflow =
        LiveViewportWorkflow::with_live_peer(fake.adapter(), fake.take_live_scene_config());
    let mut home = Home::default();
    home.furniture.push(HomePieceOfFurniture::new(
        "chair-1", "Chair", 40.0, 40.0, 80.0,
    ));
    let initial = furniture_frame(&home, 1, None);
    drive_until(
        "the initial opaque furniture",
        &mut workflow,
        &initial,
        Duration::from_secs(5),
        |_| local_scene_events(&fake).len() == 1,
    );
    fake.publish_health(true);
    fake.acknowledge_latest();
    drive_until(
        "the usable opaque furniture",
        &mut workflow,
        &initial,
        Duration::from_secs(5),
        LiveViewportStatus::is_converged,
    );

    let mut changed = furniture_frame(&home, 2, None);
    set_furniture_opacity(&mut changed, 0.5);
    drive_until(
        "the furniture-family Geometry Update",
        &mut workflow,
        &changed,
        Duration::from_secs(5),
        |_| {
            fake.events().iter().any(|event| {
                matches!(
                    event,
                    FakePeerEvent::GeometryUpdateReceived {
                        model_generation: 2,
                        ..
                    }
                )
            })
        },
    );
    let update = fake
        .events()
        .into_iter()
        .find_map(|event| match event {
            FakePeerEvent::GeometryUpdateReceived {
                model_generation: 2,
                update,
                ..
            } => Some(update),
            _ => None,
        })
        .expect("the furniture-family Geometry Update was observed");
    assert_eq!(
        update
            .upserted_scene_objects
            .iter()
            .map(|object| object.scene_object_id.as_str())
            .collect::<Vec<_>>(),
        ["chair-1"]
    );
    assert_eq!(complete_scene_count(&fake, 2), 0);
}

#[test]
fn wall_geometry_update_rebuilds_only_the_changed_scene_object() {
    let fake = FakeUnrealPeer::new();
    let mut workflow =
        LiveViewportWorkflow::with_live_peer(fake.adapter(), fake.take_live_scene_config());
    let mut home = architecture_home();
    let initial = representative_viewport_frame(&home, 1);

    drive_until(
        "the initial local architecture",
        &mut workflow,
        &initial,
        Duration::from_secs(5),
        |_| local_scene_events(&fake).len() == 1,
    );
    let initial_local = local_scene_events(&fake).remove(0);
    assert_eq!(
        initial_local
            .scene_objects
            .iter()
            .map(|object| object.scene_object_id.as_str())
            .collect::<Vec<_>>(),
        [
            "architecture:ceiling:room-a",
            "architecture:room:room-a",
            "architecture:wall-trace:wall-a",
            "architecture:wall-trace:wall-b",
            "architecture:wall:wall-a",
            "architecture:wall:wall-b",
        ]
    );
    fake.publish_health(true);
    fake.acknowledge_latest();
    drive_until(
        "the usable architecture",
        &mut workflow,
        &initial,
        Duration::from_secs(5),
        LiveViewportStatus::is_converged,
    );
    let mapped_before = mapped_payload_count(&fake);
    let rebuilds_before = fake.renderer_diagnostics().full_scene_rebuilds;

    home.walls[0].x_end = 140.0;
    let changed = representative_viewport_frame(&home, 2);
    drive_until(
        "the affected wall Geometry Update",
        &mut workflow,
        &changed,
        Duration::from_secs(5),
        |_| {
            fake.events().iter().any(|event| {
                matches!(
                    event,
                    FakePeerEvent::GeometryUpdateReceived {
                        model_generation: 2,
                        ..
                    }
                )
            })
        },
    );
    let (update, retained) = fake
        .events()
        .into_iter()
        .find_map(|event| match event {
            FakePeerEvent::GeometryUpdateReceived {
                model_generation: 2,
                update,
                retained_scene_object_ids,
            } => Some((update, retained_scene_object_ids)),
            _ => None,
        })
        .expect("the wall Geometry Update was observed");
    assert_eq!(
        update
            .upserted_scene_objects
            .iter()
            .map(|object| object.scene_object_id.as_str())
            .collect::<Vec<_>>(),
        ["architecture:wall-trace:wall-a", "architecture:wall:wall-a"]
    );
    assert!(update.deleted_scene_object_ids.is_empty());
    assert_eq!(
        retained,
        [
            "architecture:ceiling:room-a".to_owned(),
            "architecture:room:room-a".to_owned(),
            "architecture:wall-trace:wall-b".to_owned(),
            "architecture:wall:wall-b".to_owned(),
        ]
    );
    assert!(mapped_payload_count(&fake) > mapped_before);
    assert_eq!(
        fake.renderer_diagnostics().full_scene_rebuilds,
        rebuilds_before
    );
    assert_eq!(complete_scene_count(&fake, 2), 0);

    fake.acknowledge_latest();
    drive_until(
        "the usable wall Geometry Update",
        &mut workflow,
        &changed,
        Duration::from_secs(5),
        LiveViewportStatus::is_converged,
    );
    home.walls.remove(0);
    let deleted = representative_viewport_frame(&home, 3);
    drive_until(
        "the wall deletion Geometry Update",
        &mut workflow,
        &deleted,
        Duration::from_secs(5),
        |_| {
            fake.events().iter().any(|event| {
                matches!(
                    event,
                    FakePeerEvent::GeometryUpdateReceived {
                        model_generation: 3,
                        ..
                    }
                )
            })
        },
    );
    let (deletion, retained) = fake
        .events()
        .into_iter()
        .find_map(|event| match event {
            FakePeerEvent::GeometryUpdateReceived {
                model_generation: 3,
                update,
                retained_scene_object_ids,
            } => Some((update, retained_scene_object_ids)),
            _ => None,
        })
        .expect("the wall deletion was observed");
    assert!(deletion.upserted_scene_objects.is_empty());
    assert_eq!(
        deletion.deleted_scene_object_ids,
        ["architecture:wall-trace:wall-a", "architecture:wall:wall-a"]
    );
    assert_eq!(
        retained,
        [
            "architecture:ceiling:room-a".to_owned(),
            "architecture:room:room-a".to_owned(),
            "architecture:wall-trace:wall-b".to_owned(),
            "architecture:wall:wall-b".to_owned(),
        ]
    );
    assert_eq!(
        fake.renderer_diagnostics().full_scene_rebuilds,
        rebuilds_before
    );
    assert_eq!(complete_scene_count(&fake, 3), 0);
}

#[test]
fn joined_wall_geometry_update_carries_the_complete_affected_set() {
    let fake = FakeUnrealPeer::new();
    let mut workflow =
        LiveViewportWorkflow::with_live_peer(fake.adapter(), fake.take_live_scene_config());
    let mut home = architecture_home();
    home.walls[0].wall_at_end_id = Some("wall-b".into());
    home.walls[1].x_start = 100.0;
    home.walls[1].y_start = 0.0;
    home.walls[1].x_end = 100.0;
    home.walls[1].y_end = 100.0;
    home.walls[1].wall_at_start_id = Some("wall-a".into());
    let initial = representative_viewport_frame(&home, 1);
    drive_until(
        "the initial joined walls",
        &mut workflow,
        &initial,
        Duration::from_secs(5),
        |_| local_scene_events(&fake).len() == 1,
    );
    fake.publish_health(true);
    fake.acknowledge_latest();
    drive_until(
        "the usable joined walls",
        &mut workflow,
        &initial,
        Duration::from_secs(5),
        LiveViewportStatus::is_converged,
    );

    home.walls[0].x_end = 120.0;
    home.walls[1].x_start = 120.0;
    let changed = representative_viewport_frame(&home, 2);
    drive_until(
        "the joined-wall Geometry Update",
        &mut workflow,
        &changed,
        Duration::from_secs(5),
        |_| {
            fake.events().iter().any(|event| {
                matches!(
                    event,
                    FakePeerEvent::GeometryUpdateReceived {
                        model_generation: 2,
                        ..
                    }
                )
            })
        },
    );
    let (update, retained) = fake
        .events()
        .into_iter()
        .find_map(|event| match event {
            FakePeerEvent::GeometryUpdateReceived {
                model_generation: 2,
                update,
                retained_scene_object_ids,
            } => Some((update, retained_scene_object_ids)),
            _ => None,
        })
        .expect("the joined-wall Geometry Update was observed");
    assert_eq!(
        update
            .upserted_scene_objects
            .iter()
            .map(|object| object.scene_object_id.as_str())
            .collect::<Vec<_>>(),
        [
            "architecture:wall-trace:wall-a",
            "architecture:wall-trace:wall-b",
            "architecture:wall:wall-a",
            "architecture:wall:wall-b"
        ]
    );
    assert_eq!(
        retained,
        ["architecture:ceiling:room-a", "architecture:room:room-a"]
    );
    assert!(update.deleted_scene_object_ids.is_empty());
    assert_eq!(complete_scene_count(&fake, 2), 0);
}

#[test]
fn room_surface_geometry_update_retains_all_walls() {
    let fake = FakeUnrealPeer::new();
    let mut workflow =
        LiveViewportWorkflow::with_live_peer(fake.adapter(), fake.take_live_scene_config());
    let mut home = architecture_home();
    let initial = representative_viewport_frame(&home, 1);
    drive_until(
        "the initial room surface",
        &mut workflow,
        &initial,
        Duration::from_secs(5),
        |_| local_scene_events(&fake).len() == 1,
    );
    fake.publish_health(true);
    fake.acknowledge_latest();
    drive_until(
        "the usable room surface",
        &mut workflow,
        &initial,
        Duration::from_secs(5),
        LiveViewportStatus::is_converged,
    );
    let rebuilds_before = fake.renderer_diagnostics().full_scene_rebuilds;

    home.rooms[0].points[1].x = 125.0;
    home.rooms[0].points[2].x = 125.0;
    let changed = representative_viewport_frame(&home, 2);
    drive_until(
        "the room surface Geometry Update",
        &mut workflow,
        &changed,
        Duration::from_secs(5),
        |_| {
            fake.events().iter().any(|event| {
                matches!(
                    event,
                    FakePeerEvent::GeometryUpdateReceived {
                        model_generation: 2,
                        ..
                    }
                )
            })
        },
    );
    let (update, retained) = fake
        .events()
        .into_iter()
        .find_map(|event| match event {
            FakePeerEvent::GeometryUpdateReceived {
                model_generation: 2,
                update,
                retained_scene_object_ids,
            } => Some((update, retained_scene_object_ids)),
            _ => None,
        })
        .expect("the room Geometry Update was observed");
    assert_eq!(
        update
            .upserted_scene_objects
            .iter()
            .map(|object| object.scene_object_id.as_str())
            .collect::<Vec<_>>(),
        ["architecture:ceiling:room-a", "architecture:room:room-a"]
    );
    assert!(update.deleted_scene_object_ids.is_empty());
    assert_eq!(
        retained,
        [
            "architecture:wall-trace:wall-a".to_owned(),
            "architecture:wall-trace:wall-b".to_owned(),
            "architecture:wall:wall-a".to_owned(),
            "architecture:wall:wall-b".to_owned(),
        ]
    );
    assert_eq!(
        fake.renderer_diagnostics().full_scene_rebuilds,
        rebuilds_before
    );
    assert_eq!(complete_scene_count(&fake, 2), 0);
}

#[test]
fn terrain_and_attached_furniture_publish_as_one_geometry_update() {
    use sh3d_core::terrain::{PlanPoint, Terrain};
    use sh3d_core::terrain_placement::{TerrainPlacement, TerrainPlacementMode};
    let fake = FakeUnrealPeer::new();
    let mut workflow =
        LiveViewportWorkflow::with_live_peer(fake.adapter(), fake.take_live_scene_config());
    let mut home = architecture_home();
    home.site = Some(sh3d_core::Site::default());
    let mut terrain = Terrain::default();
    terrain.existing.extent = Some(vec![
        PlanPoint::new(-500., -500.),
        PlanPoint::new(500., -500.),
        PlanPoint::new(500., 500.),
        PlanPoint::new(-500., 500.),
    ]);
    terrain
        .existing
        .sketch
        .add_point(PlanPoint::new(-100., 0.), 0.);
    terrain
        .existing
        .sketch
        .add_point(PlanPoint::new(300., 0.), -100.);
    home.terrain = Some(terrain);
    TerrainPlacement {
        mode: TerrainPlacementMode::FollowTerrain,
        offset_cm: 0.,
    }
    .write(&mut home.walls[0].properties);
    let mut chair = HomePieceOfFurniture::new("chair", "Chair", 40., 40., 80.);
    chair.elevation = -25.;
    home.furniture.push(chair);
    let initial = furniture_frame(&home, 1, None);
    drive_until(
        "initial terrain furniture scene",
        &mut workflow,
        &initial,
        Duration::from_secs(5),
        |_| local_scene_events(&fake).len() == 1,
    );
    fake.publish_health(true);
    fake.acknowledge_latest();
    drive_until(
        "usable terrain furniture scene",
        &mut workflow,
        &initial,
        Duration::from_secs(5),
        LiveViewportStatus::is_converged,
    );
    home.terrain.as_mut().unwrap().existing.sketch.points[1].elevation = -200.;
    home.furniture[0].elevation = -50.;
    let changed = furniture_frame(&home, 2, None);
    drive_until(
        "one coherent terrain update",
        &mut workflow,
        &changed,
        Duration::from_secs(5),
        |_| {
            fake.events()
                .iter()
                .any(|event| matches!(event, FakePeerEvent::GeometryUpdateReceived { .. }))
        },
    );
    let updates = fake
        .events()
        .into_iter()
        .filter_map(|event| match event {
            FakePeerEvent::GeometryUpdateReceived { update, .. } => Some(update),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(updates.len(), 1);
    assert_eq!(
        updates[0].publication.model_generation.0, 2,
        "terrain and furniture must not be published in separate generations"
    );
    let ids = updates[0]
        .upserted_scene_objects
        .iter()
        .map(|o| o.scene_object_id.as_str())
        .collect::<Vec<_>>();
    assert!(
        ids.contains(&"chair") && ids.contains(&"architecture:wall:wall-a"),
        "missing related objects: {ids:?}"
    );
    assert!(scene_object_batch_events(&fake).is_empty());
    assert_eq!(complete_scene_count(&fake, 2), 0);
}

#[test]
fn opening_edit_updates_its_wall_after_furniture_state_without_a_full_rebuild() {
    let fake = FakeUnrealPeer::new();
    let mut workflow =
        LiveViewportWorkflow::with_live_peer(fake.adapter(), fake.take_live_scene_config());
    let mut home = architecture_home_with_opening();
    let initial = representative_viewport_frame(&home, 1);
    drive_until(
        "the initial door or window opening",
        &mut workflow,
        &initial,
        Duration::from_secs(5),
        |_| local_scene_events(&fake).len() == 1,
    );
    fake.publish_health(true);
    fake.acknowledge_latest();
    drive_until(
        "the usable door or window opening",
        &mut workflow,
        &initial,
        Duration::from_secs(5),
        LiveViewportStatus::is_converged,
    );
    let rebuilds_before = fake.renderer_diagnostics().full_scene_rebuilds;

    home.furniture[0].x = 65.0;
    let changed = representative_viewport_frame(&home, 2);
    drive_until(
        "the opening furniture State Update",
        &mut workflow,
        &changed,
        Duration::from_secs(5),
        |_| scene_object_batch_events(&fake).len() == 1,
    );
    fake.acknowledge_latest();
    drive_until(
        "the opening wall Geometry Update",
        &mut workflow,
        &changed,
        Duration::from_secs(5),
        |_| {
            fake.events()
                .iter()
                .any(|event| matches!(event, FakePeerEvent::GeometryUpdateReceived { .. }))
        },
    );
    let (update, retained) = fake
        .events()
        .into_iter()
        .find_map(|event| match event {
            FakePeerEvent::GeometryUpdateReceived {
                update,
                retained_scene_object_ids,
                ..
            } => Some((update, retained_scene_object_ids)),
            _ => None,
        })
        .expect("the opening wall Geometry Update was observed");
    assert_eq!(update.publication.model_generation.0, 3);
    assert_eq!(
        update
            .upserted_scene_objects
            .iter()
            .map(|object| object.scene_object_id.as_str())
            .collect::<Vec<_>>(),
        ["architecture:wall-trace:wall-a", "architecture:wall:wall-a"]
    );
    assert!(update.deleted_scene_object_ids.is_empty());
    assert_eq!(
        retained,
        [
            "door-a".to_owned(),
            "architecture:ceiling:room-a".to_owned(),
            "architecture:room:room-a".to_owned(),
            "architecture:wall-trace:wall-b".to_owned(),
            "architecture:wall:wall-b".to_owned(),
        ]
    );
    assert_eq!(
        fake.renderer_diagnostics().full_scene_rebuilds,
        rebuilds_before
    );
    assert_eq!(complete_scene_count(&fake, 2), 0);
    assert_eq!(complete_scene_count(&fake, 3), 0);
}

#[test]
fn all_furniture_and_nested_groups_share_host_interaction_state() {
    let fake = FakeUnrealPeer::new();
    let mut workflow =
        LiveViewportWorkflow::with_live_peer(fake.adapter(), fake.take_live_scene_config());
    let mut home = nested_furniture_home();
    home.set_selected_items(vec![ObjectId::from("outer")]);
    let frame = furniture_frame(&home, 1, Some(&ObjectId::from("chair")));

    drive_until(
        "all furniture Scene Objects",
        &mut workflow,
        &frame,
        Duration::from_secs(5),
        |_| local_scene_events(&fake).len() == 1,
    );
    let local = local_scene_events(&fake).remove(0);
    assert_eq!(local.visual_assets.len(), 1);
    assert_eq!(
        local
            .scene_objects
            .iter()
            .map(|object| object.scene_object_id.as_str())
            .collect::<Vec<_>>(),
        ["chair", "door", "lamp", "shelf"]
    );
    assert_eq!(
        local
            .scene_object_groups
            .iter()
            .map(|group| group.scene_object_id.as_str())
            .collect::<Vec<_>>(),
        ["outer", "nested"]
    );
    assert_eq!(
        local.interaction,
        SceneInteractionState {
            hovered_scene_object_id: Some("chair".to_owned()),
            selected_scene_object_ids: vec!["outer".to_owned()],
            highlighted_scene_object_ids: vec![
                "chair".to_owned(),
                "door".to_owned(),
                "lamp".to_owned(),
                "shelf".to_owned(),
            ],
        }
    );
    assert_eq!(local.compatibility_group_count, 0);
}

#[test]
fn root_furniture_add_and_remove_use_incremental_geometry_updates() {
    let fake = FakeUnrealPeer::new();
    let mut workflow =
        LiveViewportWorkflow::with_live_peer(fake.adapter(), fake.take_live_scene_config());
    let mut home = Home::default();
    home.furniture.push(HomePieceOfFurniture::new(
        "chair-1", "Chair", 40.0, 40.0, 80.0,
    ));
    let initial = furniture_frame(&home, 1, None);
    drive_until(
        "initial furniture",
        &mut workflow,
        &initial,
        Duration::from_secs(5),
        |_| local_scene_events(&fake).len() == 1,
    );
    fake.publish_health(true);
    fake.acknowledge_latest();
    drive_until(
        "usable initial furniture",
        &mut workflow,
        &initial,
        Duration::from_secs(5),
        LiveViewportStatus::is_converged,
    );
    let rebuilds = fake.renderer_diagnostics().full_scene_rebuilds;

    home.furniture.push(HomePieceOfFurniture::new(
        "table-1", "Table", 100.0, 60.0, 75.0,
    ));
    let added = furniture_frame(&home, 2, None);
    drive_until(
        "incremental furniture addition",
        &mut workflow,
        &added,
        Duration::from_secs(5),
        |_| {
            fake.events().iter().any(|event| {
                matches!(
                    event,
                    FakePeerEvent::GeometryUpdateReceived { update, .. }
                        if update.publication.model_generation.0 == 2
                )
            })
        },
    );
    let addition = fake
        .events()
        .into_iter()
        .find_map(|event| match event {
            FakePeerEvent::GeometryUpdateReceived { update, .. }
                if update.publication.model_generation.0 == 2 =>
            {
                Some(update)
            }
            _ => None,
        })
        .unwrap();
    assert_eq!(
        addition.upserted_scene_objects[0].scene_object_id,
        "table-1"
    );
    assert!(addition.deleted_scene_object_ids.is_empty());
    assert_eq!(complete_scene_count(&fake, 2), 0);

    fake.acknowledge_latest();
    drive_until(
        "usable furniture addition",
        &mut workflow,
        &added,
        Duration::from_secs(5),
        LiveViewportStatus::is_converged,
    );
    home.furniture.pop();
    let removed = furniture_frame(&home, 3, None);
    drive_until(
        "incremental furniture removal",
        &mut workflow,
        &removed,
        Duration::from_secs(5),
        |_| {
            fake.events().iter().any(|event| {
                matches!(
                    event,
                    FakePeerEvent::GeometryUpdateReceived { update, .. }
                        if update.publication.model_generation.0 == 3
                )
            })
        },
    );
    let deletion = fake
        .events()
        .into_iter()
        .find_map(|event| match event {
            FakePeerEvent::GeometryUpdateReceived { update, .. }
                if update.publication.model_generation.0 == 3 =>
            {
                Some(update)
            }
            _ => None,
        })
        .unwrap();
    assert!(deletion.upserted_scene_objects.is_empty());
    assert_eq!(deletion.deleted_scene_object_ids, ["table-1"]);
    assert_eq!(complete_scene_count(&fake, 3), 0);
    assert_eq!(fake.renderer_diagnostics().full_scene_rebuilds, rebuilds);
}

#[test]
fn deleting_and_restoring_a_group_updates_wall_openings_and_retains_unrelated_objects() {
    let geometry_update_events = |fake: &FakeUnrealPeer| {
        fake.events()
            .into_iter()
            .filter_map(|event| match event {
                FakePeerEvent::GeometryUpdateReceived {
                    update,
                    retained_scene_object_ids,
                    ..
                } => Some((update, retained_scene_object_ids)),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    let fake = FakeUnrealPeer::new();
    let mut workflow =
        LiveViewportWorkflow::with_live_peer(fake.adapter(), fake.take_live_scene_config());
    let mut grouped = architecture_home_with_opening();
    let mut group = HomePieceOfFurniture::new("doors", "Doors", 1.0, 1.0, 1.0);
    group.kind = FurnitureKind::Group;
    group.children = std::mem::take(&mut grouped.furniture);
    grouped.furniture.push(group);
    grouped.set_selected_items(vec!["doors".into()]);
    let initial = furniture_frame(&grouped, 1, None);
    drive_until(
        "group with opening",
        &mut workflow,
        &initial,
        Duration::from_secs(5),
        |_| local_scene_events(&fake).len() == 1,
    );
    fake.publish_health(true);
    fake.acknowledge_latest();
    drive_until(
        "usable group with opening",
        &mut workflow,
        &initial,
        Duration::from_secs(5),
        LiveViewportStatus::is_converged,
    );
    let rebuilds = fake.renderer_diagnostics().full_scene_rebuilds;
    let mut deleted = grouped.clone();
    deleted.furniture.clear();
    deleted.set_selected_items(Vec::new());
    for (generation, home) in [(2, &deleted), (3, &grouped)] {
        let frame = furniture_frame(home, generation, None);
        drive_until(
            "combined group and wall Geometry Update",
            &mut workflow,
            &frame,
            Duration::from_secs(5),
            |_| {
                assert!(
                    !fake
                        .events()
                        .iter()
                        .any(|event| matches!(event, FakePeerEvent::Failed)),
                    "peer events: {:?}",
                    fake.events()
                );
                geometry_update_events(&fake).len() == generation as usize - 1
            },
        );
        let events = geometry_update_events(&fake);
        let update = &events.last().unwrap().0;
        assert!(
            update
                .upserted_scene_objects
                .iter()
                .any(|object| object.scene_object_id == "architecture:wall:wall-a")
        );
        assert!(
            !update
                .upserted_scene_objects
                .iter()
                .any(|object| object.scene_object_id == "architecture:wall:wall-b")
        );
        assert_eq!(
            update
                .replacement_scene_object_groups
                .as_ref()
                .unwrap()
                .len(),
            if generation == 2 { 0 } else { 1 }
        );
        assert_eq!(complete_scene_count(&fake, generation), 0);
        assert_eq!(fake.renderer_diagnostics().full_scene_rebuilds, rebuilds);
        fake.acknowledge_latest();
        drive_until(
            "usable combined edit",
            &mut workflow,
            &frame,
            Duration::from_secs(5),
            LiveViewportStatus::is_converged,
        );
    }
}

#[test]
fn grouping_and_ungrouping_replace_hierarchy_without_rebuilding_or_mapping_geometry() {
    let fake = FakeUnrealPeer::new();
    let mut workflow =
        LiveViewportWorkflow::with_live_peer(fake.adapter(), fake.take_live_scene_config());
    let grouped = nested_furniture_home();
    let initial = furniture_frame(&grouped, 1, None);
    drive_until(
        "initial groups",
        &mut workflow,
        &initial,
        Duration::from_secs(5),
        |_| local_scene_events(&fake).len() == 1,
    );
    fake.publish_health(true);
    fake.acknowledge_latest();
    drive_until(
        "usable groups",
        &mut workflow,
        &initial,
        Duration::from_secs(5),
        LiveViewportStatus::is_converged,
    );
    let mappings = mapped_payload_count(&fake);
    let builds = fake.renderer_diagnostics();
    let mut ungrouped = Home::default();
    ungrouped.furniture.extend(
        grouped.furniture[0].children[1]
            .children
            .iter()
            .cloned()
            .rev(),
    );
    ungrouped
        .furniture
        .push(grouped.furniture[0].children[0].clone());
    for (generation, home, group_count) in
        [(2, &ungrouped, 0), (3, &grouped, 2), (4, &ungrouped, 0)]
    {
        let frame = furniture_frame(home, generation, None);
        drive_until(
            "hierarchy State Update",
            &mut workflow,
            &frame,
            Duration::from_secs(5),
            |_| scene_object_batch_events(&fake).len() == generation as usize - 1,
        );
        let events = scene_object_batch_events(&fake);
        let (batch, _, groups) = events.last().unwrap();
        assert_eq!(
            batch
                .replacement_scene_object_groups
                .as_ref()
                .unwrap()
                .len(),
            group_count
        );
        assert_eq!(groups.len(), group_count);
        assert_eq!(mapped_payload_count(&fake), mappings);
        assert_eq!(fake.renderer_diagnostics(), builds);
        assert_eq!(complete_scene_count(&fake, generation), 0);
        fake.acknowledge_latest();
        drive_until(
            "usable replacement hierarchy",
            &mut workflow,
            &frame,
            Duration::from_secs(5),
            LiveViewportStatus::is_converged,
        );
    }
}

#[test]
fn refreshed_cache_key_with_identical_render_content_does_not_publish_a_scene() {
    let fake = FakeUnrealPeer::new();
    let mut workflow =
        LiveViewportWorkflow::with_live_peer(fake.adapter(), fake.take_live_scene_config());
    let home = nested_furniture_home();
    let initial = furniture_frame(&home, 1, None);
    drive_until(
        "initial groups",
        &mut workflow,
        &initial,
        Duration::from_secs(5),
        |_| local_scene_events(&fake).len() == 1,
    );
    fake.publish_health(true);
    fake.acknowledge_latest();
    drive_until(
        "usable groups",
        &mut workflow,
        &initial,
        Duration::from_secs(5),
        LiveViewportStatus::is_converged,
    );
    let builds = fake.renderer_diagnostics();
    let mappings = mapped_payload_count(&fake);
    let refreshed = furniture_frame(&home, 2, None);
    for _ in 0..40 {
        fake.publish_health(true);
        workflow.update(refreshed.clone());
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(complete_scene_count(&fake, 2), 0);
    assert_eq!(scene_object_batch_events(&fake).len(), 0);
    assert_eq!(mapped_payload_count(&fake), mappings);
    assert_eq!(fake.renderer_diagnostics(), builds);
}

#[test]
fn edits_wait_for_acknowledgement_and_coalesce_without_complete_scene_fallback() {
    let fake = FakeUnrealPeer::new();
    let mut workflow =
        LiveViewportWorkflow::with_live_peer(fake.adapter(), fake.take_live_scene_config());
    let grouped = nested_furniture_home();
    let initial = furniture_frame(&grouped, 1, None);
    drive_until(
        "initial groups",
        &mut workflow,
        &initial,
        Duration::from_secs(5),
        |_| local_scene_events(&fake).len() == 1,
    );
    fake.publish_health(true);
    fake.acknowledge_latest();
    drive_until(
        "usable groups",
        &mut workflow,
        &initial,
        Duration::from_secs(5),
        LiveViewportStatus::is_converged,
    );
    let mut ungrouped = Home::default();
    ungrouped
        .furniture
        .extend(grouped.furniture[0].children[1].children.iter().cloned());
    ungrouped
        .furniture
        .push(grouped.furniture[0].children[0].clone());
    let second = furniture_frame(&ungrouped, 2, None);
    drive_until(
        "ungroup submitted",
        &mut workflow,
        &second,
        Duration::from_secs(5),
        |_| scene_object_batch_events(&fake).len() == 1,
    );
    // Deliberately withhold the renderer acknowledgement while the user
    // immediately regroups. A ready projection must not force a full scene.
    let third = furniture_frame(&grouped, 3, None);
    for _ in 0..40 {
        fake.publish_health(true);
        workflow.update(third.clone());
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(scene_object_batch_events(&fake).len(), 1);
    assert_eq!(complete_scene_count(&fake, 3), 0);
    fake.acknowledge_latest();
    drive_until(
        "regroup after acknowledgement",
        &mut workflow,
        &third,
        Duration::from_secs(5),
        |_| scene_object_batch_events(&fake).len() == 2,
    );
    assert_eq!(complete_scene_count(&fake, 3), 0);
    fake.acknowledge_latest();
    drive_until(
        "final groups usable",
        &mut workflow,
        &third,
        Duration::from_secs(5),
        LiveViewportStatus::is_converged,
    );
}

#[test]
fn furniture_state_batches_keep_geometry_and_renderer_identity_stable() {
    let fake = FakeUnrealPeer::new();
    let mut workflow =
        LiveViewportWorkflow::with_live_peer(fake.adapter(), fake.take_live_scene_config());
    let mut home = nested_furniture_home();
    let initial = furniture_frame(&home, 1, None);
    drive_until(
        "the initial furniture scene",
        &mut workflow,
        &initial,
        Duration::from_secs(5),
        |_| local_scene_events(&fake).len() == 1,
    );
    fake.publish_health(true);
    fake.acknowledge_latest();
    drive_until(
        "the usable furniture scene",
        &mut workflow,
        &initial,
        Duration::from_secs(5),
        LiveViewportStatus::is_converged,
    );
    let mappings = mapped_payload_count(&fake);
    let builds = fake.renderer_diagnostics();

    home.furniture[0].children[0].x = 75.0;
    home.furniture[0].children[1].visible = false;
    home.set_selected_items(vec![ObjectId::from("nested")]);
    let changed = furniture_frame(&home, 2, Some(&ObjectId::from("chair")));
    drive_until(
        "the atomic furniture State Update batch",
        &mut workflow,
        &changed,
        Duration::from_secs(5),
        |_| scene_object_batch_events(&fake).len() == 1,
    );

    let (batch, applied, applied_groups) = scene_object_batch_events(&fake).remove(0);
    assert_eq!(batch.publication.model_generation.0, 2);
    assert_eq!(batch.base_publication.model_generation.0, 1);
    assert_eq!(
        batch
            .changed_scene_objects
            .iter()
            .map(|object| object.scene_object_id.as_str())
            .collect::<Vec<_>>(),
        ["chair", "door", "lamp", "shelf"]
    );
    assert_eq!(
        batch.interaction,
        SceneInteractionState {
            hovered_scene_object_id: Some("chair".to_owned()),
            selected_scene_object_ids: vec!["nested".to_owned()],
            highlighted_scene_object_ids: vec![
                "door".to_owned(),
                "lamp".to_owned(),
                "shelf".to_owned(),
            ],
        }
    );
    assert!(applied[0].visible);
    assert!(applied[1..].iter().all(|object| !object.visible));
    assert!(applied_groups[0].visible);
    assert!(!applied_groups[1].visible);
    assert_eq!(mapped_payload_count(&fake), mappings);
    assert_eq!(fake.renderer_diagnostics(), builds);

    fake.acknowledge_latest();
    drive_until(
        "the usable furniture State Update batch",
        &mut workflow,
        &changed,
        Duration::from_secs(5),
        LiveViewportStatus::is_converged,
    );
    fake.forget_generation();
    drive_until(
        "the furniture batch recovery snapshot",
        &mut workflow,
        &changed,
        Duration::from_secs(5),
        |_| {
            local_snapshot_events(&fake)
                .iter()
                .any(|snapshot| snapshot.model_generation == 2)
        },
    );
    let recovered = local_snapshot_events(&fake)
        .into_iter()
        .find(|snapshot| snapshot.model_generation == 2)
        .unwrap();
    assert!(!recovered.scene_object_groups[1].visible);
    assert_eq!(recovered.interaction, batch.interaction);
}

#[test]
fn moving_local_furniture_keeps_its_scene_object_and_visual_asset() {
    let fake = FakeUnrealPeer::new();
    let mut workflow =
        LiveViewportWorkflow::with_live_peer(fake.adapter(), fake.take_live_scene_config());
    let mut home = Home::default();
    let mut chair = HomePieceOfFurniture::new("chair-1", "Chair", 40.0, 40.0, 80.0);
    chair.x = 10.0;
    chair.y = 20.0;
    chair.elevation = 30.0;
    home.furniture.push(chair);
    let initial = furniture_frame(&home, 1, None);

    drive_until(
        "the local furniture Complete Scene",
        &mut workflow,
        &initial,
        Duration::from_secs(5),
        |_| local_scene_events(&fake).len() == 1,
    );
    let local = local_scene_events(&fake).remove(0);
    assert_eq!(local.visual_assets.len(), 1);
    assert_eq!(local.scene_objects.len(), 1);
    assert_eq!(local.compatibility_group_count, 0);
    assert_eq!(local.scene_objects[0].scene_object_id, "chair-1");
    assert_eq!(
        local.scene_objects[0].visual_asset_id,
        local.visual_assets[0].visual_asset_id
    );

    fake.publish_health(true);
    fake.acknowledge_latest();
    drive_until(
        "the initial local furniture generation",
        &mut workflow,
        &initial,
        Duration::from_secs(5),
        LiveViewportStatus::is_converged,
    );
    let builds = fake.renderer_diagnostics();
    let mapped_payloads = mapped_payload_count(&fake);

    home.furniture[0].x = 40.0;
    home.furniture[0].y = 50.0;
    home.furniture[0].elevation = 60.0;
    home.furniture[0].angle = 0.5;
    let moved = furniture_frame(&home, 2, None);
    drive_until(
        "the furniture transform State Update",
        &mut workflow,
        &moved,
        Duration::from_secs(5),
        |_| scene_object_state_events(&fake).len() == 1,
    );
    let update = scene_object_state_events(&fake).remove(0);
    assert_eq!(update.publication.model_generation.0, 2);
    assert_eq!(update.base_publication.model_generation.0, 1);
    assert_eq!(update.scene_object.scene_object_id, "chair-1");
    assert_eq!(
        update.scene_object.visual_asset_id,
        local.visual_assets[0].visual_asset_id
    );
    assert_ne!(
        update.scene_object.transform,
        local.scene_objects[0].transform
    );
    assert_eq!(mapped_payload_count(&fake), mapped_payloads);
    assert_eq!(complete_scene_count(&fake, 1), 1);
    assert_eq!(fake.renderer_diagnostics(), builds);

    fake.acknowledge_latest();
    drive_until(
        "the moved local furniture generation",
        &mut workflow,
        &moved,
        Duration::from_secs(5),
        LiveViewportStatus::is_converged,
    );

    fake.forget_generation();
    drive_until(
        "the local furniture recovery snapshot",
        &mut workflow,
        &moved,
        Duration::from_secs(5),
        |_| {
            local_snapshot_events(&fake)
                .iter()
                .any(|snapshot| snapshot.model_generation == 2)
        },
    );
    let recovered = local_snapshot_events(&fake)
        .into_iter()
        .find(|snapshot| snapshot.model_generation == 2)
        .unwrap();
    assert_eq!(recovered.visual_assets, local.visual_assets);
    assert_eq!(recovered.scene_objects, vec![update.scene_object]);
    assert_eq!(
        recovered.compatibility_group_count,
        local.compatibility_group_count
    );
}

#[test]
fn unsupported_live_protocol_versions_fail_explicitly() {
    let fake = FakeUnrealPeer::with_supported_versions(vec![77]);
    let mut workflow =
        LiveViewportWorkflow::with_live_peer(fake.adapter(), fake.take_live_scene_config());
    let home = Home::default();
    let frame = representative_viewport_frame(&home, 1);

    let failed = drive_until(
        "an explicit incompatible protocol failure",
        &mut workflow,
        &frame,
        Duration::from_secs(5),
        |status| {
            matches!(status, LiveViewportStatus::Failed(message) if message.contains("incompatible"))
                && fake
                    .events()
                    .iter()
                    .any(|event| matches!(event, FakePeerEvent::ProtocolIncompatible { .. }))
        },
    );
    assert!(matches!(failed, LiveViewportStatus::Failed(_)));
    assert!(fake.events().iter().any(|event| matches!(
        event,
        FakePeerEvent::ProtocolIncompatible {
            host_versions,
            viewer_versions,
        } if host_versions == &[1] && viewer_versions == &[77]
    )));
}

#[test]
fn reconnecting_an_applied_generation_is_idempotent() {
    let fake = FakeUnrealPeer::new();
    let mut workflow =
        LiveViewportWorkflow::with_live_peer(fake.adapter(), fake.take_live_scene_config());
    let home = Home::default();
    let frame = representative_viewport_frame(&home, 1);

    drive_until(
        "the first live Complete Scene",
        &mut workflow,
        &frame,
        Duration::from_secs(5),
        |_| complete_scene_count(&fake, 1) == 1,
    );
    fake.publish_health(true);
    fake.acknowledge_latest();
    drive_until(
        "the first usable Model Generation",
        &mut workflow,
        &frame,
        Duration::from_secs(5),
        LiveViewportStatus::is_converged,
    );
    fake.duplicate_latest_acknowledgement();
    let after_duplicate = drive_until(
        "an idempotent duplicate acknowledgement",
        &mut workflow,
        &frame,
        Duration::from_secs(5),
        |_| {
            fake.events()
                .iter()
                .filter(|event| matches!(event, FakePeerEvent::GenerationAcknowledged { .. }))
                .count()
                >= 2
        },
    );
    assert!(after_duplicate.is_converged());

    fake.reconnect();
    let reconnected = drive_until(
        "live protocol renegotiation",
        &mut workflow,
        &frame,
        Duration::from_secs(5),
        |_| {
            fake.events()
                .iter()
                .filter(|event| matches!(event, FakePeerEvent::ProtocolNegotiated { version: 1 }))
                .count()
                >= 2
        },
    );
    assert!(reconnected.is_converged());
    assert_eq!(complete_scene_count(&fake, 1), 1);
}

#[test]
fn relaunched_viewer_reconnects_and_receives_a_fresh_host_hello() {
    let fake = FakeUnrealPeer::new();
    let mut workflow =
        LiveViewportWorkflow::with_live_peer(fake.adapter(), fake.take_live_scene_config());
    let home = Home::default();
    let frame = representative_viewport_frame(&home, 1);

    drive_until(
        "the first viewer launch, host Hello, and Complete Scene",
        &mut workflow,
        &frame,
        Duration::from_secs(5),
        |_| {
            let events = fake.events();
            events
                .iter()
                .any(|event| matches!(event, FakePeerEvent::HostHelloReceived { launch: 1 }))
                && events.iter().any(|event| {
                    matches!(
                        event,
                        FakePeerEvent::CompleteSceneReceived {
                            model_generation: 1
                        }
                    )
                })
        },
    );
    fake.publish_health(true);
    fake.acknowledge_latest();
    drive_until(
        "initial live convergence",
        &mut workflow,
        &frame,
        Duration::from_secs(5),
        LiveViewportStatus::is_converged,
    );

    fake.fail();
    drive_until(
        "the first viewer process exit",
        &mut workflow,
        &frame,
        Duration::from_secs(5),
        |status| matches!(status, LiveViewportStatus::Failed(_)),
    );
    let relaunched = drive_until(
        "the relaunched viewer's fresh host Hello",
        &mut workflow,
        &frame,
        Duration::from_secs(5),
        |_| {
            let events = fake.events();
            events
                .iter()
                .any(|event| matches!(event, FakePeerEvent::HostHelloReceived { launch: 2 }))
                && events
                    .iter()
                    .filter(|event| {
                        matches!(event, FakePeerEvent::ProtocolNegotiated { version: 1 })
                    })
                    .count()
                    >= 2
        },
    );

    assert_eq!(fake.launch_count(), 2);
    assert!(matches!(relaunched, LiveViewportStatus::Running { .. }));
    assert_eq!(
        fake.events()
            .iter()
            .filter(|event| matches!(event, FakePeerEvent::ProtocolNegotiated { version: 1 }))
            .count(),
        2
    );
}

#[test]
fn transient_live_failure_reconnects_negotiates_and_converges() {
    let fake = FakeUnrealPeer::new();
    let mut workflow =
        LiveViewportWorkflow::with_live_peer(fake.adapter(), fake.take_live_scene_config());
    let home = Home::default();
    let frame = representative_viewport_frame(&home, 1);

    drive_until(
        "the initial live Complete Scene",
        &mut workflow,
        &frame,
        Duration::from_secs(5),
        |_| complete_scene_count(&fake, 1) == 1,
    );
    fake.publish_health(true);
    fake.acknowledge_latest();
    drive_until(
        "initial live convergence",
        &mut workflow,
        &frame,
        Duration::from_secs(5),
        LiveViewportStatus::is_converged,
    );

    fake.inject_live_failure_and_reconnect();
    drive_until(
        "the transient live protocol failure",
        &mut workflow,
        &frame,
        Duration::from_secs(5),
        |status| matches!(status, LiveViewportStatus::Failed(message) if message.contains("transient acceptance failure")),
    );
    drive_until(
        "the reconnected viewer's fresh host Hello and negotiation",
        &mut workflow,
        &frame,
        Duration::from_secs(5),
        |_| {
            let events = fake.events();
            events
                .iter()
                .filter(|event| matches!(event, FakePeerEvent::HostHelloReceived { .. }))
                .count()
                >= 2
                && events
                    .iter()
                    .filter(|event| {
                        matches!(event, FakePeerEvent::ProtocolNegotiated { version: 1 })
                    })
                    .count()
                    >= 2
        },
    );
    fake.publish_health(true);
    fake.acknowledge_latest();
    let recovered = drive_until(
        "recovered live convergence",
        &mut workflow,
        &frame,
        Duration::from_secs(5),
        LiveViewportStatus::is_converged,
    );

    assert!(recovered.is_healthy());
    assert_eq!(complete_scene_count(&fake, 1), 1);
}

#[test]
fn a_missed_generation_recovers_from_the_versioned_file_snapshot() {
    let fake = FakeUnrealPeer::new();
    let mut workflow =
        LiveViewportWorkflow::with_live_peer(fake.adapter(), fake.take_live_scene_config());
    let home = Home::default();
    let frame = representative_viewport_frame(&home, 1);

    drive_until(
        "the initial live Complete Scene",
        &mut workflow,
        &frame,
        Duration::from_secs(5),
        |_| complete_scene_count(&fake, 1) == 1,
    );
    fake.publish_health(true);
    fake.acknowledge_latest();
    drive_until(
        "initial live convergence",
        &mut workflow,
        &frame,
        Duration::from_secs(5),
        LiveViewportStatus::is_converged,
    );

    fake.forget_generation();
    let recovering = drive_until(
        "immutable snapshot recovery",
        &mut workflow,
        &frame,
        Duration::from_secs(5),
        |_| {
            fake.events().iter().any(|event| {
                matches!(
                    event,
                    FakePeerEvent::SnapshotRecovered {
                        model_generation: 1
                    }
                )
            })
        },
    );
    assert!(!recovering.is_converged());
    assert_eq!(complete_scene_count(&fake, 1), 1);

    fake.acknowledge_latest();
    drive_until(
        "snapshot recovery acknowledgement",
        &mut workflow,
        &frame,
        Duration::from_secs(5),
        LiveViewportStatus::is_converged,
    );
}

fn complete_scene_count(fake: &FakeUnrealPeer, model_generation: u64) -> usize {
    fake.events()
        .iter()
        .filter(|event| {
            matches!(
                event,
                FakePeerEvent::CompleteSceneReceived {
                    model_generation: received,
                } if *received == model_generation
            )
        })
        .count()
}

fn mapped_payload_count(fake: &FakeUnrealPeer) -> usize {
    fake.events()
        .iter()
        .filter(|event| matches!(event, FakePeerEvent::MappedPayloadConsumed { .. }))
        .count()
}

fn camera_state_events(
    fake: &FakeUnrealPeer,
) -> Vec<(u64, sh3d_unreal::live_ipc::CameraStateUpdate)> {
    fake.events()
        .into_iter()
        .filter_map(|event| match event {
            FakePeerEvent::CameraStateReceived {
                model_generation,
                update,
            } => Some((model_generation, update)),
            _ => None,
        })
        .collect()
}

struct LocalSceneObservation {
    visual_assets: Vec<VisualAsset>,
    texture_assets: Vec<TextureVisualAsset>,
    material_bindings: Vec<MaterialBinding>,
    scene_objects: Vec<SceneObject>,
    scene_object_groups: Vec<SceneObjectGroup>,
    interaction: SceneInteractionState,
    compatibility_group_count: usize,
}

struct LocalSnapshotObservation {
    model_generation: u64,
    visual_assets: Vec<VisualAsset>,
    texture_assets: Vec<TextureVisualAsset>,
    material_bindings: Vec<MaterialBinding>,
    scene_objects: Vec<SceneObject>,
    scene_object_groups: Vec<SceneObjectGroup>,
    interaction: SceneInteractionState,
    compatibility_group_count: usize,
}

fn local_scene_events(fake: &FakeUnrealPeer) -> Vec<LocalSceneObservation> {
    fake.events()
        .into_iter()
        .filter_map(|event| match event {
            FakePeerEvent::LocalSceneReceived {
                visual_assets,
                texture_assets,
                material_bindings,
                scene_objects,
                scene_object_groups,
                interaction,
                compatibility_group_count,
                ..
            } => Some(LocalSceneObservation {
                visual_assets,
                texture_assets,
                material_bindings,
                scene_objects,
                scene_object_groups,
                interaction,
                compatibility_group_count,
            }),
            _ => None,
        })
        .collect()
}

fn scene_object_state_events(fake: &FakeUnrealPeer) -> Vec<SceneObjectStateUpdate> {
    fake.events()
        .into_iter()
        .filter_map(|event| match event {
            FakePeerEvent::SceneObjectStateReceived { update, .. } => Some(update),
            _ => None,
        })
        .collect()
}

fn scene_object_batch_events(
    fake: &FakeUnrealPeer,
) -> Vec<(
    SceneObjectStateBatch,
    Vec<SceneObject>,
    Vec<SceneObjectGroup>,
)> {
    fake.events()
        .into_iter()
        .filter_map(|event| match event {
            FakePeerEvent::SceneObjectStateBatchReceived {
                update,
                scene_objects,
                scene_object_groups,
                ..
            } => Some((update, scene_objects, scene_object_groups)),
            _ => None,
        })
        .collect()
}

fn local_snapshot_events(fake: &FakeUnrealPeer) -> Vec<LocalSnapshotObservation> {
    fake.events()
        .into_iter()
        .filter_map(|event| match event {
            FakePeerEvent::LocalSnapshotRecovered {
                model_generation,
                visual_assets,
                texture_assets,
                material_bindings,
                scene_objects,
                scene_object_groups,
                interaction,
                compatibility_group_count,
                ..
            } => Some(LocalSnapshotObservation {
                model_generation,
                visual_assets,
                texture_assets,
                material_bindings,
                scene_objects,
                scene_object_groups,
                interaction,
                compatibility_group_count,
            }),
            _ => None,
        })
        .collect()
}

fn camera_feedback_publish_count(fake: &FakeUnrealPeer) -> usize {
    fake.events()
        .iter()
        .filter(|event| matches!(event, FakePeerEvent::CameraFeedbackPublished { .. }))
        .count()
}

fn drive_until_camera_feedback(
    workflow: &mut LiveViewportWorkflow,
    frame: &LiveViewportFrame,
    timeout: Duration,
) -> sh3d_unreal::UnrealCameraFeedback {
    let deadline = std::time::Instant::now() + timeout;
    loop {
        workflow.update(frame.clone());
        if let Some(feedback) = workflow.take_camera_feedback() {
            return feedback;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "Live 3D Viewport did not publish diagnostic camera feedback"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn live_viewport_recovers_through_public_peer_behavior() {
    let fake = FakeUnrealPeer::new();
    let mut workflow =
        LiveViewportWorkflow::with_live_peer(fake.adapter(), fake.take_live_scene_config());
    let mut home = architecture_home();
    let first = representative_viewport_frame(&home, 1);

    drive_until(
        "the complete scene",
        &mut workflow,
        &first,
        Duration::from_secs(5),
        |_| {
            fake.events().iter().any(|event| {
                matches!(
                    event,
                    FakePeerEvent::CompleteSceneReceived {
                        model_generation: 1
                    }
                )
            })
        },
    );
    fake.publish_health(true);
    fake.acknowledge_latest();
    let converged = drive_until(
        "initial convergence",
        &mut workflow,
        &first,
        Duration::from_secs(5),
        LiveViewportStatus::is_converged,
    );
    assert!(converged.is_healthy());

    home.walls[0].x_end += 5.0;
    let second = representative_viewport_frame(&home, 2);
    drive_until(
        "the second live Scene Object generation",
        &mut workflow,
        &second,
        Duration::from_secs(5),
        |_| {
            fake.events().iter().any(|event| {
                matches!(
                    event,
                    FakePeerEvent::GeometryUpdateReceived {
                        model_generation: 2,
                        ..
                    }
                )
            })
        },
    );
    fake.acknowledge_latest();
    drive_until(
        "second-generation convergence",
        &mut workflow,
        &second,
        Duration::from_secs(5),
        LiveViewportStatus::is_converged,
    );
}

#[test]
fn adaptive_quality_waits_for_convergence_and_suspends_a_hidden_panel() {
    let fake = FakeUnrealPeer::new();
    let mut workflow =
        LiveViewportWorkflow::with_live_peer(fake.adapter(), fake.take_live_scene_config());
    let home = Home::default();
    let mut frame = representative_viewport_frame(&home, 1);
    frame.screen_bounds = WindowRect::new(0.0, 0.0, 640.0, 360.0);

    drive_until(
        "the complete scene",
        &mut workflow,
        &frame,
        Duration::from_secs(5),
        |_| complete_scene_count(&fake, 1) == 1,
    );
    fake.publish_health(true);
    fake.acknowledge_latest();
    drive_until(
        "initial convergence",
        &mut workflow,
        &frame,
        Duration::from_secs(5),
        LiveViewportStatus::is_converged,
    );

    let settled = drive_until(
        "settled quality after the idle gate",
        &mut workflow,
        &frame,
        Duration::from_secs(5),
        |_| {
            fake.events().iter().any(|event| {
                matches!(
                    event,
                    FakePeerEvent::ViewportStateReceived { update, .. }
                        if update.quality == ViewportQuality::Settled
                            && update.internal_size == [1280, 720]
                            && update.convergence_gate.0 == 1
                )
            })
        },
    );
    assert!(settled.is_converged());

    let mut moved_camera = frame.clone();
    moved_camera.camera.transform.translation_cm += Vec3::new(1.0, 0.0, 0.0);
    workflow.update(moved_camera.clone());
    assert_eq!(
        workflow.runtime_decision().quality,
        sh3d_unreal::live_runtime::QualityMode::Settled,
        "camera navigation must not change the scene's lighting quality"
    );

    let mut hidden = moved_camera;
    hidden.visible = false;
    drive_until(
        "hidden-panel render suspension",
        &mut workflow,
        &hidden,
        Duration::from_secs(5),
        |_| {
            fake.events().iter().rev().any(|event| {
                matches!(
                    event,
                    FakePeerEvent::ViewportStateReceived { update, .. }
                        if !update.visible && update.render_suspended
                )
            })
        },
    );
}

#[test]
fn a_brief_renderer_heartbeat_gap_does_not_interrupt_unreal_presentation() {
    let fake = FakeUnrealPeer::new();
    let mut workflow =
        LiveViewportWorkflow::with_live_peer(fake.adapter(), fake.take_live_scene_config());
    let home = Home::default();
    let frame = representative_viewport_frame(&home, 1);

    drive_until(
        "the initial complete scene",
        &mut workflow,
        &frame,
        Duration::from_secs(5),
        |_| complete_scene_count(&fake, 1) == 1,
    );
    fake.publish_health(true);
    fake.acknowledge_latest();
    drive_until(
        "initial renderer convergence",
        &mut workflow,
        &frame,
        Duration::from_secs(5),
        LiveViewportStatus::is_converged,
    );

    std::thread::sleep(Duration::from_millis(460));
    let status = workflow.update(frame);
    assert!(!matches!(status, LiveViewportStatus::Failed(_)));
}

#[test]
fn an_overdue_generation_publishes_its_lagging_resource_diagnostic() {
    let fake = FakeUnrealPeer::new();
    let mut workflow =
        LiveViewportWorkflow::with_live_peer(fake.adapter(), fake.take_live_scene_config());
    let home = Home::default();
    let frame = representative_viewport_frame(&home, 1);

    drive_until(
        "the pending complete scene",
        &mut workflow,
        &frame,
        Duration::from_secs(5),
        |_| complete_scene_count(&fake, 1) == 1,
    );
    std::thread::sleep(Duration::from_millis(260));
    workflow.update(frame);

    let diagnostic = workflow
        .convergence_diagnostic()
        .expect("an overdue generation should be diagnosed");
    assert!(diagnostic.contains("generation 1"));
    assert!(diagnostic.contains("lagging resources"));
}
