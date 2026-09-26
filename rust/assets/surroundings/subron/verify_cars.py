"""Check exterior visibility of the actual generated car. Run with Blender -b -P."""
from pathlib import Path
import bpy
from mathutils import Vector

source = Path(__file__).with_name('build.py')
namespace = {'__file__': str(source)}
exec(compile(source.read_text().split('# Continuous flat terrain:')[0], str(source), 'exec'), namespace)
namespace['car'](0, 0)
vertices, faces, slots = (namespace[k] for k in ('vertices', 'faces', 'slots'))
failures = []

for index, face in enumerate(faces):
    points = [Vector(vertices[i]) for i in face]
    center = sum(points, Vector()) / len(points)
    normal = (points[1] - points[0]).cross(points[2] - points[0]).normalized()
    material = namespace['materials'][slots[index]]
    # Body panels and side windows must be visible from outside the vehicle.
    if index < 50:
        outward = center - Vector((0, max(-1.9, min(1.7, center.y)), .60))
        if normal.dot(outward) < -0.01:
            failures.append(f'body panel {index} faces inward')
    if material == namespace['glass'] and abs(center.x) > .5:
        if normal.x * center.x <= 0:
            failures.append(f'side window {index} faces inward')
    if material == namespace['dark'] and any(abs(p.x) > .68 and p.z > 1.40 for p in points):
        failures.append(f'window pillar {index} protrudes beyond the cabin')
    # Tire sidewall triangles lie on a constant X plane at either outer wheel.
    if material == namespace['dark'] and len(points) == 3 and abs(center.x) > .90:
        if max(p.x for p in points) - min(p.x for p in points) < .006:
            if normal.x * center.x <= 0:
                failures.append(f'wheel sidewall {index} faces inward')

assert not failures, '\n'.join(failures)
print(f'CAR VISIBILITY PASS: {len(faces)} faces, exterior body, windows and wheel sidewalls')
