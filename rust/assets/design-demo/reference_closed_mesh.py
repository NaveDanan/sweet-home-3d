"""Closed chamfered boxes with outward normals and manifold-volume validation."""
import numpy as np

def closed_box(name, bounds, material, bevel=0.0):
    lo, hi = np.asarray(bounds[:3], float), np.asarray(bounds[3:], float)
    assert np.isfinite([lo, hi]).all() and (hi > lo).all()
    center, half = (lo + hi) / 2, (hi - lo) / 2
    if bevel:
        assert 0 < bevel < min(half)
        points = []
        for sx in [-1, 1]:
            for sy in [-1, 1]:
                for sz in [-1, 1]:
                    signs = np.array([sx, sy, sz])
                    for axis in range(3):
                        p = half.copy() - bevel
                        p[axis] += bevel
                        points.append(center + signs * p)
        points = np.asarray(points)
        planes = []
        for axis in range(3):
            for sign in [-1, 1]:
                n = np.zeros(3); n[axis] = sign
                planes.append((n, half[axis]))
        for axes in [(0, 1), (0, 2), (1, 2)]:
            for a in [-1, 1]:
                for b in [-1, 1]:
                    n = np.zeros(3); n[axes[0]] = a; n[axes[1]] = b
                    planes.append((n, half[list(axes)].sum() - bevel))
        for sx in [-1, 1]:
            for sy in [-1, 1]:
                for sz in [-1, 1]:
                    planes.append((np.array([sx, sy, sz]), half.sum() - 2*bevel))
        faces = []
        for normal, distance in planes:
            ids = np.where(abs((points - center) @ normal - distance) < 1e-7)[0]
            assert len(ids) in [3, 4, 8]
            n = normal / np.linalg.norm(normal)
            seed = np.eye(3)[np.argmin(abs(n))]
            u = np.cross(seed, n); u /= np.linalg.norm(u)
            v = np.cross(n, u)
            p = points[ids] - points[ids].mean(0)
            ids = ids[np.argsort(np.arctan2(p @ v, p @ u))]
            faces.extend([[int(ids[0]), int(ids[i]), int(ids[i + 1])] for i in range(1, len(ids) - 1)])
    else:
        x0, y0, z0 = lo; x1, y1, z1 = hi
        points = np.array([[x0,y0,z0],[x1,y0,z0],[x1,y1,z0],[x0,y1,z0],
                           [x0,y0,z1],[x1,y0,z1],[x1,y1,z1],[x0,y1,z1]])
        faces = [[0,3,2],[0,2,1],[4,5,6],[4,6,7],[0,1,5],[0,5,4],
                 [1,2,6],[1,6,5],[2,3,7],[2,7,6],[3,0,4],[3,4,7]]
    triangles = np.asarray(faces)
    crosses = np.cross(points[triangles[:,1]] - points[triangles[:,0]],
                       points[triangles[:,2]] - points[triangles[:,0]])
    volume = np.einsum('ij,ij->i', points[triangles[:,0]],
                      np.cross(points[triangles[:,1]], points[triangles[:,2]])).sum()/6
    edges = {}
    for tri in triangles:
        for a, b in zip(tri, np.roll(tri, -1)):
            k = tuple(sorted((int(a), int(b)))); edges[k] = edges.get(k, 0) + 1
    assert np.isfinite(crosses).all() and (np.linalg.norm(crosses, axis=1) > 0).all()
    assert set(edges.values()) == {2} and volume > 0, (name, sorted(set(edges.values())), volume)
    return dict(name=name, vertices=points, faces=triangles, material=material,
                      signed_volume_cm3=float(volume), bevel_cm=bevel)
