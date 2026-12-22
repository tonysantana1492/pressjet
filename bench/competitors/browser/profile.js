// Installed by Playwright only for diagnostic runs. Intervals can overlap.
(() => {
  const events = [];
  let memory;
  const now = () => performance.now();
  const wrap = (name, fn) => async (...args) => {
    const start = now();
    const result = await fn(...args);
    if (result?.exports?.pressjet_render) memory = result.exports.memory;
    events.push({name, start, end:now(), memory:memory?.buffer.byteLength ?? result?.exports?.memory?.buffer.byteLength});
    return result;
  };
  for (const name of ["compile","compileStreaming","instantiate"]) {
    if (WebAssembly[name]) WebAssembly[name] = wrap(name, WebAssembly[name]);
  }
  if (WebAssembly.promising) {
    const promising = WebAssembly.promising;
    WebAssembly.promising = fn => wrap("wasm-call", promising(fn));
  }
  window.pressjetProfile = () => ({
    events,
    linearBytes: memory?.buffer.byteLength,
    assets: performance.getEntriesByType("resource").map(r => ({
      file: r.name.split("/").pop(), start:r.startTime, headers:r.responseStart,
      end:r.responseEnd, encoded:r.encodedBodySize, decoded:r.decodedBodySize,
    })),
  });
})();
