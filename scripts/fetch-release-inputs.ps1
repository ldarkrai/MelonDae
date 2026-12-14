#Requires -Version 7.0
param([string]$Output = (Join-Path $PSScriptRoot '../target/tools/release'))

$ErrorActionPreference = 'Stop'
$root = (New-Item -ItemType Directory -Force -Path $Output).FullName

function Get-ReleaseInput([string]$Name, [string]$Url, [string]$Sha256) {
    $path = Join-Path $root $Name
    if (!(Test-Path -LiteralPath $path)) {
        $partial = "$path.partial"
        & curl.exe --silent --show-error --fail --location --retry 2 --max-time 120 --output $partial $Url
        if ($LASTEXITCODE) { throw "Could not download $Name" }
        if ($Sha256 -and (Get-FileHash -LiteralPath $partial).Hash -ne $Sha256) { throw "Checksum mismatch for $Name" }
        Move-Item -LiteralPath $partial -Destination $path
    }
    if ($Sha256 -and (Get-FileHash -LiteralPath $path).Hash -ne $Sha256) { throw "Checksum mismatch for $Name" }
    return $path
}

$null = Get-ReleaseInput 'ffmpeg-8.1.4.tar.xz' 'https://ffmpeg.org/releases/ffmpeg-8.1.4.tar.xz' '8155BDAF6640BFCEC206D543A152832D1737A225EB64EDF7D9E4F912F0F04BAC'
$null = Get-ReleaseInput 'ffmpeg-8.1.4.tar.xz.asc' 'https://ffmpeg.org/releases/ffmpeg-8.1.4.tar.xz.asc' 'D794DE75A9C52410B1C4BCEBCD71CE1605E1745ABCD210C3FFEB346F4DDCE819'
$null = Get-ReleaseInput 'ffmpeg-devel.asc' 'https://ffmpeg.org/ffmpeg-devel.asc' '397B3BECEDCD5A98769967FF1FF8501DDC89F8368B8F766E4701377D7DBAABE5'
$nsisZip = Get-ReleaseInput 'nsis-3.13.zip' 'https://downloads.sourceforge.net/project/nsis/NSIS%203/3.13/nsis-3.13.zip' 'BA63DFFC4410EE89193E1CB5A41989991BD77C61068DA17E3156D136B7B0B3D8'
if (!(Test-Path -LiteralPath (Join-Path $root 'nsis-3.13/Bin/makensis.exe'))) {
    [IO.Compression.ZipFile]::ExtractToDirectory($nsisZip, $root, $true)
}
$root
