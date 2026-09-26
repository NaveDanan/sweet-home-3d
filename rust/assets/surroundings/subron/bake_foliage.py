"""Bake an original olive twig in Blender for inexpensive masked canopy cards."""
import bpy
import math
import random
from pathlib import Path
from mathutils import Vector

random.seed(271)
bpy.ops.object.select_all(action='SELECT')
bpy.ops.object.delete(use_global=False)
scene = bpy.context.scene
mats = []
for i, rgb in enumerate([(0.11,.17,.035),(.19,.25,.065),(.28,.32,.12),(.36,.38,.20),(.14,.22,.05)]):
    mat = bpy.data.materials.new('Olive leaf ' + str(i))
    mat.diffuse_color = (*rgb,1)
    mat.use_nodes=True
    mat.node_tree.nodes['Principled BSDF'].inputs['Base Color'].default_value=(*rgb,1)
    mat.node_tree.nodes['Principled BSDF'].inputs['Roughness'].default_value=.78
    mats.append(mat)
wood = bpy.data.materials.new('Twig'); wood.diffuse_color=(.19,.13,.065,1)
wood.use_nodes=True
wood.node_tree.nodes['Principled BSDF'].inputs['Base Color'].default_value=wood.diffuse_color
verts, faces, slots = [], [], []
def face(points, slot):
    k=len(verts); verts.extend(points); faces.append(tuple(range(k,len(verts)))); slots.append(slot)
for j in range(9):
    root=Vector((0,-.45+j*.105,0))
    for sign in [-1,1]:
        tip=root+Vector((sign*(.30-.12*abs(j-4)/4),.18,.01))
        axis=tip-root
        side=Vector((-axis.y,axis.x,0)).normalized()*.006
        face([root-side,tip-side,tip+side,root+side],5)
        for k in range(7):
            p=root+axis*(.15+k*.12)
            for s in [-1,1]:
                direction=Vector((sign*.65,s*.8,.1)).normalized()
                length=random.uniform(.105,.145)
                end=p+direction*length
                center=p+direction*length*.52+Vector((0,0,.016))
                width=Vector((-direction.y,direction.x,0))*.019
                slot=random.randrange(5)
                face([p,center-width,end,center],slot)
                face([p,center,end,center+width],slot)
face([(-.006,-.49,-.002),(.006,-.49,-.002),(.004,.55,-.002),(-.004,.55,-.002)],5)
mesh=bpy.data.meshes.new('Olive twig'); mesh.from_pydata(verts,[],faces)
obj=bpy.data.objects.new('Olive twig',mesh); scene.collection.objects.link(obj)
for mat in mats+[wood]: mesh.materials.append(mat)
for poly,slot in zip(mesh.polygons,slots): poly.material_index=slot
world=bpy.data.worlds.new('Soft diffuse'); world.use_nodes=True
world.node_tree.nodes['Background'].inputs[0].default_value=(.8,.88,1,1)
world.node_tree.nodes['Background'].inputs[1].default_value=.7
scene.world=world
light=bpy.data.lights.new('Soft key','AREA'); light.energy=35; light.shape='DISK'; light.size=3
lamp=bpy.data.objects.new('Soft key',light); lamp.location=(-1,-1,3); scene.collection.objects.link(lamp)
camdata=bpy.data.cameras.new('Atlas camera'); camdata.type='ORTHO'; camdata.ortho_scale=1.22
cam=bpy.data.objects.new('Atlas camera',camdata); cam.location=(0,.015,3); scene.collection.objects.link(cam); scene.camera=cam
scene.render.engine='CYCLES'; scene.cycles.samples=24; scene.cycles.use_denoising=True
scene.render.film_transparent=True
scene.render.resolution_x=512; scene.render.resolution_y=512; scene.render.resolution_percentage=100
scene.view_settings.view_transform='Standard'
scene.render.image_settings.file_format='PNG'; scene.render.image_settings.color_mode='RGBA'
scene.render.filepath=str(Path(__file__).resolve().parent/'textures/olive-twig.png')
bpy.ops.render.render(write_still=True)
# Binary coverage keeps this a masked material in both renderers. Fractional
# edge alpha would route the complete canopy through expensive translucency.
import numpy as np
image=bpy.data.images.load(scene.render.filepath, check_existing=False)
pixels=np.empty(len(image.pixels),dtype=np.float32); image.pixels.foreach_get(pixels)
pixels[3::4]=(pixels[3::4]>=.5).astype(np.float32)
image.pixels.foreach_set(pixels); image.filepath_raw=scene.render.filepath; image.save()
