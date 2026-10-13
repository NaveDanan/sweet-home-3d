"""Original Source17 broad padded bench; call with the existing Blender helper API."""
import math

def build_padded_bench(api):
    ivory=api["ivory"];brass=api["brass"]
    nx,ny=132,36
    top_width,top_depth,top_radius=2.033,.795/.880*.45,.012

    def smooth(value):
        value=max(0,min(1,value))
        return value*value*(3-2*value)

    def roundpoint(u,v,width,depth,radius):
        x,y=u*width/2,v*depth/2
        if abs(x)>width/2-radius and abs(y)>depth/2-radius:
            # A square-to-quarter-disk map retains a two-dimensional corner
            # patch; projecting outside points onto an arc collapses faces.
            dx=(abs(x)-(width/2-radius))/radius
            dy=(abs(y)-(depth/2-radius))/radius
            x=math.copysign(width/2-radius+radius*dx*math.sqrt(1-dy*dy/2),x)
            y=math.copysign(depth/2-radius+radius*dy*math.sqrt(1-dx*dx/2),y)
        return x,y

    def field(value,count,span):
        phase=value*count-math.floor(value*count)
        distance=min(phase,1-phase)*span/count
        plateau=smooth((distance-.0015)/.010)
        crown=16*phase*phase*(1-phase)*(1-phase)
        return plateau,crown

    def sampling(span,count):
        pitch=span/count
        distances=[0,.0015,.004,.008,.015,pitch*.25,pitch*.5,pitch*.75,pitch-.015,pitch-.008,pitch-.004,pitch-.0015]
        return [2*(cell*pitch+d)/span-1 for cell in range(count) for d in distances]+[1.]

    us,vs=sampling(top_width,11),sampling(top_depth,3)

    def top_height(u,v):
        pu,cu=field((u+1)/2,11,top_width)
        pv,cv=field((v+1)/2,3,top_depth)
        return .447+pu*pv*(.0025+.0005*cu*cv)

    top_vertices=[]
    for j in range(ny+1):
        for i in range(nx+1):
            u,v=us[i],vs[j]
            x,y=roundpoint(u,v,top_width,top_depth,top_radius)
            top_vertices.append((x,y,top_height(u,v)))
    boundary=[i for i in range(nx+1)]
    boundary.extend(j*(nx+1)+nx for j in range(1,ny+1))
    boundary.extend(ny*(nx+1)+i for i in range(nx-1,-1,-1))
    boundary.extend(j*(nx+1) for j in range(ny-1,0,-1))
    parameters=[(us[index%(nx+1)],vs[index//(nx+1)]) for index in boundary]
    profiles=[(.220,2.014,.414,.027),(.225,2.038,.438,.038),
              (.240,2.050,.450,.045),(.255,2.050,.450,.045),
              (.270,2.050,.450,.045),(.280,2.050,.450,.045),
              (.295,2.050,.450,.045),(.310,2.050,.450,.045),
              (.325,2.050,.450,.045),(.330,2.050,.450,.045),(.336,2.050,.450,.045),(.3385,2.050,.450,.045),(.340,2.050,.450,.045),(.3415,2.050,.450,.045),(.344,2.050,.450,.045),(.350,2.050,.450,.045),
              (.355,2.050,.450,.045),(.373,2.050,.450,.045),
              (.393,2.050,.450,.045),(.408,2.050,.450,.045),
              (.420,2.040,.434,.038),(.432,2.033,.4276,.032),
              (.447,top_width,top_depth,top_radius)]

    def boundary_point(u,v,profile):
        z,width,depth,radius=profile
        x,y=roundpoint(u,v,width,depth,radius)
        bottom,top=(.22,.34) if z<.34 else (.34,.447)
        ph,ch=field((z-bottom)/(top-bottom),1,top-bottom)
        pu,cu=field((u+1)/2,11,top_width)
        pv,cv=field((v+1)/2,3,top_depth)
        fade=smooth((z-.222)/.018)*smooth((.447-z)/.012)
        front_weight=smooth((abs(v)-.72)/.28)
        side_weight=smooth((abs(u)-.72)/.28)
        y-=math.copysign((.0035*(1-pu*ph)+.0005*(1-cu*ch))*fade*front_weight,y)
        x-=math.copysign((.0030*(1-pv*ph)+.0005*(1-cv*ch))*fade*side_weight,x)
        return x,y,z

    vertices=[];faces=[];count=len(boundary)
    for profile in profiles[:-1]:vertices.extend(boundary_point(u,v,profile) for u,v in parameters)
    top_offset=len(vertices);vertices.extend(top_vertices)
    for ring in range(len(profiles)-2):
        for i in range(count):
            k=(i+1)%count;a=ring*count;b=(ring+1)*count
            faces.append((a+i,a+k,b+k,b+i))
    ring=(len(profiles)-2)*count
    for i in range(count):
        k=(i+1)%count
        faces.append((ring+i,ring+k,top_offset+boundary[k],top_offset+boundary[i]))
    bottom_center=len(vertices);vertices.append((0,0,.220))
    for i in range(count):faces.append((bottom_center,(i+1)%count,i))
    for j in range(ny):
        for i in range(nx):
            a=top_offset+j*(nx+1)+i
            faces.append((a,a+1,a+nx+2,a+nx+1))
    bench=api["mesh_object"]("closed_padded_quilted_bench",vertices,faces,ivory)
    for face in bench.data.polygons:
        if face.center.z<.221:face.use_smooth=False

    # The stitch lies at the compressed channel, below the adjacent padded crest.
    # It is0.8mm in diameter, rather than the old raised2.8mm round piping.
    for column in range(1,11):
        u=2*column/11-1;x=u*top_width/2
        api["tube"]("embedded_top_column_stitch",[(x,top_depth*(j/36-.5),.4473) for j in range(37)],.0004,ivory)
        points=[]
        for profile in profiles[2:]:
            x,y,z=boundary_point(u,-1,profile)
            points.append((x,y-.00015,z))
        api["tube"]("embedded_front_column_stitch",points,.0004,ivory)
    for row in (1,2):
        v=2*row/3-1;y=v*top_depth/2
        api["tube"]("embedded_top_cross_stitch",[(-top_width/2+.014,y,.4473),(top_width/2-.014,y,.4473)],.0004,ivory)
    for sign in (-1,1):
        points=[]
        for i in range(nx+1):
            u=2*i/nx-1
            x,y,z=boundary_point(u,sign,(.34,2.050,.450,.045))
            points.append((x,y+sign*.00015,z))
        api["tube"]("embedded_mid_front_back_stitch",points,.0004,ivory)
    for x in (-.65,.65):api["box"]("bronze_bench_pier",(x,0,.110),(.052,.30,.220),brass,.005)

    return {"source_dimensions_cm": [205,45,45], "top_loft_mm":3,
            "front_seam_sink_mm":4, "side_seam_sink_mm":3.5, "plateau_roll_width_mm":10, "broad_crown_mm":0.5, "stitch_diameter_mm":.8,
            "top_fields":[11,3], "closed_single_skin":True,
            "duplicate_top_cap_removed":True}
