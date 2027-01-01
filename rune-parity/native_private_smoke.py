"""Device-free native preview/measurement on a private non-input Win32 desktop.

Usage: python -B rune-parity/native_private_smoke.py EXE NEW_OUTPUT_DIR
       --size 1180x760 --size 3440x1440 --sample-seconds 2
Only preview is launched. No desktop switching, foreground activation,
keyboard/mouse input, screenshots, real store, Bluetooth or microphone work.
"""
import argparse
import ctypes as w
from ctypes import wintypes as t
import hashlib
import json
import math
import os
from pathlib import Path
import re
import statistics
import time
import uuid

WAIT_OBJECT_0, WAIT_TIMEOUT = 0, 258
# Never affect the position, activation, owner or Z order of the app/window.
RESIZE_FLAGS = 0x0002 | 0x0004 | 0x0010 | 0x0200 | 0x4000


def client_size(value):
    match = re.fullmatch(r"([0-9]{3,4})[xX]([0-9]{3,4})", value)
    if not match:
        raise argparse.ArgumentTypeError("size must be WIDTHxHEIGHT")
    width, height = map(int, match.groups())
    if not 640 <= width <= 7680 or not 480 <= height <= 4320:
        raise argparse.ArgumentTypeError("size must be 640..7680 by 480..4320")
    return width, height


def finite_seconds(value):
    try:
        seconds = float(value)
    except ValueError as exc:
        raise argparse.ArgumentTypeError("sample duration must be numeric") from exc
    if not math.isfinite(seconds) or not 0.5 <= seconds <= 10.0:
        raise argparse.ArgumentTypeError("sample duration must be 0.5..10 seconds")
    return seconds


def digest(value):
    if not re.fullmatch(r"[0-9a-fA-F]{64}", value):
        raise argparse.ArgumentTypeError("expected SHA-256 must be 64 hex characters")
    return value.lower()


def parse_args(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("exe", type=Path, help="exact preview-capable candidate executable")
    parser.add_argument("output", type=Path, help="new receipt directory (must not exist)")
    parser.add_argument("--expected-sha256", type=digest)
    parser.add_argument("--size", type=client_size, action="append", default=[],
                        help="desired native client size; repeat for up to four sizes")
    parser.add_argument("--sample-seconds", type=finite_seconds,
                        help="seconds per size (default 2, or 10 when checking idle GPU use)")
    parser.add_argument("--sample-interval-ms", type=int, choices=range(100, 1001, 50), default=250)
    parser.add_argument("--gpu-counters", action="store_true",
                        help="opt-in per-owned-process Windows GPU Engine PDH samples (1 s intervals)")
    parser.add_argument("--max-idle-gpu-percent", type=float, metavar="PERCENT",
                        help="fail if any sampled engine exceeds this percentage at any size or counters are incomplete")
    args = parser.parse_args(argv)
    if args.sample_seconds is None:
        args.sample_seconds = 10.0 if args.max_idle_gpu_percent is not None else 2.0
    if args.max_idle_gpu_percent is not None:
        if not 0 <= args.max_idle_gpu_percent <= 100:
            parser.error("idle GPU limit must be 0..100 percent")
        if args.sample_seconds < 5:
            parser.error("sample at least 5 seconds to cover two idle title transitions")
        args.gpu_counters = True
    if len(args.size) > 4 or len(set(args.size)) != len(args.size):
        parser.error("request at most four distinct client sizes")
    return args


def file_sha256(path):
    with path.open("rb") as f:
        return hashlib.file_digest(f, "sha256").hexdigest()


def checked_paths(args):
    exe = args.exe.resolve(strict=True)
    if exe.suffix.lower() != ".exe" or not exe.is_file():
        raise ValueError("expected a regular executable file")
    out = args.output.resolve()
    if out.exists() or args.output.is_symlink():
        raise ValueError("refusing reused output directory")
    sha256 = file_sha256(exe)
    if args.expected_sha256 and args.expected_sha256 != sha256:
        raise ValueError("candidate SHA-256 does not match the expected build")
    return exe, out, sha256


def dimensions(rect):
    return [rect[2] - rect[0], rect[3] - rect[1]]


def requested_outer(window, target):
    # Border sizes are observed, not inferred from a fixed scale or theme.
    outer, client = dimensions(window["outer"]), dimensions(window["client"])
    return tuple(max(1, wanted + outer[i] - client[i]) for i, wanted in enumerate(target))


def sample_summary(samples, elapsed, logical_cpus):
    """CPU use is process-time delta, not a utilization or FPS estimate from UI."""
    if len(samples) < 2 or elapsed <= 0 or logical_cpus < 1:
        raise ValueError("insufficient process samples")
    cpu_ms = samples[-1]["cpu_ms"] - samples[0]["cpu_ms"]
    if cpu_ms < 0:
        raise ValueError("process CPU clock moved backwards")
    core_pct = cpu_ms / (elapsed * 10)
    return {
        "elapsed_s": elapsed,
        "cpu_time_delta_ms": cpu_ms,
        "cpu_percent_one_logical_cpu": core_pct,
        "cpu_percent_all_logical_cpus": core_pct / logical_cpus,
        "logical_cpus": logical_cpus,
        "working_set_bytes_min": min(s["working_set_bytes"] for s in samples),
        "working_set_bytes_median": statistics.median(s["working_set_bytes"] for s in samples),
        "working_set_bytes_max_sampled": max(s["working_set_bytes"] for s in samples),
        "private_bytes_max_sampled": max(s["private_bytes"] for s in samples),
        "sample_count": len(samples),
    }


# Values are individually formatted Windows GPU engine percentages, not
# whole-adapter utilization: multiple concurrent engines need not sum to 100.
PDH_MORE_DATA = 0x800007D2
PDH_FMT_DOUBLE = 0x00000200
PDH_FMT_NOCAP100 = 0x00008000


class PDH_VALUE(w.Structure):
    _fields_ = [("status", t.DWORD), ("value", w.c_double)]


class PDH_ITEM(w.Structure):
    _fields_ = [("name", t.LPWSTR), ("value", PDH_VALUE)]


def owned_gpu_sample(pid, rows):
    """Reject all other PIDs and invalid/non-finite or duplicate engine values."""
    engines, invalid, seen = [], 0, set()
    for name, status, value in rows:
        if not isinstance(name, str):
            continue
        match = re.fullmatch(r"pid_([0-9]+)_.+_engtype_(.+)", name, re.IGNORECASE)
        if not match or int(match.group(1)) != pid:
            continue
        key = name.casefold()
        if key in seen:
            # Duplicate identities cannot be resolved reliably; do not double
            # count or silently pick one. Mark this whole sample incomplete.
            invalid += 1
            engines = [e for e in engines if e["name"].casefold() != key]
            continue
        seen.add(key)
        if status not in (0, 1) or not math.isfinite(value) or not 0 <= value <= 100:
            invalid += 1
            continue
        engines.append({"name": name, "engine_type": match.group(2), "percent": value})
    return {"status": ("partial" if invalid else "ok") if engines else "unavailable",
            "engines": engines, "invalid_owned_instances": invalid,
            "max_engine_percent": max((e["percent"] for e in engines), default=None),
            "sum_3d_engine_percent": (sum(e["percent"] for e in engines if e["engine_type"].casefold() == "3d")
                                      if any(e["engine_type"].casefold() == "3d" for e in engines) else None)}


def gpu_sample_summary(samples):
    valid = [s for s in samples if s.get("status") == "ok"]
    busiest = [s["max_engine_percent"] for s in valid]
    three_d = [s["sum_3d_engine_percent"] for s in valid if s["sum_3d_engine_percent"] is not None]
    return {"status": ("ok" if len(valid) == len(samples) else "partial") if valid else "unavailable",
            "sample_count": len(samples), "valid_sample_count": len(valid),
            "max_engine_percent_mean": statistics.mean(busiest) if busiest else None,
            "max_engine_percent_median": statistics.median(busiest) if busiest else None,
            "max_engine_percent_peak": max(busiest, default=None),
            "sum_3d_engine_percent_mean": statistics.mean(three_d) if three_d else None,
            "sum_3d_engine_valid_sample_count": len(three_d)}


def idle_gpu_passes(summary, limit):
    return (summary["status"] == "ok"
            and summary["sample_count"] >= 4
            and summary["sum_3d_engine_valid_sample_count"] == summary["sample_count"]
            and summary["max_engine_percent_peak"] <= limit)


class GpuEngineCounter:
    """Single-query PDH sampler; no shell, process search or external state."""
    def __init__(self, pid):
        self.pid = pid
        self.query = t.HANDLE()
        self.counter = t.HANDLE()
        self.failure = None
        try:
            lib = w.WinDLL("pdh")
            def bind(api, args):
                fn = getattr(lib, api)
                fn.argtypes, fn.restype = args, t.DWORD
                return fn
            self.open_query = bind("PdhOpenQueryW", [t.LPCWSTR, w.c_size_t, w.POINTER(t.HANDLE)])
            self.add_counter = bind("PdhAddEnglishCounterW", [t.HANDLE, t.LPCWSTR, w.c_size_t, w.POINTER(t.HANDLE)])
            self.collect = bind("PdhCollectQueryData", [t.HANDLE])
            self.get_array = bind("PdhGetFormattedCounterArrayW", [t.HANDLE, t.DWORD, w.POINTER(t.DWORD), w.POINTER(t.DWORD), w.c_void_p])
            self.close_query = bind("PdhCloseQuery", [t.HANDLE])
            self._check(self.open_query(None, 0, w.byref(self.query)), "open query")
            # A provider may not support partial wildcard expansion. Use a
            # standard wildcard path and strictly filter returned engine names
            # before constructing any persistable records or summaries.
            self._check(self.add_counter(self.query, r"\GPU Engine(*)\Utilization Percentage", 0, w.byref(self.counter)), "add GPU counter")
            self._check(self.collect(self.query), "prime GPU counter")
        except Exception as exc:
            self.failure = str(exc)
            self.close()

    @staticmethod
    def _check(status, action):
        if status:
            raise RuntimeError(f"PDH {action}: 0x{status:08x}")

    def close(self):
        if self.query:
            self.close_query(self.query)
            self.query = t.HANDLE()

    def sample(self):
        if self.failure:
            return {"status": "unavailable", "reason": self.failure, "engines": []}
        try:
            self._check(self.collect(self.query), "collect")
            # Bounded retry accommodates engine instance count changes between
            # array sizing and retrieval; never allocate unbounded buffers.
            fmt = PDH_FMT_DOUBLE | PDH_FMT_NOCAP100
            size, count = t.DWORD(), t.DWORD()
            for _ in range(3):
                status = self.get_array(self.counter, fmt, w.byref(size), w.byref(count), None)
                if status != PDH_MORE_DATA:
                    self._check(status, "size GPU array")
                if not 0 < size.value <= 16 * 1024 * 1024:
                    raise RuntimeError("PDH GPU array size unavailable or exceeds bound")
                buf = w.create_string_buffer(size.value)
                status = self.get_array(self.counter, fmt, w.byref(size), w.byref(count), buf)
                if status == PDH_MORE_DATA:
                    continue
                self._check(status, "read GPU array")
                if count.value * w.sizeof(PDH_ITEM) > w.sizeof(buf):
                    raise RuntimeError("PDH GPU array count exceeds allocated data")
                items = w.cast(buf, w.POINTER(PDH_ITEM))
                return owned_gpu_sample(self.pid, ((items[i].name, items[i].value.status,
                                                   items[i].value.value) for i in range(count.value)))
            raise RuntimeError("PDH GPU array changed size repeatedly")
        except Exception as exc:
            return {"status": "unavailable", "reason": str(exc), "engines": []}


class STARTUPINFO(w.Structure):
    _fields_ = [("cb", t.DWORD), ("lpReserved", t.LPWSTR), ("lpDesktop", t.LPWSTR), ("lpTitle", t.LPWSTR),
                ("dwX", t.DWORD), ("dwY", t.DWORD), ("dwXSize", t.DWORD), ("dwYSize", t.DWORD),
                ("dwXCountChars", t.DWORD), ("dwYCountChars", t.DWORD), ("dwFillAttribute", t.DWORD),
                ("dwFlags", t.DWORD), ("wShowWindow", t.WORD), ("cbReserved2", t.WORD), ("lpReserved2", w.c_void_p),
                ("hStdInput", t.HANDLE), ("hStdOutput", t.HANDLE), ("hStdError", t.HANDLE)]


class PROCESSINFO(w.Structure):
    _fields_ = [("hProcess", t.HANDLE), ("hThread", t.HANDLE), ("dwProcessId", t.DWORD), ("dwThreadId", t.DWORD)]


class PROCESS_MEMORY_COUNTERS_EX(w.Structure):
    _fields_ = [("cb", t.DWORD), ("PageFaultCount", t.DWORD)] + [
        (field, w.c_size_t) for field in ("PeakWorkingSetSize", "WorkingSetSize", "QuotaPeakPagedPoolUsage",
            "QuotaPagedPoolUsage", "QuotaPeakNonPagedPoolUsage", "QuotaNonPagedPoolUsage",
            "PagefileUsage", "PeakPagefileUsage", "PrivateUsage")]


class Win32:
    def __init__(self):
        u = w.WinDLL("user32", use_last_error=True)
        k = w.WinDLL("kernel32", use_last_error=True)
        dwm = w.WinDLL("dwmapi", use_last_error=True)
        self.callback_t = w.WINFUNCTYPE(t.BOOL, t.HWND, t.LPARAM)

        def bind(name, lib, api, args, ret):
            fn = getattr(lib, api)
            fn.argtypes, fn.restype = args, ret
            setattr(self, name, fn)

        bind("create_desktop", u, "CreateDesktopW", [t.LPCWSTR, t.LPCWSTR, w.c_void_p, t.DWORD, t.DWORD, w.c_void_p], t.HANDLE)
        bind("close_desktop", u, "CloseDesktop", [t.HANDLE], t.BOOL)
        bind("open_input_desktop", u, "OpenInputDesktop", [t.DWORD, t.BOOL, t.DWORD], t.HANDLE)
        bind("user_object", u, "GetUserObjectInformationW", [t.HANDLE, w.c_int, w.c_void_p, t.DWORD, w.POINTER(t.DWORD)], t.BOOL)
        bind("set_dpi_context", u, "SetProcessDpiAwarenessContext", [t.HANDLE], t.BOOL)
        bind("enum_windows", u, "EnumDesktopWindows", [t.HANDLE, self.callback_t, t.LPARAM], t.BOOL)
        bind("getpid", u, "GetWindowThreadProcessId", [t.HWND, w.POINTER(t.DWORD)], t.DWORD)
        bind("title", u, "GetWindowTextW", [t.HWND, t.LPWSTR, w.c_int], w.c_int)
        bind("visible", u, "IsWindowVisible", [t.HWND], t.BOOL)
        bind("client_rect", u, "GetClientRect", [t.HWND, w.POINTER(t.RECT)], t.BOOL)
        bind("window_rect", u, "GetWindowRect", [t.HWND, w.POINTER(t.RECT)], t.BOOL)
        bind("getstyle", u, "GetWindowLongPtrW", [t.HWND, w.c_int], w.c_ssize_t)
        bind("foreground", u, "GetForegroundWindow", [], t.HWND)
        bind("post", u, "PostMessageW", [t.HWND, t.UINT, t.WPARAM, t.LPARAM], t.BOOL)
        bind("dpi", u, "GetDpiForWindow", [t.HWND], t.UINT)
        bind("set_window_pos", u, "SetWindowPos", [t.HWND, t.HWND, w.c_int, w.c_int, w.c_int, w.c_int, t.UINT], t.BOOL)
        bind("dwm_attr", dwm, "DwmGetWindowAttribute", [t.HWND, t.DWORD, w.c_void_p, t.DWORD], w.c_int32)
        bind("create_process", k, "CreateProcessW", [t.LPCWSTR, t.LPWSTR, w.c_void_p, w.c_void_p, t.BOOL, t.DWORD, w.c_void_p, t.LPCWSTR, w.POINTER(STARTUPINFO), w.POINTER(PROCESSINFO)], t.BOOL)
        bind("close_handle", k, "CloseHandle", [t.HANDLE], t.BOOL)
        bind("wait", k, "WaitForSingleObject", [t.HANDLE, t.DWORD], t.DWORD)
        bind("exitcode", k, "GetExitCodeProcess", [t.HANDLE, w.POINTER(t.DWORD)], t.BOOL)
        bind("terminate", k, "TerminateProcess", [t.HANDLE, t.UINT], t.BOOL)
        bind("process_times", k, "GetProcessTimes", [t.HANDLE] + [w.POINTER(t.FILETIME)] * 4, t.BOOL)
        bind("memory_info", k, "K32GetProcessMemoryInfo", [t.HANDLE, w.POINTER(PROCESS_MEMORY_COUNTERS_EX), t.DWORD], t.BOOL)

    @staticmethod
    def err(prefix):
        return OSError(w.get_last_error(), prefix)

    def input_name(self):
        handle = self.open_input_desktop(0, False, 0x0001)  # DESKTOP_READOBJECTS only
        if not handle:
            return None
        try:
            buf = w.create_unicode_buffer(256)
            needed = t.DWORD()
            if self.user_object(handle, 2, buf, w.sizeof(buf), w.byref(needed)):  # UOI_NAME
                return buf.value
            return None
        finally:
            self.close_desktop(handle)

    def process_done(self, process, timeout_ms=0):
        status = self.wait(process, timeout_ms)
        if status not in (WAIT_OBJECT_0, WAIT_TIMEOUT):
            raise self.err("waiting for owned preview process")
        return status == WAIT_OBJECT_0

    def owned_windows(self, desktop, pid):
        rows = []

        @self.callback_t
        def collect(hwnd, _):
            actual = t.DWORD()
            if not self.getpid(hwnd, w.byref(actual)) or actual.value != pid:
                return True
            r, o = t.RECT(), t.RECT()
            if not self.client_rect(hwnd, w.byref(r)) or not self.window_rect(hwnd, w.byref(o)):
                return True  # a destroyed window is not a valid resize target
            buf = w.create_unicode_buffer(256)
            self.title(hwnd, buf, len(buf))
            nc, cloaked = t.DWORD(), t.DWORD()
            nc_hr = self.dwm_attr(hwnd, 1, w.byref(nc), w.sizeof(nc))
            cloak_hr = self.dwm_attr(hwnd, 14, w.byref(cloaked), w.sizeof(cloaked))
            rows.append({"hwnd": int(hwnd), "title": buf.value, "visible": bool(self.visible(hwnd)),
                         "client": [r.left, r.top, r.right, r.bottom], "outer": [o.left, o.top, o.right, o.bottom],
                         "dpi": self.dpi(hwnd), "style": self.getstyle(hwnd, -16) & 0xffffffff,
                         "ex_style": self.getstyle(hwnd, -20) & 0xffffffff,
                         "nc_rendering_enabled": nc.value if nc_hr == 0 else None,
                         "cloaked": cloaked.value if cloak_hr == 0 else None})
            return True

        w.set_last_error(0)
        if not self.enum_windows(desktop, collect, 0) and w.get_last_error() != 0:
            raise self.err("enumerating private desktop")
        return rows

    def owned_main(self, desktop, pi, hwnd):
        if self.process_done(pi.hProcess):
            raise RuntimeError("owned preview process exited")
        row = next((r for r in self.owned_windows(desktop, pi.dwProcessId) if r["hwnd"] == hwnd and r["visible"]), None)
        if row is None:
            raise RuntimeError("owned preview HWND no longer visible on private desktop")
        return row

    def resize_client(self, desktop, pi, hwnd, target):
        """Request only the owned HWND; verify observed client geometry afterwards."""
        attempts = []
        row = self.owned_main(desktop, pi, hwnd)
        for _ in range(2):
            if dimensions(row["client"]) == list(target):
                break
            width, height = requested_outer(row, target)
            # Never call activation/switch APIs; HWND insertion order is ignored.
            result = bool(self.set_window_pos(hwnd, None, 0, 0, width, height, RESIZE_FLAGS))
            attempts.append({"outer_requested": [width, height], "queued": result,
                             "win32_error": None if result else w.get_last_error()})
            if not result:
                break
            deadline = time.monotonic() + 2.0
            last = None
            stable = 0
            while time.monotonic() < deadline:
                time.sleep(0.1)
                row = self.owned_main(desktop, pi, hwnd)
                current = dimensions(row["client"])
                stable = stable + 1 if current == last else 0
                last = current
                if current == list(target) and stable >= 2:
                    break
        return {"attempts": attempts, "requested_exact": dimensions(row["client"]) == list(target), "window": row}

    def sample(self, process):
        created, exited, kernel, user = [t.FILETIME() for _ in range(4)]
        if not self.process_times(process, *(w.byref(v) for v in (created, exited, kernel, user))):
            raise self.err("reading owned preview CPU time")
        mem = PROCESS_MEMORY_COUNTERS_EX()
        mem.cb = w.sizeof(mem)
        if not self.memory_info(process, w.byref(mem), mem.cb):
            raise self.err("reading owned preview working set")
        def ticks(ft):
            return (ft.dwHighDateTime << 32) | ft.dwLowDateTime
        return {"cpu_ms": (ticks(kernel) + ticks(user)) / 10_000,
                "working_set_bytes": mem.WorkingSetSize, "private_bytes": mem.PrivateUsage}


LIMITATIONS = ["Private desktop is not the active input desktop and is not a foreground presentation benchmark.",
               "CPU and memory are sampled only from the owned preview process; child processes, GPU counters and FPS are not measured.",
               "Renderer may be throttled when not presented. Actual geometry is recorded; DPI context and OS window constraints can alter the requested client size.",
               "No user input or visual inspection is performed; use fixture tests and owner acceptance for UI correctness."]


def run(args):
    if os.name != "nt":
        raise RuntimeError("native private preview requires Windows")
    import msvcrt
    exe, out, sha256 = checked_paths(args)
    out.mkdir(parents=True, exist_ok=False)
    data = out / "data"
    data.mkdir()
    initial = {"version": 2, "settings": {"api_enabled": False, "startup_device": None, "voice_input": None,
        "minimize_to_tray": False, "onboarding_done": True, "pairing_experienced": True, "pairing_tutorial_done": True}}
    (data / "store.json").write_text(json.dumps(initial), encoding="utf-8")
    env = {k: v for k, v in os.environ.items() if not k.upper().startswith(("DEWPOINT_", "DABAI_", "WGPU_", "RUNE_"))}
    env.update(DEWPOINT_DATA_DIR=str(data), DEWPOINT_AI_DIR=str(data / "ai"), DEWPOINT_NO_VOICE="1",
               DEWPOINT_NO_API="1", DEWPOINT_NO_TRAY="1")
    environment = w.create_unicode_buffer("".join(f"{k}={v}\0" for k, v in sorted(env.items(), key=lambda entry: entry[0].upper())) + "\0")
    win = Win32()
    dpi_context_set = bool(win.set_dpi_context(w.c_void_p(-4)))  # process-only PMv2 awareness
    fg = win.foreground()
    input_before = win.input_name()
    deskname = "DewpointPrivateSmoke_" + uuid.uuid4().hex
    receipt = {"exe": str(exe), "sha256": sha256, "private_desktop": deskname, "data_path": str(data),
               "launch_flags": ["--preview"], "dpi_context_set": dpi_context_set, "input_desktop_before": input_before,
               "foreground_known": bool(fg), "foreground_unchanged": False, "native_main": None,
               "graceful_close": False, "forced_cleanup": False, "cleanup_confirmed": False, "measurements": [],
               "synthetic_initial": initial, "limitations": LIMITATIONS.copy()}
    if args.gpu_counters:
        receipt["gpu_counters_requested"] = True
        if args.max_idle_gpu_percent is not None:
            receipt["max_idle_gpu_percent"] = args.max_idle_gpu_percent
        receipt["limitations"][1] = ("CPU, memory and GPU Engine counters are scoped to the owned preview PID only; "
                                    "child processes, GPU memory and FPS are not measured. GPU data can be unavailable.")
        receipt["limitations"].append("Max engine percentage means busiest single sampled GPU engine, not total GPU utilization. Summed 3D engines may exceed 100%.")
    desktop = None
    pi = PROCESSINFO()
    try:
        desktop = win.create_desktop(deskname, None, None, 0, 0x01ff, None)
        if not desktop:
            raise win.err("create private non-input desktop")
        if win.input_name() == deskname:
            raise RuntimeError("unexpected private desktop is the input desktop; refusing launch")
        with (out / "stdout.log").open("wb") as so, (out / "stderr.log").open("wb") as se, open("NUL", "rb") as si:
            handles = [msvcrt.get_osfhandle(f.fileno()) for f in (si, so, se)]
            saved = [os.get_handle_inheritable(h) for h in handles]
            try:
                for handle in handles:
                    os.set_handle_inheritable(handle, True)
                siw = STARTUPINFO()
                siw.cb = w.sizeof(siw)
                siw.lpDesktop = "WinSta0\\" + deskname
                siw.dwFlags = 0x100  # STARTF_USESTDHANDLES
                siw.hStdInput, siw.hStdOutput, siw.hStdError = handles
                cmd = w.create_unicode_buffer(f'"{exe}" --preview')
                if not win.create_process(str(exe), cmd, None, None, True, 0x400 | 0x08000000,
                                          environment, str(exe.parent), w.byref(siw), w.byref(pi)):
                    raise win.err("start exact preview on private desktop")
            finally:
                for handle, inheritable in zip(handles, saved):
                    os.set_handle_inheritable(handle, inheritable)
        receipt["pid"] = pi.dwProcessId
        deadline = time.monotonic() + 20
        while time.monotonic() < deadline and not win.process_done(pi.hProcess):
            mains = [r for r in win.owned_windows(desktop, pi.dwProcessId)
                     if r["visible"] and "Dewpoint" in r["title"] and dimensions(r["client"])[0] >= 640
                     and dimensions(r["client"])[1] >= 480]
            if len(mains) == 1:
                receipt["native_main"] = mains[0]
                break
            time.sleep(0.2)
        if not receipt["native_main"]:
            raise RuntimeError("unique native Dewpoint window was not observed before startup deadline")
        hwnd = receipt["native_main"]["hwnd"]
        time.sleep(0.75)
        for target in args.size or [None]:
            resize = win.resize_client(desktop, pi, hwnd, target) if target else {
                "attempts": [], "requested_exact": None, "window": win.owned_main(desktop, pi, hwnd)}
            # Keep launch/resize settling out of idle process samples.
            time.sleep(0.5)
            before = win.owned_main(desktop, pi, hwnd)
            started = time.monotonic()
            samples, gpu_samples = [], []
            period = args.sample_interval_ms / 1000
            gpu = GpuEngineCounter(pi.dwProcessId) if args.gpu_counters else None
            next_gpu = 1.0
            try:
                while True:
                    observed = win.owned_main(desktop, pi, hwnd)
                    elapsed = time.monotonic() - started
                    # PDH rate counters must be primed first and need a
                    # nonzero interval; do not measure during resize/settle.
                    if gpu is not None and elapsed >= next_gpu:
                        gpu_sample = gpu.sample()
                        gpu_sample["t_s"] = time.monotonic() - started
                        gpu_samples.append(gpu_sample)
                        next_gpu = gpu_sample["t_s"] + 1.0
                    sample = win.sample(pi.hProcess)
                    elapsed = time.monotonic() - started
                    sample["t_s"] = elapsed
                    sample["client_size"] = dimensions(observed["client"])
                    samples.append(sample)
                    if elapsed >= args.sample_seconds:
                        break
                    time.sleep(min(period, args.sample_seconds - elapsed))
            finally:
                if gpu is not None:
                    gpu.close()
            after = win.owned_main(desktop, pi, hwnd)
            initial_size = dimensions(before["client"])
            observed_sizes = [sample["client_size"] for sample in samples] + [dimensions(after["client"])]
            stable = all(size == initial_size for size in observed_sizes)
            exact = None if target is None else stable and initial_size == list(target)
            measurement = {"requested_client": list(target) if target else None, "resize": resize,
                           "before": before, "after": after, "geometry_stable": stable, "requested_exact_during_sample": exact,
                           "samples": samples, "summary": sample_summary(samples, samples[-1]["t_s"] - samples[0]["t_s"], os.cpu_count() or 1)}
            if args.gpu_counters:
                measurement["gpu_samples"] = gpu_samples
                measurement["gpu_summary"] = gpu_sample_summary(gpu_samples)
                if args.max_idle_gpu_percent is not None:
                    measurement["idle_gpu_pass"] = idle_gpu_passes(measurement["gpu_summary"], args.max_idle_gpu_percent)
            receipt["measurements"].append(measurement)
        receipt["owned_windows_before_close"] = win.owned_windows(desktop, pi.dwProcessId)
        win.owned_main(desktop, pi, hwnd)  # check owner/desktop immediately before WM_CLOSE
        if win.post(hwnd, 0x0010, 0, 0):
            receipt["graceful_close"] = win.process_done(pi.hProcess, 8000)
    except Exception as exc:
        receipt["error"] = f"{type(exc).__name__}: {exc}"
    finally:
        # Never search for or stop a matching external process. The handles are
        # exactly the ones returned by this invocation's CreateProcessW.
        if pi.hProcess:
            try:
                if not win.process_done(pi.hProcess):
                    receipt["forced_cleanup"] = True
                    if not win.terminate(pi.hProcess, 90):
                        raise win.err("terminate own preview after timeout")
                receipt["cleanup_confirmed"] = win.process_done(pi.hProcess, 3000)
                code = t.DWORD()
                if receipt["cleanup_confirmed"] and win.exitcode(pi.hProcess, w.byref(code)):
                    receipt["exit_code"] = code.value
            except Exception as exc:
                receipt["cleanup_error"] = f"{type(exc).__name__}: {exc}"
            finally:
                if pi.hThread:
                    win.close_handle(pi.hThread)
                win.close_handle(pi.hProcess)
        if desktop:
            receipt["desktop_closed"] = bool(win.close_desktop(desktop))
        input_after = win.input_name()
        receipt["input_desktop_after"] = input_after
        receipt["input_desktop_unchanged"] = (input_before == input_after if input_before and input_after else None)
        foreground_after = win.foreground()
        receipt["foreground_unchanged"] = (fg == foreground_after if fg and foreground_after else None)
        receipt["final_store_files"] = sorted(p.name for p in data.iterdir())
        receipt["smoke_pass"] = bool(receipt["native_main"] and receipt["graceful_close"] and receipt["cleanup_confirmed"]
                                     and receipt.get("exit_code") == 0 and receipt["foreground_unchanged"]
                                     and receipt["input_desktop_unchanged"] is not False and receipt.get("desktop_closed"))
        receipt["measurement_complete"] = (len(receipt["measurements"]) == max(1, len(args.size)) and all(
            m["geometry_stable"] and m["requested_exact_during_sample"] is not False for m in receipt["measurements"]))
        receipt["pass"] = bool(receipt["smoke_pass"] and receipt["measurement_complete"] and "error" not in receipt
                               and all(m.get("idle_gpu_pass", True) for m in receipt["measurements"]))
        (out / "receipt.json").write_text(json.dumps(receipt, indent=2), encoding="utf-8")
    print(json.dumps(receipt, indent=2))
    return 0 if receipt["pass"] else 1


if __name__ == "__main__":
    raise SystemExit(run(parse_args()))
