<#
Gets the files of a release that aren't in this repository: the mod packs listed in
release\mod-packs.json, the starter plugins from the "mods" release (ping-remover-legacy),
and the DLL named in release\defaults\game-client.json. They come from the releases that are
public already, and only the exact files that this code names are accepted.

  scripts\get-release-inputs.ps1 -OutputDirectory <new folder>

Needs GitHub CLI (gh), signed in. A pack or starter mod that changed has to be on GitHub first: see docs\RELEASING.md.
#>
param([Parameter(Mandatory = $true)][string]$OutputDirectory)
$ErrorActionPreference = 'Stop'
$repo = 'pyureee/rust-toolbox'
$root = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
$output = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($OutputDirectory)
if (Test-Path -LiteralPath $output) { throw "Choose a new output folder: $output exists." }
$packs = Join-Path $output 'mod-packs'
$null = New-Item -ItemType Directory -Path $packs

# The newest release comes first.
$assets = @(& gh api "repos/$repo/releases?per_page=100" --jq '.[] | select(.draft | not) | .tag_name as $tag | .assets[] | [$tag, .name, .digest] | @tsv' | ForEach-Object {
    $tag, $name, $digest = $_ -split "`t"
    [pscustomobject]@{ Tag = $tag; Name = $name; Digest = $digest }
})
if ($LASTEXITCODE) { throw 'Reading the GitHub releases failed.' }
function Get-Asset($asset, [string]$folder) {
    & gh release download $asset.Tag --repo $repo --pattern $asset.Name --dir $folder
    if ($LASTEXITCODE) { throw "Downloading $($asset.Name) from $($asset.Tag) failed." }
    return Join-Path $folder $asset.Name
}
function Test-Sha256([string]$path, [string]$sha256) { (Get-FileHash -LiteralPath $path -Algorithm SHA256).Hash -eq $sha256 }

foreach ($pack in Get-Content -Raw -LiteralPath (Join-Path $root 'release\mod-packs.json') | ConvertFrom-Json | ForEach-Object { $_ }) {
    $asset = $assets | Where-Object { $_.Name -eq $pack.archive -and $_.Digest -eq "sha256:$($pack.sha256)" } | Select-Object -First 1
    if (!$asset) { throw "This $($pack.archive) isn't on GitHub yet. See docs\RELEASING.md." }
    if (!(Test-Sha256 (Get-Asset $asset $packs) $pack.sha256)) { throw "$($pack.archive) from $($asset.Tag) isn't the right file." }
    Write-Host "$($pack.archive) from $($asset.Tag)"
}

$plugins = Join-Path $output 'plugins'
$null = New-Item -ItemType Directory -Path $plugins
& gh release download mods --repo $repo --pattern mods.json --dir $plugins
if ($LASTEXITCODE) { throw "Downloading mods.json from the 'mods' release failed. Publish mods first: scripts\release-mods.ps1 -Publish" }
$modList = ((Get-Content -Raw -LiteralPath (Join-Path $plugins 'mods.json') | ConvertFrom-Json).list | ConvertFrom-Json)
foreach ($starterId in @('ping-remover-legacy')) {
    $entries = @($modList.mods | Where-Object { $_.id -eq $starterId })
    if (!$entries.Count) { throw "$starterId isn't on the 'mods' release yet. Publish mods first: scripts\release-mods.ps1 -Publish" }
    foreach ($entry in $entries) {
        $file = "$($entry.id)-$($entry.version)-$($entry.kit).dll"
        & gh release download mods --repo $repo --pattern $file --dir $plugins
        if ($LASTEXITCODE) { throw "Downloading $file from the 'mods' release failed." }
        if (!(Test-Sha256 (Join-Path $plugins $file) $entry.sha256)) { throw "$file from mods doesn't match mods.json." }
        Write-Host "$file from mods"
    }
}

$client = Get-Content -Raw -LiteralPath (Join-Path $root 'release\defaults\game-client.json') | ConvertFrom-Json
$dll = Join-Path $output $client.interfaceDll.Replace('/', '\')
$null = New-Item -ItemType Directory -Path (Split-Path -Parent $dll)
Add-Type -AssemblyName System.IO.Compression.FileSystem
foreach ($asset in $assets | Where-Object { $_.Name -like 'rust-toolbox-*-portable.zip' } | Select-Object -First 5) {
    $folder = Join-Path $output 'portable'
    $zip = [IO.Compression.ZipFile]::OpenRead((Get-Asset $asset $folder))
    try {
        $entry = $zip.Entries | Where-Object { $_.FullName.Replace('\', '/') -eq $client.interfaceDll } | Select-Object -First 1
        if ($entry) { [IO.Compression.ZipFileExtensions]::ExtractToFile($entry, $dll, $true) }
    } finally { $zip.Dispose() }
    Remove-Item -LiteralPath $folder -Recurse -Force
    if ((Test-Path -LiteralPath $dll) -and (Test-Sha256 $dll $client.sha256)) {
        Write-Host "$($client.interfaceDll) from $($asset.Tag)"
        return
    }
}
throw "No release has the $($client.interfaceDll) that release\defaults\game-client.json names."
