# 09: Coalesce updates and enforce convergence

**What to build:** Keep the Live 3D Viewport focused on the newest Home Model state, bound temporary mixed generations, and expose when the viewport has fully converged.

**Blocked by:** 05: Migrate furniture state and highlighting; 06: Update affected architecture without a Full Scene Rebuild; 07: Mutate materials and cached textures in place; 08: Update lights and environment independently.

**Status:** resolved

- [x] Every Scene Update and acknowledgement carries an ordered Model Generation and the relevant stable identities.
- [x] Pending work for a superseded generation is cancelled when possible or discarded before publication or application.
- [x] The last complete affected object remains visible until its replacement is ready; partial mesh payloads are never displayed.
- [x] Unreal may acknowledge independently applied Scene Objects and reports every identity still lagging behind the desired generation.
- [x] A mixed-generation viewport remains in an explicit non-converged state and is diagnosed if it lasts longer than 250 ms during active interaction.
- [x] The viewport reports convergence only when every required Scene Object, Visual Asset, light, environment resource, and camera state matches the newest requested generation.
- [x] Repeated recovery requests are idempotent and a missed base generation triggers one complete-snapshot response rather than a retry loop.
- [x] Workflow tests cover rapid furniture movement, continuous structural edits, stale completion, missed generations, and eventual convergence.

## Answer

The desktop now owns one generation-aware policy for required Scene Objects, Visual Assets, lights, environment resources, and camera state. It ignores acknowledgements from superseded generations, exposes exact lagging identities, keeps mixed generations non-converged, and applies the ADR's 100 ms State Update and 250 ms Geometry Update diagnostics. Continuous interaction does not restart an already-pending generation's deadline, and an overdue generation publishes a one-shot diagnostic containing its lagging identities. Existing atomic staging keeps the previous complete object visible until a replacement transaction commits, while the recovery gate remains idempotent.

The public fake-peer workflows cover coalesced camera and furniture changes, structural updates, stale completions, missed bases, reconnects, and eventual convergence. The same policy gates adaptive quality and renderer handoff, so neither can treat a partially current scene as ready.
