# Pipit deploy guide

This guide installs the Pipit agent, tray helper, and desktop window for one
Fedora user. The default network path is Tailscale only. No public port is open
by default.

## Build

```bash
cd remote-desktop
(cd agent && cargo build --release)
(cd desktop && cargo build --release)
```

The desktop window needs GTK 3 and WebKitGTK 4.1 development files:

```bash
sudo dnf install gtk3-devel webkit2gtk4.1-devel libsoup3-devel
```

## Install

```bash
./deploy/install.sh
systemctl --user restart pipit.service pipit-tray.service
pipit status
```

`install.sh` copies `pipitd`, `pipit`, `pipit-tray`, and `pipit-ui` to
`~/.local/bin`. It installs `pipit.service`, `pipit-tray.service`, the desktop
entry, and the icon. It creates `~/.config/pipit/config.toml` only if the file
is missing, so later edits are kept. It enables the two user units.

The agent waits up to 60 s for `WAYLAND_DISPLAY`, KDE, the portal, and the
Tailscale address before it listens.

## Pair a phone

1. Open the tray menu and choose **Pair a phone...**, or run `pipit pair`.
2. The window shows a QR code plus the code, fingerprint prefix, host, and
   countdown. The terminal prints a QR and `pipit://pair?...` URI too.
3. In Pipit Remote tap **Scan QR code** and point the camera at the QR, or
   enter the details by hand.
4. When the phone asks to pair, choose **Allow** in the tray or run
   `pipit allow`. **Deny** stores nothing.
5. `pipit status` shows the paired device and the session state.

The CLI works without the tray or window:

```bash
pipit pair
pipit status
pipit allow
pipit deny
pipit disconnect
pipit ui
pipit logs
```

## State and backup

State lives in `~/.local/state/pipit/`:

- `cert.pem`, `key.pem`: desktop certificate and private key (mode 0600).
- `allowlist.json`: paired phones and public keys (mode 0600).
- `lockout.json`: failed-auth lockout records (mode 0600).
- `portal.token`: desktop portal restore token (mode 0600).

Back up the whole directory with its permissions:

```bash
systemctl --user stop pipit.service
tar -C "$HOME/.local/state" -cpf pipit-state-backup.tar pipit
systemctl --user start pipit.service
```

Restore on the same path, keep the permissions, then start the service. Losing
this state forces every phone to pair again.

## Re-pair and rotate the certificate

Regenerating the certificate breaks the old pin. The phone must pair again.

```bash
systemctl --user stop pipit.service
~/.local/bin/pipitd cert regenerate --state-dir ~/.local/state/pipit --yes
systemctl --user start pipit.service
pipit pair
```

The phone now shows a pin mismatch on the old pairing. Tap **Back to pairing**
and pair with the new code and fingerprint prefix.

To re-pair without a new certificate, run `pipit pair` again. If the phone
keeps the same Keystore key, its old allowlist record is replaced.

## Network

Edit `~/.config/pipit/config.toml`, then restart `pipit.service`.

Default Tailscale path:

```toml
[network]
path = "tailscale"
bind = "0.0.0.0"
port = 8443
public_host = ""
```

Firewall close plan (needs owner approval before running):

Close the wide ranges on the public/LAN zone and restrict `tailscale0` to port
8443 only (do not leave `tailscale0` in the `trusted` zone):

```bash
sudo firewall-cmd --permanent --zone=FedoraWorkstation --remove-port=1025-65535/tcp
sudo firewall-cmd --permanent --zone=FedoraWorkstation --remove-port=1025-65535/udp
sudo firewall-cmd --permanent --zone=trusted --remove-interface=tailscale0
sudo firewall-cmd --permanent --new-zone=pipit
sudo firewall-cmd --permanent --zone=pipit --set-target=default
sudo firewall-cmd --permanent --zone=pipit --add-interface=tailscale0
sudo firewall-cmd --permanent --zone=pipit --add-port=8443/tcp
sudo firewall-cmd --reload
```

The `new-zone=pipit` line reports "already exists" on a second run; that is fine.
Verify with:

```bash
firewall-cmd --zone=FedoraWorkstation --list-all
firewall-cmd --zone=trusted --list-all
firewall-cmd --zone=pipit --list-all
```

Expected: `FedoraWorkstation` has only `dhcpv6-client`; `trusted` has no
interfaces; `pipit` has `tailscale0` and only `8443/tcp`. This also blocks SSH
and other services from the tailnet except 8443. If you need SSH over Wi-Fi,
add `--add-service=ssh` to `FedoraWorkstation`.

Public fallback path (only if Tailscale is not usable):

```toml
[network]
path = "public"
bind = "0.0.0.0"
port = 8443
public_host = "example.duckdns.org"
```

Then:

1. Forward TCP 8443 on the router to this desktop.
2. Open only TCP 8443 in firewalld (remove the wide ranges above).
3. Save the DuckDNS token in `~/.config/pipit/duckdns.token` with mode 0600.
4. Install the timer:

```bash
cp deploy/pipit-duckdns.service deploy/pipit-duckdns.timer ~/.config/systemd/user/
systemctl --user daemon-reload
systemctl --user enable --now pipit-duckdns.timer
```

`duckdns-update.sh` checks the token file mode, reads `public_host` from the
config, and calls the DuckDNS update endpoint. The timer runs every 5 minutes.

## Logs

Agent and tray write to journald through systemd:

```bash
pipit logs
journalctl --user -u pipit.service -n 100 --no-pager
journalctl --user -u pipit-tray.service -n 100 --no-pager
```

Logs include start, stop, network path, pairing open/allow/deny, auth failures,
lockout, session start/end, disconnect source, resolution changes, and pipeline
errors. Logs never include pairing codes, nonces, signatures, restore tokens,
private keys, full fingerprints, or public keys.

## Crash isolation

- Killing `pipit-ui` or `pipit-tray` does not stop the phone session. systemd
  restarts the tray; reopen the window with `pipit ui` or the tray menu.
- Killing `pipitd` makes systemd restart it. The phone reconnects.
- The window is single-instance. A second launch focuses the open window.
- Closing the window exits the WebView processes; the agent and tray stay.

## Uninstall

```bash
./deploy/uninstall.sh
```

This stops and disables the units and removes the binaries, units, desktop
entry, and icon. It keeps `~/.config/pipit` and `~/.local/state/pipit`. Add
`--purge` to remove both directories too. Removing state means pairing again.

## Troubleshooting

- `pipit status` fails to connect: check `systemctl --user status pipit.service`
  and `pipit logs`.
- Tray not visible: check `systemctl --user status pipit-tray.service`; KDE
  needs `org.kde.StatusNotifierWatcher`, which ships with Plasma.
- Window missing: build `desktop/` and run `pipit ui`.
- Pairing request hangs: the phone waits until **Allow** or **Deny**.
