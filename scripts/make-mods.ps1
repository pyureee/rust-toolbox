<#
Makes the signed list of the downloaded mods, mods.json, and gives their files the names in it.

  scripts\make-mods.ps1 -KeyFile <private signing key> -OutputDirectory <new folder> [-From <folder>] [-Published <mods.json>]

Builds the mods (mods\*), or takes the ones in -From: <mod>.dll files made by build-mods.ps1.
With -Published (the list on GitHub now), only versions that aren't on it are written.
Put the output in mod-packs\ of an install folder to try the mods without GitHub.
#>
param(
    [Parameter(Mandatory = $true)][string]$KeyFile,
    [Parameter(Mandatory = $true)][string]$OutputDirectory,
    [string]$From,
    [string]$Published,
    [switch]$PruneOldKits,
    [switch]$Offline
)
$ErrorActionPreference = 'Stop'
$root = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
$output = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($OutputDirectory)
if (Test-Path -LiteralPath $output) { throw "Choose a new output folder: $output exists." }
if ($From) { $From = (Resolve-Path -LiteralPath $From).Path }
$options = @('--release', '--locked')
if ($Offline) { $options += '--offline' }
$stage = Join-Path ([IO.Path]::GetTempPath()) ('rust-toolbox-mods-' + [guid]::NewGuid())
Push-Location $root
try {
    if (!$From) {
        & "$PSScriptRoot\build-mods.ps1" -OutputDirectory $stage -Offline:$Offline
        $From = $stage
    }
    & cargo build -p toolbox-native --bin toolbox-native --features shinra-preview,compact-pr-records @options
    if ($LASTEXITCODE) { throw 'Building the tool failed.' }
    $arguments = @('mod-list', '--from', $From, '--key', $KeyFile, '--out', $output)
    if ($Published) { $arguments += '--published', $Published }
    if ($PruneOldKits) { $arguments += '--prune-old-kits' }
    # Loads every mod to read its version, so a file that Windows can't load stops here.
    & target\release\toolbox-native.exe @arguments
    if ($LASTEXITCODE) { throw 'Making the mod list failed.' }
} finally {
    Pop-Location
    Remove-Item -LiteralPath $stage -Recurse -Force -ErrorAction SilentlyContinue
}
