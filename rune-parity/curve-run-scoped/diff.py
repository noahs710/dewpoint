from pathlib import Path
import difflib
p=Path(__file__).parent
old=(p/'base-engine.rs').read_text(encoding='utf-8').splitlines(keepends=True)
new=(p/'engine.rs').read_text(encoding='utf-8').splitlines(keepends=True)
path='crates/dewpoint-core/src/engine.rs'
patch=''.join(difflib.unified_diff(old,new,fromfile='a/'+path,tofile='b/'+path))
(p/'curve-run-scoped.patch').write_bytes(patch.encode())
