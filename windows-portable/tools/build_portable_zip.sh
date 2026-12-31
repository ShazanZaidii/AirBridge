#!/bin/sh
# Builds portable self-contained Windows ZIP archives from any OS with the .NET 8 SDK:
#   AirBridge-Windows-x64-portable.zip
#   AirBridge-Windows-ARM64-portable.zip
# Usage: tools/build_portable_zip.sh [output folder] (default: ./dist)
set -e
cd "$(dirname "$0")/.."
OUT="${1:-$PWD/dist}"
mkdir -p "$OUT"
OUT="$(cd "$OUT" && pwd)"

for rid in x64 arm64; do
  if [ "$rid" = arm64 ]; then plat=ARM64; else plat=x64; fi
  work="$OUT/portable-$rid"
  stage="$work/AirBridge"
  zip="$OUT/AirBridge-Windows-$plat-portable.zip"
  rm -rf "$work" "$zip"
  mkdir -p "$stage"

  dotnet publish AirBridge/AirBridge.csproj -c Release -r "win-$rid" --self-contained true \
    -p:EnableWindowsTargeting=true -p:Platform="$plat" -p:PublishSingleFile=false \
    -o "$stage" >/dev/null

  if LC_ALL=C grep -aq 'msix.v1' "$stage/AirBridge.exe"; then
    echo "AirBridge.exe names a package identity: it won't start" >&2
    exit 1
  fi
  test -f "$stage/ProMirror/scrcpy-server-v5.0.1"

  mkdir -p "$stage/data/Transfers"
  cat > "$stage/PORTABLE.txt" <<'EOF'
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
EOF

  (cd "$work" && zip -qry "$zip" AirBridge)
done
ls -l "$OUT"/AirBridge-Windows-*-portable.zip
