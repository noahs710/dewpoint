# Releasing Dewpoint for Windows

Develop and test on **main**. The app and installer Cargo versions identify the candidate. The single line in [VERSION](../VERSION) records the last requested release. It can lag the candidate. Always check the actual [published releases](https://github.com/noahs710/dewpoint/releases) before promising that a version is available.

## Daily work

Keep the package versions in [the app](../rune-preview/Cargo.toml) and [Setup](../installer/Cargo.toml) equal. Include their lockfile updates when preparing the next candidate. Leave VERSION untouched. Run the same device-free tests as CI from the repository root.

```powershell
python -B rune-parity/release_updater.py --print-version
python -B rune-parity/check.py
```

The [checks workflow](../.github/workflows/checks.yml) tests code pushes to main. It skips documentation and marker-only pushes and can be run manually without signing. The release workflow calls the same checks for an actual bump. Neither a manual check, an ordinary code change, a tag nor a change to a Cargo file requests a release.

## When the owner requests publication

1. Confirm the tested candidate, changelog, device acceptance and stable feed. Review the exact changes queued for main. Resolve any outstanding release blockers.
2. Ensure main on GitHub already has the baseline VERSION and the new workflow. Introducing the marker for the first time only establishes a baseline. Push that migration separately from the first release request.
3. In a separate commit change only the root VERSION to the matching candidate. Use ASCII digits, a single line and no prefix or spaces. The ordering is `1.5.0 < 1.5.0-r1 < 1.5.0-r2 < 1.5.1`. Both the previous marker and latest stable release must be older.
4. From the committed candidate run `python -B rune-parity/release_gate.py <previous-main-SHA>` using the full SHA of the remote tip before the intended push. Expect exactly the candidate. Empty output means no release. A nonzero exit blocks publication.
5. Push the reviewed commit to main only with publication approval. Wait for [Release](../.github/workflows/release.yml) to finish and verify the resulting tag, assets and update feed before another bump. Keep that push small and separate so path filtering can see VERSION and the checks run once.

## What CI enforces

Only a push to main touching VERSION enters release detection. Branch creation, deletion and force pushes cannot authorize publication. Detection compares the committed files at the beginning and end of the entire push. Adding the file, rewriting the same version or reverting a bump within a push has no release effect. Invalid data, missing history, a decrease and a mismatched candidate fail closed.

A complete existing stable release is skipped. An orphan tag or incomplete release requires inspection. The workflow checks the previous manifest identity, sequence and package hash, builds the app and tools, and runs both test suites. Only the publishing job has repository write permission. The signing step receives the Actions secret `DEWPOINT_UPDATE_SIGNING_KEY`. Never put it in a checkout, a test command, an artifact or a diagnostic log.

The release tag is `v<version>` at the tested commit. Required assets are `Dewpoint-<version>-windows-x64.zip`, `Dewpoint-Setup.exe`, `latest.json` and `SHA256SUMS`. There may also be a delta patch. The final steps check the tag target, published manifest and asset downloads. Optional AI models and experimental helper builds stay separate.

## Recovery

For a transient failure before publication, inspect logs, the remote tag and the release first. Re-run the failed jobs of the original authorized push only when it is safe to retry. A later ordinary push cannot retry a release. If source fixes are needed, make them on main and request a fresh, higher version. If a tag exists or assets were already exposed, stop and reconcile the published state with the owner. Do not overwrite a public version, reuse a manifest sequence or weaken signature checks.
