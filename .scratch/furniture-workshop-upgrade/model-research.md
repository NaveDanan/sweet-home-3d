# Furniture Workshop model research

The final decision and local benchmark evidence are recorded in
[validation.md](validation.md). The recommendations below document the research
and experiments; the proposed TRELLIS multiview fusion was later rejected after
testing, and is not part of the production runtime.

Checked 2026-09-28 against upstream documentation, model cards, and implementation source. Hardware supplied by the implementation investigation: Windows, RTX 3080 Ti with 12 GB VRAM, 32 GB system RAM. This is a model-selection study, not a claim that the candidate runtimes have passed local generation tests.

## Recommendation

Use the complete **TRELLIS.2-4B** family as the primary candidate, with native Windows **pwilkin/trellis.cpp v0.8.1**, stage-loaded full F16 weights, 1024 cascade, real PBR synthesis, and a 2048 or 4096 texture atlas. Test F16 first, then Q8 if the measured peak exceeds the available GPU budget. A model download's total size is not its peak VRAM. Do not choose a mini or distilled model merely because the machine has 12 GB.

This recommendation is an engineering judgment. TRELLIS.2's authors report better shape/image alignment and user preference than Hunyuan3D 2.1, including reflective and translucent examples. Their study uses 100 generated input images, not these cabinet photographs, so the supplied images must decide the final default. TRELLIS.2 models base color, metallic, roughness, and opacity together with geometry, which is directly relevant to a glass and metal cabinet. [TRELLIS.2 paper, sections 4.2 and D.2](https://arxiv.org/html/2512.14692v1)

For multiple images, the native runtime needs a real implementation change. A documented, practical route is sequential per-view velocity prediction and blending at every diffusion step. This is inference-time multiview conditioning, not a model trained for calibrated reconstruction. Keep that distinction in the UI and generated provenance. The strongest trained multiview alternative found is **Pixal3D multiview**, a newer TRELLIS.2 fine-tune, but it has a substantially harder deployment and camera-calibration requirement. Hunyuan3D-2mv remains a useful benchmark for front/right or front/back/side inputs.

## Current implementation gap

The existing workshop's Hunyuan adapter sends `texture: false`, and the controller projects the primary photo onto an untextured mesh. That cannot synthesize unseen surfaces or recover separate glass/metal material channels. Model selection alone will not fix that pipeline. The current documentation also labels the selected mini Turbo runtime inconsistently as 2.1. See `rust/crates/sh3d-workshop/src/backends.rs`, `rust/crates/sh3d-app/src/furniture_workshop.rs`, and `rust/crates/sh3d-workshop/README.md`.

## Models and practical limits

| Candidate | What it supplies | 12 GB / Windows assessment |
|---|---|---|
| Hunyuan3D 2 mini Turbo | 0.6B distilled geometry model | Small and fast, but not the strongest available geometry checkpoint. Does not itself generate textures. |
| Hunyuan3D 2 full | 1.1B geometry; separate Paint 2.0 | Official documentation lists 6 GB shape and 16 GB combined shape/paint. Stage unloading or low-VRAM mode is required for the complete pipeline here. |
| Hunyuan3D 2mv full | 1.1B trained multiview geometry; separate Paint 2.0 | Best Hunyuan 2.0 candidate for named views. Use full `hunyuan3d-dit-v2-mv`, not `mini` or `turbo`, for the quality comparison. |
| Hunyuan3D 2.1 | 3.3B shape and 2B PBR paint | Official figures are 10 GB shape, 21 GB paint, 29 GB combined. Shape alone fits; the complete documented pipeline does not fit 12 GB without additional offloading. |
| TRELLIS.2-4B | Shape plus generated PBR attributes, 512/1024/1536 | Official Python runtime documents Linux and 24 GB. A low-memory port is necessary. |
| Pixal3D / Pixal3D multiview | TRELLIS.2 fine-tune with pixel-aligned image conditioning | Promising fidelity; trained multiview weights released September 2026. Requires matching cameras, and native C++ currently only supports one image. |

Hunyuan 2.0 sizes and variants come from the [official model table](https://github.com/Tencent-Hunyuan/Hunyuan3D-2). Hunyuan 2.1 sizes and memory figures come from its [own repository](https://github.com/Tencent-Hunyuan/Hunyuan3D-2.1), which should take precedence over older tables in the 2.0 repository. TRELLIS.2 requirements and limitations come from the [Microsoft model card](https://huggingface.co/microsoft/TRELLIS.2-4B). Pixal3D's newer inference behavior is in the [official repository](https://github.com/TencentARC/Pixal3D).

## Native TRELLIS.2 runtime

`pwilkin/trellis.cpp` has a complete image-conditioning, geometry, texture, UV unwrap, texture bake, and GLB path. It supplies Windows CUDA and Vulkan archives. v0.8.1 was released on 2026-09-25. Prefer CUDA on this NVIDIA card. Its maintained postprocess produces UV-textured GLBs with base-color/opacity and metallic-roughness maps. Prebuilt binaries do not include the optional quad retopology tools. [Runtime overview](https://github.com/pwilkin/trellis.cpp), [release assets](https://github.com/pwilkin/trellis.cpp/releases/tag/v0.8.1)

The documented 1024 benchmark fits a 16 GB card; that is not proof of a 12 GB ceiling. The runtime frees model stages in sequence. F16 weights total about 16.5 GB on disk; Q8 about 9.5 GB; Q4 about 6 GB. Q8 is the first fallback, preserving more precision than Q4. Quantization targets 2D matrix weights, while norms and other sensitive tensors stay at their original precision. It reduces weights, not all activation or mesh-processing buffers. [Installation and quantization options](https://github.com/pwilkin/trellis.cpp/blob/v0.8.1/docs/getting-started.md), [quantizer source](https://github.com/pwilkin/trellis.cpp/blob/v0.8.1/tools/quantize_gguf.py)

Full model set in `ilintar/trellis2-gguf`: `birefnet.gguf`, `dinov3.gguf`, `ss_flow.gguf`, `ss_dec.gguf`, `shape_flow_512.gguf`, `shape_flow_1024.gguf`, `shape_dec.gguf`, `tex_flow_512.gguf`, `tex_flow_1024.gguf`, `tex_dec.gguf`. The `q8/` and `q4/` directories retain those filenames. These are third-party conversions of the official checkpoints. Pin downloads and verify hashes rather than tracking moving `main`. [GGUF model repository](https://huggingface.co/ilintar/trellis2-gguf/tree/main)

The native server's contract is synchronous `POST /generate`, multipart `image`, with per-request `seed`, `resolution`, `bg_removal`, and newer model/camera options. `GET /health` returns `ok`. It is not the existing workshop's `/api/generate` asynchronous contract. A process wrapper or dedicated adapter must implement progress, cancellation, output validation, and bounded downloads. Use CLI execution if a separate process per generation is the cleanest way to release GPU memory. [Server source](https://github.com/pwilkin/trellis.cpp/blob/v0.8.1/src/trellis-server.cpp)

Useful CLI controls: `--res 1024`, `--steps 12`, `--atlas 2048`, `--seed`, `--require-gpu`, `--models`, and `--bg-removal birefnet`. Preserve the full 1024 shape/texture path during the quality comparison. Increasing atlas size cannot restore geometry or texture details the model did not infer. The code may use a 512 texture decode on dense 1024 results; record the effective setting, not only the requested geometry resolution. [Generation implementation](https://github.com/pwilkin/trellis.cpp/blob/v0.8.1/src/trellis_cli.cpp)

The similarly named `localai-org/trellis2cpp` is now more complete than its `rms80` parent. Its current `pbr-textures` branch has shape and PBR inference, reports about 10 GB VRAM for a 1024 run on a 16 GB RTX 50-series card, and offers optional UV export. Its default is dense vertex color and a custom metallic/roughness attribute. That default is a poorer match for the workshop's textured, simplified catalog export. Neither native project currently provides multiview inputs. [LocalAI fork](https://github.com/localai-org/trellis2cpp/tree/pbr-textures)

## Exact multiview routes

### A. Practical TRELLIS.2 velocity fusion

`visualbruno/ComfyUI-Trellis2` implements `FlowEulerMultiViewSampler` and `run_multiview`. At each Euler step it predicts a velocity independently for each image on the same current latent, applies per-view classifier-free guidance and rescaling, and then blends the velocities with spatial weights. Named front/back/right/left views receive scores `z`, `-z`, `x`, `-x`; a softmax with temperature 2 produces normalized weights. Dense coordinates use a regular grid; sparse coordinates use their normalized voxel positions. The blended velocity updates the one shared latent. The code applies this to sparse structure, both shape cascade passes, and texture. It does not rotate latents or condition on calibrated cameras. [Sampler implementation](https://github.com/visualbruno/ComfyUI-Trellis2/blob/b0e84c0f29857a444e8bcb5b9be2ea218e96efd0/trellis2/pipelines/samplers/flow_euler.py), [pipeline implementation](https://github.com/visualbruno/ComfyUI-Trellis2/blob/b0e84c0f29857a444e8bcb5b9be2ea218e96efd0/trellis2/pipelines/trellis2_image_to_3d.py)

Porting recommendation: add sequential image conditions to `sample_flow` in native `flow_runner.cpp`; retain one model/graph allocation and reuse it for each view. Accumulate one CPU velocity buffer. Preserve native finite-value guards and CFG rescaling. Cache each image's 512 and 1024 DINO conditions after preprocessing, then unload the encoder. This adds compute approximately proportional to view count, without multiplying resident model weights. Do not concatenate a collage or silently average DINO patch locations; those approaches are different from the cited algorithm.

The exact source uses view labels rather than arbitrary azimuths. Extending weights to a camera direction dot-product would be a new heuristic and needs its own comparison. For a three-quarter image, uniform prediction blending or using it as the main image is more honest than mislabeling it as a right elevation. Calibrated geometric reconstruction is not provided by this method.

### B. Microsoft's original TRELLIS multi-image algorithm

TRELLIS 1 exposes `run_multi_image` with two inference-time methods: round-robin one image per diffusion step, or averaging conditional velocity predictions at every step. Neither requires another checkpoint. The second costs more inference but lets every image influence every step. This is an official precedent for such conditioning, not evidence that TRELLIS.2 has official multiview support. [Microsoft multi-image source](https://github.com/microsoft/TRELLIS/blob/442aa1e1afb9014e80681d3bf604e8d728a86ee7/trellis/pipelines/trellis_image_to_3d.py)

Do not copy TRELLIS 1's guidance arithmetic unchanged. TRELLIS.2 uses `g * positive + (1-g) * negative`, with shape guidance 7.5 and texture guidance 1.0. The native sampler already implements the correct convention. Defaults are 12 steps per flow, structure rescale 0.7, shape rescale 0.5, texture rescale 0.0. [Official TRELLIS.2 pipeline configuration](https://huggingface.co/microsoft/TRELLIS.2-4B/blob/main/pipeline.json), [native flow sampler](https://github.com/pwilkin/trellis.cpp/blob/v0.8.1/src/flow_runner.cpp)

### C. Trained Pixal3D multiview

The official `inference_mv.py` loads `pipeline_mv.json` and separate `ckpts/*_mv` weights. Inputs are image files plus `transforms.json`, with camera-to-world matrices and horizontal FOV. The first camera should be canonical front. All views retain the supplied framing, so changing crops without updating cameras breaks conditioning. The shipped preset assumes four cardinal views at 20-degree FOV and eye level. Our front/right/three-quarter input set cannot truthfully use that preset unchanged. [Official multiview runner](https://github.com/TencentARC/Pixal3D/blob/f7cf38429b0bd264f1995f0f8743a88b1c728b94/inference_mv.py)

This path projects each view's image features onto a shared 3D grid and combines those features using the trained model configuration. It is a materially stronger basis for multiview than velocity averaging, provided cameras match. [Multiview feature extractor](https://github.com/TencentARC/Pixal3D/blob/f7cf38429b0bd264f1995f0f8743a88b1c728b94/pixal3d/trainers/flow_matching/mixins/image_conditioned_proj.py)

The native Pixal3D port supports single images only, has no MoGe-2 FOV estimator, and has no end-to-end numerical parity result on released weights. Its 512 path lacks texture weights. Its NAF texture stage has a large activation footprint, making it a riskier first choice on 12 GB than vanilla TRELLIS.2. [Native Pixal3D limitations](https://github.com/pwilkin/trellis.cpp/blob/v0.8.1/docs/pixal3d/README.md)

`Quentincls/localmesh-engine` is a promising Windows implementation of Pixal3D multiview with 8 GB measurements and staged FP8 weights. It provides prebuilt Python 3.12/Torch 2.8/CUDA 12.8 extensions and estimates azimuth. It deliberately zeroes metallic output and retains nominal elevation/FOV, which are important limitations for this cabinet. Treat it as implementation evidence and a comparison candidate, not an automatic default. [Engine description](https://github.com/Quentincls/localmesh-engine), [installation matrix](https://github.com/Quentincls/localmesh-engine/blob/main/docs/INSTALL.md)

### D. Hunyuan3D 2mv

The exact full geometry checkpoint is `tencent/Hunyuan3D-2mv`, subfolder `hunyuan3d-dit-v2-mv`, variant `fp16`. The official example supplies a dictionary of named views to `Hunyuan3DDiTFlowMatchingPipeline`, uses 50 steps, then invokes `Hunyuan3DPaintPipeline` from `tencent/Hunyuan3D-2`. That example paints from the front image. A separate official Paint Turbo example accepts multiple image references. Neither permits assuming a three-quarter view is an orthographic right view. [Full multiview shape and paint example](https://github.com/Tencent-Hunyuan/Hunyuan3D-2/blob/f8db63096c8282cb27354314d896feba5ba6ff8a/examples/textured_shape_gen_multiview.py), [multiple-reference Paint example](https://github.com/Tencent-Hunyuan/Hunyuan3D-2/blob/f8db63096c8282cb27354314d896feba5ba6ff8a/examples/fast_texture_gen_multiview.py)

## Inputs and acceptance tests

The following are project recommendations, not model guarantees:

1. Keep one furniture item per job. Let the user add several photos of that same item, select a main view, and label known sides. Keep every source and effective generation setting in provenance.
2. Remove annotations, arrows, dimension lines, and background before encoding. Preview the mask. Transparent cabinet panels and metal highlights make generic background removal unreliable; preserve alpha cutouts and let users correct them.
3. Use measured width, depth, and height as explicit centimeters applied to the Furniture Catalog asset. They are not model conditioning unless a separate geometry-constraint implementation uses them. For the supplied test, verify 80 x 66 x 270 cm with the user-provided markings rather than inferring physical scale from pixels.
4. Omit a freeform generation-prompt box for these image-only checkpoints. A description can name the asset and record material intent, but claiming it changes generation would be false. Text-to-image preprocessing is an extra model and can alter the intended item.
5. Compare fixed-seed full-F16 1024 single-image and multiview outputs against the current mini Turbo output and full Hunyuan2mv if practical. Inspect front, right, rear, and oblique renders. Score silhouette, dimensions, shelf count, thin frame survival, glass opacity, material coverage, seams, disconnected debris, and import success.
6. Preserve meaningful separate components. A cabinet's shelves, handles, and glazing may be disconnected. Keeping only the largest component can delete valid furniture parts.
7. Keep the generated GLB with PBR maps as the master. Export a compatible OBJ/MTL/PNG representation for SH3F where required, but preserve opacity and document the PBR-to-Phong loss. Verify textured reload from the produced SH3F, not just successful ZIP creation.
8. Use measured peak GPU memory and elapsed time to select the strongest passing preset. Retain a small graphics-driver/UI margin; forcing the whole 12 GB into compute risks paging and apparent hangs. Report any automatic lower-resolution retry in the result.

## Licenses and provenance

TRELLIS.2 code and weights use MIT, as does `trellis.cpp`. Pixal3D code/model use MIT but bundled dependencies have their own terms. The DINOv3 encoder's license and attribution still apply when weights come from an ungated mirror. BiRefNet can replace the RMBG-2.0 dependency; changing a download location does not change its license. [TRELLIS.2 license](https://github.com/microsoft/TRELLIS.2/blob/main/LICENSE), [runtime license](https://github.com/pwilkin/trellis.cpp/blob/v0.8.1/LICENSE), [Pixal3D dependency notice](https://github.com/TencentARC/Pixal3D/blob/master/NOTICE)

Hunyuan 2.0/2.1 use Tencent Community licenses, not MIT or Apache. Their stated territory excludes the EU, UK, and South Korea, and the agreements contain a separate commercial-license threshold and distribution requirements. Keep generation provenance separate from claims that an output is MIT merely because the inference code is MIT. [Hunyuan 2.0 terms](https://github.com/Tencent-Hunyuan/Hunyuan3D-2/blob/main/LICENSE), [Hunyuan 2.1 terms](https://github.com/Tencent-Hunyuan/Hunyuan3D-2.1/blob/main/LICENSE)

## Revisions inspected

| Repository | Revision |
|---|---|
| `pwilkin/trellis.cpp` v0.8.1 | `c0bed38c1578f7e36e3e50c8ff1e38fa0d47583f` |
| `visualbruno/ComfyUI-Trellis2` | `b0e84c0f29857a444e8bcb5b9be2ea218e96efd0` |
| `microsoft/TRELLIS.2` | `75fbf0183001ed9876c8dbb35de6b68552ee08bd` |
| `microsoft/TRELLIS` | `442aa1e1afb9014e80681d3bf604e8d728a86ee7` |
| `TencentARC/Pixal3D` master | `f7cf38429b0bd264f1995f0f8743a88b1c728b94` |
| `Tencent-Hunyuan/Hunyuan3D-2` | `f8db63096c8282cb27354314d896feba5ba6ff8a` |

No GPU inference or model downloads were performed by this research task. Local benchmarks and their outputs belong in the upgrade verification record before marking the chosen configuration validated.

## Follow-up after the first cabinet tests

The implementation agent reports that full-F16 TRELLIS.2 from the three-quarter image produces a recognizable cabinet with contents but insufficient depth. Equal-weight conditioning from front, side, and three-quarter images produced a large textured plane and a small cabinet. This rejects uniform multi-image averaging as the current furniture default. These are observations reported by the implementation agent; this research task did not run or independently inspect those generations.

The next comparison should be **full Hunyuan3D-2mv shape from the known front and side elevations**, followed by neural texture synthesis. Do not spend the next iteration claiming arbitrary `.7/.15/.15` prediction weights are an established method. Those weights may be tested as an explicitly experimental heuristic, but no upstream recommendation for them was found. Microsoft's round-robin sampler has precedent, yet its source gives no guarantee that it fixes view orientation conflicts in TRELLIS.2. Keep the passing single-image TRELLIS result for comparison.

### Spatial TRELLIS fusion caveats

The exact ComfyUI implementation uses `coords[:, 1]` as its `z` score and `coords[:, 3]` as `x`; the first column is batch. Normalization divides by the sampler's latent-grid resolution, not final mesh resolution. Its dense path assumes tensor layout `B,C,Z,Y,X`. Therefore a C++ port must map the sparse axes to its own coordinate convention explicitly. Simply using the GLB's world-space `z` axis will not reproduce the source. The implementation accepts four cardinal labels only. An intermediate-angle direction dot-product is a new extension, and the code does not transform the latent into each camera's frame. [Exact spatial weighting source](https://github.com/visualbruno/ComfyUI-Trellis2/blob/b0e84c0f29857a444e8bcb5b9be2ea218e96efd0/trellis2/pipelines/samplers/flow_euler.py)

### Full Hunyuan2mv comparison recipe

Use `tencent/Hunyuan3D-2mv/hunyuan3d-dit-v2-mv` FP16, 50 inference steps, guidance 5.0, octree 384, and 20,000 decoder chunks as the first quality run. The official MV example uses octree 380 and omits guidance, whose FlowMatching API default is 5.0. An earlier note suggested 7.5; that was not the MV example's default. Use a dictionary containing only correctly labeled cardinal views. Hunyuan's preprocessor maps `front=0,left=1,back=2,right=3`, and describes index 1 as clockwise 90 degrees from front. Match the actual object/camera convention before assigning a side. Do not put the three-quarter input in a cardinal slot. [Model configuration](https://huggingface.co/tencent/Hunyuan3D-2mv/blob/main/hunyuan3d-dit-v2-mv/config.yaml), [view preprocessing](https://github.com/Tencent-Hunyuan/Hunyuan3D-2/blob/f8db63096c8282cb27354314d896feba5ba6ff8a/hy3dgen/shapegen/preprocessors.py)

Unload the shape model before constructing paint. Select `hunyuan3d-paint-v2-0` explicitly, because the current `from_pretrained` default is the Turbo subfolder. Mainline Paint exposes `enable_model_cpu_offload()` on both its delight and multiview Diffusers pipelines. Mainline shape exposes the same method. A separate stage process offers a clearer release boundary than relying on the CUDA allocator cache. [Paint loader and offload](https://github.com/Tencent-Hunyuan/Hunyuan3D-2/blob/f8db63096c8282cb27354314d896feba5ba6ff8a/hy3dgen/texgen/pipelines.py), [shape offload](https://github.com/Tencent-Hunyuan/Hunyuan3D-2/blob/f8db63096c8282cb27354314d896feba5ba6ff8a/hy3dgen/shapegen/pipelines.py)

There is also an established low-VRAM implementation: `deepbeepmeep/Hunyuan3D-2GP` supports full `--mv` on Windows, claims a default profile 3 budget around 9 GB, and supplies lower-memory profiles. Its app extracts shape and paint components into an `mmgp` offload profile and enables paint VAE slicing. This gives a concrete fallback if ordinary model offload still exceeds memory. It is an implementation claim, not a verified measurement on this 3080 Ti. [2GP runtime](https://github.com/deepbeepmeep/Hunyuan3D-2GP), [offload wiring](https://github.com/deepbeepmeep/Hunyuan3D-2GP/blob/main/gradio_app.py)

Build against the portable runtime's exact Python/Torch ABI. Hunyuan 2.0's extension is called **`mesh_processor`**, while 2.1 calls its extension `mesh_inpaint_processor`. For 2.0, run the CUDA rasterizer's `setup.py` through the target Python using the configured MSVC/CUDA environment, then build `hy3dgen/texgen/differentiable_renderer/setup.py build_ext --inplace`. The renderer setup already chooses MSVC flags on Windows. Its old `.bat` invokes `g++` and hardcodes Python 3.12, so that is not the right build route for an arbitrary portable interpreter. [Rasterizer build](https://github.com/Tencent-Hunyuan/Hunyuan3D-2/blob/main/hy3dgen/texgen/custom_rasterizer/setup.py), [renderer build](https://github.com/Tencent-Hunyuan/Hunyuan3D-2/blob/main/hy3dgen/texgen/differentiable_renderer/setup.py)

Paint 2.0 generates an RGB atlas, and its mesh writer creates a `SimpleMaterial`. It does **not** recover the per-texel metallic, roughness, and opacity channels that make TRELLIS.2 attractive for this cabinet. Correct geometry with Paint 2.0 may still be the better SH3F result, but do not describe that output as generated PBR glass. For glass surfaces the pipeline needs explicit material correction or a separately validated PBR texturing stage. [Texture save implementation](https://github.com/Tencent-Hunyuan/Hunyuan3D-2/blob/main/hy3dgen/texgen/differentiable_renderer/mesh_utils.py), [RGB conversion](https://github.com/Tencent-Hunyuan/Hunyuan3D-2/blob/main/hy3dgen/texgen/differentiable_renderer/mesh_render.py)

## Follow-up after identifying the erased side panel

The implementation agent found that BiRefNet removed the cabinet's pale side panel. The initial thin geometry and failed three-view fusion therefore do not isolate model quality. Repeat the comparison with corrected masks before choosing the production model. Keep the same masks, seed, and export settings across the reruns.

Native `trellis.cpp` auto mode preserves source alpha only when at least one pixel has alpha below 250. An all-opaque RGBA file still receives background removal. Give the corrected image a transparent border and keep the entire object silhouette opaque in the input mask, including glass and pale panels. Omit `--bg-removal` to use auto mode, or select `--bg-removal threshold`, which preserves supplied alpha. Explicit `--bg-removal birefnet` overrides the auto bypass. `--dump-bg --bg-only` provides a cheap inspection pass. Its output is premultiplied RGBA, so do not repeatedly feed that dump back through preprocessing. [Native preprocessing](https://github.com/pwilkin/trellis.cpp/blob/v0.8.1/src/preprocess.cpp), [auto selection](https://github.com/pwilkin/trellis.cpp/blob/v0.8.1/src/trellis_cli.cpp)

For arbitrary front/side/three-quarter inputs, the least invasive established inference-time algorithm remains Microsoft's original round-robin image conditioning. Select image `step % image_count` for that whole Euler step, and keep the same image for conditional/unconditional CFG evaluation. It needs no view-axis assumptions or extra checkpoint. This is a TRELLIS 1 precedent being adapted to TRELLIS.2, not trained multiview reconstruction. The existing equal-velocity implementation should also get one corrected-mask comparison before attributing its failure to fusion. Spatial ComfyUI fusion is a separate candidate for correctly labeled cardinal images, but does not directly support the three-quarter camera. Neither source establishes `.7/.15/.15` weights as a recommended setting. [Original sampler](https://github.com/microsoft/TRELLIS/blob/442aa1e1afb9014e80681d3bf604e8d728a86ee7/trellis/pipelines/trellis_image_to_3d.py)

### Hunyuan geometry with TRELLIS PBR

There is no upstream native CLI flag to pass an arbitrary mesh into `pwilkin/trellis.cpp` for texture inference. Its shipped model set lacks the shape encoder. `--dump-post` and postprocess replay reuse a previously inferred voxel texture field; they do not generate materials for new input geometry. A native hybrid requires adding mesh voxelization and shape encoding, so this is not a small CLI wiring change. [CLI flags](https://github.com/pwilkin/trellis.cpp/blob/v0.8.1/src/trellis_args.cpp), [generation stages](https://github.com/pwilkin/trellis.cpp/blob/v0.8.1/src/trellis_cli.cpp)

Microsoft does provide an official Python texturing pipeline:

```python
from trellis2.pipelines import Trellis2TexturingPipeline

pipeline = Trellis2TexturingPipeline.from_pretrained(
    "microsoft/TRELLIS.2-4B", config_file="texturing_pipeline.json"
)
pipeline.cuda()
textured = pipeline.run(
    mesh, image, seed=42, resolution=1024, texture_size=2048,
    preprocess_image=False,
    tex_slat_sampler_params={"steps": 12, "guidance_strength": 1.0},
)
textured.export("textured.glb", extension_webp=False)
```

Here `image` must already contain the correctly cropped and composited conditioning image. The official example accepts a `trimesh.Trimesh` and a PIL image. [Texturing example](https://github.com/microsoft/TRELLIS.2/blob/75fbf0183001ed9876c8dbb35de6b68552ee08bd/example_texturing.py)

The pipeline voxelizes the supplied mesh, encodes shape, predicts PBR, and bakes onto the supplied geometry. Its standard `run` normalizes geometry into a centered unit cube and discards existing UVs in preprocessing. Reapply physical dimensions afterward. It predicts alpha but exports `alphaMode='OPAQUE'`, requiring material-mode correction to use transparency. Low-VRAM mode defaults on and stages the encoder, texture flow, and decoder separately, but no verified 12 GB measurement was found for this cabinet. Required compiled modules include `o_voxel`, `cumesh`, `nvdiffrast`, and `flex_gemm`. [Official texturing implementation](https://github.com/microsoft/TRELLIS.2/blob/75fbf0183001ed9876c8dbb35de6b68552ee08bd/trellis2/pipelines/trellis2_texturing.py)

The extra encoder is `ckpts/shape_enc_next_dc_f16c32_fp16.safetensors`, 708,797,208 bytes in the model repository. The remaining texture flow and decoder stages match the ordinary pipeline, though native GGUF files cannot be loaded by this Python API. Defaults are 12 texture steps, guidance 1.0, rescale 0, guidance interval 0.6 to 0.9, and time rescale 3.0. Use 512 or 1024 for the official baseline; the ComfyUI fork separately adds 1536 handling. [Texturing model configuration](https://huggingface.co/microsoft/TRELLIS.2-4B/blob/main/texturing_pipeline.json), [encoder checkpoint](https://huggingface.co/microsoft/TRELLIS.2-4B/blob/main/ckpts/shape_enc_next_dc_f16c32_fp16.safetensors)

The existing Windows route is `visualbruno/ComfyUI-Trellis2`, which exposes `texture_mesh(mesh, image, ...)` and `texture_mesh_multiview(mesh, front, back, left, right, ...)`. It supports `texture_alpha_mode`, `low_vram`, `keep_models_loaded`, and the same cardinal spatial fusion. Its repository supplies CPython 3.11/3.12 wheels for Torch 2.7 and 2.8, plus newer combinations. Match every wheel to the selected Python/Torch/CUDA environment. This is viable as a separate Python worker if Hunyuan geometry wins; it is a much larger dependency addition than correcting masks in the existing native worker. [Texturing methods](https://github.com/visualbruno/ComfyUI-Trellis2/blob/b0e84c0f29857a444e8bcb5b9be2ea218e96efd0/trellis2/pipelines/trellis2_image_to_3d.py), [Windows wheel matrix](https://github.com/visualbruno/ComfyUI-Trellis2/tree/b0e84c0f29857a444e8bcb5b9be2ea218e96efd0/wheels/Windows)

The downloaded portable Hunyuan source already contains the full MV image encoder and preprocessor matching the downloaded config. Its `from_single_file(ckpt_path, config_path, device='cpu', dtype=torch.float16, use_safetensors=True)` uses `accelerate.init_empty_weights` and `load_state_dict(assign=True)`, which avoids a duplicate large random initialization. It exposes CPU offload. This compatibility check inspected source only; loading and inference remain for the implementation benchmark. Local source: `tmp/hunyuan-runtime/extracted/Hunyuan3D2_WinPortable/Hunyuan3D-2/hy3dgen/shapegen/pipelines.py` and adjacent `preprocessors.py`/`models/conditioner.py`.
