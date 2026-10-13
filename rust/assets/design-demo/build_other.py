"""Build original detailed living, bedroom, study, closet and courtyard assets.

Run Blender in background mode. No rendering or external assets are needed.
Coordinates are metres and Z up while authoring, then neutral OBJ exports Y up.
The geometry is an original approximation of the supplied PDF's furniture types,
not a scan of its products or a reproduction of its branded display characters.
"""
from pathlib import Path
import hashlib
import json
import math
import random
import bpy
from mathutils import Vector
import sys
sys.path.insert(0, str(Path(__file__).resolve().parent))
from obj_consolidation import consolidate_obj
from bed_hem_normals import repair_bed_hem_normals
from bedroom_fabric import (generate_bedroom_albedos, bind_bedroom_albedo,
                            calibrate_bedroom_fiber_uv)
from authored_emission import bind_authored_emission_modulation
from physical_linen import apply_physical_linen
from bedroom_foot_compression import refine_bed_foot
from bedroom_padded_bench import build_padded_bench
from bedroom_bouquet import build_bedside_bouquet
from bedroom_supported_cabinet import build_supported_cabinet
from bedroom_washed_oak import apply_bedroom_washed_oak
from bedroom_upholstery_finish import apply_upholstery_finish
from bedroom_cloth import cloth_surface, closed_cloth_mesh, pillow_point

# Reuse the shared helpers without executing or overwriting the dining assets.
HELPERS = Path(__file__).with_name("build.py")
helper_source = HELPERS.read_text(encoding="utf-8").split("stats = {}", 1)[0]
exec(compile(helper_source, str(HELPERS), "exec"), globals())
WOOD_GRAIN_VERTICAL = False
wood = material("walnut_veneer", (0.58, 0.44, 0.29), 0.45, texture="wood")
stats = {}
random.seed(730)


def roundrect(w, d, z, radius=0.08):
    """Ordered perimeter for visible upholstery seams and inset trim."""
    radius = min(radius, w / 2, d / 2)
    points = []
    for cx, cy, start in [(w/2-radius, d/2-radius, 0),
                          (-w/2+radius, d/2-radius, 90),
                          (-w/2+radius, -d/2+radius, 180),
                          (w/2-radius, -d/2+radius, 270)]:
        for j in range(9):
            angle = math.radians(start+j*90/8)
            points.append((cx+radius*math.cos(angle), cy+radius*math.sin(angle), z))
    return points


def woven_maps():
    """Analytic cotton weave. Original technical maps, fixed seed and no imagery."""
    import numpy as np
    size = 512
    y, x = np.mgrid[0:size, 0:size].astype(float)
    yarn = 0.50 * np.sin(x * 2 * math.pi / 8) + 0.50 * np.sin(y * 2 * math.pi / 8)
    fuzz = np.random.default_rng(730).normal(0, 0.012, (size, size))
    shade = 0.95 + 0.025 * yarn + fuzz
    rgba = np.ones((size, size, 4), dtype=np.float32)
    for name, color in [("ivory_fabric", (0.84, 0.81, 0.74)), ("taupe_fabric", (0.48, 0.43, 0.36))]:
        rgba[:, :, :3] = shade[:, :, None] * np.array(color)[None, None, :]
        image = bpy.data.images.new(f"original_{name}", width=size, height=size)
        image.pixels.foreach_set(rgba.ravel())
        image.filepath_raw = str(OUT / "textures" / f"{name}-base.png")
        image.file_format = "PNG"
        image.save()
    dx = 0.13 * np.cos(x * 2 * math.pi / 8)
    dy = 0.13 * np.cos(y * 2 * math.pi / 8)
    rgba[:, :, 0] = 0.5 - dx
    rgba[:, :, 1] = 0.5 - dy
    rgba[:, :, 2] = np.sqrt(np.maximum(0, 1 - dx * dx - dy * dy)) * 0.5 + 0.5
    image = bpy.data.images.new("original_fabric_normal", width=size, height=size)
    image.colorspace_settings.name = "Non-Color"
    image.pixels.foreach_set(rgba.ravel())
    image.filepath_raw = str(OUT / "textures" / "fabric-normal.png")
    image.file_format = "PNG"
    image.save()
    rgba[:, :, :3] = (0.83 + 0.035 * yarn)[:, :, None]
    image = bpy.data.images.new("original_fabric_roughness", width=size, height=size)
    image.colorspace_settings.name = "Non-Color"
    image.pixels.foreach_set(rgba.ravel())
    image.filepath_raw = str(OUT / "textures" / "fabric-roughness.png")
    image.file_format = "PNG"
    image.save()
    for label, color in [("other-warm-emission", (1.0, .73, .41)),
                         ("other-fire-emission", (1.0, .28, .035))]:
        rgba = np.ones((4, 4, 4), dtype=np.float32)
        rgba[:, :, :3] = color
        image = bpy.data.images.new(label, width=4, height=4)
        image.pixels.foreach_set(rgba.ravel())
        image.filepath_raw = str(OUT / "textures" / f"{label}.png")
        image.file_format = "PNG"
        image.save()


woven_maps()


def calibrated_textiles():
    """Original mottled upholstery and fine quilt/wool detail from fixed seeds."""
    import numpy as np
    size = 1024
    yy, xx = np.mgrid[0:size, 0:size].astype(float)
    x, y = xx/size, yy/size
    rng = np.random.default_rng(731)
    clouds = np.zeros((size, size))
    for frequency, strength, count in [(3, .44, 9), (9, .30, 13), (27, .16, 15), (81, .07, 9)]:
        wave = np.zeros_like(clouds)
        for _ in range(count):
            angle, phase = rng.uniform(0, math.tau), rng.uniform(0, math.tau)
            wave += np.sin((x*np.cos(angle)+y*np.sin(angle))*frequency*math.tau+phase)
        clouds += strength*wave/math.sqrt(count/2)
    fibers = .035*np.sin(xx*math.tau/5)+.026*np.sin(yy*math.tau/7)
    shade = np.clip(.47+.19*clouds+fibers+rng.normal(0,.022,(size,size)),.10,.82)
    mottled = shade[:,:,None]*np.array((.90,.89,.86))[None,None,:]
    quilt = 1+.022*np.sin(xx*math.tau/6)+.018*np.cos(yy*math.tau/8)
    quilt += rng.normal(0,.015,(size,size))
    quilt_rgb = quilt[:,:,None]*np.array((.86,.83,.76))[None,None,:]
    wool = .91+.045*np.sin(xx*math.tau/4)*np.cos(yy*math.tau/6)
    wool += rng.normal(0,.025,(size,size))
    wool_rgb = wool[:,:,None]*np.array((.145,.101,.069))[None,None,:]
    # Bedroom albedos below encode authored linear reflectance explicitly.
    # Keep the living sofa's existing low-frequency appearance unchanged.
    for label, rgb in [("mottled_sofa",mottled)]:
        rgba = np.ones((size,size,4),dtype=np.float32)
        rgba[:,:,:3] = np.clip(rgb,0,1)
        image = bpy.data.images.new(f"original_{label}",width=size,height=size)
        image.pixels.foreach_set(rgba.ravel())
        image.filepath_raw = str(OUT/"textures"/f"{label}-base.png")
        image.file_format = "PNG"
        image.save()


calibrated_textiles()
bedroom_albedo_records = generate_bedroom_albedos(OUT / "textures")
ivory = material("original_ivory_fabric", (0.84, 0.81, 0.74), 0.88, texture="ivory_fabric")
taupe = material("original_taupe_fabric", (0.48, 0.43, 0.36), 0.90, texture="taupe_fabric")
porcelain = material("warm_porcelain", (0.87, 0.85, 0.80), 0.16)
linen = material("white_bed_linen", (0.88, 0.86, 0.80), 0.92)
brown = material("chocolate_wool", (0.15, 0.10, 0.065), 0.90)
mirror = material("silver_mirror", (0.84, 0.86, 0.88), 0.018, 1.0)
leaves = [material(f"leaf_green_{i}", c, 0.78) for i, c in enumerate([
    (0.055, 0.115, 0.030), (0.115, 0.190, 0.060), (0.185, 0.265, 0.095),
    (0.235, 0.280, 0.125), (0.075, 0.155, 0.080)])]
bark = material("olive_bark", (0.19, 0.13, 0.075), 0.90)
water = material("pool_water", (0.10, 0.44, 0.62), 0.055, opacity=0.72)
fire = material("fire_glow", (1.0, 0.28, 0.035), 0.60, emission=4.0)
mottled = material("mottled_gray_bolster", (0.49,0.48,0.46), 0.88, texture="mottled_sofa")
quilt = material("quilted_ivory_duvet", (0.86,0.83,0.76), 0.91, texture="quilted_duvet")
wool = material("chocolate_woven_throw", (0.145,0.101,0.069), 0.91, texture="chocolate_throw")
piping = material("charcoal_pillow_piping", (.048,.040,.032), .92)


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


def soft(name, center, dimensions, mat=ivory, exponent=0.36, rings=14, segments=48):
    """Closed superellipsoid upholstery with rounded seams and flat seating area."""
    w, d, h = dimensions
    def signed_power(v, power):
        return math.copysign(abs(v) ** power, v)
    vertices = [(0, 0, -h / 2)]
    for j in range(1, rings):
        latitude = -math.pi / 2 + math.pi * j / rings
        horizontal = abs(math.cos(latitude)) ** exponent
        for i in range(segments):
            a = 2 * math.pi * i / segments
            vertices.append((w / 2 * horizontal * signed_power(math.cos(a), exponent),
                             d / 2 * horizontal * signed_power(math.sin(a), exponent),
                             h / 2 * signed_power(math.sin(latitude), 0.70)))
    vertices.append((0, 0, h / 2))
    faces = [(0, 1 + (i + 1) % segments, 1 + i) for i in range(segments)]
    for j in range(rings - 2):
        a = 1 + j * segments
        b = a + segments
        for i in range(segments):
            n = (i + 1) % segments
            faces.append((a + i, a + n, b + n, b + i))
    top = len(vertices) - 1
    last = 1 + (rings - 2) * segments
    faces += [(last + i, last + (i + 1) % segments, top) for i in range(segments)]
    obj = mesh_object(name, vertices, faces, mat)
    obj.location = center
    return obj


def padded_bed_head(name, center, mat=ivory):
    """Closed 100x16x100cm pad with a level top and small corner rounding."""
    profiles=[(.080,.94,.98),(.070,.985,.994),(.055,1,1),
              (-.040,1,1),(-.066,.985,.994),(-.078,.94,.98)]
    outlines=[roundrect(width,height,0,.055) for _,width,height in profiles]
    count=len(outlines[0])
    vertices=[(x,y,z) for (y,_,_),outline in zip(profiles,outlines) for x,z,_ in outline]
    faces=[]
    for ring in range(len(profiles)-1):
        for i in range(count):
            j=(i+1)%count
            faces.append((ring*count+i,ring*count+j,(ring+1)*count+j,(ring+1)*count+i))
    rear=len(vertices)
    vertices.append((0,.080,0))
    for i in range(count):faces.append((rear,(i+1)%count,i))
    outer=(len(profiles)-1)*count
    for radius in [.80,.55,.28]:
        inner=len(vertices)
        vertices += [(x*radius,-.080+.002*radius*radius,z*radius) for x,z,_ in outlines[-1]]
        for i in range(count):
            j=(i+1)%count
            faces.append((outer+i,outer+j,inner+j,inner+i))
        outer=inner
    front=len(vertices)
    vertices.append((0,-.080,0))
    for i in range(count):faces.append((front,outer+i,outer+(i+1)%count))
    obj=mesh_object(name,vertices,faces,mat)
    obj.location=center
    return obj


def bolster(name, center, dimensions, mat):
    """Rounded upholstered back with a level bearing surface on the seat."""
    width, depth, height = dimensions
    profile = roundrect(depth, height, 0, min(.105, depth*.40))
    # End rings round the tips without turning the whole back into an ellipsoid.
    rings = [(-width/2,.05),(-width/2+.04,.48),(-width/2+.11,.80),
             (-width/2+.22,1),(width/2-.22,1),(width/2-.11,.80),
             (width/2-.04,.48),(width/2,.05)]
    vertices = [(x,y*scale,z*scale) for x,scale in rings for y,z,_ in profile]
    count = len(profile)
    faces = [tuple(range(count-1,-1,-1))]
    for ring in range(len(rings)-1):
        for i in range(count):
            j = (i+1)%count
            faces.append((ring*count+i,ring*count+j,(ring+1)*count+j,(ring+1)*count+i))
    faces.append(tuple((len(rings)-1)*count+i for i in range(count)))
    obj = mesh_object(name,vertices,faces,mat)
    obj.location = center
    return obj


def upholstery_top(x, y, dimensions, center_z, exponent=.36):
    """Match seams to the superellipsoid surface used by soft()."""
    width, depth, height = dimensions
    radial = abs(2*x/width)**(2/exponent)+abs(2*y/depth)**(2/exponent)
    return center_z+height/2*max(0,1-radial)**.35


def upholstery_perimeter(center, dimensions, level, exponent, segments=96):
    width, depth, height = dimensions
    latitude_sine = min(1,abs(2*(level-center[2])/height)**(1/.70))
    horizontal = max(0,1-latitude_sine**2)**(exponent/2)
    result = []
    for i in range(segments):
        angle = math.tau*i/segments
        result.append((center[0]+width/2*horizontal*math.copysign(abs(math.cos(angle))**exponent,math.cos(angle)),
                       center[1]+depth/2*horizontal*math.copysign(abs(math.sin(angle))**exponent,math.sin(angle)),level))
    return result


def ellipse_points(rx, ry, z, segments=80, center=(0, 0)):
    return [(center[0] + rx * math.cos(2 * math.pi * i / segments),
             center[1] + ry * math.sin(2 * math.pi * i / segments), z) for i in range(segments)]


def lathe(name, profile, mat, segments=64, scale=(1, 1, 1), center=(0, 0, 0)):
    vertices = [(r * math.cos(2 * math.pi * i / segments) * scale[0],
                 r * math.sin(2 * math.pi * i / segments) * scale[1], z * scale[2])
                for r, z in profile for i in range(segments)]
    faces = []
    for j in range(len(profile) - 1):
        for i in range(segments):
            n = (i + 1) % segments
            faces.append((j * segments + i, j * segments + n,
                          (j + 1) * segments + n, (j + 1) * segments + i))
    faces += [tuple(range(segments - 1, -1, -1)),
              tuple((len(profile) - 1) * segments + i for i in range(segments))]
    obj = mesh_object(name, vertices, faces, mat)
    obj.location = center
    return obj


def rounded_slab(name, center, dimensions, mat, radius=0.08):
    obj = box(name, center, dimensions, mat, min(radius, dimensions[2] * 0.49))
    return obj


def pillow(name, location, width=0.65, height=0.48, mat=linen, lean=12, contrasting_piping=False):
    # A narrow flange, filled middle, pinched corners and local wrinkles avoid
    # the uniform rounded-box silhouette of the initial placeholder pillow.
    nx, nz = 32, 24
    vertices = []
    def point(u,v,front):
        bulge = max(0,(1-u*u)*(1-v*v))**.48
        x = u*width/2*(1+.014*math.sin(v*math.pi*3))
        z = v*height/2*(1+.018*math.sin(u*math.pi*3))
        crease = .003*math.sin(u*23+v*7)*(1-bulge)*bulge
        y = (-1 if front else 1)*(.006+.078*bulge)+crease
        return x,y,z
    for front in [True,False]:
        for j in range(nz+1):
            for i in range(nx+1):
                vertices.append(point(2*i/nx-1,2*j/nz-1,front))
    side = (nx+1)*(nz+1)
    faces = []
    for j in range(nz):
        for i in range(nx):
            a = j*(nx+1)+i
            face = (a,a+1,a+nx+2,a+nx+1)
            faces += [face,tuple(side+k for k in reversed(face))]
    boundary = list(range(nx+1))
    boundary += [j*(nx+1)+nx for j in range(1,nz+1)]
    boundary += [nz*(nx+1)+i for i in range(nx-1,-1,-1)]
    boundary += [j*(nx+1) for j in range(nz-1,0,-1)]
    for i,a in enumerate(boundary):
        b = boundary[(i+1)%len(boundary)]
        faces.append((a,side+a,side+b,b))
    obj = mesh_object(name,vertices,faces,mat)
    obj.location = location
    obj.rotation_euler.x = math.radians(lean)
    outline = [(vertices[i][0],-.008,vertices[i][2]) for i in boundary]
    seam = tube(name+"_flange_piping",outline,.0016,piping if contrasting_piping else mat,True)
    seam.rotation_euler.x = math.radians(lean)
    seam.location = location
    return obj


def bed_drape(name, top_width, foot_edge, head_edge, z, side_drop, mat, nx=84, ny=56, asymmetric=False, wrap_foot=True):
    """Continuous rounded mattress-to-hanging-cloth transition with real folds."""
    radius = .095
    half = top_width/2-radius
    side_length = half+math.pi*radius/2+side_drop
    foot_length = math.pi*radius/2+side_drop*.75 if wrap_foot else 0
    def surface(u,v):
        x = u*side_length
        y = head_edge-v*(head_edge-foot_edge+foot_length)
        side = max(0,abs(x)-half)
        foot = max(0,foot_edge-y) if wrap_foot else 0
        def wrap(distance):
            angle = min(math.pi/2,distance/radius)
            return radius*math.sin(angle), radius*(1-math.cos(angle))+max(0,distance-math.pi*radius/2)
        dx,dz = wrap(side)
        fy,fz = wrap(foot)
        if side:
            x = math.copysign(half+dx,x)
        if foot:
            y = foot_edge-fy
        # Large-scale settling folds plus localized creases have different
        # phase/frequency, rather than an evenly corrugated sinusoid sheet.
        top_folds = .0055*math.sin(x*11+y*8)+.004*math.sin(x*23-y*13+.7)
        for cx,cy,phase in [(-.67,.24,.2),(.21,-.05,1.2),(.62,-.36,-.5)]:
            top_folds += .010*math.sin((x-cx)*24+(y-cy)*6+phase)*math.exp(-((x-cx)**2/.045+(y-cy)**2/.16))
        hang = min(1,(side+foot)/.18)
        wrinkles = .009*hang*math.sin(x*37+y*17)+.005*hang*math.sin(x*19-y*29+.4)
        if asymmetric:
            dz += .018*hang*(1+math.sin(y*17+.6))*(1 if u>0 else .35)
        return x, y, z-max(dz,fz)+top_folds+wrinkles
    vertices = [surface(2*i/nx-1,j/ny) for j in range(ny+1) for i in range(nx+1)]
    faces = []
    for j in range(ny):
        for i in range(nx):
            a = j*(nx+1)+i
            faces.append((a,a+nx+1,a+nx+2,a+1))
    obj = mesh_object(name,vertices,faces,mat)
    modifier = obj.modifiers.new("fabric_edge_thickness","SOLIDIFY")
    modifier.thickness = .0035
    return obj,surface


def bedroom_cloth_object(name, surface, mat, nx=100, ny=72):
    """Closed sculpted bed-only sheet; flat thin rims avoid smoothed edge caps."""
    vertices, faces, rim_start = closed_cloth_mesh(surface,nx,ny,.003)
    obj = mesh_object(name,vertices,faces,mat)
    for face in obj.data.polygons[rim_start:]:
        face.use_smooth = False
    return obj


def gathered_bedroom_pillow(name, location, width, height, mat, lean=12, contrasting_piping=False):
    """A sewn pillow with discrete corner gathers and a pressed lower contact."""
    nx,nz = 48,36
    vertices = [pillow_point(2*i/nx-1,2*j/nz-1,front,width,height)
                for front in [True,False] for j in range(nz+1) for i in range(nx+1)]
    side = (nx+1)*(nz+1)
    faces = []
    for j in range(nz):
        for i in range(nx):
            a = j*(nx+1)+i
            face = (a,a+1,a+nx+2,a+nx+1)
            faces += [face,tuple(side+k for k in reversed(face))]
    boundary = list(range(nx+1))
    boundary += [j*(nx+1)+nx for j in range(1,nz+1)]
    boundary += [nz*(nx+1)+i for i in range(nx-1,-1,-1)]
    boundary += [j*(nx+1) for j in range(nz-1,0,-1)]
    rim_start = len(faces)
    for i,a in enumerate(boundary):
        b = boundary[(i+1)%len(boundary)]
        faces.append((b,a,side+a,side+b))
    obj = mesh_object(name,vertices,faces,mat)
    for face in obj.data.polygons[rim_start:]:
        face.use_smooth = False
    obj.location = location
    obj.rotation_euler.x = math.radians(lean)
    outline = [(vertices[index][0],vertices[index][1]-.001,vertices[index][2]) for index in boundary]
    seam = tube(name+"_sewn_flange",outline,.0016,piping if contrasting_piping else mat,True)
    seam.rotation_euler.x = math.radians(lean)
    seam.location = location
    return obj


def hanging_cloth(name, width, depth, z, center, mat, folds=14, side_drop=0.28):
    vertices = []
    faces = []
    nx, ny = 52, 34
    for j in range(ny + 1):
        t = j / ny
        for i in range(nx + 1):
            s = i / nx
            x = (s - 0.5) * width
            y = (t - 0.5) * depth
            drop = side_drop * max(0, abs(s - 0.5) * 2 - 0.80) / 0.20
            zz = z - drop + 0.007 * math.sin(s * math.pi * folds) + 0.006 * math.sin(t * 17 + s * 3)
            vertices.append((x + center[0], y + center[1], zz))
    for j in range(ny):
        for i in range(nx):
            a = j * (nx + 1) + i
            faces.append((a, a + 1, a + nx + 2, a + nx + 1))
    obj = mesh_object(name, vertices, faces, mat)
    modifier = obj.modifiers.new("cloth_thickness", "SOLIDIFY")
    modifier.thickness = 0.003
    return obj


def bedroom_curtain(name, mat):
    """One cloth sheet with gathered folds, stitched hems and a soft floor edge."""
    nx, nz = 128, 56
    def point(u, v):
        phase = u * math.tau * 9
        amplitude = .022 + .014 * (1-v) ** .7
        y = amplitude * (math.cos(phase) + .24 * math.cos(2*phase+.3))
        y += .006 * math.sin(v*9+u*5) * (1-v)
        # The weighted hem folds forward slightly without intersecting a second
        # copy of the cloth. The top is the installed curtain rail elevation.
        y += .008 * math.exp(-v/.018)
        z = 3*v + .005 * (1-v)**18 * (1+math.sin(phase+.8))
        return u-.5, y, z
    vertices = [point(i/nx,j/nz) for j in range(nz+1) for i in range(nx+1)]
    faces = []
    for j in range(nz):
        for i in range(nx):
            a = j*(nx+1)+i
            faces.append((a,a+1,a+nx+2,a+nx+1))
    mesh_object(name,vertices,faces,mat)
    for v in [.012,.025,.985]:
        points = [point(i/nx,v) for i in range(nx+1)]
        tube("curtain_woven_hem",[(x,y-.0006,z) for x,y,z in points],.0007,mat)
    for u in [.004,.996]:
        tube("curtain_side_stitch",[point(u,j/nz) for j in range(nz+1)],.0006,mat)


def botanical_frame(axis):
    axis = Vector(axis).normalized()
    first = axis.cross(Vector((0,0,1)))
    if first.length < .01:
        first = axis.cross(Vector((0,1,0)))
    first.normalize()
    return axis, first, axis.cross(first).normalized()


def botanical_surface(name, vertices, faces, mat):
    """Weld petal tips before normals so collapsed grid rows do not shade backwards."""
    import bmesh
    obj = mesh_object(name,vertices,faces,mat)
    mesh = bmesh.new()
    mesh.from_mesh(obj.data)
    bmesh.ops.remove_doubles(mesh,verts=list(mesh.verts),dist=1e-8)
    bmesh.ops.triangulate(mesh,faces=list(mesh.faces))
    bmesh.ops.recalc_face_normals(mesh,faces=list(mesh.faces))
    mesh.to_mesh(obj.data)
    mesh.free()
    obj.data.update()
    smooth(obj)
    obj.data.set_sharp_from_angle(angle=math.radians(60))
    return obj


def rose_blossom(center, axis, radius, mats, seed):
    """Cupped overlapping petals with rolled, irregular edges, not sphere heads."""
    axis, first, second = botanical_frame(axis)
    center = Vector(center)
    rng = random.Random(seed)
    for layer, (count, reach, height, opening) in enumerate([
            (13,1,.044,.68),(10,.74,.044,.70),(7,.46,.037,.76),(5,.24,.031,.90)]):
        for petal_index in range(count):
            angle = math.tau*(petal_index+.31*layer)/count + rng.uniform(-.045,.045)
            nx, nt = 6, 8
            vertices = []
            for j in range(nt+1):
                t = j/nt
                for i in range(nx+1):
                    s = 2*i/nx-1
                    a = angle + s*opening*(.12+.88*math.sin(t*math.pi/2))
                    radial = first*math.cos(a)+second*math.sin(a)
                    r = radius*reach*(.10+.90*math.sin(t*1.34))
                    r += .0025*reach*math.sin(s*math.pi*2+petal_index)*t**5
                    z = height*(t-.55) - .008*reach*t**4*(1-s*s)
                    z += .0018*reach*math.cos(s*math.pi*2+.6*petal_index)*t**3
                    p = center+radial*r+axis*z
                    vertices.append(tuple(p))
            faces = []
            for j in range(nt):
                for i in range(nx):
                    a = j*(nx+1)+i
                    faces.append((a,a+1,a+nx+2,a+nx+1))
            botanical_surface("cupped_rose_petal",vertices,faces,mats[min(layer,len(mats)-1)])


def orchid_blossom(center, axis, radius, white, throat):
    axis, first, second = botanical_frame(axis)
    center = Vector(center)
    for petal_index in range(5):
        angle = math.tau*petal_index/5
        radial = first*math.cos(angle)+second*math.sin(angle)
        tangent = axis.cross(radial)
        vertices = []
        nx, nt = 8, 10
        for j in range(nt+1):
            t = j/nt
            for i in range(nx+1):
                s = 2*i/nx-1
                width = radius*.57*math.sin(math.pi*t)**.58
                p = center+radial*radius*t+tangent*width*s
                p += axis*(.009*math.sin(math.pi*t)-.006*t*t+.003*s*s*t)
                vertices.append(tuple(p))
        faces = []
        for j in range(nt):
            for i in range(nx):
                a = j*(nx+1)+i
                faces.append((a,a+1,a+nx+2,a+nx+1))
        botanical_surface("orchid_cupped_petal",vertices,faces,white)
    # An orchid has a folded lower lip, not another dense rose in its centre.
    vertices = []
    for j in range(11):
        t = j/10
        for i in range(9):
            s = 2*i/8-1
            p = center+second*radius*(.39*t-.12)
            p += first*s*radius*.18*math.sin(math.pi*t)**.65
            p += axis*(.009+.013*math.sin(math.pi*t)+.008*s*s*t)
            vertices.append(tuple(p))
    faces = []
    for j in range(10):
        for i in range(8):
            a = j*9+i
            faces.append((a,a+1,a+10,a+9))
    botanical_surface("folded_orchid_labellum",vertices,faces,throat)


def botanical_leaf(center, direction, length, width, mat):
    axis, first, normal = botanical_frame(direction)
    center = Vector(center)
    vertices = []
    for j in range(13):
        t = j/12
        for i in range(5):
            s = 2*i/4-1
            p = center+axis*length*t+first*width*s*math.sin(math.pi*t)**.7
            p += normal*(.012*math.sin(math.pi*t)+.005*abs(s)*math.sin(math.pi*t))
            vertices.append(tuple(p))
    faces = []
    for j in range(12):
        for i in range(4):
            a = j*5+i
            faces.append((a,a+1,a+6,a+5))
    botanical_surface("curved_botanical_leaf",vertices,faces,mat)


def bedside_bouquet():
    """Original dusty roses, cascading orchids and branched stems in a fluted vase."""
    vase = material("clear_glass_fluted_vase",(.66,.65,.57),.09,opacity=.42)
    petal_mats = [material("rose_outer_dusty_pink",(.65,.36,.30),.78),
                  material("rose_middle_pink",(.53,.26,.22),.78),
                  material("rose_inner_ochre",(.40,.17,.14),.80)]
    orchid = material("orchid_ivory_petal",(.91,.88,.80),.75)
    throat = material("orchid_ochre_throat",(.63,.46,.16),.78)
    stem = material("botanical_stem",(.13,.17,.075),.87)
    twig = material("bouquet_branch",(.22,.19,.12),.89)
    lathe("vase_bulb_and_fluted_neck",[(.052,0),(.062,.015),(.076,.052),
          (.074,.085),(.044,.121),(.045,.228),(.048,.237),(.039,.237),(.037,.129)],vase,64)
    cylinder("vase_bronze_foot",(0,0,.005),.055,.010,brass,48)
    for i in range(28):
        angle = math.tau*i/28
        tube("vase_vertical_flute",[(.045*math.cos(angle),.045*math.sin(angle),z)
             for z in [.124,.15,.20,.231]],.0012,vase)
    roses = [(-.12,.045,.44,.044),(-.058,.11,.535,.045),(.025,.11,.565,.047),
             (.132,.065,.49,.050),(.14,-.03,.42,.047),(.078,-.11,.38,.042),
             (-.052,-.028,.465,.042),(-.145,-.055,.53,.043),
             (.025,.028,.452,.048),(.077,.037,.540,.041),
             (-.080,.025,.565,.037),(.143,.115,.557,.039)]
    for index,(x,y,z,radius) in enumerate(roses):
        tube("rose_stem",[(.016*math.sin(index),.010*math.cos(index),.05),
             (x*.38,y*.38,.30),(x,y,z)],.0022,stem)
        rose_blossom((x,y,z),(x*.8,-.8,.60+index*.06),radius,petal_mats,810+index)
        botanical_leaf((x*.7,y*.7,.34),(x+.08,y+.025,.05),.070,.019,leaves[index%len(leaves)])
    foliage_rng = random.Random(815)
    for index in range(28):
        angle = math.tau*index/28
        reach = foliage_rng.uniform(.10,.17)
        center = (.45*reach*math.cos(angle),.45*reach*math.sin(angle),foliage_rng.uniform(.30,.43))
        direction = (math.cos(angle),math.sin(angle),foliage_rng.uniform(-.25,.50))
        botanical_leaf(center,direction,foliage_rng.uniform(.07,.11),.017,leaves[index%len(leaves)])
    orchids = [(-.092,-.115,.30,.037),(-.11,-.10,.36,.040),(-.078,-.105,.416,.041),
               (-.036,-.105,.468,.040),(-.006,-.085,.505,.038),
               (.09,.08,.631,.035),(-.014,.04,.661,.038)]
    tube("cascading_orchid_stem",[(.016,0,.12),(.04,-.018,.49),
          (-.01,-.09,.52),(-.10,-.11,.35),(-.09,-.115,.29)],.0021,stem)
    for index,(x,y,z,radius) in enumerate(orchids):
        tube("orchid_flower_stem",[(0,.02,.18),(x*.7,y*.7,z-.045),(x,y,z)],.0017,stem)
        orchid_blossom((x,y,z),(x*.4,-1,.28),radius,orchid,throat)
    rng = random.Random(816)
    for origin,end in [((-.03,.04,.21),(-.14,.07,.70)),
                       ((.02,.03,.23),(.17,.18,.64)),
                       ((.01,.05,.22),(-.19,.15,.58))]:
        start,end = Vector(origin),Vector(end)
        points = [tuple(start.lerp(end,j/8)+Vector((.010*math.sin(j*.9),0,0))) for j in range(9)]
        tube("branching_bouquet_twig",points,.0018,twig)
        for j in [3,5,7]:
            attach = start.lerp(end,j/8)
            tip = attach+Vector((rng.uniform(-.065,.055),rng.uniform(-.05,.07),rng.uniform(.04,.09)))
            tube("fine_bouquet_twig",[tuple(attach),tuple(attach.lerp(tip,.65)),tuple(tip)],.0010,twig)
            # A pointed bud is a small revolved profile rather than a sphere.
            bud = lathe("ivory_twig_bud",[(.001,0),(.003,.004),(.003,.008),(.0006,.015)],orchid,12)
            bud.location = tip
            bud.rotation_euler = Vector((0,0,1)).rotation_difference(tip-attach).to_euler()


book_material_counter = 24


def book(location, size, color, tilt=0, material_name=None):
    global book_material_counter
    # Keep the published namespace stable as shared helper materials evolve.
    mat = material(material_name or f"book_{book_material_counter}", color, 0.83)
    book_material_counter += 1
    obj = box("linen_bound_book", location, size, mat, 0.003)
    obj.rotation_euler.y = math.radians(tilt)
    x, y, z = location
    box("paper_block", (x, y - size[1] / 2 - 0.001, z), (size[0] * 0.80, 0.004, size[2] * 0.91), linen, 0.001)


shared_export = export


def rectangular_quilted_bench():
    """Closed padded block; photographic rounding and quilting are inferred.

    A real205x45cm footprint replaces the uncertain205x88cm plan-icon trace.
    Depth and top-field breadth are photographic inferences, not printed labels.
    The old superellipsoid's foremost point and apex collapsed to zero width.
    Physical macro quilting stays independent of the fine textile UV density.
    """
    body_depth = .4472  # Inset1.4mm piping makes the actual full depth45cm.
    quilt_depth = .795/.880*.45
    rings = [(.220,2.014,body_depth-.036,.027),(.225,2.038,body_depth-.012,.038),
             (.240,2.050,body_depth,.045),(.408,2.050,body_depth,.045),
             (.432,2.033,body_depth-.017,.038),(.444,2.033,.820/.880*.45,.025),
             (.446,2.033,quilt_depth,.016)]
    outlines = [roundrect(w,d,z,radius) for z,w,d,radius in rings]
    count = len(outlines[0])
    vertices = [point for ring in outlines for point in ring]
    faces = [tuple(range(count-1,-1,-1))]
    for j in range(len(rings)-1):
        a,b=j*count,(j+1)*count
        for i in range(count):
            k=(i+1)%count
            faces.append((a+i,a+k,b+k,b+i))
    faces.append(tuple((len(rings)-1)*count+i for i in range(count)))
    cushion = mesh_object("rectangular_rounded_bench_block",vertices,faces,ivory)
    cushion.data.polygons[0].use_smooth = False
    cushion.data.polygons[-1].use_smooth = False
    # Raised quilt fields join the full cushion rather than replacing its
    # silhouette with a row of separate pillows. Channels have 0.4cm relief.
    nx,ny=88,24  # Eleven columns by three rows, counted in PDF p38/p39.
    width,depth=2.033,quilt_depth
    vertices=[];faces=[]
    for j in range(ny+1):
        for i in range(nx+1):
            x,y=width*(i/nx-.5),depth*(j/ny-.5)
            edge=min(1,i/2,(nx-i)/2,j/2,(ny-j)/2)
            u,v=(i%8)/8,(j%8)/8
            tuft=(16*u*u*(1-u)**2)*(16*v*v*(1-v)**2)
            vertices.append((x,y,.446+.004*tuft*edge))
    for j in range(ny):
        for i in range(nx):
            a=j*(nx+1)+i
            faces.append((a,a+1,a+nx+2,a+nx+1))
    mesh_object("bench_quilt_relief_surface",vertices,faces,ivory)
    for j in range(1,11):
        x=width*(j/11-.5)
        # Fine continuous piping follows the rounded shoulder to the front;
        # a lower horizontal seam divides the photographed front face.
        points=[(x,depth/2-.004,.446),(x,-depth/2+.004,.446),(x,-.216,.435),
                (x,-body_depth/2,.408),(x,-body_depth/2,.265),(x,-.211,.224)]
        tube("bench_continuous_quilt_seam",points,.0014,ivory)
    for j in [1,2]:
        y=depth*(j/3-.5)
        tube("bench_top_cross_quilt_seam",[(-1.006,y,.446),(1.006,y,.446)],.0014,ivory)
    for sign in [-1,1]:
        tube("bench_horizontal_piping",[(-.990,sign*body_depth/2,.340),(.990,sign*body_depth/2,.340)],.0014,ivory)
    for x in [-.65,.65]:
        box("bronze_bench_pier",(x,0,.110),(.052,.30,.220),brass,.005)


def export_other(name, pages, gaps):
    bpy.context.view_layer.update()
    evaluated = bpy.context.evaluated_depsgraph_get()
    triangles = 0
    object_count = len(bpy.context.scene.objects)
    for obj in bpy.context.scene.objects:
        if obj.type in {"MESH", "CURVE"}:
            evaluated_obj = obj.evaluated_get(evaluated)
            mesh = evaluated_obj.to_mesh()
            mesh.calc_loop_triangles()
            triangles += len(mesh.loop_triangles)
            evaluated_obj.to_mesh_clear()
    shared_export(name)
    fiber_uv = calibrate_bedroom_fiber_uv(OUT / f"{name}.obj", name)
    hem_repair = repair_bed_hem_normals(OUT / f"{name}.obj") if name == "upholstered_bed" else None
    exported_material_sections = consolidate_obj(OUT / f"{name}.obj", name)
    path = OUT / f"{name}.mtl"
    blocks = path.read_text().split("newmtl ")
    patched = [blocks[0]]
    mapping = {
        "walnut_veneer": ("wood-normal.png", "wood-roughness.png"),
        "polished_marble": ("marble-normal.jpg", "marble-roughness.jpg"),
        "polished_calacatta_viola": ("viola-normal.png", "viola-roughness.png"),
        "original_ivory_fabric": ("fabric-normal.png", "fabric-roughness.png"),
        "original_taupe_fabric": ("fabric-normal.png", "fabric-roughness.png"),
        "mottled_gray_bolster": ("fabric-normal.png", "fabric-roughness.png"),
        "quilted_ivory_duvet": ("fabric-normal.png", "fabric-roughness.png"),
        "chocolate_woven_throw": ("fabric-normal.png", "fabric-roughness.png"),
        "bedroom_white_sheer": ("fabric-normal.png", "fabric-roughness.png"),
    }
    for block in blocks[1:]:
        matname = block.splitlines()[0]
        if "map_Kd " in block and not any(line.startswith("Kd ") for line in block.splitlines()):
            block += "\nKd 1.0 1.0 1.0\n"
        if matname in mapping:
            block = "\n".join(line for line in block.splitlines() if not line.startswith(("map_Bump ", "map_Pr ")))
            normal, roughness = mapping[matname]
            block += f"\nmap_Bump textures/{normal}\nmap_Pr textures/{roughness}\n\n"
        if matname in {"warm_light", "fire_glow"}:
            label = "other-warm-emission" if matname == "warm_light" else "other-fire-emission"
            block += f"\nmap_Ke textures/{label}.png\n"
        if matname == "bedroom_white_sheer":
            # Cloth alpha is not the optical illumination model emitted by
            # Blender's generic exporter for some transparent node materials.
            block = "\n".join(line for line in block.splitlines() if not line.startswith(("illum ","d ","Tr ")))
            block += "\nillum 1\nd 0.62\n"
        patched.append("newmtl " + block)
    path.write_text("".join(patched))
    bind_authored_emission_modulation(path)
    bind_bedroom_albedo(path, name)
    physical_linen = apply_physical_linen(OUT,name,home_dimensions_cm=(205,45,45) if name=="bedroom_bench" else None)
    foot_compression = refine_bed_foot(OUT / f"{name}.obj") if name == "upholstered_bed" else None
    if foot_compression is not None:
        triangles = foot_compression["candidate_triangles"]
    upholstery_finish = apply_upholstery_finish(OUT, name) if name == "upholstered_bed" else None
    bedroom_oak = apply_bedroom_washed_oak(OUT, name)
    stats[name].update({"objects": object_count, "triangles": triangles, "exported_meshes": 1,
                       "exported_material_sections": exported_material_sections,
                       "reference_pages": pages, "remaining_gaps": gaps,
                       "geometry_source": "Original deterministic Blender geometry",
                       "geometry_license": "GPL-2.0-or-later"})
    if physical_linen["binding"]["materials"]:
        stats[name]["physical_linen"] = physical_linen
    if bedroom_oak is not None:
        stats[name]["source17_washed_oak"] = bedroom_oak
    if hem_repair is not None:
        stats[name]["hem_corner_normal_repair"] = {key:value for key,value in hem_repair.items() if key != "changes"}
    if foot_compression is not None:
        stats[name]["source16_foot_compression"] = foot_compression
    if upholstery_finish is not None:
        stats[name]["source16_upholstery_finish"] = upholstery_finish
        # Preserve face order while splitting the two head pads into their
        # scoped material. The actual importer emits nine ordered sections.
        stats[name]["exported_material_sections"] = 9
    if "repeats_per_metre" in fiber_uv:
        stats[name]["fiber_uv_calibration"] = fiber_uv
    print(f"OTHER_ASSET {name}: {triangles} triangles", flush=True)


# Living references 25-29 show broad low seat blocks and two long mottled
# gray bolsters, rather than the initial row of short taupe back cushions.
soft("continuous_main_upholstered_plinth",(-.16,.71,.19),(4.46,1.04,.27),ivory,.36,12,48)
soft("continuous_return_upholstered_plinth",(-2.35,-.77,.19),(1.0,2.20,.27),ivory,.36,12,48)
soft("continuous_corner_upholstered_plinth",(-2.30,.66,.19),(1.12,1.12,.27),ivory,.45,12,48)
for i, (x,w) in enumerate([(-1.65,1.44),(-.16,1.48),(1.33,1.45)]):
    soft(f"broad_seat_module_{i}",(x,.71,.285),(w,1.07,.45),ivory,.43,18,64)
    tube("seat_module_piping",upholstery_perimeter((x,.71,.285),(w,1.07,.45),.43,.43),.0018,ivory,True)
for i, y in enumerate([-0.34, -1.36]):
    soft(f"return_seat_{i}",(-2.35,y,.285),(1.00,1.025,.45),ivory,.43,18,64)
soft("curved_corner_seat", (-2.30, 0.66, 0.285), (1.13, 1.13, 0.45), ivory, 0.68)
bolster("long_mottled_main_bolster",(.46,1.095,.63),(2.72,.31,.36),mottled)
back = bolster("long_mottled_return_bolster",(-2.70,-.13,.63),(2.12,.31,.36),mottled)
back.rotation_euler.z = math.pi/2
throw = hanging_cloth("casual_ivory_throw",.66,.82,.516,(.56,.22),linen,11,.21)
for j in range(34):
    x = .56-.32+j*.019
    tube("throw_fringe",[(x,-.188,.510),(x+.004*math.sin(j),-.25,.496)],.0012,linen)
export_other("curved_modular_sofa", [25, 26, 27, 28, 29], ["Original reconstruction; module plan curvature and the product's mottled fabric pattern remain approximate"])

soft("oval_pouffe", (0, 0, 0.22), (1.72, 0.92, 0.42), ivory, 0.65, 16, 72)
tube("ottoman_equatorial_seam", ellipse_points(0.856, 0.456, 0.255), 0.003, ivory, True)
export_other("round_ottoman", [25, 26], ["Pictured ottoman is asymmetric; this one is a smooth original oval"])

box("marble_block", (-0.31, 0.0, 0.31), (0.93, 0.96, 0.075), marble, 0.004)
for x in [-0.63, 0.015]: box("concealed_dark_support", (x, 0.0, 0.14), (0.075, 0.80, 0.28), dark, 0.003)
cylinder("polished_circular_top", (0.43, 0.0, 0.351), 0.47, 0.032, mirror, 96)
lathe("speckled_pedestal", [(0.165, 0), (0.16, 0.26), (0.19, 0.30)], porcelain, 48, center=(0.57, 0, 0))
book((-0.43, 0.08, 0.373), (0.28, 0.20, 0.025), (0.22, 0.17, 0.11))
lathe("fluted_vase", [(0.075, 0), (0.095, 0.045), (0.09, 0.18), (0.06, 0.25), (0.063, 0.27)], brass, 40, center=(-0.48, 0.12, 0.38))
for j in range(11):
    a = random.random() * math.tau
    tip = (-0.48 + 0.14 * math.cos(a), 0.12 + 0.14 * math.sin(a), 0.86 + random.uniform(-0.05, 0.08))
    tube("fine_flower_stem", [(-0.48, 0.12, 0.51), tip], 0.003, leaves[1])
    for k in range(5):
        t = math.tau * k / 5
        sphere("flower_petal", (tip[0] + 0.024 * math.cos(t), tip[1] + 0.024 * math.sin(t), tip[2]), (0.028, 0.017, 0.010), linen, 12, 6)
export_other("sculptural_coffee_table", [25, 26], ["Marble veins and flower species differ; vase and accessories are original"])

lathe("bronze_hourglass", [(0.23, 0), (0.23, 0.024), (0.11, 0.17), (0.21, 0.29), (0.12, 0.39), (0.25, 0.53), (0.25, 0.55)], brass, 72)
cylinder("side_table_top", (0, 0, 0.556), 0.255, 0.018, marble, 72)
export_other("bronze_side_table", [25, 26], ["Silhouette approximated from the reference without a manufacturer model"])

# Media wall and bookshelf have visible shelves, trim, books, vases and a recessed firebox.
box("bookcase_back", (-1.50, 0.28, 1.45), (1.0, 0.025, 2.9), wood, 0.002)
for x in [-2.025, -1.50, -0.975]: box("bronze_bookcase_upright", (x, 0, 1.45), (0.026, 0.57, 2.9), dark, 0.002)
for z in [0.06, 0.58, 1.13, 1.68, 2.23, 2.84]:
    box("veneer_shelf", (-1.50, 0, z), (1.05, 0.57, 0.030), wood, 0.002)
    box("shelf_light_strip", (-1.50, 0.21, z + 0.022), (0.97, 0.012, 0.009), warm)
for j in range(5):
    for k in range(4):
        x = -1.91 + k * 0.107
        h = random.uniform(0.23, 0.37)
        book((x, 0, 0.078 + j * 0.55 + h / 2), (0.062, 0.19, h), (0.22 + k * 0.075, 0.19 + k * 0.05, 0.15 + k * 0.025), 0)
    lathe("decorative_ceramic_vase", [(0.075, 0), (0.09, 0.10), (0.065, 0.23), (0.026, 0.31)], porcelain, 32, center=(-1.19, -0.08, 0.078 + j * 0.55))
box("media_marble_panel", (0.73, 0.24, 1.40), (2.22, 0.09, 2.80), marble, 0.003)
box("tv_bezel", (0.73, 0.155, 1.55), (1.74, 0.055, 0.99), dark, 0.018)
box("black_glass_screen", (0.73, 0.120, 1.55), (1.68, 0.009, 0.935), material("off_tv_screen", (0.009, 0.012, 0.015), 0.12), 0.006)
box("firebox_dark_interior", (0.73, 0.12, 0.395), (1.55, 0.10, 0.34), dark, 0.015)
for x in [-0.015, 1.475]: box("firebox_marble_side", (x, -0.015, 0.40), (0.075, 0.35, 0.48), marble, 0.002)
box("long_hearth", (0.73, -0.06, 0.18), (2.22, 0.46, 0.10), marble, 0.003)
for j in range(13):
    x = 0.11 + j * 0.10
    height = 0.10 + 0.09 * math.sin(j * 1.79) ** 2
    flame = soft("stylised_flame", (x, 0.033, 0.26 + height / 2), (0.042, 0.026, height), fire, 0.72, 8, 12)
    flame.rotation_euler.y = 0.2 * math.sin(j)
export_other("media_bookshelf", [27, 30, 40, 43], ["Display contains original books and vases rather than branded figures", "TV has no video content; fireplace flames are static geometry"])

# Bedroom includes separate soft bed, visible pillow piping and draping blankets.
soft("upholstered_base", (0, 0, 0.23), (2.10, 2.26, 0.36), ivory, 0.35)
soft("thick_mattress", (0, 0, 0.49), (1.95, 2.11, 0.24), linen, 0.38)
for x in [-0.505, 0.505]:
    padded_bed_head("upholstered_headboard_panel", (x, 1.10, 0.88), ivory)
    gathered_bedroom_pillow("large_sleeping_pillow",(x,.63,.78),.79,.55,linen,15,contrasting_piping=True)
    gathered_bedroom_pillow("rear_pillow",(x,.87,.92),.76,.52,ivory,12)
duvet_surface = cloth_surface(2.094,-.97,.73,.175)
bedroom_cloth_object("gathered_white_duvet_with_visible_foot",duvet_surface,quilt)
throw_surface = cloth_surface(2.10,-.98,-.35,.23,runner=True)
bedroom_cloth_object("side_only_brown_runner",throw_surface,wool,96,36)
border_surface = cloth_surface(2.10,-.353,-.17,.23,runner=True)
bedroom_cloth_object("folded_ivory_runner_border",border_surface,linen,80,14)
for v in [.065,.95]:
    tube("runner_fine_ivory_edge",[throw_surface(2*i/96-1,v) for i in range(97)],.0015,linen)
for u in [-1,1]:
    tube("duvet_edge_piping",[duvet_surface(u,j/72) for j in range(73)],.0015,linen)
    tube("turned_runner_side_hem",[throw_surface(u,j/72) for j in range(73)],.0015,wool)
export_other("upholstered_bed",[38,39,40,41,42],["Original discrete sculpted fold network and corner pillow gathers, not a cloth simulation; mattress/base/head pads retained; exact fabric compression remains inferred"])

# BEGIN_RECTANGULAR_BENCH_12: plan footprint unchanged; silhouette from p39.
bench_padding = build_padded_bench(globals())
export_other("bedroom_bench",[38,39,40,41,42],["Actual205x45x45cm inferred shallow block,203.3cm broad top,11x3 fields; depth and rounded-locus homology remain photographic inferences"])
stats["bedroom_bench"]["source16_padding"] = bench_padding
# END_RECTANGULAR_BENCH_12

# BEGIN_BEDSIDE_10: separate resources keep the lamp and bouquet north-only.
cabinet_support = build_supported_cabinet(globals())
export_other("bedside_cabinet",[38,39],["Original low ledge, raised drawer and stone cap; exact reference veneer and marble remain approximate"])
stats["bedside_cabinet"]["source16_support"] = cabinet_support

opal = material("bedside_opal_shade",(.91,.86,.74),.24)
amber = material("amber_glass_lamp_stem",(.59,.38,.14),.11,opacity=.70)
cylinder("lamp_recessed_bronze_foot",(0,0,.008),.075,.016,brass,64)
lathe("amber_lamp_lower_stem",[(.065,.016),(.066,.025),(.069,.10),(.062,.117)],amber,64)
cylinder("lamp_bronze_shade_support",(0,0,.109),.065,.014,brass,64)
lathe("rounded_opal_drum",[(.097,.108),(.124,.112),(.138,.130),(.140,.149),
      (.140,.229),(.136,.252),(.125,.268),(.102,.282),(.039,.289)],opal,96)
lathe("shallow_opal_top_cap",[(.035,.289),(.033,.298),(.009,.300)],opal,64)
for z,radius in [(.124,.131),(.256,.133)]:
    tube("opal_shade_rolled_rim",ellipse_points(radius,radius,z,96),.0022,opal,True)
cylinder("lamp_inner_warm_core",(0,0,.176),.036,.126,warm,32)
export_other("bedside_table_lamp",[38,39],["Original rounded opal drum and amber base; reference refraction and internal diffusion remain approximate"])

bedroom_curtain("weighted_tan_pleated_cloth",taupe)
export_other("curtain_tan_opaque",[38,39],["Original geometric folds and woven texture; reference fabric drape is approximate"])
white_sheer = material("bedroom_white_sheer",(.93,.925,.90),.91,texture="ivory_fabric",opacity=.62)
bedroom_curtain("white_sheer_single_cloth_sheet",white_sheer)
export_other("curtain_white_sheer",[38,39],["Single cloth sheet with generic alpha; reference weave transmission and irregular folds remain approximate"])

bouquet_composition = build_bedside_bouquet(globals())
export_other("bedside_flower_arrangement",[38,39],["Original cupped rose/orchid petals and branching stems; species and exact floral composition remain approximate"])
stats["bedside_flower_arrangement"]["source16_composition"] = bouquet_composition
# END_BEDSIDE_10

# Study. Capsule marble worktop over a formed bronze V-frame, drawers and chrome chair.
soft("capsule_worktop", (0, 0, 0.754), (2.48, 0.91, 0.065), marble, 0.58, 8, 80)
tube("folded_metal_desk_leg", [(-0.72, 0.22, 0.71), (-0.32, 0.22, 0.08), (-0.23, 0.22, 0.03), (-0.15, 0.22, 0.08), (0.25, 0.22, 0.71)], 0.026, mirror)
box("sculptural_slab_leg", (0.76, 0, 0.36), (0.06, 0.71, 0.72), mirror, 0.016)
book((-0.61, 0.06, 0.813), (0.33, 0.25, 0.035), (0.25, 0.23, 0.18), material_name="book_46")
lathe("pen_cup", [(0.035, 0), (0.040, 0.10)], dark, 32, center=(0.72, 0.09, 0.79))
for j in range(4): tube("pen", [(0.70 + j * 0.013, 0.09, 0.84), (0.70 + j * 0.013, 0.09, 0.97)], 0.002, brass)
export_other("writing_desk", [43, 44, 45], ["Marble veins and structural leg curves approximate the PDF"])

soft("office_seat", (0, 0, 0.51), (0.55, 0.54, 0.13), ivory, 0.38)
back = soft("high_office_back", (0, 0.225, 0.83), (0.52, 0.12, 0.69), ivory, 0.38)
back.rotation_euler.x = math.radians(-8)
cylinder("gas_lift", (0, 0, 0.285), 0.031, 0.38, mirror, 32)
for j in range(5):
    a = math.tau * j / 5
    x, y = 0.34 * math.cos(a), 0.34 * math.sin(a)
    tube("five_star_base", [(0, 0, 0.12), (x, y, 0.075)], 0.022, mirror)
    caster = cylinder("rubber_caster", (x, y, 0.050), 0.045, 0.026, dark, 24)
    caster.rotation_euler.x = math.pi / 2
for x in [-0.285, 0.285]:
    tube("formed_arm_support", [(x, 0.19, 0.53), (x, -0.19, 0.61), (x, -0.19, 0.70), (x, 0.16, 0.71)], 0.012, mirror)
    soft("arm_pad", (x, -0.025, 0.71), (0.065, 0.35, 0.045), ivory, 0.4, 8, 24)
export_other("office_chair", [43, 44], ["Seam layout differs; no adjustable chair mechanism"])

# Wardrobe island is rounded, with a recessed tray grid and actual drawer gaps.
soft("rounded_island_case", (0, 0, 0.53), (1.84, 0.94, 1.00), wood, 0.25, 10, 80)
soft("marble_island_cap", (0, 0, 1.055), (1.91, 1.00, 0.055), marble, 0.28, 8, 80)
for side in [-1, 1]:
    for j in range(3):
        box("island_drawer_face", (0, side * 0.474, 0.28 + j * 0.245), (1.48, 0.02, 0.223), wood, 0.007)
        box("island_drawer_pull", (0, side * 0.491, 0.33 + j * 0.245), (0.30, 0.012, 0.010), brass, 0.003)
box("inset_accessory_tray", (0, 0, 1.091), (1.20, 0.52, 0.018), brown, 0.025)
for x in [-0.42, -0.14, 0.14, 0.42]: box("tray_separator", (x, 0, 1.104), (0.009, 0.49, 0.024), brass, 0.003)
for j in range(6):
    x = -0.50 + j * 0.20
    sphere("jewellery_cushion", (x, 0.10, 1.13), (0.085, 0.09, 0.025), ivory, 16, 8)
    tube("bracelet", ellipse_points(0.044, 0.062, 1.152, 32, (x, 0.10)), 0.003, brass, True)
export_other("closet_island", [49, 50, 52], ["Accessory brands omitted; internal drawers are represented closed"])

# Two repeated cabinetry bays with glass doors, rods, hanging cloth and folded storage.
for x in [-0.48, 0.48]:
    box("walnut_cabinet_back", (x, 0.295, 1.45), (0.94, 0.022, 2.87), wood, 0.002)
    for z in [0.08, 0.38, 2.23, 2.87]:
        box("cabinet_shelf", (x, 0, z), (0.94, 0.60, 0.028), wood, 0.002)
        if z > 0.40: box("wardrobe_led", (x, 0.25, z - 0.025), (0.88, 0.012, 0.008), warm)
    tube("hanger_rod", [(x - 0.43, 0.0, 2.08), (x + 0.43, 0.0, 2.08)], 0.012, brass)
    for j in range(4):
        xx = x - 0.29 + j * 0.19
        tube("wooden_hanger", [(xx - 0.16, 0.015, 1.97), (xx, 0.015, 2.05), (xx + 0.16, 0.015, 1.97)], 0.011, wood)
        garment = soft("hanging_garment", (xx, 0.05, 1.58), (0.18, 0.21, 0.67), taupe if j % 2 else ivory, 0.48, 12, 24)
        for zz in [1.35, 1.55, 1.75]: cylinder("coat_button", (xx, -0.058, zz), 0.006, 0.005, dark, 12).rotation_euler.x = math.pi / 2
    for j in range(3): soft("folded_linen", (x, -0.02, 0.425 + j * 0.065), (0.43, 0.38, 0.055), ivory, 0.30, 8, 32)
    box("optical_glass_door", (x, -0.312, 1.45), (0.925, 0.005, 2.84), glass)
    for z in [0.018, 2.882]: box("bronze_door_rail", (x, -0.322, z), (0.954, 0.023, 0.019), brass, 0.002)
    box("long_door_handle", (x + 0.33, -0.344, 1.48), (0.012, 0.016, 0.36), dark, 0.004)
for x in [-0.96, 0, 0.96]: box("slim_bronze_stile", (x, -0.315, 1.45), (0.017, 0.025, 2.90), brass, 0.002)
export_other("glass_wardrobe", [46, 48, 49], ["Garments are simplified soft forms and do not reproduce branded clothing", "Door refraction depends on viewer support"])

# Bathroom. Open freestanding basin shell includes rounded rim and visible inner bowl.
profile = [(0.43, 0.07), (0.50, 0.13), (0.57, 0.26), (0.62, 0.46), (0.64, 0.57),
           (0.635, 0.595), (0.610, 0.603), (0.589, 0.590), (0.57, 0.47),
           (0.51, 0.28), (0.43, 0.16), (0.0, 0.15)]
lathe("continuous_bathtub_shell", profile, porcelain, 112, scale=(1.43, 0.71, 1))
cylinder("drain", (0.0, 0, 0.154), 0.028, 0.005, mirror, 32)
tube("floor_tub_faucet", [(0.96, 0.11, 0.0), (0.96, 0.11, 0.76), (0.92, 0.11, 0.83), (0.70, 0.11, 0.83)], 0.016, brass)
cylinder("faucet_foot", (0.96, 0.11, 0.022), 0.068, 0.035, brass, 48)
box("bath_tray", (-0.29, 0, 0.62), (0.25, 0.91, 0.021), wood, 0.004)
soft("rolled_towel", (-0.29, 0.13, 0.66), (0.19, 0.39, 0.075), linen, 0.59, 8, 32)
export_other("freestanding_bath", [56, 58], ["Bathtub surface is an original oval shell; exact product profile differs"])

box("vanity_carcass", (0, 0.04, 0.52), (2.10, 0.61, 0.46), wood, 0.014)
for x in [-0.74, 0.0, 0.74]:
    box("vanity_drawer", (x, -0.275, 0.52), (0.69, 0.026, 0.44), brass if x == 0 else wood, 0.007)
box("vanity_marble_top", (0, 0, 0.795), (2.14, 0.66, 0.080), marble, 0.009)
for x in [-0.58, 0.58]:
    lathe("wash_basin", [(0.22, 0), (0.29, 0.025), (0.31, 0.08), (0.309, 0.095), (0.289, 0.097), (0.26, 0.055), (0.10, 0.025), (0, 0.023)], porcelain, 72, scale=(1, 0.70, 1), center=(x, -0.05, 0.84))
    tube("bronze_tap", [(x, 0.235, 0.84), (x, 0.235, 1.03), (x, 0.10, 1.03)], 0.012, brass)
box("mirror_back", (0, 0.315, 1.69), (2.14, 0.025, 1.22), dark, 0.004)
for x in [-0.81, -0.27, 0.27, 0.81]: box("mirror_panel", (x, 0.293, 1.69), (0.53, 0.007, 1.19), mirror, 0.002)
for x in [-0.80, 0.80]: box("vertical_mirror_light", (x, 0.281, 1.69), (0.013, 0.008, 1.17), warm, 0.003)
box("vanity_underlight", (0, 0.16, 0.285), (1.98, 0.017, 0.009), warm)
export_other("bathroom_vanity", [56, 58], ["Reference uses inset rectangular basins; these are original shallow oval bowls", "Real mirror reflections depend on viewer policy"])

# Courtyard deck chair with slatted teak frame, cushion and changing back angle.
for x in [-0.36, 0.36]:
    tube("deckchair_rail", [(x, -0.96, 0.20), (x, 0.24, 0.23), (x, 0.80, 0.75)], 0.025, wood)
    for y in [-0.80, 0.50]: tube("deckchair_leg", [(x, y, 0), (x, y + 0.10, 0.33)], 0.025, wood)
for j in range(18):
    y = -0.89 + j * 0.06
    box("teak_seat_slat", (0, y, 0.232), (0.71, 0.048, 0.018), wood, 0.004)
for j in range(9):
    t = j / 8
    slat = box("teak_back_slat", (0, 0.24 + t * 0.54, 0.28 + t * 0.49), (0.71, 0.050, 0.018), wood, 0.004)
    slat.rotation_euler.x = math.radians(42)
soft("outdoor_seat_cushion", (0, -0.33, 0.285), (0.69, 1.14, 0.095), ivory, 0.38)
back = soft("outdoor_back_cushion", (0, 0.49, 0.545), (0.69, 0.70, 0.09), ivory, 0.38)
back.rotation_euler.x = math.radians(42)
export_other("pool_chaise", [34, 35, 36], ["Teak slat details approximate the outdoor chairs; no manufacturer's weave"])

cylinder("umbrella_weighted_base", (0, 0, 0.035), 0.29, 0.065, porcelain, 64)
cylinder("umbrella_mast", (0, 0, 1.18), 0.024, 2.36, wood, 32)
vertices = []
faces = []
for ring, (radius, z) in enumerate([(0.035, 2.52), (0.35, 2.47), (0.75, 2.36), (1.22, 2.25)]):
    for i in range(96):
        a = math.tau * i / 96
        scallop = 0.025 * math.sin(a * 8) ** 2 if ring == 3 else 0
        vertices.append((radius * math.cos(a), radius * math.sin(a), z - scallop))
for j in range(3):
    for i in range(96):
        n = (i + 1) % 96
        faces.append((j * 96 + i, j * 96 + n, (j + 1) * 96 + n, (j + 1) * 96 + i))
canopy = mesh_object("stitched_canvas_canopy", vertices, faces, ivory)
canopy.modifiers.new("canvas_thickness", "SOLIDIFY").thickness = 0.004
for j in range(8):
    a = math.tau * j / 8
    tube("umbrella_rib", [(0, 0, 2.42), (0.72 * math.cos(a), 0.72 * math.sin(a), 2.34), (1.21 * math.cos(a), 1.21 * math.sin(a), 2.245)], 0.005, dark)
    tube("canopy_seam", [(0.03 * math.cos(a), 0.03 * math.sin(a), 2.527), (0.75 * math.cos(a), 0.75 * math.sin(a), 2.367), (1.215 * math.cos(a), 1.215 * math.sin(a), 2.254)], 0.0025, ivory)
export_other("courtyard_umbrella", [34, 35], ["Canopy is an original eight-rib canvas approximation"])

# Mesh leaves have a center ridge and curved outline, rather than solid spheres.
def leaf(name, origin, direction, length, width, mat):
    direction = Vector(direction).normalized()
    across = direction.cross(Vector((0, 0, 1)))
    if across.length < 0.01: across = Vector((1, 0, 0))
    across.normalize()
    up = across.cross(direction).normalized()
    start = Vector(origin)
    vertices = []
    for j in range(7):
        t = j / 6
        center = start + direction * (length * t) + up * (0.022 * math.sin(t * math.pi))
        spread = width * math.sin(t * math.pi) / 2
        for side in [-1, 0, 1]:
            vertices.append(tuple(center + across * (side * spread) - up * (0.012 * abs(side) * math.sin(t * math.pi))))
    faces = []
    for j in range(6):
        a = j * 3
        faces.extend([(a, a + 3, a + 4, a + 1), (a + 1, a + 4, a + 5, a + 2)])
    obj = mesh_object(name, vertices, faces, mat)
    obj.modifiers.new("leaf_thickness", "SOLIDIFY").thickness = 0.0008
    return obj


for stem in range(12):
    a = random.random() * math.tau
    origin = (random.uniform(-0.43, 0.43), random.uniform(-0.43, 0.43), 0)
    height = random.uniform(1.45, 2.85)
    tip = (origin[0] + 0.17 * math.cos(a), origin[1] + 0.17 * math.sin(a), height)
    tube("bamboo_culm", [origin, (origin[0], origin[1], height * 0.55), tip], 0.014, bark)
    for node in range(1, 12):
        t = node / 12
        base = Vector(origin).lerp(Vector(tip), t)
        for side in [-1, 1]:
            branch_a = a + side * 1.1 + node * 0.53
            branch = Vector((0.42 * math.cos(branch_a), 0.42 * math.sin(branch_a), 0.15))
            end = base + branch
            tube("fine_bamboo_branch", [tuple(base), tuple(end)], 0.0026, bark)
            for k in range(5):
                p = base.lerp(end, (k + 1) / 6)
                direction = (math.cos(branch_a + side * 0.40), math.sin(branch_a + side * 0.40), 0.05 + random.random() * 0.20)
                leaf("bamboo_lance_leaf", tuple(p), direction, random.uniform(0.16, 0.25), random.uniform(0.028, 0.041), random.choice(leaves))
export_other("foliage_shrub", [31, 34, 35], ["Foliage is static original geometric bamboo; reference density and species differ", "No wind animation or scanned leaf textures"])

lathe("rounded_terrace_planter", [(0.25, 0), (0.29, 0.05), (0.31, 0.40), (0.30, 0.45), (0.28, 0.45), (0.26, 0.07)], porcelain, 64)
tube("olive_trunk", [(0, 0, 0.35), (0.05, 0.04, 0.96), (-0.045, 0.02, 1.65)], 0.030, bark)
for j in range(24):
    a = j * 2.39996323
    z = random.uniform(1.05, 2.05)
    end = Vector((0.40 * math.cos(a), 0.40 * math.sin(a), z))
    tube("olive_branch", [(0, 0, 0.83), tuple(end)], 0.006, bark)
    for k in range(7):
        p = end + Vector((random.uniform(-0.12, 0.12), random.uniform(-0.12, 0.12), random.uniform(-0.15, 0.15)))
        leaf("olive_leaf", tuple(p), (math.cos(a + k), math.sin(a + k), random.uniform(-0.4, 0.5)), 0.12, 0.025, random.choice(leaves))
export_other("terrace_planter", [43, 47], ["Original low-density olive tree; reference plant species differs"])

# Additional repeatable detailing assets fill major reference silhouettes.
profile = [(0.20, 0), (0.20, 0.04), (0.09, 0.18), (0.20, 0.36), (0.10, 0.52),
           (0.20, 0.70), (0.11, 0.86), (0.20, 1.04), (0.11, 1.20), (0.18, 1.37), (0.045, 1.54)]
lathe("sculpted_ceramic_floor_lamp", profile, porcelain, 80)
export_other("sculptural_floor_lamp", [25, 26, 30], ["Original stacked ceramic form; no internal lamp implementation"])

# BEGIN_BEDROOM_PENDANT_11: elevations inferred from bedroom photographs.
# The separate bedroom soffit lowers the ceiling to307.5cm. Shorten only
# the suspension above the opal rods, preserving their floor elevations.
for x, segment_centres in [(-.12,(1.73,1.32)),(.12,(1.46,1.035))]:
    cylinder("bronze_pendant_ceiling_cup",(x,0,3.075),.025,.015,brass,48)
    for centre in segment_centres:
        cylinder("pendant_opal_segment",(x,0,centre),.018,.350,warm,48)
        for cap_z in [centre-.179,centre+.179]:
            cylinder("pendant_bronze_end_cap",(x,0,cap_z),.021,.012,brass,40)
    # The cable is1.8mm in diameter. It ends at the cap rather than running
    # through the visible opal rods, and continues only across their short gap.
    upper, lower = segment_centres
    for bottom,top in [(upper+.185,3.0675),(lower+.185,upper-.185)]:
        cylinder("thin_black_pendant_cable",(x,0,(bottom+top)/2),.0009,top-bottom,dark,16)
export_other("bedroom_pendant",[38,39],["Original staggered pair; source segment/ceiling elevations inferred from photographs, exact product optics differ"])
# END_BEDROOM_PENDANT_11

box("closet_console", (0, 0, 0.765), (1.32, 0.50, 0.11), wood, 0.011)
for x in [-0.41, 0.41]: box("console_drawer", (x, -0.258, 0.775), (0.47, 0.018, 0.080), wood, 0.003)
cylinder("round_mirror_frame", (0, 0.23, 1.17), 0.28, 0.017, brass, 80).rotation_euler.x = math.pi / 2
cylinder("round_mirror_face", (0, 0.217, 1.17), 0.267, 0.006, mirror, 80).rotation_euler.x = math.pi / 2
export_other("dressing_console", [51, 52], ["Original wardrobe dressing console; reference drawer layout differs"])

# Real ripple surface for still/live reflection. No simulation or caustics baked in.
vertices = []
faces = []
nx, ny = 48, 120
for j in range(ny + 1):
    for i in range(nx + 1):
        x, y = 2.45 * (i / nx - 0.5), 7.7 * (j / ny - 0.5)
        z = 0.006 * math.sin(x * 17 + y * 9) + 0.004 * math.sin(x * 8 - y * 19)
        vertices.append((x, y, z))
for j in range(ny):
    for i in range(nx):
        a = j * (nx + 1) + i
        faces.append((a, a + 1, a + nx + 2, a + nx + 1))
mesh_object("static_rippled_pool_surface", vertices, faces, water)
export_other("pool_water_surface", [34, 35], ["Static ripples; accurate absorption, caustics and animated refraction require renderer support"])

(ROOT / "other-asset-stats.json").write_text(json.dumps(stats, indent=2) + "\n")
generated_maps = []
generated_paths = list((OUT / "textures").glob("*fabric*.png"))
generated_paths += [OUT/"textures"/f"{label}-base.png" for label in ["mottled_sofa","quilted_duvet","chocolate_throw"]]
for path in sorted(generated_paths):
    generated_maps.append({"file": str(path.relative_to(ROOT)), "source": "Original analytic textiles generated by build_other.py with fixed seeds730/731",
                           "license": "GPL-2.0-or-later", "sha256": hashlib.sha256(path.read_bytes()).hexdigest()})
bedroom_records = {Path(record["file"]).name: record for record in bedroom_albedo_records}
for record in generated_maps:
    authored = bedroom_records.get(Path(record["file"]).name)
    if authored:
        record.update({key:value for key,value in authored.items() if key != "file"})
(ROOT / "other-sources.json").write_text(json.dumps({"generated_maps": generated_maps,
    "bedroom_fiber_scale": {"repeats_per_authored_metre":5.2, "yarn_cycles_per_tile":64,
                            "technical_yarn_pitch_mm":1000/(64*5.2),
                            "macro_patterns":"Quilting, folds, borders and stitches remain geometry"},
    "shared_maps": "sources.json records the CC0 Poly Haven walnut maps; build.py supplies original Calacatta Viola maps",
    "geometry": "Original deterministic procedural geometry authored for this project",
    "reference": "User-supplied rust/docs/design-demo.pdf, pages identified in other-asset-stats.json"}, indent=2) + "\n")
print(f"Exported {len(stats)} additional original reference assets; {sum(v['triangles'] for v in stats.values())} triangles", flush=True)
