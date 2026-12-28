#!/bin/bash
# Linux: target/package/Heyra.AppImage, one file to download and open.
set -euo pipefail
cd "$(dirname "$0")/.."
DIR=target/Heyra.AppDir
rm -rf "$DIR" && mkdir -p "$DIR/usr/bin" target/package
cp target/release/heyra "$DIR/usr/bin/heyra"
strip "$DIR/usr/bin/heyra"
cp packaging/heyra.desktop "$DIR/heyra.desktop"
cp packaging/heyra.png "$DIR/heyra.png"
ln -s usr/bin/heyra "$DIR/AppRun"
TOOL=target/appimagetool
[[ -x $TOOL ]] || { curl -fsSLo "$TOOL" https://github.com/AppImage/appimagetool/releases/download/1.9.0/appimagetool-x86_64.AppImage && chmod +x "$TOOL"; }
ARCH=x86_64 APPIMAGE_EXTRACT_AND_RUN=1 "$TOOL" "$DIR" target/package/Heyra.AppImage
