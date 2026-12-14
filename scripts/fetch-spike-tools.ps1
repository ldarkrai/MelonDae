#Requires -Version 7.0
param([switch]$Sdk,[switch]$SdkHeaders)

$ErrorActionPreference = 'Stop'
$tools = (New-Item (Join-Path $PSScriptRoot '../target/tools') -ItemType Directory -Force).FullName

function Get-VerifiedArchive([string]$Url, [string]$Archive, [string]$Hash, [string]$Destination) {
    if (!(Test-Path -LiteralPath $Archive) -or (Get-FileHash -LiteralPath $Archive).Hash -ne $Hash) {
        curl.exe --fail --silent --show-error --location --retry 2 --output $Archive $Url
        if ($LASTEXITCODE -ne 0) { throw "Download failed ($LASTEXITCODE)" }
    }
    if ((Get-FileHash -LiteralPath $Archive).Hash -ne $Hash) { throw "SHA-256 mismatch: $Archive" }
    tar.exe -xf $Archive -C $Destination
    if ($LASTEXITCODE -ne 0) { throw "Extraction failed ($LASTEXITCODE)" }
}

if ($SdkHeaders) {
    $headers = (New-Item (Join-Path $tools 'sdk-headers') -ItemType Directory -Force).FullName
    Get-VerifiedArchive 'https://api.nuget.org/v3-flatcontainer/microsoft.windows.sdk.cpp/10.0.26100.3916/microsoft.windows.sdk.cpp.10.0.26100.3916.nupkg' (Join-Path $headers 'headers.nupkg') '21dfb5db3397425ee428e0fd54cedc51af52ddd10c82433a7cdb483ecbb284ad' $headers
} elseif ($Sdk) {
    $sdkDir = (New-Item (Join-Path $tools 'sdk') -ItemType Directory -Force).FullName
    Get-VerifiedArchive `
        'https://api.nuget.org/v3-flatcontainer/microsoft.windows.sdk.cpp.x64/10.0.26100.3916/microsoft.windows.sdk.cpp.x64.10.0.26100.3916.nupkg' `
        (Join-Path $sdkDir 'x64.nupkg') `
        'ce31d6d47c1333c79501814538ad5f9dbdfb78ac0123fb0ec7978fccbc6a7e82' `
        $sdkDir
} else {
    Get-VerifiedArchive `
        'https://github.com/GyanD/codexffmpeg/releases/download/8.1.2/ffmpeg-8.1.2-essentials_build.zip' `
        (Join-Path $tools 'ffmpeg-8.1.2.zip') `
        'db580001caa24ac104c8cb856cd113a87b0a443f7bdf47d8c12b1d740584a2ec' `
        $tools
}
