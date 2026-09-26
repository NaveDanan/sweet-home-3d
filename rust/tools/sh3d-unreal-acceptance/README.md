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

Add `--capture-frames 30` for a separate stationary visual check. It saves the
first and last images and compares consecutive frames after an eight-second
settling period. Every comparison must have mean RGB change at most 1.5/255 and
at most 0.5% of pixels changing by more than 16/255 in any channel. This detects
large flashes or unstable surfaces; it does not prove absence of every temporal
artifact. GPU readback affects timing, so that run does not assess frame rate.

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
