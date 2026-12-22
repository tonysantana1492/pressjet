async function request(url) {
  const response = await fetch(url);
  if (!response.ok) throw new Error(`PressJet asset failed (${response.status}): ${url.pathname}`);
  return response;
}

export async function read(url) {
  const response = await request(url);
  const bytes = response.body.pipeThrough(new DecompressionStream("gzip"));
  return new Response(bytes).arrayBuffer();
}

export async function compile(url) {
  const response = await request(url);
  if (WebAssembly.compileStreaming && response.headers.get("content-type") === "application/wasm") {
    return WebAssembly.compileStreaming(response);
  }
  return WebAssembly.compile(await response.arrayBuffer());
}

// Compile while inflating instead of keeping a second copy of the editor.
export async function compileCompressed(url) {
  const response = await request(url);
  const body = response.body.pipeThrough(new DecompressionStream("gzip"));
  const wasm = new Response(body, { headers: { "Content-Type": "application/wasm" } });
  return WebAssembly.compileStreaming ? WebAssembly.compileStreaming(wasm)
    : WebAssembly.compile(await wasm.arrayBuffer());
}
