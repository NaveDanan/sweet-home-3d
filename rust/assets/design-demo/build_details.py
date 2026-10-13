"""Original detailed architectural and furnishing assets for design-demo.pdf.

Run with Blender --background --python build_details.py. The output is editable
neutral Y-up OBJ/MTL and explicit PBR textures for the production importer.
Shapes, textures and details are original reconstructions, not exact source CAD.
No dining or build_other model is regenerated or overwritten by this script.
"""
from pathlib import Path
import json
import math
import random
import bpy
from mathutils import Vector
import sys
sys.path.insert(0, str(Path(__file__).resolve().parent))
from obj_consolidation import consolidate_obj
from bedroom_fabric import bind_bedroom_albedo
from authored_emission import bind_authored_emission_modulation
from physical_linen import apply_physical_linen
from bedroom_upholstery_finish import apply_upholstery_finish
from bedroom_washed_oak import apply_bedroom_washed_oak
from bedroom_rug import apply_bedroom_rug

HELPERS = Path(__file__).with_name("build.py")
exec(compile(HELPERS.read_text(encoding="utf-8").split("stats = {}", 1)[0], str(HELPERS), "exec"), globals())
WOOD_GRAIN_VERTICAL = False
wood = material("walnut_veneer", (0.58, 0.44, 0.29), 0.45, texture="wood")
stats = {}
random.seed(862)


def mesh_object(name, vertices, faces, mat, smooth_faces=True):
    mesh = bpy.data.meshes.new(name)
    mesh.from_pydata(vertices, [], faces)
    mesh.update()
    obj = bpy.data.objects.new(name, mesh)
    bpy.context.collection.objects.link(obj)
    assign(obj, mat)
    if smooth_faces:
        smooth(obj)
    return obj


def perimeter(w, d, z, radius, segments=12):
    """Counterclockwise rounded rectangle, with no diagonal corner jumps."""
    r = min(radius, w / 2, d / 2)
    points = []
    for cx, cy, a0 in [(w/2-r, d/2-r, 0), (-w/2+r, d/2-r, 90),
                       (-w/2+r, -d/2+r, 180), (w/2-r, -d/2+r, 270)]:
        for i in range(segments + 1):
            a = math.radians(a0 + 90*i/segments)
            points.append((cx + r*math.cos(a), cy + r*math.sin(a), z))
    return points


def radial_loft(name, profiles, mat, segments=64, width_scale=1, depth_scale=1):
    vertices = [(r*width_scale*math.cos(i*math.tau/segments),
                 r*depth_scale*math.sin(i*math.tau/segments), z)
                for r, z in profiles for i in range(segments)]
    faces = []
    for j in range(len(profiles)-1):
        for i in range(segments):
            n = (i+1) % segments
            faces.append((j*segments+i, j*segments+n, (j+1)*segments+n, (j+1)*segments+i))
    faces += [tuple(range(segments-1, -1, -1)),
              tuple((len(profiles)-1)*segments+i for i in range(segments))]
    return mesh_object(name, vertices, faces, mat)


def woven_strip(name, points, width, vertical, mat):
    """A real relieved ribbon with two face triangles per weave interval."""
    vertices = []
    offset = Vector((width/2, 0, 0) if vertical else (0, 0, width/2))
    for point in points:
        p = Vector(point)
        vertices += [tuple(p-offset), tuple(p+offset)]
    faces = []
    for i in range(len(points)-1):
        a = 2*i
        faces.append((a, a+1, a+3, a+2) if vertical else (a, a+2, a+3, a+1))
    return mesh_object(name, vertices, faces, mat)


def save_image(label, rgb, technical=False):
    import numpy as np
    height, width, _ = rgb.shape
    rgba = np.ones((height, width, 4), dtype=np.float32)
    rgba[:, :, :3] = np.clip(rgb, 0, 1)
    image = bpy.data.images.new(label, width=width, height=height)
    if technical:
        image.colorspace_settings.name = "Non-Color"
    image.pixels.foreach_set(rgba.ravel())
    image.filepath_raw = str(OUT / "textures" / f"{label}.png")
    image.file_format = "PNG"
    image.save()


def create_rug_maps():
    """Photometric cotton/wool-like yarn detail plus original mottled motifs."""
    import numpy as np
    size = 1024
    yy, xx = np.mgrid[0:size, 0:size]
    x, y = xx / size, yy / size
    rng = np.random.default_rng(862)
    yarn = 0.025*np.sin(xx*math.tau/5) + 0.018*np.cos(yy*math.tau/7)
    noise = rng.normal(0, 0.024, (size, size))
    # Independent random waves avoid visible repeated rows in the large motif.
    coarse = np.zeros((size, size))
    fine = np.zeros((size, size))
    for _ in range(28):
        angle, frequency, phase = rng.uniform(0, math.tau), rng.uniform(4, 19), rng.uniform(0, math.tau)
        coarse += np.sin((x*math.cos(angle) + y*math.sin(angle)*1.4)*frequency*math.tau + phase)
    coarse /= math.sqrt(28/2)
    for _ in range(16):
        angle, frequency, phase = rng.uniform(0, math.tau), rng.uniform(27, 87), rng.uniform(0, math.tau)
        fine += np.sin((x*math.cos(angle)+y*math.sin(angle))*frequency*math.tau+phase)
    fine /= math.sqrt(16/2)
    black = (coarse + fine*.36 > .73) & ((fine > -.28) | (coarse > 1.34))
    edge = np.minimum.reduce([x, 1-x, y, 1-y])
    palette = {"ivory_black_rug": (0.72, 0.70, 0.63),
               "ivory_rug": (0.76, 0.71, 0.62), "gray_rug": (0.25, 0.27, 0.26)}
    for label, color in palette.items():
        shade = 1 + yarn + noise + coarse*0.035
        if label == "ivory_black_rug":
            shade *= np.where(black & (edge > 0.014), np.clip(0.10 + 0.025*fine, .05, .16), 1)
        if label == "gray_rug":
            shade += 0.07*np.sin(xx*math.tau/9)
        rgb = shade[:, :, None] * np.array(color)[None, None, :]
        rgb[edge < 0.012] *= 0.84
        save_image(f"{label}-base", rgb)
    dx = 0.18*np.cos(xx*math.tau/5) + rng.normal(0, 0.025, (size, size))
    dy = 0.14*np.sin(yy*math.tau/7)
    normal = np.stack([0.5-dx, 0.5-dy, np.sqrt(np.maximum(0, 1-dx*dx-dy*dy))*0.5+0.5], axis=2)
    save_image("rug-normal", normal, True)
    rough = 0.88 + 0.04*np.sin(xx*math.tau/5) + rng.normal(0, 0.018, (size, size))
    save_image("rug-roughness", np.repeat(rough[:, :, None], 3, axis=2), True)


create_rug_maps()
import numpy as np
save_image("detail-warm-emission", np.ones((4, 4, 3)) * np.array((1.0, .73, .41)))
save_image("detail-fire-emission", np.ones((4, 4, 3)) * np.array((1.0, .25, .025)))
ivory = material("detail_ivory_linen", (0.82, 0.78, 0.68), 0.83, texture="ivory_fabric")
white = material("warm_porcelain", (0.87, 0.85, 0.78), 0.17)
mirror = material("architectural_silver_mirror", (0.85, 0.86, 0.86), 0.008, 1.0)
steel = material("brushed_stainless", (0.44, 0.47, 0.48), 0.28, 0.98)
felt = material("matte_game_felt", (0.29, 0.26, 0.20), 0.98)
tile = material("ivory_game_tile", (0.87, 0.86, 0.77), 0.36)
red = material("generic_game_red", (0.35, 0.045, 0.025), 0.52)
flame = material("fireplace_amber_glow", (1.0, 0.25, 0.025), 0.4, emission=3.0)
tv = material("television_dark_glass", (0.005, 0.006, 0.008), 0.09, 0.22)
clear = material("frameless_clear_glass", (0.89, 0.94, 0.95), 0.025, opacity=0.14)
fine_wood = material("woven_oak", (0.66, 0.56, 0.40), 0.63, texture="wood")


def bedside_padded_wing():
    """Closed padded vertical panel with a convex face and soft, rounded ends."""
    # Authoring front is Blender -Y. The XZ outline is counterclockwise when
    # viewed from that side; rear-to-front loops retain outward body winding.
    profiles = [(.080,.86,.955),(.073,.95,.988),(.053,1,1),
                (-.040,1,1),(-.061,.97,.988),(-.079,.90,.96)]
    outlines = [perimeter(.90*w,1.10*h,0,.085,18) for _,w,h in profiles]
    count = len(outlines[0])
    vertices = [(x,y,z+.55) for (y,_,_),outline in zip(profiles,outlines) for x,z,_ in outline]
    faces = []
    for ring in range(len(profiles)-1):
        for i in range(count):
            j=(i+1)%count
            faces.append((ring*count+i,ring*count+j,(ring+1)*count+j,(ring+1)*count+i))
    rear = len(vertices)
    vertices.append((0,.080,.55))
    for i in range(count):
        j=(i+1)%count
        faces.append((rear,j,i))
    # Concentric face rings keep the edge gently filled rather than stretching
    # a single cap across the entire padded front.
    outer = (len(profiles)-1)*count
    outline = outlines[-1]
    for radius in [.80,.55,.28]:
        inner = len(vertices)
        vertices += [(x*radius,-.080-.002*(1-radius*radius),z*radius+.55) for x,z,_ in outline]
        for i in range(count):
            j=(i+1)%count
            faces.append((outer+i,outer+j,inner+j,inner+i))
        outer = inner
    centre = len(vertices)
    vertices.append((0,-.082,.55))
    for i in range(count):
        faces.append((centre,outer+i,outer+(i+1)%count))
    padded = mesh_object("soft_linen_bedside_wing",vertices,faces,ivory)
    padded["preserve_uv"] = True
    uv = padded.data.uv_layers.new(name="UVMap").data
    for face in padded.data.polygons:
        axis = max(range(3),key=lambda i:abs(face.normal[i]))
        axes = [(1,2),(0,2),(0,1)][axis]
        for loop in face.loop_indices:
            point = padded.data.vertices[padded.data.loops[loop].vertex_index].co
            # The existing analytic image has64 yarn repeats. Scale by5.2/m
            # for a3mm weave, rather than enlarging it to upholstery checks.
            uv[loop].uv = (point[axes[0]]*5.2,point[axes[1]]*5.2)
    outline = perimeter(.90*.97,1.10*.988,0,.085,24)
    tube("wing_edge_piping",[(x,-.0618,z+.55) for x,z,_ in outline],.0014,ivory,True)


def bedside_reading_sconce():
    """Wall plate, bronze pivot and tilted black head with a small warm lens."""
    black = material("satin_black_reading_sconce",(.014,.017,.018),.34,.40)
    box("slim_black_wall_mount",(0,.010,.190),(.070,.012,.380),black,.003)
    direction = Vector((0,-.42,-.907524)).normalized()
    pivot = Vector((0,-.005,.330))
    hinge = cylinder("bronze_reading_head_hinge",tuple(pivot),.008,.030,brass,40)
    hinge.rotation_euler.y = math.pi/2
    for x in [-.016,.016]:
        cap = cylinder("black_hinge_end_cap",(x,pivot.y,pivot.z),.0065,.003,black,32)
        cap.rotation_euler.y = math.pi/2
    head = box("tilted_reading_head",tuple(pivot+direction*.060),(.027,.022,.120),black,.003)
    head.rotation_euler = direction.to_track_quat("Z","Y").to_euler()
    face = pivot+direction*.121
    ring = cylinder("fine_bronze_emitter_bezel",tuple(face),.0107,.0025,brass,48)
    ring.rotation_euler = direction.to_track_quat("Z","Y").to_euler()
    lens = cylinder("tiny_warm_optoemitter",tuple(face+direction*.0016),.0077,.0012,warm,48)
    lens.rotation_euler = ring.rotation_euler
    switch = cylinder("small_power_button",(0,.002,.041),.0048,.002,black,32)
    switch.rotation_euler.x = math.pi/2


def export_detail(name, pages, gaps):
    bpy.context.view_layer.update()
    evaluated = bpy.context.evaluated_depsgraph_get()
    triangles = 0
    for obj in bpy.context.scene.objects:
        if obj.type in {"MESH", "CURVE"}:
            evaluated_obj = obj.evaluated_get(evaluated)
            mesh = evaluated_obj.to_mesh()
            mesh.calc_loop_triangles()
            triangles += len(mesh.loop_triangles)
            evaluated_obj.to_mesh_clear()
    objects = list(bpy.context.scene.objects)
    bpy.ops.object.select_all(action="SELECT")
    for obj in objects:
        bpy.context.view_layer.objects.active = obj
        if obj.type == "CURVE":
            bpy.ops.object.convert(target="MESH")
        if obj.type == "MESH" and not obj.get("preserve_uv"):
            if not obj.data.uv_layers:
                obj.data.uv_layers.new(name="UVMap")
            uv = obj.data.uv_layers.active.data
            for face in obj.data.polygons:
                axis = max(range(3), key=lambda i: abs(face.normal[i]))
                axes = [(1, 2), (0, 2), (0, 1)][axis]
                for loop in face.loop_indices:
                    p = obj.matrix_world @ obj.data.vertices[obj.data.loops[loop].vertex_index].co
                    uv[loop].uv = (p[axes[1]]*.55, p[axes[0]]*.55) if any(m in obj.data.materials[:] for m in [wood, fine_wood]) else (p[axes[0]]*.55, p[axes[1]]*.55)
    bpy.ops.wm.obj_export(filepath=str(OUT / f"{name}.obj"), export_selected_objects=True,
                          forward_axis="NEGATIVE_Z", up_axis="Y", export_triangulated_mesh=True,
                          export_materials=True, export_pbr_extensions=True, path_mode="RELATIVE")
    exported_material_sections = consolidate_obj(OUT / f"{name}.obj", name)
    mapping = {"walnut_veneer": ("wood-normal.png", "wood-roughness.png"),
               "woven_oak": ("wood-normal.png", "wood-roughness.png"),
               "polished_calacatta_viola": ("viola-normal.png", "viola-roughness.png"),
               "detail_ivory_linen": ("fabric-normal.png", "fabric-roughness.png")}
    for role in ["ivory_black_rug", "ivory_rug", "gray_rug"]:
        mapping[role] = ("rug-normal.png", "rug-roughness.png")
    mtl = OUT / f"{name}.mtl"
    blocks = mtl.read_text().split("newmtl ")
    patched = [blocks[0]]
    for block in blocks[1:]:
        label = block.splitlines()[0]
        if "map_Kd " in block:
            block = "\n".join(line for line in block.splitlines() if not line.startswith("Kd ")) + "\nKd 1.0 1.0 1.0\n"
        if label in mapping:
            n, r = mapping[label]
            block += f"map_Bump textures/{n}\nmap_Pr textures/{r}\n"
        if label in {"warm_light", "fireplace_amber_glow"}:
            image_label = "detail-warm-emission" if label == "warm_light" else "detail-fire-emission"
            block += f"map_Ke textures/{image_label}.png\n"
        patched.append(block)
    mtl.write_text("newmtl ".join(patched))
    bind_authored_emission_modulation(mtl)
    bind_bedroom_albedo(mtl, name)
    physical_linen = apply_physical_linen(OUT, name)
    bedroom_oak = apply_bedroom_washed_oak(OUT, name)
    upholstery_finish = apply_upholstery_finish(OUT, name) if name == "bedside_upholstered_wing" else None
    bedroom_pile = apply_bedroom_rug(OUT, name)
    bounds = [obj.matrix_world @ Vector(corner) for obj in bpy.context.scene.objects if obj.type == "MESH" for corner in obj.bound_box]
    lo = [min(p[i] for p in bounds) for i in range(3)]
    hi = [max(p[i] for p in bounds) for i in range(3)]
    stats[name] = {"dimensions_cm": [100*(hi[i]-lo[i]) for i in range(3)],
                   "minimum_cm": [100*v for v in lo], "objects": len(objects), "exported_meshes": 1,
                   "exported_material_sections": exported_material_sections,
                   "triangles": triangles, "model": f"models/{name}.obj", "reference_pages": pages,
                   "remaining_gaps": gaps, "geometry_source": "Original deterministic Blender reconstruction",
                   "geometry_license": "GPL-2.0-or-later"}
    if physical_linen["binding"]["materials"]:
        stats[name]["physical_linen"] = physical_linen
    if bedroom_oak is not None:
        stats[name]["source17_washed_oak"] = bedroom_oak
    if upholstery_finish is not None:
        stats[name]["source16_upholstery_finish"] = upholstery_finish
    if bedroom_pile is not None:
        stats[name]["physical_pile"] = bedroom_pile
        stats[name]["remaining_gaps"] = ["Reference rug pile silhouette and wear remain inferred"]
    bpy.ops.object.select_all(action="SELECT")
    bpy.ops.object.delete(use_global=False)


def rug(name, w, d, radius):
    mat = material(name, (0.8, 0.8, 0.8), 0.91, texture=name)
    edge_mat = material(f"{name}_binding", (0.56, 0.53, 0.47) if name != "gray_rug" else (0.19, 0.21, 0.20), 0.95)
    outline = perimeter(w, d, 0, radius, 20)
    count = len(outline)
    vertices = [(0, 0, 0.012)]
    rings = 22
    for j in range(1, rings+1):
        s = j/rings
        for i, (x, y, _) in enumerate(outline):
            ripple = 0.0008*math.sin(x*47+y*63)*math.sin(s*math.pi)
            vertices.append((x*s, y*s, 0.012 + ripple))
    bottom = len(vertices)
    vertices += [(x, y, 0.003) for x, y, _ in outline]
    faces = [(0, 1+i, 1+(i+1)%count) for i in range(count)]
    for j in range(rings-1):
        a = 1+j*count
        b = a+count
        for i in range(count):
            n = (i+1)%count
            faces.append((a+i, b+i, b+n, a+n))
    last = 1+(rings-1)*count
    faces += [(last+i, bottom+i, bottom+(i+1)%count, last+(i+1)%count) for i in range(count)]
    faces += [tuple(bottom+i for i in range(count-1, -1, -1))]
    obj = mesh_object("woven_pile_surface", vertices, faces, mat)
    obj["preserve_uv"] = True
    uv = obj.data.uv_layers.new(name="UVMap").data
    for face in obj.data.polygons:
        for loop in face.loop_indices:
            p = obj.data.vertices[obj.data.loops[loop].vertex_index].co
            uv[loop].uv = (p.x/w+0.5, p.y/d+0.5)
    tube("bound_rug_edge", perimeter(w-.010, d-.010, .010, radius-.005, 20), .004, edge_mat, True)
    # Short irregular fibers at the perimeter give the border a real silhouette.
    fiber_vertices, fiber_faces = [], []
    for i in range(1152):
        t = i / 1152 * count
        j = int(t) % count
        frac = t-int(t)
        a = Vector(outline[j])
        b = Vector(outline[(j+1)%count])
        p = a.lerp(b, frac)
        tangent = (b-a).normalized()
        outward = Vector((tangent.y, -tangent.x, 0))
        p += outward * random.uniform(-.006, .002)
        width = .0008
        lean = outward*random.uniform(.001, .004)
        top = p+lean+Vector((0, 0, random.uniform(.011, .018)))
        index = len(fiber_vertices)
        fiber_vertices += [tuple(p-tangent*width+Vector((0, 0, .008))), tuple(p+tangent*width+Vector((0, 0, .008))), tuple(top)]
        fiber_faces.append((index, index+1, index+2))
    mesh_object("individual_border_pile", fiber_vertices, fiber_faces, edge_mat, False)
    export_detail(name, [25, 26, 38, 41, 58], ["Original analytic yarn and mottled pattern; reference pile, motif and wear differ"])


rug("ivory_black_rug", 6.8, 5.2, .43)
rug("ivory_rug", 4.25, 3.70, .025)
rug("gray_rug", 1.05, .62, .01)

# Foyer terminal feature: polished veined slabs, stepped surround, bronze slit.
box("stone_backing", (0, .028, 1.46), (1.72, .035, 2.92), dark, .006)
for x in [-.43, .43]:
    box("bookmatched_stone_slab", (x, -.007, 1.54), (.838, .038, 2.72), marble, .003)
box("bronze_light_recess", (0, -.035, 1.77), (.135, .035, 1.93), brass, .004)
box("warm_inset_light", (0, -.061, .885), (.119, .013, .026), warm, .002)
box("stone_floating_plinth", (0, -.003, .135), (1.70, .084, .17), marble, .004)
for x in [-.864, .864]:
    box("bronze_side_trim", (x, -.007, 1.46), (.012, .061, 2.92), brass, .002)
box("recessed_plinth_light", (0, -.032, .045), (1.66, .019, .022), warm, .002)
export_detail("marble_wall_panel", [7, 14], ["Vein placement is original Viola texture; exact bookmatching and fixture dimensions inferred"])

# Bath mirror and lights preserve thin physical glass and separate metal trims.
for x in [-.535, .535]:
    box("silver_mirror_sheet", (x, 0, .62), (1.052, .010, 1.22), mirror, .002)
for x in [-1.075, 0, 1.075]:
    box("bronze_mirror_mullion", (x, -.014, .62), (.010, .027, 1.235), brass, .001)
for x in [-.82, .82]:
    box("vertical_diffuser", (x, -.019, .62), (.022, .014, 1.20), warm, .003)
for z in [.0025, 1.235]:
    box("bronze_mirror_edge", (0, -.014, z), (2.16, .027, .009), brass, .001)
export_detail("vanity_mirror", [56, 58, 59], ["Mirror reflection depends on live renderer; exact bronze extrusion profile inferred"])

# Wall-mounted open-rim porcelain bowl, lid ring and genuine recessed cavity.
body = radial_loft("vitreous_outer_body", [(.09, .015), (.15, .025), (.18, .07), (.22, .19), (.235, .32), (.232, .36)], white, 72, .86, 1.30)
body.location.y = -.03
inner = radial_loft("concave_inner_bowl", [(.229, .36), (.212, .347), (.20, .305), (.135, .17), (.055, .10), (.03, .095)], white, 72, .86, 1.30)
inner.location.y = -.03
for z, mat in [(.369, white), (.378, white)]:
    points = [(.200*math.cos(i*math.tau/96), -.03+.29*math.sin(i*math.tau/96), z) for i in range(96)]
    tube("soft_close_seat_ring", points, .017 if z < .375 else .006, mat, True)
box("rear_wall_mount", (0, .225, .22), (.29, .14, .25), white, .045)
for x in [-.13, .13]:
    cylinder("seat_hinge", (x, .195, .389), .012, .018, steel, 20)
box("flush_plate", (0, .312, .67), (.24, .015, .15), steel, .01)
for x, radius in [(-.038, .028), (.040, .021)]:
    button = cylinder("dual_flush_button", (x, .301, .67), radius, .004, steel, 32)
    button.rotation_euler.x = math.pi/2
export_detail("wall_toilet", [56, 58], ["Unpictured porcelain model is inferred from plan; flush plate included above the bowl"])

box("tempered_door", (0, 0, 1.10), (.835, .009, 2.19), clear, .001)
box("clear_overlight", (0, 0, 2.455), (.835, .009, .48), clear, .001)
for x in [-.422, .422]:
    box("slim_bronze_jamb", (x, 0, 1.35), (.009, .024, 2.70), brass, .001)
box("door_head_rail", (0, 0, 2.21), (.844, .024, .011), brass, .001)
box("overlight_head_rail", (0, 0, 2.70), (.844, .024, .010), brass, .001)
for z in [.36, 1.84]:
    box("pivot_hinge", (-.401, -.014, z), (.026, .023, .071), steel, .005)
for x in [.31, .20]:
    cap = cylinder("door_handle_rosette", (x, -.014, 1.0), .018, .018, steel, 24)
    cap.rotation_euler.x = math.pi/2
tube("horizontal_lever", [(.31, -.035, 1.0), (.31, -.065, 1.0), (.21, -.065, 1.0)], .008, steel)
export_detail("glass_shower_screen", [56, 58], ["Exact glass tint and hardware dimensions inferred; live transparency/reflections renderer dependent"])

# Three dark suspended arcs with local crystal lenses and metal ceiling cups.
for angle, width, sag in [(0, .91, 1.33), (math.pi/2, .64, 1.18), (.72, .72, 1.24)]:
    points = [(width*t*math.cos(angle), width*t*math.sin(angle), .14+sag*t*t) for t in [2*i/80-1 for i in range(81)]]
    tube("black_suspension_arc", points, .008, dark)
    for t in [-1, 1]:
        cylinder("ceiling_cup", (width*t*math.cos(angle), width*t*math.sin(angle), .14+sag), .035, .022, dark, 32)
    for t in [-.32, -.16, 0, .16, .32]:
        p = (width*t*math.cos(angle), width*t*math.sin(angle), .14+sag*t*t)
        sphere("clear_crystal_lens", p, (.052, .052, .062), glass, 20, 12)
        sphere("opal_light_core", p, (.011, .011, .019), warm, 12, 6)
export_detail("black_arc_chandelier", [25, 26, 27], ["Original three-arc fixture; crystal cluster and suspension dimensions differ from photographed product"])

# Rounded wooden games table, recessed felt, drawers and four tile racks.
box("rounded_table_apron", (0, 0, .664), (1.14, 1.14, .145), wood, .065)
box("felt_playing_inset", (0, 0, .742), (.93, .93, .011), felt, .027)
for x in [-.49, .49]:
    for y in [-.49, .49]:
        leg = radial_loft("turned_game_leg", [(.06, .01), (.06, .48), (.078, .49), (.078, .68)], brass, 40)
        leg.location = (x, y, 0)
for y in [-.563, .563]:
    box("apron_drawer_face", (0, y, .657), (.63, .012, .068), wood, .008)
    box("drawer_finger_reveal", (0, y*1.012, .676), (.33, .003, .009), dark, .002)
for side in range(4):
    a = side*math.pi/2
    for i in range(13):
        x, y = -.33+i*.055, -.37
        loc = (x*math.cos(a)-y*math.sin(a), x*math.sin(a)+y*math.cos(a), .767)
        piece = box("unmarked_game_tile", loc, (.044, .026, .041), tile, .003)
        piece.rotation_euler.z = a
        box("tile_top_marker", (loc[0], loc[1], .789), (.012, .007, .0008), red, .0003).rotation_euler.z = a
for x in [-.031, .031]:
    box("ivory_dice", (x, .01, .768), (.023, .023, .024), tile, .003)
    for y in [-.006, .006]:
        cylinder("dice_pip", (x+.004, .01+y, .7803), .0017, .0008, dark, 8)
export_detail("games_table", [29, 30], ["Original table with unbranded generic game pieces; no product CAD or original tile markings"])

# Kitchen base run: visible joints, pulls, stone counter and inset induction rings.
box("cabinet_carcass", (0, .035, .415), (3.84, .53, .73), wood, .003)
box("recessed_toe_kick", (0, .08, .052), (3.77, .43, .104), dark, .002)
box("stone_worktop", (0, 0, .82), (3.92, .62, .042), marble, .004)
for i in range(6):
    x = -1.60+i*.64
    for z, h in [(.236, .297), (.560, .316)]:
        box("bronze_drawer_face", (x, -.247, z), (.632, .026, h), brass, .004)
        box("shadow_gap_pull", (x, -.263, z+h/2-.022), (.50, .010, .012), dark, .003)
box("induction_glass", (-.99, -.02, .845), (.58, .48, .006), tv, .009)
for x in [-1.12, -.86]:
    for y in [-.13, .09]:
        tube("induction_ring", [(x+.075*math.cos(j*math.tau/48), y+.075*math.sin(j*math.tau/48), .849) for j in range(48)], .0014, steel, True)
export_detail("kitchen_base_cabinets", [10, 19], ["Kitchen run details inferred where obscured; exact cabinet metallurgy and appliance layout unavailable"])

# Outdoor pale marble waterfall bar with a physically recessed sink.
for x in [-1.195, 1.195]:
    box("waterfall_end", (x, 0, .46), (.05, .78, .92), marble, .004)
box("island_cabinet", (0, .115, .43), (2.32, .49, .82), white, .004)
for x in [-.77, 0, .77]:
    box("outdoor_front", (x, -.139, .44), (.763, .025, .73), white, .004)
box("stone_top_front", (0, -.30, .938), (2.44, .18, .045), marble, .004)
box("stone_top_back", (0, .30, .938), (2.44, .18, .045), marble, .004)
box("stone_top_left", (-.68, 0, .938), (1.08, .42, .045), marble, .004)
box("stone_top_right", (.70, 0, .938), (1.04, .42, .045), marble, .004)
box("sink_bottom", (.005, 0, .798), (.34, .36, .018), steel, .018)
for x in [-.18, .19]:
    box("sink_wall", (x, 0, .868), (.012, .40, .145), steel, .003)
for y in [-.197, .197]:
    box("sink_wall", (.005, y, .868), (.37, .012, .145), steel, .003)
faucet_points = [(0, .29, .951), (0, .29, 1.16)]
faucet_points += [(0, .16+.13*math.cos(j*math.pi/24), 1.16+.13*math.sin(j*math.pi/24)) for j in range(25)]
tube("arched_outdoor_faucet", faucet_points, .010, brass)
export_detail("bbq_island", [31, 32], ["Pale courtyard marble uses original shared veining; sink and fixture position inferred"])

# Open gas grill with hood shell, physical grate, dials, storage and wheels.
box("grill_body", (0, .02, .52), (1.35, .58, .78), steel, .013)
for x in [-.455, .455]:
    box("grill_cabinet_door", (x, -.282, .48), (.418, .014, .68), steel, .012)
    tube("cabinet_pull", [(x-.038, -.31, .48), (x-.038, -.338, .48), (x+.038, -.338, .48), (x+.038, -.31, .48)], .005, steel)
box("firebox", (0, -.04, .945), (.64, .45, .055), dark, .012)
for i in range(29):
    tube("cooking_grate_bar", [(-.29+i*.021, -.235, .98), (-.29+i*.021, .15, .98)], .003, steel)
for z in [1.02, 1.25]:
    box("open_hood_edge", (0, .219, z), (.71, .022, .023), steel, .007)
box("raised_grill_hood", (0, .255, 1.14), (.71, .045, .29), steel, .022)
tube("hood_handle", [(-.21, .215, 1.255), (-.21, .172, 1.255), (.21, .172, 1.255), (.21, .215, 1.255)], .008, steel)
box("front_control_panel", (0, -.29, .90), (.78, .035, .103), steel, .01)
for x in [-.29, -.145, 0, .145, .29]:
    dial = cylinder("burner_control", (x, -.323, .899), .019, .022, dark, 24)
    dial.rotation_euler.x = math.pi/2
    box("dial_index", (x, -.336, .909), (.002, .002, .010), white)
for x in [-.58, .58]:
    for y in [-.19, .21]:
        wheel = cylinder("locking_caster", (x, y, .095), .055, .036, dark, 20)
        wheel.rotation_euler.x = math.pi/2
        box("caster_fork", (x, y, .14), (.030, .035, .065), steel, .004)
for x in [-.19, 0, .19]:
    patty = sphere("generic_grill_food", (x, -.04, 1.0), (.055, .051, .010), leather, 16, 6)
export_detail("bbq_grill", [31, 32], ["Original unbranded grill; reference has separate gas grill and wood cart, this asset represents gas appliance"])

# Timber canopy underside contains individual planks, beams and shadow reveals.
for i in range(57):
    box("ceiling_timber_board", (-2.375+i*.085, 0, .067), (.080, 3.60, .045), wood, .002)
for y in [-1.76, 1.76]:
    box("steel_canopy_edge", (0, y, .12), (4.88, .080, .17), dark, .003)
for x in [-2.40, 2.40]:
    box("steel_canopy_side", (x, 0, .12), (.080, 3.60, .17), dark, .003)
for y in [-1.2, 0, 1.2]:
    box("roof_support_beam", (0, y, .17), (4.75, .065, .12), dark, .003)
export_detail("timber_canopy", [31, 32], ["Canopy extrusion and mounting inferred; individual timber ceiling boards match reference direction"])

# BEGIN_BEDSIDE_11: new resources leave the existing bed/backing unchanged.
bedside_padded_wing()
export_detail("bedside_upholstered_wing",[38,39],["Original low padded wing with edge piping; exact reference linen and corner compression remain approximate"])
bedside_reading_sconce()
export_detail("bedside_reading_sconce",[38,39],["Original hinged reading light; exact manufacturer head and optics remain approximate"])
# END_BEDSIDE_11

# Headboard architectural backing: panels, true interwoven rib relief, light slot.
# BEGIN_WOVEN_INSET_12: photographic width ratio, inferred source width±8cm.
box("headboard_backing", (0, .038, 1.43), (4.25, .065, 2.86), wood, .003)
for x in [-1.70, -.85, 0, .85, 1.70]:
    box("upper_wood_panel", (x, -.002, 2.69), (.839, .025, .335), wood, .002)
woven_width = 3.4223125  # Inferred322.1cm world inset with fixed400/425 scale.
woven_extent = (woven_width-.071)/2
woven_pitch = woven_extent*2/90
box("woven_back_panel", (0, -.025, 1.735), (woven_width, .012, 1.50), ivory, .003)
for i in range(91):
    x = -woven_extent+i*woven_pitch
    points = [(x, -.045+.0025*math.cos(j*math.pi), .995+j*.0185625) for j in range(81)]
    woven_strip("vertical_woven_ribbon", points, .0208*woven_pitch/.036, True, ivory)
for j in range(81):
    z = .995+j*.0185625
    points = [(-woven_extent+i*woven_pitch/2, -.046-.0025*math.cos(i*math.pi), z) for i in range(181)]
    woven_strip("horizontal_woven_ribbon", points, .014025, False, ivory)
box("headboard_cove_light", (0, -.051, 2.51), (woven_width+.039, .014, .019), warm, .002)
export_detail("woven_headboard",[38,39,40],["Inferred322.1cm world cream inset for the inside-room p39 camera,91 columns/81 rows; outer timber unchanged; exact compression remains approximate"])
# END_WOVEN_INSET_12

# Bedroom media panel with real black screen and linear fireplace slot.
for x in [-1.01, 1.01]:
    box("pale_stone_panel", (x, .024, 1.46), (2.006, .060, 2.92), marble, .003)
box("television_metal_frame", (0, -.040, 1.65), (2.25, .035, 1.27), dark, .007)
box("television_screen", (0, -.061, 1.65), (2.215, .006, 1.235), tv, .006)
box("floating_fireplace_ledge", (0, -.145, .56), (3.90, .32, .065), marble, .006)
box("fireplace_black_slot", (0, -.17, .597), (2.69, .15, .008), dark, .003)
for i in range(85):
    x = -1.29+i*.0305
    h = .045+.11*(.5+.5*math.sin(i*2.1))*(.6+.4*math.cos(i*.63))
    sphere("small_amber_flame", (x, -.17, .605+h*.5), (.006, .004, h*.5), flame, 8, 5)
box("low_stone_cabinet", (0, -.055, .39), (3.91, .11, .29), marble, .004)
export_detail("bedroom_media_wall", [41, 42], ["Television uses physically dark glass; original screen imagery unavailable; static flame geometry approximates burner silhouette"])

# Six textured ivory wardrobe doors with recessed black joints and bronze pulls.
box("wardrobe_carcass", (0, .014, 1.45), (3.06, .43, 2.90), wood, .003)
for i in range(6):
    x = -1.275+i*.51
    for z, h in [(.619, 1.218), (1.364, .248), (2.215, 1.44)]:
        box("linen_wrapped_door", (x, -.217, z), (.502, .021, h), ivory, .003)
    box("bronze_horizontal_pull", (x+.194, -.235, 1.364), (.010, .024, .211), brass, .002)
for x in [-1.54, 1.54]:
    box("dark_edge_reveal", (x, -.215, 1.45), (.009, .015, 2.90), dark, .001)
box("black_recessed_plinth", (0, .04, .043), (3.02, .35, .086), dark, .002)
export_detail("ivory_wardrobe", [49, 51, 53], ["Original linen wrap; reference embossed pattern and exact door joint heights differ"])

(ROOT / "detail-asset-stats.json").write_text(json.dumps(stats, indent=2)+"\n")
(ROOT / "detail-sources.json").write_text(json.dumps({
    "geometry": "Original deterministic Blender reconstruction by project; GPL-2.0-or-later",
    "generated_textures": "Original deterministic analytic wool/yarn textures; GPL-2.0-or-later",
    "shared_textures": "See models/textures/sources.json; generated Viola and fabric maps are original project assets",
    "reference": "rust/docs/design-demo.pdf; visual reference only, no copyrighted photograph embedded in output",
    "coordinates": "Authoring metres Z up; OBJ exported Y up",
    "models": list(stats),
}, indent=2)+"\n")
print(json.dumps({"model_count": len(stats), "triangles": sum(v["triangles"] for v in stats.values()), "stats": str(ROOT / "detail-asset-stats.json")}, indent=2))
