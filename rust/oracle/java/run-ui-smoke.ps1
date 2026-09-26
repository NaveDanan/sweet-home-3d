[CmdletBinding()]
param(
  [Parameter(Position = 0)]
  [string]$InputPath = 'C:\Users\naved\OneDrive\Documents\our-new-home-v2.sh3d',

  [Parameter(Position = 1)]
  [string]$OutputPath,

  [ValidateRange(0, 120)]
  [int]$RenderWaitSeconds = 20
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

if ($env:OS -ne 'Windows_NT') {
  throw 'The original UI smoke oracle requires Windows.'
}

$WorkspaceRoot = [System.IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..\..\..'))
$Java = Join-Path $WorkspaceRoot '.tools\jdk8u502-b07\bin\javaw.exe'
$SweetHomeRoot = Join-Path $WorkspaceRoot 'sweethome3d-code-r9047-trunk\SweetHome3D'
$SweetHomeJar = Join-Path $SweetHomeRoot 'install\SweetHome3D-7.5.jar'
$InputPath = [System.IO.Path]::GetFullPath($InputPath)
$ExpectedWindowName = [System.IO.Path]::GetFileName($InputPath)
$SmokeRoot = Join-Path $PSScriptRoot 'build\ui-smoke'
$PreferencesRoot = Join-Path $SmokeRoot 'preferences'
$ApplicationRoot = Join-Path $SmokeRoot 'application'
$JavaPreferencesRoot = Join-Path $SmokeRoot 'java-preferences'

if ([string]::IsNullOrWhiteSpace($OutputPath)) {
  $OutputPath = Join-Path $SmokeRoot 'java-original-real-project.png'
} else {
  $OutputPath = [System.IO.Path]::GetFullPath($OutputPath)
}

foreach ($requiredFile in @($Java, $SweetHomeJar, $InputPath)) {
  if (-not (Test-Path -LiteralPath $requiredFile -PathType Leaf)) {
    throw "Required file not found: $requiredFile"
  }
}

$FixtureHashBefore = (Get-FileHash -LiteralPath $InputPath -Algorithm SHA256).Hash

Add-Type -AssemblyName System.Drawing
if ($null -eq ('Sh3dOracle.NativeMethods' -as [type])) {
  Add-Type @'
using System;
using System.Runtime.InteropServices;

namespace Sh3dOracle {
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
  param(
    [Parameter(Mandatory = $true)]
    [string]$Value
  )

  if ($Value -notmatch '[\s"]') {
    return $Value
  }
  return '"' + $Value.Replace('"', '\"') + '"'
}

Remove-Item -LiteralPath $SmokeRoot -Recurse -Force -ErrorAction SilentlyContinue
New-Item -ItemType Directory -Force -Path `
    $PreferencesRoot, $ApplicationRoot, $JavaPreferencesRoot,
    ([System.IO.Path]::GetDirectoryName($OutputPath)) | Out-Null

$Arguments = @(
  '-Xmx2048m',
  '-Dcom.eteks.sweethome3d.singleInstance=false',
  "-Dcom.eteks.sweethome3d.preferencesFolder=$PreferencesRoot",
  "-Dcom.eteks.sweethome3d.applicationFolders=$ApplicationRoot",
  "-Djava.util.prefs.userRoot=$JavaPreferencesRoot",
  '-jar',
  $SweetHomeJar,
  $InputPath
) | ForEach-Object { ConvertTo-CommandLineArgument $_ }

$Process = $null
try {
  $Process = Start-Process -FilePath $Java -ArgumentList $Arguments `
      -WorkingDirectory $SweetHomeRoot -PassThru

  $Deadline = [DateTime]::UtcNow.AddSeconds(60)
  do {
    Start-Sleep -Milliseconds 500
    $Process.Refresh()
    if ($Process.HasExited) {
      throw "Original Sweet Home 3D exited before its window opened (exit code $($Process.ExitCode))."
    }
    $WindowTitle = $Process.MainWindowTitle
    $WindowHandle = $Process.MainWindowHandle
  } while (($WindowHandle -eq [IntPtr]::Zero -or
      $WindowTitle -notlike "*$ExpectedWindowName*") -and
      [DateTime]::UtcNow -lt $Deadline)

  if ($WindowHandle -eq [IntPtr]::Zero -or
      $WindowTitle -notlike "*$ExpectedWindowName*") {
    throw "Original Sweet Home 3D didn't expose the expected project window within 60 seconds."
  }

  [Sh3dOracle.NativeMethods]::ShowWindow($WindowHandle, 9) | Out-Null
  if (-not [Sh3dOracle.NativeMethods]::MoveWindow(
      $WindowHandle, 20, 20, 1056, 818, $true)) {
    throw 'Failed to size the original Sweet Home 3D window.'
  }
  [Sh3dOracle.NativeMethods]::SetForegroundWindow($WindowHandle) | Out-Null
  Start-Sleep -Seconds $RenderWaitSeconds

  $Process.Refresh()
  $WindowTitle = $Process.MainWindowTitle
  if ($WindowTitle.StartsWith('*')) {
    throw "The original application marked the read-only fixture modified: $WindowTitle"
  }

  $Rect = New-Object Sh3dOracle.NativeMethods+RECT
  if (-not [Sh3dOracle.NativeMethods]::GetWindowRect($WindowHandle, [ref]$Rect)) {
    throw 'Failed to read the original Sweet Home 3D window bounds.'
  }
  $Width = $Rect.Right - $Rect.Left
  $Height = $Rect.Bottom - $Rect.Top
  if ($Width -ne 1056 -or $Height -ne 818) {
    throw "Unexpected original window size: ${Width}x${Height}"
  }

  $Bitmap = New-Object System.Drawing.Bitmap $Width, $Height
  try {
    $Graphics = [System.Drawing.Graphics]::FromImage($Bitmap)
    try {
      $Graphics.CopyFromScreen(
        $Rect.Left, $Rect.Top, 0, 0, $Bitmap.Size,
        [System.Drawing.CopyPixelOperation]::SourceCopy)
    } finally {
      $Graphics.Dispose()
    }
    $Bitmap.Save($OutputPath, [System.Drawing.Imaging.ImageFormat]::Png)

    $Colors = New-Object 'System.Collections.Generic.HashSet[int]'
    $MinimumLuminance = 255
    $MaximumLuminance = 0
    for ($y = 0; $y -lt $Height; $y += 32) {
      for ($x = 0; $x -lt $Width; $x += 32) {
        $Color = $Bitmap.GetPixel($x, $y)
        $Colors.Add($Color.ToArgb()) | Out-Null
        $Luminance = [int](0.2126 * $Color.R + 0.7152 * $Color.G + 0.0722 * $Color.B)
        $MinimumLuminance = [Math]::Min($MinimumLuminance, $Luminance)
        $MaximumLuminance = [Math]::Max($MaximumLuminance, $Luminance)
      }
    }
    if ($Colors.Count -lt 25 -or
        $MaximumLuminance - $MinimumLuminance -lt 80) {
      throw "Captured UI image appears blank (sampled colors=$($Colors.Count), luminance=$MinimumLuminance..$MaximumLuminance)."
    }
  } finally {
    $Bitmap.Dispose()
  }

  $FixtureHashAfter = (Get-FileHash -LiteralPath $InputPath -Algorithm SHA256).Hash
  if ($FixtureHashAfter -ne $FixtureHashBefore) {
    throw "Fixture SHA-256 changed: before $FixtureHashBefore, after $FixtureHashAfter"
  }

  $Screenshot = Get-Item -LiteralPath $OutputPath
  $ScreenshotHash = (Get-FileHash -LiteralPath $OutputPath -Algorithm SHA256).Hash
  Write-Host 'PASS: original Sweet Home 3D UI opened and rendered the immutable real project.'
  Write-Host "  Window: $WindowTitle (${Width}x${Height})"
  Write-Host "  Screenshot: $($Screenshot.FullName)"
  Write-Host "  Screenshot bytes: $($Screenshot.Length)"
  Write-Host "  Screenshot SHA-256: $ScreenshotHash"
  Write-Host "  Sampled colors: $($Colors.Count), luminance: $MinimumLuminance..$MaximumLuminance"
  Write-Host "  Fixture SHA-256 before/after: $FixtureHashAfter"
} finally {
  if ($null -ne $Process -and -not $Process.HasExited) {
    Stop-Process -Id $Process.Id -ErrorAction SilentlyContinue
    Wait-Process -Id $Process.Id -Timeout 10 -ErrorAction SilentlyContinue
  }
  Remove-Item -LiteralPath $PreferencesRoot, $ApplicationRoot, $JavaPreferencesRoot `
      -Recurse -Force -ErrorAction SilentlyContinue
}
