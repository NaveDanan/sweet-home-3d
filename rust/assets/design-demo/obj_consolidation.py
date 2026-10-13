"""Consolidate exported OBJ object/material sections without changing surfaces.

Blender's mesh join can recompute evaluated/custom corner normals. Keeping the
exporter's existing positions, UVs, normals, and triangle records avoids that
appearance change while reducing the runtime model to one shape per material.
"""
from collections import OrderedDict
from pathlib import Path


def consolidate_obj(path, name):
    path = Path(path)
    declarations = []
    header = []
    material_faces = OrderedDict()
    material = None
    smoothing = "s off"
    counts = {"v": 0, "vt": 0, "vn": 0}
    for line in path.read_bytes().decode("utf-8").splitlines():
        parts = line.split()
        if not parts:
            continue
        kind = parts[0]
        if kind in counts:
            counts[kind] += 1
            declarations.append(line)
        elif kind == "f":
            # Blender's exporter emits absolute indices. Face order may move
            # only when those records retain their original index meaning.
            for corner in parts[1:]:
                indices = corner.split("/")
                for index, key in zip(indices, ("v", "vt", "vn")):
                    if index and not 0 < int(index) <= counts[key]:
                        raise ValueError(f"Cannot consolidate relative/invalid OBJ index: {corner}")
            material_faces.setdefault(material, []).append((smoothing, line))
        elif kind == "usemtl":
            material = " ".join(parts[1:])
        elif kind == "s":
            smoothing = line
        elif kind == "mtllib" or kind.startswith("#"):
            header.append(line)
        elif kind in {"o", "g"}:
            continue
        else:
            raise ValueError(f"Unsupported OBJ record while consolidating: {kind}")
    output = header + [f"o {name}"] + declarations
    for material, faces in material_faces.items():
        if material is not None:
            output.append(f"usemtl {material}")
        active_smoothing = None
        for smoothing, face in faces:
            if smoothing != active_smoothing:
                output.append(smoothing)
                active_smoothing = smoothing
            output.append(face)
    # Blender writes LF records on every host; avoid Windows text translation.
    path.write_bytes(("\n".join(output)+"\n").encode("utf-8"))
    return len(material_faces)
