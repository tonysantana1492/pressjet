import { execFileSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { once } from 'node:events';
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { readFile } from 'node:fs/promises';
import { createServer } from 'node:http';
import { tmpdir } from 'node:os';
import { dirname, resolve, sep } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { corpus } from './corpus.mjs';

const [packageDirectory, mode, pressjetBinary, formeBinary] = process.argv.slice(2);
const native = mode === '--native';
const browserPath = mode && !native && mode;
if (!packageDirectory || (native && (!pressjetBinary || !formeBinary))) {
  throw new Error('Usage: node measure.mjs path/to/installed/pressjet-wasm [chromium-path | --native pressjet forme-html]');
}
const packages = {
  pressjet: resolve(packageDirectory, 'dist'),
  forme: dirname(fileURLToPath(import.meta.resolve('@formepdf/html'))),
};
const versions = {
  pressjet: JSON.parse(await readFile(resolve(packageDirectory, 'package.json'))).version,
  forme: JSON.parse(await readFile(resolve(packages.forme, 'package.json'))).version,
};
const fontPath = fileURLToPath(new URL('../../../crates/pressjet-engine/fonts/Archivo_400Regular.ttf', import.meta.url));
const font = (await readFile(fontPath)).toString('base64');
const nativeDir = native ? mkdtempSync(resolve(tmpdir(), 'pressjet-native-bench-')) : undefined;
const nativePaths = native && { pressjet: resolve(pressjetBinary), forme: resolve(formeBinary) };
const rounds = Number(process.env.PRESSJET_BENCH_ROUNDS || 9);
const samples = Number(process.env.PRESSJET_BENCH_SAMPLES || 11);
if (![rounds, samples].every((value) => Number.isSafeInteger(value) && value > 0)) {
  throw new Error('Round and sample counts must be positive integers');
}

const requested = process.env.PRESSJET_BENCH_FIXTURES?.split(',');
const fixtures = requested ? corpus.filter(({ title }) => requested.includes(title)) : corpus;
if (requested?.some((title) => !fixtures.some((fixture) => fixture.title === title))) {
  throw new Error('Unknown benchmark fixture; choices: ' + corpus.map(({ title }) => title).join(', '));
}

const verified = new Set();
const rejected = new Map();
let failures = 0;
function validate(fixture, engine, pdf, diagnostics) {
  const hash = createHash('sha256').update(pdf).digest('hex');
  const key = fixture.title + ':' + hash;
  if (verified.has(key)) return;
  if (rejected.has(key)) throw rejected.get(key);
  const extracted = execFileSync('pdftotext', ['-layout', '-', '-'], { input: pdf }).toString();
  const pages = extracted.trimEnd().split('\f').map((page) => page.replace(/\s+/g, ' '));
  if (pages.length !== fixture.pages.length) {
    throw new Error('Expected ' + fixture.pages.length + ' pages, got ' + pages.length);
  }
  for (const [index, expected] of fixture.pages.entries()) {
    let cursor = 0;
    for (const text of expected) {
      const found = pages[index].indexOf(text, cursor);
      if (found < 0) throw new Error('Page ' + (index + 1) + ' is missing ' + text);
      cursor = found + text.length;
    }
  }
  if (fixture.accessible && !pdf.subarray(0, 8).equals(Buffer.from('%PDF-2.0'))) {
    throw new Error('Accessible test did not emit PDF 2.0');
  }
  if (fixture.title.startsWith('report-')) {
    for (let page = 1; page <= fixture.pages.length; page++) {
      const raster = execFileSync('pdftoppm', ['-f', String(page), '-l', String(page), '-r', '72', '-'],
        { input: pdf, maxBuffer: 4 * 1024 * 1024 });
      const pixels = raster.subarray(raster.indexOf('\n255\n') + 5);
      const contains = ([r, g, b]) => {
        for (let offset = 0; offset < pixels.length; offset += 3) {
          if (pixels[offset] === r && pixels[offset + 1] === g && pixels[offset + 2] === b) return true;
        }
        return false;
      };
      if (!contains([255, 0, 128])) throw new Error('Page ' + page + ' is missing the raster swatch');
      if (fixture.title === 'report-svg' && !contains([22, 116, 91])) {
        throw new Error('Page ' + page + ' is missing the SVG logo');
      }
    }
  }
  // Keep PDF/UA status measurable by callers with an independent validator.
  if (process.env.PRESSJET_BENCH_PDFS) {
    const folder = resolve(process.env.PRESSJET_BENCH_PDFS);
    writeFileSync(resolve(folder, engine + '-' + fixture.title + '.pdf'), pdf);
  }
  if (diagnostics.some((item) => item.severity === 'error')) throw new Error('Render reported errors');
  verified.add(key);
}

async function load(engine, root) {
  if (engine === 'pressjet') {
    const { createRenderer } = await import(pathToFileURL(resolve(root, 'renderer.js')));
    const wasm = await readFile(resolve(root, 'pressjet.wasm'));
    return createRenderer(await WebAssembly.compile(wasm));
  }
  return import('@formepdf/html');
}

function options(engine, fixture) {
  return engine === 'pressjet'
    ? { fonts: [{ family: 'Archivo', src: font }], ...(fixture.accessible && { profile: 'pdf-ua-2' }) }
    : { fonts: [{ family: 'Archivo', data: font }], ...(fixture.accessible && { pdfUa2: true }) };
}

async function nodeSamples(engine, fixture) {
  const begin = performance.now();
  const renderer = await load(engine, packages[engine]);
  const first = await renderer.renderHtml(fixture.html, options(engine, fixture));
  const firstMs = performance.now() - begin;
  const reads = [{ ...first, ms: firstMs }];
  for (let index = 0; index < samples; index++) {
    const begin = performance.now();
    const cpu = process.cpuUsage();
    const result = await renderer.renderHtml(fixture.html, options(engine, fixture));
    const ms = performance.now() - begin;
    const { user, system } = process.cpuUsage(cpu);
    reads.push({ ...result, ms, cpuMs: (user + system) / 1000 });
  }
  return reads;
}

function nativeSamples(engine, fixture) {
  const input = resolve(nativeDir, engine === 'pressjet' ? 'invoice.json' : 'invoice.html');
  const output = resolve(nativeDir, 'invoice.pdf');
  writeFileSync(input, engine === 'pressjet'
    ? JSON.stringify({ version: 1, html: fixture.html, ...options(engine, fixture) })
    : fixture.html);
  const args = engine === 'pressjet'
    ? ['render', input, '--quiet', '-o', output]
    : [input, '--font', 'Archivo=' + fontPath, '-o', output];
  const results = [];
  for (let index = 0; index <= samples; index++) {
    const start = performance.now();
    execFileSync(nativePaths[engine], args, { stdio: ['ignore', 'ignore', 'pipe'], timeout: 30_000 });
    results.push({ pdf: readFileSync(output), ms: performance.now() - start });
  }
  return results;
}

const server = browserPath && createServer(async (request, response) => {
  const [, engine, ...parts] = new URL(request.url, 'http://localhost').pathname.split('/');
  if (!engine) return response.writeHead(200, { 'Content-Type': 'text/html' }).end('<title>PDF bench</title>');
  try {
    if (!Object.hasOwn(packages, engine)) throw new Error('Unknown engine');
    const path = resolve(packages[engine], ...parts);
    if (!path.startsWith(packages[engine] + sep)) throw new Error('Unknown path');
    const bytes = await readFile(path);
    response.writeHead(200, { 'Content-Type': path.endsWith('.wasm') ? 'application/wasm'
      : 'text/javascript', 'Cache-Control': 'no-store' }).end(bytes);
  } catch {
    response.writeHead(404).end();
  }
});

async function browserSamples(browser, engine, fixture) {
  const context = await browser.newContext();
  try {
    const page = await context.newPage();
    await page.goto('http://127.0.0.1:' + server.address().port);
    return await page.evaluate(async ({ engine, html, options, samples }) => {
      const begin = performance.now();
      let renderer;
      if (engine === 'forme') {
        const [api, module] = await Promise.all([import('/forme/worker.js'),
          WebAssembly.compileStreaming(fetch('/forme/pkg-web/forme_pdf_html_bg.wasm'))]);
        await api.init(module);
        renderer = api;
      } else {
        const [api, module] = await Promise.all([import('/pressjet/renderer.js'),
          WebAssembly.compileStreaming(fetch('/pressjet/pressjet.wasm'))]);
        renderer = api.createRenderer(module);
      }
      const result = [];
      for (let i = 0; i <= samples; i++) {
        const start = i === 0 ? begin : performance.now();
        const render = await renderer.renderHtml(html, options);
        result.push({ ...render, ms: performance.now() - start });
      }
      return result.map(({ pdf, ...item }) => ({ ...item, pdf: Array.from(pdf) }));
    }, { engine, html: fixture.html, options: options(engine, fixture), samples });
  } finally {
    await context.close();
  }
}

let browser;
try {
  if (server) {
    server.listen(0, '127.0.0.1');
    await once(server, 'listening');
    const { chromium } = await import('playwright-core');
    browser = await chromium.launch({ executablePath: browserPath });
  }
  for (const [fixtureIndex, fixture] of fixtures.entries()) {
    if (native && fixture.accessible) continue;
    for (let round = 0; round < rounds; round++) {
      const engines = (round + fixtureIndex) % 2 ? ['forme', 'pressjet'] : ['pressjet', 'forme'];
      for (const engine of engines) {
        let reads;
        try {
          reads = native ? nativeSamples(engine, fixture) : browser
            ? await browserSamples(browser, engine, fixture) : await nodeSamples(engine, fixture);
        } catch (error) {
          failures++;
          console.log(JSON.stringify({ version: versions[engine], engine, fixture: fixture.title, round,
            error: String(error) }));
          continue;
        }
        for (const [sample, { pdf, ms, cpuMs, diagnostics, warnings }] of reads.entries()) {
          let error;
          try {
            validate(fixture, engine, Buffer.from(pdf), diagnostics || []);
          } catch (failure) {
            failures++;
            error = String(failure);
            rejected.set(fixture.title + ':' + createHash('sha256').update(Buffer.from(pdf)).digest('hex'), failure);
          }
          console.log(JSON.stringify({ runtime: native ? 'native-cli' : (browser?.version() || process.version),
            version: versions[engine], engine, fixture: fixture.title, round, sample, ms, cpuMs,
            bytes: pdf.length, warnings: sample === 0 ? diagnostics || warnings : undefined, error }));
        }
      }
    }
  }
} finally {
  await browser?.close();
  if (server) await new Promise((done) => server.close(done));
  if (nativeDir) rmSync(nativeDir, { recursive: true, force: true });
}
if (failures) process.exitCode = 1;
