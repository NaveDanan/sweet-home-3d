"""Inspect saved shader parents, not only the Python graph construction code."""
import unreal

for suffix in ("Opaque", "OpaqueTwoSided", "Masked", "MaskedTwoSided",
               "Translucent", "TranslucentTwoSided", "ThinTranslucent",
               "ThinTranslucentTwoSided", "Terrain", "Rock", "Canopy", "Bark"):
    material = unreal.load_asset(f"/Game/Materials/M_SH3D_{suffix}")
    assert material, f"Missing emissive parent {suffix}"
    blend = unreal.MaterialEditingLibrary.get_material_property_input_node(
        material, unreal.MaterialProperty.MP_EMISSIVE_COLOR
    )
    assert isinstance(blend, unreal.MaterialExpressionLinearInterpolate), suffix
    fallback, product, enabled = unreal.MaterialEditingLibrary.get_inputs_for_material_expression(material, blend)
    assert isinstance(fallback, unreal.MaterialExpressionVectorParameter), suffix
    assert str(fallback.get_editor_property("parameter_name")) == "EmissiveColor"
    color = fallback.get_editor_property("default_value")
    assert (color.r, color.g, color.b) == (0.0, 0.0, 0.0), suffix
    assert isinstance(product, unreal.MaterialExpressionMultiply), f"{suffix} drops authored radiance when a map is present"
    sample, radiance = unreal.MaterialEditingLibrary.get_inputs_for_material_expression(material, product)
    assert isinstance(sample, unreal.MaterialExpressionTextureSampleParameter2D), suffix
    assert str(sample.get_editor_property("parameter_name")) == "EmissiveTexture"
    assert isinstance(radiance, unreal.MaterialExpressionVectorParameter), suffix
    assert str(radiance.get_editor_property("parameter_name")) == "EmissiveTextureMultiplier"
    gain = radiance.get_editor_property("default_value")
    assert (gain.r, gain.g, gain.b) == (1.0, 1.0, 1.0), f"{suffix} changes legacy map-only emission"
    assert isinstance(enabled, unreal.MaterialExpressionScalarParameter), suffix
    assert str(enabled.get_editor_property("parameter_name")) == "UseEmissiveTexture"
    assert enabled.get_editor_property("default_value") == 0.0, suffix

print("SH3D_EMISSIVE_MATERIALS_OK parents=12")
unreal.SystemLibrary.quit_editor()
