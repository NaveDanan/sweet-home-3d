# Sweet Home 3D Unreal renderer

This is the native Unreal Engine 5.8 presentation process for the Rust desktop
port. The Rust application remains authoritative for editing, file compatibility,
geometry and material resolution. It publishes immutable scene/camera snapshots;
the Unreal process turns those snapshots into real-time architectural visuals.

The project supports a profile-driven production rendering stack. On a hardware
ray-traced GPU, Interactive and Settled Quality both use Lumen global
illumination and reflections with full hit lighting and Temporal Super
Resolution. Navigation lowers resolution, screen-probe density and reflection
sampling while retaining ray-traced light and environment shadows. Settling restores native
resolution and volumetric effects. Both states keep at
least 720 internal pixels vertically. Startup profiles also support Balanced
and Cinematic, which opt into additional shadow and volumetric effects:

- Lumen global illumination and reflections with hardware ray tracing. Without
  it, runtime house geometry uses screen-space reflections and sky lighting
  because its meshes have no software-Lumen distance fields.
- Cooked Nanite terrain, rocks, and instanced vegetation surrounding the live
  house mesh.
- Ray-traced shadows on hardware, Virtual Shadow Maps on the software fallback,
  Temporal Super Resolution and SM6/DX12. MegaLights is disabled because the
  current runtime translucent materials produce a washed-out lighting result.
- Sky Atmosphere, Sky Light recapture on environment changes, volumetric clouds and volumetric
  fog around the house.
- Parameterized PBR materials with imported technical texture maps.

The live house remains a fast runtime-built, hardware-ray-traceable mesh so
edits can appear without cooking assets. Nanite is used where it can be proven
to have cooked cluster data: the bootstrap creates a high-detail terrain,
organic rocks, and instanced tree canopies, enables Nanite through the 5.8
`StaticMeshEditorSubsystem`, and verifies it again at runtime. The environment
also follows the Sweet Home project camera time and compass-derived sun.

Opaque runtime meshes receive geometry-derived Lumen capture cards before their
scene proxies are created. Connected surface patches use Unreal's actual face
convention, shallow centered depth slabs and at most 32 cards per mesh. Padding
is bounded relative to mesh size for normalized furniture coordinates. Cards
are inputs to secondary bounce and shadowed skylight; real proxy eligibility is
reported separately from GPU coverage validation. `-Sh3dDisableRuntimeLumenCards`
omits attachment and `-Sh3dUseBoundsRuntimeLumenCards` selects the legacy six
outer projections for paired captures with identical lights and skylight mode.

The geometry decoder aligns imported winding with the area-weighted supplied
normals of each edge-connected surface. It welds exact position duplicates at
UV and normal seams, retaining coherent folds, correctly wound architecture,
vertex positions, shading normals and UVs. Renderer status reports corrected
triangle counts so actual imported geometry can be checked alongside images.

Explicit `thin_translucent` intent selects the optical-glass material family in
both compatibility scenes and typed live bindings. Offers that omit the marker
retain the generic alpha material, including translucent fabric. The marker is
part of shader-family identity, so changing it requires a geometry/material
replacement rather than a scalar state update. `-Sh3dLegacyOpticalGlass` selects
the previous translucent parents for same-scene comparisons. Renderer status
separately reports authored optical bindings and bindings whose actual parent
uses the Thin Translucent shading model.

An optional `environment.surroundings_vegetation_instances` list places shipped
whole-tree resources using stable IDs, native centimetre positions, yaw in
radians and positive uniform scale. `broadleaf-tree-small-02` resolves to the
cooked Nanite broadleaf mesh and shares one HISM across instances. Position Z
is the explicit ground elevation; the mesh's actual minimum Z supplies pivot
correction. Explicit trees are consumed before the geometry-owned surroundings
early return, and `hide_surroundings` suppresses them. Changes to their placement
require a geometry publication; sky and light updates retain existing instances.
Renderer status reports requested/installed counts, missing assets and actual
Nanite resource validity. Older scenes omit the list and retain their background.

Scene geometry uses protocol v3: a compact JSON manifest references a packed
little-endian binary vertex/index buffer. The Unreal process publishes a typed
readiness report (actual RHI, hardware ray tracing, Lumen, Nanite, VSM, and
MegaLights state) before the desktop UI claims the renderer is ready. Camera
movement is synchronized back to the Rust home model through an atomic feedback
file, and acknowledged scene generations are deleted to keep long editing
sessions bounded.

Scene updates are incremental. Geometry is exported one mesh group per home
object, each carrying a content hash, and a snapshot may be published as an
update of the generation the viewer acknowledged in its status file: it then
contains only the groups that actually changed, plus the keys of the groups the
viewer must keep. Moving one piece of furniture therefore repacks one object on
the host and rebuilds one static mesh in the viewer, instead of rebuilding the
whole home, its lights, its sky light capture and its cooked environment. The
atmosphere and the lights carry their own revisions and are rebuilt only when
they change. A viewer that no longer holds the base generation - after a
restart, for instance - reports `needs_full_scene`, and the host answers with a
complete snapshot.

## Frame stability and navigation

Wall transparency is a viewing aid. Each wall has a camera component and a
hidden lighting component sharing the same mesh. The lighting component keeps
the wall's original material for shadows and bounced light, including when the
camera component is fully transparent. Material edits update both components;
the transparency slider changes only the camera material. Lumen uses geometry
traces instead of screen traces so seeing through a wall cannot let light
through it. Door and window openings remain part of the shared geometry, and
actual glass retains its light transmission behavior. Photos and videos are
never see-through: while a cinematic capture runs, the lighting components are
shown to the camera in place of the camera components, so walls appear exactly
as opaque as shadows and ray-traced light see them, whether the capture path
traces or settles Lumen. The app's GPU and CPU video renderers likewise ignore
the slider.

The Rust main header's `Walls cutaway` button cycles Down, Cutaway and Full.
Its room icon changes to match the current mode.
Down shows cached solid wall traces; Cutaway lowers interior partitions and
camera-facing outer walls. Viewport State Updates carry the camera mask without
changing Model Generation or rebuilding geometry. Full walls still handle
lighting, and the trace components never cast shadows or enter ray tracing.
Doors remain visible in Cutaway; windows follow their host wall. The reference
images and rendering checks are recorded in `.scratch/walls-cutaway/`.

The interactive viewer synchronizes presentation to the display refresh and
disables the extra game-thread frame queue. The host coalesces camera updates
over at most 8 ms and schedules the final pending sample after a short gesture.
Held aerial and walkthrough keys move once per app frame, independently of OS
key repeat. Native orbit drags retain their press/release state even when 3D
furniture editing is disabled.

Runtime textures include complete, gamma-correct mip chains. Data textures use
linear filtering. This prevents distant floors, fabric and wall textures from
sampling only their highest-resolution image during movement. The bootstrap
also regenerates upward-facing terrain and explicitly cooks instanced-mesh
material permutations for trees and rocks.

`renderer-status.json` exposes individual frame samples for its latest telemetry
window and p95/p99 timings. The acceptance tool's `replay` command can measure a
real exported home and run a separate stationary frame comparison. See
[the acceptance tool](../../tools/sh3d-unreal-acceptance/README.md).

The embedded window is resized to whatever the host gives the 3D pane, which is
rarely the aspect ratio the project was authored at. The project pins
`AspectRatioAxisConstraint=AspectRatio_MaintainXFOV` and the player controller
applies the same constraint to its camera manager, so the requested horizontal
field of view is honoured and the vertical one follows the pane. Without it
Unreal keeps the vertical field of view and a wide or narrow pane shows the
scene stretched or leaning.

## Printing the 3D view

While Unreal presents the 3D view, Print, Print preview and Print to PDF print
the viewer's own image as the 3D page instead of the built-in renderer's. The
host writes `print-capture-request.json` with a new sequence. The viewer hides
its HUD and selection outlines, switches an interactive view to settled
quality, and waits for Lumen and temporal upsampling to converge. It then reads
the next frame back, writes `print-capture-<sequence>.png`, and publishes
`print-capture.json` naming it (or an error). The host waits for the still
without blocking its UI. It falls back to the built-in renderer, and says why
in the status bar, when the viewer is hidden, still loading, doesn't answer in
time, or was packaged before this protocol. Viewers that support it report
`print_capture` in `renderer-status.json`.

## Cinematic capture: photos and videos

Create photo and Create video render through the viewer whenever it is
running, and fall back to the built-in CPU renderer (saying which renderer was
used in the dialog) when it is not. The host writes
`cinematic-capture-request.json` with a new sequence, the exact camera
(position, forward, up, horizontal field of view, the camera-time sun), the
output size, an off-center projection offset, a lens (`pinhole`, or `thin`
with a focus distance and lens radius in centimetres) and the render policy:
`path_tracing`, `samples_per_pixel`, `max_bounces`, `denoise`,
`warmup_frames`, `reference_atmosphere` and an optional `fixed_ev100`.

The viewer never reads the Home Model. A scene view extension takes over the
player view: it applies the requested pose and projection, turns off vignette,
grain, fringe, flares and motion blur, sets the depth of field from the lens,
and drives the Unreal **Path Tracer** with the NNE denoiser, reference depth of
field and reference atmosphere. Walls are shown whole, the HUD and selection
outlines are hidden, and the sun follows the requested camera time rather than
the live one. Each capture meters exposure with Lumen first, locks it (or uses
`fixed_ev100`), then accumulates until `GetPathTracingSampleIndex()` reaches
the requested samples plus two frames so the denoised buffer is what the
screenshot reads. When the GPU has no hardware ray tracing the viewer renders
the same request with settled Lumen for `warmup_frames` and reports
`path_traced: false`. While rendering it publishes
`cinematic-capture-progress.json`; on completion it writes
`cinematic-capture-<sequence>.png` and `cinematic-capture.json` (with the
sample count, the locked EV100 and render time, or an error). A newer sequence
supersedes the one in flight; `cancel: true` aborts it and the live view,
camera and quality come back untouched.

Large photos are tiled by the host: the tile budget derives from the
`dedicated_video_memory` the viewer reports, tiles carry a padding of at least
64 pixels that is cropped away, and a small pilot pass fixes one EV100 for all
tiles so brightness cannot drift across seams. Videos are one capture per
frame with the sun from that frame's camera time, muxed by the unchanged MJPEG
writer. Fisheye and spherical lenses stay on the CPU renderer. Viewers that
support the protocol report `cinematic_capture`, `path_tracing`,
`cinematic_capture_active` and `dedicated_video_memory` in
`renderer-status.json`. The project enables `r.PathTracing` and cooks the
`NNEDenoiser` and `NNERuntimeORT` plugins for this.

The first path-traced capture on a machine compiles the ray tracing pipeline
state objects, which blocks the game thread for tens of seconds. The viewer
tolerates that: it keeps the sample-index guard, defers quality changes until
the thread is back, and its heartbeat measures `LastTickTime` so a blocked
thread is distinguishable from a dead process. The host treats a heartbeat
older than 5 s but with the process alive as *stalled* for up to 240 s and
shows "Compiling ray tracing shaders" rather than giving up; only a missing
process ends the capture. `-Sh3dDebugCaptureStallSeconds=N` blocks the game
thread once for N seconds so this path can be exercised without a cold shader
cache. Handshake files are replaced atomically; when the viewer holds one open
while the host replaces it, the host waits out the sharing conflict instead of
failing the photo.

The photo and video dialogs show which renderer is in use before the render
starts, report the viewer's phase (preparing, metering, accumulating samples,
capturing, compiling shaders) with elapsed time, and say why the CPU renderer
was used when the viewer could not render the request (not running, still
loading, packaged without this protocol, or a fisheye/spherical lens).

## Package

Install Unreal Engine 5.8 with the Windows toolchain, then run:

```powershell
.\Scripts\Package.ps1 -UnrealRoot "C:\Program Files\Epic Games\UE_5.8"
```

The script creates the generated material/map assets and packages the viewer to
`Packaged/Windows`. The Rust app discovers that packaged executable
automatically, preferring the newest of `Saved/StagedBuilds/Windows/…/
SweetHome3DUnreal-Win64-Shipping.exe` (what a stage-only run leaves behind)
and `Packaged/Windows/…/SweetHome3DUnreal-Win64-Shipping.exe`; a viewer
launched by the app keeps running until the app relaunches it, so package
first and restart the 3D view (or the app) to pick up a new build. During
development, set `SH3D_UNREAL_EDITOR` to the full path of `UnrealEditor.exe`;
for a custom packaged location set `SH3D_UNREAL_VIEWER`.

Packaging caveats:

- `[/Script/UnrealEd.ProjectPackagingSettings]` lives in `DefaultGame.ini`.
  `UProjectPackagingSettings` is a `config=Game` class, so the cooker silently
  ignores that section in `DefaultEngine.ini` and the packaged viewer starts
  without `/Game/Maps`, `/Game/Materials` or `/Game/Environment`: every
  surface renders with the default material and captures fail. A unit test in
  `sh3d-unreal` guards the file placement. To verify a cook, list the
  container and expect the maps, materials and environment assets:
  `UnrealPak.exe <StagedBuilds>\...\Content\Paks\SweetHome3DUnreal-Windows.utoc -List`.
- If the editor is open with Live Coding, UnrealBuildTool needs `-WaitMutex`
  (the script passes it) and the cook may need `-skipbuild` to avoid fighting
  over the module DLLs.
- The Zen store answers 507 and the cook fails when the system drive is nearly
  full; clear stale `%TEMP%\sweet-home-3d-unreal-*` session directories and
  `Saved\Cooked` before retrying.

The viewer accepts `-Sh3dSession=<directory>`. Do not hand-edit files in that
directory: they are a versioned protocol owned by the Rust process.
