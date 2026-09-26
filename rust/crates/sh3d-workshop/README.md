# Furniture Workshop

Generates catalog-ready furniture from photographs using a local, open-source
image-to-3D model, then lets the user correct its real-world size, materials and
textures before adding it to the furniture catalog.

This crate is the model-facing half of the feature and contains no UI, so the
whole pipeline is testable without a window. The window and its controller live
in `sh3d-app` (`furniture_workshop.rs`).

## Pipeline

```text
photo ──▶ AssetGenerator ──▶ GLB ──▶ WorkshopAsset ──▶ edits ──▶ OBJ + MTL + textures
                (backends)     (gltf)     (asset)                        (obj)
```

The final bundle is handed to the regular furniture import controller, so a
generated piece is packaged, given an icon, and persisted exactly like a model
the user imported by hand.

## Modules

| Module      | Responsibility |
| ----------- | -------------- |
| `generator` | Backend-neutral request, progress, and result contract |
| `backends`  | Adapters for the local inference servers |
| `http`      | Bounded blocking HTTP/1.1 client used by the backends |
| `gltf`      | Bounded glTF 2.0 / GLB reader |
| `asset`     | Editable mesh, material and texture model |
| `preview`   | Software rasterizer for the live preview |
| `obj`       | OBJ + MTL + texture bundle writer |

## Backends

The desktop application manages a Windows-portable Hunyuan3D runtime. On first
open it asks before downloading the runtime and weights beside the application
executable. After that, the window exposes one **Start** button;
the executable path, arguments, model cache, environment and readiness checks
are internal implementation details.

Development builds also reuse a complete runtime at
`tmp/hunyuan-runtime/extracted/Hunyuan3D2_WinPortable` when run from this
workspace, avoiding a duplicate multi-gigabyte download under `target/debug`.

### TRELLIS.2 through `trellis2cpp`

* Model: [`microsoft/TRELLIS.2-4B`](https://huggingface.co/microsoft/TRELLIS.2-4B) — **MIT**
* Server: [`localai-org/trellis2cpp`](https://github.com/localai-org/trellis2cpp) — **MIT**

This adapter remains available for a future complete `trellis2cpp` server.

Default address `http://127.0.0.1:8742`. The exchange is asynchronous:

```text
POST /api/generate            multipart: image, quality, steps, texture_steps,
                              guidance, background, seed          -> { id }
GET  /api/job/{id}            { state, stage, step, total, error }
GET  /api/glb/{id}?tex=&components=largest                        -> GLB bytes
```

`components=largest` drops the stray floating shells that voxel reconstruction
can leave around a piece of furniture. Export failures are reported in the
`X-Trellis-Error` response header.

### Hunyuan3D 2 mini Turbo (app-managed Windows runtime)

* [`Tencent-Hunyuan/Hunyuan3D-2.1`](https://github.com/Tencent-Hunyuan/Hunyuan3D-2.1) — Tencent Community Licence

The first-run download prompt and the workshop window surface the licence before
use: it does not apply in the European Union, the United Kingdom or South Korea,
and it requires a separate licence above one million monthly active users.

Default address `http://127.0.0.1:8081`, base64 image in a JSON body:

```text
POST /send                    { image, remove_background, texture, seed,
                                octree_resolution, num_inference_steps,
                                guidance_scale, face_count }      -> { uid }
GET  /status/{uid}            { status, model_base64 }
```

## Starting the server from the app

Press **Start**. The app loads the downloaded local model, launches the API on
loopback, waits for the real `/health` or OpenAPI endpoint, and captures output
for diagnosis. There are no executable-path, argument, URL, test or stop
controls in the user interface.

The app owns that process: its output is captured into the collapsible *Server
output* panel, a process that exits during start-up is reported straight away,
and the server is stopped when the workshop/app closes. "Running" means the
workshop actually reached the server API, not merely that a process was spawned.

## Adding a backend
There is no shared API standard for 3D generation — every server defines its own
endpoints, image encoding and job model — so each one needs an adapter.
Implement `AssetGenerator`, add a `BackendKind` variant, and the window picks it
up. Adapters must report progress through the callback and return
`GenerationError::Cancelled` promptly once the cancellation probe returns true.

## Notes on formats

* **One image, one asset.** Each workshop session accepts one source image and
  creates one independent catalog asset. Unrelated images are never combined.
* **Common image formats.** JPEG, PNG, WebP, GIF, BMP and AVIF are normalized to
  PNG before upload. The installed Pillow codec handles AVIF profiles, including
  files whose extension doesn't match their encoded header.
* **Catalog-sized geometry.** Dense Hunyuan meshes are simplified to the user's
  triangle budget (40,000 by default), compacted, re-normalized and validated.
* **Texture fallback.** Geometry-only results receive a cropped front projection
  of the source photo, producing an importable OBJ/MTL/PNG bundle without a CUDA
  compiler or a second paint model.
* **WebP.** TRELLIS.2 exports its atlases through `EXT_texture_webp`, so the
  reader handles that extension and the bundle writer transcodes WebP to PNG,
  which is what the catalog's model loader and the Java original can read.
* **PBR to Phong.** OBJ/MTL has no standard metallic-roughness slot. Materials
  keep their source metallic and roughness values so they stay editable, and
  project onto the `Kd`/`Ks`/`Ns` channels that MTL and the renderer consume.
* **Dimensions.** Sweet Home 3D scales a model into the piece's declared
  width/depth/height box, so the workshop tracks centimetre dimensions
  separately from the mesh's own units and uses the mesh bounds only to keep
  those dimensions proportional.

## Safety

Generated bytes arrive from an external server, so the glTF reader bounds every
allocation before it happens, range-checks all buffer reads, rejects external
buffer and image URIs, and terminates on malformed or cyclic node graphs. The
HTTP client is cleartext-only by design and bounds response size, header size and
header count.
