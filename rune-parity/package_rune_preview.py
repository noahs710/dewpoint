"""Package a frozen Dewpoint Rune candidate without installation or reading user data."""
import argparse, hashlib, json, pathlib, re, shutil, struct, zipfile
P = pathlib.Path
parser=argparse.ArgumentParser()
parser.add_argument("--exe", type=P, required=True)
parser.add_argument("--sha256", required=True)
parser.add_argument("--notices", type=P, required=True)
parser.add_argument("--readme", type=P, required=True)
parser.add_argument("--out", type=P, required=True)
parser.add_argument("--release", action="store_true", help="Package normal live-first Dewpoint release rather than legacy preview")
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
root = "Dewpoint/" if args.release else "Dewpoint-Rune-Preview/"
program = "dewpoint.exe" if args.release else "dewpoint-rune-preview.exe"
readme=args.readme.read_text(encoding="utf-8-sig")
if args.release:
    if "@VERIFIED@" in readme or not readme.strip():
        raise SystemExit("Release README requires completed verification evidence")
    # Explicit flags stay correct if the standalone executable's default later changes.
    launchers={
        "Dewpoint.cmd": " --live",
        "Device-Free-Preview.cmd": " --preview",
        "Simulator.cmd": " --simulator-memory",
    }
    isolated_name="Dewpoint-Isolated-Data.cmd"
    isolated_store="Dewpoint-Rune-Release-Test"
else:
    launchers={
        "Preview.cmd": "",
        "Simulator.cmd":" --simulator-memory",
        "Experimental-Live-Existing-Data.cmd":" --live",
        "Native-Transparency-Preview.cmd":" --native-alpha-preview",
    }
    isolated_name="Experimental-Live-Isolated.cmd"
    isolated_store="Dewpoint-Rune-Preview"

def launcher(flag, data_dir=None):
    isolated = f'set "DEWPOINT_DATA_DIR=%LOCALAPPDATA%\\{data_dir}"\r\n' if data_dir else ""
    return f'@echo off\r\ncd /d "%~dp0"\r\n{isolated}start "" "%~dp0{program}"{flag}\r\n'

def carta_launcher():
    return "\r\n".join([
        "@echo off",
        "setlocal DisableDelayedExpansion",
        'cd /d "%~dp0"',
        r'set "DEWPOINT_DATA_DIR=%LOCALAPPDATA%\Dewpoint-CARTA-Test"',
        'set "DEWPOINT_SHOW_ALL_BLE=1"',
        'set "DEWPOINT_CARTA_LOG=%~dp0CARTA-report.txt"',
        '>>"%DEWPOINT_CARTA_LOG%" echo Dewpoint CARTA monitor report - run started %DATE% %TIME%',
        'if errorlevel 1 (',
        '  echo Extract the full folder to a writable location and try again.',
        '  pause',
        '  exit /b 1',
        ')',
        f'start "" "%~dp0{program}" --live',
        "",
    ])

with zipfile.ZipFile(out,"x",compression=zipfile.ZIP_DEFLATED,compresslevel=6) as z:
    z.writestr(root+program,exe)
    z.writestr(root+"README.txt",readme)
    z.writestr(root+"SHA256.txt",digest+"  "+program+"\r\n")
    for name,flag in launchers.items():
        z.writestr(root+name,launcher(flag))
    z.writestr(root+isolated_name,launcher(" --live",isolated_store))
    if args.release:
        z.writestr(root+"CARTA Test.cmd",carta_launcher())
    for p in sorted(notices.rglob("*")):
        if p.is_file():
            z.write(p,root+"Licenses/"+p.relative_to(notices).as_posix())
with zipfile.ZipFile(out,"r") as z:
    if args.release and z.read(root+"CARTA Test.cmd").decode("ascii") != carta_launcher():
        raise SystemExit("CARTA launcher verification failure")
    if z.testzip() is not None: raise SystemExit("ZIP CRC failure")
    if len(z.namelist())!=len(set(z.namelist())): raise SystemExit("Duplicate ZIP entry")
    if sha(z.read(root+program))!=digest: raise SystemExit("ZIP executable hash mismatch")
    for name, flag in launchers.items():
        if z.read(root+name).decode("ascii") != launcher(flag): raise SystemExit("Launch route verification failure")
    if z.read(root+isolated_name).decode("ascii") != launcher(" --live",isolated_store): raise SystemExit("Isolated launch route verification failure")
receipt={"exe_sha256":digest,"zip_sha256":sha(out.read_bytes()),"zip_bytes":out.stat().st_size,"dependency_groups":len(index["packages"]),"zip_entries":len(z.namelist()),"pe_machine":"AMD64","pe_subsystem":"GUI","zip_verified":True,"package_mode":"release" if args.release else "preview","program":root+program,"live_launcher":root+("Dewpoint.cmd" if args.release else "Experimental-Live-Existing-Data.cmd"),"launchers_verified":True}
print(json.dumps(receipt,indent=2))
