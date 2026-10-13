# Large home furniture input

User report: Modify opens by double-click in the small parity fixture but fails in `our-new-home-v2.sh3d`.

Original file SHA256: `75F30AD21ABFD60DD192E8B18890D4A6B7F6B0ED775404B97A4D89D4A071BFD5`.
All UI experiments use a byte-identical local copy, `our-new-home-v2-repro.sh3d`. Do not save to the original.

## Baseline, 2026-09-20

- Computer Use double-click on the home furniture table selected an item without opening Modify.
- Computer Use double-click on the sectional sofa in the plan selected it without opening Modify, including a repeat after maximizing the window.
- Right-click the sofa, then click Modify furniture, opened the populated dialog. Cancel worked.
- Identical Computer Use double-click in the small reference fixture opened Modify.
- With `SH3D_FRAME_PROFILE=1`, double-click on an unselected Classic Shower row failed. The selection frame took 1149.163 ms: scene build 207.147 ms and egui tessellate/paint 941.322 ms. Idle frames were about 5 ms.
- Double-click on the already selected Classic Shower row opened Modify.
- Geometry reuploads contain 1,495,655 triangles and an 8192 by 4096 texture atlas. Full scene work on selection explains why a small fixture masked the bug.

Ranked hypotheses were shown before testing: scene frame cost, work triggered by selection, and coalesced input loss. Measurements support selection-triggered geometry work.

Regression command: `cargo test --manifest-path rust/Cargo.toml -p sh3d-app --bin sh3d-app plan_double_click_keeps_unhighlighted_3d_geometry_cached -- --nocapture`.
This exercises four real plan pointer frames and verifies that selecting and releasing an unmoved item retains the exact cached 3D geometry and still opens Modify.

## Fix and verification, 2026-09-21

- Selection hashes now omit selected objects when 3D editing/highlighting is disabled. No scene colors change in that mode.
- Releasing a plan move gesture that never moved no longer invalidates plan/3D geometry. Selection overlays still update independently.
- The new regression failed before the fix and passed afterward. Its asset cache is prepopulated so asynchronous startup completion cannot affect the assertion.
- Existing checks passed: 17 3D interaction/cache tests, 3 plan double-click tests, 3 plan-handle drag tests, and the print-selection suppression test. One manual timing test remained ignored. The print suppression test now explicitly enables highlighting, which is required for its selection-color assertion.
- Rebuilt the normal `rust/target/debug/sh3d-app.exe` successfully.
- Computer Use, original complete home copy: first double-click on Classic Shower, Slider pocket door, Double window, and the plan's Sectional sofa opened their populated Modify dialogs.
- Door materials preview loaded the saved door geometry and material list.
- Double window's Modify openings loaded its real model; mouse dragging changed its opening and enabled Reset shape; Reset restored the original preview and disabled itself.
- Applied a sofa Mirrored shape change with OK, then used Undo. Reopening Modify confirmed Mirrored shape was restored.
- Right-click Small window in the furniture table, then Modify furniture, opened the correct populated dialog.
- The measured door double-click interval contained no `SH3D_GPU3D_SCENE` upload. Maximum frame in that interval was 65.237 ms, including opening the dialog, versus the 1149.163 ms selection frame before the fix.

Scope: this fixes selection-only stalls with 3D editing disabled, the configuration used in the reported home. True geometry edits still rebuild the scene. Selection highlighting with 3D editing enabled retains its existing geometry update path and was checked for correctness by existing tests, not optimized here.

No temporary source instrumentation was added. Built-in frame profiling was enabled only in test processes. Original and test-copy file hashes were checked again at completion; neither file was saved by these experiments.
