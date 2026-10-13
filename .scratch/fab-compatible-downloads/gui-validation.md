# Fab furniture import validation

Tested on Windows on 2026-09-27 with Computer Use and the public Fab download UI.

## Source and attribution

[Aged 4-Piece Furniture Set](https://www.fab.com/listings/9846a420-675a-40e1-961c-cb827de71272) by Glowbox3D, licensed under [Creative Commons Attribution 4.0](https://creativecommons.org/licenses/by/4.0/). The user approved accepting Fab's EULA for this download.

Downloaded `aged_4_piece_furniture_set_gltf (1).zip` through Fab's converted glTF download button. The archive contains `scene.gltf`, `scene.bin` and 18 image maps. Conversion extracts the four source scene branches, converts geometry from meters to centimeters, and packages them as separate SH3F entries. Display names were edited in the conversion dialog. The source and license record are included with each entry.

## Results

The first cycle reproduced one combined item, black surfaces on three objects and dimensions one hundredth of the correct size. `first-cycle-failed.sh3d` preserves that result. The original pre-test home was saved separately as `pre-test-home-2026-09-27.sh3d`.

After the fixes, the conversion dialog showed four textured previews. Saving and installing `Glowbox3D-aged-furniture.sh3f` added four Furniture Catalog entries through the normal library importer.

| Furniture | Width × depth × height in cm | Base-color textures |
| --- | --- | --- |
| Aged shoe rack | 93.04 × 54.37 × 60.96 | 2 |
| Aged round table | 122.84 × 122.84 × 93.89 | 1 |
| Aged wall shelf | 85.61 × 33.68 × 71.69 | 1 |
| Aged entertainment cabinet | 158.69 × 62.68 × 60.00 | 2 |

These dimensions come from the source geometry and its transforms. They are not independently measured dimensions of real furniture.

- Added all four furniture types to the Home Model. They render separately in the plan and Live 3D Viewport.
- Observed the user's extra table instance resized to 2.228 m wide while the original remained 1.228 m wide. Rotated the resized instance to 30 degrees through Modify furniture and verified the plan and viewport updates.
- Opened the shoe rack's Furniture materials dialog. It exposes `M_ShoeRackMetal` and `M_ShoeRackWood` separately. Changed only the metal to `#C04030`; the wood texture remained visible. Verified the change in the Live 3D Viewport.
- Added the wall shelf using Add to home and dragged it away from the shoe rack. The other furniture stayed in place.
- Saved `fab-library-cycle.sh3d` and reopened it using File > Open. All five instances, textures, the table's rotation and the shoe rack's material edit survived. The cabinet retains a separate appearance edit made during the user's testing.
- Read back the saved Home XML. It contains five furniture records with centimeter dimensions, table angle `0.5235988`, and a shoe-rack material override `FFC04030` on the metal only.
- Compared SHA-256 hashes of source and library images. All 18 source maps are present byte-for-byte in the SH3F, including normal and metallic-roughness maps. This verifies preservation, not pixel-identical shading between Fab's viewer and this app.

## Local evidence

- `Glowbox3D-aged-furniture.sh3f`: installed four-entry library, 25,595,113 bytes.
- `fab-library-cycle.sh3d`: saved and reopened test home, 27,350,811 bytes.
- `catalog-provenance-fixed.sh3d`: final GUI save from the restarted build, 6,286,479 bytes. Its Asset Licence Manifest contains 11 entries for the selected shoe rack. Every entry resolves to embedded bytes with the recorded SHA-256 hash and retains Glowbox3D, the Fab source URL and CC BY 4.0.
- `four-textured-library-previews.png`: conversion previews and dimensions.
- `independent-material-edit.png`: named wood/metal surfaces and isolated color edit.
- `reopened-furniture-cycle.png`: the saved scene after reopening.

Downloaded libraries and scene files remain local validation artifacts. They are not bundled into the application.

## Automated validation

- `cargo test -p sh3d-app --lib fab_ -- --nocapture`: 30 passed, including multipart library, base-color visibility, meter conversion and provenance roundtrip regressions.
- `cargo test -p sh3d-workshop --lib`: 73 passed.
- `cargo test -p sh3d-io --lib`: 46 passed. Two local-fixture count assertions fail identically with the archive-path fix removed: furniture count 63 versus 51 and archive entry count 106 versus 93. The multipart and license-manifest tests pass.
- `cargo test -p sh3d-app --bin sh3d-app import -- --nocapture`: 6 passed.
- `cargo test -p sh3d-app --bin sh3d-app provenance -- --nocapture`: 4 passed. One also appears in the import-filter run. The new test verifies that saving retains a converted library's formal Asset Licence Manifest.
- `cargo test -p sh3d-app --lib import_wizard -- --nocapture`: 8 passed after the archive locator correction.
- `cargo check -p sh3d-app --bin sh3d-app --example convert_fab_library`: passed.
- The application was built and restarted for the GUI cycle. `git diff --check` passed.

Checking all examples also exposed pre-existing compile errors in the untouched `examples/modify_furniture_preview.rs`: missing `normals` in `MaterialPreviewTriangle`, and missing `default_ambient` / `default_specular` in `MaterialsPreviewModel`. The application and new converter compile.

The final restart audit found a separate manifest issue. The initial `fab-library-cycle.sh3d` and `catalog-restart-provenance.sh3d` kept the source/license JSON and catalog attribution, but saving removed the formal manifest because SH3F-relative names did not match Home Model jar URLs. The correction uses canonical model URLs for furniture provenance and archive content entries. Existing user-catalog provenance is normalized on load as well.

Extending the regression through the actual portable writer exposed two related failures: manifest paths lost the library model's containing directory during remapping, and the manifest included unused furniture and the root catalog properties. Manifest collection now follows the selected model's directory scope, and archive remapping retains that directory. The regression places one item from a two-entry library, saves it, reads it back, and saves it again with the same provenance.

The final build passed the GUI save check. Added the shoe rack from the installed library after restarting, saved `catalog-provenance-fixed.sh3d`, and verified all 11 manifest hashes and their source/license records directly from the resulting archive.

## Single-model follow-up

The user's `C:\Users\naved\Downloads\gltf.zip` contains one marble coffee table with two material surfaces. The first implementation only offered SH3F conversion for furniture sets, so this file opened the ordinary wizard. Downloaded single models now open the same library conversion dialog, with Use import wizard available as an alternative.

- The routing regression failed before the fix and passes afterward. It also writes and reloads one SH3F entry with an edited name, then checks the wizard alternative.
- All 30 Fab import/library tests pass; the app and converter build.
- Opened the exact ZIP through Workshop > Import downloaded asset in the restarted app. The dialog shows one textured `MarbleTable01`, 0.50 × 0.89 × 0.31 m, two surface textures and Save and import .sh3f. Left it open for the user.
- `single-model-sh3f-option.png` records that dialog.
- `marble-table-single-model.sh3f` was generated from the same ZIP with the converter. It contains one catalog entry, `BlackMarble` and `Metall` surfaces, and all six original texture images verified by SHA-256. Source dimensions are 50.00 × 89.00 × 31.36 cm.

## Limits

Source branches are candidate furniture boundaries. A model whose furniture is flattened into one mesh cannot be reliably split by this heuristic. The dialog offers Keep as one furniture when branches instead represent components of one object. The end-to-end test covers this one real set; other downloadable assets still have to pass local format, geometry and texture validation.
