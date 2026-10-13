"""Build joined CC0 foliage meshes without rendering or modifying the source.

Run after fetch_vegetation.py:
  blender --background --disable-autoexec --python build_vegetation.py

The native OBJ is Z-up in centimetres. The full tree is rooted at Z=0; the
optional canopy contains branches and individual leaves, centred on its bounds
for the existing native canopy HISM. Material roles are explicit in manifest.json.
"""
from __future__ import annotations

import argparse
import hashlib
import json
import math
import shutil
import sys
from pathlib import Path

import bmesh
import bpy
from mathutils import Matrix, Vector

ROOT = Path(__file__).resolve().parents[3]
ASSET_ROOT = Path(__file__).resolve().parent / "vegetation"


def bounds(mesh: bpy.types.Mesh) -> dict:
    return {
        "min": [min(vertex.co[axis] for vertex in mesh.vertices) * 100 for axis in range(3)],
        "max": [max(vertex.co[axis] for vertex in mesh.vertices) * 100 for axis in range(3)],
    }


def save_data_png(source: Path, destination: Path) -> None:
    image = bpy.data.images.load(str(source), check_existing=False)
    image.colorspace_settings.name = "Non-Color"
    converted = bpy.data.images.new(destination.stem, width=image.size[0], height=image.size[1], alpha=False)
    converted.colorspace_settings.name = "Non-Color"
    converted.pixels.foreach_set(image.pixels[:])
    converted.filepath_raw = str(destination)
    converted.file_format = "PNG"
    converted.save()
    bpy.data.images.remove(converted)
    bpy.data.images.remove(image)


def compact_obj_records(data: str) -> str:
    """Share coincident position records while retaining UV/normal indices.

    Reverse leaf faces need opposite normals, not a second identical position
    array. This keeps the portable text asset below the usual 100MiB Git limit
    without simplifying a leaf or changing the exported numeric precision.
    """
    positions = []
    remap = [0]
    unique = {}
    other = []
    bad_normals = set()
    normal_count = 0
    for line in data.splitlines():
        if line.startswith("v "):
            if line not in unique:
                unique[line] = len(positions)+1
                positions.append(line)
            remap.append(unique[line])
        else:
            other.append(line)
            if line.startswith("vn "):
                normal_count += 1
                if sum(float(value)**2 for value in line.split()[1:]) < 0.01:
                    bad_normals.add(normal_count)
    result = []
    repaired_normals = []
    for line in other:
        if line.startswith("f "):
            corners = []
            split_corners = []
            for corner in line.split()[1:]:
                fields = corner.split("/")
                fields[0] = str(remap[int(fields[0])])
                split_corners.append(fields)
            if any(len(fields)>2 and int(fields[2]) in bad_normals for fields in split_corners):
                points = [tuple(map(float,positions[int(fields[0])-1].split()[1:])) for fields in split_corners]
                edge1 = [points[1][axis]-points[0][axis] for axis in range(3)]
                edge2 = [points[2][axis]-points[0][axis] for axis in range(3)]
                cross = [edge1[1]*edge2[2]-edge1[2]*edge2[1],
                         edge1[2]*edge2[0]-edge1[0]*edge2[2],
                         edge1[0]*edge2[1]-edge1[1]*edge2[0]]
                length = math.sqrt(sum(value*value for value in cross))
                if length == 0:
                    continue
                repaired_normals.append("vn "+" ".join(f"{value/length:.9g}" for value in cross))
                replacement = str(normal_count+len(repaired_normals))
                for fields in split_corners:
                    if len(fields)>2 and int(fields[2]) in bad_normals:
                        fields[2] = replacement
            corners = ["/".join(fields) for fields in split_corners]
            line = "f "+" ".join(corners)
        elif line.startswith("l "):
            # The source includes a few loose edges outside its surface mesh.
            # Their references are kept valid; they do not alter leaf normals.
            line = "l "+" ".join(str(remap[int(index)]) for index in line.split()[1:])
        result.append(line)
    first_face = next((index for index,line in enumerate(result) if line.startswith("f ")),len(result))
    result[first_face:first_face] = repaired_normals
    header_count = next((index for index,line in enumerate(result) if not line.startswith(("#","mtllib"))),len(result))
    return "\n".join(result[:header_count]+positions+result[header_count:])+"\n"


def export_mesh(obj: bpy.types.Object, destination: Path, native: bool = True) -> dict:
    bpy.ops.object.select_all(action="DESELECT")
    obj.hide_set(False)
    obj.select_set(True)
    bpy.context.view_layer.objects.active = obj
    bpy.ops.wm.obj_export(
        filepath=str(destination), export_selected_objects=True,
        forward_axis="Y" if native else "NEGATIVE_Z",
        up_axis="Z" if native else "Y", global_scale=100.0 if native else 1.0,
        export_triangulated_mesh=True, export_materials=True,
        export_uv=True, export_normals=True, export_object_groups=False,
        export_material_groups=False, apply_modifiers=True,
    )
    # Geometry remains one OBJ object. Stable material names allow the importer
    # to assign each role by name instead of assuming section ordering.
    data = compact_obj_records(destination.read_text(encoding="utf-8"))
    data = "\n".join(line for line in data.splitlines() if not line.startswith("mtllib "))+"\n"
    data = f"mtllib {destination.stem}.mtl\n" + data
    destination.write_text(data, encoding="utf-8", newline="\n")
    obj.data.calc_loop_triangles()
    mesh_bounds = bounds(obj.data)
    output_min = [float("inf")]*3
    output_max = [float("-inf")]*3
    for line in data.splitlines():
        if line.startswith("v "):
            for axis, value in enumerate(map(float,line.split()[1:])):
                output_min[axis] = min(output_min[axis],value)
                output_max[axis] = max(output_max[axis],value)
    model_bounds = {"min":output_min,"max":output_max}
    material_names = sorted({line.split(maxsplit=1)[1] for line in data.splitlines() if line.startswith("usemtl ")})
    if not material_names or not any(name.endswith("_leaves") for name in material_names):
        raise ValueError("OBJ export lost leaf material groups")
    if native and any(abs(model_bounds[edge][axis]-mesh_bounds[edge][axis])>0.001
                      for edge in ("min","max") for axis in range(3)):
        raise ValueError("Native axis conversion changed the advertised rooted bounds")
    return {
        "file": destination.name, "object_count": data.count("\no "),
        "triangles": data.count("\nf "), "source_triangles": len(obj.data.loop_triangles),
        "vertices": data.count("\nv "),
        "bounds_cm": mesh_bounds,
        "dimensions_cm": [mesh_bounds["max"][axis] - mesh_bounds["min"][axis] for axis in range(3)],
        "materials": material_names,
        "units": "centimetres" if native else "metres", "up_axis": "Z" if native else "Y",
        "bounds_model_units": model_bounds,
        "home_piece_size_cm": None if native else {
            "width": (output_max[0]-output_min[0])*100,
            "height": (output_max[1]-output_min[1])*100,
            "depth": (output_max[2]-output_min[2])*100},
        "sha256": hashlib.sha256(destination.read_bytes()).hexdigest(),
    }


def write_materials(destination: Path, materials: list[dict]) -> None:
    lines = []
    for material in materials:
        lines.extend([
            f"newmtl {material['name']}", "Kd 1 1 1", "Ks 0.04 0.04 0.04",
            "d 1", "illum 2", f"map_Kd textures/{material['base_color']}",
            f"map_Bump textures/{material['normal_gl']}", f"map_Pr textures/{material['roughness']}",
        ])
        if material.get("opacity_mask"):
            lines.append(f"map_d textures/{material['opacity_mask']}")
        lines.append("")
    destination.write_text("\n".join(lines), encoding="utf-8")


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("--asset", default="tree_small_02")
    parser.add_argument("--lod", type=int, default=1)
    parser.add_argument("--resolution", default="1k")
    parser.add_argument("--portable-quality", choices=["full","balanced"],default="full")
    parser.add_argument("--output", type=Path, default=ASSET_ROOT)
    args = parser.parse_args(sys.argv[sys.argv.index("--") + 1:] if "--" in sys.argv else [])
    cache = ROOT / ".scratch/design-demo-parity/vegetation-source" / args.asset
    source = cache / f"{args.asset}_{args.resolution}.blend"
    sources = json.loads((cache / "sources.json").read_text())
    bpy.ops.wm.open_mainfile(filepath=str(source))
    source_obj = bpy.data.objects[f"{args.asset}_LOD{args.lod}"]
    output = args.output
    textures = output / "textures"
    textures.mkdir(parents=True, exist_ok=True)
    for image in (cache / "textures").iterdir():
        if image.suffix.lower() == ".exr":
            save_data_png(image, textures / f"{image.stem}.png")
        else:
            shutil.copy2(image, textures / image.name)
    prefix = args.asset
    resolution = args.resolution
    materials = [
        {"name": f"{prefix}_branches", "role": "branches", "blend_mode": "opaque", "two_sided": False,
         "base_color": f"{prefix}_branch_diff_{resolution}.png",
         "normal_gl": f"{prefix}_branch_nor_gl_{resolution}.png",
         "roughness": f"{prefix}_branch_rough_{resolution}.png"},
        {"name": f"{prefix}_leaves", "role": "leaves", "blend_mode": "masked", "two_sided": True,
         "shading_model": "two_sided_foliage", "opacity_mask_clip": 0.333,
         "base_color": f"{prefix}_leaves_diff_{resolution}.png",
         "normal_gl": f"{prefix}_leaves_nor_gl_{resolution}.png",
         "roughness": f"{prefix}_leaves_rough_{resolution}.png",
         "opacity_mask": f"{prefix}_leaves_alpha_{resolution}.png"},
        {"name": f"{prefix}_trunk", "role": "trunk", "blend_mode": "opaque", "two_sided": False,
         "base_color": f"{prefix}_diff_{resolution}.jpg",
         "normal_gl": f"{prefix}_nor_gl_{resolution}.png",
         "roughness": f"{prefix}_rough_{resolution}.png"},
    ]
    tree = source_obj.copy()
    tree.data = source_obj.data.copy()
    tree.name = f"SH3D_{prefix}_Tree"
    bpy.context.scene.collection.objects.link(tree)
    tree.matrix_world = Matrix.Identity(4)
    source_bounds = bounds(tree.data)
    root_offset_m = source_bounds["min"][2] / 100
    tree.data.transform(Matrix.Translation(Vector((0,0,-root_offset_m))))
    full_record = export_mesh(tree, output / f"{prefix}_native.obj")
    write_materials(output / f"{prefix}_native.mtl", materials)

    canopy = tree.copy()
    canopy.data = tree.data.copy()
    canopy.name = f"SH3D_{prefix}_Canopy"
    bpy.context.scene.collection.objects.link(canopy)
    mesh_edit = bmesh.new()
    mesh_edit.from_mesh(canopy.data)
    trunk_index = next(index for index, material in enumerate(canopy.data.materials) if material.name.endswith("_trunk"))
    bmesh.ops.delete(mesh_edit, geom=[face for face in mesh_edit.faces if face.material_index == trunk_index], context="FACES")
    mesh_edit.to_mesh(canopy.data)
    mesh_edit.free()
    canopy_bounds = bounds(canopy.data)
    center_cm = [(canopy_bounds["min"][axis]+canopy_bounds["max"][axis])/2 for axis in range(3)]
    canopy.data.transform(Matrix.Translation(Vector([-value/100 for value in center_cm])))
    canopy_record = export_mesh(canopy, output / f"{prefix}_canopy_native.obj")
    canopy_record["offset_from_root_cm"] = center_cm
    write_materials(output / f"{prefix}_canopy_native.mtl", materials)

    portable = tree.copy()
    portable.data = tree.data.copy()
    portable.name = f"SH3D_{prefix}_Portable"
    bpy.context.scene.collection.objects.link(portable)
    tree_bounds = bounds(portable.data)
    portable.data.transform(Matrix.Translation(Vector([
        -(tree_bounds["min"][0]+tree_bounds["max"][0])/200,
        -(tree_bounds["min"][1]+tree_bounds["max"][1])/200,0])))
    # The OBJ furniture loader has no per-material two-sided flag. Opposite
    # leaf faces retain silhouettes from both viewing directions, while native
    # foliage uses the two-sided material and the smaller original mesh.
    mesh_edit = bmesh.new()
    mesh_edit.from_mesh(portable.data)
    leaf_index = next(index for index, material in enumerate(portable.data.materials) if material.name.endswith("_leaves"))
    simplification = None
    if args.portable_quality == "balanced":
        # Preserve every silhouette/boundary edge and UV seam. Dissolve only
        # interior edges of near-coplanar leaf surfaces; trunks remain intact.
        interior_edges = [edge for edge in mesh_edit.edges if len(edge.link_faces) == 2
                          and all(face.material_index == leaf_index for face in edge.link_faces)]
        bmesh.ops.dissolve_limit(mesh_edit, angle_limit=math.radians(2.0),
                                use_dissolve_boundaries=False, edges=interior_edges,
                                verts=[], delimit={"MATERIAL","UV","NORMAL"})
        simplification = "Interior leaf edges only; <=2deg planar dissolve; silhouette boundaries and UV/normal seams retained"
    duplicates = bmesh.ops.duplicate(mesh_edit, geom=[face for face in mesh_edit.faces if face.material_index == leaf_index])
    bmesh.ops.reverse_faces(mesh_edit, faces=[item for item in duplicates["geom"] if isinstance(item,bmesh.types.BMFace)])
    mesh_edit.to_mesh(portable.data)
    mesh_edit.free()
    portable_name = f"{prefix}_portable" + ("_balanced" if args.portable_quality == "balanced" else "")
    portable_record = export_mesh(portable,output / f"{portable_name}.obj",native=False)
    portable_record["leaf_reverse_faces"] = True
    portable_record["leaf_simplification"] = simplification
    if any(abs(portable_record["dimensions_cm"][axis]-full_record["dimensions_cm"][axis]) > 0.01 for axis in range(3)):
        raise ValueError("Portable leaf optimization changed the tree silhouette bounds")
    portable_materials = [dict(material) for material in materials]
    for material in portable_materials:
        if material["role"] == "leaves":
            material["base_color"] = f"{prefix}_leaves_diff_masked_{resolution}.png"
            material.pop("opacity_mask")
    write_materials(output / f"{portable_name}.mtl",portable_materials)
    # Actual bounds/UV/material data are validated, rather than asserting only a
    # file was written. A single sphere or lost-alpha export fails this manifest.
    if full_record["object_count"] != 1 or full_record["triangles"] < 100_000:
        raise ValueError("Vegetation export lost its joined individual-leaf geometry")
    if not tree.data.uv_layers or canopy_record["triangles"] < 100_000:
        raise ValueError("Vegetation export lost UVs or the leaf canopy")
    manifest = {
        "asset": args.asset, "source_lod": args.lod, "license": "CC0-1.0",
        "authors": sources["authors"], "asset_page": sources["asset_page"],
        "license_page": sources["license_page"], "units": "centimetres", "up_axis": "Z",
        "native_material_normals": "OpenGL; import with flip_green_channel=true for Unreal",
        "wind": "none; static individual-leaf geometry supports cached RT and Nanite",
        "source_files": sources["files"], "materials": materials,
        "portable_materials": portable_materials,
        "meshes": {"tree": full_record, "canopy": canopy_record, "portable": portable_record},
    }
    (output / "manifest.json").write_text(json.dumps(manifest,indent=2)+"\n",encoding="utf-8")
    (output / f"manifest-portable-{args.portable_quality}.json").write_text(json.dumps(manifest,indent=2)+"\n",encoding="utf-8")
    print("VEGETATION_BUILD", json.dumps({key: {"triangles": record["triangles"], "bounds_cm": record["bounds_cm"]}
          for key, record in manifest["meshes"].items()}))


if __name__ == "__main__":
    main()
