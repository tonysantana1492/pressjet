"""Create an offline Spanish report with a side-by-side comparison."""
import base64
import json
from pathlib import Path
from subprocess import check_output
import sys

root = Path(sys.argv[1])
data = json.loads((root/'summary.json').read_text())
names = {'chrome':'Chrome', 'pressjet':'PressJet', 'reactpdf':'React PDF', 'pdflib':'pdf-lib', 'jspdf':'jsPDF', 'pdfmake':'pdfmake'}
cases = {'invoice':'Factura · 1 pág.', 'report':'Informe · 3 págs.', 'table':'Tabla · 5 págs.', 'long':'Registro · 12 págs.'}
assert len(data)==5 and all(r['rounds']==5 for r in data.values())
def table(columns, values):
    heading = ''.join(f'<th>{v}</th>' for v in columns)
    body = ''
    for k,d in data.items():
        cells = ''.join(f'<td>{v}</td>' for v in values(d))
        body += f'<tr class="{k}"><th>{names[k]}</th>{cells}</tr>'
    return f'<div class="scroll"><table><thead><tr><th>Motor</th>{heading}</tr></thead><tbody>{body}</tbody></table></div>'
def fmt(v):
    return f'{v:.2f}'.replace('.',',')
def options(items):
    return ''.join(f'<option value="{k}">{names.get(k,cases.get(k))}</option>' for k in items)
images = {}
for engine in names:
    images[engine]={}
    for key in cases:
        raw = check_output(['/usr/bin/pdftoppm','-f','1','-singlefile','-r','96','-png',root/f'{engine}-{key}.pdf'])
        images[engine][key] = base64.b64encode(raw).decode()

html = f'''<!doctype html><html lang="es"><meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>PressJet · Comparativa en Chrome</title>
<style>
body{{font:16px/1.55 system-ui;color:#112e43;background:#f4f7f9;max-width:1060px;margin:auto;padding:4vw}}
h1{{font-size:clamp(32px,5vw,54px);letter-spacing:-.04em;line-height:1.1;margin:12px 0}}
h2{{margin:38px 0 8px;letter-spacing:-.02em}}p{{max-width:86ch}}.tag{{color:#06665a;font-weight:700}}
.scroll{{overflow:auto}}table{{background:white;border-collapse:collapse;width:100%;font-size:15px;font-variant-numeric:tabular-nums}}
td,th{{text-align:right;padding:10px 12px;white-space:nowrap;border-bottom:1px solid #d7e2e7}}
th:first-child{{text-align:left}}thead{{background:#173750;color:white}}.pressjet{{background:#ccf4e6;font-weight:700}}
select{{font:inherit;padding:6px;margin:4px;border:1px solid #a5bac8;border-radius:6px}}
.grid{{display:grid;grid-template-columns:1fr 1fr;gap:12px}}img{{width:100%;display:block}}small{{color:#41566a}}
@media(max-width:640px){{.grid{{grid-template-columns:1fr}}}}
</style><main>
<div class="tag">PRESSJET · 21 DIC 2026 · REACT + VITE</div>
<h1>Generación de PDF en Chrome</h1>
<p>PressJet registró el menor pico de memoria y la mayor descarga inicial. jsPDF fue el más rápido en las cuatro plantillas empleando dibujo por coordenadas. Los cinco motores conservaron las 21 páginas y los 3.926 elementos de texto.</p>
<h2>Primera factura y memoria</h2>
{table(['Descarga (kB)','Primera factura (ms)','Pico RSS (MiB)','Aumento (MiB)'],lambda d:[fmt(d['download']/1000),fmt(d['cold']),fmt(d['peak']),fmt(d['growth'])])}
<p>Medianas de cinco sesiones independientes. La descarga incluye el adaptador y la fuente. Excluye la aplicación común y las cabeceras HTTP. Las siguientes impresiones no transfirieron datos nuevos. Los tiempos en localhost no incluyen las demoras de una conexión a internet.</p>
<h2>Tiempo con el motor cargado</h2>
<label>Estadística <select id="stat"><option value="p50">Mediana</option><option value="p95">Percentil 95</option></select></label> · Milisegundos por PDF
<div id="p50">{table(cases.values(),lambda d:map(fmt,d['p50']))}</div>
<div id="p95" hidden>{table(cases.values(),lambda d:map(fmt,d['p95']))}</div>
<small>20 mediciones por motor y documento tras dos calentamientos en cada sesión. El percentil 95 es orientativo.</small>
<h2>Tamaño de archivo y fidelidad</h2>
{table([*cases.values(),'Distancia visual'],lambda d:[*[fmt(v/1000)+' kB' for v in d['sizes']],fmt(d['diff'])+' %'])}
<p>La distancia visual mide la diferencia de intensidad en escala de grises tras un desenfoque de 2 píxeles a 72 ppp, dividida por la suma de tinta de las dos imágenes. Cero indica coincidencia. Las diferencias de posición cuentan aunque el texto sea legible. En PressJet, el número de página queda más cerca del subtotal.</p>
<h2>Inspección de la primera página</h2>
<select aria-label="Documento" id="doc">{options(cases)}</select><select aria-label="Motor" id="engine">{options(data)}</select>
<div class="grid"><div><h3>Chrome · referencia</h3><img id="ref" alt="Referencia impresa"></div><div><h3 id="name"></h3><img id="sample" alt="Documento generado"></div></div>
<h2>Condiciones de la prueba</h2>
<p>Chrome 159.0.8154.58 en Linux, Intel Core i7-1265U. React 19.3.1, Vite 8.4.5, PressJet 0.2.3 local, React PDF 4.9.2, pdf-lib 1.17.1 con fontkit 1.1.1, jsPDF 4.2.1 y pdfmake 0.3.16. Recursos locales con Brotli cuando reduce el tamaño.</p>
<p>Carta con Liberation Sans. Saltos prefijados, sin imágenes ni formularios. PressJet convierte React a HTML y CSS. React PDF y pdfmake utilizan estructuras propias. jsPDF y pdf-lib dibujan por coordenadas. Esta prueba no evalúa cómo dividen automáticamente una tabla.</p>
<p>Se muestreó cada 10 ms el RSS del proceso de renderizado más grande con una pestaña. Incluye memoria compartida. El aumento se calcula respecto a la aplicación ya cargada. La verificación compara por página el recuento de cada palabra y cifra, sin evaluar orden de lectura ni accesibilidad.</p>
</main><script>
const images={json.dumps(images)};
const get=id=>document.getElementById(id);
function update(){{
 const k=get('doc').value,e=get('engine').value;
 get('ref').src='data:image/png;base64,'+images.chrome[k];
 get('sample').src='data:image/png;base64,'+images[e][k];
 get('name').textContent=get('engine').selectedOptions[0].text;
 for(const id of ['p50','p95'])get(id).hidden=get('stat').value!==id;
}}
document.addEventListener('change',update);update();
</script></html>'''
(root/'report.html').write_text(html)
