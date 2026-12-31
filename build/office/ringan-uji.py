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
from pptx import Presentation; from pptx.util import Inches,Pt as P2; from pptx.enum.shapes import MSO_SHAPE; from pptx.chart.data import CategoryChartData; from pptx.enum.chart import XL_CHART_TYPE
q=Presentation(); s=q.slides.add_slide(q.slide_layouts[0]); s.shapes.title.text='Judul Besar'; s.placeholders[1].text='Anak judul'; s.notes_slide.notes_text_frame.text='catatan'
s=q.slides.add_slide(q.slide_layouts[1]); s.shapes.title.text='Isi'; f=s.placeholders[1].text_frame; f.text='Satu'; f.add_paragraph().text='Dua'; z=f.add_paragraph(); z.text='Anak'; z.level=1
s=q.slides.add_slide(q.slide_layouts[6]); b.seek(0); s.shapes.add_picture(b,Inches(1),Inches(1),Inches(2)); o=s.shapes.add_shape(MSO_SHAPE.OVAL,Inches(4),Inches(1),Inches(3),Inches(2)); o.text='Bulat'; tb=s.shapes.add_table(2,2,Inches(1),Inches(4),Inches(4),Inches(1)).table; tb.cell(0,0).text='Kol'; tb.cell(1,1).text='Sel'
cd=CategoryChartData(); cd.categories=['a']; cd.add_series('s',(1,)); s.shapes.add_chart(XL_CHART_TYPE.COLUMN_CLUSTERED,Inches(6),Inches(4),Inches(3),Inches(2),cd); q.save(D+'/a.pptx')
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
      ok('word saved',tx[:3]==['Judul Laporan 2026','Baris baru!','Ini paragraf tebal lalu biasa.'] and tx[-1]=='Akhir & <selesai>' and r.sections[0].header.paragraphs[0].text=='KEPALA' and r.paragraphs[2].runs[0].text=='Ini' and r.paragraphs[2].runs[0].italic and not r.paragraphs[2].runs[1].italic and r.paragraphs[1].style.name=='Normal' and len(r.paragraphs[1].runs)<=2,(tx,[(x.text,x.italic) for x in r.paragraphs[2].runs]))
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
      g.set_input_files('#pick',D+'/a.pptx'); g.wait_for_selector('.frame:nth-child(2) .slide p'); g.wait_for_timeout(300)
      fr=lambda n: g.locator(f'.frame:nth-child({n})')
      ok('slides show',g.locator('.frame').count()==3 and 'Judul Besar' in fr(1).inner_text() and fr(2).locator('.mark').count()==3 and fr(1).locator('p').first.evaluate('e=>parseFloat(getComputedStyle(e).fontSize)')>50,fr(2).inner_text())
      if old: g.screenshot(path='/tmp/rg/p.png',full_page=True)
      fr(1).locator('p').first.click(); g.keyboard.press('End'); g.keyboard.type(' 2026'); fr(2).locator('p',has_text='Dua').click(); g.keyboard.press('End'); g.keyboard.press('Enter'); g.keyboard.type('Baru'); g.keyboard.press('Shift+Home'); g.keyboard.press('Control+b')
      g.click('[data-do=copy]'); g.wait_for_timeout(300); fr(3).locator('p',has_text='Isi').wait_for(); fr(3).locator('p').first.click(); g.keyboard.press('End'); g.keyboard.type(' salinan'); g.click('[data-do=up]')
      fr(4).locator('p',has_text='Bulat').click(); g.keyboard.press('End'); g.keyboard.type('!'); fr(4).locator('p',has_text='Sel').click(); g.keyboard.press('End'); g.keyboard.type('2')
      g.click('[data-do=play]'); g.wait_for_selector('.play .slide'); back=g.evaluate("getComputedStyle(document.querySelector('.play .slide')).backgroundColor")
      if old: g.wait_for_timeout(200); g.screenshot(path='/tmp/rg/q.png')
      g.keyboard.press('Escape'); g.wait_for_timeout(200)
      with g.expect_download() as dl: g.click('#save')
      dl.value.save_as(D+'/b.pptx'); r=Presentation(D+'/b.pptx'); S=list(r.slides); T=lambda s:[p.text for h in s.shapes if h.has_text_frame for p in h.text_frame.paragraphs]; run=[p for h in S[2].shapes if h.has_text_frame for p in h.text_frame.paragraphs if p.text=='Baru'][0].runs[0]
      ok('white behind it',back=='rgb(255, 255, 255)' or back=='rgba(255, 255, 255, 1)',back)
      ok('slides saved',len([1 for h in S[2].shapes if h.has_text_frame for p in h.text_frame.paragraphs if p.text=='Baru' for _ in p.runs])==1 and [T(s) for s in S]==[['Judul Besar 2026','Anak judul'],['Isi salinan','Satu','Dua','Baru','Anak'],['Isi','Satu','Dua','Baru','Anak'],['Bulat!']] and run.font.bold and S[0].notes_slide.notes_text_frame.text=='catatan' and [h for h in S[3].shapes if h.has_table][0].table.cell(1,1).text=='Sel2' and any(h.has_chart for h in S[3].shapes),[T(s) for s in S])
      g.once('dialog',lambda x:x.accept()); fr(2).locator('p').first.click(); g.click('[data-do=del]'); g.wait_for_timeout(200)
      with g.expect_download() as dl: g.click('#save')
      dl.value.save_as(D+'/c.pptx'); ok('a slide less',[T(s)[0] for s in Presentation(D+'/c.pptx').slides]==['Judul Besar 2026','Isi','Bulat!'])
      cx.close()
    ok('no errors',not [e for e in err if 'favicon' not in e and '404' not in e],err[:5]); br.close()
finally: srv.kill()
sys.exit(bool(bad))
