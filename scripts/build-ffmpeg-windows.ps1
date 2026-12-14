#Requires -Version 7.0
param(
    [Parameter(Mandatory)][string]$MsysBash,
    [string]$Inputs = (Join-Path $PSScriptRoot '../target/tools/release'),
    [ValidateRange(1, 8)][int]$Jobs = 1
)

$ErrorActionPreference = 'Stop'
$env:MELONDAE_MSVC_BIN = Split-Path -Parent (Get-Command cl.exe).Source
$env:MELONDAE_WORKSPACE = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '..')).Path
$env:MELONDAE_FFMPEG_INPUTS = (Resolve-Path -LiteralPath $Inputs).Path
$env:MELONDAE_FFMPEG_JOBS = $Jobs.ToString()
$ffmpegHash = (Get-FileHash -LiteralPath (Join-Path $Inputs 'ffmpeg-8.1.4.tar.xz')).Hash
if ($ffmpegHash -ne '8155BDAF6640BFCEC206D543A152832D1737A225EB64EDF7D9E4F912F0F04BAC') {
    throw 'The helper source archive does not match the expected SHA-256.'
}

# Run with MSVC and its SDK variables inherited from a native developer shell.
& (Resolve-Path -LiteralPath $MsysBash).Path -lc @'
set -euo pipefail
workspace=$(cygpath -u "$MELONDAE_WORKSPACE")
cd "$(cygpath -u "$MELONDAE_FFMPEG_INPUTS")"
mkdir -p ffmpeg-keyring
gpg --batch --homedir ffmpeg-keyring --import ffmpeg-devel.asc
gpg --batch --homedir ffmpeg-keyring --status-fd 1 --verify ffmpeg-8.1.4.tar.xz.asc ffmpeg-8.1.4.tar.xz | tee ffmpeg-signature.log
grep -q 'VALIDSIG FCF986EA15E6E293A5644F10B4322F04D67658D8 ' ffmpeg-signature.log
tar -xf ffmpeg-8.1.4.tar.xz
bash "$workspace/scripts/build-ffmpeg.sh" ffmpeg-8.1.4 ffmpeg-build ffmpeg-install > ffmpeg-build.log 2>&1
'@
if ($LASTEXITCODE) {
    Get-Content -LiteralPath (Join-Path $Inputs 'ffmpeg-build.log') -Tail 30 -ErrorAction SilentlyContinue
    throw "FFmpeg build failed with exit code $LASTEXITCODE"
}
Get-Item -LiteralPath (Join-Path $Inputs 'ffmpeg-install/bin/ffmpeg.exe'),(Join-Path $Inputs 'ffmpeg-install/bin/ffprobe.exe')
