# Add Level and installed plan fonts

## Java comparison

The running Java app creates Level 1 at 2.82 m, with 0.12 m floor thickness and 2.70 m height. Its Microsoft Store preferences differ from the older standalone preferences file. Rust now imports missing creation defaults from the most recently modified Java preferences file, while preserving explicit Rust settings.

The original home contains a single 3.49 m-high furniture group. Java also shows that group on the new level because it spans the level elevation. The grouped behavior is retained. An ungrouped copy of the same home demonstrates the intended floor filtering: ordinary furniture disappears, the staircase remains, and adjacent walls/rooms are faint reference geometry.

## Implemented

- Installed physical and Java logical font families, including legacy family aliases, per-user fonts and registered external font files.
- Searchable font selection, system default, preservation of unavailable names, actual regular/bold/italic faces and matching plan metrics.
- Multiline text entry, alignment, length-unit conversion and Java-compatible blank-text behavior.
- Level defaults, same-elevation height/thickness copying, unit-correct properties, adjacent structure guides and staircase boundary visibility.
- Plan-only text creation/modification/undo/redo preserve 3D geometry and loaded assets. Font discovery happens once, and loaded faces are cached.

## Desktop checks

Computer Use compared the Java and Rust apps and exercised Add Level, level properties, level switching, undo/redo, Add Text, searching/selecting Times New Roman, multiline entry, 2 m test size, regular/bold/italic rendering, double-click modification, cancel and Save As.

The UI-created `saved-font-level-test.sh3d` contains a Times New Roman label with two lines, 200 cm font size and the upper level ID. Its levels store 0/282 cm elevations, 270 cm heights and 12 cm thickness. The original user home was not overwritten.

## Automated checks

Regression failures were reproduced for physical font substitution, same-elevation dimensions, missing guides, staircase equality and text undo rebuilding 3D.

- App binary: 301 passed, 2 ignored (`../level-text-final-v6-tests.log`). Includes font-profile, preference import, level defaults, plan filtering and creation/modification undo/redo cache checks.
- Installed-font catalog including registry discovery: 1 passed (`../level-text-registry-font-tests.log`).
- Plan property dialogs: 5 passed (`../level-text-final-dialog-tests.log`).
- Level controller: 9 passed (`../level-text-final-level-tests.log`).
- Plan renderer: 25 passed, 1 ignored (`../level-text-final-render-tests.log`).
- Build successful (`../level-text-build-v5.log`); whitespace checks passed.

Final desktop verification reopened the UI-saved home and confirmed physical bold-italic text, floor assignment, clean adjacent structure without triangulation artifacts, and the complete level summary table. Evidence: `rust-upper-floor-fonts-final.png`, `rust-level-properties-final.png`, and `java-level-properties.png`. The final executable is `sh3d-level-text-final.exe`; the standard `rust/target/debug/sh3d-app.exe` is also rebuilt.

## Performance measurement

The v3 desktop session with Unreal enabled recorded 11,561 frames after startup: median 6.185 ms, p95 16.417 ms, p99 18.420 ms. This includes modal creation and concurrent compilation; the 36.6 s maximum was time spent in the blocking native Save As dialog, not a render operation. Typical cached plan painting was below 0.1 ms. The cache regression checks object identity and asset-generation counters across text edits and undo/redo.
