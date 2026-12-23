# hey-computer Android app

Native Kotlin + Jetpack Compose companion app (`io.github.m4r1vs.heycomputer`). It replaces the
system assistant on side-button long-press with a voice overlay (on-device EN+DE speech
recognition), talks to the central server as an enrolled `mobile` mTLS client over `/v1/ws`, and
can optionally let the agent control the phone (alarms, device settings, notifications, UI).

## Build and install

Everything comes from [`nix/android.nix`](../nix/android.nix) via the root flake, on
`x86_64-linux` and `aarch64-darwin` (Apple Silicon).

```sh
nix develop .#android               # SDK, JDK 21, Gradle 9, adb, emulator, signing scripts
nix build .#android                 # offline APK + JVM unit tests -> result/hey-computer-debug.apk
nix run .#android-install           # sign with the persistent keystore, adb install -r
nix run .#android-sign [in] [out]   # sign only (default out: android/build/hey-computer-signed.apk)
nix run .#android-update-deps       # regenerate android/deps.json
nix run .#android-emulator          # create (first run) and start the AVD
```

- **Offline build.** Gradle runs offline inside `nix build .#android`; Nix fetches only the
  dependencies pinned in `android/deps.json`. After changing
  `android/gradle/libs.versions.toml` or the dependencies in `android/app/build.gradle.kts`, run `android-update-deps` and commit the new
  `deps.json`. Flakes only see git-tracked files, so `git add -N` new files first.
- **Fast inner loop.** Inside `nix develop .#android`: `cd android && gradle assembleDebug
  testDebugUnitTest`. Install that build with
  `nix run .#android-install -- android/app/build/outputs/apk/debug/app-debug.apk`.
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

1. On the server: `hey-computer server enroll-token --name s24-ultra --role mobile`. In the app's
   **Setup** tab enter the Dashboard URL, API URL and token, then **Enroll Device**.
2. *Settings → Apps → Choose default apps → Digital assistant app* → Hey Computer, and
   *Advanced features → Side button → Long press* → Digital assistant.
3. Grant the microphone. Make sure Google's speech services have the offline English and German
   language packs.
4. Grant notifications and allow promoted / live notifications for the app (Now Bar).
5. Optional, for phone control (Setup has shortcuts to each): Accessibility service (UI actions,
   stopwatch, background alarm launches), Notification access, Do Not Disturb access, Modify
   system settings. **Allow remote phone control** in Setup is the kill switch for all of it.

## Troubleshooting

- **`INSTALL_FAILED_UPDATE_INCOMPATIBLE`:** the installed APK has another signature (e.g. the
  raw `nix build` APK). Run `nix run .#android-install -- --reinstall` once, then re-enroll.
- **Accessibility / Notification access greyed out ("Restricted settings"):** Android blocks
  these for APKs sideloaded from a file manager; install via `adb` (`android-install`).
- **Play Protect warns about the accessibility service:** `android:isAccessibilityTool="true"`
  was added to `harness_accessibility_service.xml`; remove it.
- **Timers/alarms fail while the overlay is closed:** enable the Accessibility service; it
  provides the background launch context.
- **WebSocket closes with `4403`:** the device was revoked; enroll again with a new token.
