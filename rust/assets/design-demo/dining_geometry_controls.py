"""Isolated Source17-style chandelier/stool authoring controls.

Pure geometry/PBR references; never edits images. Source Home envelopes are
fixed. Control A preserves the exact original chandelier materials and paths.
Control B adds explicitly inferred interleaved paths and an 8mm luminous core.
Reusable entry points write only the caller's output directory.
"""
from pathlib import Path
from collections import defaultdict
import hashlib
import json
import math

import numpy as np

NECK_SOURCE_SHA = "bd34720ea5a3f613cbc9c464769482e8d99098e142fd4aa9dc58087716652805"
STOOL_SOURCE_SHA = "2f74d0c8b79ad5c5ff3195b8b82c949b8a55bd8cab673c5f413b6ee1bb50a759"
NECK_MTL_SOURCE_SHA = "555d6b038a85646bfed3ace1b51eb0a51f77e3d907825d81301ae2dfb8b564a9"
STOOL_MTL_SOURCE_SHA = "93a38e3dc6e18f834b94caf8dbc79d40e0e14f923571d2393b1e7b589593c34b"
NECK_OUTPUT_SHA = {
    "a": "aca025746cc77a01f8ae1dc80eeab784da4eb08b7fab0f83c2b1c8b7d7a6b27c",
    "b": "763dd92087f1f4d0af7c3edc7fad07d0b2af64496d93918581cc6670630580cd",
}
STOOL_OUTPUT_SHA = "6735f001297857900b92fb5c572874b3c9df7b56636fb1bf945f10338cbcad73"
NECK_MTL_OUTPUT_SHA = {"a": NECK_MTL_SOURCE_SHA,
    "b": "29b11b21165fb30f43ed00b49aa9c368c96fd2abd046abe36bdbcbed9f2c7c68"}
STOOL_MTL_OUTPUT_SHA = "a0135214be00248c0230e2f8643c0dbc900ec035ed1b69557dd66b792c3c48d2"
NECK_HOME_CM = np.array([190., 460., 190.])  # OBJ X, height Y, plan depth Z.
STOOL_HOME_CM = np.array([55., 100., 55.])
NECK_BEAD_LENGTH_CM = 4.5
NECK_BEAD_DIAMETER_CM = 6.5
NECK_TARGET_PITCH_CM = 5.0
FIXING_CLEARANCE_CM = 14.0
CORE_DIAMETER_CM = .8
CORE_EMISSION_LINEAR = (4.0, 3.6, 2.7)  # Inferred control B, not measured radiance.


def sha(data):
    return hashlib.sha256(data).hexdigest()


def parse(data):
    lines = data.decode().splitlines()
    vertices, normals, uvs, faces = [], [], [], []
    material = None
    for line in lines:
        words = line.split()
        if not words:
            continue
        if words[0] == "v": vertices.append(tuple(map(float, words[1:4])))
        elif words[0] == "vn": normals.append(tuple(map(float, words[1:4])))
        elif words[0] == "vt": uvs.append(tuple(map(float, words[1:3])))
        elif words[0] == "usemtl": material = " ".join(words[1:])
        elif words[0] == "f":
            corners = [tuple(map(int, w.split("/"))) for w in words[1:]]
            assert len(corners) == 3 and all(len(c) == 3 and min(c) > 0 for c in corners)
            faces.append((material, corners, line))
    return lines, np.asarray(vertices), np.asarray(normals), np.asarray(uvs), faces


def unit(value):
    value = np.asarray(value, float)
    length = np.linalg.norm(value)
    assert length > 1e-12
    return value / length


class Mesh:
    def __init__(self):
        self.positions, self.normals, self.uvs, self.faces = [], [], [], []

    def triangle(self, points, material, outward=None, normals=None, uvs=None):
        points = np.asarray(points, float)
        cross = np.cross(points[1] - points[0], points[2] - points[0])
        assert np.linalg.norm(cross) > 1e-10
        geometric = unit(cross)
        if outward is not None and np.dot(geometric, outward) < 0:
            points = points[[0, 2, 1]]
            geometric = -geometric
            if normals is not None: normals = np.asarray(normals)[[0, 2, 1]]
            if uvs is not None: uvs = np.asarray(uvs)[[0, 2, 1]]
        if normals is None: normals = [geometric] * 3
        if uvs is None: uvs = [(0., 0.)] * 3
        corners = []
        for p, n, uv in zip(points, normals, uvs):
            self.positions.append(tuple(p)); self.normals.append(tuple(unit(n))); self.uvs.append(tuple(uv))
            count = len(self.positions)
            corners.append((count, count, count))
        self.faces.append((material, corners))

    def quad(self, points, material, outward=None):
        self.triangle([points[0], points[1], points[2]], material, outward)
        self.triangle([points[0], points[2], points[3]], material, outward)

    def obj(self, mtl_name, world_to_raw=None):
        positions = np.asarray(self.positions)
        normals = np.asarray(self.normals)
        if world_to_raw is None:
            positions = positions / 100  # Final centimetres to OBJ metres.
        else:
            minimum, span, dimensions = world_to_raw
            positions = (positions + np.array([dimensions[0] / 2, 0, dimensions[2] / 2])) * span / dimensions + minimum
            normals = normals / (span / dimensions)
            normals /= np.linalg.norm(normals, axis=1)[:, None]
        positions[abs(positions) < 1e-12] = 0
        lines = ["# Original scoped physical geometry control", "mtllib " + mtl_name]
        for tag, rows in (("v", positions), ("vt", self.uvs), ("vn", normals)):
            lines += [tag + " " + " ".join(format(float(v), ".9g") for v in row) for row in rows]
        active = None
        material_order=list(dict.fromkeys(material for material,_ in self.faces))
        ordered=[face for material in material_order for face in self.faces if face[0]==material]
        for material, corners in ordered:
            if material != active:
                lines.append("usemtl " + material); active = material
            lines.append("f " + " ".join("/".join(map(str, c)) for c in corners))
        return ("\n".join(lines) + "\n").encode()


def capped_path(mesh, points, radius, material, facets=8):
    points = np.asarray(points, float)
    rings = []
    for i, point in enumerate(points):
        tangent = unit(points[min(i + 1, len(points) - 1)] - points[max(i - 1, 0)])
        axis = np.eye(3)[np.argmin(abs(tangent))]
        a, b = unit(np.cross(tangent, axis)), None
        b = np.cross(tangent, a)
        rings.append([point + radius * (a * math.cos(j * math.tau / facets) + b * math.sin(j * math.tau / facets)) for j in range(facets)])
    for i in range(len(rings) - 1):
        for j in range(facets):
            k = (j + 1) % facets
            outward = (rings[i][j] + rings[i][k]) / 2 - points[i]
            mesh.quad([rings[i][j], rings[i][k], rings[i + 1][k], rings[i + 1][j]], material, outward)
    for ring, centre, direction in ((rings[0], points[0], points[0] - points[1]), (rings[-1], points[-1], points[-1] - points[-2])):
        for j in range(facets):
            mesh.triangle([centre, ring[j], ring[(j + 1) % facets]], material, direction)


def bead(mesh, centre, tangent, length=NECK_BEAD_LENGTH_CM, diameter=NECK_BEAD_DIAMETER_CM):
    tangent = unit(tangent)
    # Put a radial axis towards vertical at the bottom; optics have a rigid
    # physical cross-section regardless of the tangent/legacy Home scale.
    axis = np.array([0., 1., 0.])
    if abs(np.dot(axis, tangent)) > .95: axis = np.array([1., 0., 0.])
    a = unit(axis - tangent * np.dot(axis, tangent)); b = np.cross(tangent, a)
    radii = [.72, 1., 1., .72]
    axial = [-length / 2, -length / 3, length / 3, length / 2]
    facets = 8
    rings = [[centre + tangent * t + diameter / 2 * r * (a * math.cos(j * math.tau / facets) + b * math.sin(j * math.tau / facets))
              for j in range(facets)] for t, r in zip(axial, radii)]
    for i in range(3):
        for j in range(facets):
            k = (j + 1) % facets
            outward = (rings[i][j] + rings[i][k]) / 2 - (centre + tangent * axial[i])
            mesh.quad([rings[i][j], rings[i][k], rings[i + 1][k], rings[i + 1][j]], "optical_crystal", outward)
    for ring, t, direction in ((rings[0], axial[0], -tangent), (rings[-1], axial[-1], tangent)):
        cap = centre + tangent * t
        for j in range(facets): mesh.triangle([cap, ring[j], ring[(j + 1) % facets]], "optical_crystal", direction)


def necklace(source_obj, source_mtl, out_directory, variant="a"):
    source = Path(source_obj).read_bytes(); mtl = Path(source_mtl).read_bytes()
    assert sha(source) == NECK_SOURCE_SHA and variant in {"a", "b"}
    assert sha(mtl) == NECK_MTL_SOURCE_SHA
    _, vertices, normals, _, faces = parse(source)
    minimum, span = vertices.min(0), np.ptp(vertices, axis=0)
    scale = NECK_HOME_CM / (span * 100)
    to_world = lambda point: (np.asarray(point) - minimum) * NECK_HOME_CM / span - np.array([95., 0., 95.])
    mesh = Mesh()
    # Preserve the six real ceiling fixings. Their exact original positions
    # establish the Home footprint and top, without an invisible bounds pad.
    fixing_count = 0
    fixings = []
    for material, corners, _ in faces:
        if material != "brushed_bronze": continue
        p = vertices[[c[0] - 1 for c in corners]]
        if p[:, 1].min() < 2.185: continue
        n = normals[[c[2] - 1 for c in corners]] / scale
        fixings.append((to_world(p), n))
        fixing_count += 1
    # The old envelope used its end crystal edges. The new rigid end modules
    # stop below the fixings, so extend the real fixing depth by about 0.2cm
    # to establish the same 190cm footprint without scaling any glass.
    fixing_depth_scale = 95. / max(abs(p[:,2]).max() for p,_ in fixings)
    for p,n in fixings:
        p[:,2] *= fixing_depth_scale; n[:,2] /= fixing_depth_scale
        mesh.triangle(p, "brushed_bronze", normals=n)
    paths = []
    for half, sag, angle, offset in [(.93, 2.06, math.pi/2, 0.), (.82, 1.78, math.pi/2-.15, -.12), (.70, 1.50, math.pi/2+.15, .12)]:
        t = np.linspace(-1, 1, 2001)
        direction = np.array([math.cos(angle), math.sin(angle), 0.])
        side = np.array([-direction[1], direction[0], 0.])
        author = t[:, None] * half * direction + side * offset + np.column_stack([np.zeros(len(t)), np.zeros(len(t)), 2.18-sag*(1-t*t)])
        obj = np.column_stack([author[:, 0], author[:, 2], -author[:, 1]])
        points = to_world(obj)
        points[:, 1] -= points[:, 1].min() - NECK_BEAD_DIAMETER_CM / 2 if not paths else .236272761867
        paths.append(("original-three-path-control", points))
    if variant == "b":
        for label, half, drop, angle, offset in [("inferred-cross-plane-drape", 70., 280., 0., 5.), ("inferred-upper-diagonal-drape", 55., 170., math.pi/4, -10.)]:
            t = np.linspace(-1, 1, 2001)
            points = np.column_stack([half*t*math.cos(angle), 452.-drop*(1-t*t), half*t*math.sin(angle)+offset])
            paths.append((label, points))
            for endpoint in (points[0],points[-1]):
                capped_path(mesh,[endpoint,[endpoint[0],455.,endpoint[2]]],.10,"brushed_bronze")
                capped_path(mesh,[[endpoint[0],455.,endpoint[2]],[endpoint[0],460.,endpoint[2]]],2.,"brushed_bronze")
    details = []
    for label, points in paths:
        arc = np.concatenate([[0.], np.cumsum(np.linalg.norm(np.diff(points, axis=0), axis=1))])
        count = int((arc[-1] - 2*FIXING_CLEARANCE_CM) / NECK_TARGET_PITCH_CM) + 1
        if count % 2 == 0: count -= 1  # A bead is centred exactly at the low point.
        sample = np.linspace(FIXING_CLEARANCE_CM, arc[-1] - FIXING_CLEARANCE_CM, count)
        centres = np.column_stack([np.interp(sample, arc, points[:, i]) for i in range(3)])
        for s, centre in zip(sample, centres):
            before = np.array([np.interp(s-.05, arc, points[:, i]) for i in range(3)])
            after = np.array([np.interp(s+.05, arc, points[:, i]) for i in range(3)])
            bead(mesh, centre, after-before)
        # A narrow metallic connector remains inside the glass. B adds its
        # separately inferred luminous skin; A has exact old optical values.
        spine = np.column_stack([np.interp(np.linspace(0, arc[-1], max(3, count)), arc, points[:, i]) for i in range(3)])
        capped_path(mesh, spine, .10, "brushed_bronze")
        if variant == "b": capped_path(mesh, spine, CORE_DIAMETER_CM/2, "inferred_warm_linear_core")
        details.append({"label": label, "length_cm": float(arc[-1]), "beads": count,
                        "uniform_arc_pitch_cm": float(np.diff(sample)[0]), "bead_axial_length_cm": NECK_BEAD_LENGTH_CM,
                        "bead_transverse_diameter_cm": NECK_BEAD_DIAMETER_CM,
                        "fixing_clearance_cm": FIXING_CLEARANCE_CM})
    output = mesh.obj("necklace_chandelier.mtl")
    if variant == "b":
        mtl += ("\nnewmtl inferred_warm_linear_core\nKd 1.0 0.9 0.7\nKs 0.0 0.0 0.0\nKe " + " ".join(map(str, CORE_EMISSION_LINEAR)) + "\nPr 0.25\nPm 0.0\nd 1.0\nillum 2\n").encode()
    folder = Path(out_directory); folder.mkdir(parents=True, exist_ok=True)
    (folder / "necklace_chandelier.obj").write_bytes(output)
    (folder / "necklace_chandelier.mtl").write_bytes(mtl)
    report = {"control": variant, "source_obj_sha256": sha(source), "output_obj_sha256": sha(output),
              "Home_envelope_cm": [190.,190.,460.], "elevation_cm": 200., "ceiling_fixing_triangles_retained": fixing_count,
              "fixing_depth_scale_to_exact_footprint": fixing_depth_scale,
              "materials_exact": variant == "a", "glass_bronze_contracts_retained": True,
              "paths": details, "triangles": len(mesh.faces), "inferred_B_core_diameter_cm": CORE_DIAMETER_CM if variant == "b" else None,
              "inferred_B_core_emission_linear": CORE_EMISSION_LINEAR if variant == "b" else None}
    (folder / "geometry-authoring.json").write_text(json.dumps(report, indent=2)+"\n")
    return report


def stool(source_obj, source_mtl, out_directory):
    source = Path(source_obj).read_bytes(); mtl = Path(source_mtl).read_bytes()
    assert sha(source) == STOOL_SOURCE_SHA
    assert sha(mtl) == STOOL_MTL_SOURCE_SHA
    lines, vertices, normals, uvs, faces = parse(source)
    minimum, span = vertices.min(0), np.ptp(vertices, axis=0)
    to_world = lambda point: (np.asarray(point)-minimum)*STOOL_HOME_CM/span-np.array([27.5,0.,27.5])
    raw_cut = minimum[1] + 65. / STOOL_HOME_CM[1] * span[1]
    added = Mesh(); retained, boundary = [], []
    untouched_upper, untouched_seat = 0, 0
    for material, corners, line in faces:
        p = vertices[[c[0]-1 for c in corners]]
        if material != "camel_leather" or p[:,1].min() >= raw_cut-1e-10:
            retained.append((material,corners)); untouched_upper += material == "camel_leather"; untouched_seat += material != "camel_leather"
            continue
        if p[:,1].max() <= raw_cut+1e-10: continue
        n = normals[[c[2]-1 for c in corners]]; uv = uvs[[c[1]-1 for c in corners]]
        polygon = []
        for i in range(3):
            j=(i+1)%3
            if p[i,1] >= raw_cut: polygon.append((p[i],n[i],uv[i]))
            if (p[i,1]-raw_cut)*(p[j,1]-raw_cut)<0:
                t=(raw_cut-p[i,1])/(p[j,1]-p[i,1])
                point=p[i]+t*(p[j]-p[i]);point[1]=raw_cut
                polygon.append((point,unit(n[i]+t*(n[j]-n[i])),uv[i]+t*(uv[j]-uv[i])))
                boundary.append(point)
        for i in range(1,len(polygon)-1):
            tri=[polygon[0],polygon[i],polygon[i+1]]
            world=to_world([r[0] for r in tri]);normal=np.asarray([r[1] for r in tri])/(STOOL_HOME_CM/span)
            if np.linalg.norm(np.cross(world[1]-world[0],world[2]-world[0])) < 1e-8: continue
            added.triangle(world,material,normals=normal,uvs=[r[2] for r in tri])
    points={tuple(np.round(p,9)):p for p in boundary}
    assert len(points)>8
    ring=np.asarray(list(points.values()));centre=ring.mean(0)
    ring=ring[np.argsort(np.arctan2(ring[:,2]-centre[2],ring[:,0]-centre[0]))]
    for i in range(len(ring)):
        cap=to_world([centre,ring[i],ring[(i+1)%len(ring)]])
        if np.linalg.norm(np.cross(cap[1]-cap[0],cap[2]-cap[0])) < 1e-8: continue
        added.triangle(cap,"camel_leather",np.array([0.,-1.,0.]))
    # The visible side-profile passage is along X, between fore/aft panels in
    # plan depth Z. Preserve the original body's depth centre under its seat.
    depth_centre=float(to_world([0.,raw_cut,-.047])[2])
    for centre_z in (depth_centre-18.5, depth_centre+18.5):
        rings=[];facets=32
        for height,width,depth in [(0.,46.,9.),(1.5,47.,10.),(63.5,44.,9.),(65.,44.,9.)]:
            ring=[]
            for j in range(facets):
                a=j*math.tau/facets
                ring.append(np.array([width/2*math.copysign(abs(math.cos(a))**.18,math.cos(a)),height,
                                      centre_z+depth/2*math.copysign(abs(math.sin(a))**.18,math.sin(a))]))
            rings.append(ring)
        for i in range(3):
            for j in range(facets):
                k=(j+1)%facets
                outward=(rings[i][j]+rings[i][k])/2-np.array([0.,rings[i][j][1],centre_z])
                added.quad([rings[i][j],rings[i][k],rings[i+1][k],rings[i+1][j]],"camel_leather",outward)
        for index,direction in [(0,np.array([0.,-1.,0.])),(-1,np.array([0.,1.,0.]))]:
            centre=np.array([0.,rings[index][0][1],centre_z])
            for j in range(facets): added.triangle([centre,rings[index][j],rings[index][(j+1)%facets]],"camel_leather",direction)
    for x in (-23.4,23.4):
        capped_path(added,[[x,27.,depth_centre-18.5],[x,27.,depth_centre+18.5]],.8,"stool_dark_foot_bar")
    append_bytes=added.obj("counter_stool.mtl",(minimum,span,STOOL_HOME_CM))
    _,new_positions,new_normals,new_uvs,new_faces=parse(append_bytes)
    # Match the existing exporter for newly created camel surfaces: authored
    # metre coordinates projected at 0.55 repeats/m. Clipped source UVs remain
    # untouched; images/materials and their physical sampling family are kept.
    for material,corners,_ in new_faces:
        indices=[c[1]-1 for c in corners]
        if material != "camel_leather" or np.any(new_uvs[indices] != 0): continue
        p=new_positions[[c[0]-1 for c in corners]]
        author=np.column_stack([p[:,0],-p[:,2],p[:,1]])
        normal=np.cross(author[1]-author[0],author[2]-author[0])
        axes=((1,2),(0,2),(0,1))[int(np.argmax(abs(normal)))]
        new_uvs[indices]=author[:,axes]*.55
    # Original declarations/corner indices survive; only lower-body triangles
    # are replaced and newly generated records are appended before all faces.
    header=[line for line in lines if not line.startswith(("f ","usemtl ","g ","s "))]
    for tag,rows in (("v",new_positions),("vt",new_uvs),("vn",new_normals)):
        header += [tag+" "+" ".join(format(float(v),".9g") for v in row) for row in rows]
    offset=(len(vertices),len(uvs),len(normals));all_faces=retained+[(mat,[tuple(c[i]+offset[i] for i in range(3)) for c in corners]) for mat,corners,_ in new_faces]
    active=None
    for material,corners in all_faces:
        if material!=active:header.append("usemtl "+material);active=material
        header.append("f "+" ".join("/".join(map(str,c)) for c in corners))
    output=("\n".join(header)+"\n").encode()
    mtl += b"\nnewmtl stool_dark_foot_bar\nKd 0.021 0.025 0.026\nKs 0.5 0.5 0.5\nPr 0.29\nPm 0.82\nd 1.0\nillum 3\n"
    folder=Path(out_directory);folder.mkdir(parents=True,exist_ok=True)
    (folder/"counter_stool.obj").write_bytes(output);(folder/"counter_stool.mtl").write_bytes(mtl)
    report={"source_obj_sha256":sha(source),"output_obj_sha256":sha(output),"Home_envelope_cm":[55.,55.,100.],
            "retained_upper_camel_triangles":int(untouched_upper),"retained_seat_triangles":int(untouched_seat),
            "lower_body_cut_height_cm":65.,"clear_channel_depth_cm":27.,"foot_bar_height_cm":27.,
            "physical_depth_centre_cm":depth_centre,"original_body_seat_PBR_contracts_retained":True,"triangles":len(all_faces)}
    (folder/"geometry-authoring.json").write_text(json.dumps(report,indent=2)+"\n")
    return report


def refine_necklace(models_directory, variant="a"):
    """Scoped in-place post-export hook; original pinned input or idempotent output.

    Choose A for geometry-only testing. B intentionally adds two unmeasured
    strands and its named emissive core. Changing controls requires re-export
    of the immutable original model; existing B is never silently converted.
    """
    assert variant in NECK_OUTPUT_SHA
    folder=Path(models_directory)
    obj,mtl=folder/"necklace_chandelier.obj",folder/"necklace_chandelier.mtl"
    if sha(obj.read_bytes())==NECK_OUTPUT_SHA[variant]:
        assert sha(mtl.read_bytes())==NECK_MTL_OUTPUT_SHA[variant]
        return {"control":variant,"idempotent":True,"output_obj_sha256":NECK_OUTPUT_SHA[variant]}
    report=necklace(obj,mtl,folder,variant)
    assert report["output_obj_sha256"]==NECK_OUTPUT_SHA[variant]
    assert sha(mtl.read_bytes())==NECK_MTL_OUTPUT_SHA[variant]
    return report


def refine_counter_stool(models_directory):
    """Scoped in-place post-export hook retaining original seat/back records."""
    folder=Path(models_directory)
    obj,mtl=folder/"counter_stool.obj",folder/"counter_stool.mtl"
    if sha(obj.read_bytes())==STOOL_OUTPUT_SHA:
        assert sha(mtl.read_bytes())==STOOL_MTL_OUTPUT_SHA
        return {"idempotent":True,"output_obj_sha256":STOOL_OUTPUT_SHA}
    report=stool(obj,mtl,folder)
    assert report["output_obj_sha256"]==STOOL_OUTPUT_SHA
    assert sha(mtl.read_bytes())==STOOL_MTL_OUTPUT_SHA
    return report


if __name__ == "__main__":
    import argparse
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument("source_models",type=Path);parser.add_argument("output_root",type=Path)
    args=parser.parse_args()
    for variant in ("a","b"):
        print(json.dumps(necklace(args.source_models/"necklace_chandelier.obj",args.source_models/"necklace_chandelier.mtl",args.output_root/("chandelier-"+variant),variant),indent=2))
    print(json.dumps(stool(args.source_models/"counter_stool.obj",args.source_models/"counter_stool.mtl",args.output_root/"stool-open-channel"),indent=2))
