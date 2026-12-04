# Install the Bynk toolchain (bynk, bynk-lsp) from a GitHub Release,
# without needing Rust or cargo.
#
#   irm https://github.com/bynk-lang/bynk/releases/latest/download/install.ps1 | iex
#   irm https://github.com/bynk-lang/bynk/releases/download/vX.Y.Z/install.ps1 | iex
#
# The script attached to a release installs that release: the release workflow stamps its
# own tag into the copy it uploads (scripts/ci/stamp-install.sh), so the second URL installs
# vX.Y.Z (a placeholder for a release tag) and the first, which is the latest release's own
# copy, installs the latest. That holds for releases published with the stamp (#5024); an
# earlier release's attached script is unstamped and installs the latest whatever its URL, so
# to install an earlier release set BYNK_VERSION. This copy, in the repository, is unstamped
# and installs the latest release.
#
# Options (environment variables):
#   BYNK_VERSION      release tag to install (e.g. v0.16.0); overrides the release the
#                     script came from. Default: that release, or the latest if unstamped
#   BYNK_INSTALL_DIR  where to put the binaries; default: %LOCALAPPDATA%\Programs\bynk\bin
#   BYNK_NO_MODIFY_PATH  set to 1 to leave the user's PATH alone (any non-empty
#                        value counts, including 0)
#
# The archive is verified against the release's SHA256SUMS before anything is
# installed. The install directory is added to the user's PATH (unless
# BYNK_NO_MODIFY_PATH is set).
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
# Windows PowerShell 5.1 does not negotiate TLS 1.2 by default; GitHub needs it.
[Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12

# The release this copy installs by default. 'latest' here; the release workflow replaces this
# one line with the release's tag in the copy it attaches. Keep it on a line of its own.
$defaultVersion = 'latest'

$repo = 'bynk-lang/bynk'
$base = "https://github.com/$repo/releases"
$target = 'x86_64-pc-windows-msvc'
if (-not [Environment]::Is64BitOperatingSystem) {
    throw "No prebuilt Bynk binaries for 32-bit Windows; use 'cargo install bynk' instead."
}
if ($env:PROCESSOR_ARCHITECTURE -eq 'ARM64') {
    Write-Warning 'No native ARM64 build; installing the x64 binaries, which run under emulation.'
}

$dest = if ($env:BYNK_INSTALL_DIR) { $env:BYNK_INSTALL_DIR } else { Join-Path $env:LOCALAPPDATA 'Programs\bynk\bin' }

$tag = $env:BYNK_VERSION
if (-not $tag -and $defaultVersion -ne 'latest') { $tag = $defaultVersion }
if (-not $tag) {
    # /releases/latest redirects to /releases/tag/<tag>.
    $req = [System.Net.WebRequest]::Create("$base/latest")
    $req.AllowAutoRedirect = $false
    $res = $req.GetResponse()
    $loc = $res.Headers['Location']
    $res.Close()
    if ($loc -notmatch '/tag/') { throw 'Could not determine the latest release.' }
    $tag = ($loc -split '/')[-1]
}
if (-not $tag.StartsWith('v')) { $tag = "v$tag" }

$stage = "bynk-$tag-$target"
$tmp = Join-Path ([IO.Path]::GetTempPath()) ([IO.Path]::GetRandomFileName())
New-Item -ItemType Directory -Path $tmp | Out-Null
try {
    Write-Host "Installing Bynk $tag ($target) to $dest"
    Invoke-WebRequest "$base/download/$tag/$stage.zip" -OutFile (Join-Path $tmp "$stage.zip")
    Invoke-WebRequest "$base/download/$tag/SHA256SUMS" -OutFile (Join-Path $tmp 'SHA256SUMS')

    $line = Get-Content (Join-Path $tmp 'SHA256SUMS') | Where-Object { $_ -match "\s$([regex]::Escape("$stage.zip"))$" } | Select-Object -First 1
    if (-not $line) { throw "$stage.zip is not listed in SHA256SUMS." }
    $want = ($line -split '\s+')[0]
    $got = (Get-FileHash (Join-Path $tmp "$stage.zip") -Algorithm SHA256).Hash
    if ($want -ne $got) { throw "Checksum mismatch for $stage.zip (expected $want, got $got)." }

    Expand-Archive (Join-Path $tmp "$stage.zip") -DestinationPath $tmp
    New-Item -ItemType Directory -Path $dest -Force | Out-Null
    if (-not ((Test-Path (Join-Path $tmp "$stage\bynk-lsp.exe")) -or (Test-Path (Join-Path $tmp "$stage\bynkc-lsp.exe")))) { throw "The archive has no language server." }
    foreach ($bin in 'bynk', 'bynkc', 'bynk-lsp', 'bynkc-lsp') {
        $src = Join-Path $tmp "$stage\$bin.exe"
        # A release before the rename ships only bynkc-lsp, and a current one only
        # bynk-lsp (a pinned older release is still installable): either server
        # name may be absent, but not both.
        if (-not (Test-Path $src) -and $bin -eq 'bynkc') { continue }
        if (-not (Test-Path $src) -and $bin -like '*-lsp') {
            # An upgrade from the overlap release: its bynkc-lsp is skewed against
            # this release, so drop it rather than leave an editor starting it.
            $stale = Join-Path $dest 'bynkc-lsp.exe'
            if ($bin -eq 'bynkc-lsp' -and (Test-Path (Join-Path $tmp "$stage\bynk-lsp.exe")) -and (Test-Path $stale)) {
                Remove-Item $stale -Force
                Write-Host "Removed the stale $stale; point your editor at bynk-lsp."
            }
            continue
        }
        Copy-Item $src (Join-Path $dest "$bin.exe") -Force
    }
    # A release without bynkc, installed over one that shipped it: the leftover
    # would keep running the old compiler beside the new bynk. (A pinned older
    # release ships bynkc and gets it installed above.)
    $oldBynkc = Join-Path $dest 'bynkc.exe'
    if (-not (Test-Path (Join-Path $tmp "$stage\bynkc.exe")) -and (Test-Path $oldBynkc)) {
        Remove-Item $oldBynkc -Force
        Write-Host "Removed the old $oldBynkc; use bynk."
    }
} finally {
    Remove-Item $tmp -Recurse -Force -ErrorAction SilentlyContinue
}

# Read the raw registry value so %VAR% entries survive, and write it back as
# REG_EXPAND_SZ (what [Environment]::SetEnvironmentVariable would flatten).
$key = (Get-Item 'HKCU:\Environment')
$userPath = $key.GetValue('Path', '', 'DoNotExpandEnvironmentNames')
if ($env:BYNK_NO_MODIFY_PATH) {
    Write-Host "Skipped the PATH update (BYNK_NO_MODIFY_PATH is set); add $dest to your PATH yourself."
} elseif (($userPath -split ';') -notcontains $dest) {
    $newPath = if ($userPath) { "$userPath;$dest" } else { $dest }
    Set-ItemProperty -Path 'HKCU:\Environment' -Name Path -Value $newPath -Type ExpandString
    $env:Path = "$env:Path;$dest"
    Write-Host "Added $dest to your PATH (open a new terminal to pick it up)."
}
Write-Host "Installed bynk and bynk-lsp. Run 'bynk doctor' to check your setup."
