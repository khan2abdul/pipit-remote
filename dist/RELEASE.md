# Pipit 0.1.0

## Files

- `pipit-remote-0.1.0.apk`: Android app, signed release build (minified).
- `pipit-fedora-0.1.0-x86_64.tar.gz`: Fedora x86_64 binaries and deploy files.
- `SHA256SUMS`: SHA-256 of the two files above.

Verify with:

```bash
cd dist
sha256sum -c SHA256SUMS
```

## Android signing certificate

- Subject: `CN=Pipit, OU=Remote, O=Pipit, C=IN`
- SHA-256: `39299c099a80ce62819a7156564157a37f3fb1666cf77dcfd5e74e6b9d22d60d`

## Notes

- Android: minSdk 26, targetSdk 37. View, touch, zoom, keyboard, QR pairing.
- Fedora package contains `pipitd`, `pipit`, `pipit-tray`, `pipit-ui`, and
  `deploy/install.sh`.
- The release keystore is not in this repository.
