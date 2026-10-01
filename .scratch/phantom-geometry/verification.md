# Verification

## Rendering causes and changes

The original home contains reasonable room and wall coordinates. The native plan painter generated an outline vertex near `[-624798, 1106701]` from a wall-union sliver. An isolated thin filled triangle also produced a feather spike near x=100000. `plan_paint` now emits one direct triangulated mesh for fills and uses egui's beveling open path tessellator for closed outlines, including selection outlines. The original-home display-list painting check reported 69 failures before the fix and zero afterwards.

Architecture-only renders of the current working home reproduce the gray roof sheet with furniture omitted. Before/after images are in `output/phantom-geometry/ceiling-before.png` and `ceiling-after.png`.

Outdoor room ceiling IDs:

- `room-a3baf94c-ee1f-4e92-82c0-e673ac5d89fd`, also present in the original home.
- `room-5e340d48-84fc-4355-b477-4415d72fd096`, patio in the newer working copy.
- `room-16902952-a52e-4571-b228-db237dd98550`, nearly whole Site in the newer working copy.

The repair changes only those ceiling visibility flags. It retains seven indoor ceilings in the working copy. It embeds existing external preference texture bytes so the working copy is portable, then checks complete model equality after a save/reload. It does not suppress valid ceilings in application rendering.

## Window movement

The shared DialogWindow builder passed remembered positions every frame. egui's builder patch then emitted an OuterPosition command for each move, competing with Windows. Creation position and size hints now stop once the native viewport exists. Remembered placement still applies on reopen.

Detached 3D had a second loop. It waited for the native outer bounds to match the initial request within one point and kept calling SetWindowPos. At 125 percent desktop scaling, the API also received logical coordinates as physical pixels. Live dragging snapped back, and maximizing was immediately undone. The minimized regression confirmed that rounded native bounds left initialization pending. Initialization now ends after the first native report; the root applies the initial outer placement once using physical pixels. Later reports persist the actual user placement.

## Automated checks

Commands run from `rust`:

- `cargo test -p sh3d-app --lib plan_paint`: 2 passed; both were red before their corresponding fixes. Tests also require visible geometry, so dropping the shape cannot pass.
- `cargo test -p sh3d-app --lib dialog_theme`: 11 passed; the live-dialog position regression was red before the fix.
- `cargo test -p sh3d-app --bin sh3d-app detached -- --nocapture`: 9 passed; the rounded initial-placement regression was red before the fix.
- `cargo test -p sh3d-render --test plan_display_list`: 32 passed, 1 ignored.
- `cargo build -p sh3d-app`: final rebuild successful in 31.61 seconds.

Archived throwaway diagnostics are in [debug](debug/README.md). They were run as Cargo examples in their corresponding crates. The bounded painting example ran against the full original home. The repair example generated and round-tripped both corrected homes.

## Outputs and source preservation

- `output/phantom-geometry/our-new-home-v2-fixed.sh3d`, corrected original.
- `output/phantom-geometry/our-new-home-v2-mesh-depth-fixed.sh3d`, corrected recent working copy.
- Built executable: `rust/target/debug/sh3d-app.exe`.

The source homes were not written. Original SHA-256 after verification: `AB44FF9E940D24E87DCF36915CDEB2C8E8D00881BD3233CABA3484F17E98A040`.

## Computer checks

The rebuilt app opened the portable working copy. Zooming out showed the property without the diagonal streaks. Materials & Finishes was dragged twice and stayed at the new positions across subsequent captures; Furniture Workshop likewise stayed at its new position. Detached 3D was then checked, exposed the additional initialization loop, and was fixed as described above. Final recheck passed in the rebuilt app. At 125 percent display scaling, detached 3D moved from physical origin [374, 835] to [499, 860] and stayed there in a later capture. Maximizing stayed maximized at the screen bounds. The full native 3D view confirmed the gray sheet was gone; capture saved as `output/phantom-geometry/native-3d-after.jpg`. The app remains open with the corrected working copy.

The existing manual detach saved-bounds/offscreen-placement test also passed. `git diff --check` passed for the changed existing application files. No debug instrumentation remains in production code.

The UI checks use native screenshots and movement, not a frame-rate measurement. Existing unrelated material, renderer, and Unreal changes were preserved.

## GitHub publication

The local fix is commit `98e7f8ed5` on `master`. That branch has unpublished generated binaries over GitHub's size limit, so the fix is published separately as `codex/fix-phantom-geometry`, based on GitHub's `main` at `4cf216ddb`. Local history and unrelated working changes are preserved.

The polygon-paint merge keeps the older GitHub raster-fill call and existing outline visibility behavior while routing fills and outlines through the new bounded painter.

The published version was compiled and checked in an isolated snapshot: 2 plan painter tests, 10 dialog theme tests, and 9 detached-window tests passed. The remaining dialog test, `no_dialog_is_built_with_an_in_window_host`, fails because the GitHub base already uses `egui::Window::new("Define Site")` in `site_editor.rs`, which this fix does not change. The GitHub base omits bundled scenery, image, and bed-catalog resources; existing local resources were supplied only to the validation snapshot. No additional resource files are part of this commit.
