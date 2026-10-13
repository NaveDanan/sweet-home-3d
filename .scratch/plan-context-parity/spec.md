# Java plan context menu parity

Source: user goal, 2026-09-22. Status: implemented and verified. See `verification.md` for test results, measured performance, and existing broader-suite limitations.

Implement every action and submenu in Java HomePane's plan popup, including its state-dependent alternatives, enablement, labels, selection rules, and undo behavior. The menu must work on blank plan space and every selectable 2D object. Use the checked-in r9047 Java source and the running Java app as references.

Required action families:

- Undo/redo; cut/copy/paste/paste style; delete; select object with Shift toggle; select all and select all at all levels.
- Selection/pan and wall, room, polyline, dimension, and text creation modes.
- Base-plan lock/unlock; horizontal/vertical flip; furniture properties; grouping/ungrouping; all eleven alignment/distribution actions; elevation reset.
- Compass, wall, room, polyline, dimension, and text properties; wall join/reverse/split; room add/delete/recompute points; four text-style actions.
- Background image import/modify/show/hide/delete; level add/same-elevation add/visibility/properties/delete; zoom; SVG export.

Java rules include preserving selection on right click, hiding disabled actions and empty submenus, removing redundant separators, localized popup labels, and radio/check states. Room point operations use the location at which the popup opened.

Responsiveness requirements: opening or hovering a popup must reuse the cached menu and scene. Plan-only changes must not rebuild 3D. Furniture state and hierarchy updates retain mesh, material, and ray tracing resources. Geometry preparation, texture encoding, snapshot writes, and payload mapping must not block the UI thread. Keep the previous complete scene while a replacement is being prepared, and discard superseded work. Target the repository's 100 ms State Update and 250 ms Geometry Update budgets, with measured live UI frame evidence.

Verification combines source-pinned menu enumeration, command behavior and undo tests, renderer protocol tests, native Unreal automation tests, and Computer Use against a copy of the user's home. Preserve the running Java session and original home files.
