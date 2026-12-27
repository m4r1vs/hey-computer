Underneath One UI Watch (currently on Wear OS 6 / One UI 8 Watch, with Wear OS 7 / One UI 9 Watch rolling out across Galaxy Watch 7 models), the watch is standard Android. Developing a minimal companion app requires adding a second `:wear` module to your existing Android project and deploying via wireless `adb` (`Settings -> Developer options -> Wireless debugging`).

### 1. Hijacking the Bixby Button (Long-Press Home)

Wear OS respects Android's standard Digital Assistant role (`ACTION_ASSIST` and `VoiceInteractionService`), though Samsung adds one quirk in One UI Watch:

* **In your Manifest:** You declare an Activity (e.g., `AssistActivity`) with an `<intent-filter>` handling `android.intent.action.ASSIST` (plus `android.intent.action.VOICE_COMMAND` for Bluetooth headset triggers) and `android.intent.category.DEFAULT`. If you want your app to explicitly appear in `Settings -> Apps -> Choose default apps -> Digital assistant app`, you can also declare a minimal `VoiceInteractionService` stub, though `ACTION_ASSIST` alone is enough for the system intent resolver.
* **The One UI Watch Quirk:** In `Settings -> Buttons and gestures -> Home button -> Press and hold`, Samsung typically does not list arbitrary apps directly—it lists **Bixby** and **Digital Assistant** (or **Assistant** / **Gemini**). Once you switch that setting away from Bixby to the generic Digital Assistant slot and set your app as the default digital assistant (or pick your app -> *Always* when the system resolver pops up on first long-press), holding the top button bypasses Bixby and fires your `AssistActivity` directly.
* **Fallback Shortcut:** Samsung also natively allows mapping **Double-press Home** to *any* installed app on the watch without needing digital assistant registration, which is handy while testing.

```xml
<!-- wear/src/main/AndroidManifest.xml -->
<uses-feature android:name="android.hardware.type.watch" />
<uses-permission android:name="android.permission.RECORD_AUDIO" />
<uses-permission android:name="android.permission.INTERNET" />
<uses-permission android:name="android.permission.WAKE_LOCK" />

<activity
    android:name=".AssistActivity"
    android:exported="true"
    android:launchMode="singleTask"
    android:turnScreenOn="true"
    android:showWhenLocked="true"
    android:excludeFromRecents="true"
    android:theme="@android:style/Theme.DeviceDefault.NoActionBar">
    <intent-filter>
        <action android:name="android.intent.action.ASSIST" />
        <action android:name="android.intent.action.VOICE_COMMAND" />
        <category android:name="android.intent.category.DEFAULT" />
    </intent-filter>
</activity>

```

Setting `showWhenLocked="true"` and `turnScreenOn="true"` (or calling the corresponding `Activity` methods in `onCreate`) lets you trigger voice capture even when the watch display is asleep or wrist-locked. Keep the screen alive during dictation using `window.addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)` so the aggressive ~5–15 second watch screen timeout doesn't kill your foreground microphone access mid-sentence.

---

### 2. Instant STT & Audio Architecture

Once `AssistActivity` receives `onCreate()` or `onNewIntent()`, you can start capturing audio immediately in a `LaunchedEffect` or lifecycle callback (provided `RECORD_AUDIO` was already granted once). You have three architectural patterns for STT depending on how your backend works:

| Approach | How It Works | Pros | Cons |
| --- | --- | --- | --- |
| **1. Raw Audio Stream (`AudioRecord`)** | Capture 16 kHz mono PCM (or encode to Opus) on the watch and stream chunks out. | Uses your own Whisper/STT pipeline; full control over VAD (Voice Activity Detection) and silence cutoffs; bypasses Google/Samsung STT quirks. | You have to implement client-side RMS/VAD silence detection (or a tap-to-finish button) so recording knows when to stop. |
| **2. Native `SpeechRecognizer`** | Call Android's `SpeechRecognizer.createSpeechRecognizer(context)` headlessly in your Compose UI. | Tiny payload (sends just the final/partial UTF-8 string); handles end-of-speech detection automatically. | Relies on Google's engine on the watch; inflexible VAD (cuts off fast if you pause to think). |
| **3. System Voice `Intent`** | Launch `RecognizerIntent.ACTION_RECOGNIZE_SPEECH`. | Zero audio code required. | Pops up a system overlay UI instead of your own interface; slower transition. |

For a custom AI harness, **Option 1 (`AudioRecord`)** usually feels sharpest: trigger a crisp haptic tick (`VibrationEffect.createPredefined(VibrationEffect.EFFECT_CLICK)`) the exact millisecond `AudioRecord.startRecording()` begins so you don't even have to look at your wrist before speaking.

---

### 3. Watch-to-Phone vs. Direct Backend Transport

How the watch talks to your AI backend matters for both latency and battery:

* **Via Your Phone App (Wearable Data Layer API):** This is usually the cleanest architecture when you already have an Android companion app. Using `com.google.android.gms:play-services-wearable`, your watch app and phone app communicate locally over an encrypted Bluetooth channel.
* **Crucial constraint:** Both the phone APK and the watch APK **must share the exact same `applicationId` (package name) and signing key** for Google Play Services to route messages between them.
* Use **`MessageClient`** for small RPC payloads (sending transcribed text prompts, receiving streamed tokens, or triggering phone actions).
* Use **`ChannelClient`** if you want to pipe a live `AudioRecord` byte stream from the watch microphone through the phone app to your backend.
* **Benefit:** The watch needs zero auth tokens, VPN configs, or TLS setup—your phone companion app handles authentication, networking, and local state.
* **Direct HTTP / WebSockets from the Watch:** Wear OS automatically proxies standard `OkHttp` / `ktor` TCP and HTTPS traffic through the paired phone's Bluetooth connection (falling back to the watch's own Wi-Fi when out of Bluetooth range).
* **Gotcha:** The Wear OS Bluetooth network proxy throttles throughput to save battery and occasionally adds 300–800 ms of initial connection setup latency compared to `MessageClient` / `ChannelClient`. Direct Wi-Fi is fast, **but** Wear OS aggressively powers down the Wi-Fi radio whenever Bluetooth to the phone is connected unless you explicitly force a high-bandwidth `ConnectivityManager.requestNetwork` lease (which eats the watch's ~300–425 mAh battery quickly).

---

### 4. Stack & Extra Surface Capabilities

* **UI Toolkit:** Build with **Compose for Wear OS** (`androidx.wear.compose:compose-material3`). Google ships dedicated round-screen Material 3 Expressive primitives for Wear OS (`AppScaffold`, `ScreenScaffold`, `TransformingLazyColumn`, `EdgeButton` curved along the bottom bezel, and curved `TimeText`) so a clean waveform + streaming Markdown/text response takes ~150 lines of Kotlin.
* **Native Watch Output:** The Galaxy Watch 7 has a built-in speaker and linear haptic motor—you can stream TTS audio replies straight back over `AudioTrack` or render concise text cards on screen with rotary scroll support (virtual bezel scrolling).
* **Tiles & Complications:** Beyond the hardware button, Wear OS lets you expose:
* **Watch Face Complications** (`androidx.wear.watchface:watchface-complications-data-source-ktx`): Push live status snippets or a 1-tap shortcut directly onto your watch face.
* **Tiles** (`androidx.wear.tiles` + `ProtoLayout` Material 3): Swipable glanceable cards next to the watch face for quick toggle buttons or status readouts without opening the full app.
* **ABI Note if Using JNI/Rust:** Make sure any native `.so` libraries (like a local Opus encoder or shared Rust core) include both `arm64-v8a` and `armeabi-v7a` targets—older Galaxy Watches forced 32-bit `armeabi-v7a` Zygote compatibility even on 64-bit silicon, whereas newer Wear OS builds on the Exynos W1000 support 64-bit (`arm64-v8a`). Pure Kotlin/JVM code runs universally without issue.
