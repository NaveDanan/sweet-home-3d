from pathlib import Path
import zipfile
import xml.etree.ElementTree as ET

root = Path(__file__).resolve().parents[2]
source = root / '.scratch/home-modify-responsiveness/our-new-home-v2-repro.sh3d'
target = Path(__file__).with_name('ungrouped-home.sh3d')
with zipfile.ZipFile(source) as archive:
    home = ET.fromstring(archive.read('Home.xml'))
    home.set('name', 'Level and text parity test')
    def flatten(group):
        for child in list(group):
            if child.tag == 'furnitureGroup':
                yield from flatten(child)
            elif child.tag in ('pieceOfFurniture', 'doorOrWindow', 'light'):
                yield child
    for group in list(home.findall('furnitureGroup')):
        home.remove(group)
        home.extend(flatten(group))
    with zipfile.ZipFile(target, 'w', zipfile.ZIP_DEFLATED) as output:
        for item in archive.infolist():
            if item.filename not in ('Home', 'Home.xml'):
                output.writestr(item.filename, archive.read(item.filename))
        output.writestr('Home.xml', ET.tostring(home, encoding='utf-8', xml_declaration=True))
print(target)
