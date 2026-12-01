// Open-loop mixed-load comparison with one persistent render process per engine.
import { fork, execFileSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { once } from 'node:events';
import { readFile } from 'node:fs/promises';
import { createServer } from 'node:http';
import { resolve } from 'node:path';
import { setTimeout as wait } from 'node:timers/promises';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { corpus } from './corpus.mjs';

const [dist, mode, selected] = process.argv.slice(2);
if (!dist) throw new Error('Usage: node load.mjs path/to/installed/pressjet-wasm/dist');
const script = fileURLToPath(import.meta.url);
const limit = 128;
const fixtures = [corpus[0], corpus[2]];
const identity = (bytes) => createHash('sha256').update(bytes).digest('hex');

async function worker(engine) {
  let renderHtml;
  if (engine === 'pressjet') {
    const api = await import(pathToFileURL(resolve(dist, 'renderer.js')));
    const wasm = await readFile(resolve(dist, 'pressjet.wasm'));
    renderHtml = api.createRenderer(await WebAssembly.compile(wasm)).renderHtml;
  } else {
    ({ renderHtml } = await import('@formepdf/html'));
  }
  const data = (await readFile(new URL('../../../crates/pressjet-engine/fonts/Archivo_400Regular.ttf',
    import.meta.url))).toString('base64');
  const font = engine === 'pressjet' ? { family: 'Archivo', src: data } : { family: 'Archivo', data };
  let busy = 0;
  const server = createServer(async (req, res) => {
    const fixture = req.method === 'POST' && fixtures[Number(req.url.slice(1))];
    if (!fixture) return res.writeHead(404).end();
    if (busy >= limit) return res.writeHead(503).end();
    busy++;
    try {
      const { pdf } = await renderHtml(fixture.html, { fonts: [font] });
      res.writeHead(200, { 'Content-Type': 'application/pdf' }).end(pdf);
    } catch {
      res.writeHead(422).end();
    } finally {
      busy--;
    }
  });
  server.listen(0, '127.0.0.1');
  await once(server, 'listening');
  process.send(server.address().port);
}

async function read(host, index) {
  const response = await fetch(host + index, { method: 'POST', signal: AbortSignal.timeout(15_000) });
  return { status: response.status, bytes: Buffer.from(await response.arrayBuffer()) };
}

async function trial(engine, rate, round, requests) {
  const child = fork(script, [dist, '--worker', engine], { stdio: ['ignore', 'ignore', 'inherit', 'ipc'] });
  try {
    const port = await Promise.race([
      once(child, 'message').then(([value]) => value),
      once(child, 'exit').then(() => { throw new Error('Render adapter exited during startup'); }),
    ]);
    const host = 'http://127.0.0.1:' + port + '/';
    const references = [];
    for (const [i, fixture] of fixtures.entries()) {
      let sample;
      for (let warmup = 0; warmup < 5; warmup++) sample = await read(host, i);
      if (sample.status !== 200) throw new Error('Warm-up render failed');
      const text = execFileSync('pdftotext', ['-layout', '-', '-'], { input: sample.bytes }).toString();
      const pages = text.trimEnd().split('\f').map((page) => page.replace(/\s+/g, ' '));
      if (pages.length !== fixture.pages.length || fixture.pages.some((expected, page) =>
        expected.some((token) => !pages[page].includes(token)))) throw new Error('Warm-up PDF differs from the corpus');
      references.push(identity(sample.bytes));
    }
    const rss = async () => {
      const status = await readFile('/proc/' + child.pid + '/status', 'utf8');
      return Object.fromEntries([...status.matchAll(/^(VmHWM|VmRSS):\s+(\d+) kB$/gm)]
        .map(([, key, value]) => [key, Number(value)]));
    };
    const before = await rss();
    const t0 = performance.now() + 10;
    const pending = new Set();
    const rows = [];
    for (let request = 0; request < requests; request++) {
      const planned = t0 + request * 1000 / rate;
      while (planned - performance.now() > 1) await wait(planned - performance.now());
      const begin = performance.now();
      const index = request % 5 === 4 ? 1 : 0;
      const record = { engine, rate, round, request, fixture: fixtures[index].title,
        arrivalLagMs: Math.max(0, begin - planned) };
      if (pending.size >= limit) {
        rows.push({ ...record, valid: false, status: 'generator_at_capacity' });
        continue;
      }
      const promise = read(host, index).then(({ status, bytes }) => {
        const ms = performance.now() - planned;
        const valid = status === 200 && identity(bytes) === references[index];
        rows.push({ ...record, status, ms, valid });
      }, (error) => rows.push({ ...record, status: error.name, ms: performance.now() - planned, valid: false }))
        .finally(() => pending.delete(promise));
      pending.add(promise);
    }
    await Promise.all(pending);
    const elapsedMs = performance.now() - t0;
    const after = await rss();
    for (const row of rows.sort((a, b) => a.request - b.request)) console.log(JSON.stringify(row));
    console.log(JSON.stringify({ engine, rate, round, elapsedMs, before, after,
      validPerSecond: rows.filter((row) => row.valid).length / (elapsedMs / 1000) }));
  } finally {
    const exited = once(child, 'exit');
    if (child.exitCode === null && child.signalCode === null) {
      child.kill();
      await exited;
    }
  }
}

if (mode === '--worker') {
  await worker(selected);
} else {
  const rates = (process.env.PRESSJET_BENCH_RATES || '20,60').split(',').map(Number);
  const rounds = Number(process.env.PRESSJET_BENCH_ROUNDS || 5);
  const requests = Number(process.env.PRESSJET_BENCH_REQUESTS || 300);
  if (![...rates, rounds, requests].every((n) => Number.isSafeInteger(n) && n > 0)) {
    throw new Error('Supply positive rates, rounds and requests');
  }
  for (const rate of rates) {
    for (let round = 0; round < rounds; round++) {
      const order = round % 2 ? ['forme', 'pressjet'] : ['pressjet', 'forme'];
      for (const engine of order) await trial(engine, rate, round, requests);
    }
  }
}
