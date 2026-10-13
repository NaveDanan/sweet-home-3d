"""Reproducible reference landscape; no Blender or GPU. Scratch output by default.

Public seams:
  build_reference_landscape_plan(forest_budget=72, water_z_cm=-100)
  elevation_cm(x, y, region, water_z_cm=-100)
  export_plan(plan, scratch_output_directory)

All placement/elevation values are plan-world centimetres. OBJ is portable
Y-up metres, centered horizontally, rooted at advertised minimum Z. The
returned model dimensions/center/elevation are intended for Home integration.
Default output is scratch only. --adopt-production explicitly writes owned
model/map outputs and Source16 metadata; it does not change Home, catalogs,
fixture or generic surroundings. No captured output archives are dependencies.
"""
from __future__ import annotations
from pathlib import Path
import argparse
import hashlib
import json
import math
import random

HERE = Path(__file__).resolve().parent
ROOT = next((p for p in [HERE, *HERE.parents] if (p / "rust/assets/design-demo").is_dir()), None)
if ROOT is None:
    raise RuntimeError("Run this authoring helper from the repository")
ASSET_ROOT = ROOT / "rust/assets/design-demo"
FEATURE = ROOT / ".scratch/design-demo-parity"
PROVENANCE = HERE / "provenance" if (HERE / "provenance/landscape-authoring-inputs-source16.json").exists() else ASSET_ROOT / "provenance"
TREE_HEIGHT_CM = 456.403748
TREE_KEY = 'broadleaf-tree-small-02'
NEAR_SHORE = [(-35000,6000),(-18000,5400),(-9000,5100),(-3500,4300),
              (0,4300),(4500,4600),(9500,5300),(18000,5300),(28000,5500),(45000,6500)]
FAR_SHORE = [(-35000,21000),(-26000,19500),(-18000,17000),(-15000,14500),
             (-12000,11000),(-10000,9000),(-7000,8500),(-4500,10500),
             (-3000,13500),(0,19500),(10000,22000),(22000,24000),
             (34000,26000),(45000,30000)]


def interpolate(points, x):
    if x <= points[0][0]:
        return float(points[0][1])
    for (x0,y0),(x1,y1) in zip(points,points[1:]):
        if x <= x1:
            return y0+(y1-y0)*(x-x0)/(x1-x0)
    return float(points[-1][1])


GRIDS = {
    'south-near-land':(-35000,45000,2727.5,'near-shore',80,8),
    'water':(-35000,45000,'near-shore','far-shore',80,24),
    'opposite-bank':(-35000,45000,'far-shore',55000,80,24),
    'north-forest-ground':(-3000,3400,-4500,-250,16,12),
    'east-forest-ground':(1850,3800,-800,1800,8,10),
}


def row_bound(bound, x):
    return (interpolate(NEAR_SHORE,x) if bound == 'near-shore' else
            interpolate(FAR_SHORE,x) if bound == 'far-shore' else float(bound))


def height_field_cm(x, y, region, water_z_cm=-100.):
    """Authoring field sampled at terrain vertices."""
    if region == 'water':
        return float(water_z_cm)
    if region == 'south-near-land':
        t = min(1.,max(0.,(y-2727.5)/(interpolate(NEAR_SHORE,x)-2727.5)))
        return (water_z_cm+20.)*t*t
    if region == 'opposite-bank':
        distance = max(0.,y-interpolate(FAR_SHORE,x))
        rise = min(950.,distance*.047)
        return water_z_cm+20.+rise*(.78+.22*math.sin(x/3800.)*math.cos(y/6200.))
    if region == 'north-forest-ground':
        return 40.+130.*(math.sin(x/2600.)*math.cos(y/1800.)+1.)/2.
    if region == 'east-forest-ground':
        return 15.+60.*(math.sin(x/850.)*math.cos(y/1300.)+1.)/2.
    if region == 'site-ground':
        return 0.
    raise ValueError(f'Unknown region {region!r}')


def elevation_cm(x, y, region, water_z_cm=-100.):
    """Exact piecewise-triangle terrain surface, not the unsampled smooth field.

    This avoids floating roots between terrain vertices. Outside a region's
    actual mesh envelope raises ValueError rather than inventing support.
    """
    if region == 'site-ground':
        return 0.
    if region not in GRIDS:
        raise ValueError(f'Unknown region {region!r}')
    xmin,xmax,ymin,ymax,nx,ny=GRIDS[region]
    if not xmin<=x<=xmax:
        raise ValueError('Root lies outside terrain X bounds')
    column=(x-xmin)/(xmax-xmin)*nx
    ix=min(nx-1,int(column));u=column-ix
    x0=xmin+(xmax-xmin)*ix/nx;x1=xmin+(xmax-xmin)*(ix+1)/nx
    low0,high0=row_bound(ymin,x0),row_bound(ymax,x0)
    low1,high1=row_bound(ymin,x1),row_bound(ymax,x1)
    low=low0*(1-u)+low1*u;high=high0*(1-u)+high1*u
    if not low<=y<=high:
        raise ValueError('Root lies outside terrain shoreline/Y bounds')
    row=(y-low)/(high-low)*ny;iy=min(ny-1,int(row))
    ya=low0+(high0-low0)*iy/ny;yd=low0+(high0-low0)*(iy+1)/ny
    yb=low1+(high1-low1)*iy/ny;yc=low1+(high1-low1)*(iy+1)/ny
    ha=height_field_cm(x0,ya,region,water_z_cm)
    hb=height_field_cm(x1,yb,region,water_z_cm)
    hc=height_field_cm(x1,yc,region,water_z_cm)
    hd=height_field_cm(x0,yd,region,water_z_cm)
    wc=(y-(1-u)*ya-u*yb)/(yc-yb)
    if -1e-10<=wc<=u+1e-10:
        return (1-u)*ha+(u-wc)*hb+wc*hc
    wd=(y-(1-u)*ya-u*yc)/(yd-ya)
    return (1-u-wd)*ha+u*hc+wd*hd


def grid_mesh(name, region, xmin, xmax, ymin, ymax, nx, ny, water_z_cm):
    """Closed terrain/water volume; top strip follows connected shore curves."""
    vertices=[]
    for ix in range(nx+1):
        x=xmin+(xmax-xmin)*ix/nx
        low=row_bound(ymin,x);high=row_bound(ymax,x)
        for iy in range(ny+1):
            y=low+(high-low)*iy/ny
            vertices.append([x,y,height_field_cm(x,y,region,water_z_cm)])
    faces=[]
    for ix in range(nx):
        for iy in range(ny):
            a=ix*(ny+1)+iy;b=a+ny+1
            # Plan-coordinate positive Z normal; writer converts axis handedness.
            faces.extend([[a,b,b+1],[a,b+1,a+1]])
    bottom=water_z_cm-5. if region == 'water' else min(v[2] for v in vertices)-100.
    perimeter=([ix*(ny+1) for ix in range(nx+1)]+
               [nx*(ny+1)+iy for iy in range(1,ny+1)]+
               [ix*(ny+1)+ny for ix in range(nx-1,-1,-1)]+
               [iy for iy in range(ny-1,0,-1)])
    # Reuse the top grid for bottom triangulation. A fan would bridge a concave
    # promontory and put fictitious terrain underneath the adjacent water.
    offset=len(vertices)
    vertices.extend([[p[0],p[1],bottom] for p in vertices[:offset]])
    faces.extend([[a+offset,c+offset,b+offset] for a,b,c in faces[:]])
    for a,b in zip(perimeter,perimeter[1:]+perimeter[:1]):
        c=b+offset;d=a+offset
        faces.extend([[a,d,c],[a,c,b]])
    return dict(id=name,region=region,vertices_cm=vertices,triangles=faces,
                material='reference_water' if region == 'water' else 'reference_bank_ground')


def build_reference_landscape_plan(forest_budget=72, water_z_cm=-100.):
    if not isinstance(forest_budget,int) or not 24 <= forest_budget <= 120:
        raise ValueError('forest_budget must be an integer from24 to120')
    if not math.isfinite(water_z_cm) or not -250 <= water_z_cm <= 0:
        raise ValueError('water_z_cm must be finite within inferred range[-250,0]')
    models=[grid_mesh(name,region,*GRIDS[region],water_z_cm) for name,region in [
        ('reference_south_near_land','south-near-land'),('reference_south_water','water'),
        ('reference_opposite_bank','opposite-bank'),('reference_north_forest_ground','north-forest-ground'),
        ('reference_east_forest_ground','east-forest-ground')]]
    for model in models:
        lo=[min(p[k] for p in model['vertices_cm']) for k in range(3)]
        hi=[max(p[k] for p in model['vertices_cm']) for k in range(3)]
        model.update(world_bounds_cm=[lo,hi],
            home_position_xy_cm=[(lo[0]+hi[0])/2,(lo[1]+hi[1])/2],
            home_elevation_cm=lo[2],
            home_dimensions_cm=dict(width=hi[0]-lo[0],depth=hi[1]-lo[1],height=hi[2]-lo[2]),
            portable_model_filename=model['id']+'.obj')
    inputs=json.loads((PROVENANCE/'landscape-authoring-inputs-source16.json').read_text())
    trees=list(inputs['preserved_west_instances'])
    if len(trees)!=11 or len({tree['id'] for tree in trees})!=11:
        raise ValueError('Expected the 11 fixed West instances from authoring provenance')
    random_source=random.Random(0x5044463136)
    counts=[max(4,round(forest_budget*.11)),max(2,round(forest_budget*.055)),
            max(6,round(forest_budget*.167))]
    counts.append(forest_budget-sum(counts))
    zones=[('north','north-forest-ground',counts[0]),('east','east-forest-ground',counts[1]),
           ('promontory','opposite-bank',counts[2]),('far-bank','opposite-bank',counts[3])]
    for zone,region,count in zones:
        for i in range(count):
            t=(i+.5)/count
            if zone == 'north':
                x=-2300+t*5100;y=-600-random_source.uniform(200,2200);height=random_source.uniform(900,1500)
            elif zone == 'east':
                x=random_source.uniform(2300,3500);y=-500+t*1850;height=random_source.uniform(900,1300)
            elif zone == 'promontory':
                x=-14500+t*10000;y=interpolate(FAR_SHORE,x)+random_source.uniform(150,1400);height=random_source.uniform(850,1200)
            else:
                half=(count+1)//2;local=i%half;u=(local+.5)/half
                x=(-28000+u*13000) if i<half else (18500+u*15500)
                y=interpolate(FAR_SHORE,x)+random_source.uniform(100,1700);height=random_source.uniform(950,1450)
            trees.append(dict(id=f'design-demo-landscape16-{zone}-{i}',resource_key=TREE_KEY,
                position_cm=[x,y,elevation_cm(x,y,region,water_z_cm)],
                yaw_radians=random_source.uniform(-math.pi,math.pi),scale=height/TREE_HEIGHT_CM))
    hedges=[]
    for zone,count in [('north',5),('east',9)]:
        for i in range(count):
            x,y=(690+i*125,-10) if zone=='north' else (1720,20+i*105)
            height=300.+random_source.uniform(-35,45)
            hedges.append(dict(id=f'design-demo-landscape16-{zone}-hedge-{i}',
                source_model='rust/assets/design-demo/models/foliage_shrub.obj',
                resource_key='reference-lance-leaf-hedge-pending-native-import',
                position_cm=[x,y,0.],height_cm=height,
                dimensions_cm=[169.408578*height/249.293065,170.106792*height/249.293065,height],
                yaw_radians=random_source.uniform(-.3,.3),
                provenance='Existing original geometric lance-leaf/bamboo mesh,111360triangles; species/density inferred.'))
    return dict(version=1,status='scratch geometry candidate; native/material/render validation pending',
        coordinates='plan-world cm XEast YSouth ZUp; tree position is physical root elevation',
        site_bounds_cm=[0,0,1627.8,2727.5],third_floor_z_cm=660,
        water_z_cm=water_z_cm,shorelines=dict(near=NEAR_SHORE,opposite=FAR_SHORE),
        models=models,surroundings_vegetation_instances=trees,hedge_instances=hedges,
        budgets=dict(new_forest_instances=forest_budget,existing_west_instances=11,
            total_broadleaf_instances=len(trees),hedge_instances=len(hedges),
            tree_shared_fallback_triangles=495064,hedge_source_triangles=111360,
            caveat='Counts are bounded prototype budgets, not measured real-time or final density acceptance.'),
        material_limits='CC0 grass/soil maps at measured repeat and explicit thin-water PBR intent are staged at export. Native optical capture, depth absorption and shoreline wetness remain unverified.',
        integration='Models carry explicit world center/base/size. Off-site geometry needs reference-surroundings projection; no source Home or generic terrain mutation.')


def cross(a,b):
    return [a[1]*b[2]-a[2]*b[1],a[2]*b[0]-a[0]*b[2],a[0]*b[1]-a[1]*b[0]]


def export_plan(plan, destination, adopt_production=False):
    destination=Path(destination).resolve()
    scratch = FEATURE.resolve() in destination.parents
    production = destination == (ASSET_ROOT/'models').resolve()
    if not scratch and not (production and adopt_production):
        raise ValueError('Production output requires explicit adopt_production=True; default is scratch only')
    destination.mkdir(parents=True,exist_ok=True)
    from reference_landscape_materials import prepare_texture_bundle
    material_contract=prepare_texture_bundle(destination, PROVENANCE, adopt_production=adopt_production)
    exported=[]
    for model in plan['models']:
        v=model['vertices_cm'];f=model['triangles']
        lo=[min(p[k] for p in v) for k in range(3)];hi=[max(p[k] for p in v) for k in range(3)]
        center=[(lo[0]+hi[0])/2,(lo[1]+hi[1])/2];base=lo[2]
        # The X,Z,Y swap reverses handedness; reverse each face once to retain outward normals.
        obj_vertices=[[(p[0]-center[0])/100,(p[2]-base)/100,(p[1]-center[1])/100] for p in v]
        lines=[f'mtllib {model["id"]}.mtl',f'o {model["id"]}']
        lines += ['v '+' '.join(f'{x:.9g}' for x in p) for p in obj_vertices]
        faces=[];normal_lines=[];uv_lines=[];materials=[]
        for tri in f:
            a,b,c=tri[0],tri[2],tri[1]
            p,q,r=[obj_vertices[i] for i in [a,b,c]]
            n=cross([q[k]-p[k] for k in range(3)],[r[k]-p[k] for k in range(3)])
            length=math.hypot(*n)
            if not math.isfinite(length) or length <= 0:
                raise ValueError('Nonfinite/degenerate triangle in candidate')
            normal_lines.append('vn '+' '.join(f'{x/length:.9g}' for x in n));faces.append([a,b,c])
            world_points=[v[i] for i in [a,b,c]]
            world_normal=cross([world_points[1][k]-world_points[0][k] for k in range(3)],
                               [world_points[2][k]-world_points[0][k] for k in range(3)])
            dominant=max(range(3),key=lambda k:abs(world_normal[k]))
            axes={0:(1,2),1:(0,2),2:(0,1)}[dominant]
            water=model['region']=='water'
            tile=[3200.,3200.] if water else material_contract['ground_tile_cm']
            uv_lines.extend(f'vt {p[axes[0]]/tile[0]:.9g} {p[axes[1]]/tile[1]:.9g}' for p in world_points)
            # Axis conversion reverses world_normal here. Actual outward top has negative Z.
            material=('reference_water' if world_normal[2]<0 else 'reference_water_invisible_closure') if water else 'reference_bank_ground'
            materials.append(material)
        lines.extend(uv_lines);lines.extend(normal_lines)
        previous=None
        for i,tri in enumerate(faces):
            if materials[i]!=previous:
                lines.append('usemtl '+materials[i]);previous=materials[i]
            lines.append('f '+' '.join(f'{index+1}/{3*i+corner+1}/{i+1}' for corner,index in enumerate(tri)))
        obj=destination/f'{model["id"]}.obj';obj.write_text('\n'.join(lines)+'\n',encoding='utf-8')
        water=model['region']=='water'
        mtl=([
            'newmtl reference_water','Kd 0.40 0.54 0.50','Ks 0.5 0.5 0.5','Ke 0 0 0',
            'Ns 659.157025','Ni 1.333','d 0.45','illum 9','Pr 0.055','Pm 0',
            'map_Bump textures/calm-lake-normal-gl-1k.png','',
            'newmtl reference_water_invisible_closure','Kd 0 0 0','Ks 0 0 0','Ke 0 0 0',
            'd 0','illum 2','Pr 1','Pm 0',
        ] if water else [
            'newmtl reference_bank_ground','Kd 1 1 1','Ks 0.5 0.5 0.5','Ke 0 0 0',
            'Ns 1','Ni 1.5','d 1','illum 2','Pr 0.92','Pm 0',
            'map_Kd textures/grass-ground-diffuse-1k.jpg',
            'map_Bump textures/grass-ground-normal-gl-1k.jpg',
            'map_Pr textures/grass-ground-rough-1k.png',
        ])
        (destination/f'{model["id"]}.mtl').write_text('\n'.join(mtl)+'\n',encoding='utf-8')
        exported.append(dict(id=model['id'],model=str(obj),triangles=len(f),
            relative_model=obj.name,
            position_plan_cm=[*center,base],dimensions_cm=[hi[0]-lo[0],hi[1]-lo[1],hi[2]-lo[2]],
            home_position_xy_cm=center,home_elevation_cm=base,
            home_dimensions_cm=model['home_dimensions_cm'],
            angle_radians=0,source_up='Y',source_units='metres',
            sha256=hashlib.sha256(obj.read_bytes()).hexdigest(),material=model['material']))
    metadata={k:v for k,v in plan.items() if k!='models'}
    metadata['model_instances']=exported
    metadata['material_contract']=material_contract
    (destination/'landscape-plan.json').write_text(json.dumps(metadata,indent=2)+'\n',encoding='utf-8')
    if adopt_production:
        (ASSET_ROOT/'landscape-plan-source16.json').write_text(json.dumps(metadata,indent=2)+'\n',encoding='utf-8')
        (ASSET_ROOT/'provenance/landscape-materials-source16.json').write_text(json.dumps(material_contract,indent=2)+'\n',encoding='utf-8')
    return metadata


def main():
    p=argparse.ArgumentParser(description="Rebuild bounded reference landscape without a viewer or network")
    p.add_argument('--forest-budget',type=int,default=72)
    p.add_argument('--water-z-cm',type=float,default=-100.)
    p.add_argument('--output',type=Path,default=None,help="Scratch child output directory")
    p.add_argument('--adopt-production',action='store_true',help="Explicitly replace owned model/map outputs and source16metadata")
    args=p.parse_args()
    if args.adopt_production and args.output is not None:
        p.error('--adopt-production selects models directory; do not combine with --output')
    destination=(ASSET_ROOT/'models') if args.adopt_production else (args.output or FEATURE/'landscape-regeneration/models')
    plan=build_reference_landscape_plan(args.forest_budget,args.water_z_cm)
    result=export_plan(plan,destination,adopt_production=args.adopt_production)
    print(json.dumps(dict(output=str(destination),adopted_production=args.adopt_production,
        models=len(result['model_instances']),triangles=sum(m['triangles'] for m in result['model_instances']),
        budgets=result['budgets']),indent=2))


if __name__=='__main__':
    main()
