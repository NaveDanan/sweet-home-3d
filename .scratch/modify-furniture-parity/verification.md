# Furniture modification parity

Status: completed with Computer verification and user-assisted acceptance of the remaining mouse gestures. See the final acceptance audit below; earlier pending/blocker entries are historical.

## Latest full-app Computer pass (2026-09-20)

The separate `sh3d-parity.exe` build uses the complete application and disposable four-object, mannequin, sliding-door, and textured-furniture SH3D fixtures. Original Java and Rust unsaved user homes remain untouched. Entries below record intermediate builds; an item marked pending in an older entry may have been completed in a later one.

- Verified plan double-click and table/plan right-click Modify on window, door, and ordinary box.
- Ordinary furniture: individually clicked price and tax up/down, X/Y/elevation up/down, Z angle up/down, X and Y rotation radios and their up/down arrows, width/depth/height up/down, Keep proportions and proportional width change, Mirrored, Part of base plan, Display name, Visible, every paint and shininess radio. Edited name and description. Enter applied all changes. Undo restored all; redo reapplied; undo restored the fixture again.
- Window materials: changed white to gray and flltgrey to Wooden floor; OK propagated to the full app, Undo restored, Redo reapplied. Preview drag/picking, Invisible, Unchanged, nested color and texture pickers, shininess endpoints, Cancel, Shift+Down and Ctrl+A selection exercised. Default Bassinet fabric and metal textures verified after archive-locator correction. Filtering and small texture icons were subsequently corrected and verified in builds 35 and 37.
- Color: RAL and Creative Commons menus, Reset, recent color, eyedropper, all five tabs and axis radios verified. Every HSV/HSL/RGB/CMYK numeric arrow and channel slider exercised, including retained CMYK precision at black=255.
- Texture: all eight transform arrows exercised. Import Finish, Modify Finish, search, Delete Cancel and confirmed deletion exercised on disposable QA textures. Builds 18/19 corrected the fitted preview, offset direction, scale behavior and 15-degree angle increment; see the latest entry below.
- Latest import: owned native image picker stays above dialogs. Change image then Cancel preserves the image. Continue shows 20 cm as 0.2 m. Each of four dimension arrows preserves aspect ratio. Category dropdown and creator entry work. Back then Continue preserves all values. Find images opens the official textures page. Cancel creates no texture.
- Save/reopen exposed a shared archive sibling-model remapping defect. Fixed `prepare_content`; regression and full-app save/reopen pass. Window, mannequin and sliding-door fixtures reopen in Java with their saved shapes and dimensions.

Final acceptance: the user reported smooth sliding-door dragging and confirmed that all requested manual checks work, including Reset shape and Alt-background zoom. This supplements the Computer checks and the Java-source/input regressions; it is user-reported evidence, not an automated Alt-drag result. The measured Size-field inset is fixed and live verified. Historical pending entries below are superseded by later verification entries and the final audit.

## Fourth full-app build

- Saved and reopened the fixture through the native file picker successfully; all three models and material overrides retained. `inspect_home` reports 0 compatibility issues.
- X field: click, Ctrl+A, type 2.25, keyboard Up -> 2.255, Down -> 2.25, Enter. Plan position changed and persisted through save/reopen.
- Material preview now matches the reference's approximately 170-pixel model height and perspective in its 248-pixel square. List correctly contains only flltgrey and white. Invisible no longer rescales the other geometry. Switching Invisible -> Color preserves the gray swatch; empty Texture radio stays selected. Cancel discards comparison edits. Exact rendering and slider appearance remain open.
- Real opening editor: dragged left leaf; individually clicked Front, Side, Top, Reset shape (disables after reset), Front, dragged leaf again, OK, parent OK. Full home shows the leaf open with adjusted depth/position. Undo restores closed shape and original depth; Redo restores opening. Save/reopen retains the open sash and depth.
- Added a Lamp by dragging from catalog. Plan and table double-click open its dialog. Light power up 50 -> 51, down -> 50, direct entry 75, OK; reopening shows 75. Saved the four-object QA fixture.
- Discovered catalog row click response was discarded by its drag wrapper. Source now combines inner click and wrapper drag responses; UI verification pending.
- New source after fourth build: material list keyboard/range selection; Java-style ticked shininess slider; generated physical texture coordinates for models without UVs; default model textures in materials preview/editor. These are not yet verified in the running fourth build.

Reference: running Microsoft Store Java Sweet Home 3D, unsaved `our-new-home-v3.sh3d`. Preserve that home and the separate running Rust `our-new-home-v2.sh3d` home. Reference edits have been canceled; the Java deformation dialog is currently open.

## Observed through Computer

- Furniture: double click opens Modify furniture. Ordinary bed has three columns; window has two columns and Angle in Location, without Orientation.
- Ordinary dialog: 632 × 527; window dialog: approximately 632 × 544. Light gray background, custom light title, only a close button, right-aligned OK then Cancel.
- Color chooser: five tabs Palettes, HSV, HSL, RGB, CMYK clicked. Reset and Cancel tested. RAL and Creative Commons controls must be actual menus. Recent colors are shown below the tabs.
- Texture chooser: 464 × 539; available list 248 × 340; preview 130 square. Search, Import, Modify, Delete, recent textures, four transformation spinners. Built-in textures disable Modify/Delete. Java Import click did not expose a wizard in this Store instance; needs another check.
- Materials: 574 × 371; preview 248 square, list 86 wide. Base selection, Invisible and Unchanged preview behavior checked; canceled.
- Double window opening editor: 541 × 534; actual selected model, 400 square preview. Front, Side, Top individually clicked and camera changes confirmed. Background drag orbits. Reset shape initially disabled. Leaf drag still needs verified hit behavior.
- Updated Rust QA preview opened through Computer: main column widths corrected; color button opens. Frame/palette differences observed and being corrected.

## Implemented / checked

- Plan and table context menus expose Modify furniture; right click targets the clicked piece. Plan double click handles press and release arriving in one frame. Two regression tests passed.
- Tax percentage converts model fraction to percent and back. 21 furniture state tests passed before the latest UI edits.
- Spinner arrow increments now use the caller's specified step.
- Two-column layout for furniture without horizontal rotation; proportional dimensions update together; full-circle angle controls; independent horizontal axis values retained.
- Texture offsets use percent in UI and fraction in model. Import routes to existing texture import wizard and selects its result.
- Java-style separate native dialog frame and real source RAL/Creative Commons menus are in progress, not yet visually verified.

## Remaining acceptance

Click every enabled control one by one on ordinary furniture, door, window, light, and mixed selection. Verify changed values, OK, Cancel, Escape, Enter, undo/redo, save/reopen. Check every nested chooser control, import/modify/delete, recent items, eyedropper, materials selection/picking, actual deformation transformations. Compare final screenshots through Computer at the same scale. Keep exact controls unverified until actually exercised.

## Subsequent implementation and verification

- Replaced the generic deformation editor with the selected model's actual mesh and named hinge/rail/ball groups. Removed the old fabricated door and sash-angle editor.
- Added model transformations to the furniture command. Undo/redo preserves sash arcs. Added XML save/reopen regression (latest run pending).
- Added bounds/position adjustments after deformation to preserve physical scale under scene normalization (latest UI build still predates this adjustment).
- Found and fixed a supporting importer bug: OBJ files without mtllib need Java's named default materials. The window's `white` and `flltgrey` now resolve from the exact bundled Java material table. New regression and all 9 OBJ integration tests pass.
- Computer verified actual window mesh, independent left-leaf drag, enabled Reset shape after drag, reset back to closed, Front, Side, Top, Cancel. Fast drag initially failed; raw event handling now handles press/move/release in one frame and was verified through Computer.
- Computer verified main Unchanged paint plus Shiny, Matt, Unchanged shininess selections. Still need all other controls and nested pickers.
- Color palette menus now use Java's RAL and Creative Commons values. Added recent colors and a Windows screen eyedropper; menus/picker still need full Computer verification. Escape cancellation verified.
- Texture picker now has recent textures, corrected percent offsets, import route, and Modify/Delete routes for imported textures. Preference deletion keeps contiguous numbered records; test passes. End-to-end catalog operations still unverified.
- Native Java-style light frame is scoped to furniture dialogs, preserving separate windows above Unreal. Window layout is two columns with centered content and Angle in Location. Further pixel-level matching remains.
- QA harness now applies edits through the real controller, loads a real built-in double-window model, uses Tahoma, and has Furniture/Door/Window fixture buttons. It remains a separate disposable QA app.
- Broad library test run: 259 passed, 2 ignored, 2 failed. Failures were pre-existing unrelated `site_editor.rs` using an in-window host and workshop model availability (`starting_a_server_needs_models_and_a_valid_address`). Related furniture, color, deformation, and theme behavior tests passed.

Reference Java is back at its main home window; no edits were saved. Original Rust user home also remains open unchanged. QA app currently has the window furniture dialog open, with Unchanged paint and shininess selected. Never treat the QA preview as verification of the real app's entry points.

## Fifth full-app build and subsequent fixes

- Saved four-object fixture reopened successfully. Table double-click opens window modification.
- Catalog Work lamp single-click selects the row and enables Add to home. Regression `draggable_catalog_row_still_reports_clicks` passes after adding click sense to the drag wrapper response.
- Material list keyboard focus failed in Computer testing. Reproduced in `material_list_keeps_keyboard_focus_after_a_row_click`; moved focus request after parent interaction and locked vertical arrow navigation. Test now passes; rebuilt UI verification pending.
- HSV: all six numeric arrows and all three sliders clicked/dragged separately and verified. HSL: same nine checks. RGB: same nine checks, with hex updates verified.
- CMYK: cyan and magenta up/down, yellow up/down, black up/down checked individually. Yellow increment exposed lossy RGB round-trip: Yellow remained zero while Black changed. Java Computer comparison confirms Yellow retains 1 even with Black 255. Java CMYK uses 0..255, not 0..100. Fixed numeric scale and retained HSV/HSL/CMYK component values through edits; new regression and all eight color tests pass. CMYK sliders and rebuilt arrow behavior remain pending.
- Java shininess track click jumps directly to the clicked position with blue filled track. Material slider updated accordingly.
- Fifth-build material preview correctly shows wood texture when selected-material blink is off. Default textured model still unverified.
- All test edits canceled in both apps. Original unsaved Java and Rust homes remain untouched. Sixth build pending with color state/slider, material focus, and layout corrections. Full parity is not yet established.
## Sixth and seventh full-app builds
- Sixth: all eight CMYK arrow buttons and all four channel sliders clicked separately; channel values retain 0..255 precision even at black=255. Reset and Cancel verified.
- Seventh: saved fixture opens in Java as well as Rust. Fixed raster scene erroneously rejecting individual material overrides on named window panes, and ignoring Invisible material colors. Two render regression tests pass.
- Seventh: wood texture visible in main Rust 3D view after reopen. Shift+Down selects both material rows. Invisible applied through both OK buttons hides entire window; one Undo restores both frame and textured panes.
- Seventh: mixed-selection dialog opened via right-click retains all selected items; unlike numbers/name/description show blank, base-plan checkbox shows dash. OK without edits leaves clean title and all original positions/dimensions intact.
- Seventh: lamp power up and down clicked independently in Java and Rust; both show 75 -> 80 -> 75. Cancel leaves fixture unchanged.
- Seventh: 25 home furniture dialog tests pass, including complete key-chord multi-selection regression.
- Pending next build: independent mixed flags for horizontal axis angle fields; Java material list focus outline; disabled/unselected whole-object shininess in Materials mode; further ordinary-furniture spacing refinements.
- Still open: deformation preview must reflect applied colors/textures; full control coverage and final exact visual review remain incomplete.

## Eighth full-app build
- Window Materials mode now disables and deselects whole-object shininess, matching Java's live reference and HomeFurniturePanel.updateShininessRadioButtons.
- Material list matches Java white rows and blue focus outlines. Ctrl+A followed by Invisible visibly hides both frame and panes in preview; canceled without applying.
- Ordinary furniture X/Y horizontal fields show 0 rather than blank when no rotation axis is selected.
- Deformation preview now includes current color/material/texture choices and Invisible. The saved wood texture is visible. Front, Side, Top and Reset clicked individually; Reset closes saved open sash and disables itself; Cancel preserves parent values.
- Added regression for deformation material visibility and restoration to original paint; all 3 deformation tests pass.
- Pending ninth build: opening-preview projection uses Java 45-degree FOV and normalization; button spacing corrected; wheel/Alt-drag zoom added with Java scale limits; length spinners preserve minimum two decimals for meters. Latest targeted tests/checks to verify these changes.
- Java QA leaf and frame drags rotated the view during automation, so precise hinge drag comparison with Java remains unresolved. Neither Java QA nor original user home was saved or modified by these canceled checks.

## Ninth and tenth full-app builds
- Ninth: meter values 2.50, 3.00, 0.00, 1.00, 0.90 verified in ordinary furniture UI; opening preview uses Java FOV/normalization and wheel zoom works. Cancel preserves shape.
- Added mannequin hierarchy shared by scene projection and deformation editor. All 13 catalog presets pass transformed-geometry/reopen inverse-drift checks; hierarchy composition and numbered hinge separation tests pass.
- Tenth: Modify posture button verified. Each of the 13 presets selected individually through Computer: Standing, Standing with arms folded, Standing cross-legged, Walking, Running, Jumping, Dancing, Sitting, Sitting cross-legged, Cross-legged, Lying down, Lying on the back, Lying on the stomach. Each visibly changes shape and selector returns to Select.
- The installed Java catalog mannequin has no presets; the checked-in Java catalog has 13, so preset control is conditional on catalog data. Live Java confirms posture button and direct joint editing screen.
- Tenth Apply adjusts dimensions/elevation and renders changed mannequin in main 3D. One Undo restores original shape and dimensions.
- Visual QA exposed preview lighting scaling opacity, flattening mannequin into silhouette. Next build preserves material alpha and uses smooth vertex normals with Java preview lights. Regression passes. Axes also corrected to positive Z green arrow with arrowheads instead of labels.
- Next build also updates Keep proportions immediately after posture changes, as Java controller does, and adds Java spinner field-to-arrow gap.
- 25 home-furniture tests pass; 5 deformation tests pass; 7 theme tests pass, pre-existing site_editor.rs direct-window guard still fails.

## Eleventh and twelfth full-app builds
- Eleventh: actual mannequin drags verified for shoulder, elbow, wrist, head, chest, hip, knee, ankle and pelvis. Child joints follow their parents; local joint changes leave ancestors fixed. Front, Side, Top and Reset individually exercised. Apply forces Keep proportions checked and disabled; Cancel preserves the saved posture.
- Saved mannequin fixture reopened in Java with the same posture, dimensions and elevation. Preview lighting now preserves opacity and smooth normals.
- Twelfth: centered location/size/paint/shininess contents match Java horizontal positions. Corrected axis perspective retains the depth arrow in orthographic-looking front/side views. Disabled custom controls no longer receive two fades.
- Added shared dependencies for nested generic hinge/rail/ball groups from Java `_and_` reference names. Three hierarchy tests pass. Asset cache now includes joint names as well as matrices, preventing equal transforms on different joints from sharing the wrong geometry.
- Sliding doors: two leaves dragged separately in Rust; Front, Side, Top and Reset each clicked. Apply retains physical scale and updates bounds. Saved `sliding-door-parity.sh3d` reopens in Java with matching opening, X 6.002 m, Y 4.50 m, width 1.537 m, depth 0.08 m, height 2.50 m, and disabled checked Keep proportions.
- Java automated leaf drag still rotates the whole view. Direct Java joint drag remains unverified; saved-shape interoperability is verified.
- Thirteenth build adds per-material ambient light after sliding panels exposed white clipping. White OBJ material Ka=.4 now shades to 233 in front view; mannequin Ka=.8 retains its previous lighting. Five deformation tests pass. Also adjusted projection to Java's 396-pixel canvas inside its 400-pixel etched border. Computer recheck in progress.
- Original user homes remain untouched. Java four-object fixture was restored clean with Undo after temporary catalog additions. Saved QA fixtures are separate files.

## Fourteenth and fifteenth full-app builds
- Fourteenth: Bassinet exposed archive resource lookup errors. Material texture paths now resolve against the model's containing directory for catalog archives, or the top-level content directory in saved homes. All 7 texture-image tests pass, including actual Bassinet fabric from beds.sh3f. Computer verified white fabric and grey metal separately after the fix.
- Fifteenth: material-list width follows rendered names, capped at Java's 200 pixels. Both Bassinet names fit; textured rows now show image thumbnails instead of average-color squares. Main furniture field and footer vertical positions now align with the reference more closely.
- HSV H/S/V sliders, HSL H/S/L sliders and RGB R/G/B sliders were each operated separately in the thirteenth build. Hex 336699 showed RGB 51/102/153; Reset restored FFFFFF and 255/255/255; Cancel discarded edits.
- Sixteenth build in progress: replaces material preview's headlight approximation with Java's fixed four-light setup, smooth vertex normals, per-material ambient/diffuse/specular, perspective-correct depth and UVs, and bilinear texture filtering. The 27 home furniture tests passed before the final filtering change. New regressions cover texture modulation with alpha and fixed lighting when orbiting.
- Remaining verification includes final preview comparison, mixed-selection first-arrow / base-plan toggle, and any uncovered controls. Full exact parity is not established.

## Sixteenth and seventeenth full-app builds
- Sixteenth Computer pass: default textured Bassinet shows fabric and grey metal with the new fixed-light shading. Its materials dialog is 599 pixels wide like the Java reference, and full material names and texture thumbnails fit. Selected-material contrast blinking is retained. Texture detail still differs from Java's mip filtering, so exact preview pixels are not claimed.
- All 27 home-furniture tests pass after bilinear filtering, including lighting / camera-orbit regressions. `cargo check -p sh3d-app --lib` passes. Mixed incomplete-input regression passes after grouped-number display was added.
- Java and Rust each verified: first mixed X up gives -1000 m; first mixed Y down also gives -1000 m; first mixed width up gives 0.001 m and leaves the other dimensions blank. Mixed base-plan dash becomes checked.
- Rust applied only the base-plan change, reopened and confirmed checked with dimensions still mixed. One Undo restored the dash. QA root title returned clean.
- Mixed selection exposed active Materials radio with no shared materials. Seventeenth build disables the whole row; Computer clicked the unavailable radio and confirmed it stays unselected without disabling whole-object shininess. Grouped -1,000.00 display matches Java.
- Original unsaved user homes remain untouched. The temporary seventeenth-build X edit was canceled before closing that build.

## Eighteenth and nineteenth full-app builds

- Java Computer confirmed that the texture chooser fits one image and changing Scale 100 -> 105 leaves this preview unchanged. Rust now fits the image with its aspect ratio, preserves transparent pixels over the grey background, wraps X/Y offsets within the image and rotates the clipped image rectangle. Y offset moves upward, matching Java source.
- Rust clicked all eight transform arrows individually: X and Y 0 -> 5 -> 0; scale 100 -> 105 -> 100. Java angle check showed 0 -> 15 -> 0 -> 345, exposing Rust's old 1-degree step. Build 19 verified the corrected 15-degree increment and wraparound through Computer.
- Imported `Parity QA temporary leaf` was used to verify image fitting and transparency. Modify wizard retained name, category, dimensions and creator after Finish/reopen. Deleted the disposable entry through its separate native confirmation; Computer confirmed the list is empty and Modify/Delete disabled. Earlier attempts targeted the parent window, so they did not actually activate the confirmation's Delete button.
- Chooser spacing, search width, selected row outline and etched preview border adjusted from Java screenshots. One-pixel search-spacing and bottom-margin cleanup is included in build 20.
- 27 home-furniture tests pass. New opening-preview depth tests cover crossing faces independent of submission order and foreground/background transparency; both pass. All five deformation tests pass after using per-pixel depth for picking.
- Build 20 replaces triangle-average sorting in the opening preview with an asynchronous, cached, supersampled depth renderer and perspective-correct attributes. Computer verification is pending.

## Twentieth and twenty-first full-app builds

- Computer verified that the opening preview no longer has overlapping-triangle stripes. Front, Side, Top, Reset and both independent window leaves work. Cancel preserves the saved shape.
- Build 21 restores Java's back-face culling, including the model flag and alpha-texture exception. Computer confirmed the glass now matches Java's brightness instead of showing both sides of each pane. Leaf dragging still works.
- Mannequin Computer pass individually moved the remaining opposite shoulder, elbow, wrist, hip, knee and ankle. Each child chain follows its parent while ancestors stay fixed. Saved lying posture and reset front-view silhouette match the Java reference's dimensions and placement.
- Java direct drag retried with bounded and whole-window screenshot coordinates. The former rotates the camera and the latter produced no change. Do not mark direct Java joint dragging verified.
- Build 22 adds per-material specular highlights and inverse-transpose normals for stretched models. Six deformation tests pass, including gloss changes/restored defaults. Three depth-renderer tests pass, including a transparent quad with no double-blended diagonal seam. Final Computer check pending.

## Twenty-second through twenty-fourth full-app builds

- Build 22 Computer: window preview remains clean with material highlights; deformation width is now Java's 541 pixels. Its bottom margin still required correction. Texture chooser content spacing was close, but outer margins and footer widths differed.
- Restart comparison exposed recent colors/textures being context-only. Added Java-key persistence (`recentColors`, `recentTextureName#`, image, dimensions, creator) through the existing portable preference store. Accepted picker selections mark history dirty; Cancel does not. Recent textures now use Java's 15-entry limit and centered 18-pixel swatches with 2-pixel gaps. Home-relative image references become absolute archive URLs before being remembered.
- Texture decoding previously downsampled all images to 256 pixels. Increased the bounded preview limit to 2048 to preserve source material detail. Seven texture tests pass.
- Build 23's bottom-margin implementation caused the existing deformation UI test to fail. Diagnosed egui 0.36 `set_min_height` as relative to the current cursor, replaced it with `expand_to_include_y`, and restored the test harness unchanged. All 27 furniture tests pass again. Both preference-history tests pass, including actual file write/reload into a fresh context.
- Build 24 is pending Computer verification of final dimensions and restart persistence.

## Twenty-fourth through twenty-sixth full-app builds

- Build 24 Computer confirmed opening editor 541 × 534 and empty-history texture chooser 464 × 539. Accepted Grass and #336699 in their pickers, canceled the parent, and restarted the app. Preferences contain both selections. Build 25 Computer confirmed the Grass recent swatch survived restart and displays the correct preview when clicked. The color chooser was opened for the remaining restart check.
- Java Computer confirmed that selecting the parent's Color radio leaves the opening preview's model materials intact. Build 25 now passes only model material settings to the opening editor. The regression covers Unchanged, Color and Texture modes; all 28 furniture tests passed. Computer recheck of this fix remains pending.
- Source comparison found missing double-click acceptance for catalog textures, recent textures and recent colors. Build 26 implements all three. Recent textures retain current transform controls when selected. Empty recent-texture groups are hidden as in Java, color swatches are 20 pixels, and populated texture-row insets are adjusted. These layout edits require Computer verification.
- New actual egui input tests pass for texture single/double click, retaining edited transforms when choosing a recent image, and recent-color double click with history update. The existing 8 color and 28 furniture tests also passed before these two additions. Targeted diff whitespace checks pass.
- Computer Use stopped being able to acquire/capture the color dialog: `foreground window did not report a process id`. Window listing still works. Recovery with fresh returned app/window identifiers failed; requested that the user foreground the QA color dialog and keep the desktop unlocked. No further UI input was sent after recovery failed. Original user homes remain untouched.
- Build 26 is prepared as `sh3d-parity-next.exe` because build 25 remains open with its color chooser. Temporary Cargo binary registration is removed after compilation. Do not claim these newest fixes visually verified until the next Computer pass.

## Twenty-sixth and twenty-seventh Computer passes

- Recovered Computer verification by launching the separate next build. Build 25's dialogs could not be captured and remained over other apps. After successful checks in build 26, stopped only the confirmed agent-owned build-25 process (PID 34652, exact `sh3d-parity.exe` path). The original user app processes were not touched. No current Computer blocker remains.
- Build 26: persisted #336699 swatch clicked, hex confirmed, then double-click accepted and selected parent Color mode. Catalog Grass double-click accepted. Recent Grass double-click accepted after X offset increased to 5%; reopening retained 5%. All three new double-click paths are now checked through Computer.
- Build 26: selected blue whole-object Color on Double window, opened Modify openings, and confirmed gray frame/wood model materials remain intact. Canceled both dialogs, leaving the fixture unchanged.
- Build 26 exposed duplicate Grass history from a raw file path containing `..` versus its URL-normalized spelling. Canonicalized stored/comparison locators. Regression checks file and archive URL round-trip stability and passes.
- Build 27 Computer: populated texture chooser is exactly 464 × 539. Catalog Grass accepted and chooser reopened; exactly one recent Grass remains and its image is correct. Parent change canceled.
- New reference issue: the old four-object fixture stores window, door and box beneath the same archive top-level `1/`. Java `HomeContentContext.lookupContent` deduplicates content by the top-level-directory digest, so the old fixture's ordinary box opening editor incorrectly displayed a window. Its prior ordinary-object Java comparison is not valid evidence of model-specific controls. This is a fixture packaging defect; do not copy that incorrect extra opening button into Rust.
- Created `parity-reference.sh3d` from the old fixture with window in `1/`, door in `4/`, box in `5/`, preserving other resources and XML values. It uses Home.xml and omits stale Java serialization/digests. Java opens it normally. Computer confirms ordinary box has no Modify openings button, and its normal dialog remains 632 × 527. Use this corrected fixture for remaining comparisons and save/reopen checks.
- Build 28 source adds four pixels below the parent footer and shifts Name/Description label allocation left by one pixel, based on the unobstructed Java reference. Tests/build and Computer checks remain pending until recorded below.
- Build 28: all 29 furniture tests pass and app builds. Computer on `parity-reference.sh3d` measures ordinary dialog exactly 632 × 527. Window dialog measures 632 × 542; Java is 632 × 543 with footer center one pixel lower. Build 29 source adds that one pixel before the two-column footer; not yet built. Remaining internal visual differences include the orientation panel's bottom alignment/diagram placement, some label/field insets, and the Store reference's diamond title icon. Do not equate matching outer size with full visual parity.
- Build 28 saved corrected fixture through File > Save as to `parity-reference-roundtrip.sh3d`. Readback retains window `1/`, door `4/`, box `5/`. Java opens this saved file without repair prompt. Computer confirms the reopened box has ordinary controls with no Modify openings button. Thus the previously observed wrong-model behavior came from the original grouped fixture; saving a valid fixture preserves independent model bundles. All QA dialogs canceled after checks.

## Twenty-ninth through thirty-first Computer passes

- Retried Java direct sash dragging on the corrected independent-model fixture, first on the pane and then on its handle in Front view. Both still orbit the whole camera. Canceled the deformation and parent without changes. Direct Java sash drag remains unverified; this is not a reason to mark parity complete.
- Build 29 Computer confirms window dialog 632 x 543, matching Java, and ordinary dialog 632 x 527. Orientation panel span increased by six pixels; the diagram still needed a smaller position correction.
- Build 30 adjusted orientation content, lower-panel padding, and footer spacing. All 29 home-furniture tests passed. Computer exposed an extra four pixels from egui automatic spacing after the paint content.
- Build 31 replaces the extra padding widget with expand_to_include_y. Computer confirms ordinary 632 x 527 and window 632 x 543. Ordinary orientation border now aligns with adjacent lower panels, and the diagram matches the reference's vertical placement. Visible and footer positions remain stable.
- Build 31 compiles; targeted diff whitespace check passes. Temporary Cargo binary entry removed. No unsaved source changes remain beyond the compiled build-31 implementation. Remaining visual work includes label/field horizontal insets, spinner/button styling and the reference title icon. Bassinet texture detail comparison and unresolved direct Java joint dragging remain on the acceptance list. Full exact parity is not yet established.

## Thirty-second and thirty-third Computer passes

- Added Java's thin rounded outline to the shared spinner arrow pair, keeping a single capsule without a middle divider. Price/tax spinners now use the same four-pixel field-to-arrow gap as numeric spinners. Adjusted name checkbox, Price and Sales tax label insets against the live Java ordinary dialog.
- Build 32 Computer individually clicked price up twice (blank -> 0 -> 1), price down (1 -> 0), tax up (20 -> 20.5), and tax down (20.5 -> 20). All work with the new arrow styling. Canceled the parent.
- Build 32 revealed horizontal layout had reduced ordinary width to 630. Build 33 restores the correct label allocations; Computer confirms 632 x 527 with price field ending at the Java reference position and the new spinner border/gap visible.
- Both builds compile, targeted diff whitespace checks pass, and temporary binary registration is removed. Dialog-theme suite has 7 passing tests and the known unrelated failure at site_editor.rs:62 (Define Site uses egui::Window). No new functional code changed in this pass.
- Attempted Java price keyboard verification, but targeting the root for key input hides the owned modal; the result is inconclusive. Do not claim keyboard parity from this attempt. Spinner-text keyboard arrow handling is not implemented and remains a source-level candidate for the next functionality pass.

## Thirty-fourth and thirty-fifth Computer passes

- Added lazily cached premultiplied-alpha mip levels and derivative-based trilinear filtering to the materials preview. All 9 texture tests and all 30 furniture-dialog tests pass, including minification, texture scale, and transparent-edge cases.
- Build 34 compiled. Computer reported user input in its window, which now holds our-new-home-v2.sh3d. Left that window alone and launched build 35 as a separate sh3d-parity-verify.exe with the disposable textured fixture.
- Build 35 Computer confirms the coarse Bassinet fabric speckles are gone. Reopened the same textured fixture in Java and compared the default material preview. Model placement and the smooth fabric appearance are close; do not infer exact pixel equality. Material list thumbnails still differ, and Java's swatches are a 24 x 12 color rectangle and 12 x 12 texture square, while Rust had narrow strips.
- Implemented Up/Down key handling for the optional price/tax spinner. Actual egui input regression passes for blank -> 0 -> 1, upper/lower limits, and preserving the unfocused tax field. Build 35 includes this code. Its Computer fixture currently uses preferences with currency disabled, so the new keyboard path still requires live verification with currency enabled.
- Correction to the previous Java keyboard note: the earlier Up key did initialize the blank price to 0; the owned modal had temporarily disappeared from the root capture. Subsequent capture showed the result. That comparison was canceled.
- Both Rust dialogs were canceled after the preview check. Original homes remain untouched. Java textured fixture is open with its materials dialog for comparison.
- Build 36 adjusts the two materials swatch sizes and moves the footer three pixels upward while preserving outer height. All 30 furniture tests pass after these layout edits. Build/Computer verification is pending.
- Build 36 Computer confirms Furniture materials is 599 x 370 with corrected color/texture swatches and footer. Canceled both dialogs; fixture unchanged.
- Build 37 filters the 11-12 pixel material list/button icons from cached small mip levels before GPU upload. All 9 texture tests pass; full app compiles. Temporary binary registration removed. Computer verification of this last thumbnail change remains pending.
- Targeted whitespace checks pass. Current verification executable is rust/target/debug/sh3d-parity-verify.exe. The separate next executable is open on a user home and should be left alone.
- Build 37 Computer confirms both material list icons are now smooth. Individually selected bassinet_fabric; the texture button displays its pale fabric swatch, while the frame displays gray. Footer and 599 x 370 dimensions are retained. This resolves the observed coarse thumbnail speckling.

## Thirty-seventh interaction checks and thirty-eighth build

- Revalidated current windows before continuing. Rust Computer on parity-reference-roundtrip.sh3d verifies optional Price keyboard blank -> 0 -> 1 -> 0 and Sales tax 20 -> 20.5 -> 20. The other field stays unchanged. Both changes canceled. No preference change was needed: the priced fixture exposes these fields.
- Java textured fixture: opened Sliding doors, Modify openings, Reset shape and Front view individually. Reset disables itself. Dragging the visible left leaf still orbits the entire camera; direct Java leaf dragging remains unverified. Canceled deformation and parent, leaving saved dimensions and shape untouched.
- Located the exact title asset in the installed Java 7.9.303 SweetHome3D.jar at com/eteks/sweethome3d/swing/resources/icons/crown.png. Added this unmodified 16-pixel asset with provenance to rust/assets/ui and a caption helper used only by the main furniture dialog. Nested captions continue to omit the icon, matching Java.
- Library check passes. Build 38 full-app compilation and Computer title verification are pending.
- Build 38 compiles. Computer confirms the exact diamond asset is visible and the ordinary dialog remains 632 x 527. Fresh Java comparison confirms the title horizontal inset is close; Java title/close artwork sits about two pixels lower, and close is about three pixels farther right. Keep this small caption alignment difference open rather than claiming pixel equality. All comparison edits canceled.
- No running build/test sessions remain. Temporary binary registration removed. Current full-app binary includes all changes through the title icon.

## Thirty-ninth and fortieth builds

- Build 39 Computer confirms the adjusted diamond/title/close placement and retains 632 x 527 ordinary dialog dimensions. Clicking the caption X closes the dialog with the fixture still clean. Nested caption placement remains pending.
- Computer exposed a fast title drag that left the window at its original position. Replaced drag-threshold activation with native dragging on the title press, plus explicit movement when press and release arrive in one frame. The regression covers native press, coalesced movement, ordinary clicks, body clicks and the close-button region; it passes.
- Build 40 compiles and launches as the dedicated sh3d-parity-verify.exe. Its fresh root is handle 149162696, Untitled - Sweet Home 3D. Computer acquisition failed with `foreground window did not report a process id`. Refreshed app selection and retried activation/capture once; the same error returned. Stopped UI input and asked the user to foreground this dedicated verification window. Do not claim the drag fix verified live.
- Source comparison found saved piece values incorrectly enabling price/tax when preferences disable them. Added from_home_with_pricing, removed the saved-piece fallback, and made main-dialog construction consistently use currency and valueAddedTaxEnabled preferences. The legacy Apply rebuild now uses the normal action initialization, preserving preferences and loaded preview resources.
- All 31 furniture-dialog tests pass, including rendered controls for priced/unpriced pieces, absent/empty currency, VAT enabled/disabled, and grouped furniture. Hidden pricing remains untouched when renaming a piece. cargo check for the full app passes; targeted diff whitespace checks pass. These pricing changes are newer than build 40 and still require a new build plus Computer verification.
- Further source audit: Java updates stored currency when a price changes and clears it when a price is removed. FurnitureModification currently has no currency edit. Keep this gap on the acceptance list, together with currency decimal rounding, rather than claiming full pricing parity.
- Temporary Cargo binary registration is removed. No running Cargo sessions remain. The user's original Java/Rust homes and the user-owned sh3d-parity-next window were not touched.

## Forty-first build, pricing command behavior

- Revalidated the dedicated build-40 root from list_apps. Activation/capture still returns `foreground window did not report a process id`. No further UI input followed. This is the second consecutive goal turn with the same Computer blocker; meaningful source work continued, so the goal remains active.
- Furniture modifications now carry the preferred price currency. Changing a price assigns that currency; clearing a price clears currency; retaining a price preserves its currency. Price and VAT edits skip groups. The controller regression exercises mixed selections, clear, undo and redo.
- Added exact decimal text arithmetic for Java HALF_UP currency rounding, including exponent input and scale-sensitive BigDecimal equality. Avoids binary-float rounding errors such as 1.005. Currency fraction digits are pinned to OpenJDK 11.0.18 data, matching the installed reference runtime version, with source URL recorded in currency_fraction_digits.txt. Unknown currencies retain the supplied decimal. Decimal regressions cover 0/2/3/4 digits, undefined currency scale, carry, tiny values, zero with exponent, and equality.
- The app-level price regression edits 1.005 with USD preferences, applies 1.01 USD, undoes back to absent price/currency, redoes, and reopens the dialog. All 32 furniture-dialog tests, 12 furniture-controller tests and 2 decimal tests pass. Full app cargo check passes; targeted whitespace check has no errors.
- Build 41 is compiled at rust/target/debug/sh3d-parity-verify41.exe. It has NOT been launched. Includes the price-visibility, currency, decimal rounding and caption drag fixes. Temporary binary registration removed after compilation. Build 40 remains open, original/user-owned homes untouched. No active Cargo processes remain.
- Full Computer acceptance remains pending, including title dragging, nested captions, latest pricing preferences and edits, remaining fine visual differences, and direct Java joint picking. Do not mark full parity complete from these tests.

## Computer access blocker audit

- Third consecutive goal turn: list_apps confirms the dedicated build-40 window is still running at handle 149162696, Untitled - Sweet Home 3D. Fresh selection followed by activation/capture again returns `foreground window did not report a process id`.
- Build 41 exists on disk and all recorded pricing tests/build checks have finished. No live build process is being waited on. Remaining acceptance depends on Computer access to compare and exercise the running Java and Rust dialogs. Further visual edits without that evidence would be speculative.
- Goal marked blocked after the third recurrence. User action required: unlock/foreground the dedicated verification window, then resume. Full parity is not complete. Build 41 has not been launched or verified through Computer.

## Resumed Computer verification, builds 41–43

- User closed previous Java/Rust windows and resumed. Initial capture still failed, but resetting the node_repl kernel and reimporting @oai/sky restored Computer access. No current blocker. If the same foreground-process error recurs, a fresh kernel is a demonstrated recovery.
- Build 41 Computer: ordinary double-click opens the dialog, saved furniture pricing no longer enables controls when the currency preference is absent. Unpriced ordinary dialog is 630 x 527; compare against Java with matching preferences before treating the width as a regression. Caption drag still failed, invalidating the earlier native-StartDrag fix's live acceptance.
- Build 42 temporary trace captured a valid title press at (280,9) in one frame, then a release at the old point followed by PointerMoved(380,59) in the next. Native dragging lost the queued movement. Replaced it with a per-viewport grab offset and explicit movement; consumes release-frame pointer movement before clearing state. The regression now covers this exact two-frame trace plus clicks, close/body exclusions and movement after release. It passes.
- Build 43 compiles. Computer proves main dialog moves from (645,253) to (745,303) for a +100,+50 drag, then to (645,293) for -100,-10. Nested Furniture color moves from (643,329) to (703,359) for +60,+30. Reacquire a moved window with get_window before subsequent screenshots: Computer captures can retain a stale crop despite returning new origin metadata. The actual movement is correct.
- Nested color X cancels and leaves parent paint Unchanged. Parent canceled with Escape. No fixture edit saved. Temporary trace code removed; trace data remains only under .scratch. Temporary Cargo binary registration removed. Targeted whitespace check passes; no active Cargo sessions.
- Java startup offer dismissed with its window X, revealing the editor without purchasing anything. Java reference roundtrip fixture is now open as root 203951930. Current Rust build 43 is sh3d-parity-verify.exe, root 2427564. Build 41 and diagnostic build 42 instances closed. Full parity remains incomplete; resume matching-preference visual comparison and remaining functionality checks.

## Unpriced layout comparison and build 44

- Computer with matching Ignore prices preference: Java ordinary furniture is 587 x 527; Double window is 436 x 543. Rust build 43 kept both at 630 pixels wide. Java ILS currency and checked Use sales tax were restored through Preferences and verified by the returned totals rows.
- Implementing separate unpriced column widths and opt-in fitting that allows the furniture viewport to shrink as its available controls change. Computer validation pending.

- Build 44 compiles; all 32 furniture dialog tests pass. Computer verifies ordinary 587 x 527 and window 436 x 543, including shrinking after ordinary -> window. Both dialogs canceled, fixture unchanged.
- Fresh Java unpriced comparison shows small remaining internal alignment differences: one-pixel outer fieldset inset, column widths, 78-pixel rotation spinners and 72-pixel action buttons with 8-pixel separation. Build 45 adjusts these; validation pending. Java ILS and sales tax were restored again and totals confirmed.

- Build 45 exposed a wrapped vertical rotation label at the narrower grid width, growing the ordinary dialog to 546 pixels high. Build 46 adds a single-line label painter for the two rotation section labels, matching Swing JLabel behavior without widening the grid.
- Build 46 Computer confirms ordinary 587 x 527 again, with the refined column widths, 78-pixel rotation spinners and action geometry. Individually clicked Z/X/Y up and down: each 0 -> 1 -> 0, axis selection updates correctly. Resized Cancel works.
- Door right-click -> Modify opens the compact 436 x 543 dialog. Modify openings, Front, Side and Top view each respond. Dragging the top lintel changes camera only; dragging the front door leaf changes the leaf independently and enables Reset shape. Reset restores the closed leaf and disables itself. Nested OK and parent resized OK respond; Undo restores the clean fixture.
- Current build is 46 at rust/target/debug/sh3d-parity-verify.exe; no temporary binary registration or active Cargo process remains. Java preferences are restored to ILS with sales tax. Further fine alignment, latest priced mode, and direct Java joint picking still require acceptance; full parity is not yet complete.

- Temporary pricing acceptance setup: clean QA instance closed, original Rust preferences backed up byte-for-byte to .scratch/modify-furniture-parity/rust-preferences-before-pricing.xml. Added currency ILS and valueAddedTaxEnabled true in the Rust app preferences only. MUST restore the backup after closing the pricing QA instance; Java preferences remain original ILS/tax enabled.

- Price-enabled build 46 Computer: ordinary retains 632 x 527. Entered Price 1.005, applied, reopened as 1.01. Price up gives 2.01 but down produced 1.0099999999999998. This is a real spinner binary-float artifact. Tax arrows verified 20 -> 20.5 -> 20. Canceled probes, Undo restored clean fixture, QA closed.
- Added exact decimal stepping for the optional price/tax spinner, sharing the decimal parser used by currency rounding. Handles carry/borrow, exponent input, arbitrary retained fractional digits and bounds without binary-float arithmetic. Three decimal tests and the existing optional spinner keyboard integration pass. Build 47 compilation/live acceptance pending. Rust temporary ILS/tax settings remain active until the backup is restored.
- Separate observed footer issue: changing the box price to ILS still labels the main total USD because main.rs takes the first piece currency even when that piece has no price. This is outside the modification dialog layout but should be tracked when finalizing price behavior.

- Build 47 Computer verifies the exact price arrow regression fixed: 1.01 -> 2.01 -> 1.01. Price-enabled window retains 632 x 543 after opening ordinary furniture. All drafts canceled and fixture clean. QA instance closed; original Rust preferences restored byte-for-byte and SHA256 equality verified. No temporary pricing settings remain active. Build 47 remains on disk, currently closed.


- Java direct door manipulation is now verified through Computer: Front view, drag leaf (238,252) -> (277,290) rotates the leaf independently with camera axes unchanged and enables Reset shape. Reset restores the leaf and disables itself. Both nested and parent canceled; reference fixture remains clean. The earlier camera-only attempts were not proof of a Java picking failure.
- Matched Java batch price sequencing: after the first non-group piece rounds the input, subsequent pieces compare that rounded price when deciding whether to change currency. Added group-skip/currency/undo/redo regression; all 13 controller tests pass.
- Build 48 adds Java-style rounded button focus outlines based on the live reference. Compilation and Computer acceptance pending.


- Build 48 compiles and runs. Computer confirms the regular Front view button's focus outline now has the reference's rounded expanded blue ring. Door dialog remains 436 x 543 and deformation remains 541 x 534. Reset and Cancel still work; Rust fixture clean.
- Identical requested front-leaf drag coordinates produced different apparent angles between Java and Rust, but repeat Java probes also changed camera yaw/pitch after a plain click and alternated between leaf and background picking. This is NOT yet a reliable geometry regression. Source angle math uses the same atan2 delta. Need a controlled reference transform or reliable Java input before altering it. Do not claim full deformation gesture parity yet.
- Computer capture caveat: get_window_state may show another foreground app inside the target crop. Activate the selected app first and inspect the returned image. Rust always-on-top dialogs can obscure Java even after activating Java; cancel the Rust dialogs before comparison.
- Build 48 has no temporary Cargo bin registration. Original Rust preferences remain restored. Remaining acceptance includes fine field placement/focus restoration and reliable Java joint/rail drag comparison.


- Fresh Java unpriced Door measurement: 436 x 543, Name text field x90..269 (focused ring x88..271), description x90..269, Name fieldset bottom y123. Location label X x24 and numeric field x105; Rust build48 X label x29 and numeric x106. Size label Width Java x239, numeric x307; Rust x243 and x309. Java Modify openings button x260..389; Rust x267..383 (too narrow and shifted). These current observations supersede approximate prior window coordinates. Main row/group overall geometry already matches. Java Ignore prices currently TEMPORARY; restoring ILS/tax next.


- Java ILS and checked Use sales tax restored through Computer after compact-door measurement. Both QA homes remain clean, all modification dialogs closed. Rust build48 root handle57741462 remains running; Java root203951930 remains running. No active Cargo build and no pending temporary preferences.


- Build49 compiles: Name section bottom inset 9 -> 7 with compensating inter-section spacing 7 -> 9; Name/Description label allocation 63 -> 62; deformation-opening button minimum width128. Changes are based on the fresh compact Java screenshot. Computer validation is pending. Build48 QA exited cleanly; build49 exe is currently closed. Temporary Cargo bin removed; no active build sessions.


- Build49 Computer confirms compact Door remains436x543; Name/Description x90 and Name section bottom123 now match Java. Modify openings now128px wide, opens nested deformation correctly, nestedCancel returns focus to the opening button with the rounded blue outline. ParentCancel leaves fixture clean. Remaining opening-button offset about1-2px; Location labels and Size rows retain measured small offsets. CurrentRustroot21892096, dialogsclosed. JavaPrefsrestoredILS/tax; Javaroothandle203951930 clean.


- Build50 aligns Location and Size content with the measured Java control bounds using explicit trailing space, and adds Swing checkbox insets. Color/texture group shifts two pixels left. All32 furniture-dialog tests pass. Computer dimensions/controls acceptance pending.


- Build50 Computer: Location label x24 and spinner105 now match Java; Size label239, spinner308 is still one pixel right of Java307. Opening button starts260. New horizontal checkbox containers increased total height543->547; build51 constrains those rows to20px to restore the original geometry. Build51 compiled; live check pending. QA home canceled/closed cleanly. Java preferences stay restored.


- Build51 Computer confirms compact Door436x543 and ordinary furniture587x527. Corrected Location and Size positions are retained. Shifted Mirrored shape checkbox toggles correctly. Door parent canceled and fixture clean. Build52 adds the measured two-pixel expanded focus border to Java-style text fields and numeric text editors; live acceptance pending.


- Build52 Computer confirms Name and Location spinner focus outlines extend beyond normal field bounds without moving the layout; ordinary remains587x527. Java fresh comparison shows a lighter outer edge, refined in pending build53. Both parent dialogs canceled, fixtures clean.
- Source audit found rail-drag mismatch: Java translates by signed Euclidean pointer distance in furniture units, not screen-axis projection. Pending build53 converts that distance through model normalization and matches Java's view-dependent axis sign. Added diagonal/vertical/reverse/zoom/rotated-model regressions; tests running.


- All8 deformation tests pass, including both new rail regressions. Build53 compiles after closing the running build52 exe. Java sliding-door fixture opens and Reset/Front/Cancel work, but both current leaf drag probes orbited the camera with Reset disabled. Those gestures do not establish live rail parity. Java fixture canceled cleanly; no preference changes.


- Build53 Computer: sliding-door Modify remains587x527, deformation541x534. Reset clears existing fixture transforms. Front then left leaf drag(180,270)->(210,310) shifts the leaf about50px with axes unchanged, matching signed full-distance behavior. Reset restores the leaf and disables itself. Both dialogs canceled; fixture unchanged. CurrentRustroot27986750, dialogs closed.


- Further Java pointer-positioning probe: zero-distance scroll brings the owner in front of its modal; waking it with a click again changes camera orientation. A subsequent drag still orbits with Reset disabled. No reliable quantitative Java drag comparison from this sequence. Both nested and parent canceled. Java sliding root135727508 and original reference root203951930 remain clean, preferences ILS/tax unchanged. Build53 remains running with dialogs closed, temporary Cargo bin removed, no active build sessions.


- Build54 in progress: added missing Name/Description completion, persisted in Java autoCompletionProperty#/autoCompletionStrings# format. Accepting even an unchanged dialog records nonmixed text; Cancel does not. Inline completion preserves typed case, selects the suggested suffix, uses tertiary locale ordering, and does not undo deletion. Both new completion/persistence tests pass. Also fixed whitespace-only Name to retain existing names, and empty Description in multiple selection to retain existing descriptions, following Java controller rules. Furniture tests running.
- Java Computer verifies completion: after accepting the existing Sliding doors name and Undo to clean home, typed sli in the selected Name field. Java supplied sliding door from existing history and selected the suffix. Canceled; reference home is clean. This records only the already-existing Sliding doors name in Java history.


- All33 furniture-dialog tests pass, including blank Name / multi-description regression. Build54 compiles. Rust preferences backed up to rust-preferences-before-completion.xml before live acceptance; restore this exact backup after closing the QA instance to remove completion-test history.


- Build54 Computer confirms Name completion sli -> sliding doors and Description Woo -> Wooden frame, selecting only the supplied suffix. Backspace removes the suggested suffix without recompletion. Parent Cancel leaves the fixture clean. Accepted name and description were confirmed in Java-format preference entries. QA closed, original preferences restored from rust-preferences-before-completion.xml, and SHA256 equality verified. No temporary completion preferences remain.


## Build 55 and current acceptance boundary

- Expanded Size spinners by one pixel, keeping their right edge fixed. Computer confirms compact Door remains 436 x 543, Size fields start at x307, and labels/opening button retain the previously measured Java positions. Double-click opens the correct door dialog.
- Computer blank Name acceptance retains Door. Undo restores the clean original fixture.
- Created description-retention-parity.sh3d as a separate QA copy with four distinct descriptions. Selected all four through the table, right-clicked Modify, entered whitespace in Description, and accepted. Saved XML proves all four descriptions remain unchanged. Reopened Double window alone, selected and deleted its Description, accepted and saved. XML proves only that description is removed. These checks never modify the original reference fixture or user homes.
- Added an actual egui Alt-background-drag regression covering exponential zoom, both Java limits, and unchanged camera angles/model transformations. All nine deformation tests pass. This verifies the input path in code; it does not claim a live Alt-drag through Computer, whose API has no modifier-hold input.
- Fresh Java sliding comparison again used Reset shape, Front view, and the same requested leaf drag from (180,270) to (210,310). It rotated the camera and left Reset disabled. Repeated owner/modal activation interferes with these reference gestures; this is not evidence that Java rail editing is absent. Both Java dialogs canceled and reference clean.
- Build55 production code compiled. No temporary Cargo binary registration or active build/test process remains. Dedicated Rust QA closed after saved acceptance, original preferences restored from rust-preferences-before-single-description.xml, and identical SHA256 confirmed. Both preference backups have the same original hash.
- Remaining acceptance requires a reliable reference interaction or human-assisted gesture. Do not repeat identical failed Java gestures and count them as progress or claim full parity. Installed Java roots are clean and still open, with no dialogs. The dedicated verification executable is rust/target/debug/sh3d-parity-verify.exe and is currently closed.

- Current blocker audit, first turn at an impasse after build55 acceptance: remaining direct Java rail/hinge comparison and live Alt-drag cannot be completed reliably with the available Computer input API. Earlier turns still made implementation progress and are not counted toward this new end-of-work audit. Goal remains active, not complete. Human-assisted reference gestures are requested; identical automated retries should not be repeated without new evidence.


- Blocker audit 2: fresh Computer capture confirmed no manual reference gesture had occurred; Java remained at the clean sliding fixture root and Rust QA was closed. No cargo/rustc process is live. Opened Java Modify openings, Reset shape, then Front view to leave the reference ready for human-assisted leaf and Alt-background drags. This preparation does not prove remaining parity or remove the same input-API blocker. Goal remains active pending the third-turn audit or new evidence. Parent and deformation dialogs are now open on Java root135727508; do not cancel them before inspecting any user interaction.


- Blocker audit 3: fresh Computer capture still shows the prepared closed leaves in Front view with Reset shape disabled, unchanged from audit2. No manual gesture result or new input capability is available. This is the third consecutive turn with the same remaining verification blocker. Current implementation is built, but full parity remains unproven. Marking the goal blocked pending human-assisted reference gestures or a Computer input capability that reliably targets Java modal drags and holds Alt during a drag. Java preview remains open for that check; no home changes were accepted or saved.


- User requested launch and simple manual-test steps. Launched build55 with sliding-door-parity.sh3d via its supported file argument. Current Rust root133828684. User input was detected while its Modify furniture/Modify deformation dialogs were open; subsequent listing shows those dialogs closed and only the root remains. Stopped sending app input so the user can test. Java sliding reference root135727508 remains available. No QA edits were applied by the agent in this handoff. Await user feedback on independent leaf movement/reset and Alt-background zoom in both apps.


## Final acceptance audit

The user reported smooth sliding-door click-and-drag operation, then confirmed that all requested manual checks work after being asked about Reset shape and Alt-background drag. The checklist asked for these checks in Java and the updated Rust app. Record the report as manual acceptance; do not recast it as an automated Computer gesture or a numerical measurement.

| Requirement | Acceptance evidence |
| --- | --- |
| Double-click and right-click Modify for windows, doors and furniture | Full-app plan/table Computer checks on separate correct-model fixtures; latest door double-click and mixed-selection context menu checks in build55. |
| Match Java dialog appearance | Repeated live Java/Rust comparisons, matching priced/unpriced dimensions, measured field/label/button placement, native captions and Java icon, focus outlines, swatches, and nested chooser layouts; final Size-field correction checked in build55. |
| Exercise every exposed modification control | Individually recorded position/size/rotation/price/tax/light arrows, checkboxes, paint/shininess radios, text fields, proportional edits, mixed values, footer buttons, title close/drag, Enter and Escape. |
| Color, texture, material and import editors | Recorded individual tabs, menus, channel controls, palettes, recent items, eyedropper, texture transforms, import navigation, imported texture modify/delete, materials selection/picking/visibility/gloss and nested acceptance/cancellation. |
| Opening and posture editors | Computer checks for view buttons, Reset, independent leaves, joint chains, all 13 available presets, OK/Cancel, plus user-assisted sliding/reset/Alt-zoom acceptance. Java source and input tests cover transformation and zoom rules. |
| Correct application and persistence | Full-app apply/cancel, undo/redo, save/reopen and Java interoperability checks; latest saved-XML evidence for mixed-description retention and single-description clearing. |
| Build and regression checks | Normal sh3d-app binary successfully rebuilt from current source after manual feedback. Most recent relevant suites include 33 furniture-dialog, 9 deformation, 13 furniture-controller and 2 completion tests passing. Targeted diff whitespace check passes. Earlier unrelated broad-suite failures remain documented and are not represented as passing. |

No further observed defect remains in the requested modification dialogs after this acceptance. The adjacent main furniture-table currency-footer issue recorded earlier is outside this dialog task and was not changed. Original user homes were not modified by the agent. Temporary preference changes were restored before the manual-test handoff. The currently running comparison app is the full build55 verification executable; the normal updated executable is rust/target/debug/sh3d-app.exe. No commit or PR was created.
