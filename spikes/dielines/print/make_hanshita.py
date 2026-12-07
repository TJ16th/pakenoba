"""試験用の版下 PDF を作る（型の線は pacxio の DXF から）。使い方: hanshita.py DXF OUT.pdf STYLE
STYLE: spot（特色で分ける）/ layers（レイヤーで分ける）/ dash（色なし、破線が折り）"""
import sys, math, zlib
def read_dxf(path):
    t=open(path,encoding='latin1').read().splitlines()
    pairs=[(t[i].strip(),t[i+1].strip()) for i in range(0,len(t)-1,2)]
    ents=[];cur=None;sec=None
    for c,v in pairs:
        if c=='2' and cur is None and sec=='?': sec=v
        if c=='0':
            if cur: ents.append(cur)
            cur=None
            if v=='SECTION': sec='?'
            elif v in('LINE','ARC') and sec=='ENTITIES': cur={'t':v}
            continue
        if cur is not None: cur[c]=v
    if cur: ents.append(cur)
    out=[]
    for e in ents:
        kind='cut' if e.get('8','').upper().startswith('CUT') else 'crease'
        if e['t']=='LINE':
            out.append((kind,[(float(e['10']),float(e['20'])),(float(e['11']),float(e['21']))]))
        else:
            cx,cy,r=float(e['10']),float(e['20']),float(e['40']);a0,a1=float(e['50']),float(e['51'])
            sw=(a1-a0)%360 or 360;n=max(4,int(sw/5))
            out.append((kind,[(cx+r*math.cos(math.radians(a0+sw*i/n)),cy+r*math.sin(math.radians(a0+sw*i/n))) for i in range(n+1)]))
    return out
lines=read_dxf(sys.argv[1]); style=sys.argv[3]
xs=[p[0] for _,ps in lines for p in ps]; ys=[p[1] for _,ps in lines for p in ps]
mm=72/25.4; M=20*mm
W=(max(xs)-min(xs))*mm+2*M; H=(max(ys)-min(ys))*mm+2*M
def P(p): return ((p[0]-min(xs))*mm+M,(p[1]-min(ys))*mm+M)
def path(ps): 
    s=''; 
    for i,p in enumerate(ps):
        x,y=P(p); s+=f'{x:.3f} {y:.3f} {"m" if i==0 else "l"}\n'
    return s+'S\n'
art=[]; cut=[]; crease=[]; marks=[]
# 絵柄（塗りの四角と丸、文字）
cx=(max(xs)+min(xs))/2; cy=(max(ys)+min(ys))/2
x0,y0=P((min(xs)+10,min(ys)+10)); x1,y1=P((max(xs)-10,max(ys)-10))
art.append(f'0.1 0.6 0.3 0 k {x0:.2f} {y0:.2f} {x1-x0:.2f} {y1-y0:.2f} re f\n')
qx,qy=P((cx,cy)); art.append(f'0 0.8 0.9 0 k {qx-30:.2f} {qy-30:.2f} 60 60 re f\n')
art.append(f'0 0 0 1 K 0.5 w {qx-40:.2f} {qy-40:.2f} 80 80 re S\n')  # 絵柄の中の線（飾り）… 四角の線
art.append(f'BT /F1 14 Tf 0 0 0 1 k {qx-30:.2f} {qy+40:.2f} Td (SAMPLE TEA) Tj ET\n')
# トンボ（四隅）
for (px,py) in [(0,0),(W,0),(0,H),(W,H)]:
    sx=1 if px==0 else -1; sy=1 if py==0 else -1
    bx,by=px+sx*M*0.5,py+sy*M*0.5
    marks.append(f'{bx-sx*25:.2f} {by:.2f} m {bx-sx*5:.2f} {by:.2f} l S {bx:.2f} {by-sy*25:.2f} m {bx:.2f} {by-sy*5:.2f} l S\n')
for k,ps in lines:
    (cut if k=='cut' else crease).append(path(ps))
cs=''; resources_cs=''; props=''; ocg_objs=[]
if style=='spot':
    resources_cs='/ColorSpace << /CS0 9 0 R /CS1 10 0 R /CS2 11 0 R >>'
    body=('q\n'+''.join(art)+'Q\nq 0.5 w /CS2 CS 1 SCN\n'+''.join(marks)+'Q\n'
          'q 0.25 w /CS0 CS 1 SCN\n'+''.join(cut)+'Q\nq 0.25 w /CS1 CS 1 SCN\n'+''.join(crease)+'Q\n')
elif style=='layers':
    props='/Properties << /OC0 12 0 R /OC1 13 0 R /OC2 14 0 R /OC3 15 0 R >>'
    body=('/OC /OC0 BDC q\n'+''.join(art)+'Q EMC\n/OC /OC1 BDC q 0.3 w 0 0 0 1 K\n'+''.join(marks)+'Q EMC\n'
          '/OC /OC2 BDC q 0.3 w 0 0 0 1 K\n'+''.join(cut)+'Q EMC\n/OC /OC3 BDC q 0.3 w 0 0 0 1 K\n'+''.join(crease)+'Q EMC\n')
else:
    body=('q\n'+''.join(art)+'Q\nq 0.3 w 0 0 0 1 K\n'+''.join(marks)+'Q\n'
          'q 0.3 w 0 0 0 1 K\n'+''.join(cut)+'Q\nq 0.3 w 0 0 0 1 K [4 2] 0 d\n'+''.join(crease)+'Q\n')
content=zlib.compress(body.encode())
objs={}
objs[1]='<< /Type /Catalog /Pages 2 0 R'+(' /OCProperties << /OCGs [12 0 R 13 0 R 14 0 R 15 0 R] /D << /Order [12 0 R 13 0 R 14 0 R 15 0 R] /ON [12 0 R 13 0 R 14 0 R 15 0 R] >> >>' if style=='layers' else '')+' >>'
objs[2]='<< /Type /Pages /Kids [3 0 R] /Count 1 >>'
objs[3]=f'<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {W:.2f} {H:.2f}] /TrimBox [{M/2:.2f} {M/2:.2f} {W-M/2:.2f} {H-M/2:.2f}] /Resources << /Font << /F1 5 0 R >> {resources_cs} {props} >> /Contents 4 0 R >>'
objs[4]=f'<< /Length {len(content)} /Filter /FlateDecode >>\nstream\n'.encode('latin1')+content+b'\nendstream'
objs[5]='<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>'
tint='<< /FunctionType 2 /Domain [0 1] /C0 [0 0 0 0] /C1 [%s] /N 1 >>'
objs[9]='[/Separation /CutContour /DeviceCMYK '+tint%'0 1 0 0'+']'
objs[10]='[/Separation /Crease /DeviceCMYK '+tint%'1 0 1 0'+']'
objs[11]='[/Separation /All /DeviceCMYK '+tint%'1 1 1 1'+']'
for i,n in zip(range(12,16),['デザイン','トンボ','カット線','スジ']):
    objs[i]='<< /Type /OCG /Name <FEFF'+n.encode('utf-16-be').hex().upper()+'> >>'
out=b'%PDF-1.6\n%\xe2\xe3\xcf\xd3\n'; offs={}
for i in sorted(objs):
    offs[i]=len(out); o=objs[i]; o=o if isinstance(o,bytes) else o.encode('latin1')
    out+=f'{i} 0 obj\n'.encode()+o+b'\nendobj\n'
x=len(out); n=max(objs)+1
out+=f'xref\n0 {n}\n0000000000 65535 f \n'.encode()
for i in range(1,n): out+=(f'{offs[i]:010d} 00000 n \n' if i in offs else '0000000000 65535 f \n').encode()
out+=f'trailer\n<< /Size {n} /Root 1 0 R >>\nstartxref\n{x}\n%%EOF\n'.encode()
open(sys.argv[2],'wb').write(out)
