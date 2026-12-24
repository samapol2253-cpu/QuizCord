# Makes RustCord's winget manifests for one release, from the templates beside
# this script ($version, $sha256 and $date in them are filled in):
#   make-manifests.ps1 -Version 0.4.48 -Sha256 <installer's SHA-256> -Date 2026-12-10 -Out <folder>
# .github/workflows/package-managers.yml runs it for every release and submits
# the folder to microsoft/winget-pkgs. `winget validate --manifest <folder>`
# checks it.
param(
    [Parameter(Mandatory)][ValidatePattern('^\d+\.\d+\.\d+$')][string]$Version,
    [Parameter(Mandatory)][ValidatePattern('^[0-9A-Fa-f]{64}$')][string]$Sha256,
    [Parameter(Mandatory)][ValidatePattern('^\d{4}-\d{2}-\d{2}$')][string]$Date,
    [Parameter(Mandatory)][string]$Out
)
$ErrorActionPreference = 'Stop'

New-Item -ItemType Directory -Force $Out | Out-Null
$utf8 = New-Object System.Text.UTF8Encoding $false
foreach ($template in Get-ChildItem $PSScriptRoot -Filter '*.yaml') {
    $text = [IO.File]::ReadAllText($template.FullName)
    $text = $text.Replace('$version', $Version).Replace('$sha256', $Sha256.ToUpperInvariant()).Replace('$date', $Date)
    [IO.File]::WriteAllText((Join-Path (Resolve-Path $Out) $template.Name), $text, $utf8)
}
