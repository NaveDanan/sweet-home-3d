use glam::Vec2;
use sh3d_core::{Home, Site};
use sh3d_render::{
    ModelRect, PlanDisplayList, PlanDisplayOptions, PlanViewport, PrimitiveGeometry,
};
#[test]
fn site_boundary_dimensions_and_visibility_are_shared_by_plan_exports() {
    let mut home = Home::default();
    home.site = Some(Site {
        width: 1500.0,
        depth: 2400.0,
        x: 100.0,
        y: 200.0,
        angle: 0.3,
        ..Site::default()
    });
    let viewport = PlanViewport::new(
        ModelRect::new(Vec2::splat(-3000.0), Vec2::splat(3000.0)),
        0.2,
    );
    let options = PlanDisplayOptions::default();
    let list = PlanDisplayList::from_home(&home, viewport, &options);
    assert!(list.primitives().iter().any(|p| {
        p.source.is_none()
            && p.style
                .stroke
                .as_ref()
                .is_some_and(|s| !s.dash_pattern_cm.is_empty())
    }));
    assert!(
        list.primitives()
            .iter()
            .any(|p| matches!(&p.geometry,PrimitiveGeometry::Text{value,..} if value=="15.00 m"))
    );
    assert!(list.primitives().iter().any(|p| {
        p.style
            .stroke
            .as_ref()
            .is_some_and(|s| s.color.0 >> 24 == 0x50)
    }));
    home.site.as_mut().unwrap().visible = false;
    let hidden = PlanDisplayList::from_home(&home, viewport, &options);
    assert!(!hidden.primitives().iter().any(|p| {
        p.source.is_none()
            && p.style
                .stroke
                .as_ref()
                .is_some_and(|s| !s.dash_pattern_cm.is_empty())
    }));
}
