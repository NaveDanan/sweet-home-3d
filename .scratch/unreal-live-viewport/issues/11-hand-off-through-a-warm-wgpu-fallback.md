# 11: Hand off through a warm wgpu fallback

**What to build:** Keep editing available through startup and renderer failure by maintaining a synchronized, idle wgpu scene and switching renderers only at safe convergence points.

**Blocked by:** 03: Stream host-authoritative camera State Updates; 09: Coalesce updates and enforce convergence.

**Status:** resolved

- [x] wgpu scene resources remain synchronized while Unreal is healthy, but the hidden wgpu viewport does not run a second continuous render loop.
- [x] The application displays wgpu immediately at startup and while Unreal prepares its first complete generation.
- [x] Handoff to Unreal occurs only when it is embedded, healthy, camera-matched, and converged.
- [x] A crash, hang, bridge failure, protocol failure, or embedding failure returns the visible viewport to wgpu within 500 ms.
- [x] Editing and camera navigation remain available while Unreal restarts in the background.
- [x] A recovered Unreal viewer cannot reclaim the viewport until it has restored and converged to the current generation.
- [x] Non-Windows platforms continue to use wgpu without attempting unsupported Unreal embedding.
- [x] Workflow and packaged tests cover startup, handoff, each failure class, restart, camera continuity, and recovered handoff.

## Answer

The wgpu renderer now prepares current scene resources through a non-painting callback while Unreal is visible. It remains the presented renderer during startup, restart, protocol or renderer failure, camera mismatch, non-convergence, and failed embedding. A 200 ms viewer heartbeat and 300 ms host observation watchdog leave polling and UI-scheduling margin inside the 500 ms fallback contract for a live-but-hung process. Unreal is first attached hidden and becomes visible only after the policy confirms embedding, health, camera match, and full generation convergence.

Because the existing edit and camera workflows continue feeding both synchronization paths, restart never blocks editing and a recovered viewer must catch up before reclaiming the panel. Unsupported platforms retain the normal wgpu path. Policy and public fake-peer workflows cover startup gating, protocol and peer failures, reconnect, current-camera continuity, and recovered convergence.
