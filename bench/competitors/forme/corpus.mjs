import { readFileSync } from 'node:fs';

const regular = '<style>@page { size: Letter; margin: 36pt }' +
  '* { font-family: Archivo; font-size: 10pt; font-weight: 400 }' +
  'body,p { margin: 0 } h1,h2 { margin: 0 0 8pt }</style>';
const picture = '<img width="16" height="16" alt="Status indicator" src="' +
  'data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVR4nGP4z9AAAAOBAYCirZaBAAAAAElFTkSuQmCC">';
const logo = '<svg width="32" height="16" viewBox="0 0 32 16" aria-label="Logo">' +
  '<rect width="32" height="16" fill="#16745b"/></svg>';

function document(title, pages, accessible = false) {
  return { title, accessible, pages: pages.map(({ expected }) => expected),
    html: '<!doctype html><html lang="en"><head><meta charset="utf-8"><title>' +
      title + '</title>' + regular + '</head><body>' +
      pages.map(({ html }, index) => index ? html.replace('<h1>',
        '<h1 style="break-before:page">') : html).join('') + '</body></html>' };
}

function invoice(count) {
  const pages = Array.from({ length: Math.ceil(count / 20) }, (_, page) => {
    const heading = 'Invoice page ' + (page + 1);
    const rows = Array.from({ length: Math.min(20, count - page * 20) }, (_, row) => {
      const item = page * 20 + row + 1;
      return 'Item ' + String(item).padStart(4, '0') + ' Envío € ' + (100 + item).toFixed(2);
    });
    return {
      html: '<h1>' + heading + '</h1><table><thead><tr><th>Charges</th></tr></thead><tbody>' +
        rows.map((text) => '<tr><td>' + text + '</td></tr>').join('') + '</tbody></table>',
      expected: [heading, 'Charges', ...rows],
    };
  });
  return document('invoice-' + count, pages);
}

const sections = ['Scope', 'Delivery', 'Fees', 'Renewal', 'Termination', 'Signatures'];
const contract = document('contract', sections.map((label, page) => {
  const heading = 'Section ' + (page + 1) + ': ' + label;
  const clauses = Array.from({ length: 10 }, (_, index) =>
    'Clause ' + (page + 1) + '.' + (index + 1) +
      ' The parties agree to revisión mensual and written notice.');
  return { html: '<h1>' + heading + '</h1>' + clauses.map((t) => '<p>' + t + '</p>').join(''),
    expected: [heading, ...clauses] };
}));

function report(accessible) {
  return document(accessible ? 'report-ua2' : 'report-svg', [1, 2, 3].map((n) => {
    const heading = 'Operations report ' + n;
    const content = ['North warehouse', 'Total orders 142', 'Dispatch on schedule'];
    return { html: '<h1>' + heading + '</h1>' + picture + (accessible ? '' : logo) +
      content.map((t) => '<p>' + t + '</p>').join(''), expected: [heading, ...content] };
  }), accessible);
}

const references = new URL('../../../experiments/html-invoices/references/', import.meta.url);
const source = (path) => readFileSync(new URL(path, references), 'utf8');
const png = (path) => 'data:image/png;base64,' + readFileSync(new URL(path, references)).toString('base64');

const sparksuite = {
  title: 'public-sparksuite',
  html: source('sparksuite/invoice.html').replace(
    'https://sparksuite.github.io/simple-html-invoice-template/images/logo.png', png('sparksuite/logo.png')),
  pages: [['Invoice #: 123', 'Website design', '$300.00', 'Hosting (3 months)', '$75.00',
    'Domain name (1 year)', '$10.00', '$385.00']],
};
const anvil = {
  title: 'public-anvil',
  html: '<!doctype html><html lang="en"><head><title>Anvil invoice</title><style>' +
    ['invoice.css', 'invoice-pdf.css', 'page-margins.css'].map((file) => source('anvil/' + file)).join('\n') +
    '</style></head><body>' + source('anvil/invoice.html')
      .replace(/<img\s[^>]*src="https:\/\/app\.useanvil\.com\/img\/email-logo-black\.png"[^>]*>/, '')
      .replace('https://github.com/anvilco/html-pdf-invoice-template/raw/main/img/heart.png',
        png('anvil/heart.png')) + '</body></html>',
  pages: [['Blue large widgets', '$15.00', '$30.00', 'Green medium widgets', '$10.00', '$40.00',
    'Red small widgets with logo', '$7.00', '$35.00', '$105.00', 'Thank you!']],
};

export const corpus = [invoice(1), invoice(100), invoice(500), contract, report(false), report(true),
  sparksuite, anvil];
