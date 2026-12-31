"""The light Office (web/office/ringan) with real files: opened, changed and saved in a browser, then read by python-docx and
openpyxl. Also as a browser without its own unpacking does it. Needs playwright, python-docx, openpyxl, pillow."""
import subprocess,sys,time,io,zipfile,json
from playwright.sync_api import sync_playwright
import docx,openpyxl
from docx.shared import Pt
from openpyxl.styles import Font,PatternFill
from openpyxl.chart import BarChart,Reference
D='/tmp/rg'; import os; os.makedirs(D,exist_ok=True)
d=docx.Document(); d.add_heading('Judul Laporan',1); p=d.add_paragraph('Ini paragraf '); p.add_run('tebal').bold=True; p.add_run(' lalu biasa.')
d.add_paragraph('satu',style='List Number'); d.add_paragraph('dua',style='List Number'); d.add_paragraph('titik',style='List Bullet')
t=d.add_table(2,2); t.cell(0,0).text='A1'; t.cell(1,1).text='B2'; d.sections[0].header.paragraphs[0].text='KEPALA'
from PIL import Image; b=io.BytesIO(); Image.new('RGB',(40,30),'red').save(b,'PNG'); b.seek(0); d.add_picture(b); d.add_paragraph('Akhir & <selesai>'); d.save(D+'/a.docx')
w=openpyxl.Workbook(); s=w.active; s.title='Data'; s.append(['Barang','Harga','Jumlah','Total']); 
for i in range(2,6): s.append([f'b{i}',1500.5*i,i,f'=B{i}*C{i}'])
s['D6']='=SUM(D2:D5)'; s['D7']='=IF(D6>100,"besar","kecil")'; s['D8']='=SUMIF(A2:A5,"b3",D2:D5)'; s['D9']="=Lain!A1*2"; s['D10']='=VLOOKUP("b4",A2:D5,2,FALSE)'; s['E1']='=IFERROR(1/0,"x")'
import datetime; s['F1']=datetime.date(2026,12,31); s['F1'].number_format='dd/mm/yyyy'; s['B2'].number_format='#,##0.00'; s['A1'].font=Font(bold=True); s['A1'].fill=PatternFill('solid',fgColor='FFFF00'); s.merge_cells('A12:C12'); s['A12']='gabung'; s.freeze_panes='B2'; s['H1']='=FUNGSIANEH(1)'
c=BarChart(); c.add_data(Reference(s,min_col=2,min_row=1,max_row=5)); s.add_chart(c,'J2'); l=w.create_sheet('Lain'); l['A1']=21; w.save(D+'/a.xlsx')
open(D+'/a.csv','w').write('nama;nilai\nAni;12.5\n"B; x";007\n')
srv=subprocess.Popen([sys.executable,'-m','http.server','8123','-d','/tmp/rgw'],stderr=subprocess.DEVNULL); os.makedirs('/tmp/rgw',exist_ok=True)
subprocess.run(f'rm -rf /tmp/rgw/ringan; cp -r {os.path.dirname(os.path.abspath(__file__))}/../../web/office/ringan /tmp/rgw/',shell=True); time.sleep(1)
err=[]
def ok(n,c,x=''): print('ok ' if c else 'BAD',n,x if not c else ''); global bad; bad+=not c
bad=0
try:
  with sync_playwright() as pw:
    br=pw.chromium.launch(); 
    for old in (False,True):
      cx=br.new_context(viewport={'width':1100,'height':800},accept_downloads=True); g=cx.new_page(); g.on('pageerror',lambda e:err.append(str(e))); g.on('console',lambda m:m.type=='error' and err.append(m.text))
      g.add_init_script("delete window.showOpenFilePicker;"+("delete window.DecompressionStream;delete window.CompressionStream;" if old else ""))
      g.goto('http://localhost:8123/ringan/'); g.set_input_files('#pick',D+'/a.docx'); g.wait_for_selector('.page h1'); g.wait_for_timeout(200)
      ok('word shows',g.inner_text('.page h1')=='Judul Laporan' and [x.strip() for x in g.locator('.mark').all_inner_texts()]==['1.','2.','•'] and g.locator('.page td').count()==4 and g.evaluate("document.querySelector('.page img').naturalWidth")==40,g.inner_text('.page')[:200])
      if old: g.screenshot(path='/tmp/rg/w.png')
      g.click('.page h1'); g.keyboard.press('End'); g.keyboard.type(' 2026'); g.keyboard.press('Enter'); g.keyboard.type('Baris baru'); g.keyboard.press('Enter'); g.keyboard.type('x'); g.keyboard.press('Backspace'); g.keyboard.press('Backspace'); g.keyboard.type('!')
      g.click('text=lalu biasa.'); g.keyboard.press('Home'); [g.keyboard.press('Shift+ArrowRight') for _ in range(3)]; g.keyboard.press('Control+i')
      with g.expect_download() as dl: g.keyboard.press('Control+s')
      dl.value.save_as(D+'/b.docx'); r=docx.Document(D+'/b.docx'); tx=[p.text for p in r.paragraphs]
      ok('word saved',tx[:3]==['Judul Laporan 2026','Baris baru!','Ini paragraf tebal lalu biasa.'] and tx[-1]=='Akhir & <selesai>' and r.sections[0].header.paragraphs[0].text=='KEPALA' and r.paragraphs[2].runs[0].text=='Ini' and r.paragraphs[2].runs[0].italic and not r.paragraphs[2].runs[1].italic and r.paragraphs[1].style.name=='Normal',(tx,[(x.text,x.italic) for x in r.paragraphs[2].runs]))
      g.set_input_files('#pick',D+'/a.xlsx'); 
      try: g.wait_for_selector('.cells .c.at',timeout=5000)
      except Exception: print(err, g.inner_text('body')[:400]); raise 
      c=lambda n: g.evaluate("n=>{const m=/([A-Z])(\\d+)/.exec(n);return document.querySelector(`[data-r='${m[2]-1}'][data-c='${m[1].charCodeAt(0)-65}']`)?.textContent}",n)
      g.wait_for_timeout(100); ok('sheet shows',c('A1')=='Barang' and c('B2')=='3.001,00' and c('F1')=='31/12/2026',(c('A1'),c('B2'),c('F1')))
      def put(n,v): g.click(f"[data-r='{int(n[1:])-1}'][data-c='{ord(n[0])-65}']"); g.fill('#line',v); g.press('#line','Enter')
      put('B2','2.000'); put('G1','=rata(1)') ; put('G2','=average(b2:b3);'); put('G3','=average(b2:b3)'); put('G4','31/12/2025'); put('G5','007')
      want={'D2':'4000','D6':'79025','D7':'besar','D8':'13504,5','D9':'42','D10':'6002','E1':'x','G3':'3250,75','G4':'31/12/2025','G5':'007'}
      got={k:c(k) for k in want}; ok('formulas',got==want,got)
      if old: g.screenshot(path='/tmp/rg/x.png')
      with g.expect_download() as dl: g.click('#save')
      dl.value.save_as(D+'/b.xlsx'); r=openpyxl.load_workbook(D+'/b.xlsx'); s2=r['Data']; v=openpyxl.load_workbook(D+'/b.xlsx',data_only=True)['Data']
      ok('sheet saved',s2['B2'].value==2000 and s2['D6'].value=='=SUM(D2:D5)' and v['D6'].value==79025 and s2['G3'].value=='=AVERAGE(B2:B3)' and s2['G5'].value=='007' and v['G4'].value==datetime.datetime(2025,12,31) and 'xl/charts/chart1.xml' in zipfile.ZipFile(D+'/b.xlsx').namelist() and s2['A1'].font.b and s2['H1'].value=='=FUNGSIANEH(1)',(s2['G3'].value,v['D6'].value,v['G4'].value,s2['G5'].value))
      g.set_input_files('#pick',D+'/a.csv'); g.wait_for_function("document.title=='a.csv'"); put('B2','13,5')
      with g.expect_download() as dl: g.click('#save')
      dl.value.save_as(D+'/b.csv'); t=open(D+'/b.csv').read(); ok('csv',t=='nama;nilai\nAni;13.5\n"B; x";007\n',repr(t))
      cx.close()
    ok('no errors',not [e for e in err if 'favicon' not in e and '404' not in e],err[:5]); br.close()
finally: srv.kill()
sys.exit(bool(bad))
