"""Original sparse study millwork, portable Y-up metre OBJ. Scratch only."""
from pathlib import Path
import math,json,hashlib,argparse
import numpy as np
HERE=Path(__file__).resolve().parent
ROOT=next((p for p in [HERE,*HERE.parents] if (p/'rust/assets/design-demo').is_dir()),None)
if ROOT is None:raise RuntimeError('Run this helper from the repository')
ASSETS=ROOT/'rust/assets/design-demo';FEATURE=ROOT/'.scratch/design-demo-parity'
parser=argparse.ArgumentParser(description='Rebuild original study millwork offline')
parser.add_argument('--output',type=Path);parser.add_argument('--adopt-production',action='store_true')
args=parser.parse_args()
if args.adopt_production and args.output is not None:parser.error('Adoption selects models directory; do not combine with --output')
OUT=(ASSETS/'models') if args.adopt_production else (args.output or FEATURE/'study-millwork-regeneration/models')
OUT=OUT.resolve()
if not args.adopt_production and FEATURE.resolve() not in OUT.parents:
    raise ValueError('Default output is restricted to feature scratch; explicit adoption is required for production')
W,D,H=356.5,46.6,285.
parts=[]
def box(name,b,material):
    x0,y0,z0,x1,y1,z1=b
    assert x1>x0 and y1>y0 and z1>z0
    p=[[x0,y0,z0],[x1,y0,z0],[x1,y1,z0],[x0,y1,z0],[x0,y0,z1],[x1,y0,z1],[x1,y1,z1],[x0,y1,z1]]
    f=[[0,3,2],[0,2,1],[4,5,6],[4,6,7],[0,1,5],[0,5,4],[1,2,6],[1,6,5],[2,3,7],[2,7,6],[3,0,4],[3,4,7]]
    parts.append(dict(name=name,vertices=p,faces=f,material=material))
def rounded_cheek():
    profile=[];radius=3.9
    for cx,cy,start in [(D-radius,8-radius,0),(radius,8-radius,90),(radius,radius,180),(D-radius,radius,270)]:
        for i in range(9):
            a=math.radians(start+i*90/8);profile.append([cx+radius*math.cos(a),cy+radius*math.sin(a)])
    n=len(profile);p=[[x,y,z] for z in [0,H] for x,y in profile]
    p += [[D/2,4,0],[D/2,4,H]];f=[]
    for i in range(n):
        j=(i+1)%n;f.extend([[i,j,j+n],[i,j+n,i+n],[2*n,j,i],[2*n+1,i+n,j+n]])
    parts.append(dict(name='rounded_north_oak_cheek',vertices=p,faces=f,material='study_oak_veneer'))
rounded_cheek()
box('continuous_oak_back',[44.8,0,0,D,W,H],'study_oak_veneer')
box('south_oak_leaf',[0,308,0,3,W,H],'study_oak_veneer')
box('top_oak_header',[2,8,280,D,308,H],'study_oak_veneer')
box('bottom_oak_plinth',[2,8,0,D,308,5],'study_oak_veneer')
for i,y in enumerate([326,349]):
    box(f'south_leaf_reveal_{i}',[0,y,0,.16,y+.20,H],'study_dark_reveal')
box('marble_middle_back',[43,8,90,44.8,308,169],'study_viola_marble')
box('marble_lower_back',[43,8,5,44.8,308,28],'study_viola_marble')
levels=[28,111,147,190,228]
for i,z in enumerate(levels):
    box(f'bronze_shelf_{i}',[2,8,z-.6,44.8,308,z+.6],'study_bronze')
    box(f'warm_led_{i}',[43.7,9,z-1.4,44.3,307,z-.6],'study_warm_led')
for i,ratio in enumerate([.140,.474,.759]):
    y=8+ratio*300
    box(f'bronze_front_rib_{i}',[1.0,y-.6,28,2.2,y+.6,280],'study_bronze')

v=[];faces=[];part_checks=[]
for part in parts:
    points=np.array(part['vertices'],float);f=np.array(part['faces'],int)
    cross=np.cross(points[f[:,1]]-points[f[:,0]],points[f[:,2]]-points[f[:,0]])
    assert np.isfinite(points).all() and (np.linalg.norm(cross,axis=1)>1e-8).all()
    volume=float(np.sum(np.einsum('ij,ij->i',points[f[:,0]],np.cross(points[f[:,1]],points[f[:,2]])))/6)
    edges={}
    for tri in f:
        for a,b in zip(tri,np.roll(tri,-1)):
            key=tuple(sorted((int(a),int(b))));edges[key]=edges.get(key,0)+1
    assert volume>0 and set(edges.values())=={2},part['name']
    offset=len(v);v.extend(points.tolist())
    faces.extend(dict(indices=[int(i)+offset for i in tri],material=part['material']) for tri in f)
    part_checks.append(dict(name=part['name'],bounds_cm=[points.min(0).tolist(),points.max(0).tolist()],triangles=len(f),closed=True,signed_volume_cm3=volume))
world=np.array(v);source=np.stack([(world[:,1]-W/2)/100,world[:,2]/100,(D/2-world[:,0])/100],axis=1)
lines=['# Original reference study millwork; reconstructed, not source-design CAD.','mtllib study_back_wall.mtl','o study_back_wall']
lines += ['v '+' '.join(f'{value:.9g}' for value in p) for p in source]
uv=[];normals=[];records=[]
for i,face in enumerate(faces):
    # The worldâ†’Yup source transform reverses handedness, so reverse triangle.
    indices=[face['indices'][0],face['indices'][2],face['indices'][1]]
    p=source[indices];normal=np.cross(p[1]-p[0],p[2]-p[0]);normal/=np.linalg.norm(normal)
    assert np.isfinite(normal).all()
    normals.append('vn '+' '.join(f'{x:.9g}' for x in normal))
    wp=world[indices];wn=np.cross(wp[1]-wp[0],wp[2]-wp[0]);major=int(np.argmax(abs(wn)))
    axes={0:(1,2),1:(0,2),2:(1,0)}[major];tile=200 if face['material']=='study_viola_marble' else 150
    uv += ['vt '+' '.join(f'{p[a]/tile:.9g}' for a in axes) for p in wp]
    records.append(dict(indices=indices,material=face['material'],index=i))
lines.extend(uv);lines.extend(normals);active=None
for record in sorted(records,key=lambda r:(r['material'],r['index'])):
    if active!=record['material']:active=record['material'];lines.append('usemtl '+active)
    i=record['index'];lines.append('f '+' '.join(f'{vi+1}/{i*3+j+1}/{i+1}' for j,vi in enumerate(record['indices'])))
# Validate all texture bytes/credits before creating any output file.
credits=json.loads((ASSETS/'generated-sources.json').read_text(encoding='utf-8'))
sources=[];texture_blobs={}
for asset in ['neutral-oak','viola']:
  for role in ['base','normal','roughness']:
    name=f'{asset}-{role}.png';path=ASSETS/'models/textures'/name
    data=path.read_bytes();record=next(r for r in credits if r['file'].replace('\\','/')=='models/textures/'+name)
    if hashlib.sha256(data).hexdigest()!=record['sha256']:
        raise ValueError(f'Changed pinned project map: {name}')
    texture_blobs[name]=data
    sources.append(dict(**record,copied_bytes_unchanged=True,candidate_path='textures/'+name,
        physical_tile_cm=200 if asset=='viola' else 150,tile_status='Authored UV repeat candidate; generated maps have no measured source physical tile'))
OUT.mkdir(parents=True,exist_ok=True)
(OUT/'study_back_wall.obj').write_text('\n'.join(lines)+'\n',encoding='utf-8')
mtl=['newmtl study_oak_veneer','Kd 1 1 1','Ks .5 .5 .5','Ke 0 0 0','d 1','illum 2','Pr .52','Pm 0',
 'map_Kd textures/neutral-oak-base.png','map_Bump textures/neutral-oak-normal.png','map_Pr textures/neutral-oak-roughness.png','',
 'newmtl study_viola_marble','Kd 1 1 1','Ks .5 .5 .5','Ke 0 0 0','d 1','illum 2','Pr .13','Pm 0',
 'map_Kd textures/viola-base.png','map_Bump textures/viola-normal.png','map_Pr textures/viola-roughness.png','',
 'newmtl study_bronze','Kd .16 .11 .065','Ks .5 .5 .5','Ke 0 0 0','d 1','illum 3','Pr .28','Pm .88','',
 'newmtl study_dark_reveal','Kd .018 .017 .015','Ks .5 .5 .5','Ke 0 0 0','d 1','illum 2','Pr .65','Pm 0','',
 'newmtl study_warm_led','Kd .8 .55 .28','Ks .5 .5 .5','Ke 1.4 .75 .35','d 1','illum 2','Pr .65','Pm 0','']
(OUT/'study_back_wall.mtl').write_text('\n'.join(mtl),encoding='utf-8')
textures=OUT/'textures';textures.mkdir(exist_ok=True)
for name,data in texture_blobs.items():(textures/name).write_bytes(data)
source_volume=float(sum(np.dot(source[f['indices'][0]],np.cross(source[f['indices'][2]],source[f['indices'][1]])) for f in faces)/6)
assert source_volume>0
report=dict(status='Scratch original geometry candidate; actual native reference comparison pending',model='study_back_wall.obj',
 source_units='metres',source_up='Y',source_front='+Z; Home+pi/2 places frontWest',
 home_dimensions_cm=[W,D,H],home_local_xy_cm=[866.6,1302.15],home_global_xy_cm=[1220.5,1621.45],
 plan_registered_local_xy_cm=[869.8349,1307.151],placement_inset_note='3.2349cm West / 5.001cm North within plan trace uncertainty; clears actual10cm East/South walls',
 home_angle_radians=math.pi/2,level_id='design-demo-level-third',home_elevation_cm=0,global_base_z_cm=660,
 opening_width_cm=300,north_round_cheek_cm=8,south_oak_leaf_cm=48.5,shelf_heights_cm=levels,
 middle_marble_band_z_cm=[90,169],lower_marble_band_z_cm=[5,28],
 source_bounds=source.min(0).tolist()+source.max(0).tolist(),triangles=len(faces),parts=len(parts),material_sections=5,
 part_checks=part_checks,source_signed_volume_m3=source_volume,
 reference='PDF43 originalphoto plus paired-plan356.5x46.6cm cabinet footprint; height/shelves/ribs/finish/light reconstructed',
 no_media_components=True,textures=sources,
 limits=['Oak/Viola use unchanged existing project reconstructions, not an exact source finish.',
 'Northern blind/sculptural oak feature and high-back lounge chair are separate missing resources.',
 'LED emission values are authored HDR colors, not measured photometric lux. Native GI contribution not yet proven.'])
qa_path=ASSETS/'provenance/study-back-wall-source17.json' if args.adopt_production else OUT.parent/'study-back-wall-qa.json'
qa_path.parent.mkdir(parents=True,exist_ok=True)
qa_path.write_text(json.dumps(report,indent=2)+'\n',encoding='utf-8')
print(json.dumps(dict(output=str(OUT),adopted_production=args.adopt_production,triangles=len(faces),parts=len(parts),sections=5,home_dimensions_cm=[W,D,H]),indent=2))
