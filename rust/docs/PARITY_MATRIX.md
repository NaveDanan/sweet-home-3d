# Sweet Home 3D parity matrix

Authoritative reference: Sweet Home 3D 7.5, official SVN trunk snapshot r9047.
The reference app is built from the adjacent Java source with Ant and JDK 8.
Revalidated against the official download page and SourceForge HEAD on
2026-08-15: the current released source remains 7.5 and repository HEAD remains
r9047, so this workspace is pinned to the latest official Java source snapshot.

Canonical visual profile: Windows 11, 100% display scaling, English locale,
Temurin JDK 8u502, and Swing's system look and feel. Because the original uses
platform-native Swing styling, macOS and Linux require independent baselines;
pixel comparisons never mix profiles.

Status meanings: `reference-captured`, `in-progress`, `implemented`, and
`verified` (behavioral and visual comparison passed).

## Application shell

| Area | Reference evidence | Rust status | Verification |
| --- | --- | --- | --- |
| Main frame | 1056×818 outer capture; title `Untitled - Sweet Home 3D` | in-progress | Rust outer size now 1056×818; icon/title comparison open |
| Menu bar | File, Edit, Furniture, Plan, 3D view, Help | in-progress | 158-action manifest drives labels/order/shortcuts; Open/Save/Save As/Save and Compress plus add/undo/redo are live |
| Toolbar | Swing 16px action icons, separators, toggle tools | in-progress | all 28 static placements and source icons are manifest-driven; controller state parity open |
| Catalog pane | 8 categories, 100 source catalog entries, 330px captured width | in-progress | all 53 source furniture property keys are typed; expand/select/add exercised |
| Furniture pane | Name/Width/Depth/Height/Visible columns | in-progress | sorting, editing, selection |
| Plan pane | rulers, 14px minor grid, 84px major grid, compass | in-progress | deterministic display list, Java resolution scale, imperial labels, hit testing, selection overlays, move/delete, pan/zoom, wall chains and rooms are live; bounded plan icons/model top views and room textures load asynchronously; exact font/ruler pixels remain open |
| 3D pane | navigation control, live scene | in-progress | camera, room/wall/opening/baseboard meshes, detailed models, furniture/surface/ground/sky textures, Java directional/ambient/scoped point lights, material specular lighting, clipping, deterministic alpha/line raster, and opt-in bounded visibility shadows are live; the 3D view is navigation-only and all home editing remains in the 2D plan; Java preview intentionally remains perspective/parallel regardless of photo lens, matching `HomeComponent3D`; exact Java3D/GPU pixels remain open |
| Nested splitters | catalog/furniture; plan/3D; main left/right | in-progress | the real project's persisted frame, catalog/main/plan divider locations, and plan scale are restored; Java screen-bounds validation and plan viewport X/Y remain open |

## Functional subsystems

| Subsystem | Java reference | Rust status |
| --- | --- | --- |
| Domain model | `model` package (64 classes) | identity/properties/indexed events/selection and current persisted graph including print state in-progress |
| Controllers / undo | `viewcontroller` package (49 classes) | significant/compound history; furniture, wall, room, polyline, dimension, label, level, compass, global 3D, page setup, background-image, camera, and typed clipboard operations; and PlanController selection/move/delete/create/handle drags have source-keyed undo or source-accurate transient semantics; remaining dialog/app coordinators and exact property-event ordering remain open |
| Persistence / SH3D | `io` package (21 classes) | current XML read/write, verified XML-only ZIP/content save, bounded legacy Java-object-stream read, identity-graph re-encoding, from-scratch current `HomePrint`, `Level`, `Camera` / `ObserverCamera`, and `HomeEnvironment` Java graph projection (including camera-path `ArrayList` identity), and damaged-home salvage/repair diagnostics implemented; projecting the remaining current Rust Home graph and dual-entry archive write remain open |
| Swing views / dialogs | `swing` package (64 classes) | shell in-progress |
| 2D plan editing | `PlanController`, `PlanComponent` | layered display list, background, imperial formatting, overlays/hit testing, move/delete/pan/zoom, wall/room creation, furniture plan icons/model top views, door sashes, room textures, and live furniture/wall/room/polyline/dimension/label/compass handle drags with one-edit commit are implemented; preference/unit magnetism and exact text pixels remain open |
| Java3D scene | `j3d` package (21 classes) | typed scene, deterministic meshes/openings/model instances, overlapping-room and SVG staircase booleans, straight/curved wall and baseboard CSG with overlapping SVG openings and model-front silhouettes, Java furniture texture transforms, direct component RGB with base-level bilinear textures (no explicit sRGB conversion or generated mipmaps), furniture/surface/environment textures, full `Ground3D` excavation/detail/horizon geometry, Java directional/ambient/room-scoped point lights, material specular channels, depth/alpha/OBJ-line raster, and bounded opt-in visibility shadows implemented; exact Java3D/GPU raster precision remains open |
| Catalog and libraries | model/io catalogs, SH3F/SH3T/SH3L | complete built-in schema, localized SH3F/SH3T/SH3L loading, deterministic portable preferences, safe atomic/quarantined library and `.pref` mutation, and live SH3F/SH3T import actions implemented; platform stores, texture-catalog UI, startup external-library preload, and exact platform collation open |
| Import furniture/models | OBJ/DAE/3DS/LWS/KMZ paths | source-derived OBJ/MTL, COLLADA 1.4, Max3DS, and LightWave LWS/LWOB parsers/resource loaders plus archive/KMZ scene instancing implemented; later LightWave animation, newer LWO2, and unsupported vendor material channels remain open |
| Auto recovery | `AutoRecoveryManager` | 30-second dirty-only scheduling, serialized atomic snapshots, locks, startup salvage, recovered/unrecoverable naming, and app lifecycle coordinator implemented; recovered multi-home window presentation remains open |
| Export | CSV, SVG, OBJ, PDF | Java-exact real-project furniture CSV plus deterministic SVG, bounded globally indexed OBJ/MTL scene with copied furniture textures, and source-derived vector PDF backends are implemented; all four workflows are wired to native save choosers, with OBJ selection/all semantics and cancellable background work; exact FreeHEP/iText/OBJWriter bytes remain open |
| Photo/video | Sunflow/YafaRay/JMF paths | deterministic bounded CPU photo renderer, source-derived camera interpolation, per-frame camera-time sun/sky, JPEG rendering, and self-contained QuickTime MJPEG muxing implemented; both app workflows render asynchronously with progress/cancellation, preview, and native PNG/MOV saves; while the Unreal viewer runs, both render through its Cinematic Capture protocol (path traced and denoised, tiled for large photos, one capture per video frame) and the dialogs name the renderer in use; YafaRay, Java's two real-time quality paths, exact Sunflow/JMF bytes, and Unreal fisheye/spherical lenses remain open |
| Printing | `HomePrintableComponent`, iText | furniture → plan → 3D page ordering, HomePrint page/orientation/margin/component flags, furniture pagination, vector plan plus background image, fixed-scale row-major plan tiling, RGB 3D page, header/footer variables, metadata, safety limits, and sibling-temp writes implemented in `sh3d-export`; the source-shaped Page Setup modal edits the complete print model with undo, PDF uses a native chooser, and a resizable four-page real-project Print Preview is live with source-order navigation; affine plan fill images, embedded Unicode fonts, exact iText/Swing preview pixels, the platform page-format dialog, and native printer bridges remain open |
| Plug-ins | `plugin` package | bounded `.sh3p` metadata/class validation, reverse version ordering, first-name-wins discovery, guarded install/remove/restore, and the original-manager-compatible declarative sidecar are implemented. Controlled original bytecode plug-ins run in a managed bundled-JDK child process using the original `PluginManager` and real Java `Home`, `HomeController`, `DefaultUserPreferences`, and `UndoableEditSupport`. Capability-authenticated bounded loopback IPC preserves localized metadata/actions/resources, cached action identity, init/action/destroy, stable model object IDs, selection, full Home XML synchronization, explicit Rust→Java mutations, Java undo/redo, event diffs, remote stacks, polling, and deterministic shutdown. A separately approved trusted-desktop mode uses the original Swing view/content factories, runs lifecycle/actions/model commands on the EDT, installs localized system look-and-feel, supplies a host-owned owner for null-parent dialogs, activates opened windows, reports UI evidence, disposes all windows, and forcibly bounds JVM exit. Native archive entries require explicit path plus SHA-256 approval; the archive is digest-pinned and copied, only approved libraries/dependencies are extracted into an isolated search path, JVM fatal logs are captured, and the deployment is removed. Compiled fixtures validate a modal localized Swing configuration action with undo and a real MSVC-built JNI DLL mutation with undo. Public AWT cannot attach the child JVM's top-level windows to an arbitrary Rust-process HWND, so ownership is host-AWT scoped; unapproved archives and declarative mode never execute code. |
| Platform integration | applet/JNLP/macOS/Windows/Linux | `sh3d-platform` implements the source `-open` contract, typed home/library/plugin activations, bounded loopback single-instance forwarding with stale-state recovery, and deterministic per-user Windows association data for `.sh3d/.sh3x/.sh3f/.sh3t/.sh3l/.sh3p`; the desktop entry point now consumes direct Home activations without mistaking `-open` or library archives for homes. The shell/installer must still explicitly dispatch secondary/non-home activations and apply the returned HKCU registration plan, while JNLP/applet and macOS application-menu handlers remain out of the supported Rust desktop target |
| Localization/help | property bundles and help archives | bounded directory/ZIP help sources, base→language→country help-index selection, 18 localized content trees, multi-encoding HTML/resource decoding, internal/external links, back/forward history, locale reset, highlighting, and deterministic bounded search implemented in `sh3d-help`; the reusable desktop Help view is wired to the Help action/menu/toolbar/F1, source-localized labels, HelpPane accelerators, system-browser delegation, and the fixed English/Tahoma desktop profile; `sh3d-i18n` also supplies exact 19-language resource layering, class→package fallback, action strings, formatting, plurals, mnemonics, key strokes, and deterministic bundle hashes, while replacing remaining hard-coded desktop strings stays open |

## Compatibility gates

| Gate | Reference surface | Current result |
| --- | --- | --- |
| Fixed actions | `HomeView.ActionType` | 158-action generated manifest, 149 menu + 28 toolbar placements integrated into the app; controller policies open |
| Undo families | controller `*UndoableEdit` implementations | 87 named edit classes inventoried; generic/contextual history passes 13 tests and furniture add/delete preserve indices, selection, lock, level, all-level, and save-point state |
| Current home write | ZIP entries `Home`, `Home.xml`, `ContentDigests`, embedded assets | XML-only ZIP writer emits Java-ordered XML/manifest/numeric assets, atomically verifies saves, and repacks all 93 real-project digests; Java 7.5 opens it with XML preference |
| Current home read | standalone XML or ZIP `Home.xml`, with XML priority | real project loads with zero compatibility issues; official XML and Java-exported home1 round-trip |
| Historical home read | binary-only Java object streams and migration branches | bounded identity-preserving parser and model projection implemented; official binary-only `home1.sh3d` is an exact Java oracle match, and its Rust-re-encoded cyclic graph opens in Java with the same 7200/7/7 summary; additional legacy subclasses/migration branches remain open |
| Current Java graph write | `ObjectOutputStream` model descriptors | the generic bounded identity encoder opens in the original JVM; Rust-built standalone `HomePrint`, `Level`, top/observer `Camera`, and `HomeEnvironment` graphs are read field-for-field by Java 7.5, covering class hierarchies, IDs, supplementary Unicode, enums, boxed Float, all primitives, nullable strings, and custom-write `ArrayList` camera paths; unprojected custom-property/content graphs fail closed, while the containing Home identity graph and remaining model classes are open |
| Catalog/library read | SH3F, SH3T, SH3L localized ZIP/JAR bundles | built-in/localized metadata/content/order, portable preferences, atomic install/replace, recoverable removal, and `.pref` lifecycle pass 40 focused tests |
| Model import | OBJ, LWS/LWOB, 3DS, DAE, KMZ/ZIP | OBJ/MTL (including line strips, named materials, negative indices, and smoothing/crease semantics), COLLADA 1.4, Max3DS, and classic LightWave geometry, first-frame transforms/hierarchies, materials, normals/UVs, directory/memory/ZIP/KMZ resources, limits, deterministic hashes, normalization, and scene instancing pass focused and real-fixture tests; later LightWave animation/LWO2 remain open |
| Deterministic oracle | original Java model encoded as canonical JSON | Java and Rust v1 projections match field-by-field on the real project, home1, and official legacy XML |
| Cross-open | Java opens Rust save; Rust opens Java save | current XML-first format passes both directions; default Java recorder compatibility still needs the binary `Home` entry |
| 2D parity | display-list semantics plus fixed-profile pixels | display list, Java scale/grid decisions, background, imperial text, hit tests, selection overlays, furniture plan images and room textures pass focused/live gates; font/ruler pixel parity open |
| 3D parity | scene/mesh/material hashes plus tolerant fixed-GPU pixels | 228 real meshes/22 openings/61k-line OBJ plus room/staircase booleans, curved-wall/baseboard and model-silhouette opening CSG, bounded furniture/surface/environment textures, Java texture-coordinate transforms, multi-level underground excavation, camera-centred horizon and per-vertex lower-hemisphere shading, directional/ambient/scoped point lighting, specular material projection, OBJ lines, and deterministic visibility shadows pass source-pinned, Java-oracle, and real-fixture gates; exact Java3D/GPU pixels remain open |

## Source inventory frozen for the port

- 242 production Java compilation units plus one 784-line JNI C++ renderer bridge.
- 64 model, 21 I/O, 49 view/controller, 21 Java 3D, 64 Swing, 6 tools,
  4 plug-in, 8 applet/viewer, and 5 desktop assembly files.
- 1,796 non-Java source resources and 28 Java regression-test files.
- 19 supported locales, 8 furniture categories, 26 built-in textures, and 9
  bundled home examples.

The crate graph will preserve the Java dependency invariant that I/O and
controllers do not depend on each other. Egui remains host/input plumbing; a
measured `legacy-swing` compatibility layer and custom-painted plan/3D surfaces
own the observable UI.

## Comparison log

### Baseline shell and Sofa workflow

- Both source-built Java and Rust windows were launched as separate processes,
  captured at 1056×818, and interacted with through their visible desktop UIs.
- In both apps, the Living room catalog branch was expanded, Sofa was selected,
  and a piece was added to the home. Both updated the furniture table, 2D plan,
  and 3D pane.
- The Java reference supplies the first English (US) Sofa as catalog entry #35
  with dimensions 147.32×86.995×86.995 cm. The Rust shell now uses those exact
  source values for this temporary catalog item.
- The former hard-coded subset has since been replaced by all 100 source-backed
  en_US furniture entries. Open mismatches: Rust still uses a placeholder plan
  polygon and 3D shape, lacks source thumbnails/models and placement semantics,
  and does not yet reproduce Java selection handles, unit formatting,
  material/lighting, or camera framing.

### Rebuilt action/render integration

- A separately built current binary was launched without replacing the older
  comparison process. Its File menu exposed the source-derived New/Open/Save,
  print, preferences, recent-home, and exit entries with their recorded
  shortcuts; only the currently implemented actions were enabled.
- Through the visible UI, Living room was expanded, Aquarium selected, and the
  toolbar Add action invoked. The title gained its modified marker and the
  furniture table, plan footprint, and 3D placeholder all updated in the same
  interaction. The Java reference window was not activated because it was
  minimized and an earlier attempt detected live user input.

### Controller undo and current-format save workflow

- A fresh isolated desktop binary exposed Open, Save, Save As, and Save and
  Compress with the source-recorded labels and shortcuts. Its native Windows
  save chooser used the `.sh3d` filter and the expected `Untitled.sh3d` name.
- In the visible UI, Aquarium was added, removed with Ctrl+Z, and restored with
  Ctrl+Y; the furniture table, plan footprint, and 3D placeholder changed on
  each step.
- The UI-produced compressed file contained a single canonical `Home.xml` and
  the original Java 7.5 model loader opened it as version 7400 with the expected
  Aquarium values. The disposable file was moved to the Recycle Bin after the
  check, and the clean test window was closed.

### Real-world home fixture

- `our-new-home-v2.sh3d` is now the primary realistic gate. Its source file is
  fingerprinted before and after every check and is never written.
- The 35,243,247-byte archive has 160 entries including `Home`, `Home.xml`, and
  `ContentDigests`. Java oracle v1 deterministically reports version 7400,
  51 furniture items, 21 walls, 7 rooms, and 8 dimension lines.
- Running the gate twice produced identical canonical output; exact hashes and
  safe-use policy are recorded in `docs/FIXTURES.md`.
- The Rust XML-first reader loads the same archive as version 7400 with the same
  51/21/7/8 collection counts and zero compatibility issues. Its Rust v1 model
  projection matches the Java projection field-by-field, and exporting the
  loaded model produces the exact archived Java `Home.xml` bytes. The desktop
  binary was launched with the fixture
  path, showed an unmodified project title, populated all 51 furniture rows, and
  accepted a live furniture-row selection without writing the fixture.
- The live 3D pane now consumes the same scene projection used by semantic mesh
  tests. The fixture produces 226 room/wall meshes and 22 openings in the
  desktop process before baseboards were projected; the current source-pinned
  gate produces 228 meshes and the same 22 openings. Opening the observer-camera view exposed near-plane and
  placeholder-volume occlusion errors; a Java-compatible 2.5 cm front clip and
  back-face culling were added as explicit regression gates. The archive model
  resolver also imports the real 61k-line staircase OBJ without touching the
  archive. A rejected painter build exposed long needle artifacts from unsorted
  detailed triangles; the accepted build now rasterizes opaque triangles with
  a real z-buffer and sorts bounded transparent fragments per pixel. Reversing
  the real OBJ's triangle order produces the identical raster in tests.
- A fresh source-built Java window was opened on the same immutable file and
  maximized for a direct visible comparison. Its observer view renders the
  textured shower, staircase, grass, walls, and catalog models; the Rust view
  now aligns the saved camera and staircase/shower geometry with coherent depth,
  and now resolves bounded OBJ/MTL and whole-piece texture images with
  perspective-correct wrapped bilinear sampling. Room-floor, ceiling, border,
  wall-side, and opening-reveal HomeTextures are also carried into the raster;
  ground/sky geometry, scoped lights, shadows, and Java's direct component-color
  semantics are now source-pinned. Exact Java3D/GPU pixels remain open. Rust
  restores the persisted maximized frame, three divider locations, `PlanScale`,
  and Java's raw `PlanViewportX/Y` component coordinates (0–1000 cm seed plus
  40 cm margin), including JScrollPane end-clamping. A host oracle measured
  Java 8's Windows system-LAF `resolutionScale=0.9166667`; geometry uses the
  persisted scale times that factor while ruler/grid step selection uses the
  unmultiplied persisted scale, matching the source and the live 1-foot ruler
  cadence. The archived plan background is decoded once, painted at Java's 70%
  opacity with its exact scale/origin, and included in plan bounds. A fresh
  cold-start capture now shows the same 1'–33' horizontal range, background
  segment, saved camera framing, staircase wood, shower-wall texture, and floor
  tile. The newest capture also shows the source-derived grass ground, sky,
  ambient/directional lighting, imperial room/dimension labels, and live blue
  selection overlay. Plan furniture icons, exact 2D room textures/fonts, point
  lights/shadows, and Swing widget pixels remain visibly open.
- The fixture fingerprint remained
  `D4707153C84C64ABD8C39819AA7FA9CE7CB5DF0343DFFB4C06435EDDCCDCB5B0`
  after the visible open/render checks.
- The formerly synchronous plan-image and detailed 3D projection work was
  split into generation-checked background workers. In a fresh isolated
  target-next11 launch, the real project exposed an interactive placeholder
  frame roughly six seconds after process start; the furniture/room plan
  imagery and detailed textured 3D raster filled in afterward without
  replacing the home or dirtying its title. A live furniture-row click selected
  the matching plan item after completion, and a post-interaction fingerprint
  check remained exact.

### Furniture CSV differential gate

- A headless Java oracle invokes the original Swing `FurnitureTable` exporter
  with an explicit `INCH` preference, avoiding machine-local settings.
- On the immutable real project, Java and Rust each emitted 51 furniture rows,
  2,137 bytes, and the identical SHA-256
  `23043FC4FF4CE03A8553724AD1A8622DD0B3FDF466AFBE03C8B90AA3AF261B37`.
- The comparison confirms Java's observable unquoted tab-separated fields,
  Windows CRLF endings, visible-column order, boolean spelling, and forced
  three-decimal `INCH_DECIMALS` size formatting.

### Video workflow reference

- The original Java `3D view > Create video...` workflow was opened on the
  immutable real project and closed without rendering or saving. Its 436×661
  dialog combines a top-down path preview; delete/first/previous/record/play/
  next/last/erase controls; explanatory copy; a format combo; Fast-to-Best
  quality slider; and Create, Save, Close buttons.
- The source/runtime preset order was captured as 176×132 at 12 fps, followed
  by 320×240, 480×360, 640×480, 720×540, 1024×768, 1280×960, 720×405,
  1280×536, 1280×720, 1920×800, 1920×1080, 3840×2160, 4096×1728, and
  7680×4320 at 25 fps, with 4:3, 16:9, or 2.40:1 labels as appropriate. The
  Java default on this profile is 320×240, 4:3, 25 fps with quality near Fast.
- `sh3d-video` now matches the source camera-path interpolation and produces a
  bounded deterministic QuickTime MJPEG container with camera-time sun/sky per
  frame. The app now opens a 15-preset Create video dialog with a plan-path
  preview, Java-order path editing controls, four quality levels, persistent
  environment settings, an asynchronous progress/Stop lifecycle, and an enabled
  native `.mov` save workflow after completion. Exact preview pixels, playback
  timing, Java's quality-0/1 real-time renderer distinction, and a full live
  render/save comparison against the reference remain open UI gates.
- A fresh Rust desktop run exercised the complete bounded path with two recorded
  cameras at 176×132: Create completed, Save enabled, and the native chooser
  supplied `Untitled.mov` with the QuickTime filter. The 1,901-byte test output
  was removed immediately afterward; the immutable real-home SHA-256 remained
  `D4707153C84C64ABD8C39819AA7FA9CE7CB5DF0343DFFB4C06435EDDCCDCB5B0`.

### 3D view interaction

- The Rust 3D view is navigation-only. Furniture, walls, rooms, and other home
  objects are selected, moved, modified, added, and deleted exclusively in the
  2D plan.
- Existing profiles that enabled `editingIn3DViewEnabled` are reset to `false`
  on startup, and the unsupported preference is no longer exposed in the
  Preferences dialog.

No row may be marked `verified` without executing the same workflow in both the
Java reference and Rust port and recording matching observable outcomes.
