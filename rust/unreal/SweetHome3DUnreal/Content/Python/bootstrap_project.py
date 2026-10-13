import unreal
import importlib.util
import math
import os
from pathlib import Path


def ensure_directory(path):
    if not unreal.EditorAssetLibrary.does_directory_exist(path):
        unreal.EditorAssetLibrary.make_directory(path)


def create_material_variant(
    name,
    blend_mode,
    two_sided,
    default_color=(0.72, 0.72, 0.72, 1.0),
    default_roughness=0.65,
    thin_translucent=False,
    ray_translucent_shadow=False,
    optical_surface=None,
    physical_normal_trial=False,
):
    if optical_surface not in (None, "thin", "solid"):
        raise ValueError("Unknown authored optical surface")
    if optical_surface is not None:
        if blend_mode != unreal.BlendMode.BLEND_TRANSLUCENT or ray_translucent_shadow:
            raise ValueError("Authored optics requires independent translucent camera transport")
        thin_translucent = optical_surface == "thin"
    material_path = f"/Game/Materials/{name}"
    ensure_directory("/Game/Materials")
    existing = unreal.EditorAssetLibrary.does_asset_exist(material_path)
    if existing:
        material = unreal.load_asset(material_path)
        if not material:
            raise RuntimeError(f"Unable to load existing material {material_path}")
    else:
        factory = unreal.MaterialFactoryNew()
        material = unreal.AssetToolsHelpers.get_asset_tools().create_asset(
            name, "/Game/Materials", unreal.Material, factory
        )
    material.set_editor_property("two_sided", two_sided)
    material.set_editor_property("blend_mode", blend_mode)
    material.set_editor_property(
        "shading_model",
        unreal.MaterialShadingModel.MSM_THIN_TRANSLUCENT
        if thin_translucent
        else unreal.MaterialShadingModel.MSM_DEFAULT_LIT,
    )
    if thin_translucent and blend_mode != unreal.BlendMode.BLEND_TRANSLUCENT:
        raise ValueError("Optical transmission requires a translucent material")
    if ray_translucent_shadow and (
        thin_translucent or blend_mode != unreal.BlendMode.BLEND_TRANSLUCENT
    ):
        raise ValueError("RT transmission-shadow control requires non-thin translucency")
    if name in ("M_SH3D_Canopy", "M_SH3D_Rock", "M_SH3D_Bark"):
        # These meshes are spawned as HISM components only at runtime. The
        # editor cannot discover their usage while cooking an empty viewer map.
        unreal.MaterialEditingLibrary.set_base_material_usage(
            material, unreal.MaterialUsage.MATUSAGE_INSTANCED_STATIC_MESHES
        )
    if name in ("M_SH3D_Terrain", "M_SH3D_Rock", "M_SH3D_Canopy"):
        # Runtime-created components cannot auto-enable material usage in -game.
        # Save the Nanite permutation before importing or assigning these meshes.
        unreal.MaterialEditingLibrary.set_base_material_usage(
            material, unreal.MaterialUsage.MATUSAGE_NANITE
        )
    if blend_mode == unreal.BlendMode.BLEND_MASKED:
        material.set_editor_property("opacity_mask_clip_value", 0.33)
    if blend_mode == unreal.BlendMode.BLEND_TRANSLUCENT:
        # Architectural glass needs surface lighting for useful Lumen front-layer
        # reflections, but it must not turn into an opaque blocker in the hardware
        # ray-traced shadow path. The runtime component also disables VSM/distance-
        # field shadow contribution for the same exported translucent section.
        material.set_editor_property(
            "translucency_lighting_mode",
            unreal.TranslucencyLightingMode.TLM_SURFACE_PER_PIXEL_LIGHTING,
        )
        material.set_editor_property("cast_ray_traced_shadows", ray_translucent_shadow)
        if optical_surface == "solid":
            material.set_editor_property(
                "refraction_method", unreal.RefractionMode.RM_INDEX_OF_REFRACTION
            )
    else:
        material.set_editor_property("cast_ray_traced_shadows", True)

    if existing:
        # The bootstrap is the canonical material graph. Rebuild existing assets
        # so newly introduced runtime parameters cannot be absent from an older
        # packaged viewer.
        unreal.MaterialEditingLibrary.delete_all_material_expressions(material)

    base_color = unreal.MaterialEditingLibrary.create_material_expression(
        material, unreal.MaterialExpressionVectorParameter, -620, -260
    )
    base_color.set_editor_property("parameter_name", "BaseColor")
    base_color.set_editor_property("default_value", unreal.LinearColor(*default_color))

    texture = unreal.MaterialEditingLibrary.create_material_expression(
        material, unreal.MaterialExpressionTextureSampleParameter2D, -620, -80
    )
    texture.set_editor_property("parameter_name", "BaseColorTexture")
    default_texture = unreal.load_asset("/Engine/EngineResources/WhiteSquareTexture")
    if not default_texture:
        raise RuntimeError("Unable to load Unreal's default white texture")
    texture.set_editor_property("texture", default_texture)

    use_texture = unreal.MaterialEditingLibrary.create_material_expression(
        material, unreal.MaterialExpressionScalarParameter, -620, 100
    )
    use_texture.set_editor_property("parameter_name", "UseBaseColorTexture")
    use_texture.set_editor_property("default_value", 0.0)

    blend = unreal.MaterialEditingLibrary.create_material_expression(
        material, unreal.MaterialExpressionLinearInterpolate, -310, -160
    )
    unreal.MaterialEditingLibrary.connect_material_expressions(base_color, "", blend, "A")
    unreal.MaterialEditingLibrary.connect_material_expressions(texture, "RGB", blend, "B")
    unreal.MaterialEditingLibrary.connect_material_expressions(use_texture, "", blend, "Alpha")
    unreal.MaterialEditingLibrary.connect_material_property(
        blend, "", unreal.MaterialProperty.MP_BASE_COLOR
    )

    def scalar_parameter(parameter_name, x, y, default):
        node = unreal.MaterialEditingLibrary.create_material_expression(
            material, unreal.MaterialExpressionScalarParameter, x, y
        )
        node.set_editor_property("parameter_name", parameter_name)
        node.set_editor_property("default_value", default)
        return node

    # Every surface sampler reads through this UV node so a height map can
    # shift the lookup per pixel (parallax). HeightScale * UseHeightTexture is
    # zero without a height map, which makes the node an identity.
    parallax_samplers = [texture]
    height_texture = unreal.MaterialEditingLibrary.create_material_expression(
        material, unreal.MaterialExpressionTextureSampleParameter2D, -1200, 1600
    )
    height_texture.set_editor_property("parameter_name", "HeightTexture")
    height_texture.set_editor_property("texture", default_texture)
    use_height = scalar_parameter("UseHeightTexture", -1200, 1720, 0.0)
    height_scale = scalar_parameter("HeightScale", -1200, 1800, 0.03)
    height_ratio = unreal.MaterialEditingLibrary.create_material_expression(
        material, unreal.MaterialExpressionMultiply, -980, 1740
    )
    unreal.MaterialEditingLibrary.connect_material_expressions(
        use_height, "", height_ratio, "A"
    )
    unreal.MaterialEditingLibrary.connect_material_expressions(
        height_scale, "", height_ratio, "B"
    )
    parallax_uv = unreal.MaterialEditingLibrary.create_material_expression(
        material, unreal.MaterialExpressionBumpOffset, -980, 1600
    )
    parallax_uv.set_editor_property("reference_plane", 0.5)
    unreal.MaterialEditingLibrary.connect_material_expressions(
        height_texture, "R", parallax_uv, "Height"
    )
    unreal.MaterialEditingLibrary.connect_material_expressions(
        height_ratio, "", parallax_uv, "HeightRatioInput"
    )

    def texture_parameter(parameter_name, x, y, default, sampler_type=None):
        node = unreal.MaterialEditingLibrary.create_material_expression(
            material, unreal.MaterialExpressionTextureSampleParameter2D, x, y
        )
        node.set_editor_property("parameter_name", parameter_name)
        node.set_editor_property("texture", default)
        if sampler_type is not None:
            node.set_editor_property("sampler_type", sampler_type)
        parallax_samplers.append(node)
        return node

    def switched_texture(parameter_name, fallback, output_name, x, y, sampled=None):
        texture_node = texture_parameter(parameter_name, x, y, default_texture)
        use_node = scalar_parameter(f"Use{parameter_name}", x, y + 105, 0.0)
        blend_node = unreal.MaterialEditingLibrary.create_material_expression(
            material, unreal.MaterialExpressionLinearInterpolate, x + 300, y + 25
        )
        unreal.MaterialEditingLibrary.connect_material_expressions(
            fallback, "", blend_node, "A"
        )
        unreal.MaterialEditingLibrary.connect_material_expressions(
            sampled or texture_node, output_name, blend_node, "B"
        )
        unreal.MaterialEditingLibrary.connect_material_expressions(
            use_node, "", blend_node, "Alpha"
        )
        return blend_node, texture_node

    roughness = scalar_parameter("Roughness", -760, 210, default_roughness)
    specular = scalar_parameter("Specular", -300, 460, 0.5)
    if optical_surface is not None:
        ior = scalar_parameter("IndexOfRefraction", -1100, 2070, 1.5)
        # Legacy specular controls remain unchanged. Explicit dielectric intent
        # derives F0 from Ni; Engine's legacy Specular input may clamp high IOR.
        dielectric_specular = unreal.MaterialEditingLibrary.create_material_expression(
            material, unreal.MaterialExpressionCustom, -800, 2070
        )
        dielectric_specular.set_editor_property(
            "code", "float f=(IOR-1.0)/(IOR+1.0); return f*f/0.08;"
        )
        dielectric_specular.set_editor_property(
            "output_type", unreal.CustomMaterialOutputType.CMOT_FLOAT1
        )
        ior_input = unreal.CustomInput()
        ior_input.set_editor_property("input_name", "IOR")
        dielectric_specular.set_editor_property("inputs", [ior_input])
        unreal.MaterialEditingLibrary.connect_material_expressions(
            ior, "", dielectric_specular, "IOR"
        )
        specular = dielectric_specular
        if optical_surface == "solid":
            unreal.MaterialEditingLibrary.connect_material_property(
                ior, "", unreal.MaterialProperty.MP_REFRACTION
            )
    metallic = scalar_parameter("Metallic", -760, 520, 0.0)
    packed = scalar_parameter("MetallicRoughnessPacked", -430, 650, 0.0)

    roughness_texture = texture_parameter(
        "RoughnessTexture", -760, 315, default_texture
    )
    roughness_channel = unreal.MaterialEditingLibrary.create_material_expression(
        material, unreal.MaterialExpressionLinearInterpolate, -430, 315
    )
    unreal.MaterialEditingLibrary.connect_material_expressions(
        roughness_texture, "R", roughness_channel, "A"
    )
    unreal.MaterialEditingLibrary.connect_material_expressions(
        roughness_texture, "G", roughness_channel, "B"
    )
    unreal.MaterialEditingLibrary.connect_material_expressions(
        packed, "", roughness_channel, "Alpha"
    )
    use_roughness = scalar_parameter("UseRoughnessTexture", -430, 420, 0.0)
    roughness_blend = unreal.MaterialEditingLibrary.create_material_expression(
        material, unreal.MaterialExpressionLinearInterpolate, -100, 280
    )
    unreal.MaterialEditingLibrary.connect_material_expressions(
        roughness, "", roughness_blend, "A"
    )
    unreal.MaterialEditingLibrary.connect_material_expressions(
        roughness_channel, "", roughness_blend, "B"
    )
    unreal.MaterialEditingLibrary.connect_material_expressions(
        use_roughness, "", roughness_blend, "Alpha"
    )
    unreal.MaterialEditingLibrary.connect_material_property(
        roughness_blend, "", unreal.MaterialProperty.MP_ROUGHNESS
    )

    metallic_texture = texture_parameter(
        "MetallicTexture", -760, 690, default_texture
    )
    metallic_channel = unreal.MaterialEditingLibrary.create_material_expression(
        material, unreal.MaterialExpressionLinearInterpolate, -430, 720
    )
    unreal.MaterialEditingLibrary.connect_material_expressions(
        metallic_texture, "R", metallic_channel, "A"
    )
    unreal.MaterialEditingLibrary.connect_material_expressions(
        metallic_texture, "B", metallic_channel, "B"
    )
    unreal.MaterialEditingLibrary.connect_material_expressions(
        packed, "", metallic_channel, "Alpha"
    )
    use_metallic = scalar_parameter("UseMetallicTexture", -430, 825, 0.0)
    metallic_blend = unreal.MaterialEditingLibrary.create_material_expression(
        material, unreal.MaterialExpressionLinearInterpolate, -100, 660
    )
    unreal.MaterialEditingLibrary.connect_material_expressions(
        metallic, "", metallic_blend, "A"
    )
    unreal.MaterialEditingLibrary.connect_material_expressions(
        metallic_channel, "", metallic_blend, "B"
    )
    unreal.MaterialEditingLibrary.connect_material_expressions(
        use_metallic, "", metallic_blend, "Alpha"
    )
    unreal.MaterialEditingLibrary.connect_material_property(
        metallic_blend, "", unreal.MaterialProperty.MP_METALLIC
    )
    unreal.MaterialEditingLibrary.connect_material_property(
        specular, "", unreal.MaterialProperty.MP_SPECULAR
    )

    normal_default = unreal.load_asset("/Engine/EngineMaterials/DefaultNormal")
    if not normal_default:
        raise RuntimeError("Unable to load Unreal's default normal texture")
    normal_texture = texture_parameter(
        "NormalTexture",
        -760,
        950,
        normal_default,
        unreal.MaterialSamplerType.SAMPLERTYPE_NORMAL,
    )
    use_normal = scalar_parameter("UseNormalTexture", -760, 1060, 0.0)
    flat_normal = unreal.MaterialEditingLibrary.create_material_expression(
        material, unreal.MaterialExpressionVectorParameter, -430, 950
    )
    flat_normal.set_editor_property("parameter_name", "FlatNormal")
    flat_normal.set_editor_property(
        "default_value", unreal.LinearColor(0.0, 0.0, 1.0, 1.0)
    )
    normal_blend = unreal.MaterialEditingLibrary.create_material_expression(
        material, unreal.MaterialExpressionLinearInterpolate, -100, 950
    )
    unreal.MaterialEditingLibrary.connect_material_expressions(
        flat_normal, "", normal_blend, "A"
    )
    unreal.MaterialEditingLibrary.connect_material_expressions(
        normal_texture, "RGB", normal_blend, "B"
    )
    unreal.MaterialEditingLibrary.connect_material_expressions(
        use_normal, "", normal_blend, "Alpha"
    )
    normal_output = normal_blend
    if physical_normal_trial:
        material.set_editor_property("used_with_instanced_static_meshes", True)
        adapter = unreal.MaterialEditingLibrary.create_material_expression(
            material, unreal.MaterialExpressionCustom, 400, 950
        )
        adapter.set_editor_property("code", Path(__file__).with_name("physical_normal_adapter.hlsl").read_text(encoding="utf-8"))
        adapter.set_editor_property("output_type", unreal.CustomMaterialOutputType.CMOT_FLOAT3)
        inputs = []
        for name in ("MapNormal", "RowX", "RowY", "RowZ"):
            pin = unreal.CustomInput()
            pin.set_editor_property("input_name", name)
            inputs.append(pin)
        adapter.set_editor_property("inputs", inputs)
        if not unreal.MaterialEditingLibrary.connect_material_expressions(normal_blend, "", adapter, "MapNormal"):
            raise RuntimeError("Unable to connect the sampled tangent-space normal")
        for axis, name in enumerate(("RowX", "RowY", "RowZ")):
            basis = unreal.MaterialEditingLibrary.create_material_expression(material, unreal.MaterialExpressionConstant3Vector, -1100, 2300+axis*180)
            value = [0.0, 0.0, 0.0, 0.0]
            value[axis] = 1.0
            basis.set_editor_property("constant", unreal.LinearColor(*value))
            transform = unreal.MaterialEditingLibrary.create_material_expression(material, unreal.MaterialExpressionTransform, -800, 2300+axis*180)
            transform.set_editor_property("transform_source_type", unreal.MaterialVectorCoordTransformSource.TRANSFORMSOURCE_INSTANCE)
            transform.set_editor_property("transform_type", unreal.MaterialVectorCoordTransform.TRANSFORM_WORLD)
            if not unreal.MaterialEditingLibrary.connect_material_expressions(basis, "", transform, ""):
                raise RuntimeError("Unable to connect full-scale Instance->World basis")
            if not unreal.MaterialEditingLibrary.connect_material_expressions(transform, "", adapter, name):
                raise RuntimeError("Unable to connect physical-normal basis row")
        normal_output = adapter
    normal_connected = unreal.MaterialEditingLibrary.connect_material_property(
        normal_output, "", unreal.MaterialProperty.MP_NORMAL
    )
    if physical_normal_trial and not normal_connected:
        raise RuntimeError("Unable to connect physical-normal output")

    occlusion = scalar_parameter("AmbientOcclusion", -760, 1180, 1.0)
    occlusion_blend, _ = switched_texture(
        "OcclusionTexture", occlusion, "R", -430, 1170
    )
    unreal.MaterialEditingLibrary.connect_material_property(
        occlusion_blend, "", unreal.MaterialProperty.MP_AMBIENT_OCCLUSION
    )

    emissive = unreal.MaterialEditingLibrary.create_material_expression(
        material, unreal.MaterialExpressionVectorParameter, -760, 1400
    )
    emissive.set_editor_property("parameter_name", "EmissiveColor")
    emissive.set_editor_property(
        "default_value", unreal.LinearColor(0.0, 0.0, 0.0, 1.0)
    )
    emissive_blend, emissive_texture = switched_texture(
        "EmissiveTexture", emissive, "RGB", -430, 1390
    )
    # Ke is authored linear radiance, including values above one. A texture
    # modulates that radiance; it must not replace the authored brightness.
    emissive_multiplier = unreal.MaterialEditingLibrary.create_material_expression(
        material, unreal.MaterialExpressionVectorParameter, -760, 1540
    )
    emissive_multiplier.set_editor_property("parameter_name", "EmissiveTextureMultiplier")
    emissive_multiplier.set_editor_property(
        "default_value", unreal.LinearColor(1.0, 1.0, 1.0, 1.0)
    )
    emissive_sample = unreal.MaterialEditingLibrary.create_material_expression(
        material, unreal.MaterialExpressionMultiply, -100, 1510
    )
    unreal.MaterialEditingLibrary.connect_material_expressions(
        emissive_texture, "RGB", emissive_sample, "A"
    )
    unreal.MaterialEditingLibrary.connect_material_expressions(
        emissive_multiplier, "RGB", emissive_sample, "B"
    )
    unreal.MaterialEditingLibrary.connect_material_expressions(
        emissive_sample, "", emissive_blend, "B"
    )
    unreal.MaterialEditingLibrary.connect_material_property(
        emissive_blend, "", unreal.MaterialProperty.MP_EMISSIVE_COLOR
    )

    if blend_mode != unreal.BlendMode.BLEND_OPAQUE:
        alpha_fallback = unreal.MaterialEditingLibrary.create_material_expression(
            material, unreal.MaterialExpressionConstant, -610, 520
        )
        alpha_fallback.set_editor_property("r", 1.0)
        texture_alpha = unreal.MaterialEditingLibrary.create_material_expression(
            material, unreal.MaterialExpressionLinearInterpolate, -390, 500
        )
        unreal.MaterialEditingLibrary.connect_material_expressions(
            alpha_fallback, "", texture_alpha, "A"
        )
        unreal.MaterialEditingLibrary.connect_material_expressions(
            texture, "A", texture_alpha, "B"
        )
        unreal.MaterialEditingLibrary.connect_material_expressions(
            use_texture, "", texture_alpha, "Alpha"
        )
        opacity = unreal.MaterialEditingLibrary.create_material_expression(
            material, unreal.MaterialExpressionScalarParameter, -390, 630
        )
        opacity.set_editor_property("parameter_name", "Opacity")
        opacity.set_editor_property("default_value", 1.0)
        combined_alpha = unreal.MaterialEditingLibrary.create_material_expression(
            material, unreal.MaterialExpressionMultiply, -170, 530
        )
        unreal.MaterialEditingLibrary.connect_material_expressions(
            texture_alpha, "", combined_alpha, "A"
        )
        unreal.MaterialEditingLibrary.connect_material_expressions(
            opacity, "", combined_alpha, "B"
        )
        alpha_property = (
            unreal.MaterialProperty.MP_OPACITY_MASK
            if blend_mode == unreal.BlendMode.BLEND_MASKED
            else unreal.MaterialProperty.MP_OPACITY
        )
        opacity_map_fallback = unreal.MaterialEditingLibrary.create_material_expression(
            material, unreal.MaterialExpressionConstant, -390, 760
        )
        opacity_map_fallback.set_editor_property("r", 1.0)
        opacity_map, _ = switched_texture(
            "OpacityTexture", opacity_map_fallback, "R", -170, 730
        )
        final_alpha = unreal.MaterialEditingLibrary.create_material_expression(
            material, unreal.MaterialExpressionMultiply, 150, 600
        )
        unreal.MaterialEditingLibrary.connect_material_expressions(
            combined_alpha, "", final_alpha, "A"
        )
        unreal.MaterialEditingLibrary.connect_material_expressions(
            opacity_map, "", final_alpha, "B"
        )
        if thin_translucent:
            # Optical glass absorbs/tints light passing through it. Default Lit
            # instead adds lit diffuse paint over the background, making clear
            # white legacy window materials look like a cloudy sheet.
            optical_output = unreal.MaterialEditingLibrary.create_material_expression(
                material, unreal.MaterialExpressionThinTranslucentMaterialOutput, 760, 600
            )
            transmittance = unreal.MaterialEditingLibrary.create_material_expression(
                material, unreal.MaterialExpressionLinearInterpolate, 430, 530
            )
            unreal.MaterialEditingLibrary.connect_material_expressions(
                alpha_fallback, "", transmittance, "A"
            )
            unreal.MaterialEditingLibrary.connect_material_expressions(
                blend, "", transmittance, "B"
            )
            unreal.MaterialEditingLibrary.connect_material_expressions(
                opacity, "", transmittance, "Alpha"
            )
            unreal.MaterialEditingLibrary.connect_material_expressions(
                transmittance, "", optical_output, "TransmittanceColor"
            )
            # Texture cutouts control coverage of both reflection and tint.
            # The scalar opacity controls absorption, not diffuse paint.
            coverage = unreal.MaterialEditingLibrary.create_material_expression(
                material, unreal.MaterialExpressionMultiply, 430, 720
            )
            unreal.MaterialEditingLibrary.connect_material_expressions(
                texture_alpha, "", coverage, "A"
            )
            unreal.MaterialEditingLibrary.connect_material_expressions(
                opacity_map, "", coverage, "B"
            )
            unreal.MaterialEditingLibrary.connect_material_expressions(
                coverage, "", optical_output, "SurfaceCoverage"
            )
            coating = unreal.MaterialEditingLibrary.create_material_expression(
                material, unreal.MaterialExpressionConstant, 760, 820
            )
            coating.set_editor_property("r", 0.0)
            unreal.MaterialEditingLibrary.connect_material_property(
                coating, "", unreal.MaterialProperty.MP_OPACITY
            )
        else:
            unreal.MaterialEditingLibrary.connect_material_property(
                final_alpha, "", alpha_property
            )

    for sampler in parallax_samplers:
        unreal.MaterialEditingLibrary.connect_material_expressions(
            parallax_uv, "", sampler, "UVs"
        )

    unreal.MaterialEditingLibrary.recompile_material(material)
    unreal.EditorAssetLibrary.save_loaded_asset(material)
    return material


def create_transmission_shadow_materials():
    """Create only the opt-in RT control parents; leave default parents intact."""
    return [
        create_material_variant(
            "M_SH3D_TransmissionShadowTranslucent",
            unreal.BlendMode.BLEND_TRANSLUCENT,
            False,
            ray_translucent_shadow=True,
        ),
        create_material_variant(
            "M_SH3D_TransmissionShadowTranslucentTwoSided",
            unreal.BlendMode.BLEND_TRANSLUCENT,
            True,
            ray_translucent_shadow=True,
        ),
    ]


def create_authored_optics_materials():
    """Create only explicit thin/solid IOR parents; keep legacy parents intact."""
    result = []
    for mode in ("thin", "solid"):
        for two_sided in (False, True):
            name = "M_SH3D_Optical" + mode.capitalize() + "Translucent"
            if two_sided:
                name += "TwoSided"
            result.append(create_material_variant(
                name, unreal.BlendMode.BLEND_TRANSLUCENT, two_sided,
                optical_surface=mode,
            ))
    return result


def create_physical_normal_trial_materials():
    """Only two opt-in prototypes; existing parents are never selected here."""
    return [
        create_material_variant("M_SH3D_PhysicalNormalOpticalSolidTranslucent",
            unreal.BlendMode.BLEND_TRANSLUCENT, False, optical_surface="solid", physical_normal_trial=True),
        create_material_variant("M_SH3D_PhysicalNormalOpaque",
            unreal.BlendMode.BLEND_OPAQUE, False, physical_normal_trial=True),
    ]


def create_materials():
    return [
        create_material_variant(
            "M_SH3D_Opaque", unreal.BlendMode.BLEND_OPAQUE, False
        ),
        create_material_variant(
            "M_SH3D_OpaqueTwoSided", unreal.BlendMode.BLEND_OPAQUE, True
        ),
        create_material_variant(
            "M_SH3D_Masked", unreal.BlendMode.BLEND_MASKED, False
        ),
        create_material_variant(
            "M_SH3D_MaskedTwoSided", unreal.BlendMode.BLEND_MASKED, True
        ),
        create_material_variant(
            "M_SH3D_Translucent", unreal.BlendMode.BLEND_TRANSLUCENT, False
        ),
        create_material_variant(
            "M_SH3D_TranslucentTwoSided",
            unreal.BlendMode.BLEND_TRANSLUCENT,
            True,
        ),
        create_material_variant(
            "M_SH3D_ThinTranslucent",
            unreal.BlendMode.BLEND_TRANSLUCENT,
            False,
            thin_translucent=True,
        ),
        create_material_variant(
            "M_SH3D_ThinTranslucentTwoSided",
            unreal.BlendMode.BLEND_TRANSLUCENT,
            True,
            thin_translucent=True,
        ),
        create_material_variant(
            "M_SH3D_Terrain",
            unreal.BlendMode.BLEND_OPAQUE,
            False,
            (0.10, 0.24, 0.075, 1.0),
            0.96,
        ),
        create_material_variant(
            "M_SH3D_Rock",
            unreal.BlendMode.BLEND_OPAQUE,
            False,
            (0.19, 0.17, 0.14, 1.0),
            0.91,
        ),
        create_material_variant(
            "M_SH3D_Canopy",
            unreal.BlendMode.BLEND_OPAQUE,
            True,
            (0.045, 0.18, 0.035, 1.0),
            0.88,
        ),
        create_material_variant(
            "M_SH3D_Bark",
            unreal.BlendMode.BLEND_OPAQUE,
            False,
            (0.12, 0.055, 0.025, 1.0),
            0.94,
        ),
    ]


def generate_terrain_obj(path):
    grid = 256
    span_cm = 24000.0
    half = span_cm * 0.5
    flat_radius = 3200.0
    with open(path, "w", encoding="utf-8", newline="\n") as output:
        output.write("o SH3D_NaniteTerrain\n")
        for y_index in range(grid + 1):
            y = -half + span_cm * y_index / grid
            for x_index in range(grid + 1):
                x = -half + span_cm * x_index / grid
                distance = math.sqrt(x * x + y * y)
                blend = max(0.0, min(1.0, (distance - flat_radius) / 3600.0))
                smooth = blend * blend * (3.0 - 2.0 * blend)
                hills = (
                    math.sin(x * 0.00062) * 220.0
                    + math.cos(y * 0.00051) * 180.0
                    + math.sin((x + y) * 0.00031) * 130.0
                )
                z = -55.0 + smooth * hills
                output.write(f"v {x:.4f} {y:.4f} {z:.4f}\n")
        for y_index in range(grid + 1):
            for x_index in range(grid + 1):
                output.write(f"vt {x_index / grid:.6f} {y_index / grid:.6f}\n")
        stride = grid + 1
        for y_index in range(grid):
            for x_index in range(grid):
                a = y_index * stride + x_index + 1
                b = a + 1
                c = a + stride
                d = c + 1
                # OBJ uses counter-clockwise front faces. Downward winding
                # culls the entire terrain from the aerial camera.
                output.write(f"f {a}/{a} {b}/{b} {d}/{d}\n")
                output.write(f"f {a}/{a} {d}/{d} {c}/{c}\n")


def generate_organic_obj(path, object_name, radius_cm, seed_phase):
    longitude_steps = 64
    latitude_steps = 32
    with open(path, "w", encoding="utf-8", newline="\n") as output:
        output.write(f"o {object_name}\n")
        for latitude_index in range(latitude_steps + 1):
            latitude = math.pi * latitude_index / latitude_steps
            sin_latitude = math.sin(latitude)
            cos_latitude = math.cos(latitude)
            for longitude_index in range(longitude_steps):
                longitude = 2.0 * math.pi * longitude_index / longitude_steps
                variation = (
                    1.0
                    + 0.10 * math.sin(longitude * 3.0 + seed_phase)
                    + 0.06 * math.cos(latitude * 5.0 - seed_phase)
                    + 0.035 * math.sin((longitude + latitude) * 11.0)
                )
                radial = radius_cm * variation
                x = radial * sin_latitude * math.cos(longitude)
                y = radial * sin_latitude * math.sin(longitude)
                z = radial * cos_latitude
                output.write(f"v {x:.4f} {y:.4f} {z:.4f}\n")
                output.write(
                    f"vt {longitude_index / longitude_steps:.6f} "
                    f"{latitude_index / latitude_steps:.6f}\n"
                )
        for latitude_index in range(latitude_steps):
            next_latitude = latitude_index + 1
            for longitude_index in range(longitude_steps):
                next_longitude = (longitude_index + 1) % longitude_steps
                a = latitude_index * longitude_steps + longitude_index + 1
                b = latitude_index * longitude_steps + next_longitude + 1
                c = next_latitude * longitude_steps + longitude_index + 1
                d = next_latitude * longitude_steps + next_longitude + 1
                output.write(f"f {a}/{a} {c}/{c} {b}/{b}\n")
                output.write(f"f {b}/{b} {c}/{c} {d}/{d}\n")


def import_nanite_mesh(source, asset_name, material_path):
    destination = f"/Game/Environment/{asset_name}"
    # Reimport generated geometry so changes to winding or shape reach an
    # existing checkout and its next cooked package as well as a clean build.
    task = unreal.AssetImportTask()
    task.set_editor_property("filename", source)
    task.set_editor_property("destination_path", "/Game/Environment")
    task.set_editor_property("destination_name", asset_name)
    task.set_editor_property("automated", True)
    task.set_editor_property("replace_existing", True)
    task.set_editor_property("save", True)
    unreal.AssetToolsHelpers.get_asset_tools().import_asset_tasks([task])

    mesh = unreal.load_asset(destination)
    if not isinstance(mesh, unreal.StaticMesh):
        raise RuntimeError(f"{asset_name} import did not produce a StaticMesh")
    material = unreal.load_asset(material_path)
    if material:
        mesh.set_material(0, material)
    subsystem = unreal.get_editor_subsystem(unreal.StaticMeshEditorSubsystem)
    settings = subsystem.get_nanite_settings(mesh)
    settings.set_editor_property("enabled", True)
    subsystem.set_nanite_settings(mesh, settings, apply_changes=True)
    if not unreal.Sh3dBootstrapLibrary.finish_nanite_build(mesh):
        raise RuntimeError(f"{asset_name} did not produce valid Nanite cluster data")
    unreal.EditorAssetLibrary.save_loaded_asset(mesh)
    return mesh


def create_nanite_environment():
    ensure_directory("/Game/Environment")
    generated_dir = os.path.join(unreal.Paths.project_saved_dir(), "Sh3dBootstrap")
    os.makedirs(generated_dir, exist_ok=True)

    terrain_source = os.path.join(generated_dir, "SH3D_NaniteTerrain.obj")
    generate_terrain_obj(terrain_source)
    terrain = import_nanite_mesh(
        terrain_source,
        "SM_SH3D_NaniteTerrain",
        "/Game/Materials/M_SH3D_Terrain",
    )

    rock_source = os.path.join(generated_dir, "SH3D_NaniteRock.obj")
    generate_organic_obj(rock_source, "SH3D_NaniteRock", 100.0, 0.7)
    rock = import_nanite_mesh(
        rock_source,
        "SM_SH3D_NaniteRock",
        "/Game/Materials/M_SH3D_Rock",
    )

    canopy_source = os.path.join(generated_dir, "SH3D_NaniteCanopy.obj")
    generate_organic_obj(canopy_source, "SH3D_NaniteCanopy", 180.0, 1.9)
    canopy = import_nanite_mesh(
        canopy_source,
        "SM_SH3D_NaniteCanopy",
        "/Game/Materials/M_SH3D_Canopy",
    )
    return terrain, rock, canopy


def create_map():
    ensure_directory("/Game/Maps")
    map_path = "/Game/Maps/Viewer"
    level_editor = unreal.get_editor_subsystem(unreal.LevelEditorSubsystem)
    if unreal.EditorAssetLibrary.does_asset_exist(map_path):
        if not level_editor.load_level(map_path):
            raise RuntimeError(f"Unable to load {map_path}")
    elif not level_editor.new_level(map_path):
        raise RuntimeError(f"Unable to create {map_path}")

    editor = unreal.get_editor_subsystem(unreal.UnrealEditorSubsystem)
    world = editor.get_editor_world()
    if not world:
        raise RuntimeError("Unreal Editor returned no active editor world")
    settings = world.get_world_settings()
    game_mode = unreal.load_class(None, "/Script/SweetHome3DUnreal.Sh3dViewerGameMode")
    if not game_mode:
        raise RuntimeError("Unable to load Sh3dViewerGameMode")
    settings.set_editor_property("default_game_mode", game_mode)
    if not level_editor.save_current_level():
        raise RuntimeError(f"Unable to save {map_path}")


def create_reference_vegetation():
    # Keep the authored asset importer separate from the runtime renderer and
    # shared material variants. Packaging reconstructs the same cooked tree.
    importer_path = Path(__file__).resolve().parents[4] / "assets" / "design-demo" / "import_vegetation_unreal.py"
    if not importer_path.is_file():
        raise RuntimeError(f"Reference vegetation importer is missing: {importer_path}")
    specification = importlib.util.spec_from_file_location("sh3d_reference_vegetation_import",importer_path)
    module = importlib.util.module_from_spec(specification)
    specification.loader.exec_module(module)
    return module.create_reference_vegetation()


def main():
    sky_spec = importlib.util.spec_from_file_location("sh3d_sky_material", Path(__file__).with_name("sky_material.py"))
    sky_module = importlib.util.module_from_spec(sky_spec)
    sky_spec.loader.exec_module(sky_module)
    sky_module.create_cloud_material()
    create_materials()
    create_transmission_shadow_materials()
    create_authored_optics_materials()
    create_nanite_environment()
    create_reference_vegetation()
    create_map()
    unreal.log("Sweet Home 3D Unreal bootstrap complete")


if __name__ == "__main__":
    main()
