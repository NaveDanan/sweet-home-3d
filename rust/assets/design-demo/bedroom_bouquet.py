"""Original Source16 bedside flowers; vase and blossom sizes stay physical."""
import math
import random
from mathutils import Vector

def build_bedside_bouquet(api):
    material=api["material"]; lathe=api["lathe"]; cylinder=api["cylinder"]
    tube=api["tube"]; brass=api["brass"]

    """Original dusty roses, cascading orchids and branched stems in a fluted vase."""
    vase = material("clear_glass_fluted_vase",(.66,.65,.57),.09,opacity=.42)
    petal_mats = [material("rose_outer_dusty_pink",(.65,.36,.30),.78),
                  material("rose_middle_pink",(.53,.26,.22),.78),
                  material("rose_inner_ochre",(.40,.17,.14),.80)]
    orchid = material("orchid_ivory_petal",(.91,.88,.80),.75)
    throat = material("orchid_ochre_throat",(.63,.46,.16),.78)
    stem = material("botanical_stem",(.13,.17,.075),.87)
    twig = material("bouquet_branch",(.22,.19,.12),.89)
    lathe("vase_bulb_and_fluted_neck",[(.052,0),(.062,.015),(.076,.052),
          (.074,.085),(.044,.121),(.045,.228),(.048,.237),(.039,.237),(.037,.129)],vase,64)
    cylinder("vase_bronze_foot",(0,0,.005),.055,.010,brass,48)
    for i in range(28):
        angle = math.tau*i/28
        tube("vase_vertical_flute",[(.045*math.cos(angle),.045*math.sin(angle),z)
             for z in [.124,.15,.20,.231]],.0012,vase)
    tube = api["tube"]
    rose = api["rose_blossom"]
    orchid_flower = api["orchid_blossom"]
    leaf = api["botanical_leaf"]
    lathe = api["lathe"]
    surface = api["botanical_surface"]
    leaves = api["leaves"]

    # Main rose heads form a 65–75 cm crown, leaving the full 90 cm envelope to
    # the fine twig sprays. The lower flowers face the room with a loose cascade.
    roses = [
        (-.270, .075, .640, .052), (-.165, .145, .690, .048),
        (-.055, .160, .720, .046), (.060, .140, .690, .055),
        (.190, .125, .665, .058), (.295, .060, .610, .055),
        (.255, -.065, .510, .052), (.180, -.130, .460, .050),
        (.045, -.095, .545, .048), (-.110, -.065, .535, .049),
        (-.270, -.030, .585, .047), (.090, .045, .610, .052),
        (-.115, .035, .645, .047), (.270, .120, .715, .050),
    ]
    for index, (x, y, z, radius) in enumerate(roses):
        tube("rose_stem", [(.016*math.sin(index), .010*math.cos(index), .05),
                           (x*.38, y*.38, .32), (x*.70, y*.75, z-.15), (x,y,z)], .0022, stem)
        rose((x,y,z), (x*.55,-.85,.45+index*.035), radius, petal_mats, 1810+index)
        leaf((x*.68,y*.68,z-.17),(x+.08,y+.025,.035),.075,.019,leaves[index%len(leaves)])

    orchids = [
        (-.120,-.155,.305,.045), (-.160,-.160,.375,.048),
        (-.175,-.170,.452,.050), (-.135,-.160,.525,.050),
        (-.090,-.145,.593,.047), (-.018,-.120,.650,.050),
        (.055,.090,.885,.050), (.170,.075,.795,.049),
    ]
    tube("cascading_orchid_stem", [(.016,0,.12),(.045,-.030,.61),
                                  (-.080,-.14,.64),(-.165,-.17,.42),(-.12,-.155,.30)], .0021, stem)
    for index, (x,y,z,radius) in enumerate(orchids):
        tube("orchid_flower_stem", [(0,.02,.18),(x*.7,y*.7,z-.065),(x,y,z)], .0017, stem)
        orchid_flower((x,y,z),(x*.4,-1,.28),radius,orchid,throat)

    rng = random.Random(1815)
    for index in range(44):
        angle = math.tau*index/44
        reach = rng.uniform(.20,.30)
        center = (.54*reach*math.cos(angle),.42*reach*math.sin(angle),rng.uniform(.36,.59))
        direction = (math.cos(angle),math.sin(angle),rng.uniform(-.24,.45))
        leaf(center,direction,rng.uniform(.075,.13),rng.uniform(.014,.025),leaves[index%len(leaves)])

    # Tall and lateral sprays remain sparse. Balanced lateral tips keep the vase
    # near the model's XY center when Home uses its actual measured dimensions.
    sprays = [
        ((-.03,.04,.21),(-.230,.110,1.025)),
        ((-.02,.03,.22),(-.448,.050,.680)),
        ((.02,.03,.23),(.446,.070,.810)),
        ((.01,.05,.22),(.235,.242,.755)),
        ((-.01,.025,.22),(-.170,-.242,.600)),
    ]
    for spray_index, (origin, endpoint) in enumerate(sprays):
        start, end = Vector(origin), Vector(endpoint)
        points = [tuple(start.lerp(end,j/10)+Vector((.014*math.sin(j*.52),.004*math.sin(j*.83),0)))
                  for j in range(11)]
        tube("branching_bouquet_twig",points,.0018,twig)
        for index,j in enumerate((4,6,8,10)):
            attach = Vector(points[j])
            direction = Vector(((-1 if (index+spray_index)%2 else 1)*.025,
                                rng.uniform(-.030,.030), .040 if j<10 else .002))
            # The last tall bud ends near104 cm; lateral shoots stay within the
            # nominal floral envelope rather than adding invisible bound markers.
            if j==10 and spray_index==0: direction=Vector((0,0,.001))
            tip = attach+direction
            tube("fine_bouquet_twig",[tuple(attach),tuple(attach.lerp(tip,.65)),tuple(tip)],.0010,twig)
            bud=lathe("ivory_twig_bud",[(.001,0),(.003,.004),(.003,.008),(.0006,.015)],orchid,12)
            bud.location=tip
            bud.rotation_euler=Vector((0,0,1)).rotation_difference(direction).to_euler()

    # Original tiny five-petal statice florets add the violet branched sprays seen
    # in both references. Their individual scale is millimetres, not rose scale.
    violet = api["material"]("statice_violet_petal",(.155,.115,.245),.84)
    for spray_index, endpoint in enumerate(((-.12,-.015,.78),(.29,.05,.55),(-.29,.12,.64))):
        start=Vector((.008,.005,.24)); end=Vector(endpoint)
        tube("statice_stem",[tuple(start),tuple(start.lerp(end,.62)),tuple(end)],.0011,stem)
        for cluster in range(12):
            angle=cluster*2.399963
            center=end+Vector((.028*math.cos(angle),.022*math.sin(angle),-.09+cluster*.007))
            tube("statice_branch",[tuple(start.lerp(end,.84)),tuple(center)],.0006,stem)
            for floret in range(3):
                base=center+Vector((rng.uniform(-.008,.008),rng.uniform(-.008,.008),rng.uniform(-.006,.006)))
                for petal in range(5):
                    a=math.tau*petal/5
                    radial=Vector((math.cos(a),math.sin(a),0)); tangent=Vector((-math.sin(a),math.cos(a),0))
                    verts=[tuple(base),tuple(base+radial*.004+tangent*.0014+Vector((0,0,.001))),
                           tuple(base+radial*.005+Vector((0,0,.0005))),
                           tuple(base+radial*.004-tangent*.0014+Vector((0,0,.001)))]
                    surface("statice_open_floret",verts,[(0,1,2),(0,2,3)],violet)

    return {"inferred_source_dimensions_cm":[89.6732986,51.8860012,104.1000009],
            "vase_diameter_height_cm":[15.2,23.7],
            "rose_diameters_cm":[2*row[3]*100 for row in roses],
            "orchid_diameters_cm":[2*row[3]*100 for row in orchids],
            "home_elevation_cm":28,
            "home_bbox_center_xy_for_vase_xy_60_1068_4_cm":[61.2112007,1069.7322502],
            "source":"Photographic inference from PDF p38/p39; not printed metadata"}
