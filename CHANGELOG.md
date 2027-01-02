# Changelog

All notable changes to Pipit are listed here.

## [0.1.0] - 2026-12-31 (updated 2027-01-03)

### Added

- Fedora Rust agent: portal screen capture, GStreamer H.264 (NVENC primary,
  x264 fallback), TLS 1.3 with pinned P-256 certificate, pairing code and
  fingerprint prefix, Allow/Deny pairing, Keystore device-key auth, lockout,
  heartbeat, bounded queues, idle inhibitor, and systemd user services.
- EIS input via portal `ConnectToEIS` and `reis`, with portal `Notify*` fallback
  and `/dev/uinput` last-resort fallback.
- Desktop controls: control socket, `pipit` CLI, `pipit-tray`, Tauri window,
  QR pairing, unpair, logs viewer, and strict CSP.
- Android app: Kotlin/Compose viewer, pinned TLS, QR scanner, touch and
  keyboard input, zoom/pan, rotate, quality controls, auto-reconnect, and
  background pause.
- Android Keystore AES-256-GCM storage for the saved desktop, with one-time
  migration from legacy `EncryptedSharedPreferences`.
- Phone `stats.report` every 5 seconds; agent logs decoded fps, p95 decode
  time, and dropped frames.
- Server reconnect grace period (5 s), protocol version detail in errors, and
  `unsupported protocol version v2 (agent speaks v1)` reply.
- Fedora release tarball and signed Android release APK in `dist/`.

### Fixed

- `x264enc` fallback pipeline property `b-frames=0` changed to `bframes=0`.
- GStreamer plugin registry is warmed at agent startup before listening, so
  the first session after a registry rebuild does not fail NVENC parsing.
- Video stall detection: an encoder that produces no frames for 6 seconds now
  fails with a clear error instead of leaving the phone on a blank screen.
- Android no-video watchdog: a live session with no frames for 7 seconds ends
  with **No video from desktop** and a log hint.
- Encoder errors include the encoder name for faster diagnosis.
- Memory leak in the GStreamer capture callback removed; RSS returns to idle
  levels after a session.
- Security audit fixes: control socket hardening, QR host validation, unpair
  command, DuckDNS token handling, private state directory, systemd hardening,
  connection cap, and release signing.
