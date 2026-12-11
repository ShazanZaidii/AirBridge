#!/bin/bash
# Builds AirBridge-Linux-<arch>.AppImage from a release build. Run on Linux (x86_64 or aarch64):
#   CARGO_TARGET_DIR=... packaging/appimage.sh [out-dir]
# The AppImage carries the program and the few libraries a desktop may lack; glibc, the graphics stack, PipeWire,
# D-Bus and the X11/Wayland client libraries come from the system (they must match its services).
# Needs curl and file (appimagetool uses it).
set -euo pipefail
cd "$(dirname "$0")/.."
ARCH=$(uname -m)
OUT=${1:-$PWD/dist}
TARGET=${CARGO_TARGET_DIR:-$PWD/target}
TOOLS=${TOOLS_DIR:-$HOME/.cache/airbridge-appimage}
mkdir -p "$OUT" "$TOOLS"

cargo build --release
BIN="$TARGET/release/airbridge"

# appimagetool (static runtime: works without FUSE 2 on new distros too).
TOOL="$TOOLS/appimagetool-$ARCH.AppImage"
if [ ! -x "$TOOL" ]; then
  curl -fsSL -o "$TOOL" "https://github.com/AppImage/appimagetool/releases/download/continuous/appimagetool-$ARCH.AppImage"
  chmod +x "$TOOL"
fi

APPDIR=$(mktemp -d)/AirBridge.AppDir
mkdir -p "$APPDIR/usr/bin" "$APPDIR/usr/share/applications" "$APPDIR/usr/share/icons/hicolor/256x256/apps" "$APPDIR/usr/share/metainfo"
install -m755 "$BIN" "$APPDIR/usr/bin/airbridge"
install -m644 crates/app/assets/icon-256.png "$APPDIR/usr/share/icons/hicolor/256x256/apps/airbridge.png"
cp crates/app/assets/icon-256.png "$APPDIR/airbridge.png"
cat > "$APPDIR/usr/share/applications/airbridge.desktop" <<'DESK'
[Desktop Entry]
Type=Application
Name=AirBridge
GenericName=Device bridge
Comment=Clipboard, files, one keyboard and mouse, calls and screens across your devices
Exec=airbridge
Icon=airbridge
Terminal=false
Categories=Network;Utility;
Keywords=phone;android;clipboard;mirror;share;keyboard;mouse;airdrop;
StartupNotify=true
StartupWMClass=airbridge
X-AppImage-Name=AirBridge
DESK
cp "$APPDIR/usr/share/applications/airbridge.desktop" "$APPDIR/airbridge.desktop"
cp packaging/dev.airbridge.AirBridge.metainfo.xml "$APPDIR/usr/share/metainfo/"
cat > "$APPDIR/AppRun" <<'RUN'
#!/bin/sh
HERE="$(dirname "$(readlink -f "$0")")"
exec "$HERE/usr/bin/airbridge" "$@"
RUN
chmod +x "$APPDIR/AppRun"

NAME="AirBridge-Linux-$ARCH.AppImage"
ARCH=$ARCH "$TOOL" --appimage-extract-and-run --no-appstream "$APPDIR" "$OUT/$NAME" >/dev/null
rm -rf "$(dirname "$APPDIR")"
echo "$OUT/$NAME"
