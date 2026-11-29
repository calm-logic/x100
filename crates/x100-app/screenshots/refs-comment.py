"""Post the table comment to a disposable Fernleaf capture project, using only its own ids."""
import json,socket,sys,time
path=sys.argv[1]
def connect(hello):
 s=socket.socket(socket.AF_UNIX);s.connect(path);f=s.makefile('rw')
 f.write(json.dumps({'jsonrpc':'2.0','id':0,'method':'hello','params':hello})+'\n');f.flush()
 reply=json.loads(f.readline());return s,f,reply
s,f,r=connect({'client':'capture','protocol':0,'build':''})
f.close();s.close()
welcome=r['error']['data']
s,f,r=connect({'client':'capture','protocol':welcome['protocol'],'build':welcome['build']})
assert 'result' in r,r
n=0
def rpc(method,params):
 global n
 n+=1
 f.write(json.dumps({'jsonrpc':'2.0','id':n,'method':method,'params':params})+'\n');f.flush()
 while True:
  r=json.loads(f.readline())
  if r.get('id')==n:break
 assert 'result' in r,r
 return r['result']
project=sys.argv[2]
p=rpc('projects.get',{'project':project})
def task(prefix):return next(k for k,v in p['tasks'].items() if v['task']['title'].startswith(prefix))
agent=next(k for k,v in p['agents'].items() if v['role']=='Tech')
api=task('Build the API');prd=task('Write the PRD')
body=f'''@{agent}: see the table below.

| Task | Status |
| --- | --- |
| ({api}) | Ready for review |

- **{api}**, with punctuation.
- `{api}` is a link; `cargo test {api}` stays code.
'''
c=rpc('comments.post',{'project':project,'on':prd,'body':body})
print(json.dumps({'project':project,'task':prd,'api':api,'comment':c['comment']}))
