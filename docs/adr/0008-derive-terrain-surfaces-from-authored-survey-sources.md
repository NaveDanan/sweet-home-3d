# Derive terrain surfaces from authored survey sources

A home's Site may own a Terrain Model. The Home Model stores only what the user authored or imported: survey points, contours, breaklines, elevation regions, steps, the survey datum, the raw import files, and Proposed grading controls. Surfaces, meshes, contours, sections and volumes are derived on demand by `sh3d-terrain`, one shared evaluation that every presentation and drawing uses. Existing terrain is a constrained Delaunay TIN built with `spade`; Proposed terrain equals Existing outside the union of enabled grade limits and is re-triangulated inside it from the limit boundary (tied to Existing) and the grading controls. Existing survey points inside a grade limit are re-graded, which is why limits should hug the work.

## Considered Options

`spade` is pure Rust under MIT/Apache-2.0, already in the dependency tree through `geo`, uses robust predicates, and builds deterministic constrained triangulations whose conflicts can be reported (`try_bulk_load_cdt`) instead of panicking. A raster height field was rejected because it cannot hold exact planes, breaklines or two elevations at one plan position. Natural-neighbour interpolation was deferred: it ignores breaklines, so smoothness would come at the price of moving hard constraints.

A vertical step or retaining condition is a narrow strip with no ground, whose two edges carry the high and low elevations. No plan coordinate ever has two heights and no triangle can bridge the step back into a ramp. Retaining walls own that strip together with their physical body, so disabling or deleting a wall removes both.

## Consequences

Contradictory inputs (two heights at one position, crossing contours at different elevations, overlapping exact grades) are reported with their objects and location and produce no surface; callers present the last valid result as stale. Results never depend on the order controls were added. Elevations are `f64` centimetres relative to the building reference zero, the same zero as Level elevations, and the datum records the absolute elevation of that zero, so relabelling the datum and physically moving terrain are different operations. Terrain is suspended, not deleted, while a home has no Site.
