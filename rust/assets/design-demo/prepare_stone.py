"""Prepare analytic polished-stone channels and record the generated albedo.

The original albedo is generated with the built-in image tool and copied into
the models directory. This script creates new technical channels, not a shaded
picture: flat normals and neutral roughness preserve the Finish's gloss slider.
Finish projection adds 0.5 minus glossiness to the source roughness map, so
128 is neutral. The floor's light and reflections come from the engine.
"""
from pathlib import Path
import hashlib
import json
from PIL import Image

ROOT = Path(__file__).resolve().parent
MAPS = ROOT / "models" / "textures"
if not (MAPS / "ivory-stone-base.png").exists():
    raise FileNotFoundError("Copy the built-in generated ivory-stone albedo first")
Image.new("RGB", (4, 4), (128, 128, 255)).save(MAPS / "ivory-stone-normal.png")
Image.new("L", (4, 4), 128).save(MAPS / "ivory-stone-roughness.png")

PROMPT = (
    "Seamless orthographic straight-down warm ivory polished limestone albedo. "
    "Pale neutral warm greige, approximately sRGB 211,207,197. Very faint cloudy "
    "calcite grains and occasional hairline wisps. Uniform diffuse illumination, "
    "no highlights, shadows, lighting gradients, perspective, vignette, objects, "
    "border, tile joints, text or watermark. Subdued natural mineral detail."
)
manifest_path = ROOT / "generated-sources.json"
manifest = json.loads(manifest_path.read_text())
manifest = [item for item in manifest if "ivory-stone-" not in item["file"]]
for role in ["base", "normal", "roughness"]:
    path = MAPS / f"ivory-stone-{role}.png"
    entry = {
        "file": path.relative_to(ROOT).as_posix(),
        "source": "Built-in image generation" if role == "base" else "Original analytic technical map",
        "license": "Project asset",
        "sha256": hashlib.sha256(path.read_bytes()).hexdigest(),
    }
    if role == "base":
        entry["prompt"] = PROMPT
        entry["reference_status"] = "Reconstructed floor material; exact reference slab unknown"
    manifest.append(entry)
manifest_path.write_text(json.dumps(manifest, indent=2) + "\n")
print("Prepared original ivory stone albedo and two analytic technical maps")
