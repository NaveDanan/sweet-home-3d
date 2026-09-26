# Use Unreal for the Live 3D Viewport

On Windows, use a separately packaged and embedded Unreal Engine process as the primary Live 3D Viewport, while the host remains authoritative for the Home Model, camera, hit-testing, selection, and editing. Keep wgpu synchronized but idle so it can display immediately during Unreal startup or failure; retain it as the normal renderer on unsupported platforms, and leave photo and video output unchanged. This boundary provides hardware ray-traced presentation without making editing availability depend on Unreal process health.
