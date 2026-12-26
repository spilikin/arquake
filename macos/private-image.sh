#!/bin/sh
# Builds a disk image with the app and game files, for private use only: the game
# data is copyrighted. The app finds the files on the image when it starts for
# the first time.
#
#   macos/private-image.sh FOLDER IMAGE
#
# FOLDER holds quake.arq and maybe expansions like quake-mg3.arq. The app comes
# from macos/release.sh, so it has to run before.
set -eu
folder=${1:?}
image=${2:?}
app=$(dirname "$0")/../target/macos/ARQuake.app

xcrun stapler validate -q "$app"
staging=$(mktemp -d)
trap 'rm -rf "$staging"' EXIT
ditto "$app" "$staging/ARQuake.app"
cp "$folder/quake.arq" "$staging/"
for file in "$folder"/quake-*.arq; do
    [ ! -e "$file" ] || cp "$file" "$staging/"
done
# Files that iCloud Drive or people hide would be missing in the window.
chflags nohidden "$staging"/*.arq
ln -s /Applications "$staging/Applications"
# The app looks for images of this name.
hdiutil create -quiet -volname ARQuake -srcfolder "$staging" -format ULFO "$image"
if [ -n "${SIGN_IDENTITY:-}" ]; then
    codesign --timestamp --sign "$SIGN_IDENTITY" "$image"
fi
echo "$image"
