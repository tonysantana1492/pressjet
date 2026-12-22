// Run in an isolated Vite project with the packed combined SDK installed.
import assert from "node:assert/strict";
import { readFileSync, writeFileSync } from "node:fs";
import { gunzipSync } from "node:zlib";
import { build } from "vite";
import { pressjetHttp } from "@pressjet/wasm-browser/vite";

const entry = import.meta.resolve("@pressjet/wasm-browser");
const expected = gunzipSync(readFileSync(new URL("./engine.wasm.pjz", entry)));
writeFileSync("index.html", '<script type="module" src="./main.js"></script>', { flag:"wx" });
writeFileSync("main.js", 'import {renderHtml} from "@pressjet/wasm-browser"; window.printHtml = renderHtml;', {flag:"wx"});
for (const base of ["./", "/app/"]) {
  const {output} = await build({base, logLevel:"warn", plugins:[pressjetHttp()], build:{write:false}});
  const engines = output.filter(file => file.fileName.includes("engine"));
  assert.equal(engines.length, 1);
  assert.match(engines[0].fileName, /\.wasm$/);
  assert.deepEqual(Buffer.from(engines[0].source), expected);
  assert.ok(output.some(file => file.code?.includes(engines[0].fileName.split("/").pop())));
}
console.log("HTTP engine matches packed engine for both Vite bases");
