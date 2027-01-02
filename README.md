# Pipit

Pipit lets you view and control your Fedora KDE desktop from an Android phone over your private Tailscale network. It has three parts:

- **Pipit agent** (`pipitd`, `pipit`): Rust daemon on Fedora. Captures the screen, encodes H.264, serves TLS WebSocket, and injects pointer and keyboard input.
- **Pipit tray and window** (`pipit-tray`, `pipit-ui`): KDE tray helper and Tauri desktop window.
- **Pipit Remote** (Android): camera scanner, video viewer, touch and keyboard controls.

Use one owner, one desktop, and one phone. There is no public port by default. Video is view-only on Android in this release; input from touch and keyboard is supported.

## What you need

### Fedora desktop

- Fedora Linux with KDE Plasma on Wayland.
- Tailscale installed, logged in, and connected.
- GStreamer with `nvh264enc` (NVIDIA) or `x264enc` fallback.
- `xdg-desktop-portal-kde` (RemoteDesktop v2) for the screen capture and input permission dialog. Input uses EIS (libei) first, with the portal `Notify*` methods and `/dev/uinput` as fallbacks.

For building from source:

```bash
sudo dnf install gstreamer1-devel gstreamer1-plugins-base-devel gtk3-devel webkit2gtk4.1-devel libsoup3-devel
```

Rust (stable via rustup) is also needed to build.

### Android phone

- Android 8.0 or newer.
- Tailscale app installed and connected to the same tailnet.
- Camera permission for QR pairing.

## Install on Fedora

### Option A: use the release package

The `dist/` folder has a Fedora x86_64 package and the Android APK. Check the checksums first:

```bash
cd dist
sha256sum -c SHA256SUMS
```

Install the Fedora package:

```bash
tar xzf pipit-fedora-0.1.0-x86_64.tar.gz
cd pipit-fedora-0.1.0-x86_64
./deploy/install.sh
systemctl --user restart pipit.service pipit-tray.service
pipit status
```

`install.sh` copies the binaries to `~/.local/bin`, installs the user units, desktop entry, and icon, and enables the units. It creates `~/.config/pipit/config.toml` only if the file does not exist.

### Option B: build from source

```bash
git clone <your-repo-url>
cd pipit
(cd agent && cargo build --release)
(cd desktop && cargo build --release)
./deploy/install.sh
systemctl --user restart pipit.service pipit-tray.service
pipit status
```

The agent service starts at graphical login. To check it:

```bash
systemctl --user status pipit.service pipit-tray.service
pipit logs
```

## Install on Android

1. Download `dist/pipit-remote-0.1.0.apk` from this repository.
2. Copy it to the phone.
3. Open the APK and allow installation from this source when Android asks.
4. Open **Pipit Remote**.

The APK is signed. The signing certificate SHA-256 is in [dist/RELEASE.md](dist/RELEASE.md); `dist/SHA256SUMS` holds the file checksums.

## Close the firewall first

Tailscale traffic stays private when `tailscale0` is allowed only on port 8443. Wi-Fi and public interfaces must stay closed. Run these as admin on the Fedora desktop, then verify:

```bash
sudo firewall-cmd --permanent --zone=FedoraWorkstation --remove-port=1025-65535/tcp
sudo firewall-cmd --permanent --zone=FedoraWorkstation --remove-port=1025-65535/udp
sudo firewall-cmd --permanent --zone=trusted --remove-interface=tailscale0
sudo firewall-cmd --permanent --new-zone=pipit
sudo firewall-cmd --permanent --zone=pipit --set-target=default
sudo firewall-cmd --permanent --zone=pipit --add-interface=tailscale0
sudo firewall-cmd --permanent --zone=pipit --add-port=8443/tcp
sudo firewall-cmd --reload

firewall-cmd --zone=FedoraWorkstation --list-all
firewall-cmd --zone=trusted --list-all
firewall-cmd --zone=pipit --list-all
```

Expected: `FedoraWorkstation` has only `dhcpv6-client`; `trusted` has no interface; `pipit` has `tailscale0` and only `8443/tcp`. If a command reports the zone already exists on a later run, that is fine.

If you need `ssh` over Wi-Fi, add it with `sudo firewall-cmd --permanent --zone=FedoraWorkstation --add-service=ssh && sudo firewall-cmd --reload`.

## Pair your phone

1. On the Fedora desktop, open the tray menu and choose **Pair a phone...**, or run `pipit pair`. The desktop window can also show the pairing dialog.
2. A QR code, 6-digit code, certificate fingerprint prefix, host, and countdown appear. The terminal `pipit pair` also prints a QR and a `pipit://pair?...` URI.
3. In Pipit Remote, open **Pair a desktop**. Tap **Connect and pair** after entering the host, port, device name, code, and fingerprint, or use **Scan QR code** at the bottom to fill them automatically.
4. When the phone asks to pair, choose **Allow** in the tray, window, or run `pipit allow`. **Deny** stores nothing.
5. On first connection, KDE shows a **Remote Control Requested** dialog. Tick **Allow the application to do this without asking next time** and click **Allow**. This lets `pipitd` capture the screen and send input.

Host values:

- Tailscale: your desktop's Tailscale IPv4 address (find it with `tailscale ip -4`) and port `8443`.
- Public fallback: your DuckDNS host and port `8443`, only if you set up the fallback path below.

Run `pipit status` to see the current state, paired devices, and session stats.

## Use the phone

Open **Pipit Remote** and tap **Open desktop**. Keep Pipit Remote in the foreground. When you switch to another app or lock the phone, the session pauses. Returning to Pipit Remote reconnects automatically; **End session** ends it and shows the error screen.

### Touch

| Gesture | Action |
|---|---|
| Tap | Left click at the tapped point |
| Double tap | Double click |
| Long press (0.5 s) | Right click |
| Press and drag at 1x | Left button drag |
| One-finger drag while zoomed | Move the zoomed view |
| Two-finger drag | Scroll at 1x, move the view when zoomed |
| Pinch | Zoom from 1x to 3x |
| Two-finger tap | Right click |

### Tools

Tap the **Tools** handle at the bottom to open the toolbar:

- **Keys**: ASCII keyboard for the desktop.
- **Ctrl**, **Alt**, **Shift**, **Super**: sticky modifiers for the next key.
- **Esc**, **Tab**, **Enter**, **Backspace**: direct keys.
- **R.Click**: right click at the current pointer position.
- **Quality**: Low (10 fps / 1 Mbps), Medium (15 fps / 2.5 Mbps), High (30 fps / 5 Mbps), Auto.
- **−**, **+**, **Fit**: zoom controls.
- **Rotate**: switch between portrait and landscape.
- **End**: end the session.

Tap **Close** to collapse the toolbar.

## Desktop tray and window

- The tray icon shows idle, pairing, active session, or agent offline.
- The tray menu can pair a phone, allow or deny a pairing request, disconnect the phone, open the Pipit window, and open logs.
- Start the window with the tray item **Open Pipit**, the application menu **Pipit**, or `pipit ui`. Only one window runs at a time.
- Closing the window stops the window only. The agent and phone session keep running.
- Killing the tray or window does not stop a phone session. systemd restarts the tray.

## Command line

```bash
pipit status                  # state, network, listen address, devices, session stats
pipit pair                    # open a pairing window and print QR / details
pipit allow                   # allow the waiting phone request
pipit deny                    # deny the waiting phone request
pipit unpair <device-prefix>  # remove a paired device (at least 4 hex chars)
pipit disconnect              # end the active phone session
pipit ui                      # open the desktop window
pipit logs                    # show recent agent logs from journald
```

## Configuration

Edit `~/.config/pipit/config.toml`, then restart the service:

```bash
systemctl --user restart pipit.service
```

Default Tailscale path:

```toml
[network]
path = "tailscale"
bind = "0.0.0.0"
port = 8443
public_host = ""
```

The agent binds `0.0.0.0:8443`; only `tailscale0` can reach it through the firewall. `bind = "127.0.0.1"` is the safe default when no config file exists. The agent waits for the Wayland/KDE session, the portal, and the Tailscale address before listening.

### Public fallback (optional)

Use this only if Tailscale is not available:

```toml
[network]
path = "public"
bind = "0.0.0.0"
port = 8443
public_host = "example.duckdns.org"
```

Then:

1. Forward TCP `8443` on your router to the desktop.
2. Allow only `8443/tcp` in firewalld on the public zone; keep wide ranges closed.
3. Save your DuckDNS token in `~/.config/pipit/duckdns.token` with mode `0600`.
4. Install the timer:

```bash
cp deploy/pipit-duckdns.service deploy/pipit-duckdns.timer ~/.config/systemd/user/
systemctl --user daemon-reload
systemctl --user enable --now pipit-duckdns.timer
```

`duckdns-update.sh` reads the token from the mode-0600 file, validates the domain and token, and updates DuckDNS through stdin (the token does not appear in the process command line). The timer runs every 5 minutes.

## State, backup, and re-pair

State lives in `~/.local/state/pipit/` with mode `0700`:

- `cert.pem`, `key.pem`: desktop certificate and private key (`0600`).
- `allowlist.json`: paired phones (`0600`).
- `lockout.json`: failed-auth lockout records (`0600`).
- `portal.token`: desktop portal restore token (`0600`).

Back up or restore the whole directory:

```bash
systemctl --user stop pipit.service
tar -C "$HOME/.local/state" -cpf pipit-state-backup.tar pipit
systemctl --user start pipit.service
```

Restore it on the same path with its permissions. Losing this state forces every phone to pair again.

Regenerate the desktop certificate (the phone must pair again):

```bash
systemctl --user stop pipit.service
pipitd cert regenerate --state-dir ~/.local/state/pipit --yes
systemctl --user start pipit.service
pipit pair
```

The phone shows a fingerprint mismatch on the old pairing. Tap **Back to pairing** and pair with the new code and fingerprint prefix.

To remove a phone without a new certificate, use `pipit unpair <prefix>` from `pipit status`, or the **Unpair** button in the desktop window **Devices** panel.

## Uninstall

```bash
./deploy/uninstall.sh
```

This stops and disables the units and removes the binaries, units, desktop entry, and icon. It keeps `~/.config/pipit` and `~/.local/state/pipit`. Add `--purge` to remove both directories too. Removing state means pairing again.

## Troubleshooting

- **`pipit status` cannot connect**: run `systemctl --user status pipit.service` and `pipit logs`.
- **Tray icon missing**: run `systemctl --user status pipit-tray.service`. KDE needs `org.kde.StatusNotifierWatcher`, included with Plasma.
- **Window does not open**: build `desktop/` and run `pipit ui`. If GTK/WebKit development packages are missing, install `gtk3-devel webkit2gtk4.1-devel libsoup3-devel` and rebuild.
- **Phone cannot connect**: check Tailscale on both devices, `pipit status` shows `network=tailscale`, and port 8443 is allowed only on `tailscale0`.
- **Portal prompt each session**: accept the KDE **Remote Control Requested** dialog with **Allow the application to do this without asking next time** ticked once.
- **Session pauses**: Pipit Remote pauses when it leaves the foreground. Return to the app and it reconnects automatically.
- **Input does not respond**: check `pipit logs` for `input backend=eis` or `using portal Notify input`. Make sure the KDE Remote Control permission is allowed and `/dev/uinput` has an ACL for your user if the fallback is needed.
- **QR code not scanning**: increase screen brightness on the desktop, hold the phone steady, or enter the fields by hand.

## Security

- TLS 1.3 only with a self-signed P-256 certificate and a full SHA-256 pin stored on the phone.
- Pairing uses a one-time 6-digit code, a 64-bit certificate fingerprint prefix, and explicit Allow/Deny on the desktop.
- The phone proves its identity with an Android Keystore P-256 key and a short-lived nonce.
- Failed auth is locked out for 15 minutes after 5 failures.
- No pairing codes, nonces, signatures, restore tokens, private keys, or full fingerprints are written to logs.
- The agent has no root access; it runs as your user service. The local control socket is mode `0600` in a private runtime directory.
- Pointer and keyboard input go through the portal EIS connection when available. If EIS is not ready, the agent uses portal `Notify*` input; if that fails, it opens a virtual `/dev/uinput` device owned by your user.
- Desktop UI: network data is inserted with `textContent` only, never `innerHTML`; a strict Content-Security-Policy is set.
- Firewall: only `tailscale0` can reach port `8443`; Wi-Fi/LAN and public interfaces cannot.

Report security problems privately to the maintainer; do not open a public issue with exploit details.

## Project layout

```text
agent/      Rust agent: pipitd, pipit, pipit-tray, tests
desktop/    Tauri 2 desktop window source and UI
android/    Android app: Kotlin, Jetpack Compose, CameraX, ZXing
deploy/     systemd units, install/uninstall scripts, DuckDNS helper, config example
dist/       Ready-to-use Android APK and Fedora x86_64 package with checksums
```

## Development and tests

```bash
# Rust agent tests
(cd agent && cargo test)

# Android unit tests and debug APK
(cd android && ./gradlew testDebugUnitTest assembleDebug)

# Signed release APK (needs keystore properties; see below)
(cd android && ./gradlew assembleRelease)
```

Release signing reads `~/.config/pipit/android-keystore.properties` (mode `0600`) with `storeFile`, `storePassword`, `keyAlias`, and `keyPassword`. Do not commit the keystore or its password file. Override the path with `PIPIT_KEYSTORE_PROPERTIES`.

The desktop window builds with Tauri 2:

```bash
cd desktop
cargo build --release
```

## Changelog

See [CHANGELOG.md](CHANGELOG.md) for changes in this release.

## License

MIT. See [LICENSE](LICENSE).
