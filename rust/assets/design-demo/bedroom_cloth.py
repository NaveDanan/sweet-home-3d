"""Original bed-only cloth surfaces with discrete authored tension folds.

Dimensions are metres in the Blender author frame. Fold paths are individual
quadratic curves with tapered ridge/valley profiles, not periodic corrugations.
These are a deterministic sculpted reconstruction, not a cloth simulation.
"""
import math


def _clamp(value, low=0., high=1.):
    return max(low, min(high, value))


def fold_path(start, control, end, amplitude, width, samples=24):
    """Quadratic path plus a tapered, finite geometric crease influence."""
    points = []
    for index in range(samples+1):
        t = index/samples
        point = tuple((1-t)**2*start[axis]+2*(1-t)*t*control[axis]+t*t*end[axis]
                      for axis in range(2))
        points.append(point)
    return points, amplitude, width


def fold_height(x, y, paths):
    height = 0.
    for points, amplitude, width in paths:
        best = None
        for index in range(len(points)-1):
            a, b = points[index], points[index+1]
            dx, dy = b[0]-a[0], b[1]-a[1]
            denominator = dx*dx+dy*dy
            t = _clamp(((x-a[0])*dx+(y-a[1])*dy)/denominator) if denominator else 0.
            distance = (x-a[0]-t*dx)**2+(y-a[1]-t*dy)**2
            if best is None or distance < best[0]:
                best = distance, (index+t)/(len(points)-1)
        distance, along = best
        if distance > 16*width*width:
            continue
        transverse = distance/(width*width)
        # A ridge with shallow shoulders; zero at both path ends avoids dimples
        # at arbitrarily truncated crease centerlines.
        taper = (4*along*(1-along))**.7
        height += amplitude*(1-.42*transverse)*math.exp(-.5*transverse)*taper
    return height


DUVET_FOLDS = [
    fold_path((-.67,.65),(-.81,.28),(-.93,-.12), .015, .040),
    fold_path((-.39,.52),(-.27,.28),(-.31,-.14),-.009, .044),
    fold_path((.49,.64),(.65,.33),(.87,-.07), .014, .037),
    fold_path((.21,.41),(.08,.12),(.33,-.28), .008, .047),
    fold_path((-.81,-.25),(-.59,-.54),(-.83,-.91), .010, .037),
    fold_path((.66,-.31),(.78,-.66),(.54,-.95),-.006, .050),
]
RUNNER_FOLDS = [
    fold_path((-.91,-.94),(-.68,-.78),(-.52,-.36), .012, .037),
    fold_path((.84,-.92),(.73,-.66),(.92,-.37), .014, .035),
    fold_path((-.21,-.96),(.09,-.87),(.29,-.80), .006, .052),
]
PILLOW_GATHERS = [
    fold_path((-.98,.86),(-.83,.63),(-.56,.42), .014, .072),
    fold_path((.96,.84),(.84,.53),(.61,.39), .012, .068),
    fold_path((-.98,-.81),(-.85,-.58),(-.63,-.38), .010, .074),
    fold_path((.96,-.83),(.76,-.59),(.72,-.31), .013, .064),
    fold_path((-.47,-.95),(-.29,-.73),(-.21,-.61),-.008, .062),
]
SIDE_RUNNER_FOLDS = [
    fold_path((-.88,.12),(-.78,.53),(-.74,.95),.008,.045),
    fold_path((-.48,.11),(-.57,.51),(-.55,.95),.011,.048),
]


def duvet_height(x, y):
    return .637 + fold_height(x, y, DUVET_FOLDS)


def cloth_surface(top_width, foot_edge, head_edge, side_drop, *, runner=False):
    """Expose a white foot skirt; the brown runner wraps only the side edges.

    The white under-sheet is3mm inside the runner's side plane. The rolled
    runner hem supplies the existing full bed width, so normalizing the model
    does not resize the unchanged mattress/base/head pads.
    """
    radius = .095
    half = top_width/2-radius
    side_length = half+math.pi*radius/2+side_drop
    foot_length = 0. if runner else math.pi*radius/2+side_drop*.75

    def wrap(distance):
        angle = min(math.pi/2, distance/radius)
        return radius*math.sin(angle), radius*(1-math.cos(angle))+max(0,distance-math.pi*radius/2)

    def surface(u, v):
        x = u*side_length
        y = head_edge-v*(head_edge-foot_edge+foot_length)
        side = max(0., abs(x)-half)
        foot = 0. if runner else max(0., foot_edge-y)
        dx, dz = wrap(side)
        fy, fz = wrap(foot)
        if side: x = math.copysign(half+dx, x)
        if foot: y = foot_edge-fy
        side_t = _clamp(side/(math.pi*radius/2+side_drop))
        foot_t = _clamp(foot/(math.pi*radius/2+side_drop*.75))
        if side and foot:
            # Gather the excess square corner inward. Distinct X/Y changes
            # retain a2D sheet where two straight hanging planes meet.
            x -= math.copysign(.018*foot_t*(.4+.6*side_t), x)
            y += .030*side_t*foot_t
        drop = .5*(dz+fz+math.sqrt((dz-fz)**2+.000004))-.001
        z = duvet_height(x,y)-drop
        if runner:
            z += .007+max(0.,fold_height(x,y,RUNNER_FOLDS))
            # A turned free foot hem stays at mattress height. It never makes
            # the old vertical brown panel over the white front skirt.
            z += .004*_clamp((v-.86)/.14)**2
            if side and .10 < v < .90:
                crease = fold_height(y, side_t, SIDE_RUNNER_FOLDS)
                x -= math.copysign(max(0.,crease),x)
        elif foot:
            # A handful of front-skirt pull folds, not a repeated waveform.
            for anchor, drift, amplitude, width in [(-.85,-.03,.009,.034),(-.51,.04,-.006,.041),
                                                    (.34,-.05,.008,.039),(.79,.02,-.009,.032)]:
                center = anchor+drift*foot_t
                distance = (x-center)/width
                y += amplitude*math.exp(-.5*distance*distance)*(foot_t*(1-foot_t)*4)**.7
        return x,y,z
    return surface


def closed_cloth_mesh(surface, nx, ny, thickness=.003):
    """Construct a thin closed shell, with flat rim faces and no solidify caps."""
    vertices = [surface(2*i/nx-1,j/ny) for j in range(ny+1) for i in range(nx+1)]
    front = []
    for j in range(ny):
        for i in range(nx):
            a = j*(nx+1)+i
            front.append((a,a+nx+1,a+nx+2,a+1))
    normals = [[0.,0.,0.] for _ in vertices]
    def cross(a,b): return (a[1]*b[2]-a[2]*b[1],a[2]*b[0]-a[0]*b[2],a[0]*b[1]-a[1]*b[0])
    for face in front:
        for triangle in [(face[0],face[1],face[2]),(face[0],face[2],face[3])]:
            a,b,c = [vertices[index] for index in triangle]
            n = cross(tuple(b[i]-a[i] for i in range(3)),tuple(c[i]-a[i] for i in range(3)))
            for index in triangle:
                for axis in range(3): normals[index][axis] += n[axis]
    count = len(vertices)
    for p,n in zip(vertices[:],normals):
        length = math.sqrt(sum(component*component for component in n))
        if length <= 1e-12: raise ValueError('Authored cloth has a collapsed vertex neighborhood')
        vertices.append(tuple(p[axis]-thickness*n[axis]/length for axis in range(3)))
    faces = front+[tuple(index+count for index in reversed(face)) for face in front]
    boundary = [j*(nx+1) for j in range(ny+1)]
    boundary += [ny*(nx+1)+i for i in range(1,nx+1)]
    boundary += [j*(nx+1)+nx for j in range(ny-1,-1,-1)]
    boundary += list(range(nx-1,0,-1))
    rim_start = len(faces)
    for i,a in enumerate(boundary):
        b = boundary[(i+1)%len(boundary)]
        faces.append((b,a,a+count,b+count))
    return vertices, faces, rim_start


def pillow_point(u, v, front, width, height):
    """Sewn flange, discrete gathers and a lower contact crease; bounds stable."""
    bulge = max(0.,(1-u*u)*(1-v*v))**.48
    x = u*width/2-math.copysign(.008*abs(v)**10,u) if u else 0.
    z = v*height/2-math.copysign(.006*abs(u)**10,v) if v else 0.
    x += .003*(1-u*u)*(v**3+.3*v)
    z += .004*(1-v*v)*(u+.2*u**3)
    crease = fold_height(u,v,PILLOW_GATHERS)*bulge**.4
    y = (-.006-.078*bulge+crease) if front else (.006+.058*bulge-.35*crease)
    if front:
        y += .009*math.exp(-((v+.80)/.11)**2)*(1-u*u)
    return x,y,z
