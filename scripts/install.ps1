#Requires -Version 5.1
<#
.SYNOPSIS
Install the latest cfp release into a per-user directory and add it to PATH.

.DESCRIPTION
Downloads cfp-windows-amd64.exe from GitHub Releases, verifies it against
SHA256SUMS, installs it to %LOCALAPPDATA%\Programs\cfp\cfp.exe by default,
and adds that directory to the user PATH.

.EXAMPLE
irm https://raw.githubusercontent.com/xinggaoya/cloudpipe/main/scripts/install.ps1 | iex

.EXAMPLE
.\install.ps1 -Version v0.3.3 -InstallDir "$HOME\bin\cfp"

.EXAMPLE
.\install.ps1 -Mirror https://gh-proxy.org/
#>
[CmdletBinding()]
param(
    [string]$Version = "latest",
    [string]$InstallDir = "",
    [string]$Mirror = "",
    [switch]$NoPathUpdate
)

$ErrorActionPreference = "Stop"
$ProgressPreference = "SilentlyContinue"

try {
    [Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12
} catch {
    # PowerShell 7 already negotiates TLS correctly.
}

$repo = "xinggaoya/cloudpipe"
$asset = "cfp-windows-amd64.exe"

$arch = if ($env:PROCESSOR_ARCHITEW6432) {
    $env:PROCESSOR_ARCHITEW6432
} else {
    $env:PROCESSOR_ARCHITECTURE
}
if ($arch -ine "AMD64") {
    throw "unsupported architecture: $arch (only cfp-windows-amd64.exe is published)"
}

if ($Version -ne "latest" -and $Version -notmatch '^v') {
    $Version = "v$Version"
}

if (-not $InstallDir) {
    $InstallDir = if ($env:CFP_INSTALL_DIR) {
        $env:CFP_INSTALL_DIR
    } else {
        Join-Path $env:LOCALAPPDATA "Programs\cfp"
    }
}

if (-not $Mirror) {
    $Mirror = $env:CFP_GITHUB_PROXY
}
if ($Mirror) {
    $Mirror = $Mirror.Trim().TrimEnd('/')
}

$releasePath = if ($Version -eq "latest") { "latest/download" } else { "download/$Version" }
$base = "https://github.com/$repo/releases/$releasePath"
$checksumUrl = "$base/SHA256SUMS"
$assetUrl = "$base/$asset"

$tmp = Join-Path ([IO.Path]::GetTempPath()) ("cfp-install-" + [Guid]::NewGuid().ToString("N"))
New-Item -ItemType Directory -Path $tmp -Force | Out-Null

try {
    $shaFile = Join-Path $tmp "SHA256SUMS"
    $assetFile = Join-Path $tmp $asset

    Write-Host "Fetching $asset ($Version)..."
    Invoke-WebRequest -UseBasicParsing -Uri $checksumUrl -OutFile $shaFile

    $sources = @()
    if ($Mirror) { $sources += "$Mirror/$assetUrl" }
    $sources += $assetUrl

    $downloaded = $false
    $lastError = $null
    foreach ($src in $sources) {
        try {
            Invoke-WebRequest -UseBasicParsing -Uri $src -OutFile $assetFile
            $downloaded = $true
            break
        } catch {
            $lastError = $_.Exception.Message
        }
    }
    if (-not $downloaded) {
        throw "cannot download $asset (last error: $lastError)"
    }

    $match = Select-String -Path $shaFile -Pattern ("\s" + [regex]::Escape($asset) + "$") |
        Select-Object -First 1
    if (-not $match) {
        throw "SHA256SUMS has no entry for $asset"
    }
    $expected = (($match.Line -split '\s+') | Where-Object { $_ })[0].ToLowerInvariant()
    $actual = (Get-FileHash -Algorithm SHA256 -Path $assetFile).Hash.ToLowerInvariant()
    if ($actual -ne $expected) {
        throw "checksum mismatch for $asset (expected $expected, got $actual)"
    }

    New-Item -ItemType Directory -Path $InstallDir -Force | Out-Null
    $InstallDir = (Resolve-Path -LiteralPath $InstallDir).Path
    $target = Join-Path $InstallDir "cfp.exe"
    $stage = Join-Path $InstallDir (".cfp.tmp.{0}.exe" -f $PID)

    Copy-Item -LiteralPath $assetFile -Destination $stage -Force
    try {
        Move-Item -LiteralPath $stage -Destination $target -Force
    } catch {
        Remove-Item -LiteralPath $stage -Force -ErrorAction SilentlyContinue
        throw "cannot replace $target (close any running cfp.exe and retry): $($_.Exception.Message)"
    }

    if (-not $NoPathUpdate) {
        $userPath = [Environment]::GetEnvironmentVariable("Path", "User")
        $entries = @()
        if ($userPath) {
            $entries = @($userPath -split ';' | Where-Object { $_ -ne '' })
        }
        $normalized = $InstallDir.TrimEnd('\')
        $present = $entries | Where-Object { $_.TrimEnd('\') -ieq $normalized }
        if (-not $present) {
            [Environment]::SetEnvironmentVariable("Path", ((@($entries) + $InstallDir) -join ';'), "User")
            Write-Host "Added $InstallDir to the user PATH. Restart your terminal to use cfp."
        } else {
            Write-Host "$InstallDir is already on the user PATH."
        }
        $env:Path = "$InstallDir;$env:Path"
    } else {
        Write-Host "Skipped PATH update (-NoPathUpdate). Add this directory to PATH: $InstallDir"
    }

    $installedVersion = & $target --version 2>$null
    if ($LASTEXITCODE -eq 0 -and $installedVersion) {
        Write-Host "Installed $installedVersion to $target"
    } else {
        Write-Host "Installed cfp to $target"
    }
} finally {
    Remove-Item -LiteralPath $tmp -Recurse -Force -ErrorAction SilentlyContinue
}
