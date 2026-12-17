#!/bin/sh
# Builds BrightIdea on a Mac (Apple silicon and Intel in one program) and packs it as a
# ReelNotes plugin: dist/brightidea-<version>-mac.rnplugin (a zip with plugin.json and the
# program). Install it in ReelNotes with Plugins > Manage plugins > Install from file.
set -e
cd "$(dirname "$0")/.."
VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n 1)
if [ "$1" != "--no-build" ]; then
  cargo build --release --locked --target aarch64-apple-darwin
  cargo build --release --locked --target x86_64-apple-darwin
fi
STAGE=dist/stage-mac
rm -rf "$STAGE"
mkdir -p "$STAGE"
sed "s/@VERSION@/$VERSION/" packaging/plugin.json > "$STAGE/plugin.json"
lipo -create -output "$STAGE/brightidea" \
  target/aarch64-apple-darwin/release/brightidea \
  target/x86_64-apple-darwin/release/brightidea
chmod 755 "$STAGE/brightidea"
# ad-hoc signature (Apple silicon only runs signed programs)
codesign --force --sign - "$STAGE/brightidea"
OUT="dist/brightidea-$VERSION-mac.rnplugin"
rm -f "$OUT"
(cd "$STAGE" && zip -q -X "../$(basename "$OUT")" plugin.json brightidea)
rm -rf "$STAGE"
echo "Plugin: $OUT"
