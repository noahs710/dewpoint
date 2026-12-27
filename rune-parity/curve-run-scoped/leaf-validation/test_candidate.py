from pathlib import Path
import json, os, subprocess
r=Path(r"C:\xb\debug"); fp=r/'.fingerprint'
core=fp/'dewpoint-core-8ff3f6602c5009cc'/'lib-dewpoint_core.json'
deps=json.loads(core.read_text())['deps']
externs={}
for _,name,_,val in deps:
    target=val.to_bytes(8,'little').hex()
    for p in fp.glob('*/lib-'+name):
        if p.read_text().strip()==target:
            suffix=p.parent.name.rsplit('-',1)[1]
            path=r/'deps'/('lib'+name+'-'+suffix+'.rlib')
            if not path.exists():
                alt=r/'deps'/ (name+'-'+suffix+'.dll')
                if alt.exists(): path=alt
            if path.exists(): externs[name]=path;break
    if name not in externs: raise RuntimeError(f'missing {name}, fingerprint {target}')
dest=Path(r'W:\Dewpoint-Offline\curve-scope-leaf-validation-20261227')
args=['rustc','--crate-name','dewpoint_curve_scope_test','--edition=2021','--test','-C','debuginfo=0',str(dest/'src/lib.rs'),'-L','dependency='+str(r/'deps'),'-o',str(dest/'curve-scope-tests.exe')]
for name,path in externs.items(): args+=['--extern',f'{name}={path}']
print('externs:',{k:v.name for k,v in externs.items()},flush=True)
env=dict(os.environ,CARGO_PKG_VERSION='0.3.0')
subprocess.run(args,env=env,check=True)
for flt in ['curve_scope_tests','scoped_lamp_wire_tests']:
    subprocess.run([str(dest/'curve-scope-tests.exe'),flt],check=True)



