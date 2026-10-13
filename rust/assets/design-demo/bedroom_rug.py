"""Bedroom-only pile maps with the vendor's measured physical repeat.

The reference Home normalizes the authored rug to 309 x 374 x 1 cm. Keep
that normalization in the UV calculation; a single texture across the whole
rug made the earlier analytic yarn appear as a centimetre-scale grid.
Positions, normals, winding and the untextured bound edge stay unchanged.
"""
from pathlib import Path
import json
import math


HOME_CM = (309.0, 374.0, 1.0)
TILE_METRES = (0.2732870444699951, 0.27149999141693115)
MATERIAL = "ivory_rug"
ALBEDO = "bedroom-ivory-pile-base-v15.png"
NORMAL = "polar-fleece-nor-gl-2k.png"
ROUGHNESS = "polar-fleece-rough-2k.png"
MARKER_PREFIX = "# sh3d bedroom pile v1: "


def apply_bedroom_rug(model_directory, model_name):
    if model_name != "ivory_rug":
        return None
    directory = Path(model_directory)
    for filename in (ALBEDO, NORMAL, ROUGHNESS):
        if not (directory / "textures" / filename).is_file():
            raise FileNotFoundError(f"Missing bedroom pile resource: {filename}")
    uv = _physical_uv(directory / f"{model_name}.obj")
    _material(directory / f"{model_name}.mtl")
    return {"home_dimensions_cm": HOME_CM,
            "tile_dimensions_cm": [100 * value for value in TILE_METRES],
            "normal_convention": "OpenGL; converted once by native importer",
            "albedo": ALBEDO, "normal": NORMAL, "roughness": ROUGHNESS,
            "uv": uv}


def _physical_uv(path):
    marker = MARKER_PREFIX + json.dumps({"home_cm": HOME_CM,
        "tile_m": TILE_METRES}, sort_keys=True, separators=(",", ":"))
    original = path.read_text()
    if marker in original:
        return {"already_calibrated": True}
    if MARKER_PREFIX in original:
        raise ValueError("Re-export the rug before changing its physical dimensions")
    lines = original.splitlines()
    # OBJ X/Y/Z = author X/Z/-Y, as in the reference furniture exporter.
    authored = [(p[0], -p[2], p[1]) for line in lines if line.startswith("v ")
                for p in [tuple(map(float, line.split()[1:4]))]]
    if not authored or any(not math.isfinite(v) for p in authored for v in p):
        raise ValueError("Pile mapping requires finite model positions")
    minimum = [min(p[i] for p in authored) for i in range(3)]
    span = [max(p[i] for p in authored) - minimum[i] for i in range(3)]
    if any(v <= 0 for v in span):
        raise ValueError("Pile mapping requires nonzero model bounds")
    scale = [HOME_CM[i] / (100 * span[i]) for i in range(3)]
    physical = [tuple((p[i] - minimum[i]) * scale[i] for i in range(3))
                for p in authored]
    old_count = sum(line.startswith("vt ") for line in lines)
    uv_lines, indices, selected = [], {}, ""
    changed = 0
    for line_index, line in enumerate(lines):
        if line.startswith("usemtl "):
            selected = line.split(maxsplit=1)[1]
        if not line.startswith("f ") or selected != MATERIAL:
            continue
        corners = [corner.split("/") for corner in line.split()[1:]]
        if len(corners) != 3 or any(len(c) != 3 or not all(c) or
                                  any(int(v) <= 0 for v in c) for c in corners):
            raise ValueError("Pile mapping requires triangulated complete OBJ indices")
        ids = [int(c[0]) - 1 for c in corners]
        if any(i >= len(authored) for i in ids):
            raise ValueError("Pile mapping found an invalid position reference")
        a = tuple(authored[ids[1]][i] - authored[ids[0]][i] for i in range(3))
        b = tuple(authored[ids[2]][i] - authored[ids[0]][i] for i in range(3))
        normal = (a[1]*b[2]-a[2]*b[1], a[2]*b[0]-a[0]*b[2],
                  a[0]*b[1]-a[1]*b[0])
        axis = max(range(3), key=lambda i: abs(normal[i]))
        axes = ((1, 2), (0, 2), (0, 1))[axis]
        replacement = []
        for corner, vertex in zip(corners, ids):
            key = vertex, axes
            if key not in indices:
                indices[key] = old_count + len(uv_lines) + 1
                uv = [physical[vertex][axes[i]] / TILE_METRES[i] for i in range(2)]
                uv_lines.append("vt " + " ".join(format(v, ".9g") for v in uv))
            replacement.append(f"{corner[0]}/{indices[key]}/{corner[2]}")
        lines[line_index] = "f " + " ".join(replacement)
        changed += 1
    if changed == 0:
        raise ValueError("The bedroom rug material was not found")
    first_face = next(i for i, line in enumerate(lines) if line.startswith("f "))
    lines[first_face:first_face] = [marker, *uv_lines]
    path.write_text("\n".join(lines) + "\n")
    return {"changed_faces": changed, "new_uv_records": len(uv_lines),
            "source_to_home_scale_xyz": scale}


def _material(path):
    blocks = path.read_text().split("newmtl ")
    found = False
    for index, block in enumerate(blocks[1:], 1):
        lines = block.splitlines()
        if not lines or lines[0] != MATERIAL:
            continue
        found = True
        prefixes = ("Kd ", "map_Kd ", "map_Bump ", "map_bump ", "bump ", "map_Pr ")
        lines = [line for line in lines if not line.startswith(prefixes)]
        while lines and not lines[-1].strip():
            lines.pop()
        lines += ["Kd 1.0 1.0 1.0", f"map_Kd textures/{ALBEDO}",
                  f"map_Bump textures/{NORMAL}", f"map_Pr textures/{ROUGHNESS}"]
        blocks[index] = "\n".join(lines) + "\n\n"
    if not found:
        raise ValueError("The bedroom rug material was not found")
    path.write_text("newmtl ".join(blocks))
