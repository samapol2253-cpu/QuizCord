# Signs a draft release's Linux and macOS downloads for the auto-updater.
#
#   powershell -ExecutionPolicy Bypass -File sign-release-downloads.ps1 <version>
#
# An installed RustCord only installs a download that carries a signature made
# with RustCord's update key (apps/rustcord/src/updater.rs). build-installer.cmd
# signs the Windows installer where it's built. The Linux .tar.gz and the macOS
# .dmg are built by GitHub Actions when the version's tag is pushed and attached
# to the draft release, so they're signed afterwards, here, where the key is:
# this downloads them from the draft, checks them against the checksums the
# build published, signs them with rustcord-sign and attaches the .sig files.
# Run it before publishing the release: a published release can't take files.

param([Parameter(Mandatory = $true)][string]$Version)
$ErrorActionPreference = 'Stop'
$repo = 'VRonGitHub/RustCord'
$tag = "v$Version"
$sign = Join-Path $PSScriptRoot 'target\release\rustcord-sign.exe'
if (-not (Test-Path $sign)) { throw "rustcord-sign isn't built: run build-installer.cmd first." }

$isDraft = gh release view $tag -R $repo --json isDraft --jq .isDraft
if ($LASTEXITCODE -ne 0) { throw "There's no release $tag." }
if ($isDraft -ne 'true') { throw "$tag is already published, so it can't take files any more." }

$out = Join-Path $PSScriptRoot "dist\$tag-downloads"
New-Item -ItemType Directory -Force $out | Out-Null
$files = "RustCord-$Version-linux-x86_64.tar.gz", "RustCord-$Version-macos-universal.dmg"
foreach ($file in $files) {
    gh release download $tag -R $repo -D $out --clobber -p $file -p "$file.sha256"
    if ($LASTEXITCODE -ne 0) { throw "$file isn't on the draft yet: wait for the Linux and macOS builds." }
    $path = Join-Path $out $file
    $expected = ((Get-Content (Join-Path $out "$file.sha256") -Raw) -split '\s+')[0].ToLowerInvariant()
    $actual = (Get-FileHash $path -Algorithm SHA256).Hash.ToLowerInvariant()
    if ($expected -ne $actual) { throw "$file doesn't match its published checksum." }
    & $sign sign $path $Version
    if ($LASTEXITCODE -ne 0) { throw "rustcord-sign couldn't sign $file." }
    gh release upload $tag -R $repo "$path.sig" --clobber
    if ($LASTEXITCODE -ne 0) { throw "Couldn't attach $file.sig." }
    Write-Host "Signed and attached $file.sig"
}
