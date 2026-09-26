[CmdletBinding()]
param(
  [Parameter(Mandatory = $true)]
  [ValidateSet('java', 'rust')]
  [string]$Target,

  [Parameter(Mandatory = $true)]
  [string]$OutputPath,

  [string]$InputPath = 'C:\Users\naved\OneDrive\Documents\our-new-home-v2.sh3d',

  [ValidateRange(0, 240)]
  [int]$RenderWaitSeconds = 30,

  [ValidateRange(1, 20)]
  [int]$StableAttempts = 8,

  [string]$SendKeysBeforeCapture,

  [switch]$KeepRunning
)

# Captures the main window of the original Java application or of the Rust port
# under one identical profile: outer window 1056x818 at (20,20), isolated user
# data, the immutable real project opened read-only, and a stability rule that
# rejects frames disturbed by host noise (transient popups, focus changes,
# asynchronous maximized-state restoration).

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

if ($env:OS -ne 'Windows_NT') {
  throw 'The parity capture requires Windows.'
}

$WorkspaceRoot = [System.IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..\..\..'))
$InputPath = [System.IO.Path]::GetFullPath($InputPath)
$OutputPath = [System.IO.Path]::GetFullPath($OutputPath)
$ExpectedWindowName = [System.IO.Path]::GetFileName($InputPath)
$CaptureRoot = Join-Path $PSScriptRoot "build\ui-parity-$Target"

$Java = Join-Path $WorkspaceRoot '.tools\jdk8u502-b07\bin\javaw.exe'
$SweetHomeRoot = Join-Path $WorkspaceRoot 'sweethome3d-code-r9047-trunk\SweetHome3D'
$SweetHomeJar = Join-Path $SweetHomeRoot 'install\SweetHome3D-7.5.jar'
$RustApp = Join-Path $WorkspaceRoot 'rust\target\release\sh3d-app.exe'

Add-Type -AssemblyName System.Drawing
Add-Type -AssemblyName System.Windows.Forms
Add-Type -AssemblyName Microsoft.VisualBasic
if ($null -eq ('Sh3dParity.NativeMethods' -as [type])) {
  Add-Type @'
using System;
using System.Runtime.InteropServices;

namespace Sh3dParity {
  public static class NativeMethods {
    [StructLayout(LayoutKind.Sequential)]
    public struct RECT {
      public int Left;
      public int Top;
      public int Right;
      public int Bottom;
    }

    [DllImport("user32.dll")]
    public static extern bool GetWindowRect(IntPtr handle, out RECT rect);

    [DllImport("user32.dll")]
    public static extern bool MoveWindow(
        IntPtr handle, int x, int y, int width, int height, bool repaint);

    [DllImport("user32.dll")]
    public static extern bool SetForegroundWindow(IntPtr handle);

    [DllImport("user32.dll")]
    public static extern bool ShowWindow(IntPtr handle, int command);
  }
}
'@
}

function ConvertTo-CommandLineArgument {
  param([Parameter(Mandatory = $true)][string]$Value)
  if ($Value -notmatch '[\s"]') { return $Value }
  return '"' + $Value.Replace('"', '\"') + '"'
}

function Get-WindowBytes {
  param(
    [Parameter(Mandatory = $true)]$Rect,
    [Parameter(Mandatory = $true)][int]$Width,
    [Parameter(Mandatory = $true)][int]$Height
  )
  $bitmap = New-Object System.Drawing.Bitmap $Width, $Height
  $graphics = [System.Drawing.Graphics]::FromImage($bitmap)
  try {
    $graphics.CopyFromScreen(
      $Rect.Left, $Rect.Top, 0, 0, $bitmap.Size,
      [System.Drawing.CopyPixelOperation]::SourceCopy)
  } finally {
    $graphics.Dispose()
  }
  return $bitmap
}

function Get-BitmapDigest {
  param([Parameter(Mandatory = $true)][System.Drawing.Bitmap]$Bitmap)
  $rectangle = New-Object System.Drawing.Rectangle 0, 0, $Bitmap.Width, $Bitmap.Height
  $data = $Bitmap.LockBits(
    $rectangle,
    [System.Drawing.Imaging.ImageLockMode]::ReadOnly,
    [System.Drawing.Imaging.PixelFormat]::Format32bppRgb)
  try {
    $length = [Math]::Abs($data.Stride) * $Bitmap.Height
    $buffer = New-Object byte[] $length
    [System.Runtime.InteropServices.Marshal]::Copy($data.Scan0, $buffer, 0, $length)
  } finally {
    $Bitmap.UnlockBits($data)
  }
  $sha = [System.Security.Cryptography.SHA256]::Create()
  try {
    return [BitConverter]::ToString($sha.ComputeHash($buffer)).Replace('-', '')
  } finally {
    $sha.Dispose()
  }
}

foreach ($requiredFile in @($InputPath)) {
  if (-not (Test-Path -LiteralPath $requiredFile -PathType Leaf)) {
    throw "Required file not found: $requiredFile"
  }
}

$FixtureHashBefore = (Get-FileHash -LiteralPath $InputPath -Algorithm SHA256).Hash

Remove-Item -LiteralPath $CaptureRoot -Recurse -Force -ErrorAction SilentlyContinue
New-Item -ItemType Directory -Force -Path `
    $CaptureRoot, ([System.IO.Path]::GetDirectoryName($OutputPath)) | Out-Null

$PreviousUserDataRoot = $env:SH3D_USER_DATA_ROOT
$Process = $null
try {
  if ($Target -eq 'java') {
    foreach ($requiredFile in @($Java, $SweetHomeJar)) {
      if (-not (Test-Path -LiteralPath $requiredFile -PathType Leaf)) {
        throw "Required file not found: $requiredFile"
      }
    }
    $preferences = Join-Path $CaptureRoot 'preferences'
    $application = Join-Path $CaptureRoot 'application'
    $javaPreferences = Join-Path $CaptureRoot 'java-preferences'
    New-Item -ItemType Directory -Force -Path $preferences, $application, $javaPreferences | Out-Null
    $arguments = @(
      '-Xmx2048m',
      '-Dcom.eteks.sweethome3d.singleInstance=false',
      "-Dcom.eteks.sweethome3d.preferencesFolder=$preferences",
      "-Dcom.eteks.sweethome3d.applicationFolders=$application",
      "-Djava.util.prefs.userRoot=$javaPreferences",
      '-jar',
      $SweetHomeJar,
      $InputPath
    ) | ForEach-Object { ConvertTo-CommandLineArgument $_ }
    $Process = Start-Process -FilePath $Java -ArgumentList $arguments `
        -WorkingDirectory $SweetHomeRoot -PassThru
  } else {
    if (-not (Test-Path -LiteralPath $RustApp -PathType Leaf)) {
      throw "Required file not found: $RustApp"
    }
    $env:SH3D_USER_DATA_ROOT = Join-Path $CaptureRoot 'user-data'
    New-Item -ItemType Directory -Force -Path $env:SH3D_USER_DATA_ROOT | Out-Null
    $Process = Start-Process -FilePath $RustApp `
        -ArgumentList @((ConvertTo-CommandLineArgument $InputPath)) `
        -WorkingDirectory $WorkspaceRoot -PassThru
  }

  $deadline = [DateTime]::UtcNow.AddSeconds(180)
  do {
    Start-Sleep -Milliseconds 500
    $Process.Refresh()
    if ($Process.HasExited) {
      throw "The $Target application exited before its window opened (exit code $($Process.ExitCode))."
    }
    $windowTitle = $Process.MainWindowTitle
    $windowHandle = $Process.MainWindowHandle
  } while (($windowHandle -eq [IntPtr]::Zero -or
      $windowTitle -notlike "*$ExpectedWindowName*") -and
      [DateTime]::UtcNow -lt $deadline)

  if ($windowHandle -eq [IntPtr]::Zero -or
      $windowTitle -notlike "*$ExpectedWindowName*") {
    throw "The $Target application didn't expose the expected project window (title '$windowTitle')."
  }

  Start-Sleep -Seconds $RenderWaitSeconds

  $accepted = $null
  $acceptedDigest = $null
  for ($attempt = 1; $attempt -le $StableAttempts; $attempt++) {
    [Sh3dParity.NativeMethods]::ShowWindow($windowHandle, 9) | Out-Null
    Start-Sleep -Milliseconds 400
    if (-not [Sh3dParity.NativeMethods]::MoveWindow(
        $windowHandle, 20, 20, 1056, 818, $true)) {
      throw "Failed to size the $Target window."
    }
    [Sh3dParity.NativeMethods]::SetForegroundWindow($windowHandle) | Out-Null
    Start-Sleep -Milliseconds 1500

    if (-not [string]::IsNullOrEmpty($SendKeysBeforeCapture)) {
      [Microsoft.VisualBasic.Interaction]::AppActivate($Process.Id)
      Start-Sleep -Milliseconds 400
      [System.Windows.Forms.SendKeys]::SendWait($SendKeysBeforeCapture)
      Start-Sleep -Milliseconds 1200
    }

    $rect = New-Object Sh3dParity.NativeMethods+RECT
    if (-not [Sh3dParity.NativeMethods]::GetWindowRect($windowHandle, [ref]$rect)) {
      throw "Failed to read the $Target window bounds."
    }
    $width = $rect.Right - $rect.Left
    $height = $rect.Bottom - $rect.Top
    if ($width -ne 1056 -or $height -ne 818) {
      Write-Host "  attempt ${attempt}: window is ${width}x${height}, retrying"
      continue
    }

    $first = Get-WindowBytes -Rect $rect -Width $width -Height $height
    try {
      $firstDigest = Get-BitmapDigest -Bitmap $first
      Start-Sleep -Milliseconds 1500
      $rectCheck = New-Object Sh3dParity.NativeMethods+RECT
      [Sh3dParity.NativeMethods]::GetWindowRect($windowHandle, [ref]$rectCheck) | Out-Null
      if (($rectCheck.Right - $rectCheck.Left) -ne 1056 -or
          ($rectCheck.Bottom - $rectCheck.Top) -ne 818 -or
          $rectCheck.Left -ne $rect.Left -or $rectCheck.Top -ne $rect.Top) {
        Write-Host "  attempt ${attempt}: window moved during capture, retrying"
        continue
      }
      $second = Get-WindowBytes -Rect $rect -Width $width -Height $height
      try {
        $secondDigest = Get-BitmapDigest -Bitmap $second
      } finally {
        $second.Dispose()
      }
      if ($firstDigest -ne $secondDigest) {
        Write-Host "  attempt ${attempt}: frame not stable, retrying"
        continue
      }
      $accepted = $first.Clone()
      $acceptedDigest = $firstDigest
    } finally {
      $first.Dispose()
    }
    break
  }

  if ($null -eq $accepted) {
    throw "No stable ${Target} frame could be captured in $StableAttempts attempts."
  }

  $Process.Refresh()
  $windowTitle = $Process.MainWindowTitle
  if ($windowTitle.StartsWith('*')) {
    throw "The $Target application marked the read-only fixture modified: $windowTitle"
  }

  try {
    $accepted.Save($OutputPath, [System.Drawing.Imaging.ImageFormat]::Png)
    $colors = New-Object 'System.Collections.Generic.HashSet[int]'
    $minimumLuminance = 255
    $maximumLuminance = 0
    for ($y = 0; $y -lt $accepted.Height; $y += 32) {
      for ($x = 0; $x -lt $accepted.Width; $x += 32) {
        $color = $accepted.GetPixel($x, $y)
        $colors.Add($color.ToArgb()) | Out-Null
        $luminance = [int](0.2126 * $color.R + 0.7152 * $color.G + 0.0722 * $color.B)
        $minimumLuminance = [Math]::Min($minimumLuminance, $luminance)
        $maximumLuminance = [Math]::Max($maximumLuminance, $luminance)
      }
    }
    if ($colors.Count -lt 25 -or $maximumLuminance - $minimumLuminance -lt 80) {
      throw "Captured $Target image appears blank (sampled colors=$($colors.Count))."
    }
  } finally {
    $accepted.Dispose()
  }

  $fixtureHashAfter = (Get-FileHash -LiteralPath $InputPath -Algorithm SHA256).Hash
  if ($fixtureHashAfter -ne $FixtureHashBefore) {
    throw "Fixture SHA-256 changed: before $FixtureHashBefore, after $fixtureHashAfter"
  }

  $screenshot = Get-Item -LiteralPath $OutputPath
  Write-Host "PASS: stable $Target main-window capture."
  Write-Host "  Window: $windowTitle (1056x818 at 20,20)"
  Write-Host "  Process id: $($Process.Id)"
  Write-Host "  Screenshot: $($screenshot.FullName)"
  Write-Host "  Screenshot bytes: $($screenshot.Length)"
  Write-Host "  Pixel digest: $acceptedDigest"
  Write-Host "  Sampled colors: $($colors.Count), luminance: $minimumLuminance..$maximumLuminance"
  Write-Host "  Fixture SHA-256 before/after: $fixtureHashAfter"
} finally {
  if (-not $KeepRunning -and $null -ne $Process -and -not $Process.HasExited) {
    Stop-Process -Id $Process.Id -ErrorAction SilentlyContinue
    Wait-Process -Id $Process.Id -Timeout 15 -ErrorAction SilentlyContinue
  }
  $env:SH3D_USER_DATA_ROOT = $PreviousUserDataRoot
  if (-not $KeepRunning) {
    Remove-Item -LiteralPath $CaptureRoot -Recurse -Force -ErrorAction SilentlyContinue
  }
}
