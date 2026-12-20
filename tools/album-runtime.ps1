# Full archive from https://github.com/google-ai-edge/LiteRT-LM/releases/tag/v0.21.0
# No executable code or model is downloaded at run time.
$ErrorActionPreference = 'Stop'
$dir = Join-Path $PSScriptRoot '../build/retrieval'
New-Item -ItemType Directory -Force -Path $dir | Out-Null
$archive = Join-Path $dir 'native.zip'
$hash = '798d425d570e70a2d505e64e22658cd7791cbc449259e2b40b15c0268faf03b7'
if (!(Test-Path -LiteralPath $archive)) {
    $part = "$archive.part"
    Invoke-WebRequest -UseBasicParsing -Uri 'https://github.com/google-ai-edge/LiteRT-LM/releases/download/v0.21.0/litert_lm_c_api-1.2.0.zip' -OutFile $part
    if ((Get-FileHash -LiteralPath $part).Hash -ne $hash) { throw 'LiteRT-LM archive checksum failed' }
    Move-Item -LiteralPath $part -Destination $archive
}
if ((Get-FileHash -LiteralPath $archive).Hash -ne $hash) { throw 'LiteRT-LM archive checksum failed' }
Add-Type -AssemblyName System.IO.Compression.FileSystem
$src = [IO.Compression.ZipFile]::OpenRead($archive)
try {
    $dll = Join-Path $dir 'album-vision-1.2.0.djp'
    [IO.Compression.ZipFileExtensions]::ExtractToFile($src.GetEntry('lib/windows_x86_64/bin/litert-lm.dll'), $dll, $true)
    if ((Get-FileHash -LiteralPath $dll).Hash -ne 'e5afec834fdc71f57fa14bea29db90725aa0b0b8ad80bed74a2d74402c507f18') { throw 'LiteRT-LM Windows x64 checksum failed' }
    $out = [IO.File]::Create((Join-Path $dir 'album-licenses-1.2.0.djp'))
    try {
        $zip = [IO.Compression.ZipArchive]::new($out,[IO.Compression.ZipArchiveMode]::Create)
        try {
            foreach ($item in $src.Entries) {
                if (($item.FullName -eq 'LICENSE' -or $item.FullName -like 'licenses/*') -and $item.Name) {
                    $entry = $zip.CreateEntry($item.FullName)
                    $entry.LastWriteTime = $item.LastWriteTime
                    $inputStream = $item.Open()
                    $targetStream = $entry.Open()
                    try { $inputStream.CopyTo($targetStream) }
                    finally { $targetStream.Dispose(); $inputStream.Dispose() }
                }
            }
        } finally { $zip.Dispose() }
    } finally { $out.Dispose() }
} finally { $src.Dispose() }
