<#
Makes the three files a GitHub release attaches so installed copies update
themselves: rust-toolbox-update.zip, rust-toolbox-update.json and
rust-toolbox-update.json.sig. See docs/UPDATES.md.

  scripts\make-update-package.ps1 -KeyFile <private signing key> -OutputDirectory <new folder> [-ReleaseInputs <inputs folder>]

The version comes from [workspace.package] in Cargo.toml, which is also what
the built programs report; tag the GitHub release v<that version>.
The package holds the launcher ("Rust Toolbox.exe") and the app
(bin\electron.exe). -ReleaseInputs copies and verifies the 5 base
modules\ninja-skill-effects\data\* files (never config.json or selected.gpk).
-ExtraFrom adds every file in a folder laid out like the install folder (for
example data\data.json); settings files are refused.
#>
param(
    [Parameter(Mandatory = $true)][string]$KeyFile,
    [Parameter(Mandatory = $true)][string]$OutputDirectory,
    [string]$ReleaseInputs,
    [string]$ExtraFrom,
    [switch]$SkipBuild,
    [switch]$Offline
)
$ErrorActionPreference = 'Stop'
$workspaceRoot = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..'))
$output = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($OutputDirectory)
if (Test-Path -LiteralPath $output) { throw "Choose a new output folder: $output exists." }

$cargoToml = Get-Content -Raw -LiteralPath (Join-Path $workspaceRoot 'Cargo.toml')
$section = [regex]::Match($cargoToml, '(?ms)^\[workspace\.package\](.*?)(^\[|\z)').Groups[1].Value
$version = [regex]::Match($section, '(?m)^version\s*=\s*"([^"]+)"').Groups[1].Value
if (!$version) { throw 'No version in [workspace.package] of Cargo.toml.' }

if (!$SkipBuild) {
    & (Join-Path $PSScriptRoot 'build-native-release.ps1') -CompactPrRecords -Offline:$Offline
    if (!$?) { throw 'The release build failed.' }
}
$app = Join-Path $workspaceRoot 'target\release\toolbox-native-gui.exe'
$launcher = Join-Path $workspaceRoot 'target\release\rust-toolbox-launcher.exe'
foreach ($file in @($app, $launcher)) {
    if (!(Test-Path -LiteralPath $file)) { throw "Missing $file; build the release first." }
}

$stage = Join-Path ([IO.Path]::GetTempPath()) ("rust-toolbox-package-" + [guid]::NewGuid())
try {
    $null = New-Item -ItemType Directory -Path (Join-Path $stage 'bin')
    if ($ExtraFrom) {
        Copy-Item -Path (Join-Path (Resolve-Path -LiteralPath $ExtraFrom) '*') -Destination $stage -Recurse
    }
    if ($ReleaseInputs) {
        $inputs = (Resolve-Path -LiteralPath $ReleaseInputs).ProviderPath
        $ninjaBaseFiles = @(
            'modules\ninja-skill-effects\data\routes.json',
            'modules\ninja-skill-effects\data\palette.json',
            'modules\ninja-skill-effects\data\extra.bin',
            'modules\ninja-skill-effects\data\NinjaSkillColors.gpk',
            'modules\ninja-skill-effects\data\S1UI_CardComposeWindow.gpk'
        )
        $ninjaAnchorSha256 = '812ce57e62351d84159bab36c44376bc3b78714f37f0dff8d03dfe2df5f21839'
        foreach ($relFile in $ninjaBaseFiles) {
            $srcFile = Join-Path $inputs $relFile
            if (!(Test-Path -LiteralPath $srcFile -PathType Leaf)) {
                throw "Missing required Ninja Skill Effects file in ${inputs}: $relFile"
            }
        }
        $routesSpec = Get-Content -Raw -LiteralPath (Join-Path $inputs 'modules\ninja-skill-effects\data\routes.json') | ConvertFrom-Json
        $pkgHash = (Get-FileHash -LiteralPath (Join-Path $inputs 'modules\ninja-skill-effects\data\NinjaSkillColors.gpk') -Algorithm SHA256).Hash.ToLowerInvariant()
        if ($pkgHash -ne $routesSpec.package.sha256.ToLowerInvariant()) {
            throw "SHA-256 mismatch for NinjaSkillColors.gpk: got $pkgHash, expected $($routesSpec.package.sha256)"
        }
        $anchorHash = (Get-FileHash -LiteralPath (Join-Path $inputs 'modules\ninja-skill-effects\data\S1UI_CardComposeWindow.gpk') -Algorithm SHA256).Hash.ToLowerInvariant()
        if ($anchorHash -ne $ninjaAnchorSha256) {
            throw "SHA-256 mismatch for S1UI_CardComposeWindow.gpk: got $anchorHash, expected $ninjaAnchorSha256"
        }
        foreach ($relFile in $ninjaBaseFiles) {
            $srcFile = Join-Path $inputs $relFile
            $dstFile = Join-Path $stage $relFile
            $null = New-Item -ItemType Directory -Path (Split-Path -Parent $dstFile) -Force
            Copy-Item -LiteralPath $srcFile -Destination $dstFile -Force
        }
    }
    Copy-Item -LiteralPath $launcher -Destination (Join-Path $stage 'Rust Toolbox.exe') -Force
    Copy-Item -LiteralPath $app -Destination (Join-Path $stage 'bin\electron.exe') -Force
    # Signs with the key; refuses one that doesn't match UPDATE_PUBLIC_KEY.
    $cargoArgs = @('run', '--quiet', '--release', '--manifest-path', (Join-Path $workspaceRoot 'native\Cargo.toml'), '--bin', 'toolbox-native', '--locked')
    if ($Offline) { $cargoArgs += '--offline' }
    $cargoArgs += @('--', 'update-package', '--from', $stage, '--version', $version, '--key', $KeyFile, '--out', $output)
    & cargo @cargoArgs
    if ($LASTEXITCODE -ne 0) { throw 'Making the update package failed.' }
} finally {
    Remove-Item -LiteralPath $stage -Recurse -Force -ErrorAction SilentlyContinue
}
Write-Output "Update package for version $version is in $output."
Write-Output "Create a GitHub release tagged v$version and attach all three files in that folder."
