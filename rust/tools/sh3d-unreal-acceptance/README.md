# Unreal Live 3D Viewport acceptance

This tool generates the versioned, project-owned Home Model used by the Unreal
smoke and packaged-viewer checks. The home contains procedural architecture and
proxy furniture only. It has no downloaded models, textures or licence terms.

Run these commands from `rust/`.

## Live protocol workflow check

The workflow suite uses the controllable peer library and the same negotiated
Scene Object messages and immutable recovery snapshots as packaged Unreal. No
personal `.sh3d` file is required.

```powershell
cargo test -p sh3d-app --test live_viewport_workflow
```

## Packaged-viewer acceptance

Package the Unreal 5.8 project first, then build the app and acceptance tool:

```powershell
.\unreal\SweetHome3DUnreal\Scripts\Package.ps1 -UnrealRoot "C:\Program Files\Epic Games\UE_5.8"
cargo build -p sh3d-app -p sh3d-unreal-acceptance
```

Run the acceptance suite against the packaged game executable:

```powershell
$Viewer = ".\unreal\SweetHome3DUnreal\Packaged\Windows\SweetHome3DUnreal\Binaries\Win64\SweetHome3DUnreal-Win64-Shipping.exe"
cargo run -p sh3d-unreal-acceptance -- run --app .\target\debug\sh3d-app.exe --viewer $Viewer --output .\target\acceptance\ticket19.json
```

The runner first verifies that the desktop app embeds a negotiated protocol-v3
viewer. It then drives the same packaged viewer over the production named-pipe
and immutable-snapshot protocol with a project-owned procedural fixture. The
fixture has exactly 1,000 Scene Objects and 5,000,000 visible triangles: one
5,000-triangle Visual Asset shared by 1,000 independently mutable objects.

Report schema version 2 records the Windows GPU and driver, fixture scale,
navigation sample window, p50/p95/peak State Update and Geometry Update latency,
quality and renderer capabilities, startup and restart recovery, rebuilt and
retained object counts, protocol-path counts, cache behavior, workflow
coverage, target misses, and the final acceptance decision. A non-accepted
report makes the command fail.

The runner terminates the live packaged viewer and waits for an explicit
desktop marker proving that presentation switched to wgpu. That measured
transition is recorded in the report and must stay inside the 500 ms contract.
Import and sharing checks use generated or in-repository fixtures only.

## Replay an exported home

Use an immutable complete snapshot and its payload files from an app session,
plus a serialized protocol `CameraStateUpdate`. The runner validates payload
hashes, sends the actual home through the production bridge, warms up for five
seconds, then moves the camera at 60 Hz. It does not write the source home.

```powershell
cargo run -p sh3d-unreal-acceptance -- replay --snapshot <snapshot.json> --camera <camera-state.json> --viewer $Viewer --output .\target\acceptance\home-1080.json --width 1920 --height 1080 --seconds 15
```

Choose a fresh output name for every run. Larger render targets use a fixed
internal viewport inside a smaller window so the title bar and taskbar fit.
Reports retain individual frame times; their percentiles are not computed from
repeated one-second averages. Acceptance requires at least 59.5 FPS, p95 at most
17.5 ms, the requested internal resolution, and unchanged active Lumen lighting.
The small timing tolerance accommodates 60 Hz timer quantization and 59.94 Hz
displays. `camera_status_age_p95_ms` measures the age of the latest camera
observed in the status file, not input-to-photon latency.

`--quality interactive|settled` selects the Live 3D Viewport quality, defaulting
to settled. Every sampled status must keep GI and reflections active and report
the requested quality. Interactive additionally requires hardware ray tracing
and Lumen hit lighting, so a fast frame rate with indirect light disabled fails.
`--camera-motion stationary|yaw` chooses the camera trajectory. It defaults to
yaw for timing and stationary for captures. A stationary timing run preserves
the exact camera without invoking GPU readback. Repeatable `--viewer-arg <arg>`
and `--viewer-log <path>` support renderer diagnostics without another launcher.

Add `--capture-frames 30` for a separate stationary visual check. It saves the
first and last images and compares consecutive frames after an eight-second
settling period. Every comparison must have mean RGB change at most 1.5/255 and
at most 0.5% of pixels changing by more than 16/255 in any channel. This detects
large flashes or unstable surfaces; it does not prove absence of every temporal
artifact. GPU readback affects timing, so that run does not assess frame rate.
Captures are supported in both quality modes. They require a stationary camera;
use at least 15 seconds because the native capture waits eight seconds after
readiness before reading its first frame.

To compare interactive and settled lighting at the identical camera, capture
settled first, then run interactive with `--compare-image` pointing to the
settled session's `visual-last.png`:

```powershell
cargo run -p sh3d-unreal-acceptance -- replay --snapshot <snapshot.json> --camera <camera-state.json> --viewer $Viewer --output .\target\acceptance\interactive-visual.json --width 1280 --height 720 --seconds 15 --quality interactive --camera-motion stationary --capture-frames 2 --compare-image .\target\acceptance\settled-visual.session\visual-last.png
```

The report records mean absolute RGB difference on a 0–255 scale and the fraction
of pixels changing by more than 32 in any channel. Acceptance defaults to mean
change at most 8 and changed fraction at most 0.05. Override those thresholds with
`--max-image-mean-difference` and `--max-image-changed-fraction` for a documented
scene-specific gate. Different image dimensions, a missing comparison image,
disabled indirect light, or a mismatched quality fails the run. Pixel comparison
measures continuity between the two live quality modes; it does not establish
that either image matches an architectural reference.

## Render a photo through the viewer

`cinematic` renders one `Create photo` still of an actual exported home through
a viewer's cinematic capture, with the same request the desktop app publishes,
so a packaged viewer can be accepted for photos without driving the UI. It
takes the immutable snapshot manifest from an app session directory and the
camera, lens and sun from the `.sh3d` file that snapshot was published from.

```powershell
cargo run --release -p sh3d-unreal-acceptance -- cinematic --snapshot <snapshot.json> --home <home.sh3d> --viewer $Viewer --output .\target\acceptance\photo-1080.png --width 1920 --height 1080 --quality 2
```

`--quality 0..3` mirrors the dialog's stops (0 is settled Lumen; 1–3 path
trace with 128, 512 and 2048 samples). Choose a fresh output name for every
run: `<output>.session` is the viewer session directory and must not exist
beforehand. The report `<output>.json` records the resolution, whether the
image was path traced, every progress phase with its timestamp, the elapsed
time and the dark/bright pixel fractions; a run is accepted when the image has
the requested size, is fully opaque, and is neither almost black nor almost
white. `--viewer-log <file>` tees the viewer's stdout/stderr and
`--viewer-arg <arg>` (repeatable) forwards extra command-line arguments to it,
for example `--viewer-arg -Sh3dDebugCaptureStallSeconds=40` to rehearse the
"Compiling ray tracing shaders" stall the first path-traced capture on a
machine goes through. `--walls-transparency <0..1>` first moves the live 3D
view's walls transparency slider; the photo must still show the walls opaque,
so it should match a run without the flag.

## Ticket 01 baseline

The 2026-08-20 baseline used the checked-in Windows package on an RTX 3080 Ti
with NVIDIA driver 591.86. The protocol-v3 viewer used D3D12, embedded in the
app, and acknowledged the generated fixture's 42 sections and 308 triangles in
3,345 ms. The three-second sample reported 390.3 FPS, 2.56 ms average frame
time, 190.55 ms peak frame time, and 4.71 ms viewer scene-build time. Hardware
ray tracing was available. Lumen GI, Lumen reflections, and Lumen Hit Lighting
were inactive in this current-behavior baseline.

This small fixture establishes repeatable workflow coverage. It is not the
ticket 19 performance fixture.

## Ticket 19 acceptance

The 2026-08-21 run passed on an NVIDIA RTX 3080 Ti with driver 591.86 and D3D12.
The 3.00-second navigation window sampled 178 frames at 311.49 FPS average,
with 4.42 ms p95 frame time. All nine State Update classes passed the 100 ms
p95 budget; the slowest was environment scalar at 38.60 ms. All seven Geometry Update
classes used distinct representative objects and passed the 250 ms p95 budget;
the slowest was new texture at 79.57 ms. Furniture add/remove measured 67.83
ms p95, and the new-texture class used eight distinct project-owned PNG payloads.

The recovered viewer was settled at 1280 x 720 with hardware ray tracing,
Lumen GI, Lumen reflections, and Lumen Hit Lighting active. Recovery rebuilt
one changed Scene Object, retained 999, performed no routine Full Scene Rebuild
or runtime shader compile, and reused cached assets 51 times. Initial readiness
took 1,742.29 ms, process restart plus converged recovery took 1,776.54 ms, and
the observed packaged-viewer failure returned presentation to wgpu in 355.33
ms. The report contained no target misses.

To generate only the reusable home archive:

```powershell
cargo run -p sh3d-unreal-acceptance -- fixture --output .\target\acceptance\unreal-live-viewport-v1.sh3d
```
