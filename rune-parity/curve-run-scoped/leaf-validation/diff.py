from pathlib import Path
import difflib
p=Path(__file__).parent
for combined in (False,True):
    chunks=[]
    for f in ('engine','codec','device'):
        base=(p.parent/'base-engine.rs') if combined and f=='engine' else (p/f'base-{f}.rs')
        old=base.read_text(encoding='utf-8').splitlines(keepends=True)
        new=(p/f'{f}.rs').read_text(encoding='utf-8').splitlines(keepends=True)
        path=f'crates/dewpoint-core/src/{f}.rs'
        chunks.extend(difflib.unified_diff(old,new,fromfile='a/'+path,tofile='b/'+path))
    (p/('combined-curve-run-scope.patch' if combined else 'leaf-validation.patch')).write_bytes(''.join(chunks).encode())
