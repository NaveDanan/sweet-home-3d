# Model decision and validation

Status: ready-for-human

## September 29 side-by-side comparison and multiple-cabinet repair

The user's comparison in the actual 3D scene favors Hunyuan multiview for this
cabinet. Its warm shelf colors and identifiable contents are closer to the
original front photo than either TRELLIS output. The preserved-detail TRELLIS
file improves the original TRELLIS frame, but does not restore those missing
appearance details. Prefer the delivered Hunyuan multiview asset for this
cabinet; the original single-photo recommendation below is historical.

Testing all three libraries together also exposed a second atlas limit that
the one-cabinet repair missed. The GPU renderer now uses multiple texture
pages and shares identical maps, preserving source resolution. All three
libraries render through the production GPU path with 481,580 triangles and
two 4098x4098 pages totaling 128.13 MiB. Fourteen GPU regressions and the real
three-library check pass. See [issue 02](issues/02-multiple-cabinet-gpu-textures.md).

## September 29 import and rendering correction

The September 28 SH3F recommendation below is superseded by
`C:/Users/naved/Downloads/Furniture Workshop/Display cabinet 2026-09-29/Display cabinet - preserved detail.sh3f`.
The original GLB remains valid. The corrected library preserves all 281,586
textured triangles and both 4096px maps. Dimensions are unchanged.

The user's app screenshot exposed validation gaps. OBJ packaging preserved
maps and UVs, but the app's atlas included an unused PBR map and forced CPU
fallback. Unreal used bottom-origin UVs against top-origin images. The
workshop also simplified already textured geometry, distorting surface
interpolation. These are now covered by failing-then-passing regressions.
Solid and glass atlas regions use separate rendering families, with alpha
254/255 treated as quantization noise on opaque surfaces.

The actual corrected cabinet passes GPU rendering, Add to furniture, exact
SH3F import comparison and packaged Unreal visual stability. The Unreal
texture replay changed zero pixels by more than 8/255; its previous result
changed 70,133 pixels. The rebuilt application was launched with a separate
cabinet demonstration home after the user explicitly authorized app use on
September 29. No existing user home was changed. Test details and limitations
are in [issue 01](issues/01-import-rendering.md).

## Decision

Use full TRELLIS.2 4B F16 for the strongest single-photo appearance observed on
the supplied display cabinet. Use full Hunyuan3D 2mv FP16 plus full Paint 2.0
when several photos are supplied. Cardinal view labels condition the trained
Hunyuan geometry model; all photos guide its RGB appearance generation.

This is a decision from this cabinet comparison, not a universal ranking. The
TRELLIS result better preserves the gold finish and predicts physical material
channels, including opacity. Hunyuan preserves the shelf and display-object
structure from named views, but Paint 2.0 produces RGB only and can invent colors
on unseen surfaces. Hunyuan 2.1 PBR paint was researched, not locally benchmarked;
it documents 21 GB VRAM and does not replace 2mv's trained view conditioning.

The prior application used **2mini Turbo geometry**, five steps and photo
projection. It was not the full Hunyuan 2.0 or 2.1 pipeline its old documentation
suggested. Neither selected native pipeline silently substitutes photo projection.

## Fixture and hardware

RTX 3080 Ti, 12,288 MiB VRAM; 32 GB host RAM; Windows; CUDA 12.8 native builds.
The old mini model server was stopped with the user's authorization. Their
existing home window with unsaved work was preserved. Total GPU measurements
include desktop applications and are not isolated model allocations.

All references show the same cabinet, with measured dimensions **80 cm wide,
66 cm deep, 270 cm high**:

| Source in Downloads | Role | Normalized crop, left/top/right/bottom |
|---|---|---|
| `ChatGPT Image Sep 28, 2026, 05_29_19 PM-3.png` | Three-quarter; TRELLIS primary / Hunyuan appearance | .277 / .055 / .746 / .834 |
| `ChatGPT Image Sep 28, 2026, 05_29_17 PM-1.png` | Front | .252 / .056 / .751 / .813 |
| `ChatGPT Image Sep 28, 2026, 05_29_18 PM-2.png` | Right | .374 / .060 / .642 / .812 |

The preserved crops retain pale panels and glass. A transparent one-pixel border
bypasses another segmentation pass in native TRELLIS. Measurements are applied
to the finished asset; no unsupported text or size conditioning is claimed.

## Observed runs

Unless stated otherwise, seed 42 and a 2048 atlas were used. Raw evidence and
multi-angle renders are in `tmp/workshop-comparison/`.

| Run | Time | Memory | Finding |
|---|---:|---:|---|
| Existing mini Turbo | 5.1 s | Not used for full-model sizing | Geometry only; projected-photo fallback |
| TRELLIS F16 single, 1024, automatic matte | 112.6 s | — | Matte erased the pale side panel |
| TRELLIS F16 single, 1536, automatic matte | 223.1 s | 8,081 MiB total | Same thin-panel failure |
| TRELLIS F16 single, preserved crop, 1024 | 322.9 s | 7,633 MiB total | Correct depth and textured contents |
| TRELLIS uniform three-view fusion, preserved crops, 1024 | 936.7 s | 9,317 MiB total | Lost shelves/details; rejected |
| TRELLIS F16 single, preserved crop, 1536, 24/24 steps | 859.3 s | 11,020 MiB total | Best single-photo appearance; full depth and PBR maps |
| Full Hunyuan 2mv shape, front/right, 384 octree, 50 steps | 78.5 s | 3,042 MiB Torch reserved | Good multiview geometry |
| Full Paint 2.0, three references, 30 steps | 94.3 s | 5,104 MiB Torch reserved | Generated RGB atlas, no PBR channels |
| Integrated Hunyuan, 512 octree + full Paint, 2048 atlas | 221.4 s | Shape 3,042 / Paint 5,104 MiB Torch reserved | Full Rust adapter and both worker stages passed |
| Integrated Hunyuan, 512 octree + full Paint, 4096 atlas | 236.1 s | Paint 5,070 MiB Torch reserved | High texture setting passed |
| Integrated TRELLIS F16, 1536, 24/24 steps, 4096 atlas | 687.1 s | 10,935 MiB total | 281,586 triangles, two generated texture maps; final selected profile |

Both final integrated runs passed with 4096 atlases, now the default. No memory
number here guarantees that every input will fit: object density and other GPU
applications change the peak. Native TRELLIS can use a 512 texture volume for
very dense geometry to avoid the decoder's noisy outer layer; its model weights
remain full F16 and its output geometry remains high resolution.

## Fixes supported by the tests

* Cropping excludes annotation arrows before inference. Cutout review catches
  erased pale/glass parts. Native premultiplied cutouts are converted back to
  straight alpha before reuse.
* Trained front/right/back/left roles replace failed TRELLIS view averaging.
  Extra appearance references are used by Paint, not silently discarded.
* Full Paint uses safetensors loading, model CPU offload, VAE slicing and a
  Diffusers CFG embedding-device correction. Separate processes unload shape
  before Paint. UV unwrap follows reduction to at most 100,000 faces.
* glTF's default metallic factor no longer erases RGB textures in the Phong
  preview. RGB-only Paint explicitly exports metallic=0, roughness=1.
* glTF alpha modes, tall-furniture framing and layered transparency are handled
  in preview. Native GLB export preserves predicted opacity with BLEND mode.
* Measured dimensions survive preview and catalog import independently on all
  three axes. One Add operation creates both catalog content and the SH3F.
* Each process is cancellable. The OS GPU lock prevents concurrent workshop
  jobs across app instances. Both real worker cancellation checks passed.

## User-reported runtime mismatch

The early test app required `--view PATH`; replacing its shared runtime with the
production single-image build removed that rejected extension. The open old
app therefore displayed “runtime lacks the workshop multiview extension.”

The new app checks `--texture-steps N`, and multiple photos select full Hunyuan.
The real installed-runtime probe now passes. No weights need downloading again.
The newer executable must be used; an already-running old process cannot pick
up changed Rust code. Desktop automation was stopped by the user and was not
resumed; subsequent checks use the same controller operations without desktop
interaction.

## Checks

* `cargo check --manifest-path rust/Cargo.toml -p sh3d-app`
* `cargo test --manifest-path rust/Cargo.toml -p sh3d-workshop --lib --tests`
* `cargo test --manifest-path rust/Cargo.toml -p sh3d-app furniture_workshop --lib`
* `verify_local_pipeline single probe`, `single cancel`, `multi cancel`, and
  `multi prepare` against installed models; three prepared cutouts retain roles.
* Real TRELLIS and Hunyuan GLBs passed the ignored app test
  `real_generated_asset_completes_the_add_to_furniture_operation`, with
  `SH3D_WORKSHOP_TEST_GLB` set to each output. It runs the actual Add controller
  operation and reloads the SH3F, asserting exact dimensions and packaged content.
* `review_asset` renders four angles, simplifies, writes SH3F and reimports its
  OBJ bundle, asserting geometry and diffuse texture bindings.

## Delivered outputs

The final 4096-atlas outputs are in
`C:/Users/naved/Downloads/Furniture Workshop/Display cabinet 2026-09-28/`:

* `Display cabinet - TRELLIS.2.sh3f` and `.glb` (recommended for this cabinet).
* `Display cabinet - Hunyuan multiview.sh3f` and `.glb` (trained multiview comparison).
* Four views and a comparison sheet in each model's subfolder.

The GLBs use meters and scene transforms for the measured dimensions; their
geometry and texture buffers are preserved. Both GLB bounding boxes were checked
at 0.80 × 2.70 × 0.66 meters, centered horizontally and grounded. The SH3F uses
centimeters and contains 99,994 TRELLIS or 100,000 Hunyuan triangles. Both retain
their embedded maps and original GLB, and their OBJ bundles reimport successfully.
Visual checks show minor reconstruction artifacts, including small stray edges
at the TRELLIS base and invented Hunyuan back colors; these are inferred assets,
not exact CAD reconstructions.

Final unit/integration validation: 83 workshop unit tests, 6 workshop integration
tests, and 25 app controller tests passed. The real-generation test is separately
run for each final measured GLB. GPU sampling is retained in
`tmp/workshop-comparison/final-4k-gpu.csv`; detailed job settings and inference logs
are under the respective runtime output directories.

The corrected application is `tmp/sh3d-workshop.exe`. It must replace the old
running test process to clear the obsolete multiview capability check. No model
download is needed. The latest GUI was compiled and its controller was tested
without launching or automating the desktop after the user's Escape request.
