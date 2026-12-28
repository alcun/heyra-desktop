#!/bin/zsh
# Mac: target/package/Heyra.dmg from target/Heyra.app: open it, drag Heyra to Applications.
set -e
cd "$(dirname "$0")/.."
DIR=$(mktemp -d)
mkdir -p target/package
ditto target/Heyra.app "$DIR/Heyra.app"
ln -s /Applications "$DIR/Applications"
hdiutil create -volname Heyra -srcfolder "$DIR" -fs HFS+ -format UDZO -ov target/package/Heyra.dmg
