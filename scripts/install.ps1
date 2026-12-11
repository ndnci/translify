# Translify installer for Windows. Installs for the current user only: no administrator rights.
#
#   irm https://github.com/ndnci/translify/releases/latest/download/install.ps1 | iex
#
# What it does, and nothing else:
#   1. downloads the release archive and the release's SHA256SUMS;
#   2. checks the archive against its checksum and stops if it does not match;
#   3. copies translify.exe into $env:TRANSLIFY_PREFIX\bin (default
#      %LOCALAPPDATA%\Programs\translify\bin) and adds that folder to the user's PATH.
# $env:TRANSLIFY_VERSION chooses the release (default: the latest). Uninstall: delete the folder
# and remove it from PATH.
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'

$repo = 'ndnci/translify'
$prefix = if ($env:TRANSLIFY_PREFIX) { $env:TRANSLIFY_PREFIX } else { Join-Path $env:LOCALAPPDATA 'Programs\translify' }
$version = if ($env:TRANSLIFY_VERSION) { $env:TRANSLIFY_VERSION.TrimStart('v') } else { 'latest' }

if ($env:PROCESSOR_ARCHITECTURE -ne 'AMD64') {
    throw "no release for $($env:PROCESSOR_ARCHITECTURE): Translify ships for 64-bit x86 Windows"
}
$target = 'x86_64-pc-windows-msvc'

if ($version -eq 'latest') {
    try {
        $version = (Invoke-RestMethod "https://api.github.com/repos/$repo/releases/latest").tag_name.TrimStart('v')
    } catch {
        # No stable release yet: the most recent pre-release.
        $release = Invoke-RestMethod "https://api.github.com/repos/$repo/releases?per_page=1"
        if (-not $release) { throw 'no release published yet' }
        $version = $release[0].tag_name.TrimStart('v')
    }
}
$name = "translify-$version-$target.zip"
$base = "https://github.com/$repo/releases/download/v$version"
$work = Join-Path ([System.IO.Path]::GetTempPath()) ([System.IO.Path]::GetRandomFileName())
New-Item -ItemType Directory -Path $work | Out-Null
try {
    Write-Host "Downloading $name..."
    Invoke-WebRequest "$base/$name" -OutFile (Join-Path $work $name) -UseBasicParsing
    Invoke-WebRequest "$base/SHA256SUMS" -OutFile (Join-Path $work 'SHA256SUMS') -UseBasicParsing

    $line = Get-Content (Join-Path $work 'SHA256SUMS') | Where-Object { ($_ -split '\s+')[1] -in @($name, "*$name") } | Select-Object -First 1
    if (-not $line) { throw "$name is not listed in SHA256SUMS" }
    $expected = ($line -split '\s+')[0]
    $actual = (Get-FileHash (Join-Path $work $name) -Algorithm SHA256).Hash
    if ($expected -ne $actual.ToLowerInvariant()) { throw "checksum mismatch for ${name}: the download is damaged or was altered" }
    Write-Host 'Checksum verified.'

    Expand-Archive (Join-Path $work $name) -DestinationPath $work
    $source = Join-Path $work "translify-$version-$target\bin\translify.exe"
    if (-not (Test-Path $source)) { throw "$name is not a Translify release archive" }

    $bin = Join-Path $prefix 'bin'
    New-Item -ItemType Directory -Force -Path $bin | Out-Null
    $exe = Join-Path $bin 'translify.exe'
    # A running translify.exe (during an upgrade) cannot be overwritten, but it can be renamed.
    Remove-Item "$exe.old" -Force -ErrorAction SilentlyContinue
    if (Test-Path $exe) { Move-Item $exe "$exe.old" -Force }
    Copy-Item $source $exe

    $path = [Environment]::GetEnvironmentVariable('Path', 'User')
    if (-not (($path -split ';') -contains $bin)) {
        [Environment]::SetEnvironmentVariable('Path', ((@($path, $bin) | Where-Object { $_ }) -join ';'), 'User')
        Write-Host "Added $bin to your PATH: open a new terminal to use translify."
    }
    Write-Host ''
    Write-Host "Translify $version was installed in $prefix."
    Write-Host 'Next: translify init, in your project'
} finally {
    Remove-Item $work -Recurse -Force -ErrorAction SilentlyContinue
}
