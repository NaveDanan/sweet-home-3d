use sh3d_core::{Home, Label, TextAlignment, TextStyle};
use sh3d_render::{RasterScene, raster_group_id};
use sh3d_scene::{SceneFurnitureModels, SceneGraph};

fn label() -> Label {
    Label {
        id: "visible-text".into(),
        properties: Default::default(),
        text: "Visible in 3D".into(),
        x: 100.0,
        y: 200.0,
        style: Some(TextStyle {
            font_name: Some("Arial".into()),
            font_size: 24.0,
            bold: false,
            italic: false,
            alignment: TextAlignment::Center,
        }),
        color: Some(0xCC2233),
        outline_color: None,
        angle: 0.0,
        pitch: Some(0.0),
        elevation: 0.0,
        level_id: None,
    }
}

#[test]
fn visible_in_3d_creates_textured_object_and_unchecking_removes_it() {
    let mut home = Home::new(250.0);
    home.labels.push(label());
    let visible = SceneGraph::from_home(&home);
    let scene = RasterScene::from_scene(&visible, &SceneFurnitureModels::default());
    assert_eq!(
        scene.triangles.len(),
        2,
        "Visible in 3D must generate the label plane"
    );
    assert_eq!(
        scene.triangle_groups[0].group,
        raster_group_id(&home.labels[0].id)
    );
    assert_eq!(scene.texture_bindings.len(), 2);
    assert!(scene.textures[0].rgba.chunks_exact(4).any(|p| p[3] > 0));
    assert!(scene.textures[0].rgba.chunks_exact(4).any(|p| p[3] == 0));
    assert!(
        scene
            .triangles
            .iter()
            .flat_map(|t| t.vertices)
            .all(|v| (v.position_world_cm.y - 0.1).abs() < 0.001)
    );
    home.labels[0].pitch = None;
    let hidden = SceneGraph::from_home(&home);
    assert_ne!(visible.semantic_hash64(), hidden.semantic_hash64());
    assert!(
        RasterScene::from_scene(&hidden, &SceneFurnitureModels::default())
            .triangles
            .is_empty()
    );
}

#[test]
fn label_pitch_angle_elevation_alignment_and_appearance_reach_the_renderer() {
    use glam::{Mat4, Vec3};
    let mut home = Home::new(250.0);
    home.labels.push(label());
    let base = RasterScene::from_scene(
        &SceneGraph::from_home(&home),
        &SceneFurnitureModels::default(),
    );
    home.labels[0].pitch = Some(std::f32::consts::FRAC_PI_2);
    home.labels[0].angle = 0.7;
    home.labels[0].elevation = 120.0;
    let turned = RasterScene::from_scene(
        &SceneGraph::from_home(&home),
        &SceneFurnitureModels::default(),
    );
    let transform = Mat4::from_translation(Vec3::new(100.0, 120.0, 200.0))
        * Mat4::from_rotation_y(-0.7)
        * Mat4::from_rotation_x(std::f32::consts::FRAC_PI_2);
    for (a, b) in base.triangles.iter().zip(&turned.triangles) {
        assert_eq!(b.cull_face, sh3d_render::RasterCullFace::None);
        for (a, b) in a.vertices.iter().zip(b.vertices) {
            let local = a.position_world_cm - Vec3::new(100.0, 0.1, 200.0);
            assert!((transform.transform_point3(local) - b.position_world_cm).length() < 0.001);
        }
    }
    assert_eq!(
        base.textures, turned.textures,
        "placement must reuse the same text pixels"
    );
    let style = home.labels[0].style.as_mut().unwrap();
    style.alignment = TextAlignment::Left;
    style.bold = true;
    style.italic = true;
    style.font_name = Some("Times New Roman".into());
    home.labels[0].text = "First line\nSecond line".into();
    home.labels[0].color = Some(0x0033FF);
    home.labels[0].outline_color = Some(0xFFEE00);
    let edited = RasterScene::from_scene(
        &SceneGraph::from_home(&home),
        &SceneFurnitureModels::default(),
    );
    assert_ne!(base.textures[0].rgba, edited.textures[0].rgba);
    assert!(
        edited.textures[0]
            .rgba
            .chunks_exact(4)
            .any(|p| p == [0, 51, 255, 255])
    );
    assert!(
        edited.textures[0]
            .rgba
            .chunks_exact(4)
            .any(|p| p[0] > 200 && p[1] > 180 && p[2] < 50 && p[3] > 100)
    );
}

#[test]
fn label_level_visibility_and_blank_text_are_respected() {
    let mut home = Home::new(250.0);
    home.labels.push(label());
    home.labels[0].level_id = Some("upper".into());
    home.levels.push(sh3d_core::Level {
        id: "upper".into(),
        name: "Upper".into(),
        elevation: 300.0,
        floor_thickness: 12.0,
        height: 250.0,
        elevation_index: 0,
        visible: true,
        viewable: true,
        background_image: None,
        properties: Default::default(),
    });
    let scene = RasterScene::from_scene(
        &SceneGraph::from_home(&home),
        &SceneFurnitureModels::default(),
    );
    assert!(
        scene
            .triangles
            .iter()
            .flat_map(|t| t.vertices)
            .all(|v| (v.position_world_cm.y - 300.1).abs() < 0.001)
    );
    home.levels[0].viewable = false;
    assert!(
        RasterScene::from_scene(
            &SceneGraph::from_home(&home),
            &SceneFurnitureModels::default()
        )
        .triangles
        .is_empty()
    );
    home.levels[0].viewable = true;
    home.levels[0].visible = false;
    assert!(
        RasterScene::from_scene(
            &SceneGraph::from_home(&home),
            &SceneFurnitureModels::default()
        )
        .triangles
        .is_empty()
    );
    home.levels[0].visible = true;
    home.labels[0].text = "  \n  ".into();
    assert!(
        RasterScene::from_scene(
            &SceneGraph::from_home(&home),
            &SceneFurnitureModels::default()
        )
        .triangles
        .is_empty()
    );
}

#[test]
fn label_pixels_are_visible_from_both_sides_with_transparent_background() {
    use glam::{Mat4, Vec3, Vec4};
    use sh3d_render::{RasterCamera, RasterLighting, RasterOptions, rasterize};
    let mut home = Home::new(250.0);
    home.labels.push(label());
    let scene = RasterScene::from_scene(
        &SceneGraph::from_home(&home),
        &SceneFurnitureModels::default(),
    );
    let options = RasterOptions {
        width: 512,
        height: 256,
        clear_color: Vec4::ONE,
        lighting: RasterLighting {
            ambient: 1.0,
            diffuse: 0.0,
            direction_to_light_world: Vec3::Y,
        },
        ..RasterOptions::default()
    };
    for height in [300.0, -300.0] {
        let camera = RasterCamera::new(
            Mat4::look_at_rh(
                Vec3::new(100.0, height, 190.0),
                Vec3::new(100.0, 0.1, 190.0),
                -Vec3::Z,
            ),
            1.0,
        );
        let image = rasterize(&scene, &camera, &options).unwrap();
        let ink = image
            .rgba
            .chunks_exact(4)
            .filter(|p| p[0] > 150 && p[1] < 100 && p[2] < 110)
            .count();
        assert!(
            ink > 100,
            "text must produce visible colored pixels, got {ink}"
        );
        assert!(
            image
                .rgba
                .chunks_exact(4)
                .filter(|p| p == &[255, 255, 255, 255])
                .count()
                > 100_000
        );
    }
}
