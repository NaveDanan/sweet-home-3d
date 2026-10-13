# Furniture Workshop

Generate textured furniture locally, correct its dimensions and materials, then
press **Add to furniture**. The action adds the piece to the Furniture Catalog
and writes a portable `.sh3f` containing OBJ/MTL/PNG, an icon, dimensions and the
original GLB. Model stages exit after each job and release their GPU allocations.
Cancel terminates the owned inference process.

## Model selection

| Input | Full model | Default profile |
|---|---|---|
| One photo | TRELLIS.2 4B F16 | 1536 geometry; 24 shape/24 texture steps; 4096 atlas |
| Two to five photos | Hunyuan3D 2mv FP16 + Paint 2.0 | 512 octree; 50 shape/30 paint steps; 4096 atlas |

Adding a second photo selects Hunyuan. Label straight-on front, right, back and
left photos; these guide its trained multiview geometry model. Other angles are
**Appearance references**. All photos guide Paint. Only one photo may occupy
each cardinal view. TRELLIS accepts one photo: tested inference-time view
averaging lost detail and is not shipped.

TRELLIS synthesizes color, metallic, roughness and opacity. Hunyuan Paint 2.0
synthesizes RGB and exports an opaque, nonmetallic material; it does not infer
physical glass or metal properties. The material editor can adjust these.
Legacy mini Turbo and HTTP adapters remain for existing integrations, but are
not the recommended UI choices and reject unsupported extra images.

Both full models fit the tested RTX 3080 Ti (12 GB), with 32 GB system RAM.
The final TRELLIS 1536/4096 run took 687 seconds and peaked at 10,935 MiB total
GPU memory, including other desktop apps. Full Hunyuan at 512 octree with a
4096 atlas took 236 seconds; Paint's peak Torch reservation was 5,070 MiB.
Measurements depend on the object; use Standard detail if a larger reconstruction
exhausts memory. No quantization was needed.

## Input and output

Crop out labels, dimension arrows and other objects. Background removal first
shows cutouts for review because it can erase pale panels and glass. For a
tightly cropped product photo on white, disable it to retain the whole object.
Existing alpha mattes are respected. All photos must depict the same furniture.

Width, depth and height are optional centimeters. They control catalog size and
preview proportions, not image-model conditioning. Text prompts are absent
because these checkpoints do not support them. Occluded geometry is inferred;
inspect all sides before adding the piece. Disconnected shelves, handles and
display objects are retained. The default generation target is 100,000 triangles.
Reduction happens before texture baking. Once UVs and textures are baked, the
workshop preserves the returned triangles and normals even if their count is
higher. Reducing that mesh without rebaking distorted the cabinet's surfaces.

The SH3F stores standard OBJ/MTL textures for Sweet Home 3D compatibility and the
original GLB for PBR preservation. The Rust application also retains physical
maps in its companion material manifest; traditional OBJ viewers approximate
them. Native results without textures fail instead of using photo projection.

The live renderers classify opaque and glass regions using their actual atlas
coordinates. Nearly opaque generated texels, alpha 254/255, render as solid;
genuine glass retains translucency. Unreal converts the scene's bottom-origin
UVs to top-origin texture coordinates. The wgpu preview uploads color textures
only and packs them into multiple texture-array pages. Identical pixels share
storage across imports; each distinct map keeps its original resolution.
Several 4K furniture maps can coexist without overflowing a single atlas.

## Installation

**Install model** downloads pinned files, checks their hashes and builds CUDA
extensions. Windows setup needs Visual Studio C++ Build Tools and a CUDA toolkit;
TRELLIS also needs Git and the Visual Studio CMake tools. Weights need about
16.5 GB for TRELLIS or 14.4 GB for full Hunyuan, plus its portable Python runtime
when absent. Existing verified files are reused.

Development roots are `tmp/trellis-runtime` and
`tmp/hunyuan-runtime/extracted/Hunyuan3D2_WinPortable`. Packaged apps use folders
beside the executable. `SH3D_TRELLIS_RUNTIME` and `SH3D_WORKSHOP_RUNTIME` override
these roots. Job folders retain inputs, settings, logs and original outputs.
Inference is local. An OS file lock prevents overlapping jobs across app instances.

Pins are recorded in `tools/workshop-runtime/`. TRELLIS uses `pwilkin/trellis.cpp`
v0.8.1 at `c0bed38c1578f7e36e3e50c8ff1e38fa0d47583f`, with a small patch for
independent texture steps and glTF opacity. Its adaptive texture decode uses a
clean 512 volume for dense surfaces to avoid a noisy higher-resolution outer
layer, while preserving high-resolution geometry and full model weights.

Hunyuan uses full `hunyuan3d-dit-v2-mv` and `hunyuan3d-paint-v2-0` with portable
runtime v4-cu129. Shape and paint run in separate processes with CPU model
offload. Mesh reduction precedes UV unwrap to keep texture baking practical.

## Modules and sources

`generator` defines inputs/progress; `native` and `hunyuan` own inference;
`local_job` handles worker lifetime and GPU ownership. `gltf` validates models,
`asset` supports editing/simplification, `preview` renders materials and `library`
packages SH3F through `obj`. The app controller is `sh3d-app/furniture_workshop.rs`.

* [TRELLIS.2 model](https://huggingface.co/microsoft/TRELLIS.2-4B) and
  [native runtime](https://github.com/pwilkin/trellis.cpp/tree/v0.8.1): MIT;
  the DINOv3 encoder has a separate Meta license.
* [Hunyuan3D 2 and 2mv](https://github.com/Tencent-Hunyuan/Hunyuan3D-2): Tencent
  Community License; territorial and large-service restrictions appear in the app.
* [Hunyuan3D 2.1](https://github.com/Tencent-Hunyuan/Hunyuan3D-2.1) has newer PBR
  paint, but documents a 21 GB paint requirement and does not replace the trained
  2mv model used here. It was not locally benchmarked.

Research, rejected methods and benchmark evidence are in the repository's
`.scratch/furniture-workshop-upgrade/` folder.
