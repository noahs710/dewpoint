"""Conservative byte budget for CI Cargo cache admission. Read-only, never deletes files."""
import argparse
import os
from pathlib import Path

GIB = 1024 ** 3


def byte_size(roots):
    total = 0
    def inaccessible(error):
        raise error
    for root in roots:
        if not root.exists():
            continue
        for directory, _, files in os.walk(root, onerror=inaccessible, followlinks=False):
            for name in files:
                total += (Path(directory) / name).stat().st_size
    return total


def admit(roots, budget):
    try:
        total = byte_size(roots)
    except OSError as error:
        print(f'Unable to measure complete cache footprint: {error}; skip cache save.')
        return None, False
    return total, 0 < total <= budget


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('--report-only', action='store_true')
    args = parser.parse_args()
    target = Path('target')  # exact workflow CARGO_TARGET_DIR; aligns with restore/save paths
    cargo = Path.home() / '.cargo'  # matches workflow's ~/.cargo paths
    profile = lambda name: [target / name / part for part in ('.fingerprint', 'deps', 'build')]
    groups = {
        'release': ([cargo / 'registry/index', cargo / 'registry/cache', cargo / 'git/db', *profile('release')], 3 * GIB),
        'debug': (profile('debug'), 5 * GIB),
    }
    results = []
    for name, (paths, budget) in groups.items():
        total, allowed = admit(paths, budget)
        size = 'unknown' if total is None else f'{total/GIB:.2f} GiB ({total:,} bytes)'
        print(f'{name} cache footprint: {size}; cap {budget/GIB:.0f} GiB; '+('eligible' if allowed else 'not eligible'))
        results.append(f'{name}={str(allowed).lower()}\n')
    if not args.report_only and os.environ.get('GITHUB_OUTPUT'):
        try:
            with Path(os.environ['GITHUB_OUTPUT']).open('a', encoding='utf-8') as output:
                output.writelines(results)
        except OSError as error:
            print(f'Unable to write cache admission output: {error}; skip cache save.')

if __name__ == '__main__': main()
