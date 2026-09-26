# Sweet Home 3D Rust parity port

This workspace is an in-progress Rust implementation of Sweet Home 3D 7.5 / SVN
r9047. The official Java source beside this folder is the authoritative parity
reference. Original GPL artwork may be embedded from that source tree; Java code
is never linked into the Rust desktop binary.

The baseline was rechecked on 2026-08-15: the official site still identifies
7.5 as the current release and SourceForge still reports SVN HEAD r9047. This is
the source snapshot in the workspace, not a packaged `.exe` application.

The rewrite is split so that behavior can be compared module by module:

- `sh3d-core`: home domain model and geometry.
- `sh3d-catalog`: source-derived built-in and external SH3F/SH3T catalogs,
  locale overlays, and typed library content.
- `sh3d-command`: generated, typed action metadata and runtime action state.
- `sh3d-content`: content identity, archive scopes, SHA-1, and digest manifests.
- `sh3d-export`: deterministic Java-style furniture CSV, plan SVG, OBJ/MTL,
  and PDF/print backends.
- `sh3d-help`: bounded localized help bundles, pages/resources, links, history,
  and deterministic search/session state.
- `sh3d-i18n`: bounded Java resource-bundle fallback, 19-language strings,
  action metadata, formatting, plural, key-stroke, and label semantics.
- `sh3d-photo`: bounded deterministic offline photo rendering, including the
  Java camera-time/compass sun-sky projection.
- `sh3d-plugin`: bounded legacy `.sh3p` metadata/class compatibility, a
  declarative action bridge, and an opt-in out-of-process Java 8 host providing
  live original Home/controller/preferences/undo objects for controlled
  bytecode plug-ins, including separately approved Swing/EDT desktop UI and
  SHA-256-pinned JNI library deployment.
- `sh3d-platform`: source-compatible `-open` parsing, typed desktop file
  activations, loopback single-instance forwarding, and Windows association
  registration plans.
- `sh3d-io`: SH3D archive inspection, XML-first home reader/exporter, a bounded
  identity-preserving Java object-stream reader/re-encoder, and field-verified
  current Java graph writers for print, levels, cameras, and environment.
- `sh3d-import`: source-derived OBJ/MTL, COLLADA 1.4, Max3DS, and LightWave LWS/LWOB
  furniture/model parsing, resources, materials, limits, and deterministic
  semantic hashes.
- `sh3d-render`: plan transforms and deterministic 2D display lists.
- `sh3d-scene`: deterministic Java-coordinate semantic 3D scene,
  room/wall/opening mesh projection, and source-derived furniture-model
  instancing.
- `sh3d-unreal`: versioned Unreal Engine 5.8 scene/camera interchange used by
  the live architectural renderer.
- `sh3d-recovery`: source-derived dirty-home snapshots, locks, startup salvage,
  and clean/close lifecycle management.
- `sh3d-undo`: Swing-compatible undo history and compound edit semantics.
- `sh3d-video`: source-derived camera-path interpolation and self-contained
  QuickTime MJPEG export.
- `sh3d-workshop`: Furniture Workshop asset generation — local image-to-3D
  backends, a bounded glTF/GLB reader, the editable mesh/material model, and the
  OBJ/MTL bundle writer.
- `sh3d-app`: desktop UI and controllers.

Reference tooling lives outside the production crates: `oracle/java` projects
the original model to canonical JSON, `tools/sh3d-model-oracle` emits the same
projection from Rust, `spec` contains the generated 158-action manifest, and
`tools/parity-fixtures` validates and compares the external real-world home.

The desktop shell currently runs, opens current XML-bearing projects and the
official binary-only legacy home fixture, and saves
verified XML-first `.sh3d` archives with embedded content. Current XML now
round-trips and the real project's exported XML is byte-identical to Java. The
desktop also restores the current home's frame/split/plan-scale properties,
projects the active camera through deterministic room/wall/opening meshes, and
loads embedded OBJ furniture assets and their bounded textures through a
deterministic depth-buffered CPU raster path. It also resolves and paints SH3D
plan background images, room/wall surface textures, ground, sky, and the
source-derived directional, ambient, point, and specular lighting projection.
An opt-in bounded visibility-shadow path preserves the byte-compatible legacy
preview mode. Furniture plan icons/model top views and room
floor images load on bounded generation-checked background workers; detailed
3D assets use a separate worker so the project window remains interactive
while the images and models fill in. Selection overlays, moving/deleting items,
wall/room creation, pan, and zoom are interactive. The export layer reproduces
the real project's Java furniture CSV bytes exactly and provides deterministic
SVG, OBJ/MTL, and PDF/print foundations, with desktop save workflows and an
undoable Page Setup dialog. Deterministic photo and camera-path/MJPEG backends
are also present; both source-derived creation dialogs render on cancellable
background workers, report bounded progress, preview their results, and save
PNG or self-contained `.mov` files. A resizable in-memory Print Preview now
shows source-ordered furniture, plan, and 3D pages with keyboard navigation.
It is still not
a functional replacement: broader historical migrations, many property
dialogs/controllers, exact font/widget/Java3D pixels, native print-dialog integration, and
platform behavior remain tracked in the parity matrix.

The 3D pane now prefers the checked-in Unreal Engine 5.8 viewer when a packaged
viewer is available. The bridge sends the already-resolved room, wall,
furniture, texture, material, light and camera data to Unreal, embeds its window
back into the desktop pane, and enables Lumen GI/reflections, hardware ray
tracing with software fallback, Nanite, Virtual Shadow Maps, TSR, MegaLights,
Sky Atmosphere, volumetric clouds and fog. Package the project under
[`unreal/SweetHome3DUnreal`](unreal/SweetHome3DUnreal), set
`SH3D_UNREAL_VIEWER` to a custom packaged executable, or set
`SH3D_UNREAL_EDITOR` to `UnrealEditor.exe` for development. Without either, the
existing WGPU renderer remains active and the viewport reports the missing
Unreal runtime instead of failing to open.

The protocol uses local Visual Assets, stable Scene Objects, a renderer-ready
capability handshake, bounded acknowledged generations, immutable recovery
snapshots, automatic child-process restart, project-time sun synchronization,
and camera feedback from the embedded Unreal window. The controllable peer in
`tools/sh3d-unreal-smoke-viewer` exercises that same negotiated live transport
and recovery path in workflow tests. The project-owned fixture and packaged
baseline report are documented in
[`tools/sh3d-unreal-acceptance/README.md`](tools/sh3d-unreal-acceptance/README.md).

Run all checks with `cargo test --workspace`. Run the current desktop port with
`cargo run -p sh3d-app`; the workspace's optimized, debuggable development
profile keeps the CPU renderer responsive without requiring a release build.
Open a current XML-bearing project read-only with
`cargo run -p sh3d-app -- "C:\path\to\project.sh3d"`. Use `--release` only when
you need maximum runtime performance and don't need the faster development
build cycle.

Parity status is tracked in [`docs/PARITY_MATRIX.md`](docs/PARITY_MATRIX.md).
Reference inputs and their immutable fingerprints are recorded in
[`docs/FIXTURES.md`](docs/FIXTURES.md).

## Furniture Workshop

The **Workshop → Furniture Workshop…** window is an addition to the port, not a
port of a Java feature, so it lives in its own menu and leaves the source-derived
menus untouched. It turns photographs of a piece of furniture into a catalog
entry: photos are sent to a local image-to-3D model server, the returned GLB is
decoded into an editable mesh, and the user corrects the real-world size,
material colours, metallic/roughness, opacity and textures before the piece is
written as an OBJ bundle and added to the catalog through the normal furniture
import path.

No model weights or inference code ship with the application. The default
backend is Microsoft **TRELLIS.2** driven through the MIT-licensed `trellis2cpp`
server on `http://127.0.0.1:8742`; **Hunyuan3D 2.1** is available as an
alternative but is never selected automatically because its licence excludes the
EU, the UK and South Korea. See
[`crates/sh3d-workshop/README.md`](crates/sh3d-workshop/README.md) for the server
APIs and the format details.

The workshop only accepts real inference: a server that reports itself as a
stub, mock or placeholder is refused, both when the connection is tested and
when a result comes back. The server can be launched from the window itself with
**Start server**, which supervises the process and reports when it is genuinely
reachable.

The canonical visual profile is Windows 11, 100% display scaling, the bundled
Temurin JDK 8u502 reference runtime, English locale, and the system Swing look
and feel. Window chrome is measured separately from the application client area.
