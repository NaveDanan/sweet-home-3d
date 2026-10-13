"""Original reconstructed solid courtyard roof. All output stays in feature scratch."""
from pathlib import Path
import argparse
import hashlib
import json
import math
import numpy as np
from reference_closed_mesh import closed_box

HERE = Path(__file__).resolve().parent
ROOT = next(p for p in [HERE, *HERE.parents] if (p / 'rust/assets/design-demo').is_dir())
FEATURE = ROOT / '.scratch/design-demo-parity'
ASSETS = ROOT / 'rust/assets/design-demo'
parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument('--output', type=Path)
parser.add_argument('--adopt-production', action='store_true')
args = parser.parse_args()
if args.adopt_production and args.output is not None:
    parser.error('Explicit adoption chooses production models; do not combine with --output')
OUT = (ASSETS/'models' if args.adopt_production else args.output or FEATURE/'canopy-source18/models').resolve()
if not args.adopt_production and FEATURE.resolve() not in OUT.parents:
    raise ValueError('Default output stays in feature scratch; production requires explicit adoption')
def provenance_file(name):
    local = HERE/name
    return local if local.exists() else ASSETS/'provenance'/name

KEY = 'reference_courtyard_canopy'
W, D, BASE, TOP = 619.9, 360.0, 300.8, 330.0
UNDER = 302.22256
parts = []


def convex_box(*args, **kwargs):
    parts.append(closed_box(*args, **kwargs))


# The physical cap spans every board gap. These are separate closed volumes,
# not a textured plane or an engine visibility workaround.
convex_box('continuous_weather_deck', [0,0,328.5,W,D,TOP], 'blackened_steel')
convex_box('east_visible_fascia', [W-2,0,304,W,D,TOP], 'blackened_steel', .15)
convex_box('south_fascia', [0,D-2,304,W,D,TOP], 'blackened_steel', .15)
convex_box('north_boundary_subframe', [0,0,BASE,W,2,TOP], 'blackened_steel', .15)
convex_box('west_end_subframe', [0,0,BASE,2,D,TOP], 'blackened_steel', .15)
for i, x in enumerate([155,310,465]):
    convex_box(f'internal_crossbeam_{i}', [x-3,2,UNDER+4.5,x+3,D-2,328.5],
               'blackened_steel', .15)
# 41 real planks with 4mm open shadow joints, all along Home/plan X.
for i in range(41):
    y = 8.0 + i * 8.4
    convex_box(f'x_running_timber_board_{i:02}', [7.6,y,UNDER,W-2,y+8,UNDER+4.5],
               'walnut_veneer', .20)

# Material and map preflight precedes all output writes. Preserve original
# bytes and the primary source physical scale.
source_mtl = ASSETS / 'models/timber_canopy.mtl'
source_obj = ASSETS / 'models/timber_canopy.obj'
mtl = source_mtl.read_bytes()
names = ['wood-base.png', 'wood-normal.png', 'wood-roughness.png']
credits = json.loads((ASSETS / 'sources.json').read_text(encoding='utf-8'))
input_bytes = provenance_file('canopy-material-inputs-source18.json').read_bytes()
inputs = json.loads(input_bytes)
vendor_bytes = provenance_file('european-walnut-info-source18.json').read_bytes()
assert hashlib.sha256(vendor_bytes).hexdigest() == inputs['primary_response_sha256']
for r in inputs['files']:
    data = (ASSETS/'models'/r['relative_path']).read_bytes()
    assert len(data) == r['size_bytes'] and hashlib.sha256(data).hexdigest() == r['sha256'], r['relative_path']
vendor = json.loads(vendor_bytes)
TILE_CM = float(vendor['dimensions'][0]) / 10
assert math.isfinite(TILE_CM) and TILE_CM == 100 and vendor['dimensions'] == [1000,1000]
copied = []
for name in names:
    data = (ASSETS / 'models/textures' / name).read_bytes()
    credit = next(r for r in credits if r['file'].replace('\\','/') == 'models/textures/' + name)
    digest = hashlib.sha256(data).hexdigest()
    assert digest == credit['sha256'], name
    copied.append((name, data, dict(**credit, copied_bytes_unchanged=True)))

vertices, records, part_checks = [], [], []
for part in parts:
    offset = len(vertices)
    vertices.extend(part['vertices'])
    for face in part['faces']:
        records.append(dict(indices=(face + offset).tolist(), material=part['material']))
    part_checks.append(dict(name=part['name'], bounds_cm=[part['vertices'].min(0).tolist(),
                      part['vertices'].max(0).tolist()], triangles=len(part['faces']),
                      signed_volume_cm3=part['signed_volume_cm3'], closed=True,
                      bevel_cm=part['bevel_cm']))
world = np.asarray(vertices)
source = np.column_stack(((world[:,0]-W/2)/100, (world[:,2]-BASE)/100,
                          (world[:,1]-D/2)/100))
source[abs(source)<1e-12] = 0
assert np.allclose(source.min(0), [-W/200,0,-D/200])
assert np.allclose(source.max(0), [W/200,(TOP-BASE)/100,D/200])
lines = ['# Reconstructed courtyard solid canopy; dimensions are inferred except plan footprint.',
         f'mtllib {KEY}.mtl', f'o {KEY}']
lines += ['v ' + ' '.join(f'{x:.9g}' for x in p) for p in source]
uv, normals = [], []
for record in records:
    # X,Y,Z plan -> X,Z,Y OBJ reverses handedness.
    record['indices'] = [record['indices'][0],record['indices'][2],record['indices'][1]]
    p = source[record['indices']]
    n = np.cross(p[1]-p[0],p[2]-p[0]); n /= np.linalg.norm(n)
    normals.append('vn ' + ' '.join(f'{x:.9g}' for x in n))
    wp = world[record['indices']]
    wn = np.cross(wp[1]-wp[0],wp[2]-wp[0]); major = int(np.argmax(abs(wn)))
    # Raw wood grain runs along texture U: keep U along physical X on the
    # wide plank faces and sides. The primary asset is one metre wide.
    axes = {0:(1,2),1:(0,2),2:(0,1)}[major]
    uv.extend('vt ' + ' '.join(f'{p[a]/TILE_CM:.9g}' for a in axes) for p in wp)
lines += uv + normals
active = None
for i, record in sorted(enumerate(records), key=lambda item:(item[1]['material'],item[0])):
    if active != record['material']:
        active = record['material']; lines.append('usemtl ' + active)
    lines.append('f ' + ' '.join(f'{vi+1}/{i*3+j+1}/{i+1}' for j,vi in enumerate(record['indices'])))
obj = ('\n'.join(lines)+'\n').encode('ascii')
source_volume = sum(float(np.dot(source[r['indices'][0]], np.cross(source[r['indices'][1]],
                           source[r['indices'][2]])))/6 for r in records)
assert source_volume > 0
report = dict(status='Scratch geometry/portable import candidate; actual native comparison pending',
 model=KEY+'.obj', home_dimensions_cm=[W,D,TOP-BASE], home_xy_cm=[W/2,D/2],
 home_elevation_cm=BASE, home_angle_radians=0, role='slatted-timber-canopy',
 source_units='metres', source_up='Y', source_plan_mapping='OBJ[X,Z,Y] -> plan[X,Y,Z]; angle0',
 source_bounds=[source.min(0).tolist(),source.max(0).tolist()], actual_world_bounds_cm=[[0,0,BASE],[W,D,TOP]],
 triangles=len(records), closed_parts=len(parts), material_sections=2,
 canopy_direction='Long plank axisplanX/West-East', timber_underside_cm=UNDER,
 timber_top_cm=UNDER+4.5, physical_board_width_cm=8, physical_shadow_gap_cm=.4,
 fascia_east_bounds_z_cm=[304,TOP], cap_bounds_z_cm=[328.5,TOP], cap_continuous=True,
 cap_covers_all_gaps=True, source_signed_volume_m3=source_volume, part_checks=part_checks,
 north_clearance=dict(structural_wall_center_y_cm=0, structural_wall_thickness_cm=15,
                     structural_wall_top_cm=330, inner_wall_face_y_cm=7.5,
                     first_board_y_cm=8, nominal_finish_front_y_cm=7.9,
                     proposed_finish_top_cm=UNDER-.1, finish_to_board_vertical_gap_cm=.1),
 west_open_band_cm=[220,BASE], wood_physical_uv_tile_cm=TILE_CM,
 primary_physical_tile_source='https://api.polyhaven.com/info/european_walnut_veneer_04',
 source_contract=dict(mtl_sha256=hashlib.sha256(mtl).hexdigest(),
                     original_obj_sha256=hashlib.sha256(source_obj.read_bytes()).hexdigest(),
                     original_mtl_byte_preserved=True, texture_bytes_preserved=True),
 textures=[r for _,_,r in copied], obj_sha256=hashlib.sha256(obj).hexdigest(),
 limits=['Only619.9x360cm footprint is dimensioned; all crosssection, board and joinery sizes are photographic inferences.',
         'Physical UV repeat100cm retains the full primary CC0 tile; photographic timber species/finish remains approximate.',
         'Closed parts touch/overlap at intended construction joints; this is not one boolean-unioned manifold.',
         'Existing blackened steel material values are preserved, not calibrated to reference finish.',
         'No production asset, fixture, Home, Cargo or native GPU change.'])
OUT.mkdir(parents=True,exist_ok=True); (OUT/'textures').mkdir(exist_ok=True)
(OUT/(KEY+'.obj')).write_bytes(obj); (OUT/(KEY+'.mtl')).write_bytes(mtl)
for name,data,_ in copied: (OUT/'textures'/name).write_bytes(data)
qa = ASSETS/'provenance/canopy-geometry-source18.json' if args.adopt_production else OUT.parent/'canopy-geometry-qa-source18.json'
qa.parent.mkdir(parents=True,exist_ok=True)
qa.write_text(json.dumps(report,indent=2)+'\n',encoding='utf-8')
if args.adopt_production:
    (qa.parent/'canopy-material-inputs-source18.json').write_bytes(input_bytes)
    (qa.parent/'european-walnut-info-source18.json').write_bytes(vendor_bytes)
print(json.dumps(dict(output=str(OUT),triangles=len(records),closed_parts=len(parts),
                     dimensions_cm=report['home_dimensions_cm'],mtl_unchanged=True),indent=2))
