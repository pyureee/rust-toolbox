<#
Builds the downloaded mods (mods\*) as <mod>.dll.

  scripts\build-mods.ps1 -OutputDirectory <new folder>

GitHub runs this for the files that are published (.github\workflows\mods.yml). It needs no key.
#>
param(
    [Parameter(Mandatory = $true)][string]$OutputDirectory,
    [switch]$Offline
)
$ErrorActionPreference = 'Stop'
$root = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
$output = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($OutputDirectory)
if (Test-Path -LiteralPath $output) { throw "Choose a new output folder: $output exists." }
$ids = @(Get-ChildItem -LiteralPath (Join-Path $root 'mods') -Directory | ForEach-Object Name)
$options = @('--release', '--locked')
if ($Offline) { $options += '--offline' }
# For mods with windows of their own.
if (!$env:GPUI_FXC_PATH) {
    $sdk = Join-Path ${env:ProgramFiles(x86)} 'Windows Kits\10\bin'
    $fxc = Get-ChildItem "$sdk\*\x64\fxc.exe" -ErrorAction SilentlyContinue | Sort-Object FullName | Select-Object -Last 1
    if (!$fxc) { throw 'Windows SDK shader compiler (fxc.exe) is required. Install the Windows 10/11 SDK or set GPUI_FXC_PATH.' }
    $env:GPUI_FXC_PATH = $fxc.FullName
}
Push-Location $root
try {
    $null = New-Item -ItemType Directory -Path $output
    # Each on its own, so that no mod changes what another one is built with.
    foreach ($id in $ids) {
        # Cargo names can't have dots.
        $crate = 'toolbox-mod-' + ($id -replace '[._]', '-')
        & cargo rustc -p $crate --lib --crate-type cdylib @options
        if ($LASTEXITCODE) { throw "Building $id failed." }
        Copy-Item -LiteralPath "target\release\$($crate.Replace('-', '_')).dll" -Destination (Join-Path $output "$id.dll")
    }
} finally {
    Pop-Location
}
