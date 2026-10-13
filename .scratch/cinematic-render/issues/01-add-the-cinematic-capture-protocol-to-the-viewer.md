# 01: Add the cinematic capture protocol to the viewer

**What to build:** `FSh3dCinematicCapture` in the Unreal viewer: poll
`cinematic-capture-request.json`, spawn a capture camera, apply the requested
render mode (path tracer with denoiser, or settled Lumen), wait for
convergence, write the PNG, publish progress and result, restore the live
view.

**Blocked by:** None.

**Status:** done

- [x] Request parsing rejects unknown protocol versions with an error result.
- [x] Path tracer captures wait for `GetPathTracingSampleIndex() >= samples`
      plus two frames.
- [x] Scene mutations during a capture extend the wait (the Path Tracer
      restarts accumulation).
- [x] Off-center tiles honour `projection.offset_x/offset_y` from the request.
- [x] Cancelling returns the viewer to the live camera and quality.
- [x] `renderer-status.json` advertises `cinematic_capture: true`, plus
      `path_tracing`, `cinematic_capture_active` and `dedicated_video_memory`.

Files: `Source/SweetHome3DUnreal/Private/Sh3dCinematicCapture.{h,cpp}`,
`Sh3dSceneActor.{h,cpp}` (tick, presentation, status), `Config/DefaultEngine.ini`
(`r.PathTracing=True`, cooked `/NNEDenoiser`), `SweetHome3DUnreal.uproject`
(`NNEDenoiser`, `NNERuntimeORT`). The game target builds; the editor target
could not be rebuilt while the editor was open (Live Coding), and the viewer
must be re-packaged for the app to see `cinematic_capture`.
