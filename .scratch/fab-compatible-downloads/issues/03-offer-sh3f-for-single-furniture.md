# Offer SH3F conversion for a single downloaded furniture model

Status: resolved

The user's `C:\Users\naved\Downloads\gltf.zip` contains one marble table with two material surfaces. Workshop > Import downloaded asset opens the ordinary import wizard without offering SH3F conversion.

## Acceptance

- Offer Save and import .sh3f for both single models and furniture sets.
- Preserve an explicit route to the ordinary import wizard.
- Keep the table's two surfaces together as one furniture entry.
- Verify the user's ZIP through the app after rebuilding.

## Comments

The ZIP contains `gltf/MarbleTable01.gltf`, one scene node, one mesh with two primitives, a binary buffer and six image maps.

The old routing only opened the library dialog when separate source branches were found. All downloaded models now enter that dialog. Single models offer Use import wizard as an alternative; sets retain Keep as one furniture.

Validation: the new application regression failed before the change and passes afterward. It checks single-model routing, saving and reading a one-entry SH3F with an edited name, and switching to the ordinary wizard. All 30 Fab import/library tests pass, and the application and converter build.

Computer Use opened the user's exact ZIP in the rebuilt app. The dialog shows one textured `MarbleTable01`, 0.50 × 0.89 × 0.31 m, two surface textures, and Save and import .sh3f. Left that dialog open for the user. See `../single-model-sh3f-option.png`.

The converter also wrote `../marble-table-single-model.sh3f` from that ZIP. Verified one catalog entry, named surfaces `BlackMarble` and `Metall`, and byte-for-byte preservation of all six source image maps. Dimensions before display rounding are 50.00 × 89.00 × 31.36 cm.
