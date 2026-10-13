"""Create demo-only physical floor joints as OpenGL normals and roughness.

The original generated stone base image is read only. A Finish with size_cm
[100, 200], rotation_degrees=0 and offset_cm=[30, -70] places boundary joints
at plan X=30+100n and Y=70+200m because room-floor UVs are (X, -Y).
The first physical candidate uses a 2.5 mm joint, with 0.2 mm relief. Its
normal is the analytic derivative of a shallow periodic cosine groove.
"""
from pathlib import Path
import argparse
import hashlib
import json

import numpy as np
from PIL import Image

ROOT = Path(__file__).resolve().parent
PITCH_CM = (100.0, 200.0)
FINISH_OFFSET_CM = (30.0, -70.0)
JOINT_WIDTH_CM = 0.25
GROOVE_DEPTH_CM = 0.02
PIXELS = (2048, 4096)
NORMAL_FILE = "ivory-stone-joints-normal-v15.png"
ROUGHNESS_FILE = "ivory-stone-joints-roughness-v15.png"
METADATA_FILE = "floor-joints-source15.json"


def sha256(path):
    return hashlib.sha256(Path(path).read_bytes()).hexdigest()


def groove_axis(coordinate_cm, pitch_cm):
    """Return groove weight and its derivative per physical centimetre."""
    signed = (coordinate_cm + pitch_cm / 2) % pitch_cm - pitch_cm / 2
    phase = np.clip(np.abs(signed) / (JOINT_WIDTH_CM / 2), 0.0, 1.0)
    weight = (1.0 + np.cos(np.pi * phase)) / 2
    derivative = (-np.pi / JOINT_WIDTH_CM * np.sin(np.pi * phase)
                  * np.sign(signed))
    return weight.astype(np.float32), derivative.astype(np.float32)


def technical_maps():
    width, height = PIXELS
    u = (np.arange(width, dtype=np.float32) + 0.5) * PITCH_CM[0] / width
    # Texture coordinates increase upwards; image rows increase downwards.
    v = PITCH_CM[1] - (np.arange(height, dtype=np.float32) + 0.5) * PITCH_CM[1] / height
    gu, du = groove_axis(u, PITCH_CM[0])
    gv, dv = groove_axis(v, PITCH_CM[1])
    # This union reaches the same depth at crossings, rather than doubling it.
    mask = 1.0 - (1.0 - gv[:, None]) * (1.0 - gu[None, :])
    nx = GROOVE_DEPTH_CM * (1.0 - gv[:, None]) * du[None, :]
    ny = GROOVE_DEPTH_CM * dv[:, None] * (1.0 - gu[None, :])
    inverse_length = 1.0 / np.sqrt(nx * nx + ny * ny + 1.0)
    normal = np.empty((height, width, 3), dtype=np.uint8)
    normal[:, :, 0] = np.rint((nx * inverse_length + 1.0) * 127.5).astype(np.uint8)
    normal[:, :, 1] = np.rint((ny * inverse_length + 1.0) * 127.5).astype(np.uint8)
    normal[:, :, 2] = np.rint((inverse_length + 1.0) * 127.5).astype(np.uint8)
    # Existing Finish projection adds 0.5-glossiness. At glossiness=0.75,
    # these source values become ~0.252 on stone and ~0.70 at the joint.
    roughness = np.rint(128.0 + (242.0 - 128.0) * mask).astype(np.uint8)
    return normal, roughness


def validate_files(normal_path, roughness_path):
    """Check saved pixels, including the physical relief recovered from normals."""
    normal = np.asarray(Image.open(normal_path).convert("RGB"))
    roughness = np.asarray(Image.open(roughness_path).convert("L"))
    width, height = PIXELS
    assert normal.shape == (height, width, 3)
    assert roughness.shape == (height, width)
    assert tuple(normal[height // 2, width // 2]) == (128, 128, 255)
    assert int(roughness[height // 2, width // 2]) == 128
    assert np.array_equal(roughness[:, 0], roughness[:, -1])
    assert np.array_equal(roughness[0], roughness[-1])
    # OpenGL +V is upwards. The two image edges slope towards the same
    # boundary groove with opposite G signs. Unreal flips G once on import.
    assert int(normal[0, width // 2, 1]) > 128
    assert int(normal[-1, width // 2, 1]) < 128
    samples = 16
    row = normal[height // 2, :samples].astype(np.float64)
    # Encoded neutral R is128. Remove its half-code quantization bias before
    # integrating the slope, and include the zero-slope groove centre atU=0.
    slope = -(row[:, 0] - 128.0) / (row[:, 2] - 127.5)
    x = np.r_[0.0, (np.arange(samples) + 0.5) * PITCH_CM[0] / width]
    recovered = float(np.trapezoid(np.r_[0.0, slope], x))
    assert abs(recovered - GROOVE_DEPTH_CM) < 0.003, recovered
    # Roughness traces locate the entire groove, including its wrapping half.
    active = np.flatnonzero(roughness[height // 2] > 128)
    apparent_width_cm = len(active) * PITCH_CM[0] / width
    # The cosine's outer tail can round to neutral in one texel on each side.
    assert abs(apparent_width_cm - JOINT_WIDTH_CM) <= 2 * PITCH_CM[0] / width
    return {"recovered_groove_depth_cm": recovered,
            "roughness_support_width_cm": apparent_width_cm,
            "normal_convention": "OpenGL +Y; native import flips G exactly once"}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output-dir", type=Path, default=ROOT.parents[2] /
                        ".scratch/design-demo-parity/debug/floor-joints-audit")
    args = parser.parse_args()
    base = ROOT / "models" / "textures" / "ivory-stone-base.png"
    original_base_hash = sha256(base)
    args.output_dir.mkdir(parents=True, exist_ok=True)
    normal, roughness = technical_maps()
    normal_path = args.output_dir / NORMAL_FILE
    roughness_path = args.output_dir / ROUGHNESS_FILE
    Image.fromarray(normal).save(normal_path)
    Image.fromarray(roughness).save(roughness_path)
    validation = validate_files(normal_path, roughness_path)
    assert sha256(base) == original_base_hash
    metadata = {
        "source": "Original analytic technical maps; PDF page15/page16 inferred floor grid",
        "reference_status": "First physical candidate: pitch +/-15%, phase +/-20-30cm",
        "reference_audit": ".scratch/design-demo-parity/debug/floor-joints-audit/measurements-source13.json",
        "pitch_cm": list(PITCH_CM), "finish_offset_cm": list(FINISH_OFFSET_CM),
        "world_joint_phase_cm": [30.0, 70.0], "rotation_degrees": 0.0,
        "joint_width_cm": JOINT_WIDTH_CM, "groove_depth_cm": GROOVE_DEPTH_CM,
        "size_pixels": list(PIXELS), "normal_opengl": True,
        "roughness_source_stone": 128, "roughness_source_joint": 242,
        "finish_glossiness": 0.75,
        "base_sha256_unchanged": original_base_hash,
        "normal": {"file": NORMAL_FILE, "sha256": sha256(normal_path)},
        "roughness": {"file": ROUGHNESS_FILE, "sha256": sha256(roughness_path)},
        "validation": validation,
    }
    metadata_path = args.output_dir / METADATA_FILE
    metadata_path.write_text(json.dumps(metadata, indent=2) + "\n")
    print(json.dumps(metadata, indent=2))


if __name__ == "__main__":
    main()
