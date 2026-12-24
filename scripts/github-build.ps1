# For release.ps1 and release-mods.ps1: the files that GitHub built from a commit. Use:  . "$PSScriptRoot\github-build.ps1"
$repo = 'pyureee/rust-toolbox'

# The finished build of a commit on GitHub. Waits while it runs.
function Wait-GitHubBuild([string]$Workflow, [string]$Commit) {
    $until = (Get-Date).AddHours(3)
    $unknown = (Get-Date).AddMinutes(3)
    $told = $false
    while ($true) {
        $found = & gh api "repos/$repo/actions/runs?head_sha=$Commit&per_page=100"
        if ($LASTEXITCODE) { throw 'Reading the builds on GitHub failed.' }
        $builds = @(($found | Out-String | ConvertFrom-Json).workflow_runs | Where-Object { $_.path -like "$Workflow*" })
        $good = @($builds | Where-Object { $_.conclusion -eq 'success' })
        if ($good.Count) { return $good[0] }
        $running = @($builds | Where-Object { $_.status -ne 'completed' })
        if ($builds.Count -and !$running.Count) { throw "GitHub's build failed: $($builds[0].html_url)" }
        if (!$builds.Count -and (Get-Date) -gt $unknown) { throw "GitHub has no build of $Commit. Push it to main or beta first." }
        if ((Get-Date) -gt $until) { throw "GitHub's build takes too long: $($running[0].html_url)" }
        if ($running.Count -and !$told) { Write-Host "Waiting for GitHub's build: $($running[0].html_url)"; $told = $true }
        Start-Sleep -Seconds 20
    }
}

# Downloads what it built, and only goes on if every file has GitHub's word that it made it from this commit.
function Get-GitHubBuild([string]$Workflow, [string]$Commit, [string]$Name, [string]$OutputDirectory) {
    $build = Wait-GitHubBuild $Workflow $Commit
    & gh run download $build.id --repo $repo --name $Name --dir $OutputDirectory | Out-Null
    if ($LASTEXITCODE) { throw 'Getting the files that GitHub built failed.' }
    $files = @(Get-ChildItem -LiteralPath $OutputDirectory -Recurse -File)
    if (!$files.Count) { throw 'The build on GitHub has no files.' }
    foreach ($file in $files) {
        $null = & gh attestation verify $file.FullName --repo $repo --signer-workflow "$repo/$Workflow" --source-digest $Commit --deny-self-hosted-runners
        if ($LASTEXITCODE) { throw "$($file.Name) has no proof that GitHub built it from $Commit." }
    }
    Write-Host "GitHub built all $($files.Count) files from ${Commit}: $($build.html_url)"
    return $build
}

# For the text of a release, in words for everyone: who made the files and where to see it.
function Get-ProofText([string]$File, [string]$Commit) {
    # GitHub's page for these files, or all of them if its address can't be read.
    $page = "https://github.com/$repo/attestations"
    $sha256 = (Get-FileHash -LiteralPath $File -Algorithm SHA256).Hash.ToLower()
    $found = & gh api "repos/$repo/attestations/sha256:$sha256" --jq '.attestations[0].bundle_url'
    if (!$LASTEXITCODE -and "$found" -match '/(\d+)\.json') { $page += '/' + $Matches[1] }
    return "GitHub made these files from the public code, not someone's own PC. [GitHub's proof]($page) | [How to check it, step by step](https://github.com/$repo/blob/$Commit/docs/CHECK.md)"
}
