$ErrorActionPreference='Stop'
$root = Split-Path -Parent $PSScriptRoot
$manifest = Get-Content -LiteralPath "$root/native/Cargo.toml" -Raw
if ($manifest -match 'dj-(knowledge|studio|profile|markdown|workspace|devtools|embeddings|video-downloader|smb2|album-models|time-album)|gpui|sqlite') {throw 'Native host links application-specific code'}
foreach ($id in 'knowledge-base','markdown-editor','file-workspace','settings','dev-toys','video-downloader','samba-manager','time-album','clipboard-history','lan-transfer','image-editor','drop-shelf','remote-assist','video-analyzer','object-storage','screen-recorder') {
    $plugin = Join-Path $root "plugins/$id"
    $meta = Get-Content -Encoding UTF8 "$plugin/app.json" -Raw | ConvertFrom-Json
    if ($meta.id -ne $id -or ($meta.api -notin 2,3) -or !(Test-Path "$plugin/ui/mod.rs") -or !(Test-Path "$plugin/service")) {
        throw "Missing plugin contributions: $id"
    }
}
if ((Test-Path "$root/apps/core/src/studio.rs") -or (Test-Path "$root/apps/desktop/src/studio/mod.rs")) {throw 'Old monolithic host still participates'}
$settings = Get-Content -Encoding UTF8 -LiteralPath "$root/plugins/settings/app.json" -Raw | ConvertFrom-Json
if ($settings.background -or !(Test-Path "$root/plugins/runtime-service/src/bin/services.rs") -or !(Test-Path "$root/crates/profile/src/lib.rs")) {throw 'System services must run independently of settings'}
Write-Output 'Sixteen native app sources, independent settings services, no application dependencies in core'

foreach ($id in 'dev-toys','file-workspace') {
    $meta=Get-Content -Raw -Encoding utf8 "$root/plugins/$id/app.json" | ConvertFrom-Json
    if($meta.api -ne 2 -or $meta.runtime.api -ne 2 -or !(Test-Path "$root/plugins/$id/ui/surface.rs")){throw "No isolated view model $id"}
}
if ((Get-Content -Raw "$root/plugins/panel/Cargo.toml") -match 'gpui') {throw 'Panel links a renderer'}
if ((Get-Content -Raw "$root/runtime/ui/Cargo.toml") -match 'dj-(studio|workspace|knowledge|catalog|embeddings)') {throw 'Runtime links a business crate'}

foreach ($id in 'knowledge-base','markdown-editor','settings','video-downloader','samba-manager','time-album','clipboard-history','lan-transfer','image-editor','drop-shelf','remote-assist','video-analyzer','object-storage','screen-recorder') {
    $app=Get-Content -Raw -Encoding utf8 "$root/plugins/$id/app.json"|ConvertFrom-Json
    if ($app.api -ne 3 -or $app.runtime.api -ne 2) {throw "Not using shared native UI $id"}
}
if ((Get-Content -Raw "$root/plugins/runtime-service/Cargo.toml") -match 'gpui') {throw 'Service links GPUI'}
foreach ($path in 'plugins/runtime-window','runtime/ui') {
    if ((Get-Content -Raw "$root/$path/Cargo.toml") -notmatch 'package="dj-gpui"') {throw "Missing common UI dependency in $path"}
}

$visual = Get-Content -Raw -LiteralPath "$root/crates/visual/Cargo.toml"
if ($manifest -notmatch 'dj-visual' -or $visual -match 'gpui|(?i:webview|sqlite)|dj-(profile|studio)') {
    throw 'Shared visual data must remain independent of rendering and business crates'
}
$sharedKit = Get-Content -Raw -LiteralPath "$root/plugins/runtime-window/src/main.rs"
if ($sharedKit -notmatch 'runtime/ui/src/kit.rs' -or !(Test-Path -LiteralPath "$root/runtime/ui/src/kit.rs")) {
    throw 'API 3 must reuse the common component library'
}
Write-Output 'Native visual boundary and shared component source PASS'
