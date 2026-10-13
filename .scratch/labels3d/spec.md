Status: implemented and verified

Restore label rendering when “Visible in 3D scene” is checked. Match Java Label3D's
transparent, double-sided plane, installed font and style, multiline alignment,
color and outline, plan angle, horizontal/vertical pitch, elevation, floor offset,
and level visibility. Support the CPU/WGPU and native Unreal rendering paths.
Text edits and undo/redo must retain unrelated model/texture assets and publish
incremental scene object updates.

Regression: `cargo test -p sh3d-render --test labels3d` initially failed with
zero triangles instead of two. Source diagnosis: labels were saved correctly but
absent from SceneNodeKind, RasterScene, and the native live object projection.
