#!/usr/bin/env bash
# Takes a picture of every screen of the watch app from its debug APK, or of the named ones:
#   ANDROID_SERIAL=emulator-5556 android/design-reference/capture-wear.sh [view ...]
# A watch is always dark, so there is one picture of each. OUT is where they go.
set -euo pipefail

app=io.github.m4r1vs.heycomputer
here=$(cd "$(dirname "$0")" && pwd)
out=${OUT:-$here/../captures/design-reference/wear}
source=$here/../wear/src/debug/java/io/github/m4r1vs/heycomputer/wear/ui/reference/WearReferenceActivity.kt
case ${ANDROID_SERIAL:?the emulator} in
emulator-*) ;;
*) echo "Only for an emulator" >&2 && exit 1 ;;
esac

if [ $# -eq 0 ]; then
  mapfile -t views < <(sed -n 's/^    "\([a-z-]*\)" to {.*/\1/p' "$source")
  set -- "${views[@]}"
fi
mkdir -p "$out"
adb root >/dev/null 2>&1 && adb wait-for-device || true
adb shell "input keyevent WAKEUP; svc power stayon true"
for view in "$@"; do
  adb shell "am start -S -n $app/.wear.ui.reference.WearReferenceActivity --es view $view" >/dev/null
  sleep "${SETTLE:-3}"
  adb exec-out screencap -p >"$out/$view.png"
done
echo "$# views in $out"
