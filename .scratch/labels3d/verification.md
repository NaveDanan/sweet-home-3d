# 3D label visibility verification — 2026-09-22

The model already saved `pitch` when Visible in 3D was checked, but the scene
graph, raster projection and native live object projection omitted labels.
Added transparent double-sided label planes with installed fonts, shaping,
multiline alignment, bold/italic, color/outline, angle, pitch, elevation and
level visibility. Font discovery is shared with the plan; text images are cached
independently of placement and bounded to 32 MiB / 128 entries.

Label dialogs and their undo/redo no longer invalidate model or plan image
assets. Text style changes use the same lightweight asset invalidation path.
Native architecture projection skips unrelated furniture textures. Native PNG
conversion corrects the label texture's vertical origin.

## Passing checks

- `cargo test -p sh3d-app --bin sh3d-app`: 302 passed, 2 existing manual tests ignored.
- `cargo test -p sh3d-unreal --lib`: 54 passed.
- `cargo test -p sh3d-render --test labels3d`: 4 passed, including actual pixel visibility from both sides, transparent background, orientation, placement and appearance.
- `cargo test -p sh3d-scene --test scene_graph`: 9 passed. The real fixture node-count assertion now includes labels.
- `cargo test -p sh3d-app --lib system_fonts`: 1 passed.
- Final `cargo build -p sh3d-app` succeeded. Focused diff whitespace check passed.

370 tests in these selected suites passed. This is not a claim that the entire
workspace suite is green.

## Computer Use

Launched a separate rebuilt app with `visible-text.sh3d`, preserving the user's
older unsaved window. Verified horizontal blue bold Arial and vertical red italic
Times New Roman in WGPU fallback and native Unreal. The plan-only label stays
absent in 3D. The initial Unreal check caught upside-down text and was repeated
after correcting texture orientation.

Used the 2D right-click Modify texts action, unchecked Visible in 3D, applied,
and observed the native label disappear. Undo restored it. Native telemetry
reported one object upsert, three objects retained, zero full-scene geometry
rebuilds, and no increase in static mesh resource builds on undo. Settled test
scene: approximately 60 FPS, 16.8 ms p95 frame time. This measures the small test
scene, not a worst-case home or end-to-end edit latency.

Evidence: `fallback-visible.png`, `native-visible.png`, `native-hidden.png`, and
`native-undo-status.json`. The running tested build is `sh3d-label-final.exe`;
the standard executable is `rust/target/debug/sh3d-app.exe`.

## Broader checks and limitations

Broader suites reported failures outside the label assertions: the local real
fixture no longer declares the expected background image, its plan asset mode
differs, and existing environment/mesh/raster golden values differ. Logs are
`../labels3d-regression-tests.log`, `../labels3d-regression-filtered.log`,
`../labels3d-scene-final.log`, and `../labels3d-raster-targeted.log`. Those
expectations were not changed to manufacture passing results.

Observed a separate native viewport issue below 720 physical pixels in height:
the 720-pixel minimum internal viewport is cropped rather than scaled into the
smaller child window. Enlarging the 3D pane showed the complete scene. This is
independent of label generation and remains outside this fix.
