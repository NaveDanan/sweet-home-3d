# Generated cabinet loses detail after SH3F import

Status: ready-for-human

## Report

On 2026-09-29 the user imported `Display cabinet - TRELLIS.2.sh3f` from the
delivered cabinet comparison. The workshop preview looked better than the
home viewport, and Unreal mapped colors to unrelated surfaces. The user
suggested depth estimation and assigning separate textures to surface regions.

## Reproduction

`workshop_import_check` loads the delivered SH3F through the production OBJ
importer and scene projection, renders it, exports an Unreal snapshot, and
replays the snapshot's texture coordinates. Geometry, 4096px textures, and UVs
survive SH3F packaging. The original Unreal replay changes 70,133 pixels by
more than 8/255 because OBJ bottom-origin UVs reach Unreal unchanged.

The actual app also displays `scene textures don't fit in one GPU atlas` and
falls back to CPU rendering. The color-only GPU shader uploads the unused
4096px metallic/roughness map alongside the 4096px color map. Padding makes
both images exceed its 8192px atlas limit.

## Regression checks

- `cargo test -p sh3d-unreal exports_unreal_axes_and_modern_renderer_contract`
  initially failed with UV `[0,0]` instead of `[0,1]`.
- `cargo test -p sh3d-app --bin sh3d-app generated_pbr_maps_do_not_overflow_the_color_atlas`
  initially failed with the exact atlas error. This uses scaled-down maps and
  device limits so the failure does not require large allocations or a GPU.
- The cabinet replay now changes zero pixels by more than 8/255.
- The opt-in `imported_furniture_keeps_gpu_rendering_and_texture_detail`
  check loads the actual library and renders both front and quarter views on
  the installed GPU. The atlas upload succeeds.

## Validation

The corrected cabinet has 281,586 triangles, 260,612 opaque and 20,974
translucent. Both 4096px atlases survive the SH3F round trip. Front and quarter
views have mean RGB import error 0.001/255, and Unreal UV replay changes zero
pixels by more than 8/255. The production GPU renderer and Add to furniture
controller both pass with the real asset. Packaged Unreal accepts the visual
stability run, with all 8 captured frames meeting its stability thresholds.

Passed checks: 84 workshop unit tests, 6 workshop integration tests, 25 app
controller tests, 11 GPU tests, 55 Unreal tests, the shared opacity test and
the real-asset GPU/Add checks. The ignored inference tests were not rerun;
this repair does not change or redownload model weights.

Delivery is `C:/Users/naved/Downloads/Furniture Workshop/Display cabinet 2026-09-29/`.
It contains the repaired SH3F, a standalone preview home and actual renderer
images. The rebuilt executable is `tmp/sh3d-workshop.exe`, also retained as
`tmp/sh3d-workshop-fixed.exe`.

## Additional findings and fixes

The post-bake position-only reducer also changed the appearance. Comparing the
281,586-triangle GLB with the 99,994-triangle bundle exposed large facets and
texture interpolation errors on the cabinet side. The regular simplifier
reached the target; its sloppy fallback was not involved for this cabinet.
Textured meshes now retain their triangles/UVs/normals, and the generator owns
the approximate triangle target before baking. A checkerboard with nonlinear
UVs reproduced this error in a deterministic rendering test before the fix.

Most solid generated texels have alpha 254/255. Both live renderers now treat
one-step alpha quantization noise as opaque and conservatively classify each
triangle's full bilinear UV footprint. Glass elsewhere in the atlas cannot
turn the entire cabinet translucent. Regions crossing glass or exceeding the
bounded scan retain translucency. No new textures or guessed material labels
are introduced. The old 99,994-triangle file now exports 93,601 opaque
triangles and 6,393 translucent triangles. Opaque sections cast shadows.

The workshop preview now samples the full atlas with perspective-correct UVs
instead of blending neighboring charts into a 256px thumbnail.

Packaged Unreal replay with corrected UVs and solid/glass families passed the
stationary visual stability check. Original reconstruction errors remain,
especially tiny objects, inferred glass properties, and stray geometry at
the cabinet's base. No extra depth model was added to repair renderer defects.
