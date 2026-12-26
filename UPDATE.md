Yes—quite a bit changed under the hood. One UI 9.0 Watch jumps straight to **Wear OS 7 / Android 17 (API level 37)**, skipping Android 15 and 16 on the wrist.

Your core `ACTION_ASSIST` button-hold hijack still works the same way, **but** targeting `compileSdk = 37` / `targetSdk = 37` introduces a few strict Android 17 security rules that can silently break voice/TTS apps, alongside several genuinely useful new APIs for an AI companion.

### 1. Breaking Changes & Gotchas (Android 17 / API 37)

* **Background Audio Hardening (Critical for TTS Replies):** Android 17 enforces strict lifecycle checks on audio playback, audio focus, and volume calls. If the watch screen times out while your backend is thinking and your app tries to play a streamed TTS audio response from the background without an active **while-in-use (WIU) Foreground Service** (`foregroundServiceType="mediaPlayback"` or `"microphone"`), `AudioTrack` / audio focus calls now **fail silently** (`AUDIOFOCUS_REQUEST_FAILED`) rather than throwing an exception.
* *Fix:* Either keep `FLAG_KEEP_SCREEN_ON` active until the entire turn (STT + LLM + TTS) finishes, or spin up a foreground service *while the Activity is still visible* as soon as recording starts. You can test loud crashes via `adb shell cmd audio set-enable-hardening throw`.
* **Mandatory Foreground Service Types for Mic:** If you move recording into a service so the user can drop their wrist mid-sentence, generic `dataSync` foreground services will crash on Android 17—you must explicitly declare `android:foregroundServiceType="microphone"`.
* **Local Network Permission (`ACCESS_LOCAL_NETWORK`):** If your watch ever talks directly over Wi-Fi to a local LAN service (e.g., local home automation or a local STT box) instead of routing through the phone's `MessageClient` / `ChannelClient`, targeting API 37 now requires requesting the new runtime `ACCESS_LOCAL_NETWORK` permission.
* **Certificate Transparency (CT) by Default:** Android 17 enables Certificate Transparency enforcement by default for all TLS connections. Public CA certs (like Let's Encrypt) are fine, whereas custom private/self-signed certs without CT logs need an explicit `network_security_config.xml` exception.

---

### 2. New Features Worth Using for an AI Companion

* **One-Handed Gestures in Compose (`Modifier.oneHandedGesture`):** One UI 9 Watch splits physical gestures into **Double Pinch** (positive/confirm) and **Shake / Wrist Turn** (dismiss/cancel), and Wear OS 7 exposes an official third-party gesture framework in `androidx.wear.compose:compose-material3:1.7.0+`.
* You can attach `Modifier.oneHandedGesture` with `OneHandedGestureAction.Primary` to your "Stop & Send" button (or "Confirm tool call" button) and `OneHandedGestureAction.Dismiss` to cancel—letting you hold the button to start talking, then double-pinch your fingers to finish/confirm completely hands-free while the screen is awake.
* *Quirk to verify:* Samsung historically locked double-pinch tightly to system apps on older One UI builds; you can immediately test whether One UI 9 dispatches the Wear OS 7 gesture service to your window via `adb shell cmd IWearGestureService get-active-gestures -readable`.
* **"Tiles" Evolved into "Wear Widgets" (Vertical Stack):** One UI 9 Watch replaces full-screen horizontal Tiles with a vertically scrolling **Wear Widgets** tray (`2x1` small and `2x2` large cards) built with **Jetpack Glance + Remote Compose** (`GlanceWearWidgetService`). Instead of learning the clunky legacy `ProtoLayout` XML/builder syntax from older Wear OS guides, you can write declarative Compose-style Glance widgets for quick toggle buttons or recent AI status snippets.
* **Live Updates & Status Chips:** Replacing the older `OngoingActivity` boilerplate, Wear OS 7 adopts Android's unified **Live Updates** notification API (`setShortCriticalText`, chronometers, and watch-face **Status Chips**). If your AI harness runs an asynchronous background agent task or timer, posting a Live Update either locally on the watch or bridged from your phone companion app puts a live status pill right on the watch face.
* **Dedicated Assistant Volume & Richer Haptics:** Android 17 adds a dedicated Assistant audio stream (independent of media volume), plus Wear OS 7.1 / API 37.2 adds `VibrationEffect.Envelope` and `MultisensoryManager` if you want custom envelope-shaped haptic cues for "listening" vs. "thinking" vs. "done".

---

### 3. Assistant Trigger Nuances on One UI 9.0

* **Long-Press Home (`ACTION_ASSIST`):** Unchanged in mechanism—set `Settings -> Buttons and gestures -> Home button -> Press and hold` to the default Digital Assistant slot rather than Bixby, and your `ACTION_ASSIST` activity takes over.
* **New "Raise to Talk" Gesture:** One UI 9 Watch adds a **Raise to Talk** toggle under `Settings -> Buttons and gestures`. Be aware that this gesture is wired directly into the Google Gemini Wear app (and tends to eat noticeable battery monitoring the accelerometer/mic) rather than firing generic third-party `ACTION_ASSIST` intents, so you'll likely want to leave Raise to Talk toggled off and stick to the tactile Home-button long-press.
