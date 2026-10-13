# Wall transparency controls visibility only

The wall transparency slider helps the user see between rooms. Shadows and
bounced light must behave as they do with zero wall transparency, including
when the wall is completely invisible to the camera. Openings and actual glass
keep their existing behavior.

## Implementation

The Live 3D Viewport gives each wall a hidden lighting component sharing the
camera component's mesh and transform. Its material never receives the global
wall transparency override. Real material edits update both materials. Object
visibility and deletion also update the lighting component.

Lumen screen traces are disabled while hardware hit lighting is active. They
would otherwise sample the camera's transparent walls and bypass the opaque
lighting geometry. Unreal requires RenderInMainPass to remain enabled for ray
tracing eligibility, so the lighting component instead uses HiddenInGame,
CastHiddenShadow, and AffectIndirectLightingWhileHidden.

## Verification

The `SweetHome3D.LiveViewport.Environment.WallTransparencyPreservesOpaqueLighting`
automation test drives the real scene-object creation, material binding, and
environment/material update code. Before the fix it failed with:

```text
Expected 'see-through wall keeps one opaque shadow and bounce surface' to be 1, but it was 0.
```

The final test covers transparent startup, opaque and fully transparent
endpoints, repeated slider changes, wall color/roughness edits, level
visibility, selection, deletion, and unchanged mesh/ray-tracing resources.
With D3D12 enabled, it also checks the actual lighting render proxy's hardware
ray tracing and Lumen eligibility.

- `cargo test -p sh3d-unreal`: 66 passed.
- Unreal `Automation RunTests SweetHome3D.LiveViewport`: 24 passed on D3D12,
  with `r.Lumen.HardwareRayTracing 1` and an RTX 3080 Ti.
- Editor build passed.
- The Rust export regression also covers 100% wall transparency and confirms
  unchanged geometry, bindings, and payloads.
- Shipping BuildCookRun passed with the explicit Environment, Materials, and
  Maps cook directories used by `Scripts/Package.ps1`. The package includes all
  ten runtime material assets.
- Installed the package and restarted only the renderer. The existing Rust
  app reconnected with Model Generation 13, 137 Scene Objects, and 1,499,397
  triangles. Settled Quality, hardware ray tracing, Lumen GI/reflections, and
  hit lighting were active; the sampled frame rate was 60.05 FPS.

The previous package is preserved under
`rust/unreal/SweetHome3DUnreal/Packaged/Windows-before-wall-lighting-20260927`.
The Rust app and its open Home Model stayed running throughout installation.

Logs are stored alongside this file and ignored by Git. The regression logs
are `regression-red.log` and `regression-gpu-green.log`.
