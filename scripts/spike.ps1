#Requires -Version 7.0
param(
    [string]$Bin = (Join-Path $PSScriptRoot '../target/tools/ffmpeg-8.1.2-essentials_build/bin'),
    [string]$Work = (Join-Path $PSScriptRoot '../target/spike'),
    [ValidateRange(2, 10)][int]$Seconds = 2
)

$ErrorActionPreference = 'Stop'
$ffmpeg = (Resolve-Path (Join-Path $Bin 'ffmpeg.exe')).Path
$ffprobe = (Resolve-Path (Join-Path $Bin 'ffprobe.exe')).Path
$workPath = (New-Item $Work -ItemType Directory -Force).FullName

function Invoke-Measured([string]$Executable, [string[]]$Arguments) {
    $start = [Diagnostics.ProcessStartInfo]::new($Executable)
    $start.UseShellExecute = $false
    $start.CreateNoWindow = $true
    $start.RedirectStandardOutput = $true
    $start.RedirectStandardError = $true
    foreach ($argument in $Arguments) { $start.ArgumentList.Add($argument) }
    $timer = [Diagnostics.Stopwatch]::StartNew()
    $process = [Diagnostics.Process]::Start($start)
    try {
        $stdout = $process.StandardOutput.ReadToEndAsync()
        $stderr = $process.StandardError.ReadToEndAsync()
        $peak = 0
        $private = 0
        do {
            try {
                $process.Refresh()
                $peak = [Math]::Max($peak, $process.PeakWorkingSet64)
                $private = [Math]::Max($private, $process.PrivateMemorySize64)
            } catch [InvalidOperationException] {
                if (!$process.HasExited) { throw }
            }
        } while (!$process.WaitForExit(20))
        if ($process.ExitCode -ne 0) { throw "$Executable ($($process.ExitCode)): $($stderr.Result)" }
        [pscustomobject]@{
            Stdout = $stdout.Result
            WallMs = $timer.ElapsedMilliseconds
            PeakWorkingMiB = [Math]::Round($peak / 1MB, 2)
            SampledPrivateMiB = [Math]::Round($private / 1MB, 2)
        }
    } finally {
        $process.Dispose()
    }
}

$input = Join-Path $workPath 'grid.mp4'
$decoded = Join-Path $workPath 'decoded.png'
$fflags = @('-nostdin', '-hide_banner', '-v', 'error', '-y', '-filter_threads', '1', '-filter_complex_threads', '1')
Invoke-Measured $ffmpeg ($fflags + @('-f', 'lavfi', '-i', 'testsrc2=size=1920x1080:rate=20',
    '-t', "$Seconds", '-c:v', 'mpeg4', '-q:v', '3', '-threads', '1', $input)) | Out-Null

function Read-Probe([string]$Path, [switch]$CountFrames) {
    $probeArgs = @('-v', 'error', '-protocol_whitelist', 'file', '-select_streams', 'v:0',
        '-show_streams', '-show_format', '-of', 'json')
    if ($CountFrames) { $probeArgs += '-count_frames' }
    (Invoke-Measured $ffprobe ($probeArgs + @('-i', $Path))).Stdout | ConvertFrom-Json
}

$source = Read-Probe $input
if ($source.streams[0].width -ne 1920 -or $source.streams[0].height -ne 1080) {
    throw 'Unexpected fixture dimensions'
}

$read = @('-threads', '1', '-protocol_whitelist', 'file', '-i', $input)
# Exact 9:14 test rectangle and an interior border within the 225×350 frame.
$filter = 'format=rgb24,crop=630:980:645:50,scale=225:350:flags=lanczos,setsar=1,drawbox=x=0:y=0:w=iw:h=ih:color=white:t=1'
Invoke-Measured $ffmpeg ($fflags + $read + @('-vf', $filter, '-frames:v', '1',
    '-threads', '1', $decoded)) | Out-Null

$measurements = foreach ($sample in @('completa', '5fps')) {
    $palette = Join-Path $workPath "palette-$sample.png"
    $output = Join-Path $workPath "clip-$sample.gif"
    $paletteFilter = if ($sample -eq '5fps') { "fps=5,$filter,palettegen" } else { "$filter,palettegen" }
    $first = Invoke-Measured $ffmpeg ($fflags + $read + @('-vf', $paletteFilter, '-frames:v', '1',
        '-threads', '1', $palette))
    $second = Invoke-Measured $ffmpeg ($fflags + $read + @('-i', $palette, '-filter_complex',
        "[0:v]$filter[card];[card][1:v]paletteuse=dither=bayer", '-an', '-loop', '0', '-threads', '1', $output))
    $result = Read-Probe $output -CountFrames
    $stream = $result.streams[0]
    if ($stream.codec_name -ne 'gif' -or $stream.width -ne 225 -or $stream.height -ne 350 -or
        [int]$stream.nb_read_frames -ne (20 * $Seconds) -or
        [Math]::Abs([double]$result.format.duration - $Seconds) -gt 0.011) {
        throw "Unexpected GIF result: $($result | ConvertTo-Json -Compress -Depth 8)"
    }
    [pscustomobject]@{
        Palette = $sample
        Seconds = $Seconds
        Frames = [int]$stream.nb_read_frames
        PaletteMs = $first.WallMs
        EncodeMs = $second.WallMs
        PaletteWorkingMiB = $first.PeakWorkingMiB
        EncodeWorkingMiB = $second.PeakWorkingMiB
        PalettePrivateMiB = $first.SampledPrivateMiB
        EncodePrivateMiB = $second.SampledPrivateMiB
        Bytes = (Get-Item $output).Length
    }
}

$measurements | Format-Table
$measurements | ConvertTo-Json | Set-Content -Encoding utf8 (Join-Path $workPath 'measurements.json')
