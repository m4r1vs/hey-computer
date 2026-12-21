# Hey Computer Android Companion App

Native Android companion app and digital assistant overlay (`io.github.m4r1vs.heycomputer`) built with Kotlin, Jetpack Compose, Material 3 Expressive, `VoiceInteractionService`, and hardware-backed `AndroidKeyStore` EC P-256 mTLS client certificates.

## Prerequisites & Nix Commands

From the repository root:

- **Enter the Android dev shell** (SDK, JDK 21, Gradle 9, emulator tools):
  ```bash
  nix develop .#android
  ```
- **Run the Android emulator** (`x86_64-linux`):
  ```bash
  nix run .#android-emulator
  ```
- **Update the offline Gradle dependency lockfile** (`android/deps.json`) after changing Gradle dependencies:
  ```bash
  nix run .#android-update-deps
  ```
- **Build the debug APK offline and run JVM unit tests** (including `OpenApiContractTest` against `docs/openapi.json`):
  ```bash
  nix build .#android
  ```
- **Sign with your persistent local PKCS12 keystore** (creates `${XDG_DATA_HOME:-$HOME/.local/share}/hey-computer/android-dev.{p12,pass}` with `0700`/`0600` permissions on first run):
  ```bash
  nix run .#android-sign
  ```
- **Sign and install on a connected phone or running emulator** (upgrades in place without losing enrollment):
  ```bash
  nix run .#android-install
  ```
  Pass `--reinstall` once if migrating from an older ephemeral Nix debug build signature, or `-s <serial>` if multiple distinct devices are attached:
  ```bash
  nix run .#android-install -- --reinstall
  ```

### Persistent Local Signing Keystore

`nix build .#android` stays strictly pure and offline (it signs with an ephemeral sandbox key). Both `nix run .#android-sign` / `nix run .#android-install` and local `gradle assembleDebug` inside `nix develop .#android` share the same persistent PKCS12 keystore stored outside the repo and outside `/nix/store`:

- Keystore: `${XDG_DATA_HOME:-$HOME/.local/share}/hey-computer/android-dev.p12` (`0600`, RSA-3072, alias `heycomputer-dev`)
- Passphrase file: `${XDG_DATA_HOME:-$HOME/.local/share}/hey-computer/android-dev.pass` (`0600`, 32 random bytes base64)
- Optional overrides: `HC_ANDROID_KEYSTORE` and `HC_ANDROID_KEYSTORE_PASS_FILE`
- Initialize/inspect manually inside `nix develop .#android`: `android-keystore-init`

Back up both files if you want to keep upgrading in place across workstations without re-enrolling. Never commit either file to git.

## Enrolling a Device

1. Mint a single-use `mobile` enrollment token on your `hey-computer` server:
   ```bash
   hey-computer server enroll-token --name "S24 Ultra" --role mobile
   ```
2. Open the app's **Setup** screen and enter:
   - **Dashboard URL**: e.g. `https://hc.example.com`
   - **API URL**: auto-suggested as `https://api.hc.example.com` (edit if your deployment differs)
   - **Enrollment token**: paste the single-use token from step 1
3. Tap **Enroll Device**. The app generates a non-exportable EC P-256 key in `AndroidKeyStore`, submits a PKCS#10 CSR to `POST /api/v1/enroll`, verifies `/v1/whoami` over TLS 1.3 mTLS, and keeps a WebSocket connection open to `wss://api.hc.example.com/v1/ws`.

Certificate renewal runs automatically on connect when the certificate is within 14 days of expiry, and can also be triggered manually from **Setup → Renew Cert Now**.

## Samsung Galaxy S24 Ultra Setup

1. Grant **Microphone permission** (`RECORD_AUDIO`) from the **Setup** readiness checklist.
2. Tap **Open Settings** next to **Default Digital Assistant** and select **Hey Computer**.
3. Bind the side button long-press gesture on One UI:
   - *Settings → Advanced features → Side button → Long press → Digital assistant*
4. Check **On-Device Speech Model** in the readiness checklist:
   - Ensure your preferred language pack (e.g. `en-US` or `nb-NO`) is installed, or tap **Download Model** to fetch it on-device.

## Typography

Assistant answers use bundled unmodified **Reforma 1969** OpenType fonts (`res/font/reforma_1969_*.otf`) with OpenType ligatures enabled (`liga`, `dlig`, `clig`, `kern`), while all other UI chrome uses the default Android system font. Reforma was commissioned by Universidad Nacional de Córdoba and designed by PampaType, licensed under [CC BY-ND 4.0](https://creativecommons.org/licenses/by-nd/4.0/).

## Current Prototype Scope

- Assistant replies and live streaming output are displayed **verbatim as raw markdown** (no markdown rendering library yet), styled in Reforma 1969 with ligatures; UI chrome uses the system font.
- No server-initiated mobile push notifications (FCM/UnifiedPush) yet — active turns and history refresh when the app connects or is refreshed.
- No profile-list RPC yet.
- Rich widgets are not rendered natively yet; turns containing widgets show a raw widget count badge.
