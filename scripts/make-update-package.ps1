<#
Makes the three files a GitHub release attaches so installed copies update
themselves: rust-toolbox-update.zip, rust-toolbox-update.json and
rust-toolbox-update.json.sig. See docs/UPDATES.md.

  scripts\make-update-package.ps1 -KeyFile <private signing key> -OutputDirectory <new folder>

Without -KeyFile it only makes the zip. That is what GitHub does; the list is signed later.
The version comes from [workspace.package] in Cargo.toml, which is also what
the built programs report; tag the GitHub release v<that version>.
The package holds the launcher ("Rust Toolbox.exe") and the app
(bin\electron.exe). The big files of mods are not in it: see make-mod-packs.ps1.
-ExtraFrom adds every file in a folder laid out like the install folder (for
example data\data.json); settings files are refused.
#>
param(
    [Parameter(Mandatory = $true)][string]$OutputDirectory,
    [string]$KeyFile,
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
    Copy-Item -LiteralPath $launcher -Destination (Join-Path $stage 'Rust Toolbox.exe') -Force
    Copy-Item -LiteralPath $app -Destination (Join-Path $stage 'bin\electron.exe') -Force
    $tool = Join-Path $workspaceRoot 'target\release\toolbox-native.exe'
    & $tool update-package --from $stage --out $output
    if ($LASTEXITCODE -ne 0) { throw 'Making the update package failed.' }
    if ($KeyFile) {
        # Refuses a key that doesn't match UPDATE_PUBLIC_KEY.
        & $tool update-sign --archive (Join-Path $output 'rust-toolbox-update.zip') --version $version --key $KeyFile --out $output
        if ($LASTEXITCODE -ne 0) { throw 'Signing the update package failed.' }
    }
} finally {
    Remove-Item -LiteralPath $stage -Recurse -Force -ErrorAction SilentlyContinue
}
Write-Output "Update package for version $version is in $output."
if ($KeyFile) { Write-Output "Create a GitHub release tagged v$version and attach all three files in that folder." }
