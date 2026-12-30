r"""End-to-end updater test harness for Dewpoint (Windows).

Proves the REAL release binary updates itself from the REAL GitHub release:
  0.9.0 test build (same source, DEWPOINT_BUILD_VERSION=0.9.0)
    -> launch in an isolated install root + isolated DEWPOINT_DATA_DIR with DEWPOINT_UPDATE_E2E=1
    -> automatic check of https://github.com/noahs710/dewpoint/releases/latest/download/latest.json
    -> download payload zip, verify Ed25519 target signature + monotonic sequence, stage
    -> auto-install, quit handoff (tx.quit())
    -> detached helper "rune-update-helper-<pid>.exe --apply-update ... --relaunch" waits for exit,
       swaps <run>/app/dewpoint.exe in place, relaunches it, waits for ready, finalizes
    -> relaunched 1.0.0 prints "Dewpoint 1.0.0 (stable)", store shows installed release + sequence.

The harness writes only under work/e2e/ (old build copy, runs, results, cache) and never edits
production sources. It never kills unrelated dewpoint processes: cleanup only touches processes
whose executable path is inside the current run directory.

Manual test steps (what this script automates):
  1. cd rune-preview; set DEWPOINT_BUILD_VERSION=0.9.0; cargo build --release
     copy C:\xb\release\dewpoint.exe to work/e2e/old/dewpoint.exe (before a 1.0.0 build clobbers it)
  2. mkdir work/e2e/runs/r1/app; seed the isolated complete package-layout fixture
     with the old exe and its exact SHA256 receipt (the harness does this).
  3. set DEWPOINT_DATA_DIR=<workspace>\work\e2e\runs\r1\data and DEWPOINT_UPDATE_E2E=1
  4. start work\e2e\runs\r1\app\dewpoint.exe (no args = live mode; updater runs on Windows release)
  5. watch: <run>\.app-updates\apply.log, apply-timing.json, <data>\updates.json,
     processes dewpoint.exe + rune-update-helper-<pid>.exe under <run>
  6. expect: app\dewpoint.exe replaced by 1.0.0, old process exited 0, helper exited,
     new dewpoint.exe running, "dewpoint.exe --version" == "Dewpoint 1.0.0 (stable)",
     updates.json installed_release.version=1.0.0 + installed_bundle.exe_sha256 + sequences_by_channel.stable
  7. terminate only the relaunched process inside <run>\app

Usage:
  python rune-parity/test_updater_e2e.py --preflight
  python rune-parity/test_updater_e2e.py --build-old-only
  python rune-parity/test_updater_e2e.py                      # full run (builds 0.9.0 if missing)
  python rune-parity/test_updater_e2e.py --skip-build         # reuse work/e2e/old/dewpoint.exe
  python rune-parity/test_updater_e2e.py --offline-check      # dead-proxy graceful-failure check
  python rune-parity/test_updater_e2e.py --sigcheck           # offline tamper/wrong-signature rejection checks

Prints a JSON receipt on stdout; progress goes to stderr. Exit code 0 only when every check passes.
"""
from __future__ import annotations

import argparse
import ctypes
import datetime as _dt
import hashlib
import json
import os
import re
import shutil
import socket
import subprocess
import sys
import time
import urllib.error
import urllib.parse
import urllib.request
import zipfile
from ctypes import wintypes
from pathlib import Path

WORKSPACE = Path(__file__).resolve().parent.parent
RUNE_PREVIEW = WORKSPACE / "rune-preview"
E2E_DIR = WORKSPACE / "work" / "e2e"
DEFAULT_OLD_EXE = E2E_DIR / "old" / "dewpoint.exe"
RESULTS_DIR = E2E_DIR / "results"
CACHE_DIR = E2E_DIR / "cache"
RUNS_DIR = E2E_DIR / "runs"

REPO = "noahs710/dewpoint"
DEFAULT_MANIFEST_URL = f"https://github.com/{REPO}/releases/latest/download/latest.json"
DEFAULT_TARGET = "windows-x86_64"
MUTEX_NAME = "Local\\DewpointSingleInstance"
UA = "dewpoint-e2e-harness/1.0"
CREATE_NO_WINDOW = 0x08000000

FAIL_LOG_MARKERS = (
    "couldn't publish",
    "rolling back",
    "rollback failed",
    "replacement process failed",
    "did not exit",
    "reopening previous install failed",
    "install lock busy",
)


def log(msg: str) -> None:
    print(f"[{time.strftime('%H:%M:%S')}] {msg}", file=sys.stderr, flush=True)


class HarnessError(RuntimeError):
    pass


# ----------------------------------------------------------------------------- Win32 helpers
if os.name == "nt":
    _k32 = ctypes.WinDLL("kernel32", use_last_error=True)
    _TH32CS_SNAPPROCESS = 0x00000002
    _PROCESS_TERMINATE = 0x0001
    _PROCESS_QUERY_LIMITED_INFORMATION = 0x1000
    _SYNCHRONIZE = 0x00100000

    class _PROCESSENTRY32W(ctypes.Structure):
        _fields_ = [
            ("dwSize", wintypes.DWORD),
            ("cntUsage", wintypes.DWORD),
            ("th32ProcessID", wintypes.DWORD),
            ("th32DefaultHeapID", ctypes.c_size_t),
            ("th32ModuleID", wintypes.DWORD),
            ("cntThreads", wintypes.DWORD),
            ("th32ParentProcessID", wintypes.DWORD),
            ("pcPriClassBase", wintypes.LONG),
            ("dwFlags", wintypes.DWORD),
            ("szExeFile", wintypes.WCHAR * 260),
        ]

    _k32.CreateToolhelp32Snapshot.argtypes = [wintypes.DWORD, wintypes.DWORD]
    _k32.CreateToolhelp32Snapshot.restype = wintypes.HANDLE
    _k32.Process32FirstW.argtypes = [wintypes.HANDLE, ctypes.POINTER(_PROCESSENTRY32W)]
    _k32.Process32FirstW.restype = wintypes.BOOL
    _k32.Process32NextW.argtypes = [wintypes.HANDLE, ctypes.POINTER(_PROCESSENTRY32W)]
    _k32.Process32NextW.restype = wintypes.BOOL
    _k32.OpenProcess.argtypes = [wintypes.DWORD, wintypes.BOOL, wintypes.DWORD]
    _k32.OpenProcess.restype = wintypes.HANDLE
    _k32.QueryFullProcessImageNameW.argtypes = [
        wintypes.HANDLE, wintypes.DWORD, wintypes.LPWSTR, ctypes.POINTER(wintypes.DWORD)]
    _k32.QueryFullProcessImageNameW.restype = wintypes.BOOL
    _k32.CloseHandle.argtypes = [wintypes.HANDLE]
    _k32.CloseHandle.restype = wintypes.BOOL
    _k32.OpenMutexW.argtypes = [wintypes.DWORD, wintypes.BOOL, wintypes.LPCWSTR]
    _k32.OpenMutexW.restype = wintypes.HANDLE
    _k32.TerminateProcess.argtypes = [wintypes.HANDLE, wintypes.UINT]
    _k32.TerminateProcess.restype = wintypes.BOOL
    _k32.WaitForSingleObject.argtypes = [wintypes.HANDLE, wintypes.DWORD]
    _k32.WaitForSingleObject.restype = wintypes.DWORD


def _proc_path(pid: int) -> str | None:
    h = _k32.OpenProcess(_PROCESS_QUERY_LIMITED_INFORMATION, False, pid)
    if not h:
        return None
    try:
        buf = ctypes.create_unicode_buffer(32768)
        size = wintypes.DWORD(len(buf))
        if _k32.QueryFullProcessImageNameW(h, 0, buf, ctypes.byref(size)):
            return buf.value
        return None
    finally:
        _k32.CloseHandle(h)


def list_processes() -> list[dict]:
    """All processes visible to this user: [{pid, ppid, name, path}]."""
    snap = _k32.CreateToolhelp32Snapshot(_TH32CS_SNAPPROCESS, 0)
    if snap == wintypes.HANDLE(-1).value or not snap:
        raise HarnessError("CreateToolhelp32Snapshot failed")
    out: list[dict] = []
    try:
        entry = _PROCESSENTRY32W()
        entry.dwSize = ctypes.sizeof(_PROCESSENTRY32W)
        ok = _k32.Process32FirstW(snap, ctypes.byref(entry))
        while ok:
            out.append({
                "pid": int(entry.th32ProcessID),
                "ppid": int(entry.th32ParentProcessID),
                "name": entry.szExeFile,
                "path": _proc_path(int(entry.th32ProcessID)),
            })
            ok = _k32.Process32NextW(snap, ctypes.byref(entry))
    finally:
        _k32.CloseHandle(snap)
    return out


def mutex_held(name: str = MUTEX_NAME) -> bool:
    h = _k32.OpenMutexW(_SYNCHRONIZE, False, name)
    if h:
        _k32.CloseHandle(h)
        return True
    return False


def terminate_pid(pid: int, wait_ms: int = 8000) -> bool:
    h = _k32.OpenProcess(_PROCESS_TERMINATE | _SYNCHRONIZE | _PROCESS_QUERY_LIMITED_INFORMATION, False, pid)
    if not h:
        return False
    try:
        ok = bool(_k32.TerminateProcess(h, 1))
        _k32.WaitForSingleObject(h, wait_ms)
        return ok
    finally:
        _k32.CloseHandle(h)


def pid_alive(pid: int) -> bool:
    h = _k32.OpenProcess(_PROCESS_QUERY_LIMITED_INFORMATION, False, pid)
    if not h:
        return False
    _k32.CloseHandle(h)
    return True


def _norm(p: str | Path) -> str:
    return os.path.normcase(os.path.normpath(str(p)))


def is_under(path: str | Path, root: str | Path) -> bool:
    p, r = _norm(path), _norm(root)
    return p == r or p.startswith(r.rstrip("\\/") + os.sep)


def _is_app_process(p: dict) -> bool:
    n = p["name"].lower()
    return n in ("dewpoint.exe", "dewpoint-rune-preview.exe") or n.startswith("rune-update-helper")


def procs_under(root: Path) -> list[dict]:
    return [p for p in list_processes() if p["path"] and is_under(p["path"], root)]


# ----------------------------------------------------------------------------- misc helpers
def sha256_file(path: Path) -> str:
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for chunk in iter(lambda: f.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest().upper()


def safe_sha256(path: Path) -> str | None:
    try:
        return sha256_file(path)
    except OSError:
        return None


def read_json(path: Path):
    try:
        return json.loads(path.read_text(encoding="utf-8-sig"))
    except FileNotFoundError:
        return None
    except Exception as e:  # partial write / corrupt
        return {"__parse_error__": str(e)}


def read_text(path: Path) -> str:
    try:
        return path.read_text(encoding="utf-8", errors="replace")
    except OSError:
        return ""


def version_banner(exe: Path) -> str | None:
    try:
        r = subprocess.run([str(exe), "--version"], capture_output=True, text=True, timeout=25,
                           creationflags=CREATE_NO_WINDOW)
    except Exception as e:
        return f"<error: {e}>"
    if r.returncode != 0:
        return f"<exit {r.returncode}: {r.stderr.strip()[:200]}>"
    return r.stdout.strip()


def http_get(url: str, timeout: float = 30) -> tuple[int, str, dict, bytes]:
    req = urllib.request.Request(url, headers={"User-Agent": UA, "Accept": "*/*"})
    try:
        with urllib.request.urlopen(req, timeout=timeout) as resp:
            return resp.status, resp.geturl(), dict(resp.headers.items()), resp.read()
    except urllib.error.HTTPError as e:
        return e.code, url, dict(e.headers.items()) if e.headers else {}, e.read() or b""


def now_iso() -> str:
    return _dt.datetime.now(_dt.timezone.utc).isoformat(timespec="seconds")


class Checks:
    def __init__(self) -> None:
        self.items: list[dict] = []

    def check(self, name: str, ok: bool, detail: str = "") -> bool:
        ok = bool(ok)
        self.items.append({"name": name, "ok": ok, "detail": detail})
        log(f"[{'PASS' if ok else 'FAIL'}] {name}" + (f" -- {detail}" if detail else ""))
        return ok

    def skip(self, name: str, detail: str) -> None:
        self.items.append({"name": name, "ok": True, "skipped": True, "detail": detail})
        log(f"[SKIP] {name} -- {detail}")

    @property
    def ok(self) -> bool:
        return all(i["ok"] for i in self.items) and len(self.items) > 0


# ----------------------------------------------------------------------------- source wiring
def inspect_source() -> dict:
    updater = RUNE_PREVIEW / "src" / "updater.rs"
    main = RUNE_PREVIEW / "src" / "main.rs"
    up_txt = read_text(updater)
    main_txt = read_text(main)
    src_dir = RUNE_PREVIEW / "src"
    e2e_names: set[str] = set()
    for f in src_dir.rglob("*.rs"):
        e2e_names.update(re.findall(r"DEWPOINT_[A-Z0-9_]*E2E[A-Z0-9_]*", read_text(f)))
    return {
        "updater_rs_mtime": _dt.datetime.fromtimestamp(updater.stat().st_mtime).isoformat(timespec="seconds") if updater.exists() else None,
        "public_key_placeholder": "__RELEASE_PUBLIC_KEY__" in up_txt,
        "public_key_resolved": "__RELEASE_PUBLIC_KEY__" not in up_txt and bool(re.search(r"RELEASE_PUBLIC_KEY[^;]*\[", up_txt)),
        "apply_update_hook_in_main": bool(re.search(r"run_if_asked|--apply-update|ApplyHostConfig", main_txt)),
        "e2e_env_names": sorted(e2e_names),
        "feeds_github_latest_download": 'latest_download("noahs710", "dewpoint")' in up_txt,
        "initial_delay_line": next((l.strip() for l in up_txt.splitlines() if "initial_delay" in l), None),
        "auto_install_line": next((l.strip() for l in up_txt.splitlines() if "auto_install_on_ready" in l), None),
    }


# ----------------------------------------------------------------------------- release expectations
def _parse_checksum(tgt: dict) -> str | None:
    if isinstance(tgt.get("sha256"), str) and tgt["sha256"].strip():
        return tgt["sha256"].strip().upper()
    c = tgt.get("checksum")
    if isinstance(c, str) and c.strip():
        return c.strip().split(":")[-1].upper()
    return None


def _exe_from_zip(zf: zipfile.ZipFile) -> tuple[bytes | None, str | None]:
    names = [n for n in zf.namelist() if not n.endswith("/")]
    cands = [n for n in names if n.lower() == "dewpoint.exe" or n.lower().endswith("/dewpoint.exe")]
    if not cands:
        return None, None
    cands.sort(key=lambda n: (n.count("/"), len(n)))
    return zf.read(cands[0]), cands[0]


def download_file(url: str, dest: Path, expected_sha: str | None, expected_size: int | None,
                  timeout: float = 300) -> dict:
    dest.parent.mkdir(parents=True, exist_ok=True)
    if dest.exists() and expected_sha and sha256_file(dest) == expected_sha and (
            expected_size is None or dest.stat().st_size == expected_size):
        return {"path": str(dest), "cached": True, "bytes": dest.stat().st_size, "sha256": expected_sha,
                "url": url, "http_status": None, "final_url": None}
    req = urllib.request.Request(url, headers={"User-Agent": UA, "Accept": "*/*"})
    tmp = dest.with_suffix(dest.suffix + ".part")
    h = hashlib.sha256()
    n = 0
    try:
        with urllib.request.urlopen(req, timeout=timeout) as resp:
            status, final_url = resp.status, resp.geturl()
            with open(tmp, "wb") as f:
                while True:
                    chunk = resp.read(1 << 20)
                    if not chunk:
                        break
                    h.update(chunk)
                    n += len(chunk)
                    f.write(chunk)
    except urllib.error.HTTPError as e:
        raise HarnessError(f"GET {url} failed: HTTP {e.code}") from e
    except Exception as e:
        raise HarnessError(f"GET {url} failed: {e}") from e
    got = h.hexdigest().upper()
    if expected_size is not None and n != expected_size:
        tmp.unlink(missing_ok=True)
        raise HarnessError(f"size mismatch for {url}: got {n}, manifest says {expected_size}")
    if expected_sha and got != expected_sha:
        tmp.unlink(missing_ok=True)
        raise HarnessError(f"sha256 mismatch for {url}: got {got}, manifest says {expected_sha}")
    os.replace(tmp, dest)
    return {"path": str(dest), "cached": False, "bytes": n, "sha256": got, "url": url,
            "http_status": status, "final_url": final_url}


def find_release_zip(explicit: str | None) -> Path | None:
    if explicit:
        p = Path(explicit)
        if not p.is_file():
            raise HarnessError(f"--release-zip not found: {p}")
        return p
    rel_dir = WORKSPACE / "work" / "release"
    if not rel_dir.is_dir():
        return None
    hits: list[Path] = []
    for z in sorted(rel_dir.glob("*.zip")):
        try:
            with zipfile.ZipFile(z) as zf:
                names = zf.namelist()
                if any(n.endswith("/SHA256.txt") or n == "SHA256.txt" for n in names) and any(
                        n.lower().endswith("dewpoint.exe") for n in names):
                    hits.append(z)
        except Exception:
            continue
    return hits[0] if len(hits) == 1 else None


def resolve_expected(args: argparse.Namespace, checks: Checks | None = None) -> dict:
    """Fetch latest.json (or use --latest-json), download+verify the payload zip, extract the exe hash."""
    manifest_url = args.manifest_url
    raw: bytes
    if args.latest_json:
        raw = Path(args.latest_json).read_bytes()
        manifest_url = Path(args.latest_json).resolve().as_uri()
    else:
        status, final_url, _hdrs, body = http_get(manifest_url, timeout=30)
        if status != 200:
            raise HarnessError(f"latest.json not live: GET {manifest_url} -> HTTP {status}")
        raw = body
    try:
        doc = json.loads(raw.decode("utf-8-sig"))
    except Exception as e:
        raise HarnessError(f"latest.json is not valid JSON: {e}") from e
    out: dict = {"manifest_url": manifest_url, "manifest": doc}
    if doc.get("schema") != 1:
        raise HarnessError(f"latest.json schema is {doc.get('schema')!r}, expected 1")
    rel = doc.get("release") or {}
    targets = rel.get("targets") or {}
    version = rel.get("version")
    if not version:
        raise HarnessError("latest.json missing release.version")
    tgt = targets.get(args.target)
    if not isinstance(tgt, dict):
        raise HarnessError(f"latest.json has no release.targets[{args.target!r}] (have {sorted(targets)})")
    payload_sha = _parse_checksum(tgt)
    payload_size = tgt.get("size")
    raw_url = tgt.get("url")
    if not payload_sha or not isinstance(payload_size, int) or not raw_url:
        raise HarnessError(f"latest.json target incomplete: {tgt}")
    payload_url = urllib.parse.urljoin(manifest_url, raw_url)
    seq = doc.get("sequence")
    out.update({
        "version": version,
        "sequence": seq,
        "payload_url_raw": raw_url,
        "payload_url": payload_url,
        "payload_sha256": payload_sha,
        "payload_size": payload_size,
        "signature_present": bool(isinstance(tgt.get("signature"), str) and tgt["signature"].strip()),
        "signature_prefix": (tgt.get("signature") or "")[:24],
        "app": doc.get("app"), "artifact": doc.get("artifact"), "channel": doc.get("channel"),
        "release_notes": (rel.get("notes") or "")[:200],
        "targets": sorted(targets),
    })
    if checks is not None:
        checks.check("manifest_version_is_expected", version == args.expected_version,
                     f"latest.json version={version!r}, expected {args.expected_version!r}")
        checks.check("manifest_target_ed25519_signature_present", out["signature_present"],
                     f"signature prefix {out['signature_prefix']!r}")
        if isinstance(seq, int):
            checks.check("manifest_sequence_positive", seq > 0, f"sequence={seq}")
    cache_path = CACHE_DIR / f"payload-{payload_sha[:16].lower()}.zip"
    dl = download_file(payload_url, cache_path, payload_sha, payload_size)
    out["payload_download"] = {k: dl[k] for k in ("bytes", "sha256", "cached", "http_status", "final_url")}
    try:
        with zipfile.ZipFile(cache_path) as zf:
            exe_bytes, member = _exe_from_zip(zf)
            out["payload_members"] = zf.namelist()[:20]
    except zipfile.BadZipFile as e:
        raise HarnessError(f"payload {payload_url} is not a ZIP archive: {e}") from e
    if exe_bytes is None:
        raise HarnessError(f"payload zip has no dewpoint.exe (members: {out['payload_members']})")
    exe_sha = hashlib.sha256(exe_bytes).hexdigest().upper()
    out["exe_sha256"] = exe_sha
    out["exe_size"] = len(exe_bytes)
    out["payload_exe_member"] = member
    # Optional cross-check against local release ZIP from subagent B.
    rzip = find_release_zip(args.release_zip)
    out["release_zip"] = None
    if rzip is not None:
        with zipfile.ZipFile(rzip) as zf:
            rbytes, rmember = _exe_from_zip(zf)
            sha_txt = next((zf.read(n).decode("ascii", "replace").strip() for n in zf.namelist()
                            if n.endswith("SHA256.txt")), "")
        rsha = hashlib.sha256(rbytes).hexdigest().upper() if rbytes else None
        out["release_zip"] = {"path": str(rzip), "exe_sha256": rsha, "exe_member": rmember, "sha256_txt": sha_txt[:120]}
        if checks is not None:
            checks.check("release_zip_exe_matches_payload_exe", rsha == exe_sha,
                         f"release zip {rmember}={rsha} vs payload {member}={exe_sha}")
            checks.check("release_zip_sha256_txt_matches", sha_txt.upper().startswith(exe_sha),
                         f"SHA256.txt={sha_txt[:80]!r}")
    CACHE_DIR.mkdir(parents=True, exist_ok=True)
    (CACHE_DIR / f"expected-{version}.json").write_text(json.dumps(out, indent=2), encoding="utf-8")
    if checks is not None and not args.latest_json:
        latest_copy = CACHE_DIR / f"latest-{version}.json"
        latest_copy.write_bytes(raw)
        out["manifest_signature_check"] = verify_live_manifest(latest_copy, checks, args.target)
    return out


def extract_app_pubkey_hex() -> str | None:
    txt = read_text(RUNE_PREVIEW / "src" / "updater.rs")
    m = re.search(r"const\s+RELEASE_PUBLIC_KEY\s*:\s*\[u8;\s*32\]\s*=\s*\[(.*?)\];", txt, re.S)
    if not m:
        return None
    byte_strs = re.findall(r"0x([0-9a-fA-F]{2})", m.group(1))
    if len(byte_strs) != 32:
        return None
    return "".join(b.lower() for b in byte_strs)


def ensure_sigcheck(rebuild: bool = False) -> Path | None:
    root = E2E_DIR / "sigcheck"
    exe = root / "target" / "release" / "dewpoint-updater-sigcheck.exe"
    if exe.is_file() and not rebuild:
        return exe
    if not (root / "Cargo.toml").is_file():
        return None
    env = dict(os.environ)
    env["CARGO_TERM_PROGRESS_WHEN"] = "never"
    with open(root / "build.log", "w", encoding="utf-8") as lf:
        r = subprocess.run(["cargo", "build", "--release", "--manifest-path", str(root / "Cargo.toml"),
                            "--target-dir", str(root / "target")], env=env, stdout=lf, stderr=subprocess.STDOUT,
                           timeout=600)
    return exe if r.returncode == 0 and exe.is_file() else None


def run_sigcheck_verify(manifest_path: Path, pubkey_hex: str, target: str) -> dict | None:
    exe = ensure_sigcheck()
    if exe is None:
        return None
    r = subprocess.run([str(exe), "verify-manifest", str(manifest_path), pubkey_hex, target],
                       capture_output=True, text=True, timeout=60, creationflags=CREATE_NO_WINDOW)
    try:
        res = json.loads(r.stdout.strip().splitlines()[-1])
    except Exception:
        return {"ok": False, "error": f"sigcheck output unparsable: {r.stdout[:200]} {r.stderr[:200]}"}
    res["_exit"] = r.returncode
    return res


def verify_live_manifest(latest_path: Path, checks: Checks, target: str) -> dict:
    pubkey = extract_app_pubkey_hex()
    if not pubkey:
        checks.skip("live_manifest_signature_under_app_key", "could not read RELEASE_PUBLIC_KEY from updater.rs")
        return {"skipped": "no app public key"}
    res = run_sigcheck_verify(latest_path, pubkey, target)
    if res is None:
        checks.skip("live_manifest_signature_under_app_key", "sigcheck tool not available")
        return {"skipped": "no sigcheck"}
    if "_exit" not in res:
        checks.check("live_manifest_signature_under_app_key", False, str(res))
        return res
    res.pop("_exit", None)
    checks.check("live_manifest_signature_under_app_key", bool(res.get("ok")),
                 f"app pubkey {pubkey[:16]}.. -> {json.dumps(res)}")
    return res


# ----------------------------------------------------------------------------- old 0.9.0 build
def build_old_exe(args: argparse.Namespace, checks: Checks | None = None) -> dict:
    exe = Path(args.old_exe)
    want_banner = f"Dewpoint {args.old_version} (stable)"
    if args.skip_build:
        if not exe.is_file():
            raise HarnessError(f"--skip-build but old exe is missing: {exe}")
        banner = version_banner(exe)
        if banner != want_banner:
            raise HarnessError(f"old exe banner is {banner!r}, expected {want_banner!r}: {exe}")
        return {"built": False, "path": str(exe), "sha256": sha256_file(exe), "version": banner}
    busy = [p for p in list_processes() if p["name"].lower() in ("cargo.exe", "rustc.exe")]
    if busy:
        raise HarnessError("cargo/rustc is running; refusing to build the 0.9.0 binary into the shared "
                           f"target dir concurrently (pids {[p['pid'] for p in busy]})")
    target_root = Path(os.environ["CARGO_TARGET_DIR"]) if os.environ.get("CARGO_TARGET_DIR") else RUNE_PREVIEW / "target"
    built = target_root / "release" / "dewpoint-rune-preview.exe"
    old_dir = exe.parent
    old_dir.mkdir(parents=True, exist_ok=True)
    backup = old_dir / "release-target-backup.exe"
    backup_info = None
    if built.is_file():
        shutil.copy2(built, backup)
        backup_info = {"banner": version_banner(backup), "sha256": sha256_file(backup),
                       "mtime": built.stat().st_mtime}
    log(f"building 0.9.0 test binary: cargo build --release (DEWPOINT_BUILD_VERSION={args.old_version}) in {RUNE_PREVIEW}")
    env = dict(os.environ)
    env["DEWPOINT_BUILD_VERSION"] = args.old_version
    env["CARGO_TERM_PROGRESS_WHEN"] = "never"
    build_log = old_dir / f"build-{args.old_version}.log"
    began = time.time()
    with open(build_log, "w", encoding="utf-8") as lf:
        r = subprocess.run(["cargo", "build", "--release", "--locked"], cwd=RUNE_PREVIEW, env=env, stdout=lf,
                           stderr=subprocess.STDOUT, timeout=args.build_timeout)
    took = round(time.time() - began, 1)
    if r.returncode != 0:
        tail = "\n".join(build_log.read_text(encoding="utf-8", errors="replace").splitlines()[-25:])
        raise HarnessError(f"cargo build --release failed ({r.returncode}); see {build_log}\n{tail}")
    if not built.is_file():
        raise HarnessError(f"cargo build succeeded but {built} does not exist")
    tmp = exe.with_suffix(".exe.tmp")
    shutil.copy2(built, tmp)
    os.replace(tmp, exe)
    banner = version_banner(exe)
    info = {"built": True, "path": str(exe), "sha256": sha256_file(exe), "version": banner,
            "build_log": str(build_log), "build_seconds": took, "target_exe": str(built)}
    if banner != want_banner:
        raise HarnessError(f"freshly built old exe banner is {banner!r}, expected {want_banner!r}")
    # Put back the pre-existing release binary if it was the real expected-version build, so nobody
    # picking C:\xb\release\dewpoint.exe by hand grabs the 0.9.0 test build.
    # Only put the backup back when it is a recent expected-version build (so a stale binary is
    # never resurrected into the shared target dir). Otherwise leave the 0.9.0 build and say so.
    restore = None
    fresh_backup = bool(backup_info) and (time.time() - backup_info["mtime"] < 3 * 3600)
    if backup_info and fresh_backup and backup_info["banner"] == f"Dewpoint {args.expected_version} (stable)":
        if not any(p["name"].lower() in ("cargo.exe", "rustc.exe") for p in list_processes()):
            shutil.copy2(backup, built)
            restore = f"restored recent {args.expected_version} build to {built}"
        else:
            restore = "skipped restore: cargo/rustc started running"
    elif backup_info:
        restore = (f"WARNING: left {args.old_version} test build at {built}; prior exe banner was "
                   f"{backup_info['banner']!r} (not recent/expected, not restored). "
                   f"A plain 'cargo build --release' rebuilds {args.expected_version}.")
        log(restore)
    else:
        restore = f"no prior exe at {built}; {args.old_version} test build remains there"
    info["release_target_after"] = restore
    if checks is not None:
        checks.check("old_binary_version_banner", banner == want_banner, f"{exe} -> {banner!r}")
    log(f"old binary: {exe} sha256={info['sha256']} banner={banner!r} ({took}s)")
    return info


# ----------------------------------------------------------------------------- run environment
def seed_isolated_old_bundle(app_dir: Path, old_exe: Path) -> None:
    """Build a complete synthetic old-bundle layout around the local test executable.

    The real old binary still performs the online signed update; these inert
    test-only metadata/notice files let the whole-directory ownership gate
    exercise the same admission as the production portable package.
    """
    if not app_dir.is_dir() or any(app_dir.iterdir()):
        raise HarnessError("Old update fixture requires a new empty application directory")
    exe = app_dir / "dewpoint.exe"
    shutil.copy2(old_exe, exe)
    (app_dir / "SHA256.txt").write_text(f"{sha256_file(exe)}  dewpoint.exe\n", encoding="ascii")
    (app_dir / "README.txt").write_text("Isolated updater fixture; never distribute.", encoding="ascii")
    for launcher in ["Dewpoint.cmd", "Dewpoint-Isolated-Data.cmd", "Device-Free-Preview.cmd",
                     "Simulator.cmd", "CARTA Test.cmd"]:
        (app_dir / launcher).write_text("@rem Isolated fixture. Never launched.\n", encoding="ascii")
    licenses = app_dir / "Licenses"
    licenses.mkdir()
    expected = [
        "Dewpoint-fonts/Inter-OFL.txt", "Dewpoint-fonts/JetBrainsMono-OFL.txt",
        "Dewpoint-fonts/Phosphor-LICENSE-APACHE", "Dewpoint-fonts/Phosphor-LICENSE-MIT",
        "Dewpoint-fonts/SpaceGrotesk-OFL.txt", "Rune-embedded-assets/THIRD_PARTY_NOTICES.md",
        "Rune-embedded-assets/rune/IBMPlexMono-LICENSE.txt", "Rune-embedded-assets/rune/Inter-LICENSE.txt",
        "whisper.cpp-LICENSE.txt",
        "fixture-0/LICENSE",
    ]
    for relative in expected:
        file = licenses / relative
        file.parent.mkdir(parents=True, exist_ok=True)
        file.write_text("Synthetic updater fixture, not release notices.", encoding="ascii")
    (licenses / "index.json").write_text(json.dumps({"packages": [
        {"name": "fixture", "version": "0", "notice_files": ["LICENSE"]}]}), encoding="utf-8")


def build_run_env(data_dir: Path, extra: dict[str, str]) -> dict[str, str]:
    drop_exact = {"DEWPOINT_DATA_DIR", "DABAI_DATA_DIR", "DEWPOINT_BUILD_VERSION", "RUNE_READY_DIR",
                  "DEWPOINT_AI_DIR", "DEWPOINT_CARTA_LOG", "DEWPOINT_SHOW_ALL_BLE",
                  "DEWPOINT_NO_API", "DEWPOINT_NO_VOICE", "DEWPOINT_NO_TRAY"}
    env: dict[str, str] = {}
    for k, v in os.environ.items():
        ku = k.upper()
        if ku in drop_exact or ku.startswith("RUNE_UPDATE_") or ku == "RUNE_DIRS_ROOT":
            continue
        env[k] = v
    # Windows environment names are case-insensitive, including user-provided
    # test overrides. Do not construct ambiguous mixed-case duplicate keys.
    env.update({k: v for k, v in extra.items() if k.upper() not in drop_exact})
    # Fixture authority never includes the installed Store, AI cache, services or
    # CARTA logging. Apply these after optional test overrides as well.
    env["DEWPOINT_DATA_DIR"] = str(data_dir)
    env["DABAI_DATA_DIR"] = str(data_dir)
    env["DEWPOINT_AI_DIR"] = str(data_dir / "ai")
    env["DEWPOINT_NO_API"] = "1"
    env["DEWPOINT_NO_VOICE"] = "1"
    env["DEWPOINT_NO_TRAY"] = "1"
    for key in ("DEWPOINT_CARTA_LOG", "DEWPOINT_SHOW_ALL_BLE"):
        env.pop(key, None)
    return env


def e2e_env_pairs(args: argparse.Namespace) -> dict[str, str]:
    if args.no_e2e_env:
        return {}
    pairs = args.e2e_env if args.e2e_env is not None else ["DEWPOINT_UPDATE_E2E=1"]
    out: dict[str, str] = {}
    for kv in pairs:
        k, sep, v = kv.partition("=")
        if not sep or not k:
            raise HarnessError(f"--e2e-env expects KEY=VALUE, got {kv!r}")
        out[k] = v
    return out


def pick_closed_port() -> int:
    s = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
    s.bind(("127.0.0.1", 0))
    port = s.getsockname()[1]
    s.close()
    return port


def tree_listing(root: Path) -> str:
    lines: list[str] = []
    if not root.exists():
        return f"(missing) {root}\n"
    for dirpath, dirnames, filenames in os.walk(root):
        dirnames.sort()
        rel = os.path.relpath(dirpath, root)
        lines.append(f"[dir] {rel}")
        for f in sorted(filenames):
            p = Path(dirpath) / f
            try:
                lines.append(f"  {f}  {p.stat().st_size} bytes")
            except OSError:
                lines.append(f"  {f}  <stat failed>")
    return "\n".join(lines) + "\n"


def stop_processes_under(run_dir: Path, app_exe: Path | None, log_lines: list[str]) -> dict:
    """Gracefully close the relaunched app, force-kill anything left inside run_dir. Never touches
    processes outside run_dir."""
    killed: list[dict] = []
    # 1) graceful close for the relaunched dewpoint.exe instances inside this run
    for p in procs_under(run_dir):
        if app_exe and p["path"] and _norm(p["path"]) == _norm(app_exe):
            try:
                subprocess.run(["taskkill", "/PID", str(p["pid"])], capture_output=True, timeout=10,
                               creationflags=CREATE_NO_WINDOW)
            except Exception as e:
                log_lines.append(f"taskkill graceful {p['pid']} failed: {e}")
    grace_end = time.monotonic() + 6
    while time.monotonic() < grace_end and procs_under(run_dir):
        time.sleep(0.3)
    # 2) force kill whatever remains under run_dir (helper copies live in the updates dir inside run_dir)
    for p in procs_under(run_dir):
        ok = terminate_pid(p["pid"])
        killed.append({"pid": p["pid"], "name": p["name"], "path": p["path"], "terminated": ok})
        log_lines.append(f"force-terminated pid={p['pid']} {p['name']} ok={ok}")
    end = time.monotonic() + 8
    while time.monotonic() < end and procs_under(run_dir):
        time.sleep(0.25)
    leftover = [{"pid": p["pid"], "name": p["name"], "path": p["path"]} for p in procs_under(run_dir)]
    return {"force_killed": killed, "leftover": leftover}


def snapshot_evidence(run_dir: Path, data_dir: Path, out_dir: Path, extra_files: list[Path] | None = None) -> dict:
    out_dir.mkdir(parents=True, exist_ok=True)
    updates_dir = run_dir / f".{run_dir.joinpath('app').name}-updates"
    ev = out_dir / "evidence"
    ev.mkdir(parents=True, exist_ok=True)
    copied: list[str] = []
    pairs = [
        (updates_dir / "apply.log", "apply.log"),
        (updates_dir / "apply-timing.json", "apply-timing.json"),
        (updates_dir / "apply-error.json", "apply-error.json"),
        (run_dir / ".app.stage-receipt.json", "app.stage-receipt.json"),
        (data_dir / "updates.json", "updates.json"),
        (run_dir / "old.stdout.log", "old.stdout.log"),
        (run_dir / "old.stderr.log", "old.stderr.log"),
        (run_dir / "old-process.stdout.log", "old-process.stdout.log"),
        (run_dir / "old-process.stderr.log", "old-process.stderr.log"),
    ]
    if updates_dir.is_dir():
        for f in sorted(updates_dir.glob("*.json")):
            pairs.append((f, f"updates-dir-{f.name}"))
    for src, name in pairs:
        if src.is_file():
            try:
                shutil.copy2(src, ev / name)
                copied.append(name)
            except Exception as e:
                log(f"evidence copy {src} failed: {e}")
    (ev / "tree.txt").write_text(
        f"=== run dir {run_dir}\n{tree_listing(run_dir)}\n=== data dir {data_dir}\n{tree_listing(data_dir)}\n",
        encoding="utf-8")
    copied.append("tree.txt")
    return {"dir": str(ev), "files": copied}


def rmtree_retry(path: Path, attempts: int = 20) -> bool:
    for i in range(attempts):
        if not path.exists():
            return True
        try:
            shutil.rmtree(path)
            return True
        except Exception:
            time.sleep(0.4)
    return not path.exists()


# ----------------------------------------------------------------------------- scenario: upgrade
def cmd_preflight(args: argparse.Namespace) -> int:
    checks = Checks()
    src = inspect_source()
    log(f"source: {json.dumps(src)}")
    checks.check("source_public_key_resolved", src["public_key_resolved"] and not src["public_key_placeholder"],
                 f"updater.rs mtime {src['updater_rs_mtime']}")
    checks.check("source_apply_update_hook_in_main", src["apply_update_hook_in_main"],
                 "main.rs must dispatch rune_update --apply-update helper before normal launch")
    checks.check("source_e2e_env_knob_present", bool(src["e2e_env_names"]),
                 f"found {src['e2e_env_names']}")
    others = [p for p in list_processes() if _is_app_process(p)]
    checks.check("no_foreign_dewpoint_or_helper_process",
                 not others, f"other processes: {[(p['pid'], p['name']) for p in others]}")
    checks.check("single_instance_mutex_free", not mutex_held(),
                 "OpenMutexW(Local\\\\DewpointSingleInstance) says another instance holds it" if mutex_held() else "free")
    old_ok = False
    old_exe = Path(args.old_exe)
    if old_exe.is_file():
        banner = version_banner(old_exe)
        old_ok = banner == f"Dewpoint {args.old_version} (stable)"
        checks.check("old_exe_ready", old_ok, f"{old_exe} -> {banner!r} sha256={sha256_file(old_exe)}")
    else:
        checks.check("old_exe_ready", False, f"missing {old_exe} (run --build-old-only once source compiles)")
    release = None
    try:
        release = resolve_expected(args, checks)
        log(f"release: version={release['version']} sequence={release['sequence']} "
            f"payload={release['payload_sha256'][:16]}.. exe={release['exe_sha256'][:16]}..")
    except HarnessError as e:
        checks.check("github_release_live", False, str(e))
    ready = bool(release) and old_ok and src["apply_update_hook_in_main"] and src["public_key_resolved"] \
        and not others and not mutex_held() and bool(src["e2e_env_names"])
    receipt = {"ok": ready, "mode": "preflight", "at": now_iso(), "source": src,
               "old_exe": {"path": str(old_exe), "exists": old_exe.is_file(), "banner": version_banner(old_exe) if old_exe.is_file() else None},
               "release": release, "checks": checks.items, "ready_for_e2e": ready}
    emit_receipt(receipt, args, run_id="preflight")
    return 0 if ready else 1


def cmd_build_old(args: argparse.Namespace) -> int:
    checks = Checks()
    try:
        info = build_old_exe(args, checks)
    except HarnessError as e:
        checks.check("build_old_exe", False, str(e))
        emit_receipt({"ok": False, "mode": "build-old", "at": now_iso(), "checks": checks.items}, args, run_id="build-old")
        return 1
    emit_receipt({"ok": checks.ok, "mode": "build-old", "at": now_iso(), "old": info, "checks": checks.items},
                 args, run_id="build-old")
    return 0 if checks.ok else 1


def emit_receipt(receipt: dict, args: argparse.Namespace, run_id: str) -> None:
    text = json.dumps(receipt, indent=2, default=str)
    out_dir = RESULTS_DIR / run_id
    try:
        out_dir.mkdir(parents=True, exist_ok=True)
        (out_dir / "receipt.json").write_text(text + "\n", encoding="utf-8")
        receipt.setdefault("receipt_path", str(out_dir / "receipt.json"))
    except OSError as e:
        log(f"could not write receipt under results: {e}")
    if args.json_out:
        p = Path(args.json_out)
        p.parent.mkdir(parents=True, exist_ok=True)
        p.write_text(text + "\n", encoding="utf-8")
    print(text, flush=True)


def cmd_upgrade(args: argparse.Namespace) -> int:
    checks = Checks()
    run_id = args.run_id or (_dt.datetime.now().strftime("%Y%m%d-%H%M%S") + f"-{os.getpid()}")
    run_dir = RUNS_DIR / run_id
    app_dir = run_dir / "app"
    app_exe = app_dir / "dewpoint.exe"
    updates_dir = run_dir / f".{app_dir.name}-updates"
    data_dir = Path(args.data_dir).resolve() if args.data_dir else run_dir / "data"
    receipt: dict = {"ok": False, "mode": "upgrade", "run_id": run_id, "at": now_iso(), "run_dir": str(run_dir),
                     "data_dir": str(data_dir)}
    log_lines: list[str] = []
    proc: subprocess.Popen | None = None
    out_f = err_f = None
    t0 = time.monotonic()

    try:
        # ---- preflight ----------------------------------------------------------------
        src = inspect_source()
        receipt["source"] = src
        checks.check("source_public_key_resolved", src["public_key_resolved"] and not src["public_key_placeholder"],
                     f"updater.rs mtime {src['updater_rs_mtime']}")
        checks.check("source_apply_update_hook_in_main", src["apply_update_hook_in_main"],
                     "main.rs must dispatch rune_update --apply-update helper before normal launch")
        if not args.no_e2e_env and not src["e2e_env_names"]:
            knob_auto = checks.check("source_e2e_env_knob_present", False,
                                     "DEWPOINT_UPDATE_E2E knob not found in rune-preview/src")
        else:
            checks.check("source_e2e_env_knob_present", True, f"env knob names found: {src['e2e_env_names']}")
        others = [p for p in list_processes() if _is_app_process(p)]
        if not checks.check("no_foreign_dewpoint_or_helper_process", not others,
                            f"other processes: {[(p['pid'], p['name'], p['path']) for p in others]}"):
            raise HarnessError("another Dewpoint/helper process is running; refusing to run with shared single-instance mutex")
        if not checks.check("single_instance_mutex_free", not mutex_held(),
                            "Local\\\\DewpointSingleInstance is held by another process"):
            raise HarnessError("Dewpoint single-instance mutex is held; close other Dewpoint instances first")

        if args.skip_release_check:
            if not args.expected_exe_sha256:
                raise HarnessError("--skip-release-check requires --expected-exe-sha256")
            expected = {"version": args.expected_version, "exe_sha256": args.expected_exe_sha256.upper(),
                        "payload_sha256": None, "payload_size": None, "sequence": args.expected_sequence,
                        "manifest_url": None, "payload_url": None, "skipped_release_check": True}
            checks.skip("release_manifest_checks", "--skip-release-check")
        else:
            expected = resolve_expected(args, checks)
            if args.expected_exe_sha256:
                checks.check("expected_exe_sha256_arg_matches_release", expected["exe_sha256"] == args.expected_exe_sha256.upper(),
                             f"release={expected['exe_sha256']} arg={args.expected_exe_sha256.upper()}")
            checks.check("release_version_is_expected", expected["version"] == args.expected_version,
                         f"release={expected['version']!r} expected={args.expected_version!r}")
        receipt["expected"] = {k: expected.get(k) for k in (
            "version", "sequence", "payload_sha256", "payload_size", "exe_sha256", "exe_size", "manifest_url",
            "payload_url", "payload_url_raw", "signature_present", "payload_exe_member", "release_zip",
            "payload_download", "targets", "channel", "app", "artifact")}
        want_exe_sha = expected["exe_sha256"].upper()

        # ---- old binary ---------------------------------------------------------------
        old = build_old_exe(args, checks)
        receipt["old"] = old
        checks.check("old_banner_matches_old_version", old["version"] == f"Dewpoint {args.old_version} (stable)",
                     f"{old['version']!r}")
        checks.check("old_exe_differs_from_new", old["sha256"] != want_exe_sha,
                     f"old={old['sha256'][:16]}.. new={want_exe_sha[:16]}..")

        # ---- isolated run dir ---------------------------------------------------------
        if run_dir.exists():
            raise HarnessError(f"run dir already exists: {run_dir}")
        app_dir.mkdir(parents=True)
        if args.data_dir:
            if data_dir.exists() and any(data_dir.iterdir()):
                raise HarnessError(f"--data-dir must be empty or nonexistent: {data_dir}")
        data_dir.mkdir(parents=True, exist_ok=True)
        seed_isolated_old_bundle(app_dir, Path(old["path"]))
        receipt["launch"] = {
            "app_exe": str(app_exe), "updates_dir": str(updates_dir), "data_dir": str(data_dir),
            "initial_exe_sha256": sha256_file(app_exe), "started_at": now_iso(),
            "e2e_env": e2e_env_pairs(args),
        }
        env = build_run_env(data_dir, e2e_env_pairs(args))
        out_f = open(run_dir / "old-process.stdout.log", "wb")
        err_f = open(run_dir / "old-process.stderr.log", "wb")
        log(f"launching old exe: {app_exe} (data={data_dir}, env e2e={e2e_env_pairs(args)})")
        proc = subprocess.Popen([str(app_exe)], cwd=str(app_dir), env=env, stdin=subprocess.DEVNULL,
                                stdout=out_f, stderr=err_f, creationflags=CREATE_NO_WINDOW)
        old_pid = proc.pid
        receipt["launch"]["old_pid"] = old_pid

        # ---- poll ---------------------------------------------------------------------
        deadline = t0 + args.timeout
        events: list[str] = []
        last_sig = None
        outcome = "timeout"
        old_rc = None
        samples: list[dict] = []
        fail_seen_at: float | None = None
        success_since: float | None = None
        while time.monotonic() < deadline:
            t = round(time.monotonic() - t0, 1)
            old_rc = proc.poll()
            cur_sha = safe_sha256(app_exe)
            store = read_json(data_dir / "updates.json") or {}
            timing = read_json(updates_dir / "apply-timing.json")
            apply_log = read_text(updates_dir / "apply.log")
            procs = procs_under(run_dir)
            helpers = [p for p in procs if "helper" in p["name"].lower() or is_under(p["path"], updates_dir)]
            apps = [p for p in procs if p["path"] and _norm(p["path"]) == _norm(app_exe)]
            new_apps = [p for p in apps if p["pid"] != old_pid]
            apply_error = (updates_dir / "apply-error.json").exists()
            inst = store.get("installed_release") or {}
            bundle = store.get("installed_bundle") or {}
            exe_state = "old" if cur_sha == old["sha256"] else ("new" if cur_sha == want_exe_sha else ("swapping" if cur_sha is None else "other"))
            sig = (old_rc is None, exe_state, len(helpers), len(new_apps), inst.get("version"),
                   bool(timing.get("ok")) if isinstance(timing, dict) else None, apply_error)
            if sig != last_sig:
                line = (f"t={t}s old_alive={old_rc is None} exe={exe_state} helpers={len(helpers)} "
                        f"new_apps={[p['pid'] for p in new_apps]} installed={inst.get('version')} "
                        f"timing_ok={sig[5]} apply_error={apply_error}")
                events.append(line)
                log(line)
                last_sig = sig
            sample = {"t": t, "old_rc": old_rc, "exe_state": exe_state, "helpers": len(helpers),
                      "apps": [p["pid"] for p in apps], "installed_version": inst.get("version"),
                      "timing_ok": timing.get("ok") if isinstance(timing, dict) else None}
            samples.append(sample)

            ready_now = (
                old_rc is not None
                and exe_state == "new"
                and bool(new_apps)
                and not helpers
                and not apply_error
                and isinstance(timing, dict) and timing.get("ok") is True
                and inst.get("version") == expected["version"]
                and str(bundle.get("exe_sha256", "")).upper() == want_exe_sha
            )
            if ready_now:
                if success_since is None:
                    success_since = time.monotonic()
                elif time.monotonic() - success_since >= args.settle:
                    outcome = "success"
                    break
            else:
                success_since = None
            failed_now = (
                apply_error
                or any(m in apply_log for m in FAIL_LOG_MARKERS)
                or (old_rc is not None and not new_apps and not helpers
                    and not (isinstance(timing, dict) and timing.get("ok") is True))
            )
            if failed_now:
                if fail_seen_at is None:
                    fail_seen_at = time.monotonic()
                elif time.monotonic() - fail_seen_at >= 4.0 and not helpers:
                    outcome = "failed"
                    break
            time.sleep(0.5)

        # ---- post-run observation -------------------------------------------------------
        old_rc = proc.poll()
        cur_sha = safe_sha256(app_exe)
        store = read_json(data_dir / "updates.json") or {}
        timing = read_json(updates_dir / "apply-timing.json")
        apply_log = read_text(updates_dir / "apply.log")
        apply_error = read_json(updates_dir / "apply-error.json") if (updates_dir / "apply-error.json").exists() else None
        procs = procs_under(run_dir)
        helpers = [p for p in procs if "helper" in p["name"].lower() or is_under(p["path"], updates_dir)]
        apps = [p for p in procs if p["path"] and _norm(p["path"]) == _norm(app_exe)]
        new_apps = [p for p in apps if p["pid"] != old_pid]
        inst = store.get("installed_release") or {}
        bundle = store.get("installed_bundle") or {}
        seqs = store.get("sequences_by_channel") or {}
        stable_seq = (seqs.get("stable") or {}) if isinstance(seqs, dict) else {}
        banner_after = version_banner(app_exe) if app_exe.is_file() else None
        terminal_apps = [p for p in new_apps if pid_alive(p["pid"])]

        receipt["outcome"] = outcome
        receipt["elapsed_seconds"] = round(time.monotonic() - t0, 1)
        receipt["events"] = events
        receipt["observed"] = {
            "old_exit_code": old_rc,
            "installed_exe_sha256": cur_sha,
            "installed_exe_version_banner": banner_after,
            "new_app_pids": [p["pid"] for p in terminal_apps],
            "helper_pids": [p["pid"] for p in helpers],
            "apply_error": apply_error,
            "apply_timing": timing,
            "store": store,
            "stable_sequence": stable_seq,
            "apply_log_lines": apply_log.count("\n"),
        }

        # ---- assertions ---------------------------------------------------------------
        checks.check("upgrade_completed_within_timeout", outcome == "success",
                     f"outcome={outcome} after {receipt['elapsed_seconds']}s (timeout {args.timeout}s)")
        checks.check("old_process_exited_zero", old_rc == 0, f"old pid {old_pid} exit code {old_rc}")
        checks.check("installed_exe_sha256_equals_release_exe", cur_sha == want_exe_sha,
                     f"installed={cur_sha} expected={want_exe_sha}")
        checks.check("installed_exe_version_banner",
                     banner_after == f"Dewpoint {expected['version']} (stable)",
                     f"dewpoint.exe --version -> {banner_after!r}")
        checks.check("store_installed_release_version", inst.get("version") == expected["version"],
                     f"installed_release={inst}")
        if expected.get("payload_sha256"):
            checks.check("store_installed_release_sha256_is_payload", str(inst.get("sha256", "")).upper() == expected["payload_sha256"].upper(),
                         f"store={inst.get('sha256')} manifest={expected['payload_sha256']}")
        checks.check("store_installed_bundle_exe_sha256", str(bundle.get("exe_sha256", "")).upper() == want_exe_sha,
                     f"installed_bundle.exe_sha256={bundle.get('exe_sha256')}")
        checks.check("store_staged_bundle_cleared", not store.get("staged_bundle"), f"staged_bundle={store.get('staged_bundle')!r}")
        checks.check("store_no_failed_apply", not store.get("failed_apply"), f"failed_apply={store.get('failed_apply')!r}")
        if isinstance(expected.get("sequence"), int):
            checks.check("store_monotonic_sequence_highwater",
                         stable_seq.get("last_sequence") == expected["sequence"],
                         f"sequences_by_channel.stable={stable_seq} manifest sequence={expected['sequence']}")
        checks.check("relaunched_app_running", bool(terminal_apps),
                     f"new dewpoint.exe pids={[p['pid'] for p in terminal_apps]} (old pid {old_pid})")
        checks.check("no_helper_process_left", not helpers, f"helpers={[(p['pid'], p['name']) for p in helpers]}")
        checks.check("no_apply_error_receipt", apply_error is None, f"apply-error.json={apply_error}")
        checks.check("apply_timing_ok", isinstance(timing, dict) and timing.get("ok") is True,
                     f"ok={timing.get('ok') if isinstance(timing, dict) else timing} "
                     f"swapped_via={timing.get('swapped_via') if isinstance(timing, dict) else None} "
                     f"launched_via={timing.get('launched_via') if isinstance(timing, dict) else None} "
                     f"error={timing.get('error') if isinstance(timing, dict) else None}")
        ver = expected["version"]
        markers = {
            "helper_started": f"installing {ver} from" in apply_log,
            "old_process_exited": f"process {old_pid} exited" in apply_log,
            "new_version_in_place": f"{ver} is in place" in apply_log,
            "replacement_started": "started " in apply_log and "spawn took" in apply_log,
            "replacement_ready": "replacement process ready" in apply_log,
        }
        for name, ok in markers.items():
            checks.check(f"apply_log_{name}", ok, "" if ok else f"missing marker; log tail: {apply_log[-400:]!r}")

        # ---- evidence + cleanup ---------------------------------------------------------
        receipt["evidence"] = snapshot_evidence(run_dir, data_dir, RESULTS_DIR / run_id)
        out_f.close(); err_f.close()
        cleanup = stop_processes_under(run_dir, app_exe, log_lines)
        cleanup["leftover_after_cleanup_ok"] = not cleanup["leftover"]
        receipt["cleanup"] = cleanup
        checks.check("cleanup_no_leftover_process", not cleanup["leftover"], f"leftover={cleanup['leftover']}")
        if not args.keep:
            removed = rmtree_retry(run_dir)
            receipt["run_dir_removed"] = removed
            if not removed:
                log(f"warning: could not remove run dir {run_dir}")
        receipt["ok"] = checks.ok
        receipt["checks"] = checks.items
        receipt["cleanup_log"] = log_lines
        receipt["negative_checks"] = {
            "offline_unreachable_github": "run separately: --offline-check (dead localhost HTTPS_PROXY)",
            "tamper_wrong_signature": "run separately: --sigcheck (same rune-update crate + TrustPolicy offline) "
                                      "plus live latest.json signature verification under the app key",
            "why_not_in_this_run": "the release binary pins its feed URL to github.com and the loopback transport is "
                                   "debug-only, so a tampered manifest cannot be served to the release binary "
                                   "without publishing another release",
        }
    except HarnessError as e:
        log(f"harness error: {e}")
        receipt["error"] = str(e)
        receipt["checks"] = checks.items
        receipt["ok"] = False
        try:
            if run_dir.exists():
                receipt["evidence"] = snapshot_evidence(run_dir, data_dir, RESULTS_DIR / run_id)
        except Exception as e2:
            log(f"evidence snapshot failed: {e2}")
    finally:
        for f in (out_f, err_f):
            try:
                if f and not f.closed:
                    f.close()
            except Exception:
                pass
        if proc is not None and proc.poll() is None:
            terminate_pid(proc.pid)
        if run_dir.exists():
            cleanup = stop_processes_under(run_dir, app_exe, log_lines)
            receipt.setdefault("cleanup", {}).update(cleanup)
            if not args.keep and "evidence" in receipt:
                receipt["run_dir_removed"] = rmtree_retry(run_dir)

    emit_receipt(receipt, args, run_id)
    return 0 if receipt.get("ok") else 1


# ----------------------------------------------------------------------------- scenario: offline
def cmd_offline(args: argparse.Namespace) -> int:
    """Negative check: with GitHub unreachable (dead localhost proxy), the old app must stay alive,
    not crash, not stage/install anything, and not spawn a helper."""
    checks = Checks()
    run_id = "offline-" + (_dt.datetime.now().strftime("%Y%m%d-%H%M%S") + f"-{os.getpid()}")
    run_dir = RUNS_DIR / run_id
    app_dir = run_dir / "app"
    app_exe = app_dir / "dewpoint.exe"
    updates_dir = run_dir / f".{app_dir.name}-updates"
    data_dir = run_dir / "data"
    receipt: dict = {"ok": False, "mode": "offline-check", "run_id": run_id, "at": now_iso(), "run_dir": str(run_dir)}
    log_lines: list[str] = []
    proc: subprocess.Popen | None = None
    out_f = err_f = None
    try:
        old = build_old_exe(args, checks)
        others = [p for p in list_processes() if _is_app_process(p)]
        if not checks.check("no_foreign_dewpoint_or_helper_process", not others, f"{[(p['pid'], p['name']) for p in others]}"):
            raise HarnessError("another Dewpoint/helper process is running")
        if not checks.check("single_instance_mutex_free", not mutex_held(), "mutex held"):
            raise HarnessError("Dewpoint single-instance mutex is held")
        app_dir.mkdir(parents=True)
        data_dir.mkdir(parents=True)
        seed_isolated_old_bundle(app_dir, Path(old["path"]))
        port = pick_closed_port()
        proxy = f"http://127.0.0.1:{port}"
        extra = e2e_env_pairs(args)
        extra.update({"HTTPS_PROXY": proxy, "HTTP_PROXY": proxy, "https_proxy": proxy, "http_proxy": proxy,
                      "ALL_PROXY": proxy, "all_proxy": proxy, "NO_PROXY": "", "no_proxy": ""})
        env = build_run_env(data_dir, extra)
        out_f = open(run_dir / "old-process.stdout.log", "wb")
        err_f = open(run_dir / "old-process.stderr.log", "wb")
        log(f"launching old exe offline (dead proxy {proxy}): {app_exe}")
        proc = subprocess.Popen([str(app_exe)], cwd=str(app_dir), env=env, stdin=subprocess.DEVNULL,
                                stdout=out_f, stderr=err_f, creationflags=CREATE_NO_WINDOW)
        deadline = time.monotonic() + args.offline_wait
        while time.monotonic() < deadline:
            if proc.poll() is not None:
                break
            time.sleep(0.5)
        rc = proc.poll()
        alive = rc is None and pid_alive(proc.pid)
        cur_sha = safe_sha256(app_exe)
        store = read_json(data_dir / "updates.json") or {}
        timing = read_json(updates_dir / "apply-timing.json")
        procs = procs_under(run_dir)
        helpers = [p for p in procs if "helper" in p["name"].lower() or is_under(p["path"], updates_dir)]
        stderr_txt = read_text(run_dir / "old-process.stderr.log")
        receipt["observed"] = {"old_pid": proc.pid, "alive_after_wait": alive, "exit_code": rc,
                               "exe_sha256_unchanged": cur_sha == old["sha256"], "store": store,
                               "apply_timing": timing, "helpers": len(helpers), "stderr_tail": stderr_txt[-800:],
                               "waited_seconds": args.offline_wait, "proxy": proxy}
        checks.check("offline_app_still_running", alive, f"exit code {rc} after {args.offline_wait}s")
        checks.check("offline_exe_not_replaced", cur_sha == old["sha256"], f"sha256={cur_sha}")
        checks.check("offline_no_update_installed", not store.get("installed_release") and not store.get("installed_bundle"),
                     f"installed_release={store.get('installed_release')}")
        checks.check("offline_no_helper_spawned", not helpers, f"helpers={[(p['pid'], p['name']) for p in helpers]}")
        checks.check("offline_no_apply_attempt", not (updates_dir / "apply.log").exists(),
                     "apply.log absent" if not (updates_dir / "apply.log").exists() else "apply.log exists")
        receipt["evidence"] = snapshot_evidence(run_dir, data_dir, RESULTS_DIR / run_id)
        receipt["ok"] = checks.ok
        receipt["checks"] = checks.items
        receipt["limitations"] = [
            "Offline failure is simulated with a dead localhost HTTPS_PROXY; HTTP 404/manifest tamper/wrong-signature "
            "rejection cannot be injected into the release binary because the feed URL is pinned to github.com and "
            "the loopback transport + feed overrides only exist in debug builds.",
        ]
    except HarnessError as e:
        receipt["error"] = str(e)
        receipt["checks"] = checks.items
        receipt["ok"] = False
    finally:
        for f in (out_f, err_f):
            try:
                if f and not f.closed:
                    f.close()
            except Exception:
                pass
        if proc is not None and proc.poll() is None:
            terminate_pid(proc.pid)
        if run_dir.exists():
            cleanup = stop_processes_under(run_dir, app_exe, log_lines)
            receipt["cleanup"] = cleanup
            if not args.keep:
                receipt["run_dir_removed"] = rmtree_retry(run_dir)
    emit_receipt(receipt, args, run_id)
    return 0 if receipt.get("ok") else 1


# ----------------------------------------------------------------------------- scenario: tamper / sigcheck
def cmd_sigcheck(args: argparse.Namespace) -> int:
    """Offline tamper checks: (1) same rune-update crate + TrustPolicy rejects wrong-key, tampered,
    missing-signature, replayed-sequence and 404 manifests; (2) the live latest.json verifies under
    the app's baked-in public key, and copies mutated in sha256/version/signature are rejected."""
    checks = Checks()
    run_id = "sigcheck-" + _dt.datetime.now().strftime("%Y%m%d-%H%M%S")
    receipt: dict = {"ok": False, "mode": "sigcheck", "run_id": run_id, "at": now_iso()}
    exe = ensure_sigcheck(rebuild=args.rebuild_sigcheck)
    if exe is None:
        checks.check("sigcheck_tool_built", False, f"see {E2E_DIR / 'sigcheck' / 'build.log'}")
        receipt["checks"] = checks.items
        emit_receipt(receipt, args, run_id)
        return 1
    checks.check("sigcheck_tool_built", True, str(exe))
    r = subprocess.run([str(exe), "selftest"], capture_output=True, text=True, timeout=120,
                       creationflags=CREATE_NO_WINDOW)
    lines = [l for l in r.stdout.splitlines() if l.startswith(("PASS:", "FAIL:", "SUMMARY"))]
    receipt["selftest"] = lines
    for l in lines:
        if l.startswith(("PASS:", "FAIL:")):
            name, _, detail = l[5:].strip().partition(" -- ")
            checks.check(f"selftest_{name}", l.startswith("PASS:"), detail)
    checks.check("selftest_exit_zero", r.returncode == 0, f"exit {r.returncode}")

    # Live/local manifest signature under the app key + mutation rejection.
    pubkey = extract_app_pubkey_hex()
    checks.check("app_public_key_extracted", bool(pubkey), f"hex={pubkey}")
    raw: bytes | None = None
    src = None
    if args.latest_json:
        raw = Path(args.latest_json).read_bytes()
        src = str(args.latest_json)
    else:
        status, _fu, _h, body = http_get(args.manifest_url, timeout=30)
        if status == 200:
            raw = body
            src = args.manifest_url
        else:
            checks.skip("live_manifest_signature_under_app_key", f"latest.json not live (HTTP {status})")
    receipt["manifest_source"] = src
    if raw is not None and pubkey:
        tmp_dir = E2E_DIR / "scratch" / run_id
        tmp_dir.mkdir(parents=True, exist_ok=True)
        good = tmp_dir / "latest.json"
        good.write_bytes(raw)
        res = run_sigcheck_verify(good, pubkey, args.target)
        checks.check("manifest_signature_under_app_key",
                     bool(res and res.get("ok")), json.dumps(res)[:400])
        receipt["manifest_verify"] = res
        try:
            doc = json.loads(raw.decode("utf-8-sig"))
            tgt = doc["release"]["targets"][args.target]
            mutations = {}
            sha_orig = _parse_checksum(tgt)
            if sha_orig:
                flipped = ("0" if sha_orig[0] != "0" else "1") + sha_orig[1:]
                m = json.loads(raw.decode("utf-8-sig"))
                m["release"]["targets"][args.target]["sha256"] = flipped.lower()
                m["release"]["targets"][args.target].pop("checksum", None)
                mutations["tampered_sha256"] = json.dumps(m)
            m = json.loads(raw.decode("utf-8-sig"))
            m["release"]["version"] = str(m["release"]["version"]) + "9"
            mutations["tampered_version"] = json.dumps(m)
            m = json.loads(raw.decode("utf-8-sig"))
            m["release"]["targets"][args.target].pop("signature", None)
            mutations["missing_signature"] = json.dumps(m)
            for name, text in mutations.items():
                p = tmp_dir / f"latest-{name}.json"
                p.write_text(text, encoding="utf-8")
                res = run_sigcheck_verify(p, pubkey, args.target)
                checks.check(f"manifest_{name}_rejected", bool(res) and not res.get("ok"),
                             json.dumps(res)[:300])
                receipt.setdefault("mutations", {})[name] = res
        except Exception as e:
            checks.check("manifest_mutations_constructed", False, f"{type(e).__name__}: {e}")
        finally:
            rmtree_retry(tmp_dir, attempts=5)
    receipt["ok"] = checks.ok
    receipt["checks"] = checks.items
    emit_receipt(receipt, args, run_id)
    return 0 if receipt["ok"] else 1


# ----------------------------------------------------------------------------- CLI
def parse_args(argv: list[str]) -> argparse.Namespace:
    p = argparse.ArgumentParser(description="Dewpoint real-binary updater end-to-end test harness")
    p.add_argument("--old-exe", default=str(DEFAULT_OLD_EXE), help="0.9.0 test binary path (default work/e2e/old/dewpoint.exe)")
    p.add_argument("--old-version", default="0.9.0")
    p.add_argument("--expected-version", default="1.0.0")
    p.add_argument("--data-dir", default=None, help="explicit empty DEWPOINT_DATA_DIR (default: fresh dir under the run)")
    p.add_argument("--timeout", type=float, default=300.0, help="seconds to wait for the full upgrade")
    p.add_argument("--settle", type=float, default=2.0, help="seconds success conditions must hold before declaring success")
    p.add_argument("--skip-build", action="store_true", help="reuse --old-exe instead of building 0.9.0")
    p.add_argument("--build-timeout", type=float, default=1500.0)
    p.add_argument("--build-old-only", action="store_true")
    p.add_argument("--preflight", action="store_true")
    p.add_argument("--offline-check", action="store_true")
    p.add_argument("--sigcheck", action="store_true", help="offline tamper/signature rejection checks (no app launch)")
    p.add_argument("--rebuild-sigcheck", action="store_true")
    p.add_argument("--offline-wait", type=float, default=25.0)
    p.add_argument("--manifest-url", default=DEFAULT_MANIFEST_URL)
    p.add_argument("--latest-json", default=None, help="use a local latest.json instead of the live GitHub one")
    p.add_argument("--target", default=DEFAULT_TARGET)
    p.add_argument("--release-zip", default=None, help="local release ZIP to cross-check the exe sha (auto-detected in work/release)")
    p.add_argument("--skip-release-check", action="store_true")
    p.add_argument("--expected-exe-sha256", default=None)
    p.add_argument("--expected-sequence", type=int, default=None)
    p.add_argument("--e2e-env", action="append", default=None, help="KEY=VALUE override (default: DEWPOINT_UPDATE_E2E=1)")
    p.add_argument("--no-e2e-env", action="store_true", help="do not inject DEWPOINT_UPDATE_E2E (uses production 12s delay)")
    p.add_argument("--keep", action="store_true", help="keep work/e2e/runs/<run_id> after the run")
    p.add_argument("--run-id", default=None)
    p.add_argument("--json-out", default=None)
    return p.parse_args(argv)


def main(argv: list[str] | None = None) -> int:
    args = parse_args(sys.argv[1:] if argv is None else argv)
    if os.name != "nt":
        print(json.dumps({"ok": False, "error": "Windows-only harness"}))
        return 2
    E2E_DIR.mkdir(parents=True, exist_ok=True)
    if args.preflight:
        return cmd_preflight(args)
    if args.build_old_only:
        return cmd_build_old(args)
    if args.offline_check:
        return cmd_offline(args)
    if args.sigcheck:
        return cmd_sigcheck(args)
    return cmd_upgrade(args)


if __name__ == "__main__":
    sys.exit(main())
