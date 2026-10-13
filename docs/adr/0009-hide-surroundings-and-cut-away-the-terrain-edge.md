# Hide Surroundings and cut away the terrain edge

Updated 2026-10-06: elevation sketches retain the chosen Surroundings by default, as requested after native testing. The elevation tab offers an explicit visibility checkbox. Opening an older sketch restores Surroundings that the old default hid. The boundary mismatch remains visible; neither the authored ground nor the shipped scenery is warped.

ADR-0006 assumed a flat Site meeting the flat inner region of fixed Surroundings. Sloped terrain breaks that assumption, and conforming either side to the other is not acceptable: warping the surveyed surface would falsify measurements, and warping or rescaling Surroundings destroys the realism they exist for. While terrain is presented, the chosen Surroundings remain visible unless the user explicitly hides them. The terrain edge is closed with a vertical cutaway skirt, like a site model on a table. The Site still owns its ground: inside its coverage the terrain replaces the flat ground, and only no-data areas keep flat ground.

## Considered Options

A decorative transition band blending terrain into Surroundings was rejected for now. It would have to be separate geometry excluded from measurements and drawings, and it still could not promise a seamless join with arbitrary shipped scenery. Users may show Surroundings again; the mismatch at the boundary is then visible rather than hidden.

## Consequences

The Live 3D Viewport receives terrain, skirt and retaining walls as Site-owned Scene Objects through the same `site:` route as ground, and the viewer suppresses its own built-in ground plane and terrain when the host reports presented terrain. Off-Site classification (ADR-0004) is unchanged by terrain. Homes without terrain look exactly as before.
