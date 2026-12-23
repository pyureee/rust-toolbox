<#
Assembles a runnable portable release folder from the built programs, release/
defaults and protocol data, and an external -ReleaseInputs folder holding
non-redistributable binaries and game-derived assets.

  scripts\assemble-release.ps1 -ReleaseInputs <folder> -OutputDirectory <new folder>
#>
param(
    [Parameter(Mandatory = $true)][string]$OutputDirectory,
    [Parameter(Mandatory = $true)][string]$ReleaseInputs,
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

# 2. Clean defaults, protocol data, and default mod files from release/
Copy-Item -Path (Join-Path $root 'release\defaults\*') -Destination $out -Recurse -Force
Copy-Item -Path (Join-Path $root 'release\data\*') -Destination (Join-Path $out 'data') -Recurse -Force
Copy-Item -Path (Join-Path $root 'release\modules\*') -Destination (Join-Path $out 'modules') -Recurse -Force

# Ensure empty directories exist for fileless modules declared in profile.json
$profile = Get-Content -Raw -LiteralPath (Join-Path $out 'profile.json') | ConvertFrom-Json
if ($profile.checkIntegrity -ne $true) {
    throw 'profile.json must set checkIntegrity=true for patch 100 padded client packets.'
}
foreach ($m in $profile.modules) {
    $modDir = Join-Path (Join-Path $out 'modules') $m.id
    if (!(Test-Path -LiteralPath $modDir)) {
        $null = New-Item -ItemType Directory -Path $modDir -Force
    }
}

# 3. Verified external DLL
$dllOut = Join-Path $out ($gameClient.interfaceDll.Replace('/', '\'))
$null = New-Item -ItemType Directory -Path (Split-Path -Parent $dllOut) -Force
Copy-Item -LiteralPath $dllInput -Destination $dllOut -Force

# 4. Explicit allowlist of optional external runtime assets (never user configs, logs, history, or .gpk files)
$optionalDirs = @(
    'modules\ping-remover-legacy\skills',
    'modules\shinra-meter-asura\resources\data',
    'modules\shinra-meter-asura\resources\icons',
    'modules\shinra-meter-asura\resources\img',
    'modules\shinra-meter-asura\resources\sound'
)
foreach ($relDir in $optionalDirs) {
    $srcDir = Join-Path $inputs $relDir
    if (Test-Path -LiteralPath $srcDir -PathType Container) {
        $dstDir = Join-Path $out $relDir
        $null = New-Item -ItemType Directory -Path $dstDir -Force
        Copy-Item -Path (Join-Path $srcDir '*') -Destination $dstDir -Recurse -Force
    }
}
$optionalFiles = @(
    'modules\ping-remover-legacy\skills.json',
    'modules\shinra-meter-asura\resources\artwork-manifest.json'
)
foreach ($relFile in $optionalFiles) {
    $srcFile = Join-Path $inputs $relFile
    if (Test-Path -LiteralPath $srcFile -PathType Leaf) {
        $dstFile = Join-Path $out $relFile
        $null = New-Item -ItemType Directory -Path (Split-Path -Parent $dstFile) -Force
        Copy-Item -LiteralPath $srcFile -Destination $dstFile -Force
    }
}

# Ninja Skill Effects base runtime data (never copy user config.json, launch.log, or generated selected.gpk)
$ninjaBaseFiles = @(
    'modules\ninja-skill-effects\data\routes.json',
    'modules\ninja-skill-effects\data\palette.json',
    'modules\ninja-skill-effects\data\extra.bin',
    'modules\ninja-skill-effects\data\NinjaSkillColors.gpk',
    'modules\ninja-skill-effects\data\S1UI_CardComposeWindow.gpk'
)
$ninjaAnchorSha256 = '812ce57e62351d84159bab36c44376bc3b78714f37f0dff8d03dfe2df5f21839'
$ninjaPresent = @($ninjaBaseFiles | Where-Object { Test-Path -LiteralPath (Join-Path $inputs $_) -PathType Leaf })
if ($ninjaPresent.Count -gt 0) {
    if ($ninjaPresent.Count -ne $ninjaBaseFiles.Count) {
        $missing = @($ninjaBaseFiles | Where-Object { $_ -notin $ninjaPresent })
        throw "Incomplete Ninja Skill Effects data in ${inputs}: missing $($missing -join ', ')"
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
        $dstFile = Join-Path $out $relFile
        $null = New-Item -ItemType Directory -Path (Split-Path -Parent $dstFile) -Force
        Copy-Item -LiteralPath $srcFile -Destination $dstFile -Force
    }
}

# Priest Colors packages (never the user's config.json)
. (Join-Path $PSScriptRoot 'priest-colors-data.ps1')
Copy-PriestColorsData -From $inputs -To $out

# 5. Layout check via Rust Toolbox.exe --check-layout
$layout = Start-Process -FilePath (Join-Path $out 'Rust Toolbox.exe') -ArgumentList '--check-layout' -WindowStyle Hidden -PassThru -Wait
if ($layout.ExitCode -ne 0) { throw "Launcher --check-layout failed (exit $($layout.ExitCode))." }

# 6. Profile inspection via toolbox-native inspect
$inspectRaw = & (Join-Path $root 'target\release\toolbox-native.exe') inspect --profile $out
if ($LASTEXITCODE -ne 0) { throw 'toolbox-native inspect failed.' }
$inspect = $inspectRaw | ConvertFrom-Json
if ($inspect.ready_to_start -ne $true -or $inspect.native_game_bridge -ne $true -or $null -ne $inspect.startup_blocker) {
    throw "Profile inspection failed: $inspectRaw"
}

# 7. Reject disallowed extensions inside the assembled folder (only the verified GPKs of Ninja Skill Effects and Priest Colors are allowlisted)
$allowedGpks = @(
    'modules/ninja-skill-effects/data/ninjaskillcolors.gpk',
    'modules/ninja-skill-effects/data/s1ui_cardcomposewindow.gpk',
    'modules/priest-colors/data/celestial-gold.gpk',
    'modules/priest-colors/data/sakura.gpk',
    'modules/priest-colors/data/s1ui_cardcomposewindow.gpk'
)
$badExts = @('.pdb', '.js', '.cjs', '.mjs', '.node', '.ahk', '.key', '.gpk')
$badFiles = @(Get-ChildItem -LiteralPath $out -Recurse -File | Where-Object {
    $ext = $_.Extension.ToLowerInvariant()
    if ($ext -notin $badExts) { return $false }
    if ($ext -eq '.gpk') {
        $rel = $_.FullName.Substring($out.TrimEnd('\').Length + 1).Replace('\', '/').ToLowerInvariant()
        return $rel -notin $allowedGpks
    }
    $true
})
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
