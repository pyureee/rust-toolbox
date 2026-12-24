<#
Makes RustToolbox-Setup-<version>.exe out of an assembled release folder.
Needs Inno Setup 6 (winget install JRSoftware.InnoSetup).

  scripts\make-installer.ps1 -SourceDirectory <assembled folder> -Version <version> -OutputDirectory <folder>
#>
param(
    [Parameter(Mandatory = $true)][string]$SourceDirectory,
    [Parameter(Mandatory = $true)][string]$Version,
    [Parameter(Mandatory = $true)][string]$OutputDirectory
)
$ErrorActionPreference = 'Stop'
$source = (Resolve-Path -LiteralPath $SourceDirectory).ProviderPath
$output = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($OutputDirectory)
$places = @("$env:LOCALAPPDATA\Programs", ${env:ProgramFiles(x86)}, $env:ProgramFiles) | Where-Object { $_ }
$iscc = $places | ForEach-Object { Join-Path $_ 'Inno Setup 6\ISCC.exe' } | Where-Object { Test-Path -LiteralPath $_ } | Select-Object -First 1
if (!$iscc) { throw 'Install Inno Setup 6 first: winget install JRSoftware.InnoSetup' }
& $iscc /Qp "/DMyAppVersion=$Version" "/DSourceDir=$source" "/O$output" (Join-Path $PSScriptRoot '..\installer\rust-toolbox.iss')
if ($LASTEXITCODE -ne 0) { throw 'Making the installer failed.' }
$setup = Join-Path $output "RustToolbox-Setup-$Version.exe"
if (!(Test-Path -LiteralPath $setup -PathType Leaf)) { throw "Missing $setup." }
Write-Output "Installer ready: $setup"
