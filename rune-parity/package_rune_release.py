"""Package a verified production Dewpoint release without installation or reading user data."""
import argparse, hashlib, json, pathlib, re, shutil, struct, zipfile
P = pathlib.Path
parser=argparse.ArgumentParser()
parser.add_argument("--exe", type=P, required=True)
parser.add_argument("--sha256", required=True)
parser.add_argument("--notices", type=P, required=True)
parser.add_argument("--readme", type=P, required=True)
parser.add_argument("--out", type=P, required=True)
args=parser.parse_args()
def sha(data): return hashlib.sha256(data).hexdigest().upper()
exe = args.exe.read_bytes()
digest = sha(exe)
if digest != args.sha256.upper():
    raise SystemExit("Executable hash mismatch")
if exe[:2]!=b"MZ": raise SystemExit("Not a Windows PE")
pe=struct.unpack_from("<I",exe,0x3c)[0]
if exe[pe:pe+4]!=b"PE\0\0" or struct.unpack_from("<H",exe,pe+4)[0]!=0x8664:
    raise SystemExit("Not an x64 PE")
if struct.unpack_from("<H",exe,pe+24)[0]!=0x20b: raise SystemExit("Not PE32+")
subsystem=struct.unpack_from("<H",exe,pe+24+68)[0]
if subsystem!=2: raise SystemExit("Expected Windows GUI release subsystem")
out = args.out
if out.exists(): raise SystemExit("Refusing to overwrite existing ZIP")
notices=args.notices.resolve()
index=json.loads((notices/"index.json").read_text(encoding="utf-8"))
if len(index["packages"])<100: raise SystemExit("Dependency notices unexpectedly incomplete")
for p in index["packages"]:
    dest = notices/f"{p['name']}-{p['version']}"
    for name in p["notice_files"]:
        if not (dest/name).is_file(): raise SystemExit(f"Missing notice {dest/name}")
root = "Dewpoint/"
program = "dewpoint.exe"
readme=args.readme.read_text(encoding="utf-8-sig")
if "@VERIFIED@" in readme or not readme.strip():
    raise SystemExit("Release README requires completed verification evidence")
# The production ZIP retains explicit device-free and simulated test routes.
launchers={
    "Dewpoint.cmd": " --live",
    "Device-Free-Preview.cmd": " --preview",
    "Simulator.cmd": " --simulator-memory",
}
isolated_name="Dewpoint-Isolated-Data.cmd"
isolated_store="Dewpoint-Rune-Release-Test"

def launcher(flag, data_dir=None):
    isolated = (f'set "DEWPOINT_DATA_DIR=%LOCALAPPDATA%\\{data_dir}"\r\n'
                'set "DEWPOINT_AI_DIR=%DEWPOINT_DATA_DIR%\\ai"\r\n') if data_dir else ""
    return f'@echo off\r\ncd /d "%~dp0"\r\n{isolated}start "" "%~dp0{program}"{flag}\r\n'

def carta_launcher():
    return "\r\n".join([
        "@echo off",
        "setlocal DisableDelayedExpansion",
        'cd /d "%~dp0"',
        r'set "DEWPOINT_DATA_DIR=%LOCALAPPDATA%\Dewpoint-CARTA-Test"',
        r'set "DEWPOINT_AI_DIR=%DEWPOINT_DATA_DIR%\ai"',
        'set "DEWPOINT_SHOW_ALL_BLE=1"',
        r'set "DEWPOINT_CARTA_LOG=%DEWPOINT_DATA_DIR%\CARTA-report.txt"',
        r'if not exist "%DEWPOINT_DATA_DIR%\." mkdir "%DEWPOINT_DATA_DIR%"',
        '>>"%DEWPOINT_CARTA_LOG%" echo Dewpoint CARTA monitor report - run started %DATE% %TIME%',
        'if errorlevel 1 (',
        '  echo Could not open the CARTA report in local app data. Check that the folder is writable.',
        '  pause',
        '  exit /b 1',
        ')',
        'echo CARTA report: "%DEWPOINT_CARTA_LOG%"',
        f'start "" "%~dp0{program}" --live',
        "",
    ])

with zipfile.ZipFile(out,"x",compression=zipfile.ZIP_DEFLATED,compresslevel=4) as z:
    z.writestr(root+program,exe)
    z.writestr(root+"README.txt",readme)
    z.writestr(root+"SHA256.txt",digest+"  "+program+"\r\n")
    for name,flag in launchers.items():
        z.writestr(root+name,launcher(flag))
    z.writestr(root+isolated_name,launcher(" --live",isolated_store))
    z.writestr(root+"CARTA Test.cmd",carta_launcher())
    for p in sorted(notices.rglob("*")):
        if p.is_file():
            z.write(p,root+"Licenses/"+p.relative_to(notices).as_posix())
with zipfile.ZipFile(out,"r") as z:
    if z.read(root+"CARTA Test.cmd").decode("ascii") != carta_launcher():
        raise SystemExit("CARTA launcher verification failure")
    names = z.namelist()
    entries = len(names)
    verified_exe = hashlib.sha256()
    verified_launchers = {}
    launcher_paths = {root+n for n in (*launchers, isolated_name)}
    try:
        for info in z.infolist():
            with z.open(info) as src:
                chunks = []
                while chunk := src.read(1 << 20):
                    if info.filename == root+program:
                        verified_exe.update(chunk)
                    elif info.filename in launcher_paths:
                        chunks.append(chunk)
            if info.filename in launcher_paths:
                verified_launchers[info.filename] = b"".join(chunks)
    except zipfile.BadZipFile:
        raise SystemExit("ZIP CRC failure")
    if len(names)!=len(set(names)): raise SystemExit("Duplicate ZIP entry")
    if verified_exe.hexdigest().upper()!=digest: raise SystemExit("ZIP executable hash mismatch")
    for name, flag in launchers.items():
        if verified_launchers[root+name].decode("ascii") != launcher(flag): raise SystemExit("Launch route verification failure")
    if verified_launchers[root+isolated_name].decode("ascii") != launcher(" --live",isolated_store): raise SystemExit("Isolated launch route verification failure")
with out.open("rb") as zf:
    zip_digest = hashlib.file_digest(zf,"sha256").hexdigest().upper()
receipt={"exe_sha256":digest,"zip_sha256":zip_digest,"zip_bytes":out.stat().st_size,"dependency_groups":len(index["packages"]),"zip_entries":entries,"pe_machine":"AMD64","pe_subsystem":"GUI","zip_verified":True,"package_mode":"release","program":root+program,"live_launcher":root+"Dewpoint.cmd","launchers_verified":True}
print(json.dumps(receipt,indent=2))
