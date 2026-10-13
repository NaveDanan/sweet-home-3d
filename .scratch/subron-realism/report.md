# Subron realism work, September 20, 2026

The shipped Surroundings asset was rebuilt in Blender 5.2.2 across eight visual passes and checked in the packaged Unreal renderer and the desktop app through Computer Use. The final editable source, portable GLB, compressed runtime asset and previews are in `rust/assets/surroundings/subron/`.

The scene now has scanned plaster, cracked asphalt, paving, dry grass and bark, with normal maps and retained UVs. Roofs have curved tile courses. Windows sit in real wall openings, with reflective glass and slatted shutters. Gutters, downpipes, drainage grates, pavement joints and shaped cars add street detail. Nearby trees have branches and an original Blender-baked masked foliage atlas. Continuous terrain closes the horizon. Scans are bundled CC0 assets; author, source and checksum records are in `textures/sources.json`.

The result is a substantial realism improvement over the flat-color asset. Architecture remains procedural, parked cars are simplified, distant trees use coarse geometry, and the repeated buildings are still apparent. The captures do not establish photographic indistinguishability or a win against another model.

## Runtime changes

The asset carries PBR parameters, normal maps, UVs and two-sided foliage through scene projection and the existing renderer protocol. Geometry and textures are decoded once. Two recent placements have strong cache entries, and live views retain access through weak entries after eviction. Clipping uses stack triangle storage and avoids copying discarded mesh buffers. The bundled decoder has a 128 MiB expansion cap.

Homes without an explicit Site retain their ordinary ground inside the saved Surroundings opening. This fills the previous hole without changing the Home Model or creating a Site. Temporary scenery publications during home-asset loading also carry the textures.

| Final asset | Value |
| --- | ---: |
| Triangles | 797,430 |
| Material groups | 28 |
| Shared textures | 11 |
| Maximum texture dimension | 1,024 px |
| Compressed bundle | 26,239,782 bytes |
| Decoded bundle | 86,346,503 bytes |
| Cold decode and scene projection | 319.50 ms |
| Projection plus protocol-file export | 746.35 ms |

The load numbers measure the Surroundings fixture on this machine, not opening the complete furnished home. No network download is needed at runtime.

## Final verification

The host has an NVIDIA RTX 3080 Ti with 12 GiB VRAM and driver 591.86. The packaged Unreal renderer reported D3D12, hardware ray tracing, Lumen GI and reflections, hit lighting and virtual shadow maps. Nanite was disabled.

The final 30-second moving-camera replay at 1920 × 1080 passed acceptance with 1,812 frame samples: 60.00 average FPS, 16.79 ms p95, 16.83 ms p99 and 20.75 ms peak. No geometry updates, full-scene geometry rebuilds, texture-cache reloads or runtime shader compilations occurred during that replay. Evidence is `rust/target/subron-realism-complete-navigation.json`.

The separate 15-second capture run passed with 30 stationary 1080p images. Across 29 comparisons, maximum mean absolute RGB difference was 0.4262 on a 0–255 scale. At most 0.00791% of pixels changed by more than 16. Capture readback reduced average throughput to 57.05 FPS; its p95 was 16.81 ms. Evidence is `rust/target/subron-realism-complete-capture.json`. Its final image is copied to `rust/assets/surroundings/subron/preview-unreal.png`.

Ten distinct targeted tests passed: six Site integration tests, two shipped-asset unit tests and two app tests covering preset selection, Undo and retaining scenery objects through ordinary asset invalidation. Test logs end in `-complete.log` in this directory. The final app build succeeded. `git diff --check` passed for the changed files.

The broader `live_viewport_workflow` integration command did not run because Cargo attempted to replace the standard app executable held open by the user's existing session. That session was left running. The rebuilt app has a separate executable name.

## Desktop checks

Computer Use checked camera rotation, a furniture visibility edit and Undo on a copy of the furnished home during the visual passes. Settled viewport telemetry stayed around 60 FPS. The first edit overlapped asynchronous home-asset loading, increasing mesh builds from 160 to 188; Undo retained the 188 meshes. The reconnecting IPC session recovered to `negotiated`, although its telemetry retained a previous pipe error string.

The final build was opened again with the latest asset and ground fix. Computer Use verified the filled ground and rotated the view. It reported 1,513,977 triangles, 46 decoded textures and approximately 60 FPS at an internal 1710 × 720 resolution. See `final-home-status.json`.

An earlier restored layout had a very shallow 3D pane. The existing minimum-height policy made it render internally at roughly 5790 × 720 and reduced frame rate to roughly 38–48 FPS. The test copy was given a 1600 × 950 window with a larger 3D pane. That extreme-aspect-ratio limitation remains; the performance result is not a promise for every saved layout or GPU.

The original home file was never saved. Its SHA256 remained `95B4C280C56B287FFFE4D3303443747929F14EB615DA009F840D96CDCA999131`. Only the test copy's saved window layout was adjusted.

The completed app is `rust/target/debug/sh3d-subron-realistic.exe`, left open on `.scratch/subron-realism/test-home-normal-viewport.sh3d`. Select **Surroundings > subron** in a home to use the new asset. The rebuild commands and asset format are documented in the asset README.
