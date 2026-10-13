# 04: Panoramic lenses through cube faces

**What to build:** Render six 90-degree faces through the viewer and
reproject them into Fisheye and Spherical images in Rust, matching the
SunFlow mapping used by `sh3d-photo`.

**Blocked by:** 02.

**Status:** open

- [ ] Fisheye output matches the CPU renderer's mapping within one pixel.
- [ ] Spherical output wraps seamlessly at the horizontal edges.
