[CmdletBinding()]
param(
  [Parameter(Position = 0)]
  [ValidateSet('default', 'file')]
  [string]$Command = 'default',

  [Parameter(Position = 1)]
  [string]$InputPath
)

$ErrorActionPreference = 'Stop'

$WorkspaceRoot = [System.IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..\..\..'))
$JdkRoot = Join-Path $WorkspaceRoot '.tools\jdk8u502-b07'
$Java = Join-Path $JdkRoot 'bin\java.exe'
$Javac = Join-Path $JdkRoot 'bin\javac.exe'
$SweetHomeRoot = Join-Path $WorkspaceRoot 'sweethome3d-code-r9047-trunk\SweetHome3D'
$SweetHomeJar = Join-Path $SweetHomeRoot 'install\SweetHome3D-7.5.jar'
$SourceFile = Join-Path $PSScriptRoot 'src\sh3d\oracle\HomeOracle.java'
$ClassesDir = Join-Path $PSScriptRoot 'build\classes'

if (-not (Test-Path -LiteralPath $Javac -PathType Leaf)) {
  throw "JDK compiler not found at $Javac"
}
if (-not (Test-Path -LiteralPath $SweetHomeJar -PathType Leaf)) {
  throw "Source-built Sweet Home 3D JAR not found at $SweetHomeJar"
}
if ($Command -eq 'file' -and [string]::IsNullOrWhiteSpace($InputPath)) {
  throw "The file command requires an input path"
}

New-Item -ItemType Directory -Force -Path $ClassesDir | Out-Null
& $Javac -encoding UTF-8 -source 8 -target 8 -classpath $SweetHomeJar -d $ClassesDir $SourceFile
if ($LASTEXITCODE -ne 0) {
  exit $LASTEXITCODE
}

$ClassPath = $ClassesDir + [System.IO.Path]::PathSeparator + $SweetHomeJar
$OracleArgs = @('-Djava.awt.headless=true', '-cp', $ClassPath, 'sh3d.oracle.HomeOracle', $Command)
if ($Command -eq 'file') {
  $OracleArgs += [System.IO.Path]::GetFullPath($InputPath)
}
& $Java @OracleArgs
exit $LASTEXITCODE
