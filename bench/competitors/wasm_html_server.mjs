import { createServer } from "node:http";
import { readFile } from "node:fs/promises";

async function loadRenderer() {
  if (process.env.RENDERER === "pressjet-wasm") {
    const { createRenderer } = await import("/opt/pressjet/dist/renderer.js");
    const bytes = await readFile("/opt/pressjet/dist/pressjet.wasm");
    return createRenderer(await WebAssembly.compile(bytes)).renderHtml;
  }
  return (await import("@formepdf/html")).renderHtml;
}

const renderHtml = await loadRenderer();

createServer(async (request, response) => {
  if (request.method !== "POST" || request.url !== "/render") {
    response.writeHead(404).end();
    return;
  }
  try {
    const chunks = [];
    for await (const chunk of request) chunks.push(chunk);
    const body = Buffer.concat(chunks).toString("utf8");
    let html = body;
    let options;
    if (request.headers["content-type"] === "application/json") {
      const input = JSON.parse(body);
      html = input.html;
      const source = process.env.RENDERER === "pressjet-wasm" ? "src" : "data";
      options = { fonts: [{ family: "Archivo", [source]: input.font }] };
    }
    const { pdf } = await renderHtml(html, options);
    response.writeHead(200, { "Content-Type": "application/pdf" }).end(pdf);
  } catch (error) {
    response.writeHead(422).end(String(error));
  }
}).listen(8080, "0.0.0.0");
