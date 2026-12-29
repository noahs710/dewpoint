"""Build, sign and checksum a Dewpoint release in one reproducible command.

Outputs in --out (default work/release/):
  Dewpoint-<version>-windows-x64.zip   human release package (root Dewpoint/), also the updater payload
  Dewpoint-Setup.exe                   tiny installer (only when --installer is passed)
  latest.json                          Ed25519-signed schema: 1 update manifest for windows-x86_64
  SHA256SUMS                           checksums of the release assets
  release-receipt.json                 sizes, hashes, manifest and packaging details

Version single source of truth: [package] version in rune-preview/Cargo.toml.
installer/Cargo.toml must carry the same version (checked by --print-version and on every run).

The Ed25519 signing seed is read by the rune-update-sign child process either from
--key-file or from the DEWPOINT_UPDATE_SIGNING_KEY environment variable. This script never
prints, logs or copies the seed. Never commit the seed file.
"""
import argparse, base64, hashlib, json, os, pathlib, re, shutil, struct, subprocess, sys, tomllib, tempfile, zipfile

REPO = pathlib.Path(__file__).resolve().parent.parent
PACKAGER = REPO / "rune-parity" / "package_rune_release.py"
APP = "Dewpoint"
ARTIFACT = "dewpoint"
CHANNEL = "stable"
TARGET_KEY = "windows-x86_64"
DEFAULT_KEY_ENV = "DEWPOINT_UPDATE_SIGNING_KEY"
DEFAULT_OUT = REPO / "work" / "release"
MAX_INSTALLER_BYTES = 5 * 1024 * 1024
MAX_MANIFEST_BYTES = 256 * 1024
# Current exact, locally verified Pocket helper. A public build must reproduce
# these pins (or independently update the app, updater and packaging pins).
RESIDENT_SHA256 = "f7dd9d23f5ad1fcb9151c701d8f47b765c813be8d0504e6d85db8f4957883ba2"
RESIDENT_BYTES = 19_615_232
RESIDENT_NOTICE_SHA256 = "fffbe902a22e95f99846545546fd4d5617e24b84cc46c384d1135ef97e5222a8"

INSTALLER_SOURCE = REPO / "installer" / "src" / "main.rs"
UPDATER_SOURCE = REPO / "rune-preview" / "src" / "updater.rs"


def log(*parts):
    print(*parts, file=sys.stderr, flush=True)


def sha256_file(path):
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for chunk in iter(lambda: f.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()


def resident_packaging_args(helper, notices):
    if helper is None and notices is None:
        return []
    if helper is None or notices is None:
        raise SystemExit("Both --resident-helper and --resident-notices are required")
    manifest = notices / "manifest.json"
    for path in (helper, manifest):
        if not path.is_file() or path.is_symlink() or getattr(path.lstat(), "st_file_attributes", 0) & 0x400:
            raise SystemExit("Resident helper and notice manifest must be regular files")
    if notices.is_symlink() or getattr(notices.lstat(), "st_file_attributes", 0) & 0x400:
        raise SystemExit("Resident notice directory must not be linked")
    if helper.stat().st_size != RESIDENT_BYTES or sha256_file(helper) != RESIDENT_SHA256:
        raise SystemExit("Resident helper does not match the app's verified runtime pin")
    if manifest.stat().st_size > 512 * 1024 or sha256_file(manifest) != RESIDENT_NOTICE_SHA256:
        raise SystemExit("Resident notice manifest does not match the updater's verified pin")
    return ["--resident-helper", str(helper), "--resident-sha256", RESIDENT_SHA256,
            "--resident-notices", str(notices)]


def read_package_version(toml_path):
    data = tomllib.loads(pathlib.Path(toml_path).read_text(encoding="utf-8"))
    return data["package"]["version"]


def source_versions():
    preview = read_package_version(REPO / "rune-preview" / "Cargo.toml")
    installer = read_package_version(REPO / "installer" / "Cargo.toml")
    return preview, installer


def check_versions():
    preview, installer = source_versions()
    if preview != installer:
        raise SystemExit(
            f"Version mismatch: rune-preview/Cargo.toml is {preview} but installer/Cargo.toml is {installer}. "
            "Bump both to the same version."
        )
    version_key(preview)
    return preview


def version_key(version):
    """Compare the stable Dewpoint X.Y.Z[-rN] release scheme without SemVer prerelease ordering."""
    m = re.fullmatch(r"(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)(?:-r([1-9]\d*))?", version)
    if not m:
        raise SystemExit(
            f"Version '{version}' must be X.Y.Z or a hotfix revision X.Y.Z-rN (e.g. 1.0.0 or 1.0.0-r1)."
        )
    return tuple(int(part or "0") for part in m.groups())


def resolve_version(requested=None, newer_than=None):
    source = check_versions()
    if requested is not None and requested != source:
        raise SystemExit(f"Requested release version '{requested}' does not match source version '{source}'. Bump both manifests instead.")
    if newer_than is not None and version_key(source) <= version_key(newer_than):
        raise SystemExit(f"Source version '{source}' is not newer than latest published version '{newer_than}'. Refusing to replace the stable feed with an older release.")
    return source


# --- Ed25519 public key derivation (RFC 8032) used only to cross-check the compiled-in keys. ---
_ED_P = 2**255 - 19
_ED_D = (-121665 * pow(121666, _ED_P - 2, _ED_P)) % _ED_P
_ED_I = pow(2, (_ED_P - 1) // 4, _ED_P)


def _ed_xrecover(y):
    xx = (y * y - 1) * pow(_ED_D * y * y + 1, _ED_P - 2, _ED_P) % _ED_P
    x = pow(xx, (_ED_P + 3) // 8, _ED_P)
    if (x * x - xx) % _ED_P != 0:
        x = (x * _ED_I) % _ED_P
    if x % 2 != 0:
        x = _ED_P - x
    return x


def _ed_add(p, q):
    x1, y1 = p
    x2, y2 = q
    t = _ED_D * x1 * x2 * y1 * y2 % _ED_P
    x3 = (x1 * y2 + x2 * y1) * pow(1 + t, _ED_P - 2, _ED_P) % _ED_P
    y3 = (y1 * y2 + x1 * x2) * pow(1 - t, _ED_P - 2, _ED_P) % _ED_P
    return x3, y3


def _ed_scalarmult(p, e):
    r = (0, 1)
    while e:
        if e & 1:
            r = _ed_add(r, p)
        p = _ed_add(p, p)
        e >>= 1
    return r


def ed25519_public_from_seed(seed):
    if len(seed) != 32:
        raise ValueError("Ed25519 seed must be 32 bytes")
    h = hashlib.sha512(seed).digest()
    a = int.from_bytes(h[:32], "little")
    a &= ~7
    a &= (1 << 255) - 1
    a |= (1 << 254)
    by = 4 * pow(5, _ED_P - 2, _ED_P) % _ED_P
    bx = _ed_xrecover(by)
    x, y = _ed_scalarmult((bx, by), a)
    return (y | ((x & 1) << 255)).to_bytes(32, "little")


assert ed25519_public_from_seed(
    bytes.fromhex("9d61b19deffd5a60ba844af492ec2cc44449c5697b326919703bac031cae7f60")
).hex() == "d75a980182b10ab7d54bfed3c964073a0ee172f3daa62325af021a68f707511a"


def parse_int_list(text, start):
    tokens = re.findall(r"0x[0-9a-fA-F]{1,2}|\b\d{1,3}\b", text[start:])
    return [int(t, 0) for t in tokens]


def check_embedded_keys(public_hex, strict_updater):
    public = bytes.fromhex(public_hex)
    installer_src = INSTALLER_SOURCE.read_text(encoding="utf-8")
    marker = "const RELEASE_PUBLIC_KEY: [u8; 32] = ["
    pos = installer_src.find(marker)
    if pos < 0:
        raise SystemExit("installer/src/main.rs has no RELEASE_PUBLIC_KEY constant")
    end = installer_src.find("];", pos)
    arr = parse_int_list(installer_src[:end], pos + len(marker))
    if arr != list(public):
        raise SystemExit(
            "Signing key does not match installer/src/main.rs RELEASE_PUBLIC_KEY. "
            "Refusing to sign a manifest the installer cannot verify."
        )
    log("installer public key matches signing seed.")
    info = {"installer_public_key_matches": True, "updater_source_matches": None}
    if UPDATER_SOURCE.is_file():
        updater_src = UPDATER_SOURCE.read_text(encoding="utf-8-sig")
        m = re.search(r"const RELEASE_PUBLIC_KEY: \[u8; 32\] =([^;]*);", updater_src, re.S)
        if m:
            body = m.group(1)
            if "__RELEASE_PUBLIC_KEY__" in body:
                msg = "rune-preview/src/updater.rs still has the __RELEASE_PUBLIC_KEY__ placeholder"
                if strict_updater:
                    raise SystemExit(msg + ". Refusing to sign.")
                log("WARNING:", msg)
                info["updater_source_matches"] = False
            else:
                got = parse_int_list(body, 0)
                if got != list(public):
                    msg = "rune-preview/src/updater.rs RELEASE_PUBLIC_KEY does not match the signing seed"
                    if strict_updater:
                        raise SystemExit(msg + ". Refusing to sign.")
                    log("WARNING:", msg)
                    info["updater_source_matches"] = False
                else:
                    log("rune-preview/src/updater.rs public key matches signing seed.")
                    info["updater_source_matches"] = True
        elif public_hex.lower() in updater_src.lower():
            info["updater_source_matches"] = True
        else:
            log("WARNING: could not confirm the public key embedded in rune-preview/src/updater.rs")
            info["updater_source_matches"] = None
    return info


def read_seed_for_check(key_file):
    """Reads the seed only to derive its public key in memory. Never printed."""
    if key_file is not None:
        path = pathlib.Path(key_file)
        if not path.is_file():
            raise SystemExit(f"Signing key file not found: {path}")
        raw = path.read_text(encoding="utf-8-sig").strip()
    else:
        raw = os.environ.get(DEFAULT_KEY_ENV, "").strip()
        if not raw:
            raise SystemExit(
                f"Missing signing key: pass --key-file <path> or set {DEFAULT_KEY_ENV}."
            )
    try:
        seed = base64.b64decode(raw, validate=True)
    except Exception:
        raise SystemExit("Signing key is not valid standard base64.")
    if len(seed) != 32:
        raise SystemExit(f"Signing key must decode to 32 bytes, got {len(seed)}.")
    return seed


def find_signer(explicit):
    if explicit:
        path = pathlib.Path(explicit)
        if not path.is_file():
            raise SystemExit(f"Signer binary not found: {path}")
        return path.resolve()
    target_dir = os.environ.get("CARGO_TARGET_DIR")
    candidates = []
    if target_dir:
        candidates.append(pathlib.Path(target_dir) / "release" / "rune-update-sign.exe")
    candidates += [
        REPO / "target" / "release" / "rune-update-sign.exe",
        pathlib.Path(r"C:\xb\release\rune-update-sign.exe"),
    ]
    for c in candidates:
        if c.is_file():
            return c.resolve()
    log("rune-update-sign.exe not found; building it (release, locked)...")
    subprocess.run(
        [
            "cargo", "build", "--release", "--locked",
            "--manifest-path", str(REPO / "rune-preview" / "sdk" / "Cargo.toml"),
            "-p", "rune-update", "--features", "manifest-sign", "--bin", "rune-update-sign",
        ],
        cwd=REPO, check=True,
    )
    out = pathlib.Path(target_dir or (REPO / "target")) / "release" / "rune-update-sign.exe"
    if not out.is_file():
        raise SystemExit(f"Built signer not found at {out}")
    return out.resolve()


def validate_pe(path, require_gui):
    data = pathlib.Path(path).read_bytes()
    if data[:2] != b"MZ":
        raise SystemExit(f"{path}: not a Windows PE")
    pe = struct.unpack_from("<I", data, 0x3c)[0]
    if data[pe:pe + 4] != b"PE\0\0" or struct.unpack_from("<H", data, pe + 4)[0] != 0x8664:
        raise SystemExit(f"{path}: not an x64 PE")
    if struct.unpack_from("<H", data, pe + 24)[0] != 0x20b:
        raise SystemExit(f"{path}: not PE32+")
    subsystem = struct.unpack_from("<H", data, pe + 24 + 68)[0]
    if require_gui and subsystem != 2:
        raise SystemExit(f"{path}: expected Windows GUI subsystem, got {subsystem}")
    if not require_gui and subsystem not in (2, 3):
        raise SystemExit(f"{path}: unexpected PE subsystem {subsystem}")
    return len(data)


def build_delta(previous, expected, current, generator):
    if not re.fullmatch("[a-f0-9]{64}", expected) or sha256_file(previous) != expected:
        raise SystemExit("Previous release ZIP hash mismatch")
    with tempfile.TemporaryDirectory() as tmp:
        root = pathlib.Path(tmp)
        for archive, name in ((previous, "old"), (current, "new")):
            with zipfile.ZipFile(archive) as z:
                if sum(i.file_size for i in z.infolist()) > 512 * 1024 * 1024:
                    raise SystemExit("Oversized release archive")
                for member in z.namelist():
                    if not member.startswith("Dewpoint/") or ".." in member.split("/") or "\\" in member or ":" in member:
                        raise SystemExit("Invalid release archive member")
                z.extractall(root / name)
        old, new = (root / name / "Dewpoint" for name in ("old", "new"))
        patch, checked = root / "update.rnpatch", root / "verified"
        if not all((d / "dewpoint.exe").is_file() for d in (old, new)):
            raise SystemExit("Missing release executable")
        subprocess.run([generator, old, new, patch, checked, expected, sha256_file(current)],
                       check=True, timeout=600, env={k: v for k, v in os.environ.items() if k.upper() != DEFAULT_KEY_ENV})
        def inventory(folder):
            return {p.relative_to(folder): sha256_file(p) for p in folder.rglob("*") if p.is_file()}
        if inventory(checked) != inventory(new):
            raise SystemExit("Delta round-trip mismatch")
        if patch.stat().st_size < current.stat().st_size:
            dest = current.with_suffix(".rnpatch")
            with patch.open("rb") as source, dest.open("xb") as output:
                shutil.copyfileobj(source, output)
            return dest
        return None


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--exe", type=pathlib.Path, help="Built dewpoint.exe (GUI x64 PE)")
    parser.add_argument("--notices", type=pathlib.Path, help="Dependency notices directory produced by collect_dependency_notices.py")
    parser.add_argument("--readme", type=pathlib.Path, help="Release README.txt (no @VERIFIED@ placeholder)")
    parser.add_argument("--resident-helper", type=pathlib.Path, help="Optional exactly pinned resident Pocket executable")
    parser.add_argument("--resident-notices", type=pathlib.Path, help="Complete pinned resident Pocket dependency notices")
    parser.add_argument("--version", help="Release version (default: rune-preview/Cargo.toml, checked against installer/Cargo.toml)")
    parser.add_argument("--sequence", type=int, default=None, help="Monotonic manifest sequence (default: 1; CI passes previous + 1)")
    parser.add_argument("--key-file", type=pathlib.Path, help=f"Seed file (default: env {DEFAULT_KEY_ENV})")
    parser.add_argument("--out", type=pathlib.Path, default=DEFAULT_OUT, help="Output directory (default: work/release)")
    parser.add_argument("--installer", type=pathlib.Path, help="Built dewpoint-setup.exe to attach as Dewpoint-Setup.exe")
    parser.add_argument("--max-installer-mb", type=float, default=MAX_INSTALLER_BYTES / (1024 * 1024), help="Installer size limit in MiB (default 5)")
    parser.add_argument("--previous", type=pathlib.Path)
    parser.add_argument("--previous-sha")
    parser.add_argument("--delta-tool", type=pathlib.Path)
    parser.add_argument("--signer", type=pathlib.Path, help="Path to rune-update-sign.exe (default: find or build)")
    parser.add_argument("--rollout", type=int, default=100, help="Manifest rollout_percent (default 100)")
    parser.add_argument("--required", action="store_true", help="Mark the manifest release as required")
    parser.add_argument("--notes", help="Inline release notes for latest.json")
    parser.add_argument("--notes-file", type=pathlib.Path, help="UTF-8 file with release notes for latest.json")
    parser.add_argument("--force", action="store_true", help="Overwrite existing outputs in --out")
    parser.add_argument("--allow-placeholder-key", action="store_true", help="Warn instead of failing when rune-preview/src/updater.rs is not yet bound to the signing key")
    parser.add_argument("--print-version", action="store_true", help="Print the single-source release version and exit")
    parser.add_argument("--require-newer-than", help="Reject source version unless it is strictly newer than the published X.Y.Z[-rN] release")
    args = parser.parse_args()

    if args.print_version:
        print(resolve_version(args.version, args.require_newer_than))
        return
    for name in ("exe", "notices", "readme"):
        if getattr(args, name) is None:
            parser.error(f"--{name} is required")
    resident_args = resident_packaging_args(args.resident_helper, args.resident_notices)
    if args.notes and args.notes_file:
        parser.error("--notes and --notes-file are mutually exclusive")
    if not (1 <= args.rollout <= 100):
        parser.error("--rollout must be in 1..=100")

    version = resolve_version(args.version, args.require_newer_than)
    sequence = args.sequence if args.sequence is not None else 1
    if sequence < 1:
        raise SystemExit("--sequence must be >= 1")

    exe = args.exe.resolve()
    notices = args.notices.resolve()
    readme = args.readme.resolve()
    out = args.out.resolve()
    for label, p, kind in (("exe", exe, "file"), ("readme", readme, "file"), ("notices", notices, "dir")):
        if not (p.is_file() if kind == "file" else p.is_dir()):
            raise SystemExit(f"--{label} not found: {p}")

    zip_name = f"Dewpoint-{version}-windows-x64.zip"
    installer_name = "Dewpoint-Setup.exe"
    manifest_name = "latest.json"
    sums_name = "SHA256SUMS"
    receipt_name = "release-receipt.json"
    planned = [zip_name, manifest_name, sums_name, receipt_name] + ([installer_name] if args.installer else [])
    out.mkdir(parents=True, exist_ok=True)
    existing = [name for name in planned if (out / name).exists()]
    if existing and not args.force:
        raise SystemExit(f"Refusing to overwrite existing outputs in {out}: {', '.join(existing)}. Pass --force to replace them.")
    for name in existing:
        (out / name).unlink()

    # Key + embedded public key cross-checks (seed never logged).
    seed = read_seed_for_check(args.key_file)
    public_hex = ed25519_public_from_seed(seed).hex()
    del seed
    key_info = check_embedded_keys(public_hex, strict_updater=not args.allow_placeholder_key)
    key_info["public_key_hex"] = public_hex

    installer_receipt = None
    installer_src = None
    if args.installer:
        installer_src = args.installer.resolve()
        if not installer_src.is_file():
            raise SystemExit(f"Installer not found: {installer_src}")
        bytes_len = validate_pe(installer_src, require_gui=False)
        limit = int(args.max_installer_mb * 1024 * 1024)
        if bytes_len > limit:
            raise SystemExit(
                f"Installer is {bytes_len} bytes, over the {limit} byte limit. Refusing to package an oversized installer."
            )

    # 1. Human release ZIP (also the in-app updater payload; root Dewpoint/ with dewpoint.exe).
    exe_digest = sha256_file(exe).upper()
    zip_path = out / zip_name
    log(f"packaging {zip_path.name} ...")
    proc = subprocess.run(
        [sys.executable, str(PACKAGER), "--exe", str(exe), "--sha256", exe_digest,
         "--notices", str(notices), "--readme", str(readme), "--out", str(zip_path), *resident_args],
        capture_output=True, text=True,
    )
    if proc.returncode != 0:
        raise SystemExit(f"package_rune_release.py failed ({proc.returncode}): {proc.stderr.strip() or proc.stdout.strip()}")
    package_receipt = json.loads(proc.stdout)
    zip_sha = sha256_file(zip_path)
    zip_bytes = zip_path.stat().st_size
    if package_receipt.get("zip_sha256", "").lower() != zip_sha or package_receipt.get("zip_bytes") != zip_bytes:
        raise SystemExit("Packaging receipt does not match the written ZIP")

    # 2. Installer asset.
    if installer_src is not None:
        dest = out / installer_name
        shutil.copyfile(installer_src, dest)
        installer_receipt = {
            "name": installer_name,
            "bytes": dest.stat().st_size,
            "sha256": sha256_file(dest),
            "source": str(installer_src),
        }
        log(f"installer {installer_name}: {installer_receipt['bytes']} bytes, sha256 {installer_receipt['sha256']}")

    # 3. Signed manifest via rune-update-sign.
    signer = find_signer(args.signer)
    manifest_path = out / manifest_name
    cmd = [
        str(signer), "manifest",
        "--app", APP, "--artifact", ARTIFACT, "--channel", CHANNEL,
        "--version", version, "--sequence", str(sequence),
        "--rollout", str(args.rollout),
        "--target", f"{TARGET_KEY}={zip_path}@{zip_name}",
        "--out", str(manifest_path),
    ]
    patch = None
    if args.previous:
        if not args.previous_sha or not args.delta_tool:
            raise SystemExit("Previous SHA and delta tool required")
        patch = build_delta(args.previous, args.previous_sha, zip_path, args.delta_tool)
        if patch:
            cmd += ["--patch", f"{TARGET_KEY}:rnpatch-v1:{args.previous_sha}={patch}@{patch.name}"]
    if args.required:
        cmd.append("--required")
    if args.notes:
        cmd += ["--notes", args.notes]
    if args.notes_file:
        cmd += ["--notes-file", str(args.notes_file.resolve())]
    if args.key_file is not None:
        cmd += ["--key-file", str(args.key_file.resolve())]
    else:
        cmd += ["--key-env", DEFAULT_KEY_ENV]
    log("signing latest.json ...")
    proc = subprocess.run(cmd, capture_output=True, text=True)
    if proc.returncode != 0:
        raise SystemExit(f"rune-update-sign failed ({proc.returncode}): {(proc.stderr or proc.stdout).strip()}")
    if not manifest_path.is_file():
        raise SystemExit("rune-update-sign did not write latest.json")

    # 4. Validate the manifest we just produced.
    manifest_bytes = manifest_path.stat().st_size
    if manifest_bytes > MAX_MANIFEST_BYTES:
        raise SystemExit(f"latest.json is {manifest_bytes} bytes, over the {MAX_MANIFEST_BYTES} byte feed limit")
    manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
    if manifest.get("schema") != 1 or manifest.get("app") != APP or manifest.get("artifact") != ARTIFACT \
            or manifest.get("channel") != CHANNEL or manifest.get("sequence") != sequence:
        raise SystemExit(f"latest.json identity fields are wrong: {manifest.get('app')}/{manifest.get('artifact')}/{manifest.get('channel')}/{manifest.get('sequence')}")
    rel = manifest.get("release", {})
    target = rel.get("targets", {}).get(TARGET_KEY)
    if rel.get("version") != version or rel.get("rollout_percent") != args.rollout or not target:
        raise SystemExit("latest.json release block does not match the requested version/target")
    if target.get("url") != zip_name:
        raise SystemExit(f"latest.json target url is '{target.get('url')}', expected relative asset name '{zip_name}'")
    if target.get("size") != zip_bytes or str(target.get("sha256", "")).lower() != zip_sha:
        raise SystemExit("latest.json target size/sha256 does not match the release ZIP")
    signature = target.get("signature") or ""
    if len(base64.b64decode(signature, validate=True)) != 64:
        raise SystemExit("latest.json target signature is missing or not a 64-byte Ed25519 signature")

    # 5. Checksums + receipt.
    sums_lines = [f"{zip_sha}  {zip_name}"]
    if patch:
        patches = target.get("patches", [])
        if len(patches) != 1 or patches[0].get("from_sha256") != args.previous_sha or \
                patches[0].get("format") != "rnpatch-v1" or patches[0].get("url") != patch.name or \
                patches[0].get("size") != patch.stat().st_size or patches[0].get("sha256") != sha256_file(patch) or \
                len(base64.b64decode(patches[0].get("signature", ""), validate=True)) != 64:
            raise SystemExit("Signed patch metadata mismatch")
        sums_lines.append(f"{sha256_file(patch)}  {patch.name}")
    if installer_receipt:
        sums_lines.append(f"{installer_receipt['sha256']}  {installer_name}")
    sums_lines.append(f"{sha256_file(manifest_path)}  {manifest_name}")
    sums_path = out / sums_name
    sums_path.write_text("\n".join(sums_lines) + "\n", encoding="utf-8", newline="\n")

    receipt = {
        "version": version,
        "tag": f"v{version}",
        "sequence": sequence,
        "app": APP,
        "artifact": ARTIFACT,
        "channel": CHANNEL,
        "target_key": TARGET_KEY,
        "asset_url": zip_name,
        "manifest_url": f"https://github.com/noahs710/dewpoint/releases/latest/download/{manifest_name}",
        "payload": "release ZIP (root Dewpoint/ with dewpoint.exe), shared by the installer and the in-app updater",
        "files": {
            "release_zip": {"name": zip_name, "bytes": zip_bytes, "sha256": zip_sha},
            "manifest": {"name": manifest_name, "bytes": manifest_bytes, "sha256": sha256_file(manifest_path)},
            "checksums": {"name": sums_name, "bytes": sums_path.stat().st_size, "sha256": sha256_file(sums_path)},
            "installer": installer_receipt,
        },
        "manifest": {
            "version": version,
            "rollout_percent": rel.get("rollout_percent"),
            "required": bool(rel.get("required", False)),
            "notes_present": "notes" in rel,
            "url": target.get("url"),
            "size": target.get("size"),
            "sha256": target.get("sha256"),
            "signature": signature,
        },
        "exe_sha256": exe_digest,
        "exe_bytes": exe.stat().st_size,
        "key": key_info,
        "signer": str(signer),
        "package": package_receipt,
    }
    receipt_path = out / receipt_name
    receipt_path.write_text(json.dumps(receipt, indent=2) + "\n", encoding="utf-8", newline="\n")
    print(json.dumps(receipt, indent=2))


if __name__ == "__main__":
    main()
