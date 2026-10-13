# Convert downloaded furniture sets into editable SH3F entries

Status: resolved

Implement the furniture-set acceptance criteria in the [spec](../spec.md).

## Reproduction

The public glTF download of Glowbox3D's Aged 4-Piece Furniture Set imported as one item named `scene`. Three objects appeared black, and the set entered the Home Model at one hundredth of its intended size.

## Implementation

The glTF decoder records candidate source branches and retains each branch's material meshes. The Fab importer prepares separate previews at centimeter scale. The conversion dialog writes the selected objects into a standard SH3F library and installs it through the ordinary library controller. Users can keep a combined model when the source branches are parts of one furniture item.

OBJ export retains base color when writing metallic materials. The library keeps texture maps, named surfaces, creator metadata and per-entry Asset Provenance, including after the library is reopened.

## Validation

See [GUI validation](../gui-validation.md) for the real asset, dimensions and screenshots.

- Fab import/library tests: 30 passed.
- Workshop library tests: 73 passed.
- Application import tests: 6 passed.
- Application provenance tests: 4 passed, including one also covered by the import filter.
- Import wizard tests after the canonical path correction: 8 passed.
- Application build and `git diff --check`: passed.

## Comments

The user confirmed that the four entries imported as expected. Computer Use also verified the table's independent resize and rotation, and changed only the shoe rack's metal surface while preserving its wood texture.

The final restart audit found that the SH3F's archive-relative model name did not match the Home Model's canonical jar URL. Saving pruned the formal Asset Licence Manifest even though the source JSON and catalog attribution were embedded. Normalize furniture provenance keys and archive content identities to the Home Model URL, including legacy user catalog entries. The new regression exercises converted-library placement followed by manifest pruning.

The full portable-save regression also reproduced missing material-file paths and extraneous library entries. The fix preserves containing-directory paths during archive remapping and collects provenance only for the selected model's content scope. The regression now covers writing, reading and saving again.

The restarted final build saved `catalog-provenance-fixed.sh3d` through the GUI. All 11 manifest entries resolve to embedded content, pass SHA-256 verification and preserve the Fab URL, creator and CC BY 4.0. The four-piece import and editing cycle is complete.
