# Lilt for Windows. Use a normal PowerShell session, no administrator rights needed.
[CmdletBinding()]
param(
    [switch]$NoDeps,
    [switch]$LocalOnly,
    [switch]$NoPath,
    [string]$FromDir
)

$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
if ($env:OS -ne 'Windows_NT') { throw 'On macOS or Linux use install.sh instead.' }
if ($NoDeps -and $LocalOnly) { throw 'Choose either -NoDeps or -LocalOnly.' }

$cpu = if ($env:PROCESSOR_ARCHITEW6432) { $env:PROCESSOR_ARCHITEW6432 } else { $env:PROCESSOR_ARCHITECTURE }
switch ($cpu) {
    'AMD64' { $arch = 'x64';   $triple = 'x86_64'; $yt = 'yt-dlp.exe';       $ff = 'win64' }
    'ARM64' { $arch = 'arm64'; $triple = 'aarch64'; $yt = 'yt-dlp_arm64.exe'; $ff = 'winarm64' }
    default { throw "No Lilt desktop build for $cpu. See INSTALL.md." }
}

$bin = Join-Path $env:LOCALAPPDATA 'Programs\Lilt\bin'
$tools = Join-Path $env:LOCALAPPDATA 'lilt\tools'
$base = 'https://github.com/sansnow/lilt/releases/latest/download'
$work = Join-Path ([IO.Path]::GetTempPath()) ('lilt-' + [guid]::NewGuid())
$null = [IO.Directory]::CreateDirectory($work)

function Get-Download([string]$Url, [string]$Out) {
    for ($attempt = 1; $attempt -le 3; $attempt++) {
        try {
            Invoke-WebRequest -UseBasicParsing -Uri $Url -OutFile $Out
            return
        } catch {
            if ($attempt -eq 3) { throw }
            Start-Sleep -Seconds $attempt
        }
    }
}

function Get-LiltFile([string]$Name) {
    $out = Join-Path $work $Name
    if ($FromDir) { Copy-Item -LiteralPath (Join-Path $FromDir $Name) -Destination $out }
    else { Get-Download "$base/$Name" $out }
    return $out
}

function Assert-Hash([string]$File, [string]$Expected) {
    if ($Expected -notmatch '^[0-9a-f]{64}$' -or
        (Get-FileHash -Algorithm SHA256 -LiteralPath $File).Hash -ne $Expected) {
        throw "SHA-256 check failed for $(Split-Path $File -Leaf). Installation stopped."
    }
}

function Install-File([string]$Source, [string]$Dest) {
    # Stage on the destination volume so a failed update preserves the previous file.
    $staged = "$Dest.$([guid]::NewGuid()).tmp"
    try {
        [IO.File]::Copy($Source, $staged)
        if ([IO.File]::Exists($Dest)) {
            [IO.File]::Replace($staged, $Dest, "$staged.bak")
            [IO.File]::Delete("$staged.bak")
        } else {
            [IO.File]::Move($staged, $Dest)
        }
    } finally {
        if ([IO.File]::Exists($staged)) { [IO.File]::Delete($staged) }
    }
}

# Only install into Lilt's own tools directory. No machine-wide packages, PATH
# changes for helper programs, executable installers or shell policy changes.
function Install-Helper([string]$Repo, [string]$Pattern, [string[]]$Names) {
    Write-Host "Getting $($Names -join ', ') from $Repo..."
    $release = Invoke-RestMethod -UseBasicParsing -Uri "https://api.github.com/repos/$Repo/releases/latest"
    $assets = @($release.assets | Where-Object { $_.name -like $Pattern })
    if ($assets.Count -ne 1) { throw "Expected one $Pattern file from $Repo. Check INSTALL.md." }
    $asset = $assets[0]
    $file = Join-Path $work $asset.name
    Get-Download $asset.browser_download_url $file
    Assert-Hash $file ($asset.digest -replace '^sha256:', '')
    if ($file.EndsWith('.exe')) {
        Install-File $file (Join-Path $tools $Names[0])
        return
    }
    $folder = Join-Path $work $Names[0].Replace('.exe', '')
    Expand-Archive -LiteralPath $file -DestinationPath $folder
    foreach ($name in $Names) {
        $entries = @(Get-ChildItem -LiteralPath $folder -File -Recurse -Filter $name)
        if ($entries.Count -ne 1) { throw "Could not find $name in $($asset.name)" }
        Install-File $entries[0].FullName (Join-Path $tools $name)
    }
}

function Test-Tool([string]$Name) {
    return (Test-Path -LiteralPath (Join-Path $tools $Name) -PathType Leaf) -or
        ($null -ne (Get-Command $Name -CommandType Application -ErrorAction SilentlyContinue))
}

function Test-JavaScript {
    if (Test-Path -LiteralPath (Join-Path $tools 'deno.exe')) { return $true }
    if (Get-Command node.exe -CommandType Application -ErrorAction SilentlyContinue) {
        if ((& node.exe --version) -match '^v(\d+)' -and [int]$Matches[1] -ge 22) { return $true }
    }
    if (Get-Command deno.exe -CommandType Application -ErrorAction SilentlyContinue) {
        if ((& deno.exe --version | Select-Object -First 1) -match '^deno (\d+\.\d+\.\d+)') {
            return [version]$Matches[1] -ge [version]'2.3.0'
        }
    }
    return $false
}

try {
    Write-Host "Getting Lilt for Windows $arch..."
    $name = "lilt-windows-$arch.zip"
    $sums = Get-LiltFile 'SHA256SUMS'
    $archive = Get-LiltFile $name
    $line = @(Get-Content -LiteralPath $sums | Where-Object { ($_ -split '\s+')[1] -eq $name })
    if ($line.Count -ne 1) { throw "Missing checksum for $name" }
    Assert-Hash $archive ($line[0] -split '\s+')[0]
    Expand-Archive -LiteralPath $archive -DestinationPath (Join-Path $work 'package')
    $exe = Join-Path $work 'package\lilt.exe'
    $null = [IO.Directory]::CreateDirectory($bin)

    if (!$NoDeps) {
        $null = [IO.Directory]::CreateDirectory($tools)
        if (!(Test-Tool 'mpv.exe')) {
            Install-Helper 'mpv-player/mpv' "mpv-v*-$triple-w64-mingw32-full.zip" @('mpv.exe')
        }
        if (!(Test-Tool 'ffmpeg.exe') -or !(Test-Tool 'ffprobe.exe')) {
            Install-Helper 'BtbN/FFmpeg-Builds' "ffmpeg-master-latest-$ff-gpl.zip" @('ffmpeg.exe', 'ffprobe.exe')
        }
        if (!$LocalOnly) {
            if (!(Test-JavaScript)) {
                Install-Helper 'denoland/deno' "deno-$triple-pc-windows-msvc.zip" @('deno.exe')
            }
            # Refresh the private extractor on updates. YouTube changes frequently.
            Install-Helper 'yt-dlp/yt-dlp' $yt @('yt-dlp.exe')
        }
        & $exe --doctor
    } else {
        & $exe --version
    }
    if ($LASTEXITCODE) { throw 'Lilt failed its startup check. Check INSTALL.md.' }
    $dest = Join-Path $bin 'lilt.exe'
    Install-File $exe $dest

    if (!$NoPath) {
        $userPath = [Environment]::GetEnvironmentVariable('Path', 'User')
        if (($userPath -split ';') -notcontains $bin) {
            $newPath = (@($userPath, $bin) | Where-Object { $_ }) -join ';'
            [Environment]::SetEnvironmentVariable('Path', $newPath, 'User')
        }
        if (($env:Path -split ';') -notcontains $bin) { $env:Path = "$bin;$env:Path" }
    }
    Write-Host "Installed $dest"
    if (!$NoPath) { Write-Host 'Run lilt to start listening.' }
} finally {
    Remove-Item -LiteralPath $work -Recurse -Force -ErrorAction SilentlyContinue
}
