"""Local full Hunyuan worker. Each invocation owns a single model stage.

The models and their Python runtime are installed at pinned revisions by setup.
No prompt or measured size is invented as an image-model conditioning input.
"""
import argparse
import json
import os
from pathlib import Path
import sys
import time


def report(stage, detail, step=None, total=None):
    print("WORKSHOP " + json.dumps(dict(stage=stage, detail=detail, step=step, total=total)), flush=True)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--runtime", type=Path, required=True)
    parser.add_argument("--job", type=Path, required=True)
    parser.add_argument("--stage", choices=["prepare", "shape", "paint"], required=True)
    args = parser.parse_args()
    args.runtime, args.job = args.runtime.resolve(), args.job.resolve()
    sys.path.insert(0, str(args.runtime / "Hunyuan3D-2"))
    os.environ["HF_HUB_OFFLINE"] = "1"
    os.environ["TRANSFORMERS_OFFLINE"] = "1"
    os.environ["TOKENIZERS_PARALLELISM"] = "false"
    config = json.loads((args.job / "generation.json").read_text(encoding="utf-8"))
    from PIL import Image

    if args.stage == "prepare":
        from rembg import new_session, remove
        # Matting is cheap enough on CPU and leaves the GPU free of ORT caches.
        session = new_session("u2net", providers=["CPUExecutionProvider"])
        for index, view in enumerate(config["images"]):
            report("preparing", "Removing photo backgrounds for review", index, len(config["images"]))
            photo = Image.open(args.job / view["path"]).convert("RGBA")
            # Respect an existing matte instead of erasing glass/pale parts again.
            if photo.getextrema()[3][0] == 255:
                photo = remove(photo, session=session)
            photo.save(args.job / f"cutout-{index}.png")
        return

    import torch
    if not torch.cuda.is_available():
        raise RuntimeError("CUDA is required for full Hunyuan generation")
    torch.cuda.reset_peak_memory_stats()
    started = time.monotonic()
    if args.stage == "shape":
        from hy3dgen.shapegen import Hunyuan3DDiTFlowMatchingPipeline
        images = {}
        for index, view in enumerate(config["images"]):
            role = view["view"]
            if len(config["images"]) == 1:
                role = "front"
            if role == "reference":
                continue
            if role in images:
                raise ValueError(f"Duplicate {role} photo")
            photo = Image.open(args.job / view["path"]).convert("RGBA")
            # Explicit RGBA avoids another automatic segmentation pass.
            images[role] = photo
        if not images:
            raise ValueError("Select a front photo for shape generation")
        report("geometry", "Loading full multiview shape model")
        pipe = Hunyuan3DDiTFlowMatchingPipeline.from_pretrained(
            str(args.runtime / "models/Hunyuan3D-2mv"), subfolder="hunyuan3d-dit-v2-mv",
            device="cpu", use_safetensors=True, variant="fp16")
        # This runtime's CPU constructor does not populate the components map.
        pipe.components = {name: getattr(pipe, name) for name in ["conditioner", "model", "vae"]}
        pipe.enable_model_cpu_offload()
        pipe.device = torch.device("cuda")
        resolution = {"Coarse": 256, "Standard": 384, "High": 512}[config["quality"]]
        steps = config["geometry_steps"]
        def callback(step, _timestep, _outputs):
            report("geometry", "Generating geometry from the labeled views", step + 1, steps)
        with torch.inference_mode():
            mesh = pipe(image=images, num_inference_steps=steps, guidance_scale=config["guidance"],
                octree_resolution=resolution, num_chunks=20000, callback=callback, callback_steps=1,
                generator=torch.Generator(device="cuda").manual_seed(config["seed"]))[0]
        mesh.export(args.job / "shape.glb")
        report("geometry", "Geometry complete; releasing the shape model")
    else:
        # A fresh process guarantees that shape weights are gone before Paint.
        from paint import paint
        paint(args.runtime, args.job, config, report)
    stats = dict(stage=args.stage, elapsed_seconds=time.monotonic()-started,
        peak_torch_reserved_mib=torch.cuda.max_memory_reserved()/1024**2,
        peak_torch_allocated_mib=torch.cuda.max_memory_allocated()/1024**2)
    (args.job / f"{args.stage}-stats.json").write_text(json.dumps(stats, indent=2), encoding="utf-8")


if __name__ == "__main__":
    main()
