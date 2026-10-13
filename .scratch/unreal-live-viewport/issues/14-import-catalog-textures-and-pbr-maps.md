# 14: Import catalog textures and PBR maps

**What to build:** Preserve the PBR appearance of downloaded furniture while exposing only user-meaningful surface images in the Textures Catalog.

**Blocked by:** 13: Import downloaded Fab furniture.

**Status:** resolved

- [x] A supported standalone surface image imports as a usable Textures Catalog entry through the explicit import action.
- [x] Base-color or albedo images embedded in imported furniture are also available as Textures Catalog entries.
- [x] Normal, roughness, metallic, opacity, emissive, and occlusion maps remain attached to the furniture Visual Asset but do not appear as ordinary surface choices.
- [x] Texture role detection uses asset metadata when available and fails safely when ambiguous rather than misclassifying technical data as color.
- [x] Identical image content is stored once and reused across furniture and catalog entries.
- [x] Imported furniture retains its PBR texture bindings in Unreal and the supported equivalent appearance in wgpu.
- [x] Malformed, unsupported, unsafe, or excessive image declarations fail without partial catalog entries.
- [x] Workflow tests cover standalone images, embedded base color, each technical-map role, deduplication, and ambiguous metadata.

## Answer

The glTF decoder now records material-to-image bindings by semantic role and deduplicates identical encoded image bytes. Only images referenced through a material's base-color slot become Textures Catalog candidates. Technical and unreferenced images stay out of ordinary texture choices. The existing explicit image importer continues to handle standalone BMP, GIF, JPEG, and PNG surface images.

Furniture packages now retain all decoded images and write a versioned PBR sidecar that records base color, normal, combined metallic-roughness, occlusion, emissive, opacity, and scalar material values. The OBJ material projection carries metallic and roughness factors through the shared scene model to Unreal, while wgpu uses the supported Phong projection. Imported base-color candidates reuse one decoded image per content digest and enter the normal texture import workflow only after the furniture import succeeds.
