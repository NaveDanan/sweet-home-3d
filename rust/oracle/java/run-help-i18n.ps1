[CmdletBinding()]
param()

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
[Console]::OutputEncoding = [System.Text.UTF8Encoding]::new($false)
$OutputEncoding = [Console]::OutputEncoding

$WorkspaceRoot = [System.IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..\..\..'))
$JdkRoot = Join-Path $WorkspaceRoot '.tools\jdk8u502-b07'
$Java = Join-Path $JdkRoot 'bin\java.exe'
$Javac = Join-Path $JdkRoot 'bin\javac.exe'
$SweetHomeJar = Join-Path $WorkspaceRoot `
    'sweethome3d-code-r9047-trunk\SweetHome3D\install\SweetHome3D-7.5.jar'
$SourceFile = Join-Path $PSScriptRoot 'src\sh3d\oracle\HelpI18nOracle.java'
$ClassesDir = Join-Path $PSScriptRoot 'build\classes'

foreach ($requiredFile in @($Java, $Javac, $SweetHomeJar, $SourceFile)) {
  if (-not (Test-Path -LiteralPath $requiredFile -PathType Leaf)) {
    throw "Required file not found: $requiredFile"
  }
}

New-Item -ItemType Directory -Force -Path $ClassesDir | Out-Null
& $Javac -encoding UTF-8 -source 8 -target 8 -classpath $SweetHomeJar `
    -d $ClassesDir $SourceFile
if ($LASTEXITCODE -ne 0) {
  exit $LASTEXITCODE
}

& $Java '-Dfile.encoding=UTF-8' "-Dsh3d.oracle.root=$WorkspaceRoot" `
    -cp "$ClassesDir;$SweetHomeJar" sh3d.oracle.HelpI18nOracle
exit $LASTEXITCODE
