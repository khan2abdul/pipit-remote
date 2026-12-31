#!/usr/bin/env bash
set -euo pipefail

TOKEN_FILE="${PIPIT_DUCKDNS_TOKEN_FILE:-$HOME/.config/pipit/duckdns.token}"
CONFIG_FILE="${PIPIT_CONFIG:-$HOME/.config/pipit/config.toml}"
DOMAIN="${PIPIT_DUCKDNS_DOMAIN:-}"

if [ ! -f "$TOKEN_FILE" ]; then
    echo "missing DuckDNS token file: $TOKEN_FILE" >&2
    exit 1
fi
mode="$(stat -c '%a' "$TOKEN_FILE")"
if [ "$mode" != "600" ] && [ "$mode" != "400" ]; then
    echo "token file $TOKEN_FILE has mode $mode; set chmod 600" >&2
    exit 1
fi
token="$(tr -d '[:space:]' < "$TOKEN_FILE")"
if [ -z "$DOMAIN" ] && [ -f "$CONFIG_FILE" ]; then
    DOMAIN="$(sed -n 's/^[[:space:]]*public_host[[:space:]]*=[[:space:]]*"\([^"]*\)".*/\1/p' "$CONFIG_FILE" | head -1)"
fi
DOMAIN="${DOMAIN%.duckdns.org}"
if [ -z "$DOMAIN" ]; then
    echo "set PIPIT_DUCKDNS_DOMAIN or network.public_host in $CONFIG_FILE" >&2
    exit 1
fi
case "$DOMAIN" in
    *[!A-Za-z0-9-]*) echo "invalid DuckDNS domain" >&2; exit 1 ;;
esac
case "$token" in
    *[!A-Za-z0-9-]*) echo "invalid DuckDNS token" >&2; exit 1 ;;
esac
reply="$(printf 'url = "https://www.duckdns.org/update?domains=%s&token=%s&ip="\n' "$DOMAIN" "$token" | curl -fsS --max-time 15 --config - 2>/dev/null)"
if [ "$reply" = "OK" ]; then
    echo "DuckDNS updated for ${DOMAIN}.duckdns.org"
else
    echo "DuckDNS update failed: $reply" >&2
    exit 1
fi
