# Copies the Priest Colors packages from the release inputs, checked against
# the list the app is built with (mods\priest-colors\assets\index.json).
function Copy-PriestColorsData {
    param([string]$From, [string]$To)
    $index = Get-Content -Raw -LiteralPath (Join-Path $PSScriptRoot '..\mods\priest-colors\assets\index.json') | ConvertFrom-Json
    $expected = [ordered]@{
        'celestial-gold.gpk' = $index.palettes.'celestial-gold'.sha256
        'sakura.gpk' = $index.palettes.sakura.sha256
        'S1UI_CardComposeWindow.gpk' = '812ce57e62351d84159bab36c44376bc3b78714f37f0dff8d03dfe2df5f21839'
    }
    foreach ($name in $expected.Keys) {
        $source = Join-Path $From "modules\priest-colors\data\$name"
        if (!(Test-Path -LiteralPath $source -PathType Leaf)) { throw "Missing Priest Colors file: $source" }
        $hash = (Get-FileHash -LiteralPath $source -Algorithm SHA256).Hash.ToLowerInvariant()
        if ($hash -ne $expected[$name]) { throw "SHA-256 mismatch for ${source}: got $hash, expected $($expected[$name])" }
        $target = Join-Path $To "modules\priest-colors\data\$name"
        $null = New-Item -ItemType Directory -Path (Split-Path -Parent $target) -Force
        Copy-Item -LiteralPath $source -Destination $target -Force
    }
}
