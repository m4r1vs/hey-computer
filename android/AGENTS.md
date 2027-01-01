- The checks for this directory are `nix build .#android` (phone `:app` offline APK build plus JVM
  unit tests, including `OpenApiContractTest` against `docs/openapi.json`) and `nix build .#wear`
  (Wear OS `:wear` offline APK build plus JVM unit tests). Neither is part of `nix flake check`, so
  run them whenever you change `android/` or a Rust wire type.
- After changing Gradle dependencies, run `nix run .#android-update-deps` to refresh
  `android/deps.json`; the Nix build is offline and fails without it.
- The Kotlin wire models are written by hand and must match `docs/openapi.json`, which is
  generated from the Rust types (`cargo run --quiet -- debug openapi`); never edit the JSON.
- In `PhoneRpcDispatcher`, each `phone_*` branch calls `isAuthorizedHumanTurn` itself (human
  actor, thread lane, turn id > 0, as the server checks); a new branch has no check unless you
  add one. The `remoteControlEnabled` kill switch guards `executeRpc` and `buildPresence`.
- Never set `android:isAccessibilityTool="true"` in `harness_accessibility_service.xml`: Play
  Protect flags sideloaded APKs that declare it.
- Live Update notifications lose promotion with `setColorized(true)`, custom `RemoteViews`,
  `setGroupSummary(true)` or an `IMPORTANCE_MIN` channel.
- Shared UI strings come from `assets/copy.json` (symlinked at
  `android/core/src/main/resources/copy.json`, loaded by `SharedCopy.kt` and shared by `:app` and
  `:wear`), the motion of wave and face from `assets/turn.json` and `assets/face.json`
  (`TurnLook.kt`; `WaveBar.kt` and `WaveDrawing.kt` draw with it in both apps), and the colors of
  code from `assets/code.json` (`CodeToken.kt`). The pictures of cards are links from
  `app/src/main/assets/scenes` into `assets/scenes`; `nix/android.nix` puts the files in their place. Edit the files in `assets/` rather than
  duplicating shared copy.
- Device and emulator setup: `android/README.md`.
