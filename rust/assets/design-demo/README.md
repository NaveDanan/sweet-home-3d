# Design demo reference assets

Original, reproducible architectural furnishings for the separate Home Model
reconstructed from `rust/docs/design-demo.pdf`. These resources are a visual
iteration input. They do not establish a match to the reference renderings.

Run `fetch_textures.py` with Python, then run Blender in background mode with
`--python build_other.py`, `--python build.py`, and `--python build_details.py`
in that order. The first builder also creates the shared fabric and emission
maps used by the dining assets. Neutral OBJ/MTL output uses the existing model importer;
PBR material maps are included in the same multipart resource directory.
`asset-stats.json` records generated dimensions in centimetres. Geometry is
authored in metres with Z up and exported to the importer with Y up.

The meshes are original procedural geometry, including beveled stone, curved
upholstery, piping, crystal chains, louvered millwork, shelves and pleated fabric.
Scanned texture maps come from Poly Haven and ambientCG under CC0. `sources.json`
records source links and checksums. The original Calacatta Viola albedo was
generated for the project with the built-in image tool. Its matching technical
maps describe a smooth polished surface; `generated-sources.json` records their
provenance. It approximates the stone species, rather than reproducing the exact
slab veins in the PDF. The floor iteration uses an original generated ivory
stone albedo with analytic polished-surface maps prepared by `prepare_stone.py`.
The floor map uses neutral roughness 128 because Finish projection adjusts
roughness by 0.5 minus glossiness. The oak OBJ map uses absolute roughness 133,
matching its 0.52 material value. White maps would make these surfaces matte.
Upper bedroom, study and closet floors use the CC0 Herringbone Parquet maps.
Exact reference floor slabs, grout joints and wood grain remain under review.
Dining millwork uses the generated neutral washed-oak albedo, registered by
`prepare_oak.py`, with smooth veneer technical maps. Its grain runs vertically
in the cabinetry UVs. The other builders retain their original walnut maps.
The island's end returns leave its bronze drawer carcass exposed; its internal
stone dividers retain the full depth. These shapes remain inferred from views.

The builders group OBJ face records by material with `obj_consolidation.py`.
This reduces runtime draw sections while preserving evaluated positions,
normals and UVs. Blender mesh joining is avoided because it changes weighted
corner normals on beveled surfaces.

`build_other.py` supplies living, bedroom, study, wardrobe, bath
and courtyard assets. `other-asset-stats.json` records those bounds and known
visual differences. These meshes are original editable approximations of the
reference furniture types.

The PDF remains a reference source. Its renderings are never substituted for
interactive 3D output or used as scene-facing photographic panels.
