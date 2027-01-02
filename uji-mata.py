import base64, io, json, re, subprocess, sys, time, urllib.request, os, glob
from PIL import Image, ImageDraw, ImageFont
import skimage.data as D
F=lambda s,b="-Bold": ImageFont.truetype(f"/usr/share/fonts/truetype/dejavu/DejaVuSans{b}.ttf",s)
def page(lines,size=(900,1200),bg="white",fg="black",s=34,b=""):
    im=Image.new("RGB",size,bg); d=ImageDraw.Draw(im)
    for i,t in enumerate(lines): d.text((50,50+i*int(s*1.7)),t,font=F(s,b),fill=fg)
    return im
sys.argv=["x"]; src=open("build/asisten/tanya.py",encoding="utf-8").read().split('if sys.argv[1:2]')[0]; g={"__name__":"y"}; exec(src,g)
T=[]
T.append(("poster",Image.open(io.BytesIO(g["poster"]())),"Tulis semua teks di gambar ini.",["18 januari","6 februari","gedung sate",r"40\.000\.000",r"hackkesehatan\.id"]))
T.append(("struk",page(["TOKO SUMBER REJEKI","Jl. Braga No. 17, Bandung","02/01/2027  14:35","Beras 5 kg        78.500","Minyak 2 L        41.900","Telur 1 kg        29.750","TOTAL            150.150","TUNAI            200.000","KEMBALI           49.850"],b="Mono" and "",s=36),"Berapa total dan kembaliannya, dan apa nama tokonya?",[r"150\.150",r"49\.850","sumber rejeki"]))
T.append(("chat",page(["Pak Andi","Besok rapatnya pindah ke jam 15.30 ya,","di Kopi Kenangan Dago lantai 2.","Tolong bawa kontrak nomor KJ-2047.","","Anda: Siap Pak."],bg="#e5ddd5",s=30),"Kapan, di mana, dan apa yang harus dibawa?",[r"15[.:]30","kopi kenangan","2047"]))
T.append(("kecil",page([f"Ruang {300+i}: {n}" for i,n in enumerate(["Dr. Sari","Dr. Budi","Dr. Wulan","Dr. Hendra","Dr. Maya","Dr. Yusuf","Dr. Lina","Dr. Tono","Dr. Rahma","Dr. Eko"])],s=22),"Di ruang berapa Dr. Yusuf, dan siapa di ruang 308?",["305","rahma"]))
im=Image.new("RGB",(900,700),"white"); d=ImageDraw.Draw(im)
for i,(n,v,c) in enumerate([("Jan",120,"red"),("Feb",310,"blue"),("Mar",205,"green"),("Apr",480,"orange")]):
    d.rectangle((90+i*200,600-v,210+i*200,600),fill=c); d.text((110+i*200,620),n,font=F(36),fill="black"); d.text((110+i*200,550-v),str(v),font=F(36),fill="black")
T.append(("grafik",im,"Bulan mana yang tertinggi, berapa nilainya, dan apa warna batangnya?",["apr","480","oranye|jingga|orange"]))
im=Image.new("RGB",(800,800),"white"); d=ImageDraw.Draw(im); d.ellipse((60,60,300,300),fill="red"); d.rectangle((460,80,720,300),fill="blue"); d.polygon([(400,420),(200,740),(600,740)],fill="green")
T.append(("bentuk",im,"Sebutkan bentuk dan warnanya.",["lingkaran.*merah|merah.*lingkaran","biru","segitiga","hijau"]))
T.append(("kucing",Image.fromarray(D.chelsea()),"Hewan apa ini? Jawab singkat.",["kucing"]))
T.append(("kopi",Image.fromarray(D.coffee()),"Benda apa saja di gambar ini?",["cangkir|gelas","kopi","sendok"]))
T.append(("roket",Image.fromarray(D.rocket()),"Apa yang terlihat di gambar ini?",["roket"]))
def ask(content,n=300):
    b=json.dumps({"messages":[{"role":"user","content":content}],"temperature":0,"max_tokens":n,"chat_template_kwargs":{"enable_thinking":False}}).encode()
    r=json.load(urllib.request.urlopen(urllib.request.Request("http://127.0.0.1:8099/v1/chat/completions",b,{"content-type":"application/json"}),timeout=900))
    return r["choices"][0]["message"]["content"]
eng=next(p for p in glob.glob("llama*/**/llama-server",recursive=True))
def wer(a,b):
    a,b=[re.sub(r"[^\w ]","",x.lower()).split() for x in(a,b)]; p=list(range(len(b)+1))
    for i,x in enumerate(a,1):
        q=[i]
        for j,y in enumerate(b,1): q.append(min(p[j]+1,q[-1]+1,p[j-1]+(x!=y)))
        p=q
    return p[-1],len(a)
clips=[l.rstrip("\n").split("\t") for l in open("klip.tsv",encoding="utf-8")]
bad=0; score={}
for name in ("f16","q8"):
    log=open(name+".log","w"); s=subprocess.Popen([eng,"-m","model.gguf","--mmproj",name+".gguf","--port","8099","-c","8192","-np","1","--jinja","--no-ui"],stdout=log,stderr=log)
    for _ in range(300):
        try: urllib.request.urlopen("http://127.0.0.1:8099/health"); break
        except Exception: time.sleep(1)
    good=0; t0=time.time()
    for n,im,q,want in T:
        b=io.BytesIO(); im.convert("RGB").save(b,"JPEG",quality=90); t=time.time()
        a=ask([{"type":"text","text":q},{"type":"image_url","image_url":{"url":"data:image/jpeg;base64,"+base64.b64encode(b.getvalue()).decode()}}])
        miss=[w for w in want if not re.search(w,a.lower(),re.S)]; good+=not miss
        print(name,n,"ok" if not miss else f"BAD {miss}",f"{time.time()-t:.0f}s",a.replace("\n"," ")[:260])
    ti=time.time()-t0; e=w=0
    for f,said in clips:
        a=ask([{"type":"text","text":"Tuliskan persis ucapan di rekaman ini, tanpa tambahan apa pun."},{"type":"input_audio","input_audio":{"data":base64.b64encode(open(f,"rb").read()).decode(),"format":"wav"}}])
        x,y=wer(said,a); e+=x; w+=y
    rss=[l for l in open(f"/proc/{s.pid}/status") if l.startswith("VmRSS")]
    score[name]=(good,e/w); print("==",name,f"images {good}/{len(T)} in {ti:.0f}s; voice WER {e/w:.3f} ({w} words)",rss); s.kill(); s.wait()
ok=score["q8"][0]>=score["f16"][0] and score["q8"][1]<=score["f16"][1]+0.02
print("LULUS" if ok else "TIDAK LULUS"); sys.exit(not ok)
