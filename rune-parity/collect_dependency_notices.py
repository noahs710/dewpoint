"""Collect exact Windows dependency notices from local Cargo metadata; no downloads."""
import argparse
import json
from pathlib import Path
import shutil

parser = argparse.ArgumentParser()
parser.add_argument("metadata", type=Path)
parser.add_argument("project", type=Path)
parser.add_argument("output", type=Path)
args = parser.parse_args()
project = args.project.resolve()
output = args.output.resolve()
if output.exists():
    raise SystemExit("Refusing to overwrite a notice directory")
meta = json.loads(args.metadata.read_text(encoding="utf-8-sig"))
output.mkdir(parents=True)
prefixes = ("LICENSE", "LICENCE", "COPYING", "COPYRIGHT", "NOTICE", "UNLICENSE", "OFL")
index = []
for p in sorted(meta["packages"], key=lambda item: (item["name"], item["version"])):
    name, version = p["name"], p["version"]
    root = Path(p["manifest_path"]).resolve().parent
    dest = output / f"{name}-{version}"
    dest.mkdir()
    files = [f for f in root.iterdir() if f.is_file() and f.name.upper().startswith(prefixes)]
    if p.get("license_file"):
        f = root / p["license_file"]
        if f.is_file() and f not in files:
            files.append(f)
    if not p.get("source"):
        if root.is_relative_to(project / "rune-preview" / "sdk"):
            f = project / "rune-preview" / "sdk" / "LICENSE"
        elif root.is_relative_to(project):
            f = project / "LICENSE"
        else:
            raise SystemExit(f"Unexpected local dependency: {name}")
        if f not in files:
            files.append(f)
    if not files:
        raise SystemExit(f"No local notice: {name} {version}")
    for i, f in enumerate(sorted(files)):
        target = dest / f.name
        if target.exists():
            target = dest / f"{i}-{f.name}"
        shutil.copyfile(f, target)
    index.append({"name": name, "version": version, "declared_license": p.get("license") or "Dewpoint project license included", "notice_files": sorted(x.name for x in dest.iterdir())})
sdk = project / "rune-preview" / "sdk"
sdkdest = output / "Rune-embedded-assets"
sdkdest.mkdir()
shutil.copyfile(sdk / "THIRD_PARTY_NOTICES.md", sdkdest / "THIRD_PARTY_NOTICES.md")
for r in (sdk/"crates"/"rune"/"assets", sdk/"crates"/"rune-text"/"assets"):
    if r.exists():
        for f in r.rglob("*"):
            if f.is_file() and (f.name.upper().startswith(prefixes) or "LICENSE" in f.name.upper()):
                path = sdkdest / r.parent.name / f.relative_to(r)
                path.parent.mkdir(parents=True, exist_ok=True)
                shutil.copyfile(f, path)
fonts = output / "Dewpoint-fonts"
fonts.mkdir()
inter = (sdk / "crates" / "rune" / "assets" / "Inter-LICENSE.txt").read_text(encoding="utf-8-sig")
(fonts / "Inter-OFL.txt").write_text(inter, encoding="utf-8")
for name, copyright in [
    ("JetBrainsMono", "Copyright 2020 The JetBrains Mono Project Authors (https://github.com/JetBrains/JetBrainsMono)"),
    ("SpaceGrotesk", "Copyright 2020 The Space Grotesk Project Authors (https://github.com/floriankarsten/space-grotesk)"),
]:
    (fonts / (name + "-OFL.txt")).write_text(copyright + "\n\n" + inter.split("\n", 1)[1].lstrip("\n"), encoding="utf-8")
for f in (project/"rune-preview"/"assets"/"phosphor").glob("LICENSE*"):
    shutil.copyfile(f, fonts/("Phosphor-"+f.name))
shutil.copyfile(project / "rune-preview/native/LICENSE-whisper.cpp", output / "whisper.cpp-LICENSE.txt")
(output / "index.json").write_text(json.dumps({"platform": "x86_64-pc-windows-msvc", "packages": index},indent=2),encoding="utf-8")
print(f"{len(index)} dependency notice groups; {sum(1 for f in output.rglob('*') if f.is_file())} files")
