# Sweet Home 3D Unreal renderer

This is the native Unreal Engine 5.8 presentation process for the Rust desktop
port. The Rust application remains authoritative for editing, file compatibility,
geometry and material resolution. It publishes immutable scene/camera snapshots;
the Unreal process turns those snapshots into real-time architectural visuals.

The project supports a profile-driven production rendering stack. The default
Interactive profile prioritizes navigation latency with dynamic resolution,
Nanite environment geometry, screen-space reflections, and reduced shadow and
volumetric cost. Balanced raises native resolution and enables Virtual Shadow
Maps. Cinematic explicitly opts into the full stack:

- Lumen global illumination and reflections, with hardware ray tracing when the
  GPU supports it and automatic software-Lumen fallback otherwise.
- Cooked Nanite terrain, rocks, and instanced vegetation surrounding the live
  house mesh.
- Virtual Shadow Maps, Temporal Super Resolution and SM6/DX12.
- Unreal 5.8 MegaLights for scalable, ray-traced direct lighting.
- Sky Atmosphere, real-time Sky Light capture, volumetric clouds and volumetric
  fog around the house.
- Substrate project support and a parameterized PBR import material.

The live house remains a fast runtime-built, hardware-ray-traceable mesh so
edits can appear without cooking assets. Nanite is used where it can be proven
to have cooked cluster data: the bootstrap creates a high-detail terrain,
organic rocks, and instanced tree canopies, enables Nanite through the 5.8
`StaticMeshEditorSubsystem`, and verifies it again at runtime. The environment
also follows the Sweet Home project camera time and compass-derived sun.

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

## Package

Install Unreal Engine 5.8 with the Windows toolchain, then run:

```powershell
.\Scripts\Package.ps1 -UnrealRoot "C:\Program Files\Epic Games\UE_5.8"
```

The script creates the generated material/map assets and packages the viewer to
`Packaged/Windows`. The Rust app discovers that packaged executable
automatically. During development, set `SH3D_UNREAL_EDITOR` to the full path of
`UnrealEditor.exe`; for a custom packaged location set `SH3D_UNREAL_VIEWER`.

The viewer accepts `-Sh3dSession=<directory>`. Do not hand-edit files in that
directory: they are a versioned protocol owned by the Rust process.
