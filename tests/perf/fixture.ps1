#requires -Version 7.2
# Prepare a private pair-only fixture using the same controllers as the release ZIP.
param(
    [Parameter(Mandatory)][string]$Destination,
    [Parameter(Mandatory)][string]$Engine,
    [Parameter(Mandatory)][string]$Pack,
    [string]$ControllerDir,
    [string]$Core
)
$ErrorActionPreference='Stop'
$root=Split-Path -Parent (Split-Path -Parent $PSScriptRoot)
if(!$Core){$Core="$root/dist/dj-core-preview6.exe"}
if(!$ControllerDir){$ControllerDir="$root/dist/Preview6-Packages"}
$rt="$Destination/runtime/1.0.0"
New-Item -ItemType Directory -Path $rt,"$Destination/plugins" -Force|Out-Null
Copy-Item -LiteralPath $Core -Destination "$Destination/dj-core.exe" -Force
Copy-Item -LiteralPath $Engine -Destination "$rt/dj-ui.exe" -Force
& $Pack "$root/build/local.key" --runtime $rt 1.0.0
if ($LASTEXITCODE -ne 0){throw 'Unable to sign measurement runtime'}
foreach ($id in 'dev-toys','file-workspace'){
    Copy-Item -LiteralPath "$ControllerDir/$id-2.1.0.djn" -Destination "$Destination/plugins" -Force
    $copy=Get-FileHash "$Destination/plugins/$id-2.1.0.djn"
    if($copy.Hash -ne (Get-FileHash "$ControllerDir/$id-2.1.0.djn").Hash){throw "Controller mismatch $id"}
}
if((Get-ChildItem "$Destination/plugins" -Filter '*.djn').Count -ne 2){throw 'Use a clean measurement directory'}
