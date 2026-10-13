# 06: Update affected architecture without a Full Scene Rebuild

**What to build:** Make structural edits replace only affected wall, room, opening, and related architecture Scene Objects while unrelated parts of the home remain registered and visible.

**Blocked by:** 04: Move one furniture Scene Object without rebuilding geometry.

**Status:** resolved

- [x] Walls, rooms, floors, ceilings, baseboards, openings, and other generated architecture have stable Scene Object ownership and local geometry.
- [x] Adding, deleting, or modifying one structural object publishes Geometry Updates only for the complete affected set determined by Home Model dependencies.
- [x] Connected wall joins, adjacent room surfaces, and door or window openings update when their source edit requires them.
- [x] Ready affected objects may apply independently while every unrelated Scene Object, Visual Asset, light, and environment resource remains retained.
- [x] Removed architecture is deleted by stable identity without clearing the rest of the runtime scene.
- [x] The fake peer proves the changed and retained identities for representative wall, room, and opening edits.
- [x] The packaged viewer shows no routine Full Scene Rebuild during those edits.

## Answer

Generated wall and room output is now projected as stable, local Scene Objects.
Every wall-owned part—including sides, caps, baseboards, reveals, and opening
refill—and every room-owned floor, ceiling, and border follows its Home Model
identity. A complete projection is compared with the last usable generation,
so the derived mesh output itself determines the full affected set for joins,
openings, and overlapping room surfaces without a second dependency graph.

Geometry Updates carry only changed Visual Assets, object upserts, and stable
deletions. Unchanged furniture, architecture, mesh groups, lights, environment,
and cached assets remain registered. Hidden known architecture retains its
identity with visibility state, and canonical recovery preserves every retained
partition. Unreal builds replacements under a hidden staging root, validates
the entire transaction, then swaps or deletes only named components and
acknowledges after a render tick. Public fake-peer workflows cover isolated and
joined walls, room surfaces, an opening edit composed after furniture state,
and deletion; Unreal automation verifies atomic rejection, stable unrelated
resource counters, and zero routine Full Scene Rebuilds.
