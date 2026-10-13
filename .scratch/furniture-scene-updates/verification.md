# Furniture viewport updates

Test input: a byte-identical copy of `C:\Users\naved\OneDrive\Documents\our-new-home-v2.sh3d`.
The original was not saved or changed. SHA-256 before and after testing:
`013A03F78838894E14E3BB2732233E50D4E9BD7B3674F0350DE828EE15E7DDF8`.

## Diagnosis and changes

- Furniture movement and drag completion discarded every loaded model and texture, publishing a gray proxy scene before reloading the complete home. Ordinary edits now retain the last complete assets.
- Position, orientation, dimensions, mirroring and compatible appearance changes update furniture state while retaining architecture and decoded assets. Plan previews use this path before mouse release, including cancellation and undo.
- WGPU retains its vertex/index buffers and texture atlas. Placement changes use per-object GPU transforms; appearance changes update only the affected vertex range. CPU photo/print consumers explicitly materialize current world-space geometry.
- Unreal prepares ordinary transform updates synchronously from shared resources. The previous asynchronous path could reject every intermediate result during a continuous drag. Shared mesh identities also avoid scanning all vertices during comparisons.
- Geometry/texture changes still take the asset/geometry path where required (for example wall openings or new texture content), while keeping the complete scene visible during preparation.

## Automated verification

- The new furniture-nudge regression failed before the fix because movement discarded WGPU models; it passes after the fix.
- Real input: 1,499,373 triangles. Twelve ordinary host-side movement updates took approximately 1–2.6 ms each. These are host update timings, not end-to-end frame rates.
- 36 live move/rotation/resize preview positions reached the retained scene caches before commit. Dialog position, rotation, width, mirroring, shininess, color, cancellation and undo also passed. CPU snapshot materialization was checked after the state edits.
- App binary tests: 306 passed, 3 ignored. Live viewport workflow: 41 passed. Run serially; the initial concurrent app test process terminated with a native access violation.
- Furniture model/state/scene/site tests: 30 passed, with two fixture-dependent tests explicitly excluded after their missing-object assertions failed.
- Unreal library tests: 54 passed.
- New Unreal continuous-preview regression checks 36 immediate state projections, including resizing, against fresh projections without starting a preparation worker.
- GPU differential regression checks moved/resized/mirrored/recolored/shiny output against fresh GPU output, retained buffers/atlas, and restoration after intermediate state edits.
- Final GPU suite: 9 passed, including shader validation and individual material edits. Final workspace check, including test targets, passed.

## Computer Use

Used the Computer Use plugin on separate test app instances with the copied home. The user's original running app and its unsaved document were preserved.

- WGPU: position dialog, 2D move, resize, rotation, and undo kept detailed geometry present. Logs reported updates to the edited furniture rather than another complete scene upload.
- Final WGPU shader path: move, resize and rotation each uploaded 144 bytes of transform state and **zero vertex bytes**. Recorded interaction frames were 16.717, 15.973 and 16.318 ms respectively, with host UI work around 2–2.5 ms. This is a short local sample, not a frame-rate guarantee for all hardware or scenes.
- Unreal: position dialog and plan dragging produced object-state updates. Mesh builds stayed at 167, texture decodes at 46, ray-tracing builds at 167, geometry publications at 1 (initial detailed assets), and full-scene rebuilds at 0.
- Final Unreal session: actual 2D move, resize and rotation advanced the object-state sequence from 0 to 3. Geometry updates and full-scene rebuilds stayed at 0; static mesh builds stayed at 140, texture decodes at 46 and ray-tracing geometry builds at 140. Host interaction frames took 5.9–8.5 ms; these exclude Unreal's own render-frame timing. Before/after status snapshots are saved beside this report.

## Build and handoff

- The rebuilt executable is `rust/target/debug/sh3d-app.exe`. Workspace checking, the final nine GPU tests, the continuous-preview regression, the real-home regression and the executable build passed after the final transform implementation.
- Separate test processes were closed without saving the scratch home. The original running Rust app remains open with its unsaved document and old code; save that document and restart the rebuilt executable to use the fix. Its previous executable is retained as `rust/target/debug/sh3d-app-running-20260927.exe` while the old process is alive.

## Broader suite limitations

The broad scene/render suites are not wholly green. Their failures include assumptions about objects or images absent from the current user home and mismatched pinned environment/raster hashes. No golden values or user files were changed to silence them:

- `real_home_background_gate_is_read_only`
- `real_fixture_model_projection_is_read_only_and_repeatable`
- `immutable_real_multipart_texture_resolves_and_rasterizes`
- `parallel_and_serial_real_environment_are_byte_identical`
- `immutable_real_preview_point_specular_and_shadow_gate_is_repeatable`
- `ground_and_sky_meshes_follow_r9047_dimensions_and_orientation`
- `immutable_real_environment_projection_is_repeatable`
- `supplied_real_home_fixture_resolves_one_obj_without_mutating_archive`
- `supplied_real_home_applies_saved_door_opening_transformations`

See the adjacent test logs for exact assertions. Tests of the supplied home added for this fix read the current file instead of assuming historical contents.
