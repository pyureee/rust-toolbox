<#
Runs the full test suite with optional external reference folders set via the
RUST_TOOLBOX_* environment variables. All defaults are relative to the repo
root and are skipped cleanly when a folder is absent.
#>
param(
    [string]$ReferenceDir,
    [string]$ReleaseDir,
    [string]$DocsDir,
    [string]$MeterReferenceDir,
    [string]$MeterParityStageDir,
    [string]$GameCookedPc,
    [string]$SkillSnapshot,
    [switch]$Offline
)

$ErrorActionPreference = 'Stop'
$root = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..'))

if (!$ReferenceDir) { $ReferenceDir = [IO.Path]::GetFullPath((Join-Path $root '..\Original\TeraToolbox Private')) }
if (!$ReleaseDir) { $ReleaseDir = [IO.Path]::GetFullPath((Join-Path $root '..\Rust Toolbox')) }
if (!$DocsDir) { $DocsDir = Join-Path $root 'docs' }
if (!$MeterReferenceDir) { $MeterReferenceDir = Join-Path $root 'meter\reference' }
if (!$MeterParityStageDir) { $MeterParityStageDir = Join-Path $root 'meter\parity-stage' }

$vars = @{
    RUST_TOOLBOX_REFERENCE          = $ReferenceDir
    RUST_TOOLBOX_RELEASE            = $ReleaseDir
    RUST_TOOLBOX_DOCS               = $DocsDir
    RUST_TOOLBOX_METER_REFERENCE    = $MeterReferenceDir
    RUST_TOOLBOX_METER_PARITY_STAGE = $MeterParityStageDir
    RUST_TOOLBOX_GAME_COOKED_PC     = $GameCookedPc
    RUST_TOOLBOX_SKILL_SNAPSHOT     = $SkillSnapshot
}

foreach ($entry in $vars.GetEnumerator()) {
    if ($entry.Value -and (Test-Path -LiteralPath $entry.Value -PathType Container)) {
        [Environment]::SetEnvironmentVariable($entry.Key, [IO.Path]::GetFullPath($entry.Value), 'Process')
        Write-Output "SET $($entry.Key)=$($entry.Value)"
    } else {
        [Environment]::SetEnvironmentVariable($entry.Key, $null, 'Process')
    }
}

$lockArgs = @('--locked')
if ($Offline) { $lockArgs += '--offline' }

Write-Output '=== Workspace tests ==='
& cargo test --manifest-path (Join-Path $root 'Cargo.toml') --workspace @lockArgs
if ($LASTEXITCODE -ne 0) { throw 'Workspace tests failed.' }

Write-Output '=== GUI tests (shinra-preview) ==='
& cargo test --manifest-path (Join-Path $root 'Cargo.toml') -p toolbox-native-gui --features shinra-preview --bin toolbox-native-gui @lockArgs
if ($LASTEXITCODE -ne 0) { throw 'GUI tests failed.' }

Write-Output '=== Meter tests ==='
& cargo test --manifest-path (Join-Path $root 'meter\Cargo.toml') @lockArgs
if ($LASTEXITCODE -ne 0) { throw 'Meter tests failed.' }

Write-Output '=== Native tests (shinra-preview) ==='
& cargo test --manifest-path (Join-Path $root 'native\Cargo.toml') --features shinra-preview @lockArgs
if ($LASTEXITCODE -ne 0) { throw 'Native tests failed.' }
