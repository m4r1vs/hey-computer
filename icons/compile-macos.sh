#!/bin/bash
# Compiles icons/macos/AppIcon.icon into Assets.car, AppIcon.icns and tile.png, on a Mac with Xcode.
# Run it after changing the icon and commit the result. The flake does not do it:
# actool's output differs on every run, so the app would get another signature
# with every build.
set -euo pipefail

macos=$(cd "$(dirname "$0")/macos" && pwd)
unset LD CC CXX DEVELOPER_DIR SDKROOT MACOSX_DEPLOYMENT_TARGET NIX_LDFLAGS NIX_CFLAGS_COMPILE
export PATH="/usr/bin:/usr/sbin:/bin:/sbin:$PATH"

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
xcrun actool "$macos/AppIcon.icon" --compile "$work" \
  --app-icon AppIcon --platform macosx --minimum-deployment-target 26.0 \
  --output-partial-info-plist "$work/partial.plist" \
  --output-format human-readable-text --warnings --errors
cp "$work/Assets.car" "$work/AppIcon.icns" "$macos/"

# The icon without its transparent margin (26 of 256 pixels), for launchers that
# draw their own tile shape.
iconutil -c iconset -o "$work/AppIcon.iconset" "$work/AppIcon.icns"
sips -c 204 204 "$work/AppIcon.iconset/icon_128x128@2x.png" --out "$macos/tile.png" >/dev/null
