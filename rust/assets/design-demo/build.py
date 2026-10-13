"""Build editable, original furniture meshes for the PDF reference home.

blender --background --python rust/assets/design-demo/build.py
Geometry uses metres, Z up; OBJ exports Y up for the existing model importer.
The output contains neutral OBJ/MTL models and reusable CC0 texture maps.
"""
from pathlib import Path
import json
import math
import random
import sys
import bpy
from mathutils import Vector

ROOT = Path(__file__).resolve().parent
sys.path.insert(0, str(ROOT))
from obj_consolidation import consolidate_obj
from authored_emission import bind_authored_emission_modulation
from dining_geometry_controls import refine_counter_stool, refine_necklace
OUT = ROOT / "models"
OUT.mkdir(parents=True, exist_ok=True)
random.seed(714)
bpy.ops.object.select_all(action="SELECT")
bpy.ops.object.delete(use_global=False)

def material(name, color, roughness=0.5, metallic=0.0, texture=None, opacity=1.0, emission=0.0):
    m = bpy.data.materials.new(name)
    m.diffuse_color = (*color, opacity)
    m.use_nodes = True
    p = m.node_tree.nodes.get("Principled BSDF")
    p.inputs["Base Color"].default_value = (*color, 1.0)
    p.inputs["Roughness"].default_value = roughness
    p.inputs["Metallic"].default_value = metallic
    p.inputs["Alpha"].default_value = opacity
    p.inputs["Emission Color"].default_value = (*color, 1.0)
    p.inputs["Emission Strength"].default_value = emission
    if texture:
        path = next(OUT.glob(f"textures/{texture}-base.*"))
        t = m.node_tree.nodes.new("ShaderNodeTexImage")
        t.image = bpy.data.images.load(str(path), check_existing=True)
        m.node_tree.links.new(t.outputs["Color"], p.inputs["Base Color"])
    return m

WOOD_GRAIN_VERTICAL = True
wood = material("washed_oak_veneer", (0.63, 0.60, 0.54), 0.52, texture="neutral-oak")
marble = material("polished_calacatta_viola", (0.89, 0.86, 0.80), 0.13, texture="viola")
cream = material("ivory_boucle", (0.76, 0.70, 0.60), 0.87, texture="ivory_fabric" if list(OUT.glob("textures/ivory_fabric-base.*")) else None)
leather = material("camel_leather", (0.40, 0.25, 0.12), 0.62)
brass = material("brushed_bronze", (0.39, 0.30, 0.19), 0.32, 0.88)
dark = material("blackened_steel", (0.021, 0.025, 0.026), 0.29, 0.82)
glass = material("optical_crystal", (0.90, 0.94, 0.96), 0.03, 0.0, opacity=0.24)
warm = material("warm_light", (1.0, 0.73, 0.41), 0.25, emission=4.0)
petal = material("ivory_flower_petal", (0.78, 0.79, 0.70), 0.63)
green = material("fresh_foliage", (0.11, 0.19, 0.045), 0.72)
paper = material("warm_white_paper", (0.82, 0.81, 0.76), 0.86)

def smooth(obj):
    if obj.type == "MESH":
        for face in obj.data.polygons:
            face.use_smooth = True

def assign(obj, mat):
    obj.data.materials.append(mat)
    return obj

def box(name, location, size, mat, bevel=0.0):
    bpy.ops.mesh.primitive_cube_add(size=1, location=location)
    obj = bpy.context.object
    obj.name = name
    obj.dimensions = size
    bpy.ops.object.transform_apply(location=False, rotation=False, scale=True)
    if bevel:
        b = obj.modifiers.new("manufactured_edge", "BEVEL")
        b.width = bevel
        b.segments = 3
        obj.modifiers.new("weighted_normals", "WEIGHTED_NORMAL")
    assign(obj, mat)
    return obj

def cylinder(name, location, radius, height, mat, vertices=48):
    bpy.ops.mesh.primitive_cylinder_add(vertices=vertices, radius=radius, depth=height, location=location)
    obj = bpy.context.object
    obj.name = name
    assign(obj, mat)
    smooth(obj)
    return obj

def sphere(name, location, size, mat, segments=24, rings=12):
    bpy.ops.mesh.primitive_uv_sphere_add(segments=segments, ring_count=rings, location=location)
    obj = bpy.context.object
    obj.name = name
    obj.scale = size
    bpy.ops.object.transform_apply(location=False, rotation=False, scale=True)
    assign(obj, mat)
    smooth(obj)
    return obj

def tube(name, points, radius, mat, cyclic=False):
    curve = bpy.data.curves.new(name, "CURVE")
    curve.dimensions = "3D"
    curve.resolution_u = 2
    curve.bevel_depth = radius
    curve.bevel_resolution = 3
    spline = curve.splines.new("POLY")
    spline.points.add(len(points) - 1)
    for p, co in zip(spline.points, points):
        p.co = (*co, 1.0)
    spline.use_cyclic_u = cyclic
    obj = bpy.data.objects.new(name, curve)
    bpy.context.collection.objects.link(obj)
    assign(obj, mat)
    return obj

def roundrect(w, d, z, radius=0.08):
    points = []
    for cx, cy, start in [(w/2-radius,d/2-radius,0),(-w/2+radius,d/2-radius,90),(-w/2+radius,-d/2+radius,180),(w/2-radius,-d/2+radius,270)]:
        for j in range(9):
            a = math.radians(start+j*90/8)
            points.append((cx+radius*math.cos(a),cy+radius*math.sin(a),z))
    return points

def upholstered_back(name, seat_z, height, mat):
    """Padded swept horseshoe with rounded section, arm tips and outward winding."""
    vertices=[];faces=[]
    count, around=97,48
    for i in range(count):
        t=i/(count-1)
        a=-0.10+(math.pi+0.20)*t
        tip=min(1.0,math.sin(min(t,1-t)*math.pi/0.075)) if min(t,1-t)<0.0375 else 1.0
        tip=max(0.04,tip)
        bottom=seat_z-0.035
        top=seat_z+0.185+(height-seat_z-0.185)*max(0,math.sin(a))**1.8
        center_z=(top+bottom)/2
        for j in range(around):
            v=math.tau*j/around
            radial=0.057*tip*math.copysign(abs(math.cos(v))**0.54,math.cos(v))
            vertical=(top-bottom)/2*tip*math.copysign(abs(math.sin(v))**0.54,math.sin(v))
            vertices.append(((0.264+radial)*math.cos(a),
                             -0.025+(0.257+radial)*math.sin(a),center_z+vertical))
    for i in range(count-1):
        for j in range(around):
            k=(j+1)%around
            faces.append((i*around+j,(i+1)*around+j,(i+1)*around+k,i*around+k))
    faces += [tuple(range(around)),tuple((count-1)*around+j for j in range(around-1,-1,-1))]
    mesh=bpy.data.meshes.new(name)
    mesh.from_pydata(vertices,[],faces)
    mesh.update()
    obj=bpy.data.objects.new(name,mesh)
    bpy.context.collection.objects.link(obj)
    assign(obj,mat)
    smooth(obj)
    return obj

def upholstered_pedestal(name, seat_z, mat, style="stool"):
    """Soft lofted stool base, or the chair's paired continuous U-shaped frames."""
    vertices=[];faces=[]
    if style=="dining":
        # Each bend radius exceeds the padded section radius, so the inner
        # surface cannot fold back through itself at the shoulder.
        bend_z=seat_z-.14
        path=[Vector((0,-.18,bend_z*j/12)) for j in range(13)]
        for j in range(1,17):
            a=math.pi-math.pi/2*j/16
            path.append(Vector((0,-.06+.12*math.cos(a),bend_z+.12*math.sin(a))))
        path += [Vector((0,-.06+.12*j/10,bend_z+.12)) for j in range(1,11)]
        for j in range(1,17):
            a=math.pi/2-math.pi/2*j/16
            path.append(Vector((0,.06+.12*math.cos(a),bend_z+.12*math.sin(a))))
        path += [Vector((0,.18,bend_z*(1-j/12))) for j in range(1,13)]
        around=40
        for x in [-.219,.219]:
            offset=len(vertices)
            for i,p in enumerate(path):
                tangent=(path[min(i+1,len(path)-1)]-path[max(0,i-1)]).normalized()
                side=tangent.cross(Vector((1,0,0)))
                for j in range(around):
                    a=math.tau*j/around
                    point=p+Vector((x+.056*math.cos(a),0,0))+side*(.069*math.sin(a))
                    vertices.append(tuple(point))
            for i in range(len(path)-1):
                for j in range(around):
                    k=(j+1)%around
                    faces.append((offset+i*around+j,offset+i*around+k,offset+(i+1)*around+k,offset+(i+1)*around+j))
            faces += [tuple(offset+j for j in range(around-1,-1,-1)),
                      tuple(offset+(len(path)-1)*around+j for j in range(around))]
    else:
        rings=[(0,.34,.30),(.014,.39,.35),(.045,.43,.38),(.14,.44,.41),
               (seat_z*.42,.445,.425),(seat_z-.13,.465,.45),
               (seat_z-.05,.51,.46),(seat_z-.015,.55,.45),(seat_z+.01,.54,.43),(seat_z+.035,.50,.40)]
        around=96
        for z,w,d in rings:
            for j in range(around):
                a=math.tau*j/around
                vertices.append((w/2*math.copysign(abs(math.cos(a))**.54,math.cos(a)),
                                 .047+d/2*math.copysign(abs(math.sin(a))**.54,math.sin(a)),z))
        for i in range(len(rings)-1):
            for j in range(around):
                k=(j+1)%around
                faces.append((i*around+j,i*around+k,(i+1)*around+k,(i+1)*around+j))
        faces += [tuple(range(around-1,-1,-1)),tuple((len(rings)-1)*around+j for j in range(around))]
    mesh=bpy.data.meshes.new(name)
    mesh.from_pydata(vertices,[],faces)
    mesh.update()
    obj=bpy.data.objects.new(name,mesh)
    bpy.context.collection.objects.link(obj)
    assign(obj,mat)
    smooth(obj)
    return obj

def upholstered_seat(name, seat_z, mat):
    """Closed padded seat with rounded plan corners and gently filled top."""
    rings,around=24,80
    vertices=[(0,-.025,seat_z-.052)]
    for i in range(1,rings):
        latitude=-math.pi/2+math.pi*i/rings
        radial=abs(math.cos(latitude))**.42
        for j in range(around):
            a=math.tau*j/around
            vertices.append((.248*radial*math.copysign(abs(math.cos(a))**.48,math.cos(a)),
                             -.025+.237*radial*math.copysign(abs(math.sin(a))**.48,math.sin(a)),
                             seat_z+.052*math.copysign(abs(math.sin(latitude))**.65,math.sin(latitude))))
    vertices.append((0,-.025,seat_z+.052));faces=[]
    faces += [(0,1+(j+1)%around,1+j) for j in range(around)]
    for i in range(rings-2):
        for j in range(around):
            k=(j+1)%around;a=1+i*around;b=a+around
            faces.append((a+j,a+k,b+k,b+j))
    faces += [(1+(rings-2)*around+j,1+(rings-2)*around+(j+1)%around,len(vertices)-1) for j in range(around)]
    mesh=bpy.data.meshes.new(name);mesh.from_pydata(vertices,[],faces);mesh.update()
    obj=bpy.data.objects.new(name,mesh);bpy.context.collection.objects.link(obj)
    assign(obj,mat);smooth(obj)
    return obj

def seat_leather_technical_maps():
    """Original fixed-seed technical data, without editing any existing bitmap."""
    import numpy as np
    size=1024
    noise=np.random.default_rng(734).normal(0,1,(size,size))
    grain=.56*noise+.11*(np.roll(noise,1,0)+np.roll(noise,-1,0)+np.roll(noise,1,1)+np.roll(noise,-1,1))
    dx=.024*(np.roll(grain,-1,1)-np.roll(grain,1,1));dy=.024*(np.roll(grain,-1,0)-np.roll(grain,1,0))
    normal=np.ones((size,size,4),dtype=np.float32)
    normal[:,:,0]=.5-dx;normal[:,:,1]=.5-dy
    normal[:,:,2]=.5+.5*np.sqrt(np.maximum(0,1-dx*dx-dy*dy))
    roughness=np.ones((size,size,4),dtype=np.float32)
    roughness[:,:,:3]=np.clip(.61+.038*grain,.49,.75)[:,:,None]
    for label,rgba in [("seat-leather-normal",normal),("seat-leather-roughness",roughness)]:
        image=bpy.data.images.new(label,width=size,height=size)
        image.colorspace_settings.name="Non-Color";image.pixels.foreach_set(rgba.ravel())
        image.filepath_raw=str(OUT/"textures"/f"{label}.png");image.file_format="PNG";image.save()
    ivory=material("dining_ivory_leather",(.84,.81,.75),.61)
    for mat,label,color in [(leather,"camel-leather",(.40,.25,.12)),(ivory,"dining-ivory-leather",(.84,.81,.75))]:
        # A constant-color data tile also preserves explicit UVs in the existing
        # base-texture transport. It adds no photographic albedo imagery.
        image=bpy.data.images.new(label,width=4,height=4)
        image.pixels.foreach_set(np.tile((*color,1.0),16).astype(np.float32))
        image.filepath_raw=str(OUT/"textures"/f"{label}-base.png");image.file_format="PNG";image.save()
        nodes=mat.node_tree.nodes;links=mat.node_tree.links;principled=nodes.get("Principled BSDF")
        base=nodes.new("ShaderNodeTexImage");base.image=image;links.new(base.outputs["Color"],principled.inputs["Base Color"])
        for map_label,input_name in [("seat-leather-normal","Normal"),("seat-leather-roughness","Roughness")]:
            texture=nodes.new("ShaderNodeTexImage");texture.image=bpy.data.images[map_label]
            if input_name=="Normal":
                decoder=nodes.new("ShaderNodeNormalMap");links.new(texture.outputs["Color"],decoder.inputs["Color"])
                links.new(decoder.outputs["Normal"],principled.inputs["Normal"])
            else: links.new(texture.outputs["Color"],principled.inputs[input_name])
    return ivory

def export(name):
    objects = list(bpy.context.scene.objects)
    bpy.ops.object.select_all(action="SELECT")
    for obj in objects:
        bpy.context.view_layer.objects.active = obj
        if obj.type == "CURVE":
            bpy.ops.object.convert(target="MESH")
        if obj.type == "MESH":
            # UV scale follows real surface size rather than one texture per slab.
            if not obj.data.uv_layers:
                obj.data.uv_layers.new(name="UVMap")
            uv = obj.data.uv_layers.active.data
            for face in obj.data.polygons:
                axis = max(range(3), key=lambda i: abs(face.normal[i]))
                axes = [(1,2),(0,2),(0,1)][axis]
                for loop in face.loop_indices:
                    p = obj.matrix_world @ obj.data.vertices[obj.data.loops[loop].vertex_index].co
                    uv[loop].uv = (p[axes[1]]*0.55,p[axes[0]]*0.55) if wood in obj.data.materials[:] and not WOOD_GRAIN_VERTICAL else (p[axes[0]]*0.55,p[axes[1]]*0.55)
    # Let the OBJ exporter evaluate each object's own modifier stack. Blender
    # convert/join changes custom weighted normals on beveled edges. Grouping
    # exported face records later preserves those evaluated normals.
    bpy.ops.wm.obj_export(filepath=str(OUT / f"{name}.obj"), export_selected_objects=True,
                          forward_axis="NEGATIVE_Z", up_axis="Y", export_triangulated_mesh=True,
                          export_materials=True, export_pbr_extensions=True, path_mode="RELATIVE")
    material_sections = consolidate_obj(OUT / f"{name}.obj", name)
    # The OBJ exporter only knows maps wired in Blender. Keep scanned technical
    # channels in the neutral MTL consumed by the app's material importer too.
    mtl = OUT / f"{name}.mtl"
    text = mtl.read_text()
    for label, ext in [("wood", "png"), ("neutral-oak", "png"), ("marble", "jpg"), ("viola", "png")]:
        marker = f"map_Kd textures/{label}-base.{ext}"
        if marker in text:
            text = text.replace(marker, marker + f"\nKd 1.0 1.0 1.0\nmap_Bump textures/{label}-normal.{ext}\nmap_Pr textures/{label}-roughness.{ext}")
    fabric_marker = "map_Kd textures/ivory_fabric-base.png"
    if fabric_marker in text:
        text = text.replace(fabric_marker, fabric_marker + "\nKd 1.0 1.0 1.0\nmap_Bump textures/fabric-normal.png\nmap_Pr textures/fabric-roughness.png")
    blocks = text.split("newmtl ")
    for i, block in enumerate(blocks):
        if block.splitlines() and block.splitlines()[0] == "warm_light":
            blocks[i] = block + "\nmap_Ke textures/other-warm-emission.png\n"
    text = "newmtl ".join(blocks)
    mtl.write_text(text)
    bind_authored_emission_modulation(mtl)
    bounds = [obj.matrix_world @ Vector(corner) for obj in bpy.context.scene.objects if obj.type == "MESH" for corner in obj.bound_box]
    minimum = [min(p[i] for p in bounds) for i in range(3)]
    maximum = [max(p[i] for p in bounds) for i in range(3)]
    stats[name] = {"dimensions_cm":[100*(maximum[i]-minimum[i]) for i in range(3)],
                   "objects":len(objects), "exported_meshes":1,
                   "material_sections":material_sections, "model":f"models/{name}.obj"}
    bpy.ops.object.select_all(action="SELECT")
    bpy.ops.object.delete(use_global=False)

stats = {}

# Waterfall island, bronze cabinetry and a real inset sink/faucet.
top=box("island_top", (0,0,0.89), (2.8,1.3,0.065), marble, 0.007)
cutter=box("sink_cutout", (-0.65,0.15,0.88), (0.48,0.35,0.24), dark, 0.025)
bpy.context.view_layer.objects.active=cutter
for modifier in list(cutter.modifiers): bpy.ops.object.modifier_apply(modifier=modifier.name)
cut=top.modifiers.new("inset_sink_opening", "BOOLEAN")
cut.operation="DIFFERENCE"
cut.solver="EXACT"
cut.object=cutter
bpy.context.view_layer.objects.active=top
bpy.ops.object.modifier_apply(modifier=cut.name)
bpy.data.objects.remove(cutter,do_unlink=True)
for x in [-0.455,0.455]:
    box("marble_divider_pier", (x,0,0.43), (0.045,1.3,0.86), marble, 0.004)
for x in [-1.365,1.365]:
    box("marble_end_return", (x,0.54,0.43), (0.045,0.22,0.86), marble, 0.004)
box("floating_bronze_cabinet", (0,-0.15,0.65), (2.72,0.93,0.40), brass, 0.004)
for x in [-0.88,0,0.88]:
    box("bronze_drawer_front", (x,-0.622,0.65), (0.872,0.025,0.395), brass, 0.004)
box("marble_stool_side_screen", (0,0.622,0.43), (2.72,0.035,0.81), marble, 0.004)
box("bronze_footrest", (0,0.655,0.25), (2.66,0.035,0.04), brass, 0.006)
box("inset_sink_bottom", (-0.65,0.15,0.765), (0.46,0.33,0.014), dark, 0.006)
for x in [-0.884,-0.416]: box("sink_side", (x,0.15,0.824),(0.009,0.33,0.118),dark,0.003)
for y in [-0.02,0.32]: box("sink_end", (-0.65,y,0.824),(0.46,0.009,0.118),dark,0.003)
points=[(-0.65,0.32,0.9),(-0.65,0.32,1.13)]
points += [(-0.65,0.18+0.14*math.cos(t*math.pi/20),1.13+0.14*math.sin(t*math.pi/20)) for t in range(21)]
tube("gooseneck_faucet", points, 0.012, brass)
box("magazine_cover",(-0.91,-0.22,0.933),(0.29,0.21,0.006),dark,0.002)
for side in [-1,1]:
    page=box("open_magazine_page",(-0.91+side*0.073,-0.22,0.942),(0.147,0.203,0.004),paper,0.001)
    page.rotation_euler.y=side*math.radians(-4)
    for line in range(8):
        box("printed_page_line",(-0.91+side*0.073,-0.28+line*0.016,0.947),(0.115,0.0014,0.0003),dark)
export("marble_island")

chair_ivory=seat_leather_technical_maps()
for name,mat,height in [("dining_chair",chair_ivory,0.77),("counter_stool",leather,0.98)]:
    seat_z=0.45 if name=="dining_chair" else 0.66
    upholstered_seat("filled_rounded_seat",seat_z,chair_ivory)
    base=upholstered_pedestal("continuous_padded_base",seat_z,mat,"dining" if name=="dining_chair" else "stool")
    back=upholstered_back("continuous_wraparound_back",seat_z,height,mat)
    if name=="counter_stool":
        hole=sphere("backrest_oval_cutout",(0,0.25,seat_z+0.12),(0.059,0.18,0.041),mat,64,32)
        for modifier in list(back.modifiers):
            bpy.context.view_layer.objects.active=back
            bpy.ops.object.modifier_apply(modifier=modifier.name)
        cut=back.modifiers.new("stitched_oval_back_opening","BOOLEAN")
        cut.operation="DIFFERENCE"; cut.solver="EXACT"; cut.object=hole
        bpy.context.view_layer.objects.active=back
        bpy.ops.object.modifier_apply(modifier=cut.name)
        bpy.data.objects.remove(hole,do_unlink=True)
        # The stool's back and base are one upholstered body, without a seam
        # or overlapping rim where separate primitives met in the first model.
        join=base.modifiers.new("integrated_upholstered_body","BOOLEAN")
        join.operation="UNION";join.solver="EXACT";join.object=back
        bpy.context.view_layer.objects.active=base
        bpy.ops.object.modifier_apply(modifier=join.name)
        bpy.data.objects.remove(back,do_unlink=True)
        smooth(base)
        base.data.set_sharp_from_angle(angle=math.radians(50))
    # Fine seam follows the actual seat's rounded horizontal contour.
    points=[]
    for j in range(128):
        a=math.tau*j/128
        points.append((.242*math.copysign(abs(math.cos(a))**.48,math.cos(a)),
                       -.025+.231*math.copysign(abs(math.sin(a))**.48,math.sin(a)),seat_z+.023))
    tube("fine_leather_seat_seam",points,.0012,chair_ivory,True)
    export(name)
    mtl=OUT/f"{name}.mtl";blocks=mtl.read_text().split("newmtl ")
    for i,block in enumerate(blocks):
        if block.splitlines() and block.splitlines()[0] in {"camel_leather","dining_ivory_leather"}:
            block="\n".join(line for line in block.splitlines() if not line.startswith(("Kd ","Ns ","Pr ","map_Bump ","map_Pr ")))
            blocks[i]=block+"\nKd 1.0 1.0 1.0\nNs 19.4688\nPr 0.61\nmap_Bump textures/seat-leather-normal.png\nmap_Pr textures/seat-leather-roughness.png\n"
    mtl.write_text("newmtl ".join(blocks))
    if name == "counter_stool":
        stats[name]["source17_physical_geometry"] = refine_counter_stool(OUT)
        stats[name]["triangles"] = stats[name]["source17_physical_geometry"]["triangles"]
        stats[name]["material_sections"] = 3
        stats[name]["exported_material_sections"] = 3

cylinder("round_marble_top",(0,0,0.745),0.70,0.055,marble,96)
for a in [0,2*math.pi/3,4*math.pi/3]:
    box("marble_pier",(0.33*math.cos(a),0.33*math.sin(a),0.355),(0.20,0.18,0.71),marble,0.015)
cylinder("clear_bouquet_vase",(0,0,0.875),0.070,0.205,glass,48)
for j in range(21):
    a=j*2.399963
    radius=0.17*math.sqrt((j+1)/21)
    tip=(radius*math.cos(a),radius*math.sin(a),1.12+0.08*math.sin(j*1.61))
    tube("flower_stem",[(0,0,0.79),tip],0.0025,green)
    leaf=sphere("bouquet_leaf",(tip[0]*0.7,tip[1]*0.7,tip[2]-0.10),(0.049,0.021,0.006),green,12,6)
    leaf.rotation_euler.z=a
    leaf.rotation_euler.y=0.25
    for k in range(5):
        t=k*math.tau/5
        flower=sphere("white_flower_petal",(tip[0]+0.021*math.cos(t),tip[1]+0.021*math.sin(t),tip[2]),(0.027,0.017,0.006),petal,12,6)
        flower.rotation_euler.z=t
    sphere("flower_center",tip,(0.008,0.008,0.005),green,10,5)
export("round_dining_table")

# Three nested necklace loops face the west-facing kitchen camera. Small
# plan-angle differences retain their separation in the oblique dining view.
for span,sag,z,angle,offset in [
    (0.93,2.06,2.18,math.pi/2,0.00),
    (0.82,1.78,2.18,math.pi/2-0.15,-0.12),
    (0.70,1.50,2.18,math.pi/2+0.15,0.12),
]:
    direction=Vector((math.cos(angle),math.sin(angle),0))
    side=Vector((-direction.y,direction.x,0))
    points=[tuple(direction*(span*(2*t/80-1))+side*offset+
                  Vector((0,0,z-sag*(1-(2*t/80-1)**2)))) for t in range(81)]
    tube("bronze_chain",points,0.007,brass)
    for i,p in enumerate(points):
        if i%2==0:
            crystal=cylinder("cut_crystal",p,0.016,0.039,glass,12)
            tangent=Vector(points[min(i+1,80)])-Vector(points[max(i-1,0)])
            crystal.rotation_euler=tangent.to_track_quat("Z","Y").to_euler()
    for u in [-span,span]:
        fixing=direction*u+side*offset+Vector((0,0,2.2))
        cylinder("ceiling_fixing",tuple(fixing),0.018,0.03,brass,16)
export("necklace_chandelier")
stats["necklace_chandelier"]["source17_physical_geometry"] = refine_necklace(OUT, variant="a")
stats["necklace_chandelier"]["triangles"] = stats["necklace_chandelier"]["source17_physical_geometry"]["triangles"]

cylinder("ceiling_rosette",(0,0,1.32),0.85,0.055,brass,96)
for ring,count in [(0.74,36),(0.58,28),(0.38,18),(0.18,9)]:
    for j in range(count):
        a=2*math.pi*j/count
        length=0.50+random.random()*0.40+(0.74-ring)*0.5
        x,y=ring*math.cos(a),ring*math.sin(a)
        tube("fine_chain",[(x,y,1.29),(x,y,1.29-length)],0.0017,brass)
        for k in range(4): sphere("crystal_drop",(x,y,1.29-length*(k+1)/4),(0.013,0.013,0.024),glass,8,4)
        sphere("terminal_crystal",(x,y,1.29-length),(0.021,0.021,0.043),glass,8,4)
export("crystal_chandelier")

def wall_cladding(include_skirting):
    for i in range(5):
        box("veneer_panel",(-1.2+i*0.60,0,1.5),(0.598,0.06,3.0),wood,0.002)
    for i in range(48):
        box("upper_fluted_veneer",(-1.47+i*0.0625,-0.038,2.32),(0.023,0.018,1.16),wood,0.009)
    if include_skirting:
        box("bronze_skirting",(0,-0.04,0.06),(3.0,0.025,0.10),brass,0.002)

wall_cladding(True)
export("wall_panelling")
wall_cladding(False)
export("wall_panelling_upper")

box("louver_frame",(0,0,1.5),(0.82,0.13,3.0),wood,0.003)
for j in range(54):
    slat=box("angled_louver",(0,-0.09,0.18+j*0.049),(0.68,0.06,0.024),wood,0.002)
    slat.rotation_euler.x=math.radians(-25)
for x in [-0.15,0.15]:
    # Alternating cut facets give the cylindrical crystal its woven relief.
    vertices=[]
    around, rows=32, 17
    for row in range(rows):
        for k in range(around):
            a=math.tau*k/around
            r=0.050+(0.007 if (row+k)%2 else 0.0)
            vertices.append((x+r*math.cos(a),-0.21+r*math.sin(a),2.11+0.38*row/(rows-1)))
    faces=[]
    for row in range(rows-1):
        for k in range(around):
            n=(k+1)%around
            faces.append((row*around+k,row*around+n,(row+1)*around+n,(row+1)*around+k))
    mesh=bpy.data.meshes.new("cut_crystal_cylinder")
    mesh.from_pydata(vertices,[],faces);mesh.update()
    obj=bpy.data.objects.new("cut_crystal_cylinder",mesh)
    bpy.context.collection.objects.link(obj);assign(obj,glass)
    for z in [2.10,2.50]: cylinder("crystal_bronze_collar",(x,-0.21,z),0.058,0.012,brass,32)
    cylinder("sconce_core",(x,-0.21,2.30),0.007,0.34,warm,12)
    tube("bronze_lamp_support",[(x,-0.13,2.04),(x,-0.21,2.04),(x,-0.21,2.10)],0.009,brass)
box("sconce_mount",(0,-0.13,2.04),(0.39,0.06,0.028),dark,0.008)
export("louver_sconce")

# BEGIN_WINE_PARTITION_11
# The reference is a glazed room divider with sparse metal bottle pegs,
# narrow door stiles and a clear centre. Dense rows of upright bottles hide
# the opposite room and do not reproduce its silhouette.
for y in [-.175, .175]:
    for i in range(7):
        x = -1.8 + i*.6
        box("slender_door_stile",(x,y,1.5),(.018,.022,3.0),dark,.0015)
    for z in [.014,2.986]:
        box("slender_door_rail",(0,y,z),(3.618,.022,.028),dark,.0015)
    for i in range(6):
        x = -1.5 + i*.6
        box("full_height_door_glass",(x,y,1.5),(.578,.006,2.946),glass)
        for z in [.35,1.50,2.65]:
            box("small_bronze_door_hinge",(x-.280,y-.018,z),(.018,.018,.042),brass,.003)
    for x in [-.31,.31]:
        box("vertical_bronze_door_pull",(x,y-.025,1.26),(.009,.032,.24),brass,.002)

for x in [-1.23,1.23]:
    box("rack_veneer_backing",(x,.133,1.48),(1.05,.018,2.80),wood,.002)
    for column in range(4):
        cx = x-.375+column*.25
        box("bottle_rack_vertical_bar",(cx,.111,1.58),(.009,.014,2.52),brass,.001)
        for row in range(14):
            z = .40+row*.18
            for side in [-1,1]:
                px = cx+side*.027
                tube("paired_bottle_support_peg",[(px,.105,z),(px,-.075,z),(px,-.083,z+.015)],.0032,brass)
    box("low_rack_bronze_plinth",(x,.025,.075),(1.08,.29,.15),brass,.003)
export("wine_partition")
# END_WINE_PARTITION_11

box("millwork_back",(0,0.27,1.5),(2.66,0.06,3.0),wood,0.003)
for x in [-1.30,1.30]: box("millwork_side",(x,0,1.5),(0.06,0.60,3.0),wood,0.003)
box("stone_counter",(0.22,0,0.86),(2.14,0.62,0.07),marble,0.006)
box("marble_splash",(0.22,0.22,1.21),(2.14,0.04,0.65),marble,0.003)
box("upper_veneer",(0.22,0.05,2.36),(2.14,0.44,1.28),wood,0.005)
for x in [-0.83,1.27]: box("stone_recess_frame",(x,-0.20,1.45),(0.045,0.16,1.17),marble,0.004)
box("stone_recess_header",(0.22,-0.20,2.015),(2.14,0.16,0.045),marble,0.004)
box("bronze_display_back",(0.22,0.17,1.61),(2.06,0.025,0.16),brass,0.002)
for x in [-0.55,-0.03,0.49,1.01]: box("bronze_display_divider",(x,0.09,1.61),(0.016,0.17,0.16),brass,0.002)
box("recessed_light",(0.22,0.03,1.73),(2.02,0.035,0.018),warm,0.004)
box("lower_cabinet",(0.22,0.025,0.41),(2.08,0.50,0.76),wood,0.004)
for x in [-0.57,-0.05,0.47,0.99]:
    box("drawer_joint",(x,-0.233,0.43),(0.006,0.01,0.73),dark)
box("wine_refrigerator",(-1.05,-0.03,0.96),(0.42,0.52,1.76),dark,0.009)
box("wine_refrigerator_glass",(-1.05,-0.30,0.96),(0.36,0.009,1.65),glass,0.006)
for z in [0.27,0.50,0.73,0.96,1.19,1.42,1.65]: box("wine_refrigerator_rack",(-1.05,-0.31,z),(0.34,0.035,0.015),brass,0.002)
box("wine_refrigerator_handle",(-0.895,-0.335,1.18),(0.009,0.014,0.45),brass,0.003)
export("dining_storage")

for x in [-0.985,0,0.985]:
    box("black_frame",(x,0,1.5),(0.025,0.12,3.0),dark,0.002)
for z in [0.012,1.55,2.988]:
    box("black_frame",(0,0,z),(2.0,0.12,0.025),dark,0.002)
for x in [-0.495,0.495]:
    box("low_iron_glass",(x,0,1.5),(0.965,0.008,2.97),glass)
export("framed_opening")

# Pleated curtains carry folds in their geometry and can be stretched in the Home Model.
vertices=[]
faces=[]
segments=120
for row,z in enumerate([0.0,0.06,0.75,1.5,2.25,2.94,3.0]):
    for i in range(segments+1):
        x=i/segments
        y=0.034*math.sin(i/segments*math.pi*24)
        vertices.append((x-0.5,y,z))
for row in range(6):
    for i in range(segments):
        a=row*(segments+1)+i
        faces.append((a,a+1,a+segments+2,a+segments+1))
mesh=bpy.data.meshes.new("pleats")
mesh.from_pydata(vertices,[],faces)
obj=bpy.data.objects.new("full_height_drapery",mesh)
bpy.context.collection.objects.link(obj)
assign(obj,cream)
solid=obj.modifiers.new("woven_thickness","SOLIDIFY")
solid.thickness=0.002
smooth(obj)
export("curtain")

(ROOT / "asset-stats.json").write_text(json.dumps(stats,indent=2)+"\n")
print(f"Exported {len(stats)} original reference assets")
