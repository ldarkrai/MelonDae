#Requires -Version 7.0
param(
    [Parameter(Mandatory)][string]$Exe,
    [Parameter(Mandatory)][string]$FfmpegInstall,
    [Parameter(Mandatory)][string]$FfmpegArchive,
    [Parameter(Mandatory)][string]$FfmpegSignature,
    [Parameter(Mandatory)][string]$VcRedist,
    [Parameter(Mandatory)][string]$MakeNsis,
    [string]$Output = 'dist',
    [ValidatePattern('^[A-Za-z][A-Za-z0-9]{0,31}$')][string]$ProductId = 'Melondae'
)

$ErrorActionPreference = 'Stop'
$repo = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '..')).Path
$exePath = (Resolve-Path -LiteralPath $Exe).Path
$ffmpegRoot = (Resolve-Path -LiteralPath $FfmpegInstall).Path
$ffmpeg = Join-Path $ffmpegRoot 'bin/ffmpeg.exe'
$ffprobe = Join-Path $ffmpegRoot 'bin/ffprobe.exe'
$archive = (Resolve-Path -LiteralPath $FfmpegArchive).Path
$signature = (Resolve-Path -LiteralPath $FfmpegSignature).Path
$runtime = (Resolve-Path -LiteralPath $VcRedist).Path
$compiler = (Resolve-Path -LiteralPath $MakeNsis).Path
$icon = Join-Path $repo 'assets/brand/melondae.ico'
$release = (New-Item -ItemType Directory -Force -Path $Output).FullName
$version = [Diagnostics.FileVersionInfo]::GetVersionInfo($exePath)
if ($version.ProductName -ne 'Melon~dae' -or $version.ProductVersion -notmatch '^[0-9]+\.[0-9]+\.[0-9]+([-.a-zA-Z0-9]+)?$') {
    throw 'Use a Melon~dae build with the Windows version resource.'
}
if ((Get-FileHash -LiteralPath $archive).Hash -ne '8155BDAF6640BFCEC206D543A152832D1737A225EB64EDF7D9E4F912F0F04BAC') {
    throw 'FFmpeg source must match the verified 8.1.4 archive.'
}
if ((Get-FileHash -LiteralPath $signature).Hash -ne 'D794DE75A9C52410B1C4BCEBCD71CE1605E1745ABCD210C3FFEB346F4DDCE819') {
    throw 'FFmpeg signature must match the verified 8.1.4 release.'
}
$buildInfo = (& $ffmpeg -version 2>&1 | Out-String)
if ($LASTEXITCODE -or $buildInfo -notmatch 'ffmpeg version 8\.1\.4\b' -or $buildInfo -notmatch '--enable-shared' -or $buildInfo -match '--enable-(gpl|nonfree|version3)') {
    throw 'Expected the shared LGPL-only FFmpeg build made by scripts/build-ffmpeg.sh.'
}
& $ffprobe -version | Out-Null
if ($LASTEXITCODE) { throw 'Could not run the FFprobe companion executable.' }

$name = "Melondae-$($version.ProductVersion)-windows-x64"
$zip = Join-Path $release "$name-portable.zip"
$setup = Join-Path $release "$name-setup.exe"
$manifest = Join-Path $release "$name-SHA256SUMS.txt"
foreach ($artifact in $zip, $setup, $manifest) {
    if (Test-Path -LiteralPath $artifact) { throw "An artifact already exists at $artifact" }
}

function Copy-CargoNotices([string]$Destination) {
    Push-Location -LiteralPath $repo
    try {
        $metadata = cargo metadata --locked --format-version 1 --filter-platform x86_64-pc-windows-msvc | ConvertFrom-Json
        if ($LASTEXITCODE) { throw 'Cargo metadata failed.' }
        $active = cargo tree -p melondae-app --locked --target x86_64-pc-windows-msvc --edges normal,build --prefix none --format '{p}'
        if ($LASTEXITCODE) { throw 'Could not resolve the Windows dependency tree.' }
    } finally { Pop-Location }

    $names = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
    foreach ($line in $active) {
        if ($line -match '^([\w-]+) v([^\s]+)') { [void]$names.Add("$($Matches[1]):$($Matches[2])") }
    }
    $index = [Collections.Generic.List[string]]::new()
    $index.Add("Package`tVersion`tDeclaredLicense`tNoticeFiles`tRepository")
    $noticeRoot = Join-Path $repo 'packaging/rust-notices'
    $sourceIndex = Join-Path $noticeRoot 'sources.tsv'
    $supplements = @{}
    foreach ($notice in (Import-Csv -LiteralPath $sourceIndex -Delimiter "`t")) {
        $supplements["$($notice.Package):$($notice.Version)"] = $notice.Group
    }
    foreach ($package in ($metadata.packages | Sort-Object -Property name, version)) {
        $key = "$($package.name):$($package.version)"
        if (!$package.source -or !$names.Contains($key)) { continue }
        $origin = Split-Path -Parent $package.manifest_path
        $docs = @(Get-ChildItem -LiteralPath $origin -Recurse -File | Where-Object {
            $_.Length -le 1MB -and $_.Extension -in '', '.txt', '.md', '.rst', '.html' -and $_.Name -match '(?i)(licen[cs]e|copying|copyright|unlicense|^ofl|^notice)'
        })
        if ($docs.Count -eq 0) {
            if (!$supplements.ContainsKey($key)) { throw "Missing license notice for $key" }
            $origin = Join-Path $noticeRoot $supplements[$key]
            $docs = @(Get-ChildItem -LiteralPath $origin -File)
            if ($docs.Count -eq 0) { throw "Empty license supplement for $key" }
        }
        foreach ($doc in $docs) {
            $relative = [IO.Path]::GetRelativePath($origin, $doc.FullName)
            $target = Join-Path (Join-Path $Destination "$($package.name)-$($package.version)") $relative
            $null = New-Item -ItemType Directory -Force (Split-Path -Parent $target)
            Copy-Item -LiteralPath $doc.FullName -Destination $target
        }
        $index.Add("$($package.name)`t$($package.version)`t$($package.license)`t$($docs.Count)`t$($package.repository)")
    }
    $index | Set-Content -LiteralPath (Join-Path $Destination 'index.tsv') -Encoding utf8
    Copy-Item -LiteralPath $sourceIndex,(Join-Path $noticeRoot 'README.md') -Destination $Destination
}

function Nsis-Literal([string]$Value) { return $Value.Replace('$','$$') }

$staging = (New-Item -ItemType Directory -Force (Join-Path $repo ('target/package-' + [Guid]::NewGuid().ToString('N')))).FullName
$payload = (New-Item -ItemType Directory -Path (Join-Path $staging 'payload')).FullName
$bin = (New-Item -ItemType Directory -Path (Join-Path $payload 'bin')).FullName
$licenses = (New-Item -ItemType Directory -Path (Join-Path $payload 'licenses')).FullName
$ffmpegLicense = (New-Item -ItemType Directory -Path (Join-Path $licenses 'FFmpeg')).FullName
$cargoLicenses = (New-Item -ItemType Directory -Path (Join-Path $licenses 'Rust')).FullName
$nsisRoot = Split-Path -Parent $compiler
$nsisNotice = Join-Path $nsisRoot 'COPYING'
if (!(Test-Path -LiteralPath $nsisNotice)) { $nsisNotice = Join-Path (Split-Path -Parent $nsisRoot) 'COPYING' }
Copy-Item -LiteralPath $nsisNotice -Destination (Join-Path $licenses 'NSIS-COPYING.txt')
Copy-Item -LiteralPath $exePath -Destination (Join-Path $payload 'melondae.exe')
Copy-Item -LiteralPath $ffmpeg,$ffprobe -Destination $bin
$avDlls = @(Get-ChildItem -LiteralPath (Join-Path $ffmpegRoot 'bin') -File -Filter '*.dll')
if ($avDlls.Count -eq 0) { throw 'The FFmpeg build must include replaceable shared libraries.' }
$avDlls | Copy-Item -Destination $bin

# App-local Microsoft runtime files must come from the x64 VC REDIST directory.
foreach ($dll in 'vcruntime140.dll','vcruntime140_1.dll') {
    $source = Join-Path $runtime $dll
    if (!(Test-Path -LiteralPath $source -PathType Leaf)) { throw "Missing Microsoft x64 runtime file $dll" }
    $trust = Get-AuthenticodeSignature -LiteralPath $source
    if ($trust.Status -ne 'Valid' -or $trust.SignerCertificate.Subject -notmatch 'O=Microsoft Corporation') {
        throw "Expected an authentic Microsoft Visual C++ redistributable file at $source"
    }
    Copy-Item -LiteralPath $source -Destination $payload
    Copy-Item -LiteralPath $source -Destination $bin
}
@(
    'Microsoft Visual C++ x64 runtime from the Visual Studio VC REDIST directory.'
    'https://learn.microsoft.com/cpp/windows/redistributing-visual-cpp-files'
    foreach ($dll in 'vcruntime140.dll','vcruntime140_1.dll') {
        $source = Join-Path $runtime $dll
        $versionOfFile = [Diagnostics.FileVersionInfo]::GetVersionInfo($source).FileVersion
        "$dll $versionOfFile SHA-256 $((Get-FileHash -LiteralPath $source).Hash)"
    }
) | Set-Content -LiteralPath (Join-Path $licenses 'Microsoft-VC-REDIST.txt') -Encoding utf8

Copy-Item -LiteralPath (Join-Path $repo 'packaging/README-user.txt') -Destination $payload
foreach ($nameOfDoc in 'MANUAL.es.md','MANUAL.en.md') { Copy-Item -LiteralPath (Join-Path $repo "docs/$nameOfDoc") -Destination $payload }
Copy-Item -LiteralPath $archive,$signature -Destination $ffmpegLicense
Copy-Item -LiteralPath (Join-Path $repo 'scripts/build-ffmpeg.sh') -Destination $ffmpegLicense
Copy-Item -LiteralPath (Join-Path $repo 'docs/THIRD_PARTY.md') -Destination $licenses
$buildInfo | Set-Content -LiteralPath (Join-Path $ffmpegLicense 'BUILD.txt') -Encoding utf8
foreach ($nameOfNotice in 'LICENSE.md','COPYING.LGPLv2.1') {
    Copy-Item -LiteralPath (Join-Path $ffmpegRoot "licenses/$nameOfNotice") -Destination $ffmpegLicense
}
Copy-CargoNotices $cargoLicenses

$install = Join-Path $staging 'install.nsh'
$uninstall = Join-Path $staging 'uninstall.nsh'
$installLines = [Collections.Generic.List[string]]::new()
$removeLines = [Collections.Generic.List[string]]::new()
foreach ($file in (Get-ChildItem -LiteralPath $payload -Recurse -File | Sort-Object -Property FullName)) {
    $relative = Nsis-Literal ([IO.Path]::GetRelativePath($payload, $file.FullName))
    $parent = Split-Path -Parent $relative
    $out = if ($parent) { '$INSTDIR\' + $parent } else { '$INSTDIR' }
    $installLines.Add(('SetOutPath "{0}"' -f $out))
    $installLines.Add(('File "{0}"' -f (Nsis-Literal $file.FullName)))
    $removeLines.Add(('Delete "$INSTDIR\{0}"' -f $relative))
}
foreach ($dir in (Get-ChildItem -LiteralPath $payload -Recurse -Directory | Sort-Object { -$_.FullName.Length })) {
    $removeLines.Add(('RMDir "$INSTDIR\{0}"' -f (Nsis-Literal ([IO.Path]::GetRelativePath($payload, $dir.FullName)))))
}
$installLines | Set-Content -LiteralPath $install -Encoding utf8BOM
$removeLines | Set-Content -LiteralPath $uninstall -Encoding utf8BOM
$installScript = Join-Path $repo 'packaging/melondae.nsi'
$setupTemp = Join-Path $staging "$name-setup.exe"
$zipTemp = Join-Path $staging 'portable.zip'
& $compiler /V2 /WX "/DPRODUCT_ID=$ProductId" "/DAPP_VERSION=$($version.ProductVersion)" "/DWINDOWS_VERSION=$($version.FileMajorPart).$($version.FileMinorPart).$($version.FileBuildPart).$($version.FilePrivatePart)" "/DPRODUCT_ICON=$icon" "/DINSTALL_PAYLOAD=$install" "/DREMOVE_PAYLOAD=$uninstall" "/DPACKAGE_EXE=$setupTemp" $installScript
if ($LASTEXITCODE) { throw 'NSIS could not compile the installer.' }

$null = New-Item -ItemType File -Path (Join-Path $payload 'portable.flag')
[IO.Compression.ZipFile]::CreateFromDirectory($payload, $zipTemp, [IO.Compression.CompressionLevel]::Optimal, $false)
Move-Item -LiteralPath $setupTemp -Destination $setup
Move-Item -LiteralPath $zipTemp -Destination $zip
Get-FileHash -LiteralPath $setup,$zip | ForEach-Object { "$($_.Hash.ToLowerInvariant())  $([IO.Path]::GetFileName($_.Path))" } | Set-Content -LiteralPath $manifest -Encoding ascii
Get-Item -LiteralPath $zip,$setup,$manifest
