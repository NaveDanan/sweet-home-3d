[CmdletBinding()]
param()

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

$fixtureGateFixturePath = 'C:\Users\naved\OneDrive\Documents\our-new-home-v2.sh3d'
$fixtureGateExpectedFixtureHash = 'D4707153C84C64ABD8C39819AA7FA9CE7CB5DF0343DFFB4C06435EDDCCDCB5B0'
$fixtureGateExpectedOracleHash = 'B6150E0CB7587718C18945CA015598285A5673AE2AE312C63B84BD0F0D1D5287'
$fixtureGateRequiredEntries = @('Home', 'Home.xml', 'ContentDigests')
$fixtureGateOracleScript = [System.IO.Path]::GetFullPath(
  (Join-Path $PSScriptRoot '..\..\oracle\java\run.ps1'))

function Get-FixtureGateStringSha256 {
  param(
    [Parameter(Mandatory = $true)]
    [string]$Text
  )

  $fixtureGateSha256 = [System.Security.Cryptography.SHA256]::Create()
  try {
    $fixtureGateBytes = [System.Text.Encoding]::UTF8.GetBytes($Text)
    return ([System.BitConverter]::ToString(
        $fixtureGateSha256.ComputeHash($fixtureGateBytes))).Replace('-', '')
  } finally {
    $fixtureGateSha256.Dispose()
  }
}

function Assert-FixtureGateEqual {
  param(
    [Parameter(Mandatory = $true)]
    $Actual,

    [Parameter(Mandatory = $true)]
    $Expected,

    [Parameter(Mandatory = $true)]
    [string]$Description
  )

  if ($Actual -ne $Expected) {
    throw "$Description mismatch: expected '$Expected', got '$Actual'"
  }
}

if (-not (Test-Path -LiteralPath $fixtureGateFixturePath -PathType Leaf)) {
  throw "Real-project fixture is unavailable at '$fixtureGateFixturePath'. No file was copied or modified."
}
if (-not (Test-Path -LiteralPath $fixtureGateOracleScript -PathType Leaf)) {
  throw "Java reference oracle is unavailable at '$fixtureGateOracleScript'."
}

try {
  $fixtureGateFixtureHashBefore =
      (Get-FileHash -LiteralPath $fixtureGateFixturePath -Algorithm SHA256).Hash
} catch {
  throw "Real-project fixture couldn't be read at '$fixtureGateFixturePath'. No file was copied or modified. $($_.Exception.Message)"
}
Assert-FixtureGateEqual $fixtureGateFixtureHashBefore $fixtureGateExpectedFixtureHash `
    'Real-project fixture SHA-256'

Add-Type -AssemblyName System.IO.Compression
$fixtureGateArchiveStream = $null
$fixtureGateArchive = $null
try {
  $fixtureGateArchiveStream = [System.IO.File]::Open(
    $fixtureGateFixturePath,
    [System.IO.FileMode]::Open,
    [System.IO.FileAccess]::Read,
    [System.IO.FileShare]::ReadWrite)
  $fixtureGateArchive = [System.IO.Compression.ZipArchive]::new(
    $fixtureGateArchiveStream,
    [System.IO.Compression.ZipArchiveMode]::Read,
    $false)
  $fixtureGateEntryNames = @($fixtureGateArchive.Entries | ForEach-Object FullName)

  foreach ($fixtureGateRequiredEntry in $fixtureGateRequiredEntries) {
    if ($fixtureGateEntryNames -cnotcontains $fixtureGateRequiredEntry) {
      throw "ZIP entry '$fixtureGateRequiredEntry' is missing from the real-project fixture."
    }
  }
} catch {
  throw "Real-project fixture ZIP validation failed. No file was copied or modified. $($_.Exception.Message)"
} finally {
  if ($null -ne $fixtureGateArchive) {
    $fixtureGateArchive.Dispose()
  } elseif ($null -ne $fixtureGateArchiveStream) {
    $fixtureGateArchiveStream.Dispose()
  }
}

$fixtureGateOracleOutputOneLines = @(
  & $fixtureGateOracleScript file $fixtureGateFixturePath
)
if ($LASTEXITCODE -ne 0) {
  throw "Java reference oracle run 1 failed with exit code $LASTEXITCODE."
}
$fixtureGateOracleOutputOne = [string]::Join(
  [System.Environment]::NewLine,
  [string[]]$fixtureGateOracleOutputOneLines)

$fixtureGateOracleOutputTwoLines = @(
  & $fixtureGateOracleScript file $fixtureGateFixturePath
)
if ($LASTEXITCODE -ne 0) {
  throw "Java reference oracle run 2 failed with exit code $LASTEXITCODE."
}
$fixtureGateOracleOutputTwo = [string]::Join(
  [System.Environment]::NewLine,
  [string[]]$fixtureGateOracleOutputTwoLines)

$fixtureGateOracleHashOne = Get-FixtureGateStringSha256 $fixtureGateOracleOutputOne
$fixtureGateOracleHashTwo = Get-FixtureGateStringSha256 $fixtureGateOracleOutputTwo
Assert-FixtureGateEqual $fixtureGateOracleHashOne $fixtureGateExpectedOracleHash `
    'Java oracle output SHA-256 (run 1)'
Assert-FixtureGateEqual $fixtureGateOracleHashTwo $fixtureGateExpectedOracleHash `
    'Java oracle output SHA-256 (run 2)'
Assert-FixtureGateEqual $fixtureGateOracleOutputTwo $fixtureGateOracleOutputOne `
    'Java oracle deterministic output'

try {
  $fixtureGateOracleDocument = $fixtureGateOracleOutputOne | ConvertFrom-Json
} catch {
  throw "Java oracle output isn't valid JSON. $($_.Exception.Message)"
}

Assert-FixtureGateEqual $fixtureGateOracleDocument.home.version 7400 'Home version'
Assert-FixtureGateEqual $fixtureGateOracleDocument.home.counts.furnitureRecursive 51 `
    'Recursive furniture count'
Assert-FixtureGateEqual $fixtureGateOracleDocument.home.counts.walls 21 'Wall count'
Assert-FixtureGateEqual $fixtureGateOracleDocument.home.counts.rooms 7 'Room count'
Assert-FixtureGateEqual $fixtureGateOracleDocument.home.counts.dimensionLines 8 `
    'Dimension-line count'

$fixtureGateFixtureHashAfter =
    (Get-FileHash -LiteralPath $fixtureGateFixturePath -Algorithm SHA256).Hash
Assert-FixtureGateEqual $fixtureGateFixtureHashAfter $fixtureGateExpectedFixtureHash `
    'Real-project fixture SHA-256 after verification'

Write-Host 'PASS: real-project parity fixture is authentic, readable, and deterministic.'
Write-Host "  Fixture: $fixtureGateFixturePath"
Write-Host "  Fixture SHA-256: $fixtureGateFixtureHashAfter"
Write-Host "  Oracle SHA-256: $fixtureGateOracleHashOne (identical across 2 runs)"
Write-Host '  Counts: version=7400, furniture=51, walls=21, rooms=7, dimensionLines=8'
