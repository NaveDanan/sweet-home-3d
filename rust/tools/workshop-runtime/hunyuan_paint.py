"""Full Paint 2.0 with CPU stage offload for the workshop's 12 GB profile.

Uses the installed Tencent implementation for multiview diffusion and baking.
Adapters address the pinned portable loader's safetensors and Diffusers device
handling. This is RGB texture synthesis; it does not infer PBR material maps.
"""
import gc
import json
import os
import random


def paint(runtime, job, settings, report):
    import numpy as np
    import torch
    import trimesh
    from PIL import Image
    from accelerate import init_empty_weights
    from safetensors.torch import load_file
    from diffusers import AutoencoderKL, EulerAncestralDiscreteScheduler, UNet2DConditionModel
    from transformers import CLIPImageProcessor, CLIPTextModel, CLIPTokenizer
    from hy3dgen.texgen.pipelines import Hunyuan3DPaintPipeline, Hunyuan3DTexGenConfig
    from hy3dgen.texgen.differentiable_renderer.mesh_render import MeshRender
    from hy3dgen.texgen.utils.dehighlight_utils import Light_Shadow_Remover
    from hy3dgen.texgen.utils.multiview_utils import Multiview_Diffusion_Net
    from hy3dgen.texgen.hunyuanpaint.pipeline import HunyuanPaintPipeline
    from hy3dgen.texgen.hunyuanpaint.unet.modules import UNet2p5DConditionModel
    from hy3dgen.shapegen import FaceReducer

    paint_dir = runtime / "models/Hunyuan3D-2/hunyuan3d-paint-v2-0"
    delight_dir = runtime / "models/Hunyuan3D-2/hunyuan3d-delight-v2-0"
    atlas = settings["texture_size"]
    config = Hunyuan3DTexGenConfig(str(delight_dir), str(paint_dir), "hunyuan3d-paint-v2-0")
    config.device = "cpu"
    config.render_size = atlas
    config.texture_size = atlas
    report("texture", "Loading full texture models")
    delight = Light_Shadow_Remover(config)
    unet_config = json.loads((paint_dir / "unet/config.json").read_text())
    with init_empty_weights():
        unet = UNet2p5DConditionModel(UNet2DConditionModel.from_config(unet_config))
    state = load_file(str(paint_dir / "unet/diffusion_pytorch_model.safetensors"), device="cpu")
    unet.load_state_dict(state, strict=True, assign=True)
    del state
    unet.to(dtype=torch.float16).eval()
    vae = AutoencoderKL.from_pretrained(str(paint_dir / "vae"), torch_dtype=torch.float16,
                                       local_files_only=True, use_safetensors=True)
    text_encoder = CLIPTextModel.from_pretrained(str(paint_dir / "text_encoder"),
                                               torch_dtype=torch.float16, local_files_only=True)
    tokenizer = CLIPTokenizer.from_pretrained(str(paint_dir / "tokenizer"), local_files_only=True)
    feature_extractor = CLIPImageProcessor.from_pretrained(str(paint_dir / "feature_extractor"), local_files_only=True)
    scheduler = EulerAncestralDiscreteScheduler.from_pretrained(str(paint_dir / "scheduler"), timestep_spacing="trailing")
    pipeline = HunyuanPaintPipeline(vae=vae, text_encoder=text_encoder, tokenizer=tokenizer, unet=unet,
        scheduler=scheduler, feature_extractor=feature_extractor, safety_checker=None)
    original_encode = pipeline.encode_prompt

    def encode_on_one_device(*values, **kwargs):
        # Custom Paint disables Diffusers CFG while encoding, then constructs
        # its own CFG batch. Supplied negative embeddings otherwise stay on CPU.
        positive, negative = original_encode(*values, **kwargs)
        if negative is not None:
            negative = negative.to(device=positive.device, dtype=positive.dtype)
        return positive, negative

    pipeline.encode_prompt = encode_on_one_device
    delight.device = "cuda"
    for model in [delight.pipeline, pipeline]:
        model.vae.enable_slicing()
        model.set_progress_bar_config(disable=True)
        model.enable_model_cpu_offload(device="cuda")

    class ConfiguredPipeline:
        # Diffusers accepts a CPU noise generator with a CUDA execution device.
        device = torch.device("cpu")

        def __getattr__(self, name):
            return getattr(pipeline, name)

        def __call__(self, *values, **kwargs):
            seed = settings["seed"]
            random.seed(seed)
            np.random.seed(seed % (2**32))
            torch.manual_seed(seed)
            kwargs["num_inference_steps"] = settings["texture_steps"]
            kwargs["generator"] = torch.Generator(device="cpu").manual_seed(seed)
            def step_callback(_pipeline, step, _time, tensors):
                report("texture", "Generating appearance from the photos", step + 1, settings["texture_steps"])
                return tensors
            kwargs["callback_on_step_end"] = step_callback
            return pipeline(*values, **kwargs)

    multiview = Multiview_Diffusion_Net.__new__(Multiview_Diffusion_Net)
    multiview.device, multiview.view_size = "cuda", 512
    multiview.pipeline = ConfiguredPipeline()

    class Stage:
        def __init__(self, wrapped, detail):
            self.wrapped, self.detail = wrapped, detail

        def __call__(self, *values, **kwargs):
            report("texture", self.detail)
            result = self.wrapped(*values, **kwargs)
            self.wrapped.pipeline.maybe_free_model_hooks()
            return result

    worker = Hunyuan3DPaintPipeline.__new__(Hunyuan3DPaintPipeline)
    worker.config = config
    worker.render = MeshRender(default_resolution=atlas, texture_size=atlas)
    worker.models = {"delight_model": Stage(delight, "Balancing lighting in the references"),
                     "multiview_model": Stage(multiview, "Generating texture views")}
    gc.collect()
    torch.cuda.empty_cache()
    mesh = trimesh.load(str(job / "shape.glb"), force="mesh", process=False)
    report("texture", "Preparing the mesh for texture baking")
    # UV unwrap complexity grows steeply with face count. Keep shelves and
    # other disconnected components, but bound the surface before unwrapping.
    mesh = FaceReducer()(mesh, max_facenum=min(100_000, settings["face_budget"]))
    references = [Image.open(job / view["path"]).convert("RGBA") for view in settings["images"]]
    with torch.inference_mode():
        result = worker(mesh, references)
    report("decoding", "Saving the textured model")
    result.visual.material = trimesh.visual.material.PBRMaterial(
        baseColorTexture=result.visual.material.image, baseColorFactor=[255,255,255,255],
        metallicFactor=0.0, roughnessFactor=1.0, alphaMode="OPAQUE")
    result.export(str(job / "model.glb"))
    torch.cuda.synchronize()
