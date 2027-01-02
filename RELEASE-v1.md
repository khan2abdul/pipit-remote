# Pipit release status (v1 track)

Current artifact version: **0.1.0**

## What works now

- Fedora Rust agent: portal screen capture, GStreamer H.264 (NVENC primary, x264 fallback), TLS 1.3 with pinned P-256 certificate, pairing code + fingerprint prefix, Allow/Deny pairing, Keystore device-key auth, lockout, input control (EIS via ConnectToEIS + reis, portal Notify fallback, /dev/uinput last resort), heartbeat, bounded queues, idle inhibitor, systemd user service.
- Desktop controls: control socket (`0600`), `pipit` CLI (`status`, `pair`, `allow`, `deny`, `unpair`, `disconnect`, `ui`, `logs`), `pipit-tray` with KDE StatusNotifierItem, Tauri 2.13 window, pairing QR dialog, Devices Unpair, strict CSP, DOM built with `textContent`.
- Android app: Kotlin/Compose, minSdk 26, targetSdk 37, pinned TLS 1.3, Android Keystore P-256 key, saved desktop encrypted with Android Keystore AES-256-GCM (legacy EncryptedSharedPreferences data migrated once), QR scanner (CameraX + ZXing), manual pairing, video decode with zoom 1x–3x and pan, rotate, toolbar (sticky modifiers, keys, right click, quality, zoom, fit), keyboard, background pause with auto-reconnect, heartbeat, stats.report every 5 s.
- Network: Tailscale-only default, firewall zone `pipit` with `tailscale0` and only `8443/tcp`; public/LAN closed. Public fallback scripts for DuckDNS are included.
- Security fixes from the 10-finding audit applied; no personal data or secrets in tracked source or binaries.

## Measurements and test evidence

- `cargo test`: 39 agent tests + 4 tray tests pass (one /dev/uinput test is ignored by default and was run manually).
- `./gradlew testDebugUnitTest`: 18 tests pass; signed release APK 2.2 MB.
- Memory (release agent, loopback test client): idle 11 MB RSS; 15 fps / 2.5 Mbps session peak 244 MB, 84 MB after end; 30 fps / 5 Mbps peak 253 MB, 93 MB after end; flat across sessions after the GStreamer reference-cycle fix.
- CPU: about 12% of one core at 15 fps / 2.5 Mbps, about 22% at 30 fps / 5 Mbps (NVENC on RTX 5050).
- 30-minute loopback soak (2026-12-31, installed service): 26,997 frames / 27,897 chunks / 161.8 MB over 1800 s, no disconnect; RSS 93.9 MB idle -> 272.8-278.6 MB active -> 92.7 MB after end, flat (no leak). Frame-gap max was not instrumented in this test client.
- EIS input verified live: absolute pointer coordinates match portal Notify, left/right click, vertical/horizontal scroll, keys `a` and Ctrl+P, and held-key release on disconnect; agent log shows `input backend=eis` and both virtual devices (`Pipit eis absolute device`, `Pipit eis keyboard`).
- Android storage migration verified on iQOO 13 (Keystore AES-256-GCM, legacy prefs migrated, pairing kept). Phone `stats.report` live: 14-15 fps, 4-5 ms p95 decode, 0 drops.
- Protocol v2 test client: agent rejected with `unsupported protocol version v2 (agent speaks v1)` and logged `protocol message rejected`; Android maps the error to **Update required**.
- Reboot: `graphical-session.target` 12:43:55, agent listening 12:43:56 (1 s after login target), tray registered, phone connected at 12:44:08.
- Live reconnect: phone `Reconnecting…` at +1 s, systemd restart at +2 s, phone `Live` at +4 s.
- Crash isolation: killing tray, UI, or `pipitd` during a live session did not stop the session; systemd restarted tray and agent.
- Signed APK certificate SHA-256: `39299c099a80ce62819a7156564157a37f3fb1666cf77dcfd5e74e6b9d22d60d`.

## Limits / known gaps before v1.0.0

- Input latency with a 240 fps camera has not been measured.
- 30-minute mobile-data soak on the phone and formal runs of every P0 acceptance case are still pending. The 30-minute loopback soak against the installed desktop service passed; the phone was in use, and backgrounding ends the session by design.
- `EncryptedSharedPreferences` remains only to migrate data saved by the 0.1.0 app; new saves use AES-256-GCM with an Android Keystore key. Remove the legacy dependency in a later release.
- DuckDNS live update has not been exercised (fallback path only).
- Portal may show one KDE Remote Control prompt per session unless the “do not ask again” box is saved in the dialog.
- Video is view-only on Android; there is no audio, clipboard, file transfer, or multi-monitor support.

## Recent fixes (2027-01-03)

- `x264enc` fallback uses the valid `bframes=0` property.
- Agent startup warms the GStreamer plugin registry and initializes GStreamer
  before listening. Verified by deleting the registry cache and restarting:
  the first session used `nvh264enc` with no fallback and streamed 55 frames.
- Agent capture watchdog: no frames for 6 s fails that encoder with a clear
  error; NVENC falls back to x264, and x264 failure returns `video_error`.
- Phone watchdog: no frames for 7 s ends the session with **No video from
  desktop** and a `pipit logs` hint (in the rebuilt signed APK).
- `PIPIT_ENCODER` environment override for testing fallback encoders.

## Install

See [README.md](README.md). The signed release APK is in `dist/pipit-remote-0.1.0.apk`; the Fedora package is `dist/pipit-fedora-0.1.0-x86_64.tar.gz`. Verify with `cd dist && sha256sum -c SHA256SUMS`.

The release keystore and its password file are kept outside the repository in `~/.config/pipit/`. Back them up; losing them prevents in-place APK updates.
