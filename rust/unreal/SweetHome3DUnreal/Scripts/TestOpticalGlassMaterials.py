"""Inspect the saved optical parents inside UnrealEditor-Cmd after bootstrap."""
import unreal


for suffix, two_sided in (("", False), ("TwoSided", True)):
    material = unreal.load_asset(f"/Game/Materials/M_SH3D_ThinTranslucent{suffix}")
    assert material, f"Missing optical parent {suffix}"
    assert material.get_editor_property("blend_mode") == unreal.BlendMode.BLEND_TRANSLUCENT
    assert material.get_editor_property("shading_model") == unreal.MaterialShadingModel.MSM_THIN_TRANSLUCENT
    assert material.get_editor_property("two_sided") == two_sided
    assert material.get_editor_property("translucency_lighting_mode") == unreal.TranslucencyLightingMode.TLM_SURFACE_PER_PIXEL_LIGHTING
    assert not material.get_editor_property("cast_ray_traced_shadows")
    coating = unreal.MaterialEditingLibrary.get_material_property_input_node(
        material, unreal.MaterialProperty.MP_OPACITY
    )
    assert isinstance(coating, unreal.MaterialExpressionConstant)
    assert coating.get_editor_property("r") == 0.0, "Glass must not add a diffuse paint layer"
    assert "Opacity" in [str(name) for name in unreal.MaterialEditingLibrary.get_scalar_parameter_names(material)]

for name in ("Translucent", "TranslucentTwoSided"):
    material = unreal.load_asset(f"/Game/Materials/M_SH3D_{name}")
    assert material.get_editor_property("shading_model") == unreal.MaterialShadingModel.MSM_DEFAULT_LIT
    coating = unreal.MaterialEditingLibrary.get_material_property_input_node(
        material, unreal.MaterialProperty.MP_OPACITY
    )
    assert isinstance(coating, unreal.MaterialExpressionMultiply), "Generic alpha surfaces must retain authored coverage"

print("SH3D_OPTICAL_GLASS_MATERIALS_OK")
unreal.SystemLibrary.quit_editor()
