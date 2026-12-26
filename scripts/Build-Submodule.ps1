$ErrorActionPreference = "Stop"

$rootPath = Resolve-Path "$PSScriptRoot/.."
Set-Location $rootPath

# Paths
$projectPath = Join-Path $rootPath "UAssetToolRivals\src\UAssetTool\UAssetToolNative.csproj"
$targetSidecarPath = Join-Path $rootPath "target\uassettool\UAssetTool.dll"
$targetDir = Split-Path $targetSidecarPath -Parent

# Validation
if (-not (Test-Path $projectPath)) {
    Write-Error "Could not find UAssetTool project at: $projectPath"
    Write-Host "Make sure the submodule is initialized: .\scripts\Init-Submodule.ps1" -ForegroundColor Yellow
    exit 1
}

Write-Host "--- BUILDING UASSETTOOL SIDECAR ---" -ForegroundColor Cyan
Write-Host "Project: $projectPath"
Write-Host "Output:  $targetSidecarPath"

# Check for dotnet
if (-not (Get-Command "dotnet" -ErrorAction SilentlyContinue)) {
    Write-Error "The 'dotnet' command is not found. Please install the .NET SDK."
    exit 1
}

# The native link step calls vswhere.exe by bare name, and the Visual Studio Installer folder is normally not on PATH
$vsInstaller = Join-Path ${env:ProgramFiles(x86)} "Microsoft Visual Studio\Installer"
if (Test-Path (Join-Path $vsInstaller "vswhere.exe")) { $env:PATH = "$vsInstaller;$env:PATH" }

# A failed publish must never pick up a DLL left by a previous run.
$output = Join-Path $targetDir ([Guid]::NewGuid().ToString('N'))
Write-Host "`nRunning dotnet publish..." -ForegroundColor Cyan
try {
    dotnet publish $projectPath `
        -c Release `
        -r win-x64 `
        -o $output
    if ($LASTEXITCODE -ne 0) { throw "UAssetTool publish failed (exit $LASTEXITCODE)." }
    $builtDll = Join-Path $output "UAssetTool.dll"
    if (-not (Test-Path -LiteralPath $builtDll -PathType Leaf)) { throw "Missing output library at $builtDll" }

    # The standalone DLL and a patched command line are no longer a matched pair.
    foreach ($dir in 'uassettool', 'uassettool-cli') {
        $stamp = Join-Path $rootPath "target\$dir\UAssetTool.source"
        if (Test-Path -LiteralPath $stamp) { Remove-Item -LiteralPath $stamp -Force }
    }
    Copy-Item -LiteralPath $builtDll -Destination $targetSidecarPath -Force
    Write-Host "SUCCESS! Sidecar updated." -ForegroundColor Green
} finally {
    if (Test-Path -LiteralPath $output) { Remove-Item -LiteralPath $output -Recurse -Force }
}
