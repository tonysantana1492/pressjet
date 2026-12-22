"""Summarize timed runs separately from Poppler verification."""
from collections import Counter, defaultdict
from pathlib import Path
from statistics import median
from subprocess import check_output
import json
import math
import re
import sys
import tempfile
from PIL import Image, ImageChops, ImageFilter, ImageOps, ImageDraw

root = Path(sys.argv[1] if len(sys.argv)>1 else 'results')
cases = dict(invoice=1, report=3, table=5, long=12)
ids = ['pressjet','reactpdf','pdflib','jspdf','pdfmake']
rows = defaultdict(list)
for line in (root/'runs.jsonl').read_text().splitlines():
    run = json.loads(line)
    rows[run['id']].append(run)

def text(pdf):
    pages = check_output(['pdftotext','-layout',pdf,'-']).decode().rstrip('\n\f').split('\f')
    return [Counter(re.findall(r'\S+', p)) for p in pages]

def raster(pdf, tmp, count):
    prefix = Path(tmp)/pdf.stem
    check_output(['/usr/bin/pdftoppm','-gray','-r','72',pdf,prefix])
    files = sorted(Path(tmp).glob(prefix.name+'-*.pgm'))
    assert len(files)==count, (pdf,len(files))
    for file in files:
        with Image.open(file) as im:
            assert im.size == (612,792), (pdf,im.size)
            yield im.copy()

def intensity(image):
    return sum(i*n for i,n in enumerate(image.histogram()))

def check():
    quality = {id:{} for id in ids}
    preview = Image.new('RGB',(1200,1215),'#edf2f5')
    for key,count in cases.items():
        with tempfile.TemporaryDirectory() as tmp:
            chrome = root/f'chrome-{key}.pdf'
            expected = text(chrome)
            assert len(expected)==count
            reference = list(raster(chrome,tmp,count))
            for idx,id in enumerate(['chrome',*ids]):
                pdf = root/f'{id}-{key}.pdf'
                tokens = text(pdf)
                assert len(tokens)==count
                lost = extra = error = ink = 0
                for i,im in enumerate(raster(pdf,tmp,count)):
                    if key=='invoice' and i==0:
                        x,y = 600*(idx%2),405*(idx//2)
                        ImageDraw.Draw(preview).text((x+16,y+6),id,fill='#164061',font_size=16)
                        preview.paste(im.crop((12,0,600,370)),(x+6,y+30))
                    lost += (expected[i]-tokens[i]).total()
                    extra += (tokens[i]-expected[i]).total()
                    a,b = [ImageOps.invert(x).filter(ImageFilter.GaussianBlur(2)) for x in (reference[i],im)]
                    error += intensity(ImageChops.difference(a,b))
                    ink += intensity(a)+intensity(b)
                if id!='chrome':
                    quality[id][key] = dict(pages=count,words=sum(c.total() for c in expected),
                        lost=lost,extra=extra,error=error,ink=ink,bytes=pdf.stat().st_size)
    preview.save(root/'comparison.png')
    (root/'quality.json').write_text(json.dumps(quality,indent=2))
    return quality

quality = check() if '--reuse' not in sys.argv else json.loads((root/'quality.json').read_text())
summary={}
for id in ids:
    group=rows[id]
    if not group:
        continue
    def med(fn):
        return round(median(map(fn,group)),2)
    q=list(quality[id].values())
    data=dict(rounds=len(group),cold=med(lambda r:r['cold']),
        download=med(lambda r:sum(x[1] for x in r['first'] if x[2])),
        extraTransfer=max(sum(x[2] for x in r['later']) for r in group),
        peak=med(lambda r:r['peak']),growth=med(lambda r:r['peak']-r['base']),
        lost=sum(k['lost'] for k in q),extra=sum(k['extra'] for k in q),
        words=sum(k['words'] for k in q),diff=round(100*sum(k['error'] for k in q)/sum(k['ink'] for k in q),2),
        sizes=[k['bytes'] for k in q],p50=[],p95=[])
    for key in cases:
        times = sorted(t for r in group for t in r['warm'][key]['times'])
        data['p50'].append(round(median(times),2))
        data['p95'].append(round(times[math.ceil(.95*len(times))-1],2))
    print(id,data)
    summary[id]=data
(root/'summary.json').write_text(json.dumps(summary,indent=2))
