# Build a flat CNWoW patch archive: two cmd scripts and two exe files only.
# The upstream CLI is downloaded from the newest CNWoW_Patcher CLI release on GitHub.
# Upstream licenses stay in this source repository and are not shipped.
[CmdletBinding()]
param(
    [string]$ToolPath,
    [string]$Destination,
    # Optional manual SHA-256 pin for the CLI exe. When omitted, the digest of
    # the GitHub release asset is used for downloads, and no pin for local exe.
    [string]$ExpectedSha256,
    # Skip the network and use a CLI exe already on disk.
    [switch]$Offline
)

$ErrorActionPreference = 'Stop'
# Read the patch version from Cargo.toml [package].version for the zip name.
$CargoToml = Join-Path $PSScriptRoot 'Cargo.toml'
if (!(Test-Path -LiteralPath $CargoToml -PathType Leaf)) { throw "Cargo.toml not found: $CargoToml" }
$manifest = Get-Content -LiteralPath $CargoToml -Raw
if ($manifest -notmatch '(?ms)^\[package\]\s*\r?\n(?:(?!^\[).*\r?\n)*?\s*version\s*=\s*"([^"]+)"') {
    throw 'Could not read [package].version from Cargo.toml.'
}
$version = $Matches[1]
$ApiReleases = 'https://api.github.com/repos/adavak/CNWoW_Patcher/releases'
$CliAssetPattern = '^CNWoW_Patcher_CLI-.+\.zip$'
$CliExeName = 'CN-WoW Patcher CLI.exe'
$UpstreamDir = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '../CNWoW_Patcher'))
$CacheDir = Join-Path $PSScriptRoot 'target/upstream-cli'
if (!$Destination) {
    $Destination = Join-Path $PSScriptRoot "dist/patch-$(Get-Date -Format yyyyMMdd-HHmmss-fff)"
}
$Destination = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($Destination)
$stage = Join-Path $Destination 'cnwow-patch'
$zip = Join-Path $Destination "cnwow-patch-$version.zip"
if ((Test-Path -LiteralPath $stage) -or (Test-Path -LiteralPath $zip)) {
    throw "Choose a new -Destination. Output already exists."
}

if ($ToolPath) {
    if (!(Test-Path -LiteralPath $ToolPath -PathType Leaf)) {
        throw "Tool not found: $ToolPath."
    }
    $ToolPath = (Resolve-Path -LiteralPath $ToolPath).Path
} elseif ($Offline) {
    # Local-only fallback: use a CLI exe already extracted beside this repo.
    foreach ($name in "CNWoW_Patcher_CLI-1.39.0/$CliExeName","build/$CliExeName",$CliExeName) {
        $candidate = Join-Path $UpstreamDir $name
        if (Test-Path -LiteralPath $candidate -PathType Leaf) { $ToolPath = $candidate; break }
    }
    if (!$ToolPath) {
        throw "Offline mode: $CliExeName not found in $UpstreamDir. Extract a CNWoW_Patcher CLI release there, or pass -ToolPath."
    }
    $ToolPath = (Resolve-Path -LiteralPath $ToolPath).Path
} else {
    # Fetch the newest release that carries a CLI zip. /latest is the GUI app,
    # so select by asset name instead of relying on the latest tag.
    [void][IO.Directory]::CreateDirectory($CacheDir)
    $headers = @{ 'User-Agent' = 'cnwow-patcher-for-bigfoot'; 'Accept' = 'application/vnd.github+json' }
    if ($env:GITHUB_TOKEN) { $headers['Authorization'] = "Bearer $($env:GITHUB_TOKEN)" }
    $metaCache = Join-Path $CacheDir 'releases.json'
    try {
        $response = Invoke-WebRequest -Uri $ApiReleases -Headers $headers -TimeoutSec 30 -UseBasicParsing
        $releases = $response.Content | ConvertFrom-Json
        [IO.File]::WriteAllText($metaCache, $response.Content)
    } catch {
        if (Test-Path -LiteralPath $metaCache -PathType Leaf) {
            Write-Warning "Could not refresh the release list ($_). Using cached metadata: $metaCache"
            $releases = [IO.File]::ReadAllText($metaCache) | ConvertFrom-Json
        } else {
            throw "Could not fetch the CNWoW_Patcher release list: $_. Set GITHUB_TOKEN, download the CLI into $UpstreamDir and use -Offline, or pass -ToolPath."
        }
    }
    $release = $releases |
        Where-Object { @($_.assets | Where-Object { $_.name -match $CliAssetPattern }).Count -gt 0 } |
        Sort-Object { [datetime]$_.published_at } -Descending |
        Select-Object -First 1
    if (!$release) { throw 'No CNWoW_Patcher release with a CLI zip asset was found.' }
    $asset = $release.assets | Where-Object { $_.name -match $CliAssetPattern } | Select-Object -First 1
    if (!$asset.digest -or $asset.digest -notmatch '^sha256:[0-9a-fA-F]{64}$') {
        throw "Release $($release.tag_name) has no usable sha256 digest for $($asset.name)."
    }
    $expectedZipHash = ($asset.digest -replace '^sha256:', '').ToLowerInvariant()

    [void][IO.Directory]::CreateDirectory($CacheDir)
    $cachedZip = Join-Path $CacheDir $asset.name
    $needDownload = !(Test-Path -LiteralPath $cachedZip -PathType Leaf)
    if (!$needDownload) {
        $cachedHash = (Get-FileHash -LiteralPath $cachedZip -Algorithm SHA256).Hash.ToLowerInvariant()
        $needDownload = $cachedHash -ne $expectedZipHash
    }
    if ($needDownload) {
        Write-Host "Downloading $($asset.name) from release $($release.tag_name)..."
        Invoke-WebRequest -Uri $asset.browser_download_url -Headers $headers -OutFile $cachedZip -TimeoutSec 180
    }
    $actualZipHash = (Get-FileHash -LiteralPath $cachedZip -Algorithm SHA256).Hash.ToLowerInvariant()
    if ($actualZipHash -ne $expectedZipHash) {
        throw "CLI zip SHA256 mismatch: expected $expectedZipHash ($($release.tag_name)), got $actualZipHash."
    }

    $extract = Join-Path $CacheDir ($release.tag_name + '-extracted')
    if (Test-Path -LiteralPath $extract) { Remove-Item -LiteralPath $extract -Recurse -Force }
    [void][IO.Directory]::CreateDirectory($extract)
    Add-Type -AssemblyName System.IO.Compression.FileSystem
    [IO.Compression.ZipFile]::ExtractToDirectory($cachedZip, $extract)
    $exe = Get-ChildItem -LiteralPath $extract -Recurse -File -Filter $CliExeName | Select-Object -First 1
    if (!$exe) { throw "$CliExeName not found inside $($asset.name)." }
    $ToolPath = $exe.FullName
    Write-Host "Upstream CLI: $($release.tag_name) ($CliExeName)"
}

$actual = (Get-FileHash -LiteralPath $ToolPath -Algorithm SHA256).Hash.ToLowerInvariant()
if ($ExpectedSha256) {
    $pin = $ExpectedSha256.ToLowerInvariant()
    if ($actual -ne $pin) {
        throw "Upstream CLI SHA256 mismatch: expected $pin, got $actual. Check -ExpectedSha256."
    }
}

$oldHash = $env:BIGFOOT_PATCH_TOOL_SHA256
Push-Location -LiteralPath $PSScriptRoot
try {
    $target = Join-Path $PSScriptRoot 'target'
    [void][IO.Directory]::CreateDirectory($target)
    $env:BIGFOOT_PATCH_TOOL_SHA256 = $actual
    $buildArgs = @('build','--release','--locked','--target-dir',$target)
    if ($Offline) { $buildArgs += '--offline' }
    & cargo @buildArgs
    if ($LASTEXITCODE) { throw 'Patch build failed.' }

    [void][IO.Directory]::CreateDirectory($stage)
    Copy-Item -LiteralPath $ToolPath -Destination (Join-Path $stage 'cnwow.exe')
    if ((Get-FileHash -LiteralPath (Join-Path $stage 'cnwow.exe')).Hash.ToLowerInvariant() -ne $actual) {
        throw 'Tool changed during build.'
    }
    Copy-Item -LiteralPath (Join-Path $target 'release/bigfoot-patch.exe') -Destination $stage
    foreach ($cmd in 'Install-Patch.cmd','Remove-Patch.cmd') {
        $body = [IO.File]::ReadAllText((Join-Path $PSScriptRoot $cmd)) -replace '\r?\n', [Environment]::NewLine
        [IO.File]::WriteAllText((Join-Path $stage $cmd), $body, [Text.Encoding]::ASCII)
    }
    Add-Type -AssemblyName System.IO.Compression.FileSystem
    [IO.Compression.ZipFile]::CreateFromDirectory($stage, $zip)
    Write-Host "Package: $zip"
    Get-FileHash -LiteralPath $zip
} finally {
    $env:BIGFOOT_PATCH_TOOL_SHA256 = $oldHash
    Pop-Location
}
