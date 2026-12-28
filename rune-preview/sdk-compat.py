import pathlib,tomllib,re
p=pathlib.Path('Cargo.toml'); root=tomllib.loads(p.read_text()); w=root['workspace']['dependencies']; bad=set()
def scan(obj):
 if not isinstance(obj,dict): return
 for n,v in obj.items():
  if isinstance(v,dict) and v.get('workspace') and v.get('default-features') is False and isinstance(w.get(n),dict) and w[n].get('default-features') is not False: bad.add(n)
  scan(v)
for f in pathlib.Path('.').rglob('Cargo.toml'):
 if '.git' not in f.parts and f!=p: scan(tomllib.loads(f.read_text()))
print(sorted(bad))
if bad:
 t=p.read_text()
 new=re.sub(r'(?m)^('+'|'.join(re.escape(x) for x in bad)+r') = \{([^}]+)\}',lambda m:m.group(0) if 'default-features' in m[2] else m[1]+' = {'+m[2].rstrip()+', default-features = false }',t)
 if new!=t:
  p.write_text(new)
