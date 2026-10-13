# Sweet Home 3D

Sweet Home 3D models an editable home and presents synchronized plan and 3D views of it.

## Language

**Home Model**:
The authoritative editable description of a home, including its structure, furnishings, materials, environment, and cameras.
_Avoid_: Unreal scene, render model

**Site**:
The land parcel a home occupies. A home may have no Site, in which case nothing divides it from its Surroundings.
_Avoid_: Property, plot, lot, parcel, premises

**Site Boundary**:
The rotatable rectangle that delimits a Site, dividing the Home Model into the Site and its Surroundings at every Level.
_Avoid_: Property line, perimeter, fence, site rectangle

**Surroundings**:
The environment presented beyond a Site Boundary, chosen from shipped alternatives or explicitly authored as separate visual resources. It is independent of the home's structure and furnishings.
_Avoid_: Backdrop, environment, background, scenery, skybox

**Off-Site**:
Describing a Home Model object lying entirely beyond the Site Boundary, and therefore absent from every 3D presentation of the home while remaining fully editable in the plan.
_Avoid_: Outside, external, excluded, hidden

**Terrain Model**:
The authored ground of a Site: survey sources, the Survey Datum, and grading controls. Suspended, not deleted, while the home has no Site.
_Avoid_: Landscape, heightmap, terrain mesh

**Survey Datum**:
The named vertical datum, the absolute elevation of the building reference zero, and the reversible transform from survey coordinates to plan coordinates.
_Avoid_: Origin, offset

**Terrain Placement**:
An object's chosen relationship to its building Level or the ground, including its height above that reference. Ground-following walls remain vertical, floors share the ground's slope, and furniture stays upright with its elevation measured from its Level.
_Avoid_: Terrain attachment, automatic levelling

**Existing Terrain**:
The surveyed or explicitly authored baseline ground. Grading never overwrites it; a survey correction is a deliberate edit.
_Avoid_: Original ground, natural grade

**Proposed Terrain**:
Existing Terrain plus the enabled grading controls. Without grading controls it equals Existing Terrain.
_Avoid_: Finished grade, new terrain

**Grade Limit**:
A closed region within which grading may change the ground. Outside every Grade Limit, Proposed and Existing Terrain agree.
_Avoid_: Disturbance boundary, work area

**Contour**:
A horizontal curve at one constant elevation. A line with varying elevation is a Breakline.
_Avoid_: Level line, isoline

**Breakline**:
A line with elevations that constrains how ground is triangulated, marking an abrupt change of slope. It does not by itself make a vertical step.
_Avoid_: Ridge line, crease

**Terrain Step**:
A vertical discontinuity in ground with distinct high-side and low-side elevations, kept apart by a narrow strip without ground.
_Avoid_: Cliff, drop

**Retaining Wall**:
A modeled wall that retains a difference in ground elevation, with its own top and base profiles and an associated Terrain Step. It never encloses rooms or joins home walls, and it is not furniture.
_Avoid_: Garden wall, wall (alone)

**Drawing Set**:
The saved collection of drawing views and sheets from which coordinated technical drawings are regenerated.
_Avoid_: Print layout, page setup

**Drawing View**:
A saved plan, elevation, section or profile definition with its scale-independent settings; its linework is always regenerated from the Home Model.
_Avoid_: Screenshot, viewport (alone)

**Sheet**:
One page of a Drawing Set, holding independently scaled viewports of Drawing Views and a title block.
_Avoid_: Page, layout

**Live 3D Viewport**:
The primary interactive 3D presentation synchronized from the Home Model. It may fall back to a lower-fidelity presentation without changing ownership of the Home Model.
_Avoid_: Unreal editor, offline render

**Scene Update**:
A synchronized change that brings the Live 3D Viewport into agreement with a newer Home Model state.
_Avoid_: Rerender

**State Update**:
A Scene Update that changes camera, transform, visibility, selection, already-loaded material parameters, one light, or an environment setting without replacing geometry.
_Avoid_: Simple rerender

**Geometry Update**:
A Scene Update that adds, removes, or replaces affected geometry or loads a previously unavailable visual asset.
_Avoid_: Full Scene Rebuild

**Model Generation**:
A complete, ordered state of the Home Model against which Scene Updates and viewport convergence are measured.
_Avoid_: Frame, render revision

**Converged Viewport**:
A Live 3D Viewport whose synchronized resources all represent the latest requested Model Generation.
_Avoid_: Finished render

**Scene Object**:
The stable Live 3D Viewport counterpart of one identifiable Home Model object, with independently updateable state and visual resources.
_Avoid_: Actor, mesh group

**Visual Asset**:
Reusable geometry or texture content that Scene Objects may share without sharing their editable state.
_Avoid_: Scene Object, model instance

**Furniture Catalog**:
The persistent collection of furniture available to add to a Home Model.
_Avoid_: Furniture Gallery, furniture list

**Textures Catalog**:
The persistent collection of surface textures available to apply in a Home Model.
_Avoid_: Texture List, texture gallery

**Asset Provenance**:
The recorded source and licence information associated with an imported Visual Asset.
_Avoid_: Download note

**Asset Licence Manifest**:
The list of imported Visual Assets embedded in a portable home together with their available Asset Provenance and review state.
_Avoid_: Credits file

**Asset Licence Review**:
The user decision flow for opening source links and accepting or declining imported Visual Assets before sharing or first use on another computer.
_Avoid_: Terms popup

**Full Scene Rebuild**:
Replacement of all synchronized scene resources rather than only the resources affected by a Scene Update.
_Avoid_: Refresh, rerender

**Interactive Quality**:
The temporary Live 3D Viewport quality state used during continuous interaction, with a minimum internal height of 720 pixels.
_Avoid_: Low quality, draft render

**Settled Quality**:
The hardware ray-traced Live 3D Viewport quality state restored after interaction stops.
_Avoid_: Path tracing, offline quality

**Cinematic Capture**:
A single still the Live 3D Viewport renders on request at an exact camera, size, lens and render policy, path traced and denoised where the GPU allows, used to produce photos and video frames.
_Avoid_: Screenshot, print capture, offline render

**Capture Tile**:
One padded, off-center Cinematic Capture covering part of a photo too large for the GPU's tile budget, stitched with its neighbours at a locked exposure.
_Avoid_: Chunk, slice

**Viewer Stall**:
The state in which the Live 3D Viewport's heartbeat has gone stale but its process is alive, in practice while compiling ray tracing pipelines for a first Cinematic Capture; the host waits it out and reports it rather than treating the viewer as gone.
_Avoid_: Timeout, hang, crash

**Renderer Fallback Reason**:
The sentence the photo and video dialogs show when a render did not use the Live 3D Viewport, naming the renderer actually used and why (viewer not running, still loading, packaged without the capture protocol, or a lens it cannot render).
_Avoid_: Error, warning
