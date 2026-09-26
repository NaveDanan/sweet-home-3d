param(
    [Parameter(Mandatory = $true)]
    [string]$UnrealRoot,
    [ValidateSet("Development", "Shipping")]
    [string]$Configuration = "Shipping",
    [string]$ArchiveDirectory = ""
)

$ErrorActionPreference = "Stop"
$Project = (Resolve-Path (Join-Path $PSScriptRoot "..\SweetHome3DUnreal.uproject")).Path
$ProjectDirectory = Split-Path -Parent $Project
$EditorCmd = Join-Path $UnrealRoot "Engine\Binaries\Win64\UnrealEditor-Cmd.exe"
$Build = Join-Path $UnrealRoot "Engine\Build\BatchFiles\Build.bat"
$RunUat = Join-Path $UnrealRoot "Engine\Build\BatchFiles\RunUAT.bat"
$Bootstrap = (Resolve-Path (Join-Path $PSScriptRoot "..\Content\Python\bootstrap_project.py")).Path
$ProjectRoot = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path
$Archive = if ([string]::IsNullOrWhiteSpace($ArchiveDirectory)) {
    Join-Path $ProjectRoot "Packaged\Windows"
}
else {
    $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($ArchiveDirectory)
}
$EditorBinaryDirectory = Join-Path $UnrealRoot "Engine\Binaries\Win64"
$AppLocalDependenciesRoot = Join-Path $UnrealRoot "Engine\Binaries\ThirdParty\AppLocalDependencies"
$AppLocalCrtDirectory = Join-Path $AppLocalDependenciesRoot "Win64\x64\Microsoft.VC.CRT"
$CookDirectoryArgument = "-cookdir=" + (@(
    (Join-Path $ProjectDirectory "Content\Environment"),
    (Join-Path $ProjectDirectory "Content\Materials"),
    (Join-Path $ProjectDirectory "Content\Maps")
) -join "+")

if (-not (Test-Path -LiteralPath $EditorCmd)) {
    throw "UnrealEditor-Cmd.exe not found under $UnrealRoot"
}
if (-not (Test-Path -LiteralPath $RunUat)) {
    throw "RunUAT.bat not found under $UnrealRoot"
}
if (-not (Test-Path -LiteralPath $Build)) {
    throw "Build.bat not found under $UnrealRoot"
}

$CrtFiles = @("msvcp140_2.dll", "vcruntime140_1.dll")
$TemporaryCrtFiles = @()
foreach ($Name in $CrtFiles) {
    $Source = Join-Path $AppLocalCrtDirectory $Name
    if (-not (Test-Path -LiteralPath $Source)) {
        throw "Unreal 5.8 app-local runtime is missing $Source"
    }
    $SourceVersion = [version](Get-Item -LiteralPath $Source).VersionInfo.FileVersion
    if ($SourceVersion -lt [version]"14.50.35719.0") {
        throw "Unreal app-local runtime $Source is too old ($SourceVersion)"
    }
    $Destination = Join-Path $EditorBinaryDirectory $Name
    if (Test-Path -LiteralPath $Destination) {
        # Reuse an identical app-local runtime already installed by the engine
        # or a previous invocation; never remove files this invocation did not copy.
        if ((Get-FileHash -LiteralPath $Destination).Hash -eq (Get-FileHash -LiteralPath $Source).Hash) {
            continue
        }
        throw "Refusing to overwrite existing Unreal runtime file $Destination"
    }
    Copy-Item -LiteralPath $Source -Destination $Destination
    $TemporaryCrtFiles += $Destination
}

try {
    # A source project has no editor module binary on first checkout. Build it
    # before invoking UnrealEditor-Cmd so the bootstrap script can load the native
    # game mode and scene bridge rather than failing at the missing-modules dialog.
    & $Build SweetHome3DUnrealEditor Win64 Development "-Project=$Project" -WaitMutex -NoHotReloadFromIDE
    if ($LASTEXITCODE -ne 0) {
        throw "Unreal Editor module build failed with exit code $LASTEXITCODE"
    }

    & $EditorCmd $Project -unattended -nop4 -nosplash "-ExecutePythonScript=$Bootstrap"
    if ($LASTEXITCODE -ne 0) {
        throw "Unreal material/map bootstrap failed with exit code $LASTEXITCODE"
    }

    & $RunUat BuildCookRun `
        "-project=$Project" `
        -noP4 `
        -platform=Win64 `
        "-clientconfig=$Configuration" `
        -build `
        -cook `
        $CookDirectoryArgument `
        -stage `
        -pak `
        -iostore `
        -prereqs `
        "-applocaldirectory=$AppLocalDependenciesRoot" `
        -archive `
        "-archivedirectory=$Archive"
    if ($LASTEXITCODE -ne 0) {
        throw "Unreal packaging failed with exit code $LASTEXITCODE"
    }
}
finally {
    foreach ($Path in $TemporaryCrtFiles) {
        Remove-Item -LiteralPath $Path -Force -ErrorAction SilentlyContinue
    }
}

Write-Host "Packaged Unreal viewer: $Archive"
