#requires -Version 5.1
[CmdletBinding()]
param(
    [ValidateSet('all','host','runtime','knowledge-base','file-workspace','markdown-editor','dev-toys','settings','video-downloader','samba-manager','time-album','clipboard-history','lan-transfer','image-editor','drop-shelf','remote-assist','video-analyzer','object-storage','screen-recorder')]
    [string]$Plugin = 'all',
    [switch]$SkipTests,
    [switch]$UpgradeSample,
    [switch]$StageOnly,
    [switch]$Installer,
    [switch]$Online,
    [string]$PluginTag,
    [string]$PluginMinHost,
    [string]$PreviousCatalog,
    [string]$ReusePackages,
    [string]$OutputDirectory = "$PSScriptRoot/dist"
)
$ErrorActionPreference = 'Stop'
if ($Installer -and ($StageOnly -or $Plugin -ne 'all')) {
    throw '-Installer needs a complete release ZIP. Use it with -Plugin all and without -StageOnly.'
}
if (($Online -and ($StageOnly -or $Plugin -ne 'all')) -or (($PluginTag -or $PreviousCatalog -or $PluginMinHost) -and !$Online)) {
    throw '-Online requires a full release, -PluginTag, -PreviousCatalog and -PluginMinHost require -Online.'
}
if ($ReusePackages) {
    if (!$Online -or $UpgradeSample) { throw '-ReusePackages requires -Online without -UpgradeSample.' }
    $ReusePackages = (Resolve-Path -LiteralPath $ReusePackages).Path
}
$dest = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($OutputDirectory)
$version = (Get-Content -LiteralPath "$PSScriptRoot/release-version.txt" -Raw).Trim()
if ($version -notmatch '^2\.\d+\.\d+$') { throw 'Expected a stable 2.x release-version.txt' }
$appName = "Doujiao2-$version"
$export = "$dest/$appName-win-x64"
if ($Installer -and ((Test-Path -LiteralPath "$export-Setup.exe") -or (Test-Path -LiteralPath "$export-Setup.exe.sha256"))) {
    throw 'The installer already exists. Keep this release and use a new revision or output directory.'
}
$oldKey = $env:DJ_VERIFY_KEY
$oldPath = $env:Path
$oldTmp = $env:TMP
$oldTemp = $env:TEMP
# File guards deliberately reject Windows short-name aliases in test fixtures.
if ($env:TEMP -match '~[0-9]') {
    $longTemp = Join-Path ([Environment]::GetFolderPath('LocalApplicationData')) 'Temp'
    if (Test-Path -LiteralPath $longTemp) { $env:TEMP=$longTemp; $env:TMP=$longTemp }
}
Push-Location $PSScriptRoot
function Invoke-DoujiaoCargo {
    & cargo @args
    if ($LASTEXITCODE -ne 0) { throw "cargo $args failed" }
}
function Invoke-DoujiaoTool {
    param([string]$Exe, [string[]]$Parameters)
    $prev = $ErrorActionPreference
    $ErrorActionPreference = 'Continue'
    try {
        $result = & $Exe @Parameters 2>&1 | Out-String
        if ($LASTEXITCODE -ne 0) { throw "$Exe $Parameters returned $LASTEXITCODE. $result" }
        return $result
    } finally {
        $ErrorActionPreference = $prev
    }
}
# Only the UI SDK, renderer and native view use dynamic Rust linkage. Keep
# controllers, the management host and the sandbox workers self-contained.
function Invoke-DoujiaoUi {
    param([string]$Mode, [string]$Operation='build', [switch]$IncludeRenderer)
    $prior = $env:RUSTC_WORKSPACE_WRAPPER
    try {
        $env:RUSTC_WORKSPACE_WRAPPER = $wrapper
        $features = ($Mode.Split(',') | ForEach-Object { "dj-plugin-window/$_" }) -join ','
        $packages = @('-p','dj-gpui')
        if ($IncludeRenderer) { $packages += @('-p','dj-ui') }
        $packages += @('-p','dj-plugin-window')
        $flags = @($Operation,'--release','--locked') + $packages + @('--no-default-features','--features',$features)
        if ($Operation -eq 'test') { $flags += @('--lib','--bins') }
        Invoke-DoujiaoCargo @flags
    } finally { $env:RUSTC_WORKSPACE_WRAPPER=$prior }
}
try {
    if (!(Get-Command fxc.exe -ErrorAction SilentlyContinue)) {
        $sdk = Get-ChildItem -Path 'C:\Program Files (x86)\Windows Kits\10\bin\*\x64\fxc.exe' -File |
            Sort-Object FullName -Descending | Select-Object -First 1
        if (!$sdk) { throw 'Windows SDK fxc.exe is required' }
        $env:Path = "$($sdk.DirectoryName);$env:Path"
    }
    $modes = [ordered]@{'settings'='settings'; 'image-editor'='picture'; 'lan-transfer'='lan'; 'file-workspace'='files'; 'dev-toys'='tools'; 'markdown-editor'='markdown'; 'clipboard-history'='clips'; 'drop-shelf'='stash'; 'knowledge-base'='knowledge'; 'video-downloader'='downloader'; 'video-analyzer'='analyzer'; 'object-storage'='storage'; 'screen-recorder'='recorder'; 'time-album'='album'; 'samba-manager'='samba'; 'remote-assist'='assist'}
    $target = if ($env:CARGO_TARGET_DIR) { [IO.Path]::GetFullPath($env:CARGO_TARGET_DIR) } else { Join-Path $PSScriptRoot 'target' }
    $nativeTarget = if ($env:DJ_HOST_TARGET) { $env:DJ_HOST_TARGET } else { Join-Path $target 'host' }
    $env:DJ_VERIFY_KEY = (Invoke-DoujiaoCargo run --release --locked -q -p xtask '--' public-key).Trim()
    if ($env:DJ_VERIFY_KEY -notmatch '^[a-f0-9]{64}$') { throw 'Missing public key' }
    $core = "$nativeTarget/release/dj-core.exe"
    $pack = "$nativeTarget/release/dj-pack.exe"
    $signed = "$dest/$version-Packages"
    New-Item -ItemType Directory -Force -Path $signed | Out-Null
    $bins = @('--bin','dj-pack')
    if ($Plugin -in 'all','host') { $bins += @('--bin','dj-core') }
    Invoke-DoujiaoCargo build --locked --release --manifest-path native/Cargo.toml --target-dir $nativeTarget @bins
    if (!$SkipTests) {
        & "$PSScriptRoot/tests/native-split.ps1"
        Invoke-DoujiaoCargo test --manifest-path native/Cargo.toml --locked --target-dir $nativeTarget
    }
    $base = "$export/$appName"
    if ($Plugin -in 'all','host') {
        New-Item -ItemType Directory -Force -Path "$base/plugins" | Out-Null
        Copy-Item -LiteralPath $core -Destination "$base/dj-core.exe" -Force
        Copy-Item -LiteralPath $core -Destination "$dest/dj-core-$version.exe" -Force
        if ($Plugin -eq 'host') { Write-Host "Host  $dest/dj-core-$version.exe"; return }
    }
    $runtime='runtime/2.2.2'
    $wrapper=Join-Path $PSScriptRoot 'build/ui-rustc.exe'
    $kit="$target/release/dj_gpui_v1.dll"
    if ($Plugin -notin 'file-workspace','dev-toys') {
        if (!(Test-Path -LiteralPath $wrapper) -or
            (Get-Item -LiteralPath tools/ui-rustc.rs).LastWriteTime -gt (Get-Item -LiteralPath $wrapper).LastWriteTime) {
            & rustc --edition=2021 tools/ui-rustc.rs -o $wrapper
            if ($LASTEXITCODE) { throw 'UI compiler wrapper build failed' }
        }
    }
    # All 16 plugins depend on the updated shared render contract.
    if ($Plugin -in 'all','runtime') {
        Invoke-DoujiaoUi 'markdown' -IncludeRenderer
        $std = @(Get-ChildItem -Path (Join-Path (rustc --print target-libdir) 'std-*.dll'))
        if ($std.Count -ne 1) { throw 'Expected the matching Rust std DLL' }
        $stdlib=$std[0].Name
        New-Item -ItemType Directory -Force -Path "$base/$runtime" | Out-Null
        Copy-Item -LiteralPath "$target/release/dj-ui.exe",$kit,$std[0].FullName -Destination "$base/$runtime" -Force
        Invoke-DoujiaoTool $pack @("$PSScriptRoot/build/local.key",'--runtime',"$base/$runtime",'2.2.2') | Out-Null
        if ($Plugin -eq 'runtime') { Write-Host "Runtime $base/$runtime"; return }
    }
    if (!$ReusePackages -and $Plugin -in 'all','knowledge-base','markdown-editor','dev-toys') {
        Invoke-DoujiaoCargo run --release --locked -q -p xtask '--' workers $Plugin
    }
    $files = @()
    if ($Plugin -eq 'all') {
        # The startup update check shares the settings version comparison.
        Invoke-DoujiaoCargo build --release --locked -p dj-plugin-service --no-default-features --features settings --bin dj-services
        Copy-Item -LiteralPath "$target/release/dj-services.exe" -Destination "$base/dj-services.exe" -Force
        $files += 'dj-services.exe'
    }
    # Complete every base plugin before building optional upgrade fixtures.
    $editions = @($false)
    if ($UpgradeSample) { $editions += $true }
    foreach ($sample in $editions) {
        foreach ($id in $modes.Keys) {
        if ($Plugin -notin 'all',$id) { continue }
        $mode = $modes[$id]
        $meta = "$PSScriptRoot/plugins/$id/app.json"
        $data = Get-Content -Encoding UTF8 $meta -Raw | ConvertFrom-Json
        if ($data.id -ne $id) { throw "ID mismatch for $id" }
        if ($ReusePackages) {
            $leaf = "$id-$($data.version).djn"
            Copy-Item -LiteralPath "$ReusePackages/$leaf" -Destination "$signed/$leaf" -Force
            Copy-Item -LiteralPath "$signed/$leaf" -Destination "$base/plugins/$leaf" -Force
            $files += "plugins/$leaf"
            continue
        }
        $parts = @()
        $versions = switch ($mode) { 'knowledge' {'2.0.2'} 'markdown' {'2.0.0'} 'tools' {'2.0.0';'2.0.1'} }
        foreach ($v in $versions) {
            $parts += "$PSScriptRoot/build/bundled/$id-$v.djp", "$PSScriptRoot/build/bundled/$id-$v.djp.sig"
        }
        if ($mode -eq 'album') {
            & "$PSScriptRoot/tools/album-runtime.ps1"
            $parts += "$PSScriptRoot/build/retrieval/album-vision-1.2.0.djp", "$PSScriptRoot/build/retrieval/album-licenses-1.2.0.djp"
        }
        $rich = $mode -in 'knowledge','markdown','settings','downloader','samba','album','clips','lan','picture','stash','assist','analyzer','storage','recorder'
        $binary=if($rich){'dj-plugin-service'}else{'dj-panel'}
        if ($rich) { $parts += "$target/release/view.dll" }
            $features=if ($sample) { "$mode,sample" } else { $mode }
            $data = Get-Content -Encoding UTF8 -LiteralPath $meta -Raw | ConvertFrom-Json
            if ($sample) {
                $stable = [version]$data.version
                $data.version = "$($stable.Major).$($stable.Minor).$($stable.Build + 1)"
                $data.summary += "  ·  $($data.version) 独立升级测试版"
            }
            if ($rich) {
                Invoke-DoujiaoUi $features
                $abi=(Get-FileHash -LiteralPath $kit).Hash.ToLowerInvariant()
                $deployed="$base/$runtime/dj_gpui_v1.dll"
                if ((Test-Path -LiteralPath $deployed) -and (Get-FileHash -LiteralPath $deployed).Hash -ne $abi) {
                    throw 'GPUI SDK mismatch. Build with the same UI SDK or release a compatible runtime.'
                }
                $data.runtime | Add-Member -NotePropertyName abi -NotePropertyValue $abi
            }
            $manifest="$PSScriptRoot/build/app-$id-$($data.version).json"
            [IO.File]::WriteAllText($manifest, ($data | ConvertTo-Json -Depth 5), [Text.UTF8Encoding]::new($false))
            Invoke-DoujiaoCargo build --release --locked -p $binary --bin $binary --no-default-features --features $features
            $output="$signed/$id-$($data.version).djn"
            $params=@("$PSScriptRoot/build/local.key",$manifest,"$target/release/$binary.exe",$output)+$parts
            Invoke-DoujiaoTool $pack $params | Out-Null
            Write-Host "Packaged  $output"
            if ($Plugin -eq 'all' -and !$sample) {
                Copy-Item -LiteralPath $output -Destination "$base/plugins/" -Force
                $files += "plugins/$([IO.Path]::GetFileName($output))"
            }
        }
    }
    if ($Plugin -ne 'all') { return }
    if (!$SkipTests) {
        Invoke-DoujiaoCargo test --locked --release --workspace --exclude dj-gpui --exclude dj-ui --exclude dj-plugin-window
        foreach ($mode in 'knowledge','markdown','settings','downloader','samba','album','clips','lan','picture','stash','assist','analyzer','storage','recorder') {
            Invoke-DoujiaoUi $mode 'test'
            if ($mode -ne 'knowledge') {
                Invoke-DoujiaoCargo test --release --locked -p dj-plugin-service --no-default-features --features $mode
            }
        }
        Invoke-DoujiaoCargo test --release --locked -p dj-panel --no-default-features --features tools
    }
    Copy-Item -LiteralPath README.md -Destination $base -Force
    # Include dependencies selected only by a non-default plugin. This is
    # metadata enumeration, never an all-features controller build.
    $releaseFeatures = ($modes.Values | ForEach-Object { "dj-plugin-service/$_","dj-plugin-window/$_" }) -join ','
    $deps = Invoke-DoujiaoCargo tree --locked -e normal --prefix none --workspace --features $releaseFeatures -f '{p} {l}'
    $depsLines = ($deps | Where-Object { $_ -notmatch '^dj-|xtask' } | ForEach-Object { $_ -replace ' \(\*\)$','' } | Sort-Object -Unique) -join "`r`n"
    $depsLines += "`r`nLiteRT-LM v0.21.0 C API 1.2.0 (Windows x64) Apache-2.0 - time-album/bundled/album-licenses-1.2.0.djp (ZIP)"
    [IO.File]::WriteAllText("$base/dependencies.txt", "$depsLines`r`n", [Text.UTF8Encoding]::new($false))
    Set-Content -LiteralPath "$base/version.txt" -Value (Get-Content -LiteralPath release-version.txt -Raw).Trim() -Encoding ascii -NoNewline
    $files += "$runtime/dj-ui.exe","$runtime/dj_gpui_v1.dll","$runtime/$stdlib","$runtime/ui.sig",'dj-core.exe' ,'README.md','dependencies.txt','version.txt'
    $sums = foreach ($file in $files) {
        $hash = Get-FileHash -LiteralPath "$base/$file" -Algorithm SHA256
        "$($hash.Hash)  $file"
    }
    $sums | Set-Content "$base/SHA256SUMS.txt" -Encoding ascii
    Invoke-DoujiaoTool $pack @("$PSScriptRoot/build/local.key",'--release',"$base/SHA256SUMS.txt","$base/SHA256SUMS.sig") | Out-Null
    $files += 'SHA256SUMS.sig'
    Invoke-DoujiaoTool "$base/dj-core.exe" @('--self-test','--batch') | Out-Null
    if (!$SkipTests) {
        & "$PSScriptRoot/tests/portable.ps1" -Base $base -Packages $signed
        $oldFixture = $env:DJ_PORTABLE_FIXTURE
        try {
            $env:DJ_PORTABLE_FIXTURE = "$base/dj-core.exe"
            Invoke-DoujiaoCargo test --manifest-path native/Cargo.toml --locked --target-dir $nativeTarget --test activation '--' --ignored
        } finally {
            $env:DJ_PORTABLE_FIXTURE = $oldFixture
        }
    }
    if ($StageOnly) { Write-Host "Staged  $base"; return }
    Add-Type -AssemblyName System.IO.Compression.FileSystem
    $tmp = "$export-$([guid]::NewGuid().ToString('N')).tmp"
    $zip = [IO.Compression.ZipFile]::Open($tmp,'Create')
    try {
        foreach ($file in $files + 'SHA256SUMS.txt') {
            [IO.Compression.ZipFileExtensions]::CreateEntryFromFile($zip,"$base/$file","$appName/$file") | Out-Null
        }
    } finally { $zip.Dispose() }
    Move-Item -LiteralPath $tmp -Destination "$export.zip" -Force
    $archiveHash = Get-FileHash -LiteralPath "$export.zip" -Algorithm SHA256
    $archiveHash
    if ($Online) {
        if (!$PluginTag) { $PluginTag = "plugins-$version" }
        $options = @('--base',$base,'--output',$dest,'--pack',$pack,'--tag',$PluginTag)
        if ($PluginMinHost) { $options += @('--min-host',$PluginMinHost) }
        if ($PreviousCatalog) { $options += @('--previous',$PreviousCatalog) }
        & py -3 -X utf8 -B tools/plugin_release.py @options
        if ($LASTEXITCODE -ne 0) { throw 'Online packaging failed.' }
        if ($Installer) {
            $onlineZip = "$dest/$appName-Online-win-x64.zip"
            $onlineHash = (Get-FileHash -LiteralPath $onlineZip).Hash
            & py -3 -X utf8 -B tools/installer/build.py $onlineZip --sha256 $onlineHash --output $dest
            if ($LASTEXITCODE -ne 0) { throw 'Online installer compilation failed.' }
        }
    }
    if ($Installer) {
        & py -3 -X utf8 -B tools/installer/build.py "$export.zip" --sha256 $archiveHash.Hash --output $dest
        if ($LASTEXITCODE -ne 0) { throw 'Installer compilation failed. The ZIP is still available.' }
    }
} finally {
    $env:DJ_VERIFY_KEY = $oldKey
    $env:Path = $oldPath
    $env:TMP = $oldTmp
    $env:TEMP = $oldTemp
    Pop-Location
}
