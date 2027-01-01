# Stage the recent game mappings of src\data\mappings.txt (each line: Git blob hash, file name), kept in target\mappings between builds.
param([Parameter(Mandatory)][string]$DataDir)
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
$kept = Join-Path $PSScriptRoot '..\..\target\mappings'
$to = Join-Path (Resolve-Path -LiteralPath $DataDir).Path 'mappings'
if (Test-Path -LiteralPath $to) { Remove-Item -LiteralPath $to -Recurse -Force }
New-Item -ItemType Directory -Force -Path $kept, $to | Out-Null
function Test-Mapping([string]$File, [string]$Hash) {
    if (!(Test-Path -LiteralPath $File -PathType Leaf)) { return $false }
    $bytes = [IO.File]::ReadAllBytes($File)
    $sha = [Security.Cryptography.SHA1]::Create()
    try {
        $head = [Text.Encoding]::ASCII.GetBytes("blob $($bytes.Length)`0")
        [void]$sha.TransformBlock($head, 0, $head.Length, $null, 0)
        [void]$sha.TransformFinalBlock($bytes, 0, $bytes.Length)
        return [BitConverter]::ToString($sha.Hash).Replace('-', '') -eq $Hash
    } finally { $sha.Dispose() }
}
foreach ($line in Get-Content -LiteralPath (Join-Path $PSScriptRoot '..\src\data\mappings.txt')) {
    $hash, $name = $line -split ' ', 2
    $file = Join-Path $kept $name
    if (!(Test-Mapping $file $hash)) {
        $part = "$file.$([guid]::NewGuid()).part"
        try {
            Invoke-WebRequest -UseBasicParsing "https://raw.githubusercontent.com/SpaceDepot/rivals-depot/main/usmap/$name" -OutFile $part
            if (!(Test-Mapping $part $hash)) { throw "Unexpected mappings: $name" }
            Move-Item -LiteralPath $part -Destination $file -Force
        } finally { [IO.File]::Delete($part) }
    }
    Copy-Item -LiteralPath $file -Destination $to
}
