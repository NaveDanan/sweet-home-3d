# 20: Import Fab downloads that arrive as archives

**What to build:** Accept the shape a Fab download actually takes — a `.zip` holding a model plus a textures folder — and let the user see the asset with those textures, pick which of them join the Textures Catalog, and set its dimensions before anything is stored.

**Blocked by:** 13: Import downloaded Fab furniture. 14: Import catalog textures and PBR maps.

**Status:** resolved

- [x] The Import downloaded asset picker accepts `.zip` alongside GLB and glTF.
- [x] A zip holding one model goes straight into the existing preview and dimensions wizard.
- [x] A zip holding several models lists them for the user, who chooses the one to import.
- [x] An unpacked `.gltf` resolves the `.bin` and texture files sitting beside it inside the archive.
- [x] Images that arrive with the download are listed in the wizard with a thumbnail, name, and pixel size, and the user ticks which become Textures Catalog entries.
- [x] Surfaces the model binds are ticked by default; spare images in the archive are offered unticked; technical maps stay attached to the model and out of the catalog choices.
- [x] Archive entries that escape the unpack directory, oversized archives, and model references that climb out of the archive are refused.
- [x] Active content and Unreal packages inside an archive are never written to disk, and an Unreal-only download is refused with a reason.
- [x] A provenance sidecar inside the archive reaches the import.
- [x] Tests cover single-model and multi-model archives, unpacked glTF, texture selection, zip slip, decompression bombs, hostile URI references, and Unreal-only downloads.
- [x] A dense imported model previews as a shaded, textured surface instead of a wireframe silhouette.

## Answer

Fab hands out a `.zip` rather than a lone `.glb`, so the picker now accepts one. `unpack_archive` streams entries through an extension allow-list and a byte budget, counting bytes as it reads rather than trusting the zip header, and skips any entry whose `enclosed_name` escapes the unpack directory. `.uasset`, `.uexp`, and executables are never written out at all.

`decode_gltf_with_external_files` adds a resolver seam to the glTF decoder so an unpacked document can read its sibling `.bin` and images. `external_uri_relative_path` normalises the URI: the scheme check runs before percent-decoding so `%3A` cannot smuggle one back in, and the drive-letter and `..` checks run after decoding so `C%3A/` and `%2E%2E%2F` are both caught. External bytes come out of the same budget as the document.

`DownloadedArchive` lists the models it found, GLB first then by path. One model enters the wizard directly; several open a chooser first. The archive owns its unpack directory until a model is prepared, so a rejected choice can be retried without picking the download again.

Texture choice reconciles this with issue 14. Base-colour images the model binds become `ModelBaseColor` candidates, ticked. Images that merely sat in the archive become `ArchiveImage` candidates, offered unticked. Referenced technical maps stay attached to the model and never appear as catalog choices. The wizard's Attributes step renders the list with thumbnails, and only ticked candidates are imported on finish, replacing the previous silent auto-import of every embedded surface.

## Comments

The Get assets from Fab button appeared dead before this work. `eframe` was declared with `default-features = false` and an explicit feature list that omitted `links`, which compiles `egui`'s `open_url` down to a log warning. Every external link in the app was silently doing nothing. The existing browser test stubbed the open closure, so it could not have caught this. Fixed by adding the feature in `rust/Cargo.toml`.

The first successful Fab import previewed as a flat dark blob. `render_furniture_icon` drew each triangle as three wireframe lines, which reads fine for the Workshop's handful of boxes but collapses into a silhouette once a model carries tens of thousands of triangles. Replaced with a depth-buffered rasteriser that fills triangles, shades them two-sided from a key and fill light, and samples the material's base colour map. Textures are decoded once into a `PreviewPalette` when the model loads, since a 4K marketplace map cannot be decoded on every drag frame. Two-sided shading matters because imported meshes routinely disagree about winding, and one-sided lighting would reproduce the same black silhouette.
