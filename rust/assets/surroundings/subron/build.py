"""Build the shipped subron neighborhood with Blender, in metres.

Run: blender --background --python build.py
The reference informs the architecture and street pattern, not facade details.
Bundled CC0 surface scans and an original Blender foliage atlas are embedded.
"""
import bpy
import math
import random
import struct
import sys
import json
import zlib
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
texture_paths = []
material_info = {}

def texture(path):
    if path not in texture_paths: texture_paths.append(path)
    return texture_paths.index(path)

def scanned(m, asset, scale):
    info = material_info[m.name]
    info['scale'] = scale
    p = m.node_tree.nodes.get('Principled BSDF')
    for kind, socket in [('Diffuse','Base Color'), ('nor_gl','Normal')]:
        path = 'textures/' + asset + '_' + kind + '.jpg'
        info['diffuse' if kind == 'Diffuse' else 'normal'] = texture(path)
        img = bpy.data.images.load(str(OUT/path), check_existing=True)
        tex = m.node_tree.nodes.new('ShaderNodeTexImage'); tex.image = img
        if kind == 'nor_gl':
            img.colorspace_settings.name = 'Non-Color'
            normal = m.node_tree.nodes.new('ShaderNodeNormalMap')
            m.node_tree.links.new(tex.outputs['Color'],normal.inputs['Color'])
            m.node_tree.links.new(normal.outputs['Normal'],p.inputs[socket])
        else:
            mix = m.node_tree.nodes.new('ShaderNodeMixRGB'); mix.blend_type='MULTIPLY'
            mix.inputs[0].default_value=1; mix.inputs[2].default_value=m.diffuse_color
            m.node_tree.links.new(tex.outputs['Color'],mix.inputs[1])
            m.node_tree.links.new(mix.outputs[0],p.inputs[socket])

def material(name, color, roughness=0.8, metallic=0):
    m = bpy.data.materials.new(name)
    m.diffuse_color = (*color, 1)
    m.use_nodes = True
    p = m.node_tree.nodes.get('Principled BSDF')
    p.inputs['Base Color'].default_value = (*color, 1)
    p.inputs['Roughness'].default_value = roughness
    p.inputs['Metallic'].default_value = metallic
    material_info[name] = dict(roughness=roughness, metallic=metallic, diffuse=-1, normal=-1, two_sided=False, scale=2.0)
    return m

plasters = [material('Warm lime plaster '+str(i), c) for i,c in enumerate([
    (.72,.65,.51), (.84,.78,.64), (.65,.59,.49), (.89,.84,.73)])]
tiles = [material('Terracotta '+str(i), c) for i,c in enumerate([
    (.40,.16,.085), (.44,.18,.095), (.48,.20,.11), (.43,.17,.09)])]
stone = material('Limestone coping', (.63,.59,.49))
asphalt = material('Weathered asphalt', (.12,.135,.14))
paving = material('Pale sidewalk', (.57,.54,.46))
grass = material('Dry Mediterranean lawn', (.23,.29,.105))
soil = material('Garden soil', (.26,.19,.115))
leaves = [material('Olive foliage '+str(i), c) for i,c in enumerate([
    (.105,.18,.06), (.19,.27,.105), (.29,.34,.16), (.065,.13,.045)])]
bark = material('Tree bark', (.21,.14,.085))
glass = material('Blue gray window glass', (.10,.14,.17), .09, .70)
shutter = material('Sage shutters', (.23,.30,.24))
white = material('Painted ivory', (.85,.84,.74))
dark = material('Dark metal', (.055,.065,.06), .4, .45)
wood = material('Pergola cedar', (.30,.17,.075))
solar = material('Solar collector', (.025,.065,.10), .28, .35)
stripe = material('Road markings', (.75,.73,.60))
carpaint = [material('Car '+str(i), c, .3, .35) for i,c in enumerate([
    (.65,.65,.61), (.14,.20,.24), (.37,.08,.055)])]
distant_leaves = material('Distant olive scrub', (.12,.17,.065))

for m in plasters: scanned(m, 'painted_plaster_wall', 3.5)
scanned(asphalt, 'asphalt_02', 2.4)
scanned(paving, 'concrete_pavement', 3.0)
scanned(stone, 'painted_plaster_wall', 1.4)
scanned(grass, 'grass_ground', 3.2)
scanned(bark, 'bark_brown_02', 1.5)
# Scans contain their own albedo; avoid multiplying dark asphalt/grass twice.
for m,c in [(asphalt,(.62,.65,.67)),(paving,(.95,.91,.82)),(grass,(.60,.65,.43)),(bark,(.8,.72,.60))]:
    m.diffuse_color=(*c,1)
    for node in m.node_tree.nodes:
        if node.type=='MIX_RGB': node.inputs[2].default_value=(*c,1)
for m in leaves:
    m.diffuse_color=(.72,.79,.55,1)
    info=material_info[m.name]; info['diffuse']=texture('textures/olive-twig.png'); info['two_sided']=True
    tex=m.node_tree.nodes.new('ShaderNodeTexImage'); tex.image=bpy.data.images.load(str(OUT/'textures/olive-twig.png'),check_existing=True)
    p=m.node_tree.nodes.get('Principled BSDF')
    m.node_tree.links.new(tex.outputs['Color'],p.inputs['Base Color'])
    m.node_tree.links.new(tex.outputs['Alpha'],p.inputs['Alpha'])

# Build meshes directly, batching faces by material for a compact runtime asset.
vertices, faces, slots, face_uvs = [], [], [], []
materials = list(bpy.data.materials)
transform = Matrix.Identity(4)

def poly(points, mat, uv=None):
    start = len(vertices)
    vertices.extend(tuple(transform @ Vector(p)) for p in points)
    faces.append(tuple(range(start, start+len(points))))
    slots.append(materials.index(mat))
    if uv is None:
        normal=(Vector(points[1])-Vector(points[0])).cross(Vector(points[2])-Vector(points[0]))
        axis=max(range(3),key=lambda a: abs(normal[a]))
        axes=[a for a in range(3) if a!=axis]
        scale=material_info[mat.name]['scale']
        uv=[(p[axes[0]]/scale,p[axes[1]]/scale) for p in points]
    face_uvs.append(uv)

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
    if mat in leaves:
        # Oriented twig clusters create open silhouettes and internal shadowing.
        # Cards are static, masked and two-sided, never camera-facing billboards.
        count=64 if max(rx,ry,rz)>1 else 24
        for i in range(count):
            direction=Vector((random.gauss(0,1),random.gauss(0,1),random.gauss(0,1))).normalized()
            radius=random.uniform(.35,1.0)**.5
            center=Vector((x+direction.x*rx*radius,y+direction.y*ry*radius,z+direction.z*rz*radius))
            normal=(direction+Vector((0,0,.6))).normalized()
            tangent=normal.cross(Vector((0,1,.01))).normalized()
            bitangent=normal.cross(tangent).normalized()
            roll=random.uniform(0,math.tau)
            tangent,bitangent=(tangent*math.cos(roll)+bitangent*math.sin(roll),
                               bitangent*math.cos(roll)-tangent*math.sin(roll))
            size=random.uniform(.42,.70)*max(rx,ry,rz)
            u=tangent*size*.5; v=bitangent*size*.5
            poly([center-u-v,center+u-v,center+u+v,center-u+v],mat,[(0,0),(1,0),(1,1),(0,1)])
        return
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
    for k in range(7):
        a=k*2.4; start=Vector((x,y,(1.6+k*.16)*s)); end=start+Vector((math.cos(a)*1.3*s,math.sin(a)*1.3*s,1.7*s))
        branch(start,end,.065*s,bark)
    for dx,dy,dz in [(-.7,0,0),(.7,.1,.25),(0,.65,.6),(0,-.55,.5),(0,0,1.2)]:
        crown(x+(dx+random.uniform(-.22,.22))*s,y+(dy+random.uniform(-.22,.22))*s,(3.5+dz)*s,
              random.uniform(1.0,1.4)*s,random.uniform(1.0,1.4)*s,random.uniform(1.0,1.45)*s,random.choice(leaves))

def branch(start,end,r,mat):
    axis=(end-start).normalized(); u=axis.cross(Vector((0,1,.01))).normalized()*r; v=axis.cross(u)
    for i in range(6):
        a=i*math.tau/6; b=(i+1)*math.tau/6
        d0=u*math.cos(a)+v*math.sin(a); d1=u*math.cos(b)+v*math.sin(b)
        poly([start+d0,start+d1,end+d1*.25,end+d0*.25],mat)

def house(x,y,angle=0):
    global transform
    previous=transform
    transform=Matrix.Translation((x,y,0)) @ Matrix.Rotation(angle,4,'Z')
    w=random.uniform(8.8,10.5); d=random.uniform(10,12); h=random.choice([5.6,6.1,6.5])
    wall=random.choice(plasters); roof=random.choice(tiles)
    box(0,0,.05,18,22,.12,grass)
    box(0,-9,.12,1.5,6,.18,paving)
    # Real openings: solid walls around recessed glass, with a dark interior.
    for axis in [0,1]:
        length=w if axis==0 else d
        reach=d/2 if axis==0 else w/2
        centers=[-length*(.29 if axis==0 else .27),length*(.29 if axis==0 else .27)]
        breaks=sorted([-length/2,length/2]+[c+offset for c in centers for offset in [-.74,.74]])
        heights=[0,.95,2.45,3.60,5.10,h]
        for side in [-1,1]:
            for lo,hi in zip(breaks,breaks[1:]):
                for bottom,top in zip(heights,heights[1:]):
                    if any(abs((lo+hi)/2-c)<.74 for c in centers) and bottom in [.95,3.60]: continue
                    if axis==0: box((lo+hi)/2,side*(reach-.11),(bottom+top)/2,hi-lo,.22,top-bottom,wall)
                    else: box(side*(reach-.11),(lo+hi)/2,(bottom+top)/2,.22,hi-lo,top-bottom,wall)
    box(0,0,.13,w-.4,d-.4,.18,soil)
    box(0,0,3.0,w-.4,d-.4,.20,wall)
    box(0,0,.28,w+.18,d+.18,.4,stone)
    box(0,0,h-.2,w+.22,d+.22,.2,white)
    # Hipped roof, with visible tile courses and raised seams on the front slopes.
    a=w/2+.45; b=d/2+.45; ridge=h+2.1; run=b-2.4
    box(0,0,h-.035,2*a,2*b,.10,white)
    poly([(-a,-b,h),(a,-b,h),(0,-run,ridge)],roof)
    poly([(a,-b,h),(a,b,h),(0,run,ridge),(0,-run,ridge)],roof)
    poly([(a,b,h),(-a,b,h),(0,run,ridge)],roof)
    poly([(-a,b,h),(-a,-b,h),(0,-run,ridge),(0,run,ridge)],roof)
    # Individual curved clay tiles on all four slopes, with staggered joints.
    for front in [False,True]:
        rows=10 if not front else 6
        for side in [-1,1]:
            for row in range(rows):
                t0=row/rows; t1=min(1,(row+1.08)/rows)
                extent=(a*(1-t1)) if front else (b-2.4*t1)
                count=int(2*extent/.28)
                for col in range(count):
                    along=(col-count*.5)*.28
                    mat=random.choice(tiles)
                    def point(u,t,lift):
                        return (u,side*(b-2.4*t),h+2.1*t+lift) if front else (side*a*(1-t),u,h+2.1*t+lift)
                    for segment in range(2):
                        u0=segment/2; u1=(segment+1)/2
                        z0=.025+.045*math.sin(u0*math.pi); z1=.025+.045*math.sin(u1*math.pi)
                        points=[point(along+u0*.27,t0,z0+.018),point(along+u1*.27,t0,z1+.018),point(along+u1*.27,t1,z1),point(along+u0*.27,t1,z0)]
                        if (front and side>0) or (not front and side<0): points.reverse()
                        poly(points,mat)
    box(0,0,ridge+.04,.20,run*2,.16,roof)
    # Recessed-looking framed windows on all elevations, shutters, sills.
    for side in [-1,1]:
        for z in [1.7,4.35]:
            for xx in [-w*.29,w*.29]:
                yy=side*(d/2+.035)
                for dx in [-.70,.70]: box(xx+dx,yy,z,.10,.20,1.5,white)
                for dz in [-.70,.70]: box(xx,yy,z+dz,1.5,.20,.10,white)
                box(xx,yy-side*.14,z,1.34,.025,1.34,glass)
                box(xx,yy-side*.09,z,.045,.04,1.3,white)
                box(xx,yy-side*.09,z,1.26,.04,.045,white)
                box(xx,yy,z-.8,1.66,.4,.10,stone)
                for dx in [-.96,.96]:
                    box(xx+dx,yy,z,.38,.10,1.4,shutter)
                    for slat in range(9):
                        box(xx+dx,yy+side*.065,z-.58+slat*.145,.32,.055,.035,white if random.random()<.03 else shutter)
            for yy in [-d*.27,d*.27]:
                xx=side*(w/2+.04)
                for dy in [-.70,.70]: box(xx,yy+dy,z,.20,.10,1.5,white)
                for dz in [-.70,.70]: box(xx,yy,z+dz,.20,1.5,.10,white)
                box(xx-side*.14,yy,z,.025,1.34,1.34,glass)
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
    # Downpipes, roof gutters, and believable window recess shadows.
    for xx in [-a,a]:
        box(xx,0,h-.05,.12,b*2,.12,dark)
        cylinder(xx,-d/2+.2,h/2,.045,h,white,8)
    for xx in [-1.65,1.65]:
        box(xx,-10.7,.65,.24,.32,1.3,stone)
    # Sparse garden gravel and grass at the base of the wall.
    for k in range(8):
        tx=random.uniform(-8,8); ty=random.choice([-10.2,9.9])
        if abs(tx)<1.6: continue
        crown(tx,ty,.30,.32,.28,.34,random.choice(leaves))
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
        for k in range(int(length/1.5)):
            box(-length/2+k*1.5,side*4.25,.223,.013,1.45,.004,soil)
        # Flush storm drains alongside the curb.
        for xx in range(-int(length/2)+8,int(length/2),24):
            box(xx,side*3.35,.058,.72,.36,.016,dark)
            for k in range(8): box(xx-.31+k*.088,side*3.35,.071,.025,.34,.008,stone)
    transform=previous

def car(x,y,angle=0):
    global transform
    previous=transform
    transform=Matrix.Translation((x,y,0)) @ Matrix.Rotation(angle,4,'Z')
    paint=random.choice(carpaint)
    # Sculpted sedan body: rounded shoulders, sloping bonnet and glass cabin.
    sections=[(-2.15,.73,.62),(-1.95,.86,.78),(-1.25,.90,.87),(-.5,.89,.91),(.9,.88,.90),(1.7,.85,.77),(2.05,.72,.65)]
    rings=[]
    for yy,ww,zz in sections:
        rings.append([(-ww*.9,yy,.34),(-ww,yy,.52),(-ww*.97,yy,zz-.07),(-ww*.78,yy,zz),
                      (ww*.78,yy,zz),(ww*.97,yy,zz-.07),(ww,yy,.52),(ww*.9,yy,.34)])
    poly(list(reversed(rings[0])),paint); poly(rings[-1],paint)
    for left,right in zip(rings,rings[1:]):
        for i in range(8):
            j=(i+1)%8; poly([left[j],right[j],right[i],left[i]],paint)
    # Windshield and rear glass follow the roof rather than a rectangular box.
    poly([(-.74,-1.12,.87),(.74,-1.12,.87),(.63,-.46,1.43),(-.63,-.46,1.43)],glass)
    poly([(-.63,.85,1.43),(.63,.85,1.43),(.74,1.48,.85),(-.74,1.48,.85)],glass)
    box(0,.19,1.45,1.3,1.36,.075,paint)
    for side in [-1,1]:
        window=[Vector(p) for p in [(side*.76,-1.08,.89),(side*.65,-.45,1.4),(side*.65,.82,1.4),(side*.76,1.42,.88)]]
        if side>0: window.reverse()
        center=sum(window,Vector())/4
        inset=[center+(p-center)*.92+Vector((side*.002,0,0)) for p in window]
        poly(inset,glass)
        for i in range(4):
            j=(i+1)%4; poly([window[i],window[j],inset[j],inset[i]],paint)
        pillar=[(side*.756,.10,.91),(side*.655,.10,1.38),(side*.655,.18,1.38),(side*.756,.18,.91)]
        poly(pillar if side<0 else list(reversed(pillar)),dark)
        box(side*.85,-.57,1.02,.19,.27,.10,paint)
        for yy in [-.1,.88]: box(side*.88,yy,.85,.025,.16,.025,white)
        for yy in [-1.32,1.32]:
            # Closed tire shoulders and planar sidewalls, wound outward on both sides.
            # Separate alloy faces prevent the old open-hoop appearance.
            def wheel_point(x,r,a):
                return (side*x,yy+math.cos(a)*r,.39+math.sin(a)*r)
            def wheel_face(points):
                poly(points if side>0 else list(reversed(points)),dark)
            for i in range(16):
                a=i*math.tau/16; b=(i+1)*math.tau/16
                wheel_face([wheel_point(.79,.34,b),wheel_point(.95,.34,b),wheel_point(.95,.34,a),wheel_point(.79,.34,a)])
                wheel_face([wheel_point(.95,.34,b),wheel_point(.98,.29,b),wheel_point(.98,.29,a),wheel_point(.95,.34,a)])
                wheel_face([wheel_point(.98,0,0),wheel_point(.98,.29,a),wheel_point(.98,.29,b)])
                rim=[wheel_point(.984,0,0),wheel_point(.984,.225,a),wheel_point(.984,.225,b)]
                poly(rim if side>0 else list(reversed(rim)),white)
            for i in range(5):
                a=i*math.tau/5; b=a+.85
                wheel_face([wheel_point(.987,.065,a+.42),wheel_point(.987,.19,a),wheel_point(.987,.19,b)])
    for xx in [-.51,.51]:
        box(xx,-2.153,.54,.34,.018,.13,white)
        box(xx,2.057,.56,.34,.018,.13,tiles[0])
    box(0,-2.16,.425,.98,.03,.10,dark)
    box(0,-2.18,.54,.34,.02,.085,white)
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

# Distant terrain stays flat near the Site, then rises into a low rural ridge.
# This removes the visible edge of the 280m neighborhood without a sky image.
def terrain_height(x,y):
    distance=max(abs(x),abs(y))
    rise=max(0,min(1,(distance-220)/600))
    return -.16+rise*(12+6*math.sin(x*.007)+5*math.cos(y*.009)+3*math.sin((x+y)*.014))
for ix in range(32):
    for iy in range(32):
        x=-1200+ix*75; y=-1200+iy*75
        poly([(xx,yy,terrain_height(xx,yy)) for xx,yy in [(x,y),(x+75,y),(x+75,y+75),(x,y+75)]],grass)
# Small distant trees use closed crowns, avoiding sparse floating card clusters.
for i in range(64):
    a=i*math.tau/64; radius=random.uniform(170,260)
    x=math.cos(a)*radius; y=math.sin(a)*radius
    base=terrain_height(x,y); height=random.uniform(4,8)
    cylinder(x,y,base+height*.3,.17,height*.6,bark,6)
    crown(x,y,base+height*.78,height*.32,height*.31,height*.36,distant_leaves)

mesh=bpy.data.meshes.new('subron authored neighborhood')
mesh.from_pydata(vertices,[],faces)
mesh.materials.clear()
for m in materials: mesh.materials.append(m)
mesh.update()
obj=bpy.data.objects.new('subron',mesh)
scene.collection.objects.link(obj)
for p,slot in zip(mesh.polygons,slots): p.material_index=slot
uv_layer=mesh.uv_layers.new(name='Measured surface UV')
for polygon,uvs in zip(mesh.polygons,face_uvs):
    for loop,uv in zip(polygon.loop_indices,uvs): uv_layer.data[loop].uv=uv
mesh.calc_loop_triangles()

# SH3DZ002 wraps compressed SH3DSUR2 textures, PBR material groups and xyz/normal/UV vertices.
# Convert right-handed Blender metres to right-handed Java coordinates in cm.
groups={}
for tri in mesh.loop_triangles:
    group=groups.setdefault(tri.material_index,[])
    n=tri.normal
    for vi,li in zip(tri.vertices,tri.loops):
        p=mesh.vertices[vi].co
        uv=uv_layer.data[li].uv
        group.extend([p.x*100,p.z*100,-p.y*100,n.x,n.z,-n.y,uv.x,1-uv.y])
with (OUT/'subron.mesh').open('wb') as f:
    f.write(b'SH3DSUR2'); f.write(struct.pack('<I',len(texture_paths)))
    for path in texture_paths:
        data=(OUT/path).read_bytes(); f.write(struct.pack('<I',len(data))); f.write(data)
    f.write(struct.pack('<I',len(groups)))
    for slot,data in sorted(groups.items()):
        mat=materials[slot]; info=material_info[mat.name]
        name=mat.name.encode('utf-8'); f.write(struct.pack('<I',len(name))); f.write(name)
        f.write(struct.pack('<5fiiII',*mat.diffuse_color[:3],info['roughness'],info['metallic'],info['diffuse'],info['normal'],int(info['two_sided']),len(data)//24))
        f.write(struct.pack('<%sf'%len(data),*data))
raw=(OUT/'subron.mesh').read_bytes()
(OUT/'subron.mesh').write_bytes(b'SH3DZ002'+zlib.compress(raw,6))
(OUT/'asset-stats.json').write_text(json.dumps(dict(triangles=len(mesh.loop_triangles),materials=len(groups),textures=len(texture_paths),runtime_bytes=(OUT/'subron.mesh').stat().st_size,decoded_bytes=len(raw)),indent=2)+'\n')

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
scene.view_settings.exposure=-2.0
bpy.ops.file.pack_all()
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
