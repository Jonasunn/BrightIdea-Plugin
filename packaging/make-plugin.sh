#!/bin/sh
# Builds BrightIdea on a Mac (Apple silicon and Intel in one file each) and packs it as a
# ReelNotes tab plugin: dist/brightidea-<version>-mac.rnplugin (a zip with plugin.json,
# libbrightidea.dylib and brightidea-helper). Install it in ReelNotes with
# Plugins > Manage plugins > Install from file.
#
# This folder must sit inside the ReelNotes source (private-plugins/brightidea) of the ReelNotes
# version it is for: it is built with that version's plugin-api and compiler.
set -e
cd "$(dirname "$0")/.."
VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n 1)
if [ "$1" != "--no-build" ]; then
  rustup target add aarch64-apple-darwin x86_64-apple-darwin
  cargo build --release --locked --target aarch64-apple-darwin
  cargo build --release --locked --target x86_64-apple-darwin
fi
STAGE=dist/stage-mac
rm -rf "$STAGE"
mkdir -p "$STAGE"
sed "s/@VERSION@/$VERSION/" packaging/plugin.json > "$STAGE/plugin.json"
for f in libbrightidea.dylib brightidea-helper; do
  lipo -create -output "$STAGE/$f" \
    "target/aarch64-apple-darwin/release/$f" \
    "target/x86_64-apple-darwin/release/$f"
  chmod 755 "$STAGE/$f"
  # ad-hoc signature (Apple silicon only runs signed code)
  codesign --force --sign - "$STAGE/$f"
done
OUT="dist/brightidea-$VERSION-mac.rnplugin"
rm -f "$OUT"
(cd "$STAGE" && zip -q -X "../$(basename "$OUT")" plugin.json libbrightidea.dylib brightidea-helper)
rm -rf "$STAGE"
echo "Plugin: $OUT"
