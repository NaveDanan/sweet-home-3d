"""Reconstruct the primary bedroom's removable interior finish and millwork.

Blender --background --python build_bedroom_architecture.py. Reuses existing
linen maps without rewriting them. The opening is registered from the plan
raster; nominal width, finish thickness, joints, handle and beam are inferred.
--source14-only preserves the existing linen OBJ/MTLs and shared catalogs.
--returns-only also preserves the diagnostic soffit, used as a room ceiling.
"""
from pathlib import Path
import hashlib
import json
import bpy

source = Path(__file__).resolve().with_name('build.py')
exec(compile(source.read_text().split('stats = {}', 1)[0], str(source), 'exec'), globals())
ROOT = source.parent
OUT = ROOT / 'models'
from physical_linen import apply_physical_linen
from bedroom_washed_oak import apply_bedroom_washed_oak
returns_only = '--returns-only' in sys.argv
source14_only = '--source14-only' in sys.argv or returns_only
approved = {'bedroom_oak_return_north', 'bedroom_oak_return_south'}
if not returns_only:
    approved.add('bedroom_dropped_soffit')
if not source14_only:
    approved |= {'bedroom_linen_wall', 'bedroom_linen_sliding_door'}
before = {str(path.relative_to(OUT)): hashlib.sha256(path.read_bytes()).hexdigest()
          for path in OUT.rglob('*') if path.is_file() and path.stem not in approved}
linen = material('bedroom_wall_linen', (.84, .82, .77), .83, texture='bedroom-ivory-fabric')
beam = material('bedroom_painted_ceiling_beam', (.82, .81, .77), .40)
black = material('bedroom_door_shadow_and_handle', (.016, .018, .019), .36, .35)
return_oak = material('walnut_veneer', (.58, .44, .29), .45, texture='wood')
stats = {}

def save(name, remaining_differences=None):
    bpy.context.view_layer.update()
    objects = list(bpy.context.scene.objects)
    bounds = [obj.matrix_world @ Vector(corner) for obj in objects for corner in obj.bound_box]
    for obj in objects:
        uv = obj.data.uv_layers.active
        if not uv:
            uv = obj.data.uv_layers.new(name='UVMap')
        for face in obj.data.polygons:
            axis = max(range(3), key=lambda index: abs(face.normal[index]))
            axes = [(1, 2), (0, 2), (0, 1)][axis]
            for loop in face.loop_indices:
                point = obj.matrix_world @ obj.data.vertices[obj.data.loops[loop].vertex_index].co
                face_material = obj.data.materials[face.material_index]
                if face_material == return_oak:
                    # Match the existing backing's vertical grain orientation.
                    ordered_axes = axes if axis == 2 else (axes[1], axes[0])
                    uv.data[loop].uv = tuple(point[index]*.55 for index in ordered_axes)
                else:
                    # The map contains64 yarn repeats. 5.2 repeats/m gives3mm yarn.
                    uv.data[loop].uv = (point[axes[0]]*5.2, point[axes[1]]*5.2)
    bpy.ops.object.select_all(action='SELECT')
    bpy.ops.wm.obj_export(filepath=str(OUT / f'{name}.obj'), export_selected_objects=True,
                          forward_axis='NEGATIVE_Z', up_axis='Y', export_triangulated_mesh=True,
                          export_materials=True, export_pbr_extensions=True, path_mode='RELATIVE')
    sections = consolidate_obj(OUT / f'{name}.obj', name)
    mtl = OUT / f'{name}.mtl'
    blocks = mtl.read_text().split('newmtl ')
    for index, block in enumerate(blocks[1:], 1):
        if block.splitlines()[0] == 'bedroom_wall_linen':
            block = '\n'.join(line for line in block.splitlines() if not line.startswith('Kd '))
            blocks[index] = block + '\nKd 1 1 1\nmap_Bump textures/fabric-normal.png\nmap_Pr textures/fabric-roughness.png\n'
        elif block.splitlines()[0] == 'walnut_veneer':
            block = '\n'.join(line for line in block.splitlines() if not line.startswith('Kd '))
            blocks[index] = block + '\nKd 1 1 1\nmap_Bump textures/wood-normal.png\nmap_Pr textures/wood-roughness.png\n'
    mtl.write_text('newmtl '.join(blocks))
    bedroom_oak = apply_bedroom_washed_oak(OUT, name)
    if name in {'bedroom_linen_wall', 'bedroom_linen_sliding_door'}:
        apply_physical_linen(OUT, name)
    minimum = [min(point[index] for point in bounds) for index in range(3)]
    maximum = [max(point[index] for point in bounds) for index in range(3)]
    stats[name] = {'dimensions_cm': [100*(maximum[index]-minimum[index]) for index in range(3)],
                   'objects': len(objects), 'exported_meshes': 1, 'material_sections': sections,
                   'model': f'models/{name}.obj', 'source_pages': [38, 39, 40, 41],
                   'remaining_differences': remaining_differences or ['Original linen finish; exact weave, trim dimensions and sliding hardware are inferred']}
    if bedroom_oak is not None:
        stats[name]['source17_washed_oak'] = bedroom_oak
    bpy.ops.object.select_all(action='SELECT')
    bpy.ops.object.delete(use_global=False)

# Local roomX0..495.9cm. Solid wall ends register the opening aroundX186..312;
# use a nominal130cm leaf centered atX249. It is not a printed130cm dimension.
# Authoring origin is room midpoint; front is Blender-Y, world plan south.
if not source14_only:
    offset = 4.959/2
    for left, right in [(0, 1.84), (3.14, 4.959)]:
        box('linen_north_wall_panel', ((left+right)/2-offset, 0, 1.40), (right-left, .020, 2.80), linen, .001)
    box('linen_door_header', (2.49-offset, 0, 2.75), (1.30, .020, .10), linen, .001)
    box('north_ceiling_beam', (0, -.010, 3.05), (4.959, .040, .50), beam, .002)
    save('bedroom_linen_wall')

# The printed wall is20cm thick. The case spans24cm including the finish,
# preserving the opening centre with the leaf face2mm behind the linen wall.
if not source14_only:
    box('closed_door_rear', (0, .115, 1.35), (1.30, .010, 2.70), black)
    box('closed_linen_sliding_leaf', (0, -.108, 1.35), (1.294, .020, 2.694), linen, .001)
    for x in [-.6485, .6485]:
        box('thin_vertical_door_reveal', (x, -.102, 1.35), (.003, .028, 2.70), black)
    for z in [.0015, 2.6985]:
        box('thin_horizontal_door_reveal', (0, -.102, z), (1.30, .028, .003), black, .001)
    box('recessed_black_door_pull', (-.49, -.117, 1.19), (.012, .006, .155), black, .001)
    save('bedroom_linen_sliding_door')

# Source14 removable dropped ceiling. Authoring floor is the piece's bottom;
# the fixture must place it at localZ307.5cm, leaving structural walls330cm.
# This 22.5cm drop is a photographic inference, not a printed ceiling height.
if not returns_only:
    box('inferred_bedroom_dropped_soffit', (0, 0, .1125), (4.959, 4.64, .225), beam)
    save('bedroom_dropped_soffit', [
        'Inferred removable dropped ceiling underside307.5cm; structural330cm level/walls are unchanged',
        'Diagnostic mesh only; production uses a room ceiling-height override',
        'Photographic drop/recess geometry is not dimensioned in the PDF',
    ])
    stats['bedroom_dropped_soffit']['fixture_integration'] = {
        'center_local_plan_cm': [247.95, 1253.4],
        'home_dimensions_cm': [495.9, 464.0, 22.5],
        'home_angle_radians': 0.0,
        'elevation_above_level_cm': 307.5,
        'local_plan_bounds_cm': [0.0, 1021.4, 495.9, 1485.4],
        'local_z_bounds_cm': [307.5, 330.0],
        'production_representation': 'RoomCeiling plane; do not add selectable soffit furniture',
    }


def thin_return(name, center, home_dimensions, panels):
    """Sparse closed skins and reveal, never a filled32cm pilaster volume."""
    for panel_name, bounds in panels:
        x0, y0, z0, x1, y1, z1 = bounds
        # Blender-Y exports to OBJ+Z and native plan+Y, so negate planY here.
        location = ((x0+x1)/200-center[0]/100,
                    center[1]/100-(y0+y1)/200, (z0+z1)/200)
        dimensions = ((x1-x0)/100, (y1-y0)/100, (z1-z0)/100)
        box(panel_name, location, dimensions, return_oak, .0005)
    save(name, [
        'Inferred removable thin oak lining and backing-edge reveal; exact photographic front marker may be a curtain transition',
        'Structural walls, corrected sliding opening and400cm backing remain unchanged',
        'Sparse skins avoid actual tan/sheer cloth geometry; no filled32cm-deep volume',
    ])
    stats[name]['fixture_integration'] = {
        'center_local_plan_cm': center,
        'home_dimensions_cm': home_dimensions,
        'home_angle_radians': 0.0,
        'elevation_above_level_cm': 0.0,
        'panels_local_plan_z_bounds_cm': {panel_name: bounds for panel_name, bounds in panels},
    }


thin_return('bedroom_oak_return_north', [30.2, 1037.975], [50.2, 29.95, 280.0], [
    ('north_side_oak_skin', [5.1, 1023.0, 0.0, 55.3, 1023.8, 280.0]),
    ('north_west_margin_oak_skin', [5.1, 1023.8, 0.0, 5.9, 1052.95, 280.0]),
    ('north_backing_edge_reveal', [5.9, 1052.15, 0.0, 17.0, 1052.95, 280.0]),
])
thin_return('bedroom_oak_return_south', [22.8, 1466.725], [35.4, 27.35, 280.0], [
    ('south_side_oak_skin', [5.1, 1479.6, 0.0, 40.5, 1480.4, 280.0]),
    ('south_west_margin_oak_skin', [5.1, 1453.05, 0.0, 5.9, 1465.14, 280.0]),
    ('south_backing_edge_reveal', [5.9, 1453.05, 0.0, 17.0, 1453.85, 280.0]),
])

after = {str(path.relative_to(OUT)): hashlib.sha256(path.read_bytes()).hexdigest()
         for path in OUT.rglob('*') if path.is_file() and path.stem not in approved}
assert before == after, 'Unrelated asset bytes changed'
if not source14_only:
    catalog = ROOT / 'detail-asset-stats.json'
    previous = json.loads(catalog.read_text())
    catalog.write_text(json.dumps(previous | stats, indent=2) + '\n')
    provenance_path = ROOT / 'detail-sources.json'
    provenance = json.loads(provenance_path.read_text())
    provenance['models'] += [name for name in stats if name not in provenance['models']]
    provenance_path.write_text(json.dumps(provenance, indent=2) + '\n')
report_path = ROOT.parents[2] / '.scratch/design-demo-parity/reference/source14-architecture-models.json'
prior_stats = json.loads(report_path.read_text()).get('asset_stats', {}) if report_path.exists() else {}
report = {'asset_stats': stats, 'unchanged_unrelated_files': len(before),
          'source14_only': source14_only,
          'shared_catalogs_written': not source14_only}
report['asset_stats'] = prior_stats | stats
report['written_this_run'] = sorted(stats)
report_path.write_text(json.dumps(report, indent=2)+'\n')
print(json.dumps(report, indent=2))
