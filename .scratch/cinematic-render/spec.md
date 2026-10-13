# Cinematic photos and videos through Unreal

**Status:** implemented (viewer, host protocol, photo and video dialogs);
fisheye/spherical lenses remain on the CPU renderer (issue 04).

## Problem

"Create photo" and "Create video" still render with the SunFlow-compatible CPU
path tracer (`sh3d-photo`, `sh3d-video`). It is deterministic and faithful to
Java, but its output is a 2010-era look: no physically based materials beyond
diffuse colour and textures, no global illumination beyond a sky term, no
depth of field worth the name, and minutes per frame at high quality.

The Live 3D Viewport already presents the same Home Model through an embedded
Unreal Engine 5.8 process with hardware ray tracing, Lumen hit lighting, full
PBR material parameters, and Fab-quality Visual Assets. None of that reaches
the stills and movies a user actually shares. ADR-0001 deliberately left photo
and video output unchanged; this spec supersedes that clause.

## Solution

Add a **Cinematic Capture** file protocol between the host and the embedded
Unreal viewer, modelled on the existing print capture:

- The host publishes `cinematic-capture-request.json` in the session
  directory with the exact camera, output size, lens, and render settings.
- The viewer switches to a dedicated capture camera, renders with the Unreal
  **Path Tracer** (reference quality, denoised by the NNE denoiser) or, for
  the fastest stop, settled Lumen hardware ray tracing, then writes
  `cinematic-capture-<sequence>.png` and `cinematic-capture.json`.
- While rendering it publishes `cinematic-capture-progress.json` so the host
  can show real progress instead of a spinner.
- The host stitches tiles when the requested size exceeds the viewer's tile
  budget, and drives the video path one frame at a time through the existing
  `export_mjpeg_video_with_frame_renderer` seam.

When the viewer is unavailable (other platforms, Unreal disabled in
preferences, viewer crashed, or a lens Unreal cannot reproduce) the CPU
renderer remains the fallback and the dialog says so.

## User stories

1. As a user creating a photo on Windows with the Unreal viewer running, I get
   a path-traced, denoised still at the requested size whose furniture,
   textures, lighting and shadows match what the Live 3D Viewport shows, at
   any quality stop.
2. As a user creating a video, every frame of the camera path is rendered the
   same way, with per-frame sun position from the camera time, and the movie
   muxes exactly as before.
3. As a user, the dialog tells me which renderer will be used and, when
   Unreal is not available, why.
4. As a user, I can stop a capture and the viewer returns to the live view
   within a second with the camera and quality it had before.
5. As a user with a 12 GB GPU asking for a 10 000 x 10 000 photo, the capture
   still succeeds because it is tiled; the seams are invisible.

## Implementation decisions

- **Protocol shape.** Request carries everything the viewer needs; the viewer
  never reads the Home Model. Host policy (`sh3d-app::cinematic_render`)
  decides samples, bounces, denoise and warm-up so the mapping is testable in
  Rust: photos use Lumen with 90 warm-up frames at the fastest stop, then
  path tracing at 128, 512 and 2048 samples (the last with the reference
  atmosphere); videos use 24, 64, 256 and 1024 samples. Sequence numbers work
  like the print capture: the viewer answers each sequence once and ignores
  stale ones after a restart. `cancel: true` on a request aborts the in-flight
  sequence. The host's `UnrealRendererStatus` learns `cinematic_capture`,
  `path_tracing`, `cinematic_capture_active` and `dedicated_video_memory`.
- **Completion detection.** `FSceneViewStateInterface::GetPathTracingSampleIndex()`
  reports the accumulated sample count. The capture waits until it reaches the
  requested samples, then two extra frames so the denoised buffer is what the
  screenshot reads. The Path Tracer restarts its own accumulation when the
  scene changes, so a scene mutation during a capture extends the wait
  rather than corrupting the still.
- **Exposure.** Each capture meters with Lumen and eye adaptation first, then
  locks the metered EV100 for the accumulation (or uses the request's
  `fixed_ev100`). The result reports `exposure_ev100` and `exposure_locked`.
- **Camera.** No separate camera actor: `FSh3dCinematicViewExtension`
  overrides `SetupViewPoint` with the requested pose, horizontal field of view,
  `OffCenterProjectionOffset` for tiles, and post-process settings (no
  vignette, grain, fringe, flares or motion blur; path-tracer samples, bounces,
  denoiser, reference DOF and atmosphere; depth of field from the `thin` lens's
  focus distance and lens radius). The live `ViewCamera` is untouched, so
  pending host camera updates apply cleanly once the extension deactivates.
- **Tiling.** Tile budget from dedicated VRAM (bytes / 1024, clamped to
  2..8.3 MP; 2 MP when unknown). Boundaries are non-uniform so every tile fits
  the budget with a padding of max(64 px, core / 16) on every side; the host
  crops the padding and composites. A pilot capture (at most 1 MP, 16 samples,
  no denoiser) fixes one EV100 for all tiles so brightness cannot drift
  between them.
- **Presentation.** Reuse print presentation (HUD and selection hidden) plus:
  full walls (no cut-away, hidden lighting copies shown to camera), the sun
  from the requested camera time instead of the live one, `r.VSync 0` for
  throughput, and the viewport forced to the tile size.
- **Lenses.** Pinhole and Normal (thin) render natively. Fisheye and Spherical
  fall back to the CPU renderer (cube-face reprojection is issue 04).
- **Video.** Per-frame captures through `export_mjpeg_video_with_frame_renderer`
  with the sun state from each frame's camera time; each frame meters its own
  exposure. The dialog's renderer list gains "Unreal" (the default while the
  viewer runs) ahead of "GPU" and "SunFlow". A viewer failure mid-video
  restarts the whole video on the GPU/CPU path and relabels the dialog.
- **Fallback.** Photo creation tries the viewer first and builds the CPU
  `PhotoScene` only when it must fall back. Cancellation never falls back.
- **Edits during capture** are reflected in the render (the viewer shows the
  live scene). Java cloned the home; that isolation is a documented gap.

## Out of scope

- Fisheye and Spherical lenses through Unreal.
- Movie Render Queue / MoviePipeline integration; the file protocol keeps the
  viewer a plain game process.
- Rendering when the Live 3D Viewport is not embedded (headless capture).
