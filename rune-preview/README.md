# Dewpoint for Windows

This directory contains the production Rune app. The historical executable name is `dewpoint-rune-preview.exe`. Release packaging names it `dewpoint.exe`.

Work from the repository root on **main**. Run `python -B rune-parity/check.py rune` for the frontend tests or `python -B rune-parity/check.py` for the full device-free suite. Use `cargo dewpoint-run -- --preview` to open a preview. A release build with no arguments opens the live app and may reconnect to a remembered device.

See the [build and launch guide](../README.md#build-from-source), [SDK provenance and patches](../README.md#vendored-rune-sdk), [contributor guide](../AGENTS.md) and [release guide](../rune-parity/RELEASE.md). Changes to this directory's Cargo version alone never request publication.
