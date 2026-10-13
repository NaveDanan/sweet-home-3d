param(
    [string]$Session = 'C:\Users\naved\AppData\Local\Temp\sweet-home-3d-unreal-jjYyJs',
    [int]$Seconds = 8,
    [string]$Output = '',
    [switch]$RequireStableLighting
)
$ErrorActionPreference = 'Stop'
$samples = [System.Collections.Generic.List[object]]::new()
$timer = [System.Diagnostics.Stopwatch]::StartNew()
while ($timer.Elapsed.TotalSeconds -lt $Seconds) {
    try {
        $status = Get-Content -LiteralPath (Join-Path $Session 'renderer-status.json') -Raw | ConvertFrom-Json
        $samples.Add([pscustomobject]@{
            time_ms = [math]::Round($timer.Elapsed.TotalMilliseconds, 2)
            camera = $status.live_camera_sequence
            quality = $status.quality_mode
            lumen = $status.lumen_global_illumination
            reflections = $status.lumen_reflections
            shadows = $status.virtual_shadow_maps
            fps = $status.fps
            average_ms = $status.average_frame_ms
            peak_ms = $status.peak_frame_ms
            width = $status.internal_width
            height = $status.internal_height
        })
    } catch { }
    Start-Sleep -Milliseconds 20
}
$lightingStates = @($samples | Select-Object lumen,reflections,shadows -Unique)
$summary = [pscustomobject]@{
    samples = $samples.Count
    camera_updates_observed = @($samples.camera | Select-Object -Unique).Count
    quality_modes = @($samples.quality | Select-Object -Unique)
    lighting_states = $lightingStates
    min_fps = ($samples.fps | Measure-Object -Minimum).Minimum
    max_frame_ms = ($samples.peak_ms | Measure-Object -Maximum).Maximum
    stable_lighting = $lightingStates.Count -eq 1
}
if ($Output) { @{ summary=$summary; samples=$samples } | ConvertTo-Json -Depth 6 | Set-Content -LiteralPath $Output }
$summary | ConvertTo-Json -Depth 5
if ($RequireStableLighting -and $lightingStates.Count -gt 1) { throw 'Lighting methods switched during camera movement.' }
