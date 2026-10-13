"""Build only the sky volume material. Safe to run without rebuilding home assets."""
from pathlib import Path
import unreal


def create_cloud_material():
    path = "/Game/Materials/M_SH3D_CloudVolume"
    unreal.EditorAssetLibrary.make_directory("/Game/Materials")
    material = unreal.load_asset(path) if unreal.EditorAssetLibrary.does_asset_exist(path) else unreal.AssetToolsHelpers.get_asset_tools().create_asset(
        "M_SH3D_CloudVolume", "/Game/Materials", unreal.Material, unreal.MaterialFactoryNew())
    material.set_editor_property("blend_mode", unreal.BlendMode.BLEND_ADDITIVE)
    material.set_editor_property("material_domain", unreal.MaterialDomain.MD_VOLUME)
    unreal.MaterialEditingLibrary.set_base_material_usage(material, unreal.MaterialUsage.MATUSAGE_VOLUMETRIC_CLOUD)
    unreal.MaterialEditingLibrary.delete_all_material_expressions(material)
    lib = unreal.MaterialEditingLibrary

    def expression(cls, x, y):
        return lib.create_material_expression(material, cls, x, y)

    density = expression(unreal.MaterialExpressionCustom, 0, 0)
    density.set_editor_property("code", Path(__file__).with_name("cloud_density.hlsl").read_text(encoding="utf-8"))
    density.set_editor_property("output_type", unreal.CustomMaterialOutputType.CMOT_FLOAT1)
    inputs = []
    for name in ("WorldPosition", "Height", "WindOffsetKm", "Evolution", "Coverage", "Density"):
        pin = unreal.CustomInput()
        pin.set_editor_property("input_name", name)
        inputs.append(pin)
    density.set_editor_property("inputs", inputs)
    world = expression(unreal.MaterialExpressionWorldPosition, -600, -400)
    height = expression(unreal.MaterialExpressionCloudSampleAttribute, -600, -300)
    lib.connect_material_expressions(world, "", density, "WorldPosition")
    lib.connect_material_expressions(height, "NormAltitudeInLayer", density, "Height")
    offset = expression(unreal.MaterialExpressionVectorParameter, -600, -200)
    offset.set_editor_property("parameter_name", "WindOffsetKm")
    offset.set_editor_property("default_value", unreal.LinearColor(0, 0, 0, 0))
    lib.connect_material_expressions(offset, "", density, "WindOffsetKm")
    for index, (name, value) in enumerate((("Evolution", 0), ("Coverage", .42), ("Density", .7))):
        parameter = expression(unreal.MaterialExpressionScalarParameter, -600, index * 100)
        parameter.set_editor_property("parameter_name", name)
        parameter.set_editor_property("default_value", value)
        lib.connect_material_expressions(parameter, "", density, name)
    lib.connect_material_property(density, "", unreal.MaterialProperty.MP_SUBSURFACE_COLOR)
    albedo = expression(unreal.MaterialExpressionConstant3Vector, 0, 240)
    albedo.set_editor_property("constant", unreal.LinearColor(.97, .98, 1, 1))
    lib.connect_material_property(albedo, "", unreal.MaterialProperty.MP_BASE_COLOR)
    scattering = expression(unreal.MaterialExpressionVolumetricAdvancedMaterialOutput, 0, 500)
    scattering.set_editor_property("multi_scattering_approximation_octave_count", 2)
    scattering.set_editor_property("const_phase_g", .65)
    scattering.set_editor_property("const_phase_g2", -.2)
    scattering.set_editor_property("const_phase_blend", .2)
    scattering.set_editor_property("const_multi_scattering_contribution", .5)
    scattering.set_editor_property("const_multi_scattering_occlusion", .5)
    scattering.set_editor_property("ground_contribution", True)
    scattering.set_editor_property("gray_scale_material", True)
    scattering.set_editor_property("ray_march_volume_shadow", True)
    lib.recompile_material(material)
    unreal.EditorAssetLibrary.save_loaded_asset(material)
    unreal.log("SH3D_SKY_MATERIAL_READY " + path)
    return material


if __name__ == "__main__":
    create_cloud_material()
