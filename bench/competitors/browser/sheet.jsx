import React from "react";
export const css = `
@page { size: 612pt 792pt; margin: 36pt }
html, body { margin:0; padding: 0; font-size:10pt; line-height:20pt; font-family:"Liberation Sans", sans-serif; color:#18344b }
section + section { break-before: page }
.title { font-size: 20pt; line-height: 28pt }
.sub { line-height: 24pt; margin-bottom: 12pt }
table { width: 540pt; border-collapse: collapse; table-layout: fixed; font-size:10pt; line-height:20pt; font-family:"Liberation Sans", sans-serif; color:#18344b }
td { padding:0; height:20pt }
td div { padding-left: 5pt }
.total { margin-top: 12pt; font-size:12pt; line-height:20pt }
* { print-color-adjust: exact }
`;
export function Sheet({pages}) {
  return pages.map((p,i) => <section key={i}>
    <div className="title">{p.title}</div><div className="sub">{p.subtitle}</div>
    <table><tbody>{p.rows.map((row,j) => <tr key={j}>{row.map((v,k) =>
      <td key={k} style={{width:[90,195,80,85,90][k]+"pt",backgroundColor:!j?"#c9deed":j%2?"#ffffff":"#eff5f8"}}><div>{v}</div></td>)}</tr>)}</tbody></table>
    <div className="total">{p.total}</div><div>{p.footer}</div>
  </section>);
}
