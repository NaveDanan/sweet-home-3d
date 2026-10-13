"""Scope the existing washed-oak maps to four bedroom wood resources.

No RGB processing or geometric edits. The source walnut scan has horizontal
grain; the generated washed oak has vertical grain, so selected face UVs swap
axes through appended records. Other material face records stay byte-exact.
"""
from pathlib import Path
import hashlib
import math

MODELS = {'woven_headboard', 'bedside_cabinet',
          'bedroom_oak_return_north', 'bedroom_oak_return_south'}
MARKER = '# sh3d-bedroom-washed-oak-v17: uv-u-v-swapped'
MAPS = {
    'base': ('2a667ea5a280873c5281471d29fb58f778a02ab7f39f52db7ac2906e24ed0aae', 'map_Kd'),
    'normal': ('3d41646de11179347cba387d740809ba54bfe4bd35bc65fd6c1bbc606eb05aff', 'map_Bump'),
    'roughness': ('5a989afeb9a1af5ad044b5ccb3603f9ca1f59cfa31f9108a564518cce2586641', 'map_Pr'),
}


def apply_bedroom_washed_oak(directory, name):
    if name not in MODELS:
        return None
    directory = Path(directory)
    for role, (digest, _) in MAPS.items():
        path = directory / f'textures/neutral-oak-{role}.png'
        if hashlib.sha256(path.read_bytes()).hexdigest() != digest:
            raise ValueError(f'Pinned washed-oak texture changed: {path}')
    obj_path = directory / (name + '.obj')
    mtl_path = directory / (name + '.mtl')
    source = obj_path.read_text()
    material_source = mtl_path.read_text()
    if MARKER in source:
        if 'map_Kd textures/neutral-oak-base.png' not in material_source:
            raise ValueError('Washed-oak geometry marker lacks matching material')
        return {'already_applied': True, 'source': 'Existing generated washed-oak project maps'}
    blocks = material_source.split('newmtl ')
    selected = [i for i, block in enumerate(blocks) if block.splitlines() and block.splitlines()[0] == 'walnut_veneer']
    if len(selected) != 1:
        raise ValueError(f'{name}: expected exactly one scoped walnut material')
    index = selected[0]
    if 'textures/wood-base.png' not in blocks[index]:
        raise ValueError(f'{name}: ambiguous initial wood map')
    lines = source.splitlines()
    coordinates = [tuple(map(float, line.split()[1:3])) for line in lines if line.startswith('vt ')]
    old_count = len(coordinates)
    material = None
    appended = []
    mapping = {}
    selected_faces = 0
    for i, line in enumerate(lines):
        if line.startswith('usemtl '):
            material = line.split(maxsplit=1)[1]
        elif line.startswith('f ') and material == 'walnut_veneer':
            corners = []
            for corner in line.split()[1:]:
                parts = corner.split('/')
                if len(parts) < 2 or not parts[1] or int(parts[1]) <= 0:
                    raise ValueError(f'{name}: expected positive authored wood UV index')
                old_index = int(parts[1])
                if old_index not in mapping:
                    u, v = coordinates[old_index - 1]
                    if not math.isfinite(u) or not math.isfinite(v):
                        raise ValueError('Nonfinite authored wood UV')
                    mapping[old_index] = old_count + len(appended) + 1
                    appended.append(f'vt {v:.9g} {u:.9g}')
                parts[1] = str(mapping[old_index])
                corners.append('/'.join(parts))
            lines[i] = 'f ' + ' '.join(corners)
            selected_faces += 1
    if selected_faces == 0:
        raise ValueError(f'{name}: wood material has no faces')
    for role, (_, keyword) in MAPS.items():
        block_lines = blocks[index].splitlines()
        replaced = False
        for i, line in enumerate(block_lines):
            if line.startswith(keyword + ' '):
                block_lines[i] = f'{keyword} textures/neutral-oak-{role}.png'
                replaced = True
        if not replaced:
            block_lines.append(f'{keyword} textures/neutral-oak-{role}.png')
        blocks[index] = '\n'.join(block_lines) + '\n'
    blocks[index] = '\n'.join('Pr 0.52' if line.startswith('Pr ') else line for line in blocks[index].splitlines()) + '\n'
    # All definitions precede their references; preserve old v/vn/vt records.
    first_face = next(i for i, line in enumerate(lines) if line.startswith('f '))
    lines[first_face:first_face] = [MARKER, *appended]
    obj_path.write_text('\n'.join(lines) + '\n')
    mtl_path.write_text('newmtl '.join(blocks))
    return dict(source='Existing generated washed-oak project maps; visual trial',
                selected_faces=selected_faces, appended_uv_records=len(appended),
                geometry_and_unselected_uvs='Unchanged', grain_axis='Vertical after selected UV axis swap')
