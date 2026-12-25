#!/bin/sh
# Builds target/macos/arquake.app and signs it with the certificate in
# $SIGN_IDENTITY, or only for this computer if there is none.
set -eu
cd "$(dirname "$0")/.."

target=aarch64-apple-darwin
export MACOSX_DEPLOYMENT_TARGET=14.2
# Keeps the names of local directories out of the program.
export RUSTFLAGS="--remap-path-prefix=$PWD=arquake --remap-path-prefix=$HOME=home -Cstrip=symbols"
cargo build --release --locked -p arquake --target "$target"

version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml)
app=target/macos/arquake.app
rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp "target/$target/release/arquake" "$app/Contents/MacOS/"
cp macos/arquake.icns LICENSE "$app/Contents/Resources/"
# macOS only understands numbers, without "-beta.1".
sed -e "s/VERSION/${version%%-*}/" -e "s/MINIMUM_SYSTEM/$MACOSX_DEPLOYMENT_TARGET/" \
    macos/Info.plist > "$app/Contents/Info.plist"

if [ -n "${SIGN_IDENTITY:-}" ]; then
    codesign --force --options runtime --timestamp --sign "$SIGN_IDENTITY" "$app"
else
    codesign --force --options runtime --sign - "$app"
fi
echo "$app $version"
