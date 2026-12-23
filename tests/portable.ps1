#requires -Version 5.1
param(
    [Parameter(Mandatory)][string]$Base,
    [Parameter(Mandatory)][string]$Packages,
    [string]$UiOnlyUpgrade
)
$ErrorActionPreference = 'Stop'
$Base = (Resolve-Path -LiteralPath $Base).Path
$Packages = (Resolve-Path -LiteralPath $Packages).Path
$core = Join-Path $Base 'dj-core.exe'
$priorData = $env:LOCALAPPDATA
$oldRoaming=$env:APPDATA
$sandbox = Join-Path ([IO.Path]::GetTempPath()) ('dj-native-'+[guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $sandbox | Out-Null
$env:LOCALAPPDATA = $sandbox
$env:APPDATA = "$sandbox/Roaming"
$profile = 'trial-'+[guid]::NewGuid().ToString('N').Substring(0,12)
function Invoke-DoujiaoFixture {
    $prev = $ErrorActionPreference
    $ErrorActionPreference = 'Continue'
    try {
        $result = & $core --profile $profile --batch @args 2>&1 | Out-String
        if ($LASTEXITCODE -ne 0) {throw "$args failed with $LASTEXITCODE. $result"}
        $result
    } finally {
        $ErrorActionPreference = $prev
    }
}
function Assert-DoujiaoRejected {
    $prev = $ErrorActionPreference
    $ErrorActionPreference = 'Continue'
    try {
        $unused = & $core --profile $profile --batch @args 2>&1 | Out-String
        if ($LASTEXITCODE -eq 0) {throw "Unexpected success $args"}
    } finally {
        $ErrorActionPreference = $prev
    }
}
function ConvertTo-HashtableCompat {
    param([Parameter(ValueFromPipeline)]$InputObject)
    if ($null -eq $InputObject) { return $null }
    if ($InputObject -is [Collections.IEnumerable] -and $InputObject -isnot [string]) {
        $arr = @()
        foreach ($item in $InputObject) { $arr += ,(ConvertTo-HashtableCompat $item) }
        return $arr
    }
    if ($InputObject -is [Management.Automation.PSCustomObject]) {
        $map = @{}
        foreach ($prop in $InputObject.PSObject.Properties) {
            $map[$prop.Name] = ConvertTo-HashtableCompat $prop.Value
        }
        return $map
    }
    return $InputObject
}
function Get-DoujiaoInstalled {
    $index = "$sandbox/Doujiao2/profiles/$profile/native-v1/apps.json"
    $obj = Get-Content -Raw -Encoding UTF8 -LiteralPath $index | ConvertFrom-Json
    ConvertTo-HashtableCompat $obj
}
try {
    $hostHash = (Get-FileHash $core).Hash
    # Only this temporary copy is mutated. A missing or altered engine must not trigger a controller.
    $standalone="$sandbox/isolated"
    $runtime="$standalone/runtime/2.2.2"
    New-Item -Path $runtime -ItemType Directory | Out-Null
    $chosen=(Get-ChildItem -LiteralPath "$Base/plugins" -Filter 'file-workspace-*.djn'|Select-Object -First 1).FullName
    $testExe="$standalone/dj-core.exe"
    Copy-Item -LiteralPath $core -Destination $testExe
    $original=$core
    $core=$testExe
    try {
        Assert-DoujiaoRejected --install $chosen
        Copy-Item -LiteralPath "$Base/runtime/2.2.2/ui.sig" -Destination "$runtime/ui.sig"
        Set-Content -LiteralPath "$runtime/dj-ui.exe" -Value "Invalid" -Encoding ascii
        Assert-DoujiaoRejected --install $chosen
        Copy-Item -Path "$Base/runtime/2.2.2/*" -Destination $runtime -Force
        Set-Content -LiteralPath "$runtime/dj_gpui_v1.dll" -Value "Invalid" -Encoding ascii
        Assert-DoujiaoRejected --install $chosen
        if (Test-Path -LiteralPath "$sandbox/Doujiao2/profiles/$profile/native-v1/apps.json"){throw 'Bad renderer did not block install'}
        Write-Host 'Missing / altered runtime does not change installed state PASS'
    } finally { $core=$original }
    $seen = @{}
    $packagesToTest = Get-ChildItem "$Base/plugins" -File -Filter '*.djn'
    if ($packagesToTest.Count -ne 16) { throw 'Expected sixteen bundled packages' }
    foreach ($pkg in $packagesToTest) {
        $id = $pkg.BaseName -replace '-\d+\.\d+\.\d+$',''
        Invoke-DoujiaoFixture --install $pkg.FullName | Out-Null
        Invoke-DoujiaoFixture --check-app $id | Out-Null
        Invoke-DoujiaoFixture --check-ui $id | Out-Null
        if ((Get-DoujiaoInstalled).Count -ne 1) {throw 'Unrequested app installed'}
        if ($id -eq 'settings') {
            Assert-DoujiaoRejected --disable $id
            Assert-DoujiaoRejected --uninstall $id
            Invoke-DoujiaoFixture --check-ui $id | Out-Null
            Write-Host 'settings protected against disable and uninstall PASS'
            $seen[$id] = $true
            $profile += '-apps'
            continue
        }
        Invoke-DoujiaoFixture --disable $id | Out-Null
        Assert-DoujiaoRejected --check-app $id
        Invoke-DoujiaoFixture --enable $id | Out-Null
        Invoke-DoujiaoFixture --uninstall $id | Out-Null
        if ((Get-DoujiaoInstalled).Count -ne 0) {throw 'Uninstall failed'}
        $seen[$id] = $true
        Write-Host "$id isolated install / check / native UI / disable / enable / remove PASS"
    }
    $profile += '-full'
    Invoke-DoujiaoFixture --init | Out-Null
    if ((Get-DoujiaoInstalled).Count -ne 16) {throw 'First load catalog incomplete'}
    $root = "$sandbox/Doujiao2/profiles/$profile"
    $kb = (Get-ChildItem "$root/native-v1/apps/knowledge-base" -Filter 'app.exe' -Recurse | Select-Object -First 1).FullName
    $kbHash = (Get-FileHash $kb).Hash
    $marker = Join-Path $root 'uninstall-keep.txt'
    Set-Content -LiteralPath $marker -Value 'retain'
    $engine=Join-Path $Base 'runtime/2.2.2/dj-ui.exe'
    $runtimeHash=(Get-FileHash -LiteralPath $engine).Hash
    $verifiedUiOnly = $false
    foreach ($id in 'dev-toys','file-workspace','knowledge-base','markdown-editor','settings','video-downloader','samba-manager','time-album','clipboard-history','lan-transfer','image-editor','drop-shelf','remote-assist','video-analyzer','object-storage','screen-recorder') {
        $prior=(Get-DoujiaoInstalled)[$id].current.version
        $parsed = [version]$prior
        $next = "$($parsed.Major).$($parsed.Minor).$($parsed.Build + 1)"
        $sample=Join-Path $Packages "$id-$next.djn"
        if (!(Test-Path $sample)) {continue}
        $other=if ($id -eq 'dev-toys') {'file-workspace'} else {'dev-toys'}
        $peer="$root/native-v1/apps/$other/$((Get-DoujiaoInstalled)[$other].current.version)/app.exe"
        $peerHash=(Get-FileHash -LiteralPath $peer).Hash
        $priorHash=(Get-FileHash -LiteralPath "$root/native-v1/apps/$id/$prior/app.exe").Hash
        $view="$root/native-v1/apps/$id/$prior/view.dll"
        $priorApi = (Get-DoujiaoInstalled)[$id].current.api
        if ($priorApi -eq 3) {
            $viewHash=(Get-FileHash -LiteralPath $view).Hash
        }
        Invoke-DoujiaoFixture --upgrade $sample | Out-Null
        if ((Get-DoujiaoInstalled)[$id].current.api -eq 3 -and
           (Get-FileHash -LiteralPath "$root/native-v1/apps/$id/$next/view.dll").Hash -eq $viewHash) {throw 'UI module was not changed'}
        Invoke-DoujiaoFixture --check-app $id | Out-Null
        Invoke-DoujiaoFixture --check-ui $id | Out-Null
        if ((Get-DoujiaoInstalled)[$id].current.version -ne $next) {throw 'Upgrade failed'}
        $nextHash = (Get-FileHash -LiteralPath "$root/native-v1/apps/$id/$next/app.exe").Hash
        if ($id -eq $UiOnlyUpgrade) {
            if ($priorApi -ne 3 -or (Get-DoujiaoInstalled)[$id].current.api -ne 3) { throw 'A UI-only upgrade requires two signed API 3 views' }
            if ($nextHash -ne $priorHash) { throw 'UI-only upgrade unexpectedly changed the controller' }
            $verifiedUiOnly = $true
            Write-Host "$id UI-only upgrade changed the signed view and retained the controller PASS"
        } elseif ($nextHash -eq $priorHash) { throw 'Sample has not replaced the actual controller' }
        Invoke-DoujiaoFixture --rollback $id | Out-Null
        if ((Get-DoujiaoInstalled)[$id].current.api -eq 3 -and
           (Get-FileHash -LiteralPath $view).Hash -ne $viewHash) {throw 'UI module not restored'}
        if ((Get-DoujiaoInstalled)[$id].current.version -ne $prior){throw 'Rollback failed'}
        $tampered="$sandbox/$id-altered.djn"
        Copy-Item -LiteralPath $sample -Destination $tampered
        $stream=[IO.File]::OpenWrite($tampered)
        try {$stream.SetLength($stream.Length-1)} finally {$stream.Dispose()}
        Assert-DoujiaoRejected --upgrade $tampered
        Invoke-DoujiaoFixture --check-ui $id | Out-Null
        if ((Get-FileHash -LiteralPath $peer).Hash -ne $peerHash -or (Get-FileHash -LiteralPath $engine).Hash -ne $runtimeHash -or (Get-FileHash -LiteralPath "$root/native-v1/apps/$id/$prior/app.exe").Hash -ne $priorHash) {throw 'Unrelated program or engine changed'}
        Write-Host "$id actual binary upgrade / rollback / corrupt update rejection / unchanged peer and renderer PASS"
    }
    if ($UiOnlyUpgrade -and !$verifiedUiOnly) { throw "Missing UI-only upgrade fixture for $UiOnlyUpgrade" }
    Invoke-DoujiaoFixture --uninstall markdown-editor | Out-Null
    Invoke-DoujiaoFixture --init | Out-Null
    Invoke-DoujiaoFixture --verify | Out-Null
    if ((Get-DoujiaoInstalled).ContainsKey('markdown-editor')) {throw 'Removed app came back'}
    if ((Get-FileHash $core).Hash -ne $hostHash -or (Get-FileHash $kb).Hash -ne $kbHash -or !(Test-Path $marker)) {
        throw 'Another application, host or data file was changed'
    }
    Write-Host 'Host and knowledge binary hashes stable; data retained PASS'
} finally {
    $env:LOCALAPPDATA = $priorData
    $env:APPDATA=$oldRoaming
    $actual = (Resolve-Path -LiteralPath $sandbox).Path
    $temporaryRoot = [IO.Path]::GetFullPath([IO.Path]::GetTempPath()).TrimEnd('\')
    if ((Split-Path -Parent $actual) -eq $temporaryRoot -and (Split-Path -Leaf $actual) -match '^dj-native-[a-f0-9]{32}$') {
        Remove-Item -LiteralPath $actual -Force -Recurse
    }
}
