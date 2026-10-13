"""Correct only reversed split normals on the original bed's tiny foot hems.

Solidify/curve smoothing at collapsed cloth corners may point a loop normal
through its own triangle. This repair changes normal references, not topology,
vertex positions, UVs, materials, or normals already facing the triangle.
"""
from pathlib import Path
import math
import struct

MATERIALS = {"white_bed_linen", "quilted_ivory_duvet", "chocolate_woven_throw"}


def f32(value):
    return struct.unpack("<f",struct.pack("<f",value))[0]


def face_normal(points):
    a,b,c=points
    ab=[b[i]-a[i] for i in range(3)]
    ac=[c[i]-a[i] for i in range(3)]
    cross=[ab[1]*ac[2]-ab[2]*ac[1],ab[2]*ac[0]-ab[0]*ac[2],ab[0]*ac[1]-ab[1]*ac[0]]
    length=math.sqrt(sum(x*x for x in cross))
    return ([x/length for x in cross],length/2) if length>1e-12 else (None,length/2)


def repair_bed_hem_normals(path):
    path=Path(path)
    raw=path.read_bytes()
    lines=raw.decode("utf-8").splitlines(keepends=True)
    vertices=[];normals=[]
    for line in lines:
        values=line.split()
        if not values:continue
        if values[0]=="v":vertices.append(tuple(map(float,values[1:4])))
        if values[0]=="vn":normals.append(tuple(map(float,values[1:4])))
    new_normals=[];material="";changes=[];area=0;minimum=1;first_face=None
    for line_index,line in enumerate(lines):
        values=line.split()
        if not values:continue
        if values[0]=="usemtl":material=" ".join(values[1:])
        if values[0]!="f":continue
        if first_face is None:first_face=line_index
        if material not in MATERIALS:continue
        if len(values)!=4:raise ValueError("bed repair requires exported triangles")
        corners=[tuple(map(int,corner.split('/'))) for corner in values[1:]]
        if any(len(corner)!=3 or min(corner)<=0 for corner in corners):
            raise ValueError("bed repair requires positive complete OBJ indices")
        points=[vertices[corner[0]-1] for corner in corners]
        normal,triangle_area=face_normal(points)
        if normal is None:continue
        # Match the production parser's f32 position storage as well as the
        # written OBJ. A mean normal faces both equivalent geometric triangles.
        imported, _=face_normal([tuple(f32(x) for x in point) for point in points])
        targets=[normal]+([imported] if imported is not None else [])
        dots=[min(sum(n[i]*normals[corner[2]-1][i] for i in range(3)) for n in targets) for corner in corners]
        bad=[i for i,dot in enumerate(dots) if dot<0]
        if not bad:continue
        if not all(-1.08<=p[0]<=1.08 and .30<=p[1]<=.65 and 1.02<=p[2]<=1.10 for p in points):
            raise ValueError("reversed bed normal lies outside the approved foot hem")
        combined=[sum(n[i] for n in targets) for i in range(3)]
        length=math.sqrt(sum(x*x for x in combined))
        if length<1e-8:raise ValueError("hem winding differs after f32 conversion; normal-only repair is unsafe")
        combined=[x/length for x in combined]
        new_normals.append("vn "+" ".join(f"{x:.9f}" for x in combined)+"\n")
        index=len(normals)+len(new_normals)
        fixed=[list(corner) for corner in corners]
        for corner_index in bad:fixed[corner_index][2]=index
        end="\r\n" if line.endswith("\r\n") else "\n"
        lines[line_index]="f "+" ".join("/".join(map(str,corner)) for corner in fixed)+end
        changes.append({"face_line":line_index+1,"material":material,"corners":bad,
                        "minimum_old_dot":min(dots),"area_m2":triangle_area})
        minimum=min(minimum,min(dots));area+=triangle_area
    if changes:
        lines[first_face:first_face]=new_normals
        path.write_bytes("".join(lines).encode("utf-8"))
    return {"corrected_triangles":len(changes),"corrected_corners":sum(len(c["corners"]) for c in changes),
            "appended_normals":len(new_normals),"corrected_area_m2":area,"minimum_old_dot":minimum,"changes":changes}
