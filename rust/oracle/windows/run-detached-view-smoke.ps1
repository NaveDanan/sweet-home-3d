[CmdletBinding()]
param(
  [string]$InputPath = 'C:\Users\naved\OneDrive\Documents\our-new-home-v2.sh3d',
  [int]$WaitSeconds = 4
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

if ($env:OS -ne 'Windows_NT') {
  throw 'The detached 3D view smoke oracle requires Windows.'
}

$WorkspaceRoot = [System.IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..\..\..'))
$RustRoot = Join-Path $WorkspaceRoot 'rust'
$OutputRoot = Join-Path $PSScriptRoot 'build\detached-view-smoke'
$InputPath = [System.IO.Path]::GetFullPath($InputPath)
$Java = Join-Path $WorkspaceRoot '.tools\jdk8u502-b07\bin\javaw.exe'
$JavaRoot = Join-Path $WorkspaceRoot 'sweethome3d-code-r9047-trunk\SweetHome3D'
$JavaJar = Join-Path $JavaRoot 'install\SweetHome3D-7.5.jar'
$RustApp = Join-Path $RustRoot 'target\debug\sh3d-app.exe'

foreach ($required in @($InputPath, $Java, $JavaJar, $RustApp)) {
  if (-not (Test-Path -LiteralPath $required -PathType Leaf)) {
    throw "Required file not found: $required"
  }
}

Add-Type -AssemblyName System.Drawing
Add-Type -AssemblyName System.Windows.Forms
Add-Type -AssemblyName System.IO.Compression
Add-Type -AssemblyName System.IO.Compression.FileSystem
if ($null -eq ('Sh3dDetachedSmoke.NativeMethods' -as [type])) {
  Add-Type @'
using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;
using System.Text;

namespace Sh3dDetachedSmoke {
  public static class NativeMethods {
    public delegate bool EnumWindowsProc(IntPtr hwnd, IntPtr parameter);

    [StructLayout(LayoutKind.Sequential)]
    public struct RECT {
      public int Left;
      public int Top;
      public int Right;
      public int Bottom;
    }

    [DllImport("user32.dll")]
    private static extern bool EnumWindows(EnumWindowsProc callback, IntPtr parameter);
    [DllImport("user32.dll")]
    private static extern uint GetWindowThreadProcessId(IntPtr hwnd, out uint processId);
    [DllImport("user32.dll")]
    private static extern bool AttachThreadInput(uint first, uint second, bool attach);
    [DllImport("user32.dll")]
    private static extern bool IsWindowVisible(IntPtr hwnd);
    [DllImport("user32.dll")]
    private static extern int GetWindowTextLengthW(IntPtr hwnd);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    private static extern int GetWindowTextW(IntPtr hwnd, StringBuilder text, int count);
    [DllImport("user32.dll")]
    public static extern bool GetWindowRect(IntPtr hwnd, out RECT rect);
    [DllImport("user32.dll")]
    public static extern IntPtr GetWindow(IntPtr hwnd, uint command);
    [DllImport("user32.dll")]
    public static extern bool MoveWindow(
        IntPtr hwnd, int x, int y, int width, int height, bool repaint);
    [DllImport("user32.dll")]
    public static extern bool SetForegroundWindow(IntPtr hwnd);
    [DllImport("user32.dll")]
    private static extern bool BringWindowToTop(IntPtr hwnd);
    [DllImport("user32.dll")]
    public static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")]
    public static extern bool PostMessageW(IntPtr hwnd, uint message, IntPtr wParam, IntPtr lParam);
    [DllImport("user32.dll")]
    public static extern bool ShowWindow(IntPtr hwnd, int command);
    [DllImport("user32.dll")]
    public static extern bool IsZoomed(IntPtr hwnd);
    [DllImport("user32.dll")]
    public static extern int GetWindowLongW(IntPtr hwnd, int index);
    [DllImport("user32.dll")]
    public static extern void keybd_event(byte virtualKey, byte scanCode, uint flags, UIntPtr extra);

    public static IntPtr[] VisibleWindows(uint processId) {
      var windows = new List<IntPtr>();
      EnumWindows(delegate(IntPtr hwnd, IntPtr parameter) {
        uint ownerProcessId;
        GetWindowThreadProcessId(hwnd, out ownerProcessId);
        if (ownerProcessId == processId && IsWindowVisible(hwnd)
            && GetWindowTextLengthW(hwnd) > 0) {
          windows.Add(hwnd);
        }
        return true;
      }, IntPtr.Zero);
      return windows.ToArray();
    }

    public static string Title(IntPtr hwnd) {
      var text = new StringBuilder(GetWindowTextLengthW(hwnd) + 1);
      GetWindowTextW(hwnd, text, text.Capacity);
      return text.ToString();
    }

    public static bool ForceForeground(IntPtr hwnd) {
      uint ignored;
      uint foregroundThread = GetWindowThreadProcessId(GetForegroundWindow(), out ignored);
      uint targetThread = GetWindowThreadProcessId(hwnd, out ignored);
      bool attached = foregroundThread != targetThread
          && AttachThreadInput(foregroundThread, targetThread, true);
      ShowWindow(hwnd, 9);
      BringWindowToTop(hwnd);
      bool result = SetForegroundWindow(hwnd);
      if (attached) {
        AttachThreadInput(foregroundThread, targetThread, false);
      }
      return result;
    }
  }
}
'@
}

function Wait-ForCondition {
  param(
    [Parameter(Mandatory = $true)]
    [scriptblock]$Condition,
    [Parameter(Mandatory = $true)]
    [string]$Failure,
    [int]$TimeoutSeconds = 60
  )
  $deadline = [DateTime]::UtcNow.AddSeconds($TimeoutSeconds)
  do {
    $value = & $Condition
    if ($null -ne $value -and $false -ne $value) {
      return $value
    }
    Start-Sleep -Milliseconds 200
  } while ([DateTime]::UtcNow -lt $deadline)
  throw $Failure
}

function Get-Rect {
  param([IntPtr]$Handle)
  $rect = New-Object Sh3dDetachedSmoke.NativeMethods+RECT
  if (-not [Sh3dDetachedSmoke.NativeMethods]::GetWindowRect($Handle, [ref]$rect)) {
    throw "Couldn't read window bounds for $Handle."
  }
  return $rect
}

function Save-WindowCapture {
  param(
    [IntPtr]$Handle,
    [string]$Path
  )
  $rect = Get-Rect $Handle
  $width = $rect.Right - $rect.Left
  $height = $rect.Bottom - $rect.Top
  $bitmap = New-Object System.Drawing.Bitmap $width, $height
  try {
    $graphics = [System.Drawing.Graphics]::FromImage($bitmap)
    try {
      $graphics.CopyFromScreen(
          $rect.Left, $rect.Top, 0, 0, $bitmap.Size,
          [System.Drawing.CopyPixelOperation]::SourceCopy)
    } finally {
      $graphics.Dispose()
    }
    $bitmap.Save($Path, [System.Drawing.Imaging.ImageFormat]::Png)
  } finally {
    $bitmap.Dispose()
  }
  return (Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash
}

function Get-ChildWindow {
  param(
    [System.Diagnostics.Process]$Process,
    [IntPtr]$MainWindow
  )
  $windows = [Sh3dDetachedSmoke.NativeMethods]::VisibleWindows([uint32]$Process.Id)
  $mainTitle = [Sh3dDetachedSmoke.NativeMethods]::Title($MainWindow)
  return @($windows | Where-Object {
      $_ -ne $MainWindow -and
      [Sh3dDetachedSmoke.NativeMethods]::Title($_) -eq $mainTitle
    }) | Select-Object -First 1
}

function Get-OwnedWindowPair {
  param([System.Diagnostics.Process]$Process)
  $windows = @(
    [Sh3dDetachedSmoke.NativeMethods]::VisibleWindows([uint32]$Process.Id)
  )
  foreach ($child in $windows) {
    $owner = [Sh3dDetachedSmoke.NativeMethods]::GetWindow($child, 4)
    if ($owner -ne [IntPtr]::Zero -and $windows -contains $owner) {
      return [PSCustomObject]@{ Main = $owner; Child = $child }
    }
  }
  return $null
}

function New-DetachedFixture {
  param(
    [string]$Source,
    [string]$Destination
  )
  Copy-Item -LiteralPath $Source -Destination $Destination -Force
  $archive = [System.IO.Compression.ZipFile]::Open(
      $Destination, [System.IO.Compression.ZipArchiveMode]::Update)
  try {
    $entry = $archive.GetEntry('Home.xml')
    if ($null -eq $entry) {
      throw 'The detached UI oracle fixture has no Home.xml entry.'
    }
    $reader = [System.IO.StreamReader]::new($entry.Open())
    try {
      $xml = $reader.ReadToEnd()
    } finally {
      $reader.Dispose()
    }
    $entry.Delete()
    $propertyLines = @(
      "  <property name='com.eteks.sweethome3d.swing.HomeComponent3D.detachedView' value='true'/>",
      "  <property name='com.eteks.sweethome3d.swing.HomeComponent3D.detachedViewX' value='120'/>",
      "  <property name='com.eteks.sweethome3d.swing.HomeComponent3D.detachedViewY' value='120'/>",
      "  <property name='com.eteks.sweethome3d.swing.HomeComponent3D.detachedViewWidth' value='800'/>",
      "  <property name='com.eteks.sweethome3d.swing.HomeComponent3D.detachedViewHeight' value='600'/>"
    )
    $properties = $propertyLines -join "`n"
    $xml = $xml -replace "(?s)(<home\b[^>]*>)", "`$1`n$properties"
    $entry = $archive.CreateEntry(
        'Home.xml', [System.IO.Compression.CompressionLevel]::Optimal)
    $writer = [System.IO.StreamWriter]::new(
        $entry.Open(), [System.Text.UTF8Encoding]::new($false))
    try {
      $writer.Write($xml)
    } finally {
      $writer.Dispose()
    }
  } finally {
    $archive.Dispose()
  }
}

function Invoke-DetachedSmoke {
  param(
    [string]$Name,
    [string]$Executable,
    [string[]]$Arguments,
    [string]$WorkingDirectory
  )
  $process = $null
  try {
    $process = Start-Process -FilePath $Executable -ArgumentList $Arguments `
        -WorkingDirectory $WorkingDirectory -PassThru
    try {
      $pair = Wait-ForCondition {
        $process.Refresh()
        if ($process.HasExited) {
          throw "$Name exited before opening its detached 3D window."
        }
        Get-OwnedWindowPair $process
      } "$Name didn't restore an owned detached 3D window."
    } catch {
      $report = @(
        [Sh3dDetachedSmoke.NativeMethods]::VisibleWindows([uint32]$process.Id) |
          ForEach-Object {
            "$_ title='$([Sh3dDetachedSmoke.NativeMethods]::Title($_))' " +
                "owner=$([Sh3dDetachedSmoke.NativeMethods]::GetWindow($_, 4)) " +
                "exStyle=$([Sh3dDetachedSmoke.NativeMethods]::GetWindowLongW($_, -20))"
          }
      ) -join '; '
      throw "$($_.Exception.Message) Visible windows: $report"
    }
    $main = $pair.Main
    $child = $pair.Child
    $owner = [Sh3dDetachedSmoke.NativeMethods]::GetWindow($child, 4)
    if ($owner -ne $main) {
      throw "$Name detached 3D window isn't owned by the main window " +
          "(main=$main, child=$child, owner=$owner)."
    }
    if ([Sh3dDetachedSmoke.NativeMethods]::Title($child) -ne
        [Sh3dDetachedSmoke.NativeMethods]::Title($main)) {
      throw "$Name detached 3D title doesn't match its owner."
    }

    Start-Sleep -Seconds $WaitSeconds
    $restored = Get-Rect $child
    if ([Math]::Abs($restored.Left - 120) -gt 2 -or
        [Math]::Abs($restored.Top - 120) -gt 2 -or
        [Math]::Abs(($restored.Right - $restored.Left) - 800) -gt 2 -or
        [Math]::Abs(($restored.Bottom - $restored.Top) - 600) -gt 2) {
      throw "$Name didn't restore 120,120 800x600 detached bounds " +
          "(actual=$($restored.Left),$($restored.Top) " +
          "$($restored.Right - $restored.Left)x$($restored.Bottom - $restored.Top))."
    }
    $capturePath = Join-Path $OutputRoot "$Name-detached.png"
    $captureHash = Save-WindowCapture $child $capturePath

    [Sh3dDetachedSmoke.NativeMethods]::PostMessageW(
        $child, 0x0010, [IntPtr]::Zero, [IntPtr]::Zero) | Out-Null
    Wait-ForCondition {
      if ($null -eq (Get-ChildWindow $process $main)) { return $true }
      return $null
    } "$Name didn't reattach after closing its detached child." | Out-Null

    return [PSCustomObject]@{
      application = $Name
      detachedOwner = 'main'
      restoredBounds = '120,120 800x600'
      capture = $capturePath
      captureSha256 = $captureHash
    }
  } finally {
    if ($null -ne $process -and -not $process.HasExited) {
      Stop-Process -Id $process.Id -ErrorAction SilentlyContinue
      Wait-Process -Id $process.Id -Timeout 10 -ErrorAction SilentlyContinue
    }
  }
}

$fixtureHashBefore = (Get-FileHash -LiteralPath $InputPath -Algorithm SHA256).Hash
Remove-Item -LiteralPath $OutputRoot -Recurse -Force -ErrorAction SilentlyContinue
New-Item -ItemType Directory -Force -Path $OutputRoot | Out-Null
$detachedFixture = Join-Path $OutputRoot 'detached-window-oracle.sh3d'
New-DetachedFixture $InputPath $detachedFixture

$javaPreferences = Join-Path $OutputRoot 'java-preferences'
$javaApplications = Join-Path $OutputRoot 'java-application'
$javaSystemPreferences = Join-Path $OutputRoot 'java-system-preferences'
New-Item -ItemType Directory -Force -Path `
    $javaPreferences, $javaApplications, $javaSystemPreferences | Out-Null
$javaArguments = @(
  '-Xmx2048m',
  '-Dcom.eteks.sweethome3d.singleInstance=false',
  "-Dcom.eteks.sweethome3d.preferencesFolder=$javaPreferences",
  "-Dcom.eteks.sweethome3d.applicationFolders=$javaApplications",
  "-Djava.util.prefs.userRoot=$javaSystemPreferences",
  '-jar',
  $JavaJar,
  $detachedFixture
)

$results = @()
$results += Invoke-DetachedSmoke 'java-original' $Java $javaArguments $JavaRoot
$previousUserDataRoot = $env:SH3D_USER_DATA_ROOT
try {
  $env:SH3D_USER_DATA_ROOT = Join-Path $OutputRoot 'rust-user-data'
  $results += Invoke-DetachedSmoke 'rust-port' $RustApp @($detachedFixture) $RustRoot
} finally {
  $env:SH3D_USER_DATA_ROOT = $previousUserDataRoot
}

$fixtureHashAfter = (Get-FileHash -LiteralPath $InputPath -Algorithm SHA256).Hash
if ($fixtureHashAfter -ne $fixtureHashBefore) {
  throw "Fixture SHA-256 changed: before $fixtureHashBefore, after $fixtureHashAfter"
}
$results | ConvertTo-Json -Depth 4 | Set-Content `
    -LiteralPath (Join-Path $OutputRoot 'results.json') -Encoding UTF8
Remove-Item -LiteralPath `
    $javaPreferences, $javaApplications, $javaSystemPreferences,
    (Join-Path $OutputRoot 'rust-user-data'),
    $detachedFixture -Recurse -Force -ErrorAction SilentlyContinue
$results | Format-Table -AutoSize
Write-Host 'PASS: Java and Rust detached 3D windows passed the Windows lifecycle oracle.'
Write-Host "  Fixture SHA-256 before/after: $fixtureHashAfter"
