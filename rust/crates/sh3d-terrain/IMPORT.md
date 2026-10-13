# Survey import

`sh3d_terrain::import` previews CSV/XYZ point files and a bounded ASCII DXF
subset. `detect_format` and `detect_settings` provide initial UI choices;
`preview` returns a lossless `SurveyImportRecord`, newly identified
`TerrainSource`, statistics, layer choices, and located issues. `reimport`
rebuilds from the record. `simplify_contour` applies reversible
Douglas-Peucker simplification; the record always retains the original text.

## Units and coordinates

`ImportSettings.units` is authoritative. It describes every coordinate in the
file **and the numeric `SurveyDatum.survey_origin` for that import**. Preview
copies the datum, changes only its `survey_units`, and sends every raw X/Y/Z
through `SurveyDatum::survey_to_model`. To import equivalent metre and
centimetre datasets, scale both file coordinates and any non-zero datum origin.
Raw statistics remain in file units; model plan coordinates and elevations are
centimetres.

## CSV and XYZ

Comma, semicolon, tab, and whitespace-separated data are supported, with an
optional header and explicit X/Y/Z/code mapping. `swap_xy` handles files that
list northing first. Blank lines and lines beginning with `#` or `//` are
ignored. Decimal comma is supported only with the semicolon delimiter.
Excluded codes are compared case-insensitively.

Exact duplicate points produce a warning and only the first is imported.
Coincident points with different elevations are both retained and produce an
error with their IDs, source lines, and location.

## DXF subset

Only ASCII DXF is accepted. In the `ENTITIES` section the importer supports:

- `POINT` as a survey point;
- `LINE`, `LWPOLYLINE`, and `POLYLINE`/`VERTEX`/`SEQEND`;
- 2D and flag-8 3D polylines (polyface/polygon meshes are unsupported);
- `3DFACE` vertices as survey points.

Constant-elevation linework assigned the Contours role becomes a `Contour`.
Varying linework on a contour layer becomes a `Breakline` with a warning.
Breaklines, reference linework, and survey-boundary reference linework follow
their layer roles. Settings override case-insensitively matched layer names;
otherwise name heuristics choose a role. Unsupported entity types are grouped
into one warning per type with count and layers. `$INSUNITS` supplies a
detected default; a disagreement with explicit settings is reported and the
settings win.

Binary DXF, sources over `MAX_SURVEY_SOURCE_BYTES`, and more than 2,000,000
records/entities are rejected. Malformed records are reported rather than
silently dropped. If no imported geometry contributes bounds, all bounds are
reported as zero.
