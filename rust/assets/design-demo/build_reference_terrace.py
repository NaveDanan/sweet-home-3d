"""Reproducible terrace guards and planter; scratch output by default.

The printed front terrace remains one895x186cm Room. The preferred timber
floor is a typed Room Floor Finish, specified in terrace_plan(). Three narrow
guard resources and one planter are emitted by default. --include-plank-skin
adds diagnostic plank geometry only in scratch. --adopt-production is the
explicit adoption switch; no Home/catalog/fixture changes are performed.
"""
from pathlib import Path
import argparse
import hashlib
import json
import math
import shutil

HERE=Path(__file__).resolve().parent
ROOT=next((p for p in [HERE,*HERE.parents] if (p/'rust/assets/design-demo').is_dir()),None)
if ROOT is None:
    raise RuntimeError('Run this helper from the repository')
ASSET_ROOT=ROOT/'rust/assets/design-demo'
FEATURE=ROOT/'.scratch/design-demo-parity'
PROVENANCE=HERE/'provenance' if (HERE/'provenance/wood-floor-info-source16.json').exists() else ASSET_ROOT/'provenance'
BOUNDS=[353.9,1804.7,1248.9,1990.7]
LEVEL_Z=660.


def cross(a,b):
    return [a[1]*b[2]-a[2]*b[1],a[2]*b[0]-a[0]*b[2],a[0]*b[1]-a[1]*b[0]]


def box(name,bounds,material,wood_column=None):
    x0,y0,z0,x1,y1,z1=bounds
    assert x1>x0 and y1>y0 and z1>z0
    return dict(id=name,bounds_cm=bounds,material=material,wood_column=wood_column,
        vertices_cm=[[x0,y0,z0],[x1,y0,z0],[x1,y1,z0],[x0,y1,z0],
                     [x0,y0,z1],[x1,y0,z1],[x1,y1,z1],[x0,y1,z1]],
        triangles=[[0,3,2],[0,2,1],[4,5,6],[4,6,7],[0,1,5],[0,5,4],
                   [1,2,6],[1,6,5],[2,3,7],[2,7,6],[3,0,4],[3,4,7]])


def terrace_plan():
    xmin,ymin,xmax,ymax=BOUNDS
    pitch=(ymax-ymin)/10;gap=.4;planks=[]
    for row in range(10):
        offset=(row%3)*60.;ends=[xmin]
        first=xmin+(180-offset if offset else 180)
        ends += [first+i*180 for i in range(7) if xmin<first+i*180<xmax]
        ends.append(xmax)
        for col,(a,b) in enumerate(zip(ends,ends[1:])):
            planks.append(box(f'plank-{row}-{col}',[a+gap/2,ymin+row*pitch+gap/2,658.05,
                b-gap/2,ymin+(row+1)*pitch-gap/2,660.05],'terrace_gray_timber',row%9))
    models=[dict(id='reference_terrace_plank_skin',parts=planks,
        role='Optional diagnostic skin. Prefer typed Room Floor Finish; do not add a broad furniture picker rectangle.')]
    south=[];west=[];east=[]
    south.append(box('south-white-curb',[xmin,1980.7,660,xmax,1990.7,690],'terrace_white_curb'))
    post_x=[358.9+i*885/7 for i in range(8)]
    for i,x in enumerate(post_x):
        south.append(box(f'south-post-{i}',[x-1,1984.7,690,x+1,1986.7,803],'terrace_dark_metal'))
    for i,(a,b) in enumerate(zip(post_x,post_x[1:])):
        south.append(box(f'south-clear-panel-{i}',[a+1.2,1985.1,690.5,b-1.2,1986.3,803],'terrace_clear_guard'))
    south.append(box('south-metal-cap',[357.4,1984.2,803,1245.4,1987.2,805],'terrace_dark_metal'))
    for side,x,parts in [('west',358.9,west),('east',1243.9,east)]:
        parts.append(box(side+'-white-curb',[x-5,1810.7,660,x+5,1980.7,690],'terrace_white_curb'))
        yy=[1811.7,1898.7,1985.7]
        # The outer South corner post belongs to the South resource only.
        for i,y in enumerate(yy[:-1]):
            parts.append(box(f'{side}-post-{i}',[x-1,y-1,690,x+1,y+1,803],'terrace_dark_metal'))
        for i,(a,b) in enumerate(zip(yy,yy[1:])):
            parts.append(box(f'{side}-clear-panel-{i}',[x-.6,a+1.2,690.5,x+.6,b-1.2,803],'terrace_clear_guard'))
        parts.append(box(side+'-metal-cap',[x-1.5,1810.7,803,x+1.5,1984.2,805],'terrace_dark_metal'))
    models += [dict(id='reference_terrace_guard_'+side,parts=parts,
                    role='Narrow outer terrace guard furniture; retains printed Room polygon')
               for side,parts in [('south',south),('west',west),('east',east)]]
    # Actual source bbox center[-3.1921,.741]cm in horizontal X/depth.
    # This Home-normalization compensation puts the pot origin at[1180,1873].
    planter=dict(id='reference_study_terrace_planter',source_model='rust/assets/design-demo/models/terrace_planter.obj',
        home_position_xy_cm=[1176.8079,1873.741],desired_pot_center_xy_cm=[1180,1873],
        home_elevation_cm=0,global_base_z_cm=660,level_id='design-demo-level-third',angle_radians=0,
        home_dimensions_cm=dict(width=120.0566,depth=115.1494,height=214.4532),
        source_geometry='Unchanged existing original olive-like tree and planter;14724triangles',
        whole_canopy_bounds_xy_cm=[1116.7796,1816.1663,1236.8362,1931.3157],
        material_change='Scratch-only planter finish changes warm porcelain to matte gray stone-like color; leaves/trunk unchanged',
        limits='Tree species/density and p43 pose/lens remain approximate. Current stored63degree camera does not frame this legal terrace placement.')
    finish=dict(id='design-demo-front-terrace-gray-timber-v16',name='Inferred gray-brown terrace timber',category='Wood',
        source='Poly Haven',source_url='https://polyhaven.com/a/wood_floor',license='CC0-1.0',
        dimensions_cm=[169.99996900558472]*2,size_cm=[169.99996900558472]*2,
        rotation_degrees=90.,offset_cm=[353.9,-1804.7],tint=[.48,.70,.94],
        glossiness=.08,relief=1.,mesh_depth_cm=0.,metallic=0.,normal_opengl=True,quality='1k',
        target_room_id='design-demo-third-front-terrace',target_surface='Floor',
        maps={role:'textures/terrace-timber-'+role+'.png' for role in ['base','normal','roughness','ao']},
        uv_contract='Core floor UV=[X,-Y], S*R(90)*T gives U=(Y-1804.7)/170,V=(X-353.9)/170; grain runs Eastâ€“West',
        caveat='Published tile size retained. Approx9planks/tileâ‰ˆ18.9cm pitch; gray-brown tint and spacing are photographic candidates. Apply after broad stone finish pass.')
    return dict(status='Scratch terrace candidate; source heights/material matching inferred and actual native comparison pending',
        source='PDF38/39/43; immutable Source13 Room polygons',
        shared_room=dict(id='design-demo-third-front-terrace',bounds_xy_cm=BOUNDS,global_floor_z_cm=660),
        separate_side_terrace=dict(id='design-demo-third-side-terrace',bounds_xy_cm=[13.899994,1080.7,353.9,1520.7],
            action='Leave unchanged in this candidate; these views do not establish its guard layout'),
        models=models,planter=planter,preferred_floor_finish=finish,
        inferred_dimensions=dict(board_pitch_cm=pitch,board_gap_cm=gap,board_nominal_length_cm=180,
            board_skin_thickness_cm=2,skin_top_separation_cm=.05,guard_total_height_cm=145,
            curb_height_cm=30,curb_width_cm=10,glass_thickness_cm=1.2,glass_height_cm=112.5,
            post_width_cm=2,metal_cap_width_cm=3,metal_cap_height_cm=2),
        adoption='Use typed Finish for actual Room floor. Three straight guard pieces plus existing planter have narrow/actual footprints. Optional skin is separate diagnostic geometry.',
        optical_contract='Explicit illum9/d.14/Pr.025 copied from existing glass_shower_screen intent; no name heuristic or new native material family. Ni1.5 is importer-only, not native IOR/refraction proof.')


def stage_maps(destination):
    textures=destination/'textures';textures.mkdir(exist_ok=True)
    records=json.loads((ROOT/'rust/assets/design-demo/sources.json').read_text());copied=[]
    for role in ['base','normal','roughness','ao']:
        relative=f'models/textures/floor-{role}.png'
        source=ROOT/'rust/assets/design-demo'/relative;data=source.read_bytes()
        record=next(r for r in records if r['file'].replace('\\','/')==relative)
        assert hashlib.sha256(data).hexdigest()==record['sha256']
        name='terrace-timber-'+role+'.png';(textures/name).write_bytes(data)
        copied.append(dict(**record,staged_path='textures/'+name,reused_repo_bytes_unchanged=True,
            color_space='sRGB' if role=='base' else 'Linear data',
            convention='OpenGL; native runtime flips green once' if role=='normal' else None))
    (destination/'texture-sources.json').write_text(json.dumps(copied,indent=2)+'\n',encoding='utf-8')
    shutil.copy2(PROVENANCE/'wood-floor-info-source16.json',destination/'wood-floor-primary-info.json')
    return copied


def write_model(model,destination):
    parts=model['parts'];vertices=[];triangles=[];materials=[];columns=[]
    for part in parts:
        offset=len(vertices);vertices.extend(part['vertices_cm'])
        triangles.extend([[i+offset for i in f] for f in part['triangles']])
        materials.extend([part['material']]*len(part['triangles']));columns.extend([part['wood_column']]*len(part['triangles']))
    lo=[min(p[k] for p in vertices) for k in range(3)];hi=[max(p[k] for p in vertices) for k in range(3)]
    center=[(lo[0]+hi[0])/2,(lo[1]+hi[1])/2];base=lo[2]
    obj_points=[[(p[0]-center[0])/100,(p[2]-base)/100,(p[1]-center[1])/100] for p in vertices]
    lines=[f'mtllib {model["id"]}.mtl','o '+model['id']]
    lines += ['v '+' '.join(f'{x:.9g}' for x in p) for p in obj_points]
    uv=[];normal=[];faces=[]
    for i,tri in enumerate(triangles):
        f=[tri[0],tri[2],tri[1]];q=[obj_points[k] for k in f]
        n=cross([q[1][k]-q[0][k] for k in range(3)],[q[2][k]-q[0][k] for k in range(3)])
        length=math.hypot(*n);assert math.isfinite(length) and length>0
        normal.append('vn '+' '.join(f'{x/length:.9g}' for x in n))
        world=[vertices[k] for k in f]
        world_n=[n[0],n[2],n[1]];major=max(range(3),key=lambda k:abs(world_n[k]))
        axes={0:(1,2),1:(0,2),2:(0,1)}[major]
        if materials[i]=='terrace_gray_timber' and major==2:
            # One existing scanned plank strip, clipping its edge seam. Raw maps
            # remain unchanged; geometry provides the actual0.4cm open joint.
            column=columns[i];row_center=sum(p[1] for p in world)/3
            part=parts[i//12];row_center=(part['bounds_cm'][1]+part['bounds_cm'][4])/2
            uv += [f'vt {(column+.5)/9+(p[1]-row_center)/170:.9g} {(p[0]-353.9)/170:.9g}' for p in world]
        else:
            uv += [f'vt {p[axes[0]]/170:.9g} {p[axes[1]]/170:.9g}' for p in world]
        faces.append(f)
    lines.extend(uv);lines.extend(normal);previous=None
    for i in sorted(range(len(faces)),key=lambda i:(materials[i],i)):
        f=faces[i]
        if materials[i]!=previous:lines.append('usemtl '+materials[i]);previous=materials[i]
        lines.append('f '+' '.join(f'{v+1}/{i*3+c+1}/{i+1}' for c,v in enumerate(f)))
    obj=destination/(model['id']+'.obj');obj.write_text('\n'.join(lines)+'\n',encoding='utf-8')
    mtl=[]
    definitions={
        'terrace_gray_timber':['Kd .48 .70 .94','Ks .5 .5 .5','d 1','illum 2','Pr .85','Pm 0',
            'map_Kd textures/terrace-timber-base.png','map_Bump textures/terrace-timber-normal.png',
            'map_Pr textures/terrace-timber-roughness.png','map_AO textures/terrace-timber-ao.png'],
        'terrace_white_curb':['Kd .82 .81 .79','Ks .5 .5 .5','d 1','illum 2','Pr .76','Pm 0'],
        'terrace_dark_metal':['Kd .16 .16 .15','Ks .5 .5 .5','d 1','illum 3','Pr .28','Pm .98'],
        'terrace_clear_guard':['Kd .89 .94 .95','Ks .5 .5 .5','Ni 1.5','d .14','illum 9','Pr .025','Pm 0'],
    }
    for material in sorted(set(materials)):
        mtl += ['newmtl '+material,'Ke 0 0 0']+definitions[material]+['']
    (destination/(model['id']+'.mtl')).write_text('\n'.join(mtl),encoding='utf-8')
    return dict(id=model['id'],relative_model=obj.name,home_position_xy_cm=center,
        global_base_z_cm=base,home_elevation_cm=base-LEVEL_Z,level_id='design-demo-level-third',
        home_dimensions_cm=dict(width=hi[0]-lo[0],depth=hi[1]-lo[1],height=hi[2]-lo[2]),
        angle_radians=0,world_bounds_cm=[lo,hi],triangles=len(triangles),parts=len(parts),
        materials=sorted(set(materials)),role=model['role'],sha256=hashlib.sha256(obj.read_bytes()).hexdigest())


def export_terrace(destination, *, adopt_production=False, include_plank_skin=False):
    destination=Path(destination).resolve()
    production=(ASSET_ROOT/'models').resolve()
    if adopt_production:
        if destination!=production:
            raise ValueError('Explicit adoption selects only the design-demo models directory')
        if include_plank_skin:
            raise ValueError('Diagnostic plank skin is scratch-only; prefer the typed Room Floor Finish')
    elif FEATURE.resolve() not in destination.parents:
        raise ValueError('Default output is restricted to this feature scratch directory')
    destination.mkdir(parents=True,exist_ok=True);plan=terrace_plan();sources=stage_maps(destination)
    selected=[model for model in plan['models'] if include_plank_skin or model['id']!='reference_terrace_plank_skin']
    models=[write_model(model,destination) for model in selected]
    # Copy original geometry byte-for-byte. Only the scratch planter finish changes.
    name=plan['planter']['id'];source=ROOT/plan['planter']['source_model']
    obj=source.read_text();obj=obj.replace('mtllib terrace_planter.mtl','mtllib '+name+'.mtl')
    (destination/(name+'.obj')).write_text(obj,encoding='utf-8')
    mtl=(source.with_suffix('.mtl')).read_text();lines=[];active=False
    for line in mtl.splitlines():
        if line.startswith('newmtl '):active=line=='newmtl warm_porcelain'
        if active and line.startswith('Kd '):line='Kd 0.32 0.33 0.33'
        if active and line.startswith('Pr '):line='Pr 0.82'
        lines.append(line)
    (destination/(name+'.mtl')).write_text('\n'.join(lines)+'\n',encoding='utf-8')
    metadata={k:v for k,v in plan.items() if k!='models'};metadata['model_instances']=models
    metadata['planter']['relative_model']=name+'.obj';metadata['textures']=sources
    (destination/'terrace-plan.json').write_text(json.dumps(metadata,indent=2)+'\n',encoding='utf-8')
    (destination/'terrace-parts.json').write_text(json.dumps(selected,indent=2)+'\n',encoding='utf-8')
    if adopt_production:
        (ASSET_ROOT/'terrace-plan-source16.json').write_text(json.dumps(metadata,indent=2)+'\n',encoding='utf-8')
    return metadata


if __name__=='__main__':
    parser=argparse.ArgumentParser(description='Rebuild terrace guards and legal planter offline')
    parser.add_argument('--output',type=Path)
    parser.add_argument('--adopt-production',action='store_true')
    parser.add_argument('--include-plank-skin',action='store_true')
    args=parser.parse_args()
    if args.adopt_production and args.output is not None:
        parser.error('--adopt-production selects models directory; do not combine with --output')
    destination=(ASSET_ROOT/'models') if args.adopt_production else (args.output or FEATURE/'terrace-regeneration/models')
    result=export_terrace(destination,adopt_production=args.adopt_production,include_plank_skin=args.include_plank_skin)
    print(json.dumps(dict(output=str(destination),adopted_production=args.adopt_production,
        models=len(result['model_instances'])+1,planter=result['planter']),indent=2))
