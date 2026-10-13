# 07: Mutate materials and cached textures in place

**What to build:** Let users change common material properties and reuse loaded textures without replacing geometry, while keeping shader-family changes bounded and predictable.

**Blocked by:** 05: Migrate furniture state and highlighting.

**Status:** resolved

- [x] Color, roughness, specular value, opacity within one shader family, and an already-loaded texture reference update through material State Updates.
- [x] Opaque, masked, translucent, one-sided, two-sided, and shadow-policy changes select from precompiled material families and never compile shaders at runtime.
- [x] A shader-family change is classified as a Geometry Update and affects only Scene Objects that use the changed material binding.
- [x] Loading a previously unavailable texture publishes one content-addressed Visual Asset and uses the Geometry Update latency class.
- [x] Reusing the same texture content does not republish or duplicate the texture.
- [x] Alpha behavior, sidedness, shadow behavior, and PBR parameters remain visually correct in the packaged viewer.
- [x] The fake peer proves that parameter-only and cached-texture changes carry no geometry payload.

## Answer

Materials are now independent, ordered state bound to a stable Scene Object and
mesh-section slot. Color, PBR parameters, valid within-family opacity, and a
previously loaded texture change through Material State Updates with no geometry
or mapped payload. Texture content is SHA-256 addressed and retained by the live
session, so identical bytes and A-to-B-to-A reuse neither duplicate nor republish
the texture.

Visual Asset sections retain only structural layout and shader family. The
viewer selects one of six checked-in opaque, masked, or translucent one- or
two-sided parents, creates a per-object/per-section dynamic instance, and applies
shadow policy without compiling shaders at runtime. A family change or first-use
texture is a targeted Geometry Update; all unrelated objects and resources stay
registered. The Unreal peer validates derived binding identities, complete
section coverage, texture content identity, and family-aware opacity before an
atomic commit. Public fake-peer workflows cover parameter-only, cached and new
textures, section stability, furniture and architecture family changes, and
recovery; Unreal automation covers the real dynamic-material path and stable
mesh, material-resource, and ray-tracing build counters.
