# 10: Apply adaptive ray-traced quality

**What to build:** Give users responsive Interactive Quality during navigation and editing, then restore the agreed hardware ray-traced Settled Quality only after interaction stops and the viewport converges.

**Blocked by:** 09: Coalesce updates and enforce convergence.

**Status:** resolved

- [x] Navigation or editing input and a pending required Model Generation immediately activate Interactive Quality.
- [x] Settled Quality begins only after 250 ms without navigation or editing input and after the viewport reports convergence.
- [x] New input or a newer pending generation immediately returns the viewer to Interactive Quality without visible mode thrashing.
- [x] Settled Quality enables hardware ray-traced Lumen Hit Lighting and reports when hardware ray tracing is unavailable.
- [x] Interactive adaptation may reduce expensive effects but never lowers visible rendering below 720 internal vertical pixels.
- [x] A visible panel shorter than 720 physical pixels renders at least 720 internal vertical pixels with the panel aspect ratio and downsamples.
- [x] Hidden or minimized panels suspend rendering and resume in the correct quality state.
- [x] Diagnostics and packaged tests expose quality state, convergence gate, internal resolution, Lumen mode, and ray-tracing capability.

## Answer

An ordered viewport-state message now carries Interactive or Settled quality, visibility, suspension, physical and internal resolution, and the convergence gate. The host enters Interactive immediately for input or a new generation and permits Settled only after convergence plus 250 ms idle. Short panels preserve aspect ratio at a 720-pixel internal-height floor; hidden panels suspend world rendering.

The Unreal viewer applies the quality state dynamically, reducing expensive effects while interactive and enabling hardware ray-traced Lumen Hit Lighting when settled and supported. A short panel switches the engine to a fixed internal `FSceneViewport` render target at the requested 720-pixel-or-taller size, renders it at the resolution-floor percentage, and lets the swap chain downsample it into the embedded window; this avoids Unreal's 400 percent primary-resolution cap. Renderer status and the acceptance report expose the gate, resolution, quality, suspension, Lumen mode, and ray-tracing capability. Protocol, policy, fake-peer workflow, packaged Unreal, and acceptance-report tests cover these transitions, including an engine-level assertion of the fixed render-target height.
