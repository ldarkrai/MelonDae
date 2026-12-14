#Requires -Version 7.0
param(
    [string]$Exe = (Join-Path $PSScriptRoot '../target/x86_64-pc-windows-msvc/release/examples/bench_gif.exe'),
    [string]$Video = (Join-Path $PSScriptRoot '../target/spike-1080p/grid.mp4'),
    [string]$Bin = (Join-Path $PSScriptRoot '../target/tools/ffmpeg-8.1.2-essentials_build/bin'),
    [string]$Output = (Join-Path $PSScriptRoot '../target/bench')
)

$ErrorActionPreference = 'Stop'
$runner = (Resolve-Path -LiteralPath $Exe).Path
$source = (Resolve-Path -LiteralPath $Video).Path
$destination = (New-Item $Output -ItemType Directory -Force).FullName
$env:MELONDAE_FFMPEG_BIN = (Resolve-Path -LiteralPath $Bin).Path
$stats = foreach ($preset in @('vertical','square')) {
    $file = Join-Path $destination "$preset-$([Guid]::NewGuid().ToString('N')).gif"
    $start = [Diagnostics.ProcessStartInfo]::new($runner)
    $start.CreateNoWindow = $true
    $start.UseShellExecute = $false
    $start.RedirectStandardOutput = $true
    $start.RedirectStandardError = $true
    foreach ($argument in @($source,$file,$preset)) { $start.ArgumentList.Add($argument) }
    $timer = [Diagnostics.Stopwatch]::StartNew()
    $app = [Diagnostics.Process]::Start($start)
    try {
        $out = $app.StandardOutput.ReadToEndAsync()
        $err = $app.StandardError.ReadToEndAsync()
        $appWs = 0L
        $appPrivate = 0L
        $totalWs = 0L
        $totalPrivate = 0L
        $childCpu = @{}
        do {
            $app.Refresh()
            if ($app.HasExited) { break }
            $working = $app.WorkingSet64
            $private = $app.PrivateMemorySize64
            $appWs = [Math]::Max($appWs,$working)
            $appPrivate = [Math]::Max($appPrivate,$private)
            $rootId = $app.Id
            foreach ($entry in (Get-CimInstance Win32_Process -Filter "ParentProcessId=$rootId")) {
                try {
                    $process = Get-Process -Id $entry.ProcessId -ErrorAction Stop
                    $working += $process.WorkingSet64
                    $private += $process.PrivateMemorySize64
                    $childCpu[$entry.ProcessId] = $process.TotalProcessorTime.TotalSeconds
                } catch [Microsoft.PowerShell.Commands.ProcessCommandException] {
                    continue
                }
            }
            $totalWs = [Math]::Max($totalWs,$working)
            $totalPrivate = [Math]::Max($totalPrivate,$private)
        } while (!$app.WaitForExit(100))
        if ($app.ExitCode -ne 0) { throw "Benchmark $preset failed: $($err.Result)" }
        [pscustomobject]@{
            Preset = $preset
            Result = $out.Result.Trim()
            File = $file
            WallMs = $timer.ElapsedMilliseconds
            AppWorkingMiB = [Math]::Round($appWs/1MB,2)
            AppPrivateMiB = [Math]::Round($appPrivate/1MB,2)
            CombinedWorkingMiB = [Math]::Round($totalWs/1MB,2)
            CombinedPrivateMiB = [Math]::Round($totalPrivate/1MB,2)
            AppCpuSeconds = [Math]::Round($app.TotalProcessorTime.TotalSeconds,2)
            SampledChildCpuSeconds = [Math]::Round(($childCpu.Values | Measure-Object -Sum).Sum,2)
        }
    } finally {
        if (!$app.HasExited) { $app.Kill($true); $app.WaitForExit() }
        $app.Dispose()
    }
}
$stats | ConvertTo-Json | Set-Content -Encoding utf8 (Join-Path $destination 'measurements.json')
$stats | Format-List
