#Requires -Version 7.0
param(
    [Parameter(Mandatory)][string]$PortableZip,
    [Parameter(Mandatory)][string]$Installer,
    [Parameter(Mandatory)][string]$VideoFixture,
    [ValidatePattern('^[A-Za-z][A-Za-z0-9]{0,31}$')][string]$ProductId = 'Melondae',
    [switch]$SkipGui
)

$ErrorActionPreference = 'Stop'
$key = "HKCU:/Software/Microsoft/Windows/CurrentVersion/Uninstall/$ProductId"
if (Test-Path -LiteralPath $key) { throw 'The installer identity already exists. Use a separate QA product ID or host.' }
$archive = (Resolve-Path -LiteralPath $PortableZip).Path
$setup = (Resolve-Path -LiteralPath $Installer).Path
$fixture = (Resolve-Path -LiteralPath $VideoFixture).Path
$base = (New-Item -ItemType Directory -Force (Join-Path $PSScriptRoot ('../target/package-smoke-' + [Guid]::NewGuid().ToString('N')))).FullName
$portable = (New-Item -ItemType Directory -Path (Join-Path $base 'portable ñ')).FullName
$installed = Join-Path $base 'instalado ñ'
$local = (New-Item -ItemType Directory -Path (Join-Path $base 'perfil local ñ')).FullName
$media = Join-Path $base 'fuente ñ.mp4'
$originalExport = Join-Path $base 'carta exportada.txt'
Copy-Item -LiteralPath $fixture -Destination $media
Set-Content -LiteralPath $originalExport 'exportación externa de prueba' -Encoding utf8
$originalMedia = (Get-FileHash -LiteralPath $media).Hash
$originalCard = (Get-FileHash -LiteralPath $originalExport).Hash

function Start-Isolated([string]$Path, [string[]]$Arguments, [string]$RawArguments) {
    $start = [Diagnostics.ProcessStartInfo]::new($Path)
    $start.UseShellExecute = $false
    $start.CreateNoWindow = $true
    $start.WorkingDirectory = Split-Path -Parent $Path
    $start.Environment['PATH'] = "$env:SystemRoot\System32;$env:SystemRoot"
    $start.Environment['LOCALAPPDATA'] = $local
    $null = $start.Environment.Remove('MELONDAE_FFMPEG_BIN')
    foreach ($argument in $Arguments) { $start.ArgumentList.Add($argument) }
    if ($RawArguments) { $start.Arguments = $RawArguments }
    return [Diagnostics.Process]::Start($start)
}

function Test-AppWindow([string]$Folder) {
    $app = Start-Isolated (Join-Path $Folder 'melondae.exe') @($media)
    try {
        $timer = [Diagnostics.Stopwatch]::StartNew()
        do {
            $app.Refresh()
            if ($app.HasExited) { throw "Packaged application exited with code $($app.ExitCode)" }
            if ($app.MainWindowTitle -eq 'Melon~dae' -and $app.Responding) { break }
            if ($timer.Elapsed.TotalSeconds -ge 20) { throw 'No responsive window appeared' }
            Start-Sleep -Milliseconds 100
        } while ($true)
        Start-Sleep -Milliseconds 1200
        $crt = @($app.Modules | Where-Object ModuleName -EQ 'vcruntime140.dll')
        if ($crt.Count -ne 1 -or (Split-Path -Parent $crt[0].FileName) -ne $Folder) { throw 'The application did not load the packaged VC runtime' }
        if (!$app.CloseMainWindow() -or !$app.WaitForExit(8000) -or $app.ExitCode -ne 0) { throw 'Could not close packaged application normally' }
    } finally {
        if (!$app.HasExited) { $app.Kill(); $null = $app.WaitForExit(5000) }
        $app.Dispose()
    }
}

function Test-Program([string]$Folder, [bool]$Portable) {
    if ((Test-Path -LiteralPath (Join-Path $Folder 'portable.flag')) -ne $Portable) { throw 'Unexpected operating mode' }
    $probe = Start-Isolated (Join-Path $Folder 'bin/ffprobe.exe') @('-v','error','-show_entries','stream=width,height','-of','json',$media)
    if (!$probe.WaitForExit(12000) -or $probe.ExitCode -ne 0) { throw 'Packaged FFprobe could not open the Unicode fixture' }
    $decoder = Start-Isolated (Join-Path $Folder 'bin/ffmpeg.exe') @('-v','error','-i',$media,'-map','0:v:0','-frames:v','3','-vf','scale=48:32,setsar=1','-pix_fmt','rgba','-f','rawvideo',(Join-Path $Folder 'decoded.rgba'))
    if (!$decoder.WaitForExit(15000) -or $decoder.ExitCode -ne 0) { throw 'Packaged FFmpeg could not decode the Unicode fixture' }
    $pixels = Get-Item -LiteralPath (Join-Path $Folder 'decoded.rgba')
    if ($pixels.Length -ne 18432) { throw 'Unexpected output from packaged FFmpeg' }
    if (!$SkipGui) { Test-AppWindow $Folder }
}

function Test-ReadOnlyPortable {
    $folder = Join-Path $base 'solo lectura ñ'
    [IO.Compression.ZipFile]::ExtractToDirectory($archive, $folder)
    $original = Get-Acl -LiteralPath $folder
    $readOnly = Get-Acl -LiteralPath $folder
    $user = [Security.Principal.WindowsIdentity]::GetCurrent().User
    $rule = [Security.AccessControl.FileSystemAccessRule]::new($user, 'Write, Delete', 'ContainerInherit, ObjectInherit', 'None', 'Deny')
    $readOnly.AddAccessRule($rule)
    Set-Acl -LiteralPath $folder -AclObject $readOnly
    try {
        try {
            [IO.File]::WriteAllText((Join-Path $folder 'write-test.txt'), 'test')
            throw 'Read-only test folder still accepts writes'
        } catch [UnauthorizedAccessException] {}
        Test-AppWindow $folder
        if (Test-Path -LiteralPath (Join-Path $folder 'data')) { throw 'Read-only app directory unexpectedly acquired a data folder' }
    } finally {
        Set-Acl -LiteralPath $folder -AclObject $original
    }
}

[IO.Compression.ZipFile]::ExtractToDirectory($archive, $portable)
Test-Program $portable $true
if (!$SkipGui) { Test-ReadOnlyPortable }

try {
    $install = Start-Isolated $setup @() "/S /D=$installed"
    if (!$install.WaitForExit(45000) -or $install.ExitCode -ne 0) { throw 'The per-user installer failed' }
    if ((Get-ItemProperty -LiteralPath $key).InstallLocation -ne $installed) { throw 'Unexpected per-user installation location' }
    Test-Program $installed $false
    $data = (New-Item -ItemType Directory -Force (Join-Path $local 'Melondae')).FullName
    $saved = Join-Path $data 'criterio-de-preservacion.txt'
    Set-Content -LiteralPath $saved 'datos del editor' -Encoding utf8
    $dataHash = (Get-FileHash -LiteralPath $saved).Hash

    $reinstall = Start-Isolated $setup @() "/S /D=$installed"
    if (!$reinstall.WaitForExit(45000) -or $reinstall.ExitCode -ne 0) { throw 'Reinstalling with the same per-user identity failed' }
    if ((Get-FileHash -LiteralPath $saved).Hash -ne $dataHash) { throw 'Reinstallation changed the editor data' }

    $uninstaller = Start-Isolated (Join-Path $installed 'uninstall.exe') @('/S')
    if (!$uninstaller.WaitForExit(20000) -or $uninstaller.ExitCode -ne 0) { throw 'Uninstaller failed' }
    $timer = [Diagnostics.Stopwatch]::StartNew()
    while (Test-Path -LiteralPath $key) {
        if ($timer.Elapsed.TotalSeconds -ge 20) { throw 'Uninstallation did not finish' }
        Start-Sleep -Milliseconds 100
    }
    if (Test-Path -LiteralPath (Join-Path $installed 'melondae.exe')) { throw 'Installed executable was not removed' }
    if ((Get-FileHash -LiteralPath $saved).Hash -ne $dataHash) { throw 'Uninstallation changed the editor data' }
    if ((Get-FileHash -LiteralPath $media).Hash -ne $originalMedia -or (Get-FileHash -LiteralPath $originalExport).Hash -ne $originalCard) { throw 'A source file or export changed' }
} finally {
    $uninstallerPath = Join-Path $installed 'uninstall.exe'
    if ((Test-Path -LiteralPath $key) -and (Test-Path -LiteralPath $uninstallerPath)) {
        $cleanup = Start-Isolated $uninstallerPath @('/S')
        $null = $cleanup.WaitForExit(20000)
    }
}

[pscustomobject]@{
    Portable = 'PASS'
    PerUserSetup = 'PASS'
    UnicodeVideo = 'PASS'
    UninstallerPreservesData = 'PASS'
    ReinstallPreservesData = 'PASS'
    AppWindow = if ($SkipGui) { 'NOT RUN' } else { 'PASS' }
    ReadOnlyPortableStartup = if ($SkipGui) { 'NOT RUN' } else { 'PASS' }
    TestDirectory = $base
}
