param(
    [switch]$CompactPrRecords,
    [switch]$MemoryProfile,
    [switch]$Offline
)

$ErrorActionPreference = 'Stop'
$workspaceRoot = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..'))
$releaseFeatures = 'shinra-preview'
if ($CompactPrRecords) { $releaseFeatures += ',compact-pr-records' }
$binary = 'toolbox-native-gui'
if ($MemoryProfile) {
    $releaseFeatures += ',memory-profile'
    $binary = 'toolbox-memory-candidate'
}

$sdkRoot = Join-Path ${env:ProgramFiles(x86)} 'Windows Kits\10\bin'
if (!$env:GPUI_FXC_PATH) {
    $fxcTools = @(Get-ChildItem -LiteralPath $sdkRoot -Directory -ErrorAction SilentlyContinue | ForEach-Object {
        Join-Path $_.FullName 'x64\fxc.exe'
    } | Where-Object { Test-Path -LiteralPath $_ } | Sort-Object)
    if (!$fxcTools.Count) {
        throw 'Windows SDK shader compiler (fxc.exe) is required. Install the Windows 10/11 SDK or set GPUI_FXC_PATH.'
    }
    $env:GPUI_FXC_PATH = $fxcTools[-1]
}

# The app (shipped as bin\electron.exe) and the launcher (shipped as
# "Rust Toolbox.exe", which installs downloaded updates) build together.
$launcher = 'rust-toolbox-launcher'
$cargoArgs = @(
    'build',
    '--manifest-path', (Join-Path $workspaceRoot 'Cargo.toml'),
    '--release',
    '-p', 'toolbox-native-gui', '-p', 'toolbox-native',
    '--bin', $binary,
    '--bin', $launcher,
    '--bin', 'toolbox-native',
    '--features', $releaseFeatures,
    '--locked'
)
if ($Offline) { $cargoArgs += '--offline' }
Push-Location $workspaceRoot
try { & cargo @cargoArgs } finally { Pop-Location }
if ($LASTEXITCODE -ne 0) { throw 'Native release build failed.' }

# GPUI embeds its own manifest in a static library. Replace that final PE
# resource after linking, preserving DPI, heap and common-controls settings.
# Linking a second resource with the same ID would create duplicate manifests.
$manifestTools = @(Get-ChildItem -LiteralPath $sdkRoot -Directory -ErrorAction SilentlyContinue | ForEach-Object {
    Join-Path $_.FullName 'x64\mt.exe'
} | Where-Object { Test-Path -LiteralPath $_ } | Sort-Object)
if (!$manifestTools.Count) { throw 'Windows SDK manifest tool (mt.exe) is required.' }
$manifestTool = $manifestTools[-1]
$manifest = Join-Path $workspaceRoot 'crates\toolbox-native-gui\assets\toolbox.manifest'
foreach ($name in @($binary, $launcher)) {
    $releaseExe = Join-Path $workspaceRoot "target\release\$name.exe"
    & $manifestTool -nologo -manifest $manifest "-outputresource:$releaseExe;#1"
    if ($LASTEXITCODE -ne 0) { throw "Embedding the administrator manifest in $name failed." }
    $verifiedManifest = Join-Path $workspaceRoot "target\release\$name.verified.manifest"
    & $manifestTool -nologo "-inputresource:$releaseExe;#1" "-out:$verifiedManifest"
    if ($LASTEXITCODE -ne 0) { throw "Reading back the $name manifest failed." }
    $verifiedXml = [xml](Get-Content -LiteralPath $verifiedManifest -Raw)
    $execution = $verifiedXml.SelectSingleNode("//*[local-name()='requestedExecutionLevel']")
    if ($execution.level -ne 'requireAdministrator' -or $execution.uiAccess -ne 'false') {
        throw "$name does not require administrator access."
    }
}
Write-Output "Administrator release ready: $(Join-Path $workspaceRoot "target\release\$binary.exe") (ship as bin\electron.exe)"
Write-Output "Launcher ready: $(Join-Path $workspaceRoot "target\release\$launcher.exe") (ship as Rust Toolbox.exe)"
