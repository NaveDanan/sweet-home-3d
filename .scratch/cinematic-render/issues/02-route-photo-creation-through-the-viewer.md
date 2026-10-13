# 02: Route photo creation through the viewer

**What to build:** Host-side protocol types in `sh3d-unreal`, a blocking
capture helper with liveness and cancellation, tiling policy, and the
`start_photo_render` branch that uses the viewer when available.

**Blocked by:** 01.

**Status:** done

- [x] Quality stops 0..3 map to a tested render policy table
      (`cinematic_photo_render_settings`).
- [x] Requests larger than the tile budget are split, captured, and stitched
      with padding cropped (`sh3d-unreal::cinematic` tiling tests).
- [x] A dead viewer (stale heartbeat) fails the capture with a clear message.
- [x] The dialog shows the renderer that will be used ("Renderer:" row).
- [x] Fisheye/Spherical lenses use the CPU renderer.

Files: `crates/sh3d-unreal/src/cinematic.rs`, `crates/sh3d-app/src/cinematic_render.rs`,
`live_viewport.rs` (`cinematic_capture_session`), `main.rs` (`start_photo_render`).
