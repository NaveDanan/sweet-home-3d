import importlib.util
import pathlib
import sys
import tempfile
import types


sys.modules["unreal"] = types.ModuleType("unreal")
bootstrap_path = pathlib.Path(__file__).parents[1] / "Content" / "Python" / "bootstrap_project.py"
spec = importlib.util.spec_from_file_location("sh3d_unreal_bootstrap", bootstrap_path)
bootstrap = importlib.util.module_from_spec(spec)
spec.loader.exec_module(bootstrap)


def obj_counts(path):
    vertices = 0
    texture_coordinates = 0
    faces = 0
    with open(path, "r", encoding="utf-8") as source:
        for line in source:
            vertices += line.startswith("v ")
            texture_coordinates += line.startswith("vt ")
            faces += line.startswith("f ")
    return vertices, texture_coordinates, faces


def assert_surface_orientation(path, terrain=False):
    vertices = []
    faces = []
    for line in path.read_text().splitlines():
        fields = line.split()
        if fields[0] == 'v':
            vertices.append(tuple(map(float, fields[1:4])))
        elif fields[0] == 'f':
            faces.append([int(field.split('/')[0]) - 1 for field in fields[1:]])
    bad_faces = 0
    for face in faces:
        a, b, c = [vertices[index] for index in face]
        u = [b[i] - a[i] for i in range(3)]
        v = [c[i] - a[i] for i in range(3)]
        normal = [u[1]*v[2]-u[2]*v[1], u[2]*v[0]-u[0]*v[2], u[0]*v[1]-u[1]*v[0]]
        outward = normal[2] if terrain else sum(normal[i]*(a[i]+b[i]+c[i]) for i in range(3))
        bad_faces += outward < -0.001
    assert bad_faces == 0, f'{path.name}: {bad_faces} faces point inward or below the terrain'


with tempfile.TemporaryDirectory(prefix="sh3d-unreal-bootstrap-test-") as directory:
    directory = pathlib.Path(directory)
    terrain = directory / "terrain.obj"
    rock = directory / "rock.obj"
    bootstrap.generate_terrain_obj(terrain)
    bootstrap.generate_organic_obj(rock, "Rock", 100.0, 0.7)

    assert obj_counts(terrain) == (257 * 257, 257 * 257, 256 * 256 * 2)
    assert obj_counts(rock) == (33 * 64, 33 * 64, 32 * 64 * 2)
    assert_surface_orientation(terrain, terrain=True)
    assert_surface_orientation(rock)

print("Unreal bootstrap geometry verified")
