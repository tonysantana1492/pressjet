import engine from "@pressjet/wasm/engine.wasm";
import { createRenderer } from "@pressjet/wasm";

const renderer = createRenderer(engine);

export default {
  async fetch() {
    const { pdf } = await renderer.renderHtml("<h1>Invoice 42</h1><p>Balance due: $24</p>");
    return new Response(pdf, { headers: { "Content-Type": "application/pdf" } });
  },
};
