# Sims wall view research

Investigated 2026-09-27. This note separates game evidence from implementation choices for Sweet Home 3D. No public Sims 3 or Sims 4 renderer source, exact wall-height constant, or transition timing was found. Do not describe a proposed algorithm as EA's implementation.

## What the references establish

The common interaction is one wall-view control with three states: walls down, cutaway, and walls up. EA's [Sims 3 Deluxe manual, printed page 13, PDF page 7](https://eaassets-a.akamaihd.net/eahelp/manuals/the-sims-3-deluxe-manual_PC.pdf#page=7) labels that control separately from the floor selector. This is a view setting, not an architectural edit.

The Sims 3 and Sims 4 examples are not identical. Both reveal interiors by retaining low wall footprints and some tall rear walls. A literal claim that a single algorithm exactly duplicates both games would exceed the evidence. Sims 3's publisher screenshots include tall interior wall sections and sloping transitions; Sims 4's ordinary-house references usually remove interior partitions and retain rear exterior walls.

## Sims 4 images inspected

The following are browser screenshots captured while viewing the three original screenshots in [PugLove888's firsthand EA forum comparison](https://forums.ea.com/discussions/the-sims-4-gameplay-en/a-lot-of-glitches/8599567). They show the same room and angle. The post is user-generated, not an EA renderer specification.

![Sims 4 walls up](references/sims4-up-reference.png)

![Sims 4 walls down](references/sims4-down-reference.png)

![Sims 4 cutaway](references/sims4-cutaway-reference.png)

Observed in this image set:

- Down replaces walls with solid low grey ribbons, including visible top faces. These are 3D stubs, not transparent full-height sheets. Door openings interrupt the trace.
- Cutaway retains the rear walls and lowers the foreground closet partition. The closet door stays at full height despite its host wall being lowered. Down removes that door and the windows.
- Up restores the closet enclosure and its original wall finishes. Tall-to-low intersections show solid grey end caps.
- Free furniture, railings, stairs, and hanging ceiling lamps survive down mode. The images do not establish a universal rule for every wall-mounted object.

Original image URLs exposed by the forum viewer:

- [Up](https://forums.ea.com/t5/s/tghpe58374/images/bS04NTk5NTY4LTIwMTY1Mmk5QUMxRUE4RDU0M0MzRTEx?revision=1)
- [Down](https://forums.ea.com/t5/s/tghpe58374/images/bS04NTk5NTY4LTIwMTY1MGlGNTQ1ODQxOTBBRDg3RkU5?revision=1)
- [Cutaway](https://forums.ea.com/t5/s/tghpe58374/images/bS04NTk5NTY4LTIwMTY1MWkyMjJENDVDQ0REQjgxMTM0?revision=1)

## Sims 3 publisher images inspected

[Prima's The Sims 3 World Adventures guide, Creating a House](https://primagames.com/eguides/the-sims-3-world-adventures-eguide/essentials/the-sims-3-primer/creating-a-house) provides labeled original comparisons. All three were opened and visually inspected in the browser.

![Sims 3 walls down](references/sims3-down-reference.png)

![Sims 3 cutaway](references/sims3-cutaway-reference.png)

![Sims 3 walls up](references/sims3-up-reference.png)

Observed: down retains the complete floor layout as low pale wall traces, while furniture and outdoor railings remain. Cutaway exposes the foreground rooms while retaining tall rear walls, windows, and some side partitions. The bathroom/bedroom partition and living-room edge show short sloping transitions from the tall section into the low foreground trace. The up reference includes the roof and upper story, so it does not isolate wall state from floor selection.

Originals: [down, 01-015.jpg](https://primagames.com/eguides/media/files/sims_wa/01-015.jpg), [cutaway, 01-016.jpg](https://primagames.com/eguides/media/files/sims_wa/01-016.jpg), [up, 01-017.jpg](https://primagames.com/eguides/media/files/sims_wa/01-017.jpg).

## Documented rules and limits

The [Sims 4 in-game Build Camera lesson, transcribed by SimsVIP at the 2014 creator event](https://simsvip.com/2014/08/06/the-sims-4-build-mode-lessons/) says cutaway hides walls between the current view and the home's back wall. It also cuts toward the active Sim when that Sim is behind the back wall. The viewed floor uses the chosen mode; lower floors keep full walls and upper floors are hidden. Top-down view is a separate build-camera option. This is attributed game text hosted by a third party, rather than an official EA-hosted lesson image.

[A firsthand EA forum explanation of interior-wall visibility](https://forums.ea.com/discussions/the-sims-4-mods-and-custom-content-en/sims-4-inside-house-walls-are-invisible/9151597/replies/9151601) describes interior partitions dropping in cutaway while exterior walls remain. The word "exterior" alone is incomplete because the camera-facing outside walls must also drop, as the cutaway screenshots and game lesson demonstrate.

[Another firsthand discussion](https://forums.ea.com/discussions/the-sims-4-gameplay-en/how-to-deactivate-objects-on-walls-turning-invisible-when-walls-are-not-up/8717189) describes wall decorations disappearing with their host walls. It specifically notes that a room surrounded by other rooms can lose all four walls in cutaway. That supports topology-based interior-wall treatment rather than independently keeping every room's back wall.

[EA's September 18, 2024 patch notes](https://www.ea.com/games/the-sims/the-sims-4/news/update-9-18-2024) confirm special handling of walls and doors in apartments, dormitories, and penthouses, including exterior-wall and inactive-unit checks. The old house screenshot's persistent cutaway door should not be generalized to every game venue or version.

[A firsthand test of half walls](https://forums.ea.com/discussions/the-sims-4-gameplay-en/inner-walls-wont-cut-away-anymore/8694620/replies/8694622) says architectural half walls remain up at every cutaway setting. A half wall is a modeled object type, not the low display trace. Fences and railings visibly remain in the inspected comparisons.

## Expected behavior table for implementation

The "target" column below is a proposed Sweet Home 3D interpretation of the evidenced Sims interaction. It is not a claim about proprietary code.

| Feature | Evidence | Concrete target or unresolved detail |
| --- | --- | --- |
| Control | Both games have down/cutaway/up | Button named `Walls cutway`, as requested, cycles `Down -> Cutaway -> Full -> Down`; show the current state in its label or tooltip. Preserve independent transparency setting. |
| Down | All ordinary walls become floor traces | Every eligible wall on the displayed level becomes a low solid stub. Keep its actual footprint, thickness, door gaps, curved shape, and joins. |
| Full | Full wall enclosure visible | Restore all eligible wall geometry and finishes. Changing the wall mode must never rewrite model heights or saved architecture. |
| Cutaway partitions | Sims 4 inner-room report and lesson | Lower interior partitions between visible rooms so the house reads as one open plan. Do not keep every partition merely because it faces away from the camera. |
| Cutaway envelope | Both image sets retain rear surfaces | Keep rear perimeter sections, lower obstructing foreground perimeter sections, and recompute when the camera rotates. Use room/enclosure topology, not one building-center dot product that fails on concave homes. |
| Tall-to-low edge | Solid caps in Sims 4; ramps in Sims 3 | Always close exposed wall volume. Sims 4-style vertical caps are supported by its image set; Sims 3 sloping joins are an optional distinct visual treatment, not evidence of temporal animation. |
| Trace height | Low ribbon visible in both sets | Estimated starting point is 10-20 cm for a normal 2.5-3 m room, roughly 4-7 percent of full height. This is an image-based estimate, not a measured game constant. Validate by matching visual proportions. |
| Doors | Sims 4 comparison | Keep doors visible in Cutaway even when their partition drops; hide in Down. This is proven for the pictured ordinary house, with venue-specific exceptions documented by EA. |
| Windows | Visible in raised rear walls, absent in Down | Keep windows only where their host wall is raised. Hide windows with lowered wall segments. Exact partial-window behavior at a transition is unproven. |
| Wall decor | Firsthand reports | Hide attached paintings, mirrors, and upper cabinetry with their lowered host wall. Do not infer attachment solely from nearby furniture position. |
| Free furniture and rails | Both comparison sets | Preserve ordinary furniture, stairs, railings, and hanging lamps. Actual half walls should preserve their designed height when a reliable semantic classification exists. |
| Levels | Game lesson | Apply chosen mode on current level; full walls below; omit geometry above current level, with the app's existing level visibility rules defining the current level. Do not infer automatic roof restoration from the up image. |
| Camera target | Lesson refers to an active Sim | This app has no active Sim. A camera focal point can be an explicit adaptation. Room/object selection should not silently change wall mode. A selection-driven reveal would be a separate product decision. |
| Camera motion | View-relative game lesson | Recalculate on camera movement without blocking rendering. Preserve decisions near grazing angles to avoid flicker. No precise game transition duration was established. |
| Lighting | User's invariant | Hidden or cut geometry remains fully present for shadow, bounce, and sunlight rays. Use separate display visibility from light visibility. Image lighting similarity alone cannot prove exact ray behavior in the games. |

For multiple disconnected buildings, classify each enclosed component separately. A single outer hull would mistake the gap between buildings for interior space. For unclosed walls and garden boundaries, absence of a detected room should not erase every wall by default. These are implementation consequences of the requested architectural viewer, not documented Sims algorithms.

## Implementation evidence from FreeSO

[FreeSO](https://github.com/riperiperi/FreeSO) is a public reimplementation of The Sims Online, with a Sims 1 frontend and an added 3D renderer. It is not Sims 3 or Sims 4 source. Inspected commit: `4c6b3e8f5835b228723caea3c9f683c62f244f73`.

[UILotControl.UpdateCutaway](https://github.com/riperiperi/FreeSO/blob/4c6b3e8f5835b228723caea3c9f683c62f244f73/TSOClient/tso.client/UI/Panels/UILotControl.cs#L1336) uses a per-tile boolean cut mask. Down sets every entry; up clears it. Dynamic cutaway tracks recently hovered rooms and a mouse rectangle. It recalculates room cuts when level, camera cut rotation, or room set changes, and flags wall-cut changes separately. This illustrates cached room topology and lightweight invalidation. Its mouse-hover behavior should not be copied as Sims 4 behavior.

[WallComponentRC.Generate](https://github.com/riperiperi/FreeSO/blob/4c6b3e8f5835b228723caea3c9f683c62f244f73/TSOClient/tso.world/RC/WallComponentRC.cs#L63) generates wall sides and cap faces from the mask. Only the current level cuts. Its vertex height multiplier is `0.12` for cut vertices and `1` otherwise, using a `2.95` base height; do not copy that 12 percent as the Sims 3/4 trace height. The method accepts `allowCut`, demonstrating that the same architectural inputs can generate full and cut geometry. Top faces use explicit quad triangles, so the lowered wall reads as a solid volume. This is a useful engineering analogue, not proof of EA's implementation.

Local source snapshots for inspection are in `source-references/`. No source was copied into the product.

## Evidence gaps and rejected shortcuts

- No first-party paper, patent, or released Sims 3/4 renderer source located in the targeted searches discloses the cutaway algorithm, exact wall stub height, angle threshold, animation curve, or frame duration. Forum suggestions about shaders are proposals by other developers, not EA implementation evidence.
- [The Unity discussion's linked Sims 4 rotation video](https://www.youtube.com/watch?v=U-dOl7MHnXo&t=64s) is now private. The browser visibly confirmed this. It supplies no motion evidence for this task.
- [The EA forum request to restore Sims 3 wall view](https://forums.ea.com/discussions/the-sims-4-gameplay-en/please-bring-back-the-wall-view-from-ts3/8736950) labels its first image as a manually edited recreation in Sims 4. It was excluded as Sims 3 image proof.
- The checked screenshots establish settled geometry, not transition timing. Choose a short reversible transition, profile it on the real home, and label timing as an app choice. A passing unit test is insufficient proof of visual matching or responsiveness.
- Do not approximate this feature by changing wall alpha, deleting model geometry, flattening the floor plan into lines, hiding random objects near walls, or using back-face culling alone. Those produce visibly different results from the image references.

## Verification cases derived from the research

1. Compare Down, Cutaway, and Full on the user's `our-new-home-v2.sh3d` from the same camera. Down must preserve every wall footprint and opening; Full must reproduce the original architecture; Cutaway must reveal inner rooms and retain the rear envelope.
2. Orbit through 360 degrees and reverse near every switch angle. Check concave portions and detached structures. Rear walls must exchange roles with foreground walls without flashing or blocking input.
3. Inspect doors, windows, wall decor, free furniture, rails, and actual low walls independently.
4. Confirm caps at wall ends, room intersections, curved walls, and openings. No open hollow mesh or paper-thin trace.
5. Repeat on another floor and with different wall heights. Confirm current/below/above-level behavior.
6. Compare light/shadow render inputs across modes and use rendered evidence that sunlight and bounce remain unchanged by view-only wall cuts.
7. Record input-to-frame delay and frame times while toggling and orbiting the real home. Verify all renderer backends intended for the button, not only one shader path.
