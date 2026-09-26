"""Fetch pinned CC0 source textures. Normal app startup never uses the network."""
import hashlib
import json
from pathlib import Path
from urllib.request import urlopen, Request

OUT = Path(__file__).resolve().parent / 'textures'
OUT.mkdir(exist_ok=True)
records = []
for asset in ['painted_plaster_wall', 'asphalt_02', 'grass_ground', 'concrete_pavement', 'bark_brown_02']:
    def get(url):
        with urlopen(Request(url, headers={'User-Agent': 'SweetHome3D asset authoring'}), timeout=60) as response:
            return response.read()
    metadata = json.loads(get('https://api.polyhaven.com/info/' + asset))
    files = json.loads(get('https://api.polyhaven.com/files/' + asset))
    for kind in ['Diffuse', 'nor_gl']:
        entry = files[kind]['1k']['jpg']
        name = asset + '_' + kind + '.jpg'
        path = OUT / name
        if not path.exists():
            path.write_bytes(get(entry['url']))
        data = path.read_bytes()
        assert hashlib.md5(data).hexdigest() == entry['md5']
        records.append(dict(file=name, source='https://polyhaven.com/a/' + asset,
                            download=entry['url'], license='CC0-1.0', authors=metadata.get('authors'),
                            sha256=hashlib.sha256(data).hexdigest(), bytes=len(data)))
        print(name, len(data), flush=True)
(OUT / 'sources.json').write_text(json.dumps(records, indent=2) + '\n')
