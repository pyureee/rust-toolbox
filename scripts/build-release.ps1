<#
Builds everything that people download for one version, except the signed update list.

  scripts\build-release.ps1 -ReleaseInputs <folder> -OutputDirectory <new folder>

-ReleaseInputs has the files that aren't in this repository (scripts\get-release-inputs.ps1 gets them).
The finished files are in <new folder>\files, and unpacked in <new folder>\portable.
GitHub runs this for the files that are published (.github\workflows\app.yml). It needs no key.
#>
param(
    [Parameter(Mandatory = $true)][string]$ReleaseInputs,
    [Parameter(Mandatory = $true)][string]$OutputDirectory,
    [string]$ModsFrom,
    [switch]$Offline
)
$ErrorActionPreference = 'Stop'
$root = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
$output = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($OutputDirectory)
if (Test-Path -LiteralPath $output) { throw "Choose a new output folder: $output exists." }
$version = [regex]::Match([IO.File]::ReadAllText((Join-Path $root 'Cargo.toml')), '(?ms)^\[workspace\.package\]\s*version\s*=\s*"([^"]+)"').Groups[1].Value
if (!$version) { throw 'No version in [workspace.package] of Cargo.toml.' }
$portable = Join-Path $output 'portable'
$files = Join-Path $output 'files'

& "$PSScriptRoot\build-native-release.ps1" -CompactPrRecords -Offline:$Offline
$assembleArgs = @{ SkipBuild = $true; ReleaseInputs = $ReleaseInputs; OutputDirectory = $portable }
if ($ModsFrom) { $assembleArgs.ModsFrom = $ModsFrom }
& "$PSScriptRoot\assemble-release.ps1" @assembleArgs
# Files that installed copies should get besides the programs, laid out like the install folder.
$extra = @{}
if (Test-Path -LiteralPath (Join-Path $root 'release\update-extra')) { $extra.ExtraFrom = Join-Path $root 'release\update-extra' }
& "$PSScriptRoot\make-update-package.ps1" -SkipBuild -OutputDirectory $files @extra
Move-Item -LiteralPath (Join-Path $output "rust-toolbox-$version-portable.zip") -Destination $files
& "$PSScriptRoot\make-installer.ps1" -SourceDirectory $portable -Version $version -OutputDirectory $files
