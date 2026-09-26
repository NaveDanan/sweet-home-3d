[CmdletBinding()]
param(
  [Parameter(Mandatory = $true, Position = 0)]
  [string]$InputPath,

  [Parameter(Mandatory = $true, Position = 1)]
  [string]$OutputPath,

  [ValidateSet('CENTIMETER', 'INCH', 'FOOT_DECIMALS')]
  [string]$LengthUnit = 'CENTIMETER'
)

$ErrorActionPreference = 'Stop'
$WorkspaceRoot = [System.IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..\..\..'))
$JdkRoot = Join-Path $WorkspaceRoot '.tools\jdk8u502-b07'
$Java = Join-Path $JdkRoot 'bin\java.exe'
$Javac = Join-Path $JdkRoot 'bin\javac.exe'
$SweetHomeJar = Join-Path $WorkspaceRoot 'sweethome3d-code-r9047-trunk\SweetHome3D\install\SweetHome3D-7.5.jar'
$SourceFile = Join-Path $PSScriptRoot 'src\sh3d\oracle\FurnitureCsvOracle.java'
$ClassesDir = Join-Path $PSScriptRoot 'build\classes'

if (-not (Test-Path -LiteralPath $InputPath -PathType Leaf)) {
  throw "Input home not found: $InputPath"
}
New-Item -ItemType Directory -Force -Path $ClassesDir | Out-Null
& $Javac -encoding UTF-8 -source 8 -target 8 -classpath $SweetHomeJar -d $ClassesDir $SourceFile
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

$ClassPath = $ClassesDir + [System.IO.Path]::PathSeparator + $SweetHomeJar
& $Java '-Djava.awt.headless=true' '-cp' $ClassPath 'sh3d.oracle.FurnitureCsvOracle' `
  ([System.IO.Path]::GetFullPath($InputPath)) ([System.IO.Path]::GetFullPath($OutputPath)) $LengthUnit
exit $LASTEXITCODE

