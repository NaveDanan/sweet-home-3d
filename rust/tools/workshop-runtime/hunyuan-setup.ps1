param([Parameter(Mandatory=$true)][string]$Destination)
$ErrorActionPreference = 'Stop'
$Destination = [System.IO.Path]::GetFullPath($Destination)
$python = Join-Path $Destination 'python_standalone\python.exe'
if (!(Test-Path -LiteralPath $python)) { throw 'The portable Python runtime must be installed first.' }
& $python (Join-Path $PSScriptRoot 'hunyuan_download.py') (Join-Path $Destination 'models') (Join-Path $PSScriptRoot 'hunyuan-models.json')
if ($LASTEXITCODE -ne 0) { throw 'Full model download or verification failed.' }
$vswhere = Join-Path ${env:ProgramFiles(x86)} 'Microsoft Visual Studio\Installer\vswhere.exe'
if (!(Test-Path -LiteralPath $vswhere)) { throw 'Visual Studio C++ Build Tools are required for texture baking.' }
$vs = & $vswhere -latest -products '*' -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath
if (!$vs) { throw 'No Visual Studio C++ toolchain found.' }
$vcvars = Join-Path $vs 'VC\Auxiliary\Build\vcvars64.bat'
$cudaBin = Split-Path (Get-Command nvcc.exe -ErrorAction Stop).Source
$cuda = Split-Path $cudaBin
$source = Join-Path $Destination 'Hunyuan3D-2'
$architecture = '8.6'
$capability = & nvidia-smi --query-gpu=compute_cap --format=csv,noheader -i 0
if ($LASTEXITCODE -eq 0 -and $capability.Trim() -match '^\d+\.\d+$') { $architecture = $capability.Trim() }
$buildScript = Join-Path $Destination 'build-full-paint.cmd'
$commands = @(
    '@echo off',
    "call `"$vcvars`"",
    "set `"CUDA_HOME=$cuda`"",
    "set `"TORCH_CUDA_ARCH_LIST=$architecture`"",
    'set "MAX_JOBS=2"',
    'set "DISTUTILS_USE_SDK=1"',
    'set "NVCC_PREPEND_FLAGS=--allow-unsupported-compiler"',
    "set `"PATH=$Destination\python_standalone\Scripts;%PATH%`"",
    "cd /d `"$source\hy3dgen\texgen\custom_rasterizer`"",
    "`"$python`" -m pip install . --no-build-isolation --no-deps",
    'if errorlevel 1 exit /b %errorlevel%',
    "cd /d `"$source\hy3dgen\texgen\differentiable_renderer`"",
    "`"$python`" setup.py build_ext --inplace",
    'if errorlevel 1 exit /b %errorlevel%',
    "cd /d `"$source`"",
    "`"$python`" -c `"import torch; import custom_rasterizer_kernel; from hy3dgen.texgen.differentiable_renderer.mesh_render import MeshRender`""
)
[System.IO.File]::WriteAllLines($buildScript, $commands, [System.Text.UTF8Encoding]::new($false))
& $buildScript
if ($LASTEXITCODE -ne 0) { throw 'The full Paint CUDA extensions could not be built or loaded.' }
$receipt = @{version=1; shape='3a761b539b29fe4ff64714813aa9560fd66f5de0'; paint='9cd649ba6913f7a852e3286bad86bfa9a2d83dcf'; runtime='Hunyuan3D-2-WinPortable v4-cu129'; precision='FP16'; offload='model'; atlas=2048}
[System.IO.File]::WriteAllText((Join-Path $Destination 'full-pipeline-v1.json'), ($receipt | ConvertTo-Json), [System.Text.UTF8Encoding]::new($false))
Write-Output 'Full Hunyuan multiview and Paint pipeline is ready.'
