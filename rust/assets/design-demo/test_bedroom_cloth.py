import math
import unittest
from collections import Counter

from bedroom_cloth import cloth_surface, closed_cloth_mesh, duvet_height, pillow_point


class BedroomClothTests(unittest.TestCase):
    def test_runner_exposes_white_foot_and_still_hangs_at_the_sides(self):
        runner = cloth_surface(2.10,-.98,-.35,.23,runner=True)
        duvet = cloth_surface(2.094,-.97,.73,.175)
        for u in [-.7,-.3,0,.3,.7]:
            x,y,z = runner(u,1)
            self.assertGreater(z, duvet_height(x,y))
            self.assertGreater(z,.60)
            self.assertAlmostEqual(y,-.98)
        self.assertLess(duvet(0,1)[2],.50)
        self.assertLess(runner(1,.5)[2],.40)
        self.assertLess(runner(-1,.5)[2],.40)

    def test_cloth_shells_are_closed_with_consistent_edge_orientation(self):
        for surface in [cloth_surface(2.094,-.97,.73,.175),
                        cloth_surface(2.10,-.98,-.35,.23,runner=True)]:
            vertices,faces,rim = closed_cloth_mesh(surface,24,20)
            self.assertTrue(all(math.isfinite(value) for point in vertices for value in point))
            edges = Counter((a,b) for face in faces for a,b in zip(face,face[1:]+face[:1]))
            self.assertTrue(all(count == 1 and edges[(b,a)] == 1 for (a,b),count in edges.items()))
            self.assertGreater(rim,0)
            for face in faces:
                a,b,c = [vertices[i] for i in face[:3]]
                ab,ac = [b[i]-a[i] for i in range(3)],[c[i]-a[i] for i in range(3)]
                cross = [ab[1]*ac[2]-ab[2]*ac[1],ab[2]*ac[0]-ab[0]*ac[2],ab[0]*ac[1]-ab[1]*ac[0]]
                self.assertGreater(sum(value*value for value in cross),1e-24)

    def test_sewn_pillow_retains_its_author_bounds_without_periodic_boundary_wave(self):
        points = [pillow_point(2*i/48-1,2*j/36-1,front,.79,.55)
                  for front in [True,False] for j in range(37) for i in range(49)]
        self.assertTrue(all(math.isfinite(value) for point in points for value in point))
        self.assertAlmostEqual(max(p[0] for p in points)-min(p[0] for p in points),.79)
        self.assertAlmostEqual(max(p[2] for p in points)-min(p[2] for p in points),.55)
        self.assertLess(pillow_point(0,0,True,.79,.55)[1],-.075)
        self.assertGreater(pillow_point(0,0,False,.79,.55)[1],.055)


if __name__ == '__main__':
    unittest.main()
