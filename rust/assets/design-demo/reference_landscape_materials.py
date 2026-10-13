"""Offline verified map staging and deterministic analytic water normals.

Installed beside build_reference_landscape.py under rust/assets/design-demo.
Default output is scratch. Production writes require the explicit flag passed
by that authoring command. No source Home, fixture, generic terrain or network.
"""
from pathlib import Path
import hashlib
import json
import math
import shutil
import numpy as np
from PIL import Image

HERE=Path(__file__).resolve().parent
ROOT=next((p for p in [HERE,*HERE.parents] if (p/'rust/assets/design-demo').is_dir()),None)
if ROOT is None:
    raise RuntimeError('Run this authoring helper from the repository')
ASSET_ROOT=ROOT/'rust/assets/design-demo'
FEATURE=ROOT/'.scratch/design-demo-parity'


def prepare_texture_bundle(destination, provenance_directory, adopt_production=False):
    destination=Path(destination).resolve();provenance_directory=Path(provenance_directory)
    scratch=FEATURE.resolve() in destination.parents
    production=destination==(ASSET_ROOT/'models').resolve()
    if not scratch and not (production and adopt_production):
        raise ValueError('Production texture output requires explicit adoption; default is scratch')
    textures=destination/'textures';textures.mkdir(parents=True,exist_ok=True)
    info=json.loads((provenance_directory/'grass-ground-info-source16.json').read_text())
    files=json.loads((provenance_directory/'grass-ground-files-source16.json').read_text())
    provenance=destination/'provenance';provenance.mkdir(exist_ok=True)
    shutil.copy2(provenance_directory/'grass-ground-info-source16.json',provenance/'grass-ground-info.json')
    shutil.copy2(provenance_directory/'grass-ground-files-source16.json',provenance/'grass-ground-files.json')
    records=[]
    for role,name,format_,colorspace in [
        ('Diffuse','grass-ground-diffuse-1k.jpg','jpg','sRGB'),
        ('nor_gl','grass-ground-normal-gl-1k.jpg','jpg','Linear OpenGL normal'),
        ('Rough','grass-ground-rough-1k.png','png','Linear scalar')]:
        entry=files[role]['1k'][format_]
        source=ASSET_ROOT/'models/textures'/name;data=source.read_bytes()
        if hashlib.md5(data).hexdigest()!=entry['md5'] or len(data)!=entry['size']:
            raise ValueError(f'Primary pinned map mismatch: {name}')
        target=textures/name;target.write_bytes(data)
        with Image.open(target) as im:pixels=list(im.size)
        records.append(dict(role=role,path='textures/'+name,bytes=len(data),
            sha256=hashlib.sha256(data).hexdigest(),md5=entry['md5'],pixels=pixels,
            source='https://polyhaven.com/a/grass_ground',download=entry['url'],
            license='CC0-1.0',authors=info['authors'],color_space=colorspace,
            unchanged_vendor_bytes=True))
    tile_m=32.;waves=[(50,19,.0015),(22,-34,.0010),(9,6,.0018)]
    n=1024;u=(np.arange(n,dtype=np.float64)+.5)/n
    xx,yy=np.meshgrid(u,u,indexing='xy');dx=np.zeros((n,n));dy=np.zeros_like(dx)
    for kx,ky,amplitude in waves:
        phase=2*math.pi*(kx*xx+ky*yy)
        dx+=amplitude*(2*math.pi*kx/tile_m)*np.cos(phase)
        dy+=amplitude*(2*math.pi*ky/tile_m)*np.cos(phase)
    normal=np.stack([-dx,-dy,np.ones_like(dx)],axis=2)
    normal/=np.linalg.norm(normal,axis=2,keepdims=True)
    pixels=np.rint((normal*.5+.5)*255).astype(np.uint8)
    water=textures/'calm-lake-normal-gl-1k.png';Image.fromarray(pixels,'RGB').save(water)
    records.append(dict(role='water normal',path='textures/'+water.name,
        sha256=hashlib.sha256(water.read_bytes()).hexdigest(),bytes=water.stat().st_size,
        pixels=[n,n],color_space='Linear OpenGL normal',physical_repeat_cm=[3200,3200],
        generator='Analytic original periodic physical wave slopes; no backdrop pixels',
        waves=[dict(cycles_xy=[x,y],height_amplitude_m=a,wavelength_m=tile_m/math.hypot(x,y)) for x,y,a in waves],
        max_normal_tilt_degrees=float(np.degrees(np.arccos(normal[:,:,2])).max()),
        convention='Runtime native decoder flips green exactly once; preserve GL source bytes',
        limitations='Static calm first candidate. No flow animation, depth absorption, caustics or displacement.'))
    contract=dict(ground_tile_cm=[v/10 for v in info['dimensions']],
        ground_uv='World-plan cm / measured tile cm on each triangle dominant plane',
        ground_source_info='provenance/grass-ground-info.json',
        ground_source_files='provenance/grass-ground-files.json',
        dimension_units_source='https://github.com/Poly-Haven/Public-API/blob/master/swagger.yml',
        grass_license_source='https://polyhaven.com/license',textures=records,
        water=dict(illumination_model=9,opacity=.45,roughness=.055,metallic=0,
            diffuse_linear=[.40,.54,.50],specular=.5,source_ior=1.333,
            optical_intent='Explicit illum9/d.45 selects ThinTranslucent; no material-name heuristic',
            geometric_closure='Only top has optical material. Bottom/sides are zero-opacity closure for positive Home dimensions.',
            native_limits='ThinTranslucent tint/reflection family; Ni is imported but not propagated to UnrealMaterial. No claim of SingleLayerWater/depth absorption or IOR refraction.'))
    (destination/'material-sources.json').write_text(json.dumps(contract,indent=2)+'\n',encoding='utf-8')
    return contract
