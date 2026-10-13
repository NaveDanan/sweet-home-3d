# Plan context menu parity verification

Reference: checked-in Sweet Home 3D Java r9047, `HomePane.createPlanView3DPane`, `HomeController`, and `PlanController`; running Java app inspected with Computer Use. Test date: 2026-09-22.

## Implemented behavior

The Rust plan popup follows the Java action order, separators, submenus, enabled-item filtering, checked/radio states, localized popup names, and state-dependent alternatives. It preserves selection on right click and offers hit-tested object selection, including Shift toggling. The alignment submenu contains all eleven actions; text style contains all four. Room point commands use the popup location. Popup and submenu input remains usable when they overlap the embedded native renderer.

Actions cover clipboard and undo; selection and creation modes; lock/unlock; both flips; furniture properties, groups, alignment/distribution and elevation reset; compass, wall, room and annotation properties; wall joining/reversing/splitting; room point operations; background images; levels; zoom; and SVG export.

Flip behavior now follows Java for grouped furniture, mirroring and roll eligibility, annotation angles/alignment and baseline offsets, dimension direction and extension bounds, compass orientation, and attached unselected wall endpoints. Undo retains camera and plan view changes made after the edit, and undo at a saved boundary no longer reopens the home archive.

## Rendering behavior

- Popup contents and geometry-dependent enablement are computed when opening the popup and reused during hover/repaint.
- Plan-only edits do not invalidate 3D geometry. Plan images stay visible while assets refresh, and unchanged GPU textures are reused.
- Model decoding is reused across edits and delete/undo.
- Geometry generation, scene projection, image encoding, protocol validation, recovery snapshot writes, and payload mapping run outside the UI thread. The last complete scene stays visible until the next complete snapshot is ready; superseded work is discarded.
- Publications wait for the previous native acknowledgment; rapid edits coalesce to the latest prepared state. Identical rendered content with a refreshed host cache key does not publish another scene.
- Both protocol endpoints accept bounded 16 MiB metadata messages; a regression covers updates larger than the former 1 MiB limit and fragmented delivery. Mesh/texture bytes continue to use mappings.
- Grouping and ungrouping use State Updates and retain native render resources. Deletion/restoration and simultaneous furniture/wall changes use Geometry Updates with atomic hierarchy/selection metadata and retain unaffected objects.

## Automated checks

| Suite | Result | Evidence |
|---|---:|---|
| Command controllers, including new flip regressions | 184 passed | `../plan-context-final-command-tests.log` |
| App binary, menu source parity, enablement, asset retention and async scene tests | 296 passed, 2 manual benchmarks ignored | `../plan-context-final-main-tests.log` |
| Live viewport workflows, including group and wall-opening delete/restore | 41 passed | `../plan-context-noop-workflow-tests.log` |
| Live IPC protocol | 52 passed | `../plan-context-large-protocol-tests.log` |
| Native Unreal LiveViewport automation | 23 passed | `../plan-context-unreal-final-tests.log`, `unreal-final-tests/` |
| Saved content locator remapping | Passed | `../plan-context-undo-tests.log` |
| Model reuse and furniture state reprojection | Passed | `../plan-context-model-reuse.log`, `../plan-context-reprojection-tests.log` |

Rust application and acceptance tool checks succeeded. Unreal Editor Development and renderer Shipping builds succeeded. Targeted source diff whitespace check passed.

## Computer Use evidence

Live tests use `.scratch/home-modify-responsiveness/our-new-home-v2-repro.sh3d`; the user's original home and unsaved Java session are preserved. Earlier live checks exercised blank and selected-item menus, furniture properties, the complete alignment and text-style submenus over the native viewport, grouping/ungrouping and undo/redo.

The initial implementation stalled the UI for 5,562 ms and 18,544 ms during grouping (`ui-profile-fixed.log`). Following asynchronous preparation and protocol changes, all 81,355 captured frames after startup had UI work at or below 59.465 ms (`ui-profile-async.log`). Native grouping retained all 134 scene objects, with zero rebuilt objects and unchanged mesh/ray-tracing resource counts. This is measured behavior on this home and machine, not a guarantee for arbitrary hardware or every future input.

Final live-build checks passed. Computer Use exercised ungroup/regroup, context-menu cut and paste, horizontal flip, undo, text styling, and context-menu zoom on the final build. The final-build loop caught and fixed a 1 MiB protocol limit, fallback to a full scene while an update was awaiting acknowledgment, and a redundant full publication when assets refreshed without changing rendered content.

The final capture contains 22,587 frames after startup (frames 900–23,486): maximum UI work 91.815 ms, p95 1.013 ms, p99 1.214 ms. Maximum total frame work, including egui tessellation/painting, was 111.139 ms. These are UI measurements, not end-to-end geometry completion latency or a 60 fps guarantee. The final log contains only the initial full scene publication; all subsequent tested edits used incremental updates. The native renderer reported no connection error or rejected update.

Ungrouping rebuilt zero objects and retained all 134. Cutting the group deleted 63 objects and retained 56 unaffected objects; pasting increased the scene to 197 objects while retaining 116. Undo restored the original 134 objects and one group. Text styling, zoom, and style undo left the scene generation, geometry update count, and mesh/material/ray-tracing build counters unchanged. Undo returned the document to its clean saved state while retaining the new zoom level.

Machine-readable evidence: `live-verification.json`, individual `complete-*.json` native snapshots, and `ui-profile-complete.log`. Screenshot evidence: `menu-text-style.png`, `menu-alignment.png`, and `final-clean-view.jpg`. The tested Rust app remains open for inspection.

## Existing broader-suite limitations

Previously identified unrelated failures remain in app-library tests for the user's in-window site editor and locally installed model availability, and scene fixture/hash expectations for the changed real home/assets. No fixture expectations or unrelated user changes were rewritten to make these pass. The two ignored app tests are explicitly manual real-home timing benchmarks; live profiling above measures the running app instead.
