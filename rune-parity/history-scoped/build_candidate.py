from pathlib import Path
import difflib, hashlib
root=Path('rune-parity/history-scoped')
base=Path('rune-preview/core_control_scope_candidate/engine.rs')
expected='e76fe15fc4fd530ecf911962e8aaddef63bc6858684c04c6846728292786f642'
assert hashlib.sha256(base.read_bytes()).hexdigest()==expected
old=base.read_text(encoding='utf-8')
source=old
def insert(before,txt):
    global source
    assert source.count(before)==1,before
    content=(root/txt).read_text(encoding='utf-8-sig')
    source=source.replace(before,content+'\n'+before)
types=(root/'types.txt').read_text(encoding='utf-8-sig')
types=types[:types.index('enum ScopedAdmission {')]
assert source.count('enum ScopedAdmission {')==1
source=source.replace('enum ScopedAdmission {',types+'enum ScopedAdmission {')
source=source.replace('    Control(PhysicalControlScope),','    Control(PhysicalControlScope),\n    History(HistoryScope),')
insert('    pub fn snapshot(&self) -> Arc<Snapshot> {','engine_methods.txt')
assert source.count('                                None => self.handle_op(cmd.op).await,')==1
source=source.replace('                                None => self.handle_op(cmd.op).await,','                                Some(ScopedAdmission::History(scope)) => self.handle_history_scoped(scope, cmd.op),\n                                None => self.handle_op(cmd.op).await,')
insert('    async fn handle_op(&mut self, op: Op) -> Result<(), CoreError> {','host_methods.txt')
source+='\n'+(root/'tests.txt').read_text(encoding='utf-8-sig')
(root/'engine.rs').write_text(source,encoding='utf-8',newline='\n')
(root/'history-scoped.patch').write_text(''.join(difflib.unified_diff(old.splitlines(keepends=True),source.splitlines(keepends=True),fromfile='a/crates/dewpoint-core/src/engine.rs',tofile='b/crates/dewpoint-core/src/engine.rs')),encoding='utf-8',newline='\n')
