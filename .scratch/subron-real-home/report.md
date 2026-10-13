# subron real-home verification — 2026-09-19

Tested `C:\Users\naved\OneDrive\Documents\our-new-home-v2.sh3d` through the Windows Computer Use plugin in the corrected desktop build, `rust/target/debug/sh3d-subron-retained.exe`.

## Result

Selected **Surroundings > subron**, confirmed the Blender neighborhood was visible behind the actual home, enlarged the 3D viewport to 1525 × 609, rotated the camera, selected Black base Sink, disabled its visibility, undid that edit, and rotated the camera again. The checkbox returned to checked, furniture models recovered after their asynchronous refresh, and the native renderer continued accepting camera updates without a failure overlay.

| Checkpoint | Scene sequence | Camera sequence | Mesh builds | Environment builds | Asset reloads |
| --- | ---: | ---: | ---: | ---: | ---: |
| Neighborhood loaded | 9 | 2 | 149 | 20 | 0 |
| Visibility edit | 12 | 3 | 149 | 20 | 0 |
| Undo settled | 16 | 3 | 149 | 20 | 0 |
| Camera after undo | 16 | 4 | 149 | 20 | 0 |

The 150-sample camera/idle observation (`final-timeline.json`, roughly 30 seconds) averaged 59.90 FPS. Maximum reported rolling p95 was 16.854 ms; maximum reported peak was 76.261 ms. This is a short interactive smoke test with idle time, not a sustained navigation benchmark. The final post-undo camera status was 60.00 FPS, p95 16.810 ms, connection negotiated, with no reported live rejection.

Furniture visibility and undo still temporarily replace home models with placeholders while the app refreshes its model cache. The surroundings remain visible, and native mesh/resource counters do not increase. This existing model-refresh behavior is a remaining responsiveness limitation.

## Fixes verified

- Added the surroundings to live architecture publication. Previously they appeared in standalone exports but were omitted from the live app's scene-object path.
- Cached decoded Blender geometry and placed geometry separately. Camera and ordinary home edits reuse the same placed scene; stable content-addressed native objects retain GPU meshes.
- Restricted forced surroundings publication to preset changes.
- Fixed a selection protocol mismatch: when 3D editing is disabled, the host must not send 2D selected roots without the corresponding 3D highlights. This previously caused the native renderer to reject the scene after editing.

The scene is prebuilt, retained 3D geometry. It is loaded and reused, but visible geometry is still drawn by the GPU each frame as the camera moves. It is not a frozen prerendered image or panorama.

## Automated checks

Passed: `cargo check -p sh3d-app`; app surroundings tests (2); scene reserved-area/geometry-cache test; Unreal architecture projection tests (2); disabled-3D-editing selection regression (observed failing before the fix, then passing); and existing furniture hierarchy/interaction projection test. Built the tested binary with `cargo rustc -p sh3d-app --bin sh3d-app -j 2 -- -o target/debug/sh3d-subron-retained.exe`.

## Evidence and file safety

`final-loaded.json`, `final-timeline.json`, `final-after-edit.json`, `final-after-undo.json`, and `final-after-camera.json` are from the final corrected run. Earlier `before-*`, `after-*`, and `fixed-*` measurements are diagnostic runs and must not be used as successful final evidence: the initial run omitted scenery, and a later run encountered the selection rejection.

The original home was not saved or overwritten. Its SHA256 before and after testing is `57C2B500EE43368DD493B687BF0D83ACE0F841D0A706329BB57FE94BE7EC57F0`. The tested app is left open with subron selected and the visibility edit undone; the surroundings/camera changes are unsaved.
