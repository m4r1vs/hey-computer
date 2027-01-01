# Hey Computer Android app

Native Kotlin + Jetpack Compose companion app (`io.github.m4r1vs.heycomputer`). It replaces the
system assistant on side-button long-press with a voice overlay (on-device EN+DE speech
recognition), talks to the central server as an enrolled `mobile` mTLS client over `/v1/ws`, and
can optionally let Computer control the phone (alarms, device settings, notifications, UI).

## Build and install

Everything comes from [`nix/android.nix`](../nix/android.nix) via the root flake, on
`x86_64-linux` and `aarch64-darwin` (Apple Silicon).

```sh
nix develop .#android               # SDK, JDK 21, Gradle 9, adb, emulator, signing scripts
nix build .#android                 # offline phone APK + JVM unit tests -> result/hey-computer-debug.apk
nix build .#wear                    # offline Wear OS APK + JVM unit tests -> result/hey-computer-wear-debug.apk
nix run .#android-install           # sign with the persistent keystore, adb install -r (phone)
nix run .#wear-install              # sign with the persistent keystore, adb install -r (watch)
nix run .#android-sign [in] [out]   # sign only (default out: android/build/hey-computer-signed.apk)
nix run .#android-update-deps       # regenerate android/deps.json (covers :app and :wear)
nix run .#android-emulator          # create (first run) and start the AVD
```

- **Offline build.** Gradle runs offline inside `nix build .#android`; Nix fetches only the
  dependencies pinned in `android/deps.json`. After changing
  `android/gradle/libs.versions.toml` or the dependencies in `android/app/build.gradle.kts`, run `android-update-deps` and commit the new
  `deps.json`. Flakes only see git-tracked files, so `git add -N` new files first.
- **Fast inner loop.** Inside `nix develop .#android`: `cd android && gradle :app:assembleDebug
  :app:testDebugUnitTest` (or `:wear:assembleDebug :wear:testDebugUnitTest` for the watch). Install
  a local build with `nix run .#android-install -- android/app/build/outputs/apk/debug/app-debug.apk`
  (or `nix run .#wear-install -- android/wear/build/outputs/apk/debug/wear-debug.apk`).
- **Native library.** `libhc_markdown.so` (`android/native`, Rust) is built by Nix, never by Gradle.
  For the inner loop, run `nix build .#android-jnilibs -o android/app/src/main/jniLibs` from the
  repository root, and again after a change in `android/native` or `crates/`.
- **Signing.** The Nix build signs with a throwaway debug key, so always install through
  `android-install`, which re-signs with a persistent RSA PKCS12 keystore at
  `${XDG_DATA_HOME:-~/.local/share}/hey-computer/android-dev.{p12,pass}` (override with
  `HC_ANDROID_KEYSTORE` / `HC_ANDROID_KEYSTORE_PASS_FILE`), created on first use. A stable key
  lets `adb install -r` upgrade in place and keeps the enrolled `AndroidKeyStore` key. Local
  `gradle assembleDebug` builds pick up the same keystore if it exists. On a second workstation,
  copy both files over before the first `android-install`: a new key cannot upgrade the installed
  app.
- **Release build.** For a phone that belongs to one server. The flake exports a function instead of
  a package, because the APK contains the dashboard's host name:

  ```nix
  hey-computer.lib.mkAndroidRelease { system = "x86_64-linux"; appLinkHost = "hc.example.com"; }
  # -> hey-computer-release-unsigned.apk
  ```

  It is unsigned, not debuggable, and arm64 only. `android-sign <apk> <out>` and
  `android-install <apk>` take its path; signed with the same key, it installs over the debug build
  and keeps the enrollment. With plain Gradle: `gradle assembleRelease -PhcAppLinkHost=hc.example.com`.
- **Device selection.** `android-install -s <serial>` or `ANDROID_SERIAL=<serial>`. If every
  attached entry is the same phone (Wireless Debugging often lists an `ip:port` and an mDNS
  `_adb-tls-connect` transport), it picks the `ip:port` one by itself.
  `android-install --reinstall` uninstalls first: this wipes app data and the enrollment.

## Emulator

`nix run .#android-emulator` creates AVD `hey_computer_api_37_2` (`pixel_8`, API 37.2
`google_apis_ps16k`, under `android/.android/avd/`) on first run and starts it. On Linux it needs
read/write `/dev/kvm`; macOS uses Hypervisor.framework. `ANDROID_AVD_NAME` picks another AVD,
`ANDROID_EMULATOR_GPU=swiftshader_indirect` works without a host GPU, and arguments after `--` go to
the emulator (e.g. `-wipe-data`).
Install with `nix run .#android-install -- -s emulator-5554`. The host's loopback is `10.0.2.2`
from inside the emulator.

The emulator covers UI, enrollment, `/v1/ws`, conversations and notifications. Only a real phone
can check on-device EN+DE speech recognition, Samsung Clock stopwatch automation, the One UI
Now Bar for promoted Live Update notifications, and haptics.

## Design reference

A page with every view of the app, light and dark, on which each element has an ID to refer to. It
is not in git. Take the pictures on an emulator of its own (`ANDROID_AVD_NAME`), as this changes its
settings, with the debug app installed; name views to take only those:

```sh
ANDROID_SERIAL=emulator-5554 python3 android/design-reference/capture.py [view ...]
python3 android/design-reference/build.py   # android/captures/design-reference/index.html
```

Click an element on the page to write feedback; "Copy feedback" copies all of it as Markdown. An
element keeps its ID: give a new one the next free number in `labels.py`.

The watch app has its screens with made-up content as well. They need the debug APK of `:wear` on a Wear
emulator, not beside the phone app: both have the same application id.

```sh
ANDROID_SERIAL=emulator-5556 android/design-reference/capture-wear.sh [view ...]
```

## Physical device (Samsung Galaxy S24 Ultra)

The target is an S24 Ultra on Android 17 / One UI 9.

**USB:** tap *Settings → About phone → Software information → Build number* seven times,
enable *Developer options → USB debugging*, connect, accept the RSA prompt, check
`adb devices -l`.

**Wireless Debugging:** enable *Developer options → Wireless debugging*. Once per workstation,
tap *Pair device with pairing code* and run `adb pair <phone-ip>:<pairing-port>`. Each session,
run `adb connect <phone-ip>:<connect-port>` with the address shown on that screen; IP and port
change with the network and whenever Wireless debugging is toggled. Do not commit them. If
`adb mdns check` fails, another adb without mDNS (nixpkgs' `android-tools`) started the server: run
`adb kill-server` inside the dev shell.

**Setup checklist:**

1. Pair with the server (next section).
2. *Settings → Apps → Choose default apps → Digital assistant app* → Hey Computer, and
   *Advanced features → Side button → Long press* → Digital assistant.
3. Grant the microphone. Make sure Google's speech services have the offline English and German
   language packs.
4. Grant notifications and allow promoted / live notifications for the app (Now Bar).
5. Optional, for phone control (Setup has shortcuts to each): Accessibility service (UI actions,
   stopwatch, background alarm launches), Notification access, Do Not Disturb access, Modify
   system settings. **Allow remote phone control** in Setup is the kill switch for all of it.
   While Computer acts on the display, a pill at the top says what it does, and a tool on a thread
   from the camera shows where: a lens looks, a ring closes on a tap, a bead follows a swipe. While it
   thinks, the pill hangs on the thread as a small shape. Tap either for **Stop**, which ends a gesture
   that is under way, refuses all further actions of that request on the phone and cancels it on the
   server.

## Pairing by QR code

The dashboard shows a QR code with `https://<dashboard host>/pair#t=<token>` for a new `mobile`
device. Scan it with **Scan QR code** in Setup, or with the phone's camera if the APK was built for
that host. The app always names the server and asks first. On an enrolled phone, the old enrollment
stays until the new one works.

- The API address is `api.<dashboard host>`. For any other, or without a camera, use **Enter
  manually** with a token from `hey-computer server enroll-token --name s24-ultra --role mobile`.
- **Scan QR code** uses Google Play services, which download the scanner on its first use. If it is
  not ready, try again after a moment.
- The camera opens the app directly only if Android has verified the host. That needs a build with
  its `appLinkHost`, and `https://<dashboard host>/.well-known/assetlinks.json` with the package name
  and the fingerprint that `android-keystore-init` prints. `packages.android` has no host. Check:

  ```sh
  adb shell pm get-app-links io.github.m4r1vs.heycomputer                 # expect: verified
  adb shell pm verify-app-links --re-verify io.github.m4r1vs.heycomputer  # ask again
  ```

## Updates

A release build keeps itself at the build its server publishes (`update/AppUpdater.kt`). It compares
the SHA-256 of its own APK with `https://<dashboard host>/pair/hey-computer.apk.sha256`, once a day and
a few minutes after each connection to the server, and only on an unmetered network. It installs while
the screen is off and no request runs, because Android stops the app for it. **Update Now** in Setup
does not wait.

- After a deployment, expect it to take a while: Android holds back the jobs of an app that is not in
  use for up to about half an hour, and a job that meets a phone in use tries again later.
- A deployment that changes only the app does not restart the server, so the phone may not reconnect
  and finds the update at its daily check.
- Play Protect shows a dialog for a build it has never seen, and the installation waits for the answer.
  Seen on the S24 Ultra with both builds tried, although "Improve harmful app detection" was on.
- Allow **Install unknown apps** for Hey Computer once; Setup has the shortcut. The first build with
  the updater has to be installed by hand.
- `versionCode` never changes, so the phone also follows a server that goes back to an older build.
- A debug build never updates itself. A release build installed with adb does: it is replaced by the
  server's at the next check. Turn **Update automatically** off to keep it.
- If Android wants a confirmation after all, a notification asks for it. Setup shows the last result
  and `adb logcat -s AppUpdate` the status code (`PackageInstaller.STATUS_*`).

## Installing without adb

adb is the more reliable way: neither of these applies to it.

- **Restricted settings:** in an app installed from a file, Android refuses Accessibility and
  Notification access. Try the switch once, then *Settings → Apps → Hey Computer → ⋮ → Allow
  restricted settings*. Setup explains this and opens App info.
- **Auto Blocker** (*Settings → Security and privacy*) on Samsung phones blocks the installation of
  such files; turn it off for the installation.

## Troubleshooting

- **`INSTALL_FAILED_UPDATE_INCOMPATIBLE`:** the installed APK has another signature (e.g. the
  raw `nix build` APK). Run `nix run .#android-install -- --reinstall` once, then re-enroll.
- **Accessibility / Notification access greyed out:** see "Installing without adb".
- **Play Protect warns about the accessibility service:** `android:isAccessibilityTool="true"`
  was added to `harness_accessibility_service.xml`; remove it.
- **Timers/alarms fail while the overlay is closed:** enable the Accessibility service; it
  provides the background launch context.
- **WebSocket closes with `4403`:** the device was revoked; enroll again with a new token.
