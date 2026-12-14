#Requires -Version 7.0
param(
    [string]$Bin = (Join-Path $PSScriptRoot '../target/tools/ffmpeg-8.1.2-essentials_build/bin'),
    [string]$Output = (Join-Path $PSScriptRoot '../tests/fixtures/animation')
)

$ErrorActionPreference = 'Stop'
$ffmpeg = (Resolve-Path -LiteralPath (Join-Path $Bin 'ffmpeg.exe')).Path
$dest = (New-Item -ItemType Directory -Force $Output).FullName
$common = @('-nostdin','-hide_banner','-loglevel','error','-y','-filter_threads','1',
    '-f','lavfi','-i','testsrc=size=64x40:rate=5','-t','0.8','-an','-threads','1','-map_metadata','-1')
& $ffmpeg @common -c:v apng -plays 3 -f apng (Join-Path $dest 'grid.apng')
if ($LASTEXITCODE -ne 0) { throw "APNG fixture failed ($LASTEXITCODE)" }
& $ffmpeg @common -c:v libwebp_anim -lossless 1 -loop 3 (Join-Path $dest 'grid.webp')
if ($LASTEXITCODE -ne 0) { throw "WebP fixture failed ($LASTEXITCODE)" }
