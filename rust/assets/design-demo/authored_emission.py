"""Neutral modulation for this project's already-coloured authored emitters.

This is an asset-authoring rule for three generated material names. The shared
user-content importer keeps the authored Ke times map_Ke contract unchanged.
"""
from pathlib import Path
import math
import struct
import zlib

MATERIALS = frozenset({"warm_light", "fire_glow", "fireplace_amber_glow"})
FILENAME = "authored-emission-modulation-white.png"


def generate_neutral_modulation(texture_directory):
    """Original 4x4 white RGB tile, whose sRGB decode is exactly unit RGB."""
    def chunk(kind, payload):
        return (struct.pack(">I", len(payload)) + kind + payload
                + struct.pack(">I", zlib.crc32(kind + payload)))
    png = b"\x89PNG\r\n\x1a\n"
    png += chunk(b"IHDR", struct.pack(">IIBBBBB", 4, 4, 8, 2, 0, 0, 0))
    png += chunk(b"sRGB", b"\0")
    png += chunk(b"IDAT", zlib.compress((b"\0" + b"\xff" * 12) * 4, 9))
    png += chunk(b"IEND", b"")
    path = Path(texture_directory) / FILENAME
    path.parent.mkdir(parents=True, exist_ok=True)
    if not path.exists() or path.read_bytes() != png:
        path.write_bytes(png)
    return path


def bind_authored_emission_modulation(mtl_path):
    """Preserve Ke and every other channel; deduplicate touched map_Ke lines."""
    path = Path(mtl_path)
    original = path.read_text()
    blocks = original.split("newmtl ")
    changed = []
    for i, block in enumerate(blocks[1:], 1):
        lines = block.splitlines()
        name = lines[0] if lines else ""
        if name not in MATERIALS:
            continue
        authored = [line.split()[1:] for line in lines if line.split()[:1] == ["Ke"]]
        if not authored:
            continue
        color = [float(value) for value in authored[-1]]
        if len(color) != 3 or any(not math.isfinite(value) or value < 0 for value in color):
            raise ValueError("Generated emitter Ke must contain three finite nonnegative values")
        if not any(color):
            continue
        lines = [line for line in lines if line.split()[:1] != ["map_Ke"]]
        blocks[i] = "\n".join(lines).rstrip("\r\n") + f"\nmap_Ke textures/{FILENAME}\n\n"
        changed.append({"material": name, "authored_linear_hdr_rgb": color})
    result = "newmtl ".join(blocks)
    if changed:
        generate_neutral_modulation(path.parent / "textures")
    if result != original:
        path.write_text(result)
    return changed
