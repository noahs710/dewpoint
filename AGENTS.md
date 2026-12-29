# Dewpoint contributor guide

## Work autonomously on main

The checkout containing this file is the Dewpoint project. The app lives in `rune-preview`. Start with `git status --short --branch`, `git worktree list` and the relevant tests. Develop directly on local `main`, including unfinished features. Keep incomplete features off by default. Old version branches, worktrees and validation copies are historical evidence. Never choose a checkout based on its folder name.

If the current checkout is elsewhere, find the existing main checkout and verify its identity and status. Preserve unrelated work. Never reset, stash, clean, force a switch or prune worktrees to get a clean tree. Coordinate overlapping edits. Ask only for a decision that affects the outcome and cannot be made safely from the repository.

Take each request through reproduction, implementation, verification, review and a scoped local commit without routine permission checks. Respect explicit read-only or no-commit instructions. Reproduce failures with a fixture or a focused regression test before the fix. Add tests at the user-visible boundary. Fix failed checks and repeat them. Review the staged diff and `git diff --cached --check`. Stage only named paths you own. Use short titles and one topic per commit. Leave unrelated changes untouched. Never push, publish, sign, tag, bump the release marker or change remote settings without explicit owner direction.

## Run your own checks

Use Windows, Python 3.12 or newer and Rust 1.98.1 with the MSVC toolchain. Run these from the repository root.

| Command | Coverage |
| --- | --- |
| `python -B rune-parity/check.py quick` | Candidate versions, release gate, packaging, diagnostics and cache tests |
| `python -B rune-parity/check.py core` | Quick checks plus core, voice, API, local AI and installer |
| `python -B rune-parity/check.py rune` | Rune application library and executable tests |
| `python -B rune-parity/check.py` | Both suites, the default before handing off code or workflow changes |

The runner isolates application data and disables voice. Logs are under `work/ci-diagnostics`. Use a checkout-specific Cargo target for concurrent builds. Keep lockfiles in sync with intentional manifest changes. Never edit vendored `rune-preview/sdk` to suppress a warning or make a test pass. For documentation-only work, check referenced paths and commands and review the diff.

For UI design, follow [Dewpoint's Windows human-interface design system](docs/design/human-interface-windows.md), grounded in the official Apple Human Interface Guidelines and adapted to Windows. Keep material use, visual hierarchy, feedback, accessibility, and layout coherent across every surface. This supersedes earlier visual-only design documents when they conflict.

For UI work exercise the changed path in an isolated preview with synthetic inputs, including keyboard access and a small window. For performance work compare identical workloads before and after and report regressions. For workflow work test both release and no-release decisions against temporary Git histories. Check YAML, shell syntax, permissions and artifact names. A green local test cannot establish a hosted run, microphone quality or a physical device result. Report what ran, failures and remaining gaps.

## Keep tests separate from real devices and user data

Use simulator inputs and temporary stores. Leave microphones, live Bluetooth, pairing, heating, device settings, startup registration and installed applications alone unless the owner explicitly asks. Keep physical controls with the owner. Stop automation on Escape or a stop request. Never use a release executable with no arguments as a smoke test. Use `--version` for identity. Keep keys, device identifiers, audio and real store data out of logs and commits.

## Release only by an explicit VERSION increase

Routine development can advance the matching app and installer Cargo versions ahead of the root `VERSION` file. It records release intent. Leave it alone for ordinary work. For an authorized release, follow [the release guide](rune-parity/RELEASE.md). A separate push to main that increases the existing marker to the tested candidate is the release request. Only the guarded publish job can sign and publish. Never use a manual run, a tag, a branch name or a manifest-only change as a release request.
