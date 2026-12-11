# Translify installer for Windows. Installs for the current user only: no administrator rights.
#
#   irm https://github.com/ndnci/translify/releases/latest/download/install.ps1 | iex
#
# What it does, and nothing else:
#   1. downloads the release archive (and the desktop application's when asked) and the
#      release's SHA256SUMS;
#   2. checks each archive against its checksum and stops if one does not match;
#   3. copies translify.exe into $env:TRANSLIFY_PREFIX\bin (default
#      %LOCALAPPDATA%\Programs\translify\bin) and adds that folder to the user's PATH.
# $env:TRANSLIFY_VERSION chooses the release (default: the latest). With $env:TRANSLIFY_DESKTOP=1,
# the desktop application (translify-desktop.exe, opened by `translify ui`) is installed too; an
# installation that has it keeps it on update. Uninstall: delete the folder and remove it from
# PATH.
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
$bin = Join-Path $prefix 'bin'
$programs = @('translify')
if ($env:TRANSLIFY_DESKTOP -or (Test-Path (Join-Path $bin 'translify-desktop.exe'))) { $programs += 'translify-desktop' }
$base = "https://github.com/$repo/releases/download/v$version"
$work = Join-Path ([System.IO.Path]::GetTempPath()) ([System.IO.Path]::GetRandomFileName())
New-Item -ItemType Directory -Path $work | Out-Null
try {
    Invoke-WebRequest "$base/SHA256SUMS" -OutFile (Join-Path $work 'SHA256SUMS') -UseBasicParsing
    $sums = Get-Content (Join-Path $work 'SHA256SUMS')
    New-Item -ItemType Directory -Force -Path $bin | Out-Null
    foreach ($program in $programs) {
        $name = "$program-$version-$target.zip"
        Write-Host "Downloading $name..."
        Invoke-WebRequest "$base/$name" -OutFile (Join-Path $work $name) -UseBasicParsing

        $line = $sums | Where-Object { ($_ -split '\s+')[1] -in @($name, "*$name") } | Select-Object -First 1
        if (-not $line) { throw "$name is not listed in SHA256SUMS" }
        $expected = ($line -split '\s+')[0]
        $actual = (Get-FileHash (Join-Path $work $name) -Algorithm SHA256).Hash
        if ($expected -ne $actual.ToLowerInvariant()) { throw "checksum mismatch for ${name}: the download is damaged or was altered" }
        Write-Host "Checksum of $name verified."

        Expand-Archive (Join-Path $work $name) -DestinationPath $work
        $source = Join-Path $work "$program-$version-$target\bin\$program.exe"
        if (-not (Test-Path $source)) { throw "$name is not a Translify release archive" }

        $exe = Join-Path $bin "$program.exe"
        # A running program (translify.exe during an upgrade) cannot be overwritten, but it can be
        # renamed.
        Remove-Item "$exe.old" -Force -ErrorAction SilentlyContinue
        if (Test-Path $exe) { Move-Item $exe "$exe.old" -Force }
        Copy-Item $source $exe
    }

    $path = [Environment]::GetEnvironmentVariable('Path', 'User')
    if (-not (($path -split ';') -contains $bin)) {
        [Environment]::SetEnvironmentVariable('Path', ((@($path, $bin) | Where-Object { $_ }) -join ';'), 'User')
        Write-Host "Added $bin to your PATH: open a new terminal to use translify."
    }
    Write-Host ''
    Write-Host "Translify $version was installed in $prefix."
    if ($programs -contains 'translify-desktop') { Write-Host 'The desktop application opens with: translify ui' }
    Write-Host 'Next: translify init, in your project'
} finally {
    Remove-Item $work -Recurse -Force -ErrorAction SilentlyContinue
}
