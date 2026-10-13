# 08: Update lights and environment independently

**What to build:** Let users change one light or one environment setting without recreating unrelated lights, atmosphere resources, geometry, or Visual Assets.

**Blocked by:** 02: Stream complete scenes over live IPC.

**Status:** resolved

- [x] Each editable light has stable identity and supports create, parameter update, visibility update, and delete without rebuilding the complete light set.
- [x] Light color, intensity-equivalent parameters, position, direction, source radius, and influence range update independently where applicable.
- [x] Ground, sky, ambient light, wall alpha, drawing mode, and other environment settings publish only the resources their visible effect requires.
- [x] A camera or sun-time change does not recreate static environment geometry.
- [x] Unchanged atmosphere, sky, terrain, vegetation, geometry, materials, and textures remain registered across an ordinary light or environment edit.
- [x] Renderer diagnostics identify which light or environment resources changed and which were retained.
- [x] Fake-peer and packaged-viewer tests cover single-light and single-setting updates.

## Answer

Lights now use stable owner-scoped identities and absolute state updates for create, parameter, visibility, and delete operations. Position, direction, color, power, source radius, and bounded influence range update without replacing unrelated lights or scene resources. Environment updates carry an explicit changed/retained resource set for ground, sky, ambient lighting, wall opacity, and drawing mode; camera sun-time updates keep static environment resources registered.

The Unreal peer applies light CRUD through a stable component registry and applies environment changes only to their owned runtime resources. Renderer status reports exact changed, retained, created, updated, and deleted light IDs plus changed/retained environment resources and rebuild counters. Mutable legacy scene polling is startup-only after a usable live publication, so it cannot clear the live registries; oversized complete-scene metadata falls back to the validated immutable snapshot path instead of breaking reconnect.

Acceptance is covered by the public fake-peer workflow, Rust protocol/core tests, Unreal automation, Editor/Game/Shipping builds, and the representative `our-new-home-v2.sh3d` manual run. The fixture publishes eight stable lights, and the user confirmed the resulting viewport behavior visually.
