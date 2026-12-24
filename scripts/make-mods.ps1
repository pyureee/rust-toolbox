<#
Builds the downloaded mods (mods\*) and makes their signed list, mods.json.

  scripts\make-mods.ps1 -KeyFile <private signing key> -OutputDirectory <new folder> [-Published <mods.json>]

With -Published (the list on GitHub now), only versions that aren't on it are written.
Put the output in mod-packs\ of an install folder to try the mods without GitHub.
#>
param(
    [Parameter(Mandatory = $true)][string]$KeyFile,
    [Parameter(Mandatory = $true)][string]$OutputDirectory,
    [string]$Published,
    [switch]$Offline
)
$ErrorActionPreference = 'Stop'
$root = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
$output = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($OutputDirectory)
if (Test-Path -LiteralPath $output) { throw "Choose a new output folder: $output exists." }
$ids = @(Get-ChildItem -LiteralPath (Join-Path $root 'mods') -Directory | ForEach-Object Name)
# Cargo names can't have dots.
$crates = @{}
foreach ($id in $ids) { $crates[$id] = 'toolbox-mod-' + ($id -replace '[._]', '-') }
$options = @('--release', '--locked')
if ($Offline) { $options += '--offline' }
$stage = Join-Path ([IO.Path]::GetTempPath()) ('rust-toolbox-mods-' + [guid]::NewGuid())
Push-Location $root
try {
    # Each on its own, so that no mod changes what another one is built with.
    foreach ($id in $ids) {
        & cargo rustc -p $crates[$id] --lib --crate-type cdylib @options
        if ($LASTEXITCODE) { throw "Building $id failed." }
    }
    & cargo build -p toolbox-native --bin toolbox-native --features shinra-preview,compact-pr-records @options
    if ($LASTEXITCODE) { throw 'Building the tool failed.' }
    $null = New-Item -ItemType Directory -Path $stage
    foreach ($id in $ids) {
        Copy-Item -LiteralPath "target\release\$($crates[$id].Replace('-', '_')).dll" -Destination (Join-Path $stage "$id.dll")
    }
    $arguments = @('mod-list', '--from', $stage, '--key', $KeyFile, '--out', $output)
    if ($Published) { $arguments += '--published', $Published }
    # Loads every mod to read its version, so a file that Windows can't load stops here.
    & target\release\toolbox-native.exe @arguments
    if ($LASTEXITCODE) { throw 'Making the mod list failed.' }
} finally {
    Pop-Location
    Remove-Item -LiteralPath $stage -Recurse -Force -ErrorAction SilentlyContinue
}
