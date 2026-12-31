# Security

Please report security problems privately to the project maintainer. Do not
open a public issue with exploit details.

Keep these rules when using or contributing to Pipit:

- Never commit the desktop state directory (`cert.pem`, `key.pem`,
  `allowlist.json`, `lockout.json`, `portal.token`).
- Never commit the Android release keystore, `android-keystore.properties`, or
  the DuckDNS token file.
- Do not commit screenshots, logs, or config files that contain real pairing
  codes, tokens, private addresses, or personal data.
- Run the agent as a systemd user service, not as root.
- Keep port 8443 reachable only on `tailscale0`. Do not open public ports
  unless you choose the public fallback path and limit it to 8443/tcp.
