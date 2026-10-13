import bpy
from mathutils import Vector
scene=bpy.context.scene
scene.render.filepath='D:/pythonprojects/sweet-home-3d/rust/assets/surroundings/subron/preview-eye-level.png'
bpy.ops.render.render(write_still=True)
scene.camera.location=(165,-210,230)
scene.camera.rotation_euler=(Vector((0,0,0))-scene.camera.location).to_track_quat('-Z','Y').to_euler()
scene.camera.data.lens=43
scene.render.filepath='D:/pythonprojects/sweet-home-3d/rust/assets/surroundings/subron/preview-aerial.png'
bpy.ops.render.render(write_still=True)
