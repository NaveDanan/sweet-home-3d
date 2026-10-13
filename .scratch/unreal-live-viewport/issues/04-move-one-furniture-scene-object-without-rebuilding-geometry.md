# 04: Move one furniture Scene Object without rebuilding geometry

**What to build:** Deliver the first complete local-geometry tracer path: one furniture Scene Object loads in Unreal, moves through a transform State Update, and keeps the same geometry and ray-tracing resources.

**Blocked by:** 02: Stream complete scenes over live IPC.

**Status:** resolved

- [x] One furniture object is published with stable Scene Object identity, local geometry, a separate transform, and a content-addressed Visual Asset identity.
- [x] Unreal creates a runtime static mesh once and uses a movable component for the furniture transform.
- [x] Moving or rotating the furniture changes only its transform state and preserves the Visual Asset and geometry revision.
- [x] The packaged viewer demonstrates that the transform does not replace the static mesh or rebuild its ray-tracing acceleration geometry.
- [x] Complete snapshots and missed-generation recovery preserve the local-geometry representation.
- [x] Unmigrated object types continue to render through a temporary compatibility path so the change can land green.

## Answer

The first resolved furniture instance now publishes normalized local geometry as
a content-addressed Visual Asset, plus a stable Scene Object whose absolute TRS
is independent of that asset. Unreal caches one `UStaticMesh` per Visual Asset
and attaches it to a movable component. Move and rotate generations use a
`scene_object_state_update`; they allocate no mappings, preserve the asset and
geometry revision, and do not touch the static-mesh or ray-tracing build
counters.

The canonical live snapshot is advanced with every transform so missed-
generation recovery restores the moved object, not its original placement.
The compatibility protocol-v3 snapshot excludes only the migrated furniture
group, leaving architecture and unresolved object types on the existing path.
Public workflow tests prove the end-to-end transform-only publication and
recovery, while the UE 5.8 automation suite proves pointer/counter stability in
the same actor code compiled into a fresh Shipping package.
