"""Original bedroom fabric colour and physical fiber UV calibration.

Albedos are regenerated from the analytic authoring formulas, not derived from
an existing bitmap. Authored linear reflectance is encoded as sRGB for PNG;
the renderer decodes base-colour PNGs as sRGB. Technical maps stay unchanged.
"""
from pathlib import Path
import hashlib
import json
import math
import struct
import zlib

BEDROOM_IVORY_MODELS = frozenset({
    "upholstered_bed", "bedroom_bench", "curtain_white_sheer",
    "bedside_upholstered_wing", "woven_headboard",
    "bedroom_linen_wall", "bedroom_linen_sliding_door",
})
FIBER_MATERIALS = frozenset({
    "original_ivory_fabric", "quilted_ivory_duvet", "chocolate_woven_throw",
})
UV_MARKER = "# sh3d bedroom fiber UV v1: 5.2 repeats per authored metre"


def linear_to_srgb(values):
    import numpy as np
    values = np.clip(values, 0, 1)
    return np.where(values <= .0031308, values * 12.92,
                    1.055 * values ** (1 / 2.4) - .055)


def generate_bedroom_albedos(texture_directory):
    """Reproduce seed730/731 formulas with an explicit output colour space."""
    import numpy as np
    directory = Path(texture_directory)
    directory.mkdir(parents=True, exist_ok=True)
    size = 512
    yy, xx = np.mgrid[0:size, 0:size].astype(float)
    yarn = .5 * np.sin(xx * math.tau / 8) + .5 * np.sin(yy * math.tau / 8)
    fuzz = np.random.default_rng(730).normal(0, .012, (size, size))
    shade = .95 + .025 * yarn + fuzz
    originals = {
        "bedroom-ivory-fabric-base.png": shade[:, :, None] * np.array((.84, .81, .74)),
        "bedroom-taupe-fabric-base.png": shade[:, :, None] * np.array((.48, .43, .36)),
    }
    size = 1024
    yy, xx = np.mgrid[0:size, 0:size].astype(float)
    rng = np.random.default_rng(731)
    # Advance the same original stream past the mottled sofa's wave phases and
    # noise, without changing that sofa's deliberately coarse texture.
    for count in [9, 13, 15, 9]:
        for _ in range(count):
            rng.uniform(0, math.tau)
            rng.uniform(0, math.tau)
    rng.normal(0, .022, (size, size))
    quilt = 1 + .022 * np.sin(xx * math.tau / 6) + .018 * np.cos(yy * math.tau / 8)
    quilt += rng.normal(0, .015, (size, size))
    wool = .91 + .045 * np.sin(xx * math.tau / 4) * np.cos(yy * math.tau / 6)
    wool += rng.normal(0, .025, (size, size))
    originals["quilted_duvet-base.png"] = quilt[:, :, None] * np.array((.86, .83, .76))
    originals["chocolate_throw-base.png"] = wool[:, :, None] * np.array((.145, .101, .069))
    records = []
    for name, linear in originals.items():
        encoded = np.rint(linear_to_srgb(linear) * 255).astype(np.uint8)
        path = directory / name
        # Use a small deterministic PNG writer so Blender's bundled Python
        # needs no Pillow dependency and cannot reinterpret these encoded data.
        def chunk(kind, payload):
            return (struct.pack(">I", len(payload)) + kind + payload
                    + struct.pack(">I", zlib.crc32(kind + payload)))
        height, width = encoded.shape[:2]
        rows = b"".join(b"\0" + row.tobytes() for row in encoded)
        png = b"\x89PNG\r\n\x1a\n"
        png += chunk(b"IHDR", struct.pack(">IIBBBBB", width, height, 8, 2, 0, 0, 0))
        png += chunk(b"sRGB", b"\0")
        png += chunk(b"IDAT", zlib.compress(rows, 9)) + chunk(b"IEND", b"")
        path.write_bytes(png)
        quantized = encoded.astype(float) / 255
        decoded = np.where(quantized <= .04045, quantized / 12.92,
                           ((quantized + .055) / 1.055) ** 2.4)
        records.append({"file": str(path), "source": "Original seed730/731 analytic fabric, bedroom_fabric.py",
                        "license": "GPL-2.0-or-later", "color_space": "sRGB encoded linear reflectance",
                        "authored_linear_mean_rgb": list(np.clip(linear, 0, 1).mean(axis=(0, 1))),
                        "decoded_linear_mean_rgb": list(decoded.mean(axis=(0, 1))),
                        "sha256": hashlib.sha256(path.read_bytes()).hexdigest()})
    return records


def bind_bedroom_albedo(mtl_path, model_name):
    """Change only the approved bedroom colour-map references."""
    path = Path(mtl_path)
    text = path.read_text()
    if model_name in BEDROOM_IVORY_MODELS:
        text = text.replace("map_Kd textures/ivory_fabric-base.png",
                            "map_Kd textures/bedroom-ivory-fabric-base.png")
    if model_name == "curtain_tan_opaque":
        text = text.replace("map_Kd textures/taupe_fabric-base.png",
                            "map_Kd textures/bedroom-taupe-fabric-base.png")
    path.write_text(text)


def calibrate_bedroom_fiber_uv(obj_path, model_name):
    """Scale fine fibers only; preserve geometry, normal records and macro seams.

    The source exporter projects 0.55 repeats/m. Each source yarn tile contains
    64 repeats, so 5.2 tiles/m gives 3.005 mm yarn. Shared UV indices are copied
    when unscaled materials also use them. Repeated calls are idempotent.
    """
    path = Path(obj_path)
    if model_name not in {"upholstered_bed", "bedroom_bench"}:
        return {"changed_uv_records": 0, "appended_uv_records": 0}
    text = path.read_text()
    if UV_MARKER in text:
        return {"changed_uv_records": 0, "appended_uv_records": 0}
    lines = text.splitlines()
    uv_lines = [i for i, line in enumerate(lines) if line.startswith("vt ")]
    selected, other = set(), set()
    material = ""
    for line in lines:
        if line.startswith("usemtl "):
            material = line.split(maxsplit=1)[1]
        if line.startswith("f "):
            target = selected if material in FIBER_MATERIALS else other
            for corner in line.split()[1:]:
                fields = corner.split("/")
                if len(fields) != 3 or not all(fields) or any(int(field) <= 0 for field in fields):
                    raise ValueError("Fiber calibration requires complete positive absolute OBJ indices")
                target.add(int(fields[1]))
    factor = 5.2 / .55
    copied, appended = {}, []
    for index in sorted(selected):
        if not 1 <= index <= len(uv_lines):
            raise ValueError("Fiber calibration encountered an invalid UV reference")
        fields = lines[uv_lines[index - 1]].split()
        replacement = "vt " + " ".join(format(float(value) * factor, ".9g") for value in fields[1:])
        if index in other:
            copied[index] = len(uv_lines) + len(appended) + 1
            appended.append(replacement)
        else:
            lines[uv_lines[index - 1]] = replacement
    material = ""
    for i, line in enumerate(lines):
        if line.startswith("usemtl "):
            material = line.split(maxsplit=1)[1]
        if line.startswith("f ") and material in FIBER_MATERIALS and copied:
            corners = []
            for corner in line.split()[1:]:
                v, uv, normal = corner.split("/")
                corners.append(f"{v}/{copied.get(int(uv), int(uv))}/{normal}")
            lines[i] = "f " + " ".join(corners)
    first_face = next((i for i, line in enumerate(lines) if line.startswith("f ")), len(lines))
    lines[first_face:first_face] = [UV_MARKER, *appended]
    path.write_text("\n".join(lines) + "\n")
    return {"changed_uv_records": len(selected - other), "appended_uv_records": len(appended),
            "repeats_per_metre": 5.2, "technical_yarn_period_mm": 1000 / (64 * 5.2)}


if __name__ == "__main__":
    print(json.dumps(generate_bedroom_albedos(Path(__file__).with_name("models") / "textures"), indent=2))
