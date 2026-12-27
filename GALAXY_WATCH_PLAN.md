# Galaxy Watch App Plan

Scope and open decisions for the Wear OS prototype (`android/wear/`, targeting Galaxy Watch 7 `SM-L310` — Wear OS 6 / API 36, 480×480 round display, 32-bit `armeabi-v7a`).

## Goal

A lightweight wrist companion for **Hey Computer** focused on two things:

1. **Quick questions** — ask **Computer** something with your voice, see/answer a follow-up question if it asks back, and get a concise answer without pulling out your phone.
2. **First-class notifications** — receive and act on Computer's replies, questions (`Needs your input`), and scheduled briefs natively on the watch rather than relying on passively mirrored phone notifications.

---

## Current Baseline (Done)

- `:wear` Gradle module in `android/wear/`, sharing `applicationId` (`io.github.m4r1vs.heycomputer`) and the persistent dev signing keystore with the phone app (`:app`).
- Compose for Wear OS Material 3 (`1.7.2`) hello-world wireframe (`AppScaffold`, `TimeText`, `ScreenScaffold`, `EdgeButton`).
- Offline Nix build (`nix build .#wear`), install script (`nix run .#wear-install`), and unified dependency lockfile (`android/deps.json`).
- Verified deployed and running on the physical Galaxy Watch 7 over wireless `adb`.

---

## In Scope

### Quick Questions
- **Voice-first prompt capture:** Open the app (or trigger via shortcut/tile/complication) and start dictating right away, with a subtle haptic cue and `FLAG_KEEP_SCREEN_ON` while listening.
- **EN + DE support:** Match the bilingual usage of the phone and desktop clients.
- **Live turn status:** Show concise progress while Computer is thinking/streaming, with a **Cancel** action and safe backgrounding when you lower your wrist.
- **Concise answer display:** Clean, round-screen plain-text answer card with rotary/bezel scroll and a quick voice follow-up action. If a response contains Markdown, skip rendering it on the watch and show a prominent **"Open on Phone"** button instead (handing the conversation off to the phone app).
- **Answering `ask_user` prompts:** Handle **Needs your input** on the wrist (one-tap **Yes / No** or a short voice answer).
- **Quick-launch ergonomics (later milestone):** Hardware button trigger (Digital Assistant role on long-press Home or double-press shortcut per `WEARABLE_REPORT.md`), plus an optional watch-face Complication and/or Tile for 1-tap ask and active-turn status.

### First-Class Notifications
- **Watch-native notifications:** Dedicated Wear notifications for completed answers, failures, scheduled briefs, and `ask_user` questions — formatted for a 480×480 circular screen instead of truncated phone mirrors.
- **Actionable on the wrist:**
  - **Yes / No** buttons for yes/no questions.
  - Voice/dictation **Reply** (`RemoteInput`) for free-text questions and quick follow-ups.
  - **Cancel** for active background turns.
  - Tap opens the watch's own answer/question view (not "Open on phone").
- **Ongoing activity:** Show a live ongoing status indicator on the watch while a turn is running in the background, transitioning cleanly into the final answer/question notification.
- **Deduplication & dismissal sync:** Avoid double-pinging when both phone and watch are connected; reading or dismissing a notification on watch, phone, or desktop clears it across devices.

### Shared Conventions
- Follow repo branding (**Hey Computer** for the app, **Computer** for the AI) and pull shared labels from `assets/copy.json` rather than duplicating copy.
- Keep `:wear` pure Kotlin/JVM unless a concrete native requirement appears (remembering the watch runs 32-bit `armeabi-v7a`).

---

## Out of Scope

- **Full conversation history & thread browsing:** No searchable conversation list or multi-turn archive reader on the watch; use the phone or desktop app for deep reading.
- **Rich Markdown rendering & native `libhc_markdown.so`:** No Markdown formatting, tables, code blocks, LaTeX math, or interactive `::widget[...]` cards on the watch — any response containing Markdown falls back directly to a large **"Open on Phone"** button.
- **Attachments & media:** No image/file picking or attachment viewing on the watch.
- **Remote device / phone control:** No Accessibility service, Notification Listener, system-settings/DND automation, or `PhoneRpcDispatcher` on the watch.
- **Admin & workspace surfaces:** No Projects, Schedules management, Memory editor, Coding Sessions / PTY attach, or QR pairing scanner UI on the watch.
- **Full-screen typing UI:** Voice and quick-action buttons only (aside from standard system `RemoteInput` fallback on notifications).
- **Self-updating (`AppUpdater`) / Play Store packaging:** Installed via `nix run .#wear-install` during prototyping.

---

## Open Decision: Transport Architecture

The main architectural decision still open is **how the watch communicates with `hey-computer`**:

| Aspect | Option A: Via Phone Companion App (Wearable Data Layer) | Option B: Direct to `hey-computer` Server (`mobile` mTLS) |
| :--- | :--- | :--- |
| **Mechanism** | `com.google.android.gms:play-services-wearable` (`MessageClient` / `ChannelClient`) between `:wear` and `:app` over Bluetooth/Wi-Fi. | Watch enrolls with its own mTLS client cert and speaks `/v1/ws` or `/v1/rpc/ndjson` directly (proxied over phone BT or watch Wi-Fi/LTE). |
| **Auth & setup** | Zero watch enrollment or cert lifecycle — reuses the phone's existing mTLS enrollment. (Shared `applicationId` + signing key are already in place.) | Needs a watch enrollment flow (token entry or phone-assisted handoff), `AndroidKeyStore` keypair, and cert renewal. |
| **Standalone without phone** | No — requires the phone app to be reachable. | Yes — works on watch Wi-Fi/LTE even if the phone is off or left behind. |
| **Battery & latency** | Best battery life (no second persistent WebSocket) and fast local BT delivery. | Persistent `/v1/ws` + TLS handshakes over Wear OS's throttled BT proxy add latency and drain battery under Doze. |
| **First-class notifications** | Cleanest fit: the phone app already receives all `mobile` `push_event`s and active-turn updates, can forward them to `:wear`, and can coordinate bridging (`setLocalOnly` / dismissal sync) so you never get duplicate phone + watch alerts. | Currently (`docs/API_SPEC.md`), the server pushes turn completions to the *origin* `mobile` device and scheduled briefs to all `mobile` devices. Receiving phone/desktop turn alerts on the watch — and avoiding duplicate alerts with the phone — would require server-side routing changes or phone coordination anyway. |
| **Extra code needed** | A small Wearable Data Layer bridge service in `:app` plus a compact watch↔phone message schema. | Wire/crypto/WS code shared (via a `:shared` Gradle module) between `:app` and `:wear`. |

### Downstream Decisions (to settle after transport)
- **STT pipeline:** On-watch `SpeechRecognizer` (simplest, small text payload) vs. `AudioRecord` PCM/Opus streamed to phone/server (full control over VAD & Whisper/custom STT).
- **Spoken replies:** Text-only on screen vs. optional short TTS playback via the watch speaker.
- **Hardware trigger:** Digital Assistant registration (`ACTION_ASSIST` / minimal `VoiceInteractionService`) on long-press Home vs. One UI Watch double-press Home + Complication/Tile.

---

## Milestones

1. **M0 — Dev Environment & Wireframe (Done):** `:wear` module, Nix targets, signed install & launch on Galaxy Watch 7.
2. **M1 — Transport & Vertical Slice:** Decide Direct vs. Phone-bridged transport; wire end-to-end "send prompt → stream status → show answer + cancel".
3. **M2 — Voice Quick-Question UX:** Mic capture, EN/DE STT, haptics, `ask_user` prompts, quick follow-up, and **"Open on Phone"** handoff for Markdown responses.
4. **M3 — First-Class Notifications:** Watch-native notifications for replies, questions, and scheduled briefs; ongoing activity chip; phone/watch deduplication and dismissal sync.
5. **M4 — Wrist Shortcuts:** Hardware button / Digital Assistant integration, Tile, and watch-face Complication.
