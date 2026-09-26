# Mask Surroundings at the Site Boundary

Surroundings are fixed-size shipped content selected on `HomeEnvironment`, and the Site Boundary carves a hole in them rather than resizing them to fit the plot. Scaling a 360-degree environment visibly distorts it and destroys the realism it exists to provide, so the content stays pristine and the boundary only masks it.

## Consequences

Presets must be authored flat across their inner region. Otherwise a preset with terrain elevation would leave a cliff edge where the plot meets the Surroundings. This is a content constraint rather than a code one, and it is preferable to conforming the plot to the terrain height, which would leave the user's floor slab at an unpredictable elevation and undermine every measurement in the app.

The masked hole is filled by the Site's own ground colour, texture, and plan background image: `HomeEnvironment`'s ground settings apply inside the boundary, and the preset owns everything beyond it.

Because the preset lives on `HomeEnvironment` rather than on the Site, a home with no Site still shows a default preset, unmasked. Surroundings are therefore useful before a Site is ever defined, and no existing home is made worse by this feature. Shipped presets are exempt from the Asset Licence Manifest and Asset Licence Review of ADR-0003, which exist to stop users unknowingly redistributing third-party content; routing our own cleared content through that flow would train users to click through it.
