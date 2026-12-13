# Picks a seeded random sample of import and call sites from an `atlas index --dump` file and prints each with its source line, for reading by hand (story #317).
# Usage: python3 -I golden_review.py <dump file> <repository folder> <imports> <calls>
import sys,re,random
dump,repo,n_imp,n_call=sys.argv[1],sys.argv[2],int(sys.argv[3]),int(sys.argv[4])
nodes={};sites=[];conf={}
for l in open(dump,encoding='utf8'):
    if l.startswith('node '):
        p=l.split(' ',2)
        m=re.search(r'path="([^"]*)" name="([^"]*)"',l)
        k=l.split(' ')[2]
        nodes[p[1]]=(k,m.group(1),m.group(2))
    elif l.startswith('edge '):
        t=l.split();conf[(t[1],t[2],t[3])]=t[4]
    elif l.startswith('site '):
        t=l.split();sites.append((t[1],int(t[2]),t[3],t[4],t[5]))
random.seed(7)
def pick(kind,n,confs):
    c=[s for s in sites if s[3]==kind and conf.get((s[2],s[4],s[3]),'?') in confs] if False else [s for s in sites if s[3]==kind]
    random.shuffle(c);return c[:n]
def show(s):
    f,line,src,kind,dst=s
    fp=nodes[f][1]
    try: txt=open(f'{repo}/{fp}',encoding='utf8',errors='replace').read().split('\n')[line-1].strip()[:110]
    except Exception as e: txt='?'
    cf=conf.get((src,dst,kind),conf.get((f,dst,kind),'?'))
    d=nodes.get(dst,('?','?','?'));sn=nodes.get(src,('?','?','?'))
    print(f'{fp}:{line} [{kind}/{cf}] `{txt}`\n    src={sn[0]}:{sn[2]} -> {d[0]}:{d[1]}::{d[2]}')
for s in pick('Imports',n_imp,()): show(s)
for s in pick('Calls',n_call,()): show(s)
