#!/bin/sh
# Builds the one-file Windows downloads from this Mac (or any OS with the .NET 8 SDK):
#   AirBridge-Windows-x64.exe     most PCs (Intel and AMD)
#   AirBridge-Windows-ARM64.exe   PCs with a Snapdragon or other ARM chip
# Each is a single self-contained AirBridge.exe (no .NET to install) that carries Pro mirroring's server. Not
# compressed on purpose: measured on Windows, a compressed one unpacks all of .NET into memory on every start (270-290 MB)
# where this one reads only what it uses (135-140 MB); the download is bigger instead. Run from
# Downloads, it installs itself for the user (AirBridge/Install.cs). No package identity: Phone/PackageIdentity.cs.
# Before shipping one, start it on a real Windows machine.
# Usage: tools/build_release_exe.sh [output folder] (default: ./dist)
set -e
cd "$(dirname "$0")/.."
OUT="${1:-$PWD/dist}"
mkdir -p "$OUT"
OUT="$(cd "$OUT" && pwd)"
for rid in x64 arm64; do
  if [ $rid = arm64 ]; then plat=ARM64; else plat=x64; fi
  work="$OUT/onefile-$rid"
  extras="$work/extras"
  rm -rf "$work"
  mkdir -p "$extras/ProMirror"
  cp AirBridge/ProMirror/* "$extras/ProMirror/"
  dotnet publish AirBridge/AirBridge.csproj -c Release -r win-$rid --self-contained true \
    -p:EnableWindowsTargeting=true -p:Platform=$plat -p:PublishSingleFile=true -p:IncludeNativeLibrariesForSelfExtract=true \
    -p:EnableCompressionInSingleFile=${COMPRESS:-false} -p:ExtrasDir="$extras" -o "$work/app" >/dev/null
  # An exe whose manifest names a package identity doesn't start at all without a signed package (13 Dec 2026).
  if LC_ALL=C grep -aq 'msix.v1' "$work/app/AirBridge.exe"; then echo "AirBridge.exe names a package identity: it won't start" >&2; exit 1; fi
  # The whole of .NET recompiled into one image made every start unpack 137 MB (3.3.0's hang).
  if LC_ALL=C grep -aq 'r2r.dll' "$work/app/AirBridge.exe"; then echo "AirBridge.exe carries a composite precompiled image" >&2; exit 1; fi
  cp "$work/app/AirBridge.exe" "$OUT/AirBridge-Windows-$plat.exe"
done
ls -l "$OUT"/AirBridge-Windows-*.exe
