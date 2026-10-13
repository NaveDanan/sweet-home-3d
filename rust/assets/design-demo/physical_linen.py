"""Bind CC0 linen technical maps at their measured physical size.

This demo-only postprocessor preserves OBJ positions, normals, face winding,
and every unselected material. Home dimensions are the authored reference
fixture dimensions, not a generic rule for imported user furniture. UVs are
box projected in the same author axes as the Blender builders, after applying
the per-axis model normalization used by the production furniture importer.
"""
from pathlib import Path
import hashlib
import json
import math
import struct
import zlib

TILE_METRES = (0.2707081392676629, 0.27129998803138733)
NORMAL_FILE = "rough-linen-nor-gl-2k.png"
ROUGHNESS_FILE = "rough-linen-rough-2k.png"
WHITE_FILE = "bedroom-linen-neutral-white.png"
VENDOR_SHA256 = {
    NORMAL_FILE: "1de2d1e782a54340b9a047a78382c1a0218cc1933bdffb331d6ed5fa2164e932",
    ROUGHNESS_FILE: "2f6e4b19ab8c26bca1ad88748185ea5e72e1fde292f3b5eccd956bb9aecabc1f",
}
# Width, depth, height in the actual reference Home; OBJ is X, height Y, depth Z.
MODEL_SPECS = {
    "upholstered_bed": ((220., 201., 133.), frozenset({
        "original_ivory_fabric", "white_bed_linen", "quilted_ivory_duvet", "chocolate_woven_throw"})),
    "bedroom_bench": ((205., 45., 45.), frozenset({"original_ivory_fabric"})),
    "bedside_upholstered_wing": ((90., 16.2, 110.), frozenset({"detail_ivory_linen"})),
    "curtain_tan_opaque": ((80., 9.12, 280.), frozenset({"original_taupe_fabric"})),
    "curtain_white_sheer": ((55., 9.12, 280.), frozenset({"bedroom_white_sheer"})),
    "bedroom_linen_wall": ((495.9, 4., 330.), frozenset({"bedroom_wall_linen"})),
    "bedroom_linen_sliding_door": ((130., 24., 270.), frozenset({"bedroom_wall_linen"})),
    "woven_headboard": ((400., 12., 280.), frozenset({"detail_ivory_linen"})),
}
MARKER_PREFIX = "# sh3d physical linen v1: "


def write_neutral_white_tile(directory):
    """A unit sRGB map preserves white_bed_linen's existing linear Kd exactly."""
    def chunk(kind, payload):
        return (struct.pack(">I", len(payload)) + kind + payload
                + struct.pack(">I", zlib.crc32(kind + payload)))
    data = b"\x89PNG\r\n\x1a\n"
    data += chunk(b"IHDR", struct.pack(">IIBBBBB", 4, 4, 8, 2, 0, 0, 0))
    data += chunk(b"sRGB", b"\0")
    data += chunk(b"IDAT", zlib.compress((b"\0" + b"\xff" * 12) * 4, 9))
    data += chunk(b"IEND", b"")
    path = Path(directory) / WHITE_FILE
    path.write_bytes(data)
    return hashlib.sha256(data).hexdigest()


def _spec(model_name, home_dimensions_cm, materials):
    if model_name not in MODEL_SPECS and (home_dimensions_cm is None or materials is None):
        return None
    defaults = MODEL_SPECS.get(model_name)
    dims = tuple(home_dimensions_cm if home_dimensions_cm is not None else defaults[0])
    selected = frozenset(materials if materials is not None else defaults[1])
    if len(dims) != 3 or any(not math.isfinite(value) or value <= 0 for value in dims):
        raise ValueError("Physical linen requires finite positive Home dimensions")
    return dims, selected


def bind_physical_linen(mtl_path, model_name, materials=None):
    """Replace only selected normal/roughness maps; retain authored albedo/Kd/Ke."""
    defaults = MODEL_SPECS.get(model_name)
    if defaults is None and materials is None:
        return {"materials": []}
    selected = frozenset(materials if materials is not None else defaults[1])
    path = Path(mtl_path)
    text = path.read_text()
    blocks = text.split("newmtl ")
    touched = []
    for index, block in enumerate(blocks[1:], 1):
        lines = block.splitlines()
        if not lines or lines[0] not in selected:
            continue
        name = lines[0]
        # Keep all nontechnical lines, including the source Kd and albedo.
        lines = [line for line in lines if not line.startswith(("map_Bump ", "map_bump ", "bump ", "map_Pr "))]
        while lines and not lines[-1].strip():
            lines.pop()
        if name == "white_bed_linen" and not any(line.startswith("map_Kd ") for line in lines):
            lines.append(f"map_Kd textures/{WHITE_FILE}")
        lines.extend((f"map_Bump textures/{NORMAL_FILE}", f"map_Pr textures/{ROUGHNESS_FILE}"))
        blocks[index] = "\n".join(lines).rstrip() + "\n\n"
        touched.append(name)
    output = "newmtl ".join(blocks)
    if output != text:
        path.write_text(output)
    return {"materials": touched, "normal_map": NORMAL_FILE, "roughness_map": ROUGHNESS_FILE}


def calibrate_physical_linen_uv(obj_path, model_name, home_dimensions_cm=None, materials=None):
    """Append material-scoped physical UVs, leaving all v/vn records untouched.

    A neutral OBJ uses (author X, author Z, -author Y). Its full bounds are
    normalized by the importer, then scaled to the Home width/depth/height.
    Applying that exact anisotropic scale before projection keeps the vendor's
    27.0708 x 27.1300 cm tile size after normalization. Old UVs remain intact
    for unselected materials; selected faces change only their vt references.
    """
    spec = _spec(model_name, home_dimensions_cm, materials)
    if spec is None:
        return {"changed_faces": 0, "appended_uv_records": 0}
    dims, selected = spec
    marker = MARKER_PREFIX + json.dumps({"home_cm": dims, "materials": sorted(selected),
                                        "tile_m": TILE_METRES}, sort_keys=True, separators=(",", ":"))
    path = Path(obj_path)
    text = path.read_text()
    if marker in text:
        return {"changed_faces": 0, "appended_uv_records": 0, "already_calibrated": True}
    if MARKER_PREFIX in text:
        raise ValueError("Physical linen dimensions changed; re-export the original OBJ before recalibration")
    lines = text.splitlines()
    positions = [tuple(map(float, line.split()[1:4])) for line in lines if line.startswith("v ")]
    if not positions:
        raise ValueError("Physical linen requires source positions")
    # Convert OBJ positions back to Blender author X/Y/Z.
    authored = [(p[0], -p[2], p[1]) for p in positions]
    minimum = [min(p[axis] for p in authored) for axis in range(3)]
    span = [max(p[axis] for p in authored) - minimum[axis] for axis in range(3)]
    if any(value <= 0 or not math.isfinite(value) for value in span):
        raise ValueError("Physical linen requires nonzero finite source bounds")
    scale = [dims[axis] / (span[axis] * 100) for axis in range(3)]
    physical = [tuple((p[axis] - minimum[axis]) * scale[axis] for axis in range(3)) for p in authored]
    old_uv_count = sum(line.startswith("vt ") for line in lines)
    new_uvs, indices = [], {}
    current, changed = "", 0
    for line_index, line in enumerate(lines):
        if line.startswith("usemtl "):
            current = line.split(maxsplit=1)[1]
        if not line.startswith("f ") or current not in selected:
            continue
        corners = [corner.split("/") for corner in line.split()[1:]]
        if len(corners) != 3 or any(len(c) != 3 or not all(c) or any(int(i) <= 0 for i in c) for c in corners):
            raise ValueError("Physical linen requires triangulated complete positive absolute OBJ indices")
        ids = [int(corner[0]) - 1 for corner in corners]
        if any(index >= len(authored) for index in ids):
            raise ValueError("Physical linen encountered an invalid vertex reference")
        a = tuple(authored[ids[1]][i] - authored[ids[0]][i] for i in range(3))
        b = tuple(authored[ids[2]][i] - authored[ids[0]][i] for i in range(3))
        normal = (a[1]*b[2]-a[2]*b[1], a[2]*b[0]-a[0]*b[2], a[0]*b[1]-a[1]*b[0])
        axis = max(range(3), key=lambda i: abs(normal[i]))
        axes = ((1, 2), (0, 2), (0, 1))[axis]
        replacement = []
        for corner, vertex in zip(corners, ids):
            key = vertex, axes
            if key not in indices:
                indices[key] = old_uv_count + len(new_uvs) + 1
                uv = (physical[vertex][axes[0]] / TILE_METRES[0], physical[vertex][axes[1]] / TILE_METRES[1])
                new_uvs.append("vt " + " ".join(format(value, ".9g") for value in uv))
            replacement.append(f"{corner[0]}/{indices[key]}/{corner[2]}")
        lines[line_index] = "f " + " ".join(replacement)
        changed += 1
    if not changed:
        return {"changed_faces": 0, "appended_uv_records": 0}
    first_face = next(i for i, line in enumerate(lines) if line.startswith("f "))
    lines[first_face:first_face] = [marker, *new_uvs]
    path.write_text("\n".join(lines) + "\n")
    return {"changed_faces": changed, "appended_uv_records": len(new_uvs),
            "source_to_home_scale_xyz": scale, "home_dimensions_cm": dims,
            "tile_dimensions_cm": [value * 100 for value in TILE_METRES]}


def apply_physical_linen(model_directory, model_name, home_dimensions_cm=None, materials=None):
    directory = Path(model_directory)
    uv = calibrate_physical_linen_uv(directory / f"{model_name}.obj", model_name,
                                     home_dimensions_cm, materials)
    binding = bind_physical_linen(directory / f"{model_name}.mtl", model_name, materials)
    return {"uv": uv, "binding": binding}
