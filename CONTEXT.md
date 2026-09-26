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
The unchanging shipped environment presented beyond a Site Boundary, chosen by the user from a set of alternatives.
_Avoid_: Backdrop, environment, background, scenery, skybox

**Off-Site**:
Describing a Home Model object lying entirely beyond the Site Boundary, and therefore absent from every 3D presentation of the home while remaining fully editable in the plan.
_Avoid_: Outside, external, excluded, hidden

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
