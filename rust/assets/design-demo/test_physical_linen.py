import tempfile
import unittest
from pathlib import Path

from physical_linen import (TILE_METRES, WHITE_FILE, apply_physical_linen,
                            calibrate_physical_linen_uv, bind_physical_linen)


class PhysicalLinenTests(unittest.TestCase):
    def test_anisotropic_home_scale_preserves_physical_tile_and_other_faces(self):
        # OBJ is X, height Y, depth Z. Source 1 x 1 x 1 becomes Home 2 x .5 x 3.
        text = ("v 0 0 0\nv 1 0 0\nv 0 1 0\nv 0 0 -1\n"
                "vt 0 0\nvt .55 0\nvt 0 .55\nvn 0 0 1\n"
                "usemtl cloth\nf 1/1/1 2/2/1 3/3/1\n"
                "usemtl wood\nf 1/1/1 2/2/1 3/3/1\n")
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "probe.obj"
            path.write_text(text)
            result = calibrate_physical_linen_uv(path, "probe", (200, 50, 300), {"cloth"})
            output = path.read_text()
            self.assertEqual(result["source_to_home_scale_xyz"], [2, .5, 3])
            self.assertEqual(result["changed_faces"], 1)
            self.assertIn("usemtl wood\nf 1/1/1 2/2/1 3/3/1", output)
            self.assertEqual([line for line in output.splitlines() if line.startswith(("v ", "vn "))],
                             [line for line in text.splitlines() if line.startswith(("v ", "vn "))])
            uv = [tuple(map(float, line.split()[1:])) for line in output.splitlines() if line.startswith("vt ")]
            self.assertAlmostEqual(uv[4][0] * TILE_METRES[0], 2)
            self.assertAlmostEqual(uv[5][1] * TILE_METRES[1], 3)
            self.assertTrue(calibrate_physical_linen_uv(path, "probe", (200, 50, 300), {"cloth"})["already_calibrated"])
            self.assertEqual(path.read_text(), output)
            with self.assertRaises(ValueError):
                calibrate_physical_linen_uv(path, "probe", (201, 50, 300), {"cloth"})

    def test_unit_colour_tile_keeps_kd_ke_and_unselected_material_exact(self):
        text = ("newmtl white_bed_linen\nKd .88 .86 .80\nKe 0 0 0\nPr .92\n"
                "newmtl wood\nKd .4 .2 .1\nmap_Kd wood.png\nmap_Bump old-normal.png\n")
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "upholstered_bed.mtl"
            path.write_text(text)
            bind_physical_linen(path, "upholstered_bed")
            output = path.read_text()
            self.assertIn("Kd .88 .86 .80\nKe 0 0 0\nPr .92", output)
            self.assertIn(f"map_Kd textures/{WHITE_FILE}", output)
            self.assertEqual(output.split("newmtl wood", 1)[1], text.split("newmtl wood", 1)[1])
            bind_physical_linen(path, "upholstered_bed")
            self.assertEqual(output, path.read_text())

    def test_unlisted_models_are_untouched(self):
        with tempfile.TemporaryDirectory() as directory:
            obj, mtl = Path(directory) / "living.obj", Path(directory) / "living.mtl"
            obj.write_text("unparsed untouched\n")
            mtl.write_text("newmtl original_ivory_fabric\nmap_Bump old.png\n")
            apply_physical_linen(directory, "living")
            self.assertEqual(obj.read_text(), "unparsed untouched\n")
            self.assertEqual(mtl.read_text(), "newmtl original_ivory_fabric\nmap_Bump old.png\n")


if __name__ == "__main__":
    unittest.main()
