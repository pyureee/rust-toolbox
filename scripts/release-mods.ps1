<#
Publishes new versions of the downloaded mods (mods\*), without releasing the app.
Raise the version in mods\<mod>\Cargo.toml first; mods with the same version are left alone.

  scripts\release-mods.ps1            builds and checks on this PC, uploads nothing
  scripts\release-mods.ps1 -GitHub    checks the files that GitHub built from this commit, uploads nothing
  scripts\release-mods.ps1 -Publish   the same, then uploads them to the GitHub release "mods"

What people download is never built here: GitHub builds every pushed commit in public
(.github\workflows\mods.yml) and signs that. Only the list is signed here, so the key stays here.
That release is a pre-release, so app updates never see it. Files of earlier versions stay.
#>
param([switch]$Publish, [switch]$GitHub, [string]$KeyFile, [switch]$Offline)
$ErrorActionPreference = 'Stop'
$repo = 'pyureee/rust-toolbox'
$tag = 'mods'
$workflow = '.github/workflows/mods.yml'
$root = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
if (!$KeyFile) { $KeyFile = git -C $root config --local --get toolbox.signingKey }
if (!$KeyFile -or !(Test-Path -LiteralPath $KeyFile -PathType Leaf)) { throw 'Set toolbox.signingKey or pass -KeyFile.' }
$run = Join-Path $root ('dist\mods-' + [guid]::NewGuid().ToString('N').Substring(0, 8))

# The finished build of a commit on GitHub. Waits while it runs.
function Wait-GitHubBuild([string]$commit) {
    $until = (Get-Date).AddHours(3)
    $unknown = (Get-Date).AddMinutes(3)
    $told = $false
    while ($true) {
        $found = & gh api "repos/$repo/actions/runs?head_sha=$commit&per_page=100"
        if ($LASTEXITCODE) { throw 'Reading the builds on GitHub failed.' }
        $builds = @(($found | Out-String | ConvertFrom-Json).workflow_runs | Where-Object { $_.path -like "$workflow*" })
        $good = @($builds | Where-Object { $_.conclusion -eq 'success' })
        if ($good.Count) { return $good[0] }
        $running = @($builds | Where-Object { $_.status -ne 'completed' })
        if ($builds.Count -and !$running.Count) { throw "GitHub couldn't build the mods: $($builds[0].html_url)" }
        if (!$builds.Count -and (Get-Date) -gt $unknown) { throw "GitHub has no build of $commit. Push it to main or beta first." }
        if ((Get-Date) -gt $until) { throw "GitHub's build takes too long: $($running[0].html_url)" }
        if ($running.Count -and !$told) { Write-Host "Waiting for GitHub to build the mods: $($running[0].html_url)"; $told = $true }
        Start-Sleep -Seconds 20
    }
}

$arguments = @{ KeyFile = $KeyFile; OutputDirectory = (Join-Path $run 'new'); Offline = $Offline }
if ($Publish -or $GitHub) {
    # The tool that signs has to be the same version as the mods.
    if (git -C $root status --porcelain -- mods crates native tcc meter Cargo.toml Cargo.lock rust-toolchain.toml .cargo .github) { throw 'Commit the changes first.' }
    $commit = git -C $root rev-parse HEAD
    $build = Wait-GitHubBuild $commit
    $null = New-Item -ItemType Directory -Path $run
    $built = Join-Path $run 'built'
    & gh run download $build.id --repo $repo --name mods --dir $built
    if ($LASTEXITCODE) { throw 'Getting the files that GitHub built failed.' }
    # Before any of them is loaded or signed: GitHub's word that it made them from this commit.
    $files = @(Get-ChildItem -LiteralPath $built -Filter *.dll)
    foreach ($file in $files) {
        $null = & gh attestation verify $file.FullName --repo $repo --signer-workflow "$repo/$workflow" --source-digest $commit --deny-self-hosted-runners
        if ($LASTEXITCODE) { throw "$($file.Name) has no proof that GitHub built it from $commit." }
    }
    Write-Host "GitHub built all $($files.Count) files from ${commit}: $($build.html_url)"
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
if (!$files.Count) { Write-Host 'No mod has a new version. Nothing to publish.'; return }
Write-Host "New: $(($files | Split-Path -Leaf) -join ', ')"
if (!$Publish) { Write-Host "Checks passed. No upload. $run"; return }

$notes = @"
The mods that Rust Toolbox downloads. Get them in the app, on the Get Mods page.

From version 1.0.1 on, GitHub builds these files from the code in this repository, not the author's PC. [How to check a file yourself](https://github.com/$repo/blob/$commit/mods/README.md)

Newest build: $($build.html_url)
"@
$notesFile = Join-Path $run 'notes.md'
[IO.File]::WriteAllText($notesFile, $notes)
if (!$exists) {
    & gh release create $tag --repo $repo --target $commit --prerelease --latest=false --title 'Mod downloads' --notes-file $notesFile
    if ($LASTEXITCODE) { throw 'Creating the release for mods failed.' }
}
# The list goes last: it must never name a file that isn't there yet. A file that is there already
# isn't on the list, so it is from an upload that stopped halfway.
& gh release upload $tag @files --repo $repo --clobber
if ($LASTEXITCODE) { throw 'Uploading the mods failed. The list was not changed. Run this again.' }
& gh release upload $tag (Join-Path $run 'new\mods.json') --repo $repo --clobber
if ($LASTEXITCODE) { throw 'Uploading the mod list failed. Run this again.' }
& gh release edit $tag --repo $repo --notes-file $notesFile
if ($LASTEXITCODE) { throw 'The mods are published, but the text of the release was not changed.' }
Write-Host "Published: https://github.com/$repo/releases/tag/$tag"
