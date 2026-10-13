# Define Site

Status: ready-for-agent

## Problem Statement

A Home Model has no notion of the land it sits on. Every object a designer draws is presented in the Live 3D Viewport, and the surroundings beyond the home are a fixed arrangement of terrain, rocks and vegetation placed at hardcoded distances from the origin, chosen by nobody and related to nothing. A large home punches through the ground pad; a small one floats in the middle of a ring scaled for something else.

Two consequences follow. First, a designer who wants to sketch context around their home — a neighbouring building, a road, an outbuilding they are not modelling in detail — has no way to say "this part is not my home", so every such object costs a Scene Object, a runtime mesh build, and a share of the Geometry Update budget. Second, the surroundings cannot be made genuinely convincing, because content authored to sit around a plot has no idea where the plot ends.

Live 3D Viewport latency is within its budgets today. The problem is not that editing is slow; it is that compute is being spent on objects the designer never intended to see in 3D, and that the money is therefore unavailable to spend on fidelity.

## Solution

Introduce the **Site**: the land parcel a home occupies. A Site is optional, there is at most one per home, and it is a rotatable rectangle with no vertical extent, shown on every Level. Its **Site Boundary** divides the Home Model into the Site and its **Surroundings**.

**Off-Site** objects — those lying entirely beyond the Site Boundary — are absent from every 3D presentation of the home, while remaining fully editable in the plan. They produce no Scene Objects, no Geometry Updates, and no Visual Asset loads. The plan is therefore usable as a site plan and a scratch surface without any 3D cost.

**Surroundings** become shipped presets selected on the home environment, replacing today's hardcoded terrain, rocks and vegetation in the Unreal Live 3D Viewport. The Site Boundary masks a preset rather than resizing it, so the content stays undistorted. Inside the boundary the home's own ground colour, texture and plan background image apply; beyond it, the preset owns everything.

Because the feature is optional, a home with no Site loses nothing: every object is presented, and a default preset appears unmasked. On opening a home that has no Site, a dismissible banner offers to define one, and the dismissal is remembered in the home so the offer travels with the file.

Defining a Site starts from a boundary auto-fitted around the existing home, which the designer then adjusts by dragging handles or by entering width, depth, rotation and offset numerically. Dragging changes nothing in 3D. On release, if the new boundary would make objects Off-Site, the designer is shown exactly what would be hidden and chooses to revert or accept; only on accept does the 3D presentation change.

In the plan, the Site Boundary draws as a dashed rectangle. The grid beyond it dims, and so does Off-Site content, so that a single visual rule carries the whole feature: faded means it will not appear in 3D.

## User Stories

### Defining a Site

1. As a home designer, I want a Site to be optional, so that homes I have already built keep working unchanged.
2. As a home designer, I want at most one Site per home, so that I never have to reason about which boundary applies.
3. As a home designer, I want a "Define Site" action, so that I can create a Site when I choose to rather than being forced into it.
4. As a home designer, I want the proposed Site Boundary to be auto-fitted around everything I have already built, so that a single click gives me a sensible starting point.
5. As a home designer, I want to define a Site on an empty home, so that I can lay out the plot before drawing anything.
6. As a home designer, I want to drag the corners and edges of the Site Boundary, so that I can shape my plot visually.
7. As a home designer, I want to rotate the Site Boundary, so that it can follow a plot that is not aligned to the plan axes.
8. As a home designer, I want to enter the Site's width and depth numerically in my chosen unit, so that I can reproduce a plot from a deed or survey.
9. As a home designer, I want to set the Site's offset relative to the home, so that I can position my house accurately within the plot.
10. As a home designer, I want to see the Site's area in my chosen unit, so that I can confirm it against what I know about my plot.
11. As a home designer, I want the Site's area to update as I resize the boundary, so that I get immediate feedback while adjusting it.
12. As a home designer, I want the same Site Boundary shown on every Level, so that my plot does not appear to change shape between floors.
13. As a home designer, I want to delete a Site, so that I can return the home to having no Site.
14. As a home designer, I want deleting a Site to require no warning, so that an action which only reveals content does not nag me.
15. As a home designer, I want every Site change to be undoable, so that I can experiment without risk.

### Changing an existing Site

16. As a home designer, I want dragging the Site Boundary to leave the Live 3D Viewport untouched until I release, so that dragging across a dense home does not churn the 3D presentation.
17. As a home designer, I want the plan to show the boundary following my drag, so that I can see what I am doing while I do it.
18. As a home designer, I want to be told on release exactly which objects would become Off-Site, so that I understand the consequence before it happens.
19. As a home designer, I want that warning to list the affected objects rather than just cautioning me, so that I can judge whether the change is what I intended.
20. As a home designer, I want to revert the boundary from that warning, so that an accidental drag costs me nothing.
21. As a home designer, I want to accept the change from that warning, so that I can deliberately exclude an outbuilding.
22. As a home designer, I want the 3D presentation to re-filter only after I accept, so that the change happens once rather than continuously.
23. As a home designer, I want no warning when a change only brings objects back on-site, so that I am not asked to confirm something I cannot lose by.

### The plan

24. As a home designer, I want the Site Boundary drawn as a dashed rectangle, so that it reads as a boundary rather than as a wall or a room.
25. As a home designer, I want the grid beyond the Site Boundary dimmed, so that I can see at a glance where my plot ends.
26. As a home designer, I want Off-Site walls, rooms and furniture dimmed too, so that one visual rule tells me what will not appear in 3D.
27. As a home designer, I want to draw walls, rooms and furniture Off-Site normally, so that I can sketch context without restriction.
28. As a home designer, I want Off-Site objects to remain fully selectable and editable, so that the plan stays a real drawing surface.
29. As a home designer, I want dimensions shown along the Site Boundary edges, so that the plot is self-explanatory without opening a dialog.
30. As a home designer, I want to be able to scroll to every corner of the Site Boundary, so that I can reach its handles however large the plot is.
31. As a home designer, I want a visibility toggle for the Site Boundary, so that I can hide it for an interior layout sheet.
32. As a home designer, I want that toggle to default to visible, so that a Site I just defined is not invisible.
33. As a home designer, I want the Site Boundary included in printed plans when visible, so that my site plan looks like a site plan.
34. As a home designer, I want the Site Boundary included in SVG exports when visible, so that exports match what I print.

### The 3D presentations

35. As a home designer, I want Off-Site objects absent from the Live 3D Viewport, so that my 3D view shows only my home and its Surroundings.
36. As a home designer, I want an object counted as on-site if any part of it is inside the Site Boundary, so that nudging a wall over the line does not make it vanish.
37. As a home designer, I want a furniture group treated as a single unit, so that a dining set straddling the boundary is never rendered half-present.
38. As a home designer, I want Off-Site lights to cast no light into my home, so that I never chase an illumination I cannot see the source of.
39. As a home designer, I want dimension lines and labels unaffected by the Site, so that annotations behave as they always have.
40. As a home designer, I want the wgpu fallback to hide exactly the same objects as Unreal, so that a fallback never makes buildings appear out of nowhere.
41. As a non-Windows home designer, I want the Site to apply in wgpu, so that the feature works on my platform.
42. As a home designer, I want exported photos to exclude Off-Site objects, so that what I export matches what I see.
43. As a home designer, I want exported videos to exclude Off-Site objects, so that a walkthrough matches the viewport it was composed in.
44. As a home designer with no Site, I want every object presented in 3D, so that the feature costs me nothing until I opt in.

### Surroundings

45. As a home designer, I want to choose my Surroundings from a set of alternatives, so that my home sits in a setting I find fitting.
46. As a home designer, I want Surroundings to be selectable whether or not I have defined a Site, so that I benefit before committing to a plot.
47. As a home designer with no Site, I want a default preset shown unmasked, so that an existing home never looks worse than before.
48. As a home designer, I want the Site Boundary to carve the Surroundings away inside my plot, so that shipped scenery does not intrude on my land.
49. As a home designer, I want Surroundings never resized to fit my plot, so that they do not look visibly distorted.
50. As a home designer, I want no cliff or step where my plot meets the Surroundings, so that the transition looks natural.
51. As a home designer, I want my ground colour and texture applied inside the Site, so that I can give my plot a lawn or a gravel yard.
52. As a home designer, I want my plan background image shown on the ground inside the Site, so that I can trace against a site photo.
53. As a home designer, I want the Surroundings to own everything beyond my boundary, so that the two never fight over the same ground.
54. As a home designer, I want Surroundings loaded once when the home opens, so that they cost nothing while I edit.
55. As a home designer, I want changing my Surroundings preset to be undoable, so that I can try alternatives freely.
56. As a home designer, I want shipped Surroundings excluded from the Asset Licence Manifest, so that I am not asked to review content the application already ships.

### Advisory on load

57. As a home designer opening a home with no Site, I want a dismissible banner offering to define one, so that I learn the feature exists without being interrupted.
58. As a home designer, I want that banner never to be a modal dialog, so that opening an old home is not obstructed.
59. As a home designer, I want the banner's action to take me straight to an auto-fitted boundary, so that accepting the offer is a single step.
60. As a home designer, I want my dismissal remembered in the home file, so that I am never asked about that home again.
61. As a home designer, I want my dismissal to travel with the file, so that copying a home to another computer does not resurrect the offer.
62. As a home designer with a Site defined, I want no banner at all, so that the offer disappears once it is irrelevant.

### Persistence

63. As a home designer, I want my Site saved with my home, so that it is there when I reopen the file.
64. As a home designer, I want a home with no Site to save with no Site, so that the feature adds nothing to files that do not use it.
65. As a home designer, I want homes saved before this feature existed to open normally, so that nothing I own becomes unreadable.
66. As a home designer, I want homes containing a Site to open in older builds of this application without error, so that a Site never makes a file unopenable.

### Compute and fidelity

67. As a home designer, I want editing an Off-Site wall to produce no Scene Update at all, so that context sketching costs nothing.
68. As a home designer, I want adding Off-Site furniture to load no Visual Asset, so that a sketched neighbourhood does not consume memory or disk.
69. As a home designer, I want the viewport to converge sooner once a Site is defined, so that the compute I reclaim is visible as responsiveness.
70. As a home designer, I want Settled Quality held for more of my working time, so that I spend more of it looking at the best presentation.
71. As a home designer, I want Surroundings presented as static high-fidelity content, so that the setting looks better than editable geometry can.
72. As a home designer, I want quality tiers to behave identically whether or not I have a Site, so that performance problems stay reproducible.
73. As a maintainer, I want Off-Site objects excluded before any Scene Object exists, so that the saving is real rather than deferred to the renderer.

## Implementation Decisions

### Model

- `Site` is a new optional root object on `Home`, following the precedent of the existing optional print and background-image roots. It carries its own object identity and custom-property map like every other home object, rather than being a bare value type.
- The Site is defined by a centre, a width, a depth, a rotation angle and a boundary visibility flag. It has no elevation, no height and no level association: it applies to the whole home at every Level.
- Area is derived from width and depth, never stored.
- The Surroundings preset selection lives on the home environment alongside sky and ground settings, **not** on the `Site`. This keeps "which environment surrounds you" separate from "where it stops", and is what allows a home with no Site to still choose Surroundings.
- The advisory dismissal is a single entry in the home's custom-property map, not a new field on `Home`.

### Partition

- A single partition operation on `Site` answers "given a Home, which objects are Off-Site?". It is defined once in the core model crate and consumed by the scene builder, the plan display list, and the editing controller. Nothing reimplements the containment rule.
- Containment is evaluated in two stages: an axis-aligned bounding-box rejection first, then an exact geometric test against the rotated boundary for objects that survive it. The bounding-box stage is an optimisation only and must never change the answer.
- An object is on-site if any part of its true geometry falls inside the boundary. Straddling objects are included whole; geometry is never clipped at the boundary.
- Furniture groups are atomic: a group is on-site if any part of any descendant is on-site, and its children follow the group's classification rather than being evaluated independently.
- Lights are partitioned on the same terms as any other object. An Off-Site light contributes no illumination.
- Dimension lines and labels are explicitly unaffected. They have no 3D presentation, so the partition does not apply to them, and this is deliberate rather than an oversight.

### 3D presentations

- Filtering happens in the scene builder that turns a `Home` into the renderer-neutral scene graph, before any Scene Object, raster mesh or Visual Asset reference exists. Every downstream 3D presentation — the Unreal Live 3D Viewport, the wgpu fallback, photo output and video output — consumes that scene graph, so all four honour the Site by construction rather than by four separate filters agreeing with one another.
- Excluding an object at this seam means it produces no Scene Object identity, so no Geometry Update, no State Update and no Model Generation participation follows from editing it. This is the mechanism by which the feature reclaims compute.
- The wgpu fallback applies the partition but does not present Surroundings. Object sets must agree between renderers; environment fidelity may differ.

### Surroundings

- The Unreal viewport's environment construction changes from an unconditional hardcoded arrangement to a preset selected from shipped content. Today's terrain, rock, canopy and ground-pad arrangement becomes the default preset rather than a special case.
- Presets are fixed-size. The Site Boundary masks them; it never scales, stretches or tiles them.
- Presets must be authored flat across their inner region so that no step appears where the plot meets the Surroundings. This is a content constraint on preset authoring, not a runtime computation.
- Inside the boundary, the home environment's ground colour, ground texture and plan-background-image-on-ground settings apply. Beyond it, the preset owns the ground entirely.
- With no Site, the default preset renders unmasked and the ground behaves exactly as it does today.
- Surroundings are established when the home opens and when the preset changes, not per edit.

### Plan

- The plan display list gains the Site Boundary as a dashed primitive, edge dimensions for the boundary, a dimmed grid beyond the boundary, and a dimmed treatment for Off-Site content.
- The desktop plan painter does not currently honour dash patterns — they are carried through the display list but only consumed by SVG export. Dashed stroke support must be added to the painter. This is new work, not a flag.
- Off-Site dimming applies to the same primitives the partition classifies. Dimension lines and labels are not dimmed, consistent with their exemption from the partition.
- The Site participates in the computation of the plan's scrollable extents, so its corners are always reachable.
- The boundary visibility flag follows the existing compass visibility pattern and gates plan painting, printing and SVG export together.

### Editing

- A "Define Site" action proposes a boundary auto-fitted from the existing computed home plan bounds, then leaves the designer in a boundary-editing interaction with drag handles.
- A numeric dialog exposes width, depth, rotation, offset relative to the home, and a derived area readout, in the designer's configured unit.
- Boundary drag is transient: it updates only the plan feedback and does not mutate the `Home` until release.
- On release, the editing controller computes the partition difference between the old and new boundaries. If any object would become Off-Site, the designer is presented with the affected objects and must revert or accept. The `Home` is mutated, and the 3D presentation re-filtered, only on accept.
- If no object would become Off-Site, the change applies without confirmation.
- Site creation, modification and deletion are undoable through the existing context-edit mechanism, following the pattern already used for compass modification: capture before and after snapshots and restore them.
- There is no rectangle creation mode in the plan tools today. Whatever plan-mode plumbing the boundary interaction needs is new.

### Persistence

- The Site is written as its own element in the home XML, and omitted entirely when absent.
- Loading a home that predates the feature yields no Site and must produce no compatibility issue: absence is the normal case, not a defect.
- Saving also emits a Java-serialised home for Sweet Home 3D compatibility, which has no Site concept. A home opened and re-saved in Sweet Home 3D loses its Site. This is accepted; see ADR-0005.
- The advisory dismissal, being a home custom property, is written into both formats and does survive that round-trip.
- Unknown-element tolerance on load already exists, so older builds of this application open a Site-bearing file without error.

## Testing Decisions

A good test here asserts on externally observable behaviour: which objects a scene graph contains, which primitives a display list emits, what a saved and reloaded home holds. It does not assert on how the partition is computed, on the order of internal calls, or on the existence of the bounding-box optimisation — that stage is an optimisation and must be invisible to every test.

Four seams, with a strong preference for pushing assertions to the highest one that can see the behaviour.

**Scene graph construction from a home (`sh3d-scene`).** The primary seam and the highest available for all 3D behaviour. Because the Unreal projection, the wgpu raster scene, photo scene construction and video rendering all descend from the scene graph, asserting here covers every 3D presentation at once, and the guarantee that the renderers agree becomes structural rather than something four test suites must police. Cover: Off-Site objects absent; on-site objects present; straddling objects included whole; groups atomic in both directions; Off-Site lights contributing no illumination; dimension lines and labels unaffected; a home with no Site identical to today's behaviour; a boundary rotated off-axis classifying correctly where a bounding-box-only test would not. Prior art: the existing scene graph tests, which build `Home` values from small helper constructors for levels, walls, rooms and furniture and assert on the resulting scene nodes.

**Plan display list construction (`sh3d-render`).** The highest seam for all 2D behaviour, asserting on emitted draw primitives rather than pixels. Cover: the boundary emitted as a dashed primitive when visible and absent when hidden; grid primitives beyond the boundary dimmed and those inside not; Off-Site content dimmed and on-site content not; boundary edge dimensions emitted; the boundary present on every Level; no Site producing a display list unchanged from today. SVG export consumes the same primitives, so export behaviour follows without a separate suite. Prior art: the existing plan display list tests.

**Home save and load round-trip (`sh3d-io`).** Cover: a Site survives write and read with its geometry and visibility intact; a home with no Site round-trips with no Site and no compatibility issue raised; a file predating the feature loads cleanly; the advisory dismissal survives as a home custom property. Prior art: the inline test modules in the XML and export code.

**Plan editing controller (`sh3d-command`).** Cover: the auto-fitted proposal derived from home bounds; width, depth, rotation and offset applied correctly; the derived area; the partition difference computed on release listing exactly the objects that would become Off-Site; revert leaving the home untouched; accept applying the change; no confirmation required when nothing becomes Off-Site; undo and redo restoring Site creation, modification and deletion. Prior art: the existing plan edit controller and home settings controller tests, and the compass modification edit as the template for the undo shape.

**Unreal Surroundings masking** cannot be tested from Rust and falls to the existing Unreal acceptance harness and viewport fixture. Keep the Rust-side assertion to the fact that the correct preset selection and boundary are published to the viewport; leave the visual result to the acceptance tooling.

## Out of Scope

- **Producing the Surroundings presets.** How many ship, what settings they depict, whether a preset is an image-based dome, a cubemap, authored geometry, or a combination, and what the authoring pipeline is, are all undecided. This spec covers how Surroundings behave, not what they are. The masking model assumes a preset has an inner region that can be authored flat, which is meaningful for geometry and meaningless for a pure image-based dome; this needs resolving before preset production begins and may require revising ADR-0006.
- **User-supplied or third-party Surroundings.** Only shipped presets are in scope, which is what justifies exempting them from Asset Licence Review. Admitting user-supplied Surroundings would reopen that exemption.
- **Non-rectangular Site Boundaries.** Arbitrary polygons are a plausible future direction and the masking model generalises to them, but they are not in this spec.
- **Vertical extent.** The Site is a footprint. There is no site elevation, no ceiling and no volume.
- **Per-Level Sites.** One Site applies to the whole home.
- **Clipping straddling geometry** at the boundary. Straddling objects are included whole.
- **Preserving a Site through Sweet Home 3D.** Accepted loss; see ADR-0005.
- **Quality tier changes driven by the Site.** Defining a Site must not silently alter Interactive or Settled Quality behaviour.
- **Terrain conforming.** The plot does not follow preset terrain height; presets are authored flat instead.
- **Any 2D behaviour change for Off-Site objects beyond dimming.** They remain fully editable, selectable, snappable and printable.

## Further Notes

The justification for this feature is not that the Live 3D Viewport misses its latency budgets — it does not. It is that compute currently spent on objects the designer never intended to see in 3D becomes available, and that Surroundings can be static high-fidelity content in a way editable home geometry cannot. Home geometry is deliberately built as movable runtime meshes without Nanite or mesh distance fields precisely because it must stay editable; the Site does not and cannot change that for on-site geometry. The fidelity gain lives entirely in the Surroundings.

Two pieces of groundwork are larger than they appear. Dashed strokes are not currently rendered by the desktop plan painter at all, and there is no rectangle creation or editing mode in the plan tools. Both are prerequisites for the plan half of this feature rather than incidental details.

The relevant ADRs are 0004 (Off-Site exclusion, the containment rule, and the extension of the photo and video promise made in ADR-0001), 0005 (first-class Site storage and the accepted Sweet Home 3D round-trip loss), and 0006 (masking rather than scaling Surroundings, and the flat-inner-region authoring constraint).
