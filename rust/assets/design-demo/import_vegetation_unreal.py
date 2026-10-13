"""Import the authored tree as a cached native Nanite asset in the UE editor.

The shared bootstrap may call create_reference_vegetation() after loading this
module. This script does not modify the map, Actor, or environment placements.
"""
from __future__ import annotations

import json
from pathlib import Path

import unreal

DESTINATION = "/Game/Environment/ReferenceVegetation"
MESH_NAME = "SM_SH3D_NaniteBroadleafTree"


def import_asset(filename: Path, name: str):
    task = unreal.AssetImportTask()
    task.set_editor_property("filename", str(filename))
    task.set_editor_property("destination_path", DESTINATION)
    task.set_editor_property("destination_name", name)
    task.set_editor_property("automated", True)
    task.set_editor_property("replace_existing", True)
    task.set_editor_property("save", True)
    unreal.AssetToolsHelpers.get_asset_tools().import_asset_tasks([task])
    result = unreal.load_asset(f"{DESTINATION}/{name}")
    if not result:
        raise RuntimeError(f"Reference vegetation import failed: {filename}")
    return result


def import_texture(source: Path, role: str):
    texture = import_asset(source, f"T_SH3D_{source.stem}")
    if not isinstance(texture, unreal.Texture2D):
        raise RuntimeError(f"Expected Texture2D: {source}")
    texture.set_editor_property("srgb", role == "base_color")
    if role == "normal_gl":
        texture.set_editor_property("compression_settings", unreal.TextureCompressionSettings.TC_NORMALMAP)
        texture.set_editor_property("flip_green_channel", True)
    elif role in ("roughness", "opacity_mask"):
        texture.set_editor_property("compression_settings", unreal.TextureCompressionSettings.TC_MASKS)
    unreal.EditorAssetLibrary.save_loaded_asset(texture)
    return texture


def create_material(source: Path, specification: dict):
    name = f"M_SH3D_Broadleaf_{specification['role'].capitalize()}"
    path = f"{DESTINATION}/{name}"
    material = unreal.load_asset(path)
    if not material:
        material = unreal.AssetToolsHelpers.get_asset_tools().create_asset(
            name, DESTINATION, unreal.Material, unreal.MaterialFactoryNew())
    unreal.MaterialEditingLibrary.delete_all_material_expressions(material)
    leaves = specification["role"] == "leaves"
    material.set_editor_property("blend_mode", unreal.BlendMode.BLEND_MASKED if leaves else unreal.BlendMode.BLEND_OPAQUE)
    material.set_editor_property("two_sided", leaves)
    material.set_editor_property("cast_ray_traced_shadows", True)
    if leaves:
        material.set_editor_property("opacity_mask_clip_value", specification["opacity_mask_clip"])
        material.set_editor_property("shading_model", unreal.MaterialShadingModel.MSM_TWO_SIDED_FOLIAGE)
    unreal.MaterialEditingLibrary.set_base_material_usage(
        material, unreal.MaterialUsage.MATUSAGE_INSTANCED_STATIC_MESHES)
    unreal.MaterialEditingLibrary.set_base_material_usage(
        material, unreal.MaterialUsage.MATUSAGE_NANITE)
    bindings = {
        "base_color": (unreal.MaterialProperty.MP_BASE_COLOR,"RGB"),
        "normal_gl": (unreal.MaterialProperty.MP_NORMAL,"RGB"),
        "roughness": (unreal.MaterialProperty.MP_ROUGHNESS,"R"),
        "opacity_mask": (unreal.MaterialProperty.MP_OPACITY_MASK,"R"),
    }
    for index, (role, (property_name, channel)) in enumerate(bindings.items()):
        if role not in specification:
            continue
        texture = import_texture(source / "textures" / specification[role], role)
        sample = unreal.MaterialEditingLibrary.create_material_expression(
            material, unreal.MaterialExpressionTextureSample, -450, index*190)
        sample.set_editor_property("texture", texture)
        sample.set_editor_property("sampler_type", {
            "base_color": unreal.MaterialSamplerType.SAMPLERTYPE_COLOR,
            "normal_gl": unreal.MaterialSamplerType.SAMPLERTYPE_NORMAL,
            "roughness": unreal.MaterialSamplerType.SAMPLERTYPE_MASKS,
            "opacity_mask": unreal.MaterialSamplerType.SAMPLERTYPE_MASKS,
        }[role])
        if not unreal.MaterialEditingLibrary.connect_material_property(sample,channel,property_name):
            raise RuntimeError(f"Cannot connect {name} {role} to {property_name}")
        if leaves and role == "base_color":
            if not unreal.MaterialEditingLibrary.connect_material_property(sample,"RGB",unreal.MaterialProperty.MP_SUBSURFACE_COLOR):
                raise RuntimeError(f"Cannot connect leaf subsurface color: {name}")
    unreal.MaterialEditingLibrary.recompile_material(material)
    unreal.EditorAssetLibrary.save_loaded_asset(material)
    return material


def write_import_report(mesh, manifest, materials, destination, lumen_card_count):
    """Measure the finished native asset, including actual material inputs."""
    bounds = mesh.get_bounds()
    dimensions = [2.0*getattr(bounds.box_extent, axis) for axis in ("x","y","z")]
    expected = manifest["meshes"]["tree"]["dimensions_cm"]
    if any(abs(actual-target) > 0.1 for actual,target in zip(dimensions,expected)):
        raise RuntimeError(f"Native OBJ axis/scale changed tree bounds: {dimensions}, expected {expected}")
    fallback_triangles = mesh.get_num_triangles(0)
    nanite_triangles = mesh.get_num_nanite_triangles()
    source_triangles = manifest["meshes"]["tree"]["triangles"]
    if min(fallback_triangles,nanite_triangles) < 0.9*source_triangles:
        raise RuntimeError(f"Native import lost substantial leaf geometry: source={source_triangles}, "
                           f"fallback={fallback_triangles}, Nanite={nanite_triangles}")
    settings = unreal.get_editor_subsystem(unreal.StaticMeshEditorSubsystem).get_nanite_settings(mesh)
    report = {
        "asset": mesh.get_path_name(),
        "source_asset": manifest["asset_page"],
        "license": manifest["license"],
        "dimensions_cm": dimensions,
        "source_triangles": source_triangles,
        "fallback_triangles": fallback_triangles,
        "nanite_triangles": nanite_triangles,
        "sections": mesh.get_num_sections(0),
        "lumen_surface_cache_cards": lumen_card_count,
        "nanite": {property_name: str(settings.get_editor_property(property_name)) for property_name in (
            "enabled","shape_preservation","keep_percent_triangles","fallback_target",
            "fallback_percent_triangles","fallback_relative_error")},
        "materials": [],
    }
    properties = {
        "base_color": unreal.MaterialProperty.MP_BASE_COLOR,
        "normal_gl": unreal.MaterialProperty.MP_NORMAL,
        "roughness": unreal.MaterialProperty.MP_ROUGHNESS,
        "opacity_mask": unreal.MaterialProperty.MP_OPACITY_MASK,
    }
    for specification in manifest["materials"]:
        material = materials[specification["name"]]
        inputs = {}
        for role,property_name in properties.items():
            if role not in specification:
                continue
            node = unreal.MaterialEditingLibrary.get_material_property_input_node(material,property_name)
            if not isinstance(node,unreal.MaterialExpressionTextureSample):
                raise RuntimeError(f"Missing imported native tree PBR input: {specification['name']} {role}")
            texture = node.get_editor_property("texture")
            inputs[role] = {
                "texture": texture.get_path_name(),
                "output_channel": unreal.MaterialEditingLibrary.get_material_property_input_node_output_name(material,property_name),
                "sampler_type": str(node.get_editor_property("sampler_type")),
                "srgb": texture.get_editor_property("srgb"),
                "compression": str(texture.get_editor_property("compression_settings")),
                "flip_green_channel": texture.get_editor_property("flip_green_channel"),
            }
        report["materials"].append({
            "source_name": specification["name"], "asset": material.get_path_name(),
            "blend_mode": str(material.get_editor_property("blend_mode")),
            "two_sided": material.get_editor_property("two_sided"),
            "shading_model": str(material.get_editor_property("shading_model")),
            "used_with_nanite": material.get_editor_property("used_with_nanite"),
            "used_with_instanced_static_meshes": material.get_editor_property("used_with_instanced_static_meshes"),
            "inputs": inputs,
        })
    destination.parent.mkdir(parents=True,exist_ok=True)
    destination.write_text(json.dumps(report,indent=2),encoding="utf-8")
    unreal.log(f"Native tree import report: {destination}")


def create_reference_vegetation(source_dir=None, report_path=None):
    source = Path(source_dir) if source_dir else Path(__file__).resolve().parent / "vegetation"
    manifest = json.loads((source / "manifest.json").read_text())
    unreal.EditorAssetLibrary.make_directory(DESTINATION)
    mesh = import_asset(source / manifest["meshes"]["tree"]["file"],MESH_NAME)
    if not isinstance(mesh,unreal.StaticMesh):
        raise RuntimeError("Authored tree did not import as one StaticMesh")
    material_by_source_name = {specification["name"]: create_material(source,specification)
                               for specification in manifest["materials"]}
    slots = mesh.get_editor_property("static_materials")
    assigned = set()
    for index, slot in enumerate(slots):
        candidates = (str(slot.get_editor_property("imported_material_slot_name")),
                      str(slot.get_editor_property("material_slot_name")))
        source_name = next((name for name in candidates if name in material_by_source_name),None)
        if not source_name:
            raise RuntimeError(f"Unknown reference-tree material slot: {candidates}")
        mesh.set_material(index,material_by_source_name[source_name])
        assigned.add(source_name)
    if assigned != set(material_by_source_name):
        raise RuntimeError("Reference-tree import lost leaf, branch, or trunk section")
    subsystem = unreal.get_editor_subsystem(unreal.StaticMeshEditorSubsystem)
    settings = subsystem.get_nanite_settings(mesh)
    settings.set_editor_property("enabled",True)
    settings.set_editor_property("shape_preservation",unreal.NaniteShapePreservation.PRESERVE_AREA)
    settings.set_editor_property("keep_percent_triangles",1.0)
    # HISM instances share this static BLAS. Keep the full source geometry in
    # its ray-tracing fallback so individual leaves remain real occluders.
    settings.set_editor_property("fallback_target",unreal.NaniteFallbackTarget.PERCENT_TRIANGLES)
    settings.set_editor_property("fallback_percent_triangles",1.0)
    settings.set_editor_property("fallback_relative_error",0.0)
    subsystem.set_nanite_settings(mesh,settings,apply_changes=True)
    if not unreal.Sh3dBootstrapLibrary.finish_nanite_build(mesh):
        raise RuntimeError("Authored reference tree did not produce valid cooked Nanite data")
    # Mesh-card generation has its own queue, separate from Nanite compilation.
    # Finish and validate that queue before saving the final native tree asset.
    lumen_card_count = unreal.Sh3dBootstrapLibrary.finish_lumen_mesh_card_build(mesh)
    if lumen_card_count <= 0:
        raise RuntimeError("Authored reference tree did not produce Lumen surface-cache cards")
    unreal.EditorAssetLibrary.save_loaded_asset(mesh)
    destination = Path(report_path) if report_path else Path(unreal.Paths.project_saved_dir()) / "Sh3dBootstrap/reference-vegetation-import.json"
    write_import_report(mesh,manifest,material_by_source_name,destination,lumen_card_count)
    unreal.log(f"Authored CC0 tree imported: {DESTINATION}/{MESH_NAME}, {manifest['meshes']['tree']['triangles']} source triangles")
    return mesh


if __name__ == "__main__":
    create_reference_vegetation()
