import pdfMake from "pdfmake/build/pdfmake";
pdfMake.addFonts({Liberation:{normal:location.origin+"/regular.ttf"}});
export async function render(pages) {
  const content = pages.flatMap((p,i)=>[
    {text:p.title,fontSize:20,margin:[0,2,0,0],pageBreak:i?"before":undefined},
    {text:p.subtitle,absolutePosition:{x:36,y:70}},
    {table:{widths:[85,190,75,80,85],heights:16,body:p.rows},
      margin:[0,64-2-20*1.1171875,0,0],
      layout:{hLineWidth:()=>0,vLineWidth:()=>0,paddingLeft:()=>5,paddingRight:()=>0,
        paddingTop:()=>4,paddingBottom:()=>0,fillColor:j=>!j?"#c9deed":j%2?"#ffffff":"#eff5f8"}},
    {text:p.total,fontSize:12,margin:[0,15,0,3]},
    {text:p.footer,margin:[0,4,0,0]}
  ]);
  return new Uint8Array(await pdfMake.createPdf({pageSize:"LETTER",pageMargins:36,content,
    defaultStyle:{font:"Liberation",fontSize:10,color:"#18344b"}}).getBuffer());
}
