<# Install qshelf from a GitHub release (Windows, PowerShell).

  irm https://raw.githubusercontent.com/michelabboud/qshelf/main/scripts/install.ps1 | iex
  & ([scriptblock]::Create((irm .../install.ps1))) -Version v0.5.0

Downloads the x86_64-windows zip for the requested (or latest) release,
verifies its SHA-256 against the release's SHA256SUMS (or the
per-archive .sha256 sidecar on older releases), installs qshelf.exe to
$env:LOCALAPPDATA\Programs\qshelf, and adds that directory to the
per-user PATH. No administrator rights, no build.

Parameters:
  -Version      v0.5.0 or 0.5.0; default: the latest release.
  -InstallDir   where qshelf.exe goes.
  -Repo         owner/repo override (default: michelabboud/qshelf).
  -NoPath       do not modify the per-user PATH.
#>
[CmdletBinding()]
param(
    [string]$Version = $env:QSHELF_VERSION,
    [string]$InstallDir = (if ($env:QSHELF_INSTALL_DIR) { $env:QSHELF_INSTALL_DIR } else { Join-Path $env:LOCALAPPDATA 'Programs\qshelf' }),
    [string]$Repo = 'michelabboud/qshelf',
    [switch]$NoPath
)

$ErrorActionPreference = 'Stop'

function Fail([string]$Msg) { throw "install.ps1: $Msg" }

if (-not [Environment]::Is64BitOperatingSystem) {
    Fail 'releases are x86_64 only; this machine is not 64-bit Windows'
}

if (-not $Version) {
    Write-Host 'install.ps1: finding the latest qshelf release...'
    $rel = Invoke-RestMethod -Headers @{ 'User-Agent' = 'qshelf-installer'; Accept = 'application/vnd.github+json' } `
        "https://api.github.com/repos/$Repo/releases/latest"
    $Version = $rel.tag_name
}
$Version = $Version.TrimStart('v')
$tag = "v$Version"
$asset = "qshelf-$Version-x86_64-windows.zip"
$base = "https://github.com/$Repo/releases/download/$tag"

$tmp = Join-Path $env:TEMP ("qshelf-install-" + [guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Force $tmp | Out-Null
try {
    $zip = Join-Path $tmp $asset
    Write-Host "install.ps1: downloading $asset ($tag)..."
    Invoke-WebRequest -Uri "$base/$asset" -OutFile $zip -UseBasicParsing

    # Verify before anything is installed. Prefer the release-wide
    # SHA256SUMS; fall back to the per-archive sidecar on older releases.
    $expected = $null
    try {
        $sums = Invoke-WebRequest -Uri "$base/SHA256SUMS" -UseBasicParsing
        foreach ($line in ($sums.Content -split "`n")) {
            $parts = $line.Trim() -split '\s+'
            if ($parts.Count -ge 2 -and $parts[1].TrimStart('*') -eq $asset) { $expected = $parts[0]; break }
        }
        if (-not $expected) { Fail "SHA256SUMS has no entry for $asset — refusing to install unverified" }
    } catch {
        # Any terminating fetch error (404 under 5.1's WebException or
        # PS7's HttpRequestException) means "no SHA256SUMS here" — fall
        # through to the sidecar. Verification stays mandatory below:
        # a sidecar failure or empty/mismatched digest still aborts.
        Write-Host "install.ps1: no SHA256SUMS on $tag; falling back to $asset.sha256"
        $side = Invoke-WebRequest -Uri "$base/$asset.sha256" -UseBasicParsing
        $expected = ($side.Content -split '\s+')[0]
        if (-not $expected) { Fail "empty checksum for $asset — refusing to install unverified" }
    }

    $actual = (Get-FileHash $zip -Algorithm SHA256).Hash.ToLower()
    if ($actual -ne $expected.ToLower()) {
        Fail "checksum mismatch for ${asset}: expected $expected, got $actual — refusing to install"
    }
    Write-Host "install.ps1: checksum verified ($actual)"

    $x = Join-Path $tmp 'x'
    Expand-Archive $zip -DestinationPath $x
    $exe = Get-ChildItem $x -Recurse -Filter 'qshelf.exe' | Select-Object -First 1
    if (-not $exe) { Fail "no qshelf.exe inside $asset" }

    New-Item -ItemType Directory -Force $InstallDir | Out-Null
    Copy-Item $exe.FullName (Join-Path $InstallDir 'qshelf.exe') -Force
    $dest = Join-Path $InstallDir 'qshelf.exe'
    $installed = & $dest --version
    Write-Host "install.ps1: installed $installed to $dest"

    if (-not $NoPath) {
        $userPath = [Environment]::GetEnvironmentVariable('Path', 'User')
        if (-not $userPath) { $userPath = '' }
        if (($userPath -split ';') -notcontains $InstallDir) {
            $newPath = if ($userPath) { $userPath.TrimEnd(';') + ';' + $InstallDir } else { $InstallDir }
            [Environment]::SetEnvironmentVariable('Path', $newPath, 'User')
            Write-Host "install.ps1: added $InstallDir to your user PATH (open a new terminal to use it)"
        }
    }
    Write-Host 'install.ps1: done. Try in a new terminal: qshelf status'
} finally {
    Remove-Item $tmp -Recurse -Force -ErrorAction SilentlyContinue
}
