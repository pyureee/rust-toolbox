<#
Assembles a runnable portable release folder from the built programs, release/
defaults and protocol data, and an external -ReleaseInputs folder holding
non-redistributable binaries and game-derived assets.

  scripts\assemble-release.ps1 -ReleaseInputs <folder> -OutputDirectory <new folder>
#>
param(
    [Parameter(Mandatory = $true)][string]$OutputDirectory,
    [Parameter(Mandatory = $true)][string]$ReleaseInputs,
    [string]$ModsFrom,
    [switch]$SkipBuild,
    [switch]$Offline,
    [switch]$NoZip
)

$ErrorActionPreference = 'Stop'
$root = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..'))
$inputs = (Resolve-Path -LiteralPath $ReleaseInputs).ProviderPath
$out = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($OutputDirectory)
if (Test-Path -LiteralPath $out) { throw "Choose a new output folder: $out already exists." }

$cargoToml = Get-Content -Raw -LiteralPath (Join-Path $root 'Cargo.toml')
$section = [regex]::Match($cargoToml, '(?ms)^\[workspace\.package\](.*?)(^\[|\z)').Groups[1].Value
$version = [regex]::Match($section, '(?m)^version\s*=\s*"([^"]+)"').Groups[1].Value
if (!$version) { throw 'No version in [workspace.package] of Cargo.toml.' }

if (!$SkipBuild) {
    & (Join-Path $PSScriptRoot 'build-native-release.ps1') -CompactPrRecords -Offline:$Offline
    if (!$?) { throw 'Release build failed.' }
}

$appExe = Join-Path $root 'target\release\toolbox-native-gui.exe'
$launcherExe = Join-Path $root 'target\release\rust-toolbox-launcher.exe'
foreach ($f in @($appExe, $launcherExe)) {
    if (!(Test-Path -LiteralPath $f)) { throw "Missing $f; build the release first." }
}

$gameClient = Get-Content -Raw -LiteralPath (Join-Path $root 'release\defaults\game-client.json') | ConvertFrom-Json
$dllInput = Join-Path $inputs ($gameClient.interfaceDll.Replace('/', '\'))
if (!(Test-Path -LiteralPath $dllInput -PathType Leaf)) {
    throw "Missing required external input: $dllInput"
}
$dllHash = (Get-FileHash -LiteralPath $dllInput -Algorithm SHA256).Hash.ToLowerInvariant()
if ($dllHash -ne $gameClient.sha256.ToLowerInvariant()) {
    throw "SHA-256 mismatch for $($gameClient.interfaceDll): got $dllHash, expected $($gameClient.sha256)"
}

$null = New-Item -ItemType Directory -Path (Join-Path $out 'bin') -Force
$null = New-Item -ItemType Directory -Path (Join-Path $out 'data') -Force
$null = New-Item -ItemType Directory -Path (Join-Path $out 'modules') -Force

# 1. Built executables (two-program ExitLag-compatible layout)
Copy-Item -LiteralPath $launcherExe -Destination (Join-Path $out 'Rust Toolbox.exe') -Force
Copy-Item -LiteralPath $appExe -Destination (Join-Path $out 'bin\electron.exe') -Force

# 2. Clean defaults and protocol data from release/
Copy-Item -Path (Join-Path $root 'release\defaults\*') -Destination $out -Recurse -Force
Copy-Item -Path (Join-Path $root 'release\data\*') -Destination (Join-Path $out 'data') -Recurse -Force

# 3. The mod packs that this app will ask for
$tool = Join-Path $root 'target\release\toolbox-native.exe'
$packs = Join-Path $inputs 'mod-packs'
& $tool mod-packs --check $packs | Out-Null
if ($LASTEXITCODE -ne 0) { throw 'The mod packs do not match release\mod-packs.json. Run scripts\make-mod-packs.ps1.' }

# 4. The mods a new install starts with (STARTERS in native\src\mod_store.rs). People pick
# the rest in Get Mods: small ones are built into the app, big files come from the packs.
$profile = Get-Content -Raw -LiteralPath (Join-Path $out 'profile.json') | ConvertFrom-Json
if ($profile.checkIntegrity -ne $true) {
    throw 'profile.json must set checkIntegrity=true for patch 100 padded client packets.'
}
$local = Join-Path $out 'mod-packs'
$null = New-Item -ItemType Directory -Path $local
Copy-Item -Path (Join-Path $packs '*.zip') -Destination $local
$modsDir = if ($ModsFrom) { (Resolve-Path -LiteralPath $ModsFrom).ProviderPath } else { Join-Path $inputs 'plugins' }
$modsList = Join-Path $modsDir 'mods.json'
if (!(Test-Path -LiteralPath $modsList -PathType Leaf)) {
    throw "Missing starter plugin inputs ($modsList). Run scripts\get-release-inputs.ps1 or pass -ModsFrom <folder from scripts\make-mods.ps1>."
}
Copy-Item -LiteralPath $modsList -Destination $local
$modDlls = @(Get-ChildItem -LiteralPath $modsDir -Filter '*.dll' -File)
if (!$modDlls.Count) {
    throw "No starter plugin DLLs found in $modsDir."
}
foreach ($modDll in $modDlls) {
    Copy-Item -LiteralPath $modDll.FullName -Destination $local
}
& $tool starter-profile $out | Out-Null
if ($LASTEXITCODE -ne 0) { throw 'Adding the starter mods failed.' }
Remove-Item -LiteralPath $local -Recurse -Force
Remove-Item -LiteralPath (Join-Path $out 'update') -Recurse -Force -ErrorAction SilentlyContinue

# Verified external DLL
$dllOut = Join-Path $out ($gameClient.interfaceDll.Replace('/', '\'))
$null = New-Item -ItemType Directory -Path (Split-Path -Parent $dllOut) -Force
Copy-Item -LiteralPath $dllInput -Destination $dllOut -Force


# 5. Layout check via Rust Toolbox.exe --check-layout
$layout = Start-Process -FilePath (Join-Path $out 'Rust Toolbox.exe') -ArgumentList '--check-layout' -WindowStyle Hidden -PassThru -Wait
if ($layout.ExitCode -ne 0) { throw "Launcher --check-layout failed (exit $($layout.ExitCode))." }

# 6. Profile inspection via toolbox-native inspect
$inspectRaw = & (Join-Path $root 'target\release\toolbox-native.exe') inspect --profile $out
if ($LASTEXITCODE -ne 0) { throw 'toolbox-native inspect failed.' }
$inspect = $inspectRaw | ConvertFrom-Json
$incompleteCount = @($inspect.incomplete.PSObject.Properties).Count
if ($inspect.ready_to_start -ne $true -or $inspect.native_game_bridge -ne $true -or $null -ne $inspect.startup_blocker -or $incompleteCount -ne 0) {
    throw "Profile inspection failed: $inspectRaw"
}
$installedPlugins = Join-Path $out 'plugins'
$prDlls = @(Get-ChildItem -LiteralPath $installedPlugins -Filter 'ping-remover-legacy-*.dll' -File -ErrorAction SilentlyContinue)
if (!(Test-Path -LiteralPath (Join-Path $installedPlugins 'mods.json') -PathType Leaf) -or $prDlls.Count -ne 1 -or !(Test-Path -LiteralPath ([IO.Path]::ChangeExtension($prDlls[0].FullName, '.json')) -PathType Leaf)) {
    throw "Starter plugin ping-remover-legacy is missing from $installedPlugins."
}

# 7. Reject disallowed extensions inside the assembled folder (GPKs only come in mod packs)
$badExts = @('.pdb', '.js', '.cjs', '.mjs', '.node', '.ahk', '.key', '.gpk')
$badFiles = @(Get-ChildItem -LiteralPath $out -Recurse -File | Where-Object { $_.Extension.ToLowerInvariant() -in $badExts })
if ($badFiles.Count) {
    throw "Disallowed files in assembled release: $($badFiles.FullName -join ', ')"
}

# 8. Write SHA256SUMS.txt
$files = @(Get-ChildItem -LiteralPath $out -Recurse -File | Sort-Object FullName)
$sumLines = foreach ($f in $files) {
    $relPath = $f.FullName.Substring($out.TrimEnd('\').Length + 1).Replace('\', '/')
    '{0}  {1}' -f (Get-FileHash -LiteralPath $f.FullName -Algorithm SHA256).Hash.ToLowerInvariant(), $relPath
}
$sumLines | Set-Content -LiteralPath (Join-Path $out 'SHA256SUMS.txt') -Encoding ASCII

# 9. Write portable zip
if (!$NoZip) {
    $parentDir = Split-Path -Parent $out
    $zipPath = Join-Path $parentDir "rust-toolbox-$version-portable.zip"
    if (Test-Path -LiteralPath $zipPath) { Remove-Item -LiteralPath $zipPath -Force }
    Compress-Archive -Path (Join-Path $out '*') -DestinationPath $zipPath -CompressionLevel Optimal
    Write-Output "Portable zip ready: $zipPath"
}

Write-Output "Assembled release ready: $out ($($files.Count) files, ready_to_start=$($inspect.ready_to_start))"
