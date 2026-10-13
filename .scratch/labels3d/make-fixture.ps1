$fixturePath = Join-Path $PSScriptRoot 'visible-text.sh3d'
$xml = @'
<?xml version="1.0"?>
<home version="7200" name="visible-text.sh3d" camera="topCamera" wallHeight="250">
 <property name="com.eteks.sweethome3d.SweetHome3D.PlanScale" value="0.8"/>
 <environment groundColor="A3AD99" skyColor="CCE4FC" lightColor="D0D0D0"/>
 <compass x="-150" y="50" diameter="100" visible="false"/>
 <camera attribute="topCamera" x="300" y="780" z="700" yaw="3.1415927" pitch="0.85" fieldOfView="1.0995575"/>
 <observerCamera attribute="observerCamera" x="300" y="650" z="170" yaw="3.1415927" pitch="0.15" fieldOfView="1.0995575"/>
 <room id="floor" floorColor="EFE8DC" ceilingVisible="false" areaVisible="false">
  <point x="0" y="0"/><point x="600" y="0"/><point x="600" y="450"/><point x="0" y="450"/>
 </room>
 <wall id="back" xStart="0" yStart="0" xEnd="600" yEnd="0" thickness="12" height="160" leftSideColor="D0D0D0" rightSideColor="D0D0D0"/>
 <label id="floor-text" x="300" y="340" pitch="0" color="173DB0"><textStyle fontName="Arial" fontSize="50" bold="true"/><text>Visible in 3D</text></label>
 <label id="standing-text" x="300" y="110" pitch="1.5707964" elevation="50" color="C02B24"><textStyle fontName="Times New Roman" fontSize="42" italic="true"/><text>Vertical text</text></label>
 <label id="plan-only" x="300" y="430" color="111111"><textStyle fontName="Arial" fontSize="24"/><text>Plan only</text></label>
</home>
'@
$stream = [System.IO.File]::Create($fixturePath)
$archive = [System.IO.Compression.ZipArchive]::new($stream,[System.IO.Compression.ZipArchiveMode]::Create)
$entry = $archive.CreateEntry('Home.xml')
$writer = [System.IO.StreamWriter]::new($entry.Open())
$writer.Write($xml)
$writer.Dispose()
$archive.Dispose()
$stream.Dispose()
