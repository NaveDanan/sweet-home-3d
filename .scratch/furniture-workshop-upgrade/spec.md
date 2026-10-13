# Furniture Workshop model and pipeline upgrade

Status: ready-for-human

Use the strongest local image-to-3D configuration that is practical on the
RTX 3080 Ti with 12 GB VRAM. Compare the existing mini-Turbo output against
full TRELLIS.2 4B and full Hunyuan 2mv with Paint using the supplied cabinet views.

The workflow accepts one to five views of the same object, permits cropping
annotations before inference, generates UV textures, and retains the original
PBR GLB. Optional measured dimensions set the finished Furniture Catalog size.
The reference cabinet is 80 cm wide, 66 cm deep and 270 cm tall.

One **Add to furniture** action creates a portable SH3F library and adds the
piece to the Furniture Catalog. The SH3F contains OBJ/MTL/PNG for compatibility
and the original GLB for preservation. Inference cancellation kills the owned
process and releases GPU memory. No untextured result may masquerade as
completed neural texturing.

Validation includes real single-view and multiview inference, measured VRAM,
visual checks from several angles, exact dimensions, and SH3F import with
embedded textures. Full FP16 is preferred if it fits; quantization is a
measured fallback, not an assumed requirement. Model and runtime versions,
settings, limitations and test results must be recorded.

Research: [model-research.md](model-research.md).

Decision and validation: [validation.md](validation.md).
