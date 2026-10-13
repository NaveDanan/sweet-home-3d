# Car visibility correction

The cars looked cut off because the generated body side panels and one side's windows faced inward. Unreal correctly culled those surfaces. The same close-up camera reproduced the missing body using the previous fixture, then showed the complete car using the corrected asset. Site placement was unchanged.

Corrected face winding on the body, mirrored windows and wheels. Tires now have closed shoulders and planar sidewalls with inset alloy faces. Headlights and rear lights sit on the body, and the window pillar no longer extends above the cabin. No external model or additional texture is needed.

The Blender regression check runs the actual car generation function and checks exterior-facing body panels, side windows, tire sidewalls and cabin bounds. It failed on the old geometry and passes on the corrected geometry. Run it with:

```powershell
& 'D:/Program Files/Blender/blender.exe' --background --python-exit-code 1 --python rust/assets/surroundings/subron/verify_cars.py
```

Both front and rear captures passed the packaged renderer's acceptance checks at 1600 × 900 with 30 captured frames each. The rear view was also inspected through Computer Use. The current images are `rust/assets/surroundings/subron/preview-car-front.png` and `preview-car-rear.png`; the comparison before the fix is `rust/target/subron-car-before.session/visual-last.png`.

The final asset has 798,830 triangles, 28 material groups and 11 textures. This adds 1,400 triangles and 30,254 compressed bytes over the prior delivered asset. Cold scene projection took 323.82 ms in the final fixture export. Four targeted scene tests passed, including asset budgets and Site placement. The separate car regression check passed. The app build succeeded.

Only the car generator, its generated assets, regression check and documentation changed in this follow-up. The updated executable is `rust/target/debug/sh3d-subron-realistic.exe`. The user's open, unsaved home session was left running.

The final 30-second 1080p navigation run passed with 1,815 frame samples and a 16.76 ms p95. Full measurements are in `rust/target/subron-cars-final-navigation.json`.
