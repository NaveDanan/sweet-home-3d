"""Original narrow vertical courtyard wall ribs; feature scratch output only."""
from pathlib import Path
import argparse
import hashlib
import json
import numpy as np
from reference_closed_mesh import closed_box

HERE = Path(__file__).resolve().parent
ROOT = next(p for p in [HERE,*HERE.parents] if (p/'rust/assets/design-demo').is_dir())
FEATURE = ROOT/'.scratch/design-demo-parity'
parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument('--output',type=Path)
parser.add_argument('--adopt-production',action='store_true')
args = parser.parse_args()
if args.adopt_production and args.output is not None:
    parser.error('Explicit adoption chooses production models; do not combine with --output')
ASSETS=ROOT/'rust/assets/design-demo'
OUT=(ASSETS/'models' if args.adopt_production else args.output or FEATURE/'canopy-source18/models').resolve()
if not args.adopt_production and FEATURE.resolve() not in OUT.parents:
    raise ValueError('Default output stays in feature scratch; production requires explicit adoption')
KEY = 'courtyard_north_wall'
W, D, H = 619.9, 2.0, 302.12256
parts = [closed_box('continuous_matte_wall_back',[0,8,0,W,8.6,H],'courtyard_matte_dark')]
pitch = W/52
for i in range(52):
    x0 = i*pitch+.375; x1 = (i+1)*pitch-.375
    parts.append(closed_box(f'vertical_dark_rib_{i:02}',[x0,8.6,0,x1,10,H],
                           'courtyard_matte_dark',.08))
vertices,records,checks = [],[],[]
for part in parts:
    offset = len(vertices); vertices.extend(part['vertices'])
    records += [dict(indices=(f+offset).tolist(),material=part['material']) for f in part['faces']]
    checks.append(dict(name=part['name'],bounds_cm=[part['vertices'].min(0).tolist(),
                       part['vertices'].max(0).tolist()],triangles=len(part['faces']),closed=True,
                       signed_volume_cm3=part['signed_volume_cm3']))
world=np.asarray(vertices)
source=np.column_stack(((world[:,0]-W/2)/100,world[:,2]/100,(world[:,1]-9)/100))
assert np.allclose(source.min(0),[-W/200,0,-D/200])
assert np.allclose(source.max(0),[W/200,H/100,D/200])
lines=['# Original reconstructed courtyard ribs; pitch and finish are photographic inferences.',
       f'mtllib {KEY}.mtl',f'o {KEY}']
lines += ['v '+' '.join(f'{x:.9g}' for x in p) for p in source]
uv,normals=[],[]
for record in records:
    record['indices']=[record['indices'][0],record['indices'][2],record['indices'][1]]
    p=source[record['indices']];n=np.cross(p[1]-p[0],p[2]-p[0]);n/=np.linalg.norm(n)
    assert np.isfinite(n).all()
    normals.append('vn '+' '.join(f'{x:.9g}' for x in n))
    wp=world[record['indices']]
    uv += ['vt '+f'{p[0]/100:.9g} {p[2]/100:.9g}' for p in wp]
lines += uv+normals+['usemtl courtyard_matte_dark']
for i,record in enumerate(records):
    lines.append('f '+' '.join(f'{v+1}/{i*3+j+1}/{i+1}' for j,v in enumerate(record['indices'])))
obj=('\n'.join(lines)+'\n').encode('ascii')
mtl=('newmtl courtyard_matte_dark\nKd .020288563 .020288563 .020288563\n'
     'Ks .5 .5 .5\nKe 0 0 0\nd 1\nillum 2\nPr .82\nPm 0\n').encode('ascii')
volume=sum(float(np.dot(source[r['indices'][0]],np.cross(source[r['indices'][1]],
           source[r['indices'][2]])))/6 for r in records)
assert volume>0
report=dict(status='Scratch physical finish candidate; native appearance pending',model=KEY+'.obj',
 role='courtyard-north-wall',home_dimensions_cm=[W,D,H],home_xy_cm=[W/2,9],
 home_elevation_cm=0,home_angle_radians=0,source_front='+Z; angle0 facesHomeSouth/+Y',
 source_units='metres',source_up='Y',source_bounds=[source.min(0).tolist(),source.max(0).tolist()],
 physical_bounds_cm=[[0,8,0],[W,10,H]],triangles=len(records),closed_parts=len(parts),
 material_sections=1,part_checks=checks,source_signed_volume_m3=volume,
 rib_count=52,rib_pitch_cm=pitch,recess_width_cm=.75,recess_depth_cm=1.4,rib_bevel_cm=.08,
 structural_wall_inner_face_y_cm=7.5,physical_gap_from_wall_cm=.5,
 timber_underside_cm=302.22256,vertical_clearance_cm=.1,
 material=dict(name='courtyard_matte_dark',diffuse_linear=[.020288563]*3,
               corresponding_wall_srgb='0x272727',roughness=.82,metallic=0,opacity=1),
 obj_sha256=hashlib.sha256(obj).hexdigest(),mtl_sha256=hashlib.sha256(mtl).hexdigest(),
 limits=['Vertical pitch/reveal depth are inferred candidates, not printed dimensions.',
         'Matte dark material lacks the reference microplaster bump; this is recorded rather than simulated by a shadow texture.',
         'Keep the actual editable330cm structural North wall; this model is an inner removable finish.',
         'Root owns fixture/catalog/Home adoption; no production, Cargo, native or GPU write.'])
OUT.mkdir(parents=True,exist_ok=True)
(OUT/(KEY+'.obj')).write_bytes(obj);(OUT/(KEY+'.mtl')).write_bytes(mtl)
qa=ASSETS/'provenance/courtyard-wall-geometry-source18.json' if args.adopt_production else OUT.parent/'courtyard-wall-geometry-qa-source18.json'
qa.parent.mkdir(parents=True,exist_ok=True);qa.write_text(json.dumps(report,indent=2)+'\n')
print(json.dumps(dict(output=str(OUT),triangles=len(records),parts=len(parts),
                     dimensions_cm=[W,D,H],wall_gap_cm=.5,wood_clearance_cm=.1),indent=2))
