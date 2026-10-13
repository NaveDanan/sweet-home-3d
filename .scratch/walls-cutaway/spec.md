# Wall view control

Add `Walls cutaway` to the Rust main header. Cycle Full, Down, Cutaway,
then Full. It changes camera visibility without changing the Home Model or
the full wall geometry seen by shadows, sunlight and indirect light.

The [research](research.md) records six inspected reference screenshots and
the differences between Sims 3 and Sims 4. An optional preference question
was sent because the games differ. With no response, the implementation uses
the Sims 4 ordinary-house references: low solid traces, interior partitions
down, rear outer walls retained, doors visible in Cutaway and hidden in Down.
The sources do not disclose EA's proprietary renderer or exact timing.

## Implementation

- A `Walls cutaway` button in the main header stays outside the embedded
  Unreal window. Its isometric room icon shows full walls, rear walls only,
  or low wall outlines for the current mode. The tooltip names the current
  and next modes. It remains available when the ribbon is collapsed.
- Site setup stays in the Surroundings menu. The duplicate `Define Site`
  advisory above the 2D plan is removed.
- Cache enclosure topology from the actual walls. Split T junctions and
  intersections, and connect centerline gaps closed by wall thickness. Treat
  disconnected buildings independently. Retain open garden walls in Cutaway.
- Clip actual wall triangles at 12 cm above the level and triangulate the
  exposed cross section. This preserves thickness, joined footprints,
  curves and doorway gaps. Architectural low walls up to 120 cm stay full.
- Recompute the camera mask with a two-degree grazing-angle dead band.
  Keep geometry, textures and materials resident while cycling or orbiting.
- Keep ordinary furniture. Floor-level door/window openings count as doors;
  elevated openings follow their host wall. The Home Model shares one type
  for doors and windows, so this is an architectural interpretation.
- Down and Cutaway apply on the selected level, preserve full walls below,
  hide objects above, and hide the selected level's ceilings. Full restores
  the app's original level/ceiling presentation.
- Unreal receives wall masks in Viewport State Updates, independently of
  Model Generation. Hidden walls keep their opaque lighting copy. Traces
  never participate in shadows, GI or hardware ray tracing.
- The wgpu fallback changes per-object visibility in its existing storage
  buffer. The CPU fallback projects display geometry on its worker and keeps
  the original shadow scene.

## Verification

The read-only real-project checks use
`C:/Users/naved/OneDrive/Documents/our-new-home-v2.sh3d`.
Initial SHA-256: `6E765DDD8DABF4CF79A03370741A1262E391C4D5E18F15CD7EFD5D7DA3CBE11A`.

Architecture-only images from opposite viewpoints are in `checks/`. They
exposed missing centerline joins and verified the repaired enclosure logic.
The home has 31 walls; 27 ordinary walls lower in Down, while four low
boundary walls retain their designed height. Cutaway lowered 19 and 21 walls
from the two diagnostic viewpoints. Mask evaluation averaged 3.45 microseconds
over 3,600 orbit samples. This measures mask computation, not complete frame latency.

The Windows Computer Use helper failed to initialize with
`failed to write kernel assets: The system cannot find the path specified (os error 3)`.
Native input automation was stopped after the documented retry/reset path.
Rendering and protocol tests provide independent checks; native click testing
is not yet verified.

- 66 Rust Unreal bridge tests passed.
- 42 application workflow tests passed, including camera-only wall mode
  updates with no new model generation, mappings or Geometry Update.
- 60 renderer tests passed. The existing `real_home_background_gate_is_read_only`
  test failed because the current user home has no background image, unlike
  the fixture that test assumes. It was excluded from the subsequent renderer run.
- 10 GPU tests and 2 CPU-worker tests passed.
- 24 native Unreal automation tests passed on D3D12 with hardware ray tracing.
  The wall-lighting test now checks hidden full walls, solid traces, restored
  visibility and unchanged static-mesh/ray-tracing resource counts.
- The real-home GPU check rendered 700,432 triangles at 1280 by 960. Down and
  Cutaway produced distinct images; returning to Full restored identical
  pixels. Vertex, texture and transform-buffer identities stayed unchanged.
  A 72-frame orbit averaged 2.974 ms per rendered frame including readback.
  Mode-change render/readback samples were 3.410 ms and 2.324 ms. These are
  wgpu diagnostic measurements, not native Unreal frame timings.
- Shipping BuildCookRun passed and includes all ten runtime materials.
  Installed under `Packaged/Windows`; the previous package is preserved at
  `Packaged/Windows-before-walls-cutaway-20260928`.
  Shipping executable SHA-256:
  `320F925B62F6BEF5F21C4841F886AD2D513E3BED9516F933B04F1E2B65D950AC`.
- Built the Rust desktop executable and opened the user's home. The installed
  native renderer negotiated successfully and reached Settled Quality at
  Model Generation 2, with 176 Scene Objects and 1,500,733 triangles. D3D12,
  hardware ray tracing, Lumen reflections and hit lighting were active.
  The final sample reported 60.01 FPS and a 16.99 ms p95 frame time.
  The source home's SHA-256 remains identical to the value above.

The furnished GPU previews are `checks/gpu-full.png`, `checks/gpu-down.png`,
and `checks/gpu-cutaway.png`. These verify display geometry; the native tests
separately verify that hidden full-height walls remain in lighting.

## Header placement update

Moved the control beside the Unreal switch in the main header, with a room
icon drawn from the current wall mode and the name `Walls cutaway`. The
header reserves space for the button and allows menus to scroll in narrow
windows. Removed the Site advisory row from the 2D view; the Surroundings
menu still offers Define Site or Edit Site.

All four existing header tests passed, and the desktop executable built.
The open application retained its running executable, renamed to
`rust/target/debug/sh3d-app-before-header-controls-20260928.exe`; the updated
build is at `rust/target/debug/sh3d-app.exe`. Restart the open application to
load it. Native click testing was not performed for this layout change.
