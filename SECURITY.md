# Security Policy

## Design

- Dewpoint is local-first: no accounts, no telemetry, no cloud services.
- The local API server binds to `127.0.0.1` only and is meant for local clients. It stays off until explicitly enabled. Read-only is the default; writes require a separate local per-listener choice. A remote or voice request cannot upgrade that mode.
- Bluetooth Low Energy traffic goes to supported devices. Experimental CARTA monitoring includes a UTC clock sync after subscribing.
- Data is stored locally in `%APPDATA%\Dewpoint\store.json` (override with `DEWPOINT_DATA_DIR`).
- Automatic updates are verified before install: the `latest.json` manifest must carry a valid Ed25519 signature from the public key compiled into the app, its sequence number must be newer than the last accepted manifest, and the downloaded package must match the manifest hash. Release assets are built and signed in GitHub Actions after a verified increase to [VERSION](VERSION) on `main`; the signing key exists only as the `DEWPOINT_UPDATE_SIGNING_KEY` Actions secret.

## Reporting the affected version

Include the installed version from `dewpoint.exe --version` or the commit if testing a development build. Compare with the [latest stable release](https://github.com/noahs710/dewpoint/releases/latest). Main may contain changes ahead of that release.

## Reporting a Vulnerability

Please do not open a public issue for security problems. Report them through GitHub private vulnerability reporting (Security tab, "Report a vulnerability") on the repository. Include steps to reproduce, affected version and impact. You will get a response as soon as possible, and credit if you want it.
