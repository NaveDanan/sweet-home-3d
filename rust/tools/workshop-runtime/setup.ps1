# Builds the pinned native runtime and verifies every full-precision model file.
param([Parameter(Mandatory=$true)][string]$Destination)
$ErrorActionPreference = 'Stop'
$Destination = [System.IO.Path]::GetFullPath($Destination)
$revision = 'c0bed38c1578f7e36e3e50c8ff1e38fa0d47583f'
$vswhere = Join-Path ${env:ProgramFiles(x86)} 'Microsoft Visual Studio\Installer\vswhere.exe'
if (!(Test-Path $vswhere)) { throw 'Visual Studio C++ Build Tools are required to build the native runtime.' }
$vs = & $vswhere -latest -products '*' -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath
if (!$vs) { throw 'No Visual Studio C++ toolchain found.' }
$vcvars = Join-Path $vs 'VC\Auxiliary\Build\vcvars64.bat'
$cmake = Join-Path $vs 'Common7\IDE\CommonExtensions\Microsoft\CMake\CMake\bin\cmake.exe'
$ninja = Join-Path $vs 'Common7\IDE\CommonExtensions\Microsoft\CMake\Ninja\ninja.exe'
$nvcc = (Get-Command nvcc.exe -ErrorAction Stop).Source
$cudaBin = Split-Path $nvcc
Get-Command git.exe,curl.exe -ErrorAction Stop | Out-Null
if (!(Test-Path $cmake) -or !(Test-Path $ninja)) { throw 'Install the Visual Studio CMake tools component.' }
New-Item -ItemType Directory -Force $Destination | Out-Null
$models = Join-Path $Destination 'models'
$runtime = Join-Path $Destination 'runtime'
New-Item -ItemType Directory -Force $models,$runtime | Out-Null
$manifest = Get-Content (Join-Path $PSScriptRoot 'models.json') -Raw | ConvertFrom-Json
foreach ($item in $manifest) {
    $file = Join-Path $models $item.name
    if (!(Test-Path $file) -or (Get-Item $file).Length -ne $item.size) {
        Write-Output "Downloading $($item.name)"
        & curl.exe --location --fail --retry 6 --continue-at - --output $file $item.url
        if ($LASTEXITCODE -ne 0) { throw "Download failed: $($item.name)" }
    }
    if ((Get-FileHash -LiteralPath $file -Algorithm SHA256).Hash.ToLowerInvariant() -ne $item.sha256) {
        throw "SHA256 mismatch for $file. Remove this file and run setup again."
    }
    Write-Output "Verified $($item.name)"
}
$source = Join-Path $Destination 'source'
if (!(Test-Path (Join-Path $source '.git'))) {
    & git.exe clone --branch v0.8.1 --depth 1 https://github.com/pwilkin/trellis.cpp $source
    if ($LASTEXITCODE -ne 0) { throw 'Cannot obtain the pinned runtime source.' }
}
$actual = & git.exe -C $source rev-parse HEAD
if ($actual -ne $revision) { throw "Unexpected runtime revision $actual; expected $revision" }
& git.exe -C $source submodule update --init --depth 1
if ($LASTEXITCODE -ne 0) { throw 'Cannot obtain the pinned ggml dependency.' }
$patch = Join-Path $PSScriptRoot 'runtime.patch'
$previousErrorAction = $ErrorActionPreference
$ErrorActionPreference = 'Continue'
& git.exe -C $source apply --reverse --check $patch 2>$null
$alreadyApplied = $LASTEXITCODE -eq 0
$ErrorActionPreference = $previousErrorAction
if (!$alreadyApplied) {
    & git.exe -C $source apply --check $patch
    if ($LASTEXITCODE -ne 0) { throw 'Runtime source has incompatible local modifications.' }
    & git.exe -C $source apply $patch
    if ($LASTEXITCODE -ne 0) { throw 'Cannot apply the workshop fixes.' }
}
$build = Join-Path $Destination 'build'
$buildScript = Join-Path $Destination 'build.cmd'
$architectures = '86'
$cap = & nvidia-smi --query-gpu=compute_cap --format=csv,noheader -i 0
if ($LASTEXITCODE -eq 0 -and $cap.Trim() -match '^([0-9]+)\.([0-9]+)$') { $architectures = $Matches[1] + $Matches[2] }
# All interpolated paths are quoted Windows arguments. No deletes or moves.
$commands = @(
    '@echo off',
    "call `"$vcvars`"",
    "`"$cmake`" -S `"$source`" -B `"$build`" -G Ninja -DCMAKE_MAKE_PROGRAM=`"$ninja`" -DCMAKE_BUILD_TYPE=Release -DGGML_CUDA=ON -DCMAKE_CUDA_ARCHITECTURES=$architectures -DCMAKE_CUDA_FLAGS=--allow-unsupported-compiler -DGGML_OPENMP=OFF -DTRELLIS_WEBP=OFF",
    'if errorlevel 1 exit /b %errorlevel%',
    "`"$cmake`" --build `"$build`" --target trellis-cli --parallel 4"
)
[System.IO.File]::WriteAllLines($buildScript, $commands, [System.Text.UTF8Encoding]::new($false))
& $buildScript
if ($LASTEXITCODE -ne 0) { throw 'Native runtime build failed. See the compiler output above.' }
Copy-Item -LiteralPath (Join-Path $build 'trellis-cli.exe') -Destination $runtime -Force
Get-ChildItem -LiteralPath $build -Filter '*.dll' | Copy-Item -Destination $runtime -Force
Get-ChildItem -LiteralPath $cudaBin -Filter '*.dll' | Where-Object { $_.Name -match '^(cudart|cublas|cublasLt)64_' } | Copy-Item -Destination $runtime -Force
$help = & (Join-Path $runtime 'trellis-cli.exe') --help 2>&1 | Out-String
if ($LASTEXITCODE -ne 0 -or !$help.Contains('--texture-steps N')) { throw 'Built runtime failed its capability check.' }
$receipt = @{version=1; upstream=$revision; model='microsoft/TRELLIS.2-4B'; precision='F16'; modelRevision='a57397bd3d351599d9729fc144b3f87c3f87d65b'}
[System.IO.File]::WriteAllText((Join-Path $Destination 'workshop-runtime-v1.json'), ($receipt | ConvertTo-Json), [System.Text.UTF8Encoding]::new($false))
Write-Output 'Furniture Workshop runtime is ready.'
