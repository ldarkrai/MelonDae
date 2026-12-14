#Requires -Version 7.0
param(
    [string]$Exe = (Join-Path $PSScriptRoot '../target/x86_64-pc-windows-msvc/release/melondae.exe'),
    [ValidateRange(1, 10)][int]$Runs = 5,
    [string[]]$ApplicationArguments = @()
)

$ErrorActionPreference = 'Stop'
$executable = (Resolve-Path -LiteralPath $Exe).Path
foreach ($run in 1..$Runs) {
    $start = [Diagnostics.ProcessStartInfo]::new($executable)
    $start.UseShellExecute = $false
    $start.CreateNoWindow = $true
    foreach ($argument in $ApplicationArguments) { $start.ArgumentList.Add($argument) }
    $timer = [Diagnostics.Stopwatch]::StartNew()
    $app = [Diagnostics.Process]::Start($start)
    try {
        do {
            $app.Refresh()
            if ($app.HasExited) { throw "Melon~dae exited ($($app.ExitCode)) before opening a window" }
            if ($app.MainWindowHandle -ne 0 -and $app.MainWindowTitle -eq 'Melon~dae' -and $app.Responding) {
                break
            }
            if ($timer.Elapsed.TotalSeconds -ge 15) { throw 'Melon~dae window did not respond' }
            Start-Sleep -Milliseconds 30
        } while ($true)
        $startup = $timer.ElapsedMilliseconds
        Start-Sleep -Milliseconds 750
        $app.Refresh()
        if (!$app.Responding) { throw 'Melon~dae stopped responding after startup' }
        $metrics = [pscustomobject]@{
            Run = $run
            WindowMs = $startup
            WorkingMiB = [Math]::Round($app.WorkingSet64 / 1MB, 2)
            PrivateMiB = [Math]::Round($app.PrivateMemorySize64 / 1MB, 2)
        }
        if (!$app.CloseMainWindow() -or !$app.WaitForExit(5000) -or $app.ExitCode -ne 0) {
            throw 'Melon~dae did not close cleanly'
        }
        $metrics
    } finally {
        if (!$app.HasExited) { $app.Kill(); $app.WaitForExit() }
        $app.Dispose()
    }
}
