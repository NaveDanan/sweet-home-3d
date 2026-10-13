"""Rebuild scoped raw exterior finishes offline; scratch output by default.

Terrain vt records are recomputed from world geometry, so repeat runs cannot
compound the200cm conversion. --adopt-production explicitly writes four owned
terrain models, eight pinned maps/provenance and Source17 Finish metadata.
No forest, Home, fixture, native, guard, planter or Room writes are performed.
"""
from pathlib import Path
import argparse,json,hashlib,math,shutil
HERE=Path(__file__).resolve().parent
ROOT=next((p for p in [HERE,*HERE.parents] if (p/'rust/assets/design-demo').is_dir()),None)
if ROOT is None:raise RuntimeError('Run from the repository')
ASSETS=ROOT/'rust/assets/design-demo';FEATURE=ROOT/'.scratch/design-demo-parity'
PROV=HERE/'provenance' if (HERE/'provenance/exterior-finish-authoring-inputs-source17.json').exists() else ASSETS/'provenance'
def sha(data):return hashlib.sha256(data).hexdigest()
def cross(a,b):return [a[1]*b[2]-a[2]*b[1],a[2]*b[0]-a[0]*b[2],a[0]*b[1]-a[1]*b[0]]
def rewrite_model(source,item):
    lines=source.read_text().splitlines()
    geometric=[l for l in lines if l.startswith(('v ','vn ','f ','usemtl '))]
    if sha(('\n'.join(geometric)+'\n').encode())!=item['geometry_sha256']:
        raise ValueError(f'{item["id"]}: changed source geometry; review its new physical UV contract')
    positions=[[float(x) for x in line.split()[1:4]] for line in lines if line.startswith('v ')]
    cx,cy=item['home_xy_cm'];base=item['base_z_cm']
    world=[[p[0]*100+cx,p[2]*100+cy,p[1]*100+base] for p in positions]
    uv={}
    for line in lines:
        if not line.startswith('f '):continue
        corners=[list(map(int,c.split('/'))) for c in line.split()[1:]]
        if len(corners)!=3:raise ValueError('Expected portable triangle geometry')
        points=[world[c[0]-1] for c in corners]
        n=cross([points[1][i]-points[0][i] for i in range(3)],[points[2][i]-points[0][i] for i in range(3)])
        major=max(range(3),key=lambda i:abs(n[i]));axes={0:(1,2),1:(0,2),2:(0,1)}[major]
        for corner,p in zip(corners,points):
            value=[p[axes[0]]/200,p[axes[1]]/200]
            if not all(math.isfinite(v) for v in value):raise ValueError('Nonfinite physical UV')
            if corner[1] in uv and uv[corner[1]]!=value:raise ValueError('Shared incompatible texture corner')
            uv[corner[1]]=value
    output=[];index=0
    for line in lines:
        if line.startswith('vt '):
            index+=1;line='vt '+' '.join(f'{value:.9g}' for value in uv[index])
        output.append(line)
    result='\n'.join(output)+'\n'
    if [l for l in result.splitlines() if l.startswith(('v ','vn ','f ','usemtl '))]!=geometric:
        raise AssertionError('Physical UV regeneration altered geometry')
    return result

def export_finishes(destination,*,adopt_production=False):
    destination=Path(destination).resolve();production=(ASSETS/'models').resolve()
    if adopt_production:
        if destination!=production:raise ValueError('Adoption selects only design-demo models')
    elif FEATURE.resolve() not in destination.parents:raise ValueError('Scratch-only output requires explicit adoption for production')
    inputs=json.loads((PROV/'exterior-finish-authoring-inputs-source17.json').read_text())
    # Validate all required inputs and compute all outputs before the first write.
    maps=[]
    for record in inputs['maps']:
        name=Path(record['candidate_path']).name
        candidates=[ASSETS/'models/textures'/name,HERE/'raw_maps'/name]
        source=next((p for p in candidates if p.exists() and sha(p.read_bytes())==record['sha256']),None)
        if source is None:raise ValueError(f'Missing or changed pinned raw map: {name}')
        data=source.read_bytes()
        if len(data)!=record['bytes'] or hashlib.md5(data).hexdigest()!=record['md5']:
            raise ValueError(f'Primary map size/MD5 mismatch: {name}')
        maps.append((name,data))
    models=[(item,rewrite_model(ASSETS/'models'/(item['id']+'.obj'),item)) for item in inputs['models']]
    finish=json.loads((PROV/'terrace-finish-authoring-source17.json').read_text())
    provenance_names=['exterior-finish-authoring-inputs-source17.json','terrace-finish-authoring-source17.json']
    provenance_names += [f'{asset}-{kind}-source17.json' for asset in ['leafy_grass','wood_planks_grey'] for kind in ['info','files','sources']]
    provenance_blobs={name:(PROV/name).read_bytes() for name in provenance_names}
    for data in provenance_blobs.values():json.loads(data)
    destination.mkdir(parents=True,exist_ok=True);textures=destination/'textures';textures.mkdir(exist_ok=True)
    for name,data in maps:(textures/name).write_bytes(data)
    exported=[]
    for item,obj in models:
        name=item['id'];(destination/(name+'.obj')).write_text(obj,encoding='utf-8')
        mtl='\n'.join(['newmtl reference_bank_ground','Kd 1 1 1','Ks .5 .5 .5','Ke 0 0 0','d 1','illum 2','Pr .85','Pm 0',
          'map_Kd textures/leafy_grass-Diffuse.jpg','map_Bump textures/leafy_grass-nor_gl.png',
          'map_Pr textures/leafy_grass-Rough.png','map_AO textures/leafy_grass-AO.png',''])
        (destination/(name+'.mtl')).write_text(mtl,encoding='utf-8')
        exported.append(dict(id=name,obj_sha256=sha((destination/(name+'.obj')).read_bytes()),geometry_sha256=item['geometry_sha256'],physical_ground_tile_cm=[200,200]))
    provenance=ASSETS/'provenance' if adopt_production else destination/'provenance';provenance.mkdir(exist_ok=True)
    for name,data in provenance_blobs.items():(provenance/name).write_bytes(data)
    metadata=dict(version=1,models=exported,raw_maps=inputs['maps'],terrace_finish=finish,
      idempotence=inputs['idempotence'],scope=inputs['terrace_scope'],forest_written=False)
    if adopt_production:
        (ASSETS/'terrace-finish-source17.json').write_text(json.dumps(finish,indent=2)+'\n',encoding='utf-8')
        (ASSETS/'exterior-finish-source17.json').write_text(json.dumps(metadata,indent=2)+'\n',encoding='utf-8')
    else:
        (destination/'terrace-finish-source17.json').write_text(json.dumps(finish,indent=2)+'\n',encoding='utf-8')
        (destination/'exterior-finish-source17.json').write_text(json.dumps(metadata,indent=2)+'\n',encoding='utf-8')
    return metadata

if __name__=='__main__':
    p=argparse.ArgumentParser();p.add_argument('--output',type=Path);p.add_argument('--adopt-production',action='store_true');args=p.parse_args()
    if args.output is not None and args.adopt_production:p.error('Adoption selects models directory; do not combine with --output')
    output=ASSETS/'models' if args.adopt_production else args.output or FEATURE/'exterior-finish-regeneration/models'
    result=export_finishes(output,adopt_production=args.adopt_production)
    print(json.dumps(dict(output=str(output),adopted_production=args.adopt_production,models=len(result['models']),maps=len(result['raw_maps']),forest_written=False),indent=2))
