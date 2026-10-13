"""Register the generated oak albedo with smooth veneer technical maps."""
from pathlib import Path
import hashlib
import json
from PIL import Image

root = Path(__file__).resolve().parent
maps = root / "models/textures"
Image.new("RGB", (4, 4), (128, 128, 255)).save(maps / "neutral-oak-normal.png")
# OBJ map_Pr is absolute roughness, unlike a Finish map's slider adjustment.
Image.new("L", (4, 4), 133).save(maps / "neutral-oak-roughness.png")
path = root / "generated-sources.json"
records = json.loads(path.read_text())
records = [r for r in records if "neutral-oak-" not in r["file"]]
for role in ("base", "normal", "roughness"):
    file = maps / f"neutral-oak-{role}.png"
    record = {
        "file": file.relative_to(root).as_posix(),
        "source": "Built-in image generation" if role == "base" else "Original analytic smooth veneer technical map",
        "license": "Project asset",
        "sha256": hashlib.sha256(file.read_bytes()).hexdigest(),
    }
    if role == "base":
        record["reference_status"] = "Neutral washed oak reconstructed from PDF dining cabinetry; exact source grain unknown"
        record["grain_axis"] = "vertical"
    records.append(record)
path.write_text(json.dumps(records, indent=2) + "\n")
