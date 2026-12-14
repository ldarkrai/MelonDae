#Requires -Version 7.0
param(
    [Parameter(Mandatory)][string]$VcTools,
    [Parameter(Mandatory)][string]$SdkLibs,
    [string]$SdkHeaders
)

# Run with dot sourcing to use extracted SDK libraries without changing system PATH.
$vc = (Resolve-Path $VcTools).Path
$sdk = (Resolve-Path $SdkLibs).Path
$linkerDir = Join-Path $vc 'bin/Hostx64/x64'
$um = Join-Path $sdk 'um/x64'
$ucrt = Join-Path $sdk 'ucrt/x64'
foreach ($library in @((Join-Path $linkerDir 'link.exe'), (Join-Path $um 'kernel32.lib'), (Join-Path $ucrt 'ucrt.lib'))) {
    if (!(Test-Path -LiteralPath $library -PathType Leaf)) { throw "Missing build dependency: $library" }
}
$env:Path = "$linkerDir;$env:Path"
$env:LIB = "$vc\lib\x64;$um;$ucrt"
if ($SdkHeaders) {
    $headers = (Resolve-Path $SdkHeaders).Path
    $env:INCLUDE = "$vc\include;$headers\ucrt;$headers\shared;$headers\um;$headers\winrt"
}
$env:CARGO_BUILD_JOBS = '1'
