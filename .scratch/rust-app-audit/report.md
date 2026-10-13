# Rust app cleanup and performance audit

Audited on 2026-09-30, Asia/Jerusalem. The Rust app has confirmed task leftovers, stale verification code, and avoidable work during repaint. The largest disk cleanup opportunities are historical Unreal packages and rebuildable Cargo caches. Removing those files would reclaim disk space; it would not improve rendering speed. Runtime improvements require changes to furniture-state projection and texture caching.

This audit covers `rust/crates`, Rust development tools, Rust assets, and the Unreal viewer used by the Rust app. HEAD was `ce32d7b632858b2efde3ca6d5acc0f38e3222f30`, with extensive existing modifications and untracked feature work. Files changed while the audit ran, especially `furniture_workshop_ui.rs`. Build results below describe the states actually observed, not an immutable checkout.

No application source, dependencies, or pre-existing files were changed or deleted. The temporary performance probe executable and PDB created for this audit were removed. This report is the audit deliverable.

## Findings and priorities

| Priority | Finding | Effect | Suggested action |
| --- | --- | --- | --- |
| P1 | Furniture Workshop source changed into a failing build during the audit | Blocks the production app build in the observed state | Finish the current Info tab implementation, then rerun the production check |
| P2 | Furniture state is projected twice on every 3D repaint | Repeated CPU traversal and allocations, including for an inactive renderer | Cache by the inputs that affect state and compute only the required backend projections |
| P2 | Texture previews have no aggregate cache budget | CPU and GPU memory can grow throughout a long dialog session | Separate small chooser thumbnails from full preview images and bound retained bytes |
| P2 | Preview example and Unreal acceptance tool use obsolete struct initializers | Breaks checks across all workspace targets | Update their initializers or retire the example if its verification purpose is no longer needed |
| P3 | Generated diagnostic files are tracked in source directories | Repository clutter and unnecessary checkout size | Remove the stray PDB and move useful captures to the documented output location |
| P3 | Historical packages and temporary exports remain on disk | Several GiB of redundant local output | Retain the chosen current viewer and any needed rollback package; clean the rest after checking runtime paths |
| P3 | Three development-tool dependency declarations have no source use | Unnecessary dependency declarations and potentially wider compile features | Remove the declarations and validate their tools independently |

P1 denotes a currently observed build blocker, P2 a runtime or verification issue, and P3 cleanup or a smaller efficiency improvement.

## Repeated furniture state projection

In [`main.rs`](../../rust/crates/sh3d-app/src/main.rs), `three_d_view` calls `FurnitureSceneState::project` at lines 19383 and 19392 on every repaint. Both calls execute whenever a scene graph exists. They are outside the conditions that decide whether the GPU fallback or Unreal receives the result.

[`furniture_state.rs`](../../rust/crates/sh3d-scene/src/furniture_state.rs), starting at line 54, rebuilds model-index maps, walks the furniture hierarchy, clones object IDs, constructs object and group vectors and ID sets, and projects selection state. Camera-only and unchanged frames still pay for this work. With Unreal configured, the host requests a repaint every 100 ms at `main.rs:19358`; pointer activity can request additional repaints.

A probe linked against the existing optimized workspace libraries measured the current pattern of two projections against two clones of an already cached `Arc<FurnitureSceneState>`:

| Synthetic furniture leaves | Two fresh projections per iteration | Two cached Arc clones per iteration |
| --- | --- | --- |
| 100 | 0.025 ms | 0.021 microseconds |
| 1,000 | 0.351 ms | 0.021 microseconds |
| 5,000 | 1.860 ms | 0.021 microseconds |

The probe constructed a Home Model with the stated number of chairs, built the scene graph once, and used empty model assets and disabled 3D editing. It averaged 200 projection iterations and 100,000 cache-clone iterations, used `std::hint::black_box`, and compiled with `rustc -C opt-level=3`. These measurements isolate the projection cost. They are not app frame timings or promised FPS improvements. Cached clones are a reference cost; the app still needs correct invalidation and separate state where the backend model mappings differ.

Cache the state using scene identity or revision, backend model identity or revision, selection, hovered item, and the 3D editing flag. Reuse a projection when the fallback and Unreal model mappings match. During CPU-only fallback, neither of these currently constructed furniture-state results is consumed by the GPU or Unreal branch. Preserve the complete snapshot used while Geometry Updates are pending.

The existing geometry caches already work. Thirteen cache tests passed, and the real-home timing test reported about 160.548 ms for an uncached raster projection versus 9.162 microseconds for a cached geometry lookup. Those tests do not count or assert reuse of the two furniture-state projections above.

## Texture preview memory

[`texture_images.rs`](../../rust/crates/sh3d-app/src/texture_images.rs) stores decoded pixels, a GPU texture handle, optional mipmaps, and a material-thumbnail handle for every decoded locator. `poll_decode`, starting at line 216, inserts entries without an entry limit, byte budget, or eviction. The cache clears when the home path changes and is freed when its owner is dropped.

`MAX_BYTES` bounds the encoded input and `MAX_EDGE` bounds an individual resized image to 2048 pixels. Neither limits the total retained cache. A 2048 by 2048 RGBA image uses 16 MiB for the retained CPU pixels alone. Its GPU texture and optional mip levels require additional memory. A complete mip chain adds roughly 5.33 MiB beyond the base CPU image.

[`home_furniture_dialog.rs`](../../rust/crates/sh3d-app/src/home_furniture_dialog.rs) owns this cache for its texture chooser and material/model previews. Browsing many large textures within one open dialog can retain all the decoded images until that dialog closes. This is confirmed unbounded retention within the dialog lifetime, not an observed permanent memory leak or an observed out-of-memory failure.

Use a small thumbnail representation for chooser rows, decode full images only for active previews, and apply an aggregate byte budget with eviction. Keep the currently previewed materials available so eviction does not cause a decode loop.

## Verification code has fallen behind current types

`cargo check -p sh3d-app --all-targets --offline --locked` initially reached [`modify_furniture_preview.rs`](../../rust/crates/sh3d-app/examples/modify_furniture_preview.rs) and failed at:

- Line 276: `MaterialPreviewTriangle` omits `normals`.
- Line 289: `MaterialsPreviewModel` omits `default_ambient` and `default_specular`.

`cargo check --workspace --all-targets --offline --locked` failed at:

- [`packaged.rs:437`](../../rust/tools/sh3d-unreal-acceptance/src/packaged.rs): `ViewportStateUpdate` omits `cut_walls` and `hidden_objects`.
- [`replay.rs:131`](../../rust/tools/sh3d-unreal-acceptance/src/replay.rs): the same missing fields.

These are stale callers, not proof that the whole example or acceptance tool is obsolete. The acceptance tool is documented and exercises the live viewer protocol. Update it. Retire the furniture preview example only if its verification role has been replaced.

Later production checks also failed in [`furniture_workshop_ui.rs`](../../rust/crates/sh3d-app/src/furniture_workshop_ui.rs). The observed errors progressed from an unhandled `CenterTab::Info` variant to a missing `info_tab` function while the file was being edited. The final production check reported the missing function at line 1693. Resolve the current source state before using a successful earlier check as evidence that the app builds.

## Tracked generated files

The following files are tracked by Git despite being verification output:

| Path | Size | Evidence and disposition |
| --- | --- | --- |
| `rust/oracle/lower_probe.pdb` | 1.24 MiB | Debug symbols with no matching source or production reference found. Remove from the tracked tree. |
| `rust/video-verify-temp/gpu-best-2frames.mov` | 1.61 MiB | Temporary exported video; no code or documentation consumer found. |
| `rust/video-verify-temp/q0-a.mov` | 0.023 MiB | Temporary exported video; no code or documentation consumer found. |
| `rust/video-verify-temp/q1-a.mov` | 0.023 MiB | Temporary exported video; no code or documentation consumer found. |
| `rust/video-verify-temp/q2-a.mov` | 0.033 MiB | Temporary exported video; no code or documentation consumer found. |
| Five files under `rust/oracle/windows/build/` | 1.089 MiB total | Screenshots and JSON verification results. The Windows smoke script writes here; these are review evidence rather than runtime inputs. |

The `.gitignore` entry for `/rust/video-verify-temp/` does not untrack existing files. Remove those tracked exports or retain useful evidence in `output/<task>/`, as the root README specifies. Update the Windows smoke script's output destination if its captures are relocated.

Keep `rust/crates/sh3d-video/tests/fixtures/jmf-two-frame.mov`; it is a real test fixture, unlike the four temporary exports.

## Local disk cleanup

Sizes are logical file sizes observed during the audit. They do not account for filesystem compression, hard links, or changes from concurrent builds.

| Directory | Observed size | Classification |
| --- | --- | --- |
| `rust/target/debug/` | 23,505 MiB | Active shared Cargo cache. Rebuildable, but retaining dependencies speeds development. |
| `rust/target/debug/incremental/` | 9,101 MiB, included above | Rebuildable incremental cache. About 8.89 GiB can be reclaimed when compilers are idle. |
| `rust/target/release/` | 1,906 MiB | Rebuildable release output. About 1.86 GiB if no retained release build is needed. |
| `rust/unreal/SweetHome3DUnreal/Packaged/Windows/` | 677.52 MiB | Default packaged viewer location. Retain the chosen current runtime. |
| Five other directories under `Packaged/` | 3,797.68 MiB total | Historical or task-specific viewer packages. About 3.71 GiB of cleanup candidates. |
| `rust/tmp/unreal-ui-test-20260816-151527/` | 72.76 MiB | Old camera, scene, geometry, and texture captures. |
| `rust/tmp/closer-3d-zoom/` | 69.14 MiB | Copied task executable. |
| `rust/unreal/SweetHome3DUnreal/.ticket08-manual-package-backup/` | 5.29 MiB | Task backup. |

The five non-default packages are `WallLightingComplete`, `WallsCutaway`, `Windows-before-wall-lighting-20260927`, `Windows-before-walls-cutaway-20260928`, and `Windows-wall-lighting-verified`. SHA-256 checks confirmed identical 217.20 MiB content archives in four packages. `WallsCutaway` and the default `Windows` package also contain identical 161.17 MiB shipping executables.

[`live_viewport.rs`](../../rust/crates/sh3d-app/src/live_viewport.rs), starting at line 2699, discovers both `Saved/StagedBuilds/Windows/.../SweetHome3DUnreal-Win64-Shipping.exe` and `Packaged/Windows/.../SweetHome3DUnreal-Win64-Shipping.exe`, choosing by modification time. Therefore the staged build can be an active runtime. Do not classify all of `Saved/` or `Packaged/Windows/` as unused.

No process executing from the repository was found in the process snapshot. That is a point-in-time check, not permanent clearance to delete a viewer or cache later. Check running programs, compiler activity, and the `SH3D_UNREAL_VIEWER` override immediately before cleanup.

Cleaning the incremental cache, unused release output, five extra packages, listed temporary task directories, and ticket backup could reclaim roughly 14.6 GiB if none is needed. This is conditional cleanup capacity, not 14.6 GiB of unused production code. Preserve the shared dependency cache where useful. No sibling `rust/target-*` caches remained in the inspected tree.

## Unused tool dependency declarations

Cargo metadata and searches across each package's Rust source found no reference to:

- `windows-sys` in [`sh3d-unreal-smoke-viewer/Cargo.toml`](../../rust/tools/sh3d-unreal-smoke-viewer/Cargo.toml), line 15. This package now has a library target only; its manifest still declares Windows GUI features.
- `glam` in [`sh3d-video-bench/Cargo.toml`](../../rust/tools/sh3d-video-bench/Cargo.toml), line 9.
- The `tempfile` dev dependency in [`sh3d-unreal-acceptance/Cargo.toml`](../../rust/tools/sh3d-unreal-acceptance/Cargo.toml), line 21.

These declarations are cleanup candidates supported by source searches. They were not removed and then rebuilt during this audit. Their crates are also used elsewhere, so removing these declarations will not necessarily remove packages from the lockfile or reduce the production binary.

## Files and code that should remain

- All 20 production workspace crates are reachable through the app's normal dependency graph. The five other workspace packages are development, fixture, benchmark, or acceptance packages. Being outside the production graph does not make them leftovers.
- All 39 direct app dependencies have source references. No unused direct production dependency was identified by the lexical scan.
- Every Rust source filename matched a Cargo target or module declaration in its package. This found no apparently orphaned Rust source file. It is a filename/declaration check, not a complete proof of reachability for every public API.
- The successful earlier production Clippy check emitted 23 warnings, mostly formatting, borrowing, complexity, and collapsible conditions. It emitted no unused or dead-code diagnostic. Public library APIs may still be unused by the desktop app without generating those warnings.
- The CPU and GPU fallback renderers remain required by ADR-0001, along with photo and video rendering. Removing them merely because Unreal is primary would remove supported behavior.
- `rust/crates/sh3d-app/assets/beds.sh3f` is 141.23 MiB and is loaded by `SweetHome3dApp::default`. It is an active furniture library, not a forgotten download. Catalog initialization reads its properties; the 381 MiB total uncompressed archive size is not a measurement of startup memory use.
- Subron's compressed `subron.mesh`, 25.05 MiB, is embedded by `sh3d-scene`. The `.blend`, `.glb`, textures, scripts, provenance, and previews are documented authoring and verification assets. Retain their source role; omit authoring-only files from a runtime distribution if packaging would otherwise copy the whole asset directory.
- `.scratch/` holds the repository's issue tracker and specifications. Its feature directories are not disposable by name.
- `target/sh3d-*-jdk-service` and `target/sh3d-java-plugin-host` are generated runtime helpers documented by the repository.
- The two empty Unreal Content Collections directories have no meaningful disk or runtime cost.

## Further profiling candidates

`main.rs:21696` calls `system_fonts::prepare_home` on every UI pass. `system_fonts.rs:218` walks all furniture and text-bearing objects even after their fonts are installed. Cache the relevant font requests or a home/font revision if a frame profile shows this matters.

`main.rs:6392` recomputes action state each pass, including cloned ID vectors for walls, rooms, polylines, dimension lines, and labels around lines 6459 to 6484. These allocations can be avoided with borrowed scans or revision-based caching. No separate timing was measured for either of these candidates, so they should follow the measured furniture-state work.

The identical `12.0` branches in `home_furniture_dialog.rs:2393` are a small confirmed redundancy reported by Clippy. Simplifying this branch is reasonable cleanup but is not a meaningful performance fix.

## Validation performed

| Check | Observed result |
| --- | --- |
| Cargo metadata with `--offline --locked`, including Windows dependency resolution | Succeeded; 25 workspace packages, 20 reachable through normal app dependencies |
| `cargo clippy -p sh3d-app --bin sh3d-app --lib --offline --locked` | Succeeded before the concurrent Workshop edits; 23 warnings |
| `cargo check -p sh3d-app --all-targets --offline --locked` | Failed in the stale furniture preview example at the initial source state |
| `cargo check --workspace --all-targets --offline --locked` | Failed in the stale Unreal acceptance initializers; later runs also encountered the changing Workshop source |
| `cargo check -p sh3d-app --bin sh3d-app --lib --offline --locked` | Later runs failed on the changing Info tab implementation |
| `cargo test -p sh3d-app --bin sh3d-app --offline --locked cache -- --nocapture` | 13 passed, 2 manually timed tests ignored |
| `cargo test -p sh3d-app --bin sh3d-app --offline --locked app_tests::three_d_scene_cache_real_fixture_timing -- --ignored --nocapture` | Passed and printed actual timing data from the available real-home fixture |
| `cargo test -p sh3d-scene --test furniture_state --offline --locked` | 2 passed |
| Furniture-state performance probe | Ran successfully; results recorded above; generated executable and PDB removed |
| File sizes, Git tracking, module declarations, dependency references, and packaged file hashes | Inspected locally |

The full test suite, a GUI session, live Unreal frame timing, and a production-binary size comparison were not performed. The audit cannot certify that no public API is unused or that every historical artifact is safe to delete. The findings distinguish confirmed leftovers, active assets, measured repeated work, and unmeasured profiling candidates.
