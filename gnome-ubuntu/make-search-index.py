# Builds modules/nexus/SearchIndex.qml from the settings pages. Run in the shell directory.
import re,glob,os
PARENT={7:2,8:2,9:2,10:2,11:2}  # taskbar component pages open from the taskbar page
SKIP={'WallpaperCategory','EthernetDetailPage','NetworkDetailPage','BtDeviceInfo','AppInfo','PlaceholderComp'}
reg=open('modules/nexus/PageCompRegistry.qml').read()
body=reg[reg.index('pageComps: ['):reg.index('readonly property Component placeholderComp')]
pages=[];cur=None
for line in body.splitlines()[1:]:
    if re.match(r'^        Component \{',line): cur=[];pages.append(cur)
    m=re.match(r'^\s+(\w+) \{\}',line)
    if m and cur is not None: cur.append(m[1])
files={os.path.basename(f)[:-4]:f for f in glob.glob('modules/nexus/pages/**/*.qml',recursive=True)}
S=r'(Tr\.tr(?:Ctx)?\("(?:[^"\\]|\\.)*"(?:, "(?:[^"\\]|\\.)*")?\))'
out=[]
def block(s,i):
    d=0
    for j in range(i,len(s)):
        d+=(s[j]=='{')-(s[j]=='}')
        if d==0: return s[i:j]
for p,comps in enumerate(pages):
    for n,c in enumerate(comps):
        if c in SKIP or c not in files: continue
        s=open(files[c]).read()
        stack=[] if n==0 else [PARENT[n],n] if p==7 and n in PARENT else [n]
        t=re.search(r'^    title: (?:\w+ \|\| )?'+S,s,re.M)
        title=t[1] if t else None
        if title and n: out.append((title,'""',p,stack))
        seen=set()
        for m in re.finditer(r'\b(\w*Row|RowButton|IconTextButton) \{',s):
            b=block(s,m.end()-1)
            l=re.search(r'^\s+(?:text|label): '+S+r'\s*$',b,re.M)
            if not l or l[1] in seen: continue
            if '%' in l[1]: continue
            seen.add(l[1])
            d=re.search(r'^\s+subtext: '+S+r'\s*$',b,re.M)
            sub=d[1] if d and '%' not in d[1] else (title or '""')
            out.append((l[1],sub,p,stack))
subs={(l,p) for l,d,p,st in out if d=='""' and st}
out=[e for e in out if not ((e[0],e[2]) in subs and e[1]!='""')]
w=['pragma Singleton','','import QtQuick','import Caelestia.I18n','','// Generated from the settings pages: everything the search box can find','QtObject {','    readonly property list<var> entries: [']
w+=[f'        {{ label: {l}, description: {d}, page: {p}, stack: {str(st)} }},' for l,d,p,st in out]
w[-1]=w[-1].rstrip(',')
w+=['    ]','}','']
open('modules/nexus/SearchIndex.qml','w').write('\n'.join(w)); print(len(out),[len(p) for p in pages])
