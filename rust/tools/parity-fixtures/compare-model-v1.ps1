[CmdletBinding()]
param(
  [Parameter(Position = 0)]
  [string]$InputPath = 'C:\Users\naved\OneDrive\Documents\our-new-home-v2.sh3d'
)

$ErrorActionPreference = 'Stop'
$RustRoot = [System.IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..\..'))
$JavaOracle = Join-Path $RustRoot 'oracle\java\run.ps1'
$InputPath = [System.IO.Path]::GetFullPath($InputPath)
$ScratchRoot = Join-Path $RustRoot 'oracle\java\build\model-parity'
$OracleJson = Join-Path $ScratchRoot 'java-v1.json'

if (-not (Test-Path -LiteralPath $InputPath -PathType Leaf)) {
  throw "Home file not found: $InputPath"
}

New-Item -ItemType Directory -Force -Path $ScratchRoot | Out-Null
$PreviousOracleJson = $env:SH3D_JAVA_ORACLE_JSON
try {
  & $JavaOracle file $InputPath |
      Set-Content -LiteralPath $OracleJson -Encoding utf8NoBOM
  if ($LASTEXITCODE -ne 0) {
    throw "Java oracle failed with exit code $LASTEXITCODE"
  }

  $env:SH3D_JAVA_ORACLE_JSON = $OracleJson
  try {
    & cargo run --quiet --manifest-path (Join-Path $RustRoot 'Cargo.toml') `
        -p sh3d-model-oracle -- compare $InputPath
    if ($LASTEXITCODE -ne 0) {
      throw "Rust / Java model comparison failed with exit code $LASTEXITCODE"
    }
  } finally {
    if ($null -eq $PreviousOracleJson) {
      Remove-Item Env:SH3D_JAVA_ORACLE_JSON -ErrorAction SilentlyContinue
    } else {
      $env:SH3D_JAVA_ORACLE_JSON = $PreviousOracleJson
    }
  }
} finally {
  Remove-Item -LiteralPath $OracleJson -Force -ErrorAction SilentlyContinue
  if ((Test-Path -LiteralPath $ScratchRoot -PathType Container) -and
      -not (Get-ChildItem -LiteralPath $ScratchRoot -Force)) {
    Remove-Item -LiteralPath $ScratchRoot -Force -ErrorAction SilentlyContinue
  }
}
