# 05: Migrate furniture state and highlighting

**What to build:** Make every furniture object use stable local geometry and independent State Updates for transforms, visibility, hover, and selection.

**Blocked by:** 04: Move one furniture Scene Object without rebuilding geometry.

**Status:** resolved

- [x] Individual furniture, nested groups, doors, windows, lights represented as furniture, shelf units, and imported furniture use stable Scene Object identities.
- [x] Moving, rotating, mirroring, resizing without mesh replacement, hiding, or showing furniture does not republish unrelated geometry.
- [x] Host hit-testing remains authoritative and sends hovered and selected Scene Object identities to Unreal.
- [x] Unreal renders hover and selection as state-based overlays or outlines without changing mesh content or material source data.
- [x] Group selection highlights the same descendants as the existing 3D editing workflow.
- [x] The warm wgpu scene and Unreal scene resolve the same furniture identity, transform, visibility, hover, and selection state.
- [x] The old world-space live path is no longer used for migrated furniture, while unmigrated architecture remains compatible.

## Answer

One renderer-neutral `FurnitureSceneState` now projects every furniture leaf,
nested group, effective visibility value, host-authoritative hover target, and
expanded selection set. Both the warm wgpu frame and the Unreal publication
consume that same state and stable Home Model identities. Resolved models use
deduplicated local Visual Assets; unresolved models use a deterministic local
box asset rather than falling back to world-space live geometry.

Complete publications carry the furniture hierarchy and interaction state.
Subsequent transforms, mirrors, resizes, visibility changes, hover, and group
selection are applied as absolute, ordered state batches with no new geometry
mapping. Canonical recovery snapshots advance with those batches, including
group visibility. Unreal commits a whole batch atomically, uses component
visibility plus Custom Depth stencils for hover and selection, and preserves
static-mesh, source-material, and ray-tracing build counters. Compatibility
geometry now retains architecture only; all furniture leaves have left the
old world-space live path.
