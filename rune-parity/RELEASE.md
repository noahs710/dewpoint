# Dewpoint release process

Releases are automatic. Bump the version in source, commit, push to `main`.

## Bump (one version, two files)

Change both lines to the same value (plain SemVer, e.g. `1.0.1`):

- `rune-preview/Cargo.toml` line 3: `version = "1.0.0"` (source of truth for the app, `DEWPOINT_BUILD_VERSION` and the tag)
- `installer/Cargo.toml` line 3: `version = "1.0.0"` (Dewpoint Setup version)

`python rune-parity/release_updater.py --print-version` prints the version and fails if the two files disagree.
Then `git commit` and `git push origin main`. Wait for the Release workflow to finish successfully before pushing the next version bump: GitHub concurrency serializes active runs but can replace a pending run with a newer one. This is how to guarantee each approved version bump is published.

## Version scheme

- **Unchanged version = no release.** Pushes that do not change the version skip the build job entirely (the tag `v<version>` already exists), so ordinary commits never publish anything.
- **Only bump when a build has been tested and is ready for others.**
- Allowed forms: `X.Y.Z` (normal release / patch / minor) or `X.Y.Z-rN` with `N >= 1` (hotfix revision of that version: `0.3.0-r1`, `0.3.0-r2`, ...). `release_updater.py` rejects any other suffix.
- Hotfix revisions sort after their base release and before the next patch: `0.3.0 < 0.3.0-r1 < 0.3.0-r2 < 0.3.1`. This ordering is provided by the local Rune patch `rune-preview/sdk-version-revision.patch` (applied in the vendored SDK, pinned by `revision_version_tests.rs`), so existing installs are offered `0.3.0-r1` over `0.3.0`.
- Next normal release drops the suffix: bump to `0.3.1` (both Cargo.toml files).

## Shipped runtime notes

- Optional local AI (ears + sight) is not part of the release package. It installs on
  demand into %LOCALAPPDATA%\Dewpoint\ai (override DEWPOINT_AI_DIR) and is verified
  by SHA-256; status/install/uninstall/enable/disable via dewpoint-ai-cli.
- Voice control and the HUD overlay are optional at runtime: voice is off until started
  (selectable wake word, 1.5-10 s phrase window, default 4 s); the HUD is a frameless,
  always-on-top overlay with Full/Compact/Tiny/Micro layouts.
- Settings and profiles are device-family aware (Peak Pro vs Proxy fields; CARTA
  read-only rows); the connected family and last-used preferences are remembered in the
  local store.
- CARTA monitor is read-only and uses a UTC clock-sync handshake after subscribe, up to
  3 read retries, a 6 s scan settle window, and CARTA-report.txt log events.

## What the workflow does (`.github/workflows/release.yml`)

On every push to `main` (or manual `workflow_dispatch`, where an optional `version` input must equal the source version):

1. **version job**: reads `rune-preview/Cargo.toml` (checked against `installer/Cargo.toml`), builds tag `v<version>`.
   - Skips when a complete stable GitHub Release for `v<version>` already exists with all four assets.
   - Fails loudly for incomplete, draft or prerelease assets, orphan tags, and failed remote tag queries. Inspect and recover explicitly; no automatic release/tag deletion.
   - Verifies that the previous manifest matches the stable release identity, the source version advances the stable feed, and the sequence is a positive integer; derives the next `sequence` (1 for the first release).
2. **release job** (only when needed): Rust 1.98.1, cached build, runs device-free core/API/voice/AI/Rune/installer regressions and release version tests before building and signing; builds `dewpoint-rune-preview.exe` with `DEWPOINT_BUILD_VERSION`, builds `dewpoint-setup.exe`, collects dependency notices, runs `release_updater.py` to package the release ZIP, copy `Dewpoint-Setup.exe`, sign `latest.json` with secret `DEWPOINT_UPDATE_SIGNING_KEY` and write `SHA256SUMS` + `release-receipt.json`.
3. Verifies both built executable versions, publishes the GitHub Release for `v<version>` with `--latest` (the tag is created with the release, so no tag-push loop is possible), verifies the tagged commit is the exact workflow source, then downloads every asset from both `/releases/download/v<version>/` and `/releases/latest/download/` and checks HTTP status and SHA-256 against `SHA256SUMS`. The checksum file itself is compared with the local file hash. Any post-publication verification error fails the workflow but does not automatically delete a public release; inspect the published assets before proceeding.

The first release needs no prior tag or release: `should_release=true`, sequence `1`.

### Repository secret

`DEWPOINT_UPDATE_SIGNING_KEY` = base64 32-byte Ed25519 seed (same key embedded in `rune-preview/src/updater.rs` and `installer/src/main.rs`). Set once:

```powershell
gh secret set DEWPOINT_UPDATE_SIGNING_KEY --repo noahs710/dewpoint < work/release/dewpoint-update-seed.txt
```

Never commit the seed file. `release_updater.py` refuses to sign if the seed does not match the public keys compiled into the installer and the app.

## Published assets (tag `v<version>`)

| Asset | Purpose |
| --- | --- |
| `Dewpoint-<version>-windows-x64.zip` | Human download (root `Dewpoint/`: `dewpoint.exe`, launchers, README, SHA256.txt, Licenses/) and the signed update/installer payload |
| `Dewpoint-Setup.exe` | Tiny per-user installer (limit 5 MiB) that downloads and verifies this release |
| `latest.json` | Ed25519-signed schema 1 manifest, `app=Dewpoint`, `artifact=dewpoint`, `channel=stable`, target `windows-x86_64`, relative URL = ZIP asset name |
| `SHA256SUMS` | SHA-256 of the ZIP, installer and `latest.json` |

Feed URL used by the app and installer: `https://github.com/noahs710/dewpoint/releases/latest/download/latest.json`.
Relative asset URLs resolve to `https://github.com/noahs710/dewpoint/releases/latest/download/<asset>`.

## Local dry run (same steps as CI)

```powershell
$env:CARGO_TARGET_DIR = 'C:\xb'   # any target dir; this machine uses C:\xb
$v = python rune-parity/release_updater.py --print-version

cargo build --release --locked --manifest-path rune-preview/Cargo.toml -p dewpoint-rune-preview
cargo build --release --locked --manifest-path installer/Cargo.toml
cargo metadata --format-version 1 --locked --manifest-path rune-preview/Cargo.toml --filter-platform x86_64-pc-windows-msvc > work\metadata.json
python rune-parity/collect_dependency_notices.py work\metadata.json . work\notices
python rune-parity/release_updater.py --exe "$env:CARGO_TARGET_DIR\release\dewpoint-rune-preview.exe" --notices work\notices --readme rune-parity\RELEASE-README.txt --installer "$env:CARGO_TARGET_DIR\release\dewpoint-setup.exe" --out work\release --key-file work\release\dewpoint-update-seed.txt
```

Set `DEWPOINT_BUILD_VERSION=$v` before the app build if you want `--version` to match; `rune-update-sign.exe` is found in the target dir or built automatically (release, locked). Outputs land in `work\release\`: ZIP, `Dewpoint-Setup.exe`, `latest.json`, `SHA256SUMS`, `release-receipt.json`. Existing outputs are never overwritten without `--force`.

## Testing the installer unattended (no publish, no admin)

```powershell
# Local manifest: relative asset names load from the manifest's folder; signature and SHA-256 are still checked.
C:\xb\release\dewpoint-setup.exe --silent --dir "$env:TEMP\DewpointTest" --url "work\release\latest.json" --no-shortcuts
# Real release (after publishing):
C:\xb\release\dewpoint-setup.exe --silent --dir "$env:TEMP\DewpointTest" --no-shortcuts
# Shortcuts: --silent creates them unless --no-shortcuts is passed. To test without touching your real
# Start Menu / Desktop, point APPDATA and USERPROFILE at a temp profile first:
$env:APPDATA = "$env:TEMP\dp-profile\appdata"; $env:USERPROFILE = "$env:TEMP\dp-profile"
C:\xb\release\dewpoint-setup.exe --silent --dir "$env:TEMP\DewpointTest" --url "work\release\latest.json"
(New-Object -ComObject WScript.Shell).CreateShortcut("$env:APPDATA\Microsoft\Windows\Start Menu\Programs\Dewpoint.lnk").Arguments   # --live
```

Exit code 0 = installed, 1 = failure. `--silent` never shows dialogs and never launches Dewpoint. Interactive runs show console progress, error boxes, and launch `dewpoint.exe --live`.
