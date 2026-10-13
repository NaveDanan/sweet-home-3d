# Unreal viewport improvements — 2026-09-19

Test home: `C:\Users\naved\OneDrive\Documents\our-new-home-v2.sh3d`.
Machine: NVIDIA RTX 3080 Ti, driver 591.86, 60 Hz display, Unreal Engine 5.8.1.

## Changes

- Camera publication was capped at 20 Hz. The live channel now coalesces over
  8 ms and schedules a repaint to flush the final sample after a short gesture.
- Held navigation keys now advance every app frame, without waiting for Windows
  key repeat. Arrow keys also work in aerial view. Shift retains fast movement.
- Native orbit drags now retain their press lifetime when furniture editing is
  disabled, acquire keyboard focus, and stop on release. Button edges use the
  ordered window event stream so a quick press and release between polling
  frames cannot discard the drag. Recorded edge coordinates also preserve
  gestures whose press arrives after the physical cursor has already moved.
- Imported textures now have complete gamma-correct mip chains. Normal and
  roughness data are filtered linearly. This removes highest-mip-only sampling
  that caused distant textures to shimmer during movement.
- Reversed terrain winding was fixed, restoring the missing ground surface.
- Tree, bark and rock materials now include instanced-mesh shader permutations.
  The packaged viewer previously substituted its gray fallback material.
- Presentation uses VSync and disables the extra game-thread frame queue.
- Frame telemetry records individual samples and p95/p99; an opt-in image
  comparison checks consecutive stationary frames separately from timing.

## Real-home measurements

The production bridge replayed the complete exported home (about 695,000
triangles). Each timing run warmed up for five seconds, then delivered camera
updates at 60 Hz for 15 seconds. Lumen GI, reflections and virtual shadows stayed
enabled throughout. Replay camera files use the default viewer sun; the native
app check additionally uses the home's original camera time and lighting.

| Render size and view | Frames | Average FPS | p95 ms | p99 ms | Maximum ms |
| --- | ---: | ---: | ---: | ---: | ---: |
| 1920 × 1080 overview | 909 | 60.0000 | 16.7574 | 16.8155 | 16.9249 |
| 1920 × 1080 saved observer | 908 | 60.0003 | 16.8146 | 16.8828 | 17.0604 |

Reports: `rust/target/viewport-validation/final-overview-1080.json` and
`final-observer-1080.json`. Larger targets render at full internal resolution
inside a window that fits the desktop. A border-bearing 1920 × 1080 startup
window stalled on this 1080p desktop; the replay runner now uses the same fixed
internal viewport mechanism as the embedded app.

Separate 30-frame stationary captures at 1080p passed:

| View | Maximum mean RGB difference (0–255) | Maximum pixels changing >16 in any channel |
| --- | ---: | ---: |
| Overview | 0.2535 | 0.00434% |
| Saved observer | 0.2038 | 0% |

Captures and raw comparisons are in the corresponding
`final-visual-*-1080.session` directories. Readback affects timing, so their FPS
is not used as performance evidence. These checks detected no large flashes;
they cannot prove that every possible camera path or scene is artifact-free.

Computer Use verified the actual file in the Rust app, enlarged the native 3D
panel, checked camera switching and short movement/turning taps, and confirmed
the corrected terrain and vegetation colors. The embedded viewer also held
60 FPS in its initial 3268 × 720 internal view and enlarged 1525 × 783 panel.
The final release retained two consecutive short orbit drags and a fast aerial
keyboard step. Its final eight-second embedded sample reported a minimum
one-second average of 59.9946 FPS and maximum frame time of 17.1337 ms, with
unchanged Lumen and shadow state (`final-embedded-view.json`).

## Regression checks

- Camera delivery regression: original code delivered 20 of 60 updates; fixed
  code passes the 60 Hz delivery gate.
- Native orbit regression: original code ignored the drag; fixed code orbits
  and stops on release without creating an undo edit.
- Queued input regression covers delayed press delivery and a complete drag
  delivered within one app frame.
- Rust app binary suite: 275 passed, 2 ignored.
- Live viewport workflow suite: 37 passed.
- Held-key and aerial navigation tests: 3 passed.
- Final embedded-input tests: 4 passed; final 3D navigation subset: 17 passed,
  1 ignored.
- Unreal LiveViewport automation: 23 passed, including gamma-correct mipmaps.
- Terrain orientation and instanced material checks passed; both reproduced
  their respective failures before the fixes.
- Shipping Unreal package and Rust release builds succeeded.

The home archive's SHA-256 remains
`57C2B500EE43368DD493B687BF0D83ACE0F841D0A706329BB57FE94BE7EC57F0`.
Its geometry, saved cameras and wall-transparency setting were preserved.
Existing unrelated repository changes were retained.
