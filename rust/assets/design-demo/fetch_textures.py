"""Fetch reusable CC0 material maps for the reference Home Model.

Run with the bundled Python runtime. Cached Poly Haven maps are reused when
available; missing maps are fetched from the public API using a named client.
No account, credentials or paid resources are required.
"""
from pathlib import Path
import hashlib
import json
import os
import shutil
import urllib.request
import zipfile
import io

ROOT = Path(__file__).resolve().parent
MAPS = ROOT / "models" / "textures"
MAPS.mkdir(parents=True, exist_ok=True)
CLIENT = "SweetHome3D-DesignReference/1.0 (architectural reference fixture)"

def get(url):
    with urllib.request.urlopen(urllib.request.Request(url, headers={"User-Agent": CLIENT}), timeout=90) as r:
        data = r.read(128 * 1024 * 1024 + 1)
    if len(data) > 128 * 1024 * 1024:
        raise ValueError("Material response exceeds limit")
    return data

manifest = []
cache = Path(os.environ["LOCALAPPDATA"]) / "SweetHome3D-Rust" / "materials"
for asset, quality, label in [("european_walnut_veneer_04", "1k", "wood"),
                              ("wood_floor", "1k", "floor"),
                              ("herringbone_parquet", "2k", "herringbone")]:
    record_path = cache / f"material-{asset}-{quality}.json"
    record = json.loads(record_path.read_text()) if record_path.exists() else None
    public_files = None
    for role, ph_key in [("base", "Diffuse"), ("normal", "nor_gl"), ("roughness", "Rough"), ("ao", "AO")]:
        destination = MAPS / f"{label}-{role}.png"
        source_url = f"https://polyhaven.com/a/{asset}"
        if not destination.exists():
            local = Path(record["maps"][role]) if record and role in record["maps"] else None
            if local and local.exists():
                shutil.copyfile(local, destination)
            else:
                if public_files is None:
                    public_files = json.loads(get(f"https://api.polyhaven.com/files/{asset}"))
                download = public_files[ph_key][quality]["png"]["url"]
                destination.write_bytes(get(download))
        manifest.append({"file": str(destination.relative_to(ROOT)), "asset": asset,
                         "source": source_url, "license": "CC0-1.0",
                         "sha256": hashlib.sha256(destination.read_bytes()).hexdigest()})

marble = "Marble012"
archive_url = f"https://ambientcg.com/get?file={marble}_2K-JPG.zip"
if not (MAPS / "marble-base.jpg").exists():
    archive = zipfile.ZipFile(io.BytesIO(get(archive_url)))
    for role, suffix in [("base", "Color.jpg"), ("normal", "NormalGL.jpg"), ("roughness", "Roughness.jpg")]:
        matches = [n for n in archive.namelist() if n.endswith(suffix)]
        if len(matches) != 1:
            raise ValueError(f"Expected one {suffix} map")
        (MAPS / f"marble-{role}.jpg").write_bytes(archive.read(matches[0]))
for destination in sorted(MAPS.glob("marble-*")):
    manifest.append({"file": str(destination.relative_to(ROOT)), "asset": marble,
                     "source": f"https://ambientcg.com/view?id={marble}", "download": archive_url,
                     "license": "CC0-1.0", "sha256": hashlib.sha256(destination.read_bytes()).hexdigest()})
(ROOT / "sources.json").write_text(json.dumps(manifest, indent=2) + "\n")
print(f"Prepared {len(manifest)} material maps")
