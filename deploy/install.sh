#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
BIN_DIR="${PIPIT_BIN_DIR:-$HOME/.local/bin}"
CONF_DIR="${PIPIT_CONFIG_DIR:-$HOME/.config/pipit}"
UNIT_DIR="${PIPIT_UNIT_DIR:-$HOME/.config/systemd/user}"
APP_DIR="${PIPIT_APP_DIR:-$HOME/.local/share/applications}"
ICON_DIR="${PIPIT_ICON_DIR:-$HOME/.local/share/icons/hicolor/128x128/apps}"

mkdir -p "$BIN_DIR" "$CONF_DIR" "$UNIT_DIR" "$APP_DIR" "$ICON_DIR"

SRC_BIN_DIR="${PIPIT_SRC_BIN_DIR:-$ROOT/bin}"
if [ ! -d "$SRC_BIN_DIR" ]; then
    SRC_BIN_DIR=""
fi
for bin in pipitd pipit pipit-tray; do
    if [ -n "$SRC_BIN_DIR" ] && [ -x "$SRC_BIN_DIR/$bin" ]; then
        src="$SRC_BIN_DIR/$bin"
    else
        src="$ROOT/agent/target/release/$bin"
    fi
    if [ ! -x "$src" ]; then
        echo "missing $src. Build first: (cd agent && cargo build --release)" >&2
        exit 1
    fi
    install -m 755 "$src" "$BIN_DIR/$bin"
done

if [ -n "$SRC_BIN_DIR" ] && [ -x "$SRC_BIN_DIR/pipit-ui" ]; then
    ui_src="$SRC_BIN_DIR/pipit-ui"
else
    ui_src="$ROOT/desktop/target/release/pipit-ui"
fi
if [ -x "$ui_src" ]; then
    install -m 755 "$ui_src" "$BIN_DIR/pipit-ui"
else
    echo "warning: pipit-ui not built; install webkit2gtk4.1-devel gtk3-devel and run (cd desktop && cargo build --release)" >&2
fi

if [ ! -f "$CONF_DIR/config.toml" ]; then
    install -m 600 "$ROOT/deploy/config.example.toml" "$CONF_DIR/config.toml"
fi

if [ -f "$ROOT/deploy/duckdns-update.sh" ]; then
    install -m 755 "$ROOT/deploy/duckdns-update.sh" "$BIN_DIR/duckdns-update.sh"
fi
install -m 644 "$ROOT/deploy/pipit.service" "$UNIT_DIR/pipit.service"
install -m 644 "$ROOT/deploy/pipit-tray.service" "$UNIT_DIR/pipit-tray.service"
install -m 644 "$ROOT/deploy/pipit.desktop" "$APP_DIR/pipit.desktop"
install -m 644 "$ROOT/desktop/icons/icon.png" "$ICON_DIR/pipit.png"

if command -v update-desktop-database >/dev/null 2>&1; then
    update-desktop-database "$APP_DIR" >/dev/null 2>&1 || true
fi

if [ "${PIPIT_SKIP_SYSTEMCTL:-0}" != "1" ] && command -v systemctl >/dev/null 2>&1; then
    systemctl --user daemon-reload
    systemctl --user enable pipit.service pipit-tray.service
    echo "Installed. Start with: systemctl --user restart pipit.service pipit-tray.service"
else
    echo "Installed files. systemctl step skipped."
fi
