# Local by default. Only -Publish commits, pushes the branch and publishes on GitHub.
# Versions like 0.4.0-beta.1 are released from the beta branch as a GitHub pre-release:
# normal versions are never offered those. Everything else is released from main.
#
# With -Publish, people never get what was built on this PC: GitHub builds the pushed commit in
# public (.github\workflows\app.yml) and signs that. Here the update list is signed, with a key
# that must never be on GitHub.
[CmdletBinding()]
param(
    [switch]$Publish,
    [switch]$Test,
    [switch]$Offline,
    [string]$KeyFile,
    [string]$ReleaseInputs,
    [string]$ModsFrom,
    [string]$NotesFile
)

$ErrorActionPreference = 'Stop'
$root = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
. "$PSScriptRoot\github-build.ps1"
function Invoke-GitChecked {
    & git @args
    if ($LASTEXITCODE) { throw "Git failed during $($args[0])." }
}
function Invoke-GitHubChecked {
    & gh @args
    if ($LASTEXITCODE) { throw "GitHub CLI failed during $($args[0]) $($args[1])." }
}
function Assert-ReleaseTree {
    $unknown = @(Invoke-GitChecked ls-files --others --exclude-standard)
    if ($unknown.Count) { throw "Review and git add new files first, or ignore them: $($unknown -join ', ')" }
    $changed = @(Invoke-GitChecked diff --cached --name-only --diff-filter=ACMR)
    if ($changed -match '(^|/)(\.env($|\.)|.*\.(key|pem|pfx|p12)$)') { throw 'Refusing to publish potential credentials.' }
    if ((Invoke-GitChecked branch --show-current) -ne $branch -or (Invoke-GitChecked rev-parse HEAD) -ne $head) {
        throw "Releasing v$version requires the $branch branch and an unchanged HEAD."
    }
    $pushUrls = @(Invoke-GitChecked remote get-url --push --all origin)
    if ($pushUrls.Count -ne 1 -or $pushUrls[0] -notmatch '^(https://github\.com/|git@github\.com:)pyureee/rust-toolbox(\.git)?$') {
        throw 'Unexpected origin push URL.'
    }
}
Push-Location $root
try {
    if (!$KeyFile) { $KeyFile = git config --local --get toolbox.signingKey }
    if (!$ReleaseInputs) { $ReleaseInputs = git config --local --get toolbox.releaseInputs }
    if (!$KeyFile -or !(Test-Path -LiteralPath $KeyFile -PathType Leaf)) { throw 'Set toolbox.signingKey or pass -KeyFile.' }
    $KeyFile = (Resolve-Path -LiteralPath $KeyFile).Path
    if ($KeyFile.StartsWith($root + '\', [StringComparison]::OrdinalIgnoreCase)) { throw 'Keep the signing key outside the repository.' }
    if (!$ReleaseInputs -or !(Test-Path -LiteralPath $ReleaseInputs -PathType Container)) { throw 'Set toolbox.releaseInputs or pass -ReleaseInputs.' }
    if ($NotesFile -and !(Test-Path -LiteralPath $NotesFile -PathType Leaf)) { throw 'Missing release notes file.' }
    if ($env:CARGO_TARGET_DIR -or $env:CARGO_BUILD_TARGET) { throw 'Release requires the default target directory and host target.' }
    $manifest = Join-Path $root 'Cargo.toml'
    $toml = [IO.File]::ReadAllText($manifest)
    $match = [regex]::Match($toml, '(?ms)^\[workspace\.package\]\s*version\s*=\s*"(?<version>\d+\.\d+\.\d+(-beta\.\d+)?)"')
    if (!$match.Success) { throw 'Expected workspace.package version X.Y.Z or X.Y.Z-beta.N.' }
    $version = $match.Groups['version'].Value
    $beta = $version -match '-beta\.'
    $branch = if ($beta) { 'beta' } else { 'main' }
    $cargoOptions = @()
    if ($Offline) { $cargoOptions += '--offline' }
    if ($Publish) {
        $head = Invoke-GitChecked rev-parse HEAD
        Invoke-GitChecked add scripts/release.ps1 .cargo/config.toml
        Assert-ReleaseTree
        $latest = Invoke-GitHubChecked release view --repo $repo --json tagName --jq .tagName
        if ($latest -notmatch '^v(\d+\.\d+\.\d+)$') { throw 'Expected a stable vX.Y.Z GitHub release.' }
        $previous = [version]$Matches[1]
        $core = [version]($version -replace '-.*$')
        if ($core -lt $previous) { throw "Workspace version is behind $latest." }
        if ($core -eq $previous) {
            if ($beta) { throw "$latest is out already, so $version would be older." }
            $version = '{0}.{1}.{2}' -f $previous.Major,$previous.Minor,($previous.Build + 1)
        }
        $tag = "v$version"
        if (Invoke-GitChecked ls-remote origin "refs/tags/$tag") { throw "$tag already exists. Inspect the existing tag before retrying." }
        $remote = Invoke-GitChecked ls-remote origin "refs/heads/$branch"
        # Only the first beta may have no branch on GitHub yet.
        if ($remote) { Invoke-GitChecked merge-base --is-ancestor ($remote -split '\s+')[0] HEAD }
        elseif (!$beta) { throw 'Missing main on GitHub.' }
        $v = $match.Groups['version']
        if ($v.Value -ne $version) {
            [IO.File]::WriteAllText($manifest, $toml.Remove($v.Index,$v.Length).Insert($v.Index,$version), [Text.UTF8Encoding]::new($false))
        }
        # Refresh workspace version entries without updating dependencies.
        & cargo metadata --offline --format-version 1 --filter-platform x86_64-pc-windows-msvc | Out-Null
        if ($LASTEXITCODE) { throw 'Could not refresh Cargo.lock. Resolve dependencies first.' }
        Invoke-GitChecked add -u
        Assert-ReleaseTree
        $tree = Invoke-GitChecked write-tree
    }
    $run = Join-Path $root ("dist\build-$version-" + [guid]::NewGuid().ToString('N').Substring(0,8))
    $files = Join-Path $run 'files'
    $signed = Join-Path $run 'signed'
    $tool = Join-Path $root 'target\release\toolbox-native.exe'
    Write-Host "Preparing v$version in $run"
    if ($Test -or $Publish) {
        if (!$env:GPUI_FXC_PATH) {
            $sdk = Join-Path ${env:ProgramFiles(x86)} 'Windows Kits\10\bin'
            $env:GPUI_FXC_PATH = (Get-ChildItem "$sdk\*\x64\fxc.exe" | Sort-Object FullName | Select-Object -Last 1).FullName
        }
        & cargo test --workspace --features shinra-preview,compact-pr-records --locked @cargoOptions
        if ($LASTEXITCODE) { throw 'Workspace tests failed.' }
    }
    if ($Publish) {
        # Only the tool that checks and signs.
        & cargo build --release -p toolbox-native --bin toolbox-native --locked @cargoOptions
        if ($LASTEXITCODE) { throw 'Building the release tool failed.' }
        # People who update need the mods they have on. Those are published separately.
        & $tool mod-list --published-check
        if ($LASTEXITCODE) { throw 'Publish the mods first: scripts\release-mods.ps1 -Publish' }
        & $tool mod-packs --check (Join-Path $ReleaseInputs 'mod-packs') | Out-Null
        if ($LASTEXITCODE) { throw 'The mod packs do not match release\mod-packs.json. Run scripts\make-mod-packs.ps1.' }
        Assert-ReleaseTree
        Invoke-GitChecked diff --exit-code --quiet
        if ((Invoke-GitChecked write-tree) -ne $tree) { throw 'Staged source changed during the tests.' }
        if ((Invoke-GitChecked rev-parse 'HEAD^{tree}') -ne $tree) {
            Invoke-GitChecked commit -m "Release Rust Toolbox $tag"
        }
        $commit = Invoke-GitChecked rev-parse HEAD
        if ((Invoke-GitChecked rev-parse 'HEAD^{tree}') -ne $tree) { throw 'Committed tree differs from the tested one.' }
        Invoke-GitChecked push origin "${commit}:refs/heads/$branch"
        $null = New-Item -ItemType Directory -Path $run
        $null = Get-GitHubBuild '.github/workflows/app.yml' $commit 'app' $files
    } else {
        $buildArgs = @{ ReleaseInputs = $ReleaseInputs; OutputDirectory = $run; Offline = $Offline }
        if ($ModsFrom) { $buildArgs.ModsFrom = $ModsFrom }
        & "$PSScriptRoot\build-release.ps1" @buildArgs
    }
    $archive = Join-Path $files 'rust-toolbox-update.zip'
    & $tool update-sign --archive $archive --version $version --key $KeyFile --out $signed
    if ($LASTEXITCODE) { throw 'Signing the update failed.' }
    $assets = @(
        (Join-Path $files "rust-toolbox-$version-portable.zip")
        $archive
        (Join-Path $signed 'rust-toolbox-update.json')
        (Join-Path $signed 'rust-toolbox-update.json.sig')
        (Join-Path $files "RustToolbox-Setup-$version.exe")
    )
    # The files that Get Mods downloads.
    $packs = Get-Content -Raw -LiteralPath (Join-Path $root 'release\mod-packs.json') | ConvertFrom-Json
    foreach ($pack in $packs) { $assets += Join-Path $ReleaseInputs "mod-packs\$($pack.archive)" }
    foreach ($path in $assets) {
        if ((Get-Item -LiteralPath $path).Length -le 0) { throw "Empty release asset $path" }
    }
    $info = Get-Content -Raw -LiteralPath $assets[2] | ConvertFrom-Json
    if ($info.version -ne $version -or (Get-FileHash -LiteralPath $archive).Hash -ne $info.archive.sha256) {
        throw 'Signed update version or archive hash mismatch.'
    }
    Add-Type -AssemblyName System.IO.Compression.FileSystem
    $zip = [IO.Compression.ZipFile]::OpenRead($assets[0])
    try {
        foreach ($relative in 'Rust Toolbox.exe','bin/electron.exe') {
            $entry = @($info.files | Where-Object path -eq $relative)
            $same = @($zip.Entries | Where-Object { $_.FullName.Replace('\', '/') -eq $relative })
            if ($entry.Count -ne 1 -or $same.Count -ne 1) { throw "Missing $relative." }
            $stream = $same[0].Open()
            try { $hash = (Get-FileHash -InputStream $stream).Hash } finally { $stream.Dispose() }
            if ($hash -ne $entry[0].sha256) { throw "Portable and update binaries differ for $relative." }
        }
    } finally { $zip.Dispose() }
    if (!$Publish) { Write-Host "Local checks passed. No upload. $run"; return }
    if ((Invoke-GitHubChecked release view --repo $repo --json tagName --jq .tagName) -ne $latest) { throw 'Latest release changed during build.' }
    Invoke-GitChecked push origin "${commit}:refs/tags/$tag"
    # The app shows people the text up to "Downloads".
    $text = @"
$(if ($NotesFile) { [IO.File]::ReadAllText((Resolve-Path -LiteralPath $NotesFile).ProviderPath).Trim() })

### Downloads

**Not sure which one?** Take ``RustToolbox-Setup-$version.exe``. The portable zip is the same without installing. Toolbox gets the other files by itself.

$(Get-ProofText $assets[4] $commit)
"@
    $textFile = Join-Path $run 'notes.md'
    [IO.File]::WriteAllText($textFile, $text.Trim())
    $notes = @('--notes-file',$textFile)
    if (!$NotesFile) { $notes += '--generate-notes' }
    # A pre-release never becomes "latest", which is the only one that normal versions look at.
    $kind = @()
    if ($beta) { $kind = @('--prerelease','--latest=false') }
    Invoke-GitHubChecked release create $tag --repo $repo --verify-tag --title "Rust Toolbox $tag" @kind @notes @assets
    $published = Invoke-GitHubChecked release view $tag --repo $repo --json 'url,assets,isDraft,isPrerelease' | ConvertFrom-Json
    if ($published.isDraft -or $published.isPrerelease -ne $beta) { throw 'Check the GitHub release state.' }
    foreach ($path in $assets) {
        $item = Get-Item -LiteralPath $path
        $uploaded = @($published.assets | Where-Object { $_.name -eq $item.Name -and $_.size -eq $item.Length })
        if ($uploaded.Count -ne 1) { throw "Check GitHub asset $($item.Name)." }
    }
    Write-Host "Published $($published.url)"
} finally { Pop-Location }
