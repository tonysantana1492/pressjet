// Measure retained ArrayBuffer storage with concurrent open handles.
// This is separate from the peak RSS of an end-to-end browser edit.
import { execFileSync } from "node:child_process";
import { setImmediate } from "node:timers/promises";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

if (!global.gc) throw new Error("Use node --expose-gc");
// Fresh processes keep collection of the first renderer out of the second sample.
if (process.argv[2] !== "--single") {
  for (const dir of process.argv.slice(2, 4)) {
    execFileSync(process.execPath, ["--expose-gc", fileURLToPath(import.meta.url),
      "--single", dir, process.argv[4]], { stdio: "inherit" });
  }
} else {
  const dir = process.argv[3];
  const source = new Uint8Array(readFileSync(process.argv[4]));
  assert.ok(source.length >= 32768);
  const { PressJet } = await import(pathToFileURL(resolve(dir,"index.js")));
  // Load any lazy JS with a different input before the baseline.
  const warm = await PressJet.open(source.slice());
  await setImmediate();
  global.gc();
  await setImmediate();
  global.gc();
  const base = process.memoryUsage().arrayBuffers;
  const handles = [];
  for (let i = 0; i < 32; i++) handles.push(await PressJet.open(source));
  global.gc();
  const retained = process.memoryUsage().arrayBuffers - base;
  console.log({dir, retained, input:source.length, handles:handles.length});
  const reference = await warm.save({optimize:true});
  for (const handle of handles) {
    assert.deepEqual(await handle.save({optimize:true}), reference);
  }
}
