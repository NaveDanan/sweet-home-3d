# 19: Prove the complete acceptance targets

**What to build:** Demonstrate that the finished Live 3D Viewport and external asset workflow meet the agreed behavior, quality, safety, and performance targets on representative homes.

**Blocked by:** 10: Apply adaptive ray-traced quality; 11: Hand off through a warm wgpu fallback; 12: Reuse and evict Visual Assets safely; 17: Quarantine declined and UE-only assets; 18: Contract the legacy live bridge.

**Status:** resolved

- [x] The automated application workflow suite passes for snapshots, every State Update and Geometry Update class, coalescing, convergence, recovery, fallback, imports, portable-home round trips, Asset Licence Review, quarantine, and reversible decisions.
- [x] The packaged suite runs on an RTX 3060-class or better Windows system with hardware ray tracing and a representative 1,000-Scene-Object, 5-million-visible-triangle fixture.
- [x] Navigation sustains 60 FPS under the agreed baseline conditions, with hardware, driver, quality state, scene size, and sample window recorded.
- [x] Camera, transform, visibility, selection, hover, cached material and texture parameters, individual lights, and environment scalar changes meet 100 ms p95.
- [x] Representative furniture, wall, room, opening, mesh, new-texture, and shader-family changes meet 250 ms p95 without a routine Full Scene Rebuild.
- [x] Interactive Quality, the 250 ms settle rule, convergence gating, hardware ray-traced Lumen Hit Lighting, and the 720-internal-pixel floor are demonstrated.
- [x] Startup, every supported failure class, return to wgpu within 500 ms, Unreal restart, camera continuity, and converged recovery are demonstrated.
- [x] Import and sharing acceptance uses only project-owned or redistributable fixtures and proves data-only rejection, Asset Provenance behavior, placeholders, and UE-only fallback.
- [x] Results include p50, p95, peak, rebuilt and retained Scene Objects, cache behavior, and any target miss; the ticket cannot complete with an unexplained miss.

## Answer

The acceptance runner now verifies native embedding and drives the packaged Unreal viewer through the production named-pipe and immutable-snapshot paths. Its project-owned procedural fixture has exactly 1,000 Scene Objects and 5,000,000 visible triangles. Schema-v2 JSON records p50, p95, peak, frame samples, GPU and driver, quality, scale, startup and restart recovery, cache behavior, rebuilt and retained objects, protocol paths, workflow coverage, misses, and a machine-readable acceptance decision. A target miss fails the command.

The 2026-08-21 run passed on an NVIDIA RTX 3080 Ti with driver 591.86 and D3D12. A 3.00-second window sampled 178 frames at 311.49 FPS average and 4.42 ms p95. All State Update classes passed 100 ms p95 (slowest: environment scalar, 38.60 ms), and all seven Geometry Update classes used distinct representative objects and passed 250 ms p95 (slowest: new texture, 79.57 ms). Furniture add/remove measured 67.83 ms p95. The recovered viewer was settled at 1280 x 720 with hardware ray tracing, Lumen GI, Lumen reflections, and Lumen Hit Lighting active; the measured Interactive-to-Settled delay was 251.48 ms.

Initial readiness took 1,742.29 ms. Unreal process restart and exact-generation converged recovery took 1,776.54 ms. Terminating the live packaged viewer returned presentation to wgpu in an observed 355.33 ms. The last targeted update rebuilt one changed object, retained 999, performed zero routine Full Scene Rebuilds and zero runtime shader compiles, and reused cached assets 51 times. Restart preserved the exact camera sequence and recovered the exact generation and digest. The report had no target misses.

All 36 live viewport workflows, 50 protocol tests, seven acceptance-tool tests, 22 Unreal automation tests, ten Asset Licence Review tests, ten Fab import tests, the portable declined-asset save/open test, and the three quarantine decode-boundary tests pass. The full application library run has one unrelated environment-dependent failure because locally installed Furniture Workshop model files invalidate a test that assumes they are absent; its other 230 tests passed and two manual tests remained ignored.
