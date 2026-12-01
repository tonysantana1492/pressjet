// Compare one two-page invoice migration from Chromium or react-pdf.
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { readFile, writeFile } from 'node:fs/promises';
import { createElement as h } from 'react';
import { createRenderer } from '@pressjet/wasm';
import { renderPdf } from '@pressjet/wasm/react';

const [source, output = '.'] = process.argv.slice(2);
const style = `
  @page { size: A4; margin: 36pt }
  body { font-family: sans-serif; margin: 0 }
  h1 { font-size: 18pt }
  section { break-after: page }
  section:last-child { break-after: auto }
  table { border-collapse: collapse; width: 100% }
  th, td { text-align: left; border-bottom: 0.5pt solid #666; padding: 4pt }
`;
const pages = [['Invoice 604', 'Coffee', 'USD 25.00'], ['Invoice 604 continued', 'Tea', 'USD 15.00']];
const print = h('html', { lang: 'en' }, h('head', null, h('title', null, 'Invoice 604')),
  h('body', null, ...pages.map(([heading, item, amount]) =>
    h('section', { key: heading }, h('h1', null, heading),
      h('table', null,
        h('thead', null, h('tr', null, h('th', { scope: 'col' }, 'Item'), h('th', { scope: 'col' }, 'Amount'))),
        h('tbody', null, h('tr', null, h('td', null, item), h('td', null, amount))))))));

const module = await WebAssembly.compile(await readFile(new URL(import.meta.resolve('@pressjet/wasm/engine.wasm'))));
const renderer = createRenderer(module);
const candidate = await renderPdf(renderer, print, { stylesheets: [style] });

let reference;
if (source === 'puppeteer') {
  const { default: puppeteer } = await import('puppeteer-core');
  const { renderToStaticMarkup } = await import('react-dom/server');
  const executablePath = process.env.CHROME_PATH;
  if (!executablePath) throw new Error('Set CHROME_PATH to a Chrome or Chromium executable');
  const browser = await puppeteer.launch({ executablePath });
  try {
    const page = await browser.newPage();
    const markup = renderToStaticMarkup(print).replace('</head>', '<style>' + style + '</style></head>');
    await page.setContent('<!doctype html>' + markup);
    reference = await page.pdf({ preferCSSPageSize: true, printBackground: true });
  } finally {
    await browser.close();
  }
} else if (source === 'react-pdf') {
  const { Document, Page, Text, renderToBuffer } = await import('@react-pdf/renderer');
  reference = await renderToBuffer(h(Document, { title: 'Invoice 604' },
    ...pages.map(([heading, item, amount]) => h(Page, { key: heading, size: 'A4' },
      h(Text, null, heading), h(Text, null, 'Item Amount'), h(Text, null, item),
      h(Text, null, amount)))));
} else {
  throw new Error('Pass puppeteer or react-pdf');
}

function verify(buffer) {
  return execFileSync('pdftotext', ['-layout', '-', '-'], { input: buffer }).toString()
    .trimEnd().split('\f').map((page) => page.replace(/\s+/g, ' ').trim());
}
assert.deepEqual(verify(candidate.pdf), verify(reference));
await writeFile(output + '/reference.pdf', reference);
await writeFile(output + '/pressjet.pdf', candidate.pdf);
console.log(JSON.stringify({ source, pages: pages.length, diagnostics: candidate.diagnostics }));
