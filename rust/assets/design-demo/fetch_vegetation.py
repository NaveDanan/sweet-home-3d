"""Fetch a versioned Poly Haven CC0 tree and verify every first-party digest.

The downloaded Blender source stays in .scratch; the asset builder emits the
small, joined runtime mesh and its material maps under this directory.
"""
from __future__ import annotations

import argparse
import hashlib
import json
import urllib.request
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

from PIL import Image

ROOT = Path(__file__).resolve().parents[3]
HEADERS = {"User-Agent": "SweetHome3D-DesignReference/1.0 (offline vegetation asset preparation)"}


def download_json(url: str) -> dict:
    request = urllib.request.Request(url, headers=HEADERS)
    with urllib.request.urlopen(request, timeout=60) as response:
        return json.load(response)


def fetch_file(destination: Path, record: dict) -> dict:
    destination.parent.mkdir(parents=True, exist_ok=True)
    if not destination.exists() or hashlib.md5(destination.read_bytes()).hexdigest() != record["md5"]:
        temporary = destination.with_suffix(destination.suffix + ".download")
        request = urllib.request.Request(record["url"], headers=HEADERS)
        with urllib.request.urlopen(request, timeout=120) as response, temporary.open("wb") as output:
            while chunk := response.read(1024 * 1024):
                output.write(chunk)
        data = temporary.read_bytes()
        if len(data) != record["size"] or hashlib.md5(data).hexdigest() != record["md5"]:
            raise ValueError(f"Poly Haven digest or size mismatch: {destination.name}")
        temporary.replace(destination)
    return {**record, "sha256": hashlib.sha256(destination.read_bytes()).hexdigest(),
            "path": str(destination.relative_to(ROOT)).replace("\\", "/")}


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("--asset", default="tree_small_02")
    parser.add_argument("--resolution", default="1k")
    args = parser.parse_args()
    cache = ROOT / ".scratch/design-demo-parity/vegetation-source" / args.asset
    cache.mkdir(parents=True, exist_ok=True)
    info = download_json(f"https://api.polyhaven.com/info/{args.asset}")
    files = download_json(f"https://api.polyhaven.com/files/{args.asset}")
    blend = files["blend"][args.resolution]["blend"]
    jobs = [(cache / f"{args.asset}_{args.resolution}.blend", blend)]
    jobs.extend((cache / name, record) for name, record in blend["include"].items())
    with ThreadPoolExecutor(max_workers=4) as pool:
        records = list(pool.map(lambda job: fetch_file(*job), jobs))
    # The runtime exporter distinguishes masked RGBA from blended alpha. Keep
    # source RGB bytes and threshold only coverage; map_d would select glass.
    diffuse = cache / "textures" / f"{args.asset}_leaves_diff_{args.resolution}.png"
    if diffuse.exists():
        image = Image.open(diffuse).convert("RGBA")
        image.putalpha(image.getchannel("A").point(lambda alpha: 255 if alpha >= 85 else 0))
        image.save(cache / "textures" / f"{args.asset}_leaves_diff_masked_{args.resolution}.png")
    manifest = {
        "asset": args.asset, "name": info["name"], "authors": info["authors"],
        "asset_page": f"https://polyhaven.com/a/{args.asset}",
        "license": "CC0-1.0", "license_page": "https://polyhaven.com/license",
        "api_terms": "https://github.com/Poly-Haven/Public-API/blob/master/ToS.md",
        "source_resolution": args.resolution, "files": records,
        "derived_masked_diffuse": {"recipe": "Original RGBA diffuse alpha >=85 becomes255, otherwise0; RGB unchanged",
                                   "source": diffuse.name},
    }
    (cache / "sources.json").write_text(json.dumps(manifest, indent=2) + "\n", encoding="utf-8")
    print(json.dumps({"asset": args.asset, "cache": str(cache),
                      "verified_files": len(records), "source_bytes": sum(row["size"] for row in records)}))


if __name__ == "__main__":
    main()
