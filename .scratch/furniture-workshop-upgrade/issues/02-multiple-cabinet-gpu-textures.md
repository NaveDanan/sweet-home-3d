# Several generated cabinets overflow the GPU color atlas

Status: ready-for-human

## Report

On September 29, the user placed the original TRELLIS.2, preserved-detail
TRELLIS.2, and Hunyuan multiview cabinets side by side. Turning Unreal off
displayed `scene textures don't fit in one GPU atlas` and selected CPU fallback.
The earlier repair skipped unused PBR maps but only tested one cabinet.

## Reproduction and cause

`cargo test --manifest-path rust/Cargo.toml -p sh3d-app --bin sh3d-app gpu3d::tests::multiple_furniture_color_maps_keep_gpu_rendering -- --nocapture`
failed with the exact error before this fix. Two independent 4x4 color maps
and an 8px device limit reproduce the 4096px/8192px layout failure without
large allocations. Either map alone fits; their wrap padding prevents them
sharing one sheet. Raising the hardware dimension limit only postpones this
failure. The original and repaired TRELLIS libraries also share identical
color pixels under distinct import identities.

## Fix

The color atlas is a 2D texture array. Shelf packing can start another page,
and vertices carry a flat page index for shader sampling. Page extents use
their occupied dimensions rather than rounding a padded 4K map up to 8K.
Content hashes plus full byte equality deduplicate identical maps. Source
indices, resolution, UVs, wrap padding, alpha classification, and incremental
resource reuse remain intact. Device dimension and array-layer limits still
apply, with errors before attempting unsupported GPU allocations.

## Validation

- Fourteen GPU tests pass. They cover multiple maps, deduplication, byte
  preservation, padding, device layer capacity, actual shader page selection,
  material changes, and existing furniture/wall resource reuse.
- The opt-in imported-furniture test accepts `SH3D_CHECK_LIBRARIES` as a
  platform-separated list and loads all three delivered libraries through
  the production importer and GPU renderer.
- Actual result: 481,580 triangles, two 4098x4098 RGBA pages, 128.13 MiB of
  texture storage. Both front and quarter views render successfully on the
  RTX 3080 Ti with default wgpu device limits. All source maps remain 4096px.
- Logs: `tmp/workshop-multi-atlas-red.log`, `tmp/workshop-multi-atlas-tests.log`,
  `tmp/workshop-three-cabinets.log`. Images and the self-contained reproduction
  home are in `tmp/workshop-three-cabinets/`.
- The desktop build `tmp/sh3d-workshop-atlas.exe` opened the self-contained
  comparison with `Unreal: Off`. All three cabinets are visible and the GPU
  fallback error is absent. The user's existing unsaved window remains open.
  The delivered home and PNGs are under the September 29 `GPU comparison/`
  folder in Downloads. The older running `tmp/sh3d-workshop.exe` is unchanged.

## Cabinet comparison

The user's scene and the original front photo favor Hunyuan multiview for
this cabinet. Its warm shelf colors and recognizable contents are closer.
The revised TRELLIS frame is more consistent than the original, but its
contents and lighting are flatter. This is a visual judgment for these
specific outputs, not a universal model ranking. The workshop already uses
Hunyuan multiview when multiple reference photos are supplied.
