import { jsPDF } from "jspdf";
import { draw, font } from "./draw.js";
const encoded = font.then(b => {
  const data = new Uint8Array(b);
  let s="";
  for(let i=0;i<data.length;i+=16384) s+=String.fromCharCode(...data.subarray(i,i+16384));
  return btoa(s);
});
export async function render(pages) {
  const doc = new jsPDF({unit:"pt",format:"letter",compress:true,putOnlyUsedFonts:true});
  doc.addFileToVFS("Regular.ttf",await encoded);
  doc.addFont("Regular.ttf","Liberation","normal");
  doc.setFont("Liberation");
  doc.setTextColor("#18344b");
  pages.forEach((p,i)=>{
    if(i)doc.addPage();
    draw(p,(v,x,y,size)=>doc.setFontSize(size).text(v,x,y),
      (x,y,w,h,c)=>doc.setFillColor(c).rect(x,y,w,h,"F"));
  });
  return new Uint8Array(doc.output("arraybuffer"));
}
