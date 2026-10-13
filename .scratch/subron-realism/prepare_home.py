"""Copy the user's archive, changing only test window layout in Home.xml."""
from pathlib import Path
import zipfile
import xml.etree.ElementTree as E
source=Path('C:/Users/naved/OneDrive/Documents/our-new-home-v3.sh3d')
target=Path(__file__).parent/'test-home-normal-viewport.sh3d'
settings={'FrameWidth':'1600','FrameHeight':'950','FrameX':'0','FrameY':'0',
          'FrameMaximized':'false','PlanPaneDividerLocation':'300'}
with zipfile.ZipFile(source) as src, zipfile.ZipFile(target,'w',compression=zipfile.ZIP_DEFLATED) as dst:
    for entry in src.infolist():
        data=src.read(entry)
        if entry.filename=='Home.xml':
            root=E.fromstring(data)
            for prop in root.findall('property'):
                name=prop.get('name','').rsplit('.',1)[-1]
                if name in settings: prop.set('value',settings[name])
            data=E.tostring(root,encoding='utf-8',xml_declaration=True)
        dst.writestr(entry,data)
print(target)
