# Define Site implementation and verification

2026-09-19. Tested build: `rust/target/debug/sh3d-define-site-final.exe`.

## Using the feature

Open **Surroundings > Define Site...**. A banner also offers this action for homes without a Site. Enter width and depth in the configured unit, center offsets relative to the house plan bounds, and rotation. Corner and edge handles resize; the center handle moves; the inner top handle rotates. The area updates with the draft. Apply commits one undoable change. Cancel leaves the Site unchanged. If objects would become Off-Site, the editor lists them and asks the user to accept the boundary or revert. Edit Site also offers deletion and boundary visibility.

A Site is optional first-class Home data, written as a `site` element in Home.xml. It applies across levels. The existing Java-only round-trip limitation from ADR-0005 remains. The shared core partition filters walls, rooms and furniture before scene geometry and model loading. Furniture groups are atomic. Straddling objects remain whole. Plan content remains editable and Off-Site content is dimmed. The shared drawing list includes dashed boundaries, metric/imperial dimensions and grid dimming.

The subron terrain was rebuilt in Blender with continuous ground, replacing the fixed 40 m hole. Runtime clipping uses the actual rotated Site and preserves authored scale. The home's ground and background-image meshes are clipped inside the Site. Surroundings placements remain cached across ordinary edits and camera movement.

## Verification

- `cargo check -p sh3d-app`: passed during implementation; final executable built successfully.
- Core and command Site tests: 2 passed, covering rotated intersections and creation/modification/deletion with undo/redo.
- I/O Site integration test: passed, including absent Site, geometry/visibility round-trip, advisory property, and no compatibility issues.
- Scene Site integration tests: 4 passed, covering straddling and atomic groups, stable scene hash for Off-Site edits, no Off-Site model resolution, rotated ground clipping, and cached rotated surroundings.
- Render Site integration test: passed, covering dashed boundary, dimensions, visibility and outside-grid dimming in the shared export display list.
- Scoped `git diff --check`: passed.

Computer Use on `C:/Users/naved/OneDrive/Documents/our-new-home-v2.sh3d` verified numeric width entry, corner resizing, rotation, center positioning, Apply, visible Site ground, and continuous terrain beyond the boundary. The first test exposed the editor hiding the native viewport and the old Blender hole; both were corrected and the final build was tested again.

Final renderer session: `sweet-home-3d-unreal-nFMKeo`. JSON snapshots are alongside this report. During the draft position drag, scene sequence remained 7, static mesh builds remained 149, and asset reloads remained zero. Applying the Site advanced the scene and created the changed boundary meshes. After convergence, camera movement advanced camera sequence to 3 while scene sequence stayed 10 and mesh builds stayed 177, with zero asset reloads and no live rejection. Reported frame rate was about 60 FPS. These are short interaction smoke tests, not a sustained benchmark.

Test dimensions were temporary; they are not surveyed property dimensions. The original file was not saved. Its test baseline SHA-256 is `BB6978FB0804BAA51E33FCCB4EAE5C9FB901F188E5C637EBDAE65AA3FF3F8A98`.

## Limits of this verification

The full Define Site specification includes broader performance and presentation acceptance cases. This run did not benchmark Off-Site editing across all edit paths, inspect every printed/PDF output, or visually test default-preset terrain masking. Subron and the Site editor were the live-app acceptance target. Existing global asset invalidation can briefly show furniture placeholders after Apply/Undo before models settle.

Final cleanup: Undo removed the temporary Site, and Define Site was reopened with the automatic proposal ready for actual measurements. The app briefly showed Not Responding while reopening after Undo, then recovered without intervention. This remains a responsiveness limitation of the Apply/Undo scene-refresh path. The original project hash was rechecked and matched the baseline.

## Road frontage follow-up

Subron now places its authored sidewalk against the Site's negative local Y edge instead of centering the neighborhood independently of Site depth. The neighborhood rotates with the Site and retains its original scale. Define Site marks this edge Road. Rotating by 180 degrees switches the street to the opposite side while leaving the house in place. Draft edits still wait for Apply, and the placement cache remains keyed by committed boundary geometry.

The five scene Site integration tests pass, including asphalt coverage beside three points along the frontage at three depths and rotations, off-site masking, and camera-change cache reuse. These checks use the actual shipped Blender geometry. This follow-up has not repeated the real-project UI performance test above.
