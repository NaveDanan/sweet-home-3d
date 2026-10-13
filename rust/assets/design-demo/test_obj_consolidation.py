"""Regression contracts for text-only render-section consolidation."""
from collections import defaultdict
from pathlib import Path
import sys
import tempfile
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parent))
from obj_consolidation import consolidate_obj


def contract(text):
    declarations = []
    faces = defaultdict(list)
    material, smoothing = None, "s off"
    for line in text.splitlines():
        kind = line.split()[0] if line.split() else ""
        if kind in {"v", "vt", "vn"}:
            declarations.append(line)
        elif kind == "usemtl":
            material = line.removeprefix("usemtl ")
        elif kind == "s":
            smoothing = line
        elif kind == "f":
            faces[material].append((smoothing, line))
    return declarations, {m:sorted(f) for m,f in faces.items()}


class Consolidation(unittest.TestCase):
    def test_preserves_every_attribute_face_material_and_smoothing(self):
        source = """# Original evaluated exporter output
mtllib model.mtl
o first
v 0.000000 0.000000 0.000000
v 1.000000 0.000000 0.000000
v 0.000000 1.000000 0.000000
vt 0.125000 0.750000
vt 0.875000 0.750000
vt 0.125000 0.250000
vn 0.0031 0.0027 0.9999
usemtl ivory
s 1
f 1/1/1 2/2/1 3/3/1
usemtl bronze
s off
f 1/1/1 3/3/1 2/2/1
o second
usemtl ivory
s off
f 3/3/1 2/2/1 1/1/1
"""
        with tempfile.TemporaryDirectory() as temporary:
            path = Path(temporary)/"model.obj"
            path.write_text(source)
            self.assertEqual(consolidate_obj(path,"model"),2)
            output = path.read_text()
            self.assertEqual(contract(source),contract(output))
            self.assertEqual(output.count("\no "),1)
            self.assertEqual(output.count("usemtl ivory"),1)
            self.assertIn("mtllib model.mtl",output)
            consolidate_obj(path,"model")
            self.assertEqual(output,path.read_text())

    def test_relative_invalid_or_nonmesh_records_leave_source_unchanged(self):
        for face in ["f -1 -2 -3", "f 2 3 4", "l 1 2"]:
            with self.subTest(face=face), tempfile.TemporaryDirectory() as temporary:
                path = Path(temporary)/"model.obj"
                source = "v 0 0 0\nv 1 0 0\nv 0 1 0\n"+face+"\n"
                path.write_text(source)
                with self.assertRaises(ValueError):
                    consolidate_obj(path,"model")
                self.assertEqual(source,path.read_text())


if __name__ == "__main__":
    unittest.main()
