"""Contract tests for colour encoding and selective material UV projection."""
from pathlib import Path
import tempfile
import unittest

from bedroom_fabric import calibrate_bedroom_fiber_uv,linear_to_srgb


class BedroomFabricTests(unittest.TestCase):
    def test_linear_reflectance_encodes_for_srgb_decode(self):
        import numpy as np
        linear=np.array([0,.002,.016,.132,.456,.798,1])
        encoded=linear_to_srgb(linear)
        decoded=np.where(encoded<=.04045,encoded/12.92,((encoded+.055)/1.055)**2.4)
        np.testing.assert_allclose(decoded,linear,atol=1e-12)
        self.assertGreater(encoded[4],linear[4])

    def test_shared_uv_does_not_change_untextured_material(self):
        source=("v 0 0 0\nv 1 0 0\nv 0 1 0\nvt 0 0\nvt .55 0\nvt 0 .55\n"
                "vn 0 0 1\nusemtl white_bed_linen\nf 1/1/1 2/2/1 3/3/1\n"
                "usemtl quilted_ivory_duvet\nf 1/1/1 2/2/1 3/3/1\n")
        with tempfile.TemporaryDirectory() as directory:
            path=Path(directory)/"bed.obj"
            path.write_text(source)
            report=calibrate_bedroom_fiber_uv(path,"upholstered_bed")
            self.assertEqual(report["appended_uv_records"],3)
            changed=path.read_text()
            faces=[line for line in changed.splitlines() if line.startswith("f ")]
            self.assertEqual(faces[0],"f 1/1/1 2/2/1 3/3/1")
            self.assertIn("usemtl quilted_ivory_duvet\nf 1/4/1 2/5/1 3/6/1",changed)
            self.assertIn("vt 5.2 0",changed)
            self.assertEqual(calibrate_bedroom_fiber_uv(path,"upholstered_bed")["changed_uv_records"],0)
            self.assertEqual(path.read_text(),changed)

    def test_other_models_keep_all_bytes(self):
        with tempfile.TemporaryDirectory() as directory:
            path=Path(directory)/"rug.obj"
            source=b"# deliberate macro pattern\r\nvt .55 .55\r\n"
            path.write_bytes(source)
            calibrate_bedroom_fiber_uv(path,"ivory_rug")
            self.assertEqual(path.read_bytes(),source)

    def test_invalid_indices_leave_file_unchanged(self):
        with tempfile.TemporaryDirectory() as directory:
            path=Path(directory)/"bed.obj"
            source="vt 0 0\nusemtl quilted_ivory_duvet\nf 1/9/1 2/1/1 3/1/1\n"
            path.write_text(source)
            with self.assertRaises(ValueError):calibrate_bedroom_fiber_uv(path,"upholstered_bed")
            self.assertEqual(path.read_text(),source)


if __name__=="__main__":unittest.main()
