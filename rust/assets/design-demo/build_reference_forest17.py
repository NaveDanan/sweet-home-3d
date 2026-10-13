"""Explicit Source17 bank-forest candidate; shared world, no viewer dependency.

Keep the Source16 near trees, terrain and hedge records unchanged. Replace the
60 distant bank records with 128 inferred trees in three bounded belts. This
candidate is separate from the Source16 helper's ordinary 120-new-tree budget;
it has a fixed 151-tree total and requires native visual and timing review.
Default writes scratch metadata only. --adopt-production writes Source17 only.
"""
from pathlib import Path
import argparse
import copy
import hashlib
import json
import math
import random

from build_reference_landscape import elevation_cm, interpolate, FAR_SHORE, TREE_HEIGHT_CM, TREE_KEY

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[2]
FEATURE = ROOT / '.scratch/design-demo-parity'
ZONES = [
    dict(id='southwest-promontory', x_cm=[-12000, -6000], rows=4, columns=16, height_cm=[800, 1150]),
    dict(id='south-central-bank', x_cm=[-4500, 1500], rows=4, columns=8, height_cm=[950, 1350]),
    dict(id='southeast-bank', x_cm=[18500, 24500], rows=4, columns=8, height_cm=[950, 1350]),
]


def source17_plan(source16):
    plan = copy.deepcopy(source16)
    old = source16['surroundings_vegetation_instances']
    preserved = [r for r in old if '-promontory-' not in r['id'] and '-far-bank-' not in r['id']]
    if len(old) != 83 or len(preserved) != 23 or len(source16['hedge_instances']) != 14:
        raise ValueError('Expected the frozen Source16 83-tree/14-hedge authoring contract')
    rng = random.Random(0x5044463137)
    trees = copy.deepcopy(preserved)
    for zone in ZONES:
        for row in range(zone['rows']):
            for col in range(zone['columns']):
                x = zone['x_cm'][0] + (col + .5 + .34 * (row % 2)) * (zone['x_cm'][1] - zone['x_cm'][0]) / zone['columns']
                x += rng.uniform(-90, 90)
                y = interpolate(FAR_SHORE, x) + [250, 1250, 2450, 3900][row] + rng.uniform(-150, 150)
                height = rng.uniform(*zone['height_cm'])
                trees.append(dict(id=f'design-demo-landscape17-{zone["id"]}-{row}-{col}',
                    resource_key=TREE_KEY,
                    position_cm=[x, y, elevation_cm(x, y, 'opposite-bank', -100)],
                    yaw_radians=rng.uniform(-math.pi, math.pi), scale=height / TREE_HEIGHT_CM))
    if len(trees) != 151 or len({r['id'] for r in trees}) != 151:
        raise ValueError('Source17 bank budget or unique identity contract changed')
    if trees[:23] != preserved:
        raise ValueError('Near-tree records changed')
    root_errors = [abs(t['position_cm'][2] - elevation_cm(*t['position_cm'][:2], 'opposite-bank', -100)) for t in trees[23:]]
    if max(root_errors) > 1e-8:
        raise ValueError('Tree root is detached from its actual bank triangles')
    plan['surroundings_vegetation_instances'] = trees
    plan['status'] = 'Source17 bounded authored forest candidate; exact image parity and navigation timing pending'
    plan['budgets'] = dict(new_forest_instances=140, existing_west_instances=11,
        total_broadleaf_instances=151, hedge_instances=14, bank_instances=128,
        tree_shared_fallback_triangles=495064, hedge_source_triangles=111360,
        caveat='Fixed Source17 density candidate; one shared instanced tree mesh. Alpha foliage cost requires actual navigation timing.')
    plan['forest17_authoring'] = dict(seed='0x5044463137', zones=ZONES,
        preserved_near_tree_count=23, replaced_source16_bank_count=60,
        max_root_contact_error_cm=max(root_errors), water_z_cm=-100,
        placement_note='Four staggered rows on each bank belt; shoreline and exact piecewise terrain are unchanged. Heights and positions inferred from reference views.',
        limitations=['Canopy boxes do not prove real leaf coverage', 'Repeated tree species remain approximate',
                    'Camera38 needs plan/photo calibration', '151 instances require visual and timing review'])
    return plan


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--output', type=Path, default=FEATURE / 'reference/landscape-plan-source17-candidate.json')
    parser.add_argument('--adopt-production', action='store_true')
    args = parser.parse_args()
    output = (HERE / 'landscape-plan-source17.json') if args.adopt_production else args.output.resolve()
    if not args.adopt_production and FEATURE.resolve() not in output.parents:
        raise ValueError('Default forest output must stay in feature scratch')
    source = HERE / 'landscape-plan-source16.json'
    plan = source17_plan(json.loads(source.read_text()))
    plan['forest17_authoring']['source16_authoring_metadata_sha256'] = hashlib.sha256(source.read_bytes()).hexdigest()
    # Source17's independently authored physical ground maps must also survive
    # a later forest rebuild. Source16 metadata stays an immutable base recipe.
    exterior_path = HERE / 'exterior-finish-source17.json'
    exterior = json.loads(exterior_path.read_text())
    updated = {r['id'] for r in exterior['models']}
    for row in plan['model_instances']:
        if row['id'] in updated:
            row['sha256'] = hashlib.sha256((HERE / 'models' / row['relative_model']).read_bytes()).hexdigest()
    contract = plan['material_contract']
    contract['ground_tile_cm'] = [200, 200]
    contract['ground_source_info'] = 'provenance/leafy_grass-info-source17.json'
    contract['ground_source_files'] = 'provenance/leafy_grass-files-source17.json'
    contract['textures'] = [r for r in contract['textures'] if r.get('role') == 'water normal'] + [r for r in exterior['raw_maps'] if r['asset'] == 'leafy_grass']
    contract['source17_ground_finish'] = 'Unchanged raw vendor leaf-litter/grass maps; no color or lighting correction; native appearance remains pending'
    output.parent.mkdir(parents=True, exist_ok=True)
    output.write_text(json.dumps(plan, indent=2) + '\n')
    print(json.dumps(dict(output=str(output), trees=151, bank=128,
        near_preserved=23, root_error_cm=plan['forest17_authoring']['max_root_contact_error_cm'],
        image_parity_accepted=False, native_timing_verified=False)))


if __name__ == '__main__':
    main()
