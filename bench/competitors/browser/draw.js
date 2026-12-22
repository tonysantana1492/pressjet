export function draw(p, text, rect) {
  text(p.title,36,57,20);
  text(p.subtitle,36,79,10);
  p.rows.forEach((row,j) => {
    const top = 100 + j*20;
    if (!(j%2)) rect(36,top,540,20,j?"#eff5f8":"#c9deed");
    row.forEach((v,k) => text(v,[41,131,326,406,491][k],top+13.5,10));
  });
  const bottom = 100+p.rows.length*20;
  text(p.total,36,bottom+26,12);
  text(p.footer,36,bottom+45.5,10);
}
export const font = fetch("/regular.ttf").then(r=>r.arrayBuffer());
