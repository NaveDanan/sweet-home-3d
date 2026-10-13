# Filter Fab discovery and validate downloaded models

Status: resolved

Implement the [compatible downloads spec](../spec.md).

## Comments

The initial regression run reproduced three failures in `cargo test -p sh3d-app --lib fab_import::tests`: the default URL lacked format filters, selecting extracted glTF failed with `ExternalBuffer(0)`, and a mixed archive offered broken, animated and incomplete models.

The implementation uses the same decoder and image checks for archive eligibility and direct import. Invalid archive choices retain their paths and reasons for the chooser. The valid selection is decoded again on import, without retaining all decoded assets in memory.

## Validation

- `cargo test -p sh3d-app --lib fab_import::tests`: 27 passed.
- `cargo test -p sh3d-workshop --lib gltf::tests`: 19 passed.
- `cargo check -p sh3d-app --bin sh3d-app`: passed.
- Focused rustfmt check for `fab_import.rs` and `git diff --check`: passed.
- Fab's live format checkboxes and resulting URL were verified in the browser. No account acquisition or marketplace asset download was performed.

The running desktop app was left open. These source changes take effect after rebuilding and restarting it.
