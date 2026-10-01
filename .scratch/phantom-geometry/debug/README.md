# Archived diagnostics

These throwaway Cargo examples reproduced the reported home geometry and repaired copies. They are retained here for audit, outside the production crates.

To rerun an example, temporarily copy it to its original crate examples directory, invoke `cargo run -p <crate> --example <name> -- <arguments>` from `rust`, and move it back here afterwards.

| Example | Crate | Arguments |
| --- | --- | --- |
| inspect_plan_tessellation | sh3d-app | source home path |
| inspect_phantom_geometry | sh3d-render | source home path |
| inspect_room_planes | sh3d-render | source home path |
| repair_outdoor_ceilings | sh3d-io | source home, new target home, explicit outdoor room IDs |

The repair rejects existing targets, embeds available content, round-trips the saved model, and asserts that only the requested ceiling flags changed. It never overwrites the source. The room inspector intentionally omits furniture and textures to isolate architectural planes.
