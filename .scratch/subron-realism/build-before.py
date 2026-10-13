"""Build the shipped subron neighborhood with Blender, in metres.

Run: blender --background --python build.py
The reference informs the architecture and street pattern, not facade details.
No imagery is embedded in the exported assets.
"""
import bpy
import math
import random
import struct
import sys
from pathlib import Path
from mathutils import Vector, Matrix

OUT = Path(__file__).resolve().parent
random.seed(719)
bpy.ops.object.select_all(action='SELECT')
bpy.ops.object.delete(use_global=False)
scene = bpy.context.scene
scene.unit_settings.system = 'METRIC'
scene.unit_settings.scale_length = 1.0
bpy.context.preferences.filepaths.save_version = 0

def material(name, color, roughness=0.8, metallic=0):
    m = bpy.data.materials.new(name)
    m.diffuse_color = (*color, 1)
    m.use_nodes = True
    p = m.node_tree.nodes.get('Principled BSDF')
    p.inputs['Base Color'].default_value = (*color, 1)
    p.inputs['Roughness'].default_value = roughness
    p.inputs['Metallic'].default_value = metallic
    return m

plasters = [material('Warm lime plaster '+str(i), c) for i,c in enumerate([
    (.72,.65,.51), (.84,.78,.64), (.65,.59,.49), (.89,.84,.73)])]
tiles = [material('Terracotta '+str(i), c) for i,c in enumerate([
    (.46,.16,.075), (.56,.22,.12), (.63,.28,.16), (.39,.13,.065)])]
stone = material('Limestone coping', (.63,.59,.49))
asphalt = material('Weathered asphalt', (.12,.135,.14))
paving = material('Pale sidewalk', (.57,.54,.46))
grass = material('Dry Mediterranean lawn', (.23,.29,.105))
soil = material('Garden soil', (.26,.19,.115))
leaves = [material('Olive foliage '+str(i), c) for i,c in enumerate([
    (.105,.18,.06), (.19,.27,.105), (.29,.34,.16), (.065,.13,.045)])]
bark = material('Tree bark', (.21,.14,.085))
glass = material('Blue gray window glass', (.075,.135,.16), .22, .35)
shutter = material('Sage shutters', (.23,.30,.24))
white = material('Painted ivory', (.85,.84,.74))
dark = material('Dark metal', (.055,.065,.06), .4, .45)
wood = material('Pergola cedar', (.30,.17,.075))
solar = material('Solar collector', (.025,.065,.10), .28, .35)
stripe = material('Road markings', (.75,.73,.60))
carpaint = [material('Car '+str(i), c, .3, .35) for i,c in enumerate([
    (.65,.65,.61), (.14,.20,.24), (.37,.08,.055)])]

# Build meshes directly, batching faces by material for a compact runtime asset.
vertices, faces, slots = [], [], []
materials = list(bpy.data.materials)
transform = Matrix.Identity(4)

def poly(points, mat):
    start = len(vertices)
    vertices.extend(tuple(transform @ Vector(p)) for p in points)
    faces.append(tuple(range(start, start+len(points))))
    slots.append(materials.index(mat))

def box(x,y,z,w,d,h,mat):
    p = [(x+sx*w/2,y+sy*d/2,z+sz*h/2) for sx,sy,sz in
         [(-1,-1,-1),(1,-1,-1),(1,1,-1),(-1,1,-1),(-1,-1,1),(1,-1,1),(1,1,1),(-1,1,1)]]
    for f in [(3,2,1,0),(0,1,5,4),(1,2,6,5),(2,3,7,6),(3,0,4,7),(4,5,6,7)]:
        poly([p[i] for i in f],mat)

def cylinder(x,y,z,r,h,mat,n=10):
    low = [(x+r*math.cos(i*math.tau/n),y+r*math.sin(i*math.tau/n),z-h/2) for i in range(n)]
    high = [(a,b,z+h/2) for a,b,_ in low]
    poly(list(reversed(low)),mat)
    poly(high,mat)
    for i in range(n):
        j=(i+1)%n
        poly([low[i],low[j],high[j],high[i]],mat)

def crown(x,y,z,rx,ry,rz,mat):
    n, rings = 9, 5
    grid=[]
    for j in range(rings+1):
        phi = math.pi*j/rings
        grid.append([(x+rx*math.sin(phi)*math.cos(i*math.tau/n)*(1+random.uniform(-.12,.12)),
                      y+ry*math.sin(phi)*math.sin(i*math.tau/n)*(1+random.uniform(-.12,.12)),
                      z+rz*math.cos(phi)) for i in range(n)])
    for j in range(rings):
        for i in range(n):
            k=(i+1)%n
            poly([grid[j][i],grid[j+1][i],grid[j+1][k],grid[j][k]],mat)

def tree(x,y,s=1):
    cylinder(x,y,1.6*s,.16*s,3.2*s,bark)
    for dx,dy,dz in [(-.7,0,0),(.7,.1,.25),(0,.65,.6),(0,-.55,.5),(0,0,1.2)]:
        crown(x+dx*s,y+dy*s,(3.5+dz)*s,1.25*s,1.2*s,1.35*s,random.choice(leaves))

def house(x,y,angle=0):
    global transform
    previous=transform
    transform=Matrix.Translation((x,y,0)) @ Matrix.Rotation(angle,4,'Z')
    w=random.uniform(8.8,10.5); d=random.uniform(10,12); h=random.choice([5.6,6.1,6.5])
    wall=random.choice(plasters); roof=random.choice(tiles)
    box(0,0,.05,18,22,.12,grass)
    box(0,-9,.12,1.5,6,.18,paving)
    box(0,0,h/2,w,d,h,wall)
    box(0,0,.28,w+.18,d+.18,.4,stone)
    box(0,0,h-.2,w+.22,d+.22,.2,white)
    # Hipped roof, with visible tile courses and raised seams on the front slopes.
    a=w/2+.45; b=d/2+.45; ridge=h+2.1; run=b-2.4
    box(0,0,h-.035,2*a,2*b,.10,white)
    poly([(-a,-b,h),(a,-b,h),(0,-run,ridge)],roof)
    poly([(a,-b,h),(a,b,h),(0,run,ridge),(0,-run,ridge)],roof)
    poly([(a,b,h),(-a,b,h),(0,run,ridge)],roof)
    poly([(-a,b,h),(-a,-b,h),(0,-run,ridge),(0,run,ridge)],roof)
    for side in [-1,1]:
        for j in range(1,13):
            t=j/13
            xx=side*a*(1-t); zz=h+2.1*t+.018; extent=b-2.4*t
            box(xx,0,zz,.045,extent*2,.04,random.choice(tiles))
        for yy in range(-int(run*3),int(run*3)+1):
            for j in range(12):
                t0=j/13; t1=(j+1)/13; y0=yy/3
                poly([(side*a*(1-t0),y0,h+2.1*t0+.03),
                      (side*a*(1-t1),y0,h+2.1*t1+.03),
                      (side*a*(1-t1),y0+.045,h+2.1*t1+.045),
                      (side*a*(1-t0),y0+.045,h+2.1*t0+.045)],roof)
    box(0,0,ridge+.04,.20,run*2,.16,roof)
    # Recessed-looking framed windows on all elevations, shutters, sills.
    for side in [-1,1]:
        for z in [1.7,4.35]:
            for xx in [-w*.29,w*.29]:
                yy=side*(d/2+.035)
                box(xx,yy,z,1.48,.10,1.5,white)
                box(xx,yy+side*.065,z,1.22,.04,1.26,glass)
                box(xx,yy+side*.095,z,.045,.04,1.3,white)
                box(xx,yy+side*.095,z,1.26,.04,.045,white)
                box(xx,yy,z-.8,1.66,.4,.10,stone)
                for dx in [-.96,.96]:
                    box(xx+dx,yy,z,.38,.10,1.4,shutter)
            for yy in [-d*.27,d*.27]:
                xx=side*(w/2+.04)
                box(xx,yy,z,.10,1.45,1.5,white)
                box(xx+side*.06,yy,z,.04,1.22,1.26,glass)
                box(xx,yy,z-.8,.4,1.66,.1,stone)
    box(0,-d/2-.08,1.15,1.12,.15,2.3,wood)
    box(.38,-d/2-.18,1.2,.05,.08,.24,dark)
    # Entrance canopy and pergola.
    for xx in [-1.8,1.8]:
        box(xx,-d/2-2,1.45,.16,.16,2.9,wood)
    for yy in [-d/2-2,-d/2]:
        box(0,yy,2.9,4.0,.18,.2,wood)
    for xx in [-1.8,-1.2,-.6,0,.6,1.2,1.8]:
        box(xx,-d/2-1,3.0,.12,2.4,.14,wood)
    # Roof solar hot-water collector and white tank, common in the reference area.
    box(w*.25,.5,h+1.2,1.6,2.1,.12,solar)
    box(w*.25,1.65,h+1.4,1.5,.65,.6,white)
    # Low boundary walls with an open front gate.
    for xx in [-8.7,8.7]:
        box(xx,0,.5,.22,21.5,1.0,stone)
    box(0,10.7,.5,17.4,.22,1,stone)
    for xx in [-5.15,5.15]:
        box(xx,-10.7,.48,7.0,.22,.96,stone)
        box(xx,-10.7,1.0,7.1,.32,.10,white)
    for tx,ty in [(-6.6,-6.9),(6.4,6.5),(-6.5,7)]:
        tree(tx,ty,random.uniform(.7,1.15))
    for tx in [-6,-4,4,6]:
        crown(tx,-9.8,.8,.85,.6,.7,random.choice(leaves))
    transform=previous

road_index = 0
def road(x,y,length,angle=0):
    global transform
    global road_index
    previous=transform
    # Millimetre separation prevents coplanar intersections from flickering.
    road_index += 1
    transform=Matrix.Translation((x,y,road_index*.002)) @ Matrix.Rotation(angle,4,'Z')
    box(0,0,.01,length,7,.08,asphalt)
    for side in [-1,1]:
        box(0,side*4.25,.11,length,1.5,.22,paving)
        box(0,side*3.55,.13,length,.16,.26,stone)
    transform=previous

def car(x,y,angle=0):
    global transform
    previous=transform
    transform=Matrix.Translation((x,y,0)) @ Matrix.Rotation(angle,4,'Z')
    paint=random.choice(carpaint)
    box(0,0,.65,1.8,4.1,.75,paint)
    box(0,-.1,1.23,1.55,2.2,.65,glass)
    box(0,-.1,1.58,1.6,2.25,.10,paint)
    for xx in [-.87,.87]:
        for yy in [-1.3,1.3]:
            crown(xx,yy,.43,.14,.36,.36,dark)
    for xx in [-.57,.57]:
        box(xx,-2.08,.76,.42,.05,.19,white)
        box(xx,2.08,.76,.42,.05,.17,tiles[0])
    transform=previous

# Continuous flat terrain: the application masks the actual Site, at any size.
box(0,0,-.051,280,280,.10,grass)
for y in [-25,25,-77,77]:
    road(-23,y,208)
for x in [-127,81]:
    road(x,0,210,math.pi/2)
# Regular western blocks and terracotta roof clusters.
for y in [-94,-64,-42,42,64,94]:
    for x in [-112,-91,-70,-49,-28,-7,14,35,56]:
        house(x,y,0 if y in [42,94,-64] else math.pi)
# An oblique eastern street and a planted green wedge echo the aerial reference.
road(108,0,230,math.pi/2-.38)
for k in range(-4,5):
    y=k*23; x=108+math.sin(.38)*y
    for side in [-1,1]:
        hx=x+side*18
        if hx<78: continue
        house(hx,y,math.pi/2-.38 if side<0 else -math.pi/2-.38)
for i in range(28):
    x=random.uniform(62,84); y=random.uniform(-65,65)
    if abs(y)>32 and abs(y)<49: continue
    tree(x,y,random.uniform(.8,1.5))
for x in [-102,-63,-20,22,60]:
    for y in [-25,25]:
        car(x,y+2.25,math.pi/2)
        cylinder(x+7,y+4.5,2.6,.065,5.2,dark)
        box(x+7,y+4.2,5.2,.3,.9,.12,dark)

mesh=bpy.data.meshes.new('subron authored neighborhood')
mesh.from_pydata(vertices,[],faces)
mesh.materials.clear()
for m in materials: mesh.materials.append(m)
mesh.update()
obj=bpy.data.objects.new('subron',mesh)
scene.collection.objects.link(obj)
for p,slot in zip(mesh.polygons,slots): p.material_index=slot
mesh.calc_loop_triangles()

# SH3DSUR1: group count, then RGB, triangle count, and xyz/normal float32 vertices.
# Convert right-handed Blender metres to right-handed Java coordinates in cm.
groups={}
for tri in mesh.loop_triangles:
    group=groups.setdefault(tri.material_index,[])
    n=tri.normal
    for vi in tri.vertices:
        p=mesh.vertices[vi].co
        group.extend([p.x*100,p.z*100,-p.y*100,n.x,n.z,-n.y])
with (OUT/'subron.mesh').open('wb') as f:
    f.write(b'SH3DSUR1'); f.write(struct.pack('<I',len(groups)))
    for slot,data in sorted(groups.items()):
        f.write(struct.pack('<3fI',*materials[slot].diffuse_color[:3],len(data)//18))
        f.write(struct.pack('<%sf'%len(data),*data))

world=bpy.data.worlds.new('Clear Mediterranean afternoon')
scene.world=world; world.use_nodes=True
nodes=world.node_tree.nodes
sky=nodes.new('ShaderNodeTexSky'); sky.sky_type='MULTIPLE_SCATTERING'
sky.sun_elevation=math.radians(38); sky.sun_rotation=math.radians(125)
world.node_tree.links.new(sky.outputs['Color'],nodes.get('Background').inputs['Color'])
nodes.get('Background').inputs['Strength'].default_value=.3
light=bpy.data.lights.new('Afternoon sun','SUN'); light.energy=2.3; light.angle=.10
sun=bpy.data.objects.new('Afternoon sun',light); scene.collection.objects.link(sun)
sun.rotation_euler=(math.radians(32),math.radians(-25),math.radians(-30))
camdata=bpy.data.cameras.new('Eye level 1.7m'); cam=bpy.data.objects.new('Eye level 1.7m',camdata)
scene.collection.objects.link(cam); scene.camera=cam
cam.location=(4,16,1.7)
cam.rotation_euler=(Vector((-9,44,3.5))-cam.location).to_track_quat('-Z','Y').to_euler()
camdata.lens=27
scene.render.engine='CYCLES'; scene.cycles.samples=32
scene.cycles.use_denoising=True
scene.render.resolution_x=1440; scene.render.resolution_y=900; scene.render.resolution_percentage=100
scene.view_settings.view_transform='AgX'
scene.view_settings.exposure=-2.5
bpy.ops.wm.save_as_mainfile(filepath=str(OUT/'subron.blend'))
bpy.ops.object.select_all(action='DESELECT'); obj.select_set(True); bpy.context.view_layer.objects.active=obj
bpy.ops.export_scene.gltf(filepath=str(OUT/'subron.glb'),use_selection=True,export_format='GLB')
if '--skip-previews' in sys.argv:
    print('SUBRON ASSETS COMPLETE',len(mesh.loop_triangles),'triangles')
    raise SystemExit(0)
scene.render.filepath=str(OUT/'preview-eye-level.png')
bpy.ops.render.render(write_still=True)
cam.location=(165,-210,230)
cam.rotation_euler=(Vector((0,0,0))-cam.location).to_track_quat('-Z','Y').to_euler()
camdata.lens=43
scene.render.filepath=str(OUT/'preview-aerial.png')
bpy.ops.render.render(write_still=True)
print('SUBRON COMPLETE',len(mesh.loop_triangles),'triangles')
