"""Apply the reviewed Source16 material-family trial after final macro geometry.

Demo-only, standard-library helper. No Home archive or scratch dependency.
Preserves RGB/Kd, all v/vn declarations and ordered triangle position/normal
indices. Appends physical UVs after existing declarations, scopes Curly Teddy
to the author-matched headpads and quilted_ivory_duvet, and scopes the original
checker to bedside wings. GL source maps must remain raw; native flips G once.
"""
from pathlib import Path
from collections import Counter
import hashlib
import json
import math
import struct

CURLY_TILE_M = (0.335804452696631, 0.33090004324913025)
WING_TILE_M = (0.36, 0.42)
HEAD_MATERIAL = "original_ivory_fabric_headpad_curly_v16"
NORMAL = "headpad-curly-teddy-normal-gl-v16.png"
ROUGHNESS = "headpad-curly-teddy-roughness-v16.png"
WING_NORMAL = "wing-checker-normal-gl-v16.png"
WING_ROUGHNESS = "wing-checker-roughness-v16.png"
MANIFEST_FILE = "source16_headpad_manifest.json"
MANIFEST_SHA256 = "2be3f1efcd03f7febd2ce7ee8fca3fdecb268480c0fa7db62288ab9540be2b38"
MAP_SHA256 = {
    NORMAL: "b8e5093c66797f26cf9f7f42638d7bfa53ae21b55c4b196cd95d5f2a5cc250dc",
    ROUGHNESS: "ee8dd469e4d9e374ee94c674f01609447496a421e2cb32866b02650a10e3b3fb",
    WING_NORMAL: "597ccacca0e553705d97e735323185b915b0a5b0629e5af615af42022c5f94f0",
    WING_ROUGHNESS: "b40e51b82daa251d4b69bc460f96da2229f3f21d2186a484061dad71d94d06a3",
}
MODEL_SPECS = {
    "upholstered_bed": ((220., 201., 133.),
        "2685c2971251340fee2474540faf5c29f28bf6d27813bb5177028ae6a81031ac",
        "2bab0c18a0316edac1c262fe2b9576e03a5926979b98f5395f3bd3dde245af2f",
        "37e71670882421a0bb07475d6c76e06047406ea5eb11a052a91072cc2f36586c"),
    "bedside_upholstered_wing": ((90., 16.2, 110.),
        "a836bca5fdfca61965b8bd699005b3593848a23a10f1ca60459f823692ccca71",
        "fe82a5db18395cd5bdd1d4ee382e9b83a25fb47481bddc3a785afb4842b0bb9f",
        "6d633c330bef94e0ad43b40ae4547d3cadd4576d94ee0a5e2a6a3ca75fd9347d"),
}


def digest(data):
    return hashlib.sha256(data).hexdigest()


def parse(data):
    lines = data.decode().splitlines()
    positions, normals, uvs, faces = [], [], [], []
    material = None
    for index, line in enumerate(lines):
        words = line.split()
        if not words:
            continue
        if words[0] == "v":
            positions.append(tuple(map(float, words[1:4])))
        elif words[0] == "vn":
            normals.append(tuple(map(float, words[1:4])))
        elif words[0] == "vt":
            uvs.append(tuple(map(float, words[1:3])))
        elif words[0] == "usemtl":
            material = " ".join(words[1:])
        elif words[0] == "f":
            corners = [tuple(map(int, word.split("/"))) for word in words[1:]]
            assert len(corners) == 3 and all(len(c) == 3 and min(c) > 0 for c in corners)
            faces.append((index + 1, material, corners, line))
    return lines, positions, normals, uvs, faces


def signature(corners, positions, normals):
    packed = [struct.pack("<6f", *(0 if x == 0 else x for x in
              (*positions[c[0] - 1], *normals[c[2] - 1]))) for c in corners]
    first = min(range(3), key=lambda i: packed[i])
    return b"".join(packed[first:] + packed[:first]).hex()


def head_faces(data):
    manifest_bytes = Path(__file__).with_name(MANIFEST_FILE).read_bytes()
    assert digest(manifest_bytes) == MANIFEST_SHA256
    manifest = json.loads(manifest_bytes)
    assert manifest["standalone_head_sha256"] == "dc8c59e33fa4390e07955b5ab77411a4d8945cdff9bd06d410e0032d10c82d26"
    expected = {r["canonical_position_normal_signature_hex"]: r for r in manifest["triangles"]}
    assert len(expected) == 1296
    _, positions, normals, _, faces = parse(data)
    selected, found, counts = [], set(), Counter()
    for line, material, corners, _ in faces:
        if material != "original_ivory_fabric":
            continue
        key = signature(corners, positions, normals)
        if key in expected:
            assert key not in found
            found.add(key)
            selected.append(line)
            counts[expected[key]["author_object_name"]] += 1
    assert found == set(expected) and dict(counts) == manifest["author_object_triangle_counts"]
    return selected


def physical_uv(data, dimensions_cm, tile_m, selected_lines, alias=None):
    lines, positions, normals, uvs, faces = parse(data)
    authored = [(p[0], -p[2], p[1]) for p in positions]
    minimum = [min(p[a] for p in authored) for a in range(3)]
    span = [max(p[a] for p in authored) - minimum[a] for a in range(3)]
    assert all(math.isfinite(s) and s > 0 for s in span)
    physical = [tuple((p[a] - minimum[a]) * dimensions_cm[a] / (span[a] * 100)
                      for a in range(3)) for p in authored]
    selected = set(selected_lines)
    assert selected <= {f[0] for f in faces}
    replacements, appended, lookup = {}, [], {}
    for line, _, corners, _ in faces:
        if line not in selected:
            continue
        ids = [c[0] - 1 for c in corners]
        a = [authored[ids[1]][i] - authored[ids[0]][i] for i in range(3)]
        b = [authored[ids[2]][i] - authored[ids[0]][i] for i in range(3)]
        normal = (a[1]*b[2]-a[2]*b[1], a[2]*b[0]-a[0]*b[2], a[0]*b[1]-a[1]*b[0])
        axis = max(range(3), key=lambda i: abs(normal[i]))
        axes = ((1, 2), (0, 2), (0, 1))[axis]
        rewritten = []
        for corner, vertex in zip(corners, ids):
            key = vertex, axes
            if key not in lookup:
                lookup[key] = len(uvs) + len(appended) + 1
                coordinates = [physical[vertex][a] / tile_m[i] for i, a in enumerate(axes)]
                appended.append("vt " + " ".join(format(x, ".9g") for x in coordinates))
            rewritten.append(f"{corner[0]}/{lookup[key]}/{corner[2]}")
        replacements[line] = "f " + " ".join(rewritten)
    first_face = min(f[0] for f in faces)
    assert max(i + 1 for i, l in enumerate(lines) if l.startswith("vt ")) < first_face
    output, active_source, active_output = [], None, None
    for line_number, line in enumerate(lines, 1):
        if line_number == first_face:
            output.extend(appended)
        if line.startswith("usemtl "):
            active_source = line.split(maxsplit=1)[1]
            active_output = active_source
            output.append(line)
        elif line.startswith("f "):
            desired = alias if line_number in selected and alias else active_source
            if desired != active_output:
                output.append("usemtl " + desired)
                active_output = desired
            output.append(replacements.get(line_number, line))
        else:
            output.append(line)
    result = ("\n".join(output) + "\n").encode()
    new_lines, new_positions, new_normals, new_uvs, new_faces = parse(result)
    assert positions == new_positions and normals == new_normals and uvs == new_uvs[:len(uvs)]
    assert [l for l in lines if l.startswith(("v ", "vn "))] == [l for l in new_lines if l.startswith(("v ", "vn "))]
    assert len(faces) == len(new_faces)
    for before, after in zip(faces, new_faces):
        assert [(c[0], c[2]) for c in before[2]] == [(c[0], c[2]) for c in after[2]]
        if before[0] not in selected:
            assert before[1:] == after[1:]
    return result, len(selected), len(appended)


def blocks(data):
    return {part.partition("\n")[0].strip(): part.partition("\n")[2]
            for part in data.decode().split("newmtl ")[1:]}


def nontechnical(body):
    return [line for line in body.splitlines() if line.strip() and not
            line.startswith(("map_Bump ", "map_bump ", "bump ", "map_Pr "))]


def bind(body, normal, roughness):
    lines = [line for line in body.splitlines() if not line.startswith(("map_Bump ", "map_bump ", "bump ", "map_Pr "))]
    while lines and not lines[-1].strip():
        lines.pop()
    lines += ["map_Bump textures/" + normal, "map_Pr textures/" + roughness]
    result = "\n".join(lines) + "\n"
    assert nontechnical(body) == nontechnical(result)
    return result


def apply_upholstery_finish(model_directory, model_name):
    """Call after existing physical_linen and the final bed-foot macro pass.

    The reviewed Source16 input and output hashes guard rebuilding the actual
    trial. An identical repeated call is a no-op. A changed authoring geometry
    requires a newly reviewed manifest/contracts instead of silent rebinding.
    """
    directory = Path(model_directory)
    dimensions, input_sha, output_sha, mtl_output_sha = MODEL_SPECS[model_name]
    for name, expected in MAP_SHA256.items():
        assert digest((directory / "textures" / name).read_bytes()) == expected
    obj_path, mtl_path = directory / (model_name + ".obj"), directory / (model_name + ".mtl")
    obj, mtl = obj_path.read_bytes(), mtl_path.read_bytes()
    if digest(obj) == output_sha:
        assert digest(mtl) == mtl_output_sha
        return {"already_applied": True, "obj_sha256": output_sha, "mtl_sha256": mtl_output_sha}
    assert digest(obj) == input_sha, "Reviewed Source16 macro geometry input changed"
    old_blocks = blocks(mtl)
    if model_name == "upholstered_bed":
        selected = head_faces(obj)
        output, head_count, head_uvs = physical_uv(obj, dimensions, CURLY_TILE_M, selected, HEAD_MATERIAL)
        duvet_lines = [f[0] for f in parse(output)[4] if f[1] == "quilted_ivory_duvet"]
        output, duvet_count, duvet_uvs = physical_uv(output, dimensions, CURLY_TILE_M, duvet_lines)
        assert HEAD_MATERIAL not in old_blocks
        head_body = bind(old_blocks["original_ivory_fabric"], NORMAL, ROUGHNESS)
        duvet_body = bind(old_blocks["quilted_ivory_duvet"], NORMAL, ROUGHNESS)
        mtl_output = mtl.replace(old_blocks["quilted_ivory_duvet"].encode(), duvet_body.encode(), 1)
        assert mtl_output.endswith(b"\n")
        mtl_output += ("newmtl " + HEAD_MATERIAL + "\n" + head_body).encode()
        counts = {"headpad_triangles": head_count, "duvet_triangles": duvet_count, "appended_uvs": head_uvs + duvet_uvs}
    else:
        selected = [f[0] for f in parse(obj)[4] if f[1] == "detail_ivory_linen"]
        output, count, uv_count = physical_uv(obj, dimensions, WING_TILE_M, selected)
        body = bind(old_blocks["detail_ivory_linen"], WING_NORMAL, WING_ROUGHNESS)
        mtl_output = mtl.replace(old_blocks["detail_ivory_linen"].encode(), body.encode(), 1)
        counts = {"wing_triangles": count, "appended_uvs": uv_count}
    assert digest(output) == output_sha, "Rebuilt scoped UV output differs from reviewed actual-importer candidate"
    assert digest(mtl_output) == mtl_output_sha, "Rebuilt material output differs from reviewed candidate"
    obj_path.write_bytes(output)
    mtl_path.write_bytes(mtl_output)
    return {**counts, "obj_sha256": output_sha, "mtl_sha256": mtl_output_sha,
            "positions_normals_order_winding_preserved": True, "original_RGB_Kd_preserved": True}


if __name__ == "__main__":
    import argparse
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("model_directory", type=Path)
    parser.add_argument("model_name", choices=MODEL_SPECS)
    args = parser.parse_args()
    print(json.dumps(apply_upholstery_finish(args.model_directory, args.model_name), indent=2))
