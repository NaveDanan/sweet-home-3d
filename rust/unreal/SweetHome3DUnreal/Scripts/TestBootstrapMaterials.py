"""Run inside UnrealEditor-Cmd after bootstrapping the environment assets."""
import unreal

for name in ("Canopy", "Rock", "Bark"):
    material = unreal.load_asset(f"/Game/Materials/M_SH3D_{name}")
    assert material, f"Missing {name} material"
    assert unreal.MaterialEditingLibrary.has_material_usage(
        material, unreal.MaterialUsage.MATUSAGE_INSTANCED_STATIC_MESHES
    ), f"{name} has no instanced-mesh shader permutation; the packaged viewer uses the default gray material"

print("SH3D_BOOTSTRAP_MATERIALS_OK")
unreal.SystemLibrary.quit_editor()
