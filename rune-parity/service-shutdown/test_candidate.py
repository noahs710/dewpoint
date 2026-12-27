from pathlib import Path
import json, os, subprocess
r=Path(r"C:\xb\debug"); fp=r/'.fingerprint'
api=fp/'dewpoint-api-e7551ef4cd95634e'/'lib-dewpoint_api.json'
deps=json.loads(api.read_text())['deps']
externs={}
for _,name,_,val in deps:
    target=val.to_bytes(8,'little').hex()
    for p in fp.glob('*/lib-'+name):
        if p.read_text().strip()==target:
            suffix=p.parent.name.rsplit('-',1)[1]
            path=r/'deps'/('lib'+name+'-'+suffix+'.rlib')
            if path.exists(): externs[name]=path;break
    if name not in externs: raise RuntimeError(f'missing {name}, fingerprint {target}')
externs['dewpoint_core']=r/'deps'/'libdewpoint_core-8ff3f6602c5009cc.rlib'
args=['rustc','--edition=2021','--test','-C','debuginfo=0','rune-parity/service-shutdown/server.rs','-L','dependency='+str(r/'deps'),'-o','rune-parity/service-shutdown/shutdown_tests.exe']
for name,path in externs.items(): args+=['--extern',f'{name}={path}']
print('externs:',{k:v.name for k,v in externs.items()},flush=True)
env=dict(os.environ,CARGO_PKG_VERSION='0.3.0')
subprocess.run(args,env=env,check=True)
subprocess.run(['rune-parity/service-shutdown/shutdown_tests.exe','shutdown_tests'],check=True)
