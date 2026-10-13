"""Conservative Source17 foot compression; preserve original unselected OBJ records.

The appended patch refines the existing triangulated skirt. It leaves the
mattress, base, head pads, pillows, top and runner geometry unchanged. Adjacent
edge triangles get conforming splits along the same surface. No PBR map changes.
"""
from pathlib import Path
import hashlib
import json
import math
import struct
import sys
import numpy as np

from bedroom_cloth import fold_path

PATHS=[
    fold_path((-.94,.654),(-.87,.537),(-.82,.391),-.0030,.031),
    fold_path((-.69,.648),(-.62,.548),(-.57,.399),-.0025,.036),
    fold_path((-.43,.655),(-.36,.535),(-.25,.391),-.0035,.034),
    fold_path((-.16,.650),(-.10,.537),(-.17,.401),-.0020,.030),
    fold_path(( .12,.652),( .04,.535),( .17,.392),-.0030,.037),
    fold_path(( .39,.648),( .47,.553),( .43,.400),-.0025,.034),
    fold_path(( .64,.654),( .59,.536),( .68,.392),-.0035,.033),
    fold_path(( .88,.650),( .80,.535),( .85,.399),-.0025,.035),
]


def smoothstep(values):
    values=np.clip(values,0,1)
    return values*values*(3-2*values)

def displacement(points):
    x,h,z=points.T
    active=(abs(x)<1.01)&(h>.410)&(h<.622)&(z>1.004)
    result=np.zeros(len(points))
    if not active.any():return result
    xx,hh,zz=x[active],h[active],z[active]
    field=np.zeros(len(xx))
    for line,amplitude,width in PATHS:
        best=np.full(len(xx),np.inf);along=np.zeros(len(xx))
        for index,(a,b) in enumerate(zip(line,line[1:])):
            dx,dh=b[0]-a[0],b[1]-a[1]
            t=np.clip(((xx-a[0])*dx+(hh-a[1])*dh)/(dx*dx+dh*dh),0,1)
            distance=(xx-a[0]-t*dx)**2+(hh-a[1]-t*dh)**2
            take=distance<best
            best[take]=distance[take];along[take]=(index+t[take])/(len(line)-1)
        transverse=best/(width*width)
        field+=amplitude*np.exp(-.5*transverse)*(4*along*(1-along))**.7
    weight=smoothstep((zz-1.004)/.045)*smoothstep((hh-.410)/.022)*smoothstep((.622-hh)/.026)*smoothstep((1.01-abs(xx))/.10)
    result[active]=np.clip(field,-.0045,.0045)*weight
    return result

def parse(path):
    lines=path.read_text().splitlines();v=[];n=[];u=[];faces=[];material=""
    for index,line in enumerate(lines):
        f=line.split()
        if not f:continue
        if f[0]=="v":v.append(tuple(map(float,f[1:4])))
        elif f[0]=="vn":n.append(tuple(map(float,f[1:4])))
        elif f[0]=="vt":u.append(tuple(map(float,f[1:3])))
        elif f[0]=="usemtl":material=f[1]
        elif f[0]=="f":faces.append((index,material,[tuple(int(i)-1 for i in corner.split("/")) for corner in f[1:]]))
    return lines,np.asarray(v),np.asarray(n),np.asarray(u),faces

def refine(source,destination,factor=3):
    source=Path(source); destination=Path(destination)
    source_sha=hashlib.sha256(source.read_bytes()).hexdigest()
    lines,v,n,uv,faces=parse(source)
    selected=[]
    for _,material,corners in faces:
        p=v[[corner[0] for corner in corners]]
        selected.append(material=="quilted_ivory_duvet" and p[:,2].max()>1.004
                        and p[:,1].min()<.622 and p[:,1].max()>.410)
    edges=set()
    for take,(_,_,corners) in zip(selected,faces):
        if take:
            for a,b in ((0,1),(1,2),(2,0)):edges.add(tuple(sorted((corners[a][0],corners[b][0]))))
    topology=[];replacement={};adjacent=0
    for face_index,(line_index,material,corners) in enumerate(faces):
        if selected[face_index]:
            grid={(i,j):np.array((factor-i-j,i,j),float)/factor
                  for i in range(factor+1) for j in range(factor+1-i)}
            triangles=[]
            for i in range(factor):
                for j in range(factor-i):
                    triangles.append((grid[i,j],grid[i+1,j],grid[i,j+1]))
                    if i+j<factor-1:triangles.append((grid[i+1,j],grid[i+1,j+1],grid[i,j+1]))
        else:
            split=[tuple(sorted((corners[a][0],corners[b][0]))) in edges for a,b in ((0,1),(1,2),(2,0))]
            if not any(split):continue
            adjacent+=1
            boundary=[]
            for edge,(a,b) in enumerate(((0,1),(1,2),(2,0))):
                for j in range(factor if split[edge] else 1):
                    weights=np.zeros(3);weights[a]=1-j/factor;weights[b]=j/factor
                    boundary.append(weights)
            center=np.full(3,1/3)
            triangles=[(center,boundary[j],boundary[(j+1)%len(boundary)]) for j in range(len(boundary))]
        p=v[[c[0] for c in corners]];nn=n[[c[2] for c in corners]];uu=uv[[c[1] for c in corners]]
        start=len(topology)
        for triangle in triangles:
            topology.extend((weights@p,weights@nn,weights@uu) for weights in triangle)
        replacement[line_index]=(start,len(topology))
    position=np.asarray([row[0] for row in topology]);normal=np.asarray([row[1] for row in topology]);texture=np.asarray([row[2] for row in topology])
    gradient=[];epsilon=1e-5
    for axis in range(3):
        offset=np.zeros(3);offset[axis]=epsilon
        gradient.append((displacement(position+offset)-displacement(position-offset))/(2*epsilon))
    gradient=np.column_stack(gradient)
    det=1+gradient[:,2]
    assert det.min()>.20,det.min()
    normal=normal-gradient*normal[:,2,None]/det[:,None]
    normal/=np.linalg.norm(normal,axis=1)[:,None]
    depth=displacement(position);position[:,2]+=depth

    # Exported coordinates retain IEEE754 float32 contracts. Unchanged original
    # declarations stay byte-identical; only the patch uses appended records.
    additions=[]
    def lookup(kind,old,values):
        def key(row):return struct.pack("<"+str(len(row))+"f",*(0 if value==0 else value for value in row))
        mapping={key(row):index+1 for index,row in enumerate(old)}
        result=[]
        for row in values:
            packed=key(row)
            if packed not in mapping:
                mapping[packed]=len(old)+1
                old.append(tuple(row))
                additions.append(kind+" "+" ".join(format(value,".9g") for value in row))
            result.append(mapping[packed])
        return result
    vi=lookup("v",list(map(tuple,v)),position)
    ti=lookup("vt",list(map(tuple,uv)),texture)
    ni=lookup("vn",list(map(tuple,n)),normal)
    first_face=min(index for index,_,_ in faces)
    output=[]
    for index,line in enumerate(lines):
        if index==first_face:output.extend(additions)
        if index in replacement:
            start,end=replacement[index]
            for j in range(start,end,3):output.append("f "+" ".join(f"{vi[k]}/{ti[k]}/{ni[k]}" for k in range(j,j+3)))
        else:output.append(line)
    destination.write_text("\n".join(output)+"\n")
    original_bounds=np.array((v.min(0),v.max(0)))
    bounds=np.array((np.minimum(v.min(0),position.min(0)),np.maximum(v.max(0),position.max(0))))
    assert np.array_equal(original_bounds,bounds), (original_bounds,bounds)
    stats={"source_sha256":source_sha,
           "candidate_sha256":hashlib.sha256(destination.read_bytes()).hexdigest(),
           "subdivision_factor":factor,"selected_source_triangles":int(sum(selected)),
           "conforming_neighbor_triangles":adjacent,"replaced_source_triangles":len(replacement),
           "candidate_triangles":len(faces)-len(replacement)+len(topology)//3,
           "all_original_v_vt_vn_declarations_exact":True,"unchanged_original_face_records":len(faces)-len(replacement),
           "overall_bounds_exact":True,"maximum_absolute_displacement_mm":float(abs(depth).max()*1000),
           "minimum_deformation_jacobian_determinant":float(det.min()),
           "paths":len(PATHS),"material_and_pbr_bytes_changed":False}
    return stats


SOURCE_SHA256 = "0dfd2b11cc874345c15e51138b0732317743114cfc974601395fd079ed827653"
MACRO_SHA256 = "2685c2971251340fee2474540faf5c29f28bf6d27813bb5177028ae6a81031ac"

def refine_bed_foot(obj_path):
    """Run after physical_linen, before the scoped scan material compositor.

    Accept only the reviewed Source15 macro export; a repeated call on the
    resulting macro mesh is a no-op. A different input fails before mutation.
    """
    path=Path(obj_path)
    current=hashlib.sha256(path.read_bytes()).hexdigest()
    if current==MACRO_SHA256:
        return {"already_applied":True,"source_sha256":SOURCE_SHA256,
                "candidate_sha256":MACRO_SHA256,"candidate_triangles":135248}
    assert current==SOURCE_SHA256, "Reviewed Source15 macro input changed; Source17 foot needs fresh QA"
    result=refine(path,path)
    assert result["candidate_sha256"]==MACRO_SHA256
    return result
