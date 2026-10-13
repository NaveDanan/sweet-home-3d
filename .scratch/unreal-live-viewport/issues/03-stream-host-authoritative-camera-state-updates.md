# 03: Stream host-authoritative camera State Updates

**What to build:** Make embedded navigation update the Unreal camera directly from the authoritative host camera without scheduling a scene export, while preserving standalone diagnostic feedback.

**Blocked by:** 02: Stream complete scenes over live IPC.

**Status:** resolved

- [x] Pointer, keyboard, wheel, and navigation-pad input update the Home Model camera and stream an ordered camera State Update to Unreal.
- [x] A camera-only change sends no geometry, texture, material, light, or environment payload.
- [x] Superseded camera samples may be coalesced, but Unreal always receives the newest authoritative pose, lens, and time-dependent sun state.
- [x] Unreal camera feedback cannot overwrite newer host input while the viewer is embedded.
- [x] Standalone or diagnostic Unreal runs can still publish camera feedback through an explicit non-embedded mode.
- [x] The fake peer proves ordering, coalescing, and host authority, and the packaged viewer shows camera-matched motion.

## Answer

Camera snapshots now travel as ordered live State Updates independently of
scene publication. The host coalesces unsent samples to the newest complete
pose, camera kind, field of view, project time, and sun state; Unreal rejects
stale or conflicting samples and applies the newest state on its display tick.
Camera-only updates allocate no mapped payloads and do not schedule a Complete
Scene.

Embedded sessions negotiate `embedded_host_authoritative`, disable viewer-local
camera input, and suppress both pipe and file feedback. Explicit standalone
diagnostic sessions retain feedback with source-sequence validation. The public
fake-peer workflow covers coalescing, ordering, payload isolation, and both
authority modes. In a freshly packaged UE 5.8 run, wheel input advanced the
live camera sequence from 1 to 2 while the scene sequence remained 3, proving
camera-matched motion without a geometry publication.
