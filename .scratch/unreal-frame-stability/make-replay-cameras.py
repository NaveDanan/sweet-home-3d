import json
import math
import pathlib
import xml.etree.ElementTree as ET
import zipfile

output = pathlib.Path(__file__).parent
with zipfile.ZipFile(r'C:\Users\naved\OneDrive\Documents\our-new-home-v2.sh3d') as archive:
    home = ET.fromstring(archive.read('Home.xml'))
for node in home:
    if node.tag not in ('camera', 'observerCamera'):
        continue
    a = node.attrib
    yaw, pitch = float(a['yaw']), float(a['pitch'])
    camera = dict(
        camera_sequence='0000000000000001',
        camera_kind='observer' if node.tag == 'observerCamera' else 'top',
        position_cm=[float(a[k]) for k in ('x', 'y', 'z')],
        forward=[-math.sin(yaw)*math.cos(pitch), math.cos(yaw)*math.cos(pitch), -math.sin(pitch)],
        up=[-math.sin(yaw)*math.sin(pitch), math.cos(yaw)*math.sin(pitch), math.cos(pitch)],
        horizontal_field_of_view_degrees=math.degrees(float(a['fieldOfView'])),
        time_epoch_millis=int(a['time']), sun=None,
    )
    (output / f"{camera['camera_kind']}-camera.json").write_text(json.dumps(camera, indent=2))

# A repeatable overview of the same Home Model, without changing its saved cameras.
position, target = [1400.0, 1900.0, 1600.0], [450.0, 700.0, 80.0]
forward = [b-a for a,b in zip(position,target)]
length = math.sqrt(sum(v*v for v in forward))
forward = [v/length for v in forward]
up = [-forward[0]*forward[2], -forward[1]*forward[2], 1-forward[2]**2]
length = math.sqrt(sum(v*v for v in up))
camera.update(camera_kind='top', position_cm=position, forward=forward, up=[v/length for v in up])
(output / 'overview-camera.json').write_text(json.dumps(camera, indent=2))
