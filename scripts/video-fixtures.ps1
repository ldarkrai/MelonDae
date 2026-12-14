#Requires -Version 7.0
param(
    [string]$Bin = (Join-Path $PSScriptRoot '../target/tools/ffmpeg-8.1.2-essentials_build/bin'),
    [string]$Output = (Join-Path $PSScriptRoot '../target/video-fixtures')
)

$ErrorActionPreference = 'Stop'
$encoder = (Resolve-Path -LiteralPath (Join-Path $Bin 'ffmpeg.exe')).Path
$dest = (New-Item $Output -ItemType Directory -Force).FullName

function Write-Video([string]$Name, [string[]]$Options) {
    $common = @('-nostdin','-hide_banner','-loglevel','error','-y','-filter_threads','1','-f','lavfi',
        '-i','testsrc2=size=96x64:rate=10','-t','1.2','-an','-threads','1','-map_metadata','-1')
    & $encoder @common @Options (Join-Path $dest $Name)
    if ($LASTEXITCODE -ne 0) { throw "Video fixture $Name failed ($LASTEXITCODE)" }
}

Write-Video 'CFR.mp4' @('-c:v','mpeg4')
Write-Video 'CFR.mov' @('-c:v','mpeg4')
Write-Video 'CFR.mkv' @('-c:v','mpeg4')
Write-Video 'CFR.avi' @('-c:v','mpeg4')
Write-Video 'CFR.webm' @('-c:v','libvpx','-cpu-used','4')
Write-Video 'VFR.mp4' @('-vf',"select='not(eq(mod(n,3),2))'",'-c:v','mpeg4','-fps_mode','vfr')
Write-Video 'SAR.mp4' @('-vf','setsar=4/3','-c:v','mpeg4')
$inputPath = Join-Path $dest 'CFR.mp4'
$outputPath = Join-Path $dest 'rotation.mov'
& $encoder -nostdin -hide_banner -loglevel error -y -display_rotation:v:0 90 -i $inputPath -c copy $outputPath
if ($LASTEXITCODE -ne 0) { throw "Rotation fixture failed ($LASTEXITCODE)" }
