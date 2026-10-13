# 12: Reuse and evict Visual Assets safely

**What to build:** Reduce repeated mesh and texture cost while preserving independent Scene Object state and keeping GPU memory bounded during long editing sessions.

**Blocked by:** 05: Migrate furniture state and highlighting; 07: Mutate materials and cached textures in place.

**Status:** resolved

- [x] Geometry and textures use stable content digests so identical Visual Assets are uploaded once and referenced by multiple Scene Objects.
- [x] Repeated catalog furniture may use instancing only when geometry and the complete material family are identical.
- [x] Every instance retains independent transform, visibility, selection, hover, and other editable state.
- [x] Visual Assets referenced by the current Home Model remain pinned and cannot be evicted.
- [x] Unused bridge-owned GPU assets use LRU eviction within 35 percent of dedicated VRAM or 4 GiB, whichever is lower.
- [x] Compressed source assets remain in the session disk cache and can restore an evicted GPU resource without a new Home Model export.
- [x] Cache diagnostics report live, pinned, reusable, evicted, disk-resident, and reloaded assets and their memory use.
- [x] Tests cover reuse, independent instances, eviction order, live pinning, disk reload, and behavior under the target scene scale.

## Answer

The existing SHA-256 Visual Asset identities now back an explicit residency cache in both the shared policy and Unreal viewer. Meshes and textures are uploaded once per stable identity and shared by independently mutable Scene Objects; structural shader-family data remains part of the Visual Asset identity, so incompatible material families cannot be instanced together.

Current-model mesh and texture identities are pinned. Unused GPU resources are evicted least-recently-used against `min(35% dedicated VRAM, 4 GiB)`, while validated compressed geometry and PNG bytes plus their descriptors remain in the session disk cache and are hash-checked on reload. A cached texture can therefore return through an ordinary Material State Update without another export. Renderer diagnostics report live, pinned, resident, reusable, evicted, disk-resident, and reloaded assets plus resident, disk, and budget bytes. Tests cover digest reuse, independent object state, LRU order, pinning, reload, and a 2,000-live-asset scale case.
