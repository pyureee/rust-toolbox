<#
Makes the mod packs: the big files of a few mods, which people download when they add
one of those mods. Run this only when those files change, then commit
release\mod-packs.json, which has the checksum of every file and is built into the app.

  scripts\make-mod-packs.ps1 [-ReleaseInputs <inputs folder>]

The packs go to <inputs folder>\mod-packs. Every release attaches them.
#>
param([string]$ReleaseInputs, [switch]$Offline)
$ErrorActionPreference = 'Stop'
$root = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
if (!$ReleaseInputs) { $ReleaseInputs = git -C $root config --local --get toolbox.releaseInputs }
if (!$ReleaseInputs) { throw 'Set toolbox.releaseInputs or pass -ReleaseInputs.' }
$inputs = (Resolve-Path -LiteralPath $ReleaseInputs).ProviderPath
$stage = Join-Path ([IO.Path]::GetTempPath()) ('rust-toolbox-mod-packs-' + [guid]::NewGuid())
try {
    # Only these, never settings, logs, history or generated files.
    $folders = @(
        'modules\ping-remover-legacy\skills',
        'modules\shinra-meter-asura\resources\data',
        'modules\shinra-meter-asura\resources\icons',
        'modules\shinra-meter-asura\resources\img',
        'modules\shinra-meter-asura\resources\sound'
    )
    foreach ($folder in $folders) {
        $source = Join-Path $inputs $folder
        if (!(Test-Path -LiteralPath $source -PathType Container)) { throw "Missing $source" }
        $target = Join-Path $stage "from\$folder"
        $null = New-Item -ItemType Directory -Path (Split-Path -Parent $target) -Force
        Copy-Item -LiteralPath $source -Destination $target -Recurse
    }
    $files = @(
        'modules\ping-remover-legacy\skills.json',
        'modules\shinra-meter-asura\resources\artwork-manifest.json',
        'modules\ninja-skill-effects\data\routes.json',
        'modules\ninja-skill-effects\data\palette.json',
        'modules\ninja-skill-effects\data\extra.bin',
        'modules\ninja-skill-effects\data\NinjaSkillColors.gpk',
        'modules\ninja-skill-effects\data\S1UI_CardComposeWindow.gpk'
    )
    foreach ($file in $files) {
        $source = Join-Path $inputs $file
        if (!(Test-Path -LiteralPath $source -PathType Leaf)) { throw "Missing $source" }
        $target = Join-Path $stage "from\$file"
        $null = New-Item -ItemType Directory -Path (Split-Path -Parent $target) -Force
        Copy-Item -LiteralPath $source -Destination $target
    }
    $ninja = Join-Path $stage 'from\modules\ninja-skill-effects\data'
    $expected = @{
        'NinjaSkillColors.gpk' = (Get-Content -Raw -LiteralPath (Join-Path $ninja 'routes.json') | ConvertFrom-Json).package.sha256
        'S1UI_CardComposeWindow.gpk' = '812ce57e62351d84159bab36c44376bc3b78714f37f0dff8d03dfe2df5f21839'
    }
    foreach ($name in $expected.Keys) {
        $hash = (Get-FileHash -LiteralPath (Join-Path $ninja $name) -Algorithm SHA256).Hash
        if ($hash -ne $expected[$name]) { throw "SHA-256 mismatch for ${name}: got $hash, expected $($expected[$name])" }
    }
    . (Join-Path $PSScriptRoot 'priest-colors-data.ps1')
    Copy-PriestColorsData -From $inputs -To (Join-Path $stage 'from')

    $cargo = @('run', '--release', '-p', 'toolbox-native', '--bin', 'toolbox-native', '--features', 'shinra-preview,compact-pr-records', '--locked')
    if ($Offline) { $cargo += '--offline' }
    Push-Location $root
    try { & cargo @cargo -- mod-packs --from (Join-Path $stage 'from') --out (Join-Path $stage 'out') } finally { Pop-Location }
    if ($LASTEXITCODE) { throw 'Making the packs failed.' }

    $packs = Join-Path $inputs 'mod-packs'
    $null = New-Item -ItemType Directory -Path $packs -Force
    Copy-Item -Path (Join-Path $stage 'out\*.zip') -Destination $packs -Force
    Copy-Item -LiteralPath (Join-Path $stage 'out\mod-packs.json') -Destination (Join-Path $root 'release\mod-packs.json') -Force
    Write-Output "Mod packs are in $packs. Commit release\mod-packs.json."
} finally {
    Remove-Item -LiteralPath $stage -Recurse -Force -ErrorAction SilentlyContinue
}
