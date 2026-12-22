# hey-computer Android Companion App

Native Android companion app (`io.github.m4r1vs.heycomputer`) for `hey-computer`. It acts as:

- A **system `VoiceInteractionService`** that replaces Bixby / Google Assistant on power/side-button long-press, presenting a Material 3 Expressive floating overlay with bilingual EN+DE on-device speech recognition.
- An **mTLS client** speaking the server's `/v1/ws` JSON frame protocol (`protocol_version = 2`) with non-exportable `AndroidKeyStore` EC P-256 credentials.
- A **local fast-path phrase engine** that handles matched commands (currently EN+DE minute timers, including bare `"5 Minuten Timer"`) instantaneously with zero server roundtrip.
- A **promoted Live Update notification surface** (`POST_PROMOTED_NOTIFICATIONS`) for backgrounded turns, One UI Now Bar chips, and server-pushed schedule completions (`phone_notify`).
- An **optional non-root, non-Shizuku phone-control node** exposing typed `phone_*` RPCs over `/v1/ws` (`phone_clock`, `phone_device`, `phone_notifications`, `phone_ui`, `clipboard_copy`, `open_url`) gated by `SEC-4` human-turn checks and an in-app kill switch.

> **Note:** Markdown in assistant responses is currently displayed raw (rich Markdown rendering is not implemented yet).

## Tech Stack

| Component | Version / Detail |
|---|---|
| Language / UI | Kotlin `2.5.0`, Jetpack Compose BOM `2026.12.00` (Material 3 Expressive) |
| Build toolchain | JDK `21`, Gradle 9 (`pkgs.gradle_9`), AGP `9.5.3` |
| Android SDK | `minSdk = 33`, `compileSdk = 37.2`, `targetSdk = 37`, build-tools `37.0.0`, cmdline-tools `23.0` |
| Networking / serialization | OkHttp `5.5.1` (plus `mockwebserver3`), `kotlinx-serialization-json` `1.13.0`, `kotlinx-coroutines` `1.11.0` |
| Persistence | AndroidX DataStore Preferences `1.3.0`, `AndroidKeyStore` EC P-256 |
| Fonts | Reforma 1969 (with ligatures, scoped strictly to assistant answers); system font everywhere else |
| Nix isolation | Unfree Android SDK packages live in `pkgsAndroidFor` inside `flake.nix` (`allowUnfree = true`, `android_sdk.accept_license = true`), leaving `pkgsFor`, `overlays.default`, `checks`, and `devShells.default` 100% free-only |

## Quickstart & Nix Developer Workflow

All Android tooling is managed by [`nix/android.nix`](../nix/android.nix) and exposed from the root flake (Linux only; emulator apps/packages require `x86_64-linux`):

| Flake output | Purpose |
|---|---|
| `nix build .#android` | Pure offline reproducible build (`assembleDebug` + `testDebugUnitTest`) via `mitmCache` (`android/deps.json`) and `-Dhc.openapi.path=.../docs/openapi.json`. Outputs `result/hey-computer-debug.apk`. |
| `nix develop .#android` | Dev shell with Android SDK (`37.2`, build-tools `37.0.0`, platform-tools/`adb`, cmdline-tools `23.0`, plus emulator + system image on `x86_64-linux`), JDK 21, Gradle 9, Kotlin, and helper scripts. |
| `nix run .#android-emulator` | (`x86_64-linux`) Creates AVD `hey_computer_api_37_2` if missing and launches the emulator. |
| `nix run .#android-sign` | Initializes/reuses the persistent local PKCS12 keystore and signs an APK into `android/build/hey-computer-signed.apk` (V2+V3 signing). |
| `nix run .#android-install` | Signs (with the persistent keystore) and installs onto a connected ADB device via `adb install -r`. |
| `nix run .#android-update-deps` | Regenerates `android/deps.json` from `gradleUpdateTask = "assembleDebug testDebugUnitTest"`. |
| `packages.x86_64-linux.android-avd-create` | Explicitly creates/recreates the AVD under `android/.android/avd/`. |

> **Flake visibility:** Nix flakes only see git-tracked files. Run `git add -N <path>` for any new file under `android/` before running `nix build .#android` or `nix run .#android-install`.

### Fast inner loop vs. offline Nix build

- **Incremental local loop** (fast for UI/logic iteration):
  ```sh
  nix develop .#android
  cd android
  gradle assembleDebug
  gradle testDebugUnitTest
  ```
  The dev shell exports `JAVA_HOME`, `ANDROID_HOME`, `ANDROID_SDK_ROOT`, `ANDROID_USER_HOME=$PWD/android/.android`, `ANDROID_AVD_HOME=$PWD/android/.android/avd`, and `GRADLE_OPTS` with `-Dorg.gradle.project.android.aapt2FromMavenOverride=...`. Once the persistent keystore has been initialized (see below), `app/build.gradle.kts` automatically picks it up for `debug` builds.
- **Reproducible offline gate** (run after touching `android/` or `docs/openapi.json` — `nix flake check` does **not** build the unfree Android derivation):
  ```sh
  nix build .#android
  ```
  The sandbox unsets `HC_ANDROID_KEYSTORE` and signs `result/hey-computer-debug.apk` with an ephemeral debug key, so always install onto a physical device using `nix run .#android-install` (or `android-sign` first).

### Updating Gradle dependencies (`android/deps.json`)

Whenever you change `android/gradle/libs.versions.toml` or dependencies in `android/app/build.gradle.kts`:

```sh
nix run .#android-update-deps
```

Review and commit the updated `android/deps.json`.

### Persistent local PKCS12 keystore

`android-keystore-init` (called automatically by `android-sign` and `android-install`) creates a reusable RSA-3072 PKCS12 keystore (alias `heycomputer-dev`, V2+V3 signing, `0700` dir / `0600` files) at:

- `${XDG_DATA_HOME:-$HOME/.local/share}/hey-computer/android-dev.p12`
- `${XDG_DATA_HOME:-$HOME/.local/share}/hey-computer/android-dev.pass`

Override those paths with `HC_ANDROID_KEYSTORE` and `HC_ANDROID_KEYSTORE_PASS_FILE`. Keeping one stable signing key lets `adb install -r` upgrade the app **in place** without triggering `INSTALL_FAILED_UPDATE_INCOMPATIBLE` or wiping `AndroidKeyStore` mTLS enrollment keys.

## Running in the Android Emulator (`x86_64-linux`)

### Prerequisites

- An `x86_64-linux` host with hardware virtualization (`/dev/kvm` must be readable and writable by your user — typically via membership in the `kvm` group).

### Starting the emulator

```sh
nix run .#android-emulator
```

You can also run `android-emulator` directly inside `nix develop .#android`. On first run it automatically calls `android-avd-create` and builds an AVD under `android/.android/avd/` with:

- Name: `hey_computer_api_37_2`
- Device profile: `pixel_8`
- System image: `system-images;android-37.2;google_apis_ps16k;x86_64` (16 KiB page-size Google APIs image matching modern Android devices)
- Resources: `4096` MB RAM, `512` MB VM heap, `4096M` data partition, `hw.gpu.mode=host`, `hw.keyboard=yes`

Environment variables and extra flags:

- `ANDROID_AVD_NAME` — override the AVD name (default `hey_computer_api_37_2`).
- `ANDROID_EMULATOR_GPU` — default `host`; set `ANDROID_EMULATOR_GPU=swiftshader_indirect` on headless machines or VMs without host GPU acceleration.
- Extra emulator flags after `--`, for example:
  ```sh
  nix run .#android-emulator -- -no-snapshot-load -wipe-data
  ```

### Installing and launching in the emulator

Once the emulator has booted (`adb wait-for-device && adb devices -l` shows `emulator-5554` as `device`):

```sh
nix run .#android-install
# Or target the emulator explicitly when a phone is also attached:
nix run .#android-install -- -s emulator-5554

# Launch main activity
adb -s emulator-5554 shell am start -n io.github.m4r1vs.heycomputer/.MainActivity
```

To reach a local `hey-computer` dev server running on your workstation loopback from inside the emulator, use `10.0.2.2` (or enroll directly against a remote HTTPS server).

### Emulator vs. physical device limitations

The emulator works well for Compose UI, enrollment, mTLS `/v1/ws`, conversations, fast-path phrases, and notification plumbing. Four areas require real hardware to verify end-to-end:

1. **Bilingual EN+DE on-device speech recognition** (Google SODA offline language packs).
2. **Samsung Clock stopwatch UI automation** via `HarnessAccessibilityService`.
3. **One UI 9.0 Now Bar rendering** for promoted Live Update notifications.
4. **X-axis LRA haptic composition primitives** (`LOW_TICK`, `TICK`, `CLICK`, `QUICK_RISE`, `QUICK_FALL`, `SPIN`).

## Physical Device Target (Samsung Galaxy S24 Ultra) & ADB Connections

The primary hardware target is the **Samsung Galaxy S24 Ultra** (Android 17 / API 37 / One UI 9.0). Overlay insets, One UI Now Bar promotion styling, Samsung Clock stopwatch automation, Celsius/metric BCP-47 locale handling, and LRA haptic tuning are designed and tested against this device.

### USB ADB

1. Enable Developer Options: **Settings → About phone → Software information → Build number** (tap 7 times).
2. Enable **Settings → Developer options → USB debugging**.
3. Connect over USB, accept the workstation RSA prompt on the phone, and confirm with `adb devices -l`.

### Wireless Debugging (recommended for day-to-day dev)

Phone and workstation must be on a reachable network.

1. Enable **Settings → Developer options → Wireless debugging**.
2. **One-time pairing per workstation:** tap **Pair device with pairing code**, then run:
   ```sh
   adb pair <phone-ip>:<pairing-port>
   ```
   Enter the 6-digit pairing code when prompted.
3. **Connecting each session:** read the live address shown on the Wireless debugging screen and connect:
   ```sh
   adb connect <phone-ip>:<connect-port>
   adb devices -l
   ```
   Both `<phone-ip>` and `<connect-port>` are **ephemeral** — they change across Wi-Fi networks and whenever Wireless debugging is toggled. Never hardcode or commit real IP addresses, ports, or device serial numbers in this public repository.

### Installing with `android-install`

```sh
nix run .#android-install
```

`android-install` signs the APK with the persistent local PKCS12 keystore and runs `adb install -r` so existing `AndroidKeyStore` credentials survive upgrades.

- **One UI mDNS duplicate transports:** With Wireless Debugging enabled, `adb devices -l` frequently lists **two** entries for the same phone: an explicit `<phone-ip>:<connect-port>` transport and an auto-discovered `_adb-tls-connect._tcp` mDNS transport. When all connected entries share the same `model:` and `device:`, `android-install` automatically selects the `<phone-ip>:<connect-port>` serial.
- **Explicit target selection** (when multiple distinct devices, such as an emulator and a phone, are attached):
  ```sh
  nix run .#android-install -- -s <serial>
  # or
  ANDROID_SERIAL=<serial> nix run .#android-install
  ```
- **Custom APK path** (for example, a fast local `gradle assembleDebug` build):
  ```sh
  nix run .#android-install -- android/app/build/outputs/apk/debug/app-debug.apk
  ```
- **Clean reinstall** (only when switching signing keys — wipes app data and `AndroidKeyStore` enrollment):
  ```sh
  nix run .#android-install -- --reinstall
  ```

### S24 Ultra device setup checklist

1. **Enroll:** On the central server, mint a single-use mobile token:
   ```sh
   hey-computer server enroll-token --name s24-ultra --role mobile
   ```
   Open the app's **Setup** tab, enter Dashboard URL (e.g. `https://hc.example.com`), API URL (e.g. `https://api.hc.example.com`), and the token, then tap **Enroll**.
2. **Default Digital Assistant & Side Button:** Set **Hey Computer** as the Default Digital Assistant (**Settings → Apps → Choose default apps → Digital assistant app**) and map **Settings → Advanced features → Side button → Long press → Digital assistant**.
3. **Bilingual on-device STT (EN + DE):** Ensure Google Speech Recognition & Synthesis has offline English and German language packs downloaded.
4. **Notifications & Live Updates (Now Bar):** Grant `POST_NOTIFICATIONS` and allow **Live notifications / Promoted ongoing notifications** (`POST_PROMOTED_NOTIFICATIONS`) in app settings so backgrounded threads appear in the Now Bar / Live Updates.
5. **Optional non-root phone-control permissions:** `com.android.alarm.permission.SET_ALARM` is granted at install. From the **Setup** tab shortcuts you can optionally enable:
   - **Accessibility Service** (`HarnessAccessibilityService`) — UI actions, Samsung Clock stopwatch control, and BAL-exempt background `AlarmClock` launch context.
   - **Notification Listener** (`HeyComputerNotificationListenerService`) — reading/acting on active notifications.
   - **Do Not Disturb access** (`ACCESS_NOTIFICATION_POLICY`).
   - **Modify system settings** (`WRITE_SETTINGS`).

   Installing via `adb` (`nix run .#android-install`) bypasses Android's Enhanced Confirmation Mode ("Restricted Settings") block when enabling Accessibility and Notification Listener services.

## Architecture & Package Map

All Kotlin sources live under `android/app/src/main/java/io/github/m4r1vs/heycomputer/`:

| Package / file | Responsibility |
|---|---|
| `HeyComputerApp.kt`, `MainActivity.kt` | Process-wide dependency graph (repository, WS client, RPC dispatcher, notification manager, haptics controller) and single-top launcher activity handling notification deep links (`EXTRA_CONVERSATION_ID`, `EXTRA_OPEN_ACTIVE_TURN`). |
| `wire/` (`ProtocolModels.kt`, `EnrollmentModels.kt`, `WireJson.kt`) | `kotlinx.serialization` mirrors of `docs/openapi.json` (`WS_PROTOCOL_VERSION = 2`, `OutboundJson` with `encodeDefaults = true`, `InboundJson` with `ignoreUnknownKeys = true`). |
| `crypto/` (`KeystoreMtlsManager.kt`, `Pkcs10CsrBuilder.kt`) | Non-exportable `AndroidKeyStore` EC P-256 key generation plus a zero-dependency DER/PEM PKCS#10 CSR builder. |
| `data/` (`EnrollmentSettingsStore.kt`, `HeyComputerRepository.kt`) | DataStore Preferences (URLs, client/CA PEM, `device_id`, `remoteControlEnabled` kill switch, haptic style) and repository coordinating HTTP/WS turns, history feed, and active turn state. |
| `net/` (`EnrollmentApi.kt`, `MtlsHttpClientProvider.kt`, `HeyComputerWsClient.kt`) | Unauthenticated `/api/v1/enroll`, mTLS OkHttp client pinning the server CA + `AndroidKeyStore` client cert, and resilient `/v1/ws` client with exponential backoff, presence/RPC dispatch, `push_event` delivery, and `4403` revocation handling. |
| `stt/` (`OnDeviceSpeechController.kt`) | `SpeechRecognizer.createOnDeviceSpeechRecognizer` wrapper with EN+DE multi-language hints and `stripLocaleExtensions` (preserves Celsius/metric regional preferences). |
| `assistant/` (`HeyComputerVoiceInteractionService.kt`, `HeyComputerVoiceInteractionSessionService.kt`, `HeyComputerVoiceInteractionSession.kt`, `NoOpRecognitionService.kt`) | System `VoiceInteractionService` binding, floating Compose overlay session, and manifest-required `RecognitionService` stub. |
| `control/` (`LocalPhraseRouter.kt`, `ClockController.kt`, `StopwatchController.kt`, `DeviceControlExecutor.kt`, `HeyComputerNotificationListenerService.kt`, `PhoneRpcDispatcher.kt`) | Zero-roundtrip local phrase routing, `AlarmClock` intents, Accessibility-driven stopwatch control, volume/DND/brightness/media/app/notification drivers, and bidirectional `/v1/ws` mobile RPC dispatcher. |
| `accessibility/` (`HarnessAccessibilityService.kt`) | Optional non-root Accessibility Service for UI tree queries/clicks/text input, global actions, stopwatch automation, and BAL-exempt `Context` for background `AlarmClock` intents. |
| `notify/` (`TurnNotificationManager.kt`, `NotificationStatePolicy.kt`, `TurnNotificationActionReceiver.kt`) | Promoted Live Update notifications, completed-turn and schedule notifications, deduplication (`TurnNotificationDeduplicator`), and inline Cancel / Yes / No action receiver. |
| `ui/theme/` (`Theme.kt`) | Material 3 Expressive theme; Reforma 1969 font family scoped strictly to assistant answers. |
| `ui/overlay/` (`AssistantOverlayRoot.kt`, `ListeningCard.kt`, `StreamingCard.kt`, `CompletedCard.kt`) | Power-button assistant overlay cards (voice listening, typed input, streaming, completed). |
| `ui/main/` (`ConversationsScreen.kt`, `ThreadDetailScreen.kt`, `SetupScreen.kt`) | Conversation history, thread detail viewer, and Setup screen (enrollment, permissions, kill switch, Haptics Prototype lab). |
| `ui/haptics/` (`HapticPatterns.kt`, `HapticController.kt`) | Three haptic styles across seven cues using `VibrationEffect.Composition` primitives and silent-mode-safe attributes. |

Key XML/asset resources live under `android/app/src/main/res/`:
- `xml/voice_interaction_service.xml`, `xml/recognition_service.xml`, `xml/harness_accessibility_service.xml`
- `font/reforma_1969_*.otf`
- `drawable/ic_stat_hey_computer.xml`

## Key Subsystems & Engineering Invariants

### Wire contract & OpenAPI sync

Whenever Rust wire types change, regenerate `docs/openapi.json` (`cargo run --quiet -- debug openapi > docs/openapi.json`) and update `wire/ProtocolModels.kt`. `OpenApiContractTest` validates Kotlin serialization against `docs/openapi.json` during both `gradle testDebugUnitTest` and `nix build .#android`.

### `VoiceInteractionSession` Compose overlay

- **Five `ViewTree` owners:** `HeyComputerVoiceInteractionSession` attaches `LifecycleOwner`, `ViewModelStoreOwner`, `SavedStateRegistryOwner`, `OnBackPressedDispatcherOwner`, and `NavigationEventDispatcherOwner` to `decorView` so Compose works cleanly outside an `Activity`.
- **IME double-offset avoidance:** The overlay window uses `SOFT_INPUT_ADJUST_NOTHING` paired with Compose `WindowInsets.ime.union(WindowInsets.navigationBars)` so the bar does not jump too high when the keyboard opens.
- **No stale-state flash:** `prepareForShow()` resets transient state and increments `sessionEpoch` on every show so reopening never flashes a prior turn.
- **Gestures & navigation:** Swiping up transitions straight to keyboard input; tapping the response opens the thread in `MainActivity`; tapping the scrim dismisses the overlay (any in-flight turn continues in the background as a Live Update notification).
- **Typography:** Reforma 1969 (with ligatures) is used **only** for assistant answers; all chrome, inputs, and labels use the Android/One UI system font.

### Bilingual on-device STT

`OnDeviceSpeechController.stripLocaleExtensions` strips BCP-47 `-u-…` extensions (such as `-u-mu-celsius` produced by metric/Celsius regional settings on One UI) before passing language tags to `SpeechRecognizer`, so language matching succeeds while preserving Celsius/metric user preferences. `NoOpRecognitionService` satisfies Android's manifest requirement for a `VoiceInteractionService` companion `RecognitionService` while the app drives `createOnDeviceSpeechRecognizer` directly.

### Local fast-path phrase router

`LocalPhraseRouter` intercepts matched voice or typed prompts before creating a server turn. Built-in `SetTimerMatcher` handles English (`"Set a 5 minute timer"`, `"Please set a 10 min timer"`), German (`"Stell einen 5 Minuten Timer"`), and bare German (`"5 Minuten Timer"`). To add a new fast-path command, implement `LocalPhraseMatcher` and add it to the default `matchers` list in `LocalPhraseRouter`.

### Non-root phone control & safety invariants

- **Dynamic presence:** `PhoneRpcDispatcher` publishes live `NodeCapabilities` (`phone_clock`, `phone_device`, `phone_notifications`, `phone_ui`, `phone_notify`, `clipboard_copy`, `open_url`) via `node_presence` whenever the WebSocket connects, permissions/bindings change, or `remoteControlEnabled` is toggled.
- **`SEC-4` + kill switch:** Both the server and `PhoneRpcDispatcher` enforce `auth.actor == Actor.HUMAN && auth.lane == Lane.THREAD && auth.turnId > 0L` for `phone_*` RPCs (rejecting `automated` / `restricted` lanes with `NodeErrorCode.UNAUTHORIZED_LANE`). Disabling **Remote phone control** in Setup immediately drops all phone-control capabilities on the wire while keeping `phone_notify` active if notification permission is granted.
- **Play Protect invariant:** **Never** set `android:isAccessibilityTool="true"` in `android/app/src/main/res/xml/harness_accessibility_service.xml`. Google Play Protect flags sideloaded APKs that declare it.
- **Android 17 BAL & `SET_ALARM`:** `AndroidManifest.xml` declares `com.android.alarm.permission.SET_ALARM` (not `android.permission`). `ClockController` sets `EXTRA_SKIP_UI = true` and launches from the active overlay or BAL-exempt `HarnessAccessibilityService` context.

### Promoted Live Update notifications & schedule push

- The live channel (`hey_computer_live_turn`) uses `IMPORTANCE_DEFAULT` with sound and vibration disabled. Android refuses Live Update promotion on `IMPORTANCE_MIN` and strips promotion when `setColorized(true)`, `RemoteViews`, or `setGroupSummary(true)` are used.
- Active backgrounded turns use `setOngoing(true)`, `setRequestPromotedOngoing(true)`, `setShortCriticalText(...)` (elapsed timer or `"Reply?"`), and `NotificationCompat.ProgressStyle()`.
- Completed notifications fire for backgrounded phone-originated turns and for server-pushed `PushEvent.Present` / `PushEvent.Dismiss` frames delivered when `phone_notify` is advertised (backed by a bounded TTL reconnect replay buffer on the server). `TurnNotificationDeduplicator` prevents duplicate alerts across local completion and server push.

### Haptics system

`HapticPatternCatalog` defines three selectable styles (`CRISP`, `SWELL`, `SUBTLE`) across seven `HapticCue` events (`OVERLAY_OPEN`, `SWITCH_TO_TYPING`, `MESSAGE_SENT`, `MESSAGE_RECEIVED`, `LOCAL_ACTION_DONE`, `QUESTION_ASKED`, `ERROR`). `AndroidHapticController` uses `VibrationEffect.Composition` primitives on API 33+ with amplitude waveform fallback, attributed as `VibrationAttributes.USAGE_TOUCH` / `USAGE_GESTURE_INPUT` so haptics still play in silent mode when notification vibration is muted. `OVERLAY_OPEN` includes a 35 ms lead delay to separate cleanly from Samsung's power-button haptic. Use the **Haptics Prototype** section on the **Setup** tab to preview styles and individual cues on-device.

## Testing

Run all JVM unit tests either offline via Nix or incrementally inside the dev shell:

```sh
# Offline reproducible build + tests
nix build .#android

# Fast incremental test run inside `nix develop .#android`
cd android && gradle testDebugUnitTest
```

### JVM unit test suites (56 `@Test` methods across 9 files)

| Suite | Tests | Covers |
|---|---|---|
| `AssistantOverlayControllerTest` | 20 | Overlay state machine, `prepareForShow`/`sessionEpoch`, swipe/typing transitions, local fast-path integration |
| `OpenApiContractTest` | 9 | Wire round-trip and schema conformance against `docs/openapi.json` |
| `HeyComputerWsClientTest` | 6 | `/v1/ws` handshake, reconnect backoff, RPC/push framing, `4403` revocation (`MockWebServer` on `Dispatchers.IO`) |
| `NotificationStatePolicyTest` | 5 | Elapsed chips, progress staging, text compaction, deduplication, notification ID hashing |
| `LocalPhraseRouterTest` | 4 | EN/DE/bare-DE minute timer matching and non-matching passthrough |
| `PhoneRpcDispatcherTest` | 4 | Capability advertisement, kill switch, `SEC-4` lane enforcement, accessibility/listener gating |
| `OnDeviceSpeechControllerTest` | 4 | `stripLocaleExtensions` (including `-u-mu-celsius`) and bilingual hints |
| `Pkcs10CsrBuilderTest` | 2 | DER/PEM PKCS#10 CSR structure and ECDSA P-256 signature verification |
| `HapticPatternsTest` | 2 | Cue/style recipe completeness, primitive bounds, fallback waveform consistency |

Notes for test authors:
- `testOptions { unitTests.isReturnDefaultValues = true }` is set in `android/app/build.gradle.kts` because OkHttp 5 touches `android.util.Log` on the JVM.
- `OpenApiContractTest` reads `-Dhc.openapi.path` (defaulting to `../docs/openapi.json` locally and passed explicitly by `nix/android.nix`).

## Troubleshooting

| Symptom | Fix |
|---|---|
| `/dev/kvm is not read/write accessible` | Add your user to the `kvm` group (or enable virtualization in BIOS/VM host) and re-login. |
| Emulator graphics fail or run headless | Run with `ANDROID_EMULATOR_GPU=swiftshader_indirect nix run .#android-emulator`. |
| `INSTALL_FAILED_UPDATE_INCOMPATIBLE` | The installed APK was signed with a different key (for example an ephemeral `nix build .#android` APK). Install via `nix run .#android-install -- --reinstall` once to switch to your persistent local keystore (wipes app data and requires re-enrolling). |
| `adb connect` refused or timed out | Wireless debugging IP/port changed after toggling Wi-Fi or debugging. Read the new `<phone-ip>:<connect-port>` from **Developer options → Wireless debugging**. |
| `multiple distinct ADB devices found` | Pass `-s <serial>` or set `ANDROID_SERIAL=<serial>` (for example `-s emulator-5554`). |
| WebSocket closes with `4403` (`device revoked`) | Re-enroll with a fresh token from `hey-computer server enroll-token --role mobile`. |
| Accessibility or Notification Listener blocked by "Restricted Settings" | Android's Enhanced Confirmation Mode blocks sideloaded APK installs from a file manager. Reinstall via `adb` (`nix run .#android-install`). |
| Google Play Protect warning on Accessibility Service | Verify `android:isAccessibilityTool="true"` was **not** added to `harness_accessibility_service.xml`. |
| Background `AlarmClock` intents fail | Check that `HarnessAccessibilityService` is enabled in Settings so `ClockController` has a BAL-exempt launch context when the overlay is closed. |
