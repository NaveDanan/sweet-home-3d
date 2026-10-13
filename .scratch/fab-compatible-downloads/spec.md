# Compatible Fab downloads

The Fab action currently searches all furniture formats. This includes Unreal Engine packages that the Fab import workflow cannot use. The archive chooser also lists models by extension before decoding them, and selecting an already extracted glTF fails when it references sibling geometry or images.

Open Fab's public furniture search with its 3D, GLB and GLTF filters selected. Keep downloads and authentication in the browser, as required by ADR-0003. Fab's search metadata narrows discovery; downloaded files must still pass local compatibility checks before entering the Furniture Catalog or Home Model.

## Acceptance

- The default browser action selects Fab's GLB and GLTF formats, including the converted downloads included by Fab's own format checkboxes.
- The Workshop menu explains which version to download and how to import its ZIP or extracted model.
- ZIP choices include only models accepted by the static glTF decoder, with readable geometry and textures. Show reasons for skipped models and explain when none can be used.
- An extracted glTF resolves its sibling buffers and images within the selected model directory, with bounded reads and no access through escaping references or links.
- Corrupt unrelated images do not block a valid model or become catalog texture choices.
- Existing provenance, texture selection, catalog/home targeting, archive limits and rejection of Unreal packages remain in place.

## Furniture sets

The real download test exposed three more failures: four source objects became one furniture item, glTF meters were treated as home centimeters, and fully metallic materials exported a black diffuse color. The user requested SH3F conversion so the separate furniture and their surfaces remain editable.

- Detect candidate furniture from source scene branches beneath exporter wrappers. Keep each branch's material meshes together and offer an explicit option to keep the whole set as one furniture item.
- Show separate textured previews, names and dimensions before conversion. Let the user select entries and choose their Furniture Catalog category.
- Save and install a standard SH3F library with a model and thumbnail per entry. Preserve named material surfaces, image maps and available Asset Provenance.
- Offer SH3F conversion for single models too. A model's material surfaces remain part of one furniture entry. Keep the ordinary import wizard available as an explicit alternative.
- Convert glTF meters to centimeters before the ordinary import workflow, and display dimensions in the preferred unit.
- Verify the public download, conversion, catalog import, Live 3D Viewport, independent placement, resizing, rotation, material editing and portable home save through the GUI.

## Evidence

Verified Fab's public search UI on 2026-09-27. Selecting 3D, GLB and GLTF produced `listing_types=3d-model`, `asset_formats=glb`, `asset_formats=converted-files` and `asset_formats=gltf`.

[Epic's download guide](https://dev.epicgames.com/documentation/en-us/fab/purchasing-and-downloading-assets-in-fab) documents the format filter and choosing a file format in the download dialog. Account access and purchase requirements remain Fab's responsibility. No private endpoints or automatic asset acquisition are added.
