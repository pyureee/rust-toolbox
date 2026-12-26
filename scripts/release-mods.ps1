<#
Publishes new versions of the downloaded mods (mods\*), without releasing the app.
Raise the version in mods\<mod>\Cargo.toml first; mods with the same version are left alone.

  scripts\release-mods.ps1            builds and checks on this PC, uploads nothing
  scripts\release-mods.ps1 -GitHub    checks the files that GitHub built from this commit, uploads nothing
  scripts\release-mods.ps1 -Publish   the same, then uploads them to the GitHub release "mods"

What people download is never built here: GitHub builds every pushed commit in public
(.github\workflows\mods.yml) and signs that. Only the list is signed here, so the key stays here.
That release is a pre-release, so app updates never see it. Files that the new list doesn't
name any more are deleted from it.
#>
param([switch]$Publish, [switch]$GitHub, [switch]$PruneOldKits, [string]$KeyFile, [switch]$Offline)
$ErrorActionPreference = 'Stop'
$tag = 'mods'
$workflow = '.github/workflows/mods.yml'
$root = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
. "$PSScriptRoot\github-build.ps1"
if (!$KeyFile) { $KeyFile = git -C $root config --local --get toolbox.signingKey }
if (!$KeyFile -or !(Test-Path -LiteralPath $KeyFile -PathType Leaf)) { throw 'Set toolbox.signingKey or pass -KeyFile.' }
$run = Join-Path $root ('dist\mods-' + [guid]::NewGuid().ToString('N').Substring(0, 8))

$arguments = @{ KeyFile = $KeyFile; OutputDirectory = (Join-Path $run 'new'); Offline = $Offline; PruneOldKits = $PruneOldKits }
if ($Publish -or $GitHub) {
    # The tool that signs has to be the same version as the mods.
    if (git -C $root status --porcelain -- mods crates native tcc meter Cargo.toml Cargo.lock rust-toolchain.toml .cargo .github) { throw 'Commit the changes first.' }
    $commit = git -C $root rev-parse HEAD
    $null = New-Item -ItemType Directory -Path $run
    $built = Join-Path $run 'built'
    # Checks where they are from before any of them is loaded or signed.
    $build = Get-GitHubBuild $workflow $commit 'mods' $built
    $arguments.From = $built
} else {
    $null = New-Item -ItemType Directory -Path $run
}

# What is published now. Only a release that doesn't exist counts as nothing.
$known = @(& gh api "repos/$repo/releases" --paginate --jq '.[].tag_name')
if ($LASTEXITCODE) { throw 'Reading the GitHub releases failed.' }
$exists = $known -contains $tag
if ($exists) {
    & gh release download $tag --repo $repo --pattern mods.json --dir $run
    if ($LASTEXITCODE) { throw 'Reading the published mod list failed.' }
    $arguments.Published = Join-Path $run 'mods.json'
}
& "$PSScriptRoot\make-mods.ps1" @arguments
$files = @(Get-ChildItem -LiteralPath (Join-Path $run 'new') -Filter *.dll | ForEach-Object FullName)
if (!$files.Count -and !$PruneOldKits) { Write-Host 'No mod has a new version. Nothing to publish.'; return }
if ($files.Count) { Write-Host "New: $(($files | Split-Path -Leaf) -join ', ')" }
if (!$Publish) { Write-Host "Checks passed. No upload. $run"; return }

$notes = @"
These are the mods that Rust Toolbox downloads by itself. You don't have to download anything here: open the app and go to **Get Mods**.

$(Get-ProofText (Get-ChildItem -LiteralPath $built -Filter *.dll | Select-Object -First 1).FullName $commit)
"@
$notesFile = Join-Path $run 'notes.md'
[IO.File]::WriteAllText($notesFile, $notes)
if (!$exists) {
    & gh release create $tag --repo $repo --target $commit --prerelease --latest=false --title 'Mod downloads' --notes-file $notesFile
    if ($LASTEXITCODE) { throw 'Creating the release for mods failed.' }
}
# The list goes last: it must never name a file that isn't there yet. A file that is there already
# isn't on the list, so it is from an upload that stopped halfway.
if ($files.Count) {
    & gh release upload $tag @files --repo $repo --clobber
    if ($LASTEXITCODE) { throw 'Uploading the mods failed. The list was not changed. Run this again.' }
}
& gh release upload $tag (Join-Path $run 'new\mods.json') --repo $repo --clobber
if ($LASTEXITCODE) { throw 'Uploading the mod list failed. Run this again.' }
# Apps only download what the list names, so the page needn't show two versions of a mod.
$list = (Get-Content -LiteralPath (Join-Path $run 'new\mods.json') -Raw | ConvertFrom-Json).list | ConvertFrom-Json
$named = @($list.mods | ForEach-Object { "$($_.id)-$($_.version)-$($_.kit).dll" })
$there = @(& gh release view $tag --repo $repo --json assets --jq '.assets[].name')
if ($LASTEXITCODE -or @($named | Where-Object { $there -notcontains $_ }).Count) { throw 'The mods are published, but not every file is there. Look at the release.' }
foreach ($old in $there | Where-Object { $_ -like '*.dll' -and $named -notcontains $_ }) {
    & gh release delete-asset $tag $old --repo $repo --yes
    if ($LASTEXITCODE) { throw "The mods are published, but the old file $old is still there." }
}
& gh release edit $tag --repo $repo --notes-file $notesFile
if ($LASTEXITCODE) { throw 'The mods are published, but the text of the release was not changed.' }
Write-Host "Published: https://github.com/$repo/releases/tag/$tag"
