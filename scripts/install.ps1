<# Install qshelf from a GitHub release (Windows, PowerShell).

  irm https://raw.githubusercontent.com/michelabboud/qshelf/main/scripts/install.ps1 | iex
  & ([scriptblock]::Create((irm .../install.ps1))) -Version v0.5.0

Downloads the x86_64-windows zip for the requested (or latest) release,
verifies its SHA-256 against the release's SHA256SUMS (or the
per-archive .sha256 sidecar on older releases), installs qshelf.exe to
$env:LOCALAPPDATA\Programs\qshelf, and adds that directory to the
per-user PATH. No administrator rights, no build.

What the checksum proves: the archive arrived intact and is the one the
release lists. It does NOT prove who published it -- SHA256SUMS comes
from the same release as the archive, so whoever could replace one could
replace both. The release is not signed; trust rests on GitHub's account
and transport security.

An existing qshelf.exe is kept as qshelf.bak-<its version>.exe beside the
new one (an existing backup of that version is kept as it is), and a
downgrade is refused unless -Force (or QSHELF_FORCE=1) is given.

Parameters:
  -Version      v0.5.0 or 0.5.0; default: the latest release.
  -InstallDir   where qshelf.exe goes.
  -Repo         owner/repo override (default: michelabboud/qshelf).
  -NoPath       do not modify the per-user PATH.
  -Force        allow installing an older version over a newer one.
#>
[CmdletBinding()]
param(
    [string]$Version = $env:QSHELF_VERSION,
    [string]$InstallDir,
    [string]$Repo = 'michelabboud/qshelf',
    [switch]$NoPath,
    [switch]$Force
)

$ErrorActionPreference = 'Stop'
if ($env:QSHELF_FORCE -eq '1') { $Force = $true }

# Windows PowerShell 5.1 on .NET Framework may still offer only TLS 1.0/1.1
# by default, which github.com refuses. Add TLS 1.2 to whatever is already
# enabled (never remove a newer protocol). PowerShell 6+ negotiates it.
if ($PSVersionTable.PSVersion.Major -lt 6) {
    [Net.ServicePointManager]::SecurityProtocol =
        [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12
}

# Defaulted in the body, not the param block: an `if` expression in a
# parameter default fails parameter binding ("The term 'if' is not
# recognized") before the script body ever runs.
if (-not $InstallDir) {
    $InstallDir = if ($env:QSHELF_INSTALL_DIR) { $env:QSHELF_INSTALL_DIR } else { Join-Path $env:LOCALAPPDATA 'Programs\qshelf' }
}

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
    # Checksums are downloaded TO FILES and read back as text explicitly:
    # reading `.Content` depends on the response Content-Type (an
    # octet-stream response arrives as bytes, and splitting that as text
    # can reject a perfectly valid checksums file).
    $expected = $null
    $sumsPath = Join-Path $tmp 'SHA256SUMS'
    $sumsFetched = $false
    try {
        Invoke-WebRequest -Uri "$base/SHA256SUMS" -OutFile $sumsPath -UseBasicParsing
        $sumsFetched = $true
    } catch {
        # Fetch failed (404 under 5.1's WebException or PS7's
        # HttpRequestException): no SHA256SUMS on this release. Only
        # this fetch failure falls back — a fetched file with no entry
        # for our asset is a hard refusal below, never a fallback.
        $sumsFetched = $false
    }
    if ($sumsFetched) {
        foreach ($line in ((Get-Content $sumsPath -Raw) -split "`n")) {
            $parts = $line.Trim() -split '\s+'
            if ($parts.Count -ge 2 -and $parts[1].TrimStart('*') -eq $asset) { $expected = $parts[0]; break }
        }
        if (-not $expected) { Fail "SHA256SUMS has no entry for $asset — refusing to install unverified" }
    } else {
        Write-Host "install.ps1: no SHA256SUMS on $tag; falling back to $asset.sha256"
        $sidePath = Join-Path $tmp 'sidecar.sha256'
        Invoke-WebRequest -Uri "$base/$asset.sha256" -OutFile $sidePath -UseBasicParsing
        $expected = ((Get-Content $sidePath -Raw) -split '\s+')[0]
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
    $dest = Join-Path $InstallDir 'qshelf.exe'

    # What is installed now, if anything. A downgrade is refused unless
    # -Force; an installed binary that will not say its version is
    # replaced (it is backed up as "unknown" first).
    $currentVersion = $null
    if (Test-Path -LiteralPath $dest) {
        try {
            $currentText = & $dest --version 2>$null
            if ("$currentText" -match '(\d+\.\d+\.\d+)') { $currentVersion = $Matches[1] }
        } catch {
            $currentVersion = $null
        }
        $newCore = if ($Version -match '^(\d+\.\d+\.\d+)') { $Matches[1] } else { $null }
        if ($currentVersion -and $newCore -and ([version]$newCore -lt [version]$currentVersion)) {
            if (-not $Force) {
                Fail "qshelf $currentVersion is installed at $dest; refusing to downgrade to $newCore -- rerun with -Force (or QSHELF_FORCE=1) if that is intended"
            }
            Write-Host "install.ps1: downgrading $currentVersion -> $newCore (-Force)"
        }
    }
    # Stage beside the destination, prove the candidate runs and reports
    # the expected version, THEN replace. Copying straight over the
    # installed exe would destroy a working installation when the new
    # one cannot execute.
    $staged = Join-Path $InstallDir ('qshelf.exe.new-' + [guid]::NewGuid().ToString('N'))
    Copy-Item $exe.FullName $staged
    try {
        $installed = & $staged --version
        if ($LASTEXITCODE -ne 0) { Fail "staged qshelf.exe cannot execute (exit $LASTEXITCODE) — keeping the existing installation" }
        if ($installed -notlike "*$Version*") { Fail "staged binary reports '$installed', expected version $Version — keeping the existing installation" }
        if (Test-Path -LiteralPath $dest) {
            $label = if ($currentVersion) { $currentVersion } else { 'unknown' }
            $backup = Join-Path $InstallDir "qshelf.bak-$label.exe"
            if (Test-Path -LiteralPath $backup) {
                Write-Host "install.ps1: keeping the existing backup $backup"
            } else {
                Copy-Item -LiteralPath $dest -Destination $backup
                Write-Host "install.ps1: previous binary kept as $backup"
            }
        }
        Move-Item $staged $dest -Force
    } catch {
        Remove-Item $staged -Force -ErrorAction SilentlyContinue
        throw
    }
    Write-Host "install.ps1: installed $installed to $dest"

    if (-not $NoPath) {
        # The user PATH is read and written through the registry, NOT
        # through [Environment]::Get/SetEnvironmentVariable: those expand
        # %VARS% on the way out and write back REG_SZ, which would turn
        # every entry like %USERPROFILE%\bin into a hard-coded path and
        # drop the REG_EXPAND_SZ type for good.
        $envKey = [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey('Environment', $true)
        if (-not $envKey) { Fail 'cannot open HKCU\Environment to update the user PATH (rerun with -NoPath to skip)' }
        try {
            $userPath = $envKey.GetValue('Path', '', [Microsoft.Win32.RegistryValueOptions]::DoNotExpandEnvironmentNames)
            $kind = if ($envKey.GetValueNames() -contains 'Path') { $envKey.GetValueKind('Path') } else { [Microsoft.Win32.RegistryValueKind]::ExpandString }
            $present = @($userPath -split ';' | Where-Object { $_ } | ForEach-Object {
                [Environment]::ExpandEnvironmentVariables($_).TrimEnd('\')
            }) -contains $InstallDir.TrimEnd('\')
            if (-not $present) {
                $newPath = if ($userPath) { $userPath.TrimEnd(';') + ';' + $InstallDir } else { $InstallDir }
                $envKey.SetValue('Path', $newPath, $kind)
                # A raw registry write announces nothing; setting and
                # clearing a throwaway user variable makes Windows
                # broadcast WM_SETTINGCHANGE so new terminals see the PATH.
                [Environment]::SetEnvironmentVariable('QSHELF_INSTALL_REFRESH', '1', 'User')
                [Environment]::SetEnvironmentVariable('QSHELF_INSTALL_REFRESH', $null, 'User')
                Write-Host "install.ps1: added $InstallDir to your user PATH (open a new terminal to use it)"
            }
        } finally {
            $envKey.Close()
        }
    }
    Write-Host 'install.ps1: done. Try in a new terminal: qshelf status'
} finally {
    Remove-Item $tmp -Recurse -Force -ErrorAction SilentlyContinue
}
