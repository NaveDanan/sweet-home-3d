from pathlib import Path
import tempfile
import unittest

from authored_emission import bind_authored_emission_modulation


class AuthoredEmissionTests(unittest.TestCase):
    def test_only_nonzero_generated_emitters_use_neutral_modulation(self):
        generic="newmtl imported_user_lamp\nKe 4 2.92 1.64\nmap_Ke colored.png\n\n"
        zero="newmtl fire_glow\nKe 0 0 0\nmap_Ke disabled.png\n\n"
        emitter=("newmtl warm_light\nKd 1 1 1\nKe 4 2.92 1.64\nPr .25\n"
                 "map_Kd texture.png\nmap_Ke old.png\nmap_Ke old.png\n\n")
        with tempfile.TemporaryDirectory() as directory:
            path=Path(directory)/"asset.mtl"
            path.write_text(generic+zero+emitter)
            report=bind_authored_emission_modulation(path)
            result=path.read_text()
            self.assertEqual(report,[{"material":"warm_light","authored_linear_hdr_rgb":[4,2.92,1.64]}])
            self.assertTrue(result.startswith(generic+zero))
            touched=result[len(generic+zero):]
            self.assertIn("Ke 4 2.92 1.64\n",touched)
            self.assertIn("Pr .25\nmap_Kd texture.png\n",touched)
            self.assertEqual(touched.count("map_Ke "),1)
            bind_authored_emission_modulation(path)
            self.assertEqual(path.read_text(),result)

    def test_invalid_generated_ke_leaves_file_unchanged(self):
        with tempfile.TemporaryDirectory() as directory:
            path=Path(directory)/"asset.mtl"
            source="newmtl warm_light\nKe 4 -1 2\nmap_Ke old.png\n"
            path.write_text(source)
            with self.assertRaises(ValueError):bind_authored_emission_modulation(path)
            self.assertEqual(path.read_text(),source)


if __name__=="__main__":unittest.main()
