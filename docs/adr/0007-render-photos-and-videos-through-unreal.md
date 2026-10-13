# Render Photos and Videos Through Unreal

When the embedded Unreal viewer is running, "Create photo" and "Create video"
render through it with the Unreal Path Tracer (denoised) or settled Lumen
hardware ray tracing, using a Cinematic Capture file protocol in the session
directory. The SunFlow-compatible CPU renderer remains the fallback wherever
the viewer is unavailable or a lens is not supported.

This supersedes the "leave photo and video output unchanged" clause of
ADR-0001. The rest of ADR-0001 stands: the host owns the Home Model and the
camera, the viewer only renders what it is told, and editing never depends on
viewer health.

## Consequences

Photos and videos are no longer deterministic across machines. The CPU
renderer's byte-stable output was useful for regression tests, and those tests
keep using it; the Unreal path is validated by acceptance runs against the
packaged viewer instead.

The viewer renders the live scene, not a clone. Edits made while a photo
renders show up in it. Java cloned the home to avoid that; a snapshot on the
viewer side is future work.

Output size is bounded by GPU memory per tile, not per image. Large photos are
tiled with padding and stitched by the host, which costs render time
proportional to the padded area rather than the requested one.

The viewer needs the Path Tracer and NNE denoiser compiled and cooked into the
package. A viewer built without them reports `cinematic_capture: false` and
the host falls back to the CPU renderer, so an old package degrades gracefully.
A GPU without hardware ray tracing still answers, with settled Lumen and
`path_traced: false`, so the photo is the Live 3D Viewport's quality rather
than a CPU render.

Exposure is metered per capture. Tiles of one photo share a pilot-metered
EV100; the frames of one video each meter their own, so a walkthrough that
crosses from a dark room into daylight adapts like a camera would rather than
holding one exposure.

Fisheye and spherical lenses are not reproduced by the viewer and stay on the
CPU renderer, so a home's panoramas keep the older look until cube-face
capture exists.
