<#
Publishes new versions of the downloaded mods (mods\*), without releasing the app.
Raise the version in mods\<mod>\Cargo.toml first; mods with the same version are left alone.

  scripts\release-mods.ps1            builds and checks, uploads nothing
  scripts\release-mods.ps1 -Publish   uploads to the GitHub release "mods"

That release is a pre-release, so app updates never see it. Files of earlier versions stay.
#>
param([switch]$Publish, [string]$KeyFile, [switch]$Offline)
$ErrorActionPreference = 'Stop'
$repo = 'pyureee/rust-toolbox'
$tag = 'mods'
$root = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
if (!$KeyFile) { $KeyFile = git -C $root config --local --get toolbox.signingKey }
if (!$KeyFile -or !(Test-Path -LiteralPath $KeyFile -PathType Leaf)) { throw 'Set toolbox.signingKey or pass -KeyFile.' }
$run = Join-Path $root ('dist\mods-' + [guid]::NewGuid().ToString('N').Substring(0, 8))
$null = New-Item -ItemType Directory -Path $run

# What is published now. Only a release that doesn't exist counts as nothing.
$known = @(& gh api "repos/$repo/releases" --paginate --jq '.[].tag_name')
if ($LASTEXITCODE) { throw 'Reading the GitHub releases failed.' }
$exists = $known -contains $tag
$arguments = @{ KeyFile = $KeyFile; OutputDirectory = (Join-Path $run 'new'); Offline = $Offline }
if ($exists) {
    & gh release download $tag --repo $repo --pattern mods.json --dir $run
    if ($LASTEXITCODE) { throw 'Reading the published mod list failed.' }
    $arguments.Published = Join-Path $run 'mods.json'
}
& "$PSScriptRoot\make-mods.ps1" @arguments
$files = @(Get-ChildItem -LiteralPath (Join-Path $run 'new') -Filter *.dll | ForEach-Object FullName)
if (!$files.Count) { Write-Host 'No mod has a new version. Nothing to publish.'; return }
Write-Host "New: $(($files | Split-Path -Leaf) -join ', ')"
if (!$Publish) { Write-Host "Local checks passed. No upload. $run"; return }

if (git -C $root status --porcelain -- mods crates/toolbox-plugin) { throw 'Commit the mods first.' }
$commit = git -C $root rev-parse HEAD
if (!$exists) {
    if (!(git -C $root branch -r --contains $commit)) { throw 'Push this commit first.' }
    & gh release create $tag --repo $repo --target $commit --prerelease --latest=false --title 'Mod downloads' --notes 'The mods that Rust Toolbox downloads. Get them in the app, on the Get Mods page.'
    if ($LASTEXITCODE) { throw 'Creating the release for mods failed.' }
}
# The list goes last: it must never name a file that isn't there yet.
& gh release upload $tag @files --repo $repo
if ($LASTEXITCODE) { throw 'Uploading the mods failed. The list was not changed.' }
& gh release upload $tag (Join-Path $run 'new\mods.json') --repo $repo --clobber
if ($LASTEXITCODE) { throw 'Uploading the mod list failed. Run this again.' }
Write-Host "Published: https://github.com/$repo/releases/tag/$tag"
