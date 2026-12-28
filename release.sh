#!/bin/zsh
# Release every system at once. The Windows and Linux files are the ones CI built from this
# very commit; the Mac app is tested, built, signed, notarized and stapled here. Then one
# GitHub release with all of them, and the Homebrew cask bumped. Needs: CI's Windows and
# Linux jobs passed on this commit, a Developer ID Application certificate, notarytool credentials saved as "heyra" (xcrun notarytool store-credentials heyra ...),
# gh logged in, and the tap checked out at ../homebrew-tap.
set -e
cd "$(dirname "$0")"
VERSION=$(awk -F'"' '/^version/ {print $2; exit}' Cargo.toml)
TAP=../homebrew-tap/Casks/heyra.rb
[[ -z $(git status --porcelain) ]] || { echo "commit first"; exit 1; }
[[ $(git branch --show-current) == main ]] || { echo "release from main"; exit 1; }

git push -q origin main
OUT=$(mktemp -d)
RUN=$(gh run list --workflow CI --commit "$(git rev-parse HEAD)" --limit 10 --json databaseId --jq ".[].databaseId" | while read -r id; do
  PASSED=$(gh run view "$id" --json jobs --jq '[.jobs[] | select((.name == "windows" or .name == "linux") and .conclusion == "success")] | length')
  if [[ "$PASSED" == 2 ]]; then echo "$id"; break; fi
done)
[[ -n "$RUN" ]] || { echo "CI's Windows and Linux jobs haven't passed on this commit yet: gh run watch"; exit 1; }
gh run download "$RUN" --name windows --name linux --dir "$OUT/ci"
SETUP=$(find "$OUT/ci" -name HeyraSetup.exe) APPIMAGE=$(find "$OUT/ci" -name Heyra.AppImage)
[[ -f "$SETUP" && -f "$APPIMAGE" ]] || { echo "CI's Windows or Linux file is missing"; exit 1; }

# CI's Mac job runs these too, but GitHub is often out of Macs, so the release counts on
# this one. The second line uses the real clipboard, and puts back what was on it.
cargo test --release --locked
cargo test --release --locked -- --ignored puts_back_every_kind
HEYRA_SIGN="${HEYRA_SIGN:-Developer ID Application}" ./bundle.sh
ditto -c -k --keepParent target/Heyra.app "$OUT/Heyra.zip"
# Notarize; without saved credentials, stop (HEYRA_UNNOTARIZED=1 publishes anyway).
if xcrun notarytool history --keychain-profile heyra >/dev/null 2>&1; then
  xcrun notarytool submit "$OUT/Heyra.zip" --keychain-profile heyra --wait | tee "$OUT/notary.txt"
  grep -q "status: Accepted" "$OUT/notary.txt" || { echo "Apple didn't accept it; nothing published"; exit 1; }
  xcrun stapler staple target/Heyra.app
  rm "$OUT/Heyra.zip"
  ditto -c -k --keepParent target/Heyra.app "$OUT/Heyra.zip"
  spctl --assess --type execute -v target/Heyra.app
  # The disk image is notarized too, so opening it asks nothing.
  ./packaging/dmg.sh
  codesign --force --timestamp --sign "${HEYRA_SIGN:-Developer ID Application}" target/package/Heyra.dmg
  xcrun notarytool submit target/package/Heyra.dmg --keychain-profile heyra --wait | tee "$OUT/notary-dmg.txt"
  grep -q "status: Accepted" "$OUT/notary-dmg.txt" || { echo "Apple didn't accept the disk image; nothing published"; exit 1; }
  xcrun stapler staple target/package/Heyra.dmg
elif [[ -n "$HEYRA_UNNOTARIZED" ]]; then
  echo "Not notarized (HEYRA_UNNOTARIZED is set)"
  ./packaging/dmg.sh
else
  echo "Can't reach the \"heyra\" notarytool credentials (Mac locked? unlock and rerun); nothing published."
  echo "Save them: xcrun notarytool store-credentials heyra --apple-id al@alcun.dev --team-id UJA9WA62AT"
  exit 1
fi

git tag "v$VERSION"
git push origin "v$VERSION"
# This version's section of CHANGELOG.md is the release notes.
awk -v v="## $VERSION" '$0 == v {on=1; next} /^## / {on=0} on' CHANGELOG.md > "$OUT/notes.md"
gh release create "v$VERSION" "$OUT/Heyra.zip" target/package/Heyra.dmg "$SETUP" "$APPIMAGE" --title "Heyra $VERSION" --notes-file "$OUT/notes.md"

SHA=$(shasum -a 256 "$OUT/Heyra.zip" | cut -d' ' -f1)
sed -i '' -e "s/^  version \".*\"/  version \"$VERSION\"/" -e "s/^  sha256 \".*\"/  sha256 \"$SHA\"/" "$TAP"
git -C "$(dirname "$TAP")" commit -qam "heyra $VERSION"
git -C "$(dirname "$TAP")" push -q
echo "Released $VERSION: brew upgrade --cask heyra"
