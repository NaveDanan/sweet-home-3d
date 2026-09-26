use glam::Vec2;
use sh3d_core::Home;
use sh3d_render::{
    BackgroundImageOwner, ImageInterpolation, ModelRect, PlanDisplayEntry, PlanDisplayList,
    PlanDisplayOptions, PlanLayer, PlanViewport, ResolvedPlanBackgroundImage,
};

fn image(pixel: u8) -> ResolvedPlanBackgroundImage {
    ResolvedPlanBackgroundImage {
        owner: BackgroundImageOwner::Home,
        content_key: "0".to_owned(),
        width_px: 2,
        height_px: 1,
        rgba8: vec![pixel, 2, 3, 255, 4, 5, 6, 255],
        pixel_scale_cm: 5.0,
        top_left_cm: Vec2::new(-10.0, -20.0),
        bounds_cm: ModelRect::new(Vec2::new(-10.0, -20.0), Vec2::new(0.0, -15.0)),
        opacity: 0.7,
        interpolation: ImageInterpolation::Bilinear,
    }
}

fn viewport() -> PlanViewport {
    PlanViewport::new(ModelRect::new(Vec2::ZERO, Vec2::new(100.0, 100.0)), 1.0)
}

#[test]
fn background_is_the_first_complete_display_entry() {
    let home = Home::default();
    let display = PlanDisplayList::from_home_with_background(
        &home,
        viewport(),
        &PlanDisplayOptions::default(),
        Some(image(1)),
    );

    assert!(display.is_layer_ordered());
    let mut entries = display.entries();
    let PlanDisplayEntry::BackgroundImage(background) = entries.next().unwrap() else {
        panic!("background must precede vector paint passes");
    };
    assert_eq!(background.layer, PlanLayer::BackgroundImage);
    assert_eq!(background.image.content_key, "0");
    assert_eq!(entries.next().unwrap().layer(), PlanLayer::Grid);
}

#[test]
fn background_contributes_to_bounds_and_canonical_identity() {
    let home = Home::default();
    let make_display = |pixel| {
        PlanDisplayList::from_home_with_background(
            &home,
            viewport(),
            &PlanDisplayOptions::default(),
            Some(image(pixel)),
        )
    };
    let first = make_display(1);
    let repeated = make_display(1);
    let changed_pixel = make_display(9);

    assert_eq!(first.canonical_bytes(), repeated.canonical_bytes());
    assert_eq!(first.canonical_hash64(), repeated.canonical_hash64());
    assert_ne!(first.canonical_hash64(), changed_pixel.canonical_hash64());
    assert_eq!(
        first.extend_model_bounds(ModelRect::new(Vec2::ZERO, Vec2::new(100.0, 100.0))),
        ModelRect::new(Vec2::new(-10.0, -20.0), Vec2::new(100.0, 100.0))
    );
}
