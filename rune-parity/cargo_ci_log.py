"""Run Cargo with complete diagnostics captured; compact ONLY vendored Rune compiler warnings."""
import argparse
from collections import Counter
import json
from pathlib import Path
import subprocess
import sys
from urllib.parse import urlsplit
from urllib.request import url2pathname


def vendor_package(package_id, vendor_root):
    if not isinstance(package_id, str) or not package_id.startswith('path+file:'):
        return None
    parts = urlsplit(package_id[5:])
    if parts.scheme != 'file' or parts.netloc not in ('', 'localhost'):
        return None
    try:
        source = Path(url2pathname(parts.path)).resolve()
        if source == vendor_root or not source.is_relative_to(vendor_root):
            return None
        return source.name
    except (OSError, ValueError):
        return None


def compact_line(line, vendor_root, counts):
    """Return visible console output; every original line is separately archived."""
    try:
        value = json.loads(line)
    except (json.JSONDecodeError, UnicodeError):
        return line
    if not isinstance(value, dict):
        return line
    reason = value.get('reason')
    if reason == 'compiler-message':
        msg = value.get('message')
        if not isinstance(msg, dict):
            return line
        name = vendor_package(value.get('package_id'), vendor_root)
        if msg.get('level') == 'warning' and name:
            code = msg.get('code')
            label = code.get('code', 'unknown') if isinstance(code, dict) else 'unknown'
            counts[(name, label)] += 1
            return ''
        rendered = msg.get('rendered')
        return rendered if isinstance(rendered, str) and rendered else line
    if reason in ('compiler-artifact', 'build-script-executed'):
        return ''  # verbose JSON metadata, never compiler diagnostics
    if reason == 'build-finished':
        return '' if value.get('success') is True else line
    return line  # unknown future messages fail open


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('--log', required=True, type=Path)
    parser.add_argument('--vendor-root', default='rune-preview/sdk', type=Path)
    parser.add_argument('cargo_args', nargs=argparse.REMAINDER)
    args = parser.parse_args()
    cargo_args = args.cargo_args
    if cargo_args[:1] == ['--']:
        cargo_args = cargo_args[1:]
    if not cargo_args or cargo_args[0] not in ('test', 'build', 'check') or '--locked' not in cargo_args:
        parser.error('expected locked cargo test/build/check invocation')
    if any(a.startswith('--message-format') for a in cargo_args):
        parser.error('wrapper owns message format')
    vendor_root = args.vendor_root.resolve(strict=True)
    if not vendor_root.is_dir():
        parser.error('vendor root must be a directory')
    args.log.parent.mkdir(parents=True, exist_ok=True)
    counts = Counter()
    command = ['cargo', cargo_args[0], '--message-format=json', *cargo_args[1:]]
    print('Cargo:', ' '.join(command), flush=True)
    with args.log.open('wb') as log:
        proc = subprocess.Popen(command, stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
        assert proc.stdout is not None
        for data in proc.stdout:
            log.write(data)
            line = data.decode('utf-8', 'replace')
            visible = compact_line(line, vendor_root, counts)
            if visible:
                print(visible, end='' if visible.endswith('\n') else '\n', flush=True)
        code = proc.wait()
    print(f'Vendored Rune compiler warnings: {sum(counts.values())} compacted (not fixed); full diagnostic stream: {args.log}', flush=True)
    for (crate, lint), n in sorted(counts.items()):
        print(f'  {crate}: {lint}: {n}', flush=True)
    return code

if __name__ == '__main__':
    sys.exit(main())

