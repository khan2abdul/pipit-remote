# Pipit Remote — Android app

Status: In progress. Debug APK builds. Device tests pending.

## Build

```sh
cd android
./gradlew assembleDebug
```

Output:

`android/app/build/outputs/apk/debug/app-debug.apk`

Unit tests:

```sh
./gradlew testDebugUnitTest
```

## What is implemented

- Compose UI screens: Welcome, Pair a desktop, Connecting, Pairing success,
  Remote session, Settings, Error.
- P-256 device key in Android Keystore.
- Pairing code flow and device key registration.
- Custom `X509TrustManager` and `HostnameVerifier` for self-signed certificate
  pinning.
- TLS 1.3 only.
- OkHttp WebSocket with JSON control messages and binary `PIT1` chunks.
- H.264 `MediaCodec` decoder into a `SurfaceView`.
- Encrypted storage for host, port, device ID, and certificate pin.
- Unpair clears stored state.

## Not implemented in S4

- Touch and keyboard input. S5.
- Trackpad mode. S5/v2.
- Background service. v1 is foreground only.
- Audio, clipboard, file transfer.
- Adaptive bitrate.

## Known build warnings

- `EncryptedSharedPreferences` and `MasterKey` are deprecated in
  `androidx.security:security-crypto:1.1.0`. Replace with a Keystore-backed
  DataStore before release.
- `app-debug.apk` is about 20 MB because debug builds include tooling and
  unminified Compose libraries.

## Device tests on iQOO 13

Passed on 2026-12-31 with wireless ADB:

- Install and pair.
- Wrong pin rejection: `certificate pin mismatch`.
- Video: 1280x720 desktop visible over Tailscale.
- App data clear forces re-pair.
- Background pause: "Session paused" + Reconnect.
- End session: "Session ended".

Passed later on 2026-12-31:

- Mobile data over Tailscale (cellular only, direct IPv6, 73-150 ms).
  Session stayed live across Wi-Fi -> cellular. Auto-reconnect after an agent
  restart resumed video.
- Certificate regenerate: old pin rejected, "Back to pairing", re-pair worked.

Still pending:

- 10-minute LAN view and 10-minute session. Need the phone idle in Pipit.
- S5 input tests on the phone. Tap, drag, long press, scroll, keyboard,
  sticky modifiers, latency.

S5 controls added to the session screen:

- Touch layer on the video: tap (left click), double tap, long press (right
  click), drag, two-finger scroll, two-finger tap (right click).
- Tools handle opens the floating toolbar: Keys, Ctrl, Alt, Shift, Super,
  Esc, Tab, Enter, Backspace, Quality, End, Close.
- Keys opens an ASCII keyboard sheet (letters, numbers, symbols, Shift).
- Sticky modifiers clear after the next non-modifier key.
- Auto-reconnect with a "Reconnecting..." pill on socket loss or network
  change.

Fixed from the device run:

- End session no longer shows "Connection reset".
- Video decoder stops cleanly when leaving the session.
- Keep screen on while the session is live.

## QR pairing

Tap **Scan QR code** on the Pair screen. The phone reads
`pipit://pair?host=...&port=...&code=...&fp=...` from the desktop window or
`pipit pair` terminal QR, fills the fields, and starts pairing. Camera
permission is requested on first use. Manual entry still works.
