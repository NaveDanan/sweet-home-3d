# Add Level and Add Text parity

Status: implemented and verified

Match Java Sweet Home 3D for adding levels, level visibility in the plan, and text creation with installed PC fonts. Verify the running apps with Computer Use and preserve incremental scene updates.

Requirements:
- Reproduce the reported first-floor furniture visibility after adding a level and compare the same model in Java.
- Match level defaults, same-elevation copying, selection, switching, and undo/redo.
- Enumerate installed font families, provide Java's system/default and unavailable-font choices, render the selected physical font and style, and retain it through editing and save/load.
- Test text creation, editing, cancel, and level assignment with the desktop UI.
- Keep font discovery and resource loading out of repeated interactive frames and avoid full scene rebuilds for plan-only changes.

Baseline: extensive pre-existing worktree changes. Do not reset or overwrite unrelated work.
