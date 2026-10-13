# 01: Establish viewport acceptance seams

**What to build:** Create the shared verification seams that let later tickets change the live renderer safely: an application workflow harness with a controllable fake Unreal peer, plus a repeatable packaged-viewer acceptance fixture that measures the current visible behavior before migration.

**Blocked by:** None (can start immediately).

**Status:** resolved

- [x] The fake Unreal peer can connect, receive a complete scene, acknowledge generations, publish health, simulate a missed generation, and simulate a restart through public bridge behavior.
- [x] Application workflow tests can open a representative Home Model, request a Scene Update, observe convergence, and observe renderer failure without reaching into private worker state.
- [x] The packaged-viewer fixture uses project-owned or redistributable assets and records GPU, driver, scene size, frame rate, update latency, embedding state, and renderer capabilities.
- [x] The fixture can run against the existing implementation and produces a documented baseline for later tickets.
- [x] Test helpers are reusable by the scene-update, fallback, import, save/open, and Asset Licence Review tickets.

## Answer

Added a public Live 3D Viewport workflow interface with an injectable Unreal peer adapter. The shared fake peer exercises Complete Scene delivery, health, generation acknowledgement, missed-generation recovery, failure, restart, and reconvergence through protocol-v3 behavior. Its first workflow test found and fixed a scheduler bug that suppressed a requested recovery snapshot.

Added a deterministic Home Model fixture with architecture and proxy furniture, a generated-fixture smoke workflow, and a packaged Unreal acceptance runner. The runner writes versioned JSON for the GPU, driver, scene size, frame telemetry, renderer capabilities, readiness time, and embedding state. The 2026-08-20 RTX 3080 Ti baseline is documented in `rust/tools/sh3d-unreal-acceptance/README.md`. Protocol-v3 State Update and Geometry Update latency remain explicitly unavailable until later tickets introduce those message classes and acknowledgements.
