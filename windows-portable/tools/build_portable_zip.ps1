# Builds portable self-contained Windows ZIP archives:
#   dist/AirBridge-Windows-x64-portable.zip
#   dist/AirBridge-Windows-ARM64-portable.zip
#
# Usage:
#   powershell -ExecutionPolicy Bypass -File windows\tools\build_portable_zip.ps1
#   powershell -ExecutionPolicy Bypass -File windows\tools\build_portable_zip.ps1 -OutDir D:\out -Arch x64
param(
    [string]$OutDir = "",
    [string[]]$Arch = @("x64", "arm64")
)

$ErrorActionPreference = "Stop"
$winRoot = Resolve-Path (Join-Path $PSScriptRoot "..")
if ([string]::IsNullOrWhiteSpace($OutDir)) {
    $OutDir = Join-Path $winRoot "dist"
}
New-Item -ItemType Directory -Force -Path $OutDir | Out-Null
$OutDir = (Resolve-Path $OutDir).Path

$portableNote = @"
AirBridge Portable (Windows)
============================

- Run AirBridge.exe directly from the extracted folder (no installation required).
- All settings, logs, cache, ProMirror data, and received files are stored in .\data\
  (received transfers go to .\data\Transfers\).
- Nothing is written to the Windows registry, Start menu, Desktop, or SendTo.
- To update, close AirBridge and replace the program files while keeping .\data\.

Security note:
  .\data\peers.json stores pairing keys as plain base64 (without Windows DPAPI)
  so this folder can be moved between PCs or run from a USB drive. Protect the folder
  accordingly (e.g., encrypted drive).
"@

foreach ($rid in $Arch) {
    $r = $rid.ToLowerInvariant()
    if ($r -eq "arm64") { $plat = "ARM64" }
    elseif ($r -eq "x64") { $plat = "x64" }
    elseif ($r -eq "x86") { $plat = "x86" }
    else { throw "Unsupported arch: $rid (expected x64, arm64, or x86)" }

    $work = Join-Path $OutDir "portable-$r"
    $stage = Join-Path $work "AirBridge"
    $zipPath = Join-Path $OutDir "AirBridge-Windows-$plat-portable.zip"

    if (Test-Path $work) { Remove-Item -Recurse -Force $work }
    if (Test-Path $zipPath) { Remove-Item -Force $zipPath }
    New-Item -ItemType Directory -Force -Path $stage | Out-Null

    Write-Host "== Publishing AirBridge portable ($plat / win-$r) =="
    dotnet publish (Join-Path $winRoot "AirBridge\AirBridge.csproj") `
        -c Release -r "win-$r" --self-contained true `
        -p:EnableWindowsTargeting=true `
        -p:Platform=$plat `
        -p:PublishSingleFile=false `
        -o $stage
    if ($LASTEXITCODE -ne 0) { throw "dotnet publish failed for win-$r" }

    $exePath = Join-Path $stage "AirBridge.exe"
    if (-not (Test-Path $exePath)) { throw "Missing AirBridge.exe in $stage" }

    # Ensure no MSIX package identity leaked into the exe manifest.
    $exeBytes = [System.IO.File]::ReadAllBytes($exePath)
    $ascii = [System.Text.Encoding]::ASCII.GetString($exeBytes)
    if ($ascii.Contains("msix.v1")) {
        throw "AirBridge.exe contains msix.v1 package identity and will not start unpackaged"
    }

    $scrcpyJar = Join-Path $stage "ProMirror\scrcpy-server-v5.0.1"
    if (-not (Test-Path $scrcpyJar)) { throw "Missing ProMirror\scrcpy-server-v5.0.1 in $stage" }

    New-Item -ItemType Directory -Force -Path (Join-Path $stage "data\Transfers") | Out-Null
    [System.IO.File]::WriteAllText((Join-Path $stage "PORTABLE.txt"), $portableNote, [System.Text.UTF8Encoding]::new($false))

    Write-Host "== Creating $zipPath =="
    Compress-Archive -Path $stage -DestinationPath $zipPath -CompressionLevel Optimal
    Get-Item $zipPath | Select-Object Name, Length
}
