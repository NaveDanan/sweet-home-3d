use sh3d_unreal::live_ipc::{ModelGeneration, Sha256Digest};
use sh3d_unreal::live_runtime::{
    CacheAccess, LiveResource, LiveViewportObservation, LiveViewportPolicy, PresentationRenderer,
    QualityMode, UpdateLatencyClass, VisualAssetResidencyCache,
};
use std::{
    collections::BTreeSet,
    time::{Duration, Instant},
};

fn resources(ids: &[&str]) -> BTreeSet<LiveResource> {
    ids.iter()
        .map(|id| LiveResource::SceneObject((*id).to_owned()))
        .collect()
}

#[test]
fn mixed_generations_stay_interactive_and_report_lagging_identities() {
    let started = Instant::now();
    let mut policy = LiveViewportPolicy::new(started);
    policy.observe(
        started,
        LiveViewportObservation::requested(
            ModelGeneration(7),
            resources(&["chair", "wall"]),
            UpdateLatencyClass::Geometry,
        ),
    );
    policy.acknowledge(
        ModelGeneration(7),
        &LiveResource::SceneObject("chair".into()),
    );
    policy.observe(
        started,
        LiveViewportObservation::unreal(false, false, true, false),
    );

    let within_budget = policy.decision(started + Duration::from_millis(249));
    assert!(!within_budget.converged);
    assert!(!within_budget.mixed_generation_over_budget);
    assert_eq!(within_budget.quality, QualityMode::Interactive);
    assert_eq!(within_budget.lagging, resources(&["wall"]));

    policy.observe(
        started + Duration::from_millis(250),
        LiveViewportObservation::interaction(),
    );

    let overdue = policy.decision(started + Duration::from_millis(251));
    assert!(overdue.mixed_generation_over_budget);

    policy.acknowledge(
        ModelGeneration(7),
        &LiveResource::SceneObject("wall".into()),
    );
    assert!(
        policy
            .decision(started + Duration::from_millis(252))
            .converged
    );
}

#[test]
fn a_generation_that_never_becomes_usable_is_diagnosed_after_its_budget() {
    let started = Instant::now();
    let mut policy = LiveViewportPolicy::new(started);
    policy.observe(
        started,
        LiveViewportObservation::requested(
            ModelGeneration(9),
            resources(&["chair", "wall"]),
            UpdateLatencyClass::Geometry,
        ),
    );
    policy.observe(
        started,
        LiveViewportObservation::unreal(false, false, false, false),
    );

    let overdue = policy.decision(started + Duration::from_millis(251));
    assert!(overdue.mixed_generation_over_budget);
    assert_eq!(overdue.lagging, resources(&["chair", "wall"]));
}

#[test]
fn state_updates_use_the_100_ms_convergence_budget() {
    let started = Instant::now();
    let mut policy = LiveViewportPolicy::new(started);
    policy.observe(
        started,
        LiveViewportObservation::requested(
            ModelGeneration(8),
            resources(&["chair", "wall"]),
            UpdateLatencyClass::State,
        ),
    );
    policy.observe(
        started,
        LiveViewportObservation::unreal(false, false, true, false),
    );
    policy.acknowledge(
        ModelGeneration(8),
        &LiveResource::SceneObject("chair".into()),
    );

    assert!(
        !policy
            .decision(started + Duration::from_millis(100))
            .mixed_generation_over_budget
    );
    assert!(
        policy
            .decision(started + Duration::from_millis(101))
            .mixed_generation_over_budget
    );
}

#[test]
fn superseded_generation_discards_obsolete_acknowledgements() {
    let started = Instant::now();
    let mut policy = LiveViewportPolicy::new(started);
    policy.observe(
        started,
        LiveViewportObservation::requested(
            ModelGeneration(4),
            resources(&["chair"]),
            UpdateLatencyClass::State,
        ),
    );
    policy.observe(
        started,
        LiveViewportObservation::unreal(false, false, true, false),
    );
    policy.observe(
        started + Duration::from_millis(10),
        LiveViewportObservation::requested(
            ModelGeneration(5),
            resources(&["chair"]),
            UpdateLatencyClass::State,
        ),
    );

    policy.acknowledge(
        ModelGeneration(4),
        &LiveResource::SceneObject("chair".into()),
    );
    assert!(
        !policy
            .decision(started + Duration::from_millis(20))
            .converged
    );

    policy.acknowledge(
        ModelGeneration(5),
        &LiveResource::SceneObject("chair".into()),
    );
    assert!(
        policy
            .decision(started + Duration::from_millis(21))
            .converged
    );
}

#[test]
fn settled_scene_quality_survives_camera_navigation() {
    let started = Instant::now();
    let mut policy = LiveViewportPolicy::new(started);
    policy.observe(
        started,
        LiveViewportObservation::requested(
            ModelGeneration(2),
            resources(&["room"]),
            UpdateLatencyClass::State,
        ),
    );
    policy.acknowledge(
        ModelGeneration(2),
        &LiveResource::SceneObject("room".into()),
    );
    policy.observe(
        started,
        LiveViewportObservation::unreal(false, false, true, false),
    );

    assert_eq!(
        policy
            .decision(started + Duration::from_millis(249))
            .quality,
        QualityMode::Interactive
    );
    assert_eq!(
        policy
            .decision(started + Duration::from_millis(250))
            .quality,
        QualityMode::Settled
    );

    policy.observe(
        started + Duration::from_millis(300),
        LiveViewportObservation::interaction(),
    );
    policy.observe(
        started + Duration::from_millis(300),
        LiveViewportObservation::unreal(false, false, false, false),
    );
    assert_eq!(
        policy
            .decision(started + Duration::from_millis(300))
            .quality,
        QualityMode::Settled
    );
}

#[test]
fn panel_visibility_controls_render_suspension_and_the_720_pixel_floor() {
    let started = Instant::now();
    let mut policy = LiveViewportPolicy::new(started);
    policy.observe(started, LiveViewportObservation::panel(true, 640, 360));
    let visible = policy.decision(started);
    assert!(!visible.render_suspended);
    assert_eq!(visible.internal_size, [1280, 720]);

    policy.observe(
        started + Duration::from_millis(1),
        LiveViewportObservation::panel(true, 100, 100),
    );
    assert_eq!(
        policy
            .decision(started + Duration::from_millis(1))
            .internal_size,
        [720, 720]
    );

    policy.observe(
        started + Duration::from_millis(2),
        LiveViewportObservation::panel(false, 640, 360),
    );
    assert!(
        policy
            .decision(started + Duration::from_millis(2))
            .render_suspended
    );
}

#[test]
fn wgpu_gates_initial_and_recovered_handoffs_without_thrashing_during_updates() {
    let started = Instant::now();
    let mut policy = LiveViewportPolicy::new(started);
    policy.observe(
        started,
        LiveViewportObservation::requested(
            ModelGeneration(3),
            resources(&["home"]),
            UpdateLatencyClass::Geometry,
        ),
    );
    policy.observe(
        started,
        LiveViewportObservation::unreal(true, true, false, true),
    );
    assert_eq!(
        policy.decision(started).presentation,
        PresentationRenderer::Wgpu
    );

    policy.acknowledge(
        ModelGeneration(3),
        &LiveResource::SceneObject("home".into()),
    );
    assert_eq!(
        policy.decision(started).presentation,
        PresentationRenderer::Wgpu
    );

    policy.observe(
        started,
        LiveViewportObservation::unreal(true, true, true, true),
    );
    assert_eq!(
        policy.decision(started).presentation,
        PresentationRenderer::Unreal
    );

    policy.observe(
        started + Duration::from_millis(1),
        LiveViewportObservation::unreal(true, true, false, true),
    );
    assert_eq!(
        policy
            .decision(started + Duration::from_millis(1))
            .presentation,
        PresentationRenderer::Unreal
    );

    policy.observe(
        started + Duration::from_millis(2),
        LiveViewportObservation::requested(
            ModelGeneration(4),
            resources(&["home"]),
            UpdateLatencyClass::Geometry,
        ),
    );
    assert_eq!(
        policy
            .decision(started + Duration::from_millis(2))
            .presentation,
        PresentationRenderer::Unreal
    );

    policy.observe(
        started + Duration::from_millis(3),
        LiveViewportObservation::unreal(false, true, false, true),
    );
    assert_eq!(
        policy
            .decision(started + Duration::from_millis(3))
            .presentation,
        PresentationRenderer::Unreal
    );

    policy.observe(
        started + Duration::from_millis(4),
        LiveViewportObservation::unreal(false, false, false, true),
    );
    assert_eq!(
        policy
            .decision(started + Duration::from_millis(4))
            .presentation,
        PresentationRenderer::Wgpu
    );

    policy.observe(
        started + Duration::from_millis(5),
        LiveViewportObservation::unreal(true, true, true, true),
    );
    assert_eq!(
        policy
            .decision(started + Duration::from_millis(5))
            .presentation,
        PresentationRenderer::Wgpu
    );

    policy.acknowledge(
        ModelGeneration(4),
        &LiveResource::SceneObject("home".into()),
    );
    assert_eq!(
        policy
            .decision(started + Duration::from_millis(6))
            .presentation,
        PresentationRenderer::Unreal
    );
}

#[test]
fn renderer_disconnect_clears_prior_acknowledgements_and_presentation() {
    let started = Instant::now();
    let mut policy = LiveViewportPolicy::new(started);
    policy.observe(
        started,
        LiveViewportObservation::requested(
            ModelGeneration(3),
            resources(&["home"]),
            UpdateLatencyClass::Geometry,
        ),
    );
    policy.acknowledge(
        ModelGeneration(3),
        &LiveResource::SceneObject("home".into()),
    );
    policy.observe(
        started,
        LiveViewportObservation::unreal(true, true, true, true),
    );
    assert_eq!(
        policy.decision(started).presentation,
        PresentationRenderer::Unreal
    );

    policy.renderer_disconnected(started + Duration::from_millis(1));
    let disconnected = policy.decision(started + Duration::from_millis(1));
    assert_eq!(disconnected.presentation, PresentationRenderer::Wgpu);
    assert!(!disconnected.converged);

    policy.observe(
        started + Duration::from_millis(2),
        LiveViewportObservation::unreal(true, true, true, true),
    );
    assert_eq!(
        policy
            .decision(started + Duration::from_millis(2))
            .presentation,
        PresentationRenderer::Wgpu
    );
}

#[test]
fn live_assets_are_pinned_and_unused_assets_evict_lru_then_reload_from_disk() {
    let gib = 1024_u64 * 1024 * 1024;
    let mut cache = VisualAssetResidencyCache::new(10 * gib);
    let first = Sha256Digest::of(b"first");
    let second = Sha256Digest::of(b"second");
    let live = Sha256Digest::of(b"live");

    cache.insert(first, 2 * gib, true);
    cache.insert(second, 2 * gib, true);
    cache.insert(live, 2 * gib, true);
    cache.set_live_assets([live]);

    let diagnostics = cache.diagnostics();
    assert!(diagnostics.resident_bytes <= diagnostics.budget_bytes + 2 * gib);
    assert!(diagnostics.pinned.contains(&live));
    assert!(!diagnostics.evicted.contains(&live));
    assert_eq!(diagnostics.evicted.first(), Some(&first));

    assert_eq!(cache.access(first), CacheAccess::ReloadedFromDisk);
    assert!(cache.diagnostics().reloaded.contains(&first));
}

#[test]
fn identical_content_is_uploaded_once_and_reused() {
    let mut cache = VisualAssetResidencyCache::new(1024);
    let asset = Sha256Digest::of(b"shared geometry and material family");
    assert_eq!(cache.insert(asset, 128, true), CacheAccess::Uploaded);
    assert_eq!(cache.insert(asset, 128, true), CacheAccess::Reused);
    assert_eq!(cache.diagnostics().resident.len(), 1);
    assert_eq!(cache.diagnostics().reuse_count, 1);
}

#[test]
fn target_scale_keeps_every_live_asset_pinned_and_bounds_unused_residency() {
    let mib = 1024_u64 * 1024;
    let mut cache = VisualAssetResidencyCache::new(8 * 1024 * mib);
    let live = (0_u32..2_000)
        .map(|index| Sha256Digest::of(&index.to_le_bytes()))
        .collect::<Vec<_>>();
    cache.set_live_assets(live.iter().copied());
    for id in &live {
        cache.insert(*id, mib, true);
    }
    for index in 2_000_u32..5_000 {
        cache.insert(Sha256Digest::of(&index.to_le_bytes()), mib, true);
    }

    let diagnostics = cache.diagnostics();
    assert!(live.iter().all(|id| diagnostics.resident.contains(id)));
    assert!(diagnostics.resident_bytes <= diagnostics.budget_bytes);
    assert_eq!(diagnostics.pinned.len(), 2_000);
    assert!(!diagnostics.evicted.is_empty());
}
