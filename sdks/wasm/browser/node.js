import { readFile } from "node:fs/promises";
import { promisify } from "node:util";
import { gunzip } from "node:zlib";

const inflate = promisify(gunzip);
export async function read(url) {
  return inflate(await readFile(url));
}

export async function compile(url) {
  return WebAssembly.compile(await readFile(url));
}

export async function compileCompressed(url) {
  return WebAssembly.compile(await read(url));
}
