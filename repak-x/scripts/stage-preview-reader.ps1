# Stage only the game reader from the version used to test the app's generator hooks.
param([Parameter(Mandatory)][string]$DataDir)
$ErrorActionPreference = 'Stop'
# Windows PowerShell 5.1 keeps ZipArchive in System.IO.Compression, which the FileSystem assembly does not load
Add-Type -AssemblyName System.IO.Compression, System.IO.Compression.FileSystem
$asset = 'repakxtra-preview-reader-v23.zip'
$hash = '7d6115b2fe1744dfd65e2f206acce872c975bc14d3ea0712d1f669b6f9799339'
$archive = $env:REPAKXTRA_READER_ARCHIVE
if (!$archive) {
    $archive = Join-Path $PSScriptRoot "..\..\dist\preview-kit\$asset"
    if (!(Test-Path -LiteralPath $archive -PathType Leaf) -or (Get-FileHash -LiteralPath $archive).Hash -ne $hash) {
        New-Item -ItemType Directory -Force -Path (Split-Path $archive) | Out-Null
        $part = "$archive.$([guid]::NewGuid()).part"
        try {
            Invoke-WebRequest -UseBasicParsing "https://github.com/cablemp5/repak-xtra/releases/download/preview-reader-v23/$asset" -OutFile $part
            if ((Get-FileHash -LiteralPath $part).Hash -ne $hash) { throw 'Unexpected preview reader archive.' }
            Move-Item -LiteralPath $part -Destination $archive -Force # Windows PowerShell 5.1 has no 3-argument File.Move
        } finally { [IO.File]::Delete($part) }
    }
}
$root = Join-Path (Resolve-Path -LiteralPath $DataDir).Path 'preview-reader'
foreach ($excluded in 'repak','mappings','natives\oo2core*','ueformat','uassettool','python\Lib\site-packages\numpy*','previews\blender_server.py') {
    if (Test-Path -Path (Join-Path ([WildcardPattern]::Escape($root)) $excluded)) { throw "Stale preview reader includes $excluded" }
}
$stream = [IO.File]::OpenRead($archive)
try {
    if ((Get-FileHash -InputStream $stream -Algorithm SHA256).Hash -ne $hash) { throw 'Unexpected preview reader archive.' }
    $stream.Position = 0
    $zip = [IO.Compression.ZipArchive]::new($stream)
    try {
        foreach ($entry in $zip.Entries) {
            # The app supplies UAssetTool. Blender uses its own optional kit and importer.
            if ($entry.FullName -match '^(repak/|mappings/|natives/oo2core[^/]*|ueformat/|uassettool/|python/Lib/site-packages/numpy|previews/blender_server\.py)') { continue }
            $file = Join-Path $root $entry.FullName
            [IO.Directory]::CreateDirectory([IO.Path]::GetDirectoryName($file)) | Out-Null
            [IO.Compression.ZipFileExtensions]::ExtractToFile($entry, $file, $true)
        }
    } finally { $zip.Dispose() }
} finally { $stream.Dispose() }
foreach ($required in 'kit.json','previews\mod_previews.py','python\python.exe','cue4export\Cue4Export.exe','vgmstream\vgmstream-cli.exe','LICENSES.md') {
    if (!(Test-Path -LiteralPath (Join-Path $root $required) -PathType Leaf)) { throw "Preview reader missing $required" }
}
