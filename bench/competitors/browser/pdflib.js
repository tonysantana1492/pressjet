import { PDFDocument,rgb } from "pdf-lib";
import fontkit from "@pdf-lib/fontkit";
import { draw,font } from "./draw.js";
const color = c => rgb(...c.slice(1).match(/../g).map(s=>parseInt(s,16)/255));
export async function render(pages) {
  const doc=await PDFDocument.create();
  doc.registerFontkit(fontkit);
  const face=await doc.embedFont(await font,{subset:true});
  for(const p of pages) {
    const page=doc.addPage([612,792]);
    draw(p,(v,x,y,size)=>page.drawText(v,{x,y:792-y,font:face,size,color:color("#18344b")}),
      (x,y,w,h,c)=>page.drawRectangle({x,y:792-y-h,width:w,height:h,color:color(c)}));
  }
  return doc.save();
}
