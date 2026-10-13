# 18: Contract the legacy live bridge

**What to build:** Remove the superseded polling and world-space live-update path after every scene producer uses the new Scene Object protocol, while keeping complete snapshots for recovery.

**Blocked by:** 09: Coalesce updates and enforce convergence; 11: Hand off through a warm wgpu fallback; 12: Reuse and evict Visual Assets safely.

**Status:** resolved

- [x] Routine live Scene Updates no longer depend on manifest polling or whole-scene world-space triangle publication.
- [x] Furniture, architecture, materials, textures, lights, environment, camera, selection, and hover all use the versioned Scene Object protocol.
- [x] Complete versioned file snapshots remain supported for initial recovery, missed-generation recovery, diagnostics, and explicit live-channel fallback.
- [x] Unsupported legacy or future protocol versions fail clearly and activate the normal fallback rather than producing a partial Unreal scene.
- [x] Temporary compatibility branches and duplicate live-update state are removed only after no producer or test depends on them.
- [x] Process supervision, payload cleanup, crash recovery, and deterministic shutdown continue to work.
- [x] The acceptance harness proves there is one live update path and one recovery snapshot path.

## Answer

The application now publishes one versioned Scene Object stream for routine live changes. Complete publications carry object, projection, environment, and light state directly in memory instead of writing a manifest or repacking the home as world-space triangle groups. Camera, selection, and hover continue through their typed protocol messages. Immutable, versioned snapshot payloads remain available for startup and recovery when a generation is missed or the live channel must be restored.

The Unreal endpoint no longer starts a manifest timer, loads legacy scene or camera files, or accepts a parallel legacy authority path. Unsupported protocol versions leave the endpoint unusable and enter the normal recovery/fallback flow. The obsolete polling smoke executable, duplicate acknowledgement state, compatibility filtering, and legacy status branches were removed. Parent-process supervision now runs independently in the actor tick, preserving crash detection and deterministic shutdown.

Formatting and focused Rust checks pass: 35 public live-workflow tests, 49 protocol tests, and 15 application unit tests. Unreal compiled and linked the changed module, and all 22 `SweetHome3D.LiveViewport` automation tests passed. UnrealBuildTool's final metadata step remains blocked by an existing memory-mapped `.uhttimestamps` file in the user's open editor state; compilation, linking, and the subsequent automation run completed successfully.
