# Sweet Home 3D Java reference oracle

This small headless CLI loads a `Home` with the original source-built Sweet Home 3D 7.5 Java classes and writes a deterministic-field-order JSON projection. It is a reference boundary for differential tests while the Rust implementation is developed.

The loader matches the desktop application's XML-preferred `HomeFileRecorder` behavior: `Home.xml` is used when present, the legacy serialized `Home` entry remains a fallback, and standalone Sweet Home 3D XML files (`.sh3x` or `.xml`) are accepted. It uses a fresh built-in `DefaultUserPreferences` catalog to resolve catalog-relative content paths without reading machine-local preferences. Preference-content replacement remains disabled for valid saved content.

## Usage

From this directory:

```powershell
.\run.ps1 default
.\run.ps1 file "..\..\..\sweethome3d-code-r9047-trunk\SweetHome3D\test\com\eteks\sweethome3d\junit\resources\home1.sh3d"
```

The script uses the portable JDK and the source-built `SweetHome3D-7.5.jar` already installed in the workspace. It recompiles the one Java source file into the ignored local `build/classes` directory and prints one compact JSON document to standard output.

Rebuild the authoritative Java application from the r9047 source snapshot with:

```powershell
Set-Location D:\pythonprojects\sweet-home-3d\sweethome3d-code-r9047-trunk\SweetHome3D
$env:JAVA_HOME = 'D:\pythonprojects\sweet-home-3d\.tools\jdk8u502-b07'
$env:PATH = "$env:JAVA_HOME\bin;$env:PATH"
& D:\pythonprojects\sweet-home-3d\.tools\apache-ant-1.10.17\bin\ant.bat -quiet jarExecutable
```

## Original desktop UI oracle

The Windows smoke wrapper opens the original application on the immutable real
project with isolated preferences, fixes the outer window at 1056×818, waits for
the plan and Java3D panes, and captures a PNG:

```powershell
.\run-ui-smoke.ps1
```

It requires the clean title `our-new-home-v2.sh3d - Sweet Home 3D`, rejects a
blank capture, fingerprints the fixture before and after, and always terminates
the Java process it launched. The ignored capture is written to
`build\ui-smoke\java-original-real-project.png`; exact current-host evidence is
recorded in `..\..\docs\FIXTURES.md`.

The source Swing scale and system font used by plan/layout comparisons are
reproducible without opening a window:

```powershell
.\run-resolution.ps1
```

Help navigation, all 19 localized HelpPane resource profiles, locale fallback,
number/date formatting, lowercase, primary collation, exact URL normalization,
anchor and browser-only HTTP-index history, and path-dependent `HashSet<URL>`
search tie order are exposed as a tab-separated differential oracle. The adversarial local search fixture is
rebuilt under `build\help-adversarial` for every run and probed in all 19 Java
locales:

```powershell
.\run-help-i18n.ps1
```

Room creation and recomputation boundaries are exposed by a headless executable
oracle that invokes the original private `PlanController.computeRoomPointsAt`
implementation. Its adversarial cases cover regular and both-side thresholds,
wall-depth offsets, transformed plan dimensions, overlapping openings,
adjacent and nested rooms, curved walls, and visibility/elevation/level
filtering:

```powershell
.\run-room-boundary.ps1
```

The compact JSON includes the exact ordered Java room points plus Java room
area and boundary perimeter for each case.

## Schema and guarantees

`sweet-home-3d-java-oracle/v1` currently includes:

- home version, name, default wall height, selected-level and active-camera references;
- ordered counts, levels, top-level furniture IDs, recursively flattened furniture, walls, rooms, and stored cameras;
- fixed-order camera and environment scalar state;
- essential furniture dimensions/transforms/flags/pricing and group parent/child references;
- wall geometry, appearance scalars, level and joined-wall references;
- room point order, label placement, floor/ceiling flags, colors, and level references.

Floating-point values use Java's `Float.toString`, which is round-trip safe for `float`. JSON has no non-finite numeric literals, so `NaN`, positive infinity, and negative infinity are emitted as the strings `"NaN"`, `"Infinity"`, and `"-Infinity"`. `BigDecimal` values are strings to preserve scale exactly. Non-ASCII and control characters are emitted as `\uXXXX` escapes.

## Current limitations

- The projection does not yet include polylines, dimension-line or label fields, textures/materials/content URLs, background images, compass/print settings, arbitrary custom properties, text styles, baseboards, lights, door/window bindings, or visual UI properties. Their counts are included.
- Camera timestamps are intentionally omitted. A newly constructed Java `Home` initializes them to noon on the current date, which would make the default oracle output change daily.
- A sufficiently old serialized home that predates `HomeObject` IDs, or an XML element that omits its optional `id`, makes the original Java model generate a UUID. Such an input necessarily yields different generated IDs between independent reads; explicit/stored IDs and all non-ID fields remain stable. A future schema can add canonical traversal references alongside raw model IDs for these legacy cases.
- Content repair and catalog-relative standalone XML resolution use only the built-in default catalogs. User-installed furniture, texture, or language libraries are intentionally not loaded.
- This tool observes the Java model after loading. It does not assert ZIP entry bytes or serialization-byte equivalence.

## Furniture CSV oracle

`run-csv.ps1` creates the exact unquoted, tab-separated bytes emitted by the
original Swing `FurnitureTable`. It accepts an explicit length unit so Rust CSV
formatting can be compared without relying on machine preferences:

```powershell
.\run-csv.ps1 -InputPath "C:\path\home.sh3d" `
  -OutputPath ".\build\home.csv" -LengthUnit INCH
```
