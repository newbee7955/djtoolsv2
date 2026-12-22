# Exercise the actual overlay against synthetic pixels and isolated file sinks.
# Only run on the build machine. Never copy this module to the release folder.
[CmdletBinding()]
param([Parameter(Mandatory=$true)][string]$Base)
$ErrorActionPreference='Stop'
$basePath=(Resolve-Path -LiteralPath $Base).Path
Push-Location "$PSScriptRoot/../.."
$oldWrapper=$env:RUSTC_WORKSPACE_WRAPPER
$oldLocal=$env:LOCALAPPDATA
try {
    $dest=Join-Path $PWD ('build/snip-' + [guid]::NewGuid().ToString('N'))
    New-Item -ItemType Directory -Path $dest | Out-Null
    $env:RUSTC_WORKSPACE_WRAPPER="$PWD/build/ui-rustc.exe"
    & cargo build --release --locked --offline -p dj-gpui -p dj-ui -p dj-plugin-window --no-default-features --features dj-plugin-window/snip-fixture
    if ($LASTEXITCODE) { throw 'Test UI build failed' }
    $env:RUSTC_WORKSPACE_WRAPPER=$oldWrapper
    $kit=(Get-FileHash ./target/release/dj_gpui_v1.dll).Hash
    if ($kit -ne (Get-FileHash "$basePath/runtime/2.2.2/dj_gpui_v1.dll").Hash) {throw 'Test runtime mismatch'}
    Copy-Item ./target/release/view.dll -Destination "$dest/view.dll"
    Copy-Item -LiteralPath "$basePath/runtime" -Destination "$dest/runtime" -Recurse
    Copy-Item -LiteralPath "$basePath/dj-services.exe","$basePath/SHA256SUMS.txt","$basePath/SHA256SUMS.sig","$basePath/dj-core.exe" -Destination $dest
    New-Item -ItemType Directory -Path "$dest/plugins" | Out-Null
    Copy-Item -Path "$basePath/plugins/*.djn" -Exclude "image-editor-*.djn" -Destination "$dest/plugins"
    # Extract only the controller from the already built package. Verify it against
    # the installed signed entry using the manager in a disposable profile.
    $env:LOCALAPPDATA="$dest/test-data"
    & "$basePath/dj-core.exe" --batch --profile perf-extract --init | Out-Null
    if ($LASTEXITCODE) {throw 'Fixture verification failed'}
    $images = @(Get-ChildItem -LiteralPath "$basePath/plugins" -File -Filter 'image-editor-*.djn')
    if ($images.Count -ne 1 -or $images[0].BaseName -notmatch '^image-editor-([0-9]+[.][0-9]+[.][0-9]+)$') {
        throw 'Expected one versioned image editor package'
    }
    $v = $Matches[1]
    $app="$dest/test-data/Doujiao2/profiles/perf-extract/native-v1/apps/image-editor/$v/app.exe"
    if (!(Test-Path -LiteralPath $app)) { throw 'Image editor controller missing' }
    & ./target/host/release/dj-pack.exe ./build/local.key ./build/app-image-editor-$v.json $app "$dest/plugins/image-editor-$v.djn" "$dest/view.dll"
    if ($LASTEXITCODE) {throw 'Test image packaging failed'}
    Set-Content -LiteralPath "$dest/SIMULATED-SNIP" -Value (Get-FileHash "$dest/plugins/image-editor-$v.djn").Hash -Encoding ascii
    Set-Content -LiteralPath build/snip12-path.txt -Value $dest -Encoding utf8
    Write-Output "Test only   $dest"
} finally {
    $env:RUSTC_WORKSPACE_WRAPPER=$oldWrapper
    $env:LOCALAPPDATA=$oldLocal
    Pop-Location
}
