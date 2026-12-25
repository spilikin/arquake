#!/bin/sh
# Builds the archive for a release. Needs a "Developer ID Application"
# certificate in $SIGN_IDENTITY and, in $NOTARY_PROFILE, the name of credentials
# stored with `xcrun notarytool store-credentials`.
set -eu
cd "$(dirname "$0")/.."
: "${SIGN_IDENTITY:?}" "${NOTARY_PROFILE:?}"

macos/bundle.sh
app=target/macos/arquake.app
version=$(plutil -extract CFBundleShortVersionString raw "$app/Contents/Info.plist")
archive=target/macos/arquake-$version.zip

ditto -c -k --keepParent "$app" "$archive"
xcrun notarytool submit "$archive" --keychain-profile "$NOTARY_PROFILE" --wait
xcrun stapler staple "$app"
spctl --assess --type execute --verbose "$app"
# Packed again, because the ticket is now part of the app.
rm "$archive"
ditto -c -k --keepParent "$app" "$archive"
shasum -a 256 "$archive"
