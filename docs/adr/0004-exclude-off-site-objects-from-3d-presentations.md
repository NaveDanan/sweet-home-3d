# Exclude Off-Site Objects from 3D Presentations

A Site Boundary divides the Home Model into the Site and its Surroundings, and Off-Site objects are omitted from every 3D presentation — the Live 3D Viewport, the wgpu fallback, and photo and video output — while remaining fully editable in the plan. An object is on-site if any part of its true geometry falls inside the boundary, tested after a cheap bounding-box reject, with furniture groups treated as all-in or all-out; lights are excluded on the same terms as everything else, so an Off-Site lamp casts no light into the home.

## Considered Options

Clipping straddling geometry at the boundary is the visually correct answer and was rejected as far more expensive: it means cutting wall and room geometry against a rotated rectangle for a case users rarely create deliberately. Excluding an object as soon as any part crosses the line was rejected as hostile, because nudging a wall a centimetre would make it vanish.

## Consequences

This extends the promise in ADR-0001 that photo and video output are left unchanged. The reasoning is that "what I see is what I export" is worth more than that promise: an Off-Site building reappearing in a rendered photo would read as a bug.

The wgpu fallback applies the same filter, so the two renderers always agree on which objects exist. It does not present Surroundings; environment fidelity is allowed to differ between renderers, but the object set is not.
