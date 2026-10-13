"""Explicit portable West ground and shared near-forest candidate; scratch only."""
from pathlib import Path
import argparse
import copy
import hashlib
import json
import math
import random
import numpy as np

HERE=Path(__file__).resolve().parent
ROOT=next(p for p in [HERE,*HERE.parents] if (p/'rust/assets/design-demo').is_dir())
ASSETS=ROOT/'rust/assets/design-demo';FEATURE=ROOT/'.scratch/design-demo-parity'
parser=argparse.ArgumentParser(description=__doc__)
parser.add_argument('--output',type=Path)
parser.add_argument('--adopt-production',action='store_true')
args=parser.parse_args()
if args.adopt_production and args.output is not None:
    parser.error('Explicit adoption chooses production models; do not combine with --output')
OUT=(ASSETS/'models' if args.adopt_production else args.output or FEATURE/'west-forest-source18/models').resolve()
if not args.adopt_production and FEATURE.resolve() not in OUT.parents:
    raise ValueError('Default output is feature scratch; production requires explicit adoption')
pin_path=HERE/'west-forest-authoring-inputs-source18.json'
if not pin_path.exists():pin_path=ASSETS/'provenance/west-forest-authoring-inputs-source18.json'
pin_bytes=pin_path.read_bytes();pins=json.loads(pin_bytes)
# Entire dependency preflight runs before computing or writing any output.
for record in pins['files']:
    data=(ASSETS/record['path']).read_bytes()
    assert len(data)==record['bytes'] and hashlib.sha256(data).hexdigest()==record['sha256'], record['path']
for item in pins['calibration_cameras']:
    c=item['camera'];values=[*c['position_cm'],*c['forward'],*c['up'],*c['projection_offset'],c['horizontal_field_of_view_degrees']]
    assert np.isfinite(values).all() and len(c['projection_offset'])==2
    assert 0<c['horizontal_field_of_view_degrees']<179
    assert abs(np.linalg.norm(c['forward'])-1)<1e-5 and abs(np.linalg.norm(c['up'])-1)<1e-5
    assert abs(np.dot(c['forward'],c['up']))<1e-5
KEY='reference_west_forest_ground'
plan_path=ASSETS/'landscape-plan-source17.json'
plan=json.loads(plan_path.read_text())
old=plan['surroundings_vegetation_instances']
assert len(old)==151
assert len(plan['model_instances'])==5 and len(plan['hedge_instances'])==14
assert hashlib.sha256(json.dumps({k:plan[k] for k in ['surroundings_vegetation_instances','hedge_instances','model_instances']},
    sort_keys=True,separators=(',',':')).encode()).hexdigest()==pins['baseline_records_sha256']

def read_obj(path):
    v=[];f=[]
    for line in path.read_text().splitlines():
        if line.startswith('v '):v.append([float(x) for x in line.split()[1:]])
        if line.startswith('f '):f.append([int(q.split('/')[0])-1 for q in line.split()[1:]])
    return np.array(v),np.array(f)

north_path=ASSETS/'models/reference_north_forest_ground.obj'
nv,nf=read_obj(north_path)
nm=next(m for m in plan['model_instances'] if m['id']=='reference_north_forest_ground')
assert nm['angle_radians']==0 and nm['source_up']=='Y' and nm['source_units']=='metres'
assert np.allclose((nv.max(0)-nv.min(0))[[0,2,1]]*100,
                   [nm['home_dimensions_cm'][k] for k in ['width','depth','height']],atol=1e-3)
nx,ny=nm['home_position_xy_cm'];nb=nm['home_elevation_cm']
north=np.column_stack([nv[:,0]*100+nx,nv[:,2]*100+ny,nv[:,1]*100+nb])
# Convert source winding back to physical plan handedness for surface lookup.
nt=north[nf[:,[0,2,1]]]
nc=np.cross(nt[:,1]-nt[:,0],nt[:,2]-nt[:,0])
nt=nt[nc[:,2]>1e-8]

def north_height(x,y):
    q=np.array([x,y]);a=nt[:,0,:2];u=nt[:,1,:2]-a;v=nt[:,2,:2]-a;d=q-a
    den=u[:,0]*v[:,1]-u[:,1]*v[:,0]
    s=(d[:,0]*v[:,1]-d[:,1]*v[:,0])/den
    t=(u[:,0]*d[:,1]-u[:,1]*d[:,0])/den
    ids=np.where((s>=-1e-7)&(t>=-1e-7)&(s+t<=1+1e-7))[0]
    if not len(ids):raise ValueError(f'No actual North terrain under{x}/{y}')
    i=ids[0];return float((1-s[i]-t[i])*nt[i,0,2]+s[i]*nt[i,1,2]+t[i]*nt[i,2,2])

# Include all existing North seam breakpoints rather than approximating its
# piecewise edge with an unrelated uniform grid.
xs=sorted(set([-4000.,-3750.,-3500.,-3250.,-7.5]+[
    float(x) for x in np.unique(north[:,0]) if -3000.001<=x<=-7.5]+[
    float(x) for x in np.arange(-2800,-199,200)]))
ys=[-250.,-200.,-125.,0.,175.,350.,525.,700.,875.,1050.,1225.,1400.,1575.,1750.]
assert abs(xs[-1]+7.5)<1e-8

def field(x,y):
    # Existing ground does not extendX<-3000:continue that endpoint's grade.
    n=north_height(max(-3000.,x),-250.)
    blend=max(0.,min(1.,-y/250.))
    return n*blend*blend

vertices=np.array([[x,y,field(x,y)] for x in xs for y in ys])
faces=[];nr=len(ys)
for ix in range(len(xs)-1):
    for iy in range(nr-1):
        a=ix*nr+iy;b=a+nr;faces.extend([[a,b,b+1],[a,b+1,a+1]])
top_faces=np.array(faces)
perimeter=([ix*nr for ix in range(len(xs))]+[(len(xs)-1)*nr+iy for iy in range(1,nr)]+
           [ix*nr+nr-1 for ix in range(len(xs)-2,-1,-1)]+[iy for iy in range(nr-2,0,-1)])
offset=len(vertices);bottom=-100.
vertices=np.concatenate([vertices,np.column_stack([vertices[:,:2],np.full(offset,bottom)])])
faces.extend((top_faces[:,[0,2,1]]+offset).tolist())
for a,b in zip(perimeter,perimeter[1:]+perimeter[:1]):
    faces.extend([[a,a+offset,b+offset],[a,b+offset,b]])
faces=np.array(faces)
edges={}
for tri in faces:
    for a,b in zip(tri,np.roll(tri,-1)):
        k=tuple(sorted((int(a),int(b))));edges[k]=edges.get(k,0)+1
assert set(edges.values())=={2}
cross=np.cross(vertices[faces[:,1]]-vertices[faces[:,0]],vertices[faces[:,2]]-vertices[faces[:,0]])
volume=float(np.einsum('ij,ij->i',vertices[faces[:,0]],np.cross(vertices[faces[:,1]],vertices[faces[:,2]])).sum()/6)
assert np.isfinite(vertices).all() and (np.linalg.norm(cross,axis=1)>0).all() and volume>0

def ground_height(x,y):
    if not xs[0]<=x<=xs[-1] or not ys[0]<=y<=ys[-1]:
        raise ValueError('New West root outside actual candidate support')
    ix=min(len(xs)-2,max(0,int(np.searchsorted(xs,x)-1)))
    iy=min(len(ys)-2,max(0,int(np.searchsorted(ys,y)-1)))
    u=(x-xs[ix])/(xs[ix+1]-xs[ix]);v=(y-ys[iy])/(ys[iy+1]-ys[iy])
    a=vertices[ix*nr+iy,2];b=vertices[(ix+1)*nr+iy,2]
    c=vertices[(ix+1)*nr+iy+1,2];d=vertices[ix*nr+iy+1,2]
    return float((1-u)*a+(u-v)*b+v*c if v<=u else (1-v)*a+u*c+(v-u)*d)

lo,hi=vertices.min(0),vertices.max(0);center=(lo[:2]+hi[:2])/2
source=np.column_stack([(vertices[:,0]-center[0])/100,(vertices[:,2]-bottom)/100,
                        (vertices[:,1]-center[1])/100])
out_faces=faces[:,[0,2,1]];lines=[f'mtllib {KEY}.mtl',f'o {KEY}']
lines += ['v '+' '.join(f'{x:.9g}' for x in p) for p in source]
uv,normals=[],[]
for f,physical in zip(out_faces,faces):
    p=source[f];n=np.cross(p[1]-p[0],p[2]-p[0]);n/=np.linalg.norm(n)
    normals.append('vn '+' '.join(f'{x:.9g}' for x in n))
    p=vertices[f];major=int(np.argmax(abs(np.cross(p[1]-p[0],p[2]-p[0]))))
    axes={0:(1,2),1:(0,2),2:(0,1)}[major]
    uv += ['vt '+' '.join(f'{q[a]/200:.9g}' for a in axes) for q in p]
lines += uv+normals+['usemtl reference_bank_ground']
for i,f in enumerate(out_faces):
    lines.append('f '+' '.join(f'{vi+1}/{i*3+j+1}/{i+1}' for j,vi in enumerate(f)))
obj=('\n'.join(lines)+'\n').encode('ascii')
mtl=(ASSETS/'models/reference_north_forest_ground.mtl').read_bytes()
input_path=ASSETS/'provenance/exterior-finish-authoring-inputs-source17.json'
inputs=json.loads(input_path.read_text());maps=[]
for r in inputs['maps']:
    if 'leafy_grass/' not in r['url']:continue
    name='leafy_grass-'+r['role']+Path(r['file']).suffix
    if r['role']=='nor_gl':name='leafy_grass-nor_gl.png'
    data=(ASSETS/'models/textures'/name).read_bytes()
    assert len(data)==r['bytes'] and hashlib.sha256(data).hexdigest()==r['sha256']
    maps.append((name,data,r))
assert len(maps)==4
assert all(('textures/'+name).encode() in mtl for name,_,_ in maps)

TREE_HEIGHT=456.403748
bbox=pins['cooked_bbox_contract']
assert bbox['resource_key']=='broadleaf-tree-small-02' and bbox['full_max_cm'][2]==TREE_HEIGHT
tree_manifest=json.loads((ASSETS/'vegetation/manifest.json').read_text())
native_mesh=next(m for m in tree_manifest['meshes'].values() if m['file']=='tree_small_02_native.obj')
assert native_mesh['triangles']==495064 and tree_manifest['units']=='centimetres' and tree_manifest['up_axis']=='Z'
source_box=native_mesh['bounds_model_units']
reflected_min=[source_box['min'][0],-source_box['max'][1],source_box['min'][2]]
reflected_max=[source_box['max'][0],-source_box['min'][1],source_box['max'][2]]
assert np.allclose(reflected_min,bbox['full_min_cm'],atol=1e-3)
assert np.allclose(reflected_max,bbox['full_max_cm'],atol=1e-3)
LOCAL_CROWN=np.array([[x,y,z] for x in [bbox['full_min_cm'][0],bbox['full_max_cm'][0]]
                    for y in [bbox['full_min_cm'][1],bbox['full_max_cm'][1]]
                    for z in [bbox['canopy_min_z_cm'],TREE_HEIGHT]])
def crown_points(t):
    a=t['yaw_radians'];rot=np.array([[math.cos(a),-math.sin(a),0],
                                   [math.sin(a),math.cos(a),0],[0,0,1]])
    return LOCAL_CROWN*t['scale']@rot.T+np.array(t['position_cm'])

rng=random.Random(0x5044463138);added=[];root_contacts=[]
zones=[('west-bbq',12,[-1800,-500],[-160,570],[460,720]),
       ('west-dining',14,[-2000,-500],[650,1690],[520,780]),
       ('west-middle',4,[-2900,-2100],[100,1450],[660,850]),
       ('west-upper',8,[-2000,-1100],[-200,650],[1100,1600]),
       ('north-upper',2,[-2400,700],[-1900,-650],[900,1350])]
for zone,count,xb,yb,hb in zones:
    selected=[];attempts=0
    while len(selected)<count:
        attempts+=1
        if attempts>20000:raise ValueError('Bounded forest selection exhausted')
        x,y=rng.uniform(*xb),rng.uniform(*yb);height=rng.uniform(*hb)
        if any((x-p[0])**2+(y-p[1])**2<240**2 for p in selected):continue
        z=north_height(x,y) if zone=='north-upper' else ground_height(x,y)
        t=dict(id=f'design-demo-landscape18-{zone}-{len(selected)}',resource_key='broadleaf-tree-small-02',
               position_cm=[x,y,z],yaw_radians=rng.uniform(-math.pi,math.pi),scale=height/TREE_HEIGHT)
        crown=crown_points(t)
        if zone=='north-upper':
            if crown[:,1].max()>-30:continue
        elif crown[:,0].max()>-30:continue
        selected.append([x,y]);added.append(t)
        contact=north_height(x,y) if zone=='north-upper' else ground_height(x,y)
        root_contacts.append(dict(id=t['id'],support='existing North actual triangles' if zone=='north-upper'
                                  else 'new West actual triangles',root_contact_error_cm=abs(z-contact),
                                  canopy_min_cm=crown.min(0).tolist(),canopy_max_cm=crown.max(0).tolist()))
assert len(added)==40 and max(r['root_contact_error_cm'] for r in root_contacts)<1e-8
seam_errors=[abs(ground_height(float(x),-250)-north_height(float(x),-250))
             for x in np.linspace(-3000,-7.5,400)]
assert max(seam_errors)<1e-4

def projected_bbox(t,c):
    p=crown_points(t)-np.array(c['position_cm']);forward=np.array(c['forward']);up=np.array(c['up'])
    right=np.cross(up,forward);depth=p@forward
    if depth.min()<=0:return None
    k=1/(2*math.tan(math.radians(c['horizontal_field_of_view_degrees']/2)))
    sx,sy=c.get('projection_offset',[0,0]);u=.5+k*(p@right)/depth-sx/2
    v=.5-(16/9)*k*(p@up)/depth+sy/2
    return [float(u.min()),float(v.min()),float(u.max()),float(v.max())]

def coverage(trees,c,window):
    xx,yy=np.meshgrid(np.linspace(window[0],window[2],160),np.linspace(window[1],window[3],90))
    counts=np.zeros(xx.shape,int);used=[]
    for t in trees:
        b=projected_bbox(t,c)
        if b is None:continue
        mask=(xx>=b[0])&(xx<=b[2])&(yy>=b[1])&(yy<=b[3])
        if mask.any():used.append(dict(id=t['id'],bbox=b));counts+=mask
    return dict(intersecting_canopies=len(used),box_coverage_upper_bound=float((counts>0).mean()),
                mean_box_overlap=float(counts.mean()),canopies=used)

comparisons=[]
for item in pins['calibration_cameras']:
    c=item['camera'];page=item['page'];window=item['window'];note=item['note']
    comparisons.append(dict(page=page,camera=c,source_camera_json_sha256=item['source_camera_json_sha256'],window_normalized=window,note=note,
                            source17=coverage(old,c,window),candidate=coverage(old+added,c,window)))

report=dict(status=('Scoped production forest candidate; native appearance and timing pending' if args.adopt_production
                    else 'Scratch shared-world ground/forest proposal; adoption/native timing pending'),
 coordinates='Planworld cm XEast YSouth ZUp; actual root position',
 ground_model=dict(id=KEY,model=KEY+'.obj',role='west-forest-ground',plan_visible=False,
                   home_position_xy_cm=center.tolist(),home_elevation_cm=bottom,
                   home_dimensions_cm=(hi-lo).tolist(),angle_radians=0,source_up='Y',source_units='metres',
                   physical_bounds_cm=[lo.tolist(),hi.tolist()],triangles=len(faces),closed=True,
                   source_signed_volume_m3=volume/1e6,physical_uv_tile_cm=200,
                   obj_sha256=hashlib.sha256(obj).hexdigest(),mtl_sha256=hashlib.sha256(mtl).hexdigest()),
 north_connection=dict(boundary_y_cm=-250,x_cm=[-3000,-7.5],maximum_seam_error_cm=max(seam_errors),
                       actual_existing_north_obj_sha256=hashlib.sha256(north_path.read_bytes()).hexdigest(),
                       caveat='X[-4000,-3000] extends the existing endpoint grade; no existing North mesh there'),
 ground_grade=dict(site_adjoining_z_cm=0,site_adjacent_x_cm=-7.5,flat_zone_y_cm=[0,1750],
                   transition_y_cm=[-250,0],bottom_z_cm=bottom,
                   printed_site_polygon_changed=False,existing_home_furniture_changed=False),
 source17_plan_sha256=hashlib.sha256(plan_path.read_bytes()).hexdigest(),
 maps=[r for _,_,r in maps],preserved_source17_tree_count=151,new_west_trees=38,new_north_trees=2,
 new_total_tree_count=191,resource_key='broadleaf-tree-small-02',shared_fallback_mesh_triangles=495064,
 instance_weighted_fallback_triangle_count=191*495064,zones=zones,root_contacts=root_contacts,
 new_surroundings_vegetation_instances=added,projected_comparisons=comparisons,
 limits=['Coverage uses actual cooked canopy bounding boxes, not rendered alpha-leaf silhouettes; it is an optimistic bound, not parity proof.',
         'Reference31 rear roof-edge and island residuals remain; preserve actual savedcamera for isolated architecture comparison.',
         'The new West/North nearlayer does not solve the separate South reservoir farbank crown/species mismatch visible in39.',
         '191shared instances exceed151Source17budget; alpha ray cost/navigation timing require explicit review.',
         'Existing11Westroots0 formerly sat2cm above native padZ-2; new portable ground supports their0 roots exactly.',
         ('Explicit adoption installs only this candidate and its derived plan; the default fixture retains Source17 forest.'
          if args.adopt_production else 'No production/Home/fixture/Cargo/native/GPU change.')])
derived=copy.deepcopy(plan)
new_model=dict(id=KEY,model=str(ASSETS/'models'/f'{KEY}.obj'),relative_model=KEY+'.obj',
    triangles=len(faces),position_plan_cm=[*center.tolist(),bottom],dimensions_cm=(hi-lo).tolist(),
    home_position_xy_cm=center.tolist(),home_elevation_cm=bottom,
    home_dimensions_cm=dict(zip(['width','depth','height'],(hi-lo).tolist())),
    angle_radians=0,source_up='Y',source_units='metres',sha256=hashlib.sha256(obj).hexdigest(),
    material='reference_bank_ground',plan_visible=False,role='west-forest-ground')
derived['model_instances'].append(new_model)
derived['surroundings_vegetation_instances'].extend(copy.deepcopy(added))
derived['status']='Source18B held forest comparison; Source18A retains151baseline trees'
derived['forest18_authoring']=dict(seed='0x5044463138',source17_plan_sha256=report['source17_plan_sha256'],
    preflight_contract_sha256=hashlib.sha256(pin_bytes).hexdigest(),preserved_models=5,preserved_hedges=14,
    preserved_trees=151,added_west_trees=38,added_north_trees=2,total_trees=191,
    maximum_root_error_cm=max(r['root_contact_error_cm'] for r in root_contacts),
    maximum_north_join_error_cm=max(seam_errors),limits=report['limits'])
derived['budgets']['total_broadleaf_instances']=191
derived['budgets']['new_forest_instances']=180
assert derived['model_instances'][:5]==plan['model_instances']
assert derived['hedge_instances']==plan['hedge_instances']
assert derived['surroundings_vegetation_instances'][:151]==old
assert len({t['id'] for t in derived['surroundings_vegetation_instances']})==191
OUT.mkdir(parents=True,exist_ok=True)
if not args.adopt_production:(OUT/'textures').mkdir(exist_ok=True)
(OUT/(KEY+'.obj')).write_bytes(obj);(OUT/(KEY+'.mtl')).write_bytes(mtl)
if not args.adopt_production:
    for name,data,_ in maps:(OUT/'textures'/name).write_bytes(data)
metadata=ASSETS/'landscape-plan-source18.json' if args.adopt_production else OUT.parent/'landscape-plan-source18.json'
metadata.write_text(json.dumps(derived,indent=2)+'\n')
qa=ASSETS/'provenance/west-forest-source18.json' if args.adopt_production else OUT.parent/'west-forest-proposal-source18.json'
qa.parent.mkdir(parents=True,exist_ok=True);qa.write_text(json.dumps(report,indent=2)+'\n')
if args.adopt_production:(qa.parent/'west-forest-authoring-inputs-source18.json').write_bytes(pin_bytes)
print(json.dumps(dict(output=str(OUT),triangles=len(faces),new_trees=len(added),total=191,
                     north_seam_cm=max(seam_errors),coverage=[dict(page=c['page'],band=c['note'],
                         old=c['source17']['box_coverage_upper_bound'],new=c['candidate']['box_coverage_upper_bound'])
                         for c in comparisons]),indent=2))
