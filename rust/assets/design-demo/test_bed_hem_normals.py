import tempfile
import unittest
from pathlib import Path
from bed_hem_normals import repair_bed_hem_normals


class BedHemNormalContract(unittest.TestCase):
    def source(self, material="quilted_ivory_duvet", z=1.04):
        return (f"v 0 .5 {z}\nv 1 .5 {z}\nv 0 .6 {z}\n"
                "vt 0 0\nvt 1 0\nvt 0 1\nvn 0 0 -1\nvn 0 0 1\n"
                f"usemtl {material}\nf 1/1/1 2/2/2 3/3/2\n")

    def test_preserves_geometry_uv_and_correct_corner_references(self):
        with tempfile.TemporaryDirectory() as directory:
            path=Path(directory)/"bed.obj"
            original=self.source()
            path.write_text(original)
            report=repair_bed_hem_normals(path)
            result=path.read_text()
            self.assertEqual(report["corrected_triangles"],1)
            self.assertEqual(report["corrected_corners"],1)
            self.assertIn("f 1/1/3 2/2/2 3/3/2\n",result)
            for kind in ["v ","vt ","usemtl "]:
                self.assertEqual([line for line in original.splitlines() if line.startswith(kind)],
                                 [line for line in result.splitlines() if line.startswith(kind)])
            self.assertEqual(repair_bed_hem_normals(path)["corrected_corners"],0)
            self.assertEqual(path.read_text(),result)

    def test_other_materials_are_byte_preserved(self):
        with tempfile.TemporaryDirectory() as directory:
            path=Path(directory)/"bed.obj"
            raw=self.source("original_ivory_fabric").encode()
            path.write_bytes(raw)
            self.assertEqual(repair_bed_hem_normals(path)["corrected_corners"],0)
            self.assertEqual(path.read_bytes(),raw)

    def test_outside_approved_hem_fails_without_writing(self):
        with tempfile.TemporaryDirectory() as directory:
            path=Path(directory)/"bed.obj"
            raw=self.source(z=.4).encode()
            path.write_bytes(raw)
            with self.assertRaisesRegex(ValueError,"outside the approved foot hem"):
                repair_bed_hem_normals(path)
            self.assertEqual(path.read_bytes(),raw)


if __name__=="__main__":unittest.main()
