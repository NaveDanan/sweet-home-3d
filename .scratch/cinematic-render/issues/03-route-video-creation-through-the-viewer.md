# 03: Route video creation through the viewer

**What to build:** Drive `export_mjpeg_video_with_frame_renderer` with one
cinematic capture per frame, with per-frame sun state and reduced samples.

**Blocked by:** 02.

**Status:** done

- [x] Video quality stops map to per-frame samples and warm-up
      (`cinematic_video_render_settings`).
- [x] Progress reports frame index and per-frame fraction through the
      existing `PhotoProgress` callback.
- [x] Cancellation stops after the current frame and aborts the viewer capture.

Files: `crates/sh3d-app/src/main.rs` (`start_video_render` Unreal branch),
`video_dialog.rs` (`VIDEO_RENDERERS` gains "Unreal", the default),
`crates/sh3d-video/src/render.rs` (`VideoError::Unreal`).
