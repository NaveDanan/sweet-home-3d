import json
import math
import re
from pathlib import Path

root = Path(__file__).parent
log = (root / 'ui-profile-complete.log').read_text(encoding='utf-8')
frames = []
for line in log.splitlines():
    if not line.startswith('SH3D_FRAME_PROFILE '):
        continue
    row = dict(re.findall(r'(\w+)=([^ ]+)', line))
    if int(row['frame']) >= 900:
        frames.append({k: (v if k == 'activity' else float(v)) for k, v in row.items()})
def percentile(key, fraction):
    values = sorted(row[key] for row in frames)
    return values[math.ceil(len(values) * fraction) - 1]
status = Path('C:/Users/naved/AppData/Local/Temp/sweet-home-3d-unreal-NQ9Q5j/renderer-status.json')
final = json.loads(status.read_text(encoding='utf-8-sig'))
(root / 'complete-final.json').write_text(json.dumps(final, indent=2) + '\n', encoding='utf-8')
before = json.loads((root / 'complete-before-plan-only.json').read_text(encoding='utf-8-sig'))
keys = ['scene_sequence', 'scene_object_count', 'scene_object_group_count',
        'geometry_update_count', 'geometry_update_full_scene_rebuilds',
        'static_mesh_resource_builds', 'material_resource_builds',
        'ray_tracing_geometry_builds', 'live_connection_error', 'last_live_rejection']
result = {
    'frame_range': [int(frames[0]['frame']), int(frames[-1]['frame'])],
    'post_startup_frame_count': len(frames),
    'ui_ms': {'max': max(row['ui_ms'] for row in frames),
              'p95': percentile('ui_ms', .95), 'p99': percentile('ui_ms', .99)},
    'max_total_ms': max(row['total_ms'] for row in frames),
    'slowest_ui_frames': sorted(frames, key=lambda row: row['ui_ms'], reverse=True)[:5],
    'full_scene_publications': [line for line in log.splitlines() if line.startswith('SH3D_FULL_SCENE ')],
    'before_plan_only': {key: before.get(key) for key in keys},
    'after_plan_only': {key: final.get(key) for key in keys},
    'plan_only_counters_unchanged': all(before.get(key) == final.get(key) for key in keys),
    'cases': {},
}
for name in ['before', 'ungroup', 'regroup', 'cut', 'undo-cut', 'paste', 'flip']:
    data = json.loads((root / f'complete-{name}.json').read_text(encoding='utf-8-sig'))
    result['cases'][name] = {key: data.get(key) for key in keys + ['rebuilt_scene_objects', 'retained_scene_objects']}
(root / 'live-verification.json').write_text(json.dumps(result, indent=2) + '\n', encoding='utf-8')
print(json.dumps({k: v for k, v in result.items() if k not in ['slowest_ui_frames', 'cases']}, indent=2))
