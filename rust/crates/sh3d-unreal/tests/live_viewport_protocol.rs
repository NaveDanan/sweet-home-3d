use sh3d_unreal::live_ipc::{
    HostMessage, InMemoryLiveIpcAdapter, LiveSceneBridge, LiveSceneConfig, ModelGeneration,
    SessionId, ViewportQuality, ViewportSequence, ViewportStateUpdate,
};

#[test]
fn viewport_state_updates_coalesce_to_the_newest_quality_and_surface_state() {
    let root = tempfile::tempdir().unwrap();
    let session = SessionId::from_bytes([0x31; 16]);
    let (adapter, peer) = InMemoryLiveIpcAdapter::pair(session);
    let mut bridge = LiveSceneBridge::open(LiveSceneConfig::new(
        session,
        root.path().to_path_buf(),
        Box::new(adapter),
    ))
    .unwrap();
    peer.connect();
    bridge.drain_events();
    let hello = peer.receive().unwrap().expect("host hello");
    peer.send(
        0,
        ModelGeneration::ZERO,
        sh3d_unreal::live_ipc::ViewerMessage::Hello {
            supported_versions: vec![1],
            selected_version: Some(1),
            applied: None,
        },
    )
    .unwrap();
    bridge.drain_events();
    while peer.receive().unwrap().is_some() {}

    bridge
        .submit_viewport(
            ModelGeneration(8),
            ViewportStateUpdate {
                viewport_sequence: ViewportSequence(1),
                quality: ViewportQuality::Interactive,
                visible: true,
                render_suspended: false,
                physical_size: [640, 360],
                internal_size: [1280, 720],
                convergence_gate: ModelGeneration(8),
                cut_walls: Vec::new(),
                hidden_objects: Vec::new(),
            },
        )
        .unwrap();
    bridge
        .submit_viewport(
            ModelGeneration(8),
            ViewportStateUpdate {
                viewport_sequence: ViewportSequence(2),
                quality: ViewportQuality::Settled,
                visible: true,
                render_suspended: false,
                physical_size: [640, 360],
                internal_size: [1280, 720],
                convergence_gate: ModelGeneration(8),
                cut_walls: Vec::new(),
                hidden_objects: Vec::new(),
            },
        )
        .unwrap();
    bridge.drain_events();

    let update = peer.receive().unwrap().expect("coalesced viewport update");
    let HostMessage::ViewportStateUpdate(update) = update.message else {
        panic!("expected viewport state update, got {:?}", update.message);
    };
    assert_eq!(update.viewport_sequence, ViewportSequence(2));
    assert_eq!(update.quality, ViewportQuality::Settled);
    assert_eq!(update.internal_size, [1280, 720]);
    assert!(peer.receive().unwrap().is_none());
    assert_eq!(hello.model_generation, ModelGeneration::ZERO);
}
