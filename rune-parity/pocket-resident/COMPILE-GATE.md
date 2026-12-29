# Offline resident Pocket compile gate

`build_resident_pocket.py` is a local Windows x64 compile/provenance gate, not a release mechanism. It can take either the exact upstream archive or the exact 184-file prepared source tree described in [BUILD-RECIPE.md](BUILD-RECIPE.md). A new private build directory and a separate new output directory are mandatory. Use a short build path outside other Cargo workspaces/configurations (important for MSVC/CMake path length and isolation).

From the DabAI root, with Rust 1.98.1 MSVC, Cargo 1.98.1, LLVM 22.1.8 and CMake 4.4.3 installed, and all dependencies already cached:

```powershell
python -B rune-parity/build_resident_pocket.py `
  --archive <pinned-source.zip> `
  --build-dir C:\dp-pocket-new-build `
  --output work/pocket-resident-new-candidate `
  --candidate-only
```

Alternatively, supply `--source <prepared-source-directory>` instead of `--archive`. The full prepared tree is verified before and after the private copy; isolated Cargo workspace metadata is appended to the copy only. Neither input nor an existing helper/target is changed. The gate refuses nonempty/existing build and output paths, linked source members, unreviewed ancestor/user Cargo configurations, mismatched source or lock pins, unexpected resolved package identities, wrong toolchains and unexpected PE or Cargo output. It uses a new target, `--release --locked --offline`, explicit Windows target, x86-64-v3 and two jobs. The build logs and target remain in the private build directory.

Registry artifacts in resolved metadata are checked against their locked `.crate` SHA-256, and the unpacked cache file bytes against those archives, both before and after compiling. The pinned ptts checkout is checked for the exact commit, clean status and every tracked Git blob; only tree-declared CRLF normalization and in-tree symlink targets are accepted. The output lists the actual packages reported by Cargo compiler-artifact messages rather than treating every package in the lock as compiled. The receipt records the observed MSVC CMake compiler, generator and linker tool-directory versions from the fresh target, and rechecks the full isolated workspace tree after compilation. The declared license and lock checksum in that list are provenance inputs, not complete license notices.

A successful output contains:

- `pocket-tts-resident.exe`: verified AMD64 console PE executable.
- `build-receipt.json`: source/tree/patch/lock/toolchain/binary identities, dependency source verification and compiler warnings. `public_distribution_authorized` and `notices_qualified` remain **false**.
- `compiled-packages.json`: actual compiled package identities and declared licenses/checksums for notice generation and review; hash is recorded in the receipt.

`--candidate-only` explicitly records a newly observed unqualified hash. To verify a build against an independently approved binary pin, replace it with `--expected-sha256 <64 hexadecimal characters>`; mismatch fails without exporting a helper at the requested output location. These modes are mutually exclusive. The gate does not execute either the helper or a model, synthesize/play audio, or access hardware. It does not assert cross-host bit-identical output (including MSVC/SDK linker inputs), runtime quality, or absolute network isolation of compiler subprocesses; Cargo resolution/build uses its offline flag and the verified local dependency cache.

**Public distribution stays blocked** until the actual newly compiled package set has complete independently reviewed license notices, source/build provenance and runtime/device-free lifecycle/format checks, the correct helper hash and notice manifest are pinned by signed packaging, qualification is valid for supported CPUs, and Noah explicitly approves the release. Do not supply a candidate-only helper to public packaging merely because compilation passed. Existing approved local test packages and their pins remain untouched.

Device-free script tests: `python -B rune-parity/test_build_resident_pocket.py`.
