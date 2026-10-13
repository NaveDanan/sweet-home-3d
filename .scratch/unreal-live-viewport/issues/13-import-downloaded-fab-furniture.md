# 13: Import downloaded Fab furniture

**What to build:** Let a user discover furniture on Fab in the browser, explicitly choose a downloaded neutral file, and add safe static furniture to the Furniture Catalog.

**Blocked by:** 01: Establish viewport acceptance seams.

**Status:** resolved

- [x] A Get assets from Fab action opens the configured Fab page in the system browser and performs no in-app authentication or direct download.
- [x] A separate Import downloaded asset action opens an explicit file picker and does not watch or scan the Downloads folder.
- [x] A supported GLB or glTF static model imports as a usable Furniture Catalog entry with a preview and dimensions that can be confirmed through the existing import workflow.
- [x] The imported furniture can be added to a Home Model and displayed through both renderer paths when its licence permits.
- [x] Scripts, executables, Blueprints, plugins, skeletal content, animation content, arbitrary Unreal packages, unsafe paths, malformed references, and unsupported payloads fail explicitly.
- [x] Failed imports leave no partial Furniture Catalog entry or orphaned asset data.
- [x] Workflow tests cover browser launch, successful import, cancellation, malformed input, and rejected active content.

## Answer

The Workshop menu now exposes two separate actions. Get assets from Fab opens the configured Fab search page through the desktop browser integration. Import downloaded asset opens a picker restricted to GLB and glTF files and never inspects a download directory on its own.

The downloaded-asset workflow decodes bounded static glTF data, rejects animation and skeletal payloads, and converts accepted geometry into the same packaged OBJ form used by the existing furniture importer. The existing wizard supplies the preview, editable dimensions, catalog or Home Model destination, persistence, and the model representation consumed by both renderers. Conversion finishes before the wizard mutates a catalog or Home Model, so cancellation and validation failures leave no partial entry or stored content.
