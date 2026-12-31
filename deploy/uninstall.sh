#!/usr/bin/env bash
set -euo pipefail

PURGE=0
if [ "${1:-}" = "--purge" ]; then
    PURGE=1
fi

BIN_DIR="${PIPIT_BIN_DIR:-$HOME/.local/bin}"
UNIT_DIR="${PIPIT_UNIT_DIR:-$HOME/.config/systemd/user}"
APP_DIR="${PIPIT_APP_DIR:-$HOME/.local/share/applications}"
ICON_DIR="${PIPIT_ICON_DIR:-$HOME/.local/share/icons/hicolor/128x128/apps}"
CONF_DIR="${PIPIT_CONFIG_DIR:-$HOME/.config/pipit}"
STATE_DIR="${XDG_STATE_HOME:-$HOME/.local/state}/pipit"

if [ "${PIPIT_SKIP_SYSTEMCTL:-0}" != "1" ] && command -v systemctl >/dev/null 2>&1; then
    systemctl --user disable --now pipit-tray.service pipit.service 2>/dev/null || true
fi

rm -f "$UNIT_DIR/pipit.service" "$UNIT_DIR/pipit-tray.service"
rm -f "$BIN_DIR/pipitd" "$BIN_DIR/pipit" "$BIN_DIR/pipit-tray" "$BIN_DIR/pipit-ui" "$BIN_DIR/duckdns-update.sh"
rm -f "$APP_DIR/pipit.desktop" "$ICON_DIR/pipit.png"

if [ "${PIPIT_SKIP_SYSTEMCTL:-0}" != "1" ] && command -v systemctl >/dev/null 2>&1; then
    systemctl --user daemon-reload
fi

if [ "$PURGE" -eq 1 ]; then
    rm -rf "$CONF_DIR" "$STATE_DIR"
    echo "Removed binaries, units, config, and state."
else
    echo "Removed binaries and units. Kept $CONF_DIR and $STATE_DIR (use --purge to remove)."
fi
